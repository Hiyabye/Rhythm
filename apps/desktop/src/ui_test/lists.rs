//! The list pages (#353): paging, search, the empty states and the feed
//! banner.

use super::*;
use crate::{archive::ListEvent, nav::Link};
use gpui_kit::{point, px, ScrollDelta};
use rhythm_core::{archive::model::SourceDefinition, storage::feed::FeedResult};
use std::{cell::RefCell, rc::Rc};

/// `count` notice titles, newest first.
fn titles(count: usize) -> Vec<String> {
    (1..=count).map(|n| format!("학사 공지 {n:02}")).collect()
}

/// Scrolls 다음 into view below a full page and clicks it once it can be
/// pressed.
async fn next_page(harness: &Harness, cx: &mut TestAppContext) {
    harness.read(cx, |window, cx| {
        window.scroll("page", ScrollDelta::Pixels(point(px(0.), px(-5000.))), cx)
    });
    harness
        .until(cx, |window, _| {
            // Disabled while the list reads its rows.
            window
                .try_find("page-next")
                .is_some_and(|next| next.visible() && next.disabled() != Some(true))
        })
        .await;
    harness.read(cx, |window, cx| window.click("page-next", cx));
}

fn range(window: &mut Window) -> Option<String> {
    window
        .try_find("page-range")
        .and_then(|range| range.value().map(str::to_owned))
}

fn heading_label(window: &mut Window) -> Option<String> {
    list_heading(window).and_then(|heading| heading.label().map(str::to_owned))
}

/// The empty state's title (`empty-title`, an `h3`).
fn empty_title(window: &mut Window) -> Option<String> {
    window
        .try_find("empty-title")
        .and_then(|title| title.label().map(str::to_owned))
}

/// The feed banner's name, when it shows.
fn banner(window: &mut Window) -> Option<String> {
    window
        .try_find("feed-banner")
        .and_then(|banner| banner.label().map(str::to_owned))
}

#[gpui_kit::test]
async fn next_and_previous_page_through_and_focus_lands_on_the_heading(cx: &mut TestAppContext) {
    let titles = titles(35);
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
        .until(cx, |window, _| {
            range(window).as_deref() == Some("1–30 / 35")
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(row_titles(window), titles[..30]);
        assert_eq!(heading_label(window).as_deref(), Some("받은 공지 35"));
        assert_eq!(window.find("page-previous").disabled(), Some(true));
    });
    // 다음 is the window's last tab stop; Return activates it.
    harness.press(cx, "shift-tab");
    harness.read(cx, |window, _| assert!(focused(window.find("page-next"))));
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| row_titles(window) == titles[30..])
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(range(window).as_deref(), Some("31–35 / 35"));
        // The rows changed under the button: focus is on the list heading.
        assert!(focused(list_heading(window).expect("the list heading")));
        assert_eq!(window.find("page-next").disabled(), Some(true));
    });
    harness.read(cx, |window, cx| window.click("page-previous", cx));
    harness
        .until(cx, |window, _| row_titles(window) == titles[..30])
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(range(window).as_deref(), Some("1–30 / 35"));
    });
    harness.finish(cx).await;
}

/// Opens 받은 소식 on 61 notices and goes to their third page, which holds
/// the 61st alone: a fall-back to the last page with rows (the second)
/// then differs from a reset to the first.
async fn third_of_61(cx: &mut TestAppContext, titles: &[String], unread_only: bool) -> Harness {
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
        .until(cx, |window, _| {
            range(window).as_deref() == Some("1–30 / 61")
        })
        .await;
    if unread_only {
        harness.read(cx, |window, cx| click(window, "읽지 않음", cx));
    }
    next_page(&harness, cx).await;
    harness
        .until(cx, |window, _| row_titles(window) == titles[30..60])
        .await;
    next_page(&harness, cx).await;
    harness
        .until(cx, |window, _| row_titles(window) == titles[60..])
        .await;
    harness
}

