//! `App::mail()` sync, local reads, the automatic loop and the backup rule,
//! against scripted IMAP servers with synthetic messages and the in-memory
//! vault; no test here reaches a real mail server or keychain.
use super::super::{tests::config, App, TestNetwork};
use super::SyncOutcome;
use crate::{
    extensions::EMAIL,
    mail::{
        fake::{Commands, Mailbox, Message, Script},
        Connector, Error,
    },
};
use std::{
    io::Read,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

const OFF: &str = "메일 확장 기능이 꺼져 있습니다.";
/// A unique string that must never reach a backup.
const MARKER: &str = "ZEBRA-MARKER-58613";

fn today() -> jiff::civil::Date {
    jiff::ZonedDateTime::now().date()
}

fn raw(subject: &str, from: &str, body: &str) -> Vec<u8> {
    format!(
        "From: {from}\r\nTo: me@naver.com\r\nSubject: {subject}\r\n\
         Date: Mon, 14 Dec 2026 09:00:00 +0900\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n"
    )
    .into_bytes()
}

fn raw_with_cc(subject: &str, from: &str, cc: &str, body: &str) -> Vec<u8> {
    format!(
        "From: {from}\r\nTo: me@naver.com\r\nCc: {cc}\r\nSubject: {subject}\r\n\
         Date: Mon, 14 Dec 2026 09:00:00 +0900\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n"
    )
    .into_bytes()
}

/// Naver's folders: INBOX holds `inbox`, every other synced folder is empty
/// and the skipped ones (Drafts, Deleted Messages, Spam) are unscripted, so
/// examining them would fail the sync.
fn naver(inbox: Vec<Message>) -> Script {
    let script = Script::naver_english();
    script.mailboxes.set(
        "INBOX",
        Mailbox {
            uid_validity: 3,
            messages: inbox,
        },
    );
    for name in ["Sent Messages", "Trash", "Classes/CSE4100"] {
        script.mailboxes.set(
            name,
            Mailbox {
                uid_validity: 3,
                messages: Vec::new(),
            },
        );
    }
    script
}

fn korean_inbox() -> Vec<Message> {
    let day = today();
    vec![
        Message::new(
            1,
            day,
            raw(
                "[공지] 과제 제출 안내",
                "조교 <ta@sogang.ac.kr>",
                "금요일까지 제출",
            ),
        ),
        Message::new(
            2,
            day,
            raw("점심 약속", "Kim <kim@example.com>", "내일 12시"),
        )
        .flags(&["\\Seen"]),
        Message::new(3, day, raw("Weekly report", "boss@example.com", MARKER)),
    ]
}

fn open(root: &Path, connector: Connector) -> App {
    let app = App::open_in_dir_with_network(
        root.join("data"),
        &root.join("resources"),
        config(),
        TestNetwork::offline().with_mail(connector),
    )
    .unwrap();
    app.feed.postpone();
    app
}

async fn with_account(root: &Path, connector: Connector) -> (App, i64) {
    let app = open(root, connector);
    app.settings().set_extension(EMAIL, true).await.unwrap();
    let account = app
        .mail()
        .add_account("naver", "me@naver.com", "app-pw")
        .await
        .unwrap();
    (app, account.id)
}

fn accounts(outcome: SyncOutcome) -> Vec<super::AccountSync> {
    match outcome {
        SyncOutcome::Done { accounts } => accounts,
        SyncOutcome::AlreadyRunning => panic!("no other sync runs"),
    }
}

#[tokio::test]
async fn sync_and_every_read_are_refused_while_email_is_off() {
    let directory = tempfile::tempdir().unwrap();
    let (connector, commands) = naver(korean_inbox()).connector();
    let app = open(directory.path(), connector);
    let mail = app.mail();
    assert_eq!(mail.sync(None).await.err().as_deref(), Some(OFF));
    assert_eq!(mail.folders(1).await.err().as_deref(), Some(OFF));
    assert_eq!(mail.messages(1, None, 10).await.err().as_deref(), Some(OFF));
    assert_eq!(mail.message(1).await.err().as_deref(), Some(OFF));
    assert_eq!(mail.search("과제", 10).await.err().as_deref(), Some(OFF));
    assert_eq!(mail.recent(10).await.err().as_deref(), Some(OFF));
    assert_eq!(mail.auto_sync().await.err().as_deref(), Some(OFF));
    assert_eq!(mail.set_auto_sync(true).await.err().as_deref(), Some(OFF));
    assert!(commands.all().is_empty());
    app.shutdown().await;
}

#[tokio::test]
async fn an_explicit_sync_stores_mail_that_the_local_reads_return() {
    let directory = tempfile::tempdir().unwrap();
    let (connector, commands) = naver(korean_inbox()).connector();
    let (app, account) = with_account(directory.path(), connector).await;
    let mail = app.mail();
    let synced = accounts(mail.sync(None).await.unwrap());
    assert_eq!(
        synced,
        [super::AccountSync {
            account_id: account,
            address: "me@naver.com".into(),
            new_messages: 3,
            error: None,
        }]
    );
    let listed = mail.accounts().await.unwrap();
    assert!(listed[0].synced_at.is_some() && listed[0].last_error.is_none());

    let folders = mail.folders(account).await.unwrap();
    let summary: Vec<_> = folders
        .iter()
        .map(|f| (f.display_name.as_str(), f.synced, f.messages, f.unread))
        .collect();
    assert_eq!(
        summary,
        [
            ("INBOX", true, 3, 2),
            ("Sent Messages", true, 0, 0),
            ("Drafts", false, 0, 0),
            ("Deleted Messages", false, 0, 0),
            ("Spam", false, 0, 0),
            ("Trash", true, 0, 0),
            ("Classes/CSE4100", true, 0, 0),
        ]
    );
    let inbox = folders[0].id;
    // Newest first (same INTERNALDATE: by id), paged by the last row.
    let first = mail.messages(inbox, None, 2).await.unwrap();
    assert_eq!(
        first.iter().map(|m| m.subject.as_str()).collect::<Vec<_>>(),
        ["Weekly report", "점심 약속"]
    );
    let next = mail
        .messages(inbox, Some(first[1].cursor()), 2)
        .await
        .unwrap();
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].subject, "[공지] 과제 제출 안내");
    assert_eq!(next[0].from, "조교 <ta@sogang.ac.kr>");
    assert!(mail.messages(inbox, None, 0).await.is_err());
    assert!(mail.messages(inbox, None, 201).await.is_err());
    let full = mail.message(next[0].id).await.unwrap();
    assert_eq!(full.body_text, "금요일까지 제출\n");
    assert_eq!(
        mail.message(9_999).await.err().as_deref(),
        Some("메일을 찾을 수 없습니다.")
    );

    // Korean search: two-character terms by substring, longer ones through
    // the trigram index, every term required; sender addresses too.
    let found = |query: &str| {
        let mail = app.mail();
        let query = query.to_owned();
        async move {
            mail.search(&query, 10)
                .await
                .unwrap()
                .into_iter()
                .map(|m| m.subject)
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(found("과제").await, ["[공지] 과제 제출 안내"]);
    assert_eq!(found("제출 안내").await, ["[공지] 과제 제출 안내"]);
    assert_eq!(found("약속 12시").await, ["점심 약속"]);
    assert_eq!(found("kim@example").await, ["점심 약속"]);
    assert!(found("과제 점심").await.is_empty());
    assert!(found("   ").await.is_empty());
    // Reading changed nothing: no STORE, no body fetch without PEEK.
    for command in commands.all() {
        let upper = command.to_ascii_uppercase();
        assert!(
            !upper.contains("STORE") && !upper.contains("BODY["),
            "{command}"
        );
    }
    app.shutdown().await;
}

#[tokio::test]
async fn one_failing_account_does_not_stop_the_next() {
    let directory = tempfile::tempdir().unwrap();
    let gmail_down = Arc::new(AtomicBool::new(false));
    let down = gmail_down.clone();
    let naver_script = naver(korean_inbox());
    let gmail_script = Script::gmail_korean();
    let connector = Connector::scripted(move |preset| {
        let stream = match preset.id {
            "gmail" if down.load(Ordering::SeqCst) => Err(Error::Connection),
            "gmail" => Ok(gmail_script.clone().spawn(Commands::default())),
            _ => Ok(naver_script.clone().spawn(Commands::default())),
        };
        Box::pin(async move { stream })
    });
    let app = open(directory.path(), connector);
    app.settings().set_extension(EMAIL, true).await.unwrap();
    let mail = app.mail();
    let gmail = mail
        .add_account("gmail", "me@gmail.com", "app-pw")
        .await
        .unwrap();
    let naver = mail
        .add_account("naver", "me@naver.com", "app-pw")
        .await
        .unwrap();
    gmail_down.store(true, Ordering::SeqCst);
    let synced = accounts(mail.sync(None).await.unwrap());
    let failed = "Gmail 서버에 연결하지 못했습니다. 인터넷 연결을 확인해 주세요.";
    assert_eq!(synced[0].account_id, gmail.id);
    assert_eq!(synced[0].error.as_deref(), Some(failed));
    assert_eq!(
        (synced[1].account_id, synced[1].new_messages),
        (naver.id, 3)
    );
    assert_eq!(synced[1].error, None);
    let listed = mail.accounts().await.unwrap();
    assert_eq!(listed[0].last_error.as_deref(), Some(failed));
    assert!(listed[0].synced_at.is_none());
    assert!(listed[1].synced_at.is_some());
    // Syncing only the healthy account touches only it.
    let only = accounts(mail.sync(Some(naver.id)).await.unwrap());
    assert_eq!(only.len(), 1);
    assert_eq!(only[0].new_messages, 0);
    assert!(mail.sync(Some(9_999)).await.is_err());
    app.shutdown().await;
}

#[tokio::test]
async fn a_second_sync_waits_for_nothing_and_a_disable_stops_the_first() {
    let directory = tempfile::tempdir().unwrap();
    let hang = Arc::new(AtomicBool::new(false));
    let hanging = hang.clone();
    let script = naver(korean_inbox());
    let connector = Connector::scripted(move |_| {
        let stream =
            (!hanging.load(Ordering::SeqCst)).then(|| script.clone().spawn(Commands::default()));
        Box::pin(async move {
            match stream {
                Some(stream) => Ok(stream),
                // A server that never answers the connect.
                None => std::future::pending().await,
            }
        })
    });
    let (app, _) = with_account(directory.path(), connector).await;
    let app = Arc::new(app);
    hang.store(true, Ordering::SeqCst);
    let first = tokio::spawn({
        let app = app.clone();
        async move { app.mail().sync(None).await }
    });
    while !app.mail.sync.running() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(app.mail().sync(None).await, Ok(SyncOutcome::AlreadyRunning));
    // A check would open a second session and replace folders under the
    // sync: refused while it runs.
    assert_eq!(
        app.mail().check_account(1).await.err().as_deref(),
        Some("메일을 받는 중입니다. 끝난 뒤 다시 확인해 주세요.")
    );
    assert_eq!(
        app.mail().set_password(1, "new-pw").await.err().as_deref(),
        Some("메일을 받는 중입니다. 끝난 뒤 다시 확인해 주세요.")
    );
    // The disable cancels the sync and returns only after it ended.
    app.settings().set_extension(EMAIL, false).await.unwrap();
    assert!(!app.mail.sync.running());
    assert_eq!(
        first.await.unwrap().err().as_deref(),
        Some("메일 동기화를 멈췄습니다.")
    );
    app.shutdown().await;
}

#[tokio::test]
async fn the_first_sync_of_a_new_account_waits_for_a_running_sync() {
    let directory = tempfile::tempdir().unwrap();
    let hang = Arc::new(AtomicBool::new(false));
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let script = naver(korean_inbox());
    let connector = {
        let (hang, gate, script) = (hang.clone(), gate.clone(), script.clone());
        Connector::scripted(move |_| {
            let slow = hang.load(Ordering::SeqCst);
            let (gate, script) = (gate.clone(), script.clone());
            Box::pin(async move {
                if slow {
                    let _permit = gate.acquire().await.ok();
                }
                Ok(script.spawn(Commands::default()))
            })
        })
    };
    let (app, account) = with_account(directory.path(), connector).await;
    let app = Arc::new(app);
    hang.store(true, Ordering::SeqCst);
    let running = tokio::spawn({
        let app = app.clone();
        async move { app.mail().sync(None).await }
    });
    while !app.mail.sync.running() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let first = tokio::spawn({
        let app = app.clone();
        async move { app.mail().sync_new_account(account).await }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    hang.store(false, Ordering::SeqCst);
    gate.add_permits(1);
    assert!(matches!(
        running.await.unwrap(),
        Ok(SyncOutcome::Done { .. })
    ));
    let outcome = first.await.unwrap().unwrap();
    let synced = accounts(outcome);
    assert_eq!(synced.len(), 1);
    assert_eq!(synced[0].account_id, account);
    assert!(synced[0].error.is_none());
    app.shutdown().await;
}

#[tokio::test]
async fn exit_cancels_a_running_sync_and_refuses_a_late_one() {
    let directory = tempfile::tempdir().unwrap();
    let hang = Arc::new(AtomicBool::new(false));
    let hanging = hang.clone();
    let connects = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = connects.clone();
    let script = naver(korean_inbox());
    let connector = Connector::scripted(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        let stream =
            (!hanging.load(Ordering::SeqCst)).then(|| script.clone().spawn(Commands::default()));
        Box::pin(async move {
            match stream {
                Some(stream) => Ok(stream),
                None => std::future::pending().await,
            }
        })
    });
    let (app, _) = with_account(directory.path(), connector).await;
    let app = Arc::new(app);
    hang.store(true, Ordering::SeqCst);
    let running = tokio::spawn({
        let app = app.clone();
        async move { app.mail().sync(None).await }
    });
    while !app.mail.sync.running() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // Shutdown cancels the hanging sync instead of waiting for it.
    tokio::time::timeout(Duration::from_secs(5), app.shutdown())
        .await
        .expect("exit does not wait for a full sync");
    assert!(running.await.unwrap().is_err());
    let before = connects.load(Ordering::SeqCst);
    // A sync that comes after exit began is refused before it connects,
    // also one that already got past the handle's own check (the loop's
    // path): the flag is checked again under the Store lock after `begin`.
    assert_eq!(
        app.mail().sync(None).await.err().as_deref(),
        Some(crate::operation_gate::EXITING)
    );
    let late =
        super::sync_accounts(&app.mail, &app.store, &AtomicBool::new(true), None, false).await;
    assert_eq!(late.err().as_deref(), Some(crate::operation_gate::EXITING));
    assert_eq!(connects.load(Ordering::SeqCst), before);
    assert!(!app.mail.sync.running());
}

fn mail_loop_running(app: &App) -> bool {
    app.loops
        .lock()
        .unwrap()
        .mail
        .as_ref()
        .is_some_and(|l| !l.task.is_finished())
}

fn examines(commands: &Commands) -> usize {
    commands
        .all()
        .iter()
        .filter(|c| c.starts_with("EXAMINE"))
        .count()
}

#[tokio::test(start_paused = true)]
async fn the_automatic_sync_runs_every_fifteen_minutes_only_while_both_switches_are_on() {
    let directory = tempfile::tempdir().unwrap();
    let (connector, commands) = naver(korean_inbox()).connector();
    let (app, _) = with_account(directory.path(), connector.clone()).await;
    app.start(None);
    // `email` on, `auto_sync` off (the default): no loop, no request.
    assert!(!app.mail().auto_sync().await.unwrap());
    assert!(!mail_loop_running(&app));
    tokio::time::sleep(Duration::from_secs(3_600)).await;
    assert_eq!(examines(&commands), 0);

    app.mail().set_auto_sync(true).await.unwrap();
    assert!(mail_loop_running(&app));
    // Not at once: the first sync comes a full interval later.
    tokio::time::sleep(Duration::from_secs(14 * 60)).await;
    assert_eq!(examines(&commands), 0);
    tokio::time::sleep(Duration::from_secs(2 * 60)).await;
    while app.mail.sync.running() || examines(&commands) == 0 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let after_first = examines(&commands);
    assert!(after_first > 0);
    tokio::time::sleep(Duration::from_secs(15 * 60)).await;
    while app.mail.sync.running() || examines(&commands) == after_first {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // Switching it off stops the loop before the call returns.
    app.mail().set_auto_sync(false).await.unwrap();
    assert!(!mail_loop_running(&app));
    let sent = commands.all().len();
    tokio::time::sleep(Duration::from_secs(3_600)).await;
    assert_eq!(commands.all().len(), sent);

    // `auto_sync` stays on while `email` is off: still no loop.
    app.mail().set_auto_sync(true).await.unwrap();
    app.settings().set_extension(EMAIL, false).await.unwrap();
    assert!(!mail_loop_running(&app));
    tokio::time::sleep(Duration::from_secs(3_600)).await;
    assert_eq!(commands.all().len(), sent);
    app.shutdown().await;
    drop(app);

    // At launch: off stays off, on starts the loop without an immediate sync.
    let app = open(directory.path(), connector);
    app.start(None);
    assert!(!mail_loop_running(&app));
    app.settings().set_extension(EMAIL, true).await.unwrap();
    assert!(mail_loop_running(&app));
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(commands.all().len(), sent);
    app.shutdown().await;
    assert!(!mail_loop_running(&app));
}

/// The decompressed database file of a backup archive.
fn backup_database(path: &Path) -> Vec<u8> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut entry = archive.by_name("rhythm.sqlite3").unwrap();
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes).unwrap();
    bytes
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

#[tokio::test]
async fn backups_strip_stored_mail_and_a_restore_keeps_accounts_and_settings() {
    const AGED: &str = "AGED-OUT-MARKER-77341";
    const CC: &str = "CC-MARKER-74209 <cc-marker@example.com>";
    const REMOVED: &str = "REMOVED-ACCOUNT-MARKER-90215";
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("profile.rhythm-backup");
    let naver_script = naver(korean_inbox());
    let mailboxes = naver_script.mailboxes.clone();
    let gmail_script = Script::gmail_korean();
    for (name, messages) in [
        (
            "INBOX",
            vec![Message::new(
                1,
                today(),
                raw("gmail", "g@example.com", REMOVED),
            )],
        ),
        ("[Gmail]/&vPSwuNO4ycDVaA-", Vec::new()),
        ("[Gmail]/&vMTUXNO4ycDVaA-", Vec::new()),
    ] {
        gmail_script.mailboxes.set(
            name,
            Mailbox {
                uid_validity: 1,
                messages,
            },
        );
    }
    let connector = Connector::scripted(move |preset| {
        let script = if preset.id == "gmail" {
            gmail_script.clone()
        } else {
            naver_script.clone()
        };
        let stream = script.spawn(Commands::default());
        Box::pin(async move { Ok(stream) })
    });
    let (app, account) = with_account(directory.path(), connector.clone()).await;
    let gmail = app
        .mail()
        .add_account("gmail", "me@gmail.com", "app-pw")
        .await
        .unwrap();
    let mut marked = Message::new(
        4,
        today(),
        raw_with_cc(&format!("{MARKER} subject"), "x@example.com", CC, "plain"),
    );
    marked.flags = vec!["\\Flagged"];
    mailboxes.change("INBOX", |inbox| {
        inbox.messages.push(marked);
        inbox.messages.push(Message::new(
            5,
            today(),
            raw("old news", "o@example.com", AGED),
        ));
    });
    accounts(app.mail().sync(None).await.unwrap());
    app.mail().set_auto_sync(true).await.unwrap();
    // The live database holds the marker (in the message and its index).
    assert_eq!(app.mail().search(MARKER, 10).await.unwrap().len(), 2);
    assert_eq!(app.mail().search(AGED, 10).await.unwrap().len(), 1);
    assert_eq!(app.mail().search(REMOVED, 10).await.unwrap().len(), 1);
    let marked = app
        .mail()
        .search(MARKER, 10)
        .await
        .unwrap()
        .into_iter()
        .find(|item| item.subject.contains("subject"))
        .unwrap();
    assert_eq!(app.mail().message(marked.id).await.unwrap().cc, CC);
    // One message ages out of the window and one account is removed before
    // the backup: their bytes were zeroed in the live store when deleted.
    let long_ago = today() - jiff::Span::new().days(120);
    mailboxes.change("INBOX", |inbox| inbox.messages[4].day = long_ago);
    accounts(app.mail().sync(Some(account)).await.unwrap());
    assert!(app.mail().search(AGED, 10).await.unwrap().is_empty());
    app.mail().remove_account(gmail.id).await.unwrap();
    assert!(app.mail().search(REMOVED, 10).await.unwrap().is_empty());

    app.backup()
        .create(file.clone(), "mail-backup".into())
        .await
        .unwrap();
    let database = backup_database(&file);
    assert!(!contains(&database, MARKER), "a message is in the backup");
    assert!(
        !contains(&database, AGED),
        "an aged-out message is in the backup"
    );
    assert!(
        !contains(&database, REMOVED),
        "a removed account's mail is in the backup"
    );
    assert!(
        !contains(&database, "CC-MARKER-74209"),
        "a Cc address is in the backup"
    );
    assert!(!contains(&database, "금요일까지 제출"));
    assert!(!contains(&database, "kim@example.com"));
    // Accounts and folders are there.
    assert!(contains(&database, "me@naver.com"));
    assert!(contains(&database, "Classes/CSE4100"));
    // The live profile keeps its mail.
    assert_eq!(app.mail().search(MARKER, 10).await.unwrap().len(), 2);

    app.backup()
        .restore(file, true, "mail-restore".into(), || {})
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), app.shutdown())
        .await
        .expect("shutdown waits for nothing the restore holds");
    drop(app);

    // Reopening in this process works only off Windows (see the app's own
    // restore test).
    #[cfg(not(windows))]
    {
        let app = open(directory.path(), connector);
        assert!(app.backup().restore_outcome().is_some());
        let mail = app.mail();
        let listed = mail.accounts().await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, account);
        assert_eq!(listed[0].address, "me@naver.com");
        assert!(listed[0].synced_at.is_none(), "the sync time was reset");
        assert!(listed[0].folders.iter().all(|f| f.messages == 0));
        assert!(mail.auto_sync().await.unwrap());
        assert!(mail.search(MARKER, 10).await.unwrap().is_empty());
        // The folder state was reset, so the next sync fetches the window
        // again under whatever UIDVALIDITY the server reports.
        let inbox = listed[0].folders[0].id;
        let state =
            crate::storage::with_store(app.store_for_test(), |s| s.mail_folder_state(inbox));
        assert_eq!(state, Ok((None, 0)));
        app.shutdown().await;
    }
}

