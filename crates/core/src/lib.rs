//! Rhythm's app logic is independent of the GPUI desktop shell.

pub mod app;
pub mod archive;
pub mod backup;
pub mod calendar_export;
pub mod data_lock;
pub mod extensions;
pub mod feed;
pub mod intelligence;
pub mod job;
pub mod lifecycle;
pub mod notification;
pub mod operation_gate;
pub mod paths;
pub mod proactive;
pub mod shell;
pub mod storage;
pub mod studium;
mod updater;
#[cfg(windows)]
pub mod windows_autostart;
#[cfg(any(windows, test, feature = "test-support"))]
pub mod windows_identity;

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

/// Formats stored SHA-256 digests as 64 lowercase hexadecimal characters.
fn sha256_hex(hash: sha2::digest::Output<sha2::Sha256>) -> String {
    use std::fmt::Write as _;

    let mut hex = String::with_capacity(hash.len() * 2);
    for byte in hash {
        write!(hex, "{byte:02x}").expect("writing to a String cannot fail");
    }
    hex
}
