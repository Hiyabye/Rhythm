//! First-run setup, including the optional steps contributed by extensions.

use super::*;
use crate::nav::Pane;
use rhythm_core::storage::intelligence::AiModel;

const WELCOME: &str = "Rhythm에 오신 것을 환영합니다";
const FEATURES: &str = "사용할 기능 고르기";
const SUMMARY: &str = "준비가 끝났습니다";

fn step(window: &Window, label: &str) -> bool {
    window
        .try_find("setup-title")
        .is_some_and(|node| node.role() == Some(Role::Heading) && node.label() == Some(label))
}

async fn go(harness: &Harness, cx: &mut TestAppContext, label: &str, heading: &str) {
    harness.read(cx, |window, cx| click_in(window, "setup-flow", label, cx));
    harness.until(cx, |window, _| step(window, heading)).await;
}

async fn finish_setup(harness: &Harness, cx: &mut TestAppContext, label: &str) {
    harness.read(cx, |window, cx| click_in(window, "setup-flow", label, cx));
    harness
        .until(cx, |window, _| {
            window.try_find("setup-flow").is_none() && title(window).as_deref() == Some("오늘")
        })
        .await;
}

#[gpui_kit::test]
async fn a_fresh_profile_opens_setup_in_place_of_the_shell(cx: &mut TestAppContext) {
    let harness = Harness::open_first_run(cx).await;
    harness.read(cx, |window, _| {
        assert!(step(window, WELCOME));
        assert!(focused(window.find("setup-title")));
        assert!(window.try_find("setup-back").is_none());
        assert!(window.try_find("sidebar").is_none());
        assert!(window.try_find("page-title").is_none());
    });
    assert!(
        !harness
            .core(async |app| app.settings().snapshot().await)
            .onboarding_completed
    );
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn setup_saves_general_feature_and_interest_choices_and_finishes_on_today(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open_first_run(cx).await;
    for label in ["다크", "24시간"] {
        harness.read(cx, |window, cx| click_in(window, "setup-flow", label, cx));
        harness
            .until(cx, |window, _| {
                window.find_by_label(label).checked() == Some(true) && enabled(window, label)
            })
            .await;
    }
    go(&harness, cx, "다음", FEATURES).await;
    harness.read(cx, |window, cx| {
        click_in(window, "setup-flow", "검색 사용 설정", cx)
    });
    harness
        .until(cx, |window, _| enabled(window, "나를 위한 소식 사용 설정"))
        .await;
    harness.read(cx, |window, cx| {
        click_in(window, "setup-flow", "나를 위한 소식 사용 설정", cx)
    });
    harness
        .until(cx, |window, _| {
            window.find_by_label("나를 위한 소식 사용 설정").checked() == Some(true)
        })
        .await;
    assert!(harness
        .core(async |app| app.settings().snapshot().await)
        .extensions
        .iter()
        .any(|extension| extension.id == extensions::SEARCH && extension.enabled));
    go(&harness, cx, "다음", "관심사").await;
    harness.until(cx, |window, _| shown(window, "장학금")).await;
    harness.read(cx, |window, cx| {
        click_in(window, "setup-flow", "장학금", cx)
    });
    harness
        .until(cx, |window, _| shown(window, "교내 장학금"))
        .await;
    go(&harness, cx, "다음", SUMMARY).await;
    finish_setup(&harness, cx, "시작하기").await;
    harness.read(cx, |window, _| {
        // 검색 is the sidebar's field.
        assert_eq!(
            entry(window, crate::window::SEARCH_FIELD).role(),
            Some(Role::TextInput)
        );
    });
    let snapshot = harness.core(async |app| app.settings().snapshot().await);
    assert!(snapshot.onboarding_completed);
    assert_eq!(snapshot.settings.theme, "dark");
    assert_eq!(snapshot.settings.clock_format, "24h");
    assert!(harness
        .core(async |app| app.personalization().snapshot().await)
        .interests
        .iter()
        .any(|interest| interest.name == "장학금"));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn skipping_setup_keeps_the_default_preferences(cx: &mut TestAppContext) {
    let harness = Harness::open_first_run(cx).await;
    let before = harness.core(async |app| app.settings().snapshot().await);
    finish_setup(&harness, cx, "건너뛰기").await;
    let after = harness.core(async |app| app.settings().snapshot().await);
    assert!(after.onboarding_completed);
    assert_eq!(before.settings.theme, after.settings.theme);
    assert_eq!(before.settings.clock_format, after.settings.clock_format);
    assert_eq!(
        before.settings.energy_profile,
        after.settings.energy_profile
    );
    assert!(after.extensions.iter().all(|extension| !extension.enabled));
    harness.finish(cx).await;
}

/// The install button's name ends with the label it shows (WCAG 2.5.3), so
/// a failed download is named by its 이어받기.
#[gpui_kit::test]
async fn the_model_tile_names_its_install_button_by_its_label(cx: &mut TestAppContext) {
    let entry = rhythm_core::intelligence::models::catalog()
        .into_iter()
        .find(|entry| entry.kind == "embedding")
        .expect("the catalog offers a classification model");
    let harness = Harness::open_first_run(cx).await;
    with_store(harness.app.store_for_test(), |store| {
        store.ai_upsert_model(&AiModel {
            id: entry.id.clone(),
            catalog_id: Some(entry.id.clone()),
            name: entry.name.clone(),
            ownership: "managed".into(),
            kind: entry.kind.clone(),
            path: format!("models/{}.gguf", entry.sha256),
            storage_directory: None,
            sha256: None,
            expected_sha256: Some(entry.sha256.clone()),
            expected_bytes: Some(entry.bytes),
            bytes: 0,
            source_revision: None,
            source_filename: None,
            status: "failed".into(),
            downloaded_bytes: 0,
            resume_etag: None,
            error: None,
            created_at: String::new(),
            updated_at: String::new(),
        })
    })
    .expect("seeds the failed download");
    go(&harness, cx, "다음", FEATURES).await;
    harness.read(cx, |window, cx| {
        click_in(window, "setup-flow", "AI 분류 사용 설정", cx)
    });
    harness
        .until(cx, |window, _| {
            window.find_by_label("AI 분류 사용 설정").checked() == Some(true)
        })
        .await;
    go(&harness, cx, "다음", "AI 분류").await;
    let resume = format!("{} 이어받기", entry.name);
    harness.until(cx, |window, _| shown(window, &resume)).await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label(&resume).role(), Some(Role::Button));
        assert!(!shown(window, &format!("{} 내려받기 및 설치", entry.name)));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn setup_with_no_features_goes_straight_to_the_summary(cx: &mut TestAppContext) {
    let harness = Harness::open_first_run(cx).await;
    go(&harness, cx, "다음", FEATURES).await;
    go(&harness, cx, "다음", SUMMARY).await;
    finish_setup(&harness, cx, "시작하기").await;
    harness.read(cx, |window, _| {
        let entries: Vec<_> = window
            .within("sidebar")
            .find_all_by_role(Role::Button)
            .into_iter()
            .filter_map(|button| button.label().map(str::to_owned))
            .collect();
        assert_eq!(entries, ["오늘", "설정"]);
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn general_settings_can_reopen_completed_setup(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::General),
            extensions: &[extensions::SEARCH],
            ..Start::default()
        },
    )
    .await;
    harness.read(cx, |window, cx| click(window, "다시 실행", cx));
    harness.until(cx, |window, _| step(window, WELCOME)).await;
    go(&harness, cx, "다음", FEATURES).await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label("검색 사용 설정").checked(), Some(true));
    });
    finish_setup(&harness, cx, "건너뛰기").await;
    harness.finish(cx).await;
}
