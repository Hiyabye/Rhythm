use crate::archive::network::{Access, Client, Fetch, FetchError, Transport};
use std::{net::IpAddr, sync::atomic::AtomicBool};
use url::Url;

#[cfg(any(test, feature = "test-support"))]
use {super::BoxFuture, std::sync::Arc};

#[derive(Clone)]
pub(super) enum Network {
    Live(Client),
    #[cfg(any(test, feature = "test-support"))]
    Scripted(TestNetwork),
}

impl Network {
    pub(super) fn live(user_agent: &'static str) -> Result<Self, String> {
        // The client keeps a `'static` User-Agent; one string per process.
        let agent =
            Box::leak(format!("{user_agent} (local university notice archive)").into_boxed_str());
        Client::new(agent).map(Self::Live)
    }
}

impl Transport for Network {
    async fn server(&self, host: &str) -> Option<IpAddr> {
        match self {
            Self::Live(client) => client.server(host).await,
            #[cfg(any(test, feature = "test-support"))]
            Self::Scripted(_) => None,
        }
    }

    async fn fetch(
        &self,
        url: &Url,
        validators: Option<(Option<String>, Option<String>)>,
        limit: usize,
        cancel: &AtomicBool,
        access: Access,
    ) -> Result<Fetch, FetchError> {
        match self {
            Self::Live(client) => client.fetch(url, validators, limit, cancel, access).await,
            #[cfg(any(test, feature = "test-support"))]
            Self::Scripted(network) => {
                (network.respond)(TestRequest {
                    url: url.clone(),
                    access,
                    limit,
                })
                .await
            }
        }
    }
}

/// A request passed to a scripted archive or seat transport.
#[cfg(any(test, feature = "test-support"))]
pub struct TestRequest {
    pub url: Url,
    pub access: Access,
    pub limit: usize,
}

#[cfg(any(test, feature = "test-support"))]
type Responder = dyn Fn(TestRequest) -> BoxFuture<'static, Result<Fetch, FetchError>> + Send + Sync;

/// Async replies for archive and seat requests in tests.
#[cfg(any(test, feature = "test-support"))]
#[derive(Clone)]
pub struct TestNetwork {
    respond: Arc<Responder>,
    /// Mail connections (`App::mail()`); offline unless a test scripts them.
    pub(super) mail: crate::mail::Connector,
}

#[cfg(any(test, feature = "test-support"))]
impl TestNetwork {
    /// Answers each request with the caller's scripted reply.
    pub fn new(
        respond: impl Fn(TestRequest) -> BoxFuture<'static, Result<Fetch, FetchError>>
            + Send
            + Sync
            + 'static,
    ) -> Self {
        Self {
            respond: Arc::new(respond),
            mail: crate::mail::Connector::offline(),
        }
    }

    /// Hands mail connections to `connector`, such as a scripted IMAP server
    /// (`mail::fake`).
    pub fn with_mail(mut self, connector: crate::mail::Connector) -> Self {
        self.mail = connector;
        self
    }

    /// Fails every request without opening a connection or resolving a host.
    pub fn offline() -> Self {
        Self::new(|_| {
            Box::pin(async {
                Err("테스트에서는 네트워크를 쓰지 않습니다.".into())
            })
        })
    }
}
