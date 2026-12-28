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
use gpui_kit::*;
use jiff::{civil::Date, ToSpan as _};
use rhythm_core::{
    archive::model::{ArchiveQuery, SourceInfo},
    extensions,
    storage::{cybercampus::CybercampusTask, personalization::PersonalizationRecommendations},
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
        if !self.week {
            return;
        }
        let now = crate::clock::local_now();
        let day_changed = self.week_day != Some(now.date());
        if day_changed {
            self.load_week(cx);
        }
        let deadlines = format::week_deadlines(self.tasks.as_deref().unwrap_or_default(), &now);
        if day_changed || deadlines != self.week_deadlines {
            self.week_deadlines = deadlines;
            cx.notify();
        }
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
            let (todos, dates) = tokio::join!(
                async {
                    if calendar_on {
                        calendar.todos(&from, &last).await
                    } else {
                        Ok(Vec::new())
                    }
                },
                calendar.notice_dates(&from, &later),
            );
            // Each layer can fail on its own; keep the others visible, but
            // never let a failed one pass for a free day.
            let failed = todos.is_err() || dates.is_err();
            let maintenance = [todos.as_ref().err(), dates.as_ref().err()]
                .into_iter()
                .flatten()
                .any(|error| is_maintenance(error));
            Ok(WeekData {
                todos: todos.unwrap_or_default(),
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
                            && snapshot.profile.university.is_empty()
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
