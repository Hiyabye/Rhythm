//! The main window: a sidebar built from the extension registry and one page
//! at a time. The list pages are ported (#347); the others are placeholders
//! (#347–#351), 캘린더 has only its export and 데이터 및 정보 only backup and
//! restore (#345). A clicked notice opens the reader (#346) in place of its
//! page, which keeps its filters and place until the reader closes.

use crate::{
    archive::{self, ArchiveList, ListEvent},
    backend::Backend,
    backup::BackupPane,
    calendar::CalendarExport,
    clock::ClockFormat,
    motion,
    nav::{self, Page, Pane, Route},
    reader::{NoticeReader, ReaderEvent},
    theme::{self, radius, spacing, text},
};
use gpui_kit::{
    base::Disableable as _,
    component::{switch::Switch, StyledExt as _},
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::{app::Snapshot, shell::Event, storage::proactive::ProactiveSettings};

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
    /// Notices in 휴지통, which keep its page reachable.
    trashed: u64,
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
    calendar: Entity<CalendarExport>,
    /// The open notice, shown in place of its page until it is closed or
    /// the page changes.
    reader: Option<(Entity<NoticeReader>, Subscription)>,
    /// The list page under the reader, made when a list page first renders.
    list: Option<(Entity<ArchiveList>, Subscription)>,
    /// Where the list was scrolled when a row opened the reader.
    list_offset: Option<Point<Pixels>>,
    scroll: ScrollHandle,
    _appearance: Subscription,
    _activation: Subscription,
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
        let mut this = Self {
            page,
            snapshot: None,
            trashed: 0,
            error: None,
            lifecycle: ProactiveSettings::default(),
            autostart: None,
            busy: false,
            pending: cx
                .has_global::<PendingRoute>()
                .then(|| cx.remove_global::<PendingRoute>().0),
            route: None,
            backup: cx.new(BackupPane::new),
            calendar: cx.new(|_| CalendarExport::default()),
            reader: None,
            list: None,
            list_offset: None,
            scroll: ScrollHandle::new(),
            _appearance: appearance,
            _activation: activation,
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
        if let Some(page) = route.arrive(&self.enabled(), self.trashed) {
            self.page = page;
            self.reader = None;
            if let Route::Notice(activation) = &route {
                self.open_reader(activation.document_id, Some(activation.revision_id), cx);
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
                // Back where the row was; a page the reader was opened on
                // without its list (a notification) starts at the top.
                this.scroll
                    .set_offset(this.list_offset.take().unwrap_or_default());
                this.refresh_list(cx);
                cx.notify();
            }
            // The 휴지통 count and the list follow trash, restore, purge,
            // read and saved state.
            ReaderEvent::Changed => {
                this.refresh_trashed(cx);
                this.refresh_list(cx);
            }
            ReaderEvent::Open(id) => {
                this.route = None;
                this.open_reader(*id, None, cx);
                cx.notify();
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
        let list = cx.new(|cx| {
            ArchiveList::new(
                page,
                String::new(),
                String::new(),
                enabled,
                clock,
                window,
                cx,
            )
        });
        let subscription = cx.subscribe(&list, |this, _, event, cx| match event {
            ListEvent::Open(id) => {
                this.list_offset = Some(this.scroll.offset());
                this.route = None;
                this.open_reader(*id, None, cx);
                cx.notify();
            }
            ListEvent::Changed => this.refresh_trashed(cx),
            ListEvent::Paged => this.scroll.set_offset(point(px(0.), px(0.))),
            ListEvent::Settings(pane) => {
                this.page = Page::Settings(*pane);
                this.route = None;
                this.reader = None;
                cx.notify();
            }
        });
        self.list = Some((list, subscription));
    }

    /// Rereads the 휴지통 count after the reader changed a notice; an
    /// emptied 휴지통 leaves its page as `load` does.
    fn refresh_trashed(&mut self, cx: &mut Context<Self>) {
        let task = cx
            .global::<Backend>()
            .run(|app| async move { Ok(app.archive().summary().await?.trashed) });
        cx.spawn(async move |this, cx| {
            let Ok(trashed) = task.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.trashed = trashed;
                if !nav::shown(this.page, &this.enabled(), trashed) {
                    this.page = Page::Today;
                    this.reader = None;
                }
                cx.notify();
            });
        })
        .detach();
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

    /// Reads the settings snapshot, the 휴지통 count and the background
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
            let trashed = app.archive().summary().await?.trashed;
            let lifecycle = app.settings().proactive().await?;
            let autostart = crate::autostart::status().ok();
            Ok((snapshot, trashed, lifecycle, autostart))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok((snapshot, trashed, lifecycle, autostart)) => {
                        this.snapshot = Some(snapshot);
                        this.trashed = trashed;
                        this.lifecycle = lifecycle;
                        this.autostart = autostart;
                        this.error = None;
                        if !nav::shown(this.page, &this.enabled(), trashed) {
                            this.page = Page::Today;
                            this.reader = None;
                        }
                        this.sync_reader(cx);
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
                this.page = target;
                this.route = None;
                this.reader = None;
                // A page opened from the sidebar starts with no filters.
                this.list = None;
                this.list_offset = None;
                cx.notify();
            }))
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.enabled();
        let items: Vec<_> = nav::primary(&enabled, self.trashed)
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                self.nav_item(
                    ("nav", index),
                    item.label,
                    item.id,
                    self.page == item.id,
                    cx,
                )
            })
            .collect();
        let settings = matches!(self.page, Page::Settings(_));
        let palette = theme::palette(cx);
        div()
            .v_flex()
            .w(spacing::SIDEBAR)
            .h_full()
            .flex_shrink_0()
            .p_2()
            .gap_0p5()
            .border_r_1()
            .border_color(palette.line)
            .bg(palette.sidebar)
            .children(items)
            .child(div().flex_1())
            .child(self.nav_item(
                "nav-settings",
                "설정",
                Page::Settings(Pane::Extensions),
                settings,
                cx,
            ))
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
        let reader = self.reader.as_ref().map(|(reader, _)| reader.clone());
        let list = self.list.as_ref().map(|(list, _)| list.clone());
        let body = match (self.page, &reader, list) {
            (_, Some(reader), _) => reader.clone().into_any_element(),
            (_, None, Some(list)) => list.into_any_element(),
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
                    .when(reader.is_none(), |page| {
                        page.child(text::DISPLAY.apply(div()).child(nav::heading(self.page)))
                    })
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
    }
}
