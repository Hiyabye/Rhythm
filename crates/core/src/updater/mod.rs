//! Signed releases in the format every installed release verifies.
//! Signature decoding and verification adapted from tauri-plugin-updater 2.14.1
//! (MIT OR Apache-2.0, MIT notice in assets/licenses/Tauri-template-MIT.txt).

mod manifest;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) mod transport;

use crate::job::CancelToken;
use base64::{engine::general_purpose::STANDARD, Engine};
use manifest::{Manifest, Package};
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use transport::{HttpsTransport, Request, Transport};

const MANIFEST_LIMIT: u64 = 64 * 1024;
const PACKAGE_LIMIT: u64 = 200 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateInfo {
    pub version: String,
    pub current_version: String,
    pub date: Option<String>,
    pub notes: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageKind {
    MacAppArchive,
    WindowsNsis,
    /// The AppImage itself (#647).
    LinuxAppImage,
}

impl PackageKind {
    fn matches_file(self, file_name: &str, version: &Version) -> bool {
        match self {
            Self::MacAppArchive => file_name
                .strip_suffix(".app.tar.gz")
                .is_some_and(|stem| !stem.is_empty()),
            Self::WindowsNsis => file_name.ends_with(&format!("_{version}_x64-setup.exe")),
            Self::LinuxAppImage => file_name.ends_with(&format!("_{version}_x86_64.AppImage")),
        }
    }
}

/// A package whose bytes, version and file name were authenticated.
pub struct StagedUpdate {
    info: UpdateInfo,
    kind: PackageKind,
    file_name: String,
    bytes: Vec<u8>,
}

impl StagedUpdate {
    /// Transfers ownership to the shell without copying the package.
    pub fn into_parts(self) -> (UpdateInfo, PackageKind, String, Vec<u8>) {
        (self.info, self.kind, self.file_name, self.bytes)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Downloading { downloaded: u64, total: Option<u64> },
    Verifying,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Error {
    Network,
    InvalidManifest,
    Signature,
    NoTarget,
    TooLarge,
    Cancelled,
}

impl Error {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::Network => "네트워크 연결을 확인한 뒤 다시 시도해 주세요. 현재 앱과 데이터는 그대로입니다.",
            Self::InvalidManifest => "업데이트 정보가 올바르지 않습니다. 잠시 후 다시 확인해 주세요.",
            Self::Signature => "업데이트 파일의 서명이 이 앱의 공식 키와 달라 설치하지 않았습니다. 현재 앱과 데이터는 그대로입니다.",
            Self::NoTarget => "이 기기에 맞는 업데이트가 아직 없습니다.",
            Self::TooLarge => "업데이트 정보 또는 파일이 허용된 크기를 넘었습니다.",
            Self::Cancelled => "업데이트 작업을 취소했습니다.",
        }
    }

    pub(super) fn message_at(self, stage: &str) -> String {
        if self == Self::Network {
            format!("{stage} {}", self.message())
        } else {
            self.message().into()
        }
    }
}

pub(super) struct Client {
    key: PublicKey,
    current: Version,
    transport: Box<dyn Transport>,
    #[cfg(test)]
    pub(crate) before_verify: Option<Box<dyn Fn() + Send + Sync>>,
}

impl Client {
    pub(super) fn new(key: &str, version: &str, user_agent: &'static str) -> Result<Self, String> {
        Ok(Self {
            key: decode_key(key)
                .map_err(|_| "이 빌드의 업데이트 서명 키가 올바르지 않습니다.".to_string())?,
            current: Version::parse(version)
                .map_err(|_| "이 빌드의 앱 버전이 올바르지 않습니다.".to_string())?,
            transport: Box::new(HttpsTransport(user_agent)),
            #[cfg(test)]
            before_verify: None,
        })
    }

    pub(super) fn use_validation_endpoint(
        &mut self,
        identifier: &str,
        endpoint: &str,
        user_agent: &'static str,
    ) -> Result<(), String> {
        self.transport = Box::new(transport::LoopbackTransport::new(
            identifier, endpoint, user_agent,
        )?);
        Ok(())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn set_transport(&mut self, transport: impl Transport + 'static) {
        self.transport = Box::new(transport);
    }

    pub(super) async fn check(&self, cancel: &CancelToken) -> Result<Option<Available>, Error> {
        let bytes = transport::fetch(
            self.transport.as_ref(),
            Request::Manifest,
            MANIFEST_LIMIT,
            cancel,
            |_| {},
        )
        .await?;
        Manifest::parse(&bytes)?.available(&self.current, self.transport.endpoint())
    }

    pub(super) async fn download(
        &self,
        available: Available,
        cancel: &CancelToken,
        progress: impl FnMut(Progress) + Send,
    ) -> Result<Unverified, Error> {
        let bytes = transport::fetch(
            self.transport.as_ref(),
            Request::Package(&available.package),
            PACKAGE_LIMIT,
            cancel,
            progress,
        )
        .await?;
        Ok(Unverified { available, bytes })
    }

    pub(super) fn verify(
        &self,
        Unverified { available, bytes }: Unverified,
        cancel: &CancelToken,
    ) -> Result<StagedUpdate, Error> {
        ensure_not_cancelled(cancel)?;
        #[cfg(test)]
        if let Some(before_verify) = &self.before_verify {
            before_verify();
        }
        let package = available.package;
        verify_signature(
            &self.key,
            &bytes,
            &package.signature,
            &available.version,
            &package.file_name,
        )?;
        // The unsigned manifest picks the kind. Bind it to the authenticated name.
        if !package
            .kind
            .matches_file(&package.file_name, &available.version)
        {
            return Err(Error::Signature);
        }
        ensure_not_cancelled(cancel)?;
        Ok(StagedUpdate {
            info: available.info,
            kind: package.kind,
            file_name: package.file_name,
            bytes,
        })
    }
}

pub(super) struct Available {
    pub(super) info: UpdateInfo,
    version: Version,
    package: Package,
}

pub(super) struct Unverified {
    available: Available,
    bytes: Vec<u8>,
}

fn decode_outer(text: &str) -> Result<String, Error> {
    let bytes = STANDARD.decode(text).map_err(|_| Error::Signature)?;
    String::from_utf8(bytes).map_err(|_| Error::Signature)
}

fn decode_key(text: &str) -> Result<PublicKey, Error> {
    PublicKey::decode(&decode_outer(text)?).map_err(|_| Error::Signature)
}

fn verify_signature(
    key: &PublicKey,
    bytes: &[u8],
    signature: &str,
    version: &Version,
    file_name: &str,
) -> Result<(), Error> {
    let signature = Signature::decode(&decode_outer(signature)?).map_err(|_| Error::Signature)?;
    // The authenticated comment does not cover the algorithm marker. Accept
    // only prehashed signatures so the verifier cannot treat a digest as a package.
    key.verify(bytes, &signature, false)
        .map_err(|_| Error::Signature)?;

    // Only the authenticated comment may bind the artifact to the manifest.
    let comment = signature.trusted_comment();
    let signed_version =
        signed_field(comment, "version:").and_then(|value| manifest::parse_version(value).ok());
    if signed_version.as_ref() != Some(version) || signed_field(comment, "file:") != Some(file_name)
    {
        return Err(Error::Signature);
    }
    Ok(())
}

fn signed_field<'a>(comment: &'a str, prefix: &str) -> Option<&'a str> {
    let mut values = comment
        .split('\t')
        .filter_map(|field| field.strip_prefix(prefix));
    let value = values.next()?;
    values.next().is_none().then_some(value)
}

fn ensure_not_cancelled(cancel: &CancelToken) -> Result<(), Error> {
    if cancel.is_cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}
