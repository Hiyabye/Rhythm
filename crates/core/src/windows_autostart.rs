//! Per-user Windows login entry. Never touches machine-wide startup entries.
use std::path::{Path, PathBuf};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::{
            RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
            RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_BINARY,
            REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, REG_SZ, REG_VALUE_TYPE,
        },
    },
};

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const APPROVED: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");

/// Null-terminated UTF-16 name of this build's `Run` and `StartupApproved`
/// value. `core::lifecycle` decides the name from the bundle identifier so a
/// validation build cannot touch the installed app's entry.
struct ValueName(Vec<u16>);

impl ValueName {
    fn new(name: &str) -> Self {
        Self(name.encode_utf16().chain(std::iter::once(0)).collect())
    }

    fn as_pcwstr(&self) -> PCWSTR {
        PCWSTR::from_raw(self.0.as_ptr())
    }
}

/// Exact per-user values, including a registered but Windows-disabled entry.
pub struct Snapshot {
    name: ValueName,
    run: Option<(REG_VALUE_TYPE, Vec<u8>)>,
    approved: Option<(REG_VALUE_TYPE, Vec<u8>)>,
}

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn open(path: PCWSTR, access: REG_SAM_FLAGS, create: bool) -> Result<Option<Key>, String> {
    let mut key = HKEY::default();
    let code = unsafe {
        if create {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                path,
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                access,
                None,
                &mut key,
                None,
            )
        } else {
            RegOpenKeyExW(HKEY_CURRENT_USER, path, None, access, &mut key)
        }
    };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if code != ERROR_SUCCESS {
        return Err(format!("Windows 설정 오류 {}", code.0));
    }
    Ok(Some(Key(key)))
}

fn read(key: &Key, name: &ValueName) -> Result<Option<(REG_VALUE_TYPE, Vec<u8>)>, String> {
    let mut size = 0u32;
    let mut kind = REG_VALUE_TYPE::default();
    let code = unsafe {
        RegQueryValueExW(
            key.0,
            name.as_pcwstr(),
            None,
            Some(&mut kind),
            None,
            Some(&mut size),
        )
    };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if code != ERROR_SUCCESS || size > 65536 {
        return Err("자동 시작 설정을 읽지 못했습니다.".into());
    }
    let mut bytes = vec![0u8; size as usize];
    let code = unsafe {
        RegQueryValueExW(
            key.0,
            name.as_pcwstr(),
            None,
            Some(&mut kind),
            Some(bytes.as_mut_ptr()),
            Some(&mut size),
        )
    };
    if code != ERROR_SUCCESS || size as usize > bytes.len() {
        return Err("자동 시작 설정을 읽지 못했습니다.".into());
    }
    bytes.truncate(size as usize);
    Ok(Some((kind, bytes)))
}

fn read_path(path: PCWSTR, name: &ValueName) -> Result<Option<(REG_VALUE_TYPE, Vec<u8>)>, String> {
    match open(path, KEY_QUERY_VALUE, false)? {
        Some(key) => read(&key, name),
        None => Ok(None),
    }
}

fn write(key: &Key, name: &ValueName, kind: REG_VALUE_TYPE, bytes: &[u8]) -> Result<(), String> {
    let code = unsafe { RegSetValueExW(key.0, name.as_pcwstr(), None, kind, Some(bytes)) };
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("Windows 설정 오류 {}", code.0))
    }
}

fn delete(key: &Key, name: &ValueName) -> Result<(), String> {
    let code = unsafe { RegDeleteValueW(key.0, name.as_pcwstr()) };
    if code == ERROR_SUCCESS || code == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err(format!("Windows 설정 오류 {}", code.0))
    }
}

fn executable_command(path: &Path) -> Result<String, String> {
    let path = path.to_str().ok_or("실행 파일 경로를 읽지 못했습니다.")?;
    if path.contains('"') {
        return Err("실행 파일 경로가 올바르지 않습니다.".into());
    }
    Ok(format!("\"{path}\" --autostart"))
}

fn registry_string(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 2 || !bytes.len().is_multiple_of(2) {
        return None;
    }
    let mut words: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b))
        .collect();
    if words.pop() != Some(0) || words.contains(&0) {
        return None;
    }
    String::from_utf16(&words).ok()
}

