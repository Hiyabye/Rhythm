//! The notice reader over a list (#353): opening, closing, its read, save
//! and trash controls, and fetching the body and files of a feed notice.

use super::*;
use gpui_kit::{point, px, Pixels, Point, ScrollDelta};
use rhythm_core::archive::{
    model::ArchiveQuery,
    network::{Access, Fetch, FetchError, RATE_LIMITED},
    parser::main_board,
};
use serde_json::{json, Value};
use std::{
    io::Cursor,
    sync::{Mutex, OnceLock},
};
use tokio::sync::{oneshot, watch, Notify};

const NOTICES: [&str; 3] = [
    "2027학년도 1학기 수강신청 안내",
    "겨울 계절학기 등록 안내",
    "중앙도서관 휴관 안내",
];

/// Opens the row titled `title` with a click and waits for the reader.
async fn open_row(harness: &Harness, cx: &mut TestAppContext, title: &str) {
    // On a slow runner the list may not have drawn its rows yet.
    harness
        .until(cx, |window, _| try_row(window, title).is_some())
        .await;
    harness.read(cx, |window, cx| {
        let target = row(window, title);
        click_on(window, &target, cx);
    });
    until_reader_shows(harness, cx, title).await;
}

/// Waits until the reader shows the notice titled `title`.
async fn until_reader_shows(harness: &Harness, cx: &mut TestAppContext, title: &str) {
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
        assert!(window.try_find("reader-source").is_some());
        // The reader takes the list's place.
        assert!(rows(window).is_empty());
        assert!(list_heading(window).is_none());
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_reader_board_links_to_its_subscribed_inbox(cx: &mut TestAppContext) {
    let notice = NOTICES[0];
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Search,
            extensions: &[extensions::SEARCH, extensions::NOTICES],
            notices: &[notice],
            seed: Some(&|store, board| store.subscribe(board, false)),
            ..Start::default()
        },
    )
    .await;
    let (source_id, source_name, board_name) = harness.core(async |app| {
        let item = app
            .archive()
            .query(ArchiveQuery::default())
            .await?
            .items
            .remove(0);
        let source = app
            .archive()
            .sources()
            .await?
            .into_iter()
            .find(|source| source.definition.id == item.source_id)
            .expect("the notice's board");
        Ok((item.source_id, item.source_name, source.definition.name))
    });
    harness
        .until(cx, |window, _| row_titles(window) == [notice])
        .await;
    harness.settle_motion(cx);
    open_row(&harness, cx, notice).await;
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        let source = window.find("reader-source");
        assert_eq!(source.role(), Some(Role::Label));
        assert_eq!(source.value(), Some(source_name.as_str()));
    });

    harness.core(async |app| app.archive().subscribe(&source_id, true).await);
    let view = harness.view.upgrade().expect("the main window is open");
    cx.update(|cx| view.update(cx, |window, cx| window.refresh_after_reader_write(cx)));
    drop(view);
    harness
        .until(cx, |window, _| {
            window.find("reader-source").role() == Some(Role::Link)
        })
        .await;
    harness.read(cx, |window, cx| {
        let link = window.within("page").find_by_label(&source_name);
        assert_eq!(link.role(), Some(Role::Link));
        click_on(window, &link, cx);
    });
    harness.settle_motion(cx);
    harness
        .until(cx, |window, _| {
            title(window).as_deref() == Some(board_name.as_str())
        })
        .await;

    harness.read(cx, open_search);
    harness
        .until(cx, |window, _| row_titles(window) == [notice])
        .await;
    harness.settle_motion(cx);
    open_row(&harness, cx, notice).await;
    harness.settle_motion(cx);
    harness.press(cx, "shift-tab");
    harness.press(cx, "shift-tab");
    harness.read(cx, |window, _| {
        assert!(focused(window.find("reader-back")));
    });
    harness.press(cx, "tab");
    harness.read(cx, |window, _| {
        assert!(focused(window.within("page").find_by_label(&source_name)));
    });
    harness.press(cx, "enter");
    harness.settle_motion(cx);
    harness
        .until(cx, |window, _| {
            title(window).as_deref() == Some(board_name.as_str())
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_single_reader_date_links_to_its_calendar_day(cx: &mut TestAppContext) {
    let notice_title = NOTICES[0];
    let day = "2027-04-30";
    let when = "2027년 4월 30일";
    let range = "11월 20일 ~ 22일";
    let seed = |store: &Store, board: &str| {
        let mut article = notice(0, notice_title);
        let deadline = format!("신청 마감: {when}");
        let event = "행사 일정: 11. 20.(금)~22.(일)";
        article.body_text = format!("{deadline}\n{event}");
        article.body_html = format!("<p>{deadline}</p><p>{event}</p>");
        store.upsert_article(board, &article, false).map(drop)
    };
    for calendar_on in [false, true] {
        let extensions = if calendar_on {
            &[extensions::NOTICES, extensions::CALENDAR][..]
        } else {
            &[extensions::NOTICES][..]
        };
        let harness = Harness::open(
            cx,
            Start {
                page: Page::Inbox,
                extensions,
                seed: Some(&seed),
                ..Start::default()
            },
        )
        .await;
        harness
            .until(cx, |window, _| row_titles(window) == [notice_title])
            .await;
        harness.settle_motion(cx);
        open_row(&harness, cx, notice_title).await;
        harness
            .until(cx, |window, _| window.try_find("공지 속 날짜").is_some())
            .await;
        harness.settle_motion(cx);
        harness.read(cx, |window, cx| {
            let date_row = |window: &Window, value: &str| {
                window
                    .find_all_by_role(Role::ListItem)
                    .iter()
                    .any(|row| row.label().is_some_and(|label| label.ends_with(value)))
            };
            assert!(window
                .find("reader-meta")
                .value()
                .is_some_and(|meta| meta.contains("마감 2027년 4월 30일")));
            assert!(date_row(window, range));
            assert!(!shown(window, range));
            // How dates are found is the section's ⓘ; that they can be wrong
            // stays in view.
            assert_eq!(
                window.find_by_label("공지 속 날짜 설명").role(),
                Some(Role::Button)
            );
            assert!(window.find_all_by_role(Role::Label).iter().any(|node| {
                node.value()
                    == Some("찾은 날짜는 틀릴 수 있으니 원문에서 날짜와 의미를 확인하세요.")
            }));
            assert_eq!(shown(window, "신청 마감 할 일로 추가"), calendar_on);
            if calendar_on {
                assert_eq!(window.find_by_label(when).role(), Some(Role::Link));
                click_in(window, "page", when, cx);
            } else {
                assert!(date_row(window, when));
                assert!(!shown(window, when));
            }
        });
        if calendar_on {
            harness.settle_motion(cx);
            harness
                .until(cx, |window, _| {
                    title(window).as_deref() == Some("캘린더")
                        && window.try_find(day).is_some_and(|cell| {
                            cell.role() == Some(Role::GridCell) && cell.selected() == Some(true)
                        })
                })
                .await;
        }
        harness.finish(cx).await;
    }
}

#[gpui_kit::test]
async fn the_reader_drills_in_from_the_right_and_the_list_returns_from_the_left(
    cx: &mut TestAppContext,
) {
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
    let resting_row = harness.read(cx, |window, _| row(window, NOTICES[1]).bounds().origin.x);
    // The drill starts on the reader's first frame, while core still loads
    // the notice, and each wait moves the test clock on: measure the back
    // link, drawn from that first frame, on that frame.
    let back = |window: &mut Window| {
        window
            .try_find_by_label(crate::states::BACK)
            .map(|back| back.bounds().origin.x)
    };
    harness.read(cx, |window, cx| {
        let target = row(window, NOTICES[1]);
        click_on(window, &target, cx);
    });
    let mut arriving = None;
    harness
        .until(cx, |window, _| {
            arriving = back(window);
            arriving.is_some()
        })
        .await;
    until_reader_shows(&harness, cx, NOTICES[1]).await;
    harness.settle_motion(cx);
    let resting = harness.read(cx, |window, _| back(window)).unwrap();
    let arriving = arriving.unwrap();
    assert!(arriving > resting, "{arriving:?} then {resting:?}");
    harness.read(cx, |window, cx| click(window, crate::states::BACK, cx));
    let mut returning = None;
    harness
        .until(cx, |window, _| {
            returning =
                (row_titles(window) == NOTICES).then(|| row(window, NOTICES[1]).bounds().origin.x);
            returning.is_some()
        })
        .await;
    let returning = returning.unwrap();
    assert!(
        returning < resting_row,
        "{returning:?} then {resting_row:?}"
    );
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        assert_eq!(row(window, NOTICES[1]).bounds().origin.x, resting_row)
    });
    harness.finish(cx).await;
}

