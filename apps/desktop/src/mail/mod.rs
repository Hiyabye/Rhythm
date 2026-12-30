//! The 메일 page (#586): the user's accounts with their synced folders, a
//! folder's messages or a search over all mail, and the reader, all read
//! from the local store (`App::mail()`). Only 새로고침 reaches the mail
//! servers, through core's read-only sync. Opening a message marks it read
//! on this device only, never on the server; the folder's unread count
//! stays the server's number.
//!
//! The window keeps the page while `email` is on, so it keeps its folder,
//! search and open message across pages, and ticks it while it shows: each
//! tick rereads the accounts, and once a sync (this page's, the automatic
//! one or any other) has ended since the last read, the list reads again in
//! place.
//!
//! Keyboard: the arrows move between folders and between rows, → goes
//! from a folder to its rows and ← back, Enter opens a row in the reader
//! and Escape returns to it.

mod format;
mod view;

pub(crate) use format::synced_line;

use crate::{a11y, backend::Backend, clock::ClockFormat, motion::Enter, reader::archive_error};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use rhythm_core::{
    app::{SyncOutcome, MAIL_MAX_PAGE, MAIL_MAX_SEARCH},
    archive::reader::Document,
    storage::mail::{MailAccount, MailMessage, MailMessageItem},
};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

/// Messages read at a time, a folder's page or a search.
const PAGE: u32 = 50;
/// How long a finished 새로고침's result shows before it folds away; an
/// account's error stays until the next 새로고침.
const NOTICE_FOR: Duration = Duration::from_secs(5);

pub(crate) enum MailEvent {
    /// Open 설정 › 메일.
    Settings,
}

impl EventEmitter<MailEvent> for MailPage {}

/// How the list reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Read {
    /// From the start, with the rows cleared while it loads.
    Fresh,
    /// The page after the last row.
    More,
    /// The rows shown, read again in place after a sync: they stay until
    /// the answer replaces them, so the page keeps its scroll.
    Again,
}

/// The listed messages: a folder's, newest first, or a search's.
#[derive(Default)]
struct List {
    items: Vec<MailMessageItem>,
    loading: bool,
    /// The last page came back full, so 더 보기 may find more.
    more: bool,
    /// A [`Read::Again`] is on its way: 더 보기 waits for it, since its
    /// cursor would be the last row of the rows it replaces.
    reloading: bool,
    /// A search came back with its limit: older matches are not shown.
    capped: bool,
}

/// The message in the reader.
struct Open {
    id: i64,
    /// `None` while it loads.
    message: Option<(Box<MailMessage>, Document)>,
}

/// Where focus goes once the next frame has drawn its target.
#[derive(Clone, Copy)]
enum Focus {
    Reader,
    Row(i64),
    FirstRow,
    Folder(i64),
    Heading,
}

pub(crate) struct MailPage {
    clock: ClockFormat,
    /// `None` while the accounts load.
    accounts: Option<Result<Vec<MailAccount>, String>>,
    folder: Option<i64>,
    list: List,
    /// The search that replaces the folder's list, while one is shown.
    query: Option<String>,
    /// Counts the searches submitted, so each enters afresh.
    searches: u64,
    search: Entity<InputState>,
    /// A notification click left the search: the field empties at the next
    /// draw, which has the window it needs.
    clear_field: bool,
    open: Option<Open>,
    /// Whether each reader line shows every recipient instead of the first
    /// three and a 외 N명 button. Both reset for each message.
    to_expanded: bool,
    cc_expanded: bool,
    reader_navigation_busy: bool,
    syncing: bool,
    /// The last 새로고침's result, shown for [`NOTICE_FOR`], and each
    /// account that failed with its error.
    sync_notice: Option<SharedString>,
    /// Each failed account's id with its line; `None` for a sync that
    /// failed as a whole.
    sync_errors: Vec<(Option<i64>, String)>,
    /// Folds `sync_notice` away; replaced by the next one.
    notice_timer: Option<Task<()>>,
    /// An accounts read is on its way, so a tick starts none.
    reading_accounts: bool,
    /// The error a failed accounts read showed, cleared by the next read
    /// that succeeds.
    accounts_failed: Option<String>,
    /// A failed local read.
    error: Option<String>,
    /// Drops the answers of accounts, list and reader reads a newer one
    /// replaced.
    accounts_generation: u64,
    list_generation: u64,
    open_generation: u64,
    folder_focus: a11y::Handles<i64>,
    row_focus: a11y::Handles<i64>,
    heading_focus: FocusHandle,
    reader_focus: FocusHandle,
    /// 목록으로 돌아가기, which holds focus while a message loads, so
    /// Escape reaches the reader.
    back_focus: FocusHandle,
    /// The most a search lists ([`MAIL_MAX_SEARCH`]; lowered in tests).
    search_limit: u32,
    focus_to: Option<Focus>,
    /// How the list or reader last drawn entered, by its key.
    body: (String, Enter),
    /// The open message's tables' sideways scrolls.
    tables: RefCell<HashMap<u64, ScrollHandle>>,
    _search: Subscription,
}

