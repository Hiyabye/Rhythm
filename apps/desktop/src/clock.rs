//! Times in the 12/24-hour setting (`settings.clock_format`), ported from
//! `archiveDate`, `timeOptions` and `wallTime` in `src/lib/archive-format.ts`
//! (their Korean `Intl` output). Every displayed time goes through these with
//! the setting from the snapshot, which `Event::ClockFormatChanged` keeps
//! current.

use chrono::{
    DateTime, Datelike as _, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Timelike as _,
    Utc,
};

#[cfg(all(test, target_os = "macos"))]
std::thread_local! {
    // The screenshot generator owns this test thread and its GPUI executor.
    pub(crate) static SCREENSHOT_TIME: std::cell::Cell<Option<DateTime<Utc>>> = const { std::cell::Cell::new(None) };
}

pub(crate) fn utc_now() -> DateTime<Utc> {
    #[cfg(all(test, target_os = "macos"))]
    if let Some(now) = SCREENSHOT_TIME.get() {
        return now;
    }
    Utc::now()
}

pub(crate) fn local_now() -> DateTime<Local> {
    utc_now().with_timezone(&Local)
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

/// `오후 9:30` or `21:30`, with seconds when asked (`timeOptions`).
pub(crate) fn time(value: NaiveTime, seconds: bool, format: ClockFormat) -> String {
    let rest = if seconds {
        format!("{:02}:{:02}", value.minute(), value.second())
    } else {
        format!("{:02}", value.minute())
    };
    match format {
        ClockFormat::TwentyFour => format!("{:02}:{rest}", value.hour()),
        ClockFormat::Twelve => {
            let (afternoon, hour) = value.hour12();
            format!("{} {hour}:{rest}", if afternoon { "오후" } else { "오전" })
        }
    }
}

/// A stored local wall-clock `HH:MM` (`wallTime`). As there, `24:00` reads
/// as `오후 12:00` in 12-hour form; callers show the end of a day themselves.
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

/// `2026년 1월 1일`, with the time in `time`'s format when given
/// (`archiveDate`). Reads `YYYY-MM-DD HH:MM:SS` as UTC (collection times),
/// `YYYY-MM-DD` as a local day and RFC 3339 with its offset; anything else
/// is returned as it is.
pub(crate) fn archive_date(value: Option<&str>, time: Option<ClockFormat>) -> String {
    archive_date_in(value, time, &Local)
}

/// A stored time as wall-clock time in `zone`: `YYYY-MM-DD HH:MM:SS` is UTC
/// (collection times), `YYYY-MM-DD` a local day and RFC 3339 carries its
/// offset; anything else is `None`.
pub(crate) fn local_time<Z: TimeZone>(value: &str, zone: &Z) -> Option<NaiveDateTime> {
    if value.len() == 10 {
        NaiveDate::parse_from_str(value, "%Y-%m-%d")
            .ok()
            .map(|day| day.and_time(NaiveTime::MIN))
    } else if value.len() == 19 && value.as_bytes()[10] == b' ' {
        NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S")
            .ok()
            .map(|utc| {
                Utc.from_utc_datetime(&utc)
                    .with_timezone(zone)
                    .naive_local()
            })
    } else {
        DateTime::parse_from_rfc3339(value)
            .ok()
            .map(|at| at.with_timezone(zone).naive_local())
    }
}

fn archive_date_in<Z: TimeZone>(
    value: Option<&str>,
    format: Option<ClockFormat>,
    zone: &Z,
) -> String {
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
    use chrono::FixedOffset;

    const TWELVE: ClockFormat = ClockFormat::Twelve;
    const TWENTY_FOUR: ClockFormat = ClockFormat::TwentyFour;

    // The expected strings are those of tests/ui/format.spec.ts.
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
        let seoul = FixedOffset::east_opt(9 * 3600).unwrap();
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
            let zone = FixedOffset::east_opt(hours * 3600).unwrap();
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
        let zone = Utc;
        assert_eq!(archive_date_in(None, None, &zone), "기록 없음");
        assert_eq!(archive_date_in(Some(""), None, &zone), "기록 없음");
        assert_eq!(
            archive_date_in(Some("잘못된 날짜"), None, &zone),
            "잘못된 날짜"
        );
    }

    #[test]
    fn times_with_seconds() {
        let at = NaiveTime::from_hms_opt(0, 7, 9).unwrap();
        assert_eq!(time(at, true, TWELVE), "오전 12:07:09");
        assert_eq!(time(at, true, TWENTY_FOUR), "00:07:09");
        assert_eq!(ClockFormat::from_setting("24h"), TWENTY_FOUR);
        assert_eq!(ClockFormat::from_setting("12h"), TWELVE);
    }
}
