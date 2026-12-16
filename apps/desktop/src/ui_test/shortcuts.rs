//! The menu bar's and the keyboard's moves (#742 B7): ⌘, ⌘F, ⌘1…⌘9, ⌘[,
//! 정보 and 업데이트 확인…, and the 이동 menu following the sidebar.
//! `secondary` is ⌘ on macOS and Ctrl elsewhere.

use super::*;
use crate::menu::{About, CheckForUpdates, MenuPages, OpenSearch, ShowPage};

const NOTICES: [&str; 2] = ["2027학년도 1학기 수강신청 안내", "중앙도서관 휴관 안내"];

/// Whether 검색's query field has keyboard focus.
fn search_field_focused(harness: &Harness, window: &mut Window, cx: &mut App) -> bool {
    harness
        .view
        .upgrade()
        .and_then(|view| {
            view.read(cx)
                .archive_list()
                .map(|list| list.read(cx).search_focus(cx))
        })
        .is_some_and(|focus| focus.is_focused(window))
}

/// The pages 이동 was last built from.
fn menu_pages(cx: &mut TestAppContext) -> Vec<Page> {
    cx.update(|cx| cx.global::<MenuPages>().pages.clone())
}

/// The open settings pane's title, the settings page's only `h1`.
fn pane(window: &mut Window) -> Option<String> {
    window
        .try_find("settings-pane-title")
        .and_then(|title| title.label().map(str::to_owned))
}

#[gpui_kit::test]
async fn command_comma_opens_settings(cx: &mut TestAppContext) {
    let harness = Harness::open(cx, Start::default()).await;
    harness.press(cx, "secondary-,");
    harness.until(cx, |window, _| pane(window).is_some()).await;
    harness.read(cx, |window, _| {
        // The first visit in a run opens 일반 (#742 D7).
        assert_eq!(pane(window).as_deref(), Some("일반"));
        // The pane's title is the page's heading; 설정 has none of its own.
        assert_eq!(title(window), None);
        assert_eq!(entry(window, "설정").description(), Some(a11y::CURRENT));
        assert!(focused(window.find("page")));
    });
    harness.finish(cx).await;
}

/// #742 D7: 설정 and ⌘, reopen the pane shown last in this run, across a
/// window closed to the background too.
#[gpui_kit::test]
async fn settings_reopen_the_last_pane_of_the_run(cx: &mut TestAppContext) {
    let mut harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::NOTICES],
            ..Start::default()
        },
    )
    .await;
    harness.read(cx, |window, cx| open_page(window, "설정", cx));
    harness
        .until(cx, |window, _| pane(window).as_deref() == Some("일반"))
        .await;
    // A pane opened from the pane list.
    harness.read(cx, |window, cx| click_in(window, "page", "게시판", cx));
    harness
        .until(cx, |window, _| pane(window).as_deref() == Some("게시판"))
        .await;
    harness.read(cx, |window, cx| open_page(window, "오늘", cx));
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("오늘"))
        .await;
    harness.read(cx, |window, cx| open_page(window, "설정", cx));
    harness
        .until(cx, |window, _| pane(window).as_deref() == Some("게시판"))
        .await;
    // A pane opened from elsewhere counts too: 데이터 및 정보 from 정보.
    harness.read(cx, |window, cx| window.dispatch_action(Box::new(About), cx));
    harness
        .until(cx, |window, _| {
            pane(window).as_deref() == Some("데이터 및 정보")
        })
        .await;
    harness.read(cx, |window, cx| open_page(window, "오늘", cx));
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("오늘"))
        .await;
    // Kept in memory for the run, not by the window.
    harness.reopen(cx).await;
    harness.wait_for_snapshot(cx).await;
    harness.press(cx, "secondary-,");
    harness
        .until(cx, |window, _| {
            pane(window).as_deref() == Some("데이터 및 정보")
        })
        .await;
    harness.finish(cx).await;
}

