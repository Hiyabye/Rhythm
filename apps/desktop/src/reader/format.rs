//! Reader messages, attachment sizes and states, and notice date formatting.

use crate::clock::{self, ClockFormat};
use rhythm_core::storage::notice_dates::NoticeDate;

/// What a page shows while backup, restore or update maintenance refuses a
/// read it runs again by itself once maintenance ends: a wait the person
/// started, not a failure.
pub(crate) const MAINTENANCE_RETRY: &str = "백업·복원 또는 업데이트가 끝나면 다시 시도합니다.";

/// The same wait for a write, which runs again only when the person redoes
/// it.
pub(crate) const MAINTENANCE_WAIT: &str = "백업·복원 또는 업데이트가 끝나면 다시 시도해 주세요.";

/// Whether `error` is core's maintenance refusal, which [`archive_error`]
/// passes through unchanged.
pub(crate) fn is_maintenance(error: &str) -> bool {
    error == rhythm_core::operation_gate::MAINTENANCE
}

/// What the desktop shows for core's missing-notice error, which keeps its
/// older wording for the agent CLI.
pub(crate) const NOTICE_MISSING: &str = "공지를 찾을 수 없습니다.";

/// Core's message when it is Korean; storage failures and anything else
/// become a plain Korean sentence.
pub(crate) fn archive_error(reason: &str) -> String {
    let lower = reason.to_lowercase();
    let has = |parts: &[&str]| parts.iter().any(|part| lower.contains(part));
    if has(&["database or disk is full", "no space left on device"]) {
        return "저장 공간이 부족합니다. 공간을 확보한 뒤 다시 시도해 주세요.".into();
    }
    if has(&[
        "readonly database",
        "read-only file system",
        "permission denied",
    ]) {
        return "저장 위치에 파일을 쓸 수 없습니다. 폴더 권한을 확인한 뒤 다시 시도해 주세요."
            .into();
    }
    if has(&["database is locked", "database is busy"]) {
        return "저장소가 다른 작업을 처리하고 있습니다. 잠시 후 다시 시도해 주세요.".into();
    }
    if reason == rhythm_core::storage::NOTICE_MISSING {
        return NOTICE_MISSING.into();
    }
    if reason.chars().any(|c| ('가'..='힣').contains(&c)) {
        reason.into()
    } else {
        "작업을 완료하지 못했습니다. 다시 시도해 주세요.".into()
    }
}

pub(crate) fn archive_size(bytes: Option<u64>) -> String {
    match bytes {
        None => "크기 알 수 없음".into(),
        Some(bytes) if bytes < 1024 => format!("{bytes} B"),
        Some(bytes) if bytes < 1024 * 1024 => format!("{} KB", tenths(bytes, 1024)),
        Some(bytes) if bytes < 1024 * 1024 * 1024 => {
            format!("{} MB", tenths(bytes, 1024 * 1024))
        }
        Some(bytes) => format!("{} GB", tenths(bytes, 1024 * 1024 * 1024)),
    }
}

/// `bytes / unit` to one decimal, a tie rounded up (2.5 → 3). Rust's `{:.1}`
/// rounds a tie to even, and `bytes / 1024ⁿ` ties exactly, so
/// this rounds in integers instead of floats.
pub(crate) fn tenths(bytes: u64, unit: u64) -> String {
    let (bytes, unit) = (u128::from(bytes), u128::from(unit));
    let tenths = (bytes * 20 + unit) / (unit * 2);
    format!("{}.{}", tenths / 10, tenths % 10)
}

pub(crate) fn resource_status(status: &str) -> &'static str {
    match status {
        "downloaded" => "내려받음",
        "pending" => "내려받기 대기",
        "failed" => "내려받기 실패",
        "too_large" => "용량 제한 초과",
        "unsupported" => "내려받을 수 없는 형식",
        _ => "확인 필요",
    }
}

/// A notice date's time; `24:00` is the end of the day, which `wall_time`
/// would read as noon in 12-hour form.
pub(crate) fn notice_date_time(time: &str, format: ClockFormat) -> String {
    if time == "24:00" && format == ClockFormat::Twelve {
        "밤 12:00".into()
    } else {
        clock::wall_time(time, format)
    }
}

/// The mark before a notice date, such as `마감 오후 6:00`. A multi-day date
/// shows its times in its span instead.
pub(crate) fn notice_date_mark(date: &NoticeDate, format: ClockFormat) -> String {
    let kind = notice_date_kind(date);
    match &date.time {
        Some(time) if date.end_day.is_none() => {
            format!("{kind} {}", notice_date_time(time, format))
        }
        _ => kind.into(),
    }
}

pub(crate) fn notice_date_kind(date: &NoticeDate) -> &'static str {
    match date.kind.as_str() {
        "deadline" => "마감",
        "start" => "시작",
        _ => "일정",
    }
}

