//! 알림·백그라운드 (#351) has two parts. Each [`ProactivePane`] loads on its
//! own. The background part holds 시작과 종료 (the lifecycle switches); the
//! notifications part the 알림 switch, the OS authorization, sensitivity,
//! quiet hours and 알림 기록. The 사이버캠퍼스 pane reuses a third part,
//! [`Part::Sync`], for its automatic check switch and interval (#742 C5).
//! `compact` (the setup flow's) leaves out 알림 기록.
//!
//! A snapshot can hand over a notification click that core kept for a UI
//! that had not subscribed yet; the pane passes it to the window
//! ([`PaneEvent::Activation`]), which routes a click only once.

use super::widgets::Choice;
use crate::{
    a11y, backend::Backend, calendar::time_field::TimeField, clock::ClockFormat, dialog,
    reader::archive_error,
};
use gpui_kit::{component::select::SelectState, *};
use model::{
    confirm_failed, delivers, merged, requests_on_enable, status, Sender, Status, CLEAR_DETAIL,
    CLEAR_QUESTION, HISTORY_CLEARED, HISTORY_LIMIT, LIFECYCLE_SAVED, PERMISSION_GRANTED,
    TEST_NOT_SENT, TEST_SENT,
};
use rhythm_core::{
    notification::permission::{Authorization, NotificationConnectionResult},
    proactive::{NotificationActivation, ProactiveSnapshot},
    storage::proactive::{NotificationSensitivity, ProactiveHistoryItem, ProactiveSettings},
};

mod model;
#[cfg(test)]
mod tests;
mod view;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Background,
    Notifications,
    /// The Cybercampus pane's 자동 확인 section.
    Sync,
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
    /// Whether 알림 기록 also lists the notices it suppressed (#742 SET-10).
    show_suppressed: bool,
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
    /// 알림 기록's heading.
    history_focus: FocusHandle,
    /// Each history row's 열기, which shows a hover preview of its notice.
    open_focus: a11y::Handles<i64>,
    /// The focus when 알림 기록 비우기 was pressed, once the history is
    /// cleared: the button goes with the rows, so focus moves to the
    /// heading unless the user has moved it.
    cleared_from: Option<a11y::Opener>,
}

impl ProactivePane {
    pub(crate) fn new(
        part: Part,
        compact: bool,
        clock: ClockFormat,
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
            show_suppressed: false,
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
            cleared_from: None,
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

    /// The 알림 switch. Turning notifications on on macOS while the
    /// permission has not been decided sends the permission request in the
    /// same press (#742 SET-9): it is the person's own press, so macOS may
    /// show its prompt. A refused save asks nothing.
    fn set_notifications(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if !requests_on_enable(Sender::CURRENT, enabled, self.permission_status()) {
            self.save(move |settings| settings.notifications_enabled = enabled, cx);
            return;
        }
        if self.data.is_none() || !self.begin(cx) {
            return;
        }
        let launch_at_login = self
            .lifecycle
            .as_ref()
            .map(|lifecycle| lifecycle.stored.launch_at_login);
        let task = cx.global::<Backend>().run(move |app| async move {
            let mut current = app.proactive().snapshot().await?;
            let pending = current.pending_activation.take();
            let settings = merged(
                current.settings,
                |settings| settings.notifications_enabled = enabled,
                launch_at_login,
            );
            let saved = app.proactive().save(settings).await;
            let permission = match &saved {
                Ok(_) => Some(app.proactive().request_permission().await),
                Err(_) => None,
            };
            Ok((pending, saved, permission))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok((pending, saved, permission)) => {
                        if let Some(activation) = pending {
                            cx.emit(PaneEvent::Activation(activation));
                        }
                        match saved {
                            Ok(snapshot) => {
                                this.adopt(snapshot, None, cx);
                                let notice = permission.and_then(|result| {
                                    let granted = this.apply_request(result);
                                    (this.error.is_none())
                                        .then_some(granted.unwrap_or(super::SAVED))
                                });
                                if let Some(notice) = notice {
                                    cx.emit(PaneEvent::Notice(Some(notice.into())));
                                }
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

    /// Takes a permission request's answer: a prompt still open waits for
    /// its answer, a failed request reads as unavailable and reports its
    /// error, and a granted permission returns its notice.
    fn apply_request(
        &mut self,
        result: Result<NotificationConnectionResult, String>,
    ) -> Option<&'static str> {
        match result {
            Ok(result) if result.answer_pending() => {
                self.awaiting_answer = true;
                None
            }
            Ok(result) => {
                self.awaiting_answer = false;
                self.authorization = Some(result.status());
                (status(self.authorization) == Status::Granted).then_some(PERMISSION_GRANTED)
            }
            Err(error) => {
                self.awaiting_answer = false;
                self.authorization = Some(Authorization::Unavailable);
                self.fail(&error);
                None
            }
        }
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
                // The prompt may still be open: the status stays as last
                // read, and the next read shows the answer.
                if let Some(notice) = this.apply_request(result) {
                    cx.emit(PaneEvent::Notice(Some(notice.into())));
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
        let answer = dialog::confirm_with_error(
            CLEAR_QUESTION,
            CLEAR_DETAIL,
            "기록 비우기",
            dialog::Kind::Destructive,
            window,
            cx,
        );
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
}
