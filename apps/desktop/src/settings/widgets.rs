//! The settings panes share these building blocks:
//! group titles and groups (`.settings-group-title`, `.settings-group`),
//! rows (`.settings-row`, `.row-label`, `.row-detail`, `.stacked`), the ⓘ
//! explanation (`Hint`, a light-dismiss popover named "<title> 설명"), the
//! segmented control (`.segmented`) and the switch row.

use crate::{
    a11y::{self, Press as _},
    fonts,
    icon::{icon, Name},
    motion::{self, GlideTargetExt as _},
    theme::{self, radius, Palette},
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        popover::Popover,
        searchable_list::SearchableListItem,
        select::{Select, SelectState},
        switch::Switch,
        Selectable as _, Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use std::rc::Rc;

/// The pane's heading (`.pane-title`, an `h2` under the page's 설정),
/// focusable but never a tab stop, for a pane opened from elsewhere.
pub(crate) fn pane_title(title: &'static str, focus: &FocusHandle) -> impl IntoElement {
    theme::text::PANE_TITLE
        .apply(a11y::heading("settings-pane-title", 2, title).track_focus(focus))
        .mt(px(2.))
        .mb(px(18.))
}

/// A group's title (`.settings-group-title`), with its explanation.
pub(crate) fn group_title(title: impl Into<SharedString>, hint: Option<Hint>) -> Div {
    group_heading(title, hint, None)
}

/// A group's title whose heading can take focus (never a tab stop),
/// for a page that opens on it.
pub(crate) fn group_heading(
    title: impl Into<SharedString>,
    hint: Option<Hint>,
    focus: Option<&FocusHandle>,
) -> Div {
    let title = title.into();
    div()
        .h_flex()
        .items_center()
        .gap(px(2.))
        .mt(px(26.))
        .mb(px(8.))
        .ml(px(4.))
        .child(
            div()
                .id(SharedString::from(format!("group-title-{title}")))
                .test_support()
                .when_some(focus, |heading, focus| heading.track_focus(focus))
                .role(Role::Heading)
                .aria_level(3)
                .aria_label(title.clone())
                .text_size(px(13.))
                .font_weight(fonts::weight(650))
                .child(title),
        )
        .children(hint)
}

/// One `.settings-group`: a card of rows split by hairlines.
#[derive(IntoElement)]
pub(crate) struct Group {
    /// Unique among the groups of a pane: it keys the group's rows (and the
    /// units that scroll them into view, which must not share state).
    id: SharedString,
    rows: Vec<AnyElement>,
    /// Exposed as a list of this name, each row an item (`<ul aria-label>`).
    list: Option<SharedString>,
}

impl Group {
    pub(crate) fn new(id: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            rows: Vec::new(),
            list: None,
        }
    }

    pub(crate) fn list(mut self, label: impl Into<SharedString>) -> Self {
        self.list = Some(label.into());
        self
    }

    pub(crate) fn row(mut self, row: impl IntoElement) -> Self {
        self.rows.push(row.into_any_element());
        self
    }

    pub(crate) fn rows(mut self, rows: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.rows
            .extend(rows.into_iter().map(IntoElement::into_any_element));
        self
    }
}

impl RenderOnce for Group {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = theme::palette(cx);
        let list = self.list;
        let listed = list.is_some();
        div()
            .id(SharedString::from(format!("group-{}", self.id)))
            .when_some(list, |group, label| {
                group.role(Role::List).aria_label(label)
            })
            .v_flex()
            .bg(palette.pane)
            .border_1()
            .border_color(palette.line)
            .rounded(radius::CARD)
            .children(self.rows.into_iter().enumerate().map(move |(index, row)| {
                // Each row is scrolled into view as keyboard focus reaches it.
                a11y::reveal(
                    ("row-unit", index),
                    div()
                        .id(("row", index))
                        .when(listed, |row| row.role(Role::ListItem))
                        .when(index > 0, |row| row.border_t_1().border_color(palette.line))
                        .child(row),
                )
            }))
    }
}

