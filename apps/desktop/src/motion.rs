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
    component::Icon, point, px, quad, radians, relative, size, transparent_black, AnyElement, App,
    AvailableSpace, BorderStyle, Bounds, ContentMask, Corners, DispatchPhase, Element, ElementId,
    Global, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, IntoElement,
    LayoutId, MouseMoveEvent, Pixels, Point, Position, Refineable as _, SharedString, SpringConfig,
    SpringState, Style, StyleRefinement, Styled, Transformation, Window,
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// Views, panes and page swaps fading in.
pub(crate) const ENTRY_FADE: u64 = 140;

/// The save notice rising into place and setup steps entering from the side.
pub(crate) const FLY: u64 = 180;

/// Opening a notice: the reader drills in from the right, and 뒤로 brings
/// the page back from the left.
pub(crate) const DRILL: u64 = 200;
pub(crate) const DRILL_SHIFT: f32 = 24.;

/// How far a month, a meal week or a list page enters from the side it
/// comes from, over [`FLY`].
pub(crate) const STEP_SHIFT: f32 = 12.;

/// An inserted picker chip growing in; GPUI has no element scale, so it
/// only fades.
pub(crate) const POP: u64 = 160;

/// A hover highlight fading in; quick, so it never lags the pointer.
pub(crate) const HOVER_IN: u64 = 80;

/// A hover highlight fading out; softer than the fade in.
pub(crate) const HOVER_OUT: u64 = 180;

/// A disclosure chevron turning between closed and open.
const TURN: u64 = 160;

/// A banner growing and fading in.
const REVEAL_IN: u64 = 180;

/// Leaving: a banner folding away or the save notice fading out; quicker
/// than the way in.
const REVEAL_OUT: u64 = 120;

/// A check mark settling: the period of its underdamped spring, its
/// damping ratio (overshooting by a fifth of its travel, to about 108 %)
/// and when it counts as at rest.
const SETTLE_RESPONSE: Duration = Duration::from_millis(300);
const SETTLE_DAMPING: f32 = 0.45;
const SETTLE_EPSILON: f32 = 0.005;

/// The response of a selection indicator's glide: the period of its
/// critically damped spring, which settles a little after it (`Spring`).
const GLIDE_RESPONSE: Duration = Duration::from_millis(280);

/// How close, in pixels, a glide must come to rest before it stops.
const GLIDE_EPSILON: f32 = 0.5;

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
        self.level_over(elapsed, HOVER_IN, HOVER_OUT)
    }

    /// As [`Self::level`], rising over `rise` and falling over `fall`
    /// milliseconds.
    fn level_over(&self, elapsed: Duration, rise: u64, fall: u64) -> (f32, bool) {
        let ms = if self.target > self.from { rise } else { fall };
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

/// Something that comes and goes (a banner, the save notice) and stays on
/// screen while it leaves. Call it on every render with what is shown now
/// (`None` once it is gone); it returns what to draw: the current value,
/// or the last one while it leaves. Build the element from that value and
/// wrap it with [`Presence::reveal`] or [`Presence::fade_out`]. A value
/// that returns mid-way turns back from where it was. A value already there
/// on the first draw shows at once: the view is new or drawn again (a list
/// back from the reader), and nothing arrived.
pub(crate) fn presence<T: Clone + 'static>(
    id: impl Into<ElementId>,
    current: Option<T>,
    window: &mut Window,
    cx: &mut App,
) -> Option<Presence<T>> {
    let id = id.into();
    let now = cx.background_executor().now();
    let leaving = current.is_none();
    let target = if leaving { 0. } else { 1. };
    let state = window.use_keyed_state(id.clone(), cx, |_, _| PresenceState::<T> {
        last: None,
        change: Highlight::at_rest(target, now),
    });
    let (value, level, moving) = state.update(cx, |state, _| {
        let level_at = |change: &Highlight| {
            change.level_over(
                now.saturating_duration_since(change.started),
                REVEAL_IN,
                REVEAL_OUT,
            )
        };
        if state.change.target != target {
            let (from, _) = level_at(&state.change);
            state.change = Highlight {
                from,
                target,
                started: now,
            };
        }
        if current.is_some() {
            state.last = current;
        }
        let (level, moving) = level_at(&state.change);
        if level == 0. && !moving {
            state.last = None;
        }
        (state.last.clone(), level, moving)
    });
    if moving {
        window.request_animation_frame();
    }
    value.map(|value| Presence {
        id,
        value,
        level,
        leaving,
        reduce_motion: cx.reduce_motion(),
    })
}

