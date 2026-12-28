use super::{
    click, click_in, focused, open_core, open_page, prepare, settle, shown, test_profile,
    test_runtime, title, with_store, App, Backend, Harness, Page, Profile, Role, Start, Store,
    TestAppContext, Window, WAIT,
};
use gpui_kit::test::TestWindowExt as _;
use rhythm_core::{extensions, storage::intelligence::AiModel};
use std::{path::PathBuf, process::Command, sync::Arc};

const MAINTENANCE_RETRY: &str = "백업·복원 또는 업데이트가 끝나면 다시 시도합니다.";
const MAINTENANCE_WAIT: &str = "백업·복원 또는 업데이트가 끝나면 다시 시도해 주세요.";
const RESTORED: &str = "백업 복원을 마쳤습니다";
const SUMMARY_FAILURE: &str = "공지 개수를 확인하지 못했습니다.";
const STATUS_FAILURE: &str = "공지 동기화 상태를 확인하지 못했습니다.";
const RESTORE_PROFILE: &str = "RHYTHM_VIEW_TEST_RESTORE_PROFILE";
const RESTORE_EXTENSIONS: &str = "RHYTHM_VIEW_TEST_RESTORE_EXTENSIONS";
const RESTORE_POPULATED: &str = "RHYTHM_VIEW_TEST_RESTORE_POPULATED";
const RESTORE_ONBOARDED: &str = "RHYTHM_VIEW_TEST_RESTORE_ONBOARDED";
const SIMPLE_RESTORE: &str = concat!(
    "공지 1개를 복원했습니다.",
    " 이전 데이터는 복구용으로 데이터 폴더에 남아 있습니다.",
);

fn restored_parts(window: &mut Window, detail: &str) {
    let node = window.try_find("restore-banner");
    assert_eq!(
        node.as_ref().and_then(|node| node.role()),
        Some(Role::Status),
        "a finalized restore exposes a window status"
    );
    assert_eq!(
        node.as_ref().and_then(|node| node.label()),
        Some(format!("{RESTORED}. {detail}").as_str())
    );
    assert!(shown(window, RESTORED));
}

fn seed_restore(store: &Store, board: &str, root: &std::path::Path) -> Result<(), String> {
    for index in 1..1_000 {
        store.upsert_article(board, &super::notice(index, "복원할 공지"), false)?;
    }
    let id = store
        .document_id(board, "ui-test-0")?
        .expect("the first notice");
    let revision = store.document(id, None)?.revision_id;
    let downloaded = store.add_resource_for_test(
        id,
        revision,
        "https://www.sogang.ac.kr/ready.pdf",
        "ready.pdf",
        "attachment",
    )?;
    store.add_resource_for_test(
        id,
        revision,
        "https://www.sogang.ac.kr/pending.pdf",
        "pending.pdf",
        "attachment",
    )?;
    let path = "resources/aa/ready.pdf";
    std::fs::create_dir_all(root.join("resources/aa")).expect("the resource directory");
    std::fs::write(root.join(path), b"abc").expect("the verified resource fixture");
    store.resource_result(
        downloaded,
        "downloaded",
        Some("application/pdf"),
        Some(3),
        Some(path),
        Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
        None,
    )?;
    store.ai_upsert_model(&AiModel {
        id: "fixture".into(),
        catalog_id: None,
        name: "fixture".into(),
        ownership: "managed".into(),
        kind: "embedding".into(),
        path: "models/fixture.gguf".into(),
        storage_directory: None,
        sha256: None,
        expected_sha256: None,
        expected_bytes: None,
        bytes: 0,
        source_revision: None,
        source_filename: None,
        status: "missing".into(),
        downloaded_bytes: 0,
        resume_etag: None,
        error: None,
        created_at: String::new(),
        updated_at: String::new(),
    })
}

