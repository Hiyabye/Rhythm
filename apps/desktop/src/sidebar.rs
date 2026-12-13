//! Sidebar and page header details: each source extension's boards, the count
//! beside each page, the scope a board entry opens 받은 소식 on, and the
//! sync line's last check.

use crate::{
    archive::{group_scope, organization_label, scope_group},
    clock::{self, ClockFormat},
    nav::{self, Link, Page, Pane},
};
use chrono::{DateTime, Datelike as _, NaiveDateTime, TimeZone, Utc};
use rhythm_core::{
    archive::model::{ArchiveSummary, SourceGroup, SourceInfo},
    extensions,
    storage::cybercampus::CybercampusTask,
};

/// The source extensions, each with its own sidebar section and the
/// settings pane its 구독한 게시판 없음 entry opens.
pub(crate) const SOURCE_EXTENSIONS: [(&str, Pane); 2] = [
    (extensions::NOTICES, Pane::Boards),
    (extensions::CYBERCAMPUS, Pane::Cybercampus),
];

/// The Cybercampus board, whose courses are listed as their own entries.
const CYBERCAMPUS_FAMILY: &str = "cybercampus";

/// One source extension's entries: a feed per settings group holding a
/// subscribed board, then the other boards under their organization.
pub(crate) struct Section<'a> {
    pub(crate) extension: &'static str,
    pub(crate) pane: Pane,
    pub(crate) feeds: Vec<Feed<'a>>,
    pub(crate) organizations: Vec<(&'a str, Vec<&'a SourceInfo>)>,
}

/// A settings group's feed; its count covers every board placed in it.
pub(crate) struct Feed<'a> {
    pub(crate) group: &'a SourceGroup,
    pub(crate) family: &'a str,
    pub(crate) unread: u64,
}

/// The boards the sidebar lists: supported and subscribed.
pub(crate) fn boards(sources: &[SourceInfo]) -> impl Iterator<Item = &SourceInfo> {
    sources
        .iter()
        .filter(|item| item.definition.supported && item.subscribed)
}

/// The sections of the enabled source extensions, in their fixed order.
/// "학사 공지" or "학사공지" repeat across organizations, so ungrouped boards
/// stay under theirs.
pub(crate) fn sections<'a>(
    enabled: &[&str],
    sources: &'a [SourceInfo],
    groups: &'a [SourceGroup],
) -> Vec<Section<'a>> {
    SOURCE_EXTENSIONS
        .iter()
        .filter(|(id, _)| enabled.contains(id))
        .map(|&(extension, pane)| {
            let owned: Vec<&SourceInfo> = boards(sources)
                .filter(|item| item.extension.as_deref() == Some(extension))
                .collect();
            let feeds = groups
                .iter()
                .filter(|group| {
                    owned
                        .iter()
                        .any(|board| board.definition.group.as_deref() == Some(group.id.as_str()))
                })
                .map(|group| {
                    let members = sources
                        .iter()
                        .filter(|item| item.definition.group.as_deref() == Some(group.id.as_str()));
                    Feed {
                        group,
                        family: sources
                            .iter()
                            .find(|item| {
                                item.definition.group.as_deref() == Some(group.id.as_str())
                            })
                            .map_or("other", |item| item.definition.family.as_str()),
                        unread: members.map(|item| item.unread).sum(),
                    }
                })
                .collect();
            let mut organizations: Vec<(&str, Vec<&SourceInfo>)> = Vec::new();
            for board in owned.into_iter().filter(|board| {
                board
                    .definition
                    .group
                    .as_ref()
                    .is_none_or(|id| !groups.iter().any(|group| &group.id == id))
            }) {
                let label = organization_label(&board.definition.organization);
                match organizations.iter_mut().find(|(name, _)| *name == label) {
                    Some((_, members)) => members.push(board),
                    None => organizations.push((label, vec![board])),
                }
            }
            Section {
                extension,
                pane,
                feeds,
                organizations,
            }
        })
        .collect()
}

/// Whether a board is the Cybercampus one, listed as its courses.
pub(crate) fn is_cybercampus(board: &SourceInfo) -> bool {
    board.definition.family == CYBERCAMPUS_FAMILY
}

