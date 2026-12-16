//! The notice notification pipeline: candidate discovery and filtering,
//! claiming, the final policy check and attempt reservation, the digest
//! handoff to the native sender and the click that comes back.

use crate::{
    archive::sync,
    notification::permission::Authorization,
    shell::Ui,
    storage::{
        lock_store,
        proactive::{
            NotificationSensitivity, ProactiveClaim, ProactiveEvent, ProactiveEventKey,
            ProactiveEventKind, ProactiveSettings, QUIET_HOURS_REASON,
        },
        with_store, Store,
    },
};
#[cfg(any(target_os = "macos", target_os = "linux"))]
use crate::{operation_gate::AdmissionGate, shell::Event};
use serde::Serialize;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use tokio::sync::watch;

pub(super) const CANDIDATE_LIMIT: usize = 100;

pub const RATE_LIMIT: u32 = 3;
pub const RATE_WINDOW_SECS: u64 = 600;

#[derive(Clone, Debug, Serialize)]
pub struct NotificationActivation {
    pub event_id: i64,
    pub document_id: i64,
    pub revision_id: i64,
    pub attempt_count: u32,
    pub event_ids: Vec<i64>,
    pub event_attempts: Vec<(i64, u32)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DeliveryItem {
    pub event_id: i64,
    pub document_id: i64,
    pub revision_id: i64,
    pub source_id: String,
    pub source_name: String,
    pub kind: ProactiveEventKind,
    pub title: String,
    pub attempt_count: u32,
}

pub(super) fn eligible(
    sensitivity: NotificationSensitivity,
    score: &crate::storage::personalization::PersonalizationNotificationScore,
) -> bool {
    if score.negative_feedback || !score.negative_interest_matches.is_empty() {
        return false;
    }
    match sensitivity {
        NotificationSensitivity::Important => score.has_preferences && score.score >= 16,
        NotificationSensitivity::Interested => score.explicit_interest_match,
        NotificationSensitivity::All => true,
    }
}

/// Why a candidate must be suppressed instead of delivered, or `None` when it
/// is eligible.
pub(super) fn suppression_reason(
    source_active: bool,
    sensitivity: NotificationSensitivity,
    score: Option<&crate::storage::personalization::PersonalizationNotificationScore>,
) -> Option<String> {
    if !source_active {
        return Some("게시판 구독 또는 확장 기능이 꺼져 있습니다.".to_string());
    }
    if score.is_some_and(|score| eligible(sensitivity, score)) {
        return None;
    }
    Some(
        score
            .map(|score| score.reasons.join(", "))
            .filter(|reason| !reason.is_empty())
            .unwrap_or_else(|| "현재 알림 기준에 맞지 않습니다.".into()),
    )
}

/// Read and score revisions without claiming them. A policy or quiet-hours
/// rejection must not consume the persistent dedupe identity.
pub(super) fn consider_candidates(
    store: &Store,
    settings: &ProactiveSettings,
) -> Result<Vec<DeliveryItem>, String> {
    if !settings.notifications_enabled {
        return Ok(Vec::new());
    }
    let candidates = store.proactive_candidates(CANDIDATE_LIMIT)?;
    let ids = candidates
        .iter()
        .map(|candidate| candidate.document_id)
        .collect::<Vec<_>>();
    let scores = store.personalization_notification_scores(&ids)?;
    let score_by_id = scores
        .into_iter()
        .map(|score| (score.document_id, score))
        .collect::<std::collections::HashMap<_, _>>();
    let mut eligible_candidates = Vec::new();
    for candidate in candidates {
        if !candidate.source_active {
            store.proactive_pass_inactive(&crate::storage::proactive::ProactiveEventKey {
                document_id: candidate.document_id,
                revision_id: candidate.revision_id,
                event_type: candidate.event_type,
            })?;
            continue;
        }
        let score = score_by_id.get(&candidate.document_id);
        let reason = suppression_reason(
            candidate.source_active,
            settings.notification_sensitivity,
            score,
        );
        if let Some(reason) = reason {
            if let crate::storage::proactive::ProactiveClaim::Claimed {
                event_id,
                attempt_count,
            } = store.proactive_claim_event(&crate::storage::proactive::ProactiveEventKey {
                document_id: candidate.document_id,
                revision_id: candidate.revision_id,
                event_type: candidate.event_type,
            })? {
                store.proactive_suppress_event(event_id, Some(attempt_count), Some(&reason))?;
            }
        } else {
            eligible_candidates.push(DeliveryItem {
                event_id: 0,
                document_id: candidate.document_id,
                revision_id: candidate.revision_id,
                source_id: candidate.source_id,
                source_name: candidate.source_name,
                kind: candidate.event_type,
                title: candidate.title,
                attempt_count: 0,
            });
        }
    }
    Ok(eligible_candidates)
}

pub(super) fn due_events(store: &Store) -> Result<Vec<ProactiveEvent>, String> {
    store.proactive_due_events(CANDIDATE_LIMIT)
}

pub(super) fn local_quiet(store: &Store, settings: &ProactiveSettings) -> Result<bool, String> {
    Ok(settings
        .quiet_hours
        .contains(store.proactive_local_minutes()?))
}

pub(super) fn digest_text(items: &[DeliveryItem]) -> Option<(String, String)> {
    let first = items.first()?;
    let title = if items.len() == 1 {
        "새 소식이 도착했습니다".to_string()
    } else {
        format!("새 소식 {}개", items.len())
    };
    let body = if items.len() == 1 {
        format!("{} · {}", first.source_name, first.title)
    } else {
        format!(
            "{} · {} 외 {}개의 새 소식이 있습니다.",
            first.source_name,
            first.title,
            items.len() - 1
        )
    };
    Some((title, body))
}

#[cfg(any(target_os = "macos", target_os = "linux", test))]
pub(super) fn activation_for_items(items: &[DeliveryItem]) -> Option<NotificationActivation> {
    let first = items.first()?;
    Some(NotificationActivation {
        event_id: first.event_id,
        document_id: first.document_id,
        revision_id: first.revision_id,
        attempt_count: first.attempt_count,
        event_ids: items.iter().map(|item| item.event_id).collect(),
        event_attempts: items
            .iter()
            .map(|item| (item.event_id, item.attempt_count))
            .collect(),
    })
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(super) async fn show_digest(
    items: &[DeliveryItem],
) -> Result<Option<crate::notification::native::Sent>, String> {
    let Some((title, body)) = digest_text(items) else {
        return Ok(None);
    };
    crate::notification::native::sender()
        .await?
        .send(title, body, None)
        .await
        .map(Some)
}

/// One tracked task waits for each delivered macOS alert's user response. Alerts
/// expire after 30 minutes while the rate limit allows three per ten minutes, so
/// this bound leaves headroom instead of stalling new deliveries.
const MAX_PENDING_RESPONSE_TASKS: usize = 12;

#[derive(Default)]
pub(super) struct ResponseTasks(pub(super) tokio::task::JoinSet<()>);

impl ResponseTasks {
    pub(super) fn is_full(&self) -> bool {
        self.0.len() >= MAX_PENDING_RESPONSE_TASKS
    }

    #[cfg(any(target_os = "macos", target_os = "linux", test))]
    pub(super) fn spawn(
        &mut self,
        task: impl std::future::Future<Output = ()> + Send + 'static,
    ) -> bool {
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
    pub(super) pending_activation: Arc<Mutex<Option<NotificationActivation>>>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(super) pending_reminder: Arc<Mutex<Option<String>>>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(super) pending_mail: Arc<AtomicBool>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(super) accepting_callbacks: Arc<AtomicBool>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(super) callback_gate: Arc<Mutex<()>>,
    pub(super) response_tasks: ResponseTasks,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(super) operation_gate: Arc<AdmissionGate>,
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
    RATE_LIMIT.saturating_sub(recent_attempts) as usize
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
        if let Some(reason) = suppression_reason(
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
        for event in with_store(store, due_events)?.into_iter().take(slots) {
            let item = {
                let store = lock_store(store)?;
                let candidate = store.proactive_event_candidate(event.id)?;
                let score = store.personalization_notification_score(event.document_id)?;
                let rejection_reason = suppression_reason(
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
            let fresh = consider_candidates(&store, prefs)?;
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

pub(super) async fn discover_and_deliver(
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
        Ok((store.proactive_local_minutes()?, local_quiet(store, prefs)?))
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
        store.proactive_recent_delivery_attempts(RATE_WINDOW_SECS)
    })?;
    let slots = if quiet {
        CANDIDATE_LIMIT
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
                let (title, body) = digest_text(deliver).ok_or("알림 내용을 만들지 못했습니다.")?;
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
    let sent = match crate::notification::bounded(show_digest(&deliver), async {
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
                            if let Some(activation) = activation_for_items(&deliver) {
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
