//! Replaces the running AppImage (#647) with the authenticated new one and
//! starts it. The AppImage runtime keeps the old file open for the mount it
//! serves, so the running app is unaffected when its path gets new bytes.

use crate::instance::UPDATE_RELAUNCH;
use std::{
    ffi::{c_int, c_long, c_uint, CString, OsStr},
    fs,
    io::{self, Write as _},
    os::unix::{
        ffi::OsStrExt as _, fs::OpenOptionsExt as _, fs::PermissionsExt as _,
        process::CommandExt as _,
    },
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

const NOT_APPIMAGE: &str = "AppImage로 실행한 Rhythm만 스스로 업데이트할 수 있습니다. 새 AppImage를 직접 내려받아 주세요. 현재 앱과 데이터는 그대로입니다.";
const READ_ONLY: &str = "AppImage가 읽기 전용 위치에 있어 업데이트할 수 없습니다. 쓸 수 있는 폴더로 옮겨 실행하거나 새 버전을 직접 내려받아 주세요. 현재 앱과 데이터는 그대로입니다.";
const PERMISSION: &str = "AppImage가 있는 폴더에 쓸 권한이 없습니다. 새 버전을 직접 내려받아 주세요. 현재 앱과 데이터는 그대로입니다.";
const INVALID: &str = "업데이트 파일을 확인하지 못했습니다. 현재 앱과 데이터는 그대로입니다.";
const INSTALL_FAILED: &str = "업데이트를 설치하지 못했습니다. 현재 앱과 데이터는 그대로입니다.";
const RESTART_FAILED: &str = "새 버전을 시작하지 못했습니다. 현재 앱과 데이터는 그대로입니다.";
const EROFS: i32 = 30;
const EINVAL: i32 = 22;
const ENOSYS: i32 = 38;
const EXDEV: i32 = 18;
const RENAME_EXCHANGE: u32 = 2;

#[cfg(test)]
mod tests;

pub(super) fn install(bytes: &[u8]) -> Result<(), String> {
    let current = crate::appimage::running().ok_or(NOT_APPIMAGE)?;
    install_at(&current, bytes, exchange, |path| {
        without_inherited_fds(
            Command::new(path).env(UPDATE_RELAUNCH, std::process::id().to_string()),
        )
        .spawn()
        .map(|_| ())
    })
}

/// Starts `command` without this process's descriptors above stderr. The
/// AppImage runtime leaves the app two without close-on-exec: the read end
/// of its keep-alive pipe, whose helper serves the mount until no process
/// holds it, and the mount folder. A relaunched image that inherited them
/// kept the old image's helper, mount and replaced file alive until it quit
/// (#669). The child marks every descriptor from 3 up close-on-exec just
/// before it runs the new image (`close_range` with `CLOSE_RANGE_CLOEXEC`,
/// Linux 5.11); on an older kernel it starts with them as before.
fn without_inherited_fds(command: &mut Command) -> &mut Command {
    const SYS_CLOSE_RANGE: c_long = 436;
    const CLOSE_RANGE_CLOEXEC: c_uint = 1 << 2;
    unsafe extern "C" {
        fn syscall(number: c_long, ...) -> c_long;
    }
    // SAFETY: the closure runs in the forked child before exec and makes
    // one system call, which is async-signal-safe. Marking std's own
    // exec-error pipe close-on-exec changes nothing: it already is.
    unsafe {
        command.pre_exec(|| {
            syscall(
                SYS_CLOSE_RANGE,
                3 as c_uint,
                c_uint::MAX,
                CLOSE_RANGE_CLOEXEC,
            );
            Ok(())
        })
    }
}

/// An ELF file with the type 2 AppImage magic (`AI\x02` at offset 8).
fn is_appimage(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x7fELF") && bytes.get(8..11) == Some(b"AI\x02")
}

fn folder_error(error: io::Error) -> &'static str {
    if error.raw_os_error() == Some(EROFS) {
        READ_ONLY
    } else if error.kind() == io::ErrorKind::PermissionDenied {
        PERMISSION
    } else {
        INSTALL_FAILED
    }
}

/// A hidden file beside the AppImage, removed unless it is kept.
struct Staged(PathBuf);

