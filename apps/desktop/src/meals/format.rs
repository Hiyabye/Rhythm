//! The 식단 page's date math, week choice and labels.
//! Days are Korean dates as plain `YYYY-MM-DD`.

use crate::clock::{wall_time, ClockFormat};
use jiff::{
    civil::{Date, Time},
    ToSpan as _,
};
use rhythm_core::storage::meals::{Meal, MealCell, MealDay, MealWeek, Meals};

pub(super) const WEEKDAYS: [&str; 7] = ["월", "화", "수", "목", "금", "토", "일"];

/// The cafeteria every menu week belongs to.
pub(super) const CAFETERIA: &str = "벨라르미노 학사";

/// What a closed day reads in place of its daily rows.
pub(super) const CLOSED_DAY: &str = "이 날은 식당을 운영하지 않습니다.";

pub(super) fn shift(day: Date, days: i64) -> Date {
    day + days.days()
}

/// Monday is 0, Sunday 6.
pub(super) fn weekday(day: Date) -> usize {
    day.weekday().to_monday_zero_offset() as usize
}

pub(super) fn monday(day: Date) -> Date {
    shift(day, -(weekday(day) as i64))
}

/// `M/D` without leading zeros; a day that is not `YYYY-MM-DD` stays as is.
pub(super) fn short(day: &str) -> String {
    let number = |range| {
        day.get(range)
            .and_then(|part: &str| part.parse::<u32>().ok())
    };
    match (number(5..7), number(8..10)) {
        (Some(month), Some(date)) => format!("{month}/{date}"),
        _ => day.to_owned(),
    }
}

/// The toolbar heading: the cafeteria and the week from `start` to its
/// Sunday.
pub(super) fn heading(start: Date) -> String {
    format!("{CAFETERIA} · {}", range(start))
}

/// The week from `start` to its Sunday.
fn range(start: Date) -> String {
    format!(
        "{} – {}",
        short(&start.to_string()),
        short(&shift(start, 6).to_string())
    )
}

/// Today's week and only the week right after it; no other week stands in
/// for a missing one.
pub(super) fn weeks(meals: &Meals, today: Date) -> (Option<&MealWeek>, Option<&MealWeek>) {
    let monday = monday(today);
    let find = |day: Date| {
        let day = day.to_string();
        meals.weeks.iter().find(|week| week.week == day)
    };
    (find(monday), find(shift(monday, 7)))
}

/// The day a week switch selects: next week's Monday, or today back in this
/// week.
pub(super) fn switched_day(next: bool, today: Date) -> usize {
    if next {
        0
    } else {
        weekday(today)
    }
}

/// The tab a key selects: the arrows wrap, Home and End go to the ends, and
/// Enter and Space select the focused tab.
pub(super) fn key_target(key: &str, index: usize) -> Option<usize> {
    match key {
        "enter" | "space" => Some(index),
        "right" => Some((index + 1) % 7),
        "left" => Some((index + 6) % 7),
        "home" => Some(0),
        "end" => Some(6),
        _ => None,
    }
}

/// A day tab's accessible name: `월 11/23`, plus ` (오늘)` for today.
pub(super) fn tab_label(index: usize, day: &str, today: bool) -> String {
    format!(
        "{} {}{}",
        WEEKDAYS[index],
        short(day),
        if today { " (오늘)" } else { "" }
    )
}

/// The second line of a day tab: `오늘` on today, else `M/D`. The date stays
/// in today's accessible name.
pub(super) fn tab_date(day: &str, today: bool) -> String {
    if today {
        "오늘".into()
    } else {
        short(day)
    }
}

/// The meal a row belongs to; only the first three get the `다음` marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MealKind {
    Breakfast,
    CupRice,
    Dinner,
    Drinks,
}

/// One row of the day panel. The breakfast options share one `조식` group
/// label; every other meal is its own row.
pub(super) struct Row<'a> {
    pub(super) kind: MealKind,
    /// The group shown once in front of its options, `조식`.
    pub(super) group: Option<&'static str>,
    /// The option inside a group (`한식`, `간편식`, `공통`) or the meal's own
    /// label (`컵밥`, `석식`, `음료`).
    pub(super) label: &'static str,
    /// `매일` for a row printed once for the whole week.
    pub(super) detail: Option<&'static str>,
    pub(super) meal: &'a Meal,
}

