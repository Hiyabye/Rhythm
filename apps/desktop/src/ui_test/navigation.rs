//! Opening the main window, the keyboard's way through the skip link and
//! the sidebar, and pages that leave with their extension.

use super::*;

#[gpui_kit::test]
async fn show_requests_before_the_build_open_one_main_window(cx: &mut TestAppContext) {
    let mut harness = Harness::open(cx, Start::default()).await;
    // A Dock click and a tray click in the same turn: GPUI builds a window
    // only on a later turn, so the second request must join the first.
    let windows = harness
        .reopen_with(cx, |cx| {
            window::show_main(cx);
            window::show_main(cx);
        })
        .await;
    assert_eq!(windows, [harness.window]);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_show_request_gives_focus_to_a_main_window_opening_without_it(cx: &mut TestAppContext) {
    let mut harness = Harness::open(cx, Start::default()).await;
    // The test platform ignores `WindowOptions::focus`, and `App::activate`
    // does nothing there, so only an explicit `activate_window` makes a
    // window the active one. A login launch alone does not.
    let windows = harness.reopen_with(cx, window::reveal_main).await;
    assert_eq!(windows, [harness.window]);
    assert_ne!(cx.update(|cx| cx.active_window()), Some(harness.window));

    let windows = harness
        .reopen_with(cx, |cx| {
            window::reveal_main(cx);
            window::show_main(cx);
        })
        .await;
    assert_eq!(windows, [harness.window]);
    assert_eq!(cx.update(|cx| cx.active_window()), Some(harness.window));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_first_tab_reaches_the_skip_link_and_enter_moves_into_the_page(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Today,
            extensions: &[],
            notices: &[],
            ..Start::default()
        },
    )
    .await;
    harness.read(cx, |window, _| {
        let link = window.find("skip-link");
        assert_eq!(link.label(), Some("본문으로 건너뛰기"));
        assert_eq!(link.focused(), Some(false));
        // Out of sight until it has focus.
        assert!(!link.visible());
    });
    harness.press(cx, "tab");
    harness.read(cx, |window, _| {
        let link = window.find("skip-link");
        assert!(focused(link.clone()));
        assert!(link.visible());
    });
    harness.press(cx, "enter");
    harness.read(cx, |window, _| {
        assert!(focused(window.find("page")));
        assert!(!focused(window.find("skip-link")));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_sidebar_is_one_tab_stop_walked_with_the_arrow_keys(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Today,
            extensions: &[extensions::SEARCH, extensions::SAVED, extensions::CALENDAR],
            notices: &[],
            ..Start::default()
        },
    )
    .await;
    // The skip link, the 검색 field, then the current page's entry only.
    harness.press(cx, "tab");
    harness.press(cx, "tab");
    harness.read(cx, |window, cx| {
        assert!(sidebar_search_focused(&harness, window, cx))
    });
    harness.press(cx, "tab");
    harness.read(cx, |window, _| assert!(focused(entry(window, "오늘"))));
    harness.press(cx, "tab");
    harness.read(cx, |window, _| {
        for label in ["오늘", "보관함", "캘린더", "설정"] {
            assert!(!focused(entry(window, label)), "Tab left {label} out");
        }
    });
    harness.press(cx, "shift-tab");
    harness.read(cx, |window, _| assert!(focused(entry(window, "오늘"))));
    // ↑/↓ walk the entries in order and stop at the ends; Home and End jump.
    let order = ["오늘", "보관함", "캘린더", "설정"];
    for label in &order[1..] {
        harness.press(cx, "down");
        harness.read(cx, |window, _| {
            assert!(focused(entry(window, label)), "↓ reaches {label}")
        });
    }
    harness.press(cx, "down");
    harness.read(cx, |window, _| assert!(focused(entry(window, "설정"))));
    harness.press(cx, "home");
    harness.read(cx, |window, _| assert!(focused(entry(window, "오늘"))));
    harness.press(cx, "up");
    harness.read(cx, |window, _| assert!(focused(entry(window, "오늘"))));
    harness.press(cx, "end");
    harness.read(cx, |window, _| assert!(focused(entry(window, "설정"))));
    harness.press(cx, "up");
    harness.read(cx, |window, _| assert!(focused(entry(window, "캘린더"))));
    // The tab stop moved with focus: Tab leaves and Shift-Tab comes back to
    // 캘린더, and the page has not changed.
    harness.press(cx, "tab");
    harness.press(cx, "shift-tab");
    harness.read(cx, |window, _| {
        assert!(focused(entry(window, "캘린더")));
        assert_eq!(title(window).as_deref(), Some("오늘"));
    });
    harness.press(cx, "shift-tab");
    harness.press(cx, "shift-tab");
    harness.read(cx, |window, _| assert!(focused(window.find("skip-link"))));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_open_page_s_entry_is_marked_current(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Bookmark,
            extensions: &[extensions::SAVED],
            notices: &[],
            ..Start::default()
        },
    )
    .await;
    harness.read(cx, |window, _| {
        let saved = entry(window, "보관함");
        assert_eq!(saved.description(), Some(a11y::CURRENT));
        assert_eq!(saved.selected(), Some(true));
        let today = entry(window, "오늘");
        assert_eq!(today.description(), None);
        assert_eq!(today.selected(), Some(false));
        assert_eq!(title(window).as_deref(), Some("보관함"));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn return_on_a_sidebar_entry_opens_its_page_with_focus_on_the_page(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Today,
            extensions: &[extensions::SAVED, extensions::CALENDAR],
            notices: &[],
            ..Start::default()
        },
    )
    .await;
    // The skip link, then 오늘; ↓ to 보관함.
    harness.press(cx, "tab");
    harness.press(cx, "tab");
    harness.press(cx, "down");
    harness.read(cx, |window, _| assert!(focused(entry(window, "보관함"))));
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("보관함"))
        .await;
    harness.read(cx, |window, _| {
        assert!(focused(window.find("page")));
        assert_eq!(entry(window, "보관함").description(), Some(a11y::CURRENT));
        assert_eq!(entry(window, "오늘").description(), None);
    });
    // The tab stop is now the open page's entry.
    harness.press(cx, "shift-tab");
    harness.read(cx, |window, _| assert!(focused(entry(window, "보관함"))));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_click_on_a_sidebar_entry_opens_its_page(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Today,
            extensions: &[extensions::CALENDAR],
            notices: &[],
            ..Start::default()
        },
    )
    .await;
    harness.read(cx, |window, cx| {
        let id = entry(window, "캘린더").path().last().cloned().unwrap();
        window.within("sidebar").click(id, cx);
    });
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("캘린더"))
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(entry(window, "캘린더").description(), Some(a11y::CURRENT));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_page_leaves_the_sidebar_with_its_extension_and_comes_back(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Today,
            extensions: &[extensions::CALENDAR],
            notices: &[],
            ..Start::default()
        },
    )
    .await;
    harness.read(cx, |window, _| {
        assert!(window
            .within("sidebar")
            .try_find_by_label("캘린더")
            .is_some());
    });
    for enabled in [false, true] {
        harness.core(async |app| {
            app.settings()
                .set_extension(extensions::CALENDAR, enabled)
                .await
        });
        harness.reload(cx);
        harness
            .until(cx, |window, _| {
                window
                    .within("sidebar")
                    .try_find_by_label("캘린더")
                    .is_some()
                    == enabled
            })
            .await;
    }
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn an_extension_turned_off_on_its_page_leaves_it_for_today(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Calendar,
            extensions: &[extensions::CALENDAR],
            notices: &[],
            ..Start::default()
        },
    )
    .await;
    harness.read(cx, |window, _| {
        assert_eq!(title(window).as_deref(), Some("캘린더"))
    });
    harness.core(async |app| {
        app.settings()
            .set_extension(extensions::CALENDAR, false)
            .await
    });
    harness.reload(cx);
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("오늘"))
        .await;
    harness.read(cx, |window, _| {
        assert!(focused(window.find("page")));
        assert_eq!(entry(window, "오늘").description(), Some(a11y::CURRENT));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_digest_click_opens_received_notices_with_only_unread_notices_on(
    cx: &mut TestAppContext,
) {
    use rhythm_core::{proactive::NotificationActivation, shell::Event};

    fn seed_read(store: &Store, board: &str) -> Result<(), String> {
        let (id, _) = store.upsert_article(board, &notice(1, "읽은 공지"), false)?;
        store.set_document_state(id, Some(true), None)
    }

    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            notices: &["새 공지"],
            seed: Some(&seed_read),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            row_titles(window) == ["새 공지", "읽은 공지"]
        })
        .await;
    harness.read(cx, |window, cx| open_page(window, "오늘", cx));
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("오늘"))
        .await;

    let activation = NotificationActivation {
        event_id: 4,
        document_id: 1,
        revision_id: 1,
        attempt_count: 1,
        event_ids: vec![4, 5],
        event_attempts: vec![(4, 1), (5, 1)],
    };
    cx.update(|cx| window::apply_event(Event::NoticeClicked(activation), cx));
    harness
        .until(cx, |window, _| {
            title(window).as_deref() == Some("받은 소식") && row_titles(window) == ["새 공지"]
        })
        .await;
    // The unread toggle is on: turning it off brings the read notice back.
    harness.read(cx, |window, cx| click(window, "읽지 않음", cx));
    harness
        .until(cx, |window, _| {
            row_titles(window) == ["새 공지", "읽은 공지"]
        })
        .await;
    harness.finish(cx).await;
}
