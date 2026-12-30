//! The main window: a sidebar built from the extension registry and one page
//! at a time. 설정's panes live in `settings/`; the first-run setup flow
//! (`setup/`) replaces the whole window while it shows. A clicked notice
//! opens the reader in place of its page, which keeps its filters and scroll
//! position.
//!
//! [`MainWindow`] holds the window's state; its parts are split by concern:
//! `open` (opening, focusing and closing the window), `events` (core events
//! and notification clicks), `context` (the shared archive reads and the
//! status poll), `pages` (each page's view, the reader, navigation and
//! focus), `panes` (the settings panes it owns), `banners`, `maintenance`
//! (reads refused by maintenance, run again once it ends), `sidebar_view`
//! and `render`.

use crate::{
    a11y,
    archive::ArchiveList,
    backend::Backend,
    backup::BackupPane,
    calendar::{Calendar, CalendarEvent},
    clock::ClockFormat,
    dday::DdayPage,
    mail::MailPage,
    meals::MealsPage,
    motion::{self, Enter},
    nav::{Deferred, Page, Route},
    reader::{self, NoticeReader},
    settings::{
        self, ai::AiPane, mail::MailPane, personalization::PersonalizationPane, TrashSelect,
    },
    setup::{self, Setup},
    studium::{settings::StudiumSettingsPane, StudiumPage},
    tasks::{TaskKey, TasksPage},
    theme,
    today::Today,
};
use gpui_kit::*;
use rhythm_core::{
    app::Snapshot,
    archive::model::{ArchiveSummary, SourceGroup, SourceInfo, SyncStatus},
    storage::{
        cybercampus::{CybercampusCourse, CybercampusTask},
        feed::FeedStatus,
        Settings,
    },
};
use std::sync::Arc;

mod banners;
mod context;
mod events;
mod maintenance;
mod open;
mod pages;
mod panes;
mod render;
mod shortcuts;
mod sidebar_view;

#[cfg(test)]
pub(crate) use banners::TestUpdateAnnouncementRead;
#[cfg(test)]
pub(crate) use context::TestArchiveContextRead;
#[cfg(all(test, target_os = "macos"))]
pub(crate) use open::open_for_screenshot;
#[cfg(test)]
pub(crate) use open::{main_window, open_on};
#[cfg(test)]
pub(crate) use sidebar_view::SEARCH_FIELD;
use {
    banners::{
        read_update_announcement, updater_configured, RestoreAnnouncement, UpdateAnnouncement,
    },
    events::{ActivationsRead, PendingRoute},
};
pub(crate) use {
    banners::{set_update_announcement, ShellError},
    events::{apply_event, refresh_studium, studium_updates_closed},
    open::{activate, activate_with, close, reveal_main, show_main, show_main_activated},
    panes::{BoardPanes, ProactivePanes},
    shortcuts::{go, go_with_token, Go},
};

enum Undo {
    Restore(Vec<i64>),
    Read(Vec<i64>),
    ReaderRestore,
    Interest(i64, Option<String>),
}

/// The one non-undo action a save notice can offer.
#[derive(Clone)]
pub(crate) enum NoticeAction {
    /// Opens the calendar on the saved todo's day.
    Calendar(String),
    /// Opens the 메일 page after an account was added.
    Mail,
}

/// Where a todo form opened from outside the calendar came from, so that
/// adding or cancelling it returns the person to where they started.
enum CalendarOrigin {
    /// 과제·마감, with the row that asked (focused again on return).
    Tasks(TaskKey),
    /// The notice reader over its page, kept exactly as it was.
    Reader(Box<ParkedReader>),
}

/// The reader, its page and the state around it while 캘린더 shows a todo
/// form opened from the reader. None of it loads again on return.
struct ParkedReader {
    page: Page,
    scope: String,
    scope_category: String,
    reader: (Entity<NoticeReader>, Subscription),
    reader_sequence: Option<crate::archive::ReaderSequence>,
    reader_return: Option<(a11y::Opener, i64)>,
    list: Option<(Entity<ArchiveList>, Subscription)>,
    page_offset: Option<Point<Pixels>>,
    scroll: Point<Pixels>,
}