fn command_bytes(command: &str) -> Vec<u8> {
    command
        .encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn registered_command(name: &ValueName) -> Result<Option<String>, String> {
    let Some(key) = open(RUN, KEY_QUERY_VALUE, false)? else {
        return Ok(None);
    };
    let Some((kind, data)) = read(&key, name)? else {
        return Ok(None);
    };
    if kind != REG_SZ {
        return Err("자동 시작 항목의 형식이 올바르지 않습니다.".into());
    }
    registry_string(&data)
        .map(Some)
        .ok_or_else(|| "자동 시작 항목의 형식이 올바르지 않습니다.".into())
}

fn approval_entry(name: &ValueName) -> Result<Option<Vec<u8>>, String> {
    let Some(key) = open(APPROVED, KEY_QUERY_VALUE, false)? else {
        return Ok(None);
    };
    let Some((kind, bytes)) = read(&key, name)? else {
        return Ok(None);
    };
    if kind != REG_BINARY {
        return Err("Windows 시작 앱 상태를 확인하지 못했습니다.".into());
    }
    approval_flag(&bytes)?;
    Ok(Some(bytes))
}

fn approval_flag(bytes: &[u8]) -> Result<bool, String> {
    if bytes.len() != 12 {
        return Err("Windows 시작 앱 상태를 확인하지 못했습니다.".into());
    }
    match bytes[0] {
        2 | 6 => Ok(true),
        3 | 7 => Ok(false),
        _ => Err("Windows 시작 앱 상태를 확인하지 못했습니다.".into()),
    }
}

fn approval_state(name: &ValueName) -> Result<bool, String> {
    match approval_entry(name)? {
        None => Ok(true),
        Some(bytes) => approval_flag(&bytes),
    }
}

fn current_exe() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| e.to_string())
}

/// Who a `Run` value under this build's name belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    /// It starts this executable.
    Ours,
    /// It starts an executable of the same file name at another absolute
    /// path: this app moved, was reinstalled elsewhere or left a v2.x entry.
    /// It does not start this executable, so it reads as off, and a change
    /// takes it over.
    StaleOurs,
    /// Anything else, which is never read as ours or overwritten.
    Foreign,
}

/// Classifies a registered `Run` command against the current executable.
/// Only the exact form this module writes, `"<absolute path>" --autostart`,
/// can be ours; the comparison ignores ASCII case as Windows paths do.
fn owner(command: &str, current_exe: &Path) -> Owner {
    if executable_command(current_exe).is_ok_and(|current| command.eq_ignore_ascii_case(&current)) {
        return Owner::Ours;
    }
    let Some(path) = command
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix("\" --autostart"))
    else {
        return Owner::Foreign;
    };
    fn file_name(path: &Path) -> Option<&str> {
        path.file_name().and_then(|name| name.to_str())
    }
    let same_name = file_name(Path::new(path))
        .zip(file_name(current_exe))
        .is_some_and(|(registered, current)| registered.eq_ignore_ascii_case(current));
    if !path.contains('"') && Path::new(path).is_absolute() && same_name {
        Owner::StaleOurs
    } else {
        Owner::Foreign
    }
}

/// The owner of the registered entry, or `None` without one. Another
/// program's entry under this name is an error: Rhythm neither reports it as
/// its own nor takes it over.
fn registration(name: &ValueName, current_exe: &Path) -> Result<Option<Owner>, String> {
    match registered_command(name)?.map(|command| owner(&command, current_exe)) {
        Some(Owner::Foreign) => Err("다른 실행 파일이 이 자동 시작 항목을 사용하고 있습니다. Windows 시작 앱 설정을 확인해 주세요.".into()),
        owner => Ok(owner),
    }
}

fn status_of(name: &ValueName) -> Result<bool, String> {
    if registration(name, &current_exe()?)? != Some(Owner::Ours) {
        return Ok(false);
    }
    approval_state(name)
}

pub fn status(name: &str) -> Result<bool, String> {
    status_of(&ValueName::new(name))
}

fn snapshot_of(name: &ValueName) -> Result<Snapshot, String> {
    // Do not take over another program's entry; a stale one of ours is
    // recorded as it is, so a rollback writes it back. The StartupApproved
    // value is recorded as raw bytes and checked only when turning on, so a
    // leftover value Windows wrote in another form never blocks a removal.
    registration(name, &current_exe()?)?;
    Ok(Snapshot {
        run: read_path(RUN, name)?,
        approved: read_path(APPROVED, name)?,
        name: ValueName(name.0.clone()),
    })
}

impl Snapshot {
    /// Whether a `Run` value of this app (current or stale) was there.
    pub fn registered(&self) -> bool {
        self.run.is_some()
    }
}

pub fn snapshot(name: &str) -> Result<Snapshot, String> {
    snapshot_of(&ValueName::new(name))
}

fn restore_value(
    path: PCWSTR,
    name: &ValueName,
    value: &Option<(REG_VALUE_TYPE, Vec<u8>)>,
) -> Result<(), String> {
    let Some(key) = open(path, KEY_QUERY_VALUE | KEY_SET_VALUE, value.is_some())? else {
        return Ok(());
    };
    match value {
        Some((kind, bytes)) => write(&key, name, *kind, bytes),
        None => delete(&key, name),
    }
}

pub fn restore(snapshot: &Snapshot) -> Result<(), String> {
    // A third party may have taken the name since snapshot; never overwrite it.
    registration(&snapshot.name, &current_exe()?)?;
    let run_result = restore_value(RUN, &snapshot.name, &snapshot.run);
    let approval_result = restore_value(APPROVED, &snapshot.name, &snapshot.approved);
    run_result?;
    approval_result?;
    if read_path(RUN, &snapshot.name)? != snapshot.run
        || read_path(APPROVED, &snapshot.name)? != snapshot.approved
    {
        return Err("이전 자동 시작 상태가 완전히 복구되지 않았습니다.".into());
    }
    Ok(())
}