struct PresenceState<T> {
    last: Option<T>,
    change: Highlight,
}

/// What [`presence`] says to draw.
pub(crate) struct Presence<T> {
    id: ElementId,
    pub(crate) value: T,
    level: f32,
    leaving: bool,
    reduce_motion: bool,
}

impl<T> Presence<T> {
    /// Whether the reveal occupies its full height. Reduced motion lays it
    /// out at full height while its opacity is still changing.
    pub(crate) fn is_fully_revealed(&self) -> bool {
        !self.leaving && (self.reduce_motion || self.level >= 1.)
    }

    /// Grows and fades in, then fades and folds away, moving what follows
    /// it with its height. `gap` is the gap of the flex column it sits in,
    /// which comes and goes with it. Under reduced motion it only fades and
    /// takes its full height at once. While it leaves it takes no clicks.
    pub(crate) fn reveal(
        &self,
        element: impl Styled + IntoElement + 'static,
        gap: Pixels,
    ) -> Revealing {
        Revealing {
            id: ElementId::from((self.id.clone(), "reveal")),
            child: element.opacity(self.level).into_any_element(),
            height: if self.reduce_motion { 1. } else { self.level },
            gap,
            leaving: self.leaving,
        }
    }

    /// Fades out while it leaves; the way in stays the element's own
    /// ([`Enter`]).
    pub(crate) fn fade_out<E: Styled>(&self, element: E) -> E {
        if self.leaving {
            element.opacity(self.level)
        } else {
            element
        }
    }
}

/// A clip whose height follows a [`Presence`], measured from its child.
pub(crate) struct Revealing {
    id: ElementId,
    child: AnyElement,
    height: f32,
    gap: Pixels,
    leaving: bool,
}

impl Element for Revealing {
    type RequestLayoutState = ();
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
        let measured = window.with_element_state(
            id.expect("Revealing has an ID"),
            |state: Option<Pixels>, _| {
                let height = state.unwrap_or_default();
                (height, height)
            },
        );
        // The column's gap before it is part of the height that grows, and
        // the negative margin takes it back while nothing shows, so the
        // page below moves by exactly what appears.
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = ((measured + self.gap) * self.height).into();
        style.margin.bottom = (-self.gap).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let measured = self
            .child
            .layout_as_root(
                size(
                    AvailableSpace::Definite(bounds.size.width),
                    AvailableSpace::MinContent,
                ),
                window,
                cx,
            )
            .height;
        let changed = window.with_element_state(
            id.expect("Revealing has an ID"),
            |state: Option<Pixels>, _| (state != Some(measured), measured),
        );
        if changed {
            window.request_animation_frame();
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.child.prepaint_at(bounds.origin, window, cx);
        });
        if self.leaving {
            // Over the child's hitboxes: a leaving banner's buttons no
            // longer answer.
            window.insert_hitbox(bounds, HitboxBehavior::BlockMouse);
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.child.paint(window, cx);
        });
    }
}

/// A disclosure chevron (pointing right while closed) that turns a quarter
/// down as it opens and back as it closes, easing over 160 ms. A turn is
/// movement, so under reduced motion it points the new way at once.
pub(crate) fn turning(id: impl Into<ElementId>, icon: Icon, open: bool) -> Turning {
    Turning {
        id: id.into(),
        icon: Some(icon),
        open,
    }
}

pub(crate) struct Turning {
    id: ElementId,
    icon: Option<Icon>,
    open: bool,
}

