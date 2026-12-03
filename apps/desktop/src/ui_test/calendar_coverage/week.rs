use super::*;

const OPEN_TODO: &str = "할 일 장학금 서류";
const IN_PROGRESS: &str = "일정 장학 설명회";

async fn ready(harness: &Harness, cx: &mut TestAppContext) {
    harness
        .until(cx, |window, _| {
            window.try_find("week-heading").is_some_and(|node| {
                node.role() == Some(Role::Heading) && node.label() == Some("앞으로 7일")
            }) && window.try_find("week-loading").is_none()
        })
        .await;
}

fn buttons_on(window: &mut Window, day: NaiveDate) -> Vec<ElementSnapshot> {
    window
        .within(format!("week-day-{day}"))
        .find_all_by_role(Role::Button)
}

fn has_entry(window: &mut Window, day: NaiveDate, label: &str) -> bool {
    buttons_on(window, day)
        .iter()
        .any(|node| node.label() == Some(label))
}

fn day_names(window: &mut Window) -> Vec<String> {
    window
        .within("week-pane")
        .find_all("day-label")
        .iter()
        .map(|node| {
            assert_eq!(node.role(), Some(Role::Label));
            node.value().unwrap().to_owned()
        })
        .collect()
}

#[gpui_kit::test]
async fn the_week_keeps_an_ongoing_notice_span_and_links_back_to_its_reader(
    cx: &mut TestAppContext,
) {
    let held = hold_today();
    let day = held.date;
    let seed = |store: &Store, board: &str| {
        let detail = format!(
            "행사 일시: {} 13:00 ~ {} 17:00",
            written_day(day - Days::new(1)),
            written_day(day + Days::new(1))
        );
        dated_notice(
            store,
            board,
            1,
            "장학 설명회",
            day - Days::new(2),
            &detail,
            true,
        )
        .map(drop)
    };
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::WEEK, extensions::NOTICES],
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    ready(&harness, cx).await;
    harness.read(cx, |window, cx| {
        let first = buttons_on(window, day);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].label(), Some(IN_PROGRESS));
        let second = buttons_on(window, day + Days::new(1));
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].label(), Some(IN_PROGRESS));
        assert!(second[0].description().unwrap().contains("오후 5:00"));
        assert!(buttons_on(window, day + Days::new(2)).is_empty());
        click_on(window, &first[0], cx);
    });
    harness
        .until(cx, |window, _| {
            window
                .try_find("reader-title")
                .is_some_and(|node| node.label() == Some("장학 설명회"))
        })
        .await;
    harness.press(cx, "escape");
    harness
        .until(cx, |window, _| {
            window.try_find("reader-title").is_none()
                && buttons_on(window, day)
                    .into_iter()
                    .any(|row| row.label() == Some(IN_PROGRESS) && focused(row))
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_week_lists_seven_days_and_puts_future_notice_dates_in_later(cx: &mut TestAppContext) {
    let held = hold_today();
    let day = held.date;
    let seed = |store: &Store, board: &str| {
        for index in 0..7 {
            let name = format!("오늘 소식 {index}");
            dated_notice(store, board, index, &name, day, "본문", false)?;
        }
        dated_notice(
            store,
            board,
            7,
            "예약 게시 공지",
            day + Days::new(4),
            "본문",
            false,
        )?;
        let older = day - Days::new(1);
        for (index, name, offset) in [(8, "이번 주 공지", 6), (9, "다음 주 공지", 8)] {
            dated_notice(
                store,
                board,
                index,
                name,
                older,
                &format!(
                    "장학금 신청 마감: {}까지",
                    written_day(day + Days::new(offset))
                ),
                true,
            )?;
        }
        Ok(())
    };
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::WEEK, extensions::NOTICES],
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    ready(&harness, cx).await;
    let ordinary = harness.read(cx, |window, _| {
        let names = day_names(window);
        assert_eq!(names.len(), 7);
        assert!(names[0].contains("오늘"));
        assert!(names[1..].iter().all(|name| !name.contains("오늘")));
        let rows = buttons_on(window, day);
        assert_eq!(rows.len(), 5);
        assert!(rows
            .iter()
            .all(|row| row.label().unwrap().starts_with("오늘 소식")));
        assert!(value_containing(window, "외 2건"));
        assert!(has_entry(window, day + Days::new(4), "예약 게시 공지"));
        let last = buttons_on(window, day + Days::new(6));
        assert_eq!(last.len(), 1);
        assert_eq!(last[0].label(), Some("마감 이번 주 공지"));
        assert!(last[0].description().unwrap().contains("원문 확인"));
        assert_eq!(
            window.find("week-later-heading").label(),
            Some("이후 공지 날짜")
        );
        let later = window
            .within("week-later-dates")
            .find_all_by_role(Role::Button);
        assert_eq!(later.len(), 1);
        assert!(later[0].label().unwrap().ends_with("마감 다음 주 공지"));
        rows[3].label().unwrap().to_owned()
    });
    // An ordinary publication row opens its reader and takes focus back.
    harness.read(cx, |window, cx| {
        click_in(window, "week-pane", &ordinary, cx)
    });
    harness
        .until(cx, |window, _| {
            window
                .try_find("reader-title")
                .is_some_and(|node| node.label() == Some(ordinary.as_str()))
        })
        .await;
    harness.press(cx, "escape");
    harness
        .until(cx, |window, _| {
            window.try_find("reader-title").is_none()
                && buttons_on(window, day)
                    .into_iter()
                    .any(|row| row.label() == Some(ordinary.as_str()) && focused(row))
        })
        .await;
    harness.read(cx, |window, cx| {
        let later = window
            .within("week-later-dates")
            .find_all_by_role(Role::Button);
        let label = later[0].label().unwrap();
        click_in(window, "week-pane", label, cx);
    });
    harness
        .until(cx, |window, _| {
            window
                .try_find("reader-title")
                .is_some_and(|node| node.label() == Some("다음 주 공지"))
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_week_opens_todos_and_academic_events_on_the_clicked_day(cx: &mut TestAppContext) {
    let held = hold_today();
    let day = held.date;
    let todo_day = day + Days::new(1);
    let middle = day + Days::new(4);
    let seed = |store: &Store, _: &str| {
        seed_todo(store, "장학금 서류", todo_day, false)?;
        seed_todo(store, "끝낸 일", todo_day, true)?;
        seed_todo(store, "다음 주 일", day + Days::new(8), false)?;
        academic_event(store, day + Days::new(3), day + Days::new(5))
    };
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::WEEK, extensions::CALENDAR, extensions::NOTICES],
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    ready(&harness, cx).await;
    harness.read(cx, |window, cx| {
        let todos = buttons_on(window, todo_day);
        assert_eq!(todos.len(), 1);
        assert_eq!(todos[0].label(), Some(OPEN_TODO));
        assert_eq!(todos[0].description(), Some("캘린더에서 보기"));
        for offset in 3..=5 {
            assert!(has_entry(window, day + Days::new(offset), "학사 중간시험"));
        }
        assert!(!has_entry(window, day + Days::new(2), "학사 중간시험"));
        assert!(!has_entry(window, day + Days::new(6), "학사 중간시험"));
        click_on(window, &todos[0], cx);
    });
    harness
        .until(cx, |window, _| {
            day_selected(window, todo_day)
                && window
                    .try_find_by_label("장학금 서류")
                    .is_some_and(|node| node.role() == Some(Role::ListItem))
        })
        .await;
    harness.read(cx, |window, cx| open_page(window, "오늘", cx));
    ready(&harness, cx).await;
    harness.read(cx, |window, cx| {
        let entries = buttons_on(window, middle);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].label(), Some("학사 중간시험"));
        assert!(entries[0].description().unwrap().contains("학교 학사 일정"));
        click_on(window, &entries[0], cx);
    });
    harness
        .until(cx, |window, _| {
            day_selected(window, middle) && shown(window, "중간시험 할 일로 추가")
        })
        .await;
    harness.read(cx, |window, cx| open_page(window, "오늘", cx));
    ready(&harness, cx).await;
    harness.core(async |app| {
        app.settings()
            .set_extension(extensions::CALENDAR, false)
            .await
    });
    harness.reload(cx);
    harness
        .until(cx, |window, _| !shown(window, "캘린더"))
        .await;
    ready(&harness, cx).await;
    harness.read(cx, |window, _| {
        assert_eq!(day_names(window).len(), 7);
        assert!(!has_entry(window, todo_day, OPEN_TODO));
        assert!(!has_entry(window, middle, "학사 중간시험"));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn an_empty_today_explains_local_storage_and_opens_setup(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::WEEK, extensions::RECOMMENDATIONS],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| shown(window, "초기 설정 열기"))
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find("first-run-heading").role(), Some(Role::Heading));
        assert!(value_containing(window, "이 기기에만 저장합니다"));
        assert!(value_containing(window, "설정 → 데이터 및 정보"));
        let steps = window
            .within("first-run-steps")
            .find_all_by_role(Role::ListItem);
        assert!(steps.iter().any(|step| step
            .label()
            .unwrap()
            .contains("서강대학교 공지나 사이버캠퍼스")));
        assert!(steps
            .iter()
            .any(|step| step.label().unwrap().contains("AI 분류, 알림·백그라운드")));
    });
    press_button(&harness, cx, "초기 설정 열기").await;
    harness
        .until(cx, |window, _| {
            window.try_find("setup-title").is_some_and(|node| {
                node.label() == Some("Rhythm에 오신 것을 환영합니다") && focused(node)
            })
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_populated_today_omits_the_first_run_guide(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[
                extensions::WEEK,
                extensions::RECOMMENDATIONS,
                extensions::NOTICES,
            ],
            notices: &["학과 공지"],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| window.try_find("picks-heading").is_some())
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find("picks-heading").role(), Some(Role::Heading));
        assert!(window.try_find("first-run-heading").is_none());
        assert!(!shown(window, "초기 설정 열기"));
    });
    harness.finish(cx).await;
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
async fn the_week_rolls_over_at_local_midnight(cx: &mut TestAppContext) {
    use chrono::{Local, TimeZone as _, Utc};

    let day = NaiveDate::from_ymd_opt(2026, 10, 24).unwrap();
    let local = |day: NaiveDate, hour, minute| {
        Local
            .from_local_datetime(&day.and_hms_opt(hour, minute, 0).unwrap())
            .single()
            .unwrap()
            .with_timezone(&Utc)
    };
    let clock = TestTime;
    clock.set(local(day, 23, 59));
    let seed = |store: &Store, board: &str| {
        dated_notice(store, board, 1, "어제의 공지", day, "본문", false).map(drop)
    };
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::WEEK, extensions::NOTICES],
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    ready(&harness, cx).await;
    harness.read(cx, |window, _| {
        assert!(has_entry(window, day, "어제의 공지"));
        assert!(day_names(window)[0].contains("오늘"));
    });
    let tomorrow = day + Days::new(1);
    clock.set(local(tomorrow, 0, 1));
    cx.executor().advance_clock(Duration::from_secs(2));
    harness
        .until(cx, |window, _| {
            window.try_find("week-loading").is_none()
                && day_names(window)
                    .first()
                    .is_some_and(|name| name.contains("25일"))
        })
        .await;
    harness.read(cx, |window, _| {
        let names = day_names(window);
        assert_eq!(names.len(), 7);
        assert!(names[0].contains("오늘"));
        assert!(names[6].contains("31일"));
        assert!(names[1..].iter().all(|name| !name.contains("오늘")));
        assert!(!shown(window, "어제의 공지"));
    });
    harness.finish(cx).await;
}
