//! Motion: durations from `.impeccable/design.json`, the ease-out curve and
//! the reduced-motion policy (`docs/DESIGN.md`, "Motion").
//!
//! Reduced motion follows macOS: movement stops and fades stay, so an
//! entrance still shows that something arrived. GPUI's `with_animation` and
//! gpui-base's springs and presence draw their end state at once while
//! `App::reduce_motion` is set, so an entrance that keeps its fade goes
//! through [`Enter`]. gpui-base reads the OS setting into `reduce_motion` at
//! startup and [`follow_os`] reads it again.

use gpui_kit::{
    point, px, quad, transparent_black, AnyElement, App, BorderStyle, Bounds, Corners,
    DispatchPhase, Element, ElementId, Global, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, IntoElement, LayoutId, MouseMoveEvent, Pixels, Point, Refineable as _,
    SharedString, Style, StyleRefinement, Styled, Window,
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// Views, panes and page swaps fading in.
pub(crate) const ENTRY_FADE: u64 = 140;

/// The save notice rising into place and setup steps entering from the side.
pub(crate) const FLY: u64 = 180;

/// An inserted picker chip growing in; GPUI has no element scale, so it
/// only fades.
pub(crate) const POP: u64 = 160;

/// A hover highlight fading in; quick, so it never lags the pointer.
pub(crate) const HOVER_IN: u64 = 80;

/// A hover highlight fading out; softer than the fade in.
pub(crate) const HOVER_OUT: u64 = 180;

/// A progress bar easing between status polls.
pub(crate) const PROGRESS: u64 = 400;

/// One pass of a running progress bar's sheen (`progress-sheen`).
pub(crate) const PROGRESS_SHEEN: u64 = 1800;

/// One pass of an indeterminate progress bar's sweep (`progress-sweep`).
pub(crate) const PROGRESS_SWEEP: u64 = 1300;

/// Cubic ease-out.
fn cubic_out(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

/// Reads the OS reduced-motion setting again. gpui-base reads it only at
/// startup and does not follow changes on macOS or Windows, so the window
/// calls this whenever it becomes active.
pub(crate) fn follow_os(cx: &mut App) {
    gpui_kit::base::apply_system_reduce_motion(cx);
}

/// An entrance: the element fades in over `ms` and, unless reduced motion
/// is on, travels into place from an offset.
#[derive(Clone, Copy)]
pub(crate) struct Enter {
    duration: Duration,
    from: Point<Pixels>,
}

impl Enter {
    /// Fades in over `ms` milliseconds, in place.
    pub(crate) fn fade(ms: u64) -> Self {
        Self {
            duration: Duration::from_millis(ms),
            from: point(px(0.), px(0.)),
        }
    }

    /// Also travels from `x`, `y` pixels away from its place.
    pub(crate) fn from(self, x: f32, y: f32) -> Self {
        Self {
            from: point(px(x), px(y)),
            ..self
        }
    }

    /// Opacity and the remaining share of the travel `elapsed` into the
    /// entrance. Under reduced motion the fade keeps its timing and the
    /// element starts in place.
    fn sample(&self, elapsed: Duration, reduce_motion: bool) -> (f32, f32) {
        let progress = if self.duration.is_zero() {
            1.
        } else {
            (elapsed.as_secs_f32() / self.duration.as_secs_f32()).min(1.)
        };
        let eased = cubic_out(progress);
        (eased, if reduce_motion { 0. } else { 1. - eased })
    }
}

/// Plays [`Enter`] the first time an element with this ID is drawn.
pub(crate) trait EnterExt: Styled + IntoElement + Sized + 'static {
    /// Enters once per `id`: a new ID (a new page, notice or step) plays the
    /// entrance again, as `with_animation` does.
    fn enter(self, id: impl Into<ElementId>, enter: Enter) -> Entering<Self> {
        Entering {
            id: id.into(),
            element: Some(self),
            enter,
        }
    }
}

impl<E: Styled + IntoElement + 'static> EnterExt for E {}

pub(crate) struct Entering<E> {
    id: ElementId,
    element: Option<E>,
    enter: Enter,
}

struct EnterState {
    started: Instant,
}

impl<E: Styled + IntoElement + 'static> Element for Entering<E> {
    /// The child and the offset it is still travelling from.
    type RequestLayoutState = (AnyElement, Point<Pixels>);
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let now = cx.background_executor().now();
        let started = window.with_element_state(id.expect("Entering has an ID"), |state, _| {
            let state = state.unwrap_or(EnterState { started: now });
            (state.started, state)
        });
        let elapsed = now.saturating_duration_since(started);
        let (opacity, travel) = self.enter.sample(elapsed, cx.reduce_motion());
        if elapsed < self.enter.duration {
            window.request_animation_frame();
        }
        let element = self.element.take().expect("laid out once");
        let mut element = if opacity < 1. {
            element.opacity(opacity).into_any_element()
        } else {
            element.into_any_element()
        };
        let offset = point(self.enter.from.x * travel, self.enter.from.y * travel);
        (element.request_layout(window, cx), (element, offset))
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (element, offset): &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        // A paint offset, not a layout one: nothing around the element
        // reflows while it travels.
        window.with_element_offset(*offset, |window| element.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (element, _): &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        element.paint(window, cx);
    }
}

