//! Calendar layers, todo prefills, exports and the Today week pane.

use super::*;
use jiff::{civil::Date, ToSpan as _};
use rhythm_core::storage::{
    calendar::TodoInput,
    cybercampus::{CourseInput, TaskInput},
    notice_dates::CalendarEvent,
};

mod tasks;
mod week;

const COURSE: &str = "자료구조실습";
const TASK: &str = "실습 과제 2";
const SCHOOL_EVENT: &str = "중간시험";

#[cfg(target_os = "macos")]
struct TestTime;

#[cfg(target_os = "macos")]
impl TestTime {
    fn set(&self, now: jiff::Timestamp) {
        crate::clock::SCREENSHOT_TIME.set(Some(now));
    }
}

#[cfg(target_os = "macos")]
impl Drop for TestTime {
    fn drop(&mut self) {
        crate::clock::SCREENSHOT_TIME.set(None);
    }
}

/// Today on the app clock, for tests that do not hold it (below).
fn today() -> Date {
    crate::clock::local_now().date()
}

/// Today, read once for a test of 오늘 or 과제·마감. On macOS the app clock
/// stays at that instant, so those views agree with the test's dates even
/// when a run crosses midnight.
struct HeldDay {
    date: Date,
    #[cfg(target_os = "macos")]
    _clock: TestTime,
}

fn hold_today() -> HeldDay {
    let now = jiff::Timestamp::now();
    #[cfg(target_os = "macos")]
    let clock = TestTime;
    #[cfg(target_os = "macos")]
    clock.set(now);
    HeldDay {
        date: now.to_zoned_datetime(jiff::tz::TimeZone::system()).date(),
        #[cfg(target_os = "macos")]
        _clock: clock,
    }
}

fn month_day(day: i8) -> Date {
    today().with().day(day).build().unwrap()
}

fn academic_event(store: &Store, start: Date, end: Date) -> Result<(), String> {
    rhythm_core::app::seed_academic_events_for_test(
        store,
        &[CalendarEvent {
            calendar_id: "sogang-academic-calendar".into(),
            uid: "ui-exams".into(),
            title: SCHOOL_EVENT.into(),
            start_day: start.to_string(),
            end_day: end.to_string(),
        }],
    )
}

fn dated_notice(
    store: &Store,
    board: &str,
    index: usize,
    name: &str,
    published: Date,
    body: &str,
    saved: bool,
) -> Result<i64, String> {
    let mut article = notice(index, name);
    article.published_at = published.to_string();
    article.body_text = body.into();
    article.body_html = format!("<p>{body}</p>");
    let (id, _) = store.upsert_article(board, &article, false)?;
    store.set_document_state(id, None, Some(saved))?;
    Ok(id)
}

fn written_day(day: Date) -> String {
    format!("{}년 {}월 {}일", day.year(), day.month(), day.day())
}

fn task(item_id: &str, title: &str, due: String) -> TaskInput {
    TaskInput {
        category: "report".into(),
        item_id: item_id.into(),
        label: "과제".into(),
        title: title.into(),
        week: Some(9),
        due_at: Some(due),
        pending: true,
        ..TaskInput::default()
    }
}

fn seed_tasks(store: &Store, tasks: &[TaskInput]) -> Result<(), String> {
    store.subscribe("cybercampus", true)?;
    store.cybercampus_set_courses(
        &[CourseInput {
            key: "A1".into(),
            name: COURSE.into(),
            year: 2026,
            term: "2".into(),
            assistant: false,
        }],
        true,
    )?;
    store.cybercampus_replace_tasks("A1", tasks)
}

fn seed_todo(store: &Store, title: &str, day: Date, done: bool) -> Result<(), String> {
    let todo = store.calendar_create_todo(&TodoInput {
        title: title.into(),
        day: day.to_string(),
        ..TodoInput::default()
    })?;
    if done {
        store.calendar_set_todo_done(todo.id, true)?;
    }
    Ok(())
}

fn value_containing(window: &mut Window, value: &str) -> bool {
    window
        .find_all_by_role(Role::Label)
        .iter()
        .any(|node| node.value().is_some_and(|text| text.contains(value)))
}

fn cell_mentions(window: &Window, day: Date, text: &str) -> bool {
    window.try_find(day.to_string()).is_some_and(|cell| {
        cell.role() == Some(Role::GridCell)
            && cell.label().is_some_and(|label| label.contains(text))
    })
}

