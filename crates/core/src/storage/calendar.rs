//! Todos the user makes on the calendar. `day` and `time` are local wall-clock
//! values; they never leave this device. A todo made from a notice keeps a
//! link to it (`document_id`), shown only while the notice is outside 휴지통.
//! An optional reminder (#189) is sent through the native notification path
//! while Rhythm is open; see [`Store::calendar_due_reminders`].
use super::{is_sha256_hex, token_digest};
use super::{proactive, Store};
use crate::time;
use jiff::{
    civil::{Date, DateTime, Time},
    tz::TimeZone,
    SignedDuration, ToSpan,
};
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

const MAX_TITLE: usize = 200;
const MAX_MEMO: usize = 2000;
const MAX_TODOS: i64 = 5000;
/// A month grid shows at most six weeks.
const MAX_RANGE_DAYS: i64 = 62;
/// Minutes before a timed todo's time; an untimed todo counts from 09:00 of its
/// day and offers only the same morning or the morning before.
const TIMED_REMINDERS: [i64; 5] = [0, 10, 30, 60, 1440];
const UNTIMED_REMINDERS: [i64; 2] = [0, 1440];
const UNTIMED_REMINDER_HOUR: i8 = 9;
/// Click tokens kept at once; a new reminder replaces the one that expires first.
const MAX_REMINDER_TOKENS: i64 = 64;
/// A click token lasts until the end of its todo's day, and at least this long.
const MIN_REMINDER_TOKEN_SECONDS: i64 = 1800;
const MAX_DUE_REMINDERS: usize = 50;
/// How long after its time a "제시간" reminder is still sent: the scheduler wakes
/// every 15 seconds, and a quiet-hours or rate-limit hold retries on later passes.
const ON_TIME_GRACE_MINUTES: i64 = 5;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CalendarTodo {
    pub id: i64,
    pub title: String,
    pub day: String,
    pub time: Option<String>,
    pub memo: String,
    pub done: bool,
    pub document_id: Option<i64>,
    pub reminder_minutes: Option<i64>,
}
#[derive(Clone, Debug, Default, Deserialize)]
pub struct TodoInput {
    pub title: String,
    pub day: String,
    pub time: Option<String>,
    #[serde(default)]
    pub memo: String,
    /// Read only when the todo is created; editing keeps the link it has.
    #[serde(default)]
    pub document_id: Option<i64>,
    #[serde(default)]
    pub reminder_minutes: Option<i64>,
}
/// A reminder whose moment has come for a todo still ahead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DueReminder {
    pub todo_id: i64,
    pub title: String,
    pub day: String,
    pub time: Option<String>,
    pub minutes: i64,
}

/// Days since 1970-01-01 of a valid `YYYY-MM-DD`, or `None`.
pub(super) fn day_number(value: &str) -> Option<i64> {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let digits = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = &value[range];
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let date = Date::new(
        digits(0..4)?.try_into().ok()?,
        digits(5..7)?.try_into().ok()?,
        digits(8..10)?.try_into().ok()?,
    )
    .ok()?;
    let days = i64::from((date - Date::constant(1970, 1, 1)).get_days());
    (days >= 0).then_some(days)
}
/// `HH:MM` on a 24-hour clock.
pub(super) fn valid_time(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 5
        && bytes[2] == b':'
        && value[..2].parse::<u8>().is_ok_and(|hour| hour < 24)
        && value[3..].parse::<u8>().is_ok_and(|minute| minute < 60)
        && bytes
            .iter()
            .enumerate()
            .all(|(i, b)| i == 2 || b.is_ascii_digit())
}
fn validated(input: &TodoInput) -> Result<(String, Option<&str>, String), String> {
    let title = input.title.trim();
    if title.is_empty() || title.chars().count() > MAX_TITLE {
        return Err(format!(
            "할 일 제목은 1자에서 {MAX_TITLE}자 사이로 입력해 주세요."
        ));
    }
    if day_number(&input.day).is_none() {
        return Err("할 일 날짜를 확인해 주세요.".into());
    }
    let time = input.time.as_deref().filter(|time| !time.is_empty());
    if time.is_some_and(|time| !valid_time(time)) {
        return Err("할 일 시간을 확인해 주세요.".into());
    }
    let memo = input.memo.trim();
    if memo.chars().count() > MAX_MEMO {
        return Err(format!("메모는 {MAX_MEMO}자 이하로 입력해 주세요."));
    }
    let allowed: &[i64] = if time.is_some() {
        &TIMED_REMINDERS
    } else {
        &UNTIMED_REMINDERS
    };
    if input
        .reminder_minutes
        .is_some_and(|minutes| !allowed.contains(&minutes))
    {
        return Err("할 일 알림 시점을 확인해 주세요.".into());
    }
    Ok((title.to_owned(), time, memo.to_owned()))
}

