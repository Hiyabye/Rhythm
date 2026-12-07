//! The first-run setup flow (#351). While `Snapshot.onboarding_completed` is false,
//! or after 설정 › 일반 › 초기 설정 [다시 실행], it replaces the whole main
//! window, sidebar included. Its steps are the core ones framing those of
//! the enabled extensions; each control saves through the same path as its
//! settings pane, so leaving midway loses nothing. 건너뛰기 and 시작하기
//! call `complete_onboarding`, which a rerun never undoes.
//!
//! The state lives in [`Setup`], held by the window; the window renders it
//! and owns its pane entities, so their saves, notices and clicks take the
//! window's usual paths.

use crate::a11y::RevealExt as _;
use crate::{
    a11y,
    archive::count,
    backend::Backend,
    fonts,
    icon::{beat, icon, Name},
    motion,
    nav::{Page, Pane, Route, RoutedClicks},
    progress::Progress,
    reader::{archive_error, archive_size},
    settings::{
        boards::SourcesPane,
        personalization::PersonalizationPane,
        proactive::{Part, ProactivePane},
        widgets::{error_line, footnote, Group, Hint, Row},
        SetupUpdatePreference,
    },
    sidebar,
    theme::{self, text, Palette},
    window::MainWindow,
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        tooltip::Tooltip,
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::{
    app::AiSnapshot,
    archive::model::{SourceInfo, SyncMode},
    extensions::{self, ExtensionInfo},
    intelligence::models::CatalogEntry,
    shell::Event,
    storage::{intelligence::AiModel, proactive::ProactiveSettings},
};
use std::{sync::Arc, time::Duration};

/// One setup step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StepId {
    Start,
    Extensions,
    Boards,
    Cybercampus,
    Interests,
    Ai,
    Background,
    Notifications,
    Done,
}

pub(crate) struct Step {
    pub(crate) id: StepId,
    pub(crate) label: &'static str,
    pub(crate) title: &'static str,
    pub(crate) line: &'static str,
    extension: Option<&'static str>,
}

const fn step(
    id: StepId,
    label: &'static str,
    title: &'static str,
    line: &'static str,
    extension: Option<&'static str>,
) -> Step {
    Step {
        id,
        label,
        title,
        line,
        extension,
    }
}

/// The core steps frame the steps each chosen extension contributes, in
/// this order.
const ALL_STEPS: [Step; 9] = [
    step(StepId::Start, "시작", "Rhythm에 오신 것을 환영합니다", "계정이나 클라우드 없이 학교 소식과 일정을 이 기기에 모읍니다. 여기서 고른 설정은 나중에 설정에서 바꿀 수 있습니다.", None),
    step(StepId::Extensions, "기능", "사용할 기능 고르기", "켠 기능만 메뉴와 오늘 화면에 나타납니다. 처음에는 모두 꺼져 있으며, 설정 → 확장 기능에서 바꿀 수 있습니다.", None),
    step(StepId::Boards, "게시판", "받아 볼 게시판", "학교 게시판 공지는 공지 피드로 받습니다. 구독한 게시판의 공지는 추천과 알림에 쓰입니다.", Some(extensions::NOTICES)),
    step(StepId::Cybercampus, "사이버캠퍼스", "사이버캠퍼스 연결", "본인 강좌의 공지와 과제·마감을 가져옵니다. 로그인 정보는 운영체제 보안 저장소에만 저장합니다.", Some(extensions::CYBERCAMPUS)),
    step(StepId::Interests, "관심사", "관심사", "추천 순위에만 쓰이며 이 기기에만 저장됩니다. 비워 두어도 됩니다.", Some("recommendations")),
    step(StepId::Ai, "AI", "공지 분류", "학교 공지를 주제별로 나누고 비슷한 공지를 묶습니다. 작은 분류 모델을 설치하면 사이버캠퍼스 공지도 나누고, 뜻으로 찾는 검색도 쓸 수 있습니다. 설치하지 않아도 읽기, 검색, 추천은 모두 쓸 수 있습니다.", Some("ai")),
    step(StepId::Background, "백그라운드", "백그라운드 실행", "처음에는 모두 꺼져 있습니다. 켜도 Rhythm이 실행 중이고 기기가 깨어 있을 때만 동작합니다.", Some(extensions::PROACTIVE)),
    step(StepId::Notifications, "알림", "알림", "새 공지를 운영체제 알림으로 받습니다. 처음에는 꺼져 있습니다.", Some(extensions::PROACTIVE)),
    step(StepId::Done, "완료", "준비가 끝났습니다", "지금까지 고른 설정입니다. 설정 → 일반에서 초기 설정을 다시 열 수 있습니다.", None),
];

const AI_FOOTNOTE: &str = "설치는 누를 때만 시작합니다. 앱을 닫아도 다음 실행에서 이어받습니다. 나중에 설정 → AI에서 설치해도 됩니다.";
const AI_LOADING: &str = "모델 정보를 불러오는 중입니다…";
const NO_EXTENSIONS: &str = "오늘만 표시합니다. 설정 → 확장 기능에서 켤 수 있습니다.";
const IMPORT_HINT: &str = "본인 강좌의 공지와 과제·마감을 지금 가져옵니다. 학교 게시판 공지는 공지 피드로 자동으로 받습니다.";

