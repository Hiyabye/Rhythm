//! The 오늘 page: first-run guidance, ranked notices and the rolling agenda.

mod campus;
mod format;
mod view;

use crate::{
    a11y::{self, AfterRemoval, Opener, Removal},
    backend::Backend,
    calendar::format::DeadlineState,
    clock::ClockFormat,
    nav::{Link, Pane},
    reader::{archive_error, is_maintenance},
    tasks::TaskKey,
};
use format::{WeekData, WeekLoad};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use jiff::{civil::Date, ToSpan as _};
use rhythm_core::{
    archive::model::{ArchiveQuery, SourceInfo},
    extensions,
    storage::{
        calendar::TodoInput, cybercampus::CybercampusTask, dday::Countdown,
        personalization::PersonalizationRecommendations,
    },
};
use std::{collections::HashSet, sync::Arc};

#[derive(Clone)]
pub(crate) enum TodayEvent {
    Dismissed(i64, Option<String>),
    Marked(i64),
    Open(i64),
    Tasks(TaskKey),
    Link(Link),
    CalendarDay(String),
    Settings(Pane),
    Dday,
    /// 초기 설정 이어서 하기 while the archive is empty.
    Setup,
    RetryContext,
    /// Maintenance refused the picks or the week read: the window refreshes
    /// the page once maintenance ends.
    Refused,
}

pub(crate) struct Today {
    recommendations: bool,
    week: bool,
    calendar: bool,
    enabled: Vec<&'static str>,
    clock: Option<ClockFormat>,
    tasks: Option<Arc<[CybercampusTask]>>,
    /// Whether the window's last read of `tasks` failed, which leaves them
    /// empty.
    tasks_failed: bool,
    week_day: Option<Date>,
    week_generation: u64,
    week_load: Option<WeekLoad>,
    week_deadlines: Vec<(usize, DeadlineState)>,
    week_scroll: ScrollHandle,
    sources_on: bool,
    archive_empty: bool,
    receiving: bool,
    sources: Arc<[SourceInfo]>,
    picks: Option<PersonalizationRecommendations>,
    subscribed_empty: Option<bool>,
    cold_start: bool,
    context_error: Option<SharedString>,
    error: Option<String>,
    generation: u64,
    pending: HashSet<i64>,
    /// The one-line 할 일 추가 field under today's agenda, made on first use.
    quick_add: Option<Entity<InputState>>,
    _quick_add_subscription: Option<Subscription>,
    quick_add_pending: bool,
    /// Todos whose 완료 표시 write is in flight.
    todo_pending: HashSet<i64>,
    /// The last todo write's error, shown in the agenda until the next write.
    agenda_error: Option<String>,
    announcement: Option<&'static str>,
    /// 나를 위한 소식 (or the blank page's heading), where focus falls back
    /// to on this page.
    heading_focus: FocusHandle,
    /// The picks' and the week entries' buttons, kept while the reader
    /// covers the page so focus returns to the one that opened it.
    pick_focus: a11y::Handles<i64>,
    entry_focus: a11y::Handles<SharedString>,
    /// A 관심 없어요 that may drop its pick, then where focus goes.
    removal: Option<Removal<i64>>,
    focus_after: Option<(Opener, AfterRemoval<i64>)>,
    /// Whether maintenance refused the last picks read, which the status's
    /// wording follows.
    picks_refused: bool,
    campus: campus::Glance,
    campus_generation: u64,
    campus_checked: Option<std::time::Instant>,
    /// The optional 디데이 extension and its countdowns for the 오늘 section.
    dday: bool,
    countdowns: Option<Vec<Countdown>>,
    countdown_error: Option<SharedString>,
    countdown_generation: u64,
    countdown_day: Option<Date>,
}

impl EventEmitter<TodayEvent> for Today {}

impl Today {
    pub(crate) fn new(cx: &App) -> Self {
        Self {
            recommendations: false,
            week: false,
            calendar: false,
            enabled: Vec::new(),
            clock: None,
            tasks: None,
            tasks_failed: false,
            week_day: None,
            week_generation: 0,
            week_load: None,
            week_deadlines: Vec::new(),
            week_scroll: ScrollHandle::default(),
            sources_on: false,
            archive_empty: false,
            receiving: false,
            sources: Arc::default(),
            picks: None,
            subscribed_empty: None,
            cold_start: false,
            context_error: None,
            error: None,
            generation: 0,
            pending: HashSet::new(),
            quick_add: None,
            _quick_add_subscription: None,
            quick_add_pending: false,
            todo_pending: HashSet::new(),
            agenda_error: None,
            announcement: None,
            heading_focus: cx.focus_handle(),
            pick_focus: a11y::Handles::default(),
            entry_focus: a11y::Handles::default(),
            removal: None,
            focus_after: None,
            picks_refused: false,
            campus: campus::Glance::default(),
            campus_generation: 0,
            campus_checked: None,
            dday: false,
            countdowns: None,
            countdown_error: None,
            countdown_generation: 0,
            countdown_day: None,
        }
    }