/// Turns on what new-mail notifications need besides `email`: `proactive`,
/// global notifications (no quiet hours) and 새 메일 알림.
async fn notifications_on(app: &App) {
    app.settings()
        .set_extension(crate::extensions::PROACTIVE, true)
        .await
        .unwrap();
    crate::storage::with_store(app.store_for_test(), |s| {
        let mut settings = s.proactive_settings()?;
        settings.notifications_enabled = true;
        settings.quiet_hours.enabled = false;
        s.proactive_save_settings(&settings).map(|_| ())
    })
    .unwrap();
    app.mail().set_notify(true).await.unwrap();
}

#[tokio::test]
async fn the_new_mail_switch_is_refused_while_email_is_off_and_survives_reopen() {
    let directory = tempfile::tempdir().unwrap();
    let (connector, _) = naver(Vec::new()).connector();
    let app = open(directory.path(), connector.clone());
    assert_eq!(app.mail().notify().await.err().as_deref(), Some(OFF));
    assert_eq!(
        app.mail().set_notify(true).await.err().as_deref(),
        Some(OFF)
    );
    app.settings().set_extension(EMAIL, true).await.unwrap();
    assert!(!app.mail().notify().await.unwrap(), "off by default");
    app.mail().set_notify(true).await.unwrap();
    assert!(app.mail().notify().await.unwrap());
    // Not tied to the automatic sync.
    assert!(!app.mail().auto_sync().await.unwrap());
    app.shutdown().await;
    drop(app);
    let app = open(directory.path(), connector);
    assert!(app.mail().notify().await.unwrap());
    app.mail().set_notify(false).await.unwrap();
    assert!(!app.mail().notify().await.unwrap());
    app.shutdown().await;
}

