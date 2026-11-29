//! A run of notice text: styled ranges, links that open only on the user's
//! click, and a part in the window's text selection, so a drag can select
//! across paragraphs and Cmd-C (Ctrl-C) copies it. Plain text drawing,
//! selection and copy come from GPUI and gpui-base; this adds the links,
//! which gpui-base's `SelectableText` lacks.

use gpui_kit::{
    base::{TextSelection, TextSelectionHandle, TextSelectionRegistration, TextSelectionRun},
    px, transparent_black, App, BorderStyle, Bounds, Corners, CursorStyle, DispatchPhase, Edges,
    Element, ElementId, FontStyle, FontWeight, GlobalElementId, HighlightStyle, Hitbox,
    HitboxBehavior, Hsla, InspectorElementId, LayoutId, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, Point, SharedString, StrikethroughStyle, StyledText,
    Subscription, TextLayout, UnderlineStyle, Window,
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

/// An [`Inline`] as drawn: the text with an arrow after each link, its marks
/// and its links, all as UTF-8 byte ranges of `text`.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Display {
    pub text: String,
    pub marks: Vec<(Range<usize>, Mark)>,
    pub links: Vec<(Range<usize>, SharedString)>,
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
                (
                    start(range.start)..end(range.end) + ARROW.len(),
                    SharedString::from(url.to_owned()),
                )
            })
            .collect();
        Display { text, marks, links }
    }
}

/// The colors marks are drawn with.
#[derive(Clone, Copy)]
pub(crate) struct Colors {
    pub link: Hsla,
    pub code_bg: Hsla,
    pub selection: Hsla,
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
    styled: StyledText,
    links: Rc<[(Range<usize>, SharedString)]>,
    on_link: OnLink,
    order: u64,
    selection: Hsla,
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
            styled,
            links: display.links.into(),
            on_link,
            order,
            selection: colors.selection,
        }
    }

    fn link_at(&self, layout: &TextLayout, position: Point<Pixels>) -> Option<usize> {
        let index = layout.index_for_position(position).ok()?;
        self.links
            .iter()
            .position(|(range, _)| range.contains(&index))
    }
}

/// What a run keeps between frames: its selection participant and the link
/// a press started on.
struct State {
    handle: TextSelectionHandle,
    pressed: Rc<Cell<Option<usize>>>,
    // A drag changes the selection without a frame of its own.
    _refresh: Subscription,
}

impl Element for RichText {
    type RequestLayoutState = (TextSelectionHandle, Rc<Cell<Option<usize>>>);
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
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
                let state = state.unwrap_or_else(|| {
                    let handle = TextSelectionHandle::new(self.text.clone(), cx);
                    let refresh = handle.refresh_window_on_change(window, cx);
                    State {
                        handle,
                        pressed: Rc::default(),
                        _refresh: refresh,
                    }
                });
                ((state.handle.clone(), state.pressed.clone()), state)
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
        (handle, _): &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        self.styled
            .prepaint(global_id, inspector_id, bounds, &mut (), window, cx);
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let registration = TextSelectionRegistration::new(hitbox.clone(), bounds)
            .with_document_order(self.order)
            .with_text_bounds(vec![bounds])
            .with_rendered_element(handle, window, cx);
        handle.register(registration, window, cx);
        hitbox
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (handle, pressed): &mut Self::RequestLayoutState,
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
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
                links.iter().position(|(range, _)| range.contains(&index))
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
                    on_link(&links[down].1, window, cx);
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
                    .is_ok_and(|index| links.iter().any(|(range, _)| range.contains(&index)));
            if now != over {
                over = now;
                window.refresh();
            }
        });
    }
}

/// Paints the selected `range` line by line.
fn paint_selection(layout: &TextLayout, range: Range<usize>, color: Hsla, window: &mut Window) {
    let (Some(start), Some(end)) = (
        layout.position_for_index(range.start),
        layout.position_for_index(range.end),
    ) else {
        return;
    };
    let bounds = layout.bounds();
    let line = layout.line_height();
    let mut quads = Vec::with_capacity(3);
    if start.y == end.y {
        quads.push(Bounds::from_corners(start, Point::new(end.x, end.y + line)));
    } else {
        quads.push(Bounds::from_corners(
            start,
            Point::new(bounds.right(), start.y + line),
        ));
        if end.y > start.y + line {
            quads.push(Bounds::from_corners(
                Point::new(bounds.left(), start.y + line),
                Point::new(bounds.right(), end.y),
            ));
        }
        quads.push(Bounds::from_corners(
            Point::new(bounds.left(), end.y),
            Point::new(end.x, end.y + line),
        ));
    }
    for bounds in quads {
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
        assert_eq!(
            shown.links,
            [(at(drawn, "학교 누리집 ↗"), "https://a.example/".into())]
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
        assert_eq!(
            shown.links,
            [
                (0.."하나 ↗".len(), "https://a.example/".into()),
                ("하나 ↗".len()..drawn.len(), "https://b.example/".into()),
            ]
        );
        // Marks stay in order and never overlap.
        let mut end = 0;
        for (range, _) in &shown.marks {
            assert!(range.start >= end && range.start < range.end);
            end = range.end;
        }
        assert_eq!(end, drawn.len());
    }
}
