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
async fn meals_without_notices_offer_to_turn_them_on(cx: &mut TestAppContext) {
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
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        let empty = window.find("meals-empty-title");
        assert_eq!(empty.role(), Some(Role::Heading));
        assert_eq!(
            empty.label(),
            Some("서강대학교 공지를 켜야 식단을 받을 수 있습니다")
        );
        assert!(window.try_find("meals-empty-text").is_none());
        // The empty state carries the way to turn notices on; the note
        // would repeat it.
        assert!(window.try_find("meals-note").is_none());
        let action = window.find("meals-enable-notices");
        assert_eq!(action.role(), Some(Role::Button));
        assert_eq!(action.label(), Some("확장 기능 설정 열기"));
        assert_eq!(window.find_by_label("식단 설명").role(), Some(Role::Button));
        assert!(window.try_find("meal-days").is_none());
        click(window, "확장 기능 설정 열기", cx);
    });
    harness
        .until(cx, |window, _| {
            window.try_find("settings-pane-title").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        let title = window.find("settings-pane-title");
        assert!(focused(title.clone()));
        assert_eq!(title.label(), Some("확장 기능"));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn meals_with_notices_and_no_week_explain_the_menus(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Meals,
            extensions: &[extensions::NOTICES, extensions::MEALS],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            window.try_find("meals-empty-title").is_some()
        })
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        let empty = window.find("meals-empty-title");
        assert_eq!(empty.role(), Some(Role::Heading));
        assert_eq!(empty.label(), Some("이번 주 식단이 아직 없습니다"));
        assert_eq!(
            window.find("meals-empty-text").value(),
            Some("학사 식당 메뉴표가 올라오면 자동으로 받아 옵니다.")
        );
        assert!(window.try_find("meals-note").is_none());
        assert!(window.try_find("meals-enable-notices").is_none());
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

#[gpui_kit::test]
async fn the_meals_toolbar_names_the_cafeteria_and_the_off_notices_note_links_to_settings(
    cx: &mut TestAppContext,
) {
    let harness = meals(cx).await;
    let today = harness.core(async |app| app.meals().weeks().await).today;
    let today = today.parse::<Date>().unwrap();
    let monday = today - i64::from(today.weekday().to_monday_zero_offset()).days();
    let sunday = monday + 6.days();
    let expected = format!(
        "벨라르미노 학사 · {}/{} – {}/{}",
        monday.month(),
        monday.day(),
        sunday.month(),
        sunday.day()
    );
    harness.read(cx, |window, _| {
        let heading = window.find("meals-week");
        assert_eq!(heading.role(), Some(Role::Heading));
        assert_eq!(heading.label(), Some(expected.as_str()));
        let note = window.find("meals-note");
        assert_eq!(note.role(), Some(Role::Note));
        assert_eq!(
            note.label(),
            Some("서강대학교 공지가 꺼져 있어 새 메뉴표를 받지 않습니다.")
        );
        assert_eq!(window.find("meals-settings").role(), Some(Role::Button));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_closed_meal_day_shows_one_line_and_keeps_only_weekly_rows(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Meals,
            extensions: &[extensions::NOTICES, extensions::MEALS],
            seed: Some(&seed_closed_day),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| window.try_find("meal-panel").is_some())
        .await;
    harness.read(cx, |window, cx| window.click(("meal-tab", 0_usize), cx));
    harness.read(cx, |window, _| {
        let closed = window.find("meal-closed");
        assert_eq!(closed.role(), Some(Role::Label));
        assert_eq!(closed.value(), Some("이 날은 식당을 운영하지 않습니다."));
        let rows = window.within("meal-rows").find_all_by_role(Role::ListItem);
        let labels: Vec<_> = rows
            .iter()
            .filter_map(|row| row.label())
            .map(str::to_owned)
            .collect();
        assert_eq!(labels, ["조식 · 공통 (매일): 시리얼", "음료 (매일): 우유"]);
        assert!(window.try_find("meal-closed").is_some());
    });
    harness.finish(cx).await;
}

/// Moves the window's clock to a KST wall time today; core's today stays
/// the real KST date, which the shifted time is chosen to match.
struct TestClock;

impl TestClock {
    fn at(hour: i8, minute: i8) -> Self {
        let now = Timestamp::now();
        let today = crate::clock::KST.to_datetime(now).date();
        let target = today
            .at(hour, minute, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::fixed(crate::clock::KST))
            .unwrap();
        crate::clock::TEST_SHIFT.set(target.timestamp() - now);
        Self
    }
}

impl Drop for TestClock {
    fn drop(&mut self) {
        crate::clock::TEST_SHIFT.set(jiff::SignedDuration::ZERO);
    }
}

async fn assert_next_marker(
    cx: &mut TestAppContext,
    hour: i8,
    minute: i8,
    expected: impl Fn(usize) -> String,
) {
    let _clock = TestClock::at(hour, minute);
    let harness = meals(cx).await;
    let today = harness.core(async |app| app.meals().weeks().await).today;
    let index = today
        .parse::<Date>()
        .unwrap()
        .weekday()
        .to_monday_zero_offset() as usize;
    let marked = |window: &mut Window| -> Vec<String> {
        window
            .within("meal-rows")
            .find_all_by_role(Role::ListItem)
            .into_iter()
            .filter_map(|row| row.label().map(str::to_owned))
            .filter(|label| label.ends_with(", 다음"))
            .collect()
    };
    harness.read(cx, |window, _| {
        assert_eq!(marked(window), [expected(index)]);
    });
    // Only today's tab marks the next meal.
    let other = (index + 1) % 7;
    harness.read(cx, |window, cx| window.click(("meal-tab", other), cx));
    harness.read(cx, |window, _| {
        let marked = marked(window);
        assert!(marked.is_empty(), "another day carried 다음: {marked:?}");
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_next_meal_marker_marks_breakfast_before_ten(cx: &mut TestAppContext) {
    assert_next_marker(cx, 9, 0, |day| {
        format!("조식 · 한식: 김치찌개 {}, 다음", day + 1)
    })
    .await;
}

#[gpui_kit::test]
async fn the_next_meal_marker_marks_cup_rice_before_two(cx: &mut TestAppContext) {
    assert_next_marker(cx, 12, 0, |_| "컵밥: 참치덮밥, 다음".into()).await;
}

#[gpui_kit::test]
async fn the_next_meal_marker_marks_dinner_after_two(cx: &mut TestAppContext) {
    assert_next_marker(cx, 15, 0, |_| "석식: 불고기, 다음".into()).await;
}

/// The current week with Monday closed and the weekly rows printed.
fn seed_closed_day(store: &Store, _: &str) -> Result<(), String> {
    let today = crate::clock::KST.to_datetime(Timestamp::now()).date();
    let monday = today - i64::from(today.weekday().to_monday_zero_offset()).days();
    let meal = |name: &str| Meal {
        status: MealCell::Available,
        items: vec![name.into()],
        time: None,
    };
    let closed = || Meal {
        status: MealCell::Closed,
        items: Vec::new(),
        time: None,
    };
    let days = (0..7)
        .map(|offset| {
            let closed_day = offset == 0;
            MealDay {
                day: (monday + offset.days()).to_string(),
                breakfast_korean: if closed_day {
                    closed()
                } else {
                    meal(&format!("김치찌개 {}", offset + 1))
                },
                breakfast_simple: if closed_day {
                    closed()
                } else {
                    meal("샌드위치")
                },
                cup_rice: if closed_day {
                    closed()
                } else {
                    meal("참치덮밥")
                },
                dinner: if closed_day {
                    closed()
                } else {
                    meal("불고기")
                },
            }
        })
        .collect();
    store.meal_week_for_test(MealWeek {
        week: monday.to_string(),
        source_id: "dorm-menu".into(),
        external_id: "ui-test-closed-menu".into(),
        image_url: "https://www.sogang.ac.kr/menu.jpg".into(),
        status: MealStatus::Ok,
        low_resolution: false,
        days,
        breakfast_common: Some(meal("시리얼")),
        drinks: Some(meal("우유")),
    })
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
async fn studium_opens_answer_first_with_checks_off(cx: &mut TestAppContext) {
    let harness = studium(cx).await;
    let stored = harness.core(async |app| app.studium().snapshot().await);
    harness.read(cx, |window, _| {
        assert!(window.try_find("studium-toolbar").is_some());
        assert!(enabled(window, "지금 확인"));
        let switch = window.find("studium-automatic-switch");
        assert_eq!(switch.role(), Some(Role::Switch));
        assert_eq!(switch.label(), Some("자동 확인"));
        assert_eq!(switch.checked(), Some(false));
        assert!(studium_status(
            window,
            "studium-automatic-status",
            "자동 확인이 꺼져 있습니다."
        ));
        let rows = window
            .within("studium-rooms")
            .find_all_by_role(Role::ListItem);
        assert_eq!(rows.len(), stored.preferences.room_ids.len());
        let selected = rows
            .iter()
            .filter(|row| row.selected() == Some(true))
            .count();
        assert_eq!(selected, 1);
        // Configuration lives in 설정 › 열람실, not on the answer page.
        for gone in [
            "확인할 열람실",
            "선호 좌석 번호",
            "알림을 보낼 최소 빈 좌석 수",
            "자동 확인 간격 선택",
        ] {
            assert!(!shown(window, gone), "{gone} is not on the page");
        }
    });
    assert!(!stored.running);
    assert!(!stored.automatic.active);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn studium_room_rows_switch_the_shown_room_without_a_lookup(cx: &mut TestAppContext) {
    let harness = studium_with_rooms(cx, &["5", "6"]).await;
    harness.read(cx, |window, cx| {
        let row = window.find("studium-room-6");
        assert_eq!(row.role(), Some(Role::ListItem));
        assert_eq!(row.selected(), Some(false));
        click_on(window, &row, cx);
    });
    harness
        .until(cx, |window, _| {
            window.find("studium-room-6").selected() == Some(true)
                && window.find("studium-room-5").selected() == Some(false)
                && window.find("studium-room-title").label() == Some("K관 열람실")
        })
        .await;
    let stored = harness.core(async |app| app.studium().snapshot().await);
    assert_eq!(stored.preferences.view_room, "6");
    assert!(!stored.running && !stored.automatic.active);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn studium_settings_rooms_save_on_toggle_and_keep_one_checked(cx: &mut TestAppContext) {
    let harness = studium_settings(cx, &["5"], &[extensions::STUDIUM]).await;
    // Room 5 is 로욜라 인벤툼 II (102석); room 19 is 로욜라 인벤툼 I (113석).
    const SELECTED: &str = "로욜라 인벤툼 II, 전체 102석";
    const OTHER: &str = "로욜라 인벤툼 I, 전체 113석";
    let stored = harness.core(async |app| app.studium().snapshot().await);
    assert_eq!(stored.preferences.room_ids, ["5"]);
    harness.read(cx, |window, _| {
        let boxes = window
            .within("group-studium-rooms")
            .find_all_by_role(Role::CheckBox);
        assert_eq!(boxes.len(), 7);
        assert_eq!(window.find_by_label(SELECTED).checked(), Some(true));
        assert_eq!(window.find_by_label(OTHER).checked(), Some(false));
        assert_eq!(
            window.find_by_label(SELECTED).disabled(),
            Some(true),
            "the last checked room cannot be unchecked"
        );
    });
    harness.read(cx, |window, cx| click_in(window, "page", OTHER, cx));
    harness
        .until(cx, |window, _| {
            window.find_by_label(OTHER).checked() == Some(true)
                && window.find_by_label(SELECTED).disabled() != Some(true)
                && window
                    .try_find("save-notice")
                    .is_some_and(|notice| notice.label() == Some("확인할 열람실을 저장했습니다."))
        })
        .await;
    let stored = harness.core(async |app| app.studium().snapshot().await);
    assert_eq!(stored.preferences.room_ids, ["19", "5"]);
    assert_eq!(stored.preferences.view_room, "5");
    harness.read(cx, |window, cx| click_in(window, "page", SELECTED, cx));
    harness
        .until(cx, |window, _| {
            window.find_by_label(SELECTED).checked() == Some(false)
                && window.find_by_label(OTHER).disabled() == Some(true)
        })
        .await;
    let stored = harness.core(async |app| app.studium().snapshot().await);
    assert_eq!(stored.preferences.room_ids, ["19"]);
    assert_eq!(
        stored.preferences.view_room, "19",
        "the shown room moves to the remaining selection"
    );
    assert!(!stored.running && !stored.automatic.active);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn studium_settings_interval_preset_saves_on_pick_without_a_lookup(cx: &mut TestAppContext) {
    let harness = studium_settings(cx, &["5"], &[extensions::STUDIUM]).await;
    let stored = harness.core(async |app| app.studium().snapshot().await);
    assert_eq!(stored.automatic.interval_minutes, 5);
    harness.read(cx, |window, cx| {
        click_in(window, "page", "자동 확인 간격 선택", cx)
    });
    harness
        .until(cx, |window, _| shown(window, "10분마다"))
        .await;
    harness.read(cx, |window, cx| click(window, "10분마다", cx));
    harness
        .until(cx, |window, _| {
            window
                .try_find("save-notice")
                .is_some_and(|notice| notice.label() == Some("자동 확인 간격을 저장했습니다."))
        })
        .await;
    let stored = harness.core(async |app| app.studium().snapshot().await);
    assert_eq!(stored.automatic.interval_minutes, 10);
    assert!(!stored.running && !stored.automatic.active);
    // No input field or save button for the interval remains.
    harness.read(cx, |window, _| {
        assert!(window
            .try_find_by_label("자동 확인 간격 (2–60분)")
            .is_none());
        assert!(window.try_find_by_label("간격 저장").is_none());
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn studium_settings_favorites_save_explicitly_and_confirm_with_the_shared_notice(
    cx: &mut TestAppContext,
) {
    let harness = studium_settings(cx, &["5"], &[extensions::STUDIUM]).await;
    const FIELD: &str = "선호 좌석 번호 입력";
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label(FIELD).value(), Some(""));
        assert!(window.try_find_by_label("선호 좌석 저장").is_none());
        assert!(window.try_find_by_label("선호 좌석 변경 취소").is_none());
        // The field reads as typing a few numbers, not a full-width form.
        assert!(window.find_by_label(FIELD).bounds().size.width <= gpui_kit::px(200.));
    });
    harness.read(cx, |window, cx| {
        click_in(window, "page", FIELD, cx);
        window.input("42, 7", cx);
    });
    harness
        .until(cx, |window, _| enabled(window, "선호 좌석 저장"))
        .await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "선호 좌석 저장", cx)
    });
    harness
        .until(cx, |window, _| {
            window
                .try_find("save-notice")
                .is_some_and(|notice| notice.label() == Some("선호 좌석을 저장했습니다."))
                && window.try_find_by_label("선호 좌석 저장").is_none()
                && window
                    .try_find("studium-favorites-availability")
                    .is_some_and(|node| {
                        node.label() == Some("선호 좌석의 빈자리를 아직 확인하지 않았습니다.")
                    })
        })
        .await;
    let stored = harness.core(async |app| app.studium().snapshot().await);
    assert_eq!(
        stored.favorites.get("5").map(Vec::as_slice),
        Some(&[7, 42][..])
    );
    assert!(!stored.running && !stored.automatic.active);
    // Reopening the pane shows the saved numbers and no editing controls.
    harness.read(cx, |window, cx| open_page(window, "오늘", cx));
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("오늘"))
        .await;
    harness.read(cx, |window, cx| open_page(window, "설정", cx));
    harness
        .until(cx, |window, _| {
            window
                .try_find_by_label(FIELD)
                .is_some_and(|field| field.value() == Some("7, 42"))
        })
        .await;
    harness.finish(cx).await;
}

fn studium_status(window: &Window, id: &'static str, label: &str) -> bool {
    window
        .try_find(id)
        .is_some_and(|node| node.role() == Some(Role::Status) && node.label() == Some(label))
}

#[gpui_kit::test]
async fn studium_settings_alert_kind_saves_on_pick_and_hides_the_minimum(cx: &mut TestAppContext) {
    let harness = studium_settings(cx, &["5"], &[extensions::STUDIUM]).await;
    // A favorites save from elsewhere reaches the open pane through the
    // same change signal the display worker sends.
    harness.core(async |app| app.studium().save_favorites("5", &[1, 42]).await);
    cx.update(window::refresh_studium);
    harness
        .until(cx, |window, _| {
            window
                .try_find_by_label("선호 좌석 번호 입력")
                .is_some_and(|field| field.value() == Some("1, 42"))
        })
        .await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "이 열람실 좌석 알림 사용 설정", cx)
    });
    harness
        .until(cx, |window, _| {
            window
                .find_by_label("이 열람실 좌석 알림 사용 설정")
                .checked()
                == Some(true)
                && enabled(window, "알림 조건 선택")
                && shown(window, "알림을 보낼 최소 빈 좌석 수 입력")
        })
        .await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "알림 조건 선택", cx)
    });
    harness
        .until(cx, |window, _| shown(window, "선호 좌석 중 빈자리"))
        .await;
    harness.read(cx, |window, cx| click(window, "선호 좌석 중 빈자리", cx));
    harness
        .until(cx, |window, _| {
            let rule = harness
                .core(async |app| app.studium().snapshot().await)
                .alert_rules
                .get("5")
                .cloned();
            rule.is_some_and(|rule| rule.enabled && rule.kind == "preferred" && rule.minimum == 1)
                && window
                    .try_find_by_label("알림을 보낼 최소 빈 좌석 수 입력")
                    .is_none()
                && window.try_find_by_label("알림 조건 저장").is_none()
        })
        .await;
    assert!(
        harness
            .core(async |app| app.studium().snapshot().await)
            .automatic
            .interval_minutes
            == 5
    );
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
        .until(cx, |window, _| {
            window.try_find("studium-toolbar").is_some() && enabled(window, "지금 확인")
        })
        .await;
    harness
}

