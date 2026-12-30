//! Failure paths and edge cases of the settings panes and setup (#356).
//! Failures and call counts come from core's test seam (`App::fail_for_test`).

use super::*;
use crate::nav::Pane;
use rhythm_core::{
    app::TestCall,
    notification::permission::Authorization,
    storage::{
        intelligence::AiModel,
        proactive::{ProactiveClaim, ProactiveEventKey, ProactiveEventKind},
    },
};

const SAVED: &str = "관심사 설정을 저장했습니다.";

async fn personalization(cx: &mut TestAppContext, seed: Option<Seed<'_>>) -> Harness {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Personalization),
            extensions: &[extensions::NOTICES, extensions::RECOMMENDATIONS],
            seed,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| enabled(window, "관심사 추가"))
        .await;
    harness
}

fn alert_of(window: &mut Window, id: &'static str) -> Option<(Option<Role>, String)> {
    window
        .try_find(id)
        .map(|node| (node.role(), node.label().unwrap_or_default().to_owned()))
}

fn has_label_text(window: &mut Window, text: &str) -> bool {
    window
        .find_all_by_role(Role::Label)
        .iter()
        .any(|node| node.value() == Some(text))
}

#[gpui_kit::test]
async fn a_failed_settings_read_shows_the_error_and_loads_on_retry(cx: &mut TestAppContext) {
    let refused = "설정을 읽지 못했습니다.";
    let start = Start {
        page: Page::Settings(Pane::General),
        ..Start::default()
    };
    let (profile, backend, commands) = test_profile(&start, true);
    backend
        .app
        .fail_for_test(TestCall::SettingsSnapshot, Some(refused));
    let harness = Harness::open_unloaded(cx, start.page, profile, backend, commands);
    harness
        .until(cx, |window, _| window.try_find("shell-error").is_some())
        .await;
    harness.read(cx, |window, _| {
        let banner = window.find("shell-error");
        assert_eq!(banner.role(), Some(Role::Alert));
        assert!(banner.label().unwrap().contains(refused));
        assert_eq!(window.find("shell-error-retry").label(), Some("다시 시도"));
        // The failed read ends the loading status instead of leaving it on.
        assert!(window.try_find("settings-loading").is_none());
        assert!(!enabled(window, "라이트"));
    });
    let reads = harness.app.calls_for_test(TestCall::SettingsSnapshot);
    harness.app.fail_for_test(TestCall::SettingsSnapshot, None);
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| click(window, "다시 시도", cx));
    harness.wait_for_snapshot(cx).await;
    harness
        .until(cx, |window, _| enabled(window, "라이트"))
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        assert!(window.try_find("shell-error").is_none());
        assert!(window.try_find("settings-loading").is_none());
    });
    assert_eq!(
        harness.app.calls_for_test(TestCall::SettingsSnapshot),
        reads + 1
    );
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_rejected_picker_save_shows_the_error_and_leaves_the_chip_unselected(
    cx: &mut TestAppContext,
) {
    let harness = personalization(cx, None).await;
    let refused = "직접 설정할 수 있는 관심사는 최대 50개입니다.";
    harness
        .app
        .fail_for_test(TestCall::SaveInterest, Some(refused));
    harness.read(cx, |window, cx| click_in(window, "page", "학사", cx));
    harness
        .until(cx, |window, _| {
            window.try_find("personalization-error").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            alert_of(window, "personalization-error"),
            Some((Some(Role::Alert), refused.to_owned()))
        );
        assert_eq!(window.find_by_label("학사").checked(), Some(false));
        // Its related chips open only once it is chosen.
        assert!(!shown(window, "수강신청"));
    });
    harness.app.fail_for_test(TestCall::SaveInterest, None);
    harness.read(cx, |window, cx| click_in(window, "page", "행사", cx));
    harness
        .until(cx, |window, _| {
            window.find_by_label("행사").checked() == Some(true)
                && window.try_find("personalization-error").is_none()
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_failed_board_subscription_shows_the_error_and_keeps_the_chip(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Boards),
            extensions: &[extensions::NOTICES],
            // Preparing a seed also subscribes the first supported board.
            seed: Some(&|_, _| Ok(())),
            ..Start::default()
        },
    )
    .await;
    let id = harness
        .core(async |app| app.archive().sources().await)
        .into_iter()
        .find(|source| source.subscribed)
        .expect("the seeded subscribed board")
        .definition
        .id;
    let chip = format!("chip-b-{id}");
    harness
        .until(cx, |window, _| window.try_find(chip.clone()).is_some())
        .await;
    let refused = "구독 설정을 저장하지 못했습니다.";
    let subscribes = harness.app.calls_for_test(TestCall::ArchiveSubscribe);
    harness
        .app
        .fail_for_test(TestCall::ArchiveSubscribe, Some(refused));
    harness.read(cx, |window, cx| {
        let toggle = window.find(chip.clone());
        assert_eq!(toggle.checked(), Some(true));
        let label = toggle.label().expect("the chip's name").to_owned();
        click_in(window, "page", &label, cx);
    });
    harness
        .until(cx, |window, _| window.try_find("source-error").is_some())
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            alert_of(window, "source-error"),
            Some((Some(Role::Alert), refused.to_owned()))
        );
        let toggle = window.find(chip.clone());
        assert_eq!(toggle.checked(), Some(true));
        assert!(focused(toggle));
    });
    assert_eq!(
        harness.app.calls_for_test(TestCall::ArchiveSubscribe),
        subscribes + 1
    );
    assert!(harness
        .core(async |app| app.archive().sources().await)
        .iter()
        .any(|source| source.definition.id == id && source.subscribed));
    harness.finish(cx).await;
}

/// Two notices about 인공지능 marked 관심 있어요, which teaches the
/// learned interest 인공지능 with two pieces of evidence.
fn seed_learned(store: &Store, board: &str) -> Result<(), String> {
    for (index, title) in ["인공지능 연구 공지", "인공지능 장학 공지"]
        .iter()
        .enumerate()
    {
        let mut article = notice(index, title);
        article.published_at = jiff::ZonedDateTime::now().date().to_string();
        store.upsert_article(board, &article, false)?;
        let id = store
            .document_id(board, &article.external_id)?
            .ok_or("a seeded notice")?;
        store.personalization_set_feedback(id, Some("interested"))?;
    }
    Ok(())
}

