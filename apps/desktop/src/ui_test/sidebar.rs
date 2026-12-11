use super::*;
use gpui_kit::{px, size, VisualTestContext};
use rhythm_core::storage::cybercampus::CourseInput;

#[gpui_kit::test]
async fn the_brand_word_is_wide_only_and_the_compact_sidebar_still_fits(cx: &mut TestAppContext) {
    let harness = Harness::open(cx, Start::default()).await;
    harness.read(cx, |window, _| {
        let brand = window.within("sidebar").try_find("sidebar-brand");
        assert_eq!(
            brand.as_ref().and_then(ElementSnapshot::value),
            Some("Rhythm")
        );
        assert_eq!(
            brand.as_ref().and_then(ElementSnapshot::role),
            Some(Role::Label)
        );
    });

    cx.simulate_window_resize(harness.window, size(px(640.), px(800.)));
    harness.read(cx, |window, _| {
        assert!(window.within("sidebar").try_find("sidebar-brand").is_none());
        let sidebar = window.find("sidebar").bounds();
        let today = entry(window, "오늘").bounds();
        assert!(today.left() >= sidebar.left());
        assert!(today.right() <= sidebar.right());
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn sidebar_width_and_page_padding_follow_the_window(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::WEEK],
            ..Start::default()
        },
    )
    .await;
    for (width, sidebar, padding) in [
        (1180., 232., 32.),
        (1101., 232., 32.),
        (1100., 200., 26.),
        (900., 200., 26.),
        (801., 200., 26.),
        (800., 60., 20.),
        (640., 60., 20.),
    ] {
        cx.simulate_window_resize(harness.window, size(px(width), px(800.)));
        harness.read(cx, |window, _| {
            let page = window.find("page").bounds();
            let title = window.find("page-title").bounds();
            assert_eq!(
                window.find("sidebar").bounds().size.width,
                px(sidebar),
                "sidebar width at {width} px"
            );
            assert_eq!(title.left() - page.left(), px(padding), "left padding");
            assert_eq!(page.right() - title.right(), px(padding), "right padding");
            let top = if width <= 800. { 22. } else { 19.5 };
            assert_eq!(title.top() - page.top(), px(top), "top padding");
            if width <= 1100. {
                let week = window.find("week-title-row").bounds();
                assert_eq!(week.left(), title.left(), "week left edge");
                assert_eq!(week.right(), title.right(), "week right edge");
            }
        });
    }
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn icon_sidebar_preserves_entry_semantics_and_keyboard_navigation(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES, extensions::CYBERCAMPUS],
            notices: &NOTICES,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| window.try_find("feed-sogang").is_some())
        .await;
    harness.read(cx, |window, _| window.activate_window());
    cx.run_until_parked();
    let buttons = |window: &mut Window| {
        window
            .within("sidebar")
            .find_all_by_role(Role::Button)
            .into_iter()
            .filter(|button| button.label() != Some("구독한 게시판 없음 · 설정"))
            .map(|button| {
                (
                    button.label().unwrap().to_owned(),
                    button.description().map(str::to_owned),
                    button.selected(),
                )
            })
            .collect::<Vec<_>>()
    };
    let wide = harness.read(cx, |window, _| {
        assert!(window.try_find("group-sogang_notices").is_some());
        assert!(shown(window, "구독한 게시판 없음 · 설정"));
        assert!(window
            .within("sidebar")
            .find_all("source-label")
            .iter()
            .any(ElementSnapshot::visible));
        assert_eq!(entry(window, "받은 소식").selected(), Some(true));
        assert!(entry(window, "받은 소식")
            .description()
            .is_some_and(|description| description.contains("읽지 않은 공지 3개")));
        buttons(window)
    });
    harness.press(cx, "tab");
    for (label, _, _) in &wide {
        if label == "설정" {
            // This tab stop is deliberately absent in the icon column.
            harness.press(cx, "tab");
        }
        harness.press(cx, "tab");
        harness.read(cx, |window, _| {
            assert!(focused(entry(window, label)), "wide Tab reaches {label}");
            assert!(window.try_find("sidebar-tooltip").is_none());
        });
    }
    for _ in &wide {
        harness.press(cx, "shift-tab");
    }
    harness.press(cx, "shift-tab");

    cx.simulate_window_resize(harness.window, size(px(640.), px(800.)));
    harness.read(cx, |window, _| {
        assert!(window.try_find("group-sogang_notices").is_none());
        assert!(window.try_find("group-cybercampus").is_none());
        assert!(!shown(window, "구독한 게시판 없음 · 설정"));
        assert!(window.within("sidebar").find_all("source-label").is_empty());
        assert_eq!(buttons(window), wide);
        let sidebar = window.find("sidebar").bounds();
        let today = entry(window, "오늘").bounds();
        let settings = entry(window, "설정").bounds();
        assert_eq!(today.top() - sidebar.top(), px(48.));
        assert_eq!(today.left() - sidebar.left(), px(8.));
        assert_eq!(sidebar.bottom() - settings.bottom(), px(12.));
        assert_eq!(
            window.find("sync-line").label(),
            Some("아직 가져온 적 없음")
        );
        assert!(focused(window.find("skip-link")));
    });
    for (label, description, _) in &wide {
        harness.press(cx, "tab");
        harness.read(cx, |window, _| {
            assert!(focused(entry(window, label)), "narrow Tab reaches {label}");
            let count = description
                .as_deref()
                .filter(|description| *description != a11y::CURRENT)
                .map(|description| {
                    description
                        .strip_prefix("현재 페이지, ")
                        .unwrap_or(description)
                });
            let hint = count.map_or_else(|| label.clone(), |count| format!("{label} · {count}"));
            let tooltips = window.find_all("sidebar-tooltip");
            assert_eq!(tooltips.len(), 1, "{label} has one focus tooltip");
            let tooltip = &tooltips[0];
            assert_eq!(tooltip.value(), Some(hint.as_str()));
            assert!(tooltip.visible());
            assert!(tooltip.bounds().left() >= window.find("page").bounds().left());
        });
    }
    harness.read(cx, |window, cx| {
        let inbox = entry(window, "받은 소식").bounds().center();
        window.pointer_move(inbox, None, cx);
    });
    harness
        .until(cx, |window, _| {
            window.try_find("sidebar-tooltip").is_some_and(|tooltip| {
                tooltip.value() == Some("받은 소식 · 읽지 않은 공지 3개") && tooltip.visible()
            })
        })
        .await;
    cx.simulate_window_resize(harness.window, size(px(801.), px(800.)));
    harness.read(cx, |window, _| {
        assert!(window.try_find("sidebar-tooltip").is_none())
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_focus_tooltip_requires_an_active_window_and_sidebar_focus(cx: &mut TestAppContext) {
    let harness = Harness::open(cx, Start::default()).await;
    harness.read(cx, |window, _| window.activate_window());
    cx.run_until_parked();
    cx.simulate_window_resize(harness.window, size(px(640.), px(800.)));
    harness.press(cx, "tab");
    harness.press(cx, "tab");
    harness.read(cx, |window, _| {
        assert!(window.is_window_active());
        assert!(focused(entry(window, "오늘")));
        assert_eq!(window.find_all("sidebar-tooltip").len(), 1);
    });

    VisualTestContext::from_window(harness.window, cx).deactivate_window();
    harness.read(cx, |window, _| {
        assert!(!window.is_window_active());
        assert!(focused(entry(window, "오늘")));
        assert!(window.find_all("sidebar-tooltip").is_empty());
        window.activate_window();
    });
    cx.run_until_parked();
    harness.read(cx, |window, _| {
        assert!(window.is_window_active());
        assert_eq!(window.find_all("sidebar-tooltip").len(), 1);
    });
    harness.press(cx, "enter");
    harness.read(cx, |window, _| {
        assert!(focused(window.find("page")));
        assert!(window.find_all("sidebar-tooltip").is_empty());
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_board_and_its_courses_can_be_opened_from_the_icon_sidebar(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::CYBERCAMPUS],
            seed: Some(&|store, _| store.subscribe("cybercampus", true)),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            window.try_find("board-cybercampus").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.viewport_size().width, px(1180.));
        assert_eq!(
            window.find("board-cybercampus").label(),
            Some("사이버캠퍼스 강의 공지")
        );
    });
    cx.simulate_window_resize(harness.window, size(px(640.), px(800.)));
    harness.read(cx, |window, cx| {
        let board = window.find("board-cybercampus");
        assert_eq!(board.role(), Some(Role::Button));
        assert_eq!(board.label(), Some("사이버캠퍼스 강의 공지"));
        assert!(
            board.bounds().right() <= px(60.),
            "board fits in the icon column"
        );
        click_on(window, &board, cx);
    });
    harness
        .until(cx, |window, _| {
            window.find("board-cybercampus").selected() == Some(true)
        })
        .await;
    harness.read(cx, |window, _| assert!(focused(window.find("page"))));

    harness.core(async |app| {
        with_store(app.store_for_test(), |store| {
            store.cybercampus_set_courses(&[CourseInput {
                key: "course1".into(),
                name: "자료구조".into(),
                year: 2026,
                term: "2".into(),
            }])
        })
    });
    harness.reload(cx);
    harness
        .until(cx, |window, _| window.try_find("course-course1").is_some())
        .await;
    harness.read(cx, |window, cx| {
        let course = window.find("course-course1");
        assert_eq!(course.label(), Some("자료구조"));
        assert_eq!(course.selected(), Some(false));
        assert!(course.bounds().right() <= px(60.));
        click_on(window, &course, cx);
    });
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("자료구조"))
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find("course-course1").selected(), Some(true));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_today_subtitle_is_only_the_date(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Today,
            extensions: &[extensions::NOTICES],
            notices: &NOTICES,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            entry(window, "받은 소식")
                .description()
                .is_some_and(|description| description.contains("읽지 않은 공지 3개"))
        })
        .await;
    harness.read(cx, |window, _| {
        let date = crate::sidebar::header_date(crate::clock::local_now().naive_local());
        assert_eq!(window.find("page-subtitle").value(), Some(date.as_str()));
    });
    harness.finish(cx).await;
}
