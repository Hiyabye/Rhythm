use super::*;
use rhythm_core::{app::TestCall, archive::model::SourceStatus};

const UPCOMING: &str = "남은 과제";
const HISTORY: &str = "지난 과제";
/// The lists' element IDs, kept from before the #742 renames.
const UPCOMING_ID: &str = "해야 할 일";
const HISTORY_ID: &str = "제출했거나 마감이 지난 항목";

#[gpui_kit::test]
async fn tasks_show_soonest_first_and_keep_history_collapsed(cx: &mut TestAppContext) {
    let held = hold_today();
    let day = held.date + 2.days();
    let seed = |store: &Store, _: &str| {
        seed_tasks(
            store,
            &[
                task("1", "나중 과제", format!("{}T23:59", day + 2.days())),
                task("2", "먼저 할 과제", format!("{day}T23:59")),
                TaskInput {
                    pending: false,
                    status: Some("정상제출".into()),
                    submitted_at: Some(format!("{}T15:30", day - 7.days())),
                    ..task("3", "끝낸 과제", format!("{}T23:59", day - 5.days()))
                },
                // Never submitted and past its deadline: folded, not dropped.
                // (eClass's `pending` flag would keep it open, by design.)
                TaskInput {
                    pending: false,
                    ..task("4", "놓친 과제", format!("{}T23:59", day - 4.days()))
                },
            ],
        )
    };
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
    let disclosure = format!("{HISTORY} 2개");
    // The page and the sidebar count load independently. The open entry
    // always says 현재 페이지, so wait for the count itself.
    harness
        .until(cx, |window, _| {
            shown(window, UPCOMING)
                && shown(window, &disclosure)
                && entry(window, "과제·마감").description() == Some("현재 페이지, 남은 과제 2개")
        })
        .await;
    harness.read(cx, |window, _| {
        let rows = window.within(UPCOMING_ID).find_all_by_role(Role::ListItem);
        assert_eq!(rows.len(), 2);
        assert!(rows[0].label().unwrap().starts_with("과제 먼저 할 과제"));
        assert!(rows[1].label().unwrap().starts_with("과제 나중 과제"));
        assert!(rows[1].description().unwrap().contains("9주차"));
        assert!(!shown(window, HISTORY));
        assert!(!shown(window, "먼저 할 과제 할 일로 추가"));
    });
    press_button(&harness, cx, &disclosure).await;
    harness.until(cx, |window, _| shown(window, HISTORY)).await;
    harness.read(cx, |window, _| {
        let rows = window.within(HISTORY_ID).find_all_by_role(Role::ListItem);
        assert_eq!(rows.len(), 2);
        assert!(rows[0].label().unwrap().starts_with("과제 놓친 과제"));
        assert!(rows[1].label().unwrap().starts_with("과제 끝낸 과제"));
        assert!(rows[1].description().unwrap().contains("정상제출"));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn eclass_deadlines_leave_the_grid_when_cybercampus_is_disabled(cx: &mut TestAppContext) {
    let now = today();
    let day = now + 3.days();
    let seed =
        |store: &Store, _: &str| seed_tasks(store, &[task("1", TASK, format!("{day}T23:59"))]);
    let harness = calendar(
        cx,
        &[extensions::CALENDAR, extensions::CYBERCAMPUS],
        Some(&seed),
    )
    .await;
    if day.month() != now.month() {
        press_button(&harness, cx, "다음 달").await;
    }
    harness
        .until(cx, |window, _| cell_mentions(window, day, "마감 1개"))
        .await;
    set_cell(&harness, cx, day);
    assert!(harness.read(cx, |window, _| shown(window, "마감 오후 11:59 실습 과제 2")));
    harness.core(async |app| {
        app.settings()
            .set_extension(extensions::CYBERCAMPUS, false)
            .await
    });
    harness.reload(cx);
    harness
        .until(cx, |window, _| {
            !shown(window, "마감 오후 11:59 실습 과제 2")
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(day_selected(window, day));
        assert!(!cell_mentions(window, day, "마감"));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn an_eclass_deadline_prefills_an_unlinked_todo_with_time_and_course(
    cx: &mut TestAppContext,
) {
    let held = hold_today();
    let day = held.date + 3.days();
    let seed =
        |store: &Store, _: &str| seed_tasks(store, &[task("1", TASK, format!("{day}T23:59"))]);
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Tasks,
            extensions: &[extensions::CYBERCAMPUS, extensions::CALENDAR],
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    press_button(&harness, cx, "실습 과제 2 할 일로 추가").await;
    harness
        .until(cx, |window, _| {
            day_selected(window, day) && shown(window, "제목")
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(title(window).as_deref(), Some("캘린더"));
        assert_eq!(window.find_by_label("제목").value(), Some(TASK));
        assert_eq!(window.find_by_label("메모 (선택)").value(), Some(COURSE));
        assert_eq!(window.find_by_label("시").value(), Some("오후 11시"));
        // 59 is between the five-minute steps and is kept.
        assert_eq!(window.find_by_label("분").value(), Some("59분"));
        assert!(value_containing(
            window,
            "사이버캠퍼스 마감이 바뀌어도 이 할 일은 바뀌지 않습니다."
        ));
    });
    // The form grows in before its buttons take clicks.
    harness.settle_motion(cx);
    press_button(&harness, cx, "추가").await;
    // The form was opened from 과제·마감: adding returns there, with the
    // confirmation and the row focused again.
    harness
        .until(cx, |window, _| {
            shown(window, "실습 과제 2 할 일로 추가")
                && window.try_find("save-notice").is_some_and(|node| {
                    node.role() == Some(Role::Status)
                        && node.label() == Some("할 일을 추가했습니다.")
                })
                && shown(window, "캘린더에서 보기")
                && window.try_find("제목").is_none()
        })
        .await;
    // The row that asked is focused again, like any revealed task row.
    harness.settle_motion(cx);
    for _ in 0..3 {
        harness.read(cx, |window, cx| window.simulate_next_frame(cx));
    }
    harness.read(cx, |window, _| {
        assert!(focused(window.find("A1-report-1")));
    });
    let todos = harness.core(async |app| {
        app.calendar()
            .todos(&day.to_string(), &day.to_string())
            .await
    });
    assert_eq!(todos.len(), 1);
    assert_eq!(todos[0].time.as_deref(), Some("23:59"));
    assert_eq!(todos[0].memo, COURSE);
    assert_eq!(todos[0].document_id, None);
    press_button(&harness, cx, "실습 과제 2 할 일로 추가").await;
    harness.until(cx, |window, _| shown(window, "제목")).await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label("제목").value(), Some(TASK))
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn an_eclass_deadline_opens_its_tasks_row_with_focus(cx: &mut TestAppContext) {
    let held = hold_today();
    let day = held.date + 3.days();
    let seed = |store: &Store, _: &str| {
        seed_tasks(
            store,
            &[
                task("1", TASK, format!("{day}T23:59")),
                task("2", "다른 과제", format!("{day}T22:00")),
            ],
        )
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
    harness
        .until(cx, |window, _| cell_mentions(window, day, "마감 2개"))
        .await;
    set_cell(&harness, cx, day);
    let entry = "마감 오후 11:59 실습 과제 2";
    harness.until(cx, |window, _| enabled(window, entry)).await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        let button = window.within("page").find_by_label(entry);
        assert_eq!(button.role(), Some(Role::Button));
        // The same meta as on 오늘, not an instruction.
        assert_eq!(button.description(), Some(COURSE));
        click_on(window, &button, cx);
    });
    harness
        .until(cx, |window, _| {
            title(window).as_deref() == Some("과제·마감")
        })
        .await;
    harness
        .until(cx, |window, cx| {
            window.simulate_next_frame(cx);
            window.try_find("A1-report-1").is_some()
        })
        .await;
    harness.settle_motion(cx);
    // The headless platform leaves frame callbacks to the test.
    for _ in 0..3 {
        harness.read(cx, |window, cx| window.simulate_next_frame(cx));
    }
    harness.read(cx, |window, _| {
        let row = window.find("A1-report-1");
        assert_eq!(row.role(), Some(Role::ListItem));
        assert!(row.label().unwrap().contains(TASK));
        assert!(focused(row), "the deadline's row has focus");
        assert!(!focused(window.find("A1-report-2")));
    });
    harness.finish(cx).await;
}

/// The calendar's today, its 오늘 button and its deadlines read the app
/// clock, which the screenshots hold at a fixed instant.
#[cfg(target_os = "macos")]
#[gpui_kit::test]
async fn the_calendar_reads_the_app_clock_and_marks_a_late_window(cx: &mut TestAppContext) {
    let clock = TestTime;
    // 2030-03-15 12:00 KST.
    clock.set("2030-03-15T03:00:00Z".parse().unwrap());
    let day: Date = "2030-03-15".parse().unwrap();
    let seed = |store: &Store, _: &str| {
        let mut late = task("1", TASK, "2030-03-15T09:00".into());
        late.late_due_at = Some("2030-03-16T23:59".into());
        seed_tasks(
            store,
            &[late, task("2", "보고서", "2030-03-15T18:00".into())],
        )
    };
    let harness = calendar(
        cx,
        &[extensions::CALENDAR, extensions::CYBERCAMPUS],
        Some(&seed),
    )
    .await;
    harness
        .until(cx, |window, _| cell_mentions(window, day, "오늘, 마감 2개"))
        .await;
    harness.read(cx, |window, _| assert!(day_selected(window, day)));
    let late = "마감 오전 9:00 실습 과제 2";
    harness.until(cx, |window, _| enabled(window, late)).await;
    harness.read(cx, |window, _| {
        let page = window.within("page");
        assert_eq!(
            page.find_by_label(late).description(),
            Some("자료구조실습 · 지각 제출 가능")
        );
        assert_eq!(
            page.find_by_label("마감 오후 6:00 보고서").description(),
            Some(COURSE)
        );
    });
    press_button(&harness, cx, "다음 달").await;
    harness
        .until(cx, |window, _| window.try_find(day.to_string()).is_none())
        .await;
    press_button(&harness, cx, "오늘로 이동").await;
    harness
        .until(cx, |window, _| day_selected(window, day))
        .await;
    harness.finish(cx).await;
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
async fn task_countdowns_roll_over_at_korean_midnight_without_reload(cx: &mut TestAppContext) {
    let clock = TestTime;
    clock.set("2026-10-24T14:59:00Z".parse().unwrap());
    let seed = |store: &Store, _: &str| {
        seed_tasks(
            store,
            &[
                task("1", "보고서", "2026-10-26T23:59".into()),
                task("2", "시험", "2026-10-27T23:59".into()),
            ],
        )
    };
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
    let countdowns = |window: &mut Window, first: &str, second: &str| {
        if !shown(window, UPCOMING) {
            return false;
        }
        let rows = window.within(UPCOMING_ID).find_all_by_role(Role::ListItem);
        rows.len() == 2
            && rows[0].label().unwrap().ends_with(first)
            && rows[1].label().unwrap().ends_with(second)
    };
    harness
        .until(cx, |window, _| countdowns(window, "D-2", "D-3"))
        .await;
    // A task stored after the page read its list: a refetch would show it.
    harness.core(async |app| {
        with_store(app.store_for_test(), |store| {
            seed_tasks(
                store,
                &[
                    task("1", "보고서", "2026-10-26T23:59".into()),
                    task("2", "시험", "2026-10-27T23:59".into()),
                    task("3", "새 과제", "2026-10-28T23:59".into()),
                ],
            )
        })
    });
    clock.set("2026-10-24T15:01:00Z".parse().unwrap());
    cx.executor().advance_clock(Duration::from_secs(60));
    harness
        .until(cx, |window, _| countdowns(window, "D-1", "D-2"))
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn tasks_reload_when_a_sync_finishes(cx: &mut TestAppContext) {
    use crate::window::TestArchiveContextRead;
    use rhythm_core::archive::model::SyncMode;

    let held = hold_today();
    let due = format!("{}T23:59", held.date + 2.days());
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Tasks,
            extensions: &[extensions::CYBERCAMPUS],
            seed: Some(&|store, _| seed_tasks(store, &[])),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            window.try_find("tasks-empty-title").is_some()
        })
        .await;
    // The sync stores a task while the page stays open.
    harness.core(async |app| {
        with_store(app.store_for_test(), |store| {
            seed_tasks(store, &[task("1", "새 과제", due.clone())])
        })
    });
    let mut running = harness.core(async |app| app.archive().status().await);
    running.running = true;
    running.mode = Some(SyncMode::Refresh);
    let (release, held_read) = tokio::sync::oneshot::channel();
    cx.update(|cx| {
        cx.set_global(TestArchiveContextRead {
            running,
            release: held_read,
        });
        harness.view.upgrade().unwrap().update(cx, |view, cx| {
            view.refresh_after_reader_write(cx);
        });
    });
    release.send(()).unwrap();
    harness
        .until(cx, |window, _| {
            window.try_find(UPCOMING_ID).is_some() && window.try_find("tasks-empty-title").is_none()
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_failed_task_read_is_not_an_empty_list(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::CYBERCAMPUS],
            seed: Some(&|store, _| seed_tasks(store, &[])),
            ..Start::default()
        },
    )
    .await;
    let maintenance = harness.core(async |app| app.exclusive_maintenance().await);
    harness.read(cx, |window, cx| open_page(window, "과제·마감", cx));
    harness
        .until(cx, |window, _| window.try_find("tasks-error").is_some())
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("tasks-empty-title").is_none());
    });
    drop(maintenance);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_fetched_empty_tasks_page_names_its_last_check_and_drops_the_connect_action(
    cx: &mut TestAppContext,
) {
    let seed = |store: &Store, _: &str| {
        seed_tasks(store, &[])?;
        store.source_progress(
            rhythm_core::archive::catalog::CYBERCAMPUS_SOURCE_ID,
            SourceStatus::Completed,
            1,
            true,
            0,
            0,
            0,
            None,
            true,
        )
    };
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
    harness
        .until(cx, |window, _| {
            window.try_find("tasks-empty-title").is_some()
                && window
                    .try_find("tasks-fetched")
                    .and_then(|node| node.value().map(str::to_owned))
                    .is_some_and(|line| line.starts_with("마지막 확인 "))
        })
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        assert_eq!(
            window.find("tasks-empty-title").label(),
            Some("이번 학기 과제가 없습니다")
        );
        assert!(window.try_find("tasks-settings").is_none());
        assert_eq!(window.find("tasks-refresh").label(), Some("지금 받기"));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn tasks_refresh_starts_the_cybercampus_job_and_shows_its_refusal_without_a_login(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Tasks,
            extensions: &[extensions::CYBERCAMPUS],
            seed: Some(&|store, _| store.subscribe("cybercampus", true)),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            window.try_find("tasks-empty-title").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            window.find("tasks-empty-title").label(),
            Some("사이버캠퍼스에 연결하세요")
        );
        assert_eq!(window.find("tasks-fetched").value(), Some("아직 받지 않음"));
        // Only the click may start a job.
        assert_eq!(harness.app.calls_for_test(TestCall::ArchiveStart), 0);
    });
    harness.read(cx, |window, cx| click_in(window, "page", "지금 받기", cx));
    // No login is saved, so the job fails before any network request.
    harness
        .until(cx, |window, _| {
            window.try_find("tasks-sync-error").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(harness.app.calls_for_test(TestCall::ArchiveStart), 1);
        let alert = window.find("tasks-sync-error");
        assert_eq!(alert.role(), Some(Role::Alert));
        assert_eq!(
            alert.label(),
            Some("설정 → 사이버캠퍼스에서 로그인 정보를 먼저 저장해 주세요.")
        );
        let button = window.find("tasks-refresh");
        assert_eq!(button.label(), Some("지금 받기"));
        assert_ne!(button.disabled(), Some(true));
    });
    harness.finish(cx).await;
}