impl Element for Turning {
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
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let now = cx.background_executor().now();
        let target = if self.open { 1. } else { 0. };
        let reduce_motion = cx.reduce_motion();
        let (turn, moving) = window.with_element_state(
            id.expect("Turning has an ID"),
            |state: Option<Highlight>, _| {
                // Drawn first in either state, it starts at rest there.
                let mut change = state.unwrap_or(Highlight::at_rest(target, now));
                let elapsed = now.saturating_duration_since(change.started);
                if change.target != target {
                    let (from, _) = change.level_over(elapsed, TURN, TURN);
                    change = Highlight {
                        from,
                        target,
                        started: now,
                    };
                }
                if reduce_motion {
                    change = Highlight::at_rest(target, now);
                }
                let sample =
                    change.level_over(now.saturating_duration_since(change.started), TURN, TURN);
                (sample, change)
            },
        );
        if moving {
            window.request_animation_frame();
        }
        let mut icon = self
            .icon
            .take()
            .expect("laid out once")
            .rotate(radians(std::f32::consts::FRAC_PI_2 * turn))
            .into_any_element();
        (icon.request_layout(window, cx), icon)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        icon: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        icon.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        icon: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        icon.paint(window, cx);
    }
}

/// A slot whose height eases to its new content's when that content is
/// swapped for another (a row opening into its edit form and back, a
/// 삭제 button turning into its confirmation). `key` names what it holds:
/// a new key starts the change, while the same content changing height on
/// its own (text wrapping as the window resizes) follows at once. The
/// height grows over 180 ms and shrinks over 120 ms, clipping the content,
/// and what follows moves with it; let the new content fade in on its own
/// ([`Enter`]). Height is movement, so under reduced motion the slot takes
/// the new height at once.
pub(crate) fn morph(
    id: impl Into<ElementId>,
    key: impl Into<ElementId>,
    content: impl IntoElement,
) -> Morph {
    Morph {
        id: id.into(),
        key: key.into(),
        content: Some(content.into_any_element()),
    }
}

pub(crate) struct Morph {
    id: ElementId,
    key: ElementId,
    content: Option<AnyElement>,
}

struct MorphState {
    key: ElementId,
    /// The content's own height when it was last laid out.
    natural: Pixels,
    /// The height it eases from and when it started, while it changes.
    change: Option<(Pixels, Instant)>,
}

impl MorphState {
    /// The height shown `now`, towards the content's own, or `None` once
    /// the change is over and the slot fits its content again.
    fn height(&self, now: Instant) -> Option<Pixels> {
        let (from, started) = self.change?;
        let ms = if self.natural > from {
            REVEAL_IN
        } else {
            REVEAL_OUT
        };
        let progress = now.saturating_duration_since(started).as_secs_f32()
            / Duration::from_millis(ms).as_secs_f32();
        (progress < 1.).then(|| from + (self.natural - from) * cubic_out(progress))
    }
}

impl Element for Morph {
    /// The content and its layout, to read its own height in prepaint.
    type RequestLayoutState = (AnyElement, LayoutId);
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
        let reduce_motion = cx.reduce_motion();
        let key = self.key.clone();
        let height = window.with_element_state(
            id.expect("Morph has an ID"),
            |state: Option<MorphState>, _| {
                let Some(mut state) = state else {
                    // Drawn first, it fits its content.
                    let state = MorphState {
                        key,
                        natural: px(0.),
                        change: None,
                    };
                    return (None, state);
                };
                if state.key != key {
                    // From what shows now: the old content's height, or
                    // where an earlier change has got to.
                    let from = state.height(now).unwrap_or(state.natural);
                    state.change = (!reduce_motion).then_some((from, now));
                    state.key = key;
                }
                let height = state.height(now);
                if height.is_none() {
                    state.change = None;
                }
                (height, state)
            },
        );
        if height.is_some() {
            window.request_animation_frame();
        }
        let mut content = self.content.take().expect("laid out once");
        let content_layout = content.request_layout(window, cx);
        // A block keeps the content at its own height inside a shorter or
        // taller slot.
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        if let Some(height) = height {
            style.size.height = height.into();
        }
        (
            window.request_layout(style, [content_layout], cx),
            (content, content_layout),
        )
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (content, content_layout): &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        // To the content's bottom, so a top margin of its own counts.
        let natural = window.layout_bounds(*content_layout).bottom() - bounds.top();
        window.with_element_state(id.expect("Morph has an ID"), |state, _| {
            let mut state: MorphState = state.expect("set in request_layout");
            state.natural = natural;
            ((), state)
        });
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            content.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (content, _): &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            content.paint(window, cx);
        });
    }
}

