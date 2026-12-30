//! Calendar keyboard navigation and the todo form, backed by the real store.

use super::*;
use jiff::{civil::Date, ToSpan as _, ZonedDateTime};
use rhythm_core::storage::calendar::TodoInput;

const TODO: &str = "실험실 예약";
const DATED_NOTICE: &str = "신청 마감: 2026년 11월 23일까지";
const MEMO: &str = "학과 사무실";

async fn calendar(cx: &mut TestAppContext, seed: Option<Seed<'_>>) -> Harness {
    Harness::open(
        cx,
        Start {
            page: Page::Calendar,
            extensions: &[extensions::CALENDAR],
            seed,
            ..Start::default()
        },
    )
    .await
}

fn today() -> Date {
    ZonedDateTime::now().date()
}

fn seed_todo(store: &Store, _: &str) -> Result<(), String> {
    store
        .calendar_create_todo(&TodoInput {
            title: TODO.into(),
            day: today().to_string(),
            time: Some("15:30".into()),
            ..TodoInput::default()
        })
        .map(drop)
}

fn cell_label(window: &Window, day: &str) -> String {
    window.find(day.to_owned()).label().unwrap().to_owned()
}

fn todo(window: &mut Window, name: &str) -> bool {
    window
        .try_find_by_label(name)
        .is_some_and(|row| row.role() == Some(Role::ListItem))
}

async fn add_form(harness: &Harness, cx: &mut TestAppContext) {
    harness
        .until(cx, |window, _| enabled(window, "할 일 추가"))
        .await;
    harness.read(cx, |window, cx| click_in(window, "page", "할 일 추가", cx));
    harness.until(cx, |window, _| shown(window, "제목")).await;
    // The form grows in before its fields take clicks.
    harness.settle_motion(cx);
}

