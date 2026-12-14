//! Count-only new-mail notifications (#723), sent from the scheduler loop
//! while Rhythm is open. The automatic mail sync queues new unread INBOX mail;
//! Store reserves each handoff, so mail held back by quiet hours, the shared
//! rate limit or a full response queue waits for a later pass. A reserved
//! notification whose handoff fails is never sent again. The notification
//! says only how many: no sender, subject, address, account or text.
use super::notification::NotificationState;
use crate::archive::sync::SharedStore;
use crate::shell::{Event, Ui};
use crate::storage::lock_store;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::watch;

#[cfg(any(windows, test))]
pub fn token_prefix() -> &'static str {
    crate::windows_identity::current().mail_prefix.as_str()
}

/// Names a new-mail notification's macOS request: a click that reaches a
/// later process carries only the request id, so the id holds the one-use
/// token, like a reminder's (`reminder.`).
#[cfg(any(target_os = "macos", test))]
const MACOS_ID_PREFIX: &str = "mail.";

#[cfg(any(target_os = "macos", test))]
fn macos_request_id(token: &str) -> String {
    format!("{MACOS_ID_PREFIX}{token}")
}

/// The token of a new-mail notification's macOS request id, or `None` for
/// any other alert.
#[cfg(any(target_os = "macos", test))]
pub(super) fn token_from_request_id(id: &str) -> Option<&str> {
    let token = id.strip_prefix(MACOS_ID_PREFIX)?;
    crate::storage::is_sha256_hex(token).then_some(token)
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
const UNCERTAIN: &str = "새 메일 알림 전달 결과를 확인하지 못했습니다. 자동 재전송하지 않습니다.";

pub(super) async fn deliver(
    store: &SharedStore,
    shell: &Ui,
    notifications: &mut NotificationState,
    stop: &watch::Receiver<bool>,
) -> Result<(), String> {
    if !lock_store(store)?.mail_notification_pending()? {
        return Ok(());
    }
    let authorization = crate::notification::permission::notification_authorization_status().await;
    if !permitted_or_dropped(
        store,
        super::notification::notification_authorization_permits(authorization, false),
    )? {
        return Ok(());
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    let _ = (shell, stop, notifications);
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    {
        if *stop.borrow() || notifications.response_tasks.is_full() {
            return Ok(());
        }
        let token = token()?;
        #[cfg(windows)]
        {
            let _ = shell;
            // Preparing the toast can fail without consuming the queue or a
            // rate slot. Under the one Store lock the reservation counts the
            // same mail as the toast.
            let store = lock_store(store)?;
            let unread = store.mail_notification_unread()?;
            let prepared =
                crate::notification::windows::prepare_mail(TITLE, &body(unread), &token)?;
            if store.mail_notification_reserve(&token)?.is_none() {
                return Ok(());
            }
            // The synchronous handoff shares Store with settings and disable.
            crate::notification::windows::show(prepared).map_err(|_| UNCERTAIN.to_string())?;
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            // Before the reservation: a desktop without a notification
            // server leaves the queue for a later pass.
            let sender = crate::notification::native::sender().await?;
            let Some(count) = lock_store(store)?.mail_notification_reserve(&token)? else {
                return Ok(());
            };
            #[cfg(target_os = "macos")]
            let id = Some(macos_request_id(&token));
            #[cfg(target_os = "linux")]
            let id: Option<String> = None;
            let send = sender.send(TITLE.into(), body(count), id.as_deref());
            let mut stopping = stop.clone();
            // The reservation already emptied the queue, so a stopped or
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
            let pending = notifications.pending_mail.clone();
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
                if !accepting.load(Ordering::Acquire) {
                    return;
                }
                if let Err(error) = activate(&store, &shell, &pending, &token) {
                    eprintln!("Mail notification activation: {error}");
                }
            });
        }
    }
    Ok(())
}

