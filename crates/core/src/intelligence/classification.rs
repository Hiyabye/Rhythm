//! Deterministic, local notice classification from embedding similarity.
//!
//! The pinned embedding model produces one unit-length vector per notice
//! revision; the inputs, prototypes and scoring are the shared contract in
//! `rhythm_embed`. A score below [`rhythm_embed::MIN_SCORE`] becomes `기타` with a
//! low-confidence marker kept in SQLite.

use crate::{
    intelligence::{
        model_storage::resolve_model_path,
        models::{self, catalog, verify_file},
        Worker, INTERRUPTED,
    },
    storage::{
        intelligence::{AiModel, AiPreferences},
        Store,
    },
};
pub use rhythm_embed::config_hash;
use rhythm_embed::{classify_with, input, prototype_inputs, SEARCH_INSTRUCTION};
use serde::Serialize;
use std::{
    future::Future,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::sync::{Mutex as AsyncMutex, Notify};

const BATCH: u32 = 8;
/// Release the embedding process after this much idle time. Classification is
/// cheap, but the process still reserves model memory.
const IDLE_UNLOAD: Duration = Duration::from_secs(60);

/// Runtime state exposed to Settings. Process-local, never persisted.
#[derive(Clone, Serialize)]
pub struct Status {
    pub state: &'static str,
    pub processed: u64,
    /// Why the current engine cannot classify; None when healthy.
    pub detail: Option<String>,
}

type Prototypes = Vec<(&'static str, Vec<f32>)>;

/// Resets a "classifying" state left behind by an early return of `advance`
/// (contended lock, pause, shutdown). A state a failure or the end of the pass
/// already set is kept.
struct ClassifyingGuard<'a>(&'a Mutex<&'static str>);

impl Drop for ClassifyingGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        if *state == "classifying" {
            *state = "idle";
        }
    }
}

/// Holds classification quiesced: no batch or search uses the engine while it
/// lives. Drop releases the batch guard before resuming, so no batch starts
/// ahead of it.
pub struct PauseGuard {
    controller: Arc<Controller>,
    guard: Option<tokio::sync::OwnedMutexGuard<()>>,
}

impl Drop for PauseGuard {
    fn drop(&mut self) {
        drop(self.guard.take());
        self.controller.resume();
    }
}

impl PauseGuard {
    /// Releases the batch guard so `shutdown` can acquire it during exit, but
    /// keeps classification paused: no new batch starts before the process ends.
    pub fn release_for_exit(self) {
        let mut this = std::mem::ManuallyDrop::new(self);
        drop(this.guard.take());
    }
}

/// Pauses after consecutive failed embedding requests of one model identity;
/// the last one repeats.
const EMBED_RETRY_PAUSES: [Duration; 3] = [
    Duration::from_secs(60),
    Duration::from_secs(5 * 60),
    Duration::from_secs(15 * 60),
];

/// A failed embedding request (not an integrity failure): the model is tried
/// again at `until`, with a longer pause after each further failure. Memory
/// only; a success or `invalidate` clears it.
struct EmbedBackoff {
    identity: String,
    failures: usize,
    until: Instant,
}

pub struct Controller {
    worker: AsyncMutex<Worker>,
    batch: Arc<AsyncMutex<()>>,
    paused: AtomicBool,
    /// Set for good by `shutdown`: a pause dropped while exit waits for the
    /// batch guard must not let a search start the engine again.
    closed: AtomicBool,
    processed: AtomicU64,
    state: Mutex<&'static str>,
    detail: Mutex<Option<String>>,
    last_work: Mutex<Option<Instant>>,
    verified: Mutex<Option<String>>,
    failed: Mutex<Option<String>>,
    backoff: Mutex<Option<EmbedBackoff>>,
    prototypes: AsyncMutex<Option<Prototypes>>,
    prototypes_sha: Mutex<Option<String>>,
    /// Last search query vector (model identity, query, vector), so paging
    /// through results does not embed the same query again.
    last_query: Mutex<Option<(String, String, Vec<f32>)>>,
    wake: Notify,
    /// Raised by `halt` after it sets `paused`: a batch or search holding the
    /// batch guard abandons its model load or embedding request at once
    /// instead of running into the load and request deadlines. A holder takes
    /// `notified()` before it checks `halted`, so every interrupt either shows
    /// in the flags or completes that future.
    interrupt: Notify,
}

