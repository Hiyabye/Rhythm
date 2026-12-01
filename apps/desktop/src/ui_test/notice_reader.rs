//! The notice reader over a list (#353): opening, closing, its read, save
//! and trash controls, and the feed notice states it shows without a body,
//! after `tests/ui/archive.spec.ts` and `tests/ui/feed-reader.spec.ts`.

use super::*;
use gpui_kit::{point, px, ScrollDelta};
use rhythm_core::archive::model::ArchiveQuery;
use tokio::sync::oneshot;

const NOTICES: [&str; 3] = [
    "2027학년도 1학기 수강신청 안내",
    "겨울 계절학기 등록 안내",
    "중앙도서관 휴관 안내",
];

/// Opens the row titled `title` with a click and waits for the reader.
async fn open_row(harness: &Harness, cx: &mut TestAppContext, title: &str) {
    harness.read(cx, |window, cx| {
        let target = row(window, title);
        click_on(window, &target, cx);
    });
    harness
        .until(cx, |window, _| {
            window
                .try_find("reader-title")
                .is_some_and(|heading| heading.label() == Some(title))
        })
        .await;
}

/// The reader button named `label` shows, done with any write in flight.
async fn reader_button(harness: &Harness, cx: &mut TestAppContext, label: &str) {
    harness
        .until(cx, |window, _| {
            window
                .try_find_by_label(label)
                .is_some_and(|button| button.disabled() != Some(true))
        })
        .await;
}