/// When the reminder is due and until when it still helps: a timed todo's own
/// time (a few minutes after it for an on-time reminder), or the end of an
/// untimed todo's day. A reminder missed while Rhythm was closed is still sent
/// late within that window, never after it.
fn reminder_window(day: &str, time: Option<&str>, minutes: i64) -> Option<(DateTime, DateTime)> {
    let day: Date = day.parse().ok()?;
    let (anchor, until) = match time {
        Some(at) => {
            let at = day.to_datetime(at.parse::<Time>().ok()?);
            // An on-time reminder would otherwise have an empty window.
            let grace = if minutes == 0 {
                ON_TIME_GRACE_MINUTES
            } else {
                0
            };
            (at, at.checked_add(SignedDuration::from_mins(grace)).ok()?)
        }
        None => (
            day.at(UNTIMED_REMINDER_HOUR, 0, 0, 0),
            day.tomorrow().ok()?.to_datetime(Time::midnight()),
        ),
    };
    let from = anchor
        .checked_sub(SignedDuration::from_mins(minutes))
        .ok()?;
    Some((from, until))
}
fn due_reminder(row: &Row, now: DateTime) -> rusqlite::Result<Option<DueReminder>> {
    let reminder = DueReminder {
        todo_id: row.get(0)?,
        title: row.get(1)?,
        day: row.get(2)?,
        time: row.get(3)?,
        minutes: row.get(4)?,
    };
    Ok(
        reminder_window(&reminder.day, reminder.time.as_deref(), reminder.minutes)
            .filter(|(from, until)| *from <= now && now < *until)
            .map(|_| reminder),
    )
}
const REMINDER_COLUMNS: &str = "id,title,day,time,reminder_minutes FROM calendar_todos
    WHERE NOT done AND reminder_minutes IS NOT NULL AND NOT reminder_sent";
