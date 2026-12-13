use super::notification::{self, DeliveryItem};
use crate::notification::permission::Authorization;
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
use crate::shell::Event;
use crate::shell::Ui;
use crate::storage::proactive::QUIET_HOURS_REASON;
use crate::{
    archive::{
        self,
        sync::{self, Controller},
    },
    operation_gate::AdmissionGate,
    storage::{
        proactive::{
            ProactiveClaim, ProactiveEventKey, ProactiveOutcome, ProactiveSettings, ProactiveTask,
            ProactiveTaskInput, SchedulerOutcome,
        },
        with_store, Settings, Store,
    },
};
use std::{
    future::Future,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    runtime::Handle,
    sync::{oneshot, watch},
    task::JoinHandle,
};

const WAKE_INTERVAL: Duration = Duration::from_secs(15);

pub struct Scheduler {
    store: sync::SharedStore,
    archive: Arc<Controller>,
    root: PathBuf,
    shell: Ui,
    /// Where the loop runs; `start` is called from setup, outside any runtime.
    runtime: Handle,
    /// The app's `Rhythm/<version>` for the eClass requests.
    user_agent: &'static str,
    operation_gate: Arc<AdmissionGate>,
    control: Mutex<Control>,
    pending_activation: Arc<Mutex<Option<notification::NotificationActivation>>>,
    /// The day of a clicked todo reminder, for a window that subscribes later.
    pending_reminder: Arc<Mutex<Option<String>>>,
    accepting_callbacks: Arc<AtomicBool>,
    callback_gate: Arc<Mutex<()>>,
}
struct Control {
    sender: watch::Sender<bool>,
    task: Option<JoinHandle<()>>,
    task_done: Option<oneshot::Receiver<()>>,
}

/// One tracked task waits for each delivered macOS alert's user response. Alerts
/// expire after 30 minutes while the rate limit allows three per ten minutes, so
/// this bound leaves headroom instead of stalling new deliveries.
const MAX_PENDING_RESPONSE_TASKS: usize = 12;

#[derive(Default)]
pub(super) struct ResponseTasks(tokio::task::JoinSet<()>);

impl ResponseTasks {
    pub(super) fn is_full(&self) -> bool {
        self.0.len() >= MAX_PENDING_RESPONSE_TASKS
    }

    #[cfg(any(target_os = "macos", target_os = "linux", test))]
    pub(super) fn spawn(&mut self, task: impl Future<Output = ()> + Send + 'static) -> bool {
        if self.is_full() {
            return false;
        }
        self.0.spawn(task);
        true
    }

    pub(super) async fn drain(&mut self) {
        while self.0.join_next().await.is_some() {}
    }
}

pub(super) struct NotificationState {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pending_activation: Arc<Mutex<Option<notification::NotificationActivation>>>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(super) pending_reminder: Arc<Mutex<Option<String>>>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(super) accepting_callbacks: Arc<AtomicBool>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(super) callback_gate: Arc<Mutex<()>>,
    pub(super) response_tasks: ResponseTasks,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(super) operation_gate: Arc<AdmissionGate>,
}

