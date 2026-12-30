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
mod dday;
mod feed;
mod loops;
mod mail;
mod maintenance;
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
pub use dday::Dday;
pub use feed::Feed;
pub use mail::{
    AccountSync, Mail, SyncOutcome, MAX_PAGE as MAIL_MAX_PAGE, MAX_SEARCH as MAIL_MAX_SEARCH,
};
pub use maintenance::MaintenanceGuard;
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
    extensions::{self, Registry},
    intelligence,
    operation_gate::AdmissionGate,
    paths,
    shell::{Event, Shell, Ui},
    storage::Store,
};
use loops::Loops;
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
use tokio::{runtime::Handle, sync::broadcast};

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
    mail: Arc<crate::mail::Mail>,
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
        #[cfg(not(test))]
        let vault = crate::mail::credentials::Vault::native(&config.identifier);
        #[cfg(test)]
        let vault = crate::mail::credentials::Vault::memory();
        let mail = crate::mail::Mail::new(vault, crate::mail::Connector::Live);
        Self::open_in(
            data_root,
            &resources,
            config,
            updater,
            archive,
            mail,
            network::Network::live,
        )
    }

    /// [`App::open`] in `data_root`, with `resources` as the resource
    /// directory and the in-memory eClass login and mail passwords instead of
    /// the OS credential store, for tests: it reads no environment variable
    /// and no keychain. Archive, seat and mail requests fail locally.
    #[cfg(any(test, feature = "test-support"))]
    pub fn open_in_dir(
        data_root: PathBuf,
        resources: &Path,
        config: Config,
    ) -> Result<Self, OpenError> {
        Self::open_in_dir_with_network(data_root, resources, config, TestNetwork::offline())
    }

    /// Like [`App::open_in_dir`], with scripted archive and seat replies and,
    /// through [`TestNetwork::with_mail`], mail connections. Feed transport,
    /// model downloads and Cybercampus HTTP are separate.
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
        let mail = crate::mail::Mail::new(
            crate::mail::credentials::Vault::memory(),
            network.mail.clone(),
        );
        Self::open_in(data_root, resources, config, updater, archive, mail, |_| {
            Ok(network::Network::Scripted(network))
        })
    }

    fn open_in(
        data_root: PathBuf,
        resources: &Path,
        config: Config,
        updater: updater::State,
        archive: Arc<sync::Controller>,
        mail: crate::mail::Mail,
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
            registry: Registry::new(
                archive.clone(),
                studium.clone(),
                feed.clone(),
                mail.sync.clone(),
            ),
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
            mail: Arc::new(mail),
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
        self.proactive.go_live();
        self.studium_notifications.go_live();
        if let Some(views) = views {
            let _ = self.views.set(views);
        }
        if let Err(error) = self.studium_notifications.start() {
            eprintln!("열람실: 알림 수신을 시작하지 못했습니다: {error}");
        }
        if let Some(views) = self.views.get() {
            if let Err(error) = views.clone().start() {
                eprintln!("열람실: 표시 수신 시작 실패: {error}");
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

    pub fn dday(&self) -> Dday<'_> {
        Dday(self)
    }

    pub fn feed(&self) -> Feed<'_> {
        Feed(self)
    }

    pub fn mail(&self) -> Mail<'_> {
        Mail(self)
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
    /// the todo reminders, the new-mail notifications or the notice digest
    /// that sent it.
    #[cfg(windows)]
    pub async fn notification_activation(&self, uri: &str) -> Result<bool, String> {
        if crate::studium::notification::token_from_uri(uri).is_some() {
            self.studium_notifications
                .handle_windows_activation(uri)
                .await
        } else if uri.starts_with(crate::proactive::reminder_prefix()) {
            self.proactive.handle_windows_reminder(uri).await
        } else if uri.starts_with(crate::proactive::mail_prefix()) {
            self.proactive.handle_windows_mail(uri).await
        } else {
            self.proactive.handle_windows_activation(uri).await
        }
    }

    /// A macOS alert clicked with no response task waiting for it, by its
    /// request id (from [`notification::listen_for_unclaimed_clicks`]): only
    /// a todo reminder's id (`reminder.`) and a new-mail notification's id
    /// (`mail.`) carry a token, which opens the calendar on the todo's day
    /// or the 메일 page like the Windows toast (#625, #723). Any other id
    /// does nothing.
    ///
    /// [`notification::listen_for_unclaimed_clicks`]: crate::notification::listen_for_unclaimed_clicks
    #[cfg(target_os = "macos")]
    pub async fn notification_click(&self, request_id: &str) -> Result<bool, String> {
        self.proactive.handle_macos_click(request_id).await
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
        let mail_loop = self
            .loops
            .lock()
            .ok()
            .and_then(|mut loops| loops.mail.take());
        if let Some(mail_loop) = mail_loop {
            mail_loop.stop.store(true, Ordering::Release);
            self.mail.wake.notify_waiters();
            let _ = mail_loop.task.await;
        }
        self.mail.sync.wait().await;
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
}

/// See [`App::studium_view_parts`].
pub struct StudiumViewParts {
    pub store: sync::SharedStore,
    pub controller: std::sync::Weak<crate::studium::controller::Controller>,
    pub gate: Arc<AdmissionGate>,
}
