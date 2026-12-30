//! The board manager of the 게시판 and 사이버캠퍼스 panes (#351).
//! Each pane manages only the sources its
//! extension owns. Grouped public boards sit in group cards with a chip
//! picker; ungrouped boards are tiles under their organization; unsupported
//! ones are folded behind 미지원 게시판 n개. Each supported board has a
//! status popover. The Cybercampus pane adds the collect bar.
//!
//! A [`SourcesPane`] reads the sources, groups and job status when it is
//! made. While it holds Cybercampus it polls `App::archive().status()`
//! every second and reads the sources again while a job runs or when one
//! starts or ends. Subscribing and switching a group never start network
//! work; only 새로고침, 자료 모두 내려받기 and the popover's buttons start a
//! collect job, on their click. Feedback goes to the window's save notice
//! ([`BoardsEvent::Notice`]), and a changed subscription makes the window
//! read its sidebar again ([`BoardsEvent::Changed`]).

use super::cybercampus::{LoginForm, LoginMutation};
use crate::{a11y, backend::Backend, clock::ClockFormat, dialog, reader::archive_error};
use gpui_kit::{component::input::InputState, *};
use labels::{group_feedback, subscribe_feedback, CANCELLED, TA_OFF, TA_ON};
use rhythm_core::{
    archive::model::{SourceGroup, SourceInfo, SyncMode, SyncStatus},
    extensions::CYBERCAMPUS,
};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tree::{collected, find, nodes, press, subscribed, Press};
use view::CardChips;

mod labels;
#[cfg(test)]
mod tests;
mod tree;
mod view;

const POLL: Duration = Duration::from_secs(1);

/// Counts reads and changes, so a read that a newer read or a change
/// overtook is dropped.
#[derive(Default)]
struct Generation(u64);

impl Generation {
    /// A read or a change starts; a read keeps what this returns.
    fn next(&mut self) -> u64 {
        self.0 += 1;
        self.0
    }

    /// Whether the read that started at `request` may still be shown.
    fn fresh(&self, request: u64) -> bool {
        request == self.0
    }
}

/// What a status poll's result does.
#[derive(Debug, PartialEq, Eq)]
enum Polled {
    /// The read failed: its error shows, even while a change runs.
    Error(String),
    /// A change or the first read runs, which reads the status itself.
    Ignore,
    /// The status is taken; the sources are read again while a job runs
    /// or when one starts or ends.
    Adopt { refresh: bool },
}

fn polled(
    current: Option<&SyncStatus>,
    busy: bool,
    loading: bool,
    next: &Result<SyncStatus, String>,
) -> Polled {
    match next {
        Err(error) => Polled::Error(archive_error(error)),
        Ok(_) if busy || loading => Polled::Ignore,
        Ok(next) => {
            let changed = current.map(|status| status.running) != Some(next.running);
            Polled::Adopt {
                refresh: next.running || changed,
            }
        }
    }
}

pub(crate) enum BoardsEvent {
    /// The window's save notice: a finished change, or `None` when a job
    /// starts (`feedback = ''`).
    Notice(Option<SharedString>),
    /// A subscription or group changed: the sidebar reads its boards again.
    Changed,
}

impl EventEmitter<BoardsEvent> for SourcesPane {}

pub(crate) struct SourcesPane {
    extension: &'static str,
    enabled: bool,
    clock: ClockFormat,
    catalog: Arc<[SourceInfo]>,
    groups: Arc<[SourceGroup]>,
    status: Option<SyncStatus>,
    loading: bool,
    /// A change of this pane is running.
    busy: bool,
    error: Option<SharedString>,
    /// The person's own opening and closing of categories.
    open: HashMap<String, bool>,
    /// `open` plus the categories the filter opens, as last drawn; a
    /// category press reads it.
    shown_open: HashMap<String, bool>,
    /// 게시판 찾기, made on the first frame of the public boards' pane.
    filter: Option<(Entity<InputState>, Subscription)>,
    unsupported_open: bool,
    board_focus: a11y::Handles<String>,
    generation: Generation,
    entering: CardChips,
    login: Option<Entity<LoginForm>>,
    /// Whether `login` last read a saved login: the collect bar's jobs need
    /// one, so without it they can only fail.
    login_saved: bool,
    /// The Cybercampus TA-course setting; `None` until the first read.
    ta_courses: Option<bool>,
    /// A TA-course setting write is running.
    ta_busy: bool,
    _login_mutation: Option<Subscription>,
    _poll: Task<()>,
}

impl SourcesPane {
    /// What the open Cybercampus login form's password field holds.
    #[cfg(test)]
    pub(crate) fn login_password_for_test(&self, cx: &App) -> Option<String> {
        self.login
            .as_ref()
            .map(|login| login.read(cx).password_for_test(cx))
    }

