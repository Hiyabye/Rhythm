//! Sidebar and page header details: each source extension's boards, the count
//! beside each page, the scope a board entry opens 받은 소식 on, and what
//! the sync line says.

use crate::{
    archive::{group_scope, organization_label, scope_group},
    clock::{self, ClockFormat},
    nav::{self, Link, Page, Pane},
};
use jiff::{civil::Date, SignedDuration, ZonedDateTime};
use rhythm_core::{
    archive::model::{ArchiveSummary, SourceGroup, SourceInfo, SyncStatus},
    extensions,
    mail::session::Role,
    storage::{feed::FeedStatus, mail::MailAccount},
};

/// The source extensions, in the order their rows nest under 받은 소식, each
/// with the settings pane that its row without boards opens.
pub(crate) const SOURCE_EXTENSIONS: [(&str, Pane); 2] = [
    (extensions::NOTICES, Pane::Boards),
    (extensions::CYBERCAMPUS, Pane::Cybercampus),
];

/// The row of a source extension without a subscribed board: the next step,
/// shown with the → of a move inside the app (#742 SHELL-19).
pub(crate) fn no_boards_label(pane: Pane) -> &'static str {
    match pane {
        Pane::Cybercampus => "사이버캠퍼스 연결하기",
        _ => "게시판 고르기",
    }
}

/// The Cybercampus board, whose courses are listed as their own entries.
const CYBERCAMPUS_FAMILY: &str = "cybercampus";

/// One source extension's rows under 받은 소식: a feed per settings group
/// holding a subscribed board, then the other boards under their
/// organization.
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

/// The count beside a page, when it is not zero. Only a number that is a
/// to-do gets a badge (#742 D5): the unread notices of the subscribed boards
/// on 받은 소식, today's deadlines on 기회, the open tasks on 과제·마감 and
/// the unread mail in the inboxes on 메일.
pub(crate) fn nav_count(
    page: Page,
    summary: Option<&ArchiveSummary>,
    open_tasks: u64,
    mail_unread: u64,
) -> Option<u64> {
    let count = match page {
        Page::Tasks => open_tasks,
        Page::Mail => mail_unread,
        Page::Inbox => summary.map_or(0, |summary| summary.unread),
        Page::Opportunities => summary.map_or(0, |summary| summary.due_today),
        _ => 0,
    };
    (count > 0).then_some(count)
}

/// What a page's count counts, read with it.
pub(crate) fn count_label(page: Page) -> &'static str {
    match page {
        Page::Opportunities => "오늘 마감",
        Page::Tasks => "남은 과제",
        Page::Mail => "읽지 않은 메일",
        _ => UNREAD,
    }
}

/// What a board's, group feed's or course's count counts.
pub(crate) const UNREAD: &str = "읽지 않은 공지";

/// The spoken form of a sidebar count, which is shown alone.
pub(crate) fn count_description(label: &str, count: u64) -> String {
    format!("{label} {count}개")
}

/// The largest count a badge shows in full.
const BADGE_MAX: u64 = 999;

/// A badge's text: the count, or `999+` above that. The spoken form keeps
/// the exact count.
pub(crate) fn badge_text(count: u64) -> String {
    if count > BADGE_MAX {
        format!("{BADGE_MAX}+")
    } else {
        crate::archive::count(count)
    }
}

/// The unread mail in every account's inbox, 메일's badge.
pub(crate) fn inbox_unread(accounts: &[MailAccount]) -> u64 {
    accounts
        .iter()
        .flat_map(|account| &account.folders)
        .filter(|folder| folder.role == Some(Role::Inbox))
        .map(|folder| u64::from(folder.unread))
        .sum()
}

/// What the sidebar's sync line has to say (#742 D5). It is hidden while
/// the subscribed boards were checked lately without an error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SyncLine {
    /// A sync runs: `가져오는 중…` with its page or board count, and core's
    /// own message for the spoken description.
    Running { text: String, message: String },
    /// The last check failed, is old or never happened: a link to the pane
    /// that shows the source's state; `warning` marks a failure or an old
    /// check.
    Attention {
        text: String,
        pane: Pane,
        warning: bool,
    },
}

