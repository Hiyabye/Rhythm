//! The page under the sidebar: making each page's view when it opens, the
//! reader over it, navigation and where focus lands.

use super::{CalendarOrigin, MainWindow, NoticeAction, PageFocus, ParkedReader, Undo};
use crate::{
    a11y,
    archive::{self, ArchiveList, ListEvent},
    calendar::TodoPrefill,
    dday::{DdayEvent, DdayPage},
    mail::{MailEvent, MailPage},
    meals::{MealsEvent, MealsPage},
    nav::{self, Link, Page, Pane, Route},
    reader::{NoticeReader, ReaderEvent},
    sidebar,
    studium::StudiumPage,
    tasks::{TaskKey, TasksEvent, TasksPage},
    today::{Today, TodayEvent},
};
use gpui_kit::*;
use rhythm_core::extensions;

impl MainWindow {
    /// Opens a notice (a revision of it, or the latest) in the reader;
    /// focus returns to `opener` when it closes, else to the notice's row.
    pub(super) fn open_reader(
        &mut self,
        id: i64,
        revision: Option<i64>,
        opener: a11y::Opener,
        cx: &mut Context<Self>,
    ) {
        self.reader_generation += 1;
        self.reader_sequence = None;
        let enabled = self.enabled();
        let clock = self.clock();
        let scroll = self.scroll.clone();
        self.set_notice(None);
        let owner = cx.weak_entity();
        let reader = cx.new(|cx| {
            let mut reader = NoticeReader::new(id, revision, enabled, clock, scroll, owner, cx);
            reader.set_sources(self.sources.clone(), cx);
            reader
        });
        let subscription = cx.subscribe(&reader, |this, _, event, cx| match event {
            ReaderEvent::Trash(trash) => {
                if *trash {
                    this.confirm_action(
                        "공지 1개를 휴지통으로 옮겼습니다.".into(),
                        Some(Undo::ReaderRestore),
                        cx,
                    );
                } else {
                    this.announce("공지 1개를 복원했습니다.", cx);
                }
            }
            ReaderEvent::Purged => {
                this.close_reader(cx);
                this.announce("공지 1개를 영구 삭제했습니다.", cx);
            }
            ReaderEvent::Close => this.close_reader(cx),
            ReaderEvent::Open(id) => {
                this.route = None;
                // Its button goes with this reader: focus returns to the
                // new notice's row.
                this.open_reader(*id, None, a11y::Opener::default(), cx);
                cx.notify();
            }
            ReaderEvent::Calendar(prefill) => this.open_calendar_from_reader(prefill, cx),
            ReaderEvent::Link(link) => this.open_link(link, cx),
            ReaderEvent::Settings => this.open_settings(Pane::Extensions, cx),
            ReaderEvent::Navigate(direction) => this.navigate_reader(*direction, cx),
        });
        self.reader = Some((reader, subscription));
        self.reader_return = Some((opener, id));
        // The page under the reader keeps its view but not its motion
        // state, so a stored page turn or month slide would replay over
        // the return from the left.
        if let Some((list, _)) = &self.list {
            list.update(cx, |list, _| list.settle_rows());
        }
        self.calendar
            .update(cx, |calendar, _| calendar.settle_month());
        // A notice starts at its top.
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    fn sync_reader_navigation(&mut self, cx: &mut Context<Self>) {
        let Some(sequence) = &self.reader_sequence else {
            return;
        };
        let Some((_, current)) = self.reader_return else {
            return;
        };
        let Some(index) = sequence.rows.iter().position(|id| *id == current) else {
            return;
        };
        let previous = index > 0 || sequence.offset > 0;
        let next = index + 1 < sequence.rows.len()
            || u64::from(sequence.offset) + u64::from(archive::PAGE_SIZE) < sequence.total;
        if let Some((reader, _)) = &self.reader {
            reader.update(cx, |reader, cx| {
                reader.set_navigation(previous, next, sequence.pending, cx)
            });
        }
    }

    fn navigate_reader(&mut self, direction: i32, cx: &mut Context<Self>) {
        let Some((_, current)) = self.reader_return else {
            return;
        };
        let Some(sequence) = &mut self.reader_sequence else {
            return;
        };
        if sequence.pending {
            return;
        }
        let Some(index) = sequence.rows.iter().position(|id| *id == current) else {
            return;
        };
        let adjacent = if direction < 0 {
            index
                .checked_sub(1)
                .and_then(|i| sequence.rows.get(i))
                .copied()
        } else {
            sequence.rows.get(index + 1).copied()
        };
        if let Some(id) = adjacent {
            self.open_reader_neighbor(id, cx);
            return;
        }
        let offset = if direction < 0 {
            sequence.offset.checked_sub(archive::PAGE_SIZE)
        } else if u64::from(sequence.offset) + u64::from(archive::PAGE_SIZE) < sequence.total {
            sequence.offset.checked_add(archive::PAGE_SIZE)
        } else {
            None
        };
        let Some(offset) = offset else {
            return;
        };
        sequence.pending = true;
        let mut query = sequence.query.clone();
        query.offset = offset;
        let (ranked, ai, visited) = (
            sequence.ranked,
            sequence.ai,
            sequence.visited.iter().copied().collect::<Vec<_>>(),
        );
        let generation = self.reader_generation;
        let task = cx
            .global::<crate::backend::Backend>()
            .run(move |app| async move {
                let page = app.archive().reader_page(query, ranked, visited).await?;
                let ids = page.items.iter().map(|item| item.id).collect::<Vec<_>>();
                let duplicates = if ai && !ids.is_empty() {
                    app.ai().duplicate_notices(&ids).await.unwrap_or_default()
                } else {
                    Vec::new()
                };
                Ok((page, duplicates))
            });
        self.sync_reader_navigation(cx);
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.reader_generation != generation {
                    return;
                }
                let Some(sequence) = &mut this.reader_sequence else {
                    return;
                };
                sequence.pending = false;
                match result {
                    Ok((page, duplicates)) => {
                        let ids = page.items.iter().map(|item| item.id).collect::<Vec<_>>();
                        let rows = sequence.rows_for(&ids, &duplicates);
                        if let Some(id) = if direction < 0 {
                            rows.last()
                        } else {
                            rows.first()
                        }
                        .copied()
                        {
                            sequence.rows = rows;
                            sequence.offset = offset;
                            sequence.total = page.total;
                            this.open_reader_neighbor(id, cx);
                            return;
                        }
                        if direction > 0 {
                            sequence.total = u64::from(offset);
                        } else {
                            sequence.offset = 0;
                        }
                    }
                    Err(error) => {
                        this.context_error = Some(crate::reader::archive_error(&error).into());
                    }
                }
                this.sync_reader_navigation(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn open_reader_neighbor(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(mut sequence) = self.reader_sequence.take() else {
            return;
        };
        if sequence.query.unread_only {
            sequence.visited.insert(id);
        }
        self.open_reader(id, None, a11y::Opener::default(), cx);
        self.reader_sequence = Some(sequence);
        self.sync_reader_navigation(cx);
    }

    /// Closes the reader (목록으로 돌아가기, Escape, ⌘[): focus returns to
    /// what opened it and the page to where it was scrolled.
    pub(super) fn close_reader(&mut self, cx: &mut Context<Self>) {
        self.set_notice(None);
        self.reader_generation += 1;
        if let Some(sequence) = self.reader_sequence.take() {
            if sequence.offset != sequence.origin {
                if let Some((list, _)) = &self.list {
                    if let Some((_, id)) = self.reader_return {
                        list.update(cx, |list, _| list.return_to_page(sequence.offset, id));
                    }
                }
                self.page_offset = Some(point(px(0.), px(0.)));
            }
        }
        self.reader = None;
        self.route = None;
        self.focus_to = Some(match self.reader_return.take() {
            Some((opener, notice)) => PageFocus::Return { opener, notice },
            None => PageFocus::Main,
        });
        // Back where the row was; a reader opened by a notification
        // starts its page at the top.
        self.scroll
            .set_offset(self.page_offset.take().unwrap_or_default());
        self.refresh_after_reader_write(cx);
        cx.notify();
    }

    /// Rereads the sidebar, list and calendar when a reader write finishes,
    /// even when the reader has closed.
    pub(crate) fn refresh_after_reader_write(&mut self, cx: &mut Context<Self>) {
        self.refresh_context(cx);
        self.refresh_list(cx);
        self.calendar.update(cx, |calendar, cx| calendar.reload(cx));
    }

    /// The reader's read mark: the list's row reads 읽음 at once, then
    /// everything rereads as after any reader write.
    pub(crate) fn reader_marked_read(&mut self, id: i64, cx: &mut Context<Self>) {
        if let Some((list, _)) = &self.list {
            list.update(cx, |list, cx| list.show_read(id, cx));
        }
        self.refresh_after_reader_write(cx);
    }

    pub(super) fn refresh_list(&mut self, cx: &mut Context<Self>) {
        if let Some((list, _)) = &self.list {
            list.update(cx, |list, cx| list.refresh(cx));
        }
    }

    /// Makes the list of a list page, or drops it on another page.
    pub(super) fn sync_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !archive::lists(self.page) {
            self.list = None;
            return;
        }
        if !self
            .list
            .as_ref()
            .is_some_and(|(list, _)| list.read(cx).page() == self.page)
        {
            self.make_list(window, cx);
        }
        // A query from the sidebar's 검색 field.
        if let (Page::Search, Some((list, _))) = (self.page, &self.list) {
            if let Some(query) = self.search_query.take() {
                list.update(cx, |list, cx| list.search_for(&query, window, cx));
            }
        }
    }

    fn make_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (page, enabled, clock) = (self.page, self.enabled(), self.clock());
        let (scope, category) = (self.scope.clone(), self.scope_category.clone());
        let memory = if page == Page::Inbox && matches!(self.route, Some(Route::Digest)) {
            // A digest click starts a fresh unread-only list, not the
            // filters remembered from an earlier visit.
            Some(crate::archive::ListMemory::unread_only())
        } else {
            self.list_memory
                .iter()
                .find(|(saved_page, _)| *saved_page == page)
                .map(|(_, memory)| memory.clone())
        };
        let initial_query = if page == Page::Search {
            self.search_query.take()
        } else {
            None
        };
        let list = cx.new(|cx| {
            ArchiveList::new(
                page,
                (scope.clone(), category.clone()),
                enabled,
                clock,
                (memory, initial_query),
                window,
                cx,
            )
        });
        (self.scope, self.scope_category) = list.read(cx).scope();
        list.update(cx, |list, cx| list.set_read_busy(self.read_busy, cx));
        let feed = self.feed.clone();
        list.update(cx, |list, cx| {
            list.set_feed(feed, cx);
            list.set_link_sources(self.sources.clone(), cx);
        });
        let subscription =
            cx.subscribe_in(&list, window, |this, _, event, window, cx| match event {
                ListEvent::Open(id) => {
                    let sequence = this
                        .list
                        .as_ref()
                        .and_then(|(list, _)| list.read(cx).reader_sequence(*id));
                    this.open_row(*id, a11y::Opener::record(window, cx), cx);
                    this.reader_sequence = sequence;
                    this.sync_reader_navigation(cx);
                }
                ListEvent::Link(link) => this.open_link(link, cx),
                ListEvent::Done(message, ids) => {
                    if this.reader.is_none() {
                        this.confirm_action(message.clone(), ids.clone().map(Undo::Restore), cx);
                    }
                }
                ListEvent::MarkRead(ids, query, ranked) => {
                    if this.read_busy {
                        return;
                    }
                    this.read_busy = true;
                    if let Some((list, _)) = &this.list {
                        list.update(cx, |list, cx| list.set_read_busy(true, cx));
                    }
                    let (ids, query, ranked) = (ids.clone(), query.clone(), *ranked);
                    let task = cx
                        .global::<crate::backend::Backend>()
                        .run(move |app| async move {
                            app.archive().mark_read_batch(ids, query, ranked).await
                        });
                    cx.spawn(async move |this, cx| {
                        let result = task.await;
                        let _ = this.update(cx, |this, cx| {
                            this.read_busy = false;
                            if let Some((list, _)) = &this.list {
                                list.update(cx, |list, cx| list.set_read_busy(false, cx));
                            }
                            match result {
                                Ok(ids) => {
                                    let count = ids.len();
                                    if count > 0 {
                                        this.confirm_action(
                                            format!("공지 {count}개를 읽음으로 표시했습니다.")
                                                .into(),
                                            Some(Undo::Read(ids)),
                                            cx,
                                        );
                                    }
                                    this.refresh_after_reader_write(cx);
                                }
                                Err(error) => {
                                    this.context_error =
                                        Some(crate::reader::archive_error(&error).into());
                                    cx.notify();
                                }
                            }
                        });
                    })
                    .detach();
                }
                ListEvent::Changed => this.refresh_context(cx),
                ListEvent::Paged => this.scroll.set_offset(point(px(0.), px(0.))),
                ListEvent::Settings(pane) => this.open_settings(*pane, cx),
                ListEvent::Scope(scope, category) => {
                    this.scope = scope.clone();
                    this.scope_category = category.clone();
                    cx.notify();
                }
            });
        self.list = Some((list, subscription));
    }

    pub(super) fn sync_today(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page != Page::Today || self.snapshot.is_none() {
            self.today = None;
            return;
        }
        let (today, _) = self.today.get_or_insert_with(|| {
            let today = cx.new(|cx| Today::new(cx));
            let subscription =
                cx.subscribe_in(&today, window, |this, _, event, window, cx| match event {
                    TodayEvent::Dismissed(id, previous) => {
                        if this.reader.is_none() {
                            this.confirm_action(
                                "관심 없음으로 표시했습니다.".into(),
                                Some(Undo::Interest(*id, previous.clone())),
                                cx,
                            );
                        }
                    }
                    TodayEvent::Marked(id) => {
                        if matches!(this.undo, Some(Undo::Interest(target, _)) if target == *id) {
                            this.set_notice(None);
                            cx.notify();
                        }
                    }
                    TodayEvent::Open(id) => {
                        this.open_row(*id, a11y::Opener::record(window, cx), cx)
                    }
                    TodayEvent::Tasks(key) => this.reveal_task(key.clone(), cx),
                    TodayEvent::Link(link) => this.open_link(link, cx),
                    TodayEvent::CalendarDay(day) => this.open_link(&Link::Day(day.clone()), cx),
                    TodayEvent::Settings(pane) => this.open_settings(*pane, cx),
                    TodayEvent::Dday => this.navigate(Page::Dday, String::new(), String::new(), cx),
                    TodayEvent::Setup => this.resume_setup(cx),
                    TodayEvent::RetryContext => this.refresh_context(cx),
                    TodayEvent::Refused => this.retry_after_maintenance(cx),
                });
            // The wide agenda is a sibling of the page scroll, so repaint
            // the window when its data changes.
            let repaint = cx.observe(&today, |_, _, cx| cx.notify());
            (today, [subscription, repaint])
        });
        let today = today.clone();
        let enabled = self.enabled();
        let archive_empty = self
            .summary
            .as_ref()
            .is_some_and(|summary| summary.documents == 0);
        let show_tasks = self.show_tasks(enabled.contains(&extensions::CYBERCAMPUS));
        let tasks = show_tasks.then(|| self.tasks.clone());
        let tasks_failed = show_tasks && self.tasks_failed;
        today.update(cx, |today, cx| {
            today.set_context_error(
                self.context_error
                    .as_ref()
                    .or(self.status_error.as_ref())
                    .cloned(),
                cx,
            );
            today.set_tasks_failed(tasks_failed, cx);
            today.set_receiving(
                self.feed.as_ref().is_some_and(|feed| feed.running)
                    || self.sync.as_ref().is_some_and(|sync| sync.running),
                cx,
            );
            today.update_context(
                &enabled,
                archive_empty,
                &self.sources,
                tasks,
                self.clock(),
                cx,
            );
        });
    }

    pub(super) fn open_row(&mut self, id: i64, opener: a11y::Opener, cx: &mut Context<Self>) {
        self.page_offset = Some(self.scroll.offset());
        self.route = None;
        self.open_reader(id, None, opener, cx);
        cx.notify();
    }

    /// Follows a board, course or date link shown on a page (#587); a
    /// target that is no longer reachable leaves the page as it is.
    pub(crate) fn open_link(&mut self, link: &Link, cx: &mut Context<Self>) {
        let Some((page, scope, category)) =
            sidebar::link_target(link, &self.enabled(), &self.sources)
        else {
            return;
        };
        self.navigate(page, scope, category, cx);
        if let Link::Day(day) = link {
            self.calendar
                .update(cx, |calendar, cx| calendar.show_day(day, cx));
        }
    }

    /// 할 일로 추가 in the reader: park the reader and the page under it,
    /// show the calendar's form, and return to the same reader (same scroll
    /// position, same loaded version) when the form is saved or cancelled.
    fn open_calendar_from_reader(&mut self, prefill: &TodoPrefill, cx: &mut Context<Self>) {
        if !self.reachable(Page::Calendar) {
            return;
        }
        let origin = self.reader.take().map(|reader| {
            CalendarOrigin::Reader(Box::new(ParkedReader {
                page: self.page,
                scope: std::mem::take(&mut self.scope),
                scope_category: std::mem::take(&mut self.scope_category),
                reader,
                reader_sequence: self.reader_sequence.take(),
                reader_return: self.reader_return.take(),
                list: self.list.take(),
                page_offset: self.page_offset.take(),
                scroll: self.scroll.offset(),
            }))
        });
        self.navigate(Page::Calendar, String::new(), String::new(), cx);
        self.calendar
            .update(cx, |calendar, cx| calendar.prefill(prefill.clone(), cx));
        self.calendar_origin = origin;
    }

    /// 할 일로 추가 in 과제·마감: remember the row that asked and come back
    /// to it when the form is saved or cancelled.
    fn open_calendar_from_tasks(
        &mut self,
        prefill: &TodoPrefill,
        key: &TaskKey,
        cx: &mut Context<Self>,
    ) {
        if !self.reachable(Page::Calendar) {
            return;
        }
        self.navigate(Page::Calendar, String::new(), String::new(), cx);
        self.calendar
            .update(cx, |calendar, cx| calendar.prefill(prefill.clone(), cx));
        self.calendar_origin = Some(CalendarOrigin::Tasks(key.clone()));
    }

    /// The calendar's form (opened from the reader or 과제·마감) finished:
    /// restore the place it came from. `saved` is the confirmation to show
    /// there with its optional calendar day, or `None` for a cancel.
    pub(super) fn return_from_calendar(
        &mut self,
        saved: Option<(&'static str, Option<String>)>,
        cx: &mut Context<Self>,
    ) {
        let Some(origin) = self.calendar_origin.take() else {
            if let Some((message, _)) = saved {
                self.confirm_action(message.into(), None, cx);
            }
            return;
        };
        match origin {
            CalendarOrigin::Reader(parked) => {
                if !self.reachable(parked.page) {
                    self.navigate(Page::Today, String::new(), String::new(), cx);
                } else {
                    self.navigate(
                        parked.page,
                        parked.scope.clone(),
                        parked.scope_category.clone(),
                        cx,
                    );
                    // navigate reset the page; put the parked reader, its
                    // list and its place back over it.
                    self.list = parked.list;
                    self.reader = Some(parked.reader);
                    self.reader_sequence = parked.reader_sequence;
                    self.reader_return = parked.reader_return;
                    self.page_offset = parked.page_offset;
                    self.scroll.set_offset(parked.scroll);
                    self.focus_to = None;
                    if let Some((reader, _)) = &self.reader {
                        reader.update(cx, |reader, cx| reader.resume(cx));
                    }
                }
            }
            CalendarOrigin::Tasks(key) => self.reveal_task(key, cx),
        }
        if let Some((message, day)) = saved {
            self.set_notice(Some(message.into()));
            self.notice_action = day.map(NoticeAction::Calendar);
        }
        cx.notify();
    }

    pub(super) fn sync_tasks_page(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Tasks || self.snapshot.is_none() || self.reader.is_some() {
            self.tasks_page = None;
            return;
        }
        let enabled = self.enabled();
        let calendar = self.reachable(Page::Calendar);
        let clock = self.clock();
        let (page, _) = self.tasks_page.get_or_insert_with(|| {
            let page = cx.new(|cx| TasksPage::new(calendar, clock, cx));
            let subscription = cx.subscribe(&page, |this, _, event, cx| match event {
                TasksEvent::Settings => this.open_settings(Pane::Cybercampus, cx),
                TasksEvent::Calendar(prefill, key) => {
                    this.open_calendar_from_tasks(prefill, key, cx)
                }
                TasksEvent::Link(link) => this.open_link(link, cx),
                TasksEvent::Synced => {
                    this.refresh_context(cx);
                    this.refresh_after_sync(cx);
                }
            });
            (page, subscription)
        });
        page.update(cx, |page, cx| {
            page.set_context(calendar, clock, enabled, &self.sources, cx);
        });
    }

    pub(super) fn sync_studium(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page != Page::Studium || self.snapshot.is_none() || self.reader.is_some() {
            self.studium = None;
            return;
        }
        let clock = self.clock();
        if self.studium.is_none() {
            self.studium = Some(cx.new(|cx| StudiumPage::new(clock, window, cx)));
        }
        if let Some(page) = &self.studium {
            page.update(cx, |page, cx| page.set_clock(clock, cx));
        }
    }

    pub(super) fn sync_meals(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Meals || self.snapshot.is_none() || self.reader.is_some() {
            self.meals = None;
            return;
        }
        let notices = self.enabled().contains(&extensions::NOTICES);
        let clock = self.clock();
        let (page, _) = self.meals.get_or_insert_with(|| {
            let page = cx.new(|cx| MealsPage::new(notices, clock, cx));
            let subscription = cx.subscribe(&page, |this, _, event, cx| match event {
                MealsEvent::Settings => this.open_settings(Pane::Extensions, cx),
            });
            (page, subscription)
        });
        page.update(cx, |page, cx| page.set_context(notices, clock, cx));
    }

    pub(super) fn sync_dday(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Dday || self.snapshot.is_none() || self.reader.is_some() {
            self.dday = None;
            return;
        }
        if self.dday.is_none() {
            let page = cx.new(DdayPage::new);
            let subscription = cx.subscribe(&page, |this, _, event, cx| match event {
                DdayEvent::Notice(message) => this.confirm_action((*message).into(), None, cx),
            });
            self.dday = Some((page, subscription));
        }
    }

    /// The 메일 page stays while `email` is on, so leaving and coming back
    /// keeps its folder, search and open message; it is made when first
    /// shown.
    pub(super) fn sync_mail(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.snapshot.is_some() && !self.enabled().contains(&extensions::EMAIL) {
            self.mail = None;
            return;
        }
        if self.page != Page::Mail || self.snapshot.is_none() || self.reader.is_some() {
            return;
        }
        let clock = self.clock();
        let (page, _) = self.mail.get_or_insert_with(|| {
            let page = cx.new(|cx| MailPage::new(clock, window, cx));
            let subscription = cx.subscribe(&page, |this, _, event, cx| match event {
                MailEvent::Settings => this.open_settings(Pane::Mail, cx),
            });
            (page, subscription)
        });
        page.update(cx, |page, cx| page.set_context(clock, cx));
    }

    /// Opens a page from the sidebar, optionally scoped to a board, group or
    /// course; it starts with no filters.
    pub(crate) fn navigate(
        &mut self,
        page: Page,
        scope: String,
        category: String,
        cx: &mut Context<Self>,
    ) {
        if page != Page::Calendar {
            self.calendar_origin = None;
        }
        if page != Page::Tasks {
            self.tasks_page = None;
        }
        if page != Page::Studium {
            self.studium = None;
        }
        if page != Page::Meals {
            self.meals = None;
        }
        if page != Page::Dday {
            self.dday = None;
        }
        if page == Page::Mail && self.page != Page::Mail {
            // Back on a kept page: whatever synced meanwhile shows.
            if let Some((mail, _)) = &self.mail {
                mail.update(cx, |mail, cx| mail.tick(cx));
            }
        }
        if let Some((list, _)) = &self.list {
            let previous = list.read(cx);
            let page = previous.page();
            let memory = previous.memory();
            self.list_memory
                .retain(|(saved_page, _)| *saved_page != page);
            self.list_memory.push((page, memory));
        }
        self.page = page;
        self.set_notice(None);
        // The sidebar's tab stop goes back to the current page's entry.
        self.sidebar_roving = None;
        self.search_query = None;
        // The error belongs to the page it happened on. Before anything has
        // loaded it stays: its 다시 시도 is the only way to load.
        if self.snapshot.is_some() {
            self.error = None;
        }
        self.scope = scope;
        self.scope_category = category;
        self.route = None;
        self.reader_generation += 1;
        self.reader_sequence = None;
        self.reader = None;
        self.list = None;
        self.page_offset = None;
        self.reader_return = None;
        // The new page starts at its top, with focus on the page
        // column. The page left takes its controls, text fields included,
        // with it, so this takes focus from nothing the user still uses.
        self.scroll.set_offset(Point::default());
        self.focus_to = Some(PageFocus::Main);
        self.refresh_context(cx);
        cx.notify();
    }

    /// A settings pane opened from elsewhere, with focus on
    /// its title.
    pub(crate) fn open_settings(&mut self, pane: Pane, cx: &mut Context<Self>) {
        self.navigate(Page::Settings(pane), String::new(), String::new(), cx);
        self.focus_to = Some(PageFocus::PaneTitle);
    }

    /// Moves focus where the last page change, pane opening or reader close
    /// sends it, once the page it lands on has been made.
    pub(super) fn apply_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.focus_to.take() else {
            return;
        };
        let target = match request {
            PageFocus::Main => self.main_focus.clone(),
            PageFocus::PaneTitle => self.pane_title_focus.clone(),
            PageFocus::About => self.about_focus.clone(),
            // `sync_list` has made 검색's list by now.
            PageFocus::SearchField => match &self.list {
                Some((list, _)) => list.read(cx).search_focus(cx),
                None => self.main_focus.clone(),
            },
            PageFocus::SidebarSearch => self.sidebar_search.read(cx).focus_handle(cx),
            // A reader opened meanwhile takes focus itself.
            PageFocus::Return { .. } if self.reader.is_some() => return,
            PageFocus::Return { opener, notice } => opener
                .handle()
                .or_else(|| self.notice_focus(notice, cx))
                .or_else(|| self.fallback_focus(cx).into_iter().next())
                .unwrap_or_else(|| self.main_focus.clone()),
        };
        a11y::focus(&target, window, cx);
    }

    /// The row or pick of notice `id` on the page under the reader.
    fn notice_focus(&self, id: i64, cx: &App) -> Option<FocusHandle> {
        if let Some((list, _)) = &self.list {
            return list.read(cx).row_focus(id, cx);
        }
        match &self.today {
            Some((today, _)) if self.page == Page::Today => today.read(cx).pick_focus(id, cx),
            _ => None,
        }
    }

    /// Where focus goes when the element it was on is gone: the list's
    /// heading, 오늘's or the calendar day's, else the page
    /// column.
    pub(super) fn fallback_focus(&self, cx: &App) -> Vec<FocusHandle> {
        let mut targets = Vec::new();
        if self.reader.is_none() {
            if let Some((list, _)) = &self.list {
                targets.push(list.read(cx).heading_focus());
            } else if let (Page::Today, Some((today, _))) = (self.page, &self.today) {
                targets.push(today.read(cx).heading_focus());
            } else if self.page == Page::Calendar {
                targets.push(self.calendar.read(cx).day_heading());
            } else if let (Page::Mail, Some((mail, _))) = (self.page, &self.mail) {
                targets.push(mail.read(cx).heading_focus());
            }
        }
        targets.push(self.main_focus.clone());
        targets
    }

    pub(super) fn trashed(&self) -> u64 {
        self.summary.as_ref().map_or(0, |summary| summary.trashed)
    }

    /// Opens 과제·마감 with the task's row focused and scrolled into view,
    /// from a deadline on 오늘 or in the calendar.
    pub(super) fn reveal_task(&mut self, key: TaskKey, cx: &mut Context<Self>) {
        if !self.reachable(Page::Tasks) {
            return;
        }
        self.navigate(Page::Tasks, String::new(), String::new(), cx);
        self.sync_tasks_page(cx);
        if let Some((page, _)) = &self.tasks_page {
            page.update(cx, |page, cx| {
                page.reveal_task(key, self.main_focus.clone(), cx);
            });
        }
    }

    /// Whether `page` can stay open: its extension is on (or 휴지통 still
    /// holds notices), or 받은 소식 is scoped to a subscribed board, which
    /// keeps it for Cybercampus alone.
    pub(super) fn reachable(&self, page: Page) -> bool {
        nav::shown(page, &self.enabled(), self.trashed())
            || (page == Page::Inbox && sidebar::keeps_inbox(&self.scope, &self.sources))
    }

    /// Leaves a page whose extension was turned off or an emptied 휴지통.
    pub(super) fn leave_unreachable(&mut self) {
        if !self.reachable(self.page) {
            self.page = Page::Today;
            self.scope.clear();
            self.scope_category.clear();
            self.reader_generation += 1;
            self.reader_sequence = None;
            self.reader = None;
            self.reader_return = None;
            self.calendar_origin = None;
            self.focus_to = Some(PageFocus::Main);
        }
    }

    pub(super) fn show_tasks(&self, cybercampus: bool) -> bool {
        cybercampus
            && self
                .sources
                .iter()
                .any(|source| source.subscribed && sidebar::is_cybercampus(source))
    }
}
