//! The sync engine against the scripted IMAP server and a temporary store;
//! every message is a synthetic RFC 5322 text written here, and no test
//! reaches a real server or keychain.
use super::{
    fake::{entry, Commands, Mailbox, Mailboxes, Message, Script},
    presets::find,
    session::{Folder, Role},
    sync::{window_start, Account, Limits, Run, Stop},
    Connector, Error,
};
use crate::{
    extensions::EMAIL,
    job::CancelToken,
    storage::{temp_store, SharedStore},
};
use jiff::civil::{date, Date};
use std::sync::{Arc, Mutex};

const TODAY: Date = date(2026, 12, 14);
/// Inside the window (it starts 2026-09-15) and just outside it.
const RECENT: Date = date(2026, 12, 1);
const OLD: Date = date(2026, 9, 14);

fn raw(subject: &str, body: &str) -> Vec<u8> {
    format!(
        "From: Kim <kim@example.com>\r\nTo: me@gmail.com\r\nSubject: {subject}\r\n\
         Cc: Copy <copy@example.com>, team@example.com\r\n\
         Date: Tue, 01 Dec 2026 09:00:00 +0900\r\nMessage-ID: <{subject}@example.com>\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n"
    )
    .into_bytes()
}

fn message(uid: u32, day: Date) -> Message {
    Message::new(uid, day, raw(&format!("m{uid}"), &format!("body {uid}")))
}

struct Setup {
    _directory: tempfile::TempDir,
    store: SharedStore,
    account: i64,
    mailboxes: Mailboxes,
    connector: Connector,
    commands: Commands,
}

/// A store with `email` on and one Gmail account, and a server with Gmail's
/// Korean folders: INBOX and Sent hold `inbox` and `sent`; every other
/// folder is empty, so only the skipped ones would fail if examined.
fn setup(script: Script, inbox: Vec<Message>, sent: Vec<Message>) -> Setup {
    let (directory, store) = temp_store();
    store.set_enabled(EMAIL, true).unwrap();
    let account = store
        .mail_add_account("gmail", "me@gmail.com", &[])
        .unwrap()
        .id;
    let mailboxes = script.mailboxes.clone();
    mailboxes.set(
        "INBOX",
        Mailbox {
            uid_validity: 7,
            messages: inbox,
        },
    );
    mailboxes.set(
        "[Gmail]/&vPSwuNO4ycDVaA-",
        Mailbox {
            uid_validity: 7,
            messages: sent,
        },
    );
    mailboxes.set(
        "[Gmail]/&vMTUXNO4ycDVaA-",
        Mailbox {
            uid_validity: 7,
            messages: Vec::new(),
        },
    );
    let (connector, commands) = script.connector();
    Setup {
        _directory: directory,
        store: Arc::new(Mutex::new(store)),
        account,
        mailboxes,
        connector,
        commands,
    }
}

impl Setup {
    async fn sync_with(&self, limits: Limits, cancel: &CancelToken) -> Result<usize, Stop> {
        self.sync_as(limits, cancel, false).await
    }

    async fn sync_as(
        &self,
        limits: Limits,
        cancel: &CancelToken,
        automatic: bool,
    ) -> Result<usize, Stop> {
        let run = Run {
            store: &self.store,
            cancel,
            limits,
            since: window_start(TODAY),
            automatic,
        };
        let account = Account {
            id: self.account,
            preset: find("gmail").unwrap(),
            address: "me@gmail.com",
            password: "app-password",
        };
        run.account(&self.connector, &account).await
    }

    async fn sync(&self) -> Result<usize, Stop> {
        self.sync_with(Limits::DEFAULT, &CancelToken::new()).await
    }

    fn folder(&self, name: &str) -> i64 {
        let store = self.store.lock().unwrap();
        store
            .mail_folders(self.account)
            .unwrap()
            .into_iter()
            .find(|folder| folder.name == name)
            .unwrap()
            .id
    }

    fn uids(&self, name: &str) -> Vec<u32> {
        let folder = self.folder(name);
        self.store.lock().unwrap().mail_stored_uids(folder).unwrap()
    }

    fn state(&self, name: &str) -> (Option<u32>, u32) {
        let folder = self.folder(name);
        self.store
            .lock()
            .unwrap()
            .mail_folder_state(folder)
            .unwrap()
    }

