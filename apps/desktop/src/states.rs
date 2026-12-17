//! The states every page draws the same way (#742): an empty list, an
//! error with its 다시 시도, a loading line, a footnote, a section heading
//! with its count, and the readers' way back to their list. Pages keep
//! their own words; this module keeps the look.

use crate::{
    a11y,
    icon::{icon, Name},
    settings::widgets::Hint,
    theme::{
        text::{self, Tabular as _},
        Palette,
    },
};
use gpui_kit::{
    component::{
        button::{Button, ButtonVariants as _},
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};

/// The one label of every retry button.
pub(crate) const RETRY: &str = "다시 시도";

/// The title of both readers (a notice's, a mail's subject).
pub(crate) const READER_TITLE: text::Type = text::PANE_TITLE;

/// The label of the readers' back button (the notice and mail readers).
pub(crate) const BACK: &str = "목록으로 돌아가기";

/// A page with nothing to list (`.empty-state`): the page's icon above a
/// centred heading (`h2`), an optional line of at most 360 px and an
/// optional action. The heading's id is `<id>-title` and the line's
/// `<id>-text`.
pub(crate) fn empty_state(
    id: &'static str,
    icon: Name,
    title: impl Into<SharedString>,
) -> EmptyState {
    EmptyState {
        id,
        icon,
        title: title.into(),
        line: None,
        action: None,
        focus: None,
    }
}

#[derive(IntoElement)]
pub(crate) struct EmptyState {
    id: &'static str,
    icon: Name,
    title: SharedString,
    line: Option<Line>,
    action: Option<AnyElement>,
    focus: Option<FocusHandle>,
}

enum Line {
    Text(SharedString),
    /// A failed first read in the empty state's place: an error line with
    /// its 다시 시도.
    Error(ElementId, SharedString, Box<Button>),
}

impl EmptyState {
    /// The line under the title.
    pub(crate) fn line(mut self, text: impl Into<SharedString>) -> Self {
        self.line = Some(Line::Text(text.into()));
        self
    }

    /// The line under the title as an [`error_line`] named `id` with its
    /// [`retry`] (a failed first read shown in the empty state's place).
    pub(crate) fn error(
        mut self,
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
        retry: Button,
    ) -> Self {
        self.line = Some(Line::Error(id.into(), text.into(), Box::new(retry)));
        self
    }

    pub(crate) fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }

    /// Lets the heading take focus (never a tab stop), for a page that
    /// opens on it.
    pub(crate) fn focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = crate::theme::palette(cx);
        fn line_style<E: Styled>(line: E, palette: &Palette) -> E {
            line.max_w(px(360.))
                .text_center()
                .text_size(text::BODY.size)
                .line_height(relative(1.7))
                .text_color(palette.secondary)
        }
        let id = self.id;
        div()
            .v_flex()
            .items_center()
            .justify_center()
            .min_h(px(430.))
            .px(px(24.))
            .py(px(60.))
            .child(
                icon(self.icon)
                    .size(px(30.))
                    .mb(px(16.))
                    .text_color(palette.secondary),
            )
            .child(
                text::EMPTY_TITLE
                    .apply(a11y::heading(
                        SharedString::from(format!("{id}-title")),
                        2,
                        self.title,
                    ))
                    .when_some(self.focus, |heading, focus| heading.track_focus(&focus))
                    .mb(px(8.))
                    .text_center(),
            )
            .map(|state| match self.line {
                None => state,
                Some(Line::Text(line)) => state.child(line_style(
                    a11y::label(SharedString::from(format!("{id}-text")), line),
                    palette,
                )),
                Some(Line::Error(line_id, line, retry)) => state.child(
                    error_line(line_id, line, Some(*retry), palette)
                        .justify_center()
                        .max_w(px(360.))
                        .text_center(),
                ),
            })
            .children(self.action.map(|action| div().mt(px(23.)).child(action)))
    }
}

