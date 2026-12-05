//! Per-hop HTTPS policy for the fixed GitHub release endpoint.

use super::{ensure_not_cancelled, manifest::Package, Error, Progress};
use crate::{
    app::BoxFuture,
    job::{self, CancelToken},
};
use reqwest::{header, StatusCode};
use rhythm_sources::transport::public_ip;
use std::{net::SocketAddr, time::Duration};
use tokio::time::Instant;
use url::Url;

const ENDPOINT: &str = "https://github.com/Hiyabye/Rhythm/releases/latest/download/latest.json";
const RELEASES: &str = "/Hiyabye/Rhythm/releases/";
const PACKAGE_PATH: &str = "/Hiyabye/Rhythm/releases/download/";
const URL_LIMIT: usize = 16 * 1024;
const MAX_REDIRECTS: usize = 5;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const READ_TIMEOUT: Duration = Duration::from_secs(45);
const CANCEL_POLL: Duration = Duration::from_millis(50);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

pub(super) enum Request<'a> {
    Manifest,
    Package(&'a Package),
}

impl Request<'_> {
    fn accept(&self) -> &'static str {
        match self {
            Self::Manifest => "application/json",
            Self::Package(_) => "application/octet-stream",
        }
    }
}

/// One GET to a validated URL. Redirects, body limits and progress are managed
/// above the transport, so the same policies apply to scripted responses.
pub(crate) trait Transport: Send + Sync {
    fn endpoint(&self) -> Option<&Url> {
        None
    }

    fn get<'a>(
        &'a self,
        url: &'a Url,
        accept: &'static str,
    ) -> BoxFuture<'a, Result<Response, Error>>;
}

pub(crate) enum Response {
    Redirect(String),
    Body {
        encoding: Vec<header::HeaderValue>,
        length: Option<u64>,
        body: Box<dyn Body>,
    },
}

pub(crate) trait Body: Send {
    fn chunk(&mut self) -> BoxFuture<'_, Result<Option<Chunk>, Error>>;
}

pub(crate) type Chunk = Box<dyn AsRef<[u8]> + Send>;

pub(super) struct HttpsTransport(pub(super) &'static str);

struct HttpsBody {
    response: reqwest::Response,
}

impl Body for HttpsBody {
    fn chunk(&mut self) -> BoxFuture<'_, Result<Option<Chunk>, Error>> {
        Box::pin(async {
            self.response
                .chunk()
                .await
                .map(|chunk| chunk.map(|bytes| Box::new(bytes) as Chunk))
                .map_err(|_| Error::Network)
        })
    }
}

impl Transport for HttpsTransport {
    fn get<'a>(
        &'a self,
        url: &'a Url,
        accept: &'static str,
    ) -> BoxFuture<'a, Result<Response, Error>> {
        Box::pin(async move {
            let host = url.host_str().ok_or(Error::Network)?;
            let addresses: Vec<SocketAddr> =
                tokio::time::timeout(CONNECT_TIMEOUT, tokio::net::lookup_host((host, 443)))
                    .await
                    .map_err(|_| Error::Network)?
                    .map_err(|_| Error::Network)?
                    .collect();
            if addresses.is_empty() || addresses.iter().any(|address| !public_ip(address.ip())) {
                return Err(Error::Network);
            }

            get(release_client(self.0, host, &addresses)?, url, accept).await
        })
    }
}

pub(super) struct LoopbackTransport {
    endpoint: Url,
    user_agent: &'static str,
}

impl LoopbackTransport {
    pub(super) fn new(
        identifier: &str,
        endpoint: &str,
        user_agent: &'static str,
    ) -> Result<Self, String> {
        let endpoint = validation_endpoint(identifier, endpoint)
            .ok_or("이 빌드의 검증용 업데이트 주소가 올바르지 않습니다.")?;
        Ok(Self {
            endpoint,
            user_agent,
        })
    }
}

impl Transport for LoopbackTransport {
    fn endpoint(&self) -> Option<&Url> {
        Some(&self.endpoint)
    }

    fn get<'a>(
        &'a self,
        url: &'a Url,
        accept: &'static str,
    ) -> BoxFuture<'a, Result<Response, Error>> {
        Box::pin(async move {
            if url.origin() != self.endpoint.origin() {
                return Err(Error::Network);
            }
            get(client(self.user_agent)?, url, accept).await
        })
    }
}

/// The GitHub release client, bound to the public `addresses` just checked for
/// `host`.
pub(super) fn release_client(
    user_agent: &'static str,
    host: &str,
    addresses: &[SocketAddr],
) -> Result<reqwest::ClientBuilder, Error> {
    Ok(client(user_agent)?
        .https_only(true)
        .resolve_to_addrs(host, addresses))
}

