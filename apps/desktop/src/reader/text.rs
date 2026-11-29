//! A run of notice text: styled ranges, links that open only on the user's
//! click, and a part in the window's text selection, so a drag can select
//! across paragraphs and Cmd-C (Ctrl-C) copies it. Plain text drawing,
//! selection and copy come from GPUI and gpui-base; this adds the links,
//! which gpui-base's `SelectableText` lacks.
//!
//! For keyboards and screen readers (#352) a run is a `Label` (or a
//! `Heading`) node holding its text, and each link is a child element laid
//! over the link's text: a `Link` node and a tab stop in reading order that
//! Enter or a VoiceOver press opens through the same `OnLink` as a click.
//! The run draws the link's focus ring around its text line by line, and
//! the child's bounds are a `reveal` unit, so a link inside a paragraph
//! taller than the view still scrolls into view.

use crate::a11y;
use gpui_kit::{
    accesskit,
    base::{TextSelection, TextSelectionHandle, TextSelectionRegistration, TextSelectionRun},
    div,
    prelude::FluentBuilder as _,
    px, transparent_black, AnyElement, App, BorderStyle, Bounds, Corners, CursorStyle,
    DispatchPhase, Div, Edges, Element, ElementId, FocusHandle, FontStyle, FontWeight,
    GlobalElementId, HighlightStyle, Hitbox, HitboxBehavior, Hsla, InspectorElementId,
    InteractiveElement as _, IntoElement as _, KeyDownEvent, LayoutId, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, Role, SharedString, Size, Stateful,
    StatefulInteractiveElement as _, StrikethroughStyle, Styled as _, StyledText, Subscription,
    TextLayout, UnderlineStyle, Window,
};
use rhythm_core::archive::reader::Inline;
use std::{cell::Cell, ops::Range, rc::Rc};

/// Follows each link, as the WebView reader marks one.
const ARROW: &str = " ↗";

/// How a range looks; `link` adds the link color and underline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Mark {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
}

/// A link as drawn: its range of the drawn text (with the arrow), its
/// address and the name a screen reader reads (its text without the arrow,
/// or its host when it has no text).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Link {
    pub range: Range<usize>,
    pub url: SharedString,
    pub name: SharedString,
}

/// An [`Inline`] as drawn: the text with an arrow after each link, its marks
/// and its links, all as UTF-8 byte ranges of `text`; `spoken` is the text
/// without the arrows, for screen readers.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Display {
    pub text: String,
    pub spoken: String,
    pub marks: Vec<(Range<usize>, Mark)>,
    pub links: Vec<Link>,
}

impl Display {
    pub(crate) fn of(inline: &Inline) -> Self {
        // Adjacent runs of one address are one link (`<a><b>x</b>y</a>`).
        let mut links: Vec<(Range<usize>, &str)> = Vec::new();
        for run in &inline.runs {
            let Some(url) = run.style.link.as_deref() else {
                continue;
            };
            match links.last_mut() {
                Some((range, last)) if range.end == run.range.start && *last == url => {
                    range.end = run.range.end
                }
                _ => links.push((run.range.clone(), url)),
            }
        }
        let ends: Vec<usize> = links.iter().map(|(range, _)| range.end).collect();
        // A range that starts where a link ends starts after its arrow; one
        // that ends there ends before it.
        let start = |at: usize| at + ARROW.len() * ends.iter().filter(|end| **end <= at).count();
        let end = |at: usize| at + ARROW.len() * ends.iter().filter(|end| **end < at).count();

        let mut text = String::with_capacity(inline.text.len() + ARROW.len() * ends.len());
        let mut from = 0;
        for &at in &ends {
            text.push_str(&inline.text[from..at]);
            text.push_str(ARROW);
            from = at;
        }
        text.push_str(&inline.text[from..]);

        let mut marks: Vec<(Range<usize>, Mark)> = inline
            .runs
            .iter()
            .map(|run| {
                let style = &run.style;
                let mark = Mark {
                    bold: style.bold,
                    italic: style.italic,
                    underline: style.underline,
                    strike: style.strike,
                    code: style.code,
                    link: style.link.is_some(),
                };
                (start(run.range.start)..end(run.range.end), mark)
            })
            .collect();
        let arrow = Mark {
            link: true,
            ..Mark::default()
        };
        marks.extend(ends.iter().map(|&at| {
            let at = end(at);
            (at..at + ARROW.len(), arrow)
        }));
        marks.sort_by_key(|(range, _)| range.start);
        let links = links
            .into_iter()
            .map(|(range, url)| {
                let words = inline.text[range.clone()].split_whitespace();
                let name = match words.collect::<Vec<_>>().join(" ") {
                    name if name.is_empty() => host(url).unwrap_or(url).to_owned(),
                    name => name,
                };
                Link {
                    range: start(range.start)..end(range.end) + ARROW.len(),
                    url: SharedString::from(url.to_owned()),
                    name: name.into(),
                }
            })
            .collect();
        Display {
            text,
            spoken: inline.text.clone(),
            marks,
            links,
        }
    }
}

