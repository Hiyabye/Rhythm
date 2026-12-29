//! The list pages (#347) are 받은 소식, 검색, 보관함, 기회 and 휴지통. Each shows
//! one 30-row page of the core query with its filters; rows open the reader,
//! save, move to or from 휴지통 and delete for good. The feed pages (받은
//! 소식, 기회) list subscribed sources only; 검색, 보관함 and 휴지통 cover the
//! whole archive. While `ai` is on, rows carry their category, cross-posts
//! fold under their first row and search adds notices similar in meaning.

mod format;
mod rows;
mod view;

use crate::{
    a11y::{self, AfterRemoval, Opener, Removal},
    backend::Backend,
    clock::ClockFormat,
    dialog,
    motion::{self, Enter},
    nav::{Link, Page, Pane},
    reader::archive_error,
};
pub(crate) use format::PAGE_SIZE;
pub(crate) use format::{count, group_scope, organization_label, page_hint, scope_group};
use gpui_kit::{
    component::{
        input::{InputEvent, InputState},
        searchable_list::{SearchableListItem, SearchableVec},
        select::{SelectEvent, SelectGroup, SelectState},
    },
    *,
};
use rhythm_core::{
    app::DuplicateNotices,
    archive::model::{ArchivePage, ArchiveQuery, DocumentItem, SourceGroup, SourceInfo},
    extensions,
    storage::{
        feed::FeedStatus,
        intelligence::{AiClassification, SimilarNotice},
    },
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// Whether `page` is one of the list pages.
pub(crate) fn lists(page: Page) -> bool {
    matches!(
        page,
        Page::Inbox | Page::Search | Page::Bookmark | Page::Opportunities | Page::Trash
    )
}

/// While set, the list's page reads wait until the sender says `true`, so a
/// test can close the reader before a reread lands.
#[cfg(test)]
pub(crate) struct ListReadGate(pub(crate) tokio::sync::watch::Receiver<bool>);

#[cfg(test)]
impl Global for ListReadGate {}

/// While set, counts the page reads whose answer the list has handled (shown
/// or dropped as obsolete), counted from when each read started.
#[cfg(test)]
pub(crate) struct ListReadAnswers(pub(crate) std::sync::Arc<std::sync::atomic::AtomicUsize>);

#[cfg(test)]
impl Global for ListReadAnswers {}

pub(crate) enum ListEvent {
    /// The successful action and, for a move to trash, its exact undo set.
    Done(SharedString, Option<Vec<i64>>),
    MarkRead(Option<Vec<i64>>, ArchiveQuery, bool),
    /// A row was clicked.
    Open(i64),
    /// The source name in a row was activated.
    Link(Link),
    /// Saved or trashed state changed what the sidebar counts.
    Changed,
    /// A page change, which starts at the top of the list.
    Paged,
    /// The empty list's settings button or the feed banner's 게시판 설정 열기.
    Settings(Pane),
    /// The scope (board, `group:` scope or "") and category changed here.
    Scope(String, String),
}

impl EventEmitter<ListEvent> for ArchiveList {}

#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Relevance,
    Newest,
    Oldest,
}

/// One option of the filter selects.
#[derive(Clone, PartialEq)]
struct Choice {
    value: String,
    title: SharedString,
}

impl Choice {
    fn new(value: impl Into<String>, title: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            title: title.into(),
        }
    }
}

impl SearchableListItem for Choice {
    type Value = String;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &String {
        &self.value
    }
}

type Grouped = SearchableVec<SelectGroup<Choice>>;

/// A filter select and the options it was last given, so it is updated only
/// when they change.
struct Filter<D: 'static + gpui_kit::component::searchable_list::SearchableListDelegate> {
    state: Entity<SelectState<D>>,
    shown: Vec<(SharedString, Vec<Choice>)>,
}

pub(crate) struct ReaderSequence {
    pub query: ArchiveQuery,
    pub ranked: bool,
    pub ai: bool,
    pub expanded: HashSet<i64>,
    pub rows: Vec<i64>,
    pub offset: u32,
    pub origin: u32,
    pub total: u64,
    pub visited: HashSet<i64>,
    pub pending: bool,
}

impl ReaderSequence {
    pub fn rows_for(&self, ids: &[i64], duplicates: &[DuplicateNotices]) -> Vec<i64> {
        let duplicates = duplicates
            .iter()
            .map(|row| {
                (
                    row.document_id,
                    row.duplicates.iter().map(|copy| copy.document_id).collect(),
                )
            })
            .collect();
        format::fold_rows(ids, &duplicates, &self.expanded)
            .into_iter()
            .map(|row| row.id)
            .collect()
    }
}