impl Row<'_> {
    /// The full name: `조식 · 한식`, or the meal's own label.
    pub(super) fn name(&self) -> String {
        match self.group {
            Some(group) => format!("{group} · {}", self.label),
            None => self.label.to_owned(),
        }
    }
}

/// The day panel's content: whether every daily meal is closed, and the
/// rows it shows.
pub(super) struct Menu<'a> {
    pub(super) closed: bool,
    pub(super) rows: Vec<Row<'a>>,
}

/// Whether the cafeteria serves nothing at all that day (a weekend or
/// holiday): every daily meal is `Closed`.
pub(super) fn closed_day(day: &MealDay) -> bool {
    [
        &day.breakfast_korean,
        &day.breakfast_simple,
        &day.cup_rice,
        &day.dinner,
    ]
    .into_iter()
    .all(|meal| meal.status == MealCell::Closed)
}

/// The day's rows: one `조식` group with its options (한식, 간편식 and the
/// weekly 공통), then 컵밥, 석식 and the weekly 음료. A closed day becomes
/// one line and keeps only the weekly rows that have items.
pub(super) fn menu<'a>(day: &'a MealDay, week: &'a MealWeek) -> Menu<'a> {
    let breakfast_common = week.breakfast_common.as_ref().map(|meal| Row {
        kind: MealKind::Breakfast,
        group: Some("조식"),
        label: "공통",
        detail: Some("매일"),
        meal,
    });
    let drinks = week.drinks.as_ref().map(|meal| Row {
        kind: MealKind::Drinks,
        group: None,
        label: "음료",
        detail: Some("매일"),
        meal,
    });
    if closed_day(day) {
        let mut rows = Vec::new();
        if let Some(row) = breakfast_common.filter(|row| !row.meal.items.is_empty()) {
            rows.push(row);
        }
        if let Some(row) = drinks.filter(|row| !row.meal.items.is_empty()) {
            rows.push(row);
        }
        return Menu { closed: true, rows };
    }
    let mut rows = vec![
        Row {
            kind: MealKind::Breakfast,
            group: Some("조식"),
            label: "한식",
            detail: None,
            meal: &day.breakfast_korean,
        },
        Row {
            kind: MealKind::Breakfast,
            group: Some("조식"),
            label: "간편식",
            detail: None,
            meal: &day.breakfast_simple,
        },
    ];
    rows.extend(breakfast_common);
    rows.push(Row {
        kind: MealKind::CupRice,
        group: None,
        label: "컵밥",
        detail: None,
        meal: &day.cup_rice,
    });
    rows.push(Row {
        kind: MealKind::Dinner,
        group: None,
        label: "석식",
        detail: None,
        meal: &day.dinner,
    });
    rows.extend(drinks);
    Menu {
        closed: false,
        rows,
    }
}

/// A meal cell that offers something to eat; a closed or blank cell is not
/// marked `다음`.
fn served(meal: &Meal) -> bool {
    meal.status == MealCell::Available && !meal.items.is_empty()
}

/// `HH:MM` as minutes after midnight, or `None` when the menu prints none or
/// an unreadable one.
fn clock_minutes(value: &str) -> Option<i32> {
    if value.get(2..3) != Some(":") {
        return None;
    }
    let hours: i32 = value.get(..2)?.parse().ok()?;
    let minutes: i32 = value.get(3..5)?.parse().ok()?;
    ((0..24).contains(&hours) && (0..60).contains(&minutes)).then_some(hours * 60 + minutes)
}

/// The fixed hours that pick the upcoming meal when the menu prints no
/// serving time: breakfast lasts until 10:00, 컵밥 until 14:00.
const BREAKFAST_UNTIL: i32 = 10 * 60;
const CUP_RICE_UNTIL: i32 = 14 * 60;

