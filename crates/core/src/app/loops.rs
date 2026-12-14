//! The background loops the app owns for its extensions: each runs only
//! while an extension that owns it is on (`extensions::Loop`).

use super::App;
use crate::{
    extensions::{self, Loop},
    intelligence,
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tokio::task::JoinHandle;

#[derive(Default)]
pub(super) struct Loops {
    pub(super) classifier: Option<ExtensionLoop>,
    pub(super) feed: Option<ExtensionLoop>,
    pub(super) mail: Option<ExtensionLoop>,
}

/// A running background loop that an extension owns.
pub(super) struct ExtensionLoop {
    pub(super) stop: Arc<AtomicBool>,
    pub(super) task: JoinHandle<()>,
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
    /// Starts or stops each extension-owned loop to match the stored choices
    /// and returns the loops it stopped, for the caller to join. The choices
    /// are read under the loop slot's lock, so whichever call runs last
    /// leaves the loops matching the store. Before [`App::start`] and during
    /// exit nothing starts.
    pub(super) fn match_loops(&self) -> Vec<JoinHandle<()>> {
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
            // Automatic mail sync is a network request the user opts into
            // twice: the extension and its own switch.
            let auto_sync =
                || crate::storage::with_store(&self.store, |s| s.mail_auto_sync()).unwrap_or(false);
            stopped.extend(ExtensionLoop::rematch(
                &mut loops.mail,
                wanted(Loop::Mail) && auto_sync(),
                || self.mail.wake.notify_waiters(),
                |stop| {
                    self.runtime.spawn(super::mail::run_loop(
                        self.mail.clone(),
                        self.store.clone(),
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
    pub(super) async fn settle_loops(&self) {
        for stopped in self.match_loops() {
            let _ = stopped.await;
        }
    }
}
