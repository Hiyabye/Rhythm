//! TCP to a preset's exact host and port, then TLS from the first byte.
//! Every step is bounded; certificate and host-name checks always stay on.
use super::{
    presets::{Preset, Tls},
    BoxStream, Error, Stream, CONNECT_TIMEOUT, HANDSHAKE_TIMEOUT,
};
use std::{future::Future, net::SocketAddr, time::Duration};
use tokio::{
    net::{lookup_host, TcpStream},
    time::timeout,
};

pub(crate) async fn connect(preset: &'static Preset) -> Result<BoxStream, Error> {
    let tcp = timeout(CONNECT_TIMEOUT, tcp(preset))
        .await
        .map_err(|_| Error::Timeout)??;
    handshake(preset, tcp).await
}

/// The first public address of the preset's host that accepts a connection.
/// A private, loopback or link-local answer is never dialed.
async fn tcp(preset: &Preset) -> Result<TcpStream, Error> {
    let addresses: Vec<SocketAddr> = lookup_host((preset.host, preset.port))
        .await
        .map_err(|_| Error::Connection)?
        .filter(|address| rhythm_sources::policy::public_ip(address.ip()))
        .collect();
    first_answering(&addresses, TcpStream::connect).await
}

/// The shortest time one address gets before the next is tried.
const MIN_ATTEMPT: Duration = Duration::from_secs(3);

/// Tries each address in turn, each for its share of [`CONNECT_TIMEOUT`]
/// (at least [`MIN_ATTEMPT`]), so an address that never answers (a
/// blackholed IPv6 route) leaves time for the next one. [`connect`] still
/// bounds the whole search by [`CONNECT_TIMEOUT`].
async fn first_answering<T, F, Fut>(addresses: &[SocketAddr], connect: F) -> Result<T, Error>
where
    F: Fn(SocketAddr) -> Fut,
    Fut: Future<Output = std::io::Result<T>>,
{
    let count = u32::try_from(addresses.len()).unwrap_or(u32::MAX).max(1);
    let share = (CONNECT_TIMEOUT / count).max(MIN_ATTEMPT);
    for &address in addresses {
        if let Ok(Ok(stream)) = timeout(share, connect(address)).await {
            return Ok(stream);
        }
    }
    Err(Error::Connection)
}

/// The preset's TLS handshake over `stream`, within [`HANDSHAKE_TIMEOUT`].
pub(crate) async fn handshake<S: Stream + 'static>(
    preset: &'static Preset,
    stream: S,
) -> Result<BoxStream, Error> {
    let handshake = async {
        match preset.tls {
            Tls::Public => public(preset.host, stream).await,
            Tls::Sogang => sogang(preset.host, stream).await,
        }
    };
    timeout(HANDSHAKE_TIMEOUT, handshake)
        .await
        .map_err(|_| Error::Timeout)?
}

/// The public mail services: the Rustls config of every client that reaches a
/// public service, without its `http/1.1` ALPN.
async fn public<S: Stream + 'static>(host: &'static str, stream: S) -> Result<BoxStream, Error> {
    let connector = tokio_rustls::TlsConnector::from(std::sync::Arc::new(public_config()?));
    let name =
        tokio_rustls::rustls::pki_types::ServerName::try_from(host).map_err(|_| Error::Tls)?;
    let stream = connector
        .connect(name, stream)
        .await
        .map_err(|_| Error::Tls)?;
    Ok(Box::new(stream))
}

fn public_config() -> Result<tokio_rustls::rustls::ClientConfig, Error> {
    let mut config = rhythm_sources::tls::public_config().map_err(|_| Error::Tls)?;
    config.alpn_protocols.clear();
    Ok(config)
}

/// The Sogang server through the OS TLS stack (Secure Transport, Schannel)
/// with its own certificate and host-name checks and TLS 1.2 at least.
#[cfg(any(target_os = "macos", windows))]
async fn sogang<S: Stream + 'static>(host: &'static str, stream: S) -> Result<BoxStream, Error> {
    use tokio_native_tls::native_tls;
    let connector = native_tls::TlsConnector::builder()
        .min_protocol_version(Some(native_tls::Protocol::Tlsv12))
        .build()
        .map_err(|_| Error::Tls)?;
    let stream = tokio_native_tls::TlsConnector::from(connector)
        .connect(host, stream)
        .await
        .map_err(|_| Error::Tls)?;
    Ok(Box::new(stream))
}

