//! A run of notice text: styled ranges, links that open only on the user's
//! click, and a part in the window's text selection, so a drag can select
//! across paragraphs and Cmd-C (Ctrl-C) copies it. Plain text drawing,
//! selection and copy come from GPUI and gpui-base; this adds the links,
//! which gpui-base's `SelectableText` lacks.
//!
//! For keyboards and screen readers (#352) a run is a `Label` (or a
//! `Heading`) node holding its text; a label run with links is a
//! `Paragraph` named by its whole text whose children are its text pieces
//! and its links in reading order, so VoiceOver can step into the links.
//! Each link is a child element over the first line of the link's text: a
//! `Link` node and a tab stop in reading order that Enter or a VoiceOver
//! press opens through the same `OnLink` as a click. The mouse never hits
//! it (it is drawn under an empty content mask), so a click lands on the
//! run as before and leaves focus where the WebView leaves it. The run
//! draws the link's focus ring around its text line by line; the child's
//! bounds are a `reveal` unit, so a link inside a paragraph taller than the
//! view still scrolls into view, and [`side_reveal`] scrolls a table
//! sideways to a focused link inside it.

use crate::a11y;
use gpui_kit::{
    accesskit,
    base::{TextSelection, TextSelectionHandle, TextSelectionRegistration, TextSelectionRun},
    component::tooltip::Tooltip,
    div,
    prelude::FluentBuilder as _,
    px, transparent_black, A11ySubtreeBuilder, AnyElement, AnyTooltip, App, BorderStyle, Bounds,
    ContentMask, Corners, CursorStyle, DispatchPhase, Edges, Element, ElementId, FocusHandle,
    FontStyle, FontWeight, Global, GlobalElementId, HighlightStyle, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, InteractiveElement as _, IntoElement as _, KeyDownEvent, LayoutId,
    MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, Role,
    ScrollHandle, SharedString, Size, StatefulInteractiveElement as _, StrikethroughStyle,
    Styled as _, StyledText, Subscription, Task, TestSupportExt as _, TextLayout, UnderlineStyle,
    WeakFocusHandle, Window,
};
use rhythm_core::{app::original_link, archive::reader::Inline};
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
    time::Duration,
};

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

