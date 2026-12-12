//! The operating system's notification authorization (macOS
//! UNUserNotificationCenter; on Windows the installed connection; on Linux
//! whether a freedesktop notification server answers). The app's commands
//! only wrap these.
#[cfg(target_os = "macos")]
const CALLBACK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

#[cfg(target_os = "macos")]
mod macos {
    use super::{Authorization, CALLBACK_TIMEOUT};
    use block2::RcBlock;
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNAuthorizationStatus, UNNotificationSettings,
        UNUserNotificationCenter,
    };
    use std::ptr::NonNull;
    use std::sync::Mutex;
    use tokio::sync::oneshot;

    /// `UNUserNotificationCenter` raises an uncaught exception, which aborts
    /// the process, when it has no `.app` bundle (an unbundled development
    /// binary such as the GPUI app's before #354, or a test binary), so
    /// neither call touches it then.
    fn has_bundle() -> bool {
        mac_usernotifications::check_bundle().is_ok()
    }

    pub(super) async fn authorization_status() -> Authorization {
        if !has_bundle() {
            return Authorization::Unavailable;
        }
        let receiver = authorization_status_receiver();
        await_status(receiver, "알림 권한 상태")
            .await
            .unwrap_or(Authorization::Unavailable)
    }

    fn authorization_status_receiver() -> oneshot::Receiver<Authorization> {
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let (sender, receiver) = oneshot::channel();
        let sender = Mutex::new(Some(sender));
        let callback = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
            let status = authorization_status_name(
                unsafe { settings.as_ref() }.authorizationStatus().0 as i64,
            );
            if let Some(sender) = sender.lock().ok().and_then(|mut sender| sender.take()) {
                let _ = sender.send(status);
            }
        });
        center.getNotificationSettingsWithCompletionHandler(&callback);
        receiver
    }

    /// The authorization after the system answered, or `None` when it did
    /// not answer within `CALLBACK_TIMEOUT`: its prompt may still be open.
    pub(super) async fn request_permission() -> Option<Authorization> {
        if !has_bundle() {
            return Some(Authorization::Unavailable);
        }
        let receiver = request_permission_receiver();
        match await_status(receiver, "알림 권한 요청").await {
            Ok(true) => Some(authorization_status().await),
            Ok(false) | Err(Unanswered::Closed) => Some(Authorization::Unavailable),
            Err(Unanswered::TimedOut) => None,
        }
    }

    /// Whether the system answered the request without an error.
    fn request_permission_receiver() -> oneshot::Receiver<bool> {
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let (sender, receiver) = oneshot::channel();
        let sender = Mutex::new(Some(sender));
        let callback = RcBlock::new(move |_, error| {
            let result = error as usize == 0;
            if !result {
                eprintln!("macOS에서 알림 권한 요청을 처리하지 못했습니다.");
            }
            if let Some(sender) = sender.lock().ok().and_then(|mut sender| sender.take()) {
                let _ = sender.send(result);
            }
        });
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert
                | UNAuthorizationOptions::Sound
                | UNAuthorizationOptions::Badge,
            &callback,
        );
        receiver
    }

    /// Why a callback brought no answer.
    #[derive(Debug, PartialEq, Eq)]
    enum Unanswered {
        /// The callback was dropped without answering.
        Closed,
        /// No answer within `CALLBACK_TIMEOUT`; it may still come.
        TimedOut,
    }

    /// The callback's answer.
    async fn await_status<T>(
        receiver: oneshot::Receiver<T>,
        operation: &str,
    ) -> Result<T, Unanswered> {
        match tokio::time::timeout(CALLBACK_TIMEOUT, receiver).await {
            Ok(Ok(status)) => Ok(status),
            Ok(Err(_)) => {
                eprintln!("{operation} 응답 채널이 종료되었습니다.");
                Err(Unanswered::Closed)
            }
            Err(_) => {
                eprintln!("{operation} 시간이 초과되었습니다.");
                Err(Unanswered::TimedOut)
            }
        }
    }

    fn authorization_status_name(status: i64) -> Authorization {
        if status == UNAuthorizationStatus::NotDetermined.0 as i64 {
            Authorization::NotDetermined
        } else if status == UNAuthorizationStatus::Denied.0 as i64 {
            Authorization::Denied
        } else if status == UNAuthorizationStatus::Authorized.0 as i64 {
            Authorization::Authorized
        } else if status == UNAuthorizationStatus::Provisional.0 as i64 {
            Authorization::Provisional
        } else if status == UNAuthorizationStatus::Ephemeral.0 as i64 {
            Authorization::Ephemeral
        } else {
            Authorization::Unknown
        }
    }

    #[cfg(test)]
    mod tests {
        use super::{authorization_status_name, await_status, Authorization, Unanswered};
        use tokio::sync::oneshot;

        #[test]
        fn maps_all_known_authorization_statuses() {
            assert_eq!(authorization_status_name(0), Authorization::NotDetermined);
            assert_eq!(authorization_status_name(1), Authorization::Denied);
            assert_eq!(authorization_status_name(2), Authorization::Authorized);
            assert_eq!(authorization_status_name(3), Authorization::Provisional);
            assert_eq!(authorization_status_name(4), Authorization::Ephemeral);
            assert_eq!(authorization_status_name(-1), Authorization::Unknown);
            assert_eq!(authorization_status_name(5), Authorization::Unknown);
        }

        /// A test binary has no `.app` bundle, like the unbundled GPUI
        /// development binary; asking the notification center there aborts.
        #[tokio::test]
        async fn a_process_without_a_bundle_is_unavailable() {
            assert_eq!(
                super::authorization_status().await,
                Authorization::Unavailable
            );
            assert_eq!(
                super::request_permission().await,
                Some(Authorization::Unavailable)
            );
        }

        /// A prompt still open when the wait ends is told apart from a
        /// callback that went away without an answer.
        #[tokio::test(start_paused = true)]
        async fn an_unanswered_callback_is_timed_out_or_closed() {
            let (sender, receiver) = oneshot::channel::<bool>();
            assert_eq!(
                await_status(receiver, "test").await,
                Err(Unanswered::TimedOut)
            );
            drop(sender);
            let (sender, receiver) = oneshot::channel::<bool>();
            drop(sender);
            assert_eq!(
                await_status(receiver, "test").await,
                Err(Unanswered::Closed)
            );
            let (sender, receiver) = oneshot::channel();
            sender.send(true).unwrap();
            assert_eq!(await_status(receiver, "test").await, Ok(true));
        }
    }
}