#[derive(Clone)]
pub(crate) struct ListMemory {
    query: String,
    source: String,
    category: String,
    ai_category: String,
    unread: bool,
    include_closed: bool,
    sort: Sort,
}

impl ListMemory {
    /// A fresh 받은 소식 with only 읽지 않음 on (a notification digest):
    /// no search, scope or other filter, newest first.
    pub(crate) fn unread_only() -> Self {
        Self {
            query: String::new(),
            source: String::new(),
            category: String::new(),
            ai_category: String::new(),
            unread: true,
            include_closed: false,
            sort: Sort::Newest,
        }
    }
}

pub(crate) struct ArchiveList {
    page: Page,
    enabled: Vec<&'static str>,
    clock: ClockFormat,
    /// The submitted search; the field holds the draft.
    query: String,
    /// "", a board ID or a `group:` scope.
    source: String,
    category: String,
    /// The category the list was opened on (a Cybercampus course), kept
    /// while that course has no notices yet.
    opened_category: String,
    ai_category: String,
    unread: bool,
    include_closed: bool,
    sort: Sort,
    offset: u32,
    result: ArchivePage,
    /// Whether a page read has succeeded: until then `result` is a
    /// placeholder, whose 0 must not be shown as a count.
    loaded: bool,
    /// The side 이전 or 다음 asked the next rows to enter from, until they
    /// arrive; any other fetch drops it.
    page_turn: Option<f32>,
    /// Turns of the page shown so far and how the rows last entered: the
    /// rows enter again only when a turned page arrives.
    rows_entrance: (u64, Enter),
    /// 휴지통's size, which 휴지통 비우기 names whatever the filters.
    trashed: u64,
    sources: Vec<SourceInfo>,
    link_sources: Arc<[SourceInfo]>,
    groups: Vec<SourceGroup>,
    labels: HashMap<i64, AiClassification>,
    duplicates: HashMap<i64, Vec<SimilarNotice>>,
    expanded: HashSet<i64>,
    feed: Option<FeedStatus>,
    loading: bool,
    error: Option<String>,
    /// Whether `error` is the page read's: only that one, before any read
    /// succeeded, takes the empty state's place.
    read_failed: bool,
    maintenance_end: Option<Task<()>>,
    feedback: Option<String>,
    saving: HashSet<i64>,
    /// Bulk selection covers the rows on the current page only.
    selecting: bool,
    chosen: HashSet<i64>,
    trash_busy: bool,
    read_busy: bool,
    /// Drops the answers of fetches a newer one replaced.
    generation: u64,
    context_generation: u64,
    search: Entity<InputState>,
    /// The list's heading: focus lands on it when the
    /// rows change under it (a page change, a row gone).
    heading_focus: FocusHandle,
    /// The rows' open buttons, kept while the reader covers the list so
    /// focus returns to the row that opened it.
    row_focus: a11y::Handles<i64>,
    /// The rows' board links, which show a hover preview.
    source_focus: a11y::Handles<i64>,
    /// A removal waiting for the read that shows it, then where focus goes.
    removal: Option<Removal<i64>>,
    focus_after: Option<(Opener, AfterRemoval<i64>)>,
    reader_return_focus: Option<i64>,
    /// A removal succeeded and selecting ends when it settles.
    bulk_ending: bool,
    scope_filter: Filter<Grouped>,
    category_filter: Filter<Vec<Choice>>,
    sort_filter: Filter<Vec<Choice>>,
    _subscriptions: Vec<Subscription>,
}

