//! iCalendar (`.ics`) export of the calendar (#191) for third-party calendar
//! apps: every todo not done yet and the open eClass deadlines the calendar
//! shows. Notice dates are left out; they are found by heuristics and can be
//! wrong. The file goes where the user chose and leaves Rhythm's control.
use crate::storage::{
    calendar::CalendarTodo,
    cybercampus::{eclass_time, CybercampusTask, EclassTime},
    with_store as locked, SharedStore,
};
use crate::time::KST;
use jiff::{
    civil::{Date, Time},
    Timestamp,
};
use serde::Serialize;
use std::{fmt::Write as _, path::Path};

/// UIDs stay the same across exports, so a calendar that re-imports the file
/// can update its events instead of adding copies.
const UID_DOMAIN: &str = "io.github.hiyabye.rhythm";

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct CalendarExport {
    pub todos: usize,
    pub deadlines: usize,
}

/// Writes the `.ics` file to `destination`. `user_agent` is the app's
/// `Rhythm/<version>`, whose version names the producer. The store lock is
/// released before the file is written; the caller holds an admission lease.
pub async fn export(
    store: &SharedStore,
    destination: &Path,
    user_agent: &str,
) -> Result<CalendarExport, String> {
    if destination.as_os_str().is_empty() {
        return Err("내보낼 파일 위치를 선택해 주세요.".into());
    }
    let (todos, tasks) = locked(store, |s| {
        let tasks = if s.cybercampus_deadlines_shown()? {
            s.cybercampus_tasks()?
        } else {
            Vec::new()
        };
        Ok((s.calendar_open_todos()?, tasks))
    })?;
    let (text, summary) = ics(&todos, &tasks, Timestamp::now(), &prodid(user_agent));
    if summary.todos + summary.deadlines == 0 {
        return Err("내보낼 할 일이나 마감이 없습니다.".into());
    }
    write_replacing(destination, &text)
        .await
        .map_err(|_| "캘린더 파일을 저장하지 못했습니다. 저장 위치와 권한을 확인해 주세요.")?;
    Ok(summary)
}

/// Writes beside `destination` and renames over it, so a failed write or a
/// power loss leaves an existing file intact. `rename` replaces an existing
/// file on macOS and on Windows (`MoveFileExW` with `MOVEFILE_REPLACE_EXISTING`).
async fn write_replacing(destination: &Path, text: &str) -> std::io::Result<()> {
    let mut name = destination
        .file_name()
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?
        .to_os_string();
    name.push(".rhythm-export.tmp");
    let temporary = destination.with_file_name(name);
    let result = async {
        crate::write_synced(&temporary, text.as_bytes()).await?;
        tokio::fs::rename(&temporary, destination).await
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&temporary).await;
    }
    result
}

/// An eClass time: `YYYY-MM-DD` (the whole day) or `YYYY-MM-DDTHH:MM`, in Korea.
enum Due {
    Day(Date),
    At(Timestamp),
}
fn due(value: &str) -> Option<Due> {
    Some(match eclass_time(value)? {
        EclassTime::Day(day) => Due::Day(day),
        EclassTime::At(at) => Due::At(KST.to_timestamp(at).ok()?),
    })
}
/// The last moment a deadline still counts: a dated-only deadline lasts the day.
fn last_moment(value: &str) -> Option<Timestamp> {
    Some(match due(value)? {
        Due::Day(day) => KST.to_timestamp(day.at(23, 59, 59, 0)).ok()?,
        Due::At(at) => at,
    })
}
/// The calendar's rule for an open deadline: unsubmitted, with a due time, and
/// that time (or its late window) not yet past.
fn open(task: &CybercampusTask, now: Timestamp) -> bool {
    let Some(due_at) = &task.due_at else {
        return false;
    };
    task.submitted_at.is_none()
        && last_moment(task.late_due_at.as_ref().unwrap_or(due_at)).is_some_and(|end| end >= now)
}

/// RFC 5545 TEXT escaping.
fn text(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            ';' => escaped.push_str("\\;"),
            ',' => escaped.push_str("\\,"),
            '\n' => escaped.push_str("\\n"),
            '\r' => {}
            other => escaped.push(other),
        }
    }
    escaped
}
/// Appends one content line, folded at 75 octets without splitting a UTF-8
/// character, with CRLF endings.
fn line(out: &mut String, content: &str) {
    let mut width = 0;
    for character in content.chars() {
        let size = character.len_utf8();
        if width + size > 75 {
            out.push_str("\r\n ");
            width = 1;
        }
        out.push(character);
        width += size;
    }
    out.push_str("\r\n");
}
fn all_day(out: &mut String, day: Date) {
    line(
        out,
        &format!("DTSTART;VALUE=DATE:{}", day.strftime("%Y%m%d")),
    );
    // Without DTEND a dated event lasts its day (RFC 5545 3.6.1); only
    // 9999-12-31 has no next day to end on.
    if let Ok(end) = day.tomorrow() {
        line(out, &format!("DTEND;VALUE=DATE:{}", end.strftime("%Y%m%d")));
    }
}
fn utc_stamp(at: Timestamp) -> String {
    at.strftime("%Y%m%dT%H%M%SZ").to_string()
}

