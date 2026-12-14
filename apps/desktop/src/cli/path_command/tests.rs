use super::*;

/// A folder of the test's own.
struct Scratch(PathBuf);

impl Scratch {
    fn new(case: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("rhythm-path-command-{}-{case}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_command_name_follows_the_build() {
    // Every test build is a validation build.
    assert_eq!(crate::PRODUCT_NAME, "Rhythm Validation");
    assert_eq!(name(), "rhythm-validation");
}

#[test]
fn paths_are_quoted_for_each_shell_or_refused() {
    let path = Path::new("/Users/a b/it's/Rhythm.app/Contents/MacOS/rhythm");
    assert_eq!(
        quoted(path, false).unwrap(),
        r"'/Users/a b/it'\''s/Rhythm.app/Contents/MacOS/rhythm'"
    );
    let path = Path::new(r"C:\Users\a b\Programs\Rhythm\rhythm.exe");
    assert_eq!(
        quoted(path, true).unwrap(),
        r#""C:\Users\a b\Programs\Rhythm\rhythm.exe""#
    );
    assert_eq!(quoted(Path::new("/a\nb"), false), None);
    assert_eq!(quoted(Path::new(r"C:\100%\rhythm.exe"), true), None);
}

#[test]
fn the_windows_launcher_runs_the_app_and_passes_its_status_on() {
    let script = script(Path::new(r"C:\Programs\Rhythm\rhythm.exe"), true).unwrap();
    let lines: Vec<&str> = script.split("\r\n").collect();
    assert_eq!(lines[0], "@echo off");
    assert_eq!(lines[1], format!("rem {}", marker()));
    assert_eq!(
        lines[2],
        r#"if not exist "C:\Programs\Rhythm\rhythm.exe" ("#
    );
    assert!(lines[3].starts_with("echo {\"schema\":1,\"error\":"));
    assert!(lines[3].is_ascii() && !lines[3].contains(['(', ')', '%', '&', '|']));
    assert_eq!(
        lines[4..],
        [
            "exit /b 1",
            ")",
            r#""C:\Programs\Rhythm\rhythm.exe" cli %*"#,
            "exit /b %ERRORLEVEL%",
            "",
        ]
    );
}

#[test]
fn the_reply_for_a_missing_app_is_a_cli_error() {
    let reply: serde_json::Value = serde_json::from_str(&gone_reply()).unwrap();
    assert_eq!(reply["schema"], 1);
    assert_eq!(reply["error"]["code"], "unavailable");
    assert_eq!(
        reply["error"]["message"],
        "Rhythm 앱을 찾을 수 없습니다. 앱을 옮겼다면 한 번 실행해 주세요."
    );
}

/// The launcher really runs: the arguments reach the app after `cli`, its
/// status comes back, and a missing app gets the CLI's error reply.
#[cfg(unix)]
#[test]
fn the_unix_launcher_runs_the_app_with_the_arguments() {
    use std::{os::unix::fs::PermissionsExt, process::Command};
    let scratch = Scratch::new("run");
    let app = scratch.0.join("it's here").join("rhythm");
    fs::create_dir_all(app.parent().unwrap()).unwrap();
    fs::write(&app, "#!/bin/sh\nprintf '%s|' \"$@\"\nexit 3\n").unwrap();
    fs::set_permissions(&app, fs::Permissions::from_mode(0o755)).unwrap();
    let launcher = scratch.0.join("bin").join("rhythm-validation");
    assert_eq!(
        install(&launcher, &script(&app, false).unwrap()),
        State::Installed
    );
    let mode = fs::metadata(&launcher).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o755);

    let run = Command::new(&launcher)
        .args(["calendar", "--from", "2026-12-01", "a b"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "cli|calendar|--from|2026-12-01|a b|"
    );
    assert_eq!(run.status.code(), Some(3));

    fs::remove_file(&app).unwrap();
    let run = Command::new(&launcher).arg("today").output().unwrap();
    assert_eq!(run.status.code(), Some(1));
    let reply: serde_json::Value = serde_json::from_slice(&run.stdout).unwrap();
    assert_eq!(reply["error"]["code"], "unavailable");
}

#[test]
fn only_rhythms_own_launcher_is_replaced_or_removed() {
    let scratch = Scratch::new("own");
    let launcher = scratch.0.join("rhythm-validation");
    let old = script(Path::new("/old/rhythm"), cfg!(windows)).unwrap();
    let new = script(Path::new("/new/rhythm"), cfg!(windows)).unwrap();

    assert_eq!(install(&launcher, &old), State::Installed);
    // A moved app: the launcher follows it.
    assert_eq!(install(&launcher, &new), State::Installed);
    assert_eq!(fs::read_to_string(&launcher).unwrap(), new);
    assert_eq!(remove(&launcher), State::Removed);
    assert!(!launcher.exists());
    assert_eq!(remove(&launcher), State::Removed, "nothing left to remove");

    // Someone else's file of that name stays as it is.
    fs::write(&launcher, "#!/bin/sh\necho mine\n").unwrap();
    assert_eq!(install(&launcher, &new), State::Taken);
    assert_eq!(remove(&launcher), State::Removed);
    assert_eq!(
        fs::read_to_string(&launcher).unwrap(),
        "#!/bin/sh\necho mine\n"
    );

    // So does a folder, and on Unix a link even to Rhythm's own launcher.
    fs::remove_file(&launcher).unwrap();
    fs::create_dir(&launcher).unwrap();
    assert_eq!(install(&launcher, &new), State::Taken);
    #[cfg(unix)]
    {
        fs::remove_dir(&launcher).unwrap();
        let real = scratch.0.join("real");
        assert_eq!(install(&real, &new), State::Installed);
        std::os::unix::fs::symlink(&real, &launcher).unwrap();
        assert_eq!(install(&launcher, &new), State::Taken);
        assert_eq!(remove(&launcher), State::Removed);
        assert!(fs::symlink_metadata(&launcher).is_ok());
    }
}

#[test]
fn a_launcher_that_cannot_be_written_is_reported() {
    let scratch = Scratch::new("blocked");
    // Its folder's place is taken by a file.
    fs::write(scratch.0.join("bin"), "").unwrap();
    let launcher = scratch.0.join("bin").join("rhythm-validation");
    let state = install(&launcher, &script(Path::new("/x"), cfg!(windows)).unwrap());
    assert!(matches!(state, State::Failed(_)), "{state:?}");
}

/// Tests never write the user's `~/.local/bin` or `Path`.
#[test]
fn tests_keep_the_launcher_in_a_folder_of_their_own() {
    let folder = folder(Ok(Path::new("/opt/rhythm"))).unwrap();
    assert!(folder.starts_with(std::env::temp_dir()), "{folder:?}");
}

#[test]
fn sync_installs_and_removes_the_launcher() {
    let scratch = Scratch::new("sync");
    let home = scratch.0.join("home");
    fs::create_dir_all(home.join(".claude")).unwrap();
    let app = PathBuf::from("/opt/Rhythm/rhythm");
    let on = sync_in(
        Ok(app.clone()),
        Some(scratch.0.clone()),
        Some(home.clone()),
        true,
    );
    assert_eq!(on.state, State::Installed);
    assert_eq!(on.name, "rhythm-validation");
    let launcher = on.launcher.unwrap();
    assert_eq!(launcher, scratch.0.join(file_name("rhythm-validation")));
    assert_eq!(
        on.direct,
        quoted(&app, cfg!(windows)).map(|app| format!("{app} cli"))
    );
    assert!(owned(&fs::read(&launcher).unwrap()));
    // The skill follows the same switch, with this install's command.
    let skill = home.join(".claude/skills/rhythm-validation/SKILL.md");
    let skills: Vec<_> = on.skills.iter().map(|skill| skill.state.clone()).collect();
    assert_eq!(skills, [State::Installed, State::NoAgent]);
    assert!(fs::read_to_string(&skill).unwrap().contains(&format!(
        "run `{} <command>`",
        on.direct.as_deref().unwrap()
    )));
    let off = sync_in(Ok(app), Some(scratch.0.clone()), Some(home.clone()), false);
    assert_eq!(off.state, State::Removed);
    assert!(!launcher.exists());
    assert!(!skill.exists());
    // Without a folder or an app path there is nothing to write.
    let no_home = sync_in(Ok(PathBuf::from("/x")), None, None, true);
    assert!(matches!(no_home.state, State::Failed(_)));
    let no_app = sync_in(
        Err("앱 경로를 찾지 못했습니다.".into()),
        Some(scratch.0.clone()),
        None,
        true,
    );
    assert_eq!(
        no_app.state,
        State::Failed("앱 경로를 찾지 못했습니다.".into())
    );
    assert_eq!(no_app.direct, None);
}
