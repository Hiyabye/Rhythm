//! The notice reader (#346) shows
//! one stored revision drawn natively from core's document tree, with its
//! images from verified local bytes, its attachments listed for the file
//! manager (never opened) and links handed to the OS browser on a click.
//! Opening a feed notice fetches its body, then its files, from the school.
//! Its controls mark it read or saved, move it to
//! or from 휴지통, delete it for good, record 관심 피드백 and pick a kept
//! version; while `ai` is on it also shows the classification and similar
//! notices.

mod body;
mod format;
mod text;

use crate::a11y::RevealExt as _;
use crate::theme::text::Tabular as _;
use crate::{
    a11y,
    backend::Backend,
    calendar::{notice_date_todo, TodoPrefill},
    clock::{self, ClockFormat},
    dialog,
    icon::{icon, Name},
    nav::Link,
    preview::{Preview, Subject},
    sidebar,
    theme::{self, Palette},
    window::MainWindow,
};
use body::Body;
use format::resource_status;
pub(crate) use format::{
    archive_error, archive_size, notice_date_kind, notice_date_mark, notice_date_span,
    notice_date_time, tenths,
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        searchable_list::SearchableListItem,
        select::{Select, SelectEvent, SelectState},
        IndexPath, Selectable as _, Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::{
    app::LocalImage,
    archive::{
        model::{DocumentDetail, ResourceRecord, SourceInfo},
        reader::{Block, Document},
    },
    storage::{
        intelligence::{AiClassification, SimilarNotice},
        notice_dates::NoticeDate,
    },
};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    future::Future,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use text::Colors;

actions!(reader, [CloseReader]);

/// The reader's key context. The main window takes it too while a reader is
/// open, so Escape closes the reader wherever focus is in the window.
pub(crate) const CONTEXT: &str = "NoticeReader";

/// Escape leaves the reader.
pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", CloseReader, Some(CONTEXT))]);
}

pub(crate) enum ReaderEvent {
    /// 목록으로 돌아가기 or Escape.
    Close,
    /// 읽기 on a similar notice.
    Open(i64),
    Calendar(TodoPrefill),
    Link(Link),
}

impl EventEmitter<ReaderEvent> for NoticeReader {}

/// Lets the close-race test control when the pending read mark reaches the store.
#[cfg(test)]
pub(crate) struct ReadMarkGate {
    pub(crate) resume: tokio::sync::oneshot::Receiver<()>,
    pub(crate) finished: tokio::sync::oneshot::Sender<()>,
}

#[cfg(test)]
impl Global for ReadMarkGate {}

/// While set, each image read of a load waits for a permit, and a load whose
/// image reads have ended (all done or stopped) counts in `loads_done`, so a
/// test can close the reader between two reads.
#[cfg(test)]
pub(crate) struct ImageReadGate {
    pub(crate) permits: Arc<tokio::sync::Semaphore>,
    pub(crate) loads_done: Arc<std::sync::atomic::AtomicUsize>,
}

#[cfg(test)]
impl Global for ImageReadGate {}

/// A decoded image and its size in image pixels, drawn at that size in
/// points unless the page is narrower.
struct Picture {
    image: Arc<RenderImage>,
    width: f32,
    height: f32,
}

/// One version in 보관 이력.
#[derive(Clone, PartialEq)]
struct RevisionItem {
    id: i64,
    title: SharedString,
}

impl SearchableListItem for RevisionItem {
    type Value = i64;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &i64 {
        &self.id
    }
}

/// The 보관 이력 select, made again when its versions, their wording or the
/// open one change.
struct RevisionSelect {
    items: Vec<RevisionItem>,
    selected: Option<usize>,
    state: Entity<SelectState<Vec<RevisionItem>>>,
    _subscription: Subscription,
}

/// One fetch from the school (the body, or the files after it).
#[derive(Default)]
struct Fetch {
    requested: bool,
    busy: bool,
    error: Option<String>,
}

pub(crate) struct NoticeReader {
    /// Writes can finish after the reader is gone.
    owner: WeakEntity<MainWindow>,
    id: i64,
    detail: Option<DocumentDetail>,
    document: Rc<Document>,
    pictures: HashMap<i64, Picture>,
    /// Local files found missing or damaged, kept until they read again or
    /// are shown in the file manager.
    file_errors: HashMap<i64, String>,
    /// Files whose 무결성 정보 (the SHA-256) is open.
    hashes_shown: HashSet<i64>,
    /// The extensions that are on, which decide whether this notice's source
    /// may fetch anything.
    enabled: Vec<&'static str>,
    sources: Arc<[SourceInfo]>,
    clock: ClockFormat,
    loading: bool,
    error: Option<String>,
    feedback: Option<String>,
    body: Fetch,
    files: Fetch,
    /// The school's text differed from the feed's when the body came.
    revised: bool,
    /// A 다시 내려받기 job is running.
    retrying: bool,
    /// A write of the header's controls is running; they wait for it.
    busy: bool,
    /// 관심 있어요 (`interested`) or 관심 없어요 (`not_interested`).
    interest: Option<String>,
    /// Counts feedback writes, so a read that started before one never
    /// replaces its answer.
    interest_writes: u64,
    interest_pending: bool,
    /// Found in the latest text, so shown only while that version is open.
    dates: Vec<NoticeDate>,
    classification: Option<AiClassification>,
    /// From the latest revision's stored vector, whichever version is open.
    similar: Vec<SimilarNotice>,
    /// The similar notices' 읽기 buttons, which show a hover preview.
    similar_focus: a11y::Handles<i64>,
    /// The board link under the title, which shows a hover preview.
    source_focus: FocusHandle,
    revision_select: Option<RevisionSelect>,
    /// Drops the answers of loads that a newer one replaced.
    generation: u64,
    /// The revision the latest load asked for (`None`: the latest), so a
    /// reload that starts before its answer keeps that choice.
    requested: Option<i64>,
    /// Set once the latest load's answer can no longer be shown (a newer
    /// load replaced it or the reader closed), so its images stop reading.
    stale: Arc<AtomicBool>,
    focus: FocusHandle,
    /// Takes focus on its first frame, so Escape reaches it.
    focused: bool,
    /// The notice's title, which takes focus once a version has loaded, and
    /// keeps it while a refresh rereads the open one.
    title_focus: FocusHandle,
    focus_title: bool,
    /// 휴지통으로 이동 and the 복원 that replaces it: each hands focus to
    /// the other, so a keyboard user stays on the control (`from` is the
    /// focus when it was pressed; the move gives way if that changed).
    trash_focus: FocusHandle,
    restore_focus: FocusHandle,
    trash_moved: Option<(a11y::Opener, bool)>,
    /// The body region: a
    /// tab stop whose arrow and page keys scroll the body.
    body_focus: FocusHandle,
    /// The page column's scroll, which the body region's vertical keys move.
    page_scroll: ScrollHandle,
    /// The open document's tables' sideways scrolls (`Body::tables`).
    tables: RefCell<HashMap<u64, ScrollHandle>>,
}

