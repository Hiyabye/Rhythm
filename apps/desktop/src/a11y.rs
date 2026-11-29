//! Screen-reader nodes made correctly in one call.
//!
//! GPUI reports an element to assistive technology only when it has an id
//! and a role; a plain text child adds no node. So each helper sets the
//! role and gives the node the text it shows (as its name through
//! `aria_label`, or as a `Label`'s value); callers keep their own styling.
//!
//! Live regions (`Live`): only messages that appear because of the user's
//! action or a finished operation announce themselves, like Svelte's
//! `role="status"`/`role="alert"` (saves, errors, loading lines, results).
//! Standing or periodic text (the feed banner, the sync line, counts,
//! clocks, seat ages) gets a role and a name but stays silent, so VoiceOver
//! is not flooded.
//!
//! Presses (`Press`): a custom clickable div with a role answers the
//! accessibility Click action itself.

use gpui_kit::{accesskit, *};
use std::{rc::Rc, sync::Arc};

/// A heading at `level`, named by its text.
pub(crate) fn heading(
    id: impl Into<ElementId>,
    level: usize,
    text: impl Into<SharedString>,
) -> Stateful<Div> {
    named(id, Role::Heading, text).aria_level(level)
}

/// A text label. accesskit reads a `Label`'s text from its value
/// (`label_comes_from_value`: VoiceOver's static text, Narrator's name), so
/// the text goes there and nowhere else, or it would be read twice.
pub(crate) fn label(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Stateful<Div> {
    let text = text.into();
    div()
        .id(id)
        .role(Role::Label)
        .aria_value(text.clone())
        .child(text)
}

/// Text the page shows on its own (a note, footnote or empty state) as a
/// `Label` node on the caller's styled div. The text is its id too: the
/// same sentence twice under one parent would be a bug of its own.
pub(crate) fn text_node(element: Div, text: impl Into<SharedString>) -> Stateful<Div> {
    let text = text.into();
    element
        .id(text.clone())
        .role(Role::Label)
        .aria_value(text.clone())
        .child(text)
}

/// A status line that is read but never announced on its own (periodic or
/// standing text).
pub(crate) fn status(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Stateful<Div> {
    named(id, Role::Status, text)
}

/// A status line announced when it appears or changes (polite).
pub(crate) fn live_status(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Live {
    status(id, text).live(accesskit::Live::Polite)
}

/// An error announced at once when it appears or changes (assertive).
pub(crate) fn alert(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Live {
    named(id, Role::Alert, text).live(accesskit::Live::Assertive)
}

fn named(id: impl Into<ElementId>, role: Role, text: impl Into<SharedString>) -> Stateful<Div> {
    let text = text.into();
    div().id(id).role(role).aria_label(text.clone()).child(text)
}

/// Said for the open page or pane: GPUI has no `aria-current`, and macOS
/// does not read a button's selected state.
pub(crate) const CURRENT: &str = "현재 페이지";

/// A navigation entry's description: 현재 페이지 when it is open, then
/// `rest` (a count, say).
pub(crate) fn current_description(active: bool, rest: Option<String>) -> Option<String> {
    match (active, rest) {
        (true, Some(rest)) => Some(format!("{CURRENT}, {rest}")),
        (true, None) => Some(CURRENT.to_owned()),
        (false, rest) => rest,
    }
}

/// The keyboard focus ring of a custom tab stop, for `focus_visible`: the
/// 2px `--accent` outline of Svelte's `:focus-visible`. It is drawn inset,
/// so it moves no layout and a clipping ancestor (a scrolling list) cannot
/// cut it off.
pub(crate) fn focus_ring(style: StyleRefinement, accent: impl Into<Hsla>) -> StyleRefinement {
    style.shadow(vec![BoxShadow::new(px(0.), px(0.), accent.into())
        .spread_radius(px(2.))
        .inset()])
}

/// A click handler that also answers VoiceOver's press. Without it GPUI
/// turns the press into a synthetic mouse click at the node's centre, which
/// can miss; every custom div with a role and a click handler uses this
/// instead of `on_click`.
pub(crate) trait Press: StatefulInteractiveElement {
    fn on_press(self, listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        let listener = Rc::new(listener);
        let press = listener.clone();
        self.on_click(move |event, window, cx| listener(event, window, cx))
            .on_a11y_action(accesskit::Action::Click, move |_, window, cx| {
                press(&ClickEvent::default(), window, cx)
            })
    }
}

impl<E: StatefulInteractiveElement> Press for E {}

/// Marks a node as a live region, for nodes whose role and label the caller
/// sets itself (a banner with an icon, say).
pub(crate) trait LiveRegion {
    fn live(self, mode: accesskit::Live) -> Live;
}

impl LiveRegion for Stateful<Div> {
    fn live(self, mode: accesskit::Live) -> Live {
        Live {
            element: self,
            mode,
        }
    }
}

/// A div announced as a live region. GPUI has no `aria-live` setter, so this
/// wraps the div and adds it to the node the div writes.
///
/// VoiceOver speaks a live node's value (accesskit_macos announces when a
/// live node with a value appears or its value changes), Narrator its name;
/// so a status or alert keeps its label (its name, which a group needs)
/// and gets the same text as its value. A `Label` already holds its text
/// as the value. Keep the id stable while the text changes: an unchanged
/// value on a re-render announces nothing.
pub(crate) struct Live {
    element: Stateful<Div>,
    mode: accesskit::Live,
}

impl Styled for Live {
    fn style(&mut self) -> &mut StyleRefinement {
        self.element.style()
    }
}

impl InteractiveElement for Live {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.element.interactivity()
    }
}

impl StatefulInteractiveElement for Live {}

impl ParentElement for Live {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.element.extend(elements)
    }
}

impl Element for Live {
    type RequestLayoutState = <Stateful<Div> as Element>::RequestLayoutState;
    type PrepaintState = <Stateful<Div> as Element>::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        Element::id(&self.element)
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        Element::source_location(&self.element)
    }

    fn a11y_role(&self) -> Option<Role> {
        Element::a11y_role(&self.element)
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        Element::write_a11y_info(&self.element, node);
        if node.value().is_none() {
            if let Some(label) = node.label().map(str::to_owned) {
                node.set_value(label);
            }
        }
        node.set_live(self.mode);
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        Element::a11y_synthetic_children(&mut self.element, prepaint, builder)
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        Element::request_layout(&mut self.element, id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.element
            .prepaint(id, inspector_id, bounds, request_layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        Element::paint(
            &mut self.element,
            id,
            inspector_id,
            bounds,
            request_layout,
            prepaint,
            window,
            cx,
        )
    }
}

/// Keeps keyboard focus on something drawn. GPUI leaves focus on an element
/// that stops rendering (a page left with focus on a control whose owner
/// lives on, such as the calendar grid), and while that element's handle is
/// alive `window.focused()` still returns it: Tab, dispatched from the
/// focused element, then reaches no binding, and gpui-base's Tab for an
/// unfocused window does not run either. On the frame focus is lost this
/// moves it to `fallback` when that is drawn, else clears it, which gives
/// Tab back to the unfocused path (the first tab stop). A dropped handle
/// already reads as unfocused, and an intentional blur is left alone.
pub(crate) fn keep_focus_drawn<T: 'static>(
    window: &mut Window,
    cx: &mut Context<T>,
    fallback: impl Fn(&T) -> Option<FocusHandle> + 'static,
) -> Subscription {
    cx.on_focus_lost(window, move |this, window, cx| {
        let Some(focused) = window.focused(cx) else {
            return;
        };
        if focused.is_rendered(window) {
            return;
        }
        match fallback(this).filter(|fallback| fallback.is_rendered(window)) {
            Some(fallback) => window.focus(&fallback, cx),
            None => window.blur(cx),
        }
        // GPUI schedules no frame for focus moved by a focus-lost listener,
        // so draw one to report the new focus (focus ring, VoiceOver).
        window.on_next_frame(|window, _| window.refresh());
    })
}

/// Whether keyboard focus is inside `handle`'s element, for controls shown
/// only on hover or focus (Svelte's `:focus-within` reveal, which WebKit
/// gives only to keyboard focus). Focus that arrives by mouse does not count;
/// focus that arrives by keyboard keeps counting until it leaves, even after
/// the mouse moves (GPUI counts a mouse move as mouse input). `key` must be
/// unique to the element in the window.
pub(crate) fn keyboard_focus_within(
    key: impl Into<ElementId>,
    handle: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let latch = window.use_keyed_state(key, cx, |_, _| false);
    let inside = handle.contains_focused(window, cx);
    let revealed = inside && (*latch.read(cx) || window.last_input_was_keyboard());
    if *latch.read(cx) != revealed {
        latch.write(cx, revealed);
    }
    revealed
}

// Keyboard focus scrolling. GPUI scrolls nothing into view when focus
// moves (only `List` consumes `request_autoscroll`), and it exposes no
// bounds for the focused element. So the parts of a scrolling container
// that hold tab stops are wrapped in `reveal`, which records its bounds
// and puts a focus id on its own dispatch node (never a tab stop, and with
// no mouse-down focusing, unlike `track_focus`), so containment can be
// asked; `reveal_scope` wraps the scrolling div and, when keyboard focus
// moves onto a new element, scrolls its `ScrollHandle` until the smallest
// unit holding that focus is in view.

/// Units recorded during the prepaint of each open `reveal_scope`,
/// innermost last.
#[derive(Default)]
struct RevealScopes(Vec<Vec<RevealUnit>>);

impl Global for RevealScopes {}

/// The ids of the units being prepainted, outermost first. A unit's state
/// is keyed by this whole path under the element id stack: a unit pushes
/// no id onto that stack (its child keeps its own global id), so two
/// sibling containers built by one helper, each inside its own unit, would
/// otherwise give their units the same key.
#[derive(Default)]
struct RevealPath(Vec<ElementId>);

impl Global for RevealPath {}

/// Runs `f` with `path` pushed onto the element id stack.
fn with_unit_id<R>(
    window: &mut Window,
    path: &[ElementId],
    f: impl FnOnce(&GlobalElementId, &mut Window) -> R,
) -> R {
    match path {
        [] => unreachable!("a unit's path holds its own id"),
        [last] => window.with_global_id(last.clone(), f),
        [first, rest @ ..] => window.with_id(first.clone(), |window| with_unit_id(window, rest, f)),
    }
}

struct RevealUnit {
    handle: FocusHandle,
    bounds: Bounds<Pixels>,
}

/// Space kept between a revealed unit and the container's edge.
const REVEAL_MARGIN: f32 = 12.;

/// Marks `child` as a part of a scrolling container that keyboard focus
/// scrolls into view. `id` keys the unit's own state and must be unique
/// among its siblings; it is not pushed onto the element id stack, so the
/// child keeps its own global id (its focus handles, keyed state and
/// accessibility node do not depend on the unit's position).
pub(crate) fn reveal(id: impl Into<ElementId>, child: impl IntoElement) -> Reveal {
    Reveal {
        id: id.into(),
        child: Some(child.into_any_element()),
    }
}

/// For a roving group, whose one focus handle moves between elements: the
/// scope finds the newly focused element's unit only in the frame after it
/// is drawn, so a key handler that moves the handle asks for that frame.
pub(crate) fn recheck_reveal(window: &Window) {
    window.on_next_frame(|window, _| window.refresh());
}

/// A div whose every child is a [`reveal`] unit, keyed by position. Used for
/// the root of each page, pane and section list inside a scrolling
/// container, so every tab stop in it lies in some unit whatever control it
/// is (a hint button, a toolbar button, a field) without wrapping each one;
/// finer units inside (rows, chips) still win, as the smallest unit holding
/// focus is the one revealed.
/// Its units are keyed by the call site and position, so sibling
/// containers (a nav column beside a pane) never share a key.
#[track_caller]
pub(crate) fn sections() -> Sections {
    Sections {
        inner: div(),
        site: Arc::new(ElementId::CodeLocation(*core::panic::Location::caller())),
        count: 0,
    }
}

/// See [`sections`].
pub(crate) struct Sections {
    inner: Div,
    site: Arc<ElementId>,
    count: usize,
}

impl Styled for Sections {
    fn style(&mut self) -> &mut StyleRefinement {
        self.inner.style()
    }
}

impl InteractiveElement for Sections {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.inner.interactivity()
    }
}

impl ParentElement for Sections {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        for element in elements {
            self.inner.extend([reveal(
                ElementId::NamedChild(self.site.clone(), self.count.to_string().into()),
                element,
            )
            .into_any_element()]);
            self.count += 1;
        }
    }
}