/// How often the AI step reads the model state, as the AI pane does.
const AI_POLL: Duration = Duration::from_secs(1);

/// The steps for the enabled extensions (`contributed(allSteps, enabled)`).
pub(crate) fn steps(enabled: &[&str]) -> Vec<&'static Step> {
    ALL_STEPS
        .iter()
        .filter(|step| step.extension.is_none_or(|id| enabled.contains(&id)))
        .collect()
}

/// The current step's place, by id; the first step when it is gone
/// (`Math.max(0, findIndex)`).
fn position(steps: &[&Step], current: StepId) -> usize {
    steps
        .iter()
        .position(|step| step.id == current)
        .unwrap_or(0)
}

/// The side the next step slides in from: back (-1) or forward (1).
fn direction(from: usize, to: usize) -> f32 {
    if to < from {
        -1.
    } else {
        1.
    }
}

/// Whether a snapshot opens the setup flow: the window's first one, for a
/// profile that has not finished or skipped it (`showSetup =
/// !onboarding_completed` in `load`). Later snapshots never open it, so a
/// save answered after 시작하기 cannot bring it back; a rerun opens it with
/// the flag set, and nothing here writes the flag back.
pub(crate) fn opens(onboarding_completed: bool, first: bool) -> bool {
    first && !onboarding_completed
}

/// A model's state in the 공지 분류 summary; an unknown status shows as it is.
fn model_state(status: &str) -> &str {
    match status {
        "pending" | "downloading" => "내려받는 중",
        "verifying" => "파일 확인 중",
        "installed" => "설치함",
        "failed" => "설치 실패",
        "cancelled" => "중단됨",
        "missing" => "파일 확인 필요",
        other => other,
    }
}

/// The offered classification model and its row: the row is the one
/// installed from that entry.
fn setup_model<'a>(
    catalog: &'a [CatalogEntry],
    models: &'a [AiModel],
) -> (Option<&'a CatalogEntry>, Option<&'a AiModel>) {
    let entry = catalog.iter().find(|entry| entry.kind == "embedding");
    let model = entry.and_then(|entry| {
        models
            .iter()
            .find(|model| model.catalog_id.as_deref() == Some(entry.id.as_str()))
    });
    (entry, model)
}

/// What the model tile shows under its heading.
#[derive(Debug, PartialEq, Eq)]
enum TileBody {
    Progress,
    Verifying,
    Nothing,
}

/// The model tile: the 설치됨 check, its body and the install button's label.
#[derive(Debug, PartialEq, Eq)]
struct Tile {
    installed: bool,
    body: TileBody,
    install: Option<&'static str>,
}

fn tile(model: Option<&AiModel>) -> Tile {
    let status = model.map(|model| model.status.as_str());
    Tile {
        installed: status == Some("installed"),
        body: match status {
            Some("downloading" | "pending") => TileBody::Progress,
            Some("verifying") => TileBody::Verifying,
            _ => TileBody::Nothing,
        },
        install: match status {
            None => Some("설치"),
            Some("failed" | "cancelled" | "missing") => Some("이어받기"),
            Some(_) => None,
        },
    }
}

/// The AI step's request order: a read answered after a later one is
/// dropped, so a slow answer never replaces a newer snapshot.
#[derive(Default)]
struct Requests {
    issued: u64,
    applied: u64,
}

impl Requests {
    fn issue(&mut self) -> u64 {
        self.issued += 1;
        self.issued
    }

    /// Whether the answer to `request` may be shown, which makes it the
    /// newest shown.
    fn accept(&mut self, request: u64) -> bool {
        if request < self.applied {
            return false;
        }
        self.applied = request;
        true
    }

    /// Whether a failed `request` may still report its error.
    fn current(&self, request: u64) -> bool {
        request >= self.applied
    }

    /// A change's own snapshot is newer than every read still running: it
    /// takes a number of its own, past all of theirs.
    fn supersede(&mut self) {
        self.issued += 1;
        self.applied = self.issued;
    }
}

/// One row of the 완료 summary.
#[derive(Debug, PartialEq, Eq)]
struct SummaryRow {
    label: &'static str,
    detail: Option<String>,
    value: String,
}

fn on_off(on: bool) -> &'static str {
    if on {
        "켜짐"
    } else {
        "꺼짐"
    }
}

