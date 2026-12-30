//! 휴지통: moving, restoring and purging notices, tombstones, the old-notice
//! move and a todo's link to a trashed notice.
use super::archive_tests::*;
use super::*;
use crate::archive::model::*;

#[test]
fn trash_hides_and_restores_then_purge_leaves_a_tombstone_across_reopen() {
    let (directory, store) = database();
    let (kept, _) = store
        .upsert_article(
            "one",
            &article("1", "장학금 안내", "장학 본문", "2026-11-01"),
            false,
        )
        .unwrap();
    let (trashed, _) = store
        .upsert_article(
            "one",
            &article("2", "휴학 신청", "휴학 본문", "2026-11-02"),
            false,
        )
        .unwrap();
    store.set_document_state(trashed, None, Some(true)).unwrap();
    let listed = |store: &Store, trashed: bool| {
        store
            .archive_query(&ArchiveQuery {
                trashed,
                ..Default::default()
            })
            .unwrap()
            .items
            .into_iter()
            .map(|item| item.id)
            .collect::<Vec<_>>()
    };

    store.trash_documents(&[trashed, trashed]).unwrap();
    assert_eq!(listed(&store, false), [kept]);
    assert_eq!(listed(&store, true), [trashed]);
    let search = store
        .archive_query(&ArchiveQuery {
            query: "휴학".into(),
            ..Default::default()
        })
        .unwrap();
    assert!(search.items.is_empty());
    let summary = store.archive_summary().unwrap();
    assert_eq!(
        (summary.documents, summary.saved, summary.trashed),
        (1, 0, 1)
    );
    assert!(store
        .sources()
        .unwrap()
        .iter()
        .any(|s| s.definition.id == "one" && s.unread == 1));
    // The reader still opens it from 휴지통.
    let detail = store.document(trashed, None).unwrap();
    assert!(detail.item.trashed && detail.item.saved);
    assert!(store.trash_documents(&[999]).is_err());
    assert!(store.trash_documents(&[]).is_err());

    // Restoring brings back the notice with its saved state.
    store.restore_documents(&[trashed]).unwrap();
    assert_eq!(listed(&store, false), [trashed, kept]);
    assert_eq!(store.archive_summary().unwrap().saved, 1);

    // Only a notice in 휴지통 can be deleted permanently.
    assert!(store.purge_trashed(Some(&[kept])).is_err());
    store.trash_documents(&[trashed]).unwrap();
    store.purge_trashed(None).unwrap();
    assert!(store.document(trashed, None).is_err());
    assert!(store.notice_deleted("one", "2").unwrap());
    assert!(!store.notice_deleted("two", "2").unwrap());
    assert_eq!(store.archive_summary().unwrap().trashed, 0);
    assert_archive_integrity(&store);
    drop(store);

    let store = Store::open(&directory.path().join("db")).unwrap();
    assert!(store
        .upsert_article(
            "one",
            &article("2", "휴학 신청", "휴학 본문", "2026-11-02"),
            false
        )
        .is_err());
    // The same external ID on another board is a different notice.
    assert!(store
        .upsert_article(
            "two",
            &article("2", "휴학 신청", "휴학 본문", "2026-11-02"),
            false
        )
        .is_ok());
    assert_eq!(listed(&store, false).len(), 2);
}
#[test]
fn trash_lists_the_categories_of_trashed_notices_only() {
    let (_directory, store) = database();
    let mut ids = Vec::new();
    for (external, category, source) in [
        ("1", "학사", "one"),
        ("2", "장학", "one"),
        ("3", "행사", "two"),
    ] {
        let mut notice = article(external, "공지", "본문", "2026-10-01");
        notice.category = Some(category.into());
        ids.push(store.upsert_article(source, &notice, false).unwrap().0);
    }
    store.trash_documents(&[ids[1], ids[2]]).unwrap();
    let categories = |trashed: bool, source_id: Option<&str>| {
        store
            .archive_query(&ArchiveQuery {
                trashed,
                source_id: source_id.map(Into::into),
                ..Default::default()
            })
            .unwrap()
            .categories
    };
    assert_eq!(categories(false, None), ["학사"]);
    assert_eq!(categories(true, None), ["장학", "행사"]);
    // A board scope still applies inside 휴지통.
    assert_eq!(categories(true, Some("one")), ["장학"]);
    // Restoring moves a category back to the other side.
    store.restore_documents(&[ids[1]]).unwrap();
    assert_eq!(categories(false, None), ["장학", "학사"]);
    assert_eq!(categories(true, None), ["행사"]);
}
#[test]
fn auto_trash_moves_only_old_unsaved_notices_and_keeps_them_restorable() {
    let (_directory, store) = database();
    // Days away from the month cutoff, so month lengths cannot change the answer.
    let today = crate::time::KST.to_datetime(jiff::Timestamp::now()).date();
    let days_ago = |days: i64| (today - jiff::Span::new().days(days)).to_string();
    let notice = |id: &str, date: String| {
        store
            .upsert_article("one", &article(id, "공지", "본문", &date), false)
            .unwrap()
            .0
    };
    let recent = notice("1", days_ago(80));
    let old = notice("2", days_ago(100));
    let saved = notice("3", days_ago(400));
    let ancient = notice("4", "2001-03-02".into());
    store.set_document_state(saved, None, Some(true)).unwrap();
    let trashed = |store: &Store| {
        let mut ids = store
            .archive_query(&ArchiveQuery {
                trashed: true,
                ..Default::default()
            })
            .unwrap()
            .items
            .into_iter()
            .map(|item| item.id)
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids
    };

    // 안 함 is the default and moves nothing.
    assert_eq!(store.auto_trash_old().unwrap(), 0);
    let mut settings = store.settings().unwrap();
    settings.auto_trash_months = 3;
    store.save(&settings).unwrap();
    assert_eq!(store.auto_trash_old().unwrap(), 2);
    assert_eq!(trashed(&store), [old, ancient]);
    // Running again finds nothing new.
    assert_eq!(store.auto_trash_old().unwrap(), 0);

    // A trashed notice keeps its content and comes back on restore.
    store.restore_documents(&[old]).unwrap();
    assert_eq!(store.document(old, None).unwrap().item.title, "공지");
    settings.auto_trash_months = 12;
    store.save(&settings).unwrap();
    assert_eq!(store.auto_trash_old().unwrap(), 0);
    assert_eq!(trashed(&store), [ancient]);
    // Unsaving makes an old notice eligible.
    store.set_document_state(saved, None, Some(false)).unwrap();
    assert_eq!(store.auto_trash_old().unwrap(), 1);
    assert_eq!(trashed(&store), [saved, ancient]);
    assert!(!trashed(&store).contains(&recent));
    assert_archive_integrity(&store);
}
#[test]
fn purge_returns_only_files_no_other_notice_uses() {
    let (_directory, store) = database();
    let mut ids = Vec::new();
    for external in ["1", "2"] {
        let (id, _) = store
            .upsert_article(
                "one",
                &article(external, "공지", "본문", "2026-11-01"),
                false,
            )
            .unwrap();
        ids.push(id);
    }
    let revision = |id: i64| store.document(id, None).unwrap().revision_id;
    let hash = "a".repeat(64);
    for (id, url, path) in [
        (
            ids[0],
            "https://www.sogang.ac.kr/a.png",
            "resources/shared.png",
        ),
        (
            ids[1],
            "https://www.sogang.ac.kr/b.png",
            "resources/shared.png",
        ),
        (
            ids[0],
            "https://www.sogang.ac.kr/c.png",
            "resources/own.png",
        ),
    ] {
        let resource = store
            .add_resource_for_test(id, revision(id), url, "x.png", "image")
            .unwrap();
        store
            .resource_result(
                resource,
                "downloaded",
                Some("image/png"),
                Some(1),
                Some(path),
                Some(&hash),
                None,
            )
            .unwrap();
    }
    store.trash_documents(&[ids[0]]).unwrap();
    assert_eq!(
        store.purge_trashed(Some(&[ids[0]])).unwrap(),
        ["resources/own.png"]
    );
    assert_eq!(store.document(ids[1], None).unwrap().resources.len(), 1);
}
#[test]
fn purging_all_of_a_huge_trash_stays_below_the_variable_limit() {
    let (_directory, store) = database();
    let (id, _) = store
        .upsert_article("one", &article("1", "공지", "본문", "2026-11-01"), false)
        .unwrap();
    let revision = store.document(id, None).unwrap().revision_id;
    let resource = store
        .add_resource_for_test(
            id,
            revision,
            "https://www.sogang.ac.kr/a.png",
            "x.png",
            "image",
        )
        .unwrap();
    store
        .resource_result(
            resource,
            "downloaded",
            Some("image/png"),
            Some(1),
            Some("resources/only.png"),
            Some(&"a".repeat(64)),
            None,
        )
        .unwrap();
    // Minimal synthetic rows, more than SQLite's default 32,766 variables.
    store
        .connection
        .execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<33000)
             INSERT INTO documents(source_id,external_id,canonical_url,title,published_at,
                                   body_html,body_text,content_hash,historical)
             SELECT 'two','f'||i,'https://www.sogang.ac.kr/'||i,'t','2026-11-01','','','h'||i,1 FROM n;
             INSERT INTO trashed_documents(document_id)
             SELECT id FROM documents WHERE source_id='two';",
        )
        .unwrap();
    store.trash_documents(&[id]).unwrap();
    let orphaned = store.purge_trashed(None).unwrap();
    assert_eq!(orphaned, ["resources/only.png"]);
    let count = |sql: &str| -> i64 { store.connection.query_row(sql, [], |r| r.get(0)).unwrap() };
    assert_eq!(count("SELECT COUNT(*) FROM documents"), 0);
    assert_eq!(count("SELECT COUNT(*) FROM trashed_documents"), 0);
    assert_eq!(count("SELECT COUNT(*) FROM deleted_notices"), 33001);
    assert!(store.notice_deleted("one", "1").unwrap());
    assert!(store.notice_deleted("two", "f33000").unwrap());
}
#[test]
fn notices_in_trash_have_no_resources_to_download() {
    let (_directory, store) = database();
    let mut ids = Vec::new();
    for external in ["1", "2"] {
        let (id, _) = store
            .upsert_article(
                "one",
                &article(external, "공지", "본문", "2026-11-01"),
                false,
            )
            .unwrap();
        let revision = store.document(id, None).unwrap().revision_id;
        store
            .add_resource_for_test(
                id,
                revision,
                &format!("https://www.sogang.ac.kr/{external}.png"),
                "x.png",
                "image",
            )
            .unwrap();
        ids.push(id);
    }
    store.trash_documents(&[ids[0]]).unwrap();
    assert_eq!(store.documents_missing_resources("one").unwrap(), [ids[1]]);
    store.restore_documents(&[ids[0]]).unwrap();
    let mut missing = store.documents_missing_resources("one").unwrap();
    missing.sort_unstable();
    assert_eq!(missing, ids);
}
#[test]
fn a_committed_purge_still_returns_its_files_when_the_recompute_fails() {
    let (_directory, store) = database();
    let (id, _) = store
        .upsert_article("one", &article("1", "공지", "본문", "2026-11-01"), false)
        .unwrap();
    let revision = store.document(id, None).unwrap().revision_id;
    let resource = store
        .add_resource_for_test(
            id,
            revision,
            "https://www.sogang.ac.kr/a.png",
            "x.png",
            "image",
        )
        .unwrap();
    store
        .resource_result(
            resource,
            "downloaded",
            Some("image/png"),
            Some(1),
            Some("resources/only.png"),
            Some(&"a".repeat(64)),
            None,
        )
        .unwrap();
    store.trash_documents(&[id]).unwrap();
    // Make the recompute fail after the purge's own transaction.
    store
        .connection
        .execute_batch(
            "ALTER TABLE personalization_activity RENAME TO personalization_activity_gone;",
        )
        .unwrap();
    assert!(store.recompute_learned().is_err());
    assert_eq!(store.purge_trashed(None).unwrap(), ["resources/only.png"]);
    assert!(store.document(id, None).is_err());
}
#[test]
fn trashed_notices_leave_automatic_classification() {
    let (_directory, store) = database();
    let (kept, _) = store
        .upsert_article(
            "one",
            &article("1", "장학금 안내", "장학 본문", "2026-11-01"),
            false,
        )
        .unwrap();
    let (trashed, _) = store
        .upsert_article(
            "one",
            &article("2", "휴학 신청", "휴학 본문", "2026-11-02"),
            false,
        )
        .unwrap();
    store.trash_documents(&[trashed]).unwrap();
    // Only Cybercampus notices are embedded locally.
    store
        .connection
        .execute_batch(
            "INSERT OR IGNORE INTO sources(id,name,organization,description,url,family,supported,subscribed) VALUES('cybercampus','사이버캠퍼스','서강대학교','','https://eclass.sogang.ac.kr/','cybercampus',1,1);
             UPDATE documents SET source_id='cybercampus';",
        )
        .unwrap();
    let candidates = store
        .ai_embedding_candidates(&"a".repeat(64), &"b".repeat(64), 10)
        .unwrap()
        .into_iter()
        .map(|(id, _)| id)
        .collect::<Vec<_>>();
    assert_eq!(candidates, [kept]);
}

