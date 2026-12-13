//! The GPUI Studium display worker. Only local state changes cross to the
//! UI: the change signal for the 열람실 page and the mini window, and the
//! tray summary. It also holds the mini window's state that core reaches
//! (`capture_close`, `close`).

use super::{
    mini::{self, Ticket, WindowState},
    summary::Summary,
};
use crate::clock::ClockFormat;
use gpui_kit::App;
use rhythm_core::{
    app::{BoxFuture, CloseTicket, StudiumViewParts, StudiumViews},
    extensions::STUDIUM,
};
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::{
    runtime::Handle,
    sync::{mpsc, oneshot, watch, Notify},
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

/// A close core asked for, answered once the UI has run it.
type CloseRequest = (Ticket, oneshot::Sender<()>);

pub(crate) struct Views {
    parts: StudiumViewParts,
    runtime: Handle,
    state: Mutex<WorkerState>,
    wake: Notify,
    changed: mpsc::Sender<()>,
    summary: watch::Sender<Summary>,
    closes: mpsc::UnboundedSender<CloseRequest>,
    windows: Mutex<WindowState>,
}

impl Views {
    pub(crate) fn new(parts: StudiumViewParts, runtime: Handle, cx: &mut App) -> Arc<Self> {
        // A queued refresh always reads current state. One pending signal is enough.
        let (changed, mut receiver) = mpsc::channel(1);
        cx.spawn(async move |cx| {
            while receiver.recv().await.is_some() {
                cx.update(|cx| {
                    crate::window::refresh_studium(cx);
                    mini::refresh(cx);
                });
            }
            cx.update(|cx| {
                crate::window::studium_updates_closed(cx);
                mini::updates_closed(cx);
            });
        })
        .detach();
        // The latest summary wins; the tray skips one it already shows.
        let (summary, mut summaries) = watch::channel(Summary::of(None, 0, ClockFormat::Twelve));
        cx.spawn(async move |cx| {
            while summaries.changed().await.is_ok() {
                let next = summaries.borrow_and_update().clone();
                cx.update(|cx| {
                    if let Err(error) = crate::tray::show_summary(next, cx) {
                        eprintln!("Studium: 트레이 현황을 갱신하지 못했습니다: {error}");
                    }
                });
            }
        })
        .detach();
        let (closes, mut requests) = mpsc::unbounded_channel::<CloseRequest>();
        cx.spawn(async move |cx| {
            while let Some((ticket, done)) = requests.recv().await {
                cx.update(|cx| mini::close(ticket, cx));
                let _ = done.send(());
            }
        })
        .detach();
        let views = Arc::new(Self {
            parts,
            runtime,
            state: Mutex::new(WorkerState::default()),
            wake: Notify::new(),
            changed,
            summary,
            closes,
            windows: Mutex::new(WindowState::default()),
        });
        cx.set_global(mini::Owner(views.clone()));
        views
    }

    pub(crate) fn parts(&self) -> &StudiumViewParts {
        &self.parts
    }

    /// The mini window's state. Never lock the Store while holding it:
    /// core takes the Store lock first (`capture_close`).
    pub(crate) fn windows(&self) -> Result<MutexGuard<'_, WindowState>, String> {
        self.windows
            .lock()
            .map_err(|_| "미니 창 상태에 접근하지 못했습니다.".to_string())
    }

    /// Wakes the worker to redraw the views and the tray.
    pub(crate) fn refresh_display(&self) {
        self.wake.notify_one();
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
        if self.parts.gate.ensure_open().is_err() {
            return Ok(());
        }
        let enabled = store.enabled(STUDIUM)?;
        // Read under the Store lock, so an older generation of the
        // controller's state never replaces a newer one.
        let snapshot = if enabled {
            self.parts
                .controller
                .upgrade()
                .map(|controller| controller.snapshot(store.studium_preferences()?))
                .transpose()?
        } else {
            None
        };
        let format = store
            .settings()
            .map_err(|_| "시간 표시 설정을 읽지 못했습니다.")?
            .clock_format;
        drop(store);
        // Neither send waits on the GPUI thread, which can be joining us at exit.
        self.summary.send_replace(Summary::of(
            snapshot.as_ref(),
            jiff::Timestamp::now().as_second(),
            ClockFormat::from_setting(&format),
        ));
        if enabled {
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

    /// The mini window's current generation, under the Store lock.
    fn capture_close(&self) -> Option<CloseTicket> {
        let ticket = self.windows().ok()?.ticket();
        Some(CloseTicket(Box::new(ticket)))
    }

    /// Closes the captured generation on the UI thread (saving its
    /// geometry), then clears the tray summary through a redraw.
    fn close(self: Arc<Self>, ticket: CloseTicket) -> BoxFuture<'static, Result<(), String>> {
        Box::pin(async move {
            // Core hands back only tickets this owner captured.
            let ticket = *ticket
                .0
                .downcast::<Ticket>()
                .expect("close ticket comes from capture_close");
            let (done, closed) = oneshot::channel();
            if self.closes.send((ticket, done)).is_ok() {
                // A dropped answer means the UI has gone, and the window with it.
                let _ = tokio::time::timeout(Duration::from_secs(2), closed)
                    .await
                    .map_err(|_| "미니 창 닫기를 확인하지 못했습니다.")?;
            }
            self.refresh_display();
            Ok(())
        })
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
