//! Screen-reader nodes made correctly in one call.
//!
//! GPUI reports an element to assistive technology only when it has an id
//! and a role; a plain text child adds no node. So each helper sets the
//! role and gives the node the text it shows (as its name through
//! `aria_label`, or as a `Label`'s value); callers keep their own styling.
//!
//! Live regions (`Live`): only messages that appear because of the user's
//! action or a finished operation announce themselves, such as saves,
//! errors, loading lines and results.
//! Standing or periodic text (the feed banner, the sync line, counts,
//! clocks, seat ages) gets a role and a name but stays silent, so VoiceOver
//! is not flooded.
//!
//! Presses (`Press`): a custom clickable div with a role answers the
//! accessibility Click action itself.
//!
//! View tests (#353): every helper's node is a [`Node`], which the GPUI
//! test API can query; outside test builds the marker does nothing.

use gpui_kit::{accesskit, *};
use std::rc::Rc;

mod focus;
mod reveal;

pub(crate) use {
    focus::{
        focus, keep_focus_drawn, keyboard_focus_within, reveal_focus, AfterRemoval, Handles,
        Opener, Removal,
    },
    reveal::{
        recheck_reveal, reveal, reveal_delta, reveal_scope, Reveal, RevealExt, RevealScope,
        REVEAL_MARGIN,
    },
};

actions!(a11y, [LeaveField, LeaveFieldBack]);

/// A node the view tests can find by its id, label or role: a div with
/// `.test_support()`, which is the div itself unless gpui-kit's
/// `test-support` feature is on (test builds only). The marker goes before
/// `track_focus`, so the tests can read the node's focus too.
pub(crate) type Node = gpui_kit::base::ObservedElement<Stateful<Div>>;

/// The key context of [`multi_line`]'s wrapper.
const MULTI_LINE: &str = "MultiLineField";

/// Lets Tab and Shift-Tab leave a multi-line text field. gpui-base binds them
/// to indenting in every `Input`, which a single-line field passes on but a
/// multi-line one consumes (inserting spaces), trapping keyboard focus. Return
/// still inserts a line break. Call after `gpui_kit::init`, so these bindings
/// outrank gpui-base's.
pub(crate) fn init(cx: &mut App) {
    let context = format!("{MULTI_LINE} > Input");
    cx.bind_keys([
        KeyBinding::new("tab", LeaveField, Some(&context)),
        KeyBinding::new("shift-tab", LeaveFieldBack, Some(&context)),
    ]);
}

/// Wraps a multi-line text field (a `Textarea`) so Tab and Shift-Tab move
/// focus out of it ([`init`]). Every multi-line field goes in one.
pub(crate) fn multi_line(field: impl IntoElement) -> Div {
    div()
        .key_context(MULTI_LINE)
        .on_action(|_: &LeaveField, window, cx| window.focus_next(cx))
        .on_action(|_: &LeaveFieldBack, window, cx| window.focus_prev(cx))
        .child(field)
}

/// A heading at `level`, named by its text.
pub(crate) fn heading(
    id: impl Into<ElementId>,
    level: usize,
    text: impl Into<SharedString>,
) -> Node {
    named(id, Role::Heading, text).aria_level(level)
}

