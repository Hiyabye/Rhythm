//! The OS login item (#344), named by `rhythm_core::lifecycle::autostart_name`
//! so a validation build never reads or replaces the production app's entry.
//! macOS writes the same LaunchAgent every release has written, so an
//! existing registration keeps working after an update; Windows reuses
//! `rhythm_core::windows_autostart`. It changes only on the user's switch and
//! is read back from the OS, never inferred from the stored preference.

use rhythm_core::{app::App as Rhythm, lifecycle::autostart_name};

fn entry() -> String {
    autostart_name(crate::IDENTIFIER)
}

fn error(action: &str, error: impl std::fmt::Display) -> String {
    eprintln!("Autostart ({action}): {error}");
    let place = if cfg!(windows) {
        "Windows 시작 앱 설정"
    } else {
        "운영체제의 로그인 항목 설정"
    };
    format!("로그인 시 자동 실행을 {action} 못했습니다. {place}과 앱 설치 위치를 확인해 주세요.")
}

/// Whether the OS will start this build at login.
pub(crate) fn status() -> Result<bool, String> {
    platform::status(&entry()).map_err(|e| error("확인하지", e))
}

/// Registers or removes the login item, then reads the OS state back.
fn set(enabled: bool) -> Result<(), String> {
    let action = if enabled { "켜지" } else { "끄지" };
    platform::set(&entry(), enabled).map_err(|e| error(action, e))?;
    if status()? != enabled {
        let action = if enabled {
            "등록하지"
        } else {
            "해제하지"
        };
        return Err(error(action, "운영체제가 변경을 반영하지 않았습니다."));
    }
    Ok(())
}

/// Whether `change` writes the OS entry: turning on from off, and every
/// turning off. A stale Windows entry of this app (another install path)
/// reads as off but can still start an old install at login, so turning off
/// always removes; removing nothing is a no-op.
fn writes(previous: bool, enabled: bool) -> bool {
    !enabled || !previous
}

/// The state `change` starts from. Turning off needs no readable state: a
/// Windows entry of this app whose StartupApproved value is in a form this
/// build cannot read still has to come off. `set` snapshots the raw entry
/// first, still refuses another program's, and reads the removal back; the
/// state counts as on, so a failed save restores the snapshot.
fn before(status: Result<bool, String>, enabled: bool) -> Result<bool, String> {
    match status {
        Err(_) if !enabled => Ok(true),
        status => status,
    }
}

/// Whether a failed save has an OS change to undo: the state changed, or a
/// stale Windows entry (`registered` while reading as off) was removed.
fn undoes(previous: bool, enabled: bool, registered: bool) -> bool {
    previous != enabled || registered
}

/// One change at a time, so a rollback never undoes a newer change.
static CHANGING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Changes the login item and the stored preference together, putting the OS
/// state back when the preference cannot be saved.
pub(crate) async fn change(app: &Rhythm, enabled: bool) -> Result<(), String> {
    let _changing = CHANGING.lock().await;
    let previous = before(status(), enabled)?;
    let written = writes(previous, enabled);
    #[cfg(windows)]
    let snapshot = if written {
        Some(rhythm_core::windows_autostart::snapshot(&entry()).map_err(|e| error("확인하지", e))?)
    } else {
        None
    };
    if written {
        set(enabled)?;
    }
    let Err(saved) = app.settings().set_launch_at_login(enabled).await else {
        return Ok(());
    };
    #[cfg(windows)]
    let registered = snapshot
        .as_ref()
        .is_some_and(rhythm_core::windows_autostart::Snapshot::registered);
    #[cfg(not(windows))]
    let registered = false;
    if !undoes(previous, enabled, registered) {
        return Err(saved);
    }
    #[cfg(windows)]
    let rollback = match &snapshot {
        Some(snapshot) => {
            rhythm_core::windows_autostart::restore(snapshot).map_err(|e| error("복구하지", e))
        }
        None => Ok(()),
    };
    #[cfg(not(windows))]
    let rollback = set(previous);
    Err(match rollback {
        Ok(()) => format!("{saved} 자동 실행은 이전 상태로 되돌렸습니다."),
        Err(rollback) => {
            eprintln!("Lifecycle: 자동 실행 롤백 실패: {rollback}");
            format!("{saved} {rollback} 자동 실행 상태를 직접 확인해 주세요.")
        }
    })
}

#[cfg(windows)]
mod platform {
    pub(super) use rhythm_core::windows_autostart::status;

    pub(super) fn set(name: &str, enabled: bool) -> Result<(), String> {
        rhythm_core::windows_autostart::set(name, enabled).map(|_| ())
    }
}

#[cfg(not(windows))]
mod platform {
    use std::path::{Path, PathBuf};

    fn agent(name: &str) -> Result<PathBuf, String> {
        let home = std::env::var_os("HOME").ok_or("홈 폴더를 찾지 못했습니다.")?;
        Ok(path(Path::new(&home), name))
    }

    pub(super) fn path(home: &Path, name: &str) -> PathBuf {
        home.join("Library/LaunchAgents")
            .join(format!("{name}.plist"))
    }

