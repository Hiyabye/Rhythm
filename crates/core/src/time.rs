//! Date and time parsing and writing on `jiff` types, with the exact accept
//! sets and output bytes Rhythm's stored and exchanged formats have always had
//! (#690): stored days and times, eClass deadlines, RFC 3339 instants and the
//! strings written to SQLite, `.ics` files and agent CLI replies. `jiff`'s own
//! parsers and writers differ in edge cases (signs, one-digit fields,
//! whitespace, leap seconds, RFC 9557 annotations, negative years), so these
//! helpers do not use them. `jiff` holds no year beyond ±9999 (and no instant
//! after 9999-12-30 UTC); such values are refused.

use jiff::{
    civil::{Date, DateTime, Time},
    tz::{AmbiguousOffset, Offset, TimeZone},
    SignedDuration, Timestamp,
};

/// Korean time, which has no daylight saving time: a fixed offset, never the
/// `Asia/Seoul` database entry.
pub(crate) const KST: Offset = Offset::constant(9);

/// The input left to read, consumed field by field like a strftime parser.
struct Scan<'a>(&'a str);

impl Scan<'_> {
    fn digits(&mut self, max: usize) -> Option<i64> {
        let count = self
            .0
            .bytes()
            .take(max)
            .take_while(u8::is_ascii_digit)
            .count();
        if count == 0 {
            return None;
        }
        let (digits, rest) = self.0.split_at(count);
        self.0 = rest;
        // Too many digits for an i64 is out of range.
        digits.parse().ok()
    }
    /// An unsigned field of 1 to `max` digits after any whitespace.
    fn number(&mut self, max: usize) -> Option<i64> {
        self.0 = self.0.trim_start();
        self.digits(max)
    }
    /// `%Y`: after any whitespace, a sign and any number of digits, or 1 to 4
    /// digits without a sign.
    fn year(&mut self) -> Option<i16> {
        self.0 = self.0.trim_start();
        let year = if let Some(rest) = self.0.strip_prefix('-') {
            self.0 = rest;
            -self.digits(usize::MAX)?
        } else if let Some(rest) = self.0.strip_prefix('+') {
            self.0 = rest;
            self.digits(usize::MAX)?
        } else {
            self.digits(4)?
        };
        year.try_into().ok()
    }
    fn literal(&mut self, text: &str) -> Option<()> {
        self.0 = self.0.strip_prefix(text)?;
        Some(())
    }
    fn date(&mut self) -> Option<Date> {
        let year = self.year()?;
        self.literal("-")?;
        let month = self.number(2)?;
        self.literal("-")?;
        let day = self.number(2)?;
        Date::new(year, month.try_into().ok()?, day.try_into().ok()?).ok()
    }
    fn time(&mut self) -> Option<Time> {
        let hour = self.number(2)?;
        self.literal(":")?;
        let minute = self.number(2)?;
        Time::new(hour.try_into().ok()?, minute.try_into().ok()?, 0, 0).ok()
    }
    fn end<T>(&self, value: T) -> Option<T> {
        self.0.is_empty().then_some(value)
    }
}

/// A day as `%Y-%m-%d` has always been read: lenient about whitespace, signs
/// and one-digit months and days, with nothing after the day.
pub(crate) fn parse_date(text: &str) -> Option<Date> {
    let mut scan = Scan(text);
    let date = scan.date()?;
    scan.end(date)
}

/// A wall-clock time as `%H:%M` has always been read.
pub(crate) fn parse_time(text: &str) -> Option<Time> {
    let mut scan = Scan(text);
    let time = scan.time()?;
    scan.end(time)
}

/// A wall-clock date and time as `%Y-%m-%dT%H:%M` has always been read.
pub(crate) fn parse_date_time(text: &str) -> Option<DateTime> {
    let mut scan = Scan(text);
    let date = scan.date()?;
    scan.literal("T")?;
    let time = scan.time()?;
    scan.end(date.to_datetime(time))
}

/// A strict RFC 3339 instant: `T`, `t` or a space between date and time, any
/// number of fractional digits (nanoseconds kept), `Z`, `z` or `±HH:MM` below 24 hours.
pub(crate) fn parse_rfc3339(text: &str) -> Option<Timestamp> {
    parse_rfc3339_leap(text).map(|(at, _)| at)
}

