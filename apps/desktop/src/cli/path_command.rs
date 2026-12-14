//! The command on PATH for the agent CLI (#585): a small launcher that runs
//! this install's `rhythm cli`, so an agent can type `rhythm today`. It is
//! written while the `cli` extension is on and removed when it is off: at
//! every launch (a moved app or AppImage gets a fresh path) and when the
//! switch changes. A validation build writes `rhythm-validation` instead, so
//! it never touches the production command.
//!
//! macOS and Linux: an `sh` script in `~/.local/bin`. Windows: a `.cmd` file
//! in a `bin` folder beside the executable (the install folder itself holds
//! DLLs that must not be on PATH), whose folder is added to the user's
//! `Path`. Only a launcher with Rhythm's marker line is ever replaced or
//! removed; any other file of that name is left alone and reported. Whether
//! the folder is on the user's PATH is not checked: a GUI app does not see the
//! shell's PATH (user decision), so settings show the full command too.
//!
//! The same sync places the agent skill (`super::skill`), which follows the
//! same switch and the same ownership rule.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
};

/// What the launcher looks like after [`sync`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// The launcher is in place (and on Windows its folder in `Path`).
    Installed,
    /// The extension is off, and no launcher of Rhythm's is left.
    Removed,
    /// Another file has the launcher's name; it stays as it is.
    Taken,
    Failed(String),
    /// The agent the skill is for has no folder, so nothing was written
    /// (skills only).
    NoAgent,
}

/// The launcher's state and where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Status {
    pub(crate) state: State,
    /// The command name an agent types.
    pub(crate) name: String,
    /// The launcher's full path, `None` if it has none (no home folder).
    pub(crate) launcher: Option<PathBuf>,
    /// This install's own command, which works without the launcher.
    pub(crate) direct: Option<String>,
    /// The agent skill, one per agent.
    pub(crate) skills: Vec<super::skill::Skill>,
}

/// Launch-time and settings syncs may overlap; the files are written one at
/// a time.
static SYNC: Mutex<()> = Mutex::new(());

/// Writes the launcher when `enabled`, otherwise removes Rhythm's own, and
/// says how it stands. Never fails: a problem is the returned state.
pub(crate) fn sync(enabled: bool) -> Status {
    let target = target();
    let folder = folder(target.as_deref());
    sync_in(target, folder, super::skill::home(), enabled)
}

/// [`sync`] for the app at `target`, with the launcher in `folder` and the
/// agents' folders in `home`.
fn sync_in(
    target: Result<PathBuf, String>,
    folder: Option<PathBuf>,
    home: Option<PathBuf>,
    enabled: bool,
) -> Status {
    let _turn = SYNC.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let name = name();
    let launcher = folder.map(|folder| folder.join(file_name(&name)));
    let direct = direct(target.as_deref().ok());
    let state = match (&launcher, &target) {
        (None, _) => State::Failed("명령을 둘 폴더를 찾지 못했습니다.".into()),
        (Some(launcher), _) if !enabled => remove(launcher),
        (Some(_), Err(error)) => State::Failed(error.clone()),
        (Some(launcher), Ok(target)) => match script(target, cfg!(windows)) {
            None => State::Failed("앱 경로에 명령에 쓸 수 없는 문자가 있습니다.".into()),
            Some(script) => install(launcher, &script),
        },
    };
    #[cfg(windows)]
    let state = path_entry(state, launcher.as_deref(), enabled);
    let skills = super::skill::sync(home.as_deref(), &name, direct.as_deref(), enabled);
    Status {
        state,
        name,
        launcher,
        direct,
        skills,
    }
}

/// `rhythm`, or `rhythm-validation` for a validation build.
pub(super) fn name() -> String {
    crate::PRODUCT_NAME.to_lowercase().replace(' ', "-")
}

fn file_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.cmd")
    } else {
        name.to_owned()
    }
}

