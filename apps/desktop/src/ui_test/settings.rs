//! General settings, extension gating, background preferences and board chips.

use super::*;
use crate::nav::Pane;
use gpui_kit::{px, size};
use rhythm_core::storage::cybercampus::CourseInput;

async fn settings(cx: &mut TestAppContext, pane: Pane, extensions: &[&str]) -> Harness {
    Harness::open(
        cx,
        Start {
            page: Page::Settings(pane),
            extensions,
            ..Start::default()
        },
    )
    .await
}

#[gpui_kit::test]
async fn settings_navigation_moves_above_the_pane_at_narrow_widths(cx: &mut TestAppContext) {
    let harness = settings(cx, Pane::General, &[]).await;
    for width in [1180., 801., 800., 772., 640.] {
        cx.simulate_window_resize(harness.window, size(px(width), px(800.)));
        harness.read(cx, |window, _| {
            let nav = window
                .find_all_by_label("일반")
                .into_iter()
                .find(|node| node.role() == Some(Role::Button))
                .expect("the 일반 pane button");
            let pane = window.find("settings-pane-title");
            assert_eq!(pane.role(), Some(Role::Heading));
            if width <= 800. {
                assert!(
                    nav.bounds().bottom() <= pane.bounds().top(),
                    "Settings navigation should be above the pane at {width} px"
                );
            } else {
                assert!(
                    nav.bounds().right() <= pane.bounds().left(),
                    "Settings navigation should be to the left of the pane at {width} px"
                );
            }
        });
    }
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn general_settings_rows_fit_at_narrow_widths(cx: &mut TestAppContext) {
    narrow_rows(
        cx,
        Pane::General,
        &[
            ("화면 테마", &["라이트", "다크", "시스템"]),
            ("시간 표시", &["12시간", "24시간"]),
            ("초기 설정", &["초기 설정 설명", "다시 실행"]),
        ],
    )
    .await;
}

#[gpui_kit::test]
async fn data_settings_rows_fit_at_narrow_widths(cx: &mut TestAppContext) {
    narrow_rows(
        cx,
        Pane::Data,
        &[
            (
                "오래된 공지 정리",
                &["오래된 공지 정리 설명", "오래된 공지 정리"],
            ),
            ("저장 공간", &["저장 공간 설명", "폴더 보기"]),
            ("백업 만들기", &["백업 파일 저장"]),
            ("백업에서 복원", &["백업 파일 선택"]),
        ],
    )
    .await;
}

async fn narrow_rows(cx: &mut TestAppContext, pane: Pane, rows: &[(&str, &[&str])]) {
    let harness = settings(cx, pane, &[]).await;
    for width in [640., 772., 801.] {
        cx.simulate_window_resize(harness.window, size(px(width), px(800.)));
        harness.read(cx, |window, _| {
            let pane = window.find("settings-pane-title").bounds();
            let page = window.find("page").bounds();
            assert!(
                pane.left() >= page.left() && pane.right() <= page.right(),
                "Settings pane should fit inside the page at {width} px"
            );
            let labels = window.within("page").find_all_by_role(Role::Label);
            for &(title, controls) in rows {
                let label = labels
                    .iter()
                    .find(|label| label.value() == Some(title))
                    .unwrap_or_else(|| panic!("Missing settings label {title}"))
                    .bounds();
                assert!(
                    label.left() >= pane.left() && label.right() <= pane.right(),
                    "{title} label should fit inside the pane at {width} px"
                );
                for control in controls {
                    let bounds = window.find_by_label(control).bounds();
                    assert!(
                        !label.intersects(&bounds),
                        "{title} label overlaps {control} at {width} px"
                    );
                    assert!(
                        bounds.left() >= pane.left() && bounds.right() <= pane.right(),
                        "{title} control {control} should fit inside the pane at {width} px"
                    );
                }
            }
        });
    }
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn choosing_a_theme_persists_when_general_is_reopened(cx: &mut TestAppContext) {
    let harness = settings(cx, Pane::General, &[]).await;
    harness.read(cx, |window, cx| click(window, "다크", cx));
    harness
        .until(cx, |window, _| {
            window.find_by_label("다크").checked() == Some(true)
        })
        .await;
    assert_eq!(
        harness
            .core(async |app| app.settings().snapshot().await)
            .settings
            .theme,
        "dark"
    );
    harness.read(cx, |window, cx| click(window, "데이터 및 정보", cx));
    harness.read(cx, |window, cx| click(window, "일반", cx));
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label("다크").checked(), Some(true))
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn clock_format_can_be_changed_and_restored_through_general(cx: &mut TestAppContext) {
    let harness = settings(cx, Pane::General, &[]).await;
    for (label, value) in [("24시간", "24h"), ("12시간", "12h")] {
        harness.read(cx, |window, cx| click(window, label, cx));
        harness
            .until(cx, |window, _| {
                window.find_by_label(label).checked() == Some(true) && enabled(window, label)
            })
            .await;
        assert_eq!(
            harness
                .core(async |app| app.settings().snapshot().await)
                .settings
                .clock_format,
            value
        );
    }
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn quiet_hours_can_be_enabled_and_disabled_without_enabling_notifications(
    cx: &mut TestAppContext,
) {
    let harness = settings(cx, Pane::Notifications, &[extensions::PROACTIVE]).await;
    let quiet = |window: &Window| window.find("quiet-hours");
    harness
        .until(cx, |window, _| window.try_find("quiet-hours").is_some())
        .await;
    for checked in [true, false] {
        harness.read(cx, |window, cx| {
            assert_eq!(quiet(window).role(), Some(Role::Switch));
            click_in(window, "page", "방해 금지 시간", cx);
        });
        harness
            .until(cx, |window, _| {
                quiet(window).checked() == Some(checked) && quiet(window).disabled() != Some(true)
            })
            .await;
        harness.read(cx, |window, _| {
            // #742 B21: the range shows only while quiet hours are on.
            assert_eq!(
                window.find_all_by_label("시").is_empty(),
                !checked,
                "time fields with quiet hours {checked}"
            );
        });
        let read = harness.core(async |app| app.proactive().snapshot().await);
        assert_eq!(read.settings.quiet_hours.enabled, checked);
        assert!(!read.settings.notifications_enabled);
    }
    harness.finish(cx).await;
}

/// The 방해 금지 시간 fields name the hour with 오전/오후 in one select and
/// keep a stored minute between the five-minute steps through a change and
/// a reopen.
#[gpui_kit::test]
async fn quiet_hours_keep_an_off_step_minute_through_an_hour_change_and_reopen(
    cx: &mut TestAppContext,
) {
    let seed = |store: &Store, _: &str| {
        let mut settings = store.proactive_settings()?;
        settings.quiet_hours.enabled = true;
        settings.quiet_hours.start = "22:07".into();
        settings.quiet_hours.end = "07:00".into();
        store.proactive_save_settings(&settings).map(drop)
    };
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Notifications),
            extensions: &[extensions::PROACTIVE],
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    // Start, then end: the queries list elements top to bottom, left to right.
    let fields = |window: &Window| {
        let value = |label: &str| {
            window
                .find_all_by_label(label)
                .iter()
                .map(|node| node.value().unwrap_or_default().to_owned())
                .collect::<Vec<_>>()
        };
        (value("시"), value("분"))
    };
    let shows = |window: &Window, start_hour: &str| {
        fields(window)
            == (
                vec![start_hour.to_owned(), "오전 7시".to_owned()],
                vec!["07분".to_owned(), "00분".to_owned()],
            )
    };
    harness
        .until(cx, |window, _| shows(window, "오후 10시"))
        .await;
    harness.read(cx, |window, cx| {
        assert!(!shown(window, "오전"));
        assert!(!shown(window, "오후"));
        for label in ["시", "분"] {
            for node in window.find_all_by_label(label) {
                assert_eq!(node.role(), Some(Role::ComboBox));
            }
        }
        click_nth_in(window, "page", "시", 0, cx);
    });
    harness.press(cx, "down");
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            shows(window, "오후 11시") && window.find("quiet-hours").disabled() != Some(true)
        })
        .await;
    let read = harness.core(async |app| app.proactive().snapshot().await);
    assert_eq!(read.settings.quiet_hours.start, "23:07");
    assert_eq!(read.settings.quiet_hours.end, "07:00");
    // The pane reads the stored settings again when it opens.
    let open_pane = |harness: &Harness, cx: &mut TestAppContext, pane: &str| {
        harness.read(cx, |window, cx| {
            let button = window
                .find_all_by_label(pane)
                .into_iter()
                .find(|node| node.role() == Some(Role::Button))
                .expect("the pane button");
            click_on(window, &button, cx);
        });
        harness.settle_motion(cx);
    };
    open_pane(&harness, cx, "일반");
    harness.read(cx, |window, _| {
        assert_eq!(window.find("settings-pane-title").label(), Some("일반"));
        assert!(window.try_find("quiet-hours").is_none());
        assert!(window.find_all_by_label("시").is_empty());
        assert!(window.find_all_by_label("분").is_empty());
    });
    open_pane(&harness, cx, "알림·백그라운드");
    harness
        .until(cx, |window, _| shows(window, "오후 11시"))
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            window.find("settings-pane-title").label(),
            Some("알림·백그라운드")
        );
    });
    harness.finish(cx).await;
}

