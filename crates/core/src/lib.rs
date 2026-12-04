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
