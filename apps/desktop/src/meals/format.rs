//! The 식단 page's date math, week choice and labels, the helpers of
//! `MealsView.svelte`. Days are Korean dates as plain `YYYY-MM-DD`.

use crate::clock::{wall_time, ClockFormat};
use chrono::{Datelike as _, NaiveDate, TimeDelta};
use rhythm_core::storage::meals::{Meal, MealCell, MealDay, MealWeek, Meals};

pub(super) const WEEKDAYS: [&str; 7] = ["월", "화", "수", "목", "금", "토", "일"];

pub(super) fn shift(day: NaiveDate, days: i64) -> NaiveDate {
    day + TimeDelta::days(days)
}

/// Monday is 0, Sunday 6.
pub(super) fn weekday(day: NaiveDate) -> usize {
    day.weekday().num_days_from_monday() as usize
}

pub(super) fn monday(day: NaiveDate) -> NaiveDate {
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

/// The toolbar heading: the week from `start` to its Sunday.
pub(super) fn range(start: NaiveDate) -> String {
    format!(
        "{} – {}",
        short(&start.to_string()),
        short(&shift(start, 6).to_string())
    )
}

/// Today's week and only the week right after it; no other week stands in
/// for a missing one.
pub(super) fn weeks(meals: &Meals, today: NaiveDate) -> (Option<&MealWeek>, Option<&MealWeek>) {
    let monday = monday(today);
    let find = |day: NaiveDate| {
        let day = day.to_string();
        meals.weeks.iter().find(|week| week.week == day)
    };
    (find(monday), find(shift(monday, 7)))
}

/// The day a week switch selects: next week's Monday, or today back in this
/// week.
pub(super) fn switched_day(next: bool, today: NaiveDate) -> usize {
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

/// One row of the day panel: the meal's name, `매일` for a row printed once
/// for the whole week, and the cell.
pub(super) struct Row<'a> {
    pub(super) label: &'static str,
    pub(super) detail: Option<&'static str>,
    pub(super) meal: &'a Meal,
}

pub(super) fn rows<'a>(day: &'a MealDay, week: &'a MealWeek) -> Vec<Row<'a>> {
    let row = |label, meal| Row {
        label,
        detail: None,
        meal,
    };
    let daily = |label, meal| Row {
        label,
        detail: Some("매일"),
        meal,
    };
    let mut rows = vec![
        row("조식 · 한식", &day.breakfast_korean),
        row("조식 · 간편식", &day.breakfast_simple),
    ];
    rows.extend(
        week.breakfast_common
            .as_ref()
            .map(|meal| daily("조식 · 공통", meal)),
    );
    rows.push(row("컵밥", &day.cup_rice));
    rows.push(row("석식", &day.dinner));
    rows.extend(week.drinks.as_ref().map(|meal| daily("음료", meal)));
    rows
}

/// What a cell shows in place of items: `None` while it has a menu.
pub(super) fn status(meal: &Meal) -> Option<&'static str> {
    match meal.status {
        MealCell::Available => None,
        MealCell::Closed => Some("운영하지 않음"),
        MealCell::Unknown => Some("메뉴표에 없음"),
    }
}

/// A row's accessible name: `석식: 제육볶음, 김치, 18:00`.
pub(super) fn row_label(row: &Row, clock: ClockFormat) -> String {
    let mut parts = match status(row.meal) {
        Some(status) => vec![status.to_owned()],
        None => row.meal.items.clone(),
    };
    parts.extend(row.meal.time.as_deref().map(|time| wall_time(time, clock)));
    let name = match row.detail {
        Some(detail) => format!("{} ({detail})", row.label),
        None => row.label.to_owned(),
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

    fn date(value: &str) -> NaiveDate {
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
    }

    #[test]
    fn rows_name_each_meal_and_keep_the_daily_rows_only_when_printed() {
        let full = week("2026-11-23", true);
        let labels: Vec<_> = rows(&full.days[1], &full)
            .iter()
            .map(|row| row_label(row, Twelve))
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
        let bare = week("2026-11-23", false);
        let rows = rows(&bare.days[1], &bare);
        assert!(rows.iter().map(|row| row.label).eq([
            "조식 · 한식",
            "조식 · 간편식",
            "컵밥",
            "석식"
        ]));
        assert!(rows.iter().all(|row| row.detail.is_none()));
        assert_eq!(row_label(&rows[2], TwentyFour), "컵밥: 돈까스덮밥, 11:40");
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