/// Clicks the `n`th control named `label` (top to bottom, left to right),
/// scrolling the given column when necessary, as `click_in` does.
fn click_nth_in(window: &mut Window, column: &'static str, label: &str, n: usize, cx: &mut App) {
    use gpui_kit::{point, ScrollDelta};

    window.render_frame(cx);
    let mut target = window.find_all_by_label(label).remove(n);
    let bounds = window.find(column).bounds();
    let y = target.bounds().center().y;
    if !target.visible() || y < bounds.origin.y || y >= bounds.origin.y + bounds.size.height {
        let offset = bounds.center().y - y;
        window.scroll(column, ScrollDelta::Pixels(point(px(0.), offset)), cx);
        window.render_frame(cx);
        target = window.find_all_by_label(label).remove(n);
    }
    click_on(window, &target, cx);
}

/// Voice control users say what they see (WCAG 2.5.3, label in name), so
/// each switch's name starts with its row's visible label.
#[gpui_kit::test]
async fn background_switches_are_named_by_their_visible_labels(cx: &mut TestAppContext) {
    let harness = settings(cx, Pane::Notifications, &[extensions::PROACTIVE]).await;
    harness
        .until(cx, |window, _| {
            window.try_find("notifications-enabled").is_some()
                && window.try_find("quiet-hours").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        // #742 C5: the automatic check moved to the Cybercampus pane and
        // the pause control is gone.
        assert!(window.try_find("scheduler-enabled").is_none());
        assert!(window.try_find("scheduler-paused").is_none());
        for (id, visible, name) in [
            (
                "close-to-background",
                "창을 닫아도 계속 실행",
                "창을 닫아도 계속 실행",
            ),
            (
                "launch-at-login",
                "로그인 시 자동 시작",
                "로그인 시 자동 시작",
            ),
            ("start-hidden", "로그인 후 창 숨기기", "로그인 후 창 숨기기"),
            ("notifications-enabled", "알림", "알림 활성화"),
            ("quiet-hours", "방해 금지 시간", "방해 금지 시간"),
        ] {
            let switch = window.find(id);
            assert_eq!(switch.role(), Some(Role::Switch), "{id}");
            assert_eq!(switch.label(), Some(name), "{id}");
            assert!(
                window
                    .find_all_by_role(Role::Label)
                    .iter()
                    .any(|label| label.value() == Some(visible)),
                "the row label {visible} is shown"
            );
        }
    });
    harness.finish(cx).await;
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
async fn notification_permission_controls_stay_together_at_640_px(cx: &mut TestAppContext) {
    use rhythm_core::notification::permission::Authorization;
    let harness =
        super::settings_failures::notifications(cx, Authorization::NotDetermined, &[], None).await;
    cx.simulate_window_resize(harness.window, size(px(640.), px(800.)));
    harness.app.script_permission_request_pending_for_test();
    harness
        .until(cx, |window, _| {
            window.try_find("notifications-enabled").is_some() && enabled(window, "알림 활성화")
        })
        .await;
    harness.read(cx, |window, cx| {
        let target = window.find("notifications-enabled");
        click_on(window, &target, cx);
    });
    let request = "운영체제 알림 권한 요청";
    harness.until(cx, |window, _| shown(window, request)).await;
    harness.read(cx, |window, _| {
        // Settings rows fill the pane horizontally.
        let row = window.find("settings-pane-title").bounds();
        let mut group = window.within("group-proactive-notifications");
        let permission = group.within(("row", 1_usize));
        let title = permission.find("row-label");
        assert_eq!(title.role(), Some(Role::Label));
        assert_eq!(title.value(), Some("운영체제 알림 권한"));
        let center = permission.find_by_label(request).bounds().center().y;
        let button = permission.find_by_label(request);
        assert_eq!(button.role(), Some(Role::Button));
        let bounds = button.bounds();
        assert!(
            (bounds.center().y - center).abs() <= px(1.),
            "{request} should sit on the permission row at 640 px"
        );
        assert!(
            !title.bounds().intersects(&bounds),
            "{request} overlaps the title"
        );
        assert!(
            bounds.left() >= row.left() && bounds.right() <= row.right(),
            "{request} exceeds the notification permission row"
        );
        assert!(!shown(window, "알림 권한 상태 다시 확인"));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn changing_a_feature_switch_updates_the_sidebar(cx: &mut TestAppContext) {
    let harness = settings(cx, Pane::Extensions, &[]).await;
    const TOGGLE: &str = "검색 사용 설정";
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label(TOGGLE).checked(), Some(false));
        assert!(window.within("sidebar").try_find_by_label("검색").is_none());
    });
    for on in [true, false] {
        harness.read(cx, |window, cx| click_in(window, "page", TOGGLE, cx));
        harness
            .until(cx, |window, _| {
                window.find_by_label(TOGGLE).checked() == Some(on)
                    && window.within("sidebar").try_find_by_label("검색").is_some() == on
            })
            .await;
    }
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn board_chip_updates_core_subscription_and_keeps_keyboard_focus(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Boards),
            extensions: &[extensions::NOTICES],
            // Preparing a seed also subscribes the first supported board.
            seed: Some(&|_, _| Ok(())),
            ..Start::default()
        },
    )
    .await;
    let sources = harness.core(async |app| app.archive().sources().await);
    let id = sources
        .iter()
        .find(|source| source.selected && source.definition.supported)
        .expect("the seeded subscribed board")
        .definition
        .id
        .clone();
    let chip = format!("chip-b-{id}");
    harness
        .until(cx, |window, _| window.try_find(chip.clone()).is_some())
        .await;
    harness.read(cx, |window, cx| {
        let label = window
            .find(chip.clone())
            .label()
            .expect("board chip name")
            .to_owned();
        click_in(window, "page", &label, cx);
    });
    for (index, selected) in [false, true, false].into_iter().enumerate() {
        harness
            .until(cx, |window, _| {
                let toggle = window.find(chip.clone());
                toggle.checked() == Some(selected) && toggle.disabled() != Some(true)
            })
            .await;
        harness.read(cx, |window, _| assert!(focused(window.find(chip.clone()))));
        let persisted = harness.core(async |app| app.archive().sources().await);
        let source = persisted
            .iter()
            .find(|source| source.definition.id == id)
            .unwrap();
        assert_eq!(source.subscribed, selected);
        if index < 2 {
            harness.press(cx, "space");
        }
    }
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_board_filter_narrows_chips_by_name(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Boards),
            extensions: &[extensions::NOTICES],
            // Preparing a seed also subscribes the first supported board.
            seed: Some(&|_, _| Ok(())),
            ..Start::default()
        },
    )
    .await;
    let sources = harness.core(async |app| app.archive().sources().await);
    let board = sources
        .iter()
        .find(|source| source.selected && source.definition.supported)
        .expect("the seeded subscribed board");
    let query = board.definition.name.clone();
    // A board beside it in the same group whose name lacks the query.
    let named = |text: &str| text.contains(query.as_str());
    let other = sources
        .iter()
        .find(|source| {
            source.definition.group == board.definition.group
                && !named(&source.definition.name)
                && !named(&source.definition.organization)
        })
        .expect("a board without the query");
    let card = format!(
        "board-group-{}",
        board.definition.group.as_deref().expect("a grouped board")
    );
    let chip = format!("chip-b-{}", board.definition.id);
    let other = format!("chip-b-{}", other.definition.id);
    harness
        .until(cx, |window, _| {
            window.try_find(chip.clone()).is_some() && window.try_find(other.clone()).is_some()
        })
        .await;
    let select_all = harness.read(cx, |_, cx| {
        if cx.platform_info().is_mac() {
            "cmd-a"
        } else {
            "ctrl-a"
        }
    });
    harness.read(cx, |window, cx| {
        click_in(window, "page", "게시판 찾기", cx);
        window.input(&query, cx);
    });
    harness
        .until(cx, |window, _| window.try_find(other.clone()).is_none())
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find(chip.clone()).is_some(), "the match stays");
        assert!(window.try_find("source-filter-empty").is_none());
    });
    harness.read(cx, |window, cx| {
        window.press(select_all, cx);
        window.input("없는게시판이름", cx);
    });
    harness
        .until(cx, |window, _| {
            window.try_find("source-filter-empty").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find(chip.clone()).is_none());
        assert!(window.try_find(card.clone()).is_none(), "no card is left");
    });
    // Emptying the field brings every board back.
    harness.read(cx, |window, cx| {
        window.press(select_all, cx);
        window.press("backspace", cx);
    });
    harness
        .until(cx, |window, _| {
            window.try_find(other.clone()).is_some() && window.try_find(chip.clone()).is_some()
        })
        .await;
    harness.finish(cx).await;
}