/// One `.settings-row`: the label with its explanation and detail lines,
/// then the controls beside it, or under it when stacked or out of room.
#[derive(IntoElement)]
pub(crate) struct Row {
    lead: Option<AnyElement>,
    label: SharedString,
    hint: Option<Hint>,
    /// Each `.row-detail` line, and whether it is an `.error-text` one.
    details: Vec<(SharedString, bool)>,
    controls: Vec<AnyElement>,
    stacked: bool,
}

impl Row {
    pub(crate) fn new(label: impl Into<SharedString>) -> Self {
        Self {
            lead: None,
            label: label.into(),
            hint: None,
            details: Vec::new(),
            controls: Vec::new(),
            stacked: false,
        }
    }

    /// A mark before the label, such as 정보's beat.
    pub(crate) fn lead(mut self, lead: impl IntoElement) -> Self {
        self.lead = Some(lead.into_any_element());
        self
    }

    pub(crate) fn hint(mut self, hint: Hint) -> Self {
        self.hint = Some(hint);
        self
    }

    /// A `.row-detail` line under the label; rows may carry several.
    pub(crate) fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.details.push((detail.into(), false));
        self
    }

    /// A detail line in the danger color (`.row-detail.error-text`).
    pub(crate) fn error_detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.details.push((detail.into(), true));
        self
    }

    pub(crate) fn control(mut self, control: impl IntoElement) -> Self {
        self.controls.push(control.into_any_element());
        self
    }

    /// `.settings-row.stacked`: the controls go under the label.
    pub(crate) fn stacked(mut self) -> Self {
        self.stacked = true;
        self
    }
}

impl RenderOnce for Row {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = theme::palette(cx);
        // The label and detail lines are named nodes, so VoiceOver reads
        // them beside the controls; the ID keeps them apart between rows.
        let label = div()
            .id(SharedString::from(format!("row-{}", self.label)))
            .flex_1()
            .min_w_0()
            .v_flex()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(2.))
                    .text_size(px(13.))
                    .font_weight(fonts::weight(500))
                    .text_color(palette.text)
                    .child(a11y::label("row-label", self.label))
                    .children(self.hint),
            )
            .children(
                self.details
                    .into_iter()
                    .enumerate()
                    .map(|(index, (line, error))| {
                        detail(line.clone(), error, palette)
                            .id(("row-detail", index))
                            .test_support()
                            .role(Role::Label)
                            .aria_value(line)
                    }),
            );
        let controls = self.controls;
        div().px(px(14.)).map(|row| {
            if self.stacked {
                row.v_flex()
                    .gap(px(8.))
                    .py(px(12.))
                    .child(label)
                    .children(controls)
            } else {
                row.h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.))
                    .min_h(px(46.))
                    .py(px(8.))
                    .children(self.lead)
                    // Reserve space for the label when choosing which controls fit.
                    .child(label.flex_basis(px(160.)).max_w_full())
                    // Move the controls together before wrapping them individually.
                    .when(!controls.is_empty(), |row| {
                        row.child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(10.))
                                .max_w_full()
                                .flex_wrap()
                                .children(controls),
                        )
                    })
            }
        })
    }
}

/// A `.row-detail` line.
pub(super) fn detail(line: SharedString, error: bool, palette: &Palette) -> Div {
    div()
        .mt(px(2.))
        .text_size(px(12.))
        .line_height(relative(1.5))
        .text_color(if error {
            palette.danger
        } else {
            palette.secondary
        })
        .child(line)
}

/// A titled row with its explanation line and switch.
pub(crate) fn switch_row(
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    switch: Switch,
) -> Row {
    Row::new(title).detail(detail).control(switch)
}

/// A `<details>` summary (`.manual-update-steps>summary`): a fit-content
/// toggle with the disclosure marker, `secondary` until hovered. A caller
/// may restyle it, as 고급 does for `.advanced>summary`.
pub(crate) fn disclosure(
    id: &'static str,
    label: impl Into<SharedString>,
    open: bool,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let palette = theme::palette(cx);
    let label = label.into();
    div()
        .id(id)
        .tab_index(0)
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_expanded(open)
        .h_flex()
        .items_center()
        .gap(px(4.))
        .py(px(2.))
        .rounded(px(4.))
        .cursor_pointer()
        .text_size(px(12.))
        .text_color(palette.secondary)
        .hover(|summary| summary.text_color(palette.text))
        .focus_visible(|summary| a11y::focus_ring(summary, palette.accent).text_color(palette.text))
        .child(
            icon(if open {
                Name::DisclosureOpen
            } else {
                Name::DisclosureClosed
            })
            .size(px(10.)),
        )
        .child(label)
        .on_press(on_toggle)
}

