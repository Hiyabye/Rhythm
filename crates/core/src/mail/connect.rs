//! TCP to a preset's exact host and port, then TLS from the first byte.
//! Every step is bounded; certificate and host-name checks always stay on.
use super::{
    presets::{Preset, Tls},
    BoxStream, Error, Stream, CONNECT_TIMEOUT, HANDSHAKE_TIMEOUT,
};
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
    let addresses = lookup_host((preset.host, preset.port))
        .await
        .map_err(|_| Error::Connection)?;
    for address in addresses.filter(|address| rhythm_sources::policy::public_ip(address.ip())) {
        if let Ok(stream) = TcpStream::connect(address).await {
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
/// its build system, whose compiled-in certificate folder another
/// distribution may not have, so the system bundle is loaded as well.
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
    async fn a_silent_server_times_out_the_handshake() {
        let (client, _server) = tokio::io::duplex(1024);
        let started = tokio::time::Instant::now();
        let result = handshake(find("gmail").unwrap(), client).await;
        assert_eq!(result.err(), Some(Error::Timeout));
        assert!(started.elapsed() >= HANDSHAKE_TIMEOUT);
    }
}