impl Scheduler {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        store: sync::SharedStore,
        archive: Arc<Controller>,
        root: PathBuf,
        shell: Ui,
        runtime: Handle,
        user_agent: &'static str,
        operation_gate: Arc<AdmissionGate>,
    ) -> Self {
        let (sender, _) = watch::channel(false);
        let callback_gate = Arc::new(Mutex::new(()));
        let pending_activation = Arc::new(Mutex::new(None));
        let accepting_callbacks = Arc::new(AtomicBool::new(true));
        Self {
            store,
            archive,
            root,
            shell,
            runtime,
            user_agent,
            operation_gate,
            control: Mutex::new(Control {
                sender,
                task: None,
                task_done: None,
            }),
            pending_activation,
            pending_reminder: Arc::new(Mutex::new(None)),
            accepting_callbacks,
            callback_gate,
        }
    }

    /// Runs the loop exactly while an extension that owns it (`proactive`) is
    /// on: starts it when it should run and is not, stops it when it should
    /// not run. The choice is read under the control lock, so whichever call
    /// comes last leaves the loop matching the store. Returns a loop it
    /// stopped, for the caller to join. Nothing starts after [`Self::shutdown`].
    pub fn start(&self) -> Result<Option<JoinHandle<()>>, String> {
        let mut control = self
            .control
            .lock()
            .map_err(|_| "스케줄러를 시작할 수 없습니다.")?;
        let running = control.task_done.as_mut().is_some_and(|done| {
            matches!(done.try_recv(), Err(oneshot::error::TryRecvError::Empty))
        });
        let wanted = self.accepting_callbacks.load(Ordering::Acquire)
            && with_store(&self.store, |s| {
                crate::extensions::runs(s, crate::extensions::Loop::Scheduler)
            })?;
        if !wanted {
            if !running {
                return Ok(None);
            }
            // The stopped loop keeps its own channel, which stays stopped;
            // a later start gets a new one and need not wait for it to end.
            let _ = control.sender.send(true);
            control.sender = watch::channel(true).0;
            control.task_done = None;
            return Ok(control.task.take());
        }
        if running {
            return Ok(None);
        }
        // `send` changes nothing once every receiver is gone, which is the
        // case after any stop; the new loop would inherit the old stop and end
        // at its first tick.
        control.sender.send_replace(false);
        let mut stop = control.sender.subscribe();
        let store = self.store.clone();
        let archive = self.archive.clone();
        let root = self.root.clone();
        let shell = self.shell.clone();
        let user_agent = self.user_agent;
        let operation_gate = self.operation_gate.clone();
        let mut notification_state = NotificationState {
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            pending_activation: self.pending_activation.clone(),
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            pending_reminder: self.pending_reminder.clone(),
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            accepting_callbacks: self.accepting_callbacks.clone(),
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            callback_gate: self.callback_gate.clone(),
            response_tasks: ResponseTasks::default(),
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            operation_gate: operation_gate.clone(),
        };
        let (done_sender, done_receiver) = oneshot::channel();
        control.task = Some(self.runtime.spawn(async move {
            let mut interval = tokio::time::interval(WAKE_INTERVAL);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    _ = interval.tick() => {
                        // `select!` may pick a ready tick over the stop signal;
                        // quiesce only cancels a sync that is already running,
                        // so a late tick must not start a new one.
                        if stop_requested(&stop) {
                            break;
                        }
                        // A lease can wait behind a backup that is waiting
                        // for the caller of a stop, so a stop must not wait
                        // for the lease.
                        let lease = tokio::select! {
                            lease = operation_gate.shared() => lease,
                            _ = stop.wait_for(|stopped| *stopped) => break,
                        };
                        if let Ok(_lease) = lease {
                            if stop_requested(&stop) {
                                break;
                            }
                            if let Err(error) = cycle(
                                &store,
                                &archive,
                                &root,
                                &shell,
                                user_agent,
                                &mut notification_state,
                                &mut stop,
                            ).await {
                                eprintln!("Proactive scheduler: {error}");
                            }
                        }
                    }
                    _ = notification_state.response_tasks.0.join_next(), if !notification_state.response_tasks.0.is_empty() => {},
                    changed = stop.changed() => if changed.is_err() || *stop.borrow() { break; },
                }
            }
            notification_state.response_tasks.drain().await;
            let _ = done_sender.send(());
        }));
        control.task_done = Some(done_receiver);
        Ok(None)
    }

    pub async fn shutdown(&self) {
        let _callback_gate = self.callback_gate.lock();
        self.accepting_callbacks.store(false, Ordering::Release);
        drop(_callback_gate);
        self.quiesce().await;
    }

    pub async fn quiesce(&self) {
        let task = if let Ok(mut control) = self.control.lock() {
            let _ = control.sender.send(true);
            self.archive.cancel();
            control.task.take()
        } else {
            None
        };
        if let Some(task) = task {
            let _ = task.await;
        }
        self.archive.wait().await;
    }

    pub async fn resume_after_quiesce(&self) {
        loop {
            let stopped = match self.control.lock() {
                Ok(mut control) => {
                    let stopping = *control.sender.borrow();
                    let stopped = match control.task_done.as_mut() {
                        Some(done) => {
                            !matches!(done.try_recv(), Err(oneshot::error::TryRecvError::Empty))
                        }
                        None => true,
                    };
                    // A maintenance call dropped before it quiesced: the loop
                    // was never asked to stop, so there is nothing to resume.
                    if !stopped && !stopping {
                        return;
                    }
                    stopped
                }
                Err(_) => {
                    eprintln!("Proactive: 유지보수 취소 후 스케줄러 상태를 복구하지 못했습니다.");
                    return;
                }
            };
            if stopped {
                self.archive.wait().await;
                // Nothing to join: the loop has stopped.
                if let Err(error) = self.start() {
                    eprintln!(
                        "Proactive: 유지보수 취소 후 스케줄러를 다시 시작하지 못했습니다: {error}"
                    );
                }
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    pub fn take_activation(&self) -> Result<Option<notification::NotificationActivation>, String> {
        self.pending_activation
            .lock()
            .map(|mut activation| activation.take())
            .map_err(|_| "알림 이동 정보를 확인할 수 없습니다.".into())
    }

    /// Whether the loop runs.
    #[cfg(test)]
    pub(crate) fn running(&self) -> bool {
        self.control
            .lock()
            .unwrap()
            .task_done
            .as_mut()
            .is_some_and(|done| matches!(done.try_recv(), Err(oneshot::error::TryRecvError::Empty)))
    }

    /// Records a clicked reminder's day as its click callback would.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_reminder_activation(&self, day: &str) {
        *self.pending_reminder.lock().unwrap() = Some(day.into());
    }

    pub fn take_reminder_activation(&self) -> Result<Option<String>, String> {
        self.pending_reminder
            .lock()
            .map(|mut day| day.take())
            .map_err(|_| "할 일 알림 이동 정보를 확인할 수 없습니다.".into())
    }

    /// A clicked Windows reminder toast, from startup or second-instance argv.
    #[cfg(windows)]
    pub async fn handle_windows_reminder(&self, uri: &str) -> Result<bool, String> {
        let Some(token) = super::reminders::token_from_uri(uri) else {
            return Ok(false);
        };
        self.handle_reminder_click(token).await
    }

    /// A clicked macOS alert that no response task of this process waits
    /// for, by its request id (#625): a reminder sent before Rhythm last
    /// quit, or one whose response task stopped waiting. Any other alert
    /// (a notice digest or seat alert) is not a reminder and does nothing.
    #[cfg(target_os = "macos")]
    pub async fn handle_macos_reminder(&self, request_id: &str) -> Result<bool, String> {
        let Some(token) = super::reminders::token_from_request_id(request_id) else {
            return Ok(false);
        };
        self.handle_reminder_click(token).await
    }

    /// Consumes a reminder token under the same gates as a response task: the
    /// operation gate, the callback gate and `accepting_callbacks`.
    #[cfg(any(windows, target_os = "macos"))]
    async fn handle_reminder_click(&self, token: &str) -> Result<bool, String> {
        let _lease = self.operation_gate.shared().await?;
        let _callback_guard = self
            .callback_gate
            .lock()
            .map_err(|_| "알림 처리 상태를 확인할 수 없습니다.")?;
        if !self.accepting_callbacks.load(Ordering::Acquire) {
            return Ok(false);
        }
        super::reminders::activate(&self.store, &self.shell, &self.pending_reminder, token)
    }

    /// Consume a Windows protocol activation after the store is initialized.
    /// Both startup argv and second-instance argv must call this same method.
    #[cfg(windows)]
    pub async fn handle_windows_activation(&self, uri: &str) -> Result<bool, String> {
        let Some(token) = crate::notification::windows::token_from_uri(uri) else {
            return Ok(false);
        };
        let _lease = self.operation_gate.shared().await?;
        let activation = {
            // Like the macOS response task, a click racing shutdown must not
            // consume its token or mark the batch delivered.
            let _callback_guard = self
                .callback_gate
                .lock()
                .map_err(|_| "알림 처리 상태를 확인할 수 없습니다.")?;
            if !self.accepting_callbacks.load(Ordering::Acquire) {
                return Ok(false);
            }
            let batch = with_store(&self.store, |store| store.notification_token_consume(token))?;
            let Some(batch) = batch else {
                return Ok(false);
            };
            let (event_id, attempt_count) = batch.attempts[0];
            let activation = notification::NotificationActivation {
                event_id,
                document_id: batch.document_id,
                revision_id: batch.revision_id,
                attempt_count,
                event_ids: batch.attempts.iter().map(|(id, _)| *id).collect(),
                event_attempts: batch.attempts,
            };
            *self
                .pending_activation
                .lock()
                .map_err(|_| "알림 이동 정보를 저장할 수 없습니다.")? = Some(activation.clone());
            activation
        };
        let shell = self.shell.clone();
        self.shell.run_on_main_thread(Box::new(move || {
            if let Err(error) = shell.show_main_window() {
                eprintln!("Lifecycle: 알림 창 복원 실패: {error}");
            }
        }))?;
        self.shell.emit(Event::NoticeClicked(activation));
        Ok(true)
    }
}

pub(super) fn profile_interval(profile: &str) -> u32 {
    match profile {
        "eco" => 60,
        "performance" => 15,
        _ => 30,
    }
}

pub(super) fn resolved_interval(requested: u32, profile: &str) -> u32 {
    if requested == 0 {
        profile_interval(profile)
    } else {
        requested
    }
}

/// The Store guard with the message of [`with_store`], for a caller that
/// keeps the lock across several steps.
pub(super) fn lock_store(
    store: &sync::SharedStore,
) -> Result<std::sync::MutexGuard<'_, Store>, String> {
    store
        .lock()
        .map_err(|_| "로컬 저장소에 접근할 수 없습니다.".to_string())
}

