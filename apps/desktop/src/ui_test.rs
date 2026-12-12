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
        self.until(cx, |window, _| window.try_find("confirm-message").is_none())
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
    fonts::register(cx);
    theme::set("light".into(), cx);
    shell::serve(commands, cx);
    shell::forward_events(backend.app.events(), cx);
    cx.set_global(backend);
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
    let published = chrono::NaiveDate::from_ymd_opt(2026, 11, 20)
        .and_then(|day| day.checked_sub_days(chrono::Days::new(index as u64)))
        .expect("a publication day");
    ArticleInput {
        canonical_url: format!("https://www.sogang.ac.kr/ko/detail/{external_id}"),
        external_id,
        title: title.into(),
        author: Some("학사지원팀".into()),
        category: Some("학사".into()),
        published_at: published.format("%Y-%m-%d").to_string(),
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

/// The row of the notice titled `title`.
fn row(window: &mut Window, title: &str) -> ElementSnapshot {
    rows(window)
        .into_iter()
        .find(|row| {
            row.label().is_some_and(|label| {
                label
                    .strip_prefix(title)
                    .is_some_and(|rest| rest.starts_with(' '))
            })
        })
        .unwrap_or_else(|| panic!("no row titled {title}"))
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

#[gpui_kit::test]
async fn keyless_data_settings_only_offer_manual_update_steps(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Data),
            ..Start::default()
        },
    )
    .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label("설치 방법").role(), Some(Role::Button));
        assert!(!shown(window, "업데이트 확인"));
        assert!(!shown(window, "자동으로 업데이트 확인"));
    });
    // The steps unfold, then fold away and leave the tree once closed.
    let (_, footnote) = crate::settings::update_steps();
    harness.read(cx, |window, _| assert!(window.try_find(footnote).is_none()));
    harness.read(cx, |window, cx| click(window, "설치 방법", cx));
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        assert_eq!(window.find_by_label("설치 방법").expanded(), Some(true));
        assert!(window.try_find(footnote).is_some());
        click(window, "설치 방법", cx);
    });
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label("설치 방법").expanded(), Some(false));
        assert!(
            window.try_find(footnote).is_some(),
            "the steps stay while they fold"
        );
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, _| assert!(window.try_find(footnote).is_none()));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn keyed_data_settings_expose_the_persisted_switch_and_latest_status(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Data),
            updater: Some("0.0.0"),
            ..Start::default()
        },
    )
    .await;
    let auto = "자동으로 업데이트 확인";
    harness.until(cx, |window, _| enabled(window, auto)).await;
    harness.read(cx, |window, cx| {
        assert!(!shown(window, "설치 방법"));
        let switch = window.find_by_label(auto);
        assert_eq!(switch.role(), Some(Role::Switch));
        assert_eq!(switch.checked(), Some(true));
        click_in(window, "page", auto, cx);
    });
    harness
        .until(cx, |window, _| {
            window.find_by_label(auto).checked() == Some(false)
        })
        .await;
    assert!(!harness.core(async |app| app.settings().update_check()));
    harness.read(cx, |window, cx| click(window, "일반", cx));
    harness.read(cx, |window, cx| click(window, "데이터 및 정보", cx));
    harness.until(cx, |window, _| enabled(window, auto)).await;
    harness.read(cx, |window, cx| {
        assert_eq!(window.find_by_label(auto).checked(), Some(false));
        assert_eq!(
            window.find_by_label("업데이트 확인").role(),
            Some(Role::Button)
        );
        click_in(window, "page", "업데이트 확인", cx);
        window.render_frame(cx);
        let busy = window.find_by_label("확인 중…");
        assert_eq!(busy.role(), Some(Role::Button));
        assert_eq!(busy.disabled(), Some(true));
    });
    harness
        .until(cx, |window, _| shown(window, "최신 버전입니다."))
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            window.find_by_label("최신 버전입니다.").role(),
            Some(Role::Status)
        );
    });
    harness.finish(cx).await;
}