impl NoticeReader {
    pub(crate) fn new(
        id: i64,
        revision: Option<i64>,
        enabled: Vec<&'static str>,
        clock: ClockFormat,
        page_scroll: ScrollHandle,
        owner: WeakEntity<MainWindow>,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        cx.on_release(|this, cx| {
            this.stale.store(true, Ordering::Relaxed);
            this.drop_pictures(cx);
        })
        .detach();
        let mut this = Self {
            owner,
            id,
            detail: None,
            document: Rc::default(),
            pictures: HashMap::new(),
            file_errors: HashMap::new(),
            hashes_shown: HashSet::new(),
            enabled,
            sources: Arc::default(),
            clock,
            loading: true,
            error: None,
            feedback: None,
            body: Fetch::default(),
            files: Fetch::default(),
            revised: false,
            retrying: false,
            busy: false,
            interest: None,
            interest_writes: 0,
            interest_pending: false,
            dates: Vec::new(),
            classification: None,
            similar: Vec::new(),
            similar_focus: a11y::Handles::default(),
            source_focus: cx.focus_handle(),
            revision_select: None,
            generation: 0,
            requested: revision,
            stale: Arc::default(),
            focus,
            focused: false,
            title_focus: cx.focus_handle(),
            focus_title: true,
            trash_focus: cx.focus_handle(),
            restore_focus: cx.focus_handle(),
            trash_moved: None,
            body_focus: cx.focus_handle().tab_stop(true),
            page_scroll,
            tables: RefCell::default(),
        };
        this.load(revision, true, false, cx);
        this.load_dates(cx);
        this.load_similar(cx);
        this
    }

    pub(crate) fn set_sources(&mut self, sources: Arc<[SourceInfo]>, cx: &mut Context<Self>) {
        self.sources = sources;
        cx.notify();
    }

    fn link_is_reachable(&self, link: &Link) -> bool {
        sidebar::link_target(link, &self.enabled, &self.sources).is_some()
    }

    /// Follows the extension switches and the clock setting while open; a
    /// source turned on may now fetch what it could not.
    pub(crate) fn update_settings(
        &mut self,
        enabled: Vec<&'static str>,
        clock: ClockFormat,
        cx: &mut Context<Self>,
    ) {
        let ai_was_on = self.ai_on();
        self.enabled = enabled;
        self.clock = clock;
        if self.ai_on() && !ai_was_on {
            self.load_classification(cx);
            self.load_similar(cx);
        }
        self.request_missing(cx);
        cx.notify();
    }

    /// Whether `ai` is on; core refuses its reads otherwise.
    fn ai_on(&self) -> bool {
        self.enabled.contains(&rhythm_core::extensions::AI)
    }

    fn drop_pictures(&mut self, cx: &mut App) {
        for (_, picture) in self.pictures.drain() {
            cx.drop_image(picture.image, None);
        }
    }

    /// Whether this notice's source extension is on, so it may fetch.
    fn source_on(&self) -> bool {
        let Some(detail) = &self.detail else {
            return false;
        };
        rhythm_core::archive::definitions()
            .iter()
            .find(|source| source.id == detail.item.source_id)
            .is_some_and(|source| {
                self.enabled
                    .contains(&rhythm_core::extensions::owner(&source.family))
            })
    }

    fn latest(&self) -> bool {
        self.detail.as_ref().is_some_and(|detail| {
            detail.revisions.first().map(|r| r.id) == Some(detail.revision_id)
        })
    }

    /// Reads a revision (`None` is the latest) with its images. `refresh`
    /// rereads the open one in place, keeping it on screen.
    fn load(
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
            .try_global::<ImageReadGate>()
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

    fn show(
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
        let (resume, finished) = if cx.has_global::<ReadMarkGate>() {
            let gate = cx.remove_global::<ReadMarkGate>();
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
    fn request_missing(&mut self, cx: &mut Context<Self>) {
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

    /// Opens `revision` as a choice in 보관 이력 does.
    #[cfg(test)]
    pub(crate) fn open_revision_for_test(&mut self, revision: i64, cx: &mut Context<Self>) {
        self.load(Some(revision), false, false, cx);
    }

    /// The open revision, or while one loads, the one it asked for.
    fn revision(&self) -> Option<i64> {
        self.detail
            .as_ref()
            .map(|detail| detail.revision_id)
            .or(self.requested)
    }

    fn fetch_body(&mut self, cx: &mut Context<Self>) {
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
    fn retry(&mut self, resource: i64, cx: &mut Context<Self>) {
        if !self.source_on() || self.retrying || self.files.busy {
            return;
        }
        self.error = None;
        // Set now, so a second click before the reply starts no second job.
        self.retrying = true;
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
                    Ok(status) => this.feedback = Some(archive_error(&status.message)),
                    Err(error) => this.error = Some(archive_error(&error)),
                }
                this.retrying = running;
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
                    this.retrying = false;
                    match status {
                        Ok(status) => {
                            this.feedback = Some(archive_error(&status.message));
                            this.load(this.revision(), false, false, cx);
                            // A downloaded PDF can become the body and bring dates.
                            this.load_dates(cx);
                        }
                        Err(error) => this.error = Some(archive_error(&error)),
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

    fn reveal(&mut self, resource: i64, cx: &mut Context<Self>) {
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

    fn open_link(&mut self, url: &str, cx: &mut Context<Self>) {
        if let Err(error) = dialog::open_original(url, cx) {
            self.error = Some(archive_error(&error));
            cx.notify();
        }
    }

    /// Dates are a supplement: without them the body stays readable.
    fn load_dates(&mut self, cx: &mut Context<Self>) {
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
    fn load_classification(&mut self, cx: &mut Context<Self>) {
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

    fn load_similar(&mut self, cx: &mut Context<Self>) {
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
    fn write<T, Fut>(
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

    fn toggle_read(&mut self, cx: &mut Context<Self>) {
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

    fn toggle_saved(&mut self, cx: &mut Context<Self>) {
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
                        "보관함에서 해제했습니다."
                    }
                    .into(),
                );
            },
            cx,
        );
    }

    /// 휴지통 keeps the content, so moving there asks nothing; deleting for
    /// good does.
    fn set_trashed(&mut self, trash: bool, window: &Window, cx: &mut Context<Self>) {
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
            move |this, (), _| {
                if let Some(detail) = &mut this.detail {
                    detail.item.trashed = trash;
                }
                this.trash_moved = Some((from, trash));
                this.feedback = Some(
                    if trash {
                        "휴지통으로 옮겼습니다. 휴지통에서 언제든 복원할 수 있습니다."
                    } else {
                        "휴지통에서 복원했습니다."
                    }
                    .into(),
                );
            },
            cx,
        );
    }

    fn purge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.detail.is_none() {
            return;
        }
        let confirmed = dialog::confirm(PURGE_WARNING, "영구 삭제", window, cx);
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
                    |_, (), cx| cx.emit(ReaderEvent::Close),
                    cx,
                );
            });
        })
        .detach();
    }

    /// `None` takes the feedback back.
    fn set_interest(&mut self, value: Option<&'static str>, cx: &mut Context<Self>) {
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
                        "피드백을 저장했습니다. 언제든 취소하거나 바꿀 수 있습니다."
                    } else {
                        "피드백을 취소했습니다."
                    }
                    .into(),
                );
                this.interest = saved;
            },
            cx,
        );
    }

    /// Keeps the 보관 이력 select in step with the open notice.
    fn sync_revision_select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                    "{} · 버전 {}",
                    clock::archive_date(Some(&revision.collected_at), Some(self.clock)),
                    count - index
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

