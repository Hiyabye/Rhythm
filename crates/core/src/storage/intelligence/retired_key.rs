//! The retired remote engine's API key (#226), deleted while migration 033
//! can still read the origin it was saved under.

/// Service name the retired remote engine stored its API key under, keyed by
/// the normalized origin.
#[cfg(all(
    not(any(test, feature = "test-support")),
    any(target_os = "macos", windows)
))]
const RETIRED_REMOTE_KEY_SERVICE: &str = "io.github.hiyabye.rhythm.remote-ai";

/// Deletes the retired remote engine's API key (#226) while migration 033 can
/// still read the saved origin. The key was only ever in the OS credential
/// store. Best effort: a locked or unavailable store must not keep the profile
/// from opening, so a failure is logged and the key stays behind.
pub(in crate::storage) fn clear_retired_remote_key(connection: &rusqlite::Connection) {
    let base: Option<String> = connection
        .query_row(
            "SELECT remote_base_url FROM ai_preferences WHERE id=1",
            [],
            |row| row.get(0),
        )
        .ok()
        .flatten();
    let Some(origin) = base
        .as_deref()
        .and_then(|base| url::Url::parse(base).ok())
        .map(|url| url.origin().ascii_serialization())
        .filter(|origin| origin != "null")
    else {
        return;
    };
    if let Err(error) = delete_remote_key(&origin) {
        eprintln!("AI: 이전 원격 API 키를 삭제하지 못했습니다: {error}");
    }
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// Origins whose key a test migration deleted; tests never touch the real store.
    pub(in crate::storage) static DELETED_REMOTE_KEYS: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

// Test builds swap the credential store for the fake above, but the
// platform dependency stays linked.
#[cfg(all(feature = "test-support", any(target_os = "macos", windows)))]
use keyring as _;

#[cfg(any(test, feature = "test-support"))]
fn delete_remote_key(origin: &str) -> Result<(), String> {
    DELETED_REMOTE_KEYS.with(|keys| keys.borrow_mut().push(origin.to_owned()));
    Ok(())
}

#[cfg(all(
    not(any(test, feature = "test-support")),
    any(target_os = "macos", windows)
))]
fn delete_remote_key(origin: &str) -> Result<(), String> {
    let error = match keyring::Entry::new(RETIRED_REMOTE_KEY_SERVICE, origin)
        .map_err(|error| error.to_string())?
        .delete_credential()
    {
        Ok(()) | Err(keyring::Error::NoEntry) => return Ok(()),
        Err(error) => error.to_string(),
    };
    #[cfg(target_os = "macos")]
    return delete_with_security_tool(origin).map_err(|tool| format!("{error}; {tool}"));
    #[cfg(windows)]
    Err(error)
}

/// Every release is ad-hoc signed with a new code hash, and the keychain
/// refuses to let one binary delete an item another binary saved (-25244), so
/// the key an earlier Rhythm saved can't be deleted through `keyring`. Apple's
/// `security` tool can delete it without a prompt. Fixed arguments, no shell.
#[cfg(all(not(any(test, feature = "test-support")), target_os = "macos"))]
fn delete_with_security_tool(origin: &str) -> Result<(), String> {
    let output = std::process::Command::new("/usr/bin/security")
        .args([
            "delete-generic-password",
            "-s",
            RETIRED_REMOTE_KEY_SERVICE,
            "-a",
            origin,
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .output()
        .map_err(|error| error.to_string())?;
    // 44: no such item, so nothing is left to delete.
    match output.status.code() {
        Some(0 | 44) => Ok(()),
        _ => Err(String::from_utf8_lossy(&output.stderr).trim().to_owned()),
    }
}

/// Other hosts never had a credential store backend, so no key was saved.
#[cfg(all(
    not(any(test, feature = "test-support")),
    not(any(target_os = "macos", windows))
))]
fn delete_remote_key(_origin: &str) -> Result<(), String> {
    Ok(())
}
