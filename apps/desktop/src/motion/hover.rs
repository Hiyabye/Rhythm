//! Hover highlights and reveals: [`hover_layer`], [`hover_outline`],
//! [`HoverOpacityExt::hover_opacity`] and
//! [`HoverTextColorExt::hover_text_color`], each fading in fast and out
//! softly.

use super::Highlight;
use gpui_kit::{
    px, quad, transparent_black, AnyElement, App, BorderStyle, Bounds, Corners, DispatchPhase,
    Element, ElementId, Global, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId,
    IntoElement, LayoutId, MouseMoveEvent, Pixels, Refineable as _, SharedString, Style,
    StyleRefinement, Styled, Window,
};
use std::collections::HashMap;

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
    ) -> HoverEase<Self> {
        HoverEase {
            group: group.into(),
            element: Some(self),
            ease: Ease::Opacity { rest, hover },
        }
    }
}

impl<E: Styled + IntoElement + 'static> HoverOpacityExt for E {}

/// Eases an element's text color with its row's hover layer, in place of an
/// instant `.hover(|s| s.text_color(..))`.
pub(crate) trait HoverTextColorExt: Styled + IntoElement + Sized + 'static {
    /// The inherited text color while the row is not hovered and `hover`
    /// while it is, easing with the highlight of the [`HoverLayer`] in
    /// `group`. Starting from the inherited color keeps a parent's own
    /// state colors, such as its focus color, at rest.
    fn hover_text_color(
        self,
        group: impl Into<SharedString>,
        hover: impl Into<Hsla>,
    ) -> HoverEase<Self> {
        HoverEase {
            group: group.into(),
            element: Some(self),
            ease: Ease::TextColor(hover.into()),
        }
    }
}

impl<E: Styled + IntoElement + 'static> HoverTextColorExt for E {}

enum Ease {
    Opacity { rest: f32, hover: f32 },
    TextColor(Hsla),
}

pub(crate) struct HoverEase<E> {
    group: SharedString,
    element: Option<E>,
    ease: Ease,
}

impl<E: Styled + IntoElement + 'static> Element for HoverEase<E> {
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
        let element = self.element.take().expect("laid out once");
        let mut element = match self.ease {
            Ease::Opacity { rest, hover } => element
                .opacity(rest + (hover - rest) * level)
                .into_any_element(),
            Ease::TextColor(hover) => element
                .text_color(window.text_style().color.blend(hover.opacity(level)))
                .into_any_element(),
        };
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
    use std::path::Path;

    /// Every `.rs` file under `dir`, with its path.
    fn sources(dir: &Path, found: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).expect("reads the source folder") {
            let path = entry.expect("reads a source entry").path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let text = std::fs::read_to_string(&path).expect("reads a source file");
                found.push((path.display().to_string(), text));
            }
        }
    }

    /// AGENTS.md: a hover highlight or reveal eases through `motion`, never
    /// an instant `.hover()` or `.group_hover()` style (#742).
    #[test]
    fn no_view_switches_a_hover_style_instantly() {
        let mut files = Vec::new();
        sources(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut files,
        );
        assert!(files.len() > 50, "found the app's sources");
        let instant: Vec<_> = files
            .iter()
            .flat_map(|(path, text)| {
                text.lines()
                    .enumerate()
                    .filter(|(_, line)| instant_hover(line))
                    .map(move |(index, _)| format!("{path}:{}", index + 1))
            })
            .collect();
        assert!(instant.is_empty(), "instant hover styles: {instant:?}");
    }

    /// A chained `.group_hover(..)`, or a `.hover(..)` taking a style
    /// closure (`|s|`, `move |s|`, or one rustfmt moved to the next line).
    /// `ButtonCustomVariant::hover(color)` sets a color the vendored Button
    /// eases, so it passes.
    fn instant_hover(line: &str) -> bool {
        let line = line.trim();
        if line.starts_with(".group_hover(") {
            return true;
        }
        line.strip_prefix(".hover(").is_some_and(|rest| {
            let rest = rest.strip_prefix("move ").unwrap_or(rest).trim_start();
            rest.is_empty() || rest.starts_with('|')
        })
    }

    #[test]
    fn the_hover_scan_catches_every_closure_spelling() {
        for line in [
            "        .hover(|s| s.text_color(color))",
            "        .hover(move |s| s.bg(color))",
            "        .hover(",
            "        .group_hover(group, |s| s.opacity(1.))",
        ] {
            assert!(instant_hover(line), "{line}");
        }
        for line in [
            "        .hover(palette.surface.into())",
            "    !button.contains(\".hover(|this| {\"),",
            "/// place of an instant `.hover(|s| s.bg(..))`.",
        ] {
            assert!(!instant_hover(line), "{line}");
        }
    }
}