pub(crate) struct MainWindow {
    pub(crate) page: Page,
    pub(crate) snapshot: Option<Snapshot>,
    /// The archive counts: the sidebar's, and 휴지통's, which keeps its page
    /// reachable.
    summary: Option<ArchiveSummary>,
    /// The sources and groups the sidebar lists, Cybercampus's courses and
    /// tasks (its entries and 과제·마감 count), reread after writes, syncs
    /// and page changes.
    sources: Arc<[SourceInfo]>,
    groups: Vec<SourceGroup>,
    courses: Vec<CybercampusCourse>,
    tasks: Arc<[CybercampusTask]>,
    /// Whether the last context read failed to read the tasks.
    tasks_failed: bool,
    /// The last poll of the Cybercampus job and the notice feed.
    sync: Option<SyncStatus>,
    feed: Option<FeedStatus>,
    /// How often the scheduler checks Cybercampus by itself, in minutes;
    /// `None` while it does not (#769).
    cybercampus_interval: Option<u32>,
    /// What 받은 소식 is scoped to: "", a board or a `group:` scope, and a
    /// category (a Cybercampus course), set by a sidebar entry or the list.
    scope: String,
    scope_category: String,
    /// Drops reads that a newer context refresh replaced.
    context_generation: u64,
    context_refreshing: bool,
    context_error: Option<SharedString>,
    /// A successful status read clears this without losing an error from
    /// the other archive reads.
    status_error: Option<SharedString>,
    /// The failed settings read or change the window's banner reports.
    pub(crate) error: Option<ShellError>,
    /// Waits for the maintenance that refused one of the window's or
    /// 오늘's reads to end (`maintenance.rs`).
    maintenance_end: Option<Task<()>>,
    /// The last action confirmation, and a key that changes
    /// with each notice so it animates again.
    notice: Option<SharedString>,
    undo: Option<Undo>,
    notice_action: Option<NoticeAction>,
    notice_key: u64,
    /// Where a todo form opened from the reader or 과제·마감 returns.
    calendar_origin: Option<CalendarOrigin>,
    /// 알림·백그라운드's two parts while the pane is open; each opening
    /// reads them again.
    proactive: Option<ProactivePanes>,
    /// 개인화 while its pane is open, read again at each opening.
    personalization: Option<(Entity<PersonalizationPane>, Subscription)>,
    /// AI while its pane is open; dropping it ends its snapshot poll.
    ai: Option<(Entity<AiPane>, Subscription)>,
    /// 메일 while its pane is open, read again at each opening.
    mail_pane: Option<(Entity<MailPane>, Subscription)>,
    /// 설정 › 열람실 while its pane is open, read again at each opening.
    studium_settings: Option<(Entity<StudiumSettingsPane>, Subscription)>,
    /// 게시판 or 사이버캠퍼스 while its pane is open; dropping them ends
    /// their polls.
    boards: Option<BoardPanes>,
    /// A settings change is running.
    pub(crate) busy: bool,
    /// 데이터 및 정보's 오래된 공지 정리 select, made when the pane first
    /// renders, and whether its 설치 방법 steps are open.
    pub(crate) auto_trash: Option<TrashSelect>,
    pub(crate) update_steps_open: bool,
    pub(crate) update_pane_open: bool,
    /// The `cli` state the PATH command was last synced for, and the result
    /// once that sync is done (`cli::path_command`).
    cli_command_for: Option<bool>,
    pub(crate) cli_command: Option<crate::cli::path_command::Status>,
    /// Clicks that arrived before the snapshot, routed once it loads, and
    /// those kept while the setup flow shows, routed when it ends.
    pending: Deferred,
    /// A menu or keyboard move made before the snapshot loaded, or the one
    /// that opened this window from the tray, made once it loads.
    pending_go: Option<Go>,
    /// The first-run setup flow, shown in place of the shell while set.
    pub(crate) setup: Option<Setup>,
    /// The notice, day or room of the click that opened this page, for the
    /// page to open (#346–#349); cleared when the user changes page.
    route: Option<Route>,
    pub(crate) backup: Entity<BackupPane>,
    calendar: Entity<Calendar>,
    _calendar_subscription: Subscription,
    /// The open notice, shown in place of its page until it is closed or
    /// the page changes.
    reader: Option<(Entity<NoticeReader>, Subscription)>,
    reader_sequence: Option<crate::archive::ReaderSequence>,
    reader_generation: u64,
    /// The list page under the reader, made when a list page first renders.
    list: Option<(Entity<ArchiveList>, Subscription)>,
    list_memory: Vec<(Page, crate::archive::ListMemory)>,
    read_busy: bool,
    /// 오늘, kept under the reader as long as it is the current page.
    today: Option<(Entity<Today>, [Subscription; 2])>,
    /// 과제·마감 reads its stored rows on entry and ticks only while shown.
    tasks_page: Option<(Entity<TasksPage>, Subscription)>,
    /// 열람실 keeps its own drafts and observation timers only while shown.
    studium: Option<Entity<StudiumPage>>,
    /// 식단 reads the stored menu weeks on entry, only while shown.
    meals: Option<(Entity<MealsPage>, Subscription)>,
    /// 디데이 reads and writes the user's countdowns only while shown.
    dday: Option<(Entity<DdayPage>, Subscription)>,
    /// 메일 reads the stored accounts and messages on entry, only while
    /// shown.
    mail: Option<(Entity<MailPage>, Subscription)>,
    /// Where the page was scrolled when a row opened the reader.
    page_offset: Option<Point<Pixels>>,
    scroll: ScrollHandle,
    /// The sidebar's entry list, scrolled to the entry keyboard focus reaches.
    sidebar_scroll: ScrollHandle,
    /// The sidebar entries' focus handles, by entry id. One of them is the
    /// sidebar's tab stop: the entry the arrow keys last moved to
    /// (`sidebar_roving`, until a page change), else the current page's.
    sidebar_focus: a11y::Handles<ElementId>,
    sidebar_roving: Option<ElementId>,
    /// The entries in keyboard order as last drawn, and those under 받은 소식.
    sidebar_order: Vec<ElementId>,
    sidebar_nested: Vec<ElementId>,
    /// The sync line's slot as last drawn, which the status poll compares
    /// with: a check that ages past two hours changes it with no new data.
    last_sync_line: Option<sidebar_view::StatusLine>,
    /// The sidebar's 검색 field.
    sidebar_search: Entity<gpui_kit::component::input::InputState>,
    _sidebar_search: Subscription,
    /// A query from the 검색 field for 검색's list, once it is made.
    search_query: Option<String>,
    /// Whether the sidebar was last drawn as the icon column.
    icon_column: bool,
    /// The unread mail in the inboxes, 메일's badge.
    mail_unread: u64,
    /// The window title last set: the page's name and the product.
    title: String,
    /// The skip link's tab stop, the window's first.
    skip_focus: FocusHandle,
    /// The page column: focusable, never a tab
    /// stop; the skip link and every page change move keyboard focus here.
    main_focus: FocusHandle,
    /// The open settings pane's title (focusable,
    /// never a tab stop), where opening a pane from elsewhere moves focus.
    pub(crate) pane_title_focus: FocusHandle,
    /// The destination of 업데이트 보기 in 데이터 및 정보.
    pub(crate) about_focus: FocusHandle,
    /// Where focus goes on the next render, once the page it lands on has
    /// been made.
    focus_to: Option<PageFocus>,
    /// The element that opened the reader and the notice it shows: focus
    /// returns there when the reader closes.
    reader_return: Option<(a11y::Opener, i64)>,
    /// The body last drawn (its entrance key and the page under it) and
    /// how it entered, so the next swap knows which way it goes.
    body: (String, Page, Enter),
    _appearance: Subscription,
    _activation: Subscription,
    /// Moves focus to the page column when the focused element stops
    /// rendering (`a11y::keep_focus_drawn`).
    _focus_lost: Subscription,
    _update_announcement: Option<Subscription>,
    _poll: Task<()>,
}

