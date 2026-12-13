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
