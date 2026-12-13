//! The app as one value (#342): [`App::open`] runs the startup sequence and
//! owns every core handle; area handles such as [`App::settings`] hold the
//! methods the UI calls. The GPUI desktop shell owns windows, tray, menus
//! and OS integration and forwards
//! [`Event`]s from [`App::events`] to its UI.
//!
//! Every domain command area has its handle; the fields are private, and the
//! few things the shell itself needs (the data root, the exit flag, the parts
//! its native Studium views read) have their own accessors.

mod ai;
mod archive;
mod backup;
mod calendar;
mod cli;
mod cybercampus;
mod feed;
mod meals;
mod network;
mod personalization;
mod proactive;
mod settings;
mod studium;
#[cfg(any(test, feature = "test-support"))]
mod test_calls;
#[cfg(test)]
mod tests;
mod updater;

pub use ai::{Ai, AiSnapshot, DuplicateNotices};
pub use archive::{original_link, Archive, LocalImage};
pub use backup::Backup;
#[cfg(any(test, feature = "test-support"))]
pub use calendar::seed_academic_events_for_test;
pub use calendar::Calendar;
pub use cli::Cli;
pub use cybercampus::Cybercampus;
pub use feed::Feed;
pub use meals::Meals;
#[cfg(any(test, feature = "test-support"))]
pub use network::{TestNetwork, TestRequest};
pub use personalization::Personalization;
pub use proactive::Proactive;
pub use settings::{storage_error, Lifecycle, Settings, Snapshot};
pub use studium::{Studium, StudiumMini};
#[cfg(any(test, feature = "test-support"))]
pub use test_calls::TestCall;
pub use updater::{
    AutoCheck, PackageKind, Progress as UpdateProgress, StagedUpdate, UpdateInfo, Updater,
    UpdaterConfig,
};

use crate::{
    archive::sync,
    data_lock::{lock_data_dir, DataDirLock},
    extensions::{self, Loop, Registry},
    intelligence,
    operation_gate::{self, AdmissionGate},
    paths,
    shell::{Event, Shell, Ui},
    storage::Store,
};
use std::{
    any::Any,
    fmt,
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
};
use tokio::{runtime::Handle, sync::broadcast, task::JoinHandle};

/// What the shell hands [`App::open`].
pub struct Config {
    /// The bundle identifier, which names the data directory.
    pub identifier: String,
    /// `Rhythm/<version>` for the app's own requests. Core cannot name it
    /// itself: its package version is 0.0.0, not the app's.
    pub user_agent: &'static str,
    /// A trusted updater key and running version, supplied by keyed builds.
    pub updater: Option<UpdaterConfig>,
    /// The runtime that background loops and notification receivers run on.
    pub runtime: Handle,
    pub shell: Arc<dyn Shell>,
}

impl Config {
    fn take_updater(&mut self) -> Result<updater::State, OpenError> {
        updater::State::new(self.updater.take(), self.user_agent, &self.identifier)
            .map_err(OpenError::Failed)
    }
}

/// Why [`App::open`] did not open the app.
#[derive(Debug)]
pub enum OpenError {
    /// Another Rhythm process owns the data directory: an ordinary rejected
    /// launch, not a crash.
    Locked(String),
    /// A restore staged by the last run could not be finished. Its journal and
    /// the previous files stay, so a later launch retries.
    Restore(String),
    Failed(String),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Locked(error) | Self::Restore(error) | Self::Failed(error) => f.write_str(error),
        }
    }
}

impl std::error::Error for OpenError {}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What a Studium view owner left open when Studium was turned off, captured
/// under the Store lock so the close that follows affects only that window.
pub struct CloseTicket(pub Box<dyn Any + Send>);

