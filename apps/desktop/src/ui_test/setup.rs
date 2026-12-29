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
    finish_setup(&harness, cx, "나중에 설정하기").await;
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
    finish_setup(&harness, cx, "나중에 설정하기").await;
    harness.finish(cx).await;
}

/// #742 B10: each step says what it does in one short line, and the way out
/// says that it ends the setup.
#[gpui_kit::test]
async fn setup_steps_carry_their_lines_and_the_way_out(cx: &mut TestAppContext) {
    let harness = Harness::open_first_run(cx).await;
    harness.read(cx, |window, _| {
        let line = window.find("학교 소식과 일정을 이 기기에 모읍니다. 계정은 필요 없습니다.");
        assert_eq!(line.role(), Some(Role::Label));
        assert_eq!(
            window.find_by_label("나중에 설정하기").role(),
            Some(Role::Button)
        );
        assert!(!shown(window, "건너뛰기"));
    });
    go(&harness, cx, "다음", FEATURES).await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("켠 기능만 메뉴에 나타납니다.").is_some());
        // 기능 groups the features as 확장 기능 does (#742 D7).
        assert_eq!(
            super::settings::extension_group_titles(window, "setup-flow"),
            ["받아 볼 소식", "오늘 화면", "페이지", "연결과 자동화"]
        );
    });
    go(&harness, cx, "다음", SUMMARY).await;
    harness.read(cx, |window, _| {
        assert!(window
            .try_find("설정 → 일반에서 다시 열 수 있습니다.")
            .is_some());
    });
    harness.finish(cx).await;
}

/// #742 B10 (SHELL-22): a source on and no board picked is flagged on 완료,
/// with a way back to the boards.
#[gpui_kit::test]
async fn setup_summary_flags_a_source_without_boards(cx: &mut TestAppContext) {
    let harness = Harness::open_profile(
        cx,
        Start {
            extensions: &[extensions::NOTICES],
            ..Start::default()
        },
        false,
    )
    .await;
    go(&harness, cx, "다음", FEATURES).await;
    go(&harness, cx, "다음", "받아 볼 게시판").await;
    go(&harness, cx, "다음", SUMMARY).await;
    harness
        .until(cx, |window, _| shown(window, "게시판 고르기"))
        .await;
    harness.read(cx, |window, _| {
        let values: Vec<_> = window
            .within("setup-summary")
            .find_all_by_role(Role::Label)
            .into_iter()
            .filter_map(|label| label.value().map(str::to_owned))
            .collect();
        assert!(values.contains(&"구독한 게시판".to_owned()), "{values:?}");
        assert!(values.contains(&"없음".to_owned()), "{values:?}");
        assert!(
            !values.iter().any(|value| value.ends_with('개')),
            "{values:?}"
        );
    });
    go(&harness, cx, "게시판 고르기", "받아 볼 게시판").await;
    harness.read(cx, |window, _| assert!(focused(window.find("setup-title"))));
    harness.finish(cx).await;
}

/// 완료's board values, as the summary names them.
fn summary_values(window: &mut Window) -> Vec<String> {
    window
        .within("setup-summary")
        .find_all_by_role(Role::Label)
        .into_iter()
        .filter_map(|label| label.value().map(str::to_owned))
        .collect()
}