    pub(crate) fn new(
        extension: &'static str,
        enabled: bool,
        clock: ClockFormat,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            extension,
            enabled,
            clock,
            catalog: Arc::default(),
            groups: Arc::default(),
            status: None,
            loading: true,
            busy: false,
            error: None,
            open: HashMap::new(),
            shown_open: HashMap::new(),
            filter: None,
            unsupported_open: false,
            board_focus: a11y::Handles::default(),
            generation: Generation::default(),
            entering: CardChips::default(),
            login: None,
            login_saved: false,
            ta_courses: None,
            ta_busy: false,
            _login_mutation: (extension == CYBERCAMPUS)
                .then(|| cx.observe_global::<LoginMutation>(|_, cx| cx.notify())),
            // Ends when the pane is dropped, which drops the task.
            _poll: cx.spawn(async move |this, cx| Self::poll(this, cx).await),
        };
        this.refresh(true, cx).detach();
        this
    }

    pub(crate) fn set_context(
        &mut self,
        enabled: bool,
        clock: ClockFormat,
        cx: &mut Context<Self>,
    ) {
        if (self.enabled, self.clock) != (enabled, clock) {
            self.enabled = enabled;
            self.clock = clock;
            cx.notify();
        }
    }

    fn sources(&self) -> Vec<&SourceInfo> {
        self.catalog
            .iter()
            .filter(|source| source.extension.as_deref() == Some(self.extension))
            .collect()
    }

    fn switches_locked(&self) -> bool {
        !self.enabled || self.busy || self.loading
    }

    pub(super) fn locked(&self, cx: &App) -> bool {
        self.switches_locked()
            || self.status.as_ref().is_some_and(|status| status.running)
            || (self.extension == CYBERCAMPUS && LoginMutation::pending(cx))
    }

    /// Reads the sources, groups and job status; `show_loading` shows the
    /// loading line and clears the error.
    fn refresh(&mut self, show_loading: bool, cx: &mut Context<Self>) -> Task<()> {
        let request = self.generation.next();
        if show_loading {
            self.loading = true;
            self.error = None;
        }
        let cybercampus = self.extension == CYBERCAMPUS;
        let task = cx.global::<Backend>().run(move |app| async move {
            let archive = app.archive();
            let ta_courses = if cybercampus {
                app.cybercampus().ta_courses().await.ok()
            } else {
                None
            };
            Ok((
                archive.sources().await?,
                archive.source_groups().await?,
                archive.status().await?,
                ta_courses,
            ))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if !this.generation.fresh(request) {
                    return;
                }
                match result {
                    Ok((sources, groups, status, ta_courses)) => {
                        this.catalog = sources.into();
                        this.groups = groups.into();
                        this.status = Some(status);
                        if ta_courses.is_some() {
                            this.ta_courses = ta_courses;
                        }
                    }
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                this.loading = false;
                cx.notify();
            });
        })
    }

    /// Every second while the pane holds Cybercampus: the job status, and
    /// the sources again while a job runs or when it starts or ends. One
    /// step at a time, so a poll never overlaps the last.
    async fn poll(this: WeakEntity<Self>, cx: &mut AsyncApp) {
        loop {
            cx.background_executor().timer(POLL).await;
            let Ok(task) = this.update(cx, |this, cx| {
                let due = !this.busy && !this.loading && this.enabled && collected(&this.sources());
                due.then(|| {
                    cx.global::<Backend>()
                        .run(|app| async move { app.archive().status().await })
                })
            }) else {
                return;
            };
            let Some(task) = task else {
                continue;
            };
            let result = task.await;
            let Ok(refresh) = this.update(cx, |this, cx| this.polled(result, cx)) else {
                return;
            };
            if let Some(refresh) = refresh {
                refresh.await;
            }
        }
    }

    fn polled(
        &mut self,
        result: Result<SyncStatus, String>,
        cx: &mut Context<Self>,
    ) -> Option<Task<()>> {
        match polled(self.status.as_ref(), self.busy, self.loading, &result) {
            Polled::Error(error) => {
                self.error = Some(error.into());
                cx.notify();
                None
            }
            Polled::Ignore => None,
            Polled::Adopt { refresh } => {
                self.status = result.ok();
                refresh.then(|| {
                    cx.notify();
                    self.refresh(false, cx)
                })
            }
        }
    }

    /// Starts a subscription or group change; none may run.
    fn begin(&mut self, cx: &mut Context<Self>) -> bool {
        if self.switches_locked() {
            return false;
        }
        self.busy = true;
        self.generation.next();
        self.error = None;
        cx.notify();
        true
    }

    /// A board's switch or chip: its own pick, read at the click, flips.
    fn subscribe(&mut self, id: &str, cx: &mut Context<Self>) {
        let running = self.status.as_ref().is_some_and(|status| status.running);
        let Some((subscribed, feedback)) = self
            .catalog
            .iter()
            .find(|source| source.definition.id == id)
            .map(|source| {
                let subscribed = !source.selected;
                (subscribed, subscribe_feedback(source, subscribed, running))
            })
        else {
            return;
        };
        if !self.begin(cx) {
            return;
        }
        let id = id.to_owned();
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.archive().subscribe(&id, subscribed).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(next) => {
                        this.catalog = next.sources.into();
                        this.groups = next.groups.into();
                        cx.emit(BoardsEvent::Notice(Some(feedback.into())));
                        cx.emit(BoardsEvent::Changed);
                    }
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A group switch, or a category press that switches it: `opening`
    /// is what the chip becomes once the change is saved.
    fn set_group(&mut self, id: &str, opening: Option<bool>, cx: &mut Context<Self>) {
        let Some((on, feedback)) = self
            .groups
            .iter()
            .find(|group| group.id == id)
            .map(|group| (!group.enabled, group_feedback(&group.name, !group.enabled)))
        else {
            return;
        };
        if !self.begin(cx) {
            return;
        }
        let id = id.to_owned();
        let task = cx.global::<Backend>().run({
            let id = id.clone();
            move |app| async move { app.archive().set_group(&id, on).await }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(next) => {
                        this.catalog = next.sources.into();
                        this.groups = next.groups.into();
                        if let Some(opening) = opening {
                            this.open.insert(id, opening);
                        }
                        cx.emit(BoardsEvent::Notice(Some(feedback.into())));
                        cx.emit(BoardsEvent::Changed);
                    }
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A category chip's press, with the category's state read at the click.
    fn press_category(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.switches_locked() {
            return;
        }
        let sources = self.sources();
        let tree = nodes(&self.groups, &sources, None);
        let Some(press) = find(&tree, id).map(|node| press(node, &self.shown_open)) else {
            return;
        };
        match press {
            Press::Open => {
                self.open.insert(id.to_owned(), true);
                cx.notify();
            }
            Press::Switch { opening } => self.set_group(id, Some(opening), cx),
        }
    }

    /// 새로고침 or 자료 모두 내려받기: the subscribed boards at the click.
    fn start_subscribed(&mut self, mode: SyncMode, cx: &mut Context<Self>) {
        let ids = subscribed(&self.sources())
            .iter()
            .map(|source| source.definition.id.clone())
            .collect();
        self.start(mode, ids, cx);
    }

    /// Starts a collect job for `ids`, only from a button's click.
    fn start(&mut self, mode: SyncMode, ids: Vec<String>, cx: &mut Context<Self>) {
        if self.locked(cx) || ids.is_empty() {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.emit(BoardsEvent::Notice(None));
        cx.notify();
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.archive().start(Some(ids), mode).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let Ok(refresh) = this.update(cx, |this, cx| match result {
                Ok(status) => {
                    cx.emit(BoardsEvent::Notice(Some(status.message.clone().into())));
                    this.status = Some(status);
                    Some(this.refresh(false, cx))
                }
                Err(error) => {
                    this.error = Some(archive_error(&error).into());
                    None
                }
            }) else {
                return;
            };
            if let Some(refresh) = refresh {
                refresh.await;
            }
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                cx.notify();
            });
        })
        .detach();
    }

    /// Stores the TA-course setting, default off. Turning it on or off changes
    /// the sidebar immediately; core's next sync does the network work only
    /// while it is on.
    fn set_ta_courses(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.ta_busy || !self.enabled || self.loading || self.ta_courses.is_none() {
            return;
        }
        self.ta_busy = true;
        self.error = None;
        cx.emit(BoardsEvent::Notice(None));
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.cybercampus().set_ta_courses(enabled).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.ta_busy = false;
                match result {
                    Ok(()) => {
                        this.ta_courses = Some(enabled);
                        cx.emit(BoardsEvent::Notice(Some(if enabled {
                            TA_ON.into()
                        } else {
                            TA_OFF.into()
                        })));
                        cx.emit(BoardsEvent::Changed);
                    }
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// 중단: asks the running job to stop.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let task = cx
            .global::<Backend>()
            .run(|app| async move { app.archive().cancel().await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(status) => {
                        this.status = Some(status);
                        cx.emit(BoardsEvent::Notice(Some(CANCELLED.into())));
                    }
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 원문 열기 of a skipped notice: core checks the link, the browser
    /// loads it.
    fn open_original(&mut self, url: &str, cx: &mut Context<Self>) {
        self.error = dialog::open_original(url, cx)
            .err()
            .map(|error| archive_error(&error).into());
        cx.notify();
    }
}