#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(windows, target_arch = "x86_64"),
    all(target_os = "linux", target_arch = "x86_64")
))]
#[gpui_kit::test]
async fn cancelling_update_confirmation_preserves_the_staged_install_action(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::General),
            updater: Some("9.9.9"),
            ..Start::default()
        },
    )
    .await;
    assert!(harness
        .core(async |app| app.updater().check().await)
        .is_some());
    harness.read(cx, |window, cx| click(window, "데이터 및 정보", cx));
    let fetch = "다운로드 및 설치";
    harness.until(cx, |window, _| enabled(window, fetch)).await;
    harness.read(cx, |window, cx| {
        assert_eq!(window.find_by_label(fetch).role(), Some(Role::Button));
        click_in(window, "page", fetch, cx);
        window.render_frame(cx);
        assert_eq!(window.find_by_label("업데이트 중…").disabled(), Some(true));
        assert_eq!(
            window.find_by_label("업데이트 다운로드").role(),
            Some(Role::ProgressIndicator)
        );
    });
    harness.until(cx, |window, _| shown(window, "취소")).await;
    harness.read(cx, |window, _| {
        assert!(focused(window.find_by_label("취소")))
    });
    // Let the entrance run on GPUI's test clock so Escape plays the exit.
    cx.executor().advance_clock(Duration::from_millis(300));
    harness.press(cx, "escape");
    harness.until_dialog_closed(cx).await;
    let install = "설치 및 다시 시작";
    harness
        .until(cx, |window, _| enabled(window, install))
        .await;
    harness.read(cx, |window, cx| {
        assert_eq!(window.find_by_label(install).role(), Some(Role::Button));
        assert!(window.try_find("update-error").is_none());
        assert_eq!(
            window
                .find_by_label("업데이트를 설치할 준비가 됐습니다.")
                .role(),
            Some(Role::Status)
        );
        click_in(window, "page", install, cx);
    });
    harness.until(cx, |window, _| shown(window, "취소")).await;
    cx.executor().advance_clock(Duration::from_millis(300));
    harness.press(cx, "escape");
    harness.until_dialog_closed(cx).await;
    harness
        .until(cx, |window, _| enabled(window, install))
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("update-error").is_none());
    });
    harness.finish(cx).await;
}

mod update_banner {
    // Some tests below need an updater package for the host.
    use super::{
        click, click_in, enabled, focused, open_page, settle, shown, title, window, App, Harness,
        Role, Start, TestAppContext,
    };
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use rhythm_core::{app::UpdateInfo, shell::Event};

    fn announce(version: &str, cx: &mut App) {
        window::apply_event(
            Event::UpdateAvailable(UpdateInfo {
                version: version.into(),
                current_version: "0.0.0".into(),
                date: None,
                notes: None,
            }),
            cx,
        );
    }

    #[gpui_kit::test]
    async fn update_banner_is_absent_without_a_key(cx: &mut TestAppContext) {
        let harness = Harness::open(cx, Start::default()).await;
        cx.update(|cx| announce("9.9.9", cx));
        harness.read(cx, |window, _| {
            assert!(window.try_find("update-banner").is_none());
            assert!(window.try_find("restore-banner").is_none());
        });
        harness.finish(cx).await;
    }

    #[gpui_kit::test]
    async fn update_banner_routes_to_about_and_remembers_dismissal(cx: &mut TestAppContext) {
        let mut harness = Harness::open(
            cx,
            Start {
                updater: Some("9.9.9"),
                ..Start::default()
            },
        )
        .await;
        harness.read(cx, |window, _| {
            assert!(window.try_find("update-banner").is_none());
        });
        cx.update(|cx| announce("9.9.9", cx));
        harness.settle_motion(cx);
        harness.read(cx, |window, cx| {
            assert_eq!(
                window
                    .try_find("update-banner")
                    .and_then(|node| node.role()),
                Some(Role::Status),
                "the update event exposes the banner as a status"
            );
            click(window, "업데이트 보기", cx);
        });
        harness
            .until(cx, |window, _| {
                window
                    .try_find_by_label("정보")
                    .is_some_and(|heading| heading.visible() && focused(heading))
            })
            .await;
        harness.settle_motion(cx);
        harness.read(cx, |window, cx| {
            assert_eq!(
                window.find("settings-pane-title").label(),
                Some("데이터 및 정보")
            );
            assert!(window.try_find("update-banner").is_none());
            click(window, "일반", cx);
        });
        harness.read(cx, |window, cx| {
            assert!(window.try_find("update-banner").is_none());
            open_page(window, "오늘", cx);
        });
        harness.settle_motion(cx);
        harness.read(cx, |window, cx| {
            assert!(enabled(window, "나중에"));
            click(window, "나중에", cx);
        });
        harness.settle_motion(cx);
        harness.read(cx, |window, _| {
            assert!(window.try_find("update-banner").is_none());
        });
        harness.reopen(cx).await;
        cx.update(|cx| announce("9.9.9", cx));
        harness.read(cx, |window, _| {
            assert!(window.try_find("update-banner").is_none());
        });
        cx.update(|cx| announce("9.9.10", cx));
        harness.read(cx, |window, _| {
            assert!(shown(window, "Rhythm 9.9.10 버전을 설치할 수 있습니다"));
        });
        harness.reopen(cx).await;
        harness.read(cx, |window, _| {
            assert!(shown(window, "Rhythm 9.9.10 버전을 설치할 수 있습니다"));
        });
        harness.finish(cx).await;
    }