pub(super) fn restored_profile(
    populated: bool,
    onboarded: bool,
    extensions: &[&str],
) -> (Profile, Backend, crate::shell::Commands) {
    let profile = Profile::new();
    // The staged restore deliberately retains maintenance, including its
    // store handles, until process exit. Wait for that exit before reopening.
    let child = Command::new(std::env::current_exe().expect("the desktop test executable"))
        .args([
            "--ignored",
            "--exact",
            "ui_test::banners::stage_view_test_restore",
        ])
        .env(RESTORE_PROFILE, &profile.0)
        .env(RESTORE_EXTENSIONS, extensions.join(","))
        .env(RESTORE_POPULATED, if populated { "1" } else { "0" })
        .env(RESTORE_ONBOARDED, if onboarded { "1" } else { "0" })
        .output()
        .expect("run and wait for the restore staging process");
    assert!(
        child.status.success(),
        "restore staging process exited with {}\n{}\n{}",
        child.status,
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr),
    );

    let data = profile.0.join("data");
    assert!(
        data.join(".rhythm-restore-journal.json").is_file(),
        "the staging process wrote the restore journal"
    );
    // Process exit releases the handles even when SQLite did not run its
    // last-close cleanup. On Windows, a surviving sidecar must open with
    // sharing denied before recovery can move it.
    #[cfg(windows)]
    for filename in ["rhythm.sqlite3-wal", "rhythm.sqlite3-shm"] {
        use std::os::windows::fs::OpenOptionsExt as _;
        let path = data.join(filename);
        if path.try_exists().expect("check the SQLite sidecar") {
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(0)
                .open(&path)
                .unwrap_or_else(|error| panic!("{filename} is still open: {error}"));
        }
    }

    let runtime = Arc::new(test_runtime());
    let (app, commands) = open_core(&profile.0, &runtime, &Start::default());
    assert!(
        app.backup().restore_outcome().is_some(),
        "core finalized the staged restore"
    );
    (profile, Backend { app, runtime }, commands)
}

#[test]
#[ignore = "stages a restore in a separate process for the banner view tests"]
fn stage_view_test_restore() {
    let profile =
        PathBuf::from(std::env::var_os(RESTORE_PROFILE).expect("the restore test profile"));
    let extensions = std::env::var(RESTORE_EXTENSIONS).expect("the restore test extensions");
    let extensions: Vec<_> = extensions.split(',').collect();
    let populated = std::env::var(RESTORE_POPULATED).as_deref() == Ok("1");
    let onboarded = std::env::var(RESTORE_ONBOARDED).as_deref() == Ok("1");
    let start = Start {
        extensions: &extensions,
        notices: &["복원할 공지"],
        ..Start::default()
    };
    let runtime = test_runtime();
    let (app, commands) = open_core(&profile, &runtime, &start);
    drop(commands);
    let data = profile.join("data");
    runtime.block_on(async {
        prepare(&app, &start, onboarded)
            .await
            .expect("the profile is prepared");
        if populated {
            let board = app
                .archive()
                .sources()
                .await
                .unwrap()
                .into_iter()
                .find(|source| source.subscribed)
                .expect("a subscribed board");
            with_store(app.store_for_test(), |store| {
                seed_restore(store, &board.definition.id, &data)
            })
            .expect("the populated restore fixture");
        }
        let archive = profile.join("fixture.rhythm-backup");
        app.backup()
            .create(archive.clone(), "view-restore-create".into())
            .await
            .expect("create the backup");
        app.backup()
            .restore(archive, true, "view-restore-stage".into(), || {})
            .await
            .expect("stage the restore");
        tokio::time::timeout(WAIT, app.shutdown())
            .await
            .expect("core shuts down after staging");
    });
    drop(app);
    runtime.shutdown_timeout(WAIT);
}

async fn restored_harness(cx: &mut TestAppContext, populated: bool) -> Harness {
    let (profile, backend, commands) = restored_profile(populated, true, &[extensions::NOTICES]);
    let harness = Harness::open_unloaded(cx, Page::Today, profile, backend, commands);
    harness.wait_for_snapshot(cx).await;
    harness
}

