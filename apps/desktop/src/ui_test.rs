//! Headless view tests (#353): the real main window over a real core app on
//! a temporary profile, driven with keys and clicks on GPUI's test platform.
//!
//! The tests read accessibility labels, roles and focus, not painted text:
//! the test platform's text system draws nothing. Only elements marked with
//! `.test_support()` (the `a11y` helpers' nodes, and the custom tab stops a
//! test needs) can be found, and an element's focus can be read only when
//! the marker comes before its `track_focus`.
//!
//! No `use gpui_kit::*` here: with `test-support` on, the glob brings in
//! GPUI's `test` attribute, which shadows the built-in `#[test]`.

use crate::{
    a11y,
    backend::Backend,
    dialog, fonts,
    nav::{Page, Pane},
    reader, shell, theme, window,
    window::MainWindow,
};
use gpui_kit::{
    test::{ElementSnapshot, TestEventExt as _, TestQueryExt as _, TestWindowExt as _},
    AnyWindowHandle, App, AppContext as _, AsyncApp, MouseButton, Role, TestAppContext, WeakEntity,
    Window,
};
use rhythm_core::{
    app::{App as Rhythm, Config, TestNetwork, UpdaterConfig},
    archive::{model::ArticleInput, sync::with_store},
    extensions,
    storage::Store,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::runtime::Runtime;

#[cfg(target_os = "macos")]
mod audit_screenshots;
#[cfg(target_os = "macos")]
mod screenshots;

/// How long a test waits for core's answers and the frames they bring; it
/// bounds only a failing test, so it leaves room for slow CI machines.
const WAIT: Duration = Duration::from_secs(20);

/// A data directory of its own for each test, removed afterwards.
struct Profile(PathBuf);

impl Profile {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "rhythm-desktop-ui-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        // Left by an earlier run that stopped halfway.
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("a temporary profile directory");
        Self(path)
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Seeds the store before the window opens, through `Store`'s own API;
/// it is given the subscribed board's ID.
pub(crate) type Seed<'a> = &'a dyn Fn(&Store, &str) -> Result<(), String>;

/// What a test starts from.
pub(crate) struct Start<'a> {
    pub(crate) page: Page,
    /// The extensions turned on before the window opens (a new profile
    /// starts with all off).
    pub(crate) extensions: &'a [&'a str],
    /// Notice titles stored in one subscribed board, newest first.
    pub(crate) notices: &'a [&'a str],
    /// More seeding, after the notices.
    pub(crate) seed: Option<Seed<'a>>,
    /// Scripted replies for archive and seat requests, offline by default.
    pub(crate) network: Option<TestNetwork>,
    /// Version on the scripted, signed-fixture manifest.
    pub(crate) updater: Option<&'static str>,
    /// Run a check against that fixture before the first window opens.
    pub(crate) cache_update: bool,
    /// Day from a reminder click before GPUI subscribes to core events.
    pub(crate) reminder_before_listening: Option<&'a str>,
    /// An eClass login in core's in-memory credential store (never the OS
    /// one), saved after the extensions are on.
    pub(crate) cybercampus_login: bool,
}

impl Default for Start<'_> {
    fn default() -> Self {
        Self {
            page: Page::Today,
            extensions: &[],
            notices: &[],
            seed: None,
            network: None,
            updater: None,
            cache_update: false,
            reminder_before_listening: None,
            cybercampus_login: false,
        }
    }
}

/// The open main window and the core app under it.
pub(crate) struct Harness {
    pub(crate) window: AnyWindowHandle,
    pub(crate) view: WeakEntity<MainWindow>,
    pub(crate) app: Arc<Rhythm>,
    runtime: Arc<Runtime>,
    gpui: AsyncApp,
    /// Last, so it is removed after core (fields drop in order): Windows
    /// cannot delete a directory whose files core still holds open.
    _profile: Profile,
}

