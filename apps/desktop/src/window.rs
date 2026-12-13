//! The main window: a sidebar built from the extension registry and one page
//! at a time. 오늘, the list pages and 캘린더 are ported (#347–#348); 설정 is
//! in `settings/` and the first-run setup flow, which replaces the whole
//! window while it shows, in `setup.rs` (#351). A clicked notice opens the
//! reader (#346) in place of its page, which keeps its filters and scroll
//! position.

use crate::theme::text::Tabular as _;
use crate::{
    a11y::{self, LiveRegion as _, Press as _, RevealExt as _},
    archive::{self, count, group_scope, organization_label, ArchiveList, ListEvent},
    backend::Backend,
    backup::BackupPane,
    calendar::{Calendar, CalendarEvent, TodoPrefill},
    clock::ClockFormat,
    icon::{beat, icon, Name},
    meals::{MealsEvent, MealsPage},
    motion::{self, Enter, EnterExt as _, GlideTargetExt as _},
    nav::{self, Arrival, Deferred, Link, Page, Pane, Replay, Route, RoutedClicks},
    reader::{self, CloseReader, NoticeReader, ReaderEvent},
    settings::{
        self,
        ai::{self, AiPane},
        boards::{BoardsEvent, SourcesPane},
        feed::{FeedEvent, FeedPane},
        personalization::{self, PersonalizationPane},
        proactive::{PaneEvent, Part, ProactivePane},
        TrashSelect,
    },
    setup::{self, Setup},
    sidebar::{self, Scoped},
    studium::{StudiumEvent, StudiumPage},
    tasks::{TasksEvent, TasksPage},
    theme::{self, radius, spacing, text, Palette},
    today::{Today, TodayEvent},
};
use gpui_kit::{
    base::ElementExt as _,
    component::{
        button::{Button, ButtonVariants as _},
        spinner::Spinner,
        tooltip::Tooltip,
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::{
    app::{Snapshot, UpdateInfo},
    archive::model::{ArchiveSummary, SourceGroup, SourceInfo, SyncStatus},
    backup::RestoreOutcome,
    extensions,
    shell::Event,
    storage::{
        cybercampus::{CybercampusCourse, CybercampusTask},
        feed::FeedStatus,
        Settings,
    },
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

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

/// A main window that GPUI is still opening: `open_window` builds it on a
/// later turn of the event loop. A request in between joins it instead of
/// opening a second window; `focus` is whether any of them wanted focus.
struct MainOpening {
    focus: bool,
}

impl Global for MainOpening {}

/// Launch-wide restore report, cleared when the user dismisses it.
struct RestoreAnnouncement(Option<RestoreOutcome>);

impl Global for RestoreAnnouncement {}

/// An announcement and its dismissal outlive any one main window.
#[derive(Default)]
struct UpdateAnnouncement {
    available: Option<UpdateInfo>,
    dismissed_version: Option<String>,
}

impl Global for UpdateAnnouncement {}

/// A successful check can explicitly clear the announced version.
pub(crate) fn set_update_announcement(available: Option<UpdateInfo>, cx: &mut App) {
    cx.default_global::<UpdateAnnouncement>().available = available;
}

fn updater_configured(cx: &App) -> bool {
    cx.try_global::<Backend>()
        .is_some_and(|backend| backend.app.updater().configured())
}

#[cfg(test)]
pub(crate) struct TestUpdateAnnouncementRead {
    pub(crate) release: tokio::sync::oneshot::Receiver<()>,
    pub(crate) finished: tokio::sync::oneshot::Sender<()>,
}

#[cfg(test)]
impl Global for TestUpdateAnnouncementRead {}

#[cfg(test)]
pub(crate) struct TestArchiveContextRead {
    pub(crate) running: SyncStatus,
    pub(crate) release: tokio::sync::oneshot::Receiver<()>,
}

#[cfg(test)]
impl Global for TestArchiveContextRead {}

fn read_update_announcement(cx: &mut App) {
    let read = cx
        .global::<Backend>()
        .run(|app| async move { app.updater().auto_check() });
    #[cfg(test)]
    let held = cx
        .has_global::<TestUpdateAnnouncementRead>()
        .then(|| cx.remove_global::<TestUpdateAnnouncementRead>());
    cx.spawn(async move |cx| {
        let result = read.await;
        #[cfg(test)]
        let finished = if let Some(held) = held {
            let _ = held.release.await;
            Some(held.finished)
        } else {
            None
        };
        if let Ok(Some(info)) = result.map(|state| state.available) {
            cx.update(|cx| {
                // A live event or Settings result, including an explicit
                // clear, takes precedence over this cached read.
                if !cx.has_global::<UpdateAnnouncement>() {
                    set_update_announcement(Some(info), cx);
                }
            });
        }
        #[cfg(test)]
        if let Some(finished) = finished {
            let _ = finished.send(());
        }
    })
    .detach();
}

/// A notification click that arrived with no main window open. Core asks
/// for the window too, but the click event can come first, so the window
/// that opens next takes it.
struct PendingRoute(Route);

impl Global for PendingRoute {}

impl Global for RoutedClicks {}

/// Core's one-shot copies of the clicks are read once per launch, by the
/// first main window.
struct ActivationsRead;

impl Global for ActivationsRead {}

/// A live seat click supersedes the first window's one-shot fallback.
struct StudiumClickSeen;

impl Global for StudiumClickSeen {}

/// Focuses the main window, opening it if it was closed.
pub(crate) fn show_main(cx: &mut App) {
    open_main(true, cx).detach();
}

/// The activation token of a click outside Rhythm (#647), kept for the
/// window that click asked for.
struct ActivationToken(String, Instant);

impl Global for ActivationToken {}

/// How long an activation token waits for its window. A raise takes it at
/// once, or once a new window has opened; an older one may have expired.
const TOKEN_WAIT: Duration = Duration::from_secs(10);

/// [`show_main`] for a click that came with an activation token.
pub(crate) fn show_main_activated(token: Option<String>, cx: &mut App) {
    if let Some(token) = token {
        cx.set_global(ActivationToken(token, Instant::now()));
    }
    show_main(cx);
}

/// Brings `window` forward with focus. On Wayland it uses the activation
/// token a click outside Rhythm left, when one waits: GPUI's own request is
/// tied to the last press inside Rhythm, which the compositor refuses then.
pub(crate) fn activate(window: &mut Window, cx: &mut App) {
    let token = cx
        .has_global::<ActivationToken>()
        .then(|| cx.remove_global::<ActivationToken>())
        .filter(|ActivationToken(_, at)| at.elapsed() < TOKEN_WAIT)
        .map(|ActivationToken(token, _)| token);
    #[cfg(target_os = "linux")]
    if let Some(token) = token {
        if crate::wayland_activation::activate(window, token) {
            return;
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = token;
    window.activate_window();
}

/// Opens the main window without taking focus, for a visible login launch.
pub(crate) fn reveal_main(cx: &mut App) {
    open_main(false, cx).detach();
}

/// The main window's content size when the screen has room for it.
const MAIN_SIZE: Size<Pixels> = Size {
    width: px(1180.),
    height: px(800.),
};
const MAIN_MIN_SIZE: Size<Pixels> = Size {
    width: px(640.),
    height: px(540.),
};
/// Room kept in the work area for the frame around the content: the bounds
/// GPUI takes are the content's, and Windows adds its title bar and borders
/// (39 by 16 px at 100 %, half of the height above the content). Without it a
/// work area no taller than the content (752 px on a 1280×800 screen) put the
/// title bar above the screen, out of reach.
const FRAME_ALLOWANCE: Size<Pixels> = Size {
    width: px(16.),
    height: px(48.),
};

/// The main window's bounds, centered in the display's work area `visible`
/// and small enough that the window with its frame fits in it, but never
/// below the minimum size.
fn fit_main_window(visible: Bounds<Pixels>) -> Bounds<Pixels> {
    let room = size(
        (visible.size.width - FRAME_ALLOWANCE.width).max(MAIN_MIN_SIZE.width),
        (visible.size.height - FRAME_ALLOWANCE.height).max(MAIN_MIN_SIZE.height),
    );
    Bounds::centered_at(visible.center(), MAIN_SIZE.min(&room))
}

/// Focuses or opens the main window. The task ends once a new window has
/// opened (or failed to).
fn open_main(focus: bool, cx: &mut App) -> Task<()> {
    // A Dock click after a refused open finds no core app to show.
    if !cx.has_global::<Backend>() {
        return Task::ready(());
    }
    if cx.has_global::<MainOpening>() {
        cx.global_mut::<MainOpening>().focus |= focus;
        return Task::ready(());
    }
    let open = cx
        .try_global::<MainWindowRef>()
        .filter(|main| main.view.upgrade().is_some())
        .map(|main| main.window);
    if let Some(window) = open {
        if !focus {
            return Task::ready(());
        }
        if window
            .update(cx, |_, window, cx| activate(window, cx))
            .is_ok()
        {
            cx.activate(true);
            return Task::ready(());
        }
    }
    let bounds = match cx.primary_display() {
        Some(display) => fit_main_window(display.visible_bounds()),
        None => Bounds::centered(None, MAIN_SIZE, cx),
    };
    // A frame the app draws itself takes its room out of the window's size.
    let bounds = Bounds::centered_at(bounds.center(), bounds.size + crate::decorations::room(cx));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(MAIN_MIN_SIZE + crate::decorations::min_room(cx)),
        titlebar: Some(TitlebarOptions {
            title: Some(crate::PRODUCT_NAME.into()),
            ..Default::default()
        }),
        focus,
        app_id: crate::window_app_id(),
        ..Default::default()
    };
    let page = cx
        .has_global::<LastPage>()
        .then(|| cx.remove_global::<LastPage>().0);
    cx.set_global(MainOpening { focus });
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        window.on_window_should_close(cx, should_close);
        crate::decorations::learn(window, cx);
        let view = cx.new(|cx| MainWindow::new(page.unwrap_or(Page::Today), window, cx));
        // Recorded right after this build, before any other task runs, so a
        // core event that comes before the open task ends reaches this
        // window instead of waiting as a `PendingRoute` for the next one.
        let main = MainWindowRef {
            window: window.window_handle(),
            view: view.downgrade(),
        };
        cx.defer(move |cx| cx.set_global(main));
        view
    });
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| {
            let wanted = cx.remove_global::<MainOpening>().focus;
            match opened {
                // A request for focus joined an open that started without
                // it, or came with an activation token the new window needs.
                Ok((window, _)) if wanted && (!focus || cx.has_global::<ActivationToken>()) => {
                    let _ = window.update(cx, |_, window, cx| activate(window, cx));
                }
                Ok(_) => {}
                Err(error) => eprintln!("메인 창을 열지 못했습니다: {error:#}"),
            }
            if wanted {
                cx.activate(true);
            }
        })
    })
}