async fn studium_with_rooms(cx: &mut TestAppContext, room_ids: &[&str]) -> Harness {
    let room_ids = room_ids
        .iter()
        .map(|id| (*id).to_owned())
        .collect::<Vec<_>>();
    let seed = move |store: &Store, _: &str| {
        store.studium_save_preferences(&room_ids, &room_ids[0])?;
        Ok(())
    };
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Studium,
            extensions: &[extensions::STUDIUM],
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            window.try_find("studium-toolbar").is_some() && enabled(window, "지금 확인")
        })
        .await;
    harness
}

async fn studium_settings(
    cx: &mut TestAppContext,
    room_ids: &[&str],
    extensions_on: &[&str],
) -> Harness {
    let room_ids = room_ids
        .iter()
        .map(|id| (*id).to_owned())
        .collect::<Vec<_>>();
    let seed = move |store: &Store, _: &str| {
        store.studium_save_preferences(&room_ids, &room_ids[0])?;
        Ok(())
    };
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Studium),
            extensions: extensions_on,
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            window.try_find("studium-alert-toggle").is_some()
        })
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
        .until(cx, |window, _| window.try_find("studium-rooms").is_some())
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        let edge = left(window) + spacing::CONTENT_MAX;
        let card = window.find("studium-rooms").bounds();
        near(card.right(), edge, "the room list's right edge");
    });
    harness.finish(cx).await;
}
