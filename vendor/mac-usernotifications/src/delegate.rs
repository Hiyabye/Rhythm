//! [`UNUserNotificationCenterDelegate`] implementation:
//! receives user responses and controls foreground presentation.
//!
//! `NotificationDelegate` is a single Objective-C object that lives for the whole process lifetime.
//! It's installed on `UNUserNotificationCenter` once at worker startup via [`install`]
//! (Rhythm patch: [`crate::on_unclaimed_response`] installs it, or takes it back, at any time).
//!
//! **Foreground presentation:** macOS silently drops notifications when the app is in the foreground unless the delegate implements `willPresentNotification`.
//!  This delegate returns `.banner | .sound` so foreground and background notifications look the same.
//!
//! **Response handling:** callers register a `oneshot::Sender<NotificationResponse>` keyed by request identifier via [`register_response_sender`].
//! When macOS fires `didReceiveNotificationResponse`, the delegate looks up and fires that sender.
//!
//! Rhythm patch (#625): a response with no registered sender (an alert from an earlier
//! process) goes to the handler set with [`set_unclaimed_handler`] instead of being dropped.
//!
//! Senders for notifications the user never touched are dropped when the app exits.
//! The receiver resolves to `Err(Canceled)`, which callers treat as a cancelled state.
//!
//! [`UNUserNotificationCenterDelegate`]: https://developer.apple.com/documentation/usernotifications/unusernotificationcenterdelegate

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

use futures_channel::oneshot;
use objc2::{AnyThread, define_class, rc::Retained, runtime::AnyObject};
use objc2_foundation::{NSObject, NSObjectProtocol};
use objc2_user_notifications::{
    UNNotification, UNNotificationPresentationOptions, UNNotificationResponse,
    UNTextInputNotificationResponse, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

use crate::response::NotificationResponse;

/// Global map: request-id -> response sender.
static PENDING: OnceLock<Mutex<HashMap<String, oneshot::Sender<NotificationResponse>>>> =
    OnceLock::new();

fn pending() -> &'static Mutex<HashMap<String, oneshot::Sender<NotificationResponse>>> {
    PENDING.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn register_response_sender(
    request_id: String,
    tx: oneshot::Sender<NotificationResponse>,
) {
    let mut registrations = pending().lock().expect("pending map poisoned");
    // PendingGuard closes its receiver before taking this same lock to remove
    // it. A worker registering after cancellation must not resurrect it.
    if !tx.is_canceled() {
        registrations.insert(request_id, tx);
    }
}

pub(crate) fn deregister_response_sender(request_id: &str) {
    let removed = pending()
        .lock()
        .expect("pending map poisoned")
        .remove(request_id);
    if removed.is_some() {
        log::debug!("deregistered pending sender for {request_id:?}");
    }
}

/// Rhythm patch: where responses with no pending sender go (#625).
type Unclaimed = Box<dyn Fn(NotificationResponse) + Send + Sync>;
static UNCLAIMED: OnceLock<Unclaimed> = OnceLock::new();

/// Sets the handler for unclaimed responses; the first one stays.
pub(crate) fn set_unclaimed_handler(handler: Unclaimed) -> bool {
    UNCLAIMED.set(handler).is_ok()
}

/// Hands a response to its pending sender, or to the unclaimed handler when
/// nothing waits for it: an alert sent by an earlier process of this app, or
/// one whose response future was dropped.
fn deliver(response: NotificationResponse) {
    let request_id = response.notification_id.clone();
    let tx = pending()
        .lock()
        .expect("pending map poisoned")
        .remove(&request_id);
    if let Some(tx) = tx {
        if tx.send(response).is_err() {
            log::warn!("receiver for request {request_id:?} was already dropped");
        }
    } else if let Some(handler) = UNCLAIMED.get() {
        handler(response);
    } else {
        log::debug!("no pending sender for request {request_id:?} (fire-and-forget notification)");
    }
}

#[cfg(test)]
/// Inspect the synthetic registration without installing a native delegate.
pub(crate) fn has_response_sender(request_id: &str) -> bool {
    pending()
        .lock()
        .expect("pending map poisoned")
        .contains_key(request_id)
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "MacUserNotificationsDelegate"]
    pub struct NotificationDelegate;

    unsafe impl NSObjectProtocol for NotificationDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
        /// Called by macOS just before a notification is displayed while the
        /// app is in the foreground.
        ///
        /// Without this method macOS silently discards the notification banner
        /// and sound. We return `Banner | Sound` so foreground notifications
        /// behave identically to background ones.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present_notification(
            &self,
            _center: &UNUserNotificationCenter,
            notification: &UNNotification,
            completion_handler: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            let request_id = notification.request().identifier().to_string();
            log::debug!("willPresentNotification request_id={request_id:?}");

            completion_handler.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive_response(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion_handler: &block2::DynBlock<dyn Fn()>,
        ) {
            let request_id = response.notification().request().identifier().to_string();
            let action_id = response.actionIdentifier().to_string();

            log::debug!(
                "didReceiveNotificationResponse \
                 request_id={request_id:?} action={action_id:?}"
            );

            let reply_text: Option<String> = {
                let any: &AnyObject = response.as_ref();
                any.downcast_ref::<UNTextInputNotificationResponse>()
                    .map(|tr| tr.userText().to_string())
            };
            if let Some(ref text) = reply_text {
                log::debug!("reply text = {text:?}");
            }

            deliver(NotificationResponse::from_objc(
                request_id, action_id, reply_text,
            ));

            completion_handler.call(());
        }
    }
);

impl NotificationDelegate {
    fn new() -> Retained<Self> {
        let this = Self::alloc().set_ivars(());
        unsafe { objc2::msg_send![super(this), init] }
    }
}

/// Sets this crate's delegate on the notification center. Rhythm patch
/// (#625): every call sets it again, so [`crate::on_unclaimed_response`] can
/// take the center back from a delegate another framework set in between.
pub(crate) fn install() {
    static DELEGATE: OnceLock<Retained<NotificationDelegate>> = OnceLock::new();
    let delegate = DELEGATE.get_or_init(|| {
        log::debug!("creating NotificationDelegate");
        NotificationDelegate::new()
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(&**delegate)));
}

#[cfg(test)]
mod tests {
    use super::*;

    static UNCLAIMED_SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

    fn response(id: &str) -> NotificationResponse {
        NotificationResponse {
            notification_id: id.into(),
            action_identifier: "synthetic".into(),
            reply_text: None,
            close_reason: None,
        }
    }

    /// Rhythm patch (#625): only a response nothing waits for reaches the
    /// unclaimed handler. Synthetic: no native delegate, alert or OS callback.
    #[test]
    fn only_responses_without_a_pending_sender_reach_the_unclaimed_handler() {
        assert!(set_unclaimed_handler(Box::new(|response| {
            UNCLAIMED_SEEN
                .lock()
                .unwrap()
                .push(response.notification_id)
        })));
        let (sender, mut receiver) = oneshot::channel();
        register_response_sender("rhythm-synthetic-claimed".into(), sender);
        deliver(response("rhythm-synthetic-claimed"));
        deliver(response("rhythm-synthetic-unclaimed"));
        let claimed = receiver.try_recv().unwrap().unwrap();
        assert_eq!(claimed.notification_id, "rhythm-synthetic-claimed");
        assert_eq!(
            *UNCLAIMED_SEEN.lock().unwrap(),
            ["rhythm-synthetic-unclaimed"]
        );
    }
}
