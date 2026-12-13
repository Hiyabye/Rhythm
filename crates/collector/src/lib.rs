//! Rhythm's server collector (#166, #174): the authoritative crawl state and
//! the crawl of the public Sogang boards. One invocation is one bounded run;
//! the R2 state round-trip, the academic calendar, menu images, embeddings and
//! publishing are added on top.
//!
//! `crawl` is the only implementation of the public-board crawl rules since
//! #178 removed the app's crawler; the app keeps the parsers, robots policy
//! and transport it fetches opened notices with.
pub mod calendar;
pub mod crawl;
pub mod embedding;
pub mod meals;
pub mod measured;
pub mod publish;
pub mod r2;
pub mod remote;
pub mod state;
pub mod workers_ai;

/// Lowercase hex, the form every stored and signed hash takes: the feed's own
/// helpers, so collector hashes match the records they end up in.
pub use rhythm_feed::manifest::{hex, sha256_hex};

/// The collector's version; skipped notices get fresh attempts when it changes.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The builder of both Cloudflare API clients (R2 and Workers AI): Rustls with
/// the Mozilla roots, HTTPS only, no redirects. reqwest's own Rustls setup
/// would need a process-wide crypto provider, and a workspace build would
/// default to native TLS.
fn cloudflare_http(timeout: std::time::Duration) -> Result<reqwest::ClientBuilder, String> {
    let tls = rhythm_sources::tls::public_config()
        .map_err(|_| "could not prepare the TLS configuration".to_string())?;
    Ok(reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(std::time::Duration::from_secs(30))
        .timeout(timeout))
}

/// The account ID becomes part of a host name (R2) or a URL path (Workers
/// AI), so only its exact form is accepted.
fn validate_account_id(account_id: &str) -> Result<(), String> {
    if account_id.len() != 32 || !account_id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("the Cloudflare account ID must be 32 hex digits".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn cloudflare_clients_offer_rustls_ring_with_http1_alpn() {
        let builder = super::cloudflare_http(std::time::Duration::from_secs(1)).unwrap();
        rhythm_sources::test_support::client_hello(builder)
            .await
            .assert_rustls_ring(&["http/1.1"]);
    }
}
