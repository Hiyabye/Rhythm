use super::entry::{order_key, EntryKind};
use crate::{
    clock::{self, ClockFormat},
    reader::{notice_date_kind, notice_date_span},
};
use jiff::{civil::Date, Timestamp, ToSpan as _};
use rhythm_core::storage::{
    calendar::{CalendarTodo, TodoInput},
    cybercampus::{kst_instant, CybercampusTask},
    notice_dates::{CalendarEvent, NoticeDate},
};
use std::{collections::HashMap, fmt::Write as _};

pub(crate) const WEEKDAYS: [&str; 7] = ["일", "월", "화", "수", "목", "금", "토"];

pub(super) fn month_weeks(day: Date) -> Vec<[Date; 7]> {
    let first = day.first_of_month();
    let start = first - i64::from(first.weekday().to_sunday_zero_offset()).days();
    let mut weeks = Vec::new();
    let mut sunday = start;
    loop {
        let week = std::array::from_fn(|i| sunday + (i as i64).days());
        weeks.push(week);
        sunday += 7.days();
        if sunday.month() != first.month() {
            return weeks;
        }
    }
}

/// Keeps the day of the month, or the month's last day when it is shorter.
pub(super) fn shift_month(day: Date, forward: bool) -> Date {
    let months: i64 = if forward { 1 } else { -1 };
    day + months.months()
}

pub(super) fn day_label(day: Date) -> String {
    format!(
        "{}월 {}일 {}요일",
        day.month(),
        day.day(),
        WEEKDAYS[day.weekday().to_sunday_zero_offset() as usize],
    )
}

#[derive(Default)]
pub(super) struct DayItems<'a> {
    pub(super) tasks: Vec<(&'a CybercampusTask, DeadlineState)>,
    pub(super) todos: Vec<&'a CalendarTodo>,
    pub(super) events: Vec<&'a CalendarEvent>,
    pub(super) dates: Vec<&'a NoticeDate>,
}

/// One row of a day panel, before its kind-specific rendering.
pub(crate) enum DayEntry<'a> {
    Task(&'a CybercampusTask, DeadlineState),
    Todo(&'a CalendarTodo),
    Academic(&'a CalendarEvent),
    Date(&'a NoticeDate),
}

impl DayItems<'_> {
    /// The day panel's rows in time order, independent of where they came
    /// from; a finished todo sorts after everything still open.
    pub(crate) fn entries(&self) -> Vec<DayEntry<'_>> {
        let mut entries = Vec::with_capacity(self.len());
        entries.extend(
            self.tasks
                .iter()
                .map(|&(task, state)| DayEntry::Task(task, state)),
        );
        entries.extend(self.todos.iter().map(|todo| DayEntry::Todo(todo)));
        entries.extend(self.events.iter().map(|event| DayEntry::Academic(event)));
        entries.extend(self.dates.iter().map(|date| DayEntry::Date(date)));
        entries.sort_by_key(|entry| match entry {
            DayEntry::Task(task, _) => order_key(false, task_time(task), EntryKind::Task),
            DayEntry::Todo(todo) => order_key(todo.done, todo.time.as_deref(), EntryKind::Todo),
            DayEntry::Academic(_) => order_key(false, None, EntryKind::Academic),
            DayEntry::Date(date) => order_key(
                false,
                (date.end_day.is_none())
                    .then_some(date.time.as_deref())
                    .flatten(),
                EntryKind::Notice,
            ),
        });
        entries
    }

    pub(super) fn len(&self) -> usize {
        self.tasks.len() + self.todos.len() + self.events.len() + self.dates.len()
    }

    pub(super) fn cell_label(&self, day: Date, today: Date) -> String {
        let mut parts = vec![day_label(day)];
        if day == today {
            parts.push("오늘".into());
        }
        for (name, count) in [
            ("할 일", self.todos.iter().filter(|todo| !todo.done).count()),
            ("마감", self.tasks.len()),
            ("학사 일정", self.events.len()),
            ("공지 날짜", self.dates.len()),
        ] {
            if count > 0 {
                parts.push(format!("{name} {count}개"));
            }
        }
        parts.join(", ")
    }
}

pub(crate) fn notice_date_on(date: &NoticeDate, day: &str) -> bool {
    date.day.as_str() <= day && day <= date.end_day.as_deref().unwrap_or(&date.day)
}

/// An extraction can renumber ordinals after a revision. Count occurrences
/// within each identical signature so unrelated dates cannot change a key.
pub(crate) fn keyed_notice_dates<'a>(
    dates: impl IntoIterator<Item = &'a NoticeDate>,
) -> impl Iterator<Item = (&'a NoticeDate, String)> {
    let mut seen = HashMap::new();
    dates.into_iter().map(move |date| {
        let mut signature = format!("notice-{}:", date.document_id);
        for field in [
            Some(date.day.as_str()),
            date.time.as_deref(),
            date.end_day.as_deref(),
            date.end_time.as_deref(),
            Some(date.kind.as_str()),
            Some(date.label.as_str()),
        ] {
            match field {
                Some(value) => write!(signature, "{}:{value}", value.len()).unwrap(),
                None => signature.push_str("-:"),
            }
        }

        let occurrence = seen.entry(signature.clone()).or_insert(0);
        *occurrence += 1;
        let key = if *occurrence == 1 {
            signature
        } else {
            format!("{signature}:{occurrence}")
        };
        (date, key)
    })
}

