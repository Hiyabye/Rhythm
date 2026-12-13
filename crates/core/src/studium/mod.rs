pub mod controller;
pub mod jobs;
#[cfg(test)]
mod live_tests;
pub mod model;
pub mod network;
pub mod notification;
pub mod parser;
pub mod rooms;

/// How often a waiting seat check, timer or alert looks at its cancel flag.
const CANCEL_POLL: std::time::Duration = std::time::Duration::from_millis(25);