    pub(crate) fn heading_focus(&self) -> FocusHandle {
        self.heading_focus.clone()
    }

    /// The open button of notice `id`'s pick, while 오늘 recommends it.
    pub(crate) fn pick_focus(&self, id: i64, cx: &App) -> Option<FocusHandle> {
        self.picked()
            .contains(&id)
            .then(|| self.pick_focus.get(id, cx))
    }

    fn picked(&self) -> Vec<i64> {
        self.picks.as_ref().map_or_else(Vec::new, |picks| {
            picks.items.iter().map(|pick| pick.item.id).collect()
        })
    }

    /// Moves focus once a 관심 없어요 has dropped its pick, unless the user
    /// has moved focus meanwhile.
    fn apply_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((from, after)) = self.focus_after.take() else {
            return;
        };
        if !from.unmoved(window, cx) {
            return;
        }
        let target = match after {
            AfterRemoval::Stay => return,
            AfterRemoval::Row(id) => self.pick_focus.get(id, cx),
            AfterRemoval::Heading => self.heading_focus.clone(),
        };
        a11y::focus(&target, window, cx);
    }

    pub(crate) fn set_context_error(
        &mut self,
        error: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        if self.context_error != error {
            self.context_error = error;
            cx.notify();
        }
    }

    fn week_refused(&self) -> bool {
        self.week
            && self
                .week_load
                .as_ref()
                .is_some_and(|load| load.data.maintenance)
    }

    /// Whether maintenance refused a read, which runs again by itself once
    /// it ends, rather than only a 관심 표시, which the person makes again.
    fn read_refused(&self) -> bool {
        self.picks_refused
            || self.week_refused()
            || self.context_error.as_deref().is_some_and(is_maintenance)
    }

    /// Whether backup, restore or update maintenance refused one of the
    /// page's reads. 오늘 then shows one neutral status in place of its
    /// failure alerts, which would only fail again on retry.
    fn maintenance(&self) -> bool {
        let week = self
            .week_load
            .as_ref()
            .is_some_and(|load| load.data.maintenance);
        week || self.context_error.as_deref().is_some_and(is_maintenance)
            || self.error.as_deref().is_some_and(is_maintenance)
    }

    #[cfg(test)]
    pub(crate) fn picks_refused_for_test(&self) -> bool {
        self.picks_refused
    }

    /// Whether maintenance refused the context, the picks and the week
    /// alike, so each would otherwise show its own alert.
    #[cfg(test)]
    pub(crate) fn maintenance_everywhere_for_test(&self) -> bool {
        self.context_error.as_deref().is_some_and(is_maintenance)
            && self.error.as_deref().is_some_and(is_maintenance)
            && self
                .week_load
                .as_ref()
                .is_some_and(|load| load.data.maintenance && load.data.failed)
    }

    /// Whether the window's last read of the shown tasks failed.
    pub(crate) fn set_tasks_failed(&mut self, failed: bool, cx: &mut Context<Self>) {
        if self.tasks_failed != failed {
            self.tasks_failed = failed;
            cx.notify();
        }
    }

    pub(crate) fn set_receiving(&mut self, receiving: bool, cx: &mut Context<Self>) {
        if self.receiving != receiving {
            self.receiving = receiving;
            cx.notify();
        }
    }

    pub(crate) fn update_context(
        &mut self,
        enabled: &[&'static str],
        archive_empty: bool,
        sources: &Arc<[SourceInfo]>,
        tasks: Option<Arc<[CybercampusTask]>>,
        clock: ClockFormat,
        cx: &mut Context<Self>,
    ) {
        let week = enabled.contains(&extensions::WEEK);
        let calendar = enabled.contains(&extensions::CALENDAR);
        let dday = enabled.contains(&extensions::DDAY);
        let clock_changed = self.clock != Some(clock);
        self.clock = Some(clock);
        if self.enabled != enabled {
            self.enabled.clear();
            self.enabled.extend_from_slice(enabled);
            if !enabled.contains(&extensions::MEALS) {
                self.campus.meal = None;
            }
            if !enabled.contains(&extensions::STUDIUM) {
                self.campus.seats = None;
            }
            self.load_campus(cx);
            cx.notify();
        } else if clock_changed {
            self.load_campus(cx);
        }
        self.tasks = tasks;
        if self.dday != dday {
            self.dday = dday;
            if dday {
                self.load_countdowns(cx);
            } else {
                self.countdown_generation += 1;
                self.countdowns = None;
                self.countdown_error = None;
                self.countdown_day = None;
            }
        }
        if self.week != week || self.calendar != calendar {
            self.week = week;
            self.calendar = calendar;
            self.week_load = None;
            if week {
                self.load_week(cx);
            } else {
                self.week_generation += 1;
                self.week_day = None;
                self.week_deadlines.clear();
            }
        }
        let sources_on =
            enabled.contains(&extensions::NOTICES) || enabled.contains(&extensions::CYBERCAMPUS);
        let sources_changed = self.sources_on != sources_on;
        self.sources_on = sources_on;
        self.archive_empty = archive_empty;
        self.sources = sources.clone();
        let recommendations = enabled.contains(&extensions::RECOMMENDATIONS);
        if self.recommendations != recommendations {
            self.recommendations = recommendations;
            if recommendations {
                self.load(cx);
            } else {
                self.generation += 1;
                self.picks = None;
                self.subscribed_empty = None;
                self.cold_start = false;
                self.error = None;
                self.picks_refused = false;
            }
        } else if recommendations && sources_changed {
            self.load(cx);
        }
    }

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.load(cx);
        self.load_campus(cx);
        if self.dday {
            self.load_countdowns(cx);
        }
        if self.week {
            self.load_week(cx);
        }
    }

    pub(crate) fn tick(&mut self, cx: &mut Context<Self>) {
        if self
            .campus_checked
            .is_some_and(|at| at.elapsed() >= std::time::Duration::from_secs(60))
        {
            self.load_campus(cx);
        }
        let now = crate::clock::local_now();
        let today = now.date();
        if self.dday && self.countdown_day != Some(today) {
            self.countdown_day = Some(today);
            cx.notify();
        }
        if !self.week {
            return;
        }
        let day_changed = self.week_day != Some(today);
        if day_changed {
            self.load_week(cx);
        }
        let deadlines = format::week_deadlines(self.tasks.as_deref().unwrap_or_default(), &now);
        if day_changed || deadlines != self.week_deadlines {
            self.week_deadlines = deadlines;
            cx.notify();
        }
    }

    fn load_countdowns(&mut self, cx: &mut Context<Self>) {
        if !self.dday {
            return;
        }
        self.countdown_generation += 1;
        let generation = self.countdown_generation;
        self.countdown_day = Some(crate::clock::local_now().date());
        let read = cx
            .global::<Backend>()
            .run(|app| async move { app.dday().list().await });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.countdown_generation {
                    return;
                }
                match result {
                    Ok(countdowns) => {
                        this.countdowns = Some(countdowns);
                        this.countdown_error = None;
                    }
                    Err(error) => {
                        if !is_maintenance(&error) {
                            this.countdown_error = Some(archive_error(&error).into());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_campus(&mut self, cx: &mut Context<Self>) {
        let meals = self.enabled.contains(&extensions::MEALS);
        let seats = self.enabled.contains(&extensions::STUDIUM);
        self.campus_generation += 1;
        let generation = self.campus_generation;
        self.campus_checked = (meals || seats).then(std::time::Instant::now);
        if !meals && !seats {
            self.campus = campus::Glance::default();
            return;
        }
        let now = crate::clock::local_now();
        let clock = self.clock.unwrap_or(ClockFormat::Twelve);
        let task = cx.global::<Backend>().run(move |app| async move {
            let meal = if meals {
                app.meals().weeks().await.ok()
            } else {
                None
            };
            let seats = if seats {
                app.studium().snapshot().await.ok()
            } else {
                None
            };
            Ok(campus::glance(meal.as_ref(), seats.as_ref(), &now, clock))
        });
        cx.spawn(async move |this, cx| {
            if let Ok(glance) = task.await {
                let _ = this.update(cx, |this, cx| {
                    if generation == this.campus_generation {
                        this.campus = glance;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn load_week(&mut self, cx: &mut Context<Self>) {
        let today = crate::clock::local_now().date();
        self.week_day = Some(today);
        self.week_generation += 1;
        let generation = self.week_generation;
        let calendar_on = self.calendar;
        let task = cx.global::<Backend>().run(move |app| async move {
            let from = today.to_string();
            let last = (today + 7.days()).to_string();
            let later = (today + 62.days()).to_string();
            let calendar = app.calendar();
            let (todos, overdue, dates) = tokio::join!(
                async {
                    if calendar_on {
                        calendar.todos(&from, &last).await
                    } else {
                        Ok(Vec::new())
                    }
                },
                async {
                    if calendar_on {
                        calendar.overdue_todos(&from).await
                    } else {
                        Ok(Vec::new())
                    }
                },
                calendar.notice_dates(&from, &later),
            );
            // Each layer can fail on its own; keep the others visible, but
            // never let a failed one pass for a free day.
            let failed = todos.is_err() || overdue.is_err() || dates.is_err();
            let maintenance = [
                todos.as_ref().err(),
                overdue.as_ref().err(),
                dates.as_ref().err(),
            ]
            .into_iter()
            .flatten()
            .any(|error| is_maintenance(error));
            Ok(WeekData {
                todos: todos.unwrap_or_default(),
                overdue: overdue.unwrap_or_default(),
                dates: dates.ok(),
                failed,
                maintenance,
            })
        });
        cx.spawn(async move |this, cx| {
            let load = WeekLoad {
                day: today,
                data: task.await.unwrap_or_else(|_| WeekData {
                    failed: true,
                    ..WeekData::default()
                }),
            };
            let _ = this.update(cx, |this, cx| {
                if generation != this.week_generation {
                    return;
                }
                if load.for_day(crate::clock::local_now().date()).is_none() {
                    return;
                }
                let refused = load.data.maintenance;
                this.week_load = Some(load);
                if refused {
                    cx.emit(TodayEvent::Refused);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Rereads the week's failed layers. The tasks come from the window's
    /// context read, whose refresh reloads the week too.
    fn retry_week(&mut self, cx: &mut Context<Self>) {
        if self.tasks_failed {
            cx.emit(TodayEvent::RetryContext);
        } else {
            self.load_week(cx);
        }
    }

    /// Makes the one-line 할 일 추가 field the first time 오늘 draws its
    /// agenda. Enter adds an untimed todo for today; the field stays put and
    /// keeps focus, so several can be added in a row.
    pub(super) fn ensure_quick_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quick_add.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("할 일 추가"));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.submit_quick_add(window, cx),
                _ => {}
            },
        );
        self.quick_add = Some(input);
        self._quick_add_subscription = Some(subscription);
    }

    pub(super) fn quick_add(&self) -> Option<&Entity<InputState>> {
        self.quick_add.as_ref()
    }

    pub(super) fn quick_add_pending(&self) -> bool {
        self.quick_add_pending
    }

    fn submit_quick_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quick_add_pending {
            return;
        }
        let Some(input) = self.quick_add.clone() else {
            return;
        };
        let title = input.read(cx).value().trim().to_owned();
        if title.is_empty() {
            return;
        }
        if title.chars().count() > 200 {
            self.agenda_error = Some("할 일 제목은 1자에서 200자 사이로 입력해 주세요.".into());
            cx.notify();
            return;
        }
        let todo = TodoInput {
            title,
            day: crate::clock::local_now().date().to_string(),
            ..TodoInput::default()
        };
        self.quick_add_pending = true;
        self.agenda_error = None;
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.calendar().create_todo(&todo).await });
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = window_handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.quick_add_pending = false;
                    match result {
                        Ok(_) => {
                            if let Some(input) = &this.quick_add {
                                input.update(cx, |input, cx| {
                                    input.set_value("", window, cx);
                                });
                            }
                            this.announcement = Some("할 일을 추가했습니다.");
                            this.agenda_error = None;
                            // The saved day is today; reload the week so the
                            // new row appears in its time order.
                            this.load_week(cx);
                        }
                        Err(error) => {
                            this.agenda_error = Some(archive_error(&error));
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    /// 완료 표시 on a todo in 오늘's agenda or week pane. The row leaves the
    /// open list once the write lands; a failed write keeps it and says why.
    pub(super) fn set_todo_done(&mut self, id: i64, done: bool, cx: &mut Context<Self>) {
        if !self.todo_pending.insert(id) {
            return;
        }
        self.agenda_error = None;
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.calendar().set_todo_done(id, done).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.todo_pending.remove(&id);
                match result {
                    Ok(_) => {
                        this.announcement = Some(if done {
                            "할 일을 완료했습니다."
                        } else {
                            "할 일을 완료하지 않음으로 표시했습니다."
                        });
                        this.agenda_error = None;
                        this.load_week(cx);
                    }
                    Err(error) => {
                        this.agenda_error = Some(archive_error(&error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn todo_pending(&self, id: i64) -> bool {
        self.todo_pending.contains(&id)
    }

    pub(super) fn agenda_error(&self) -> Option<&str> {
        self.agenda_error.as_deref()
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        if !self.recommendations {
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        // The alert, and a 다시 시도 that may hold focus, stay until the
        // result arrives; one raised meanwhile (a failed feedback) stays.
        let shown = self.error.clone();
        let sources_on = self.sources_on;
        let task = cx.global::<Backend>().run(move |app| async move {
            let picks = app.personalization().recommendations(8).await?;
            let no_interests =
                app.personalization()
                    .snapshot()
                    .await
                    .ok()
                    .is_some_and(|snapshot| {
                        snapshot.interests.is_empty()
                            && snapshot.profile.department.is_empty()
                            && snapshot.profile.study_level.is_empty()
                    });
            let recent = if sources_on && (picks.items.is_empty() || no_interests) {
                app.archive()
                    .query(ArchiveQuery {
                        subscribed_only: true,
                        limit: Some(8),
                        ..ArchiveQuery::default()
                    })
                    .await
                    .ok()
            } else {
                None
            };
            let empty = picks
                .items
                .is_empty()
                .then(|| recent.as_ref().map(|page| page.total == 0))
                .flatten();
            let cold = no_interests
                && !picks.items.is_empty()
                && recent.as_ref().is_some_and(|page| {
                    page.items
                        .iter()
                        .map(|item| &item.published_at)
                        .eq(picks.items.iter().map(|pick| &pick.item.published_at))
                });
            Ok((picks, empty, cold))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                this.picks_refused = result.as_ref().is_err_and(|error| is_maintenance(error));
                if this.picks_refused {
                    cx.emit(TodayEvent::Refused);
                }
                match result {
                    Ok((picks, empty, cold)) => {
                        if this.error == shown {
                            this.error = None;
                        }
                        this.picks = Some(picks);
                        this.subscribed_empty = empty;
                        this.cold_start = cold;
                        let listed = this.picked();
                        if let Some(after) = Removal::settle(&mut this.removal, generation, &listed)
                        {
                            this.focus_after = Some(after);
                        }
                    }
                    Err(error) => {
                        this.picks = None;
                        this.subscribed_empty = None;
                        this.cold_start = false;
                        this.removal = None;
                        this.error = Some(archive_error(&error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn feedback_pending(&self, id: i64) -> bool {
        self.pending.contains(&id)
    }

    pub(crate) fn set_feedback(
        &mut self,
        id: i64,
        value: Option<String>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.pending.insert(id) {
            return;
        }
        let previous = self
            .picks
            .as_ref()
            .and_then(|picks| picks.items.iter().find(|pick| pick.item.id == id))
            .and_then(|pick| pick.feedback.clone());
        self.announcement = None;
        // 관심 없어요 can take the pick off the list.
        self.removal = Some(Removal::new(self.picked(), vec![id], window, cx));
        self.error = None;
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.personalization().set_feedback(id, value).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(feedback) => {
                        this.pending.remove(&id);
                        if feedback.as_deref() == Some("not_interested") {
                            cx.emit(TodayEvent::Dismissed(id, previous));
                        } else {
                            this.announcement = Some(if feedback.is_some() {
                                "관심 있음으로 표시했습니다."
                            } else {
                                "관심 표시를 취소했습니다."
                            });
                            cx.emit(TodayEvent::Marked(id));
                        }
                        if let Some(pick) = this.picks.as_mut().and_then(|picks| {
                            picks.items.iter_mut().find(|pick| pick.item.id == id)
                        }) {
                            pick.feedback = feedback;
                        }
                        this.load(cx);
                        let read = this.generation;
                        if let Some(removal) = &mut this.removal {
                            removal.read_by(read);
                        }
                    }
                    Err(error) => {
                        this.removal = None;
                        this.pending.remove(&id);
                        // A mark maintenance refused is not made again; the
                        // person marks again once it ends.
                        this.error = Some(archive_error(&error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