impl MainWindow {
    #[cfg(test)]
    pub(crate) fn page_scroll_offset(&self) -> Point<Pixels> {
        self.scroll.offset()
    }

    #[cfg(test)]
    pub(crate) fn reader_for_test(&self) -> Option<Entity<NoticeReader>> {
        self.reader.as_ref().map(|(reader, _)| reader.clone())
    }

    /// The sidebar's 검색 field's focus handle.
    #[cfg(test)]
    pub(crate) fn sidebar_search_focus(&self, cx: &App) -> FocusHandle {
        self.sidebar_search.read(cx).focus_handle(cx)
    }

    /// The window title last set (the test platform cannot read it back).
    #[cfg(test)]
    pub(crate) fn title_for_test(&self) -> &str {
        &self.title
    }

    /// 오늘 while it is the page.
    #[cfg(test)]
    pub(crate) fn today_for_test(&self) -> Option<Entity<Today>> {
        self.today.as_ref().map(|(today, _)| today.clone())
    }

    /// The 메일 page while it shows.
    #[cfg(test)]
    pub(crate) fn mail_page_for_test(&self) -> Option<Entity<crate::mail::MailPage>> {
        self.mail.as_ref().map(|(page, _)| page.clone())
    }

    /// The open list page, for view tests that hand it a page.
    #[cfg(test)]
    pub(crate) fn archive_list(&self) -> Option<&Entity<ArchiveList>> {
        self.list.as_ref().map(|(list, _)| list)
    }

    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn notifications_pane_for_test(
        &self,
    ) -> Option<Entity<crate::settings::proactive::ProactivePane>> {
        self.proactive
            .as_ref()
            .map(|panes| panes.notifications.clone())
    }