/// An error line (`role="alert"`, announced at once) in the danger color,
/// with [`retry`] beside it when the failed action can run again.
pub(crate) fn error_line(
    id: impl Into<ElementId>,
    error: impl Into<SharedString>,
    retry: Option<Button>,
    palette: &Palette,
) -> a11y::Live {
    text::META
        .apply(a11y::alert(id, error))
        .h_flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(14.))
        .py(px(10.))
        .min_w_0()
        .max_w_full()
        .whitespace_normal()
        .line_height(relative(1.8))
        .text_color(palette.danger)
        .children(retry)
}

/// An error line's 다시 시도: a small text button. Give it its own
/// accessible name when the page shows more than one.
pub(crate) fn retry(id: impl Into<ElementId>) -> Button {
    Button::new(id)
        .link()
        .small()
        .role(Role::Button)
        .label(RETRY)
}

/// A loading line (`<무엇>을 불러오는 중입니다…`), announced when it
/// appears (polite).
pub(crate) fn loading_status(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    palette: &Palette,
) -> a11y::Live {
    text::META
        .apply(a11y::live_status(id, text))
        .text_color(palette.secondary)
}

/// A footnote or page note (`.footnote`): the small muted line under a
/// pane, a list or a section, read as a label.
pub(crate) fn footnote(text: impl Into<SharedString>, palette: &Palette) -> a11y::Node {
    a11y::text_node(footnote_style(palette).mt(px(12.)), text)
}

/// [`footnote`]'s type and color, for a note that is its own node.
pub(crate) fn footnote_style(palette: &Palette) -> Div {
    text::FOOTNOTE
        .apply(div())
        .min_w_0()
        .max_w_full()
        .whitespace_normal()
        .text_color(palette.muted)
}

/// A section's heading (`h2` unless set) in the headline type, with its
/// count beside it in tabular meta numerals and no unit, and the section's
/// ⓘ explanation after it (DESIGN.md's Title-Only Rule). The heading is
/// named with the count (`<title> <count>`), as it shows.
pub(crate) fn section_heading(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
) -> SectionHeading {
    SectionHeading {
        id: id.into(),
        title: title.into(),
        count: None,
        level: 2,
        label: None,
        focus: None,
        hint: None,
    }
}

#[derive(IntoElement)]
pub(crate) struct SectionHeading {
    id: ElementId,
    title: SharedString,
    count: Option<SharedString>,
    level: usize,
    label: Option<SharedString>,
    focus: Option<FocusHandle>,
    hint: Option<Hint>,
}

impl SectionHeading {
    /// The count beside the title, already formatted.
    pub(crate) fn count(mut self, count: impl Into<SharedString>) -> Self {
        self.count = Some(count.into());
        self
    }

    pub(crate) fn level(mut self, level: usize) -> Self {
        self.level = level;
        self
    }

    /// An accessible name other than `<title> <count>`.
    pub(crate) fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Lets the heading take focus (never a tab stop).
    pub(crate) fn focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    /// The section's explanation, an ⓘ named `<title> 설명` after the count.
    pub(crate) fn hint(mut self, text: impl Into<SharedString>) -> Self {
        self.hint = Some(Hint::new(self.title.clone(), text).leading());
        self
    }
}

impl RenderOnce for SectionHeading {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = crate::theme::palette(cx);
        let label = self.label.unwrap_or_else(|| match &self.count {
            Some(count) => format!("{} {count}", self.title).into(),
            None => self.title.clone(),
        });
        div()
            .h_flex()
            .items_baseline()
            .min_w_0()
            .gap(px(8.))
            .child(
                text::HEADLINE
                    .apply(div())
                    .id(self.id)
                    .test_support()
                    .when_some(self.focus, |heading, focus| {
                        heading
                            .track_focus(&focus)
                            .focus_visible(|heading| a11y::focus_ring(heading, palette.accent))
                    })
                    .role(Role::Heading)
                    .aria_level(self.level)
                    .aria_label(label)
                    .min_w_0()
                    .child(self.title),
            )
            .children(self.count.map(|count| {
                text::META
                    .apply(div())
                    .flex_shrink_0()
                    .text_color(palette.secondary)
                    .tabular()
                    .child(count)
            }))
            // The ⓘ button is taller than the title's line: centred on it,
            // not on the baseline.
            .children(self.hint.map(|hint| div().self_center().child(hint)))
    }
}