/// A feed check older than this is stale; the feed syncs every 30 minutes
/// while the app runs. Cybercampus's own check is stale after twice the
/// scheduler's interval, never sooner than this.
const STALE_AFTER: SignedDuration = SignedDuration::from_hours(2);

/// What the sync line says: the running Cybercampus job or feed sync, else
/// a failed last check (the feed's, or Cybercampus's), else a stale check of
/// one source, named (the feed's first), else a source never checked. Only
/// boards whose extension is on count, and `feed` is `None` while
/// 서강대학교 공지 is off. Cybercampus is stale only while the scheduler
/// checks it by itself every `cybercampus_interval` minutes (#769): checked
/// by hand, it is as fresh as the user made it.
pub(crate) fn sync_line(
    job: Option<&SyncStatus>,
    feed: Option<&FeedStatus>,
    sources: &[SourceInfo],
    enabled: &[&str],
    cybercampus_interval: Option<u32>,
    now: &ZonedDateTime,
    format: ClockFormat,
) -> Option<SyncLine> {
    if let Some(job) = job.filter(|job| job.running) {
        let detail = match job.active.as_slice() {
            [one] if one.page > 0 => format!(" · {}쪽", one.page),
            [_, _, ..] => format!(" · 게시판 {}개", job.active.len()),
            _ => String::new(),
        };
        return Some(SyncLine::Running {
            text: format!("{RUNNING}{detail}"),
            message: job.message.clone(),
        });
    }
    if feed.is_some_and(|feed| feed.running) {
        return Some(SyncLine::Running {
            text: RUNNING.into(),
            message: String::new(),
        });
    }
    let listed: Vec<SourceInfo> = boards(sources)
        .filter(|board| {
            board
                .extension
                .as_deref()
                .is_some_and(|extension| enabled.contains(&extension))
        })
        .cloned()
        .collect();
    let public = listed.iter().any(|board| !is_cybercampus(board));
    let cybercampus = listed.iter().find(|board| is_cybercampus(board));
    let attention = |text: String, pane, warning| {
        Some(SyncLine::Attention {
            text,
            pane,
            warning,
        })
    };
    if public && feed.is_some_and(|feed| feed.result.as_deref().is_some_and(|r| r != "ok")) {
        return attention(FAILED.into(), Pane::Boards, true);
    }
    if cybercampus.is_some_and(|board| board.last_error.is_some()) {
        return attention(FAILED.into(), Pane::Cybercampus, true);
    }
    let stale = |checked: &str, after: SignedDuration| {
        clock::local_time(checked, now.time_zone())
            .is_some_and(|at| now.datetime().duration_since(at) > after)
    };
    let stale_line = |source: &str, checked: &str, pane| {
        attention(
            format!(
                "{source} 마지막 확인 {}",
                checked_label(checked, now, format)
            ),
            pane,
            true,
        )
    };
    let feed_checked = feed.and_then(|feed| feed.checked_at.as_deref());
    if let Some(checked) = feed_checked.filter(|checked| public && stale(checked, STALE_AFTER)) {
        return stale_line("공지", checked, Pane::Boards);
    }
    let cybercampus_checked = cybercampus.and_then(|board| board.last_success.as_deref());
    if let (Some(checked), Some(minutes)) = (cybercampus_checked, cybercampus_interval) {
        let after = STALE_AFTER.max(SignedDuration::from_mins(2 * i64::from(minutes)));
        if stale(checked, after) {
            return stale_line("사이버캠퍼스", checked, Pane::Cybercampus);
        }
    }
    if public && feed_checked.is_none() {
        return attention(NEVER.into(), Pane::Boards, false);
    }
    if cybercampus.is_some() && cybercampus_checked.is_none() {
        return attention(NEVER.into(), Pane::Cybercampus, false);
    }
    None
}

const RUNNING: &str = "가져오는 중…";
const FAILED: &str = "가져오지 못함";
const NEVER: &str = "아직 받지 않음";

/// The sync line when the archive context could not be read: the counts
/// beside the pages may be old (#742 SHELL-17).
pub(crate) const CONTEXT_FAILED: &str = "목록을 새로 읽지 못했습니다 · 다시 시도";