    fn new(page: Page, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Neither follows the OS on its own.
        let appearance = cx.observe_window_appearance(window, |_, _, cx| theme::refresh(cx));
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                motion::follow_os(cx);
                if let Some((page, _)) = &this.tasks_page {
                    page.update(cx, |page, cx| page.tick(cx));
                }
                if let Some((page, _)) = &this.dday {
                    page.update(cx, |page, cx| page.tick(cx));
                }
                if let Some(page) = &this.studium {
                    page.update(cx, |page, cx| page.tick(cx));
                }
                if let Some((pane, _)) = &this.studium_settings {
                    pane.update(cx, |pane, cx| pane.window_activated(cx));
                }
                // The open notifications part rereads the OS permission,
                // which may have been answered outside the window.
                let setup = this.setup.as_ref().and_then(Setup::notifications_pane);
                for pane in this
                    .proactive
                    .as_ref()
                    .map(|panes| &panes.notifications)
                    .into_iter()
                    .chain(setup)
                {
                    pane.update(cx, |pane, cx| pane.window_activated(cx));
                }
            }
        });
        let scroll = ScrollHandle::new();
        let (sidebar_search, sidebar_search_subscription) = Self::search_field(window, cx);
        let calendar = cx.new(|cx| Calendar::new(scroll.clone(), cx));
        let calendar_subscription = cx.subscribe_in(
            &calendar,
            window,
            |this, _, event, window, cx| match event {
                CalendarEvent::Notice(message) => this.confirm_action(message.clone(), None, cx),
                CalendarEvent::Open(id) => this.open_row(*id, a11y::Opener::record(window, cx), cx),
                CalendarEvent::Tasks(key) => this.reveal_task(key.clone(), cx),
                CalendarEvent::Reminders => {
                    let pane = if this.enabled().contains(&rhythm_core::extensions::PROACTIVE) {
                        crate::nav::Pane::Notifications
                    } else {
                        crate::nav::Pane::Extensions
                    };
                    this.open_settings(pane, cx);
                }
                CalendarEvent::ExternalTodoSaved(day) => this
                    .return_from_calendar(Some(("할 일을 추가했습니다.", Some(day.clone()))), cx),
                CalendarEvent::ExternalFormCancelled => this.return_from_calendar(None, cx),
                CalendarEvent::ExternalFormAbandoned => this.calendar_origin = None,
            },
        );
        let backup = cx.new(BackupPane::new);
        cx.subscribe(&backup, |this, _, message: &SharedString, cx| {
            if this.page == Page::Settings(crate::nav::Pane::Data) && this.reader.is_none() {
                this.confirm_action(message.clone(), None, cx);
            }
        })
        .detach();
        let mut this = Self {
            page,
            snapshot: None,
            summary: None,
            sources: Arc::default(),
            groups: Vec::new(),
            courses: Vec::new(),
            tasks: Arc::default(),
            tasks_failed: false,
            sync: None,
            feed: None,
            cybercampus_interval: None,
            scope: String::new(),
            scope_category: String::new(),
            context_generation: 0,
            context_refreshing: false,
            context_error: None,
            status_error: None,
            error: None,
            maintenance_end: None,
            notice: None,
            undo: None,
            notice_action: None,
            notice_key: 0,
            calendar_origin: None,
            proactive: None,
            personalization: None,
            ai: None,
            mail_pane: None,
            boards: None,
            busy: false,
            auto_trash: None,
            update_steps_open: false,
            update_pane_open: false,
            cli_command_for: None,
            cli_command: None,
            pending: {
                let mut pending = Deferred::default();
                if cx.has_global::<PendingRoute>() {
                    pending.keep(cx.remove_global::<PendingRoute>().0);
                }
                pending
            },
            pending_go: shortcuts::take_pending(cx),
            setup: None,
            route: None,
            backup,
            calendar,
            _calendar_subscription: calendar_subscription,
            reader: None,
            reader_sequence: None,
            reader_generation: 0,
            list: None,
            list_memory: Vec::new(),
            read_busy: false,
            today: None,
            tasks_page: None,
            studium: None,
            studium_settings: None,
            meals: None,
            dday: None,
            mail: None,
            page_offset: None,
            scroll,
            sidebar_scroll: ScrollHandle::new(),
            sidebar_focus: a11y::Handles::default(),
            sidebar_roving: None,
            sidebar_order: Vec::new(),
            sidebar_nested: Vec::new(),
            last_sync_line: None,
            sidebar_search,
            _sidebar_search: sidebar_search_subscription,
            search_query: None,
            icon_column: false,
            mail_unread: 0,
            title: String::new(),
            // Its negative index sorts it before every other tab stop (GPUI
            // orders tab stops by index, then by paint order).
            skip_focus: cx.focus_handle().tab_index(-1).tab_stop(true),
            main_focus: cx.focus_handle(),
            pane_title_focus: cx.focus_handle(),
            about_focus: cx.focus_handle(),
            focus_to: None,
            reader_return: None,
            body: (String::new(), Page::Today, Enter::fade(motion::ENTRY_FADE)),
            _appearance: appearance,
            _activation: activation,
            _focus_lost: a11y::keep_focus_drawn(window, cx, |this: &Self, cx| {
                this.fallback_focus(cx)
            }),
            _update_announcement: updater_configured(cx).then(|| {
                read_update_announcement(cx);
                cx.observe_global::<UpdateAnnouncement>(|_, cx| cx.notify())
            }),
            _poll: cx.spawn(async move |this, cx| Self::poll(this, cx).await),
        };
        this.load(None, cx);
        if !cx.has_global::<ActivationsRead>() {
            cx.set_global(ActivationsRead);
            this.read_activations(cx);
        }
        this
    }
}