/// The count beside a page, when it is not zero.
pub(crate) fn nav_count(
    page: Page,
    summary: Option<&ArchiveSummary>,
    open_tasks: u64,
) -> Option<u64> {
    let count = match page {
        Page::Tasks => open_tasks,
        page => {
            let summary = summary?;
            match page {
                Page::Today => summary.new_since_sync,
                Page::Inbox => summary.unread,
                Page::Search => summary.unread_all,
                Page::Opportunities => summary.due_today,
                Page::Bookmark => summary.saved,
                Page::Trash => summary.trashed,
                _ => 0,
            }
        }
    };
    (count > 0).then_some(count)
}

/// What a page's count counts, read with it.
pub(crate) fn count_label(page: Page) -> &'static str {
    match page {
        Page::Today => "최근 동기화로 새 공지",
        Page::Opportunities => "오늘 마감",
        Page::Bookmark => "저장한 공지",
        Page::Tasks => "남은 과제",
        Page::Trash => "휴지통의 공지",
        _ => UNREAD,
    }
}

/// What a board's, group feed's or course's count counts.
pub(crate) const UNREAD: &str = "읽지 않은 공지";

/// The spoken form of a sidebar count, which is shown alone.
pub(crate) fn count_description(label: &str, count: u64) -> String {
    format!("{label} {count}개")
}

/// Core's eClass time in Korea as a chrono time: core speaks `jiff`, the app
/// still `chrono` (#690). jiff keeps the seconds and their fraction signed alike.
pub(crate) fn kst_instant(value: &str) -> Option<DateTime<Utc>> {
    let at = rhythm_core::storage::cybercampus::kst_instant(value)?;
    let (seconds, nanos) = (at.as_second(), at.subsec_nanosecond());
    if nanos < 0 {
        DateTime::from_timestamp(seconds - 1, (nanos + 1_000_000_000) as u32)
    } else {
        DateTime::from_timestamp(seconds, nanos as u32)
    }
}

/// Still to do: unsubmitted, and pending or not past its (late) deadline.
/// The 과제·마감 count uses it.
pub(crate) fn open_task(task: &CybercampusTask, now: DateTime<Utc>) -> bool {
    // `now` is the clock's time, which both crates hold exactly as a `SystemTime`.
    std::time::SystemTime::from(now)
        .try_into()
        .is_ok_and(|now| task.open(now))
}

/// The newest of the checks behind the subscribed boards: the feed's last
/// successful sync for public boards, Cybercampus's own last run.
pub(crate) fn last_checked<'a>(
    sources: &'a [SourceInfo],
    feed_checked: Option<&'a str>,
) -> Option<&'a str> {
    let mut checks: Vec<&str> = boards(sources)
        .filter(|item| is_cybercampus(item))
        .filter_map(|item| item.last_success.as_deref())
        .collect();
    if boards(sources).any(|item| !is_cybercampus(item)) {
        checks.extend(feed_checked);
    }
    checks
        .into_iter()
        .filter_map(|value| clock::local_time(value, &Utc).map(|at| (at, value)))
        .max_by_key(|(at, _)| *at)
        .map(|(_, value)| value)
}

/// `11월 29일`, or `오늘 오후 3:05` for today.
pub(crate) fn checked_label<Z: TimeZone>(
    value: &str,
    now: &DateTime<Z>,
    format: ClockFormat,
) -> String {
    let Some(local) = clock::local_time(value, &now.timezone()) else {
        return value.into();
    };
    if local.date() != now.naive_local().date() {
        return format!("{}월 {}일", local.month(), local.day());
    }
    if value.len() == 10 {
        return "오늘".into();
    }
    format!("오늘 {}", clock::time(local.time(), false, format))
}

/// `11월 29일 일요일`, the 오늘 header's date.
pub(crate) fn header_date(now: NaiveDateTime) -> String {
    const WEEKDAYS: [&str; 7] = ["월", "화", "수", "목", "금", "토", "일"];
    format!(
        "{}월 {}일 {}요일",
        now.month(),
        now.day(),
        WEEKDAYS[now.weekday().num_days_from_monday() as usize]
    )
}

