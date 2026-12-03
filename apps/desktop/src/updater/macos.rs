//! Bundle replacement follows tauri-plugin-updater 2.14.1's macOS swap and
//! rollback (MIT OR Apache-2.0, MIT notice in assets/licenses/Tauri-template-MIT.txt).

use super::InstallDir;
use crate::instance::UPDATE_RELAUNCH;
use std::{
    ffi::{c_int, CString, OsStr},
    fs,
    io::{self, Read},
    os::unix::{ffi::OsStrExt as _, fs::PermissionsExt as _},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const MOVE_APP: &str =
    "앱을 응용 프로그램 폴더로 옮겨 실행한 뒤 다시 시도해 주세요. 현재 앱과 데이터는 그대로입니다.";
const PERMISSION: &str = "앱이 설치된 폴더에 쓸 권한이 없습니다. 새 버전을 직접 설치해 주세요. 현재 앱과 데이터는 그대로입니다.";
const INVALID: &str = "업데이트 앱 파일을 확인하지 못했습니다. 현재 앱과 데이터는 그대로입니다.";
const INSTALL_FAILED: &str = "업데이트를 설치하지 못했습니다. 현재 앱과 데이터는 그대로입니다.";
const RESTART_FAILED: &str = "새 버전을 시작하지 못했습니다. 현재 앱과 데이터는 그대로입니다.";
const EROFS: i32 = 30;
const ENOTSUP: i32 = 45;
const EINVAL: i32 = 22;
const EXDEV: i32 = 18;
const RENAME_SWAP: u32 = 2;
const MAX_LISTING: u64 = 4 * 1024 * 1024;
const MAX_UNPACKED_SIZE: u64 = 1024 * 1024 * 1024;

#[cfg(test)]
mod tests;

pub(super) fn install(version: &str, bytes: &[u8]) -> Result<(), String> {
    let exe = std::env::current_exe()
        .and_then(fs::canonicalize)
        .map_err(|_| MOVE_APP)?;
    install_at(&exe, version, bytes, |exe| {
        Command::new(exe)
            .env(UPDATE_RELAUNCH, std::process::id().to_string())
            .spawn()
            .map(|_| ())
    })
}

fn bundle_path(exe: &Path) -> Result<&Path, &'static str> {
    if exe
        .components()
        .any(|part| part.as_os_str() == "AppTranslocation")
    {
        return Err(MOVE_APP);
    }
    let macos = exe
        .parent()
        .filter(|path| path.ends_with("MacOS"))
        .ok_or(MOVE_APP)?;
    let contents = macos
        .parent()
        .filter(|path| path.ends_with("Contents"))
        .ok_or(MOVE_APP)?;
    contents
        .parent()
        .filter(|path| path.extension() == Some(OsStr::new("app")))
        .ok_or(MOVE_APP)
}

fn folder_error(error: io::Error) -> &'static str {
    if error.raw_os_error() == Some(EROFS) {
        MOVE_APP
    } else if error.kind() == io::ErrorKind::PermissionDenied {
        PERMISSION
    } else {
        INSTALL_FAILED
    }
}