/// Lets go of core on every path, a failed test's included: closes the
/// window and drops the `Backend` global, so the fields that follow are
/// core's last references and the profile goes after them. Errors are
/// ignored; a panic here, during a failed test's unwinding, would abort.
impl Drop for Harness {
    fn drop(&mut self) {
        let window = self.window;
        self.gpui.update(|cx| {
            let _ = cx.update_window(window, |_, window, _| window.remove_window());
            if cx.has_global::<Backend>() {
                drop(cx.remove_global::<Backend>());
            }
        });
    }
}

impl Harness {
    /// Opens core on a fresh profile (onboarding done, `start`'s
    /// extensions on, its notices stored), runs `main.rs`'s UI setup with
    /// the light theme and opens the main window at 1180×800 on
    /// `start.page`, once its settings have loaded. Core's background work
    /// (`App::start`) never runs. Archive and seat requests stay local.
    pub(crate) async fn open(cx: &mut TestAppContext, start: Start<'_>) -> Self {
        Self::open_profile(cx, start, true).await
    }

    async fn open_first_run(cx: &mut TestAppContext) -> Self {
        Self::open_profile(cx, Start::default(), false).await
    }

    async fn open_profile(cx: &mut TestAppContext, start: Start<'_>, onboarded: bool) -> Self {
        let (profile, backend, commands) = test_profile(&start, onboarded);
        let harness = Self::open_unloaded(cx, start.page, profile, backend, commands);
        harness.wait_for_snapshot(cx).await;
        harness
    }

    fn open_unloaded(
        cx: &mut TestAppContext,
        page: Page,
        profile: Profile,
        backend: Backend,
        commands: shell::Commands,
    ) -> Self {
        // Core's calls run on a tokio runtime, which the test scheduler
        // cannot drive: it has to wait for them in real time.
        cx.executor().allow_parking();
        let app = backend.app.clone();
        let runtime = backend.runtime.clone();
        let opening = cx.update(|cx| {
            init_ui(backend, commands, cx);
            window::open_on(page, cx)
        });
        cx.run_until_parked();
        ready(opening);
        let (window, view) = cx.update(|cx| window::main_window(cx));
        Self {
            window,
            view,
            app,
            runtime,
            gpui: cx.to_async(),
            _profile: profile,
        }
    }

    /// Runs `main.rs`'s UI setup with no main window, as a hidden start (at
    /// login, or `--hidden`) does. [`Hidden::show`] takes the window a later
    /// request opens.
    pub(crate) fn open_hidden(cx: &mut TestAppContext, start: Start<'_>) -> Hidden {
        let (profile, backend, commands) = test_profile(&start, true);
        cx.executor().allow_parking();
        let (app, runtime) = (backend.app.clone(), backend.runtime.clone());
        cx.update(|cx| init_ui(backend, commands, cx));
        Hidden {
            app,
            runtime,
            profile,
        }
    }

    async fn wait_for_snapshot(&self, cx: &mut TestAppContext) {
        let view = self.view.clone();
        self.until(cx, move |_, cx| {
            view.upgrade()
                .is_some_and(|view| view.read(cx).snapshot.is_some())
        })
        .await;
    }

    async fn reopen(&mut self, cx: &mut TestAppContext) {
        self.close_main(cx).await;
        let opening = cx.update(|cx| window::open_on(Page::Today, cx));
        cx.run_until_parked();
        ready(opening);
        (self.window, self.view) = cx.update(|cx| window::main_window(cx));
    }

