//! Migration 047 and the mail account tables.
use super::{temp_store, Store, SCHEMA_VERSION, UNDO_MAIL};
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
        .execute_batch(&format!("{UNDO_MAIL}{extra}PRAGMA user_version=46;"))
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
