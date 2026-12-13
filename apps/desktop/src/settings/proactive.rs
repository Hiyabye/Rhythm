//! 알림·백그라운드 (#351) has two parts. Each [`ProactivePane`] loads on its
//! own. The background part holds 시작과 종료 (the lifecycle
//! switches) and 자동 동기화; the notifications part the 알림 switch, the OS
//! authorization, sensitivity, quiet hours and 알림 기록. `compact` (the
//! setup flow's) leaves out 일시 중지, 상태 and 알림 기록.
//!
//! A snapshot can hand over a notification click that core kept for a UI
//! that had not subscribed yet; the pane passes it to the window
//! ([`PaneEvent::Activation`]), which routes a click only once.

use super::widgets::{
    group_heading, group_title, sync_select, trailing_select, Choice, Group, Hint, Row,
};
use crate::a11y::RevealExt as _;
use crate::{
    a11y,
    backend::Backend,
    calendar::time_field::{TimeChanged, TimeField},
    clock::{self, ClockFormat},
    dialog,
    icon::{icon, Name},
    preview::{Preview, Subject},
    reader::archive_error,
    theme,
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        select::{SelectEvent, SelectState},
        switch::Switch,
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use jiff::tz::TimeZone;
use rhythm_core::{
    notification::permission::Authorization,
    proactive::{NotificationActivation, ProactiveSnapshot},
    storage::proactive::{
        NotificationSensitivity, ProactiveEventKind, ProactiveEventState, ProactiveHistoryItem,
        ProactiveSchedulerStatus, ProactiveSettings, QuietHours, SchedulerOutcome,
    },
};
use std::{cell::Cell, rc::Rc};

const LIFECYCLE_SAVED: &str = "시작과 종료 설정을 저장했습니다.";
const PERMISSION_GRANTED: &str = "알림 권한을 허용했습니다.";
const TEST_SENT: &str = "Windows에 시험 알림을 보냈습니다. 화면에 표시됐는지는 알 수 없습니다.";
const TEST_NOT_SENT: &str = "시험 알림을 요청하지 못했습니다. Windows 알림 상태를 확인해 주세요.";
const HISTORY_CLEARED: &str = "알림 기록을 비웠습니다.";
const CLEAR_WARNING: &str = "알림 기록을 모두 지울까요? 되돌릴 수 없습니다.\n\n보관한 공지, 알림 설정, 같은 공지를 다시 알리지 않는 정보는 남습니다.";
const SYNC_HINT: &str = "앱이 켜져 있을 때 사이버캠퍼스의 새 공지와 과제를 확인합니다. 기본 간격은 전원 모드를 따릅니다(절전 60분, 균형 30분, 성능 15분). 학교 공지는 이 설정과 관계없이 30분마다 받습니다.";
const HISTORY_HINT: &str =
    "기록은 이 기기에만 남습니다. 보낸 알림이 실제로 표시됐는지는 알 수 없습니다.";

/// The history rows shown before 모두 보기.
const HISTORY_PREVIEW: usize = 10;
/// The full history the pane reads (`proactive_history`'s `limit`).
const HISTORY_LIMIT: usize = 200;

/// The 확인 간격 options; 0 follows the power mode.
const INTERVALS: [(u32, &str); 7] = [
    (0, "전원 모드 기본값"),
    (15, "15분"),
    (30, "30분"),
    (60, "1시간"),
    (120, "2시간"),
    (240, "4시간"),
    (720, "12시간"),
];

const SENSITIVITIES: [(NotificationSensitivity, &str); 3] = [
    (NotificationSensitivity::Important, "중요한 공지만"),
    (NotificationSensitivity::Interested, "관심 분야 공지"),
    (NotificationSensitivity::All, "모든 새 공지와 변경"),
];

const INTERVAL_WIDTH: Pixels = px(150.);
const SENSITIVITY_WIDTH: Pixels = px(170.);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Background,
    Notifications,
}

pub(crate) enum PaneEvent {
    /// The window's save notice: a finished change, or `None` when a new
    /// one starts (`notice = ''`).
    Notice(Option<SharedString>),
    /// A history row's 열기, which opens the notice as a one-notice click
    /// does.
    Open(NotificationActivation),
    /// A click a snapshot handed over; the window may have routed it
    /// already.
    Activation(NotificationActivation),
}

impl EventEmitter<PaneEvent> for ProactivePane {}