/// The operating system's notification authorization. macOS reports every
/// state; Windows only
/// `authorized`, `denied`, `not_determined` (no notifier setting yet) and
/// `unavailable`; Linux only `authorized` and `unavailable`; a timeout or a
/// failed check is `unavailable`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Authorization {
    NotDetermined,
    Denied,
    Authorized,
    Provisional,
    Ephemeral,
    Unknown,
    Unavailable,
}

impl Authorization {
    /// Whether the system shows Rhythm's notifications now; provisional and
    /// ephemeral macOS authorization do.
    pub fn allows_delivery(self) -> bool {
        matches!(self, Self::Authorized | Self::Provisional | Self::Ephemeral)
    }
}

/// Reads the operating system's notification authorization without prompting.
/// On Windows this is notification availability plus installed protocol
/// ownership; on Linux whether a notification server answers; other hosts
/// report unavailable.
pub async fn notification_authorization_status() -> Authorization {
    #[cfg(target_os = "macos")]
    {
        macos::authorization_status().await
    }
    #[cfg(windows)]
    {
        super::windows::authorization()
    }
    #[cfg(target_os = "linux")]
    {
        super::linux::authorization().await
    }
    #[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
    {
        Authorization::Unavailable
    }
}

pub struct NotificationConnectionResult {
    status: Authorization,
    test_notification_requested: bool,
    answer_pending: bool,
}

impl NotificationConnectionResult {
    /// A request's answer, scripted by a test in place of the OS.
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_test(status: Authorization, test_notification_requested: bool) -> Self {
        Self {
            status,
            test_notification_requested,
            answer_pending: false,
        }
    }

    /// A request the system has not answered in time, scripted by a test in
    /// place of the OS.
    #[cfg(any(test, feature = "test-support"))]
    pub fn pending_for_test() -> Self {
        Self {
            status: Authorization::Unavailable,
            test_notification_requested: false,
            answer_pending: true,
        }
    }

    /// The authorization after the request; `unavailable` while the answer
    /// is pending.
    pub fn status(&self) -> Authorization {
        self.status
    }

    /// The macOS prompt did not answer within the wait and may still be
    /// open, so a later authorization read can show the user's answer.
    pub fn answer_pending(&self) -> bool {
        self.answer_pending
    }

    /// Windows sent its one test notification (never true on macOS).
    pub fn test_notification_requested(&self) -> bool {
        self.test_notification_requested
    }
}

/// Invoked only by an explicit user action. macOS asks for authorization;
/// Windows has no prompt, so it checks the installed connection and sends one
/// test notification without changing Windows settings; Linux has no prompt
/// either and reads the server again.
pub async fn request_permission() -> Result<NotificationConnectionResult, String> {
    #[cfg(target_os = "macos")]
    let (status, test_notification_requested, answer_pending) =
        match macos::request_permission().await {
            Some(status) => (status, false, false),
            None => (Authorization::Unavailable, false, true),
        };
    #[cfg(windows)]
    let (status, test_notification_requested, answer_pending) = {
        let (status, requested) =
            tokio::task::spawn_blocking(super::windows::request_connection_test)
                .await
                .map_err(|_| "알림 연결을 확인하지 못했습니다.".to_string())??;
        (status, requested, false)
    };
    #[cfg(target_os = "linux")]
    let (status, test_notification_requested, answer_pending) =
        (super::linux::authorization().await, false, false);
    #[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
    let (status, test_notification_requested, answer_pending) =
        (Authorization::Unavailable, false, false);
    Ok(NotificationConnectionResult {
        status,
        test_notification_requested,
        answer_pending,
    })
}

#[cfg(all(test, not(any(target_os = "macos", windows, target_os = "linux"))))]
mod tests {
    use super::Authorization;

    #[tokio::test]
    async fn notification_permission_is_unavailable_off_supported_platforms() {
        assert_eq!(
            super::notification_authorization_status().await,
            Authorization::Unavailable
        );
        let result = super::request_permission().await.unwrap();
        assert_eq!(result.status, Authorization::Unavailable);
        assert!(!result.test_notification_requested);
        assert!(!result.answer_pending);
    }
}