/// Shell surfaces that show Studium seats (the mini window and tray).
/// Maintenance pauses them with the other background work, and turning
/// Studium off closes them.
pub trait StudiumViews: Send + Sync + 'static {
    /// Starts the view loop; again after maintenance.
    fn start(self: Arc<Self>) -> Result<(), String>;
    /// Asks the views to redraw from the current settings and seats.
    fn refresh(&self);
    fn quiesce(&self) -> BoxFuture<'_, ()>;
    /// Restarts after a maintenance attempt that gave up before acquiring.
    fn resume_after_quiesce(self: Arc<Self>) -> BoxFuture<'static, ()>;
    /// Stops for good at exit.
    fn shutdown(&self) -> BoxFuture<'_, ()>;
    /// Called under the Store lock while Studium turns off.
    fn capture_close(&self) -> Option<CloseTicket>;
    /// Closes what `capture_close` captured, after the Store lock is released.
    fn close(self: Arc<Self>, ticket: CloseTicket) -> BoxFuture<'static, Result<(), String>>;
}

pub struct App {
    _instance_lock: DataDirLock,
    store: sync::SharedStore,
    data_root: PathBuf,
    proactive: Arc<crate::proactive::Scheduler>,
    archive: Arc<sync::Controller>,
    #[cfg(any(test, feature = "test-support"))]
    fail_archive_summary: AtomicBool,
    #[cfg(any(test, feature = "test-support"))]
    fail_archive_status: AtomicBool,
    #[cfg(any(test, feature = "test-support"))]
    test_calls: test_calls::TestCalls,
    feed: Arc<crate::feed::Controller>,
    updater: Arc<updater::State>,
    studium: Arc<crate::studium::controller::Controller>,
    studium_notifications: Arc<crate::studium::notification::Notifications>,
    network: network::Network,
    registry: Registry,
    classifier: Arc<intelligence::classification::Controller>,
    models: intelligence::models::Controller,
    hardware: intelligence::models::Hardware,
    /// Serializes model installs, removals and folder changes.
    ai_gate: tokio::sync::Mutex<()>,
    /// Set once at exit; background loops and new jobs stop on it.
    maintenance_shutdown: Arc<AtomicBool>,
    operation_gate: Arc<AdmissionGate>,
    /// What the restore finished at this launch reported, for the UI.
    restore_outcome: Option<crate::backup::RestoreOutcome>,
    user_agent: &'static str,
    ui: Ui,
    runtime: Handle,
    views: OnceLock<Arc<dyn StudiumViews>>,
    started: AtomicBool,
    /// The loops the app owns, each present only while its extension is on.
    /// The scheduler's loop is the Scheduler's own.
    loops: Mutex<Loops>,
}

#[derive(Default)]
struct Loops {
    classifier: Option<ExtensionLoop>,
    feed: Option<ExtensionLoop>,
}

/// A running background loop that an extension owns.
struct ExtensionLoop {
    stop: Arc<AtomicBool>,
    task: JoinHandle<()>,
}

impl ExtensionLoop {
    /// Starts or stops the loop in `slot` to match `wanted`; returns the task
    /// it stopped. `wake` ends the loop's wait so it sees the stop at once.
    fn rematch(
        slot: &mut Option<Self>,
        wanted: bool,
        wake: impl FnOnce(),
        spawn: impl FnOnce(Arc<AtomicBool>) -> JoinHandle<()>,
    ) -> Option<JoinHandle<()>> {
        let running = slot.as_ref().is_some_and(|l| !l.task.is_finished());
        match (wanted, running) {
            (true, false) => {
                let stop = Arc::new(AtomicBool::new(false));
                *slot = Some(Self {
                    stop: stop.clone(),
                    task: spawn(stop),
                });
                None
            }
            (false, _) => {
                let stopped = slot.take().map(|running| {
                    running.stop.store(true, Ordering::Release);
                    running.task
                });
                wake();
                stopped
            }
            (true, true) => None,
        }
    }
}