#[gpui_kit::test]
async fn the_last_page_falls_back_when_its_rows_go_to_the_trash(cx: &mut TestAppContext) {
    let titles = titles(61);
    let harness = third_of_61(cx, &titles, false).await;
    let last = &titles[60];
    harness.read(cx, |window, cx| {
        click(window, &format!("{last} 휴지통으로 이동"), cx)
    });
    // Not an empty third page, nor the first: the last page with rows.
    harness
        .until(cx, |window, _| {
            range(window).as_deref() == Some("31–60 / 60")
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(row_titles(window), titles[30..60]);
        assert_eq!(empty_title(window), None);
        assert!(window.try_find("reader-back").is_none());
    });
    harness.read(cx, |window, cx| open_page(window, "휴지통", cx));
    harness
        .until(cx, |window, _| row_titles(window) == titles[60..])
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_last_unread_page_falls_back_once_its_notice_is_read(cx: &mut TestAppContext) {
    let titles = titles(61);
    let harness = third_of_61(cx, &titles, true).await;
    // Opening the notice marks it read, which the unread filter leaves out.
    let last = titles[60].clone();
    harness.read(cx, |window, cx| {
        let target = row(window, &last);
        click_on(window, &target, cx);
    });
    harness
        .until(cx, |window, _| {
            window.try_find_by_label("읽지 않음으로 표시").is_some()
        })
        .await;
    harness.press(cx, "escape");
    harness
        .until(cx, |window, _| {
            range(window).as_deref() == Some("31–60 / 60")
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(row_titles(window), titles[30..60])
    });
    harness.finish(cx).await;
}

const SEARCHED: [&str; 3] = [
    "장학금 신청 안내",
    "수강신청 일정 공지",
    "중앙도서관 휴관 안내",
];

/// Replaces the search field's text with `query` and submits it.
fn search(harness: &Harness, cx: &mut TestAppContext, query: &str) {
    harness.read(cx, |window, cx| {
        click(window, "받은 공지 검색", cx);
        window.press("secondary-a", cx);
        window.press("backspace", cx);
        if !query.is_empty() {
            window.input(query, cx);
        }
        window.press("enter", cx);
    });
}

const BOARD_LINK_NOTICE: &str = "게시판으로 이동하는 공지";

async fn open_board_link_search(cx: &mut TestAppContext) -> (Harness, SourceDefinition) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Search,
            extensions: &[extensions::NOTICES, extensions::SEARCH],
            notices: &[BOARD_LINK_NOTICE],
            ..Start::default()
        },
    )
    .await;
    let board = subscribed_board(&harness);
    (harness, board)
}

pub(super) fn subscribed_board(harness: &Harness) -> SourceDefinition {
    harness.core(async |app| {
        app.archive()
            .sources()
            .await?
            .into_iter()
            .find(|source| source.subscribed)
            .map(|source| source.definition)
            .ok_or_else(|| "the seeded board is subscribed".to_owned())
    })
}

pub(super) fn board_link_label(board: &SourceDefinition) -> String {
    let organization = crate::archive::organization_label(&board.organization);
    format!("{organization} · {}", board.name)
}

async fn wait_for_board_link(harness: &Harness, cx: &mut TestAppContext, label: &str) {
    harness
        .until(cx, |window, _| {
            window
                .within("page")
                .find_all_by_role(Role::Link)
                .iter()
                .any(|link| link.label() == Some(label))
        })
        .await;
    harness.settle_motion(cx);
}

async fn assert_board_opened(harness: &Harness, cx: &mut TestAppContext, name: &str) {
    harness
        .until(cx, |window, _| {
            title(window).as_deref() == Some(name) && row_titles(window) == [BOARD_LINK_NOTICE]
        })
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        assert!(window.try_find("reader-title").is_none());
        assert!(window.within("page").try_find_by_label("게시판").is_none());
        assert_eq!(
            row(window, BOARD_LINK_NOTICE).label(),
            Some("게시판으로 이동하는 공지 읽지 않음")
        );
        assert!(
            window
                .within("page")
                .find_all_by_role(Role::Link)
                .is_empty(),
            "the board is plain text on its own list"
        );
    });
}

