//! 휴지통 (#353): moving notices there one by one and together, restoring
//! them, and deleting them for good only after confirming, after
//! `tests/ui/trash.spec.ts`.

use super::*;

const NOTICES: [&str; 3] = [
    "2027학년도 1학기 수강신청 안내",
    "겨울 계절학기 등록 안내",
    "중앙도서관 휴관 안내",
];

/// Moves the first `count` seeded notices to 휴지통.
fn trash_first(store: &Store, board: &str, count: usize) -> Result<(), String> {
    let ids = (0..count)
        .map(|index| {
            store
                .document_id(board, &format!("ui-test-{index}"))?
                .ok_or_else(|| "a seeded notice".to_owned())
        })
        .collect::<Result<Vec<_>, String>>()?;
    store.trash_documents(&ids)
}

fn feedback(window: &mut Window) -> Option<String> {
    window
        .try_find("list-feedback")
        .and_then(|line| line.label().map(str::to_owned))
}

fn empty_title(window: &mut Window) -> Option<String> {
    window
        .try_find("empty-title")
        .and_then(|title| title.label().map(str::to_owned))
}

/// Waits for the confirmation dialog and returns its message. The move of
/// keyboard focus onto 취소 runs in next-frame callbacks, which GPUI's test
/// platform never delivers, so it is not checked here.
async fn confirming(harness: &Harness, cx: &mut TestAppContext) -> String {
    harness
        .until(cx, |window, _| window.try_find("cancel").is_some())
        .await;
    harness.read(cx, |window, _| {
        window
            .find("confirm-message")
            .value()
            .expect("the dialog's message")
            .to_owned()
    })
}