impl App {
    /// Locks the data directory, finishes a restore the last run staged, opens
    /// the store and builds every controller. Nothing runs in the background
    /// until [`App::start`].
    pub fn open(mut config: Config) -> Result<Self, OpenError> {
        let updater = config.take_updater()?;
        let data_root = paths::data_root(&config.identifier).map_err(OpenError::Failed)?;
        let resources = paths::resource_dir().map_err(OpenError::Failed)?;
        // Tests never reach the operating system's credential store.
        #[cfg(not(test))]
        let archive = sync::Controller::for_identifier(&config.identifier);
        #[cfg(test)]
        let archive =
            sync::Controller::with_connector(crate::archive::cybercampus::Connector::memory());
        Self::open_in(
            data_root,
            &resources,
            config,
            updater,
            archive,
            network::Network::live,
        )
    }

    /// [`App::open`] in `data_root`, with `resources` as the resource
    /// directory and the in-memory eClass login instead of the OS credential
    /// store, for tests: it reads no environment variable and no keychain.
    /// Archive and seat requests fail locally.
    #[cfg(any(test, feature = "test-support"))]
    pub fn open_in_dir(
        data_root: PathBuf,
        resources: &Path,
        config: Config,
    ) -> Result<Self, OpenError> {
        Self::open_in_dir_with_network(data_root, resources, config, TestNetwork::offline())
    }

    /// Like [`App::open_in_dir`], with scripted archive and seat replies.
    /// Feed transport, model downloads and Cybercampus HTTP are separate.
    #[cfg(any(test, feature = "test-support"))]
    pub fn open_in_dir_with_network(
        data_root: PathBuf,
        resources: &Path,
        mut config: Config,
        network: TestNetwork,
    ) -> Result<Self, OpenError> {
        let updater = config.take_updater()?;
        let archive =
            sync::Controller::with_connector(crate::archive::cybercampus::Connector::memory());
        Self::open_in(data_root, resources, config, updater, archive, |_| {
            Ok(network::Network::Scripted(network))
        })
    }

