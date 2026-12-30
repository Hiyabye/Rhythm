//! This module maps extension IDs to shell pages and settings panes. Core
//! owns whether each extension is on. Entries without an extension belong
//! to the core shell and are always shown.

use rhythm_core::{proactive::NotificationActivation, shell::Event, studium::rooms::ROOMS};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Today,
    Inbox,
    Search,
    Bookmark,
    Opportunities,
    Tasks,
    Mail,
    Calendar,
    Dday,
    Studium,
    Meals,
    Trash,
    Settings(Pane),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pane {
    Extensions,
    General,
    Boards,
    Cybercampus,
    Mail,
    Studium,
    Personalization,
    Ai,
    Notifications,
    Agent,
    Data,
}

pub(crate) struct Item<T> {
    pub(crate) id: T,
    pub(crate) label: &'static str,
    pub(crate) extension: Option<&'static str>,
}

const fn item<T>(id: T, label: &'static str, extension: Option<&'static str>) -> Item<T> {
    Item {
        id,
        label,
        extension,
    }
}

/// The sidebar's pages in its order, which is also the order of the 이동
/// menu, ⌘1…⌘9 and the sidebar's keyboard moves. [`place`] splits them into
/// the spacing groups and the bottom block. 검색 is not one of them: it is a
/// field at the top of the sidebar ([`SEARCH`]).
pub(crate) const NAVIGATION: [Item<Page>; 11] = [
    item(Page::Today, "오늘", None),
    item(Page::Inbox, "받은 소식", Some("sogang_notices")),
    // AI categories with the deadlines found in each notice (#87).
    item(Page::Opportunities, "기회", Some("ai")),
    item(Page::Bookmark, "보관함", Some("saved")),
    item(Page::Tasks, "과제·마감", Some("cybercampus")),
    item(Page::Calendar, "캘린더", Some("calendar")),
    item(Page::Dday, "디데이", Some("dday")),
    // The user's own mail accounts, read-only (#586).
    item(Page::Mail, "메일", Some("email")),
    item(Page::Studium, "열람실", Some("studium")),
    // The dormitory menu from the feed (#318).
    item(Page::Meals, "식단", Some("meals")),
    // Shown only while a source extension is on or it still holds notices.
    item(Page::Trash, "휴지통", None),
];

/// 검색: the field at the top of the sidebar opens it, so it is no entry of
/// the page list, the 이동 menu's pages or ⌘1…⌘9 (the menu's 검색 and ⌘F
/// reach it instead).
pub(crate) const SEARCH: Item<Page> = item(Page::Search, "검색", Some("search"));

/// Where a page sits in the sidebar (#742 D5): one of the page list's
/// spacing groups (separated by space only, no headings), or the bottom
/// block beside 설정.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// 오늘, 받은 소식, 기회, 보관함 (0); 과제·마감, 캘린더 (1); 메일, 열람실,
    /// 식단 (2).
    Group(u8),
    Bottom,
}

pub(crate) fn place(page: Page) -> Place {
    match page {
        Page::Today | Page::Inbox | Page::Opportunities | Page::Bookmark | Page::Search => {
            Place::Group(0)
        }
        Page::Tasks | Page::Calendar | Page::Dday => Place::Group(1),
        Page::Mail | Page::Studium | Page::Meals => Place::Group(2),
        Page::Trash | Page::Settings(_) => Place::Bottom,
    }
}

pub(crate) const SETTINGS_PANES: [Item<Pane>; 11] = [
    item(Pane::Extensions, "확장 기능", None),
    item(Pane::General, "일반", None),
    item(Pane::Boards, "게시판", Some("sogang_notices")),
    item(Pane::Cybercampus, "사이버캠퍼스", Some("cybercampus")),
    item(Pane::Mail, "메일", Some("email")),
    item(Pane::Studium, "열람실", Some("studium")),
    item(Pane::Personalization, "관심사", Some("recommendations")),
    item(Pane::Ai, "AI 분류", Some("ai")),
    item(Pane::Notifications, "알림·백그라운드", Some("proactive")),
    // The command for local AI agents (#585).
    item(Pane::Agent, "AI 에이전트 연결", Some("cli")),
    item(Pane::Data, "데이터 및 정보", None),
];