pub(crate) fn calendar_event_on(event: &CalendarEvent, day: &str) -> bool {
    event.start_day.as_str() <= day && day <= event.end_day.as_str()
}

pub(crate) fn calendar_event_key(event: &CalendarEvent) -> String {
    let CalendarEvent {
        calendar_id, uid, ..
    } = event;
    format!("academic-{}:{calendar_id}{uid}", calendar_id.len())
}

pub(crate) fn notice_date_meta(date: &NoticeDate, clock: ClockFormat) -> String {
    let span = notice_date_span(date, clock);
    [date.label.as_str(), &span, "원문 확인"]
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(crate) fn calendar_event_meta(event: &CalendarEvent) -> String {
    let (Some(start), Some(end)) = (clock::day(&event.start_day), clock::day(&event.end_day))
    else {
        return "학교 학사 일정".into();
    };
    if start != end {
        let end_label = if start.year() != end.year() {
            format!("{}년 {}월 {}일", end.year(), end.month(), end.day())
        } else if start.month() != end.month() {
            format!("{}월 {}일", end.month(), end.day())
        } else {
            format!("{}일", end.day())
        };
        return format!(
            "{}월 {}일 ~ {end_label} · 학교 학사 일정",
            start.month(),
            start.day()
        );
    }
    "학교 학사 일정".into()
}

pub(super) const TIMED_REMINDERS: [i64; 5] = [0, 10, 30, 60, 1440];
pub(super) const UNTIMED_REMINDERS: [i64; 2] = [0, 1440];

pub(super) fn reminder_options(timed: bool) -> &'static [i64] {
    if timed {
        &TIMED_REMINDERS
    } else {
        &UNTIMED_REMINDERS
    }
}

pub(crate) fn reminder_label(minutes: i64, timed: bool, clock: ClockFormat) -> String {
    if !timed {
        let day = if minutes == 0 { "당일" } else { "전날" };
        return format!("{day} {}", clock::wall_time("09:00", clock));
    }
    match minutes {
        0 => "제시간",
        10 => "10분 전",
        30 => "30분 전",
        60 => "1시간 전",
        1440 => "하루 전",
        _ => "",
    }
    .into()
}

#[derive(Clone)]
pub(crate) struct TodoPrefill {
    pub(super) todo: TodoInput,
    pub(super) caution: &'static str,
}

fn todo_title(text: &str) -> String {
    let trimmed = text.trim();
    match trimmed.char_indices().nth(200) {
        None => trimmed.into(),
        Some(_) => trimmed.chars().take(199).chain(['…']).collect(),
    }
}

pub(crate) fn notice_date_todo(date: &NoticeDate) -> TodoPrefill {
    let label = if date.label.is_empty() {
        notice_date_kind(date)
    } else {
        &date.label
    };
    TodoPrefill {
        todo: TodoInput {
            title: todo_title(&format!("{label} · {}", date.title)),
            day: date.day.clone(),
            time: date.time.clone().filter(|time| time.as_str() < "24:00"),
            document_id: Some(date.document_id),
            ..TodoInput::default()
        },
        caution: "본문에서 찾은 날짜입니다. 원문에서 날짜와 시간을 확인한 뒤 저장하세요.",
    }
}

