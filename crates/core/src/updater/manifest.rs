//! Static manifest and target selection adapted from tauri-plugin-updater 2.14.1
//! (MIT OR Apache-2.0, MIT notice in assets/licenses/Tauri-template-MIT.txt).

use super::{transport, Available, Error, PackageKind, UpdateInfo, MANIFEST_LIMIT};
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
    let date: jiff::Timestamp = text.parse().map_err(|_| Error::InvalidManifest)?;
    // jiff also reads ISO 8601 and RFC 9557 forms that RFC 3339 does not
    // allow. jiff has checked the digits; these checks keep the RFC 3339
    // shape: `YYYY-MM-DDTHH:MM:SS`, an optional `.` fraction, then `Z` or
    // `±HH:MM` below 24 hours, with no annotation.
    let bytes = text.as_bytes();
    let len = bytes.len();
    if !text.is_ascii() || len < 20 {
        return Err(Error::InvalidManifest);
    }
    let offset = match bytes.last() {
        Some(b'Z' | b'z') => true,
        _ => {
            matches!(bytes[len - 6], b'+' | b'-')
                && bytes[len - 3] == b':'
                && &text[len - 5..len - 3] < "24"
        }
    };
    if !([(4, b'-'), (7, b'-'), (13, b':'), (16, b':')]
        .iter()
        .all(|&(index, byte)| bytes[index] == byte)
        && matches!(bytes[10], b'T' | b't')
        && !text.contains(['[', ','])
        && offset)
    {
        return Err(Error::InvalidManifest);
    }
    if &text[17..19] == "60" {
        // jiff reads a leap second as :59. As in Tauri's RFC 3339 parser,
        // permit it only at the last second of a UTC month.
        let utc = jiff::tz::Offset::UTC.to_datetime(date);
        if (utc.hour(), utc.minute(), utc.second()) != (23, 59, 59)
            || utc.day() != utc.date().days_in_month()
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

#[cfg(test)]
mod tests {
    use super::validate_pub_date;

    #[test]
    fn pub_dates_accept_rfc3339_only() {
        // Nothing here is accepted that the parser before #690 rejected.
        for (text, accepted) in [
            // `scripts/update-manifest.mjs` writes `toISOString()`.
            ("2026-12-03T12:00:00.000Z", true),
            ("2026-12-03T12:00:00Z", true),
            ("2026-12-03t12:00:00z", true),
            ("2026-12-03T12:00:00-00:00", true),
            ("2026-12-03T12:00:00.5+09:00", true),
            ("2026-12-03T12:00:00+23:59", true),
            ("2026-12-31T23:59:60Z", true),
            ("2026-12-31T23:59:60.5Z", true),
            ("2026-06-30T23:59:60Z", true),
            ("2027-01-01T08:59:60+09:00", true),
            ("2026-02-28T23:59:60Z", true),
            ("2024-02-29T23:59:60Z", true),
            ("2024-02-28T23:59:60Z", false),
            ("2026-12-31T22:59:60Z", false),
            ("2026-12-30T23:59:60Z", false),
            ("2027-01-01T08:59:60+08:00", false),
            ("2026-12-03 12:00:00Z", false),
            ("2026-12-03T12:00:00", false),
            ("2026-12-03T12:00:00.Z", false),
            ("2026-12-03T12:00:61Z", false),
            ("2026-12-03T12:00:00+24:00", false),
            ("2026-12-03T12:00:00Z ", false),
            (" 2026-12-03T12:00:00Z", false),
            ("", false),
            // ISO 8601 and RFC 9557 forms jiff reads but RFC 3339 forbids.
            ("2026-12-03T12:00:00Z[UTC]", false),
            ("2026-12-03T12:00:00+09:00[Asia/Seoul]", false),
            ("2026-12-03T12:00:00+09:00[!Asia/Seoul]", false),
            ("2026-12-03T12:00Z", false),
            ("2026-12-03T12Z", false),
            ("2026-12-03T12:00:00+09", false),
            ("2026-12-03T12:00:00+0900", false),
            ("2026-12-03T12:00:00+09:00:00", false),
            ("2026-12-03T12:00:00,5Z", false),
            ("2026-12-03T120000Z", false),
            ("20261203T120000Z", false),
            ("+002026-12-03T12:00:00Z", false),
            // Forms the old parser read that are no longer accepted (#690).
            ("2026-12-03T12:00:00.1234567891Z", false),
            ("2026-12-03T12:00:00\u{2212}05:00", false),
        ] {
            assert_eq!(validate_pub_date(text).is_ok(), accepted, "{text}");
        }
    }
}
