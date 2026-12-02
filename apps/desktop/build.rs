use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=Cargo.toml");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=windows.rc");
    println!("cargo:rerun-if-changed=../../src-tauri/icons/icon.ico");

    let manifest = include_str!("Cargo.toml");
    let product_name = manifest
        .split_once("[package.metadata.rhythm]")
        .expect("Rhythm packaging metadata")
        .1
        .lines()
        .take_while(|line| !line.trim_start().starts_with('['))
        .filter_map(|line| line.split_once('='))
        .find_map(|(key, value)| (key.trim() == "product-name").then_some(value.trim()))
        .expect("Rhythm product-name");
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