const LEARNED_CHIP: &str = "인공지능 학습된 관심사 수정";

async fn open_learned(harness: &Harness, cx: &mut TestAppContext) {
    harness
        .until(cx, |window, _| shown(window, LEARNED_CHIP))
        .await;
    harness.read(cx, |window, cx| click_in(window, "page", LEARNED_CHIP, cx));
    harness.until(cx, |window, _| shown(window, "이름")).await;
    harness.read(cx, |window, _| {
        assert!(has_label_text(
            window,
            "학습된 관심사 · 저장·관심 표시 2개에서 배움"
        ));
    });
}

#[gpui_kit::test]
async fn a_learned_interest_can_be_corrected_into_an_explicit_one(cx: &mut TestAppContext) {
    let harness = personalization(cx, Some(&seed_learned)).await;
    open_learned(&harness, cx).await;
    harness.read(cx, |window, cx| {
        click(window, "이름", cx);
        window.press("secondary-a", cx);
        window.input("연구 인턴십", cx);
        assert_eq!(
            window.find("interest-save").label(),
            Some("직접 입력으로 저장")
        );
        window.click("interest-save", cx);
    });
    harness
        .until(cx, |window, _| {
            shown(window, "연구 인턴십 관심 수정") && !shown(window, LEARNED_CHIP)
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(
            has_label_text(window, "아직 없음"),
            "no learned interest is left"
        );
    });
    let interests = harness
        .core(async |app| app.personalization().snapshot().await)
        .interests;
    let corrected = interests
        .iter()
        .find(|interest| interest.name == "연구 인턴십")
        .expect("the corrected interest");
    assert_eq!(corrected.origin, "explicit");
    assert_eq!(corrected.polarity, "positive");
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_learned_interest_is_removed_only_after_confirmation(cx: &mut TestAppContext) {
    let harness = personalization(cx, Some(&seed_learned)).await;
    open_learned(&harness, cx).await;
    for answer in ["cancel", "ok"] {
        harness
            .until(cx, |window, _| enabled(window, "인공지능 삭제"))
            .await;
        harness.read(cx, |window, cx| click(window, "인공지능 삭제", cx));
        harness
            .until(cx, |window, _| window.try_find(answer).is_some())
            .await;
        harness.read(cx, |window, cx| {
            let message = window
                .find("confirm-message")
                .value()
                .unwrap_or_default()
                .to_owned();
            assert!(message.contains("다시 생기지 않습니다"), "{message}");
            window.click(answer, cx);
        });
        if answer == "cancel" {
            harness.until_dialog_closed(cx).await;
            harness.read(cx, |window, _| assert!(shown(window, LEARNED_CHIP)));
        }
    }
    harness
        .until(cx, |window, _| {
            !shown(window, LEARNED_CHIP) && !shown(window, "이름")
        })
        .await;
    assert!(!harness
        .core(async |app| app.personalization().snapshot().await)
        .interests
        .iter()
        .any(|interest| interest.origin == "learned"));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_learning_switch_turns_learning_off_and_on(cx: &mut TestAppContext) {
    let harness = personalization(cx, None).await;
    let switch = "행동으로 배우기";
    harness.read(cx, |window, _| {
        let node = window.find_by_label(switch);
        assert_eq!(node.role(), Some(Role::Switch));
        assert_eq!(node.checked(), Some(true));
    });
    for on in [false, true] {
        harness.read(cx, |window, cx| click_in(window, "page", switch, cx));
        harness
            .until(cx, |window, _| {
                window.find_by_label(switch).checked() == Some(on) && enabled(window, switch)
            })
            .await;
        assert_eq!(
            harness
                .core(async |app| app.personalization().snapshot().await)
                .learning_enabled,
            on
        );
    }
    harness.finish(cx).await;
}

/// Draws a frame and runs what waited for it.
fn next_frame(harness: &Harness, cx: &mut TestAppContext) {
    harness.read(cx, |window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
}

#[gpui_kit::test]
async fn typing_during_an_interest_save_keeps_the_new_draft(cx: &mut TestAppContext) {
    let harness = personalization(cx, None).await;
    let add = "관심사 추가";
    harness.read(cx, |window, cx| {
        click_in(window, "page", add, cx);
        window.input("네트워크", cx);
    });
    // An Enter in the frame of an edit commits an IME syllable instead.
    next_frame(&harness, cx);
    {
        // The save waits for this lock, so the typing below lands while it
        // runs.
        let _store = harness.app.store_for_test().lock().expect("profile store");
        harness.press(cx, "enter");
        cx.run_until_parked();
        harness.read(cx, |window, cx| window.input(" 보안", cx));
        cx.run_until_parked();
    }
    harness
        .until(cx, |window, _| {
            shown(window, "네트워크 관심 수정") && shown(window, SAVED)
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label(add).value(), Some("네트워크 보안"));
    });
    next_frame(&harness, cx);
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| shown(window, "네트워크 보안 관심 수정"))
        .await;
    harness.read(cx, |window, _| {
        assert!(window.find_by_label(add).value().is_none_or(str::is_empty));
    });
    assert_eq!(harness.app.calls_for_test(TestCall::SaveInterest), 2);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn profile_pickers_save_on_change_and_come_back_after_reopening(cx: &mut TestAppContext) {
    let harness = personalization(cx, None).await;
    harness.read(cx, |window, cx| {
        assert_eq!(window.find_by_label("학과").role(), Some(Role::ComboBox));
        assert_eq!(window.find_by_label("학과").value(), Some("선택 안 함"));
        assert_eq!(
            window.find_by_label("학업 단계").value(),
            Some("선택 안 함")
        );
        assert!(!shown(window, "프로필 저장"));
        assert!(!has_label_text(window, "대학교"));
        click_in(window, "page", "학과", cx);
    });
    harness.press(cx, "down");
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            window.find_by_label("학과").value() == Some("인문대학")
        })
        .await;
    harness.until(cx, |window, _| shown(window, SAVED)).await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        click_in(window, "page", "학업 단계", cx);
    });
    harness.press(cx, "up");
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            window.find_by_label("학업 단계").value() == Some("대학원")
        })
        .await;
    let profile = harness
        .core(async |app| app.personalization().snapshot().await)
        .profile;
    assert_eq!(profile.department, "인문대학");
    assert_eq!(profile.study_level, "대학원");
    assert_eq!(harness.app.calls_for_test(TestCall::SaveProfile), 2);
    // Leaving and reopening the pane shows the stored choices again.
    harness.read(cx, |window, cx| click(window, "일반", cx));
    harness.read(cx, |window, cx| click(window, "관심사", cx));
    harness
        .until(cx, |window, _| {
            shown(window, "학과")
                && window.find_by_label("학과").value() == Some("인문대학")
                && window.find_by_label("학업 단계").value() == Some("대학원")
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_custom_stored_profile_value_shows_as_its_own_choice(cx: &mut TestAppContext) {
    let seed = |store: &Store, _: &str| {
        store
            .personalization_save_profile(
                &rhythm_core::storage::personalization::PersonalizationProfile {
                    department: "컴퓨터공학과".into(),
                    study_level: "학부 5학년".into(),
                },
            )
            .map(drop)
    };
    let harness = personalization(cx, Some(&seed)).await;
    harness
        .until(cx, |window, _| {
            window.find_by_label("학과").value() == Some("컴퓨터공학과")
                && window.find_by_label("학업 단계").value() == Some("학부 5학년")
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_refused_profile_picker_change_shows_the_error_and_keeps_the_stored_value(
    cx: &mut TestAppContext,
) {
    let harness = personalization(cx, None).await;
    let refused = "관심사 데이터를 저장하지 못했습니다.";
    harness
        .app
        .fail_for_test(TestCall::SaveProfile, Some(refused));
    harness.read(cx, |window, cx| {
        click_in(window, "page", "학과", cx);
    });
    harness.press(cx, "down");
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            window.find_by_label("학과").value() == Some("선택 안 함")
                && window.try_find("personalization-error").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        let error = window.find("personalization-error");
        assert_eq!(error.role(), Some(Role::Alert));
        assert!(error.label().unwrap_or_default().contains(refused));
    });
    assert_eq!(harness.app.calls_for_test(TestCall::SaveProfile), 1);
    harness.finish(cx).await;
}

/// Opens 알림·백그라운드 with the OS authorization answered by `status`.
pub(super) async fn notifications(
    cx: &mut TestAppContext,
    status: Authorization,
    notices: &[&str],
    seed: Option<Seed<'_>>,
) -> Harness {
    let start = Start {
        extensions: &[extensions::NOTICES, extensions::PROACTIVE],
        notices,
        seed,
        ..Start::default()
    };
    let (profile, backend, commands) = test_profile(&start, true);
    backend.app.script_permission_for_test(status);
    let harness = Harness::open_unloaded(
        cx,
        Page::Settings(Pane::Notifications),
        profile,
        backend,
        commands,
    );
    harness.wait_for_snapshot(cx).await;
    harness
        .until(cx, |window, _| {
            window
                .try_find("quiet-hours")
                .is_some_and(|switch| switch.disabled() != Some(true))
        })
        .await;
    harness
}

#[cfg(target_os = "macos")]
const REQUEST: &str = "운영체제 알림 권한 요청";

#[cfg(target_os = "macos")]
#[gpui_kit::test]
async fn notification_permission_is_read_without_prompting(cx: &mut TestAppContext) {
    let harness = notifications(cx, Authorization::NotDetermined, &[], None).await;
    harness
        .until(cx, |window, _| {
            window.try_find("notifications-enabled").is_some()
                && has_label_text(window, "아직 결정되지 않음")
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(!shown(window, REQUEST));
        assert_ne!(window.find_by_label("알림 활성화").disabled(), Some(true));
    });
    assert!(
        harness
            .app
            .calls_for_test(TestCall::NotificationAuthorization)
            >= 1
    );
    assert_eq!(harness.app.calls_for_test(TestCall::NotificationRequest), 0);
    harness.finish(cx).await;
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
async fn unavailable_notification_permission_cannot_be_requested(cx: &mut TestAppContext) {
    let harness = notifications(cx, Authorization::Unavailable, &[], None).await;
    // Were the switch wrongly asking, the request would fail loudly here.
    harness.app.fail_for_test(
        TestCall::NotificationRequest,
        Some("테스트에서는 알림 권한을 요청하지 않습니다."),
    );
    harness
        .until(cx, |window, _| {
            window.try_find("notifications-enabled").is_some()
                && has_label_text(window, "이 환경에서 사용할 수 없음")
        })
        .await;
    harness.read(cx, |window, cx| {
        assert!(has_label_text(
            window,
            "이 환경에서는 권한을 확인할 수 없습니다."
        ));
        assert!(!shown(window, REQUEST));
        // macOS leaves the switch to the person.
        assert_ne!(window.find_by_label("알림 활성화").disabled(), Some(true));
        let target = window.find("notifications-enabled");
        click_on(window, &target, cx);
    });
    harness
        .until(cx, |window, _| {
            window.find("notifications-enabled").checked() == Some(true)
                && enabled(window, "알림 활성화")
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(has_label_text(window, "이 환경에서 사용할 수 없음"));
    });
    assert!(
        harness
            .app
            .calls_for_test(TestCall::NotificationAuthorization)
            >= 1
    );
    assert_eq!(harness.app.calls_for_test(TestCall::NotificationRequest), 0);
    harness.finish(cx).await;
}

/// Linux has no permission prompt: the row offers no request, and 알림 turns
/// on only while a notification server answers (#647).
#[cfg(target_os = "linux")]
async fn linux_permission_row(cx: &mut TestAppContext, status: Authorization, available: bool) {
    const UNREACHABLE: &str =
        "알림 서비스에 연결하지 못했습니다. 데스크톱의 알림 설정을 확인해 주세요.";
    let harness = notifications(cx, status, &[], None).await;
    harness
        .until(cx, |window, _| {
            window.try_find("notifications-enabled").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(!shown(window, "운영체제 알림 권한 요청"));
        assert!(!shown(window, "권한 요청 설명"));
        assert!(!shown(window, "알림 권한 상태 다시 확인"));
        assert!(has_label_text(
            window,
            if available {
                "허용됨"
            } else {
                "이 환경에서 사용할 수 없음"
            }
        ));
        assert_eq!(has_label_text(window, UNREACHABLE), !available);
        assert_eq!(
            window.find_by_label("알림 활성화").disabled() == Some(true),
            !available
        );
    });
    assert_eq!(harness.app.calls_for_test(TestCall::NotificationRequest), 0);
    harness.finish(cx).await;
}

#[cfg(target_os = "linux")]
#[gpui_kit::test]
async fn linux_with_a_notification_server_offers_no_permission_request(cx: &mut TestAppContext) {
    linux_permission_row(cx, Authorization::Authorized, true).await;
}

#[cfg(target_os = "linux")]
#[gpui_kit::test]
async fn linux_without_a_notification_server_keeps_notifications_off(cx: &mut TestAppContext) {
    linux_permission_row(cx, Authorization::Unavailable, false).await;
}

/// Opens 알림·백그라운드 with the OS authorization `before` and an explicit
/// request scripted to be answered by `after`. Nothing is asked yet.
#[cfg(target_os = "macos")]
async fn requesting(
    cx: &mut TestAppContext,
    before: Authorization,
    after: Authorization,
) -> Harness {
    let harness = notifications(cx, before, &[], None).await;
    harness.app.script_permission_request_for_test(after);
    harness
        .until(cx, |window, _| {
            window.try_find("notifications-enabled").is_some()
                && enabled(window, "알림 활성화")
                && window.find("notifications-enabled").checked() != Some(true)
        })
        .await;
    assert_eq!(harness.app.calls_for_test(TestCall::NotificationRequest), 0);
    harness
}

/// Presses 알림 on from the off state: one press saves the switch and, on
/// macOS while the permission is undecided, asks for the permission.
#[cfg(target_os = "macos")]
fn press_notifications_switch(harness: &Harness, cx: &mut TestAppContext) {
    harness.read(cx, |window, cx| {
        let target = window.find("notifications-enabled");
        click_on(window, &target, cx);
    });
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
async fn turning_notifications_on_asks_for_permission_once(cx: &mut TestAppContext) {
    let harness = requesting(cx, Authorization::NotDetermined, Authorization::Authorized).await;
    harness.read(cx, |window, _| {
        assert!(!shown(window, REQUEST));
        assert!(has_label_text(window, "아직 결정되지 않음"));
        assert!(!has_label_text(window, "허용됨"));
    });
    press_notifications_switch(&harness, cx);
    harness
        .until(cx, |window, _| {
            harness.app.calls_for_test(TestCall::NotificationRequest) == 1
                && has_label_text(window, "허용됨")
                && enabled(window, "알림 활성화")
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(!has_label_text(window, "아직 결정되지 않음"));
        assert!(!shown(window, REQUEST));
        assert!(shown(window, "알림 권한을 허용했습니다."));
    });
    assert!(
        harness
            .core(async |app| app.proactive().snapshot().await)
            .settings
            .notifications_enabled
    );
    assert_eq!(harness.app.calls_for_test(TestCall::NotificationRequest), 1);
    harness.finish(cx).await;
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
async fn a_refused_notification_save_asks_for_no_permission(cx: &mut TestAppContext) {
    let harness = requesting(cx, Authorization::NotDetermined, Authorization::Authorized).await;
    let refused = "백그라운드 설정을 저장하지 못했습니다.";
    harness
        .app
        .fail_for_test(TestCall::ProactiveSave, Some(refused));
    press_notifications_switch(&harness, cx);
    harness
        .until(cx, |window, _| proactive_error(window).is_some())
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            proactive_error(window),
            Some((Some(Role::Alert), refused.to_owned()))
        );
        assert!(!has_label_text(window, "허용됨"));
        assert!(has_label_text(window, "아직 결정되지 않음"));
        assert_ne!(window.find("notifications-enabled").checked(), Some(true));
    });
    assert_eq!(harness.app.calls_for_test(TestCall::ProactiveSave), 1);
    assert_eq!(harness.app.calls_for_test(TestCall::NotificationRequest), 0);
    harness.finish(cx).await;
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
async fn turning_notifications_on_while_denied_does_not_ask(cx: &mut TestAppContext) {
    let harness = requesting(cx, Authorization::Denied, Authorization::Denied).await;
    let denied = |window: &mut Window| {
        assert!(has_label_text(window, "거부됨"));
        assert!(has_label_text(
            window,
            "시스템 설정의 알림에서 Rhythm을 허용한 뒤 이 창으로 돌아와 주세요."
        ));
        assert!(!has_label_text(window, "허용됨"));
        assert!(!shown(window, REQUEST));
    };
    harness.read(cx, |window, _| denied(window));
    press_notifications_switch(&harness, cx);
    harness
        .until(cx, |window, _| {
            window.find("notifications-enabled").checked() == Some(true)
                && enabled(window, "알림 활성화")
        })
        .await;
    harness.read(cx, |window, _| denied(window));
    assert_eq!(harness.app.calls_for_test(TestCall::NotificationRequest), 0);
    harness.finish(cx).await;
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
async fn an_unavailable_request_answer_does_not_claim_permission(cx: &mut TestAppContext) {
    let harness = requesting(cx, Authorization::NotDetermined, Authorization::Unavailable).await;
    press_notifications_switch(&harness, cx);
    harness
        .until(cx, |window, _| {
            harness.app.calls_for_test(TestCall::NotificationRequest) == 1
                && has_label_text(window, "이 환경에서 사용할 수 없음")
                && enabled(window, "알림 활성화")
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(!has_label_text(window, "허용됨"));
        assert!(!shown(window, "알림 권한을 허용했습니다."));
        assert!(!shown(window, REQUEST));
    });
    assert_eq!(harness.app.calls_for_test(TestCall::NotificationRequest), 1);
    harness.finish(cx).await;
}

#[cfg(target_os = "macos")]
const WAITING: &str = "응답을 기다리는 중";

/// Makes the main window inactive, then active again.
#[cfg(target_os = "macos")]
fn refocus(harness: &Harness, cx: &mut TestAppContext) {
    gpui_kit::VisualTestContext::from_window(harness.window, cx).deactivate_window();
    harness.read(cx, |window, _| window.activate_window());
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
async fn an_unanswered_request_waits_and_shows_the_answer_when_the_window_is_active_again(
    cx: &mut TestAppContext,
) {
    let harness = waiting(cx).await;
    harness.read(cx, |window, _| {
        assert!(has_label_text(
            window,
            "시스템 창에서 알림 허용 여부를 선택하세요. 창이 보이지 않으면 다시 요청하세요."
        ));
        assert!(!has_label_text(window, "이 환경에서 사용할 수 없음"));
        assert!(!has_label_text(window, "아직 결정되지 않음"));
        // The prompt may be gone: another request works, and no refresh
        // button is needed because the window rereads on activation.
        assert_eq!(window.find_by_label(REQUEST).role(), Some(Role::Button));
        assert!(enabled(window, REQUEST));
        assert!(!shown(window, "알림 권한 상태 다시 확인"));
    });

    // A read that finds the permission still not determined keeps waiting.
    let reads = harness
        .app
        .calls_for_test(TestCall::NotificationAuthorization);
    refocus(&harness, cx);
    harness
        .until(cx, |window, _| {
            harness
                .app
                .calls_for_test(TestCall::NotificationAuthorization)
                == reads + 1
                && has_label_text(window, WAITING)
                && enabled(window, REQUEST)
        })
        .await;

    // The person answers in the system prompt, outside the window; coming
    // back reads the permission once, without another request.
    let reads = harness
        .app
        .calls_for_test(TestCall::NotificationAuthorization);
    harness
        .app
        .script_permission_for_test(Authorization::Authorized);
    refocus(&harness, cx);
    harness
        .until(cx, |window, _| has_label_text(window, "허용됨"))
        .await;
    harness.read(cx, |window, _| {
        assert!(!has_label_text(window, WAITING));
    });
    assert_eq!(
        harness
            .app
            .calls_for_test(TestCall::NotificationAuthorization),
        reads + 1
    );
    assert_eq!(harness.app.calls_for_test(TestCall::NotificationRequest), 1);
    harness.finish(cx).await;
}

/// Opens 알림·백그라운드 with the permission not determined and makes an
/// explicit request that macOS leaves unanswered, so the row waits.
#[cfg(target_os = "macos")]
async fn waiting(cx: &mut TestAppContext) -> Harness {
    let harness = notifications(cx, Authorization::NotDetermined, &[], None).await;
    harness.app.script_permission_request_pending_for_test();
    harness
        .until(cx, |window, _| {
            window.try_find("notifications-enabled").is_some() && enabled(window, "알림 활성화")
        })
        .await;
    press_notifications_switch(&harness, cx);
    harness
        .until(cx, |window, _| {
            harness.app.calls_for_test(TestCall::NotificationRequest) == 1
                && has_label_text(window, WAITING)
                && enabled(window, "알림 활성화")
        })
        .await;
    harness
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
async fn a_denied_read_ends_the_wait(cx: &mut TestAppContext) {
    let harness = waiting(cx).await;
    harness
        .app
        .script_permission_for_test(Authorization::Denied);
    refocus(&harness, cx);
    harness
        .until(cx, |window, _| has_label_text(window, "거부됨"))
        .await;
    harness.read(cx, |window, _| {
        assert!(!has_label_text(window, WAITING));
        assert!(!shown(window, REQUEST));
    });
    harness.finish(cx).await;
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
async fn a_failed_request_ends_the_wait(cx: &mut TestAppContext) {
    let harness = waiting(cx).await;
    let refused = "알림 권한을 요청하지 못했습니다.";
    harness
        .app
        .fail_for_test(TestCall::NotificationRequest, Some(refused));
    harness.read(cx, |window, cx| click_in(window, "page", REQUEST, cx));
    harness
        .until(cx, |window, _| proactive_error(window).is_some())
        .await;
    harness.read(cx, |window, _| {
        assert!(!has_label_text(window, WAITING));
        assert!(has_label_text(window, "이 환경에서 사용할 수 없음"));
        assert!(!shown(window, REQUEST));
    });
    harness.finish(cx).await;
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
async fn activation_during_a_request_reads_nothing(cx: &mut TestAppContext) {
    let harness = requesting(cx, Authorization::NotDetermined, Authorization::Authorized).await;
    let pane = notifications_pane(&harness, cx);
    let reads = harness
        .app
        .calls_for_test(TestCall::NotificationAuthorization);
    // The press starts the request; the window becomes active while it runs.
    // The test platform delivers activation later, so the pane is told
    // directly, in the same update as the press.
    harness.read(cx, |window, cx| {
        let target = window.find("notifications-enabled");
        click_on(window, &target, cx);
        pane.update(cx, |pane, cx| pane.window_activated(cx));
    });
    harness
        .until(cx, |window, _| {
            harness.app.calls_for_test(TestCall::NotificationRequest) == 1
                && has_label_text(window, "허용됨")
                && enabled(window, "알림 활성화")
        })
        .await;
    assert_eq!(harness.app.calls_for_test(TestCall::NotificationRequest), 1);
    assert_eq!(
        harness
            .app
            .calls_for_test(TestCall::NotificationAuthorization),
        reads
    );
    harness.finish(cx).await;
}

/// The open notifications part of 알림·백그라운드.
#[cfg(target_os = "macos")]
fn notifications_pane(
    harness: &Harness,
    cx: &mut TestAppContext,
) -> gpui_kit::Entity<crate::settings::proactive::ProactivePane> {
    cx.update(|cx| {
        harness
            .view
            .upgrade()
            .and_then(|view| view.read(cx).notifications_pane_for_test())
    })
    .expect("the notifications part is open")
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
async fn an_activation_read_overtaken_by_a_request_is_dropped(cx: &mut TestAppContext) {
    let harness = requesting(cx, Authorization::NotDetermined, Authorization::Authorized).await;
    let pane = notifications_pane(&harness, cx);
    // A read starts, then the request answers before the read does.
    let read = cx.update(|cx| pane.update(cx, |pane, _| pane.start_activation_read_for_test()));
    press_notifications_switch(&harness, cx);
    harness
        .until(cx, |window, _| {
            harness.app.calls_for_test(TestCall::NotificationRequest) == 1
                && has_label_text(window, "허용됨")
        })
        .await;
    cx.update(|cx| {
        pane.update(cx, |pane, cx| {
            pane.activation_read_for_test(read, Some(Authorization::NotDetermined), cx)
        })
    });
    harness.read(cx, |window, _| {
        assert!(has_label_text(window, "허용됨"));
        assert!(!has_label_text(window, "아직 결정되지 않음"));
    });
    harness.finish(cx).await;
}

fn proactive_error(window: &mut Window) -> Option<(Option<Role>, String)> {
    window
        .find_all_by_role(Role::Alert)
        .into_iter()
        .find(|node| {
            node.path()
                .iter()
                .any(|id| format!("{id:?}").contains("proactive-error"))
        })
        .map(|node| (node.role(), node.label().unwrap_or_default().to_owned()))
}

#[gpui_kit::test]
async fn a_failed_proactive_save_keeps_the_stored_value_and_shows_why(cx: &mut TestAppContext) {
    let harness = notifications(cx, Authorization::Unavailable, &[], None).await;
    let refused = "백그라운드 설정을 저장하지 못했습니다.";
    let before = harness.read(cx, |window, _| window.find("quiet-hours").checked());
    harness
        .app
        .fail_for_test(TestCall::ProactiveSave, Some(refused));
    harness.read(cx, |window, cx| {
        let target = window.find("quiet-hours");
        click_on(window, &target, cx);
    });
    harness
        .until(cx, |window, _| {
            proactive_error(window).is_some() && window.find("quiet-hours").disabled() != Some(true)
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            proactive_error(window),
            Some((Some(Role::Alert), refused.to_owned()))
        );
        assert_eq!(window.find("quiet-hours").checked(), before);
    });
    assert_eq!(harness.app.calls_for_test(TestCall::ProactiveSave), 1);
    harness.finish(cx).await;
}

/// One delivered notification for notice 0, so 알림 기록 has a row.
pub(super) fn seed_history(store: &Store, board: &str) -> Result<(), String> {
    let id = store
        .document_id(board, "ui-test-0")?
        .ok_or("the seeded notice")?;
    let revision = store.document(id, None)?.revision_id;
    let ProactiveClaim::Claimed { event_id, .. } =
        store.proactive_claim_event(&ProactiveEventKey {
            document_id: id,
            revision_id: revision,
            event_type: ProactiveEventKind::New,
        })?
    else {
        return Err("a new notification event".into());
    };
    let event = store.proactive_claim_due_event(event_id)?;
    store
        .proactive_mark_delivered(event.id, event.attempt_count)
        .map(drop)
}

/// A delivered notification for the first notice and a suppressed one for
/// the second, so 알림 기록 has both kinds of row.
fn seed_suppressed_history(store: &Store, board: &str) -> Result<(), String> {
    seed_history(store, board)?;
    let id = store
        .document_id(board, "ui-test-1")?
        .ok_or("the second seeded notice")?;
    let revision = store.document(id, None)?.revision_id;
    let ProactiveClaim::Claimed { event_id, .. } =
        store.proactive_claim_event(&ProactiveEventKey {
            document_id: id,
            revision_id: revision,
            event_type: ProactiveEventKind::New,
        })?
    else {
        return Err("a new notification event".into());
    };
    let event = store.proactive_claim_due_event(event_id)?;
    store
        .proactive_suppress_event(
            event.id,
            Some(event.attempt_count),
            Some("관심 주제 '장학금' 일치, 최근 공지"),
        )
        .map(drop)
}

#[gpui_kit::test]
async fn suppressed_history_rows_wait_behind_the_disclosure(cx: &mut TestAppContext) {
    const SENT: &str = "알림 받은 공지";
    const SUPPRESSED: &str = "알리지 않은 공지";
    let harness = notifications(
        cx,
        Authorization::Unavailable,
        &[SENT, SUPPRESSED],
        Some(&seed_suppressed_history),
    )
    .await;
    let sent_open = format!("{SENT} 공지 열기");
    let suppressed_open = format!("{SUPPRESSED} 공지 열기");
    harness
        .until(cx, |window, _| shown(window, &sent_open))
        .await;
    harness.read(cx, |window, _| {
        assert!(!shown(window, &suppressed_open));
        assert!(shown(window, "알리지 않은 공지도 보기"));
        assert!(!window.find_all_by_role(Role::Label).iter().any(|node| node
            .value()
            .is_some_and(|value| value.contains("알리지 않음 · 알림 기준보다 낮음"))));
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        click_in(window, "page", "알리지 않은 공지도 보기", cx);
    });
    harness
        .until(cx, |window, _| shown(window, &suppressed_open))
        .await;
    harness.read(cx, |window, _| {
        assert!(shown(window, &sent_open));
        assert!(window
            .find_all_by_role(Role::Label)
            .iter()
            .any(|node| node.value().is_some_and(|value| {
                value.starts_with("새 공지 · 알리지 않음 · 알림 기준보다 낮음 · ")
            })));
    });
    harness.finish(cx).await;
}

/// The lifecycle switch (창을 닫아도 계속 실행)
/// is not here: its switch needs a tray, which the test platform lacks, so
/// it stays disabled. Its failure goes through the same `fail` as a save.
#[gpui_kit::test]
async fn a_failed_history_clear_keeps_the_history_and_shows_why(cx: &mut TestAppContext) {
    const NOTICE: &str = "알림 받은 공지";
    let harness = notifications(
        cx,
        Authorization::Unavailable,
        &[NOTICE],
        Some(&seed_history),
    )
    .await;
    let open = format!("{NOTICE} 공지 열기");
    harness.until(cx, |window, _| shown(window, &open)).await;
    let refused = "알림 기록을 비우지 못했습니다.";
    harness
        .app
        .fail_for_test(TestCall::ProactiveClearHistory, Some(refused));
    harness.read(cx, |window, cx| {
        click_in(window, "page", "알림 기록 비우기", cx)
    });
    harness
        .until(cx, |window, _| window.try_find("ok").is_some())
        .await;
    harness.read(cx, |window, cx| window.click("ok", cx));
    harness.until_dialog_closed(cx).await;
    harness
        .until(cx, |window, _| {
            window
                .find_all_by_role(Role::Alert)
                .iter()
                .any(|node| node.label() == Some(refused))
        })
        .await;
    harness.read(cx, |window, _| assert!(shown(window, &open)));
    assert_eq!(
        harness.app.calls_for_test(TestCall::ProactiveClearHistory),
        1
    );
    harness.finish(cx).await;
}

async fn ai_settings(cx: &mut TestAppContext) -> Harness {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Ai),
            extensions: &[extensions::NOTICES, extensions::AI],
            notices: &["받은 공지"],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| enabled(window, "분류 모델 설치"))
        .await;
    harness
}

#[gpui_kit::test]
async fn a_failed_model_installation_leaves_retry_and_the_archive(cx: &mut TestAppContext) {
    let harness = ai_settings(cx).await;
    let refused = "모델 내려받기에 실패했습니다. 연결을 확인하고 이어받아 주세요.";
    // Also keeps every attempt here from reaching the network.
    harness
        .app
        .fail_for_test(TestCall::AiInstall, Some(refused));
    for attempt in 1..=2 {
        harness.read(cx, |window, cx| {
            click_in(window, "page", "분류 모델 설치", cx)
        });
        harness
            .until(cx, |window, _| {
                window.try_find("ai-error").is_some() && enabled(window, "분류 모델 설치")
            })
            .await;
        harness.read(cx, |window, _| {
            assert_eq!(
                alert_of(window, "ai-error"),
                Some((Some(Role::Alert), refused.to_owned()))
            );
        });
        assert_eq!(harness.app.calls_for_test(TestCall::AiInstall), attempt);
    }
    harness.read(cx, |window, cx| open_page(window, "받은 소식", cx));
    harness
        .until(cx, |window, _| row_titles(window) == ["받은 공지"])
        .await;
    harness.finish(cx).await;
}

/// A classification model recorded as installed; nothing loads it, since a
/// view test never starts the classifier.
fn seed_installed_model(store: &Store, _: &str) -> Result<(), String> {
    store.ai_upsert_model(&AiModel {
        id: "test-embedding".into(),
        catalog_id: None,
        name: "시험용 분류 모델".into(),
        ownership: "managed".into(),
        kind: "embedding".into(),
        path: "models/test-embedding.gguf".into(),
        storage_directory: None,
        sha256: Some("0".repeat(64)),
        expected_sha256: None,
        expected_bytes: None,
        bytes: 1,
        source_revision: None,
        source_filename: None,
        status: "installed".into(),
        downloaded_bytes: 0,
        resume_etag: None,
        error: None,
        created_at: String::new(),
        updated_at: String::new(),
    })
}

#[gpui_kit::test]
async fn the_auto_classification_hint_is_named_after_its_row(cx: &mut TestAppContext) {
    let auto = "새 공지 자동 분류";
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Ai),
            extensions: &[extensions::NOTICES, extensions::AI],
            seed: Some(&seed_installed_model),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| shown(window, "새 공지 자동 분류 설명"))
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            window.find_by_label("새 공지 자동 분류 설명").role(),
            Some(Role::Button)
        );
        assert!(!shown(window, "자동 분류 설명"));
        assert_eq!(window.find_by_label(auto).role(), Some(Role::Switch));
        assert!(has_label_text(window, auto));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_ai_pane_uses_one_model_row_and_keeps_provenance_in_its_hint(cx: &mut TestAppContext) {
    let harness = ai_settings(cx).await;
    harness.read(cx, |window, _| {
        assert!(has_label_text(window, "분류 모델"));
        assert!(shown(window, "분류 모델 설명"));
        assert!(shown(window, "공지 분류 설명"));
        // The state line carries the download size; the model's name is in
        // the ⓘ instead of the row title.
        assert!(window
            .find_all_by_role(Role::Label)
            .iter()
            .any(|node| node
                .value()
                .is_some_and(|value| value.starts_with("설치하지 않음 · 내려받기 "))));
        assert!(!has_label_text(window, "Qwen3-Embedding 0.6B"));
        assert!(!has_label_text(
            window,
            "AI 요약과 원격 AI는 더 이상 제공하지 않습니다. 원격 분류를 쓰던 경우 분류 모델을 설치하세요."
        ));
        assert!(!has_label_text(window, "이 기기"));
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        click_in(window, "page", "분류 모델 설명", cx);
    });
    harness
        .until(cx, |window, _| window.try_find("hint-text").is_some())
        .await;
    harness.read(cx, |window, _| {
        let note = window.find("hint-text");
        let text = note.label().unwrap_or_default();
        assert!(text.contains("Qwen/Qwen3-Embedding-0.6B-GGUF"), "{text}");
        assert!(text.contains("Apache-2.0"), "{text}");
        assert!(text.contains("메모리 약"), "{text}");
    });
    harness.finish(cx).await;
}

async fn data_settings(cx: &mut TestAppContext) -> Harness {
    Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Data),
            ..Start::default()
        },
    )
    .await
}

#[gpui_kit::test]
async fn a_failed_restore_releases_the_operation(cx: &mut TestAppContext) {
    let harness = data_settings(cx).await;
    let backup = harness
        .app
        .data_root()
        .with_file_name("view-test.rhythm-backup");
    harness.core(async |app| {
        app.backup()
            .create(backup.clone(), "view-test-create".into())
            .await
            .map(drop)
    });
    harness
        .until(cx, |window, _| enabled(window, "백업 파일 선택"))
        .await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "백업 파일 선택", cx)
    });
    settle(cx, "the file panel did not open", |cx| {
        cx.did_prompt_for_paths()
    })
    .await;
    let chosen = backup.clone();
    cx.simulate_path_prompt_response(move |_| Some(vec![chosen]));
    let restore = "이 백업으로 복원";
    harness
        .until(cx, |window, _| enabled(window, restore))
        .await;
    // The preview row keeps only the contents and date; the dialog carries
    // the restore caveat (#742 B20).
    harness.read(cx, |window, _| {
        assert!(!shown(
            window,
            "모델 파일은 포함되지 않습니다. 복원하면 Rhythm이 종료되며, 직접 다시 열어야 복원이 끝납니다."
        ));
    });
    harness.app.fail_for_test(
        TestCall::BackupRestore,
        Some("백업 데이터를 복원하지 못했습니다."),
    );
    harness.read(cx, |window, cx| click_in(window, "page", restore, cx));
    harness
        .until(cx, |window, _| window.try_find("ok").is_some())
        .await;
    harness.read(cx, |window, cx| window.click("ok", cx));
    harness.until_dialog_closed(cx).await;
    harness
        .until(cx, |_, _| {
            harness.app.calls_for_test(TestCall::BackupRestore) == 1
        })
        .await;
    // The operation ends: no busy line, and every control works again.
    harness
        .until(cx, |window, _| {
            window.try_find("backup-busy").is_none()
                && enabled(window, restore)
                && enabled(window, "백업 파일 선택")
                && enabled(window, "백업 파일 저장")
        })
        .await;
    // The failure stays on screen and is announced.
    harness.read(cx, |window, _| {
        assert_eq!(
            alert_of(window, "backup-error"),
            Some((
                Some(Role::Alert),
                "백업 데이터를 복원하지 못했습니다.".to_owned()
            ))
        );
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn an_unavailable_restore_keeps_backup_creation(cx: &mut TestAppContext) {
    let start = Start::default();
    let (profile, backend, commands) = test_profile(&start, true);
    backend.app.fail_for_test(
        TestCall::RestoreSupport,
        Some("이 저장소는 복원을 지원하지 않습니다."),
    );
    let harness =
        Harness::open_unloaded(cx, Page::Settings(Pane::Data), profile, backend, commands);
    harness.wait_for_snapshot(cx).await;
    harness
        .until(cx, |window, _| shown(window, crate::states::RETRY))
        .await;
    harness.read(cx, |window, cx| {
        assert!(has_label_text(
            window,
            "복원할 수 없습니다. 이 저장소는 복원을 지원하지 않습니다."
        ));
        assert_eq!(
            window.find_by_label("백업 파일 선택").disabled(),
            Some(true)
        );
        assert!(enabled(window, "백업 파일 저장"));
        click_in(window, "page", "백업 파일 선택", cx);
    });
    cx.run_until_parked();
    assert!(
        !cx.did_prompt_for_paths(),
        "no backup is chosen or inspected"
    );
    // 다시 시도 asks core again.
    harness.read(cx, |window, cx| {
        click_in(window, "page", crate::states::RETRY, cx)
    });
    harness
        .until(cx, |_, _| {
            harness.app.calls_for_test(TestCall::RestoreSupport) == 2
        })
        .await;
    harness.finish(cx).await;
}

/// Counts the calls setup itself makes: a source job, a feed sync, a model
/// download (the network work) and the 알림 기록 read (local, but the
/// compact step must not make it). Core's background loops (feed sync,
/// classifier, scheduler) start only in `App::start`, which view tests never
/// call, so they are outside what this test sees.
#[gpui_kit::test]
async fn a_fresh_setup_walkthrough_starts_no_network_work(cx: &mut TestAppContext) {
    let harness = Harness::open_first_run(cx).await;
    let quiet = |harness: &Harness| {
        for call in [
            TestCall::ArchiveStart,
            TestCall::FeedSync,
            TestCall::AiInstall,
            TestCall::ProactiveHistory,
        ] {
            assert_eq!(harness.app.calls_for_test(call), 0, "{call:?}");
        }
    };
    harness.until(cx, |window, _| shown(window, "다음")).await;
    harness.read(cx, |window, cx| click_in(window, "setup-flow", "다음", cx));
    harness
        .until(cx, |window, _| enabled(window, "서강대학교 공지 사용 설정"))
        .await;
    for feature in [
        "서강대학교 공지",
        "나를 위한 소식",
        "AI 분류",
        "알림·백그라운드",
    ] {
        let label = format!("{feature} 사용 설정");
        harness.read(cx, |window, cx| click_in(window, "setup-flow", &label, cx));
        harness
            .until(cx, |window, _| {
                window.find_by_label(&label).checked() == Some(true) && enabled(window, &label)
            })
            .await;
    }
    for heading in [
        "받아 볼 게시판",
        "관심사",
        "AI 분류",
        "백그라운드 실행",
        "알림",
        "준비가 끝났습니다",
    ] {
        harness.read(cx, |window, cx| click_in(window, "setup-flow", "다음", cx));
        harness
            .until(cx, |window, _| {
                window
                    .try_find("setup-title")
                    .is_some_and(|title| title.label() == Some(heading))
            })
            .await;
        quiet(&harness);
        assert_eq!(harness.app.calls_for_test(TestCall::CompleteOnboarding), 0);
    }
    harness.read(cx, |window, cx| {
        click_in(window, "setup-flow", "시작하기", cx)
    });
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("오늘"))
        .await;
    quiet(&harness);
    assert_eq!(harness.app.calls_for_test(TestCall::CompleteOnboarding), 1);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_failed_setup_finish_reads_in_korean(cx: &mut TestAppContext) {
    let harness = Harness::open_first_run(cx).await;
    harness.app.fail_for_test(
        TestCall::CompleteOnboarding,
        Some("database or disk is full"),
    );
    harness
        .until(cx, |window, _| enabled(window, "나중에 설정하기"))
        .await;
    harness.read(cx, |window, cx| {
        click_in(window, "setup-flow", "나중에 설정하기", cx)
    });
    harness
        .until(cx, |window, _| window.try_find("setup-error").is_some())
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            window.find("setup-error").label(),
            Some("저장 공간이 부족합니다. 공간을 확보한 뒤 다시 시도해 주세요.")
        );
    });
    harness.finish(cx).await;
}