/// #742 C11e: an open category's children start on their own indented line
/// under it, with its name as a path label and a break before the next
/// sibling category.
#[gpui_kit::test]
async fn open_board_categories_indent_their_children_under_a_path_label(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Boards),
            extensions: &[extensions::NOTICES],
            seed: Some(&|store, _| store.subscribe("me-general", true)),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            window.try_find("chip-b-me-general").is_some()
                && window.try_find("chip-g-sogang-eng").is_some()
                && window.try_find("chip-g-sogang-grad").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        let path = |name: &str| {
            window
                .find_all_by_role(Role::Label)
                .into_iter()
                .find(|node| node.value() == Some(name))
                .unwrap_or_else(|| panic!("the {name} path label"))
                .bounds()
        };
        let college = path("공과대학");
        assert!(path("단과대학").top() < college.top());
        assert!(path("기계공학과").top() > college.top());
        let root = window.find("chip-g-sogang-colleges").bounds();
        let first = path("단과대학");
        assert!(
            first.left() >= root.left() + px(15.),
            "the children's line is indented 16 px under the open category"
        );
        assert!(
            college.left() >= first.left() + px(15.),
            "a deeper open category indents its own children again"
        );
        let mechanical = path("기계공학과");
        assert!(
            mechanical.left() >= college.left() + px(15.),
            "each level adds its own indent"
        );
        let board = window.find("chip-b-me-general").bounds();
        assert!(
            board.top() >= mechanical.bottom(),
            "the board chip sits on its category's indented line"
        );
        // The next sibling category starts after the child block, not beside
        // its chips.
        let next = window.find("chip-g-sogang-grad").bounds();
        assert!(
            next.top() >= board.bottom(),
            "the next sibling category is on a line below the children"
        );
    });
    harness.finish(cx).await;
}

