//! Migration 047 and the mail account tables.
use super::{
    temp_store, Store, SCHEMA_VERSION, UNDO_DDAY, UNDO_MAIL, UNDO_MAIL_CC, UNDO_MAIL_NOTIFY,
    UNDO_MAIL_OPENED, UNDO_SKIPPED_TITLE, UNDO_TA_COURSES,
};

use crate::mail::session::{Folder, Role};
use rusqlite::Connection;

fn folder(name: &str, role: Option<Role>) -> Folder {
    Folder {
        name: name.into(),
        delimiter: Some("/".into()),
        role,
        selectable: true,
    }
}

fn names(store: &Store, id: i64) -> Vec<(String, Option<Role>)> {
    store
        .mail_account(id)
        .unwrap()
        .unwrap()
        .folders
        .into_iter()
        .map(|folder| (folder.name, folder.role))
        .collect()
}

fn count(store: &Store, sql: &str) -> i64 {
    store
        .connection
        .query_row(sql, [], |row| row.get(0))
        .unwrap()
}

fn add_message(store: &Store, folder: i64, uid: i64, subject: &str) {
    store
        .connection
        .execute(
            "INSERT INTO mail_messages(folder_id,uid,subject,from_address,received_at,body_text)
             VALUES(?1,?2,?3,'조교 <ta@sogang.ac.kr>','2026-12-14T00:00:00Z','과제 제출 안내 본문')",
            rusqlite::params![folder, uid, subject],
        )
        .unwrap();
}

#[test]
fn an_account_keeps_its_folders_and_one_row_per_preset_and_address() {
    let (_directory, store) = temp_store();
    let account = store
        .mail_add_account(
            "gmail",
            "me@gmail.com",
            &[
                folder("INBOX", Some(Role::Inbox)),
                folder("[Gmail]/&vPSwuNO4ycDVaA-", Some(Role::Sent)),
            ],
        )
        .unwrap();
    assert_eq!(account.preset, "gmail");
    assert!(account.checked_at.is_some() && account.last_error.is_none());
    assert_eq!(account.folders.len(), 2);
    assert!(store.mail_account_exists("gmail", "me@gmail.com").unwrap());
    assert_eq!(
        store.mail_add_account("gmail", "me@gmail.com", &[]),
        Err("이미 추가한 메일 계정입니다.".into())
    );
    // A refused duplicate leaves no folders behind.
    assert_eq!(count(&store, "SELECT COUNT(*) FROM mail_folders"), 2);
    // Only the four presets.
    assert!(store
        .mail_add_account("outlook", "me@outlook.com", &[])
        .is_err());
    assert_eq!(store.mail_accounts().unwrap(), [account]);
}

#[test]
fn a_check_keeps_sync_state_by_name_and_drops_gone_folders_with_their_mail() {
    let (_directory, store) = temp_store();
    let account = store
        .mail_add_account(
            "naver",
            "me@naver.com",
            &[folder("INBOX", Some(Role::Inbox)), folder("Old", None)],
        )
        .unwrap();
    let inbox = account.folders[0].id;
    let old = account.folders[1].id;
    store
        .connection
        .execute(
            "UPDATE mail_folders SET uid_validity=7,last_uid=40 WHERE id=?1",
            [inbox],
        )
        .unwrap();
    add_message(&store, inbox, 40, "과제 안내");
    add_message(&store, old, 3, "보관함 정리 안내");
    let archived = "SELECT COUNT(*) FROM mail_messages_fts WHERE mail_messages_fts MATCH '보관함'";
    assert_eq!(count(&store, archived), 1);
    store
        .mail_record_error(account.id, "네이버 메일 서버가 응답하지 않습니다.")
        .unwrap();
    assert!(store
        .mail_account(account.id)
        .unwrap()
        .unwrap()
        .last_error
        .is_some());

    store
        .mail_record_check(
            account.id,
            &[
                folder("INBOX", Some(Role::Inbox)),
                folder("Sent Messages", Some(Role::Sent)),
            ],
        )
        .unwrap();
    assert_eq!(
        names(&store, account.id),
        [
            ("INBOX".to_string(), Some(Role::Inbox)),
            ("Sent Messages".to_string(), Some(Role::Sent))
        ]
    );
    let refreshed = store.mail_account(account.id).unwrap().unwrap();
    assert_eq!(refreshed.folders[0].id, inbox, "the folder row stays");
    assert!(refreshed.last_error.is_none());
    assert_eq!(
        count(
            &store,
            "SELECT last_uid FROM mail_folders WHERE name='INBOX'"
        ),
        40
    );
    assert_eq!(count(&store, "SELECT COUNT(*) FROM mail_messages"), 1);
    assert_eq!(count(&store, archived), 0);
    assert!(store.mail_record_check(999, &[]).is_err());
    assert!(store.mail_record_error(999, "x").is_err());
}