/// This install's own command for the app at `target`, quoted for the
/// platform's shell.
fn direct(target: Option<&Path>) -> Option<String> {
    target.and_then(|target| quoted(target, cfg!(windows)).map(|target| format!("{target} cli")))
}

/// [`direct`] for this install.
pub(super) fn this_direct() -> Option<String> {
    direct(target().ok().as_deref())
}

/// What the launcher runs: the AppImage itself, not its mount, which changes
/// at every start.
fn target() -> Result<PathBuf, String> {
    #[cfg(target_os = "linux")]
    if let Some(image) = crate::appimage::running() {
        return Ok(image);
    }
    std::env::current_exe().map_err(|error| format!("앱 경로를 찾지 못했습니다: {error}"))
}

/// The launcher's folder. Tests use their own, never the user's.
fn folder(target: Result<&Path, &String>) -> Option<PathBuf> {
    if cfg!(test) {
        return Some(test_folder());
    }
    if cfg!(windows) {
        return target.ok()?.parent().map(|folder| folder.join("bin"));
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    home.is_absolute().then(|| home.join(".local/bin"))
}

/// The folder every test build writes its launcher to; the view test that
/// turns `cli` on removes it when it is done.
pub(crate) fn test_folder() -> PathBuf {
    std::env::temp_dir().join(format!("rhythm-path-command-{}", std::process::id()))
}

/// The line that marks a launcher (or a skill) as Rhythm's own.
pub(super) fn marker() -> String {
    format!(
        "Written by Rhythm ({}) for its agent CLI; Rhythm replaces or removes this file.",
        crate::IDENTIFIER
    )
}

/// The answer when the app has gone, in the CLI's own reply format, with
/// the Korean as JSON escapes so that no console code page can garble it.
fn gone_reply() -> String {
    let message = "Rhythm 앱을 찾을 수 없습니다. 앱을 옮겼다면 한 번 실행해 주세요.";
    let mut escaped = String::new();
    for unit in message.encode_utf16() {
        match unit {
            0x20..=0x7e => escaped.push(unit as u8 as char),
            _ => escaped.push_str(&format!("\\u{unit:04x}")),
        }
    }
    format!(r#"{{"schema":1,"error":{{"code":"unavailable","message":"{escaped}"}}}}"#)
}

/// The launcher for `target`, a `.cmd` file for Windows; `None` for a path
/// it cannot hold safely.
fn script(target: &Path, windows: bool) -> Option<String> {
    let target = quoted(target, windows)?;
    let (marker, gone) = (marker(), gone_reply());
    Some(if windows {
        // `%` would expand even inside quotes; `quoted` refused it. The
        // reply has no parentheses, which would close the block.
        format!(
            "@echo off\r\n\
             rem {marker}\r\n\
             if not exist {target} (\r\n\
             echo {gone}\r\n\
             exit /b 1\r\n\
             )\r\n\
             {target} cli %*\r\n\
             exit /b %ERRORLEVEL%\r\n"
        )
    } else {
        format!(
            "#!/bin/sh\n\
             # {marker}\n\
             if [ ! -x {target} ]; then\n\
             \techo '{gone}'\n\
             \texit 1\n\
             fi\n\
             exec {target} cli \"$@\"\n"
        )
    })
}

/// `path` quoted for the launcher's shell (`cmd` for Windows); `None` for a
/// control character (or, for `cmd`, a `%` or `"`).
fn quoted(path: &Path, windows: bool) -> Option<String> {
    let path = path.to_str()?;
    if path.chars().any(char::is_control) {
        return None;
    }
    if windows {
        (!path.contains(['%', '"'])).then(|| format!("\"{path}\""))
    } else {
        Some(format!("'{}'", path.replace('\'', r"'\''")))
    }
}

fn owned(contents: &[u8]) -> bool {
    String::from_utf8_lossy(contents).contains(&marker())
}

/// What is at `launcher` now: nothing, Rhythm's launcher, or another file.
pub(super) enum Found {
    Nothing,
    Ours(Vec<u8>),
    Other,
}

pub(super) fn found(launcher: &Path) -> Result<Found, String> {
    match fs::symlink_metadata(launcher) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Found::Nothing),
        Err(error) => Err(error.to_string()),
        // A link or folder is never Rhythm's.
        Ok(metadata) if !metadata.is_file() => Ok(Found::Other),
        Ok(_) => {
            let contents = fs::read(launcher).map_err(|error| error.to_string())?;
            Ok(if owned(&contents) {
                Found::Ours(contents)
            } else {
                Found::Other
            })
        }
    }
}