/// The `PRODID` line for the app's `Rhythm/<version>` user agent. Core's own
/// package version is not the app's, so the version comes only from the user
/// agent; without one there, the line names no version.
fn prodid(user_agent: &str) -> String {
    let version = user_agent
        .strip_prefix("Rhythm/")
        .and_then(|rest| rest.split_whitespace().next())
        .filter(|version| {
            version
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b".-+".contains(&byte))
        });
    match version {
        Some(version) => format!("PRODID:-//Rhythm//Rhythm {version}//KO"),
        None => "PRODID:-//Rhythm//Rhythm//KO".into(),
    }
}

/// The `.ics` text for the todos and the open deadlines among `tasks`.
fn ics(
    todos: &[CalendarTodo],
    tasks: &[CybercampusTask],
    now: Timestamp,
    prodid: &str,
) -> (String, CalendarExport) {
    let stamp = utc_stamp(now);
    let mut out = String::new();
    line(&mut out, "BEGIN:VCALENDAR");
    line(&mut out, "VERSION:2.0");
    line(&mut out, prodid);
    line(&mut out, "CALSCALE:GREGORIAN");
    line(&mut out, "METHOD:PUBLISH");
    line(&mut out, "X-WR-CALNAME:Rhythm");
    let mut summary = CalendarExport {
        todos: 0,
        deadlines: 0,
    };
    for todo in todos.iter().filter(|todo| !todo.done) {
        // Stored values are validated on write; anything else is skipped rather than guessed.
        let Ok(day) = todo.day.parse::<Date>() else {
            continue;
        };
        let at = match &todo.time {
            Some(at) => match at.parse::<Time>() {
                Ok(at) => Some(at),
                Err(_) => continue,
            },
            None => None,
        };
        line(&mut out, "BEGIN:VEVENT");
        line(&mut out, &format!("UID:todo-{}@{UID_DOMAIN}", todo.id));
        line(&mut out, &format!("DTSTAMP:{stamp}"));
        match at {
            // Todos keep the local wall-clock time, so the event is floating:
            // the importing calendar shows it at the same clock time.
            Some(at) => line(
                &mut out,
                &format!("DTSTART:{}", day.to_datetime(at).strftime("%Y%m%dT%H%M%S")),
            ),
            None => all_day(&mut out, day),
        }
        line(&mut out, &format!("SUMMARY:{}", text(&todo.title)));
        if !todo.memo.is_empty() {
            line(&mut out, &format!("DESCRIPTION:{}", text(&todo.memo)));
        }
        line(&mut out, "END:VEVENT");
        summary.todos += 1;
    }
    for task in tasks.iter().filter(|task| open(task, now)) {
        let Some(when) = task.due_at.as_deref().and_then(due) else {
            continue;
        };
        line(&mut out, "BEGIN:VEVENT");
        line(
            &mut out,
            &format!(
                "UID:eclass-{}-{}-{}@{UID_DOMAIN}",
                text(&task.course_key),
                text(&task.category),
                text(&task.item_id)
            ),
        );
        line(&mut out, &format!("DTSTAMP:{stamp}"));
        match when {
            Due::Day(day) => all_day(&mut out, day),
            Due::At(at) => line(&mut out, &format!("DTSTART:{}", utc_stamp(at))),
        }
        line(
            &mut out,
            &format!("SUMMARY:{}", text(&format!("{} 마감", task.title))),
        );
        let mut description = format!("{} · {}", task.course_name, task.label);
        if let Some(late) = &task.late_due_at {
            let _ = write!(description, "\n지각 제출 마감: {}", late.replace('T', " "));
        }
        line(&mut out, &format!("DESCRIPTION:{}", text(&description)));
        line(&mut out, "END:VEVENT");
        summary.deadlines += 1;
    }
    line(&mut out, "END:VCALENDAR");
    (out, summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn writing_replaces_an_existing_file_and_leaves_no_temporary_file() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("rhythm.ics");
        std::fs::write(&destination, "old").unwrap();
        write_replacing(&destination, "new").await.unwrap();
        assert_eq!(std::fs::read_to_string(&destination).unwrap(), "new");
        let names = std::fs::read_dir(directory.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>();
        assert_eq!(names, ["rhythm.ics"]);
    }

    #[tokio::test]
    async fn a_failed_replacement_keeps_the_old_file_and_removes_the_temporary_one() {
        let directory = tempfile::tempdir().unwrap();
        // A directory cannot be replaced by a file, so the rename fails.
        let destination = directory.path().join("rhythm.ics");
        std::fs::create_dir(&destination).unwrap();
        std::fs::write(destination.join("keep"), "x").unwrap();
        assert!(write_replacing(&destination, "new").await.is_err());
        assert!(destination.join("keep").exists());
        let names = std::fs::read_dir(directory.path()).unwrap().count();
        assert_eq!(names, 1);
    }

    fn todo(id: i64, day: &str, time: Option<&str>, title: &str) -> CalendarTodo {
        CalendarTodo {
            id,
            title: title.into(),
            day: day.into(),
            time: time.map(Into::into),
            memo: String::new(),
            done: false,
            document_id: None,
            reminder_minutes: None,
        }
    }
    fn task(item: &str, due_at: Option<&str>) -> CybercampusTask {
        CybercampusTask {
            course_key: "A1".into(),
            course_name: "자료구조실습".into(),
            category: "report".into(),
            item_id: item.into(),
            label: "과제".into(),
            title: format!("실습 과제 {item}"),
            week: None,
            opens_at: None,
            due_at: due_at.map(Into::into),
            late_due_at: None,
            status: None,
            submitted_at: None,
            pending: false,
            updated_at: "2026-10-20T00:00:00Z".into(),
        }
    }
    fn now() -> Timestamp {
        "2026-11-16T03:04:05Z".parse().unwrap()
    }
    /// Unfolded content lines, as a reader sees them.
    fn lines(text: &str) -> Vec<String> {
        assert!(text.ends_with("\r\n"));
        text.replace("\r\n ", "")
            .trim_end_matches("\r\n")
            .split("\r\n")
            .map(Into::into)
            .collect()
    }

    #[test]
    fn todos_become_all_day_or_floating_events() {
        let mut memo = todo(7, "2026-11-10", Some("09:30"), "보고서 제출");
        memo.memo = "학과 사무실, 3층; 서류\n두 장".into();
        let mut done = todo(9, "2026-11-11", None, "끝낸 일");
        done.done = true;
        let (text, summary) = ics(
            &[todo(3, "2026-12-31", None, "장학금 서류"), memo, done],
            &[],
            now(),
            &prodid("Rhythm/3.0.0"),
        );
        assert_eq!(
            summary,
            CalendarExport {
                todos: 2,
                deadlines: 0
            }
        );
        assert_eq!(
            lines(&text),
            [
                "BEGIN:VCALENDAR",
                "VERSION:2.0",
                "PRODID:-//Rhythm//Rhythm 3.0.0//KO",
                "CALSCALE:GREGORIAN",
                "METHOD:PUBLISH",
                "X-WR-CALNAME:Rhythm",
                "BEGIN:VEVENT",
                "UID:todo-3@io.github.hiyabye.rhythm",
                "DTSTAMP:20261116T030405Z",
                "DTSTART;VALUE=DATE:20261231",
                "DTEND;VALUE=DATE:20270101",
                "SUMMARY:장학금 서류",
                "END:VEVENT",
                "BEGIN:VEVENT",
                "UID:todo-7@io.github.hiyabye.rhythm",
                "DTSTAMP:20261116T030405Z",
                "DTSTART:20261110T093000",
                "SUMMARY:보고서 제출",
                "DESCRIPTION:학과 사무실\\, 3층\\; 서류\\n두 장",
                "END:VEVENT",
                "END:VCALENDAR",
            ]
        );
    }

    #[test]
    fn only_open_deadlines_are_exported_in_utc() {
        let mut late = task("2", Some("2026-11-15T23:59"));
        late.late_due_at = Some("2026-11-17T12:00".into());
        let mut submitted = task("3", Some("2026-11-20T23:59"));
        submitted.submitted_at = Some("2026-11-14T10:00".into());
        let tasks = [
            task("1", Some("2026-11-20T09:00")),
            late,
            submitted,
            task("4", Some("2026-11-15T23:59")),
            task("5", None),
            // A dated-only deadline lasts its whole day in Korea (until 14:59:59 UTC).
            task("6", Some("2026-11-16")),
            task("7", Some("2026-11-15")),
        ];
        let (text, summary) = ics(&[], &tasks, now(), &prodid("Rhythm/3.0.0"));
        assert_eq!(
            summary,
            CalendarExport {
                todos: 0,
                deadlines: 3
            }
        );
        let lines = lines(&text);
        let uids: Vec<_> = lines
            .iter()
            .map(String::as_str)
            .filter(|l| l.starts_with("UID:"))
            .collect();
        assert_eq!(
            uids,
            [
                "UID:eclass-A1-report-1@io.github.hiyabye.rhythm",
                "UID:eclass-A1-report-2@io.github.hiyabye.rhythm",
                "UID:eclass-A1-report-6@io.github.hiyabye.rhythm",
            ]
        );
        for expected in [
            "DTSTART:20261120T000000Z",
            "SUMMARY:실습 과제 1 마감",
            "DESCRIPTION:자료구조실습 · 과제",
            "DTSTART:20261115T145900Z",
            "DESCRIPTION:자료구조실습 · 과제\\n지각 제출 마감: 2026-11-17 12:00",
            "DTSTART;VALUE=DATE:20261116",
            "DTEND;VALUE=DATE:20261117",
        ] {
            assert!(lines.iter().any(|l| l == expected), "{expected}");
        }
        let end_of_day = "2026-11-16T15:00:00Z".parse().unwrap();
        assert!(!open(&task("6", Some("2026-11-16")), end_of_day));
    }

    #[test]
    fn days_and_deadlines_write_as_before() {
        let day = |y, m, d| Date::new(y, m, d).unwrap();
        let mut out = String::new();
        all_day(&mut out, day(2026, 12, 31));
        all_day(&mut out, day(999, 1, 2));
        // The last day jiff holds has no next day: the event has no DTEND.
        all_day(&mut out, day(9999, 12, 31));
        assert_eq!(
            out,
            "DTSTART;VALUE=DATE:20261231\r\nDTEND;VALUE=DATE:20270101\r\n\
             DTSTART;VALUE=DATE:09990102\r\nDTEND;VALUE=DATE:09990103\r\n\
             DTSTART;VALUE=DATE:99991231\r\n"
        );
        // eClass writes `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM`, Korean time.
        for (value, expected) in [
            ("2026-11-20T09:30", Some("20261120T003000Z")),
            ("2026-11-20T08:59", Some("20261119T235900Z")),
            ("0001-01-01T08:00", Some("00001231T230000Z")),
            ("2026-11-20", None),
            ("2026-11-20T9:3", None),
        ] {
            let at = match due(value) {
                Some(Due::At(at)) => Some(utc_stamp(at)),
                _ => None,
            };
            assert_eq!(at.as_deref(), expected, "{value}");
        }
        assert!(matches!(due("2026-11-20"), Some(Due::Day(d)) if d == day(2026, 11, 20)));
        // Only the two forms eClass writes are read (#690).
        for odd in [
            "2026-1-5",
            " 2026-1-05",
            "+999-01-01",
            "20261120",
            "+002026-11-20",
            "2026-11-20T09:30-05:00",
            "2026-11-20T09:30Z",
            "2026-11-20T09:30[Asia/Seoul]",
            "2026-11-20T09:30:15",
            "2026-11-20t09:30",
            "2026-11-20 09:30",
            "20261120T0930",
        ] {
            assert!(due(odd).is_none(), "{odd}");
        }
        assert_eq!(
            last_moment("2026-11-16").map(|at| at.to_string()),
            Some("2026-11-16T14:59:59Z".into())
        );
    }

    #[test]
    fn the_producer_names_only_the_app_version_from_the_user_agent() {
        assert_eq!(prodid("Rhythm/3.0.0"), "PRODID:-//Rhythm//Rhythm 3.0.0//KO");
        assert_eq!(
            prodid("Rhythm/3.1.0-rc.1 (local university notice archive)"),
            "PRODID:-//Rhythm//Rhythm 3.1.0-rc.1//KO"
        );
        // No version, or not one: no version is invented.
        for user_agent in ["Rhythm/", "Rhythm", "Other/1.0.0", "Rhythm/3.0.0;x", ""] {
            assert_eq!(
                prodid(user_agent),
                "PRODID:-//Rhythm//Rhythm//KO",
                "{user_agent}"
            );
        }
    }

    #[test]
    fn long_lines_fold_at_75_octets_on_character_boundaries() {
        let title = "가".repeat(60);
        let (text, _) = ics(
            &[todo(1, "2026-11-10", None, &title)],
            &[],
            now(),
            &prodid("Rhythm/3.0.0"),
        );
        for physical in text.split("\r\n") {
            assert!(physical.len() <= 75, "{physical:?}");
        }
        assert!(lines(&text).contains(&format!("SUMMARY:{title}")));
    }
}