/// What 받은 소식 is scoped to: a group feed, a board, or one of
/// Cybercampus's courses (the board plus the course's category).
pub(crate) struct Scoped<'a> {
    pub(crate) group: Option<&'a SourceGroup>,
    pub(crate) board: Option<&'a SourceInfo>,
    pub(crate) course: Option<&'a str>,
}

impl<'a> Scoped<'a> {
    pub(crate) fn of(
        page: Page,
        scope: &str,
        category: &'a str,
        sources: &'a [SourceInfo],
        groups: &'a [SourceGroup],
        courses: &[&str],
    ) -> Self {
        if page != Page::Inbox || scope.is_empty() {
            return Self {
                group: None,
                board: None,
                course: None,
            };
        }
        let board = sources.iter().find(|item| item.definition.id == scope);
        let course = board
            .filter(|board| is_cybercampus(board) && courses.contains(&category))
            .map(|_| category);
        Self {
            group: scope_group(scope).and_then(|id| groups.iter().find(|group| group.id == id)),
            board,
            course,
        }
    }

    /// The group feed whose sidebar entry is current: the scoped group, or
    /// the group of the scoped board.
    pub(crate) fn feed(&self) -> Option<&'a str> {
        self.group.map(|group| group.id.as_str()).or_else(|| {
            self.board
                .and_then(|board| board.definition.group.as_deref())
        })
    }
}

/// Whether 받은 소식 stays open on `scope` although its own extension is off:
/// a subscribed board (Cybercampus's alone) or its group keeps it.
pub(crate) fn keeps_inbox(scope: &str, sources: &[SourceInfo]) -> bool {
    !scope.is_empty()
        && boards(sources).any(|board| {
            board.definition.id == scope
                || board
                    .definition
                    .group
                    .as_deref()
                    .is_some_and(|group| group_scope(group) == scope)
        })
}

