//! App-owned update operations and automatic check lifecycle.

pub use crate::updater::{PackageKind, Progress, StagedUpdate, UpdateInfo};

use super::App;
use crate::{
    job::{self, Running, Slot},
    operation_gate::AdmissionGate,
    shell::{Event, Ui},
    storage::{with_store, SharedStore, Store},
    updater::{Client, Error},
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{sync::Notify, task::JoinHandle, time::Instant};

#[cfg(any(test, feature = "test-support"))]
mod test_support;

const NOT_CONFIGURED: &str = "이 빌드에는 업데이트 서명 키가 없어 앱에서 업데이트할 수 없습니다.";
const ALREADY_RUNNING: &str = "업데이트 작업이 이미 진행 중입니다.";
const NO_UPDATE: &str = "설치할 업데이트가 없습니다. 다시 확인해 주세요.";
const STATUS_ERROR: &str = "업데이트 상태를 확인하지 못했습니다.";
const VERIFY_TASK_ERROR: &str = "현재 앱과 데이터는 그대로입니다. 잠시 후 다시 시도해 주세요.";
const FIRST_WAKE: Duration = Duration::from_secs(60);
const HOURLY_WAKE: Duration = Duration::from_secs(60 * 60);
const AUTO_TIMEOUT: Duration = Duration::from_secs(30);
const CANCEL_POLL: Duration = Duration::from_millis(50);

/// Build inputs supplied by the shell. The version is the app's release version.
pub struct UpdaterConfig {
    pub public_key: &'static str,
    pub current_version: &'static str,
    /// Compile-time loopback manifest for a non-production build.
    pub endpoint: Option<&'static str>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct AutoCheck {
    pub enabled: bool,
    pub available: Option<UpdateInfo>,
}

pub struct Updater<'a>(pub(super) &'a App);

impl Updater<'_> {
    pub fn configured(&self) -> bool {
        self.0.updater.client.is_some()
    }

    /// Checks the manifest now and remembers the outcome of a successful check.
    pub async fn check(&self) -> Result<Option<UpdateInfo>, String> {
        let state = &self.0.updater;
        let (client, running) = state.begin(&self.0.maintenance_shutdown)?;
        let found = client
            .check(running.token())
            .await
            .map_err(|error| error.message_at("업데이트 정보를 확인하지 못했습니다."))?
            .map(|update| update.info);
        state.remember(found.as_ref())?;
        Ok(found)
    }

    /// Reads the preference and any update the last successful check found.
    pub fn auto_check(&self) -> Result<AutoCheck, String> {
        Ok(AutoCheck {
            enabled: self.0.settings().update_check()?,
            available: self
                .0
                .updater
                .available
                .lock()
                .map_err(|_| STATUS_ERROR)?
                .clone(),
        })
    }

    /// Rechecks the manifest, then downloads and verifies an owned package.
    /// Progress runs on the calling task. The shell decides when to install.
    pub async fn download(
        &self,
        mut on_progress: impl FnMut(Progress) + Send,
    ) -> Result<StagedUpdate, String> {
        let (client, running) = self.0.updater.begin(&self.0.maintenance_shutdown)?;
        let token = running.token();
        let maintenance = tokio::select! {
            biased;
            _ = job::cancelled(token.flag(), CANCEL_POLL) => return Err(Error::Cancelled.message().into()),
            guard = self.0.exclusive_maintenance() => guard?,
        };
        let available = client
            .check(token)
            .await
            .map_err(|error| error.message_at("업데이트 정보를 다시 확인하지 못했습니다."))?
            .ok_or(NO_UPDATE)?;
        let payload = client
            .download(available, token, &mut on_progress)
            .await
            .map_err(|error| error.message_at("업데이트를 내려받거나 검증하지 못했습니다."))?;
        on_progress(Progress::Verifying);

        // Keep both guards with the verifier even if the calling task is dropped.
        self.0
            .runtime
            .spawn_blocking(move || {
                let _maintenance = maintenance;
                client.verify(payload, running.token())
            })
            .await
            .map_err(|_| VERIFY_TASK_ERROR)?
            .map_err(|error| error.message().into())
    }

    /// Requests cancellation of the current check or download.
    pub fn cancel(&self) {
        self.0.updater.slot.cancel();
    }
}

