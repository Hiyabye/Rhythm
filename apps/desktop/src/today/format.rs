//! The recommendation labels and dates from `ArchiveView.svelte`.

use crate::clock::{archive_date, local_time};
use chrono::{Datelike as _, TimeZone};

pub(super) fn pick_date<Z: TimeZone>(value: Option<&str>, today: &chrono::DateTime<Z>) -> String {
    let Some(day) = value.and_then(|value| local_time(value, &today.timezone())) else {
        return archive_date(value, None);
    };
    let short = format!("{}월 {}일", day.month(), day.day());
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

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    #[test]
    fn dates_use_the_local_year_and_keep_date_only_values() {
        let seoul = FixedOffset::east_opt(9 * 3600).unwrap();
        let today = seoul.with_ymd_and_hms(2026, 11, 29, 12, 0, 0).unwrap();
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
}
