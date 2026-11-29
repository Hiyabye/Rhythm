//! The main window: a sidebar built from the extension registry and one page
//! at a time. 오늘, the list pages and 캘린더 are ported (#347–#348);
//! 데이터 및 정보 has backup and restore (#345). A clicked notice opens the reader
//! (#346) in place of its page, which keeps its filters and scroll position.

use crate::{
    archive::{self, count, group_scope, organization_label, ArchiveList, ListEvent},
    backend::Backend,
    backup::BackupPane,
    calendar::{Calendar, CalendarEvent},
    clock::ClockFormat,
    icon::{icon, Name},
    motion,
    nav::{self, Page, Pane, Route},
    reader::{NoticeReader, ReaderEvent},
    sidebar::{self, Scoped},
    theme::{self, radius, spacing, text, Palette},
    today::{Today, TodayEvent},
};
use chrono::{Local, Utc};
use gpui_kit::{
    base::Disableable as _,
    component::{spinner::Spinner, switch::Switch, Sizable as _, StyledExt as _},
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::{
    app::Snapshot,
    archive::model::{ArchiveSummary, SourceGroup, SourceInfo, SyncStatus},
    extensions,
    shell::Event,
    storage::{
        cybercampus::{CybercampusCourse, CybercampusTask},
        feed::FeedStatus,
        proactive::ProactiveSettings,
    },
};
use std::{sync::Arc, time::Duration};

/// The open main window, if any. GPUI keeps no per-window hide, so a closed
/// window is gone and [`show_main`] opens a new one.
struct MainWindowRef {
    window: AnyWindowHandle,
    view: WeakEntity<MainWindow>,
}

impl Global for MainWindowRef {}

/// The page the main window showed when it closed to the background. GPUI
/// keeps no hidden windows, so the next one opens on it instead.
struct LastPage(Page);

impl Global for LastPage {}

/// A notification click that arrived with no main window open. Core asks
/// for the window too, but the click event can come first, so the window
/// that opens next takes it.
struct PendingRoute(Route);

impl Global for PendingRoute {}

/// Core's one-shot copies of the clicks are read once per launch, by the
/// first main window.
struct ActivationsRead;

impl Global for ActivationsRead {}

/// Focuses the main window, opening it if it was closed.
pub(crate) fn show_main(cx: &mut App) {
    open_main(true, cx);
}

/// Opens the main window without taking focus, for a visible login launch.
pub(crate) fn reveal_main(cx: &mut App) {
    open_main(false, cx);
}

fn open_main(focus: bool, cx: &mut App) {
    // A Dock click after a refused open finds no core app to show.
    if !cx.has_global::<Backend>() {
        return;
    }
    let open = cx
        .try_global::<MainWindowRef>()
        .filter(|main| main.view.upgrade().is_some())
        .map(|main| main.window);
    if let Some(window) = open {
        if !focus {
            return;
        }
        if window
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            cx.activate(true);
            return;
        }
    }
    let bounds = Bounds::centered(None, size(px(1180.), px(800.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(640.), px(540.))),
        titlebar: Some(TitlebarOptions {
            title: Some("Rhythm".into()),
            ..Default::default()
        }),
        focus,
        ..Default::default()
    };
    let page = cx
        .has_global::<LastPage>()
        .then(|| cx.remove_global::<LastPage>().0);
    match gpui_kit::open_window(options, cx, |window, cx| {
        window.on_window_should_close(cx, should_close);
        cx.new(|cx| MainWindow::new(page.unwrap_or(Page::Today), window, cx))
    }) {
        Ok((window, view)) => cx.set_global(MainWindowRef {
            window,
            view: view.downgrade(),
        }),
        Err(error) => eprintln!("메인 창을 열지 못했습니다: {error:#}"),
    }
    if focus {
        cx.activate(true);
    }
}

/// The main window's close button (and Alt+F4 on Windows). With 창을 닫아도
/// 계속 실행 on and a tray to come back from, only the window closes;
/// otherwise closing it quits, as in the Tauri app.
fn should_close(_: &mut Window, cx: &mut App) -> bool {
    let background = crate::lifecycle::tray_available(cx)
        && cx
            .try_global::<Backend>()
            .is_some_and(|backend| backend.app.settings().lifecycle().close_to_background);
    if background {
        let page = cx
            .try_global::<MainWindowRef>()
            .and_then(|main| main.view.upgrade())
            .map(|view| view.read(cx).page);
        if let Some(page) = page {
            cx.set_global(LastPage(page));
        }
    } else {
        // Not from inside the platform's close callback.
        cx.defer(|cx| cx.quit());
    }
    true
}

/// 윈도우 닫기 in the app menu. GPUI can only remove a window, which skips
/// its close callback, so this makes the same decision.
pub(crate) fn close(window: &mut Window, cx: &mut App) {
    // After a refused open the only window is the startup one, which quits.
    if !cx.has_global::<Backend>() {
        crate::startup::refused();
    }
    let main = cx
        .try_global::<MainWindowRef>()
        .is_some_and(|main| main.window == window.window_handle());
    if !main || should_close(window, cx) {
        window.remove_window();
    }
}

