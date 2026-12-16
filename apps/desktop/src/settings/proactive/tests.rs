// Not `super::*`, which brings GPUI's `test` attribute.
use super::model::{
    availability_detail, confirm_failed, delivers, history_label, local_timestamp_in, login_detail,
    merged, notifications_locked, outcome_label, row_activation, scheduler_error,
    scheduler_line_in, status, status_detail, status_label, tray_name, Sender, Status, INTERVALS,
    SENSITIVITIES,
};
use crate::clock::ClockFormat;
use jiff::tz::{Offset, TimeZone};
use rhythm_core::{
    notification::permission::Authorization,
    storage::proactive::{
        NotificationSensitivity, ProactiveEvent, ProactiveEventKind, ProactiveEventState,
        ProactiveHistoryItem, ProactiveSchedulerStatus, ProactiveSettings, QuietHours,
        SchedulerOutcome,
    },
};

const ALL: [Authorization; 7] = [
    Authorization::NotDetermined,
    Authorization::Denied,
    Authorization::Authorized,
    Authorization::Provisional,
    Authorization::Ephemeral,
    Authorization::Unknown,
    Authorization::Unavailable,
];

#[test]
fn authorization_maps_to_its_states_and_labels() {
    let labels =
        |windows| ALL.map(|authorization| status_label(status(Some(authorization)), windows));
    assert_eq!(
        labels(false),
        [
            "아직 결정되지 않음",
            "거부됨",
            "허용됨",
            "허용됨",
            "허용됨",
            "확인할 수 없음",
            "이 환경에서 사용할 수 없음"
        ]
    );
    assert_eq!(labels(true)[0], "연결 확인 필요");
    assert_eq!(labels(true)[1..], labels(false)[1..]);
    // A failed read is unavailable.
    assert_eq!(status(None), Status::Unavailable);
}

#[test]
fn each_state_says_what_to_do() {
    assert_eq!(
        status_detail(Status::Denied, false),
        Some("시스템 설정의 알림에서 Rhythm을 허용한 뒤 다시 확인을 눌러 주세요.")
    );
    assert_eq!(
        status_detail(Status::Denied, true),
        Some("Windows 설정 → 시스템 → 알림에서 Rhythm을 허용한 뒤 다시 확인을 눌러 주세요.")
    );
    assert_eq!(
        status_detail(Status::Unavailable, false),
        Some("이 환경에서는 권한을 확인할 수 없습니다.")
    );
    assert_eq!(
        status_detail(Status::Unavailable, true),
        Some("Windows 알림 상태를 확인할 수 없습니다. Windows 알림 설정을 확인해 주세요.")
    );
    for windows in [false, true] {
        assert_eq!(
            status_detail(Status::Unknown, windows),
            Some("운영체제가 상태를 알려 주지 않았습니다.")
        );
        assert_eq!(status_detail(Status::Granted, windows), None);
        assert_eq!(status_detail(Status::NotDetermined, windows), None);
        assert_eq!(status_label(Status::Waiting, windows), "응답을 기다리는 중");
        assert_eq!(
            status_detail(Status::Waiting, windows),
            Some("시스템 창에서 알림 허용 여부를 선택하세요. 창이 보이지 않으면 다시 요청하세요.")
        );
    }
}

#[test]
fn notifications_are_unavailable_unless_the_os_delivers() {
    for authorization in [
        Authorization::Authorized,
        Authorization::Provisional,
        Authorization::Ephemeral,
    ] {
        assert_eq!(delivers(Some(authorization)), Some(true));
    }
    for authorization in [
        Authorization::NotDetermined,
        Authorization::Denied,
        Authorization::Unknown,
        Authorization::Unavailable,
    ] {
        assert_eq!(delivers(Some(authorization)), Some(false));
    }
    assert_eq!(delivers(None), None);
    for sender in [Sender::MacOs, Sender::Windows, Sender::Linux] {
        assert_eq!(availability_detail(Some(true), sender), None);
        assert_eq!(
            availability_detail(None, sender),
            Some("알림 사용 가능 여부를 확인하지 못했습니다.")
        );
    }
    assert_eq!(
        availability_detail(Some(false), Sender::MacOs),
        Some("운영체제의 알림 설정에서 Rhythm 알림을 허용해 주세요.")
    );
    assert_eq!(
        availability_detail(Some(false), Sender::Windows),
        Some("Windows 알림 설정과 앱 설치 상태를 확인해 주세요.")
    );
    assert_eq!(
        availability_detail(Some(false), Sender::Linux),
        Some("알림 서비스에 연결하지 못했습니다. 데스크톱의 알림 설정을 확인해 주세요.")
    );
}