/// Like [`parse_rfc3339`], and whether the seconds field was a leap second
/// (`60`), accepted in any minute. `jiff` has no leap seconds,
/// so one reads as the last nanosecond of second 59.
pub(crate) fn parse_rfc3339_leap(text: &str) -> Option<(Timestamp, bool)> {
    let bytes = text.as_bytes();
    if bytes.len() < 19 {
        return None;
    }
    let digit = |index: usize| {
        let byte = bytes[index];
        byte.is_ascii_digit().then(|| i16::from(byte - b'0'))
    };
    let two = |index: usize| Some(digit(index)? * 10 + digit(index + 1)?);
    let year = two(0)? * 100 + two(2)?;
    let separators = [(4, b'-'), (7, b'-'), (13, b':'), (16, b':')];
    if separators.iter().any(|&(index, byte)| bytes[index] != byte)
        || !matches!(bytes[10], b'T' | b't' | b' ')
    {
        return None;
    }
    let (month, day) = (two(5)?, two(8)?);
    let (hour, minute, second) = (two(11)?, two(14)?, two(17)?);
    let leap = second == 60;
    let mut rest = &bytes[19..];
    let mut nanos = 0;
    if let Some(fraction) = rest.strip_prefix(b".") {
        let count = fraction.iter().take_while(|b| b.is_ascii_digit()).count();
        if count == 0 {
            return None;
        }
        // Digits after the ninth are skipped.
        for (place, byte) in fraction[..count.min(9)].iter().enumerate() {
            nanos += i64::from(byte - b'0') * 10_i64.pow(8 - place as u32);
        }
        rest = &fraction[count..];
    }
    let offset = match rest {
        [b'Z' | b'z', tail @ ..] => {
            rest = tail;
            0
        }
        _ => {
            let (negative, tail) = if let Some(tail) = rest.strip_prefix(b"+") {
                (false, tail)
            } else if let Some(tail) = rest.strip_prefix(b"-") {
                (true, tail)
            } else {
                // U+2212 MINUS SIGN is accepted too.
                (true, rest.strip_prefix("\u{2212}".as_bytes())?)
            };
            let [h1, h2, b':', m1 @ b'0'..=b'5', m2, tail @ ..] = tail else {
                return None;
            };
            if ![h1, h2, m2].iter().all(|b| b.is_ascii_digit()) {
                return None;
            }
            rest = tail;
            let seconds = i32::from(h1 - b'0') * 36_000
                + i32::from(h2 - b'0') * 3600
                + i32::from(m1 - b'0') * 600
                + i32::from(m2 - b'0') * 60;
            if negative {
                -seconds
            } else {
                seconds
            }
        }
    };
    // RFC 3339 offsets stay within a day.
    if !rest.is_empty() || offset.abs() >= 86_400 {
        return None;
    }
    let date = Date::new(year, month.try_into().ok()?, day.try_into().ok()?).ok()?;
    let time = Time::new(
        hour.try_into().ok()?,
        minute.try_into().ok()?,
        if leap { 59 } else { second.try_into().ok()? },
        0,
    )
    .ok()?;
    let at = Offset::from_seconds(offset)
        .ok()?
        .to_timestamp(date.to_datetime(time))
        .ok()?;
    let extra = if leap { 999_999_999 } else { nanos };
    Some((
        at.checked_add(SignedDuration::from_nanos(extra)).ok()?,
        leap,
    ))
}

/// Whole seconds since the Unix epoch, rounded down (`as_second` rounds toward zero).
pub(crate) fn unix_seconds(at: Timestamp) -> i64 {
    at.as_second() - i64::from(at.subsec_nanosecond() < 0)
}

/// The first instant `local` names in `zone`, or `None` when the clock skips
/// it. A repeated local time gives its first instant.
pub(crate) fn earliest(zone: &TimeZone, local: DateTime) -> Option<Timestamp> {
    match zone.to_ambiguous_timestamp(local).offset() {
        AmbiguousOffset::Unambiguous { offset } => offset.to_timestamp(local).ok(),
        AmbiguousOffset::Gap { .. } => None,
        AmbiguousOffset::Fold { before, after } => {
            let (before, after) = (before.to_timestamp(local), after.to_timestamp(local));
            before.ok().into_iter().chain(after.ok()).min()
        }
    }
}

/// `%Y`: four digits, with a sign outside 0 through 9999.
pub(crate) fn year(year: i16) -> String {
    if (0..=9999).contains(&year) {
        format!("{year:04}")
    } else {
        format!("{year:+05}")
    }
}