    #[gpui_kit::test]
    async fn a_dismissed_banner_folds_away_without_answering_clicks(cx: &mut TestAppContext) {
        let harness = Harness::open(
            cx,
            Start {
                updater: Some("9.9.9"),
                ..Start::default()
            },
        )
        .await;
        cx.update(|cx| announce("9.9.9", cx));
        harness.settle_motion(cx);
        harness.read(cx, |window, cx| click(window, "나중에", cx));
        harness.read(cx, |window, cx| {
            assert!(
                window.try_find("update-banner").is_some(),
                "the banner stays on screen while it leaves"
            );
            click(window, "업데이트 보기", cx);
        });
        harness.settle_motion(cx);
        harness.read(cx, |window, _| {
            assert!(window.try_find("update-banner").is_none());
            assert_eq!(
                title(window).as_deref(),
                Some("오늘"),
                "a leaving banner's buttons no longer answer"
            );
        });
        harness.finish(cx).await;
    }

    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    #[gpui_kit::test]
    async fn update_banner_reads_core_when_the_window_opens(cx: &mut TestAppContext) {
        let harness = Harness::open(
            cx,
            Start {
                updater: Some("9.9.9"),
                cache_update: true,
                ..Start::default()
            },
        )
        .await;
        settle(cx, "the banner did not show core's cached update", |cx| {
            harness.read(cx, |window, _| {
                shown(window, "Rhythm 9.9.9 버전을 설치할 수 있습니다")
            })
        })
        .await;
        harness.finish(cx).await;
    }

    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    async fn open_update_settings(cx: &mut TestAppContext, version: &'static str) -> Harness {
        let harness = Harness::open(
            cx,
            Start {
                updater: Some(version),
                ..Start::default()
            },
        )
        .await;
        cx.update(|cx| announce("9.9.8", cx));
        harness.settle_motion(cx);
        harness.read(cx, |window, cx| {
            assert!(shown(window, "Rhythm 9.9.8 버전을 설치할 수 있습니다"));
            click(window, "업데이트 보기", cx);
        });
        harness
            .until(cx, |window, _| enabled(window, "업데이트 확인"))
            .await;
        harness
    }

    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    #[gpui_kit::test]
    async fn update_banner_clears_when_settings_finds_no_update(cx: &mut TestAppContext) {
        let mut harness = open_update_settings(cx, "0.0.0").await;
        harness.read(cx, |window, cx| {
            click_in(window, "page", "업데이트 확인", cx)
        });
        harness
            .until(cx, |window, _| shown(window, "최신 버전입니다."))
            .await;
        harness.read(cx, |window, cx| open_page(window, "오늘", cx));
        harness.settle_motion(cx);
        harness.read(cx, |window, _| {
            assert!(
                window.try_find("update-banner").is_none(),
                "a check that finds no update clears the old banner"
            );
        });
        harness.reopen(cx).await;
        harness.read(cx, |window, _| {
            assert!(window.try_find("update-banner").is_none());
        });
        harness.finish(cx).await;
    }

    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    #[gpui_kit::test]
    async fn update_banner_shows_the_version_found_by_settings(cx: &mut TestAppContext) {
        let harness = open_update_settings(cx, "9.9.9").await;
        harness.read(cx, |window, cx| {
            click_in(window, "page", "업데이트 확인", cx)
        });
        harness
            .until(cx, |window, _| enabled(window, "다운로드 및 설치"))
            .await;
        harness.read(cx, |window, cx| open_page(window, "오늘", cx));
        harness.read(cx, |window, _| {
            assert!(
                shown(window, "Rhythm 9.9.9 버전을 설치할 수 있습니다"),
                "the new check result replaces the announced version"
            );
        });
        harness.finish(cx).await;
    }

    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    #[gpui_kit::test]
    async fn update_banner_shows_the_version_of_a_staged_download(cx: &mut TestAppContext) {
        let harness = open_update_settings(cx, "9.9.9").await;
        // Deliver the old version to the Settings pane after its initial read.
        cx.update(|cx| announce("9.9.8", cx));
        harness
            .until(cx, |window, _| enabled(window, "다운로드 및 설치"))
            .await;
        harness.read(cx, |window, cx| {
            click_in(window, "page", "다운로드 및 설치", cx)
        });
        harness.until(cx, |window, _| shown(window, "취소")).await;
        harness.press(cx, "escape");
        harness
            .until(cx, |window, _| {
                !shown(window, "취소") && enabled(window, "설치 및 다시 시작")
            })
            .await;
        harness.read(cx, |window, cx| open_page(window, "오늘", cx));
        harness.read(cx, |window, _| {
            assert!(
                shown(window, "Rhythm 9.9.9 버전을 설치할 수 있습니다"),
                "the banner names the version that was staged"
            );
        });
        harness.finish(cx).await;
    }

    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    #[gpui_kit::test]
    async fn update_banner_ignores_a_cached_read_after_an_event_and_dismissal(
        cx: &mut TestAppContext,
    ) {
        let (release, held) = tokio::sync::oneshot::channel();
        let (finished, mut applied) = tokio::sync::oneshot::channel();
        cx.update(|cx| {
            cx.set_global(window::TestUpdateAnnouncementRead {
                release: held,
                finished,
            });
        });
        let harness = Harness::open(
            cx,
            Start {
                updater: Some("9.9.9"),
                cache_update: true,
                ..Start::default()
            },
        )
        .await;
        harness.read(cx, |window, _| {
            assert!(window.try_find("update-banner").is_none())
        });
        cx.update(|cx| announce("9.9.10", cx));
        harness.settle_motion(cx);
        harness.read(cx, |window, cx| {
            assert!(shown(window, "Rhythm 9.9.10 버전을 설치할 수 있습니다"));
            click(window, "나중에", cx);
        });
        release.send(()).expect("the open-time read is waiting");
        settle(cx, "the open-time read did not finish", |_| {
            match applied.try_recv() {
                Ok(()) => true,
                Err(tokio::sync::oneshot::error::TryRecvError::Empty) => false,
                Err(error) => panic!("the open-time read was dropped: {error}"),
            }
        })
        .await;
        harness.settle_motion(cx);
        harness.read(cx, |window, _| {
            assert!(
                window.try_find("update-banner").is_none(),
                "the cached version cannot replace the dismissed event"
            );
        });
        harness.finish(cx).await;
    }
}

