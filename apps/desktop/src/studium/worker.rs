//! The GPUI Studium display worker. Only local state changes cross to the UI.

use gpui_kit::App;
use rhythm_core::{
    app::{BoxFuture, CloseTicket, StudiumViewParts, StudiumViews},
    extensions::STUDIUM,
};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    runtime::Handle,
    sync::{mpsc, watch, Notify},
};

struct Worker {
    stop: watch::Sender<bool>,
    done: watch::Receiver<()>,
}

impl Worker {
    fn finished(&self) -> bool {
        self.done.has_changed().is_err()
    }
}

#[derive(Default)]
struct WorkerState {
    worker: Option<Worker>,
    shutdown: bool,
}

impl WorkerState {
    fn can_start(&self) -> bool {
        !self.shutdown && self.worker.as_ref().is_none_or(Worker::finished)
    }

    fn request_stop(&mut self, shutdown: bool) -> Option<watch::Receiver<()>> {
        self.shutdown |= shutdown;
        self.worker.as_ref().map(|worker| {
            worker.stop.send_replace(true);
            worker.done.clone()
        })
    }
}

pub(crate) struct Views {
    parts: StudiumViewParts,
    runtime: Handle,
    state: Mutex<WorkerState>,
    wake: Notify,
    changed: mpsc::Sender<()>,
}

impl Views {
    pub(crate) fn new(parts: StudiumViewParts, runtime: Handle, cx: &mut App) -> Arc<Self> {
        // A queued refresh always reads current state. One pending signal is enough.
        let (changed, mut receiver) = mpsc::channel(1);
        cx.spawn(async move |cx| {
            while receiver.recv().await.is_some() {
                cx.update(crate::window::refresh_studium);
            }
            cx.update(crate::window::studium_updates_closed);
        })
        .detach();
        Arc::new(Self {
            parts,
            runtime,
            state: Mutex::new(WorkerState::default()),
            wake: Notify::new(),
            changed,
        })
    }

    async fn run(&self, mut stop: watch::Receiver<bool>) {
        while let Some(controller) = self.parts.controller.upgrade() {
            tokio::select! {
                biased;
                _ = stop.changed() => break,
                result = self.update() => {
                    if let Err(error) = result {
                        eprintln!("Studium: 표시 갱신 실패: {error}");
                    }
                }
            }
            let tick = if self.parts.gate.ensure_open().is_ok() {
                30
            } else {
                1
            };
            tokio::select! {
                biased;
                _ = stop.changed() => break,
                _ = self.wake.notified() => {}
                _ = controller.wait_for_view_change() => {}
                _ = tokio::time::sleep(Duration::from_secs(tick)) => {}
            }
        }
    }

    async fn update(&self) -> Result<(), String> {
        let Ok(_lease) = self.parts.gate.shared().await else {
            return Ok(());
        };
        let store = self
            .parts
            .store
            .lock()
            .map_err(|_| "설정에 접근하지 못했습니다.")?;
        if self.parts.gate.ensure_open().is_ok() && store.enabled(STUDIUM)? {
            // Never wait on the GPUI thread, which can be joining us at exit.
            let _ = self.changed.try_send(());
        }
        Ok(())
    }

    async fn stop(&self, shutdown: bool) {
        let done = self
            .state
            .lock()
            .ok()
            .and_then(|mut state| state.request_stop(shutdown));
        if let Some(mut done) = done {
            // The sender is owned by the run, and drops even if it exits early.
            let _ = done.changed().await;
        }
    }
}

impl StudiumViews for Views {
    fn start(self: Arc<Self>) -> Result<(), String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "열람실 표시 상태에 접근하지 못했습니다.")?;
        if !state.can_start() {
            return Ok(());
        }
        let (stop, stopped) = watch::channel(false);
        let (finish, done) = watch::channel(());
        state.worker = Some(Worker { stop, done });
        let owner = self.clone();
        self.runtime.spawn(async move {
            owner.run(stopped).await;
            drop(finish);
        });
        Ok(())
    }

    fn refresh(&self) {
        self.wake.notify_one();
    }

    fn quiesce(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.stop(false))
    }

    fn resume_after_quiesce(self: Arc<Self>) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            let done = self.state.lock().ok().and_then(|state| {
                state
                    .worker
                    .as_ref()
                    .filter(|worker| *worker.stop.borrow())
                    .map(|worker| worker.done.clone())
            });
            if let Some(mut done) = done {
                let _ = done.changed().await;
            }
            if let Err(error) = self.start() {
                eprintln!("Studium: 표시 재개 실패: {error}");
            }
        })
    }

    fn shutdown(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.stop(true))
    }

    // The mini window and its close ticket arrive in #349 PR 3.
    fn capture_close(&self) -> Option<CloseTicket> {
        None
    }

    fn close(self: Arc<Self>, _: CloseTicket) -> BoxFuture<'static, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiesce_signals_the_worker_and_resume_waits_for_its_completion() {
        let mut state = WorkerState::default();
        assert!(state.can_start());
        let (stop, stopped) = watch::channel(false);
        let (finish, done) = watch::channel(());
        state.worker = Some(Worker { stop, done });
        assert!(!state.can_start());
        let finished = state.request_stop(false).unwrap();
        assert!(*stopped.borrow());
        assert!(!state.can_start());
        assert_eq!(finished.has_changed().ok(), Some(false));
        drop(finish);
        assert!(finished.has_changed().is_err());
        assert!(state.can_start());
        state.request_stop(true);
        assert!(!state.can_start());
    }
}
