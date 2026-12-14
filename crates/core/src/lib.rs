//! Rhythm's app logic is independent of the GPUI desktop shell.

pub mod app;
pub mod archive;
pub mod backup;
pub mod calendar_export;
pub mod cli;
pub mod data_lock;
pub mod extensions;
pub mod feed;
pub mod intelligence;
pub mod job;
pub mod lifecycle;
pub mod mail;
pub mod notification;
pub mod operation_gate;
pub mod paths;
pub mod proactive;
pub mod shell;
pub mod storage;
pub mod studium;
mod time;
mod updater;
#[cfg(windows)]
pub mod windows_autostart;
#[cfg(any(windows, test, feature = "test-support"))]
pub mod windows_identity;
#[cfg(any(windows, test))]
pub mod windows_path;

/// Writes `bytes` to a new file at `path` and flushes it to the disk
/// (`F_FULLFSYNC` on macOS). A file renamed into place unflushed can come back
/// empty or partial after a power loss, under a name that already replaced the
/// previous file.
async fn write_synced(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use tokio::io::AsyncWriteExt as _;

    let mut file = tokio::fs::File::create(path).await?;
    file.write_all(bytes).await?;
    file.sync_all().await
}

/// Lowercase hexadecimal, two characters per byte.
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(hex, "{byte:02x}").expect("writing to a String cannot fail");
    }
    hex
}

/// Formats stored SHA-256 digests as 64 lowercase hexadecimal characters.
fn sha256_hex(hash: sha2::digest::Output<sha2::Sha256>) -> String {
    hex(&hash)
}

/// `N` bytes from the OS random source as lowercase hex, for tokens, keys and
/// file-name nonces.
fn random_hex<const N: usize>() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes)?;
    Ok(hex(&bytes))
}