#[gpui_kit::test]
async fn a_row_s_trash_button_moves_it_and_focus_goes_to_the_next_row(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            notices: &NOTICES,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES)
        .await;
    // Keyboard focus on the first row (through the reader and back), then
    // Tab to its trash button, which keyboard focus reveals.
    harness.read(cx, |window, cx| {
        let first = row(window, NOTICES[0]);
        click_on(window, &first, cx);
    });
    harness
        .until(cx, |window, _| window.try_find("reader-title").is_some())
        .await;
    harness.press(cx, "escape");
    harness
        .until(cx, |window, _| {
            rows(window).len() == NOTICES.len() && focused(row(window, NOTICES[0]))
        })
        .await;
    harness.press(cx, "tab");
    let trash = format!("{} 휴지통으로 이동", NOTICES[0]);
    harness.read(cx, |window, _| {
        assert!(focused(window.find_by_label(&trash)));
    });
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            row_titles(window) == NOTICES[1..] && focused(row(window, NOTICES[1]))
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            feedback(window).as_deref(),
            Some("1개 공지를 휴지통으로 옮겼습니다. 휴지통에서 언제든 복원할 수 있습니다.")
        );
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn selected_notices_move_to_the_trash_together(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            notices: &NOTICES,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES)
        .await;
    harness.read(cx, |window, cx| click(window, "선택", cx));
    for notice in &NOTICES[..2] {
        harness.read(cx, |window, cx| {
            click(window, &format!("{notice} 선택"), cx)
        });
    }
    harness.read(cx, |window, _| {
        assert_eq!(window.find("bulk-count").label(), Some("2개 선택"));
    });
    harness.read(cx, |window, cx| click(window, "휴지통으로 이동", cx));
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES[2..])
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            feedback(window).as_deref(),
            Some("2개 공지를 휴지통으로 옮겼습니다. 휴지통에서 언제든 복원할 수 있습니다.")
        );
    });
    harness.read(cx, |window, cx| open_page(window, "휴지통", cx));
    harness
        .until(cx, |window, _| {
            title(window).as_deref() == Some("휴지통") && row_titles(window) == NOTICES[..2]
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_notice_restored_from_the_trash_is_back_in_the_inbox(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Trash,
            extensions: &[extensions::NOTICES],
            notices: &NOTICES,
            seed: Some(&|store, board| trash_first(store, board, 1)),
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == [NOTICES[0]])
        .await;
    harness.read(cx, |window, cx| {
        click(window, &format!("{} 복원", NOTICES[0]), cx)
    });
    harness
        .until(cx, |window, _| {
            empty_title(window).as_deref() == Some("휴지통이 비어 있습니다")
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            feedback(window).as_deref(),
            Some("1개 공지를 복원했습니다.")
        );
    });
    harness.read(cx, |window, cx| open_page(window, "받은 소식", cx));
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES)
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn emptying_the_trash_asks_first_and_cancel_keeps_everything(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Trash,
            extensions: &[extensions::NOTICES],
            notices: &NOTICES,
            seed: Some(&|store, board| trash_first(store, board, 2)),
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES[..2])
        .await;
    harness.read(cx, |window, cx| click(window, "휴지통 비우기", cx));
    let message = confirming(&harness, cx).await;
    assert!(
        message.starts_with("휴지통의 공지 2개를 영구 삭제할까요?"),
        "{message}"
    );
    // Return answers nothing while no dialog button has focus.
    harness.press(cx, "enter");
    harness.read(cx, |window, _| {
        assert!(window.try_find("cancel").is_some());
        assert_eq!(row_titles(window), NOTICES[..2]);
    });
    harness.read(cx, |window, cx| window.click("cancel", cx));
    harness
        .until(cx, |window, _| window.try_find("cancel").is_none())
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(row_titles(window), NOTICES[..2]);
        assert_eq!(feedback(window), None);
    });
    harness.read(cx, |window, cx| click(window, "휴지통 비우기", cx));
    confirming(&harness, cx).await;
    harness.read(cx, |window, cx| window.click("ok", cx));
    harness
        .until(cx, |window, _| {
            empty_title(window).as_deref() == Some("휴지통이 비어 있습니다")
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(feedback(window).as_deref(), Some("휴지통을 비웠습니다."));
    });
    // Deleted for good: they are not back in 받은 소식 either.
    harness.read(cx, |window, cx| open_page(window, "받은 소식", cx));
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES[2..])
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn one_notice_is_deleted_for_good_after_confirming(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Trash,
            extensions: &[extensions::NOTICES],
            notices: &NOTICES,
            seed: Some(&|store, board| trash_first(store, board, 2)),
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES[..2])
        .await;
    harness.read(cx, |window, cx| {
        click(window, &format!("{} 영구 삭제", NOTICES[0]), cx)
    });
    let message = confirming(&harness, cx).await;
    assert!(
        message.starts_with("선택한 공지 1개를 영구 삭제할까요?"),
        "{message}"
    );
    harness.read(cx, |window, cx| window.click("ok", cx));
    harness
        .until(cx, |window, _| row_titles(window) == [NOTICES[1]])
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            feedback(window).as_deref(),
            Some("1개 공지를 영구 삭제했습니다.")
        );
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_reader_deletes_a_trashed_notice_for_good(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Trash,
            extensions: &[extensions::NOTICES],
            notices: &NOTICES,
            seed: Some(&|store, board| trash_first(store, board, 2)),
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES[..2])
        .await;
    harness.read(cx, |window, cx| {
        let first = row(window, NOTICES[0]);
        click_on(window, &first, cx);
    });
    harness
        .until(cx, |window, _| {
            window
                .try_find("reader-purge")
                .is_some_and(|purge| purge.disabled() != Some(true))
        })
        .await;
    harness.read(cx, |window, cx| window.click("reader-purge", cx));
    confirming(&harness, cx).await;
    harness.read(cx, |window, cx| window.click("ok", cx));
    // The reader closes on the notice it deleted; its row is gone, so focus
    // falls back to the list's heading.
    harness
        .until(cx, |window, _| {
            window.try_find("reader-title").is_none()
                && row_titles(window) == [NOTICES[1]]
                && list_heading(window).is_some_and(focused)
        })
        .await;
    harness.finish(cx).await;
}