/// A hover highlight that eases in and out under its parent's content, in
/// place of an instant `.hover(|s| s.bg(..))`. Add it as the parent's first
/// child (so the rest paints over it) on a `relative()` parent with the
/// same `radius`. It covers the parent, tracks the pointer through its own
/// hitbox, which never blocks the parent's, and needs no view state. Its
/// fade is a color change, so reduced motion keeps it.
pub(crate) fn hover_layer(
    id: impl Into<ElementId>,
    color: impl Into<Hsla>,
    radius: Pixels,
) -> HoverLayer {
    HoverLayer {
        id: id.into(),
        group: None,
        fill: Some(color.into()),
        border: None,
        radius,
        style: StyleRefinement::default(),
    }
    .absolute()
    .top_0()
    .left_0()
    .bottom_0()
    .right_0()
}

/// A hover border easing over the parent's 1 px border, in place of an
/// instant `.hover(|s| s.border_color(..))`; placed as [`hover_layer`] is.
/// A radius above half the height draws a full pill (`rounded_full`).
pub(crate) fn hover_outline(
    id: impl Into<ElementId>,
    color: impl Into<Hsla>,
    radius: Pixels,
) -> HoverLayer {
    HoverLayer {
        fill: None,
        ..hover_layer(id, transparent_black(), radius)
    }
    .border(color)
}

pub(crate) struct HoverLayer {
    id: ElementId,
    group: Option<SharedString>,
    fill: Option<Hsla>,
    border: Option<Hsla>,
    radius: Pixels,
    style: StyleRefinement,
}

impl HoverLayer {
    /// Shares the highlight with [`HoverOpacityExt::hover_opacity`] children
    /// under `group`, as `.group()` does for `.group_hover()`.
    pub(crate) fn group(mut self, group: impl Into<SharedString>) -> Self {
        self.group = Some(group.into());
        self
    }

    /// Also eases the parent's 1 px border to `color`: the layer then
    /// reaches over that border.
    pub(crate) fn border(mut self, color: impl Into<Hsla>) -> Self {
        self.border = Some(color.into());
        self.top(px(-1.))
            .left(px(-1.))
            .bottom(px(-1.))
            .right(px(-1.))
    }
}

impl Styled for HoverLayer {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

/// The highlight's strength, 0 to 1, moving towards `target` since
/// `started` from `from`.
#[derive(Clone, Copy)]
struct Highlight {
    from: f32,
    target: f32,
    started: Instant,
}

impl Highlight {
    fn at_rest(level: f32, now: Instant) -> Self {
        Self {
            from: level,
            target: level,
            started: now,
        }
    }

    /// The strength `elapsed` into the change and whether it still moves.
    /// The fade in is quicker than the fade out, and a reversal mid-way
    /// takes only its share of the time.
    fn level(&self, elapsed: Duration) -> (f32, bool) {
        let ms = if self.target > self.from {
            HOVER_IN
        } else {
            HOVER_OUT
        };
        let duration = Duration::from_millis(ms).mul_f32((self.target - self.from).abs());
        if duration.is_zero() || elapsed >= duration {
            return (self.target, false);
        }
        let eased = cubic_out(elapsed.as_secs_f32() / duration.as_secs_f32());
        (self.from + (self.target - self.from) * eased, true)
    }
}

impl Element for HoverLayer {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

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
        let mut style = Style::default();
        style.refine(&self.style);
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        _: &mut App,
    ) -> Hitbox {
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let now = cx.background_executor().now();
        let hovered = hitbox.is_hovered(window);
        let target = if hovered { 1. } else { 0. };
        let ((level, moving), highlight) = window.with_element_state(
            id.expect("HoverLayer has an ID"),
            |state: Option<Highlight>, _| {
                // A row drawn under the pointer starts lit, not fading in.
                let mut highlight = state.unwrap_or(Highlight::at_rest(target, now));
                let elapsed = now.saturating_duration_since(highlight.started);
                if highlight.target != target {
                    let (current, _) = highlight.level(elapsed);
                    highlight = Highlight {
                        from: current,
                        target,
                        started: now,
                    };
                }
                let sample = highlight.level(now.saturating_duration_since(highlight.started));
                ((sample, highlight), highlight)
            },
        );
        if moving {
            window.request_animation_frame();
        }
        if let Some(group) = &self.group {
            let groups = &mut cx.default_global::<HoverGroups>().0;
            if moving || hovered {
                groups.insert(group.clone(), highlight);
            } else {
                groups.remove(group);
            }
        }
        if level > 0. {
            let fade =
                |color: Option<Hsla>| color.map_or(transparent_black(), |c| c.opacity(level));
            window.paint_quad(quad(
                bounds,
                Corners::all(self.radius).clamp_radii_for_quad_size(bounds.size),
                fade(self.fill),
                px(if self.border.is_some() { 1. } else { 0. }),
                fade(self.border),
                BorderStyle::default(),
            ));
        }
        // As a `.hover()` style does: draw again when the pointer crosses
        // the edge.
        let view = window.current_view();
        let hitbox = hitbox.clone();
        window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture && hitbox.is_hovered(window) != hovered {
                cx.notify(view);
            }
        });
    }
}