/// The readers' way back to their list (the notice and mail readers): a
/// small ghost button with the back arrow, then the Esc hint.
pub(crate) fn reader_back(
    button: Button,
    on_back: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    palette: &Palette,
) -> Div {
    div()
        .h_flex()
        .items_center()
        .gap(px(10.))
        .child(
            button
                .ghost()
                .small()
                .icon(icon(Name::Back).size(px(15.)))
                .label(BACK)
                .on_click(on_back),
        )
        .child(
            text::FOOTNOTE
                .apply(div())
                .text_color(palette.muted)
                .child("Esc"),
        )
}

#[cfg(test)]
mod tests {
    // Not `gpui_kit::*`, which brings GPUI's `test` attribute.
    use super::{empty_state, error_line, loading_status, retry, section_heading, RETRY};
    use crate::icon::Name;
    use gpui_kit::{
        div, px, size, test::TestWindowExt as _, AppContext as _, Bounds, Context, IntoElement,
        ParentElement as _, Render, Role, TestAppContext, Window, WindowBounds, WindowOptions,
    };

    /// Every state once: an error line with and without its retry.
    struct States {
        retry: bool,
    }

    impl Render for States {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let palette = crate::theme::palette(cx);
            div()
                .child(
                    empty_state("test-empty", Name::Inbox, "아직 받은 공지가 없습니다")
                        .line("받아 볼 게시판을 고르면 공지가 여기에 모입니다."),
                )
                .child(error_line(
                    "test-error",
                    "공지를 불러오지 못했습니다.",
                    self.retry.then(|| retry("test-retry")),
                    palette,
                ))
                .child(loading_status(
                    "test-loading",
                    "공지를 불러오는 중입니다…",
                    palette,
                ))
                .child(section_heading("test-heading", "받은 소식").count("12"))
        }
    }

    fn open(retry: bool, cx: &mut TestAppContext) -> gpui_kit::AnyWindowHandle {
        let opening = cx.update(|cx| {
            crate::init_gpui_kit(cx);
            crate::theme::set("light".into(), cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                        None,
                        size(px(640.), px(900.)),
                        cx,
                    ))),
                    ..Default::default()
                },
                cx,
                move |_, cx| cx.new(|_| States { retry }),
            )
        });
        cx.run_until_parked();
        crate::ui_test::ready(opening).unwrap().0
    }

    #[gpui_kit::test]
    fn each_state_exposes_its_role(cx: &mut TestAppContext) {
        let handle = open(true, cx);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let title = window.find("test-empty-title");
            assert_eq!(title.role(), Some(Role::Heading));
            assert_eq!(title.label(), Some("아직 받은 공지가 없습니다"));
            assert_eq!(window.find("test-empty-text").role(), Some(Role::Label));

            let error = window.find("test-error");
            assert_eq!(error.role(), Some(Role::Alert));
            assert_eq!(error.label(), Some("공지를 불러오지 못했습니다."));
            let retry = window.within("test-error").find_by_label(RETRY);
            assert_eq!(retry.role(), Some(Role::Button));

            assert_eq!(window.find("test-loading").role(), Some(Role::Status));

            let heading = window.find("test-heading");
            assert_eq!(heading.role(), Some(Role::Heading));
            assert_eq!(heading.label(), Some("받은 소식 12"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn an_error_line_offers_no_retry_unless_given_one(cx: &mut TestAppContext) {
        let handle = open(false, cx);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("test-error").role(), Some(Role::Alert));
            assert!(window
                .within("test-error")
                .try_find_by_label(RETRY)
                .is_none());
        })
        .unwrap();
    }
}