const PURGE_WARNING: &str = "이 공지를 영구 삭제할까요? 본문, 첨부 자료, AI 결과가 이 기기에서 지워집니다. 학교 사이트에 남아 있어도 다시 가져오지 않습니다.";

/// The downloaded resources the body shows as images, each once.
fn wanted_images(document: &Document, resources: &[ResourceRecord]) -> Vec<i64> {
    fn urls<'a>(blocks: &'a [Block], out: &mut Vec<&'a str>) {
        for block in blocks {
            match block {
                Block::Image { url, .. } => out.push(url),
                Block::List { items, .. } => items.iter().for_each(|item| urls(item, out)),
                Block::Table(table) => table.cells.iter().for_each(|cell| urls(&cell.blocks, out)),
                Block::Quote(blocks) | Block::Indent(blocks) => urls(blocks, out),
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    urls(&document.blocks, &mut found);
    let mut ids = Vec::new();
    for url in found {
        if let Some(resource) = image_resource(url, resources).filter(|r| r.status == "downloaded")
        {
            if !ids.contains(&resource.id) {
                ids.push(resource.id);
            }
        }
    }
    ids
}

fn inline_image_node(order: u64, alt: &str) -> a11y::Node {
    div()
        .id(("reader-image", order as usize))
        .test_support()
        .when(!alt.is_empty(), |image| {
            image.role(Role::Image).aria_label(alt.to_owned())
        })
}

/// The resource an image block names. Archives from v0.2.0 may hold an
/// inline image only as an attachment of the same URL; core checks the
/// bytes either way.
fn image_resource<'a>(url: &str, resources: &'a [ResourceRecord]) -> Option<&'a ResourceRecord> {
    resources
        .iter()
        .find(|r| r.kind == "image" && r.url == url)
        .or_else(|| resources.iter().find(|r| r.url == url))
}

fn decode(image: LocalImage, svg: &SvgRenderer) -> Result<Picture, String> {
    let format = match image.mime {
        "image/png" => ImageFormat::Png,
        "image/jpeg" => ImageFormat::Jpeg,
        "image/gif" => ImageFormat::Gif,
        "image/webp" => ImageFormat::Webp,
        _ => return Err(UNREADABLE.into()),
    };
    let image = Image::from_bytes(format, image.bytes)
        .to_image_data(svg.clone())
        .map_err(|_| UNREADABLE.to_owned())?;
    let size = image.size(0);
    if size.width.0 <= 0 || size.height.0 <= 0 {
        return Err(UNREADABLE.into());
    }
    Ok(Picture {
        width: size.width.0 as f32,
        height: size.height.0 as f32,
        image,
    })
}

const UNREADABLE: &str = "로컬 이미지 형식을 확인하지 못했습니다. 다시 내려받아 주세요.";

/// The status line under the header (`.archive-local-status`).
fn local_status(detail: &DocumentDetail, file_errors: &HashMap<i64, String>) -> String {
    if detail.summary_only {
        return "아직 공지 요약만 있습니다. 본문은 학교 사이트에서 가져와 이 기기에 보관합니다."
            .into();
    }
    let files = if detail
        .resources
        .iter()
        .any(|r| file_errors.contains_key(&r.id))
    {
        "일부 로컬 자료가 없거나 손상되었을 수 있습니다. 아래에서 확인하거나 다시 내려받아 주세요."
    } else if detail.resources.iter().all(|r| r.status == "downloaded") {
        "연결된 자료도 모두 저장되어 있습니다."
    } else {
        "일부 자료는 로컬에 없습니다. 아래에서 상태를 확인하세요."
    };
    if detail.body_html.is_empty() && detail.body_text.is_empty() {
        if detail.resources.is_empty() {
            "본문은 지원되지 않아 로컬에 보관되지 않았습니다.".into()
        } else {
            format!("본문은 지원되지 않아 로컬에 보관되지 않았습니다. {files}")
        }
    } else {
        format!("본문은 로컬에 보관되어 있습니다. {files}")
    }
}

impl Focusable for NoticeReader {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl NoticeReader {
    /// A note above the meta line, named by its text (it may hold buttons).
    fn note(palette: &Palette, text: &'static str) -> a11y::Node {
        // `.reader-trash`
        div()
            .id(text)
            .test_support()
            .role(Role::Note)
            .aria_label(text)
            .w_full()
            .my(px(10.))
            .px(px(14.))
            .py(px(10.))
            .rounded(theme::radius::PANEL)
            .bg(palette.soft)
            .text_size(px(12.))
            .child(text)
    }