#[gpui_kit::test]
async fn restore_report_shows_on_today_and_settings_until_dismissed(cx: &mut TestAppContext) {
    let mut harness = restored_harness(cx, true).await;
    let detail = concat!(
        "공지 1,000개와 첨부 자료 1개를 복원했습니다.",
        " 백업 당시 내려받지 못한 첨부 자료 1개는 포함되지 않았습니다.",
        " 사용할 수 없는 AI 모델 1개는 다시 설치해 주세요.",
        " 이전 데이터는 복구용으로 데이터 폴더에 남아 있습니다.",
    );
    harness.read(cx, |window, _| {
        assert_eq!(title(window).as_deref(), Some("오늘"));
        restored_parts(window, detail);
    });
    harness.reopen(cx).await;
    harness.wait_for_snapshot(cx).await;
    harness.read(cx, |window, cx| {
        restored_parts(window, detail);
        open_page(window, "설정", cx);
    });
    harness.read(cx, |window, cx| click(window, "데이터 및 정보", cx));
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        assert_eq!(
            window.find("settings-pane-title").label(),
            Some("데이터 및 정보")
        );
        restored_parts(window, detail);
        assert!(window
            .try_find("지난번에 준비한 복원을 마쳤습니다.")
            .is_none());
        click(window, "닫기", cx);
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        assert!(window.try_find("restore-banner").is_none())
    });
    harness.reopen(cx).await;
    harness.wait_for_snapshot(cx).await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("restore-banner").is_none())
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn restore_report_omits_optional_counts_when_zero(cx: &mut TestAppContext) {
    let harness = restored_harness(cx, false).await;
    harness.read(cx, |window, _| restored_parts(window, SIMPLE_RESTORE));
    harness.finish(cx).await;
}

fn context_alert(window: &mut Window, message: &str) -> bool {
    window
        .try_find("today-context-error")
        .is_some_and(|node| node.role() == Some(Role::Alert) && node.label() == Some(message))
}

#[gpui_kit::test]
async fn review_summary_failure_keeps_snapshot_setup_and_restore_report(cx: &mut TestAppContext) {
    let (profile, backend, commands) =
        restored_profile(false, false, &[extensions::NOTICES, extensions::WEEK]);
    backend.app.archive().fail_reads_for_test(true, false);
    let harness = Harness::open_unloaded(cx, Page::Today, profile, backend, commands);
    harness
        .until(cx, |window, _| {
            window.try_find("setup-title").is_some() || window.try_find("shell-error").is_some()
        })
        .await;
    harness.read(cx, |window, cx| {
        assert!(
            harness.view.upgrade().unwrap().read(cx).snapshot.is_some(),
            "a successful settings snapshot survives the archive summary failure"
        );
        assert!(shown(window, "Rhythm에 오신 것을 환영합니다"));
        click_in(window, "setup-flow", "나중에 설정하기", cx);
    });
    harness
        .until(cx, |window, _| context_alert(window, SUMMARY_FAILURE))
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("shell-error").is_none());
        restored_parts(window, SIMPLE_RESTORE);
    });
    harness.app.archive().fail_reads_for_test(false, false);
    harness.read(cx, |window, cx| click_in(window, "page", "다시 시도", cx));
    harness
        .until(cx, |window, _| {
            window.try_find("today-context-error").is_none()
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn review_context_sync_completion_reloads_today_picks(cx: &mut TestAppContext) {
    use crate::window::TestArchiveContextRead;
    use rhythm_core::archive::model::SyncMode;

    let seed = |store: &Store, board: &str| {
        for index in 0..6 {
            let mut item = super::notice(index, &format!("동기화 전 공지 {index}"));
            item.published_at = crate::clock::local_now().date().to_string();
            store.upsert_article(board, &item, false)?;
        }
        Ok(())
    };
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[
                extensions::NOTICES,
                extensions::RECOMMENDATIONS,
                extensions::WEEK,
            ],
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            shown(window, "동기화 전 공지 5 관심 없어요")
        })
        .await;
    let board = harness
        .core(async |app| app.archive().sources().await)
        .into_iter()
        .find(|source| source.subscribed)
        .expect("a subscribed board")
        .definition
        .id;
    let insert = |index, title: &str| {
        let mut item = super::notice(index, title);
        item.published_at = crate::clock::local_now().date().to_string();
        with_store(harness.app.store_for_test(), |store| {
            store.upsert_article(&board, &item, false)
        })
        .unwrap();
    };
    let mut running = harness.core(async |app| app.archive().status().await);
    assert!(!running.running);
    running.running = true;
    running.mode = Some(SyncMode::Incremental);
    let (release, held) = tokio::sync::oneshot::channel();
    cx.update(|cx| {
        cx.set_global(TestArchiveContextRead {
            running,
            release: held,
        });
        harness.view.upgrade().unwrap().update(cx, |view, cx| {
            view.refresh_after_reader_write(cx);
        });
    });
    // Wait for the refresh's initial Today reads while its status read is
    // held. Then commit a notice before the status read returns idle.
    harness
        .until(cx, |window, _| {
            shown(window, "동기화 전 공지 5 관심 없어요")
                && window.try_find("week-heading").is_some()
        })
        .await;
    insert(6, "동기화로 받은 공지");
    release.send(()).unwrap();
    settle(
        cx,
        "context sync completion reloads Today's picks with the committed notice",
        |cx| {
            harness.read(cx, |window, _| {
                shown(window, "동기화로 받은 공지 관심 없어요")
                    && window.try_find("week-heading").is_some()
            })
        },
    )
    .await;
    harness.finish(cx).await;
}