#[gpui_kit::test]
async fn a_todo_is_added_on_the_selected_day_with_its_time(cx: &mut TestAppContext) {
    let harness = calendar(cx, None).await;
    let now = today();
    let day = now
        .with()
        .day(if now.day() == 1 { 2 } else { 1 })
        .build()
        .unwrap()
        .to_string();
    harness.read(cx, |window, cx| window.click(day.clone(), cx));
    add_form(&harness, cx).await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "제목", cx);
        window.input(TODO, cx);
        click_in(window, "page", "메모 (선택)", cx);
        window.input(MEMO, cx);
        // One select names the hour with its 오전/오후; minutes wait for it.
        assert!(!shown(window, "오전"));
        assert!(!shown(window, "오후"));
        assert_eq!(window.find_by_label("시").role(), Some(Role::ComboBox));
        assert_eq!(window.find_by_label("분").role(), Some(Role::ComboBox));
        assert_eq!(window.find_by_label("시").value(), Some("시간 없음"));
        assert!(!enabled(window, "분"));
        click_in(window, "page", "시", cx);
    });
    // 시간 없음, then 오전 12시 to 오전 11시: 오후 1시 is 14 places down.
    for _ in 0..14 {
        harness.press(cx, "down");
    }
    harness.press(cx, "enter");
    harness.read(cx, |window, cx| {
        assert_eq!(window.find_by_label("시").value(), Some("오후 1시"));
        assert_eq!(window.find_by_label("분").value(), Some("00분"));
        assert!(enabled(window, "분"));
        assert_eq!(window.find_by_label("제목").value(), Some(TODO));
        assert!(enabled(window, "추가"));
        click_in(window, "page", "추가", cx);
    });
    harness
        .until(cx, |window, _| todo(window, "오후 1:00 실험실 예약"))
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            window.find_by_label("오후 1:00 실험실 예약").description(),
            Some(MEMO)
        );
        assert!(cell_label(window, &day).ends_with(", 할 일 1개"));
    });
    let todos = harness.core(async |app| app.calendar().todos(&day, &day).await);
    assert_eq!(todos.len(), 1);
    assert_eq!(todos[0].title, TODO);
    assert_eq!(todos[0].time.as_deref(), Some("13:00"));
    assert_eq!(todos[0].memo, MEMO);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn escape_closes_the_todo_form_and_returns_to_its_opener(cx: &mut TestAppContext) {
    let harness = calendar(cx, None).await;
    add_form(&harness, cx).await;
    harness.read(cx, |window, cx| click_in(window, "page", "제목", cx));
    harness.press(cx, "escape");
    harness.settle_motion(cx);
    harness
        .until(cx, |window, _| {
            !shown(window, "제목") && enabled(window, "할 일 추가")
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn return_on_the_selected_day_opens_the_add_form(cx: &mut TestAppContext) {
    let harness = calendar(cx, None).await;
    let day = today();
    harness.read(cx, |window, cx| window.click(day.to_string(), cx));
    harness.press(cx, "enter");
    harness.until(cx, |window, _| shown(window, "제목")).await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| click_in(window, "page", "제목", cx));
    harness.press(cx, "escape");
    harness.settle_motion(cx);
    harness.until(cx, |window, _| !shown(window, "제목")).await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn done_todos_list_after_open_ones(cx: &mut TestAppContext) {
    let day = today();
    let seed = |store: &Store, _: &str| {
        let done = store.calendar_create_todo(&TodoInput {
            title: "끝낸 일".into(),
            day: day.to_string(),
            time: Some("09:00".into()),
            ..TodoInput::default()
        })?;
        store.calendar_set_todo_done(done.id, true)?;
        store.calendar_create_todo(&TodoInput {
            title: "남은 일".into(),
            day: day.to_string(),
            time: Some("17:00".into()),
            ..TodoInput::default()
        })?;
        Ok(())
    };
    let harness = calendar(cx, Some(&seed)).await;
    harness
        .until(cx, |window, _| {
            todo(window, "오전 9:00 끝낸 일, 완료함") && todo(window, "오후 5:00 남은 일")
        })
        .await;
    harness.read(cx, |window, _| {
        let open = window.find_by_label("오후 5:00 남은 일");
        let done = window.find_by_label("오전 9:00 끝낸 일, 완료함");
        assert!(open.bounds().origin.y < done.bounds().origin.y);
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_todo_completes_and_reopens_with_the_checkbox(cx: &mut TestAppContext) {
    let day = today().to_string();
    let harness = calendar(cx, Some(&seed_todo)).await;
    let open = format!("{TODO} 완료 표시");
    let done = format!("{TODO} 완료함");
    harness.until(cx, |window, _| enabled(window, &open)).await;
    assert!(harness.read(cx, |window, _| cell_label(window, &day)
        .ends_with("오늘, 할 일 1개")));
    harness.read(cx, |window, cx| click_in(window, "page", &open, cx));
    harness
        .until(cx, |window, _| {
            todo(window, "오후 3:30 실험실 예약, 완료함")
        })
        .await;
    // A completed todo no longer counts on its day.
    assert!(harness.read(cx, |window, _| cell_label(window, &day).ends_with(", 오늘")));
    harness.read(cx, |window, cx| click_in(window, "page", &done, cx));
    harness.until(cx, |window, _| enabled(window, &open)).await;
    assert!(harness.read(cx, |window, _| cell_label(window, &day)
        .ends_with("오늘, 할 일 1개")));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn deleting_a_todo_requires_confirmation(cx: &mut TestAppContext) {
    let harness = calendar(cx, Some(&seed_todo)).await;
    let edit = format!("{TODO} 수정");
    let delete = format!("{TODO} 삭제");
    harness.until(cx, |window, _| enabled(window, &edit)).await;
    harness.read(cx, |window, cx| click_in(window, "page", &edit, cx));
    harness.settle_motion(cx);
    harness
        .until(cx, |window, _| enabled(window, &delete))
        .await;
    harness.read(cx, |window, cx| click_in(window, "page", &delete, cx));
    harness
        .until(cx, |window, _| window.try_find("cancel").is_some())
        .await;
    // The question is the dialog's heading, with no detail under it, and
    // keyboard focus starts on 취소.
    harness.read(cx, |window, _| {
        let title = window.find("confirm-title");
        assert_eq!(title.role(), Some(Role::Heading));
        assert_eq!(title.label(), Some("'실험실 예약' 할 일을 삭제할까요?"));
        assert!(window.try_find("confirm-message").is_none());
        assert_eq!(
            window.find("confirm-announcement").value(),
            Some("'실험실 예약' 할 일을 삭제할까요?")
        );
        assert!(focused(window.find("cancel")));
    });
    // Return never confirms: on 취소 it answers no.
    harness.press(cx, "enter");
    harness.until_dialog_closed(cx).await;
    assert_eq!(
        harness
            .core(async |app| app
                .calendar()
                .todos(&today().to_string(), &today().to_string())
                .await)
            .len(),
        1,
        "Return confirmed the deletion"
    );
    harness
        .until(cx, |window, _| enabled(window, &delete))
        .await;
    harness.read(cx, |window, cx| click_in(window, "page", &delete, cx));
    harness
        .until(cx, |window, _| window.try_find("cancel").is_some())
        .await;
    harness.read(cx, |window, cx| window.click("cancel", cx));
    harness
        .until(cx, |window, _| {
            window.try_find("cancel").is_none() && enabled(window, &delete)
        })
        .await;
    assert_eq!(
        harness
            .core(async |app| app
                .calendar()
                .todos(&today().to_string(), &today().to_string())
                .await)
            .len(),
        1
    );
    harness.read(cx, |window, cx| click_in(window, "page", &delete, cx));
    harness
        .until(cx, |window, _| window.try_find("ok").is_some())
        .await;
    harness.read(cx, |window, cx| window.click("ok", cx));
    harness
        .until(cx, |window, _| {
            shown(window, "할 일을 삭제했습니다.") && !shown(window, &delete)
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn arrow_and_page_keys_cross_months_and_keep_grid_focus(cx: &mut TestAppContext) {
    let now = today();
    let harness = calendar(cx, None).await;
    let first = now.first_of_month();
    harness.read(cx, |window, cx| window.click(first.to_string(), cx));
    let previous = first.yesterday().ok().unwrap();
    let earlier = previous.checked_sub(1.month()).ok().unwrap();
    fn selected(window: &Window, day: Date) {
        let grid = window.find("calendar-grid");
        assert_eq!(grid.role(), Some(Role::Grid));
        assert_eq!(
            grid.label(),
            Some(format!("{}년 {}월", day.year(), day.month()).as_str())
        );
        let cell = window.find(day.to_string());
        assert_eq!(cell.role(), Some(Role::GridCell));
        assert_eq!(cell.selected(), Some(true));
        assert!(focused(cell));
    }
    harness.read(cx, |window, _| {
        selected(window, first);
        assert_eq!(
            window.find("calendar-day-heading").role(),
            Some(Role::Heading)
        );
    });
    let later = earlier.checked_add(1.month()).ok().unwrap();
    for (key, day) in [
        ("left", previous),
        ("pageup", earlier),
        ("pagedown", later),
        // A week down from the previous month's last week crosses back.
        ("down", later + 7.days()),
        ("up", later),
    ] {
        harness.press(cx, key);
        harness.read(cx, |window, _| selected(window, day));
    }
    // A click leaves focus where it was, so it first leaves the grid.
    harness.press(cx, "tab");
    harness.read(cx, |window, _| {
        assert!(!focused(window.find(later.to_string())))
    });
    harness.read(cx, |window, cx| click_in(window, "page", "오늘로 이동", cx));
    harness.read(cx, |window, _| selected(window, now));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_later_month_enters_from_the_right_and_an_earlier_one_from_the_left(
    cx: &mut TestAppContext,
) {
    let harness = calendar(cx, None).await;
    let now = today().with().day(15).build().unwrap();
    let next = now.checked_add(1.month()).ok().unwrap();
    for (button, day, later) in [("다음 달", next, true), ("이전 달", now, false)] {
        harness.settle_motion(cx);
        harness.read(cx, |window, cx| click_in(window, "page", button, cx));
        let arriving = harness.read(cx, |window, _| {
            window.find(day.to_string()).bounds().origin.x
        });
        harness.settle_motion(cx);
        let resting = harness.read(cx, |window, _| {
            window.find(day.to_string()).bounds().origin.x
        });
        assert_eq!(
            arriving > resting,
            later,
            "{button}: {arriving:?} then {resting:?}"
        );
        assert_ne!(arriving, resting, "{button}");
    }
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn changing_the_month_discards_the_open_todo_form(cx: &mut TestAppContext) {
    let harness = calendar(cx, None).await;
    add_form(&harness, cx).await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "제목", cx);
        window.input(TODO, cx);
        click_in(window, "page", "다음 달", cx);
    });
    harness
        .until(cx, |window, _| {
            !shown(window, "제목") && enabled(window, "할 일 추가")
        })
        .await;
    add_form(&harness, cx).await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label("제목").value(), Some(""))
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_closed_todo_form_folds_away_without_answering_clicks(cx: &mut TestAppContext) {
    let harness = calendar(cx, None).await;
    add_form(&harness, cx).await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "제목", cx);
        window.input(TODO, cx);
        click_in(window, "page", "취소", cx);
    });
    // Still folding away: drawn, but its 추가 no longer answers.
    harness.read(cx, |window, cx| {
        assert!(shown(window, "제목"));
        click_in(window, "page", "추가", cx);
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        assert!(!shown(window, "제목"));
        assert!(enabled(window, "할 일 추가"));
    });
    let day = today().to_string();
    assert!(harness
        .core(async |app| app.calendar().todos(&day, &day).await)
        .is_empty());
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn twenty_four_hour_setting_changes_todo_rows_and_the_time_editor(cx: &mut TestAppContext) {
    let day = today().to_string();
    let harness = calendar(cx, Some(&seed_todo)).await;
    harness
        .until(cx, |window, _| todo(window, "오후 3:30 실험실 예약"))
        .await;
    // 설정 opens on 일반 the first time in a run.
    harness.read(cx, |window, cx| open_page(window, "설정", cx));
    harness.read(cx, |window, cx| click(window, "24시간", cx));
    harness
        .until(cx, |window, _| {
            window.find_by_label("24시간").checked() == Some(true)
        })
        .await;
    harness.read(cx, |window, cx| open_page(window, "캘린더", cx));
    harness
        .until(cx, |window, _| todo(window, "15:30 실험실 예약"))
        .await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "실험실 예약 수정", cx)
    });
    // The row opens into its form before the fields take clicks.
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        assert!(!shown(window, "오전"));
        assert!(!shown(window, "오후"));
        assert_eq!(window.find_by_label("시").value(), Some("15시"));
        assert_eq!(window.find_by_label("분").value(), Some("30분"));
        click_in(window, "page", "시", cx);
    });
    // 시간 없음, then 0시 to 23시: midnight is 15 places above 15시.
    for _ in 0..15 {
        harness.press(cx, "up");
    }
    harness.press(cx, "enter");
    harness.read(cx, |window, cx| {
        assert_eq!(window.find_by_label("시").value(), Some("0시"));
        assert_eq!(window.find_by_label("분").value(), Some("30분"));
        click_in(window, "page", "저장", cx);
    });
    harness
        .until(cx, |window, _| todo(window, "00:30 실험실 예약"))
        .await;
    let todos = harness.core(async |app| app.calendar().todos(&day, &day).await);
    assert_eq!(todos.len(), 1);
    assert_eq!(todos[0].time.as_deref(), Some("00:30"));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn disabling_calendar_removes_its_page_and_the_reader_todo_action(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES, extensions::CALENDAR],
            notices: &[DATED_NOTICE],
            ..Start::default()
        },
    )
    .await;
    async fn open_notice(harness: &Harness, cx: &mut TestAppContext) {
        harness
            .until(cx, |window, _| row_titles(window) == [DATED_NOTICE])
            .await;
        harness.read(cx, |window, cx| {
            let notice = row(window, DATED_NOTICE);
            click_on(window, &notice, cx);
        });
        harness
            .until(cx, |window, _| window.try_find("reader-title").is_some())
            .await;
    }
    open_notice(&harness, cx).await;
    let action = |window: &mut Window| {
        window
            .within("page")
            .find_all_by_role(Role::Button)
            .into_iter()
            .any(|button| {
                button
                    .label()
                    .is_some_and(|label| label.ends_with(" 할 일로 추가"))
            })
    };
    harness.until(cx, |window, _| action(window)).await;
    harness.press(cx, "escape");
    harness.read(cx, |window, cx| open_page(window, "설정", cx));
    harness.read(cx, |window, cx| click(window, "확장 기능", cx));
    harness.read(cx, |window, cx| {
        click_in(window, "page", "캘린더 사용 설정", cx)
    });
    harness
        .until(cx, |window, _| {
            window.find_by_label("캘린더 사용 설정").checked() == Some(false)
                && window
                    .within("sidebar")
                    .try_find_by_label("캘린더")
                    .is_none()
        })
        .await;
    harness.read(cx, |window, cx| open_page(window, "받은 소식", cx));
    open_notice(&harness, cx).await;
    harness
        .until(cx, |window, _| {
            window
                .try_find("공지 속 날짜")
                .is_some_and(|heading| heading.role() == Some(Role::Heading))
        })
        .await;
    harness.read(cx, |window, _| assert!(!action(window)));
    harness.finish(cx).await;
}

