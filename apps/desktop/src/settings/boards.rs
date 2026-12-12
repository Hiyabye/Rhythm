//! The board manager of the 게시판 and 사이버캠퍼스 panes (#351).
//! Each pane manages only the sources its
//! extension owns. Grouped public boards sit in group cards with a chip
//! picker; ungrouped boards are tiles under their organization; unsupported
//! ones are folded behind 미지원 게시판 n개. Each supported board has a
//! status popover. The Cybercampus pane adds the collect bar.
//!
//! A [`SourcesPane`] reads the sources, groups and job status when it is
//! made. While it holds Cybercampus it polls `App::archive().status()`
//! every second and reads the sources again while a job runs or when one
//! starts or ends. Subscribing and switching a group never start network
//! work; only 새로고침, 자료 모두 내려받기 and the popover's buttons start a
//! collect job, on their click. Feedback goes to the window's save notice
//! ([`BoardsEvent::Notice`]), and a changed subscription makes the window
//! read its sidebar again ([`BoardsEvent::Changed`]).

use super::{
    cybercampus::{LoginEvent, LoginForm, LoginMutation},
    interest_picker::Entering,
    widgets::{a11y_disabled, disclosure, error_line, footnote, group_title, popover, Hint},
};
use crate::a11y::RevealExt as _;
use crate::theme::text::Tabular as _;
use crate::{
    a11y::{self, Press as _},
    archive::organization_label,
    backend::Backend,
    clock::{self, ClockFormat},
    dialog, fonts,
    icon::{icon, Name},
    motion::{self, Enter, EnterExt as _, FlipExt as _},
    reader::archive_error,
    sidebar,
    theme::{self, radius, Palette},
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        input::{Input, InputEvent, InputState},
        spinner::Spinner,
        switch::Switch,
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::{
    archive::model::{
        FeedBoardHealth, SourceGroup, SourceInfo, SourceStatus, SyncMode, SyncStatus,
    },
    extensions::{CYBERCAMPUS, NOTICES},
};
use std::{
    collections::{HashMap, HashSet},
    f32::consts::FRAC_PI_4,
    sync::Arc,
    time::Duration,
};

const COLLECT_HINT: &str = "구독한 강좌의 공지와 과제·마감을 가져옵니다. 중단해도 받은 자료는 남고, 다시 누르면 이어서 가져옵니다. 자료 모두 내려받기는 남은 첨부 파일과 이미지를 한 번에 256 MB까지 받습니다.";
const LOADING: &str = "게시판 목록을 불러오는 중입니다…";
const FILTER_LABEL: &str = "게시판 찾기";
const FILTER_EMPTY: &str = "찾는 게시판이 없습니다.";
const CANCELLED: &str = "중단을 요청했습니다. 저장한 공지는 남습니다.";
const UNSUPPORTED_NOTE: &str = "아직 지원하지 않아 구독할 수 없는 게시판입니다.";
const NOT_RECEIVED: &str = "아직 이 게시판 소식을 받지 않았습니다.";
const SKIPPED_NOTE: &str = "원문을 읽지 못해 건너뛴 공지입니다.";
const ARCHIVED_SKIP: &str = "전에 보관한 내용은 읽을 수 있습니다.";
const FEED_ALERT: &str = "서버가 계속 가져오지 못하는 게시판";
const COLLECT_ALERT: &str = "최근 가져오기 오류";

const POLL: Duration = Duration::from_secs(1);

/// A board the app collects itself (Cybercampus); every other board comes
/// through the signed feed.
fn own(source: &SourceInfo) -> bool {
    sidebar::is_cybercampus(source)
}

/// Public boards arrive through the feed; the app collects only
/// Cybercampus, so only its pane has collect controls and job status.
fn collected(sources: &[&SourceInfo]) -> bool {
    sources.iter().any(|source| own(source))
}

/// The boards a job collects: supported and subscribed.
fn subscribed<'a>(sources: &[&'a SourceInfo]) -> Vec<&'a SourceInfo> {
    sources
        .iter()
        .copied()
        .filter(|source| source.subscribed && source.definition.supported)
        .collect()
}

/// One settings group with the boards of this extension placed in it, its
/// sub-groups and every board anywhere below it.
struct GroupNode<'a> {
    group: &'a SourceGroup,
    boards: Vec<&'a SourceInfo>,
    children: Vec<GroupNode<'a>>,
    total: Vec<&'a SourceInfo>,
}

impl GroupNode<'_> {
    /// The effective subscriptions below the group.
    fn on(&self) -> usize {
        self.total.iter().filter(|source| source.subscribed).count()
    }
}

/// Groups nest by `parent`; a group with no board of this extension
/// anywhere below it is left out.
fn nodes<'a>(
    groups: &'a [SourceGroup],
    sources: &[&'a SourceInfo],
    parent: Option<&str>,
) -> Vec<GroupNode<'a>> {
    groups
        .iter()
        .filter(|group| group.parent.as_deref() == parent)
        .map(|group| {
            let boards: Vec<&SourceInfo> = sources
                .iter()
                .copied()
                .filter(|source| source.definition.group.as_deref() == Some(group.id.as_str()))
                .collect();
            let children = nodes(groups, sources, Some(&group.id));
            let total = boards
                .iter()
                .copied()
                .chain(
                    children
                        .iter()
                        .flat_map(|child| child.total.iter().copied()),
                )
                .collect();
            GroupNode {
                group,
                boards,
                children,
                total,
            }
        })
        .filter(|node| !node.total.is_empty())
        .collect()
}

/// A category chip is open exactly while its group is on. An enabled group
/// starts open when a board below it is picked, so the profile's picks stay
/// in view; `open` keeps the person's own opening of an enabled group
/// without picks while the pane lives.
fn is_open(node: &GroupNode, open: &HashMap<String, bool>) -> bool {
    node.group.enabled
        && open
            .get(&node.group.id)
            .copied()
            .unwrap_or_else(|| node.total.iter().any(|source| source.selected))
}

enum ChipKind<'n, 'a> {
    Group(&'n GroupNode<'a>),
    Board(&'a SourceInfo),
}

/// One chip of a group card's picker, with the name of the group it sits
/// in (for its label) and its depth (for an open category's colour).
struct Chip<'n, 'a> {
    kind: ChipKind<'n, 'a>,
    parent: &'a str,
    depth: usize,
}

impl Chip<'_, '_> {
    fn key(&self) -> String {
        match self.kind {
            ChipKind::Group(node) => format!("g-{}", node.group.id),
            ChipKind::Board(source) => format!("b-{}", source.definition.id),
        }
    }
}

/// One flat sequence per top-level group: a category chip is followed,
/// while open, by its sub-categories and then its own boards, so opening
/// pushes the later chips along. Depth 1 is the categories under a card.
/// With `matches`, only the boards a filter found and the categories
/// holding them.
fn chips<'n, 'a>(
    node: &'n GroupNode<'a>,
    open: &HashMap<String, bool>,
    matches: Option<&HashSet<&str>>,
    depth: usize,
) -> Vec<Chip<'n, 'a>> {
    let mut items = Vec::new();
    for child in node
        .children
        .iter()
        .filter(|child| holds_match(child, matches))
    {
        items.push(Chip {
            kind: ChipKind::Group(child),
            parent: &node.group.name,
            depth,
        });
        if is_open(child, open) {
            items.extend(chips(child, open, matches, depth + 1));
        }
    }
    items.extend(
        node.boards
            .iter()
            .filter(|source| matched(source, matches))
            .map(|source| Chip {
                kind: ChipKind::Board(source),
                parent: &node.group.name,
                depth,
            }),
    );
    items
}

/// Text as the board filter compares it: without spaces and in lower case,
/// so "기계 공학" finds 기계공학과.
fn normalize(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The boards whose name, organization or any enclosing group's name
/// contains `needle` (already normalized).
fn matching<'a>(
    groups: &[SourceGroup],
    sources: &[&'a SourceInfo],
    needle: &str,
) -> HashSet<&'a str> {
    let hit = |text: &str| normalize(text).contains(needle);
    let find = |id: &str| groups.iter().find(|group| group.id == id);
    let group_hit = |id: Option<&String>| {
        let mut group = id.and_then(|id| find(id));
        while let Some(current) = group {
            if hit(&current.name) {
                return true;
            }
            group = current.parent.as_deref().and_then(find);
        }
        false
    };
    sources
        .iter()
        .filter(|source| {
            hit(&source.definition.name)
                || hit(organization_label(&source.definition.organization))
                || group_hit(source.definition.group.as_ref())
        })
        .map(|source| source.definition.id.as_str())
        .collect()
}

fn matched(source: &SourceInfo, matches: Option<&HashSet<&str>>) -> bool {
    matches.is_none_or(|matches| matches.contains(source.definition.id.as_str()))
}

fn holds_match(node: &GroupNode, matches: Option<&HashSet<&str>>) -> bool {
    node.total.iter().any(|source| matched(source, matches))
}

/// While a filter runs, every enabled category holding a match shows open,
/// as pressing it would open it without saving anything.
fn open_matches(tree: &[GroupNode], matches: &HashSet<&str>, open: &mut HashMap<String, bool>) {
    for node in tree {
        if node.group.enabled && holds_match(node, Some(matches)) {
            open.insert(node.group.id.clone(), true);
        }
        open_matches(&node.children, matches, open);
    }
}

/// What pressing a category chip does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Press {
    /// Opens an enabled group, with no save.
    Open,
    /// Switches the group; once that is saved the chip is open as `opening`.
    Switch { opening: bool },
}

fn press(node: &GroupNode, open: &HashMap<String, bool>) -> Press {
    let opening = !is_open(node, open);
    if opening && node.group.enabled {
        Press::Open
    } else {
        Press::Switch { opening }
    }
}

/// A group card's count.
fn group_count(node: &GroupNode) -> String {
    if node.group.enabled {
        format!("구독 {}/{}", node.on(), node.total.len())
    } else {
        format!("꺼짐 · 게시판 {}개", node.total.len())
    }
}

/// A category chip's name for screen readers.
fn category_label(node: &GroupNode) -> String {
    format!(
        "{}, 구독 {}/{}",
        node.group.name,
        node.on(),
        node.total.len()
    )
}

fn mode_label(mode: SyncMode) -> &'static str {
    match mode {
        SyncMode::Refresh => "새로고침 준비 중",
        SyncMode::Incremental => "새 소식 확인 중",
        SyncMode::Resource => "첨부 자료 내려받는 중",
        SyncMode::Skipped => "가져오지 못한 공지 다시 확인 중",
        SyncMode::Resources => "첨부 자료 모두 내려받는 중",
    }
}

