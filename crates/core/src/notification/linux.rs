//! The freedesktop notification sender (#647): `org.freedesktop.Notifications`
//! on the session bus, which GNOME, KDE and the other desktops serve. As on
//! macOS, a click reaches only the process that sent the notification, and
//! only while it runs. There is no permission prompt: a server that answers
//! on the bus counts as authorized.
use super::permission::Authorization;
use std::{
    collections::HashMap,
    pin::Pin,
    sync::Mutex,
    time::{Duration, Instant},
};
use zbus::Variant;

/// How long one call to the notification server may take.
const CALL_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a sent notification waits for a click before Rhythm closes it:
/// the 30 minutes a macOS alert stays, so one nobody acts on cannot hold a
/// response slot of the scheduler or the seat alerts for good.
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(1_800);
/// The action a click on the notification's body invokes.
const DEFAULT_ACTION: &str = "default";
const APP_NAME: &str = "Rhythm";
const UNAVAILABLE: &str = "알림 서비스에 연결하지 못했습니다.";
/// How long the activation token of a click waits for the window it should
/// raise. The shell takes it as soon as the click asks for the window.
const TOKEN_LIFETIME: Duration = Duration::from_secs(30);

/// The XDG activation token that came with the last click on a notification
/// (#647), until the shell takes it to raise its window: on Wayland only a
/// token from the person's own action lets an app bring its window forward.
static CLICK_TOKEN: Mutex<Option<(String, Instant)>> = Mutex::new(None);

/// Takes the activation token of the last notification click, when one came
/// within the last 30 seconds.
pub fn take_activation_token() -> Option<String> {
    let taken = CLICK_TOKEN.lock().ok()?.take();
    taken
        .filter(|(_, at)| at.elapsed() < TOKEN_LIFETIME)
        .map(|(token, _)| token)
}

#[zbus::proxy(
    interface = "org.freedesktop.Notifications",
    default_service = "org.freedesktop.Notifications",
    default_path = "/org/freedesktop/Notifications"
)]
trait Notifications {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: &[&str],
        hints: HashMap<&str, Variant<'_>>,
        expire_timeout: i32,
    ) -> zbus::Result<u32>;

    fn close_notification(&self, id: u32) -> zbus::Result<()>;

    fn get_server_information(&self) -> zbus::Result<(String, String, String, String)>;

    #[zbus(signal)]
    fn action_invoked(&self, id: u32, action_key: String) -> zbus::Result<()>;

    #[zbus(signal)]
    fn notification_closed(&self, id: u32, reason: u32) -> zbus::Result<()>;

    /// Sent before `ActionInvoked` by servers that support it (GNOME, KDE).
    #[zbus(signal)]
    fn activation_token(&self, id: u32, activation_token: String) -> zbus::Result<()>;
}

/// A new session-bus connection. Each use opens its own, on the Tokio
/// runtime it runs on, so none outlives the runtime that made it.
async fn proxy() -> zbus::Result<NotificationsProxy<'static>> {
    let connection = zbus::Connection::session().await?;
    NotificationsProxy::builder(&connection)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
}

/// `authorized` while a notification server answers, else `unavailable`.
pub(super) async fn authorization() -> Authorization {
    let answer = tokio::time::timeout(CALL_TIMEOUT, async {
        proxy().await?.get_server_information().await
    })
    .await;
    match answer {
        Ok(Ok(_)) => Authorization::Authorized,
        Ok(Err(error)) => {
            eprintln!("Linux 알림 서비스 확인 실패: {error}");
            Authorization::Unavailable
        }
        Err(_) => {
            eprintln!("Linux 알림 서비스 확인 시간이 초과되었습니다.");
            Authorization::Unavailable
        }
    }
}

type Signals<S> = Pin<Box<S>>;

/// A connection to the notification server with its click, close and
/// activation-token signals already subscribed, so none can arrive before
/// Rhythm listens.
pub(crate) struct Sender {
    proxy: NotificationsProxy<'static>,
    invoked: Signals<ActionInvokedStream>,
    closed: Signals<NotificationClosedStream>,
    tokens: Signals<ActivationTokenStream>,
}

pub(crate) async fn sender() -> Result<Sender, String> {
    let connected = tokio::time::timeout(CALL_TIMEOUT, async {
        let proxy = proxy().await?;
        let invoked = Box::pin(proxy.receive_action_invoked().await?);
        let closed = Box::pin(proxy.receive_notification_closed().await?);
        let tokens = Box::pin(proxy.receive_activation_token().await?);
        zbus::Result::Ok(Sender {
            proxy,
            invoked,
            closed,
            tokens,
        })
    })
    .await;
    match connected {
        Ok(Ok(sender)) => Ok(sender),
        Ok(Err(error)) => {
            eprintln!("Linux 알림 서비스 연결 실패: {error}");
            Err(UNAVAILABLE.into())
        }
        Err(_) => Err(UNAVAILABLE.into()),
    }
}