/// Disabling decoding explicitly also covers reqwest features unified by a
/// shell.
pub(super) fn client(user_agent: &'static str) -> Result<reqwest::ClientBuilder, Error> {
    let tls = rhythm_sources::tls::public_config().map_err(|_| Error::Network)?;
    Ok(reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .no_gzip()
        .no_brotli()
        .no_zstd()
        .no_deflate()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .user_agent(user_agent))
}

async fn get(
    builder: reqwest::ClientBuilder,
    url: &Url,
    accept: &'static str,
) -> Result<Response, Error> {
    let client = builder.build().map_err(|_| Error::Network)?;
    let response = client
        .get(url.clone())
        .header(header::ACCEPT, accept)
        .header(header::ACCEPT_ENCODING, "identity")
        .send()
        .await
        .map_err(|_| Error::Network)?;
    match response.status() {
        StatusCode::MOVED_PERMANENTLY
        | StatusCode::FOUND
        | StatusCode::SEE_OTHER
        | StatusCode::TEMPORARY_REDIRECT
        | StatusCode::PERMANENT_REDIRECT => {
            let location = response
                .headers()
                .get(header::LOCATION)
                .and_then(|location| location.to_str().ok())
                .ok_or(Error::Network)?;
            Ok(Response::Redirect(location.to_owned()))
        }
        StatusCode::OK => {
            let length = response
                .headers()
                .get(header::CONTENT_LENGTH)
                .map(|value| {
                    value
                        .to_str()
                        .ok()
                        .and_then(|text| text.parse().ok())
                        .ok_or(Error::Network)
                })
                .transpose()?
                .or_else(|| response.content_length());
            Ok(Response::Body {
                encoding: response
                    .headers()
                    .get_all(header::CONTENT_ENCODING)
                    .iter()
                    .cloned()
                    .collect(),
                length,
                body: Box::new(HttpsBody { response }),
            })
        }
        _ => Err(Error::Network),
    }
}

pub(super) async fn fetch(
    transport: &dyn Transport,
    request: Request<'_>,
    limit: u64,
    cancel: &CancelToken,
    progress: impl FnMut(Progress) + Send,
) -> Result<Vec<u8>, Error> {
    tokio::select! {
        biased;
        _ = job::cancelled(cancel.flag(), CANCEL_POLL) => Err(Error::Cancelled),
        result = fetch_inner(transport, request, limit, cancel, progress) => result,
    }
}

async fn fetch_inner(
    transport: &dyn Transport,
    request: Request<'_>,
    limit: u64,
    cancel: &CancelToken,
    progress: impl FnMut(Progress) + Send,
) -> Result<Vec<u8>, Error> {
    let mut url = match &request {
        Request::Manifest => transport
            .endpoint()
            .cloned()
            .unwrap_or_else(|| Url::parse(ENDPOINT).expect("the updater endpoint is valid")),
        Request::Package(package) => package.url.clone(),
    };
    for hops in 0..=MAX_REDIRECTS {
        ensure_not_cancelled(cancel)?;
        match transport.get(&url, request.accept()).await? {
            Response::Redirect(location)
                if transport.endpoint().is_none() && hops < MAX_REDIRECTS =>
            {
                url = redirect_url(&url, &location)?;
            }
            Response::Redirect(_) => return Err(Error::Network),
            Response::Body {
                encoding,
                length,
                body,
            } => {
                if encoding
                    .iter()
                    .any(|value| !value.as_bytes().eq_ignore_ascii_case(b"identity"))
                {
                    return Err(Error::Network);
                }
                return read_body(body, length, limit, cancel, progress).await;
            }
        }
    }
    unreachable!("a response at the hop limit either returns a body or an error")
}

async fn read_body(
    mut body: Box<dyn Body>,
    total: Option<u64>,
    limit: u64,
    cancel: &CancelToken,
    mut progress: impl FnMut(Progress) + Send,
) -> Result<Vec<u8>, Error> {
    if total.is_some_and(|length| length > limit) {
        return Err(Error::TooLarge);
    }
    let mut bytes = Vec::new();
    let mut last_bytes = 0;
    let mut last_report = Instant::now();
    let step = total.map(|length| length.div_ceil(100));
    progress(Progress::Downloading {
        downloaded: 0,
        total,
    });
    loop {
        ensure_not_cancelled(cancel)?;
        let Some(chunk) = body.chunk().await? else {
            break;
        };
        let chunk = chunk.as_ref().as_ref();
        let downloaded = bytes.len() as u64 + chunk.len() as u64;
        if downloaded > limit {
            return Err(Error::TooLarge);
        }
        bytes.extend_from_slice(chunk);
        if downloaded > last_bytes
            && (last_report.elapsed() >= PROGRESS_INTERVAL
                || step.is_some_and(|step| downloaded - last_bytes >= step))
        {
            progress(Progress::Downloading { downloaded, total });
            last_bytes = downloaded;
            last_report = Instant::now();
        }
    }
    ensure_not_cancelled(cancel)?;
    if total.is_some_and(|length| length != bytes.len() as u64) {
        return Err(Error::Network);
    }
    Ok(bytes)
}