/// The 완료 summary's rows (without 사이버캠퍼스 가져오기, see
/// [`offers_import`]). `model` is the classification model's status from
/// the AI step's last read, `proactive` the settings read when the step
/// opened.
fn summary_rows(
    extensions: &[ExtensionInfo],
    sources: &[SourceInfo],
    model: Option<&str>,
    proactive: Option<&ProactiveSettings>,
) -> Vec<SummaryRow> {
    let chosen: Vec<&str> = extensions
        .iter()
        .filter(|extension| extension.enabled)
        .map(|extension| extension.display_name)
        .collect();
    let on = |id: &str| {
        extensions
            .iter()
            .any(|extension| extension.id == id && extension.enabled)
    };
    let mut rows = vec![SummaryRow {
        label: "켠 기능",
        detail: Some(if chosen.is_empty() {
            NO_EXTENSIONS.to_owned()
        } else {
            chosen.join(", ")
        }),
        value: format!("{}개", count(chosen.len() as u64)),
    }];
    if on(extensions::NOTICES) || on(extensions::CYBERCAMPUS) {
        rows.push(SummaryRow {
            label: "구독한 게시판",
            detail: None,
            value: format!("{}개", count(sidebar::boards(sources).count() as u64)),
        });
    }
    if on("ai") {
        rows.push(SummaryRow {
            label: "공지 분류",
            detail: None,
            value: model.map_or("나중에 설정", model_state).to_owned(),
        });
    }
    if on(extensions::PROACTIVE) {
        let value = |pick: fn(&ProactiveSettings) -> bool| {
            proactive.map_or("—", |settings| on_off(pick(settings)))
        };
        rows.push(SummaryRow {
            label: "자동 동기화",
            detail: None,
            value: value(|settings| settings.scheduler_enabled).to_owned(),
        });
        rows.push(SummaryRow {
            label: "알림",
            detail: None,
            value: value(|settings| settings.notifications_enabled).to_owned(),
        });
    }
    rows
}

