use super::{
    click, click_in, open_core, open_page, settle, shown, test_profile, title, with_store, App,
    Backend, Harness, Page, Role, Start, Store, TestAppContext, Window,
};
use gpui_kit::test::TestWindowExt as _;
use rhythm_core::{extensions, storage::intelligence::AiModel};

const MAINTENANCE: &str = "백업, 복원 또는 업데이트를 진행 중입니다. 완료 후 다시 시도해 주세요.";
const RESTORED: &str = "백업 복원을 마쳤습니다";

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

async fn restored_harness(cx: &mut TestAppContext, populated: bool) -> Harness {
    let start = Start {
        extensions: &[extensions::NOTICES],
        notices: &["복원할 공지"],
        ..Start::default()
    };
    let (profile, backend, commands) = test_profile(&start, true);
    drop(commands);
    let Backend { app, runtime } = backend;
    let data = profile.0.join("data");
    runtime.block_on(async {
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
        let archive = profile.0.join("fixture.rhythm-backup");
        let operation = |name| format!("view-restore-{populated}-{name}");
        app.backup()
            .create(archive.clone(), operation("create"))
            .await
            .expect("create the backup");
        app.backup()
            .restore(archive, true, operation("stage"), || {})
            .await
            .expect("stage the restore");
        app.shutdown().await;
    });
    drop(app);
    let (app, commands) = open_core(&profile, &runtime, &start);
    assert!(
        app.backup().restore_outcome().is_some(),
        "core finalized the staged restore"
    );
    let harness =
        Harness::open_unloaded(cx, Page::Today, profile, Backend { app, runtime }, commands);
    harness.wait_for_snapshot(cx).await;
    harness
}

#[gpui_kit::test]
async fn restore_report_shows_on_today_and_settings_until_dismissed(cx: &mut TestAppContext) {
    let mut harness = restored_harness(cx, true).await;
    let detail = concat!(
        "공지 1,000건과 첨부 자료 1개를 복원하고 무결성을 확인했습니다.",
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
    harness.read(cx, |window, _| restored_parts(
        window,
        "공지 1건과 첨부 자료 0개를 복원하고 무결성을 확인했습니다. 이전 데이터는 복구용으로 데이터 폴더에 남아 있습니다.",
    ));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn shell_error_retries_a_failed_first_snapshot(cx: &mut TestAppContext) {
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
        assert_eq!(window.find("shell-error").role(), Some(Role::Alert));
        assert!(harness.view.upgrade().unwrap().read(cx).snapshot.is_none());
        assert_eq!(
            window
                .try_find("shell-error-title")
                .and_then(|node| node.label().map(str::to_owned))
                .as_deref(),
            Some("작업을 완료하지 못했습니다"),
            "a failed first snapshot exposes the shell error heading",
        );
        assert!(window
            .find("shell-error")
            .label()
            .unwrap()
            .contains(MAINTENANCE));
        assert_eq!(window.find("shell-error-retry").label(), Some("다시 시도"));
    });
    drop(maintenance);
    harness.read(cx, |window, cx| click(window, "다시 시도", cx));
    harness.wait_for_snapshot(cx).await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("shell-error").is_none())
    });

    let maintenance = harness.core(async |app| app.exclusive_maintenance().await);
    harness.reload(cx);
    harness
        .until(cx, |window, _| window.try_find("shell-error").is_some())
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("shell-error-retry").is_none())
    });
    drop(maintenance);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn today_announces_context_and_recommendation_errors_and_retries(cx: &mut TestAppContext) {
    const PICK_ACTION: &str = "새 장학금 안내 관심 없어요";
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::NOTICES, extensions::RECOMMENDATIONS],
            seed: Some(&|store, board| {
                let mut item = super::notice(0, "새 장학금 안내");
                item.published_at = chrono::Local::now().date_naive().to_string();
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
    settle(
        cx,
        "오늘 did not expose separate archive context and recommendation alerts",
        |cx| {
            harness.read(cx, |window, _| {
                ["today-context-error", "today-error"]
                    .into_iter()
                    .all(|id| {
                        window.try_find(id).is_some_and(|node| {
                            node.role() == Some(Role::Alert) && node.label() == Some(MAINTENANCE)
                        })
                    })
            })
        },
    )
    .await;
    drop(maintenance);
    harness.read(cx, |window, cx| click_in(window, "page", "다시 시도", cx));
    harness
        .until(cx, |window, _| {
            shown(window, PICK_ACTION)
                && window.try_find("today-context-error").is_none()
                && window.try_find("today-error").is_none()
        })
        .await;
    harness.finish(cx).await;
}