/// Whether delivery may go on. Without OS permission the queued mail is
/// dropped, as when none of it is unread any more (no attempt, no token):
/// permission granted later must not announce mail that arrived while it
/// could not be shown, which unlike a reminder never stops being due.
fn permitted_or_dropped(store: &SharedStore, permits: bool) -> Result<bool, String> {
    if !permits {
        lock_store(store)?.mail_notification_clear_queue()?;
    }
    Ok(permits)
}

/// Consumes a clicked notification's token, then shows the window and asks
/// it to open the 메일 page. The click also waits in `pending` for a window
/// that subscribes later.
pub(super) fn activate(
    store: &SharedStore,
    shell: &Ui,
    pending: &AtomicBool,
    token: &str,
) -> Result<bool, String> {
    if !lock_store(store)?.mail_notification_consume(token)? {
        return Ok(false);
    }
    pending.store(true, Ordering::Release);
    let handle = shell.clone();
    shell.run_on_main_thread(Box::new(move || {
        if let Err(error) = handle.show_main_window() {
            eprintln!("Lifecycle: 알림 창 복원 실패: {error}");
        }
    }))?;
    shell.emit(Event::MailClicked);
    Ok(true)
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
fn token() -> Result<String, String> {
    crate::random_hex::<32>().map_err(|_| "새 메일 알림 보안 토큰을 만들지 못했습니다.".to_string())
}

#[cfg(any(windows, test))]
pub fn token_from_uri(uri: &str) -> Option<&str> {
    crate::windows_identity::current().mail_token_from_uri(uri)
}

const TITLE: &str = "새 메일";

/// The body: only how many, in plain digits.
fn body(count: u32) -> String {
    format!("읽지 않은 새 메일 {count}통이 도착했습니다.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_says_only_how_many() {
        assert_eq!(TITLE, "새 메일");
        assert_eq!(body(1), "읽지 않은 새 메일 1통이 도착했습니다.");
        assert_eq!(body(12), "읽지 않은 새 메일 12통이 도착했습니다.");
    }

    struct Shown(std::sync::atomic::AtomicUsize);

    impl crate::shell::Shell for Shown {
        fn run_on_main_thread(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), String> {
            task();
            Ok(())
        }
        fn show_main_window(&self) -> Result<(), String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    #[test]
    fn a_click_consumes_its_token_shows_the_window_and_opens_mail_once() {
        let (_directory, store) = crate::storage::temp_store();
        store.set_enabled(crate::extensions::EMAIL, true).unwrap();
        store
            .set_enabled(crate::extensions::PROACTIVE, true)
            .unwrap();
        let mut settings = store.proactive_settings().unwrap();
        settings.notifications_enabled = true;
        settings.quiet_hours.enabled = false;
        store.proactive_save_settings(&settings).unwrap();
        store.mail_set_notify(true).unwrap();
        let account = store
            .mail_add_account(
                "naver",
                "me@naver.com",
                &[crate::mail::session::Folder {
                    name: "INBOX".into(),
                    delimiter: None,
                    role: Some(crate::mail::session::Role::Inbox),
                    selectable: true,
                }],
            )
            .unwrap();
        let message = crate::storage::mail::NewMessage {
            meta: crate::mail::session::Meta {
                uid: 2,
                flags: Vec::new(),
                internal_date: None,
                size: 1,
            },
            parsed: Default::default(),
            too_large: false,
        };
        store
            .mail_insert_new_messages(account.folders[0].id, &[message], Some(1))
            .unwrap();
        let token = "cd".repeat(32);
        assert_eq!(store.mail_notification_reserve(&token).unwrap(), Some(1));
        let store: SharedStore = std::sync::Arc::new(std::sync::Mutex::new(store));
        let shell = std::sync::Arc::new(Shown(Default::default()));
        let ui = Ui::new(shell.clone());
        let mut events = ui.subscribe();
        let pending = AtomicBool::new(false);
        assert!(!activate(&store, &ui, &pending, &"ef".repeat(32)).unwrap());
        assert!(!pending.load(Ordering::Acquire));
        assert!(activate(&store, &ui, &pending, &token).unwrap());
        assert!(pending.load(Ordering::Acquire));
        assert_eq!(shell.0.load(Ordering::SeqCst), 1);
        assert!(matches!(events.try_recv(), Ok(Event::MailClicked)));
        assert!(!activate(&store, &ui, &pending, &token).unwrap(), "one use");
        assert_eq!(shell.0.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn without_os_permission_the_queue_is_dropped() {
        let (_directory, store) = crate::storage::temp_store();
        store.set_enabled(crate::extensions::EMAIL, true).unwrap();
        store
            .set_enabled(crate::extensions::PROACTIVE, true)
            .unwrap();
        let mut settings = store.proactive_settings().unwrap();
        settings.notifications_enabled = true;
        settings.quiet_hours.enabled = false;
        store.proactive_save_settings(&settings).unwrap();
        store.mail_set_notify(true).unwrap();
        let account = store
            .mail_add_account(
                "naver",
                "me@naver.com",
                &[crate::mail::session::Folder {
                    name: "INBOX".into(),
                    delimiter: None,
                    role: Some(crate::mail::session::Role::Inbox),
                    selectable: true,
                }],
            )
            .unwrap();
        let message = |uid| crate::storage::mail::NewMessage {
            meta: crate::mail::session::Meta {
                uid,
                flags: Vec::new(),
                internal_date: None,
                size: 1,
            },
            parsed: Default::default(),
            too_large: false,
        };
        store
            .mail_insert_new_messages(account.folders[0].id, &[message(1), message(2)], Some(0))
            .unwrap();
        let store: SharedStore = std::sync::Arc::new(std::sync::Mutex::new(store));
        assert!(permitted_or_dropped(&store, true).unwrap());
        assert_eq!(
            store
                .lock()
                .unwrap()
                .mail_notification_queue()
                .unwrap()
                .len(),
            2
        );
        assert!(!permitted_or_dropped(&store, false).unwrap());
        let store = store.lock().unwrap();
        assert!(store.mail_notification_queue().unwrap().is_empty());
        assert!(!store.mail_notification_pending().unwrap());
        // Dropped, not announced: no attempt and no token.
        assert_eq!(store.mail_notification_token_count().unwrap(), 0);
        assert_eq!(store.proactive_recent_delivery_attempts(600).unwrap(), 0);
    }

    #[test]
    fn only_mail_links_are_accepted() {
        let token = "a".repeat(64);
        let prefix = token_prefix();
        assert_eq!(prefix, "rhythm-win://mail/");
        assert_eq!(
            token_from_uri(&format!("{prefix}{token}")),
            Some(token.as_str())
        );
        assert_eq!(
            token_from_uri(&format!("rhythm-win://reminder/{token}")),
            None
        );
        assert_eq!(token_from_uri(&format!("{prefix}{}", "g".repeat(64))), None);
        assert_eq!(token_from_uri(prefix), None);
    }

    #[test]
    fn only_mail_request_ids_carry_a_token() {
        let token = "a".repeat(64);
        assert_eq!(
            token_from_request_id(&macos_request_id(&token)),
            Some(token.as_str())
        );
        assert_eq!(token_from_request_id(&format!("reminder.{token}")), None);
        assert_eq!(
            token_from_request_id("5F0A6C3E-2B7D-4E8A-9C1F-0D2E3B4A5C6D"),
            None
        );
        assert_eq!(token_from_request_id(&token), None);
        assert_eq!(
            token_from_request_id(&format!("mail.{}", "A".repeat(64))),
            None
        );
        assert_eq!(
            token_from_request_id(&format!("mail.{}", "a".repeat(63))),
            None
        );
        assert_eq!(token_from_request_id("mail."), None);
        // A reminder's request id is still the reminder's.
        assert_eq!(
            super::super::reminders::token_from_request_id(&format!("reminder.{token}")),
            Some(token.as_str())
        );
    }
}
