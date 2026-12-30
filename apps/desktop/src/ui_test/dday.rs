//! The 디데이 page and its 오늘 section, backed by the real store.

use super::*;
use crate::clock;
use crate::dday::format::{badge, target_label};
use jiff::{civil::Date, ToSpan as _};
use rhythm_core::storage::dday::CountdownInput;

fn today() -> Date {
    clock::local_now().date()
}

fn countdown_input(title: &str, day: Date) -> CountdownInput {
    CountdownInput {
        title: title.into(),
        target_day: day.to_string(),
    }
}

fn row_label(title: &str, day: Date) -> String {
    format!(
        "{title} · {} · {}",
        target_label(day),
        badge(i64::from((day - today()).get_days()))
    )
}

fn choose_date(window: &mut Window, cx: &mut App, from: Date, to: Date) {
    let fields = window.within("dday-date").find_all_by_role(Role::ComboBox);
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].value(), Some(from.to_string().as_str()));
    click_on(window, &fields[0], cx);
    window.render_frame(cx);
    if from.month() != to.month() {
        window.click("calendar-next", cx);
        window.render_frame(cx);
    }
    click(window, &to.to_string(), cx);
}

fn select_all_key(harness: &Harness, cx: &mut TestAppContext) -> &'static str {
    harness.read(cx, |_, cx| {
        if cx.platform_info().is_mac() {
            "cmd-a"
        } else {
            "ctrl-a"
        }
    })
}

struct ClockShift;

impl ClockShift {
    fn forward(hours: i64) -> Self {
        crate::clock::TEST_SHIFT.set(jiff::SignedDuration::from_hours(hours));
        Self
    }
}

impl Drop for ClockShift {
    fn drop(&mut self) {
        crate::clock::TEST_SHIFT.set(jiff::SignedDuration::ZERO);
    }
}