const COURSE: &str = "자료구조실습";
const WEEK_TASK: &str = "주간 실습 과제";

fn week_link(window: &mut Window, label: &str) -> Option<ElementSnapshot> {
    window
        .within("page")
        .find_all_by_role(Role::Link)
        .into_iter()
        .find(|item| item.label() == Some(label))
}

#[gpui_kit::test]
async fn the_week_does_not_repeat_published_notices(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::WEEK, extensions::NOTICES],
            notices: &["새 공지"],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            window.try_find("week-heading").is_some() && window.try_find("week-loading").is_none()
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(!shown(window, "새 공지"));
        assert!(window
            .try_find_by_label("외 1개 · 받은 소식에서 모두 보기")
            .is_none());
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn week_days_open_the_named_calendar_day_by_keyboard_and_mouse(cx: &mut TestAppContext) {
    let first = today() + 1.days();
    let second = first + 1.days();
    let label = |day: Date| {
        let weekday = ["일", "월", "화", "수", "목", "금", "토"]
            [day.weekday().to_sunday_zero_offset() as usize];
        format!("{weekday} {}, 일정 없음", day.day())
    };
    let first_label = label(first);
    let second_label = label(second);
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::WEEK, extensions::CALENDAR],
            notices: &["확인 공지"],
            ..Start::default()
        },
    )
    .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| open_page(window, "오늘", cx));
    harness
        .until(cx, |window, _| window.try_find("week-loading").is_none())
        .await;
    harness.read(cx, |window, _| {
        assert!(week_link(window, &first_label).is_some());
    });
    for _ in 0..24 {
        if harness.read(cx, |window, _| {
            week_link(window, &first_label).is_some_and(focused)
        }) {
            break;
        }
        harness.press(cx, "tab");
    }
    harness.read(cx, |window, _| {
        assert!(focused(week_link(window, &first_label).unwrap()))
    });
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            title(window).as_deref() == Some("캘린더")
                && window
                    .try_find(first.to_string())
                    .is_some_and(|cell| cell.selected() == Some(true))
        })
        .await;

    harness.read(cx, |window, cx| open_page(window, "오늘", cx));
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        assert!(week_link(window, &second_label).is_some());
        click_in(window, "page", &second_label, cx);
    });
    harness
        .until(cx, |window, _| {
            title(window).as_deref() == Some("캘린더")
                && window
                    .try_find(second.to_string())
                    .is_some_and(|cell| cell.selected() == Some(true))
        })
        .await;

    harness.core(async |app| {
        app.settings()
            .set_extension(extensions::CALENDAR, false)
            .await
    });
    harness.reload(cx);
    harness
        .until(cx, |window, _| {
            window.try_find("week-heading").is_some()
                && window
                    .within(format!("week-day-{second}"))
                    .try_find("day-label")
                    .and_then(|label| label.value().map(str::to_owned))
                    .is_some_and(|value| value.ends_with(", 일정 없음"))
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(week_link(window, &second_label).is_none());
        let day = window.within(format!("week-day-{second}"));
        assert_eq!(day.find("day-label").role(), Some(Role::Label));
        assert!(day.try_find("empty-day").is_none());
    });
    harness.finish(cx).await;
}

