//! Installer launch follows tauri-plugin-updater 2.14.1 (MIT OR Apache-2.0,
//! MIT notice in assets/licenses/Tauri-template-MIT.txt).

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

#[cfg(windows)]
pub(super) fn install(file_name: &str, bytes: &[u8]) -> Result<(), String> {
    use super::InstallDir;
    use windows::{
        core::{w, PCWSTR},
        Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOW},
    };
    let name = installer_name(file_name)?;
    let temp = std::env::var_os("TEMP")
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or(STAGE_FAILED)?;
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
    use super::{installer_name, launch_result, INVALID_NAME, LAUNCH_FAILED, PARAMETERS};

    #[test]
    fn updater_parameters_are_passive_and_relaunch_without_arguments() {
        assert_eq!(PARAMETERS, "/P /UPDATE /R");
    }

    #[test]
    fn name_is_one_executable_in_the_temporary_folder() {
        let name = "Rhythm GPUI_3.0.0_x64-setup.exe";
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