type LocalEngine<'a> = (tokio::sync::MutexGuard<'a, Worker>, std::path::PathBuf);

/// The selected, installed embedding model and its identity (the artifact
/// SHA-256). No network or SQLite work here. `None` means classification is
/// off or no usable model is selected.
fn select_model(preferences: &AiPreferences, model: Option<AiModel>) -> Option<(AiModel, String)> {
    if !preferences.classification_enabled {
        return None;
    }
    model
        .filter(|model| model.status == "installed" && model.kind == "embedding")
        .and_then(|model| {
            let identity = model.sha256.clone()?;
            Some((model, identity))
        })
}

/// `select_model` on the stored effective preferences.
fn selected_model(store: &Store) -> Result<Option<(AiModel, String)>, String> {
    let preferences = store.ai_effective_preferences()?;
    let model = preferences
        .embedding_model_id
        .as_ref()
        .and_then(|id| store.ai_model(id).ok().flatten());
    Ok(select_model(&preferences, model))
}

impl Controller {
    pub fn new(llama: &Path, runtime: &Path) -> Self {
        let pooling = catalog()
            .into_iter()
            .find(|entry| entry.kind == "embedding")
            .and_then(|entry| entry.pooling)
            .unwrap_or_else(|| "last".into());
        Self::with_worker(Worker::configured(llama, runtime, &pooling))
    }

    fn with_worker(worker: Worker) -> Self {
        Self {
            worker: AsyncMutex::new(worker),
            batch: Arc::new(AsyncMutex::new(())),
            paused: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            processed: AtomicU64::new(0),
            state: Mutex::new("idle"),
            detail: Mutex::new(None),
            last_work: Mutex::new(None),
            verified: Mutex::new(None),
            failed: Mutex::new(None),
            backoff: Mutex::new(None),
            prototypes: AsyncMutex::new(None),
            prototypes_sha: Mutex::new(None),
            last_query: Mutex::new(None),
            wake: Notify::new(),
            interrupt: Notify::new(),
        }
    }

    pub fn status(&self) -> Status {
        Status {
            state: self.state.lock().map(|value| *value).unwrap_or("idle"),
            processed: self.processed.load(Ordering::Relaxed),
            detail: self.detail.lock().ok().and_then(|value| value.clone()),
        }
    }

    pub fn wake(&self) {
        self.wake.notify_waiters();
    }

    /// Called after inventory or preference changes: the next batch
    /// re-verifies the file and reloads the process.
    pub fn invalidate(&self) {
        if let Ok(mut verified) = self.verified.lock() {
            *verified = None;
        }
        if let Ok(mut failed) = self.failed.lock() {
            *failed = None;
        }
        self.clear_backoff();
        if let Ok(mut detail) = self.detail.lock() {
            *detail = None;
        }
        if let Ok(mut last_query) = self.last_query.lock() {
            *last_query = None;
        }
        self.wake();
    }

    /// Blocks new batches and interrupts one in flight: its load or request
    /// is abandoned and the process reaped, and nothing of it is stored. The
    /// guard keeps classification paused; dropping it resumes work.
    pub async fn quiesce(self: &Arc<Self>) -> PauseGuard {
        self.halt();
        PauseGuard {
            controller: self.clone(),
            guard: Some(self.batch.clone().lock_owned().await),
        }
    }

    /// Pauses and interrupts a batch or search in flight without waiting for
    /// it. The caller resumes (a `PauseGuard`) or closes for exit.
    fn halt(&self) {
        self.paused.store(true, Ordering::Release);
        self.interrupt.notify_waiters();
    }

