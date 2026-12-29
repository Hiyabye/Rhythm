//! Agenda rows shared by the calendar's day panel and Today's week pane.

use crate::theme::text::Tabular as _;
use crate::{
    a11y, motion,
    theme::{radius, Palette},
};
use gpui_kit::{component::StyledExt as _, prelude::FluentBuilder as _, *};

#[derive(Clone, Copy)]
pub(crate) enum EntryKind {
    Task,
    Todo,
    Academic,
    Notice,
}

impl EntryKind {
    /// Tie order when two entries of one day share a time: tasks, then
    /// todos, then academic events, then notice dates.
    pub(crate) fn rank(self) -> u8 {
        match self {
            Self::Task => 0,
            Self::Todo => 1,
            Self::Academic => 2,
            Self::Notice => 3,
        }
    }

    pub(crate) fn color(self, palette: &Palette) -> Rgba {
        match self {
            Self::Task => palette.accent,
            Self::Todo => palette.text_2,
            Self::Academic => palette.secondary,
            Self::Notice => palette.muted,
        }
    }

    pub(crate) fn bar(self, palette: &Palette) -> Div {
        let color = self.color(palette);
        let bar = div().w(px(3.)).flex_shrink_0().self_stretch();
        match self {
            Self::Task | Self::Todo => bar.w(px(2.)).rounded(px(1.)).bg(color),
            Self::Academic => bar.border_l_1().border_r_1().border_color(color),
            Self::Notice => bar.w(px(2.)).relative().overflow_hidden().child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .v_flex()
                    .gap(px(3.))
                    .children((0..12).map(|_| div().h(px(3.)).bg(color))),
            ),
        }
    }

    pub(crate) fn mark(self, label: String, palette: &Palette) -> Div {
        div()
            .px_1()
            .rounded(px(4.))
            .text_size(px(11.))
            .line_height(px(16.))
            .font_weight(FontWeight::SEMIBOLD)
            .tabular()
            .bg(palette.soft)
            .text_color(match self {
                Self::Notice => palette.secondary,
                _ => self.color(palette),
            })
            .child(label)
    }
}

/// Where an agenda row sorts within its day: a finished todo last, then by
/// its wall-clock time (a date-only or untimed row after every timed one),
/// then by kind. The order is the same on 오늘 and in the calendar's day panel.
pub(crate) fn order_key(done: bool, time: Option<&str>, kind: EntryKind) -> (bool, bool, u32, u8) {
    let minutes = time.and_then(|time| {
        let bytes = time.as_bytes();
        if bytes.len() < 5 || bytes[2] != b':' {
            return None;
        }
        let hour = time[..2].parse::<u32>().ok()?;
        let minute = time[3..5].parse::<u32>().ok()?;
        (hour < 24 && minute < 60).then_some(hour * 60 + minute)
    });
    (done, minutes.is_none(), minutes.unwrap_or(0), kind.rank())
}

pub(crate) struct EntryRow<'a> {
    pub(crate) kind: EntryKind,
    pub(crate) mark: Option<String>,
    pub(crate) title: &'a str,
    pub(crate) meta: String,
    pub(crate) unread: bool,
}

impl EntryRow<'_> {
    /// The row, a button when it has a `focus` handle (one its view keeps,
    /// so focus can return to the row after the reader it opens).
    pub(crate) fn render(
        self,
        id: impl Into<ElementId>,
        palette: &Palette,
        focus: Option<&FocusHandle>,
    ) -> crate::a11y::Node {
        div()
            .id(id)
            .test_support()
            .flex()
            .items_stretch()
            .flex_1()
            .min_w_0()
            .gap_2()
            .px(px(6.))
            .py(px(5.))
            .rounded(radius::ROW)
            .when_some(focus, |button, focus| {
                let label = match &self.mark {
                    Some(mark) => format!("{mark} {}", self.title),
                    None => self.title.to_owned(),
                };
                button
                    .cursor_pointer()
                    .track_focus(focus)
                    .role(Role::Button)
                    .aria_label(label)
                    .when(!self.meta.is_empty(), |button| {
                        button.aria_description(self.meta.clone())
                    })
                    .relative()
                    .child(motion::hover_layer("hover", palette.hover, radius::ROW))
                    .focus_visible(|button| a11y::focus_ring(button, palette.accent))
            })
            .child(self.kind.bar(palette))
            .child(
                div()
                    .v_flex()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1()
                            .when_some(self.mark, |title, mark| {
                                title.child(self.kind.mark(mark, palette).flex_shrink_0())
                            })
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .min_w_0()
                                    .max_w_full()
                                    .whitespace_normal()
                                    .line_clamp(2)
                                    .text_ellipsis()
                                    .when(self.unread, |title| {
                                        title.font_weight(crate::fonts::weight(650))
                                    })
                                    .child(self.title.to_owned()),
                            ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .max_w_full()
                            .text_size(px(11.5))
                            .text_color(palette.secondary)
                            .truncate()
                            .child(self.meta),
                    ),
            )
    }
}