/// `.archive-error` (`role="alert"`), announced at once.
pub(crate) fn error_line(
    id: &'static str,
    error: impl Into<SharedString>,
    palette: &Palette,
) -> a11y::Live {
    a11y::alert(id, error)
        .py(px(10.))
        .text_size(px(12.))
        .line_height(relative(1.8))
        .text_color(palette.danger)
}

/// An element whose accessibility node is marked disabled while `disabled`
/// holds, as a disabled `<button>` or `aria-disabled` is announced. GPUI's
/// `div` has no such setter (gpui-base keeps its own wrapper private), so
/// this wraps the finished element without adding a layout, focus or
/// accessibility node.
pub(crate) struct A11yDisabled<E> {
    inner: E,
    disabled: bool,
}

pub(crate) fn a11y_disabled<E: Element>(inner: E, disabled: bool) -> A11yDisabled<E> {
    A11yDisabled { inner, disabled }
}

impl<E: Element> Element for A11yDisabled<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.inner.id()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.inner.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.inner.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.inner
            .prepaint(id, inspector, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner
            .paint(id, inspector, bounds, layout, prepaint, window, cx)
    }

    fn a11y_role(&self) -> Option<Role> {
        self.inner.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.inner.write_a11y_info(node);
        if self.disabled {
            node.set_disabled();
        }
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        self.inner.a11y_synthetic_children(prepaint, builder);
    }
}

/// The footnote under a pane or a step list (`.footnote`).
pub(crate) fn footnote(text: impl Into<SharedString>, cx: &App) -> a11y::Node {
    a11y::text_node(
        div()
            .mt(px(12.))
            .text_size(px(11.5))
            .line_height(relative(1.7))
            .text_color(theme::palette(cx).muted),
        text,
    )
}

/// A row's explanation opens from an ⓘ button named "<label> 설명"
/// that opens a 300 px popover. Escape and an outside
/// click close it.
#[derive(IntoElement)]
pub(crate) struct Hint {
    label: SharedString,
    text: SharedString,
    code: Option<SharedString>,
}

impl Hint {
    pub(crate) fn new(label: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            text: text.into(),
            code: None,
        }
    }

    /// A code-styled line under the text (`.popover-code`), such as a path.
    pub(crate) fn code(mut self, code: impl Into<SharedString>) -> Self {
        self.code = Some(code.into());
        self
    }
}

impl RenderOnce for Hint {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = *theme::palette(cx);
        let name = SharedString::from(format!("{} 설명", self.label));
        let (text, code) = (self.text, self.code);
        popover(
            SharedString::from(format!("hint-{}", self.label)),
            false,
            &palette,
        )
        .trigger(
            Button::new(SharedString::from(format!("hint-button-{}", self.label)))
                .ghost()
                .xsmall()
                .compact()
                .rounded(px(11.))
                .text_color(palette.muted)
                .icon(icon(Name::Info).size(px(15.)))
                .accessibility_label(name),
        )
        .content(move |_, _, _| {
            // A named node, so VoiceOver reads the explanation.
            let note = match &code {
                Some(code) => format!("{text} {code}"),
                None => text.to_string(),
            };
            div()
                .id("hint-text")
                .role(Role::Note)
                .aria_label(note)
                .v_flex()
                .child(text.clone())
                .when_some(code.clone(), |content, code| {
                    content.child(
                        div()
                            .mt(px(6.))
                            .px(px(8.))
                            .py(px(6.))
                            .rounded(radius::ROW)
                            .bg(palette.pane)
                            .font_family(fonts::MONO)
                            .text_size(px(11.))
                            .text_color(palette.secondary)
                            .child(code),
                    )
                })
        })
    }
}

