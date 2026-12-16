//! Formatting, highlighting and group scope helpers for the archive lists.

use crate::{clock, clock::ClockFormat, nav::Page};
use jiff::civil::Date;
use rhythm_core::archive::model::ItemDeadline;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

/// Rows per page.
pub(crate) const PAGE_SIZE: u32 = 30;

// A list scope is "" (every source), one board ID, or `group:<id>` for the
// boards placed directly in that settings group. Board IDs never contain ':'.
const GROUP_PREFIX: &str = "group:";

pub(crate) fn group_scope(id: &str) -> String {
    format!("{GROUP_PREFIX}{id}")
}

pub(crate) fn scope_group(scope: &str) -> Option<&str> {
    scope.strip_prefix(GROUP_PREFIX)
}

/// An organization without the university's own prefix: `서강대학교 · 컴퓨터공학과` reads `컴퓨터공학과`.
pub(crate) fn organization_label(organization: &str) -> &str {
    let rest = organization.strip_prefix("서강대학교").map(|rest| {
        rest.trim_start()
            .strip_prefix('·')
            .map(str::trim_start)
            .unwrap_or(organization)
    });
    match rest {
        Some(rest) if !rest.is_empty() => rest,
        _ => organization,
    }
}

/// The offset of the last page holding any of `total` rows.
pub(crate) fn last_offset(total: u64) -> u32 {
    let size = u64::from(PAGE_SIZE);
    let last = total.saturating_sub(1) / size * size;
    u32::try_from(last).unwrap_or(u32::MAX)
}

/// `text` with each run of whitespace, line breaks included, as one space
/// and none at the ends: a search snippet comes with the body's line breaks.
pub(crate) fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The byte ranges of `text` that match a search term, case-insensitively.
/// The leftmost match wins and, at one position,
/// the longest term, so `컴` never marks only the start of `컴퓨터`.
pub(crate) fn highlight_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    let mut terms: Vec<Vec<char>> = query
        .split_whitespace()
        .map(|term| term.chars().collect())
        .collect();
    if terms.is_empty() {
        return Vec::new();
    }
    terms.sort_by_key(|term| std::cmp::Reverse(term.len()));
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    let mut ranges = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let found = terms.iter().find(|term| {
            chars.len() - at >= term.len()
                && term
                    .iter()
                    .zip(&chars[at..])
                    .all(|(wanted, (_, actual))| same(*wanted, *actual))
        });
        match found {
            Some(term) => {
                let end = chars
                    .get(at + term.len())
                    .map_or(text.len(), |(index, _)| *index);
                ranges.push(chars[at].0..end);
                at += term.len();
            }
            None => at += 1,
        }
    }
    ranges
}

/// One list row: a notice, the cross-posts folded under it, and whether it
/// is itself a shown copy under an expanded leader.
#[derive(Debug, PartialEq)]
pub(crate) struct Row {
    pub(crate) id: i64,
    pub(crate) folded: Vec<i64>,
    pub(crate) member: bool,
}

/// Cross-posts on the same page fold under their first row. They are never
/// dropped: the leader names the other boards and expands to show them.
pub(crate) fn fold_rows(
    ids: &[i64],
    duplicates: &HashMap<i64, Vec<i64>>,
    expanded: &HashSet<i64>,
) -> Vec<Row> {
    let listed: HashSet<i64> = ids.iter().copied().collect();
    let mut placed = HashSet::new();
    let mut rows = Vec::new();
    for &id in ids {
        if !placed.insert(id) {
            continue;
        }
        let folded: Vec<i64> = duplicates
            .get(&id)
            .into_iter()
            .flatten()
            .copied()
            .filter(|copy| listed.contains(copy) && placed.insert(*copy))
            .collect();
        let shown = expanded.contains(&id).then(|| folded.clone());
        rows.push(Row {
            id,
            folded,
            member: false,
        });
        for copy in shown.into_iter().flatten() {
            rows.push(Row {
                id: copy,
                folded: Vec::new(),
                member: true,
            });
        }
    }
    rows
}