/// `YYYY-MM-DD` with [`year`]'s years.
pub(crate) fn iso_date(date: Date) -> String {
    format!(
        "{}-{:02}-{:02}",
        year(date.year()),
        date.month(),
        date.day()
    )
}

/// `%Y%m%d`.
pub(crate) fn compact_date(date: Date) -> String {
    format!("{}{:02}{:02}", year(date.year()), date.month(), date.day())
}

/// `%Y%m%dT%H%M%S`.
pub(crate) fn compact_date_time(at: DateTime) -> String {
    format!(
        "{}T{:02}{:02}{:02}",
        compact_date(at.date()),
        at.hour(),
        at.minute(),
        at.second()
    )
}

/// `%Y-%m-%dT%H:%M:%S%.3fZ` in UTC: what SQLite's `strftime('%Y-%m-%dT%H:%M:%fZ')` writes.
pub(crate) fn utc_millis(at: Timestamp) -> String {
    let utc = Offset::UTC.to_datetime(at);
    format!(
        "{}T{:02}:{:02}:{:02}.{:03}Z",
        iso_date(utc.date()),
        utc.hour(),
        utc.minute(),
        utc.second(),
        utc.subsec_nanosecond() / 1_000_000
    )
}

/// Fractional seconds in [`rfc3339`].
#[derive(Clone, Copy)]
pub(crate) enum Seconds {
    /// Whole seconds, the fraction dropped.
    Whole,
    /// No fraction, or 3, 6 or 9 digits as needed.
    Auto,
}

/// RFC 3339 at `offset`, rounded to whole minutes; `Z` for UTC only with `use_z`.
pub(crate) fn rfc3339(at: Timestamp, offset: Offset, seconds: Seconds, use_z: bool) -> String {
    let local = offset.to_datetime(at);
    let mut text = format!(
        "{}T{:02}:{:02}:{:02}",
        iso_date(local.date()),
        local.hour(),
        local.minute(),
        local.second()
    );
    let nanos = local.subsec_nanosecond();
    if let Seconds::Auto = seconds {
        if nanos == 0 {
        } else if nanos % 1_000_000 == 0 {
            text += &format!(".{:03}", nanos / 1_000_000);
        } else if nanos % 1_000 == 0 {
            text += &format!(".{:06}", nanos / 1_000);
        } else {
            text += &format!(".{nanos:09}");
        }
    }
    let offset = offset.seconds();
    if use_z && offset == 0 {
        text.push('Z');
    } else {
        let minutes = (offset.abs() + 30) / 60;
        let sign = if offset < 0 { '-' } else { '+' };
        text += &format!("{sign}{:02}:{:02}", minutes / 60, minutes % 60);
    }
    text
}

#[cfg(test)]
mod tests {
    // Each table ran first against the code these helpers replaced (#690).
    use super::*;

    fn date(text: &str) -> Option<(i32, u32, u32)> {
        parse_date(text).map(|d| (d.year().into(), d.month() as u32, d.day() as u32))
    }
    fn time(text: &str) -> Option<(u32, u32)> {
        parse_time(text).map(|t| (t.hour() as u32, t.minute() as u32))
    }
    fn date_time(text: &str) -> Option<(i32, u32, u32, u32, u32)> {
        parse_date_time(text).map(|t| {
            (
                t.year().into(),
                t.month() as u32,
                t.day() as u32,
                t.hour() as u32,
                t.minute() as u32,
            )
        })
    }
    /// Floor seconds and nanoseconds, or the seconds of a leap second's :59.
    fn instant(text: &str) -> Option<String> {
        let (at, leap) = parse_rfc3339_leap(text)?;
        Some(if leap {
            format!("{} leap", unix_seconds(at))
        } else {
            format!(
                "{}.{:09}",
                unix_seconds(at),
                at.subsec_nanosecond().rem_euclid(1_000_000_000)
            )
        })
    }
    fn written(seconds: i64, nanos: u32, offset: i32, fraction: bool, z: bool) -> String {
        let at =
            Timestamp::from_second(seconds).unwrap() + SignedDuration::from_nanos(nanos.into());
        rfc3339(
            at,
            Offset::from_seconds(offset).unwrap(),
            if fraction {
                Seconds::Auto
            } else {
                Seconds::Whole
            },
            z,
        )
    }
    fn compact_day(year: i16, month: i8, day: i8) -> String {
        compact_date(Date::new(year, month, day).unwrap())
    }
    fn iso_day(year: i16, month: i8, day: i8) -> String {
        iso_date(Date::new(year, month, day).unwrap())
    }