#[gpui_kit::test]
async fn dday_extension_is_off_until_enabled_and_adds_its_page(cx: &mut TestAppContext) {
    let harness = Harness::open(cx, Start::default()).await;
    harness.read(cx, |window, cx| {
        assert!(window
            .within("sidebar")
            .try_find_by_label("디데이")
            .is_none());
        assert!(window.try_find("today-dday-heading").is_none());
        open_page(window, "설정", cx);
    });
    harness.read(cx, |window, cx| click(window, "확장 기능", cx));
    harness.read(cx, |window, cx| {
        assert!(!window
            .find_by_label("디데이 사용 설정")
            .checked()
            .unwrap_or(true));
        click_in(window, "page", "디데이 사용 설정", cx)
    });
    harness
        .until(cx, |window, _| {
            window
                .within("sidebar")
                .try_find_by_label("디데이")
                .is_some()
        })
        .await;
    harness.read(cx, |window, cx| open_page(window, "디데이", cx));
    harness
        .until(cx, |window, _| {
            window.try_find("dday-list-heading").is_some()
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_countdown_is_added_edited_and_removed_with_confirmation(cx: &mut TestAppContext) {
    let today = today();
    let first_day = today + 1.days();
    let second_day = today + 2.days();
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Dday,
            extensions: &[extensions::DDAY],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            window.try_find("dday-list-heading").is_some() && enabled(window, "디데이 추가")
        })
        .await;
    let select_all = select_all_key(&harness, cx);

    // Escape closes the empty form and returns focus to the add button.
    harness.read(cx, |window, cx| click_in(window, "page", "디데이 추가", cx));
    harness.until(cx, |window, _| shown(window, "이름")).await;
    harness.read(cx, |window, cx| window.simulate_next_frame(cx));
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        assert!(focused(window.find_by_label("이름")))
    });
    harness.press(cx, "escape");
    harness.settle_motion(cx);
    harness
        .until(cx, |window, _| {
            !shown(window, "이름") && enabled(window, "디데이 추가")
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(
            focused(window.find("dday-add")),
            "add button (heading focused: {})",
            focused(window.find("dday-list-heading"))
        )
    });

    harness.read(cx, |window, cx| click_in(window, "page", "디데이 추가", cx));
    harness.until(cx, |window, _| shown(window, "이름")).await;
    harness.read(cx, |window, cx| window.simulate_next_frame(cx));
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        click_in(window, "page", "이름", cx);
        window.input("기말고사", cx);
        choose_date(window, cx, today, first_day);
        assert!(enabled(window, "추가"));
    });
    harness.read(cx, |window, cx| click_in(window, "page", "추가", cx));
    let first_label = row_label("기말고사", first_day);
    harness
        .until(cx, |window, _| {
            window.try_find_by_label(&first_label).is_some()
                && shown(window, "디데이를 추가했습니다.")
        })
        .await;
    let stored = harness.core(async |app| app.dday().list().await);
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].title, "기말고사");
    assert_eq!(stored[0].target_day, first_day.to_string());

    harness.read(cx, |window, cx| {
        click_in(window, "page", "기말고사 수정", cx)
    });
    harness.until(cx, |window, _| shown(window, "이름")).await;
    harness.read(cx, |window, cx| window.simulate_next_frame(cx));
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label("이름").value(), Some("기말고사"));
    });
    harness.read(cx, |window, cx| click_in(window, "page", "이름", cx));
    harness.press(cx, select_all);
    harness.read(cx, |window, cx| {
        window.input("중간고사", cx);
        choose_date(window, cx, first_day, second_day);
        assert!(enabled(window, "저장"));
    });
    harness.read(cx, |window, cx| click_in(window, "page", "저장", cx));
    let second_label = row_label("중간고사", second_day);
    harness
        .until(cx, |window, _| {
            window.try_find_by_label(&second_label).is_some()
                && window.try_find_by_label(&first_label).is_none()
                && shown(window, "디데이를 저장했습니다.")
        })
        .await;
    let stored = harness.core(async |app| app.dday().list().await);
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].title, "중간고사");
    assert_eq!(stored[0].target_day, second_day.to_string());

    // Cancelling the confirmation keeps the countdown.
    harness.read(cx, |window, cx| {
        click_in(window, "page", "중간고사 삭제", cx)
    });
    harness
        .until(cx, |window, _| window.try_find("cancel").is_some())
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            window.find("confirm-title").label(),
            Some("'중간고사' 디데이를 삭제할까요?")
        );
        assert!(focused(window.find("cancel")));
    });
    harness.press(cx, "enter");
    harness.until_dialog_closed(cx).await;
    assert_eq!(harness.core(async |app| app.dday().list().await).len(), 1);

    harness.read(cx, |window, cx| {
        click_in(window, "page", "중간고사 삭제", cx)
    });
    harness
        .until(cx, |window, _| window.try_find("ok").is_some())
        .await;
    harness.read(cx, |window, cx| window.click("ok", cx));
    harness
        .until(cx, |window, _| {
            shown(window, "디데이를 삭제했습니다.")
                && window.try_find_by_label(&second_label).is_none()
        })
        .await;
    harness
        .until(cx, |window, _| {
            window.try_find("dday-empty-title").is_some()
        })
        .await;
    assert!(harness.core(async |app| app.dday().list().await).is_empty());
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn today_shows_countdowns_in_order_and_opens_the_dday_page(cx: &mut TestAppContext) {
    let today = today();
    let upcoming = today + 3.days();
    let passed = today - 2.days();
    let seed = move |store: &Store, _: &str| {
        store.create_countdown(&countdown_input("기말고사", upcoming))?;
        store.create_countdown(&countdown_input("개강", passed))?;
        Ok(())
    };
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Today,
            extensions: &[extensions::DDAY],
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| window.try_find("today-dday-list").is_some())
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find("today-dday-heading").label(), Some("디데이"));
        let first = window.find_by_label(&row_label("기말고사", upcoming));
        let past = window.find_by_label(&row_label("개강", passed));
        assert_eq!(first.role(), Some(Role::ListItem));
        assert_eq!(past.role(), Some(Role::ListItem));
        assert!(first.label().unwrap().ends_with("D-3"));
        assert!(past.label().unwrap().ends_with("D+2"));
        assert!(first.bounds().origin.y < past.bounds().origin.y);
    });
    harness.read(cx, |window, cx| {
        click_in(window, "page", "디데이 페이지 열기", cx)
    });
    harness
        .until(cx, |window, _| {
            window.try_find("dday-list-heading").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(title(window).as_deref(), Some("디데이"));
        assert!(window
            .try_find_by_label(&row_label("기말고사", upcoming))
            .is_some());
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn midnight_updates_the_open_dday_page_without_reopening(cx: &mut TestAppContext) {
    let target = today() + 1.days();
    let seed = move |store: &Store, _: &str| {
        store.create_countdown(&countdown_input("시험", target))?;
        Ok(())
    };
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Dday,
            extensions: &[extensions::DDAY],
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            window
                .try_find_by_label(&row_label("시험", target))
                .is_some()
        })
        .await;
    let _shift = ClockShift::forward(24);
    harness
        .until(cx, |window, _| {
            let label = format!("시험 · {} · D-day", target_label(target));
            window.try_find_by_label(&label).is_some()
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn midnight_updates_the_today_section_without_reopening(cx: &mut TestAppContext) {
    let target = today() + 1.days();
    let seed = move |store: &Store, _: &str| {
        store.create_countdown(&countdown_input("시험", target))?;
        Ok(())
    };
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Today,
            extensions: &[extensions::DDAY],
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            window
                .try_find_by_label(&row_label("시험", target))
                .is_some()
        })
        .await;
    let _shift = ClockShift::forward(24);
    harness
        .until(cx, |window, _| {
            let label = format!("시험 · {} · D-day", target_label(target));
            window.try_find_by_label(&label).is_some()
        })
        .await;
    harness.finish(cx).await;
}
