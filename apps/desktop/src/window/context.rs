//! The archive context the sidebar, header and pages share: counts, sources,
//! courses and tasks, the Cybercampus job and the notice feed, reread after
//! writes and page changes and polled while the window is open.

use super::MainWindow;
use crate::{
    backend::Backend,
    nav::{self, Page},
    reader,
};
use gpui_kit::*;
use rhythm_core::{
    archive::{catalog, model::SyncStatus},
    extensions,
    storage::feed::FeedStatus,
};
use std::{sync::Arc, time::Duration};

#[cfg(test)]
pub(crate) struct TestArchiveContextRead {
    pub(crate) running: SyncStatus,
    pub(crate) release: tokio::sync::oneshot::Receiver<()>,
}

#[cfg(test)]
impl Global for TestArchiveContextRead {}

impl MainWindow {
    fn refresh_today(&self, cx: &mut Context<Self>) {
        if self.page == Page::Today {
            if let Some((today, _)) = &self.today {
                today.update(cx, |today, cx| today.refresh(cx));
            }
        }
    }

    /// Rereads the sidebar, header and Today.
    pub(super) fn refresh_context(&mut self, cx: &mut Context<Self>) {
        self.refresh_today(cx);
        self.read_context(cx);
    }

    /// Rereads archive context and leaves pages that have become unreachable.
    fn read_context(&mut self, cx: &mut Context<Self>) {
        self.context_generation += 1;
        self.context_refreshing = true;
        let generation = self.context_generation;
        let enabled = self.enabled();
        let cybercampus = enabled.contains(&extensions::CYBERCAMPUS);
        let notices = enabled.contains(&extensions::NOTICES);
        let email = enabled.contains(&extensions::EMAIL);
        let scheduled = cybercampus && enabled.contains(&extensions::PROACTIVE);
        #[cfg(test)]
        let status_release = cx
            .has_global::<TestArchiveContextRead>()
            .then(|| cx.remove_global::<TestArchiveContextRead>())
            .map(|held| {
                self.set_archive_status(Ok(held.running), cx);
                held.release
            });
        let task = cx.global::<Backend>().run(move |app| async move {
            let archive = app.archive();
            #[cfg(test)]
            if let Some(release) = status_release {
                let _ = release.await;
            }
            let status = archive.status().await;
            let summary = archive.summary().await?;
            let sources = archive.sources().await?;
            let groups = archive.source_groups().await?;
            let courses = if cybercampus {
                app.cybercampus().courses().await.unwrap_or_default()
            } else {
                Vec::new()
            };
            let tasks = if cybercampus {
                app.cybercampus().tasks().await
            } else {
                Ok(Vec::new())
            };
            // Refused while the feed's extension is off.
            let feed = match notices {
                true => app.feed().status().await.ok(),
                false => None,
            };
            let mail_unread = mail_unread(&app, email).await;
            // Only the sync line reads it: a failed read leaves Cybercampus
            // out of the staleness check, as with its automatic check off.
            let cybercampus_interval = match scheduled {
                true => app
                    .proactive()
                    .source_check_interval(catalog::CYBERCAMPUS_SOURCE_ID)
                    .await
                    .ok()
                    .flatten(),
                false => None,
            };
            Ok((
                summary,
                sources,
                groups,
                courses,
                tasks,
                feed,
                status,
                mail_unread,
                cybercampus_interval,
            ))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.context_generation {
                    return;
                }
                this.context_refreshing = false;
                let (
                    summary,
                    sources,
                    groups,
                    courses,
                    tasks,
                    feed,
                    status,
                    mail_unread,
                    cybercampus_interval,
                ) = match result {
                    Ok(context) => {
                        this.context_error = None;
                        context
                    }
                    Err(error) => {
                        if reader::is_maintenance(&error) {
                            this.retry_after_maintenance(cx);
                        }
                        this.context_error = Some(reader::archive_error(&error).into());
                        cx.notify();
                        return;
                    }
                };
                let archive_finished = this.set_archive_status(status, cx);
                this.summary = Some(summary);
                this.cybercampus_interval = cybercampus_interval;
                if let Some(count) = mail_unread {
                    this.mail_unread = count;
                }
                this.sources = sources.into();
                if let Some((reader, _)) = &this.reader {
                    reader.update(cx, |reader, cx| {
                        reader.set_sources(this.sources.clone(), cx)
                    });
                }
                if let Some((list, _)) = &this.list {
                    list.update(cx, |list, cx| {
                        list.set_link_sources(this.sources.clone(), cx)
                    });
                }
                this.groups = groups;
                this.courses = courses;
                let (tasks, error) = match tasks {
                    Ok(tasks) => (tasks, None),
                    Err(error) => (Vec::new(), Some(error)),
                };
                this.tasks = tasks.into();
                this.tasks_failed = error.is_some();
                let calendar_tasks = this.show_tasks(cybercampus);
                this.calendar.update(cx, |calendar, cx| {
                    if calendar_tasks {
                        calendar.set_tasks(this.tasks.clone(), error.as_deref(), cx);
                    } else {
                        calendar.set_tasks(Arc::default(), None, cx);
                    }
                });
                let feed_finished = this.set_feed(feed, cx);
                this.leave_unreachable();
                this.sync_tray(cx);
                if archive_finished || feed_finished {
                    this.refresh_after_sync(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The open Cybercampus tasks, from the same rows the sidebar counts.
    pub(super) fn open_task_count(&self) -> u64 {
        let now = crate::clock::utc_now();
        self.tasks.iter().filter(|task| task.open(now)).count() as u64
    }

    /// The tray's page shortcuts, from the counts already polled here: the
    /// pages the sidebar shows, with unread notices, open tasks and today's
    /// deadlines; a deadline entry appears only when one is due today.
    pub(crate) fn tray_counts(&self) -> crate::tray::Counts {
        let enabled = self.enabled();
        let trashed = self.trashed();
        let summary = self.summary.as_ref();
        let inbox = nav::shown(Page::Inbox, &enabled, trashed)
            .then(|| summary.map_or(0, |summary| summary.unread));
        let tasks = nav::shown(Page::Tasks, &enabled, trashed).then(|| self.open_task_count());
        let due_today = nav::shown(Page::Opportunities, &enabled, trashed)
            .then(|| summary.map_or(0, |summary| summary.due_today))
            .filter(|count| *count > 0);
        crate::tray::Counts {
            inbox,
            tasks,
            due_today,
        }
    }

    /// Hands the tray the counts its menu shows; it never creates a tray.
    pub(super) fn sync_tray(&self, cx: &mut Context<Self>) {
        if let Err(error) = crate::tray::show_counts(self.tray_counts(), cx) {
            eprintln!("트레이 항목을 갱신하지 못했습니다: {error}");
        }
    }

    pub(super) fn set_feed(&mut self, feed: Option<FeedStatus>, cx: &mut Context<Self>) -> bool {
        let finished = self.feed.as_ref().is_some_and(|feed| feed.running)
            && feed.as_ref().is_some_and(|feed| !feed.running);
        self.feed = feed;
        if let Some((list, _)) = &self.list {
            let feed = self.feed.clone();
            list.update(cx, |list, cx| list.set_feed(feed, cx));
        }
        finished
    }

    /// Every two seconds: the Cybercampus job and the notice feed. The sync
    /// line follows them, and a finished job or sync rereads the sidebar and
    /// the list. The 메일 page, while it shows, checks for a finished mail
    /// sync.
    pub(super) async fn poll(this: WeakEntity<Self>, cx: &mut AsyncApp) {
        loop {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let Ok(request) = this.update(cx, |this, cx| {
                if this.page == Page::Calendar {
                    this.calendar.update(cx, |calendar, cx| calendar.tick(cx));
                }
                if this.page == Page::Dday {
                    if let Some((page, _)) = &this.dday {
                        page.update(cx, |page, cx| page.tick(cx));
                    }
                }
                // A sync the page did not start (the automatic one) shows
                // once it ends.
                if let (Page::Mail, None, Some((mail, _))) = (this.page, &this.reader, &this.mail) {
                    mail.update(cx, |mail, cx| mail.tick(cx));
                }
                if this.reader.is_none() {
                    if let Some((today, _)) = &this.today {
                        today.update(cx, |today, cx| today.tick(cx));
                    }
                }
                // The full context refresh already reads status. Keep a poll
                // from replacing that result, even if one read takes longer.
                if this.context_refreshing {
                    return None;
                }
                let notices = this.enabled().contains(&extensions::NOTICES);
                let email = this.enabled().contains(&extensions::EMAIL);
                let task = cx.global::<Backend>().run(move |app| async move {
                    let job = app.archive().status().await?;
                    let feed = match notices {
                        true => app.feed().status().await.ok(),
                        false => None,
                    };
                    // A mail sync ends on its own (the automatic one).
                    Ok((job, feed, mail_unread(&app, email).await))
                });
                Some((this.context_generation, task))
            }) else {
                return;
            };
            let Some((generation, task)) = request else {
                continue;
            };
            let result = task.await;
            if this
                .update(cx, |this, cx| {
                    if generation == this.context_generation {
                        this.polled(result, cx);
                    }
                })
                .is_err()
            {
                return;
            }
        }
    }

    fn set_archive_status(
        &mut self,
        status: Result<SyncStatus, String>,
        cx: &mut Context<Self>,
    ) -> bool {
        match status {
            Ok(job) => {
                self.status_error = None;
                let finished = self.sync.as_ref().is_some_and(|sync| sync.running) && !job.running;
                self.sync = Some(job);
                finished
            }
            Err(error) => {
                if reader::is_maintenance(&error) {
                    self.retry_after_maintenance(cx);
                }
                self.status_error = Some(reader::archive_error(&error).into());
                false
            }
        }
    }

    fn polled(
        &mut self,
        result: Result<(SyncStatus, Option<FeedStatus>, Option<u64>), String>,
        cx: &mut Context<Self>,
    ) {
        let previous_error = self.status_error.clone();
        let previous_mail = self.mail_unread;
        let finished = match result {
            Ok((job, feed, mail_unread)) => {
                if let Some(count) = mail_unread {
                    self.mail_unread = count;
                }
                let archive_finished = self.set_archive_status(Ok(job), cx);
                let feed_finished = self.set_feed(feed, cx);
                archive_finished || feed_finished
            }
            Err(error) => self.set_archive_status(Err(error), cx),
        };
        if finished {
            self.read_context(cx);
            self.refresh_after_sync(cx);
        }
        // Each poll would otherwise redraw the whole window.
        if self.status_error != previous_error
            || self.sync_line() != self.last_sync_line
            || self.mail_unread != previous_mail
        {
            cx.notify();
        }
    }

    pub(super) fn refresh_after_sync(&mut self, cx: &mut Context<Self>) {
        // A context refresh may have started Today's reads before the sync
        // committed. Start them again now that the accepted status is idle.
        self.refresh_today(cx);
        self.refresh_list(cx);
        self.calendar.update(cx, |calendar, cx| calendar.reload(cx));
        if let Some((page, _)) = &self.tasks_page {
            page.update(cx, |page, cx| page.reload(cx));
        }
    }
}

/// The unread mail in every inbox while `email` is on (메일's badge), 0
/// while it is off; `None` when the read failed, so the badge keeps its
/// count (the 메일 page reports the error).
async fn mail_unread(app: &rhythm_core::app::App, email: bool) -> Option<u64> {
    if !email {
        return Some(0);
    }
    app.mail()
        .accounts()
        .await
        .ok()
        .map(|accounts| crate::sidebar::inbox_unread(&accounts))
}
