//! The OS login item (#344), named by `rhythm_core::lifecycle::autostart_name`
//! so a validation build never reads or replaces the production app's entry.
//! macOS writes the same LaunchAgent every release has written, so an
//! existing registration keeps working after an update; Windows reuses
//! `rhythm_core::windows_autostart`; Linux writes an XDG autostart entry
//! (#647). It changes only on the user's switch and is read back from the
//! OS, never inferred from the stored preference.

use rhythm_core::{app::App as Rhythm, lifecycle::autostart_name};

fn entry() -> String {
    if cfg!(any(windows, target_os = "macos")) {
        autostart_name(crate::IDENTIFIER)
    } else {
        // No release ever wrote a Linux entry, so the production build takes
        // its identifier as well instead of the legacy name.
        crate::IDENTIFIER.into()
    }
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

#[cfg(target_os = "macos")]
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

/// An XDG autostart entry, which GNOME, KDE and the other desktops start at
/// login: `$XDG_CONFIG_HOME/autostart/<name>.desktop`, by default under
/// `~/.config`.
#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    use std::path::{Path, PathBuf};

    fn entry(name: &str) -> Result<PathBuf, String> {
        // The spec ignores a relative XDG_CONFIG_HOME.
        let config = match std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from) {
            Some(config) if config.is_absolute() => config,
            _ => {
                let home = std::env::var_os("HOME").ok_or("홈 폴더를 찾지 못했습니다.")?;
                Path::new(&home).join(".config")
            }
        };
        Ok(path(&config, name))
    }

    pub(super) fn path(config: &Path, name: &str) -> PathBuf {
        config.join("autostart").join(format!("{name}.desktop"))
    }

    /// The real binary, not a symlink to it; for an AppImage the image
    /// itself, since the executable's mount is gone after the session.
    fn exe() -> Result<String, String> {
        #[cfg(target_os = "linux")]
        let appimage = crate::appimage::running();
        #[cfg(not(target_os = "linux"))]
        let appimage = None;
        let exe = match appimage {
            Some(appimage) => appimage,
            None => std::env::current_exe()
                .and_then(|exe| exe.canonicalize())
                .map_err(|error| error.to_string())?,
        };
        exe.into_os_string()
            .into_string()
            .map_err(|_| "실행 파일 경로를 읽지 못했습니다.".into())
    }

    pub(super) fn status(name: &str) -> Result<bool, String> {
        match std::fs::read_to_string(entry(name)?) {
            Ok(contents) => Ok(starts(&contents, &exe()?)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.to_string()),
        }
    }

    /// Whether the entry starts this binary at login: its `Exec` is the one
    /// `desktop_entry` writes for it, and neither `Hidden` nor GNOME's
    /// `X-GNOME-Autostart-enabled` turns it off. An entry for another
    /// executable (a moved or older build) reads as off, so turning on
    /// rewrites it and turning off removes it.
    pub(super) fn starts(contents: &str, exe: &str) -> bool {
        let mut group = false;
        let mut exec = None;
        let mut disabled = false;
        for line in contents.lines().map(str::trim) {
            if line.starts_with('[') {
                group = line == "[Desktop Entry]";
                continue;
            }
            let Some((key, value)) = line.split_once('=').filter(|_| group) else {
                continue;
            };
            match (key.trim(), value.trim()) {
                ("Exec", value) => exec = Some(value),
                ("Hidden", "true") | ("X-GNOME-Autostart-enabled", "false") => disabled = true,
                _ => {}
            }
        }
        !disabled && exec.is_some() && exec == exec_line(exe).as_deref()
    }

    pub(super) fn set(name: &str, enabled: bool) -> Result<(), String> {
        let path = entry(name)?;
        if !enabled {
            return match std::fs::remove_file(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    Err(error.to_string())
                }
                _ => Ok(()),
            };
        }
        let contents = desktop_entry(&exe()?)
            .ok_or("실행 파일 경로에 자동 시작 항목에 쓸 수 없는 문자(%, 제어 문자)가 있습니다.")?;
        write(&path, &contents).map_err(|error| error.to_string())
    }

    /// Written beside and renamed over, so the session never reads half a
    /// file.
    pub(super) fn write(path: &Path, contents: &str) -> std::io::Result<()> {
        let folder = path.parent().expect("the entry path has a folder");
        std::fs::create_dir_all(folder)?;
        let partial = path.with_extension("desktop.partial");
        std::fs::write(&partial, contents)?;
        std::fs::rename(&partial, path)
    }

    /// The entry for `exe`; `None` for a path a desktop entry cannot hold.
    pub(super) fn desktop_entry(exe: &str) -> Option<String> {
        Some(format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name={}\n\
             Exec={}\n\
             Terminal=false\n\
             X-GNOME-Autostart-enabled=true\n",
            crate::PRODUCT_NAME,
            exec_line(exe)?
        ))
    }

    /// `Exec`: the executable quoted, then the autostart flag.
    fn exec_line(exe: &str) -> Option<String> {
        Some(format!(
            "{} {}",
            quoted_program(exe)?,
            rhythm_core::lifecycle::AUTOSTART_ARG
        ))
    }

    /// `exe` quoted as the program of an `Exec` value. Inside the quotes
    /// `"`, `` ` ``, `$` and `\` take a backslash, and the value's own string
    /// escaping, applied first, doubles every backslash again (GLib refuses a
    /// lone `\$`). A control character cannot be written, and neither can
    /// `%`: the spec's `%%` is valid, but GLib looks for the program before
    /// it expands field codes, so the desktop would never start it.
    pub(crate) fn quoted_program(exe: &str) -> Option<String> {
        if exe
            .chars()
            .any(|character| character.is_control() || character == '%')
        {
            return None;
        }
        let mut quoted = String::from('"');
        for character in exe.chars() {
            match character {
                '"' | '`' | '$' => {
                    quoted.push_str("\\\\");
                    quoted.push(character);
                }
                '\\' => quoted.push_str("\\\\\\\\"),
                _ => quoted.push(character),
            }
        }
        quoted.push('"');
        Some(quoted)
    }
}