fn install_at(
    exe: &Path,
    version: &str,
    bytes: &[u8],
    launch: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<(), String> {
    let current = bundle_path(exe)?;
    let parent = current.parent().ok_or(MOVE_APP)?;
    let executable = exe.file_name().ok_or(MOVE_APP)?;
    // Creation is the effective writability test. It also detects a read-only
    // volume before touching the current bundle.
    let work = InstallDir::new(parent).map_err(folder_error)?;
    let archive = work.0.join("update.tar.gz");
    fs::write(&archive, bytes).map_err(folder_error)?;
    let name = archive_bundle_name(&archive).map_err(|_| INVALID)?;
    validate_archive_contents(&archive).map_err(|_| INVALID)?;
    let extracted = work.0.join("extracted");
    fs::create_dir(&extracted).map_err(folder_error)?;
    let status = tool("/usr/bin/tar")
        .args(["-xpzf"])
        .arg(&archive)
        .arg("-C")
        .arg(&extracted)
        .args([
            "--no-mac-metadata",
            "--no-xattrs",
            "--no-acls",
            "--no-fflags",
            "--no-same-owner",
        ])
        .status()
        .map_err(|_| INVALID)?;
    if !status.success() {
        return Err(INVALID.into());
    }

    let staged = extracted.join(name);
    validate(&extracted, &staged, current, executable, version).map_err(|_| INVALID)?;
    let backup = work.0.join("previous.app");
    let installed = replace(
        current,
        &staged,
        &backup,
        swap,
        |from, to| fs::rename(from, to),
        || {
            let _ = fs::File::open(current)
                .and_then(|file| file.set_modified(std::time::SystemTime::now()));
            launch(&current.join("Contents/MacOS").join(executable))
        },
    );
    match installed {
        Ok(()) => Ok(()),
        Err(ReplacementError::Install(error)) => Err(folder_error(error).into()),
        Err(ReplacementError::Launch) => Err(RESTART_FAILED.into()),
        Err(ReplacementError::Restore(kept)) => {
            let message = kept_backup_message(&kept);
            let _ = fs::remove_file(&archive);
            if kept == backup {
                let _ = fs::remove_dir_all(&extracted);
            }
            work.keep();
            Err(message)
        }
    }
}

fn tool(path: &str) -> Command {
    let mut command = Command::new(path);
    command
        .env_clear()
        .env("LC_ALL", "en_US.UTF-8")
        .env("COPYFILE_DISABLE", "1")
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    command
}

fn archive_bundle_name(archive: &Path) -> Result<String, ()> {
    listing_bundle_name(&archive_listing(archive, "-tzf")?)
}

fn validate_archive_contents(archive: &Path) -> Result<(), ()> {
    // Check the archived mode as well: the OS can clear privilege bits during
    // extraction, and the file walk then sees only the resulting mode.
    archive_unpacked_size(&archive_listing(archive, "-tvzf")?).map(|_| ())
}

fn archive_unpacked_size(bytes: &[u8]) -> Result<u64, ()> {
    let mut total = 0u64;
    for entry in std::str::from_utf8(bytes).map_err(|_| ())?.lines() {
        let mode = entry.as_bytes().get(..10).ok_or(())?;
        if !matches!(mode[0], b'-' | b'd' | b'l')
            || matches!(mode[3], b's' | b'S')
            || matches!(mode[6], b's' | b'S')
        {
            return Err(());
        }
        // bsdtar with --numeric-owner lists mode, link count, UID, GID and
        // logical size before the date and printable pathname.
        let size = entry
            .split_ascii_whitespace()
            .nth(4)
            .ok_or(())?
            .parse::<u64>()
            .map_err(|_| ())?;
        total = total
            .checked_add(size)
            .filter(|total| *total <= MAX_UNPACKED_SIZE)
            .ok_or(())?;
    }
    Ok(total)
}

fn archive_listing(archive: &Path, flags: &str) -> Result<Vec<u8>, ()> {
    let mut child = tool("/usr/bin/tar")
        .arg("--numeric-owner")
        .arg(flags)
        .arg(archive)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| ())?;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .ok_or(())?
        .take(MAX_LISTING + 1)
        .read_to_end(&mut bytes);
    if read.is_err() || bytes.len() as u64 > MAX_LISTING {
        let _ = child.kill();
        let _ = child.wait();
        return Err(());
    }
    if !child.wait().map_err(|_| ())?.success() {
        return Err(());
    }
    Ok(bytes)
}

fn listing_bundle_name(bytes: &[u8]) -> Result<String, ()> {
    let listing = std::str::from_utf8(bytes).map_err(|_| ())?;
    let mut bundle = None;
    for entry in listing.lines() {
        // Without -P, bsdtar rejects dot-dot components but strips leading
        // slashes during extraction. List first to reject both. bsdtar escapes
        // nonprintable bytes and backslashes in listings.
        if entry.starts_with('/') || entry.contains('\\') || entry.chars().any(char::is_control) {
            return Err(());
        }
        let mut parts = entry.trim_end_matches('/').split('/');
        let first = parts
            .next()
            .filter(|name| {
                name.strip_suffix(".app")
                    .is_some_and(|stem| !stem.is_empty())
            })
            .ok_or(())?;
        if parts.any(|part| matches!(part, "" | "." | ".."))
            || bundle.get_or_insert(first) != &first
        {
            return Err(());
        }
    }
    bundle.map(str::to_owned).ok_or(())
}

fn validate(
    extracted: &Path,
    staged: &Path,
    current: &Path,
    exe: &OsStr,
    version: &str,
) -> Result<(), ()> {
    if fs::read_dir(extracted).map_err(|_| ())?.count() != 1
        || !directory(staged)?
        || !directory(&staged.join("Contents"))?
        || !directory(&staged.join("Contents/MacOS"))?
    {
        return Err(());
    }
    let root = staged.canonicalize().map_err(|_| ())?;
    validate_and_normalize_files(&root, &root)?;
    let plist = root.join("Contents/Info.plist");
    let metadata = fs::symlink_metadata(root.join("Contents/MacOS").join(exe)).map_err(|_| ())?;
    if !metadata.is_file()
        || metadata.permissions().mode() & 0o111 == 0
        || !fs::symlink_metadata(&plist).map_err(|_| ())?.is_file()
        || plist_value(&plist, "CFBundleIdentifier")?
            != plist_value(&current.join("Contents/Info.plist"), "CFBundleIdentifier")?
        || plist_value(&plist, "CFBundleShortVersionString")? != version.as_bytes()
        || plist_value(&plist, "CFBundleExecutable")? != exe.as_bytes()
        || !tool("/usr/bin/codesign")
            .args(["--verify", "--strict", "--deep"])
            .arg(&root)
            .status()
            .map_err(|_| ())?
            .success()
    {
        return Err(());
    }
    Ok(())
}

