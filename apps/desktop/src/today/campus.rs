//! A local glance at the menu and the last seat observation.

use crate::clock::{self, ClockFormat};
use jiff::{civil::Date, ToSpan as _, ZonedDateTime};
use rhythm_core::{
    storage::meals::{Meal, MealCell, Meals},
    studium::model::Snapshot,
};

#[derive(Default)]
pub(super) struct Glance {
    pub(super) meal: Option<String>,
    pub(super) seats: Option<String>,
}

pub(super) fn glance(
    meals: Option<&Meals>,
    seats: Option<&Snapshot>,
    now: &ZonedDateTime,
    clock: ClockFormat,
) -> Glance {
    Glance {
        meal: meals.and_then(|meals| next_meal(meals, now)),
        seats: seats.and_then(|snapshot| {
            let id = &snapshot.preferences.view_room;
            let room = snapshot.rooms.iter().find(|room| room.id == id)?;
            let result = snapshot
                .results
                .iter()
                .find(|result| &result.room_id == id)?;
            let data = result.result.as_ref()?;
            let time = clock::archive_date(Some(&data.source_time), Some(clock));
            Some(format!(
                "{} · 남은 자리 {}개 · {} 기준",
                room.label, data.remaining, time
            ))
        }),
    }
}

/// The menu does not state serving hours for most meals. These boundaries
/// choose a meal category, not a claimed serving time.
fn next_meal(meals: &Meals, now: &ZonedDateTime) -> Option<String> {
    let korean_now = now
        .timestamp()
        .to_zoned_datetime(jiff::tz::TimeZone::fixed(clock::KST));
    let today = korean_now.date();
    let first = match korean_now.hour() {
        0..=9 => 0,
        10..=15 => 1,
        16..=19 => 2,
        _ => 3,
    };
    for offset in 0..2 {
        if offset == 0 && first == 3 {
            continue;
        }
        let day: Date = today + (offset as i64).days();
        let day_key = day.to_string();
        let menu = meals
            .weeks
            .iter()
            .flat_map(|week| &week.days)
            .find(|menu| menu.day == day_key)?;
        let breakfast = if menu.breakfast_korean.status == MealCell::Available {
            &menu.breakfast_korean
        } else if menu.breakfast_simple.status == MealCell::Available {
            &menu.breakfast_simple
        } else if menu.breakfast_korean.status == MealCell::Unknown {
            &menu.breakfast_korean
        } else {
            &menu.breakfast_simple
        };
        let categories: [(&str, &Meal); 3] = [
            ("조식", breakfast),
            ("컵밥", &menu.cup_rice),
            ("석식", &menu.dinner),
        ];
        for (index, (label, meal)) in categories.into_iter().enumerate() {
            if offset == 0 && index < first {
                continue;
            }
            if meal.status == MealCell::Unknown
                || (meal.status == MealCell::Available && meal.items.is_empty())
            {
                return None;
            }
            if meal.status == MealCell::Available {
                let when = if offset == 0 { "오늘" } else { "내일" };
                return Some(format!("{when} {label} · {}", meal.items.join(", ")));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use rhythm_core::storage::meals::{MealDay, MealStatus, MealWeek};
    use rhythm_core::studium::model::{
        AutomaticStatus, Preferences, Room, RoomState, RoomStatus, SeatData,
    };

    fn meal(status: MealCell, name: &str) -> Meal {
        Meal {
            status,
            items: if name.is_empty() {
                vec![]
            } else {
                vec![name.into()]
            },
            time: None,
        }
    }

    #[test]
    fn next_meal_skips_closed_meals_and_rolls_to_tomorrow() {
        let day = |date: &str| MealDay {
            day: date.into(),
            breakfast_korean: meal(MealCell::Unknown, ""),
            breakfast_simple: meal(MealCell::Available, "빵"),
            cup_rice: meal(MealCell::Available, "덮밥"),
            dinner: meal(MealCell::Closed, ""),
        };
        let meals = Meals {
            today: "2026-12-28".into(),
            weeks: vec![MealWeek {
                week: "2026-12-28".into(),
                source_id: "menu".into(),
                external_id: "1".into(),
                image_url: "https://example.invalid/menu".into(),
                status: MealStatus::Ok,
                low_resolution: false,
                days: vec![day("2026-12-28"), day("2026-12-29")],
                breakfast_common: None,
                drinks: None,
            }],
        };
        let now = |hour| {
            jiff::civil::date(2026, 12, 28)
                .at(hour, 0, 0, 0)
                .to_zoned_datetime(jiff::tz::TimeZone::fixed(clock::KST))
                .unwrap()
        };
        assert_eq!(
            next_meal(&meals, &now(9)).as_deref(),
            Some("오늘 조식 · 빵")
        );
        assert_eq!(
            next_meal(&meals, &now(12)).as_deref(),
            Some("오늘 컵밥 · 덮밥")
        );
        assert_eq!(
            next_meal(&meals, &now(18)).as_deref(),
            Some("내일 조식 · 빵")
        );
        let utc_evening = "2026-12-28T12:00:00Z"
            .parse::<jiff::Timestamp>()
            .unwrap()
            .to_zoned_datetime(jiff::tz::TimeZone::UTC);
        assert_eq!(
            next_meal(&meals, &utc_evening).as_deref(),
            Some("내일 조식 · 빵")
        );
        let mut unknown = meals;
        unknown.weeks[0].days[0].cup_rice = meal(MealCell::Unknown, "");
        assert_eq!(next_meal(&unknown, &now(12)), None);
        unknown.weeks[0].days.remove(0);
        assert_eq!(
            next_meal(&unknown, &now(21)).as_deref(),
            Some("내일 조식 · 빵")
        );
        unknown.weeks[0].days[0].cup_rice = meal(MealCell::Available, "");
        assert_eq!(next_meal(&unknown, &now(12)), None);
    }

    #[test]
    fn seat_glance_keeps_zero_and_the_observation_time() {
        let snapshot = Snapshot {
            rooms: vec![Room {
                id: "5",
                name: "열람실",
                label: "제5열람실",
                capacity: 100,
            }],
            preferences: Preferences::default(),
            job_id: None,
            running: false,
            results: vec![RoomState {
                room_id: "5".into(),
                status: RoomStatus::Ready,
                result: Some(SeatData {
                    total: 100,
                    used: 100,
                    remaining: 0,
                    source_time: "2026-12-28T03:00:00Z".into(),
                    seat_numbers: None,
                    source_url: String::new(),
                    layout: None,
                    layout_error: None,
                }),
                error: None,
                checked_at: None,
            }],
            automatic: AutomaticStatus {
                active: false,
                interval_minutes: 5,
                next_check_at: None,
                error: None,
            },
            favorites: Default::default(),
            alert_rules: Default::default(),
            alert_error: None,
        };
        let now = jiff::civil::date(2026, 12, 28)
            .at(12, 0, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::fixed(clock::KST))
            .unwrap();
        let text = glance(None, Some(&snapshot), &now, ClockFormat::TwentyFour)
            .seats
            .unwrap();
        assert!(text.contains("제5열람실 · 남은 자리 0개"));
        assert!(text.contains("2026년"));
        assert!(text.ends_with("기준"));
    }
}