impl ArchiveList {
    /// A list page, optionally scoped to a board or group (`source`) and a
    /// category.
    pub(crate) fn new(
        page: Page,
        scope: (String, String),
        enabled: Vec<&'static str>,
        clock: ClockFormat,
        initial: (Option<ListMemory>, Option<String>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (source, category) = scope;
        let (memory, initial_query) = initial;
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(format::SEARCH_PLACEHOLDER));
        let scope = cx.new(|cx| {
            SelectState::new(SearchableVec::new(Vec::new()), None, window, cx).searchable(true)
        });
        let categories = cx.new(|cx| SelectState::new(Vec::new(), None, window, cx));
        let sorts = cx.new(|cx| SelectState::new(Vec::new(), None, window, cx));
        let subscriptions = vec![
            cx.subscribe(
                &search,
                |this, search, event: &InputEvent, cx| match event {
                    InputEvent::PressEnter { .. } => this.submit(cx),
                    // Clearing the field (its ✕ or by deleting the text) brings
                    // back the whole list.
                    InputEvent::Change
                        if !this.query.is_empty() && search.read(cx).value().trim().is_empty() =>
                    {
                        this.submit(cx)
                    }
                    _ => {}
                },
            ),
            cx.subscribe(&scope, |this, _, event: &SelectEvent<Grouped>, cx| {
                let SelectEvent::Confirm(value) = event;
                this.choose_scope(value.clone().unwrap_or_default(), cx);
            }),
            cx.subscribe(
                &categories,
                |this, _, event: &SelectEvent<Vec<Choice>>, cx| {
                    let SelectEvent::Confirm(value) = event;
                    this.category = value.clone().unwrap_or_default();
                    this.offset = 0;
                    this.fetch(cx);
                    this.report_scope(cx);
                },
            ),
            cx.subscribe(&sorts, |this, _, event: &SelectEvent<Vec<Choice>>, cx| {
                let SelectEvent::Confirm(Some(value)) = event else {
                    return;
                };
                this.sort = match value.as_str() {
                    "relevance" => Sort::Relevance,
                    "oldest" => Sort::Oldest,
                    _ => Sort::Newest,
                };
                this.offset = 0;
                this.fetch(cx);
            }),
        ];
        let mut this = Self {
            page,
            enabled,
            clock,
            query: String::new(),
            source,
            opened_category: category.clone(),
            category,
            ai_category: String::new(),
            unread: false,
            include_closed: false,
            sort: if page == Page::Search {
                Sort::Relevance
            } else {
                Sort::Newest
            },
            offset: 0,
            result: empty_page(),
            loaded: false,
            page_turn: None,
            rows_entrance: (0, Enter::fade(motion::ENTRY_FADE)),
            trashed: 0,
            sources: Vec::new(),
            link_sources: Arc::default(),
            groups: Vec::new(),
            labels: HashMap::new(),
            duplicates: HashMap::new(),
            expanded: HashSet::new(),
            feed: None,
            loading: true,
            error: None,
            read_failed: false,
            maintenance_end: None,
            feedback: None,
            saving: HashSet::new(),
            selecting: false,
            chosen: HashSet::new(),
            trash_busy: false,
            read_busy: false,
            generation: 0,
            context_generation: 0,
            search,
            heading_focus: cx.focus_handle(),
            row_focus: a11y::Handles::default(),
            source_focus: a11y::Handles::default(),
            removal: None,
            focus_after: None,
            reader_return_focus: None,
            bulk_ending: false,
            scope_filter: Filter {
                state: scope,
                shown: Vec::new(),
            },
            category_filter: Filter {
                state: categories,
                shown: Vec::new(),
            },
            sort_filter: Filter {
                state: sorts,
                shown: Vec::new(),
            },
            _subscriptions: subscriptions,
        };
        if let Some(memory) = memory {
            let scope = this.source.clone();
            let category = this.category.clone();
            this.restore_memory(memory, &scope, &category, window, cx);
        }
        if let Some(query) = initial_query {
            this.query = query.trim().to_owned();
            this.search
                .update(cx, |search, cx| search.set_value(query, window, cx));
        }
        this.fetch(cx);
        this.refresh_context(cx);
        this
    }

    pub(crate) fn memory(&self) -> ListMemory {
        ListMemory {
            query: self.query.clone(),
            source: self.source.clone(),
            category: self.category.clone(),
            ai_category: self.ai_category.clone(),
            unread: self.unread,
            include_closed: self.include_closed,
            sort: self.sort,
        }
    }

    pub(crate) fn restore_memory(
        &mut self,
        memory: ListMemory,
        scope: &str,
        category: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.query = memory.query;
        self.search.update(cx, |search, cx| {
            search.set_value(self.query.clone(), window, cx)
        });
        self.source = if scope.is_empty() {
            memory.source
        } else {
            scope.to_owned()
        };
        self.category = if scope.is_empty() && category.is_empty() {
            memory.category
        } else {
            category.to_owned()
        };
        self.ai_category = memory.ai_category;
        self.unread = memory.unread;
        self.include_closed = memory.include_closed;
        self.sort = memory.sort;
        self.report_scope(cx);
    }

    fn mark_read(&mut self, ids: Option<Vec<i64>>, cx: &mut Context<Self>) {
        let (query, ranked) = self.archive_query();
        cx.emit(ListEvent::MarkRead(ids, query, ranked));
        self.stop_selecting();
    }

