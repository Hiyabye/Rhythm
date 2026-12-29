//! The first-run setup flow (#351). While `Snapshot.onboarding_completed` is false,
//! or after 설정 › 일반 › 초기 설정 [다시 실행], it replaces the whole main
//! window, sidebar included. Its steps are the core ones framing those of
//! the enabled extensions; each control saves through the same path as its
//! settings pane, so leaving midway loses nothing. 나중에 설정하기 and 시작하기
//! call `complete_onboarding`, which a rerun never undoes.
//!
//! The state lives in [`Setup`], held by the window; the window renders it
//! and owns its pane entities, so their saves, notices and clicks take the
//! window's usual paths.

use crate::{
    backend::Backend,
    nav::{Page, Pane, Route, RoutedClicks},
    reader::archive_error,
    settings::{
        boards::SourcesPane,
        personalization::PersonalizationPane,
        proactive::{Part, ProactivePane},
        SetupUpdatePreference,
    },
    window::MainWindow,
};
use gpui_kit::*;
use model::{direction, position, steps, Requests, Step, StepId, AI_POLL};
use rhythm_core::{
    app::AiSnapshot,
    archive::model::{SourceInfo, SyncMode},
    extensions,
    shell::Event,
    storage::proactive::ProactiveSettings,
};

pub(crate) use model::opens;

mod model;
#[cfg(test)]
mod tests;
mod view;

/// The setup flow's state while it shows.
pub(crate) struct Setup {
    /// Tracked by id, so turning extensions on or off on the 기능 step keeps
    /// the place.
    current: StepId,
    /// The side the step slid in from, and a key that changes with each
    /// step so its entry animates again.
    direction: f32,
    key: u64,
    heading: FocusHandle,
    focus_heading: bool,
    scroll: ScrollHandle,
    /// The step that was entered last; a different one is entered anew.
    entered: Option<StepId>,
    update_preference: Option<Entity<SetupUpdatePreference>>,
    /// The steps' panes, made when their step shows.
    sources: Option<(Entity<SourcesPane>, Subscription)>,
    personalization: Option<(Entity<PersonalizationPane>, Subscription)>,
    proactive: Option<(Entity<ProactivePane>, Subscription)>,
    /// The AI step: its last snapshot (kept for the summary), whether an
    /// install runs, its error, the read order and the poll that runs
    /// only while the step shows.
    ai: Option<AiSnapshot>,
    ai_busy: bool,
    ai_error: Option<SharedString>,
    requests: Requests,
    ai_poll: Option<Task<()>>,
    /// Counts the AI step's visits; a read from an earlier one is dropped.
    ai_visit: u64,
    /// The summary's reads and 사이버캠퍼스 가져오기. The boards are
    /// `None` until this visit's read lands, and after it failed.
    sources_list: Option<Vec<SourceInfo>>,
    proactive_settings: Option<ProactiveSettings>,
    summary_error: Option<SharedString>,
    sync_message: Option<SharedString>,
    sync_busy: bool,
    finishing: bool,
}

impl Setup {
    /// The notifications step's pane while that step shows.
    pub(crate) fn notifications_pane(&self) -> Option<&Entity<ProactivePane>> {
        self.proactive
            .as_ref()
            .filter(|_| self.current == StepId::Notifications)
            .map(|(pane, _)| pane)
    }

    pub(crate) fn new(cx: &mut App) -> Self {
        Self {
            current: StepId::Start,
            direction: 1.,
            key: 0,
            heading: cx.focus_handle(),
            focus_heading: true,
            scroll: ScrollHandle::new(),
            entered: None,
            update_preference: None,
            sources: None,
            personalization: None,
            proactive: None,
            ai: None,
            ai_busy: false,
            ai_error: None,
            requests: Requests::default(),
            ai_poll: None,
            ai_visit: 0,
            sources_list: None,
            proactive_settings: None,
            summary_error: None,
            sync_message: None,
            sync_busy: false,
            finishing: false,
        }
    }
}

impl MainWindow {
    /// 초기 설정 [다시 실행]: the flow from its first step;
    /// the settings stay as they are.
    pub(crate) fn open_setup(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.set_notice(None);
        self.setup = Some(Setup::new(cx));
        cx.notify();
    }

    /// 오늘's 초기 설정 이어서 하기: the flow from 기능, past the welcome
    /// already seen, so choosing a source is the first thing it asks.
    pub(crate) fn resume_setup(&mut self, cx: &mut Context<Self>) {
        self.open_setup(cx);
        if let Some(setup) = self.setup.as_mut() {
            setup.current = StepId::Extensions;
        }
    }

