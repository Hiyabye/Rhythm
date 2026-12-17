//! The `proactive` extension's 알림·백그라운드 pane: scheduler and notification
//! settings, notification history, and the operating system's notification
//! authorization. The desktop shell manages the pane's lifecycle switches.

use super::App;
use crate::{
    extensions::PROACTIVE,
    notification::permission::{self, Authorization, NotificationConnectionResult},
    proactive::{preserve_lifecycle_settings, snapshot, ProactiveSnapshot},
    storage::{
        proactive::{ProactiveHistoryItem, ProactiveSettings},
        Store,
    },
};

pub struct Proactive<'a>(pub(super) &'a App);

impl Proactive<'_> {
    /// The settings, scheduler state and recent history, with a notice
    /// click that arrived before the UI subscribed (taken once).
    pub async fn snapshot(&self) -> Result<ProactiveSnapshot, String> {
        self.with_on(|s, app| snapshot(s, app.proactive.take_activation()?))
            .await
    }

    /// How often the scheduler checks an app-collected source (Cybercampus)
    /// by itself, in minutes: `None` while it does not, with the scheduler
    /// off or paused or the source's task off (#769).
    pub async fn source_check_interval(&self, source_id: &str) -> Result<Option<u32>, String> {
        let task_id = crate::proactive::scheduler::source_task_id(source_id);
        self.with_on(move |s, _| {
            let prefs = s.proactive_effective_settings()?;
            if !prefs.scheduler_enabled || prefs.scheduler_paused {
                return Ok(None);
            }
            Ok(s.proactive_task(&task_id)?
                .filter(|task| task.enabled)
                .map(|task| task.interval_minutes))
        })
        .await
    }

    /// Saves the notification and scheduler settings. The lifecycle ones keep
    /// their stored values: they have their own commands.
    pub async fn save(&self, settings: ProactiveSettings) -> Result<ProactiveSnapshot, String> {
        #[cfg(any(test, feature = "test-support"))]
        self.0.test_call(super::TestCall::ProactiveSave)?;
        self.with_on(move |s, app| {
            let persisted_settings = s.proactive_settings()?;
            let settings = preserve_lifecycle_settings(settings, &persisted_settings);
            s.proactive_save_settings(&settings)?;
            snapshot(s, app.proactive.take_activation()?)
        })
        .await
    }

    pub async fn history(&self, limit: Option<usize>) -> Result<Vec<ProactiveHistoryItem>, String> {
        #[cfg(any(test, feature = "test-support"))]
        self.0.test_call(super::TestCall::ProactiveHistory)?;
        self.with_on(move |s, _| s.proactive_history(limit.unwrap_or(50)))
            .await
    }

    /// Clears the shown history; rate accounting and dedupe stay.
    pub async fn clear_history(&self) -> Result<ProactiveSnapshot, String> {
        #[cfg(any(test, feature = "test-support"))]
        self.0.test_call(super::TestCall::ProactiveClearHistory)?;
        self.with_on(|s, app| {
            s.proactive_clear_history()?;
            snapshot(s, app.proactive.take_activation()?)
        })
        .await
    }

    /// The operating system's notification authorization, without prompting.
    pub async fn authorization(&self) -> Result<Authorization, String> {
        self.with_on(|_, _| Ok(())).await?;
        #[cfg(any(test, feature = "test-support"))]
        {
            self.0
                .test_call(super::TestCall::NotificationAuthorization)?;
            if let Some(status) = self.0.scripted_permission() {
                return Ok(status);
            }
        }
        Ok(permission::notification_authorization_status().await)
    }

    /// Only for an explicit user action: macOS asks for authorization, Windows
    /// checks the installed connection and sends one test notification. No
    /// lease is held while the system prompt is open, so backup, restore and
    /// updates never wait for it. A macOS prompt left unanswered past the
    /// wait comes back as `answer_pending`.
    pub async fn request_permission(&self) -> Result<NotificationConnectionResult, String> {
        self.with_on(|_, _| Ok(())).await?;
        #[cfg(any(test, feature = "test-support"))]
        {
            self.0.test_call(super::TestCall::NotificationRequest)?;
            if let Some(result) = self.0.scripted_request() {
                return Ok(result);
            }
        }
        permission::request_permission().await
    }

    /// Runs `operation` under a shared lease and the Store lock, refused while
    /// the extension is off.
    async fn with_on<T>(
        &self,
        operation: impl FnOnce(&Store, &App) -> Result<T, String>,
    ) -> Result<T, String> {
        let app = self.0;
        app.with_extension(PROACTIVE, |s| operation(s, app)).await
    }
}