    pub(crate) fn set_read_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.read_busy = busy;
        cx.notify();
    }

    pub(crate) fn scope(&self) -> (String, String) {
        (self.source.clone(), self.category.clone())
    }

    pub(crate) fn reader_sequence(&self, id: i64) -> Option<ReaderSequence> {
        if self.loading || self.read_failed {
            return None;
        }
        let (query, ranked) = self.archive_query();
        let duplicates = self
            .duplicates
            .iter()
            .filter(|_| self.ai_on())
            .map(|(id, copies)| (*id, copies.iter().map(|copy| copy.document_id).collect()))
            .collect();
        let rows: Vec<i64> = format::fold_rows(&self.listed(), &duplicates, &self.expanded)
            .into_iter()
            .map(|row| row.id)
            .collect();
        if !rows.contains(&id) {
            return None;
        }
        let visited = if query.unread_only {
            [id].into_iter().collect()
        } else {
            HashSet::new()
        };
        Some(ReaderSequence {
            offset: query.offset,
            origin: query.offset,
            total: self.result.total,
            query,
            ranked,
            ai: self.ai_on(),
            expanded: self.expanded.clone(),
            rows,
            visited,
            pending: false,
        })
    }

    pub(crate) fn return_to_page(&mut self, offset: u32, id: i64) {
        self.offset = offset;
        self.reader_return_focus = Some(id);
    }

    pub(crate) fn page(&self) -> Page {
        self.page
    }

    /// The heading focus falls back to on this page.
    pub(crate) fn heading_focus(&self) -> FocusHandle {
        self.heading_focus.clone()
    }

    /// The search field, where ⌘F puts keyboard focus.
    pub(crate) fn search_focus(&self, cx: &App) -> FocusHandle {
        self.search.read(cx).focus_handle(cx)
    }

    /// The open button of notice `id`'s row, while the page lists it.
    pub(crate) fn row_focus(&self, id: i64, cx: &App) -> Option<FocusHandle> {
        self.result
            .items
            .iter()
            .any(|item| item.id == id)
            .then(|| self.row_focus.get(id, cx))
    }

    fn listed(&self) -> Vec<i64> {
        self.result.items.iter().map(|item| item.id).collect()
    }

    /// Moves focus after a removal once its read has drawn the rows, unless
    /// the user has moved focus meanwhile.
    fn apply_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.loading {
            if let Some(id) = self.reader_return_focus.take() {
                if !self.heading_focus.is_focused(window) {
                    return;
                }
                let target = if self.listed().contains(&id) {
                    self.row_focus.get(id, cx)
                } else {
                    self.heading_focus.clone()
                };
                a11y::focus(&target, window, cx);
                return;
            }
        }
        let Some((from, after)) = self.focus_after.take() else {
            return;
        };
        if !from.unmoved(window, cx) {
            return;
        }
        let target = match after {
            AfterRemoval::Stay => return,
            AfterRemoval::Row(id) => self.row_focus.get(id, cx),
            AfterRemoval::Heading => self.heading_focus.clone(),
        };
        a11y::focus(&target, window, cx);
    }

    /// Follows the extension switches and the clock setting.
    pub(crate) fn update_settings(
        &mut self,
        enabled: Vec<&'static str>,
        clock: ClockFormat,
        cx: &mut Context<Self>,
    ) {
        let ai_was_on = self.ai_on();
        self.enabled = enabled;
        self.clock = clock;
        if self.ai_on() != ai_was_on {
            self.fetch(cx);
        }
        cx.notify();
    }

    /// Turns the row of a notice the reader just marked read to 읽음 before
    /// the reread that follows lands, so a reader closed in between never
    /// returns focus to a row still showing 읽지 않음.
    pub(crate) fn show_read(&mut self, id: i64, cx: &mut Context<Self>) {
        for item in self.result.items.iter_mut().filter(|item| item.id == id) {
            item.is_read = true;
        }
        cx.notify();
    }

    /// The reader opened over the list: the rows are drawn afresh when it
    /// closes, so they fade in rather than replaying the last page turn.
    pub(crate) fn settle_rows(&mut self) {
        self.rows_entrance.1 = Enter::fade(motion::ENTRY_FADE);
    }

    /// Reads the page and the filters' context again, after the reader
    /// changed a notice or closed.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.fetch(cx);
        self.refresh_context(cx);
    }

    fn ai_on(&self) -> bool {
        self.enabled.contains(&extensions::AI)
    }

    fn feed_page(&self) -> bool {
        matches!(self.page, Page::Inbox | Page::Opportunities)
    }

    /// Whether a search term or filter narrows the list.
    fn filtered(&self) -> bool {
        !self.query.is_empty() || self.narrowed()
    }

    /// Whether anything besides the query narrows the list.
    fn narrowed(&self) -> bool {
        !self.source.is_empty()
            || !self.category.is_empty()
            || (self.ai_on() && !self.ai_category.is_empty())
            || self.unread
    }

    /// The order the list is read in: relevance needs a query, so without
    /// one 검색 lists newest first, and its select says so.
    fn effective_sort(&self) -> Sort {
        if self.sort == Sort::Relevance && self.query.is_empty() {
            Sort::Newest
        } else {
            self.sort
        }
    }

    fn archive_query(&self) -> (ArchiveQuery, bool) {
        let group = scope_group(&self.source).map(str::to_owned);
        let some = |value: &str| (!value.is_empty()).then(|| value.to_owned());
        let query = ArchiveQuery {
            query: self.query.clone(),
            source_id: if group.is_some() {
                None
            } else {
                some(&self.source)
            },
            group_id: group,
            category: some(&self.category),
            ai_category: if self.ai_on() {
                some(&self.ai_category)
            } else {
                None
            },
            saved_only: self.page == Page::Bookmark,
            unread_only: self.unread,
            subscribed_only: self.feed_page(),
            trashed: self.page == Page::Trash,
            ascending: self.effective_sort() == Sort::Oldest,
            opportunities: self.page == Page::Opportunities,
            include_closed: self.page == Page::Opportunities && self.include_closed,
            offset: self.offset,
            limit: Some(PAGE_SIZE),
        };
        let ranked = self.page == Page::Search && self.effective_sort() == Sort::Relevance;
        (query, ranked)
    }

    /// Reads the current page, with its AI labels while `ai` is on.
    fn fetch(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        self.loading = true;
        self.error = None;
        self.read_failed = false;
        self.page_turn = None;
        let (query, ranked) = self.archive_query();
        let requested = query.offset;
        let ai = self.ai_on();
        #[cfg(test)]
        let gate = cx.try_global::<ListReadGate>().map(|gate| gate.0.clone());
        #[cfg(test)]
        let answers = cx
            .try_global::<ListReadAnswers>()
            .map(|answers| answers.0.clone());
        let task = cx.global::<Backend>().run(move |app| async move {
            #[cfg(test)]
            if let Some(mut gate) = gate {
                let _ = gate.wait_for(|open| *open).await;
            }
            // The ranked query adds notices similar in meaning when the local
            // embedding model is available, and is text-only otherwise.
            let page = if ranked {
                app.archive().ranked_query(query).await?
            } else {
                app.archive().query(query).await?
            };
            let ids: Vec<i64> = page.items.iter().map(|item| item.id).collect();
            // Labels are an addition: the list shows without them.
            let (labels, duplicates) = if ai && !ids.is_empty() {
                (
                    app.ai().classifications(&ids).await.unwrap_or_default(),
                    app.ai().duplicate_notices(&ids).await.unwrap_or_default(),
                )
            } else {
                Default::default()
            };
            Ok((page, labels, duplicates))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                match result {
                    Ok((page, labels, duplicates)) => {
                        // Saving or marking read can remove the final row of a
                        // filtered page: show the last page that has rows
                        // rather than a false empty archive.
                        let last = format::last_offset(page.total);
                        if requested > last {
                            this.offset = last;
                            let turn = this.page_turn;
                            this.fetch(cx);
                            this.page_turn = turn;
                            return;
                        }
                        this.loading = false;
                        this.loaded = true;
                        let visible: HashSet<i64> = page.items.iter().map(|item| item.id).collect();
                        this.chosen.retain(|id| visible.contains(id));
                        // A course scope keeps its category while the course
                        // has no notices yet.
                        if !this.category.is_empty()
                            && !page.categories.contains(&this.category)
                            && this.category != this.opened_category
                        {
                            this.category.clear();
                            this.report_scope(cx);
                        }
                        // Removing the model takes the chips away; a chosen
                        // category would leave no way back.
                        if !this.ai_category.is_empty() && page.ai_categories.is_none() {
                            this.ai_category.clear();
                        }
                        this.labels = labels
                            .into_iter()
                            .map(|row| (row.document_id, row))
                            .collect();
                        this.duplicates = duplicates
                            .into_iter()
                            .map(|row| (row.document_id, row.duplicates))
                            .collect();
                        this.result = page;
                        if let Some(shift) = this.page_turn.take() {
                            let (turns, _) = this.rows_entrance;
                            this.rows_entrance =
                                (turns + 1, Enter::fade(motion::FLY).from(shift, 0.));
                        }
                        let listed = this.listed();
                        if let Some(after) = Removal::settle(&mut this.removal, generation, &listed)
                        {
                            this.focus_after = Some(after);
                            this.end_bulk();
                        }
                    }
                    Err(error) => {
                        this.loading = false;
                        if crate::reader::is_maintenance(&error) {
                            this.wait_for_maintenance(cx);
                        } else {
                            this.error = Some(archive_error(&error));
                            this.read_failed = true;
                        }
                        // The rows stay as they were.
                        this.drop_removal();
                    }
                }
                cx.notify();
            });
            #[cfg(test)]
            if let Some(answers) = answers {
                answers.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        })
        .detach();
    }

    /// The sources and groups the filters list, and 휴지통's size.
    fn refresh_context(&mut self, cx: &mut Context<Self>) {
        self.context_generation += 1;
        let generation = self.context_generation;
        let task = cx.global::<Backend>().run(|app| async move {
            let sources = app.archive().sources().await?;
            let groups = app.archive().source_groups().await?;
            let trashed = app.archive().summary().await?.trashed;
            Ok((sources, groups, trashed))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                // Saving, closing the reader and sync completion each refresh;
                // an older answer must not overwrite a newer one.
                if generation != this.context_generation {
                    return;
                }
                match result {
                    Ok((sources, groups, trashed)) => {
                        this.sources = sources;
                        this.groups = groups;
                        this.trashed = trashed;
                    }
                    Err(error) if crate::reader::is_maintenance(&error) => {
                        this.wait_for_maintenance(cx)
                    }
                    Err(error) => this.fail(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Page and filter reads share one wait. Retry the current filters, never
    /// a refused write or a query the user has since changed.
    fn wait_for_maintenance(&mut self, cx: &mut Context<Self>) {
        if self.maintenance_end.is_some() {
            return;
        }
        let ended = cx.global::<Backend>().app.maintenance_ended();
        self.maintenance_end = Some(cx.spawn(async move |this, cx| {
            ended.await;
            let _ = this.update(cx, |this, cx| {
                this.maintenance_end = None;
                this.refresh(cx);
                cx.notify();
            });
        }));
    }

    /// Shows the error of anything but the page read.
    fn fail(&mut self, error: String) {
        self.error = Some(archive_error(&error));
        self.read_failed = false;
    }

    /// The feed's status from the window's poll, which decides 받은 소식's
    /// banner.
    pub(crate) fn set_feed(&mut self, feed: Option<FeedStatus>, cx: &mut Context<Self>) {
        if self.feed != feed {
            self.feed = feed;
            cx.notify();
        }
    }

    /// The window's sidebar sources decide which board links are reachable.
    pub(crate) fn set_link_sources(&mut self, sources: Arc<[SourceInfo]>, cx: &mut Context<Self>) {
        self.link_sources = sources;
        cx.notify();
    }

    /// Runs `query` as if typed into the search field and submitted: the
    /// sidebar's 검색 field hands its query over this way.
    pub(crate) fn search_for(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| {
            search.set_value(query.to_owned(), window, cx)
        });
        self.submit(cx);
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        self.query = self.search.read(cx).value().trim().to_owned();
        self.offset = 0;
        self.fetch(cx);
    }

    fn choose_scope(&mut self, scope: String, cx: &mut Context<Self>) {
        self.source = scope;
        self.category.clear();
        self.offset = 0;
        self.fetch(cx);
        self.report_scope(cx);
    }

    /// Tells the window the scope, for the sidebar entry and the heading.
    fn report_scope(&self, cx: &mut Context<Self>) {
        cx.emit(ListEvent::Scope(self.source.clone(), self.category.clone()));
    }

    fn choose_ai_category(&mut self, value: String, cx: &mut Context<Self>) {
        self.ai_category = value;
        self.offset = 0;
        self.fetch(cx);
    }

    /// 이전 or 다음: the rows change under the buttons, so focus moves to
    /// the list's heading.
    fn paginate(&mut self, delta: i64, window: &mut Window, cx: &mut Context<Self>) {
        let next = i64::from(self.offset) + delta * i64::from(PAGE_SIZE);
        self.offset = u32::try_from(next.max(0)).unwrap_or(0);
        self.fetch(cx);
        // 다음 brings the rows in from the right, 이전 from the left.
        self.page_turn = Some(motion::STEP_SHIFT * delta.signum() as f32);
        cx.emit(ListEvent::Paged);
        a11y::focus(&self.heading_focus, window, cx);
    }

    fn save(&mut self, item: &DocumentItem, cx: &mut Context<Self>) {
        let id = item.id;
        if !self.saving.insert(id) {
            return;
        }
        let saved = !item.saved;
        self.error = None;
        self.feedback = None;
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.archive().set_state(id, None, Some(saved)).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.saving.remove(&id);
                match result {
                    Ok(()) => {
                        this.feedback = Some(
                            if saved {
                                "보관함에 저장했습니다."
                            } else {
                                "저장을 해제했습니다."
                            }
                            .into(),
                        );
                        this.refresh(cx);
                        cx.emit(ListEvent::Changed);
                    }
                    Err(error) => this.fail(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn stop_selecting(&mut self) {
        self.selecting = false;
        self.chosen.clear();
        self.bulk_ending = false;
    }

    /// Forgets a removal that will not settle (a failed write or read, a
    /// cancelled 영구 삭제), ending the selection it left open.
    fn drop_removal(&mut self) {
        self.removal = None;
        self.end_bulk();
    }

    /// Ends the selection a finished removal left open (`bulk_ending`).
    fn end_bulk(&mut self) {
        if self.bulk_ending {
            self.stop_selecting();
        }
    }

    /// 휴지통 keeps the content, so moving there or back asks nothing.
    fn move_to_trash(
        &mut self,
        ids: Vec<i64>,
        trash: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.trash_busy || ids.is_empty() {
            return;
        }
        self.removal = Some(Removal::new(self.listed(), ids.clone(), window, cx));
        let count = ids.len();
        let undo = trash.then(|| ids.clone());
        let task = cx.global::<Backend>().run(move |app| async move {
            if trash {
                app.archive().trash(&ids).await
            } else {
                app.archive().restore(&ids).await
            }
        });
        self.finish_trash(
            task,
            if trash {
                format!("공지 {count}개를 휴지통으로 옮겼습니다.")
            } else {
                format!("공지 {count}개를 복원했습니다.")
            },
            undo,
            cx,
        );
    }

    pub(crate) fn can_restore(&self) -> bool {
        !self.trash_busy
    }

    pub(crate) fn undo_trash(&mut self, ids: Vec<i64>, cx: &mut Context<Self>) {
        let count = ids.len();
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.archive().restore(&ids).await });
        self.finish_trash(task, format!("공지 {count}개를 복원했습니다."), None, cx);
    }

    /// `None` empties 휴지통.
    fn delete_permanently(
        &mut self,
        ids: Option<Vec<i64>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.trash_busy || ids.as_ref().is_some_and(Vec::is_empty) {
            return;
        }
        let removed = ids.clone().unwrap_or_else(|| self.listed());
        self.removal = Some(Removal::new(self.listed(), removed, window, cx));
        // Emptying removes everything in 휴지통, whatever the list shows.
        let count = ids
            .as_ref()
            .map_or(self.trashed.max(self.result.total), |ids| ids.len() as u64);
        let what = if ids.is_none() {
            "휴지통의 공지"
        } else {
            "선택한 공지"
        };
        let confirmed = dialog::confirm(
            &format!("{what} {count}개를 영구 삭제할까요?"),
            "본문, 첨부 자료, AI 분류 결과가 이 기기에서 지워집니다. 학교 사이트에 남아 있어도 다시 받지 않습니다.",
            "영구 삭제",
            dialog::Kind::Destructive,
            window,
            cx,
        );
        cx.spawn(async move |this, cx| {
            // Only 영구 삭제 answers yes.
            let confirmed = confirmed.await;
            let _ = this.update(cx, |this, cx| {
                if !confirmed {
                    this.drop_removal();
                    return;
                }
                if this.trash_busy {
                    return;
                }
                let done = match &ids {
                    None => "휴지통을 비웠습니다.".to_owned(),
                    Some(_) => format!("공지 {count}개를 영구 삭제했습니다."),
                };
                let task = cx
                    .global::<Backend>()
                    .run(move |app| async move { app.archive().purge(ids.as_deref()).await });
                this.finish_trash(task, done, None, cx);
            });
        })
        .detach();
    }

    fn finish_trash(
        &mut self,
        task: impl std::future::Future<Output = Result<(), String>> + 'static,
        done: String,
        undo: Option<Vec<i64>>,
        cx: &mut Context<Self>,
    ) {
        self.trash_busy = true;
        self.error = None;
        self.feedback = None;
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.trash_busy = false;
                match result {
                    Ok(()) => {
                        cx.emit(ListEvent::Done(done.into(), undo));
                        this.refresh(cx);
                        let read = this.generation;
                        match &mut this.removal {
                            // Selecting ends once the rows are read: focus
                            // stays on the bulk bar until it moves to the
                            // next row, rather than falling to the heading
                            // as the bar goes.
                            Some(removal) => {
                                removal.read_by(read);
                                this.bulk_ending = this.selecting;
                            }
                            None => this.stop_selecting(),
                        }
                        cx.emit(ListEvent::Changed);
                    }
                    Err(error) => {
                        this.drop_removal();
                        this.fail(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The sources the 정보원 select lists: on the feed pages only subscribed
    /// boards (and the one chosen), like their notices.
    fn listed_sources(&self) -> Vec<&SourceInfo> {
        self.sources
            .iter()
            .filter(|item| {
                !self.feed_page() || item.subscribed || item.definition.id == self.source
            })
            .collect()
    }

    /// The 정보원 options: each group's own boards under it, then the other
    /// boards under their organization. No choice is 모든 정보원.
    fn scope_options(&self) -> Vec<(SharedString, Vec<Choice>)> {
        let listed = self.listed_sources();
        let mut options: Vec<(SharedString, Vec<Choice>)> = self
            .groups
            .iter()
            .filter_map(|group| {
                let boards: Vec<Choice> = listed
                    .iter()
                    .filter(|item| item.definition.group.as_deref() == Some(group.id.as_str()))
                    .map(|item| {
                        Choice::new(item.definition.id.clone(), item.definition.name.clone())
                    })
                    .collect();
                (!boards.is_empty()).then(|| {
                    let mut choices = vec![Choice::new(
                        group_scope(&group.id),
                        format!("{} 전체", organization_label(&group.name)),
                    )];
                    choices.extend(boards);
                    (organization_label(&group.name).to_owned().into(), choices)
                })
            })
            .collect();
        let grouped = |item: &&&SourceInfo| {
            item.definition
                .group
                .as_ref()
                .is_some_and(|id| self.groups.iter().any(|group| &group.id == id))
        };
        for item in listed.iter().filter(|item| !grouped(item)) {
            let organization: SharedString =
                organization_label(&item.definition.organization).into();
            let choice = Choice::new(item.definition.id.clone(), item.definition.name.clone());
            match options.iter_mut().find(|(title, _)| *title == organization) {
                Some((_, choices)) => choices.push(choice),
                None => options.push((organization, vec![choice])),
            }
        }
        options
    }

    fn category_options(&self) -> Vec<Choice> {
        let mut options = Vec::new();
        if !self.category.is_empty() && !self.result.categories.contains(&self.category) {
            options.push(Choice::new(self.category.clone(), self.category.clone()));
        }
        options.extend(
            self.result
                .categories
                .iter()
                .map(|value| Choice::new(value.clone(), value.clone())),
        );
        options
    }

    fn sort_options(&self) -> Vec<Choice> {
        let mut options = Vec::new();
        // Offered only with a query, the only time it applies.
        if self.page == Page::Search && !self.query.is_empty() {
            options.push(Choice::new("relevance", "관련도순"));
        }
        options.push(Choice::new("newest", "게시일 최신순"));
        options.push(Choice::new("oldest", "게시일 오래된순"));
        options
    }

    /// Gives the filter selects their current options and choice.
    fn sync_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let scope = self.scope_options();
        if self.scope_filter.shown != scope {
            let items = SearchableVec::new(
                scope
                    .iter()
                    .map(|(title, choices)| SelectGroup::new(title.clone()).items(choices.clone()))
                    .collect::<Vec<_>>(),
            );
            self.scope_filter
                .state
                .update(cx, |state, cx| state.set_items(items, window, cx));
            self.scope_filter.shown = scope;
        }
        select_value(&self.scope_filter.state, &self.source, window, cx);

        let categories = vec![(SharedString::default(), self.category_options())];
        if self.category_filter.shown != categories {
            let items = categories[0].1.clone();
            self.category_filter
                .state
                .update(cx, |state, cx| state.set_items(items, window, cx));
            self.category_filter.shown = categories;
        }
        select_value(&self.category_filter.state, &self.category, window, cx);

        let sorts = vec![(SharedString::default(), self.sort_options())];
        if self.sort_filter.shown != sorts {
            let items = sorts[0].1.clone();
            self.sort_filter
                .state
                .update(cx, |state, cx| state.set_items(items, window, cx));
            self.sort_filter.shown = sorts;
        }
        let sort = match self.effective_sort() {
            Sort::Relevance => "relevance",
            Sort::Newest => "newest",
            Sort::Oldest => "oldest",
        };
        select_value(&self.sort_filter.state, sort, window, cx);
    }
}

/// Shows `value` as a select's choice; "" is none.
fn select_value<D>(state: &Entity<SelectState<D>>, value: &str, window: &mut Window, cx: &mut App)
where
    D: gpui_kit::component::searchable_list::SearchableListDelegate<Item = Choice> + 'static,
{
    if state
        .read(cx)
        .selected_value()
        .map(String::as_str)
        .unwrap_or("")
        == value
    {
        return;
    }
    state.update(cx, |state, cx| {
        if value.is_empty() {
            state.set_selected_index(None, window, cx);
        } else {
            state.set_selected_value(&value.to_owned(), window, cx);
        }
    });
}

fn empty_page() -> ArchivePage {
    ArchivePage {
        items: Vec::new(),
        total: 0,
        categories: Vec::new(),
        meaning_only: Vec::new(),
        semantic: false,
        ai_categories: None,
        deadlines: Vec::new(),
    }
}
