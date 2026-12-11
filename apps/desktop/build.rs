use std::{env, fs, path::PathBuf};

#[path = "src/identity.rs"]
mod identity;

use identity::{Build, Identity, Kind};

fn main() {
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=src/identity.rs");
    println!("cargo:rerun-if-env-changed={}", identity::SWITCH);
    println!("cargo:rerun-if-env-changed=RHYTHM_UPDATER_ENDPOINT");

    let identity = build_identity().unwrap_or_else(|error| panic!("{error}"));
    println!(
        "cargo:rustc-env=RHYTHM_BUILD_IDENTIFIER={}",
        identity.identifier
    );
    println!(
        "cargo:rustc-env=RHYTHM_BUILD_PRODUCT_NAME={}",
        identity.product_name
    );

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=windows.rc");
    println!("cargo:rerun-if-changed=../../assets/icons/icon.ico");

    let product_name = identity.product_name;
    let publisher = env!("CARGO_PKG_AUTHORS");
    // Cargo joins several authors with `:`; the RC literal needs no escapes.
    if publisher.is_empty()
        || publisher.contains([':', '"', '\\'])
        || publisher.contains(char::is_control)
    {
        panic!("apps/desktop/Cargo.toml must name exactly one plain publisher in `authors`");
    }
    let version = env!("CARGO_PKG_VERSION");
    let parts: Vec<_> = version
        .split('.')
        .map(|part| part.parse::<u16>().expect("Windows version component"))
        .collect();
    let [major, minor, patch] = parts.as_slice() else {
        panic!("Windows resources require an X.Y.Z version");
    };
    // `from_manifest` refuses backslashes and quotes, and the publisher is
    // checked above, so these are valid RC string literals.
    let header = format!(
        "#define RHYTHM_PRODUCT_NAME \"{product_name}\"\n\
         #define RHYTHM_COMPANY_NAME \"{publisher}\"\n\
         #define RHYTHM_VERSION_TEXT \"{version}\"\n\
         #define RHYTHM_VERSION_NUMBER {major},{minor},{patch},0\n"
    );
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"));
    fs::write(out.join("rhythm-version.h"), header).expect("Write Windows version resource header");
    embed_resource::compile("windows.rc", embed_resource::NONE)
        .manifest_required()
        .expect("Compile the Rhythm Windows icon and version resources");
}

/// The identity this build compiles in: the production app only for a
/// release-profile build without debug assertions or the switch.
fn build_identity() -> Result<Identity<'static>, String> {
    // `release` for the release profile and profiles inheriting it.
    let profile = env::var("PROFILE").map_err(|error| format!("Cargo PROFILE: {error}"))?;
    println!("cargo:rustc-env=RHYTHM_BUILD_PROFILE={profile}");
    let read = |name: &str| match env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(value)) => {
            Err(format!("{name} must be Unicode, found {value:?}"))
        }
    };
    let switch = read(identity::SWITCH)?;
    let kind = Kind::select(Build {
        release_profile: profile == "release",
        // Of the crate being built, not of this script.
        debug_assertions: env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_some(),
        switch: switch.as_deref(),
    })?;
    identity::check_updater_endpoint(kind, read("RHYTHM_UPDATER_ENDPOINT")?.as_deref())?;
    let manifest = include_str!("Cargo.toml");
    // Check both, so a broken entry fails every build, not only its own kind.
    let production = identity::from_manifest(manifest, Kind::Production)?;
    let validation = identity::from_manifest(manifest, Kind::Validation)?;
    Ok(match kind {
        Kind::Production => production,
        Kind::Validation => validation,
    })
}