/// The page, scope and category a [`Link`] opens, or `None` when it would
/// lead into a page whose extension is off, to a board the sidebar does not
/// list (unsupported or unsubscribed, so 받은 소식 would show nothing) or to
/// a malformed day. Pages show a board, course or date as a link only while
/// this finds a target.
pub(crate) fn link_target(
    link: &Link,
    enabled: &[&str],
    sources: &[SourceInfo],
) -> Option<(Page, String, String)> {
    let listed = |board: &&SourceInfo| {
        board
            .extension
            .as_deref()
            .is_some_and(|extension| enabled.contains(&extension))
    };
    match link {
        Link::Board(id) => boards(sources)
            .filter(listed)
            .find(|board| board.definition.id == *id)
            .map(|board| (Page::Inbox, board.definition.id.clone(), String::new())),
        Link::Course(name) => boards(sources)
            .filter(listed)
            .find(|board| is_cybercampus(board))
            .map(|board| (Page::Inbox, board.definition.id.clone(), name.clone())),
        Link::Day(day) => (enabled.contains(&extensions::CALENDAR) && nav::is_day(day))
            .then(|| (Page::Calendar, String::new(), String::new())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, NaiveDate};
    use rhythm_core::archive::model::{SourceDefinition, SourceStatus};

    fn source(
        id: &str,
        family: &str,
        organization: &str,
        group: Option<&str>,
        extension: &str,
        subscribed: bool,
        unread: u64,
    ) -> SourceInfo {
        SourceInfo {
            definition: SourceDefinition {
                id: id.into(),
                name: id.into(),
                organization: organization.into(),
                description: String::new(),
                url: String::new(),
                family: family.into(),
                supported: true,
                group: group.map(Into::into),
            },
            subscribed,
            selected: subscribed,
            last_attempt: None,
            last_success: None,
            last_error: None,
            next_page: 0,
            history_complete: true,
            status: SourceStatus::Idle,
            discovered: 0,
            archived: 0,
            failed: 0,
            skipped_count: 0,
            skipped: Vec::new(),
            extension: Some(extension.into()),
            unread,
            feed: None,
        }
    }

    fn group(id: &str) -> SourceGroup {
        SourceGroup {
            id: id.into(),
            name: format!("{id} 이름"),
            parent: None,
            enabled: true,
        }
    }

    #[test]
    fn sections_list_group_feeds_then_boards_by_organization() {
        let notices = extensions::NOTICES;
        let sources = vec![
            source(
                "cs-1",
                "computing",
                "서강대학교 · 컴퓨터공학과",
                Some("cs"),
                notices,
                true,
                2,
            ),
            // Unsubscribed boards still count toward their group's feed.
            source(
                "cs-2",
                "computing",
                "서강대학교 · 컴퓨터공학과",
                Some("cs"),
                notices,
                false,
                5,
            ),
            source("main", "main", "서강대학교", None, notices, true, 1),
            source(
                "bio",
                "k2web",
                "서강대학교 · 생명과학과",
                None,
                notices,
                true,
                0,
            ),
            source(
                "bio-2",
                "k2web",
                "서강대학교 · 생명과학과",
                None,
                notices,
                true,
                0,
            ),
            source(
                "off",
                "k2web",
                "서강대학교 · 화학과",
                None,
                notices,
                false,
                0,
            ),
            source(
                "cybercampus",
                "cybercampus",
                "사이버캠퍼스",
                None,
                extensions::CYBERCAMPUS,
                true,
                3,
            ),
        ];
        let groups = vec![group("cs"), group("empty")];
        let all = sections(&[notices, extensions::CYBERCAMPUS], &sources, &groups);
        assert_eq!(all.len(), 2);
        let notice = &all[0];
        assert_eq!(notice.pane, Pane::Boards);
        assert_eq!(notice.feeds.len(), 1);
        assert_eq!(notice.feeds[0].group.id, "cs");
        assert_eq!(notice.feeds[0].family, "computing");
        assert_eq!(notice.feeds[0].unread, 7);
        let organizations: Vec<(&str, Vec<&str>)> = notice
            .organizations
            .iter()
            .map(|(name, boards)| {
                (
                    *name,
                    boards.iter().map(|b| b.definition.id.as_str()).collect(),
                )
            })
            .collect();
        assert_eq!(
            organizations,
            [
                ("서강대학교", vec!["main"]),
                ("생명과학과", vec!["bio", "bio-2"])
            ]
        );
        assert_eq!(all[1].pane, Pane::Cybercampus);
        assert_eq!(all[1].organizations[0].0, "사이버캠퍼스");
        // Only enabled extensions get a section.
        assert_eq!(
            sections(&[extensions::CYBERCAMPUS], &sources, &groups).len(),
            1
        );
        assert!(sections(&[], &sources, &groups).is_empty());
    }

    #[test]
    fn counts_follow_the_summary_and_hide_zero() {
        let summary = ArchiveSummary {
            documents: 10,
            unread: 3,
            unread_all: 7,
            saved: 0,
            new_since_sync: 2,
            resource_bytes: 0,
            trashed: 4,
            due_today: 1,
        };
        let count = |page| nav_count(page, Some(&summary), 5);
        assert_eq!(count(Page::Today), Some(2));
        assert_eq!(count(Page::Inbox), Some(3));
        assert_eq!(count(Page::Search), Some(7));
        assert_eq!(count(Page::Opportunities), Some(1));
        assert_eq!(count(Page::Bookmark), None);
        assert_eq!(count(Page::Trash), Some(4));
        assert_eq!(count(Page::Tasks), Some(5));
        assert_eq!(count(Page::Calendar), None);
        assert_eq!(nav_count(Page::Inbox, None, 0), None);
        assert_eq!(nav_count(Page::Tasks, None, 0), None);
    }

    #[test]
    fn counts_are_read_with_what_they_count() {
        assert_eq!(
            count_description(count_label(Page::Today), 2),
            "최근 동기화로 새 공지 2개"
        );
        assert_eq!(
            count_description(count_label(Page::Search), 7),
            "읽지 않은 공지 7개"
        );
        assert_eq!(
            count_description(count_label(Page::Tasks), 5),
            "남은 과제 5개"
        );
        assert_eq!(count_description(UNREAD, 1200), "읽지 않은 공지 1200개");
    }

    fn task(
        due: Option<&str>,
        late: Option<&str>,
        submitted: bool,
        pending: bool,
    ) -> CybercampusTask {
        CybercampusTask {
            course_key: "c".into(),
            course_name: "과목".into(),
            category: "assignment".into(),
            item_id: "1".into(),
            label: "과제".into(),
            title: "과제".into(),
            week: None,
            opens_at: None,
            due_at: due.map(Into::into),
            late_due_at: late.map(Into::into),
            status: None,
            submitted_at: submitted.then(|| "2026-11-01T10:00".into()),
            pending,
            updated_at: String::new(),
        }
    }

    #[test]
    fn open_tasks_read_deadlines_as_korean_time() {
        // 2026-11-29 14:59:59 UTC is 23:59:59 KST.
        let now = Utc.with_ymd_and_hms(2026, 11, 29, 14, 59, 0).unwrap();
        assert!(open_task(
            &task(Some("2026-11-29"), None, false, false),
            now
        ));
        assert!(open_task(
            &task(Some("2026-11-29T23:59"), None, false, false),
            now
        ));
        assert!(!open_task(
            &task(Some("2026-11-29T23:58"), None, false, false),
            now
        ));
        // The late window keeps it open.
        assert!(open_task(
            &task(
                Some("2026-11-28T18:00"),
                Some("2026-12-01T18:00"),
                false,
                false
            ),
            now
        ));
        assert!(!open_task(
            &task(Some("2026-11-29T23:59"), None, true, false),
            now
        ));
        // Pending without a deadline is still to do; no deadline otherwise is not.
        assert!(open_task(&task(None, None, false, true), now));
        assert!(!open_task(&task(None, None, false, false), now));
    }

    #[test]
    fn the_last_check_is_the_newest_behind_subscribed_boards() {
        let mut cyber = source(
            "cybercampus",
            "cybercampus",
            "사이버캠퍼스",
            None,
            extensions::CYBERCAMPUS,
            true,
            0,
        );
        cyber.last_success = Some("2026-11-29 03:00:00".into());
        let main = source(
            "main",
            "main",
            "서강대학교",
            None,
            extensions::NOTICES,
            true,
            0,
        );
        let feed = Some("2026-11-29T12:30:00+09:00");
        // 12:30 KST is 03:30 UTC, after Cybercampus's 03:00 UTC.
        assert_eq!(last_checked(&[cyber.clone(), main.clone()], feed), feed);
        // Without a public board the feed's check does not count.
        assert_eq!(
            last_checked(std::slice::from_ref(&cyber), feed),
            Some("2026-11-29 03:00:00")
        );
        assert_eq!(last_checked(std::slice::from_ref(&main), None), None);
        assert_eq!(last_checked(&[], feed), None);
    }

    #[test]
    fn checked_labels_name_today_with_its_time() {
        let seoul = FixedOffset::east_opt(9 * 3600).unwrap();
        let now = seoul.with_ymd_and_hms(2026, 11, 29, 15, 0, 0).unwrap();
        assert_eq!(
            checked_label("2026-11-29 03:05:00", &now, ClockFormat::Twelve),
            "오늘 오후 12:05"
        );
        assert_eq!(
            checked_label("2026-11-29T09:30:00+09:00", &now, ClockFormat::TwentyFour),
            "오늘 09:30"
        );
        assert_eq!(
            checked_label("2026-11-28T23:30:00+09:00", &now, ClockFormat::Twelve),
            "11월 28일"
        );
        assert_eq!(
            checked_label("2026-11-29", &now, ClockFormat::Twelve),
            "오늘"
        );
        assert_eq!(checked_label("어제", &now, ClockFormat::Twelve), "어제");
    }

    #[test]
    fn the_header_date_names_the_weekday() {
        let day = |y, m, d| {
            NaiveDate::from_ymd_opt(y, m, d)
                .unwrap()
                .and_hms_opt(9, 0, 0)
                .unwrap()
        };
        assert_eq!(header_date(day(2026, 11, 29)), "11월 29일 일요일");
        assert_eq!(header_date(day(2026, 11, 30)), "11월 30일 월요일");
    }

    #[test]
    fn links_lead_only_to_listed_boards_and_enabled_pages() {
        let mut unsupported = source(
            "old",
            "computing",
            "서강대학교 · 컴퓨터공학과",
            None,
            extensions::NOTICES,
            true,
            0,
        );
        unsupported.definition.supported = false;
        let sources = vec![
            source(
                "cs-1",
                "computing",
                "서강대학교 · 컴퓨터공학과",
                Some("cs"),
                extensions::NOTICES,
                true,
                0,
            ),
            source(
                "cs-2",
                "computing",
                "서강대학교 · 컴퓨터공학과",
                None,
                extensions::NOTICES,
                false,
                0,
            ),
            unsupported,
            source(
                "cybercampus",
                "cybercampus",
                "사이버캠퍼스",
                None,
                extensions::CYBERCAMPUS,
                true,
                0,
            ),
        ];
        let all = [
            extensions::NOTICES,
            extensions::CYBERCAMPUS,
            extensions::CALENDAR,
        ];
        let target = |link: Link, enabled: &[&str]| link_target(&link, enabled, &sources);
        let inbox = |scope: &str, category: &str| {
            Some((Page::Inbox, scope.to_owned(), category.to_owned()))
        };

        assert_eq!(target(Link::Board("cs-1".into()), &all), inbox("cs-1", ""));
        // Unsubscribed, unsupported and unknown boards are not listed.
        assert_eq!(target(Link::Board("cs-2".into()), &all), None);
        assert_eq!(target(Link::Board("old".into()), &all), None);
        assert_eq!(target(Link::Board("nope".into()), &all), None);
        // A board's own extension must be on.
        assert_eq!(
            target(Link::Board("cs-1".into()), &[extensions::CYBERCAMPUS]),
            None
        );
        assert_eq!(
            target(Link::Course("자료구조".into()), &all),
            inbox("cybercampus", "자료구조")
        );
        assert_eq!(
            target(Link::Course("자료구조".into()), &[extensions::NOTICES]),
            None
        );
        assert_eq!(
            target(Link::Day("2026-12-11".into()), &all),
            Some((Page::Calendar, String::new(), String::new()))
        );
        assert_eq!(
            target(Link::Day("2026-12-11".into()), &[extensions::NOTICES]),
            None
        );
        assert_eq!(target(Link::Day("12월 11일".into()), &all), None);
    }

    #[test]
    fn scopes_name_the_group_board_or_course() {
        let sources = vec![
            source(
                "cs-1",
                "computing",
                "서강대학교 · 컴퓨터공학과",
                Some("cs"),
                extensions::NOTICES,
                true,
                0,
            ),
            source(
                "cybercampus",
                "cybercampus",
                "사이버캠퍼스",
                None,
                extensions::CYBERCAMPUS,
                true,
                0,
            ),
        ];
        let groups = vec![group("cs")];
        let courses = ["자료구조"];
        let of =
            |page, scope, category| Scoped::of(page, scope, category, &sources, &groups, &courses);
        let scoped = of(Page::Inbox, "group:cs", "");
        assert_eq!(scoped.group.map(|g| g.id.as_str()), Some("cs"));
        assert_eq!(scoped.feed(), Some("cs"));
        let scoped = of(Page::Inbox, "cs-1", "");
        assert_eq!(scoped.board.map(|b| b.definition.id.as_str()), Some("cs-1"));
        // A board inside a group keeps the group's entry current.
        assert_eq!(scoped.feed(), Some("cs"));
        assert_eq!(
            of(Page::Inbox, "cybercampus", "자료구조").course,
            Some("자료구조")
        );
        assert_eq!(of(Page::Inbox, "cybercampus", "없는 과목").course, None);
        assert!(of(Page::Search, "cs-1", "").board.is_none());
        assert!(keeps_inbox("cybercampus", &sources));
        assert!(keeps_inbox("group:cs", &sources));
        assert!(!keeps_inbox("", &sources));
        assert!(!keeps_inbox("gone", &sources));
    }
}
