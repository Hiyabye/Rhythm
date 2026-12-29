// Not `super::*`, which brings GPUI's `test` attribute.
use super::model::{
    classification_label, device_line, download_line, embedding_entry, embedding_model,
    folder_label, installed_line, managed, model_status, offer_line, remove_label, remove_message,
    remove_success, retired_detail, retired_models, retired_remove_label, space_line,
    status_detail, variant, Variant,
};
use super::Epoch;
use rhythm_core::{
    intelligence::{
        classification,
        models::{catalog, Hardware},
    },
    storage::intelligence::AiModel,
};

#[gpui_kit::test]
async fn an_ai_error_above_the_focused_folder_button_does_not_steal_its_reveal(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::{
        a11y,
        nav::{Page, Pane},
        ui_test::{Harness, Start},
    };
    use gpui_kit::{point, px, size, test::TestWindowExt as _, ScrollDelta};
    use rhythm_core::extensions;

    const BUTTON: &str = "ai-choose-folder";
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Ai),
            extensions: &[extensions::AI],
            ..Start::default()
        },
    )
    .await;
    let view = harness.view.upgrade().expect("the main window is open");
    let pane = harness.read(cx, |_, cx| view.read(cx).ai_pane().unwrap().clone());
    harness.read(cx, |_, cx| {
        pane.update(cx, |pane, cx| {
            pane.advanced_open = true;
            cx.notify();
        });
    });
    harness
        .until(cx, |window, _| window.try_find(BUTTON).is_some())
        .await;
    // Let 고급 finish unfolding, so the button is in view.
    harness.settle_motion(cx);
    for _ in 0..24 {
        if harness.read(cx, |window, _| window.find(BUTTON).focused() == Some(true)) {
            break;
        }
        harness.press(cx, "tab");
    }
    cx.simulate_window_resize(harness.window, size(px(1180.), px(180.)));
    harness.read(cx, |window, cx| {
        window.scroll("page", ScrollDelta::Pixels(point(px(0.), px(1000.))), cx);
        window.render_frame(cx);
        let button = window.find(BUTTON);
        assert_eq!(button.focused(), Some(true));
        assert!(!button.visible());
        assert_eq!(view.read(cx).page_scroll_offset().y, px(0.));

        // Deliver the error and request reveal before either is drawn.
        pane.update(cx, |pane, cx| {
            pane.error = Some("설정을 저장하지 못했습니다.".into());
            cx.notify();
        });
        let handle = window.focused(cx).expect("the folder button has focus");
        a11y::reveal_focus(&handle, window, cx);
    });
    for _ in 0..3 {
        harness.read(cx, |window, cx| window.simulate_next_frame(cx));
    }
    harness.read(cx, |window, _| {
        assert_eq!(window.find("ai-error").role(), Some(gpui_kit::Role::Alert));
        let button = window.find(BUTTON);
        assert_eq!(button.focused(), Some(true));
        assert!(
            button.visible(),
            "reveal should scroll to the folder button"
        );
    });
    drop((pane, view));
    harness.finish(cx).await;
}

/// 설치 폴더 선택 (#356): the folder chosen
/// in the panel becomes the one new downloads go to.
#[gpui_kit::test]
async fn a_chosen_model_folder_becomes_the_download_folder(cx: &mut gpui_kit::TestAppContext) {
    use crate::{
        nav::{Page, Pane},
        ui_test::{Harness, Start},
    };
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use rhythm_core::{app::TestCall, extensions};

    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Ai),
            extensions: &[extensions::AI],
            ..Start::default()
        },
    )
    .await;
    let folder = harness.app.data_root().join("모델 폴더");
    std::fs::create_dir_all(&folder).expect("the chosen folder");
    let folder = folder.canonicalize().expect("the chosen folder");
    let view = harness.view.upgrade().expect("the main window is open");
    let pane = harness.read(cx, |_, cx| view.read(cx).ai_pane().unwrap().clone());
    harness.read(cx, |_, cx| {
        pane.update(cx, |pane, cx| {
            pane.advanced_open = true;
            cx.notify();
        })
    });
    drop((pane, view));
    harness
        .until(cx, |window, _| {
            window
                .try_find_by_label("설치 폴더 선택")
                .is_some_and(|button| button.disabled() != Some(true))
        })
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| window.click("ai-choose-folder", cx));
    // The panel opens once core has said the folder may change.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !cx.did_prompt_for_paths() {
        assert!(
            std::time::Instant::now() < deadline,
            "the folder panel did not open"
        );
        cx.run_until_parked();
        cx.executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
    let chosen = folder.clone();
    cx.simulate_path_prompt_response(move |options| {
        assert!(options.directories && !options.files && !options.multiple);
        Some(vec![chosen])
    });
    harness
        .until(cx, |window, _| {
            window
                .try_find_by_label("설치 폴더를 바꿨습니다. 기존 모델은 옮기지 않습니다.")
                .is_some()
        })
        .await;
    assert_eq!(harness.app.calls_for_test(TestCall::AiSetModelDirectory), 1);
    assert_eq!(
        harness.core(async |app| app.ai().model_directory().await),
        folder
    );
    harness.finish(cx).await;
}

