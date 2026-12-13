//! Rows that move to their new places in a list ([`flip_list`],
//! [`FlipExt::flip`]).

use super::{glide::GlideMotion, GLIDE_EPSILON};
use gpui_kit::{
    point, px, AnyElement, App, Bounds, Element, ElementId, Global, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, Point, SpringState, Window,
};
use std::time::Instant;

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
    use std::time::Duration;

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