    /// The UIDs of each body FETCH, in order.
    fn body_fetches(&self) -> Vec<String> {
        self.commands
            .all()
            .into_iter()
            .filter(|command| command.contains("BODY.PEEK"))
            .map(|command| command.split(' ').nth(2).unwrap().to_owned())
            .collect()
    }
}

/// Every command a read-only sync sends; anything else would be a write or
/// a fetch that sets `\Seen`.
fn assert_read_only(commands: &Commands) {
    for command in commands.all() {
        let verb = command.split(' ').next().unwrap().to_ascii_uppercase();
        match verb.as_str() {
            "LOGIN" | "LIST" | "EXAMINE" | "LOGOUT" => {}
            "UID" => {
                let sub = command.split(' ').nth(1).unwrap().to_ascii_uppercase();
                assert!(["SEARCH", "FETCH"].contains(&sub.as_str()), "{command}");
                let upper = command.to_ascii_uppercase();
                // `BODY[` without `.PEEK`, `RFC822` and `RFC822.TEXT` set \Seen.
                assert!(!upper.contains("BODY["), "{command}");
                assert!(!upper.contains("RFC822 ") && !upper.contains("RFC822)"));
                assert!(!upper.contains("RFC822.TEXT") && !upper.contains("RFC822.HEADER"));
            }
            other => panic!("sent {other}: {command}"),
        }
    }
}

fn examined(commands: &Commands) -> Vec<String> {
    commands
        .all()
        .into_iter()
        .filter_map(|c| {
            c.strip_prefix("EXAMINE ")
                .map(|n| n.trim_matches('"').to_owned())
        })
        .collect()
}

#[tokio::test]
async fn a_first_sync_stores_the_window_of_the_synced_folders_only() {
    let setup = setup(
        Script::gmail_korean(),
        vec![
            message(1, OLD),
            message(2, RECENT).flags(&["\\Seen", "\\Flagged"]),
            message(3, TODAY),
        ],
        vec![message(5, RECENT)],
    );
    // All Mail, Junk, Trash, Drafts and 중요 (`\Important`) hold mail too,
    // which must never be read.
    for name in [
        "[Gmail]/&yATMtLz0rQDVaA-",
        "[Gmail]/&wqTTOA-",
        "[Gmail]/&1zTJwNG1-",
        "[Gmail]/&x4TC3Lz0rQDVaA-",
        "[Gmail]/&yRHGlA-",
    ] {
        setup.mailboxes.set(
            name,
            Mailbox {
                uid_validity: 1,
                messages: vec![message(9, RECENT)],
            },
        );
    }
    assert_eq!(setup.sync().await, Ok(3));
    assert_eq!(setup.uids("INBOX"), [2, 3]);
    assert_eq!(setup.uids("[Gmail]/&vPSwuNO4ycDVaA-"), [5]);
    assert_eq!(setup.state("INBOX"), (Some(7), 3));
    assert_eq!(
        examined(&setup.commands),
        [
            "INBOX",
            "[Gmail]/&vPSwuNO4ycDVaA-",
            "[Gmail]/&vMTUXNO4ycDVaA-",
        ]
    );
    assert_read_only(&setup.commands);
    assert!(setup
        .commands
        .all()
        .contains(&"UID SEARCH SINCE 15-Sep-2026".to_owned()));

    let store = setup.store.lock().unwrap();
    // 중요 is not stored at all, so it is neither listed nor synced.
    assert!(!store
        .mail_folders(setup.account)
        .unwrap()
        .iter()
        .any(|folder| folder.name == "[Gmail]/&yRHGlA-"));
    let inbox = setup_folder(&store, setup.account, "INBOX");
    let items = store.mail_messages(inbox, None, 10).unwrap();
    assert_eq!(
        items
            .iter()
            .map(|item| (item.subject.as_str(), item.seen, item.flagged))
            .collect::<Vec<_>>(),
        [("m3", false, false), ("m2", true, true)]
    );
    assert_eq!(items[0].from, "Kim <kim@example.com>");
    assert_eq!(items[0].received_at, "2026-12-14T00:30:00Z");
    assert_eq!(items[0].snippet, "body 3");
    let full = store.mail_message(items[1].id).unwrap().unwrap();
    assert_eq!(full.flags, ["\\Seen", "\\Flagged"]);
    assert_eq!(full.body_text, "body 2\n");
    assert_eq!(full.to, "me@gmail.com");
    assert_eq!(full.cc, "Copy <copy@example.com>, team@example.com");
}