/// The OS notification permission: core's states, with the three that
/// deliver folded into one, and the wait for an answer to a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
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
fn status(authorization: Option<Authorization>) -> Status {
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
fn status_label(status: Status, windows: bool) -> &'static str {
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
fn status_detail(status: Status, windows: bool) -> Option<&'static str> {
    match (status, windows) {
        (Status::Denied, true) => {
            Some("Windows 설정 → 시스템 → 알림에서 Rhythm을 허용한 뒤 새로고침하세요.")
        }
        (Status::Denied, false) => {
            Some("시스템 설정의 알림에서 Rhythm을 허용한 뒤 새로고침하세요.")
        }
        (Status::Unavailable, true) => {
            Some("Windows 알림 상태를 확인할 수 없습니다. Windows 알림 설정을 확인하세요.")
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
fn delivers(authorization: Option<Authorization>) -> Option<bool> {
    authorization.map(Authorization::allows_delivery)
}

/// Whose notification sender the 알림 switch answers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sender {
    MacOs,
    Windows,
    /// The desktop's notification server over D-Bus.
    Linux,
}

impl Sender {
    const CURRENT: Self = if cfg!(target_os = "macos") {
        Self::MacOs
    } else if cfg!(windows) {
        Self::Windows
    } else {
        Self::Linux
    };
}

/// The 알림 row's detail: the unavailable reason, or the fallback when
/// availability could not be read at all.
fn availability_detail(delivers: Option<bool>, sender: Sender) -> Option<&'static str> {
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
fn notifications_locked(
    sender: Sender,
    enabled: bool,
    delivers: Option<bool>,
    status: Status,
) -> bool {
    sender != Sender::MacOs && !enabled && !(delivers == Some(true) && status == Status::Granted)
}

/// A history row's event and state.
fn history_label(item: &ProactiveHistoryItem) -> String {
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
        ProactiveEventState::Suppressed => "기준 미달",
        ProactiveEventState::Failed => "실패",
    };
    format!("{kind} · {state}")
}

/// The last run's outcome.
fn outcome_label(outcome: SchedulerOutcome) -> &'static str {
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
fn local_timestamp_in(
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

fn local_timestamp(value: Option<&str>, fallback: &str, format: ClockFormat) -> String {
    local_timestamp_in(value, fallback, format, &TimeZone::system())
}

/// The 상태 row's line.
fn scheduler_line_in(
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
fn scheduler_error(scheduler: &ProactiveSchedulerStatus) -> Option<String> {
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
fn merged(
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
fn confirm_failed(reason: &str) -> String {
    format!(
        "{} 확인 창을 열지 못해 기록을 비우지 않았습니다.",
        archive_error(reason)
    )
}

/// The one-notice click a history row's 열기 stands for, with the row's
/// event as its only one.
fn row_activation(item: &ProactiveHistoryItem) -> NotificationActivation {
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

fn tray_name(windows: bool) -> &'static str {
    if windows {
        "알림 영역 아이콘"
    } else {
        "메뉴 막대 아이콘"
    }
}

/// 로그인 시 자동 시작's detail: the OS state unreadable, or different from
/// the stored preference.
fn login_detail(autostart: Option<bool>, stored: bool) -> Option<&'static str> {
    match autostart {
        None => Some("운영체제의 등록 상태를 확인할 수 없습니다."),
        Some(actual) if actual != stored => Some("저장된 설정과 운영체제의 등록 상태가 다릅니다."),
        Some(_) => None,
    }
}

/// `lifecycle_status`: the stored switches and the OS login item (`None`
/// when it cannot be read, never replaced by the preference).
struct Lifecycle {
    stored: ProactiveSettings,
    autostart: Option<bool>,
}

#[derive(Clone, Copy)]
enum LifecycleChange {
    CloseToBackground(bool),
    LaunchAtLogin(bool),
    StartHidden(bool),
}

type ChoiceSelect<T> = Entity<SelectState<Vec<Choice<T>>>>;

pub(crate) struct ProactivePane {
    part: Part,
    compact: bool,
    clock: ClockFormat,
    loading: bool,
    busy: bool,
    history_busy: bool,
    show_all_history: bool,
    error: Option<SharedString>,
    data: Option<ProactiveSnapshot>,
    lifecycle: Option<Lifecycle>,
    /// The full history (up to 200), kept when a snapshot brings only its
    /// newest part.
    history: Vec<ProactiveHistoryItem>,
    /// The status the permission row shows; `None` when it could not be
    /// read.
    authorization: Option<Authorization>,
    /// An explicit request timed out with the prompt possibly still open.
    /// Reads that still find the permission not determined keep it.
    awaiting_answer: bool,
    /// Bumped by every change, load and activation read, so an activation
    /// read that something newer overtook is dropped.
    generation: u64,
    /// Availability as of the last read (`capabilities`), which a
    /// permission request leaves as it is.
    delivers: Option<bool>,
    interval: Option<(ChoiceSelect<u32>, Subscription)>,
    sensitivity: Option<(ChoiceSelect<NotificationSensitivity>, Subscription)>,
    quiet: Option<[(Entity<TimeField>, Subscription); 2]>,
    /// 알림 기록's heading, which a digest click brings into view and
    /// focuses.
    history_focus: FocusHandle,
    /// Each history row's 열기, which shows a hover preview of its notice.
    open_focus: a11y::Handles<i64>,
    reveal: bool,
    /// The focus when 알림 기록 비우기 was pressed, once the history is
    /// cleared: the button goes with the rows, so focus moves to the
    /// heading unless the user has moved it.
    cleared_from: Option<a11y::Opener>,
    scroll: ScrollHandle,
}

impl ProactivePane {
    /// `scroll` is the page's, which [`Self::reveal_history`] moves.
    pub(crate) fn new(
        part: Part,
        compact: bool,
        clock: ClockFormat,
        scroll: ScrollHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            part,
            compact,
            clock,
            loading: true,
            busy: false,
            history_busy: false,
            show_all_history: false,
            error: None,
            data: None,
            lifecycle: None,
            history: Vec::new(),
            authorization: None,
            awaiting_answer: false,
            generation: 0,
            delivers: None,
            interval: None,
            sensitivity: None,
            quiet: None,
            history_focus: cx.focus_handle(),
            open_focus: a11y::Handles::default(),
            reveal: false,
            cleared_from: None,
            scroll,
        };
        this.load(cx);
        this
    }

    pub(crate) fn set_clock(&mut self, clock: ClockFormat, cx: &mut Context<Self>) {
        if self.clock != clock {
            self.clock = clock;
            cx.notify();
        }
    }

    /// Whether no read is running, for a reveal to wait on.
    pub(crate) fn settled(&self) -> bool {
        !self.loading
    }

    /// Whether the part shows its settings (a read has succeeded).
    pub(crate) fn ready(&self) -> bool {
        self.data.is_some() && self.lifecycle.is_some()
    }

    /// Scrolls 알림 기록 to the top of the page and focuses its heading on
    /// the next frame, once it is laid out.
    pub(crate) fn reveal_history(&mut self, cx: &mut Context<Self>) {
        self.reveal = true;
        cx.notify();
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.loading = true;
        self.error = None;
        let history = self.part == Part::Notifications && !self.compact;
        let authorization = self.part == Part::Notifications;
        let task = cx.global::<Backend>().run(move |app| async move {
            let snapshot = app.proactive().snapshot().await?;
            let stored = app.settings().proactive().await?;
            let autostart = crate::autostart::status().ok();
            let history = match history {
                true => app.proactive().history(Some(HISTORY_LIMIT)).await?,
                false => Vec::new(),
            };
            let authorization = match authorization {
                true => app.proactive().authorization().await.ok(),
                false => None,
            };
            Ok((
                snapshot,
                Lifecycle { stored, autostart },
                history,
                authorization,
            ))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok((snapshot, lifecycle, history, authorization)) => {
                        this.lifecycle = Some(lifecycle);
                        this.read_authorization(authorization);
                        this.adopt(snapshot, Some(history), cx);
                    }
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Takes an authorization read: the permission row and availability.
    /// A pending request keeps waiting while the permission is still not
    /// determined.
    fn read_authorization(&mut self, authorization: Option<Authorization>) {
        self.authorization = authorization;
        self.delivers = delivers(authorization);
        self.awaiting_answer &= authorization == Some(Authorization::NotDetermined);
    }

    /// The state the permission row shows.
    fn permission_status(&self) -> Status {
        if self.awaiting_answer {
            Status::Waiting
        } else {
            status(self.authorization)
        }
    }

    /// The main window became active again: the notifications part reads the
    /// authorization once, so an answer given in a system prompt or in the
    /// system settings shows without a refresh. It never requests.
    pub(crate) fn window_activated(&mut self, cx: &mut Context<Self>) {
        if self.part != Part::Notifications || self.loading || self.busy || self.data.is_none() {
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        let task = cx
            .global::<Backend>()
            .run(|app| async move { app.proactive().authorization().await });
        cx.spawn(async move |this, cx| {
            // A failed read shows as unavailable, as on load.
            let authorization = task.await.ok();
            let _ = this.update(cx, |this, cx| {
                this.take_activation_read(generation, authorization, cx)
            });
        })
        .detach();
    }

    /// Takes an activation read unless a change, load or later read started
    /// after it: that brings a newer answer, which this must not overwrite.
    fn take_activation_read(
        &mut self,
        generation: u64,
        authorization: Option<Authorization>,
        cx: &mut Context<Self>,
    ) {
        if generation == self.generation {
            self.read_authorization(authorization);
            cx.notify();
        }
    }

    /// Starts an activation read as `window_activated` does, without the
    /// call, and returns the generation its answer will carry.
    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn start_activation_read_for_test(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }

    /// Delivers an activation read that started at `generation`.
    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn activation_read_for_test(
        &mut self,
        generation: u64,
        authorization: Option<Authorization>,
        cx: &mut Context<Self>,
    ) {
        self.take_activation_read(generation, authorization, cx);
    }

    /// `adopt`: takes a snapshot, passing on the click it may carry, and
    /// keeps the history already loaded unless given a new one.
    fn adopt(
        &mut self,
        mut snapshot: ProactiveSnapshot,
        history: Option<Vec<ProactiveHistoryItem>>,
        cx: &mut Context<Self>,
    ) {
        if let Some(activation) = snapshot.pending_activation.take() {
            cx.emit(PaneEvent::Activation(activation));
        }
        if let Some(history) = history {
            self.history = history;
        }
        self.data = Some(snapshot);
    }

    /// Starts a change: no other may run, and the last notice and error go.
    fn begin(&mut self, cx: &mut Context<Self>) -> bool {
        if self.busy {
            return false;
        }
        self.busy = true;
        self.generation += 1;
        self.error = None;
        cx.emit(PaneEvent::Notice(None));
        cx.notify();
        true
    }

    fn fail(&mut self, error: &str) {
        self.error = Some(archive_error(error).into());
    }

    /// `save`: the change over a fresh snapshot's settings.
    fn save(
        &mut self,
        patch: impl FnOnce(&mut ProactiveSettings) + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.data.is_none() || !self.begin(cx) {
            return;
        }
        let launch_at_login = self
            .lifecycle
            .as_ref()
            .map(|lifecycle| lifecycle.stored.launch_at_login);
        let task = cx.global::<Backend>().run(move |app| async move {
            let mut current = app.proactive().snapshot().await?;
            // Reading the snapshot hands over a pending click, which the
            // window gets whether the save succeeds or not.
            let pending = current.pending_activation.take();
            let settings = merged(current.settings, patch, launch_at_login);
            Ok((pending, app.proactive().save(settings).await))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok((pending, saved)) => {
                        if let Some(activation) = pending {
                            cx.emit(PaneEvent::Activation(activation));
                        }
                        match saved {
                            Ok(snapshot) => {
                                this.adopt(snapshot, None, cx);
                                cx.emit(PaneEvent::Notice(Some(super::SAVED.into())));
                            }
                            Err(error) => this.fail(&error),
                        }
                    }
                    Err(error) => this.fail(&error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// One switch through its own path, then the stored
    /// switches, the OS login item and the scheduler snapshot read again.
    fn set_lifecycle(&mut self, change: LifecycleChange, cx: &mut Context<Self>) {
        if !self.begin(cx) {
            return;
        }
        let task = cx.global::<Backend>().run(move |app| async move {
            match change {
                LifecycleChange::CloseToBackground(enabled) => {
                    app.settings().set_close_to_background(enabled).await?
                }
                LifecycleChange::StartHidden(enabled) => {
                    app.settings().set_start_hidden(enabled).await?
                }
                LifecycleChange::LaunchAtLogin(enabled) => {
                    crate::autostart::change(&app, enabled).await?
                }
            }
            let stored = app.settings().proactive().await?;
            let autostart = crate::autostart::status().ok();
            let snapshot = app.proactive().snapshot().await?;
            Ok((Lifecycle { stored, autostart }, snapshot))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok((lifecycle, snapshot)) => {
                        this.lifecycle = Some(lifecycle);
                        this.adopt(snapshot, None, cx);
                        cx.emit(PaneEvent::Notice(Some(LIFECYCLE_SAVED.into())));
                    }
                    Err(error) => this.fail(&error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// macOS shows its permission prompt only on this explicit request.
    fn request_permission(&mut self, cx: &mut Context<Self>) {
        if !self.begin(cx) {
            return;
        }
        let task = cx
            .global::<Backend>()
            .run(|app| async move { app.proactive().request_permission().await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    // The prompt may still be open: the status stays as last
                    // read, and the next read shows the answer.
                    Ok(result) if result.answer_pending() => this.awaiting_answer = true,
                    Ok(result) => {
                        this.awaiting_answer = false;
                        this.authorization = Some(result.status());
                        if status(this.authorization) == Status::Granted {
                            cx.emit(PaneEvent::Notice(Some(PERMISSION_GRANTED.into())));
                        }
                    }
                    Err(error) => {
                        this.awaiting_answer = false;
                        this.authorization = Some(Authorization::Unavailable);
                        this.fail(&error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Windows has no prompt: one test notification checks the connection.
    fn test_notification(&mut self, cx: &mut Context<Self>) {
        if status(self.authorization) != Status::NotDetermined || !self.begin(cx) {
            return;
        }
        let task = cx
            .global::<Backend>()
            .run(|app| async move { app.proactive().request_permission().await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(result) => {
                        let notice = if result.test_notification_requested() {
                            TEST_SENT
                        } else {
                            TEST_NOT_SENT
                        };
                        this.load(cx);
                        cx.emit(PaneEvent::Notice(Some(notice.into())));
                    }
                    Err(error) => this.fail(&error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 알림 기록 비우기, after the confirmation answers yes.
    fn clear_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.data.is_none() || self.busy || self.history_busy {
            return;
        }
        self.error = None;
        cx.emit(PaneEvent::Notice(None));
        let from = a11y::Opener::record(window, cx);
        let answer = dialog::confirm_with_error(CLEAR_WARNING, "기록 비우기", window, cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let Ok(task) = this.update(cx, |this, cx| {
                match answer {
                    // Only 기록 비우기 answers yes.
                    Ok(true) => {}
                    Ok(false) => return None,
                    Err(error) => {
                        this.error = Some(confirm_failed(&error.to_string()).into());
                        cx.notify();
                        return None;
                    }
                }
                if this.history_busy {
                    return None;
                }
                this.history_busy = true;
                cx.notify();
                Some(
                    cx.global::<Backend>()
                        .run(|app| async move { app.proactive().clear_history().await }),
                )
            }) else {
                return;
            };
            let Some(task) = task else {
                return;
            };
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.history_busy = false;
                match result {
                    Ok(snapshot) => {
                        this.adopt(snapshot, Some(Vec::new()), cx);
                        this.cleared_from = Some(from);
                        cx.emit(PaneEvent::Notice(Some(HISTORY_CLEARED.into())));
                    }
                    Err(error) => this.fail(&error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn interval_select(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ChoiceSelect<u32> {
        let current = self
            .data
            .as_ref()
            .map_or(0, |data| data.settings.scheduler_interval_minutes);
        let (state, _) = self.interval.get_or_insert_with(|| {
            let state = cx.new(|cx| SelectState::new(Choice::list(&INTERVALS), None, window, cx));
            let subscription = cx.subscribe(
                &state,
                |this, _, event: &SelectEvent<Vec<Choice<u32>>>, cx| {
                    let SelectEvent::Confirm(Some(minutes)) = event else {
                        return;
                    };
                    let minutes = *minutes;
                    // Only a change saves.
                    let stored = this
                        .data
                        .as_ref()
                        .map(|data| data.settings.scheduler_interval_minutes);
                    if stored.is_some_and(|stored| stored != minutes) {
                        this.save(
                            move |settings| settings.scheduler_interval_minutes = minutes,
                            cx,
                        );
                    }
                },
            );
            (state, subscription)
        });
        let state = state.clone();
        sync_select(&state, &current, self.busy, window, cx);
        state
    }

    fn sensitivity_select(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ChoiceSelect<NotificationSensitivity> {
        let current = self
            .data
            .as_ref()
            .map_or(NotificationSensitivity::Important, |data| {
                data.settings.notification_sensitivity
            });
        let (state, _) = self.sensitivity.get_or_insert_with(|| {
            let state =
                cx.new(|cx| SelectState::new(Choice::list(&SENSITIVITIES), None, window, cx));
            let subscription = cx.subscribe(
                &state,
                |this, _, event: &SelectEvent<Vec<Choice<NotificationSensitivity>>>, cx| {
                    let SelectEvent::Confirm(Some(sensitivity)) = event else {
                        return;
                    };
                    let sensitivity = *sensitivity;
                    let stored = this
                        .data
                        .as_ref()
                        .map(|data| data.settings.notification_sensitivity);
                    if stored.is_some_and(|stored| stored != sensitivity) {
                        this.save(
                            move |settings| settings.notification_sensitivity = sensitivity,
                            cx,
                        );
                    }
                },
            );
            (state, subscription)
        });
        let state = state.clone();
        sync_select(&state, &current, self.busy, window, cx);
        state
    }

    /// The 방해 금지 시간 fields, start and end, following the stored times
    /// and the clock setting.
    fn quiet_fields(
        &mut self,
        quiet: &QuietHours,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Entity<TimeField>; 2] {
        let fields = self.quiet.get_or_insert_with(|| {
            [
                (true, &quiet.start, "시작 시간"),
                (false, &quiet.end, "종료 시간"),
            ]
            .map(|(start, time, label)| {
                let field =
                    cx.new(|cx| TimeField::new(Some(time), false, window, cx).labelled(label));
                let subscription = cx.subscribe(&field, move |this, _, event: &TimeChanged, cx| {
                    let TimeChanged(Some(time)) = event else {
                        return;
                    };
                    let time = time.clone();
                    let stored = this.data.as_ref().map(|data| {
                        let quiet = &data.settings.quiet_hours;
                        if start {
                            quiet.start.clone()
                        } else {
                            quiet.end.clone()
                        }
                    });
                    if stored.is_some_and(|stored| stored != time) {
                        this.save(
                            move |settings| {
                                let quiet = &mut settings.quiet_hours;
                                if start {
                                    quiet.start = time;
                                } else {
                                    quiet.end = time;
                                }
                            },
                            cx,
                        );
                    }
                });
                (field, subscription)
            })
        });
        let (busy, clock) = (self.busy, self.clock);
        let [(start, _), (end, _)] = fields;
        let (start, end) = (start.clone(), end.clone());
        for (field, time) in [(&start, &quiet.start), (&end, &quiet.end)] {
            field.update(cx, |field, cx| {
                field.configure(clock, busy, cx);
                // Back to the stored time after a refused save; not while a
                // save runs.
                if !busy {
                    field.set_value(Some(time), cx);
                }
            });
        }
        [start, end]
    }

    fn background(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let windows = cfg!(windows);
        let tray = crate::lifecycle::tray_available(cx);
        let tray_name = tray_name(windows);
        let interval = self.interval_select(window, cx);
        let palette = *theme::palette(cx);
        let busy = self.busy;
        let (Some(data), Some(lifecycle)) = (&self.data, &self.lifecycle) else {
            return div();
        };
        let settings = &data.settings;
        let stored = &lifecycle.stored;
        let autostart = lifecycle.autostart;
        let mut close = Row::new("창을 닫아도 계속 실행").hint(Hint::new(
            "창을 닫아도 계속 실행",
            format!("창만 숨깁니다. {tray_name}에서 다시 열 수 있습니다."),
        ));
        if !tray {
            close = close.detail(format!("{tray_name}을 사용할 수 없어 켤 수 없습니다."));
        }
        let mut login = Row::new("로그인 시 자동 시작");
        if let Some(detail) = login_detail(autostart, stored.launch_at_login) {
            login = login.detail(detail);
        }
        let start_hidden = Row::new("로그인 후 창 숨기기").hint(Hint::new(
            "로그인 후 창 숨기기",
            "로그인으로 실행될 때만 창을 숨깁니다.",
        ));
        let lifecycle_group = Group::new("proactive-lifecycle")
            .row(
                close.control(
                    Switch::new("close-to-background")
                        .checked(stored.close_to_background)
                        .disabled(busy || !tray)
                        .accessibility_label("창을 닫아도 백그라운드에서 실행")
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.set_lifecycle(LifecycleChange::CloseToBackground(*checked), cx)
                        })),
                ),
            )
            // The OS state, not the stored preference, is what the switch shows.
            .row(
                login.control(
                    Switch::new("launch-at-login")
                        .checked(autostart == Some(true))
                        .disabled(busy || autostart.is_none())
                        .accessibility_label("로그인 시 자동 시작")
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.set_lifecycle(LifecycleChange::LaunchAtLogin(*checked), cx)
                        })),
                ),
            )
            .row(
                start_hidden.control(
                    Switch::new("start-hidden")
                        .checked(stored.start_hidden)
                        .disabled(busy || autostart != Some(true))
                        .accessibility_label("로그인 후 창 숨기기")
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.set_lifecycle(LifecycleChange::StartHidden(*checked), cx)
                        })),
                ),
            );
        let scheduler_enabled = settings.scheduler_enabled;
        let mut sync_group = Group::new("proactive-sync").row(
            Row::new("새 공지 자동 확인").control(
                Switch::new("scheduler-enabled")
                    .checked(scheduler_enabled)
                    .disabled(busy)
                    .accessibility_label("자동 동기화")
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        let enabled = *checked;
                        this.save(
                            move |settings| {
                                settings.scheduler_enabled = enabled;
                                settings.scheduler_paused = false;
                            },
                            cx,
                        )
                    })),
            ),
        );
        if !self.compact {
            sync_group = sync_group.row(
                Row::new("일시 중지").control(
                    Switch::new("scheduler-paused")
                        .checked(settings.scheduler_paused)
                        .disabled(busy || !scheduler_enabled)
                        .accessibility_label("자동 동기화 일시 중지")
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            let paused = *checked;
                            this.save(move |settings| settings.scheduler_paused = paused, cx)
                        })),
                ),
            );
        }
        sync_group = sync_group.row(Row::new("확인 간격").control(trailing_select(
            &interval,
            INTERVAL_WIDTH,
            "확인 간격",
            busy || !scheduler_enabled,
        )));
        if !self.compact {
            let mut status = Row::new("상태").detail(scheduler_line_in(
                &data.scheduler,
                self.clock,
                &TimeZone::system(),
            ));
            if let Some(error) = scheduler_error(&data.scheduler) {
                status = status.error_detail(error);
            }
            sync_group = sync_group.row(status.control(refresh_button(
                "scheduler-refresh",
                "백그라운드 상태 새로고침",
                busy,
                palette.secondary,
                cx,
            )));
        }
        div()
            .v_flex()
            .section("lifecycle-title", group_title("시작과 종료", None))
            .section("lifecycle-controls", lifecycle_group)
            .section(
                "scheduler-title",
                group_title("자동 동기화", Some(Hint::new("자동 동기화", SYNC_HINT))),
            )
            .section("scheduler-controls", sync_group)
    }

    fn notifications(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let windows = cfg!(windows);
        // Only macOS has a permission prompt to ask for.
        let prompt = Sender::CURRENT == Sender::MacOs;
        let Some(quiet) = self
            .data
            .as_ref()
            .map(|data| data.settings.quiet_hours.clone())
        else {
            return div();
        };
        let sensitivity = self.sensitivity_select(window, cx);
        let [start, end] = self.quiet_fields(&quiet, window, cx);
        let palette = *theme::palette(cx);
        let busy = self.busy;
        let status = self.permission_status();
        let Some(data) = &self.data else {
            return div();
        };
        let settings = &data.settings;
        let mut notifications = Row::new("알림").hint(Hint::new(
            "알림",
            format!(
                "알림은 {}과 집중 모드의 영향을 받습니다. 권한을 허용해도 알림이 반드시 전달되지는 않습니다.",
                if windows { "Windows 설정" } else { "시스템 권한" }
            ),
        ));
        if let Some(detail) = availability_detail(self.delivers, Sender::CURRENT) {
            notifications = notifications.detail(detail);
        }
        let mut permission = Row::new("운영체제 알림 권한").detail(status_label(status, windows));
        if let Some(detail) = status_detail(status, windows) {
            permission = permission.detail(detail);
        }
        if status == Status::NotDetermined {
            if windows {
                permission = permission
                    .control(Hint::new(
                        "시험 알림",
                        "시험 알림을 한 번 보내 연결을 확인합니다.",
                    ))
                    .control(
                        Button::new("notification-test")
                            .outline()
                            .small()
                            .label("시험 알림")
                            .accessibility_label("시험 알림으로 연결 확인")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.test_notification(cx)
                            })),
                    );
            } else if prompt {
                permission = permission.control(Hint::new(
                    "권한 요청",
                    "누를 때만 운영체제 권한 요청 창이 뜹니다.",
                ));
            }
        }
        if prompt {
            permission = permission.control(
                Button::new("notification-permission")
                    .outline()
                    .small()
                    .label("권한 요청")
                    .accessibility_label("운영체제 알림 권한 요청")
                    .disabled(busy || status == Status::Unavailable)
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.request_permission(cx)),
                    ),
            );
        }
        permission = permission.control(refresh_button(
            "notification-refresh",
            "알림 권한 상태 새로고침",
            busy,
            palette.secondary,
            cx,
        ));
        let group = Group::new("proactive-notifications")
            .row(
                notifications.control(
                    Switch::new("notifications-enabled")
                        .checked(settings.notifications_enabled)
                        .disabled(
                            busy || notifications_locked(
                                Sender::CURRENT,
                                settings.notifications_enabled,
                                self.delivers,
                                status,
                            ),
                        )
                        .accessibility_label("알림 활성화")
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            let enabled = *checked;
                            this.save(move |settings| settings.notifications_enabled = enabled, cx)
                        })),
                ),
            )
            .row(permission)
            .row(Row::new("알림 민감도").control(trailing_select(
                &sensitivity,
                SENSITIVITY_WIDTH,
                "알림 민감도",
                busy || !settings.notifications_enabled,
            )))
            .row(
                Row::new("방해 금지 시간")
                    .hint(Hint::new(
                        "방해 금지 시간",
                        "이 시간의 알림은 끝난 뒤에 보냅니다. 자정을 넘겨도 됩니다.",
                    ))
                    .control(
                        // `.time-range`
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .text_color(palette.secondary)
                            .child(start)
                            .child(div().child("–"))
                            .child(end),
                    )
                    .control(
                        Switch::new("quiet-hours")
                            .checked(quiet.enabled)
                            .disabled(busy)
                            .accessibility_label("방해 금지 시간")
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                let enabled = *checked;
                                this.save(
                                    move |settings| settings.quiet_hours.enabled = enabled,
                                    cx,
                                )
                            })),
                    ),
            );
        div()
            .v_flex()
            .mt(px(14.))
            .section("notification-controls", group)
            .when(!self.compact, |part| {
                part.section("notification-history", self.history(window, cx))
            })
    }

    /// 알림 기록 (`#notification-history-title` and its list).
    fn history(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.open_focus.prune(window);
        let palette = *theme::palette(cx);
        let mut title = group_heading(
            "알림 기록",
            Some(Hint::new("알림 기록", HISTORY_HINT)),
            Some(&self.history_focus),
        );
        if std::mem::take(&mut self.reveal) {
            title = title.relative().child(self.reveal_target(window));
        }
        let mut part = div().v_flex().section("history-title", title);
        if self.history.is_empty() {
            // `.group-empty`
            return part.section(
                "history-empty",
                a11y::text_node(
                    div().px(px(4.)).py(px(2.)).text_color(palette.muted),
                    "알림 기록이 없습니다.",
                ),
            );
        }
        let shown = if self.show_all_history {
            self.history.len()
        } else {
            self.history.len().min(HISTORY_PREVIEW)
        };
        let history_busy = self.history_busy;
        let rows = self.history[..shown].iter().map(|item| {
            let activation = row_activation(item);
            let mut row = Row::new(item.title.clone()).detail(format!(
                "{} · {}",
                history_label(item),
                local_timestamp(Some(&item.event.created_at), "기록 없음", self.clock)
            ));
            if let Some(error) = &item.event.error {
                row = row.detail(error.clone());
            }
            if let Some(reason) = &item.event.reason {
                row = row.detail(reason.clone());
            }
            let focus = self.open_focus.get(item.event.id, cx);
            row.control(Preview::new(
                ("history-open-preview", item.event.id as u64),
                Subject::Notice(item.event.document_id),
                self.clock,
                &focus,
                Button::new(("history-open", item.event.id as usize))
                    .track_focus(&focus)
                    .link()
                    .role(Role::Button)
                    .label("열기")
                    .accessibility_label(format!("{} 공지 열기", item.title))
                    .disabled(history_busy)
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        cx.emit(PaneEvent::Open(activation.clone()))
                    })),
            ))
        });
        part = part.section(
            "history-list",
            Group::new("proactive-history").list("알림 기록").rows(rows),
        );
        let total = self.history.len();
        let all = self.show_all_history;
        // `.group-footer`
        part.section(
            "history-footer",
            div()
                .h_flex()
                .justify_end()
                .gap(px(14.))
                .mt(px(8.))
                .when(total > HISTORY_PREVIEW, |footer| {
                    footer.child(
                        Button::new("history-all")
                            .link()
                            .role(Role::Button)
                            .label(if all {
                                "최근 기록만 보기".to_owned()
                            } else {
                                format!("모두 보기 ({total}개)")
                            })
                            .aria_expanded(all)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.show_all_history = !this.show_all_history;
                                cx.notify();
                            })),
                    )
                })
                .child(
                    Button::new("history-clear")
                        .link()
                        .role(Role::Button)
                        .loading(history_busy)
                        .label(if history_busy {
                            "기록을 비우는 중…"
                        } else {
                            "알림 기록 비우기"
                        })
                        .disabled(history_busy)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.clear_history(window, cx)
                        })),
                ),
        )
    }

    /// Measures the 알림 기록 heading as it is painted, then on the next
    /// frame scrolls the page so it sits at the top (as far as the page
    /// scrolls) and focuses it.
    fn reveal_target(&self, window: &mut Window) -> impl IntoElement {
        let target = Rc::new(Cell::new(None::<Bounds<Pixels>>));
        let measured = target.clone();
        let scroll = self.scroll.clone();
        let focus = self.history_focus.clone();
        window.on_next_frame(move |window, cx| {
            if let Some(bounds) = target.get() {
                let offset = scroll.offset();
                let max = scroll.max_offset();
                // Offsets grow more negative as the page scrolls down.
                let mut top = offset.y - (bounds.top() - scroll.bounds().top());
                if top < -max.y {
                    top = -max.y;
                }
                if top > px(0.) {
                    top = px(0.);
                }
                scroll.set_offset(point(offset.x, top));
                window.refresh();
            }
            focus.focus(window, cx);
        });
        canvas(
            move |bounds, _, _| measured.set(Some(bounds)),
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }
}

