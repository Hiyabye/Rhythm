//! Recommendation labels and the rolling agenda.

use crate::{
    archive::PAGE_SIZE,
    calendar::format::{
        calendar_event_on, deadline_state, due_instant, keyed_notice_dates, notice_date_on,
        task_day, DeadlineState, WEEKDAYS,
    },
    clock::{archive_date, local_time},
};
use jiff::{civil::Date, ToSpan as _, ZonedDateTime};
use rhythm_core::{
    archive::model::DocumentItem,
    storage::{
        calendar::CalendarTodo,
        cybercampus::CybercampusTask,
        notice_dates::{CalendarEvent, CalendarNoticeDates, NoticeDate},
    },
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

pub(super) fn note(has_preferences: bool) -> &'static str {
    if has_preferences {
        "관심 설정과 저장·피드백을 반영한 추천"
    } else {
        "최근 공지 · 개인화 시작 전"
    }
}

pub(super) fn empty_message(sources_on: bool, has_preferences: bool) -> &'static str {
    match (sources_on, has_preferences) {
        (false, _) => "정보원 확장 기능이 꺼져 있어 새 추천은 표시하지 않습니다. 보관한 공지는 그대로 남아 있습니다.",
        (true, true) => "관심 분야와 맞는 소식을 아직 찾지 못했습니다.",
        (true, false) => "개인화 전에는 최근 공지를 표시합니다. 관심사를 설정하면 추천에 반영됩니다.",
    }
}

const DAY_NOTICE_LIMIT: usize = 5;
const LATER_DATE_LIMIT: usize = 5;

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
    pub(super) notices: Vec<DocumentItem>,
    pub(super) todos: Vec<CalendarTodo>,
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
    Notice(&'a DocumentItem),
    More(usize),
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
        let zone = now.time_zone();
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

        let mut notices = self
            .notices
            .iter()
            .filter(|item| local_time(&item.published_at, zone).is_some_and(|at| at.date() == day));
        items.extend(
            notices
                .by_ref()
                .take(DAY_NOTICE_LIMIT)
                .map(DayEntry::Notice),
        );
        let remainder = notices.count();
        if remainder > 0 {
            items.push(DayEntry::More(remainder));
        }
        items.extend(
            keyed_notice_dates(
                self.notice_dates()
                    .filter(|date| notice_date_on(date, &key)),
            )
            .map(|(date, id)| DayEntry::Date(date, id)),
        );
        items
    }

    pub(super) fn truncated(&self, now: &ZonedDateTime) -> bool {
        self.notices.len() == PAGE_SIZE as usize
            && self.notices.last().is_some_and(|item| {
                local_time(&item.published_at, now.time_zone())
                    .is_some_and(|at| at.date() >= now.date())
            })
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

    pub(super) fn all_deadlines(&self, previous: bool) -> bool {
        self.dates
            .as_ref()
            .map_or(previous, |data| data.all_deadlines)
    }

    pub(super) fn footnote(&self, show_tasks: bool, calendar: bool, all_deadlines: bool) -> String {
        week_footnote(
            show_tasks,
            calendar,
            self.dates
                .as_ref()
                .is_some_and(|data| !data.events.is_empty()),
            all_deadlines,
        )
    }
}

