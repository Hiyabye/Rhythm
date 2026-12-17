//! The in-app scheduler loop: it wakes every 15 seconds while `proactive` is
//! on, runs due Cybercampus source tasks and hands each pass to the notice
//! notifications ([`super::notification`]) and todo reminders.

use super::notification::{
    self, discover_and_deliver, should_discover_notifications, NotificationState, ResponseTasks,
};
#[cfg(windows)]
use crate::shell::Event;
use crate::{
    archive::{
        self,
        sync::{self, Controller},
    },
    operation_gate::AdmissionGate,
    shell::Ui,
    storage::{
        proactive::{
            ProactiveOutcome, ProactiveSettings, ProactiveTask, ProactiveTaskInput,
            SchedulerOutcome,
        },
        with_store, Settings,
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
    /// A clicked new-mail notification, for a window that subscribes later.
    pending_mail: Arc<AtomicBool>,
    accepting_callbacks: Arc<AtomicBool>,
    callback_gate: Arc<Mutex<()>>,
    /// Set by [`App::start`](crate::app::App::start): until then no path
    /// starts the loop, a maintenance guard's drop included (#774).
    live: AtomicBool,
}
struct Control {
    sender: watch::Sender<bool>,
    task: Option<JoinHandle<()>>,
    task_done: Option<oneshot::Receiver<()>>,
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
            pending_mail: Arc::new(AtomicBool::new(false)),
            accepting_callbacks,
            callback_gate,
            live: AtomicBool::new(false),
        }
    }

    /// Lets [`Self::start`] run the loop from now on; the app calls it once,
    /// as it starts.
    pub(crate) fn go_live(&self) {
        self.live.store(true, Ordering::Release);
    }

    /// Runs the loop exactly while an extension that owns it (`proactive`) is
    /// on: starts it when it should run and is not, stops it when it should
    /// not run. The choice is read under the control lock, so whichever call
    /// comes last leaves the loop matching the store. Returns a loop it
    /// stopped, for the caller to join. Nothing starts before
    /// [`Self::go_live`] or after [`Self::shutdown`].
    pub fn start(&self) -> Result<Option<JoinHandle<()>>, String> {
        let mut control = self
            .control
            .lock()
            .map_err(|_| "스케줄러를 시작할 수 없습니다.")?;
        let running = control.task_done.as_mut().is_some_and(|done| {
            matches!(done.try_recv(), Err(oneshot::error::TryRecvError::Empty))
        });
        let wanted = self.live.load(Ordering::Acquire)
            && self.accepting_callbacks.load(Ordering::Acquire)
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
            pending_mail: self.pending_mail.clone(),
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

    /// Records a clicked new-mail notification as its click callback would.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_mail_activation(&self) {
        self.pending_mail.store(true, Ordering::Release);
    }

    pub fn take_mail_activation(&self) -> bool {
        self.pending_mail.swap(false, Ordering::AcqRel)
    }

    /// A clicked Windows reminder toast, from startup or second-instance argv.
    #[cfg(windows)]
    pub async fn handle_windows_reminder(&self, uri: &str) -> Result<bool, String> {
        let Some(token) = super::reminders::token_from_uri(uri) else {
            return Ok(false);
        };
        self.handle_click(Click::Reminder(token)).await
    }

    /// A clicked Windows new-mail toast, from startup or second-instance argv.
    #[cfg(windows)]
    pub async fn handle_windows_mail(&self, uri: &str) -> Result<bool, String> {
        let Some(token) = super::mail::token_from_uri(uri) else {
            return Ok(false);
        };
        self.handle_click(Click::Mail(token)).await
    }

    /// A clicked macOS alert that no response task of this process waits
    /// for, by its request id (#625): a reminder or new-mail notification
    /// sent before Rhythm last quit, or one whose response task stopped
    /// waiting. Any other alert (a notice digest or seat alert) does nothing.
    #[cfg(target_os = "macos")]
    pub async fn handle_macos_click(&self, request_id: &str) -> Result<bool, String> {
        if let Some(token) = super::reminders::token_from_request_id(request_id) {
            return self.handle_click(Click::Reminder(token)).await;
        }
        let Some(token) = super::mail::token_from_request_id(request_id) else {
            return Ok(false);
        };
        self.handle_click(Click::Mail(token)).await
    }

    /// Consumes a reminder or new-mail token under the same gates as a
    /// response task: the operation gate, the callback gate and
    /// `accepting_callbacks`.
    #[cfg(any(windows, target_os = "macos"))]
    async fn handle_click(&self, click: Click<'_>) -> Result<bool, String> {
        let _lease = self.operation_gate.shared().await?;
        let _callback_guard = self
            .callback_gate
            .lock()
            .map_err(|_| "알림 처리 상태를 확인할 수 없습니다.")?;
        if !self.accepting_callbacks.load(Ordering::Acquire) {
            return Ok(false);
        }
        match click {
            Click::Reminder(token) => {
                super::reminders::activate(&self.store, &self.shell, &self.pending_reminder, token)
            }
            Click::Mail(token) => {
                super::mail::activate(&self.store, &self.shell, &self.pending_mail, token)
            }
        }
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

/// A click whose token routes without a response task.
#[cfg(any(windows, target_os = "macos"))]
enum Click<'a> {
    Reminder(&'a str),
    Mail(&'a str),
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
        let task_id = source_task_id(&source.definition.id);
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

/// The persisted task that checks an app-collected source.
pub(crate) fn source_task_id(source_id: &str) -> String {
    format!("source:{source_id}")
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
    let error = (outcome == ProactiveOutcome::Failure).then_some("게시판 동기화에 실패했습니다.");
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
                            .then_some("일부 게시판 동기화가 실패했습니다."),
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
            if let Err(error) = super::reminders::deliver(store, shell, notifications, stop).await {
                notification_error.get_or_insert(error);
            }
            if let Err(error) = super::mail::deliver(store, shell, notifications, stop).await {
                notification_error.get_or_insert(error);
            }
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
                        if let Err(error) =
                            super::mail::deliver(store, shell, notifications, stop).await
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