impl MailPage {
    pub(crate) fn new(clock: ClockFormat, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("제목, 보낸 사람, 본문에서 검색 · 이 기기 안에서만 찾습니다")
        });
        let subscription = cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit_search(cx);
            }
        });
        let mut this = Self {
            clock,
            accounts: None,
            folder: None,
            list: List::default(),
            query: None,
            searches: 0,
            search,
            clear_field: false,
            open: None,
            to_expanded: false,
            cc_expanded: false,
            reader_navigation_busy: false,
            syncing: false,
            sync_notice: None,
            sync_errors: Vec::new(),
            notice_timer: None,
            reading_accounts: false,
            accounts_failed: None,
            error: None,
            accounts_generation: 0,
            list_generation: 0,
            open_generation: 0,
            folder_focus: a11y::Handles::default(),
            row_focus: a11y::Handles::default(),
            heading_focus: cx.focus_handle(),
            reader_focus: cx.focus_handle(),
            back_focus: cx.focus_handle(),
            search_limit: MAIL_MAX_SEARCH,
            focus_to: None,
            body: (String::new(), Enter::fade(crate::motion::ENTRY_FADE)),
            tables: RefCell::default(),
            _search: subscription,
        };
        this.load_accounts(false, cx);
        this
    }

    pub(crate) fn set_context(&mut self, clock: ClockFormat, cx: &mut Context<Self>) {
        if self.clock != clock {
            self.clock = clock;
            cx.notify();
        }
    }

    #[cfg(test)]
    pub(crate) fn set_search_limit_for_test(&mut self, limit: u32) {
        self.search_limit = limit;
    }

    /// The list heading, where focus goes when the focused row is gone.
    pub(crate) fn heading_focus(&self) -> FocusHandle {
        self.heading_focus.clone()
    }

    /// The window's poll while the page shows, and its return to the page:
    /// the accounts read again, and the list too if a sync ended meanwhile.
    pub(crate) fn tick(&mut self, cx: &mut Context<Self>) {
        if !self.reading_accounts {
            self.load_accounts(false, cx);
        }
    }

    /// A new-mail notification's click: the inbox, read again. The inbox
    /// open stays; from anywhere else (another folder, a search, the
    /// reader) the page goes to the first account's.
    pub(crate) fn show_inbox(&mut self, cx: &mut Context<Self>) {
        let Some(Ok(accounts)) = &self.accounts else {
            // The first read opens on it anyway.
            return;
        };
        let inbox = self
            .folder
            .filter(|id| format::is_inbox(accounts, *id))
            .or_else(|| format::first_inbox(accounts));
        if self.open.take().is_some() {
            self.open_generation += 1;
            self.reader_navigation_busy = false;
        }
        let left_search = self.query.take().is_some();
        self.clear_field |= left_search;
        if inbox != self.folder || left_search {
            self.folder = inbox;
            self.load_list(Read::Fresh, cx);
            self.load_accounts(false, cx);
        } else {
            self.load_accounts(true, cx);
        }
        cx.notify();
    }

    /// Reads the accounts with their folders and counts; the page opens
    /// on the first account's inbox, and keeps the open folder while it is
    /// still there. When anything about the accounts changed since the
    /// last read (a sync ended, or stored mail and moved a folder's
    /// counts), or with `reload`, the list reads again in place.
    fn load_accounts(&mut self, reload: bool, cx: &mut Context<Self>) {
        self.accounts_generation += 1;
        let generation = self.accounts_generation;
        self.reading_accounts = true;
        let task = cx
            .global::<Backend>()
            .run(|app| async move { app.mail().accounts().await });
        cx.spawn(async move |this, cx| {
            let result = task.await.map_err(|error| archive_error(&error));
            let _ = this.update(cx, |this, cx| {
                if this.accounts_generation != generation {
                    return;
                }
                this.reading_accounts = false;
                let accounts = match result {
                    Ok(accounts) => accounts,
                    // A later read failed: the page keeps what it shows.
                    Err(error) if matches!(this.accounts, Some(Ok(_))) => {
                        this.accounts_failed = Some(error.clone());
                        this.error = Some(error);
                        cx.notify();
                        return;
                    }
                    Err(error) => {
                        this.accounts = Some(Err(error));
                        cx.notify();
                        return;
                    }
                };
                if let Some(failed) = this.accounts_failed.take() {
                    if this.error.as_ref() == Some(&failed) {
                        this.error = None;
                        cx.notify();
                    }
                }
                let synced = match &this.accounts {
                    Some(Ok(shown)) => {
                        // An account that has synced since (or is gone)
                        // no longer fails: its line from the last
                        // 새로고침 goes.
                        let before = this.sync_errors.len();
                        this.sync_errors.retain(|(id, _)| {
                            let Some(id) = id else { return true };
                            let synced_at = |accounts: &[MailAccount]| {
                                accounts
                                    .iter()
                                    .find(|account| account.id == *id)
                                    .map(|account| account.synced_at.clone())
                            };
                            match synced_at(&accounts) {
                                Some(now) => synced_at(shown) == Some(now),
                                None => false,
                            }
                        });
                        if this.sync_errors.len() != before {
                            cx.notify();
                        }
                        *shown != accounts
                    }
                    _ => false,
                };
                let kept = this.folder.filter(|id| {
                    accounts
                        .iter()
                        .any(|account| format::listed(account).iter().any(|f| f.id == *id))
                });
                if kept.is_none() {
                    // The folder is gone with its account, or none was open.
                    if this.open.take().is_some() {
                        this.open_generation += 1;
                        this.reader_navigation_busy = false;
                    }
                    this.folder = format::first_folder(&accounts);
                    if this.query.is_none() {
                        this.load_list(Read::Fresh, cx);
                    } else if synced || reload {
                        this.load_list(Read::Again, cx);
                    }
                } else if synced || reload {
                    this.load_list(Read::Again, cx);
                }
                // A tick that found nothing new draws nothing.
                if this.accounts.as_ref().and_then(|shown| shown.as_ref().ok()) != Some(&accounts) {
                    this.accounts = Some(Ok(accounts));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Reads the folder's newest messages, or the search's
    /// ([`Read`] says how).
    fn load_list(&mut self, read: Read, cx: &mut Context<Self>) {
        if read == Read::More && self.list.reloading {
            return;
        }
        if read != Read::More {
            self.list_generation += 1;
        }
        let generation = self.list_generation;
        let before = (read == Read::More)
            .then(|| self.list.items.last().map(MailMessageItem::cursor))
            .flatten();
        let search_limit = self.search_limit;
        // Read again, the folder's rows come back as many as were shown,
        // and one more that says whether 더 보기 still finds any.
        let (page, ask) = match read {
            Read::Again => {
                let shown = (self.list.items.len() as u32).clamp(PAGE, MAIL_MAX_PAGE);
                (shown, (shown + 1).min(MAIL_MAX_PAGE))
            }
            Read::Fresh | Read::More => (PAGE, PAGE),
        };
        let (query, folder) = (self.query.clone(), self.folder);
        if query.is_none() && folder.is_none() {
            self.list = List::default();
            cx.notify();
            return;
        }
        let task = cx.global::<Backend>().run(move |app| async move {
            match (query, folder) {
                (Some(query), _) => app.mail().search(&query, search_limit).await,
                (None, Some(folder)) => app.mail().messages(folder, before, ask).await,
                (None, None) => Ok(Vec::new()),
            }
        });
        if read == Read::Again {
            self.list.reloading = true;
        } else {
            self.list.loading = true;
        }
        if read == Read::Fresh {
            self.list.items.clear();
            self.list.more = false;
            self.list.capped = false;
        }
        cx.notify();
        let search = self.query.is_some();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.list_generation != generation {
                    return;
                }
                this.list.loading = false;
                if read != Read::More {
                    this.list.reloading = false;
                }
                match result {
                    Ok(mut items) => {
                        // A search reads one page: there is no cursor for
                        // its order. At the page cap a reread cannot ask
                        // for one more, so a full answer may find more.
                        this.list.more = !search
                            && items.len() >= page as usize
                            && (items.len() > page as usize || ask == page);
                        if !search {
                            items.truncate(page as usize);
                        }
                        this.list.capped = search && items.len() == search_limit as usize;
                        // A list read that began before a message was opened
                        // must not bring its old dot back.
                        let opened: HashSet<i64> = this
                            .list
                            .items
                            .iter()
                            .filter(|item| item.opened)
                            .map(|item| item.id)
                            .collect();
                        for item in &mut items {
                            if opened.contains(&item.id) {
                                item.opened = true;
                            }
                        }
                        if read == Read::Again {
                            this.list.items.clear();
                        }
                        this.list.items.extend(items);
                        this.error = None;
                    }
                    Err(error) => this.error = Some(archive_error(&error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn choose_folder(&mut self, id: i64, cx: &mut Context<Self>) {
        self.folder = Some(id);
        self.query = None;
        self.open = None;
        self.open_generation += 1;
        self.reader_navigation_busy = false;
        self.load_list(Read::Fresh, cx);
    }

    fn submit_search(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().trim().to_owned();
        if query.is_empty() {
            return;
        }
        self.query = Some(query);
        self.searches += 1;
        self.open = None;
        self.open_generation += 1;
        self.reader_navigation_busy = false;
        self.load_list(Read::Fresh, cx);
    }

    /// 검색 지우기: back to the folder, with focus on its heading.
    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.query = None;
        self.open = None;
        self.open_generation += 1;
        self.reader_navigation_busy = false;
        self.focus_to = Some(Focus::Heading);
        self.load_list(Read::Fresh, cx);
    }

    fn open_message(&mut self, id: i64, cx: &mut Context<Self>) {
        self.open_generation += 1;
        self.reader_navigation_busy = false;
        self.to_expanded = false;
        self.cc_expanded = false;
        let generation = self.open_generation;
        self.open = Some(Open { id, message: None });
        self.tables.borrow_mut().clear();
        self.focus_to = Some(Focus::Reader);
        let task = cx
            .global::<Backend>()
            .run(move |app| read_and_mark(app, id));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.open_generation != generation {
                    return;
                }
                match result {
                    Ok((message, mark_error)) => {
                        let document = message
                            .body_html
                            .as_deref()
                            .map(Document::parse)
                            .unwrap_or_default();
                        if message.item.opened {
                            mark_item_opened(&mut this.list.items, id);
                        }
                        if let Some(error) = mark_error {
                            this.error = Some(archive_error(&error));
                        }
                        if let Some(open) = &mut this.open {
                            open.message = Some((Box::new(message), document));
                        }
                    }
                    Err(error) => {
                        this.open = None;
                        this.error = Some(archive_error(&error));
                        this.focus_to = Some(Focus::Row(id));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn navigate_message(&mut self, direction: i32, cx: &mut Context<Self>) {
        let Some(open) = &self.open else {
            return;
        };
        if open.message.is_none()
            || self.reader_navigation_busy
            || self.list.loading
            || self.list.reloading
        {
            return;
        }
        let Some(index) = self.list.items.iter().position(|item| item.id == open.id) else {
            return;
        };
        let target = if direction < 0 {
            index
                .checked_sub(1)
                .and_then(|i| self.list.items.get(i))
                .map(|item| item.id)
        } else {
            self.list.items.get(index + 1).map(|item| item.id)
        };
        let generation = self.open_generation;
        let list_generation = self.list_generation;
        if let Some(id) = target {
            self.reader_navigation_busy = true;
            let task = cx
                .global::<Backend>()
                .run(move |app| read_and_mark(app, id));
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |this, cx| {
                    if this.open_generation != generation {
                        return;
                    }
                    this.reader_navigation_busy = false;
                    if this.list_generation != list_generation {
                        cx.notify();
                        return;
                    }
                    match result {
                        Ok((message, mark_error)) => {
                            let document = message
                                .body_html
                                .as_deref()
                                .map(Document::parse)
                                .unwrap_or_default();
                            let opened = message.item.opened;
                            this.open_generation += 1;
                            this.to_expanded = false;
                            this.cc_expanded = false;
                            this.open = Some(Open {
                                id,
                                message: Some((Box::new(message), document)),
                            });
                            if opened {
                                mark_item_opened(&mut this.list.items, id);
                            }
                            this.tables.borrow_mut().clear();
                            this.focus_to = Some(Focus::Reader);
                            this.error = mark_error.map(|error| archive_error(&error));
                        }
                        Err(error) => this.error = Some(archive_error(&error)),
                    }
                    cx.notify();
                });
            })
            .detach();
        } else if direction > 0 && self.query.is_none() && self.list.more {
            let Some(folder) = self.folder else {
                return;
            };
            let before = self.list.items.last().map(MailMessageItem::cursor);
            self.reader_navigation_busy = true;
            let task = cx
                .global::<Backend>()
                .run(move |app| async move { app.mail().messages(folder, before, PAGE).await });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |this, cx| {
                    if this.open_generation != generation {
                        return;
                    }
                    this.reader_navigation_busy = false;
                    if this.list_generation != list_generation {
                        cx.notify();
                        return;
                    }
                    match result {
                        Ok(items) => {
                            this.list.more = items.len() == PAGE as usize;
                            let existing: std::collections::HashSet<_> =
                                this.list.items.iter().map(|item| item.id).collect();
                            let items: Vec<_> = items
                                .into_iter()
                                .filter(|item| !existing.contains(&item.id))
                                .collect();
                            let has_next = !items.is_empty();
                            this.list.items.extend(items);
                            if has_next {
                                this.navigate_message(1, cx);
                                return;
                            }
                            this.list.more = false;
                        }
                        Err(error) => this.error = Some(archive_error(&error)),
                    }
                    cx.notify();
                });
            })
            .detach();
        } else {
            return;
        }
        cx.notify();
    }

    fn reader_navigation(&self) -> Option<(bool, bool, bool)> {
        let open = self.open.as_ref()?;
        let index = self.list.items.iter().position(|item| item.id == open.id)?;
        let busy = self.reader_navigation_busy
            || open.message.is_none()
            || self.list.loading
            || self.list.reloading;
        Some((
            index > 0,
            index + 1 < self.list.items.len() || (self.query.is_none() && self.list.more),
            busy,
        ))
    }

    /// 목록으로 돌아가기, Escape or ⌘[: focus returns to the message's row.
    /// `false` when no message was open.
    pub(crate) fn close_message(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(open) = self.open.take() else {
            return false;
        };
        self.open_generation += 1;
        self.reader_navigation_busy = false;
        self.focus_to = Some(Focus::Row(open.id));
        cx.notify();
        true
    }

    /// 새로고침: one sync of every account, then the accounts and the list
    /// read again. Its result shows for a moment; the toolbar's
    /// last-fetched line stays.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.syncing {
            return;
        }
        self.syncing = true;
        self.sync_notice = None;
        self.notice_timer = None;
        self.sync_errors.clear();
        cx.notify();
        let task = cx
            .global::<Backend>()
            .run(|app| async move { app.mail().sync(None).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.syncing = false;
                match result {
                    Ok(outcome) => {
                        let (notice, errors) = format::sync_result(&outcome);
                        this.show_notice(notice.into(), cx);
                        this.sync_errors = errors
                            .into_iter()
                            .map(|(id, line)| (Some(id), line))
                            .collect();
                        // The list under an open reader reads again too, so
                        // closing the reader shows the new rows.
                        if matches!(outcome, SyncOutcome::Done { .. }) {
                            this.load_accounts(true, cx);
                        }
                    }
                    Err(error) => this.sync_errors = vec![(None, archive_error(&error))],
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows a sync's result for [`NOTICE_FOR`].
    fn show_notice(&mut self, notice: SharedString, cx: &mut Context<Self>) {
        self.sync_notice = Some(notice);
        self.notice_timer = Some(cx.spawn(async |this, cx| {
            cx.background_executor().timer(NOTICE_FOR).await;
            let _ = this.update(cx, |this, cx| {
                this.sync_notice = None;
                cx.notify();
            });
        }));
    }

    /// Moves focus where the last change sends it, once its target has been
    /// drawn.
    fn apply_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.focus_to else {
            return;
        };
        let target = match request {
            Focus::Reader => match &self.open {
                None => None,
                // The request stays until the message has loaded.
                Some(open) if open.message.is_none() => {
                    if !self.back_focus.is_focused(window) {
                        a11y::focus(&self.back_focus, window, cx);
                    }
                    return;
                }
                Some(_) => Some(self.reader_focus.clone()),
            },
            Focus::Row(id) => self
                .row_focus
                .find(&id)
                .or_else(|| Some(self.heading_focus.clone())),
            Focus::FirstRow => match self.list.items.first() {
                Some(item) => self.row_focus.find(&item.id),
                None => Some(self.heading_focus.clone()),
            },
            Focus::Folder(id) => self.folder_focus.find(&id),
            Focus::Heading => Some(self.heading_focus.clone()),
        };
        self.focus_to = None;
        if let Some(target) = target {
            a11y::focus(&target, window, cx);
        }
    }

    /// What the list shows: a folder or a search. A reload of the same
    /// list (after 새로고침) keeps its entrance and lets rows move into
    /// place; another folder or search enters afresh.
    fn list_key(&self) -> String {
        match &self.query {
            Some(query) => format!("search-{}-{query}", self.searches),
            None => format!("folder-{}", self.folder.unwrap_or_default()),
        }
    }

    /// The listed folders' ids in column order, for the arrow keys.
    fn folder_order(&self) -> Vec<i64> {
        match &self.accounts {
            Some(Ok(accounts)) => accounts
                .iter()
                .flat_map(|account| format::listed(account).into_iter().map(|f| f.id))
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// Reads one message and records that it was opened in Rhythm. The server's
/// read state stays as it is; a failed mark comes back with the message so
/// the reader still opens and the page can show the error.
async fn read_and_mark(
    app: Arc<rhythm_core::app::App>,
    id: i64,
) -> Result<(MailMessage, Option<String>), String> {
    let mut message = app.mail().message(id).await?;
    let mark_error = if message.item.opened {
        None
    } else {
        match app.mail().mark_opened(id).await {
            Ok(()) => {
                message.item.opened = true;
                None
            }
            Err(error) => Some(error),
        }
    };
    Ok((message, mark_error))
}

/// Marks the listed row of an opened message as read without rereading it.
fn mark_item_opened(items: &mut [MailMessageItem], id: i64) {
    if let Some(item) = items.iter_mut().find(|item| item.id == id) {
        item.opened = true;
    }
}

/// The id after or before `current` in `order` for an arrow key.
fn step(order: &[i64], current: i64, key: &str) -> Option<i64> {
    let index = order.iter().position(|id| *id == current)?;
    match key {
        "down" => order.get(index + 1).copied(),
        "up" => index
            .checked_sub(1)
            .and_then(|index| order.get(index).copied()),
        "home" => order.first().copied(),
        "end" => order.last().copied(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::step;

    #[test]
    fn arrows_move_within_the_order_and_stop_at_its_ends() {
        let order = [4, 7, 9];
        assert_eq!(step(&order, 7, "down"), Some(9));
        assert_eq!(step(&order, 9, "down"), None);
        assert_eq!(step(&order, 7, "up"), Some(4));
        assert_eq!(step(&order, 4, "up"), None);
        assert_eq!(step(&order, 7, "home"), Some(4));
        assert_eq!(step(&order, 4, "end"), Some(9));
        assert_eq!(step(&order, 5, "down"), None);
        assert_eq!(step(&order, 7, "left"), None);
    }
}