#[gpui_kit::test]
async fn a_row_source_click_opens_its_board_without_opening_the_reader(cx: &mut TestAppContext) {
    let (harness, board) = open_board_link_search(cx).await;
    let source_label = board_link_label(&board);
    wait_for_board_link(&harness, cx, &source_label).await;
    harness.core(async |app| app.archive().subscribe(&board.id, false).await);
    harness.reload(cx);
    harness
        .until(cx, |window, _| {
            row_titles(window) == [BOARD_LINK_NOTICE]
                && window
                    .within("page")
                    .find_all_by_role(Role::Link)
                    .is_empty()
        })
        .await;
    harness.core(async |app| app.archive().subscribe(&board.id, true).await);
    harness.reload(cx);
    wait_for_board_link(&harness, cx, &source_label).await;
    let events = Rc::new(RefCell::new(Vec::new()));
    // Navigation drops the window's list subscription. Keep the list alive
    // so this observer also sees any row event queued by the same click.
    let (outgoing_list, subscription) = cx.update(|cx| {
        let outgoing_list = harness
            .view
            .upgrade()
            .expect("the main window is open")
            .read(cx)
            .archive_list()
            .expect("the search list is open")
            .clone();
        let events = events.clone();
        let subscription = cx.subscribe(&outgoing_list, move |_, event, _| {
            events.borrow_mut().push(match event {
                ListEvent::Link(link) => Ok(link.clone()),
                ListEvent::Open(id) => Err(format!("opened notice {id}")),
                _ => Err("unexpected list event".to_owned()),
            });
        });
        (outgoing_list, subscription)
    });
    harness.read(cx, |window, cx| {
        let notice = row(window, BOARD_LINK_NOTICE);
        assert_eq!(notice.label(), Some("게시판으로 이동하는 공지 읽지 않음"));
        let published = crate::clock::archive_date(Some("2026-11-20"), None);
        // No query, so no snippet.
        let description = format!("{source_label} · {published} · 학사");
        assert_eq!(notice.description(), Some(description.as_str()));
        let link = window.within("page").find_by_label(&source_label);
        assert_eq!(link.role(), Some(Role::Link));
        click_on(window, &link, cx);
    });
    assert_board_opened(&harness, cx, &board.name).await;
    assert_eq!(*events.borrow(), [Ok(Link::Board(board.id))]);
    drop((outgoing_list, subscription));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn releasing_a_row_source_press_elsewhere_in_the_row_keeps_the_notice_closed(
    cx: &mut TestAppContext,
) {
    let (harness, board) = open_board_link_search(cx).await;
    let source_label = board_link_label(&board);
    wait_for_board_link(&harness, cx, &source_label).await;
    harness.read(cx, |window, cx| {
        let notice = row(window, BOARD_LINK_NOTICE);
        let link = window.within("page").find_by_label(&source_label);
        let press = link.bounds().center();
        let release = point(press.x, notice.bounds().top() + px(4.));
        assert!(notice.bounds().contains(&release));
        assert!(!link.bounds().contains(&release));
        window.pointer_move(press, None, cx);
        window.pointer_down(press, MouseButton::Left, cx);
        window.pointer_move(release, Some(MouseButton::Left), cx);
        window.pointer_up(release, MouseButton::Left, cx);
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        assert!(window.try_find("reader-title").is_none());
        assert_eq!(
            row(window, BOARD_LINK_NOTICE).label(),
            Some("게시판으로 이동하는 공지 읽지 않음")
        );
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn tab_reaches_the_row_source_separately_and_enter_opens_its_board(cx: &mut TestAppContext) {
    let (harness, board) = open_board_link_search(cx).await;
    let source_label = board_link_label(&board);
    wait_for_board_link(&harness, cx, &source_label).await;
    harness.press(cx, "tab");
    harness.press(cx, "enter");
    let mut presses = 0;
    while !harness.read(cx, |window, _| focused(row(window, BOARD_LINK_NOTICE))) {
        presses += 1;
        assert!(presses <= 40, "Tab reaches the notice row");
        harness.press(cx, "tab");
    }
    harness.read(cx, |window, _| {
        assert!(!focused(window.within("page").find_by_label(&source_label)));
    });
    harness.press(cx, "tab");
    harness.read(cx, |window, _| {
        let link = window.within("page").find_by_label(&source_label);
        assert_eq!(link.role(), Some(Role::Link));
        assert!(focused(link));
    });
    harness.press(cx, "enter");
    assert_board_opened(&harness, cx, &board.name).await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_selected_archive_filter_names_its_clear_button_in_korean(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            notices: &SEARCHED,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| window.try_find("feed-sogang").is_some())
        .await;
    harness.read(cx, |window, cx| window.click("feed-sogang", cx));
    harness
        .until(cx, |window, _| window.try_find("clean").is_some())
        .await;
    harness.read(cx, |window, _| {
        let clear = window.find("clean");
        assert_eq!(clear.role(), Some(Role::Button));
        assert_eq!(clear.label(), Some("지우기"));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_search_lists_only_its_matches_and_clearing_it_lists_everything(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Search,
            extensions: &[extensions::NOTICES, extensions::SEARCH],
            notices: &SEARCHED,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == SEARCHED)
        .await;
    search(&harness, cx, "장학금");
    harness
        .until(cx, |window, _| {
            heading_label(window).as_deref() == Some("검색 결과 1")
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(row_titles(window), [SEARCHED[0]]);
    });
    search(&harness, cx, "");
    harness
        .until(cx, |window, _| {
            heading_label(window).as_deref() == Some("받은 공지 3")
        })
        .await;
    harness.read(cx, |window, _| assert_eq!(row_titles(window), SEARCHED));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_sort_select_names_the_order_the_search_page_lists_in(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Search,
            extensions: &[extensions::NOTICES, extensions::SEARCH],
            notices: &SEARCHED,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == SEARCHED)
        .await;
    let sort = |window: &mut Window| window.find_by_label("정렬").value().map(str::to_owned);
    // Relevance needs a query: without one the list is newest first.
    harness.read(cx, |window, _| {
        assert_eq!(sort(window).as_deref(), Some("게시일 최신순"))
    });
    search(&harness, cx, "안내");
    harness
        .until(cx, |window, _| {
            heading_label(window).as_deref() == Some("검색 결과 2")
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(sort(window).as_deref(), Some("관련도순"))
    });
    search(&harness, cx, "");
    harness
        .until(cx, |window, _| {
            heading_label(window).as_deref() == Some("받은 공지 3")
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(sort(window).as_deref(), Some("게시일 최신순"))
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_search_snippet_needs_a_query_and_collapses_its_whitespace(cx: &mut TestAppContext) {
    const TITLE: &str = "졸업프로젝트 최종 발표회 안내";
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Search,
            extensions: &[extensions::NOTICES, extensions::SEARCH],
            seed: Some(&|store, board| {
                let mut item = super::notice(0, TITLE);
                item.body_html =
                    "<p>1. 발표 일정</p><p>예선 발표: 12월 1일</p><p>3. 유의 사항</p>".into();
                item.body_text = "1. 발표 일정\n예선 발표: 12월 1일\n\n3. 유의 사항".into();
                store.upsert_article(board, &item, false).map(drop)
            }),
            ..Start::default()
        },
    )
    .await;
    let about = |window: &mut Window| {
        row(window, TITLE)
            .description()
            .unwrap_or_default()
            .to_owned()
    };
    harness
        .until(cx, |window, _| row_titles(window) == [TITLE])
        .await;
    // Nothing matched, so there is nothing for a snippet to show.
    harness.read(cx, |window, _| {
        let about = about(window);
        assert!(!about.contains("발표 일정"), "{about}");
    });
    search(&harness, cx, "발표");
    harness
        .until(cx, |window, _| {
            heading_label(window).as_deref() == Some("검색 결과 1")
        })
        .await;
    harness.read(cx, |window, _| {
        let about = about(window);
        assert!(
            about.ends_with("1. 발표 일정 예선 발표: 12월 1일 3. 유의 사항"),
            "{about}"
        );
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_search_without_matches_shows_the_filtered_empty_state(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Search,
            extensions: &[extensions::NOTICES, extensions::SEARCH],
            notices: &SEARCHED,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == SEARCHED)
        .await;
    search(&harness, cx, "등록금");
    harness
        .until(cx, |window, _| {
            empty_title(window).as_deref() == Some("조건에 맞는 공지가 없습니다")
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(rows(window).is_empty());
        assert_eq!(heading_label(window).as_deref(), Some("검색 결과 0"));
        // Searching asks for no source settings.
        assert!(window.try_find_by_label("게시판 설정 열기").is_none());
        // One word: nothing about every word having to occur.
        assert_eq!(
            empty_line(window).as_deref(),
            Some("검색어나 필터를 바꿔 보세요.")
        );
    });
    // Several words that found nothing: that is when every word must occur.
    search(&harness, cx, "장학금 등록금");
    harness
        .until(cx, |window, _| {
            empty_line(window).as_deref() == Some("띄어 쓴 검색어는 모두 포함된 공지만 찾습니다.")
        })
        .await;
    harness.read(cx, |window, cx| click(window, "필터 지우기", cx));
    harness
        .until(cx, |window, _| row_titles(window) == SEARCHED)
        .await;
    harness.read(cx, |window, _| {
        assert!(range(window).is_none());
        assert!(empty_title(window).is_none());
    });
    harness.finish(cx).await;
}

/// The empty state's line (`empty-text`).
fn empty_line(window: &mut Window) -> Option<String> {
    window
        .try_find("empty-text")
        .and_then(|line| line.label().or(line.value()).map(str::to_owned))
}

/// 검색 explains itself in the title's ⓘ (DESIGN.md's Title-Only Rule):
/// the field's placeholder says the query stays here, no standing note sits
/// under it, and its ✕ brings back the whole list.
#[gpui_kit::test]
async fn search_explains_itself_in_its_hint_and_its_field_clears(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Search,
            extensions: &[extensions::NOTICES, extensions::SEARCH],
            notices: &SEARCHED,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == SEARCHED)
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label("검색 설명").role(), Some(Role::Button));
        assert_eq!(
            window.find_by_label("받은 공지 검색").placeholder(),
            Some("제목과 본문에서 검색 · 이 기기 안에서만 찾습니다")
        );
        assert!(!window.find_all_by_role(Role::Label).iter().any(|node| node
            .value()
            .is_some_and(|text| text.contains("띄어 쓴 검색어"))));
        // Nothing to clear yet.
        assert!(!shown(window, "지우기"));
    });
    search(&harness, cx, "장학금");
    harness
        .until(cx, |window, _| row_titles(window) == SEARCHED[..1])
        .await;
    harness.read(cx, |window, cx| click(window, "지우기", cx));
    harness
        .until(cx, |window, _| row_titles(window) == SEARCHED)
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label("받은 공지 검색").value(), Some(""));
        assert!(!shown(window, "지우기"));
    });
    harness.finish(cx).await;
}

/// 기회 keeps one visible line, that its deadlines can be wrong; the rest is
/// the title's ⓘ.
#[gpui_kit::test]
async fn opportunities_keep_only_the_deadline_caveat_in_view(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Opportunities,
            extensions: &[extensions::NOTICES, extensions::AI],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| shown(window, "기회 설명"))
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label("기회 설명").role(), Some(Role::Button));
        let notes: Vec<String> = window
            .find_all_by_role(Role::Label)
            .iter()
            .filter_map(|node| node.value().map(str::to_owned))
            .collect();
        assert!(notes
            .iter()
            .any(|note| note == "마감은 본문에서 찾은 날짜라 틀릴 수 있으니 원문에서 확인하세요."));
        assert!(!notes.iter().any(|note| note.contains("AI가 공모전·대회")));
    });
    harness
        .until(cx, |window, _| {
            empty_title(window).as_deref() == Some("마감이 남은 기회가 없습니다")
        })
        .await;
    harness.read(cx, |window, cx| click(window, "마감 지난 공지도 보기", cx));
    harness
        .until(cx, |window, _| {
            empty_title(window).as_deref() == Some("기회로 분류된 공지가 없습니다")
        })
        .await;
    harness.read(cx, |window, cx| window.click("include-closed", cx));
    harness
        .until(cx, |window, _| window.try_find("show-closed").is_some())
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn each_empty_list_page_says_what_it_collects(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES, extensions::SEARCH, extensions::SAVED],
            ..Start::default()
        },
    )
    .await;
    // Each page with an explanation has it behind the title's ⓘ.
    let pages = [
        ("받은 소식", "아직 받은 공지가 없습니다", false),
        ("검색", "아직 받은 공지가 없습니다", true),
        ("보관함", "아직 저장한 공지가 없습니다", false),
        ("휴지통", "휴지통이 비어 있습니다", true),
    ];
    for (entry_label, empty, hint) in pages {
        harness.read(cx, |window, cx| match entry_label {
            // The sidebar's 검색 field opens it.
            "검색" => open_search(window, cx),
            _ => open_page(window, entry_label, cx),
        });
        harness
            .until(cx, |window, _| {
                title(window).as_deref() == Some(entry_label)
                    && empty_title(window).as_deref() == Some(empty)
            })
            .await;
        harness.read(cx, |window, _| {
            assert!(rows(window).is_empty(), "{entry_label} lists nothing");
            assert!(window.try_find("unread-only").is_none());
            assert!(window.try_find_by_label("말머리").is_none());
            assert_eq!(window.try_find("page-range").map(|_| ()), None);
            let name = format!("{entry_label} 설명");
            assert_eq!(shown(window, &name), hint, "{name}");
            if hint {
                assert_eq!(window.find_by_label(&name).role(), Some(Role::Button));
            }
            // No page note stands above the list.
            assert!(!window.find_all_by_role(Role::Label).iter().any(|node| node
                .value()
                .is_some_and(|text| text.contains("휴지통의 공지는"))));
        });
    }
    harness.finish(cx).await;
}