/// Opens the main window on `page`, for the view tests (`ui_test.rs`); it is
/// in place once the returned task has finished.
#[cfg(test)]
pub(crate) fn open_on(page: Page, cx: &mut App) -> Task<()> {
    cx.set_global(LastPage(page));
    open_main(true, cx)
}

/// The open main window, for the view tests.
#[cfg(test)]
pub(crate) fn main_window(cx: &App) -> (AnyWindowHandle, WeakEntity<MainWindow>) {
    let main = cx.global::<MainWindowRef>();
    (main.window, main.view.clone())
}

/// Opens a static capture window without a MainWindowRef, so core events do not reach it.
#[cfg(all(test, target_os = "macos"))]
pub(crate) fn open_for_screenshot(
    page: Page,
    cx: &mut App,
) -> Task<Result<(AnyWindowHandle, Entity<MainWindow>)>> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Default::default(),
            size: size(px(1280.), px(800.)),
        })),
        focus: false,
        show: false,
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| MainWindow::new(page, window, cx))
    })
}

/// The main window's close button (and Alt+F4 on Windows). With 창을 닫아도
/// 계속 실행 on and a tray to come back from, only the window closes;
/// otherwise closing it quits.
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
    if !main {
        // The mini window saves its geometry and records the close first.
        crate::studium::mini::before_remove(window, cx);
    }
    if !main || should_close(window, cx) {
        window.remove_window();
    }
}

/// Applies a core event to the app and the open main window.
pub(crate) fn apply_event(event: Event, cx: &mut App) {
    if let Event::UpdateAvailable(info) = event {
        if updater_configured(cx) {
            set_update_announcement(Some(info.clone()), cx);
        }
        crate::settings::update_available(info, cx);
        return;
    }
    if let Event::ThemeChanged(setting) = &event {
        theme::set(setting.clone(), cx);
    }
    crate::studium::mini::apply_event(&event, cx);
    let view = cx
        .try_global::<MainWindowRef>()
        .and_then(|main| main.view.upgrade());
    if !cx.default_global::<RoutedClicks>().fresh(&event) {
        return;
    }
    if let Some(route) = Route::of(&event) {
        if matches!(&route, Route::Room(_)) {
            cx.set_global(StudiumClickSeen);
        }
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
            Event::UpdateAvailable(_) => return,
        }
        cx.notify();
    });
}

pub(crate) fn refresh_studium(cx: &mut App) {
    if let Some(page) = visible_studium(cx) {
        page.update(cx, |page, cx| page.request_changed_state(cx));
    }
}

pub(crate) fn studium_updates_closed(cx: &mut App) {
    if let Some(page) = visible_studium(cx) {
        page.update(cx, |page, cx| page.updates_closed(cx));
    }
}

fn visible_studium(cx: &App) -> Option<Entity<StudiumPage>> {
    let main = cx.try_global::<MainWindowRef>()?.view.upgrade()?;
    let main = main.read(cx);
    if main.page != Page::Studium || main.setup.is_some() || main.reader.is_some() {
        return None;
    }
    main.studium.as_ref().map(|(page, _)| page.clone())
}

fn banner_frame(id: &'static str, role: Role, label: String, palette: &Palette) -> a11y::Node {
    let error = role == Role::Alert;
    let color = if error {
        palette.danger
    } else {
        palette.accent
    };
    div()
        .id(id)
        .test_support()
        .role(role)
        .aria_label(label)
        .h_flex()
        .flex_wrap()
        .items_center()
        .gap_3()
        .p_3()
        .rounded(radius::PANEL)
        .border_1()
        .when(error, |banner| {
            banner
                .text_color(palette.danger)
                .border_color(palette.danger)
        })
        .when(!error, |banner| {
            banner.bg(palette.pane).border_color(palette.line)
        })
        .child(icon(Name::Info).size(px(16.)).text_color(color))
}

