//! Exclusive maintenance for backup, restore and update installs: admission
//! closes, every job and loop stops, and the guard restarts the work.

use super::{App, StudiumViews};
use crate::{intelligence, operation_gate};
use std::{future::Future, sync::Arc};
use tokio::runtime::Handle;

impl App {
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
        self.mail.sync.cancel();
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
        self.mail.sync.wait().await;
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

    /// Resolves once no backup, restore or update maintenance holds the app:
    /// at once when none does, otherwise when it ends (its guard drops, or
    /// it is cancelled before it holds the app). A restore or update that
    /// goes ahead keeps the app until exit, so this never resolves after
    /// one. The future needs no runtime and does not keep the app alive.
    pub fn maintenance_ended(&self) -> impl Future<Output = ()> + Send + 'static {
        self.operation_gate.opened()
    }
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
