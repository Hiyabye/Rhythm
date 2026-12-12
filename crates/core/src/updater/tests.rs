use super::{
    manifest::{is_newer, parse_version},
    transport::{self, Body, Chunk, Request, Response, Transport},
    *,
};
use crate::app::BoxFuture;
use reqwest::header::HeaderValue;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    future,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::sync::Notify;
use url::Url;

pub(crate) const KEY: &str =
    include_str!("../../../../tests/fixtures/updater-signing/disposable.key.pub");
const SIGNATURE: &str = include_str!("../../../../tests/fixtures/updater-signing/payload.txt.sig");
const MACOS_SIGNATURE: &str =
    include_str!("../../../../tests/fixtures/updater-signing/payload-macos.sig");
const WINDOWS_SIGNATURE: &str =
    include_str!("../../../../tests/fixtures/updater-signing/payload-windows.sig");
const LINUX_SIGNATURE: &str =
    include_str!("../../../../tests/fixtures/updater-signing/payload-linux.sig");
pub(crate) const MACOS_FILE: &str = "Rhythm.app.tar.gz";
pub(crate) const WINDOWS_FILE: &str = "Rhythm GPUI_9.9.9_x64-setup.exe";
pub(crate) const LINUX_FILE: &str = "Rhythm GPUI_9.9.9_x86_64.AppImage";
pub(crate) const PAYLOAD: &[u8] =
    include_bytes!("../../../../tests/fixtures/updater-signing/payload.txt");
const PACKAGE_URL: &str = "https://github.com/Hiyabye/Rhythm/releases/download/v9.9.9/payload.txt";
pub(crate) const SUPPORTED: bool = cfg!(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(target_os = "windows", target_arch = "x86_64"),
    all(target_os = "linux", target_arch = "x86_64"),
));

#[tokio::test]
async fn release_and_loopback_clients_offer_rustls_ring_with_http1_alpn() {
    use super::transport::{client, release_client};
    use rhythm_sources::test_support::client_hello;
    let addresses = [std::net::SocketAddr::from(([203, 0, 113, 1], 443))];
    for builder in [
        release_client("Rhythm-test", "github.com", &addresses),
        client("Rhythm-test"),
    ] {
        client_hello(builder.unwrap())
            .await
            .assert_rustls_ring(&["http/1.1"]);
    }
}

#[tokio::test]
async fn loopback_transport_keeps_origin_redirects_and_sizes_bounded() {
    use super::transport::{loopback_package_url, LoopbackTransport};
    let endpoint = "http://127.0.0.1:4117/latest.json";
    let transport = LoopbackTransport::new("validation", endpoint, "Rhythm/test").unwrap();
    let url = transport.endpoint().unwrap();
    assert_eq!(url.as_str(), endpoint);
    let file = "http://127.0.0.1:4117/packages/Rhythm%20Validation.app.tar.gz";
    assert_eq!(
        loopback_package_url(file, url).unwrap().1,
        "Rhythm Validation.app.tar.gz"
    );
    for bad in [
        "http://127.0.0.1:4118/file",
        "http://127.0.0.2:4117/file",
        "https://127.0.0.1:4117/file",
        "http://127.0.0.1:4117/packages/a%2Fb",
        "http://127.0.0.1:4117/packages/file?x",
    ] {
        assert_eq!(
            loopback_package_url(bad, url),
            Err(Error::InvalidManifest),
            "{bad}"
        );
    }
    struct LocalScript(Url, Script);
    impl Transport for LocalScript {
        fn endpoint(&self) -> Option<&Url> {
            Some(&self.0)
        }
        fn get<'a>(
            &'a self,
            url: &'a Url,
            accept: &'static str,
        ) -> BoxFuture<'a, Result<Response, Error>> {
            self.1.get(url, accept)
        }
    }
    let script = LocalScript(url.clone(), Script::default());
    // This redirect would be accepted by the production policy.
    script.1.push(Ok(Response::Redirect(PACKAGE_URL.into())));
    script.1.push(Ok(response(b"ok")));
    let cancel = CancelToken::default();
    assert_eq!(
        transport::fetch(&script, Request::Manifest, 3, &cancel, |_| {}).await,
        Err(Error::Network)
    );
    assert_eq!(
        script.1.requests(),
        [(endpoint.to_string(), "application/json")]
    );
    let script = LocalScript(url.clone(), Script::default());
    script.1.push(Ok(Response::Body {
        encoding: Vec::new(),
        length: Some(4),
        body: Box::new(Chunks::new([b"x".to_vec()])),
    }));
    assert_eq!(
        transport::fetch(&script, Request::Manifest, 3, &cancel, |_| {}).await,
        Err(Error::TooLarge)
    );
    script.1.push(Ok(Response::Body {
        encoding: Vec::new(),
        length: None,
        body: Box::new(Chunks::new([b"four".to_vec()])),
    }));
    assert_eq!(
        transport::fetch(&script, Request::Manifest, 3, &cancel, |_| {}).await,
        Err(Error::TooLarge)
    );
}

