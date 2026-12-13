//! AI (#351) has 공지 분류 (the embedding
//! model's state, its download with 중단, its install, the 새 공지 자동 분류
//! switch, removal and 분류 다시 시도), 더 이상 제공하지 않는 모델 (retired
//! models still installed) and 고급 (this device and the model folder).
//!
//! An [`AiPane`] reads `App::ai().snapshot()` when it is made and then every
//! second while it lives. The
//! window drops it when the pane closes, which ends the poll. The save
//! notices go to the window ([`PaneEvent::Notice`]). A model download starts
//! only from the 분류 모델 설치 button.

use crate::{backend::Backend, dialog, reader::archive_error};
use gpui_kit::*;
use model::{DOWNLOAD_CANCELLED, FOLDER_CHANGED, POLL};
use rhythm_core::app::AiSnapshot;

mod model;
#[cfg(test)]
mod tests;
mod view;

pub(crate) enum PaneEvent {
    /// The window's save notice: a finished change, or `None` when a new
    /// one starts (`feedback = ''`).
    Notice(Option<SharedString>),
}

impl EventEmitter<PaneEvent> for AiPane {}

/// Counts the pane's changes, so a snapshot read that started before a
/// change ended cannot land after it and show the state from before it (a
/// removed model coming back until the next poll).
#[derive(Default)]
struct Epoch(u64);

impl Epoch {
    /// A change started or ended.
    fn bump(&mut self) {
        self.0 += 1;
    }

    /// What a starting read remembers.
    fn current(&self) -> u64 {
        self.0
    }

    /// Whether a read that started at `started` may still be shown.
    fn fresh(&self, started: u64) -> bool {
        started == self.0
    }
}

enum Action {
    Install(String),
    Remove { id: String, keep_files: bool },
    Classification(bool),
    ResetFolder,
}

pub(crate) struct AiPane {
    data: Option<AiSnapshot>,
    /// A change of this pane is running (`busy`).
    busy: bool,
    /// 중단 is running, which has its own guard so it works mid-download.
    cancelling: bool,
    /// A snapshot read is running; a poll tick skips while one is.
    refreshing: bool,
    /// Drops a read that a change overtook.
    epoch: Epoch,
    error: Option<SharedString>,
    fetch_error: Option<SharedString>,
    /// The model whose inline remove confirmation is open.
    removal: Option<String>,
    advanced_open: bool,
    _poll: Task<()>,
}

impl AiPane {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        // Ends when the pane is dropped, which drops the task.
        let poll = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(POLL).await;
            if this.update(cx, |this, cx| this.refresh(cx)).is_err() {
                return;
            }
        });
        let mut this = Self {
            data: None,
            busy: false,
            cancelling: false,
            refreshing: false,
            epoch: Epoch::default(),
            error: None,
            fetch_error: None,
            removal: None,
            advanced_open: false,
            _poll: poll,
        };
        this.refresh(cx);
        this
    }

    /// A change here, or a model install anywhere.
    fn controls_busy(&self) -> bool {
        self.busy || self.data.as_ref().is_some_and(|data| data.busy)
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        let started = self.epoch.current();
        let task = cx
            .global::<Backend>()
            .run(|app| async move { app.ai().snapshot().await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.refreshing = false;
                if this.epoch.fresh(started) {
                    this.adopt(result);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn adopt(&mut self, result: Result<AiSnapshot, String>) {
        match result {
            Ok(snapshot) => {
                // A folder problem keeps 고급 open.
                if snapshot.model_storage.error.is_some() {
                    self.advanced_open = true;
                }
                self.data = Some(snapshot);
                self.fetch_error = None;
            }
            Err(error) => self.fetch_error = Some(archive_error(&error).into()),
        }
    }

    /// A change's own snapshot, read after it: always shown, and every read
    /// that started before it is dropped.
    fn adopt_change(&mut self, result: Result<AiSnapshot, String>) {
        self.epoch.bump();
        self.adopt(result);
    }

    /// Starts a change: none may run, and the last notice and error go.
    fn begin(&mut self, cx: &mut Context<Self>) -> bool {
        if self.controls_busy() {
            return false;
        }
        self.epoch.bump();
        self.busy = true;
        self.error = None;
        cx.emit(PaneEvent::Notice(None));
        cx.notify();
        true
    }

    /// `action`: the change, then a fresh snapshot whether it worked or not.
    fn action(&mut self, action: Action, success: &'static str, cx: &mut Context<Self>) {
        if !self.begin(cx) {
            return;
        }
        let removing = matches!(action, Action::Remove { .. });
        let task = cx.global::<Backend>().run(move |app| async move {
            let ai = app.ai();
            let result = match action {
                Action::Install(catalog_id) => ai.install(catalog_id).await,
                Action::Remove { id, keep_files } => ai.remove(id, true, keep_files).await,
                Action::Classification(enabled) => ai.set_classification(enabled).await,
                Action::ResetFolder => ai.reset_model_directory().await,
            };
            Ok((result, ai.snapshot().await))
        });
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                if removing {
                    this.removal = None;
                }
                match outcome {
                    Ok((result, snapshot)) => {
                        match result {
                            Ok(()) => cx.emit(PaneEvent::Notice(Some(success.into()))),
                            Err(error) => this.error = Some(archive_error(&error).into()),
                        }
                        this.adopt_change(snapshot);
                    }
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// `interrupt`: 중단, never refused for a running change.
    fn cancel_download(&mut self, cx: &mut Context<Self>) {
        if self.cancelling {
            return;
        }
        self.cancelling = true;
        self.epoch.bump();
        cx.notify();
        let task = cx.global::<Backend>().run(|app| async move {
            let ai = app.ai();
            let result = ai.cancel_download().await;
            let snapshot = match result {
                Ok(()) => Some(ai.snapshot().await),
                Err(_) => None,
            };
            Ok((result, snapshot))
        });
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |this, cx| {
                this.cancelling = false;
                match outcome {
                    Ok((Ok(()), snapshot)) => {
                        cx.emit(PaneEvent::Notice(Some(DOWNLOAD_CANCELLED.into())));
                        if let Some(snapshot) = snapshot {
                            this.adopt_change(snapshot);
                        }
                    }
                    Ok((Err(error), _)) | Err(error) => {
                        this.error = Some(archive_error(&error).into())
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 설치 폴더 선택: core first checks that the folder may change now,
    /// then the native panel, then the change. A cancelled panel changes nothing.
    fn choose_folder(&mut self, cx: &mut Context<Self>) {
        if !self.begin(cx) {
            return;
        }
        let check = cx
            .global::<Backend>()
            .run(|app| async move { app.ai().model_directory().await });
        cx.spawn(async move |this, cx| {
            let chosen: Result<bool, String> = async {
                check.await?;
                let panel = cx.update(|cx| dialog::pick_folder("선택", cx));
                let Some(path) = panel.await? else {
                    return Ok(false);
                };
                // Runs on even if the pane closes meanwhile.
                cx.update(|cx| {
                    cx.global::<Backend>()
                        .run(move |app| async move { app.ai().set_model_directory(path).await })
                })
                .await?;
                Ok(true)
            }
            .await;
            let snapshot = cx
                .update(|cx| {
                    cx.global::<Backend>()
                        .run(|app| async move { app.ai().snapshot().await })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match chosen {
                    Ok(true) => cx.emit(PaneEvent::Notice(Some(FOLDER_CHANGED.into()))),
                    Ok(false) => {}
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                this.adopt_change(snapshot);
                cx.notify();
            });
        })
        .detach();
    }
}