/// `.row-icon` with the refresh mark, which reads everything again.
fn refresh_button(
    id: &'static str,
    label: &'static str,
    busy: bool,
    color: Rgba,
    cx: &mut Context<ProactivePane>,
) -> impl IntoElement {
    Button::new(id)
        .ghost()
        .small()
        .text_color(color)
        .icon(icon(Name::Refresh).size(px(15.)))
        .accessibility_label(label)
        .disabled(busy)
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.load(cx);
            cx.notify();
        }))
}

impl Render for ProactivePane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(from) = self.cleared_from.take() {
            if from.unmoved(window, cx) && !self.compact {
                a11y::focus(&self.history_focus, window, cx);
            }
        }
        let palette = *theme::palette(cx);
        let loaded = self.data.is_some() && self.lifecycle.is_some();
        let body = if self.loading {
            // `.loading`
            div()
                .child(
                    a11y::live_status(
                        ("proactive-loading", self.part as usize),
                        "설정을 불러오는 중입니다…",
                    )
                    .pb(px(25.))
                    .text_size(px(12.))
                    .text_color(palette.secondary),
                )
                .into_any_element()
        } else if loaded {
            match self.part {
                Part::Background => self.background(window, cx).into_any_element(),
                Part::Notifications => self.notifications(window, cx).into_any_element(),
            }
        } else {
            div()
                .child(
                    Button::new(("proactive-retry", self.part as usize))
                        .link()
                        .role(Role::Button)
                        .label("다시 시도")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.load(cx);
                            cx.notify();
                        })),
                )
                .into_any_element()
        };
        div()
            .v_flex()
            // `.archive-error` (`role="alert"`)
            .when_some(self.error.clone(), |part, error| {
                part.section(
                    "proactive-error",
                    a11y::alert(("proactive-error", self.part as usize), error)
                        .py(px(10.))
                        .text_size(px(12.))
                        .line_height(relative(1.8))
                        .text_color(palette.danger),
                )
            })
            .section("proactive-body", body)
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`, which brings GPUI's `test` attribute.
    use super::{
        availability_detail, confirm_failed, delivers, history_label, local_timestamp_in,
        login_detail, merged, notifications_locked, outcome_label, row_activation, scheduler_error,
        scheduler_line_in, status, status_detail, status_label, tray_name, Authorization,
        ClockFormat, NotificationSensitivity, ProactiveEventKind, ProactiveEventState,
        ProactiveHistoryItem, ProactiveSchedulerStatus, ProactiveSettings, QuietHours,
        SchedulerOutcome, Sender, Status, INTERVALS, SENSITIVITIES,
    };
    use jiff::tz::{Offset, TimeZone};
    use rhythm_core::storage::proactive::ProactiveEvent;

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
            Some("시스템 설정의 알림에서 Rhythm을 허용한 뒤 새로고침하세요.")
        );
        assert_eq!(
            status_detail(Status::Denied, true),
            Some("Windows 설정 → 시스템 → 알림에서 Rhythm을 허용한 뒤 새로고침하세요.")
        );
        assert_eq!(
            status_detail(Status::Unavailable, false),
            Some("이 환경에서는 권한을 확인할 수 없습니다.")
        );
        assert_eq!(
            status_detail(Status::Unavailable, true),
            Some("Windows 알림 상태를 확인할 수 없습니다. Windows 알림 설정을 확인하세요.")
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
            (Suppressed, "기준 미달"),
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
                (NotificationSensitivity::Interested, "관심 분야 공지"),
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
}
