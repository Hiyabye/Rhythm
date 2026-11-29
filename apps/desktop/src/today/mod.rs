//! The 오늘 page: first-run guidance, ranked notices and the rolling agenda.

mod format;
mod view;

use crate::{
    archive::PAGE_SIZE, backend::Backend, calendar::format::DeadlineState, clock::ClockFormat,
    nav::Pane, reader::archive_error,
};
use chrono::{Days, Local, NaiveDate};
use format::{WeekData, WeekLoad};
use gpui_kit::*;
use rhythm_core::{
    archive::model::{ArchiveQuery, SourceInfo},
    extensions,
    storage::{cybercampus::CybercampusTask, personalization::PersonalizationRecommendations},
};
use std::{collections::HashSet, sync::Arc};

#[derive(Clone)]
pub(crate) enum TodayEvent {
    Open(i64),
    Tasks,
    CalendarDay(String),
    Settings(Pane),
    /// 초기 설정 열기 in the first-run guide.
    Setup,
}

#[derive(Default)]
pub(crate) struct Today {
    recommendations: bool,
    week: bool,
    calendar: bool,
    clock: Option<ClockFormat>,
    tasks: Option<Arc<[CybercampusTask]>>,
    week_day: Option<NaiveDate>,
    week_generation: u64,
    week_load: Option<WeekLoad>,
    week_all_deadlines: bool,
    week_deadlines: Vec<(usize, DeadlineState)>,
    week_scroll: ScrollHandle,
    sources_on: bool,
    archive_empty: bool,
    sources: Arc<[SourceInfo]>,
    picks: Option<PersonalizationRecommendations>,
    error: Option<String>,
    generation: u64,
    pending: HashSet<i64>,
}

impl EventEmitter<TodayEvent> for Today {}

impl Today {
    pub(crate) fn update_context(
        &mut self,
        enabled: &[&str],
        archive_empty: bool,
        sources: &Arc<[SourceInfo]>,
        tasks: Option<Arc<[CybercampusTask]>>,
        clock: ClockFormat,
        cx: &mut Context<Self>,
    ) {
        let week = enabled.contains(&extensions::WEEK);
        let calendar = enabled.contains(&extensions::CALENDAR);
        self.tasks = tasks;
        self.clock = Some(clock);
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
        self.sources_on =
            enabled.contains(&extensions::NOTICES) || enabled.contains(&extensions::CYBERCAMPUS);
        self.archive_empty = archive_empty;
        self.sources = sources.clone();
        let recommendations = enabled.contains(&extensions::RECOMMENDATIONS);
        if self.recommendations != recommendations {
            self.recommendations = recommendations;
            if recommendations {
                self.load(None, cx);
            } else {
                self.generation += 1;
                self.picks = None;
                self.error = None;
            }
        }
    }

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.load(None, cx);
        if self.week {
            self.load_week(cx);
        }
    }

    pub(crate) fn tick(&mut self, cx: &mut Context<Self>) {
        if !self.week {
            return;
        }
        let now = Local::now();
        let day_changed = self.week_day != Some(now.date_naive());
        if day_changed {
            self.load_week(cx);
        }
        let deadlines = format::week_deadlines(self.tasks.as_deref().unwrap_or_default(), &now);
        if day_changed || deadlines != self.week_deadlines {
            self.week_deadlines = deadlines;
            cx.notify();
        }
    }

    fn load_week(&mut self, cx: &mut Context<Self>) {
        let today = Local::now().date_naive();
        self.week_day = Some(today);
        self.week_generation += 1;
        let generation = self.week_generation;
        let calendar_on = self.calendar;
        let task = cx.global::<Backend>().run(move |app| async move {
            let from = today.to_string();
            let last = format::week_days(today)[6].to_string();
            let later = (today + Days::new(62)).to_string();
            let calendar = app.calendar();
            let query = ArchiveQuery {
                subscribed_only: true,
                limit: Some(PAGE_SIZE),
                ..ArchiveQuery::default()
            };
            let (notices, todos, dates) = tokio::join!(
                async { app.archive().query(query).await },
                async {
                    if calendar_on {
                        calendar.todos(&from, &last).await.unwrap_or_default()
                    } else {
                        Vec::new()
                    }
                },
                calendar.notice_dates(&from, &later),
            );
            // Each supplement can fail independently; keep the others visible.
            Ok(WeekData {
                notices: notices.map(|page| page.items).unwrap_or_default(),
                todos,
                dates: dates.ok(),
            })
        });
        cx.spawn(async move |this, cx| {
            let load = WeekLoad {
                day: today,
                data: task.await.unwrap_or_default(),
            };
            let _ = this.update(cx, |this, cx| {
                if generation != this.week_generation {
                    return;
                }
                let Some(data) = load.for_day(Local::now().date_naive()) else {
                    return;
                };
                this.week_all_deadlines = data.all_deadlines(this.week_all_deadlines);
                this.week_load = Some(load);
                cx.notify();
            });
        })
        .detach();
    }

    fn load(&mut self, feedback_id: Option<i64>, cx: &mut Context<Self>) {
        if !self.recommendations {
            if let Some(id) = feedback_id {
                self.pending.remove(&id);
            }
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        self.error = None;
        let task = cx
            .global::<Backend>()
            .run(|app| async move { app.personalization().recommendations(8).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(id) = feedback_id {
                    this.pending.remove(&id);
                    cx.notify();
                }
                if generation != this.generation {
                    return;
                }
                match result {
                    Ok(picks) => this.picks = Some(picks),
                    Err(error) => {
                        this.picks = None;
                        this.error = Some(archive_error(&error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_feedback(&mut self, id: i64, value: Option<String>, cx: &mut Context<Self>) {
        if !self.pending.insert(id) {
            return;
        }
        self.error = None;
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.personalization().set_feedback(id, value).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(feedback) => {
                        if let Some(pick) = this.picks.as_mut().and_then(|picks| {
                            picks.items.iter_mut().find(|pick| pick.item.id == id)
                        }) {
                            pick.feedback = feedback;
                        }
                        this.load(Some(id), cx);
                    }
                    Err(error) => {
                        this.pending.remove(&id);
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
