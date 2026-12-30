//! The tray's page entries: counts from the window's context read and the
//! pages its clicks open.

use super::*;
use crate::tray::Counts;
use rhythm_core::storage::cybercampus::{CourseInput, TaskInput};

fn seed_notice_and_tasks(store: &Store, board: &str) -> Result<(), String> {
    let (id, _) = store.upsert_article(board, &notice(1, "읽은 공지"), false)?;
    store.set_document_state(id, Some(true), None)?;
    store.subscribe("cybercampus", true)?;
    store.cybercampus_set_courses(
        &[CourseInput {
            key: "A1".into(),
            name: "자료구조실습".into(),
            year: 2026,
            term: "2".into(),
            assistant: false,
        }],
        true,
    )?;
    let task = |id: &str, title: &str, submitted: bool| TaskInput {
        category: "report".into(),
        item_id: id.into(),
        label: "과제".into(),
        title: title.into(),
        due_at: Some("2099-12-31T23:59".into()),
        submitted_at: submitted.then(|| "2026-12-01T10:00".into()),
        pending: !submitted,
        ..TaskInput::default()
    };
    store.cybercampus_replace_tasks(
        "A1",
        &[
            task("1", "열린 과제", false),
            task("2", "제출한 과제", true),
        ],
    )
}

#[gpui_kit::test]
async fn the_tray_counts_follow_the_pages_the_window_shows(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::NOTICES, extensions::CYBERCAMPUS],
            notices: &["새 공지"],
            seed: Some(&seed_notice_and_tasks),
            ..Start::default()
        },
    )
    .await;
    let view = harness.view.clone();
    harness
        .until(cx, move |_, cx| {
            view.upgrade().is_some_and(|view| {
                view.read(cx).tray_counts()
                    == Counts {
                        inbox: Some(1),
                        tasks: Some(1),
                        due_today: None,
                    }
            })
        })
        .await;

    // 받은 소식 leaves the tray with its extension.
    harness.core(async |app| {
        app.settings()
            .set_extension(extensions::NOTICES, false)
            .await
    });
    harness.reload(cx);
    let view = harness.view.clone();
    harness
        .until(cx, move |_, cx| {
            view.upgrade().is_some_and(|view| {
                view.read(cx).tray_counts()
                    == Counts {
                        inbox: None,
                        tasks: Some(1),
                        due_today: None,
                    }
            })
        })
        .await;

    // So does 과제·마감.
    harness.core(async |app| {
        app.settings()
            .set_extension(extensions::CYBERCAMPUS, false)
            .await
    });
    harness.reload(cx);
    let view = harness.view.clone();
    harness
        .until(cx, move |_, cx| {
            view.upgrade()
                .is_some_and(|view| view.read(cx).tray_counts() == Counts::default())
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_tray_page_opens_the_window_closed_to_the_tray(cx: &mut TestAppContext) {
    let mut harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::CYBERCAMPUS],
            ..Start::default()
        },
    )
    .await;
    harness
        .reopen_with(cx, |cx| {
            window::go_with_token(window::Go::Open(Page::Tasks), Some("tray".into()), cx)
        })
        .await;
    harness
        .until(cx, |window, _| {
            title(window).as_deref() == Some("과제·마감")
        })
        .await;
    assert_eq!(cx.update(|cx| cx.active_window()), Some(harness.window));
    harness.finish(cx).await;
}