    fn open_in(
        data_root: PathBuf,
        resources: &Path,
        config: Config,
        updater: updater::State,
        archive: Arc<sync::Controller>,
        make_network: impl FnOnce(&'static str) -> Result<network::Network, String>,
    ) -> Result<Self, OpenError> {
        let failed = |error: String| OpenError::Failed(error);
        let instance_lock = lock_data_dir(&data_root).map_err(OpenError::Locked)?;
        let restore_outcome =
            crate::backup::recover_pending_restore(&data_root).map_err(OpenError::Restore)?;
        crate::backup::remove_stale_backup_snapshots(&data_root);
        let store = Store::open(&paths::database(&data_root)).map_err(failed)?;
        store
            .catalog(&crate::archive::definitions())
            .map_err(failed)?;
        let store = Arc::new(Mutex::new(store));
        let ui = Ui::new(config.shell);
        let operation_gate = Arc::new(AdmissionGate::default());
        let studium = crate::studium::controller::Controller::new();
        let studium_notifications = crate::studium::notification::Notifications::new(
            store.clone(),
            Arc::downgrade(&studium),
            operation_gate.clone(),
            ui.clone(),
            config.runtime.clone(),
        );
        studium.attach_notifications(&studium_notifications);
        let network = make_network(config.user_agent).map_err(failed)?;
        let feed = Arc::new(crate::feed::Controller::default());
        let proactive = crate::proactive::Scheduler::new(
            store.clone(),
            archive.clone(),
            data_root.clone(),
            ui.clone(),
            config.runtime.clone(),
            config.user_agent,
            operation_gate.clone(),
        );
        // Bundled llama.cpp builds; the private runtime directory holds the
        // embedding server's socket or per-launch access key.
        let llama = paths::llama(resources);
        let runtime = paths::embedding_runtime(&data_root);
        // A server that a killed or crashed Rhythm left running still holds
        // its model in memory (#273).
        #[cfg(unix)]
        intelligence::stop_orphan(&runtime);
        let classifier = Arc::new(intelligence::classification::Controller::new(
            &llama, &runtime,
        ));
        let hardware = intelligence::models::hardware(&data_root);
        Ok(Self {
            _instance_lock: instance_lock,
            registry: Registry::new(archive.clone(), studium.clone(), feed.clone()),
            store,
            data_root,
            proactive: Arc::new(proactive),
            archive,
            #[cfg(any(test, feature = "test-support"))]
            fail_archive_summary: AtomicBool::default(),
            #[cfg(any(test, feature = "test-support"))]
            fail_archive_status: AtomicBool::default(),
            #[cfg(any(test, feature = "test-support"))]
            test_calls: Default::default(),
            feed,
            updater: Arc::new(updater),
            studium,
            studium_notifications,
            network,
            classifier,
            models: intelligence::models::Controller::new(config.user_agent),
            hardware,
            ai_gate: tokio::sync::Mutex::new(()),
            maintenance_shutdown: Arc::new(AtomicBool::new(false)),
            operation_gate,
            restore_outcome,
            user_agent: config.user_agent,
            ui,
            runtime: config.runtime,
            views: OnceLock::new(),
            started: AtomicBool::new(false),
            loops: Mutex::default(),
        })
    }

    /// A receiver for every event sent after this call. Subscribe before
    /// [`App::start`] to miss none.
    pub fn events(&self) -> broadcast::Receiver<Event> {
        self.ui.subscribe()
    }

    /// Starts the background work: seat alerts (while Studium and `proactive`
    /// are on), the shell's Studium views, the 휴지통 and notice-date loops,
    /// automatic update checks for keyed builds and the enabled extension loops.
    /// Call it once, after the shell can serve the UI's calls.
    pub fn start(&self, views: Option<Arc<dyn StudiumViews>>) {
        if self.started.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Some(views) = views {
            let _ = self.views.set(views);
        }
        if let Err(error) = self.studium_notifications.start() {
            eprintln!("Studium: 알림 수신을 시작하지 못했습니다: {error}");
        }
        if let Some(views) = self.views.get() {
            if let Err(error) = views.clone().start() {
                eprintln!("Studium: 표시 수신 시작 실패: {error}");
            }
        }
        let shutdown = &self.maintenance_shutdown;
        self.updater.start(self);
        // Nothing to stop yet: no loop runs before this call.
        drop(self.match_loops());
        self.runtime.spawn(crate::archive::run_auto_trash(
            self.store.clone(),
            self.operation_gate.clone(),
            shutdown.clone(),
        ));
        self.runtime.spawn(crate::archive::run_notice_dates(
            self.store.clone(),
            self.operation_gate.clone(),
            shutdown.clone(),
        ));
    }

    pub fn settings(&self) -> Settings<'_> {
        Settings(self)
    }