#[derive(Clone, Default)]
pub(crate) struct Script(Arc<ScriptState>);

#[derive(Default)]
struct ScriptState {
    requests: Mutex<Vec<(String, &'static str)>>,
    replies: Mutex<VecDeque<Result<Response, Error>>>,
}

impl Script {
    pub(crate) fn push(&self, response: Result<Response, Error>) {
        self.0.replies.lock().unwrap().push_back(response);
    }

    pub(crate) fn requests(&self) -> Vec<(String, &'static str)> {
        self.0.requests.lock().unwrap().clone()
    }

    pub(crate) fn manifest(&self, version: &str) {
        self.push(Ok(response(manifest(version).to_string().into_bytes())));
    }
}

impl Transport for Script {
    fn get<'a>(
        &'a self,
        url: &'a Url,
        accept: &'static str,
    ) -> BoxFuture<'a, Result<Response, Error>> {
        Box::pin(async move {
            self.0
                .requests
                .lock()
                .unwrap()
                .push((url.to_string(), accept));
            self.0
                .replies
                .lock()
                .unwrap()
                .pop_front()
                .expect("scripted request")
        })
    }
}

pub(crate) fn response(bytes: impl Into<Vec<u8>>) -> Response {
    let bytes = bytes.into();
    Response::Body {
        encoding: Vec::new(),
        length: Some(bytes.len() as u64),
        body: Box::new(Chunks::new([bytes])),
    }
}

pub(crate) fn pending_body(entered: Arc<Notify>) -> Response {
    stall_after(entered, None)
}

fn stall_after(entered: Arc<Notify>, first: Option<&'static [u8]>) -> Response {
    struct Pending {
        entered: Arc<Notify>,
        first: Option<&'static [u8]>,
    }
    impl Body for Pending {
        fn chunk(&mut self) -> BoxFuture<'_, Result<Option<Chunk>, Error>> {
            if let Some(bytes) = self.first.take() {
                return Box::pin(async move { Ok(Some(Box::new(bytes) as Chunk)) });
            }
            self.entered.notify_one();
            Box::pin(future::pending())
        }
    }

    Response::Body {
        encoding: Vec::new(),
        length: None,
        body: Box::new(Pending { entered, first }),
    }
}

struct Chunks {
    chunks: VecDeque<Vec<u8>>,
    reads: Arc<AtomicUsize>,
    delay: Duration,
}

impl Chunks {
    fn new(chunks: impl IntoIterator<Item = Vec<u8>>) -> Self {
        Self {
            chunks: chunks.into_iter().collect(),
            reads: Arc::default(),
            delay: Duration::ZERO,
        }
    }
}

