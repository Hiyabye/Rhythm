use super::*;
use crate::extensions;
use crate::storage::{
    UNDO_BODY_HASH, UNDO_CALENDAR_EVENTS, UNDO_DDAY, UNDO_FEED, UNDO_FEED_SYNC, UNDO_KNOWN_BOARDS,
    UNDO_LEGACY_INTERESTS, UNDO_LOGIN_GUARD, UNDO_MAIL, UNDO_MAIL_CC, UNDO_MAIL_NOTIFY,
    UNDO_MAIL_OPENED, UNDO_MEALS, UNDO_PREVIOUS_MANIFEST, UNDO_REMINDERS, UNDO_SKIPPED_TITLE,
    UNDO_TA_COURSES,
};

fn fixture() -> (tempfile::TempDir, Store) {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(&directory.path().join("reminders.db")).unwrap();
    store.set_enabled(extensions::CALENDAR, true).unwrap();
    store.set_enabled(extensions::PROACTIVE, true).unwrap();
    let mut settings = store.proactive_settings().unwrap();
    settings.notifications_enabled = true;
    settings.quiet_hours.enabled = false;
    store.proactive_save_settings(&settings).unwrap();
    (directory, store)
}
fn todo(store: &Store, title: &str, day: &str, time: Option<&str>, minutes: Option<i64>) -> i64 {
    store
        .calendar_create_todo(&TodoInput {
            title: title.into(),
            day: day.into(),
            time: time.map(Into::into),
            reminder_minutes: minutes,
            ..TodoInput::default()
        })
        .unwrap()
        .id
}
fn at(value: &str) -> DateTime {
    value.parse().unwrap()
}
fn due(store: &Store, now: &str) -> Vec<String> {
    store
        .calendar_due_reminders(at(now))
        .unwrap()
        .into_iter()
        .map(|reminder| reminder.title)
        .collect()
}
fn token(seed: u8) -> String {
    format!("{seed:02x}").repeat(32)
}
fn count(store: &Store, table: &str) -> i64 {
    store
        .connection
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

#[test]
fn reminder_choices_depend_on_whether_the_todo_has_a_time() {
    let (_directory, store) = fixture();
    for minutes in TIMED_REMINDERS {
        todo(&store, "시간", "2026-11-10", Some("09:00"), Some(minutes));
    }
    for minutes in UNTIMED_REMINDERS {
        todo(&store, "종일", "2026-11-10", None, Some(minutes));
    }
    for (time, minutes) in [
        (Some("09:00"), 5),
        (Some("09:00"), -10),
        (None, 10),
        (None, 60),
    ] {
        let result = store.calendar_create_todo(&TodoInput {
            title: "x".into(),
            day: "2026-11-10".into(),
            time: time.map(Into::into),
            reminder_minutes: Some(minutes),
            ..TodoInput::default()
        });
        assert!(result.is_err(), "{time:?} {minutes}");
    }
    let saved = store.calendar_todos("2026-11-10", "2026-11-10").unwrap();
    assert_eq!(saved.len(), 7);
    assert_eq!(saved[0].reminder_minutes, Some(0), "untimed first");
}

#[test]
fn due_reminders_are_sent_late_only_while_the_todo_is_ahead() {
    let (_directory, store) = fixture();
    todo(&store, "10분 전", "2026-11-10", Some("09:00"), Some(10));
    todo(&store, "제시간", "2026-11-10", Some("09:00"), Some(0));
    todo(
        &store,
        "하루 전 (놓침)",
        "2026-11-11",
        Some("08:00"),
        Some(1440),
    );
    todo(&store, "지난 할 일", "2026-11-10", Some("08:30"), Some(10));
    todo(&store, "당일 아침", "2026-11-10", None, Some(0));
    todo(&store, "내일 종일", "2026-11-11", None, Some(1440));
    todo(&store, "어제 아침 알림", "2026-11-10", None, Some(1440));
    todo(&store, "알림 없음", "2026-11-10", Some("09:00"), None);
    let done = todo(&store, "끝냄", "2026-11-10", Some("09:00"), Some(10));
    store.calendar_set_todo_done(done, true).unwrap();
    assert_eq!(
        due(&store, "2026-11-10 08:55"),
        ["10분 전", "어제 아침 알림", "하루 전 (놓침)"]
    );
    // An untimed todo's reminder lasts until its day ends.
    assert_eq!(
        due(&store, "2026-11-10 23:59"),
        ["당일 아침", "어제 아침 알림", "하루 전 (놓침)", "내일 종일"]
    );
    assert_eq!(due(&store, "2026-11-11 08:00"), ["내일 종일"]);
}

#[test]
fn reminders_need_the_calendar_and_notifications() {
    let (_directory, store) = fixture();
    todo(&store, "보고서", "2026-11-10", Some("09:00"), Some(10));
    let mut settings = store.proactive_settings().unwrap();
    settings.notifications_enabled = false;
    store.proactive_save_settings(&settings).unwrap();
    assert!(due(&store, "2026-11-10 08:55").is_empty());
    settings.notifications_enabled = true;
    store.proactive_save_settings(&settings).unwrap();
    store.set_enabled(extensions::PROACTIVE, false).unwrap();
    assert!(due(&store, "2026-11-10 08:55").is_empty());
    store.set_enabled(extensions::PROACTIVE, true).unwrap();
    store.set_enabled(extensions::CALENDAR, false).unwrap();
    assert!(due(&store, "2026-11-10 08:55").is_empty());
    store.set_enabled(extensions::CALENDAR, true).unwrap();
    assert_eq!(due(&store, "2026-11-10 08:55"), ["보고서"]);
}

#[test]
fn a_reserved_reminder_latches_until_the_todo_moves() {
    let (_directory, store) = fixture();
    let id = todo(&store, "보고서", "2026-11-10", Some("09:00"), Some(10));
    let now = at("2026-11-10 08:55");
    assert_eq!(
        store
            .calendar_reminder_reserve(id, &token(1), at("2026-11-10 08:40"))
            .unwrap(),
        None
    );
    let reserved = store
        .calendar_reminder_reserve(id, &token(1), now)
        .unwrap()
        .unwrap();
    assert_eq!((reserved.title.as_str(), reserved.minutes), ("보고서", 10));
    assert!(due(&store, "2026-11-10 08:55").is_empty());
    assert_eq!(
        store.calendar_reminder_reserve(id, &token(2), now).unwrap(),
        None
    );
    assert_eq!(count(&store, "calendar_reminder_attempts"), 1);
    assert_eq!(
        store.proactive_recent_delivery_attempts(600).unwrap(),
        1,
        "shares the rate window"
    );

    let edit = |title: &str, time: &str, minutes: i64| {
        store
            .calendar_update_todo(
                id,
                &TodoInput {
                    title: title.into(),
                    day: "2026-11-10".into(),
                    time: Some(time.into()),
                    reminder_minutes: Some(minutes),
                    ..TodoInput::default()
                },
            )
            .unwrap()
    };
    edit("보고서 (수정)", "09:00", 10);
    assert!(
        due(&store, "2026-11-10 08:55").is_empty(),
        "a retitled todo stays latched"
    );
    edit("보고서 (수정)", "09:30", 30);
    assert_eq!(due(&store, "2026-11-10 09:05"), ["보고서 (수정)"]);
}

#[test]
fn quiet_hours_and_the_shared_rate_limit_hold_a_reminder_back() {
    let (_directory, store) = fixture();
    let id = todo(&store, "보고서", "2099-01-01", Some("09:00"), Some(1440));
    let now = at("2098-12-31 10:00");
    let mut settings = store.proactive_settings().unwrap();
    let minutes = store.proactive_local_minutes().unwrap();
    let (start, end) = (
        (minutes + 24 * 60 - 1) % (24 * 60),
        (minutes + 2) % (24 * 60),
    );
    settings.quiet_hours.enabled = true;
    settings.quiet_hours.start = format!("{:02}:{:02}", start / 60, start % 60);
    settings.quiet_hours.end = format!("{:02}:{:02}", end / 60, end % 60);
    store.proactive_save_settings(&settings).unwrap();
    assert_eq!(
        store.calendar_reminder_reserve(id, &token(1), now).unwrap(),
        None
    );
    settings.quiet_hours.enabled = false;
    store.proactive_save_settings(&settings).unwrap();

    for _ in 0..proactive::MAX_DELIVERY_ATTEMPTS {
        store
            .connection
            .execute(
                "INSERT INTO studium_alert_attempts(attempted_at) VALUES(strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
                [],
            )
            .unwrap();
    }
    assert_eq!(
        store.calendar_reminder_reserve(id, &token(1), now).unwrap(),
        None
    );
    assert_eq!(count(&store, "calendar_reminder_attempts"), 0);
    assert_eq!(count(&store, "calendar_reminder_tokens"), 0);
    assert_eq!(
        due(&store, "2098-12-31 10:00"),
        ["보고서"],
        "held back, not dropped"
    );
    store
        .connection
        .execute("DELETE FROM studium_alert_attempts", [])
        .unwrap();
    assert!(store
        .calendar_reminder_reserve(id, &token(1), now)
        .unwrap()
        .is_some());
}

#[test]
fn a_click_token_opens_the_todo_day_once() {
    let (_directory, store) = fixture();
    let id = todo(&store, "보고서", "2026-11-10", Some("09:00"), Some(10));
    let now = at("2026-11-10 08:55");
    store
        .calendar_reminder_reserve(id, &token(1), now)
        .unwrap()
        .unwrap();
    assert_eq!(
        store.calendar_reminder_consume(&"0".repeat(64)).unwrap(),
        None
    );
    assert_eq!(store.calendar_reminder_consume("bad").unwrap(), None);
    assert_eq!(
        store
            .calendar_reminder_consume(&token(1))
            .unwrap()
            .as_deref(),
        Some("2026-11-10")
    );
    assert_eq!(
        store.calendar_reminder_consume(&token(1)).unwrap(),
        None,
        "one use"
    );

    // Turning the calendar or proactive extension off or deleting the todo drops tokens.
    let second = todo(&store, "둘째", "2026-11-10", Some("09:00"), Some(10));
    store
        .calendar_reminder_reserve(second, &token(2), now)
        .unwrap()
        .unwrap();
    store.set_enabled(extensions::CALENDAR, false).unwrap();
    store.set_enabled(extensions::CALENDAR, true).unwrap();
    assert_eq!(store.calendar_reminder_consume(&token(2)).unwrap(), None);
    let third = todo(&store, "셋째", "2026-11-10", Some("09:00"), Some(10));
    store
        .calendar_reminder_reserve(third, &token(3), now)
        .unwrap()
        .unwrap();
    store.calendar_delete_todo(third).unwrap();
    assert_eq!(count(&store, "calendar_reminder_tokens"), 0);
    // Three reminders used the rate window; clear it for the last cases.
    store
        .connection
        .execute("DELETE FROM calendar_reminder_attempts", [])
        .unwrap();
    let fourth = todo(&store, "넷째", "2026-11-10", Some("09:00"), Some(10));
    store
        .calendar_reminder_reserve(fourth, &token(4), now)
        .unwrap()
        .unwrap();
    store.set_enabled(extensions::PROACTIVE, false).unwrap();
    store.set_enabled(extensions::PROACTIVE, true).unwrap();
    assert_eq!(store.calendar_reminder_consume(&token(4)).unwrap(), None);
}

/// A reminder clicked while Rhythm is closed starts it with the token (#623),
/// so reopening keeps reminder tokens while seat-alert tokens still go.
#[test]
fn a_click_token_survives_a_restart_but_seat_tokens_do_not() {
    let (directory, store) = fixture();
    let id = todo(&store, "보고서", "2026-11-10", Some("09:00"), Some(10));
    store
        .calendar_reminder_reserve(id, &token(1), at("2026-11-10 08:55"))
        .unwrap()
        .unwrap();
    store
        .connection
        .execute(
            "INSERT INTO studium_alert_tokens(token_hash,room_id,rule_version,expires_at,created_at)
             VALUES(?1,'5',1,'9999-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')",
            [token(2)],
        )
        .unwrap();
    drop(store);
    let store = Store::open(&directory.path().join("reminders.db")).unwrap();
    assert_eq!(count(&store, "studium_alert_tokens"), 0);
    assert_eq!(
        store
            .calendar_reminder_consume(&token(1))
            .unwrap()
            .as_deref(),
        Some("2026-11-10")
    );
}

fn expiry(store: &Store, seed: u8) -> String {
    store
        .connection
        .query_row(
            "SELECT expires_at FROM calendar_reminder_tokens WHERE token_hash=?1",
            [token_digest(&token(seed))],
            |row| row.get(0),
        )
        .unwrap()
}
/// Moves the delivery clock, which only ever goes forward, to `to`.
fn advance_clock(store: &Store, to: &str) {
    store
        .connection
        .execute(
            "UPDATE proactive_delivery_clock SET max_observed_at=?1 WHERE id=1",
            [to],
        )
        .unwrap();
}

#[test]
fn a_click_token_lasts_until_the_end_of_the_todo_day() {
    let (_directory, store) = fixture();
    // Days relative to the real clock, which the token expiry follows.
    let today = jiff::ZonedDateTime::now().date();
    let ahead = (today + 2.days()).to_string();
    let reminded = at(&format!("{} 09:05", today + 1.day()));
    let first = todo(&store, "첫째", &ahead, Some("09:00"), Some(1440));
    let second = todo(&store, "둘째", &ahead, Some("09:00"), Some(1440));
    for (id, seed) in [(first, 1), (second, 2)] {
        store
            .calendar_reminder_reserve(id, &token(seed), reminded)
            .unwrap()
            .unwrap();
    }
    let end = day_end_utc(&ahead).unwrap();
    assert_eq!(expiry(&store, 1), end);
    let instant: jiff::Timestamp = end.parse().unwrap();
    let before = (instant - SignedDuration::from_millis(1))
        .strftime("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string();
    advance_clock(&store, &before);
    assert_eq!(
        store
            .calendar_reminder_consume(&token(1))
            .unwrap()
            .as_deref(),
        Some(ahead.as_str()),
        "the last moment of the day"
    );
    advance_clock(&store, &end);
    assert_eq!(store.calendar_reminder_consume(&token(2)).unwrap(), None);
}

#[test]
fn a_click_token_for_a_past_day_lasts_thirty_minutes() {
    let (_directory, store) = fixture();
    let id = todo(&store, "보고서", "2026-11-10", Some("09:00"), Some(10));
    store
        .calendar_reminder_reserve(id, &token(1), at("2026-11-10 08:55"))
        .unwrap()
        .unwrap();
    let seconds: f64 = store
        .connection
        .query_row(
            "SELECT (julianday(expires_at)-julianday(created_at))*86400
             FROM calendar_reminder_tokens",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!((seconds - 1800.0).abs() < 0.01, "{seconds}");
    let expires = expiry(&store, 1);
    advance_clock(&store, &expires);
    assert_eq!(store.calendar_reminder_consume(&token(1)).unwrap(), None);
}

#[test]
fn a_full_token_set_gives_up_the_click_that_expires_first() {
    let (_directory, store) = fixture();
    let filler = todo(&store, "이전", "2026-11-10", Some("09:00"), None);
    for seed in 0..MAX_REMINDER_TOKENS {
        store
            .connection
            .execute(
                "INSERT INTO calendar_reminder_tokens(token_hash,todo_id,expires_at,created_at)
                 VALUES(?1,?2,?3,'2026-01-01T00:00:00.000Z')",
                params![
                    token_digest(&token(seed as u8 + 10)),
                    filler,
                    format!("9999-01-01T00:00:00.{seed:03}Z")
                ],
            )
            .unwrap();
    }
    let id = todo(&store, "보고서", "2026-11-10", Some("09:00"), Some(10));
    assert!(store
        .calendar_reminder_reserve(id, &token(1), at("2026-11-10 08:55"))
        .unwrap()
        .is_some());
    assert_eq!(
        count(&store, "calendar_reminder_tokens"),
        MAX_REMINDER_TOKENS
    );
    let oldest: i64 = store
        .connection
        .query_row(
            "SELECT COUNT(*) FROM calendar_reminder_tokens WHERE token_hash=?1",
            [token_digest(&token(10))],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(oldest, 0, "the earliest expiry went first");
    assert_eq!(
        store
            .calendar_reminder_consume(&token(1))
            .unwrap()
            .as_deref(),
        Some("2026-11-10")
    );
}

#[test]
fn turning_notifications_off_drops_click_tokens() {
    let (_directory, store) = fixture();
    let id = todo(&store, "보고서", "2026-11-10", Some("09:00"), Some(10));
    store
        .calendar_reminder_reserve(id, &token(1), at("2026-11-10 08:55"))
        .unwrap()
        .unwrap();
    let mut settings = store.proactive_settings().unwrap();
    settings.notifications_enabled = false;
    store.proactive_save_settings(&settings).unwrap();
    assert_eq!(count(&store, "calendar_reminder_tokens"), 0);
    settings.notifications_enabled = true;
    store.proactive_save_settings(&settings).unwrap();
    assert_eq!(store.calendar_reminder_consume(&token(1)).unwrap(), None);
}

#[test]
fn schema_thirty_four_upgrades_todos_without_reminders() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("upgrade.db");
    {
        let store = Store::open(&path).unwrap();
        store.set_enabled(extensions::CALENDAR, true).unwrap();
        todo(&store, "예전 할 일", "2026-11-10", Some("09:00"), None);
        store
            .connection
            .execute_batch(&format!(
                "{UNDO_SKIPPED_TITLE}{UNDO_MAIL_CC}{UNDO_DDAY}{UNDO_TA_COURSES}{UNDO_MAIL_OPENED}{UNDO_MAIL_NOTIFY}{UNDO_MAIL}{UNDO_LEGACY_INTERESTS}{UNDO_LOGIN_GUARD}{UNDO_MEALS}{UNDO_CALENDAR_EVENTS}{UNDO_KNOWN_BOARDS}{UNDO_PREVIOUS_MANIFEST}{UNDO_BODY_HASH}{UNDO_FEED_SYNC}{UNDO_FEED}{UNDO_REMINDERS} PRAGMA user_version=34;"
            ))
            .unwrap();
    }
    let store = Store::open(&path).unwrap();
    assert_eq!(
        store.info().unwrap().schema_version,
        crate::storage::SCHEMA_VERSION
    );
    let todos = store.calendar_todos("2026-11-10", "2026-11-10").unwrap();
    assert_eq!(
        (todos[0].title.as_str(), todos[0].reminder_minutes),
        ("예전 할 일", None)
    );
}

#[test]
fn an_on_time_reminder_fires_once_in_a_short_window() {
    let (_directory, store) = fixture();
    let id = todo(&store, "제시간", "2026-11-10", Some("09:00"), Some(0));
    assert!(due(&store, "2026-11-10 08:59").is_empty());
    assert_eq!(due(&store, "2026-11-10 09:00"), ["제시간"]);
    assert_eq!(due(&store, "2026-11-10 09:04"), ["제시간"]);
    assert!(due(&store, "2026-11-10 09:05").is_empty());
    let now = at("2026-11-10 09:01");
    assert!(store
        .calendar_reminder_reserve(id, &token(1), now)
        .unwrap()
        .is_some());
    assert!(due(&store, "2026-11-10 09:01").is_empty());
    assert_eq!(
        store.calendar_reminder_reserve(id, &token(2), now).unwrap(),
        None
    );
}

#[test]
fn an_on_time_reminder_keeps_its_window_across_midnight() {
    let (_directory, store) = fixture();
    todo(&store, "자정 전", "2026-11-10", Some("23:58"), Some(0));
    assert_eq!(due(&store, "2026-11-10 23:59"), ["자정 전"]);
    assert_eq!(due(&store, "2026-11-11 00:02"), ["자정 전"]);
    assert!(due(&store, "2026-11-11 00:03").is_empty());
}

#[test]
fn the_cap_applies_after_the_window_filter() {
    let (_directory, store) = fixture();
    for index in 0..(MAX_DUE_REMINDERS + 5) {
        todo(
            &store,
            &format!("나중 {index}"),
            "2026-11-10",
            Some("09:00"),
            Some(10),
        );
    }
    todo(&store, "지금", "2026-11-10", Some("23:00"), Some(0));
    assert_eq!(due(&store, "2026-11-10 23:00"), ["지금"]);
}

#[test]
fn a_day_ends_at_the_first_local_midnight_or_an_hour_after_a_skipped_one() {
    // The values the code before #690 gave with `TZ` set to each zone.
    for (zone, day, expected) in [
        // Midnight skipped on 2018-11-04: the day ends at 01:00 -02:00.
        (
            "America/Sao_Paulo",
            "2018-11-03",
            Some("2018-11-04T03:00:00.000Z"),
        ),
        (
            "America/Sao_Paulo",
            "2018-11-04",
            Some("2018-11-05T02:00:00.000Z"),
        ),
        // Midnight of 2026-11-01 comes twice: the first, at -04:00, counts.
        (
            "America/Havana",
            "2026-10-31",
            Some("2026-11-01T04:00:00.000Z"),
        ),
        (
            "America/Havana",
            "2026-11-01",
            Some("2026-11-02T04:00:00.000Z"),
        ),
        // Midnight skipped on 2026-03-08: 01:00 -04:00.
        (
            "America/Havana",
            "2026-03-07",
            Some("2026-03-08T05:00:00.000Z"),
        ),
        (
            "America/New_York",
            "2026-03-08",
            Some("2026-03-09T04:00:00.000Z"),
        ),
        (
            "America/New_York",
            "2026-11-01",
            Some("2026-11-02T05:00:00.000Z"),
        ),
        ("Asia/Seoul", "2026-11-14", Some("2026-11-14T15:00:00.000Z")),
        ("Asia/Seoul", "x", None),
    ] {
        let zone_db = TimeZone::get(zone).unwrap();
        assert_eq!(
            day_end_utc_in(day, &zone_db).as_deref(),
            expected,
            "{zone} {day}"
        );
    }
}