    fn header(&self, detail: &DocumentDetail, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let classification = self
            .classification
            .as_ref()
            .filter(|_| self.ai_on())
            .map(|c| {
                format!(
                    "분류 · {}{}",
                    c.category,
                    if c.low_confidence {
                        " · 확신 낮음"
                    } else {
                        ""
                    }
                )
            });
        let meta = [
            Some(clock::archive_date(Some(&detail.item.published_at), None)),
            detail.item.author.clone(),
            detail.item.category.clone(),
        ];
        // The meta line is read as one label, as it shows.
        let meta_line = meta
            .iter()
            .flatten()
            .chain(classification.as_ref())
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" · ");
        let url = detail.canonical_url.clone();
        let busy = self.busy;
        let trashed = detail.item.trashed;
        let board = Link::Board(detail.item.source_id.clone());
        let source_name = detail.item.source_name.clone();
        let source = if self.link_is_reachable(&board) {
            div()
                .h_flex()
                .child(
                    Preview::new(
                        "reader-source-preview",
                        Subject::Board(detail.item.source_id.clone()),
                        self.clock,
                        &self.source_focus,
                        Button::new("reader-source")
                            .track_focus(&self.source_focus)
                            .link()
                            .xsmall()
                            .label(source_name)
                            .max_w_full()
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(ReaderEvent::Link(board.clone()));
                            })),
                    )
                    .min_w_0()
                    .max_w_full(),
                )
                .into_any_element()
        } else {
            a11y::label("reader-source", source_name)
                .text_size(px(11.))
                .text_color(palette.secondary)
                .into_any_element()
        };
        div()
            .v_flex()
            .w_full()
            .mt(px(12.))
            .mb(px(28.))
            .pb(px(25.))
            .border_b_1()
            .border_color(palette.line)
            .child(source)
            .child(
                a11y::heading("reader-title", 1, detail.item.title.clone())
                    .track_focus(&self.title_focus)
                    .my(px(12.))
                    .text_size(px(25.))
                    .font_weight(crate::fonts::weight(600))
                    .line_height(relative(1.6)),
            )
            .when(trashed, |this| {
                this.child(
                    Self::note(
                        palette,
                        "휴지통에 있는 공지입니다. 목록, 검색, 추천과 알림에 나타나지 않습니다.",
                    )
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(12.))
                    .gap_y(px(10.))
                    .mb(px(14.))
                    .child(
                        Button::new("reader-restore")
                            .track_focus(&self.restore_focus)
                            .small()
                            .outline()
                            .label("복원")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.set_trashed(false, window, cx)
                            })),
                    )
                    .child(
                        Button::new("reader-purge")
                            .small()
                            .outline()
                            .text_color(palette.danger)
                            .label("영구 삭제")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.purge(window, cx)
                            })),
                    ),
                )
            })
            .when(detail.removed, |this| {
                this.child(Self::note(
                    palette,
                    "원문 삭제됨 · 학교 사이트에서 삭제된 공지입니다. 저장해 둔 내용은 이 기기에 남아 있습니다.",
                ))
            })
            .when(self.revised, |this| {
                this.child(Self::note(
                    palette,
                    "원문이 수정됨 · 학교 사이트의 본문이 받아 둔 요약과 달라서 현재 본문을 보관했습니다.",
                ))
            })
            .child(
                div()
                    .id("reader-meta")
                    .role(Role::Label)
                    .aria_value(meta_line)
                    .h_flex()
                    .flex_wrap()
                    .gap_x(px(10.))
                    .text_size(px(12.))
                    .text_color(palette.secondary)
                    // The first item is the published date.
                    .children(meta.into_iter().enumerate().flat_map(|(index, item)| {
                        item.map(|item| div().when(index == 0, |date| date.tabular()).child(item))
                    }))
                    .when_some(classification, |this, label| {
                        this.child(div().text_size(px(11.)).child(label))
                    }),
            )
            .child(
                actions_row()
                    .child(
                        Button::new("reader-read")
                            .small()
                            .outline()
                            .label(if detail.item.is_read {
                                "읽지 않음으로 표시"
                            } else {
                                "읽음으로 표시"
                            })
                            .disabled(busy)
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_read(cx)),
                            ),
                    )
                    .child(
                        Button::new("reader-save")
                            .small()
                            .outline()
                            .label(if detail.item.saved {
                                "저장 해제"
                            } else {
                                "보관함에 저장"
                            })
                            .disabled(busy)
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_saved(cx)),
                            ),
                    )
                    .child(
                        Button::new("reader-original")
                            .link()
                            .label("학교 원문 열기")
                            .child(icon(Name::External).size(px(14.)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.open_link(&url, cx)
                            })),
                    )
                    .when(!trashed, |this| {
                        this.child(
                            Button::new("reader-trash")
                                .track_focus(&self.trash_focus)
                                .link()
                                .role(Role::Button)
                                .label("휴지통으로 이동")
                                .disabled(busy)
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.set_trashed(true, window, cx)
                                })),
                        )
                    }),
            )
            .child(self.interest_row(busy, cx))
            .child(
                a11y::label("reader-local-status", local_status(detail, &self.file_errors))
                    .text_size(px(13.))
                    .line_height(relative(1.9))
                    .text_color(palette.secondary),
            )
            .when_some(self.revision_select.as_ref(), |this, select| {
                // `.revision-label`
                this.child(
                    div()
                        .v_flex()
                        .gap(px(7.))
                        .mt(px(18.))
                        .text_size(px(11.))
                        .text_color(palette.secondary)
                        .child("보관 이력")
                        .child(
                            Select::new(&select.state)
                                .small()
                                .w(px(260.))
                                .menu_width(px(260.))
                                .accessibility_label("보관 이력")
                                .disabled(self.loading),
                        ),
                )
            })
    }

    /// `관심 피드백`: each choice toggles, and 피드백 취소 takes it back.
    fn interest_row(&self, busy: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let current = self.interest.as_deref();
        let choice = |id: &'static str, value: &'static str, label: &'static str| {
            let pressed = current == Some(value);
            Button::new(id)
                .small()
                .outline()
                .label(label)
                .selected(pressed)
                .toggled(pressed)
                .disabled(busy)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_interest((!pressed).then_some(value), cx)
                }))
        };
        let interested = choice("reader-interested", "interested", "관심 있어요");
        let not_interested = choice("reader-not-interested", "not_interested", "관심 없어요");
        actions_row()
            .id("reader-interest")
            .role(Role::Group)
            .aria_label(INTEREST_QUESTION)
            .mt(px(0.))
            .text_size(px(13.))
            .child(INTEREST_QUESTION)
            .child(interested)
            .child(not_interested)
            .when(current.is_some(), |this| {
                this.child(
                    Button::new("reader-interest-clear")
                        .link()
                        .role(Role::Button)
                        .label("피드백 취소")
                        .disabled(busy)
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.set_interest(None, cx)),
                        ),
                )
            })
    }

    /// A section below the body (`.reader-resources`): its heading with a
    /// count, then a footnote.
    fn section(palette: &Palette, title: &'static str, count: usize, note: &'static str) -> Div {
        div()
            .v_flex()
            .w_full()
            .mt(px(45.))
            .pt(px(25.))
            .border_t_1()
            .border_color(palette.line)
            .child(
                div()
                    .id(title)
                    .test_support()
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(format!("{title} {count}"))
                    .h_flex()
                    .gap_2()
                    .text_size(px(15.))
                    .font_weight(crate::fonts::weight(600))
                    .child(title)
                    .child(
                        div()
                            .text_color(palette.muted)
                            .tabular()
                            .child(count.to_string()),
                    ),
            )
            .child(footnote(palette, note))
    }

    /// 공지 속 날짜 and the calendar's editable todo suggestion.
    fn dates(&self, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let rows = self.dates.iter().map(|date| {
            let when = if date.end_day.is_some() {
                notice_date_span(date, self.clock)
            } else {
                clock::archive_date(Some(&date.day), None)
            };
            let name = if date.label.is_empty() {
                &date.title
            } else {
                &date.label
            };
            let calendar = self.enabled.contains(&rhythm_core::extensions::CALENDAR);
            let mark_text = notice_date_mark(date, self.clock);
            let day = Link::Day(date.day.clone());
            let id = ("reader-date-when", date.ordinal as u64);
            let when_text = if date.end_day.is_none() && self.link_is_reachable(&day) {
                Button::new(id)
                    .link()
                    .xsmall()
                    .label(when.clone())
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ReaderEvent::Link(day.clone()));
                    }))
                    .into_any_element()
            } else {
                div()
                    .text_size(px(11.))
                    .text_color(palette.secondary)
                    .tabular()
                    .child(when.clone())
                    .into_any_element()
            };
            row(palette)
                .id(("reader-date", date.ordinal as u64))
                .test_support()
                .role(Role::ListItem)
                .aria_label(format!("{mark_text} {name}, {when}"))
                .child(
                    div()
                        .v_flex()
                        .items_start()
                        .min_w_0()
                        .gap(px(7.))
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(12.))
                                .child(mark(palette, mark_text))
                                .child(div().min_w_0().child(name.clone())),
                        )
                        .child(when_text),
                )
                .when(calendar, |row| {
                    let prefill = notice_date_todo(date);
                    row.child(
                        Button::new(("calendar-add-date", date.ordinal as u64))
                            .small()
                            .compact()
                            .ghost()
                            .label("할 일로 추가")
                            .accessibility_label(format!("{name} 할 일로 추가"))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(ReaderEvent::Calendar(prefill.clone()));
                            })),
                    )
                })
        });
        Self::section(
            palette,
            "공지 속 날짜",
            self.dates.len(),
            "본문에 적힌 날짜 표기를 찾았습니다. 연도가 없으면 게시일을 기준으로 정하니 원문에서 날짜와 의미를 확인하세요.",
        )
        .children(rows)
    }

    fn similar(&self, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let rows = self.similar.iter().map(|notice| {
            let id = notice.document_id;
            let line = format!(
                "{} · {}",
                notice.source_name,
                clock::archive_date(Some(&notice.published_at), None)
            );
            row(palette)
                .id(("reader-similar-row", id as u64))
                .role(Role::ListItem)
                .aria_label(format!(
                    "{}, {line}{}",
                    notice.title,
                    if notice.duplicate {
                        " · 같은 공지"
                    } else {
                        ""
                    }
                ))
                .child(
                    div()
                        .v_flex()
                        .items_start()
                        .min_w_0()
                        .gap(px(7.))
                        .child(div().text_size(px(12.)).child(notice.title.clone()))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(palette.secondary)
                                .child(line)
                                .when(notice.duplicate, |this| this.child(" · 같은 공지")),
                        ),
                )
                .child({
                    let focus = self.similar_focus.get(id, cx);
                    Preview::new(
                        ("reader-similar-preview", id as u64),
                        Subject::Notice(id),
                        self.clock,
                        &focus,
                        Button::new(("reader-similar", id as usize))
                            .track_focus(&focus)
                            .link()
                            .role(Role::Button)
                            .label("읽기")
                            .accessibility_label(format!("{} 읽기", notice.title))
                            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                                cx.emit(ReaderEvent::Open(id))
                            })),
                    )
                    .flex_shrink_0()
                })
        });
        Self::section(
            palette,
            "비슷한 공지",
            self.similar.len(),
            "분류에 쓰는 임베딩을 최근 공지와 비교했습니다. 제목과 본문의 날짜·시간·숫자가 모두 같을 때만 같은 공지로 표시합니다.",
        )
        .children(rows)
    }

    fn body(&self, detail: &DocumentDetail, cx: &mut Context<Self>) -> AnyElement {
        let palette = theme::palette(cx);
        if detail.summary_only {
            let enabled = self.source_on();
            let state: AnyElement = if self.body.busy {
                status(
                    "reader-body-loading",
                    palette,
                    "학교 사이트에서 본문을 가져오는 중입니다…",
                )
                .into_any_element()
            } else if let Some(error) = &self.body.error {
                div()
                    .v_flex()
                    .items_start()
                    .gap_2()
                    .child(danger(
                        "reader-body-error",
                        palette,
                        format!("본문을 가져오지 못했습니다. {error}"),
                    ))
                    .child(
                        Button::new("reader-body-retry")
                            .label("다시 시도")
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.fetch_body(cx)),
                            ),
                    )
                    .into_any_element()
            } else if !self.latest() {
                footnote(palette, "이 버전은 공지 요약만 보관되어 있습니다.").into_any_element()
            } else if detail.removed {
                footnote(
                    palette,
                    "학교 사이트에서 삭제되어 본문을 가져올 수 없습니다.",
                )
                .into_any_element()
            } else if !enabled {
                footnote(
                    palette,
                    "본문을 받으려면 설정 → 확장 기능에서 이 공지의 정보원을 켜 주세요.",
                )
                .into_any_element()
            } else {
                div().into_any_element()
            };
            return div()
                .id("reader-summary")
                .test_support()
                .role(Role::Region)
                .aria_label("공지 요약")
                .v_flex()
                .gap_2()
                .when(!detail.body_text.is_empty(), |this| {
                    this.child(self.plain(&format!("요약 · {}", detail.body_text), cx))
                })
                .child(state)
                .into_any_element();
        }
        if detail.body_html.is_empty() && detail.body_text.is_empty() {
            // A status line in the body's own size.
            return a11y::live_status(
                "reader-unsupported",
                "본문 미지원 · 이 공지의 본문은 로컬에 보관되지 않았습니다. 학교 원문을 열어 확인해 주세요.",
            )
            .text_size(px(14.))
            .into_any_element();
        }
        if self.document.blocks.is_empty() {
            return self.plain(&detail.body_text, cx).into_any_element();
        }
        let resources = &detail.resources;
        let image =
            |order: u64, url: &str, alt: &str| self.image(order, url, alt, resources, palette);
        let body = Body {
            palette,
            colors: colors(palette),
            on_link: self.link_handler(cx),
            image: &image,
            order: Cell::new(0),
            tables: &self.tables,
        };
        div()
            .id("reader-body")
            .test_support()
            .role(Role::Region)
            .aria_label(BODY_LABEL)
            .track_focus(&self.body_focus)
            .focus_visible(|body| a11y::focus_ring(body, palette.accent))
            .on_key_down(cx.listener(Self::body_key))
            .w_full()
            .text_size(px(14.))
            .line_height(px(28.))
            .child(body.blocks(&self.document.blocks, 0))
            .into_any_element()
    }

    /// ArrowLeft and ArrowRight scroll each wide table in view sideways
    /// while the region itself has focus. While it or a
    /// link inside it has focus, the arrow, page, Home, End and Space keys
    /// scroll the page, as a browser scrolls it from a focused link (Enter
    /// stays the link's).
    fn body_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let on_region = self.body_focus.is_focused(window);
        if !on_region && !self.body_focus.contains_focused(window, cx) {
            return;
        }
        let stroke = &event.keystroke;
        let modifiers = stroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
            return;
        }
        let scrolled = match stroke.key.as_str() {
            "left" | "right" if on_region && !modifiers.shift => {
                let step = if stroke.key == "left" { 80. } else { -80. };
                // A table out of sight keeps its place for when it shows.
                let view = self.page_scroll.bounds();
                let mut moved = false;
                for scroll in self.tables.borrow().values() {
                    if !scroll.bounds().intersects(&view) {
                        continue;
                    }
                    let offset = scroll.offset();
                    let max = f32::from(scroll.max_offset().x);
                    let x = (f32::from(offset.x) + step).clamp(-max, 0.);
                    if x != f32::from(offset.x) {
                        scroll.set_offset(point(px(x), offset.y));
                        moved = true;
                    }
                }
                moved
            }
            key => {
                let offset = self.page_scroll.offset();
                let Some(y) = page_offset(
                    key,
                    modifiers.shift,
                    f32::from(offset.y),
                    f32::from(self.page_scroll.max_offset().y),
                    f32::from(self.page_scroll.bounds().size.height),
                ) else {
                    return;
                };
                if y != f32::from(offset.y) {
                    self.page_scroll.set_offset(point(offset.x, px(y)));
                }
                // The page's own key, even at its end.
                true
            }
        };
        if scrolled {
            cx.stop_propagation();
            window.prevent_default();
            cx.notify();
        }
    }

    /// Text without HTML (a feed excerpt, or a PDF notice's text), with its
    /// line breaks.
    fn plain(&self, text: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        let inline = rhythm_core::archive::reader::Inline {
            text: text.to_owned(),
            runs: Vec::new(),
        };
        div()
            .w_full()
            .text_size(px(14.))
            .line_height(px(28.))
            .child(text::RichText::new(
                "reader-plain",
                text::Display::of(&inline),
                0,
                colors(palette),
                self.link_handler(cx),
            ))
    }

    fn link_handler(&self, cx: &mut Context<Self>) -> text::OnLink {
        let reader = cx.entity().downgrade();
        Rc::new(move |url, _, cx| {
            let url = url.to_owned();
            let _ = reader.update(cx, |this, cx| this.open_link(&url, cx));
        })
    }

    fn image(
        &self,
        order: u64,
        url: &str,
        alt: &str,
        resources: &[ResourceRecord],
        palette: &Palette,
    ) -> AnyElement {
        let resource = image_resource(url, resources);
        // GPUI's img takes no text alternative, so the wrapper carries the
        // role and name when the archived alt text describes the image.
        if let Some(picture) = resource.and_then(|r| self.pictures.get(&r.id)) {
            return inline_image_node(order, alt)
                .w(px(picture.width))
                .max_w_full()
                .aspect_ratio(picture.width / picture.height)
                .my(px(6.))
                .child(img(ImageSource::Render(picture.image.clone())).size_full())
                .into_any_element();
        }
        let file = resource
            .map(|r| r.filename.as_str())
            .filter(|name| !name.is_empty());
        let name = if !alt.is_empty() {
            alt
        } else {
            file.unwrap_or("로컬 파일 없음")
        };
        let placeholder = format!("[이미지: {name} · 첨부 자료에서 상태 확인]");
        div()
            .id(("reader-image", order as usize))
            .test_support()
            .role(Role::Image)
            .aria_label(placeholder.clone())
            .p(px(14.))
            .border_1()
            .border_dashed()
            .border_color(palette.line)
            .text_color(palette.secondary)
            .text_size(px(12.))
            .line_height(relative(1.6))
            .child(placeholder)
            .into_any_element()
    }

    fn resources(&self, detail: &DocumentDetail, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let enabled = self.source_on();
        let rows = detail.resources.iter().map(|resource| {
            let id = resource.id;
            let name = if !resource.filename.is_empty() {
                resource.filename.clone()
            } else if resource.kind == "image" {
                "본문 이미지".into()
            } else {
                "첨부 파일".into()
            };
            let local_error = self.file_errors.get(&id);
            let state = if local_error.is_some() {
                "로컬 자료 확인 필요"
            } else {
                resource_status(&resource.status)
            };
            let mut line = format!("{state} · {}", archive_size(resource.bytes));
            if let Some(mime) = &resource.mime {
                line.push_str(&format!(" · {mime}"));
            }
            let error = local_error.cloned().or_else(|| resource.error.clone());
            let mut label = format!("{name}, {line}");
            if let Some(error) = &error {
                label.push_str(&format!(", {error}"));
            }
            row(palette)
                .id(("reader-resource", id as u64))
                .test_support()
                .role(Role::ListItem)
                .aria_label(label)
                .child(
                    div()
                        .v_flex()
                        .items_start()
                        .min_w_0()
                        .gap(px(7.))
                        .child(div().text_size(px(12.)).child(name.clone()))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(palette.secondary)
                                .child(line),
                        )
                        .when_some(error, |this, error| {
                            this.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(palette.danger)
                                    .child(error),
                            )
                        })
                        // Folded until asked for.
                        .when_some(resource.sha256.clone(), |this, sha| {
                            let shown = self.hashes_shown.contains(&id);
                            this.child(
                                Button::new(("reader-hash", id as usize))
                                    .text()
                                    .text_size(px(11.))
                                    .text_color(palette.secondary)
                                    .label(if shown {
                                        "▾ 무결성 정보"
                                    } else {
                                        "▸ 무결성 정보"
                                    })
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        if !this.hashes_shown.remove(&id) {
                                            this.hashes_shown.insert(id);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .when(shown, |this| {
                                this.child(
                                    a11y::label("reader-hash-value", format!("SHA-256 {sha}"))
                                        .text_size(px(11.))
                                        .text_color(palette.secondary),
                                )
                            })
                        }),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_shrink_0()
                        .gap_2()
                        .when(resource.status == "downloaded", |this| {
                            this.child(
                                Button::new(("reader-reveal", id as usize))
                                    .link()
                                    .role(Role::Button)
                                    .label(if local_error.is_some() {
                                        "로컬 파일 다시 확인"
                                    } else {
                                        "저장 폴더에서 보기"
                                    })
                                    .child(icon(Name::External).size(px(14.)))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.reveal(id, cx)
                                    })),
                            )
                        })
                        .child(
                            Button::new(("reader-retry", id as usize))
                                .link()
                                .role(Role::Button)
                                .label(if self.retrying {
                                    "자료 다운로드 중…"
                                } else {
                                    "다시 내려받기"
                                })
                                .accessibility_label(format!("{name} 다시 내려받기"))
                                .disabled(!enabled || self.retrying || self.files.busy)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.retry(id, cx)
                                })),
                        ),
                )
        });
        Self::section(
            palette,
            "첨부 자료 및 이미지",
            detail.resources.len(),
            "저장된 파일은 폴더에서 직접 확인할 수 있습니다. 파일은 자동으로 실행되지 않습니다.",
        )
        .when(self.files.busy, |this| {
            this.child(status(
                "reader-files-loading",
                palette,
                "학교 사이트에서 이미지와 첨부 파일을 내려받는 중입니다…",
            ))
        })
        .when_some(
            self.files.error.clone().filter(|_| !self.files.busy),
            |this, error| {
                this.child(danger(
                    "reader-files-error",
                    palette,
                    format!("자료를 내려받지 못했습니다. {error}"),
                ))
            },
        )
        .children(rows)
        .when(!enabled, |this| {
            this.child(footnote(
                palette,
                "자료를 추가로 받으려면 설정 → 확장 기능에서 이 공지의 정보원을 켜 주세요.",
            ))
        })
    }

    fn footer(&self, detail: &DocumentDetail, cx: &App) -> Div {
        let palette = theme::palette(cx);
        let kept = detail
            .revisions
            .iter()
            .find(|revision| revision.id == detail.revision_id)
            .map(|revision| revision.collected_at.as_str());
        div()
            .v_flex()
            .gap(px(6.))
            .mt(px(28.))
            .text_size(px(11.))
            .text_color(palette.secondary)
            .child(a11y::label(
                "reader-collected",
                format!(
                    "처음 수집: {}",
                    clock::archive_date(Some(&detail.item.collected_at), Some(self.clock))
                ),
            ))
            .child(a11y::label(
                "reader-kept",
                format!(
                    "이 버전 보관: {}",
                    clock::archive_date(kept, Some(self.clock))
                ),
            ))
    }
}

