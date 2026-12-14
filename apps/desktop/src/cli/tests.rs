//! `rhythm cli` against a temporary profile: through a running app's
//! endpoint and with the app closed. No network, window or embedding server.
use super::*;
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

fn args(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn arguments_become_commands() {
    let cases = [
        ("today", Command::Today),
        ("tasks", Command::Tasks),
        (
            "calendar --from 2026-12-01 --to=2026-12-31",
            Command::Calendar {
                from: "2026-12-01".into(),
                to: "2026-12-31".into(),
            },
        ),
        (
            "notices",
            Command::Notices {
                since: None,
                limit: None,
            },
        ),
        (
            "notices --limit 5 --since 2026-12-01",
            Command::Notices {
                since: Some("2026-12-01".into()),
                limit: Some(5),
            },
        ),
        ("notice 42", Command::Notice { id: 42 }),
        ("interests", Command::Interests),
        ("meals", Command::Meals),
        ("mails", Command::Mails { limit: None }),
        ("mails --limit=20", Command::Mails { limit: Some(20) }),
        ("mail 7", Command::Mail { id: 7 }),
    ];
    for (text, command) in cases {
        assert_eq!(parse(&args(text)), Ok(command), "{text}");
    }
}

#[test]
fn unusable_arguments_are_refused_as_invalid() {
    for text in [
        "",
        "mark-read",
        "today extra",
        "skill extra",
        "today --since 2026-12-01",
        "calendar --from 2026-12-01",
        "calendar --to 2026-12-01 --from",
        "notices --limit five",
        "notices --limit 5 --limit 6",
        "notice",
        "notice x",
        "notice 1 2",
        "mails --limit many",
        "mails 3",
        "mail",
        "mail seven",
        "mail 1 --limit 2",
    ] {
        let error = parse(&args(text)).unwrap_err();
        assert_eq!(error.code, ErrorCode::Invalid, "{text}");
        assert_eq!(Reply::error(error).exit_code(), 2, "{text}");
    }
}

/// Counts every request to show the main window; the CLI must make none.
#[derive(Default)]
struct CountingShell(AtomicUsize);

impl Shell for CountingShell {
    fn run_on_main_thread(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        task();
        Ok(())
    }
    fn show_main_window(&self) -> Result<(), String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// A data folder and a bundled-resource folder of its own. The data folder's
/// name is unique too: test pipes on Windows are named after it.
struct Profile {
    data: PathBuf,
    resources: PathBuf,
    shell: Arc<CountingShell>,
    runtime: tokio::runtime::Runtime,
}

impl Profile {
    fn new(case: &str) -> Self {
        let base = std::env::temp_dir();
        let data = base.join(format!("rhythm-cli-{}-{case}", std::process::id()));
        let resources = base.join(format!("rhythm-cli-{}-{case}-bundle", std::process::id()));
        for folder in [&data, &resources] {
            let _ = std::fs::remove_dir_all(folder);
        }
        Self {
            data,
            resources,
            shell: Arc::default(),
            runtime: tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap(),
        }
    }

    fn open(&self) -> Result<Rhythm, OpenError> {
        Rhythm::open_in_dir(
            self.data.clone(),
            &self.resources,
            Config {
                identifier: "io.github.hiyabye.rhythm.gpui.test".into(),
                user_agent: "Rhythm/test",
                updater: None,
                runtime: self.runtime.handle().clone(),
                shell: self.shell.clone(),
            },
        )
    }

    fn set_cli(&self, app: &Rhythm, on: bool) {
        self.runtime
            .block_on(app.settings().set_extension("cli", on))
            .unwrap();
    }

    /// Turns the extension on, then closes the app and frees the profile.
    fn with_cli_on(self) -> Self {
        let app = self.open().unwrap();
        self.set_cli(&app, true);
        self.runtime.block_on(app.shutdown());
        drop(app);
        self
    }

    fn ask(
        &self,
        command: &Command,
        open: impl FnMut() -> Result<Rhythm, OpenError>,
        wait: impl FnMut(Duration),
    ) -> (i32, Value) {
        let not_asked = || -> bool { panic!("only a locked profile looks for another session") };
        self.ask_locked(command, open, not_asked, wait)
    }

    fn ask_locked(
        &self,
        command: &Command,
        open: impl FnMut() -> Result<Rhythm, OpenError>,
        in_other_session: impl FnMut() -> bool,
        wait: impl FnMut(Duration),
    ) -> (i32, Value) {
        let reply = ask_or_open(
            &self.runtime,
            &self.data,
            &command.request(),
            open,
            in_other_session,
            wait,
        );
        (
            reply.exit_code(),
            serde_json::from_str(reply.json()).unwrap(),
        )
    }

    fn windows_shown(&self) -> usize {
        self.shell.0.load(Ordering::SeqCst)
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        for folder in [&self.data, &self.resources] {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

fn no_wait(_: Duration) {
    panic!("the request was answered at once");
}

#[test]
fn a_closed_app_answers_from_the_profile_and_lets_it_go() {
    let profile = Profile::new("closed").with_cli_on();
    let opens = AtomicUsize::new(0);
    let (status, reply) = profile.ask(
        &Command::Today,
        || {
            opens.fetch_add(1, Ordering::SeqCst);
            profile.open()
        },
        no_wait,
    );
    assert_eq!(status, 0, "{reply}");
    assert_eq!(reply["schema"], 1);
    assert!(reply["data"]["date"].is_string(), "{reply}");
    assert_eq!(opens.load(Ordering::SeqCst), 1);
    assert_eq!(profile.windows_shown(), 0);
    // The CLI closed the profile again: a launch can take it now.
    assert!(profile.open().is_ok());
}

#[test]
fn a_closed_app_with_the_extension_off_refuses() {
    let profile = Profile::new("off");
    let (status, reply) = profile.ask(&Command::Today, || profile.open(), no_wait);
    assert_eq!(status, 1);
    assert_eq!(reply["error"]["code"], "extension_off", "{reply}");
    assert_eq!(profile.windows_shown(), 0);
}

#[test]
fn a_running_app_answers_over_its_endpoint() {
    let profile = Profile::new("running");
    let app = Arc::new(profile.open().unwrap());
    instance::serve_cli(app.clone(), &profile.runtime);
    let never_open = || -> Result<Rhythm, OpenError> { panic!("the running app answers") };

    let (status, reply) = profile.ask(&Command::Today, never_open, no_wait);
    assert_eq!(status, 1);
    assert_eq!(reply["error"]["code"], "extension_off", "{reply}");

    profile.set_cli(&app, true);
    let (status, reply) = profile.ask(&Command::Today, never_open, no_wait);
    assert_eq!(status, 0, "{reply}");
    assert!(reply["data"]["date"].is_string(), "{reply}");
    let (status, reply) = profile.ask(
        &Command::Calendar {
            from: "2026-12-31".into(),
            to: "2026-12-01".into(),
        },
        never_open,
        no_wait,
    );
    assert_eq!(status, 2);
    assert_eq!(reply["error"]["code"], "invalid", "{reply}");
    assert_eq!(profile.windows_shown(), 0);
    profile.runtime.block_on(app.shutdown());
}

/// The profile is held by a launch that does not answer: one starting up,
/// or an app from before the CLI endpoint.
#[test]
fn a_holder_that_never_answers_ends_in_locked() {
    let profile = Profile::new("locked");
    let _holder = profile.open().unwrap();
    let opens = AtomicUsize::new(0);
    let mut waited = Duration::ZERO;
    let (status, reply) = profile.ask_locked(
        &Command::Today,
        || {
            opens.fetch_add(1, Ordering::SeqCst);
            profile.open()
        },
        || false,
        |interval| waited += interval,
    );
    assert_eq!(status, 1);
    assert_eq!(reply["error"]["code"], "locked", "{reply}");
    assert_eq!(reply["error"]["message"], NOT_ANSWERING, "{reply}");
    assert_eq!(waited, LOCKED_FOR);
    assert_eq!(opens.load(Ordering::SeqCst), 51);
}

/// Windows: the app runs in another session, out of this one's reach (#684).
/// Waiting would not help, so the reply says where it runs at once, with the
/// same code.
#[test]
fn an_app_in_another_session_is_named_at_once() {
    let profile = Profile::new("elsewhere");
    let _holder = profile.open().unwrap();
    let (status, reply) = profile.ask_locked(&Command::Today, || profile.open(), || true, no_wait);
    assert_eq!(status, 1);
    assert_eq!(reply["error"]["code"], "locked", "{reply}");
    assert_eq!(reply["error"]["message"], IN_OTHER_SESSION, "{reply}");
}

#[test]
fn a_profile_that_cannot_open_is_reported_at_once() {
    let profile = Profile::new("failed");
    let (status, reply) = profile.ask(
        &Command::Today,
        || Err(OpenError::Failed("데이터베이스를 열지 못했습니다.".into())),
        no_wait,
    );
    assert_eq!(status, 1);
    assert_eq!(reply["error"]["code"], "unavailable", "{reply}");
}
