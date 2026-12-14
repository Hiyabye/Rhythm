//! The 메일 page (#586): the user's accounts with their synced folders, a
//! folder's messages or a search over all mail, and the reader, all read
//! from the local store (`App::mail()`). Only 새로고침 reaches the mail
//! servers, through core's read-only sync. Reading a message changes
//! nothing, here or on the server: its read state is the server's.
//!
//! Keyboard: the arrows move between folders and between rows, → goes
//! from a folder to its rows and ← back, Enter opens a row in the reader
//! and Escape returns to it.

mod format;
mod view;

pub(crate) use format::{service, synced_line};

use crate::{a11y, backend::Backend, clock::ClockFormat, motion::Enter, reader::archive_error};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use rhythm_core::{
    app::{SyncOutcome, MAIL_MAX_SEARCH},
    archive::reader::Document,
    storage::mail::{MailAccount, MailMessage, MailMessageItem},
};
use std::{cell::RefCell, collections::HashMap};

/// Messages read at a time, a folder's page or a search.
const PAGE: u32 = 50;

pub(crate) enum MailEvent {
    /// Open 설정 › 메일.
    Settings,
}

impl EventEmitter<MailEvent> for MailPage {}

/// The listed messages: a folder's, newest first, or a search's.
#[derive(Default)]
struct List {
    items: Vec<MailMessageItem>,
    loading: bool,
    /// The last page came back full, so 더 보기 may find more.
    more: bool,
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
    search: Entity<InputState>,
    open: Option<Open>,
    syncing: bool,
    /// The last 새로고침's result, and each account that failed with its
    /// error.
    sync_notice: Option<SharedString>,
    sync_errors: Vec<String>,
    /// A failed local read.
    error: Option<String>,
    /// Drops the answers of list and reader reads a newer one replaced.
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
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("제목, 보낸 사람, 본문에서 검색"));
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
            search,
            open: None,
            syncing: false,
            sync_notice: None,
            sync_errors: Vec::new(),
            error: None,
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
        this.load_accounts(cx);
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

    /// Reads the accounts with their folders and counts; the page opens
    /// on the first account's inbox, and keeps the open folder while it is
    /// still there.
    fn load_accounts(&mut self, cx: &mut Context<Self>) {
        let task = cx
            .global::<Backend>()
            .run(|app| async move { app.mail().accounts().await });
        cx.spawn(async move |this, cx| {
            let result = task.await.map_err(|error| archive_error(&error));
            let _ = this.update(cx, |this, cx| {
                if let Ok(accounts) = &result {
                    let kept = this.folder.filter(|id| {
                        accounts
                            .iter()
                            .any(|account| format::listed(account).iter().any(|f| f.id == *id))
                    });
                    if kept.is_none() {
                        this.folder = format::first_folder(accounts);
                        if this.query.is_none() {
                            this.load_list(false, cx);
                        }
                    }
                }
                this.accounts = Some(result);
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads the folder's newest messages, or the search's, from the
    /// start; with `more`, the page after the last row.
    fn load_list(&mut self, more: bool, cx: &mut Context<Self>) {
        if !more {
            self.list_generation += 1;
        }
        let generation = self.list_generation;
        let before = more
            .then(|| self.list.items.last().map(MailMessageItem::cursor))
            .flatten();
        let limit = self.search_limit;
        let (query, folder) = (self.query.clone(), self.folder);
        if query.is_none() && folder.is_none() {
            self.list = List::default();
            cx.notify();
            return;
        }
        let task = cx.global::<Backend>().run(move |app| async move {
            match (query, folder) {
                (Some(query), _) => app.mail().search(&query, limit).await,
                (None, Some(folder)) => app.mail().messages(folder, before, PAGE).await,
                (None, None) => Ok(Vec::new()),
            }
        });
        self.list.loading = true;
        if !more {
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
                match result {
                    Ok(items) => {
                        // A search reads one page: there is no cursor for
                        // its order.
                        this.list.more = !search && items.len() == PAGE as usize;
                        this.list.capped = search && items.len() == limit as usize;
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
        self.load_list(false, cx);
    }

    fn submit_search(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().trim().to_owned();
        if query.is_empty() {
            return;
        }
        self.query = Some(query);
        self.open = None;
        self.load_list(false, cx);
    }

    /// 검색 지우기: back to the folder, with focus on its heading.
    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.query = None;
        self.open = None;
        self.focus_to = Some(Focus::Heading);
        self.load_list(false, cx);
    }

    fn open_message(&mut self, id: i64, cx: &mut Context<Self>) {
        self.open_generation += 1;
        let generation = self.open_generation;
        self.open = Some(Open { id, message: None });
        self.tables.borrow_mut().clear();
        self.focus_to = Some(Focus::Reader);
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.mail().message(id).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.open_generation != generation {
                    return;
                }
                match result {
                    Ok(message) => {
                        let document = message
                            .body_html
                            .as_deref()
                            .map(Document::parse)
                            .unwrap_or_default();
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

    /// 목록으로 돌아가기 or Escape: focus returns to the message's row.
    fn close_message(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = self.open.take() {
            self.open_generation += 1;
            self.focus_to = Some(Focus::Row(open.id));
            cx.notify();
        }
    }

    /// 새로고침: one sync of every account, then the accounts and the list
    /// read again.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.syncing {
            return;
        }
        self.syncing = true;
        self.sync_notice = None;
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
                        this.sync_notice = Some(notice.into());
                        this.sync_errors = errors;
                        // The list under an open reader reads again too, so
                        // closing the reader shows the new rows.
                        if matches!(outcome, SyncOutcome::Done { .. }) {
                            this.load_accounts(cx);
                            this.load_list(false, cx);
                        }
                    }
                    Err(error) => this.sync_errors = vec![archive_error(&error)],
                }
                cx.notify();
            });
        })
        .detach();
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
            Some(query) => format!("search-{}-{query}", self.list_generation),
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
