use super::{
    labels::{
        alert, category_label, feed_label, group_count, group_feedback, history_label, mode_label,
        running_label, source_status, subscribe_feedback, CANCELLED, COLLECT_ALERT, FEED_ALERT,
    },
    polled,
    tree::{
        chips, collected, find, is_open, layout, matching, nodes, normalize, open_matches, press,
        subscribed, ungrouped, Chip, Line, Press,
    },
    view::{brighten, category_colors, CardChips},
    Generation, Polled,
};
use crate::theme;
use gpui_kit::rgb;
use gpui_kit::Rgba;
use rhythm_core::archive::model::{ActiveSource, SourceDefinition};
use rhythm_core::archive::model::{
    FeedBoardHealth, SourceGroup, SourceInfo, SourceStatus, SyncMode, SyncStatus,
};
use std::collections::HashMap;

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
fn an_open_categorys_children_become_an_indented_line_under_it() {
    let (groups, sources) = catalog();
    let refs: Vec<&SourceInfo> = sources.iter().collect();
    let tree = nodes(&groups, &refs, None);
    let open = HashMap::from([
        ("engineering".to_owned(), true),
        ("mechanical".to_owned(), true),
    ]);
    let lines = layout(&chips(&tree[0], &open, None, 1));
    assert_eq!(
        lines.len(),
        3,
        "the children sit between the two top-level lines"
    );
    let Line::Chip(first) = &lines[0] else {
        panic!("a chip opens the flow");
    };
    assert_eq!(first.key(), "g-engineering");
    let Line::Children { category, items } = &lines[1] else {
        panic!("an open category's children follow it");
    };
    assert_eq!(category, "engineering 그룹");
    assert_eq!(items.len(), 3);
    let Line::Chip(mechanical) = &items[0] else {
        panic!("a sub-category chip");
    };
    assert_eq!(mechanical.key(), "g-mechanical");
    let Line::Children {
        category,
        items: subitems,
    } = &items[1]
    else {
        panic!("the sub-category's own children");
    };
    assert_eq!(category, "mechanical 그룹");
    let Line::Chip(board) = &subitems[0] else {
        panic!("a board chip");
    };
    assert_eq!(board.key(), "b-mech-1");
    let Line::Chip(engineering_board) = &items[2] else {
        panic!("the category's own board stays on its children's line");
    };
    assert_eq!(engineering_board.key(), "b-eng-1");
    let Line::Chip(last) = &lines[2] else {
        panic!("the next top-level sibling");
    };
    assert_eq!(last.key(), "b-college-1");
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
    assert_eq!(group_count(&tree[0]), "꺼짐 · 3개");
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
        "다시 받을 준비 중 · 사이버캠퍼스 · 3쪽"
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
    assert_eq!(history_label(&source), "아직 받지 않음");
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
        (SourceStatus::Running, "가져오는 중"),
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
        "사이버캠퍼스 구독을 해제했습니다. 받은 공지는 남습니다."
    );
    assert_eq!(
        subscribe_feedback(&own, true, true),
        "사이버캠퍼스 구독을 시작했습니다. 진행 중인 작업이 끝난 뒤 지금 받기를 누르면 가져옵니다."
    );
    assert_eq!(
        subscribe_feedback(&own, true, false),
        "사이버캠퍼스 구독을 시작했습니다. 지금 받기를 누르면 가져옵니다."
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
