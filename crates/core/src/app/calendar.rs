//! The 캘린더 page: todos, notice dates for a range, its two switches, the
//! `.ics` export and a clicked reminder's day. The page belongs to the
//! `calendar` extension, and the week pane (`week`) shares the notice dates.

use super::App;
use crate::{
    calendar_export::{self, CalendarExport},
    extensions::{CALENDAR, WEEK},
    storage::{
        calendar::{CalendarTodo, TodoInput},
        notice_dates::CalendarNoticeDates,
        with_store,
    },
};
use std::path::Path;

/// How many overdue todos 오늘 carries in; the calendar still lists them all.
const OVERDUE_TODOS: usize = 50;

pub struct Calendar<'a>(pub(super) &'a App);

/// Mirrors synthetic school events through the same snapshot path used by sync.
#[cfg(any(test, feature = "test-support"))]
pub fn seed_academic_events_for_test(
    store: &crate::storage::Store,
    events: &[crate::storage::notice_dates::CalendarEvent],
) -> Result<(), String> {
    use rhythm_feed::record::{Entry, Event, Record};

    let entries: Vec<_> = events
        .iter()
        .enumerate()
        .map(|(index, event)| Entry {
            seq: index as u64 + 1,
            record: Some(Record::Event(Event {
                calendar_id: event.calendar_id.clone(),
                uid: event.uid.clone(),
                title: event.title.clone(),
                start_day: event.start_day.clone(),
                end_day: event.end_day.clone(),
            })),
        })
        .collect();
    store.feed_apply_snapshot(entries.len() as u64, &entries, &[])?;
    Ok(())
}

impl Calendar<'_> {
    /// Records the pending activation and sends the event as an OS click would.
    #[cfg(any(test, feature = "test-support"))]
    pub fn click_reminder_for_test(&self, day: &str) {
        self.0.proactive.set_reminder_activation(day);
        self.0
            .ui
            .emit(crate::shell::Event::ReminderClicked(day.into()));
    }

    /// Todos dated `from` through `to`, at most 62 days.
    pub async fn todos(&self, from: &str, to: &str) -> Result<Vec<CalendarTodo>, String> {
        #[cfg(any(test, feature = "test-support"))]
        self.0.test_call(super::TestCall::CalendarTodos)?;
        let _lease = self.0.operation_gate.shared().await?;
        with_store(&self.0.store, |s| {
            s.calendar_on()?;
            s.calendar_todos(from, to)
        })
    }

    /// Undone todos dated before `today`, at most
    /// [`OVERDUE_TODOS`](self::OVERDUE_TODOS), nearest first in date order,
    /// for 오늘's carried-over work.
    pub async fn overdue_todos(&self, today: &str) -> Result<Vec<CalendarTodo>, String> {
        #[cfg(any(test, feature = "test-support"))]
        self.0.test_call(super::TestCall::CalendarOverdueTodos)?;
        let _lease = self.0.operation_gate.shared().await?;
        with_store(&self.0.store, |s| {
            s.calendar_on()?;
            s.calendar_overdue_todos(today, OVERDUE_TODOS)
        })
    }

    /// Dates found in notice text for the range: saved notices' dates, plus
    /// every notice's deadlines when the user turned that on, and the academic
    /// calendar while it is shown. The week pane reads them too, so either
    /// extension opens this.
    pub async fn notice_dates(&self, from: &str, to: &str) -> Result<CalendarNoticeDates, String> {
        #[cfg(any(test, feature = "test-support"))]
        self.0.test_call(super::TestCall::CalendarNoticeDates)?;
        let _lease = self.0.operation_gate.shared().await?;
        with_store(&self.0.store, |s| {
            if !s.enabled(CALENDAR)? && !s.enabled(WEEK)? {
                return Err("캘린더와 앞으로 7일 확장 기능이 모두 꺼져 있습니다.".into());
            }
            s.calendar_notice_dates(from, to)
        })
    }

    pub async fn set_all_deadlines(&self, enabled: bool) -> Result<(), String> {
        let _lease = self.0.operation_gate.shared().await?;
        with_store(&self.0.store, |s| {
            s.calendar_on()?;
            s.set_calendar_all_deadlines(enabled)
        })
    }

    /// Shows or hides the academic calendar (학사 일정) layer (#319).
    pub async fn set_academic(&self, enabled: bool) -> Result<(), String> {
        let _lease = self.0.operation_gate.shared().await?;
        with_store(&self.0.store, |s| {
            s.calendar_on()?;
            s.set_calendar_academic(enabled)
        })
    }

    // The store refuses every todo write while the extension is off.
    pub async fn create_todo(&self, todo: &TodoInput) -> Result<CalendarTodo, String> {
        let _lease = self.0.operation_gate.shared().await?;
        with_store(&self.0.store, |s| s.calendar_create_todo(todo))
    }

    pub async fn update_todo(&self, id: i64, todo: &TodoInput) -> Result<CalendarTodo, String> {
        let _lease = self.0.operation_gate.shared().await?;
        with_store(&self.0.store, |s| s.calendar_update_todo(id, todo))
    }

    pub async fn set_todo_done(&self, id: i64, done: bool) -> Result<CalendarTodo, String> {
        let _lease = self.0.operation_gate.shared().await?;
        with_store(&self.0.store, |s| s.calendar_set_todo_done(id, done))
    }

    pub async fn delete_todo(&self, id: i64) -> Result<(), String> {
        let _lease = self.0.operation_gate.shared().await?;
        with_store(&self.0.store, |s| s.calendar_delete_todo(id))
    }

    /// Writes the `.ics` file to the path the user picked in the shell's save
    /// dialog.
    pub async fn export(&self, destination: &Path) -> Result<CalendarExport, String> {
        let _lease = self.0.operation_gate.shared().await?;
        with_store(&self.0.store, |s| s.calendar_on())?;
        calendar_export::export(&self.0.store, destination, self.0.user_agent).await
    }

    /// One-shot fallback for a reminder click that arrived before the UI
    /// subscribed to [`Event::ReminderClicked`](crate::shell::Event): the
    /// todo's day while the calendar is still on.
    pub async fn reminder_activation(&self) -> Result<Option<String>, String> {
        let app = self.0;
        let _lease = app.operation_gate.shared().await?;
        with_store(&app.store, |s| {
            let day = app.proactive.take_reminder_activation()?;
            Ok(day.filter(|_| s.enabled(CALENDAR).unwrap_or(false)))
        })
    }
}