/// The collect bar's line while a job runs.
fn running_label(status: &SyncStatus, sources: &[&SourceInfo]) -> String {
    let boards: Vec<_> = status
        .active
        .iter()
        .filter(|board| {
            sources
                .iter()
                .any(|source| source.definition.id == board.source_id)
        })
        .collect();
    if boards.len() > 1 {
        return format!("게시판 {}개를 동시에 가져오는 중", boards.len());
    }
    let board = boards.first();
    let mode = mode_label(
        board
            .map(|board| board.mode)
            .or(status.mode)
            .unwrap_or(SyncMode::Incremental),
    );
    let source = board.and_then(|board| {
        sources
            .iter()
            .find(|source| source.definition.id == board.source_id)
    });
    let mut parts = vec![mode.to_owned()];
    parts.extend(source.map(|source| source.definition.name.clone()));
    parts.extend(
        board
            .filter(|board| board.page > 0)
            .map(|board| format!("{}쪽", board.page)),
    );
    parts.join(" · ")
}

/// A feed board's health.
fn feed_label(feed: &FeedBoardHealth) -> String {
    let health = if feed.failing {
        format!("서버가 연속 {}회 가져오지 못함", feed.consecutive_failures)
    } else if feed.consecutive_failures > 0 {
        format!("정상 · 최근 {}회 실패", feed.consecutive_failures)
    } else {
        "정상".to_owned()
    };
    let history = if feed.history_complete {
        "공개된 이전 공지 모두 받음"
    } else {
        "서버가 이전 공지를 모으는 중"
    };
    format!("{health} · {history}")
}

/// How far a collected board's history reaches.
fn history_label(source: &SourceInfo) -> String {
    if source.history_complete {
        "공개된 이전 공지 모두 가져옴".to_owned()
    } else if source.last_attempt.is_none() {
        "아직 가져오지 않음".to_owned()
    } else {
        format!("이전 공지 {}쪽부터 이어받기", source.next_page)
    }
}

/// A board's sync state.
fn source_status(status: SourceStatus) -> &'static str {
    match status {
        SourceStatus::Idle => "대기",
        SourceStatus::Running => "수집 중",
        SourceStatus::Completed => "완료",
        SourceStatus::Failed => "오류",
        SourceStatus::Cancelled => "취소됨",
        SourceStatus::Interrupted => "중단됨 · 이어받기 가능",
        SourceStatus::Limited => "일부 가져옴 · 이어받기 가능",
    }
}

/// Whether the popover shows the 최근 시도 counts.
fn recent_attempt(source: &SourceInfo) -> bool {
    source.discovered > 0
        || source.archived > 0
        || source.failed > 0
        || source.status == SourceStatus::Running
}

/// The warning a board carries: a collected board's last error, or the
/// feed server failing on a public one.
fn alert(source: &SourceInfo) -> Option<&'static str> {
    if own(source) {
        source
            .last_error
            .as_deref()
            .is_some_and(|error| !error.is_empty())
            .then_some(COLLECT_ALERT)
    } else {
        source
            .feed
            .as_ref()
            .is_some_and(|feed| feed.failing)
            .then_some(FEED_ALERT)
    }
}

/// A subscription change's feedback; `running` is whether a job runs.
fn subscribe_feedback(source: &SourceInfo, subscribed: bool, running: bool) -> String {
    let name = &source.definition.name;
    match (own(source), subscribed, running) {
        (false, true, _) => format!("{name} 구독을 시작했습니다."),
        (false, false, _) => {
            format!("{name} 구독을 해제했습니다. 받은 공지는 남지만 추천과 알림에서 빠집니다.")
        }
        (true, false, _) => format!("{name} 구독을 해제했습니다. 보관한 공지는 남습니다."),
        (true, true, true) => {
            format!("{name} 구독을 시작했습니다. 지금 작업이 끝난 뒤 새로고침하면 가져옵니다.")
        }
        (true, true, false) => format!("{name} 구독을 시작했습니다. 새로고침하면 가져옵니다."),
    }
}

/// A group switch's feedback; only public boards have groups.
fn group_feedback(name: &str, on: bool) -> String {
    if on {
        format!("{name} 그룹을 켰습니다. 전에 고른 게시판을 다시 구독합니다.")
    } else {
        format!("{name} 그룹을 껐습니다. 받은 공지는 남지만 추천과 알림에서 빠집니다.")
    }
}

/// The boards outside any group, by organization in catalog order. "학사
/// 공지" repeats across organizations, so each stays under its own.
fn organizations<'a>(
    list: impl IntoIterator<Item = &'a SourceInfo>,
) -> Vec<(&'a str, Vec<&'a SourceInfo>)> {
    let mut map: Vec<(&str, Vec<&SourceInfo>)> = Vec::new();
    for source in list {
        let organization = source.definition.organization.as_str();
        match map.iter_mut().find(|(name, _)| *name == organization) {
            Some((_, members)) => members.push(source),
            None => map.push((organization, vec![source])),
        }
    }
    map
}

/// The ungrouped boards: supported ones by organization, then unsupported
/// ones by organization.
type Split<'a> = (
    Vec<(&'a str, Vec<&'a SourceInfo>)>,
    Vec<(&'a str, Vec<&'a SourceInfo>)>,
);

fn ungrouped<'a>(sources: &[&'a SourceInfo]) -> Split<'a> {
    let loose = || {
        sources
            .iter()
            .copied()
            .filter(|source| source.definition.group.is_none())
    };
    (
        organizations(loose().filter(|source| source.definition.supported)),
        organizations(loose().filter(|source| !source.definition.supported)),
    )
}

/// An open category's background, border and text, darker for broader
/// (`.chip.group.open[data-depth]`); the count's colour comes along.
struct Category {
    bg: Rgba,
    border: Rgba,
    text: Rgba,
    count: Rgba,
}

fn category_colors(depth: usize, palette: &Palette) -> Category {
    let white = rgb(0xffffff);
    match depth {
        // `--accent-fill` 55% over `#001433`.
        1 => Category {
            bg: theme::mix(palette.accent_fill, theme::CATEGORY_NAVY, 0.55),
            border: rgba(0x00000000),
            text: white,
            count: Rgba { a: 0.78, ..white },
        },
        // `--accent-fill` 40% over `--surface`.
        2 => Category {
            bg: theme::mix(palette.accent_fill, palette.surface, 0.4),
            border: palette.accent,
            text: palette.text,
            count: palette.text_2,
        },
        _ => Category {
            bg: palette.soft,
            border: palette.accent,
            text: palette.accent,
            count: palette.secondary,
        },
    }
}

/// Counts reads and changes, so a read that a newer read or a change
/// overtook is dropped.
#[derive(Default)]
struct Generation(u64);

impl Generation {
    /// A read or a change starts; a read keeps what this returns.
    fn next(&mut self) -> u64 {
        self.0 += 1;
        self.0
    }

    /// Whether the read that started at `request` may still be shown.
    fn fresh(&self, request: u64) -> bool {
        request == self.0
    }
}

/// What a status poll's result does.
#[derive(Debug, PartialEq, Eq)]
enum Polled {
    /// The read failed: its error shows, even while a change runs.
    Error(String),
    /// A change or the first read runs, which reads the status itself.
    Ignore,
    /// The status is taken; the sources are read again while a job runs
    /// or when one starts or ends.
    Adopt { refresh: bool },
}

fn polled(
    current: Option<&SyncStatus>,
    busy: bool,
    loading: bool,
    next: &Result<SyncStatus, String>,
) -> Polled {
    match next {
        Err(error) => Polled::Error(archive_error(error)),
        Ok(_) if busy || loading => Polled::Ignore,
        Ok(next) => {
            let changed = current.map(|status| status.running) != Some(next.running);
            Polled::Adopt {
                refresh: next.running || changed,
            }
        }
    }
}

/// The chips that fade in: only those inserted into a card
/// already shown. A card's chips appear at once the first time it shows,
/// when the pane opens or its group is switched on. Animate only items
/// added to an existing list.
#[derive(Default)]
struct CardChips(HashMap<String, Entering<String>>);

impl CardChips {
    /// Records the chips each enabled card shows now, by card id.
    fn update(&mut self, cards: Vec<(String, Vec<String>)>) {
        self.0
            .retain(|id, _| cards.iter().any(|(card, _)| card == id));
        for (card, keys) in cards {
            self.0.entry(card).or_default().update(keys);
        }
    }

    fn animates(&self, card: &str, key: &str) -> bool {
        self.0
            .get(card)
            .is_some_and(|entering| entering.animates(key))
    }
}

/// `filter: brightness(1.08)`, the hover of a lit tile or chip.
/// A hover layer radius that draws a full pill, as `rounded_full` does.
const ROUND: Pixels = px(999.);

fn brighten(color: Rgba) -> Rgba {
    let channel = |value: f32| (value * 1.08).min(1.);
    Rgba {
        r: channel(color.r),
        g: channel(color.g),
        b: channel(color.b),
        a: color.a,
    }
}

/// The group node with `id` anywhere in `tree`.
fn find<'t, 'a>(tree: &'t [GroupNode<'a>], id: &str) -> Option<&'t GroupNode<'a>> {
    tree.iter().find_map(|node| {
        if node.group.id == id {
            Some(node)
        } else {
            find(&node.children, id)
        }
    })
}

pub(crate) enum BoardsEvent {
    /// The window's save notice: a finished change, or `None` when a job
    /// starts (`feedback = ''`).
    Notice(Option<SharedString>),
    /// A subscription or group changed: the sidebar reads its boards again.
    Changed,
}

impl EventEmitter<BoardsEvent> for SourcesPane {}

/// What the render needs besides the pane: its colours, locks and clock.
#[derive(Clone, Copy)]
struct Look {
    palette: Palette,
    clock: ClockFormat,
    /// Subscriptions wait.
    switches_locked: bool,
    /// `locked`: starting a job waits too, also while one runs.
    locked: bool,
}

pub(crate) struct SourcesPane {
    extension: &'static str,
    enabled: bool,
    clock: ClockFormat,
    catalog: Arc<[SourceInfo]>,
    groups: Arc<[SourceGroup]>,
    status: Option<SyncStatus>,
    loading: bool,
    /// A change of this pane is running.
    busy: bool,
    error: Option<SharedString>,
    /// The person's own opening and closing of categories.
    open: HashMap<String, bool>,
    /// `open` plus the categories the filter opens, as last drawn; a
    /// category press reads it.
    shown_open: HashMap<String, bool>,
    /// 게시판 찾기, made on the first frame of the public boards' pane.
    filter: Option<(Entity<InputState>, Subscription)>,
    unsupported_open: bool,
    board_focus: a11y::Handles<String>,
    generation: Generation,
    entering: CardChips,
    login: Option<Entity<LoginForm>>,
    _login_mutation: Option<Subscription>,
    _poll: Task<()>,
}

