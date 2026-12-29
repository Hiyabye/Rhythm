//! Recommendation labels and the rolling agenda.

use crate::{
    calendar::{
        entry::{order_key, EntryKind},
        format::{
            calendar_event_on, deadline_state, due_instant, keyed_notice_dates, notice_date_on,
            task_day, task_time, todo_about, DeadlineState, WEEKDAYS,
        },
    },
    clock::{archive_date, local_time, wall_time},
};
use jiff::{civil::Date, ToSpan as _, ZonedDateTime};
use rhythm_core::storage::{
    calendar::CalendarTodo,
    cybercampus::CybercampusTask,
    notice_dates::{CalendarEvent, CalendarNoticeDates, NoticeDate},
};

pub(super) fn pick_date(value: Option<&str>, today: &ZonedDateTime) -> String {
    let Some(day) = value.and_then(|value| local_time(value, today.time_zone())) else {
        return archive_date(value, None);
    };
    let short = short_day(day.date());
    if day.year() == today.year() {
        short
    } else {
        format!("{}년 {short}", day.year())
    }
}

const LATER_DATE_LIMIT: usize = 5;

/// An overdue todo's original date, in 오늘's row: "어제" for the day
/// before, otherwise the local date with its year once it differs.
pub(super) fn overdue_day_label(day: Date, today: Date) -> String {
    if day == today - 1.day() {
        "어제".into()
    } else if day.year() == today.year() {
        short_day(day)
    } else {
        format!("{}년 {}", day.year(), short_day(day))
    }
}

