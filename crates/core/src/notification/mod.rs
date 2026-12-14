//! Native notification plumbing shared by the scheduler's notices, todo
//! reminders and seat alerts: the OS authorization check, the macOS and
//! Linux senders (`native`) and, on Windows, the WinRT toast sender and its
//! protocol activation.
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::take_activation_token;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) mod native;
pub mod permission;
#[cfg(windows)]
pub mod windows;

/// Whether the user really opened a macOS notification: the default action
/// (a click on the body), not a dismissal or the crate's 30-minute timeout.
/// `native::Sent::activated` answers with it for every sender of notices,
/// todo reminders and seat alerts.
#[cfg(target_os = "macos")]
pub(crate) fn is_activation(
    response: &mac_usernotifications::response::NotificationResponse,
) -> bool {
    use mac_usernotifications::response::CloseReason;
    response.is_default_action()
        && !matches!(
            response.close_reason,
            Some(CloseReason::Dismissed | CloseReason::Expired)
        )
}

/// Hands the request id of every click no response task waits for to
/// `on_click` (#625): an alert from an earlier Rhythm process (also the click
/// that launched Rhythm), or one whose task stopped waiting; the shell passes
/// each id to [`App::notification_click`](crate::app::App::notification_click).
///
/// It also makes Rhythm's delegate the notification center's again: only the
/// delegate set last receives clicks, and GPUI sets its own when its system
/// notifications start, so the shell calls this right after
/// `gpui_component::init`, while the app finishes launching. Does nothing in
/// a process without a bundle identifier (UserNotifications would crash).
#[cfg(target_os = "macos")]
pub fn listen_for_unclaimed_clicks(on_click: impl Fn(String) + Send + Sync + 'static) {
    let listening = mac_usernotifications::on_unclaimed_response(move |response| {
        if is_activation(&response) {
            on_click(response.notification_id);
        }
    });
    if let Err(error) = listening {
        log_unless_unbundled(&error);
    }
}

/// An unbundled build (`cargo run`) has no notifications at all, so its
/// missing bundle is not worth a line on every launch.
#[cfg(target_os = "macos")]
fn log_unless_unbundled(error: &mac_usernotifications::Error) {
    if !matches!(error, mac_usernotifications::Error::NoBundleIdentifier) {
        eprintln!("알림 클릭 수신을 준비하지 못했습니다: {error}");
    }
}

/// How long an OS handoff (a macOS or Linux `send`) may take before its
/// outcome is treated as unknown.
#[cfg(any(target_os = "macos", target_os = "linux", test))]
pub(crate) const HANDOFF_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// How a bounded OS handoff ended.
#[cfg(any(target_os = "macos", target_os = "linux", test))]
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Handoff<T> {
    Sent(T),
    /// The owner stopped (disable, maintenance, exit) first.
    Stopped,
    /// No answer within [`HANDOFF_TIMEOUT`].
    TimedOut,
}

/// Awaits `send` until it answers, `stop` resolves or [`HANDOFF_TIMEOUT`]
/// passes, so a send the OS never answers cannot hold its owner's stop.
/// `send` is always polled first: the macOS sender hands the request to the
/// OS on that first poll, so even a stop that is already set lets the handoff
/// begin. A stopped or timed-out handoff may therefore still reach the user;
/// the caller records it as attempted and never replays it.
#[cfg(any(target_os = "macos", target_os = "linux", test))]
pub(crate) async fn bounded<T>(
    send: impl std::future::Future<Output = T>,
    stop: impl std::future::Future<Output = ()>,
) -> Handoff<T> {
    let send = tokio::time::timeout(HANDOFF_TIMEOUT, send);
    tokio::pin!(send);
    tokio::select! {
        biased;
        sent = &mut send => match sent {
            Ok(sent) => Handoff::Sent(sent),
            Err(_) => Handoff::TimedOut,
        },
        _ = stop => Handoff::Stopped,
    }
}

#[cfg(test)]
mod handoff_tests {
    use super::{bounded, Handoff, HANDOFF_TIMEOUT};

    #[tokio::test(start_paused = true)]
    async fn a_send_that_never_answers_ends_at_the_timeout_or_the_stop() {
        let started = tokio::time::Instant::now();
        let outcome = bounded(std::future::pending::<()>(), std::future::pending()).await;
        assert_eq!(outcome, Handoff::TimedOut);
        assert_eq!(started.elapsed(), HANDOFF_TIMEOUT);

        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let waiting = tokio::spawn(bounded(std::future::pending::<()>(), async {
            let _ = stopped.await;
        }));
        tokio::task::yield_now().await;
        drop(stop);
        assert_eq!(waiting.await.unwrap(), Handoff::Stopped);
        assert_eq!(
            bounded(async { 7 }, std::future::pending()).await,
            Handoff::Sent(7)
        );
    }

    /// The macOS sender hands the request to the OS on its first poll, so a
    /// stop that is already set must not keep that poll from happening: the
    /// caller records the handoff as attempted and never sends it again.
    #[tokio::test]
    async fn a_stop_already_set_still_starts_the_handoff() {
        let started = std::sync::atomic::AtomicBool::new(false);
        let send = std::future::poll_fn(|_| {
            started.store(true, std::sync::atomic::Ordering::SeqCst);
            std::task::Poll::<()>::Pending
        });
        assert_eq!(bounded(send, async {}).await, Handoff::Stopped);
        assert!(started.load(std::sync::atomic::Ordering::SeqCst));
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::is_activation;
    use mac_usernotifications::response::{CloseReason, NotificationResponse};

    fn response(default_action: bool, close_reason: Option<CloseReason>) -> NotificationResponse {
        let action_identifier = if default_action {
            // SAFETY: a valid NSString constant of the Apple framework.
            unsafe { objc2_user_notifications::UNNotificationDefaultActionIdentifier.to_string() }
        } else {
            "custom-action".to_string()
        };
        NotificationResponse {
            notification_id: "id".into(),
            action_identifier,
            reply_text: None,
            close_reason,
        }
    }

    #[test]
    fn only_a_default_action_without_a_passive_close_activates() {
        assert!(is_activation(&response(true, None)));
        assert!(!is_activation(&response(false, None)));
        assert!(!is_activation(&response(
            true,
            Some(CloseReason::Dismissed)
        )));
        assert!(!is_activation(&response(true, Some(CloseReason::Expired))));
        assert!(!is_activation(&response(false, Some(CloseReason::Expired))));
    }
}