impl Body for Chunks {
    fn chunk(&mut self) -> BoxFuture<'_, Result<Option<Chunk>, Error>> {
        Box::pin(async {
            self.reads.fetch_add(1, Ordering::Relaxed);
            if !self.delay.is_zero() {
                tokio::time::sleep(self.delay).await;
            }
            Ok(self
                .chunks
                .pop_front()
                .map(|bytes| Box::new(bytes) as Chunk))
        })
    }
}

fn manifest(version: &str) -> Value {
    let entry = |name, signature: &str| json!({ "signature": signature.trim_end(), "url": fixture_url(name), "extra": true });
    let mac = entry(MACOS_FILE, MACOS_SIGNATURE);
    let windows = entry(WINDOWS_FILE, WINDOWS_SIGNATURE);
    let linux = entry(LINUX_FILE, LINUX_SIGNATURE);
    json!({
        "version": version,
        "pub_date": "2026-12-03T12:00:00.000Z",
        "notes": "업데이트",
        "platforms": {
            "darwin-aarch64-app": mac,
            "windows-x86_64-nsis": windows,
            "linux-x86_64-appimage": linux
        },
        "extra": { "future": true }
    })
}

fn fixture_url(name: &str) -> String {
    format!(
        "https://github.com/Hiyabye/Rhythm/releases/download/v9.9.9/{}",
        name.replace(' ', "%20")
    )
}

fn parse(value: &Value) -> Result<Manifest, Error> {
    Manifest::parse(value.to_string().as_bytes())
}

#[test]
fn tauri_cli_fixture_authenticates_bytes_version_and_file() {
    let key = decode_key(KEY).unwrap();
    let version = Version::new(9, 9, 9);
    assert_eq!(
        verify_signature(&key, PAYLOAD, SIGNATURE, &version, "payload.txt"),
        Ok(())
    );
}

#[test]
fn relabelled_minisign_signature_does_not_authenticate_the_digest_as_a_package() {
    // BLAKE2b-512 of payload.txt, computed with Node's built-in crypto.
    let digest = STANDARD
        .decode("bL3I90ePgWXa1JNCvYn1Pgqqw3cosLipP53WLUUfCpxjBm3wFb20BYC4/VlsBcLYaL6GuwJB52g8HoQkPywsOQ==")
        .unwrap();
    assert_eq!(digest.len(), 64);
    let text = decode_outer(SIGNATURE).unwrap();
    let mut lines = text.lines();
    let untrusted = lines.next().unwrap();
    let mut artifact = STANDARD.decode(lines.next().unwrap()).unwrap();
    assert_eq!(&artifact[..2], b"ED");
    artifact[..2].copy_from_slice(b"Ed");
    let text = format!(
        "{untrusted}\n{}\n{}\n{}\n",
        STANDARD.encode(artifact),
        lines.next().unwrap(),
        lines.next().unwrap()
    );
    let key = decode_key(KEY).unwrap();
    let relabelled = Signature::decode(&text).unwrap();
    assert!(key.verify(&digest, &relabelled, true).is_ok());
    assert!(key.verify(&digest, &relabelled, false).is_err());
    assert_eq!(
        verify_signature(
            &key,
            &digest,
            &STANDARD.encode(text),
            &Version::new(9, 9, 9),
            "payload.txt"
        ),
        Err(Error::Signature),
        "the updater must require a prehashed signature"
    );
}

