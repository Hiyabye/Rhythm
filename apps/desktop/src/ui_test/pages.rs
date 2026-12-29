//! Offline flows for the meals, Cybercampus and Studium surfaces.

use super::*;
use crate::nav::Pane;
use jiff::{civil::Date, Timestamp, ToSpan as _};
use rhythm_core::storage::meals::{Meal, MealCell, MealDay, MealStatus, MealWeek};

pub(super) fn seed_week(store: &Store, _: &str) -> Result<(), String> {
    let today = crate::clock::KST.to_datetime(Timestamp::now()).date();
    let monday = today - i64::from(today.weekday().to_monday_zero_offset()).days();
    let meal = |name: &str| Meal {
        status: MealCell::Available,
        items: vec![name.into()],
        time: None,
    };
    let days = (0..7)
        .map(|offset| MealDay {
            day: (monday + offset.days()).to_string(),
            breakfast_korean: meal(&format!("김치찌개 {}", offset + 1)),
            breakfast_simple: meal("샌드위치"),
            cup_rice: meal("참치덮밥"),
            dinner: meal("불고기"),
        })
        .collect();
    store.meal_week_for_test(MealWeek {
        week: monday.to_string(),
        source_id: "dorm-menu".into(),
        external_id: "ui-test-menu".into(),
        image_url: "https://www.sogang.ac.kr/menu.jpg".into(),
        status: MealStatus::Ok,
        low_resolution: false,
        days,
        breakfast_common: Some(meal("시리얼")),
        drinks: Some(meal("우유")),
    })
}

#[gpui_kit::test]
async fn meals_is_opt_in_and_explains_the_missing_menu_when_notices_are_off(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx, Start::default()).await;
    harness.read(cx, |window, cx| {
        assert!(window.within("sidebar").try_find_by_label("식단").is_none());
        open_page(window, "설정", cx);
    });
    harness.read(cx, |window, cx| click(window, "확장 기능", cx));
    harness.read(cx, |window, cx| {
        click_in(window, "page", "식단 사용 설정", cx)
    });
    harness
        .until(cx, |window, _| {
            window.within("sidebar").try_find_by_label("식단").is_some()
        })
        .await;
    harness.read(cx, |window, cx| open_page(window, "식단", cx));
    harness
        .until(cx, |window, _| {
            window.try_find("meals-empty-title").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        let empty = window.find("meals-empty-title");
        assert_eq!(empty.role(), Some(Role::Heading));
        assert_eq!(empty.label(), Some("이번 주 식단이 아직 없습니다"));
        let note = window.find("meals-note");
        assert_eq!(note.role(), Some(Role::Note));
        assert_eq!(
            note.label(),
            Some("서강대학교 공지가 꺼져 있어 새 메뉴표를 받지 않습니다.")
        );
        assert_eq!(window.find_by_label("식단 설명").role(), Some(Role::Button));
        assert!(window.try_find("meal-days").is_none());
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn meal_tabs_open_on_today_and_follow_arrow_home_and_end_keys(cx: &mut TestAppContext) {
    let harness = meals(cx).await;
    let today = harness.core(async |app| app.meals().weeks().await).today;
    let index = today
        .parse::<Date>()
        .unwrap()
        .weekday()
        .to_monday_zero_offset() as usize;
    harness.read(cx, |window, cx| {
        let current = window.find(("meal-tab", index));
        assert_eq!(current.role(), Some(Role::Tab));
        assert_eq!(current.selected(), Some(true));
        assert!(current.label().unwrap().ends_with(" (오늘)"));
        click_on(window, &current, cx);
    });
    let next = (index + 1) % 7;
    for (key, index) in [
        ("right", next),
        ("home", 0),
        ("left", 6),
        ("home", 0),
        ("end", 6),
    ] {
        harness.press(cx, key);
        harness.read(cx, |window, _| {
            let tab = window.find(("meal-tab", index));
            assert_eq!(tab.selected(), Some(true));
            assert!(focused(tab.clone()));
            assert_eq!(window.find("meal-panel").label(), tab.label());
            let dish = format!("조식 · 한식: 김치찌개 {}", index + 1);
            assert_eq!(
                window.within("meal-panel").find_by_label(&dish).role(),
                Some(Role::ListItem)
            );
        });
    }
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn only_the_selected_meal_day_is_a_tab_stop(cx: &mut TestAppContext) {
    let harness = meals(cx).await;
    harness.read(cx, |window, cx| window.click(("meal-tab", 2_usize), cx));
    harness.read(cx, |window, _| {
        assert!(focused(window.find(("meal-tab", 2_usize))))
    });
    harness.press(cx, "tab");
    harness.read(cx, |window, _| {
        assert!(!window
            .within("meal-days")
            .find_all_by_role(Role::Tab)
            .into_iter()
            .any(focused));
    });
    harness.press(cx, "shift-tab");
    harness.read(cx, |window, _| {
        assert!(focused(window.find(("meal-tab", 2_usize))))
    });
    harness.finish(cx).await;
}

async fn meals(cx: &mut TestAppContext) -> Harness {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Meals,
            extensions: &[extensions::MEALS],
            seed: Some(&seed_week),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| window.try_find("meal-panel").is_some())
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            window.within("meal-days").find_all_by_role(Role::Tab).len(),
            7
        );
    });
    harness
}