    /// Paused, or shut down for exit: no batch or search may use the engine.
    fn halted(&self) -> bool {
        self.paused.load(Ordering::Acquire) || self.closed.load(Ordering::Acquire)
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::Release);
        self.wake();
    }

    /// Stops the process and waits until it is reaped, without acquiring the
    /// batch guard. The caller must hold a `PauseGuard` so no new batch starts
    /// before a model file is removed or an installer replaces the executable.
    pub async fn stop_worker(&self) -> Result<(), String> {
        let result = self.worker.lock().await.stop_confirmed().await;
        self.invalidate();
        result
    }

    pub async fn shutdown(&self) {
        self.closed.store(true, Ordering::Release);
        self.halt();
        let _guard = self.batch.clone().lock_owned().await;
        self.worker.lock().await.shutdown().await;
    }

    async fn unload_if_idle(&self, force: bool) {
        if !self.release_worker(force).await {
            return;
        }
        if let Ok(mut state) = self.state.lock() {
            *state = if force { "disabled" } else { "idle" };
        }
        if let Ok(mut detail) = self.detail.lock() {
            *detail = None;
        }
    }

    /// Shuts the engine down once idle (or at once when `force`) without
    /// touching the reported state. False when it stayed up.
    async fn release_worker(&self, force: bool) -> bool {
        let idle = self
            .last_work
            .lock()
            .map(|last| last.is_none_or(|last| last.elapsed() >= IDLE_UNLOAD))
            .unwrap_or(true);
        if !force && !idle {
            return false;
        }
        let Ok(mut worker) = self.worker.try_lock() else {
            return false;
        };
        if worker.status().model.is_some() {
            worker.shutdown().await;
            if let Ok(mut verified) = self.verified.lock() {
                *verified = None;
            }
        }
        true
    }

    fn set_failure(&self, identity: &str, detail: &str) {
        if let Ok(mut failed) = self.failed.lock() {
            *failed = Some(identity.to_owned());
        }
        if let Ok(mut stored) = self.detail.lock() {
            *stored = Some(detail.to_owned());
        }
        *self.state.lock().unwrap_or_else(|error| error.into_inner()) = "failed";
    }

    /// Remembers the model that failed so it is not retried until invalidated.
    fn fail(&self, identity: &str) {
        self.set_failure(identity, "분류 모델 파일을 확인하지 못했습니다.");
    }

    /// A failed embedding request keeps classification and semantic search
    /// off only for a growing pause; a later pass tries the engine again.
    fn embed_failed(&self, identity: &str, detail: &str, now: Instant) {
        if let Ok(mut backoff) = self.backoff.lock() {
            let failures = backoff
                .as_ref()
                .filter(|current| current.identity == identity)
                .map_or(1, |current| current.failures + 1);
            let pause = EMBED_RETRY_PAUSES[(failures - 1).min(EMBED_RETRY_PAUSES.len() - 1)];
            *backoff = Some(EmbedBackoff {
                identity: identity.to_owned(),
                failures,
                until: now + pause,
            });
        }
        if let Ok(mut stored) = self.detail.lock() {
            *stored = Some(detail.to_owned());
        }
        *self.state.lock().unwrap_or_else(|error| error.into_inner()) = "failed";
    }

    fn clear_backoff(&self) {
        if let Ok(mut backoff) = self.backoff.lock() {
            *backoff = None;
        }
    }

    fn backing_off(&self, identity: &str, now: Instant) -> bool {
        self.backoff
            .lock()
            .map(|value| {
                value
                    .as_ref()
                    .is_some_and(|current| current.identity == identity && now < current.until)
            })
            .unwrap_or(false)
    }

    /// Permanently failed (until invalidated) or paused after a failed request.
    fn stopped(&self, identity: &str) -> bool {
        self.is_failed(identity) || self.backing_off(identity, Instant::now())
    }

    fn is_failed(&self, identity: &str) -> bool {
        self.failed
            .lock()
            .map(|value| value.as_deref() == Some(identity))
            .unwrap_or(false)
    }

    /// Reads current preferences and processes at most one bounded batch. The
    /// SQLite guard is never held across embedding.
    pub async fn advance(
        &self,
        store: &Mutex<Store>,
        models: &models::Controller,
        data_root: &Path,
        shutdown: &AtomicBool,
    ) {
        if self.halted() || shutdown.load(Ordering::Acquire) {
            return;
        }
        let selected = {
            let Ok(store) = store.try_lock() else {
                return;
            };
            let Ok(selected) = selected_model(&store) else {
                return;
            };
            selected
        };
        let Some((model, identity)) = selected else {
            self.unload_if_idle(true).await;
            return;
        };
        if self.stopped(&identity) {
            // A failed or paused model keeps its "failed" state and detail.
            self.release_worker(false).await;
            return;
        }
        if models.busy() || self.halted() {
            return;
        }
        let candidates = {
            let Ok(store) = store.try_lock() else {
                return;
            };
            match store.ai_embedding_candidates(&identity, config_hash(), BATCH) {
                Ok(candidates) => candidates,
                Err(error) => {
                    eprintln!("Classification candidates: {error}");
                    return;
                }
            }
        };
        if candidates.is_empty() {
            self.unload_if_idle(false).await;
            return;
        }
        if let Ok(mut state) = self.state.lock() {
            *state = "classifying";
        }
        if let Ok(mut detail) = self.detail.lock() {
            *detail = None;
        }
        let _classifying = ClassifyingGuard(&self.state);
        let Ok(_batch) = self.batch.try_lock() else {
            return;
        };
        let interrupted = self.interrupt.notified();
        tokio::pin!(interrupted);
        if self.halted() || shutdown.load(Ordering::Acquire) {
            return;
        }
        let Some((mut worker, path)) = self
            .local_engine(data_root, &model, &identity, &mut interrupted)
            .await
        else {
            return;
        };
        // A halt during the file check ends it above; one just after it starts
        // no server.
        if self.halted() || shutdown.load(Ordering::Acquire) {
            return;
        }
        // Prototype vectors depend on the embedding model, not on the scoring
        // config, but a config change reuses them while reclassifying. The key
        // only changes when the model changes.
        if self
            .prototypes_sha
            .lock()
            .map(|value| value.as_deref() != Some(&identity))
            .unwrap_or(true)
        {
            *self.prototypes.lock().await = None;
            if let Ok(mut value) = self.prototypes_sha.lock() {
                *value = Some(identity.clone());
            }
        }
        // Only an answered request shows the engine works again.
        let mut embedded = false;
        let prototypes = {
            let mut slot = self.prototypes.lock().await;
            match slot.as_ref() {
                Some(prototypes) => prototypes.clone(),
                None => {
                    let (owners, texts): (Vec<_>, Vec<_>) = prototype_inputs().into_iter().unzip();
                    let mut vectors = Vec::new();
                    for chunk in texts.chunks(crate::intelligence::MAX_EMBED_BATCH) {
                        match worker.embed_until(&path, chunk, &mut interrupted).await {
                            Ok(values) => vectors.extend(values),
                            Err(error) if error == INTERRUPTED => return,
                            Err(error) => {
                                eprintln!("Classification prototypes: {error}");
                                self.embed_failed(&identity, &error, Instant::now());
                                return;
                            }
                        }
                    }
                    let loaded = owners
                        .into_iter()
                        .zip(vectors)
                        .collect::<Vec<(&'static str, Vec<f32>)>>();
                    *slot = Some(loaded.clone());
                    embedded = true;
                    loaded
                }
            }
        };
        let dimension = prototypes
            .first()
            .map(|(_, vector)| vector.len())
            .unwrap_or(0);
        let mut results: Vec<(i64, i64, Vec<f32>)> = Vec::new();
        let mut inputs = Vec::new();
        let mut targets = Vec::new();
        for (document_id, revision_id) in candidates {
            let stored = {
                let Ok(store) = store.try_lock() else {
                    break;
                };
                store
                    .ai_embedding(document_id, revision_id, &identity)
                    .ok()
                    .flatten()
            };
            match stored {
                Some(stored)
                    if stored.dim as usize == dimension && stored.vector.len() == dimension =>
                {
                    results.push((document_id, revision_id, stored.vector));
                }
                _ => {
                    let text = {
                        let Ok(store) = store.try_lock() else {
                            break;
                        };
                        store
                            .classification_text(document_id, revision_id)
                            .ok()
                            .flatten()
                    };
                    if let Some((title, body)) = text {
                        inputs.push(input(&title, &body));
                        targets.push((document_id, revision_id));
                    }
                }
            }
        }
        if !inputs.is_empty() {
            match worker.embed_until(&path, &inputs, &mut interrupted).await {
                Ok(vectors) => {
                    results.extend(targets.into_iter().zip(vectors).map(
                        |((document_id, revision_id), vector)| (document_id, revision_id, vector),
                    ));
                    embedded = true;
                }
                Err(error) if error == INTERRUPTED => return,
                Err(error) => {
                    eprintln!("Classification embedding: {error}");
                    self.embed_failed(&identity, &error, Instant::now());
                    return;
                }
            }
        }
        if embedded {
            self.clear_backoff();
        }
        drop(worker);
        let mut written = 0u64;
        {
            let Ok(store) = store.try_lock() else {
                return;
            };
            // The request can take minutes. Store nothing when the extension,
            // the switch or the model changed meanwhile; the next pass stops
            // the engine.
            let current = selected_model(&store).ok().flatten();
            if current.is_none_or(|(_, current)| current != identity) {
                return;
            }
            for (document_id, revision_id, vector) in results {
                if vector.len() != dimension
                    || store
                        .ai_save_embedding(document_id, revision_id, &identity, &vector)
                        .is_err()
                {
                    continue;
                }
                let classified = classify_with(&vector, &prototypes);
                if let Err(error) = store.ai_save_classification(
                    &crate::storage::intelligence::ClassificationWrite {
                        document_id,
                        revision_id,
                        model_sha256: &identity,
                        config_hash: config_hash(),
                        category: classified.category,
                        score: classified.score,
                        margin: classified.margin,
                        low_confidence: classified.low_confidence,
                    },
                ) {
                    eprintln!("Classification save: {error}");
                    continue;
                }
                written += 1;
            }
        }
        self.processed.fetch_add(written, Ordering::Relaxed);
        if let Ok(mut last) = self.last_work.lock() {
            *last = Some(Instant::now());
        }
        if let Ok(mut state) = self.state.lock() {
            *state = if written > 0 { "idle" } else { "waiting" };
        }
        if let Ok(mut detail) = self.detail.lock() {
            *detail = None;
        }
    }

    /// The local worker and model path, verifying the file once per identity.
    /// A failed check marks the identity failed until invalidated; an
    /// `interrupted` one (a halt) returns `None` and leaves it unverified.
    async fn local_engine(
        &self,
        data_root: &Path,
        model: &AiModel,
        identity: &str,
        interrupted: &mut (impl Future<Output = ()> + Unpin),
    ) -> Option<LocalEngine<'_>> {
        let Ok(path) = resolve_model_path(data_root, model) else {
            self.fail(identity);
            return None;
        };
        let bytes = model.bytes;
        let needs_verify = self
            .verified
            .lock()
            .map(|value| value.as_deref() != Some(identity))
            .unwrap_or(true);
        let mut worker = self.worker.lock().await;
        if needs_verify {
            let copy = path.clone();
            let expected = identity.to_owned();
            let cancel = Arc::new(AtomicBool::new(false));
            let flag = cancel.clone();
            let mut check = tokio::task::spawn_blocking(move || {
                verify_file(&copy, Some((&expected, bytes)), &flag)
            });
            let verified = tokio::select! {
                verified = &mut check => verified,
                () = &mut *interrupted => {
                    // Hashing the whole model takes seconds, which exit and
                    // maintenance must not wait for. The check stops within
                    // one read; it is awaited so the file is closed before
                    // maintenance removes or replaces it.
                    cancel.store(true, Ordering::Release);
                    let _ = check.await;
                    return None;
                }
            };
            if !matches!(verified, Ok(Ok(_))) {
                worker.shutdown().await;
                self.fail(identity);
                return None;
            }
            if let Ok(mut value) = self.verified.lock() {
                *value = Some(identity.to_owned());
            }
        }
        Some((worker, path))
    }

    /// Embeds a search query with the selected local embedding model, for
    /// comparison with stored notice vectors of the same model identity.
    /// `None` means search stays text-only: classification is off, no model
    /// is installed, or the engine is busy with an inventory operation.
    pub async fn query_vector(
        &self,
        store: &Mutex<Store>,
        models: &models::Controller,
        data_root: &Path,
        query: &str,
    ) -> Option<(String, Vec<f32>)> {
        let (model, identity) = {
            let store = store.lock().ok()?;
            selected_model(&store).ok()??
        };
        if models.busy() {
            return None;
        }
        let vector = self.embed_query(data_root, &model, &identity, query).await;
        // Only the loop unloads an idle engine, and it runs only while the
        // extension is on. A search that overlapped the turn-off must not
        // leave the engine loaded with no loop to release it.
        let still_on = store.lock().ok().is_some_and(|store| {
            store
                .ai_effective_preferences()
                .is_ok_and(|preferences| preferences.classification_enabled)
        });
        if !still_on {
            self.unload_if_idle(true).await;
            return None;
        }
        Some((identity, vector?))
    }

    /// The query vector, from the last search or one embedding request. The
    /// batch guard keeps it from overlapping a classification batch, and a
    /// paused or failed engine is not started.
    async fn embed_query(
        &self,
        data_root: &Path,
        model: &AiModel,
        identity: &str,
        query: &str,
    ) -> Option<Vec<f32>> {
        let query = query.split_whitespace().collect::<Vec<_>>().join(" ");
        if query.is_empty() {
            return None;
        }
        if let Some((_, _, vector)) = self.last_query.lock().ok().and_then(|last| {
            last.clone()
                .filter(|(cached, text, _)| cached == identity && *text == query)
        }) {
            return Some(vector);
        }
        if self.stopped(identity) || self.halted() {
            return None;
        }
        let _batch = self.batch.lock().await;
        let interrupted = self.interrupt.notified();
        tokio::pin!(interrupted);
        if self.halted() {
            return None;
        }
        let (mut worker, path) = self
            .local_engine(data_root, model, identity, &mut interrupted)
            .await?;
        if self.halted() {
            return None;
        }
        let vector = match worker
            .embed_until(
                &path,
                &[format!("{SEARCH_INSTRUCTION}{query}")],
                &mut interrupted,
            )
            .await
        {
            Ok(mut vectors) if vectors.len() == 1 => vectors.pop()?,
            Ok(_) => return None,
            Err(error) if error == INTERRUPTED => return None,
            Err(error) => {
                eprintln!("Search embedding: {error}");
                drop(worker);
                self.embed_failed(identity, &error, Instant::now());
                return None;
            }
        };
        drop(worker);
        self.clear_backoff();
        if let Ok(mut last) = self.last_work.lock() {
            *last = Some(Instant::now());
        }
        if let Ok(mut last_query) = self.last_query.lock() {
            *last_query = Some((identity.to_owned(), query, vector.clone()));
        }
        Some(vector)
    }
}

