//! Calendar todo reminders (#189), sent from the scheduler loop while Rhythm is
//! open. Store decides what is due and reserves each handoff, so a reminder held
//! back by quiet hours, the shared rate limit or a full response queue is simply
//! tried again on a later pass while its todo is still ahead. A reserved
//! reminder whose handoff fails is never sent again.
use super::notification::NotificationState;
use crate::shell::{Event, Ui};
use crate::storage::lock_store;
use crate::{archive::sync::SharedStore, storage::calendar::DueReminder};
use std::sync::Mutex;
use tokio::sync::watch;

#[cfg(any(windows, test))]
pub fn token_prefix() -> &'static str {
    crate::windows_identity::current().reminder_prefix.as_str()
}
/// Names a reminder's macOS request (#625): a click that reaches a later
/// process (`didReceiveNotificationResponse` with no response task waiting)
/// carries only the request id, so the id holds the one-use token, like the
/// Windows toast's launch URI.
#[cfg(any(target_os = "macos", test))]
const MACOS_ID_PREFIX: &str = "reminder.";

#[cfg(any(target_os = "macos", test))]
fn macos_request_id(token: &str) -> String {
    format!("{MACOS_ID_PREFIX}{token}")
}

/// The token of a reminder's macOS request id, or `None` for any other alert
/// (notice digests and seat alerts get the crate's UUIDs).
#[cfg(any(target_os = "macos", test))]
pub(super) fn token_from_request_id(id: &str) -> Option<&str> {
    let token = id.strip_prefix(MACOS_ID_PREFIX)?;
    // `token()`'s 64 lowercase hex digits.
    let valid = token.len() == 64
        && token
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    valid.then_some(token)
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
const UNCERTAIN: &str = "할 일 알림 전달 결과를 확인하지 못했습니다. 자동 재전송하지 않습니다.";

pub(super) async fn deliver(
    store: &SharedStore,
    shell: &Ui,
    notifications: &mut NotificationState,
    stop: &watch::Receiver<bool>,
) -> Result<(), String> {
    let now = jiff::ZonedDateTime::now().datetime();
    let (due, clock) = {
        let store = lock_store(store)?;
        (
            store.calendar_due_reminders(now)?,
            store.settings()?.clock_format,
        )
    };
    if due.is_empty() {
        return Ok(());
    }
    let authorization = crate::notification::permission::notification_authorization_status().await;
    if !super::notification::notification_authorization_permits(authorization, false) {
        return Ok(());
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    let _ = (shell, due, clock, stop, notifications);
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    for reminder in due {
        if *stop.borrow() || notifications.response_tasks.is_full() {
            break;
        }
        let token = token()?;
        #[cfg(windows)]
        {
            let _ = shell;
            // Preparing the toast can fail without consuming the latch or a rate slot.
            let (title, body) = text(&reminder, &clock);
            let store = lock_store(store)?;
            let prepared = crate::notification::windows::prepare_reminder(&title, &body, &token)?;
            if store
                .calendar_reminder_reserve(reminder.todo_id, &token, now)?
                .is_none()
            {
                continue;
            }
            // The synchronous handoff shares Store with settings and disable.
            crate::notification::windows::show(prepared).map_err(|_| UNCERTAIN.to_string())?;
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            // Before the reservation: a desktop without a notification
            // server leaves the reminder unlatched for a later pass.
            let sender = crate::notification::native::sender().await?;
            let Some(reminder) =
                lock_store(store)?.calendar_reminder_reserve(reminder.todo_id, &token, now)?
            else {
                continue;
            };
            let (title, body) = text(&reminder, &clock);
            #[cfg(target_os = "macos")]
            let id = Some(macos_request_id(&token));
            #[cfg(target_os = "linux")]
            let id: Option<String> = None;
            let send = sender.send(title, body, id.as_deref());
            let mut stopping = stop.clone();
            // The reservation already latched the reminder, so a stopped or
            // timed-out handoff is never sent again.
            let handle = match crate::notification::bounded(send, async {
                let _ = stopping.wait_for(|stopped| *stopped).await;
            })
            .await
            {
                crate::notification::Handoff::Sent(sent) => {
                    sent.map_err(|_| UNCERTAIN.to_string())?
                }
                crate::notification::Handoff::Stopped => return Ok(()),
                crate::notification::Handoff::TimedOut => return Err(UNCERTAIN.into()),
            };
            let store = store.clone();
            let shell = shell.clone();
            let pending = notifications.pending_reminder.clone();
            let accepting = notifications.accepting_callbacks.clone();
            let callback_gate = notifications.callback_gate.clone();
            let operation_gate = notifications.operation_gate.clone();
            let mut stop = stop.clone();
            notifications.response_tasks.spawn(async move {
                let activated = tokio::select! {
                    _ = stop.changed() => return,
                    activated = handle.activated() => activated,
                };
                if activated != Ok(true) {
                    return;
                }
                let Ok(_lease) = operation_gate.shared().await else {
                    return;
                };
                let Ok(_callback) = callback_gate.lock() else {
                    return;
                };
                if !accepting.load(std::sync::atomic::Ordering::Acquire) {
                    return;
                }
                if let Err(error) = activate(&store, &shell, &pending, &token) {
                    eprintln!("Calendar reminder activation: {error}");
                }
            });
        }
    }
    Ok(())
}

/// Consumes a clicked reminder's token, then shows the window and asks the
/// calendar to open the todo's day. The day also waits in `pending` for a
/// window that subscribes later.
pub(super) fn activate(
    store: &SharedStore,
    shell: &Ui,
    pending: &Mutex<Option<String>>,
    token: &str,
) -> Result<bool, String> {
    let Some(day) = lock_store(store)?.calendar_reminder_consume(token)? else {
        return Ok(false);
    };
    *pending
        .lock()
        .map_err(|_| "할 일 알림 이동 정보를 저장할 수 없습니다.")? = Some(day.clone());
    let handle = shell.clone();
    shell.run_on_main_thread(Box::new(move || {
        if let Err(error) = handle.show_main_window() {
            eprintln!("Lifecycle: 알림 창 복원 실패: {error}");
        }
    }))?;
    shell.emit(Event::ReminderClicked(day));
    Ok(true)
}

fn token() -> Result<String, String> {
    crate::random_hex::<32>().map_err(|_| "할 일 알림 보안 토큰을 만들지 못했습니다.".to_string())
}

#[cfg(any(windows, test))]
pub fn token_from_uri(uri: &str) -> Option<&str> {
    crate::windows_identity::current().reminder_token_from_uri(uri)
}

/// Title and body in the user's 12/24-hour format, like the calendar shows them.
fn text(reminder: &DueReminder, clock: &str) -> (String, String) {
    let day = match reminder.day.parse::<jiff::civil::Date>() {
        Ok(day) => format!("{}월 {}일", day.month(), day.day()),
        Err(_) => reminder.day.clone(),
    };
    let when = match &reminder.time {
        Some(time) => format!("{day} {}", wall_time(time, clock)),
        None => day,
    };
    ("할 일 알림".into(), format!("{}\n{when}", reminder.title))
}
/// Formats a stored time in the user's Korean 12- or 24-hour clock format.
fn wall_time(time: &str, clock: &str) -> String {
    if clock == "24h" {
        return time.to_owned();
    }
    let hour: u32 = time
        .get(..2)
        .and_then(|hour| hour.parse().ok())
        .unwrap_or(0);
    let minutes = time.get(3..5).unwrap_or("00");
    format!(
        "{} {}:{minutes}",
        if hour < 12 { "오전" } else { "오후" },
        match hour % 12 {
            0 => 12,
            hour => hour,
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reminder(time: Option<&str>) -> DueReminder {
        DueReminder {
            todo_id: 1,
            title: "보고서 제출".into(),
            day: "2026-11-05".into(),
            time: time.map(Into::into),
            minutes: 10,
        }
    }

    #[test]
    fn text_follows_the_clock_format() {
        assert_eq!(
            text(&reminder(Some("21:05")), "12h"),
            (
                "할 일 알림".into(),
                "보고서 제출\n11월 5일 오후 9:05".into()
            )
        );
        assert_eq!(
            text(&reminder(Some("00:30")), "12h").1,
            "보고서 제출\n11월 5일 오전 12:30"
        );
        assert_eq!(
            text(&reminder(Some("09:00")), "24h").1,
            "보고서 제출\n11월 5일 09:00"
        );
        assert_eq!(text(&reminder(None), "12h").1, "보고서 제출\n11월 5일");
    }

    #[test]
    fn only_reminder_links_are_accepted() {
        let token = "a".repeat(64);
        let prefix = token_prefix();
        assert_eq!(
            token_from_uri(&format!("{prefix}{token}")),
            Some(token.as_str())
        );
        assert_eq!(
            token_from_uri(&format!("rhythm-win://notification/{token}")),
            None
        );
        assert_eq!(token_from_uri(&format!("{prefix}{}", "g".repeat(64))), None);
        assert_eq!(token_from_uri(prefix), None);
    }

    #[test]
    fn only_reminder_request_ids_carry_a_token() {
        let token = "a".repeat(64);
        assert_eq!(
            token_from_request_id(&macos_request_id(&token)),
            Some(token.as_str())
        );
        // Notice digests and seat alerts keep the crate's UUID ids.
        assert_eq!(
            token_from_request_id("5F0A6C3E-2B7D-4E8A-9C1F-0D2E3B4A5C6D"),
            None
        );
        assert_eq!(token_from_request_id(&token), None);
        assert_eq!(
            token_from_request_id(&format!("reminder.{}", "A".repeat(64))),
            None
        );
        assert_eq!(
            token_from_request_id(&format!("reminder.{}", "a".repeat(63))),
            None
        );
        assert_eq!(token_from_request_id("reminder."), None);
    }
}