/// The host of an HTTP(S) address (with its port, if any), which a link
/// node gives as its description.
pub(crate) fn host(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    (!host.is_empty()).then_some(host)
}

/// The colors marks are drawn with; `focus` is the keyboard focus ring.
#[derive(Clone, Copy)]
pub(crate) struct Colors {
    pub link: Hsla,
    pub code_bg: Hsla,
    pub selection: Hsla,
    pub focus: Hsla,
}

fn highlight(mark: Mark, colors: Colors) -> HighlightStyle {
    let line = |color: Option<Hsla>| UnderlineStyle {
        thickness: px(1.),
        color,
        wavy: false,
    };
    HighlightStyle {
        color: mark.link.then_some(colors.link),
        font_weight: mark.bold.then_some(FontWeight::BOLD),
        font_style: mark.italic.then_some(FontStyle::Italic),
        background_color: mark.code.then_some(colors.code_bg),
        underline: (mark.underline || mark.link).then(|| line(mark.link.then_some(colors.link))),
        strikethrough: mark.strike.then_some(StrikethroughStyle {
            thickness: px(1.),
            color: None,
        }),
        ..HighlightStyle::default()
    }
}

pub(crate) type OnLink = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// One text run of the reader. Each run is its own selection participant;
/// `order` places it among the others, so a selection across runs copies
/// them in reading order.
pub(crate) struct RichText {
    id: ElementId,
    text: SharedString,
    spoken: SharedString,
    /// A heading's level; `None` is a text label.
    level: Option<usize>,
    styled: StyledText,
    links: Rc<[Link]>,
    on_link: OnLink,
    order: u64,
    selection: Hsla,
    focus: Hsla,
}