    /// Closes the main window and waits until its view is gone.
    async fn close_main(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, _| window.remove_window())
            .expect("the main window is open");
        settle(cx, "the previous main window did not close", |_| {
            self.view.upgrade().is_none()
        })
        .await;
    }

    /// Closes the main window, runs `open` in one update, before GPUI builds
    /// any window it asks for, and lets those opens finish. Returns every
    /// window open afterwards.
    async fn reopen_with(
        &mut self,
        cx: &mut TestAppContext,
        open: impl FnOnce(&mut App),
    ) -> Vec<AnyWindowHandle> {
        self.close_main(cx).await;
        cx.update(open);
        cx.run_until_parked();
        (self.window, self.view) = cx.update(|cx| window::main_window(cx));
        self.wait_for_snapshot(cx).await;
        cx.update(|cx| cx.windows())
    }

    /// Runs `check` on the window after a fresh frame.
    pub(crate) fn read<R>(
        &self,
        cx: &mut TestAppContext,
        check: impl FnOnce(&mut Window, &mut App) -> R,
    ) -> R {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            check(window, cx)
        })
        .expect("the main window is open")
    }

    /// Waits until a dismissed confirmation has left the tree. Its controls
    /// stay queryable while the exit animation plays on GPUI's test clock,
    /// so a button sharing its label with the page would be ambiguous.
    pub(crate) async fn until_dialog_closed(&self, cx: &mut TestAppContext) {
        self.until(cx, |window, _| window.try_find("confirm-title").is_none())
            .await;
    }

    /// Plays the entrances and exits a change starts (banners growing in and
    /// folding away) to their end on GPUI's test clock: a frame starts them,
    /// then the clock passes them all.
    pub(crate) fn settle_motion(&self, cx: &mut TestAppContext) {
        self.read(cx, |_, _| ());
        cx.executor().advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
    }

    /// Presses `key` in the window.
    pub(crate) fn press(&self, cx: &mut TestAppContext, key: &str) {
        self.read(cx, |window, cx| window.press(key, cx));
    }

    /// Waits until `ready` holds on a fresh frame; fails after `WAIT`.
    pub(crate) async fn until(
        &self,
        cx: &mut TestAppContext,
        mut ready: impl FnMut(&mut Window, &mut App) -> bool,
    ) {
        let window = self.window;
        settle(cx, "the window did not reach the expected state", |cx| {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                ready(window, cx)
            })
            .expect("the main window is open")
        })
        .await;
    }

    /// Has the window read the settings again, as it does after a change
    /// it makes itself (an extension switch, say).
    pub(crate) fn reload(&self, cx: &mut TestAppContext) {
        let view = self.view.upgrade().expect("the main window is open");
        cx.update(|cx| view.update(cx, |view, cx| view.load(None, cx)));
    }

    /// Runs a core call to its end.
    pub(crate) fn core<T>(&self, call: impl AsyncFnOnce(&Rhythm) -> Result<T, String>) -> T {
        self.runtime
            .block_on(call(&self.app))
            .expect("the core call succeeds")
    }

    /// Closes the window and stops core as the app does at quit, so no
    /// task, lock or file outlives the test.
    pub(crate) async fn finish(self, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, _| window.remove_window())
            .expect("the main window is open");
        let view = self.view.clone();
        settle(cx, "the main window was not dropped in time", |_| {
            view.upgrade().is_none()
        })
        .await;
        self.runtime.block_on(self.app.shutdown());
        drop(cx.update(|cx| cx.remove_global::<Backend>()));
        // Nothing else may keep core or its runtime once the core calls in
        // flight have ended: the harness's own references are the last, so
        // core's lock and store close before the profile is removed (`Drop`).
        let (app, runtime) = (self.app.clone(), self.runtime.clone());
        settle(cx, "something still holds core or its runtime", |_| {
            Arc::strong_count(&app) == 2 && Arc::strong_count(&runtime) == 2
        })
        .await;
    }
}

/// The UI set up with no main window ([`Harness::open_hidden`]).
pub(crate) struct Hidden {
    app: Arc<Rhythm>,
    runtime: Arc<Runtime>,
    profile: Profile,
}

impl Hidden {
    /// Runs `open` and takes the main window it opens, once its settings
    /// have loaded.
    pub(crate) async fn show(
        self,
        cx: &mut TestAppContext,
        open: impl FnOnce(&mut App),
    ) -> Harness {
        cx.update(open);
        cx.run_until_parked();
        let (window, view) = cx.update(|cx| window::main_window(cx));
        let harness = Harness {
            window,
            view,
            app: self.app,
            runtime: self.runtime,
            gpui: cx.to_async(),
            _profile: self.profile,
        };
        harness.wait_for_snapshot(cx).await;
        harness
    }
}

