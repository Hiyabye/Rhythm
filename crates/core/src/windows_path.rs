//! The per-user `Path` entry for the agent CLI's command folder on Windows
//! (#585). Only `HKCU\Environment`'s `Path` value, and in it only the one
//! entry naming the folder; every other entry, the value's type and the
//! machine-wide `Path` stay as they are. The entry logic is plain string
//! work, so it is tested on every platform.

/// `value` with `folder` appended, or `None` when an entry already names it.
pub fn with_entry(value: &str, folder: &str) -> Option<String> {
    if value.split(';').any(|entry| same(entry, folder)) {
        return None;
    }
    let value = value.trim_end_matches(';');
    Some(if value.is_empty() {
        folder.to_owned()
    } else {
        format!("{value};{folder}")
    })
}

/// `value` without the entries that name `folder`, or `None` when none does.
pub fn without_entry(value: &str, folder: &str) -> Option<String> {
    let entries: Vec<&str> = value.split(';').collect();
    let kept: Vec<&str> = entries
        .iter()
        .copied()
        .filter(|entry| !same(entry, folder))
        .collect();
    (kept.len() != entries.len()).then(|| kept.join(";"))
}

/// Windows compares paths without case; an entry may be quoted or end in a
/// separator.
fn same(entry: &str, folder: &str) -> bool {
    let normal = |path: &str| {
        path.trim()
            .trim_matches('"')
            .trim_end_matches(['\\', '/'])
            .to_lowercase()
    };
    !entry.trim().is_empty() && normal(entry) == normal(folder)
}

#[cfg(windows)]
mod registry {
    use crate::windows_autostart::registry_string;
    use std::path::Path;
    use windows::{
        core::w,
        Win32::{
            Foundation::{ERROR_FILE_NOT_FOUND, LPARAM, WPARAM},
            System::Registry::{KEY_QUERY_VALUE, KEY_SET_VALUE},
            UI::WindowsAndMessaging::{
                SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
            },
        },
    };
    use windows_registry::{Type, CURRENT_USER};

    const ENVIRONMENT: &str = "Environment";
    const PATH: &str = "Path";

    /// Adds `folder` to the user's `Path` unless it is there.
    pub fn add(folder: &Path) -> Result<(), String> {
        change(folder, super::with_entry)
    }

    /// Removes `folder` from the user's `Path` if it is there.
    pub fn remove(folder: &Path) -> Result<(), String> {
        change(folder, super::without_entry)
    }

    fn change(folder: &Path, edit: fn(&str, &str) -> Option<String>) -> Result<(), String> {
        let folder = folder.to_str().ok_or("폴더 경로를 읽지 못했습니다.")?;
        let failed =
            |error: windows::core::Error| format!("PATH를 바꾸지 못했습니다: {}", error.code());
        let mut options = CURRENT_USER.options();
        options.access((KEY_QUERY_VALUE | KEY_SET_VALUE).0).create();
        let key = options.open(ENVIRONMENT).map_err(failed)?;
        let (kind, value) = match key.get_value(PATH) {
            Ok(value) => {
                let kind = value.ty();
                if !matches!(kind, Type::String | Type::ExpandString) {
                    return Err("PATH 값의 형식을 읽을 수 없어 바꾸지 않았습니다.".into());
                }
                let text = registry_string(&value.to_vec())
                    .ok_or("PATH 값을 읽을 수 없어 바꾸지 않았습니다.")?;
                (kind, text)
            }
            Err(error) if error.code() == ERROR_FILE_NOT_FOUND.to_hresult() => {
                (Type::ExpandString, String::new())
            }
            Err(error) => return Err(failed(error)),
        };
        let Some(value) = edit(&value, folder) else {
            return Ok(());
        };
        let bytes: Vec<u8> = value
            .encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        key.set_bytes(PATH, kind, &bytes).map_err(failed)?;
        // New terminals read the changed `Path`; a hung window cannot hold
        // this up for more than the timeout.
        let _ = unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(w!("Environment").as_ptr() as isize),
                SMTO_ABORTIFHUNG,
                5000,
                None,
            )
        };
        Ok(())
    }
}

#[cfg(windows)]
pub use registry::{add, remove};

#[cfg(test)]
mod tests {
    use super::*;

    const BIN: &str = r"C:\Users\a\AppData\Local\Programs\Rhythm\bin";

    #[test]
    fn the_folder_is_appended_once() {
        assert_eq!(with_entry("", BIN).as_deref(), Some(BIN));
        assert_eq!(
            with_entry(r"C:\tools;", BIN),
            Some(format!(r"C:\tools;{BIN}"))
        );
        assert_eq!(
            with_entry(r"%USERPROFILE%\bin", BIN),
            Some(format!(r"%USERPROFILE%\bin;{BIN}"))
        );
        for present in [
            format!(r"C:\tools;{BIN}"),
            format!("{};C:\\tools", BIN.to_uppercase()),
            format!(r#""{BIN}\""#),
        ] {
            assert_eq!(with_entry(&present, BIN), None, "{present}");
        }
    }

    #[test]
    fn only_the_folder_is_removed() {
        assert_eq!(without_entry(r"C:\tools", BIN), None);
        assert_eq!(
            without_entry(&format!(r"C:\tools;{BIN};D:\x"), BIN).as_deref(),
            Some(r"C:\tools;D:\x")
        );
        assert_eq!(
            without_entry(&format!(r"{}\;C:\tools", BIN.to_lowercase()), BIN).as_deref(),
            Some(r"C:\tools")
        );
        assert_eq!(without_entry(BIN, BIN).as_deref(), Some(""));
        // Another folder that only starts the same stays.
        assert_eq!(without_entry(&format!(r"{BIN}2"), BIN), None);
        // Empty entries are someone else's and stay too.
        assert_eq!(
            without_entry(&format!(r"C:\a;;{BIN}"), BIN).as_deref(),
            Some(r"C:\a;")
        );
    }
}