#[test]
fn removing_an_account_cascades_to_folders_messages_and_search() {
    let (_directory, store) = temp_store();
    let account = store
        .mail_add_account(
            "sogang",
            "me@sogang.ac.kr",
            &[folder("INBOX", Some(Role::Inbox))],
        )
        .unwrap();
    let other = store
        .mail_add_account("daum", "me@daum.net", &[folder("INBOX", Some(Role::Inbox))])
        .unwrap();
    add_message(&store, account.folders[0].id, 1, "중간고사 일정");
    add_message(&store, other.folders[0].id, 1, "다른 계정의 안내문");
    let found = |query: &str| {
        count(
            &store,
            &format!(
                "SELECT COUNT(*) FROM mail_messages_fts WHERE mail_messages_fts MATCH '{query}'"
            ),
        )
    };
    assert_eq!(found("중간고사"), 1);
    assert_eq!(found("sogang"), 2, "the sender is searchable");
    store
        .connection
        .execute(
            "UPDATE mail_messages SET subject='기말고사 일정' WHERE subject='중간고사 일정'",
            [],
        )
        .unwrap();
    assert_eq!((found("중간고사"), found("기말고사")), (0, 1));

    assert!(store.mail_remove_account(account.id).unwrap());
    assert!(!store.mail_remove_account(account.id).unwrap());
    assert_eq!(count(&store, "SELECT COUNT(*) FROM mail_folders"), 1);
    assert_eq!(count(&store, "SELECT COUNT(*) FROM mail_messages"), 1);
    assert_eq!((found("기말고사"), found("안내문")), (0, 1));
}

#[test]
fn rows_outside_the_schema_rules_are_refused() {
    let (_directory, store) = temp_store();
    let account = store
        .mail_add_account("gmail", "me@gmail.com", &[folder("INBOX", None)])
        .unwrap();
    let folder = account.folders[0].id;
    for sql in [
        format!("UPDATE mail_folders SET role='spam' WHERE id={folder}"),
        format!("UPDATE mail_folders SET selectable=2 WHERE id={folder}"),
        format!("INSERT INTO mail_messages(folder_id,uid,received_at) VALUES({folder},0,'x')"),
        "INSERT INTO mail_folders(account_id,name,selectable) VALUES(999,'INBOX',1)".to_string(),
        format!(
            "UPDATE mail_folders SET name='{}' WHERE id={folder}",
            "x".repeat(1025)
        ),
        format!("UPDATE mail_folders SET name='' WHERE id={folder}"),
        format!(
            "UPDATE mail_folders SET delimiter='{}' WHERE id={folder}",
            "/".repeat(1025)
        ),
        "UPDATE mail_preferences SET auto_sync=2".to_string(),
        "INSERT INTO mail_preferences(id,auto_sync) VALUES(2,0)".to_string(),
    ] {
        assert!(store.connection.execute(&sql, []).is_err(), "{sql}");
    }
    store
        .connection
        .execute(
            &format!(
                "UPDATE mail_folders SET name='{}' WHERE id={folder}",
                "가".repeat(1024)
            ),
            [],
        )
        .unwrap();
    add_message(&store, folder, 5, "하나");
    assert!(store
        .connection
        .execute(
            &format!("INSERT INTO mail_messages(folder_id,uid,received_at) VALUES({folder},5,'x')"),
            []
        )
        .is_err());
}

#[test]
fn auto_sync_starts_off_and_survives_reopen() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("rhythm.sqlite3");
    let store = Store::open(&path).unwrap();
    assert!(!store.mail_auto_sync().unwrap());
    store.mail_set_auto_sync(true).unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    assert!(store.mail_auto_sync().unwrap());
    store.mail_set_auto_sync(false).unwrap();
    assert!(!Store::open(&path).unwrap().mail_auto_sync().unwrap());
}

/// A schema-46 profile with settings, an extension choice and a todo.
fn at_schema_46(path: &std::path::Path, extra: &str) {
    let store = Store::open(path).unwrap();
    store.set_enabled("calendar", true).unwrap();
    store
        .save(&super::Settings {
            theme: "dark".into(),
            ..super::Settings::default()
        })
        .unwrap();
    store
        .connection
        .execute_batch(&format!(
            "{UNDO_SKIPPED_TITLE}{UNDO_MAIL_CC}{UNDO_DDAY}{UNDO_TA_COURSES}{UNDO_MAIL_OPENED}{UNDO_MAIL_NOTIFY}{UNDO_MAIL}{extra}PRAGMA user_version=46;"
        ))
        .unwrap();
}

#[test]
fn a_schema_46_profile_gains_empty_mail_tables_with_email_off() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("rhythm.sqlite3");
    at_schema_46(&path, "");
    let store = Store::open(&path).unwrap();
    assert_eq!(store.info().unwrap().schema_version, SCHEMA_VERSION);
    assert_eq!(store.settings().unwrap().theme, "dark");
    assert!(store.enabled("calendar").unwrap());
    // No preference row: `email` reads as off on upgraded profiles too.
    assert!(!store.enabled(crate::extensions::EMAIL).unwrap());
    assert_eq!(
        count(
            &store,
            "SELECT COUNT(*) FROM extension_preferences WHERE extension_id='email'"
        ),
        0
    );
    assert!(store.mail_accounts().unwrap().is_empty());
    assert!(!store.mail_auto_sync().unwrap());
}

#[test]
fn a_failed_047_leaves_the_schema_46_profile_unchanged() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("rhythm.sqlite3");
    // A table left behind makes 047's last statement fail.
    at_schema_46(&path, "CREATE TABLE mail_preferences(sentinel TEXT); INSERT INTO mail_preferences VALUES('keep'); ");
    assert!(Store::open(&path).is_err());
    let connection = Connection::open(&path).unwrap();
    let version: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 46);
    let sentinel: String = connection
        .query_row("SELECT sentinel FROM mail_preferences", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(sentinel, "keep");
    for table in [
        "mail_accounts",
        "mail_folders",
        "mail_messages",
        "mail_messages_fts",
    ] {
        let exists: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name=?1)",
                [table],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!exists, "{table} survived the rollback");
    }
}

#[test]
fn a_profile_newer_than_047_is_refused() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("rhythm.sqlite3");
    drop(Store::open(&path).unwrap());
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch(&format!("PRAGMA user_version={};", SCHEMA_VERSION + 1))
        .unwrap();
    drop(connection);
    assert!(Store::open(&path).is_err());
}