fn day_selected(window: &Window, day: Date) -> bool {
    window
        .try_find(day.to_string())
        .is_some_and(|cell| cell.role() == Some(Role::GridCell) && cell.selected() == Some(true))
}

async fn press_button(harness: &Harness, cx: &mut TestAppContext, name: &str) {
    harness.until(cx, |window, _| enabled(window, name)).await;
    harness.read(cx, |window, cx| click_in(window, "page", name, cx));
}

fn set_cell(harness: &Harness, cx: &mut TestAppContext, day: Date) {
    harness.read(cx, |window, cx| window.click(day.to_string(), cx));
}

async fn finish_prefill(harness: &Harness, cx: &mut TestAppContext) {
    harness.until(cx, |window, _| shown(window, "제목")).await;
    // The platform normally delivers the frame callback that focuses the field.
    harness.read(cx, |window, cx| {
        window.simulate_next_frame(cx);
    });
    harness.read(cx, |window, _| {
        assert!(focused(window.find_by_label("제목")))
    });
    // The form grows in (or its row opens into it) before its fields and
    // buttons take clicks.
    harness.settle_motion(cx);
}

fn choose_todo_date(window: &mut Window, cx: &mut App, from: Date, to: Date) {
    let fields = window
        .within("calendar-date")
        .find_all_by_role(Role::ComboBox);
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

async fn calendar(cx: &mut TestAppContext, extensions: &[&str], seed: Option<Seed<'_>>) -> Harness {
    Harness::open(
        cx,
        Start {
            page: Page::Calendar,
            extensions,
            seed,
            ..Start::default()
        },
    )
    .await
}

#[gpui_kit::test]
async fn a_notice_span_appears_on_each_covered_calendar_day(cx: &mut TestAppContext) {
    let start = month_day(10);
    let end = start + 2.days();
    let event = "장학 설명회";
    let seed = |store: &Store, board: &str| {
        let detail = format!(
            "행사 일시: {} 13:00 ~ {} 17:00",
            written_day(start),
            written_day(end)
        );
        dated_notice(store, board, 1, event, start, &detail, true).map(drop)
    };
    let harness = calendar(
        cx,
        &[extensions::CALENDAR, extensions::NOTICES],
        Some(&seed),
    )
    .await;
    harness
        .until(cx, |window, _| {
            cell_mentions(window, start, "공지 날짜 1개")
        })
        .await;
    harness.read(cx, |window, _| {
        for offset in 0..=2 {
            assert!(cell_mentions(
                window,
                start + offset.days(),
                "공지 날짜 1개"
            ));
        }
        for day in [start - 1.days(), end + 1.days()] {
            assert!(!cell_mentions(window, day, "공지 날짜"));
        }
    });
    set_cell(&harness, cx, start + 1.days());
    harness.read(cx, |window, _| {
        let row = window.find_by_label("일정 장학 설명회");
        assert_eq!(row.role(), Some(Role::Button));
        let meta = row.description().unwrap();
        assert!(meta.contains("오후 1:00"));
        assert!(meta.contains("오후 5:00"));
        assert!(meta.contains("원문 확인"));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn all_deadlines_adds_only_the_unsaved_deadline_and_persists(cx: &mut TestAppContext) {
    let day = month_day(12);
    let seed = |store: &Store, board: &str| {
        let saved = dated_notice(
            store,
            board,
            1,
            "저장한 공지",
            day,
            &format!("행사 일시: {} 13:00", written_day(day - 1.days())),
            true,
        )?;
        let unsaved = dated_notice(
            store,
            board,
            2,
            "저장하지 않은 공지",
            day,
            &format!(
                "신청 마감: {} 18:00까지.\n행사 일시: {} 13:00",
                written_day(day),
                written_day(day + 1.days())
            ),
            false,
        )?;
        assert_eq!(store.notice_dates(saved)?.len(), 1);
        let dates = store.notice_dates(unsaved)?;
        assert!(dates.iter().any(|date| date.kind == "deadline"));
        assert!(dates.iter().any(|date| date.kind == "date"));
        Ok(())
    };
    let toggle = "모든 공지의 마감 표시";
    let harness = calendar(
        cx,
        &[extensions::CALENDAR, extensions::NOTICES],
        Some(&seed),
    )
    .await;
    harness
        .until(cx, |window, _| {
            cell_mentions(window, day - 1.days(), "공지 날짜 1개")
        })
        .await;
    // Found dates can be wrong: said beside the option only while it shows
    // every notice's deadline.
    let caveat = "찾은 날짜는 틀릴 수 있으니 원문에서 확인하세요.";
    press_button(&harness, cx, "표시").await;
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label(toggle).checked(), Some(false));
        assert!(!cell_mentions(window, day, "공지 날짜"));
        assert!(!value_containing(window, caveat));
        assert_eq!(
            window.find_by_label("모든 공지의 마감 표시 설명").role(),
            Some(Role::Button)
        );
    });
    press_button(&harness, cx, "모든 공지의 마감 표시 설명").await;
    harness
        .until(cx, |window, _| {
            window
                .try_find("hint-text")
                .is_some_and(|node| node.label().is_some_and(|label| label.contains(caveat)))
        })
        .await;
    press_button(&harness, cx, "모든 공지의 마감 표시 설명").await;
    press_button(&harness, cx, toggle).await;
    harness
        .until(cx, |window, _| cell_mentions(window, day, "공지 날짜 1개"))
        .await;
    harness.read(cx, |window, _| {
        assert!(!value_containing(window, "모든 공지의 마감을 표시합니다."));
        assert!(shown(window, "모든 공지의 마감 표시 설명"));
    });
    press_button(&harness, cx, "표시").await;
    set_cell(&harness, cx, day);
    harness.read(cx, |window, _| {
        assert!(shown(window, "마감 오후 6:00 저장하지 않은 공지"));
        assert!(!cell_mentions(window, day + 1.days(), "공지 날짜"));
    });
    harness.read(cx, |window, cx| open_page(window, "오늘", cx));
    harness.read(cx, |window, cx| open_page(window, "캘린더", cx));
    press_button(&harness, cx, "표시").await;
    harness
        .until(cx, |window, _| {
            window.find_by_label(toggle).checked() == Some(true)
                && cell_mentions(window, day, "공지 날짜 1개")
        })
        .await;
    assert!(
        harness
            .core(async |app| app
                .calendar()
                .notice_dates(&day.to_string(), &day.to_string())
                .await)
            .all_deadlines
    );
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn cached_academic_events_span_days_and_can_be_hidden_without_notices(
    cx: &mut TestAppContext,
) {
    let first = month_day(10);
    let last = first + 2.days();
    let seed = |store: &Store, _: &str| academic_event(store, first, last);
    let toggle = "학사 일정 표시";
    let harness = calendar(cx, &[extensions::CALENDAR], Some(&seed)).await;
    harness
        .until(cx, |window, _| {
            cell_mentions(window, first, "학사 일정 1개")
        })
        .await;
    set_cell(&harness, cx, first + 1.days());
    press_button(&harness, cx, "표시").await;
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        assert!(value_containing(
            window,
            "학사 일정은 서강대학교 공지가 켜져 있을 때 받습니다."
        ));
        assert_eq!(window.find_by_label(toggle).checked(), Some(true));
        for day in [first, first + 1.days(), last] {
            assert!(cell_mentions(window, day, "학사 일정 1개"));
        }
        assert!(!cell_mentions(window, last + 1.days(), "학사 일정"));
        assert!(shown(window, "중간시험 할 일로 추가"));
    });
    press_button(&harness, cx, toggle).await;
    harness
        .until(cx, |window, _| {
            window.find_by_label(toggle).checked() == Some(false)
                && !cell_mentions(window, first, "학사 일정")
                && value_containing(window, "일정 없음")
        })
        .await;
    press_button(&harness, cx, "표시").await;
    harness.read(cx, |window, cx| open_page(window, "오늘", cx));
    harness.read(cx, |window, cx| open_page(window, "캘린더", cx));
    press_button(&harness, cx, "표시").await;
    harness
        .until(cx, |window, _| {
            enabled(window, toggle) && window.find_by_label(toggle).checked() == Some(false)
        })
        .await;
    let data = harness.core(async |app| {
        app.calendar()
            .notice_dates(&first.to_string(), &last.to_string())
            .await
    });
    assert!(!data.academic);
    assert!(data.events.is_empty());
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn an_academic_event_creates_a_todo_on_its_first_day_after_confirmation(
    cx: &mut TestAppContext,
) {
    let first = month_day(10);
    let last = first + 2.days();
    let seed = |store: &Store, _: &str| academic_event(store, first, last);
    let harness = calendar(
        cx,
        &[extensions::CALENDAR, extensions::NOTICES],
        Some(&seed),
    )
    .await;
    harness
        .until(cx, |window, _| cell_mentions(window, last, "학사 일정 1개"))
        .await;
    press_button(&harness, cx, "표시").await;
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        // With 서강대학교 공지 on, the option says nothing beside its label,
        // and 모든 공지의 마감 표시 explains itself in its ⓘ.
        assert!(!value_containing(window, "학사 일정은"));
        assert!(!value_containing(window, "학사 일정을 표시합니다"));
        assert!(!value_containing(window, "찾은 날짜를 표시합니다"));
        assert_eq!(
            window.find_by_label("모든 공지의 마감 표시 설명").role(),
            Some(Role::Button)
        );
        assert!(!shown(window, "학사 일정 표시 설명"));
    });
    press_button(&harness, cx, "표시").await;
    set_cell(&harness, cx, last);
    press_button(&harness, cx, "중간시험 할 일로 추가").await;
    finish_prefill(&harness, cx).await;
    harness.read(cx, |window, _| {
        let input = window.find_by_label("제목");
        assert_eq!(input.value(), Some(SCHOOL_EVENT));
        assert!(value_containing(
            window,
            "학사 일정이 바뀌어도 이 할 일은 바뀌지 않습니다."
        ));
    });
    assert!(harness
        .core(async |app| app
            .calendar()
            .todos(&first.to_string(), &last.to_string())
            .await)
        .is_empty());
    press_button(&harness, cx, "추가").await;
    harness
        .until(cx, |window, _| {
            day_selected(window, first) && cell_mentions(window, first, "할 일 1개")
        })
        .await;
    let todos = harness.core(async |app| {
        app.calendar()
            .todos(&first.to_string(), &last.to_string())
            .await
    });
    assert_eq!(todos.len(), 1);
    assert_eq!(todos[0].title, SCHOOL_EVENT);
    assert_eq!(todos[0].day, first.to_string());
    assert_eq!(todos[0].document_id, None);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn calendar_export_writes_open_items_to_the_chosen_file(cx: &mut TestAppContext) {
    let day = today() + 3.days();
    let seed = |store: &Store, _: &str| {
        seed_todo(store, "장학금 서류", day, false)?;
        seed_todo(store, "끝낸 일", day, true)?;
        seed_tasks(store, &[task("1", TASK, format!("{day}T23:59"))])
    };
    let harness = calendar(
        cx,
        &[extensions::CALENDAR, extensions::CYBERCAMPUS],
        Some(&seed),
    )
    .await;
    let path = harness._profile.0.join("chosen.ics");
    press_button(&harness, cx, "내보내기").await;
    cx.simulate_new_path_selection(|_| Some(path.clone()));
    harness
        .until(cx, |window, _| {
            window.try_find("save-notice").is_some_and(|node| {
                node.role() == Some(Role::Status)
                    && node.label().is_some_and(|label| {
                        label.starts_with("할 일 1개와 마감 1개를 내보냈습니다.")
                    })
            })
        })
        .await;
    let text = std::fs::read_to_string(path).unwrap();
    assert!(text.starts_with("BEGIN:VCALENDAR\r\n"));
    assert_eq!(text.matches("BEGIN:VEVENT\r\n").count(), 2);
    assert!(text.contains("장학금 서류"));
    assert!(text.contains(TASK));
    assert!(!text.contains("끝낸 일"));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn calendar_export_reports_an_empty_calendar_without_writing(cx: &mut TestAppContext) {
    let harness = calendar(cx, &[extensions::CALENDAR], None).await;
    let path = harness._profile.0.join("empty.ics");
    press_button(&harness, cx, "내보내기").await;
    cx.simulate_new_path_selection(|_| Some(path.clone()));
    harness
        .until(cx, |window, _| {
            window.try_find("calendar-error").is_some_and(|node| {
                node.role() == Some(Role::Alert)
                    && node.label() == Some("내보낼 할 일이나 마감이 없습니다.")
            })
        })
        .await;
    assert!(!path.exists());
    harness.finish(cx).await;
}

async fn choose(harness: &Harness, cx: &mut TestAppContext, label: &str, key: &str, count: usize) {
    press_button(harness, cx, label).await;
    for _ in 0..count {
        harness.press(cx, key);
    }
    harness.press(cx, "enter");
}

#[gpui_kit::test]
async fn timed_reminder_choices_clear_with_the_time_and_persist_on_save(cx: &mut TestAppContext) {
    let day = today();
    let harness = calendar(cx, &[extensions::CALENDAR], None).await;
    press_button(&harness, cx, "할 일 추가").await;
    // The form grows in before its fields take clicks.
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        assert!(!enabled(window, "추가"));
        click_in(window, "page", "제목", cx);
        window.input("보고서 제출", cx);
    });
    choose(&harness, cx, "알림", "down", 1).await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label("알림").value(), Some("당일 오전 9:00"));
    });
    choose(&harness, cx, "시", "down", 2).await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label("시").value(), Some("오전 1시"));
        assert_eq!(window.find_by_label("알림").value(), Some("제시간"));
    });
    choose(&harness, cx, "알림", "down", 1).await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label("알림").value(), Some("10분 전"));
        assert!(value_containing(
            window,
            "알림이 꺼져 있어 이 알림은 보내지 않습니다."
        ));
        // When a missed reminder goes out is the field's ⓘ.
        assert!(!value_containing(window, "앱이 꺼져 있던 사이의 알림"));
        assert_eq!(window.find_by_label("알림 설명").role(), Some(Role::Button));
    });
    choose(&harness, cx, "시", "up", 2).await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label("알림").value(), Some("알림 없음"));
        assert!(!value_containing(
            window,
            "알림이 꺼져 있어 이 알림은 보내지 않습니다."
        ));
    });
    choose(&harness, cx, "시", "down", 2).await;
    choose(&harness, cx, "알림", "down", 2).await;
    press_button(&harness, cx, "추가").await;
    harness
        .until(cx, |window, _| shown(window, "오전 1:00 보고서 제출"))
        .await;
    let todos = harness.core(async |app| {
        app.calendar()
            .todos(&day.to_string(), &day.to_string())
            .await
    });
    assert_eq!(todos.len(), 1);
    assert_eq!(todos[0].time.as_deref(), Some("01:00"));
    assert_eq!(todos[0].reminder_minutes, Some(10));
    press_button(&harness, cx, "보고서 제출 수정").await;
    harness
        .until(cx, |window, _| {
            window
                .try_find_by_label("알림")
                .is_some_and(|node| node.value() == Some("10분 전"))
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn reminder_caveat_offers_the_notifications_pane_while_notifications_are_off(
    cx: &mut TestAppContext,
) {
    let harness = calendar(cx, &[extensions::CALENDAR, extensions::PROACTIVE], None).await;
    press_button(&harness, cx, "할 일 추가").await;
    harness.settle_motion(cx);
    choose(&harness, cx, "알림", "down", 1).await;
    harness.read(cx, |window, _| {
        assert!(value_containing(
            window,
            "알림이 꺼져 있어 이 알림은 보내지 않습니다."
        ));
        assert_eq!(window.find_by_label("알림 켜기").role(), Some(Role::Button));
    });
    harness.read(cx, |window, cx| {
        click_in(window, "page", "알림 켜기", cx);
    });
    harness
        .until(cx, |window, _| {
            window
                .try_find("settings-pane-title")
                .is_some_and(|node| node.label() == Some("알림·백그라운드"))
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn reminder_caveat_offers_the_extensions_hub_while_its_extension_is_off(
    cx: &mut TestAppContext,
) {
    let harness = calendar(cx, &[extensions::CALENDAR], None).await;
    press_button(&harness, cx, "할 일 추가").await;
    harness.settle_motion(cx);
    choose(&harness, cx, "알림", "down", 1).await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "알림 켜기", cx);
    });
    harness
        .until(cx, |window, _| {
            window
                .try_find("settings-pane-title")
                .is_some_and(|node| node.label() == Some("확장 기능"))
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn reminder_caveat_is_absent_when_notifications_can_be_delivered(cx: &mut TestAppContext) {
    let seed = |store: &Store, _: &str| {
        let mut settings = store.proactive_settings()?;
        settings.notifications_enabled = true;
        store.proactive_save_settings(&settings).map(drop)
    };
    let harness = calendar(
        cx,
        &[extensions::CALENDAR, extensions::PROACTIVE],
        Some(&seed),
    )
    .await;
    press_button(&harness, cx, "할 일 추가").await;
    harness.settle_motion(cx);
    choose(&harness, cx, "알림", "down", 1).await;
    harness.read(cx, |window, _| {
        assert!(!value_containing(
            window,
            "알림이 꺼져 있어 이 알림은 보내지 않습니다."
        ));
        assert!(!shown(window, "알림 켜기"));
        assert_eq!(window.find_by_label("알림 설명").role(), Some(Role::Button));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_day_panel_lists_entries_in_time_order_across_kinds(cx: &mut TestAppContext) {
    let held = hold_today();
    let day = held.date + 1.days();
    let seed = |store: &Store, _: &str| {
        for (title, time, done) in [
            ("아침 할 일", "09:00", false),
            ("저녁 할 일", "18:30", false),
            ("끝낸 아침", "08:00", true),
        ] {
            let todo = store.calendar_create_todo(&TodoInput {
                title: title.into(),
                day: day.to_string(),
                time: Some(time.into()),
                ..TodoInput::default()
            })?;
            if done {
                store.calendar_set_todo_done(todo.id, true)?;
            }
        }
        seed_tasks(store, &[task("1", "점심 과제", format!("{day}T12:00"))])
    };
    let harness = calendar(
        cx,
        &[extensions::CALENDAR, extensions::CYBERCAMPUS],
        Some(&seed),
    )
    .await;
    if day.month() != held.date.month() {
        press_button(&harness, cx, "다음 달").await;
    }
    set_cell(&harness, cx, day);
    harness
        .until(cx, |window, _| {
            day_selected(window, day)
                && window.try_find_by_label("오전 9:00 아침 할 일").is_some()
                && window
                    .try_find_by_label("마감 오후 12:00 점심 과제")
                    .is_some()
                && window.try_find_by_label("오후 6:30 저녁 할 일").is_some()
                && window
                    .try_find_by_label("오전 8:00 끝낸 아침, 완료함")
                    .is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        let top = |label: &str| window.find_by_label(label).bounds().top();
        let morning = top("오전 9:00 아침 할 일");
        let task = top("마감 오후 12:00 점심 과제");
        let evening = top("오후 6:30 저녁 할 일");
        let done = top("오전 8:00 끝낸 아침, 완료함");
        assert!(morning < task, "09:00 todo before the 12:00 deadline");
        assert!(task < evening, "12:00 deadline before the 18:30 todo");
        assert!(evening < done, "a finished todo sorts after open work");
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn notice_prefills_from_calendar_and_reader_keep_the_link_after_editing(
    cx: &mut TestAppContext,
) {
    let day = month_day(12);
    let name = "장학금 공지";
    let seed = |store: &Store, board: &str| {
        dated_notice(
            store,
            board,
            1,
            name,
            day,
            &format!("신청 마감: {} 18:00까지", written_day(day)),
            true,
        )
        .map(drop)
    };
    let harness = calendar(
        cx,
        &[extensions::CALENDAR, extensions::NOTICES],
        Some(&seed),
    )
    .await;
    harness
        .until(cx, |window, _| cell_mentions(window, day, "공지 날짜 1개"))
        .await;
    set_cell(&harness, cx, day);
    press_button(&harness, cx, "장학금 공지 할 일로 추가").await;
    finish_prefill(&harness, cx).await;
    harness.read(cx, |window, _| {
        let field = window.find_by_label("제목");
        assert!(field.value().unwrap().ends_with(" · 장학금 공지"));
        assert_eq!(window.find_by_label("시").value(), Some("오후 6시"));
        assert!(value_containing(
            window,
            "원문에서 날짜와 시간을 확인한 뒤 저장하세요"
        ));
    });
    press_button(&harness, cx, "취소").await;
    harness.read(cx, |window, cx| open_page(window, "받은 소식", cx));
    harness
        .until(cx, |window, _| row_titles(window) == [name])
        .await;
    harness.read(cx, |window, cx| {
        let notice = row(window, name);
        click_on(window, &notice, cx);
    });
    let mut add = None;
    harness
        .until(cx, |window, _| {
            add = window
                .find_all_by_role(Role::Button)
                .into_iter()
                .find_map(|button| {
                    button
                        .label()
                        .filter(|label| label.ends_with(" 할 일로 추가"))
                        .map(str::to_owned)
                });
            add.is_some()
        })
        .await;
    press_button(&harness, cx, &add.unwrap()).await;
    finish_prefill(&harness, cx).await;
    let select_all = harness.read(cx, |window, cx| {
        assert!(day_selected(window, day));
        assert!(window.try_find("reader-title").is_none());
        assert!(value_containing(window, "본문에서 찾은 날짜입니다."));
        if cx.platform_info().is_mac() {
            "cmd-a"
        } else {
            "ctrl-a"
        }
    });
    harness.press(cx, select_all);
    let moved = day - 1.days();
    harness.read(cx, |window, cx| {
        window.input("장학금 신청", cx);
        choose_todo_date(window, cx, day, moved);
    });
    press_button(&harness, cx, "추가").await;
    // The form was opened from the reader: adding returns to it, with a
    // confirmation and a way back to the saved todo's calendar day.
    harness
        .until(cx, |window, _| {
            window
                .try_find("reader-title")
                .is_some_and(|node| node.label() == Some(name))
                && window.try_find("save-notice").is_some_and(|node| {
                    node.role() == Some(Role::Status)
                        && node.label() == Some("할 일을 추가했습니다.")
                })
                && shown(window, "캘린더에서 보기")
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("reader-title").is_some());
    });
    let (todos, dates) = harness.core(async |app| {
        let day = day.to_string();
        let moved = moved.to_string();
        Ok((
            app.calendar().todos(&moved, &day).await?,
            app.calendar().notice_dates(&day, &day).await?.dates,
        ))
    });
    assert_eq!(todos.len(), 1);
    assert_eq!(todos[0].title, "장학금 신청");
    assert_eq!(todos[0].day, moved.to_string());
    assert_eq!(todos[0].document_id, Some(dates[0].document_id));
    assert_eq!(todos[0].time.as_deref(), Some("18:00"));
    press_button(&harness, cx, "캘린더에서 보기").await;
    harness
        .until(cx, |window, _| {
            day_selected(window, moved) && shown(window, "장학금 신청 원문 보기")
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn cancelling_a_reader_prefill_returns_to_the_same_reader_scroll(cx: &mut TestAppContext) {
    use gpui_kit::{point, px, ScrollDelta};

    let held = hold_today();
    let day = held.date + 3.days();
    let name = "긴 공지";
    let seed = |store: &Store, board: &str| {
        let mut article = notice(1, name);
        article.published_at = held.date.to_string();
        let mut paragraphs = (0..80)
            .map(|line| format!("본문 줄 {line}"))
            .collect::<Vec<_>>();
        paragraphs.push(format!("신청 마감: {} 18:00까지", written_day(day)));
        article.body_text = paragraphs.join("\n\n");
        article.body_html = paragraphs
            .iter()
            .map(|line| format!("<p>{line}</p>"))
            .collect::<Vec<_>>()
            .join("");
        let (id, _) = store.upsert_article(board, &article, false)?;
        store.set_document_state(id, None, Some(true))?;
        Ok(())
    };
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::CALENDAR, extensions::NOTICES],
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == [name])
        .await;
    harness.read(cx, |window, cx| {
        let notice = row(window, name);
        click_on(window, &notice, cx);
    });
    harness
        .until(cx, |window, _| {
            window
                .try_find("reader-title")
                .is_some_and(|node| node.label() == Some(name))
                && enabled(window, "신청 마감 할 일로 추가")
        })
        .await;
    // Wait for the paragraphs to be laid out before scrolling: the date
    // action can be there while the body is still loading.
    harness
        .until(cx, |window, _| {
            window
                .try_find("reader-body")
                .is_some_and(|node| node.bounds().size.height > px(2000.))
        })
        .await;
    let view = harness.view.upgrade().expect("the main window is open");
    harness.read(cx, |window, cx| {
        window.scroll("page", ScrollDelta::Pixels(point(px(0.), px(-5000.))), cx);
        window.render_frame(cx);
    });
    harness.settle_motion(cx);
    let mut before = point(px(0.), px(0.));
    harness.read(cx, |window, cx| {
        let button = window.find_by_label("신청 마감 할 일로 추가");
        assert!(button.visible(), "the date action is in view at the bottom");
        before = view.read(cx).page_scroll_offset();
        assert!(before.y < px(0.), "the reader is scrolled down");
        click_on(window, &button, cx);
    });
    finish_prefill(&harness, cx).await;
    harness.read(cx, |window, _| {
        assert_eq!(title(window).as_deref(), Some("캘린더"));
        assert!(window.try_find("reader-title").is_none());
    });
    press_button(&harness, cx, "취소").await;
    harness
        .until(cx, |window, _| {
            window
                .try_find("reader-title")
                .is_some_and(|node| node.label() == Some(name))
                && window.try_find("제목").is_none()
        })
        .await;
    harness.read(cx, |window, cx| {
        assert!(window.try_find("reader-title").is_some());
        assert_eq!(
            view.read(cx).page_scroll_offset(),
            before,
            "the reader comes back at the same scroll position"
        );
    });
    let todos = harness.core(async |app| {
        app.calendar()
            .todos(&day.to_string(), &day.to_string())
            .await
    });
    assert!(todos.is_empty(), "cancelling creates no todo");
    drop(view);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn editing_a_todo_moves_it_and_keeps_the_destination_selected(cx: &mut TestAppContext) {
    let to = month_day(1).checked_add(1.month()).ok().unwrap();
    let from = to - 1.days();
    let seed = |store: &Store, _: &str| seed_todo(store, "보고서 제출", from, false);
    let harness = calendar(cx, &[extensions::CALENDAR], Some(&seed)).await;
    harness
        .until(cx, |window, _| cell_mentions(window, from, "할 일 1개"))
        .await;
    set_cell(&harness, cx, from);
    press_button(&harness, cx, "보고서 제출 수정").await;
    finish_prefill(&harness, cx).await;
    harness.read(cx, |window, cx| choose_todo_date(window, cx, from, to));
    press_button(&harness, cx, "저장").await;
    harness
        .until(cx, |window, _| {
            day_selected(window, to) && cell_mentions(window, to, "할 일 1개")
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(shown(window, "보고서 제출 수정"));
    });
    let todos = harness.core(async |app| {
        app.calendar()
            .todos(&from.to_string(), &to.to_string())
            .await
    });
    assert_eq!(todos.len(), 1);
    assert_eq!(todos[0].day, to.to_string());
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_todo_saved_into_the_next_month_brings_it_in_from_the_right(cx: &mut TestAppContext) {
    let to = month_day(1).checked_add(1.month()).ok().unwrap();
    let from = to - 1.days();
    let seed = |store: &Store, _: &str| seed_todo(store, "보고서 제출", from, false);
    let harness = calendar(cx, &[extensions::CALENDAR], Some(&seed)).await;
    harness
        .until(cx, |window, _| cell_mentions(window, from, "할 일 1개"))
        .await;
    set_cell(&harness, cx, from);
    press_button(&harness, cx, "보고서 제출 수정").await;
    finish_prefill(&harness, cx).await;
    harness.read(cx, |window, cx| choose_todo_date(window, cx, from, to));
    press_button(&harness, cx, "저장").await;
    harness
        .until(cx, |window, _| day_selected(window, to))
        .await;
    let arriving = harness.read(cx, |window, _| {
        window.find(to.to_string()).bounds().origin.x
    });
    harness.settle_motion(cx);
    let resting = harness.read(cx, |window, _| {
        window.find(to.to_string()).bounds().origin.x
    });
    assert!(arriving > resting, "{arriving:?} then {resting:?}");
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn reminders_open_their_todo_day_before_and_after_the_window_listens(
    cx: &mut TestAppContext,
) {
    let now = today();
    let pending_day = now.checked_add(1.month()).ok().unwrap();
    let live_day = now + 2.days();
    let seed = |store: &Store, _: &str| {
        store
            .calendar_create_todo(&TodoInput {
                title: "면담".into(),
                day: pending_day.to_string(),
                time: Some("10:00".into()),
                reminder_minutes: Some(30),
                ..TodoInput::default()
            })
            .map(drop)
    };
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::CALENDAR],
            seed: Some(&seed),
            reminder_before_listening: Some(&pending_day.to_string()),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            title(window).as_deref() == Some("캘린더")
                && day_selected(window, pending_day)
                && shown(window, "오전 10:00 면담")
        })
        .await;
    harness.read(cx, |window, _| {
        let todo = window.find_by_label("오전 10:00 면담");
        assert_eq!(todo.role(), Some(Role::ListItem));
        assert_eq!(todo.description(), Some("알림 30분 전"));
    });
    assert_eq!(
        harness.core(async |app| app.calendar().reminder_activation().await),
        None
    );
    harness.read(cx, |window, cx| open_page(window, "오늘", cx));
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("오늘"))
        .await;
    harness
        .app
        .calendar()
        .click_reminder_for_test(&live_day.to_string());
    harness
        .until(cx, |window, _| {
            title(window).as_deref() == Some("캘린더") && day_selected(window, live_day)
        })
        .await;
    harness.finish(cx).await;
}