fn contributed<T>(items: &'static [Item<T>], enabled: &[&str]) -> Vec<&'static Item<T>> {
    items
        .iter()
        .filter(|item| item.extension.is_none_or(|id| enabled.contains(&id)))
        .collect()
}

/// The sidebar's pages, in [`NAVIGATION`]'s order. 휴지통 belongs to the
/// source extensions and stays reachable while it still holds notices.
pub(crate) fn primary(enabled: &[&str], trashed: u64) -> Vec<&'static Item<Page>> {
    let sources_on = crate::sidebar::SOURCE_EXTENSIONS
        .iter()
        .any(|(id, _)| enabled.contains(id));
    let mut items = contributed(&NAVIGATION, enabled);
    items.retain(|item| item.id != Page::Trash || sources_on || trashed > 0);
    items
}

pub(crate) fn panes(enabled: &[&str]) -> Vec<&'static Item<Pane>> {
    contributed(&SETTINGS_PANES, enabled)
}

/// Whether `page` is still reachable, for leaving a page whose extension
/// was just turned off.
pub(crate) fn shown(page: Page, enabled: &[&str], trashed: u64) -> bool {
    match page {
        Page::Settings(pane) => panes(enabled).iter().any(|item| item.id == pane),
        Page::Search => SEARCH.extension.is_none_or(|id| enabled.contains(&id)),
        page => primary(enabled, trashed).iter().any(|item| item.id == page),
    }
}

/// Where a board, course or date shown on a page links to (#587). Pages
/// emit it, and the window opens it only while
/// [`crate::sidebar::link_target`] finds a reachable target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Link {
    /// 받은 소식 filtered to one board, by its source ID.
    Board(String),
    /// 받은 소식 filtered to one Cybercampus course, by its name.
    Course(String),
    /// The calendar on one day (`YYYY-MM-DD`).
    Day(String),
}

/// Where a clicked notification leads (#345). The page opens now, and the
/// notice, day or room waits for the page that shows it (#346–#349).
#[derive(Clone, Debug)]
pub(crate) enum Route {
    /// One notice, opened in 받은 소식.
    Notice(NotificationActivation),
    /// A digest of several notices: 받은 소식, with 읽지 않은 공지만 on.
    Digest,
    /// A todo reminder: the todo's day.
    Day(String),
    /// A seat alert: the room, which core already saved as the one shown,
    /// so the page reads it from core.
    Room(
        #[cfg_attr(
            not(test),
            expect(dead_code, reason = "the 열람실 page reads the room from core")
        )]
        String,
    ),
    /// A new-mail notification: the 메일 page.
    Mail,
}

impl Route {
    /// The route of a click event; `None` for other events and for a day or
    /// room that is not one.
    pub(crate) fn of(event: &Event) -> Option<Self> {
        match event {
            Event::NoticeClicked(activation) if activation.event_ids.len() > 1 => {
                Some(Self::Digest)
            }
            Event::NoticeClicked(activation) => Some(Self::Notice(activation.clone())),
            Event::ReminderClicked(day) if is_day(day) => Some(Self::Day(day.clone())),
            Event::StudiumClicked(room) if ROOMS.iter().any(|known| known.id == room) => {
                Some(Self::Room(room.clone()))
            }
            Event::MailClicked => Some(Self::Mail),
            _ => None,
        }
    }

    pub(crate) fn page(&self) -> Page {
        match self {
            Self::Notice(_) => Page::Inbox,
            Self::Digest => Page::Inbox,
            Self::Day(_) => Page::Calendar,
            Self::Room(_) => Page::Studium,
            Self::Mail => Page::Mail,
        }
    }