#[test]
fn a_page_continues_after_its_cursor_even_when_that_row_was_deleted() {
    let (_directory, store) = temp_store();
    let account = store
        .mail_add_account(
            "naver",
            "me@naver.com",
            &[folder("INBOX", Some(Role::Inbox))],
        )
        .unwrap();
    let inbox = account.folders[0].id;
    for (uid, day) in [(1, 11), (2, 12), (3, 13), (4, 14)] {
        store
            .connection
            .execute(
                "INSERT INTO mail_messages(folder_id,uid,subject,received_at)
                 VALUES(?1,?2,?3,?4)",
                rusqlite::params![
                    inbox,
                    uid,
                    format!("메일 {uid}"),
                    format!("2026-12-{day}T00:00:00Z")
                ],
            )
            .unwrap();
    }
    let subjects = |items: Vec<super::mail::MailMessageItem>| -> Vec<String> {
        items.into_iter().map(|item| item.subject).collect()
    };
    let first = store.mail_messages(inbox, None, 2).unwrap();
    let cursor = first[1].cursor();
    assert_eq!(subjects(first), ["메일 4", "메일 3"]);
    // The page's last row leaves (expunged by a sync) before 더 보기.
    store
        .connection
        .execute("DELETE FROM mail_messages WHERE id=?1", [cursor.id])
        .unwrap();
    assert_eq!(
        subjects(store.mail_messages(inbox, Some(&cursor), 2).unwrap()),
        ["메일 2", "메일 1"]
    );
}

#[test]
fn list_snippets_leave_out_web_addresses_but_the_message_keeps_them() {
    let (_directory, store) = temp_store();
    let account = store
        .mail_add_account(
            "naver",
            "me@naver.com",
            &[folder("INBOX", Some(Role::Inbox))],
        )
        .unwrap();
    let inbox = account.folders[0].id;
    let body = "[https://cdn.example.com/banner/2026/12/very-long-image-name.png]\n\n\
                이번 주 공지입니다.  자세한 내용은 https://example.com/a?b=c 에서\n\
                확인하세요(HTTPS://Example.com/x). 링크:<http://example.com/y>";
    store
        .connection
        .execute(
            "INSERT INTO mail_messages(folder_id,uid,subject,received_at,body_text)
             VALUES(?1,1,'안내','2026-12-14T00:00:00Z',?2)",
            rusqlite::params![inbox, body],
        )
        .unwrap();
    let item = store.mail_messages(inbox, None, 1).unwrap().remove(0);
    assert_eq!(
        item.snippet,
        "이번 주 공지입니다. 자세한 내용은 에서 확인하세요 링크:"
    );
    let message = store.mail_message(item.id).unwrap().unwrap();
    assert_eq!(message.body_text, body);
    assert!(message.item.snippet.starts_with("이번 주"));
}

#[test]
fn a_snippet_skips_long_leading_web_addresses() {
    let (_directory, store) = temp_store();
    let account = store
        .mail_add_account(
            "naver",
            "me@naver.com",
            &[folder("INBOX", Some(Role::Inbox))],
        )
        .unwrap();
    let inbox = account.folders[0].id;
    let body = format!(
        "[https://t.example.com/{}]\n<https://u.example.com/{}>\n본문이 여기 있습니다. {}",
        "a".repeat(500),
        "b".repeat(500),
        "가".repeat(300)
    );
    store
        .connection
        .execute(
            "INSERT INTO mail_messages(folder_id,uid,subject,received_at,body_text)
             VALUES(?1,1,'안내','2026-12-14T00:00:00Z',?2)",
            rusqlite::params![inbox, body],
        )
        .unwrap();
    let item = store.mail_messages(inbox, None, 1).unwrap().remove(0);
    assert!(item.snippet.starts_with("본문이 여기 있습니다. 가"));
    assert_eq!(item.snippet.chars().count(), 160);
}

#[test]
fn an_opened_message_is_local_read_state_that_sync_keeps_and_reopen_remembers() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("rhythm.sqlite3");
    let store = Store::open(&path).unwrap();
    let account = store
        .mail_add_account(
            "naver",
            "me@naver.com",
            &[folder("INBOX", Some(Role::Inbox))],
        )
        .unwrap();
    let inbox = account.folders[0].id;
    store
        .mail_insert_messages(inbox, &[new_message(1, false)])
        .unwrap();
    let id = message_id(&store, inbox, 1);
    let shown = |store: &Store| store.mail_messages(inbox, None, 10).unwrap().remove(0);
    assert!(!shown(&store).seen && !shown(&store).opened);
    store.mail_mark_opened(id).unwrap();
    let item = shown(&store);
    assert!(item.opened && !item.seen);
    assert!(store.mail_message(id).unwrap().unwrap().item.opened);
    // The folder row keeps the server's unread number.
    assert_eq!(store.mail_folders(account.id).unwrap()[0].unread, 1);
    // A later sync window updates the server's flags and leaves opened alone.
    let meta = crate::mail::session::Meta {
        uid: 1,
        flags: Vec::new(),
        internal_date: Some(1_765_670_401),
        size: 100,
    };
    store
        .mail_apply_window(inbox, std::slice::from_ref(&meta))
        .unwrap();
    assert!(shown(&store).opened && !shown(&store).seen);
    // Reinserting the same UID changes nothing either.
    store
        .mail_insert_messages(inbox, &[new_message(1, false)])
        .unwrap();
    assert!(shown(&store).opened);
    // Search and the CLI's recent list carry the same local state.
    assert!(store.mail_search("메일", 10).unwrap()[0].opened);
    assert!(store.mail_recent(10).unwrap()[0].item.opened);
    assert_eq!(
        store.mail_mark_opened(9_999),
        Err("메일을 찾을 수 없습니다.".into())
    );
    assert!(store
        .connection
        .execute("UPDATE mail_messages SET opened=2", [])
        .is_err());
    drop(store);
    let store = Store::open(&path).unwrap();
    assert!(shown(&store).opened);
    assert_eq!(store.mail_folders(account.id).unwrap()[0].unread, 1);
}