/// An overdue todo's secondary line: its original time and the reminder or
/// memo line a today todo shows.
pub(super) fn overdue_meta(todo: &CalendarTodo, clock: crate::clock::ClockFormat) -> String {
    let time = todo.time.as_deref().map(|time| wall_time(time, clock));
    let about = todo_about(todo, clock);
    [time, (!about.is_empty()).then_some(about)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(super) fn week_days(today: Date) -> [Date; 7] {
    std::array::from_fn(|i| today + (i as i64).days())
}

pub(super) fn week_day_label(day: Date, today: Date) -> &'static str {
    if day == today {
        "오늘"
    } else {
        WEEKDAYS[day.weekday().to_sunday_zero_offset() as usize]
    }
}

/// A day row's spoken name: the shown day name and number read as a date,
/// with the weekday included when the visual label is 오늘.
pub(super) fn week_day_name(day: Date, today: Date) -> String {
    let weekday = WEEKDAYS[day.weekday().to_sunday_zero_offset() as usize];
    let date = short_day(day);
    if day == today {
        format!("오늘 {date} {weekday}요일")
    } else {
        format!("{date} {weekday}요일")
    }
}

pub(super) fn short_day(day: Date) -> String {
    format!("{}월 {}일", day.month(), day.day())
}

pub(super) fn range_note(first: Date, last: Date) -> String {
    let end = if first.month() == last.month() {
        format!("{}일", last.day())
    } else {
        short_day(last)
    };
    format!("{} – {end}", short_day(first))
}

pub(super) struct WeekLoad {
    pub(super) day: Date,
    pub(super) data: WeekData,
}

impl WeekLoad {
    pub(super) fn for_day(&self, today: Date) -> Option<&WeekData> {
        (self.day == today).then_some(&self.data)
    }
}

#[derive(Default)]
pub(super) struct WeekData {
    pub(super) todos: Vec<CalendarTodo>,
    /// Undone todos from days before today, at most the core's bound.
    pub(super) overdue: Vec<CalendarTodo>,
    pub(super) dates: Option<CalendarNoticeDates>,
    /// Whether a layer (or the whole read) failed, so a day without
    /// entries may not be free.
    pub(super) failed: bool,
    /// Whether maintenance refused a layer: a wait, not a failure.
    pub(super) maintenance: bool,
}

pub(super) enum DayEntry<'a> {
    Task(&'a CybercampusTask, DeadlineState),
    Todo(&'a CalendarTodo),
    Academic(&'a CalendarEvent),
    Date(&'a NoticeDate, String),
}

impl WeekData {
    pub(super) fn items<'a>(
        &'a self,
        day: Date,
        now: &ZonedDateTime,
        tasks: &'a [CybercampusTask],
        calendar: bool,
    ) -> Vec<DayEntry<'a>> {
        let key = day.to_string();
        let utc = now.timestamp();
        let mut tasks: Vec<_> = tasks
            .iter()
            .filter(|task| task_day(task) == Some(&key))
            .filter_map(|task| deadline_state(task, utc).map(|state| (task, state)))
            .collect();
        tasks.sort_by_key(|(task, _)| due_instant(task));
        let mut items: Vec<_> = tasks
            .into_iter()
            .map(|(task, state)| DayEntry::Task(task, state))
            .collect();
        if calendar {
            items.extend(
                self.todos
                    .iter()
                    .filter(|todo| !todo.done && todo.day == key)
                    .map(DayEntry::Todo),
            );
            items.extend(
                self.dates
                    .iter()
                    .flat_map(|data| &data.events)
                    .filter(|event| calendar_event_on(event, &key))
                    .map(DayEntry::Academic),
            );
        }

        items.extend(
            keyed_notice_dates(
                self.notice_dates()
                    .filter(|date| notice_date_on(date, &key)),
            )
            .map(|(date, id)| DayEntry::Date(date, id)),
        );
        // One time order across kinds: tasks, todos, academic events and
        // notice dates mix by their wall-clock time; date-only entries after
        // the timed ones.
        items.sort_by_key(|entry| match entry {
            DayEntry::Task(task, _) => order_key(false, task_time(task), EntryKind::Task),
            DayEntry::Todo(todo) => order_key(false, todo.time.as_deref(), EntryKind::Todo),
            DayEntry::Academic(_) => order_key(false, None, EntryKind::Academic),
            DayEntry::Date(date, _) => order_key(
                false,
                (date.end_day.is_none())
                    .then_some(date.time.as_deref())
                    .flatten(),
                EntryKind::Notice,
            ),
        });
        items
    }

    fn notice_dates(&self) -> impl Iterator<Item = &NoticeDate> {
        self.dates.iter().flat_map(|data| &data.dates)
    }

    pub(super) fn later_dates(&self, last: Date) -> impl Iterator<Item = &NoticeDate> {
        let key = last.to_string();
        self.notice_dates()
            .filter(move |entry| entry.day > key)
            .take(LATER_DATE_LIMIT)
    }
}

pub(super) fn week_deadlines(
    tasks: &[CybercampusTask],
    now: &ZonedDateTime,
) -> Vec<(usize, DeadlineState)> {
    let days = week_days(now.date());
    let first = days[0].to_string();
    let last = (now.date() + 7.days()).to_string();
    let utc = now.timestamp();
    tasks
        .iter()
        .enumerate()
        .filter(|(_, task)| {
            task_day(task).is_some_and(|day| first.as_str() <= day && day <= last.as_str())
        })
        .filter_map(|(index, task)| deadline_state(task, utc).map(|state| (index, state)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::format::task_meta;
    use crate::clock::ClockFormat;
    use jiff::tz::{Offset, TimeZone};

    fn seoul() -> TimeZone {
        TimeZone::fixed(Offset::constant(9))
    }

    #[test]
    fn day_rows_are_read_as_dates() {
        let today = jiff::civil::date(2026, 11, 30);
        assert_eq!(week_day_name(today, today), "오늘 11월 30일 월요일");
        assert_eq!(
            week_day_name(today.tomorrow().unwrap(), today),
            "12월 1일 화요일"
        );
    }

    #[test]
    fn dates_use_the_local_year_and_keep_date_only_values() {
        let today = jiff::civil::date(2026, 11, 29)
            .at(12, 0, 0, 0)
            .to_zoned_datetime(seoul())
            .unwrap();
        assert_eq!(pick_date(Some("2026-06-03"), &today), "6월 3일");
        assert_eq!(pick_date(Some("2025-12-31"), &today), "2025년 12월 31일");
        assert_eq!(pick_date(Some("2025-12-31 15:30:00"), &today), "1월 1일");
        assert_eq!(
            pick_date(Some("2026-12-31T16:00:00Z"), &today),
            "2027년 1월 1일"
        );
        assert_eq!(pick_date(None, &today), "기록 없음");
        assert_eq!(pick_date(Some(""), &today), "기록 없음");
        assert_eq!(pick_date(Some("잘못된 날짜"), &today), "잘못된 날짜");
    }

    fn day(value: &str) -> Date {
        value.parse().unwrap()
    }

    fn now() -> ZonedDateTime {
        jiff::civil::date(2026, 11, 29)
            .at(10, 0, 0, 0)
            .to_zoned_datetime(seoul())
            .unwrap()
    }

    fn task(id: &str, due: &str, late: Option<&str>, submitted: bool) -> CybercampusTask {
        CybercampusTask {
            course_key: "course".into(),
            course_name: "자료구조".into(),
            category: "assignment".into(),
            item_id: id.into(),
            label: "과제".into(),
            title: "보고서 제출".into(),
            week: None,
            opens_at: None,
            due_at: Some(due.into()),
            late_due_at: late.map(str::to_owned),
            status: None,
            submitted_at: submitted.then(|| "2026-11-29T08:00".into()),
            pending: true,
            updated_at: String::new(),
        }
    }

    fn todo(id: i64, day: &str, done: bool) -> CalendarTodo {
        CalendarTodo {
            id,
            title: "복습".into(),
            day: day.into(),
            time: Some("13:00".into()),
            done,
            memo: String::new(),
            document_id: None,
            reminder_minutes: None,
        }
    }

    fn date(id: i64, day: &str, end: Option<&str>) -> NoticeDate {
        NoticeDate {
            document_id: id,
            ordinal: 0,
            title: "제출 안내".into(),
            day: day.into(),
            time: None,
            end_day: end.map(str::to_owned),
            end_time: None,
            label: "제출 기간".into(),
            kind: "date".into(),
        }
    }

    #[test]
    fn rolling_days_and_range_labels_across_months_and_years() {
        for (first, expected, labels, note) in [
            (
                "2026-11-29",
                [
                    "2026-11-29",
                    "2026-11-30",
                    "2026-12-01",
                    "2026-12-02",
                    "2026-12-03",
                    "2026-12-04",
                    "2026-12-05",
                ],
                ["오늘", "월", "화", "수", "목", "금", "토"],
                "11월 29일 – 12월 5일",
            ),
            (
                "2026-12-30",
                [
                    "2026-12-30",
                    "2026-12-31",
                    "2027-01-01",
                    "2027-01-02",
                    "2027-01-03",
                    "2027-01-04",
                    "2027-01-05",
                ],
                ["오늘", "목", "금", "토", "일", "월", "화"],
                "12월 30일 – 1월 5일",
            ),
            (
                "2026-12-01",
                [
                    "2026-12-01",
                    "2026-12-02",
                    "2026-12-03",
                    "2026-12-04",
                    "2026-12-05",
                    "2026-12-06",
                    "2026-12-07",
                ],
                ["오늘", "수", "목", "금", "토", "일", "월"],
                "12월 1일 – 7일",
            ),
        ] {
            let first = day(first);
            let window = week_days(first);
            assert_eq!(window, expected.map(day));
            assert_eq!(window.map(|day| week_day_label(day, first)), labels);
            assert_eq!(range_note(first, window[6]), note);
        }
    }

    #[test]
    fn entries_are_ordered_and_filter_closed_items_and_disabled_layers() {
        let now = now();
        let today = now.date();
        let tasks = [
            task("2", "2026-11-29T12:00", None, false),
            task("1", "2026-11-29T09:00", Some("2026-11-29T11:00"), false),
            task("submitted", "2026-11-29T12:00", None, true),
            task("closed", "2026-11-29T09:00", None, false),
            task("tomorrow", "2026-11-30", None, false),
        ];
        let data = WeekData {
            todos: vec![
                todo(1, "2026-11-29", false),
                todo(2, "2026-11-29", true),
                todo(3, "2026-11-30", false),
            ],
            overdue: Vec::new(),
            dates: Some(CalendarNoticeDates {
                all_deadlines: false,
                dates: vec![
                    date(10, "2026-11-28", Some("2026-11-30")),
                    date(11, "2026-11-30", None),
                ],
                academic: true,
                events: vec![CalendarEvent {
                    calendar_id: "academic".into(),
                    uid: "term".into(),
                    title: "등록".into(),
                    start_day: "2026-11-28".into(),
                    end_day: "2026-11-30".into(),
                }],
            }),
            failed: false,
            maintenance: false,
        };
        let entries = |calendar| {
            data.items(today, &now, &tasks, calendar)
                .into_iter()
                .map(|entry| match entry {
                    DayEntry::Task(task, _) => format!("task {}", task.item_id),
                    DayEntry::Todo(todo) => format!("todo {}", todo.id),
                    DayEntry::Academic(event) => format!("academic {}", event.uid),
                    DayEntry::Date(date, _) => format!("date {}", date.document_id),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            entries(true),
            ["task 1", "task 2", "todo 1", "academic term", "date 10"]
        );
        assert_eq!(entries(false), ["task 1", "task 2", "date 10"]);
        assert!(data.items(day("2026-12-01"), &now, &tasks, true).is_empty());
    }

    #[test]
    fn a_day_only_deadline_follows_timed_ones_on_its_day() {
        let now = now();
        let tasks = [
            task("day-only", "2026-11-30", None, false),
            task("evening", "2026-11-30T18:00", None, false),
        ];
        let data = WeekData::default();
        let ids: Vec<_> = data
            .items(day("2026-11-30"), &now, &tasks, false)
            .into_iter()
            .map(|entry| match entry {
                DayEntry::Task(task, _) => task.item_id.as_str(),
                _ => unreachable!("only tasks were seeded"),
            })
            .collect();
        assert_eq!(ids, ["evening", "day-only"]);
    }

    #[test]
    fn later_dates_start_after_the_last_day_and_stop_after_five() {
        let data = WeekData {
            dates: Some(CalendarNoticeDates {
                all_deadlines: false,
                dates: vec![
                    date(1, "2026-12-04", Some("2026-12-08")),
                    date(2, "2026-12-05", None),
                    date(3, "2026-12-06", None),
                    date(4, "2026-12-07", None),
                    date(5, "2026-12-10", None),
                    date(6, "2026-12-11", None),
                    date(7, "2026-12-12", None),
                    date(8, "2026-12-12", None),
                ],
                academic: false,
                events: vec![],
            }),
            ..WeekData::default()
        };
        let last = week_days(day("2026-11-29"))[6];
        let later = data
            .later_dates(last)
            .map(|entry| entry.document_id)
            .collect::<Vec<_>>();
        assert_eq!(later, [3, 4, 5, 6, 7]);
    }

    #[test]
    fn visible_deadlines_change_after_the_due_and_late_cutoff() {
        let tasks = [
            task("1", "2026-11-29T14:00", Some("2026-11-29T15:00"), false),
            task("later", "2026-12-07T14:00", None, false),
        ];
        let zone = now().time_zone().clone();
        for (time, state, meta) in [
            (
                "2026-11-29T14:00:00+09:00",
                Some(DeadlineState::OnTime),
                Some("자료구조"),
            ),
            (
                "2026-11-29T14:00:01+09:00",
                Some(DeadlineState::Late),
                Some("자료구조 · 지각 제출 가능"),
            ),
            (
                "2026-11-29T15:00:00+09:00",
                Some(DeadlineState::Late),
                Some("자료구조 · 지각 제출 가능"),
            ),
            ("2026-11-29T15:00:01+09:00", None, None),
        ] {
            let now = time
                .parse::<jiff::Timestamp>()
                .unwrap()
                .to_zoned_datetime(zone.clone());
            let deadlines = week_deadlines(&tasks, &now);
            assert_eq!(
                deadlines,
                state
                    .map(|state| (0, state))
                    .into_iter()
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                deadlines
                    .first()
                    .map(|&(index, state)| task_meta(&tasks[index], state))
                    .as_deref(),
                meta
            );
        }
    }

    #[test]
    fn overdue_labels_name_yesterday_or_their_original_date() {
        let today = day("2026-12-29");
        assert_eq!(overdue_day_label(day("2026-12-28"), today), "어제");
        assert_eq!(overdue_day_label(day("2026-12-22"), today), "12월 22일");
        assert_eq!(
            overdue_day_label(day("2025-12-30"), day("2026-01-01")),
            "2025년 12월 30일"
        );
    }

    #[test]
    fn overdue_meta_keeps_the_original_time_and_reminder_or_memo() {
        let mut item = todo(1, "2026-11-28", false);
        item.time = Some("18:30".into());
        assert_eq!(overdue_meta(&item, ClockFormat::Twelve), "오후 6:30");
        item.memo = "도서관\n돈 챙기기".into();
        item.reminder_minutes = Some(30);
        assert_eq!(
            overdue_meta(&item, ClockFormat::Twelve),
            "오후 6:30 · 알림 30분 전 · 도서관"
        );
    }

    #[test]
    fn entries_of_a_day_are_ordered_by_time_not_by_kind() {
        let now = now();
        let today = now.date();
        let task = task("2", "2026-11-29T12:00", None, false);
        let mut early = date(10, "2026-11-29", None);
        early.time = Some("08:00".into());
        let data = WeekData {
            todos: vec![todo(1, "2026-11-29", false)],
            dates: Some(CalendarNoticeDates {
                all_deadlines: false,
                dates: vec![early],
                academic: false,
                events: vec![],
            }),
            ..WeekData::default()
        };
        let labels = data
            .items(today, &now, std::slice::from_ref(&task), true)
            .into_iter()
            .map(|entry| match entry {
                DayEntry::Task(task, _) => format!("task {}", task.item_id),
                DayEntry::Todo(todo) => format!("todo {}", todo.id),
                DayEntry::Date(date, _) => format!("date {}", date.document_id),
                DayEntry::Academic(_) => unreachable!(),
            })
            .collect::<Vec<_>>();
        // 08:00 notice date, 12:00 task, 13:00 todo.
        assert_eq!(labels, ["date 10", "task 2", "todo 1"]);
    }

    #[test]
    fn a_week_load_is_only_current_on_its_requested_day() {
        let requested = day("2026-12-31");
        let load = WeekLoad {
            day: requested,
            data: WeekData::default(),
        };
        assert!(load.for_day(requested).is_some());
        assert!(load.for_day(day("2027-01-01")).is_none());
    }
}