fn colors(palette: &Palette) -> Colors {
    Colors {
        link: palette.accent.into(),
        code_bg: palette.soft.into(),
        selection: palette.soft.into(),
        focus: palette.accent.into(),
    }
}

/// The body region's accessible name.
const BODY_LABEL: &str = "공지 본문 · 넓은 표는 좌우로 이동할 수 있습니다";

/// Where a vertical scroll key moves the page from `offset` (0 at the top,
/// negative downwards, down to `-max`) in a view `view` high: a line of
/// 40px for the arrows, a view less 40px of overlap for Page Up, Page Down
/// and Space (Shift-Space goes up), the ends for Home and End. `None` for
/// other keys.
fn page_offset(key: &str, shift: bool, offset: f32, max: f32, view: f32) -> Option<f32> {
    const LINE: f32 = 40.;
    let page = (view - LINE).max(LINE);
    let target = match (key, shift) {
        ("up", false) => offset + LINE,
        ("down", false) => offset - LINE,
        ("pageup", false) | ("space", true) => offset + page,
        ("pagedown", false) | ("space", false) => offset - page,
        ("home", false) => 0.,
        ("end", false) => -max,
        _ => return None,
    };
    Some(target.clamp(-max, 0.))
}

const INTEREST_QUESTION: &str = "이 공지가 도움이 되었나요?";