fn setup_folder(store: &crate::storage::Store, account: i64, name: &str) -> i64 {
    store
        .mail_folders(account)
        .unwrap()
        .into_iter()
        .find(|folder| folder.name == name)
        .unwrap()
        .id
}

#[tokio::test]
async fn a_later_sync_fetches_only_new_uids_and_follows_flags_expunges_and_age() {
    let setup = setup(
        Script::gmail_korean(),
        vec![message(1, RECENT), message(2, RECENT), message(3, RECENT)],
        Vec::new(),
    );
    assert_eq!(setup.sync().await, Ok(3));
    setup.mailboxes.change("INBOX", |inbox| {
        // 1 aged out of the window, 2 was read elsewhere, 3 was expunged,
        // 4 is new.
        inbox.messages[0].day = OLD;
        inbox.messages[1].flags = vec!["\\Seen"];
        inbox.messages.remove(2);
        inbox.messages.push(message(4, TODAY));
    });
    assert_eq!(setup.sync().await, Ok(1));
    assert_eq!(setup.uids("INBOX"), [2, 4]);
    assert_eq!(setup.body_fetches(), ["1:3", "4"]);
    let store = setup.store.lock().unwrap();
    let inbox = setup_folder(&store, setup.account, "INBOX");
    let seen: Vec<_> = store
        .mail_messages(inbox, None, 10)
        .unwrap()
        .iter()
        .map(|item| (item.subject.clone(), item.seen))
        .collect();
    assert_eq!(seen, [("m4".into(), false), ("m2".into(), true)]);
    drop(store);
    assert_read_only(&setup.commands);
}

#[tokio::test]
async fn a_new_uidvalidity_starts_the_folder_over() {
    let setup = setup(
        Script::gmail_korean(),
        vec![message(1, RECENT), message(2, RECENT)],
        Vec::new(),
    );
    assert_eq!(setup.sync().await, Ok(2));
    setup.mailboxes.change("INBOX", |inbox| {
        inbox.uid_validity = 8;
        // The same UIDs now name other messages.
        inbox.messages = vec![
            Message::new(1, RECENT, raw("renumbered", "new one")),
            Message::new(2, RECENT, raw("renumbered-2", "new two")),
        ];
    });
    assert_eq!(setup.sync().await, Ok(2));
    assert_eq!(setup.state("INBOX"), (Some(8), 2));
    let store = setup.store.lock().unwrap();
    let inbox = setup_folder(&store, setup.account, "INBOX");
    let subjects: Vec<_> = store
        .mail_messages(inbox, None, 10)
        .unwrap()
        .into_iter()
        .map(|item| item.subject)
        .collect();
    assert_eq!(subjects, ["renumbered-2", "renumbered"]);
}

#[tokio::test]
async fn a_message_over_the_size_cap_is_stored_as_its_headers() {
    let mut big = message(2, RECENT);
    big.size = Some(Limits::DEFAULT.max_message + 1);
    let setup = setup(
        Script::gmail_korean(),
        vec![message(1, RECENT), big],
        Vec::new(),
    );
    assert_eq!(setup.sync().await, Ok(2));
    assert!(setup
        .commands
        .all()
        .contains(&"UID FETCH 2 (UID BODY.PEEK[HEADER])".to_owned()));
    let store = setup.store.lock().unwrap();
    let inbox = setup_folder(&store, setup.account, "INBOX");
    let items = store.mail_messages(inbox, None, 10).unwrap();
    assert_eq!(items[0].subject, "m2");
    assert!(items[0].too_large && !items[1].too_large);
    let full = store.mail_message(items[0].id).unwrap().unwrap();
    assert_eq!(full.body_text, "");
    assert_eq!(full.cc, "Copy <copy@example.com>, team@example.com");
    assert_eq!(full.size, u64::from(Limits::DEFAULT.max_message + 1));
}

