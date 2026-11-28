//! How the desktop shell was launched and the name of its OS login entry,
//! shared by the Tauri app and the GPUI app (#344). Registering the login
//! entry, the tray and the windows stay in each shell.

/// Passed only by the operating system's login registration.
pub const AUTOSTART_ARG: &str = "--autostart";
/// Manual debugging/launch flag for a hidden start. Login launches decide
/// visibility from the persisted `start_hidden` preference instead.
pub const HIDDEN_ARG: &str = "--hidden";
/// Login entry already created by every released build.
///
/// macOS names the LaunchAgent file and label after it; Windows names the
/// per-user `Run` value after it. Production builds keep writing exactly this
/// entry, so an installed app keeps its login registration across upgrades.
#[cfg(not(windows))]
const LEGACY_AUTOSTART_NAME: &str = "Rhythm";
#[cfg(windows)]
const LEGACY_AUTOSTART_NAME: &str = "Rhythm.io.github.hiyabye.rhythm";

/// Login registration name for the build with `identifier`.
///
/// Only the production identifier owns the historical entry. Every other
/// identifier (a `.validation` build, a test identifier) gets its own entry
/// named after that identifier, so it can never read, replace or delete the
/// installed app's registration. The name ends up in a LaunchAgent file name
/// or a registry value name, so it keeps only ASCII alphanumerics, `-` and `.`.
pub fn autostart_name(identifier: &str) -> String {
    if identifier == crate::paths::IDENTIFIER {
        return LEGACY_AUTOSTART_NAME.into();
    }
    let cleaned: String = identifier
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '.') {
                character
            } else {
                '-'
            }
        })
        .collect();
    if cleaned.trim_matches(['-', '.']).is_empty() {
        // A config identifier that is empty or punctuation-only still needs a
        // distinct, usable name; it must never fall back to the legacy entry.
        "Rhythm-test-build".into()
    } else {
        cleaned
    }
}

/// How this process was started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LaunchMode {
    pub autostart: bool,
    pub hidden: bool,
}

impl LaunchMode {
    /// Reads the real process arguments, excluding the executable path.
    /// Non-Unicode arguments cannot match our flags and are not a reason to
    /// abort startup.
    pub fn current() -> Self {
        Self::from_args(
            std::env::args_os()
                .skip(1)
                .map(|argument| argument.to_string_lossy().into_owned()),
        )
    }

    pub fn from_args<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut mode = Self::default();
        for argument in args {
            match argument.as_ref() {
                AUTOSTART_ARG => mode.autostart = true,
                HIDDEN_ARG => mode.hidden = true,
                _ => {}
            }
        }
        mode
    }

    /// Login visibility comes from the explicit preference; a manual `--hidden`
    /// launch stays hidden regardless of that preference. A login launch cannot
    /// stay hidden without a tray because there would be no restore path.
    pub fn start_hidden(self, start_hidden_preference: bool, tray_available: bool) -> bool {
        if self.autostart {
            start_hidden_preference && tray_available
        } else {
            self.hidden
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_flags_are_parsed_independently() {
        assert_eq!(LaunchMode::from_args(["app"]), LaunchMode::default());
        assert!(LaunchMode::from_args(["app", AUTOSTART_ARG]).autostart);
        assert!(LaunchMode::from_args(["app", HIDDEN_ARG]).hidden);
        assert_eq!(
            LaunchMode::from_args(["app", AUTOSTART_ARG, HIDDEN_ARG]),
            LaunchMode {
                autostart: true,
                hidden: true
            }
        );
    }

    #[test]
    fn login_visibility_uses_only_the_preference_and_requires_a_tray_to_hide() {
        let login = LaunchMode::from_args([AUTOSTART_ARG]);
        assert!(!login.start_hidden(false, true));
        assert!(login.start_hidden(true, true));
        assert!(!login.start_hidden(true, false));

        // The OS login path is governed by the saved preference, not the
        // manual-only debugging flag.
        let login_with_manual_flag = LaunchMode::from_args([AUTOSTART_ARG, HIDDEN_ARG]);
        assert!(!login_with_manual_flag.start_hidden(false, true));
        assert!(login_with_manual_flag.start_hidden(true, true));

        let manual = LaunchMode::from_args([HIDDEN_ARG]);
        assert!(manual.start_hidden(false, true));
        assert!(manual.start_hidden(true, true));
        assert!(manual.start_hidden(true, false));

        assert!(!LaunchMode::default().start_hidden(true, false));
    }

    #[test]
    fn production_identifier_keeps_the_entry_installed_builds_already_use() {
        // Upgrading must not lose the user's login registration: the installed
        // entry name is unchanged, so the OS state check still finds it.
        assert_eq!(
            autostart_name(crate::paths::IDENTIFIER),
            LEGACY_AUTOSTART_NAME
        );
        assert_eq!(
            autostart_name(crate::paths::IDENTIFIER),
            match cfg!(windows) {
                true => "Rhythm.io.github.hiyabye.rhythm",
                false => "Rhythm",
            }
        );
    }

    #[test]
    fn other_identifiers_never_touch_the_installed_entry() {
        for identifier in [
            "io.github.hiyabye.rhythm.validation",
            "io.github.hiyabye.rhythm-test",
            "com.example.rhythm.test",
        ] {
            let name = autostart_name(identifier);
            assert_eq!(name, identifier);
            assert_ne!(name, LEGACY_AUTOSTART_NAME);
            assert_ne!(name, autostart_name(crate::paths::IDENTIFIER));
        }
    }

    #[test]
    fn entry_names_are_safe_for_device_files_and_registry_values() {
        let name = autostart_name("com.example.rhythm test/빌드");
        assert_eq!(name, "com.example.rhythm-test---");
        assert!(name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '.')));
        // An unusable identifier still gets a distinct name instead of the
        // production entry.
        for identifier in ["", "/", "..", "  "] {
            let name = autostart_name(identifier);
            assert!(!name.is_empty());
            assert_ne!(name, LEGACY_AUTOSTART_NAME);
        }
    }
}