/// The output of a task that has already finished, such as a window open
/// after `run_until_parked`: GPUI opens windows on a later turn of the
/// event loop.
pub(crate) fn ready<T: 'static>(task: gpui_kit::Task<T>) -> T {
    use std::future::Future as _;
    let mut task = std::pin::pin!(task);
    match task
        .as_mut()
        .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
    {
        std::task::Poll::Ready(output) => output,
        std::task::Poll::Pending => panic!("the task has not finished; run the executor first"),
    }
}

fn test_profile(start: &Start<'_>, onboarded: bool) -> (Profile, Backend, shell::Commands) {
    let profile = Profile::new();
    let runtime = Arc::new(test_runtime());
    let (app, commands) = open_core(&profile.0, &runtime, start);
    runtime
        .block_on(prepare(&app, start, onboarded))
        .expect("the profile is prepared");
    if let Some(day) = start.reminder_before_listening {
        app.calendar().click_reminder_for_test(day);
    }
    (profile, Backend { app, runtime }, commands)
}

fn test_runtime() -> Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("a tokio runtime")
}

fn open_core(
    profile: &Path,
    runtime: &Runtime,
    start: &Start<'_>,
) -> (Arc<Rhythm>, shell::Commands) {
    let (shell, commands) = shell::GpuiShell::new();
    let mut app = Rhythm::open_in_dir_with_network(
        profile.join("data"),
        &profile.join("resources"),
        Config {
            identifier: "io.github.hiyabye.rhythm.gpui.test".into(),
            user_agent: "Rhythm/test",
            updater: start.updater.map(|_| UpdaterConfig {
                public_key: include_str!(
                    "../../../tests/fixtures/updater-signing/disposable.key.pub"
                )
                .trim_end(),
                current_version: "0.0.0",
                endpoint: None,
            }),
            runtime: runtime.handle().clone(),
            shell: Arc::new(shell),
        },
        start.network.clone().unwrap_or_else(TestNetwork::offline),
    )
    .expect("core opens on a temporary profile");
    if let Some(version) = start.updater {
        let manifest = serde_json::json!({
            "version": version,
            "platforms": {
                "darwin-aarch64-app": {
                    "url": "https://github.com/Hiyabye/Rhythm/releases/download/v9.9.9/Rhythm.app.tar.gz",
                    "signature": include_str!("../../../tests/fixtures/updater-signing/payload-macos.sig").trim_end()
                },
                "windows-x86_64-nsis": {
                    "url": "https://github.com/Hiyabye/Rhythm/releases/download/v9.9.9/Rhythm%20GPUI_9.9.9_x64-setup.exe",
                    "signature": include_str!("../../../tests/fixtures/updater-signing/payload-windows.sig").trim_end()
                },
                "linux-x86_64-appimage": {
                    "url": "https://github.com/Hiyabye/Rhythm/releases/download/v9.9.9/Rhythm%20GPUI_9.9.9_x86_64.AppImage",
                    "signature": include_str!("../../../tests/fixtures/updater-signing/payload-linux.sig").trim_end()
                },
            }
        });
        app.script_updates(
            manifest.to_string().into_bytes(),
            include_bytes!("../../../tests/fixtures/updater-signing/payload.txt"),
        );
    }
    (Arc::new(app), commands)
}

fn init_ui(backend: Backend, commands: shell::Commands, cx: &mut App) {
    crate::init_gpui_kit(cx);
    dialog::init(cx);
    a11y::init(cx);
    reader::init(cx);
    crate::preview::init(cx);
    crate::menu::install(cx);
    fonts::register(cx);
    theme::set("light".into(), cx);
    shell::serve(commands, cx);
    shell::forward_events(backend.app.events(), cx);
    cx.set_global(backend);
    crate::menu::load(cx);
}