fn banner_copy(
    [title_id, detail_id]: [&'static str; 2],
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    color: Rgba,
) -> Div {
    div()
        .v_flex()
        .flex_1()
        .min_w(px(180.))
        .child(text::HEADLINE.apply(a11y::heading(title_id, 2, title)))
        .child(text::BODY.apply(a11y::label(detail_id, detail).text_color(color)))
}

const SKIP_LINK: &str = "본문으로 건너뛰기";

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
    /// The last poll of the Cybercampus job and the notice feed.
    sync: Option<SyncStatus>,
    feed: Option<FeedStatus>,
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
    pub(crate) error: Option<SharedString>,
    /// The save notice of the last settings change, and a key that changes
    /// with each notice so it animates again.
    pub(crate) notice: Option<SharedString>,
    notice_key: u64,
    /// 알림·백그라운드's two parts while the pane is open; each opening
    /// reads them again.
    proactive: Option<ProactivePanes>,
    /// A digest click opened the pane: 알림 기록 comes into view once both
    /// parts have loaded.
    reveal_history: bool,
    /// 개인화 while its pane is open, read again at each opening.
    personalization: Option<(Entity<PersonalizationPane>, Subscription)>,
    /// AI while its pane is open; dropping it ends its snapshot poll.
    ai: Option<(Entity<AiPane>, Subscription)>,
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
    /// The list page under the reader, made when a list page first renders.
    list: Option<(Entity<ArchiveList>, Subscription)>,
    /// 오늘, kept under the reader as long as it is the current page.
    today: Option<(Entity<Today>, [Subscription; 2])>,
    /// 과제·마감 reads its stored rows on entry and ticks only while shown.
    tasks_page: Option<(Entity<TasksPage>, Subscription)>,
    /// 열람실 keeps its own drafts and observation timers only while shown.
    studium: Option<(Entity<StudiumPage>, Subscription)>,
    /// 식단 reads the stored menu weeks on entry, only while shown.
    meals: Option<(Entity<MealsPage>, Subscription)>,
    /// Where the page was scrolled when a row opened the reader.
    page_offset: Option<Point<Pixels>>,
    scroll: ScrollHandle,
    /// The sidebar's entry list, scrolled to the entry keyboard focus reaches.
    sidebar_scroll: ScrollHandle,
    /// The sidebar entries' tab stops, by entry id.
    sidebar_focus: a11y::Handles<ElementId>,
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

    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn notifications_pane_for_test(&self) -> Option<Entity<ProactivePane>> {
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
                if let Some((page, _)) = &this.studium {
                    page.update(cx, |page, cx| page.tick(cx));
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
        let calendar = cx.new(|cx| Calendar::new(scroll.clone(), cx));
        let calendar_subscription = cx.subscribe_in(
            &calendar,
            window,
            |this, _, event, window, cx| match event {
                CalendarEvent::Open(id) => this.open_row(*id, a11y::Opener::record(window, cx), cx),
                CalendarEvent::Tasks => {
                    this.navigate(Page::Tasks, String::new(), String::new(), cx)
                }
            },
        );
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
            context_refreshing: false,
            context_error: None,
            status_error: None,
            error: None,
            notice: None,
            notice_key: 0,
            proactive: None,
            reveal_history: false,
            personalization: None,
            ai: None,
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
            setup: None,
            route: None,
            backup: cx.new(BackupPane::new),
            calendar,
            _calendar_subscription: calendar_subscription,
            reader: None,
            list: None,
            today: None,
            tasks_page: None,
            studium: None,
            meals: None,
            page_offset: None,
            scroll,
            sidebar_scroll: ScrollHandle::new(),
            sidebar_focus: a11y::Handles::default(),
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

    /// Opens the page of a clicked notification, as long as its extension
    /// is on; before the snapshot has loaded, and while the setup flow
    /// shows, it waits (`nav::arrival`).
    pub(crate) fn follow(&mut self, route: Route, cx: &mut Context<Self>) {
        match nav::arrival(&route, self.snapshot.is_some(), self.setup.is_some()) {
            Arrival::Keep => {
                self.pending.keep(route);
                return;
            }
            Arrival::Drop => return,
            Arrival::Now => {}
        }
        if let Route::Notice(_) = &route {
            // The notice opens even when 받은 소식 cannot (a Cybercampus
            // notice with the feed's extension off): the page under the
            // reader falls back to 오늘.
            let page = if self.reachable(Page::Inbox) {
                Page::Inbox
            } else {
                Page::Today
            };
            self.open_notice(route, page, cx);
            return;
        }
        if let Some(page) = route.arrive(&self.enabled(), self.trashed()) {
            self.notice = None;
            if let Route::Day(day) = &route {
                self.navigate(page, String::new(), String::new(), cx);
                self.calendar
                    .update(cx, |calendar, cx| calendar.show_day(day, cx));
                self.scroll.set_offset(Point::default());
            } else if matches!(&route, Route::Room(_)) {
                if self.page == Page::Studium && self.reader.is_none() {
                    if let Some((studium, _)) = &self.studium {
                        // The click already persisted the room, even for a repeated click.
                        studium.update(cx, |studium, cx| studium.reload_for_alert(cx));
                    }
                } else {
                    self.navigate(page, String::new(), String::new(), cx);
                }
                self.scroll.set_offset(Point::default());
            } else {
                if matches!(route, Route::History) {
                    // Read the panes again, with the digest's notices in
                    // the history, and bring 알림 기록 into view (which
                    // then takes focus).
                    self.proactive = None;
                    self.reveal_history = true;
                }
                if self.page != page || self.reader.is_some() {
                    self.focus_to = Some(PageFocus::Main);
                }
                self.page = page;
                self.reader = None;
                self.reader_return = None;
            }
            self.route = Some(route);
            cx.notify();
        }
    }

    /// Opens a clicked notice in the reader over `page`.
    fn open_notice(&mut self, route: Route, page: Page, cx: &mut Context<Self>) {
        let Route::Notice(activation) = &route else {
            return;
        };
        // A page change clears the save notice.
        self.notice = None;
        self.page = page;
        // Nothing on the page opened it: focus returns to its row, if listed.
        self.open_reader(
            activation.document_id,
            Some(activation.revision_id),
            a11y::Opener::default(),
            cx,
        );
        self.route = Some(route);
        cx.notify();
    }

    /// The clicks kept while the setup flow showed, once it has ended on
    /// 오늘 (`Deferred::after_setup`).
    pub(crate) fn replay_after_setup(&mut self, cx: &mut Context<Self>) {
        for replay in self.pending.after_setup() {
            match replay {
                Replay::Reader(route) => self.open_notice(route, Page::Today, cx),
                Replay::Page(route) => self.follow(route, cx),
            }
        }
    }

    /// Opens a notice (a revision of it, or the latest) in the reader;
    /// focus returns to `opener` when it closes, else to the notice's row.
    fn open_reader(
        &mut self,
        id: i64,
        revision: Option<i64>,
        opener: a11y::Opener,
        cx: &mut Context<Self>,
    ) {
        let enabled = self.enabled();
        let clock = self.clock();
        let scroll = self.scroll.clone();
        let owner = cx.weak_entity();
        let reader = cx.new(|cx| {
            let mut reader = NoticeReader::new(id, revision, enabled, clock, scroll, owner, cx);
            reader.set_sources(self.sources.clone(), cx);
            reader
        });
        let subscription = cx.subscribe(&reader, |this, _, event, cx| match event {
            ReaderEvent::Close => {
                this.reader = None;
                this.route = None;
                this.focus_to = Some(match this.reader_return.take() {
                    Some((opener, notice)) => PageFocus::Return { opener, notice },
                    None => PageFocus::Main,
                });
                // Back where the row was; a reader opened by a notification
                // starts its page at the top.
                this.scroll
                    .set_offset(this.page_offset.take().unwrap_or_default());
                this.refresh_after_reader_write(cx);
                cx.notify();
            }
            ReaderEvent::Open(id) => {
                this.route = None;
                // Its button goes with this reader: focus returns to the
                // new notice's row.
                this.open_reader(*id, None, a11y::Opener::default(), cx);
                cx.notify();
            }
            ReaderEvent::Calendar(prefill) => this.open_calendar_prefill(prefill, cx),
            ReaderEvent::Link(link) => this.open_link(link, cx),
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
        list.update(cx, |list, cx| {
            list.set_feed(feed, cx);
            list.set_link_sources(self.sources.clone(), cx);
        });
        let subscription =
            cx.subscribe_in(&list, window, |this, _, event, window, cx| match event {
                ListEvent::Open(id) => {
                    this.open_row(*id, a11y::Opener::record(window, cx), cx);
                }
                ListEvent::Link(link) => this.open_link(link, cx),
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

    fn sync_today(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page != Page::Today || self.snapshot.is_none() {
            self.today = None;
            return;
        }
        let (today, _) = self.today.get_or_insert_with(|| {
            let today = cx.new(|cx| Today::new(cx));
            let subscription =
                cx.subscribe_in(&today, window, |this, _, event, window, cx| match event {
                    TodayEvent::Open(id) => {
                        this.open_row(*id, a11y::Opener::record(window, cx), cx)
                    }
                    TodayEvent::Tasks(key) => {
                        if this.reachable(Page::Tasks) {
                            this.navigate(Page::Tasks, String::new(), String::new(), cx);
                            this.sync_tasks_page(cx);
                            if let Some((page, _)) = &this.tasks_page {
                                page.update(cx, |page, cx| {
                                    page.reveal_task(key.clone(), this.main_focus.clone(), cx);
                                });
                            }
                        }
                    }
                    TodayEvent::Inbox => {
                        if nav::shown(Page::Inbox, &this.enabled(), this.trashed()) {
                            this.navigate(Page::Inbox, String::new(), String::new(), cx);
                        }
                    }
                    TodayEvent::Link(link) => this.open_link(link, cx),
                    TodayEvent::CalendarDay(day) => this.open_link(&Link::Day(day.clone()), cx),
                    TodayEvent::Settings(pane) => this.open_settings(*pane, cx),
                    TodayEvent::Setup => this.resume_setup(cx),
                    TodayEvent::RetryContext => this.refresh_context(cx),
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
            today.set_context_error(
                self.context_error
                    .as_ref()
                    .or(self.status_error.as_ref())
                    .cloned(),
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

    fn open_row(&mut self, id: i64, opener: a11y::Opener, cx: &mut Context<Self>) {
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

    fn open_calendar_prefill(&mut self, prefill: &TodoPrefill, cx: &mut Context<Self>) {
        if self.reachable(Page::Calendar) {
            self.navigate(Page::Calendar, String::new(), String::new(), cx);
            self.scroll.set_offset(Point::default());
            self.calendar
                .update(cx, |calendar, cx| calendar.prefill(prefill.clone(), cx));
        }
    }

    fn sync_tasks_page(&mut self, cx: &mut Context<Self>) {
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
                TasksEvent::Calendar(prefill) => this.open_calendar_prefill(prefill, cx),
                TasksEvent::Link(link) => this.open_link(link, cx),
            });
            (page, subscription)
        });
        page.update(cx, |page, cx| {
            page.set_context(calendar, clock, enabled, &self.sources, cx);
        });
    }

    fn sync_studium(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page != Page::Studium || self.snapshot.is_none() || self.reader.is_some() {
            self.studium = None;
            return;
        }
        let proactive = self.enabled().contains(&extensions::PROACTIVE);
        let clock = self.clock();
        let (page, _) = self.studium.get_or_insert_with(|| {
            let page = cx.new(|cx| StudiumPage::new(proactive, clock, window, cx));
            let subscription = cx.subscribe(&page, |this, _, event, cx| match event {
                StudiumEvent::Settings => {
                    let pane = if this.enabled().contains(&extensions::PROACTIVE) {
                        Pane::Notifications
                    } else {
                        Pane::Extensions
                    };
                    this.open_settings(pane, cx);
                }
                StudiumEvent::Activation(activation) => {
                    if cx.default_global::<RoutedClicks>().first(activation) {
                        if let Some(route) = Route::of(&Event::NoticeClicked(activation.clone())) {
                            this.follow(route, cx);
                        }
                    }
                }
            });
            (page, subscription)
        });
        page.update(cx, |page, cx| page.set_context(proactive, clock, cx));
    }

    fn sync_meals(&mut self, cx: &mut Context<Self>) {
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

    /// Opens a page from the sidebar, optionally scoped to a board, group or
    /// course; it starts with no filters.
    pub(crate) fn navigate(
        &mut self,
        page: Page,
        scope: String,
        category: String,
        cx: &mut Context<Self>,
    ) {
        if page != Page::Tasks {
            self.tasks_page = None;
        }
        if page != Page::Studium {
            self.studium = None;
        }
        if page != Page::Meals {
            self.meals = None;
        }
        self.page = page;
        self.notice = None;
        self.scope = scope;
        self.scope_category = category;
        self.route = None;
        self.reader = None;
        self.list = None;
        self.page_offset = None;
        self.reveal_history = false;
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
    fn open_settings(&mut self, pane: Pane, cx: &mut Context<Self>) {
        self.navigate(Page::Settings(pane), String::new(), String::new(), cx);
        self.focus_to = Some(PageFocus::PaneTitle);
    }

    /// Moves focus where the last page change, pane opening or reader close
    /// sends it, once the page it lands on has been made.
    fn apply_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.focus_to.take() else {
            return;
        };
        let target = match request {
            PageFocus::Main => self.main_focus.clone(),
            PageFocus::PaneTitle => self.pane_title_focus.clone(),
            PageFocus::About => self.about_focus.clone(),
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
    fn fallback_focus(&self, cx: &App) -> Vec<FocusHandle> {
        let mut targets = Vec::new();
        if self.reader.is_none() {
            if let Some((list, _)) = &self.list {
                targets.push(list.read(cx).heading_focus());
            } else if let (Page::Today, Some((today, _))) = (self.page, &self.today) {
                targets.push(today.read(cx).heading_focus());
            } else if self.page == Page::Calendar {
                targets.push(self.calendar.read(cx).day_heading());
            }
        }
        targets.push(self.main_focus.clone());
        targets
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
            self.reader_return = None;
            self.focus_to = Some(PageFocus::Main);
        }
    }

    fn show_tasks(&self, cybercampus: bool) -> bool {
        cybercampus
            && self
                .sources
                .iter()
                .any(|source| source.subscribed && sidebar::is_cybercampus(source))
    }

    fn refresh_today(&self, cx: &mut Context<Self>) {
        if self.page == Page::Today {
            if let Some((today, _)) = &self.today {
                today.update(cx, |today, cx| today.refresh(cx));
            }
        }
    }

    /// Rereads the sidebar, header and Today.
    fn refresh_context(&mut self, cx: &mut Context<Self>) {
        self.refresh_today(cx);
        self.read_context(cx);
    }

    /// Rereads archive context and leaves pages that have become unreachable.
    fn read_context(&mut self, cx: &mut Context<Self>) {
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
                self.set_archive_status(Ok(held.running));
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
                        this.context_error = Some(reader::archive_error(&error).into());
                        cx.notify();
                        return;
                    }
                };
                let archive_finished = this.set_archive_status(status);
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
                if archive_finished || feed_finished {
                    this.refresh_after_sync(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_feed(&mut self, feed: Option<FeedStatus>, cx: &mut Context<Self>) -> bool {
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
    /// the list.
    async fn poll(this: WeakEntity<Self>, cx: &mut AsyncApp) {
        loop {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let Ok(request) = this.update(cx, |this, cx| {
                if this.page == Page::Calendar {
                    this.calendar.update(cx, |calendar, cx| calendar.tick(cx));
                }
                if this.reader.is_none() {
                    if let Some((today, _)) = &this.today {
                        today.update(cx, |today, cx| today.tick(cx));
                    }
                }
                // The full context refresh already reads status. Keep a poll
                // from replacing that result, even if one read takes longer.
                if this.context_refreshing {
                    return None;
                }
                let notices = this.enabled().contains(&extensions::NOTICES);
                let task = cx.global::<Backend>().run(move |app| async move {
                    let job = app.archive().status().await?;
                    let feed = match notices {
                        true => app.feed().status().await.ok(),
                        false => None,
                    };
                    Ok((job, feed))
                });
                Some((this.context_generation, task))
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

    fn set_archive_status(&mut self, status: Result<SyncStatus, String>) -> bool {
        match status {
            Ok(job) => {
                self.status_error = None;
                let finished = self.sync.as_ref().is_some_and(|sync| sync.running) && !job.running;
                self.sync = Some(job);
                finished
            }
            Err(error) => {
                self.status_error = Some(reader::archive_error(&error).into());
                false
            }
        }
    }

    fn polled(
        &mut self,
        result: Result<(SyncStatus, Option<FeedStatus>), String>,
        cx: &mut Context<Self>,
    ) {
        let shown = self.sync_line();
        let previous_error = self.status_error.clone();
        let finished = match result {
            Ok((job, feed)) => {
                let archive_finished = self.set_archive_status(Ok(job));
                let feed_finished = self.set_feed(feed, cx);
                archive_finished || feed_finished
            }
            Err(error) => self.set_archive_status(Err(error)),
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
            let label = sidebar::checked_label(checked, &crate::clock::local_now(), self.clock());
            return Some((false, format!("마지막 확인 {label}")));
        }
        sidebar::boards(&self.sources)
            .next()
            .map(|_| (false, "아직 가져온 적 없음".to_owned()))
    }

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

    /// Core's copies of a click that came before this app subscribed to its
    /// events, read when the window opens. A copy of a notice click already
    /// routed is dropped.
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
                for event in clicks.iter().flatten() {
                    if matches!(event, Event::StudiumClicked(_))
                        && cx.has_global::<StudiumClickSeen>()
                    {
                        continue;
                    }
                    if !cx.default_global::<RoutedClicks>().fresh(event) {
                        continue;
                    }
                    if let Some(route) = Route::of(event) {
                        this.follow(route, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Shows `notice` as the page's save notice, animating it again.
    pub(crate) fn announce(&mut self, notice: &'static str, cx: &mut Context<Self>) {
        self.notice = Some(notice.into());
        self.notice_key += 1;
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
        if change.is_some() {
            self.notice = None;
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
                            this.notice = Some(notice.into());
                            this.notice_key += 1;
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
                    }
                    Err(error) => this.error = Some(reader::archive_error(&error).into()),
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

    /// One sidebar entry (`.source-item`): a page with its icon, or a board,
    /// group feed or course with its family swatch (`.board`), and its count.
    #[allow(clippy::too_many_arguments)]
    fn source_item(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        lead: Lead,
        badge: Option<(u64, &'static str)>,
        active: bool,
        target: (Page, String, String),
        icon_column: bool,
        cx: &mut Context<Self>,
    ) -> motion::GlideTarget<a11y::Node> {
        let palette = theme::palette(cx);
        let board = matches!(lead, Lead::Swatch(..));
        let label = label.into();
        let name = match lead {
            Lead::Swatch(_, Some(organization)) => format!("{organization} {label}").into(),
            _ => label.clone(),
        };
        let description = badge.map(|(value, counted)| sidebar::count_description(counted, value));
        let id = id.into();
        let focus = self.sidebar_focus.get(id.clone(), cx);
        div()
            .id(id.clone())
            .test_support()
            .track_focus(&focus)
            .role(Role::Button)
            .aria_label(name.clone())
            .aria_selected(active)
            .when_some(
                a11y::current_description(active, description.clone()),
                |item, description| item.aria_description(description),
            )
            .min_h(px(30.))
            .h_flex()
            .items_center()
            .when(icon_column, |item| item.justify_center().py(px(7.)))
            .when(!icon_column, |item| {
                item.gap(px(9.))
                    .py(px(5.))
                    .pl(px(if board { 20. } else { 10. }))
                    .pr(px(10.))
            })
            .rounded(radius::ROW)
            .cursor_pointer()
            .text_size(px(13.))
            // The `SIDEBAR_GLIDE` indicator paints the selected background.
            .when(active, |item| item.font_weight(crate::fonts::weight(600)))
            .when(!active, |item| {
                item.relative()
                    .child(motion::hover_layer("hover", palette.hover, radius::ROW))
            })
            .focus_visible(|item| a11y::focus_ring(item, palette.accent))
            .map(|item| match lead {
                Lead::Icon(name) => item.child(
                    icon(name)
                        .size(px(17.))
                        .flex_shrink_0()
                        .text_color(palette.accent),
                ),
                Lead::Swatch(color, _) => item.child(
                    div()
                        .mx(px(4.))
                        .size(px(8.))
                        .flex_shrink_0()
                        .rounded(px(2.))
                        .bg(color),
                ),
            })
            .when(!icon_column, |item| {
                item.child(
                    div()
                        .id("source-label")
                        .test_support()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(label),
                )
                .when_some(badge, |item, (value, _)| {
                    item.child(
                        div()
                            .text_size(px(12.))
                            .text_color(palette.secondary)
                            .tabular()
                            .child(count(value)),
                    )
                })
            })
            .when(icon_column, |item| {
                let hint = match description {
                    Some(description) => format!("{name} · {description}").into(),
                    None => name,
                };
                item.tooltip({
                    let hint = hint.clone();
                    move |window, cx| sidebar_tooltip(hint.clone(), window, cx)
                })
                .on_prepaint(move |bounds, window, cx| {
                    if window.is_window_active()
                        && focus.is_focused(window)
                        && window.last_input_was_keyboard()
                        && !bounds.intersect(&window.content_mask().bounds).is_empty()
                    {
                        // The hover tooltip is mouse-only. Anchor the same
                        // tooltip to the focused row and draw above the page.
                        let mut tooltip = anchored()
                            .attach(bounds, Anchor::TopRight)
                            .snap_to_window()
                            .child(sidebar_tooltip(hint, window, cx))
                            .into_any_element();
                        tooltip.layout_as_root(
                            size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                            window,
                            cx,
                        );
                        window.defer_draw(tooltip, point(px(0.), px(0.)), 0, None);
                    }
                })
            })
            .on_press(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let (page, scope, category) = target.clone();
                this.navigate(page, scope, category, cx)
            }))
            .glide_target(SIDEBAR_GLIDE, id, active)
    }

    fn sidebar(
        &self,
        width: Pixels,
        icon_column: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let enabled = self.enabled();
        let palette = theme::palette(cx);
        let open_tasks = {
            let now = crate::clock::utc_now();
            self.tasks
                .iter()
                .filter(|task| sidebar::open_task(task, now))
                .count() as u64
        };
        let mut entries: Vec<_> = nav::primary(&enabled, self.trashed())
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                a11y::reveal(
                    item.label,
                    self.source_item(
                        ("nav", index),
                        item.label,
                        Lead::Icon(page_icon(item.id)),
                        sidebar::nav_count(item.id, self.summary.as_ref(), open_tasks)
                            .map(|value| (value, sidebar::count_label(item.id))),
                        self.page == item.id && self.scope.is_empty(),
                        (item.id, String::new(), String::new()),
                        icon_column,
                        cx,
                    ),
                )
            })
            .collect();
        entries.extend(self.board_entries(&enabled, palette, icon_column, cx));
        let settings = matches!(self.page, Page::Settings(_));
        div()
            .id("sidebar")
            .test_support()
            .role(Role::Navigation)
            .aria_label("주 메뉴")
            .v_flex()
            .w(width)
            .h_full()
            .flex_shrink_0()
            .p_2()
            .when(icon_column, |sidebar| {
                sidebar.pt(px(16.)).px(px(8.)).pb(px(12.))
            })
            .border_r_1()
            .border_color(palette.line)
            .bg(palette.sidebar)
            // First, so it paints under every entry, 설정 included.
            .child(
                motion::glide(SIDEBAR_GLIDE)
                    .bg(palette.soft)
                    .rounded(radius::ROW),
            )
            .child(
                // `.brand`; the Beat mark is decorative and the icon column
                // hides the word. Wide-only margin puts the mark at 20 px
                // from the top and left.
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(8.))
                    .flex_shrink_0()
                    .pt(px(2.))
                    .when(icon_column, |brand| brand.justify_center().pb(px(14.)))
                    .when(!icon_column, |brand| {
                        brand.mt(px(10.)).ml(px(2.)).px(px(10.)).pb(px(16.))
                    })
                    .text_size(px(14.))
                    .font_weight(crate::fonts::weight(650))
                    .text_color(palette.text_2)
                    .child(beat(palette.accent))
                    .when(!icon_column, |brand| {
                        brand.child(a11y::label("sidebar-brand", "Rhythm"))
                    }),
            )
            .child(a11y::reveal_scope(
                "sidebar-scope",
                &self.sidebar_scroll,
                div()
                    .id("sidebar-entries")
                    .track_scroll(&self.sidebar_scroll)
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(1.))
                    .overflow_y_scroll()
                    .children(entries),
            ))
            .child(
                // `.sidebar-bottom`
                div()
                    .v_flex()
                    .pt(px(14.))
                    .gap(px(4.))
                    .when_some(self.sync_line(), |this, (running, line)| {
                        // `.sync-line`: named, but not live; it changes
                        // on its own and would flood VoiceOver.
                        this.child(
                            div()
                                .id("sync-line")
                                .test_support()
                                .role(Role::Status)
                                .aria_label(line.clone())
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .min_h(px(18.))
                                .when(icon_column, |line| line.justify_center())
                                .when(!icon_column, |line| line.px(px(10.)))
                                .text_size(px(11.))
                                .text_color(palette.secondary)
                                .when(running, |this| this.child(Spinner::new().xsmall()))
                                .when(!icon_column, |status| {
                                    status.child(
                                        div()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .tabular()
                                            .child(line),
                                    )
                                }),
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
                        icon_column,
                        cx,
                    )),
            )
    }

    /// Each enabled source extension's section shows group feeds, then the
    /// other boards under their
    /// organization, Cybercampus as its courses once they are known.
    fn board_entries(
        &self,
        enabled: &[&str],
        palette: &Palette,
        icon_column: bool,
        cx: &mut Context<Self>,
    ) -> Vec<a11y::Reveal> {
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
            // `.source-group-heading`, a heading so VoiceOver can jump
            // between sections.
            if !icon_column {
                entries.push(a11y::reveal(
                    format!("group-{}", section.extension),
                    a11y::heading(
                        SharedString::from(format!("group-{}", section.extension)),
                        2,
                        name.to_owned(),
                    )
                    .mt(px(18.))
                    .mb(px(4.))
                    .mx(px(10.))
                    .text_size(px(11.))
                    .font_weight(crate::fonts::weight(600))
                    .text_color(palette.secondary),
                ));
            }
            for feed in &section.feeds {
                entries.push(a11y::reveal(
                    format!("feed-{}", feed.group.id),
                    self.source_item(
                        SharedString::from(format!("feed-{}", feed.group.id)),
                        feed.group.name.clone(),
                        Lead::Swatch(palette.family_color(feed.family), None),
                        (feed.unread > 0).then_some((feed.unread, sidebar::UNREAD)),
                        scoped.feed() == Some(feed.group.id.as_str()),
                        (Page::Inbox, group_scope(&feed.group.id), String::new()),
                        icon_column,
                        cx,
                    ),
                ));
            }
            for (organization, boards) in &section.organizations {
                // An organization named like its section (사이버캠퍼스) would
                // only repeat the heading.
                if !icon_column && *organization != name {
                    // `.board-organization`, not read (`aria-hidden`): each
                    // board's name carries it.
                    entries.push(a11y::reveal(
                        format!("organization-{}-{organization}", section.extension),
                        div()
                            .pt(px(6.))
                            .pb(px(1.))
                            .pl(px(20.))
                            .pr(px(10.))
                            .text_size(px(11.))
                            .text_color(palette.muted)
                            .child(organization.to_string()),
                    ));
                }
                for board in boards {
                    let swatch = palette.family_color(&board.definition.family);
                    if sidebar::is_cybercampus(board) && !self.courses.is_empty() {
                        // Cybercampus is one board; each course is its own
                        // feed (its notices' category).
                        for course in &self.courses {
                            entries.push(a11y::reveal(
                                format!("course-{}", course.course_key),
                                self.source_item(
                                    SharedString::from(format!("course-{}", course.course_key)),
                                    course.name.clone(),
                                    Lead::Swatch(swatch, None),
                                    (course.unread > 0).then_some((course.unread, sidebar::UNREAD)),
                                    scoped.course == Some(course.name.as_str()),
                                    (
                                        Page::Inbox,
                                        board.definition.id.clone(),
                                        course.name.clone(),
                                    ),
                                    icon_column,
                                    cx,
                                ),
                            ));
                        }
                        continue;
                    }
                    entries.push(a11y::reveal(
                        format!("board-{}", board.definition.id),
                        self.source_item(
                            SharedString::from(format!("board-{}", board.definition.id)),
                            board.definition.name.clone(),
                            Lead::Swatch(swatch, Some(organization)),
                            (board.unread > 0).then_some((board.unread, sidebar::UNREAD)),
                            self.page == Page::Inbox && self.scope == board.definition.id,
                            (Page::Inbox, board.definition.id.clone(), String::new()),
                            icon_column,
                            cx,
                        ),
                    ));
                }
            }
            if !icon_column && section.feeds.is_empty() && section.organizations.is_empty() {
                let pane = section.pane;
                entries.push(a11y::reveal(
                    format!("no-boards-{}", section.extension),
                    div()
                        .id(SharedString::from(format!(
                            "no-boards-{}",
                            section.extension
                        )))
                        .test_support()
                        .tab_index(0)
                        .role(Role::Button)
                        .aria_label("구독한 게시판 없음 · 설정")
                        .min_h(px(30.))
                        .h_flex()
                        .items_center()
                        .px(px(10.))
                        .rounded(radius::ROW)
                        .cursor_pointer()
                        .text_size(px(12.))
                        .text_color(palette.secondary)
                        .relative()
                        .child(motion::hover_layer("hover", palette.hover, radius::ROW))
                        .focus_visible(|item| a11y::focus_ring(item, palette.accent))
                        .child("구독한 게시판 없음 · 설정")
                        .on_press(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_settings(pane, cx)
                        })),
                ));
            }
        }
        entries
    }

    /// The window's error and whether it offers 다시 시도 (nothing has
    /// loaded yet).
    fn error_banner(
        &self,
        (error, retry): &(SharedString, bool),
        cx: &Context<Self>,
    ) -> a11y::Live {
        let title = "작업을 완료하지 못했습니다";
        let palette = theme::palette(cx);
        let mut banner = banner_frame(
            "shell-error",
            Role::Alert,
            format!("{title}. {error}"),
            palette,
        )
        .child(banner_copy(
            ["shell-error-title", "shell-error-detail"],
            title,
            error.clone(),
            palette.danger,
        ));
        if *retry {
            banner = banner.child(
                Button::new("shell-error-retry")
                    .link()
                    .small()
                    .label("다시 시도")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.error = None;
                        this.load(None, cx);
                        cx.notify();
                    })),
            );
        }
        banner.live(accesskit::Live::Assertive)
    }

    /// What the restore banner says after its title, while a finished
    /// restore is announced.
    fn restore_detail(cx: &App) -> Option<String> {
        let outcome = cx.try_global::<RestoreAnnouncement>()?.0.as_ref()?;
        let mut detail = format!(
            "공지 {}건과 첨부 자료 {}개를 복원하고 무결성을 확인했습니다.",
            count(outcome.documents()),
            count(outcome.resources()),
        );
        if outcome.unavailable_resources() > 0 {
            detail.push_str(&format!(
                " 백업 당시 내려받지 못한 첨부 자료 {}개는 포함되지 않았습니다.",
                count(outcome.unavailable_resources()),
            ));
        }
        if outcome.models_needing_reinstall() > 0 {
            detail.push_str(&format!(
                " 사용할 수 없는 AI 모델 {}개는 다시 설치해 주세요.",
                count(outcome.models_needing_reinstall()),
            ));
        }
        detail.push_str(" 이전 데이터는 복구용으로 데이터 폴더에 남아 있습니다.");
        Some(detail)
    }

    fn restore_banner(detail: String, cx: &Context<Self>) -> a11y::Live {
        let title = "백업 복원을 마쳤습니다";
        let palette = theme::palette(cx);
        banner_frame(
            "restore-banner",
            Role::Status,
            format!("{title}. {detail}"),
            palette,
        )
        .child(banner_copy(
            ["restore-banner-title", "restore-banner-detail"],
            title,
            detail,
            palette.secondary,
        ))
        .child(
            Button::new("restore-banner-dismiss")
                .link()
                .small()
                .label("닫기")
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                    cx.global_mut::<RestoreAnnouncement>().0 = None;
                    cx.notify();
                })),
        )
        .live(accesskit::Live::Polite)
    }

    /// How the body with entrance `key` enters. Opening a notice (or a
    /// related one from the reader) drills in from the right; closing the
    /// reader brings the page it covered back from the left; any other
    /// swap, a change of page included, fades in place. Kept per key, so a
    /// running entrance never changes course.
    fn entrance(&mut self, key: &str) -> Enter {
        let (last, under, enter) = &self.body;
        if last == key {
            return *enter;
        }
        let reader = |key: &str| key.starts_with("reader-");
        let enter = if reader(key) {
            Enter::fade(motion::DRILL).from(motion::DRILL_SHIFT, 0.)
        } else if reader(last) && *under == self.page {
            Enter::fade(motion::DRILL).from(-motion::DRILL_SHIFT, 0.)
        } else {
            Enter::fade(motion::ENTRY_FADE)
        };
        self.body = (key.to_owned(), self.page, enter);
        enter
    }

    /// The save notice, kept while it fades out after a change of page.
    fn save_notice(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let notice = self.notice.clone().map(|notice| (notice, self.notice_key));
        motion::presence("save-notice-presence", notice, window, cx)
            .map(|shown| settings::save_notice(&shown, cx))
    }

    /// The version the update banner offers, unless it was put off or the
    /// page is 설정 (which has its own update section).
    fn update_version(&self, cx: &App) -> Option<String> {
        if matches!(self.page, Page::Settings(_)) {
            return None;
        }
        let announcement = cx.try_global::<UpdateAnnouncement>()?;
        let info = announcement.available.as_ref()?;
        (announcement.dismissed_version.as_deref() != Some(info.version.as_str()))
            .then(|| info.version.clone())
    }

    fn update_banner(version: String, cx: &mut Context<Self>) -> a11y::Live {
        let title = format!("Rhythm {version} 버전을 설치할 수 있습니다");
        let detail = "설정 → 데이터 및 정보에서 내려받으면 서명을 확인하고 설치 여부를 묻습니다. 그 전에는 아무것도 바뀌지 않습니다.";
        let palette = theme::palette(cx);
        banner_frame(
            "update-banner",
            Role::Status,
            format!("{title}. {detail}"),
            palette,
        )
        .child(banner_copy(
            ["update-banner-title", "update-banner-detail"],
            title,
            detail,
            palette.secondary,
        ))
        .child(
            div()
                .h_flex()
                .gap_2()
                .child(
                    Button::new("update-banner-open")
                        .link()
                        .small()
                        .label("업데이트 보기")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.open_settings(Pane::Data, cx);
                            this.focus_to = Some(PageFocus::About);
                        })),
                )
                .child(
                    Button::new("update-banner-dismiss")
                        .link()
                        .small()
                        .label("나중에")
                        .on_click(move |_, _, cx| {
                            cx.global_mut::<UpdateAnnouncement>().dismissed_version =
                                Some(version.clone());
                        }),
                ),
        )
        .live(accesskit::Live::Polite)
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
            // Only the date: the sidebar badges already carry the unread and new counts (#588).
            Some(sidebar::header_date(
                crate::clock::local_now().naive_local(),
            ))
        } else {
            None
        };
        div()
            .v_flex()
            .child(text::DISPLAY.apply(a11y::heading("page-title", 1, title)))
            .when_some(subtitle, |this, subtitle| {
                this.child(
                    div()
                        .id("page-subtitle")
                        .test_support()
                        .role(Role::Label)
                        .aria_value(subtitle.clone())
                        .mt(px(3.))
                        .text_size(px(13.))
                        .text_color(palette.secondary)
                        .tabular()
                        .child(subtitle),
                )
            })
    }
}

/// The gap between the parts of the page column (`gap_4`).
const PAGE_GAP: Pixels = px(16.);

/// The selection indicator gliding between sidebar entries.
const SIDEBAR_GLIDE: &str = "sidebar-glide";

/// What leads a sidebar entry: a page's icon or a board's family swatch.
#[derive(Clone, Copy)]
enum Lead<'a> {
    Icon(Name),
    Swatch(Rgba, Option<&'a str>),
}

fn sidebar_tooltip(hint: SharedString, window: &mut Window, cx: &mut App) -> AnyView {
    Tooltip::element(move |_, _| a11y::label("sidebar-tooltip", hint.clone()))
        .max_w(px(360.))
        .build(window, cx)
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

/// Where [`MainWindow::apply_focus`] moves focus.
enum PageFocus {
    /// The page column, after a page change.
    Main,
    /// The open settings pane's title.
    PaneTitle,
    /// The 정보 heading, after 업데이트 보기 opens 데이터 및 정보.
    About,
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

/// 게시판 (공지 피드 and the boards of `sogang_notices`) or 사이버캠퍼스
/// (the boards of `cybercampus`), made when the pane opens.
pub(crate) struct BoardPanes {
    pane: Pane,
    pub(crate) feed: Option<Entity<FeedPane>>,
    pub(crate) sources: Entity<SourcesPane>,
    _subscriptions: Vec<Subscription>,
}

/// 알림·백그라운드's background and notifications parts.
pub(crate) struct ProactivePanes {
    pub(crate) background: Entity<ProactivePane>,
    pub(crate) notifications: Entity<ProactivePane>,
    _subscriptions: Vec<Subscription>,
}

impl MainWindow {
    /// Makes 알림·백그라운드's parts when the pane opens, drops them when it
    /// closes, and hands them the clock setting.
    fn sync_proactive(&mut self, cx: &mut Context<Self>) {
        let open = self.page == Page::Settings(Pane::Notifications)
            && self.reader.is_none()
            && self.snapshot.is_some();
        if !open {
            self.proactive = None;
            if self.page != Page::Settings(Pane::Notifications) {
                self.reveal_history = false;
            }
            return;
        }
        let clock = self.clock();
        let scroll = self.scroll.clone();
        let panes = self.proactive.get_or_insert_with(|| {
            let [background, notifications] = [Part::Background, Part::Notifications].map(|part| {
                cx.new(|cx| ProactivePane::new(part, false, clock, scroll.clone(), cx))
            });
            let subscriptions = [&background, &notifications]
                .into_iter()
                .flat_map(|pane| {
                    [
                        cx.subscribe(pane, |this, _, event: &PaneEvent, cx| {
                            this.proactive_event(event, cx)
                        }),
                        // A part's own redraw skips the window's, which
                        // waits for both to load before revealing 알림 기록.
                        cx.observe(pane, |this, _, cx| {
                            if this.reveal_history {
                                cx.notify();
                            }
                        }),
                    ]
                })
                .collect();
            ProactivePanes {
                background,
                notifications,
                _subscriptions: subscriptions,
            }
        });
        let (background, notifications) = (panes.background.clone(), panes.notifications.clone());
        for pane in [&background, &notifications] {
            pane.update(cx, |pane, cx| pane.set_clock(clock, cx));
        }
        if self.reveal_history && background.read(cx).settled() && notifications.read(cx).settled()
        {
            // Once, after both reads: a failed one drops the reveal rather
            // than leaving it for a later 다시 시도.
            self.reveal_history = false;
            if notifications.read(cx).ready() {
                notifications.update(cx, |pane, cx| pane.reveal_history(cx));
            }
        }
    }

    pub(crate) fn proactive_panes(&self) -> Option<&ProactivePanes> {
        self.proactive.as_ref()
    }

    /// Makes 개인화 when its pane opens and drops it when it closes.
    fn sync_personalization(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.page == Page::Settings(Pane::Personalization)
            && self.reader.is_none()
            && self.snapshot.is_some();
        if !open {
            self.personalization = None;
            return;
        }
        if self.personalization.is_none() {
            let pane = cx.new(|cx| PersonalizationPane::new(false, window, cx));
            let subscription = cx.subscribe(&pane, |this, _, event, cx| {
                this.personalization_event(event, cx)
            });
            self.personalization = Some((pane, subscription));
        }
    }

    pub(crate) fn personalization_pane(&self) -> Option<&Entity<PersonalizationPane>> {
        self.personalization.as_ref().map(|(pane, _)| pane)
    }

    /// Whether a pane's save notice shows: its settings page is open, or
    /// the setup flow, which holds the only panes alive while it shows.
    fn shows_notice_of(&self, page: Page) -> bool {
        self.setup.is_some() || (self.page == page && self.reader.is_none())
    }

    pub(crate) fn personalization_event(
        &mut self,
        event: &personalization::PaneEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            personalization::PaneEvent::Notice(notice) => {
                if self.shows_notice_of(Page::Settings(Pane::Personalization)) {
                    self.notice = notice.clone();
                    if notice.is_some() {
                        self.notice_key += 1;
                    }
                }
            }
        }
        cx.notify();
    }

    /// Makes AI when its pane opens and drops it when it closes.
    fn sync_ai(&mut self, cx: &mut Context<Self>) {
        let open = self.page == Page::Settings(Pane::Ai)
            && self.reader.is_none()
            && self.snapshot.is_some();
        if !open {
            self.ai = None;
            return;
        }
        if self.ai.is_none() {
            let pane = cx.new(AiPane::new);
            let subscription = cx.subscribe(&pane, |this, _, event, cx| this.ai_event(event, cx));
            self.ai = Some((pane, subscription));
        }
    }

    pub(crate) fn ai_pane(&self) -> Option<&Entity<AiPane>> {
        self.ai.as_ref().map(|(pane, _)| pane)
    }

    /// The open list page, for view tests that hand it a page.
    #[cfg(test)]
    pub(crate) fn archive_list(&self) -> Option<&Entity<ArchiveList>> {
        self.list.as_ref().map(|(list, _)| list)
    }

    /// Builds the 게시판 or 사이버캠퍼스 pane and reads its boards on open,
    /// drops it on close, and hands it the extension switch
    /// and clock setting.
    fn sync_boards(&mut self, cx: &mut Context<Self>) {
        let pane = match self.page {
            Page::Settings(pane @ (Pane::Boards | Pane::Cybercampus))
                if self.reader.is_none() && self.snapshot.is_some() =>
            {
                pane
            }
            _ => {
                self.boards = None;
                return;
            }
        };
        if self
            .boards
            .as_ref()
            .is_some_and(|boards| boards.pane != pane)
        {
            self.boards = None;
        }
        let extension = match pane {
            Pane::Boards => extensions::NOTICES,
            _ => extensions::CYBERCAMPUS,
        };
        let enabled = self.enabled().contains(&extension);
        let clock = self.clock();
        let boards = self.boards.get_or_insert_with(|| {
            let sources = cx.new(|cx| SourcesPane::new(extension, enabled, clock, cx));
            let mut subscriptions = vec![cx.subscribe(&sources, move |this, _, event, cx| {
                this.boards_event(pane, event, cx)
            })];
            let feed = (pane == Pane::Boards).then(|| {
                let feed = cx.new(|cx| FeedPane::new(enabled, clock, cx));
                subscriptions.push(cx.subscribe(&feed, |this, _, event, cx| match event {
                    FeedEvent::Synced => this.refresh_context(cx),
                }));
                feed
            });
            BoardPanes {
                pane,
                feed,
                sources,
                _subscriptions: subscriptions,
            }
        });
        let (feed, sources) = (boards.feed.clone(), boards.sources.clone());
        sources.update(cx, |sources, cx| sources.set_context(enabled, clock, cx));
        if let Some(feed) = feed {
            feed.update(cx, |feed, cx| feed.set_context(enabled, clock, cx));
        }
    }

    pub(crate) fn board_panes(&self) -> Option<&BoardPanes> {
        self.boards.as_ref()
    }

    pub(crate) fn boards_event(&mut self, pane: Pane, event: &BoardsEvent, cx: &mut Context<Self>) {
        match event {
            BoardsEvent::Notice(notice) => {
                if self.shows_notice_of(Page::Settings(pane)) {
                    self.notice = notice.clone();
                    if notice.is_some() {
                        self.notice_key += 1;
                    }
                }
            }
            // The sidebar lists the subscribed boards and their groups.
            BoardsEvent::Changed => self.refresh_context(cx),
        }
        cx.notify();
    }

    fn ai_event(&mut self, event: &ai::PaneEvent, cx: &mut Context<Self>) {
        let ai::PaneEvent::Notice(notice) = event;
        if self.page == Page::Settings(Pane::Ai) && self.reader.is_none() {
            self.notice = notice.clone();
            if notice.is_some() {
                self.notice_key += 1;
            }
        }
        cx.notify();
    }

    pub(crate) fn proactive_event(&mut self, event: &PaneEvent, cx: &mut Context<Self>) {
        match event {
            // Only while the pane shows: a snapshot's click may have just
            // opened the reader in its place.
            PaneEvent::Notice(notice) => {
                if self.shows_notice_of(Page::Settings(Pane::Notifications)) {
                    self.notice = notice.clone();
                    if notice.is_some() {
                        self.notice_key += 1;
                    }
                }
            }
            // As a one-notice notification click opens it.
            PaneEvent::Open(activation) => self.follow(Route::Notice(activation.clone()), cx),
            PaneEvent::Activation(activation) => {
                if cx.default_global::<RoutedClicks>().first(activation) {
                    let event = Event::NoticeClicked(activation.clone());
                    if let Some(route) = Route::of(&event) {
                        self.follow(route, cx);
                    }
                }
            }
        }
        cx.notify();
    }
}

impl Render for MainWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.render_content(window, cx);
        crate::decorations::frame(content, crate::PRODUCT_NAME, close, window, cx)
    }
}

impl MainWindow {
    fn render_content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.page != Page::Settings(Pane::Data) || self.reader.is_some() || self.setup.is_some()
        {
            self.update_pane_open = false;
        }
        if self.setup.is_some() {
            return self.render_setup(window, cx);
        }
        self.sync_list(window, cx);
        self.sync_today(window, cx);
        self.sync_tasks_page(cx);
        self.sync_studium(window, cx);
        self.sync_meals(cx);
        self.sync_proactive(cx);
        self.sync_personalization(window, cx);
        self.sync_ai(cx);
        self.sync_boards(cx);
        self.apply_focus(window, cx);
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
            (Page::Settings(pane), None, None) => {
                self.settings(pane, window, cx).into_any_element()
            }
            (Page::Calendar, None, None) => self.calendar.clone().into_any_element(),
            (Page::Tasks, None, None) => div()
                .children(self.tasks_page.as_ref().map(|(page, _)| page.clone()))
                .into_any_element(),
            (Page::Studium, None, None) => div()
                .children(self.studium.as_ref().map(|(page, _)| page.clone()))
                .into_any_element(),
            (Page::Meals, None, None) => div()
                .children(self.meals.as_ref().map(|(page, _)| page.clone()))
                .into_any_element(),
            // `sync_list` has made the list of every list page.
            (
                Page::Inbox | Page::Search | Page::Bookmark | Page::Opportunities | Page::Trash,
                None,
                None,
            ) => div().into_any_element(),
        };
        let key = match (&reader, self.page) {
            (Some(reader), _) => format!("reader-{}", reader.entity_id()),
            // The pane list stays while the pane changes, so its selection
            // can glide; `settings` fades the pane in instead.
            (None, Page::Settings(_)) => "page-settings".into(),
            (None, page) => format!("page-{page:?}"),
        };
        let entrance = self.entrance(&key);
        self.sidebar_focus.prune(window);
        let save_notice = self.save_notice(window, cx);
        // Banners grow in and fold away; the page column's gap goes with them.
        let error = self
            .error
            .clone()
            .map(|error| (error, self.snapshot.is_none()));
        let error_banner = motion::presence("shell-error-presence", error, window, cx)
            .map(|shown| shown.reveal(self.error_banner(&shown.value, cx), PAGE_GAP));
        let restore_banner = motion::presence(
            "restore-banner-presence",
            Self::restore_detail(cx),
            window,
            cx,
        )
        .map(|shown| shown.reveal(Self::restore_banner(shown.value.clone(), cx), PAGE_GAP));
        let update_banner = motion::presence(
            "update-banner-presence",
            self.update_version(cx),
            window,
            cx,
        )
        .map(|shown| shown.reveal(Self::update_banner(shown.value.clone(), cx), PAGE_GAP));
        let palette = theme::palette(cx);
        let width = window.viewport_size().width;
        let icon_column = width <= spacing::NARROW_WIDTH;
        let (sidebar_width, content_x) = if icon_column {
            (spacing::SIDEBAR_ICON, spacing::CONTENT_X_NARROW)
        } else if width <= spacing::COMPACT_WIDTH {
            (spacing::SIDEBAR_COMPACT, spacing::CONTENT_X_COMPACT)
        } else {
            (spacing::SIDEBAR, spacing::CONTENT_X)
        };
        text::BODY
            .apply(div())
            .font_features(text::features())
            .relative()
            .h_flex()
            .size_full()
            .bg(palette.bg)
            .text_color(palette.text)
            .child(self.sidebar(sidebar_width, icon_column, cx))
            .child(a11y::reveal_scope(
                "page-scope",
                &self.scroll,
                div()
                    .id("page")
                    .test_support()
                    .role(Role::Main)
                    .track_focus(&self.main_focus)
                    .track_scroll(&self.scroll)
                    .v_flex()
                    .flex_1()
                    // Long text must wrap, not widen the page past the window.
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .px(content_x)
                    .when(icon_column, |page| page.pt(px(22.)).pb(px(32.)))
                    .when(!icon_column, |page| page.py_6())
                    .gap(PAGE_GAP)
                    // The reader shows the notice's own title instead.
                    .when(reader.is_none(), |page| {
                        page.child(a11y::reveal("header-unit", self.header(cx)))
                    })
                    .when_some(error_banner, |page, banner| {
                        page.section("shell-error-unit", banner)
                    })
                    .when_some(restore_banner, |page, banner| {
                        page.section("restore-banner-unit", banner)
                    })
                    .when_some(update_banner, |page, banner| {
                        page.section("update-banner-unit", banner)
                    })
                    // Page swaps animate entry only, so two pages never coexist.
                    .child(div().child(body).enter(SharedString::from(key), entrance)),
            ))
            .children(week)
            .when_some(save_notice, |root, notice| root.child(notice))
            .child(self.skip_link(palette, cx))
            // Escape closes the reader from anywhere in the window; popovers,
            // selects and dialogs bind Escape in deeper contexts (or outside
            // this tree), so they still take it first, and the reader handles
            // it itself while it has focus.
            .when_some(reader, |root, reader| {
                root.key_context(reader::CONTEXT)
                    .on_action(move |_: &CloseReader, _, cx| {
                        reader.update(cx, |_, cx| cx.emit(ReaderEvent::Close));
                    })
            })
            .into_any_element()
    }
}

impl MainWindow {
    /// 「본문으로 건너뛰기」 (`.skip-link`): out of sight above the window
    /// until it has focus, then at the top left. It comes last so it paints
    /// over the sidebar, and its tab stop (`skip_focus`) is the window's
    /// first.
    fn skip_link(&self, palette: &Palette, cx: &mut Context<Self>) -> a11y::Node {
        div()
            .id("skip-link")
            .test_support()
            .track_focus(&self.skip_focus)
            .role(Role::Button)
            .aria_label(SKIP_LINK)
            .absolute()
            .left(px(20.))
            .top(px(-100.))
            .p(px(12.))
            .rounded(px(4.))
            .bg(palette.accent_fill)
            .text_color(palette.accent_text)
            .text_size(px(13.))
            .focus(|link| link.top(px(12.)))
            // Use the accent fill's text color so the focus ring is visible.
            .focus_visible(|link| a11y::focus_ring(link, palette.accent_text))
            .child(SKIP_LINK)
            .on_press(cx.listener(|this, _: &ClickEvent, window, cx| {
                window.focus(&this.main_focus, cx);
            }))
    }

    /// The setup flow replaces the shell and drops its pages and panes.
    fn render_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // The setup flow moves focus to its own step headings.
        self.focus_to = None;
        self.reader_return = None;
        self.reader = None;
        self.list = None;
        self.today = None;
        self.tasks_page = None;
        self.studium = None;
        self.meals = None;
        self.proactive = None;
        self.ai = None;
        self.boards = None;
        self.personalization = None;
        let clock = self.clock();
        self.calendar.update(cx, |calendar, cx| {
            calendar.set_visible(false, false, clock, cx)
        });
        self.sync_setup(window, cx);
        let body = self.setup_view(window, cx);
        let save_notice = self.save_notice(window, cx);
        div()
            .font_features(text::features())
            .relative()
            .size_full()
            .child(body)
            .when_some(save_notice, |root, notice| root.child(notice))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{fit_main_window, FRAME_ALLOWANCE, MAIN_SIZE};
    use gpui_kit::{point, px, size, Bounds};

    #[test]
    fn the_main_window_and_its_frame_fit_the_work_area() {
        // A 1280×800 screen with the taskbar below: the content shrinks so
        // the frame's half above it stays on the screen.
        let work_area = Bounds::new(point(px(0.), px(0.)), size(px(1280.), px(752.)));
        let bounds = fit_main_window(work_area);
        assert_eq!(
            bounds.size,
            size(px(1180.), px(752.) - FRAME_ALLOWANCE.height)
        );
        assert!(bounds.origin.y >= FRAME_ALLOWANCE.height / 2.);
        assert!(bounds.bottom() + FRAME_ALLOWANCE.height / 2. <= work_area.bottom());

        // A large screen keeps the full size, centered in the work area,
        // which need not start at the origin.
        let work_area = Bounds::new(point(px(1920.), px(40.)), size(px(1920.), px(1040.)));
        let bounds = fit_main_window(work_area);
        assert_eq!(bounds.size, MAIN_SIZE);
        assert_eq!(bounds.center(), work_area.center());

        // A work area smaller than the minimum keeps the minimum size.
        let work_area = Bounds::new(point(px(0.), px(0.)), size(px(600.), px(500.)));
        assert_eq!(fit_main_window(work_area).size, size(px(640.), px(540.)));
    }
}
