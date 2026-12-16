//! The configured updater rows in 데이터 및 정보.
use super::{
    data::about_row,
    widgets::{Group, Hint, Row},
};
use crate::{
    a11y,
    backend::Backend,
    dialog, progress, states, theme,
    updater::{self, Pending},
    window::set_update_announcement,
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        switch::Switch,
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::app::{App as Rhythm, UpdateInfo, UpdateProgress as Progress};
use std::{future::Future, sync::Arc};
use tokio::sync::mpsc;

const CHECK_HINT: &str = "GitHub에서 새 버전을 받아 서명을 확인한 뒤 설치할지 묻습니다.";
const AUTO: &str = "자동으로 업데이트 확인";
const AUTO_HINT: &str = "앱이 켜져 있으면 하루에 한 번 새 버전을 확인합니다. 내려받기와 설치는 직접 선택할 때만 진행합니다.";
const INSTALL: &str = "설치 및 다시 시작";
const CONFIRM_STAGED: &str = "업데이트를 설치하고 앱을 다시 시작할까요?";
const CONFIRM_DOWNLOADED: &str = "업데이트를 지금 설치하고 앱을 다시 시작할까요?";
const DOWNLOADED_DETAIL: &str =
    "업데이트를 내려받았습니다. 취소해도 앱을 종료하기 전까지는 설치할 수 있습니다.";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    Refreshing,
    Checking,
    SavingPreference,
    Downloading(Option<Progress>),
    Confirming,
    Restarting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpdateAction {
    Load,
    SavePreference(bool),
    Check,
    Download,
    Install,
}

struct UpdateError {
    action: UpdateAction,
    message: String,
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct TestUpdateActions {
    pub(crate) attempts: Vec<UpdateAction>,
    pub(crate) fail: Vec<UpdateAction>,
}

#[cfg(test)]
impl Global for TestUpdateActions {}

fn run<T, Fut>(
    cx: &mut App,
    _action: UpdateAction,
    call: impl FnOnce(Arc<Rhythm>) -> Fut + Send + 'static,
) -> impl Future<Output = Result<T, String>> + 'static
where
    Fut: Future<Output = Result<T, String>> + Send + 'static,
    T: Send + 'static,
{
    #[cfg(test)]
    let fail = cx.has_global::<TestUpdateActions>() && {
        let script = cx.global_mut::<TestUpdateActions>();
        script.attempts.push(_action);
        if script.fail.first() == Some(&_action) {
            script.fail.remove(0);
            true
        } else {
            false
        }
    };
    cx.global::<Backend>().run(move |app| async move {
        #[cfg(test)]
        if fail {
            return Err("테스트 업데이트 작업 오류".into());
        }
        call(app).await
    })
}

fn auto_check_row(
    enabled: Option<bool>,
    busy: bool,
    on_click: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Row {
    Row::new(AUTO).hint(Hint::new(AUTO, AUTO_HINT)).control(
        Switch::new("update-auto")
            .checked(enabled.unwrap_or(false))
            .disabled(busy || enabled.is_none())
            .accessibility_label(AUTO)
            .on_click(on_click),
    )
}

/// A failed action's alert with 다시 시도.
fn error_box(
    message: &str,
    busy: bool,
    on_retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> a11y::Live {
    states::error_line(
        "update-error",
        format!("업데이트를 완료하지 못했습니다\n{message}"),
        Some(
            states::retry("update-retry")
                .disabled(busy)
                .on_click(on_retry),
        ),
        theme::palette(cx),
    )
}

/// The setup row saves through the same preference as Settings. Errors keep
/// the last displayed value so the user can try the switch again, and show
/// with 다시 시도 as in Settings.
#[derive(Default)]
pub(crate) struct SetupUpdatePreference {
    enabled: Option<bool>,
    busy: bool,
    error: Option<UpdateError>,
}

impl SetupUpdatePreference {
    pub(crate) fn load(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.enabled = None;
        let read = run(cx, UpdateAction::Load, |app| async move {
            app.updater().auto_check().map(|state| state.enabled)
        });
        self.apply(UpdateAction::Load, read, cx);
    }

    fn save(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.busy || self.enabled.is_none() {
            return;
        }
        let save = run(
            cx,
            UpdateAction::SavePreference(enabled),
            move |app| async move { app.settings().set_update_check(enabled) },
        );
        self.apply(UpdateAction::SavePreference(enabled), save, cx);
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        match self.error.as_ref().map(|error| error.action) {
            Some(UpdateAction::SavePreference(enabled)) => self.save(enabled, cx),
            Some(_) => self.load(cx),
            None => {}
        }
    }

    fn apply(
        &mut self,
        action: UpdateAction,
        change: impl Future<Output = Result<bool, String>> + 'static,
        cx: &mut Context<Self>,
    ) {
        self.busy = true;
        self.error = None;
        cx.spawn(async move |this, cx| {
            let result = change.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(enabled) => this.enabled = Some(enabled),
                    Err(message) => this.error = Some(UpdateError { action, message }),
                }
                this.busy = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for SetupUpdatePreference {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let error = self.error.as_ref().map(|error| {
            error_box(
                &error.message,
                self.busy,
                cx.listener(|this, _: &ClickEvent, _, cx| this.retry(cx)),
                cx,
            )
            // Inside the settings group, clear of its bottom border.
            .mb(px(8.))
        });
        div()
            .v_flex()
            .child(auto_check_row(
                self.enabled,
                self.busy,
                cx.listener(|this, checked: &bool, _, cx| this.save(*checked, cx)),
            ))
            .children(error)
    }
}

#[derive(Default)]
pub(super) struct UpdatePane {
    enabled: Option<bool>,
    checked: bool,
    available: Option<UpdateInfo>,
    pending: Option<Arc<Pending>>,
    phase: Phase,
    error: Option<UpdateError>,
    /// 업데이트 확인… in the app menu asked for a check, which starts once
    /// the pane has read the updater's state.
    check_requested: bool,
}

// The window can close to the tray while a package is staged. Keep its view
// state for the process lifetime so opening Settings again can still install it.
struct UpdateSettings(Entity<UpdatePane>);
impl Global for UpdateSettings {}

pub(super) fn pane(opened: bool, cx: &mut App) -> Option<Entity<UpdatePane>> {
    if !cx.global::<Backend>().app.updater().configured() {
        return None;
    }
    let view = cx
        .try_global::<UpdateSettings>()
        .map(|settings| settings.0.clone())
        .unwrap_or_else(|| {
            let view = cx.new(|_| UpdatePane::default());
            cx.set_global(UpdateSettings(view.clone()));
            view
        });
    if opened {
        view.update(cx, UpdatePane::refresh);
    }
    Some(view)
}

/// 업데이트 확인… in the app menu: the same check as the pane's 업데이트
/// 확인 button, as soon as the pane knows the updater's state. Nothing
/// starts while another update action runs or a package waits to install;
/// the pane shows that state instead.
pub(crate) fn request_check(cx: &mut App) {
    if let Some(view) = pane(false, cx) {
        view.update(cx, |this, cx| {
            this.check_requested = true;
            this.run_requested_check(cx);
        });
    }
}

pub(crate) fn available(info: UpdateInfo, cx: &mut App) {
    if let Some(view) = cx
        .try_global::<UpdateSettings>()
        .map(|settings| settings.0.clone())
    {
        view.update(cx, |this, cx| {
            if matches!(
                this.phase,
                Phase::Idle | Phase::Refreshing | Phase::SavingPreference
            ) && this.pending.is_none()
            {
                this.available = Some(info);
                cx.notify();
            }
        });
    }
}

impl UpdatePane {
    fn run_requested_check(&mut self, cx: &mut Context<Self>) {
        if !self.check_requested {
            return;
        }
        match self.phase {
            Phase::Idle if self.enabled.is_some() => {
                self.check_requested = false;
                self.check(cx);
            }
            // Waits for the first read, which opening the pane starts.
            Phase::Idle | Phase::Refreshing => {}
            _ => self.check_requested = false,
        }
    }

    fn fail(&mut self, action: UpdateAction, message: String) {
        self.error = Some(UpdateError { action, message });
    }

    fn retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.error.as_ref().map(|error| error.action) {
            Some(UpdateAction::Load) => self.refresh(cx),
            Some(UpdateAction::SavePreference(enabled)) => self.set_auto_check(enabled, cx),
            Some(UpdateAction::Check) => self.check(cx),
            Some(UpdateAction::Download) => self.download(window, cx),
            Some(UpdateAction::Install) => self.install(window, cx),
            None => {}
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.phase != Phase::Idle {
            return;
        }
        self.phase = Phase::Refreshing;
        if self
            .error
            .as_ref()
            .is_some_and(|error| error.action == UpdateAction::Load)
        {
            self.error = None;
        }
        let previous = self.available.clone();
        let read = run(cx, UpdateAction::Load, |app| async move {
            app.updater().auto_check()
        });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(state) => {
                        this.enabled = Some(state.enabled);
                        // Prefer an UpdateAvailable event delivered while the read ran.
                        if this.pending.is_none() && this.available == previous {
                            this.available = state.available;
                        }
                    }
                    Err(error) => {
                        this.check_requested = false;
                        this.fail(UpdateAction::Load, error);
                    }
                }
                this.phase = Phase::Idle;
                this.run_requested_check(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        if self.phase != Phase::Idle || self.pending.is_some() || self.enabled.is_none() {
            return;
        }
        self.phase = Phase::Checking;
        self.checked = false;
        self.available = None;
        self.error = None;
        let check = run(cx, UpdateAction::Check, |app| async move {
            app.updater().check().await
        });
        cx.spawn(async move |this, cx| {
            let result = check.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(available) => {
                        set_update_announcement(available.clone(), cx);
                        this.available = available;
                        this.checked = true;
                    }
                    Err(error) => this.fail(UpdateAction::Check, error),
                }
                this.phase = Phase::Idle;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn set_auto_check(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.phase != Phase::Idle || self.enabled.is_none() {
            return;
        }
        self.phase = Phase::SavingPreference;
        self.error = None;
        let save = run(
            cx,
            UpdateAction::SavePreference(enabled),
            move |app| async move { app.settings().set_update_check(enabled) },
        );
        cx.spawn(async move |this, cx| {
            let result = save.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(enabled) => this.enabled = Some(enabled),
                    Err(error) => this.fail(UpdateAction::SavePreference(enabled), error),
                }
                this.phase = Phase::Idle;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            self.install(window, cx);
        } else {
            self.download(window, cx);
        }
    }

    fn install(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.phase != Phase::Idle || self.pending.is_none() {
            return;
        }
        let answer = dialog::confirm(
            CONFIRM_STAGED,
            "",
            INSTALL,
            dialog::Kind::Normal,
            window,
            cx,
        );
        self.confirm_install(answer, cx);
    }

    fn download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.phase != Phase::Idle
            || self.available.is_none()
            || self.pending.is_some()
            || self.enabled.is_none()
        {
            return;
        }
        let window = window.window_handle();
        self.phase = Phase::Downloading(None);
        self.error = None;
        let (send, mut updates) = mpsc::unbounded_channel();
        let download = run(cx, UpdateAction::Download, move |app| async move {
            app.updater()
                .download(|progress| {
                    let _ = send.send(progress);
                })
                .await
        });
        cx.spawn(async move |this, cx| {
            tokio::pin!(download);
            let result = loop {
                tokio::select! {
                    biased;
                    result = &mut download => break result,
                    Some(progress) = updates.recv() => {
                        let _ = this.update(cx, |this, cx| {
                            this.phase = Phase::Downloading(Some(progress));
                            cx.notify();
                        });
                    }
                }
            };
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(staged) => {
                        let pending = Arc::new(Pending::from(staged));
                        set_update_announcement(Some(pending.info.clone()), cx);
                        this.available = Some(pending.info.clone());
                        this.pending = Some(pending);
                        this.phase = Phase::Idle;
                        if let Ok(answer) = window.update(cx, |_, window, cx| {
                            dialog::confirm(
                                CONFIRM_DOWNLOADED,
                                DOWNLOADED_DETAIL,
                                INSTALL,
                                dialog::Kind::Normal,
                                window,
                                cx,
                            )
                        }) {
                            this.confirm_install(answer, cx);
                        }
                    }
                    Err(error) => {
                        this.fail(UpdateAction::Download, error);
                        this.phase = Phase::Idle;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn confirm_install(
        &mut self,
        answer: impl std::future::Future<Output = bool> + 'static,
        cx: &mut Context<Self>,
    ) {
        self.phase = Phase::Confirming;
        self.error = None;
        cx.spawn(async move |this, cx| {
            let accepted = answer.await;
            let Ok(Some(install)) = this.update(cx, |this, cx| {
                if !accepted {
                    this.phase = Phase::Idle;
                    cx.notify();
                    return None;
                }
                let pending = this.pending.clone()?;
                this.phase = Phase::Restarting;
                cx.notify();
                Some(run(cx, UpdateAction::Install, move |app| {
                    updater::install_and_restart(app, pending)
                }))
            }) else {
                return;
            };
            match install.await {
                Ok(()) => cx.update(|cx| cx.quit()),
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.fail(UpdateAction::Install, error);
                        this.phase = Phase::Idle;
                        cx.notify();
                    });
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn status(&self) -> Option<String> {
        Some(match self.phase {
            Phase::Downloading(Some(Progress::Downloading {
                downloaded,
                total: Some(total),
            })) if total > 0 => {
                let percent = (downloaded as f64 / total as f64 * 100.).round();
                format!("다운로드 중 · {percent:.0}%")
            }
            Phase::Downloading(Some(Progress::Verifying)) => "서명 확인 중…".into(),
            Phase::Downloading(_) => "다운로드 중…".into(),
            Phase::Restarting => "앱을 다시 시작합니다…".into(),
            _ if self.pending.is_some() => "업데이트를 설치할 준비가 됐습니다.".into(),
            _ => return None,
        })
    }

    fn update_row(&self, info: &UpdateInfo, cx: &mut Context<Self>) -> Row {
        let busy = self.phase != Phase::Idle;
        let running = matches!(
            self.phase,
            Phase::Downloading(_) | Phase::Confirming | Phase::Restarting
        );
        let label = if running {
            "업데이트 중…"
        } else if self.pending.is_some() {
            INSTALL
        } else {
            "다운로드 및 설치"
        };
        let progress = match self.phase {
            Phase::Downloading(None | Some(Progress::Downloading { .. })) => {
                let bar = progress::Progress::new("update-progress", "업데이트 다운로드");
                Some(match self.phase {
                    Phase::Downloading(Some(Progress::Downloading {
                        downloaded,
                        total: Some(total),
                    })) if total > 0 => bar.value(downloaded as f64, total as f64),
                    _ => bar,
                })
            }
            _ => None,
        };
        Row::new(format!("새 버전 {}", info.version))
            .detail(
                info.notes
                    .as_deref()
                    .unwrap_or("설치할 수 있는 새 버전입니다.")
                    .to_owned(),
            )
            .stacked()
            .control(
                div()
                    .v_flex()
                    .items_start()
                    .gap(px(6.))
                    .children(self.status().map(|text| status("update-status", text, cx)))
                    .children(progress.map(|bar| div().w(px(250.)).max_w_full().child(bar)))
                    .child(
                        Button::new("update-install")
                            .primary()
                            .small()
                            .label(label)
                            .disabled(busy || (self.pending.is_none() && self.enabled.is_none()))
                            .loading(running)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.update(window, cx)
                            })),
                    ),
            )
    }
}

fn status(id: &'static str, text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    a11y::live_status(id, text)
        .text_size(px(12.))
        .text_color(theme::palette(cx).secondary)
}

impl Render for UpdatePane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.phase != Phase::Idle;
        let checking = self.phase == Phase::Checking;
        let check = Row::new("앱 업데이트")
            .hint(Hint::new("앱 업데이트", CHECK_HINT))
            .control(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .when(self.checked && self.available.is_none(), |row| {
                        row.child(status("update-current", "최신 버전입니다.", cx))
                    })
                    .child(
                        Button::new("update-check")
                            .outline()
                            .small()
                            .label(if checking {
                                "확인 중…"
                            } else {
                                "업데이트 확인"
                            })
                            .loading(checking)
                            .disabled(busy || self.pending.is_some() || self.enabled.is_none())
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.check(cx))),
                    ),
            );
        let auto = auto_check_row(
            self.enabled,
            busy,
            cx.listener(|this, checked: &bool, _, cx| this.set_auto_check(*checked, cx)),
        );
        let available = self
            .available
            .as_ref()
            .map(|info| self.update_row(info, cx));
        let error = self.error.as_ref().map(|error| {
            error_box(
                &error.message,
                busy,
                cx.listener(|this, _: &ClickEvent, window, cx| this.retry(window, cx)),
                cx,
            )
        });
        div()
            .v_flex()
            .child(
                Group::new("data-about")
                    .row(about_row(cx))
                    .row(check)
                    .row(auto)
                    .rows(available),
            )
            .children(error)
    }
}
