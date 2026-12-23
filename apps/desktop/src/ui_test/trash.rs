//! 휴지통 (#353): moving notices there one by one and together, restoring
//! them, and deleting them for good only after confirming.

use super::{
    lists::{board_link_label, subscribed_board},
    *,
};
use gpui_kit::{point, px, ScrollDelta};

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
        .try_find("save-notice")
        .and_then(|line| line.label().map(str::to_owned))
}

fn empty_title(window: &mut Window) -> Option<String> {
    window
        .try_find("empty-title")
        .and_then(|title| title.label().map(str::to_owned))
}

/// Waits for the confirmation dialog and returns its question.
async fn confirming(harness: &Harness, cx: &mut TestAppContext) -> String {
    harness
        .until(cx, |window, _| window.try_find("cancel").is_some())
        .await;
    harness.read(cx, |window, _| {
        window
            .find("confirm-title")
            .label()
            .expect("the dialog's question")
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
    // Focus the first row through the reader and back, then tab through
    // its source link to the trash button that row focus reveals.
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
    let source_label = board_link_label(&subscribed_board(&harness));
    harness.press(cx, "tab");
    harness.read(cx, |window, _| {
        let notice = row(window, NOTICES[0]);
        let source = window
            .within("page")
            .within(
                notice
                    .path()
                    .last()
                    .expect("the notice row has an ID")
                    .clone(),
            )
            .find_by_label(&source_label);
        assert_eq!(source.role(), Some(Role::Link));
        assert!(focused(source));
    });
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
            Some("공지 1개를 휴지통으로 옮겼습니다.")
        );
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_rows_below_a_trashed_notice_move_up_into_its_place(cx: &mut TestAppContext) {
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
    harness.settle_motion(cx);
    let y = |window: &mut Window, title: &str| row(window, title).bounds().origin.y;
    let (first, second) = harness.read(cx, |window, cx| {
        let places = (y(window, NOTICES[0]), y(window, NOTICES[1]));
        click(window, &format!("{} 휴지통으로 이동", NOTICES[0]), cx);
        places
    });
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES[1..])
        .await;
    // The next row starts where it was, a row lower than its new place.
    let arriving = harness.read(cx, |window, _| y(window, NOTICES[1]));
    harness.settle_motion(cx);
    let resting = harness.read(cx, |window, _| y(window, NOTICES[1]));
    assert!(arriving > resting, "{arriving:?} then {resting:?}");
    assert!(arriving - resting <= second - first);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_mouse_trash_click_keeps_the_search_page_in_place(cx: &mut TestAppContext) {
    let titles: Vec<_> = (1..=61).map(|n| format!("학사 공지 {n:02}")).collect();
    let notices: Vec<_> = titles.iter().map(String::as_str).collect();
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Search,
            extensions: &[extensions::SEARCH],
            notices: &notices,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == titles[..30])
        .await;
    let view = harness.view.upgrade().expect("the main window is open");
    harness.read(cx, |window, cx| {
        assert!(!row(window, &titles[29]).visible());
        assert_eq!(view.read(cx).page_scroll_offset().y, px(0.));
    });

    for index in [0, 12] {
        let removed = &titles[index];
        let next = &titles[index + 1];
        let before = harness.read(cx, |window, cx| {
            if index != 0 {
                let shift = window.find("page").bounds().center().y
                    - row(window, removed).bounds().center().y;
                window.scroll("page", ScrollDelta::Pixels(point(px(0.), shift)), cx);
                window.render_frame(cx);
            }
            assert!(row(window, next).visible());
            let before = view.read(cx).page_scroll_offset();
            if index != 0 {
                assert!(before.y < px(0.));
            }
            click(window, &format!("{removed} 휴지통으로 이동"), cx);
            before
        });
        harness
            .until(cx, |window, cx| {
                window.simulate_next_frame(cx);
                let titles = row_titles(window);
                window.try_find("list-loading").is_none()
                    && titles.len() == 30
                    && !titles.contains(removed)
            })
            .await;
        // The test platform has no frame loop to deliver the reveal callbacks.
        for _ in 0..3 {
            harness.read(cx, |window, cx| window.simulate_next_frame(cx));
        }
        harness.read(cx, |window, cx| {
            assert_eq!(
                view.read(cx).page_scroll_offset(),
                before,
                "after trashing {removed}"
            );
            let next_row = row(window, next);
            assert!(next_row.visible());
            assert!(focused(next_row), "focus should move to {next}");
        });
    }
    drop(view);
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
            Some("공지 2개를 휴지통으로 옮겼습니다.")
        );
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        assert_eq!(window.find("save-notice").role(), Some(Role::Status));
        click(window, "되돌리기", cx);
    });
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES)
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, _| assert!(!shown(window, "되돌리기")));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn undo_leaves_previously_trashed_notices_alone(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            notices: &NOTICES,
            seed: Some(&|store, board| trash_first(store, board, 2)),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES[2..])
        .await;
    harness.read(cx, |window, cx| {
        click(window, &format!("{} 휴지통으로 이동", NOTICES[2]), cx)
    });
    harness
        .until(cx, |window, _| {
            shown(window, "되돌리기") && rows(window).is_empty()
        })
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| click(window, "되돌리기", cx));
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES[2..])
        .await;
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
            ..Start::default()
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
            Some("공지 1개를 복원했습니다.")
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
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES[..2])
        .await;
    harness.read(cx, |window, cx| click(window, "휴지통 비우기", cx));
    assert_eq!(
        confirming(&harness, cx).await,
        "휴지통의 공지 2개를 영구 삭제할까요?"
    );
    harness.read(cx, |window, _| {
        let cancel = window.find("cancel");
        assert_eq!(cancel.label(), Some("취소"));
        assert_eq!(cancel.focused(), Some(true));
        assert_eq!(window.find("ok").focused(), Some(false));
    });
    harness.press(cx, "enter");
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
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES[..2])
        .await;
    harness.read(cx, |window, cx| {
        click(window, &format!("{} 영구 삭제", NOTICES[0]), cx)
    });
    assert_eq!(
        confirming(&harness, cx).await,
        "선택한 공지 1개를 영구 삭제할까요?"
    );
    harness.read(cx, |window, cx| window.click("ok", cx));
    harness
        .until(cx, |window, _| row_titles(window) == [NOTICES[1]])
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            feedback(window).as_deref(),
            Some("공지 1개를 영구 삭제했습니다.")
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
            ..Start::default()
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
