//! A test-only record of selected app calls, which can also make them fail
//! or answer the notification authorization read and request in place of the
//! OS, so the shell's view tests can reach failure paths and check that a
//! screen started no work. Compiled only for tests and the `test-support`
//! feature.

use super::App;
use crate::notification::permission::{Authorization, NotificationConnectionResult};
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
    /// `Archive::sources`, the board list.
    ArchiveSources,
    /// `Archive::start`, a source job.
    ArchiveStart,
    ArchiveLocalImage,
    /// `Calendar::todos`.
    CalendarTodos,
    /// `Calendar::overdue_todos`.
    CalendarOverdueTodos,
    /// `Calendar::notice_dates`.
    CalendarNoticeDates,
    /// `Personalization::recommendations`, 오늘's picks.
    Recommendations,
    /// `Cybercampus::tasks`.
    CybercampusTasks,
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
    request: Option<Request>,
}

/// How a scripted explicit permission request answers.
#[derive(Clone, Copy)]
enum Request {
    Answered(Authorization),
    /// The system's wait ran out with its prompt still open.
    Pending,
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
        self.test_calls.0.lock().expect("test calls").request = Some(Request::Answered(status));
    }

    /// Answers an explicit notification permission request as macOS does
    /// when its prompt is still open after the wait: pending, with the
    /// authorization read left as it is until a test scripts the user's
    /// answer with [`Self::script_permission_for_test`].
    pub fn script_permission_request_pending_for_test(&self) {
        self.test_calls.0.lock().expect("test calls").request = Some(Request::Pending);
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

    /// The scripted request result, if a test set one. An answer also
    /// becomes the scripted authorization.
    pub(super) fn scripted_request(&self) -> Option<NotificationConnectionResult> {
        let mut state = self.test_calls.0.lock().expect("test calls");
        match state.request? {
            Request::Answered(status) => {
                state.permission = Some(status);
                Some(NotificationConnectionResult::for_test(status, false))
            }
            Request::Pending => Some(NotificationConnectionResult::pending_for_test()),
        }
    }

    /// The scripted authorization, if a test set one.
    pub(super) fn scripted_permission(&self) -> Option<Authorization> {
        self.test_calls.0.lock().expect("test calls").permission
    }
}
