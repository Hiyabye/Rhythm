//! A session-only timer. Idle time owns no admission lease; every actual check
//! uses the same Store/admission/controller boundary as a manual request.
use super::*;
use crate::studium::model::AutomaticStatus;
use crate::{archive::sync::SharedStore, operation_gate::AdmissionGate};

pub const MAINTENANCE_STOPPED: &str =
    "백업, 복원 또는 업데이트를 시작해 자동 확인을 멈췄습니다. 끝난 뒤 다시 시작해 주세요.";

pub(super) struct Run {
    pub(super) job: Arc<Job>,
    next_check_at: Option<String>,
    error: Option<String>,
}

pub(super) fn active(state: &State, id: u64) -> bool {
    state.automatic.as_ref().is_some_and(|run| {
        run.job.id == id
            && !run.job.cancel.load(Ordering::Acquire)
            && !run.job.finished.load(Ordering::Acquire)
    })
}

pub(super) fn snapshot(state: &State) -> AutomaticStatus {
    let run = state.automatic.as_ref();
    let is_active = run.is_some_and(|run| active(state, run.job.id));
    AutomaticStatus {
        active: is_active,
        // Command snapshots replace this with the validated persisted value.
        interval_minutes: 5,
        next_check_at: run
            .filter(|_| is_active)
            .and_then(|run| run.next_check_at.clone()),
        error: run.and_then(|run| run.error.clone()),
    }
}

pub(super) fn clear(state: &mut State) {
    if let Some(run) = state.automatic.as_mut() {
        run.next_check_at = None;
        run.error = None;
    }
}

