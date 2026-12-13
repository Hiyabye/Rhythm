//! The academic calendar's events (#319) and the dormitory menu's weeks
//! (#318) as the feed mirror stores them.
use super::super::{archive::web_url, calendar::day_number};
use super::{short_text, MAX_TEXT};
use rhythm_feed::record::{Event, Meal, MealCell, MealDay, MealStatus, MealWeek};
use rusqlite::{params, Connection};

/// Stores a calendar event (#319); a malformed one is skipped and counted.
pub(super) fn upsert_event(transaction: &Connection, event: &Event) -> Result<bool, String> {
    let valid = short_text(&event.calendar_id)
        && short_text(&event.uid)
        && !event.title.trim().is_empty()
        && event.title.len() <= MAX_TEXT
        && day_number(&event.start_day).is_some()
        && day_number(&event.end_day).is_some()
        && event.end_day >= event.start_day;
    if !valid {
        return Ok(false);
    }
    transaction
        .execute(
            "INSERT INTO calendar_events(calendar_id,uid,title,start_day,end_day)
             VALUES(?1,?2,?3,?4,?5)
             ON CONFLICT(calendar_id,uid) DO UPDATE SET title=excluded.title,
               start_day=excluded.start_day,end_day=excluded.end_day",
            params![
                event.calendar_id,
                event.uid,
                event.title,
                event.start_day,
                event.end_day
            ],
        )
        .map_err(|e| e.to_string())?;
    Ok(true)
}

pub(super) fn remove_event(
    transaction: &Connection,
    calendar_id: &str,
    uid: &str,
) -> Result<(), String> {
    transaction
        .execute(
            "DELETE FROM calendar_events WHERE calendar_id=?1 AND uid=?2",
            params![calendar_id, uid],
        )
        .map(drop)
        .map_err(|e| e.to_string())
}

/// Bounds a menu cell must stay within; a real week has a handful of items.
const MAX_MEAL_ITEMS: usize = 24;
const MAX_MEAL_ITEM: usize = 200;

/// The days and week-shared rows of a readable week, stored as `menu`.
#[derive(serde::Serialize)]
struct StoredMenu<'a> {
    days: &'a [MealDay],
    breakfast_common: &'a Meal,
    drinks: &'a Meal,
}

/// Stores a menu week (#318), replacing whatever the mirror held for that
/// week; a malformed one is skipped and counted.
pub(super) fn upsert_meal_week(transaction: &Connection, week: &MealWeek) -> Result<bool, String> {
    let Some(monday) = day_number(&week.week) else {
        return Ok(false);
    };
    // 1970-01-01 was a Thursday, so day numbers of Mondays are 4 mod 7.
    let valid = monday.rem_euclid(7) == 4
        && short_text(&week.source_id)
        && short_text(&week.external_id)
        && web_url(&week.image_url, false);
    if !valid {
        return Ok(false);
    }
    let menu = match (week.status, &week.breakfast_common, &week.drinks) {
        (MealStatus::Unreadable, None, None) if week.days.is_empty() && !week.low_resolution => {
            None
        }
        (MealStatus::Ok, Some(breakfast_common), Some(drinks))
            if week.days.len() == 7
                && week.days.iter().zip(monday..).all(|(day, number)| {
                    day_number(&day.day) == Some(number)
                        && [
                            &day.breakfast_korean,
                            &day.breakfast_simple,
                            &day.cup_rice,
                            &day.dinner,
                        ]
                        .into_iter()
                        .all(valid_meal)
                })
                && valid_meal(breakfast_common)
                && valid_meal(drinks) =>
        {
            Some(
                serde_json::to_string(&StoredMenu {
                    days: &week.days,
                    breakfast_common,
                    drinks,
                })
                .map_err(|e| e.to_string())?,
            )
        }
        _ => return Ok(false),
    };
    transaction
        .execute(
            "INSERT INTO meal_weeks(week,source_id,external_id,image_url,status,low_resolution,menu)
             VALUES(?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(week) DO UPDATE SET source_id=excluded.source_id,
               external_id=excluded.external_id,image_url=excluded.image_url,
               status=excluded.status,low_resolution=excluded.low_resolution,menu=excluded.menu",
            params![
                week.week,
                week.source_id,
                week.external_id,
                week.image_url,
                if menu.is_some() { "ok" } else { "unreadable" },
                week.low_resolution,
                menu
            ],
        )
        .map_err(|e| e.to_string())?;
    Ok(true)
}

fn valid_meal(meal: &Meal) -> bool {
    let items = match meal.status {
        MealCell::Available => {
            !meal.items.is_empty()
                && meal.items.len() <= MAX_MEAL_ITEMS
                && meal.items.iter().all(|item| {
                    !item.trim().is_empty()
                        && item.len() <= MAX_MEAL_ITEM
                        && !item.contains(char::is_control)
                })
        }
        MealCell::Closed | MealCell::Unknown => meal.items.is_empty(),
    };
    let time = meal
        .time
        .as_deref()
        .is_none_or(super::super::calendar::valid_time);
    items && time
}
