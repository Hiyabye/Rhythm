//! A slot whose content gives way to other content, easing between their
//! heights ([`morph`]).

use super::{cubic_out, REVEAL_IN, REVEAL_OUT};
use gpui_kit::{
    px, relative, AnyElement, App, Bounds, ContentMask, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, Style, Window,
};
use std::time::{Duration, Instant};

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