fn settings(store: &sync::SharedStore) -> Result<(ProactiveSettings, Settings), String> {
    with_store(store, |store| {
        Ok((store.proactive_effective_settings()?, store.settings()?))
    })
}

pub(super) fn reconcile_tasks(
    store: &sync::SharedStore,
    prefs: &ProactiveSettings,
    energy: &Settings,
) -> Result<(), String> {
    let (sources, extension_enabled) = with_store(store, |store| {
        let sources = store.sources()?;
        let mut enabled = std::collections::HashSet::new();
        for source in &sources {
            if store.source_extension_enabled(&source.definition.id)? {
                enabled.insert(source.definition.id.clone());
            }
        }
        Ok((sources, enabled))
    })?;
    let interval = resolved_interval(prefs.scheduler_interval_minutes, &energy.energy_profile);
    let active = sources
        .iter()
        .filter(|source| source.definition.supported && source.subscribed)
        .map(|source| source.definition.id.clone())
        .collect::<std::collections::HashSet<_>>();
    let current = with_store(store, |store| store.proactive_tasks())?
        .into_iter()
        .map(|task| (task.task_id.clone(), task))
        .collect::<std::collections::HashMap<_, _>>();
    // Only sources the app collects itself have tasks; public boards come
    // from the feed, whose sync has its own loop.
    for source in sources.into_iter().filter(|source| {
        source.definition.supported && archive::app_collected(&source.definition.id)
    }) {
        let task_id = format!("source:{}", source.definition.id);
        let enabled = prefs.scheduler_enabled
            && extension_enabled.contains(&source.definition.id)
            && active.contains(&source.definition.id);
        if current
            .get(&task_id)
            .is_none_or(|task| task.enabled != enabled || task.interval_minutes != interval)
        {
            with_store(store, |store| {
                store
                    .proactive_save_task(&ProactiveTaskInput {
                        task_id,
                        interval_minutes: interval,
                        enabled,
                    })
                    .map(|_| ())
            })?;
        }
    }
    Ok(())
}