    #[test]
    fn dates_parse_leniently_as_before() {
        for (text, expected) in [
            ("2026-12-13", Some((2026, 12, 13))),
            ("2026-1-5", Some((2026, 1, 5))),
            (" 2026- 1- 5", Some((2026, 1, 5))),
            ("\t2026-01-05", Some((2026, 1, 5))),
            ("\u{3000}2026-01-05", Some((2026, 1, 5))),
            ("+2026-01-05", Some((2026, 1, 5))),
            (" +2026-01-05", Some((2026, 1, 5))),
            ("+02026-01-05", Some((2026, 1, 5))),
            ("-0001-01-01", Some((-1, 1, 1))),
            ("-1-1-1", Some((-1, 1, 1))),
            ("26-01-05", Some((26, 1, 5))),
            ("0-1-1", Some((0, 1, 1))),
            ("2024-02-29", Some((2024, 2, 29))),
            ("+9999-12-31", Some((9999, 12, 31))),
            ("-9999-01-01", Some((-9999, 1, 1))),
            ("02026-01-05", None),
            ("2026-01-05 ", None),
            ("2026-02-29", None),
            ("2026-13-01", None),
            ("2026-00-10", None),
            ("2026-01-32", None),
            ("2026-01-00", None),
            ("2026/01/05", None),
            ("", None),
            ("+ 2026-01-05", None),
            ("- 1-01-01", None),
            ("+-2026-01-05", None),
            ("2026-001-05", None),
            ("2026--1-05", None),
            ("2026-+1-05", None),
            ("2026-01-5x", None),
            ("2026-01-05T00:00", None),
            ("２０２６-01-05", None),
            ("+2147483648-01-01", None),
            ("+99999999999999999999-01-01", None),
        ] {
            assert_eq!(date(text), expected, "{text:?}");
        }
    }

    #[test]
    fn times_and_date_times_parse_as_before() {
        for (text, expected) in [
            ("09:05", Some((9, 5))),
            ("9:5", Some((9, 5))),
            (" 9: 5", Some((9, 5))),
            ("00:00", Some((0, 0))),
            ("23:59", Some((23, 59))),
            ("24:00", None),
            ("23:60", None),
            ("09:05:00", None),
            ("0905", None),
            ("009:05", None),
            ("09:05 ", None),
            ("+9:05", None),
            ("", None),
            ("9", None),
            ("09:", None),
        ] {
            assert_eq!(time(text), expected, "{text:?}");
        }
        for (text, expected) in [
            ("2026-11-20T09:30", Some((2026, 11, 20, 9, 30))),
            ("2026-11-20T9:3", Some((2026, 11, 20, 9, 3))),
            ("2026-11-20T 9:30", Some((2026, 11, 20, 9, 30))),
            ("+2026-11-20T09:30", Some((2026, 11, 20, 9, 30))),
            ("2026-11-20t09:30", None),
            ("2026-11-20 09:30", None),
            ("2026-11-20T09:30:00", None),
            ("2026-11-20T24:00", None),
            ("2026-02-30T09:30", None),
            ("2026-11-20", None),
        ] {
            assert_eq!(date_time(text), expected, "{text:?}");
        }
    }