#[tokio::test]
async fn at_most_two_thousand_new_messages_per_folder_and_sync_newest_first() {
    let inbox: Vec<_> = (1..=2_010)
        .map(|uid| Message::new(uid, RECENT, format!("Subject: {uid}\r\n\r\nx\r\n")))
        .collect();
    let setup = setup(Script::gmail_korean(), inbox, Vec::new());
    assert_eq!(setup.sync().await, Ok(2_000));
    let stored = setup.uids("INBOX");
    assert_eq!(stored.first(), Some(&11));
    assert_eq!(stored.last(), Some(&2_010));
    // 50 per FETCH, newest first.
    let fetches = setup.body_fetches();
    assert_eq!(fetches.len(), 40);
    assert_eq!(fetches[0], "1961:2010");
    assert_eq!(setup.sync().await, Ok(10));
    assert_eq!(setup.uids("INBOX").len(), 2_010);
}

#[tokio::test]
async fn a_cancel_between_chunks_keeps_what_was_committed() {
    let cancel = CancelToken::new();
    let cancelled = cancel.clone();
    let script = Script::gmail_korean().on_body_fetch(move |number| {
        if number == 2 {
            cancelled.cancel();
        }
    });
    let inbox = (1..=5).map(|uid| message(uid, RECENT)).collect();
    let setup = setup(script, inbox, Vec::new());
    let limits = Limits {
        chunk_messages: 2,
        ..Limits::DEFAULT
    };
    assert_eq!(setup.sync_with(limits, &cancel).await, Err(Stop::Cancelled));
    // The first chunk (the newest two) is stored with a matching state; the
    // second, cancelled while it was fetched, is not.
    assert_eq!(setup.uids("INBOX"), [4, 5]);
    assert_eq!(setup.state("INBOX"), (Some(7), 5));
    // The next sync picks up the rest.
    assert_eq!(setup.sync_with(limits, &CancelToken::new()).await, Ok(3));
    assert_eq!(setup.uids("INBOX"), [1, 2, 3, 4, 5]);
}

#[tokio::test]
async fn turning_email_off_mid_sync_commits_nothing_more() {
    let store_slot: Arc<Mutex<Option<SharedStore>>> = Arc::default();
    let hook_store = store_slot.clone();
    let script = Script::gmail_korean().on_body_fetch(move |number| {
        if number == 2 {
            let store = hook_store.lock().unwrap().clone().unwrap();
            store.lock().unwrap().set_enabled(EMAIL, false).unwrap();
        }
    });
    let inbox = (1..=5).map(|uid| message(uid, RECENT)).collect();
    let setup = setup(script, inbox, Vec::new());
    *store_slot.lock().unwrap() = Some(setup.store.clone());
    let limits = Limits {
        chunk_messages: 2,
        ..Limits::DEFAULT
    };
    let result = setup.sync_with(limits, &CancelToken::new()).await;
    assert_eq!(
        result,
        Err(Stop::Off("메일 확장 기능이 꺼져 있습니다.".into()))
    );
    assert_eq!(setup.uids("INBOX"), [4, 5]);
    assert!(!setup
        .commands
        .all()
        .iter()
        .any(|command| command.contains("Gmail]/&vPSwuNO4ycDVaA-")));
}

#[tokio::test]
async fn a_connection_dropped_mid_folder_fails_the_account_without_storing() {
    // A dropped connection is a mail error, not a panic or a partial commit.
    let script = Script {
        close_on: Some("UID"),
        ..Script::accepting(vec![entry("", "INBOX")])
    };
    let setup = setup(script, vec![message(1, RECENT)], Vec::new());
    assert_eq!(setup.sync().await, Err(Stop::Mail(Error::Disconnected)));
    assert!(setup.uids("INBOX").is_empty());
}

impl Setup {
    /// Serves the same folders from now on with another script's behavior.
    fn serve(&mut self, mut script: Script) {
        script.mailboxes = self.mailboxes.clone();
        let (connector, commands) = script.connector();
        self.connector = connector;
        self.commands = commands;
    }
}