#[gpui_kit::test]
async fn cybercampus_blocks_a_hangul_password_before_submission(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Cybercampus),
            extensions: &[extensions::CYBERCAMPUS],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| enabled(window, "사이버캠퍼스 아이디(학번)"))
        .await;
    harness.read(cx, |window, cx| {
        click(window, "사이버캠퍼스 아이디(학번)", cx);
        window.input("20260000", cx);
        click(window, "사이버캠퍼스 비밀번호", cx);
        window.input("한글", cx);
    });
    harness.read(cx, |window, _| {
        let alert = window.find("cybercampus-hangul");
        assert_eq!(alert.role(), Some(Role::Alert));
        assert_eq!(
            alert.label(),
            Some("비밀번호에 한글이 들어 있습니다. 영문 입력으로 바꿔 입력해 주세요.")
        );
        assert_eq!(window.find("cybercampus-save").disabled(), Some(true));
    });
    // Never activate the login button. A regression could make it submit.
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn cybercampus_drops_line_breaks_from_a_pasted_password(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Cybercampus),
            extensions: &[extensions::CYBERCAMPUS],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| enabled(window, "사이버캠퍼스 비밀번호"))
        .await;
    harness.read(cx, |window, cx| {
        click(window, "사이버캠퍼스 비밀번호", cx);
        paste(window, "pa ss\r\n", cx);
    });
    let view = harness.view.clone();
    let password = harness.read(cx, |_, cx| {
        let view = view.upgrade().expect("the main window is open");
        let panes = view.read(cx).board_panes().expect("the pane is open");
        panes.sources.read(cx).login_password_for_test(cx)
    });
    assert_eq!(password.as_deref(), Some("pa ss"));
    // Never activate the login button.
    harness.finish(cx).await;
}

fn subscribe_cybercampus(store: &Store, _: &str) -> Result<(), String> {
    store.subscribe(rhythm_core::archive::cybercampus::SOURCE_ID, true)
}

/// The 사이버캠퍼스 pane with its board subscribed, once the login form has
/// read whether a login is saved (its first detail line).
async fn cybercampus_pane(cx: &mut TestAppContext, login: bool) -> Harness {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Cybercampus),
            extensions: &[extensions::CYBERCAMPUS],
            seed: Some(&subscribe_cybercampus),
            cybercampus_login: login,
            ..Start::default()
        },
    )
    .await;
    let expected = if login {
        "20260001 계정 저장됨"
    } else {
        "저장된 로그인 없음"
    };
    harness
        .until(cx, |window, _| {
            // `within` panics while the pane still shows its loading line.
            window.try_find("cybercampus-save").is_some()
                && window
                    .within("cybercampus-login")
                    .try_find(("row-detail", 0_usize))
                    .is_some_and(|detail| detail.value() == Some(expected))
        })
        .await;
    harness
}