// New-mail notifications (#723): migration 048, the switch, the queue, the
// reservation and the click tokens.

/// A store whose new-mail notifications may go out: `email`, `proactive`,
/// global notifications (no quiet hours) and 새 메일 알림 on, with one
/// account's INBOX and Sent. Returns the folder ids.
fn notifying() -> (tempfile::TempDir, Store, i64, i64) {
    let (directory, store) = temp_store();
    store.set_enabled(crate::extensions::EMAIL, true).unwrap();
    store
        .set_enabled(crate::extensions::PROACTIVE, true)
        .unwrap();
    let mut settings = store.proactive_settings().unwrap();
    settings.notifications_enabled = true;
    settings.quiet_hours.enabled = false;
    store.proactive_save_settings(&settings).unwrap();
    store.mail_set_notify(true).unwrap();
    let account = store
        .mail_add_account(
            "naver",
            "me@naver.com",
            &[
                folder("INBOX", Some(Role::Inbox)),
                folder("Sent Messages", Some(Role::Sent)),
            ],
        )
        .unwrap();
    let (inbox, sent) = (account.folders[0].id, account.folders[1].id);
    (directory, store, inbox, sent)
}

fn new_message(uid: u32, seen: bool) -> super::mail::NewMessage {
    super::mail::NewMessage {
        meta: crate::mail::session::Meta {
            uid,
            flags: if seen {
                vec!["\\Seen".into()]
            } else {
                Vec::new()
            },
            internal_date: Some(1_765_670_400 + i64::from(uid)),
            size: 100,
        },
        parsed: crate::mail::parse::Parsed {
            subject: format!("메일 {uid}"),
            ..Default::default()
        },
        too_large: false,
    }
}

/// Stores `uids` (unread) in `folder` the way the automatic sync does,
/// after `last_uid`.
fn arrive(store: &Store, folder: i64, last_uid: u32, uids: &[u32]) {
    let messages: Vec<_> = uids.iter().map(|uid| new_message(*uid, false)).collect();
    store
        .mail_insert_new_messages(folder, &messages, Some(last_uid))
        .unwrap();
}

fn message_id(store: &Store, folder: i64, uid: u32) -> i64 {
    store
        .connection
        .query_row(
            "SELECT id FROM mail_messages WHERE folder_id=?1 AND uid=?2",
            rusqlite::params![folder, uid],
            |row| row.get(0),
        )
        .unwrap()
}

fn mail_token(seed: u8) -> String {
    format!("{seed:02x}").repeat(32)
}

/// A schema-47 profile with mail settings and an account.
fn at_schema_47(path: &std::path::Path, extra: &str) {
    let store = Store::open(path).unwrap();
    store.mail_set_auto_sync(true).unwrap();
    store
        .mail_add_account(
            "naver",
            "me@naver.com",
            &[folder("INBOX", Some(Role::Inbox))],
        )
        .unwrap();
    store
        .connection
        .execute_batch(&format!(
            "{UNDO_SKIPPED_TITLE}{UNDO_MAIL_CC}{UNDO_DDAY}{UNDO_TA_COURSES}{UNDO_MAIL_OPENED}{UNDO_MAIL_NOTIFY}{extra}PRAGMA user_version=47;"
        ))
        .unwrap();
}

#[test]
fn a_schema_47_profile_keeps_its_mail_settings_and_gains_notifications_off() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("rhythm.sqlite3");
    at_schema_47(&path, "");
    let store = Store::open(&path).unwrap();
    assert_eq!(store.info().unwrap().schema_version, SCHEMA_VERSION);
    assert!(store.mail_auto_sync().unwrap());
    assert!(!store.mail_notify().unwrap());
    assert_eq!(store.mail_accounts().unwrap().len(), 1);
    for table in [
        "mail_notification_queue",
        "mail_notification_attempts",
        "mail_notification_tokens",
    ] {
        assert_eq!(count(&store, &format!("SELECT COUNT(*) FROM {table}")), 0);
    }
}

#[test]
fn a_failed_048_leaves_the_schema_47_profile_unchanged() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("rhythm.sqlite3");
    // A table left behind makes 048's last table fail.
    at_schema_47(
        &path,
        "CREATE TABLE mail_notification_tokens(sentinel TEXT); INSERT INTO mail_notification_tokens VALUES('keep'); ",
    );
    assert!(Store::open(&path).is_err());
    let connection = Connection::open(&path).unwrap();
    let version: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 47);
    let sentinel: String = connection
        .query_row("SELECT sentinel FROM mail_notification_tokens", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(sentinel, "keep");
    let columns: Vec<String> = connection
        .prepare("SELECT name FROM pragma_table_info('mail_preferences')")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(columns, ["id", "auto_sync"]);
    let synced_column: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('mail_folders') WHERE name='window_synced')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!synced_column, "window_synced survived the rollback");
    for table in ["mail_notification_queue", "mail_notification_attempts"] {
        let exists: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name=?1)",
                [table],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!exists, "{table} survived the rollback");
    }
}