/// A light-dismiss popover under its button, 300 px, or
/// 360 px when `wide` (the board status popovers).
pub(crate) fn popover(id: impl Into<ElementId>, wide: bool, palette: &Palette) -> Popover {
    Popover::new(id)
        .anchor(Anchor::TopCenter)
        .w(px(if wide { 360. } else { 300. }))
        .px(px(14.))
        .py(px(12.))
        .bg(palette.surface)
        .border_color(palette.line_strong)
        .rounded(radius::CARD)
        .text_size(px(12.))
        .line_height(relative(1.65))
        .text_color(palette.text_2)
}

/// One choice of a segmented control.
pub(crate) struct Segment<T> {
    pub(crate) value: T,
    pub(crate) label: &'static str,
    pub(crate) icon: Option<Name>,
}

/// A segmented control (`.segmented`): a group named `label` whose buttons
/// are toggles, the current one pressed.
pub(crate) fn segmented<T: Copy + PartialEq + 'static>(
    id: &'static str,
    label: &'static str,
    segments: &[Segment<T>],
    current: Option<T>,
    disabled: bool,
    on_pick: impl Fn(&T, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let palette = theme::palette(cx);
    let on_pick = Rc::new(on_pick);
    let glide = SharedString::from(format!("segmented-{id}"));
    div()
        .id(id)
        .role(Role::Group)
        .aria_label(label)
        .h_flex()
        .flex_shrink_0()
        .gap(px(2.))
        .p(px(2.))
        .border_1()
        .border_color(palette.line)
        .rounded(px(7.))
        .bg(palette.sidebar)
        // The thumb, gliding to the current segment.
        .child(
            motion::glide(glide.clone())
                .bg(palette.surface)
                .rounded(px(5.)),
        )
        .children(segments.iter().enumerate().map(|(index, segment)| {
            let selected = current == Some(segment.value);
            let value = segment.value;
            let on_pick = on_pick.clone();
            Button::new((id, index))
                .ghost()
                .small()
                .label(segment.label)
                .when_some(segment.icon, |button, name| {
                    button.icon(icon(name).size(px(15.)))
                })
                .selected(selected)
                .toggled(selected)
                .disabled(disabled)
                .min_h(px(24.))
                .px(px(10.))
                .rounded(px(5.))
                .text_size(px(12.))
                .map(|button| {
                    if selected {
                        // The thumb paints the selected background.
                        button.bg(transparent_black()).text_color(palette.accent)
                    } else {
                        button.text_color(palette.secondary)
                    }
                })
                .on_click(move |_, window, cx| on_pick(&value, window, cx))
                .glide_target(glide.clone(), index, selected)
        }))
}

/// One choice of a settings select (an `<option>`): the stored value and its
/// label.
#[derive(Clone, PartialEq)]
pub(crate) struct Choice<T> {
    value: T,
    title: SharedString,
}

impl<T: Copy> Choice<T> {
    pub(crate) fn list(choices: &[(T, &'static str)]) -> Vec<Self> {
        choices
            .iter()
            .map(|(value, title)| Self {
                value: *value,
                title: (*title).into(),
            })
            .collect()
    }
}

impl<T: Clone + PartialEq> SearchableListItem for Choice<T> {
    type Value = T;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &T {
        &self.value
    }
}

/// Points a settings select at the stored value, also after a refused save;
/// not while a save runs, which would show the old value until it ends.
pub(crate) fn sync_select<T: Clone + PartialEq + 'static>(
    state: &Entity<SelectState<Vec<Choice<T>>>>,
    current: &T,
    busy: bool,
    window: &mut Window,
    cx: &mut App,
) {
    if !busy && state.read(cx).selected_value() != Some(current) {
        state.update(cx, |state, cx| {
            state.set_selected_value(current, window, cx)
        });
    }
}

/// A row's trailing select at a fixed width, right-aligned. The select
/// fills its parent, so the parent sets its width (and its list's).
pub(crate) fn trailing_select<T: Clone + PartialEq + 'static>(
    state: &Entity<SelectState<Vec<Choice<T>>>>,
    width: Pixels,
    label: &'static str,
    disabled: bool,
) -> impl IntoElement {
    div().flex_none().w(width).child(
        Select::new(state)
            .small()
            .w_full()
            .menu_width(width)
            .accessibility_label(label)
            .disabled(disabled),
    )
}