/// The highlights of hover layers with a group, for the children that fade
/// with them. A group leaves once its highlight is out and at rest.
#[derive(Default)]
struct HoverGroups(HashMap<SharedString, Highlight>);

impl Global for HoverGroups {}

/// Fades an element with its row's hover layer, in place of an instant
/// `.group_hover(group, |s| s.opacity(..))`.
pub(crate) trait HoverOpacityExt: Styled + IntoElement + Sized + 'static {
    /// Opacity `rest` while the row is not hovered and `hover` while it is,
    /// easing with the highlight of the [`HoverLayer`] in `group`.
    fn hover_opacity(
        self,
        group: impl Into<SharedString>,
        rest: f32,
        hover: f32,
    ) -> HoverOpacity<Self> {
        HoverOpacity {
            group: group.into(),
            element: Some(self),
            rest,
            hover,
        }
    }
}

impl<E: Styled + IntoElement + 'static> HoverOpacityExt for E {}

pub(crate) struct HoverOpacity<E> {
    group: SharedString,
    element: Option<E>,
    rest: f32,
    hover: f32,
}

impl<E: Styled + IntoElement + 'static> Element for HoverOpacity<E> {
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
        // The layer paints before this lays out again, so this reads the
        // highlight it last painted, one frame behind at most.
        let now = cx.background_executor().now();
        let (level, moving) = cx
            .default_global::<HoverGroups>()
            .0
            .get(&self.group)
            .map_or((0., false), |highlight| {
                highlight.level(now.saturating_duration_since(highlight.started))
            });
        if moving {
            window.request_animation_frame();
        }
        let opacity = self.rest + (self.hover - self.rest) * level;
        let mut element = self
            .element
            .take()
            .expect("laid out once")
            .opacity(opacity)
            .into_any_element();
        (element.request_layout(window, cx), element)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        element.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        element.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ease_out_starts_fast_and_ends_at_rest() {
        assert_eq!(cubic_out(0.), 0.);
        assert_eq!(cubic_out(1.), 1.);
        assert_eq!(cubic_out(0.5), 0.875);
    }

    #[test]
    fn an_entrance_fades_and_travels_into_place() {
        let rise = Enter::fade(200).from(0., 8.);
        assert_eq!(rise.sample(Duration::ZERO, false), (0., 1.));
        assert_eq!(
            rise.sample(Duration::from_millis(100), false),
            (0.875, 0.125)
        );
        assert_eq!(rise.sample(Duration::from_millis(200), false), (1., 0.));
        assert_eq!(rise.sample(Duration::from_secs(5), false), (1., 0.));
    }

    #[test]
    fn reduced_motion_keeps_the_fade_and_drops_the_travel() {
        let rise = Enter::fade(200).from(12., 0.);
        assert_eq!(rise.sample(Duration::ZERO, true), (0., 0.));
        assert_eq!(rise.sample(Duration::from_millis(100), true), (0.875, 0.));
        assert_eq!(rise.sample(Duration::from_millis(200), true), (1., 0.));
    }
    #[test]
    fn a_highlight_fades_in_quickly_and_out_softly() {
        let now = Instant::now();
        let fade_in = Highlight {
            from: 0.,
            target: 1.,
            started: now,
        };
        assert_eq!(fade_in.level(Duration::ZERO), (0., true));
        assert_eq!(fade_in.level(Duration::from_millis(40)), (0.875, true));
        assert_eq!(fade_in.level(Duration::from_millis(HOVER_IN)), (1., false));
        let fade_out = Highlight {
            from: 1.,
            target: 0.,
            started: now,
        };
        assert_eq!(fade_out.level(Duration::from_millis(90)), (0.125, true));
        assert_eq!(
            fade_out.level(Duration::from_millis(HOVER_OUT)),
            (0., false)
        );
    }

    #[test]
    fn a_reversed_highlight_takes_only_its_share_of_the_time() {
        let half_out = Highlight {
            from: 0.5,
            target: 0.,
            started: Instant::now(),
        };
        assert_eq!(
            half_out.level(Duration::from_millis(HOVER_OUT / 2)),
            (0., false)
        );
        assert!(half_out.level(Duration::from_millis(HOVER_OUT / 4)).1);
        assert_eq!(
            Highlight::at_rest(1., Instant::now()).level(Duration::ZERO),
            (1., false)
        );
    }
}
