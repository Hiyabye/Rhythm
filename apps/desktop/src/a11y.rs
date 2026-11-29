//! Screen-reader nodes made correctly in one call.
//!
//! GPUI reports an element to assistive technology only when it has an id
//! and a role, and names it only through `aria_label`: a plain text child
//! adds no node. So each helper sets the role and names the node with the
//! same text it shows; callers keep their own styling.
//!
//! Live regions (`Live`): only messages that appear because of the user's
//! action or a finished operation announce themselves, like Svelte's
//! `role="status"`/`role="alert"` (saves, errors, loading lines, results).
//! Periodic text (the sync line, counts, clocks, seat ages) gets a role and
//! a name but stays silent, so VoiceOver is not flooded.

use gpui_kit::{accesskit, *};

/// A heading at `level`, named by its text.
pub(crate) fn heading(
    id: impl Into<ElementId>,
    level: usize,
    text: impl Into<SharedString>,
) -> Stateful<Div> {
    named(id, Role::Heading, text).aria_level(level)
}

/// A text label, named by its text.
pub(crate) fn label(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Stateful<Div> {
    named(id, Role::Label, text)
}

/// A status line that is read but never announced on its own (periodic or
/// standing text).
pub(crate) fn status(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Stateful<Div> {
    named(id, Role::Status, text)
}

/// A status line announced when it appears or changes (polite).
pub(crate) fn live_status(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Live {
    status(id, text).live(accesskit::Live::Polite)
}

/// An error announced at once when it appears or changes (assertive).
pub(crate) fn alert(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Live {
    named(id, Role::Alert, text).live(accesskit::Live::Assertive)
}

fn named(id: impl Into<ElementId>, role: Role, text: impl Into<SharedString>) -> Stateful<Div> {
    let text = text.into();
    div().id(id).role(role).aria_label(text.clone()).child(text)
}

/// Marks a node as a live region, for nodes whose role and label the caller
/// sets itself (a banner with an icon, say).
pub(crate) trait LiveRegion {
    fn live(self, mode: accesskit::Live) -> Live;
}

impl LiveRegion for Stateful<Div> {
    fn live(self, mode: accesskit::Live) -> Live {
        Live {
            element: self,
            mode,
        }
    }
}

/// A div announced as a live region. GPUI has no `aria-live` setter, so this
/// wraps the div and adds it to the node the div writes.
///
/// VoiceOver speaks a live node's value (accesskit_macos announces when a
/// live node with a value appears or its value changes), Narrator its name;
/// so the label is copied to the value. Keep the id stable while the text
/// changes: an unchanged label on a re-render announces nothing.
pub(crate) struct Live {
    element: Stateful<Div>,
    mode: accesskit::Live,
}

impl Styled for Live {
    fn style(&mut self) -> &mut StyleRefinement {
        self.element.style()
    }
}

impl InteractiveElement for Live {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.element.interactivity()
    }
}

impl StatefulInteractiveElement for Live {}

impl ParentElement for Live {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.element.extend(elements)
    }
}

impl Element for Live {
    type RequestLayoutState = <Stateful<Div> as Element>::RequestLayoutState;
    type PrepaintState = <Stateful<Div> as Element>::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        Element::id(&self.element)
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        Element::source_location(&self.element)
    }

    fn a11y_role(&self) -> Option<Role> {
        Element::a11y_role(&self.element)
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        Element::write_a11y_info(&self.element, node);
        if let Some(label) = node.label().map(str::to_owned) {
            node.set_value(label);
        }
        node.set_live(self.mode);
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        Element::a11y_synthetic_children(&mut self.element, prepaint, builder)
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        Element::request_layout(&mut self.element, id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.element
            .prepaint(id, inspector_id, bounds, request_layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        Element::paint(
            &mut self.element,
            id,
            inspector_id,
            bounds,
            request_layout,
            prepaint,
            window,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{alert, heading, live_status, status, LiveRegion as _};
    use gpui_kit::{
        accesskit, div, px, Element, InteractiveElement as _, ParentElement as _, Role,
        StatefulInteractiveElement as _, Styled as _,
    };

    fn node_of(element: &impl Element) -> accesskit::Node {
        let mut node = accesskit::Node::new(element.a11y_role().expect("a role"));
        element.write_a11y_info(&mut node);
        node
    }

    #[test]
    fn a_heading_is_named_by_its_text_at_its_level() {
        let node = node_of(&heading("title", 1, "받은 소식"));
        assert_eq!(node.role(), Role::Heading);
        assert_eq!(node.label(), Some("받은 소식"));
        assert_eq!(node.level(), Some(1));
        assert_eq!(node.live(), None);
    }

    #[test]
    fn a_plain_status_is_named_but_silent() {
        let node = node_of(&status("sync", "마지막 확인 오후 3:00"));
        assert_eq!(node.role(), Role::Status);
        assert_eq!(node.label(), Some("마지막 확인 오후 3:00"));
        assert_eq!(node.live(), None);
        assert_eq!(node.value(), None);
    }

    #[test]
    fn live_nodes_carry_their_text_as_value_for_voiceover() {
        let node = node_of(&live_status("loading", "불러오는 중입니다…").text_size(px(12.)));
        assert_eq!(node.role(), Role::Status);
        assert_eq!(node.live(), Some(accesskit::Live::Polite));
        assert_eq!(node.label(), Some("불러오는 중입니다…"));
        assert_eq!(node.value(), Some("불러오는 중입니다…"));

        let node = node_of(&alert("error", "저장하지 못했습니다"));
        assert_eq!(node.role(), Role::Alert);
        assert_eq!(node.live(), Some(accesskit::Live::Assertive));
        assert_eq!(node.value(), Some("저장하지 못했습니다"));
    }

    #[test]
    fn a_custom_live_node_keeps_its_own_label() {
        let element = div()
            .id("notice")
            .role(Role::Status)
            .aria_label("설정을 저장했습니다")
            .child("✓")
            .live(accesskit::Live::Polite);
        let node = node_of(&element);
        assert_eq!(node.value(), Some("설정을 저장했습니다"));
    }
}
