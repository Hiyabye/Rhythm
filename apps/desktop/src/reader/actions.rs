//! What the reader reads and writes: loading a revision with its images,
//! the read mark, fetching the body and files from the school, and the
//! header's controls.

use super::{
    format::archive_error,
    images::{decode, wanted_images, Picture},
    NoticeReader, ReaderEvent, RevisionItem, RevisionSelect,
};
use crate::{a11y, backend::Backend, clock, dialog, window::MainWindow};
use gpui_kit::{
    component::{
        select::{SelectEvent, SelectState},
        IndexPath,
    },
    *,
};
use rhythm_core::archive::{model::DocumentDetail, reader::Document};
use std::{
    future::Future,
    rc::Rc,
    sync::{atomic::Ordering, Arc},
    time::Duration,
};

const PURGE_QUESTION: &str = "이 공지를 영구 삭제할까요?";
const PURGE_DETAIL: &str = "본문, 첨부 자료, AI 분류 결과가 이 기기에서 지워집니다. 학교 사이트에 남아 있어도 다시 받지 않습니다.";

impl NoticeReader {
    /// Reads a revision (`None` is the latest) with its images. `refresh`
    /// rereads the open one in place, keeping it on screen.
    pub(super) fn load(
        &mut self,
        revision: Option<i64>,
        mark_read: bool,
        refresh: bool,
        cx: &mut Context<Self>,
    ) {
        self.generation += 1;
        let generation = self.generation;
        self.requested = revision;
        self.stale.store(true, Ordering::Relaxed);
        self.stale = Arc::default();
        let stale = self.stale.clone();
        #[cfg(test)]
        let gate = cx
            .try_global::<super::ImageReadGate>()
            .map(|gate| (gate.permits.clone(), gate.loads_done.clone()));
        if !refresh {
            self.loading = true;
            self.focus_title = true;
            self.detail = None;
            self.document = Rc::default();
            self.tables.get_mut().clear();
            self.classification = None;
            self.drop_pictures(cx);
        }
        self.error = None;
        let id = self.id;
        // A feedback write in flight answers for itself.
        let read_interest = !self.interest_pending;
        let interest_writes = self.interest_writes;
        let task = cx.global::<Backend>().run(move |app| async move {
            let detail = app.archive().document(id, revision).await?;
            let document = Document::parse(&detail.body_html);
            let mut images = Vec::new();
            for resource in wanted_images(&document, &detail.resources) {
                #[cfg(test)]
                if let Some((permits, _)) = &gate {
                    permits
                        .acquire()
                        .await
                        .expect("the gate stays open")
                        .forget();
                }
                // Nobody will see the rest: no image reads after the reader
                // closed or a newer load replaced this one.
                if stale.load(Ordering::Relaxed) {
                    break;
                }
                images.push((resource, app.archive().local_image(resource).await));
            }
            #[cfg(test)]
            if let Some((_, loads_done)) = &gate {
                loads_done.fetch_add(1, Ordering::Relaxed);
            }
            // The feedback controls stay usable when this read fails.
            let interest = match read_interest {
                true => app.personalization().feedback(id).await.ok(),
                false => None,
            };
            Ok((detail, document, images, interest))
        });
        let svg = cx.svg_renderer();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let result = match result {
                Ok((detail, document, images, interest)) => {
                    let decoded = cx
                        .background_spawn(async move {
                            images
                                .into_iter()
                                .map(|(id, image)| {
                                    (id, image.and_then(|image| decode(image, &svg)))
                                })
                                .collect::<Vec<_>>()
                        })
                        .await;
                    Ok((detail, document, decoded, interest))
                }
                Err(error) => Err(error),
            };
            let _ = this.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok((detail, document, decoded, interest)) => {
                        this.show(detail, document, decoded, cx);
                        if let Some(interest) =
                            interest.filter(|_| interest_writes == this.interest_writes)
                        {
                            this.interest = interest;
                        }
                        this.load_classification(cx);
                        if mark_read {
                            this.mark_read(cx);
                        }
                        this.request_missing(cx);
                    }
                    Err(error) => this.error = Some(archive_error(&error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn show(
        &mut self,
        detail: DocumentDetail,
        document: Document,
        decoded: Vec<(i64, Result<Picture, String>)>,
        cx: &mut Context<Self>,
    ) {
        self.drop_pictures(cx);
        // A reload alone does not verify an attachment: keep the failures
        // seen until its bytes read again or it is shown again.
        self.file_errors
            .retain(|id, _| detail.resources.iter().any(|resource| resource.id == *id));
        for (id, picture) in decoded {
            match picture {
                Ok(picture) => {
                    self.file_errors.remove(&id);
                    self.pictures.insert(id, picture);
                }
                Err(error) => {
                    self.file_errors.insert(id, archive_error(&error));
                }
            }
        }
        self.detail = Some(detail);
        // A refresh that brings the same text keeps the tables' scrolls.
        if *self.document != document {
            self.tables.get_mut().clear();
            self.document = Rc::new(document);
        }
    }

    /// A failed write never hides the notice.
    fn mark_read(&mut self, cx: &mut Context<Self>) {
        if self
            .detail
            .as_ref()
            .is_none_or(|detail| detail.item.is_read)
        {
            return;
        }
        let id = self.id;
        self.busy = true;
        #[cfg(test)]
        let (resume, finished) = if cx.has_global::<super::ReadMarkGate>() {
            let gate = cx.remove_global::<super::ReadMarkGate>();
            (Some(gate.resume), Some(gate.finished))
        } else {
            (None, None)
        };
        let task = cx.global::<Backend>().run(move |app| async move {
            #[cfg(test)]
            if let Some(resume) = resume {
                let _ = resume.await;
            }
            app.archive().set_state(id, Some(true), None).await
        });
        let owner = self.owner.clone();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let changed = result.is_ok();
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(()) => {
                        if let Some(detail) = &mut this.detail {
                            detail.item.is_read = true;
                        }
                    }
                    Err(error) => this.error = Some(archive_error(&error)),
                }
                cx.notify();
            });
            if changed {
                let _ = owner.update(cx, |window, cx| window.reader_marked_read(id, cx));
            }
            #[cfg(test)]
            if let Some(finished) = finished {
                let _ = finished.send(());
            }
        })
        .detach();
    }

    /// Fetches the latest revision's body, or its files not yet tried, once
    /// each, while its source is on.
    pub(super) fn request_missing(&mut self, cx: &mut Context<Self>) {
        let Some(detail) = &self.detail else {
            return;
        };
        if !self.latest() || detail.removed || !self.source_on() {
            return;
        }
        let summary_only = detail.summary_only;
        let pending = detail.resources.iter().any(|r| r.status == "pending");
        if summary_only && !self.body.requested {
            self.body.requested = true;
            self.fetch_body(cx);
        }
        if !summary_only && !self.files.requested && pending {
            self.files.requested = true;
            self.fetch_files(cx);
        }
    }

    /// Opens `revision` as a choice in 수정 기록 does.
    #[cfg(test)]
    pub(crate) fn open_revision_for_test(&mut self, revision: i64, cx: &mut Context<Self>) {
        self.load(Some(revision), false, false, cx);
    }

    /// The open revision, or while one loads, the one it asked for.
    pub(super) fn revision(&self) -> Option<i64> {
        self.detail
            .as_ref()
            .map(|detail| detail.revision_id)
            .or(self.requested)
    }

    pub(super) fn fetch_body(&mut self, cx: &mut Context<Self>) {
        if self.body.busy {
            return;
        }
        self.body.busy = true;
        self.body.error = None;
        let id = self.id;
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.archive().fetch_body(id).await });
        let owner = self.owner.clone();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let changed = result.is_ok();
            let _ = this.update(cx, |this, cx| {
                this.body.busy = false;
                match result {
                    Ok(revised) => {
                        this.revised = revised;
                        // Filled in place, so the open revision now holds it.
                        this.load(this.revision(), false, true, cx);
                        this.load_dates(cx);
                    }
                    Err(error) => this.body.error = Some(archive_error(&error)),
                }
                cx.notify();
            });
            if changed {
                let _ = owner.update(cx, MainWindow::refresh_after_reader_write);
            }
        })
        .detach();
    }

    fn fetch_files(&mut self, cx: &mut Context<Self>) {
        self.files.busy = true;
        self.files.error = None;
        let id = self.id;
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.archive().fetch_resources(id).await });
        let owner = self.owner.clone();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.files.busy = false;
                if let Err(error) = result {
                    this.files.error = Some(archive_error(&error));
                }
                // Files finished before a failure are stored; show them.
                this.load(this.revision(), false, true, cx);
                cx.notify();
            });
            let _ = owner.update(cx, MainWindow::refresh_after_reader_write);
        })
        .detach();
    }

    /// 다시 내려받기: a resource job, polled once a second until it ends.
    pub(super) fn retry(&mut self, resource: i64, cx: &mut Context<Self>) {
        if !self.source_on() || self.retrying.is_some() || self.files.busy {
            return;
        }
        self.resource_result = None;
        // Set now, so a second click before the reply starts no second job.
        self.retrying = Some(resource);
        cx.notify();
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.archive().retry_resource(resource).await });
        let owner = self.owner.clone();
        cx.spawn(async move |this, cx| {
            let started = task.await;
            let running = started.as_ref().is_ok_and(|status| status.running);
            let finished = started.is_ok() && !running;
            let _ = this.update(cx, |this, cx| {
                match started {
                    Ok(status) => {
                        this.resource_result = Some((resource, Ok(archive_error(&status.message))))
                    }
                    Err(error) => {
                        this.resource_result = Some((resource, Err(archive_error(&error))))
                    }
                }
                this.retrying = running.then_some(resource);
                if !running {
                    this.load(this.revision(), false, false, cx);
                }
                cx.notify();
            });
            if !running {
                if finished {
                    let _ = owner.update(cx, MainWindow::refresh_after_reader_write);
                }
                return;
            }
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let Ok(poll) = owner.update(cx, |_, cx| {
                    cx.global::<Backend>()
                        .run(|app| async move { app.archive().status().await })
                }) else {
                    return;
                };
                let status = poll.await;
                if status.as_ref().is_ok_and(|status| status.running) {
                    continue;
                }
                let finished = status.is_ok();
                let _ = this.update(cx, |this, cx| {
                    this.retrying = None;
                    match status {
                        Ok(status) => {
                            this.resource_result =
                                Some((resource, Ok(archive_error(&status.message))));
                            this.load(this.revision(), false, false, cx);
                            // A downloaded PDF can become the body and bring dates.
                            this.load_dates(cx);
                        }
                        Err(error) => {
                            this.resource_result = Some((resource, Err(archive_error(&error))))
                        }
                    }
                    cx.notify();
                });
                if finished {
                    let _ = owner.update(cx, MainWindow::refresh_after_reader_write);
                }
                return;
            }
        })
        .detach();
    }

    pub(super) fn reveal(&mut self, resource: i64, cx: &mut Context<Self>) {
        let task = dialog::reveal_resource(resource, cx);
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.file_errors.remove(&resource);
                    }
                    Err(error) => {
                        this.file_errors.insert(resource, archive_error(&error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn open_link(&mut self, url: &str, cx: &mut Context<Self>) {
        if let Err(error) = dialog::open_original(url, cx) {
            self.error = Some(archive_error(&error));
            cx.notify();
        }
    }

    /// Dates are a supplement: without them the body stays readable.
    pub(super) fn load_dates(&mut self, cx: &mut Context<Self>) {
        let id = self.id;
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.archive().document_dates(id).await });
        cx.spawn(async move |this, cx| {
            let dates = task.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.dates = dates;
                cx.notify();
            });
        })
        .detach();
    }

    /// The open revision's label, filled in after the body. Optional, so a
    /// failed read shows none.
    pub(super) fn load_classification(&mut self, cx: &mut Context<Self>) {
        let Some(revision) = self.revision().filter(|_| self.ai_on()) else {
            return;
        };
        let (id, generation) = (self.id, self.generation);
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.ai().classification(id, revision).await });
        cx.spawn(async move |this, cx| {
            let classification = task.await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                if generation == this.generation && this.revision() == Some(revision) {
                    this.classification = classification;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn load_similar(&mut self, cx: &mut Context<Self>) {
        if !self.ai_on() {
            return;
        }
        let id = self.id;
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.ai().similar_notices(id).await });
        cx.spawn(async move |this, cx| {
            if let Ok(similar) = task.await {
                let _ = this.update(cx, |this, cx| {
                    this.similar = similar;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Runs one store write of the header's controls, which stay disabled
    /// until it ends; lists refresh after it, and `done` applies its answer.
    pub(super) fn write<T, Fut>(
        &mut self,
        call: impl FnOnce(&Backend) -> Fut,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) where
        T: 'static,
        Fut: Future<Output = Result<T, String>> + 'static,
    {
        if self.busy || self.detail.is_none() {
            return;
        }
        self.busy = true;
        self.error = None;
        let task = call(cx.global::<Backend>());
        let owner = self.owner.clone();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            if result.is_ok() {
                // Refresh before `done`, which may close the reader after a purge.
                let _ = owner.update(cx, MainWindow::refresh_after_reader_write);
            }
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                // Writes run one at a time, so no feedback write is left.
                this.interest_pending = false;
                match result {
                    Ok(value) => done(this, value, cx),
                    Err(error) => this.error = Some(archive_error(&error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn toggle_read(&mut self, cx: &mut Context<Self>) {
        let Some(value) = self.detail.as_ref().map(|detail| !detail.item.is_read) else {
            return;
        };
        let id = self.id;
        self.write(
            |backend| {
                backend.run(move |app| async move {
                    app.archive().set_state(id, Some(value), None).await
                })
            },
            move |this, (), _| {
                if let Some(detail) = &mut this.detail {
                    detail.item.is_read = value;
                }
                this.feedback = Some(
                    if value {
                        "읽음으로 표시했습니다."
                    } else {
                        "읽지 않음으로 표시했습니다."
                    }
                    .into(),
                );
            },
            cx,
        );
    }

    pub(super) fn toggle_saved(&mut self, cx: &mut Context<Self>) {
        let Some(value) = self.detail.as_ref().map(|detail| !detail.item.saved) else {
            return;
        };
        let id = self.id;
        self.write(
            |backend| {
                backend.run(move |app| async move {
                    app.archive().set_state(id, None, Some(value)).await
                })
            },
            move |this, (), _| {
                if let Some(detail) = &mut this.detail {
                    detail.item.saved = value;
                }
                this.feedback = Some(
                    if value {
                        "보관함에 저장했습니다."
                    } else {
                        "저장을 해제했습니다."
                    }
                    .into(),
                );
            },
            cx,
        );
    }

    pub(crate) fn can_restore(&self) -> bool {
        !self.busy
            && self
                .detail
                .as_ref()
                .is_some_and(|detail| detail.item.trashed)
    }

    /// 휴지통 keeps the content, so moving there asks nothing; deleting for
    /// good does.
    pub(crate) fn set_trashed(&mut self, trash: bool, window: &Window, cx: &mut Context<Self>) {
        let id = self.id;
        let from = a11y::Opener::record(window, cx);
        self.write(
            |backend| {
                backend.run(move |app| async move {
                    if trash {
                        app.archive().trash(&[id]).await
                    } else {
                        app.archive().restore(&[id]).await
                    }
                })
            },
            move |this, (), cx| {
                if let Some(detail) = &mut this.detail {
                    detail.item.trashed = trash;
                }
                this.trash_moved = Some((from, trash));
                cx.emit(ReaderEvent::Trash(trash));
            },
            cx,
        );
    }

    pub(super) fn purge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.detail.is_none() {
            return;
        }
        let confirmed = dialog::confirm(
            PURGE_QUESTION,
            PURGE_DETAIL,
            "영구 삭제",
            dialog::Kind::Destructive,
            window,
            cx,
        );
        cx.spawn(async move |this, cx| {
            // Only 영구 삭제 answers yes.
            if !confirmed.await {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let id = this.id;
                this.write(
                    |backend| {
                        backend
                            .run(move |app| async move { app.archive().purge(Some(&[id])).await })
                    },
                    |_, (), cx| cx.emit(ReaderEvent::Purged),
                    cx,
                );
            });
        })
        .detach();
    }

    /// `None` takes the feedback back.
    pub(super) fn set_interest(&mut self, value: Option<&'static str>, cx: &mut Context<Self>) {
        if self.busy || self.detail.is_none() {
            return;
        }
        let id = self.id;
        self.interest_writes += 1;
        self.interest_pending = true;
        self.feedback = None;
        self.write(
            |backend| {
                backend.run(move |app| async move {
                    app.personalization()
                        .set_feedback(id, value.map(Into::into))
                        .await
                })
            },
            |this, saved: Option<String>, _| {
                this.feedback = Some(
                    if saved.is_some() {
                        "관심 표시를 저장했습니다. 언제든 취소하거나 바꿀 수 있습니다."
                    } else {
                        "관심 표시를 취소했습니다."
                    }
                    .into(),
                );
                this.interest = saved;
            },
            cx,
        );
    }

    /// Keeps the 수정 기록 select in step with the open notice.
    pub(super) fn sync_revision_select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(detail) = self.detail.as_ref().filter(|d| d.revisions.len() > 1) else {
            self.revision_select = None;
            return;
        };
        let count = detail.revisions.len();
        let items: Vec<RevisionItem> = detail
            .revisions
            .iter()
            .enumerate()
            .map(|(index, revision)| RevisionItem {
                id: revision.id,
                title: format!(
                    "{} · 버전 {}{}",
                    clock::archive_date(Some(&revision.collected_at), Some(self.clock)),
                    count - index,
                    if index == 0 { " (최신)" } else { "" }
                )
                .into(),
            })
            .collect();
        let selected = items.iter().position(|item| item.id == detail.revision_id);
        if self
            .revision_select
            .as_ref()
            .is_some_and(|select| select.items == items && select.selected == selected)
        {
            return;
        }
        let state = cx.new(|cx| {
            SelectState::new(
                items.clone(),
                selected.map(|row| IndexPath::default().row(row)),
                window,
                cx,
            )
        });
        let subscription = cx.subscribe(
            &state,
            |this, _, event: &SelectEvent<Vec<RevisionItem>>, cx| {
                let SelectEvent::Confirm(Some(revision)) = event else {
                    return;
                };
                if this.revision() != Some(*revision) {
                    this.load(Some(*revision), false, false, cx);
                }
            },
        );
        self.revision_select = Some(RevisionSelect {
            items,
            selected,
            state,
            _subscription: subscription,
        });
    }
}
