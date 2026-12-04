pub mod controller;
pub mod jobs;
#[cfg(test)]
mod live_tests;
pub mod model;
pub mod network;
pub mod notification;
pub mod parser;
pub mod rooms;

pub async fn cancelled(cancel: &std::sync::atomic::AtomicBool) {
    crate::job::cancelled(cancel, std::time::Duration::from_millis(25)).await;
}