fn model(id: &str, kind: &str, status: &str, ownership: &str) -> AiModel {
    AiModel {
        id: id.into(),
        catalog_id: None,
        name: format!("{id} 모델"),
        ownership: ownership.into(),
        kind: kind.into(),
        path: format!("models/{id}.gguf"),
        storage_directory: None,
        sha256: None,
        expected_sha256: None,
        expected_bytes: Some(600 * 1024 * 1024),
        bytes: 0,
        source_revision: None,
        source_filename: None,
        status: status.into(),
        downloaded_bytes: 150 * 1024 * 1024,
        resume_etag: None,
        error: None,
        created_at: String::new(),
        updated_at: String::new(),
    }
}

fn classifier(state: &'static str, processed: u64) -> classification::Status {
    classification::Status {
        state,
        processed,
        detail: None,
    }
}

#[test]
fn model_states_read_in_korean() {
    let cases = [
        ("pending", "내려받기 대기"),
        ("downloading", "내려받는 중"),
        ("verifying", "파일 확인 중"),
        ("installed", "설치됨"),
        ("failed", "설치 실패"),
        ("cancelled", "중단됨 · 이어받기 가능"),
        ("missing", "파일 확인 필요"),
        ("unknown", "unknown"),
    ];
    for (status, label) in cases {
        assert_eq!(model_status(status), label);
    }
    let cases = [
        ("idle", "대기 중"),
        ("classifying", "공지를 분류하는 중"),
        ("waiting", "분류할 공지를 기다리는 중"),
        ("disabled", "꺼짐"),
        ("failed", "분류 모델을 확인하지 못했습니다"),
        ("other", "other"),
    ];
    for (state, label) in cases {
        assert_eq!(classification_label(state), label);
    }
}

#[test]
fn the_status_line_follows_the_model_and_the_classifier() {
    let installed = model("e5", "embedding", "installed", "managed");
    let idle = classifier("idle", 0);
    assert_eq!(status_detail(Some(&installed), true, &idle), "대기 중");
    assert_eq!(
        status_detail(Some(&installed), true, &classifier("classifying", 0)),
        "공지를 분류하는 중"
    );
    // Switched off, the classifier's state does not matter.
    assert_eq!(
        status_detail(Some(&installed), false, &classifier("classifying", 0)),
        "꺼짐"
    );
    let downloading = model("e5", "embedding", "downloading", "managed");
    assert_eq!(
        status_detail(Some(&downloading), true, &idle),
        "내려받는 중"
    );
    let cancelled = model("e5", "embedding", "cancelled", "managed");
    assert_eq!(
        status_detail(Some(&cancelled), false, &idle),
        "중단됨 · 이어받기 가능"
    );
    assert_eq!(status_detail(None, true, &idle), "설치하지 않음");
}

#[test]
fn the_status_line_counts_this_run() {
    let installed = model("e5", "embedding", "installed", "managed");
    assert_eq!(
        status_detail(Some(&installed), true, &classifier("waiting", 1)),
        "분류할 공지를 기다리는 중 · 이번 실행에서 1개"
    );
    assert_eq!(
        status_detail(Some(&installed), true, &classifier("idle", 12_345)),
        "대기 중 · 이번 실행에서 12,345개"
    );
    assert_eq!(
        status_detail(None, true, &classifier("idle", 3)),
        "설치하지 않음 · 이번 실행에서 3개"
    );
}