impl RichText {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        display: Display,
        order: u64,
        colors: Colors,
        on_link: OnLink,
    ) -> Self {
        let text = SharedString::from(display.text);
        let styled = StyledText::new(text.clone()).with_highlights(
            display
                .marks
                .into_iter()
                .map(|(range, mark)| (range, highlight(mark, colors))),
        );
        Self {
            id: id.into(),
            text,
            spoken: display.spoken.into(),
            level: None,
            styled,
            links: display.links.into(),
            on_link,
            order,
            selection: colors.selection,
            focus: colors.focus,
        }
    }

    /// Makes the run a heading at `level` for screen readers.
    pub(crate) fn heading(mut self, level: usize) -> Self {
        self.level = Some(level);
        self
    }

    fn link_at(&self, layout: &TextLayout, position: Point<Pixels>) -> Option<usize> {
        let index = layout.index_for_position(position).ok()?;
        self.links
            .iter()
            .position(|link| link.range.contains(&index))
    }

    /// The element over link `index`'s text (`size` its bounding box): the
    /// link's node and tab stop. It has no click handler, so a mouse press
    /// still reaches the run, which opens a link only on a click that
    /// selected nothing.
    fn link_target(
        &self,
        index: usize,
        link: &Link,
        focus: &FocusHandle,
        size: Size<Pixels>,
    ) -> Stateful<Div> {
        let open = |on_link: OnLink, url: SharedString| {
            move |window: &mut Window, cx: &mut App| on_link(&url, window, cx)
        };
        let key = open(self.on_link.clone(), link.url.clone());
        let press = open(self.on_link.clone(), link.url.clone());
        div()
            .id(("reader-link", index))
            .role(Role::Link)
            .aria_label(link.name.clone())
            .when_some(host(&link.url), |target, host| {
                target.aria_description(host.to_owned())
            })
            .track_focus(focus)
            .w(size.width)
            .h(size.height)
            // Enter opens, as in a browser; Space does not.
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let stroke = &event.keystroke;
                if stroke.key == "enter" && !stroke.modifiers.modified() {
                    cx.stop_propagation();
                    if !event.is_held {
                        key(window, cx);
                    }
                }
            })
            .on_a11y_action(accesskit::Action::Click, move |_, window, cx| {
                press(window, cx)
            })
    }
}

/// What a run keeps between frames: its selection participant, the link a
/// press started on and its links' focus handles (which live as long as the
/// run is drawn).
struct State {
    handle: TextSelectionHandle,
    pressed: Rc<Cell<Option<usize>>>,
    focus: Rc<[FocusHandle]>,
    // A drag changes the selection without a frame of its own.
    _refresh: Subscription,
}

/// [`State`]'s parts a frame uses.
pub(crate) struct Frame {
    handle: TextSelectionHandle,
    pressed: Rc<Cell<Option<usize>>>,
    focus: Rc<[FocusHandle]>,
}

impl Element for RichText {
    type RequestLayoutState = Frame;
    type PrepaintState = (Hitbox, Vec<AnyElement>);

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn a11y_role(&self) -> Option<Role> {
        if self.spoken.trim().is_empty() {
            return None;
        }
        Some(match self.level {
            Some(_) => Role::Heading,
            None => Role::Label,
        })
    }

