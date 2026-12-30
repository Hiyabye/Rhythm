//! 관심사's 추천 관심사 picker (#351) uses built-in offline topics.
//! A chosen chip saves an explicit positive interest and its narrower chips
//! open right after it. Openness comes from the interests, so nothing else
//! is stored.

use crate::{
    a11y,
    motion::{self, Enter, EnterExt as _, FlipExt as _},
    theme,
};
use gpui_kit::{
    component::{
        button::{Button, ButtonCustomVariant, ButtonVariants as _},
        Selectable as _, Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::storage::personalization::PersonalInterest;
use std::{borrow::Borrow, collections::HashSet, hash::Hash};

/// One topic; `children` are narrower ones shown once it is chosen.
pub(crate) struct Suggestion {
    pub(crate) label: &'static str,
    pub(crate) children: &'static [Suggestion],
}

const fn leaf(label: &'static str) -> Suggestion {
    Suggestion {
        label,
        children: &[],
    }
}

const fn node(label: &'static str, children: &'static [Suggestion]) -> Suggestion {
    Suggestion { label, children }
}

/// Top-level labels are broad categories for Sogang notices. Names that
/// core canonicalizes (`storage/personalization/topics.rs`) use that
/// canonical name, so a chosen chip is stored under the same key as a typed
/// one. Labels are unique across the tree and contain none of the
/// sensitive-term markers listed there (the tests check both).
pub(crate) const SUGGESTIONS: &[Suggestion] = &[
    node(
        "장학금",
        &[
            leaf("교내 장학금"),
            leaf("국가장학금"),
            leaf("외부 장학금"),
            leaf("해외 장학금"),
        ],
    ),
    node(
        "취업·채용",
        &[
            node(
                "채용설명회",
                &[leaf("IT·개발"), leaf("금융"), leaf("공공기관")],
            ),
            leaf("신입 공채"),
            leaf("직무 멘토링"),
            leaf("진로 특강"),
        ],
    ),
    node(
        "인턴십",
        &[leaf("체험형 인턴"), leaf("기업 인턴"), leaf("해외 인턴")],
    ),
    node(
        "공모전",
        &[
            leaf("아이디어 공모전"),
            leaf("해커톤"),
            leaf("디자인 공모전"),
            leaf("논문 공모전"),
        ],
    ),
    node(
        "연구",
        &[
            leaf("학부연구생"),
            leaf("논문·학회"),
            node(
                "인공지능",
                &[leaf("머신러닝"), leaf("데이터 분석"), leaf("AI 인프라")],
            ),
        ],
    ),
    node(
        "교환학생",
        &[
            leaf("교환학생 파견"),
            leaf("방문학생"),
            leaf("어학연수"),
            leaf("글로벌 프로그램"),
        ],
    ),
    node(
        "학사",
        &[
            leaf("수강신청"),
            leaf("졸업·학위"),
            leaf("휴학·복학"),
            leaf("복수전공"),
        ],
    ),
    node(
        "행사",
        &[leaf("특강·세미나"), leaf("축제"), leaf("동아리·학회")],
    ),
    node(
        "봉사활동",
        &[leaf("교내 봉사"), leaf("해외 봉사"), leaf("멘토링")],
    ),
    node(
        "창업",
        &[
            leaf("창업 동아리"),
            leaf("창업 경진대회"),
            leaf("창업 지원금"),
        ],
    ),
];

/// A blocked chip's tooltip (its `title`).
pub(crate) const BLOCKED_TITLE: &str =
    "관심 없음으로 설정된 주제입니다. 아래 목록에서 방향을 바꿀 수 있습니다.";

fn fold(value: &str) -> String {
    value.trim().to_lowercase()
}

/// An interest's name and aliases, case-folded.
fn terms(interest: &PersonalInterest) -> impl Iterator<Item = String> + '_ {
    std::iter::once(&interest.name)
        .chain(&interest.aliases)
        .map(|term| fold(term))
}

/// Whether a suggestion chip represents this interest (#742 SET-12): an
/// explicit positive interest has its name or alias as a chip label. Such an
/// interest is shown only by the picker's chip, not again in the direct row.
pub(crate) fn represented(interest: &PersonalInterest) -> bool {
    if interest.origin != "explicit" || interest.polarity != "positive" {
        return false;
    }
    fn any_chip(nodes: &'static [Suggestion], terms: &[String]) -> bool {
        nodes.iter().any(|node| {
            terms.iter().any(|term| *term == fold(node.label)) || any_chip(node.children, terms)
        })
    }
    let keys: Vec<String> = terms(interest).collect();
    any_chip(SUGGESTIONS, &keys)
}

/// The explicit interests the picker reads: positive ones choose a chip,
/// negative ones block it.
pub(crate) struct Picks<'a> {
    positive: Vec<&'a PersonalInterest>,
    negative: Vec<&'a PersonalInterest>,
}