/// Whether 완료 offers 사이버캠퍼스 가져오기: Cybercampus is on and
/// subscribed. Public boards arrive through the feed; only Cybercampus is
/// collected here.
fn offers_import(extensions: &[ExtensionInfo], sources: &[SourceInfo]) -> bool {
    extensions
        .iter()
        .any(|extension| extension.id == extensions::CYBERCAMPUS && extension.enabled)
        && sidebar::boards(sources).any(sidebar::is_cybercampus)
}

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
    /// The summary's reads and 사이버캠퍼스 가져오기.
    sources_list: Vec<SourceInfo>,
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
            sources_list: Vec::new(),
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
        self.notice = None;
        self.setup = Some(Setup::new(cx));
        cx.notify();
    }

    /// 건너뛰기 and 시작하기: marks the setup done, then 오늘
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
                        this.error = Some(archive_error(&error).into());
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

    /// Before each frame: makes the shown step's pane (a step entered anew
    /// drops the previous pane) and starts what a step
    /// does when it opens (the AI poll, the summary's reads).
    pub(crate) fn sync_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, step)) = self.setup_step() else {
            return;
        };
        let clock = self.clock();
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
                    let scroll = setup.scroll.clone();
                    let pane = cx.new(|cx| ProactivePane::new(part, true, clock, scroll, cx));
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
                        setup.sources_list = sources;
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

    /// The setup flow in place of the shell (`.setup-flow`): the brand, the
    /// step indicator, the step's header, error and body, and the footer.
    pub(crate) fn setup_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let steps = self.setup_steps();
        let Some((index, step)) = self.setup_step() else {
            return div().into_any_element();
        };
        let palette = *theme::palette(cx);
        let body = self.setup_body(step.id, cx);
        let Some(setup) = self.setup.as_mut() else {
            return div().into_any_element();
        };
        if std::mem::take(&mut setup.focus_heading) {
            a11y::focus(&setup.heading, window, cx);
        }
        let (heading, scroll, key, shift) = (
            setup.heading.clone(),
            setup.scroll.clone(),
            setup.key,
            12. * setup.direction,
        );
        let last = index + 1 == steps.len();
        let flow = text::BODY
            .apply(div())
            .id("setup-flow")
            .test_support()
            .track_scroll(&scroll)
            .size_full()
            .overflow_y_scroll()
            .bg(palette.bg)
            .text_color(palette.text)
            .pt(px(26.))
            .px(px(16.))
            .pb(px(32.))
            .child(
                // `.setup-column`; every part is scrolled into view as
                // keyboard focus reaches it.
                div()
                    .v_flex()
                    .w_full()
                    .max_w(px(600.))
                    .min_h_full()
                    .mx_auto()
                    .section(
                        "setup-brand",
                        // `.brand`
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(8.))
                            .pt(px(2.))
                            .pb(px(18.))
                            .text_size(px(14.))
                            .font_weight(fonts::weight(650))
                            .text_color(palette.text_2)
                            .child(beat(palette.accent))
                            .child("Rhythm"),
                    )
                    .section(
                        "setup-step-indicator",
                        step_indicator(&steps, index, &palette),
                    )
                    .section(
                        "setup-body",
                        // `.setup-body`
                        div()
                            .id("setup-body")
                            .v_flex()
                            .flex_1()
                            .child(
                                div()
                                    .v_flex()
                                    .mb(px(22.))
                                    .child(
                                        text::DISPLAY
                                            .apply(div())
                                            .id("setup-title")
                                            .test_support()
                                            .track_focus(&heading)
                                            .role(Role::Heading)
                                            .aria_level(1)
                                            .aria_label(step.title)
                                            .child(step.title),
                                    )
                                    .child(a11y::text_node(
                                        div().mt(px(4.)).text_color(palette.secondary),
                                        step.line,
                                    )),
                            )
                            .when_some(self.error.clone(), |body, error| {
                                body.child(error_line("setup-error", error, &palette))
                            })
                            // Each step slides in from the side the user is
                            // moving towards; reduced motion shows it at once.
                            .child(div().relative().v_flex().child(body).with_animation(
                                ("setup-step", key),
                                motion::ease_out(motion::FLY),
                                // An offset, not a margin, so nothing reflows.
                                move |step, delta| {
                                    step.left(px(shift * (1. - delta))).opacity(delta)
                                },
                            )),
                    )
                    .child(a11y::reveal(
                        "setup-footer-unit",
                        self.setup_footer(index, last, &palette, cx),
                    )),
            );
        a11y::reveal_scope("setup-scope", &scroll, flow).into_any_element()
    }

    fn setup_footer(
        &self,
        index: usize,
        last: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // `.setup-footer`
        div()
            .h_flex()
            .items_center()
            .gap(px(10.))
            .mt(px(28.))
            .pt(px(14.))
            .border_t_1()
            .border_color(palette.line)
            .when(!last, |footer| {
                footer.child(
                    Button::new("setup-skip")
                        .link()
                        .role(Role::Button)
                        .label("건너뛰기")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.finish_setup(cx))),
                )
            })
            .child(
                div()
                    .h_flex()
                    .gap(px(8.))
                    .ml_auto()
                    .when(index > 0, |actions| {
                        actions.child(Button::new("setup-back").outline().label("이전").on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.setup_go(index - 1, cx)
                            }),
                        ))
                    })
                    .child(if last {
                        Button::new("setup-finish")
                            .primary()
                            .label("시작하기")
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.finish_setup(cx)),
                            )
                    } else {
                        Button::new("setup-next")
                            .primary()
                            .label("다음")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.setup_go(index + 1, cx)
                            }))
                    }),
            )
    }

    fn setup_body(&self, step: StepId, cx: &mut Context<Self>) -> AnyElement {
        let setup = self.setup.as_ref();
        match step {
            // 일반's three choices, plus the automatic update preference in keyed builds.
            StepId::Start => self
                .general(
                    false,
                    false,
                    setup.and_then(|setup| setup.update_preference.clone()),
                    cx,
                )
                .into_any_element(),
            StepId::Extensions => self.extensions(true, cx).into_any_element(),
            StepId::Boards | StepId::Cybercampus => div()
                .children(
                    setup
                        .and_then(|setup| setup.sources.as_ref())
                        .map(|(pane, _)| pane.clone()),
                )
                .into_any_element(),
            StepId::Interests => div()
                .children(
                    setup
                        .and_then(|setup| setup.personalization.as_ref())
                        .map(|(pane, _)| pane.clone()),
                )
                .into_any_element(),
            StepId::Background | StepId::Notifications => div()
                .children(
                    setup
                        .and_then(|setup| setup.proactive.as_ref())
                        .map(|(pane, _)| pane.clone()),
                )
                .into_any_element(),
            StepId::Ai => self.setup_ai(cx).into_any_element(),
            StepId::Done => self.setup_summary(cx).into_any_element(),
        }
    }

    /// The AI step: its own model tile and the footnote.
    fn setup_ai(&self, cx: &mut Context<Self>) -> Div {
        let palette = *theme::palette(cx);
        let Some(setup) = &self.setup else {
            return div();
        };
        let tile_view = setup.ai.as_ref().and_then(|ai| {
            let (entry, model) = setup_model(&ai.catalog, &ai.models);
            entry.map(|entry| (ai, entry, model))
        });
        div()
            .v_flex()
            .when_some(setup.ai_error.clone(), |step, error| {
                step.section(
                    "setup-ai-error",
                    error_line("setup-ai-error", error, &palette),
                )
            })
            .map(|step| match tile_view {
                Some((ai, entry, model)) => step
                    .section(
                        "setup-model",
                        self.model_tile(entry, model, ai.busy, &palette, cx),
                    )
                    .section("setup-ai-note", footnote(AI_FOOTNOTE, cx).mx(px(4.))),
                None if setup.ai_error.is_none() => step.section(
                    "setup-ai-loading",
                    a11y::live_status("setup-ai-loading", AI_LOADING)
                        .text_size(px(12.))
                        .text_color(palette.secondary),
                ),
                None => step,
            })
    }

    /// `.model-tile` in its `.model-grid` list named 분류 모델.
    fn model_tile(
        &self,
        entry: &CatalogEntry,
        model: Option<&AiModel>,
        installing: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view = tile(model);
        let busy = self.setup.as_ref().is_some_and(|setup| setup.ai_busy) || installing;
        let name = entry.name.clone();
        let catalog_id = entry.id.clone();
        div()
            .id("setup-models")
            .role(Role::List)
            .aria_label("분류 모델")
            .h_flex()
            .child(
                div()
                    .id("setup-model-tile")
                    .role(Role::ListItem)
                    .aria_label(if view.installed {
                        format!("{name} · 설치됨")
                    } else {
                        name.to_string()
                    })
                    .aria_description(format!(
                        "{} · {}",
                        entry.use_case,
                        archive_size(Some(entry.bytes))
                    ))
                    .v_flex()
                    .gap(px(3.))
                    .w(px(280.))
                    .max_w_full()
                    .min_h(px(112.))
                    .pt(px(12.))
                    .pr(px(12.))
                    .pb(px(10.))
                    .pl(px(14.))
                    .border_1()
                    .border_color(palette.line_strong)
                    .rounded(theme::radius::CARD)
                    .bg(palette.surface)
                    .child(
                        div()
                            .h_flex()
                            .items_baseline()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                a11y::heading("setup-model-name", 4, name.clone())
                                    .text_size(px(14.))
                                    .font_weight(fonts::weight(650)),
                            )
                            .when(view.installed, |heading| {
                                heading.child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(3.))
                                        .text_size(px(12.))
                                        .font_weight(fonts::weight(600))
                                        .text_color(palette.accent)
                                        .whitespace_nowrap()
                                        .child(icon(Name::Check).size(px(13.)))
                                        .child("설치됨"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(palette.secondary)
                            .child(format!(
                                "{} · {}",
                                entry.use_case,
                                archive_size(Some(entry.bytes))
                            )),
                    )
                    .map(|tile| match (&view.body, model) {
                        (TileBody::Progress, Some(model)) => tile.child(
                            // `.ai-progress`
                            div()
                                .v_flex()
                                .gap(px(4.))
                                .mt(px(6.))
                                .text_size(px(11.))
                                .text_color(palette.secondary)
                                .child(
                                    Progress::new("setup-ai-download", format!("{name} 다운로드"))
                                        .value(
                                            model.downloaded_bytes as f64,
                                            model.expected_bytes.unwrap_or(0) as f64,
                                        ),
                                )
                                .child(
                                    div()
                                        .font_features(FontFeatures(Arc::new(vec![(
                                            "tnum".into(),
                                            1,
                                        )])))
                                        .child(format!(
                                            "{} / {}",
                                            archive_size(Some(model.downloaded_bytes)),
                                            archive_size(Some(model.expected_bytes.unwrap_or(0)))
                                        )),
                                ),
                        ),
                        (TileBody::Verifying, _) => tile.child(
                            a11y::live_status("setup-ai-verifying", "파일 확인 중")
                                .text_size(px(12.))
                                .text_color(palette.secondary),
                        ),
                        _ => tile,
                    })
                    .when_some(view.install, |tile, label| {
                        tile.child(
                            // `.model-actions`
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(10.))
                                .mt_auto()
                                .pt(px(8.))
                                .child(
                                    Button::new("setup-ai-install")
                                        .primary()
                                        .small()
                                        .label(label)
                                        .accessibility_label(format!("{name} 다운로드 및 설치"))
                                        .disabled(busy)
                                        // The only way the setup flow starts a download.
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, _, cx| {
                                                this.setup_install(catalog_id.clone(), cx)
                                            },
                                        )),
                                ),
                        )
                    }),
            )
    }

    /// 완료: the summary group named 선택한 설정.
    fn setup_summary(&self, cx: &mut Context<Self>) -> Div {
        let palette = *theme::palette(cx);
        let (Some(setup), Some(snapshot)) = (&self.setup, &self.snapshot) else {
            return div();
        };
        let model = setup
            .ai
            .as_ref()
            .and_then(|ai| setup_model(&ai.catalog, &ai.models).1)
            .map(|model| model.status.as_str());
        let rows = summary_rows(
            &snapshot.extensions,
            &setup.sources_list,
            model,
            setup.proactive_settings.as_ref(),
        );
        let mut group = Group::new("setup-summary").rows(rows.into_iter().map(|row| {
            let mut line = Row::new(row.label);
            if let Some(detail) = row.detail {
                line = line.detail(detail);
            }
            line.control(value(row.value, &palette))
        }));
        if offers_import(&snapshot.extensions, &setup.sources_list) {
            let mut row = Row::new("사이버캠퍼스 가져오기")
                .hint(Hint::new("사이버캠퍼스 가져오기", IMPORT_HINT));
            if let Some(message) = &setup.sync_message {
                row = row.detail(message.clone());
            }
            group = group.row(
                row.control(
                    Button::new("setup-import")
                        .outline()
                        .small()
                        .label("가져오기")
                        .disabled(setup.sync_busy || setup.sync_message.is_some())
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.setup_import(cx))),
                ),
            );
        }
        div()
            .v_flex()
            .when_some(setup.summary_error.clone(), |summary, error| {
                summary.child(error_line("setup-summary-error", error, &palette))
            })
            .child(
                div()
                    .id("setup-summary")
                    .role(Role::Group)
                    .aria_label("선택한 설정")
                    .child(group),
            )
    }
}

