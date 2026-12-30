//! The settings panes share these building blocks:
//! group titles and groups (`.settings-group-title`, `.settings-group`),
//! rows (`.settings-row`, `.row-label`, `.row-detail`, `.stacked`), the ⓘ
//! explanation (`Hint`, a light-dismiss popover named "<title> 설명"), the
//! segmented control (`.segmented`).

use crate::{
    a11y::{self, Press as _},
    fonts,
    icon::{icon, Name},
    motion::{self, GlideTargetExt as _, HoverTextColorExt as _},
    theme::{self, radius, Palette},
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        popover::Popover,
        searchable_list::SearchableListItem,
        select::{Select, SelectState},
        Selectable as _, Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use std::rc::Rc;

/// The pane's heading (`.pane-title`), the settings page's `h1` (#742 D7),
/// focusable but never a tab stop, for a pane opened from elsewhere.
pub(crate) fn pane_title(title: &'static str, focus: &FocusHandle) -> impl IntoElement {
    theme::text::PANE_TITLE
        .apply(a11y::heading("settings-pane-title", 1, title).track_focus(focus))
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
    group_heading_keyed(&title.clone(), title, hint, focus)
}

/// [`group_heading`] whose element ID comes from `key`, not the title, so
/// a renamed title keeps its ID (#742).
pub(crate) fn group_heading_keyed(
    key: &str,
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
                .id(SharedString::from(format!("group-title-{key}")))
                .test_support()
                .when_some(focus, |heading, focus| heading.track_focus(focus))
                // Under the pane title, the settings page's `h1`.
                .role(Role::Heading)
                .aria_level(2)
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
    /// The element ID's key, when it is not the label.
    key: Option<SharedString>,
    hint: Option<Hint>,
    /// Controls drawn on the title line, beside the label and its hint.
    title_controls: Vec<AnyElement>,
    /// Each `.row-detail` line, and how it is drawn.
    details: Vec<DetailLine>,
    controls: Vec<AnyElement>,
    stacked: bool,
    /// The label and lines drawn faded (`.dimmed`): the row works but has
    /// little to show yet. Its controls keep their strength.
    dimmed: bool,
}

impl Row {
    pub(crate) fn new(label: impl Into<SharedString>) -> Self {
        Self {
            lead: None,
            label: label.into(),
            key: None,
            hint: None,
            title_controls: Vec::new(),
            details: Vec::new(),
            controls: Vec::new(),
            stacked: false,
            dimmed: false,
        }
    }

    /// Keys the element ID on `key`, not the label, so a renamed row keeps
    /// its ID (#742).
    pub(crate) fn key(mut self, key: impl Into<SharedString>) -> Self {
        self.key = Some(key.into());
        self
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
        self.details
            .push(DetailLine::new(detail.into(), DetailKind::Normal));
        self
    }

    /// A detail line in the danger color (`.row-detail.error-text`).
    pub(crate) fn error_detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.details
            .push(DetailLine::new(detail.into(), DetailKind::Error));
        self
    }

    /// A detail line in the mono face, such as a full command.
    pub(crate) fn mono_detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.details
            .push(DetailLine::new(detail.into(), DetailKind::Mono));
        self
    }

    pub(crate) fn control(mut self, control: impl IntoElement) -> Self {
        self.controls.push(control.into_any_element());
        self
    }

    /// A control beside the label on the title line (#742 B21).
    pub(crate) fn title_control(mut self, control: impl IntoElement) -> Self {
        self.title_controls.push(control.into_any_element());
        self
    }

    /// Fades the label and its lines, as for a feature that needs another
    /// one turned on first (#742 D7).
    pub(crate) fn dimmed(mut self) -> Self {
        self.dimmed = true;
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
            .id(SharedString::from(format!(
                "row-{}",
                self.key.as_ref().unwrap_or(&self.label)
            )))
            .flex_1()
            .min_w_0()
            .v_flex()
            .when(self.dimmed, |label| label.opacity(DIMMED))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(2.))
                    .text_size(px(13.))
                    .font_weight(fonts::weight(500))
                    .text_color(palette.text)
                    .child(a11y::label("row-label", self.label))
                    .children(self.hint)
                    .children(self.title_controls),
            )
            .children(self.details.into_iter().enumerate().map(|(index, line)| {
                let rendered = match line.kind {
                    DetailKind::Mono => mono_detail(line.text.clone(), palette),
                    kind => detail(line.text.clone(), kind == DetailKind::Error, palette),
                };
                rendered
                    .id(("row-detail", index))
                    .test_support()
                    .role(Role::Label)
                    .aria_value(line.text)
            }));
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