fn stop_requested(stop: &watch::Receiver<bool>) -> bool {
    *stop.borrow()
}

fn task_is_active(prefs: &ProactiveSettings, extension_enabled: bool, subscribed: bool) -> bool {
    prefs.scheduler_enabled && !prefs.scheduler_paused && extension_enabled && subscribed
}

fn task_inputs(
    store: &sync::SharedStore,
    source_id: &str,
) -> Result<(ProactiveSettings, bool, bool), String> {
    with_store(store, |store| {
        let prefs = store.proactive_effective_settings()?;
        let extension_enabled = store.source_extension_enabled(source_id)?;
        let subscribed = store
            .sources()?
            .into_iter()
            .any(|source| source.definition.id == source_id && source.subscribed);
        Ok((prefs, extension_enabled, subscribed))
    })
}

pub(super) fn task_currently_active(
    store: &sync::SharedStore,
    source_id: &str,
) -> Result<bool, String> {
    let (prefs, extension_enabled, subscribed) = task_inputs(store, source_id)?;
    Ok(task_is_active(&prefs, extension_enabled, subscribed))
}

pub(super) fn can_admit_task(
    stop: &watch::Receiver<bool>,
    prefs: &ProactiveSettings,
    extension_enabled: bool,
    subscribed: bool,
) -> bool {
    !stop_requested(stop) && task_is_active(prefs, extension_enabled, subscribed)
}
pub(super) async fn cancel_or_take_scheduled_outcome(
    archive: &Arc<Controller>,
    task_id: u64,
) -> Result<Option<sync::TaskOutcome>, String> {
    if archive.cancel_task(task_id)? {
        archive.task_completion_notified(task_id).await?;
    }
    archive.take_task_outcome(task_id)
}

async fn wait_scheduled_job(
    store: &sync::SharedStore,
    archive: &Arc<Controller>,
    task_id: u64,
    source_id: &str,
    stop: &mut watch::Receiver<bool>,
) -> Result<Option<sync::TaskOutcome>, String> {
    let mut recheck = tokio::time::interval(Duration::from_secs(1));
    recheck.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        if let Some(outcome) = archive.take_task_outcome(task_id)? {
            return Ok(Some(outcome));
        }
        if stop_requested(stop) {
            return cancel_or_take_scheduled_outcome(archive, task_id).await;
        }
        tokio::select! {
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow() {
                    return cancel_or_take_scheduled_outcome(archive, task_id).await;
                }
            }
            _ = recheck.tick() => {
                if !task_currently_active(store, source_id)? {
                    return cancel_or_take_scheduled_outcome(archive, task_id).await;
                }
            }
            _ = archive.task_completion_notified(task_id) => {}
        }
    }
}

pub(super) async fn run_scheduled_task<H: archive::cybercampus::client::Http + 'static>(
    store: &sync::SharedStore,
    archive: &Arc<Controller>,
    root: &Path,
    http: &Arc<H>,
    task: &ProactiveTask,
    stop: &mut watch::Receiver<bool>,
) -> Result<ProactiveOutcome, String> {
    let source_id = task.task_id.strip_prefix("source:").unwrap_or("");
    let (prefs, enabled, subscribed) = task_inputs(store, source_id)?;
    let outcome = if stop_requested(stop) || !task_is_active(&prefs, enabled, subscribed) {
        ProactiveOutcome::Cancelled
    } else {
        match archive.start_tracked_with_transport(
            store.clone(),
            root.to_path_buf(),
            http.clone(),
            Some(vec![source_id.to_string()]),
            crate::archive::model::SyncMode::Incremental,
        ) {
            Ok((_, task_id)) => {
                match wait_scheduled_job(store, archive, task_id, source_id, stop).await? {
                    None => ProactiveOutcome::Cancelled,
                    Some(result) if result.cancelled => ProactiveOutcome::Cancelled,
                    Some(result) if result.result.is_ok() => ProactiveOutcome::Success,
                    Some(_) => ProactiveOutcome::Failure,
                }
            }
            Err(error) if error.contains("다른 동기화") => ProactiveOutcome::Skipped,
            Err(_) => {
                if task_currently_active(store, source_id)? {
                    ProactiveOutcome::Failure
                } else {
                    ProactiveOutcome::Cancelled
                }
            }
        }
    };
    let error = (outcome == ProactiveOutcome::Failure).then_some("정보원 동기화에 실패했습니다.");
    with_store(store, |store| {
        store
            .proactive_record_task_outcome(&task.task_id, outcome, error)
            .map(|_| ())
    })?;
    Ok(outcome)
}

