//! A check mark that settles in with a small overshoot ([`settling`]).

use super::{SETTLE_DAMPING, SETTLE_EPSILON, SETTLE_RESPONSE};
use gpui_kit::{
    component::Icon, size, AnyElement, App, Bounds, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, SpringConfig, SpringState, Style,
    Transformation, Window,
};
use std::time::{Duration, Instant};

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