/// Where the row titled `title` rests, and where it is drawn on the first
/// frame after the reader opened from it closes. The reader's read mark is
/// done before it closes, so the list reread that mark starts cannot begin
/// after the caller has waited for the list (#673).
async fn return_from_reader(
    harness: &Harness,
    cx: &mut TestAppContext,
    title: &str,
) -> (Point<Pixels>, Point<Pixels>) {
    harness.settle_motion(cx);
    let resting = harness.read(cx, |window, _| row(window, title).bounds().origin);
    open_row(harness, cx, title).await;
    reader_button(harness, cx, "읽지 않음으로 표시").await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| click(window, crate::states::BACK, cx));
    harness
        .until(cx, |window, _| window.try_find("reader-title").is_none())
        .await;
    let returning = harness.read(cx, |window, _| row(window, title).bounds().origin);
    (resting, returning)
}

#[gpui_kit::test]
async fn a_turned_page_comes_back_from_the_reader_without_its_turn(cx: &mut TestAppContext) {
    let titles: Vec<String> = (1..=35).map(|n| format!("학사 공지 {n:02}")).collect();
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
        .until(cx, |window, _| row_titles(window).len() == 30)
        .await;
    let (resting, returning) = return_from_reader(&harness, cx, notices[0]).await;
    let unturned = resting.x - returning.x;
    assert!(unturned > px(0.), "{resting:?} then {returning:?}");
    // Closing the reader rereads the list, and 다음 ignores clicks until
    // that read answers in real time (#673).
    harness.until(cx, |window, _| enabled(window, "다음")).await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| click_in(window, "page", "다음", cx));
    harness
        .until(cx, |window, _| row_titles(window).len() == 5)
        .await;
    // The page turn entered from the right; coming back from the reader
    // must not slide in from there again.
    let (resting, returning) = return_from_reader(&harness, cx, notices[30]).await;
    assert_eq!(resting.x - returning.x, unturned);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_standing_feed_banner_does_not_grow_in_again_after_the_reader(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            notices: &NOTICES,
            seed: Some(&|store, _| {
                store.feed_status_for_test(
                    "2026-11-01T00:00:00Z",
                    rhythm_core::storage::feed::FeedResult::Offline,
                )
            }),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            row_titles(window) == NOTICES && window.try_find("feed-banner").is_some()
        })
        .await;
    // The rows sit below the banner: they keep their height when the list
    // returns, rather than starting where a folded banner would put them.
    let (resting, returning) = return_from_reader(&harness, cx, NOTICES[1]).await;
    assert_eq!(returning.y, resting.y);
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
    harness.read(cx, |window, cx| click(window, crate::states::BACK, cx));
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
async fn a_reader_closed_before_the_reread_returns_to_a_read_row(cx: &mut TestAppContext) {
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
    // Every list reread from here waits, as a slow query would (#486).
    let (open, gate) = watch::channel(false);
    cx.update(|cx| cx.set_global(crate::archive::ListReadGate(gate)));
    open_row(&harness, cx, notice).await;
    reader_button(&harness, cx, "읽지 않음으로 표시").await;
    harness.press(cx, "escape");
    harness
        .until(cx, |window, _| {
            window.try_find("reader-title").is_none() && focused(row(window, notice))
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(
            window.try_find("list-loading").is_some(),
            "the reread is still held"
        );
        assert_eq!(
            row(window, notice).label(),
            Some(format!("{notice} 읽음").as_str()),
            "the row shows the stored read mark before the reread lands"
        );
    });
    open.send(true).expect("the list holds the gate");
    harness
        .until(cx, |window, _| window.try_find("list-loading").is_none())
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            row(window, notice).label(),
            Some(format!("{notice} 읽음").as_str())
        );
    });
    cx.update(|cx| cx.remove_global::<crate::archive::ListReadGate>());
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
    harness.read(cx, |window, cx| click(window, "저장", cx));
    reader_button(&harness, cx, "저장됨").await;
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
            .try_find_by_label("휴지통에 있는 공지입니다.")
            .is_some());
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| click(window, "되돌리기", cx));
    harness
        .until(cx, |window, _| {
            window.try_find("reader-trash").is_some() && shown(window, "공지 1개를 복원했습니다.")
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(!shown(window, "되돌리기"));
        assert!(window.try_find("reader-restore").is_none());
    });
    harness.read(cx, |window, cx| window.click("reader-trash", cx));
    harness
        .until(cx, |window, _| window.try_find("reader-restore").is_some())
        .await;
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
            window.try_find("reader-source-off").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("reader-body-loading").is_none());
        assert!(window.try_find("reader-body-error").is_none());
        assert!(shown(window, "확장 기능 설정 열기"));
        assert!(window.try_find("reader-summary").is_some());
    });
    harness.read(cx, |window, cx| click(window, "확장 기능 설정 열기", cx));
    harness
        .until(cx, |window, _| shown(window, "서강대학교 공지 사용 설정"))
        .await;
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
        assert!(!shown(window, "학교 원문 열기"));
    });
    harness.finish(cx).await;
}