#[test]
fn the_preferred_embedding_model_comes_first() {
    let models = [
        model("summary", "generation", "installed", "managed"),
        model("first", "embedding", "installed", "managed"),
        model("chosen", "embedding", "installed", "external"),
    ];
    let id = |found: Option<&AiModel>| found.map(|model| model.id.clone());
    assert_eq!(
        id(embedding_model(&models, Some("chosen"))),
        Some("chosen".into())
    );
    // An unknown or missing choice falls back to any embedding model.
    assert_eq!(
        id(embedding_model(&models, Some("gone"))),
        Some("first".into())
    );
    assert_eq!(id(embedding_model(&models, None)), Some("first".into()));
    // A chosen id that is not an embedding model is not taken.
    assert_eq!(
        id(embedding_model(&models, Some("summary"))),
        Some("first".into())
    );
    assert_eq!(id(embedding_model(&models[..1], None)), None);
}

#[test]
fn retired_models_are_the_non_embedding_ones() {
    let models = [
        model("summary", "generation", "installed", "managed"),
        model("e5", "embedding", "installed", "managed"),
        model("old", "generation", "failed", "external"),
    ];
    let ids: Vec<_> = retired_models(&models)
        .into_iter()
        .map(|model| model.id.as_str())
        .collect();
    assert_eq!(ids, ["summary", "old"]);
}

#[test]
fn the_catalog_offers_an_embedding_entry() {
    let catalog = catalog();
    let entry = embedding_entry(&catalog).expect("an offered model");
    assert_eq!(entry.kind, "embedding");
    assert!(embedding_entry(&[]).is_none());
}

#[test]
fn each_state_shows_its_own_controls() {
    let catalog = catalog();
    let entry = embedding_entry(&catalog);
    let with = |status: &str| model("e5", "embedding", status, "managed");
    assert_eq!(variant(Some(&with("installed")), entry), Variant::Installed);
    assert_eq!(variant(Some(&with("installed")), None), Variant::Installed);
    assert_eq!(variant(Some(&with("pending")), entry), Variant::Downloading);
    assert_eq!(
        variant(Some(&with("downloading")), entry),
        Variant::Downloading
    );
    assert_eq!(variant(Some(&with("verifying")), entry), Variant::Verifying);
    for status in ["failed", "missing"] {
        assert_eq!(
            variant(Some(&with(status)), entry),
            Variant::Offer {
                reinstall: true,
                resume: false
            }
        );
        assert_eq!(variant(Some(&with(status)), None), Variant::Nothing);
    }
    assert_eq!(
        variant(Some(&with("cancelled")), entry),
        Variant::Offer {
            reinstall: true,
            resume: true
        }
    );
    assert_eq!(variant(Some(&with("cancelled")), None), Variant::Nothing);
    assert_eq!(
        variant(None, entry),
        Variant::Offer {
            reinstall: false,
            resume: false
        }
    );
    assert_eq!(variant(None, None), Variant::Nothing);
}

#[test]
fn remove_confirmations_name_what_goes() {
    let cases = [
        (
            "embedding",
            "external",
            "분류 모델 연결만 해제합니다. 원본 파일과 공지는 남고, 이 모델의 분류 결과는 지워집니다.",
            "확인하고 참조 해제",
        ),
        (
            "embedding",
            "managed",
            "분류 모델 파일을 삭제할까요? 공지는 남고, 이 모델의 분류 결과는 지워집니다.",
            "확인하고 삭제",
        ),
        (
            "generation",
            "external",
            "연결만 해제합니다. 원본 파일은 지우지 않습니다.",
            "확인하고 참조 해제",
        ),
        (
            "generation",
            "managed",
            "모델 파일을 삭제할까요? 공지는 남습니다.",
            "확인하고 삭제",
        ),
    ];
    for (kind, ownership, message, label) in cases {
        let model = model("m", kind, "installed", ownership);
        assert_eq!(remove_message(&model), message);
        assert_eq!(remove_label(&model), label);
        // Leaving the files is offered for managed models only.
        assert_eq!(managed(&model), ownership == "managed");
    }
}