impl MainWindow {
    pub(crate) fn clock(&self) -> ClockFormat {
        self.snapshot
            .as_ref()
            .map_or(ClockFormat::Twelve, |snapshot| {
                ClockFormat::from_setting(&snapshot.settings.clock_format)
            })
    }

    /// Hands the reader the extension switches and clock setting.
    pub(crate) fn sync_reader(&mut self, cx: &mut Context<Self>) {
        let enabled = self.enabled();
        let clock = self.clock();
        if let Some((reader, _)) = &self.reader {
            let enabled = enabled.clone();
            reader.update(cx, |reader, cx| reader.update_settings(enabled, clock, cx));
        }
        if let Some((list, _)) = &self.list {
            list.update(cx, |list, cx| list.update_settings(enabled, clock, cx));
        }
    }

    /// Shows `notice` as the page's save notice, animating it again.
    pub(crate) fn announce(&mut self, notice: &'static str, cx: &mut Context<Self>) {
        self.set_notice(Some(notice.into()));
        cx.notify();
    }

    /// Sets the save notice; a new one animates again, even with the same
    /// text.
    pub(crate) fn set_notice(&mut self, notice: Option<SharedString>) {
        if notice.is_some() {
            self.notice_key += 1;
        }
        self.notice = notice;
        self.undo = None;
        self.notice_action = None;
    }