impl SourcesPane {
    pub(crate) fn new(
        extension: &'static str,
        enabled: bool,
        clock: ClockFormat,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            extension,
            enabled,
            clock,
            catalog: Arc::default(),
            groups: Arc::default(),
            status: None,
            loading: true,
            busy: false,
            error: None,
            open: HashMap::new(),
            shown_open: HashMap::new(),
            filter: None,
            unsupported_open: false,
            board_focus: a11y::Handles::default(),
            generation: Generation::default(),
            entering: CardChips::default(),
            login: None,
            _login_mutation: (extension == CYBERCAMPUS)
                .then(|| cx.observe_global::<LoginMutation>(|_, cx| cx.notify())),
            // Ends when the pane is dropped, which drops the task.
            _poll: cx.spawn(async move |this, cx| Self::poll(this, cx).await),
        };
        this.refresh(true, cx).detach();
        this
    }

    pub(crate) fn set_context(
        &mut self,
        enabled: bool,
        clock: ClockFormat,
        cx: &mut Context<Self>,
    ) {
        if (self.enabled, self.clock) != (enabled, clock) {
            self.enabled = enabled;
            self.clock = clock;
            cx.notify();
        }
    }

    fn sources(&self) -> Vec<&SourceInfo> {
        self.catalog
            .iter()
            .filter(|source| source.extension.as_deref() == Some(self.extension))
            .collect()
    }

    fn switches_locked(&self) -> bool {
        !self.enabled || self.busy || self.loading
    }

    pub(super) fn locked(&self, cx: &App) -> bool {
        self.switches_locked()
            || self.status.as_ref().is_some_and(|status| status.running)
            || (self.extension == CYBERCAMPUS && LoginMutation::pending(cx))
    }

    /// Reads the sources, groups and job status; `show_loading` shows the
    /// loading line and clears the error.
    fn refresh(&mut self, show_loading: bool, cx: &mut Context<Self>) -> Task<()> {
        let request = self.generation.next();
        if show_loading {
            self.loading = true;
            self.error = None;
        }
        let task = cx.global::<Backend>().run(|app| async move {
            let archive = app.archive();
            Ok((
                archive.sources().await?,
                archive.source_groups().await?,
                archive.status().await?,
            ))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if !this.generation.fresh(request) {
                    return;
                }
                match result {
                    Ok((sources, groups, status)) => {
                        this.catalog = sources.into();
                        this.groups = groups.into();
                        this.status = Some(status);
                    }
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                this.loading = false;
                cx.notify();
            });
        })
    }

    /// Every second while the pane holds Cybercampus: the job status, and
    /// the sources again while a job runs or when it starts or ends. One
    /// step at a time, so a poll never overlaps the last.
    async fn poll(this: WeakEntity<Self>, cx: &mut AsyncApp) {
        loop {
            cx.background_executor().timer(POLL).await;
            let Ok(task) = this.update(cx, |this, cx| {
                let due = !this.busy && !this.loading && this.enabled && collected(&this.sources());
                due.then(|| {
                    cx.global::<Backend>()
                        .run(|app| async move { app.archive().status().await })
                })
            }) else {
                return;
            };
            let Some(task) = task else {
                continue;
            };
            let result = task.await;
            let Ok(refresh) = this.update(cx, |this, cx| this.polled(result, cx)) else {
                return;
            };
            if let Some(refresh) = refresh {
                refresh.await;
            }
        }
    }

    fn polled(
        &mut self,
        result: Result<SyncStatus, String>,
        cx: &mut Context<Self>,
    ) -> Option<Task<()>> {
        match polled(self.status.as_ref(), self.busy, self.loading, &result) {
            Polled::Error(error) => {
                self.error = Some(error.into());
                cx.notify();
                None
            }
            Polled::Ignore => None,
            Polled::Adopt { refresh } => {
                self.status = result.ok();
                refresh.then(|| {
                    cx.notify();
                    self.refresh(false, cx)
                })
            }
        }
    }

    /// Starts a subscription or group change; none may run.
    fn begin(&mut self, cx: &mut Context<Self>) -> bool {
        if self.switches_locked() {
            return false;
        }
        self.busy = true;
        self.generation.next();
        self.error = None;
        cx.notify();
        true
    }

    /// A board's switch or chip: its own pick, read at the click, flips.
    fn subscribe(&mut self, id: &str, cx: &mut Context<Self>) {
        let running = self.status.as_ref().is_some_and(|status| status.running);
        let Some((subscribed, feedback)) = self
            .catalog
            .iter()
            .find(|source| source.definition.id == id)
            .map(|source| {
                let subscribed = !source.selected;
                (subscribed, subscribe_feedback(source, subscribed, running))
            })
        else {
            return;
        };
        if !self.begin(cx) {
            return;
        }
        let id = id.to_owned();
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.archive().subscribe(&id, subscribed).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(next) => {
                        this.catalog = next.sources.into();
                        this.groups = next.groups.into();
                        cx.emit(BoardsEvent::Notice(Some(feedback.into())));
                        cx.emit(BoardsEvent::Changed);
                    }
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A group switch, or a category press that switches it: `opening`
    /// is what the chip becomes once the change is saved.
    fn set_group(&mut self, id: &str, opening: Option<bool>, cx: &mut Context<Self>) {
        let Some((on, feedback)) = self
            .groups
            .iter()
            .find(|group| group.id == id)
            .map(|group| (!group.enabled, group_feedback(&group.name, !group.enabled)))
        else {
            return;
        };
        if !self.begin(cx) {
            return;
        }
        let id = id.to_owned();
        let task = cx.global::<Backend>().run({
            let id = id.clone();
            move |app| async move { app.archive().set_group(&id, on).await }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(next) => {
                        this.catalog = next.sources.into();
                        this.groups = next.groups.into();
                        if let Some(opening) = opening {
                            this.open.insert(id, opening);
                        }
                        cx.emit(BoardsEvent::Notice(Some(feedback.into())));
                        cx.emit(BoardsEvent::Changed);
                    }
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A category chip's press, with the category's state read at the click.
    fn press_category(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.switches_locked() {
            return;
        }
        let sources = self.sources();
        let tree = nodes(&self.groups, &sources, None);
        let Some(press) = find(&tree, id).map(|node| press(node, &self.shown_open)) else {
            return;
        };
        match press {
            Press::Open => {
                self.open.insert(id.to_owned(), true);
                cx.notify();
            }
            Press::Switch { opening } => self.set_group(id, Some(opening), cx),
        }
    }

    /// 새로고침 or 자료 모두 내려받기: the subscribed boards at the click.
    fn start_subscribed(&mut self, mode: SyncMode, cx: &mut Context<Self>) {
        let ids = subscribed(&self.sources())
            .iter()
            .map(|source| source.definition.id.clone())
            .collect();
        self.start(mode, ids, cx);
    }

    /// Starts a collect job for `ids`, only from a button's click.
    fn start(&mut self, mode: SyncMode, ids: Vec<String>, cx: &mut Context<Self>) {
        if self.locked(cx) || ids.is_empty() {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.emit(BoardsEvent::Notice(None));
        cx.notify();
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.archive().start(Some(ids), mode).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let Ok(refresh) = this.update(cx, |this, cx| match result {
                Ok(status) => {
                    cx.emit(BoardsEvent::Notice(Some(status.message.clone().into())));
                    this.status = Some(status);
                    Some(this.refresh(false, cx))
                }
                Err(error) => {
                    this.error = Some(archive_error(&error).into());
                    None
                }
            }) else {
                return;
            };
            if let Some(refresh) = refresh {
                refresh.await;
            }
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                cx.notify();
            });
        })
        .detach();
    }

    /// 중단: asks the running job to stop.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let task = cx
            .global::<Backend>()
            .run(|app| async move { app.archive().cancel().await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(status) => {
                        this.status = Some(status);
                        cx.emit(BoardsEvent::Notice(Some(CANCELLED.into())));
                    }
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 원문 열기 of a skipped notice: core checks the link, the browser
    /// loads it.
    fn open_original(&mut self, url: &str, cx: &mut Context<Self>) {
        self.error = dialog::open_original(url, cx)
            .err()
            .map(|error| archive_error(&error).into());
        cx.notify();
    }

    /// The collect bar of the Cybercampus pane.
    fn collect_bar(&self, sources: &[&SourceInfo], look: Look, cx: &mut Context<Self>) -> Div {
        let palette = look.palette;
        let count = subscribed(sources).len();
        let none = count == 0;
        let running = self.status.as_ref().filter(|status| status.running);
        let line = match running {
            Some(status) => Some(running_label(status, sources)),
            None if !self.loading => Some(format!("구독 {count}개")),
            None => None,
        };
        div()
            .h_flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .mt(px(22.))
            .child(
                Button::new("collect-refresh")
                    .primary()
                    .small()
                    .label("새로고침")
                    .disabled(look.locked || none)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.start_subscribed(SyncMode::Refresh, cx)
                    })),
            )
            .child(
                Button::new("collect-resources")
                    .outline()
                    .small()
                    .label("자료 모두 내려받기")
                    .disabled(look.locked || none)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.start_subscribed(SyncMode::Resources, cx)
                    })),
            )
            .child(Hint::new("가져오기", COLLECT_HINT))
            .child(
                // `.collect-status`: named, not live (it counts pages while
                // a run goes on).
                div()
                    .id("collect-status")
                    .role(Role::Status)
                    .when_some(line.clone(), |status, line| status.aria_label(line))
                    .flex_1()
                    .min_w_0()
                    .h_flex()
                    .items_center()
                    .gap(px(6.))
                    .ml(px(6.))
                    .text_size(px(12.))
                    .text_color(palette.secondary)
                    .when(running.is_some(), |line| {
                        line.child(Spinner::new().xsmall())
                    })
                    .children(line),
            )
            .when(running.is_some(), |bar| {
                bar.child(
                    Button::new("collect-cancel")
                        .link()
                        .role(Role::Button)
                        .label("중단")
                        .accessibility_label("가져오기 중단")
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel(cx))),
                )
            })
    }

    /// A supported board's status button and its wide popover (the `info`
    /// snippet); `organization` names the board for screen readers, and
    /// `chip` puts the button inside a chip's pill instead of a tile's
    /// corner. On a subscribed board it is white.
    fn info(
        &self,
        catalog: &Arc<[SourceInfo]>,
        index: usize,
        organization: &str,
        chip: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let source = &catalog[index];
        if !source.definition.supported {
            return None;
        }
        let palette = look.palette;
        let lit = source.selected;
        let id = source.definition.id.clone();
        let pane = cx.entity().downgrade();
        let catalog = catalog.clone();
        let trigger = Button::new(SharedString::from(format!("board-info-{id}")))
            .ghost()
            .compact()
            .icon(icon(Name::Info).size(px(15.)))
            .accessibility_label(format!("{organization} {} 상태", source.definition.name))
            .size(px(if chip { 24. } else { 26. }))
            .rounded(if chip { px(12.) } else { radius::ROW })
            .text_color(if lit {
                Rgba {
                    a: 0.85,
                    ..palette.accent_text
                }
            } else {
                palette.muted
            });
        let popover = popover(SharedString::from(format!("board-{id}")), true, &palette)
            .trigger(trigger)
            .content(move |_, _, _| status_body(&catalog[index], look, &pane));
        Some(if chip {
            div().mr(px(5.)).child(popover).into_any_element()
        } else {
            div()
                .absolute()
                .top(px(6.))
                .right(px(6.))
                .child(popover)
                .into_any_element()
        })
    }

    /// An ungrouped board's tile (`.board-tile`): the switch, with its
    /// mark, name and state, and the status button.
    fn tile(
        &self,
        catalog: &Arc<[SourceInfo]>,
        index: usize,
        organization: &str,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = look.palette;
        let source = &catalog[index];
        let id = source.definition.id.clone();
        let on = source.selected;
        let supported = source.definition.supported;
        let disabled = look.switches_locked || !supported;
        let running = own(source)
            && self.status.as_ref().is_some_and(|status| {
                status.running && status.active.iter().any(|board| board.source_id == id)
            });
        let warning = alert(source);
        let state = if running {
            Some(Spinner::new().xsmall().into_any_element())
        } else {
            warning.map(|_| icon(Name::Warning).size(px(14.)).into_any_element())
        };
        let clicked = id.clone();
        let switch =
            div()
                .id(SharedString::from(format!("board-switch-{id}")))
                .role(Role::Switch)
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .aria_label(format!("{organization} {} 구독", source.definition.name))
                .when_some(warning, |switch, warning| switch.aria_description(warning))
                .w_full()
                .h_full()
                .min_h(px(if supported { 72. } else { 54. }))
                .v_flex()
                .items_start()
                .justify_between()
                .gap(px(12.))
                .px(px(12.))
                .py(px(11.))
                .border_1()
                .rounded(radius::CARD)
                .text_size(px(13.))
                .font_weight(fonts::weight(550))
                .map(|switch| {
                    if !supported {
                        switch
                            .border_dashed()
                            .border_color(palette.line_strong)
                            .text_color(palette.secondary)
                    } else if on {
                        switch
                            .bg(palette.accent_fill)
                            .border_color(palette.accent_fill)
                            .text_color(palette.accent_text)
                            .shadow(vec![BoxShadow {
                                color: Rgba {
                                    a: 0.28,
                                    ..theme::LIGHT.accent_fill
                                }
                                .into(),
                                offset: point(px(0.), px(3.)),
                                blur_radius: px(12.),
                                spread_radius: px(0.),
                                inset: false,
                            }])
                    } else {
                        switch
                            .bg(palette.surface)
                            .border_color(palette.line_strong)
                            .text_color(palette.text_2)
                    }
                })
                .when(disabled && supported, |switch| switch.opacity(0.72))
                .when(!disabled, |switch| {
                    switch
                        .tab_index(0)
                        .cursor_pointer()
                        .map(|switch| {
                            let lit = brighten(palette.accent_fill);
                            switch.relative().child(if on {
                                motion::hover_layer("hover", lit, radius::CARD).border(lit)
                            } else {
                                motion::hover_outline("hover", palette.secondary, radius::CARD)
                            })
                        })
                        .focus_visible(|switch| switch.border_color(palette.accent))
                        .on_press(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.subscribe(&clicked, cx)
                        }))
                })
                .when(supported, |switch| {
                    // `.board-mark`
                    switch.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(18.))
                            .border(px(1.5))
                            .rounded_full()
                            .map(|mark| {
                                if on {
                                    mark.border_color(palette.accent_text)
                                        .bg(palette.accent_text)
                                        .text_color(palette.accent_fill)
                                } else {
                                    mark.border_color(palette.line_strong)
                                }
                            })
                            .child(motion::settling(
                                "board-check",
                                icon(Name::Check).size(px(13.)),
                                on,
                            )),
                    )
                })
                .child(
                    div()
                        .pr(px(18.))
                        .line_height(relative(1.35))
                        .child(source.definition.name.clone()),
                )
                .children(state.map(|state| {
                    div()
                        .absolute()
                        .right(px(11.))
                        .bottom(px(10.))
                        .text_color(if on {
                            palette.accent_text
                        } else if running {
                            palette.text_2
                        } else {
                            palette.danger
                        })
                        .child(state)
                }));
        div()
            .id(SharedString::from(format!("board-tile-{id}")))
            .role(Role::ListItem)
            .relative()
            .flex_grow(1.)
            .flex_basis(px(148.))
            .min_w(px(148.))
            .child(a11y_disabled(switch, disabled))
            .children(self.info(catalog, index, organization, false, look, cx))
            .into_any_element()
    }

    /// A grid of tiles (`.board-grid`): CSS's `repeat(auto-fill,
    /// minmax(148px, 1fr))` as a wrapping row of growing 148 px tiles,
    /// with zero-height spacers so a short last row keeps the column width.
    fn grid(
        &self,
        catalog: &Arc<[SourceInfo]>,
        members: &[&SourceInfo],
        organization: &str,
        prefix: &str,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let tiles = members
            .iter()
            .map(|member| {
                let index = position(catalog, member);
                a11y::reveal(
                    member.definition.id.clone(),
                    self.tile(catalog, index, organization, look, cx),
                )
            })
            .collect::<Vec<_>>();
        div()
            .id(SharedString::from(format!("{prefix}-{organization}")))
            .role(Role::List)
            .aria_label(organization.to_owned())
            .h_flex()
            .flex_wrap()
            .items_stretch()
            .gap(px(8.))
            .children(tiles)
            .children((0..3).map(|_| {
                div()
                    .flex_grow(1.)
                    .flex_basis(px(148.))
                    .min_w(px(148.))
                    .h(px(0.))
                    .mb(px(-8.))
            }))
    }

    /// One chip of a group card.
    fn chip(
        &self,
        chip: &Chip,
        catalog: &Arc<[SourceInfo]>,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = look.palette;
        match chip.kind {
            ChipKind::Group(node) => {
                let expanded = is_open(node, &self.shown_open);
                let colors = expanded.then(|| category_colors(chip.depth.min(3), &palette));
                let id = node.group.id.clone();
                let locked = look.switches_locked;
                let button =
                    div()
                        .id(SharedString::from(format!("chip-g-{}", node.group.id)))
                        .tab_index(0)
                        .role(Role::Button)
                        .aria_expanded(expanded)
                        .aria_label(category_label(node))
                        .h_flex()
                        .items_center()
                        .gap(px(6.))
                        .min_h(px(34.))
                        .px(px(14.))
                        .py(px(6.))
                        .border_1()
                        .rounded_full()
                        .text_size(px(13.))
                        .font_weight(fonts::weight(550))
                        .map(|button| match &colors {
                            Some(colors) => button
                                .bg(colors.bg)
                                .border_color(colors.border)
                                .text_color(colors.text),
                            None => button
                                .bg(palette.surface)
                                .border_color(palette.line_strong)
                                .text_color(palette.text_2)
                                // Not while locked (`:not([aria-disabled])`); an
                                // open category keeps its depth colours.
                                .when(!locked, |button| {
                                    button.relative().child(motion::hover_outline(
                                        "hover",
                                        palette.secondary,
                                        ROUND,
                                    ))
                                }),
                        })
                        .focus_visible(|button| button.border_color(palette.accent))
                        // Stays focusable while a change saves (`aria-disabled`),
                        // so the pressed chip keeps focus; the press is ignored.
                        .when(!locked, |button| button.cursor_pointer())
                        .child(node.group.name.clone())
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(
                                    colors
                                        .as_ref()
                                        .map_or(palette.secondary, |colors| colors.count),
                                )
                                .tabular()
                                .child(format!("{}/{}", node.on(), node.total.len())),
                        )
                        .child(
                            icon(Name::Plus)
                                .size(px(13.))
                                .when(expanded, |plus| plus.rotate(radians(FRAC_PI_4))),
                        )
                        .on_press(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.press_category(&id, cx)
                        }));
                a11y_disabled(button, locked).into_any_element()
            }
            ChipKind::Board(source) => {
                let on = source.selected;
                let supported = source.definition.supported;
                let index = position(catalog, source);
                let warning = alert(source);
                let clicked = source.definition.id.clone();
                let locked = look.switches_locked;
                let toggle = div()
                    .id(SharedString::from(format!(
                        "chip-b-{}",
                        source.definition.id
                    )))
                    .test_support()
                    .role(Role::Button)
                    .aria_toggled(if on { Toggled::True } else { Toggled::False })
                    .aria_label(format!("{} {} 구독", chip.parent, source.definition.name))
                    .when_some(warning, |toggle, warning| toggle.aria_description(warning))
                    .h_flex()
                    .items_center()
                    .gap(px(6.))
                    .min_h(px(32.))
                    .py(px(6.))
                    .pl(px(12.))
                    .pr(px(if supported { 2. } else { 14. }))
                    .rounded_full()
                    // Both states carry a same-size icon, so a toggle never
                    // changes the chip's width.
                    .child(
                        motion::settling(
                            "chip-check",
                            icon(Name::Check).size(px(13.)),
                            source.subscribed,
                        )
                        .off(icon(Name::Plus).size(px(13.))),
                    )
                    .child(source.definition.name.clone())
                    .when(warning.is_some(), |toggle| {
                        toggle.child(icon(Name::Warning).size(px(13.)))
                    })
                    .when(supported, |toggle| {
                        toggle
                            .track_focus(&self.board_focus.get(source.definition.id.clone(), cx))
                            .focus_visible(|toggle| a11y::focus_ring(toggle, palette.accent))
                            .when(!locked, |toggle| toggle.cursor_pointer())
                            .on_press(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.subscribe(&clicked, cx)
                            }))
                    });
                // One pill: the toggle and, at its right edge, the status
                // button (a button cannot hold another).
                div()
                    .id(SharedString::from(format!(
                        "chip-pill-{}",
                        source.definition.id
                    )))
                    .h_flex()
                    .items_center()
                    .border_1()
                    .rounded_full()
                    .text_size(px(13.))
                    .font_weight(fonts::weight(550))
                    .map(|pill| {
                        if on {
                            pill.bg(palette.accent_fill)
                                .border_color(palette.accent_fill)
                                .text_color(palette.accent_text)
                                .relative()
                                .child(
                                    motion::hover_layer(
                                        "hover",
                                        brighten(palette.accent_fill),
                                        ROUND,
                                    )
                                    .border(brighten(palette.accent_fill)),
                                )
                        } else {
                            pill.bg(palette.surface)
                                .border_color(palette.line_strong)
                                .text_color(palette.text_2)
                                .when(supported && !locked, |pill| {
                                    pill.relative().child(motion::hover_outline(
                                        "hover",
                                        palette.secondary,
                                        ROUND,
                                    ))
                                })
                        }
                    })
                    .when(!supported, |pill| pill.opacity(0.6))
                    // `disabled` while unsupported, `aria-disabled` while a
                    // change saves: both are announced as disabled.
                    .child(a11y_disabled(toggle, !supported || locked))
                    .children(self.info(catalog, index, chip.parent, true, look, cx))
                    .into_any_element()
            }
        }
    }

    /// A top-level group's card (`.board-group`): its head with the count
    /// and switch, then, while it is on, its chips.
    fn group_card(
        &self,
        node: &GroupNode,
        catalog: &Arc<[SourceInfo]>,
        matches: Option<&HashSet<&str>>,
        first: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = look.palette;
        let id = node.group.id.clone();
        let enabled = node.group.enabled;
        let items: Vec<AnyElement> = if enabled {
            chips(node, &self.shown_open, matches, 1)
                .iter()
                .map(|chip| {
                    let key = chip.key();
                    let element = self.chip(chip, catalog, look, cx);
                    let item = div()
                        .id(SharedString::from(format!("chip-item-{key}")))
                        .role(Role::ListItem)
                        .flex()
                        .items_center()
                        .child(a11y::reveal("chip-unit", element));
                    let item = if self.entering.animates(&node.group.id, &key) {
                        // `pop`: GPUI has no element scale, so it only
                        // fades.
                        item.enter(
                            SharedString::from(format!("chip-pop-{key}")),
                            Enter::fade(motion::POP),
                        )
                        .into_any_element()
                    } else {
                        item.into_any_element()
                    };
                    item.flip(SharedString::from(format!("chip-flip-{key}")))
                        .into_any_element()
                })
                .collect()
        } else {
            Vec::new()
        };
        div()
            .id(SharedString::from(format!("board-group-{}", node.group.id)))
            .role(Role::Group)
            .aria_label(node.group.name.clone())
            .v_flex()
            .gap(px(10.))
            .when(!first, |card| card.mt(px(10.)))
            .p(px(12.))
            .border_1()
            .border_color(palette.line)
            .rounded(px(12.))
            .bg(palette.surface)
            .child(a11y::reveal(
                "board-group-head-unit",
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(10.))
                    .min_w_0()
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "board-group-name-{}",
                                node.group.id
                            )))
                            .role(Role::Heading)
                            .aria_level(3)
                            .aria_label(node.group.name.clone())
                            .min_w_0()
                            .text_size(px(15.))
                            .font_weight(fonts::weight(650))
                            .text_color(if enabled {
                                palette.text
                            } else {
                                palette.secondary
                            })
                            .child(node.group.name.clone()),
                    )
                    .child(
                        a11y::label(
                            SharedString::from(format!("board-group-count-{}", node.group.id)),
                            group_count(node),
                        )
                        .ml_auto()
                        .text_size(px(12.))
                        .text_color(palette.secondary)
                        .whitespace_nowrap(),
                    )
                    .child(
                        Switch::new(SharedString::from(format!(
                            "board-group-switch-{}",
                            node.group.id
                        )))
                        .checked(enabled)
                        .disabled(look.switches_locked)
                        .accessibility_label(format!("{} 전체", node.group.name))
                        .on_click(
                            cx.listener(move |this, _: &bool, _, cx| this.set_group(&id, None, cx)),
                        ),
                    ),
            ))
            .when(enabled, |card| {
                // An opened category's chips arrive after it and the chips
                // after them move aside, and back when it closes.
                card.child(motion::flip_list(
                    SharedString::from(format!("board-chips-flip-{}", node.group.id)),
                    div()
                        .id(SharedString::from(format!("board-chips-{}", node.group.id)))
                        .role(Role::List)
                        .aria_label(format!("{} 게시판 고르기", node.group.name))
                        .h_flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .children(items),
                ))
            })
            .into_any_element()
    }
}