const FEED_TITLE: &str = "기숙사 입사 안내";
const FEED_EXCERPT: &str = "기숙사 입사 신청 안내입니다.";
const ROBOTS: &str = "https://www.sogang.ac.kr/robots.txt";
const BODY_LABEL: &str = "공지 본문 · 넓은 표는 좌우로 이동할 수 있습니다";
const BODY: &str = "https://www.sogang.ac.kr/api/api/v1/mainKo/BbsData?pkId=551637";
const IMAGE: &str = "https://www.sogang.ac.kr/file-fe-prd/editor/reader-test.png";
const PDF: &str = "https://www.sogang.ac.kr/file-fe-prd/board/2/reader-test.pdf?sg=reader-test.pdf";
const IMAGE_RETRY: &str = "reader-test.png 다시 내려받기";
const PDF_RETRY: &str = "reader-test.pdf 다시 내려받기";
const REVISED: &str =
    "원문이 수정됨 · 학교 사이트의 본문이 받아 둔 요약과 달라서 현재 본문을 보관했습니다.";
const CONNECTION_ERROR: &str = "학교 서버에 연결하지 못했습니다.";

async fn wait_for_reply(gate: &Notify) -> Result<(), FetchError> {
    tokio::time::timeout(WAIT * 3, gate.notified())
        .await
        .map_err(|_| CONNECTION_ERROR.into())
}