pub(super) struct State {
    client: Option<Arc<Client>>,
    slot: Slot,
    available: Mutex<Option<UpdateInfo>>,
    wake: Notify,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl State {
    pub(super) fn new(
        config: Option<UpdaterConfig>,
        user_agent: &'static str,
        identifier: &str,
    ) -> Result<Self, String> {
        let client = config
            .map(|config| {
                let mut client =
                    Client::new(config.public_key, config.current_version, user_agent)?;
                if let Some(endpoint) = config.endpoint {
                    client.use_validation_endpoint(identifier, endpoint, user_agent)?;
                }
                Ok::<_, String>(client)
            })
            .transpose()?
            .map(Arc::new);
        Ok(Self {
            client,
            slot: Slot::default(),
            available: Mutex::new(None),
            wake: Notify::new(),
            task: Mutex::new(None),
        })
    }

    fn remember(&self, found: Option<&UpdateInfo>) -> Result<(), String> {
        *self.available.lock().map_err(|_| STATUS_ERROR)? = found.cloned();
        Ok(())
    }

    fn begin(&self, shutdown: &AtomicBool) -> Result<(Arc<Client>, Running), String> {
        let client = self.client.as_ref().ok_or(NOT_CONFIGURED)?;
        let running = self.slot.begin().map_err(|error| match error {
            job::Busy::Running => ALREADY_RUNNING,
            job::Busy::Unavailable => STATUS_ERROR,
        })?;
        // A concurrent shutdown either cancels the registered job or this
        // check prevents it from starting after the shutdown's cancellation.
        if shutdown.load(Ordering::Acquire) {
            return Err(Error::Cancelled.message().into());
        }
        Ok((client.clone(), running))
    }

    pub(super) fn start(self: &Arc<Self>, app: &App) {
        if self.client.is_none() {
            return;
        }
        let mut task = self.task.lock().expect("updater loop slot");
        if app.exiting() {
            return;
        }
        *task = Some(app.runtime.spawn(self.clone().run(
            app.store.clone(),
            app.operation_gate.clone(),
            app.maintenance_shutdown.clone(),
            app.ui.clone(),
            Instant::now() + FIRST_WAKE,
        )));
    }

    pub(super) async fn shutdown(&self) {
        let task = self.task.lock().expect("updater loop slot").take();
        self.slot.cancel();
        self.wake.notify_one();
        if let Some(task) = task {
            let _ = task.await;
        }
        self.slot.wait().await;
    }

    async fn run(
        self: Arc<Self>,
        store: SharedStore,
        gate: Arc<AdmissionGate>,
        shutdown: Arc<AtomicBool>,
        ui: Ui,
        mut next: Instant,
    ) {
        loop {
            tokio::select! {
                biased;
                _ = self.wake.notified() => return,
                _ = tokio::time::sleep_until(next) => {}
            }
            self.check_due(&store, &gate, &shutdown, &ui).await;
            next = Instant::now() + HOURLY_WAKE;
        }
    }

    async fn check_due(
        &self,
        store: &SharedStore,
        gate: &Arc<AdmissionGate>,
        shutdown: &AtomicBool,
        ui: &Ui,
    ) {
        let Some(lease) = gate.try_shared() else {
            return;
        };
        if !matches!(with_store(store, Store::update_check_due), Ok(true)) {
            return;
        }
        let Ok((client, running)) = self.begin(shutdown) else {
            return;
        };
        drop(lease);

        let Ok(Ok(update)) =
            tokio::time::timeout(AUTO_TIMEOUT, client.check(running.token())).await
        else {
            return;
        };
        // A backup must not wait for a request or race the timestamp write.
        let Some(_lease) = gate.try_shared() else {
            return;
        };
        if running.token().is_cancelled() || with_store(store, Store::record_update_check).is_err()
        {
            return;
        }
        let found = update.map(|update| update.info);
        if self.remember(found.as_ref()).is_err() {
            return;
        }
        if let Some(found) = found {
            ui.emit(Event::UpdateAvailable(found));
        }
    }
}

#[cfg(test)]
mod tests;