/// The meal today's tab marks `다음`: the next one still ahead at `now`
/// (KST) that is actually served. The menu prints a serving time only for
/// 컵밥; when it does, that time replaces the 14:00 boundary. No time is
/// ever shown.
pub(super) fn next_meal(day: &MealDay, week: &MealWeek, now: Time) -> Option<MealKind> {
    if closed_day(day) {
        return None;
    }
    let minutes = i32::from(now.hour()) * 60 + i32::from(now.minute());
    let cup_rice_until = day
        .cup_rice
        .time
        .as_deref()
        .and_then(clock_minutes)
        .unwrap_or(CUP_RICE_UNTIL);
    let breakfast = served(&day.breakfast_korean)
        || served(&day.breakfast_simple)
        || week.breakfast_common.as_ref().is_some_and(served);
    [
        (MealKind::Breakfast, minutes < BREAKFAST_UNTIL, breakfast),
        (
            MealKind::CupRice,
            minutes < cup_rice_until,
            served(&day.cup_rice),
        ),
        (MealKind::Dinner, true, served(&day.dinner)),
    ]
    .into_iter()
    .find_map(|(kind, ahead, available)| (ahead && available).then_some(kind))
}

/// What a cell shows in place of items: `None` while it has a menu.
pub(super) fn status(meal: &Meal) -> Option<&'static str> {
    match meal.status {
        MealCell::Available => None,
        MealCell::Closed => Some("운영하지 않음"),
        MealCell::Unknown => Some("메뉴표에 없음"),
    }
}

/// A row's accessible name: `석식: 제육볶음, 김치, 18:00`; the row marked
/// `다음` ends with `, 다음`.
pub(super) fn row_label(row: &Row, clock: ClockFormat, next: bool) -> String {
    let mut parts = match status(row.meal) {
        Some(status) => vec![status.to_owned()],
        None => row.meal.items.clone(),
    };
    parts.extend(row.meal.time.as_deref().map(|time| wall_time(time, clock)));
    if next {
        parts.push("다음".to_owned());
    }
    let name = match row.detail {
        Some(detail) => format!("{} ({detail})", row.name()),
        None => row.name(),
    };
    format!("{name}: {}", parts.join(", "))
}

pub(super) fn footnote(low_resolution: bool) -> String {
    format!(
        "메뉴표 이미지에서 자동으로 읽은 글자입니다.{} 정확한 메뉴는 원본에서 확인해 주세요.",
        if low_resolution {
            " 작은 이미지에서 읽어 메뉴 이름이 원본과 다를 수 있습니다."
        } else {
            ""
        }
    )
}