#[derive(Clone, Default)]
struct School {
    requests: Arc<Mutex<Vec<String>>>,
    board_config: Arc<OnceLock<u64>>,
    body_gate: Option<Arc<Notify>>,
    image_gate: Option<Arc<Notify>>,
    /// Holds every PDF request after the first, which is a retry's.
    retry_gate: Option<Arc<Notify>>,
    fail_first_body: bool,
    revised: bool,
    files: bool,
    image_only: bool,
    fail_files: bool,
}

impl School {
    fn network(&self) -> TestNetwork {
        let school = self.clone();
        TestNetwork::new(move |request| {
            let school = school.clone();
            Box::pin(async move {
                let url = request.url.as_str();
                let attempt = {
                    let mut requests = school.requests.lock().unwrap();
                    requests.push(url.to_owned());
                    requests.iter().filter(|seen| seen.as_str() == url).count()
                };
                if url == PDF && attempt > 1 {
                    if let Some(gate) = &school.retry_gate {
                        wait_for_reply(gate).await?;
                    }
                }
                assert_eq!(
                    request.access,
                    if url == IMAGE {
                        Access::EmbeddedImage
                    } else {
                        Access::Source
                    }
                );
                let (bytes, mime) = match url {
                    ROBOTS => (b"User-agent: *\nAllow: /\n".to_vec(), "text/plain"),
                    BODY => {
                        if let Some(gate) = &school.body_gate {
                            wait_for_reply(gate).await?;
                        }
                        if school.fail_first_body && attempt == 1 {
                            return Err(CONNECTION_ERROR.into());
                        }
                        (school.detail(), "application/json")
                    }
                    PDF if school.fail_files => return Err(CONNECTION_ERROR.into()),
                    IMAGE if school.fail_files => {
                        return Err(FetchError::http(429, RATE_LIMITED.into()));
                    }
                    IMAGE if school.files => {
                        if let Some(gate) = &school.image_gate {
                            wait_for_reply(gate).await?;
                        }
                        let mut png = Cursor::new(Vec::new());
                        image::DynamicImage::new_rgb8(1, 1)
                            .write_to(&mut png, image::ImageFormat::Png)
                            .unwrap();
                        (png.into_inner(), "image/png")
                    }
                    PDF if school.files => (
                        b"%PDF-1.4\nreader test\n%%EOF\n".to_vec(),
                        "application/pdf",
                    ),
                    _ => return Err(format!("Unexpected test request: {url}").into()),
                };
                assert!(bytes.len() <= request.limit);
                Ok(Fetch::Body {
                    bytes,
                    mime: Some(mime.into()),
                    etag: None,
                    last_modified: None,
                })
            })
        })
    }