/// A link as drawn: its range of the drawn text (with the arrow) and of
/// `Display::spoken`, its address and the name a screen reader reads (its
/// text without the arrow, or its host when it has no text).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Link {
    pub range: Range<usize>,
    pub spoken: Range<usize>,
    pub url: SharedString,
    pub name: SharedString,
    title: Option<SharedString>,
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
                let title = original_link(url).ok().and_then(|url| {
                    url.host_str()
                        .map(|host| format!("외부 링크: {host}").into())
                });
                Link {
                    range: start(range.start)..end(range.end) + ARROW.len(),
                    spoken: range,
                    url: SharedString::from(url.to_owned()),
                    name: name.into(),
                    title,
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

impl Display {
    /// The text before, between and after the links: one piece more than
    /// there are links, each as its range of `spoken` and of `text`.
    pub(crate) fn pieces(&self) -> Vec<(Range<usize>, Range<usize>)> {
        let mut pieces = Vec::with_capacity(self.links.len() + 1);
        let (mut spoken, mut drawn) = (0, 0);
        for link in &self.links {
            pieces.push((spoken..link.spoken.start, drawn..link.range.start));
            (spoken, drawn) = (link.spoken.end, link.range.end);
        }
        pieces.push((spoken..self.spoken.len(), drawn..self.text.len()));
        pieces
    }
}

/// The authority without credentials, used as the name of a link without text.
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
    /// [`Display::pieces`], for a paragraph's text nodes.
    pieces: Vec<(Range<usize>, Range<usize>)>,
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
        let pieces = display.pieces();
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
            pieces,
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

    fn link_at(links: &[Link], layout: &TextLayout, position: Point<Pixels>) -> Option<usize> {
        let index = layout.index_for_position(position).ok()?;
        links.iter().position(|link| link.range.contains(&index))
    }

    /// The element over the first line of link `index`'s text (`size`):
    /// the link's node and tab stop, its frame for VoiceOver and the unit
    /// keyboard focus reveals. Never hit by the mouse (see `prepaint`).
    fn link_target(
        &self,
        index: usize,
        link: &Link,
        focus: &FocusHandle,
        size: Size<Pixels>,
    ) -> a11y::Node {
        let open = |on_link: OnLink, url: SharedString| {
            move |window: &mut Window, cx: &mut App| on_link(&url, window, cx)
        };
        let key = open(self.on_link.clone(), link.url.clone());
        let press = open(self.on_link.clone(), link.url.clone());
        div()
            .id(("reader-link", index))
            .test_support()
            .role(Role::Link)
            .aria_label(link.name.clone())
            .when_some(link.title.clone(), |target, title| {
                target.aria_description(title)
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
    hover: Rc<RefCell<Option<LinkHover>>>,
    // A drag changes the selection without a frame of its own.
    _refresh: Subscription,
}

/// What a run's prepaint leaves for its paint and its accessibility nodes.
pub(crate) struct Prepainted {
    hitbox: Hitbox,
    /// The link elements, with the link each stands for.
    targets: Vec<(usize, AnyElement)>,
    /// A paragraph's text pieces ([`RichText::pieces`]): the text and its
    /// joint line rectangles, `None` for a blank piece.
    pieces: Vec<Option<(String, Option<Bounds<Pixels>>)>>,
    scale: f32,
}

/// [`State`]'s parts a frame uses.
pub(crate) struct Frame {
    handle: TextSelectionHandle,
    pressed: Rc<Cell<Option<usize>>>,
    focus: Rc<[FocusHandle]>,
    hover: Rc<RefCell<Option<LinkHover>>>,
}

impl Element for RichText {
    type RequestLayoutState = Frame;
    type PrepaintState = Prepainted;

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
            // macOS shows a `Label` as static text, which VoiceOver may
            // treat as a leaf, so a run with links is a container.
            None if !self.links.is_empty() => Role::Paragraph,
            None => Role::Label,
        })
    }

    // A label's text is its value (see `a11y::label`); a heading's or a
    // paragraph's, its name.
    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        match self.level {
            Some(level) => {
                node.set_label(self.spoken.to_string());
                node.set_level(level);
            }
            None if !self.links.is_empty() => node.set_label(self.spoken.to_string()),
            None => node.set_value(self.spoken.to_string()),
        }
    }

    /// A paragraph's children: its text pieces as synthetic `Label` nodes
    /// between its link nodes, in reading order. GPUI has already made the
    /// link elements' nodes its children, in link order; this puts the
    /// pieces around them. A paragraph whose children are not exactly its
    /// link elements is left with the links alone.
    fn a11y_synthetic_children(
        &mut self,
        prepainted: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        if self.level.is_some() || self.links.is_empty() {
            return;
        }
        let links = builder.parent_node().children().to_vec();
        if links.len() != prepainted.targets.len() {
            return;
        }
        let mut targets = prepainted.targets.iter().map(|(link, _)| *link).zip(links);
        let mut next = targets.next();
        let mut children = Vec::new();
        for (index, piece) in prepainted.pieces.iter().enumerate() {
            if let Some((text, bounds)) = piece {
                let mut node = accesskit::Node::new(Role::Label);
                node.set_value(text.clone());
                if let Some(bounds) = bounds {
                    node.set_bounds(rect(*bounds, prepainted.scale));
                }
                let id = builder.synthetic_node_id(("reader-piece", index));
                if builder.push_child(id, node) {
                    children.push(id);
                }
            }
            // Link `index` follows piece `index`.
            while let Some((link, id)) = next.filter(|(link, _)| *link <= index) {
                debug_assert_eq!(link, index);
                children.push(id);
                next = targets.next();
            }
        }
        builder.parent_node().set_children(children);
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
                        hover: Rc::default(),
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
                    hover: state.hover.clone(),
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
        let layout = self.styled.layout().clone();
        LinkHover::prepaint(&frame.hover, &self.links, &layout, &hitbox, window);
        // Prepainted here, under this run's id, so the link nodes are its
        // children in the accessibility tree. Each covers only its link's
        // first line (every point of it is link text), and the empty
        // content mask keeps its hitbox from ever being hovered: a click
        // goes to the run (which opens the link) and focuses what it
        // focused before, the body region, as WebKit leaves a clicked link
        // unfocused; keyboard focus, keys and accessibility actions do not
        // depend on the mask.
        let mut targets = Vec::with_capacity(self.links.len());
        for (index, (link, focus)) in self.links.iter().zip(frame.focus.iter()).enumerate() {
            let Some(line) = line_rects(&layout, link.range.clone()).into_iter().next() else {
                continue;
            };
            if focus.is_focused(window) {
                if let Some(slot) = cx.default_global::<FocusedLinks>().0.last_mut() {
                    *slot = Some(line);
                }
            }
            let target = self.link_target(index, link, focus, line.size);
            let mut target = a11y::reveal(("reader-link-unit", index), target).into_any_element();
            window.with_content_mask(Some(UNHITTABLE), |window| {
                target.prepaint_as_root(line.origin, line.size.into(), window, cx);
            });
            targets.push((index, target));
        }
        let paragraph = self.level.is_none() && !self.links.is_empty();
        let pieces = if paragraph && window.is_a11y_active() {
            self.pieces
                .iter()
                .map(|(spoken, drawn)| {
                    let text = self.spoken[spoken.clone()].trim();
                    (!text.is_empty()).then(|| {
                        let bounds = line_rects(&layout, drawn.clone())
                            .into_iter()
                            .reduce(|a, b| a.union(&b));
                        (text.to_owned(), bounds)
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        Prepainted {
            hitbox,
            targets,
            pieces,
            scale: window.scale_factor(),
        }
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        frame: &mut Self::RequestLayoutState,
        prepainted: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Prepainted {
            hitbox, targets, ..
        } = prepainted;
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
        window.with_content_mask(Some(UNHITTABLE), |window| {
            for (_, target) in targets.iter_mut() {
                target.paint(window, cx);
            }
        });
        if self.links.is_empty() {
            return;
        }
        let mut over = hitbox.is_hovered(window)
            && Self::link_at(&self.links, &layout, window.mouse_position()).is_some();
        if over {
            window.set_cursor_style(CursorStyle::PointingHand, hitbox);
        }
        // A click opens a link only when the press and the release land on
        // it and select nothing; a drag across it selects its text.
        let links = self.links.clone();
        let link_at = {
            let layout = layout.clone();
            move |position: Point<Pixels>| Self::link_at(&links, &layout, position)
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
            let link_at = link_at.clone();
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
        // One hover owner per run keeps the timer and tooltip across wrapped rows.
        let hover = frame.hover.clone();
        window.on_mouse_event(move |_: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                LinkHover::update(&hover, None, window, cx);
            }
        });
        let hover = frame.hover.clone();
        window.on_mouse_event(move |_: &MouseExitEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                LinkHover::update(&hover, None, window, cx);
            }
        });
        let hitbox = hitbox.clone();
        let links = self.links.clone();
        let hover = frame.hover.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            let link = hitbox
                .is_hovered(window)
                .then(|| link_at(event.position))
                .flatten();
            let target = link
                .filter(|_| event.pressed_button.is_none())
                .and_then(|index| links[index].title.as_ref().map(|title| (index, title)));
            LinkHover::update(&hover, target, window, cx);
            let now = link.is_some();
            if now != over {
                over = now;
                window.refresh();
            }
        });
    }
}