/// The launcher entry (#647) quotes the AppImage the same way.
#[cfg(target_os = "linux")]
pub(crate) use platform::quoted_program;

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

#[cfg(all(test, target_os = "macos"))]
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

#[cfg(all(test, not(any(windows, target_os = "macos"))))]
mod linux_tests {
    use super::platform::{desktop_entry, path, starts, write};

    #[test]
    fn the_entry_starts_the_binary_with_the_autostart_flag() {
        assert_eq!(
            desktop_entry("/opt/rhythm/rhythm").unwrap(),
            format!(
                "[Desktop Entry]\nType=Application\nName={}\nExec=\"/opt/rhythm/rhythm\" --autostart\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
                crate::PRODUCT_NAME
            )
        );
    }

    #[test]
    fn a_path_is_quoted_and_escaped_for_exec() {
        let entry = desktop_entry(r#"/home/a b/x"$`\/rhythm"#).unwrap();
        assert!(entry.contains(r#"Exec="/home/a b/x\\"\\$\\`\\\\/rhythm" --autostart"#));
        assert!(desktop_entry("/home/a\nb/rhythm").is_none());
        assert!(desktop_entry("/home/50%/rhythm").is_none());
    }

    #[test]
    fn only_an_enabled_entry_for_this_binary_reads_as_on() {
        let exe = "/opt/rhythm/rhythm";
        let entry = desktop_entry(exe).unwrap();
        assert!(starts(&entry, exe));
        // Another build's entry, or none at all.
        assert!(!starts(&entry, "/old/rhythm"));
        assert!(!starts("[Desktop Entry]\nType=Application\n", exe));
        // Turned off by the session's startup settings.
        assert!(!starts(&format!("{entry}Hidden=true\n"), exe));
        assert!(!starts(
            &entry.replace(
                "X-GNOME-Autostart-enabled=true",
                "X-GNOME-Autostart-enabled=false"
            ),
            exe
        ));
        // Keys of another group do not count.
        let exec = entry
            .lines()
            .find(|line| line.starts_with("Exec="))
            .unwrap();
        assert!(!starts(&format!("[Desktop Action x]\n{exec}\n"), exe));
    }

    #[test]
    fn this_build_writes_only_its_own_entry() {
        let name = super::entry();
        assert_eq!(name, crate::IDENTIFIER);
        let config = std::env::temp_dir().join(format!("rhythm-autostart-{}", std::process::id()));
        let entry = path(&config, &name);
        write(&entry, &desktop_entry("/x/rhythm").unwrap()).unwrap();
        let files: Vec<_> = std::fs::read_dir(config.join("autostart"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(files, [format!("{}.desktop", crate::IDENTIFIER)]);
        std::fs::remove_dir_all(config).unwrap();
    }
}
