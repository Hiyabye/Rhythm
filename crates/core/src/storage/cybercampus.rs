//! Courses and deadlines of the Cybercampus connector. Notices are ordinary
//! archive documents; these rows mirror what eClass currently shows and are
//! replaced per course on every successful sync.
use super::trash::NOT_TRASHED;
use super::Store;
use jiff::{
    civil::{Date, DateTime},
    Timestamp,
};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Unrecognised login answers in a row that stop automatic logins.
pub const LOGIN_UNRECOGNISED_LIMIT: i64 = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CourseInput {
    pub key: String,
    pub name: String,
    pub year: i32,
    pub term: String,
    /// A course the user is a teaching assistant (조교) for.
    pub assistant: bool,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskInput {
    pub category: String,
    pub item_id: String,
    pub label: String,
    pub title: String,
    pub week: Option<u32>,
    pub opens_at: Option<String>,
    pub due_at: Option<String>,
    pub late_due_at: Option<String>,
    pub status: Option<String>,
    pub submitted_at: Option<String>,
    pub pending: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CybercampusTask {
    pub course_key: String,
    pub course_name: String,
    pub category: String,
    pub item_id: String,
    pub label: String,
    pub title: String,
    pub week: Option<u32>,
    pub opens_at: Option<String>,
    pub due_at: Option<String>,
    pub late_due_at: Option<String>,
    pub status: Option<String>,
    pub submitted_at: Option<String>,
    pub pending: bool,
    pub updated_at: String,
}
impl CybercampusTask {
    /// Still to do: unsubmitted, and pending or not past its (late) deadline.
    pub fn open(&self, now: Timestamp) -> bool {
        self.submitted_at.is_none()
            && (self.pending
                || self.due_at.as_deref().is_some_and(|due| {
                    kst_instant(self.late_due_at.as_deref().unwrap_or(due))
                        .is_some_and(|at| at >= now)
                }))
    }
}
/// eClass shows Korean local time without an offset (`YYYY-MM-DDTHH:MM` or
/// `YYYY-MM-DD`, the end of that day); read it as KST on any device.
pub fn kst_instant(value: &str) -> Option<Timestamp> {
    let local = match eclass_time(value)? {
        EclassTime::Day(day) => day.at(23, 59, 59, 0),
        EclassTime::At(at) => at,
    };
    crate::time::KST.to_timestamp(local).ok()
}
/// An eClass wall time in Korea, as the connector writes it.
pub(crate) enum EclassTime {
    Day(Date),
    At(DateTime),
}
/// Reads only `YYYY-MM-DD` and `YYYY-MM-DDTHH:MM`. jiff's parsers also read
/// other ISO 8601 forms, some as midnight or without their offset, so a value
/// counts only if it writes back unchanged.
pub(crate) fn eclass_time(value: &str) -> Option<EclassTime> {
    if value.len() == 10 {
        let day: Date = value.parse().ok()?;
        (day.to_string() == value).then_some(EclassTime::Day(day))
    } else {
        let at: DateTime = value.parse().ok()?;
        (at.strftime("%Y-%m-%dT%H:%M").to_string() == value).then_some(EclassTime::At(at))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CybercampusCourse {
    pub course_key: String,
    pub name: String,
    pub year: i32,
    pub term: String,
    /// A course the user is a teaching assistant (조교) for.
    pub assistant: bool,
    /// Unread notices of the course outside 휴지통, for its sidebar entry.
    /// Course notices carry the course name as their category.
    pub unread: u64,
}

fn short(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.len() <= max
}
fn optional(value: &Option<String>) -> bool {
    value.as_ref().is_none_or(|value| value.len() <= 64)
}
fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

impl Store {
    /// Whether Rhythm fetches TA (조교) rooms and lists them in the sidebar.
    /// Off on every profile until the person turns it on in 설정.
    pub fn cybercampus_ta(&self) -> Result<bool, String> {
        self.connection
            .query_row(
                "SELECT cybercampus_ta FROM settings WHERE id=1",
                [],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }
    pub fn set_cybercampus_ta(&self, enabled: bool) -> Result<(), String> {
        self.connection
            .execute(
                "UPDATE settings SET cybercampus_ta=?1 WHERE id=1",
                [enabled],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    /// A stored TA course, even while the setting hides it, marks the first TA
    /// sync so its existing notices are archived as history.
    pub fn cybercampus_has_assistant_courses(&self) -> Result<bool, String> {
        self.connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM cybercampus_courses WHERE assistant=1)",
                [],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }
    /// Makes `courses` the course list of the synced terms. Courses that are no
    /// longer listed lose their deadlines; their archived notices stay. TA
    /// courses are replaced only while their setting is on and the caller
    /// actually read their list (`replace_assistant`), so a student-only sync
    /// or a failed TA fetch keeps them stored (and hidden while off).
    pub fn cybercampus_set_courses(
        &self,
        courses: &[CourseInput],
        replace_assistant: bool,
    ) -> Result<(), String> {
        if courses.len() > 64
            || courses.iter().any(|course| {
                !identifier(&course.key) || !short(&course.name, 512) || !identifier(&course.term)
            })
        {
            return Err("사이버캠퍼스 강좌 목록을 확인해 주세요.".into());
        }
        let replace_assistant = replace_assistant && self.cybercampus_ta()?;
        let transaction = self
            .connection
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let keys: Vec<&str> = courses.iter().map(|course| course.key.as_str()).collect();
        let stale: Vec<String> = {
            let mut statement = transaction
                .prepare("SELECT course_key,assistant FROM cybercampus_courses")
                .map_err(|e| e.to_string())?;
            let rows = statement
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?))
                })
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            rows.into_iter()
                .filter(|(key, assistant)| {
                    !keys.contains(&key.as_str()) && (!*assistant || replace_assistant)
                })
                .map(|(key, _)| key)
                .collect()
        };
        for key in stale {
            transaction
                .execute("DELETE FROM cybercampus_tasks WHERE course_key=?1", [&key])
                .map_err(|e| e.to_string())?;
            transaction
                .execute(
                    "DELETE FROM cybercampus_courses WHERE course_key=?1",
                    [&key],
                )
                .map_err(|e| e.to_string())?;
        }
        for course in courses {
            if course.assistant {
                // TA rooms are read for their notices only.
                transaction
                    .execute(
                        "DELETE FROM cybercampus_tasks WHERE course_key=?1",
                        [&course.key],
                    )
                    .map_err(|e| e.to_string())?;
            }
            transaction
                .execute(
                    "INSERT INTO cybercampus_courses(course_key,name,year,term,assistant)
                     VALUES(?1,?2,?3,?4,?5)
                     ON CONFLICT(course_key) DO UPDATE SET name=excluded.name,year=excluded.year,
                       term=excluded.term,assistant=excluded.assistant,
                       synced_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')",
                    params![
                        course.key,
                        course.name.trim(),
                        course.year,
                        course.term,
                        course.assistant
                    ],
                )
                .map_err(|e| e.to_string())?;
        }
        transaction.commit().map_err(|e| e.to_string())
    }
    /// The courses the sidebar lists, with unread counts. TA courses are
    /// included only while the TA setting is on.
    pub fn cybercampus_courses(&self) -> Result<Vec<CybercampusCourse>, String> {
        let mut statement = self
            .connection
            .prepare(&format!(
                "SELECT c.course_key,c.name,c.year,c.term,c.assistant,(SELECT COUNT(*) FROM documents d
                     LEFT JOIN document_state u ON u.document_id=d.id
                     WHERE d.source_id=?1 AND d.category=c.name AND COALESCE(u.is_read,0)=0
                       AND {NOT_TRASHED})
                 FROM cybercampus_courses c
                 WHERE c.assistant=0 OR (SELECT cybercampus_ta FROM settings WHERE id=1)
                 ORDER BY c.assistant,c.name,c.course_key"
            ))
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([crate::archive::catalog::CYBERCAMPUS_SOURCE_ID], |row| {
                Ok(CybercampusCourse {
                    course_key: row.get(0)?,
                    name: row.get(1)?,
                    year: row.get(2)?,
                    term: row.get(3)?,
                    assistant: row.get(4)?,
                    unread: row.get::<_, i64>(5)? as u64,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    }
    /// Replaces one course's deadlines with the current eClass state.
    pub fn cybercampus_replace_tasks(
        &self,
        course_key: &str,
        tasks: &[TaskInput],
    ) -> Result<(), String> {
        if tasks.len() > 512
            || tasks.iter().any(|task| {
                !identifier(&task.category)
                    || !identifier(&task.item_id)
                    || task.label.len() > 64
                    || !short(&task.title, 2048)
                    || task.week.is_some_and(|week| week > 60)
                    || ![
                        &task.opens_at,
                        &task.due_at,
                        &task.late_due_at,
                        &task.status,
                        &task.submitted_at,
                    ]
                    .into_iter()
                    .all(optional)
            })
        {
            return Err("사이버캠퍼스 과제 정보를 확인해 주세요.".into());
        }
        let transaction = self
            .connection
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let known: Option<bool> = transaction
            .query_row(
                "SELECT assistant FROM cybercampus_courses WHERE course_key=?1",
                [course_key],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(assistant) = known else {
            return Err("등록되지 않은 사이버캠퍼스 강좌입니다.".into());
        };
        if assistant {
            return Err("조교 강좌는 과제와 마감을 가져오지 않습니다.".into());
        }
        transaction
            .execute(
                "DELETE FROM cybercampus_tasks WHERE course_key=?1",
                [course_key],
            )
            .map_err(|e| e.to_string())?;
        for task in tasks {
            transaction
                .execute(
                    "INSERT OR REPLACE INTO cybercampus_tasks(course_key,category,item_id,label,title,week,
                       opens_at,due_at,late_due_at,status,submitted_at,pending)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
                    params![
                        course_key,
                        task.category,
                        task.item_id,
                        task.label,
                        task.title.trim(),
                        task.week,
                        task.opens_at,
                        task.due_at,
                        task.late_due_at,
                        task.status,
                        task.submitted_at,
                        task.pending
                    ],
                )
                .map_err(|e| e.to_string())?;
        }
        transaction.commit().map_err(|e| e.to_string())
    }
    /// Stored rows of one course, so a sync can skip pages it already read.
    pub fn cybercampus_stored_tasks(
        &self,
        course_key: &str,
    ) -> Result<HashMap<(String, String), TaskInput>, String> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT category,item_id,label,title,week,opens_at,due_at,late_due_at,status,submitted_at,pending
                 FROM cybercampus_tasks WHERE course_key=?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([course_key], |row| {
                Ok(TaskInput {
                    category: row.get(0)?,
                    item_id: row.get(1)?,
                    label: row.get(2)?,
                    title: row.get(3)?,
                    week: row.get(4)?,
                    opens_at: row.get(5)?,
                    due_at: row.get(6)?,
                    late_due_at: row.get(7)?,
                    status: row.get(8)?,
                    submitted_at: row.get(9)?,
                    pending: row.get(10)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows
            .into_iter()
            .map(|task| ((task.category.clone(), task.item_id.clone()), task))
            .collect())
    }
    /// Whether the calendar shows eClass deadlines: stored tasks outlive the
    /// subscription, so the connector must be on and subscribed, as in the UI.
    pub fn cybercampus_deadlines_shown(&self) -> Result<bool, String> {
        if !self.enabled(crate::extensions::CYBERCAMPUS)? {
            return Ok(false);
        }
        self.connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sources WHERE family='cybercampus' AND subscribed)",
                [],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }
    /// Whether automatic eClass logins are stopped: the login was rejected or
    /// `LOGIN_UNRECOGNISED_LIMIT` unrecognised answers came in a row (045).
    pub fn cybercampus_login_stopped(&self) -> Result<bool, String> {
        let state: Option<(bool, i64)> = self
            .connection
            .query_row(
                "SELECT rejected,unrecognised FROM cybercampus_login_guard WHERE id=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        Ok(state.is_some_and(|(rejected, unrecognised)| {
            rejected || unrecognised >= LOGIN_UNRECOGNISED_LIMIT
        }))
    }
    /// eClass rejected the login: stop automatic logins until it is saved again.
    pub fn cybercampus_login_rejected(&self) -> Result<(), String> {
        self.connection
            .execute(
                "INSERT INTO cybercampus_login_guard(id,rejected,unrecognised) VALUES(1,1,0)
                 ON CONFLICT(id) DO UPDATE SET rejected=1",
                [],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    /// One more login answer in a row that was neither success nor a known
    /// rejection; returns whether automatic logins are now stopped.
    pub fn cybercampus_login_unrecognised(&self) -> Result<bool, String> {
        self.connection
            .execute(
                "INSERT INTO cybercampus_login_guard(id,rejected,unrecognised) VALUES(1,0,1)
                 ON CONFLICT(id) DO UPDATE SET unrecognised=unrecognised+1",
                [],
            )
            .map_err(|e| e.to_string())?;
        self.cybercampus_login_stopped()
    }
    /// A successful login, a saved login or a forgotten one: allow logins again.
    pub fn cybercampus_login_clear(&self) -> Result<(), String> {
        self.connection
            .execute("DELETE FROM cybercampus_login_guard", [])
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    /// Every stored item, those with a deadline first (soonest first, a
    /// day-only deadline at the end of its day as `kst_instant` reads it),
    /// then the rest; the caller picks the open ones (`CybercampusTask::open`).
    pub fn cybercampus_tasks(&self) -> Result<Vec<CybercampusTask>, String> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT t.course_key,c.name,t.category,t.item_id,t.label,t.title,t.week,t.opens_at,
                   t.due_at,t.late_due_at,t.status,t.submitted_at,t.pending,t.updated_at
                 FROM cybercampus_tasks t JOIN cybercampus_courses c ON c.course_key=t.course_key
                 ORDER BY t.due_at IS NULL,
                   CASE WHEN length(t.due_at)=10 THEN t.due_at||'T23:59:59' ELSE t.due_at||':00' END,
                   c.name, t.title, t.course_key, t.category, t.item_id
                 LIMIT 1000",
            )
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok(CybercampusTask {
                    course_key: row.get(0)?,
                    course_name: row.get(1)?,
                    category: row.get(2)?,
                    item_id: row.get(3)?,
                    label: row.get(4)?,
                    title: row.get(5)?,
                    week: row.get(6)?,
                    opens_at: row.get(7)?,
                    due_at: row.get(8)?,
                    late_due_at: row.get(9)?,
                    status: row.get(10)?,
                    submitted_at: row.get(11)?,
                    pending: row.get(12)?,
                    updated_at: row.get(13)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{
        UNDO_ALERTS, UNDO_AUTO_TRASH, UNDO_BODY_HASH, UNDO_CALENDAR_EVENTS, UNDO_CLOCK, UNDO_DATES,
        UNDO_DDAY, UNDO_FAVORITES, UNDO_FEED, UNDO_FEED_SYNC, UNDO_GROUPS, UNDO_KNOWN_BOARDS,
        UNDO_LEGACY_INTERESTS, UNDO_LOGIN_GUARD, UNDO_MAIL, UNDO_MAIL_CC, UNDO_MAIL_NOTIFY,
        UNDO_MAIL_OPENED, UNDO_MEALS, UNDO_MINI_GEOMETRY, UNDO_PREVIOUS_MANIFEST, UNDO_REMINDERS,
        UNDO_SKIPPED_TITLE, UNDO_STUDIUM, UNDO_TA_COURSES, UNDO_TODOS, UNDO_TRASH,
    };
    use rusqlite::Connection;

    #[test]
    fn eclass_times_read_as_korean_time_like_before() {
        // eClass writes `YYYY-MM-DD` (the end of that day) or `YYYY-MM-DDTHH:MM`.
        let seconds = |value: &str| kst_instant(value).map(Timestamp::as_second);
        for (value, expected) in [
            ("2026-11-20", Some(1_795_186_799)),
            ("2026-11-20T09:30", Some(1_795_134_600)),
            ("0000-01-01", Some(-62_167_219_200 + 86_399 - 32_400)),
            ("2026-11-20T9:30", None),
            ("2026-11-20T24:00", None),
            ("2026-11-20T09:60", None),
            ("2026-1-20", None),
            ("2026-02-30", None),
            ("+2026-11-20", None),
            ("2026-11-20 ", None),
            // Other ISO 8601 forms jiff reads, some as midnight or without
            // their offset, are refused (#690).
            ("20261120", None),
            ("+002026-11-20", None),
            ("2026-11-20[Asia/Seoul]", None),
            ("2026-11-20T09:30-05:00", None),
            ("2026-11-20T09:30+00:00", None),
            ("2026-11-20T09:30Z", None),
            ("2026-11-20T09:30[Asia/Seoul]", None),
            ("2026-11-20T09:30:15", None),
            ("2026-11-20T09:30:00", None),
            ("2026-11-20t09:30", None),
            ("2026-11-20 09:30", None),
            ("20261120T0930", None),
            ("2026-11-20T09", None),
            ("", None),
        ] {
            assert_eq!(seconds(value), expected, "{value:?}");
        }
        let at = |text: &str| text.parse::<Timestamp>().unwrap();
        let due = CybercampusTask {
            course_key: "A1".into(),
            course_name: "강좌".into(),
            category: "report".into(),
            item_id: "1".into(),
            label: "과제".into(),
            title: "과제".into(),
            week: None,
            opens_at: None,
            due_at: Some("2026-11-20".into()),
            late_due_at: None,
            status: None,
            submitted_at: None,
            pending: false,
            updated_at: String::new(),
        };
        assert!(due.open(at("2026-11-20T14:59:59Z")));
        assert!(!due.open(at("2026-11-20T15:00:00Z")));
        let late = CybercampusTask {
            late_due_at: Some("2026-11-21T09:00".into()),
            ..due.clone()
        };
        assert!(late.open(at("2026-11-21T00:00:00Z")));
        assert!(!late.open(at("2026-11-21T00:00:00.001Z")));
    }

    fn task(item: &str, due: Option<&str>) -> TaskInput {
        TaskInput {
            category: "report".into(),
            item_id: item.into(),
            label: "과제".into(),
            title: format!("과제 {item}"),
            due_at: due.map(str::to_owned),
            ..TaskInput::default()
        }
    }
    fn course(key: &str, name: &str) -> CourseInput {
        CourseInput {
            key: key.into(),
            name: name.into(),
            year: 2026,
            term: "3".into(),
            assistant: false,
        }
    }

    #[test]
    fn schema_seventeen_upgrades_and_courses_replace_their_deadlines() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("db");
        {
            let mut connection = Connection::open(&path).unwrap();
            super::super::migrate(&mut connection, 0).unwrap();
            connection
                .execute_batch(
                    &format!("{UNDO_TA_COURSES}DROP TABLE cybercampus_tasks; DROP TABLE cybercampus_courses;
                     ALTER TABLE settings DROP COLUMN onboarding_completed;
                     {UNDO_GROUPS}{UNDO_SKIPPED_TITLE}{UNDO_MAIL_CC}{UNDO_DDAY}{UNDO_MAIL_OPENED}{UNDO_MAIL_NOTIFY}{UNDO_MAIL}{UNDO_LEGACY_INTERESTS}{UNDO_LOGIN_GUARD}{UNDO_MEALS}{UNDO_CALENDAR_EVENTS}{UNDO_KNOWN_BOARDS}{UNDO_PREVIOUS_MANIFEST}{UNDO_BODY_HASH}{UNDO_FEED_SYNC}{UNDO_FEED}{UNDO_REMINDERS}{UNDO_DATES}{UNDO_TODOS}{UNDO_MINI_GEOMETRY}{UNDO_ALERTS}{UNDO_FAVORITES}{UNDO_STUDIUM}{UNDO_CLOCK}{UNDO_TRASH}{UNDO_AUTO_TRASH}
                     PRAGMA user_version=17;"),
                )
                .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(
            store.info().unwrap().schema_version,
            super::super::SCHEMA_VERSION
        );
        store
            .cybercampus_set_courses(&[course("K1", "운영체제"), course("K2", "자료구조")], true)
            .unwrap();
        store
            .cybercampus_replace_tasks(
                "K1",
                &[task("2", Some("2026-11-09T23:59")), task("1", None)],
            )
            .unwrap();
        store
            .cybercampus_replace_tasks("K2", &[task("3", Some("2026-11-01T10:00"))])
            .unwrap();
        let ids = |store: &Store| {
            store
                .cybercampus_tasks()
                .unwrap()
                .into_iter()
                .map(|t| t.item_id)
                .collect::<Vec<_>>()
        };
        // Soonest deadline first; undated items last.
        assert_eq!(ids(&store), ["3", "2", "1"]);
        // A sync replaces a course's rows with what eClass shows now.
        store
            .cybercampus_replace_tasks("K1", &[task("2", Some("2026-11-09T23:59"))])
            .unwrap();
        assert_eq!(ids(&store), ["3", "2"]);
        // A course that left the term list takes its deadlines with it.
        store
            .cybercampus_set_courses(&[course("K1", "운영체제")], true)
            .unwrap();
        assert_eq!(ids(&store), ["2"]);
        assert_eq!(store.cybercampus_courses().unwrap().len(), 1);
        drop(store);
        let reopened = Store::open(&path).unwrap();
        assert_eq!(ids(&reopened), ["2"]);
        assert_eq!(reopened.cybercampus_stored_tasks("K1").unwrap().len(), 1);
    }

    #[test]
    fn tasks_that_tie_on_deadline_course_and_title_keep_one_order() {
        let (_directory, store) = crate::storage::temp_store();
        store
            .cybercampus_set_courses(&[course("K1", "운영체제")], true)
            .unwrap();
        let same = |item: &str| TaskInput {
            title: "출석".into(),
            ..task(item, None)
        };
        // Stored in the reverse of the key order a sync could produce.
        store
            .cybercampus_replace_tasks("K1", &[same("b"), same("a")])
            .unwrap();
        let ids = store
            .cybercampus_tasks()
            .unwrap()
            .into_iter()
            .map(|t| t.item_id)
            .collect::<Vec<_>>();
        assert_eq!(ids, ["a", "b"]);
    }

    #[test]
    fn a_day_only_deadline_sorts_at_the_end_of_its_day() {
        let (_directory, store) = crate::storage::temp_store();
        store
            .cybercampus_set_courses(&[course("K1", "운영체제")], true)
            .unwrap();
        store
            .cybercampus_replace_tasks(
                "K1",
                &[
                    task("day", Some("2026-12-01")),
                    task("evening", Some("2026-12-01T18:00")),
                    // Its title sorts after "day", so only the time puts it first.
                    task("last", Some("2026-12-01T23:59")),
                    task("midnight", Some("2026-12-02T00:00")),
                    task("next", Some("2026-12-02T09:00")),
                    task("none", None),
                ],
            )
            .unwrap();
        let ids = store
            .cybercampus_tasks()
            .unwrap()
            .into_iter()
            .map(|t| t.item_id)
            .collect::<Vec<_>>();
        // `2026-12-01` means 23:59:59 that day: after 18:00 and 23:59, before
        // the next day's 00:00.
        assert_eq!(ids, ["evening", "last", "day", "midnight", "next", "none"]);
    }

    #[test]
    fn a_schema_44_profile_gains_an_empty_login_guard_and_a_failed_upgrade_changes_nothing() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("db");
        {
            let store = Store::open(&path).unwrap();
            store
                .cybercampus_set_courses(&[course("K1", "운영체제")], true)
                .unwrap();
            store
                .connection
                .execute_batch(&format!(
                    "{UNDO_SKIPPED_TITLE}{UNDO_MAIL_CC}{UNDO_DDAY}{UNDO_TA_COURSES}{UNDO_MAIL_OPENED}{UNDO_MAIL_NOTIFY}{UNDO_MAIL}{UNDO_LEGACY_INTERESTS}{UNDO_LOGIN_GUARD}PRAGMA user_version=44;"
                ))
                .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(
            store.info().unwrap().schema_version,
            super::super::SCHEMA_VERSION
        );
        assert_eq!(store.cybercampus_courses().unwrap().len(), 1);
        assert!(!store.cybercampus_login_stopped().unwrap(), "starts clear");
        // A rejection stays; unrecognised answers stop at the third in a row.
        store.cybercampus_login_rejected().unwrap();
        assert!(store.cybercampus_login_stopped().unwrap());
        store.cybercampus_login_clear().unwrap();
        assert!(!store.cybercampus_login_unrecognised().unwrap());
        assert!(!store.cybercampus_login_unrecognised().unwrap());
        assert!(store.cybercampus_login_unrecognised().unwrap());
        drop(store);
        assert!(Store::open(&path)
            .unwrap()
            .cybercampus_login_stopped()
            .unwrap());

        // A table left behind makes 045 fail; the open changes nothing.
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch(&format!(
                "{UNDO_SKIPPED_TITLE}{UNDO_MAIL_CC}{UNDO_DDAY}{UNDO_TA_COURSES}{UNDO_MAIL_OPENED}{UNDO_MAIL_NOTIFY}{UNDO_MAIL}{UNDO_LEGACY_INTERESTS}{UNDO_LOGIN_GUARD}PRAGMA user_version=44; CREATE TABLE cybercampus_login_guard(sentinel TEXT);"
            ))
            .unwrap();
        drop(connection);
        assert!(Store::open(&path).is_err());
        let connection = Connection::open(&path).unwrap();
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, 44);
        assert!(connection
            .query_row(
                "SELECT COUNT(sentinel) FROM cybercampus_login_guard",
                [],
                |r| r.get::<_, i64>(0)
            )
            .is_ok());
    }

    #[test]
    fn ta_courses_are_a_default_off_setting_and_never_take_tasks() {
        let (_directory, store) = crate::storage::temp_store();
        assert!(!store.cybercampus_ta().unwrap());
        store.set_cybercampus_ta(true).unwrap();
        assert!(store.cybercampus_ta().unwrap());
        let ta = |key: &str, name: &str| CourseInput {
            assistant: true,
            ..course(key, name)
        };
        store
            .cybercampus_set_courses(&[course("K1", "운영체제"), ta("T1", "알고리즘")], true)
            .unwrap();
        let listed = |store: &Store| {
            store
                .cybercampus_courses()
                .unwrap()
                .into_iter()
                .map(|course| (course.name, course.assistant))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            listed(&store),
            [
                ("운영체제".to_owned(), false),
                ("알고리즘".to_owned(), true),
            ]
        );
        assert!(store
            .cybercampus_replace_tasks("T1", &[task("1", None)])
            .is_err());
        assert!(store.cybercampus_tasks().unwrap().is_empty());

        // Off hides TA rows, and a student-only sync keeps them stored.
        store.set_cybercampus_ta(false).unwrap();
        assert_eq!(listed(&store), [("운영체제".to_owned(), false)]);
        store
            .cybercampus_set_courses(&[course("K1", "운영체제")], true)
            .unwrap();
        assert!(store.cybercampus_has_assistant_courses().unwrap());
        store.set_cybercampus_ta(true).unwrap();
        assert_eq!(listed(&store).len(), 2);

        // A student-only sync while on preserves TA courses unless the caller
        // actually read their list; a completed TA list may remove stale ones.
        store
            .cybercampus_set_courses(&[course("K1", "운영체제")], false)
            .unwrap();
        assert_eq!(listed(&store).len(), 2);
        store
            .cybercampus_set_courses(&[course("K1", "운영체제")], true)
            .unwrap();
        assert_eq!(listed(&store), [("운영체제".to_owned(), false)]);
    }

    #[test]
    fn schema_54_profile_keeps_student_courses_and_starts_ta_off() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("db");
        {
            let store = Store::open(&path).unwrap();
            store
                .cybercampus_set_courses(&[course("K1", "운영체제")], true)
                .unwrap();
            store
                .cybercampus_replace_tasks("K1", &[task("1", None)])
                .unwrap();
            store
                .connection
                .execute_batch(&format!("{UNDO_TA_COURSES}PRAGMA user_version=54;"))
                .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(
            store.info().unwrap().schema_version,
            super::super::SCHEMA_VERSION
        );
        assert!(!store.cybercampus_ta().unwrap());
        let courses = store.cybercampus_courses().unwrap();
        assert_eq!(courses.len(), 1);
        assert!(!courses[0].assistant);
        assert_eq!(store.cybercampus_tasks().unwrap().len(), 1);
    }

    #[test]
    fn invalid_rows_are_rejected_without_partial_writes() {
        let (_directory, store) = crate::storage::temp_store();
        assert!(store
            .cybercampus_set_courses(&[course("K 1", "이름")], true)
            .is_err());
        assert!(store
            .cybercampus_replace_tasks("unknown", &[task("1", None)])
            .is_err());
        store
            .cybercampus_set_courses(&[course("K1", "운영체제")], true)
            .unwrap();
        store
            .cybercampus_replace_tasks("K1", &[task("1", None)])
            .unwrap();
        let mut bad = task("2", None);
        bad.title = String::new();
        assert!(store
            .cybercampus_replace_tasks("K1", &[task("3", None), bad])
            .is_err());
        assert_eq!(store.cybercampus_tasks().unwrap().len(), 1);
    }

    #[test]
    fn each_course_counts_its_own_unread_notices_outside_trash() {
        let (_directory, store) = crate::storage::temp_store();
        store.catalog(&crate::archive::definitions()).unwrap();
        store
            .cybercampus_set_courses(
                &[course("K1", "운영체제"), course("K2", "응용수학II")],
                true,
            )
            .unwrap();
        let notice = |id: &str, course: &str| crate::archive::model::ArticleInput {
            external_id: id.into(),
            canonical_url: format!("https://eclass.sogang.ac.kr/notice/{id}"),
            title: format!("공지 {id}"),
            author: None,
            category: Some(course.into()),
            published_at: "2026-11-20".into(),
            modified_at: None,
            original: String::new(),
            unsupported_body: false,
            body_html: "<p>본문</p>".into(),
            body_text: "본문".into(),
            resources: vec![],
            etag: None,
            last_modified: None,
        };
        let mut ids = Vec::new();
        for (id, course) in [
            ("K1-1", "운영체제"),
            ("K1-2", "운영체제"),
            ("K1-3", "운영체제"),
        ] {
            ids.push(
                store
                    .upsert_article("cybercampus", &notice(id, course), false)
                    .unwrap()
                    .0,
            );
        }
        store.set_document_state(ids[0], Some(true), None).unwrap();
        store.trash_documents(&[ids[1]]).unwrap();
        let unread = store
            .cybercampus_courses()
            .unwrap()
            .into_iter()
            .map(|course| (course.name, course.unread))
            .collect::<Vec<_>>();
        // Sorted by name; a course without notices counts zero.
        assert_eq!(unread, [("운영체제".into(), 1), ("응용수학II".into(), 0)]);
    }

    #[test]
    fn deadlines_show_only_while_the_connector_is_on_and_subscribed() {
        let (_directory, store) = crate::storage::temp_store();
        store.catalog(&crate::archive::definitions()).unwrap();
        assert!(!store.cybercampus_deadlines_shown().unwrap());
        store
            .set_enabled(crate::extensions::CYBERCAMPUS, true)
            .unwrap();
        store.subscribe("cybercampus", false).unwrap();
        assert!(!store.cybercampus_deadlines_shown().unwrap());
        store.subscribe("cybercampus", true).unwrap();
        assert!(store.cybercampus_deadlines_shown().unwrap());
        store
            .set_enabled(crate::extensions::CYBERCAMPUS, false)
            .unwrap();
        assert!(!store.cybercampus_deadlines_shown().unwrap());
    }
}