/// 데이터 및 정보 (#742 B20): one 보관 group holds 오래된 공지 정리 and
/// 저장 공간, whose folder opens in the file manager, and the 정보 group's
/// repository URL is a link.
#[gpui_kit::test]
async fn data_settings_groups_storage_and_links_the_repository(cx: &mut TestAppContext) {
    let harness = settings(cx, Pane::Data, &[]).await;
    harness.read(cx, |window, _| {
        let storage = window.find_by_label("보관");
        assert_eq!(storage.role(), Some(Role::Heading));
        assert!(window
            .find_all_by_role(Role::Label)
            .iter()
            .any(|label| label.value() == Some("저장 공간")));
        assert!(shown(window, "저장 공간 설명"));
        assert_eq!(window.find_by_label("폴더 보기").role(), Some(Role::Link));
        assert_eq!(
            window.find_by_label("github.com/Hiyabye/Rhythm").role(),
            Some(Role::Link)
        );
        let backup = window.find_by_label("백업 및 복원").bounds().top();
        let about = window.find_by_label("정보").bounds().top();
        assert!(storage.bounds().top() < backup && backup < about);
    });
    harness.finish(cx).await;
}

/// AI 에이전트 연결 (#585, #742 B20): the PATH command's state, then the
/// full command in the mono face, which the copy button puts on the
/// clipboard. Paths sit in each row's ⓘ, and one ⓘ on the 명령 group tells
/// what the agent can do. The launcher goes to the tests' own folder
/// (`cli::path_command`), never `~/.local/bin`, and the skill rows read the
/// tests' own home (`cli::skill`), never `~/.claude`.
#[gpui_kit::test]
async fn the_agent_pane_shows_and_copies_the_full_command(cx: &mut TestAppContext) {
    let harness = settings(cx, Pane::Agent, &[extensions::CLI]).await;
    let copy = "전체 명령 복사";
    harness.until(cx, |window, _| enabled(window, copy)).await;
    harness.read(cx, |window, cx| {
        assert_eq!(window.find_by_label(copy).role(), Some(Role::Button));
        assert_eq!(window.find_by_label("명령 설명").role(), Some(Role::Button));
        assert!(shown(window, "rhythm-validation 명령 설명"));
        let mut group = window.within("group-agent-command");
        let labels: Vec<_> = [0_usize, 1]
            .map(|index| {
                group
                    .within(("row", index))
                    .find("row-label")
                    .value()
                    .map(str::to_owned)
            })
            .into_iter()
            .collect();
        assert_eq!(
            labels,
            [
                Some("rhythm-validation 명령".to_string()),
                Some("전체 명령".to_string())
            ]
        );
        let details: Vec<_> = [0_usize, 1]
            .map(|index| {
                group
                    .within(("row", index))
                    .find(("row-detail", 0_usize))
                    .value()
                    .map(str::to_owned)
            })
            .into_iter()
            .collect();
        assert_eq!(details[0].as_deref(), Some("설치됨"));
        assert!(
            details[1]
                .as_deref()
                .is_some_and(|line| line.ends_with(" cli") && line.contains("rhythm")),
            "{:?}",
            details[1]
        );
        // The tests' home has no agent folder, so each agent's row says so;
        // where it would go sits in the row's ⓘ.
        let mut skills = window.within("group-agent-skill");
        let rows: Vec<_> = [0_usize, 1]
            .map(|index| {
                let row = skills.within(("row", index));
                [
                    row.find("row-label").value(),
                    row.find(("row-detail", 0_usize)).value(),
                ]
                .map(|text| text.map(str::to_owned))
            })
            .into_iter()
            .collect();
        assert_eq!(
            rows,
            [
                [
                    Some("Claude Code".to_string()),
                    Some("설치되지 않음".to_string())
                ],
                [Some("Codex".to_string()), Some("설치되지 않음".to_string())]
            ]
        );
        assert!(shown(window, "Claude Code 설명"));
        assert!(shown(window, "Codex 설명"));
        click_in(window, "page", copy, cx);
    });
    harness
        .until(cx, |window, _| {
            shown(window, crate::settings::agent::COPIED)
        })
        .await;
    let copied = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .expect("the full command was copied");
    assert!(
        copied.ends_with(" cli") && copied.contains("rhythm"),
        "{copied}"
    );
    harness.finish(cx).await;
    // The only test that writes a launcher; other tests only remove theirs.
    let _ = std::fs::remove_dir_all(crate::cli::path_command::test_folder());
}