struct LinkHover {
    index: usize,
    title: SharedString,
    _delay: Task<()>,
    tooltip: Option<AnyTooltip>,
}

impl LinkHover {
    fn update(
        hover: &Rc<RefCell<Option<Self>>>,
        target: Option<(usize, &SharedString)>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut current = hover.borrow_mut();
        if current.as_ref().map(|link| (link.index, &link.title)) == target {
            return;
        }
        *current = target.map(|(index, title)| {
            let weak = Rc::downgrade(hover);
            let delay = window.spawn(cx, async move |cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let Some(hover) = weak.upgrade() else { return };
                let _ = cx.update(|window, cx| {
                    if let Some(link) = hover.borrow_mut().as_mut() {
                        let title = link.title.clone();
                        let view = Tooltip::element(move |_, _| {
                            a11y::label("reader-link-title", title.clone())
                        })
                        .max_w(px(360.))
                        .build(window, cx);
                        link.tooltip = Some(AnyTooltip {
                            view,
                            mouse_position: window.mouse_position(),
                            // RichText rechecks its current layout before registering the tooltip.
                            check_visible_and_update: Rc::new(|_, _, _| true),
                        });
                        window.refresh();
                    }
                });
            });
            Self {
                index,
                title: title.clone(),
                _delay: delay,
                tooltip: None,
            }
        });
        window.refresh();
    }

    fn prepaint(
        hover: &RefCell<Option<Self>>,
        links: &[Link],
        layout: &TextLayout,
        hitbox: &Hitbox,
        window: &mut Window,
    ) {
        let mut hover = hover.borrow_mut();
        let Some(link) = hover.as_ref() else { return };
        let position = window.mouse_position();
        // Revalidate on redraw even if the pointer stayed still while the page scrolled.
        if window.last_input_was_keyboard()
            || !hitbox
                .bounds
                .intersect(&hitbox.content_mask.bounds)
                .contains(&position)
            || RichText::link_at(links, layout, position) != Some(link.index)
            || links[link.index].title.as_ref() != Some(&link.title)
        {
            hover.take();
        } else if let Some(tooltip) = &link.tooltip {
            window.set_tooltip(tooltip.clone());
        }
    }
}