async fn cycle(
    store: &sync::SharedStore,
    archive: &Arc<Controller>,
    root: &Path,
    shell: &Ui,
    user_agent: &'static str,
    notifications: &mut NotificationState,
    stop: &mut watch::Receiver<bool>,
) -> Result<(), String> {
    let (prefs, energy) = settings(store)?;
    with_store(store, |store| {
        store.proactive_finalize_expired_claims().map(|_| ())
    })?;
    reconcile_tasks(store, &prefs, &energy)?;
    // A notice that cannot be sent is reported at the end of the pass: it
    // must not hold a todo reminder past its moment.
    let mut notification_error = None;
    if prefs.scheduler_enabled && !prefs.scheduler_paused {
        let due = with_store(store, |store| store.proactive_due_tasks())?;
        let http = Arc::new(archive::cybercampus::client::Reqwest::new(user_agent));
        let mut failures = 0;
        let mut successes = 0;
        let mut cancelled = 0;
        let mut skipped = 0;
        for task in &due {
            if stop_requested(stop) {
                break;
            }
            let source_id = task
                .task_id
                .strip_prefix("source:")
                .unwrap_or("")
                .to_string();
            let mut task_stop = stop.clone();
            let (outcome, discovery_error) = wait_for_scheduled_task_and_notifications(
                run_scheduled_task(store, archive, root, &http, task, &mut task_stop),
                store,
                shell,
                notifications,
                stop,
            )
            .await?;
            if notification_error.is_none() {
                notification_error = discovery_error;
            }
            match outcome {
                ProactiveOutcome::Failure => failures += 1,
                ProactiveOutcome::Success => successes += 1,
                ProactiveOutcome::Cancelled => cancelled += 1,
                ProactiveOutcome::Skipped => skipped += 1,
            }
            if stop_requested(stop) {
                break;
            }
            let (updated, extension, subscribed) = task_inputs(store, &source_id)?;
            if can_admit_task(stop, &updated, extension, subscribed) {
                if let Err(error) =
                    discover_and_deliver(store, &updated, shell, notifications, stop).await
                {
                    notification_error.get_or_insert(error);
                }
            }
        }
        if !due.is_empty() {
            let outcome = if failures == due.len() {
                SchedulerOutcome::Failure
            } else if failures > 0 || (successes > 0 && (cancelled > 0 || skipped > 0)) {
                SchedulerOutcome::Partial
            } else if successes > 0 {
                SchedulerOutcome::Success
            } else if cancelled == due.len() {
                SchedulerOutcome::Cancelled
            } else {
                SchedulerOutcome::Skipped
            };
            with_store(store, |store| {
                store
                    .proactive_record_scheduler_run(
                        outcome,
                        failures
                            .gt(&0)
                            .then_some("일부 정보원 동기화가 실패했습니다."),
                    )
                    .map(|_| ())
            })?;
        }
    }
    if !stop_requested(stop) {
        let (current, _) = settings(store)?;
        if should_discover_notifications(&current) {
            if let Err(error) =
                discover_and_deliver(store, &current, shell, notifications, stop).await
            {
                notification_error.get_or_insert(error);
            }
            super::reminders::deliver(store, shell, notifications, stop).await?;
        }
    }
    notification_error.map_or(Ok(()), Err)
}

async fn wait_for_scheduled_task_and_notifications<F>(
    task: F,
    store: &sync::SharedStore,
    shell: &Ui,
    notifications: &mut NotificationState,
    stop: &mut watch::Receiver<bool>,
) -> Result<(ProactiveOutcome, Option<String>), String>
where
    F: Future<Output = Result<ProactiveOutcome, String>>,
{
    tokio::pin!(task);
    let mut notification_error = None;
    let mut notification_tick =
        tokio::time::interval_at(tokio::time::Instant::now() + WAKE_INTERVAL, WAKE_INTERVAL);
    notification_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            result = &mut task => {
                return result.map(|outcome| (outcome, notification_error));
            }
            _ = notification_tick.tick() => {
                match settings(store) {
                    Ok((prefs, _)) if should_discover_notifications(&prefs) => {
                        if let Err(error) =
                            discover_and_deliver(store, &prefs, shell, notifications, stop).await
                        {
                            notification_error.get_or_insert(error);
                        }
                        // A long sync must not hold a reminder past its moment.
                        if let Err(error) =
                            super::reminders::deliver(store, shell, notifications, stop).await
                        {
                            notification_error.get_or_insert(error);
                        }
                    }
                    Ok(_) => {}
                    Err(error) => {
                        notification_error.get_or_insert(error);
                    }
                }
            }
        }
    }
}

pub(super) fn quiet_end_delay_minutes(
    quiet: &crate::storage::proactive::QuietHours,
    local_minutes: u16,
) -> Option<u32> {
    if !quiet.contains(local_minutes) {
        return None;
    }
    let (_, end) = quiet.window()?;
    let remaining = (u32::from(end) + 24 * 60 - u32::from(local_minutes)) % (24 * 60);
    Some(remaining.max(1))
}

pub(super) fn should_discover_notifications(prefs: &ProactiveSettings) -> bool {
    prefs.notifications_enabled
}

/// Whether discovery may claim events for the current OS authorization.
/// macOS proceeds unless the user denied or has not yet granted permission
/// (quiet hours still defer). Windows WinRT requires a verified installed
/// identity and protocol owner; otherwise nothing is claimed, even in quiet
/// hours, because no sender could ever display it.
pub(super) fn notification_authorization_permits(
    authorization: Authorization,
    quiet: bool,
) -> bool {
    if cfg!(windows) {
        authorization == Authorization::Authorized
    } else {
        quiet
            || !matches!(
                authorization,
                Authorization::Denied | Authorization::NotDetermined
            )
    }
}

pub(super) fn available_notification_slots(recent_attempts: u32) -> usize {
    notification::RATE_LIMIT.saturating_sub(recent_attempts) as usize
}