impl Controller {
    /// Caller holds Store. Starting the session never replaces a running job.
    pub fn start_automatic<T: Transport + Clone + 'static>(
        self: &Arc<Self>,
        store: SharedStore,
        gate: Arc<AdmissionGate>,
        shutdown: Arc<AtomicBool>,
        transport: T,
    ) -> Result<(), String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "좌석 확인 상태에 접근하지 못했습니다.")?;
        if state
            .automatic
            .as_ref()
            .is_some_and(|run| !run.job.finished.load(Ordering::Acquire))
        {
            return Err("자동 확인이 실행 중이거나 정리되고 있습니다.".into());
        }
        state.next_automatic = state
            .next_automatic
            .checked_add(1)
            .ok_or("자동 확인을 시작할 수 없습니다.")?;
        let job = Job::new(state.next_automatic, None);
        let initial = state
            .job
            .as_ref()
            .filter(|job| !job.finished.load(Ordering::Acquire))
            .cloned();
        state.automatic = Some(Run {
            job: job.clone(),
            next_check_at: None,
            error: None,
        });
        let owner = self.clone();
        let finish = Finish {
            owner: owner.clone(),
            job: job.clone(),
        };
        tokio::spawn(async move {
            let _finish = finish;
            if let Err(error) = owner
                .automatic_loop(&job, initial, &store, &gate, &shutdown, transport)
                .await
            {
                // A closed gate means maintenance stopped the session; its
                // reservation records one explicit outcome in either timing.
                if !job.cancel.load(Ordering::Acquire) && gate.ensure_open().is_ok() {
                    if let Ok(mut state) = owner.state.lock() {
                        if let Some(run) =
                            state.automatic.as_mut().filter(|run| run.job.id == job.id)
                        {
                            run.error = Some(error);
                        }
                    }
                }
            }
        });
        self.refresh_views();
        Ok(())
    }

    /// Caller holds Store after closing the gate. A session the user had not
    /// paused and that had not already stopped with an error reports why it
    /// ended; maintenance never resumes it.
    pub fn cancel_for_maintenance(&self) {
        if let Ok(mut state) = self.state.lock() {
            if let Some(run) = state.automatic.as_mut() {
                if !run.job.cancel.load(Ordering::Acquire) && run.error.is_none() {
                    run.error = Some(MAINTENANCE_STOPPED.into());
                }
            }
        }
        self.cancel();
    }

    /// Caller holds Store. A manual check continues when the timer is paused.
    pub fn pause_automatic(&self) -> Option<CompletionHandle> {
        let state = self.state.lock().ok()?;
        let run = state.automatic.as_ref()?;
        run.job.cancel.store(true, Ordering::Release);
        let mut jobs = vec![run.job.clone()];
        if let Some(job) = state
            .job
            .as_ref()
            .filter(|job| job.automatic_id == Some(run.job.id))
        {
            job.cancel.store(true, Ordering::Release);
            jobs.push(job.clone());
        }
        self.changed.notify_waiters();
        self.refresh_views();
        Some(CompletionHandle(jobs))
    }

    async fn automatic_loop<T: Transport + Clone + 'static>(
        self: &Arc<Self>,
        run: &Arc<Job>,
        initial: Option<Arc<Job>>,
        store: &SharedStore,
        gate: &Arc<AdmissionGate>,
        shutdown: &Arc<AtomicBool>,
        transport: T,
    ) -> Result<(), String> {
        let mut immediate = initial.is_none();
        if let Some(initial) = initial {
            tokio::select! {
                _ = CompletionHandle(vec![initial.clone()]).wait() => {},
                _ = crate::job::cancelled(&run.cancel, CANCEL_POLL) => return Ok(()),
            }
            if let Some(error) = initial.automatic_stop_error() {
                return Err(error);
            }
        }
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let lease = gate.shared().await?;
            let (running, deadline, wall_deadline, observed_completion) = {
                let saved = store.lock().map_err(|_| "설정에 접근하지 못했습니다.")?;
                gate.ensure_open()?;
                if shutdown.load(Ordering::Acquire) || !saved.enabled(crate::extensions::STUDIUM)? {
                    return Ok(());
                }
                let interval = Duration::from_secs(u64::from(saved.studium_auto_interval()?) * 60);
                let mut state = self
                    .state
                    .lock()
                    .map_err(|_| "좌석 확인 상태에 접근하지 못했습니다.")?;
                if !active(&state, run.id) {
                    return Ok(());
                }
                let running = state
                    .job
                    .as_ref()
                    .filter(|job| !job.finished.load(Ordering::Acquire))
                    .cloned();
                if !immediate {
                    if let Some(error) = state
                        .job
                        .as_ref()
                        .and_then(|job| job.automatic_stop_error())
                    {
                        return Err(error);
                    }
                }
                let deadline = if immediate {
                    tokio::time::Instant::now()
                } else {
                    state
                        .last_completed
                        .unwrap_or_else(tokio::time::Instant::now)
                        + interval
                };
                let delay = deadline.saturating_duration_since(tokio::time::Instant::now());
                let wall_deadline = jiff::Timestamp::now()
                    + jiff::SignedDuration::try_from(delay)
                        .map_err(|_| "자동 확인 간격을 계산하지 못했습니다.")?;
                if let Some(current) = state.automatic.as_mut() {
                    current.next_check_at = if running.is_some() {
                        None
                    } else {
                        Some(rfc3339(wall_deadline))
                    };
                }
                (
                    running,
                    deadline,
                    wall_deadline,
                    (state.last_completed, state.job.as_ref().map(|job| job.id)),
                )
            };
            drop(lease);
            self.refresh_views();
            if let Some(job) = running {
                tokio::select! {
                    _ = CompletionHandle(vec![job.clone()]).wait() => {},
                    _ = crate::job::cancelled(&run.cancel, CANCEL_POLL) => return Ok(()),
                }
                if let Some(error) = job.automatic_stop_error() {
                    return Err(error);
                }
                immediate = false;
                continue;
            }
            tokio::select! {
                _ = due(deadline, wall_deadline) => {},
                _ = &mut changed => continue,
                _ = crate::job::cancelled(&run.cancel, CANCEL_POLL) => return Ok(()),
            }
            // Recheck the session, gate, extension and shutdown while holding
            // Store, then atomically register through the existing controller.
            let lease = gate.shared().await?;
            let cycle = {
                let saved = store.lock().map_err(|_| "설정에 접근하지 못했습니다.")?;
                gate.ensure_open()?;
                if shutdown.load(Ordering::Acquire) || !saved.enabled(crate::extensions::STUDIUM)? {
                    return Ok(());
                }
                let state = self
                    .state
                    .lock()
                    .map_err(|_| "좌석 확인 상태에 접근하지 못했습니다.")?;
                if !active(&state, run.id) {
                    return Ok(());
                }
                if state
                    .job
                    .as_ref()
                    .is_some_and(|job| !job.finished.load(Ordering::Acquire))
                {
                    drop(state);
                    drop(saved);
                    drop(lease);
                    immediate = false;
                    continue;
                }
                // A manual cycle may have completed between the timer wake and
                // acquiring Store. Its completion must reset this deadline.
                if (state.last_completed, state.job.as_ref().map(|job| job.id))
                    != observed_completion
                {
                    drop(state);
                    drop(saved);
                    drop(lease);
                    immediate = false;
                    continue;
                }
                drop(state);
                self.start_for(
                    saved.studium_preferences()?,
                    transport.clone(),
                    store.clone(),
                    lease,
                    Some(run.id),
                )?;
                self.state
                    .lock()
                    .map_err(|_| "좌석 확인 상태에 접근하지 못했습니다.")?
                    .job
                    .clone()
                    .expect("registered automatic cycle")
            };
            immediate = false;
            tokio::select! {
                _ = CompletionHandle(vec![cycle.clone()]).wait() => {},
                _ = crate::job::cancelled(&run.cancel, CANCEL_POLL) => {
                    cycle.cancel.store(true, Ordering::Release);
                    CompletionHandle(vec![cycle.clone()]).wait().await;
                    return Ok(());
                },
            }
            if let Some(error) = cycle.automatic_stop_error() {
                return Err(error);
            }
        }
    }
}