/// 확장 기능's group titles, as their headings name them, top to bottom.
pub(super) fn extension_group_titles(window: &mut Window, column: &'static str) -> Vec<String> {
    const GROUPS: [&str; 4] = ["받아 볼 소식", "오늘 화면", "페이지", "연결과 자동화"];
    let mut found: Vec<_> = window
        .within(column)
        .find_all_by_role(Role::Heading)
        .into_iter()
        .filter_map(|heading| {
            let label = heading.label()?.to_owned();
            GROUPS
                .contains(&label.as_str())
                .then(|| (heading.bounds().top(), label))
        })
        .collect();
    found.sort_by(|a, b| a.0.partial_cmp(&b.0).expect("finite bounds"));
    found.into_iter().map(|(_, label)| label).collect()
}

/// The lines an extension's row shows: its name, then its detail lines.
fn extension_lines(window: &mut Window, id: &str) -> Vec<String> {
    window
        .within(gpui_kit::SharedString::from(format!("extension-{id}")))
        .find_all_by_role(Role::Label)
        .into_iter()
        .filter_map(|label| label.value().map(str::to_owned))
        .collect()
}

/// #742 D7: four groups in order; the features that need a source say so
/// until one is on.
#[gpui_kit::test]
async fn extensions_are_grouped_and_source_features_wait_for_a_source(cx: &mut TestAppContext) {
    use crate::settings::NEEDS_SOURCE;
    let harness = settings(cx, Pane::Extensions, &[]).await;
    const DEPENDENT: [&str; 5] = ["search", "saved", "recommendations", "week", "ai"];
    harness.read(cx, |window, _| {
        assert_eq!(
            extension_group_titles(window, "page"),
            ["받아 볼 소식", "오늘 화면", "페이지", "연결과 자동화"]
        );
        for id in DEPENDENT {
            assert!(
                extension_lines(window, id).contains(&NEEDS_SOURCE.to_owned()),
                "{id} waits for a source"
            );
            // Dimmed, not locked: it still switches.
            assert!(enabled(
                window,
                &format!("{} 사용 설정", extension_name(id))
            ));
        }
        for id in ["calendar", "studium", "meals", "proactive", "cli", "email"] {
            assert!(
                !extension_lines(window, id).contains(&NEEDS_SOURCE.to_owned()),
                "{id} needs no source"
            );
        }
        // Mail's and the agent's promises are in their ⓘ.
        assert!(shown(window, "메일 설명"));
        assert!(shown(window, "AI 에이전트 연결 설명"));
        assert_eq!(
            extension_lines(window, "search"),
            ["검색", NEEDS_SOURCE],
            "검색 has no line of its own"
        );
    });
    harness.read(cx, |window, cx| {
        click_in(window, "page", "사이버캠퍼스 사용 설정", cx)
    });
    harness
        .until(cx, |window, _| {
            window.find_by_label("사이버캠퍼스 사용 설정").checked() == Some(true)
                && enabled(window, "사이버캠퍼스 사용 설정")
        })
        .await;
    harness.read(cx, |window, _| {
        for id in DEPENDENT {
            assert!(
                !extension_lines(window, id).contains(&NEEDS_SOURCE.to_owned()),
                "{id} has its source"
            );
        }
        assert_eq!(extension_lines(window, "search"), ["검색"]);
        assert_eq!(
            extension_lines(window, "recommendations"),
            ["나를 위한 소식", "오늘 화면의 추천 공지"]
        );
    });
    harness.finish(cx).await;
}

fn extension_name(id: &str) -> &'static str {
    rhythm_core::extensions::declaration(id)
        .expect("a built-in extension")
        .display_name
}