fn install(launcher: &Path, script: &str) -> State {
    let written = match found(launcher) {
        Err(error) => Err(error),
        Ok(Found::Other) => return State::Taken,
        Ok(Found::Ours(current)) if current == script.as_bytes() => Ok(()),
        Ok(Found::Nothing | Found::Ours(_)) => write(launcher, script, true),
    };
    match written {
        Ok(()) => State::Installed,
        Err(error) => State::Failed(format!("명령을 쓰지 못했습니다: {error}")),
    }
}

/// Writes beside the launcher and renames over it, so a caller never runs
/// (or reads) half a file. An `executable` file gets mode 0755 on Unix.
pub(super) fn write(launcher: &Path, script: &str, executable: bool) -> Result<(), String> {
    let folder = launcher.parent().expect("the launcher has a folder");
    fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    let mut partial = launcher.as_os_str().to_owned();
    partial.push(".partial");
    let partial = PathBuf::from(partial);
    fs::write(&partial, script).map_err(|error| error.to_string())?;
    #[cfg(not(unix))]
    let _ = executable;
    #[cfg(unix)]
    if executable {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&partial, fs::Permissions::from_mode(0o755))
            .map_err(|error| error.to_string())?;
    }
    fs::rename(&partial, launcher).map_err(|error| error.to_string())
}

fn remove(launcher: &Path) -> State {
    match found(launcher) {
        Ok(Found::Ours(_)) => match fs::remove_file(launcher) {
            Ok(()) => State::Removed,
            Err(error) => State::Failed(format!("명령을 지우지 못했습니다: {error}")),
        },
        Ok(Found::Nothing | Found::Other) => State::Removed,
        Err(error) => State::Failed(format!("명령을 확인하지 못했습니다: {error}")),
    }
}

/// Adds the launcher's folder to the user's `Path` once it is installed, and
/// takes it out (with the folder, if empty) once it is removed. Tests never
/// touch the real `Path`.
#[cfg(windows)]
fn path_entry(state: State, launcher: Option<&Path>, enabled: bool) -> State {
    let Some(folder) = launcher.and_then(Path::parent) else {
        return state;
    };
    if cfg!(test) {
        return state;
    }
    match (state, enabled) {
        (State::Installed, true) => match rhythm_core::windows_path::add(folder) {
            Ok(()) => State::Installed,
            Err(error) => State::Failed(error),
        },
        (State::Removed, false) => {
            let _ = fs::remove_dir(folder);
            match rhythm_core::windows_path::remove(folder) {
                Ok(()) => State::Removed,
                Err(error) => State::Failed(error),
            }
        }
        (state, _) => state,
    }
}

/// `rhythm --remove-cli-command`, which the Windows uninstaller runs before
/// it deletes the app (not for an update): removes the launcher, its `Path`
/// entry and the agent skills. Returns the exit status.
#[cfg(windows)]
pub(crate) fn uninstall() -> i32 {
    let status = sync(false);
    let removed = std::iter::once(&status.state)
        .chain(status.skills.iter().map(|skill| &skill.state))
        .all(|state| *state == State::Removed);
    if removed {
        0
    } else {
        1
    }
}

#[cfg(test)]
mod tests;