/// Whether the deadline has passed. `closed` is as of the page's read; a
/// day before today has passed since, on a page left open past midnight.
pub(crate) fn deadline_closed(deadline: &ItemDeadline, today: Date) -> bool {
    deadline.closed || clock::day(&deadline.day).is_some_and(|day| day < today)
}

/// `마감 12월 1일 오후 6:00 · D-9`, `오늘 마감`, `마감 지남 · 11월 20일`.
pub(crate) fn deadline_label(deadline: &ItemDeadline, today: Date, format: ClockFormat) -> String {
    let Some(day) = clock::day(&deadline.day) else {
        return deadline.day.clone();
    };
    let written = if day.year() == today.year() {
        day.strftime("%-m월 %-d일").to_string()
    } else {
        day.strftime("%Y년 %-m월 %-d일").to_string()
    };
    if deadline_closed(deadline, today) {
        return format!("마감 지남 · {written}");
    }
    let time = match deadline.time.as_deref() {
        Some("24:00") if format == ClockFormat::Twelve => " 밤 12:00".to_owned(),
        Some(time) => format!(" {}", clock::wall_time(time, format)),
        None => String::new(),
    };
    if day == today {
        return format!("오늘 마감{time}");
    }
    let days = (day - today).get_days();
    format!("마감 {written}{time} · D-{days}")
}

/// The list's heading.
pub(crate) fn heading(page: Page, query: &str) -> &'static str {
    match page {
        Page::Trash => "휴지통",
        Page::Bookmark => "저장한 공지",
        Page::Opportunities => "기회 공지",
        _ if !query.is_empty() => "검색 결과",
        _ => "받은 공지",
    }
}

/// The search field's placeholder: where it looks, and that the query
/// stays on this device.
pub(crate) const SEARCH_PLACEHOLDER: &str = "제목과 본문에서 검색 · 이 기기 안에서만 찾습니다";

/// The explanation behind a list page title's ⓘ (DESIGN.md's Title-Only
/// Rule); the 기회 page keeps its deadline caveat visible
/// ([`OPPORTUNITIES_CAVEAT`]).
pub(crate) fn page_hint(page: Page) -> Option<&'static str> {
    match page {
        Page::Search => Some(
            "한국어 일부 단어, 영문, 숫자를 검색할 수 있습니다. 띄어 쓴 검색어는 모두 포함된 공지를 찾습니다. 검색어는 외부로 보내지 않습니다.",
        ),
        Page::Opportunities => Some(
            "AI가 공모전·대회, 인턴·채용, 교육·프로그램, 행사·활동으로 분류한 공지를 마감이 가까운 순서로 보여 줍니다. 마감을 찾지 못한 공지는 그 뒤에 최신순으로 표시합니다.",
        ),
        Page::Trash => Some(
            "휴지통의 공지는 직접 비우기 전까지 이 기기에 남습니다. 목록, 검색, 추천, 알림에는 나타나지 않습니다. 영구 삭제한 공지는 학교 사이트에 남아 있어도 다시 받지 않습니다.",
        ),
        _ => None,
    }
}

/// The 기회 page's one visible line: its order rests on found dates.
pub(crate) const OPPORTUNITIES_CAVEAT: &str =
    "마감은 본문에서 찾은 날짜라 틀릴 수 있으니 원문에서 확인하세요.";

/// The empty list's title and line; `filtered` when a search term or
/// filter narrowed the list. `all_terms` when a query of several words
/// alone narrowed it: then the line says that every word must occur.
pub(crate) fn empty_text(
    page: Page,
    filtered: bool,
    all_terms: bool,
    include_closed: bool,
) -> (&'static str, &'static str) {
    if filtered {
        return (
            "조건에 맞는 공지가 없습니다",
            if all_terms {
                "띄어 쓴 검색어는 모두 포함된 공지만 찾습니다."
            } else {
                "검색어나 필터를 바꿔 보세요."
            },
        );
    }
    match page {
        Page::Trash => (
            "휴지통이 비어 있습니다",
            "필요 없는 공지를 휴지통으로 옮기면 여기에 모입니다. 비우기 전까지 언제든 복원할 수 있습니다.",
        ),
        Page::Bookmark => (
            "아직 저장한 공지가 없습니다",
            "공지 옆의 저장 버튼으로 중요한 공지를 모아 보세요. 확장 기능을 꺼도 보관함은 그대로 남습니다.",
        ),
        Page::Opportunities => (
            if include_closed {
                "기회로 분류된 공지가 없습니다"
            } else {
                "마감이 남은 기회가 없습니다"
            },
            "공모전·대회, 인턴·채용, 교육·프로그램, 행사·활동으로 분류된 공지가 여기에 모입니다. 마감이 지난 공지는 마감 지난 공지도 보기를 켜면 볼 수 있습니다.",
        ),
        _ => (
            "아직 받은 공지가 없습니다",
            "받아 볼 게시판을 고르면 공지가 여기에 모입니다. 받은 본문은 오프라인에서도 읽을 수 있습니다.",
        ),
    }
}