/// #742 B18: an extension that owns a pane links to it while it is on.
#[gpui_kit::test]
async fn an_extension_links_to_its_pane_while_on(cx: &mut TestAppContext) {
    let harness = settings(cx, Pane::Extensions, &[extensions::RECOMMENDATIONS]).await;
    harness.read(cx, |window, _| {
        assert_eq!(
            window.find_by_label("관심사 설정 열기").role(),
            Some(Role::Link)
        );
        // Off, or without a pane of its own: no link.
        assert!(!shown(window, "AI 분류 설정 열기"));
        assert!(!shown(window, "게시판 설정 열기"));
        assert!(window
            .within("extension-search")
            .find_all_by_role(Role::Button)
            .is_empty());
    });
    harness.read(cx, |window, cx| {
        click_in(window, "page", "AI 분류 사용 설정", cx)
    });
    harness
        .until(cx, |window, _| shown(window, "AI 분류 설정 열기"))
        .await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "관심사 설정 열기", cx)
    });
    harness
        .until(cx, |window, _| {
            window
                .try_find("settings-pane-title")
                .is_some_and(|title| title.label() == Some("관심사"))
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(focused(window.find("settings-pane-title")));
    });
    harness.finish(cx).await;
}

/// #742 D12-11: 식단 on without 서강대학교 공지 says where menus come from
/// and offers to turn that on.
#[gpui_kit::test]
async fn meals_without_notices_offers_to_turn_them_on(cx: &mut TestAppContext) {
    use crate::settings::MEALS_NEED_NOTICES;
    let harness = settings(cx, Pane::Extensions, &[extensions::MEALS]).await;
    harness.read(cx, |window, _| {
        assert_eq!(
            extension_lines(window, "meals"),
            ["식단", MEALS_NEED_NOTICES]
        );
        assert!(enabled(window, "서강대학교 공지 켜기"));
    });
    harness.read(cx, |window, cx| {
        click_in(window, "page", "서강대학교 공지 켜기", cx)
    });
    harness
        .until(cx, |window, _| {
            window.find_by_label("서강대학교 공지 사용 설정").checked() == Some(true)
                && !shown(window, "서강대학교 공지 켜기")
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            extension_lines(window, "meals"),
            ["식단", "벨라르미노 학사 식당 메뉴"]
        );
    });
    assert!(harness
        .core(async |app| app.settings().snapshot().await)
        .extensions
        .iter()
        .any(|extension| extension.id == extensions::NOTICES && extension.enabled));
    harness.finish(cx).await;
}

/// #742 B19: the 공지 받기 bar names the last check once, beside an outline
/// button, and the failing list names each board with when it last had news.
#[gpui_kit::test]
async fn the_feed_settings_name_the_last_check_and_the_failing_boards(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Boards),
            extensions: &[extensions::NOTICES],
            seed: Some(&|store, board| {
                store.feed_status_with_boards_for_test(
                    "2026-11-29T00:00:00Z",
                    rhythm_core::storage::feed::FeedResult::Ok,
                    &[(board, Some("2026-11-20T03:00:00Z"), 4, true)],
                )
            }),
            ..Start::default()
        },
    )
    .await;
    let sources = harness.core(async |app| app.archive().sources().await);
    let failing = sources
        .iter()
        .find(|source| source.subscribed && source.feed.as_ref().is_some_and(|feed| feed.failing))
        .expect("the failing subscribed board");
    let failing_id = failing.definition.id.clone();
    let healthy = sources
        .iter()
        .find(|source| {
            source.definition.supported
                && source.definition.id != failing_id
                && source.definition.group == failing.definition.group
                && source.feed.as_ref().is_none_or(|feed| !feed.failing)
        })
        .expect("a healthy board in the same open card");
    let healthy_id = healthy.definition.id.clone();
    let failing_chip = format!("chip-b-{failing_id}");
    let healthy_chip = format!("chip-b-{healthy_id}");
    let status = harness.core(async |app| app.feed().status().await);
    let failing_name = status
        .failing_boards
        .first()
        .expect("the failing board is in the status")
        .name
        .clone();
    harness
        .until(cx, |window, _| {
            window.try_find("feed-failing").is_some()
                && window.try_find(failing_chip.clone()).is_some()
                && window.try_find(healthy_chip.clone()).is_some()
        })
        .await;
    let expected_row = format!(
        "{failing_name} · {} 이후 소식 없음",
        crate::clock::archive_date(
            Some("2026-11-20T03:00:00Z"),
            Some(crate::clock::ClockFormat::Twelve)
        )
    );
    harness.read(cx, |window, _| {
        let line = window.find("feed-state");
        assert_eq!(line.role(), Some(Role::Status));
        let label = line.label().expect("the check line");
        assert!(label.starts_with("마지막 확인 "), "{label}");
        assert!(!label.contains("기준"), "{label}");
        assert_eq!(window.find("feed-sync").label(), Some("지금 받기"));
        assert_eq!(
            window.find(("feed-failing-board", 0_usize)).label(),
            Some(expected_row.as_str())
        );
    });
    // Only the failing board carries the status button inside its chip.
    harness.read(cx, |window, _| {
        assert!(
            window
                .try_find(format!("board-info-{failing_id}"))
                .is_some(),
            "the failing board shows its status button"
        );
        assert!(
            window
                .try_find(format!("board-info-{healthy_id}"))
                .is_none(),
            "a healthy board keeps its chip to the toggle alone"
        );
    });
    harness.finish(cx).await;
}