/// A check mark that settles into place when it turns on: it grows from
/// 60 % on an underdamped spring that overshoots a little (Things-like),
/// the one place motion bounces. Draws `icon` while `on` and the
/// [`Settling::off`] icon (or nothing) otherwise; drawn first while on, it
/// starts at rest, so a page opening shows its marks still. Growing is
/// movement, so under reduced motion the mark appears at full size.
pub(crate) fn settling(id: impl Into<ElementId>, icon: Icon, on: bool) -> Settling {
    Settling {
        id: id.into(),
        on: Some(icon),
        off: None,
        checked: on,
    }
}

pub(crate) struct Settling {
    id: ElementId,
    on: Option<Icon>,
    off: Option<Icon>,
    checked: bool,
}

impl Settling {
    /// The icon drawn while off, in the same place (a chip's plus).
    pub(crate) fn off(mut self, icon: Icon) -> Self {
        self.off = Some(icon);
        self
    }
}

/// How far a settling mark starts grown.
const SETTLE_FROM: f32 = 0.6;

/// When a settling mark last turned on, while it still moves.
struct SettleState {
    on: bool,
    started: Option<Instant>,
}

impl Settling {
    fn spring() -> SpringConfig {
        let frequency = std::f32::consts::TAU / SETTLE_RESPONSE.as_secs_f32();
        SpringConfig::new(frequency * frequency, 2. * SETTLE_DAMPING * frequency, 1.)
    }

    /// The mark's scale `elapsed` after it turned on and whether it still
    /// moves.
    fn scale(elapsed: Duration) -> (f32, bool) {
        let spring = Self::spring();
        let start = SpringState {
            position: SETTLE_FROM,
            velocity: 0.,
        };
        let state = spring.step(start, 1., elapsed.as_secs_f32());
        if spring.is_settled(state, 1., SETTLE_EPSILON) {
            (1., false)
        } else {
            (state.position, true)
        }
    }
}

impl Element for Settling {
    type RequestLayoutState = Option<AnyElement>;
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
        let checked = self.checked;
        let reduce_motion = cx.reduce_motion();
        let (scale, moving) = window.with_element_state(
            id.expect("Settling has an ID"),
            |state: Option<SettleState>, _| {
                let mut state = state.unwrap_or(SettleState {
                    on: checked,
                    started: None,
                });
                if checked && !state.on {
                    state.started = Some(now);
                }
                state.on = checked;
                if !checked || reduce_motion {
                    state.started = None;
                }
                let sample = state.started.map_or((1., false), |started| {
                    Self::scale(now.saturating_duration_since(started))
                });
                if !sample.1 {
                    state.started = None;
                }
                (sample, state)
            },
        );
        if moving {
            window.request_animation_frame();
        }
        let icon = if checked {
            self.on.take().map(|icon| {
                if moving {
                    icon.transform(Transformation::scale(size(scale, scale)))
                } else {
                    icon
                }
            })
        } else {
            self.off.take()
        };
        let mut icon = icon.map(IntoElement::into_any_element);
        let layout = match icon.as_mut() {
            Some(icon) => icon.request_layout(window, cx),
            None => window.request_layout(Style::default(), [], cx),
        };
        (layout, icon)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        icon: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(icon) = icon {
            icon.prepaint(window, cx);
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        icon: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(icon) = icon {
            icon.paint(window, cx);
        }
    }
}

/// A selection indicator that glides to the selected item of a list, in
/// place of the item's own selected background: the sidebar, the settings
/// panes, a segmented control's thumb, the meal day tabs and the calendar's
/// selected day. Style it as that background (`.bg`, `.rounded`,
/// `.shadow_xs`) and add it as the first child of an element holding every
/// item, so it paints over that element's background and under the items;
/// the selected item marks itself with [`GlideTargetExt::glide_target`]
/// under the same `name`. The glide is a critically damped spring that
/// keeps its velocity when the selection changes again mid-way. It follows
/// scrolling and resizing at once and stops travelling under reduced
/// motion, where the indicator moves straight to the new item.
pub(crate) fn glide(name: impl Into<SharedString>) -> Glide {
    Glide {
        name: name.into(),
        style: StyleRefinement::default(),
    }
}