/// A schema-48 profile with settings, an account and two messages (one seen,
/// one unread), with `opened` dropped again so 049 must add it.
fn at_schema_48(path: &std::path::Path, extra: &str) {
    let store = Store::open(path).unwrap();
    store.mail_set_auto_sync(true).unwrap();
    let account = store
        .mail_add_account(
            "naver",
            "me@naver.com",
            &[folder("INBOX", Some(Role::Inbox))],
        )
        .unwrap();
    let inbox = account.folders[0].id;
    add_message(&store, inbox, 1, "읽은 메일");
    add_message(&store, inbox, 2, "읽지 않은 메일");
    store
        .connection
        .execute("UPDATE mail_messages SET seen=1,opened=1 WHERE uid=1", [])
        .unwrap();
    store
        .connection
        .execute_batch(&format!(
            "{UNDO_SKIPPED_TITLE}{UNDO_MAIL_CC}{UNDO_DDAY}{UNDO_TA_COURSES}{UNDO_MAIL_OPENED}{extra}PRAGMA user_version=48;"
        ))
        .unwrap();
}

#[test]
fn a_schema_48_profile_keeps_its_mail_and_gains_opened_off() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("rhythm.sqlite3");
    at_schema_48(&path, "");
    let store = Store::open(&path).unwrap();
    assert_eq!(store.info().unwrap().schema_version, SCHEMA_VERSION);
    assert!(store.mail_auto_sync().unwrap());
    let account = store.mail_accounts().unwrap().remove(0);
    let inbox = account.folders[0].id;
    let items = store.mail_messages(inbox, None, 10).unwrap();
    assert_eq!(items.len(), 2);
    assert!(items.iter().all(|item| !item.opened));
    let seen = |subject: &str| {
        items
            .iter()
            .find(|item| item.subject == subject)
            .unwrap()
            .seen
    };
    assert!(seen("읽은 메일"));
    assert!(!seen("읽지 않은 메일"));
}

#[test]
fn a_failed_049_leaves_the_schema_48_profile_unchanged() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("rhythm.sqlite3");
    // A column of the same name makes 049's ALTER fail.
    at_schema_48(
        &path,
        "ALTER TABLE mail_messages ADD COLUMN opened INTEGER NOT NULL DEFAULT 0; \
         UPDATE mail_messages SET opened=1 WHERE uid=1; \
         CREATE TABLE mail_keep(value TEXT); INSERT INTO mail_keep VALUES('keep'); ",
    );
    assert!(Store::open(&path).is_err());
    let connection = Connection::open(&path).unwrap();
    let version: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 48);
    let sentinel: String = connection
        .query_row("SELECT value FROM mail_keep", [], |row| row.get(0))
        .unwrap();
    assert_eq!(sentinel, "keep");
    let opened: i64 = connection
        .query_row("SELECT opened FROM mail_messages WHERE uid=1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(opened, 1, "the existing column kept its value");
    let messages: i64 = connection
        .query_row("SELECT COUNT(*) FROM mail_messages", [], |row| row.get(0))
        .unwrap();
    assert_eq!(messages, 2);
}

/// A schema-52 profile with an account and one message whose `cc_addresses`
/// is dropped again so 053 must add it.
fn at_schema_52(path: &std::path::Path, extra: &str) {
    let store = Store::open(path).unwrap();
    store.mail_set_auto_sync(true).unwrap();
    let account = store
        .mail_add_account(
            "naver",
            "me@naver.com",
            &[folder("INBOX", Some(Role::Inbox))],
        )
        .unwrap();
    let inbox = account.folders[0].id;
    add_message(&store, inbox, 1, "받는 사람이 있는 메일");
    store
        .connection
        .execute(
            "UPDATE mail_messages SET to_addresses='me@naver.com',seen=1,opened=1 WHERE uid=1",
            [],
        )
        .unwrap();
    store
        .connection
        .execute_batch(&format!(
            "{UNDO_MAIL_CC}{UNDO_DDAY}{UNDO_TA_COURSES}{extra}PRAGMA user_version=52;"
        ))
        .unwrap();
}

#[test]
fn a_schema_52_profile_keeps_its_mail_and_gains_an_empty_cc() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("rhythm.sqlite3");
    at_schema_52(&path, "");
    let store = Store::open(&path).unwrap();
    assert_eq!(store.info().unwrap().schema_version, SCHEMA_VERSION);
    assert!(store.mail_auto_sync().unwrap());
    let account = store.mail_accounts().unwrap().remove(0);
    let inbox = account.folders[0].id;
    let item = store.mail_messages(inbox, None, 10).unwrap().remove(0);
    assert_eq!(item.subject, "받는 사람이 있는 메일");
    assert!(item.seen && item.opened);
    let message = store.mail_message(item.id).unwrap().unwrap();
    assert_eq!(message.to, "me@naver.com");
    assert_eq!(message.cc, "");
}

#[test]
fn a_failed_053_leaves_the_schema_52_profile_unchanged() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("rhythm.sqlite3");
    // A column of the same name makes 053's ALTER fail.
    at_schema_52(
        &path,
        "ALTER TABLE mail_messages ADD COLUMN cc_addresses TEXT NOT NULL DEFAULT 'kept'; \
         CREATE TABLE mail_keep(value TEXT); INSERT INTO mail_keep VALUES('keep'); ",
    );
    assert!(Store::open(&path).is_err());
    let connection = Connection::open(&path).unwrap();
    let version: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 52);
    let sentinel: String = connection
        .query_row("SELECT value FROM mail_keep", [], |row| row.get(0))
        .unwrap();
    assert_eq!(sentinel, "keep");
    let (cc, opened, seen): (String, i64, i64) = connection
        .query_row(
            "SELECT cc_addresses,opened,seen FROM mail_messages WHERE uid=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(cc, "kept", "the existing column kept its value");
    assert_eq!((opened, seen), (1, 1));
    let messages: i64 = connection
        .query_row("SELECT COUNT(*) FROM mail_messages", [], |row| row.get(0))
        .unwrap();
    assert_eq!(messages, 1);
}