impl Element for Sections {
    type RequestLayoutState = <Div as Element>::RequestLayoutState;
    type PrepaintState = <Div as Element>::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        Element::id(&self.inner)
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        Element::source_location(&self.inner)
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.inner.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.inner
            .prepaint(id, inspector_id, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner
            .paint(id, inspector_id, bounds, layout, prepaint, window, cx)
    }

    // The root's own role and name (a labelled group, say) are the inner
    // div's; without these the root would add no accessibility node.
    fn a11y_role(&self) -> Option<Role> {
        self.inner.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.inner.write_a11y_info(node);
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        self.inner.a11y_synthetic_children(prepaint, builder);
    }
}

/// Each of `children` as a [`reveal`] unit, keyed by `prefix` and position.
pub(crate) fn reveal_each(
    prefix: &'static str,
    children: impl IntoIterator<Item = impl IntoElement>,
) -> impl Iterator<Item = Reveal> {
    children
        .into_iter()
        .enumerate()
        .map(move |(index, child)| reveal((prefix, index), child))
}

/// See [`reveal`].
pub(crate) struct Reveal {
    id: ElementId,
    child: Option<AnyElement>,
}

impl Element for Reveal {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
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
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let path = {
            let path = &mut cx.default_global::<RevealPath>().0;
            path.push(self.id.clone());
            path.clone()
        };
        // The path is pushed only around this lookup, not around the child.
        let handle = with_unit_id(window, &path, |id, window| {
            window.with_element_state(id, |handle, _| {
                let handle: FocusHandle = handle.unwrap_or_else(|| cx.focus_handle());
                (handle.clone(), handle)
            })
        });
        window.set_focus_handle(&handle, cx);
        if let Some(scope) = cx.default_global::<RevealScopes>().0.last_mut() {
            scope.push(RevealUnit { handle, bounds });
        }
        child.prepaint(window, cx);
        cx.default_global::<RevealPath>().0.pop();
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

/// Wraps a scrolling div that tracks `scroll`, scrolling the `reveal`
/// units inside it into view as keyboard focus reaches them.
pub(crate) fn reveal_scope(
    id: impl Into<ElementId>,
    scroll: &ScrollHandle,
    child: impl IntoElement,
) -> RevealScope {
    RevealScope {
        id: id.into(),
        scroll: scroll.clone(),
        child: Some(child.into_any_element()),
    }
}

/// See [`reveal_scope`].
pub(crate) struct RevealScope {
    id: ElementId,
    scroll: ScrollHandle,
    child: Option<AnyElement>,
}

/// What a scope last saw focused (the element and its smallest unit), so it
/// scrolls only when keyboard focus moves, not while the user scrolls away.
/// Weak: a strong handle here kept a closed reader's handle alive, so
/// `window.focused()` still returned it and Tab, which GPUI dispatches from
/// the focused element, found no element and did nothing.
#[derive(Default)]
struct ScopeState {
    seen: Option<(WeakFocusHandle, Option<WeakFocusHandle>)>,
}

impl Element for RevealScope {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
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
        cx.default_global::<RevealScopes>().0.push(Vec::new());
        child.prepaint(window, cx);
        let units = cx
            .default_global::<RevealScopes>()
            .0
            .pop()
            .unwrap_or_default();
        let focused = window.focused(cx);
        let collided = std::cell::Cell::new(false);
        // Containment is read from the last drawn frame; a unit drawn for
        // the first time is found on the next frame, which then reveals.
        let unit = focused.as_ref().and_then(|focused| {
            units
                .iter()
                .filter(|unit| unit.handle.contains(focused, window))
                // Two units with one handle (a repeated id among siblings)
                // map to one node, so containment cannot tell them apart:
                // reveal nothing rather than the wrong one.
                .filter(|unit| {
                    let shared = units
                        .iter()
                        .filter(|other| other.handle == unit.handle)
                        .count();
                    if shared > 1 {
                        collided.set(true);
                    }
                    shared == 1
                })
                .min_by(|a, b| {
                    let size =
                        |unit: &RevealUnit| (unit.bounds.size.height, unit.bounds.size.width);
                    size(a)
                        .partial_cmp(&size(b))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });
        let seen = focused.as_ref().map(|focused| {
            (
                focused.downgrade(),
                unit.map(|unit| unit.handle.downgrade()),
            )
        });
        // Read every frame, so the state also survives frames with nothing
        // focused.
        let moved = window.with_element_state(id.expect("an id"), |state, _| {
            let mut state: ScopeState = state.unwrap_or_default();
            let moved = state.seen != seen;
            state.seen = seen;
            (moved, state)
        });
        // A bug to fix (a repeated unit id), reported once per focus move
        // rather than every frame, and without stopping the app.
        if moved && collided.get() {
            eprintln!("Reveal: units share a focus handle; focus is not scrolled into view.");
        }
        // Only keyboard moves (Tab, arrow keys, the skip link) scroll; a
        // click already lands on something in view.
        if !moved || !window.last_input_was_keyboard() {
            return;
        }
        let Some(unit) = unit else {
            return;
        };
        let viewport = self.scroll.bounds();
        let delta = reveal_delta(
            (viewport.top(), viewport.bottom()),
            (unit.bounds.top(), unit.bounds.bottom()),
            px(REVEAL_MARGIN),
        );
        if delta == px(0.) {
            return;
        }
        let mut offset = self.scroll.offset();
        offset.y = (offset.y + delta).clamp(-self.scroll.max_offset().y, px(0.));
        let scroll = self.scroll.clone();
        // Drawing ignores invalidation, so the new offset lands next frame.
        window.on_next_frame(move |window, _| {
            scroll.set_offset(offset);
            window.refresh();
        });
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

/// How far to move content (positive: down) so that `unit` (top, bottom)
/// shows inside `viewport` (top, bottom) with `margin` to spare, moving as
/// little as possible: nothing when it is already in view, and for a unit
/// taller than the view, nothing while any of it shows (the focused part
/// may be the visible one), else its nearer edge is brought in.
fn reveal_delta(viewport: (Pixels, Pixels), unit: (Pixels, Pixels), margin: Pixels) -> Pixels {
    let (top, bottom) = (viewport.0 + margin, viewport.1 - margin);
    let (unit_top, unit_bottom) = unit;
    if unit_bottom - unit_top > bottom - top {
        if unit_bottom <= viewport.0 {
            return bottom - unit_bottom;
        }
        if unit_top >= viewport.1 {
            return top - unit_top;
        }
        return px(0.);
    }
    if unit_top < top {
        top - unit_top
    } else if unit_bottom > bottom {
        bottom - unit_bottom
    } else {
        px(0.)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        alert, current_description, focus_ring, heading, label, live_status, reveal_delta,
        sections, status, LiveRegion as _,
    };
    use gpui_kit::{
        accesskit, div, px, rgb, Element, Hsla, InteractiveElement as _, ParentElement as _, Role,
        StatefulInteractiveElement as _, StyleRefinement, Styled as _,
    };

    fn node_of(element: &impl Element) -> accesskit::Node {
        let mut node = accesskit::Node::new(element.a11y_role().expect("a role"));
        element.write_a11y_info(&mut node);
        node
    }

    #[test]
    fn the_open_entry_says_so_before_its_count() {
        assert_eq!(
            current_description(true, Some("읽지 않은 공지 3개".into())).as_deref(),
            Some("현재 페이지, 읽지 않은 공지 3개")
        );
        assert_eq!(
            current_description(true, None).as_deref(),
            Some("현재 페이지")
        );
        assert_eq!(
            current_description(false, Some("남은 과제 2개".into())).as_deref(),
            Some("남은 과제 2개")
        );
        assert_eq!(current_description(false, None), None);
    }

    #[test]
    fn a_heading_is_named_by_its_text_at_its_level() {
        let node = node_of(&heading("title", 1, "받은 소식"));
        assert_eq!(node.role(), Role::Heading);
        assert_eq!(node.label(), Some("받은 소식"));
        assert_eq!(node.level(), Some(1));
        assert_eq!(node.live(), None);
    }

    #[test]
    fn a_label_holds_its_text_once_as_its_value() {
        let node = node_of(&label("note", "정보원이 꺼져 있습니다"));
        assert_eq!(node.role(), Role::Label);
        assert_eq!(node.value(), Some("정보원이 꺼져 있습니다"));
        assert_eq!(node.label(), None);

        let node = node_of(&label("message", "삭제할까요?").live(accesskit::Live::Assertive));
        assert_eq!(node.value(), Some("삭제할까요?"));
        assert_eq!(node.label(), None);
        assert_eq!(node.live(), Some(accesskit::Live::Assertive));
    }

    #[test]
    fn a_plain_status_is_named_but_silent() {
        let node = node_of(&status("sync", "마지막 확인 오후 3:00"));
        assert_eq!(node.role(), Role::Status);
        assert_eq!(node.label(), Some("마지막 확인 오후 3:00"));
        assert_eq!(node.live(), None);
        assert_eq!(node.value(), None);
    }

    #[test]
    fn live_nodes_carry_their_text_as_value_for_voiceover() {
        let node = node_of(&live_status("loading", "불러오는 중입니다…").text_size(px(12.)));
        assert_eq!(node.role(), Role::Status);
        assert_eq!(node.live(), Some(accesskit::Live::Polite));
        assert_eq!(node.label(), Some("불러오는 중입니다…"));
        assert_eq!(node.value(), Some("불러오는 중입니다…"));

        let node = node_of(&alert("error", "저장하지 못했습니다"));
        assert_eq!(node.role(), Role::Alert);
        assert_eq!(node.live(), Some(accesskit::Live::Assertive));
        assert_eq!(node.value(), Some("저장하지 못했습니다"));
    }

    #[test]
    fn a_custom_live_node_keeps_its_own_label() {
        let element = div()
            .id("notice")
            .role(Role::Status)
            .aria_label("설정을 저장했습니다")
            .child("✓")
            .live(accesskit::Live::Polite);
        let node = node_of(&element);
        assert_eq!(node.value(), Some("설정을 저장했습니다"));
    }

    #[test]
    fn the_focus_ring_is_drawn_inside_the_element() {
        let accent = rgb(0x0a62d0);
        let shadows = focus_ring(StyleRefinement::default(), accent)
            .box_shadow
            .expect("a ring");
        assert_eq!(shadows.len(), 1);
        // Inset, so it moves no layout and a clipping list keeps it whole.
        assert!(shadows[0].inset);
        assert_eq!(shadows[0].spread_radius, px(2.));
        assert_eq!(shadows[0].blur_radius, px(0.));
        assert_eq!(shadows[0].color, Hsla::from(accent));
    }

    /// A 400 px view from y 100 to 500, kept 12 px clear of its edges.
    fn delta(top: f32, bottom: f32) -> f32 {
        let delta = reveal_delta((px(100.), px(500.)), (px(top), px(bottom)), px(12.));
        f32::from(delta)
    }

    #[test]
    fn a_unit_in_view_does_not_scroll() {
        assert_eq!(delta(112., 488.), 0.);
        assert_eq!(delta(200., 240.), 0.);
    }

    #[test]
    fn a_unit_below_or_above_scrolls_just_enough() {
        // Below: content moves up until its bottom sits 12 px over the edge.
        assert_eq!(delta(520., 560.), 488. - 560.);
        // Partly below.
        assert_eq!(delta(480., 520.), 488. - 520.);
        // Above: content moves down until its top sits 12 px under the edge.
        assert_eq!(delta(40., 80.), 112. - 40.);
        assert_eq!(delta(90., 130.), 112. - 90.);
    }

    #[test]
    fn a_unit_taller_than_the_view_scrolls_only_when_out_of_sight() {
        // Any part showing: the focused part may be the one in view.
        assert_eq!(delta(50., 900.), 0.);
        assert_eq!(delta(300., 900.), 0.);
        // Wholly below: its top comes in; wholly above: its bottom.
        assert_eq!(delta(600., 1200.), 112. - 600.);
        assert_eq!(delta(-800., 90.), 488. - 90.);
    }

    #[test]
    fn a_sections_root_keeps_its_role_and_name() {
        let root = sections()
            .id("feed-settings")
            .role(Role::Group)
            .aria_label("공지 피드")
            .child("피드");
        let node = node_of(&root);
        assert_eq!(node.role(), Role::Group);
        assert_eq!(node.label(), Some("공지 피드"));
    }
}