    fn detail(&self) -> Vec<u8> {
        let mut reply: Value = serde_json::from_str(include_str!(
            "../../../../crates/sources/src/fixtures/main-detail.json"
        ))
        .unwrap();
        let data = &mut reply["data"];
        data["configPkId"] = json!(self.board_config.get().expect("the feed board was seeded"));
        data["title"] = json!(FEED_TITLE);
        data["displayName"] = Value::Null;
        data["userName"] = Value::Null;
        data["introTitleList"] = Value::Null;
        data["regDate"] = json!("20261120120000");
        let body = if self.revised {
            "기숙사 입사 신청 기간이 수정되었습니다."
        } else {
            FEED_EXCERPT
        };
        data["content"] = if self.files {
            if !self.image_only {
                data["fileValue1"] = json!(PDF);
            }
            json!(format!(
                "<p>{body}</p><img src='{IMAGE}' alt='안내 이미지'>"
            ))
        } else {
            json!(format!("<p>{body}</p>"))
        };
        serde_json::to_vec(&reply).unwrap()
    }

    fn assert_requests(&self, expected: &[&str]) {
        assert_eq!(*self.requests.lock().unwrap(), expected);
    }

    fn requested(&self, url: &str) -> bool {
        self.requests.lock().unwrap().iter().any(|seen| seen == url)
    }
}

async fn open_feed_notice(cx: &mut TestAppContext, school: &School) -> Harness {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            seed: Some(&|store, board| {
                let config = main_board(board).expect("a main-site board").config;
                school.board_config.set(config).expect("one feed notice");
                store
                    .feed_notice_for_test(board, "551637", FEED_TITLE, FEED_EXCERPT, false)
                    .map(drop)
            }),
            network: Some(school.network()),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == [FEED_TITLE])
        .await;
    open_row(&harness, cx, FEED_TITLE).await;
    harness
}

// The headless window builds no accessibility tree for RichText, so these
// checks cover the regions. The core App test checks the stored body text.
fn assert_summary(window: &mut Window) {
    let summary = window.find("reader-summary");
    assert_eq!(summary.role(), Some(Role::Region));
    assert_eq!(summary.label(), Some("공지 요약"));
    assert!(summary.visible());
    assert!(window.try_find("reader-local-status").is_none());
    assert!(!shown(window, BODY_LABEL));
}

async fn expect_full_body(harness: &Harness, cx: &mut TestAppContext) {
    harness
        .until(cx, |window, _| shown(window, BODY_LABEL))
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label(BODY_LABEL).role(), Some(Role::Region));
        assert!(window.try_find("reader-summary").is_none());
    });
}

