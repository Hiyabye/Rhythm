//! Static manifest and target selection adapted from tauri-plugin-updater 2.14.1
//! (MIT OR Apache-2.0, MIT notice in assets/licenses/Tauri-template-MIT.txt).

use super::{transport, Available, Error, PackageKind, UpdateInfo, MANIFEST_LIMIT};
use chrono::{DateTime, Datelike, Timelike, Utc};
use semver::Version;
use serde::Deserialize;
use std::{cmp::Ordering, collections::HashMap};
use url::Url;

/// The one manifest key each platform reads (#632): its installer-specific key.
const MAC_KEY: &str = "darwin-aarch64-app";
const WINDOWS_KEY: &str = "windows-x86_64-nsis";
const LINUX_KEY: &str = "linux-x86_64-appimage";

pub(super) struct Manifest {
    version: Version,
    notes: Option<String>,
    pub_date: Option<String>,
    platforms: HashMap<String, Entry>,
}

#[derive(Deserialize)]
struct Entry {
    signature: String,
    url: String,
}

pub(super) struct Package {
    pub(super) kind: PackageKind,
    pub(super) file_name: String,
    pub(super) signature: String,
    pub(super) url: Url,
}

impl Manifest {
    pub(super) fn parse(bytes: &[u8]) -> Result<Self, Error> {
        #[derive(Deserialize)]
        struct RawManifest {
            #[serde(alias = "name")]
            version: String,
            notes: Option<String>,
            pub_date: Option<String>,
            platforms: HashMap<String, Entry>,
        }

        if bytes.len() as u64 > MANIFEST_LIMIT {
            return Err(Error::TooLarge);
        }
        let raw: RawManifest = serde_json::from_slice(bytes).map_err(|_| Error::InvalidManifest)?;
        if let Some(date) = &raw.pub_date {
            validate_pub_date(date)?;
        }
        Ok(Self {
            version: parse_version(&raw.version)?,
            notes: raw.notes,
            pub_date: raw.pub_date,
            platforms: raw.platforms,
        })
    }

    pub(super) fn available(
        self,
        current: &Version,
        endpoint: Option<&Url>,
    ) -> Result<Option<Available>, Error> {
        if !is_newer(&self.version, current) {
            return Ok(None);
        }
        let package = self.package(endpoint)?;
        Ok(Some(Available {
            info: UpdateInfo {
                version: self.version.to_string(),
                current_version: current.to_string(),
                date: self.pub_date,
                notes: self.notes,
            },
            version: self.version,
            package,
        }))
    }

    fn package(&self, endpoint: Option<&Url>) -> Result<Package, Error> {
        let (kind, key) = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            (PackageKind::MacAppArchive, MAC_KEY)
        } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
            (PackageKind::WindowsNsis, WINDOWS_KEY)
        } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            (PackageKind::LinuxAppImage, LINUX_KEY)
        } else {
            return Err(Error::NoTarget);
        };
        let entry = self.platforms.get(key).ok_or(Error::NoTarget)?;
        let (url, file_name) = match endpoint {
            Some(endpoint) => transport::loopback_package_url(&entry.url, endpoint),
            None => transport::package_url(&entry.url),
        }?;
        Ok(Package {
            kind,
            file_name,
            url,
            signature: entry.signature.clone(),
        })
    }
}

fn validate_pub_date(text: &str) -> Result<(), Error> {
    if !matches!(text.as_bytes().get(10), Some(b'T' | b't')) {
        return Err(Error::InvalidManifest);
    }
    let date = DateTime::parse_from_rfc3339(text).map_err(|_| Error::InvalidManifest)?;
    if date.nanosecond() >= 1_000_000_000 {
        // Chrono represents :60 as an extra nanosecond range on :59. As in
        // Tauri's RFC 3339 parser, permit it only at the last second of a UTC month.
        let utc = date.with_timezone(&Utc);
        if utc.num_seconds_from_midnight() != 86_399
            || !utc
                .date_naive()
                .succ_opt()
                .is_some_and(|next| next.day() == 1)
        {
            return Err(Error::InvalidManifest);
        }
    }
    Ok(())
}

pub(super) fn parse_version(text: &str) -> Result<Version, Error> {
    Version::parse(text.trim_start_matches('v')).map_err(|_| Error::InvalidManifest)
}

pub(super) fn is_newer(version: &Version, current: &Version) -> bool {
    version.cmp_precedence(current) == Ordering::Greater
}