mod setup_update {
    use super::{click_in, enabled, shown, Harness, Role, Start, TestAppContext};
    use crate::settings::{TestUpdateActions, UpdateAction};
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};

    const AUTO: &str = "자동으로 업데이트 확인";

    async fn open(cx: &mut TestAppContext) -> Harness {
        Harness::open_profile(
            cx,
            Start {
                updater: Some("9.9.9"),
                seed: Some(&|store, _| store.set_update_check(false)),
                ..Start::default()
            },
            false,
        )
        .await
    }

    #[gpui_kit::test]
    async fn setup_update_switch_is_absent_without_a_key(cx: &mut TestAppContext) {
        let harness = Harness::open_first_run(cx).await;
        harness.read(cx, |window, _| assert!(!shown(window, AUTO)));
        harness.finish(cx).await;
    }

    #[gpui_kit::test]
    async fn setup_update_switch_reads_and_saves_the_preference(cx: &mut TestAppContext) {
        let harness = open(cx).await;
        harness.read(cx, |window, _| {
            assert_eq!(
                window.try_find_by_label(AUTO).and_then(|node| node.role()),
                Some(Role::Switch),
                "keyed setup exposes the automatic update switch"
            );
        });
        harness.until(cx, |window, _| enabled(window, AUTO)).await;
        harness.read(cx, |window, cx| {
            assert_eq!(window.find_by_label(AUTO).checked(), Some(false));
            click_in(window, "setup-flow", AUTO, cx);
        });
        harness
            .until(cx, |window, _| {
                window.find_by_label(AUTO).checked() == Some(true)
            })
            .await;
        assert!(harness.core(async |app| app.settings().update_check()));
        harness.finish(cx).await;
    }

    #[gpui_kit::test]
    async fn setup_update_switch_keeps_the_preference_after_a_failed_save(cx: &mut TestAppContext) {
        let harness = open(cx).await;
        harness.read(cx, |window, cx| {
            assert!(shown(window, AUTO), "keyed setup has a switch to toggle");
            cx.set_global(TestUpdateActions {
                attempts: Vec::new(),
                fail: vec![UpdateAction::SavePreference(true)],
            });
        });
        harness.until(cx, |window, _| enabled(window, AUTO)).await;
        harness.read(cx, |window, cx| click_in(window, "setup-flow", AUTO, cx));
        harness.until(cx, |window, _| enabled(window, AUTO)).await;
        harness.read(cx, |window, cx| {
            assert!(cx.global::<TestUpdateActions>().fail.is_empty());
            assert_eq!(window.find_by_label(AUTO).checked(), Some(false));
        });
        assert!(!harness.core(async |app| app.settings().update_check()));
        harness.finish(cx).await;
    }

    async fn retry(harness: &Harness, cx: &mut TestAppContext, expected: &[UpdateAction]) {
        harness
            .until(cx, |window, _| {
                window
                    .try_find("update-error")
                    .is_some_and(|alert| alert.role() == Some(Role::Alert))
                    && enabled(window, "다시 시도")
            })
            .await;
        harness.read(cx, |window, cx| {
            click_in(window, "setup-flow", "다시 시도", cx);
            assert_eq!(cx.global::<TestUpdateActions>().attempts, expected);
        });
    }

    #[gpui_kit::test]
    async fn setup_update_switch_says_why_a_read_failed_and_retries(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(TestUpdateActions {
                attempts: Vec::new(),
                fail: vec![UpdateAction::Load],
            })
        });
        let harness = open(cx).await;
        retry(&harness, cx, &[UpdateAction::Load, UpdateAction::Load]).await;
        harness.until(cx, |window, _| enabled(window, AUTO)).await;
        harness.read(cx, |window, _| {
            assert_eq!(window.find_by_label(AUTO).checked(), Some(false));
            assert!(window.try_find("update-error").is_none());
        });
        harness.finish(cx).await;
    }

    #[gpui_kit::test]
    async fn setup_update_switch_says_why_a_save_failed_and_retries(cx: &mut TestAppContext) {
        let save = UpdateAction::SavePreference(true);
        let harness = open(cx).await;
        harness.read(cx, |_, cx| {
            cx.set_global(TestUpdateActions {
                attempts: Vec::new(),
                fail: vec![save],
            })
        });
        harness.until(cx, |window, _| enabled(window, AUTO)).await;
        harness.read(cx, |window, cx| click_in(window, "setup-flow", AUTO, cx));
        retry(&harness, cx, &[save, save]).await;
        harness
            .until(cx, |window, _| {
                window.find_by_label(AUTO).checked() == Some(true)
                    && window.try_find("update-error").is_none()
            })
            .await;
        assert!(harness.core(async |app| app.settings().update_check()));
        harness.finish(cx).await;
    }
}

