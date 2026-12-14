//! Test helpers for the app's and the collector's tests (feature
//! `test-support`, enabled only as a dev-dependency): a loopback probe that
//! captures the TLS ClientHello a real reqwest client sends, so a test can
//! prove which TLS backend and configuration the client uses.
use std::{net::SocketAddr, time::Duration};
use tokio::net::{TcpListener, TcpStream};

/// The host name every probed request goes to; it resolves only to the probe.
pub const PROBE_HOST: &str = "tls-probe.invalid";
const WAIT: Duration = Duration::from_secs(5);
/// TLS_EMPTY_RENEGOTIATION_INFO_SCSV, which rustls appends whenever TLS 1.2 is
/// enabled (`rustls::client::hs`).
const RENEGOTIATION_INFO_SCSV: u16 = 0x00ff;

/// What the client offered in its ClientHello.
#[derive(Debug)]
pub struct ClientHello {
    pub cipher_suites: Vec<u16>,
    /// ALPN protocol names (extension 16), empty when the extension is absent.
    pub alpn: Vec<String>,
    /// The SNI host name (extension 0), if any.
    pub server_name: Option<String>,
}

impl ClientHello {
    /// A rustls client on the ring provider with TLS 1.3 and 1.2 that offers
    /// exactly `alpn`.
    #[track_caller]
    pub fn assert_rustls_ring(&self, alpn: &[&str]) {
        assert_eq!(
            self.cipher_suites,
            rustls_ring_suites(),
            "not the rustls ring cipher suites: {self:?}"
        );
        assert_eq!(self.alpn, alpn, "unexpected ALPN: {self:?}");
        assert_eq!(self.server_name.as_deref(), Some(PROBE_HOST), "{self:?}");
    }

    /// An operating-system TLS client (not rustls) that offers no ALPN.
    #[track_caller]
    pub fn assert_native_without_alpn(&self) {
        let rustls = rustls_ring_suites();
        assert!(
            self.cipher_suites
                .iter()
                .any(|suite| !rustls.contains(suite)),
            "only rustls cipher suites, not native TLS: {self:?}"
        );
        assert!(self.alpn.is_empty(), "unexpected ALPN: {self:?}");
        assert_eq!(self.server_name.as_deref(), Some(PROBE_HOST), "{self:?}");
    }
}

/// The cipher suites a rustls client on the ring provider with TLS 1.3 and 1.2
/// offers, in order: the provider's suites, then the renegotiation SCSV.
pub fn rustls_ring_suites() -> Vec<u16> {
    let mut suites: Vec<u16> = rustls::crypto::ring::default_provider()
        .cipher_suites
        .iter()
        .map(|suite| u16::from(suite.suite()))
        .collect();
    suites.push(RENEGOTIATION_INFO_SCSV);
    suites
}

/// Sends one GET with a client built from `builder` to a loopback listener and
/// returns its ClientHello. Only the probe host's address and `no_proxy` are
/// added; neither changes the TLS backend or its configuration. The handshake
/// is never answered, so the request itself fails, which is ignored.
pub async fn client_hello(builder: reqwest::ClientBuilder) -> ClientHello {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind the loopback probe");
    let address = listener.local_addr().expect("probe address");
    let client = builder
        .resolve_to_addrs(PROBE_HOST, &[address])
        .no_proxy()
        .build()
        .expect("build the client under test");
    let url = format!("https://{PROBE_HOST}:{}/", address.port());
    let request = tokio::time::timeout(WAIT, client.get(url).send());
    let (_, record) = tokio::join!(request, first_record(&listener, address));
    parse(&record)
}

/// Runs `connect` against a loopback listener and returns the ClientHello it
/// sends, for a TLS client that is not reqwest (the mail connections). The
/// handshake is never answered, so `connect` should ignore its own failure.
pub async fn client_hello_from<F: std::future::Future<Output = ()>>(
    connect: impl FnOnce(SocketAddr) -> F,
) -> ClientHello {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind the loopback probe");
    let address = listener.local_addr().expect("probe address");
    let client = tokio::time::timeout(WAIT, connect(address));
    let (_, record) = tokio::join!(client, first_record(&listener, address));
    parse(&record)
}