/// Waits until `done` holds, running GPUI's tasks in between; fails with
/// `failure` once `WAIT` has passed in real time (core answers in real
/// time, and a frame of a long list takes much longer than a test-clock
/// step, so counting steps would let a failing wait run for minutes).
///
/// Each step sleeps in real time for core, then moves GPUI's clock by
/// exactly `STEP`, so a frame that started an animation is at most one
/// step old when `done` sees it. It never awaits a GPUI timer: with
/// parking allowed, the scheduler would park the thread for up to 100 ms
/// at a time and add every millisecond slept to the clock, and on a slow
/// machine an animation could finish before the test looked (#657).
async fn settle(
    cx: &mut TestAppContext,
    failure: &str,
    mut done: impl FnMut(&mut TestAppContext) -> bool,
) {
    const STEP: Duration = Duration::from_millis(10);
    let deadline = Instant::now() + WAIT;
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "{failure} within {WAIT:?}");
        cx.executor().advance_clock(STEP);
        std::thread::sleep(STEP);
    }
}

/// Optionally completes onboarding, then turns on the extensions and stores
/// notices through core's own calls. The notices go into the first public
/// board, which is subscribed with its group while `sogang_notices` is on.
async fn prepare(app: &Rhythm, start: &Start<'_>, onboarded: bool) -> Result<(), String> {
    if onboarded {
        app.settings().complete_onboarding().await?;
    }
    if start.cache_update && app.updater().check().await?.is_none() {
        return Err("the scripted manifest has no update to cache".into());
    }
    for id in start.extensions {
        app.settings().set_extension(id, true).await?;
    }
    if start.cybercampus_login {
        app.cybercampus()
            .save_login_for_test("20260001", "test-password")?;
    }
    if start.notices.is_empty() && start.seed.is_none() {
        return Ok(());
    }
    let board = app
        .archive()
        .sources()
        .await?
        .into_iter()
        .find(|source| source.definition.supported && source.definition.family != "cybercampus")
        .ok_or("a public board")?
        .definition;
    if start.extensions.contains(&extensions::NOTICES) {
        if let Some(group) = &board.group {
            app.archive().set_group(group, true).await?;
        }
        app.archive().subscribe(&board.id, true).await?;
    }
    let board = board.id;
    with_store(app.store_for_test(), |store| {
        for (index, title) in start.notices.iter().enumerate() {
            store.upsert_article(&board, &notice(index, title), false)?;
        }
        match start.seed {
            Some(seed) => seed(store, &board),
            None => Ok(()),
        }
    })
}

/// A complete notice, published `index` days before 2026-11-20.
fn notice(index: usize, title: &str) -> ArticleInput {
    let external_id = format!("ui-test-{index}");
    let published = jiff::civil::date(2026, 11, 20)
        .checked_sub(jiff::Span::new().days(index as i64))
        .expect("a publication day");
    ArticleInput {
        canonical_url: format!("https://www.sogang.ac.kr/ko/detail/{external_id}"),
        external_id,
        title: title.into(),
        author: Some("학사지원팀".into()),
        category: Some("학사".into()),
        published_at: published.to_string(),
        modified_at: None,
        original: "{\"body\":\"본문\"}".into(),
        unsupported_body: false,
        body_html: "<p>본문</p>".into(),
        body_text: "본문".into(),
        resources: vec![],
        etag: None,
        last_modified: None,
    }
}

/// The sidebar entry named `label`.
fn entry(window: &mut Window, label: &str) -> ElementSnapshot {
    window.within("sidebar").find_by_label(label)
}

fn focused(snapshot: ElementSnapshot) -> bool {
    snapshot.focused() == Some(true)
}

/// The notice rows of the open list, top to bottom: the buttons named by a
/// notice's title and its read state (`archive::format::read_state`).
fn rows(window: &mut Window) -> Vec<ElementSnapshot> {
    window
        .within("page")
        .find_all_by_role(Role::Button)
        .into_iter()
        .filter(|button| {
            button
                .label()
                .is_some_and(|label| label.ends_with(" 읽지 않음") || label.ends_with(" 읽음"))
        })
        .collect()
}

/// The titles of the listed rows, top to bottom.
fn row_titles(window: &mut Window) -> Vec<String> {
    rows(window)
        .iter()
        .filter_map(|row| {
            let label = row.label()?;
            let title = label
                .strip_suffix(" 읽지 않음")
                .or_else(|| label.strip_suffix(" 읽음"))?;
            Some(title.to_owned())
        })
        .collect()
}