fn linked_todo(document_id: Option<i64>) -> crate::storage::calendar::TodoInput {
    crate::storage::calendar::TodoInput {
        title: "신청 마감".into(),
        day: "2026-11-20".into(),
        time: Some("18:00".into()),
        memo: String::new(),
        document_id,
        reminder_minutes: None,
    }
}

#[test]
fn notice_todo_link_follows_trash_and_is_cleared_by_permanent_deletion() {
    let (_directory, store) = database();
    store
        .set_enabled(crate::extensions::CALENDAR, true)
        .unwrap();
    let id = store
        .upsert_article(
            "one",
            &article("a", "장학금 신청", "본문", "2026-11-01"),
            true,
        )
        .unwrap()
        .0;
    let todo = store.calendar_create_todo(&linked_todo(Some(id))).unwrap();
    assert_eq!(todo.document_id, Some(id));
    let listed = || store.calendar_todos("2026-11-20", "2026-11-20").unwrap();

    // A new revision of the notice leaves the user's todo as it was.
    store
        .upsert_article(
            "one",
            &article("a", "장학금 신청 (수정)", "새 본문", "2026-11-01"),
            true,
        )
        .unwrap();
    assert_eq!(listed(), std::slice::from_ref(&todo));
    // Editing keeps the link even when the input names none.
    let edited = store
        .calendar_update_todo(
            todo.id,
            &crate::storage::calendar::TodoInput {
                title: "서류 제출".into(),
                ..linked_todo(None)
            },
        )
        .unwrap();
    assert_eq!(
        (edited.title.as_str(), edited.document_id),
        ("서류 제출", Some(id))
    );

    store.trash_documents(&[id]).unwrap();
    assert_eq!(
        listed()[0].document_id,
        None,
        "a trashed notice hides the link"
    );
    assert!(
        store.calendar_create_todo(&linked_todo(Some(id))).is_err(),
        "a trashed notice cannot be linked"
    );
    store.restore_documents(&[id]).unwrap();
    assert_eq!(listed()[0].document_id, Some(id));

    store.trash_documents(&[id]).unwrap();
    store.purge_trashed(Some(&[id])).unwrap();
    let kept = listed();
    assert_eq!(kept.len(), 1, "permanent deletion keeps the todo");
    assert_eq!(
        (kept[0].title.as_str(), kept[0].document_id),
        ("서류 제출", None)
    );
    let stored: Option<i64> = store
        .connection
        .query_row(
            "SELECT document_id FROM calendar_todos WHERE id=?1",
            [todo.id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stored, None, "the trigger clears the stored link");
    assert!(store.calendar_create_todo(&linked_todo(Some(id))).is_err());
    assert!(store
        .calendar_create_todo(&linked_todo(Some(id + 1000)))
        .is_err());
}

#[test]
fn schema_thirty_upgrade_keeps_todos_without_links() {
    let (directory, store) = database();
    let path = directory.path().join("db");
    store
        .set_enabled(crate::extensions::CALENDAR, true)
        .unwrap();
    store.calendar_create_todo(&linked_todo(None)).unwrap();
    store
        .connection
        .execute_batch(&format!(
            "{UNDO_SKIPPED_TITLE}{UNDO_MAIL_CC}{UNDO_DDAY}{UNDO_TA_COURSES}{UNDO_MAIL_OPENED}{UNDO_MAIL_NOTIFY}{UNDO_MAIL}{UNDO_LEGACY_INTERESTS}{UNDO_LOGIN_GUARD}{UNDO_MEALS}{UNDO_CALENDAR_EVENTS}{UNDO_KNOWN_BOARDS}{UNDO_PREVIOUS_MANIFEST}{UNDO_BODY_HASH}{UNDO_FEED_SYNC}{UNDO_FEED}{UNDO_REMINDERS}{UNDO_DATES}{UNDO_TODO_DOCUMENT}
             PRAGMA user_version=30;"
        ))
        .unwrap();
    drop(store);

    let upgraded = Store::open(&path).unwrap();
    assert_eq!(upgraded.info().unwrap().schema_version, SCHEMA_VERSION);
    let todos = upgraded.calendar_todos("2026-11-20", "2026-11-20").unwrap();
    assert_eq!(
        todos
            .iter()
            .map(|t| (t.title.as_str(), t.document_id))
            .collect::<Vec<_>>(),
        [("신청 마감", None)]
    );
}