pub fn set(name: &str, enabled: bool) -> Result<bool, String> {
    let name = ValueName::new(name);
    let command = executable_command(&current_exe()?)?;
    let before = snapshot_of(&name)?;
    let existed = before.run.is_some();
    if !enabled && !existed {
        return Ok(false);
    }
    // Read and validate the OS override before changing anything.
    let approval_disabled =
        enabled && approval_entry(&name)?.is_some_and(|entry| matches!(entry[0], 3 | 7));
    let run = open(RUN, KEY_QUERY_VALUE | KEY_SET_VALUE, enabled)?
        .ok_or("자동 시작 설정을 열지 못했습니다.")?;
    if enabled {
        write(&run, &name, REG_SZ, &command_bytes(&command))?;
    } else {
        delete(&run, &name)?;
    }
    let operation = (|| -> Result<bool, String> {
        if approval_disabled {
            // This per-user encoding matches the previous auto-launch library.
            // It is changed only for this entry after the user turns it on.
            let key = open(APPROVED, KEY_QUERY_VALUE | KEY_SET_VALUE, false)?
                .ok_or("Windows 시작 앱 상태를 열지 못했습니다.")?;
            write(
                &key,
                &name,
                REG_BINARY,
                &[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            )?;
        }
        let actual = status_of(&name)?;
        if actual != enabled {
            return Err("Windows가 자동 시작 변경을 반영하지 않았습니다.".into());
        }
        Ok(actual)
    })();
    if let Err(error) = operation {
        if restore(&before).is_err() {
            return Err(format!("{error} 이전 자동 시작 상태를 복구하지 못했습니다. Windows 시작 앱 설정을 확인해 주세요."));
        }
        return Err(error);
    }
    operation
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_command_quotes_path_and_uses_explicit_login_flag() {
        let path = Path::new(r"C:\Users\이름\Rhythm Folder\rhythm.exe");
        let command = executable_command(path).unwrap();
        assert_eq!(
            command,
            r#""C:\Users\이름\Rhythm Folder\rhythm.exe" --autostart"#
        );
        assert_eq!(registry_string(&command_bytes(&command)), Some(command));
        assert!(registry_string(&[0, 1, 0]).is_none());
        assert!(executable_command(Path::new("bad\"path")).is_err());
    }

    #[test]
    fn a_run_value_is_ours_stale_ours_or_foreign() {
        let current = Path::new(r"C:\Users\이름\AppData\Local\Rhythm\rhythm.exe");
        for (command, expected) in [
            (
                r#""C:\Users\이름\AppData\Local\Rhythm\rhythm.exe" --autostart"#,
                Owner::Ours,
            ),
            (
                r#""c:\users\이름\appdata\local\rhythm\RHYTHM.EXE" --autostart"#,
                Owner::Ours,
            ),
            // Moved, reinstalled elsewhere or left by a v2.x install.
            (
                r#""D:\Apps\Rhythm\rhythm.exe" --autostart"#,
                Owner::StaleOurs,
            ),
            (r#""C:\Old\Rhythm.EXE" --autostart"#, Owner::StaleOurs),
            (
                r#""\\server\share\rhythm.exe" --autostart"#,
                Owner::StaleOurs,
            ),
            // Another program, or not the exact form Rhythm writes.
            (r#""C:\Tools\other.exe" --autostart"#, Owner::Foreign),
            (r#""C:\Tools\rhythm.exe.bak" --autostart"#, Owner::Foreign),
            (r#""rhythm.exe" --autostart"#, Owner::Foreign),
            (r#""Apps\rhythm.exe" --autostart"#, Owner::Foreign),
            (r#""C:rhythm.exe" --autostart"#, Owner::Foreign),
            (r#"C:\Apps\rhythm.exe --autostart"#, Owner::Foreign),
            (r#""C:\Apps\rhythm.exe""#, Owner::Foreign),
            (
                r#""C:\Apps\rhythm.exe" --autostart --hidden"#,
                Owner::Foreign,
            ),
            (r#""C:\Apps\rhythm.exe" --hidden"#, Owner::Foreign),
            (r#""C:\Apps\rhythm.exe"  --autostart"#, Owner::Foreign),
            (r#""C:\Apps\rhythm.exe" --AUTOSTART"#, Owner::Foreign),
            (r#""C:\A" "B\rhythm.exe" --autostart"#, Owner::Foreign),
            (r#""C:\Apps\" --autostart"#, Owner::Foreign),
            ("", Owner::Foreign),
        ] {
            assert_eq!(owner(command, current), expected, "{command}");
        }
    }

    #[test]
    fn startup_approval_distinguishes_enabled_disabled_and_unknown() {
        let mut bytes = [0u8; 12];
        for (value, expected) in [(2, true), (6, true), (3, false), (7, false)] {
            bytes[0] = value;
            assert_eq!(approval_flag(&bytes).unwrap(), expected);
        }
        bytes[0] = 9;
        assert!(approval_flag(&bytes).is_err());
        assert!(approval_flag(&bytes[..3]).is_err());
    }
}
