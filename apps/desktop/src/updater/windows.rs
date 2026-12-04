//! Installer launch follows tauri-plugin-updater 2.14.1 (MIT OR Apache-2.0,
//! MIT notice in assets/licenses/Tauri-template-MIT.txt).

use super::INSTALL_DIR_PREFIX;

const PARAMETERS: &str = "/P /UPDATE /R";
const INVALID_NAME: &str = "업데이트 설치 파일 이름이 올바르지 않습니다.";
#[cfg(windows)]
const STAGE_FAILED: &str =
    "임시 폴더에 업데이트 파일을 준비하지 못했습니다. 현재 앱과 데이터는 그대로입니다.";
const LAUNCH_FAILED: &str =
    "업데이트 설치 파일을 실행하지 못했습니다. 현재 앱과 데이터는 그대로입니다.";

fn installer_name(name: &str) -> Result<&str, &'static str> {
    if !name.ends_with(".exe")
        || name.starts_with([' ', '.'])
        || name
            .chars()
            .any(|ch| ch.is_control() || r#"<>:"/\|?*"#.contains(ch))
    {
        return Err(INVALID_NAME);
    }
    // Win32 treats device names as special even with an extension.
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|suffix| {
                suffix.len() == 1 && suffix.as_bytes()[0].is_ascii_digit()
                    || matches!(suffix, "¹" | "²" | "³")
            })
    {
        return Err(INVALID_NAME);
    }
    Ok(name)
}

fn launch_result(result: isize) -> Result<(), &'static str> {
    if result <= 32 {
        Err(LAUNCH_FAILED)
    } else {
        Ok(())
    }
}

fn staging_owner(name: &str) -> Option<u32> {
    let (pid, sequence) = name.strip_prefix(INSTALL_DIR_PREFIX)?.split_once('-')?;
    let owner = pid.parse::<u32>().ok()?;
    let counter = sequence.parse::<u64>().ok()?;
    (owner != 0 && owner.to_string() == pid && counter.to_string() == sequence).then_some(owner)
}

#[cfg(windows)]
fn temp_root() -> Option<std::path::PathBuf> {
    std::env::var_os("TEMP")
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute())
}

#[cfg(windows)]
pub(crate) fn cleanup_staging() {
    use std::fs;
    let Some(root) = temp_root() else {
        return;
    };
    // Pin ancestors from the volume down so a custom TEMP path cannot
    // send cleanup through a junction or another reparse point.
    let ancestors: Vec<_> = root.ancestors().collect();
    let Ok(_pinned) = ancestors
        .iter()
        .rev()
        .map(|path| open_plain_directory(path))
        .collect::<std::io::Result<Vec<_>>>()
    else {
        return;
    };
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if let Some(pid) = name.to_str().and_then(staging_owner) {
            if owner_exited(pid) {
                let _ = remove_staging(&entry.path());
            }
        }
    }
}

#[cfg(windows)]
fn is_reparse(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt as _;
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
}

#[cfg(windows)]
fn open_plain_directory(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt as _};
    use windows::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    // Open the directory entry itself, and omit delete sharing to keep its
    // name in place until cleanup finishes inspecting its children.
    let directory = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
        .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(path)?;
    let metadata = directory.metadata()?;
    if !metadata.is_dir() || is_reparse(&metadata) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    Ok(directory)
}

#[cfg(windows)]
fn remove_staging(path: &std::path::Path) -> std::io::Result<()> {
    use std::fs;
    let directory = open_plain_directory(path)?;
    // The staging directory contains one installer, or is empty if writing
    // it never started. Leave unexpected contents alone and never recurse.
    let mut entries = fs::read_dir(path)?;
    if let Some(entry) = entries.next().transpose()? {
        let name = entry.file_name();
        let metadata = fs::symlink_metadata(entry.path())?;
        if entries.next().is_some()
            || name
                .to_str()
                .is_none_or(|name| installer_name(name).is_err())
            || !metadata.is_file()
            || is_reparse(&metadata)
        {
            return Ok(());
        }
        fs::remove_file(entry.path())?;
    }
    drop(entries);
    drop(directory);
    // RemoveDirectory removes the final entry itself if it became a junction.
    fs::remove_dir(path)
}

#[cfg(windows)]
fn owner_exited(pid: u32) -> bool {
    use windows::{
        core::HRESULT,
        Win32::{
            Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0},
            System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
        },
    };
    // Preserve stages belonging to a live process, including another profile.
    // Access denied or a reused PID can defer cleanup until a later launch.
    unsafe {
        match OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            Ok(process) => {
                let exited = WaitForSingleObject(process, 0) == WAIT_OBJECT_0;
                let _ = CloseHandle(process);
                exited
            }
            Err(error) => error.code() == HRESULT::from_win32(ERROR_INVALID_PARAMETER.0),
        }
    }
}