/// The Sogang server on Linux. It offers only TLS 1.2 with
/// DHE-RSA-AES256-GCM-SHA384 over a 1024-bit group, which OpenSSL refuses at
/// its default security level 2 (`dh key too small`). This connection, and
/// no other, lowers the level to 1 and pins TLS 1.2 and that one suite; peer
/// verification against the system roots, the host-name check and SNI stay
/// on (the maintainer's working stunnel settings, #586).
#[cfg(target_os = "linux")]
async fn sogang<S: Stream + 'static>(host: &'static str, stream: S) -> Result<BoxStream, Error> {
    let ssl = sogang_builder()
        .and_then(|builder| builder.build().configure())
        .and_then(|configuration| configuration.into_ssl(host))
        .map_err(|_| Error::Tls)?;
    let mut stream = tokio_openssl::SslStream::new(ssl, stream).map_err(|_| Error::Tls)?;
    std::pin::Pin::new(&mut stream)
        .connect()
        .await
        .map_err(|_| Error::Tls)?;
    Ok(Box::new(stream))
}

/// CA bundles of common distributions. The AppImage carries the OpenSSL of
/// its build system, whose compiled-in `OPENSSLDIR` (Ubuntu's `/usr/lib/ssl`)
/// another distribution may not have, so the default verify paths can be
/// empty there; the system's own bundle is loaded as well. It adds no root
/// the system does not already trust.
#[cfg(target_os = "linux")]
const SYSTEM_BUNDLES: [&str; 4] = [
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/pki/tls/certs/ca-bundle.crt",
    "/etc/ssl/ca-bundle.pem",
    "/etc/ssl/cert.pem",
];

#[cfg(target_os = "linux")]
const SOGANG_CIPHER: &str = "DHE-RSA-AES256-GCM-SHA384";