pub(crate) struct Glide {
    name: SharedString,
    style: StyleRefinement,
}

impl Styled for Glide {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

/// Where each glide's selected item was laid out this frame: its key, its
/// bounds and the content mask it is drawn in. The indicator clears its
/// entry before the items prepaint and reads it when it paints, after
/// every item has prepainted.
#[derive(Default)]
struct GlideTargets(HashMap<SharedString, (ElementId, Bounds<Pixels>, Bounds<Pixels>)>);

impl Global for GlideTargets {}

impl Element for Glide {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name(self.name.clone()))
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
        // Out of the flow and empty: it paints at its target, not where it
        // is laid out.
        let style = Style {
            position: Position::Absolute,
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Window,
        cx: &mut App,
    ) {
        cx.default_global::<GlideTargets>().0.remove(&self.name);
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        // Nothing selected: no indicator, and its state lapses, so the next
        // selection appears in place.
        let Some((key, target, mask)) = cx.default_global::<GlideTargets>().0.remove(&self.name)
        else {
            return;
        };
        let now = cx.background_executor().now();
        let reduce_motion = cx.reduce_motion();
        let (bounds, moving) = window.with_element_state(
            id.expect("Glide has an ID"),
            |state: Option<GlideMotion>, _| {
                let mut motion =
                    state.unwrap_or_else(|| GlideMotion::new(key.clone(), target, now));
                let sample = motion.advance(key, target, now, reduce_motion);
                (sample, motion)
            },
        );
        if moving {
            window.request_animation_frame();
        }
        let mut style = Style::default();
        style.refine(&self.style);
        window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
            style.paint(bounds, window, cx, |_, _| {});
        });
    }
}

/// A glide's spring, kept as how far the indicator still is from its
/// target (origin and size), so a target that moves under it (a scroll, a
/// resize) carries it along.
#[derive(Clone)]
struct GlideMotion {
    key: ElementId,
    target: Bounds<Pixels>,
    offset: [SpringState; 4],
    updated: Instant,
}

impl GlideMotion {
    fn new(key: ElementId, target: Bounds<Pixels>, now: Instant) -> Self {
        Self {
            key,
            target,
            offset: [SpringState::default(); 4],
            updated: now,
        }
    }

    fn spring() -> SpringConfig {
        let frequency = std::f32::consts::TAU / GLIDE_RESPONSE.as_secs_f32();
        SpringConfig::new(frequency * frequency, 2. * frequency, 1.)
    }

    fn parts(bounds: Bounds<Pixels>) -> [f32; 4] {
        [
            bounds.origin.x.into(),
            bounds.origin.y.into(),
            bounds.size.width.into(),
            bounds.size.height.into(),
        ]
    }

    /// Where the indicator paints at `now` for the selected item `key` at
    /// `target`, and whether it still moves. A new key starts from where the
    /// indicator was, keeping its velocity.
    fn advance(
        &mut self,
        key: ElementId,
        target: Bounds<Pixels>,
        now: Instant,
        reduce_motion: bool,
    ) -> (Bounds<Pixels>, bool) {
        let spring = Self::spring();
        let elapsed = now.saturating_duration_since(self.updated).as_secs_f32();
        for offset in &mut self.offset {
            *offset = spring.step(*offset, 0., elapsed);
        }
        if key != self.key {
            let (from, to) = (Self::parts(self.target), Self::parts(target));
            for (offset, (from, to)) in self.offset.iter_mut().zip(from.into_iter().zip(to)) {
                offset.position += from - to;
            }
            self.key = key;
        }
        self.target = target;
        self.updated = now;
        if reduce_motion
            || self
                .offset
                .iter()
                .all(|offset| spring.is_settled(*offset, 0., GLIDE_EPSILON))
        {
            self.offset = [SpringState::default(); 4];
            return (target, false);
        }
        let [x, y, width, height] = Self::parts(target);
        let [dx, dy, dw, dh] = self.offset.map(|offset| offset.position);
        (
            Bounds::new(
                point(px(x + dx), px(y + dy)),
                size(px(width + dw), px(height + dh)),
            ),
            true,
        )
    }
}