#[gpui_kit::test]
async fn a_feed_notice_shows_its_summary_until_the_body_arrives(cx: &mut TestAppContext) {
    let gate = Arc::new(Notify::new());
    let school = School {
        body_gate: Some(gate.clone()),
        ..School::default()
    };
    let harness = open_feed_notice(cx, &school).await;
    harness
        .until(cx, |window, _| {
            shown(window, "학교 사이트에서 본문을 가져오는 중입니다…")
                && focused(window.find("reader-title"))
                && school.requested(BODY)
        })
        .await;
    harness.read(cx, |window, _| {
        assert_summary(window);
        let status = window.find("reader-body-loading");
        assert_eq!(status.role(), Some(Role::Status));
        assert_eq!(
            status.label(),
            Some("학교 사이트에서 본문을 가져오는 중입니다…")
        );
    });
    school.assert_requests(&[ROBOTS, BODY]);
    gate.notify_one();
    expect_full_body(&harness, cx).await;
    harness.read(cx, |window, _| {
        assert!(focused(window.find("reader-title")));
        assert!(!shown(window, REVISED));
    });
    school.assert_requests(&[ROBOTS, BODY]);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_failed_feed_body_keeps_the_summary_and_can_be_retried(cx: &mut TestAppContext) {
    let school = School {
        fail_first_body: true,
        ..School::default()
    };
    let harness = open_feed_notice(cx, &school).await;
    reader_button(&harness, cx, "다시 시도").await;
    harness.read(cx, |window, cx| {
        assert_summary(window);
        let alert = window.find("reader-body-error");
        assert_eq!(alert.role(), Some(Role::Alert));
        assert_eq!(
            alert.label(),
            Some("본문을 가져오지 못했습니다. 학교 서버에 연결하지 못했습니다.")
        );
        let retry = window.find_by_label("다시 시도");
        assert_eq!(retry.role(), Some(Role::Button));
        click_on(window, &retry, cx);
    });
    expect_full_body(&harness, cx).await;
    school.assert_requests(&[ROBOTS, BODY, BODY]);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_revised_feed_body_is_labeled(cx: &mut TestAppContext) {
    let school = School {
        revised: true,
        ..School::default()
    };
    let harness = open_feed_notice(cx, &school).await;
    expect_full_body(&harness, cx).await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label(REVISED).role(), Some(Role::Note));
    });
    school.assert_requests(&[ROBOTS, BODY]);
    harness.finish(cx).await;
}

fn resource_has_status(window: &mut Window, filename: &str, status: &str) -> bool {
    let prefix = format!("{filename}, {status} · ");
    window
        .find_all_by_role(Role::ListItem)
        .iter()
        .any(|row| row.label().is_some_and(|label| label.starts_with(&prefix)))
}

