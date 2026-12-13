//! A selection indicator that glides between items ([`glide`],
//! [`GlideTargetExt::glide_target`]).

use super::{GLIDE_EPSILON, GLIDE_RESPONSE};
use gpui_kit::{
    point, px, size, AnyElement, App, Bounds, ContentMask, Element, ElementId, Global,
    GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels, Position, Refineable as _,
    SharedString, SpringConfig, SpringState, Style, StyleRefinement, Styled, Window,
};
use std::{collections::HashMap, time::Instant};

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
pub(super) struct GlideMotion {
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

    pub(super) fn spring() -> SpringConfig {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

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
}
