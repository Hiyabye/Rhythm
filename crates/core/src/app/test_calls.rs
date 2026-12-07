//! A test-only record of selected app calls, which can also make them fail
//! or answer the notification authorization read and request in place of the
//! OS, so the shell's view tests can reach failure paths and check that a
//! screen started no work. Compiled only for tests and the `test-support`
//! feature.

use super::App;
use crate::notification::permission::Authorization;
use std::{collections::HashMap, sync::Mutex};

/// An app call a test can count or make fail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TestCall {
    /// `Archive::query` and `Archive::ranked_query`.
    ArchiveQuery,
    /// `Archive::ranked_query` alone.
    ArchiveRankedQuery,
    /// `Archive::set_state` (read and saved state).
    ArchiveState,
    ArchiveSubscribe,
    /// `Archive::start`, a source job.
    ArchiveStart,
    ArchiveLocalImage,
    FeedStatus,
    FeedSync,
    AiInstall,
    AiSetModelDirectory,
    CompleteOnboarding,
    /// `Settings::snapshot`, the read behind every settings load.
    SettingsSnapshot,
    SaveInterest,
    SaveProfile,
    ProactiveSave,
    ProactiveHistory,
    ProactiveClearHistory,
    RestoreSupport,
    BackupRestore,
    NotificationAuthorization,
    NotificationRequest,
}

#[derive(Default)]
pub(super) struct TestCalls(Mutex<State>);

#[derive(Default)]
struct State {
    counts: HashMap<TestCall, u32>,
    failing: HashMap<TestCall, String>,
    permission: Option<Authorization>,
    request: Option<Authorization>,
}

impl App {
    /// Makes `call` fail with `error` from now on, or, with `None`, succeed
    /// again. A failing call returns before it changes anything.
    pub fn fail_for_test(&self, call: TestCall, error: Option<&str>) {
        let mut state = self.test_calls.0.lock().expect("test calls");
        match error {
            Some(error) => state.failing.insert(call, error.to_owned()),
            None => state.failing.remove(&call),
        };
    }

    /// How often `call` ran, failed calls included.
    pub fn calls_for_test(&self, call: TestCall) -> u32 {
        let state = self.test_calls.0.lock().expect("test calls");
        state.counts.get(&call).copied().unwrap_or(0)
    }

    /// Answers the notification authorization read in place of the OS.
    pub fn script_permission_for_test(&self, status: Authorization) {
        self.test_calls.0.lock().expect("test calls").permission = Some(status);
    }

    /// Answers an explicit notification permission request with `status` in
    /// place of the OS, which the authorization read then reports too, as
    /// the OS would after its prompt.
    pub fn script_permission_request_for_test(&self, status: Authorization) {
        self.test_calls.0.lock().expect("test calls").request = Some(status);
    }

    /// Records `call`, and fails it when a test asked for that.
    pub(super) fn test_call(&self, call: TestCall) -> Result<(), String> {
        let mut state = self.test_calls.0.lock().expect("test calls");
        *state.counts.entry(call).or_default() += 1;
        match state.failing.get(&call) {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }

    /// The scripted request answer, if a test set one, which also becomes
    /// the scripted authorization.
    pub(super) fn scripted_request(&self) -> Option<Authorization> {
        let mut state = self.test_calls.0.lock().expect("test calls");
        let status = state.request?;
        state.permission = Some(status);
        Some(status)
    }

    /// The scripted authorization, if a test set one.
    pub(super) fn scripted_permission(&self) -> Option<Authorization> {
        self.test_calls.0.lock().expect("test calls").permission
    }
}