    pub fn updater(&self) -> Updater<'_> {
        Updater(self)
    }

    pub fn archive(&self) -> Archive<'_> {
        Archive(self)
    }

    pub fn ai(&self) -> Ai<'_> {
        Ai(self)
    }

    pub fn backup(&self) -> Backup<'_> {
        Backup(self)
    }

    pub fn calendar(&self) -> Calendar<'_> {
        Calendar(self)
    }

    pub fn cli(&self) -> Cli<'_> {
        Cli(self)
    }

    pub fn cybercampus(&self) -> Cybercampus<'_> {
        Cybercampus(self)
    }

    pub fn feed(&self) -> Feed<'_> {
        Feed(self)
    }

    pub fn meals(&self) -> Meals<'_> {
        Meals(self)
    }

    pub fn personalization(&self) -> Personalization<'_> {
        Personalization(self)
    }

    pub fn proactive(&self) -> Proactive<'_> {
        Proactive(self)
    }

    pub fn studium(&self) -> Studium<'_> {
        Studium(self)
    }

    /// The narrower handle for the Studium mini window.
    pub fn studium_mini(&self) -> StudiumMini<'_> {
        StudiumMini(self)
    }

    /// The store, for tests that seed it through its own API (notices the
    /// feed would bring, say).
    #[cfg(any(test, feature = "test-support"))]
    pub fn store_for_test(&self) -> &sync::SharedStore {
        &self.store
    }

    /// The data directory this app opened.
    pub fn data_root(&self) -> &Path {
        &self.data_root
    }

    /// Whether exit has begun. Loops the shell runs itself stop on it.
    pub fn exiting(&self) -> bool {
        self.maintenance_shutdown.load(Ordering::Acquire)
    }

    /// What the shell's native Studium views (mini window and tray summary)
    /// read. They hold the Store lock while they check their window state, so
    /// a window open is ordered against Studium turning off; the display loop
    /// moves into core with the mini window (#349).
    pub fn studium_view_parts(&self) -> StudiumViewParts {
        StudiumViewParts {
            store: self.store.clone(),
            controller: Arc::downgrade(&self.studium),
            gate: self.operation_gate.clone(),
        }
    }

    /// Hands a Windows toast activation (its protocol URI) to the seat alerts,
    /// the todo reminders or the notice digest that sent it.
    #[cfg(windows)]
    pub async fn notification_activation(&self, uri: &str) -> Result<bool, String> {
        if crate::studium::notification::token_from_uri(uri).is_some() {
            self.studium_notifications
                .handle_windows_activation(uri)
                .await
        } else if uri.starts_with(crate::proactive::reminder_prefix()) {
            self.proactive.handle_windows_reminder(uri).await
        } else {
            self.proactive.handle_windows_activation(uri).await
        }
    }

    /// A macOS alert clicked with no response task waiting for it, by its
    /// request id (from [`notification::listen_for_unclaimed_clicks`]): only
    /// a todo reminder's id carries a token, which opens the calendar on its
    /// day like a Windows reminder toast (#625). Any other id does nothing.
    ///
    /// [`notification::listen_for_unclaimed_clicks`]: crate::notification::listen_for_unclaimed_clicks
    #[cfg(target_os = "macos")]
    pub async fn reminder_click(&self, request_id: &str) -> Result<bool, String> {
        self.proactive.handle_macos_reminder(request_id).await
    }

    /// Starts or stops each extension-owned loop to match the stored choices
    /// and returns the loops it stopped, for the caller to join. The choices
    /// are read under the loop slot's lock, so whichever call runs last
    /// leaves the loops matching the store. Before [`App::start`] and during
    /// exit nothing starts.
    fn match_loops(&self) -> Vec<JoinHandle<()>> {
        let live = self.started.load(Ordering::Acquire)
            && !self.maintenance_shutdown.load(Ordering::Acquire);
        let mut stopped = Vec::new();
        if let Ok(mut loops) = self.loops.lock() {
            let wanted = |which: Loop| {
                live && crate::storage::with_store(&self.store, |s| extensions::runs(s, which))
                    .unwrap_or(false)
            };
            stopped.extend(ExtensionLoop::rematch(
                &mut loops.classifier,
                wanted(Loop::Classifier),
                || self.classifier.wake(),
                |stop| {
                    self.runtime.spawn(intelligence::classification::run(
                        self.classifier.clone(),
                        self.store.clone(),
                        self.models.clone(),
                        self.data_root.clone(),
                        self.maintenance_shutdown.clone(),
                        stop,
                    ))
                },
            ));
            stopped.extend(ExtensionLoop::rematch(
                &mut loops.feed,
                wanted(Loop::Feed),
                || self.feed.wake(),
                |stop| {
                    self.runtime.spawn(crate::feed::run_loop(
                        self.feed.clone(),
                        self.store.clone(),
                        self.data_root.clone(),
                        crate::feed::transport::HttpsTransport::new(self.user_agent),
                        self.operation_gate.clone(),
                        self.maintenance_shutdown.clone(),
                        stop,
                    ))
                },
            ));
        }
        // The scheduler decides under its own lock; exit stops it through
        // `shutdown`.
        if live {
            match self.proactive.start() {
                Ok(task) => stopped.extend(task),
                // Proactive operation is optional. A scheduler start failure
                // must not take away archive, AI or settings access.
                Err(error) => eprintln!("Proactive: 스케줄러를 시작하지 못했습니다: {error}"),
            }
        }
        stopped
    }

    /// Brings the extension-owned loops in line with the stored choices and
    /// waits for the ones it stopped, which release their engine first.
    async fn settle_loops(&self) {
        for stopped in self.match_loops() {
            let _ = stopped.await;
        }
    }

    /// Runs `operation` under a shared lease and the Store lock, refused while
    /// extension `id` is off.
    async fn with_extension<T>(
        &self,
        id: &str,
        operation: impl FnOnce(&Store) -> Result<T, String>,
    ) -> Result<T, String> {
        let _lease = self.operation_gate.shared().await?;
        crate::storage::with_store(&self.store, |s| {
            extensions::require(s, id)?;
            operation(s)
        })
    }

    fn views(&self) -> Option<&Arc<dyn StudiumViews>> {
        self.views.get()
    }

    fn refresh_views(&self) {
        if let Some(views) = self.views() {
            views.refresh();
        }
    }

    /// Stops every job, loop and the embedding server for exit, waiting for
    /// each. The shell calls it once when the process is about to end.
    pub async fn shutdown(&self) {
        self.maintenance_shutdown.store(true, Ordering::Release);
        // A call already past the admission gate must not start an archive
        // job or a body fetch now; `Feed::sync` checks the flag above.
        self.archive.close();
        self.archive.bodies.close();
        self.updater.shutdown().await;
        // Serialize cancellation against a start already admitted by the
        // gate but not yet registered. Starts recheck shutdown under Store.
        let studium_completion =
            crate::studium::jobs::cancel_at_boundary(&self.store, &self.studium)
                .ok()
                .flatten();
        self.registry.stop_all();
        self.models.cancel();
        if let Some(views) = self.views() {
            views.shutdown().await;
        }
        self.studium_notifications.shutdown().await;
        self.proactive.shutdown().await;
        // Joined before waiting for the sync, so it cannot start another.
        let feed_loop = self
            .loops
            .lock()
            .ok()
            .and_then(|mut loops| loops.feed.take());
        if let Some(feed_loop) = feed_loop {
            feed_loop.stop.store(true, Ordering::Release);
            self.feed.wake();
            let _ = feed_loop.task.await;
        }
        self.archive.wait().await;
        self.archive.bodies.wait().await;
        self.feed.wait().await;
        if let Some(completion) = studium_completion {
            completion.wait().await;
        } else {
            // A poisoned Store prevented capture, but Registry still
            // signalled cancellation; exit must join that job as well.
            self.studium.wait().await;
        }
        self.models.wait().await;
        self.classifier.shutdown().await;
    }

    /// Closes admission, stops every job and background loop and waits for
    /// them, for backup, restore and update installs. Dropping the guard
    /// restarts the work.
    pub async fn exclusive_maintenance(&self) -> Result<MaintenanceGuard, String> {
        let (reservation, studium_completion) = crate::studium::jobs::reserve_maintenance(
            &self.operation_gate,
            &self.store,
            &self.studium,
        )?;
        let mut preparation = MaintenancePreparation {
            reservation: Some(reservation),
            proactive: self.proactive.clone(),
            studium_notifications: self.studium_notifications.clone(),
            views: self.views().cloned(),
            runtime: self.runtime.clone(),
            armed: true,
        };
        self.archive.cancel();
        self.archive.bodies.cancel();
        self.feed.cancel();
        self.models.cancel();
        // A command admitted before the reservation may start a download
        // under the AI gate; cancel again once it has released the gate.
        let ai_gate = self.ai_gate.lock().await;
        self.models.cancel();
        drop(ai_gate);
        self.proactive.quiesce().await;
        self.studium_notifications.quiesce().await;
        if let Some(views) = self.views() {
            views.quiesce().await;
        }
        self.archive.wait().await;
        self.archive.bodies.wait().await;
        self.feed.wait().await;
        if let Some(completion) = studium_completion {
            completion.wait().await;
        }
        self.models.wait().await;
        let gate = preparation
            .reservation
            .take()
            .expect("maintenance reservation remains until exclusive acquisition")
            .acquire()
            .await?;
        // The guard takes over resuming now, so a caller dropped while the
        // classifier quiesces still restarts the work, exactly once.
        let mut guard = MaintenanceGuard {
            _gate: gate,
            classifier: self.classifier.clone(),
            proactive: self.proactive.clone(),
            studium_notifications: self.studium_notifications.clone(),
            views: self.views().cloned(),
            classifier_guard: None,
        };
        preparation.armed = false;
        // A classification batch writes SQLite; exclude it from backup/restore
        // snapshots. One already in flight is interrupted (its model load or
        // request ends and nothing is stored) and waited for before returning.
        guard.classifier_guard = Some(self.classifier.quiesce().await);
        Ok(guard)
    }
}