/// `1,234`, with thousands separators.
pub(crate) fn count(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// The accessible label reads the state shown by the row's dot. A
/// collapsed row also counts its unread copies.
pub(crate) fn read_state(is_read: bool, hidden_unread: usize) -> String {
    let state = if is_read { "읽음" } else { "읽지 않음" };
    if hidden_unread > 0 {
        format!("{state}, 접힌 같은 공지 {hidden_unread}개 읽지 않음")
    } else {
        state.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snippets_whitespace_collapses_to_single_spaces() {
        assert_eq!(
            collapse_whitespace(
                "  1. 발표 일정\n예선 발표:\t12월 1일\r\n\n3.  유의 사항 \u{3000}팀 "
            ),
            "1. 발표 일정 예선 발표: 12월 1일 3. 유의 사항 팀"
        );
        assert_eq!(collapse_whitespace(" \n\t "), "");
        assert_eq!(collapse_whitespace("장학금 신청"), "장학금 신청");
    }

    #[test]
    fn read_state_names_the_dot_and_hidden_copies() {
        assert_eq!(read_state(true, 0), "읽음");
        assert_eq!(read_state(false, 0), "읽지 않음");
        assert_eq!(read_state(true, 2), "읽음, 접힌 같은 공지 2개 읽지 않음");
    }

    fn at(day: &str, time: Option<&str>, closed: bool) -> ItemDeadline {
        ItemDeadline {
            document_id: 1,
            day: day.into(),
            time: time.map(Into::into),
            closed,
        }
    }

    fn day(value: &str) -> Date {
        value.parse().unwrap()
    }

    #[test]
    fn deadline_labels_count_days_and_follow_the_clock_format() {
        let twelve = ClockFormat::Twelve;
        let label = |deadline, today| deadline_label(&deadline, day(today), twelve);
        assert_eq!(
            label(at("2026-11-22", None, false), "2026-11-22"),
            "오늘 마감"
        );
        assert_eq!(
            label(at("2026-11-22", Some("24:00"), false), "2026-11-22"),
            "오늘 마감 밤 12:00"
        );
        assert_eq!(
            label(at("2026-12-01", Some("18:00"), false), "2026-11-22"),
            "마감 12월 1일 오후 6:00 · D-9"
        );
        assert_eq!(
            deadline_label(
                &at("2026-12-01", Some("18:00"), false),
                day("2026-11-22"),
                ClockFormat::TwentyFour
            ),
            "마감 12월 1일 18:00 · D-9"
        );
        assert_eq!(
            label(at("2027-01-02", None, false), "2026-12-30"),
            "마감 2027년 1월 2일 · D-3"
        );
        assert_eq!(
            label(at("2026-04-01", None, false), "2026-03-01"),
            "마감 4월 1일 · D-31"
        );
        assert_eq!(
            label(at("2026-11-20", Some("18:00"), true), "2026-11-22"),
            "마감 지남 · 11월 20일"
        );
    }

    #[test]
    fn a_deadline_closes_with_core_or_once_its_day_is_past() {
        let today = day("2026-11-22");
        assert!(deadline_closed(&at("2026-11-21", None, false), today));
        assert!(deadline_closed(&at("2026-11-25", None, true), today));
        assert!(!deadline_closed(
            &at("2026-11-22", Some("18:00"), false),
            today
        ));
        assert!(!deadline_closed(&at("2026-11-23", None, false), today));
    }

    // Core decides `closed` when it reads the page; a page left open past
    // midnight then relabels yesterday's deadline with no new read.
    #[test]
    fn a_deadline_before_today_reads_as_closed() {
        assert_eq!(
            deadline_label(
                &at("2026-11-21", Some("18:00"), false),
                day("2026-11-22"),
                ClockFormat::Twelve
            ),
            "마감 지남 · 11월 21일"
        );
    }

    fn marked<'a>(text: &'a str, query: &str) -> Vec<&'a str> {
        highlight_ranges(text, query)
            .into_iter()
            .map(|range| &text[range])
            .collect()
    }

    #[test]
    fn highlights_prefer_the_longest_term_and_ignore_case() {
        assert_eq!(
            marked("컴퓨터공학과 컴 공지", "컴 컴퓨터"),
            ["컴퓨터", "컴"]
        );
        assert_eq!(
            marked("Rhythm rhythm RHYTHM", "rhythm"),
            ["Rhythm", "rhythm", "RHYTHM"]
        );
        assert_eq!(
            marked("장학금 신청 안내", "  장학  안내 "),
            ["장학", "안내"]
        );
        assert!(marked("공지", "").is_empty());
        assert!(marked("공지", "없음").is_empty());
        // Matches never overlap: after `aa` the scan continues past it.
        assert_eq!(marked("aaa", "aa"), ["aa"]);
        // Regex metacharacters match literally.
        assert_eq!(marked("C++ (기초)", "c++ (기초)"), ["C++", "(기초)"]);
    }

    #[test]
    fn rows_fold_cross_posts_under_their_first_row() {
        let ids = [1, 2, 3, 4];
        let duplicates = HashMap::from([(1, vec![3, 9]), (3, vec![1]), (2, vec![4])]);
        let rows = fold_rows(&ids, &duplicates, &HashSet::new());
        assert_eq!(
            rows,
            [
                Row {
                    id: 1,
                    folded: vec![3],
                    member: false
                },
                Row {
                    id: 2,
                    folded: vec![4],
                    member: false
                },
            ]
        );
        // An expanded leader shows its copies right after it.
        let rows = fold_rows(&ids, &duplicates, &HashSet::from([1]));
        assert_eq!(
            rows,
            [
                Row {
                    id: 1,
                    folded: vec![3],
                    member: false
                },
                Row {
                    id: 3,
                    folded: vec![],
                    member: true
                },
                Row {
                    id: 2,
                    folded: vec![4],
                    member: false
                },
            ]
        );
        assert_eq!(fold_rows(&ids, &HashMap::new(), &HashSet::new()).len(), 4);
    }

    #[test]
    fn the_last_page_holds_the_final_rows() {
        assert_eq!(last_offset(0), 0);
        assert_eq!(last_offset(30), 0);
        assert_eq!(last_offset(31), 30);
        assert_eq!(last_offset(61), 60);
    }

    #[test]
    fn scopes_and_counts() {
        assert_eq!(group_scope("cs"), "group:cs");
        assert_eq!(scope_group("group:cs"), Some("cs"));
        assert_eq!(scope_group("sogang-main"), None);
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(1234), "1,234");
        assert_eq!(count(1234567), "1,234,567");
        assert_eq!(
            organization_label("서강대학교 · 컴퓨터공학과"),
            "컴퓨터공학과"
        );
        assert_eq!(organization_label("서강대학교·학생처"), "학생처");
        assert_eq!(organization_label("서강대학교"), "서강대학교");
        assert_eq!(
            organization_label("서강대학교 사이버캠퍼스"),
            "서강대학교 사이버캠퍼스"
        );
    }

    #[test]
    fn deadlines_a_year_away_count_every_day() {
        assert_eq!(
            deadline_label(
                &at("2027-12-01", None, false),
                day("2026-11-22"),
                ClockFormat::Twelve
            ),
            "마감 2027년 12월 1일 · D-374"
        );
        assert_eq!(
            deadline_label(
                &at("0999-03-01", None, false),
                day("0999-02-28"),
                ClockFormat::Twelve
            ),
            "마감 3월 1일 · D-1"
        );
    }
}
