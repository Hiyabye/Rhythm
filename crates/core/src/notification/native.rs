//! The macOS and Linux senders behind one interface. Both hand a notification
//! to the OS asynchronously and report a click only to this process, which a
//! response task waits for; Windows activates through its protocol instead.
use std::future::Future;

/// What a send needs before it starts: nothing on macOS, the bus connection
/// with its signals subscribed on Linux. Make it before reserving the
/// attempt, so a desktop without a notification server costs no reservation.
#[cfg(target_os = "macos")]
pub(crate) struct Sender;
#[cfg(target_os = "linux")]
pub(crate) struct Sender(super::linux::Sender);

#[cfg(target_os = "macos")]
pub(crate) async fn sender() -> Result<Sender, String> {
    Ok(Sender)
}

#[cfg(target_os = "linux")]
pub(crate) async fn sender() -> Result<Sender, String> {
    super::linux::sender().await.map(Sender)
}

impl Sender {
    /// Hands the notification to the OS. Both senders start the handoff on
    /// the first poll (macOS always, Linux whenever the bus takes the message
    /// at once), which the seat alerts make under their Store boundary.
    ///
    /// `id` names the macOS request, so a click that reaches a later process
    /// still says which alert it was (#625); without one the crate makes a
    /// UUID. Linux ignores it: its clicks never outlive the sending process.
    pub(crate) fn send(
        self,
        title: String,
        body: String,
        id: Option<&str>,
    ) -> impl Future<Output = Result<Sent, String>> {
        #[cfg(target_os = "macos")]
        {
            // The crate closes the delivered alert when this elapses and
            // resolves the response as `Expired`. Thirty minutes keeps it
            // visible while the user is away without leaving a response task
            // pending indefinitely.
            let mut notification = mac_usernotifications::Notification::new()
                .title(title)
                .message(body)
                .timeout(std::time::Duration::from_secs(1_800));
            if let Some(id) = id {
                notification = notification.id(id);
            }
            let sending = notification.send();
            async move { sending.await.map(Sent).map_err(|error| error.to_string()) }
        }
        #[cfg(target_os = "linux")]
        {
            let _ = id;
            let sender = self.0;
            async move { sender.send(title, body).await.map(Sent) }
        }
    }
}

/// A notification the OS took.
#[cfg(target_os = "macos")]
pub(crate) struct Sent(mac_usernotifications::NotificationHandle);
#[cfg(target_os = "linux")]
pub(crate) struct Sent(super::linux::Sent);

impl Sent {
    /// Waits for the person: `true` only for a click on the notification,
    /// `false` for a dismissal or its 30-minute close.
    pub(crate) async fn activated(self) -> Result<bool, String> {
        #[cfg(target_os = "macos")]
        {
            self.0
                .response()
                .await
                .map(|response| super::is_activation(&response))
                .map_err(|error| error.to_string())
        }
        #[cfg(target_os = "linux")]
        {
            Ok(self.0.activated().await)
        }
    }
}