    /// The page to open, if its extension is still on (core shows the
    /// window either way).
    pub(crate) fn arrive(&self, enabled: &[&str], trashed: u64) -> Option<Page> {
        let page = self.page();
        shown(page, enabled, trashed).then_some(page)
    }
}

/// What the window does with a click now.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Arrival {
    Now,
    /// Kept in [`Deferred`] and routed later.
    Keep,
    Drop,
}

/// Before the snapshot loads every click waits for it. While the setup
/// flow shows, a reminder or seat click waits for it to end, and so does a
/// notice, which opens in the reader once the flow ends and 오늘 shows. A
/// digest's page change is undone by that move to 오늘, so it is dropped.
pub(crate) fn arrival(route: &Route, loaded: bool, setup: bool) -> Arrival {
    match (loaded, setup, route) {
        (false, ..) => Arrival::Keep,
        (true, true, Route::Digest) => Arrival::Drop,
        (true, true, _) => Arrival::Keep,
        (true, false, _) => Arrival::Now,
    }
}

/// The clicks kept by [`arrival`]: the last of each kind (a notice or
/// digest, a new-mail notification, a seat alert, a reminder), routed in
/// that order, the order in which the window handles them after loading and
/// after the setup flow, so a reminder or seat page wins over the others.
#[derive(Default)]
pub(crate) struct Deferred {
    notice: Option<Route>,
    mail: Option<Route>,
    room: Option<Route>,
    day: Option<Route>,
}

impl Deferred {
    pub(crate) fn keep(&mut self, route: Route) {
        let slot = match route {
            Route::Notice(_) | Route::Digest => &mut self.notice,
            Route::Mail => &mut self.mail,
            Route::Room(_) => &mut self.room,
            Route::Day(_) => &mut self.day,
        };
        *slot = Some(route);
    }

    pub(crate) fn take(&mut self) -> Vec<Route> {
        [
            self.notice.take(),
            self.mail.take(),
            self.room.take(),
            self.day.take(),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// The clicks kept while the setup flow showed, once it has ended on
    /// 오늘, each once: a notice opens in the reader over 오늘, then a seat
    /// alert or reminder opens its page. A digest is never kept then.
    pub(crate) fn after_setup(&mut self) -> Vec<Replay> {
        self.take()
            .into_iter()
            .filter_map(|route| match route {
                Route::Notice(_) => Some(Replay::Reader(route)),
                Route::Digest => None,
                route => Some(Replay::Page(route)),
            })
            .collect()
    }
}

/// What a click kept during the setup flow does when it ends.
#[derive(Debug)]
pub(crate) enum Replay {
    /// A notice, opened in the reader over 오늘.
    Reader(Route),
    /// A seat alert or reminder, routed as usual to its page.
    Page(Route),
}

/// Tracks routed notice clicks by event and attempt. The same click can
/// arrive as an event and as a snapshot's one-shot copy long after it was
/// routed. Open its notice once per attempt.
#[derive(Default)]
pub(crate) struct RoutedClicks(HashSet<(i64, u32)>);

impl RoutedClicks {
    /// Records the click; `false` when it was routed before.
    pub(crate) fn first(&mut self, activation: &NotificationActivation) -> bool {
        self.0
            .insert((activation.event_id, activation.attempt_count))
    }

    /// Whether `event` should route: any click but a notice click routed
    /// before, which it records.
    pub(crate) fn fresh(&mut self, event: &Event) -> bool {
        match event {
            Event::NoticeClicked(activation) => self.first(activation),
            _ => true,
        }
    }
}

/// A reminder's day: `YYYY-MM-DD`.
pub(crate) fn is_day(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        })
}