/// #742 B19: the Cybercampus popover gives one state line, the two times,
/// skipped notices by title and no raw counters or URL.
#[gpui_kit::test]
async fn the_cybercampus_status_names_skipped_notices_by_title(cx: &mut TestAppContext) {
    use rhythm_core::archive::cybercampus::SOURCE_ID;
    use rhythm_core::archive::model::{ListingEntry, SourceStatus};
    let hash = "0".repeat(64);
    let seed_hash = hash.clone();
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Cybercampus),
            extensions: &[extensions::CYBERCAMPUS],
            seed: Some(&move |store, _| {
                store.subscribe(SOURCE_ID, true)?;
                store.source_progress(
                    SOURCE_ID,
                    SourceStatus::Completed,
                    1,
                    true,
                    2,
                    1,
                    0,
                    None,
                    true,
                )?;
                let entry = |id: &str, title: Option<&str>| ListingEntry {
                    external_id: id.into(),
                    url: "https://eclass.sogang.ac.kr/ilos/main.acl".into(),
                    pinned: false,
                    modified_at: None,
                    title: title.map(Into::into),
                };
                store.record_skipped(
                    SOURCE_ID,
                    &entry("A-1", Some("자료구조 중간고사 안내")),
                    false,
                    "본문을 읽지 못했습니다.",
                    &seed_hash,
                )?;
                store.record_skipped(
                    SOURCE_ID,
                    &entry("B-2", None),
                    false,
                    "본문을 해석하지 못했습니다.",
                    &seed_hash,
                )
            }),
            ..Start::default()
        },
    )
    .await;
    let trigger = "서강대학교 · 사이버캠퍼스 강의 공지 상태";
    harness
        .until(cx, |window, _| enabled(window, trigger))
        .await;
    harness.read(cx, |window, cx| click_in(window, "page", trigger, cx));
    harness
        .until(cx, |window, _| {
            window.try_find("skipped-cybercampus").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            window.find("board-state").value(),
            Some("완료 · 공개된 이전 공지 모두 가져옴")
        );
        assert!(window
            .find("마지막 시도")
            .value()
            .is_some_and(|value| value.starts_with("마지막 시도 ")));
        assert!(window
            .find("마지막 성공")
            .value()
            .is_some_and(|value| value.starts_with("마지막 성공 ")));
        assert!(
            window.try_find("최근 시도").is_none(),
            "the discovered/archived/failed counters are gone"
        );
        assert!(
            window
                .try_find_by_label("자료구조 중간고사 안내 원문 열기")
                .is_some(),
            "a skipped notice is named by its title"
        );
        assert!(
            window.try_find_by_label("공지 B-2 원문 열기").is_some(),
            "a row recorded without a title keeps its number"
        );
        assert!(window
            .try_find_by_label("자료구조 중간고사 안내 · 본문을 읽지 못했습니다.")
            .is_some());
        assert!(window
            .try_find_by_label("공지 B-2 · 본문을 해석하지 못했습니다.")
            .is_some());
        assert!(window.elements().iter().all(|node| {
            !node.label().is_some_and(|text| text.contains("https://"))
                && !node.value().is_some_and(|text| text.contains("https://"))
        }));
    });
    harness.finish(cx).await;
}

/// #742 C5: the power mode row left 일반, the automatic check lives in the
/// Cybercampus pane with explicit intervals and no pause, and both saved
/// values survive reopening the pane.
#[gpui_kit::test]
async fn cybercampus_automatic_check_lives_in_its_pane_and_persists(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Cybercampus),
            extensions: &[extensions::CYBERCAMPUS, extensions::PROACTIVE],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            window.try_find("scheduler-enabled").is_some()
                && window.try_find("cybercampus-save").is_some()
                && window
                    .try_find_by_label("서강대학교 · 사이버캠퍼스 강의 공지 상태")
                    .is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find_by_label("전원 모드").is_none());
        assert!(window.try_find_by_label("전원 모드 설명").is_none());
        assert!(window.try_find("scheduler-paused").is_none());
        let login = window.find("cybercampus-save").bounds();
        let board = window
            .find_by_label("서강대학교 · 사이버캠퍼스 강의 공지 상태")
            .bounds();
        let automatic = window.find("scheduler-enabled").bounds();
        assert!(
            login.top() < board.top() && board.top() < automatic.top(),
            "order should be 계정 → 강의 공지 → 자동 확인: {login:?} {board:?} {automatic:?}"
        );
        let heading = window.find("group-title-자동 확인");
        assert_eq!(heading.role(), Some(Role::Heading));
        assert_eq!(heading.label(), Some("자동 확인"));
        let switch = window.find("scheduler-enabled");
        assert_eq!(switch.role(), Some(Role::Switch));
        assert_eq!(switch.label(), Some("자동으로 확인"));
        assert!(window
            .find_all_by_role(Role::Label)
            .iter()
            .any(|label| label.value() == Some("자동으로 확인")));
        let interval = window.find_by_label("확인 간격");
        assert_eq!(interval.role(), Some(Role::ComboBox));
        assert_eq!(interval.value(), Some("30분"));
        assert!(window
            .find_all_by_role(Role::Label)
            .iter()
            .any(|label| label.value() == Some("확인 간격")));
    });
    harness
        .until(cx, |window, _| {
            window.try_find_by_label("자동 확인 설명").is_some()
        })
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        assert_eq!(
            window.find_by_label("자동 확인 설명").role(),
            Some(Role::Button)
        );
        window.press("escape", cx);
        let target = window.find("scheduler-enabled");
        click_on(window, &target, cx);
    });
    harness
        .until(cx, |window, _| {
            window.find("scheduler-enabled").checked() == Some(true) && enabled(window, "확인 간격")
        })
        .await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "확인 간격", cx);
    });
    harness.press(cx, "down");
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            window.find_by_label("확인 간격").value() == Some("1시간")
        })
        .await;
    let read = harness.core(async |app| app.proactive().snapshot().await);
    assert!(read.settings.scheduler_enabled);
    assert!(!read.settings.scheduler_paused);
    assert_eq!(read.settings.scheduler_interval_minutes, 60);

    // Leave and reopen the pane: both choices come back from the store.
    let open_pane = |harness: &Harness, cx: &mut TestAppContext, pane: &str| {
        harness.read(cx, |window, cx| {
            let button = window
                .find_all_by_label(pane)
                .into_iter()
                .find(|node| node.role() == Some(Role::Button))
                .expect("the pane button");
            click_on(window, &button, cx);
        });
        harness.settle_motion(cx);
    };
    open_pane(&harness, cx, "일반");
    harness.read(cx, |window, _| {
        assert_eq!(window.find("settings-pane-title").label(), Some("일반"));
        assert!(window.try_find_by_label("전원 모드").is_none());
    });
    open_pane(&harness, cx, "사이버캠퍼스");
    harness
        .until(cx, |window, _| {
            window.try_find("scheduler-enabled").is_some()
                && window.find("scheduler-enabled").checked() == Some(true)
                && window.find_by_label("확인 간격").value() == Some("1시간")
        })
        .await;
    harness.finish(cx).await;
}