#[gpui_kit::test]
async fn a_clicked_row_opens_the_reader_with_focus_on_its_title(cx: &mut TestAppContext) {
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
    open_row(&harness, cx, NOTICES[1]).await;
    harness
        .until(cx, |window, _| focused(window.find("reader-title")))
        .await;
    harness.read(cx, |window, _| {
        assert!(window.find("reader-source").value().is_some());
        // The reader takes the list's place.
        assert!(rows(window).is_empty());
        assert!(list_heading(window).is_none());
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_back_control_returns_focus_to_the_row_in_view(cx: &mut TestAppContext) {
    let titles: Vec<String> = (1..=30).map(|n| format!("학사 공지 {n:02}")).collect();
    let notices: Vec<&str> = titles.iter().map(String::as_str).collect();
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            notices: &notices,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| rows(window).len() == 30)
        .await;
    let last = titles[29].clone();
    // The last row is below the window until the page scrolls down to it.
    harness.read(cx, |window, cx| {
        assert!(!row(window, &last).visible());
        window.scroll("page", ScrollDelta::Pixels(point(px(0.), px(-5000.))), cx);
    });
    harness
        .until(cx, |window, _| row(window, &last).visible())
        .await;
    open_row(&harness, cx, &last).await;
    harness.read(cx, |window, cx| click(window, "← 목록으로 돌아가기", cx));
    harness
        .until(cx, |window, _| {
            rows(window).len() == 30 && {
                let back = row(window, &last);
                focused(back.clone()) && back.visible()
            }
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn closing_the_reader_during_the_read_mark_refreshes_the_list(cx: &mut TestAppContext) {
    let notice = NOTICES[0];
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            notices: &[notice],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == [notice])
        .await;
    let (resume, pending) = oneshot::channel();
    let (finished, mut completion) = oneshot::channel();
    cx.update(|cx| {
        cx.set_global(reader::ReadMarkGate {
            resume: pending,
            finished,
        });
    });
    open_row(&harness, cx, notice).await;
    harness.press(cx, "escape");
    // Let the close-time refresh finish while the write is still pending.
    let unread = format!("{notice} 읽지 않음");
    harness
        .until(cx, |window, _| {
            window.try_find_by_label(&unread).is_some() && window.try_find("list-loading").is_none()
        })
        .await;
    resume.send(()).expect("opening queued the read mark");
    settle(cx, "the read mark did not finish", |_| {
        completion.try_recv().is_ok()
    })
    .await;
    let page = harness.core(async |app| app.archive().query(ArchiveQuery::default()).await);
    assert!(page.items[0].is_read, "the store saved the read mark");
    harness
        .until(cx, |window, _| window.try_find("list-loading").is_none())
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            row(window, notice).label(),
            Some(format!("{notice} 읽음").as_str()),
            "the list reflects the stored read mark after the reader closes"
        );
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_reader_s_read_and_save_controls_show_in_the_list(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES, extensions::SAVED],
            notices: &NOTICES,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES)
        .await;
    let notice = NOTICES[0];
    open_row(&harness, cx, notice).await;
    // Opening marked it read; the reader turns that back.
    reader_button(&harness, cx, "읽지 않음으로 표시").await;
    harness.read(cx, |window, cx| click(window, "읽지 않음으로 표시", cx));
    reader_button(&harness, cx, "읽음으로 표시").await;
    harness.read(cx, |window, cx| click(window, "보관함에 저장", cx));
    reader_button(&harness, cx, "저장 해제").await;
    harness.press(cx, "escape");
    harness
        .until(cx, |window, _| {
            rows(window).len() == NOTICES.len()
                && window
                    .try_find_by_label(&format!("{notice} 저장 해제"))
                    .is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            row(window, notice).label(),
            Some(format!("{notice} 읽지 않음").as_str())
        );
    });
    harness.read(cx, |window, cx| open_page(window, "보관함", cx));
    harness
        .until(cx, |window, _| {
            title(window).as_deref() == Some("보관함") && row_titles(window) == [notice]
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_notice_moved_to_the_trash_in_the_reader_leaves_the_list(cx: &mut TestAppContext) {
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
    open_row(&harness, cx, NOTICES[0]).await;
    reader_button(&harness, cx, "휴지통으로 이동").await;
    harness.read(cx, |window, cx| click(window, "휴지통으로 이동", cx));
    // The reader stays on the notice, with its restore control in focus.
    harness
        .until(cx, |window, _| {
            window.try_find("reader-restore").is_some_and(focused)
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window
            .try_find_by_label(
                "휴지통에 있는 공지입니다. 목록, 검색, 추천과 알림에 나타나지 않습니다."
            )
            .is_some());
    });
    // Its row is gone, so focus falls back to the list's heading.
    harness.press(cx, "escape");
    harness
        .until(cx, |window, _| {
            row_titles(window) == NOTICES[1..] && list_heading(window).is_some_and(focused)
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_feed_notice_with_its_source_off_shows_why_it_has_no_body(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Search,
            extensions: &[extensions::SEARCH],
            seed: Some(&|store, board| {
                store
                    .feed_notice_for_test(
                        board,
                        "feed-1",
                        "기숙사 입사 안내",
                        "입사 신청 요약",
                        false,
                    )
                    .map(drop)
            }),
            ..Start::default()
        },
    )
    .await;
    // A first sync's notices start read.
    harness
        .until(cx, |window, _| row_titles(window) == ["기숙사 입사 안내"])
        .await;
    open_row(&harness, cx, "기숙사 입사 안내").await;
    // Only the excerpt is stored and its source is off: the reader fetches
    // nothing and says how to get the body.
    harness
        .until(cx, |window, _| {
            window
                .try_find("본문을 받으려면 설정 → 확장 기능에서 이 공지의 정보원을 켜 주세요.")
                .is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("reader-body-loading").is_none());
        assert!(window.try_find("reader-body-error").is_none());
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_saved_feed_notice_the_school_deleted_says_so(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Bookmark,
            extensions: &[extensions::NOTICES, extensions::SAVED],
            seed: Some(&|store, board| {
                store
                    .feed_notice_for_test(
                        board,
                        "feed-1",
                        "기숙사 입사 안내",
                        "입사 신청 요약",
                        true,
                    )
                    .map(drop)
            }),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == ["기숙사 입사 안내"])
        .await;
    open_row(&harness, cx, "기숙사 입사 안내").await;
    harness
        .until(cx, |window, _| {
            window
                .try_find_by_label(
                    "원문 삭제됨 · 학교 사이트에서 삭제된 공지입니다. 저장해 둔 내용은 이 기기에 남아 있습니다.",
                )
                .is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window
            .try_find("학교 사이트에서 삭제되어 본문을 가져올 수 없습니다.")
            .is_some());
        // A deleted notice is never fetched.
        assert!(window.try_find("reader-body-loading").is_none());
    });
    harness.finish(cx).await;
}