    // A label's text is its value (see `a11y::label`); a heading's, its name.
    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        match self.level {
            Some(level) => {
                node.set_label(self.spoken.to_string());
                node.set_level(level);
            }
            None => node.set_value(self.spoken.to_string()),
        }
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let state = window.with_element_state(
            global_id.expect("RichText has an id"),
            |state: Option<State>, window| {
                let mut state = state.unwrap_or_else(|| {
                    let handle = TextSelectionHandle::new(self.text.clone(), cx);
                    let refresh = handle.refresh_window_on_change(window, cx);
                    State {
                        handle,
                        pressed: Rc::default(),
                        focus: Rc::default(),
                        _refresh: refresh,
                    }
                });
                if state.focus.len() != self.links.len() {
                    state.focus = self
                        .links
                        .iter()
                        .map(|_| cx.focus_handle().tab_stop(true))
                        .collect();
                }
                let frame = Frame {
                    handle: state.handle.clone(),
                    pressed: state.pressed.clone(),
                    focus: state.focus.clone(),
                };
                (frame, state)
            },
        );
        let (layout, ()) = self
            .styled
            .request_layout(global_id, inspector_id, window, cx);
        (layout, state)
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        frame: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.styled
            .prepaint(global_id, inspector_id, bounds, &mut (), window, cx);
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let registration = TextSelectionRegistration::new(hitbox.clone(), bounds)
            .with_document_order(self.order)
            .with_text_bounds(vec![bounds])
            .with_rendered_element(&frame.handle, window, cx);
        frame.handle.register(registration, window, cx);
        // Prepainted here, under this run's id, so the link nodes are its
        // children in the accessibility tree.
        let layout = self.styled.layout().clone();
        let mut targets = Vec::with_capacity(self.links.len());
        for (index, (link, focus)) in self.links.iter().zip(frame.focus.iter()).enumerate() {
            let Some(area) = line_rects(&layout, link.range.clone())
                .into_iter()
                .reduce(|a, b| a.union(&b))
            else {
                continue;
            };
            let target = self.link_target(index, link, focus, area.size);
            let mut target = a11y::reveal(("reader-link-unit", index), target).into_any_element();
            target.prepaint_as_root(area.origin, area.size.into(), window, cx);
            targets.push(target);
        }
        (hitbox, targets)
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        frame: &mut Self::RequestLayoutState,
        (hitbox, targets): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (handle, pressed) = (&frame.handle, &frame.pressed);
        let layout = self.styled.layout().clone();
        let projection = handle.update_runs(
            &[
                TextSelectionRun::new(self.text.clone(), layout.clone(), bounds)
                    .with_document_order(self.order),
            ],
            cx,
        );
        for range in projection.ranges().iter().flatten() {
            paint_selection(&layout, range.clone(), self.selection, window);
        }
        self.styled.paint(
            global_id,
            inspector_id,
            bounds,
            &mut (),
            &mut (),
            window,
            cx,
        );
        // `:focus-visible`: only focus that came by keyboard shows it.
        for (link, focus) in self.links.iter().zip(frame.focus.iter()) {
            if focus.is_focused(window) && window.last_input_was_keyboard() {
                for line in line_rects(&layout, link.range.clone()) {
                    paint_ring(line, self.focus, window);
                }
            }
        }
        // Painted after the text, so the links are tab stops in reading
        // order after the region that holds them.
        for target in targets.iter_mut() {
            target.paint(window, cx);
        }
        if self.links.is_empty() {
            return;
        }
        if hitbox.is_hovered(window) && self.link_at(&layout, window.mouse_position()).is_some() {
            window.set_cursor_style(CursorStyle::PointingHand, hitbox);
        }
        // A click opens a link only when the press and the release land on
        // it and select nothing; a drag across it selects its text.
        let links = self.links.clone();
        let link_at = {
            let layout = layout.clone();
            move |position: Point<Pixels>| {
                let index = layout.index_for_position(position).ok()?;
                links.iter().position(|link| link.range.contains(&index))
            }
        };
        let link_at = Rc::new(link_at);
        {
            let (hitbox, pressed, link_at) = (hitbox.clone(), pressed.clone(), link_at.clone());
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, _| {
                if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                    pressed.set(link_at(event.position));
                }
            });
        }
        {
            let (hitbox, pressed, links) = (hitbox.clone(), pressed.clone(), self.links.clone());
            let on_link = self.on_link.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let Some(down) = pressed.take() else {
                    return;
                };
                if hitbox.is_hovered(window)
                    && link_at(event.position) == Some(down)
                    && !TextSelection::has_selection(window, cx)
                {
                    on_link(&links[down].url, window, cx);
                }
            });
        }
        // The pointer changes over a link without a frame of its own.
        let hitbox = hitbox.clone();
        let mut over = self.link_at(&layout, window.mouse_position()).is_some();
        let links = self.links.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let now = hitbox.is_hovered(window)
                && layout
                    .index_for_position(event.position)
                    .is_ok_and(|index| links.iter().any(|link| link.range.contains(&index)));
            if now != over {
                over = now;
                window.refresh();
            }
        });
    }
}