/// The TA-course switch lives in the Cybercampus pane, starts off, persists,
/// hides the stored TA course while off, and puts it under the student courses
/// in the sidebar once on.
#[gpui_kit::test]
async fn cybercampus_ta_course_setting_toggles_and_persists(cx: &mut TestAppContext) {
    let course = |key: &str, name: &str, assistant: bool| CourseInput {
        key: key.into(),
        name: name.into(),
        year: 2026,
        term: "2".into(),
        assistant,
    };
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Cybercampus),
            extensions: &[extensions::CYBERCAMPUS],
            seed: Some(&|store, _| {
                store.subscribe("cybercampus", true)?;
                store.cybercampus_set_courses(
                    &[
                        course("student1", "자료구조", false),
                        course("ta1", "알고리즘", true),
                    ],
                    true,
                )
            }),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            window.try_find("cybercampus-ta").is_some()
                && window.try_find("course-student1").is_some()
        })
        .await;
    harness.read(cx, |window, cx| {
        let heading = window.find("group-title-조교 강좌");
        assert_eq!(heading.role(), Some(Role::Heading));
        assert_eq!(heading.label(), Some("조교 강좌"));
        assert!(window.try_find_by_label("조교 강좌 설명").is_some());
        let switch = window.find("cybercampus-ta");
        assert_eq!(switch.role(), Some(Role::Switch));
        assert_eq!(switch.label(), Some("조교 강좌 공지 받기"));
        assert_eq!(switch.checked(), Some(false));
        // Off: the stored TA course is not in the sidebar.
        assert!(window.try_find("course-ta1").is_none());
        click_on(window, &switch, cx);
    });
    harness
        .until(cx, |window, _| {
            window.find("cybercampus-ta").checked() == Some(true)
                && window.try_find("course-ta1").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        let student = window.find("course-student1");
        let ta = window.find("course-ta1");
        assert!(
            student.bounds().bottom() <= ta.bounds().top(),
            "TA courses should sit below the courses being taken"
        );
        assert_eq!(ta.label(), Some("조교 강좌 알고리즘"));
    });
    assert!(harness.core(async |app| app.cybercampus().ta_courses().await));

    // Reopen the pane: the saved setting comes back from the store.
    let open_pane = |harness: &Harness, cx: &mut TestAppContext, pane: &str| {
        harness.read(cx, |window, cx| {
            let button = window
                .find_all_by_label(pane)
                .into_iter()
                .find(|node| node.role() == Some(Role::Button))
                .expect("the pane button");
            click_on(window, &button, cx);
        });
        harness.settle_motion(cx);
    };
    open_pane(&harness, cx, "일반");
    open_pane(&harness, cx, "사이버캠퍼스");
    harness
        .until(cx, |window, _| {
            window
                .try_find("cybercampus-ta")
                .is_some_and(|switch| switch.checked() == Some(true))
                && window.try_find("course-ta1").is_some()
        })
        .await;
    harness.read(cx, |window, cx| {
        let switch = window.find("cybercampus-ta");
        click_on(window, &switch, cx);
    });
    harness
        .until(cx, |window, _| {
            window.find("cybercampus-ta").checked() == Some(false)
                && window.try_find("course-ta1").is_none()
        })
        .await;
    assert!(!harness.core(async |app| app.cybercampus().ta_courses().await));
    harness.finish(cx).await;
}

/// #742 C5: the automatic check shows only while both extensions are on.
#[gpui_kit::test]
async fn cybercampus_automatic_check_needs_both_extensions(cx: &mut TestAppContext) {
    let harness = settings(cx, Pane::Cybercampus, &[extensions::CYBERCAMPUS]).await;
    harness
        .until(cx, |window, _| {
            window.try_find("cybercampus-save").is_some()
                && window
                    .try_find_by_label("서강대학교 · 사이버캠퍼스 강의 공지 상태")
                    .is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("scheduler-enabled").is_none());
        assert!(window.try_find("group-title-자동 확인").is_none());
    });
    harness.finish(cx).await;
}

/// #742 B21: the notification card has its own 알림 heading, and 알림 기록
/// stays below it.
#[gpui_kit::test]
async fn the_notification_card_has_an_alarm_heading(cx: &mut TestAppContext) {
    let harness = settings(cx, Pane::Notifications, &[extensions::PROACTIVE]).await;
    harness
        .until(cx, |window, _| window.try_find("quiet-hours").is_some())
        .await;
    harness.read(cx, |window, _| {
        let heading = window.find("group-title-알림");
        assert_eq!(heading.role(), Some(Role::Heading));
        assert_eq!(heading.label(), Some("알림"));
        assert!(window.try_find("group-title-시작과 종료").is_some());
        assert!(window.try_find("group-title-자동 동기화").is_none());
    });
    harness.finish(cx).await;
}