/// Re-reads the complete delivery policy and current source/document state.
/// Deferred or suppressed items are recorded and dropped; the caller holds the
/// store lock through the following reservation.
pub(super) fn revalidate_delivery_batch(
    store: &Store,
    items: Vec<DeliveryItem>,
) -> Result<Vec<DeliveryItem>, String> {
    let prefs = store.proactive_effective_settings()?;
    let local_minutes = store.proactive_local_minutes()?;
    let quiet_delay = quiet_end_delay_minutes(&prefs.quiet_hours, local_minutes);
    if !prefs.notifications_enabled || quiet_delay.is_some() {
        let minutes = quiet_delay.unwrap_or(1);
        for item in items {
            store.proactive_defer_event(
                item.event_id,
                item.attempt_count,
                minutes,
                Some(if prefs.notifications_enabled {
                    QUIET_HOURS_REASON
                } else {
                    "알림이 꺼져 있어 나중에 다시 확인합니다."
                }),
            )?;
        }
        return Ok(Vec::new());
    }
    let mut eligible = Vec::with_capacity(items.len());
    for mut item in items {
        let candidate = store.proactive_event_candidate(item.event_id)?;
        let score = store.personalization_notification_score(item.document_id)?;
        if let Some(reason) = notification::suppression_reason(
            candidate.source_active,
            prefs.notification_sensitivity,
            score.as_ref(),
        ) {
            store.proactive_suppress_event(
                item.event_id,
                Some(item.attempt_count),
                Some(&reason),
            )?;
            continue;
        }
        item.source_id = candidate.source_id;
        item.source_name = candidate.source_name;
        item.title = candidate.title;
        eligible.push(item);
    }
    Ok(eligible)
}

/// Hands claimed events back after an error, without a spent attempt when
/// nothing was reserved. Events already deferred, suppressed or reserved by the
/// failed step no longer match the claim and are skipped; cleanup errors are
/// ignored because the lease would release them anyway.
fn release_claims(store: &Store, attempts: &[(i64, u32)]) {
    for (id, attempt) in attempts {
        let _ = store.proactive_defer_event(*id, *attempt, 1, None);
    }
}

/// macOS hands off asynchronously, so revalidation and attempt reservation
/// share one lock and the send happens after it is released.
#[cfg(any(not(windows), test))]
pub(super) fn reserve_delivery_batch(
    shared: &sync::SharedStore,
    items: Vec<DeliveryItem>,
) -> Result<Vec<DeliveryItem>, String> {
    let store = lock_store(shared)?;
    let claimed = items
        .iter()
        .map(|item| (item.event_id, item.attempt_count))
        .collect::<Vec<_>>();
    let reserved = reserve_locked(&store, items);
    if reserved.is_err() {
        release_claims(&store, &claimed);
    }
    reserved
}

#[cfg(any(not(windows), test))]
fn reserve_locked(store: &Store, items: Vec<DeliveryItem>) -> Result<Vec<DeliveryItem>, String> {
    let eligible = revalidate_delivery_batch(store, items)?;
    if eligible.is_empty() {
        return Ok(eligible);
    }
    let attempts = eligible
        .iter()
        .map(|item| (item.event_id, item.attempt_count))
        .collect::<Vec<_>>();
    if !store.proactive_reserve_delivery_attempts(&attempts)? {
        for item in &eligible {
            store.proactive_defer_event(
                item.event_id,
                item.attempt_count,
                1,
                Some("알림 전송 한도에 도달해 나중에 다시 확인합니다."),
            )?;
        }
        return Ok(Vec::new());
    }
    Ok(eligible)
}

/// Records that the OS accepted the notification. A failure here would let the
/// lease expire and send it again, so the write is retried once and logged.
#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
fn mark_attempted(store: &Store, attempts: &[(i64, u32)]) -> Result<(), String> {
    retry_once(|| store.proactive_mark_attempted_batch(attempts).map(|_| ()))
        .inspect_err(|error| eprintln!("Proactive notification attempt record: {error}"))
}

#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
pub(super) fn retry_once(mut operation: impl FnMut() -> Result<(), String>) -> Result<(), String> {
    operation().or_else(|_| operation())
}