/// Applies a core event to the app and the open main window.
pub(crate) fn apply_event(event: Event, cx: &mut App) {
    if let Event::ThemeChanged(setting) = &event {
        theme::set(setting.clone(), cx);
    }
    let view = cx
        .try_global::<MainWindowRef>()
        .and_then(|main| main.view.upgrade());
    if let Some(route) = Route::of(&event) {
        match view {
            Some(view) => view.update(cx, |this, cx| this.follow(route, cx)),
            None => cx.set_global(PendingRoute(route)),
        }
        return;
    }
    let Some(view) = view else {
        return;
    };
    view.update(cx, |this, cx| {
        let Some(snapshot) = this.snapshot.as_mut() else {
            return;
        };
        match event {
            Event::ThemeChanged(theme) => snapshot.settings.theme = theme,
            Event::ClockFormatChanged(format) => {
                snapshot.settings.clock_format = format;
                this.sync_reader(cx);
            }
            // Routed above, or not a day or room at all.
            Event::NoticeClicked(_) | Event::ReminderClicked(_) | Event::StudiumClicked(_) => {
                return
            }
        }
        cx.notify();
    });
}

pub(crate) struct MainWindow {
    page: Page,
    snapshot: Option<Snapshot>,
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
    /// The last poll of the Cybercampus job and the notice feed.
    sync: Option<SyncStatus>,
    feed: Option<FeedStatus>,
    /// What 받은 소식 is scoped to: "", a board or a `group:` scope, and a
    /// category (a Cybercampus course), set by a sidebar entry or the list.
    scope: String,
    scope_category: String,
    /// Drops sidebar reads that a newer one replaced.
    context_generation: u64,
    error: Option<SharedString>,
    /// The stored background switches.
    lifecycle: ProactiveSettings,
    /// Whether the OS starts this build at login; `None` when it cannot be
    /// read, which is never replaced by the stored preference.
    autostart: Option<bool>,
    /// A settings change is running.
    busy: bool,
    /// A click that arrived before the snapshot, routed once it loads.
    pending: Option<Route>,
    /// The notice, day or room of the click that opened this page, for the
    /// page to open (#346–#349); cleared when the user changes page.
    route: Option<Route>,
    backup: Entity<BackupPane>,
    calendar: Entity<Calendar>,
    _calendar_subscription: Subscription,
    /// The open notice, shown in place of its page until it is closed or
    /// the page changes.
    reader: Option<(Entity<NoticeReader>, Subscription)>,
    /// The list page under the reader, made when a list page first renders.
    list: Option<(Entity<ArchiveList>, Subscription)>,
    /// 오늘, kept under the reader as long as it is the current page.
    today: Option<(Entity<Today>, [Subscription; 2])>,
    /// Where the page was scrolled when a row opened the reader.
    page_offset: Option<Point<Pixels>>,
    scroll: ScrollHandle,
    _appearance: Subscription,
    _activation: Subscription,
    _poll: Task<()>,
}

impl MainWindow {
    fn new(page: Page, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Neither follows the OS on its own.
        let appearance = cx.observe_window_appearance(window, |_, _, cx| theme::refresh(cx));
        let activation = cx.observe_window_activation(window, |_, window, cx| {
            if window.is_window_active() {
                motion::follow_os(cx);
            }
        });
        let scroll = ScrollHandle::new();
        let calendar = cx.new(|cx| Calendar::new(scroll.clone(), cx));
        let calendar_subscription = cx.subscribe(&calendar, |this, _, event, cx| match event {
            CalendarEvent::Open(id) => this.open_row(*id, cx),
            CalendarEvent::Tasks => this.navigate(Page::Tasks, String::new(), String::new(), cx),
        });
        let mut this = Self {
            page,
            snapshot: None,
            summary: None,
            sources: Arc::default(),
            groups: Vec::new(),
            courses: Vec::new(),
            tasks: Arc::default(),
            sync: None,
            feed: None,
            scope: String::new(),
            scope_category: String::new(),
            context_generation: 0,
            error: None,
            lifecycle: ProactiveSettings::default(),
            autostart: None,
            busy: false,
            pending: cx
                .has_global::<PendingRoute>()
                .then(|| cx.remove_global::<PendingRoute>().0),
            route: None,
            backup: cx.new(BackupPane::new),
            calendar,
            _calendar_subscription: calendar_subscription,
            reader: None,
            list: None,
            today: None,
            page_offset: None,
            scroll,
            _appearance: appearance,
            _activation: activation,
            _poll: cx.spawn(async move |this, cx| Self::poll(this, cx).await),
        };
        this.load(None, cx);
        if !cx.has_global::<ActivationsRead>() {
            cx.set_global(ActivationsRead);
            this.read_activations(cx);
        }
        this
    }

    /// Opens the page of a clicked notification, as long as its extension
    /// is on; before the snapshot has loaded it waits for it.
    fn follow(&mut self, route: Route, cx: &mut Context<Self>) {
        if self.snapshot.is_none() {
            self.pending = Some(route);
            return;
        }
        if let Route::Notice(activation) = &route {
            // The notice opens even when 받은 소식 cannot (a Cybercampus
            // notice with the feed's extension off): the page under the
            // reader falls back to 오늘, as in the Tauri app.
            self.page = if self.reachable(Page::Inbox) {
                Page::Inbox
            } else {
                Page::Today
            };
            self.open_reader(activation.document_id, Some(activation.revision_id), cx);
            self.route = Some(route);
            cx.notify();
            return;
        }
        if let Some(page) = route.arrive(&self.enabled(), self.trashed()) {
            if let Route::Day(day) = &route {
                self.navigate(page, String::new(), String::new(), cx);
                self.calendar
                    .update(cx, |calendar, cx| calendar.show_day(day, cx));
                self.scroll.set_offset(Point::default());
            } else {
                self.page = page;
                self.reader = None;
            }
            self.route = Some(route);
            cx.notify();
        }
    }

