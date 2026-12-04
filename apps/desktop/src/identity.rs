//! Which app a build is (#356): the production app or the validation app.
//!
//! Both identities live only in `Cargo.toml` (`[package.metadata.rhythm.*]`),
//! which the packaging scripts read through `cargo metadata`. `build.rs`
//! includes this file, picks the identity with [`Kind::select`] and hands it
//! to the crate as `RHYTHM_BUILD_IDENTIFIER` and `RHYTHM_BUILD_PRODUCT_NAME`.
//! `scripts/desktop-package.mjs` applies the same rules, so a bundle is named
//! for the identity its binary was compiled with.

/// The compile-time switch that makes a release build a validation build.
pub const SWITCH: &str = "RHYTHM_VALIDATION_BUILD";
/// The real profile's identifier; `rhythm_core::paths::IDENTIFIER` too.
pub const PRODUCTION_IDENTIFIER: &str = "io.github.hiyabye.rhythm";
pub const PRODUCTION_PRODUCT_NAME: &str = "Rhythm";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Production,
    Validation,
}

impl Kind {
    /// Debug builds are always validation builds, so `cargo run` and
    /// `cargo test` never open the real profile. A release build is the
    /// production app unless the switch is `1`. Any other value is refused,
    /// not ignored: guessing wrong would open the real profile.
    pub fn select(debug: bool, switch: Option<&str>) -> Result<Self, String> {
        match switch {
            Some("1") => Ok(Self::Validation),
            Some(other) => Err(format!("{SWITCH} must be 1 or unset, found {other:?}")),
            None if debug => Ok(Self::Validation),
            None => Ok(Self::Production),
        }
    }

    fn table(self) -> &'static str {
        match self {
            Self::Production => "production",
            Self::Validation => "validation",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity<'a> {
    pub identifier: &'a str,
    pub product_name: &'a str,
}

/// Reads and checks `[package.metadata.rhythm.<kind>]` from the manifest.
/// Values must be plain double-quoted strings, since `build.rs` pastes the
/// product name into the Windows resource script as a string literal.
pub fn from_manifest(manifest: &str, kind: Kind) -> Result<Identity<'_>, String> {
    let header = format!("[package.metadata.rhythm.{}]", kind.table());
    let (_, table) = manifest
        .split_once(&header)
        .ok_or_else(|| format!("{header} is missing from Cargo.toml"))?;
    let value = |key: &str| -> Result<&str, String> {
        let value = table
            .lines()
            .skip(1)
            .take_while(|line| !line.trim_start().starts_with('['))
            .filter_map(|line| line.split_once('='))
            .find_map(|(name, value)| (name.trim() == key).then_some(value.trim()))
            .ok_or_else(|| format!("{key} is missing from {header}"))?;
        value
            .strip_prefix('"')
            .and_then(|value| value.strip_suffix('"'))
            .filter(|inner| !inner.is_empty() && !inner.contains(['\\', '#', '"']))
            .ok_or_else(|| {
                format!(
                    "{key} in {header} must be a non-empty double-quoted string \
                     without backslash, # or double quote, found {value}"
                )
            })
    };
    let identity = Identity {
        identifier: value("identifier")?,
        product_name: value("product-name")?,
    };
    identity.check(kind)?;
    Ok(identity)
}

impl Identity<'_> {
    fn check(&self, kind: Kind) -> Result<(), String> {
        let Identity {
            identifier,
            product_name,
        } = *self;
        let reserved = product_name.eq_ignore_ascii_case(PRODUCTION_PRODUCT_NAME)
            || product_name
                .get(..PRODUCTION_PRODUCT_NAME.len() + 1)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("rhythm_"));
        match kind {
            Kind::Production
                if identifier == PRODUCTION_IDENTIFIER
                    && product_name == PRODUCTION_PRODUCT_NAME =>
            {
                Ok(())
            }
            Kind::Production => Err(format!(
                "The production identity must be {PRODUCTION_IDENTIFIER} named \
                 {PRODUCTION_PRODUCT_NAME}, found {identifier} named {product_name}"
            )),
            // `.validation` keeps it apart from the real profile, even where
            // case or trailing dots alias names, and lets
            // `RHYTHM_VALIDATION_DATA_DIR` point it at a scratch folder.
            Kind::Validation if !identifier.ends_with(".validation") => Err(format!(
                "The validation identifier must end with .validation, found {identifier}"
            )),
            Kind::Validation if reserved => Err(format!(
                "Only the production identifier {PRODUCTION_IDENTIFIER} can use product \
                 names equal to Rhythm or starting with Rhythm_, found {product_name}"
            )),
            Kind::Validation => Ok(()),
        }
    }
}