/// The background loop: one bounded batch at a time, woken by new work or
/// every five seconds. `shutdown` (exit) ends it and stops the engine for
/// good. `stop` (its extension turned off) interrupts a batch or search in
/// flight, releases the engine and leaves the controller ready for a later
/// loop. Both are signalled with `wake`.
pub async fn run(
    classifier: Arc<Controller>,
    store: Arc<Mutex<Store>>,
    models: models::Controller,
    data_root: std::path::PathBuf,
    shutdown: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) {
    let ending = || shutdown.load(Ordering::Acquire) || stop.load(Ordering::Acquire);
    loop {
        let woken = classifier.wake.notified();
        tokio::pin!(woken);
        // Registered before the flags are read, so an end signalled between
        // the read and the wait still wakes this pass.
        woken.as_mut().enable();
        if !ending() {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                _ = &mut woken => {}
            }
        }
        if shutdown.load(Ordering::Acquire) {
            classifier.shutdown().await;
            return;
        }
        if stop.load(Ordering::Acquire) {
            break;
        }
        let advance = classifier.advance(&store, &models, &data_root, &shutdown);
        tokio::pin!(advance);
        // An end signalled during the batch interrupts it; the pause this
        // leaves is lifted by the `quiesce` guard below or kept by shutdown.
        let interrupt_on_end = async {
            loop {
                let woken = classifier.wake.notified();
                tokio::pin!(woken);
                woken.as_mut().enable();
                if ending() {
                    classifier.halt();
                    return;
                }
                woken.await;
            }
        };
        tokio::select! {
            () = &mut advance => {}
            () = interrupt_on_end => advance.await,
        }
    }
    let _paused = classifier.quiesce().await;
    classifier.unload_if_idle(true).await;
}

#[cfg(test)]
mod tests;