/// A summary row's value (`.value`).
fn value(text: String, palette: &Palette) -> impl IntoElement {
    a11y::label("summary-value", text)
        .flex_shrink_0()
        .text_size(px(13.))
        .text_color(palette.secondary)
}

/// The step indicator (`.setup-steps`): one connected row in which each
/// step after the first draws the line leading to it, filled once reached.
/// Only the current step shows its label; the others name themselves to
/// screen readers and in a tooltip. GPUI has no `aria-current`, so the
/// current step is exposed as selected.
fn step_indicator(steps: &[&'static Step], current: usize, palette: &Palette) -> impl IntoElement {
    let palette = *palette;
    let size = steps.len();
    div()
        .id("setup-steps")
        .role(Role::List)
        .aria_label("초기 설정 단계")
        .h_flex()
        .items_center()
        .mb(px(26.))
        .text_size(px(12.))
        .text_color(palette.secondary)
        .children(steps.iter().enumerate().map(move |(index, step)| {
            let done = index < current;
            let here = index == current;
            let label = step.label;
            let mark = div()
                .flex_none()
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .text_size(px(11.))
                .font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
                .map(|mark| {
                    if done {
                        mark.border_1()
                            .border_color(palette.accent_fill)
                            .bg(palette.accent_fill)
                            .text_color(palette.accent_text)
                            .child(icon(Name::Check).size(px(12.)))
                    } else if here {
                        mark.border(px(1.5))
                            .border_color(palette.accent)
                            .bg(palette.bg)
                            .text_color(palette.accent)
                            .font_weight(fonts::weight(650))
                            // `box-shadow: 0 0 0 3px var(--soft)`
                            .shadow(vec![BoxShadow {
                                color: palette.soft.into(),
                                offset: point(px(0.), px(0.)),
                                blur_radius: px(0.),
                                spread_radius: px(3.),
                                inset: false,
                            }])
                            .child((index + 1).to_string())
                    } else {
                        mark.border_1()
                            .border_color(palette.line_strong)
                            .bg(palette.bg)
                            .child((index + 1).to_string())
                    }
                });
            div()
                .id(("setup-step", index))
                .role(Role::ListItem)
                .aria_label(label)
                .aria_selected(here)
                .aria_position_in_set(index + 1)
                .aria_size_of_set(size)
                .h_flex()
                .items_center()
                .min_w_0()
                // The current step grows even when it is the first step.
                .map(|item| match (index, here) {
                    (_, true) => item.flex_grow(1.).flex_shrink_0(),
                    (0, _) => item.flex_none(),
                    _ => item.flex_1().flex_basis(px(32.)),
                })
                .when(index > 0, |item| {
                    item.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(1.5))
                            .mx(px(6.))
                            .rounded(px(1.))
                            .bg(if done || here {
                                palette.accent_fill
                            } else {
                                palette.line_strong
                            }),
                    )
                })
                .child(mark)
                .when(here, |item| {
                    item.child(
                        div()
                            .ml(px(8.))
                            .text_color(palette.text)
                            .font_weight(fonts::weight(600))
                            .whitespace_nowrap()
                            .child(label),
                    )
                })
                .when(!here, |item| {
                    item.tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                })
        }))
}