/// Accepts one connection and reads its first TLS record, header included.
async fn first_record(listener: &TcpListener, address: SocketAddr) -> Vec<u8> {
    let (stream, _) = tokio::time::timeout(WAIT, listener.accept())
        .await
        .unwrap_or_else(|_| panic!("no connection reached the probe at {address}"))
        .expect("accept the probe connection");
    let mut record = vec![0; 5];
    read_exact(&stream, &mut record).await;
    let length = usize::from(u16::from_be_bytes([record[3], record[4]]));
    record.resize(5 + length, 0);
    read_exact(&stream, &mut record[5..]).await;
    // Dropping the stream ends the handshake; the client reports an error.
    record
}

async fn read_exact(stream: &TcpStream, buffer: &mut [u8]) {
    let mut filled = 0;
    while filled < buffer.len() {
        tokio::time::timeout(WAIT, stream.readable())
            .await
            .expect("the client stopped sending its ClientHello")
            .expect("wait for the ClientHello");
        match stream.try_read(&mut buffer[filled..]) {
            Ok(0) => panic!("the client closed the connection mid-ClientHello"),
            Ok(read) => filled += read,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(error) => panic!("read the ClientHello: {error}"),
        }
    }
}

/// A bounds-checked reader over the record; malformed input panics.
struct Reader<'a> {
    bytes: &'a [u8],
    what: &'static str,
}

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> &'a [u8] {
        assert!(
            length <= self.bytes.len(),
            "malformed ClientHello: {} needs {length} bytes, {} left",
            self.what,
            self.bytes.len()
        );
        let (head, rest) = self.bytes.split_at(length);
        self.bytes = rest;
        head
    }
    fn u8(&mut self) -> usize {
        usize::from(self.take(1)[0])
    }
    fn u16(&mut self) -> u16 {
        let bytes = self.take(2);
        u16::from_be_bytes([bytes[0], bytes[1]])
    }
    fn u24(&mut self) -> usize {
        let bytes = self.take(3);
        (usize::from(bytes[0]) << 16) | (usize::from(bytes[1]) << 8) | usize::from(bytes[2])
    }
    fn nested(&mut self, length: usize, what: &'static str) -> Reader<'a> {
        Reader {
            bytes: self.take(length),
            what,
        }
    }
    fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}

fn parse(record: &[u8]) -> ClientHello {
    let mut record = Reader {
        bytes: record,
        what: "record",
    };
    assert_eq!(
        record.u8(),
        22,
        "the first record is not a TLS handshake record"
    );
    record.take(2); // record version
    let length = usize::from(record.u16());
    let mut handshake = record.nested(length, "handshake");
    assert_eq!(
        handshake.u8(),
        1,
        "the first handshake is not a ClientHello"
    );
    let length = handshake.u24();
    let mut hello = handshake.nested(length, "ClientHello");
    hello.take(2 + 32); // legacy version and random
    let length = hello.u8();
    hello.take(length); // session id
    let length = usize::from(hello.u16());
    let mut suites = hello.nested(length, "cipher suites");
    let mut cipher_suites = Vec::new();
    while !suites.is_empty() {
        cipher_suites.push(suites.u16());
    }
    let length = hello.u8();
    hello.take(length); // compression methods
    let mut alpn = Vec::new();
    let mut server_name = None;
    if !hello.is_empty() {
        let length = usize::from(hello.u16());
        let mut extensions = hello.nested(length, "extensions");
        while !extensions.is_empty() {
            let kind = extensions.u16();
            let length = usize::from(extensions.u16());
            let mut data = extensions.nested(length, "extension");
            match kind {
                0 => {
                    let length = usize::from(data.u16());
                    let mut names = data.nested(length, "server names");
                    while !names.is_empty() {
                        let name_type = names.u8();
                        let length = usize::from(names.u16());
                        let name = names.take(length);
                        if name_type == 0 {
                            server_name = Some(
                                String::from_utf8(name.to_vec())
                                    .expect("malformed ClientHello: SNI is not UTF-8"),
                            );
                        }
                    }
                }
                16 => {
                    let length = usize::from(data.u16());
                    let mut protocols = data.nested(length, "ALPN");
                    while !protocols.is_empty() {
                        let length = protocols.u8();
                        alpn.push(String::from_utf8_lossy(protocols.take(length)).into_owned());
                    }
                }
                _ => {}
            }
        }
    }
    ClientHello {
        cipher_suites,
        alpn,
        server_name,
    }
}