#[test]
fn signed_package_cannot_be_staged_as_the_other_platform_kind() {
    let client = Client::new(KEY, "1.0.0", "Rhythm/test").unwrap();
    for (kind, wrong_kind, file_name, signature) in [
        (
            PackageKind::MacAppArchive,
            PackageKind::WindowsNsis,
            MACOS_FILE,
            MACOS_SIGNATURE,
        ),
        (
            PackageKind::WindowsNsis,
            PackageKind::LinuxAppImage,
            WINDOWS_FILE,
            WINDOWS_SIGNATURE,
        ),
        (
            PackageKind::LinuxAppImage,
            PackageKind::WindowsNsis,
            LINUX_FILE,
            LINUX_SIGNATURE,
        ),
    ] {
        let version = Version::new(9, 9, 9);
        let verify_as = |kind| {
            let package = Package {
                kind,
                url: Url::parse(&fixture_url(file_name)).unwrap(),
                file_name: file_name.into(),
                signature: signature.trim_end().into(),
            };
            let available = Available {
                info: UpdateInfo {
                    version: version.to_string(),
                    current_version: "1.0.0".into(),
                    date: None,
                    notes: None,
                },
                version: version.clone(),
                package,
            };
            client.verify(
                Unverified {
                    available,
                    bytes: PAYLOAD.to_vec(),
                },
                &CancelToken::new(),
            )
        };
        assert!(
            verify_as(kind).is_ok(),
            "{file_name} must stage as {kind:?}"
        );
        assert_eq!(
            verify_as(wrong_kind).err(),
            Some(Error::Signature),
            "{file_name} must never stage as {wrong_kind:?}"
        );
    }
}

#[test]
fn package_names_follow_the_release_filenames() {
    let version = Version::parse("9.9.9-rc.1+build").unwrap();
    for (kind, file_name, expected) in [
        (PackageKind::MacAppArchive, "Rhythm.app.tar.gz", true),
        (PackageKind::MacAppArchive, ".app.tar.gz", false),
        (PackageKind::MacAppArchive, "Rhythm.app.tar.gz.exe", false),
        (
            PackageKind::WindowsNsis,
            "Rhythm_9.9.9-rc.1+build_x64-setup.exe",
            true,
        ),
        (
            PackageKind::WindowsNsis,
            "Rhythm Validation_9.9.9-rc.1+build_x64-setup.exe",
            true,
        ),
        (
            PackageKind::WindowsNsis,
            "Rhythm_9.9.9-rc.1_x64-setup.exe",
            false,
        ),
        (
            PackageKind::WindowsNsis,
            "Rhythm_9.9.9-rc.1+build_arm64-setup.exe",
            false,
        ),
        (
            PackageKind::LinuxAppImage,
            "Rhythm_9.9.9-rc.1+build_x86_64.AppImage",
            true,
        ),
        (
            PackageKind::LinuxAppImage,
            "Rhythm Validation_9.9.9-rc.1+build_x86_64.AppImage",
            true,
        ),
        (
            PackageKind::LinuxAppImage,
            "Rhythm_9.9.9-rc.1_x86_64.AppImage",
            false,
        ),
        (
            PackageKind::LinuxAppImage,
            "Rhythm_9.9.9-rc.1+build_aarch64.AppImage",
            false,
        ),
        (
            PackageKind::LinuxAppImage,
            "Rhythm_9.9.9-rc.1+build_x86_64.AppImage.zsync",
            false,
        ),
    ] {
        assert_eq!(
            kind.matches_file(file_name, &version),
            expected,
            "{file_name}"
        );
    }
}

#[test]
fn tampered_bytes_and_other_keys_fail_verification() {
    let key = decode_key(KEY).unwrap();
    let version = Version::new(9, 9, 9);
    assert_eq!(
        verify_signature(&key, b"tampered", SIGNATURE, &version, "payload.txt"),
        Err(Error::Signature),
        "tampered bytes must fail"
    );
    let other = PublicKey::decode("untrusted comment: minisign public key: A49EF4746FA6E6D7\nRWTX5qZvdPSepDGWg2bz8n6ArQnBMwgQK1geVosorcbLzcunD+KJ+cYe").unwrap();
    assert_eq!(
        verify_signature(&other, PAYLOAD, SIGNATURE, &version, "payload.txt"),
        Err(Error::Signature),
        "a different key must fail"
    );
}

