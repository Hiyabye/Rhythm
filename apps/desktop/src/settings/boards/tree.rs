//! The board catalog as the pane arranges it: the boards it holds, the
//! settings groups nested by parent with each one's chips, the board filter
//! and the ungrouped boards by organization.

use crate::{archive::organization_label, sidebar};
use rhythm_core::archive::model::{SourceGroup, SourceInfo};
use std::collections::{HashMap, HashSet};

/// A board the app collects itself (Cybercampus); every other board comes
/// through the signed feed.
pub(super) fn own(source: &SourceInfo) -> bool {
    sidebar::is_cybercampus(source)
}

/// Public boards arrive through the feed; the app collects only
/// Cybercampus, so only its pane has collect controls and job status.
pub(super) fn collected(sources: &[&SourceInfo]) -> bool {
    sources.iter().any(|source| own(source))
}

/// The boards a job collects: supported and subscribed.
pub(super) fn subscribed<'a>(sources: &[&'a SourceInfo]) -> Vec<&'a SourceInfo> {
    sources
        .iter()
        .copied()
        .filter(|source| source.subscribed && source.definition.supported)
        .collect()
}

/// One settings group with the boards of this extension placed in it, its
/// sub-groups and every board anywhere below it.
pub(super) struct GroupNode<'a> {
    pub(super) group: &'a SourceGroup,
    pub(super) boards: Vec<&'a SourceInfo>,
    pub(super) children: Vec<GroupNode<'a>>,
    pub(super) total: Vec<&'a SourceInfo>,
}

impl GroupNode<'_> {
    /// The effective subscriptions below the group.
    pub(super) fn on(&self) -> usize {
        self.total.iter().filter(|source| source.subscribed).count()
    }
}

/// Groups nest by `parent`; a group with no board of this extension
/// anywhere below it is left out.
pub(super) fn nodes<'a>(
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
pub(super) fn is_open(node: &GroupNode, open: &HashMap<String, bool>) -> bool {
    node.group.enabled
        && open
            .get(&node.group.id)
            .copied()
            .unwrap_or_else(|| node.total.iter().any(|source| source.selected))
}

#[derive(Clone, Copy)]
pub(super) enum ChipKind<'n, 'a> {
    Group(&'n GroupNode<'a>),
    Board(&'a SourceInfo),
}

/// One chip of a group card's picker, with the name of the group it sits
/// in (for its label) and its depth (for an open category's colour).
#[derive(Clone, Copy)]
pub(super) struct Chip<'n, 'a> {
    pub(super) kind: ChipKind<'n, 'a>,
    pub(super) parent: &'a str,
    pub(super) depth: usize,
}

impl Chip<'_, '_> {
    pub(super) fn key(&self) -> String {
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
pub(super) fn chips<'n, 'a>(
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

/// How a group card's picker lays out its chips: each chip in the flow,
/// and an open category's children on their own indented line under it,
/// labelled with the opened category's name (#742 SET-15).
pub(super) enum Line<'n, 'a> {
    Chip(Chip<'n, 'a>),
    Children {
        /// The opened category whose children these are.
        category: String,
        items: Vec<Line<'n, 'a>>,
    },
}

/// Nests the flat chip order back into lines: every chip whose depth is
/// greater than the category just seen belongs to that category's indented
/// children line.
pub(super) fn layout<'n, 'a>(chips: &[Chip<'n, 'a>]) -> Vec<Line<'n, 'a>> {
    fn take<'n, 'a>(
        chips: &[Chip<'n, 'a>],
        at: &mut usize,
        depth: usize,
        out: &mut Vec<Line<'n, 'a>>,
    ) {
        while *at < chips.len() && chips[*at].depth >= depth {
            let chip = chips[*at];
            *at += 1;
            out.push(Line::Chip(chip));
            if *at < chips.len() && chips[*at].depth > depth {
                if let ChipKind::Group(node) = chip.kind {
                    let mut items = Vec::new();
                    take(chips, at, depth + 1, &mut items);
                    out.push(Line::Children {
                        category: node.group.name.clone(),
                        items,
                    });
                }
            }
        }
    }
    let mut lines = Vec::new();
    if let Some(first) = chips.first() {
        let mut at = 0;
        take(chips, &mut at, first.depth, &mut lines);
    }
    lines
}

/// Text as the board filter compares it: without spaces and in lower case,
/// so "기계 공학" finds 기계공학과.
pub(super) fn normalize(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The boards whose name, organization or any enclosing group's name
/// contains `needle` (already normalized).
pub(super) fn matching<'a>(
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

pub(super) fn matched(source: &SourceInfo, matches: Option<&HashSet<&str>>) -> bool {
    matches.is_none_or(|matches| matches.contains(source.definition.id.as_str()))
}

pub(super) fn holds_match(node: &GroupNode, matches: Option<&HashSet<&str>>) -> bool {
    node.total.iter().any(|source| matched(source, matches))
}

/// While a filter runs, every enabled category holding a match shows open,
/// as pressing it would open it without saving anything.
pub(super) fn open_matches(
    tree: &[GroupNode],
    matches: &HashSet<&str>,
    open: &mut HashMap<String, bool>,
) {
    for node in tree {
        if node.group.enabled && holds_match(node, Some(matches)) {
            open.insert(node.group.id.clone(), true);
        }
        open_matches(&node.children, matches, open);
    }
}

/// What pressing a category chip does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Press {
    /// Opens an enabled group, with no save.
    Open,
    /// Switches the group; once that is saved the chip is open as `opening`.
    Switch { opening: bool },
}

pub(super) fn press(node: &GroupNode, open: &HashMap<String, bool>) -> Press {
    let opening = !is_open(node, open);
    if opening && node.group.enabled {
        Press::Open
    } else {
        Press::Switch { opening }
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

pub(super) fn ungrouped<'a>(sources: &[&'a SourceInfo]) -> Split<'a> {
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

/// The group node with `id` anywhere in `tree`.
pub(super) fn find<'t, 'a>(tree: &'t [GroupNode<'a>], id: &str) -> Option<&'t GroupNode<'a>> {
    tree.iter().find_map(|node| {
        if node.group.id == id {
            Some(node)
        } else {
            find(&node.children, id)
        }
    })
}
