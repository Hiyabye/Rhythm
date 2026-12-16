//! What the pane says and decides without drawing: its texts and options,
//! the OS permission's states, 알림 기록's rows, the scheduler line and the
//! lifecycle details.

use crate::{
    clock::{self, ClockFormat},
    reader::archive_error,
};
use gpui_kit::*;
use jiff::tz::TimeZone;
use rhythm_core::{
    notification::permission::Authorization,
    proactive::NotificationActivation,
    storage::proactive::{
        NotificationSensitivity, ProactiveEventKind, ProactiveEventState, ProactiveHistoryItem,
        ProactiveSchedulerStatus, ProactiveSettings, SchedulerOutcome,
    },
};

pub(super) const LIFECYCLE_SAVED: &str = "시작과 종료 설정을 저장했습니다.";
pub(super) const PERMISSION_GRANTED: &str = "알림 권한을 허용했습니다.";
pub(super) const TEST_SENT: &str =
    "Windows에 시험 알림을 보냈습니다. 화면에 표시됐는지는 알 수 없습니다.";
pub(super) const TEST_NOT_SENT: &str =
    "시험 알림을 요청하지 못했습니다. Windows 알림 상태를 확인해 주세요.";
pub(super) const HISTORY_CLEARED: &str = "알림 기록을 비웠습니다.";
pub(super) const CLEAR_QUESTION: &str = "알림 기록을 모두 지울까요?";
pub(super) const CLEAR_DETAIL: &str =
    "되돌릴 수 없습니다.\n\n받은 공지, 알림 설정, 같은 공지를 다시 알리지 않는 정보는 남습니다.";
pub(super) const SYNC_HINT: &str = "앱이 켜져 있을 때 사이버캠퍼스의 새 공지와 과제를 확인합니다. 기본 간격은 전원 모드를 따릅니다(절전 60분, 균형 30분, 성능 15분). 학교 공지는 이 설정과 관계없이 30분마다 받습니다.";
pub(super) const HISTORY_HINT: &str =
    "기록은 이 기기에만 남습니다. 보낸 알림이 실제로 표시됐는지는 알 수 없습니다.";

/// The history rows shown before 모두 보기.
pub(super) const HISTORY_PREVIEW: usize = 10;
/// The full history the pane reads (`proactive_history`'s `limit`).
pub(super) const HISTORY_LIMIT: usize = 200;

/// The 확인 간격 options; 0 follows the power mode.
pub(super) const INTERVALS: [(u32, &str); 7] = [
    (0, "전원 모드 기본값"),
    (15, "15분"),
    (30, "30분"),
    (60, "1시간"),
    (120, "2시간"),
    (240, "4시간"),
    (720, "12시간"),
];

pub(super) const SENSITIVITIES: [(NotificationSensitivity, &str); 3] = [
    (NotificationSensitivity::Important, "중요한 공지만"),
    (NotificationSensitivity::Interested, "관심사에 맞는 공지"),
    (NotificationSensitivity::All, "모든 새 공지와 변경"),
];

pub(super) const INTERVAL_WIDTH: Pixels = px(150.);
pub(super) const SENSITIVITY_WIDTH: Pixels = px(170.);

/// The OS notification permission: core's states, with the three that
/// deliver folded into one, and the wait for an answer to a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Status {
    Granted,
    Denied,
    NotDetermined,
    Unknown,
    Unavailable,
    /// macOS did not answer an explicit request in time; its prompt may
    /// still be open.
    Waiting,
}

/// A failed authorization read (`None`) maps to `Unavailable`.
pub(super) fn status(authorization: Option<Authorization>) -> Status {
    match authorization {
        Some(Authorization::Authorized | Authorization::Provisional | Authorization::Ephemeral) => {
            Status::Granted
        }
        Some(Authorization::Denied) => Status::Denied,
        Some(Authorization::NotDetermined) => Status::NotDetermined,
        Some(Authorization::Unknown) => Status::Unknown,
        Some(Authorization::Unavailable) | None => Status::Unavailable,
    }
}

