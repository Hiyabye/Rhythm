//! Keyboard focus scrolling. GPUI scrolls nothing into view when focus
//! moves (only `List` consumes `request_autoscroll`), and it exposes no
//! bounds for the focused element. So the parts of a scrolling container
//! that hold tab stops are wrapped in `reveal`, which records its bounds
//! and puts a focus id on its own dispatch node (never a tab stop, and with
//! no mouse-down focusing, unlike `track_focus`), so containment can be
//! asked; `reveal_scope` wraps the scrolling div and, when keyboard focus
//! moves onto a new element, scrolls its `ScrollHandle` until the smallest
//! unit holding that focus is in view.

use super::focus::{reveal_requested, RevealRequests};
use gpui_kit::{component::WindowExt as _, *};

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
pub(crate) const REVEAL_MARGIN: f32 = 12.;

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

/// Adds a reveal unit with a stable key that is unique among its siblings.
pub(crate) trait RevealExt: ParentElement + Sized {
    fn section(self, key: impl Into<ElementId>, child: impl IntoElement) -> Self {
        self.child(reveal(key, child))
    }
}

impl<T: ParentElement> RevealExt for T {}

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
        let (moved, refocused) = window.with_element_state(id.expect("an id"), |state, _| {
            let mut state: ScopeState = state.unwrap_or_default();
            let moved = state.seen != seen;
            let refocused = state.seen.as_ref().map(|(focused, _)| focused)
                != seen.as_ref().map(|(focused, _)| focused);
            state.seen = seen;
            ((moved, refocused), state)
        });
        // A bug to fix (a repeated unit id), reported once per focus move
        // rather than every frame, and without stopping the app.
        if moved && collided.get() {
            eprintln!("Reveal: units share a focus handle; focus is not scrolled into view.");
        }
        // Focus the app moved (`reveal_focus`) scrolls; so does any other
        // focus move except a click, which lands on something in view:
        // keyboard moves (Tab, arrow keys, the skip link) and VoiceOver's
        // (its cursor moves keyboard focus through the Focus action, and a
        // press then needs the element in view, see `offscreen_press`).
        // Without a key press only a new focused element counts, so a list
        // that redraws around a clicked row does not jump to it.
        let requested = reveal_requested(focused.as_ref(), window, cx);
        let keyboard = window.last_input_was_keyboard();
        let clicked =
            |unit: &RevealUnit| !keyboard && unit.bounds.contains(&window.mouse_position());
        let reveal = requested
            || (keyboard && moved)
            || (!keyboard && refocused && !unit.is_some_and(clicked));
        if !reveal {
            return;
        }
        // A request waits for the scope (and frame) that holds its unit.
        let Some(unit) = unit else {
            return;
        };
        if requested {
            let key = window.window_handle().window_id();
            cx.default_global::<RevealRequests>().0.remove(&key);
        }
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
        offscreen_press(&self.scroll, window);
    }
}

/// Makes a VoiceOver press reach a control scrolled out of the window.
/// GPUI answers a press on an element without its own accessibility Click
/// handler (every gpui-component control; our `Press` divs have one) with a
/// synthetic click at the element's last bounds, which for an element
/// scrolled out of sight lies outside the window and hits nothing. A real
/// click never lands outside the window, so a press there is that synthetic
/// click: if it falls in this scope's content, the content scrolls the
/// element to the middle of the view and the click is sent again where the
/// element now is, on the next frame.
fn offscreen_press(scroll: &ScrollHandle, window: &mut Window) {
    let scroll = scroll.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        // Under a modal the page cannot be pressed; scrolling it would only
        // move it under the dialog.
        if phase != DispatchPhase::Capture
            || event.button != MouseButton::Left
            || window.has_active_dialog(cx)
        {
            return;
        }
        let size = window.viewport_size();
        let viewport = scroll.bounds();
        let Some(shift) = press_shift(
            (f32::from(size.width), f32::from(size.height)),
            (
                f32::from(viewport.left()),
                f32::from(viewport.top()),
                f32::from(viewport.right()),
                f32::from(viewport.bottom()),
            ),
            (
                f32::from(scroll.offset().y),
                f32::from(scroll.max_offset().y),
            ),
            (f32::from(event.position.x), f32::from(event.position.y)),
        ) else {
            return;
        };
        cx.stop_propagation();
        let mut offset = scroll.offset();
        offset.y += px(shift);
        scroll.set_offset(offset);
        window.refresh();
        let position = point(event.position.x, event.position.y + px(shift));
        let modifiers = event.modifiers;
        // Its hitbox moves only when the next frame is drawn.
        window.on_next_frame(move |window, _| {
            window.refresh();
            window.on_next_frame(move |window, cx| {
                for input in [
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position,
                        modifiers,
                        click_count: 1,
                        first_mouse: false,
                    }),
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position,
                        modifiers,
                        click_count: 1,
                    }),
                ] {
                    window.dispatch_event(input, cx);
                }
            });
        });
    });
}