/// Marks the selected item of a [`glide`].
pub(crate) trait GlideTargetExt: IntoElement + Sized + 'static {
    /// The indicator `name` glides here while `selected`; `key` tells the
    /// items apart, so the indicator travels only when it changes.
    fn glide_target(
        self,
        name: impl Into<SharedString>,
        key: impl Into<ElementId>,
        selected: bool,
    ) -> GlideTarget<Self> {
        GlideTarget {
            target: selected.then(|| (name.into(), key.into())),
            element: Some(self),
        }
    }
}

impl<E: IntoElement + 'static> GlideTargetExt for E {}

pub(crate) struct GlideTarget<E> {
    target: Option<(SharedString, ElementId)>,
    element: Option<E>,
}

impl<E: IntoElement + 'static> Element for GlideTarget<E> {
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
        let mut element = self
            .element
            .take()
            .expect("laid out once")
            .into_any_element();
        (element.request_layout(window, cx), element)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some((name, key)) = self.target.take() {
            let mask = window.content_mask().bounds;
            cx.default_global::<GlideTargets>()
                .0
                .insert(name, (key, bounds, mask));
        }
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

/// A list whose rows move to their new places instead of jumping there,
/// when a row above them leaves or arrives or the order changes. Wrap the
/// element holding the rows; each row marks itself with
/// [`FlipExt::flip`]. A row's place is measured from this frame, so a
/// scroll or a banner above the list moves nothing, and a change of the
/// frame's width (the window resizing, rows rewrapping) takes the new
/// places at once.
pub(crate) fn flip_list(id: impl Into<ElementId>, content: impl IntoElement) -> FlipList {
    FlipList {
        id: id.into(),
        content: Some(content.into_any_element()),
    }
}

pub(crate) struct FlipList {
    id: ElementId,
    content: Option<AnyElement>,
}

/// The flip lists being prepainted, innermost last: their origin, and
/// whether rows take their new places at once this frame.
#[derive(Default)]
struct FlipFrames(Vec<(Point<Pixels>, bool)>);

impl Global for FlipFrames {}

impl Element for FlipList {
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
        let mut content = self.content.take().expect("laid out once");
        (content.request_layout(window, cx), content)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        content: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let width = bounds.size.width;
        let resized = window.with_element_state(
            id.expect("FlipList has an ID"),
            |state: Option<Pixels>, _| (state.is_some_and(|last| last != width), width),
        );
        cx.default_global::<FlipFrames>()
            .0
            .push((bounds.origin, resized));
        content.prepaint(window, cx);
        cx.default_global::<FlipFrames>().0.pop();
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        content: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        content.paint(window, cx);
    }
}

/// Marks a row of a [`flip_list`].
pub(crate) trait FlipExt: IntoElement + Sized + 'static {
    /// `key` names the row across renders (its notice, chip or pick), not
    /// its position. When the row's place in the list changes, it moves
    /// there on the selection glide's spring, a paint offset, so nothing
    /// reflows; a move that changes course keeps its speed. A row drawn
    /// for the first time appears in place. Under reduced motion rows take
    /// their new places at once.
    fn flip(self, key: impl Into<ElementId>) -> Flipping<Self> {
        Flipping {
            key: key.into(),
            element: Some(self),
        }
    }
}

impl<E: IntoElement + 'static> FlipExt for E {}

pub(crate) struct Flipping<E> {
    key: ElementId,
    element: Option<E>,
}

/// A row's place in its list when last drawn and how far it still is from
/// it, as a spring per axis.
struct FlipMotion {
    place: Point<Pixels>,
    offset: [SpringState; 2],
    updated: Instant,
}

impl FlipMotion {
    fn new(place: Point<Pixels>, now: Instant) -> Self {
        Self {
            place,
            offset: [SpringState::default(); 2],
            updated: now,
        }
    }