#[cfg(target_os = "linux")]
fn sogang_builder() -> Result<openssl::ssl::SslConnectorBuilder, openssl::error::ErrorStack> {
    use openssl::ssl::{SslConnector, SslMethod, SslVerifyMode, SslVersion};
    // The builder starts with peer verification and the default verify paths.
    let mut builder = SslConnector::builder(SslMethod::tls_client())?;
    builder.set_min_proto_version(Some(SslVersion::TLS1_2))?;
    builder.set_max_proto_version(Some(SslVersion::TLS1_2))?;
    builder.set_security_level(1);
    builder.set_cipher_list(SOGANG_CIPHER)?;
    builder.set_verify(SslVerifyMode::PEER);
    builder.set_default_verify_paths()?;
    if let Some(bundle) = SYSTEM_BUNDLES
        .iter()
        .find(|path| std::path::Path::new(path).is_file())
    {
        builder.set_ca_file(bundle)?;
    }
    Ok(builder)
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
async fn sogang<S: Stream + 'static>(_host: &'static str, _stream: S) -> Result<BoxStream, Error> {
    Err(Error::Tls)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::presets::{find, PRESETS};
    use rhythm_sources::test_support::{client_hello_from, rustls_ring_suites};

    #[tokio::test]
    async fn public_presets_send_the_rustls_ring_hello_without_alpn() {
        for preset in PRESETS.iter().filter(|preset| preset.tls == Tls::Public) {
            let hello = client_hello_from(|address| async move {
                let tcp = TcpStream::connect(address).await.unwrap();
                let _ = handshake(preset, tcp).await;
            })
            .await;
            assert_eq!(hello.cipher_suites, rustls_ring_suites(), "{}", preset.id);
            assert!(hello.alpn.is_empty(), "{}: {hello:?}", preset.id);
            assert_eq!(hello.server_name.as_deref(), Some(preset.host));
        }
    }

    /// The narrowed OpenSSL settings belong to the Sogang preset alone.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn only_sogang_uses_the_narrowed_openssl_connection() {
        let sogang = find("sogang").unwrap();
        let hello = client_hello_from(|address| async move {
            let tcp = TcpStream::connect(address).await.unwrap();
            let _ = handshake(sogang, tcp).await;
        })
        .await;
        // DHE-RSA-AES256-GCM-SHA384 alone, apart from the renegotiation
        // SCSV that some OpenSSL versions add.
        let suites: Vec<u16> = hello
            .cipher_suites
            .iter()
            .copied()
            .filter(|suite| *suite != 0x00ff)
            .collect();
        assert_eq!(suites, [0x009f], "{hello:?}");
        assert!(hello.alpn.is_empty());
        assert_eq!(hello.server_name.as_deref(), Some("mail.sogang.ac.kr"));
        assert!(PRESETS
            .iter()
            .filter(|preset| preset.tls == Tls::Sogang)
            .all(|preset| preset.id == "sogang"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_sogang_context_pins_tls_1_2_level_1_and_verifies_the_peer() {
        use openssl::ssl::{SslVerifyMode, SslVersion};
        let mut builder = sogang_builder().unwrap();
        assert_eq!(builder.min_proto_version(), Some(SslVersion::TLS1_2));
        assert_eq!(builder.max_proto_version(), Some(SslVersion::TLS1_2));
        let connector = builder.build();
        let context = connector.context();
        assert_eq!(context.security_level(), 1);
        assert_eq!(context.verify_mode(), SslVerifyMode::PEER);
        // The connection checks the host name and sends SNI by default.
        let ssl = connector
            .configure()
            .unwrap()
            .into_ssl("mail.sogang.ac.kr")
            .unwrap();
        assert_eq!(
            ssl.servername(openssl::ssl::NameType::HOST_NAME),
            Some("mail.sogang.ac.kr")
        );
        assert_eq!(ssl.verify_mode(), SslVerifyMode::PEER);
    }

    #[tokio::test(start_paused = true)]
    async fn an_address_that_never_answers_leaves_time_for_the_next() {
        use std::sync::Mutex;
        let blackholed: SocketAddr = "[2001:db8::1]:993".parse().unwrap();
        let working: SocketAddr = "192.0.2.1:993".parse().unwrap();
        let tried = Mutex::new(Vec::new());
        let started = tokio::time::Instant::now();
        let connected = first_answering(&[blackholed, working], |address| {
            tried.lock().unwrap().push(address);
            async move {
                if address == blackholed {
                    std::future::pending::<()>().await;
                }
                Ok(address)
            }
        })
        .await;
        assert_eq!(connected, Ok(working));
        assert_eq!(*tried.lock().unwrap(), [blackholed, working]);
        // Half the budget each for two addresses.
        assert_eq!(started.elapsed(), CONNECT_TIMEOUT / 2);

        // Many addresses still get at least three seconds each.
        let started = tokio::time::Instant::now();
        let refused = first_answering(&[blackholed; 10], |_| async {
            std::future::pending::<std::io::Result<()>>().await
        })
        .await;
        assert_eq!(refused, Err(Error::Connection));
        assert_eq!(started.elapsed(), MIN_ATTEMPT * 10);
        // A refused address moves on at once.
        let started = tokio::time::Instant::now();
        let refused = first_answering(&[working], |_| async {
            Err::<(), _>(std::io::Error::from(std::io::ErrorKind::ConnectionRefused))
        })
        .await;
        assert_eq!(refused, Err(Error::Connection));
        assert_eq!(started.elapsed(), Duration::ZERO);
    }

    /// Connects to the preset's server through the app's own [`connect`],
    /// reads the IMAP greeting line within [`COMMAND_TIMEOUT`] and closes.
    /// It sends no IMAP command and no credentials: a live check of the
    /// per-platform TLS path only.
    async fn live_greeting(id: &str) {
        use crate::mail::COMMAND_TIMEOUT;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let preset = find(id).unwrap();
        let started = std::time::Instant::now();
        let mut stream = connect(preset).await.unwrap();
        let connected = started.elapsed();
        let mut line = Vec::new();
        let mut byte = [0u8; 1];
        timeout(COMMAND_TIMEOUT, async {
            while !line.ends_with(b"\r\n") && line.len() < 4096 {
                if stream.read(&mut byte).await.unwrap() == 0 {
                    break;
                }
                line.push(byte[0]);
            }
        })
        .await
        .expect("greeting within the command timeout");
        let _ = stream.shutdown().await;
        let greeting = String::from_utf8_lossy(&line);
        println!(
            "{id} ({}:{}): connect + TLS {connected:?}, greeting after {:?}: {}",
            preset.host,
            preset.port,
            started.elapsed(),
            greeting.trim_end()
        );
        assert!(greeting.starts_with("* OK"), "{greeting:?}");
    }

    #[tokio::test]
    #[ignore = "bounded live check; reaches mail.sogang.ac.kr:293, greeting only"]
    async fn live_sogang_tls_greeting() {
        live_greeting("sogang").await;
    }

    #[tokio::test]
    #[ignore = "bounded live check; reaches imap.naver.com:993, greeting only"]
    async fn live_naver_tls_greeting() {
        live_greeting("naver").await;
    }

    #[tokio::test]
    #[ignore = "bounded live check; reaches imap.daum.net:993, greeting only"]
    async fn live_daum_tls_greeting() {
        live_greeting("daum").await;
    }

    #[tokio::test]
    #[ignore = "bounded live check; reaches imap.gmail.com:993, greeting only"]
    async fn live_gmail_tls_greeting() {
        live_greeting("gmail").await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_server_times_out_the_handshake() {
        let (client, _server) = tokio::io::duplex(1024);
        let started = tokio::time::Instant::now();
        let result = handshake(find("gmail").unwrap(), client).await;
        assert_eq!(result.err(), Some(Error::Timeout));
        assert!(started.elapsed() >= HANDSHAKE_TIMEOUT);
    }
}