/// The end of a todo's local day, as a stored UTC timestamp: when its
/// reminder's click token stops opening the day. `None` for a day that is not
/// a date or whose midnight does not exist locally even an hour later.
fn day_end_utc(day: &str) -> Option<String> {
    day_end_utc_in(day, &TimeZone::system())
}
fn day_end_utc_in(day: &str, zone: &TimeZone) -> Option<String> {
    let midnight = day
        .parse::<Date>()
        .ok()?
        .tomorrow()
        .ok()?
        .to_datetime(Time::midnight());
    // A clock change can skip local midnight; then the day ends an hour later.
    // A repeated midnight ends the day at its first occurrence.
    let end = time::earliest(zone, midnight).or_else(|| {
        let later = midnight.checked_add(SignedDuration::from_hours(1)).ok()?;
        time::earliest(zone, later)
    })?;
    Some(end.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
}
fn todo(row: &Row) -> rusqlite::Result<CalendarTodo> {
    Ok(CalendarTodo {
        id: row.get(0)?,
        title: row.get(1)?,
        day: row.get(2)?,
        time: row.get(3)?,
        memo: row.get(4)?,
        done: row.get(5)?,
        document_id: row.get(6)?,
        reminder_minutes: row.get(7)?,
    })
}
// A trashed notice hides its link; restoring the notice brings it back.
const COLUMNS: &str = "id,title,day,time,memo,done,
    CASE WHEN EXISTS(SELECT 1 FROM trashed_documents trash WHERE trash.document_id=calendar_todos.document_id)
      THEN NULL ELSE document_id END AS document_id,reminder_minutes";
const PLAIN_COLUMNS: &str = "id,title,day,time,memo,done,document_id,reminder_minutes";
const NOT_FOUND: &str = "할 일을 찾을 수 없습니다. 이미 삭제되었을 수 있습니다.";

impl Store {
    /// Refuses while the 캘린더 extension is off: its todos are kept, but they
    /// cannot change and its page's reads and switches are closed.
    pub(crate) fn calendar_on(&self) -> Result<(), String> {
        if self.enabled(crate::extensions::CALENDAR)? {
            Ok(())
        } else {
            Err("캘린더 확장 기능이 꺼져 있습니다.".into())
        }
    }
    /// Todos dated `from` through `to`, untimed first within a day.
    pub fn calendar_todos(&self, from: &str, to: &str) -> Result<Vec<CalendarTodo>, String> {
        let span = day_number(from)
            .zip(day_number(to))
            .map(|(from, to)| to - from)
            .filter(|span| (0..=MAX_RANGE_DAYS).contains(span));
        if span.is_none() {
            return Err("달력 범위를 확인해 주세요.".into());
        }
        let mut statement = self
            .connection
            .prepare(&format!(
                "SELECT {COLUMNS} FROM calendar_todos WHERE day BETWEEN ?1 AND ?2
                 ORDER BY day, time IS NOT NULL, time, id"
            ))
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([from, to], todo)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    }
    /// Undone todos dated before `before`, at most `limit` of them: the
    /// latest days are kept and the result is in day and time order. A bounded
    /// read for 오늘, which carries overdue todos into today.
    pub fn calendar_overdue_todos(
        &self,
        before: &str,
        limit: usize,
    ) -> Result<Vec<CalendarTodo>, String> {
        if day_number(before).is_none() {
            return Err("달력 범위를 확인해 주세요.".into());
        }
        let limit = i64::try_from(limit).unwrap_or(i64::MAX).min(MAX_TODOS);
        let mut statement = self
            .connection
            .prepare(&format!(
                "SELECT {PLAIN_COLUMNS} FROM (
                     SELECT {COLUMNS} FROM calendar_todos
                     WHERE NOT done AND day < ?1
                     ORDER BY day DESC, time IS NULL, time DESC, id DESC
                     LIMIT ?2
                 )
                 ORDER BY day, time IS NOT NULL, time, id"
            ))
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map(params![before, limit], todo)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    }
    /// Every todo not done yet, whatever its day, for the ICS export.
    pub fn calendar_open_todos(&self) -> Result<Vec<CalendarTodo>, String> {
        let mut statement = self
            .connection
            .prepare(&format!(
                "SELECT {COLUMNS} FROM calendar_todos WHERE NOT done
                 ORDER BY day, time IS NOT NULL, time, id"
            ))
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([], todo)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    }
    fn calendar_todo(&self, id: i64) -> Result<CalendarTodo, String> {
        self.connection
            .query_row(
                &format!("SELECT {COLUMNS} FROM calendar_todos WHERE id=?1"),
                [id],
                todo,
            )
            .optional()
            .map_err(|e| e.to_string())?
            .ok_or_else(|| NOT_FOUND.into())
    }
    pub fn calendar_create_todo(&self, input: &TodoInput) -> Result<CalendarTodo, String> {
        self.calendar_on()?;
        let (title, time, memo) = validated(input)?;
        let count: i64 = self
            .connection
            .query_row("SELECT COUNT(*) FROM calendar_todos", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if count >= MAX_TODOS {
            return Err(format!(
                "할 일은 {MAX_TODOS}개까지 저장할 수 있습니다. 지난 할 일을 지워 주세요."
            ));
        }
        if let Some(document) = input.document_id {
            let exists = self
                .connection
                .query_row(
                    &format!(
                        "SELECT 1 FROM documents d WHERE d.id=?1 AND {}",
                        super::trash::NOT_TRASHED
                    ),
                    [document],
                    |_| Ok(()),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            if exists.is_none() {
                return Err(
                    "연결할 공지를 찾을 수 없습니다. 휴지통으로 옮겼거나 삭제했을 수 있습니다."
                        .into(),
                );
            }
        }
        self.connection
            .execute(
                "INSERT INTO calendar_todos(title,day,time,memo,document_id,reminder_minutes)
                 VALUES(?1,?2,?3,?4,?5,?6)",
                params![
                    title,
                    input.day,
                    time,
                    memo,
                    input.document_id,
                    input.reminder_minutes
                ],
            )
            .map_err(|e| e.to_string())?;
        self.calendar_todo(self.connection.last_insert_rowid())
    }
    pub fn calendar_update_todo(&self, id: i64, input: &TodoInput) -> Result<CalendarTodo, String> {
        self.calendar_on()?;
        let (title, time, memo) = validated(input)?;
        let changed = self
            .connection
            .execute(
                // Moving the todo or changing its reminder rearms the reminder.
                "UPDATE calendar_todos SET title=?2,day=?3,time=?4,memo=?5,reminder_minutes=?6,
                   reminder_sent=reminder_sent AND day=?3 AND time IS ?4 AND reminder_minutes IS ?6,
                   updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=?1",
                params![id, title, input.day, time, memo, input.reminder_minutes],
            )
            .map_err(|e| e.to_string())?;
        if changed == 0 {
            return Err(NOT_FOUND.into());
        }
        self.calendar_todo(id)
    }
    pub fn calendar_set_todo_done(&self, id: i64, done: bool) -> Result<CalendarTodo, String> {
        self.calendar_on()?;
        let changed = self
            .connection
            .execute(
                "UPDATE calendar_todos SET done=?2,
                   updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=?1",
                params![id, done],
            )
            .map_err(|e| e.to_string())?;
        if changed == 0 {
            return Err(NOT_FOUND.into());
        }
        self.calendar_todo(id)
    }
    /// Reminders due at local `now`, while the 캘린더 extension and notifications
    /// are on. A sent reminder stays latched until the todo moves.
    pub fn calendar_due_reminders(&self, now: DateTime) -> Result<Vec<DueReminder>, String> {
        if !self.reminders_allowed()? {
            return Ok(Vec::new());
        }
        // The earliest reminder is a day ahead, and an on-time one stays due for
        // a few minutes after its moment, which can fall just before midnight.
        let today = now.date();
        let mut statement = self
            .connection
            .prepare(&format!(
                "SELECT {REMINDER_COLUMNS} AND day BETWEEN ?1 AND ?2
                 ORDER BY day, time IS NULL, time, id"
            ))
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map(
                [(today - 1.day()).to_string(), (today + 1.day()).to_string()],
                |row| due_reminder(row, now),
            )
            .map_err(|e| e.to_string())?
            .filter_map(Result::transpose)
            .take(MAX_DUE_REMINDERS)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    }
    fn reminders_allowed(&self) -> Result<bool, String> {
        Ok(self.enabled(crate::extensions::CALENDAR)?
            && self.proactive_effective_settings()?.notifications_enabled)
    }
    /// The final check before the OS handoff, under the same Store boundary:
    /// rechecks the todo, quiet hours and the shared rate limit, then records the
    /// attempt, the click token and the latch together. A reminder held back here
    /// stays due, so it goes out on a later pass while the todo is still ahead.
    /// The click token lasts until the end of the todo's local day, and at
    /// least 30 minutes, since a toast can wait in the notification center.
    pub fn calendar_reminder_reserve(
        &self,
        todo_id: i64,
        token: &str,
        now: DateTime,
    ) -> Result<Option<DueReminder>, String> {
        if !is_sha256_hex(token) {
            return Err("알림 활성화 정보가 올바르지 않습니다.".into());
        }
        if !self.reminders_allowed()?
            || self
                .proactive_effective_settings()?
                .quiet_hours
                .contains(self.proactive_local_minutes()?)
        {
            return Ok(None);
        }
        let transaction = self
            .connection
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let reminder = transaction
            .query_row(
                &format!("SELECT {REMINDER_COLUMNS} AND id=?1"),
                [todo_id],
                |row| due_reminder(row, now),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .flatten();
        let Some(reminder) = reminder else {
            return Ok(None);
        };
        let watermark = proactive::advance_delivery_clock(&transaction)?;
        transaction
            .execute(
                "DELETE FROM calendar_reminder_tokens WHERE expires_at<=?1",
                [&watermark],
            )
            .map_err(|e| e.to_string())?;
        if proactive::delivery_attempt_count(&transaction, &watermark, 600)?
            >= i64::from(proactive::MAX_DELIVERY_ATTEMPTS)
        {
            transaction.commit().map_err(|e| e.to_string())?;
            return Ok(None);
        }
        // A token can last for days, so a full set gives up its oldest click
        // rather than hold the new reminder back.
        let tokens: i64 = transaction
            .query_row("SELECT COUNT(*) FROM calendar_reminder_tokens", [], |row| {
                row.get(0)
            })
            .map_err(|e| e.to_string())?;
        transaction
            .execute(
                "DELETE FROM calendar_reminder_tokens WHERE token_hash IN (
                   SELECT token_hash FROM calendar_reminder_tokens
                   ORDER BY expires_at,created_at LIMIT ?1)",
                [(tokens + 1 - MAX_REMINDER_TOKENS).max(0)],
            )
            .map_err(|e| e.to_string())?;
        transaction
            .execute(
                "INSERT INTO calendar_reminder_tokens(token_hash,todo_id,expires_at,created_at)
                 VALUES(?1,?2,MAX(strftime('%Y-%m-%dT%H:%M:%fZ',?3,?4),COALESCE(?5,'')),?3)",
                params![
                    token_digest(token),
                    todo_id,
                    watermark,
                    format!("+{MIN_REMINDER_TOKEN_SECONDS} seconds"),
                    day_end_utc(&reminder.day),
                ],
            )
            .map_err(|e| e.to_string())?;
        transaction
            .execute(
                "INSERT INTO calendar_reminder_attempts(attempted_at) VALUES(?1)",
                [&watermark],
            )
            .map_err(|e| e.to_string())?;
        transaction
            .execute(
                "UPDATE calendar_todos SET reminder_sent=1 WHERE id=?1",
                [todo_id],
            )
            .map_err(|e| e.to_string())?;
        transaction.commit().map_err(|e| e.to_string())?;
        Ok(Some(reminder))
    }
    /// A clicked reminder's one-use token: the todo's current day, or `None`
    /// when the token is unknown, expired or used, or the calendar or
    /// notifications were turned off since.
    pub fn calendar_reminder_consume(&self, token: &str) -> Result<Option<String>, String> {
        if !is_sha256_hex(token) {
            return Ok(None);
        }
        let transaction = self
            .connection
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let watermark = proactive::advance_delivery_clock(&transaction)?;
        transaction
            .execute(
                "DELETE FROM calendar_reminder_tokens WHERE expires_at<=?1",
                [&watermark],
            )
            .map_err(|e| e.to_string())?;
        let day: Option<String> = transaction
            .query_row(
                "SELECT t.day FROM calendar_reminder_tokens r JOIN calendar_todos t ON t.id=r.todo_id
                 WHERE r.token_hash=?1",
                [token_digest(token)],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        transaction
            .execute(
                "DELETE FROM calendar_reminder_tokens WHERE token_hash=?1",
                [token_digest(token)],
            )
            .map_err(|e| e.to_string())?;
        let allowed = self.reminders_allowed()?;
        transaction.commit().map_err(|e| e.to_string())?;
        Ok(day.filter(|_| allowed))
    }
    /// Deleting a todo that is already gone succeeds, so a repeated click is harmless.
    pub fn calendar_delete_todo(&self, id: i64) -> Result<(), String> {
        self.calendar_on()?;
        self.connection
            .execute("DELETE FROM calendar_todos WHERE id=?1", [id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[cfg(test)]
mod reminder_tests;
#[cfg(test)]
mod tests {
    use super::*;

    fn open(path: &std::path::Path) -> Store {
        let store = Store::open(path).unwrap();
        store
            .set_enabled(crate::extensions::CALENDAR, true)
            .unwrap();
        store
    }
    fn input(title: &str, day: &str, time: Option<&str>) -> TodoInput {
        TodoInput {
            title: title.into(),
            day: day.into(),
            time: time.map(Into::into),
            memo: String::new(),
            document_id: None,
            reminder_minutes: None,
        }
    }

    #[test]
    fn todos_persist_in_day_order_and_survive_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("rhythm.db");
        {
            let store = open(&path);
            store
                .calendar_create_todo(&input("저녁 약속", "2026-11-10", Some("18:30")))
                .unwrap();
            let morning = store
                .calendar_create_todo(&input("  보고서 제출  ", "2026-11-10", Some("09:00")))
                .unwrap();
            assert_eq!(morning.title, "보고서 제출");
            store
                .calendar_create_todo(&input("하루 종일", "2026-11-10", None))
                .unwrap();
            store
                .calendar_create_todo(&input("다음 달", "2026-12-01", Some("")))
                .unwrap();
            store.calendar_set_todo_done(morning.id, true).unwrap();
        }
        let store = Store::open(&path).unwrap();
        let todos = store.calendar_todos("2026-11-01", "2026-11-30").unwrap();
        assert_eq!(
            todos
                .iter()
                .map(|t| (t.title.as_str(), t.time.as_deref(), t.done))
                .collect::<Vec<_>>(),
            [
                ("하루 종일", None, false),
                ("보고서 제출", Some("09:00"), true),
                ("저녁 약속", Some("18:30"), false),
            ]
        );
        let december = store.calendar_todos("2026-12-01", "2026-12-01").unwrap();
        assert_eq!(december[0].time, None, "an empty time is stored as untimed");
    }

    #[test]
    fn open_todos_cover_every_day_and_leave_out_done_ones() {
        let directory = tempfile::tempdir().unwrap();
        let store = open(&directory.path().join("rhythm.db"));
        let later = store
            .calendar_create_todo(&input("내년", "2027-03-02", None))
            .unwrap();
        let done = store
            .calendar_create_todo(&input("끝남", "2026-11-10", None))
            .unwrap();
        store.calendar_set_todo_done(done.id, true).unwrap();
        let past = store
            .calendar_create_todo(&input("지난 일", "2025-01-05", Some("08:00")))
            .unwrap();
        assert_eq!(store.calendar_open_todos().unwrap(), [past, later]);
    }

    #[test]
    fn overdue_todos_are_bounded_to_earlier_days_and_keep_their_order() {
        let directory = tempfile::tempdir().unwrap();
        let store = open(&directory.path().join("rhythm.db"));
        let oldest = store
            .calendar_create_todo(&input("가장 오래된 일", "2025-01-04", Some("08:00")))
            .unwrap();
        let untimed = store
            .calendar_create_todo(&input("시간 없는 일", "2025-01-05", None))
            .unwrap();
        let evening = store
            .calendar_create_todo(&input("저녁 일", "2025-01-05", Some("18:00")))
            .unwrap();
        let done = store
            .calendar_create_todo(&input("끝낸 일", "2025-01-05", Some("09:00")))
            .unwrap();
        store.calendar_set_todo_done(done.id, true).unwrap();
        let today = store
            .calendar_create_todo(&input("오늘 일", "2025-01-06", None))
            .unwrap();
        let future = store
            .calendar_create_todo(&input("내일 일", "2025-01-07", None))
            .unwrap();
        // The latest days are kept: day 5 first, then the one from day 4.
        assert_eq!(
            store.calendar_overdue_todos("2025-01-06", 2).unwrap(),
            [untimed.clone(), evening.clone()]
        );
        assert_eq!(
            store.calendar_overdue_todos("2025-01-06", 10).unwrap(),
            [oldest, untimed, evening]
        );
        let limited = store.calendar_overdue_todos("2025-01-06", 1).unwrap();
        assert_eq!(limited.len(), 1);
        assert_ne!(limited[0].id, today.id);
        assert_ne!(limited[0].id, future.id);
        assert!(store
            .calendar_overdue_todos("2025-01-06", 0)
            .unwrap()
            .is_empty());
        assert!(store.calendar_overdue_todos("not-a-day", 5).is_err());
    }

    #[test]
    fn update_and_delete_change_only_the_named_todo() {
        let directory = tempfile::tempdir().unwrap();
        let store = open(&directory.path().join("rhythm.db"));
        let first = store
            .calendar_create_todo(&input("첫째", "2026-11-10", None))
            .unwrap();
        let second = store
            .calendar_create_todo(&input("둘째", "2026-11-11", None))
            .unwrap();
        let moved = store
            .calendar_update_todo(
                first.id,
                &TodoInput {
                    memo: "도서관".into(),
                    ..input("첫째 (수정)", "2026-11-12", Some("13:05"))
                },
            )
            .unwrap();
        assert_eq!(
            (
                moved.day.as_str(),
                moved.time.as_deref(),
                moved.memo.as_str()
            ),
            ("2026-11-12", Some("13:05"), "도서관")
        );
        store.calendar_delete_todo(second.id).unwrap();
        store.calendar_delete_todo(second.id).unwrap();
        assert_eq!(
            store.calendar_todos("2026-11-01", "2026-11-30").unwrap(),
            [moved]
        );
        assert!(store
            .calendar_update_todo(second.id, &input("x", "2026-11-11", None))
            .is_err());
        assert!(store.calendar_set_todo_done(second.id, true).is_err());
    }

    #[test]
    fn invalid_input_and_ranges_are_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let store = open(&directory.path().join("rhythm.db"));
        for bad in [
            input("   ", "2026-11-10", None),
            input(&"가".repeat(MAX_TITLE + 1), "2026-11-10", None),
            input("x", "2026-02-29", None),
            input("x", "2026-13-01", None),
            input("x", "2026-1-01", None),
            input("x", "+026-11-10", None),
            input("x", "2026-11-10", Some("24:00")),
            input("x", "2026-11-10", Some("9:00")),
            input("x", "2026-11-10", Some("09:60")),
            TodoInput {
                memo: "a".repeat(MAX_MEMO + 1),
                ..input("x", "2026-11-10", None)
            },
        ] {
            assert!(store.calendar_create_todo(&bad).is_err(), "{bad:?}");
        }
        assert!(store
            .calendar_create_todo(&input(&"가".repeat(MAX_TITLE), "2028-02-29", Some("23:59")))
            .is_ok());
        assert!(store.calendar_todos("2026-11-30", "2026-11-01").is_err());
        assert!(store.calendar_todos("2026-11-01", "2027-01-03").is_err());
        assert!(store.calendar_todos("2026-11-01", "bad").is_err());
        assert!(store.calendar_todos("2026-10-26", "2026-12-06").is_ok());
    }

    #[test]
    fn disabled_extension_keeps_todos_read_only() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("rhythm.db");
        let store = Store::open(&path).unwrap();
        assert!(
            !store.enabled(crate::extensions::CALENDAR).unwrap(),
            "the calendar starts off"
        );
        assert!(store
            .calendar_create_todo(&input("x", "2026-11-10", None))
            .is_err());
        store
            .set_enabled(crate::extensions::CALENDAR, true)
            .unwrap();
        let kept = store
            .calendar_create_todo(&input("x", "2026-11-10", None))
            .unwrap();
        store
            .set_enabled(crate::extensions::CALENDAR, false)
            .unwrap();
        assert!(store.calendar_set_todo_done(kept.id, true).is_err());
        assert!(store
            .calendar_update_todo(kept.id, &input("y", "2026-11-10", None))
            .is_err());
        assert!(store.calendar_delete_todo(kept.id).is_err());
        assert_eq!(
            store.calendar_todos("2026-11-10", "2026-11-10").unwrap(),
            [kept]
        );
    }

    #[test]
    fn day_numbers_count_real_days() {
        assert_eq!(day_number("1970-01-01"), Some(0));
        assert_eq!(day_number("2000-03-01"), Some(11017));
        assert_eq!(
            day_number("2027-01-01").unwrap() - day_number("2026-12-31").unwrap(),
            1
        );
    }
}