/// `.reader-actions`
fn actions_row() -> Div {
    div()
        .h_flex()
        .flex_wrap()
        .items_center()
        .gap(px(12.))
        .mt(px(24.))
        .mb(px(18.))
}

/// One entry of a section below the body (`.resource-row`).
fn row(palette: &Palette) -> Div {
    div()
        .h_flex()
        .justify_between()
        .items_start()
        .gap(px(20.))
        .py(px(18.))
        .border_b_1()
        .border_color(palette.line)
}

/// The kind and time before a notice date (`.ai-mark`).
fn mark(palette: &Palette, text: String) -> Div {
    div()
        .flex_shrink_0()
        .px(px(4.))
        .border_1()
        .border_color(palette.line_strong)
        .rounded(px(4.))
        .text_size(px(11.))
        .font_weight(crate::fonts::weight(600))
        .line_height(px(16.))
        .text_color(palette.secondary)
        .tabular()
        .child(text)
}

/// A loading line, announced when it appears.
fn status(id: &'static str, palette: &Palette, text: &'static str) -> a11y::Live {
    a11y::live_status(id, text)
        .pb(px(25.))
        .text_size(px(12.))
        .text_color(palette.secondary)
}

/// An error, announced at once.
fn danger(id: &'static str, palette: &Palette, text: String) -> a11y::Live {
    a11y::alert(id, text)
        .py(px(10.))
        .text_size(px(12.))
        .line_height(relative(1.8))
        .text_color(palette.danger)
}