/// `11월 29일`, or `오늘 오후 3:05` for today.
pub(crate) fn checked_label(value: &str, now: &ZonedDateTime, format: ClockFormat) -> String {
    let Some(local) = clock::local_time(value, now.time_zone()) else {
        return value.into();
    };
    if local.date() != now.date() {
        return format!("{}월 {}일", local.month(), local.day());
    }
    if value.len() == 10 {
        return "오늘".into();
    }
    format!("오늘 {}", clock::time(local.time(), false, format))
}

/// `11월 29일 일요일`, the 오늘 header's date.
pub(crate) fn header_date(today: Date) -> String {
    const WEEKDAYS: [&str; 7] = ["월", "화", "수", "목", "금", "토", "일"];
    format!(
        "{}월 {}일 {}요일",
        today.month(),
        today.day(),
        WEEKDAYS[today.weekday().to_monday_zero_offset() as usize]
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
    use jiff::tz::{Offset, TimeZone};
    use rhythm_core::{
        archive::model::{SourceDefinition, SourceStatus},
        storage::cybercampus::CybercampusTask,
    };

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
    fn only_to_do_counts_get_a_badge() {
        let summary = ArchiveSummary {
            documents: 10,
            unread: 3,
            unread_all: 7,
            saved: 2,
            new_since_sync: 2,
            resource_bytes: 0,
            trashed: 4,
            due_today: 1,
        };
        let count = |page| nav_count(page, Some(&summary), 5, 6);
        assert_eq!(count(Page::Inbox), Some(3));
        assert_eq!(count(Page::Opportunities), Some(1));
        assert_eq!(count(Page::Tasks), Some(5));
        assert_eq!(count(Page::Mail), Some(6));
        // Counts that ask for nothing: none beside 검색, 보관함, 휴지통 or 오늘.
        for page in [
            Page::Today,
            Page::Search,
            Page::Bookmark,
            Page::Trash,
            Page::Calendar,
            Page::Studium,
            Page::Meals,
        ] {
            assert_eq!(count(page), None, "{page:?}");
        }
        assert_eq!(nav_count(Page::Inbox, None, 0, 0), None);
        assert_eq!(nav_count(Page::Tasks, None, 0, 0), None);
        assert_eq!(nav_count(Page::Mail, None, 0, 0), None);
    }

    #[test]
    fn counts_are_read_with_what_they_count() {
        assert_eq!(
            count_description(count_label(Page::Inbox), 3),
            "읽지 않은 공지 3개"
        );
        assert_eq!(
            count_description(count_label(Page::Opportunities), 1),
            "오늘 마감 1개"
        );
        assert_eq!(
            count_description(count_label(Page::Tasks), 5),
            "남은 과제 5개"
        );
        assert_eq!(
            count_description(count_label(Page::Mail), 6),
            "읽지 않은 메일 6개"
        );
        assert_eq!(count_description(UNREAD, 1200), "읽지 않은 공지 1200개");
    }

    #[test]
    fn badges_stop_at_999() {
        assert_eq!(badge_text(1), "1");
        assert_eq!(badge_text(999), "999");
        assert_eq!(badge_text(1000), "999+");
        assert_eq!(badge_text(12_345), "999+");
    }

    #[test]
    fn the_mail_badge_counts_unread_inbox_mail_of_every_account() {
        use rhythm_core::storage::mail::{MailAccount, MailFolder};
        let folder = |role, unread| MailFolder {
            id: 0,
            name: String::new(),
            display_name: String::new(),
            delimiter: None,
            role,
            selectable: true,
            synced: true,
            messages: 10,
            unread,
        };
        let account = |folders| MailAccount {
            id: 0,
            preset: "naver".into(),
            address: String::new(),
            created_at: String::new(),
            checked_at: None,
            synced_at: None,
            last_error: None,
            folders,
        };
        let accounts = [
            account(vec![
                folder(Some(Role::Inbox), 2),
                folder(Some(Role::Sent), 4),
            ]),
            account(vec![folder(Some(Role::Inbox), 3), folder(None, 7)]),
        ];
        assert_eq!(inbox_unread(&accounts), 5);
        assert_eq!(inbox_unread(&[]), 0);
    }

    fn feed(checked: Option<&str>, result: Option<&str>, running: bool) -> FeedStatus {
        FeedStatus {
            running,
            generated_at: None,
            checked_at: checked.map(Into::into),
            stale: false,
            result: result.map(Into::into),
            error: None,
            failing_boards: Vec::new(),
        }
    }

    #[test]
    fn the_sync_line_speaks_only_when_there_is_something_to_say() {
        let now = jiff::civil::date(2026, 11, 29)
            .at(15, 0, 0, 0)
            .to_zoned_datetime(TimeZone::fixed(Offset::constant(9)))
            .unwrap();
        let main = source(
            "main",
            "main",
            "서강대학교",
            None,
            extensions::NOTICES,
            true,
            0,
        );
        let mut cyber = source(
            "cybercampus",
            "cybercampus",
            "사이버캠퍼스",
            None,
            extensions::CYBERCAMPUS,
            true,
            0,
        );
        let both = [extensions::NOTICES, extensions::CYBERCAMPUS];
        let line = |job, feed: Option<&FeedStatus>, sources: &[SourceInfo], enabled: &[&str]| {
            sync_line(job, feed, sources, enabled, None, &now, ClockFormat::Twelve)
        };
        let attention = |text: &str, pane, warning| {
            Some(SyncLine::Attention {
                text: text.into(),
                pane,
                warning,
            })
        };
        let sources = [main.clone()];
        // Fresh: checked at 14:30 KST.
        let fresh = feed(Some("2026-11-29T14:30:00+09:00"), Some("ok"), false);
        assert_eq!(line(None, Some(&fresh), &sources, &both), None);
        // Stale: checked over two hours ago.
        let old = feed(Some("2026-11-29T12:30:00+09:00"), Some("ok"), false);
        assert_eq!(
            line(None, Some(&old), &sources, &both),
            attention("공지 마지막 확인 오늘 오후 12:30", Pane::Boards, true)
        );
        // Failed, and never checked.
        let failed = feed(Some("2026-11-29T14:30:00+09:00"), Some("offline"), false);
        assert_eq!(
            line(None, Some(&failed), &sources, &both),
            attention("가져오지 못함", Pane::Boards, true)
        );
        assert_eq!(
            line(None, Some(&feed(None, None, false)), &sources, &both),
            attention("아직 받지 않음", Pane::Boards, false)
        );
        // Running: the feed, or the Cybercampus job with its page.
        assert_eq!(
            line(None, Some(&feed(None, None, true)), &sources, &both),
            Some(SyncLine::Running {
                text: "가져오는 중…".into(),
                message: String::new(),
            })
        );
        let job = SyncStatus {
            running: true,
            mode: None,
            message: "동기화를 준비하고 있습니다.".into(),
            active: vec![rhythm_core::archive::model::ActiveSource {
                source_id: "cybercampus".into(),
                mode: rhythm_core::archive::model::SyncMode::Incremental,
                page: 3,
                message: String::new(),
            }],
        };
        assert_eq!(
            line(Some(&job), Some(&fresh), &sources, &both),
            Some(SyncLine::Running {
                text: "가져오는 중… · 3쪽".into(),
                message: "동기화를 준비하고 있습니다.".into(),
            })
        );
        // A failed Cybercampus run leads to its pane.
        cyber.last_error = Some("로그인 실패".into());
        assert_eq!(
            line(None, None, std::slice::from_ref(&cyber), &both),
            attention("가져오지 못함", Pane::Cybercampus, true)
        );
        // Boards whose extension is off, or no boards at all: nothing.
        assert_eq!(line(None, None, &sources, &[extensions::CYBERCAMPUS]), None);
        assert_eq!(line(None, None, &[], &both), None);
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
        let now: jiff::Timestamp = "2026-11-29T14:59:00Z".parse().unwrap();
        assert!(task(Some("2026-11-29"), None, false, false).open(now));
        assert!(task(Some("2026-11-29T23:59"), None, false, false).open(now));
        assert!(!task(Some("2026-11-29T23:58"), None, false, false).open(now));
        // The late window keeps it open.
        assert!(task(
            Some("2026-11-28T18:00"),
            Some("2026-12-01T18:00"),
            false,
            false
        )
        .open(now));
        assert!(!task(Some("2026-11-29T23:59"), None, true, false).open(now));
        // Pending without a deadline is still to do; no deadline otherwise is not.
        assert!(task(None, None, false, true).open(now));
        assert!(!task(None, None, false, false).open(now));
    }

    #[test]
    fn each_source_is_judged_by_its_own_last_check() {
        let now = jiff::civil::date(2026, 11, 29)
            .at(15, 0, 0, 0)
            .to_zoned_datetime(TimeZone::fixed(Offset::constant(9)))
            .unwrap();
        let main = source(
            "main",
            "main",
            "서강대학교",
            None,
            extensions::NOTICES,
            true,
            0,
        );
        let mut cyber = source(
            "cybercampus",
            "cybercampus",
            "사이버캠퍼스",
            None,
            extensions::CYBERCAMPUS,
            true,
            0,
        );
        let both = [extensions::NOTICES, extensions::CYBERCAMPUS];
        let sources = |cyber: &SourceInfo| [main.clone(), cyber.clone()];
        let line = |feed: &FeedStatus, sources: &[SourceInfo], interval| {
            sync_line(
                None,
                Some(feed),
                sources,
                &both,
                interval,
                &now,
                ClockFormat::Twelve,
            )
        };
        let attention = |text: &str, pane, warning| {
            Some(SyncLine::Attention {
                text: text.into(),
                pane,
                warning,
            })
        };
        // The feed checked three hours ago (12:00 KST), Cybercampus 1.5 h ago
        // (13:30 KST, stored as UTC): a fresh Cybercampus no longer hides
        // the stale feed.
        let old = feed(Some("2026-11-29T12:00:00+09:00"), Some("ok"), false);
        let fresh = feed(Some("2026-11-29T14:30:00+09:00"), Some("ok"), false);
        cyber.last_success = Some("2026-11-29 04:30:00".into());
        let stale_feed = attention("공지 마지막 확인 오늘 오후 12:00", Pane::Boards, true);
        assert_eq!(line(&old, &sources(&cyber), Some(30)), stale_feed);
        assert_eq!(line(&old, &sources(&cyber), None), stale_feed);
        assert_eq!(line(&fresh, &sources(&cyber), Some(30)), None);
        // Cybercampus three hours ago: stale only while the scheduler checks
        // it, after twice its interval (at least two hours).
        cyber.last_success = Some("2026-11-29 03:00:00".into());
        let stale_cyber = attention(
            "사이버캠퍼스 마지막 확인 오늘 오후 12:00",
            Pane::Cybercampus,
            true,
        );
        assert_eq!(line(&fresh, &sources(&cyber), Some(30)), stale_cyber);
        assert_eq!(line(&fresh, &sources(&cyber), Some(60)), stale_cyber);
        assert_eq!(line(&fresh, &sources(&cyber), Some(120)), None);
        assert_eq!(line(&fresh, &sources(&cyber), None), None);
        // Both stale: the feed first.
        assert_eq!(line(&old, &sources(&cyber), Some(30)), stale_feed);
        // Without a public board the feed's check does not count.
        assert_eq!(
            line(&old, std::slice::from_ref(&cyber), Some(30)),
            stale_cyber
        );
        // Cybercampus never fetched, beside a fresh feed.
        cyber.last_success = None;
        assert_eq!(
            line(&fresh, &sources(&cyber), None),
            attention("아직 받지 않음", Pane::Cybercampus, false)
        );
        // A failure still comes before a stale check.
        cyber.last_error = Some("로그인 실패".into());
        assert_eq!(
            line(&old, &sources(&cyber), Some(30)),
            attention("가져오지 못함", Pane::Cybercampus, true)
        );
    }

    #[test]
    fn checked_labels_name_today_with_its_time() {
        let now = jiff::civil::date(2026, 11, 29)
            .at(15, 0, 0, 0)
            .to_zoned_datetime(TimeZone::fixed(Offset::constant(9)))
            .unwrap();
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
        let day = |y, m, d| Date::new(y, m, d).unwrap();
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
