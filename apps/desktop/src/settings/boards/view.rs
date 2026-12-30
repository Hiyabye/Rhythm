//! Drawing the pane: the collect bar, board tiles, group cards with their
//! chip pickers, and each board's status popover.

use super::{
    labels::{
        alert, category_label, feed_label, group_count, history_label, running_label,
        source_status, ARCHIVED_SKIP, COLLECT_HINT, FILTER_EMPTY, FILTER_LABEL, LOADING,
        NOT_RECEIVED, SKIPPED_NOTE, TA_DETAIL, TA_HINT, TA_SWITCH, TA_TITLE, UNSUPPORTED_NOTE,
    },
    tree::{
        chips, collected, holds_match, is_open, layout, matched, matching, nodes, normalize,
        open_matches, own, subscribed, ungrouped, Chip, ChipKind, GroupNode, Line,
    },
    BoardsEvent, SourcesPane,
};
use crate::settings::{
    cybercampus::{LoginEvent, LoginForm},
    interest_picker::Entering,
    widgets::{disclosure, group_title, popover, Group, Hint, Row},
};
use crate::states::{error_line, footnote};
use crate::{
    a11y::{self, Press as _, RevealExt as _},
    archive::organization_label,
    clock::{self, ClockFormat},
    fonts,
    icon::{icon, Name},
    motion::{self, Enter, EnterExt as _, FlipExt as _},
    reader::archive_error,
    theme::{self, radius, text::Tabular as _, Palette},
};
use gpui_kit::{
    base::{A11yDisabledExt as _, Disableable as _},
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
    archive::model::{SkippedArticle, SourceInfo, SyncMode},
    extensions::{CYBERCAMPUS, NOTICES},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// An open category's background, border and text, darker for broader
/// (`.chip.group.open[data-depth]`); the count's colour comes along.
pub(super) struct Category {
    pub(super) bg: Rgba,
    pub(super) border: Rgba,
    pub(super) text: Rgba,
    pub(super) count: Rgba,
}

pub(super) fn category_colors(depth: usize, palette: &Palette) -> Category {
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

/// The chips that fade in: only those inserted into a card
/// already shown. A card's chips appear at once the first time it shows,
/// when the pane opens or its group is switched on. Animate only items
/// added to an existing list.
#[derive(Default)]
pub(super) struct CardChips(HashMap<String, Entering<String>>);

impl CardChips {
    /// Records the chips each enabled card shows now, by card id.
    pub(super) fn update(&mut self, cards: Vec<(String, Vec<String>)>) {
        self.0
            .retain(|id, _| cards.iter().any(|(card, _)| card == id));
        for (card, keys) in cards {
            self.0.entry(card).or_default().update(keys);
        }
    }

    pub(super) fn animates(&self, card: &str, key: &str) -> bool {
        self.0
            .get(card)
            .is_some_and(|entering| entering.animates(key))
    }
}

/// A hover layer radius that draws a full pill, as `rounded_full` does.
const ROUND: Pixels = px(999.);

/// `filter: brightness(1.08)`, the hover of a lit tile or chip.
pub(super) fn brighten(color: Rgba) -> Rgba {
    let channel = |value: f32| (value * 1.08).min(1.);
    Rgba {
        r: channel(color.r),
        g: channel(color.g),
        b: channel(color.b),
        a: color.a,
    }
}

/// What the render needs besides the pane: its colours, locks and clock.
#[derive(Clone, Copy)]
struct Look {
    pub(super) palette: Palette,
    pub(super) clock: ClockFormat,
    /// Subscriptions wait.
    pub(super) switches_locked: bool,
    /// `locked`: starting a job waits too, also while one runs.
    pub(super) locked: bool,
}

impl SourcesPane {
    /// The collect bar of the Cybercampus pane.
    fn collect_bar(&self, sources: &[&SourceInfo], look: Look, cx: &mut Context<Self>) -> Div {
        let palette = look.palette;
        let count = subscribed(sources).len();
        // Both jobs sign in to eClass with the saved login.
        let blocked = look.locked || count == 0 || !self.login_saved;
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
                    .label("지금 받기")
                    .disabled(blocked)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.start_subscribed(SyncMode::Refresh, cx)
                    })),
            )
            .child(
                Button::new("collect-resources")
                    .outline()
                    .small()
                    .label("자료 모두 내려받기")
                    .disabled(blocked)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.start_subscribed(SyncMode::Resources, cx)
                    })),
            )
            .child(Hint::new("지금 받기", COLLECT_HINT).key("가져오기"))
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
                        .accessibility_label("받기 중단")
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
            .child(switch.a11y_disabled(disabled))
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
                        .test_support()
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
                        .child(motion::turning(
                            SharedString::from(format!("category-chevron-{}", node.group.id)),
                            icon(Name::DisclosureClosed).size(px(13.)),
                            expanded,
                        ))
                        .on_press(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.press_category(&id, cx)
                        }));
                button.a11y_disabled(locked).into_any_element()
            }
            ChipKind::Board(source) => {
                let on = source.selected;
                let supported = source.definition.supported;
                let index = position(catalog, source);
                let warning = alert(source);
                // The status popover asks for attention only on a failing
                // board; a healthy board needs no button beside its toggle.
                let info =
                    warning.and_then(|_| self.info(catalog, index, chip.parent, true, look, cx));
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
                    .pr(px(if info.is_some() { 2. } else { 14. }))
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
                    .child(toggle.a11y_disabled(!supported || locked))
                    .children(info)
                    .into_any_element()
            }
        }
    }

    /// Draws a group card's picker lines: chips in the card's flow, and an
    /// open category's children on their own indented line under it, with
    /// the opened category's name and a hairline before the next sibling
    /// category (#742 SET-15).
    fn chip_lines(
        &self,
        lines: Vec<Line>,
        card: &str,
        catalog: &Arc<[SourceInfo]>,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        lines
            .into_iter()
            .map(|line| match line {
                Line::Chip(chip) => {
                    let key = chip.key();
                    let element = self.chip(&chip, catalog, look, cx);
                    let item = div()
                        .id(SharedString::from(format!("chip-item-{key}")))
                        .role(Role::ListItem)
                        .flex()
                        .items_center()
                        .child(a11y::reveal("chip-unit", element));
                    let item = if self.entering.animates(card, &key) {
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
                }
                Line::Children { category, items } => {
                    let children = self.chip_lines(items, card, catalog, look, cx);
                    let label_id = SharedString::from(format!("chip-path-{card}-{category}"));
                    let row_id = SharedString::from(format!("chip-row-{card}-{category}"));
                    div()
                        .id(SharedString::from(format!(
                            "chip-children-{card}-{category}"
                        )))
                        .role(Role::ListItem)
                        .w_full()
                        .pl(px(16.))
                        .pb(px(10.))
                        .border_b_1()
                        .border_color(look.palette.line)
                        .v_flex()
                        .gap(px(8.))
                        .child(
                            a11y::label(label_id, category.clone())
                                .text_size(px(11.5))
                                .font_weight(fonts::weight(550))
                                .line_height(relative(1.4))
                                .text_color(look.palette.secondary),
                        )
                        .child(
                            div()
                                .id(row_id)
                                .role(Role::List)
                                .aria_label(category)
                                .h_flex()
                                .flex_wrap()
                                .gap(px(8.))
                                .children(children),
                        )
                        .into_any_element()
                }
            })
            .collect()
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
            let flat = chips(node, &self.shown_open, matches, 1);
            self.chip_lines(layout(&flat), &node.group.id, catalog, look, cx)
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
                            .aria_level(2)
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
                    vec![("서버가 마지막으로 가져온 때", date(&feed.last_success_at))],
                    &palette,
                )),
            None => body.child(a11y::text_node(div(), NOT_RECEIVED)),
        }
    } else {
        let rows = vec![
            ("마지막 시도", date(&source.last_attempt)),
            ("마지막 성공", date(&source.last_success)),
        ];
        body.child(a11y::label(
            "board-state",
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
                            .label("지금 받기")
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
    body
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
                .test_support()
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
/// each named by its title with 원문 열기.
fn skipped(body: Div, source: &SourceInfo, look: Look, pane: &WeakEntity<SourcesPane>) -> Div {
    let palette = look.palette;
    let shown = source.skipped.len();
    body.child(
        // `.popover-subtitle`
        a11y::heading(
            "skipped-title",
            4,
            format!("가져오지 못한 공지 {}개", source.skipped_count),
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
            .test_support()
            .role(Role::List)
            .v_flex()
            .gap(px(4.))
            .mt(px(6.))
            .children(source.skipped.iter().enumerate().map(|(index, item)| {
                let url = item.url.clone();
                let pane = pane.clone();
                let title = skipped_title(item);
                let status = if item.archived {
                    ARCHIVED_SKIP.to_owned()
                } else {
                    archive_error(&item.reason)
                };
                div()
                    .id(("skipped-item", index))
                    .test_support()
                    .role(Role::ListItem)
                    .aria_label(format!("{title} · {status}"))
                    .v_flex()
                    .gap(px(1.))
                    .child(
                        div().h_flex().child(
                            Button::new(("skipped-open", index))
                                .link()
                                .label(format!("{title} 원문 열기"))
                                .child(icon(Name::External).size(px(14.)))
                                .on_click(move |_, _, cx| {
                                    let _ =
                                        pane.update(cx, |this, cx| this.open_original(&url, cx));
                                }),
                        ),
                    )
                    .child(div().text_color(palette.secondary).child(status))
            })),
    )
    .when(source.skipped_count > shown as u64, |body| {
        body.child(footnote(format!("최근 {shown}개만 표시합니다."), &palette))
    })
}

/// A skipped notice's title; rows recorded before schema 50 have none and
/// keep their number.
fn skipped_title(item: &SkippedArticle) -> String {
    let title = item.title.trim();
    if title.is_empty() {
        format!("공지 {}", item.external_id)
    } else {
        title.to_owned()
    }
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
        let cybercampus = self.extension == CYBERCAMPUS;
        // #742 C5: 계정 comes before 강의 공지 on the Cybercampus pane.
        let login = (cybercampus && collected(&sources)).then(|| {
            let login = self
                .login
                .get_or_insert_with(|| {
                    let sources = cx.entity();
                    let login = cx.new(|cx| LoginForm::new(&sources, window, cx));
                    cx.subscribe(&login, |this, _, event: &LoginEvent, cx| {
                        if event.saved {
                            this.refresh(false, cx).detach();
                            cx.emit(BoardsEvent::Changed);
                        }
                        cx.emit(BoardsEvent::Notice(event.notice.clone()));
                    })
                    .detach();
                    // Redraws only on a change: the form observes
                    // this pane, so an unconditional notify would
                    // bounce between the two for ever.
                    cx.observe(&login, |this, login, cx| {
                        let saved = login.read(cx).saved();
                        if this.login_saved != saved {
                            this.login_saved = saved;
                            cx.notify();
                        }
                    })
                    .detach();
                    login
                })
                .clone();
            a11y::reveal(format!("source-login-{}", self.extension), login)
        });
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
                let grid = a11y::reveal(
                    format!("source-grid-{organization}"),
                    self.grid(&catalog, members, organization, "board-grid", look, cx),
                );
                if cybercampus {
                    // The page and the lit 강의 공지 tile name it already.
                    return vec![grid];
                }
                vec![
                    a11y::reveal(
                        format!("source-title-{organization}"),
                        group_title(organization_label(organization).to_owned(), None)
                            // `.board-group + .settings-group-title`
                            .when(index == 0 && !cards.is_empty(), |title| title.mt(px(22.))),
                    ),
                    grid,
                ]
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
                    .child(
                        footnote(UNSUPPORTED_NOTE, crate::theme::palette(cx))
                            .mt(px(8.))
                            .mx(px(4.)),
                    )
                    .children(body),
                px(0.),
            )
        });
        let collect_bar = collected(&sources).then(|| self.collect_bar(&sources, look, cx));
        // The TA setting sits under 계정 and above the collect bar; it is
        // always available while Cybercampus is on, even without a saved login.
        let (ta_title, ta_row) = if cybercampus {
            let ta = self.ta_courses.unwrap_or(false);
            (
                Some(group_title(TA_TITLE, Some(Hint::new(TA_TITLE, TA_HINT)))),
                Some(
                    Group::new("cybercampus-ta").row(
                        Row::new(TA_SWITCH).detail(TA_DETAIL).control(
                            Switch::new("cybercampus-ta")
                                .checked(ta)
                                .disabled(
                                    self.ta_busy
                                        || self.ta_courses.is_none()
                                        || self.loading
                                        || !self.enabled,
                                )
                                .accessibility_label(TA_SWITCH)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.set_ta_courses(*checked, cx)
                                })),
                        ),
                    ),
                ),
            )
        } else {
            (None, None)
        };
        let unsupported_open = self.unsupported_open;
        div()
            .id(SharedString::from(format!(
                "source-manager-{}",
                self.extension
            )))
            .role(Role::Group)
            .aria_label("구독 관리")
            .v_flex()
            .when_some(login, |pane, login| pane.section("source-login", login))
            .when_some(ta_title, |pane, title| pane.child(title))
            .when_some(ta_row, |pane, row| pane.section("cybercampus-ta", row))
            .when_some(collect_bar, |pane, bar| pane.section("source-collect", bar))
            .when_some(self.error.clone(), |pane, error| {
                pane.section(
                    "source-error",
                    error_line("source-error", error, None, &palette),
                )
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
                            format!("지원하지 않는 게시판 {unsupported_count}개"),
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
