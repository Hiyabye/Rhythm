//! The archive context the sidebar, header and pages share: counts, sources,
//! courses and tasks, the Cybercampus job and the notice feed, reread after
//! writes and page changes and polled while the window is open.

use super::MainWindow;
use crate::{backend::Backend, nav::Page, reader};
use gpui_kit::*;
use rhythm_core::{archive::model::SyncStatus, extensions, storage::feed::FeedStatus};
use std::{future::Future, sync::Arc, time::Duration};

/// A status poll's result: the Cybercampus job and the notice feed.
type StatusRead = Result<(SyncStatus, Option<FeedStatus>), String>;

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
        // This rereads all of 오늘, refused reads included.
        self.today_after_context = false;
        self.refresh_today(cx);
        self.read_context(cx);
    }

    /// Rereads archive context and leaves pages that have become unreachable.
    pub(super) fn read_context(&mut self, cx: &mut Context<Self>) {
        self.context_generation += 1;
        self.context_refreshing = true;
        let generation = self.context_generation;
        let enabled = self.enabled();
        let cybercampus = enabled.contains(&extensions::CYBERCAMPUS);
        let notices = enabled.contains(&extensions::NOTICES);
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
            Ok((summary, sources, groups, courses, tasks, feed, status))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.context_generation {
                    return;
                }
                this.context_refreshing = false;
                let (summary, sources, groups, courses, tasks, feed, status) = match result {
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
                let today_after = std::mem::take(&mut this.today_after_context);
                if archive_finished || feed_finished {
                    this.refresh_after_sync(cx);
                } else if today_after {
                    this.retry_today(cx);
                }
                cx.notify();
            });
        })
        .detach();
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
                this.status_request(cx)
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

    /// Starts a read of the Cybercampus job and the notice feed, unless a
    /// full context refresh, which reads them already, is running: keep a
    /// poll from replacing that result, even if one read takes longer.
    fn status_request(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<(u64, impl Future<Output = StatusRead> + 'static)> {
        if self.context_refreshing {
            return None;
        }
        let notices = self.enabled().contains(&extensions::NOTICES);
        let task = cx.global::<Backend>().run(move |app| async move {
            let job = app.archive().status().await?;
            let feed = match notices {
                true => app.feed().status().await.ok(),
                false => None,
            };
            Ok((job, feed))
        });
        Some((self.context_generation, task))
    }

    /// Reads the status once now, as the next poll would.
    pub(super) fn read_status(&mut self, cx: &mut Context<Self>) {
        let Some((generation, task)) = self.status_request(cx) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if generation == this.context_generation {
                    this.polled(result, cx);
                }
            });
        })
        .detach();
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

    fn polled(&mut self, result: StatusRead, cx: &mut Context<Self>) {
        let shown = self.sync_line();
        let previous_error = self.status_error.clone();
        let finished = match result {
            Ok((job, feed)) => {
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
        if self.status_error != previous_error || self.sync_line() != shown {
            cx.notify();
        }
    }

    fn refresh_after_sync(&mut self, cx: &mut Context<Self>) {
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