/// Where a board sits in the catalog, which the popover reads by index.
fn position(catalog: &[SourceInfo], source: &SourceInfo) -> usize {
    catalog
        .iter()
        .position(|item| std::ptr::eq(item, source))
        .expect("a board of this catalog")
}

/// The status popover's body.
fn status_body(source: &SourceInfo, look: Look, pane: &WeakEntity<SourcesPane>) -> Div {
    let palette = look.palette;
    let date = |value: &Option<String>| clock::archive_date(value.as_deref(), Some(look.clock));
    // Every line is a named node, so VoiceOver reads the popover.
    let body = div().v_flex().child(
        // `.popover-title`
        a11y::heading("status-title", 3, source.definition.name.clone())
            .mb(px(4.))
            .text_size(px(13.))
            .font_weight(fonts::weight(650))
            .text_color(palette.text),
    );
    let body = if !own(source) {
        match &source.feed {
            Some(feed) => body
                .child(a11y::text_node(div(), feed_label(feed)))
                .child(facts(
                    vec![("서버 마지막 수집", date(&feed.last_success_at))],
                    &palette,
                )),
            None => body.child(a11y::text_node(div(), NOT_RECEIVED)),
        }
    } else {
        let mut rows = vec![
            ("마지막 시도", date(&source.last_attempt)),
            ("마지막 성공", date(&source.last_success)),
        ];
        if recent_attempt(source) {
            rows.push((
                "최근 시도",
                format!(
                    "발견 {} · 보관 {} · 실패 {}",
                    source.discovered, source.archived, source.failed
                ),
            ));
        }
        body.child(a11y::text_node(
            div(),
            format!(
                "{} · {}",
                source_status(source.status),
                history_label(source)
            ),
        ))
        .child(facts(rows, &palette))
        .when_some(
            source.last_error.clone().filter(|error| !error.is_empty()),
            |body, error| {
                body.child(a11y::text_node(
                    div()
                        .py(px(10.))
                        .line_height(relative(1.8))
                        .text_color(palette.danger),
                    archive_error(&error),
                ))
            },
        )
        .when(source.skipped_count > 0, |body| {
            skipped(body, source, look, pane)
        })
        .when(source.subscribed, |body| {
            let id = source.definition.id.clone();
            let start = |mode: SyncMode| {
                let pane = pane.clone();
                let id = id.clone();
                move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                    let _ = pane.update(cx, |this, cx| this.start(mode, vec![id.clone()], cx));
                }
            };
            body.child(
                // `.popover-actions`
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .mt(px(10.))
                    .child(
                        Button::new(SharedString::from(format!("board-refresh-{id}")))
                            .outline()
                            .small()
                            .label("새로고침")
                            .disabled(look.locked)
                            .on_click(start(SyncMode::Refresh)),
                    )
                    .when(source.skipped_count > 0, |actions| {
                        actions.child(
                            Button::new(SharedString::from(format!("board-skipped-{id}")))
                                .outline()
                                .small()
                                .label("가져오지 못한 공지 다시 시도")
                                .disabled(look.locked)
                                .on_click(start(SyncMode::Skipped)),
                        )
                    }),
            )
        })
    };
    body.child(
        // `.popover-code`
        div()
            .mt(px(6.))
            .px(px(8.))
            .py(px(6.))
            .rounded(radius::ROW)
            .bg(palette.pane)
            .font_family(fonts::MONO)
            .text_size(px(11.))
            .text_color(palette.secondary)
            .child(source.definition.url.clone()),
    )
}