#[tokio::test]
async fn a_folder_the_server_refuses_to_open_is_skipped_with_its_rows_kept() {
    let mut setup = setup(
        Script::gmail_korean(),
        vec![message(1, RECENT), message(2, RECENT)],
        vec![message(5, RECENT)],
    );
    assert_eq!(setup.sync().await, Ok(3));
    setup
        .mailboxes
        .change("INBOX", |inbox| inbox.messages.push(message(3, TODAY)));
    setup.mailboxes.change("[Gmail]/&vPSwuNO4ycDVaA-", |sent| {
        sent.messages.push(message(6, TODAY))
    });
    setup.serve(Script {
        refuse_examine: vec!["INBOX"],
        ..Script::gmail_korean()
    });
    // INBOX answers NO: skipped, its rows kept; the later Sent still syncs.
    assert_eq!(setup.sync().await, Ok(1));
    assert_eq!(setup.uids("INBOX"), [1, 2]);
    assert_eq!(setup.uids("[Gmail]/&vPSwuNO4ycDVaA-"), [5, 6]);
    assert_read_only(&setup.commands);

    // Every folder refused: that is worth an error.
    setup.serve(Script {
        refuse_examine: vec![
            "INBOX",
            "[Gmail]/&vPSwuNO4ycDVaA-",
            "[Gmail]/&vMTUXNO4ycDVaA-",
        ],
        ..Script::gmail_korean()
    });
    assert_eq!(setup.sync().await, Err(Stop::Mail(Error::NoFolder)));
    assert_eq!(
        Error::NoFolder.message(find("gmail").unwrap()),
        "Gmail 서버가 메일함을 열어 주지 않았습니다. 잠시 뒤 다시 시도해 주세요."
    );
    assert_eq!(setup.uids("INBOX"), [1, 2]);
}

#[tokio::test]
async fn a_folder_removed_by_a_check_mid_sync_is_skipped() {
    let store_slot: Arc<Mutex<Option<(SharedStore, i64)>>> = Arc::default();
    let hook_store = store_slot.clone();
    let script = Script::gmail_korean().on_body_fetch(move |number| {
        if number == 2 {
            // A check that no longer lists INBOX replaces the folders.
            let (store, account) = hook_store.lock().unwrap().clone().unwrap();
            let sent = Folder {
                name: "[Gmail]/&vPSwuNO4ycDVaA-".into(),
                delimiter: Some("/".into()),
                role: Some(Role::Sent),
                selectable: true,
            };
            store
                .lock()
                .unwrap()
                .mail_record_check(account, &[sent])
                .unwrap();
        }
    });
    let inbox = (1..=5).map(|uid| message(uid, RECENT)).collect();
    let setup = setup(script, inbox, vec![message(9, RECENT)]);
    *store_slot.lock().unwrap() = Some((setup.store.clone(), setup.account));
    let limits = Limits {
        chunk_messages: 2,
        ..Limits::DEFAULT
    };
    // INBOX's second chunk finds its folder gone and stops quietly; Sent
    // still syncs.
    assert_eq!(setup.sync_with(limits, &CancelToken::new()).await, Ok(1));
    assert_eq!(setup.uids("[Gmail]/&vPSwuNO4ycDVaA-"), [9]);
}

#[tokio::test(start_paused = true)]
async fn a_body_that_never_arrives_is_stored_as_headers_and_not_tried_again() {
    let mut stuck = message(2, RECENT);
    // Announced at 2 MiB: fetched on its own, with 30 s + 32 s per reply.
    stuck.size = Some(2 * 1024 * 1024);
    stuck.stall = true;
    let setup = setup(
        Script::gmail_korean(),
        vec![message(1, RECENT), stuck, message(3, RECENT)],
        Vec::new(),
    );
    let started = tokio::time::Instant::now();
    assert_eq!(setup.sync().await, Ok(3));
    let waited = started.elapsed();
    assert!(waited >= std::time::Duration::from_secs(62), "{waited:?}");
    assert!(waited < std::time::Duration::from_secs(90), "{waited:?}");
    assert_eq!(setup.uids("INBOX"), [1, 2, 3]);
    {
        let store = setup.store.lock().unwrap();
        let inbox = setup_folder(&store, setup.account, "INBOX");
        let items = store.mail_messages(inbox, None, 10).unwrap();
        let two = items.iter().find(|item| item.subject == "m2").unwrap();
        assert!(two.too_large);
        assert_eq!(two.from, "Kim <kim@example.com>");
        assert_eq!(store.mail_message(two.id).unwrap().unwrap().body_text, "");
    }
    // The body fetch was given up once; the next sync does not ask again.
    let fetches_of_two = |setup: &Setup| {
        setup
            .body_fetches()
            .iter()
            .filter(|set| set.as_str() == "2")
            .count()
    };
    assert_eq!(fetches_of_two(&setup), 2, "the body, then the headers");
    let started = tokio::time::Instant::now();
    assert_eq!(setup.sync().await, Ok(0));
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    assert_eq!(fetches_of_two(&setup), 2);
    assert_read_only(&setup.commands);
}