mod update_retry {
    // Some tests below need an updater package for the host.
    use super::{
        click, click_in, enabled, shown, Duration, Harness, Page, Pane, Start, TestAppContext,
    };
    use crate::settings::{TestUpdateActions, UpdateAction as Action};
    use gpui_kit::test::TestQueryExt as _;

    async fn open(cx: &mut TestAppContext, version: &'static str, fail: Vec<Action>) -> Harness {
        cx.update(|cx| {
            cx.set_global(TestUpdateActions {
                attempts: Vec::new(),
                fail,
            })
        });
        Harness::open(
            cx,
            Start {
                page: Page::Settings(Pane::Data),
                updater: Some(version),
                ..Start::default()
            },
        )
        .await
    }

    async fn retry(harness: &Harness, cx: &mut TestAppContext, expected: &[Action]) {
        harness
            .until(cx, |window, _| enabled(window, "다시 시도"))
            .await;
        harness.read(cx, |window, cx| {
            click_in(window, "page", "다시 시도", cx);
            assert_eq!(cx.global::<TestUpdateActions>().attempts, expected);
        });
    }

    #[gpui_kit::test]
    async fn update_retry_reloads_the_automatic_check_setting(cx: &mut TestAppContext) {
        let harness = open(cx, "0.0.0", vec![Action::Load]).await;
        let auto = "자동으로 업데이트 확인";
        harness.read(cx, |window, _| assert!(!enabled(window, auto)));
        retry(&harness, cx, &[Action::Load, Action::Load]).await;
        harness.until(cx, |window, _| enabled(window, auto)).await;
        harness.read(cx, |window, _| {
            assert_eq!(window.find_by_label(auto).checked(), Some(true));
            assert!(!shown(window, "다시 시도"));
        });
        harness.finish(cx).await;
    }