#[gpui_kit::test]
async fn a_feed_notice_stores_its_image_and_attachment_after_its_body(cx: &mut TestAppContext) {
    let gate = Arc::new(Notify::new());
    let school = School {
        image_gate: Some(gate.clone()),
        files: true,
        ..School::default()
    };
    let harness = open_feed_notice(cx, &school).await;
    expect_full_body(&harness, cx).await;
    harness
        .until(cx, |window, _| {
            window.try_find("reader-files-loading").is_some() && school.requested(IMAGE)
        })
        .await;
    harness.read(cx, |window, _| {
        let status = window.find("reader-files-loading");
        assert_eq!(status.role(), Some(Role::Status));
        assert_eq!(
            status.label(),
            Some("학교 사이트에서 이미지와 첨부 파일을 내려받는 중입니다…")
        );
        assert!(!shown(window, IMAGE_RETRY));
        assert_eq!(window.find_by_label(PDF_RETRY).disabled(), Some(true));
    });
    school.assert_requests(&[ROBOTS, BODY, PDF, IMAGE]);
    gate.notify_one();
    harness
        .until(cx, |window, _| shown(window, "안내 이미지"))
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            window.find_by_label("안내 이미지").role(),
            Some(Role::Image)
        );
        assert!(!resource_has_status(window, "reader-test.png", "내려받음"));
        assert!(window.find_all_by_role(Role::ListItem).iter().any(|row| row
            .label()
            .is_some_and(|label| label.starts_with("reader-test.pdf, "))));
        assert!(!shown(window, PDF_RETRY));
        assert!(window.try_find("reader-files-loading").is_none());
        assert_eq!(
            window.find_by_label("첨부 파일 설명").role(),
            Some(Role::Button)
        );
        assert!(focused(window.find("reader-title")));
    });
    school.assert_requests(&[ROBOTS, BODY, PDF, IMAGE]);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn failed_feed_files_show_the_error_and_leave_retry_available(cx: &mut TestAppContext) {
    let school = School {
        files: true,
        fail_files: true,
        ..School::default()
    };
    let harness = open_feed_notice(cx, &school).await;
    expect_full_body(&harness, cx).await;
    harness
        .until(cx, |window, _| {
            window.try_find("reader-files-error").is_some()
                && resource_has_status(window, "reader-test.pdf", "내려받기 실패")
        })
        .await;
    harness.read(cx, |window, _| {
        let alert = window.find("reader-files-error");
        assert_eq!(alert.role(), Some(Role::Alert));
        assert_eq!(
            alert.label(),
            Some(format!("자료를 내려받지 못했습니다. {RATE_LIMITED}").as_str())
        );
        assert_eq!(window.find_by_label(PDF_RETRY).role(), Some(Role::Button));
        assert!(enabled(window, PDF_RETRY));
        assert!(!shown(window, IMAGE_RETRY));
    });
    school.assert_requests(&[ROBOTS, BODY, PDF, IMAGE]);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_double_clicked_retry_starts_one_download(cx: &mut TestAppContext) {
    let school = School {
        files: true,
        fail_files: true,
        ..School::default()
    };
    let harness = open_feed_notice(cx, &school).await;
    expect_full_body(&harness, cx).await;
    harness
        .until(cx, |window, _| {
            resource_has_status(window, "reader-test.pdf", "내려받기 실패")
                && enabled(window, PDF_RETRY)
        })
        .await;
    // Both clicks land before the window draws again.
    harness.read(cx, |window, cx| {
        let retry = window.find_by_label(PDF_RETRY);
        click_on(window, &retry, cx);
        click_on(window, &retry, cx);
    });
    harness
        .until(cx, |window, _| {
            school.requests.lock().unwrap().len() >= 6 && enabled(window, PDF_RETRY)
        })
        .await;
    // Room for a second job to show up, had one started.
    std::thread::sleep(Duration::from_millis(300));
    harness.read(cx, |window, _| {
        assert!(window.try_find("reader-error").is_none());
    });
    school.assert_requests(&[ROBOTS, BODY, PDF, IMAGE, ROBOTS, PDF]);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_retry_shows_its_progress_on_its_own_row_only(cx: &mut TestAppContext) {
    const PDF_RETRYING: &str = "reader-test.pdf 자료 내려받는 중…";
    const IMAGE_RETRYING: &str = "reader-test.png 자료 내려받는 중…";
    let gate = Arc::new(Notify::new());
    let school = School {
        files: true,
        fail_files: true,
        retry_gate: Some(gate.clone()),
        ..School::default()
    };
    let harness = open_feed_notice(cx, &school).await;
    expect_full_body(&harness, cx).await;
    harness
        .until(cx, |window, _| {
            resource_has_status(window, "reader-test.pdf", "내려받기 실패")
                && enabled(window, PDF_RETRY)
        })
        .await;
    harness.read(cx, |window, cx| {
        let retry = window.find_by_label(PDF_RETRY);
        click_on(window, &retry, cx);
    });
    harness
        .until(cx, |window, _| {
            school.requests.lock().unwrap().len() >= 6 && shown(window, PDF_RETRYING)
        })
        .await;
    harness.read(cx, |window, _| {
        // One job runs at a time, so the other row waits without claiming it.
        assert_eq!(window.find_by_label(PDF_RETRYING).disabled(), Some(true));
        assert!(!shown(window, IMAGE_RETRY));
        assert!(!shown(window, IMAGE_RETRYING));
        assert!(!shown(window, PDF_RETRY));
    });
    school.assert_requests(&[ROBOTS, BODY, PDF, IMAGE, ROBOTS, PDF]);
    // The retry fails too, and its row goes back to 다시 내려받기.
    gate.notify_one();
    harness
        .until(cx, |window, _| {
            enabled(window, PDF_RETRY) && !shown(window, IMAGE_RETRY)
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(!shown(window, PDF_RETRYING));
        assert!(!shown(window, IMAGE_RETRYING));
        assert!(resource_has_status(
            window,
            "reader-test.pdf",
            "내려받기 실패"
        ));
    });
    school.assert_requests(&[ROBOTS, BODY, PDF, IMAGE, ROBOTS, PDF]);
    harness.finish(cx).await;
}

// The file fetch rereads the open version when it ends; an earlier version
// picked in 수정 기록 while that reread's answer is on its way stays open.
#[gpui_kit::test]
async fn a_version_picked_while_the_files_download_stays_open(cx: &mut TestAppContext) {
    let gate = Arc::new(Notify::new());
    let school = School {
        image_gate: Some(gate.clone()),
        files: true,
        ..School::default()
    };
    // Two summaries of the notice make two versions; the body fills the
    // latest in place.
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            seed: Some(&|store, board| {
                let config = main_board(board).expect("a main-site board").config;
                school.board_config.set(config).expect("one feed notice");
                store.feed_notice_for_test(board, "551637", FEED_TITLE, "기숙사 안내", false)?;
                store
                    .feed_notice_for_test(board, "551637", FEED_TITLE, FEED_EXCERPT, false)
                    .map(drop)
            }),
            network: Some(school.network()),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == [FEED_TITLE])
        .await;
    open_row(&harness, cx, FEED_TITLE).await;
    expect_full_body(&harness, cx).await;
    harness
        .until(cx, |window, _| {
            window.try_find("reader-files-loading").is_some() && school.requested(IMAGE)
        })
        .await;
    let id = harness
        .core(async |app| Ok(app.archive().query(ArchiveQuery::default()).await?.items[0].id));
    let latest = harness.core(async |app| app.archive().document(id, None).await);
    assert_eq!(latest.revisions.len(), 2);
    let earlier = latest.revisions[1].id;
    // Let the fetch end in core before the window sees its answer, so that
    // answer arrives while the earlier version is still loading.
    gate.notify_one();
    let deadline = Instant::now() + WAIT;
    while harness
        .core(async |app| app.archive().document(id, None).await)
        .resources
        .iter()
        .any(|resource| resource.status == "pending")
    {
        assert!(Instant::now() < deadline, "the files were not stored");
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(200));
    let view = harness.view.upgrade().expect("the main window is open");
    cx.update(|cx| {
        let reader = view.read(cx).reader_for_test().expect("the reader is open");
        reader.update(cx, |reader, cx| reader.open_revision_for_test(earlier, cx));
    });
    drop(view);
    harness
        .until(cx, |window, _| {
            window.try_find("reader-loading").is_none()
                && window.try_find("reader-files-loading").is_none()
                && window.try_find("reader-title").is_some()
        })
        .await;
    harness.read(cx, |window, _| assert_summary(window));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn reader_interest_controls_follow_recommendations_extension(cx: &mut TestAppContext) {
    for on in [false, true] {
        let extensions = if on {
            &[extensions::NOTICES, extensions::RECOMMENDATIONS][..]
        } else {
            &[extensions::NOTICES][..]
        };
        let harness = Harness::open(
            cx,
            Start {
                page: Page::Inbox,
                extensions,
                notices: &NOTICES,
                ..Start::default()
            },
        )
        .await;
        open_row(&harness, cx, NOTICES[0]).await;
        harness.read(cx, |window, _| {
            assert_eq!(window.try_find("reader-interest").is_some(), on);
            if on {
                assert!(shown(window, "이 공지에 관심이 있나요?"));
            }
            assert!(window.try_find("reader-local-status").is_none());
            assert!(window.try_find("reader-collected").is_none());
            assert!(window.try_find("reader-kept").is_none());
        });
        harness.finish(cx).await;
    }
}

#[gpui_kit::test]
async fn an_inline_image_only_download_shows_progress_without_an_attachment_section(
    cx: &mut TestAppContext,
) {
    let gate = Arc::new(Notify::new());
    let school = School {
        files: true,
        image_only: true,
        image_gate: Some(gate.clone()),
        ..School::default()
    };
    let harness = open_feed_notice(cx, &school).await;
    harness
        .until(cx, |window, _| {
            window.try_find("reader-files-loading").is_some() && school.requested(IMAGE)
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find_by_label("첨부 파일 설명").is_none());
        assert!(!shown(window, IMAGE_RETRY));
    });
    gate.notify_one();
    harness
        .until(cx, |window, _| {
            shown(window, "안내 이미지") && window.try_find("reader-files-loading").is_none()
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find_by_label("첨부 파일 설명").is_none())
    });
    harness.finish(cx).await;
}