#[test]
fn trusted_version_must_match_even_for_a_valid_signature() {
    let key = decode_key(KEY).unwrap();
    assert_eq!(
        verify_signature(
            &key,
            PAYLOAD,
            SIGNATURE,
            &Version::new(10, 0, 0),
            "payload.txt"
        ),
        Err(Error::Signature),
        "wrong signed version must fail"
    );
}

#[test]
fn trusted_file_must_match_even_for_a_valid_signature() {
    let key = decode_key(KEY).unwrap();
    assert_eq!(
        verify_signature(
            &key,
            PAYLOAD,
            SIGNATURE,
            &Version::new(9, 9, 9),
            "other.txt"
        ),
        Err(Error::Signature),
        "wrong signed file name must fail"
    );
}

#[test]
fn outer_base64_is_canonical_like_tauri() {
    assert!(
        decode_key(&format!("{KEY}\n")).is_err(),
        "outer whitespace must fail"
    );
    let key = decode_key(KEY).unwrap();
    assert_eq!(
        verify_signature(
            &key,
            PAYLOAD,
            &format!("{SIGNATURE}\n"),
            &Version::new(9, 9, 9),
            "payload.txt"
        ),
        Err(Error::Signature)
    );
}

#[test]
fn static_manifest_accepts_alias_and_unknown_fields() {
    let mut value = manifest("v9.9.9");
    let object = value.as_object_mut().unwrap();
    let name = object.remove("version").unwrap();
    object.insert("name".into(), name);
    let result = parse(&value)
        .unwrap()
        .available(&Version::new(1, 0, 0), None);
    if SUPPORTED {
        let info = result.unwrap().unwrap().info;
        assert_eq!(info.version, "9.9.9");
        assert_eq!(info.current_version, "1.0.0");
        assert_eq!(info.notes.as_deref(), Some("업데이트"));
        assert_eq!(info.date.as_deref(), Some("2026-12-03T12:00:00.000Z"));
    } else {
        assert!(matches!(result, Err(Error::NoTarget)));
    }
    assert!(parse(&json!({"version": "1.0.0", "platforms": {}})).is_ok());
}

#[test]
fn manifest_rejects_bad_version_date_dynamic_form_and_oversize() {
    assert!(matches!(
        parse(&manifest("v1.0")),
        Err(Error::InvalidManifest)
    ));
    let mut value = manifest("9.9.9");
    for date in [
        "soon",
        "2026-02-30T12:00:00Z",
        "2026-12-03 12:00:00Z",
        "2026-12-03T23:59:60Z",
    ] {
        value["pub_date"] = json!(date);
        assert!(
            matches!(parse(&value), Err(Error::InvalidManifest)),
            "{date}"
        );
    }
    value["pub_date"] = json!("2017-01-01T08:59:60+09:00");
    assert!(parse(&value).is_ok());
    assert!(matches!(
        parse(&json!({"version": "1.0.0", "url": PACKAGE_URL, "signature": SIGNATURE})),
        Err(Error::InvalidManifest)
    ));
    assert!(matches!(
        Manifest::parse(&vec![b' '; MANIFEST_LIMIT as usize + 1]),
        Err(Error::TooLarge)
    ));
}

#[test]
fn only_higher_semver_precedence_is_an_update() {
    for (release, current, expected) in [
        ("2.0.0", "1.0.0", true),
        ("2.0.0", "2.0.0", false),
        ("1.0.0", "2.0.0", false),
        ("2.0.0-alpha", "2.0.0", false),
        ("2.0.0", "2.0.0-rc.2", true),
        ("2.0.0-rc.10", "2.0.0-rc.2", true),
        ("2.0.0+two", "2.0.0+one", false),
    ] {
        assert_eq!(
            is_newer(
                &parse_version(release).unwrap(),
                &parse_version(current).unwrap()
            ),
            expected,
            "{release} versus {current}"
        );
    }
    // Version comparison precedes package selection, even with no platform.
    assert!(parse(&json!({"version":"1.0.0","platforms":{}}))
        .unwrap()
        .available(&Version::new(1, 0, 0), None)
        .unwrap()
        .is_none());
}