/// One chip as shown: its topic and how deep it sits.
pub(crate) struct PickRow {
    pub(crate) node: &'static Suggestion,
    pub(crate) depth: usize,
}

impl<'a> Picks<'a> {
    pub(crate) fn new(interests: &'a [PersonalInterest]) -> Self {
        let explicit = |polarity: &str| {
            interests
                .iter()
                .filter(|interest| interest.origin == "explicit" && interest.polarity == polarity)
                .collect()
        };
        Self {
            positive: explicit("positive"),
            negative: explicit("negative"),
        }
    }

    /// The explicit positive interest a chip stands for.
    pub(crate) fn chosen(&self, label: &str) -> Option<&'a PersonalInterest> {
        let label = fold(label);
        self.positive
            .iter()
            .copied()
            .find(|interest| terms(interest).any(|term| term == label))
    }

    /// Whether a 관심 없음 interest names the chip, which makes it inert.
    pub(crate) fn blocked(&self, label: &str) -> bool {
        let label = fold(label);
        self.negative
            .iter()
            .any(|interest| terms(interest).any(|term| term == label))
    }

    fn has_pick(&self, node: &Suggestion) -> bool {
        self.chosen(node.label).is_some() || node.children.iter().any(|child| self.has_pick(child))
    }

    /// Open while the chip or any chip below it is chosen, so a chosen child
    /// stays reachable.
    pub(crate) fn is_open(&self, node: &Suggestion) -> bool {
        !node.children.is_empty() && self.has_pick(node)
    }

    /// The chips in order: each open chip followed by its children.
    pub(crate) fn rows(&self) -> Vec<PickRow> {
        let mut rows = Vec::new();
        self.flatten(SUGGESTIONS, 0, &mut rows);
        rows
    }

    fn flatten(&self, nodes: &'static [Suggestion], depth: usize, rows: &mut Vec<PickRow>) {
        for node in nodes {
            rows.push(PickRow { node, depth });
            if self.is_open(node) {
                self.flatten(node.children, depth + 1, rows);
            }
        }
    }
}

/// What pressing a chip does.
pub(crate) enum Toggle {
    Add(&'static str),
    Remove(i64),
}

/// `toggle`: nothing while a write runs or for a blocked chip, otherwise
/// add or remove its interest.
pub(crate) fn toggle(picks: &Picks, label: &'static str, busy: bool) -> Option<Toggle> {
    if busy || picks.blocked(label) {
        return None;
    }
    Some(match picks.chosen(label) {
        Some(interest) => Toggle::Remove(interest.id),
        None => Toggle::Add(label),
    })
}

/// The chips that fade in: only those inserted after the
/// picker first showed, such as the children of a chip just picked, not
/// every chip each time the pane opens. The board chips of 게시판 key
/// theirs by `String`.
pub(crate) struct Entering<K = &'static str> {
    /// The chips shown last time; `None` before the first time.
    seen: Option<HashSet<K>>,
    entering: HashSet<K>,
}

impl<K> Default for Entering<K> {
    fn default() -> Self {
        Self {
            seen: None,
            entering: HashSet::new(),
        }
    }
}