/// The opacity of a dimmed row's label and lines.
const DIMMED: f32 = 0.5;

/// One detail line's text and how it is drawn.
struct DetailLine {
    text: SharedString,
    kind: DetailKind,
}

impl DetailLine {
    fn new(text: SharedString, kind: DetailKind) -> Self {
        Self { text, kind }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DetailKind {
    Normal,
    Error,
    Mono,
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

/// A `.row-detail` line in the mono face (11 px, as the code lines of
/// hints and the model folder).
fn mono_detail(line: SharedString, palette: &Palette) -> Div {
    div()
        .mt(px(2.))
        .font_family(fonts::MONO)
        .text_size(px(11.))
        .line_height(relative(1.7))
        .text_color(palette.secondary)
        .child(line)
}

/// A `<details>` summary (`.manual-update-steps>summary`): a fit-content
/// toggle with the disclosure marker, `secondary` until hovered (an eased
/// `motion` hover). A caller may restyle it, as 고급 does for
/// `.advanced>summary`.
pub(crate) fn disclosure(
    id: &'static str,
    label: impl Into<SharedString>,
    open: bool,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let palette = theme::palette(cx);
    let label = label.into();
    let group = SharedString::from(format!("disclosure-{id}"));
    div()
        .id(id)
        .tab_index(0)
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_expanded(open)
        .relative()
        .h_flex()
        .items_center()
        .py(px(2.))
        .rounded(px(4.))
        .cursor_pointer()
        .text_size(px(12.))
        .text_color(palette.secondary)
        .focus_visible(|summary| a11y::focus_ring(summary, palette.accent).text_color(palette.text))
        // No fill: the layer only tracks the pointer for the eased text color.
        .child(motion::hover_layer("hover", transparent_black(), px(4.)).group(group.clone()))
        .child(
            div()
                .h_flex()
                .items_center()
                .gap(px(4.))
                .child(motion::turning(
                    "disclosure-marker",
                    icon(Name::DisclosureClosed).size(px(10.)),
                    open,
                ))
                .child(label)
                .hover_text_color(group, palette.text),
        )
        .on_press(on_toggle)
}

/// A row's explanation opens from an ⓘ button named "<label> 설명"
/// that opens a 300 px popover, centred under it or, `leading`, opening to
/// its right. Escape and an outside click close it.
#[derive(IntoElement)]
pub(crate) struct Hint {
    label: SharedString,
    /// The element IDs' key, when it is not the label.
    key: Option<SharedString>,
    text: SharedString,
    code: Option<SharedString>,
    leading: bool,
}

impl Hint {
    pub(crate) fn new(label: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            key: None,
            text: text.into(),
            code: None,
            leading: false,
        }
    }

    /// Opens the popover to the right, its left edge under the button: for
    /// the ⓘ beside a page or section title, where a centred popover would
    /// hang over the sidebar (#766).
    pub(crate) fn leading(mut self) -> Self {
        self.leading = true;
        self
    }

    /// Keys the element IDs on `key`, not the label, so a renamed hint keeps
    /// them (#742).
    pub(crate) fn key(mut self, key: impl Into<SharedString>) -> Self {
        self.key = Some(key.into());
        self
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
        let key = self.key.unwrap_or_else(|| self.label.clone());
        let (text, code) = (self.text, self.code);
        popover(SharedString::from(format!("hint-{key}")), false, &palette)
            .when(self.leading, |popover| popover.anchor(Anchor::TopLeft))
            .trigger(
                Button::new(SharedString::from(format!("hint-button-{key}")))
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
                    .test_support()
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

impl<T> Choice<T> {
    /// One choice with a title built at runtime (an older saved value).
    pub(crate) fn owned(value: T, title: impl Into<SharedString>) -> Self {
        Self {
            value,
            title: title.into(),
        }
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