fn week_task(day: Date) -> rhythm_core::storage::cybercampus::TaskInput {
    rhythm_core::storage::cybercampus::TaskInput {
        category: "report".into(),
        item_id: "target".into(),
        label: "과제".into(),
        title: WEEK_TASK.into(),
        due_at: Some(format!("{day}T23:59")),
        pending: true,
        ..Default::default()
    }
}

fn seed_week_task(store: &Store, day: Date) -> Result<(), String> {
    use rhythm_core::storage::cybercampus::CourseInput;

    store.subscribe("cybercampus", true)?;
    store.cybercampus_set_courses(
        &[CourseInput {
            key: "course".into(),
            name: COURSE.into(),
            year: day.year().into(),
            term: "2".into(),
            assistant: false,
        }],
        true,
    )?;
    store.cybercampus_replace_tasks("course", &[week_task(day)])
}

#[gpui_kit::test]
async fn task_course_links_to_the_course_while_its_board_is_subscribed(cx: &mut TestAppContext) {
    let day = today().tomorrow().ok().unwrap();
    let seed = |store: &Store, _: &str| seed_week_task(store, day);
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Tasks,
            extensions: &[extensions::CYBERCAMPUS],
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    // The course becomes a link only once the window's own read has loaded the
    // sources, which can land after the page's task read (#700).
    harness
        .until(cx, |window, _| {
            window
                .within("page")
                .find_all_by_role(Role::Link)
                .iter()
                .any(|link| link.label() == Some(COURSE))
        })
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        let course = window.within("page").find_by_label(COURSE);
        assert_eq!(course.role(), Some(Role::Link));
        click_on(window, &course, cx);
    });
    harness
        .until(cx, |window, _| title(window).as_deref() == Some(COURSE))
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find("course-course").selected(), Some(true));
    });

    harness.read(cx, |window, cx| open_page(window, "과제·마감", cx));
    harness.core(async |app| app.archive().subscribe("cybercampus", false).await);
    harness.reload(cx);
    harness
        .until(cx, |window, _| {
            window.try_find("course-report-target").is_some()
                && window.try_find("task-course").is_none()
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window
            .find("course-report-target")
            .description()
            .unwrap()
            .contains(COURSE));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn week_task_opens_its_history_row_with_focus_and_scroll(cx: &mut TestAppContext) {
    let day = today() + 2.days();
    let seed = |store: &Store, _: &str| seed_week_task(store, day);
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::WEEK, extensions::CYBERCAMPUS],
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    let week_id = "week-task-course-report-target";
    harness
        .until(cx, |window, _| window.try_find(week_id).is_some())
        .await;
    // The task is submitted after the week pane last read it. The Tasks
    // page will find it in history when it reads its own rows on entry.
    harness.core(async |app| {
        with_store(app.store_for_test(), |store| {
            let mut tasks: Vec<_> = (0..24)
                .map(|index| {
                    let mut task = week_task(day + 1.days());
                    task.category = "quiz".into();
                    task.pending = false;
                    task.submitted_at = Some(format!("{day}T11:00"));
                    task.item_id = if index == 0 {
                        "target".into()
                    } else {
                        index.to_string()
                    };
                    task.title = format!("다른 과제 {index}");
                    task
                })
                .collect();
            let mut submitted = week_task(day);
            submitted.pending = false;
            submitted.submitted_at = Some(format!("{day}T11:00"));
            tasks.push(submitted);
            store.cybercampus_replace_tasks("course", &tasks)
        })
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        let row = window.find(week_id);
        assert_eq!(row.role(), Some(Role::Button));
        click_in(window, "page", row.label().unwrap(), cx);
    });
    harness
        .until(cx, |window, _| {
            title(window).as_deref() == Some("과제·마감")
        })
        .await;
    harness
        .until(cx, |window, cx| {
            window.simulate_next_frame(cx);
            window.try_find("course-report-target").is_some()
        })
        .await;
    // Exercise the reveal callbacks while the last history row is still
    // clipped, then finish the disclosure animation.
    for _ in 0..4 {
        cx.executor().advance_clock(Duration::from_millis(16));
        harness.read(cx, |window, cx| window.simulate_next_frame(cx));
    }
    harness.read(cx, |window, _| {
        let row = window.find("course-report-target");
        assert!(!row.visible(), "history is still expanding");
        assert!(!focused(row), "focus waits for the history to expand");
    });
    harness.settle_motion(cx);
    // The headless platform leaves frame callbacks to the test.
    for _ in 0..3 {
        harness.read(cx, |window, cx| window.simulate_next_frame(cx));
    }
    harness.read(cx, |window, _| {
        let row = window.find("course-report-target");
        assert_eq!(row.role(), Some(Role::ListItem));
        assert!(row.label().unwrap().contains(WEEK_TASK));
        let viewport = window.find("page").bounds();
        assert!(
            viewport.contains(&row.bounds().center()),
            "the task row is in view"
        );
        assert!(row.visible(), "history no longer clips the task row");
        assert!(focused(row), "the task row has focus");
        assert!(!focused(window.find("course-quiz-target")));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_failed_task_read_never_reads_as_a_free_week_and_retries_the_context(
    cx: &mut TestAppContext,
) {
    use rhythm_core::app::TestCall;

    const RETRY: &str = "앞으로 7일 다시 시도";
    let day = today() + 2.days();
    let seed = |store: &Store, _: &str| seed_week_task(store, day);
    let start = Start {
        extensions: &[extensions::WEEK, extensions::CYBERCAMPUS],
        seed: Some(&seed),
        ..Start::default()
    };
    let (profile, backend, commands) = test_profile(&start, true);
    backend
        .app
        .fail_for_test(TestCall::CybercampusTasks, Some("과제를 읽지 못했습니다."));
    let harness = Harness::open_unloaded(cx, Page::Today, profile, backend, commands);
    harness.wait_for_snapshot(cx).await;
    let week_id = "week-task-course-report-target";
    harness
        .until(cx, |window, _| {
            window.try_find("week-loading").is_none()
                && window.try_find("week-error").is_some_and(|node| {
                    node.role() == Some(Role::Alert)
                        && node.label() == Some("일부 일정을 불러오지 못했습니다.")
                })
        })
        .await;
    harness.read(cx, |window, _| {
        let page = window.within("page");
        assert!(page.find_all("empty-day").is_empty());
        let names = page.find_all("day-label");
        assert_eq!(names.len(), 7);
        assert!(names
            .iter()
            .all(|name| !name.value().unwrap().ends_with("일정 없음")));
        assert!(window.try_find(week_id).is_none());
        assert!(window.try_find("today-context-error").is_none());
    });
    let reads = harness.app.calls_for_test(TestCall::CybercampusTasks);
    harness.app.fail_for_test(TestCall::CybercampusTasks, None);
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| click_in(window, "page", RETRY, cx));
    harness
        .until(cx, |window, _| {
            window.try_find("week-error").is_none() && window.try_find(week_id).is_some()
        })
        .await;
    assert!(harness.app.calls_for_test(TestCall::CybercampusTasks) > reads);
    harness.finish(cx).await;
}