impl<K: Eq + Hash + Clone> Entering<K> {
    /// Records the chips shown now. A chip keeps its entry (a finished
    /// animation) while it stays shown, and enters again if it comes back.
    pub(crate) fn update(&mut self, shown: impl IntoIterator<Item = K>) {
        let now: HashSet<K> = shown.into_iter().collect();
        if let Some(seen) = &self.seen {
            self.entering.extend(now.difference(seen).cloned());
        }
        self.entering.retain(|key| now.contains(key));
        self.seen = Some(now);
    }

    pub(crate) fn animates<Q: Eq + Hash + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.entering.contains(key)
    }
}

/// A pill chip's colors that GPUI's button can take: the accent is what its
/// hover paints (`.suggest-chip:hover`, `.interest-chip:hover`), while the
/// chip's own border, text and background, set on it, hold at rest.
pub(crate) fn hover_accent(palette: &theme::Palette, cx: &App) -> ButtonCustomVariant {
    ButtonCustomVariant::new(cx)
        .color(palette.accent.into())
        .foreground(palette.accent.into())
        .hover(palette.surface.into())
        .active(palette.surface.into())
}

/// The picker (`.suggest-list`): a wrapping list named 추천 관심사 of pill
/// toggles. Chips stay focusable while a write runs so the pressed chip
/// keeps focus. A blocked chip dims and keeps its tooltip. GPUI's button
/// has no `aria-disabled`, so neither is
/// announced as disabled.
pub(crate) fn picker(
    interests: &[PersonalInterest],
    entering: &Entering,
    on_toggle: impl Fn(&&'static str, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let palette = *theme::palette(cx);
    let picks = Picks::new(interests);
    let on_toggle = std::rc::Rc::new(on_toggle);
    // A chip's subtopics arrive after it and the chips after them move
    // aside to make room, and back when they go.
    motion::flip_list(
        "suggest-flip",
        div()
            .id("suggest-list")
            .role(Role::List)
            .aria_label("추천 관심사")
            .flex_1()
            .min_w_0()
            .h_flex()
            .flex_wrap()
            .gap(px(6.))
            .children(picks.rows().into_iter().map(|PickRow { node, depth }| {
                let label = node.label;
                let picked = picks.chosen(label).is_some();
                let off = picks.blocked(label);
                let on_toggle = on_toggle.clone();
                let chip = Button::new(SharedString::from(format!("suggest-{label}")))
                    .custom(hover_accent(&palette, cx))
                    .small()
                    .label(label)
                    .toggled(picked)
                    .when(!node.children.is_empty(), |chip| {
                        chip.aria_expanded(picks.is_open(node))
                    })
                    .when(off, |chip| chip.tooltip(BLOCKED_TITLE))
                    .min_h(px(26.))
                    .px(px(11.))
                    .border_1()
                    .rounded(theme::radius::PILL)
                    .text_size(px(12.))
                    .map(|chip| {
                        if picked {
                            chip.selected(true)
                                .border_color(palette.accent)
                                .bg(palette.soft)
                                .text_color(palette.accent)
                        } else {
                            // Narrower chips are dashed until picked.
                            chip.border_color(palette.line_strong)
                                .bg(palette.surface)
                                .text_color(palette.text)
                                .when(depth > 0, |chip| chip.border_dashed())
                        }
                    })
                    .when(off, |chip| chip.opacity(0.6))
                    .on_click(move |_, window, cx| on_toggle(&label, window, cx));
                let item = div()
                    .id(SharedString::from(format!("suggest-item-{label}")))
                    .role(Role::ListItem)
                    .child(a11y::reveal("suggest-unit", chip));
                let item = if entering.animates(label) {
                    // `pop`: GPUI has no element scale, so it only fades.
                    item.enter(
                        SharedString::from(format!("suggest-pop-{label}")),
                        Enter::fade(motion::POP),
                    )
                    .into_any_element()
                } else {
                    item.into_any_element()
                };
                item.flip(SharedString::from(format!("suggest-flip-{label}")))
            })),
    )
}

#[cfg(test)]
mod tests {
    use super::{toggle, Entering, PersonalInterest, Picks, Suggestion, Toggle, SUGGESTIONS};

    fn interest(id: i64, name: &str, polarity: &str, origin: &str) -> PersonalInterest {
        PersonalInterest {
            id,
            name: name.into(),
            aliases: Vec::new(),
            priority: 3,
            polarity: polarity.into(),
            origin: origin.into(),
            evidence_count: 0,
            evidence_summary: None,
            updated_at: "2026-10-27".into(),
        }
    }

    fn labels(nodes: &[Suggestion], all: &mut Vec<&'static str>) {
        for node in nodes {
            all.push(node.label);
            labels(node.children, all);
        }
    }

    fn shown(picks: &Picks) -> Vec<(&'static str, usize)> {
        picks
            .rows()
            .into_iter()
            .map(|row| (row.node.label, row.depth))
            .collect()
    }

    /// The markers core will not learn, read from its source.
    fn sensitive_markers() -> Vec<String> {
        let source = include_str!("../../../../crates/core/src/storage/personalization/topics.rs");
        let start = source
            .find("SENSITIVE_TOPIC_MARKERS")
            .expect("the marker list");
        let block = &source[start..];
        let block = &block[block.find("&[").expect("its slice") + 2..];
        let block = &block[..block.find("];").expect("its end")];
        block
            .split('"')
            .skip(1)
            .step_by(2)
            .map(str::to_lowercase)
            .collect()
    }

    #[test]
    fn suggestions_are_unique_short_and_avoid_the_sensitive_markers() {
        let mut all = Vec::new();
        labels(SUGGESTIONS, &mut all);
        let mut unique = all.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), all.len());
        let markers = sensitive_markers();
        assert!(markers.len() > 20);
        assert!(markers.iter().any(|marker| marker == "장애"));
        for label in &all {
            assert!(label.chars().count() <= 80);
            for marker in &markers {
                assert!(
                    !label.to_lowercase().contains(marker.as_str()),
                    "{label} contains {marker}"
                );
            }
        }
    }

    #[test]
    fn suggestions_keep_their_labels() {
        let roots: Vec<_> = SUGGESTIONS.iter().map(|node| node.label).collect();
        assert_eq!(
            roots,
            [
                "장학금",
                "취업·채용",
                "인턴십",
                "공모전",
                "연구",
                "교환학생",
                "학사",
                "행사",
                "봉사활동",
                "창업"
            ]
        );
        let mut all = Vec::new();
        labels(SUGGESTIONS, &mut all);
        assert_eq!(all.len(), 51);
    }

    #[test]
    fn categories_start_closed_and_unchosen() {
        let picks = Picks::new(&[]);
        let rows = shown(&picks);
        assert_eq!(rows.len(), 10);
        assert!(rows.iter().all(|(_, depth)| *depth == 0));
        assert!(picks.chosen("인턴십").is_none());
        assert!(!picks.is_open(&SUGGESTIONS[2]));
    }

    #[test]
    fn a_chosen_category_opens_its_children_right_after_it() {
        let interests = [interest(1, "인턴십", "positive", "explicit")];
        let picks = Picks::new(&interests);
        let rows = shown(&picks);
        let at = rows
            .iter()
            .position(|(label, _)| *label == "인턴십")
            .unwrap();
        assert_eq!(
            rows[at..at + 5],
            [
                ("인턴십", 0),
                ("체험형 인턴", 1),
                ("기업 인턴", 1),
                ("해외 인턴", 1),
                ("공모전", 0)
            ]
        );
        assert!(picks.is_open(&SUGGESTIONS[2]));
        // A leaf has no open state.
        assert!(!picks.is_open(&SUGGESTIONS[2].children[0]));
    }

    #[test]
    fn a_chosen_child_keeps_its_parents_open() {
        // Only the grandchild is chosen: 연구 and 인공지능 stay open.
        let interests = [interest(1, "머신러닝", "positive", "explicit")];
        let picks = Picks::new(&interests);
        let rows = shown(&picks);
        let at = rows.iter().position(|(label, _)| *label == "연구").unwrap();
        assert_eq!(
            rows[at..at + 8],
            [
                ("연구", 0),
                ("학부연구생", 1),
                ("논문·학회", 1),
                ("인공지능", 1),
                ("머신러닝", 2),
                ("데이터 분석", 2),
                ("AI 인프라", 2),
                ("교환학생", 0)
            ]
        );
        assert!(picks.chosen("연구").is_none());
    }

    #[test]
    fn matching_folds_case_and_reads_aliases() {
        let ai = interest(1, " ai 인프라 ", "positive", "explicit");
        let mut scholarship = interest(2, "Scholarship", "positive", "explicit");
        scholarship.aliases = vec!["장학금".into()];
        let interests = [ai, scholarship];
        let picks = Picks::new(&interests);
        assert_eq!(picks.chosen("AI 인프라").map(|i| i.id), Some(1));
        assert_eq!(picks.chosen("장학금").map(|i| i.id), Some(2));
    }

    #[test]
    fn learned_and_negative_interests_choose_nothing() {
        let interests = [
            interest(1, "인턴십", "positive", "learned"),
            interest(2, "공모전", "negative", "explicit"),
            interest(3, "해커톤", "negative", "learned"),
        ];
        let picks = Picks::new(&interests);
        assert!(picks.chosen("인턴십").is_none());
        assert!(picks.chosen("공모전").is_none());
        assert!(picks.blocked("공모전"));
        // Only explicit 관심 없음 blocks.
        assert!(!picks.blocked("해커톤"));
        assert!(!picks.blocked("인턴십"));
    }

    #[test]
    fn a_press_adds_removes_or_does_nothing() {
        let interests = [
            interest(7, "인턴십", "positive", "explicit"),
            interest(8, "공모전", "negative", "explicit"),
        ];
        let picks = Picks::new(&interests);
        assert!(matches!(
            toggle(&picks, "장학금", false),
            Some(Toggle::Add("장학금"))
        ));
        assert!(matches!(
            toggle(&picks, "인턴십", false),
            Some(Toggle::Remove(7))
        ));
        assert!(toggle(&picks, "공모전", false).is_none());
        assert!(toggle(&picks, "장학금", true).is_none());
    }

    #[test]
    fn an_alias_of_a_negative_interest_blocks_its_chip() {
        let mut negative = interest(4, "Hackathon", "negative", "explicit");
        negative.aliases = vec!["해커톤".into()];
        let interests = [negative];
        let picks = Picks::new(&interests);
        assert!(picks.blocked("해커톤"));
        assert!(picks.blocked("hackathon"));
        assert!(!picks.blocked("공모전"));
        assert!(toggle(&picks, "해커톤", false).is_none());
    }

    #[test]
    fn only_chips_inserted_after_the_first_showing_fade_in() {
        let mut entering = Entering::default();
        entering.update(["장학금", "인턴십"]);
        // The first showing (the pane opening) fades nothing.
        assert!(!entering.animates("장학금"));
        // Picking 인턴십 inserts its children; only they fade in.
        entering.update(["장학금", "인턴십", "체험형 인턴"]);
        assert!(entering.animates("체험형 인턴"));
        assert!(!entering.animates("인턴십"));
        // A chip that stays keeps its (finished) entry.
        entering.update(["장학금", "인턴십", "체험형 인턴"]);
        assert!(entering.animates("체험형 인턴"));
        // Removed, then shown again: it enters again.
        entering.update(["장학금", "인턴십"]);
        assert!(!entering.animates("체험형 인턴"));
        entering.update(["장학금", "인턴십", "체험형 인턴"]);
        assert!(entering.animates("체험형 인턴"));
    }

    #[test]
    fn a_chip_represents_explicit_positive_interests_by_name_or_alias() {
        use super::represented;
        let mut by_name = interest(1, "장학금", "positive", "explicit");
        assert!(represented(&by_name));
        let mut by_alias = interest(2, "장학 혜택", "positive", "explicit");
        by_alias.aliases = vec!["국가장학금".into()];
        assert!(represented(&by_alias));
        assert!(!represented(&interest(
            3,
            "로봇 설계",
            "positive",
            "explicit"
        )));
        by_name.polarity = "negative".into();
        assert!(!represented(&by_name));
        assert!(!represented(&interest(4, "장학금", "positive", "learned")));
    }
}