/// A text label. accesskit reads a `Label`'s text from its value
/// (`label_comes_from_value`: VoiceOver's static text, Narrator's name), so
/// the text goes there and nowhere else, or it would be read twice.
pub(crate) fn label(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Node {
    let text = text.into();
    div()
        .id(id)
        .test_support()
        .role(Role::Label)
        .aria_value(text.clone())
        .child(text)
}

/// Text the page shows on its own (a note, footnote or empty state) as a
/// `Label` node on the caller's styled div. The text is its id too: the
/// same sentence twice under one parent would be a bug of its own.
pub(crate) fn text_node(element: Div, text: impl Into<SharedString>) -> Node {
    let text = text.into();
    element
        .id(text.clone())
        .test_support()
        .role(Role::Label)
        .aria_value(text.clone())
        .child(text)
}

/// A status line that is read but never announced on its own (periodic or
/// standing text).
pub(crate) fn status(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Node {
    named(id, Role::Status, text)
}

/// A status line announced when it appears or changes (polite).
pub(crate) fn live_status(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Live {
    status(id, text).live(accesskit::Live::Polite)
}

/// Announce a toggle whose changed button already shows the result.
pub(crate) fn announce_only(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Live {
    div()
        .id(id)
        .test_support()
        .role(Role::Status)
        .aria_label(text)
        .absolute()
        .size(px(1.))
        .live(accesskit::Live::Polite)
}

/// An error announced at once when it appears or changes (assertive).
pub(crate) fn alert(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Live {
    named(id, Role::Alert, text).live(accesskit::Live::Assertive)
}

fn named(id: impl Into<ElementId>, role: Role, text: impl Into<SharedString>) -> Node {
    let text = text.into();
    div()
        .id(id)
        .test_support()
        .role(role)
        .aria_label(text.clone())
        .child(text)
}

/// Said for the open page or pane: GPUI has no `aria-current`, and macOS
/// does not read a button's selected state.
pub(crate) const CURRENT: &str = "현재 페이지";

/// A navigation entry's description: 현재 페이지 when it is open, then
/// `rest` (a count, say).
pub(crate) fn current_description(active: bool, rest: Option<String>) -> Option<String> {
    match (active, rest) {
        (true, Some(rest)) => Some(format!("{CURRENT}, {rest}")),
        (true, None) => Some(CURRENT.to_owned()),
        (false, rest) => rest,
    }
}

/// The keyboard focus ring of a custom tab stop, for `focus_visible`: the
/// 2 px accent outline. It is drawn inset,
/// so it moves no layout and a clipping ancestor (a scrolling list) cannot
/// cut it off.
pub(crate) fn focus_ring(style: StyleRefinement, accent: impl Into<Hsla>) -> StyleRefinement {
    style.shadow(vec![BoxShadow::new(px(0.), px(0.), accent.into())
        .spread_radius(px(2.))
        .inset()])
}

/// A click handler that also answers VoiceOver's press. Without it GPUI
/// turns the press into a synthetic mouse click at the node's centre, which
/// can miss; every custom div with a role and a click handler uses this
/// instead of `on_click`.
pub(crate) trait Press: StatefulInteractiveElement {
    fn on_press(self, listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        let listener = Rc::new(listener);
        let press = listener.clone();
        self.on_click(move |event, window, cx| listener(event, window, cx))
            .on_a11y_action(accesskit::Action::Click, move |_, window, cx| {
                press(&ClickEvent::default(), window, cx)
            })
    }
}

impl<E: StatefulInteractiveElement> Press for E {}

/// Marks a node as a live region, for nodes whose role and label the caller
/// sets itself (a banner with an icon, say). It takes a [`Node`], so such a
/// div gets `.test_support()` first.
pub(crate) trait LiveRegion {
    fn live(self, mode: accesskit::Live) -> Live;
}

impl LiveRegion for Node {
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
/// gpui-component's `LiveRegion` is not used: it is always one `Status`
/// text node (no `Alert`, `Label` or banner with children), and the view
/// tests cannot find it, since it has no `.test_support()` observation.
///
/// VoiceOver speaks a live node's value (accesskit_macos announces when a
/// live node with a value appears or its value changes), Narrator its name;
/// so a status or alert keeps its label (its name, which a group needs)
/// and gets the same text as its value. A `Label` already holds its text
/// as the value. Keep the id stable while the text changes: an unchanged
/// value on a re-render announces nothing.
pub(crate) struct Live {
    element: Node,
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
    type RequestLayoutState = <Node as Element>::RequestLayoutState;
    type PrepaintState = <Node as Element>::PrepaintState;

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
        if node.value().is_none() {
            if let Some(label) = node.label().map(str::to_owned) {
                node.set_value(label);
            }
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
    use super::{
        alert, current_description, focus_ring, heading, label, live_status, status,
        LiveRegion as _, RevealExt as _,
    };
    use gpui_kit::{
        accesskit, div, px, rgb, Element, Hsla, InteractiveElement as _, ParentElement as _, Role,
        StatefulInteractiveElement as _, StyleRefinement, Styled as _, TestSupportExt as _,
    };

    fn node_of(element: &impl Element) -> accesskit::Node {
        let mut node = accesskit::Node::new(element.a11y_role().expect("a role"));
        element.write_a11y_info(&mut node);
        node
    }

    #[test]
    fn the_open_entry_says_so_before_its_count() {
        assert_eq!(
            current_description(true, Some("읽지 않은 공지 3개".into())).as_deref(),
            Some("현재 페이지, 읽지 않은 공지 3개")
        );
        assert_eq!(
            current_description(true, None).as_deref(),
            Some("현재 페이지")
        );
        assert_eq!(
            current_description(false, Some("남은 과제 2개".into())).as_deref(),
            Some("남은 과제 2개")
        );
        assert_eq!(current_description(false, None), None);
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
    fn a_label_holds_its_text_once_as_its_value() {
        let node = node_of(&label("note", "게시판이 꺼져 있습니다"));
        assert_eq!(node.role(), Role::Label);
        assert_eq!(node.value(), Some("게시판이 꺼져 있습니다"));
        assert_eq!(node.label(), None);

        let node = node_of(&label("message", "삭제할까요?").live(accesskit::Live::Assertive));
        assert_eq!(node.value(), Some("삭제할까요?"));
        assert_eq!(node.label(), None);
        assert_eq!(node.live(), Some(accesskit::Live::Assertive));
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

        let node = node_of(&super::announce_only("saved", "보관함에 저장했습니다."));
        assert_eq!(node.role(), Role::Status);
        assert_eq!(node.live(), Some(accesskit::Live::Polite));
        assert_eq!(node.value(), Some("보관함에 저장했습니다."));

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
            .test_support()
            .live(accesskit::Live::Polite);
        let node = node_of(&element);
        assert_eq!(node.value(), Some("설정을 저장했습니다"));
    }

    #[test]
    fn the_focus_ring_is_drawn_inside_the_element() {
        let accent = rgb(0x0a62d0);
        let shadows = focus_ring(StyleRefinement::default(), accent)
            .box_shadow
            .expect("a ring");
        assert_eq!(shadows.len(), 1);
        // Inset, so it moves no layout and a clipping list keeps it whole.
        assert!(shadows[0].inset);
        assert_eq!(shadows[0].spread_radius, px(2.));
        assert_eq!(shadows[0].blur_radius, px(0.));
        assert_eq!(shadows[0].color, Hsla::from(accent));
    }

    /// A 400 px view from y 100 to 500, kept 12 px clear of its edges.

    #[test]
    fn a_root_with_a_keyed_section_keeps_its_role_and_name() {
        let root = div()
            .id("feed-settings")
            .role(Role::Group)
            .aria_label("공지 받기")
            .section("feed-status", "공지 받기 상태");
        let node = node_of(&root);
        assert_eq!(node.role(), Role::Group);
        assert_eq!(node.label(), Some("공지 받기"));
    }
}