/// See [`App::studium_view_parts`].
pub struct StudiumViewParts {
    pub store: sync::SharedStore,
    pub controller: std::sync::Weak<crate::studium::controller::Controller>,
    pub gate: Arc<AdmissionGate>,
}

pub struct MaintenanceGuard {
    _gate: operation_gate::MaintenanceGuard,
    classifier: Arc<intelligence::classification::Controller>,
    proactive: Arc<crate::proactive::Scheduler>,
    studium_notifications: Arc<crate::studium::notification::Notifications>,
    views: Option<Arc<dyn StudiumViews>>,
    classifier_guard: Option<intelligence::classification::PauseGuard>,
}

impl MaintenanceGuard {
    /// Stops the embedding server, which maintenance leaves running while it
    /// only pauses classification. An update install needs it gone: it runs
    /// from the install folder the installer replaces. The guard keeps
    /// classification paused, so nothing restarts it.
    pub async fn stop_ai_engine(&self) -> Result<(), String> {
        self.classifier.stop_worker().await
    }

    /// Keeps maintenance closed and work stopped for the rest of the process.
    /// [`App::shutdown`] stops the classifier by taking its batch guard, so an
    /// exit requested while this guard is held must release that guard first,
    /// or the main thread blocks forever and the window stops responding.
    pub fn hold_until_exit(mut self) {
        if let Some(classifier_guard) = self.classifier_guard.take() {
            classifier_guard.release_for_exit();
        }
        std::mem::forget(self);
    }
}