    /// Opens a notice (a revision of it, or the latest) in the reader.
    fn open_reader(&mut self, id: i64, revision: Option<i64>, cx: &mut Context<Self>) {
        let enabled = self.enabled();
        let clock = self.clock();
        let reader = cx.new(|cx| NoticeReader::new(id, revision, enabled, clock, cx));
        let subscription = cx.subscribe(&reader, |this, _, event, cx| match event {
            ReaderEvent::Close => {
                this.reader = None;
                this.route = None;
                // Back where the row was; a reader opened by a notification
                // starts its page at the top.
                this.scroll
                    .set_offset(this.page_offset.take().unwrap_or_default());
                this.refresh_context(cx);
                this.refresh_list(cx);
                this.calendar.update(cx, |calendar, cx| calendar.reload(cx));
                cx.notify();
            }
            // The sidebar and the page under the reader follow its writes.
            ReaderEvent::Changed => {
                this.refresh_context(cx);
                this.refresh_list(cx);
                this.calendar.update(cx, |calendar, cx| calendar.reload(cx));
            }
            ReaderEvent::Open(id) => {
                this.route = None;
                this.open_reader(*id, None, cx);
                cx.notify();
            }
            ReaderEvent::Calendar(prefill) => {
                if this.reachable(Page::Calendar) {
                    this.navigate(Page::Calendar, String::new(), String::new(), cx);
                    this.scroll.set_offset(Point::default());
                    this.calendar
                        .update(cx, |calendar, cx| calendar.prefill(prefill.clone(), cx));
                }
            }
        });
        self.reader = Some((reader, subscription));
        // A notice starts at its top, as in the WebView.
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    fn refresh_list(&mut self, cx: &mut Context<Self>) {
        if let Some((list, _)) = &self.list {
            list.update(cx, |list, cx| list.refresh(cx));
        }
    }

    /// Makes the list of a list page, or drops it on another page.
    fn sync_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !archive::lists(self.page) {
            self.list = None;
            return;
        }
        if self
            .list
            .as_ref()
            .is_some_and(|(list, _)| list.read(cx).page() == self.page)
        {
            return;
        }
        let (page, enabled, clock) = (self.page, self.enabled(), self.clock());
        let (scope, category) = (self.scope.clone(), self.scope_category.clone());
        let list = cx.new(|cx| ArchiveList::new(page, scope, category, enabled, clock, window, cx));
        let feed = self.feed.clone();
        list.update(cx, |list, cx| list.set_feed(feed, cx));
        let subscription = cx.subscribe(&list, |this, _, event, cx| match event {
            ListEvent::Open(id) => {
                this.open_row(*id, cx);
            }
            ListEvent::Changed => this.refresh_context(cx),
            ListEvent::Paged => this.scroll.set_offset(point(px(0.), px(0.))),
            ListEvent::Settings(pane) => {
                this.navigate(Page::Settings(*pane), String::new(), String::new(), cx)
            }
            ListEvent::Scope(scope, category) => {
                this.scope = scope.clone();
                this.scope_category = category.clone();
                cx.notify();
            }
        });
        self.list = Some((list, subscription));
    }