/// Windows: the final policy check, token creation, durable reservation and
/// synchronous WinRT handoff share one store lock, so settings or
/// subscriptions cannot change between them.
#[cfg(any(windows, test))]
pub(super) fn handoff_validated<P>(
    shared: &sync::SharedStore,
    items: Vec<DeliveryItem>,
    token: &str,
    prepare: impl FnOnce(&Store, &[DeliveryItem]) -> Result<P, String>,
    send: impl FnOnce(P) -> Result<(), String>,
) -> Result<(), String> {
    let store = lock_store(shared)?;
    let claimed = items
        .iter()
        .map(|item| (item.event_id, item.attempt_count))
        .collect::<Vec<_>>();
    let items = match revalidate_delivery_batch(&store, items) {
        Ok(items) => items,
        Err(error) => {
            release_claims(&store, &claimed);
            return Err(error);
        }
    };
    if items.is_empty() {
        return Ok(());
    }
    let attempts = items
        .iter()
        .map(|item| (item.event_id, item.attempt_count))
        .collect::<Vec<_>>();
    let defer = |reason: &str| -> Result<(), String> {
        for (id, attempt) in &attempts {
            store.proactive_defer_event(*id, *attempt, 1, Some(reason))?;
        }
        Ok(())
    };
    let prepared = match prepare(&store, &items) {
        Ok(prepared) => prepared,
        Err(error) => {
            defer("알림을 준비할 수 없어 나중에 다시 확인합니다.")?;
            return Err(error);
        }
    };
    if let Err(error) = store.notification_token_create(token, &attempts) {
        defer("알림을 준비할 수 없어 나중에 다시 확인합니다.")?;
        return Err(error);
    }
    match store.proactive_reserve_delivery_attempts(&attempts) {
        Ok(true) => {}
        Ok(false) => {
            store.notification_token_revoke(token)?;
            defer("알림 전송 한도에 도달해 나중에 다시 확인합니다.")?;
            return Ok(());
        }
        Err(error) => {
            store.notification_token_revoke(token)?;
            defer("알림을 준비할 수 없어 나중에 다시 확인합니다.")?;
            return Err(error);
        }
    }
    match send(prepared) {
        Ok(()) => {
            mark_attempted(&store, &attempts)?;
            Ok(())
        }
        Err(error) => {
            store.notification_token_revoke(token)?;
            for (id, attempt) in &attempts {
                store.proactive_fail_delivery(*id, *attempt, &error)?;
            }
            Err(error)
        }
    }
}

/// Claims due and fresh events for one digest. Claiming spends an attempt, so
/// an error after the first claim hands the claimed events back (deferred
/// without a spent attempt) instead of leaving them to the five-minute lease.
pub(super) fn claim_delivery_items(
    store: &sync::SharedStore,
    prefs: &ProactiveSettings,
    slots: usize,
    quiet_delay: Option<u32>,
) -> Result<Vec<DeliveryItem>, String> {
    let mut deliver = Vec::new();
    let claimed = (|| -> Result<(), String> {
        for event in with_store(store, notification::due_events)?
            .into_iter()
            .take(slots)
        {
            let item = {
                let store = lock_store(store)?;
                let candidate = store.proactive_event_candidate(event.id)?;
                let score = store.personalization_notification_score(event.document_id)?;
                let rejection_reason = notification::suppression_reason(
                    candidate.source_active,
                    prefs.notification_sensitivity,
                    score.as_ref(),
                );
                if let Some(reason) = rejection_reason {
                    store.proactive_suppress_event(
                        event.id,
                        (event.attempt_count > 0).then_some(event.attempt_count),
                        Some(&reason),
                    )?;
                    None
                } else if let Some(minutes) = quiet_delay {
                    if event.state == crate::storage::proactive::ProactiveEventState::Claimed {
                        store.proactive_defer_event(
                            event.id,
                            event.attempt_count,
                            minutes,
                            Some(QUIET_HOURS_REASON),
                        )?;
                    } else {
                        store.proactive_defer_pending_event(
                            event.id,
                            event.attempt_count,
                            minutes,
                            Some(QUIET_HOURS_REASON),
                        )?;
                    }
                    None
                } else {
                    let claimed = store.proactive_claim_due_event(event.id)?;
                    Some(DeliveryItem {
                        event_id: claimed.id,
                        document_id: claimed.document_id,
                        revision_id: claimed.revision_id,
                        source_id: candidate.source_id,
                        source_name: candidate.source_name,
                        kind: claimed.event_type,
                        title: candidate.title,
                        attempt_count: claimed.attempt_count,
                    })
                }
            };
            if let Some(item) = item {
                deliver.push(item);
            }
        }
        if deliver.len() < slots {
            let store = lock_store(store)?;
            let fresh = notification::consider_candidates(&store, prefs)?;
            for candidate in fresh.into_iter().take(slots - deliver.len()) {
                let claim = store.proactive_claim_event(&ProactiveEventKey {
                    document_id: candidate.document_id,
                    revision_id: candidate.revision_id,
                    event_type: candidate.kind,
                })?;
                if let ProactiveClaim::Claimed {
                    event_id,
                    attempt_count: 0,
                } = claim
                {
                    if let Some(minutes) = quiet_delay {
                        store.proactive_defer_pending_event(
                            event_id,
                            0,
                            minutes,
                            Some(QUIET_HOURS_REASON),
                        )?;
                    } else {
                        let claimed = store.proactive_claim_due_event(event_id)?;
                        let mut item = candidate;
                        item.event_id = event_id;
                        item.attempt_count = claimed.attempt_count;
                        deliver.push(item);
                    }
                }
            }
        }
        Ok(())
    })();
    match claimed {
        Ok(()) => Ok(deliver),
        Err(error) => {
            for item in &deliver {
                let _ = with_store(store, |store| {
                    store
                        .proactive_defer_event(item.event_id, item.attempt_count, 1, None)
                        .map(|_| ())
                });
            }
            Err(error)
        }
    }
}