/// The loopback update endpoint (`RHYTHM_UPDATER_ENDPOINT`) is for validation
/// builds only. Core refuses it for the production identifier at launch;
/// this refuses it when such a build is compiled.
pub fn check_updater_endpoint(kind: Kind, endpoint: Option<&str>) -> Result<(), String> {
    match (kind, endpoint) {
        (Kind::Production, Some(_)) => Err(format!(
            "RHYTHM_UPDATER_ENDPOINT is only for validation builds: unset it, or set {SWITCH}=1"
        )),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = include_str!("../Cargo.toml");

    fn manifest(production: (&str, &str), validation: (&str, &str)) -> String {
        format!(
            "[package]\nname = \"rhythm\"\n\n\
             [package.metadata.rhythm.production]\nidentifier = \"{}\"\nproduct-name = \"{}\"\n\n\
             [package.metadata.rhythm.validation]\nidentifier = \"{}\"\nproduct-name = \"{}\"\n\n\
             [dependencies]\nidentifier = \"not this\"\n",
            production.0, production.1, validation.0, validation.1
        )
    }

    #[test]
    fn debug_builds_are_always_validation_builds() {
        assert_eq!(Kind::select(true, None), Ok(Kind::Validation));
        assert_eq!(Kind::select(true, Some("1")), Ok(Kind::Validation));
    }

    #[test]
    fn release_builds_are_production_unless_switched() {
        assert_eq!(Kind::select(false, None), Ok(Kind::Production));
        assert_eq!(Kind::select(false, Some("1")), Ok(Kind::Validation));
    }

    #[test]
    fn any_other_switch_value_is_refused() {
        for debug in [true, false] {
            for value in ["", "0", "true", "yes", " 1", "1 ", "01"] {
                let error = Kind::select(debug, Some(value)).unwrap_err();
                assert!(error.contains("must be 1 or unset"), "{value:?}: {error}");
            }
        }
    }

    #[test]
    fn the_manifest_holds_both_identities() {
        assert_eq!(
            from_manifest(MANIFEST, Kind::Production),
            Ok(Identity {
                identifier: "io.github.hiyabye.rhythm",
                product_name: "Rhythm",
            })
        );
        assert_eq!(
            from_manifest(MANIFEST, Kind::Validation),
            Ok(Identity {
                identifier: "io.github.hiyabye.rhythm.gpui.validation",
                product_name: "Rhythm Validation",
            })
        );
    }

    #[test]
    fn the_production_identity_is_the_profile_core_protects() {
        // Core's loopback-endpoint and data-directory guards key on this.
        assert_eq!(PRODUCTION_IDENTIFIER, rhythm_core::paths::IDENTIFIER);
    }

    #[test]
    fn only_production_may_be_named_rhythm() {
        const PRODUCTION: (&str, &str) = (PRODUCTION_IDENTIFIER, "Rhythm");
        const VALIDATION: &str = "io.github.hiyabye.rhythm.test.validation";
        for name in ["Rhythm", "rHYTHM", "Rhythm_Test", "rhythm_test"] {
            let text = manifest(PRODUCTION, (VALIDATION, name));
            assert!(from_manifest(&text, Kind::Validation).is_err(), "{name}");
        }
        for production in [
            (PRODUCTION_IDENTIFIER, "Rhythm Validation"),
            (PRODUCTION_IDENTIFIER, "rhythm"),
            (VALIDATION, "Rhythm"),
        ] {
            let text = manifest(production, (VALIDATION, "Rhythm Validation"));
            assert!(
                from_manifest(&text, Kind::Production).is_err(),
                "{production:?}"
            );
        }
        let text = manifest(PRODUCTION, (VALIDATION, "Rhythm Test"));
        assert_eq!(
            from_manifest(&text, Kind::Validation),
            Ok(Identity {
                identifier: VALIDATION,
                product_name: "Rhythm Test",
            })
        );
    }

    #[test]
    fn the_validation_identity_can_never_be_the_real_profile() {
        for identifier in [
            PRODUCTION_IDENTIFIER,
            "IO.github.hiyabye.Rhythm",
            "io.github.hiyabye.rhythm.",
            "io.github.hiyabye.rhythm.Validation",
        ] {
            let text = manifest(
                (PRODUCTION_IDENTIFIER, "Rhythm"),
                (identifier, "Rhythm Test"),
            );
            assert!(
                from_manifest(&text, Kind::Validation).is_err(),
                "{identifier}"
            );
        }
    }

    #[test]
    fn malformed_values_are_refused() {
        for name in ["", "Rhythm \\\" Test", "Rhythm # Test"] {
            let text = manifest(
                (PRODUCTION_IDENTIFIER, "Rhythm"),
                ("io.github.hiyabye.rhythm.validation", name),
            );
            assert!(from_manifest(&text, Kind::Validation).is_err(), "{name:?}");
        }
        assert!(from_manifest("[package]\n", Kind::Production).is_err());
    }

    #[test]
    fn only_validation_builds_take_the_loopback_update_endpoint() {
        const ENDPOINT: &str = "http://127.0.0.1:4117/latest.json";
        assert!(check_updater_endpoint(Kind::Production, Some(ENDPOINT)).is_err());
        assert!(check_updater_endpoint(Kind::Production, Some("")).is_err());
        assert_eq!(check_updater_endpoint(Kind::Production, None), Ok(()));
        assert_eq!(
            check_updater_endpoint(Kind::Validation, Some(ENDPOINT)),
            Ok(())
        );
    }
}