/// A mask no point lies in: a hitbox inserted under it is never hovered.
const UNHITTABLE: ContentMask<Pixels> = ContentMask {
    bounds: Bounds {
        origin: Point {
            x: Pixels::ZERO,
            y: Pixels::ZERO,
        },
        size: Size {
            width: Pixels::ZERO,
            height: Pixels::ZERO,
        },
    },
};

/// `bounds` in window pixels at `scale`, as accessibility nodes take them.
pub(crate) fn rect(bounds: Bounds<Pixels>, scale: f32) -> accesskit::Rect {
    let at = |value: Pixels| f64::from(f32::from(value) * scale);
    accesskit::Rect {
        x0: at(bounds.left()),
        y0: at(bounds.top()),
        x1: at(bounds.right()),
        y1: at(bounds.bottom()),
    }
}

/// Per open [`side_reveal`] during prepaint, innermost last: the first line
/// of the focused link drawn inside it, if any.
#[derive(Default)]
struct FocusedLinks(Vec<Option<Bounds<Pixels>>>);

impl Global for FocusedLinks {}

/// Wraps a div that scrolls sideways with `scroll` (a table) so that when
/// focus reaches a link inside it, it scrolls just enough for the link's
/// first line to show, as WebKit scrolls every container to a focused
/// element. `a11y::reveal_scope` scrolls only vertically. The mouse cannot
/// focus a link, so the user scrolling the table while a link keeps focus
/// is never undone.
pub(crate) fn side_reveal(
    id: impl Into<ElementId>,
    scroll: &ScrollHandle,
    child: impl gpui_kit::IntoElement,
) -> SideReveal {
    SideReveal {
        id: id.into(),
        scroll: scroll.clone(),
        child: Some(child.into_any_element()),
    }
}

/// See [`side_reveal`].
pub(crate) struct SideReveal {
    id: ElementId,
    scroll: ScrollHandle,
    child: Option<AnyElement>,
}