/// `next_check_at` as it has always been written: RFC 3339 at `+00:00`,
/// with no fraction or 3, 6 or 9 digits as needed. jiff's `%.f` would trim
/// the digits.
fn rfc3339(at: jiff::Timestamp) -> String {
    let nanos = at.subsec_nanosecond();
    let fraction = if nanos == 0 {
        ""
    } else if nanos % 1_000_000 == 0 {
        "%.3f"
    } else if nanos % 1_000 == 0 {
        "%.6f"
    } else {
        "%.9f"
    };
    at.strftime(&format!("%Y-%m-%dT%H:%M:%S{fraction}+00:00"))
        .to_string()
}

/// Waits for whichever deadline comes first. Tokio's monotonic clock stops
/// while macOS sleeps, so after wake the shown wall-clock time also counts; a
/// clock moved backward still ends at the monotonic deadline.
pub(super) async fn due(deadline: tokio::time::Instant, wall: jiff::Timestamp) {
    const STEP: Duration = Duration::from_secs(30);
    loop {
        let step = tokio::time::Instant::now() + STEP;
        if deadline <= step {
            tokio::time::sleep_until(deadline).await;
            return;
        }
        tokio::time::sleep_until(step).await;
        if jiff::Timestamp::now() >= wall {
            return;
        }
    }
}

struct Finish {
    owner: Arc<Controller>,
    job: Arc<Job>,
}
impl Drop for Finish {
    fn drop(&mut self) {
        if let Ok(mut state) = self.owner.state.lock() {
            if let Some(job) = state.job.as_ref().filter(|job| {
                job.automatic_id == Some(self.job.id) && !job.finished.load(Ordering::Acquire)
            }) {
                job.cancel.store(true, Ordering::Release);
            }
            if let Some(run) = state
                .automatic
                .as_mut()
                .filter(|run| run.job.id == self.job.id)
            {
                run.next_check_at = None;
            }
        }
        self.job.finished.store(true, Ordering::Release);
        self.job.done.notify_waiters();
        self.owner.changed.notify_waiters();
        self.owner.refresh_views();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn next_check_times_write_as_before() {
        // The same strings the code before #690 wrote.
        let at = |nanos: i64| {
            jiff::Timestamp::from_second(1_797_120_000).unwrap()
                + jiff::SignedDuration::from_nanos(nanos)
        };
        for (nanos, expected) in [
            (0, "2026-12-13T00:00:00+00:00"),
            (500_000_000, "2026-12-13T00:00:00.500+00:00"),
            (123_456_000, "2026-12-13T00:00:00.123456+00:00"),
            (123_456_789, "2026-12-13T00:00:00.123456789+00:00"),
            (1_000, "2026-12-13T00:00:00.000001+00:00"),
        ] {
            assert_eq!(super::rfc3339(at(nanos)), expected);
        }
    }
}