#[cfg(test)]
mod tests {
    // Not `super::*`, which brings GPUI's `test` attribute.
    use super::{
        direction, model_state, offers_import, opens, position, setup_model, steps, summary_rows,
        tile, AiModel, ExtensionInfo, ProactiveSettings, Requests, SourceInfo, StepId, SummaryRow,
        Tile, TileBody, ALL_STEPS,
    };
    use rhythm_core::{
        archive::model::{SourceDefinition, SourceStatus},
        intelligence::models::catalog,
    };

    fn ids(enabled: &[&str]) -> Vec<StepId> {
        steps(enabled).iter().map(|step| step.id).collect()
    }

    #[test]
    fn the_steps_follow_the_enabled_extensions() {
        use StepId::*;
        assert_eq!(ids(&[]), [Start, Extensions, Done]);
        assert_eq!(ids(&["sogang_notices"]), [Start, Extensions, Boards, Done]);
        assert_eq!(
            ids(&["proactive", "cybercampus"]),
            [
                Start,
                Extensions,
                Cybercampus,
                Background,
                Notifications,
                Done
            ]
        );
        assert_eq!(
            ids(&["search", "saved", "week", "calendar", "studium", "meals"]),
            [Start, Extensions, Done]
        );
        let all = [
            "sogang_notices",
            "cybercampus",
            "recommendations",
            "ai",
            "proactive",
        ];
        assert_eq!(
            ids(&all),
            [
                Start,
                Extensions,
                Boards,
                Cybercampus,
                Interests,
                Ai,
                Background,
                Notifications,
                Done
            ]
        );
    }

    #[test]
    fn the_current_step_is_kept_by_id() {
        // On 기능, turning extensions on or off keeps the place.
        let before = steps(&[]);
        assert_eq!(position(&before, StepId::Extensions), 1);
        let after = steps(&["sogang_notices", "ai"]);
        assert_eq!(position(&after, StepId::Extensions), 1);
        // A later step moves with the steps before it.
        assert_eq!(position(&after, StepId::Done), 4);
        assert_eq!(position(&steps(&[]), StepId::Done), 2);
        // A step whose extension went off falls back to the first.
        assert_eq!(position(&steps(&[]), StepId::Ai), 0);
        assert_eq!(position(&steps(&["proactive"]), StepId::Boards), 0);
    }

    #[test]
    fn a_step_slides_in_from_the_side_moved_towards() {
        assert_eq!(direction(2, 3), 1.);
        assert_eq!(direction(3, 2), -1.);
        assert_eq!(direction(0, 0), 1.);
    }