fn directory(path: &Path) -> Result<bool, ()> {
    Ok(fs::symlink_metadata(path).map_err(|_| ())?.is_dir())
}

fn validate_and_normalize_files(root: &Path, path: &Path) -> Result<(), ()> {
    let metadata = fs::symlink_metadata(path).map_err(|_| ())?;
    let mode = metadata.permissions().mode();
    if mode & 0o6000 != 0 {
        return Err(());
    }
    if metadata.is_symlink() {
        resolve_link(root, path, &mut 40)?;
        if !path.canonicalize().map_err(|_| ())?.starts_with(root) {
            return Err(());
        }
        return Ok(());
    }
    if !metadata.is_dir() && !metadata.is_file() {
        return Err(());
    }
    if mode & 0o022 != 0 {
        fs::set_permissions(path, fs::Permissions::from_mode(mode & !0o022)).map_err(|_| ())?;
    }
    if metadata.is_dir() {
        for entry in fs::read_dir(path).map_err(|_| ())? {
            validate_and_normalize_files(root, &entry.map_err(|_| ())?.path())?;
        }
    }
    Ok(())
}

fn resolve_link(root: &Path, link: &Path, remaining: &mut u32) -> Result<PathBuf, ()> {
    use std::path::Component;

    *remaining = remaining.checked_sub(1).ok_or(())?;
    let target = fs::read_link(link).map_err(|_| ())?;
    let mut resolved = link.parent().ok_or(())?.to_path_buf();
    for component in target.components() {
        match component {
            Component::Normal(name) => {
                resolved.push(name);
                if fs::symlink_metadata(&resolved)
                    .map_err(|_| ())?
                    .is_symlink()
                {
                    resolved = resolve_link(root, &resolved, remaining)?;
                }
            }
            Component::CurDir => {}
            Component::ParentDir if resolved != root => {
                resolved.pop();
            }
            _ => return Err(()),
        }
    }
    Ok(resolved)
}

fn plist_value(plist: &Path, key: &str) -> Result<Vec<u8>, ()> {
    let output = tool("/usr/bin/plutil")
        .args(["-extract", key, "raw", "-n", "-o", "-"])
        .arg(plist)
        .output()
        .map_err(|_| ())?;
    if output.status.success() && !output.stdout.is_empty() {
        Ok(output.stdout)
    } else {
        Err(())
    }
}

fn swap(from: &Path, to: &Path) -> io::Result<()> {
    unsafe extern "C" {
        fn renamex_np(
            from: *const std::ffi::c_char,
            to: *const std::ffi::c_char,
            flags: u32,
        ) -> c_int;
    }
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    // Both C strings live through the call and renamex_np only reads them.
    if unsafe { renamex_np(from.as_ptr(), to.as_ptr(), RENAME_SWAP) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[derive(Debug)]
enum ReplacementError {
    Install(io::Error),
    Launch,
    Restore(PathBuf),
}

fn kept_backup_message(path: &Path) -> String {
    format!("이전 앱을 원래 위치로 되돌리지 못했습니다. 이전 앱은 {}에 있습니다. 해당 위치에서 이전 앱을 복원하거나 새 버전을 직접 설치해 주세요.", path.display())
}

fn replace(
    current: &Path,
    staged: &Path,
    backup: &Path,
    mut swap: impl FnMut(&Path, &Path) -> io::Result<()>,
    mut rename: impl FnMut(&Path, &Path) -> io::Result<()>,
    launch: impl FnOnce() -> io::Result<()>,
) -> Result<(), ReplacementError> {
    match swap(staged, current) {
        Ok(()) => {
            if launch().is_err() {
                swap(staged, current).map_err(|_| ReplacementError::Restore(staged.into()))?;
                return Err(ReplacementError::Launch);
            }
        }
        Err(error) if matches!(error.raw_os_error(), Some(ENOTSUP | EINVAL | EXDEV)) => {
            rename(current, backup).map_err(ReplacementError::Install)?;
            if let Err(error) = rename(staged, current) {
                rename(backup, current).map_err(|_| ReplacementError::Restore(backup.into()))?;
                return Err(ReplacementError::Install(error));
            }
            if launch().is_err() {
                rename(current, staged)
                    .and_then(|()| rename(backup, current))
                    .map_err(|_| ReplacementError::Restore(backup.into()))?;
                return Err(ReplacementError::Launch);
            }
        }
        Err(error) => return Err(ReplacementError::Install(error)),
    }
    Ok(())
}
