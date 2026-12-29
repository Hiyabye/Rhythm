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

fn buttons_on(window: &mut Window, day: Date) -> Vec<ElementSnapshot> {
    window
        .within(format!("week-day-{day}"))
        .find_all_by_role(Role::Button)
}

fn has_entry(window: &mut Window, day: Date, label: &str) -> bool {
    buttons_on(window, day)
        .iter()
        .any(|node| node.label() == Some(label))
}

fn day_names(window: &mut Window) -> Vec<String> {
    window
        .within("page")
        .find_all("day-label")
        .iter()
        .map(|node| {
            assert_eq!(node.role(), Some(Role::Label));
            node.value().unwrap().to_owned()
        })
        .collect()
}

#[gpui_kit::test]
async fn today_agenda_precedes_the_week_and_shows_only_open_work(cx: &mut TestAppContext) {
    let held = hold_today();
    let day = held.date;
    let seed = |store: &Store, board: &str| {
        seed_todo(store, "오늘 제출", day, false)?;
        seed_todo(store, "끝낸 할 일", day, true)?;
        dated_notice(
            store,
            board,
            1,
            "오늘 마감 공지",
            day - 1.days(),
            &format!("신청 마감: {}까지", written_day(day)),
            true,
        )?;
        Ok(())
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
    harness.read(cx, |window, _| {
        let agenda = window.within("today-agenda");
        assert!(agenda.try_find_by_label("할 일 오늘 제출").is_some());
        assert!(agenda.try_find_by_label("마감 오늘 마감 공지").is_some());
        assert!(agenda.try_find_by_label("할 일 끝낸 할 일").is_none());
        assert!(
            window.find("today-agenda-heading").bounds().top()
                < window.find("week-heading").bounds().top()
        );
        assert!(window.try_find(format!("week-day-{day}")).is_none());
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn overdue_todos_carry_into_today_and_complete_in_place(cx: &mut TestAppContext) {
    let held = hold_today();
    let day = held.date;
    let older = day - 2.days();
    let yesterday = day - 1.days();
    let tomorrow = day + 1.days();
    let older_mark = if older.year() == day.year() {
        format!("{}월 {}일", older.month(), older.day())
    } else {
        format!("{}년 {}월 {}일", older.year(), older.month(), older.day())
    };
    let older_label = format!("{older_mark} 이틀 전 일");
    let seed = |store: &Store, _: &str| {
        seed_todo(store, "어제 남은 일", yesterday, false)?;
        seed_todo(store, "이틀 전 일", older, false)?;
        seed_todo(store, "끝낸 지난 일", day - 3.days(), true)?;
        seed_todo(store, "오늘 일", day, false)?;
        seed_todo(store, "내일 일", tomorrow, false)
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
        let agenda = window.within("today-agenda");
        let older_row = agenda.find_by_label(&older_label);
        let yesterday_row = agenda.find_by_label("어제 어제 남은 일");
        let today_row = agenda.find_by_label("할 일 오늘 일");
        // Overdue todos come before today's work, oldest first.
        assert!(older_row.bounds().top() < yesterday_row.bounds().top());
        assert!(yesterday_row.bounds().top() < today_row.bounds().top());
        // Finished todos are not carried in; the finished-at label is absent.
        assert!(agenda.try_find_by_label("끝낸 지난 일 완료 표시").is_none());
        assert!(agenda.try_find_by_label("끝낸 지난 일").is_none());
        let checkbox = agenda.find_by_label("어제 남은 일 완료 표시");
        assert_eq!(checkbox.role(), Some(Role::CheckBox));
        assert_eq!(checkbox.checked(), Some(false));
        click_on(window, &checkbox, cx);
    });
    harness
        .until(cx, |window, _| {
            let agenda = window.within("today-agenda");
            agenda.try_find_by_label("어제 어제 남은 일").is_none()
                && agenda.try_find_by_label("어제 남은 일 완료 표시").is_none()
                && agenda.try_find_by_label(&older_label).is_some()
                && agenda.try_find_by_label("할 일 오늘 일").is_some()
        })
        .await;
    let stored = harness.core(async |app| {
        app.calendar()
            .todos(&older.to_string(), &day.to_string())
            .await
    });
    let yesterday_todo = stored
        .iter()
        .find(|todo| todo.title == "어제 남은 일")
        .unwrap();
    assert!(yesterday_todo.done, "완료 표시 persists in the store");
    assert!(
        !stored
            .iter()
            .find(|todo| todo.title == "오늘 일")
            .unwrap()
            .done
    );

    // The week pane's checkbox completes a future todo as well.
    harness.read(cx, |window, cx| {
        let checkbox = window
            .within(format!("week-day-{tomorrow}"))
            .find_by_label("내일 일 완료 표시");
        assert_eq!(checkbox.role(), Some(Role::CheckBox));
        click_on(window, &checkbox, cx);
    });
    harness
        .until(cx, |window, _| {
            let day = window.within(format!("week-day-{tomorrow}"));
            day.try_find_by_label("내일 일 완료 표시").is_none()
                && day.try_find_by_label("할 일 내일 일").is_none()
        })
        .await;
    let stored = harness.core(async |app| {
        app.calendar()
            .todos(&tomorrow.to_string(), &tomorrow.to_string())
            .await
    });
    assert!(stored[0].done);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn today_quick_add_saves_untimed_todos_for_today(cx: &mut TestAppContext) {
    let held = hold_today();
    let day = held.date;
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::WEEK, extensions::CALENDAR, extensions::NOTICES],
            notices: &["오늘 공지"],
            ..Start::default()
        },
    )
    .await;
    ready(&harness, cx).await;
    harness
        .until(cx, |window, _| {
            window
                .within("today-agenda")
                .try_find_by_label("할 일 추가")
                .is_some()
        })
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        click_in(window, "today-agenda", "할 일 추가", cx);
        window.input("빨래", cx);
    });
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            window
                .within("today-agenda")
                .try_find_by_label("할 일 빨래")
                .is_some()
        })
        .await;
    harness.read(cx, |window, cx| {
        let input = window.within("today-agenda").find_by_label("할 일 추가");
        assert_eq!(input.value(), Some(""), "the field clears after adding");
        assert!(focused(input), "the field keeps focus for the next todo");
        window.input("설거지", cx);
    });
    harness.until(cx, |window, _| enabled(window, "추가")).await;
    harness.read(cx, |window, cx| {
        click_in(window, "today-agenda", "추가", cx);
    });
    harness
        .until(cx, |window, _| {
            window
                .within("today-agenda")
                .try_find_by_label("할 일 설거지")
                .is_some()
        })
        .await;
    let stored = harness.core(async |app| {
        app.calendar()
            .todos(&day.to_string(), &day.to_string())
            .await
    });
    let titles: Vec<_> = stored.iter().map(|todo| todo.title.as_str()).collect();
    assert_eq!(titles, ["빨래", "설거지"]);
    assert!(stored.iter().all(|todo| todo.time.is_none() && !todo.done));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_failed_overdue_read_never_reads_as_a_free_day_and_retries(cx: &mut TestAppContext) {
    use rhythm_core::app::TestCall;

    let held = hold_today();
    let day = held.date;
    let seed = |store: &Store, _: &str| seed_todo(store, "남은 일", day - 1.days(), false);
    let start = Start {
        extensions: &[extensions::WEEK, extensions::CALENDAR, extensions::NOTICES],
        notices: &["오늘 공지"],
        seed: Some(&seed),
        ..Start::default()
    };
    let (profile, backend, commands) = test_profile(&start, true);
    backend
        .app
        .fail_for_test(TestCall::CalendarOverdueTodos, Some("읽지 못했습니다."));
    let harness = Harness::open_unloaded(cx, Page::Today, profile, backend, commands);
    harness.wait_for_snapshot(cx).await;
    harness.until(cx, |window, _| week_alert(window)).await;
    harness.read(cx, |window, _| {
        assert_eq!(free_days(window), 0, "no day claims to be free");
        assert!(window
            .within("today-agenda")
            .try_find_by_label("어제 남은 일")
            .is_none());
        let retry = window.find_by_label(WEEK_RETRY);
        assert_eq!(retry.role(), Some(Role::Button));
    });
    harness
        .app
        .fail_for_test(TestCall::CalendarOverdueTodos, None);
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| click_in(window, "page", WEEK_RETRY, cx));
    harness
        .until(cx, |window, _| {
            window.try_find("week-error").is_none()
                && window
                    .within("today-agenda")
                    .try_find_by_label("어제 남은 일")
                    .is_some()
        })
        .await;
    harness.finish(cx).await;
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
            written_day(day - 1.days()),
            written_day(day + 1.days())
        );
        dated_notice(
            store,
            board,
            1,
            "장학 설명회",
            day - 2.days(),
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
        assert!(window.try_find(format!("week-day-{day}")).is_none());
        let second = buttons_on(window, day + 1.days());
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].label(), Some(IN_PROGRESS));
        assert!(second[0].description().unwrap().contains("오후 5:00"));
        assert!(buttons_on(window, day + 2.days()).is_empty());
        click_on(window, &second[0], cx);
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
                && buttons_on(window, day + 1.days())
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
            day + 4.days(),
            "본문",
            false,
        )?;
        let older = day - 1.days();
        for (index, name, offset) in [(8, "이번 주 공지", 6), (9, "다음 주 공지", 8)] {
            dated_notice(
                store,
                board,
                index,
                name,
                older,
                &format!("장학금 신청 마감: {}까지", written_day(day + offset.days())),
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
    harness.read(cx, |window, _| {
        let names = day_names(window);
        assert_eq!(names.len(), 7);
        assert!(names.iter().all(|name| !name.contains("오늘")));
        assert!(window.try_find(format!("week-day-{day}")).is_none());
        assert!(!shown(window, "예약 게시 공지"));
        assert!(has_entry(window, day + 6.days(), "마감 이번 주 공지"));
        assert_eq!(
            window.find("week-later-heading").label(),
            Some("이후 공지 날짜")
        );
        let later = window
            .within("week-later-dates")
            .find_all_by_role(Role::Button);
        assert_eq!(later.len(), 1);
        assert!(later[0].label().unwrap().ends_with("마감 다음 주 공지"));
    });
    harness.read(cx, |window, cx| {
        let later = window
            .within("week-later-dates")
            .find_all_by_role(Role::Button);
        let label = later[0].label().unwrap();
        click_in(window, "page", label, cx);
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
    let todo_day = day + 1.days();
    let middle = day + 4.days();
    let seed = |store: &Store, _: &str| {
        seed_todo(store, "장학금 서류", todo_day, false)?;
        seed_todo(store, "끝낸 일", todo_day, true)?;
        seed_todo(store, "다음 주 일", day + 8.days(), false)?;
        academic_event(store, day + 3.days(), day + 5.days())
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
        // No meta instruction: a todo without a reminder or memo has none.
        assert_eq!(todos[0].description(), None);
        assert!(window
            .within(format!("week-day-{todo_day}"))
            .try_find_by_label("장학금 서류 완료 표시")
            .is_some_and(|node| node.role() == Some(Role::CheckBox)));
        for offset in 3..=5 {
            assert!(has_entry(window, day + offset.days(), "학사 중간시험"));
        }
        assert!(!has_entry(window, day + 2.days(), "학사 중간시험"));
        assert!(!has_entry(window, day + 6.days(), "학사 중간시험"));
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
async fn an_empty_today_resumes_setup_at_the_feature_step(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::WEEK, extensions::RECOMMENDATIONS],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| shown(window, "초기 설정 이어서 하기"))
        .await;
    harness.read(cx, |window, _| {
        let heading = window.find("first-run-heading");
        assert_eq!(heading.role(), Some(Role::Heading));
        assert_eq!(heading.label(), Some("아직 받은 공지가 없습니다"));
        // One action, no written steps.
        assert!(window.try_find("first-run-steps").is_none());
    });
    press_button(&harness, cx, "초기 설정 이어서 하기").await;
    harness
        .until(cx, |window, _| {
            window
                .try_find("setup-title")
                .is_some_and(|node| node.label() == Some("사용할 기능 고르기") && focused(node))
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
        assert!(!shown(window, "초기 설정 이어서 하기"));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn today_without_sources_offers_to_turn_them_on(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::RECOMMENDATIONS],
            notices: &["받지 않는 공지"],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            window.find_all_by_role(Role::Label).iter().any(|node| {
                node.value() == Some("공지를 받으려면 서강대학교 공지나 사이버캠퍼스를 켜세요.")
            })
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(!window
            .find_all_by_role(Role::Label)
            .iter()
            .any(|node| node.value() == Some("구독한 게시판이 없습니다.")));
        assert_eq!(
            window
                .within("page")
                .find_by_label("확장 기능 설정 열기")
                .role(),
            Some(Role::Button)
        );
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        click_in(window, "page", "확장 기능 설정 열기", cx)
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
async fn a_today_without_a_page_feature_offers_extension_settings(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            notices: &["저장된 공지"],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            shown(window, "오늘을 채울 확장 기능을 켜 보세요")
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("today-first-run").is_none());
        assert_eq!(
            window
                .within("page")
                .find_by_label("확장 기능 설정 열기")
                .role(),
            Some(Role::Button)
        );
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        click_in(window, "page", "확장 기능 설정 열기", cx)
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

#[cfg(target_os = "macos")]
#[gpui_kit::test]
async fn the_week_rolls_over_at_local_midnight(cx: &mut TestAppContext) {
    let day = jiff::civil::date(2026, 10, 24);
    let local = |day: Date, hour, minute| {
        jiff::tz::TimeZone::system()
            .to_ambiguous_timestamp(day.at(hour, minute, 0, 0))
            .unambiguous()
            .unwrap()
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
        assert!(!shown(window, "어제의 공지"));
        assert!(day_names(window)[0].contains("25일"));
    });
    let tomorrow = day + 1.days();
    clock.set(local(tomorrow, 0, 1));
    cx.executor().advance_clock(Duration::from_secs(2));
    harness
        .until(cx, |window, _| {
            window.try_find("week-loading").is_none()
                && day_names(window)
                    .first()
                    .is_some_and(|name| name.contains("26일"))
        })
        .await;
    harness.read(cx, |window, _| {
        let names = day_names(window);
        assert_eq!(names.len(), 7);
        assert!(names[0].contains("26일"));
        assert!(names[6].contains("1일"));
        assert!(names.iter().all(|name| !name.contains("오늘")));
        assert!(!shown(window, "어제의 공지"));
    });
    harness.finish(cx).await;
}

const WEEK_FAILURE: &str = "일부 일정을 불러오지 못했습니다.";
const WEEK_RETRY: &str = "앞으로 7일 다시 시도";

/// Opens 오늘 with `call` failing from the first read on.
async fn open_failing(
    cx: &mut TestAppContext,
    extensions: &[&str],
    seed: Seed<'_>,
    call: rhythm_core::app::TestCall,
) -> Harness {
    let start = Start {
        extensions,
        seed: Some(seed),
        ..Start::default()
    };
    let (profile, backend, commands) = test_profile(&start, true);
    backend.app.fail_for_test(call, Some("읽지 못했습니다."));
    let harness = Harness::open_unloaded(cx, Page::Today, profile, backend, commands);
    harness.wait_for_snapshot(cx).await;
    harness
}

fn week_alert(window: &mut Window) -> bool {
    window
        .try_find("week-error")
        .is_some_and(|node| node.role() == Some(Role::Alert) && node.label() == Some(WEEK_FAILURE))
}

/// The days that say 일정 없음, as a linked day's status or a plain day's
/// name.
fn free_days(window: &mut Window) -> usize {
    let page = window.within("page");
    page.find_all_by_role(Role::Link)
        .iter()
        .filter(|node| node.label().is_some_and(|name| name.ends_with("일정 없음")))
        .count()
        + page
            .find_all("day-label")
            .iter()
            .filter(|node| node.value().is_some_and(|name| name.ends_with("일정 없음")))
            .count()
}

#[gpui_kit::test]
async fn a_failed_todo_read_never_reads_as_a_free_day_and_retries(cx: &mut TestAppContext) {
    use rhythm_core::app::TestCall;

    let held = hold_today();
    let day = held.date;
    let seed = |store: &Store, _: &str| {
        seed_todo(store, "장학금 서류", day + 1.days(), false)?;
        academic_event(store, day + 3.days(), day + 3.days())
    };
    let harness = open_failing(
        cx,
        &[extensions::WEEK, extensions::CALENDAR],
        &seed,
        TestCall::CalendarTodos,
    )
    .await;
    harness.until(cx, |window, _| week_alert(window)).await;
    harness.read(cx, |window, _| {
        assert_eq!(free_days(window), 0, "no day claims to be free");
        // The layers that loaded stay visible.
        assert!(has_entry(window, day + 3.days(), "학사 중간시험"));
        assert!(!has_entry(window, day + 1.days(), OPEN_TODO));
        let retry = window.find_by_label(WEEK_RETRY);
        assert_eq!(retry.role(), Some(Role::Button));
    });
    harness.app.fail_for_test(TestCall::CalendarTodos, None);
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| click_in(window, "page", WEEK_RETRY, cx));
    harness
        .until(cx, |window, _| {
            window.try_find("week-error").is_none() && has_entry(window, day + 1.days(), OPEN_TODO)
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window
            .within(format!("week-day-{}", day + 2.days()))
            .find_all_by_role(Role::Link)
            .iter()
            .any(|node| node.label().is_some_and(|name| name.ends_with("일정 없음"))));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_failed_date_read_never_reads_as_a_free_day_and_retries(cx: &mut TestAppContext) {
    use rhythm_core::app::TestCall;

    let held = hold_today();
    let day = held.date;
    let seed = |store: &Store, board: &str| {
        dated_notice(
            store,
            board,
            1,
            "장학 신청",
            day - 1.days(),
            &format!("장학금 신청 마감: {}까지", written_day(day + 2.days())),
            true,
        )
        .map(drop)
    };
    let harness = open_failing(
        cx,
        &[extensions::WEEK, extensions::NOTICES],
        &seed,
        TestCall::CalendarNoticeDates,
    )
    .await;
    harness.until(cx, |window, _| week_alert(window)).await;
    harness.read(cx, |window, _| {
        assert_eq!(day_names(window).len(), 7);
        assert_eq!(free_days(window), 0, "no day claims to be free");
        assert!(!has_entry(window, day + 2.days(), "마감 장학 신청"));
    });
    harness
        .app
        .fail_for_test(TestCall::CalendarNoticeDates, None);
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| click_in(window, "page", WEEK_RETRY, cx));
    harness
        .until(cx, |window, _| {
            window.try_find("week-error").is_none()
                && has_entry(window, day + 2.days(), "마감 장학 신청")
        })
        .await;
    harness.read(cx, |window, _| assert!(free_days(window) > 0));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn without_picks_the_week_fills_the_page_at_any_width(cx: &mut TestAppContext) {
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
    cx.simulate_window_resize(
        harness.window,
        gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(800.)),
    );
    ready(&harness, cx).await;
    harness.read(cx, |window, _| {
        // With the picks, the week is its own pane beside the page.
        assert!(window.try_find("week-pane").is_some());
        assert!(window.within("page").try_find("week-heading").is_none());
    });
    harness.core(async |app| {
        app.settings()
            .set_extension(extensions::RECOMMENDATIONS, false)
            .await
    });
    harness.reload(cx);
    harness
        .until(cx, |window, _| window.try_find("picks-heading").is_none())
        .await;
    ready(&harness, cx).await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("week-pane").is_none());
        assert!(window.within("page").try_find("week-heading").is_some());
    });
    harness.finish(cx).await;
}