    #[gpui_kit::test]
    async fn update_retry_resaves_the_intended_preference_without_checking(
        cx: &mut TestAppContext,
    ) {
        let save = Action::SavePreference(false);
        let harness = open(cx, "0.0.0", vec![save]).await;
        let auto = "자동으로 업데이트 확인";
        harness.until(cx, |window, _| enabled(window, auto)).await;
        harness.read(cx, |window, cx| click_in(window, "page", auto, cx));
        assert!(harness.core(async |app| app.settings().update_check()));
        retry(&harness, cx, &[Action::Load, save, save]).await;
        harness
            .until(cx, |window, _| {
                window.find_by_label(auto).checked() == Some(false)
            })
            .await;
        assert!(!harness.core(async |app| app.settings().update_check()));
        harness.read(cx, |window, _| assert!(!shown(window, "취소")));
        harness.finish(cx).await;
    }

    #[gpui_kit::test]
    async fn update_retry_repeats_a_failed_check(cx: &mut TestAppContext) {
        let harness = open(cx, "0.0.0", vec![Action::Check]).await;
        harness
            .until(cx, |window, _| enabled(window, "업데이트 확인"))
            .await;
        harness.read(cx, |window, cx| {
            click_in(window, "page", "업데이트 확인", cx)
        });
        retry(&harness, cx, &[Action::Load, Action::Check, Action::Check]).await;
        harness
            .until(cx, |window, _| shown(window, "최신 버전입니다."))
            .await;
        harness.finish(cx).await;
    }

    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    #[gpui_kit::test]
    async fn update_retry_repeats_a_failed_download(cx: &mut TestAppContext) {
        let harness = open(cx, "9.9.9", vec![Action::Download]).await;
        harness
            .until(cx, |window, _| enabled(window, "업데이트 확인"))
            .await;
        harness.read(cx, |window, cx| {
            click_in(window, "page", "업데이트 확인", cx)
        });
        harness
            .until(cx, |window, _| enabled(window, "다운로드 및 설치"))
            .await;
        harness.read(cx, |window, cx| {
            click_in(window, "page", "다운로드 및 설치", cx)
        });
        retry(
            &harness,
            cx,
            &[
                Action::Load,
                Action::Check,
                Action::Download,
                Action::Download,
            ],
        )
        .await;
        harness.until(cx, |window, _| shown(window, "취소")).await;
        cx.executor().advance_clock(Duration::from_millis(300));
        harness.press(cx, "escape");
        harness.until_dialog_closed(cx).await;
        harness
            .until(cx, |window, _| enabled(window, "설치 및 다시 시작"))
            .await;
        harness.finish(cx).await;
    }

    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    #[gpui_kit::test]
    async fn update_retry_confirms_and_installs_the_staged_package_again(cx: &mut TestAppContext) {
        let save = Action::SavePreference(false);
        let harness = open(cx, "9.9.9", vec![save, Action::Install, Action::Install]).await;
        harness
            .until(cx, |window, _| enabled(window, "업데이트 확인"))
            .await;
        harness.read(cx, |window, cx| {
            click_in(window, "page", "업데이트 확인", cx)
        });
        harness
            .until(cx, |window, _| enabled(window, "다운로드 및 설치"))
            .await;
        harness.read(cx, |window, cx| {
            click_in(window, "page", "다운로드 및 설치", cx)
        });
        harness.until(cx, |window, _| shown(window, "취소")).await;
        // Let the entrance run on GPUI's test clock so dismissal exercises
        // the exit animation. Its controls can still be found after closing.
        cx.executor().advance_clock(Duration::from_millis(300));
        harness.press(cx, "escape");
        harness.until(cx, |window, _| !shown(window, "취소")).await;
        let auto = "자동으로 업데이트 확인";
        harness.until(cx, |window, _| enabled(window, auto)).await;
        harness.read(cx, |window, cx| click_in(window, "page", auto, cx));
        retry(
            &harness,
            cx,
            &[Action::Load, Action::Check, Action::Download, save, save],
        )
        .await;
        harness
            .until(cx, |window, _| {
                window.find_by_label(auto).checked() == Some(false)
            })
            .await;
        harness.read(cx, |window, cx| {
            assert!(
                !shown(window, "취소"),
                "a preference retry cannot offer installation"
            );
            click_in(window, "page", "설치 및 다시 시작", cx);
        });
        harness.until(cx, |window, _| shown(window, "취소")).await;
        harness.read(cx, |window, cx| click(window, "설치 및 다시 시작", cx));
        harness.until(cx, |window, _| !shown(window, "취소")).await;
        let attempts = [
            Action::Load,
            Action::Check,
            Action::Download,
            save,
            save,
            Action::Install,
        ];
        retry(&harness, cx, &attempts).await;
        harness.until(cx, |window, _| shown(window, "취소")).await;
        harness.read(cx, |window, cx| click(window, "설치 및 다시 시작", cx));
        harness
            .until(cx, |window, _| enabled(window, "다시 시도"))
            .await;
        harness.read(cx, |_, cx| {
            assert_eq!(
                cx.global::<TestUpdateActions>().attempts,
                [attempts.as_slice(), &[Action::Install]].concat()
            );
        });
        harness.finish(cx).await;
    }
}