impl Sender {
    /// Hands the notification to the server; the server's id comes back.
    /// The message goes out on the first poll whenever the bus takes it at
    /// once, as the macOS sender dispatches on its first poll.
    pub(crate) async fn send(self, title: String, body: String) -> Result<Sent, String> {
        let id = self
            .proxy
            .notify(
                APP_NAME,
                0,
                "",
                &title,
                &body,
                &[DEFAULT_ACTION, "열기"],
                HashMap::new(),
                -1,
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(Sent { id, sender: self })
    }
}

/// A notification the server took.
pub(crate) struct Sent {
    id: u32,
    sender: Sender,
}

/// What a signal says about notification `id`: `Some(true)` for a click on
/// its body, `Some(false)` for another action or its closing, `None` when it
/// is about another notification.
fn answer(id: u32, invoked: Option<(u32, &str)>, closed: Option<u32>) -> Option<bool> {
    match (invoked, closed) {
        (Some((signal, action)), _) if signal == id => Some(action == DEFAULT_ACTION),
        (_, Some(signal)) if signal == id => Some(false),
        _ => None,
    }
}

impl Sent {
    /// Waits for the person: `true` for a click on the notification, `false`
    /// when it was dismissed, the bus went away or 30 minutes passed, after
    /// which Rhythm closes it. A click leaves the activation token the server
    /// sent with it for [`take_activation_token`].
    pub(crate) async fn activated(self) -> bool {
        let Sent { id, sender } = self;
        let Sender {
            proxy,
            mut invoked,
            mut closed,
            mut tokens,
        } = sender;
        let mut token = None;
        let mut tokens_open = true;
        let wait = async {
            loop {
                // The token comes before the click, and a click before the
                // close it causes; take them in that order.
                let answer = tokio::select! {
                    biased;
                    signal = next(&mut tokens), if tokens_open => {
                        match signal {
                            Some(signal) => match signal.args() {
                                Ok(args) if args.id == id => {
                                    token = Some(args.activation_token);
                                }
                                _ => {}
                            },
                            // The click and close streams answer for a bus
                            // that went away.
                            None => tokens_open = false,
                        }
                        None
                    }
                    signal = next(&mut invoked) => match signal {
                        Some(signal) => signal.args().ok().and_then(|args| {
                            answer(id, Some((args.id, args.action_key.as_str())), None)
                        }),
                        None => Some(false),
                    },
                    signal = next(&mut closed) => match signal {
                        Some(signal) => signal
                            .args()
                            .ok()
                            .and_then(|args| answer(id, None, Some(args.id))),
                        None => Some(false),
                    },
                };
                if let Some(answer) = answer {
                    return answer;
                }
            }
        };
        match tokio::time::timeout(RESPONSE_TIMEOUT, wait).await {
            Ok(activated) => {
                if activated {
                    if let (Some(token), Ok(mut slot)) = (token, CLICK_TOKEN.lock()) {
                        *slot = Some((token, Instant::now()));
                    }
                }
                activated
            }
            Err(_) => {
                let _ = tokio::time::timeout(CALL_TIMEOUT, proxy.close_notification(id)).await;
                false
            }
        }
    }
}

async fn next<S: futures_core::Stream>(stream: &mut Pin<Box<S>>) -> Option<S::Item> {
    std::future::poll_fn(|context| stream.as_mut().poll_next(context)).await
}

#[cfg(test)]
mod tests {
    use super::answer;

    #[test]
    fn only_a_click_on_the_body_of_this_notification_activates() {
        assert_eq!(answer(7, Some((7, "default")), None), Some(true));
        assert_eq!(answer(7, Some((7, "other")), None), Some(false));
        assert_eq!(answer(7, None, Some(7)), Some(false));
        // Signals about other notifications are not an answer.
        assert_eq!(answer(7, Some((8, "default")), None), None);
        assert_eq!(answer(7, None, Some(8)), None);
    }

    /// Whatever the session offers (a desktop here, no bus in CI), the read
    /// ends with one of the two states and never prompts.
    #[tokio::test]
    async fn the_server_reads_as_authorized_or_unavailable() {
        let status = super::authorization().await;
        assert!(matches!(
            status,
            super::Authorization::Authorized | super::Authorization::Unavailable
        ));
    }
}