impl Drop for MaintenanceGuard {
    fn drop(&mut self) {
        drop(self.classifier_guard.take());
        // Nothing to join: maintenance stopped the loop, and while
        // `proactive` is off it stays stopped.
        if let Err(error) = self.proactive.start() {
            eprintln!("Proactive: 유지보수 후 스케줄러를 다시 시작하지 못했습니다: {error}");
        }
        if let Err(error) = self.studium_notifications.start() {
            eprintln!("Studium: 유지보수 후 알림 수신을 다시 시작하지 못했습니다: {error}");
        }
        if let Some(views) = &self.views {
            if let Err(error) = views.clone().start() {
                eprintln!("Studium: 표시 재개 실패: {error}");
            }
        }
    }
}

struct MaintenancePreparation {
    reservation: Option<operation_gate::MaintenanceReservation>,
    proactive: Arc<crate::proactive::Scheduler>,
    studium_notifications: Arc<crate::studium::notification::Notifications>,
    views: Option<Arc<dyn StudiumViews>>,
    runtime: Handle,
    armed: bool,
}

impl Drop for MaintenancePreparation {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let proactive = self.proactive.clone();
        let studium_notifications = self.studium_notifications.clone();
        let views = self.views.clone();
        self.runtime.spawn(async move {
            proactive.resume_after_quiesce().await;
            studium_notifications.resume_after_quiesce().await;
            if let Some(views) = views {
                views.resume_after_quiesce().await;
            }
        });
    }
}