#[cfg(windows)]
pub(super) fn install(file_name: &str, bytes: &[u8]) -> Result<(), String> {
    use super::InstallDir;
    use windows::{
        core::{w, PCWSTR},
        Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOW},
    };
    let name = installer_name(file_name)?;
    let temp = temp_root().ok_or(STAGE_FAILED)?;
    let dir = InstallDir::new(&temp).map_err(|_| STAGE_FAILED)?;
    let file = dir.0.join(name);
    std::fs::write(&file, bytes).map_err(|_| STAGE_FAILED)?;
    let path = wide(&file);
    let work_dir = wide(&dir.0);
    let parameters: Vec<u16> = PARAMETERS.encode_utf16().chain([0]).collect();
    // ShellExecuteW reads the NUL-terminated buffers during this call.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(path.as_ptr()),
            PCWSTR(parameters.as_ptr()),
            PCWSTR(work_dir.as_ptr()),
            SW_SHOW,
        )
    };
    launch_result(result.0 as isize)?;
    // The installer owns execution now. It can still need its original file
    // after ShellExecuteW returns.
    dir.keep();
    Ok(())
}

#[cfg(windows)]
fn wide(path: &std::path::Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt as _;
    path.as_os_str().encode_wide().chain([0]).collect()
}

#[cfg(windows)]
pub(super) fn create_private_dir(path: &std::path::Path) -> std::io::Result<()> {
    use windows::{
        core::{w, PCWSTR},
        Win32::{
            Foundation::{LocalFree, HLOCAL},
            Security::{
                Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW,
                PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
            },
            Storage::FileSystem::CreateDirectoryW,
        },
    };
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    let path = wide(path);
    // Protect the DACL from parent inheritance. Owner and SYSTEM also get
    // access to child files, even when TEMP is configured outside the profile.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            w!("D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)"),
            1,
            &mut descriptor,
            None,
        )
        .map_err(|error| std::io::Error::from_raw_os_error(error.code().0 & 0xffff))?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: false.into(),
        };
        let result = CreateDirectoryW(PCWSTR(path.as_ptr()), Some(&attributes));
        let _ = LocalFree(Some(HLOCAL(descriptor.0)));
        result.map_err(|error| std::io::Error::from_raw_os_error(error.code().0 & 0xffff))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        installer_name, launch_result, staging_owner, INVALID_NAME, LAUNCH_FAILED, PARAMETERS,
    };

    #[test]
    fn cleanup_names_match_the_generated_prefix_and_numbers() {
        assert_eq!(staging_owner(".rhythm-update-18735-0"), Some(18735));
        assert_eq!(staging_owner(".rhythm-update-1-42"), Some(1));
        for name in [
            "rhythm-update-1-0",
            ".rhythm-update-test-0",
            ".rhythm-update-1-0.exe",
            ".rhythm-update-1-0-extra",
            ".rhythm-update-0-4",
            ".rhythm-update-01-2",
            ".rhythm-update-1-02",
            ".rhythm-update-1-+2",
            ".rhythm-update-4294967296-0",
            ".rhythm-update-8-18446744073709551616",
            ".rhythm-update-1-0/child",
        ] {
            assert_eq!(staging_owner(name), None, "{name}");
        }
    }

    #[test]
    fn updater_parameters_are_passive_and_relaunch_without_arguments() {
        assert_eq!(PARAMETERS, "/P /UPDATE /R");
    }

    #[test]
    fn name_is_one_executable_in_the_temporary_folder() {
        let name = "Rhythm Validation_3.0.0_x64-setup.exe";
        assert_eq!(installer_name(name), Ok(name));
        for bad in [
            ".exe",
            "dir/file.exe",
            "dir\\file.exe",
            "C:bad.exe",
            "Rhythm.zip",
            "NUL.exe",
            "COM¹.exe",
            "test.exe:payload.exe",
        ] {
            assert_eq!(installer_name(bad), Err(INVALID_NAME), "{bad}");
        }
    }

    #[test]
    fn shell_result_must_be_greater_than_32() {
        for result in [-1, 0, 2, 32] {
            assert_eq!(launch_result(result), Err(LAUNCH_FAILED));
        }
        assert_eq!(launch_result(33), Ok(()));
    }
}
