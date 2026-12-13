//! Content that comes and goes: [`presence`] keeps a value drawn while it
//! fades out, and [`Presence::reveal`] grows and folds its slot.

use super::{Highlight, REVEAL_IN, REVEAL_OUT};
use gpui_kit::{
    relative, size, AnyElement, App, AvailableSpace, Bounds, ContentMask, Element, ElementId,
    GlobalElementId, HitboxBehavior, InspectorElementId, IntoElement, LayoutId, Pixels, Style,
    Styled, Window,
};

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