/// For a press at `point` (x, y) in a window of `window` (width, height):
/// when the point is outside the window but within the content of a
/// scrolling view (`viewport` left, top, right, bottom, scrolled by
/// `scroll` (offset, max offset), offsets negative downwards), how far to
/// move the content (positive: down) to bring the point to the view's
/// middle, as far as the content scrolls. `None` for a point in the window
/// or outside this view's content.
fn press_shift(
    window: (f32, f32),
    viewport: (f32, f32, f32, f32),
    scroll: (f32, f32),
    point: (f32, f32),
) -> Option<f32> {
    let (width, height) = window;
    let (left, top, right, bottom) = viewport;
    let (offset, max) = scroll;
    let (x, y) = point;
    let inside_window = (0.0..width).contains(&x) && (0.0..height).contains(&y);
    // The content runs from where its top is scrolled to, one view plus the
    // scrollable distance long.
    let content_top = top + offset;
    let content_bottom = content_top + (bottom - top) + max;
    if inside_window || !(left..right).contains(&x) || !(content_top..content_bottom).contains(&y) {
        return None;
    }
    let wanted = (top + bottom) / 2.0 - y;
    let shift = (offset + wanted).clamp(-max, 0.0) - offset;
    (shift != 0.0).then_some(shift)
}

/// How far to move content (positive: down) so that `unit` (top, bottom)
/// shows inside `viewport` (top, bottom) with `margin` to spare, moving as
/// little as possible: nothing when it is already in view, and for a unit
/// taller than the view, nothing while any of it shows (the focused part
/// may be the visible one), else its nearer edge is brought in. Either
/// axis: the reader's tables use it sideways (left, right).
pub(crate) fn reveal_delta(
    viewport: (Pixels, Pixels),
    unit: (Pixels, Pixels),
    margin: Pixels,
) -> Pixels {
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
    use super::{press_shift, reveal_delta};
    use gpui_kit::px;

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

    /// A 1000×800 window whose page column spans x 200–1000 and y 0–800,
    /// scrolled down 300 of 2000.
    fn shift(x: f32, y: f32) -> Option<f32> {
        press_shift(
            (1000., 800.),
            (200., 0., 1000., 800.),
            (-300., 2000.),
            (x, y),
        )
    }

    #[test]
    fn a_press_below_the_window_scrolls_its_point_to_the_middle() {
        // A button 500 px below the window's bottom: content moves up so it
        // sits at y 400.
        assert_eq!(shift(600., 1300.), Some(400. - 1300.));
        // Above the window (scrolled past): content moves down.
        assert_eq!(shift(600., -100.), Some(300.));
    }

    #[test]
    fn a_press_scrolls_only_as_far_as_the_content_goes() {
        // Near the content's end (offset can reach -2000): only 1700 more.
        assert_eq!(shift(600., 2450.), Some(-1700.));
    }

    #[test]
    fn a_press_in_the_window_or_another_column_is_left_alone() {
        // In the window: a real click, or a press on something in view.
        assert_eq!(shift(600., 500.), None);
        // Below the window but in the sidebar's column, not this view's.
        assert_eq!(shift(100., 1300.), None);
        // Past the end of the content.
        assert_eq!(shift(600., 2600.), None);
    }
}