#[gpui_kit::test]
async fn show_requests_before_the_build_open_one_main_window(cx: &mut TestAppContext) {
    let mut harness = Harness::open(cx, Start::default()).await;
    // A Dock click and a tray click in the same turn: GPUI builds a window
    // only on a later turn, so the second request must join the first.
    let windows = harness
        .reopen_with(cx, |cx| {
            window::show_main(cx);
            window::show_main(cx);
        })
        .await;
    assert_eq!(windows, [harness.window]);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_show_request_gives_focus_to_a_main_window_opening_without_it(cx: &mut TestAppContext) {
    let mut harness = Harness::open(cx, Start::default()).await;
    // The test platform ignores `WindowOptions::focus`, and `App::activate`
    // does nothing there, so only an explicit `activate_window` makes a
    // window the active one. A login launch alone does not.
    let windows = harness.reopen_with(cx, window::reveal_main).await;
    assert_eq!(windows, [harness.window]);
    assert_ne!(cx.update(|cx| cx.active_window()), Some(harness.window));

    let windows = harness
        .reopen_with(cx, |cx| {
            window::reveal_main(cx);
            window::show_main(cx);
        })
        .await;
    assert_eq!(windows, [harness.window]);
    assert_eq!(cx.update(|cx| cx.active_window()), Some(harness.window));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_first_tab_reaches_the_skip_link_and_enter_moves_into_the_page(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Today,
            extensions: &[],
            notices: &[],
            ..Start::default()
        },
    )
    .await;
    harness.read(cx, |window, _| {
        let link = window.find("skip-link");
        assert_eq!(link.label(), Some("본문으로 건너뛰기"));
        assert_eq!(link.focused(), Some(false));
        // Out of sight until it has focus.
        assert!(!link.visible());
    });
    harness.press(cx, "tab");
    harness.read(cx, |window, _| {
        let link = window.find("skip-link");
        assert!(focused(link.clone()));
        assert!(link.visible());
    });
    harness.press(cx, "enter");
    harness.read(cx, |window, _| {
        assert!(focused(window.find("page")));
        assert!(!focused(window.find("skip-link")));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn tab_and_shift_tab_walk_the_sidebar_in_its_order(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Today,
            extensions: &[extensions::SEARCH, extensions::SAVED, extensions::CALENDAR],
            notices: &[],
            ..Start::default()
        },
    )
    .await;
    let order = ["오늘", "검색", "보관함", "캘린더", "설정"];
    harness.press(cx, "tab");
    for label in order {
        harness.press(cx, "tab");
        harness.read(cx, |window, _| {
            assert!(focused(entry(window, label)), "Tab reaches {label}");
        });
    }
    for label in order.iter().rev().skip(1) {
        harness.press(cx, "shift-tab");
        harness.read(cx, |window, _| {
            assert!(focused(entry(window, label)), "Shift-Tab reaches {label}");
        });
    }
    harness.press(cx, "shift-tab");
    harness.read(cx, |window, _| assert!(focused(window.find("skip-link"))));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_open_page_s_entry_is_marked_current(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Search,
            extensions: &[extensions::SEARCH],
            notices: &[],
            ..Start::default()
        },
    )
    .await;
    harness.read(cx, |window, _| {
        let search = entry(window, "검색");
        assert_eq!(search.description(), Some(a11y::CURRENT));
        assert_eq!(search.selected(), Some(true));
        let today = entry(window, "오늘");
        assert_eq!(today.description(), None);
        assert_eq!(today.selected(), Some(false));
        assert_eq!(title(window).as_deref(), Some("검색"));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn enter_on_a_sidebar_entry_opens_its_page_with_focus_on_the_page(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Today,
            extensions: &[extensions::SEARCH, extensions::SAVED],
            notices: &[],
            ..Start::default()
        },
    )
    .await;
    // The skip link, 오늘, 검색, 보관함.
    for _ in 0..4 {
        harness.press(cx, "tab");
    }
    harness.read(cx, |window, _| assert!(focused(entry(window, "보관함"))));
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("보관함"))
        .await;
    harness.read(cx, |window, _| {
        assert!(focused(window.find("page")));
        assert_eq!(entry(window, "보관함").description(), Some(a11y::CURRENT));
        assert_eq!(entry(window, "오늘").description(), None);
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_click_on_a_sidebar_entry_opens_its_page(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Today,
            extensions: &[extensions::CALENDAR],
            notices: &[],
            ..Start::default()
        },
    )
    .await;
    harness.read(cx, |window, cx| {
        let id = entry(window, "캘린더").path().last().cloned().unwrap();
        window.within("sidebar").click(id, cx);
    });
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("캘린더"))
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(entry(window, "캘린더").description(), Some(a11y::CURRENT));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_page_leaves_the_sidebar_with_its_extension_and_comes_back(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Today,
            extensions: &[extensions::CALENDAR],
            notices: &[],
            ..Start::default()
        },
    )
    .await;
    harness.read(cx, |window, _| {
        assert!(window
            .within("sidebar")
            .try_find_by_label("캘린더")
            .is_some());
    });
    for enabled in [false, true] {
        harness.core(async |app| {
            app.settings()
                .set_extension(extensions::CALENDAR, enabled)
                .await
        });
        harness.reload(cx);
        harness
            .until(cx, |window, _| {
                window
                    .within("sidebar")
                    .try_find_by_label("캘린더")
                    .is_some()
                    == enabled
            })
            .await;
    }
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn an_extension_turned_off_on_its_page_leaves_it_for_today(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Calendar,
            extensions: &[extensions::CALENDAR],
            notices: &[],
            ..Start::default()
        },
    )
    .await;
    harness.read(cx, |window, _| {
        assert_eq!(title(window).as_deref(), Some("캘린더"))
    });
    harness.core(async |app| {
        app.settings()
            .set_extension(extensions::CALENDAR, false)
            .await
    });
    harness.reload(cx);
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("오늘"))
        .await;
    harness.read(cx, |window, _| {
        assert!(focused(window.find("page")));
        assert_eq!(entry(window, "오늘").description(), Some(a11y::CURRENT));
    });
    harness.finish(cx).await;
}