    #[test]
    fn each_step_has_its_label_title_and_line() {
        let expected = [
            (StepId::Start, "시작", "Rhythm에 오신 것을 환영합니다", "계정이나 클라우드 없이 학교 소식과 일정을 이 기기에 모읍니다. 여기서 고른 설정은 나중에 설정에서 바꿀 수 있습니다."),
            (StepId::Extensions, "기능", "사용할 기능 고르기", "켠 기능만 메뉴와 오늘 화면에 나타납니다. 처음에는 모두 꺼져 있으며, 설정 → 확장 기능에서 바꿀 수 있습니다."),
            (StepId::Boards, "게시판", "받아 볼 게시판", "학교 게시판 공지는 공지 피드로 받습니다. 구독한 게시판의 공지는 추천과 알림에 쓰입니다."),
            (StepId::Cybercampus, "사이버캠퍼스", "사이버캠퍼스 연결", "본인 강좌의 공지와 과제·마감을 가져옵니다. 로그인 정보는 운영체제 보안 저장소에만 저장합니다."),
            (StepId::Interests, "관심사", "관심사", "추천 순위에만 쓰이며 이 기기에만 저장됩니다. 비워 두어도 됩니다."),
            (StepId::Ai, "AI", "공지 분류", "학교 공지를 주제별로 나누고 비슷한 공지를 묶습니다. 작은 분류 모델을 설치하면 사이버캠퍼스 공지도 나누고, 뜻으로 찾는 검색도 쓸 수 있습니다. 설치하지 않아도 읽기, 검색, 추천은 모두 쓸 수 있습니다."),
            (StepId::Background, "백그라운드", "백그라운드 실행", "처음에는 모두 꺼져 있습니다. 켜도 Rhythm이 실행 중이고 기기가 깨어 있을 때만 동작합니다."),
            (StepId::Notifications, "알림", "알림", "새 공지를 운영체제 알림으로 받습니다. 처음에는 꺼져 있습니다."),
            (StepId::Done, "완료", "준비가 끝났습니다", "지금까지 고른 설정입니다. 설정 → 일반에서 초기 설정을 다시 열 수 있습니다."),
        ];
        assert_eq!(ALL_STEPS.len(), expected.len());
        for (step, (id, label, title, line)) in ALL_STEPS.iter().zip(expected) {
            assert_eq!(
                (step.id, step.label, step.title, step.line),
                (id, label, title, line)
            );
        }
    }

    #[test]
    fn setup_opens_from_the_first_snapshot_until_finished() {
        assert!(opens(false, true));
        assert!(!opens(true, true));
        // A later snapshot, such as a save's that started before 시작하기,
        // never opens it again.
        assert!(!opens(false, false));
        assert!(!opens(true, false));
    }

    #[test]
    fn model_states_read_as_in_the_summary() {
        let cases = [
            ("pending", "내려받는 중"),
            ("downloading", "내려받는 중"),
            ("verifying", "파일 확인 중"),
            ("installed", "설치함"),
            ("failed", "설치 실패"),
            ("cancelled", "중단됨"),
            ("missing", "파일 확인 필요"),
            ("odd", "odd"),
        ];
        for (status, label) in cases {
            assert_eq!(model_state(status), label, "{status}");
        }
    }