/// The permission's state line.
pub(super) fn status_label(status: Status, windows: bool) -> &'static str {
    match status {
        Status::Granted => "허용됨",
        Status::Denied => "거부됨",
        Status::NotDetermined if windows => "연결 확인 필요",
        Status::NotDetermined => "아직 결정되지 않음",
        Status::Unknown => "확인할 수 없음",
        Status::Unavailable => "이 환경에서 사용할 수 없음",
        Status::Waiting => "응답을 기다리는 중",
    }
}

/// The line under the label that says what to do in this state.
pub(super) fn status_detail(status: Status, windows: bool) -> Option<&'static str> {
    match (status, windows) {
        (Status::Denied, true) => {
            Some("Windows 설정 → 시스템 → 알림에서 Rhythm을 허용한 뒤 다시 확인을 눌러 주세요.")
        }
        (Status::Denied, false) => {
            Some("시스템 설정의 알림에서 Rhythm을 허용한 뒤 다시 확인을 눌러 주세요.")
        }
        (Status::Unavailable, true) => {
            Some("Windows 알림 상태를 확인할 수 없습니다. Windows 알림 설정을 확인해 주세요.")
        }
        (Status::Unavailable, false) => Some("이 환경에서는 권한을 확인할 수 없습니다."),
        (Status::Unknown, _) => Some("운영체제가 상태를 알려 주지 않았습니다."),
        (Status::Waiting, _) => {
            Some("시스템 창에서 알림 허용 여부를 선택하세요. 창이 보이지 않으면 다시 요청하세요.")
        }
        _ => None,
    }
}

/// `platform_capabilities`' notifications availability: whether the OS
/// delivers, `None` when the state could not be read.
pub(super) fn delivers(authorization: Option<Authorization>) -> Option<bool> {
    authorization.map(Authorization::allows_delivery)
}

/// Whose notification sender the 알림 switch answers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sender {
    MacOs,
    Windows,
    /// The desktop's notification server over D-Bus.
    Linux,
}

impl Sender {
    pub(super) const CURRENT: Self = if cfg!(target_os = "macos") {
        Self::MacOs
    } else if cfg!(windows) {
        Self::Windows
    } else {
        Self::Linux
    };
}

/// The 알림 row's detail: the unavailable reason, or the fallback when
/// availability could not be read at all.
pub(super) fn availability_detail(delivers: Option<bool>, sender: Sender) -> Option<&'static str> {
    match (delivers, sender) {
        (None, _) => Some("알림 사용 가능 여부를 확인하지 못했습니다."),
        (Some(true), _) => None,
        (Some(false), Sender::Windows) => Some("Windows 알림 설정과 앱 설치 상태를 확인해 주세요."),
        // Linux reads unavailable only when no notification server answers.
        (Some(false), Sender::Linux) => {
            Some("알림 서비스에 연결하지 못했습니다. 데스크톱의 알림 설정을 확인해 주세요.")
        }
        (Some(false), Sender::MacOs) => {
            Some("운영체제의 알림 설정에서 Rhythm 알림을 허용해 주세요.")
        }
    }
}

/// Off macOS the 알림 switch cannot be turned on until notifications are
/// available and authorized: neither Windows nor Linux can be asked; turning
/// it off always works.
pub(super) fn notifications_locked(
    sender: Sender,
    enabled: bool,
    delivers: Option<bool>,
    status: Status,
) -> bool {
    sender != Sender::MacOs && !enabled && !(delivers == Some(true) && status == Status::Granted)
}

/// A history row's event and state.
pub(super) fn history_label(item: &ProactiveHistoryItem) -> String {
    let kind = match item.event.event_type {
        ProactiveEventKind::New => "새 공지",
        ProactiveEventKind::Revision => "수정된 공지",
    };
    let state = match item.event.state {
        ProactiveEventState::Pending => "대기 중",
        ProactiveEventState::Claimed => "처리 중",
        ProactiveEventState::Attempted => "보냄 · 표시 여부 모름",
        ProactiveEventState::Deferred => "나중에 보냄",
        ProactiveEventState::Delivered => "알림을 열었음",
        ProactiveEventState::Suppressed => "조건에 맞지 않음",
        ProactiveEventState::Failed => "실패",
    };
    format!("{kind} · {state}")
}