/// New-mail notifications may go out: `proactive`, global notifications
/// (no quiet hours) and 새 메일 알림 on.
fn notifying(setup: &Setup) {
    let store = setup.store.lock().unwrap();
    store
        .set_enabled(crate::extensions::PROACTIVE, true)
        .unwrap();
    let mut settings = store.proactive_settings().unwrap();
    settings.notifications_enabled = true;
    settings.quiet_hours.enabled = false;
    store.proactive_save_settings(&settings).unwrap();
    store.mail_set_notify(true).unwrap();
}

impl Setup {
    async fn automatic(&self) -> Result<usize, Stop> {
        self.sync_as(Limits::DEFAULT, &CancelToken::new(), true)
            .await
    }

    /// The UIDs queued for a new-mail notification, with their folder.
    fn queued(&self) -> Vec<(String, u32)> {
        let store = self.store.lock().unwrap();
        let ids = store.mail_notification_queue().unwrap();
        let folders = store.mail_folders(self.account).unwrap();
        let mut queued = Vec::new();
        for folder in folders {
            for item in store.mail_messages(folder.id, None, 200).unwrap() {
                if ids.contains(&item.id) {
                    let uid = store
                        .mail_message(item.id)
                        .unwrap()
                        .unwrap()
                        .item
                        .subject
                        .trim_start_matches('m')
                        .parse()
                        .unwrap();
                    queued.push((folder.name.clone(), uid));
                }
            }
        }
        queued.sort();
        queued
    }
}

#[tokio::test]
async fn only_an_automatic_sync_queues_new_unread_inbox_mail() {
    let setup = setup(
        Script::gmail_korean(),
        vec![message(1, RECENT), message(2, RECENT)],
        vec![message(3, RECENT)],
    );
    notifying(&setup);
    // A folder's first sync announces nothing, even automatically.
    assert_eq!(setup.automatic().await, Ok(3));
    assert!(setup.queued().is_empty());
    setup.mailboxes.change("INBOX", |inbox| {
        inbox.messages.push(message(4, TODAY));
        inbox.messages.push(message(5, TODAY).flags(&["\\Seen"]));
    });
    setup.mailboxes.change("[Gmail]/&vPSwuNO4ycDVaA-", |sent| {
        sent.messages.push(message(6, TODAY))
    });
    // An explicit sync stores them and queues nothing.
    assert_eq!(setup.sync().await, Ok(3));
    assert!(setup.queued().is_empty());
    // The next new mail comes with the automatic sync: only unread INBOX
    // mail above the previous last_uid.
    setup.mailboxes.change("INBOX", |inbox| {
        inbox.messages.push(message(7, TODAY));
        inbox.messages.push(message(8, TODAY).flags(&["\\Seen"]));
        inbox.messages.push(message(9, TODAY));
    });
    setup.mailboxes.change("[Gmail]/&vPSwuNO4ycDVaA-", |sent| {
        sent.messages.push(message(10, TODAY))
    });
    assert_eq!(setup.automatic().await, Ok(4));
    assert_eq!(
        setup.queued(),
        [("INBOX".to_owned(), 7), ("INBOX".to_owned(), 9)]
    );
    assert_read_only(&setup.commands);
}