    /// The plugin's (auto-launch 0.6) test: the file exists.
    pub(super) fn status(name: &str) -> Result<bool, String> {
        Ok(agent(name)?.exists())
    }

    pub(super) fn set(name: &str, enabled: bool) -> Result<(), String> {
        let path = agent(name)?;
        if !enabled {
            return match std::fs::remove_file(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    Err(error.to_string())
                }
                _ => Ok(()),
            };
        }
        // The real binary, as the plugin records it, not a symlink to it.
        let exe = std::env::current_exe()
            .and_then(|exe| exe.canonicalize())
            .map_err(|error| error.to_string())?;
        let exe = exe.to_str().ok_or("실행 파일 경로를 읽지 못했습니다.")?;
        write(&path, &plist(name, exe)).map_err(|error| error.to_string())
    }

    /// Written beside and renamed over, so launchd never reads half a file.
    pub(super) fn write(path: &Path, contents: &str) -> std::io::Result<()> {
        let folder = path.parent().expect("the agent path has a folder");
        std::fs::create_dir_all(folder)?;
        let partial = path.with_extension("plist.partial");
        std::fs::write(&partial, contents)?;
        std::fs::rename(&partial, path)
    }

    /// The plugin's layout, so the entry it wrote and this one are the same;
    /// unlike it, the values are escaped.
    pub(super) fn plist(name: &str, exe: &str) -> String {
        let arguments = [exe, rhythm_core::lifecycle::AUTOSTART_ARG]
            .iter()
            .map(|argument| format!("<string>{}</string>", escape(argument)))
            .collect::<String>();
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n  \
             <dict>\n  \
             <key>Label</key>\n  \
             <string>{}</string>\n  \
             <key>AssociatedBundleIdentifiers</key>\n  \
             <array></array>\n  \
             <key>ProgramArguments</key>\n  \
             <array>{arguments}</array>\n  \
             <key>RunAtLoad</key>\n  \
             <true/>\n  \
             </dict>\n\
             </plist>",
            escape(name)
        )
    }

    fn escape(value: &str) -> String {
        value
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }
}

#[cfg(test)]
mod decision_tests {
    use super::{before, undoes, writes};

    #[test]
    fn an_unreadable_state_blocks_only_turning_on() {
        let unreadable = || Err::<bool, String>("unreadable".into());
        assert_eq!(before(unreadable(), false), Ok(true));
        assert!(before(unreadable(), true).is_err());
        for (state, enabled) in [(false, false), (true, true), (true, false)] {
            assert_eq!(before(Ok(state), enabled), Ok(state));
        }
    }

    #[test]
    fn turning_off_always_writes_and_turning_on_only_from_off() {
        // (previous, enabled) -> writes
        assert!(writes(false, true));
        assert!(!writes(true, true));
        assert!(writes(true, false));
        // Reads as off, yet a stale entry may be there to remove.
        assert!(writes(false, false));
    }

    #[test]
    fn only_a_real_change_is_rolled_back() {
        // (previous, enabled, registered) -> undoes
        assert!(undoes(false, true, false));
        assert!(undoes(true, false, true));
        // A stale entry was removed although the state read off before.
        assert!(undoes(false, false, true));
        // Nothing was there: nothing to undo or to claim as undone.
        assert!(!undoes(false, false, false));
    }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::platform::{path, plist, write};

    /// Byte for byte the file every release has written for an installed
    /// Rhythm, so an update finds the user's registration as it is.
    #[test]
    fn the_plist_matches_the_one_released_builds_wrote() {
        let released = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">
<plist version=\"1.0\">
  <dict>
  <key>Label</key>
  <string>Rhythm</string>
  <key>AssociatedBundleIdentifiers</key>
  <array></array>
  <key>ProgramArguments</key>
  <array><string>/Applications/Rhythm.app/Contents/MacOS/rhythm</string><string>--autostart</string></array>
  <key>RunAtLoad</key>
  <true/>
  </dict>
</plist>";
        assert_eq!(
            plist("Rhythm", "/Applications/Rhythm.app/Contents/MacOS/rhythm"),
            released
        );
    }

    #[test]
    fn markup_in_a_path_is_escaped() {
        let written = plist("Rhythm", "/Users/a&b/<x>/Rhythm.app/Contents/MacOS/rhythm");
        assert!(written.contains("<string>/Users/a&amp;b/&lt;x&gt;/Rhythm.app"));
    }

    #[test]
    fn this_build_writes_only_its_own_entry() {
        let name = super::entry();
        assert_eq!(name, crate::IDENTIFIER);
        let home = std::env::temp_dir().join(format!("rhythm-agent-{}", std::process::id()));
        let agent = path(&home, &name);
        write(&agent, &plist(&name, "/x/rhythm-desktop")).unwrap();
        let folder = home.join("Library/LaunchAgents");
        let files: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(files, [format!("{}.plist", crate::IDENTIFIER)]);
        std::fs::remove_dir_all(home).unwrap();
    }
}