#[test]
fn cc_is_stored_and_refreshed_with_the_other_headers() {
    let (_directory, store) = temp_store();
    let account = store
        .mail_add_account(
            "naver",
            "me@naver.com",
            &[folder("INBOX", Some(Role::Inbox))],
        )
        .unwrap();
    let inbox = account.folders[0].id;
    let mut message = new_message(1, false);
    message.parsed.to = "me@naver.com".into();
    message.parsed.cc = "Copy <copy@naver.com>, team@naver.com".into();
    store.mail_insert_messages(inbox, &[message]).unwrap();
    let id = message_id(&store, inbox, 1);
    let full = store.mail_message(id).unwrap().unwrap();
    assert_eq!(full.to, "me@naver.com");
    assert_eq!(full.cc, "Copy <copy@naver.com>, team@naver.com");

    // The header refresh of a message stored from metadata alone carries Cc.
    let parsed = crate::mail::parse::Parsed {
        subject: "제목 갱신".into(),
        from: "학생회 <c@sogang.ac.kr>".into(),
        to: "me@naver.com".into(),
        cc: "참조 <cc@sogang.ac.kr>".into(),
        sent_at: Some("2026-12-14T00:00:00Z".into()),
        ..Default::default()
    };
    store.mail_set_headers(inbox, 1, &parsed).unwrap();
    let full = store.mail_message(id).unwrap().unwrap();
    assert_eq!(full.item.subject, "제목 갱신");
    assert_eq!(full.cc, "참조 <cc@sogang.ac.kr>");
}

#[test]
fn the_new_mail_switch_persists_and_off_drops_the_queue_and_tokens() {
    let (directory, store, inbox, _) = notifying();
    assert!(store.mail_notify().unwrap());
    arrive(&store, inbox, 1, &[2, 3]);
    assert_eq!(
        store.mail_notification_reserve(&mail_token(1)).unwrap(),
        Some(2)
    );
    arrive(&store, inbox, 3, &[4]);
    let path = directory.path().join("rhythm.sqlite3");
    drop(store);
    let store = Store::open(&path).unwrap();
    assert!(store.mail_notify().unwrap());
    // Reopening dropped the held mail and kept the click token.
    assert!(store.mail_notification_queue().unwrap().is_empty());
    assert_eq!(store.mail_notification_token_count().unwrap(), 1);
    arrive(&store, inbox, 4, &[5]);
    store.mail_set_notify(false).unwrap();
    assert!(store.mail_notification_queue().unwrap().is_empty());
    assert_eq!(store.mail_notification_token_count().unwrap(), 0);
    drop(store);
    assert!(!Store::open(&path).unwrap().mail_notify().unwrap());
}

#[test]
fn only_new_unread_inbox_mail_after_last_uid_is_queued() {
    let (_directory, store, inbox, sent) = notifying();
    // Without a floor (an explicit sync, or a folder the sync does not
    // announce for yet) nothing is queued.
    store
        .mail_insert_messages(inbox, &[new_message(1, false), new_message(2, false)])
        .unwrap();
    assert!(store.mail_notification_queue().unwrap().is_empty());
    // Only UIDs above last_uid, only unread, only INBOX.
    store
        .mail_insert_new_messages(
            inbox,
            &[
                new_message(3, false),
                new_message(4, true),
                new_message(5, false),
            ],
            Some(3),
        )
        .unwrap();
    arrive(&store, sent, 1, &[7]);
    assert_eq!(
        store.mail_notification_queue().unwrap(),
        [message_id(&store, inbox, 5)]
    );
    // An explicit sync (no floor) queues nothing.
    store
        .mail_insert_messages(inbox, &[new_message(6, false)])
        .unwrap();
    assert_eq!(store.mail_notification_queue().unwrap().len(), 1);
    // Nor while the switch, global notifications, email or proactive is off.
    store.mail_set_notify(false).unwrap();
    arrive(&store, inbox, 6, &[8]);
    store.mail_set_notify(true).unwrap();
    let mut settings = store.proactive_settings().unwrap();
    settings.notifications_enabled = false;
    store.proactive_save_settings(&settings).unwrap();
    arrive(&store, inbox, 8, &[9]);
    settings.notifications_enabled = true;
    store.proactive_save_settings(&settings).unwrap();
    store
        .set_enabled(crate::extensions::PROACTIVE, false)
        .unwrap();
    arrive(&store, inbox, 9, &[10]);
    store
        .set_enabled(crate::extensions::PROACTIVE, true)
        .unwrap();
    assert!(store.mail_notification_queue().unwrap().is_empty());
    arrive(&store, inbox, 10, &[11]);
    assert_eq!(
        store.mail_notification_queue().unwrap(),
        [message_id(&store, inbox, 11)]
    );
}

