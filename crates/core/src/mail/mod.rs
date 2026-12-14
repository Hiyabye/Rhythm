//! The `email` extension's mail access (#586): the fixed presets, the
//! keychain-only passwords, the TLS connection per preset and platform, a
//! read-only IMAP session, the 90-day message sync and MIME parsing.
//! `App::mail()` is the handle; the tables are `storage/mail.rs`. Mail never
//! feeds AI, ranking, notice dates, recommendations or the archive search.

pub mod charset;
pub mod connect;
pub mod credentials;
#[cfg(any(test, feature = "test-support"))]
pub mod fake;
pub mod parse;
pub mod presets;
pub mod session;
pub mod sync;
#[cfg(test)]
mod sync_tests;
#[cfg(test)]
mod tests;
pub mod utf7;

use presets::Preset;
use std::{fmt, time::Duration};
use tokio::io::{AsyncRead, AsyncWrite};

/// The longest a TCP connect, the TLS handshake or one IMAP command may take.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);

/// Why a mail connection or command failed. Its Korean text ([`Error::message`])
/// names the preset but never the password or what the server said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The server refused the address and password.
    Auth,
    /// The server said IMAP is turned off for the account.
    ImapDisabled,
    /// No connection: DNS, a refused or unreachable address.
    Connection,
    /// The TLS handshake or certificate check failed.
    Tls,
    Timeout,
    /// The server closed the connection in the middle of a command.
    Disconnected,
    /// Any other refusal or a response Rhythm could not read.
    Server,
    /// The server refused to open every folder a sync tried.
    NoFolder,
}

impl Error {
    pub fn message(self, preset: &Preset) -> String {
        let name = preset.name;
        match self {
            Self::Auth => format!(
                "{name} 주소나 {}가 맞지 않습니다. {}",
                preset.password_label, preset.hint
            ),
            Self::ImapDisabled => match preset.imap_hint {
                Some(hint) => format!("{name}에서 IMAP 사용이 꺼져 있습니다. {hint}"),
                None => format!("{name}에서 IMAP 사용이 꺼져 있습니다."),
            },
            Self::Connection => {
                format!("{name} 서버에 연결하지 못했습니다. 인터넷 연결을 확인해 주세요.")
            }
            Self::Tls => format!("{name} 서버와 보안 연결을 맺지 못했습니다."),
            Self::Timeout => {
                format!("{name} 서버가 응답하지 않습니다. 잠시 뒤 다시 시도해 주세요.")
            }
            Self::Disconnected => format!("{name} 서버와의 연결이 끊어졌습니다."),
            Self::Server => format!("{name} 서버가 요청을 처리하지 못했습니다."),
            Self::NoFolder => {
                format!("{name} 서버가 메일함을 열어 주지 않았습니다. 잠시 뒤 다시 시도해 주세요.")
            }
        }
    }
}

/// A connected stream the IMAP session reads and writes: TLS in production,
/// an in-memory pipe to a scripted server in tests.
pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send + fmt::Debug {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + fmt::Debug> Stream for T {}
pub type BoxStream = Box<dyn Stream>;

#[cfg(any(test, feature = "test-support"))]
type Scripted = dyn Fn(&'static Preset) -> crate::app::BoxFuture<'static, Result<BoxStream, Error>>
    + Send
    + Sync;

/// Opens the connection to a preset's server.
#[derive(Clone)]
pub enum Connector {
    Live,
    /// Hands each connection to the test's scripted server instead.
    #[cfg(any(test, feature = "test-support"))]
    Scripted(std::sync::Arc<Scripted>),
}

impl Connector {
    /// A connector that never reaches a server: every connect fails.
    #[cfg(any(test, feature = "test-support"))]
    pub fn offline() -> Self {
        Self::scripted(|_| Box::pin(async { Err(Error::Connection) }))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn scripted(
        connect: impl Fn(&'static Preset) -> crate::app::BoxFuture<'static, Result<BoxStream, Error>>
            + Send
            + Sync
            + 'static,
    ) -> Self {
        Self::Scripted(std::sync::Arc::new(connect))
    }

    pub async fn connect(&self, preset: &'static Preset) -> Result<BoxStream, Error> {
        match self {
            Self::Live => connect::connect(preset).await,
            #[cfg(any(test, feature = "test-support"))]
            Self::Scripted(connect) => connect(preset).await,
        }
    }
}

/// What `App` keeps for mail: the password store, the connector, a gate
/// that serializes account changes (so two adds of one address cannot clear
/// each other's password), the one sync slot that explicit and automatic
/// syncs share, and the automatic loop's wake-up.
pub struct Mail {
    pub(crate) vault: credentials::Vault,
    pub(crate) connector: Connector,
    pub(crate) changes: tokio::sync::Mutex<()>,
    pub(crate) sync: crate::job::Slot,
    pub(crate) wake: tokio::sync::Notify,
    pub(crate) limits: sync::Limits,
}

impl Mail {
    pub fn new(vault: credentials::Vault, connector: Connector) -> Self {
        Self {
            vault,
            connector,
            changes: tokio::sync::Mutex::new(()),
            sync: Default::default(),
            wake: Default::default(),
            limits: sync::Limits::DEFAULT,
        }
    }
}