/// A page's name: its sidebar entry's label, or the settings pane's (the
/// settings page has no page heading of its own, only the pane's title).
pub(crate) fn heading(page: Page) -> &'static str {
    match page {
        Page::Settings(pane) => SETTINGS_PANES
            .iter()
            .find(|item| item.id == pane)
            .map_or("", |item| item.label),
        page => NAVIGATION
            .iter()
            .chain([&SEARCH])
            .find(|item| item.id == page)
            .map_or("", |item| item.label),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages(enabled: &[&str], trashed: u64) -> Vec<Page> {
        primary(enabled, trashed)
            .iter()
            .map(|item| item.id)
            .collect()
    }

    fn pane_ids(enabled: &[&str]) -> Vec<Pane> {
        panes(enabled).iter().map(|item| item.id).collect()
    }

    #[test]
    fn all_off_is_the_core_shell() {
        assert_eq!(pages(&[], 0), [Page::Today]);
        assert_eq!(pages(&[], 3), [Page::Today, Page::Trash]);
        assert_eq!(pane_ids(&[]), [Pane::Extensions, Pane::General, Pane::Data]);
    }

    #[test]
    fn each_extension_adds_its_own_items() {
        let cases: [(&str, &[Page], &[Pane]); 14] = [
            (
                "sogang_notices",
                &[Page::Inbox, Page::Trash],
                &[Pane::Boards],
            ),
            (
                "cybercampus",
                &[Page::Tasks, Page::Trash],
                &[Pane::Cybercampus],
            ),
            ("email", &[Page::Mail], &[Pane::Mail]),
            // A field at the top of the sidebar, not a page entry.
            ("search", &[], &[]),
            ("saved", &[Page::Bookmark], &[]),
            ("recommendations", &[], &[Pane::Personalization]),
            ("week", &[], &[]),
            ("calendar", &[Page::Calendar], &[]),
            ("dday", &[Page::Dday], &[]),
            ("ai", &[Page::Opportunities], &[Pane::Ai]),
            ("proactive", &[], &[Pane::Notifications]),
            ("studium", &[Page::Studium], &[Pane::Studium]),
            ("meals", &[Page::Meals], &[]),
            // Answers `rhythm cli`; its pane shows the command.
            ("cli", &[], &[Pane::Agent]),
        ];
        for (id, added_pages, added_panes) in cases {
            let mut want: Vec<Page> = vec![Page::Today];
            want.extend_from_slice(added_pages);
            assert_eq!(pages(&[id], 0), want, "{id}");
            let mut want = vec![Pane::Extensions, Pane::General];
            want.extend_from_slice(added_panes);
            want.push(Pane::Data);
            assert_eq!(pane_ids(&[id]), want, "{id}");
        }
        // The cases cover exactly core's built-in extensions.
        let mut tested: Vec<&str> = cases.iter().map(|(id, ..)| *id).collect();
        let mut built_in: Vec<&str> = rhythm_core::extensions::BUILT_IN
            .iter()
            .map(|extension| extension.id)
            .collect();
        tested.sort_unstable();
        built_in.sort_unstable();
        assert_eq!(tested, built_in);
    }

    #[test]
    fn every_page_is_in_three_spacing_groups_then_the_bottom_block() {
        let all: Vec<&str> = rhythm_core::extensions::BUILT_IN
            .iter()
            .map(|extension| extension.id)
            .collect();
        let order: Vec<(Page, Place)> = primary(&all, 0)
            .iter()
            .map(|item| (item.id, place(item.id)))
            .collect();
        assert_eq!(
            order,
            [
                (Page::Today, Place::Group(0)),
                (Page::Inbox, Place::Group(0)),
                (Page::Opportunities, Place::Group(0)),
                (Page::Bookmark, Place::Group(0)),
                (Page::Tasks, Place::Group(1)),
                (Page::Calendar, Place::Group(1)),
                (Page::Dday, Place::Group(1)),
                (Page::Mail, Place::Group(2)),
                (Page::Studium, Place::Group(2)),
                (Page::Meals, Place::Group(2)),
                (Page::Trash, Place::Bottom),
            ]
        );
        // 검색 is reachable while its extension is on, without an entry.
        assert!(!order.iter().any(|(page, _)| *page == Page::Search));
        assert!(shown(Page::Search, &["search"], 0));
        assert!(!shown(Page::Search, &[], 0));
        assert_eq!(heading(Page::Search), "검색");
    }

    #[test]
    fn a_page_disappears_with_its_extension() {
        assert!(shown(Page::Meals, &["meals"], 0));
        assert!(!shown(Page::Meals, &[], 0));
        assert!(shown(Page::Trash, &[], 1));
        assert!(!shown(Page::Settings(Pane::Ai), &[], 0));
        assert!(shown(Page::Settings(Pane::Data), &[], 0));
    }

    #[test]
    fn headings_follow_the_page() {
        assert_eq!(heading(Page::Opportunities), "기회");
        assert_eq!(heading(Page::Settings(Pane::Ai)), "AI 분류");
    }

    fn activation(event_ids: Vec<i64>) -> NotificationActivation {
        NotificationActivation {
            event_id: event_ids[0],
            document_id: 7,
            revision_id: 9,
            attempt_count: 1,
            event_attempts: event_ids.iter().map(|id| (*id, 1)).collect(),
            event_ids,
        }
    }

    #[test]
    fn each_click_routes_to_its_page() {
        let notice = Route::of(&Event::NoticeClicked(activation(vec![3]))).unwrap();
        assert!(matches!(&notice, Route::Notice(a) if a.document_id == 7));
        assert_eq!(notice.page(), Page::Inbox);
        let digest = Route::of(&Event::NoticeClicked(activation(vec![3, 4]))).unwrap();
        assert!(matches!(digest, Route::Digest));
        assert_eq!(digest.page(), Page::Inbox);
        let day = Route::of(&Event::ReminderClicked("2026-12-03".into())).unwrap();
        assert!(matches!(&day, Route::Day(d) if d == "2026-12-03"));
        assert_eq!(day.page(), Page::Calendar);
        let room = Route::of(&Event::StudiumClicked("19".into())).unwrap();
        assert!(matches!(&room, Route::Room(r) if r == "19"));
        assert_eq!(room.page(), Page::Studium);
        let mail = Route::of(&Event::MailClicked).unwrap();
        assert!(matches!(mail, Route::Mail));
        assert_eq!(mail.page(), Page::Mail);
    }

    #[test]
    fn malformed_targets_and_other_events_do_not_route() {
        for day in ["2026-1-03", "2026/12/03", "2026-12-031", "abcd-ef-gh", ""] {
            assert!(
                Route::of(&Event::ReminderClicked(day.into())).is_none(),
                "{day}"
            );
        }
        assert!(Route::of(&Event::StudiumClicked("1".into())).is_none());
        assert!(Route::of(&Event::ThemeChanged("dark".into())).is_none());
    }

    #[test]
    fn a_notice_click_routes_only_once_per_attempt() {
        let mut routed = RoutedClicks::default();
        let click = activation(vec![3]);
        assert!(routed.fresh(&Event::NoticeClicked(click.clone())));
        // The same click again, as the event or a snapshot's copy.
        assert!(!routed.fresh(&Event::NoticeClicked(click.clone())));
        assert!(!routed.first(&click));
        // A later attempt of the same event is a new click.
        let retried = NotificationActivation {
            attempt_count: 2,
            ..click.clone()
        };
        assert!(routed.first(&retried));
        // So is another event, and a digest is tracked the same way.
        assert!(routed.fresh(&Event::NoticeClicked(activation(vec![4, 5]))));
        assert!(!routed.fresh(&Event::NoticeClicked(activation(vec![4, 5]))));
        // Reminder and seat clicks are not deduplicated here.
        let day = Event::ReminderClicked("2026-12-03".into());
        assert!(routed.fresh(&day));
        assert!(routed.fresh(&day));
    }

    #[test]
    fn clicks_wait_for_the_snapshot_and_the_setup_flow() {
        let notice = Route::Notice(activation(vec![3]));
        let day = Route::Day("2026-12-03".into());
        let room = Route::Room("19".into());
        for route in [&notice, &Route::Digest, &day, &room, &Route::Mail] {
            assert_eq!(arrival(route, false, false), Arrival::Keep);
            assert_eq!(arrival(route, false, true), Arrival::Keep);
            assert_eq!(arrival(route, true, false), Arrival::Now);
        }
        assert_eq!(arrival(&notice, true, true), Arrival::Keep);
        assert_eq!(arrival(&day, true, true), Arrival::Keep);
        assert_eq!(arrival(&room, true, true), Arrival::Keep);
        assert_eq!(arrival(&Route::Mail, true, true), Arrival::Keep);
        assert_eq!(arrival(&Route::Digest, true, true), Arrival::Drop);
    }

    #[test]
    fn kept_clicks_replay_once_the_last_of_each_kind_in_order() {
        let mut deferred = Deferred::default();
        deferred.keep(Route::Day("2026-12-03".into()));
        deferred.keep(Route::Day("2026-12-04".into()));
        deferred.keep(Route::Room("19".into()));
        deferred.keep(Route::Mail);
        deferred.keep(Route::Mail);
        deferred.keep(Route::Digest);
        deferred.keep(Route::Notice(activation(vec![3])));
        let routes = deferred.take();
        assert_eq!(routes.len(), 4);
        assert!(matches!(&routes[0], Route::Notice(a) if a.event_id == 3));
        assert!(matches!(&routes[1], Route::Mail));
        assert!(matches!(&routes[2], Route::Room(r) if r == "19"));
        assert!(matches!(&routes[3], Route::Day(d) if d == "2026-12-04"));
        // Replayed once.
        assert!(deferred.take().is_empty());
    }

    #[test]
    fn clicks_kept_during_setup_replay_once_after_it() {
        let mut deferred = Deferred::default();
        let clicks = [
            Route::Notice(activation(vec![3])),
            // A digest after the notice is dropped and leaves the notice kept.
            Route::Digest,
            Route::Day("2026-12-03".into()),
            Route::Room("19".into()),
        ];
        for route in clicks {
            match arrival(&route, true, true) {
                Arrival::Keep => deferred.keep(route),
                Arrival::Drop => assert!(matches!(route, Route::Digest)),
                Arrival::Now => panic!("a click routed while setup shows"),
            }
        }
        let replays = deferred.after_setup();
        assert_eq!(replays.len(), 3);
        assert!(matches!(&replays[0], Replay::Reader(Route::Notice(a)) if a.document_id == 7));
        assert!(
            matches!(&replays[1], Replay::Page(route @ Route::Room(r)) if r == "19" && route.page() == Page::Studium)
        );
        assert!(
            matches!(&replays[2], Replay::Page(route @ Route::Day(d)) if d == "2026-12-03" && route.page() == Page::Calendar)
        );
        // Each is replayed once.
        assert!(deferred.after_setup().is_empty());
    }

    #[test]
    fn a_click_opens_its_page_only_while_the_extension_is_on() {
        let day = Route::Day("2026-12-03".into());
        assert_eq!(day.arrive(&["calendar"], 0), Some(Page::Calendar));
        assert_eq!(day.arrive(&[], 0), None);
        let room = Route::Room("19".into());
        assert_eq!(room.arrive(&["studium"], 0), Some(Page::Studium));
        assert_eq!(room.arrive(&["calendar"], 0), None);
        assert_eq!(
            Route::Digest.arrive(&["sogang_notices"], 0),
            Some(Page::Inbox)
        );
        assert_eq!(Route::Digest.arrive(&["proactive"], 0), None);
        assert_eq!(Route::Digest.arrive(&[], 0), None);
        assert_eq!(Route::Mail.arrive(&["email"], 0), Some(Page::Mail));
        assert_eq!(Route::Mail.arrive(&["proactive"], 0), None);
        let notice = Route::Notice(activation(vec![3]));
        assert_eq!(notice.arrive(&["sogang_notices"], 0), Some(Page::Inbox));
        assert_eq!(notice.arrive(&["cybercampus"], 0), None);
    }
}