fn footnote(palette: &Palette, text: impl Into<SharedString>) -> a11y::Node {
    a11y::text_node(
        div()
            .mt(px(12.))
            .text_size(px(11.5))
            .line_height(relative(1.7))
            .text_color(palette.muted),
        text,
    )
}

impl Render for NoticeReader {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused {
            self.focused = true;
            window.focus(&self.focus, cx);
        }
        // Drawn in this frame along with the version just loaded.
        if self.detail.is_some() && std::mem::take(&mut self.focus_title) {
            a11y::focus(&self.title_focus, window, cx);
        }
        if let Some((from, trashed)) = self.trash_moved.take() {
            if from.unmoved(window, cx) {
                let target = if trashed {
                    &self.restore_focus
                } else {
                    &self.trash_focus
                };
                a11y::focus(target, window, cx);
            }
        }
        self.sync_revision_select(window, cx);
        self.similar_focus.prune(window);
        let palette = theme::palette(cx);
        let detail = self.detail.clone();
        let show_dates = self.latest() && !self.dates.is_empty();
        let show_similar = self.ai_on() && !self.similar.is_empty();
        // Every part is scrolled into view as keyboard focus reaches it.
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &CloseReader, _, cx| cx.emit(ReaderEvent::Close)))
            .v_flex()
            .w_full()
            .child(a11y::reveal(
                "reader-back-unit",
                div()
                    .h_flex()
                    .mb(px(10.))
                    .child(
                        Button::new("reader-back")
                            .link()
                            .role(Role::Button)
                            .label("← 목록으로 돌아가기")
                            .on_click(
                                cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ReaderEvent::Close)),
                            ),
                    )
                    .child(
                        div()
                            .ml(px(15.))
                            .text_size(px(11.))
                            .text_color(palette.muted)
                            .child("Esc"),
                    ),
            ))
            .when_some(self.error.clone(), |this, error| {
                this.section("reader-error", danger("reader-error", palette, error))
            })
            .when_some(self.feedback.clone(), |this, feedback| {
                this.section(
                    "reader-cached",
                    a11y::live_status("reader-feedback", feedback)
                        .my(px(8.))
                        .text_size(px(12.))
                        .text_color(palette.secondary),
                )
            })
            .when(self.loading, |this| {
                this.section(
                    "reader-loading",
                    status("reader-loading", palette, "로컬 공지를 불러오는 중입니다…"),
                )
            })
            .when_some(detail, |this, detail| {
                // Every part is a unit that keyboard focus scrolls into
                // view; the body's links are units of their own (`text.rs`).
                this.child(a11y::reveal("reader-header-unit", self.header(&detail, cx)))
                    .section("reader-body", self.body(&detail, cx))
                    .when(!detail.resources.is_empty(), |this| {
                        this.child(a11y::reveal(
                            "reader-resources-unit",
                            self.resources(&detail, cx),
                        ))
                    })
                    .when(show_dates, |this| {
                        this.child(a11y::reveal("reader-dates-unit", self.dates(cx)))
                    })
                    .when(show_similar, |this| {
                        this.child(a11y::reveal("reader-similar-unit", self.similar(cx)))
                    })
                    .child(a11y::reveal("reader-footer-unit", self.footer(&detail, cx)))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{inline_image_node, page_offset};
    use gpui_kit::{accesskit, Element, Role};

    #[test]
    fn inline_image_uses_its_alt_as_its_name() {
        let image = inline_image_node(0, "행사 포스터");
        assert_eq!(image.a11y_role(), Some(Role::Image));
        let mut node = accesskit::Node::new(Role::Image);
        image.write_a11y_info(&mut node);
        assert_eq!(node.label(), Some("행사 포스터"));
    }

    #[test]
    fn inline_image_with_empty_alt_is_decorative() {
        let image = inline_image_node(0, "");
        assert_eq!(image.a11y_role(), None);
    }

    // A page scrolled 500px down a 2000px range, in a 600px view.
    fn at(key: &str, shift: bool) -> Option<f32> {
        page_offset(key, shift, -500., 2000., 600.)
    }

    #[test]
    fn arrows_move_a_line_and_page_keys_a_view_less_a_line() {
        assert_eq!(at("down", false), Some(-540.));
        assert_eq!(at("up", false), Some(-460.));
        assert_eq!(at("pagedown", false), Some(-1060.));
        assert_eq!(at("space", false), Some(-1060.));
        assert_eq!(at("pageup", false), Some(0.));
        assert_eq!(at("space", true), Some(0.));
    }

    #[test]
    fn home_and_end_go_to_the_ends_and_nothing_goes_past_them() {
        assert_eq!(at("home", false), Some(0.));
        assert_eq!(at("end", false), Some(-2000.));
        assert_eq!(
            page_offset("down", false, -1990., 2000., 600.),
            Some(-2000.)
        );
        assert_eq!(page_offset("up", false, 0., 2000., 600.), Some(0.));
    }

    #[test]
    fn other_keys_and_shifted_ones_are_not_the_pages() {
        assert_eq!(at("left", false), None);
        assert_eq!(at("down", true), None);
        assert_eq!(at("tab", false), None);
    }
}