async fn discover_and_deliver(
    store: &sync::SharedStore,
    prefs: &ProactiveSettings,
    shell: &Ui,
    notifications: &mut NotificationState,
    stop: &mut watch::Receiver<bool>,
) -> Result<(), String> {
    if !should_discover_notifications(prefs) || notifications.response_tasks.is_full() {
        return Ok(());
    }
    let (local_minutes, quiet) = with_store(store, |store| {
        Ok((
            store.proactive_local_minutes()?,
            notification::local_quiet(store, prefs)?,
        ))
    })?;
    let quiet_delay = if quiet {
        quiet_end_delay_minutes(&prefs.quiet_hours, local_minutes).or(Some(1))
    } else {
        None
    };
    let authorization = crate::notification::permission::notification_authorization_status().await;
    if !notification_authorization_permits(authorization, quiet) {
        return Ok(());
    }
    #[cfg(windows)]
    let windows_token = crate::notification::windows::new_token()?;
    let recent = with_store(store, |store| {
        store.proactive_recent_delivery_attempts(notification::RATE_WINDOW_SECS)
    })?;
    let slots = if quiet {
        notification::CANDIDATE_LIMIT
    } else {
        available_notification_slots(recent)
    };
    if slots == 0 {
        return Ok(());
    }
    let deliver = claim_delivery_items(store, prefs, slots, quiet_delay)?;
    if deliver.is_empty() {
        return Ok(());
    }
    // Re-read the complete delivery policy and current source/document state under
    // one lock immediately before handing the digest to the operating system.
    #[cfg(windows)]
    {
        let _ = (shell, stop);
        handoff_validated(
            store,
            deliver,
            &windows_token,
            |_, deliver| {
                let (title, body) =
                    notification::digest_text(deliver).ok_or("알림 내용을 만들지 못했습니다.")?;
                crate::notification::windows::prepare(&title, &body, &windows_token)
            },
            crate::notification::windows::show,
        )?;
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    let _ = (shell, stop);
    #[cfg(not(windows))]
    let deliver = reserve_delivery_batch(store, deliver)?;
    #[cfg(not(windows))]
    if deliver.is_empty() {
        return Ok(());
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let attempts = deliver
        .iter()
        .map(|item| (item.event_id, item.attempt_count))
        .collect::<Vec<_>>();
    // A clone: waiting on the loop's own receiver would mark the stop seen,
    // and the loop's `stop.changed()` would then miss it.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let mut stopping = stop.clone();
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let sent = match crate::notification::bounded(notification::show_digest(&deliver), async {
        let _ = stopping.wait_for(|stopped| *stopped).await;
    })
    .await
    {
        crate::notification::Handoff::Sent(sent) => sent,
        // The OS may still show it: record the attempt and never replay it.
        crate::notification::Handoff::Stopped | crate::notification::Handoff::TimedOut => {
            return with_store(store, |store| mark_attempted(store, &attempts));
        }
    };
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    match sent {
        Ok(Some(handle)) => {
            with_store(store, |store| mark_attempted(store, &attempts))?;
            let store = store.clone();
            let shell = shell.clone();
            let pending_activation = notifications.pending_activation.clone();
            let accepting_callbacks = notifications.accepting_callbacks.clone();
            let callback_gate = notifications.callback_gate.clone();
            let operation_gate = notifications.operation_gate.clone();
            let mut stop = stop.clone();
            notifications.response_tasks.spawn(async move {
                let response = tokio::select! {
                    _ = stop.changed() => return,
                    response = handle.activated() => response,
                };
                let Ok(_lease) = operation_gate.shared().await else {
                    return;
                };
                let Ok(_callback_guard) = callback_gate.lock() else {
                    return;
                };
                if !accepting_callbacks.load(Ordering::Acquire) {
                    return;
                }
                match response {
                    Ok(activated) => {
                        if activated {
                            if let Some(activation) = notification::activation_for_items(&deliver) {
                                if !accepting_callbacks.load(Ordering::Acquire) {
                                    return;
                                }
                                let attempts = activation.event_attempts.to_vec();
                                if let Err(error) = with_store(&store, |store| {
                                    store.proactive_mark_delivered_batch(&attempts).map(|_| ())
                                }) {
                                    eprintln!("Proactive notification activation: {error}");
                                    return;
                                }
                                if !accepting_callbacks.load(Ordering::Acquire) {
                                    return;
                                }
                                if let Ok(mut pending) = pending_activation.lock() {
                                    *pending = Some(activation.clone());
                                }
                                drop(_lease);
                                let handle = shell.clone();
                                let main_thread_gate = callback_gate.clone();
                                let main_thread_accepting = accepting_callbacks.clone();
                                if let Err(error) = shell.run_on_main_thread(Box::new(move || {
                                    let Ok(_main_thread_guard) = main_thread_gate.lock() else {
                                        return;
                                    };
                                    if !main_thread_accepting.load(Ordering::Acquire) {
                                        return;
                                    }
                                    if let Err(error) = handle.show_main_window() {
                                        eprintln!("Lifecycle: 알림 창 복원 실패: {error}");
                                    }
                                })) {
                                    eprintln!("Lifecycle: 알림 창 복원 예약 실패: {error}");
                                    return;
                                }
                                shell.emit(Event::NoticeClicked(activation));
                            }
                        }
                    }
                    Err(error) => {
                        eprintln!("Proactive notification response error: {error}");
                    }
                }
            });
        }
        Ok(None) => {}
        Err(error) => {
            for item in deliver {
                with_store(store, |store| {
                    store
                        .proactive_fail_delivery(item.event_id, item.attempt_count, &error)
                        .map(|_| ())
                })?;
            }
        }
    }
    Ok(())
}