/// `11월 15일 ~ 16일` for a multi-day notice date, with times when the notice
/// gives them; empty for one day.
pub(crate) fn notice_date_span(date: &NoticeDate, format: ClockFormat) -> String {
    let Some(end_day) = &date.end_day else {
        return String::new();
    };
    let parts = |day: &str| -> Option<(u32, u32, u32)> {
        let mut parts = day.split('-').map(|part| part.parse::<u32>().ok());
        Some((parts.next()??, parts.next()??, parts.next()??))
    };
    let (Some((start_year, start_month, start_day)), Some((end_year, end_month, end_day))) =
        (parts(&date.day), parts(end_day))
    else {
        return String::new();
    };
    let at = |time: &Option<String>| {
        time.as_deref()
            .map(|time| format!(" {}", notice_date_time(time, format)))
            .unwrap_or_default()
    };
    let end = if end_year != start_year {
        format!("{end_year}년 {end_month}월 {end_day}일")
    } else if end_month != start_month {
        format!("{end_month}월 {end_day}일")
    } else {
        format!("{end_day}일")
    };
    format!(
        "{start_month}월 {start_day}일{} ~ {end}{}",
        at(&date.time),
        at(&date.end_time)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_read_in_korean() {
        assert!(archive_error("database or disk is full").contains("저장 공간이 부족"));
        assert!(archive_error("attempt to write a readonly database").contains("폴더 권한"));
        assert!(archive_error("database is locked").contains("잠시 후"));
        // Core keeps this wording for the agent CLI; the reader uses D1's.
        assert_eq!(
            archive_error(rhythm_core::storage::NOTICE_MISSING),
            "공지를 찾을 수 없습니다."
        );
        assert_eq!(
            archive_error("unknown SQLite exception"),
            "작업을 완료하지 못했습니다. 다시 시도해 주세요."
        );
        assert_eq!(
            archive_error("공개 자료를 찾지 못했습니다."),
            "공개 자료를 찾지 못했습니다."
        );
        assert!(archive_error("No space left on device (os error 28)").contains("저장 공간"));
    }

    #[test]
    fn sizes_and_states() {
        assert_eq!(archive_size(None), "크기 알 수 없음");
        assert_eq!(archive_size(Some(512)), "512 B");
        assert_eq!(archive_size(Some(1536)), "1.5 KB");
        assert_eq!(archive_size(Some(5 * 1024 * 1024)), "5.0 MB");
        // Exact ties round up.
        assert_eq!(archive_size(Some(1280)), "1.3 KB");
        assert_eq!(archive_size(Some(1_310_720)), "1.3 MB");
        assert_eq!(archive_size(Some(1_100_000)), "1.0 MB");
        assert_eq!(archive_size(Some(1024 * 1024 - 1)), "1024.0 KB");
        assert_eq!(archive_size(Some(1024 * 1024 * 1024 - 1)), "1024.0 MB");
        assert_eq!(archive_size(Some(1024 * 1024 * 1024)), "1.0 GB");
        assert_eq!(archive_size(Some(2 * 1024 * 1024 * 1024)), "2.0 GB");
        assert_eq!(resource_status("downloaded"), "내려받음");
        assert_eq!(resource_status("too_large"), "용량 제한 초과");
        assert_eq!(resource_status("other"), "확인 필요");
    }

    fn date(
        kind: &str,
        time: Option<&str>,
        end_day: Option<&str>,
        end_time: Option<&str>,
    ) -> NoticeDate {
        NoticeDate {
            document_id: 7,
            ordinal: 0,
            title: "학술대회".into(),
            day: "2026-12-30".into(),
            time: time.map(Into::into),
            end_day: end_day.map(Into::into),
            end_time: end_time.map(Into::into),
            label: "행사".into(),
            kind: kind.into(),
        }
    }

    #[test]
    fn notice_dates_read_in_both_clock_formats() {
        use ClockFormat::{Twelve, TwentyFour};
        let span = date("date", None, Some("2027-01-02"), Some("24:00"));
        assert_eq!(
            notice_date_span(&span, Twelve),
            "12월 30일 ~ 2027년 1월 2일 밤 12:00"
        );
        assert_eq!(
            notice_date_span(
                &date("date", Some("09:00"), Some("2026-12-31"), None),
                TwentyFour
            ),
            "12월 30일 09:00 ~ 31일"
        );
        assert_eq!(
            notice_date_span(&date("date", None, None, Some("24:00")), Twelve),
            ""
        );
        assert_eq!(
            notice_date_mark(
                &date("date", Some("09:00"), Some("2027-01-02"), None),
                TwentyFour
            ),
            "일정"
        );
        // One day: the kind, then its time.
        assert_eq!(
            notice_date_mark(&date("deadline", Some("18:00"), None, None), Twelve),
            "마감 오후 6:00"
        );
        assert_eq!(
            notice_date_mark(&date("deadline", Some("24:00"), None, None), Twelve),
            "마감 밤 12:00"
        );
        assert_eq!(
            notice_date_mark(&date("deadline", Some("24:00"), None, None), TwentyFour),
            "마감 24:00"
        );
        assert_eq!(
            notice_date_mark(&date("start", None, None, None), Twelve),
            "시작"
        );
        assert_eq!(
            notice_date_span(&date("date", None, Some("2027-02-03"), None), Twelve),
            "12월 30일 ~ 2027년 2월 3일"
        );
        let mut month = date("date", None, Some("2027-01-05"), None);
        month.day = "2026-11-28".into();
        month.end_day = Some("2026-12-02".into());
        assert_eq!(notice_date_span(&month, Twelve), "11월 28일 ~ 12월 2일");
    }
}