/// `.popover-facts`: each term with its value at the right.
fn facts(rows: Vec<(&'static str, String)>, palette: &Palette) -> Div {
    div()
        .v_flex()
        .gap(px(2.))
        .mt(px(8.))
        .children(rows.into_iter().map(|(term, value)| {
            div()
                .id(term)
                .role(Role::Label)
                .aria_value(format!("{term} {value}"))
                .h_flex()
                .justify_between()
                .gap(px(12.))
                .child(div().text_color(palette.secondary).child(term))
                .child(div().tabular().child(value))
        }))
}

/// The skipped notices of a collected board: at most what core returns,
/// each with 원문 열기.
fn skipped(body: Div, source: &SourceInfo, look: Look, pane: &WeakEntity<SourcesPane>) -> Div {
    let palette = look.palette;
    let shown = source.skipped.len();
    body.child(
        // `.popover-subtitle`
        a11y::heading(
            "skipped-title",
            4,
            format!("가져오지 못한 공지 {}건", source.skipped_count),
        )
        .mt(px(10.))
        .font_weight(fonts::weight(650))
        .text_color(palette.text),
    )
    .child(a11y::text_node(div(), SKIPPED_NOTE))
    .child(
        // `.skipped-list`
        div()
            .id(SharedString::from(format!(
                "skipped-{}",
                source.definition.id
            )))
            .role(Role::List)
            .v_flex()
            .gap(px(4.))
            .mt(px(6.))
            .children(source.skipped.iter().enumerate().map(|(index, item)| {
                let url = item.url.clone();
                let pane = pane.clone();
                div()
                    .id(("skipped-item", index))
                    .role(Role::ListItem)
                    .aria_label(format!(
                        "공지 {} · {}",
                        item.external_id,
                        if item.archived {
                            ARCHIVED_SKIP.to_owned()
                        } else {
                            archive_error(&item.reason)
                        }
                    ))
                    .v_flex()
                    .gap(px(1.))
                    .child(
                        div().h_flex().child(
                            Button::new(("skipped-open", index))
                                .link()
                                .label(format!("공지 {} 원문 열기", item.external_id))
                                .child(icon(Name::External).size(px(14.)))
                                .on_click(move |_, _, cx| {
                                    let _ =
                                        pane.update(cx, |this, cx| this.open_original(&url, cx));
                                }),
                        ),
                    )
                    .child(div().text_color(palette.secondary).child(if item.archived {
                        ARCHIVED_SKIP.to_owned()
                    } else {
                        archive_error(&item.reason)
                    }))
            })),
    )
    .when(source.skipped_count > shown as u64, |body| {
        body.child(
            // `.footnote`
            a11y::text_node(
                div()
                    .mt(px(12.))
                    .text_size(px(11.5))
                    .line_height(relative(1.7))
                    .text_color(palette.muted),
                format!("최근 {shown}건만 표시합니다."),
            ),
        )
    })
}

impl Render for SourcesPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.board_focus.prune(window);
        let palette = *theme::palette(cx);
        let look = Look {
            palette,
            clock: self.clock,
            switches_locked: self.switches_locked(),
            locked: self.locked(cx),
        };
        let catalog = self.catalog.clone();
        let groups = self.groups.clone();
        let sources: Vec<&SourceInfo> = catalog
            .iter()
            .filter(|source| source.extension.as_deref() == Some(self.extension))
            .collect();
        let tree = nodes(&groups, &sources, None);
        let filter = (self.extension == NOTICES && !sources.is_empty()).then(|| {
            self.filter
                .get_or_insert_with(|| {
                    let state = cx
                        .new(|cx| InputState::new(window, cx).placeholder("게시판이나 학과 이름"));
                    let changed = cx.subscribe(&state, |_, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            cx.notify();
                        }
                    });
                    (state, changed)
                })
                .0
                .clone()
        });
        let needle = filter
            .as_ref()
            .map(|state| normalize(&state.read(cx).value()))
            .filter(|needle| !needle.is_empty());
        let matches = needle
            .as_deref()
            .map(|needle| matching(&groups, &sources, needle));
        let matches = matches.as_ref();
        self.shown_open = self.open.clone();
        if let Some(matches) = matches {
            open_matches(&tree, matches, &mut self.shown_open);
        }
        let shown_tree: Vec<&GroupNode> = tree
            .iter()
            .filter(|node| holds_match(node, matches))
            .collect();
        // Not before the first read lands, which would count every chip of
        // the loaded cards as inserted.
        if !(self.loading && self.catalog.is_empty()) {
            self.entering.update(
                shown_tree
                    .iter()
                    .filter(|node| node.group.enabled)
                    .map(|node| {
                        let keys = chips(node, &self.shown_open, matches, 1)
                            .iter()
                            .map(Chip::key)
                            .collect();
                        (node.group.id.clone(), keys)
                    })
                    .collect(),
            );
        }
        let shown_sources: Vec<&SourceInfo> = sources
            .iter()
            .copied()
            .filter(|source| matched(source, matches))
            .collect();
        let (supported, unsupported) = ungrouped(&shown_sources);
        let unsupported_count: usize = unsupported.iter().map(|(_, members)| members.len()).sum();
        let nothing_found = matches.is_some()
            && shown_tree.is_empty()
            && supported.is_empty()
            && unsupported_count == 0;
        let cards: Vec<_> = shown_tree
            .iter()
            .enumerate()
            .map(|(index, node)| {
                a11y::reveal(
                    format!("source-card-{}", node.group.id),
                    self.group_card(node, &catalog, matches, index == 0, look, cx),
                )
            })
            .collect();
        let organizations: Vec<_> = supported
            .iter()
            .enumerate()
            .flat_map(|(index, (organization, members))| {
                let tiles = [
                    a11y::reveal(
                        format!("source-title-{organization}"),
                        group_title(organization_label(organization).to_owned(), None)
                            // `.board-group + .settings-group-title`
                            .when(index == 0 && !cards.is_empty(), |title| title.mt(px(22.))),
                    ),
                    a11y::reveal(
                        format!("source-grid-{organization}"),
                        self.grid(&catalog, members, organization, "board-grid", look, cx),
                    ),
                ];
                let login = collected(members).then(|| {
                    let login = self
                        .login
                        .get_or_insert_with(|| {
                            let sources = cx.entity();
                            let login = cx.new(|cx| LoginForm::new(&sources, window, cx));
                            cx.subscribe(&login, |_, _, event: &LoginEvent, cx| {
                                cx.emit(BoardsEvent::Notice(event.0.clone()));
                            })
                            .detach();
                            login
                        })
                        .clone();
                    a11y::reveal(format!("source-login-{organization}"), login)
                });
                tiles.into_iter().chain(login)
            })
            .collect();
        // Built only while open or folding away.
        let unsupported_reveal = motion::presence(
            "board-unsupported-presence",
            self.unsupported_open.then_some(()),
            window,
            cx,
        )
        .map(|shown| {
            let body: Vec<AnyElement> = unsupported
                .iter()
                .flat_map(|(organization, members)| {
                    [
                        group_title(organization_label(organization).to_owned(), None)
                            .into_any_element(),
                        self.grid(
                            &catalog,
                            members,
                            organization,
                            "unsupported-grid",
                            look,
                            cx,
                        )
                        .into_any_element(),
                    ]
                })
                .collect();
            shown.reveal(
                div()
                    .w_full()
                    .v_flex()
                    .child(footnote(UNSUPPORTED_NOTE, cx).mt(px(8.)).mx(px(4.)))
                    .children(body),
                px(0.),
            )
        });
        let collect_bar = collected(&sources).then(|| self.collect_bar(&sources, look, cx));
        let unsupported_open = self.unsupported_open;
        div()
            .id(SharedString::from(format!(
                "source-manager-{}",
                self.extension
            )))
            .role(Role::Group)
            .aria_label("정보원 관리")
            .v_flex()
            .when_some(collect_bar, |pane, bar| pane.section("source-collect", bar))
            .when_some(self.error.clone(), |pane, error| {
                pane.section("source-error", error_line("source-error", error, &palette))
            })
            .when_some(filter, |pane, state| {
                pane.section(
                    "source-filter",
                    div().w_full().max_w(px(320.)).pb(px(14.)).child(
                        Input::new(&state)
                            .small()
                            .prefix(
                                icon(Name::Search)
                                    .size(px(14.))
                                    .text_color(palette.secondary),
                            )
                            .aria_label(FILTER_LABEL),
                    ),
                )
            })
            .when(nothing_found, |pane| {
                pane.section(
                    "source-filter-empty",
                    a11y::live_status("source-filter-empty", FILTER_EMPTY)
                        .pb(px(25.))
                        .text_size(px(12.))
                        .text_color(palette.secondary),
                )
            })
            .when(self.loading && sources.is_empty(), |pane| {
                // `.loading`
                pane.section(
                    "source-loading",
                    a11y::live_status("source-loading", LOADING)
                        .pb(px(25.))
                        .text_size(px(12.))
                        .text_color(palette.secondary),
                )
            })
            .children(cards)
            .children(organizations)
            .when(unsupported_count > 0, |pane| {
                // `.board-unsupported`
                pane.section(
                    "source-unsupported",
                    div()
                        .v_flex()
                        .items_start()
                        .mt(px(26.))
                        .child(disclosure(
                            "board-unsupported",
                            format!("미지원 게시판 {unsupported_count}개"),
                            unsupported_open,
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.unsupported_open = !this.unsupported_open;
                                cx.notify();
                            }),
                            cx,
                        ))
                        .children(unsupported_reveal),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        alert, brighten, category_colors, category_label, chips, collected, feed_label, find,
        group_count, group_feedback, history_label, is_open, mode_label, nodes, polled, press,
        recent_attempt, running_label, source_status, subscribe_feedback, subscribed, theme,
        ungrouped, CardChips, Chip, FeedBoardHealth, Generation, HashMap, Polled, Press, Rgba,
        SourceGroup, SourceInfo, SourceStatus, SyncMode, SyncStatus, CANCELLED, COLLECT_ALERT,
        FEED_ALERT,
    };
    use super::{matching, normalize, open_matches};
    use gpui_kit::rgb;
    use rhythm_core::archive::model::{ActiveSource, SourceDefinition};

    fn board(id: &str, group: Option<&str>) -> SourceInfo {
        SourceInfo {
            definition: SourceDefinition {
                id: id.into(),
                name: format!("{id} 공지"),
                organization: "서강대학교 · 공과대학".into(),
                description: String::new(),
                url: format!("https://www.sogang.ac.kr/{id}"),
                family: "main".into(),
                supported: true,
                group: group.map(Into::into),
            },
            subscribed: false,
            selected: false,
            last_attempt: None,
            last_success: None,
            last_error: None,
            next_page: 1,
            history_complete: false,
            status: SourceStatus::Idle,
            discovered: 0,
            archived: 0,
            failed: 0,
            skipped_count: 0,
            skipped: Vec::new(),
            extension: Some("sogang_notices".into()),
            unread: 0,
            feed: None,
        }
    }

    fn picked(mut source: SourceInfo) -> SourceInfo {
        source.selected = true;
        source.subscribed = true;
        source
    }

    fn cybercampus() -> SourceInfo {
        let mut source = board("cybercampus", None);
        source.definition.family = "cybercampus".into();
        source.definition.name = "사이버캠퍼스".into();
        source.definition.organization = "사이버캠퍼스".into();
        source.extension = Some("cybercampus".into());
        source
    }

    fn group(id: &str, parent: Option<&str>, enabled: bool) -> SourceGroup {
        SourceGroup {
            id: id.into(),
            name: format!("{id} 그룹"),
            parent: parent.map(Into::into),
            enabled,
        }
    }

    /// 단과대학 › 공과대학 › 기계공학과, with an empty 연구소 and a board
    /// right in 단과대학.
    fn catalog() -> (Vec<SourceGroup>, Vec<SourceInfo>) {
        (
            vec![
                group("college", None, true),
                group("engineering", Some("college"), true),
                group("mechanical", Some("engineering"), true),
                group("lab", None, true),
            ],
            vec![
                board("mech-1", Some("mechanical")),
                board("eng-1", Some("engineering")),
                board("college-1", Some("college")),
                board("loose", None),
            ],
        )
    }

    fn ids(boards: &[&SourceInfo]) -> Vec<String> {
        boards
            .iter()
            .map(|source| source.definition.id.clone())
            .collect()
    }

    #[test]
    fn groups_nest_by_parent_and_empty_ones_are_left_out() {
        let (groups, sources) = catalog();
        let sources: Vec<&SourceInfo> = sources.iter().collect();
        let tree = nodes(&groups, &sources, None);
        assert_eq!(tree.len(), 1, "연구소 holds no board");
        let college = &tree[0];
        assert_eq!(college.group.id, "college");
        assert_eq!(ids(&college.boards), ["college-1"]);
        assert_eq!(ids(&college.total), ["college-1", "eng-1", "mech-1"]);
        let engineering = &college.children[0];
        assert_eq!(ids(&engineering.boards), ["eng-1"]);
        assert_eq!(engineering.children[0].group.id, "mechanical");
        assert_eq!(ids(&engineering.children[0].total), ["mech-1"]);
    }

    #[test]
    fn another_extensions_boards_do_not_keep_a_group() {
        let (groups, sources) = catalog();
        let only: Vec<&SourceInfo> = sources
            .iter()
            .filter(|source| source.definition.id == "loose")
            .collect();
        assert!(nodes(&groups, &only, None).is_empty());
    }

    #[test]
    fn a_category_is_open_only_while_its_group_is_on() {
        let (mut groups, sources) = catalog();
        let mut sources = sources;
        let none = HashMap::new();
        {
            let refs: Vec<&SourceInfo> = sources.iter().collect();
            let tree = nodes(&groups, &refs, None);
            let engineering = &tree[0].children[0];
            // No picks: closed until the person opens it.
            assert!(!is_open(engineering, &none));
            let opened = HashMap::from([("engineering".to_owned(), true)]);
            assert!(is_open(engineering, &opened));
        }
        // A pick below opens it, unless the person closed it.
        sources[0] = picked(sources[0].clone());
        {
            let refs: Vec<&SourceInfo> = sources.iter().collect();
            let tree = nodes(&groups, &refs, None);
            let engineering = &tree[0].children[0];
            assert!(is_open(engineering, &none));
            let closed = HashMap::from([("engineering".to_owned(), false)]);
            assert!(!is_open(engineering, &closed));
        }
        // An off group is never open.
        groups[1].enabled = false;
        let refs: Vec<&SourceInfo> = sources.iter().collect();
        let tree = nodes(&groups, &refs, None);
        let opened = HashMap::from([("engineering".to_owned(), true)]);
        assert!(!is_open(&tree[0].children[0], &opened));
    }

    fn keys(chips: &[Chip]) -> Vec<(String, &'static str, usize)> {
        chips
            .iter()
            .map(|chip| {
                let parent = match chip.parent {
                    "college 그룹" => "college",
                    "engineering 그룹" => "engineering",
                    "mechanical 그룹" => "mechanical",
                    other => panic!("{other}"),
                };
                (chip.key(), parent, chip.depth)
            })
            .collect()
    }

    #[test]
    fn chips_insert_an_open_categorys_chips_after_it() {
        let (groups, sources) = catalog();
        let refs: Vec<&SourceInfo> = sources.iter().collect();
        let tree = nodes(&groups, &refs, None);
        // Closed: the sub-category, then the card's own boards.
        assert_eq!(
            keys(&chips(&tree[0], &HashMap::new(), None, 1)),
            [
                ("g-engineering".to_owned(), "college", 1),
                ("b-college-1".to_owned(), "college", 1),
            ]
        );
        let open = HashMap::from([
            ("engineering".to_owned(), true),
            ("mechanical".to_owned(), true),
        ]);
        assert_eq!(
            keys(&chips(&tree[0], &open, None, 1)),
            [
                ("g-engineering".to_owned(), "college", 1),
                ("g-mechanical".to_owned(), "engineering", 2),
                ("b-mech-1".to_owned(), "mechanical", 3),
                ("b-eng-1".to_owned(), "engineering", 2),
                ("b-college-1".to_owned(), "college", 1),
            ]
        );
    }

    #[test]
    fn opening_an_enabled_category_saves_nothing_and_every_other_press_switches() {
        let (mut groups, sources) = catalog();
        let refs: Vec<&SourceInfo> = sources.iter().collect();
        {
            let tree = nodes(&groups, &refs, None);
            let engineering = &tree[0].children[0];
            assert_eq!(press(engineering, &HashMap::new()), Press::Open);
            let opened = HashMap::from([("engineering".to_owned(), true)]);
            assert_eq!(
                press(engineering, &opened),
                Press::Switch { opening: false }
            );
        }
        groups[1].enabled = false;
        let tree = nodes(&groups, &refs, None);
        assert_eq!(
            press(&tree[0].children[0], &HashMap::new()),
            Press::Switch { opening: true }
        );
    }

    #[test]
    fn group_counts_and_labels_count_effective_subscriptions() {
        let (mut groups, mut sources) = catalog();
        sources[0] = picked(sources[0].clone());
        // Picked but not effective (an enclosing group is off).
        sources[1].selected = true;
        {
            let refs: Vec<&SourceInfo> = sources.iter().collect();
            let tree = nodes(&groups, &refs, None);
            assert_eq!(group_count(&tree[0]), "구독 1/3");
            assert_eq!(
                category_label(&tree[0].children[0]),
                "engineering 그룹, 구독 1/2"
            );
        }
        groups[0].enabled = false;
        let refs: Vec<&SourceInfo> = sources.iter().collect();
        let tree = nodes(&groups, &refs, None);
        assert_eq!(group_count(&tree[0]), "꺼짐 · 게시판 3개");
    }

    fn status(mode: Option<SyncMode>, active: &[(&str, SyncMode, u32)]) -> SyncStatus {
        SyncStatus {
            running: true,
            mode,
            message: String::new(),
            active: active
                .iter()
                .map(|(id, mode, page)| ActiveSource {
                    source_id: (*id).into(),
                    mode: *mode,
                    page: *page,
                    message: String::new(),
                })
                .collect(),
        }
    }

    #[test]
    fn the_running_label_names_the_board_and_page() {
        let source = cybercampus();
        let other = board("other", None);
        let sources = [&source];
        assert_eq!(
            running_label(
                &status(None, &[("cybercampus", SyncMode::Refresh, 3)]),
                &sources
            ),
            "새로고침 준비 중 · 사이버캠퍼스 · 3쪽"
        );
        assert_eq!(
            running_label(
                &status(None, &[("cybercampus", SyncMode::Resources, 0)]),
                &sources
            ),
            "첨부 자료 모두 내려받는 중 · 사이버캠퍼스"
        );
        // Several of this pane's boards.
        let both = [&source, &other];
        assert_eq!(
            running_label(
                &status(
                    None,
                    &[
                        ("cybercampus", SyncMode::Refresh, 1),
                        ("other", SyncMode::Refresh, 1)
                    ]
                ),
                &both
            ),
            "게시판 2개를 동시에 가져오는 중"
        );
        // No board of this pane: the job's mode, else 새 소식 확인 중.
        assert_eq!(
            running_label(
                &status(Some(SyncMode::Skipped), &[("other", SyncMode::Refresh, 2)]),
                &sources
            ),
            "가져오지 못한 공지 다시 확인 중"
        );
        assert_eq!(
            running_label(&status(None, &[]), &sources),
            "새 소식 확인 중"
        );
    }

    #[test]
    fn modes_read_in_korean() {
        assert_eq!(mode_label(SyncMode::Resource), "첨부 자료 내려받는 중");
        assert_eq!(mode_label(SyncMode::Incremental), "새 소식 확인 중");
    }

    #[test]
    fn feed_labels_cover_health_and_history() {
        let health = |failing, failures, complete| FeedBoardHealth {
            last_success_at: None,
            consecutive_failures: failures,
            failing,
            history_complete: complete,
        };
        assert_eq!(
            feed_label(&health(true, 5, false)),
            "서버가 연속 5회 가져오지 못함 · 서버가 이전 공지를 모으는 중"
        );
        assert_eq!(
            feed_label(&health(false, 2, true)),
            "정상 · 최근 2회 실패 · 공개된 이전 공지 모두 받음"
        );
        assert_eq!(
            feed_label(&health(false, 0, true)),
            "정상 · 공개된 이전 공지 모두 받음"
        );
    }

    #[test]
    fn history_labels_follow_the_collection() {
        let mut source = cybercampus();
        assert_eq!(history_label(&source), "아직 가져오지 않음");
        source.last_attempt = Some("2026-11-20 03:00:00".into());
        source.next_page = 4;
        assert_eq!(history_label(&source), "이전 공지 4쪽부터 이어받기");
        source.history_complete = true;
        assert_eq!(history_label(&source), "공개된 이전 공지 모두 가져옴");
    }

    #[test]
    fn source_statuses_read_in_korean() {
        for (status, label) in [
            (SourceStatus::Idle, "대기"),
            (SourceStatus::Running, "수집 중"),
            (SourceStatus::Completed, "완료"),
            (SourceStatus::Failed, "오류"),
            (SourceStatus::Cancelled, "취소됨"),
            (SourceStatus::Interrupted, "중단됨 · 이어받기 가능"),
            (SourceStatus::Limited, "일부 가져옴 · 이어받기 가능"),
        ] {
            assert_eq!(source_status(status), label);
        }
    }

    #[test]
    fn the_recent_attempt_shows_with_counts_or_while_running() {
        let mut source = cybercampus();
        assert!(!recent_attempt(&source));
        source.failed = 1;
        assert!(recent_attempt(&source));
        source.failed = 0;
        source.status = SourceStatus::Running;
        assert!(recent_attempt(&source));
    }

    #[test]
    fn feedback_texts_name_the_board() {
        let public = board("cse", None);
        assert_eq!(
            subscribe_feedback(&public, true, true),
            "cse 공지 구독을 시작했습니다."
        );
        assert_eq!(
            subscribe_feedback(&public, false, false),
            "cse 공지 구독을 해제했습니다. 받은 공지는 남지만 추천과 알림에서 빠집니다."
        );
        let own = cybercampus();
        assert_eq!(
            subscribe_feedback(&own, false, true),
            "사이버캠퍼스 구독을 해제했습니다. 보관한 공지는 남습니다."
        );
        assert_eq!(
            subscribe_feedback(&own, true, true),
            "사이버캠퍼스 구독을 시작했습니다. 지금 작업이 끝난 뒤 새로고침하면 가져옵니다."
        );
        assert_eq!(
            subscribe_feedback(&own, true, false),
            "사이버캠퍼스 구독을 시작했습니다. 새로고침하면 가져옵니다."
        );
        assert_eq!(
            group_feedback("공과대학", true),
            "공과대학 그룹을 켰습니다. 전에 고른 게시판을 다시 구독합니다."
        );
        assert_eq!(
            group_feedback("공과대학", false),
            "공과대학 그룹을 껐습니다. 받은 공지는 남지만 추천과 알림에서 빠집니다."
        );
        assert_eq!(CANCELLED, "중단을 요청했습니다. 저장한 공지는 남습니다.");
    }

    #[test]
    fn only_a_pane_holding_cybercampus_collects() {
        let public = board("cse", None);
        let own = cybercampus();
        assert!(!collected(&[&public]));
        assert!(collected(&[&own]));
        assert!(!collected(&[]));
    }

    #[test]
    fn jobs_collect_the_supported_subscribed_boards() {
        let on = picked(cybercampus());
        let off = board("off", None);
        let mut unsupported = picked(board("unsupported", None));
        unsupported.definition.supported = false;
        assert_eq!(
            ids(&subscribed(&[&on, &off, &unsupported])),
            ["cybercampus"]
        );
    }

    #[test]
    fn ungrouped_boards_split_by_support_and_organization() {
        let mut a = board("a", None);
        a.definition.organization = "서강대학교 · 학생처".into();
        let b = board("b", None);
        let mut c = board("c", None);
        c.definition.organization = "서강대학교 · 학생처".into();
        let grouped = board("grouped", Some("college"));
        let mut gone = board("gone", None);
        gone.definition.supported = false;
        let all = [&a, &b, &grouped, &c, &gone];
        let (supported, unsupported) = ungrouped(&all);
        let shape = |list: &[(&str, Vec<&SourceInfo>)]| -> Vec<(String, Vec<String>)> {
            list.iter()
                .map(|(organization, members)| ((*organization).to_owned(), ids(members)))
                .collect()
        };
        assert_eq!(
            shape(&supported),
            [
                (
                    "서강대학교 · 학생처".to_owned(),
                    vec!["a".to_owned(), "c".to_owned()]
                ),
                ("서강대학교 · 공과대학".to_owned(), vec!["b".to_owned()]),
            ]
        );
        assert_eq!(
            shape(&unsupported),
            [("서강대학교 · 공과대학".to_owned(), vec!["gone".to_owned()])]
        );
    }

    #[test]
    fn alerts_follow_the_boards_source() {
        let mut public = board("cse", None);
        assert_eq!(alert(&public), None);
        public.last_error = Some("ignored for a feed board".into());
        assert_eq!(alert(&public), None);
        public.feed = Some(FeedBoardHealth {
            last_success_at: None,
            consecutive_failures: 4,
            failing: true,
            history_complete: false,
        });
        assert_eq!(alert(&public), Some(FEED_ALERT));
        let mut own = cybercampus();
        own.last_error = Some(String::new());
        assert_eq!(alert(&own), None);
        own.last_error = Some("로그인이 필요합니다.".into());
        assert_eq!(alert(&own), Some(COLLECT_ALERT));
    }

    fn bytes(color: Rgba) -> [u8; 3] {
        let byte = |channel: f32| (channel * 255.).round() as u8;
        [byte(color.r), byte(color.g), byte(color.b)]
    }

    #[test]
    fn open_categories_darken_with_breadth() {
        // color-mix(in srgb, …) worked out by hand from the CSS tokens.
        for (palette, first, second) in [
            (theme::LIGHT, [6, 63, 137], [157, 192, 236]),
            (theme::DARK, [19, 66, 140], [35, 63, 108]),
        ] {
            let depth1 = category_colors(1, &palette);
            assert_eq!(bytes(depth1.bg), first);
            assert_eq!(bytes(depth1.text), [255, 255, 255]);
            assert_eq!(depth1.border.a, 0.);
            let depth2 = category_colors(2, &palette);
            assert_eq!(bytes(depth2.bg), second);
            assert_eq!(depth2.border, palette.accent);
            assert_eq!(depth2.text, palette.text);
            for depth in [3, 4] {
                let deeper = category_colors(depth, &palette);
                assert_eq!((deeper.bg, deeper.text), (palette.soft, palette.accent));
            }
        }
    }

    #[test]
    fn chips_enter_only_into_a_card_already_shown() {
        let mut chips = CardChips::default();
        let card = |id: &str, keys: &[&str]| {
            (
                id.to_owned(),
                keys.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>(),
            )
        };
        // The first read: every chip of every card appears at once.
        chips.update(vec![card("a", &["g-x", "b-1"])]);
        assert!(!chips.animates("a", "g-x"));
        assert!(!chips.animates("a", "b-1"));
        // Opening a category inserts its chips: those fade in.
        chips.update(vec![card("a", &["g-x", "b-2", "b-1"])]);
        assert!(chips.animates("a", "b-2"));
        assert!(!chips.animates("a", "b-1"));
        // A card switched on shows its chips at once.
        chips.update(vec![card("a", &["g-x", "b-2", "b-1"]), card("b", &["b-3"])]);
        assert!(!chips.animates("b", "b-3"));
        // Off and on again: still at once.
        chips.update(vec![card("a", &["g-x", "b-2", "b-1"])]);
        chips.update(vec![card("a", &["g-x", "b-2", "b-1"]), card("b", &["b-3"])]);
        assert!(!chips.animates("b", "b-3"));
        assert!(!chips.animates("missing", "b-3"));
    }

    fn sync(running: bool) -> SyncStatus {
        SyncStatus {
            running,
            mode: None,
            message: String::new(),
            active: Vec::new(),
        }
    }

    #[test]
    fn a_poll_is_ignored_while_a_change_or_the_first_read_runs() {
        let next = Ok(sync(true));
        assert_eq!(polled(None, true, false, &next), Polled::Ignore);
        assert_eq!(polled(None, false, true, &next), Polled::Ignore);
    }

    #[test]
    fn a_poll_rereads_the_sources_while_a_job_runs_or_when_it_starts_or_ends() {
        let (idle, running) = (sync(false), sync(true));
        // Running: every poll.
        assert_eq!(
            polled(Some(&running), false, false, &Ok(sync(true))),
            Polled::Adopt { refresh: true }
        );
        // Ended.
        assert_eq!(
            polled(Some(&running), false, false, &Ok(sync(false))),
            Polled::Adopt { refresh: true }
        );
        // Still idle.
        assert_eq!(
            polled(Some(&idle), false, false, &Ok(sync(false))),
            Polled::Adopt { refresh: false }
        );
        // No status yet counts as a change.
        assert_eq!(
            polled(None, false, false, &Ok(sync(false))),
            Polled::Adopt { refresh: true }
        );
    }

    #[test]
    fn a_failed_poll_shows_its_error_even_during_a_change() {
        assert_eq!(
            polled(None, true, true, &Err("저장소를 열 수 없습니다.".into())),
            Polled::Error("저장소를 열 수 없습니다.".into())
        );
    }

    #[test]
    fn a_read_overtaken_by_a_newer_read_or_a_change_is_dropped() {
        let mut generation = Generation::default();
        let first = generation.next();
        assert!(generation.fresh(first));
        // A change starts (`begin`).
        generation.next();
        assert!(!generation.fresh(first));
        let second = generation.next();
        let third = generation.next();
        assert!(!generation.fresh(second));
        assert!(generation.fresh(third));
    }

    #[test]
    fn categories_are_found_at_any_depth() {
        let (groups, sources) = catalog();
        let refs: Vec<&SourceInfo> = sources.iter().collect();
        let tree = nodes(&groups, &refs, None);
        assert_eq!(
            find(&tree, "mechanical").map(|node| node.group.id.as_str()),
            Some("mechanical")
        );
        assert!(find(&tree, "lab").is_none());
    }

    #[test]
    fn lit_hover_brightens_by_eight_percent() {
        assert_eq!(bytes(brighten(theme::LIGHT.accent_fill)), [11, 106, 225]);
        assert_eq!(bytes(brighten(rgb(0xffffff))), [255, 255, 255]);
    }

    /// [`catalog`] with Korean names, 기계공학과's group switched off, and
    /// the loose board under 국제처.
    fn named_catalog() -> (Vec<SourceGroup>, Vec<SourceInfo>) {
        let (mut groups, mut sources) = catalog();
        for (group, name) in groups
            .iter_mut()
            .zip(["단과대학", "공과대학", "기계공학과", "연구소"])
        {
            group.name = name.into();
        }
        for (source, name) in sources.iter_mut().zip([
            "학부 공지",
            "Engineering News",
            "장학 공지",
            "교환학생 공지",
        ]) {
            source.definition.name = name.into();
        }
        for source in &mut sources {
            source.definition.organization = "서강대학교".into();
        }
        sources[3].definition.organization = "서강대학교 · 국제처".into();
        (groups, sources)
    }

    fn named_keys(chips: &[Chip]) -> Vec<(String, String, usize)> {
        chips
            .iter()
            .map(|chip| (chip.key(), chip.parent.to_owned(), chip.depth))
            .collect()
    }

    fn key(key: &str, parent: &str, depth: usize) -> (String, String, usize) {
        (key.to_owned(), parent.to_owned(), depth)
    }

    fn found(groups: &[SourceGroup], sources: &[&SourceInfo], query: &str) -> Vec<String> {
        let mut found: Vec<String> = matching(groups, sources, &normalize(query))
            .into_iter()
            .map(str::to_owned)
            .collect();
        found.sort();
        found
    }

    #[test]
    fn the_board_filter_matches_names_enclosing_groups_and_organizations() {
        let (groups, sources) = named_catalog();
        let refs: Vec<&SourceInfo> = sources.iter().collect();
        // A Korean part of a board's name.
        assert_eq!(found(&groups, &refs, "장학"), ["college-1"]);
        // An enclosing group's name takes every board below it, at any depth.
        assert_eq!(found(&groups, &refs, "기계"), ["mech-1"]);
        assert_eq!(found(&groups, &refs, "공과 대학"), ["eng-1", "mech-1"]);
        // The organization, without its 서강대학교 prefix.
        assert_eq!(found(&groups, &refs, "국제"), ["loose"]);
        // Case and spaces are ignored.
        assert_eq!(found(&groups, &refs, "engineeringnews"), ["eng-1"]);
        assert!(found(&groups, &refs, "없는 이름").is_empty());
    }

    #[test]
    fn a_filter_keeps_only_matches_and_opens_enabled_categories_holding_them() {
        let (mut groups, sources) = named_catalog();
        let refs: Vec<&SourceInfo> = sources.iter().collect();
        let matches = matching(&groups, &refs, &normalize("학부"));
        let tree = nodes(&groups, &refs, None);
        let mut open = HashMap::new();
        open_matches(&tree, &matches, &mut open);
        // 공과대학 and 기계공학과 open without a press; 단과대학's own board
        // and the unmatched 공과대학 board are left out.
        assert_eq!(
            named_keys(&chips(&tree[0], &open, Some(&matches), 1)),
            [
                key("g-engineering", "단과대학", 1),
                key("g-mechanical", "공과대학", 2),
                key("b-mech-1", "기계공학과", 3),
            ]
        );
        // A category that is off stays closed: opening it would switch it on.
        groups[2].enabled = false;
        let tree = nodes(&groups, &refs, None);
        let mut open = HashMap::new();
        open_matches(&tree, &matches, &mut open);
        assert_eq!(
            named_keys(&chips(&tree[0], &open, Some(&matches), 1)),
            [
                key("g-engineering", "단과대학", 1),
                key("g-mechanical", "공과대학", 2)
            ]
        );
    }
}