#[tokio::test]
async fn a_new_uidvalidity_announces_nothing() {
    let setup = setup(
        Script::gmail_korean(),
        vec![message(1, RECENT), message(2, RECENT)],
        Vec::new(),
    );
    notifying(&setup);
    assert_eq!(setup.automatic().await, Ok(2));
    setup.mailboxes.change("INBOX", |inbox| {
        inbox.uid_validity = 8;
        inbox.messages = vec![message(1, RECENT), message(2, RECENT), message(3, TODAY)];
    });
    assert_eq!(setup.automatic().await, Ok(3));
    assert!(setup.queued().is_empty());
}

#[tokio::test]
async fn an_automatic_sync_queues_nothing_while_notifications_are_off() {
    let setup = setup(Script::gmail_korean(), vec![message(1, RECENT)], Vec::new());
    notifying(&setup);
    assert_eq!(setup.automatic().await, Ok(1));
    setup.store.lock().unwrap().mail_set_notify(false).unwrap();
    setup
        .mailboxes
        .change("INBOX", |inbox| inbox.messages.push(message(2, TODAY)));
    assert_eq!(setup.automatic().await, Ok(1));
    {
        let store = setup.store.lock().unwrap();
        store.mail_set_notify(true).unwrap();
        let mut settings = store.proactive_settings().unwrap();
        settings.notifications_enabled = false;
        store.proactive_save_settings(&settings).unwrap();
    }
    setup
        .mailboxes
        .change("INBOX", |inbox| inbox.messages.push(message(3, TODAY)));
    assert_eq!(setup.automatic().await, Ok(1));
    assert!(setup.queued().is_empty());
}

#[tokio::test]
async fn an_inbox_whose_window_was_empty_announces_its_first_new_mail() {
    let setup = setup(Script::gmail_korean(), Vec::new(), Vec::new());
    notifying(&setup);
    assert_eq!(setup.automatic().await, Ok(0));
    assert_eq!(setup.state("INBOX"), (Some(7), 0));
    setup
        .mailboxes
        .change("INBOX", |inbox| inbox.messages.push(message(1, TODAY)));
    assert_eq!(setup.automatic().await, Ok(1));
    assert_eq!(setup.queued(), [("INBOX".to_owned(), 1)]);
}

#[tokio::test]
async fn a_first_sync_cut_short_and_then_completed_announces_nothing() {
    let cancel = CancelToken::new();
    let cancelled = cancel.clone();
    let script = Script::gmail_korean().on_body_fetch(move |number| {
        if number == 2 {
            cancelled.cancel();
        }
    });
    let inbox = (1..=5).map(|uid| message(uid, RECENT)).collect();
    let setup = setup(script, inbox, Vec::new());
    notifying(&setup);
    let limits = Limits {
        chunk_messages: 2,
        ..Limits::DEFAULT
    };
    assert_eq!(
        setup.sync_as(limits, &cancel, true).await,
        Err(Stop::Cancelled)
    );
    assert_eq!(setup.state("INBOX"), (Some(7), 5));
    // Mail that arrives before the first sync completes is part of the
    // window it had not stored yet, even above last_uid.
    setup
        .mailboxes
        .change("INBOX", |inbox| inbox.messages.push(message(6, TODAY)));
    assert_eq!(
        setup.sync_as(limits, &CancelToken::new(), true).await,
        Ok(4)
    );
    assert!(setup.queued().is_empty());
    // A first sync cut short by the per-sync limit does not count either.
    let setup = {
        let inbox = (1..=3).map(|uid| message(uid, RECENT)).collect();
        let setup = self::setup(Script::gmail_korean(), inbox, Vec::new());
        notifying(&setup);
        setup
    };
    let few = Limits {
        new_per_folder: 2,
        ..Limits::DEFAULT
    };
    assert_eq!(setup.sync_as(few, &CancelToken::new(), true).await, Ok(2));
    setup
        .mailboxes
        .change("INBOX", |inbox| inbox.messages.push(message(4, TODAY)));
    assert_eq!(setup.sync_as(few, &CancelToken::new(), true).await, Ok(2));
    assert!(setup.queued().is_empty());
    // Now the whole window is stored, so the next new mail is announced.
    setup
        .mailboxes
        .change("INBOX", |inbox| inbox.messages.push(message(5, TODAY)));
    assert_eq!(setup.sync_as(few, &CancelToken::new(), true).await, Ok(1));
    assert_eq!(setup.queued(), [("INBOX".to_owned(), 5)]);
}