/// The last run's outcome.
pub(super) fn outcome_label(outcome: SchedulerOutcome) -> &'static str {
    match outcome {
        SchedulerOutcome::Success => "완료",
        SchedulerOutcome::Partial => "일부 완료",
        SchedulerOutcome::Skipped => "건너뜀",
        SchedulerOutcome::Failure => "실패",
        SchedulerOutcome::Cancelled => "중단",
    }
}

/// `26. 11. 29. 오후 9:30` (two-digit year, month and day, then the time
/// in the clock setting); `fallback` when there is no value, the value
/// itself when it is no time.
pub(super) fn local_timestamp_in(
    value: Option<&str>,
    fallback: &str,
    format: ClockFormat,
    zone: &TimeZone,
) -> String {
    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return fallback.into();
    };
    let Some(local) = clock::local_time(value, zone) else {
        return value.into();
    };
    format!(
        "{:02}. {:02}. {:02}. {}",
        local.year() % 100,
        local.month(),
        local.day(),
        clock::time(local.time(), false, format)
    )
}

pub(super) fn local_timestamp(value: Option<&str>, fallback: &str, format: ClockFormat) -> String {
    local_timestamp_in(value, fallback, format, &TimeZone::system())
}

/// The 상태 row's line.
pub(super) fn scheduler_line_in(
    scheduler: &ProactiveSchedulerStatus,
    format: ClockFormat,
    zone: &TimeZone,
) -> String {
    let state = if scheduler.paused {
        "일시 중지"
    } else if scheduler.enabled {
        "사용 중"
    } else {
        "꺼짐"
    };
    let last = local_timestamp_in(scheduler.last_run_at.as_deref(), "없음", format, zone);
    let outcome = scheduler.last_outcome.map_or(String::new(), |outcome| {
        format!(" ({})", outcome_label(outcome))
    });
    let next = local_timestamp_in(scheduler.next_task_at.as_deref(), "예약 없음", format, zone);
    format!(
        "{state} · 최근 실행 {last}{outcome} · 다음 확인 {next} · 대기 중인 알림 {}개",
        scheduler.pending_events
    )
}

/// The 상태 row's error line.
pub(super) fn scheduler_error(scheduler: &ProactiveSchedulerStatus) -> Option<String> {
    scheduler.last_error.as_deref().map(|error| {
        format!(
            "최근 오류: {} · 다음 확인 때 다시 시도합니다.",
            archive_error(error)
        )
    })
}

/// What `save` sends: the change over freshly read settings, so one part
/// never undoes the other's change, with `launch_at_login` from the
/// lifecycle status, since only the lifecycle path reconciles the OS login
/// item.
pub(super) fn merged(
    mut current: ProactiveSettings,
    patch: impl FnOnce(&mut ProactiveSettings),
    launch_at_login: Option<bool>,
) -> ProactiveSettings {
    patch(&mut current);
    if let Some(launch_at_login) = launch_at_login {
        current.launch_at_login = launch_at_login;
    }
    current
}

/// 알림 기록 비우기's error when the confirmation could not open; nothing
/// was cleared.
pub(super) fn confirm_failed(reason: &str) -> String {
    format!(
        "{} 확인 창을 열지 못해 기록을 비우지 않았습니다.",
        archive_error(reason)
    )
}

/// The one-notice click a history row's 열기 stands for, with the row's
/// event as its only one.
pub(super) fn row_activation(item: &ProactiveHistoryItem) -> NotificationActivation {
    let event = &item.event;
    NotificationActivation {
        event_id: event.id,
        document_id: event.document_id,
        revision_id: event.revision_id,
        attempt_count: event.attempt_count,
        event_ids: vec![event.id],
        event_attempts: vec![(event.id, event.attempt_count)],
    }
}

pub(super) fn tray_name(windows: bool) -> &'static str {
    if windows {
        "알림 영역 아이콘"
    } else {
        "메뉴 막대 아이콘"
    }
}

/// 로그인 시 자동 시작's detail: the OS state unreadable, or different from
/// the stored preference.
pub(super) fn login_detail(autostart: Option<bool>, stored: bool) -> Option<&'static str> {
    match autostart {
        None => Some("운영체제의 등록 상태를 확인할 수 없습니다."),
        Some(actual) if actual != stored => Some("저장된 설정과 운영체제의 등록 상태가 다릅니다."),
        Some(_) => None,
    }
}