/// The row of the notice titled `title`, when the list has drawn it.
fn try_row(window: &mut Window, title: &str) -> Option<ElementSnapshot> {
    rows(window).into_iter().find(|row| {
        row.label().is_some_and(|label| {
            label
                .strip_prefix(title)
                .is_some_and(|rest| rest.starts_with(' '))
        })
    })
}

/// The row of the notice titled `title`.
fn row(window: &mut Window, title: &str) -> ElementSnapshot {
    try_row(window, title).unwrap_or_else(|| panic!("no row titled {title}"))
}

/// Clicks the element named `label` at its centre, with real hit testing.
fn click(window: &mut Window, label: &str, cx: &mut App) {
    let target = window.find_by_label(label);
    click_on(window, &target, cx);
}

/// Opens the page of the sidebar entry named `label` with a click.
fn open_page(window: &mut Window, label: &str, cx: &mut App) {
    let target = entry(window, label);
    click_on(window, &target, cx);
}

/// Opens 검색 the way the sidebar does: Return in its 검색 field.
fn open_search(window: &mut Window, cx: &mut App) {
    open_page(window, crate::window::SEARCH_FIELD, cx);
    window.press("enter", cx);
}

/// Whether the sidebar's 검색 field has keyboard focus.
fn sidebar_search_focused(harness: &Harness, window: &mut Window, cx: &mut App) -> bool {
    harness
        .view
        .upgrade()
        .is_some_and(|view| view.read(cx).sidebar_search_focus(cx).is_focused(window))
}

fn click_on(window: &mut Window, target: &ElementSnapshot, cx: &mut App) {
    assert!(target.visible(), "{:?} is visible", target.label());
    let at = target.bounds().center();
    window.pointer_move(at, None, cx);
    window.pointer_down(at, MouseButton::Left, cx);
    window.pointer_up(at, MouseButton::Left, cx);
}

/// Clicks an accessible control, scrolling the given column when necessary.
fn click_in(window: &mut Window, column: &'static str, label: &str, cx: &mut App) {
    use gpui_kit::{point, px, ScrollDelta};

    window.render_frame(cx);
    let mut target = window.find_by_label(label);
    let view = window.find(column);
    let bounds = view.bounds();
    let y = target.bounds().center().y;
    if !target.visible() || y < bounds.origin.y || y >= bounds.origin.y + bounds.size.height {
        let offset = bounds.center().y - y;
        window.scroll(column, ScrollDelta::Pixels(point(px(0.), offset)), cx);
        window.render_frame(cx);
        target = window.find_by_label(label);
    }
    click_on(window, &target, cx);
}

/// Puts `text` on the clipboard and pastes it into the focused control, as
/// the paste shortcut does.
fn paste(window: &mut Window, text: &str, cx: &mut App) {
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text.to_owned()));
    window.dispatch_action(Box::new(gpui_kit::component::input::Paste), cx);
}

fn shown(window: &Window, label: &str) -> bool {
    window.try_find_by_label(label).is_some()
}

/// Whether the named control is present and exposes no disabled flag.
fn enabled(window: &Window, label: &str) -> bool {
    window
        .try_find_by_label(label)
        .is_some_and(|node| node.disabled() != Some(true))
}

/// The list's heading (`list-heading`, an `h2` named with its count).
fn list_heading(window: &mut Window) -> Option<ElementSnapshot> {
    window.try_find("list-heading")
}

/// The page title (`page-title`, an `h1`).
fn title(window: &mut Window) -> Option<String> {
    window
        .try_find("page-title")
        .and_then(|title| title.label().map(str::to_owned))
}

const NOTICES: [&str; 3] = [
    "2027학년도 1학기 수강신청 안내",
    "겨울 계절학기 등록 안내",
    "중앙도서관 휴관 안내",
];

mod banners;
mod calendar;
mod calendar_coverage;
mod dday;
mod failures;
mod lists;
mod mail;
mod navigation;
mod notice_reader;
mod pages;
mod personalization;
mod previews;
mod settings;
mod settings_failures;
mod setup;
mod shortcuts;
mod sidebar;
mod studium;
mod trash;
mod tray;
mod updates;