#[test]
fn off_macos_notifications_turn_on_only_when_available_and_authorized() {
    for (delivers, status) in [
        (None, Status::Granted),
        (Some(false), Status::Granted),
        (Some(true), Status::NotDetermined),
        // A failed request marks the status unavailable and keeps the
        // availability already read.
        (Some(true), Status::Unavailable),
        (Some(false), Status::Denied),
    ] {
        for sender in [Sender::Windows, Sender::Linux] {
            assert!(notifications_locked(sender, false, delivers, status));
            // Turning them off always works.
            assert!(!notifications_locked(sender, true, delivers, status));
        }
        // macOS never locks.
        assert!(!notifications_locked(
            Sender::MacOs,
            false,
            delivers,
            status
        ));
    }
    for sender in [Sender::Windows, Sender::Linux] {
        assert!(!notifications_locked(
            sender,
            false,
            Some(true),
            Status::Granted
        ));
    }
}

#[test]
fn a_failed_confirmation_says_nothing_was_cleared() {
    assert_eq!(
        confirm_failed("channel closed"),
        "작업을 완료하지 못했습니다. 다시 시도해 주세요. 확인 창을 열지 못해 기록을 비우지 않았습니다."
    );
}

fn item(event_type: ProactiveEventKind, state: ProactiveEventState) -> ProactiveHistoryItem {
    ProactiveHistoryItem {
        event: ProactiveEvent {
            id: 41,
            document_id: 7,
            revision_id: 9,
            event_type,
            state,
            attempt_count: 2,
            claimed_at: None,
            last_attempt_at: None,
            deferred_until: None,
            delivered_at: None,
            error: None,
            reason: None,
            created_at: "2026-01-01T12:05:00.000Z".into(),
            updated_at: String::new(),
        },
        title: "장학 공지".into(),
        category: None,
        source_id: "main".into(),
    }
}

#[test]
fn history_rows_name_the_event_and_its_state() {
    use ProactiveEventState::*;
    let states = [
        (Pending, "대기 중"),
        (Claimed, "처리 중"),
        (Attempted, "보냄 · 표시 여부 모름"),
        (Deferred, "나중에 보냄"),
        (Delivered, "알림을 열었음"),
        (Suppressed, "조건에 맞지 않음"),
        (Failed, "실패"),
    ];
    for (state, label) in states {
        assert_eq!(
            history_label(&item(ProactiveEventKind::New, state)),
            format!("새 공지 · {label}")
        );
    }
    assert_eq!(
        history_label(&item(ProactiveEventKind::Revision, Delivered)),
        "수정된 공지 · 알림을 열었음"
    );
}

#[test]
fn outcomes_read_in_korean() {
    use SchedulerOutcome::*;
    assert_eq!(
        [Success, Partial, Skipped, Failure, Cancelled].map(outcome_label),
        ["완료", "일부 완료", "건너뜀", "실패", "중단"]
    );
}

#[test]
fn timestamps_follow_the_clock_setting_in_the_local_zone() {
    let seoul = TimeZone::fixed(Offset::constant(9));
    let at = Some("2026-01-01T12:05:00.000Z");
    assert_eq!(
        local_timestamp_in(at, "기록 없음", ClockFormat::Twelve, &seoul),
        "26. 01. 01. 오후 9:05"
    );
    assert_eq!(
        local_timestamp_in(at, "기록 없음", ClockFormat::TwentyFour, &seoul),
        "26. 01. 01. 21:05"
    );
    let midnight = Some("2026-01-01T15:05:00.000Z");
    assert_eq!(
        local_timestamp_in(midnight, "기록 없음", ClockFormat::Twelve, &seoul),
        "26. 01. 02. 오전 12:05"
    );
    assert_eq!(
        local_timestamp_in(midnight, "기록 없음", ClockFormat::TwentyFour, &seoul),
        "26. 01. 02. 00:05"
    );
    for fallback in ["기록 없음", "없음", "예약 없음"] {
        assert_eq!(
            local_timestamp_in(None, fallback, ClockFormat::Twelve, &seoul),
            fallback
        );
    }
    assert_eq!(
        local_timestamp_in(Some("어제"), "없음", ClockFormat::Twelve, &seoul),
        "어제"
    );
}

fn scheduler() -> ProactiveSchedulerStatus {
    ProactiveSchedulerStatus {
        enabled: true,
        paused: false,
        interval_minutes: 0,
        retry_minutes: 15,
        notifications_enabled: false,
        notification_sensitivity: NotificationSensitivity::Important,
        quiet_hours: QuietHours::default(),
        pending_events: 3,
        due_tasks: 0,
        next_task_at: None,
        last_run_at: None,
        last_outcome: None,
        last_error: None,
        consecutive_failures: 0,
    }
}

