use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=Cargo.toml");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=windows.rc");
    println!("cargo:rerun-if-changed=../../src-tauri/icons/icon.ico");

    let manifest = include_str!("Cargo.toml");
    // The identifier is checked too, although only the product name reaches
    // the resource script, where it is pasted as an RC string literal.
    rhythm_metadata(manifest, "identifier");
    let product_name = rhythm_metadata(manifest, "product-name");
    let version = env!("CARGO_PKG_VERSION");
    let parts: Vec<_> = version
        .split('.')
        .map(|part| part.parse::<u16>().expect("Windows version component"))
        .collect();
    let [major, minor, patch] = parts.as_slice() else {
        panic!("Windows resources require an X.Y.Z version");
    };
    let header = format!(
        "#define RHYTHM_PRODUCT_NAME {product_name}\n\
         #define RHYTHM_VERSION_TEXT \"{version}\"\n\
         #define RHYTHM_VERSION_NUMBER {major},{minor},{patch},0\n"
    );
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"));
    fs::write(out.join("rhythm-version.h"), header).expect("Write Windows version resource header");
    embed_resource::compile("windows.rc", embed_resource::NONE)
        .manifest_required()
        .expect("Compile the Rhythm Windows icon and version resources");
}

/// Returns a `[package.metadata.rhythm]` value as written, including its quotes.
fn rhythm_metadata<'a>(manifest: &'a str, key: &str) -> &'a str {
    let value = manifest
        .split_once("[package.metadata.rhythm]")
        .expect("Rhythm packaging metadata")
        .1
        .lines()
        .take_while(|line| !line.trim_start().starts_with('['))
        .filter_map(|line| line.split_once('='))
        .find_map(|(name, value)| (name.trim() == key).then_some(value.trim()))
        .unwrap_or_else(|| panic!("Rhythm {key} is missing from [package.metadata.rhythm]"));
    let inner = value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .unwrap_or_else(|| panic!("Rhythm {key} must be a double-quoted string, found {value}"));
    if inner.is_empty() || inner.contains(['\\', '#', '"']) {
        panic!("Rhythm {key} must be non-empty and contain no backslash, # or double quote, found {value}");
    }
    value
}
