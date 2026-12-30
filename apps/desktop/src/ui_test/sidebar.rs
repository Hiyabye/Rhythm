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
            notices: &["저장된 공지"],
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

/// The sidebar's buttons, top to bottom, by accessible name.
fn sidebar_buttons(window: &mut Window) -> Vec<String> {
    window
        .within("sidebar")
        .find_all_by_role(Role::Button)
        .into_iter()
        .filter_map(|button| button.label().map(str::to_owned))
        .collect()
}

#[gpui_kit::test]
async fn icon_sidebar_keeps_the_pages_and_leaves_out_the_source_rows(cx: &mut TestAppContext) {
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
    let unread = |window: &mut Window| {
        entry(window, "받은 소식")
            .description()
            .is_some_and(|description| description.contains("읽지 않은 공지 3개"))
    };
    harness.read(cx, |window, _| {
        assert!(shown(window, "사이버캠퍼스 연결하기"));
        assert!(window
            .within("sidebar")
            .find_all("source-label")
            .iter()
            .any(ElementSnapshot::visible));
        assert_eq!(entry(window, "받은 소식").selected(), Some(true));
        assert!(unread(window));
    });

    cx.simulate_window_resize(harness.window, size(px(640.), px(800.)));
    harness.read(cx, |window, _| {
        // No board, group or course rows: 받은 소식's badge keeps their total.
        assert!(window.try_find("feed-sogang").is_none());
        assert!(!shown(window, "사이버캠퍼스 연결하기"));
        assert!(window.within("sidebar").find_all("source-label").is_empty());
        assert_eq!(
            sidebar_buttons(window),
            [
                "오늘",
                "받은 소식",
                "과제·마감",
                "아직 받지 않음",
                "휴지통",
                "설정"
            ]
        );
        assert!(unread(window));
        let sidebar = window.find("sidebar").bounds();
        let today = entry(window, "오늘").bounds();
        let settings = entry(window, "설정").bounds();
        assert_eq!(today.top() - sidebar.top(), px(48.));
        assert_eq!(today.left() - sidebar.left(), px(8.));
        assert_eq!(sidebar.bottom() - settings.bottom(), px(12.));
    });
    // The skip link, then the current page's entry; the arrow keys walk the
    // rest, each with its focus tooltip.
    harness.press(cx, "tab");
    harness.press(cx, "tab");
    harness.read(cx, |window, _| assert!(focused(entry(window, "받은 소식"))));
    harness.press(cx, "home");
    for (index, (label, hint)) in [
        ("오늘", "오늘"),
        ("받은 소식", "받은 소식 · 읽지 않은 공지 3개"),
        ("과제·마감", "과제·마감"),
        // The sync line's link shows its text the same way.
        ("아직 받지 않음", "아직 받지 않음"),
    ]
    .into_iter()
    .enumerate()
    {
        if index > 0 {
            harness.press(cx, "down");
        }
        harness.read(cx, |window, _| {
            assert!(focused(entry(window, label)), "↓ reaches {label}");
            let tooltips = window.find_all("sidebar-tooltip");
            assert_eq!(tooltips.len(), 1, "{label} has one focus tooltip");
            let tooltip = &tooltips[0];
            assert_eq!(tooltip.value(), Some(hint));
            assert!(tooltip.visible());
            assert!(tooltip.bounds().left() >= window.find("page").bounds().left());
        });
    }
    // → does not open the source list in the icon column.
    harness.press(cx, "up");
    harness.press(cx, "up");
    harness.press(cx, "right");
    harness.read(cx, |window, _| {
        assert!(focused(entry(window, "받은 소식")));
        assert!(window.try_find("feed-sogang").is_none());
    });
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
        assert!(window.try_find("sidebar-tooltip").is_none());
        assert!(window.try_find("feed-sogang").is_some());
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn boards_and_courses_nest_under_inbox_as_a_source_list(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Today,
            extensions: &[
                extensions::NOTICES,
                extensions::CYBERCAMPUS,
                extensions::AI,
                extensions::CALENDAR,
            ],
            notices: &NOTICES,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| window.try_find("feed-sogang").is_some())
        .await;
    let feed = harness.read(cx, |window, _| {
        window.find("feed-sogang").label().unwrap().to_owned()
    });
    harness.read(cx, |window, _| {
        // No section headings: the rows follow 받은 소식, set in, before the
        // next page; 휴지통 sits at the bottom beside 설정.
        assert!(window.try_find("group-sogang_notices").is_none());
        assert_eq!(
            sidebar_buttons(window),
            [
                "오늘",
                "받은 소식",
                feed.as_str(),
                "사이버캠퍼스 연결하기",
                "기회",
                "과제·마감",
                "캘린더",
                "아직 받지 않음",
                "휴지통",
                "설정",
            ]
        );
        assert_eq!(entry(window, "받은 소식").expanded(), Some(true));
        fn label(window: &mut Window, id: &'static str) -> gpui_kit::Pixels {
            window.within(id).find("source-label").bounds().left()
        }
        assert!(
            label(window, "feed-sogang") > label(window, "nav-Inbox"),
            "set in under 받은 소식's name"
        );
        // The spacing groups: a gap before 과제·마감, none inside a group.
        let mut gap = |above: &str, below: &str| {
            entry(window, below).bounds().top() - entry(window, above).bounds().bottom()
        };
        assert!(gap("기회", "과제·마감") > gap("과제·마감", "캘린더") + px(8.));
    });
    // A row opens 받은 소식 scoped to it and is marked current.
    harness.read(cx, |window, cx| {
        let row = window.find("feed-sogang");
        click_on(window, &row, cx);
    });
    harness
        .until(cx, |window, _| {
            window.find("feed-sogang").selected() == Some(true)
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(entry(window, "받은 소식").selected(), Some(false));
    });
    // The current row is the sidebar's tab stop. ← folds the list from it,
    // moving to 받은 소식 first, which is then marked current; → opens it
    // again.
    harness.press(cx, "shift-tab");
    harness.read(cx, |window, _| assert!(focused(window.find("feed-sogang"))));
    harness.press(cx, "left");
    harness.read(cx, |window, _| assert!(focused(entry(window, "받은 소식"))));
    harness.press(cx, "left");
    harness.read(cx, |window, _| {
        assert!(window.try_find("feed-sogang").is_none());
        let inbox = entry(window, "받은 소식");
        assert_eq!(inbox.expanded(), Some(false));
        assert_eq!(inbox.selected(), Some(true));
        assert!(focused(inbox));
    });
    harness.press(cx, "right");
    harness.read(cx, |window, _| {
        assert!(window.try_find("feed-sogang").is_some());
        assert_eq!(entry(window, "받은 소식").expanded(), Some(true));
    });
    // The chevron folds and opens it with the mouse, leaving the page as is.
    for open in [false, true] {
        harness.read(cx, |window, cx| {
            let toggle = window.within("nav-Inbox").find("source-list-toggle");
            click_on(window, &toggle, cx);
        });
        harness.read(cx, |window, _| {
            assert_eq!(window.try_find("feed-sogang").is_some(), open);
            assert_eq!(entry(window, "받은 소식").expanded(), Some(open));
            assert_eq!(title(window).as_deref(), Some(feed.as_str()));
        });
    }
    // The list's ↓ order runs through the rows.
    harness.press(cx, "down");
    harness.read(cx, |window, _| assert!(focused(window.find("feed-sogang"))));
    harness.press(cx, "down");
    harness.read(cx, |window, _| {
        assert!(focused(entry(window, "사이버캠퍼스 연결하기")))
    });
    // Return on the row without boards opens the pane where it connects.
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            window
                .try_find("settings-pane-title")
                .is_some_and(|title| title.label() == Some("사이버캠퍼스"))
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn focus_on_a_row_that_leaves_the_sidebar_stays_in_it(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::NOTICES],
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
    // The skip link, 오늘, then ↓ to 받은 소식's first row.
    harness.press(cx, "tab");
    harness.press(cx, "tab");
    harness.press(cx, "down");
    harness.press(cx, "down");
    harness.read(cx, |window, _| assert!(focused(window.find("feed-sogang"))));
    // The icon column leaves the row out: focus goes to 받은 소식, the row
    // it was under, and the arrow keys still move in the sidebar.
    cx.simulate_window_resize(harness.window, size(px(640.), px(800.)));
    harness.read(cx, |window, _| {
        assert!(window.try_find("feed-sogang").is_none());
        assert!(focused(entry(window, "받은 소식")));
    });
    harness.press(cx, "up");
    harness.read(cx, |window, _| assert!(focused(entry(window, "오늘"))));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_sync_line_appears_when_the_last_check_grows_old(cx: &mut TestAppContext) {
    use std::{cell::Cell, rc::Rc};
    let now = jiff::Timestamp::now().to_string();
    let harness = Harness::open(
        cx,
        Start {
            // 오늘, not 캘린더: a poll that crosses midnight makes the
            // calendar notify its own entity and redraw the window before
            // the poll compares the line it last drew, so only this page
            // (with no week pane to tick) proves the poll's own notify.
            page: Page::Today,
            extensions: &[extensions::NOTICES, extensions::CALENDAR],
            notices: &NOTICES,
            seed: Some(&|store, _| {
                store.feed_status_for_test(&now, rhythm_core::storage::feed::FeedResult::Ok)
            }),
            ..Start::default()
        },
    )
    .await;
    // A fresh check: nothing to say.
    harness
        .until(cx, |window, _| {
            entry(window, "받은 소식").description() == Some("읽지 않은 공지 3개")
                && window.try_find("sync-line").is_none()
        })
        .await;
    let notified = Rc::new(Cell::new(0));
    let view = harness.view.upgrade().unwrap();
    let observer = cx.update(|cx| {
        let notified = notified.clone();
        cx.observe(&view, move |_, _| notified.set(notified.get() + 1))
    });
    // Status polls (every two seconds), with nothing drawn in between.
    let polls = |cx: &mut TestAppContext, count: usize| {
        for _ in 0..count * 10 {
            cx.executor().advance_clock(Duration::from_millis(200));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(10));
        }
        cx.run_until_parked();
    };
    polls(cx, 2);
    notified.set(0);
    polls(cx, 2);
    assert_eq!(notified.get(), 0, "an idle window is not redrawn");
    // Two hours pass with no new check: a poll redraws the window by itself.
    crate::clock::TEST_SHIFT.set(jiff::SignedDuration::from_mins(121));
    polls(cx, 2);
    let redrawn = notified.get() > 0;
    let line = harness.read(cx, |window, _| {
        window
            .try_find("sync-line")
            .and_then(|line| line.label().map(str::to_owned))
    });
    crate::clock::TEST_SHIFT.set(jiff::SignedDuration::ZERO);
    drop((observer, view));
    assert!(redrawn, "the poll redraws the stale line");
    assert!(
        line.as_deref()
            .is_some_and(|line| line.starts_with("공지 확인 ")),
        "{line:?}"
    );
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn only_to_do_counts_get_a_badge(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Calendar,
            extensions: &[
                extensions::NOTICES,
                extensions::SEARCH,
                extensions::SAVED,
                extensions::CALENDAR,
            ],
            notices: &NOTICES,
            seed: Some(&|store, board| {
                let id = |index: usize| {
                    store
                        .document_id(board, &format!("ui-test-{index}"))?
                        .ok_or_else(|| "a seeded notice".to_owned())
                };
                store.set_document_state(id(1)?, None, Some(true))?;
                store.trash_documents(&[id(2)?])
            }),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            entry(window, "받은 소식")
                .description()
                .is_some_and(|description| description == "읽지 않은 공지 2개")
        })
        .await;
    harness.read(cx, |window, _| {
        // Saved, trashed and new notices are no to-do; 검색 is a field.
        for label in ["오늘", "보관함", "휴지통"] {
            assert_eq!(entry(window, label).description(), None, "{label}");
        }
        let search = entry(window, crate::window::SEARCH_FIELD);
        assert_ne!(search.role(), Some(Role::Button));
        assert_eq!(search.description(), None);
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_sync_line_is_hidden_while_fresh_and_reports_a_failed_context_read(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Calendar,
            extensions: &[extensions::CALENDAR],
            ..Start::default()
        },
    )
    .await;
    // No boards to check: nothing to say.
    harness.read(cx, |window, _| {
        assert!(window.try_find("sync-line").is_none())
    });
    harness.app.archive().fail_reads_for_test(true, false);
    harness.reload(cx);
    harness
        .until(cx, |window, _| window.try_find("sync-line").is_some())
        .await;
    harness.read(cx, |window, cx| {
        let line = window.find("sync-line");
        assert_eq!(line.label(), Some(crate::sidebar::CONTEXT_FAILED));
        assert_eq!(line.role(), Some(Role::Button));
        assert!(line.description().is_some());
        assert_eq!(title(window).as_deref(), Some("캘린더"));
        harness.app.archive().fail_reads_for_test(false, false);
        click_on(window, &line, cx);
    });
    harness
        .until(cx, |window, _| window.try_find("sync-line").is_none())
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_window_title_names_the_page(cx: &mut TestAppContext) {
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
    let window_title = |harness: &Harness, cx: &mut TestAppContext| {
        harness.read(cx, |_, cx| {
            harness
                .view
                .upgrade()
                .unwrap()
                .read(cx)
                .title_for_test()
                .to_owned()
        })
    };
    let product = crate::PRODUCT_NAME;
    assert_eq!(window_title(&harness, cx), format!("받은 소식 — {product}"));
    harness
        .until(cx, |window, _| window.try_find("feed-sogang").is_some())
        .await;
    let group = harness.read(cx, |window, cx| {
        let row = window.find("feed-sogang");
        click_on(window, &row, cx);
        row.label().unwrap().to_owned()
    });
    harness
        .until(cx, |window, _| {
            title(window).as_deref() == Some(group.as_str())
        })
        .await;
    assert_eq!(window_title(&harness, cx), format!("{group} — {product}"));
    harness.read(cx, |window, cx| open_page(window, "설정", cx));
    harness
        .until(cx, |window, _| {
            window.try_find("settings-pane-title").is_some()
        })
        .await;
    // 설정 opens 일반 first (#742 D7); the title names the pane.
    assert_eq!(window_title(&harness, cx), format!("일반 — {product}"));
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
            store.cybercampus_set_courses(
                &[CourseInput {
                    key: "course1".into(),
                    name: "자료구조".into(),
                    year: 2026,
                    term: "2".into(),
                    assistant: false,
                }],
                true,
            )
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
async fn ta_courses_open_from_the_sidebar_below_taken_courses(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::CYBERCAMPUS],
            seed: Some(&|store, _| {
                store.subscribe("cybercampus", true)?;
                store.set_cybercampus_ta(true)?;
                store.cybercampus_set_courses(
                    &[
                        CourseInput {
                            key: "student1".into(),
                            name: "자료구조".into(),
                            year: 2026,
                            term: "2".into(),
                            assistant: false,
                        },
                        CourseInput {
                            key: "ta1".into(),
                            name: "알고리즘".into(),
                            year: 2026,
                            term: "2".into(),
                            assistant: true,
                        },
                    ],
                    true,
                )
            }),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| window.try_find("course-ta1").is_some())
        .await;
    harness.read(cx, |window, cx| {
        let student = window.find("course-student1");
        let ta = window.find("course-ta1");
        assert!(
            student.bounds().bottom() <= ta.bounds().top(),
            "TA courses should come below the courses being taken"
        );
        assert_eq!(ta.label(), Some("조교 강좌 알고리즘"));
        click_on(window, &ta, cx);
    });
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("알고리즘"))
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find("course-ta1").selected(), Some(true));
        assert_eq!(window.find("course-student1").selected(), Some(false));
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
        let date = crate::sidebar::header_date(crate::clock::local_now().date());
        assert_eq!(window.find("page-subtitle").value(), Some(date.as_str()));
    });
    harness.finish(cx).await;
}