#[test]
fn compiled_target_reads_only_its_installer_key() {
    let mut value = manifest("9.9.9");
    let current = Version::new(1, 0, 0);
    let select = |value: &Value| parse(value).unwrap().available(&current, None);
    let (key, plain, kind) = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        (
            "darwin-aarch64-app",
            "darwin-aarch64",
            PackageKind::MacAppArchive,
        )
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        (
            "windows-x86_64-nsis",
            "windows-x86_64",
            PackageKind::WindowsNsis,
        )
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        (
            "linux-x86_64-appimage",
            "linux-x86_64",
            PackageKind::LinuxAppImage,
        )
    } else {
        assert!(matches!(select(&value), Err(Error::NoTarget)));
        return;
    };
    value["platforms"][key]["url"] =
        json!("https://github.com/Hiyabye/Rhythm/releases/download/v9.9.9/new%20file");
    let selected = select(&value).unwrap().unwrap().package;
    assert_eq!(selected.kind, kind);
    assert_eq!(selected.file_name, "new file");
    // The plain `{os}-{arch}` key that older manifests also carried is never read.
    let entry = value["platforms"][key].clone();
    value["platforms"][plain] = entry;
    value["platforms"].as_object_mut().unwrap().remove(key);
    assert!(matches!(select(&value), Err(Error::NoTarget)));
}

#[test]
fn package_urls_require_a_release_tag_and_one_decodable_file_name() {
    let (_, filename) = transport::package_url(
        "https://github.com:443/Hiyabye/Rhythm/releases/download/v9.9.9/Rhythm_9.9.9%2Bbuild_x64-setup.exe"
    ).unwrap();
    assert_eq!(filename, "Rhythm_9.9.9+build_x64-setup.exe");
    for url in [
        "https://release-assets.githubusercontent.com/Hiyabye/Rhythm/releases/download/v9.9.9/file",
        "http://github.com/Hiyabye/Rhythm/releases/download/v9.9.9/file",
        "https://github.com:444/Hiyabye/Rhythm/releases/download/v9.9.9/file",
        "https://@github.com/Hiyabye/Rhythm/releases/download/v9.9.9/file",
        "https://github.com/Hiyabye/Rhythm/releases/download/v9.9.9/file?",
        "https://github.com/Hiyabye/Rhythm/releases/download/v9.9.9/file#",
        "https://github.com/Hiyabye/Rhythm/releases/download//file",
        "https://github.com/Hiyabye/Rhythm/releases/download/v9.9.9/sub/file",
        "https://github.com/Hiyabye/Rhythm/releases/download/v9.9.9/sub%2Ffile",
        "https://github.com/Hiyabye/Rhythm/releases/download/v9.9.9/bad%ff",
        "https://github.com/extra/../Hiyabye/Rhythm/releases/download/v9.9.9/file",
    ] {
        assert!(transport::package_url(url).is_err(), "{url}");
    }
}

// The standalone URL-policy test above also runs on targets without packages.
#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(target_os = "windows", target_arch = "x86_64"),
))]
#[tokio::test]
async fn a_manifest_cannot_send_the_package_request_to_another_host() {
    let mut value = manifest("9.9.9");
    for entry in value["platforms"].as_object_mut().unwrap().values_mut() {
        entry["url"] = json!("https://objects.githubusercontent.com/payload.txt");
    }
    let script = Script::default();
    script.push(Ok(response(value.to_string().into_bytes())));
    let mut client = Client::new(KEY, "1.0.0", "Rhythm/test").unwrap();
    client.set_transport(script.clone());
    let error = client.check(&CancelToken::new()).await.err();
    assert_eq!(error, Some(Error::InvalidManifest));
    assert_eq!(script.requests().len(), 1);
}