/// The rectangles `range` covers, one per line (the middle lines as one),
/// each a full line high; empty ones are left out.
fn line_rects(layout: &TextLayout, range: Range<usize>) -> Vec<Bounds<Pixels>> {
    let (Some(start), Some(end)) = (
        layout.position_for_index(range.start),
        layout.position_for_index(range.end),
    ) else {
        return Vec::new();
    };
    let bounds = layout.bounds();
    let line = layout.line_height();
    let mut rects = Vec::with_capacity(3);
    if start.y == end.y {
        rects.push(Bounds::from_corners(start, Point::new(end.x, end.y + line)));
    } else {
        rects.push(Bounds::from_corners(
            start,
            Point::new(bounds.right(), start.y + line),
        ));
        if end.y > start.y + line {
            rects.push(Bounds::from_corners(
                Point::new(bounds.left(), start.y + line),
                Point::new(bounds.right(), end.y),
            ));
        }
        rects.push(Bounds::from_corners(
            Point::new(bounds.left(), end.y),
            Point::new(end.x, end.y + line),
        ));
    }
    rects.retain(|rect| rect.size.width > px(0.) && rect.size.height > px(0.));
    rects
}

/// Paints the selected `range` line by line.
fn paint_selection(layout: &TextLayout, range: Range<usize>, color: Hsla, window: &mut Window) {
    for bounds in line_rects(layout, range) {
        window.paint_quad(PaintQuad {
            bounds,
            background: color.into(),
            corner_radii: Corners::default(),
            border_widths: Edges::default(),
            border_color: transparent_black(),
            border_style: BorderStyle::default(),
        });
    }
}