pub(super) fn unreadable(next: bool) -> String {
    format!(
        "{} 메뉴는 원본 이미지에서 확인해 주세요.",
        if next { "다음 주" } else { "이번 주" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::ClockFormat::{Twelve, TwentyFour};
    use rhythm_core::storage::meals::MealStatus;

    fn date(value: &str) -> Date {
        value.parse().unwrap()
    }

    fn meal(status: MealCell, items: &[&str], time: Option<&str>) -> Meal {
        Meal {
            status,
            items: items.iter().map(|item| (*item).to_owned()).collect(),
            time: time.map(str::to_owned),
        }
    }

    fn week(monday: &str, daily: bool) -> MealWeek {
        let start = date(monday);
        MealWeek {
            week: monday.into(),
            source_id: "dorm-menu".into(),
            external_id: monday.into(),
            image_url: format!("https://example.invalid/{monday}.jpg"),
            status: MealStatus::Ok,
            low_resolution: false,
            days: (0..7)
                .map(|index| MealDay {
                    day: shift(start, index).to_string(),
                    breakfast_korean: meal(MealCell::Available, &["된장국"], None),
                    breakfast_simple: meal(MealCell::Unknown, &[], None),
                    cup_rice: meal(MealCell::Available, &["돈까스덮밥"], Some("11:40")),
                    dinner: meal(MealCell::Closed, &[], None),
                })
                .collect(),
            breakfast_common: daily.then(|| meal(MealCell::Available, &["시리얼"], None)),
            drinks: daily.then(|| meal(MealCell::Available, &["우유"], None)),
        }
    }

    fn closed(day: &mut MealDay) {
        for cell in [
            &mut day.breakfast_korean,
            &mut day.breakfast_simple,
            &mut day.cup_rice,
            &mut day.dinner,
        ] {
            *cell = meal(MealCell::Closed, &[], None);
        }
    }

    #[test]
    fn monday_weekday_shift_and_short_labels() {
        assert_eq!(monday(date("2026-11-25")), date("2026-11-23"));
        assert_eq!(monday(date("2026-11-23")), date("2026-11-23"));
        // Sunday belongs to the week that started six days before.
        assert_eq!(monday(date("2026-11-29")), date("2026-11-23"));
        // Across a month and a year.
        assert_eq!(monday(date("2026-12-03")), date("2026-11-30"));
        assert_eq!(monday(date("2027-01-01")), date("2026-12-28"));
        assert_eq!(shift(date("2026-12-28"), 6), date("2027-01-03"));
        assert_eq!(shift(date("2026-11-30"), -7), date("2026-11-23"));
        assert_eq!(weekday(date("2026-11-23")), 0);
        assert_eq!(weekday(date("2026-11-25")), 2);
        assert_eq!(weekday(date("2026-11-29")), 6);
        assert_eq!(short("2026-11-23"), "11/23");
        assert_eq!(short("2026-01-05"), "1/5");
        assert_eq!(short("soon"), "soon");
        assert_eq!(range(date("2026-11-23")), "11/23 – 11/29");
        assert_eq!(range(date("2026-11-30")), "11/30 – 12/6");
        assert_eq!(range(date("2026-12-28")), "12/28 – 1/3");
        assert_eq!(
            heading(date("2026-11-23")),
            "벨라르미노 학사 · 11/23 – 11/29"
        );
        assert_eq!(heading(date("2026-12-28")), "벨라르미노 학사 · 12/28 – 1/3");
    }

    #[test]
    fn only_this_week_and_the_one_right_after_are_shown() {
        let meals = Meals {
            today: "2026-11-25".into(),
            weeks: vec![week("2026-11-23", true), week("2026-11-30", true)],
        };
        let (current, next) = weeks(&meals, date("2026-11-25"));
        assert_eq!(current.unwrap().week, "2026-11-23");
        assert_eq!(next.unwrap().week, "2026-11-30");
        // On Sunday the same two weeks still count.
        let (current, next) = weeks(&meals, date("2026-11-29"));
        assert_eq!(current.unwrap().week, "2026-11-23");
        assert_eq!(next.unwrap().week, "2026-11-30");

        // This week is missing: next week does not stand in for it, and a
        // week two weeks out is not "next".
        let meals = Meals {
            today: "2026-11-25".into(),
            weeks: vec![week("2026-12-07", true)],
        };
        assert!(matches!(weeks(&meals, date("2026-11-25")), (None, None)));
        let meals = Meals {
            today: "2026-11-25".into(),
            weeks: vec![week("2026-11-30", true)],
        };
        let (current, next) = weeks(&meals, date("2026-11-25"));
        assert!(current.is_none());
        assert_eq!(next.unwrap().week, "2026-11-30");

        // This week and one two weeks out: there is no next week, so no
        // week switch.
        let meals = Meals {
            today: "2026-11-25".into(),
            weeks: vec![week("2026-11-23", true), week("2026-12-07", true)],
        };
        let (current, next) = weeks(&meals, date("2026-11-25"));
        assert_eq!(current.unwrap().week, "2026-11-23");
        assert!(next.is_none());
    }

    #[test]
    fn the_page_opens_on_today_and_switching_picks_monday_or_today() {
        // Opening selects today's weekday (Wednesday 11/25).
        assert_eq!(weekday(date("2026-11-25")), 2);
        assert_eq!(switched_day(true, date("2026-11-25")), 0);
        assert_eq!(switched_day(false, date("2026-11-25")), 2);
        assert_eq!(switched_day(false, date("2026-11-29")), 6);
    }

    #[test]
    fn arrows_wrap_and_home_end_go_to_the_ends() {
        assert_eq!(key_target("right", 2), Some(3));
        assert_eq!(key_target("right", 6), Some(0));
        assert_eq!(key_target("left", 2), Some(1));
        assert_eq!(key_target("left", 0), Some(6));
        assert_eq!(key_target("home", 4), Some(0));
        assert_eq!(key_target("end", 1), Some(6));
        assert_eq!(key_target("up", 3), None);
        assert_eq!(key_target("enter", 3), Some(3));
        assert_eq!(key_target("space", 5), Some(5));
        assert_eq!(key_target("tab", 3), None);
    }

    #[test]
    fn tabs_are_named_by_weekday_and_date_and_mark_today() {
        assert_eq!(tab_label(0, "2026-11-23", false), "월 11/23");
        assert_eq!(tab_label(2, "2026-11-25", true), "수 11/25 (오늘)");
        assert_eq!(tab_label(6, "2026-12-06", false), "일 12/6");
        // Today shows `오늘` where other days show their date; the name keeps
        // the date.
        assert_eq!(tab_date("2026-11-25", true), "오늘");
        assert_eq!(tab_date("2026-11-24", false), "11/24");
    }

    #[test]
    fn rows_group_breakfast_options_and_keep_the_daily_rows_only_when_printed() {
        let full = week("2026-11-23", true);
        let shown = menu(&full.days[1], &full);
        assert!(!shown.closed);
        let labels: Vec<_> = shown
            .rows
            .iter()
            .map(|row| row_label(row, Twelve, false))
            .collect();
        assert_eq!(
            labels,
            [
                "조식 · 한식: 된장국",
                "조식 · 간편식: 메뉴표에 없음",
                "조식 · 공통 (매일): 시리얼",
                "컵밥: 돈까스덮밥, 오전 11:40",
                "석식: 운영하지 않음",
                "음료 (매일): 우유",
            ]
        );
        assert!(shown.rows[..3]
            .iter()
            .all(|row| row.kind == MealKind::Breakfast && row.group == Some("조식")));
        assert_eq!(shown.rows[3].name(), "컵밥");
        assert_eq!(shown.rows[4].name(), "석식");
        assert_eq!(shown.rows[5].name(), "음료");
        assert_eq!(shown.rows[5].detail, Some("매일"));
        assert_eq!(
            row_label(&shown.rows[0], Twelve, true),
            "조식 · 한식: 된장국, 다음"
        );

        let bare = week("2026-11-23", false);
        let shown = menu(&bare.days[1], &bare);
        assert_eq!(
            shown
                .rows
                .iter()
                .map(|row| (row.group, row.label))
                .collect::<Vec<_>>(),
            [
                (Some("조식"), "한식"),
                (Some("조식"), "간편식"),
                (None, "컵밥"),
                (None, "석식"),
            ]
        );
        assert!(shown.rows.iter().all(|row| row.detail.is_none()));
        assert_eq!(
            row_label(&shown.rows[2], TwentyFour, false),
            "컵밥: 돈까스덮밥, 11:40"
        );
    }

    #[test]
    fn a_closed_day_is_one_line_and_keeps_only_weekly_rows_with_items() {
        let full = week("2026-11-23", true);
        let mut day = full.days[1].clone();
        closed(&mut day);
        assert!(closed_day(&day));
        let shown = menu(&day, &full);
        assert!(shown.closed);
        let labels: Vec<_> = shown
            .rows
            .iter()
            .map(|row| row_label(row, Twelve, false))
            .collect();
        assert_eq!(labels, ["조식 · 공통 (매일): 시리얼", "음료 (매일): 우유"]);

        // A weekly row with no items (closed or blank) is left out.
        let mut bare = full.clone();
        bare.breakfast_common = Some(meal(MealCell::Closed, &[], None));
        bare.drinks = Some(meal(MealCell::Unknown, &[], None));
        let shown = menu(&day, &bare);
        assert!(shown.closed);
        assert!(shown.rows.is_empty());

        // One blank daily cell is not a closed day.
        let mut partly = day.clone();
        partly.breakfast_simple = meal(MealCell::Unknown, &[], None);
        assert!(!closed_day(&partly));
        assert!(!menu(&partly, &full).closed);
        assert_eq!(menu(&partly, &full).rows.len(), 6);
    }

    #[test]
    fn the_next_marker_follows_the_clock_printed_cup_rice_time_and_service() {
        let full = week("2026-11-23", true);
        let mut day = full.days[1].clone();
        day.dinner = meal(MealCell::Available, &["불고기"], None);
        let at = |value: &str| value.parse::<Time>().unwrap();

        // The printed 컵밥 time 11:40 replaces the 14:00 boundary.
        assert_eq!(
            next_meal(&day, &full, at("09:59")),
            Some(MealKind::Breakfast)
        );
        assert_eq!(next_meal(&day, &full, at("10:00")), Some(MealKind::CupRice));
        assert_eq!(next_meal(&day, &full, at("11:39")), Some(MealKind::CupRice));
        assert_eq!(next_meal(&day, &full, at("11:40")), Some(MealKind::Dinner));
        assert_eq!(next_meal(&day, &full, at("23:59")), Some(MealKind::Dinner));

        // Without a printed time: before 10:00 조식, before 14:00 컵밥, else
        // 석식. An unreadable printed time falls back to 14:00.
        for unreadable in [None, Some("99:99"), Some("11"), Some("11.40")] {
            day.cup_rice.time = unreadable.map(str::to_owned);
            assert_eq!(
                next_meal(&day, &full, at("09:59")),
                Some(MealKind::Breakfast)
            );
            assert_eq!(next_meal(&day, &full, at("13:59")), Some(MealKind::CupRice));
            assert_eq!(next_meal(&day, &full, at("14:00")), Some(MealKind::Dinner));
        }

        // A closed or blank meal is never marked; the next served one is.
        let mut bare = week("2026-11-23", false);
        let mut day = bare.days[1].clone();
        day.breakfast_korean = meal(MealCell::Closed, &[], None);
        day.breakfast_simple = meal(MealCell::Unknown, &[], None);
        day.cup_rice = meal(MealCell::Closed, &[], None);
        day.dinner = meal(MealCell::Available, &["불고기"], None);
        bare.days[1] = day.clone();
        assert_eq!(next_meal(&day, &bare, at("09:00")), Some(MealKind::Dinner));
        day.cup_rice = meal(MealCell::Available, &["참치덮밥"], Some("11:40"));
        assert_eq!(next_meal(&day, &bare, at("09:00")), Some(MealKind::CupRice));
        day.cup_rice = meal(MealCell::Closed, &[], None);
        day.dinner = meal(MealCell::Closed, &[], None);
        assert_eq!(next_meal(&day, &bare, at("09:00")), None);

        // The weekly 공통 row serves breakfast too.
        let mut common_only = week("2026-11-23", true);
        common_only.days[1].breakfast_korean = meal(MealCell::Closed, &[], None);
        common_only.days[1].breakfast_simple = meal(MealCell::Unknown, &[], None);
        common_only.days[1].cup_rice = meal(MealCell::Closed, &[], None);
        let day = common_only.days[1].clone();
        assert!(!closed_day(&day));
        assert_eq!(
            next_meal(&day, &common_only, at("09:00")),
            Some(MealKind::Breakfast)
        );

        // A fully closed day has no marker even with weekly rows printed.
        let mut closed_day_menu = full.days[1].clone();
        closed(&mut closed_day_menu);
        assert_eq!(next_meal(&closed_day_menu, &full, at("09:00")), None);
    }

    #[test]
    fn cells_read_closed_or_missing_and_the_footnote_notes_small_images() {
        assert_eq!(
            status(&meal(MealCell::Closed, &[], None)),
            Some("운영하지 않음")
        );
        assert_eq!(
            status(&meal(MealCell::Unknown, &[], None)),
            Some("메뉴표에 없음")
        );
        assert_eq!(status(&meal(MealCell::Available, &["밥"], None)), None);
        assert_eq!(
            footnote(false),
            "메뉴표 이미지에서 자동으로 읽은 글자입니다. 정확한 메뉴는 원본에서 확인해 주세요."
        );
        assert_eq!(
            footnote(true),
            "메뉴표 이미지에서 자동으로 읽은 글자입니다. 작은 이미지에서 읽어 메뉴 이름이 원본과 다를 수 있습니다. 정확한 메뉴는 원본에서 확인해 주세요."
        );
        assert_eq!(
            unreadable(false),
            "이번 주 메뉴는 원본 이미지에서 확인해 주세요."
        );
        assert_eq!(
            unreadable(true),
            "다음 주 메뉴는 원본 이미지에서 확인해 주세요."
        );
    }
}