pub(super) fn week_deadlines(
    tasks: &[CybercampusTask],
    now: &ZonedDateTime,
) -> Vec<(usize, DeadlineState)> {
    let days = week_days(now.date());
    let first = days[0].to_string();
    let last = days[6].to_string();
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

pub(super) fn task_meta(task: &CybercampusTask, state: DeadlineState) -> String {
    match state {
        DeadlineState::OnTime => task.course_name.clone(),
        DeadlineState::Late => format!("{} · 지각 제출 가능", task.course_name),
    }
}

fn week_footnote(show_tasks: bool, calendar: bool, events: bool, all_deadlines: bool) -> String {
    let mut text = String::from("오늘 게시된 공지");
    if show_tasks {
        text.push_str(", 사이버캠퍼스에서 마지막으로 가져온 과제 마감");
    }
    if calendar {
        text.push_str(", 캘린더에 직접 만든 할 일");
        if events {
            text.push_str(", 학교 학사 일정");
        }
    }
    text.push_str(if show_tasks || calendar {
        "과 "
    } else {
        "와 "
    });
    text.push_str(if all_deadlines {
        "저장한 공지의 날짜, 모든 공지의 마감"
    } else {
        "저장한 공지의 본문에서 찾은 날짜"
    });
    text.push_str("입니다. 찾은 날짜는 틀릴 수 있으니 원문에서 확인하세요.");
    text
}

#[cfg(test)]
mod tests {
    use super::*;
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

    #[test]
    fn notes_follow_preferences() {
        assert_eq!(note(true), "관심 설정과 저장·피드백을 반영한 추천");
        assert_eq!(note(false), "최근 공지 · 개인화 시작 전");
    }

    #[test]
    fn empty_messages_follow_sources_and_preferences() {
        assert_eq!(
            empty_message(false, false),
            "정보원 확장 기능이 꺼져 있어 새 추천은 표시하지 않습니다. 보관한 공지는 그대로 남아 있습니다."
        );
        assert_eq!(
            empty_message(false, true),
            "정보원 확장 기능이 꺼져 있어 새 추천은 표시하지 않습니다. 보관한 공지는 그대로 남아 있습니다."
        );
        assert_eq!(
            empty_message(true, true),
            "관심 분야와 맞는 소식을 아직 찾지 못했습니다."
        );
        assert_eq!(
            empty_message(true, false),
            "개인화 전에는 최근 공지를 표시합니다. 관심사를 설정하면 추천에 반영됩니다."
        );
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

    fn notice(id: i64, published: &str) -> DocumentItem {
        DocumentItem {
            id,
            source_id: "main".into(),
            source_name: "일반공지".into(),
            title: "게시글".into(),
            author: None,
            category: None,
            published_at: published.into(),
            collected_at: String::new(),
            is_read: false,
            saved: false,
            historical: false,
            snippet: String::new(),
            content_status: "complete".into(),
            trashed: false,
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
            notices: (1..=7)
                .map(|id| notice(id, "2026-11-28T15:30:00Z"))
                .chain([notice(8, "2026-11-28"), notice(9, "2026-11-30")])
                .collect(),
            todos: vec![
                todo(1, "2026-11-29", false),
                todo(2, "2026-11-29", true),
                todo(3, "2026-11-30", false),
            ],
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
                    DayEntry::Notice(notice) => format!("notice {}", notice.id),
                    DayEntry::More(count) => format!("more {count}"),
                    DayEntry::Date(date, _) => format!("date {}", date.document_id),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            entries(true),
            [
                "task 1",
                "task 2",
                "todo 1",
                "academic term",
                "notice 1",
                "notice 2",
                "notice 3",
                "notice 4",
                "notice 5",
                "more 2",
                "date 10"
            ]
        );
        assert_eq!(
            entries(false),
            [
                "task 1", "task 2", "notice 1", "notice 2", "notice 3", "notice 4", "notice 5",
                "more 2", "date 10"
            ]
        );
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
    fn truncation_requires_a_full_page_with_the_last_notice_at_or_after_today() {
        let now = now();
        let mut data = WeekData {
            notices: (1..i64::from(PAGE_SIZE))
                .map(|id| notice(id, "2026-11-29"))
                .collect(),
            ..WeekData::default()
        };
        assert!(!data.truncated(&now));
        data.notices.push(notice(30, "2026-11-28T14:59:59Z"));
        assert!(!data.truncated(&now));
        data.notices.last_mut().unwrap().published_at = "2026-11-28T15:00:00Z".into();
        assert!(data.truncated(&now));
        data.notices.last_mut().unwrap().published_at = "2026-11-30".into();
        assert!(data.truncated(&now));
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
            task("later", "2026-12-06T14:00", None, false),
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
    fn a_week_load_is_only_current_on_its_requested_day() {
        let requested = day("2026-12-31");
        let load = WeekLoad {
            day: requested,
            data: WeekData::default(),
        };
        assert!(load.for_day(requested).is_some());
        assert!(load.for_day(day("2027-01-01")).is_none());
    }

    #[test]
    fn a_failed_date_reload_keeps_the_last_deadline_setting() {
        let mut data = WeekData {
            dates: Some(CalendarNoticeDates {
                all_deadlines: true,
                dates: vec![],
                academic: false,
                events: vec![],
            }),
            ..WeekData::default()
        };
        let enabled = data.all_deadlines(false);
        assert!(enabled);
        data.dates = None;
        assert!(data.all_deadlines(enabled));
        assert!(!data.all_deadlines(false));
        assert!(data
            .footnote(false, false, enabled)
            .contains("저장한 공지의 날짜, 모든 공지의 마감"));
    }

    #[test]
    fn footnote_follows_the_visible_layers_and_deadline_setting() {
        let end = "입니다. 찾은 날짜는 틀릴 수 있으니 원문에서 확인하세요.";
        for (tasks, calendar, events, prefix) in [
            (false, false, true, "오늘 게시된 공지와 "),
            (true, false, false, "오늘 게시된 공지, 사이버캠퍼스에서 마지막으로 가져온 과제 마감과 "),
            (false, true, false, "오늘 게시된 공지, 캘린더에 직접 만든 할 일과 "),
            (false, true, true, "오늘 게시된 공지, 캘린더에 직접 만든 할 일, 학교 학사 일정과 "),
            (true, true, false, "오늘 게시된 공지, 사이버캠퍼스에서 마지막으로 가져온 과제 마감, 캘린더에 직접 만든 할 일과 "),
            (true, true, true, "오늘 게시된 공지, 사이버캠퍼스에서 마지막으로 가져온 과제 마감, 캘린더에 직접 만든 할 일, 학교 학사 일정과 "),
        ] {
            assert_eq!(
                week_footnote(tasks, calendar, events, false),
                format!("{prefix}저장한 공지의 본문에서 찾은 날짜{end}")
            );
            assert_eq!(
                week_footnote(tasks, calendar, events, true),
                format!("{prefix}저장한 공지의 날짜, 모든 공지의 마감{end}")
            );
        }
    }
}