#[test]
fn a_reservation_counts_only_queued_mail_still_stored_and_unread() {
    let (_directory, store, inbox, _) = notifying();
    arrive(&store, inbox, 1, &[2, 3, 4, 5]);
    // 3 was read elsewhere, 4 left the window.
    store
        .connection
        .execute(
            "UPDATE mail_messages SET seen=1 WHERE folder_id=?1 AND uid=3",
            [inbox],
        )
        .unwrap();
    store
        .connection
        .execute(
            "DELETE FROM mail_messages WHERE folder_id=?1 AND uid=4",
            [inbox],
        )
        .unwrap();
    assert_eq!(store.mail_notification_queue().unwrap().len(), 3);
    assert_eq!(
        store.mail_notification_reserve("bad").map_err(|_| ()),
        Err(())
    );
    assert_eq!(
        store.mail_notification_reserve(&mail_token(1)).unwrap(),
        Some(2)
    );
    // Exactly one attempt and token; the queue is empty.
    assert!(store.mail_notification_queue().unwrap().is_empty());
    assert_eq!(store.mail_notification_token_count().unwrap(), 1);
    assert_eq!(
        count(&store, "SELECT COUNT(*) FROM mail_notification_attempts"),
        1
    );
    assert_eq!(store.proactive_recent_delivery_attempts(600).unwrap(), 1);
    // Nothing more to say.
    assert_eq!(
        store.mail_notification_reserve(&mail_token(2)).unwrap(),
        None
    );
    // Queued mail that was all read since drops the queue without an attempt.
    arrive(&store, inbox, 5, &[6]);
    store
        .connection
        .execute("UPDATE mail_messages SET seen=1 WHERE uid=6", [])
        .unwrap();
    assert!(store.mail_notification_pending().unwrap());
    assert_eq!(
        store.mail_notification_reserve(&mail_token(3)).unwrap(),
        None
    );
    assert!(store.mail_notification_queue().unwrap().is_empty());
    assert!(!store.mail_notification_pending().unwrap());
    assert_eq!(
        count(&store, "SELECT COUNT(*) FROM mail_notification_attempts"),
        1
    );
    assert_eq!(store.mail_notification_token_count().unwrap(), 1);
}

#[test]
fn quiet_hours_the_shared_limit_and_a_full_token_set_hold_the_queue() {
    let (_directory, store, inbox, _) = notifying();
    arrive(&store, inbox, 1, &[2, 3]);
    let mut settings = store.proactive_settings().unwrap();
    let minutes = store.proactive_local_minutes().unwrap();
    let (start, end) = (
        (minutes + 24 * 60 - 1) % (24 * 60),
        (minutes + 2) % (24 * 60),
    );
    settings.quiet_hours.enabled = true;
    settings.quiet_hours.start = format!("{:02}:{:02}", start / 60, start % 60);
    settings.quiet_hours.end = format!("{:02}:{:02}", end / 60, end % 60);
    store.proactive_save_settings(&settings).unwrap();
    assert_eq!(
        store.mail_notification_reserve(&mail_token(1)).unwrap(),
        None
    );
    settings.quiet_hours.enabled = false;
    store.proactive_save_settings(&settings).unwrap();

    // Seat, reminder and mail attempts fill the shared window.
    for table in [
        "studium_alert_attempts",
        "calendar_reminder_attempts",
        "mail_notification_attempts",
    ] {
        store
            .connection
            .execute(
                &format!(
                    "INSERT INTO {table}(attempted_at) VALUES(strftime('%Y-%m-%dT%H:%M:%fZ','now'))"
                ),
                [],
            )
            .unwrap();
    }
    assert_eq!(store.proactive_recent_delivery_attempts(600).unwrap(), 3);
    assert_eq!(
        store.mail_notification_reserve(&mail_token(1)).unwrap(),
        None
    );
    assert_eq!(
        store.mail_notification_queue().unwrap().len(),
        2,
        "held, not dropped"
    );
    assert_eq!(store.mail_notification_token_count().unwrap(), 0);
    store
        .connection
        .execute_batch(
            "DELETE FROM studium_alert_attempts; DELETE FROM calendar_reminder_attempts;
             DELETE FROM mail_notification_attempts;",
        )
        .unwrap();

    // A full token set holds it back too.
    for seed in 0..128u32 {
        store
            .connection
            .execute(
                "INSERT INTO mail_notification_tokens(token_hash,expires_at,created_at)
                 VALUES(?1,'9999-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')",
                [format!("{seed:064x}")],
            )
            .unwrap();
    }
    assert_eq!(
        store.mail_notification_reserve(&mail_token(1)).unwrap(),
        None
    );
    assert_eq!(store.mail_notification_queue().unwrap().len(), 2);
    store
        .connection
        .execute("DELETE FROM mail_notification_tokens", [])
        .unwrap();
    assert_eq!(
        store.mail_notification_reserve(&mail_token(1)).unwrap(),
        Some(2)
    );
}

#[test]
fn a_mail_attempt_counts_toward_the_limit_of_every_kind() {
    let (_directory, store, inbox, _) = notifying();
    arrive(&store, inbox, 1, &[2]);
    assert_eq!(
        store.mail_notification_reserve(&mail_token(1)).unwrap(),
        Some(1)
    );
    for table in ["studium_alert_attempts", "calendar_reminder_attempts"] {
        store
            .connection
            .execute(
                &format!(
                    "INSERT INTO {table}(attempted_at) VALUES(strftime('%Y-%m-%dT%H:%M:%fZ','now'))"
                ),
                [],
            )
            .unwrap();
    }
    // Three attempts in the window: the next mail waits.
    arrive(&store, inbox, 2, &[3]);
    assert_eq!(
        store.mail_notification_reserve(&mail_token(2)).unwrap(),
        None
    );
    assert_eq!(store.mail_notification_queue().unwrap().len(), 1);
}