#[test]
fn the_scheduler_line_says_its_state_runs_and_waiting_notices() {
    let utc = TimeZone::UTC;
    let mut status = scheduler();
    assert_eq!(
        scheduler_line_in(&status, ClockFormat::TwentyFour, &utc),
        "사용 중 · 최근 실행 없음 · 다음 확인 예약 없음 · 대기 중인 알림 3개"
    );
    status.last_run_at = Some("2026-03-04T05:06:00.000Z".into());
    status.last_outcome = Some(SchedulerOutcome::Partial);
    status.next_task_at = Some("2026-03-04T05:36:00.000Z".into());
    assert_eq!(
        scheduler_line_in(&status, ClockFormat::TwentyFour, &utc),
        "사용 중 · 최근 실행 26. 03. 04. 05:06 (일부 완료) · 다음 확인 26. 03. 04. 05:36 · 대기 중인 알림 3개"
    );
    status.paused = true;
    assert!(scheduler_line_in(&status, ClockFormat::Twelve, &utc).starts_with("일시 중지 · "));
    status.paused = false;
    status.enabled = false;
    assert!(scheduler_line_in(&status, ClockFormat::Twelve, &utc).starts_with("꺼짐 · "));
    assert_eq!(scheduler_error(&status), None);
    status.last_error = Some("사이버캠퍼스에 연결하지 못했습니다.".into());
    assert_eq!(
        scheduler_error(&status).as_deref(),
        Some("최근 오류: 사이버캠퍼스에 연결하지 못했습니다. · 다음 확인 때 다시 시도합니다.")
    );
}

#[test]
fn the_choices_are_the_stored_options() {
    assert_eq!(
        INTERVALS.map(|(minutes, _)| minutes),
        [0, 15, 30, 60, 120, 240, 720]
    );
    assert_eq!(
        INTERVALS.map(|(_, label)| label),
        [
            "전원 모드 기본값",
            "15분",
            "30분",
            "1시간",
            "2시간",
            "4시간",
            "12시간"
        ]
    );
    assert_eq!(
        SENSITIVITIES,
        [
            (NotificationSensitivity::Important, "중요한 공지만"),
            (NotificationSensitivity::Interested, "관심사에 맞는 공지"),
            (NotificationSensitivity::All, "모든 새 공지와 변경"),
        ]
    );
}

#[test]
fn a_save_patches_fresh_settings_and_keeps_the_login_item_preference() {
    let fresh = ProactiveSettings {
        notifications_enabled: true,
        launch_at_login: false,
        scheduler_paused: true,
        ..ProactiveSettings::default()
    };
    let saved = merged(
        fresh.clone(),
        |settings| {
            settings.scheduler_enabled = true;
            settings.scheduler_paused = false;
        },
        Some(true),
    );
    // The other part's change, read fresh, stays.
    assert!(saved.notifications_enabled);
    assert!(saved.scheduler_enabled);
    assert!(!saved.scheduler_paused);
    assert!(saved.launch_at_login);
    // Without a lifecycle status the fresh value stays.
    assert!(!merged(fresh, |_| {}, None).launch_at_login);
}

#[test]
fn a_history_row_opens_as_a_one_notice_click() {
    let activation = row_activation(&item(
        ProactiveEventKind::New,
        ProactiveEventState::Attempted,
    ));
    assert_eq!(activation.event_id, 41);
    assert_eq!(activation.document_id, 7);
    assert_eq!(activation.revision_id, 9);
    assert_eq!(activation.attempt_count, 2);
    assert_eq!(activation.event_ids, [41]);
    assert_eq!(activation.event_attempts, [(41, 2)]);
    assert!(matches!(
        crate::nav::Route::of(&rhythm_core::shell::Event::NoticeClicked(activation)),
        Some(crate::nav::Route::Notice(_))
    ));
}

#[test]
fn lifecycle_details_appear_only_when_something_is_off() {
    assert_eq!(
        login_detail(None, false),
        Some("운영체제의 등록 상태를 확인할 수 없습니다.")
    );
    assert_eq!(
        login_detail(Some(true), false),
        Some("저장된 설정과 운영체제의 등록 상태가 다릅니다.")
    );
    assert_eq!(login_detail(Some(true), true), None);
    assert_eq!(login_detail(Some(false), false), None);
    assert_eq!(tray_name(true), "알림 영역 아이콘");
    assert_eq!(tray_name(false), "메뉴 막대 아이콘");
}