const NOTICES: [&str; 3] = [
    "2027학년도 1학기 수강신청 안내",
    "겨울 계절학기 등록 안내",
    "중앙도서관 휴관 안내",
];

#[gpui_kit::test]
async fn the_inbox_lists_one_named_row_per_notice(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            notices: &NOTICES,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| rows(window).len() == NOTICES.len())
        .await;
    harness.read(cx, |window, _| {
        let labels: Vec<_> = rows(window)
            .iter()
            .map(|row| row.label().unwrap_or_default().to_owned())
            .collect();
        let expected: Vec<_> = NOTICES
            .iter()
            .map(|title| format!("{title} 읽지 않음"))
            .collect();
        assert_eq!(labels, expected);
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_row_opens_the_reader_and_escape_returns_focus_to_it(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            notices: &NOTICES,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| rows(window).len() == NOTICES.len())
        .await;
    // Into the page, then Tab through the list's controls to its first row.
    harness.press(cx, "tab");
    harness.press(cx, "enter");
    let mut presses = 0;
    while !harness.read(cx, |window, _| {
        rows(window).iter().any(|row| focused(row.clone()))
    }) {
        presses += 1;
        assert!(presses <= 40, "Tab reaches a notice row");
        harness.press(cx, "tab");
    }
    let first = harness.read(cx, |window, _| {
        let rows = rows(window);
        assert!(focused(rows[0].clone()), "the first row is reached first");
        rows[0].path().to_vec()
    });
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            window
                .try_find("reader-title")
                .is_some_and(|title| title.label() == Some(NOTICES[0]))
        })
        .await;
    harness.read(cx, |window, _| {
        // The reader takes the page title's place.
        assert!(window.try_find("page-title").is_none());
        assert!(rows(window).is_empty());
    });
    // Opening marks the notice read; the reader shows it once stored.
    harness
        .until(cx, |window, _| {
            window.try_find_by_label("읽지 않음으로 표시").is_some()
        })
        .await;
    harness.press(cx, "escape");
    harness
        .until(cx, |window, _| {
            rows(window)
                .iter()
                .any(|row| row.path() == first.as_slice() && focused(row.clone()))
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("reader-title").is_none());
        let label = rows(window)[0].label().unwrap_or_default().to_owned();
        assert_eq!(label, format!("{} 읽음", NOTICES[0]));
    });
    harness.finish(cx).await;
}

mod banners;
mod calendar;
mod calendar_coverage;
mod failures;
mod lists;
mod notice_reader;
mod pages;
mod personalization;
mod settings;
mod settings_failures;
mod setup;
mod sidebar;
mod studium;
mod trash;