    fn sync_today(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Today || self.snapshot.is_none() {
            self.today = None;
            return;
        }
        let (today, _) = self.today.get_or_insert_with(|| {
            let today = cx.new(|_| Today::default());
            let subscription = cx.subscribe(&today, |this, _, event, cx| match event {
                TodayEvent::Open(id) => this.open_row(*id, cx),
                TodayEvent::Tasks => this.navigate(Page::Tasks, String::new(), String::new(), cx),
                TodayEvent::CalendarDay(day) => {
                    if this.reachable(Page::Calendar) {
                        this.navigate(Page::Calendar, String::new(), String::new(), cx);
                        this.calendar
                            .update(cx, |calendar, cx| calendar.show_day(day, cx));
                        this.scroll.set_offset(Point::default());
                    }
                }
                TodayEvent::Settings(pane) => {
                    this.navigate(Page::Settings(*pane), String::new(), String::new(), cx);
                }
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
        let tasks = self
            .show_tasks(enabled.contains(&extensions::CYBERCAMPUS))
            .then(|| self.tasks.clone());
        today.update(cx, |today, cx| {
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

    fn open_row(&mut self, id: i64, cx: &mut Context<Self>) {
        self.page_offset = Some(self.scroll.offset());
        self.route = None;
        self.open_reader(id, None, cx);
        cx.notify();
    }

    /// Opens a page from the sidebar, optionally scoped to a board, group or
    /// course; it starts with no filters.
    fn navigate(&mut self, page: Page, scope: String, category: String, cx: &mut Context<Self>) {
        self.page = page;
        self.scope = scope;
        self.scope_category = category;
        self.route = None;
        self.reader = None;
        self.list = None;
        self.page_offset = None;
        self.refresh_context(cx);
        cx.notify();
    }

    fn trashed(&self) -> u64 {
        self.summary.as_ref().map_or(0, |summary| summary.trashed)
    }

    /// Whether `page` can stay open: its extension is on (or 휴지통 still
    /// holds notices), or 받은 소식 is scoped to a subscribed board, which
    /// keeps it for Cybercampus alone.
    fn reachable(&self, page: Page) -> bool {
        nav::shown(page, &self.enabled(), self.trashed())
            || (page == Page::Inbox && sidebar::keeps_inbox(&self.scope, &self.sources))
    }

    /// Leaves a page whose extension was turned off or an emptied 휴지통.
    fn leave_unreachable(&mut self) {
        if !self.reachable(self.page) {
            self.page = Page::Today;
            self.scope.clear();
            self.scope_category.clear();
            self.reader = None;
        }
    }

    fn show_tasks(&self, cybercampus: bool) -> bool {
        cybercampus
            && self
                .sources
                .iter()
                .any(|source| source.subscribed && sidebar::is_cybercampus(source))
    }

    /// Rereads the sidebar, header and Today; an emptied 휴지통 or
    /// a board no longer subscribed leaves its page.
    fn refresh_context(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Today {
            if let Some((today, _)) = &self.today {
                today.update(cx, |today, cx| today.refresh(cx));
            }
        }
        self.context_generation += 1;
        let generation = self.context_generation;
        let enabled = self.enabled();
        let cybercampus = enabled.contains(&extensions::CYBERCAMPUS);
        let notices = enabled.contains(&extensions::NOTICES);
        let task = cx.global::<Backend>().run(move |app| async move {
            let summary = app.archive().summary().await?;
            let sources = app.archive().sources().await?;
            let groups = app.archive().source_groups().await?;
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
            Ok((summary, sources, groups, courses, tasks, feed))
        });
        cx.spawn(async move |this, cx| {
            let Ok((summary, sources, groups, courses, tasks, feed)) = task.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if generation != this.context_generation {
                    return;
                }
                this.summary = Some(summary);
                this.sources = sources.into();
                this.groups = groups;
                this.courses = courses;
                let (tasks, error) = match tasks {
                    Ok(tasks) => (tasks, None),
                    Err(error) => (Vec::new(), Some(error)),
                };
                this.tasks = tasks.into();
                let calendar_tasks = this.show_tasks(cybercampus);
                this.calendar.update(cx, |calendar, cx| {
                    if calendar_tasks {
                        calendar.set_tasks(this.tasks.clone(), error.as_deref(), cx);
                    } else {
                        calendar.set_tasks(Arc::default(), None, cx);
                    }
                });
                this.set_feed(feed, cx);
                this.leave_unreachable();
                cx.notify();
            });
        })
        .detach();
    }

    fn set_feed(&mut self, feed: Option<FeedStatus>, cx: &mut Context<Self>) {
        self.feed = feed;
        if let Some((list, _)) = &self.list {
            let feed = self.feed.clone();
            list.update(cx, |list, cx| list.set_feed(feed, cx));
        }
    }

    /// Every two seconds: the Cybercampus job and the notice feed. The sync
    /// line follows them, and a finished job or sync rereads the sidebar and
    /// the list.
    async fn poll(this: WeakEntity<Self>, cx: &mut AsyncApp) {
        loop {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let Ok(task) = this.update(cx, |this, cx| {
                if this.page == Page::Calendar {
                    this.calendar.update(cx, |calendar, cx| calendar.tick(cx));
                }
                if this.reader.is_none() {
                    if let Some((today, _)) = &this.today {
                        today.update(cx, |today, cx| today.tick(cx));
                    }
                }
                let notices = this.enabled().contains(&extensions::NOTICES);
                cx.global::<Backend>().run(move |app| async move {
                    let job = app.archive().status().await?;
                    let feed = match notices {
                        true => app.feed().status().await.ok(),
                        false => None,
                    };
                    Ok((job, feed))
                })
            }) else {
                return;
            };
            let Ok((job, feed)) = task.await else {
                continue;
            };
            if this
                .update(cx, |this, cx| this.polled(job, feed, cx))
                .is_err()
            {
                return;
            }
        }
    }

    fn polled(&mut self, job: SyncStatus, feed: Option<FeedStatus>, cx: &mut Context<Self>) {
        let finished = (self.sync.as_ref().is_some_and(|sync| sync.running) && !job.running)
            || (self.feed.as_ref().is_some_and(|feed| feed.running)
                && feed.as_ref().is_some_and(|feed| !feed.running));
        let shown = self.sync_line();
        self.sync = Some(job);
        self.set_feed(feed, cx);
        if finished {
            self.refresh_context(cx);
            self.refresh_list(cx);
            self.calendar.update(cx, |calendar, cx| calendar.reload(cx));
        }
        // Each poll would otherwise redraw the whole window.
        if self.sync_line() != shown {
            cx.notify();
        }
    }

    /// The sidebar's status line: what the job is doing, else the last
    /// check of the subscribed boards (`true` while a job runs).
    fn sync_line(&self) -> Option<(bool, String)> {
        if let Some(sync) = self.sync.as_ref().filter(|sync| sync.running) {
            let detail = match sync.active.as_slice() {
                [one] if one.page > 0 => format!(" · {}쪽", one.page),
                [_, _, ..] => format!(" · 게시판 {}개", sync.active.len()),
                _ => String::new(),
            };
            return Some((true, format!("{}{detail}", sync.message)));
        }
        let feed_checked = self
            .feed
            .as_ref()
            .filter(|_| self.enabled().contains(&extensions::NOTICES))
            .and_then(|feed| feed.checked_at.as_deref());
        if let Some(checked) = sidebar::last_checked(&self.sources, feed_checked) {
            let label = sidebar::checked_label(checked, &Local::now(), self.clock());
            return Some((false, format!("마지막 확인 {label}")));
        }
        sidebar::boards(&self.sources)
            .next()
            .map(|_| (false, "아직 가져온 적 없음".to_owned()))
    }

    fn clock(&self) -> ClockFormat {
        self.snapshot
            .as_ref()
            .map_or(ClockFormat::Twelve, |snapshot| {
                ClockFormat::from_setting(&snapshot.settings.clock_format)
            })
    }

    /// Hands the reader the extension switches and clock setting.
    fn sync_reader(&mut self, cx: &mut Context<Self>) {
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

    /// Core's copies of a click that came before this app subscribed to its
    /// events, as the Tauri app reads them when its window mounts. A copy of
    /// a click already routed only opens the same page again.
    fn read_activations(&mut self, cx: &mut Context<Self>) {
        let task = cx.global::<Backend>().run(|app| async move {
            // Each is refused while its extension is off, which means no click.
            let notice = app
                .proactive()
                .snapshot()
                .await
                .ok()
                .and_then(|snapshot| snapshot.pending_activation)
                .map(Event::NoticeClicked);
            let day = app
                .calendar()
                .reminder_activation()
                .await
                .ok()
                .flatten()
                .map(Event::ReminderClicked);
            let room = app
                .studium()
                .notification_activation()
                .await
                .ok()
                .flatten()
                .map(Event::StudiumClicked);
            Ok([notice, day, room])
        });
        cx.spawn(async move |this, cx| {
            let Ok(clicks) = task.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                for route in clicks.iter().flatten().filter_map(Route::of) {
                    this.follow(route, cx);
                }
            });
        })
        .detach();
    }

    fn enabled(&self) -> Vec<&'static str> {
        self.snapshot.as_ref().map_or_else(Vec::new, |snapshot| {
            snapshot
                .extensions
                .iter()
                .filter(|extension| extension.enabled)
                .map(|extension| extension.id)
                .collect()
        })
    }

    /// Reads the settings snapshot, the archive counts and the background
    /// switch, after making `change`.
    fn load(&mut self, change: Option<Change>, cx: &mut Context<Self>) {
        self.busy = change.is_some();
        let task = cx.global::<Backend>().run(move |app| async move {
            let snapshot = match change {
                Some(Change::Extension(id, enabled)) => {
                    app.settings().set_extension(id, enabled).await?
                }
                Some(Change::CloseToBackground(enabled)) => {
                    app.settings().set_close_to_background(enabled).await?;
                    app.settings().snapshot().await?
                }
                Some(Change::StartHidden(enabled)) => {
                    app.settings().set_start_hidden(enabled).await?;
                    app.settings().snapshot().await?
                }
                Some(Change::LaunchAtLogin(enabled)) => {
                    crate::autostart::change(&app, enabled).await?;
                    app.settings().snapshot().await?
                }
                None => app.settings().snapshot().await?,
            };
            let summary = app.archive().summary().await?;
            let lifecycle = app.settings().proactive().await?;
            let autostart = crate::autostart::status().ok();
            Ok((snapshot, summary, lifecycle, autostart))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok((snapshot, summary, lifecycle, autostart)) => {
                        this.snapshot = Some(snapshot);
                        this.summary = Some(summary);
                        this.lifecycle = lifecycle;
                        this.autostart = autostart;
                        this.error = None;
                        this.leave_unreachable();
                        this.sync_reader(cx);
                        // The extensions decide the sidebar's sections.
                        this.refresh_context(cx);
                        if let Some(route) = this.pending.take() {
                            this.follow(route, cx);
                        }
                    }
                    Err(error) => this.error = Some(error.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn nav_item(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        target: Page,
        active: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = theme::palette(cx);
        // `source-item` in DESIGN.md.
        div()
            .id(id)
            .h(px(30.))
            .px(px(10.))
            .flex()
            .items_center()
            .rounded(radius::ROW)
            .cursor_pointer()
            .when(active, |item| item.bg(palette.soft))
            .when(!active, |item| item.hover(|item| item.bg(palette.hover)))
            .child(label)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.navigate(target, String::new(), String::new(), cx)
            }))
    }

    /// One sidebar entry (`.source-item`): a page with its icon, or a board,
    /// group feed or course with its family swatch (`.board`), and its count.
    #[allow(clippy::too_many_arguments)]
    fn source_item(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        lead: Lead,
        badge: Option<u64>,
        active: bool,
        target: (Page, String, String),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let palette = theme::palette(cx);
        let board = matches!(lead, Lead::Swatch(_));
        div()
            .id(id)
            .min_h(px(30.))
            .h_flex()
            .items_center()
            .gap(px(9.))
            .py(px(5.))
            .pl(px(if board { 20. } else { 10. }))
            .pr(px(10.))
            .rounded(radius::ROW)
            .cursor_pointer()
            .text_size(px(13.))
            .when(active, |item| {
                item.bg(palette.soft).font_weight(crate::fonts::weight(600))
            })
            .when(!active, |item| item.hover(|item| item.bg(palette.hover)))
            .map(|item| match lead {
                Lead::Icon(name) => item.child(
                    icon(name)
                        .size(px(17.))
                        .flex_shrink_0()
                        .text_color(palette.accent),
                ),
                Lead::Swatch(color) => item.child(
                    div()
                        .mx(px(4.))
                        .size(px(8.))
                        .flex_shrink_0()
                        .rounded(px(2.))
                        .bg(color),
                ),
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(label.into()),
            )
            .when_some(badge, |item, value| {
                item.child(
                    div()
                        .text_size(px(12.))
                        .text_color(palette.secondary)
                        .child(count(value)),
                )
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let (page, scope, category) = target.clone();
                this.navigate(page, scope, category, cx)
            }))
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.enabled();
        let palette = theme::palette(cx);
        let open_tasks = {
            let now = Utc::now();
            self.tasks
                .iter()
                .filter(|task| sidebar::open_task(task, now))
                .count() as u64
        };
        let mut entries: Vec<AnyElement> = nav::primary(&enabled, self.trashed())
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                self.source_item(
                    ("nav", index),
                    item.label,
                    Lead::Icon(page_icon(item.id)),
                    sidebar::nav_count(item.id, self.summary.as_ref(), open_tasks),
                    self.page == item.id && self.scope.is_empty(),
                    (item.id, String::new(), String::new()),
                    cx,
                )
                .into_any_element()
            })
            .collect();
        entries.extend(self.board_entries(&enabled, palette, cx));
        let settings = matches!(self.page, Page::Settings(_));
        div()
            .v_flex()
            .w(spacing::SIDEBAR)
            .h_full()
            .flex_shrink_0()
            .p_2()
            .border_r_1()
            .border_color(palette.line)
            .bg(palette.sidebar)
            .child(
                div()
                    .id("sidebar-entries")
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(1.))
                    .overflow_y_scroll()
                    .children(entries),
            )
            .child(
                // `.sidebar-bottom`
                div()
                    .v_flex()
                    .pt(px(14.))
                    .gap(px(4.))
                    .when_some(self.sync_line(), |this, (running, line)| {
                        // `.sync-line`
                        this.child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .min_h(px(18.))
                                .px(px(10.))
                                .text_size(px(11.))
                                .text_color(palette.secondary)
                                .when(running, |this| this.child(Spinner::new().xsmall()))
                                .child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .child(line),
                                ),
                        )
                    })
                    .child(self.source_item(
                        "nav-settings",
                        "설정",
                        Lead::Icon(Name::Settings),
                        None,
                        settings,
                        (
                            Page::Settings(Pane::Extensions),
                            String::new(),
                            String::new(),
                        ),
                        cx,
                    )),
            )
    }

    /// Each enabled source extension's section (`sidebarGroups` in
    /// `App.svelte`): its group feeds, then the other boards under their
    /// organization, Cybercampus as its courses once they are known.
    fn board_entries(
        &self,
        enabled: &[&str],
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let courses: Vec<&str> = self
            .courses
            .iter()
            .map(|course| course.name.as_str())
            .collect();
        let scoped = Scoped::of(
            self.page,
            &self.scope,
            &self.scope_category,
            &self.sources,
            &self.groups,
            &courses,
        );
        let mut entries = Vec::new();
        for section in sidebar::sections(enabled, &self.sources, &self.groups) {
            let name = self
                .snapshot
                .iter()
                .flat_map(|snapshot| &snapshot.extensions)
                .find(|extension| extension.id == section.extension)
                .map_or(section.extension, |extension| extension.display_name);
            // `.source-group-heading`
            entries.push(
                div()
                    .mt(px(18.))
                    .mb(px(4.))
                    .mx(px(10.))
                    .text_size(px(11.))
                    .font_weight(crate::fonts::weight(600))
                    .text_color(palette.secondary)
                    .child(name)
                    .into_any_element(),
            );
            for feed in &section.feeds {
                entries.push(
                    self.source_item(
                        SharedString::from(format!("feed-{}", feed.group.id)),
                        feed.group.name.clone(),
                        Lead::Swatch(palette.family_color(feed.family)),
                        (feed.unread > 0).then_some(feed.unread),
                        scoped.feed() == Some(feed.group.id.as_str()),
                        (Page::Inbox, group_scope(&feed.group.id), String::new()),
                        cx,
                    )
                    .into_any_element(),
                );
            }
            for (organization, boards) in &section.organizations {
                // An organization named like its section (사이버캠퍼스) would
                // only repeat the heading.
                if *organization != name {
                    // `.board-organization`
                    entries.push(
                        div()
                            .pt(px(6.))
                            .pb(px(1.))
                            .pl(px(20.))
                            .pr(px(10.))
                            .text_size(px(11.))
                            .text_color(palette.muted)
                            .child(organization.to_string())
                            .into_any_element(),
                    );
                }
                for board in boards {
                    let swatch = palette.family_color(&board.definition.family);
                    if sidebar::is_cybercampus(board) && !self.courses.is_empty() {
                        // Cybercampus is one board; each course is its own
                        // feed (its notices' category).
                        for course in &self.courses {
                            entries.push(
                                self.source_item(
                                    SharedString::from(format!("course-{}", course.course_key)),
                                    course.name.clone(),
                                    Lead::Swatch(swatch),
                                    (course.unread > 0).then_some(course.unread),
                                    scoped.course == Some(course.name.as_str()),
                                    (
                                        Page::Inbox,
                                        board.definition.id.clone(),
                                        course.name.clone(),
                                    ),
                                    cx,
                                )
                                .into_any_element(),
                            );
                        }
                        continue;
                    }
                    entries.push(
                        self.source_item(
                            SharedString::from(format!("board-{}", board.definition.id)),
                            board.definition.name.clone(),
                            Lead::Swatch(swatch),
                            (board.unread > 0).then_some(board.unread),
                            self.page == Page::Inbox && self.scope == board.definition.id,
                            (Page::Inbox, board.definition.id.clone(), String::new()),
                            cx,
                        )
                        .into_any_element(),
                    );
                }
            }
            if section.feeds.is_empty() && section.organizations.is_empty() {
                let pane = section.pane;
                entries.push(
                    div()
                        .id(SharedString::from(format!(
                            "no-boards-{}",
                            section.extension
                        )))
                        .min_h(px(30.))
                        .h_flex()
                        .items_center()
                        .px(px(10.))
                        .rounded(radius::ROW)
                        .cursor_pointer()
                        .text_size(px(12.))
                        .text_color(palette.secondary)
                        .hover(|item| item.bg(palette.hover))
                        .child("구독한 게시판 없음 · 설정")
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.navigate(Page::Settings(pane), String::new(), String::new(), cx)
                        }))
                        .into_any_element(),
                );
            }
        }
        entries
    }

    /// The page title, and below it the scope of 받은 소식 or 오늘's date and
    /// counts (`.page-header`).
    fn header(&self, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let courses: Vec<&str> = self
            .courses
            .iter()
            .map(|course| course.name.as_str())
            .collect();
        let scoped = Scoped::of(
            self.page,
            &self.scope,
            &self.scope_category,
            &self.sources,
            &self.groups,
            &courses,
        );
        let title = scoped
            .course
            .or(scoped.group.map(|group| group.name.as_str()))
            .or(scoped.board.map(|board| board.definition.name.as_str()))
            .unwrap_or_else(|| nav::heading(self.page))
            .to_owned();
        let subtitle = if let Some(group) = scoped.group {
            let boards = sidebar::boards(&self.sources)
                .filter(|board| board.definition.group.as_deref() == Some(group.id.as_str()))
                .count();
            Some(format!("게시판 {boards}개 · 받은 소식"))
        } else if let Some(board) = scoped.board {
            Some(format!(
                "{} · 받은 소식",
                organization_label(&board.definition.organization)
            ))
        } else if self.page == Page::Today {
            let mut line = sidebar::header_date(Local::now().naive_local());
            if let Some(summary) = &self.summary {
                line.push_str(&format!(" · 읽지 않은 공지 {}", count(summary.unread)));
                if summary.new_since_sync > 0 {
                    line.push_str(&format!(
                        " · 최근 동기화로 새 공지 {}",
                        count(summary.new_since_sync)
                    ));
                }
            }
            Some(line)
        } else {
            None
        };
        div()
            .v_flex()
            .child(text::DISPLAY.apply(div()).child(title))
            .when_some(subtitle, |this, subtitle| {
                this.child(
                    div()
                        .mt(px(3.))
                        .text_size(px(13.))
                        .text_color(palette.secondary)
                        .child(subtitle),
                )
            })
    }

    fn settings(&self, current: Pane, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.enabled();
        let panes: Vec<_> = nav::panes(&enabled)
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                self.nav_item(
                    ("pane", index),
                    item.label,
                    Page::Settings(item.id),
                    item.id == current,
                    cx,
                )
            })
            .collect();
        let body = match current {
            Pane::Extensions => self.extensions(cx).into_any_element(),
            Pane::Notifications => self.background(cx).into_any_element(),
            Pane::Data => self.backup.clone().into_any_element(),
            _ => placeholder(cx).into_any_element(),
        };
        div()
            .h_flex()
            .items_start()
            .gap_6()
            .child(
                div()
                    .v_flex()
                    .w(spacing::SETTINGS_NAV)
                    .flex_shrink_0()
                    .gap_0p5()
                    .children(panes),
            )
            .child(div().v_flex().flex_1().child(body))
    }

    /// The on/off list, enough to drive the sidebar until the real pane (#351).
    fn extensions(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<_> = self
            .snapshot
            .iter()
            .flat_map(|snapshot| &snapshot.extensions)
            .map(|extension| {
                let id = extension.id;
                switch_row(
                    extension.display_name,
                    extension.description,
                    Switch::new(id)
                        .checked(extension.enabled)
                        .disabled(self.busy || !extension.available)
                        .accessibility_label(extension.display_name)
                        .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                            this.load(Some(Change::Extension(id, *checked)), cx);
                            cx.notify();
                        })),
                    cx,
                )
            })
            .collect();
        div().v_flex().max_w(spacing::SETTINGS_PANE).children(rows)
    }

    /// The background switches of 알림·백그라운드, where the Tauri app keeps
    /// them, until the real pane (#351).
    fn background(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tray = crate::lifecycle::tray_available(cx);
        let tray_name = if cfg!(windows) {
            "알림 영역 아이콘"
        } else {
            "메뉴 막대 아이콘"
        };
        let close_detail = if tray {
            format!("창만 숨깁니다. {tray_name}에서 다시 열 수 있습니다.")
        } else {
            format!("{tray_name}을 사용할 수 없어 켤 수 없습니다.")
        };
        let login_detail = match self.autostart {
            None => "운영체제의 등록 상태를 확인할 수 없습니다.",
            Some(actual) if actual != self.lifecycle.launch_at_login => {
                "저장된 설정과 운영체제의 등록 상태가 다릅니다."
            }
            Some(_) => "로그인하면 Rhythm을 엽니다.",
        };
        let rows = [
            switch_row(
                "창을 닫아도 계속 실행",
                close_detail,
                Switch::new("close-to-background")
                    .checked(self.lifecycle.close_to_background)
                    .disabled(self.busy || !tray)
                    .accessibility_label("창을 닫아도 백그라운드에서 실행")
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.load(Some(Change::CloseToBackground(*checked)), cx);
                        cx.notify();
                    })),
                cx,
            )
            .into_any_element(),
            // The OS state, not the stored preference, is what the switch shows.
            switch_row(
                "로그인 시 자동 시작",
                login_detail,
                Switch::new("launch-at-login")
                    .checked(self.autostart == Some(true))
                    .disabled(self.busy || self.autostart.is_none())
                    .accessibility_label("로그인 시 자동 시작")
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.load(Some(Change::LaunchAtLogin(*checked)), cx);
                        cx.notify();
                    })),
                cx,
            )
            .into_any_element(),
            switch_row(
                "로그인 후 창 숨기기",
                "로그인으로 실행될 때만 창을 숨깁니다.",
                Switch::new("start-hidden")
                    .checked(self.lifecycle.start_hidden)
                    .disabled(self.busy || self.autostart != Some(true))
                    .accessibility_label("로그인 후 창 숨기기")
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.load(Some(Change::StartHidden(*checked)), cx);
                        cx.notify();
                    })),
                cx,
            )
            .into_any_element(),
        ];
        div().v_flex().max_w(spacing::SETTINGS_PANE).children(rows)
    }
}