impl Staged {
    fn create(parent: &Path, name: &OsStr, mode: u32) -> io::Result<(Self, fs::File)> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        for _ in 0..100 {
            let mut file_name = OsStr::new(".rhythm-update-").to_os_string();
            file_name.push(format!(
                "{}-{}-",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            file_name.push(name);
            let path = parent.join(file_name);
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(mode)
                .open(&path)
            {
                Ok(file) => return Ok((Self(path), file)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::from(io::ErrorKind::AlreadyExists))
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn install_at(
    current: &Path,
    bytes: &[u8],
    mut exchange: impl FnMut(&Path, &Path) -> io::Result<()>,
    launch: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<(), String> {
    if !is_appimage(bytes) {
        return Err(INVALID.into());
    }
    let parent = current.parent().ok_or(NOT_APPIMAGE)?;
    let name = current.file_name().ok_or(NOT_APPIMAGE)?;
    // The new file keeps the old one's permissions, which include execute.
    let mode = fs::metadata(current)
        .map_err(|_| NOT_APPIMAGE)?
        .permissions()
        .mode()
        & 0o7777;
    // Creating it is the effective writability test, before touching the
    // current file.
    let (staged, mut file) = Staged::create(parent, name, mode).map_err(folder_error)?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(folder_error)?;
    drop(file);
    // `create_new` applied the umask; the old mode is what the user chose.
    fs::set_permissions(&staged.0, fs::Permissions::from_mode(mode)).map_err(folder_error)?;

    match exchange(&staged.0, current) {
        // The staged path now holds the old AppImage, removed on drop
        // unless the new one fails to start.
        Ok(()) => {
            if launch(current).is_err() {
                return match exchange(&staged.0, current) {
                    Ok(()) => Err(RESTART_FAILED.into()),
                    Err(_) => {
                        let kept = staged.0.clone();
                        std::mem::forget(staged);
                        Err(kept_previous_message(&kept))
                    }
                };
            }
            Ok(())
        }
        // Without an atomic exchange (an old kernel, some network or FUSE
        // file systems), move the old file aside first.
        Err(error) if matches!(error.raw_os_error(), Some(EINVAL | ENOSYS | EXDEV)) => {
            replace_by_rename(current, staged, launch)
        }
        Err(error) => Err(folder_error(error).into()),
    }
}

fn replace_by_rename(
    current: &Path,
    staged: Staged,
    launch: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<(), String> {
    let mut previous = staged.0.clone().into_os_string();
    previous.push(".previous");
    let previous = Staged(PathBuf::from(previous));
    fs::rename(current, &previous.0).map_err(folder_error)?;
    if let Err(error) = fs::rename(&staged.0, current) {
        return restore(previous, current, folder_error(error));
    }
    if launch(current).is_err() {
        let _ = fs::rename(current, &staged.0);
        return restore(previous, current, RESTART_FAILED);
    }
    Ok(())
}

/// Puts the old AppImage back, or keeps it where it is and says so.
fn restore(previous: Staged, current: &Path, error: &'static str) -> Result<(), String> {
    if fs::rename(&previous.0, current).is_ok() {
        return Err(error.into());
    }
    let kept = previous.0.clone();
    std::mem::forget(previous);
    Err(kept_previous_message(&kept))
}

fn kept_previous_message(path: &Path) -> String {
    format!("이전 AppImage를 원래 위치로 되돌리지 못했습니다. 이전 AppImage는 {}에 있습니다. 그 파일을 원래 이름으로 바꾸거나 새 버전을 직접 내려받아 주세요.", path.display())
}

/// Swaps two paths atomically (`renameat2` with `RENAME_EXCHANGE`, Linux 3.15
/// and glibc 2.28 or later).
fn exchange(from: &Path, to: &Path) -> io::Result<()> {
    const AT_FDCWD: c_int = -100;
    unsafe extern "C" {
        fn renameat2(
            olddirfd: c_int,
            oldpath: *const std::ffi::c_char,
            newdirfd: c_int,
            newpath: *const std::ffi::c_char,
            flags: u32,
        ) -> c_int;
    }
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    // Both C strings live through the call and renameat2 only reads them.
    if unsafe {
        renameat2(
            AT_FDCWD,
            from.as_ptr(),
            AT_FDCWD,
            to.as_ptr(),
            RENAME_EXCHANGE,
        )
    } == 0
    {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
