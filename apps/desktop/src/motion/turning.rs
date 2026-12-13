//! A disclosure chevron that turns as it opens and closes ([`turning`]).

use super::{Highlight, TURN};
use gpui_kit::{
    component::Icon, radians, AnyElement, App, Bounds, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, Window,
};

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