    fn confirm_action(
        &mut self,
        message: SharedString,
        undo: Option<Undo>,
        cx: &mut Context<Self>,
    ) {
        self.set_notice(Some(message));
        self.undo = undo;
        self.notice_action = None;
        cx.notify();
    }

    fn undo_notice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A second action may still be saving. Do not consume the undo
        // until the originating view can accept the write.
        match &self.undo {
            Some(Undo::Restore(ids)) => {
                let Some((list, _)) = &self.list else { return };
                if !list.read(cx).can_restore() {
                    return;
                }
                list.update(cx, |list, cx| list.undo_trash(ids.clone(), cx));
            }
            Some(Undo::Read(ids)) => {
                if self.read_busy {
                    return;
                }
                let ids = ids.clone();
                self.read_busy = true;
                if let Some((list, _)) = &self.list {
                    list.update(cx, |list, cx| list.set_read_busy(true, cx));
                }
                let task = cx
                    .global::<Backend>()
                    .run(move |app| async move { app.archive().undo_read_batch(ids).await });
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    let _ = this.update(cx, |this, cx| {
                        this.read_busy = false;
                        if let Some((list, _)) = &this.list {
                            list.update(cx, |list, cx| list.set_read_busy(false, cx));
                        }
                        match result {
                            Ok(()) => {
                                this.announce("읽음 표시를 취소했습니다.", cx);
                                this.refresh_after_reader_write(cx);
                            }
                            Err(error) => {
                                this.context_error = Some(reader::archive_error(&error).into());
                                cx.notify();
                            }
                        }
                    });
                })
                .detach();
                return;
            }
            Some(Undo::ReaderRestore) => {
                let Some((reader, _)) = &self.reader else {
                    return;
                };
                if !reader.read(cx).can_restore() {
                    return;
                }
                reader.update(cx, |reader, cx| reader.set_trashed(false, window, cx));
            }
            Some(Undo::Interest(id, previous)) => {
                let Some((today, _)) = &self.today else {
                    return;
                };
                if today.read(cx).feedback_pending(*id) {
                    return;
                }
                today.update(cx, |today, cx| {
                    today.set_feedback(*id, previous.clone(), window, cx)
                });
            }
            None => return,
        }
        self.set_notice(None);
        cx.notify();
    }

    /// Writes or removes the PATH command when the `cli` switch differs from
    /// the last sync, off the UI thread. A result for a state the switch has
    /// since left is dropped; the next launch syncs again anyway.
    fn sync_cli_command(&mut self, cx: &mut Context<Self>) {
        let on = self.enabled().contains(&rhythm_core::extensions::CLI);
        if self.cli_command_for == Some(on) {
            return;
        }
        self.cli_command_for = Some(on);
        self.cli_command = None;
        cx.spawn(async move |this, cx| {
            let status = cx
                .background_spawn(async move { crate::cli::path_command::sync(on) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.cli_command_for == Some(on) {
                    this.cli_command = Some(status);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn enabled(&self) -> Vec<&'static str> {
        self.snapshot.as_ref().map_or_else(Vec::new, |snapshot| {
            snapshot
                .extensions
                .iter()
                .filter(|extension| extension.enabled)
                .map(|extension| extension.id)
                .collect()
        })
    }

    /// Reads the settings snapshot after making
    /// `change`; a saved setting or extension switch
    /// shows the save notice.
    pub(crate) fn load(&mut self, change: Option<Change>, cx: &mut Context<Self>) {
        self.busy = change.is_some();
        let notice = match &change {
            Some(Change::Save(_)) => Some(settings::SAVED),
            Some(Change::Extension(..)) => Some(settings::EXTENSIONS_SAVED),
            _ => None,
        };
        let read = change.is_none();
        let failed = match &change {
            None => "설정을 불러오지 못했습니다",
            Some(Change::Save(_)) => "설정을 저장하지 못했습니다",
            Some(Change::Extension(..)) => "확장 기능을 바꾸지 못했습니다",
        };
        if change.is_some() {
            self.set_notice(None);
            self.error = None;
        }
        let task = cx.global::<Backend>().run(move |app| async move {
            let snapshot = match change {
                Some(Change::Save(settings)) => app.settings().save(settings).await?,
                Some(Change::Extension(id, enabled)) => {
                    // If the login item cannot be removed, the extension stays on.
                    if settings::clears_login_item(id, enabled) {
                        crate::autostart::change(&app, false).await?;
                    }
                    app.settings().set_extension(id, enabled).await?
                }
                None => app.settings().snapshot().await?,
            };
            Ok((snapshot, app.backup().restore_outcome()))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok((snapshot, restore_outcome)) => {
                        if !cx.has_global::<RestoreAnnouncement>() {
                            cx.set_global(RestoreAnnouncement(restore_outcome));
                        }
                        if let Some(notice) = notice {
                            this.set_notice(Some(notice.into()));
                        }
                        if setup::opens(snapshot.onboarding_completed, this.snapshot.is_none()) {
                            this.setup = Some(Setup::new(cx));
                        }
                        this.snapshot = Some(snapshot);
                        this.error = None;
                        // On first load, the archive counts decide whether a
                        // nonempty Trash page can stay open.
                        if this.page != Page::Trash || this.summary.is_some() {
                            this.leave_unreachable();
                        }
                        this.sync_reader(cx);
                        // The extensions decide the sidebar's sections.
                        this.refresh_context(cx);
                        this.sync_cli_command(cx);
                        for route in this.pending.take() {
                            this.follow(route, cx);
                        }
                        if let Some(target) = this.pending_go.take() {
                            this.go(target, cx);
                        }
                    }
                    Err(error) => {
                        let maintenance = read && reader::is_maintenance(&error);
                        this.error = Some(ShellError {
                            title: failed,
                            message: reader::archive_error(&error).into(),
                            read,
                        });
                        if maintenance {
                            this.retry_after_maintenance(cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether whole-settings saves wait: one is running.
    pub(crate) fn settings_locked(&self) -> bool {
        self.busy
    }
}

/// Where [`MainWindow::apply_focus`] moves focus.
enum PageFocus {
    /// The page column, after a page change.
    Main,
    /// The open settings pane's title.
    PaneTitle,
    /// The 정보 heading, after 업데이트 보기 opens 데이터 및 정보.
    About,
    /// 검색's query field, after ⌘F in the icon column or a query from
    /// the sidebar's field.
    SearchField,
    /// The sidebar's 검색 field, after ⌘F.
    SidebarSearch,
    /// After the reader closed: the element that opened it, else notice
    /// `notice`'s row, else the page's heading.
    Return { opener: a11y::Opener, notice: i64 },
}

/// A settings change [`MainWindow::load`] makes before reading again.
pub(crate) enum Change {
    /// The general settings, saved whole.
    Save(Settings),
    Extension(&'static str, bool),
}
