//! The notice reader (#346) shows
//! one stored revision drawn natively from core's document tree, with its
//! images from verified local bytes, its attachments listed for the file
//! manager (never opened) and links handed to the OS browser on a click.
//! Opening a feed notice fetches its body, then its files, from the school.
//! Its controls mark it read or saved, move it to
//! or from 휴지통, delete it for good, record 관심 피드백 and pick a kept
//! version; while `ai` is on it also shows the classification and similar
//! notices.

mod actions;
mod body;
mod format;
mod images;
mod text;
mod view;

use crate::{
    a11y, calendar::TodoPrefill, clock::ClockFormat, nav::Link, sidebar, window::MainWindow,
};
pub(crate) use format::{
    archive_error, archive_size, is_maintenance, notice_date_kind, notice_date_mark,
    notice_date_span, notice_date_time, tenths, MAINTENANCE_RETRY, MAINTENANCE_WAIT,
};
use gpui_kit::{
    component::{searchable_list::SearchableListItem, select::SelectState},
    *,
};
use images::Picture;
use rhythm_core::{
    archive::{
        model::{DocumentDetail, SourceInfo},
        reader::Document,
    },
    storage::{
        intelligence::{AiClassification, SimilarNotice},
        notice_dates::NoticeDate,
    },
};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
pub(crate) use text::OnLink;
pub(crate) use view::stored_body;

actions!(reader, [CloseReader]);

/// The reader's key context. The main window takes it too while a reader is
/// open, so Escape closes the reader wherever focus is in the window.
pub(crate) const CONTEXT: &str = "NoticeReader";

/// Escape leaves the reader.
pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", CloseReader, Some(CONTEXT))]);
}

pub(crate) enum ReaderEvent {
    Trash(bool),
    Purged,
    /// 목록으로 돌아가기 or Escape.
    Close,
    /// 읽기 on a similar notice.
    Open(i64),
    Calendar(TodoPrefill),
    Link(Link),
    Settings,
    Navigate(i32),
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

/// One version in 수정 기록.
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

/// The 수정 기록 select, made again when its versions, their wording or the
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
    /// The extensions that are on, which decide whether this notice's source
    /// may fetch anything.
    enabled: Vec<&'static str>,
    sources: Arc<[SourceInfo]>,
    clock: ClockFormat,
    loading: bool,
    error: Option<String>,
    feedback: Option<String>,
    resource_result: Option<(i64, Result<String, String>)>,
    body: Fetch,
    files: Fetch,
    /// The school's text differed from the feed's when the body came.
    revised: bool,
    /// The resource whose 다시 내려받기 job is running. One job runs at a
    /// time, so every row's button waits, but only this row says so.
    retrying: Option<i64>,
    navigation: Option<(bool, bool, bool)>,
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
            enabled,
            sources: Arc::default(),
            clock,
            loading: true,
            error: None,
            feedback: None,
            resource_result: None,
            body: Fetch::default(),
            files: Fetch::default(),
            revised: false,
            retrying: None,
            busy: false,
            navigation: None,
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

    /// Takes focus again when the reader returns after a detour (a calendar
    /// todo form opened from it); the loaded version and scroll stay.
    pub(crate) fn resume(&mut self, cx: &mut Context<Self>) {
        self.focused = false;
        cx.notify();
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

    pub(crate) fn set_navigation(
        &mut self,
        previous: bool,
        next: bool,
        pending: bool,
        cx: &mut Context<Self>,
    ) {
        self.navigation = Some((previous, next, pending));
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
}

impl Focusable for NoticeReader {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