    /// The offset to paint the row at `now` in its new `place`, and whether
    /// it still moves. A new place starts from where the row shows.
    fn advance(
        &mut self,
        place: Point<Pixels>,
        now: Instant,
        at_once: bool,
    ) -> (Point<Pixels>, bool) {
        let spring = GlideMotion::spring();
        let elapsed = now.saturating_duration_since(self.updated).as_secs_f32();
        for offset in &mut self.offset {
            *offset = spring.step(*offset, 0., elapsed);
        }
        self.offset[0].position += f32::from(self.place.x - place.x);
        self.offset[1].position += f32::from(self.place.y - place.y);
        self.place = place;
        self.updated = now;
        if at_once
            || self
                .offset
                .iter()
                .all(|offset| spring.is_settled(*offset, 0., GLIDE_EPSILON))
        {
            self.offset = [SpringState::default(); 2];
            return (Point::default(), false);
        }
        let [x, y] = self.offset.map(|offset| px(offset.position));
        (point(x, y), true)
    }
}

impl<E: IntoElement + 'static> Element for Flipping<E> {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.key.clone())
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
        let mut element = self
            .element
            .take()
            .expect("laid out once")
            .into_any_element();
        (element.request_layout(window, cx), element)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(&(origin, resized)) = cx.default_global::<FlipFrames>().0.last() else {
            element.prepaint(window, cx);
            return;
        };
        let place = bounds.origin - origin;
        let now = cx.background_executor().now();
        let at_once = resized || cx.reduce_motion();
        let (offset, moving) = window.with_element_state(
            id.expect("Flipping has an ID"),
            |state: Option<FlipMotion>, _| {
                let mut motion = state.unwrap_or_else(|| FlipMotion::new(place, now));
                (motion.advance(place, now, at_once), motion)
            },
        );
        if moving {
            window.request_animation_frame();
        }
        window.with_element_offset(offset, |window| element.prepaint(window, cx));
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

    fn row(y: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(8.), px(y)), size(px(200.), px(30.)))
    }

    fn frame(
        motion: &mut GlideMotion,
        key: &'static str,
        target: Bounds<Pixels>,
        at: Instant,
    ) -> f32 {
        let (bounds, _) = motion.advance(key.into(), target, at, false);
        bounds.origin.y.into()
    }

    #[test]
    fn a_glide_starts_where_the_indicator_was_and_settles_on_the_new_item() {
        let start = Instant::now();
        let mut motion = GlideMotion::new("a".into(), row(0.), start);
        assert_eq!(
            motion.advance("a".into(), row(0.), start, false),
            (row(0.), false)
        );
        // Selecting the item 100 px below: the first frame is still at the old one.
        assert_eq!(frame(&mut motion, "b", row(100.), start), 0.);
        let mut last = 0.;
        for ms in [40, 80, 120, 160, 200] {
            let y = frame(
                &mut motion,
                "b",
                row(100.),
                start + Duration::from_millis(ms),
            );
            assert!(y > last && y < 100., "{ms} ms: {y}");
            last = y;
        }
        // Critically damped: no overshoot, and at rest soon after the response.
        assert_eq!(
            motion.advance(
                "b".into(),
                row(100.),
                start + Duration::from_millis(600),
                false
            ),
            (row(100.), false)
        );
    }

    #[test]
    fn a_glide_follows_its_item_when_it_scrolls() {
        let start = Instant::now();
        let mut motion = GlideMotion::new("a".into(), row(0.), start);
        // The same item, moved by a scroll, carries the indicator at once.
        assert_eq!(
            motion.advance(
                "a".into(),
                row(-40.),
                start + Duration::from_millis(16),
                false
            ),
            (row(-40.), false)
        );
        // Mid-glide, a scroll shifts the indicator by the same amount.
        frame(
            &mut motion,
            "b",
            row(60.),
            start + Duration::from_millis(32),
        );
        let before = frame(
            &mut motion,
            "b",
            row(60.),
            start + Duration::from_millis(80),
        );
        let after = frame(
            &mut motion,
            "b",
            row(40.),
            start + Duration::from_millis(80),
        );
        assert_eq!(after, before - 20.);
    }

    #[test]
    fn a_redirected_glide_continues_from_where_it_was() {
        let start = Instant::now();
        let mut motion = GlideMotion::new("a".into(), row(0.), start);
        frame(&mut motion, "b", row(100.), start);
        let mid = frame(
            &mut motion,
            "b",
            row(100.),
            start + Duration::from_millis(100),
        );
        // Redirected back to the first item in the same frame: no jump, and
        // it still moves on towards the second (its velocity) before it turns.
        assert_eq!(
            frame(
                &mut motion,
                "a",
                row(0.),
                start + Duration::from_millis(100)
            ),
            mid
        );
        let next = frame(
            &mut motion,
            "a",
            row(0.),
            start + Duration::from_millis(116),
        );
        assert!(next > mid, "{next} after {mid}");
    }

    #[test]
    fn reduced_motion_moves_the_indicator_straight_to_the_new_item() {
        let start = Instant::now();
        let mut motion = GlideMotion::new("a".into(), row(0.), start);
        assert_eq!(
            motion.advance("b".into(), row(100.), start, true),
            (row(100.), false)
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

    #[test]
    fn a_morph_eases_from_the_old_height_to_the_new_and_lets_go() {
        let now = Instant::now();
        let mut grow = MorphState {
            key: "form".into(),
            natural: px(200.),
            change: Some((px(40.), now)),
        };
        assert_eq!(grow.height(now), Some(px(40.)));
        // Half-way through 180 ms, the ease-out has covered 7/8.
        assert_eq!(grow.height(now + Duration::from_millis(90)), Some(px(180.)));
        assert_eq!(grow.height(now + Duration::from_millis(REVEAL_IN)), None);
        // Shrinking is quicker.
        grow.natural = px(20.);
        assert_eq!(grow.height(now + Duration::from_millis(60)), Some(px(22.5)));
        assert_eq!(grow.height(now + Duration::from_millis(REVEAL_OUT)), None);
        let rest = MorphState {
            change: None,
            ..grow
        };
        assert_eq!(rest.height(now), None);
    }

    #[test]
    fn a_settling_mark_overshoots_a_little_and_comes_to_rest() {
        let samples = (0..=60)
            .map(|frame| Settling::scale(Duration::from_millis(frame * 16)))
            .collect::<Vec<_>>();
        assert_eq!(samples[0], (SETTLE_FROM, true));
        let peak = samples.iter().map(|(scale, _)| *scale).fold(0., f32::max);
        assert!((1.05..1.12).contains(&peak), "peaks at {peak}");
        let rest = samples
            .iter()
            .position(|(_, moving)| !moving)
            .expect("comes to rest within a second");
        assert!(rest * 16 < 700, "rests after {} ms", rest * 16);
        assert!(samples[rest..].iter().all(|sample| *sample == (1., false)));
    }

    #[test]
    fn a_row_moves_from_its_old_place_to_its_new_one() {
        let now = Instant::now();
        let mut motion = FlipMotion::new(point(px(0.), px(120.)), now);
        // Drawn again in place: nothing moves.
        assert_eq!(
            motion.advance(point(px(0.), px(120.)), now, false),
            (Point::default(), false)
        );
        // The row above left: it starts a row lower than its new place.
        let (offset, moving) = motion.advance(point(px(0.), px(60.)), now, false);
        assert_eq!(offset, point(px(0.), px(60.)));
        assert!(moving);
        let later = now + Duration::from_millis(100);
        let (halfway, _) = motion.advance(point(px(0.), px(60.)), later, false);
        assert!(halfway.y > px(0.) && halfway.y < px(60.), "{halfway:?}");
        let (settled, moving) =
            motion.advance(point(px(0.), px(60.)), now + Duration::from_secs(1), false);
        assert_eq!((settled, moving), (Point::default(), false));
    }

    #[test]
    fn a_resized_list_or_reduced_motion_takes_the_new_place_at_once() {
        let now = Instant::now();
        let mut motion = FlipMotion::new(point(px(0.), px(120.)), now);
        assert_eq!(
            motion.advance(point(px(0.), px(180.)), now, true),
            (Point::default(), false)
        );
    }
}