fn validation_endpoint(identifier: &str, text: &str) -> Option<Url> {
    // Case and trailing dots/spaces may alias the same profile on Windows.
    if identifier
        .trim_end_matches(['.', ' '])
        .eq_ignore_ascii_case(crate::paths::IDENTIFIER)
    {
        return None;
    }
    parse_loopback(text).map(|(url, _)| url)
}

fn parse_loopback(text: &str) -> Option<(Url, &str)> {
    // Check spelling before URL normalization can erase userinfo or path components.
    let (port, path) = text.strip_prefix("http://127.0.0.1:")?.split_once('/')?;
    if !port.bytes().all(|byte| byte.is_ascii_digit())
        || port.parse::<u16>().ok()? == 0
        || !safe_text_with_scheme(text, "http")
        || text.contains(['?', '#'])
    {
        return None;
    }
    path.split('/')
        .try_for_each(|segment| decode_segment(segment).map(drop))?;
    Some((Url::parse(text).ok()?, path))
}

pub(super) fn loopback_package_url(text: &str, endpoint: &Url) -> Result<(Url, String), Error> {
    let (url, path) = parse_loopback(text).ok_or(Error::InvalidManifest)?;
    if url.origin() != endpoint.origin() {
        return Err(Error::InvalidManifest);
    }
    let name = decode_segment(path.rsplit('/').next().unwrap_or_default())
        .ok_or(Error::InvalidManifest)?;
    Ok((url, name))
}

pub(super) fn package_url(text: &str) -> Result<(Url, String), Error> {
    let parsed = safe_text(text)
        .then(|| Url::parse(text).ok())
        .flatten()
        .filter(|url| plain_https(url) && url.host_str() == Some("github.com"))
        .filter(|url| url.query().is_none())
        .ok_or(Error::InvalidManifest)?;
    let (_, relative) = text
        .split_once("://")
        .and_then(|(_, authority_and_path)| authority_and_path.split_once('/'))
        .ok_or(Error::InvalidManifest)?;
    let (tag, file) = relative
        .strip_prefix(PACKAGE_PATH.trim_start_matches('/'))
        .and_then(|path| path.split_once('/'))
        .ok_or(Error::InvalidManifest)?;
    decode_segment(tag).ok_or(Error::InvalidManifest)?;
    let name = decode_segment(file).ok_or(Error::InvalidManifest)?;
    Ok((parsed, name))
}

fn redirect_url(base: &Url, location: &str) -> Result<Url, Error> {
    let url = safe_text(location)
        .then(|| base.join(location).ok())
        .flatten()
        .filter(plain_https)
        .ok_or(Error::Network)?;
    match url.host_str() {
        Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com") => Ok(url),
        Some("github.com")
            if url.path().strip_prefix(RELEASES).is_some_and(|path| {
                path.split('/')
                    .all(|segment| decode_segment(segment).is_some())
            }) =>
        {
            Ok(url)
        }
        _ => Err(Error::Network),
    }
}

fn plain_https(url: &Url) -> bool {
    url.as_str().len() <= URL_LIMIT
        && url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
}

fn safe_text(text: &str) -> bool {
    safe_text_with_scheme(text, "https")
}

fn safe_text_with_scheme(text: &str, allowed_scheme: &str) -> bool {
    // URL normalization can erase an empty userinfo or rewrite backslashes.
    if text.is_empty()
        || text.len() > URL_LIMIT
        || text != text.trim()
        || text.contains('\\')
        || text.bytes().any(|byte| byte.is_ascii_control())
    {
        return false;
    }
    let first_segment = text.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = if first_segment.contains(':') {
        let Some((scheme, tail)) = text.split_once("://") else {
            return false;
        };
        if !scheme.eq_ignore_ascii_case(allowed_scheme) {
            return false;
        }
        Some(tail)
    } else {
        text.strip_prefix("//")
    };
    authority.is_none_or(|tail| {
        let host = tail.split(['/', '?', '#']).next().unwrap_or_default();
        !host.is_empty() && !host.contains('@')
    })
}

fn decode_segment(text: &str) -> Option<String> {
    let mut bytes = text.bytes();
    let mut decoded = Vec::with_capacity(text.len());
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let high = (bytes.next()? as char).to_digit(16)?;
            let low = (bytes.next()? as char).to_digit(16)?;
            decoded.push((high * 16 + low) as u8);
        } else {
            decoded.push(byte);
        }
    }
    let segment = String::from_utf8(decoded).ok()?;
    if segment.is_empty()
        || matches!(segment.as_str(), "." | "..")
        || segment.contains(['/', '\\'])
        || segment.chars().any(char::is_control)
    {
        return None;
    }
    Some(segment)
}