#[gpui_kit::test]
async fn cybercampus_jobs_wait_for_a_saved_login(cx: &mut TestAppContext) {
    let harness = cybercampus_pane(cx, false).await;
    harness.read(cx, |window, _| {
        // Subscribed and idle, as in the next test: only the missing login
        // holds them back.
        assert_eq!(window.find("collect-refresh").disabled(), Some(true));
        assert_eq!(window.find("collect-resources").disabled(), Some(true));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn cybercampus_jobs_start_with_a_saved_login(cx: &mut TestAppContext) {
    let harness = cybercampus_pane(cx, true).await;
    harness
        .until(cx, |window, _| enabled(window, "지금 받기"))
        .await;
    harness.read(cx, |window, _| {
        assert_ne!(window.find("collect-refresh").disabled(), Some(true));
        assert_ne!(window.find("collect-resources").disabled(), Some(true));
    });
    // Never press them: a job would reach for eClass.
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_empty_tasks_page_opens_the_cybercampus_pane(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Tasks,
            extensions: &[extensions::CYBERCAMPUS],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            window.try_find("tasks-empty-title").is_some()
        })
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        // Never fetched: the page asks to connect, its toolbar names the
        // empty freshness, and the explanation is the title's ⓘ.
        assert_eq!(
            window.find("tasks-empty-title").label(),
            Some("사이버캠퍼스에 연결하세요")
        );
        assert_eq!(window.find("tasks-fetched").value(), Some("아직 받지 않음"));
        let refresh = window.find("tasks-refresh");
        assert_eq!(refresh.role(), Some(Role::Button));
        assert_eq!(refresh.label(), Some("지금 받기"));
        assert_ne!(refresh.disabled(), Some(true));
        assert_eq!(
            window.find_by_label("과제·마감 설명").role(),
            Some(Role::Button)
        );
        assert!(window
            .try_find("제출은 사이버캠퍼스에서 해 주세요.")
            .is_none());
        click(window, "과제·마감 설명", cx);
    });
    harness
        .until(cx, |window, _| {
            window.try_find_by_label(crate::tasks::HINT).is_some()
        })
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        // The title sits at the page's left edge, so its ⓘ opens to the
        // right rather than centred over the sidebar (#766).
        let button = window.find_by_label("과제·마감 설명").bounds();
        let text = window.find_by_label(crate::tasks::HINT).bounds();
        assert!(
            text.left() > button.left(),
            "the popover's text {text:?} starts right of the ⓘ {button:?}"
        );
        window.press("escape", cx);
    });
    harness
        .until(cx, |window, _| {
            window.try_find_by_label(crate::tasks::HINT).is_none()
        })
        .await;
    harness.read(cx, |window, cx| {
        let button = window.find("tasks-settings");
        assert_eq!(button.role(), Some(Role::Button));
        assert_eq!(button.label(), Some("사이버캠퍼스 설정 열기"));
        click(window, "사이버캠퍼스 설정 열기", cx);
    });
    harness
        .until(cx, |window, _| {
            window.try_find("cybercampus-save").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("tasks-settings").is_none());
        let title = window.find("settings-pane-title");
        assert!(focused(title.clone()));
        assert_eq!(title.label(), Some("사이버캠퍼스"));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn studium_opens_with_targets_and_automatic_checks_off(cx: &mut TestAppContext) {
    let harness = studium(cx).await;
    let stored = harness.core(async |app| app.studium().snapshot().await);
    harness.read(cx, |window, _| {
        let group = window.find("studium-targets");
        assert_eq!(group.role(), Some(Role::Group));
        let targets = window
            .within("studium-targets")
            .find_all_by_role(Role::CheckBox);
        assert_eq!(targets.len(), stored.rooms.len());
        // The capacity is named as a capacity, not a count of free seats.
        assert_eq!(targets[0].label(), Some("로욜라 인벤툼 I, 전체 113석"));
        assert_eq!(
            targets
                .iter()
                .filter(|room| room.checked() == Some(true))
                .count(),
            1
        );
        assert!(enabled(window, "자동 확인 시작"));
        assert_eq!(window.find_by_label("간격 저장").disabled(), Some(true));
    });
    assert!(!stored.running);
    assert!(!stored.automatic.active);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn studium_rejects_an_invalid_interval_and_saves_a_valid_one_without_lookup(
    cx: &mut TestAppContext,
) {
    let harness = studium(cx).await;
    const FIELD: &str = "자동 확인 간격 (2–60분)";
    let select_all = harness.read(cx, |_, cx| {
        if cx.platform_info().is_mac() {
            "cmd-a"
        } else {
            "ctrl-a"
        }
    });
    harness.read(cx, |window, cx| {
        click_in(window, "page", FIELD, cx);
        window.press(select_all, cx);
        window.input("1", cx);
    });
    harness.read(cx, |window, _| {
        assert!(shown(window, "2부터 60 사이의 정수를 입력해 주세요."));
        assert_eq!(window.find_by_label("간격 저장").disabled(), Some(true));
    });
    harness.read(cx, |window, cx| {
        window.press(select_all, cx);
        window.input("17", cx);
    });
    harness.read(cx, |window, cx| {
        assert_eq!(window.find_by_label(FIELD).value(), Some("17"));
        assert!(enabled(window, "간격 저장"));
        click_in(window, "page", "간격 저장", cx);
    });
    harness
        .until(cx, |window, _| {
            window.find_by_label(FIELD).value() == Some("17")
                && window.find_by_label("간격 저장").disabled() == Some(true)
                && enabled(window, "자동 확인 시작")
        })
        .await;
    let stored = harness.core(async |app| app.studium().snapshot().await);
    assert_eq!(stored.automatic.interval_minutes, 17);
    assert!(!stored.running);
    assert!(!stored.automatic.active);
    harness.finish(cx).await;
}

async fn studium(cx: &mut TestAppContext) -> Harness {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Studium,
            extensions: &[extensions::STUDIUM],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| enabled(window, "자동 확인 간격 (2–60분)"))
        .await;
    harness
}

/// On a wide window the single-column pages stop at one right edge,
/// `spacing::CONTENT_MAX` from the content's left edge (#742 B2): a list
/// row's save button stays near its title, the tasks page's empty state
/// centres in that width and the 열람실 room card ends there.
#[gpui_kit::test]
async fn single_column_pages_stop_at_the_content_width(cx: &mut TestAppContext) {
    use crate::theme::spacing;
    use gpui_kit::{px, size, Pixels};

    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[
                extensions::NOTICES,
                extensions::CYBERCAMPUS,
                extensions::STUDIUM,
            ],
            notices: &NOTICES,
            ..Start::default()
        },
    )
    .await;
    cx.simulate_window_resize(harness.window, size(px(1600.), px(900.)));
    // The content's left edge: the page column's padding at this width.
    let left = |window: &mut Window| window.find("page").bounds().left() + spacing::CONTENT_X;
    let near = |actual: Pixels, expected: Pixels, what: &str| {
        assert!(
            (actual - expected).abs() <= px(1.),
            "{what} at {actual:?}, expected {expected:?}"
        );
    };

    let save = format!("{} 보관함에 저장", NOTICES[0]);
    harness.until(cx, |window, _| shown(window, &save)).await;
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        let edge = left(window) + spacing::CONTENT_MAX;
        // The row's actions sit 4 px inside its right edge.
        let button = window.find_by_label(&save).bounds();
        near(
            button.right(),
            edge - px(4.),
            "the save button's right edge",
        );
    });

    harness.read(cx, |window, cx| open_page(window, "과제·마감", cx));
    harness
        .until(cx, |window, _| {
            window.try_find("tasks-empty-title").is_some()
        })
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        let centre = left(window) + spacing::CONTENT_MAX / 2.;
        let title = window.find("tasks-empty-title").bounds();
        near(title.center().x, centre, "the empty tasks title's centre");
    });

    harness.read(cx, |window, cx| open_page(window, "열람실", cx));
    harness
        .until(cx, |window, _| window.try_find("studium-targets").is_some())
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        let edge = left(window) + spacing::CONTENT_MAX;
        let card = window.find("studium-targets").bounds();
        near(card.right(), edge, "the room card's right edge");
    });
    harness.finish(cx).await;
}