    #[test]
    fn rfc3339_accepts_and_rejects_as_before() {
        for (text, expected) in [
            ("2026-12-13T09:00:00+09:00", Some("1797120000.000000000")),
            ("2026-12-13t00:00:00z", Some("1797120000.000000000")),
            ("2026-12-13 00:00:00Z", Some("1797120000.000000000")),
            ("2026-12-13T00:00:00-00:00", Some("1797120000.000000000")),
            ("2026-12-13T00:00:00.5Z", Some("1797120000.500000000")),
            (
                "2026-12-13T00:00:00.1234567891234Z",
                Some("1797120000.123456789"),
            ),
            ("2026-12-13T00:00:00.5+09:00", Some("1797087600.500000000")),
            ("2026-12-13T00:00:00+23:59", Some("1797033660.000000000")),
            (
                "2026-12-13T09:00:00\u{2212}09:00",
                Some("1797184800.000000000"),
            ),
            ("0000-01-01T00:00:00Z", Some("-62167219200.000000000")),
            ("1969-12-31T23:59:59.5Z", Some("-1.500000000")),
            ("2026-12-31T23:59:60Z", Some("1798761599 leap")),
            ("2026-12-13T12:30:60+09:00", Some("1797132659 leap")),
            ("2026-12-13T23:59:60.25-01:00", Some("1797209999 leap")),
            ("2026-12-13T00:00:00.Z", None),
            ("2026-12-13T00:00:00,5Z", None),
            ("2026-12-13T00:00:61Z", None),
            ("2026-12-13T24:00:00Z", None),
            ("2026-12-13T00:60:00Z", None),
            ("2026-12-13T00:00:00+24:00", None),
            ("2026-12-13T00:00:00+09:60", None),
            ("2026-12-13T00:00:00+09:5", None),
            ("2026-12-13T00:00:00+0900", None),
            ("2026-12-13T00:00:00+09", None),
            ("2026-12-13T00:00:00+09:00:00", None),
            ("2026-12-13T00:00:00", None),
            ("2026-12-13T00:00Z", None),
            ("2026-12-13T00:00:00Z ", None),
            (" 2026-12-13T00:00:00Z", None),
            ("2026-12-13T00:00:00Z[UTC]", None),
            ("2026-12-13X00:00:00Z", None),
            ("2026-02-30T00:00:00Z", None),
            ("-2026-12-13T00:00:00Z", None),
            ("+2026-12-13T00:00:00Z", None),
            ("２０２６-12-13T00:00:00Z", None),
            ("", None),
        ] {
            assert_eq!(instant(text).as_deref(), expected, "{text:?}");
        }
    }

    #[test]
    fn rfc3339_writes_as_before() {
        const T: i64 = 1_797_120_000; // 2026-12-13T00:00:00Z
        for ((seconds, nanos, offset, fraction, z), expected) in [
            ((T, 0, 0, false, true), "2026-12-13T00:00:00Z"),
            ((T, 999_999_999, 0, false, true), "2026-12-13T00:00:00Z"),
            ((T, 0, 32_400, false, false), "2026-12-13T09:00:00+09:00"),
            ((T, 0, 32_400, false, true), "2026-12-13T09:00:00+09:00"),
            ((T, 0, 0, false, false), "2026-12-13T00:00:00+00:00"),
            ((T, 0, -12_600, false, false), "2026-12-12T20:30:00-03:30"),
            ((T, 0, 19_050, false, false), "2026-12-13T05:17:30+05:18"),
            ((T, 0, -19_050, false, false), "2026-12-12T18:42:30-05:18"),
            ((T, 0, 0, true, false), "2026-12-13T00:00:00+00:00"),
            (
                (T, 500_000_000, 0, true, false),
                "2026-12-13T00:00:00.500+00:00",
            ),
            (
                (T, 123_456_000, 0, true, false),
                "2026-12-13T00:00:00.123456+00:00",
            ),
            (
                (T, 123_456_789, 0, true, false),
                "2026-12-13T00:00:00.123456789+00:00",
            ),
            (
                (T, 1_000, 0, true, false),
                "2026-12-13T00:00:00.000001+00:00",
            ),
            (
                (-1, 500_000_000, 0, true, false),
                "1969-12-31T23:59:59.500+00:00",
            ),
            ((-62_167_219_200, 0, 0, false, true), "0000-01-01T00:00:00Z"),
            (
                (-62_167_219_201, 0, 0, false, true),
                "-0001-12-31T23:59:59Z",
            ),
        ] {
            assert_eq!(
                written(seconds, nanos, offset, fraction, z),
                expected,
                "{seconds} {nanos} {offset}"
            );
        }
    }

    #[test]
    fn dates_write_years_as_before() {
        for ((year, month, day), compact, iso) in [
            ((2026, 11, 16), "20261116", "2026-11-16"),
            ((999, 1, 2), "09990102", "0999-01-02"),
            ((0, 1, 1), "00000101", "0000-01-01"),
            ((-1, 1, 1), "-00010101", "-0001-01-01"),
            ((-9999, 12, 31), "-99991231", "-9999-12-31"),
            ((9999, 12, 31), "99991231", "9999-12-31"),
        ] {
            assert_eq!(compact_day(year, month, day), compact);
            assert_eq!(iso_day(year, month, day), iso);
        }
    }
}