impl Element for SideReveal {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut child = self.child.take().expect("laid out once");
        (child.request_layout(window, cx), child)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        cx.default_global::<FocusedLinks>().0.push(None);
        child.prepaint(window, cx);
        let line = cx.default_global::<FocusedLinks>().0.pop().flatten();
        let focused = line.and_then(|_| window.focused(cx)).map(|f| f.downgrade());
        // Only a newly focused link scrolls.
        let moved = window.with_element_state(id.expect("an id"), |seen, _| {
            let seen: Option<WeakFocusHandle> = seen.flatten();
            (focused.is_some() && focused != seen, focused.clone())
        });
        let Some(mut line) = line else {
            return;
        };
        if moved {
            let viewport = self.scroll.bounds();
            let delta = a11y::reveal_delta(
                (viewport.left(), viewport.right()),
                (line.left(), line.right()),
                px(a11y::REVEAL_MARGIN),
            );
            if delta != px(0.) {
                let mut offset = self.scroll.offset();
                offset.x = (offset.x + delta).clamp(-self.scroll.max_offset().x, px(0.));
                line.origin.x += delta;
                let scroll = self.scroll.clone();
                // Drawing ignores invalidation, so it lands next frame.
                window.on_next_frame(move |window, _| {
                    scroll.set_offset(offset);
                    window.refresh();
                });
            }
        }
        // A table inside another table: the outer one shows the link too.
        if let Some(slot) = cx.default_global::<FocusedLinks>().0.last_mut() {
            *slot = Some(line);
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.paint(window, cx);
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
                spoken: at(text, "학교 누리집"),
                url: "https://a.example/".into(),
                name: "학교 누리집".into(),
                title: Some("외부 링크: a.example".into()),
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

    #[test]
    fn parity_link_title_uses_the_hostname_without_the_port_or_path() {
        let rich = rich(
            "공지",
            vec![run(
                0.."공지".len(),
                link("http://EXAMPLE.org:8080/path?q=1#top"),
            )],
        );
        assert_eq!(
            rich.links[0].title.as_deref(),
            Some("외부 링크: example.org")
        );
    }

    #[test]
    fn parity_link_title_serializes_an_international_hostname_like_a_browser() {
        let rich = rich(
            "공지",
            vec![run(0.."공지".len(), link("https://bücher.example/"))],
        );
        assert_eq!(
            rich.links[0].title.as_deref(),
            Some("외부 링크: xn--bcher-kva.example")
        );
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

    #[cfg(target_os = "macos")]
    mod hover {
        use super::{link, rich, run, TextLayout};
        use gpui_apple::AppleTextSystem;
        use gpui_kit::{
            div, point, px, test::TestQueryExt as _, Context, IntoElement, MouseButton,
            MouseMoveEvent, ParentElement as _, Render, Role, Styled as _, TestApp, TestAppWindow,
            Window,
        };
        use std::{sync::Arc, time::Duration};

        const NAME: &str = "short independentword";
        const TITLE: &str = "외부 링크: example.org";

        #[derive(Default)]
        struct WrappedLink(TextLayout);

        impl Render for WrappedLink {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let text = rich(
                    NAME,
                    vec![run(0..NAME.len(), link("https://example.org/path"))],
                );
                self.0 = text.styled.layout().clone();
                div()
                    .w(px(150.))
                    .font_family(crate::fonts::MONO)
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .child(text)
            }
        }

        fn wrapped_link() -> (TestApp, TestAppWindow<WrappedLink>) {
            let mut app = TestApp::with_text_system(Arc::new(AppleTextSystem::new()));
            app.update(gpui_kit::init);
            let mut window = app.open_window(|_, _| WrappedLink::default());
            window.draw();
            window.update(|_, window, _| {
                let target = window.find_by_label(NAME);
                assert_eq!(target.role(), Some(Role::Link));
                assert_eq!(target.description(), Some(TITLE));
            });
            (app, window)
        }

        fn tooltip_visible(window: &mut TestAppWindow<WrappedLink>) -> bool {
            window.draw();
            window.update(|_, window, _| {
                window
                    .find_all_by_role(Role::Label)
                    .iter()
                    .any(|label| label.value() == Some(TITLE))
            })
        }

        #[test]
        fn wrapped_link_does_not_show_a_title_over_trailing_blank_space() {
            let (app, mut window) = wrapped_link();
            let blank = point(px(140.), px(10.));
            assert!(window.read(|view, _| view.0.index_for_position(blank).is_err()));
            window.simulate_mouse_move(blank);
            app.advance_clock(Duration::from_secs(1));
            app.run_until_parked();
            assert!(
                !tooltip_visible(&mut window),
                "the trailing blank shows a title"
            );
        }

        #[test]
        fn moving_between_wrapped_rows_keeps_the_visible_link_title() {
            let (app, mut window) = wrapped_link();
            window.simulate_mouse_move(point(px(8.), px(10.)));
            app.advance_clock(Duration::from_secs(1));
            app.run_until_parked();
            assert!(
                tooltip_visible(&mut window),
                "the first row shows the title"
            );
            window.simulate_mouse_move(point(px(8.), px(30.)));
            assert!(
                tooltip_visible(&mut window),
                "moving onto the second row must keep the title visible"
            );
            window.simulate_event(MouseMoveEvent {
                position: point(px(12.), px(30.)),
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            });
            app.advance_clock(Duration::from_secs(1));
            app.run_until_parked();
            assert!(
                !tooltip_visible(&mut window),
                "dragging must hide the title"
            );
        }
    }

    #[test]
    fn a_run_is_a_label_holding_its_text() {
        let node = node_of(&rich("접수 기간은 3월까지입니다.", Vec::new())).unwrap();
        assert_eq!(node.role(), Role::Label);
        assert_eq!(node.value(), Some("접수 기간은 3월까지입니다."));
        assert_eq!(node.label(), None);
    }

    #[test]
    fn a_run_with_links_is_a_paragraph_named_by_its_text_without_arrows() {
        let text = "자세한 내용은 누리집을 보세요.";
        let node = node_of(&rich(
            text,
            vec![run(at(text, "누리집"), link("https://a.example/"))],
        ))
        .unwrap();
        assert_eq!(node.role(), Role::Paragraph);
        assert_eq!(node.label(), Some(text));
        assert_eq!(node.value(), None);
    }

    #[test]
    fn pieces_are_the_text_around_the_links() {
        let text = "앞 하나 사이 둘";
        let inline = Inline {
            text: text.into(),
            runs: vec![
                run(at(text, "하나"), link("https://a.example/")),
                run(at(text, "둘"), link("https://b.example/")),
            ],
        };
        let shown = Display::of(&inline);
        let pieces: Vec<(&str, &str)> = shown
            .pieces()
            .into_iter()
            .map(|(spoken, drawn)| (&shown.spoken[spoken], &shown.text[drawn]))
            .collect();
        // The arrows belong to the links, so no piece holds one; the last
        // piece is empty when the text ends with a link.
        assert_eq!(pieces, [("앞 ", "앞 "), (" 사이 ", " 사이 "), ("", "")]);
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
