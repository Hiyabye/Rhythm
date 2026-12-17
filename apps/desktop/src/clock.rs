//! Korean time formatting for the 12/24-hour setting (`settings.clock_format`).
//! Every displayed time goes through these helpers with
//! the setting from the snapshot, which `Event::ClockFormatChanged` keeps
//! current.

use jiff::{
    civil::{Date, DateTime, Time},
    tz::{Offset, TimeZone},
    Timestamp, ZonedDateTime,
};

/// Korean time, which has no daylight saving time: a fixed offset, never the
/// `Asia/Seoul` database entry.
pub(crate) const KST: Offset = Offset::constant(9);

#[cfg(all(test, target_os = "macos"))]
std::thread_local! {
    // The screenshot generator owns this test thread and its GPUI executor.
    pub(crate) static SCREENSHOT_TIME: std::cell::Cell<Option<Timestamp>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
std::thread_local! {
    // How far a view test on this thread (and its GPUI executor) has moved
    // the window's clock ahead, to let time pass without waiting.
    pub(crate) static TEST_SHIFT: std::cell::Cell<jiff::SignedDuration> =
        const { std::cell::Cell::new(jiff::SignedDuration::ZERO) };
}

pub(crate) fn utc_now() -> Timestamp {
    #[cfg(all(test, target_os = "macos"))]
    if let Some(now) = SCREENSHOT_TIME.get() {
        return now;
    }
    #[cfg(test)]
    return Timestamp::now() + TEST_SHIFT.get();
    #[cfg(not(test))]
    Timestamp::now()
}

pub(crate) fn local_now() -> ZonedDateTime {
    utc_now().to_zoned_datetime(TimeZone::system())
}

/// A stored day, `YYYY-MM-DD` only: jiff's parser also reads other ISO 8601
/// forms (`20261205`, a day with a time), which core never writes.
pub(crate) fn day(value: &str) -> Option<Date> {
    value
        .parse::<Date>()
        .ok()
        .filter(|day| day.to_string() == value)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClockFormat {
    /// `오후 9:30`, the default.
    Twelve,
    /// `21:30`.
    TwentyFour,
}

impl ClockFormat {
    /// Core accepts only `12h` and `24h`.
    pub(crate) fn from_setting(value: &str) -> Self {
        if value == "24h" {
            Self::TwentyFour
        } else {
            Self::Twelve
        }
    }
}

/// `오후 9:30` or `21:30`, with seconds when asked.
pub(crate) fn time(value: Time, seconds: bool, format: ClockFormat) -> String {
    match (format, seconds) {
        (ClockFormat::TwentyFour, true) => value.strftime("%H:%M:%S").to_string(),
        (ClockFormat::TwentyFour, false) => value.strftime("%H:%M").to_string(),
        (ClockFormat::Twelve, true) => format!("{} {}", half(value), value.strftime("%-I:%M:%S")),
        (ClockFormat::Twelve, false) => format!("{} {}", half(value), value.strftime("%-I:%M")),
    }
}

/// 오전 or 오후: jiff's `%p` writes only English.
pub(crate) fn half(value: Time) -> &'static str {
    if value.hour() < 12 {
        "오전"
    } else {
        "오후"
    }
}

/// A stored local wall-clock `HH:MM`. `24:00` reads as `오후 12:00` in
/// 12-hour form; callers show the end of a day themselves.
pub(crate) fn wall_time(value: &str, format: ClockFormat) -> String {
    let Some((hours, minutes)) = value.get(..2).zip(value.get(3..5)) else {
        return value.into();
    };
    match format {
        ClockFormat::TwentyFour => format!("{hours}:{minutes}"),
        ClockFormat::Twelve => match hours.parse::<u32>() {
            Ok(hour) => format!(
                "{} {}:{minutes}",
                if hour < 12 { "오전" } else { "오후" },
                match hour % 12 {
                    0 => 12,
                    hour => hour,
                }
            ),
            Err(_) => value.into(),
        },
    }
}

/// `2026년 1월 1일`, with the time in `time`'s format when given. Reads
/// `YYYY-MM-DD HH:MM:SS` as UTC (collection times), `YYYY-MM-DD` as a local day
/// and RFC 3339 with its offset; anything else is returned as it is.
pub(crate) fn archive_date(value: Option<&str>, time: Option<ClockFormat>) -> String {
    archive_date_in(value, time, &TimeZone::system())
}

/// A stored time as wall-clock time in `zone`: `YYYY-MM-DD HH:MM:SS` is UTC
/// (collection times), `YYYY-MM-DD` a local day and RFC 3339 carries its
/// offset; anything else is `None`.
pub(crate) fn local_time(value: &str, zone: &TimeZone) -> Option<DateTime> {
    if value.len() == 10 {
        day(value).map(|day| day.to_datetime(Time::midnight()))
    } else if value.len() == 19 && value.as_bytes()[10] == b' ' {
        // jiff's parser would also read `YYYY-MM-DD HH:MM+09` and drop the
        // offset; a collection time is exactly this form.
        let utc = value
            .parse::<DateTime>()
            .ok()
            .filter(|at| at.strftime("%Y-%m-%d %H:%M:%S").to_string() == value)?;
        let utc = Offset::UTC.to_timestamp(utc).ok()?;
        Some(zone.to_datetime(utc))
    } else {
        value
            .parse::<Timestamp>()
            .ok()
            .map(|at| zone.to_datetime(at))
    }
}

fn archive_date_in(value: Option<&str>, format: Option<ClockFormat>, zone: &TimeZone) -> String {
    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return "기록 없음".into();
    };
    let Some(local) = local_time(value, zone) else {
        return value.into();
    };
    let day = format!("{}년 {}월 {}일", local.year(), local.month(), local.day());
    match format {
        Some(format) => format!("{day} {}", time(local.time(), false, format)),
        None => day,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(hours: i8) -> TimeZone {
        TimeZone::fixed(Offset::constant(hours))
    }

    const TWELVE: ClockFormat = ClockFormat::Twelve;
    const TWENTY_FOUR: ClockFormat = ClockFormat::TwentyFour;

    #[test]
    fn wall_times_follow_the_setting_at_midnight_noon_and_evening() {
        let times = ["00:05", "12:00", "21:30"];
        assert_eq!(
            times.map(|value| wall_time(value, TWELVE)),
            ["오전 12:05", "오후 12:00", "오후 9:30"]
        );
        assert_eq!(times.map(|value| wall_time(value, TWENTY_FOUR)), times);
        assert_eq!(wall_time("9", TWELVE), "9");
    }

    #[test]
    fn collection_times_are_utc_shown_in_the_local_zone() {
        let seoul = fixed(9);
        assert_eq!(
            archive_date_in(Some("2026-01-01 12:05:00"), Some(TWELVE), &seoul),
            "2026년 1월 1일 오후 9:05"
        );
        assert_eq!(
            archive_date_in(Some("2026-01-01 15:05:00"), Some(TWENTY_FOUR), &seoul),
            "2026년 1월 2일 00:05"
        );
    }

    #[test]
    fn calendar_days_stay_put_in_every_zone() {
        assert_eq!(archive_date(Some("2026-01-01"), None), "2026년 1월 1일");
        for hours in [9, -8, -10] {
            let zone = fixed(hours);
            assert_eq!(
                archive_date_in(Some("2026-01-01"), None, &zone),
                "2026년 1월 1일"
            );
            assert_eq!(
                archive_date_in(Some("2026-01-01 23:15:00"), Some(TWELVE), &zone),
                archive_date_in(Some("2026-01-01T23:15:00Z"), Some(TWELVE), &zone),
            );
        }
    }

    #[test]
    fn missing_and_unreadable_values() {
        let zone = TimeZone::UTC;
        assert_eq!(archive_date_in(None, None, &zone), "기록 없음");
        assert_eq!(archive_date_in(Some(""), None, &zone), "기록 없음");
        assert_eq!(
            archive_date_in(Some("잘못된 날짜"), None, &zone),
            "잘못된 날짜"
        );
    }

    #[test]
    fn times_with_seconds() {
        let at = Time::constant(0, 7, 9, 0);
        assert_eq!(time(at, true, TWELVE), "오전 12:07:09");
        assert_eq!(time(at, true, TWENTY_FOUR), "00:07:09");
        assert_eq!(ClockFormat::from_setting("24h"), TWENTY_FOUR);
        assert_eq!(ClockFormat::from_setting("12h"), TWELVE);
    }

    #[test]
    fn clock_text_at_the_edges_of_the_day() {
        let at = |value: &str| value.parse::<Time>().unwrap();
        for (value, twelve, twenty_four) in [
            ("00:00:00", "오전 12:00:00", "00:00:00"),
            ("11:59:59", "오전 11:59:59", "11:59:59"),
            ("12:00:00", "오후 12:00:00", "12:00:00"),
            ("13:05:09", "오후 1:05:09", "13:05:09"),
            ("23:59:59", "오후 11:59:59", "23:59:59"),
        ] {
            assert_eq!(time(at(value), true, TWELVE), twelve);
            assert_eq!(time(at(value), true, TWENTY_FOUR), twenty_four);
            assert_eq!(time(at(value), false, TWELVE), twelve[..twelve.len() - 3]);
            assert_eq!(time(at(value), false, TWENTY_FOUR), &twenty_four[..5]);
        }
    }

    #[test]
    fn stored_forms_read_as_before() {
        let utc = TimeZone::UTC;
        for (value, expected) in [
            ("0999-01-01", "999년 1월 1일 오전 12:00"),
            ("2026-01-01T09:00:00+09:00", "2026년 1월 1일 오전 12:00"),
            ("2026-01-01T23:59:59.999-01:00", "2026년 1월 2일 오전 12:59"),
            ("2026-12-31 23:59:59", "2026년 12월 31일 오후 11:59"),
            // Neither a day, a collection time nor RFC 3339.
            ("2026-01-01 12:05+09", "2026-01-01 12:05+09"),
            ("2026-01-01T12:05:00", "2026-01-01T12:05:00"),
            ("2026-1-1", "2026-1-1"),
        ] {
            assert_eq!(archive_date_in(Some(value), Some(TWELVE), &utc), expected);
        }
    }
}