/// A remembered pane whose extension went off gives way to 일반.
#[gpui_kit::test]
async fn settings_fall_back_to_general_when_the_last_pane_is_gone(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Ai),
            extensions: &[extensions::AI],
            ..Start::default()
        },
    )
    .await;
    harness.read(cx, |window, _| {
        assert_eq!(pane(window).as_deref(), Some("AI 분류"))
    });
    harness.read(cx, |window, cx| open_page(window, "오늘", cx));
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("오늘"))
        .await;
    harness.core(async |app| app.settings().set_extension(extensions::AI, false).await);
    harness.reload(cx);
    let view = harness.view.clone();
    harness
        .until(cx, move |_, cx| {
            view.upgrade()
                .is_some_and(|view| !view.read(cx).enabled().contains(&extensions::AI))
        })
        .await;
    harness.press(cx, "secondary-,");
    harness
        .until(cx, |window, _| pane(window).as_deref() == Some("일반"))
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn command_f_focuses_the_sidebar_search_field(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::SEARCH],
            ..Start::default()
        },
    )
    .await;
    harness.press(cx, "secondary-f");
    harness
        .until(cx, |window, cx| {
            sidebar_search_focused(&harness, window, cx)
        })
        .await;
    harness.read(cx, |window, _| {
        // Focus only: the page stays until the query is sent.
        assert_eq!(title(window).as_deref(), Some("오늘"))
    });
    // Return sends the query to 검색, whose own field takes it and focus;
    // the sidebar's field empties.
    harness.read(cx, |window, cx| {
        window.input("장학", cx);
        window.press("enter", cx);
    });
    harness
        .until(cx, |window, cx| {
            title(window).as_deref() == Some("검색") && search_field_focused(&harness, window, cx)
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label("받은 공지 검색").value(), Some("장학"));
        assert_eq!(entry(window, crate::window::SEARCH_FIELD).value(), Some(""));
    });
    // On 검색, ⌘F goes back to the sidebar's field and the query stays.
    harness.press(cx, "secondary-f");
    harness
        .until(cx, |window, cx| {
            sidebar_search_focused(&harness, window, cx)
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(title(window).as_deref(), Some("검색"));
        assert_eq!(window.find_by_label("받은 공지 검색").value(), Some("장학"));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn command_f_in_the_icon_column_opens_search_with_focus_in_its_field(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::SEARCH],
            ..Start::default()
        },
    )
    .await;
    cx.simulate_window_resize(
        harness.window,
        gpui_kit::size(gpui_kit::px(640.), gpui_kit::px(800.)),
    );
    harness.read(cx, |window, _| {
        // A magnifier entry stands in for the field.
        assert!(window.try_find_by_label("받은 공지 검색").is_none());
        assert_eq!(entry(window, "검색").role(), Some(Role::Button));
    });
    harness.press(cx, "secondary-f");
    harness
        .until(cx, |window, cx| {
            title(window).as_deref() == Some("검색") && search_field_focused(&harness, window, cx)
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(entry(window, "검색").description(), Some(a11y::CURRENT));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn command_f_does_nothing_without_search(cx: &mut TestAppContext) {
    let harness = Harness::open(cx, Start::default()).await;
    harness.press(cx, "secondary-f");
    harness.read(cx, |window, _| {
        assert_eq!(title(window).as_deref(), Some("오늘"))
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn command_numbers_open_the_sidebar_s_pages_in_order(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::SAVED, extensions::CALENDAR],
            ..Start::default()
        },
    )
    .await;
    // 오늘, 보관함, 캘린더.
    harness.press(cx, "secondary-2");
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("보관함"))
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(entry(window, "보관함").description(), Some(a11y::CURRENT));
        assert!(focused(window.find("page")));
    });
    harness.press(cx, "secondary-3");
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("캘린더"))
        .await;
    // Past the last page: nothing.
    harness.press(cx, "secondary-9");
    harness.read(cx, |window, _| {
        assert_eq!(title(window).as_deref(), Some("캘린더"))
    });
    harness.press(cx, "secondary-1");
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("오늘"))
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn command_bracket_closes_the_reader(cx: &mut TestAppContext) {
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
    harness.read(cx, |window, cx| {
        let target = row(window, NOTICES[1]);
        click_on(window, &target, cx);
    });
    harness
        .until(cx, |window, _| {
            window.try_find("reader-title").is_some_and(focused)
        })
        .await;
    harness.press(cx, "secondary-[");
    harness
        .until(cx, |window, _| {
            window.try_find("reader-title").is_none() && focused(row(window, NOTICES[1]))
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(title(window).as_deref(), Some("받은 소식"))
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn shortcuts_wait_while_a_dialog_is_open(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::CALENDAR],
            ..Start::default()
        },
    )
    .await;
    harness.read(cx, |window, cx| {
        // The answer is not needed here.
        drop(dialog::confirm(
            "계속할까요?",
            "",
            "계속",
            dialog::Kind::Normal,
            window,
            cx,
        ));
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, _| assert!(shown(window, "계속")));
    for keys in ["secondary-2", "secondary-,"] {
        harness.press(cx, keys);
        harness.settle_motion(cx);
        harness.read(cx, |window, _| {
            assert_eq!(title(window).as_deref(), Some("오늘"), "{keys}")
        });
    }
    // Once it has closed, the same key moves.
    harness.press(cx, "escape");
    harness.until_dialog_closed(cx).await;
    harness.press(cx, "secondary-2");
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("캘린더"))
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_go_menu_follows_the_extensions(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::CALENDAR],
            ..Start::default()
        },
    )
    .await;
    assert_eq!(menu_pages(cx), [Page::Today, Page::Calendar]);
    for (enabled, pages) in [
        (false, &[Page::Today][..]),
        (true, &[Page::Today, Page::Calendar][..]),
    ] {
        harness.core(async |app| {
            app.settings()
                .set_extension(extensions::CALENDAR, enabled)
                .await
        });
        harness.reload(cx);
        harness
            .until(cx, |_, cx| cx.global::<MenuPages>().pages == pages)
            .await;
        // macOS shows it in the menu bar.
        #[cfg(target_os = "macos")]
        {
            let menus = cx.update(|cx| cx.get_menus()).expect("a menu bar");
            let go = menus
                .iter()
                .find(|menu| menu.name.as_ref() == "이동")
                .expect("an 이동 menu");
            let calendar = go.items.iter().any(|item| {
                matches!(item, gpui_kit::OwnedMenuItem::Action { name, .. } if name == "캘린더")
            });
            assert_eq!(calendar, enabled);
        }
    }
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_menu_item_opens_the_window_closed_to_the_tray_with_its_focus(cx: &mut TestAppContext) {
    let mut harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::SEARCH, extensions::CALENDAR],
            ..Start::default()
        },
    )
    .await;
    // 오늘, 캘린더: 검색 is the sidebar's field, not a page entry.
    harness
        .reopen_with(cx, |cx| cx.dispatch_action(&ShowPage(1)))
        .await;
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("캘린더"))
        .await;
    harness
        .reopen_with(cx, |cx| cx.dispatch_action(&OpenSearch))
        .await;
    harness
        .until(cx, |window, cx| {
            sidebar_search_focused(&harness, window, cx)
        })
        .await;
    harness
        .reopen_with(cx, |cx| cx.dispatch_action(&About))
        .await;
    harness
        .until(cx, |window, _| {
            window.try_find_by_label("정보").is_some_and(focused)
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            window.find("settings-pane-title").label(),
            Some("데이터 및 정보")
        );
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_hidden_start_builds_the_whole_menu_bar(cx: &mut TestAppContext) {
    let hidden = Harness::open_hidden(
        cx,
        Start {
            extensions: &[extensions::SEARCH],
            updater: Some("0.0.0"),
            ..Start::default()
        },
    );
    // From the profile, with no main window yet.
    settle(cx, "the menu bar was not built from the profile", |cx| {
        cx.update(|cx| {
            let menu = cx.global::<MenuPages>();
            menu.pages == [Page::Today] && menu.search && menu.updater
        })
    })
    .await;
    assert!(cx.update(|cx| cx.windows()).is_empty());
    #[cfg(target_os = "macos")]
    {
        let names: Vec<String> = cx
            .update(|cx| cx.get_menus())
            .expect("a menu bar")
            .iter()
            .flat_map(|menu| menu.items.iter())
            .filter_map(|item| match item {
                gpui_kit::OwnedMenuItem::Action { name, .. } => Some(name.clone()),
                _ => None,
            })
            .collect();
        assert!(names.iter().any(|name| name == "업데이트 확인…"));
        // 이동's own 검색 entry; 검색 is no page entry.
        assert_eq!(names.iter().filter(|name| *name == "검색").count(), 1);
    }
    // 이동 › 검색 opens the window with its 검색 field ready to type.
    let harness = hidden.show(cx, |cx| cx.dispatch_action(&OpenSearch)).await;
    harness
        .until(cx, |window, cx| {
            sidebar_search_focused(&harness, window, cx)
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn about_opens_data_settings_at_its_about_section(cx: &mut TestAppContext) {
    let harness = Harness::open(cx, Start::default()).await;
    harness.read(cx, |window, cx| window.dispatch_action(Box::new(About), cx));
    harness
        .until(cx, |window, _| {
            window.try_find_by_label("정보").is_some_and(focused)
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            window.find("settings-pane-title").label(),
            Some("데이터 및 정보")
        );
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn check_for_updates_is_only_in_builds_with_a_key(cx: &mut TestAppContext) {
    let harness = Harness::open(cx, Start::default()).await;
    assert!(!cx.update(|cx| cx.global::<MenuPages>().updater));
    harness.read(cx, |window, cx| {
        window.dispatch_action(Box::new(CheckForUpdates), cx)
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        assert_eq!(title(window).as_deref(), Some("오늘"))
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn check_for_updates_runs_the_settings_check_from_about(cx: &mut TestAppContext) {
    use crate::settings::{TestUpdateActions, UpdateAction};
    cx.update(|cx| cx.set_global(TestUpdateActions::default()));
    let harness = Harness::open(
        cx,
        Start {
            updater: Some("0.0.0"),
            ..Start::default()
        },
    )
    .await;
    assert!(cx.update(|cx| cx.global::<MenuPages>().updater));
    harness.read(cx, |window, cx| {
        window.dispatch_action(Box::new(CheckForUpdates), cx)
    });
    harness
        .until(cx, |window, _| shown(window, "최신 버전입니다."))
        .await;
    harness.read(cx, |window, cx| {
        assert_eq!(
            window.find("settings-pane-title").label(),
            Some("데이터 및 정보")
        );
        assert!(focused(window.find_by_label("정보")));
        // The pane read the updater's state first, then checked once.
        assert_eq!(
            cx.global::<TestUpdateActions>().attempts,
            [UpdateAction::Load, UpdateAction::Check]
        );
    });
    harness.finish(cx).await;
}