/// 오늘's one maintenance status, in place of every failure alert.
fn maintenance_status(window: &mut Window) -> bool {
    window.try_find("today-maintenance").is_some_and(|node| {
        node.role() == Some(Role::Status) && node.label() == Some(MAINTENANCE_RETRY)
    }) && ["today-context-error", "today-error", "week-error"]
        .into_iter()
        .all(|id| window.try_find(id).is_none())
}

#[gpui_kit::test]
async fn review_status_poll_shows_maintenance_as_a_status_until_it_ends(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::RECOMMENDATIONS],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| shown(window, "아직 받은 공지가 없습니다"))
        .await;
    let maintenance = harness.core(async |app| app.exclusive_maintenance().await);
    settle(
        cx,
        "a status poll refused by maintenance shows the maintenance status",
        |cx| harness.read(cx, |window, _| maintenance_status(window)),
    )
    .await;
    drop(maintenance);
    harness
        .until(cx, |window, _| {
            window.try_find("today-maintenance").is_none()
                && window.try_find("today-context-error").is_none()
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_sidebar_shows_maintenance_as_a_wait_on_any_page(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Calendar,
            extensions: &[extensions::CALENDAR],
            ..Start::default()
        },
    )
    .await;
    let maintenance = harness.core(async |app| app.exclusive_maintenance().await);
    // The status poll is refused: the sidebar's slot says the wait, as a
    // status that offers no retry and takes no focus.
    settle(cx, "the sidebar shows the maintenance wait", |cx| {
        harness.read(cx, |window, _| {
            window
                .try_find("sync-line")
                .is_some_and(|line| line.label() == Some("백업·복원 또는 업데이트 중"))
        })
    })
    .await;
    harness.read(cx, |window, _| {
        let line = window.find("sync-line");
        assert_eq!(line.description(), Some(MAINTENANCE_RETRY));
        assert_eq!(line.role(), Some(Role::Status));
        assert_eq!(line.focused(), None);
        assert!(!window
            .within("sidebar")
            .find_all_by_role(Role::Button)
            .iter()
            .any(|button| button
                .label()
                .is_some_and(|label| label.contains("다시 시도"))));
    });
    drop(maintenance);
    harness
        .until(cx, |window, _| window.try_find("sync-line").is_none())
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn review_week_only_retry_reads_status_and_shows_only_the_context_alert(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::WEEK],
            ..Start::default()
        },
    )
    .await;
    harness.app.archive().fail_reads_for_test(false, true);
    cx.update(|cx| {
        harness
            .view
            .upgrade()
            .unwrap()
            .update(cx, |view, cx| view.refresh_after_reader_write(cx))
    });
    settle(
        cx,
        "the week-only context refresh reports an isolated status error",
        |cx| harness.read(cx, |window, _| context_alert(window, STATUS_FAILURE)),
    )
    .await;
    harness.read(cx, |window, cx| {
        assert!(shown(window, "앞으로 7일"));
        assert!(window.try_find("today-error").is_none());
        // A status poll can clear the old alert. The retry also reads the
        // summary and exposes this new failure.
        harness.app.archive().fail_reads_for_test(true, false);
        click_in(window, "page", "다시 시도", cx);
    });
    harness
        .until(cx, |window, _| context_alert(window, SUMMARY_FAILURE))
        .await;
    harness.app.archive().fail_reads_for_test(false, false);
    harness.read(cx, |window, cx| click_in(window, "page", "다시 시도", cx));
    harness
        .until(cx, |window, _| {
            window.try_find("today-context-error").is_none()
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn shell_error_reads_again_by_itself_once_maintenance_ends(cx: &mut TestAppContext) {
    use rhythm_core::app::TestCall;

    const REFUSED: &str = "설정을 읽지 못했습니다.";
    const TITLE: &str = "설정을 불러오지 못했습니다";
    let (profile, backend, commands) = test_profile(&Start::default(), true);
    let maintenance = backend
        .runtime
        .block_on(backend.app.exclusive_maintenance())
        .unwrap();
    let harness = Harness::open_unloaded(cx, Page::Today, profile, backend, commands);
    harness
        .until(cx, |window, _| window.try_find("shell-error").is_some())
        .await;
    harness.read(cx, |window, cx: &mut App| {
        // Maintenance is a wait the person started: a status, not an alert.
        let banner = window.find("shell-error");
        assert_eq!(banner.role(), Some(Role::Status));
        assert_eq!(
            banner.label(),
            Some(format!("{TITLE}. {MAINTENANCE_RETRY}").as_str())
        );
        assert!(harness.view.upgrade().unwrap().read(cx).snapshot.is_none());
        assert_eq!(
            window.find("shell-error-title").label(),
            Some(TITLE),
            "the wait still says what runs again"
        );
        assert_eq!(
            window.find("shell-error-detail").value(),
            Some(MAINTENANCE_RETRY)
        );
        // The read runs again by itself once maintenance ends, so the
        // banner offers neither 다시 시도 nor 닫기 (#779).
        assert!(window.try_find("shell-error-retry").is_none());
        assert!(window.try_find("shell-error-dismiss").is_none());
    });
    let reads = harness.app.calls_for_test(TestCall::SettingsSnapshot);
    drop(maintenance);
    // No click: the end of maintenance reads the settings again.
    harness.wait_for_snapshot(cx).await;
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        assert!(window.try_find("shell-error").is_none())
    });
    assert_eq!(
        harness.app.calls_for_test(TestCall::SettingsSnapshot),
        reads + 1,
        "the refused read runs again once"
    );

    // Once something has loaded, a refused reread waits with 닫기, and a
    // retry that fails for another reason shows that failure.
    let maintenance = harness.core(async |app| app.exclusive_maintenance().await);
    harness.reload(cx);
    harness
        .until(cx, |window, _| window.try_find("shell-error").is_some())
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find("shell-error").role(), Some(Role::Status));
        assert_eq!(
            window.find("shell-error-detail").value(),
            Some(MAINTENANCE_RETRY)
        );
        assert!(window.try_find("shell-error-retry").is_none());
        assert_eq!(window.find("shell-error-dismiss").label(), Some("닫기"));
    });
    harness
        .app
        .fail_for_test(TestCall::SettingsSnapshot, Some(REFUSED));
    let reads = harness.app.calls_for_test(TestCall::SettingsSnapshot);
    drop(maintenance);
    harness
        .until(cx, |window, _| {
            window.try_find("shell-error").is_some_and(|banner| {
                banner.role() == Some(Role::Alert)
                    && banner.label() == Some(format!("{TITLE}. {REFUSED}").as_str())
            })
        })
        .await;
    // Let any further retry land: there is none.
    std::thread::sleep(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(
        harness.app.calls_for_test(TestCall::SettingsSnapshot),
        reads + 1
    );
    harness.app.fail_for_test(TestCall::SettingsSnapshot, None);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn shell_error_leaves_a_refused_change_to_the_person(cx: &mut TestAppContext) {
    use crate::window::Change;

    let harness = Harness::open(cx, Start::default()).await;
    let maintenance = harness.core(async |app| app.exclusive_maintenance().await);
    cx.update(|cx| {
        harness.view.upgrade().unwrap().update(cx, |view, cx| {
            view.load(Some(Change::Extension(extensions::WEEK, true)), cx)
        })
    });
    harness
        .until(cx, |window, _| window.try_find("shell-error").is_some())
        .await;
    let check = |cx: &mut TestAppContext| {
        harness.read(cx, |window, cx: &mut App| {
            let banner = window.find("shell-error");
            assert_eq!(banner.role(), Some(Role::Status));
            assert_eq!(
                window.find("shell-error-title").label(),
                Some("확장 기능을 바꾸지 못했습니다")
            );
            // A change the person made runs again only when they redo it.
            assert_eq!(
                window.find("shell-error-detail").value(),
                Some(MAINTENANCE_WAIT)
            );
            assert_eq!(window.find("shell-error-dismiss").label(), Some("닫기"));
            let enabled = harness.view.upgrade().unwrap().read(cx).enabled();
            assert!(!enabled.contains(&extensions::WEEK));
        })
    };
    check(cx);
    drop(maintenance);
    // Let a retry land, if one were made.
    std::thread::sleep(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    harness.settle_motion(cx);
    check(cx);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn shell_error_names_the_failed_read_and_closes_or_stays_on_its_page(
    cx: &mut TestAppContext,
) {
    use rhythm_core::app::TestCall;

    const REFUSED: &str = "설정을 읽지 못했습니다.";
    const TITLE: &str = "설정을 불러오지 못했습니다";
    let harness = Harness::open(cx, Start::default()).await;
    let fail = |cx: &mut TestAppContext| {
        harness
            .app
            .fail_for_test(TestCall::SettingsSnapshot, Some(REFUSED));
        harness.reload(cx);
    };
    fail(cx);
    harness
        .until(cx, |window, _| window.try_find("shell-error").is_some())
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        let banner = window.find("shell-error");
        assert_eq!(banner.role(), Some(Role::Alert));
        assert_eq!(banner.label(), Some(format!("{TITLE}. {REFUSED}").as_str()));
        assert_eq!(window.find("shell-error-title").label(), Some(TITLE));
        assert!(window.try_find("shell-error-retry").is_none());
        click_in(window, "shell-error", "닫기", cx);
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        assert!(window.try_find("shell-error").is_none())
    });

    // An error left open stays behind when the person moves on.
    fail(cx);
    harness
        .until(cx, |window, _| window.try_find("shell-error").is_some())
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| open_page(window, "설정", cx));
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        assert!(window.try_find("settings-pane-title").is_some());
        assert!(window.try_find("shell-error").is_none());
    });
    harness.app.fail_for_test(TestCall::SettingsSnapshot, None);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn today_shows_maintenance_as_one_status_and_reads_again_when_it_ends(
    cx: &mut TestAppContext,
) {
    const PICK_ACTION: &str = "새 장학금 안내 관심 없어요";
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[
                extensions::NOTICES,
                extensions::RECOMMENDATIONS,
                extensions::WEEK,
            ],
            seed: Some(&|store, board| {
                let mut item = super::notice(0, "새 장학금 안내");
                item.published_at = jiff::ZonedDateTime::now().date().to_string();
                store.upsert_article(board, &item, false).map(drop)
            }),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| shown(window, PICK_ACTION))
        .await;
    let maintenance = harness.core(async |app| app.exclusive_maintenance().await);
    cx.update(|cx| {
        harness
            .view
            .upgrade()
            .unwrap()
            .update(cx, |view, cx| view.refresh_after_reader_write(cx))
    });
    // The context, picks and week reads all fail; once each has, 오늘
    // still shows only the one status.
    settle(
        cx,
        "오늘 shows maintenance as one status, without its failure alerts",
        |cx| {
            harness.read(cx, |window, cx| {
                let today = harness.view.upgrade().unwrap().read(cx).today_for_test();
                maintenance_status(window)
                    && today.is_some_and(|today| today.read(cx).maintenance_everywhere_for_test())
            })
        },
    )
    .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        assert!(maintenance_status(window));
        // The reads run again by themselves, so no 다시 시도 (#779).
        assert!(window.try_find("today-maintenance-retry").is_none());
    });
    drop(maintenance);
    // No click: the end of maintenance reads the page again.
    harness
        .until(cx, |window, _| {
            shown(window, PICK_ACTION)
                && [
                    "today-maintenance",
                    "today-context-error",
                    "today-error",
                    "week-error",
                ]
                .into_iter()
                .all(|id| window.try_find(id).is_none())
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn today_shows_a_real_failure_when_the_retry_after_maintenance_fails(
    cx: &mut TestAppContext,
) {
    use rhythm_core::app::TestCall;

    const PICK_ACTION: &str = "새 장학금 안내 관심 없어요";
    const FAILURE: &str = "추천을 읽지 못했습니다.";
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::NOTICES, extensions::RECOMMENDATIONS],
            notices: &["새 장학금 안내"],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| shown(window, PICK_ACTION))
        .await;
    let maintenance = harness.core(async |app| app.exclusive_maintenance().await);
    cx.update(|cx| {
        harness
            .view
            .upgrade()
            .unwrap()
            .update(cx, |view, cx| view.refresh_after_reader_write(cx))
    });
    harness
        .until(cx, |window, _| maintenance_status(window))
        .await;
    harness
        .app
        .fail_for_test(TestCall::Recommendations, Some(FAILURE));
    let reads = harness.app.calls_for_test(TestCall::Recommendations);
    drop(maintenance);
    harness
        .until(cx, |window, _| {
            window.try_find("today-maintenance").is_none()
                && window.try_find("today-error").is_some_and(|node| {
                    node.role() == Some(Role::Alert) && node.label() == Some(FAILURE)
                })
        })
        .await;
    // A real failure arms no further retry: it stays.
    assert!(harness.app.calls_for_test(TestCall::Recommendations) > reads);
    std::thread::sleep(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    harness.read(cx, |window, _| {
        assert!(window.try_find("today-error").is_some_and(|node| {
            node.role() == Some(Role::Alert) && node.label() == Some(FAILURE)
        }))
    });
    harness.app.fail_for_test(TestCall::Recommendations, None);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn today_rearms_when_the_context_retry_is_refused_again(cx: &mut TestAppContext) {
    use crate::window::TestArchiveContextRead;

    const PICK_ACTION: &str = "새 장학금 안내 관심 없어요";
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::NOTICES, extensions::RECOMMENDATIONS],
            notices: &["새 장학금 안내"],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| shown(window, PICK_ACTION))
        .await;
    let idle = harness.core(async |app| app.archive().status().await);
    let first = harness.core(async |app| app.exclusive_maintenance().await);
    cx.update(|cx| {
        harness
            .view
            .upgrade()
            .unwrap()
            .update(cx, |view, cx| view.refresh_after_reader_write(cx))
    });
    harness
        .until(cx, |window, _| maintenance_status(window))
        .await;
    // The context read retried when the first maintenance ends is held,
    // and a second maintenance refuses it with the same message.
    let (release, held) = tokio::sync::oneshot::channel();
    cx.update(|cx| {
        cx.set_global(TestArchiveContextRead {
            running: idle,
            release: held,
        })
    });
    drop(first);
    harness
        .until(cx, |_, cx| !cx.has_global::<TestArchiveContextRead>())
        .await;
    let second = harness.core(async |app| app.exclusive_maintenance().await);
    release.send(()).unwrap();
    // Let the refused result land while the second maintenance holds.
    std::thread::sleep(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    harness.read(cx, |window, _| assert!(maintenance_status(window)));
    drop(second);
    // The repeated refusal armed a new wait: its end reads again.
    harness
        .until(cx, |window, _| {
            shown(window, PICK_ACTION)
                && ["today-maintenance", "today-context-error", "today-error"]
                    .into_iter()
                    .all(|id| window.try_find(id).is_none())
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_real_context_failure_after_maintenance_shows_as_a_failure(cx: &mut TestAppContext) {
    const PICK_ACTION: &str = "새 장학금 안내 관심 없어요";
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::NOTICES, extensions::RECOMMENDATIONS],
            notices: &["새 장학금 안내"],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| shown(window, PICK_ACTION))
        .await;
    let maintenance = harness.core(async |app| app.exclusive_maintenance().await);
    cx.update(|cx| {
        harness
            .view
            .upgrade()
            .unwrap()
            .update(cx, |view, cx| view.refresh_after_reader_write(cx))
    });
    // Maintenance refuses the context and the picks alike.
    harness
        .until(cx, |window, cx| {
            let today = harness.view.upgrade().unwrap().read(cx).today_for_test();
            maintenance_status(window)
                && window.try_find("today-error").is_none()
                && today.is_some_and(|today| today.read(cx).picks_refused_for_test())
        })
        .await;
    // Once it ends, the context read fails for another reason: that
    // failure shows, and no maintenance status is left over from the picks.
    harness.app.archive().fail_reads_for_test(true, false);
    drop(maintenance);
    harness
        .until(cx, |window, _| {
            context_alert(window, SUMMARY_FAILURE)
                && shown(window, PICK_ACTION)
                && window.try_find("today-maintenance").is_none()
        })
        .await;
    harness.app.archive().fail_reads_for_test(false, false);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_refused_mark_alone_waits_for_the_person(cx: &mut TestAppContext) {
    use rhythm_core::app::TestCall;

    const PICK_ACTION: &str = "새 장학금 안내 관심 없어요";
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::NOTICES, extensions::RECOMMENDATIONS],
            notices: &["새 장학금 안내"],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| shown(window, PICK_ACTION))
        .await;
    harness.settle_motion(cx);
    let maintenance = harness.core(async |app| app.exclusive_maintenance().await);
    let reads = harness.app.calls_for_test(TestCall::Recommendations);
    harness.read(cx, |window, cx| click(window, PICK_ACTION, cx));
    let waits = |window: &mut Window| {
        window.try_find("today-maintenance").is_some_and(|node| {
            node.role() == Some(Role::Status) && node.label() == Some(MAINTENANCE_WAIT)
        })
    };
    harness.until(cx, |window, _| waits(window)).await;
    harness.settle_motion(cx);
    // Only the person can redo the mark, so 다시 시도 stays (#779).
    harness.read(cx, |window, _| {
        let retry = window.find("today-maintenance-retry");
        assert_eq!(retry.label(), Some("다시 시도"));
        assert_eq!(retry.role(), Some(Role::Button));
    });
    drop(maintenance);
    std::thread::sleep(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    // Neither the mark nor the picks run again by themselves.
    harness.read(cx, |window, _| {
        assert!(waits(window));
        assert!(shown(window, PICK_ACTION));
    });
    assert_eq!(harness.app.calls_for_test(TestCall::Recommendations), reads);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn today_retries_failed_picks_from_their_alert(cx: &mut TestAppContext) {
    use rhythm_core::app::TestCall;

    const PICK_ACTION: &str = "새 장학금 안내 관심 없어요";
    const FAILURE: &str = "추천을 읽지 못했습니다.";
    const RETRY: &str = "나를 위한 소식 다시 시도";
    let start = Start {
        extensions: &[extensions::NOTICES, extensions::RECOMMENDATIONS],
        notices: &["새 장학금 안내"],
        ..Start::default()
    };
    let (profile, backend, commands) = test_profile(&start, true);
    backend
        .app
        .fail_for_test(TestCall::Recommendations, Some(FAILURE));
    let harness = Harness::open_unloaded(cx, Page::Today, profile, backend, commands);
    harness
        .until(cx, |window, _| {
            window.try_find("today-error").is_some_and(|node| {
                node.role() == Some(Role::Alert) && node.label() == Some(FAILURE)
            })
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("today-context-error").is_none());
        let retry = window.within("today-error").find_by_label(RETRY);
        assert_eq!(retry.role(), Some(Role::Button));
    });
    // A retry that fails again keeps the alert and the focused 다시 시도.
    let reads = harness.app.calls_for_test(TestCall::Recommendations);
    harness.settle_motion(cx);
    harness.read(cx, |window, _| window.activate_window());
    for _ in 0..40 {
        if harness.read(cx, |window, _| {
            focused(window.within("today-error").find_by_label(RETRY))
        }) {
            break;
        }
        harness.press(cx, "tab");
    }
    harness.read(cx, |window, _| {
        assert!(focused(window.within("today-error").find_by_label(RETRY)))
    });
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            harness.app.calls_for_test(TestCall::Recommendations) > reads
                && window.try_find("today-error").is_some()
        })
        .await;
    // Let the failed read's result land.
    std::thread::sleep(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    harness.read(cx, |window, _| {
        assert!(window.try_find("today-error").is_some());
        assert!(focused(window.within("today-error").find_by_label(RETRY)));
    });
    let reads = harness.app.calls_for_test(TestCall::Recommendations);
    harness.app.fail_for_test(TestCall::Recommendations, None);
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| click_in(window, "page", RETRY, cx));
    harness
        .until(cx, |window, _| {
            shown(window, PICK_ACTION) && window.try_find("today-error").is_none()
        })
        .await;
    assert!(harness.app.calls_for_test(TestCall::Recommendations) > reads);
    harness.finish(cx).await;
}