/// What leads a sidebar entry: a page's icon or a board's family swatch.
#[derive(Clone, Copy)]
enum Lead {
    Icon(Name),
    Swatch(Rgba),
}

fn page_icon(page: Page) -> Name {
    match page {
        Page::Today => Name::Today,
        Page::Inbox => Name::Inbox,
        Page::Search => Name::Search,
        Page::Bookmark => Name::Bookmark,
        Page::Opportunities => Name::Opportunities,
        Page::Tasks => Name::Tasks,
        Page::Calendar => Name::Calendar,
        Page::Studium => Name::Boards,
        Page::Meals => Name::Meals,
        Page::Trash => Name::Trash,
        Page::Settings(_) => Name::Settings,
    }
}

/// A settings change [`MainWindow::load`] makes before reading again.
#[derive(Clone, Copy)]
enum Change {
    Extension(&'static str, bool),
    CloseToBackground(bool),
    StartHidden(bool),
    LaunchAtLogin(bool),
}

/// A titled settings row with its explanation and switch.
fn switch_row(
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    switch: Switch,
    cx: &App,
) -> impl IntoElement {
    let palette = theme::palette(cx);
    div()
        .h_flex()
        .justify_between()
        .gap_4()
        .py_2()
        .border_b_1()
        .border_color(palette.line)
        .child(
            div()
                .v_flex()
                .gap_0p5()
                .child(text::TITLE.apply(div()).child(title.into()))
                .child(
                    text::META
                        .apply(div())
                        .text_color(palette.secondary)
                        .child(detail.into()),
                ),
        )
        .child(switch)
}

fn placeholder(cx: &App) -> impl IntoElement {
    div()
        .text_color(theme::palette(cx).muted)
        .child("GPUI 앱에서는 아직 준비 중인 화면입니다.")
}

impl Render for MainWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_list(window, cx);
        self.sync_today(cx);
        let calendar_visible = self.page == Page::Calendar && self.snapshot.is_some();
        let notices = self.enabled().contains(&extensions::NOTICES);
        let clock = self.clock();
        self.calendar.update(cx, |calendar, cx| {
            calendar.set_visible(calendar_visible, notices, clock, cx);
        });
        let reader = self.reader.as_ref().map(|(reader, _)| reader.clone());
        let list = self.list.as_ref().map(|(list, _)| list.clone());
        let week = self
            .today
            .as_ref()
            .filter(|_| reader.is_none())
            .and_then(|(today, _)| today.update(cx, |today, cx| today.wide_week(window, cx)));
        let body = match (self.page, &reader, list) {
            (_, Some(reader), _) => reader.clone().into_any_element(),
            (_, None, Some(list)) => list.into_any_element(),
            (Page::Today, None, None) => div()
                .children(self.today.as_ref().map(|(today, _)| today.clone()))
                .into_any_element(),
            (Page::Settings(pane), None, None) => self.settings(pane, cx).into_any_element(),
            (Page::Calendar, None, None) => self.calendar.clone().into_any_element(),
            _ => placeholder(cx).into_any_element(),
        };
        let key = match &reader {
            Some(reader) => format!("reader-{}", reader.entity_id()),
            None => format!("page-{:?}", self.page),
        };
        let palette = theme::palette(cx);
        text::BODY
            .apply(div())
            .h_flex()
            .size_full()
            .bg(palette.bg)
            .text_color(palette.text)
            .child(self.sidebar(cx))
            .child(
                div()
                    .id("page")
                    .track_scroll(&self.scroll)
                    .v_flex()
                    .flex_1()
                    // Long text must wrap, not widen the page past the window.
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .px(spacing::CONTENT_X)
                    .py_6()
                    .gap_4()
                    // The reader shows the notice's own title instead.
                    .when(reader.is_none(), |page| page.child(self.header(cx)))
                    .when_some(self.error.clone(), |page, error| {
                        page.child(div().text_color(palette.danger).child(error))
                    })
                    // Page swaps animate entry only, so two pages never coexist.
                    .child(div().child(body).with_animation(
                        SharedString::from(key),
                        motion::ease_out(motion::ENTRY_FADE),
                        |page, delta| page.opacity(delta),
                    )),
            )
            .children(week)
    }
}