pub(super) fn calendar_event_todo(event: &CalendarEvent) -> TodoPrefill {
    TodoPrefill {
        todo: TodoInput {
            title: todo_title(&event.title),
            day: event.start_day.clone(),
            ..TodoInput::default()
        },
        caution: "학사 일정이 바뀌어도 이 할 일은 바뀌지 않습니다.",
    }
}

/// A todo row's secondary line on 오늘: its reminder and the memo's first
/// line, whichever exist.
pub(crate) fn todo_about(todo: &CalendarTodo, clock: ClockFormat) -> String {
    let reminder = todo.reminder_minutes.map(|minutes| {
        format!(
            "알림 {}",
            reminder_label(minutes, todo.time.is_some(), clock)
        )
    });
    let memo = todo.memo.lines().next().unwrap_or("").trim();
    [reminder, (!memo.is_empty()).then(|| memo.to_owned())]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(crate) fn task_day(task: &CybercampusTask) -> Option<&str> {
    task.due_at.as_deref()?.get(..10)
}

pub(crate) fn task_time(task: &CybercampusTask) -> Option<&str> {
    task.due_at.as_deref()?.get(11..16)
}

pub(crate) fn timed_mark(label: &str, time: Option<&str>, format: ClockFormat) -> String {
    time.map_or_else(
        || label.to_owned(),
        |time| format!("{label} {}", clock::wall_time(time, format)),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeadlineState {
    OnTime,
    Late,
}

pub(crate) fn deadline_state(task: &CybercampusTask, now: Timestamp) -> Option<DeadlineState> {
    if task.submitted_at.is_some() {
        return None;
    }
    let due = task.due_at.as_deref()?;
    let cutoff = kst_instant(task.late_due_at.as_deref().unwrap_or(due))?;
    let due = kst_instant(due)?;
    (now <= cutoff).then_some(if now > due {
        DeadlineState::Late
    } else {
        DeadlineState::OnTime
    })
}

/// A task's real end time, the order deadlines are listed in: a day-only
/// deadline ends at 23:59:59 KST, after any time that day, so the raw
/// `due_at` text would list it too early.
pub(crate) fn due_instant(task: &CybercampusTask) -> Option<Timestamp> {
    task.due_at.as_deref().and_then(kst_instant)
}

/// The indices of the tasks whose deadline is open at `now`, with whether
/// only the late window is left, soonest first.
pub(super) fn open_deadlines(
    tasks: &[CybercampusTask],
    now: Timestamp,
) -> Vec<(usize, DeadlineState)> {
    let mut open: Vec<_> = tasks
        .iter()
        .enumerate()
        .filter_map(|(index, task)| deadline_state(task, now).map(|state| (index, state)))
        .collect();
    open.sort_by_key(|&(index, _)| due_instant(&tasks[index]));
    open
}

/// A deadline's meta line on 오늘 and in the calendar: the course, and
/// whether only the late window is left.
pub(crate) fn task_meta(task: &CybercampusTask, state: DeadlineState) -> String {
    match state {
        DeadlineState::OnTime => task.course_name.clone(),
        DeadlineState::Late => format!("{} · 지각 제출 가능", task.course_name),
    }
}

pub(crate) fn task_todo(task: &CybercampusTask) -> Option<TodoPrefill> {
    Some(TodoPrefill {
        todo: TodoInput {
            title: todo_title(&task.title),
            day: task_day(task)?.into(),
            time: task_time(task).map(str::to_owned),
            memo: task.course_name.clone(),
            ..TodoInput::default()
        },
        caution: "사이버캠퍼스 마감이 바뀌어도 이 할 일은 바뀌지 않습니다.",
    })
}

pub(super) fn exported(todos: usize, deadlines: usize) -> String {
    let parts: Vec<String> = [(todos, "할 일"), (deadlines, "마감")]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, name)| format!("{name} {count}개"))
        .collect();
    format!(
        "{}를 내보냈습니다. 바뀐 일정은 다시 내보내야 반영됩니다.",
        parts.join("와 ")
    )
}

pub(super) fn saved_feedback(started: u64, current: u64, editing: bool) -> Option<&'static str> {
    (started == current).then_some(if editing {
        "할 일을 고쳤습니다."
    } else {
        "할 일을 추가했습니다."
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ClockFormat::{Twelve, TwentyFour};

    fn day(value: &str) -> Date {
        value.parse().unwrap()
    }

    fn event(end: &str) -> CalendarEvent {
        CalendarEvent {
            calendar_id: "academic".into(),
            uid: "1".into(),
            title: "수강 신청".into(),
            start_day: "2026-11-28".into(),
            end_day: end.into(),
        }
    }

    fn notice() -> NoticeDate {
        NoticeDate {
            document_id: 7,
            ordinal: 0,
            title: "제출 안내".into(),
            day: "2026-11-28".into(),
            time: Some("18:00".into()),
            end_day: Some("2026-12-02".into()),
            end_time: Some("24:00".into()),
            label: "제출 기간".into(),
            kind: "date".into(),
        }
    }

    #[test]
    fn notice_date_keys_survive_ordinal_changes_and_distinguish_duplicates() {
        let original = notice();
        let inserted = NoticeDate {
            time: Some("09:00".into()),
            ..original.clone()
        };
        let surviving = NoticeDate {
            ordinal: 1,
            ..original.clone()
        };
        let duplicate = NoticeDate {
            ordinal: 2,
            ..original.clone()
        };
        let (_, original_key) = keyed_notice_dates([&original]).next().unwrap();
        let revised: Vec<_> = keyed_notice_dates([&inserted, &surviving, &duplicate])
            .map(|(_, key)| key)
            .collect();
        assert_eq!(revised[1], original_key);
        assert_ne!(revised[0], original_key);
        assert_ne!(revised[2], original_key);
    }

    #[test]
    fn academic_event_keys_keep_the_calendar_and_uid_boundaries() {
        let mut first = event("2026-12-02");
        first.calendar_id = "a-b".into();
        first.uid = "c".into();
        let second = CalendarEvent {
            calendar_id: "a".into(),
            uid: "b-c".into(),
            ..first.clone()
        };
        assert_ne!(calendar_event_key(&first), calendar_event_key(&second));
    }

    fn task(due: &str) -> CybercampusTask {
        CybercampusTask {
            course_key: "course".into(),
            course_name: "자료구조".into(),
            category: "assignment".into(),
            item_id: "1".into(),
            label: "과제".into(),
            title: "  보고서 제출  ".into(),
            week: None,
            opens_at: None,
            due_at: Some(due.into()),
            late_due_at: None,
            status: None,
            submitted_at: None,
            pending: true,
            updated_at: String::new(),
        }
    }

    #[test]
    fn month_grid_covers_whole_weeks() {
        for (selected, first, last, count) in [
            ("2026-02-17", "2026-02-01", "2026-02-28", 4),
            ("2026-10-22", "2026-09-27", "2026-10-31", 5),
            ("2024-02-29", "2024-01-28", "2024-03-02", 5),
            ("2026-08-01", "2026-07-26", "2026-09-05", 6),
        ] {
            let weeks = month_weeks(day(selected));
            assert_eq!(weeks[0][0], day(first));
            assert_eq!(weeks.last().unwrap()[6], day(last));
            assert_eq!(weeks.len(), count);
            assert!(weeks.len() * 7 <= 62);
        }
    }

    #[test]
    fn month_shift_keeps_or_clamps_the_day() {
        assert_eq!(shift_month(day("2026-01-31"), true), day("2026-02-28"));
        assert_eq!(shift_month(day("2024-01-31"), true), day("2024-02-29"));
        assert_eq!(shift_month(day("2026-03-31"), false), day("2026-02-28"));
        assert_eq!(shift_month(day("2026-12-12"), true), day("2027-01-12"));
    }

    #[test]
    fn spans_include_both_ends_across_a_month_boundary() {
        let notice = notice();
        let event = event("2026-12-02");
        for (date, included) in [
            ("2026-11-27", false),
            ("2026-11-28", true),
            ("2026-12-01", true),
            ("2026-12-02", true),
            ("2026-12-03", false),
        ] {
            assert_eq!(notice_date_on(&notice, date), included);
            assert_eq!(calendar_event_on(&event, date), included);
        }
        let one_day = NoticeDate {
            end_day: None,
            ..notice
        };
        assert!(notice_date_on(&one_day, "2026-11-28"));
        assert!(!notice_date_on(&one_day, "2026-11-29"));
    }

    #[test]
    fn academic_metadata_shows_the_necessary_date_parts() {
        for (end, expected) in [
            ("2026-11-28", "학교 학사 일정"),
            ("2026-11-29", "11월 28일 ~ 29일 · 학교 학사 일정"),
            ("2026-12-02", "11월 28일 ~ 12월 2일 · 학교 학사 일정"),
            ("2027-01-03", "11월 28일 ~ 2027년 1월 3일 · 학교 학사 일정"),
        ] {
            assert_eq!(calendar_event_meta(&event(end)), expected);
        }
    }

    #[test]
    fn notice_metadata_joins_only_present_parts() {
        let mut notice = notice();
        assert_eq!(
            notice_date_meta(&notice, Twelve),
            "제출 기간 · 11월 28일 오후 6:00 ~ 12월 2일 밤 12:00 · 원문 확인"
        );
        assert_eq!(
            notice_date_meta(&notice, TwentyFour),
            "제출 기간 · 11월 28일 18:00 ~ 12월 2일 24:00 · 원문 확인"
        );
        notice.label.clear();
        notice.end_day = None;
        assert_eq!(notice_date_meta(&notice, Twelve), "원문 확인");
    }

    #[test]
    fn reminder_labels_follow_the_clock_for_untimed_todos() {
        assert_eq!(reminder_options(true).len(), 5);
        assert_eq!(reminder_options(false), [0, 1440]);
        for clock in [Twelve, TwentyFour] {
            assert_eq!(
                TIMED_REMINDERS.map(|m| reminder_label(m, true, clock)),
                ["제시간", "10분 전", "30분 전", "1시간 전", "하루 전"]
            );
        }
        assert_eq!(
            UNTIMED_REMINDERS.map(|m| reminder_label(m, false, Twelve)),
            ["당일 오전 9:00", "전날 오전 9:00"]
        );
        assert_eq!(
            UNTIMED_REMINDERS.map(|m| reminder_label(m, false, TwentyFour)),
            ["당일 09:00", "전날 09:00"]
        );
    }

    #[test]
    fn prefills_suggest_a_todo_with_its_source_context() {
        let mut notice = notice();
        notice.time = Some("24:00".into());
        let prefill = notice_date_todo(&notice);
        assert_eq!(prefill.todo.title, "제출 기간 · 제출 안내");
        assert_eq!(prefill.todo.day, notice.day);
        assert_eq!(prefill.todo.document_id, Some(7));
        assert_eq!(prefill.todo.time, None);
        notice.label.clear();
        notice.time = Some("13:00".into());
        assert_eq!(notice_date_todo(&notice).todo.title, "일정 · 제출 안내");
        assert_eq!(
            notice_date_todo(&notice).todo.time.as_deref(),
            Some("13:00")
        );

        let mut event = event("2026-12-02");
        event.title = format!("  {}  ", "가".repeat(201));
        let prefill = calendar_event_todo(&event);
        assert_eq!(prefill.todo.title, format!("{}…", "가".repeat(199)));
        assert_eq!(prefill.todo.title.chars().count(), 200);
        assert_eq!(prefill.todo.day, event.start_day);
        assert_eq!(prefill.todo.time, None);
        assert_eq!(todo_title(&"가".repeat(200)), "가".repeat(200));

        let timed = task_todo(&task("2026-11-28T14:05")).unwrap();
        assert_eq!(timed.todo.title, "보고서 제출");
        assert_eq!(timed.todo.day, "2026-11-28");
        assert_eq!(timed.todo.time.as_deref(), Some("14:05"));
        assert_eq!(timed.todo.memo, "자료구조");
        assert_eq!(timed.todo.document_id, None);
        assert_eq!(
            timed.caution,
            "사이버캠퍼스 마감이 바뀌어도 이 할 일은 바뀌지 않습니다."
        );
        let mut untimed = task("2026-11-28");
        untimed.title = format!(" {} ", "가".repeat(201));
        let untimed = task_todo(&untimed).unwrap();
        assert_eq!(untimed.todo.title, format!("{}…", "가".repeat(199)));
        assert_eq!(untimed.todo.day, "2026-11-28");
        assert_eq!(untimed.todo.time, None);
    }

    #[test]
    fn agenda_marks_follow_the_clock_and_keep_untimed_labels() {
        let assignment = task("2026-11-28T14:05");
        assert_eq!(
            timed_mark("마감", task_time(&assignment), Twelve),
            "마감 오후 2:05"
        );
        assert_eq!(
            timed_mark("마감", task_time(&assignment), TwentyFour),
            "마감 14:05"
        );
        assert_eq!(
            timed_mark("할 일", Some("09:20"), Twelve),
            "할 일 오전 9:20"
        );
        assert_eq!(timed_mark("할 일", None, TwentyFour), "할 일");
    }

    #[test]
    fn deadlines_use_the_late_window_and_end_of_day_kst() {
        let now = "2026-11-28T14:59:59Z".parse::<Timestamp>().unwrap();
        let mut assignment = task("2026-11-28");
        assert!(deadline_state(&assignment, now).is_some());
        assert!(deadline_state(&assignment, now + jiff::SignedDuration::from_secs(1)).is_none());
        assignment.due_at = Some("2026-11-28T19:00".into());
        assert!(deadline_state(&assignment, now).is_none());
        assignment.late_due_at = Some("2026-11-29T01:00".into());
        assert!(deadline_state(&assignment, now).is_some());
        assert_eq!(task_day(&assignment), Some("2026-11-28"));
        assignment.submitted_at = Some("2026-11-28T12:00".into());
        assert!(deadline_state(&assignment, now).is_none());
        assignment.submitted_at = None;
        assignment.due_at = None;
        assert!(deadline_state(&assignment, now).is_none());
    }

    #[test]
    fn open_deadlines_list_a_day_only_one_after_timed_ones_on_its_day() {
        let now = "2026-11-28T03:00:00Z".parse::<Timestamp>().unwrap();
        let mut submitted = task("2026-11-29T09:00");
        submitted.submitted_at = Some("2026-11-28T11:00".into());
        let tasks = [
            task("2026-11-30"),
            task("2026-11-30T18:00"),
            submitted,
            task("2026-11-29T23:00"),
            task("2026-11-27"),
        ];
        assert_eq!(
            open_deadlines(&tasks, now),
            [
                (3, DeadlineState::OnTime),
                (1, DeadlineState::OnTime),
                (0, DeadlineState::OnTime)
            ]
        );
    }

    #[test]
    fn cell_label_lists_only_open_todos_and_nonzero_categories() {
        let day = day("2026-11-28");
        let todo = |done| CalendarTodo {
            id: 1,
            title: "할 일".into(),
            day: day.to_string(),
            time: None,
            done,
            memo: String::new(),
            document_id: None,
            reminder_minutes: None,
        };
        let task = task("2026-11-28");
        let todos = [todo(false), todo(true)];
        let event = event("2026-11-28");
        let notice = notice();
        let items = DayItems {
            tasks: vec![(&task, DeadlineState::OnTime)],
            todos: todos.iter().collect(),
            events: vec![&event],
            dates: vec![&notice],
        };
        assert_eq!(
            items.cell_label(day, day),
            "11월 28일 토요일, 오늘, 할 일 1개, 마감 1개, 학사 일정 1개, 공지 날짜 1개"
        );
        assert_eq!(
            DayItems::default().cell_label(day, day.tomorrow().unwrap()),
            "11월 28일 토요일"
        );
    }

    #[test]
    fn day_entries_mix_kinds_by_time_and_finish_done_todos_last() {
        let key = "2026-11-28";
        let mut task = task("2026-11-28T12:00");
        task.title = "점심 과제".into();
        let open_early = CalendarTodo {
            id: 1,
            title: "아침 할 일".into(),
            day: key.into(),
            time: Some("09:00".into()),
            memo: String::new(),
            done: false,
            document_id: None,
            reminder_minutes: None,
        };
        let open_late = CalendarTodo {
            id: 2,
            title: "저녁 할 일".into(),
            time: Some("18:30".into()),
            ..open_early.clone()
        };
        let untimed = CalendarTodo {
            id: 3,
            title: "시간 없는 일".into(),
            time: None,
            ..open_early.clone()
        };
        let done_todo = CalendarTodo {
            id: 4,
            title: "끝낸 일".into(),
            time: Some("08:00".into()),
            done: true,
            ..open_early.clone()
        };
        let single = NoticeDate {
            document_id: 9,
            ordinal: 0,
            title: "접수 시작".into(),
            day: key.into(),
            time: Some("10:30".into()),
            end_day: None,
            end_time: None,
            label: "시작".into(),
            kind: "start".into(),
        };
        let school = event(key);
        let items = DayItems {
            tasks: vec![(&task, DeadlineState::OnTime)],
            todos: vec![&open_early, &open_late, &untimed, &done_todo],
            events: vec![&school],
            dates: vec![&single],
        };
        let order = items
            .entries()
            .into_iter()
            .map(|entry| match entry {
                DayEntry::Task(task, _) => format!("과제 {}", task.title),
                DayEntry::Todo(todo) => format!("할 일 {}", todo.title),
                DayEntry::Academic(event) => format!("학사 {}", event.title),
                DayEntry::Date(date) => format!("공지 {}", date.title),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            order,
            [
                "할 일 아침 할 일",
                "공지 접수 시작",
                "과제 점심 과제",
                "할 일 저녁 할 일",
                "할 일 시간 없는 일",
                "학사 수강 신청",
                "할 일 끝낸 일",
            ]
        );
    }

    #[test]
    fn todo_about_joins_its_reminder_and_first_memo_line() {
        let base = CalendarTodo {
            id: 1,
            title: "보고서".into(),
            day: "2026-11-28".into(),
            time: Some("09:00".into()),
            memo: String::new(),
            done: false,
            document_id: None,
            reminder_minutes: None,
        };
        assert_eq!(todo_about(&base, Twelve), "");
        let with_memo = CalendarTodo {
            memo: "  첫 줄 \n둘째 줄".into(),
            reminder_minutes: Some(30),
            ..base.clone()
        };
        assert_eq!(todo_about(&with_memo, Twelve), "알림 30분 전 · 첫 줄");
        let untimed = CalendarTodo {
            time: None,
            reminder_minutes: Some(1440),
            ..base
        };
        assert_eq!(todo_about(&untimed, TwentyFour), "알림 전날 09:00");
    }

    #[test]
    fn export_message_counts_todos_and_deadlines() {
        assert!(exported(2, 3).starts_with("할 일 2개와 마감 3개를 내보냈습니다."));
        assert!(exported(0, 1).starts_with("마감 1개를 내보냈습니다."));
        assert!(exported(4, 0).starts_with("할 일 4개를 내보냈습니다."));
    }

    #[test]
    fn save_feedback_is_only_for_the_form_that_started_the_write() {
        assert_eq!(saved_feedback(7, 7, false), Some("할 일을 추가했습니다."));
        assert_eq!(saved_feedback(7, 7, true), Some("할 일을 고쳤습니다."));
        assert_eq!(saved_feedback(7, 8, false), None);
        assert_eq!(saved_feedback(7, 8, true), None);
    }

    #[test]
    fn month_navigation_clamps_to_the_last_day_across_years() {
        for (from, forward, expected) in [
            ("2026-01-31", false, "2025-12-31"),
            ("2026-12-31", true, "2027-01-31"),
            ("2026-05-31", true, "2026-06-30"),
            ("2024-03-31", false, "2024-02-29"),
            ("2026-03-30", false, "2026-02-28"),
            ("2026-02-28", true, "2026-03-28"),
        ] {
            assert_eq!(shift_month(day(from), forward), day(expected), "{from}");
        }
    }

    #[test]
    fn month_grid_around_the_new_year() {
        for (selected, first, last, count) in [
            ("2026-12-31", "2026-11-29", "2027-01-02", 5),
            ("2027-01-01", "2026-12-27", "2027-02-06", 6),
        ] {
            let weeks = month_weeks(day(selected));
            assert_eq!(weeks[0][0], day(first));
            assert_eq!(weeks.last().unwrap()[6], day(last));
            assert_eq!(weeks.len(), count);
            assert_eq!(weeks[1][0], day(first) + 7.days());
        }
        assert_eq!(day_label(day("2026-12-27")), "12월 27일 일요일");
        assert_eq!(day_label(day("2027-01-01")), "1월 1일 금요일");
    }

    #[test]
    fn a_deadline_is_late_between_its_due_and_late_cutoff() {
        let at = |value: &str| value.parse::<Timestamp>().unwrap();
        let mut assignment = task("2026-11-28T19:00");
        assignment.late_due_at = Some("2026-11-29T01:00".into());
        for (now, state) in [
            ("2026-11-28T10:00:00Z", Some(DeadlineState::OnTime)),
            ("2026-11-28T10:00:01Z", Some(DeadlineState::Late)),
            ("2026-11-28T16:00:00Z", Some(DeadlineState::Late)),
            ("2026-11-28T16:00:01Z", None),
        ] {
            assert_eq!(deadline_state(&assignment, at(now)), state, "{now}");
        }
    }
}