#[test]
fn removal_feedback_follows_what_was_done() {
    let managed_model = model("m", "embedding", "installed", "managed");
    let external_model = model("m", "embedding", "installed", "external");
    assert_eq!(
        remove_success(&managed_model, false),
        "모델을 삭제했습니다."
    );
    assert_eq!(
        remove_success(&managed_model, true),
        "파일을 남기고 모델을 목록에서 제거했습니다."
    );
    assert_eq!(
        remove_success(&external_model, false),
        "모델 참조를 해제했습니다."
    );
    assert_eq!(retired_remove_label(&managed_model), "모델 삭제");
    assert_eq!(retired_remove_label(&external_model), "참조 해제");
}

#[test]
fn model_lines_carry_sizes_and_origin() {
    // Fixed values, so the lines do not follow catalog updates.
    let mut entry = catalog().remove(0);
    entry.bytes = 639_150_592;
    entry.memory_bytes = 2 * 1024 * 1024 * 1024;
    entry.repository = "Qwen/Qwen3-Embedding-0.6B-GGUF".into();
    entry.license = "Apache-2.0".into();
    let mut installed = model("e5", "embedding", "installed", "managed");
    installed.bytes = 300 * 1024 * 1024;
    assert_eq!(
        installed_line(&installed, Some(&entry)),
        "모델 300.0 MB · Qwen/Qwen3-Embedding-0.6B-GGUF · Apache-2.0"
    );
    // No size yet: the catalog's; no catalog entry either: 0 B.
    installed.bytes = 0;
    assert_eq!(
        installed_line(&installed, Some(&entry)),
        "모델 609.5 MB · Qwen/Qwen3-Embedding-0.6B-GGUF · Apache-2.0"
    );
    assert_eq!(
        installed_line(&installed, None),
        "모델 0 B · 목록에서 내려간 모델"
    );
    let downloading = model("e5", "embedding", "downloading", "managed");
    assert_eq!(download_line(&downloading), "150.0 MB / 600.0 MB");
    let mut unknown = downloading.clone();
    unknown.expected_bytes = None;
    assert_eq!(download_line(&unknown), "150.0 MB / 0 B");
    assert_eq!(offer_line(&entry), "내려받기 609.5 MB · 메모리 약 2.0 GB");
}

#[test]
fn a_read_overtaken_by_a_change_is_dropped() {
    let mut epoch = Epoch::default();
    let before = epoch.current();
    assert!(epoch.fresh(before));
    // A change starts while the read runs.
    epoch.bump();
    assert!(!epoch.fresh(before));
    // A read that started during the change, before its own snapshot.
    let during = epoch.current();
    epoch.bump();
    assert!(!epoch.fresh(during));
    assert!(epoch.fresh(epoch.current()));
}

#[test]
fn retired_rows_name_owner_size_and_unfinished_state() {
    let mut installed = model("old", "generation", "installed", "managed");
    installed.bytes = 2 * 1024 * 1024;
    assert_eq!(
        retired_detail(&installed),
        "Rhythm이 관리하는 파일 · 2.0 MB"
    );
    // Without a final size, the bytes downloaded so far.
    let failed = model("old", "generation", "failed", "external");
    assert_eq!(retired_detail(&failed), "외부 파일 · 150.0 MB · 설치 실패");
}

#[test]
fn the_device_line_says_when_a_size_is_unknown() {
    let mut hardware = Hardware {
        os: "macos",
        arch: "aarch64",
        ram_bytes: 16 * 1024 * 1024 * 1024,
        disk_available_bytes: 512 * 1024 * 1024,
        backend: "Metal",
    };
    assert_eq!(
        device_line(&hardware),
        "macos · aarch64 · 물리 메모리 16.0 GB · 현재 남은 저장 공간 512.0 MB"
    );
    hardware.ram_bytes = 0;
    hardware.disk_available_bytes = 0;
    assert_eq!(
        device_line(&hardware),
        "macos · aarch64 · 물리 메모리 확인하지 못함 · 현재 남은 저장 공간 확인하지 못함"
    );
}

#[test]
fn the_folder_rows_name_the_location_and_space() {
    assert_eq!(folder_label(false), "기본 위치");
    assert_eq!(folder_label(true), "선택한 위치");
    assert_eq!(space_line(None), "남은 공간 확인하지 못함");
    assert_eq!(space_line(Some(0)), "남은 공간 0 B");
    assert_eq!(space_line(Some(1536)), "남은 공간 1.5 KB");
}
