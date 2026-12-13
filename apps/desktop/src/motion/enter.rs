//! Entrances: a fade, with travel unless reduced motion is on ([`Enter`]).

use super::cubic_out;
use gpui_kit::{
    point, px, AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, Point, Styled, Window,
};
use std::time::{Duration, Instant};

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