/// A 2px focus ring just outside `line` (Svelte's `outline: 2px solid
/// var(--accent); outline-offset: 2px`, drawn closer so it stays clear of
/// the neighbouring lines).
fn paint_ring(line: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    window.paint_quad(PaintQuad {
        bounds: line.dilate(px(2.)),
        background: transparent_black().into(),
        corner_radii: Corners::all(px(3.)),
        border_widths: Edges::all(px(2.)),
        border_color: color,
        border_style: BorderStyle::Solid,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rhythm_core::archive::reader::{Run, Style};

    fn run(range: Range<usize>, style: Style) -> Run {
        Run { range, style }
    }
    fn link(url: &str) -> Style {
        Style {
            link: Some(url.into()),
            ..Style::default()
        }
    }
    fn at(text: &str, part: &str) -> Range<usize> {
        let start = text.find(part).unwrap();
        start..start + part.len()
    }

    #[test]
    fn plain_text_is_drawn_as_it_is() {
        let inline = Inline {
            text: "가나다".into(),
            runs: Vec::new(),
        };
        assert_eq!(
            Display::of(&inline),
            Display {
                text: "가나다".into(),
                spoken: "가나다".into(),
                ..Display::default()
            }
        );
    }

    #[test]
    fn an_arrow_follows_each_link_and_later_ranges_move_past_it() {
        let text = "앞 학교 누리집 그리고 굵게 끝";
        let bold = Style {
            bold: true,
            ..Style::default()
        };
        let inline = Inline {
            text: text.into(),
            runs: vec![
                // One link written as two runs (`<a><b>학교</b> 누리집</a>`).
                run(
                    at(text, "학교"),
                    Style {
                        bold: true,
                        ..link("https://a.example/")
                    },
                ),
                run(at(text, " 누리집"), link("https://a.example/")),
                run(at(text, "굵게"), bold.clone()),
            ],
        };
        let shown = Display::of(&inline);
        let drawn = "앞 학교 누리집 ↗ 그리고 굵게 끝";
        assert_eq!(shown.text, drawn);
        // Screen readers get the text without the arrows.
        assert_eq!(shown.spoken, text);
        assert_eq!(
            shown.links,
            [Link {
                range: at(drawn, "학교 누리집 ↗"),
                url: "https://a.example/".into(),
                name: "학교 누리집".into(),
            }]
        );
        let link_mark = Mark {
            link: true,
            ..Mark::default()
        };
        assert_eq!(
            shown.marks,
            [
                (
                    at(drawn, "학교"),
                    Mark {
                        bold: true,
                        ..link_mark
                    }
                ),
                (at(drawn, " 누리집"), link_mark),
                (at(drawn, " ↗"), link_mark),
                (
                    at(drawn, "굵게"),
                    Mark {
                        bold: true,
                        ..Mark::default()
                    }
                ),
            ]
        );
    }

    #[test]
    fn neighbouring_links_to_other_addresses_stay_apart() {
        let text = "하나둘";
        let inline = Inline {
            text: text.into(),
            runs: vec![
                run(at(text, "하나"), link("https://a.example/")),
                run(at(text, "둘"), link("https://b.example/")),
            ],
        };
        let shown = Display::of(&inline);
        let drawn = "하나 ↗둘 ↗";
        assert_eq!(shown.text, drawn);
        let ranges: Vec<_> = shown.links.iter().map(|link| link.range.clone()).collect();
        assert_eq!(ranges, [0.."하나 ↗".len(), "하나 ↗".len()..drawn.len()]);
        let urls: Vec<&str> = shown.links.iter().map(|link| link.url.as_ref()).collect();
        assert_eq!(urls, ["https://a.example/", "https://b.example/"]);
        // Marks stay in order and never overlap.
        let mut end = 0;
        for (range, _) in &shown.marks {
            assert!(range.start >= end && range.start < range.end);
            end = range.end;
        }
        assert_eq!(end, drawn.len());
    }

    #[test]
    fn a_link_without_text_is_named_by_its_host() {
        let text = "보기:  ";
        let inline = Inline {
            text: text.into(),
            runs: vec![run(
                at(text, "  "),
                link("https://user@www.sogang.ac.kr:8443/front/index.do?x=1#top"),
            )],
        };
        let shown = Display::of(&inline);
        assert_eq!(shown.links[0].name, "www.sogang.ac.kr:8443");
        // Line breaks and runs of spaces inside a link read as one space.
        let text = "학사\n  공지";
        let inline = Inline {
            text: text.into(),
            runs: vec![run(0..text.len(), link("https://a.example"))],
        };
        assert_eq!(Display::of(&inline).links[0].name, "학사 공지");
    }

    #[test]
    fn hosts_come_from_the_authority_only() {
        assert_eq!(
            host("https://scc.sogang.ac.kr/x/y"),
            Some("scc.sogang.ac.kr")
        );
        assert_eq!(host("http://a.example?q=1"), Some("a.example"));
        assert_eq!(host("https://a.example#frag"), Some("a.example"));
        assert_eq!(host("https:///path"), None);
        assert_eq!(host("not a url"), None);
    }

    fn colors() -> Colors {
        let color: Hsla = gpui_kit::rgb(0x336699).into();
        Colors {
            link: color,
            code_bg: color,
            selection: color,
            focus: color,
        }
    }

    fn node_of(text: &RichText) -> Option<accesskit::Node> {
        let mut node = accesskit::Node::new(text.a11y_role()?);
        text.write_a11y_info(&mut node);
        Some(node)
    }

    fn rich(text: &str, runs: Vec<Run>) -> RichText {
        let inline = Inline {
            text: text.into(),
            runs,
        };
        RichText::new(
            "t",
            Display::of(&inline),
            0,
            colors(),
            Rc::new(|_, _, _| {}),
        )
    }

    #[test]
    fn a_run_is_a_label_holding_its_text_without_link_arrows() {
        let text = "자세한 내용은 누리집을 보세요.";
        let node = node_of(&rich(
            text,
            vec![run(at(text, "누리집"), link("https://a.example/"))],
        ))
        .unwrap();
        assert_eq!(node.role(), Role::Label);
        assert_eq!(node.value(), Some(text));
        assert_eq!(node.label(), None);
    }

    #[test]
    fn a_heading_run_is_named_by_its_text_at_its_level() {
        let node = node_of(&rich("모집 요강", Vec::new()).heading(3)).unwrap();
        assert_eq!(node.role(), Role::Heading);
        assert_eq!(node.label(), Some("모집 요강"));
        assert_eq!(node.level(), Some(3));
    }

    #[test]
    fn blank_text_adds_no_node() {
        assert!(node_of(&rich(" \n ", Vec::new())).is_none());
    }
}