async fn get_manifest(script: &Script) -> Result<Vec<u8>, Error> {
    transport::fetch(
        script,
        Request::Manifest,
        MANIFEST_LIMIT,
        &CancelToken::new(),
        |_| {},
    )
    .await
}

#[tokio::test]
async fn redirects_stay_with_github_release_assets() {
    let script = Script::default();
    let second = "/Hiyabye/Rhythm/releases/download/v9.9.9/latest.json";
    let third =
        "https://release-assets.githubusercontent.com/github-production-release-asset/1?token=x";
    for location in [second, third] {
        script.push(Ok(Response::Redirect(location.into())));
    }
    script.push(Ok(response(b"manifest")));
    assert_eq!(get_manifest(&script).await, Ok(b"manifest".to_vec()));
    let requested = script.requests();
    assert_eq!(requested.len(), 3);
    assert!(requested[0]
        .0
        .ends_with("/releases/latest/download/latest.json"));
    assert_eq!(requested[1].0, format!("https://github.com{second}"));
    assert_eq!(requested[2].0, third);
    assert!(requested
        .iter()
        .all(|(_, accept)| *accept == "application/json"));

    let old_host = Script::default();
    old_host.push(Ok(Response::Redirect(
        "https://objects.githubusercontent.com/asset?token=x".into(),
    )));
    old_host.push(Ok(response(b"old")));
    assert_eq!(get_manifest(&old_host).await, Ok(b"old".to_vec()));
}

#[tokio::test]
async fn redirect_policy_stops_before_a_forbidden_request() {
    for target in [
        "https://example.org/file",
        "http://github.com/Hiyabye/Rhythm/releases/download/v9.9.9/file",
        "https://release-assets.githubusercontent.com:444/file",
        "https://me@release-assets.githubusercontent.com/file",
        "https:///@release-assets.githubusercontent.com/file",
        "https://@release-assets.githubusercontent.com/file",
        "https://github.com/Hiyabye/another/releases/file",
        "https://github.com/Hiyabye/Rhythm/releases/download/%2foutside",
        "https://objects.githubusercontent.com/file#fragment",
        "//localhost/file",
    ] {
        let script = Script::default();
        script.push(Ok(Response::Redirect(target.into())));
        script.push(Ok(response(b"forbidden")));
        assert_eq!(get_manifest(&script).await, Err(Error::Network), "{target}");
        assert_eq!(
            script.requests().len(),
            1,
            "forbidden destination must never receive a GET"
        );
    }
    let script = Script::default();
    script.push(Ok(Response::Redirect(format!(
        "https://objects.githubusercontent.com/{}",
        "x".repeat(16384)
    ))));
    assert_eq!(get_manifest(&script).await, Err(Error::Network));
    assert_eq!(script.requests().len(), 1);
}

#[tokio::test]
async fn sixth_redirect_is_refused_before_its_destination() {
    let script = Script::default();
    for hop in 1..=6 {
        script.push(Ok(Response::Redirect(format!(
            "https://objects.githubusercontent.com/{hop}"
        ))));
    }
    script.push(Ok(response(b"zero")));
    assert_eq!(get_manifest(&script).await, Err(Error::Network));
    let requests = script.requests();
    assert_eq!(requests.len(), 6);
    assert!(requests.last().unwrap().0.ends_with("/5"));

    let script = Script::default();
    for hop in 1..=5 {
        script.push(Ok(Response::Redirect(format!(
            "https://objects.githubusercontent.com/{hop}"
        ))));
    }
    script.push(Ok(response(b"five")));
    assert_eq!(get_manifest(&script).await, Ok(b"five".to_vec()));
}

fn package() -> Package {
    let (url, file_name) = transport::package_url(PACKAGE_URL).unwrap();
    Package {
        url,
        file_name,
        signature: SIGNATURE.into(),
        kind: PackageKind::MacAppArchive,
    }
}