/// A failed or unfinished board read is not a missing board: 완료 says —
/// and warns only on a read that found none.
#[gpui_kit::test]
async fn setup_summary_never_warns_without_a_board_read(cx: &mut TestAppContext) {
    use rhythm_core::app::TestCall;
    let harness = Harness::open_profile(
        cx,
        Start {
            extensions: &[extensions::NOTICES],
            // Preparing a seed also subscribes the first supported board.
            seed: Some(&|_, _| Ok(())),
            ..Start::default()
        },
        false,
    )
    .await;
    go(&harness, cx, "다음", FEATURES).await;
    go(&harness, cx, "다음", "받아 볼 게시판").await;
    harness
        .app
        .fail_for_test(TestCall::ArchiveSources, Some("읽지 못했습니다."));
    go(&harness, cx, "다음", SUMMARY).await;
    harness
        .until(cx, |window, _| {
            window.try_find("setup-summary-error").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        let values = summary_values(window);
        assert!(values.contains(&"—".to_owned()), "{values:?}");
        assert!(!values.contains(&"없음".to_owned()), "{values:?}");
        assert!(!shown(window, "게시판 고르기"));
    });
    harness.app.fail_for_test(TestCall::ArchiveSources, None);
    go(&harness, cx, "이전", "받아 볼 게시판").await;
    go(&harness, cx, "다음", SUMMARY).await;
    harness
        .until(cx, |window, _| {
            summary_values(window).contains(&"1개".to_owned())
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("setup-summary-error").is_none());
        assert!(!shown(window, "게시판 고르기"));
    });
    harness.finish(cx).await;
}

/// #742 C5: the first step has no power mode, the Cybercampus step holds
/// its automatic check after 계정 and 강의 공지, and the background step
/// keeps only the lifecycle switches.
#[gpui_kit::test]
async fn setup_moves_the_cybercampus_check_into_its_step(cx: &mut TestAppContext) {
    let harness = Harness::open_first_run(cx).await;
    harness.read(cx, |window, _| {
        assert!(window.try_find_by_label("전원 모드").is_none());
        assert!(window.try_find_by_label("전원 모드 설명").is_none());
    });
    go(&harness, cx, "다음", FEATURES).await;
    for id in ["사이버캠퍼스 사용 설정", "알림·백그라운드 사용 설정"] {
        harness
            .until(cx, |window, _| {
                window
                    .try_find_by_label(id)
                    .is_some_and(|switch| switch.disabled() != Some(true))
            })
            .await;
        harness.read(cx, |window, cx| {
            click_in(window, "setup-flow", id, cx);
        });
        harness
            .until(cx, |window, _| {
                window.find_by_label(id).checked() == Some(true)
            })
            .await;
    }
    go(&harness, cx, "다음", "사이버캠퍼스 연결").await;
    harness
        .until(cx, |window, _| {
            window.try_find("scheduler-enabled").is_some()
                && window.try_find("cybercampus-save").is_some()
                && window
                    .try_find_by_label("서강대학교 · 사이버캠퍼스 강의 공지 상태")
                    .is_some()
        })
        .await;
    harness.read(cx, |window, cx| {
        assert!(window.try_find("scheduler-paused").is_none());
        let switch = window.find("scheduler-enabled");
        assert_eq!(switch.role(), Some(Role::Switch));
        assert_eq!(switch.label(), Some("자동으로 확인"));
        let account = window.find("cybercampus-save").bounds();
        let board = window
            .find_by_label("서강대학교 · 사이버캠퍼스 강의 공지 상태")
            .bounds();
        let automatic = switch.bounds();
        assert!(
            account.top() < board.top() && board.top() < automatic.top(),
            "order should be 계정 → 강의 공지 → 자동 확인: {account:?} {board:?} {automatic:?}"
        );
        click_on(window, &switch, cx);
    });
    harness
        .until(cx, |window, _| {
            window.find("scheduler-enabled").checked() == Some(true)
        })
        .await;
    go(&harness, cx, "다음", "백그라운드 실행").await;
    harness
        .until(cx, |window, _| {
            window.try_find("close-to-background").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("launch-at-login").is_some());
        assert!(window.try_find("scheduler-enabled").is_none());
        assert!(window.try_find("group-title-자동 확인").is_none());
    });
    go(&harness, cx, "다음", "알림").await;
    harness
        .until(cx, |window, _| {
            window.try_find("notifications-enabled").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("group-title-알림").is_some());
        assert!(window.try_find("scheduler-enabled").is_none());
    });
    finish_setup(&harness, cx, "나중에 설정하기").await;
    harness.finish(cx).await;
}