    /// 나중에 설정하기 and 시작하기: marks the setup done, then 오늘
    /// in the normal shell, and the clicks kept meanwhile.
    fn finish_setup(&mut self, cx: &mut Context<Self>) {
        let Some(setup) = self.setup.as_mut().filter(|setup| !setup.finishing) else {
            return;
        };
        setup.finishing = true;
        self.error = None;
        let task = cx
            .global::<Backend>()
            .run(|app| async move { app.settings().complete_onboarding().await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(snapshot) => {
                        this.snapshot = Some(snapshot);
                        this.setup = None;
                        this.navigate(Page::Today, String::new(), String::new(), cx);
                        this.sync_reader(cx);
                        this.replay_after_setup(cx);
                    }
                    Err(error) => {
                        if let Some(setup) = this.setup.as_mut() {
                            setup.finishing = false;
                        }
                        this.error = Some(crate::window::ShellError {
                            title: "초기 설정을 마치지 못했습니다",
                            message: archive_error(&error).into(),
                            read: false,
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn setup_steps(&self) -> Vec<&'static Step> {
        steps(&self.enabled())
    }

    /// The step shown now and its place.
    fn setup_step(&self) -> Option<(usize, &'static Step)> {
        let setup = self.setup.as_ref()?;
        let steps = self.setup_steps();
        let index = position(&steps, setup.current);
        Some((index, steps[index]))
    }

    /// `go`: moves to step `next`, sliding in from that side, with the body
    /// back at its top and focus on the step's heading.
    fn setup_go(&mut self, next: usize, cx: &mut Context<Self>) {
        let steps = self.setup_steps();
        let Some(((index, _), setup)) = self.setup_step().zip(self.setup.as_mut()) else {
            return;
        };
        let Some(target) = steps.get(next) else {
            return;
        };
        setup.direction = direction(index, next);
        setup.current = target.id;
        setup.key += 1;
        setup.focus_heading = true;
        setup.scroll.set_offset(Point::default());
        cx.notify();
    }

    /// Moves to step `id`, if it shows.
    fn setup_go_to(&mut self, id: StepId, cx: &mut Context<Self>) {
        let index = self.setup_steps().iter().position(|step| step.id == id);
        if let Some(index) = index {
            self.setup_go(index, cx);
        }
    }

    /// Before each frame: makes the shown step's pane (a step entered anew
    /// drops the previous pane) and starts what a step
    /// does when it opens (the AI poll, the summary's reads).
    pub(crate) fn sync_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, step)) = self.setup_step() else {
            return;
        };
        let clock = self.clock();
        let proactive_enabled = self.enabled().contains(&extensions::PROACTIVE);
        let entered = self
            .setup
            .as_mut()
            .is_some_and(|setup| setup.entered.replace(step.id) != Some(step.id));
        let Some(setup) = self.setup.as_mut() else {
            return;
        };
        if entered {
            setup.sources = None;
            setup.personalization = None;
            setup.proactive = None;
            setup.ai_poll = None;
        }
        match step.id {
            StepId::Start if entered && cx.global::<Backend>().app.updater().configured() => {
                let preference = setup
                    .update_preference
                    .get_or_insert_with(|| cx.new(|_| SetupUpdatePreference::default()));
                preference.update(cx, SetupUpdatePreference::load);
            }
            StepId::Boards | StepId::Cybercampus => {
                let extension = if step.id == StepId::Boards {
                    extensions::NOTICES
                } else {
                    extensions::CYBERCAMPUS
                };
                if setup.sources.is_none() {
                    let pane = cx.new(|cx| SourcesPane::new(extension, true, clock, cx));
                    let pane_id = if step.id == StepId::Boards {
                        Pane::Boards
                    } else {
                        Pane::Cybercampus
                    };
                    let subscription = cx.subscribe(&pane, move |this, _, event, cx| {
                        this.boards_event(pane_id, event, cx)
                    });
                    setup.sources = Some((pane, subscription));
                }
                if let Some((pane, _)) = &setup.sources {
                    pane.update(cx, |pane, cx| pane.set_context(true, clock, cx));
                }
                if step.id == StepId::Cybercampus && proactive_enabled {
                    if setup.proactive.is_none() {
                        let pane = cx.new(|cx| ProactivePane::new(Part::Sync, true, clock, cx));
                        let subscription = cx
                            .subscribe(&pane, |this, _, event, cx| this.proactive_event(event, cx));
                        setup.proactive = Some((pane, subscription));
                    }
                    if let Some((pane, _)) = &setup.proactive {
                        pane.update(cx, |pane, cx| pane.set_clock(clock, cx));
                    }
                }
            }
            StepId::Interests => {
                if setup.personalization.is_none() {
                    let pane = cx.new(|cx| PersonalizationPane::new(true, window, cx));
                    let subscription = cx.subscribe(&pane, |this, _, event, cx| {
                        this.personalization_event(event, cx)
                    });
                    setup.personalization = Some((pane, subscription));
                }
            }
            StepId::Background | StepId::Notifications => {
                let part = if step.id == StepId::Background {
                    Part::Background
                } else {
                    Part::Notifications
                };
                if setup.proactive.is_none() {
                    let pane = cx.new(|cx| ProactivePane::new(part, true, clock, cx));
                    let subscription =
                        cx.subscribe(&pane, |this, _, event, cx| this.proactive_event(event, cx));
                    setup.proactive = Some((pane, subscription));
                }
                if let Some((pane, _)) = &setup.proactive {
                    pane.update(cx, |pane, cx| pane.set_clock(clock, cx));
                }
            }
            StepId::Ai if entered => {
                setup.ai_visit += 1;
                setup.requests = Requests::default();
                setup.ai_poll = Some(cx.spawn(async move |this, cx| loop {
                    cx.background_executor().timer(AI_POLL).await;
                    if this.update(cx, |this, cx| this.setup_ai_read(cx)).is_err() {
                        return;
                    }
                }));
                self.setup_ai_read(cx);
            }
            StepId::Done if entered => self.setup_summary_read(cx),
            _ => {}
        }
    }

    /// One AI read: shown unless a later read was shown first or the step
    /// was left.
    fn setup_ai_read(&mut self, cx: &mut Context<Self>) {
        let Some(setup) = self.setup.as_mut() else {
            return;
        };
        let request = setup.requests.issue();
        let visit = setup.ai_visit;
        let task = cx
            .global::<Backend>()
            .run(|app| async move { app.ai().snapshot().await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let Some(setup) = this
                    .setup
                    .as_mut()
                    .filter(|setup| setup.ai_visit == visit && setup.ai_poll.is_some())
                else {
                    return;
                };
                match result {
                    Ok(snapshot) => {
                        if setup.requests.accept(request) {
                            setup.ai = Some(snapshot);
                        }
                    }
                    Err(error) => {
                        if setup.requests.current(request) {
                            setup.ai_error = Some(archive_error(&error).into());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 설치 or 이어받기, the only way the setup flow starts a download.
    fn setup_install(&mut self, catalog_id: String, cx: &mut Context<Self>) {
        let Some(setup) = self.setup.as_mut().filter(|setup| !setup.ai_busy) else {
            return;
        };
        setup.ai_busy = true;
        setup.ai_error = None;
        let task = cx.global::<Backend>().run(move |app| async move {
            app.ai().install(catalog_id).await?;
            app.ai().snapshot().await
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let Some(setup) = this.setup.as_mut() else {
                    return;
                };
                setup.ai_busy = false;
                match result {
                    Ok(snapshot) => {
                        setup.requests.supersede();
                        setup.ai = Some(snapshot);
                    }
                    Err(error) => setup.ai_error = Some(archive_error(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The summary's reads when 완료 opens: the boards, and the proactive
    /// settings while that extension is on (core refuses them otherwise).
    /// A notice click the proactive snapshot hands over is routed as
    /// usual.
    fn setup_summary_read(&mut self, cx: &mut Context<Self>) {
        let Some(setup) = self.setup.as_mut() else {
            return;
        };
        setup.summary_error = None;
        // A list from an earlier visit may be out of date.
        setup.sources_list = None;
        let proactive = self.enabled().contains(&extensions::PROACTIVE);
        let task = cx.global::<Backend>().run(move |app| async move {
            let sources = app.archive().sources().await?;
            let proactive = match proactive {
                true => Some(app.proactive().snapshot().await?),
                false => None,
            };
            Ok((sources, proactive))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let Some(setup) = this.setup.as_mut() else {
                    return;
                };
                let pending = match result {
                    Ok((sources, mut proactive)) => {
                        setup.sources_list = Some(sources);
                        let pending = proactive
                            .as_mut()
                            .and_then(|snapshot| snapshot.pending_activation.take());
                        setup.proactive_settings = proactive.map(|snapshot| snapshot.settings);
                        pending
                    }
                    Err(error) => {
                        setup.summary_error = Some(archive_error(&error).into());
                        None
                    }
                };
                if let Some(activation) = pending {
                    if cx.default_global::<RoutedClicks>().first(&activation) {
                        if let Some(route) = Route::of(&Event::NoticeClicked(activation)) {
                            this.follow(route, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 사이버캠퍼스 가져오기: collects Cybercampus once, only on click.
    fn setup_import(&mut self, cx: &mut Context<Self>) {
        let Some(setup) = self.setup.as_mut() else {
            return;
        };
        setup.sync_busy = true;
        setup.summary_error = None;
        let task = cx.global::<Backend>().run(|app| async move {
            app.archive()
                .start(
                    Some(vec![extensions::CYBERCAMPUS.to_owned()]),
                    SyncMode::Refresh,
                )
                .await
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let Some(setup) = this.setup.as_mut() else {
                    return;
                };
                setup.sync_busy = false;
                match result {
                    Ok(status) => setup.sync_message = Some(status.message.into()),
                    Err(error) => setup.summary_error = Some(archive_error(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