#[tokio::test]
async fn declared_package_size_is_checked_before_reading_the_body() {
    let (result, reads) = fetch_chunks(Some(PACKAGE_LIMIT + 1), vec![], PACKAGE_LIMIT).await;
    assert_eq!(
        result,
        Err(Error::TooLarge),
        "oversize Content-Length must fail"
    );
    assert_eq!(reads, 0);
}

#[tokio::test]
async fn streamed_package_size_is_checked_before_reading_more() {
    // Exercise the byte cap without allocating a full 200 MiB test package.
    let (result, reads) = fetch_chunks(None, vec![], 8).await;
    assert_eq!(
        result,
        Err(Error::TooLarge),
        "oversize streamed body must fail"
    );
    assert_eq!(reads, 2);
}

#[tokio::test]
async fn compressed_response_is_refused_before_reading_the_body() {
    let encoding = ["identity", "gzip"].map(HeaderValue::from_static);
    let (result, reads) = fetch_chunks(None, encoding.to_vec(), PACKAGE_LIMIT).await;
    assert_eq!(result, Err(Error::Network));
    assert_eq!(reads, 0);
}

async fn fetch_chunks(
    length: Option<u64>,
    encoding: Vec<HeaderValue>,
    limit: u64,
) -> (Result<Vec<u8>, Error>, usize) {
    let script = Script::default();
    let chunks = Chunks::new([vec![1; 4], vec![2; 5], vec![3; 9]]);
    let reads = chunks.reads.clone();
    script.push(Ok(Response::Body {
        encoding,
        length,
        body: Box::new(chunks),
    }));
    let result = transport::fetch(
        &script,
        Request::Package(&package()),
        limit,
        &CancelToken::new(),
        |_| {},
    )
    .await;
    assert_eq!(script.requests()[0].1, "application/octet-stream");
    (result, reads.load(Ordering::Relaxed))
}

#[tokio::test(start_paused = true)]
async fn download_progress_is_throttled_and_monotonic() {
    let script = Script::default();
    let chunks = Chunks::new((0..1000).map(|_| vec![0]));
    script.push(Ok(Response::Body {
        encoding: vec![],
        length: Some(1000),
        body: Box::new(chunks),
    }));
    let mut reported = vec![];
    transport::fetch(
        &script,
        Request::Package(&package()),
        PACKAGE_LIMIT,
        &CancelToken::new(),
        |event| reported.push(event),
    )
    .await
    .unwrap();
    assert_eq!(
        reported,
        (0..=100)
            .map(|step| Progress::Downloading {
                downloaded: step * 10,
                total: Some(1000)
            })
            .collect::<Vec<_>>()
    );

    let mut chunks = Chunks::new((0..9).map(|_| vec![0]));
    chunks.delay = Duration::from_millis(25);
    script.push(Ok(Response::Body {
        encoding: vec![],
        length: None,
        body: Box::new(chunks),
    }));
    let mut reported = vec![];
    transport::fetch(
        &script,
        Request::Package(&package()),
        PACKAGE_LIMIT,
        &CancelToken::new(),
        |event| reported.push(event),
    )
    .await
    .unwrap();
    assert_eq!(
        reported,
        [0, 4, 8].map(|downloaded| Progress::Downloading {
            downloaded,
            total: None
        })
    );
}

#[tokio::test(start_paused = true)]
async fn cancellation_interrupts_a_blocked_download_read() {
    let script = Script::default();
    let entered = Arc::new(Notify::new());
    script.push(Ok(stall_after(entered.clone(), Some(b"partial package"))));
    let cancel = CancelToken::new();
    let job = tokio::spawn({
        let cancel = cancel.clone();
        async move {
            transport::fetch(
                &script,
                Request::Package(&package()),
                PACKAGE_LIMIT,
                &cancel,
                |_| {},
            )
            .await
        }
    });
    entered.notified().await;
    cancel.cancel();
    assert_eq!(job.await.unwrap(), Err(Error::Cancelled));
}