/// Opens `page` on an empty archive with `enabled` on, clicks the empty
/// state's `<pane> 설정 열기` and waits for the settings pane `pane` to take
/// focus.
async fn empty_list_opens_settings(
    cx: &mut TestAppContext,
    page: Page,
    enabled: &'static [&'static str],
    pane: &str,
) {
    let harness = Harness::open(
        cx,
        Start {
            page,
            extensions: enabled,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| empty_title(window).is_some())
        .await;
    let button = format!("{pane} 설정 열기");
    harness.read(cx, |window, cx| click(window, &button, cx));
    harness
        .until(cx, |window, _| {
            window
                .try_find("settings-pane-title")
                .is_some_and(|title| title.label() == Some(pane) && focused(title))
        })
        .await;
    harness.read(cx, |window, _| {
        // The pane's title is the page's heading.
        assert_eq!(title(window), None);
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn an_empty_inbox_leads_to_the_board_settings(cx: &mut TestAppContext) {
    empty_list_opens_settings(cx, Page::Inbox, &[extensions::NOTICES], "게시판").await;
}

#[gpui_kit::test]
async fn an_empty_search_without_notices_leads_to_the_extension_settings(cx: &mut TestAppContext) {
    empty_list_opens_settings(cx, Page::Search, &[extensions::SEARCH], "확장 기능").await;
}

#[gpui_kit::test]
async fn an_unreadable_feed_asks_for_an_app_update(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            notices: &["기존 공지"],
            seed: Some(&|store, _| store.feed_record(FeedResult::UpdateRequired, None)),
            ..Start::default()
        },
    )
    .await;
    // The banner and the rows come from separate reads; wait for both.
    harness
        .until(cx, |window, _| {
            banner(window).is_some() && !row_titles(window).is_empty()
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            banner(window).as_deref(),
            Some("새 공지를 받으려면 앱을 업데이트해 주세요. 받은 공지는 그대로 볼 수 있습니다.")
        );
        // The notices already received stay listed.
        assert_eq!(row_titles(window), ["기존 공지"]);
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn an_old_feed_seen_offline_says_how_old_the_notices_are(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            notices: &["기존 공지"],
            seed: Some(&|store, _| {
                store.feed_status_for_test("2026-11-01T00:00:00Z", FeedResult::Offline)
            }),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| banner(window).is_some())
        .await;
    harness.read(cx, |window, _| {
        let banner = banner(window).expect("the feed banner");
        let (title, detail) = banner.split_once(". ").expect("a title and a detail");
        assert!(title.ends_with(" 기준 공지입니다"), "{title}");
        assert_eq!(
            detail,
            "인터넷에 연결되지 않아 새 공지를 받지 못했습니다. 연결되면 자동으로 받습니다."
        );
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn an_old_feed_says_it_has_not_been_updated(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            notices: &["기존 공지"],
            seed: Some(&|store, _| {
                store.feed_status_for_test("2026-11-01T00:00:00Z", FeedResult::Ok)
            }),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| banner(window).is_some())
        .await;
    harness.read(cx, |window, _| {
        let banner = banner(window).expect("the feed banner");
        assert!(
            banner.ends_with(
                " 이후 새 공지가 들어오지 않았습니다. 받은 공지는 그대로 볼 수 있고, 새 공지가 생기면 자동으로 받습니다."
            ),
            "{banner}"
        );
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_fresh_feed_shows_no_banner(cx: &mut TestAppContext) {
    let now = jiff::Timestamp::now().to_string();
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            notices: &["기존 공지"],
            seed: Some(&|store, _| store.feed_status_for_test(&now, FeedResult::Ok)),
            ..Start::default()
        },
    )
    .await;
    // The feed status has reached the window with the counts it is read
    // with, and a fresh check leaves the sidebar's sync line hidden.
    harness
        .until(cx, |window, _| {
            entry(window, "받은 소식").description() == Some("현재 페이지, 읽지 않은 공지 1개")
                && window.try_find("sync-line").is_none()
                && row_titles(window) == ["기존 공지"]
        })
        .await;
    harness.read(cx, |window, _| assert_eq!(banner(window), None));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_turned_page_of_rows_enters_from_the_side_it_comes_from(cx: &mut TestAppContext) {
    let titles = titles(35);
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
    for (button, count, later) in [("다음", 5, true), ("이전", 30, false)] {
        harness.settle_motion(cx);
        harness.read(cx, |window, cx| click_in(window, "page", button, cx));
        harness
            .until(cx, |window, _| rows(window).len() == count)
            .await;
        let arriving = harness.read(cx, |window, _| rows(window)[0].bounds().origin.x);
        harness.settle_motion(cx);
        let resting = harness.read(cx, |window, _| rows(window)[0].bounds().origin.x);
        assert_ne!(arriving, resting, "{button}");
        assert_eq!(
            arriving > resting,
            later,
            "{button}: {arriving:?} then {resting:?}"
        );
    }
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_inbox_lists_one_named_row_per_notice(cx: &mut TestAppContext) {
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
        .until(cx, |window, _| rows(window).len() == NOTICES.len())
        .await;
    harness.read(cx, |window, _| {
        let labels: Vec<_> = rows(window)
            .iter()
            .map(|row| row.label().unwrap_or_default().to_owned())
            .collect();
        let expected: Vec<_> = NOTICES
            .iter()
            .map(|title| format!("{title} 읽지 않음"))
            .collect();
        assert_eq!(labels, expected);
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_row_opens_the_reader_and_escape_returns_focus_to_it(cx: &mut TestAppContext) {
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
        .until(cx, |window, _| rows(window).len() == NOTICES.len())
        .await;
    // Into the page, then Tab through the list's controls to its first row.
    harness.press(cx, "tab");
    harness.press(cx, "enter");
    let mut presses = 0;
    while !harness.read(cx, |window, _| {
        rows(window).iter().any(|row| focused(row.clone()))
    }) {
        presses += 1;
        assert!(presses <= 40, "Tab reaches a notice row");
        harness.press(cx, "tab");
    }
    let first = harness.read(cx, |window, _| {
        let rows = rows(window);
        assert!(focused(rows[0].clone()), "the first row is reached first");
        rows[0].path().to_vec()
    });
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            window
                .try_find("reader-title")
                .is_some_and(|title| title.label() == Some(NOTICES[0]))
        })
        .await;
    harness.read(cx, |window, _| {
        // The reader takes the page title's place.
        assert!(window.try_find("page-title").is_none());
        assert!(rows(window).is_empty());
    });
    // Opening marks the notice read; the reader shows it once stored.
    harness
        .until(cx, |window, _| {
            window.try_find_by_label("읽지 않음으로 표시").is_some()
        })
        .await;
    harness.press(cx, "escape");
    harness
        .until(cx, |window, _| {
            rows(window)
                .iter()
                .any(|row| row.path() == first.as_slice() && focused(row.clone()))
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("reader-title").is_none());
        let label = rows(window)[0].label().unwrap_or_default().to_owned();
        assert_eq!(label, format!("{} 읽음", NOTICES[0]));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn maintenance_waits_then_rereads_the_filtered_list(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            notices: &NOTICES[..1],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES[..1])
        .await;
    // Mark the only notice read, so a retry with a lost filter would show it.
    harness.read(cx, |window, cx| {
        let notice = row(window, NOTICES[0]);
        click_on(window, &notice, cx);
    });
    harness
        .until(cx, |window, _| shown(window, "읽지 않음으로 표시"))
        .await;
    harness.press(cx, "escape");
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES[..1])
        .await;
    let maintenance = harness.core(async |app| app.exclusive_maintenance().await);
    harness.read(cx, |window, cx| window.click("unread-only", cx));
    harness
        .until(cx, |window, _| {
            window.try_find("list-maintenance").is_some() || window.try_find("list-error").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("list-error").is_none());
        assert!(window.try_find("list-retry").is_none());
        let status = window.find("list-maintenance");
        assert_eq!(status.role(), Some(Role::Status));
        assert_eq!(
            status.label(),
            Some("백업·복원 또는 업데이트가 끝나면 다시 시도합니다.")
        );
    });
    drop(maintenance);
    harness
        .until(cx, |window, _| {
            empty_title(window).as_deref() == Some("읽지 않은 공지가 없습니다")
        })
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        assert!(window.try_find("list-maintenance").is_none());
        assert!(rows(window).is_empty());
        click(window, "필터 지우기", cx);
    });
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES[..1])
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn mark_all_read_covers_every_page_and_undoes_it(cx: &mut TestAppContext) {
    let titles = titles(35);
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
        .until(cx, |window, _| {
            range(window).as_deref() == Some("1–30 / 35")
        })
        .await;
    harness.read(cx, |window, cx| window.click("unread-only", cx));
    harness
        .until(cx, |window, _| {
            range(window).as_deref() == Some("1–30 / 35")
                && window.find("mark-all-read").disabled() != Some(true)
        })
        .await;
    harness.read(cx, |window, cx| click(window, "모두 읽음으로 표시", cx));
    harness
        .until(cx, |window, _| {
            row_titles(window).is_empty() && shown(window, "되돌리기")
        })
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| click(window, "되돌리기", cx));
    harness
        .until(cx, |window, _| {
            range(window).as_deref() == Some("1–30 / 35")
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn selected_read_and_undo_leave_other_rows_unread(cx: &mut TestAppContext) {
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
    harness.read(cx, |window, cx| window.click("unread-only", cx));
    harness
        .until(cx, |window, _| {
            row_titles(window) == NOTICES && window.find("mark-all-read").disabled() != Some(true)
        })
        .await;
    harness.read(cx, |window, cx| click(window, "선택", cx));
    harness.read(cx, |window, cx| {
        click(window, &format!("{} 선택", NOTICES[0]), cx)
    });
    harness.read(cx, |window, cx| window.click("bulk-read", cx));
    harness
        .until(cx, |window, _| {
            row_titles(window) == NOTICES[1..] && shown(window, "되돌리기")
        })
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| click(window, "되돌리기", cx));
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES)
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_unread_dot_clears_the_selection_checkbox(cx: &mut TestAppContext) {
    let id = Rc::new(std::cell::Cell::new(None));
    let remember = Rc::clone(&id);
    let seed = move |store: &Store, board: &str| {
        remember.set(store.document_id(board, "ui-test-0")?);
        Ok(())
    };
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            notices: &NOTICES,
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES)
        .await;
    harness.read(cx, |window, cx| click(window, "선택", cx));
    harness.settle_motion(cx);
    let id = id.get().expect("the first notice is stored");
    harness.read(cx, |window, _| {
        let title = window.find(("notice-title", id as u64)).bounds();
        let checkbox = window
            .find_by_label(&format!("{} 선택", NOTICES[0]))
            .bounds();
        // The unread dot sits 14 px left of the title text.
        let dot = gpui_kit::Bounds {
            origin: gpui_kit::point(title.left() - px(14.), title.top()),
            size: gpui_kit::size(px(7.), px(7.)),
        };
        assert!(
            checkbox.right() + px(6.) <= dot.left(),
            "the unread dot {dot:?} clears the selection checkbox {checkbox:?}"
        );
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn list_filters_survive_navigation(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Search,
            extensions: &[extensions::NOTICES, extensions::SEARCH],
            notices: &SEARCHED,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == SEARCHED)
        .await;
    search(&harness, cx, "장학금");
    harness
        .until(cx, |window, _| row_titles(window) == [SEARCHED[0]])
        .await;
    harness.read(cx, |window, cx| open_page(window, "받은 소식", cx));
    harness
        .until(cx, |window, _| row_titles(window) == SEARCHED)
        .await;
    // Open the page without submitting a new sidebar search.
    harness.read(cx, |window, cx| {
        let _ = window;
        let view = harness.view.upgrade().unwrap();
        view.update(cx, |view, cx| {
            view.navigate(Page::Search, String::new(), String::new(), cx)
        });
    });
    harness
        .until(cx, |window, _| row_titles(window) == [SEARCHED[0]])
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            window.find_by_label("받은 공지 검색").value(),
            Some("장학금")
        )
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn selected_read_clamps_the_last_unread_page(cx: &mut TestAppContext) {
    let titles = titles(61);
    let harness = third_of_61(cx, &titles, true).await;
    harness.read(cx, |window, cx| click(window, "선택", cx));
    harness.read(cx, |window, cx| {
        click(window, &format!("{} 선택", titles[60]), cx)
    });
    harness.read(cx, |window, cx| window.click("bulk-read", cx));
    harness
        .until(cx, |window, _| {
            range(window).as_deref() == Some("31–60 / 60")
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn reader_crosses_unread_page_boundary_and_returns_to_previous_notice(
    cx: &mut TestAppContext,
) {
    let titles = titles(35);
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
        .until(cx, |window, _| {
            range(window).as_deref() == Some("1–30 / 35")
        })
        .await;
    harness.read(cx, |window, cx| window.click("unread-only", cx));
    harness
        .until(cx, |window, _| {
            window.find("mark-all-read").disabled() != Some(true)
        })
        .await;
    harness.read(cx, |window, cx| {
        window.scroll("page", ScrollDelta::Pixels(point(px(0.), px(-5000.))), cx)
    });
    harness
        .until(cx, |window, _| row(window, &titles[29]).visible())
        .await;
    harness.read(cx, |window, cx| {
        let target = row(window, &titles[29]);
        click_on(window, &target, cx);
    });
    harness
        .until(cx, |window, _| {
            window
                .try_find("reader-next")
                .is_some_and(|button| button.disabled() != Some(true))
        })
        .await;
    harness.read(cx, |window, cx| window.click("reader-next", cx));
    harness
        .until(cx, |window, _| {
            window
                .try_find("reader-title")
                .is_some_and(|title| title.label() == Some(titles[30].as_str()))
        })
        .await;
    harness
        .until(cx, |window, _| {
            window.find("reader-previous").disabled() != Some(true)
        })
        .await;
    harness.read(cx, |window, cx| window.click("reader-previous", cx));
    harness
        .until(cx, |window, _| {
            window
                .try_find("reader-title")
                .is_some_and(|title| title.label() == Some(titles[29].as_str()))
        })
        .await;
    harness.press(cx, "escape");
    harness
        .until(cx, |window, _| window.try_find("reader-title").is_none())
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn reader_returns_focus_after_crossing_a_page(cx: &mut TestAppContext) {
    let titles = titles(35);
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
        .until(cx, |window, _| {
            range(window).as_deref() == Some("1–30 / 35")
        })
        .await;
    harness.read(cx, |window, cx| {
        window.scroll("page", ScrollDelta::Pixels(point(px(0.), px(-5000.))), cx)
    });
    harness
        .until(cx, |window, _| row(window, &titles[29]).visible())
        .await;
    harness.read(cx, |window, cx| {
        let target = row(window, &titles[29]);
        click_on(window, &target, cx);
    });
    harness
        .until(cx, |window, _| {
            window
                .try_find("reader-next")
                .is_some_and(|button| button.disabled() != Some(true))
        })
        .await;
    harness.read(cx, |window, cx| window.click("reader-next", cx));
    harness
        .until(cx, |window, _| {
            window
                .try_find("reader-title")
                .is_some_and(|title| title.label() == Some(titles[30].as_str()))
        })
        .await;
    harness.press(cx, "escape");
    harness
        .until(cx, |window, _| {
            range(window).as_deref() == Some("31–35 / 35")
                && try_row(window, &titles[30]).is_some_and(focused)
        })
        .await;
    harness.finish(cx).await;
}
