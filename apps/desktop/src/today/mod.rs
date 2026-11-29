//! The 오늘 page: first-run guidance and the ranked notices from core.

mod format;
mod view;

use crate::{backend::Backend, nav::Pane, reader::archive_error};
use gpui_kit::*;
use rhythm_core::{
    archive::model::SourceInfo, extensions,
    storage::personalization::PersonalizationRecommendations,
};
use std::{collections::HashSet, sync::Arc};

pub(crate) enum TodayEvent {
    Open(i64),
    Settings(Pane),
}

#[derive(Default)]
pub(crate) struct Today {
    recommendations: bool,
    week: bool,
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
        cx: &mut Context<Self>,
    ) {
        self.week = enabled.contains(&extensions::WEEK);
        self.sources_on =
            enabled.contains(&extensions::NOTICES) || enabled.contains(&extensions::CYBERCAMPUS);
        self.archive_empty = archive_empty;
        self.sources = sources.clone();
        let recommendations = enabled.contains(&extensions::RECOMMENDATIONS);
        if self.recommendations != recommendations {
            self.recommendations = recommendations;
            if recommendations {
                self.refresh(cx);
            } else {
                self.generation += 1;
                self.picks = None;
                self.error = None;
            }
        }
    }

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.load(None, cx);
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