#[tokio::test]
async fn a_new_mail_click_opens_mail_once_and_only_while_email_is_on() {
    let directory = tempfile::tempdir().unwrap();
    let (connector, _) = naver(Vec::new()).connector();
    let (app, _) = with_account(directory.path(), connector).await;
    let mut events = app.events();
    app.mail().click_notification_for_test();
    assert!(matches!(
        events.try_recv(),
        Ok(crate::shell::Event::MailClicked)
    ));
    assert!(app.mail().notification_activation().await.unwrap());
    assert!(
        !app.mail().notification_activation().await.unwrap(),
        "one shot"
    );
    app.mail().click_notification_for_test();
    app.settings().set_extension(EMAIL, false).await.unwrap();
    assert!(
        !app.mail().notification_activation().await.unwrap(),
        "refused while email is off"
    );
    app.shutdown().await;
}

#[tokio::test]
async fn a_backup_holds_no_queued_mail_and_a_restore_drops_mail_click_tokens() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("profile.rhythm-backup");
    let script = naver(korean_inbox());
    let mailboxes = script.mailboxes.clone();
    let (connector, _) = script.connector();
    let (app, _) = with_account(directory.path(), connector.clone()).await;
    notifications_on(&app).await;
    accounts(app.mail().sync(None).await.unwrap());
    mailboxes.change("INBOX", |inbox| {
        inbox
            .messages
            .push(Message::new(4, today(), raw("new", "n@example.com", "a")));
        inbox
            .messages
            .push(Message::new(5, today(), raw("newer", "n@example.com", "b")));
    });
    // The automatic sync's commit, without waiting 15 minutes for it.
    super::sync_accounts(
        &app.mail,
        app.store_for_test(),
        &AtomicBool::new(false),
        None,
        true,
    )
    .await
    .unwrap();
    let token = "ab".repeat(32);
    crate::storage::with_store(app.store_for_test(), |s| {
        assert_eq!(s.mail_notification_queue()?.len(), 2);
        // One notification went out; the next new mail waits.
        assert_eq!(s.mail_notification_reserve(&token)?, Some(2));
        Ok(())
    })
    .unwrap();
    mailboxes.change("INBOX", |inbox| {
        inbox.messages.push(Message::new(
            6,
            today(),
            raw("newest", "n@example.com", "c"),
        ));
    });
    super::sync_accounts(
        &app.mail,
        app.store_for_test(),
        &AtomicBool::new(false),
        None,
        true,
    )
    .await
    .unwrap();

    app.backup()
        .create(file.clone(), "mail-notify-backup".into())
        .await
        .unwrap();
    let snapshot = directory.path().join("snapshot.sqlite3");
    std::fs::write(&snapshot, backup_database(&file)).unwrap();
    let connection = rusqlite::Connection::open(&snapshot).unwrap();
    let queued: i64 = connection
        .query_row("SELECT COUNT(*) FROM mail_notification_queue", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(queued, 0, "the backup holds queued mail");
    drop(connection);
    // The live profile keeps its queue.
    assert_eq!(
        crate::storage::with_store(app.store_for_test(), |s| s.mail_notification_queue())
            .unwrap()
            .len(),
        1
    );

    app.backup()
        .restore(file, true, "mail-notify-restore".into(), || {})
        .await
        .unwrap();
    app.shutdown().await;
    drop(app);
    #[cfg(not(windows))]
    {
        let app = open(directory.path(), connector);
        assert!(app.backup().restore_outcome().is_some());
        assert!(app.mail().notify().await.unwrap());
        crate::storage::with_store(app.store_for_test(), |s| {
            assert_eq!(s.mail_notification_token_count()?, 0);
            assert!(s.mail_notification_queue()?.is_empty());
            assert!(!s.mail_notification_consume(&token)?);
            Ok(())
        })
        .unwrap();
        app.shutdown().await;
    }
}