#[test]
fn a_click_token_is_one_use_expires_and_needs_email() {
    let (_directory, store, inbox, _) = notifying();
    arrive(&store, inbox, 1, &[2]);
    store
        .mail_notification_reserve(&mail_token(1))
        .unwrap()
        .unwrap();
    let expires: String = store
        .connection
        .query_row(
            "SELECT expires_at FROM mail_notification_tokens WHERE token_hash=?1",
            [super::token_digest(&mail_token(1))],
            |row| row.get(0),
        )
        .unwrap();
    let created: String = store
        .connection
        .query_row(
            "SELECT created_at FROM mail_notification_tokens",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let lifetime =
        expires.parse::<jiff::Timestamp>().unwrap() - created.parse::<jiff::Timestamp>().unwrap();
    assert_eq!(lifetime.as_secs(), 24 * 60 * 60);
    assert!(!store.mail_notification_consume("bad").unwrap());
    assert!(!store.mail_notification_consume(&mail_token(9)).unwrap());
    assert!(store.mail_notification_consume(&mail_token(1)).unwrap());
    assert!(
        !store.mail_notification_consume(&mail_token(1)).unwrap(),
        "one use"
    );

    // Expired: the delivery clock moved past it.
    arrive(&store, inbox, 2, &[3]);
    store
        .mail_notification_reserve(&mail_token(2))
        .unwrap()
        .unwrap();
    store
        .connection
        .execute(
            "UPDATE proactive_delivery_clock SET max_observed_at='9999-01-01T00:00:00.000Z' WHERE id=1",
            [],
        )
        .unwrap();
    assert!(!store.mail_notification_consume(&mail_token(2)).unwrap());
    store
        .connection
        .execute_batch(
            "UPDATE proactive_delivery_clock SET max_observed_at=strftime('%Y-%m-%dT%H:%M:%fZ','now');
             DELETE FROM mail_notification_attempts;",
        )
        .unwrap();

    // Refused while email is off, even when the token is still stored.
    arrive(&store, inbox, 3, &[4]);
    store
        .mail_notification_reserve(&mail_token(3))
        .unwrap()
        .unwrap();
    store
        .connection
        .execute(
            "UPDATE extension_preferences SET enabled=0 WHERE extension_id='email'",
            [],
        )
        .unwrap();
    assert!(!store.mail_notification_consume(&mail_token(3)).unwrap());
}

#[test]
fn turning_off_email_proactive_or_notifications_drops_queue_and_tokens() {
    let (_directory, store, inbox, _) = notifying();
    let reserve_and_queue = |store: &Store, seed: u8, last: u32| {
        store
            .connection
            .execute("DELETE FROM mail_notification_attempts", [])
            .unwrap();
        arrive(store, inbox, last, &[last + 1]);
        store
            .mail_notification_reserve(&mail_token(seed))
            .unwrap()
            .unwrap();
        arrive(store, inbox, last + 1, &[last + 2]);
        assert_eq!(store.mail_notification_queue().unwrap().len(), 1);
        assert_eq!(store.mail_notification_token_count().unwrap(), 1);
    };
    let dropped = |store: &Store| {
        assert!(store.mail_notification_queue().unwrap().is_empty());
        assert_eq!(store.mail_notification_token_count().unwrap(), 0);
    };
    reserve_and_queue(&store, 1, 1);
    store.set_enabled(crate::extensions::EMAIL, false).unwrap();
    dropped(&store);
    store.set_enabled(crate::extensions::EMAIL, true).unwrap();

    reserve_and_queue(&store, 2, 10);
    store
        .set_enabled(crate::extensions::PROACTIVE, false)
        .unwrap();
    dropped(&store);
    store
        .set_enabled(crate::extensions::PROACTIVE, true)
        .unwrap();

    reserve_and_queue(&store, 3, 20);
    let mut settings = store.proactive_settings().unwrap();
    settings.notifications_enabled = false;
    store.proactive_save_settings(&settings).unwrap();
    dropped(&store);
}

#[test]
fn a_floor_of_zero_queues_every_new_unread_message() {
    // A folder whose earlier windows were empty: its first new mail counts.
    let (_directory, store, inbox, _) = notifying();
    arrive(&store, inbox, 0, &[1, 2]);
    assert_eq!(
        store.mail_notification_queue().unwrap(),
        [message_id(&store, inbox, 1), message_id(&store, inbox, 2)]
    );
}

#[test]
fn opening_queued_mail_in_rhythm_keeps_it_out_of_new_mail_notifications() {
    let (_directory, store, inbox, _) = notifying();
    arrive(&store, inbox, 1, &[2, 3]);
    store
        .mail_mark_opened(message_id(&store, inbox, 2))
        .unwrap();
    assert_eq!(
        store.mail_notification_reserve(&mail_token(1)).unwrap(),
        Some(1)
    );
    // Mail opened before the next delivery is no longer new: reserving drops
    // it without a second attempt.
    arrive(&store, inbox, 3, &[4]);
    store
        .mail_mark_opened(message_id(&store, inbox, 4))
        .unwrap();
    assert_eq!(
        store.mail_notification_reserve(&mail_token(2)).unwrap(),
        None
    );
    assert!(store.mail_notification_queue().unwrap().is_empty());
    assert_eq!(
        count(&store, "SELECT COUNT(*) FROM mail_notification_attempts"),
        1
    );
}

#[test]
fn the_window_marker_starts_off_and_a_reset_clears_it() {
    let (_directory, store, inbox, _) = notifying();
    assert_eq!(store.mail_folder_sync_state(inbox).unwrap(), (0, false));
    store
        .mail_insert_messages(inbox, &[new_message(4, false)])
        .unwrap();
    store.mail_mark_window_synced(inbox).unwrap();
    assert_eq!(store.mail_folder_sync_state(inbox).unwrap(), (4, true));
    store.mail_reset_folder(inbox, 9).unwrap();
    assert_eq!(store.mail_folder_sync_state(inbox).unwrap(), (0, false));
}