    fn model(status: &str, catalog_id: Option<&str>) -> AiModel {
        AiModel {
            id: "m".into(),
            catalog_id: catalog_id.map(Into::into),
            name: "모델".into(),
            ownership: "managed".into(),
            kind: "embedding".into(),
            path: "models/m.gguf".into(),
            storage_directory: None,
            sha256: None,
            expected_sha256: None,
            expected_bytes: Some(100),
            bytes: 0,
            source_revision: None,
            source_filename: None,
            status: status.into(),
            downloaded_bytes: 40,
            resume_etag: None,
            error: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn the_tile_follows_the_model_status() {
        let shown = |status: Option<&str>| tile(status.map(|s| model(s, None)).as_ref());
        assert_eq!(
            shown(None),
            Tile {
                installed: false,
                body: TileBody::Nothing,
                install: Some("설치")
            }
        );
        assert_eq!(
            shown(Some("installed")),
            Tile {
                installed: true,
                body: TileBody::Nothing,
                install: None
            }
        );
        for status in ["pending", "downloading"] {
            assert_eq!(
                shown(Some(status)),
                Tile {
                    installed: false,
                    body: TileBody::Progress,
                    install: None
                },
                "{status}"
            );
        }
        assert_eq!(
            shown(Some("verifying")),
            Tile {
                installed: false,
                body: TileBody::Verifying,
                install: None
            }
        );
        for status in ["failed", "cancelled", "missing"] {
            assert_eq!(
                shown(Some(status)),
                Tile {
                    installed: false,
                    body: TileBody::Nothing,
                    install: Some("이어받기")
                },
                "{status}"
            );
        }
        assert_eq!(
            shown(Some("odd")),
            Tile {
                installed: false,
                body: TileBody::Nothing,
                install: None
            }
        );
    }

    #[test]
    fn the_tile_model_is_the_one_installed_from_the_entry() {
        let entries = catalog();
        let entry = entries
            .iter()
            .find(|entry| entry.kind == "embedding")
            .expect("the catalog offers an embedding entry");
        let other = [model("installed", Some("something-else"))];
        let (found, row) = setup_model(&entries, &other);
        assert_eq!(
            found.map(|found| found.id.as_str()),
            Some(entry.id.as_str())
        );
        assert!(row.is_none());
        let own = [model("downloading", Some(&entry.id))];
        assert_eq!(
            setup_model(&entries, &own).1.map(|row| row.status.as_str()),
            Some("downloading")
        );
        let (none, unmatched) = setup_model(&[], &own);
        assert!(none.is_none() && unmatched.is_none());
    }

    #[test]
    fn a_slow_ai_answer_never_replaces_a_newer_one() {
        let mut requests = Requests::default();
        let first = requests.issue();
        let second = requests.issue();
        assert!(requests.accept(second));
        // The first answer arrives late: dropped, and so is its error.
        assert!(!requests.accept(first));
        assert!(!requests.current(first));
        // A later read still lands, and the same one again too.
        let third = requests.issue();
        assert!(requests.current(third));
        assert!(requests.accept(third));
        assert!(requests.accept(third));
        // An install's own snapshot outdates every read still running.
        let running = requests.issue();
        requests.supersede();
        assert!(!requests.accept(running));
        assert!(!requests.current(running));
        assert!(!requests.accept(third));
        // The next poll after it lands again.
        let next = requests.issue();
        assert!(requests.accept(next));
    }

    fn extension(id: &'static str, name: &'static str, enabled: bool) -> ExtensionInfo {
        ExtensionInfo {
            id,
            display_name: name,
            description: "",
            available: true,
            enabled,
        }
    }

    fn source(id: &str, family: &str, subscribed: bool) -> SourceInfo {
        SourceInfo {
            definition: SourceDefinition {
                id: id.into(),
                name: id.into(),
                organization: "서강대학교".into(),
                description: String::new(),
                url: String::new(),
                family: family.into(),
                supported: true,
                group: None,
            },
            subscribed,
            selected: subscribed,
            last_attempt: None,
            last_success: None,
            last_error: None,
            next_page: 0,
            history_complete: true,
            status: SourceStatus::Idle,
            discovered: 0,
            archived: 0,
            failed: 0,
            skipped_count: 0,
            skipped: Vec::new(),
            extension: None,
            unread: 0,
            feed: None,
        }
    }

    fn row(label: &'static str, detail: Option<&str>, value: &str) -> SummaryRow {
        SummaryRow {
            label,
            detail: detail.map(Into::into),
            value: value.into(),
        }
    }

    #[test]
    fn the_summary_with_nothing_on_says_so() {
        let extensions = [extension("search", "검색", false)];
        assert_eq!(
            summary_rows(&extensions, &[], None, None),
            [row(
                "켠 기능",
                Some("오늘만 표시합니다. 설정 → 확장 기능에서 켤 수 있습니다."),
                "0개"
            )]
        );
    }

    #[test]
    fn the_summary_rows_follow_the_extensions() {
        let extensions = [
            extension("sogang_notices", "학교 공지", true),
            extension("cybercampus", "사이버캠퍼스", false),
            extension("ai", "AI 분류", true),
            extension("proactive", "알림·백그라운드", true),
        ];
        let sources = [
            source("main-notice", "main", true),
            source("main-events", "main", false),
            source("cybercampus", "cybercampus", true),
        ];
        let settings = ProactiveSettings {
            scheduler_enabled: true,
            notifications_enabled: false,
            ..ProactiveSettings::default()
        };
        assert_eq!(
            summary_rows(&extensions, &sources, Some("downloading"), Some(&settings)),
            [
                row(
                    "켠 기능",
                    Some("학교 공지, AI 분류, 알림·백그라운드"),
                    "3개"
                ),
                row("구독한 게시판", None, "2개"),
                row("공지 분류", None, "내려받는 중"),
                row("자동 동기화", None, "켜짐"),
                row("알림", None, "꺼짐"),
            ]
        );
        // Before the reads: no model yet, and dashes for proactive.
        assert_eq!(
            summary_rows(&extensions, &[], None, None),
            [
                row(
                    "켠 기능",
                    Some("학교 공지, AI 분류, 알림·백그라운드"),
                    "3개"
                ),
                row("구독한 게시판", None, "0개"),
                row("공지 분류", None, "나중에 설정"),
                row("자동 동기화", None, "—"),
                row("알림", None, "—"),
            ]
        );
        // Cybercampus alone still counts the subscribed boards.
        let cybercampus = [extension("cybercampus", "사이버캠퍼스", true)];
        assert_eq!(
            summary_rows(&cybercampus, &sources, None, None),
            [
                row("켠 기능", Some("사이버캠퍼스"), "1개"),
                row("구독한 게시판", None, "2개"),
            ]
        );
    }

    #[test]
    fn import_needs_cybercampus_on_and_subscribed() {
        let on = [extension("cybercampus", "사이버캠퍼스", true)];
        let off = [extension("cybercampus", "사이버캠퍼스", false)];
        let subscribed = [source("cybercampus", "cybercampus", true)];
        let unsubscribed = [source("cybercampus", "cybercampus", false)];
        let board = [source("main-notice", "main", true)];
        assert!(offers_import(&on, &subscribed));
        assert!(!offers_import(&off, &subscribed));
        assert!(!offers_import(&on, &unsubscribed));
        assert!(!offers_import(&on, &board));
    }
}
