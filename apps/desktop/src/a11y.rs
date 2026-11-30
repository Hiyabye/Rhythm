//! Screen-reader nodes made correctly in one call.
//!
//! GPUI reports an element to assistive technology only when it has an id
//! and a role; a plain text child adds no node. So each helper sets the
//! role and gives the node the text it shows (as its name through
//! `aria_label`, or as a `Label`'s value); callers keep their own styling.
//!
//! Live regions (`Live`): only messages that appear because of the user's
//! action or a finished operation announce themselves, like Svelte's
//! `role="status"`/`role="alert"` (saves, errors, loading lines, results).
//! Standing or periodic text (the feed banner, the sync line, counts,
//! clocks, seat ages) gets a role and a name but stays silent, so VoiceOver
//! is not flooded.
//!
//! Presses (`Press`): a custom clickable div with a role answers the
//! accessibility Click action itself.
//!
//! View tests (#353): every helper's node is a [`Node`], which the GPUI
//! test API can query; outside test builds the marker does nothing.

use gpui_kit::{accesskit, component::WindowExt as _, *};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    hash::Hash,
    rc::Rc,
    sync::Arc,
};

actions!(a11y, [LeaveField, LeaveFieldBack]);

/// A node the view tests can find by its id, label or role: a div with
/// `.test_support()`, which is the div itself unless gpui-kit's
/// `test-support` feature is on (test builds only). The marker goes before
/// `track_focus`, so the tests can read the node's focus too.
pub(crate) type Node = gpui_kit::base::ObservedElement<Stateful<Div>>;

/// The key context of [`multi_line`]'s wrapper.
const MULTI_LINE: &str = "MultiLineField";

/// Lets Tab and Shift-Tab leave a multi-line text field, as a WebView
/// textarea does. gpui-base binds them to indenting in every `Input`, which
/// a single-line field passes on but a multi-line one consumes (inserting
/// spaces), trapping keyboard focus. Return still inserts a line break.
/// Call after `gpui_kit::init`, so these bindings outrank gpui-base's.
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
/// 2px `--accent` outline of Svelte's `:focus-visible`. It is drawn inset,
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

// Focus flow (#352): where focus goes after the user's actions, as the
// Svelte app moves it. A view that opens something records the element that
// had focus (`Opener`) and sends focus back to it on close; the elements
// focus returns to keep view-owned handles (`Handles`), so they outlive the
// frames in which they are not drawn (a list under the reader, a button
// hidden while a form is open). A removal moves focus to the next row, else
// the previous, else the list's heading (`after_removal`), and whatever
// still vanishes under focus falls back to the page's heading or column
// (`keep_focus_drawn`). Every such move goes through `focus`, which also
// scrolls the target into view.

/// Moves keyboard focus to `handle` and scrolls it into view as a keyboard
/// move does, for focus the app moves after an action (which may have been a
/// click).
pub(crate) fn focus(handle: &FocusHandle, window: &mut Window, cx: &mut App) {
    // Also keeps a caller that runs every frame from drawing forever.
    if handle.is_focused(window) {
        return;
    }
    window.focus(handle, cx);
    reveal_focus(handle, window, cx);
}

/// Scrolls `handle` into view once it has focus and is drawn inside a
/// [`reveal`] unit, for a control that focuses itself (a text field).
pub(crate) fn reveal_focus(handle: &FocusHandle, window: &mut Window, cx: &mut App) {
    let key = window.window_handle().window_id();
    cx.default_global::<RevealRequests>()
        .0
        .insert(key, handle.downgrade());
    // A scope finds the unit holding focus in the last drawn frame, and the
    // target may first be drawn in the next one: draw two more.
    window.on_next_frame(|window, _| {
        window.refresh();
        window.on_next_frame(|window, _| window.refresh());
    });
}

/// Per window, the element [`reveal_focus`] last asked to scroll into
/// view, until a scope does or focus moves elsewhere.
#[derive(Default)]
struct RevealRequests(HashMap<WindowId, WeakFocusHandle>);

impl Global for RevealRequests {}

/// Whether `focused` is the element this window asked to reveal. A request
/// whose element no longer has focus is dropped, so it never scrolls later
/// (a request for an element in no unit, such as the page column, would
/// otherwise stay).
fn reveal_requested(focused: Option<&FocusHandle>, window: &Window, cx: &mut App) -> bool {
    let key = window.window_handle().window_id();
    let requests = &mut cx.default_global::<RevealRequests>().0;
    let Some(requested) = requests.get(&key).and_then(WeakFocusHandle::upgrade) else {
        requests.remove(&key);
        return false;
    };
    if focused.is_some_and(|focused| *focused == requested) {
        return true;
    }
    requests.remove(&key);
    false
}

/// Focus handles a view owns for elements it draws again and again (rows,
/// entries, buttons), one per key. An element's own handle lives only while
/// it is drawn, so focus could not return to a row hidden under the reader;
/// these live until [`Handles::prune`] finds them neither drawn nor focused.
/// A handle is a tab stop (for a custom div; a gpui-component `Button`
/// keeps its own tab-stop state on the handle it tracks).
pub(crate) struct Handles<K> {
    inner: RefCell<HandleMap<K>>,
}

struct HandleMap<K> {
    handles: HashMap<K, FocusHandle>,
    /// Keys asked for since the last prune.
    drawn: HashSet<K>,
}

impl<K> Default for Handles<K> {
    fn default() -> Self {
        Self {
            inner: RefCell::new(HandleMap {
                handles: HashMap::new(),
                drawn: HashSet::new(),
            }),
        }
    }
}

impl<K: Eq + Hash + Clone> Handles<K> {
    /// The handle of `key`'s element, made the first time; call it while
    /// drawing that element.
    pub(crate) fn get(&self, key: K, cx: &App) -> FocusHandle {
        let mut inner = self.inner.borrow_mut();
        inner.drawn.insert(key.clone());
        inner
            .handles
            .entry(key)
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    /// `key`'s handle if its element has been drawn and not pruned.
    pub(crate) fn find(&self, key: &K) -> Option<FocusHandle> {
        self.inner.borrow().handles.get(key).cloned()
    }

    /// The key of the element `handle` belongs to.
    pub(crate) fn key_of(&self, handle: &FocusHandle) -> Option<K> {
        self.inner
            .borrow()
            .handles
            .iter()
            .find(|(_, own)| *own == handle)
            .map(|(key, _)| key.clone())
    }

    /// Drops the handles of elements not drawn since the last prune, except
    /// the focused one: focus that vanishes with its row stays readable, so
    /// `keep_focus_drawn` moves it on. Call it once per render of the view,
    /// before drawing.
    pub(crate) fn prune(&self, window: &Window) {
        self.prune_keeping(window, |_| false);
    }

    /// [`Handles::prune`], also keeping the handles of `keep`'s keys (a
    /// button hidden while the form it opened shows).
    pub(crate) fn prune_keeping(&self, window: &Window, keep: impl Fn(&K) -> bool) {
        let mut inner = self.inner.borrow_mut();
        let HandleMap { handles, drawn } = &mut *inner;
        handles.retain(|key, handle| drawn.contains(key) || keep(key) || handle.is_focused(window));
        drawn.clear();
    }
}

/// The element that had focus when the user did something that takes focus
/// away (opened the reader or a form, removed a row). Weak, so it keeps no
/// closed page's handle alive.
#[derive(Clone, Default)]
pub(crate) struct Opener(Option<WeakFocusHandle>);

impl Opener {
    pub(crate) fn record(window: &Window, cx: &App) -> Self {
        Self(window.focused(cx).map(|focused| focused.downgrade()))
    }

    /// The element, while it still exists.
    pub(crate) fn handle(&self) -> Option<FocusHandle> {
        self.0.as_ref().and_then(WeakFocusHandle::upgrade)
    }

    /// Whether focus has stayed put since: still on the element, or nowhere
    /// because the element went away. A focus move that waits for a write or
    /// a read gives way when the user has moved on.
    pub(crate) fn unmoved(&self, window: &Window, cx: &App) -> bool {
        match window.focused(cx) {
            None => true,
            Some(focused) => self.handle().is_some_and(|handle| handle == focused),
        }
    }
}

/// Where focus goes after the user removed rows from a list.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AfterRemoval<K> {
    /// The row is still listed (the write failed, or it stays): leave focus.
    Stay,
    Row(K),
    /// No row left nearby: the list's heading.
    Heading,
}

/// After the user removed `removed` from a list drawn as `order` (the
/// rows of one action), and the list now holds `listed`: the first row after
/// the first removed one that is still listed, else the last one before it,
/// else the heading, as the Svelte list moves focus.
pub(crate) fn after_removal<K: PartialEq + Clone>(
    order: &[K],
    removed: &[K],
    listed: &[K],
) -> AfterRemoval<K> {
    let Some(anchor) = order.iter().position(|key| removed.contains(key)) else {
        return AfterRemoval::Stay;
    };
    if listed.contains(&order[anchor]) {
        return AfterRemoval::Stay;
    }
    let near = order[anchor + 1..]
        .iter()
        .chain(order[..anchor].iter().rev())
        .find(|key| listed.contains(key));
    match near {
        Some(key) => AfterRemoval::Row(key.clone()),
        None => AfterRemoval::Heading,
    }
}

/// Rows the user removed (moved to 휴지통, restored, deleted, dismissed),
/// waiting for the read that shows the list without them.
pub(crate) struct Removal<K> {
    from: Opener,
    order: Vec<K>,
    removed: Vec<K>,
    /// The generation of that read, once the write has succeeded.
    read: Option<u64>,
}

impl<K: PartialEq + Clone> Removal<K> {
    /// Records the focus and the drawn rows as the user acts.
    pub(crate) fn new(order: Vec<K>, removed: Vec<K>, window: &Window, cx: &App) -> Self {
        Self {
            from: Opener::record(window, cx),
            order,
            removed,
            read: None,
        }
    }

    /// The read (by its generation) whose answer first shows the result;
    /// any later read does too.
    pub(crate) fn read_by(&mut self, generation: u64) {
        self.read = Some(generation);
    }

    /// Once read `generation` has answered with `listed`: takes the removal
    /// it shows and says where focus goes. A newer read that replaced the
    /// first (a poll's refresh, an emptied page read again) settles it too,
    /// as generations only grow.
    pub(crate) fn settle(
        slot: &mut Option<Self>,
        generation: u64,
        listed: &[K],
    ) -> Option<(Opener, AfterRemoval<K>)> {
        let removal =
            slot.take_if(|removal| removal.read.is_some_and(|read| generation >= read))?;
        let after = after_removal(&removal.order, &removal.removed, listed);
        Some((removal.from, after))
    }
}

/// Keeps keyboard focus on something drawn. GPUI leaves focus on an element
/// that stops rendering (a page left with focus on a control whose owner
/// lives on, such as the calendar grid, or a row a refresh removed), and
/// while that element's handle is alive `window.focused()` still returns
/// it: Tab, dispatched from the focused element, then reaches no binding,
/// and gpui-base's Tab for an unfocused window does not run either. On the
/// frame focus is lost this moves it to the first drawn of `fallback` (the
/// page's heading, then its column), else clears it, which gives Tab back
/// to the unfocused path (the first tab stop). A dropped handle already
/// reads as unfocused, and an intentional blur is left alone.
pub(crate) fn keep_focus_drawn<T: 'static>(
    window: &mut Window,
    cx: &mut Context<T>,
    fallback: impl Fn(&T, &App) -> Vec<FocusHandle> + 'static,
) -> Subscription {
    cx.on_focus_lost(window, move |this, window, cx| {
        let Some(focused) = window.focused(cx) else {
            return;
        };
        if focused.is_rendered(window) {
            return;
        }
        let target = fallback(this, cx)
            .into_iter()
            .find(|fallback| fallback.is_rendered(window));
        match target {
            Some(target) => focus(&target, window, cx),
            None => window.blur(cx),
        }
        // GPUI schedules no frame for focus moved by a focus-lost listener,
        // so draw one to report the new focus (focus ring, VoiceOver).
        window.on_next_frame(|window, _| window.refresh());
    })
}

/// Whether keyboard focus is inside `handle`'s element, for controls shown
/// only on hover or focus (Svelte's `:focus-within` reveal, which WebKit
/// gives only to keyboard focus). Focus that arrives by mouse does not count;
/// focus that arrives by keyboard keeps counting until it leaves, even after
/// the mouse moves (GPUI counts a mouse move as mouse input). `key` must be
/// unique to the element in the window.
pub(crate) fn keyboard_focus_within(
    key: impl Into<ElementId>,
    handle: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let latch = window.use_keyed_state(key, cx, |_, _| false);
    let inside = handle.contains_focused(window, cx);
    let revealed = inside && (*latch.read(cx) || window.last_input_was_keyboard());
    if *latch.read(cx) != revealed {
        latch.write(cx, revealed);
    }
    revealed
}

// Keyboard focus scrolling. GPUI scrolls nothing into view when focus
// moves (only `List` consumes `request_autoscroll`), and it exposes no
// bounds for the focused element. So the parts of a scrolling container
// that hold tab stops are wrapped in `reveal`, which records its bounds
// and puts a focus id on its own dispatch node (never a tab stop, and with
// no mouse-down focusing, unlike `track_focus`), so containment can be
// asked; `reveal_scope` wraps the scrolling div and, when keyboard focus
// moves onto a new element, scrolls its `ScrollHandle` until the smallest
// unit holding that focus is in view.

/// Units recorded during the prepaint of each open `reveal_scope`,
/// innermost last.
#[derive(Default)]
struct RevealScopes(Vec<Vec<RevealUnit>>);

impl Global for RevealScopes {}

/// The ids of the units being prepainted, outermost first. A unit's state
/// is keyed by this whole path under the element id stack: a unit pushes
/// no id onto that stack (its child keeps its own global id), so two
/// sibling containers built by one helper, each inside its own unit, would
/// otherwise give their units the same key.
#[derive(Default)]
struct RevealPath(Vec<ElementId>);

impl Global for RevealPath {}

/// Runs `f` with `path` pushed onto the element id stack.
fn with_unit_id<R>(
    window: &mut Window,
    path: &[ElementId],
    f: impl FnOnce(&GlobalElementId, &mut Window) -> R,
) -> R {
    match path {
        [] => unreachable!("a unit's path holds its own id"),
        [last] => window.with_global_id(last.clone(), f),
        [first, rest @ ..] => window.with_id(first.clone(), |window| with_unit_id(window, rest, f)),
    }
}

struct RevealUnit {
    handle: FocusHandle,
    bounds: Bounds<Pixels>,
}

/// Space kept between a revealed unit and the container's edge.
pub(crate) const REVEAL_MARGIN: f32 = 12.;

/// Marks `child` as a part of a scrolling container that keyboard focus
/// scrolls into view. `id` keys the unit's own state and must be unique
/// among its siblings; it is not pushed onto the element id stack, so the
/// child keeps its own global id (its focus handles, keyed state and
/// accessibility node do not depend on the unit's position).
pub(crate) fn reveal(id: impl Into<ElementId>, child: impl IntoElement) -> Reveal {
    Reveal {
        id: id.into(),
        child: Some(child.into_any_element()),
    }
}

/// For a roving group, whose one focus handle moves between elements: the
/// scope finds the newly focused element's unit only in the frame after it
/// is drawn, so a key handler that moves the handle asks for that frame.
pub(crate) fn recheck_reveal(window: &Window) {
    window.on_next_frame(|window, _| window.refresh());
}

/// A div whose every child is a [`reveal`] unit, keyed by position. Used for
/// the root of each page, pane and section list inside a scrolling
/// container, so every tab stop in it lies in some unit whatever control it
/// is (a hint button, a toolbar button, a field) without wrapping each one;
/// finer units inside (rows, chips) still win, as the smallest unit holding
/// focus is the one revealed.
/// Its units are keyed by the call site and position, so sibling
/// containers (a nav column beside a pane) never share a key.
#[track_caller]
pub(crate) fn sections() -> Sections {
    Sections {
        inner: div(),
        site: Arc::new(ElementId::CodeLocation(*core::panic::Location::caller())),
        count: 0,
    }
}

/// See [`sections`].
pub(crate) struct Sections {
    inner: Div,
    site: Arc<ElementId>,
    count: usize,
}

impl Styled for Sections {
    fn style(&mut self) -> &mut StyleRefinement {
        self.inner.style()
    }
}

impl InteractiveElement for Sections {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.inner.interactivity()
    }
}

impl ParentElement for Sections {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        for element in elements {
            self.inner.extend([reveal(
                ElementId::NamedChild(self.site.clone(), self.count.to_string().into()),
                element,
            )
            .into_any_element()]);
            self.count += 1;
        }
    }
}

impl Element for Sections {
    type RequestLayoutState = <Div as Element>::RequestLayoutState;
    type PrepaintState = <Div as Element>::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        Element::id(&self.inner)
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        Element::source_location(&self.inner)
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.inner.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.inner
            .prepaint(id, inspector_id, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner
            .paint(id, inspector_id, bounds, layout, prepaint, window, cx)
    }

    // The root's own role and name (a labelled group, say) are the inner
    // div's; without these the root would add no accessibility node.
    fn a11y_role(&self) -> Option<Role> {
        self.inner.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.inner.write_a11y_info(node);
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        self.inner.a11y_synthetic_children(prepaint, builder);
    }
}

/// Each of `children` as a [`reveal`] unit, keyed by `prefix` and position.
pub(crate) fn reveal_each(
    prefix: &'static str,
    children: impl IntoIterator<Item = impl IntoElement>,
) -> impl Iterator<Item = Reveal> {
    children
        .into_iter()
        .enumerate()
        .map(move |(index, child)| reveal((prefix, index), child))
}

/// See [`reveal`].
pub(crate) struct Reveal {
    id: ElementId,
    child: Option<AnyElement>,
}

impl Element for Reveal {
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
        let mut child = self.child.take().expect("laid out once");
        (child.request_layout(window, cx), child)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let path = {
            let path = &mut cx.default_global::<RevealPath>().0;
            path.push(self.id.clone());
            path.clone()
        };
        // The path is pushed only around this lookup, not around the child.
        let handle = with_unit_id(window, &path, |id, window| {
            window.with_element_state(id, |handle, _| {
                let handle: FocusHandle = handle.unwrap_or_else(|| cx.focus_handle());
                (handle.clone(), handle)
            })
        });
        window.set_focus_handle(&handle, cx);
        if let Some(scope) = cx.default_global::<RevealScopes>().0.last_mut() {
            scope.push(RevealUnit { handle, bounds });
        }
        child.prepaint(window, cx);
        cx.default_global::<RevealPath>().0.pop();
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.paint(window, cx);
    }
}

/// Wraps a scrolling div that tracks `scroll`, scrolling the `reveal`
/// units inside it into view as keyboard focus reaches them.
pub(crate) fn reveal_scope(
    id: impl Into<ElementId>,
    scroll: &ScrollHandle,
    child: impl IntoElement,
) -> RevealScope {
    RevealScope {
        id: id.into(),
        scroll: scroll.clone(),
        child: Some(child.into_any_element()),
    }
}

/// See [`reveal_scope`].
pub(crate) struct RevealScope {
    id: ElementId,
    scroll: ScrollHandle,
    child: Option<AnyElement>,
}

/// What a scope last saw focused (the element and its smallest unit), so it
/// scrolls only when keyboard focus moves, not while the user scrolls away.
/// Weak: a strong handle here kept a closed reader's handle alive, so
/// `window.focused()` still returned it and Tab, which GPUI dispatches from
/// the focused element, found no element and did nothing.
#[derive(Default)]
struct ScopeState {
    seen: Option<(WeakFocusHandle, Option<WeakFocusHandle>)>,
}

impl Element for RevealScope {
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
        let mut child = self.child.take().expect("laid out once");
        (child.request_layout(window, cx), child)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        cx.default_global::<RevealScopes>().0.push(Vec::new());
        child.prepaint(window, cx);
        let units = cx
            .default_global::<RevealScopes>()
            .0
            .pop()
            .unwrap_or_default();
        let focused = window.focused(cx);
        let collided = std::cell::Cell::new(false);
        // Containment is read from the last drawn frame; a unit drawn for
        // the first time is found on the next frame, which then reveals.
        let unit = focused.as_ref().and_then(|focused| {
            units
                .iter()
                .filter(|unit| unit.handle.contains(focused, window))
                // Two units with one handle (a repeated id among siblings)
                // map to one node, so containment cannot tell them apart:
                // reveal nothing rather than the wrong one.
                .filter(|unit| {
                    let shared = units
                        .iter()
                        .filter(|other| other.handle == unit.handle)
                        .count();
                    if shared > 1 {
                        collided.set(true);
                    }
                    shared == 1
                })
                .min_by(|a, b| {
                    let size =
                        |unit: &RevealUnit| (unit.bounds.size.height, unit.bounds.size.width);
                    size(a)
                        .partial_cmp(&size(b))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });
        let seen = focused.as_ref().map(|focused| {
            (
                focused.downgrade(),
                unit.map(|unit| unit.handle.downgrade()),
            )
        });
        // Read every frame, so the state also survives frames with nothing
        // focused.
        let (moved, refocused) = window.with_element_state(id.expect("an id"), |state, _| {
            let mut state: ScopeState = state.unwrap_or_default();
            let moved = state.seen != seen;
            let refocused = state.seen.as_ref().map(|(focused, _)| focused)
                != seen.as_ref().map(|(focused, _)| focused);
            state.seen = seen;
            ((moved, refocused), state)
        });
        // A bug to fix (a repeated unit id), reported once per focus move
        // rather than every frame, and without stopping the app.
        if moved && collided.get() {
            eprintln!("Reveal: units share a focus handle; focus is not scrolled into view.");
        }
        // Focus the app moved (`reveal_focus`) scrolls; so does any other
        // focus move except a click, which lands on something in view:
        // keyboard moves (Tab, arrow keys, the skip link) and VoiceOver's
        // (its cursor moves keyboard focus through the Focus action, and a
        // press then needs the element in view, see `offscreen_press`).
        // Without a key press only a new focused element counts, so a list
        // that redraws around a clicked row does not jump to it.
        let requested = reveal_requested(focused.as_ref(), window, cx);
        let keyboard = window.last_input_was_keyboard();
        let clicked =
            |unit: &RevealUnit| !keyboard && unit.bounds.contains(&window.mouse_position());
        let reveal = requested
            || (keyboard && moved)
            || (!keyboard && refocused && !unit.is_some_and(clicked));
        if !reveal {
            return;
        }
        // A request waits for the scope (and frame) that holds its unit.
        let Some(unit) = unit else {
            return;
        };
        if requested {
            let key = window.window_handle().window_id();
            cx.default_global::<RevealRequests>().0.remove(&key);
        }
        let viewport = self.scroll.bounds();
        let delta = reveal_delta(
            (viewport.top(), viewport.bottom()),
            (unit.bounds.top(), unit.bounds.bottom()),
            px(REVEAL_MARGIN),
        );
        if delta == px(0.) {
            return;
        }
        let mut offset = self.scroll.offset();
        offset.y = (offset.y + delta).clamp(-self.scroll.max_offset().y, px(0.));
        let scroll = self.scroll.clone();
        // Drawing ignores invalidation, so the new offset lands next frame.
        window.on_next_frame(move |window, _| {
            scroll.set_offset(offset);
            window.refresh();
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.paint(window, cx);
        offscreen_press(&self.scroll, window);
    }
}

/// Makes a VoiceOver press reach a control scrolled out of the window.
/// GPUI answers a press on an element without its own accessibility Click
/// handler (every gpui-component control; our `Press` divs have one) with a
/// synthetic click at the element's last bounds, which for an element
/// scrolled out of sight lies outside the window and hits nothing. A real
/// click never lands outside the window, so a press there is that synthetic
/// click: if it falls in this scope's content, the content scrolls the
/// element to the middle of the view and the click is sent again where the
/// element now is, on the next frame.
fn offscreen_press(scroll: &ScrollHandle, window: &mut Window) {
    let scroll = scroll.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        // Under a modal the page cannot be pressed; scrolling it would only
        // move it under the dialog.
        if phase != DispatchPhase::Capture
            || event.button != MouseButton::Left
            || window.has_active_dialog(cx)
        {
            return;
        }
        let size = window.viewport_size();
        let viewport = scroll.bounds();
        let Some(shift) = press_shift(
            (f32::from(size.width), f32::from(size.height)),
            (
                f32::from(viewport.left()),
                f32::from(viewport.top()),
                f32::from(viewport.right()),
                f32::from(viewport.bottom()),
            ),
            (
                f32::from(scroll.offset().y),
                f32::from(scroll.max_offset().y),
            ),
            (f32::from(event.position.x), f32::from(event.position.y)),
        ) else {
            return;
        };
        cx.stop_propagation();
        let mut offset = scroll.offset();
        offset.y += px(shift);
        scroll.set_offset(offset);
        window.refresh();
        let position = point(event.position.x, event.position.y + px(shift));
        let modifiers = event.modifiers;
        // Its hitbox moves only when the next frame is drawn.
        window.on_next_frame(move |window, _| {
            window.refresh();
            window.on_next_frame(move |window, cx| {
                for input in [
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position,
                        modifiers,
                        click_count: 1,
                        first_mouse: false,
                    }),
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position,
                        modifiers,
                        click_count: 1,
                    }),
                ] {
                    window.dispatch_event(input, cx);
                }
            });
        });
    });
}

/// For a press at `point` (x, y) in a window of `window` (width, height):
/// when the point is outside the window but within the content of a
/// scrolling view (`viewport` left, top, right, bottom, scrolled by
/// `scroll` (offset, max offset), offsets negative downwards), how far to
/// move the content (positive: down) to bring the point to the view's
/// middle, as far as the content scrolls. `None` for a point in the window
/// or outside this view's content.
fn press_shift(
    window: (f32, f32),
    viewport: (f32, f32, f32, f32),
    scroll: (f32, f32),
    point: (f32, f32),
) -> Option<f32> {
    let (width, height) = window;
    let (left, top, right, bottom) = viewport;
    let (offset, max) = scroll;
    let (x, y) = point;
    let inside_window = (0.0..width).contains(&x) && (0.0..height).contains(&y);
    // The content runs from where its top is scrolled to, one view plus the
    // scrollable distance long.
    let content_top = top + offset;
    let content_bottom = content_top + (bottom - top) + max;
    if inside_window || !(left..right).contains(&x) || !(content_top..content_bottom).contains(&y) {
        return None;
    }
    let wanted = (top + bottom) / 2.0 - y;
    let shift = (offset + wanted).clamp(-max, 0.0) - offset;
    (shift != 0.0).then_some(shift)
}

/// How far to move content (positive: down) so that `unit` (top, bottom)
/// shows inside `viewport` (top, bottom) with `margin` to spare, moving as
/// little as possible: nothing when it is already in view, and for a unit
/// taller than the view, nothing while any of it shows (the focused part
/// may be the visible one), else its nearer edge is brought in. Either
/// axis: the reader's tables use it sideways (left, right).
pub(crate) fn reveal_delta(
    viewport: (Pixels, Pixels),
    unit: (Pixels, Pixels),
    margin: Pixels,
) -> Pixels {
    let (top, bottom) = (viewport.0 + margin, viewport.1 - margin);
    let (unit_top, unit_bottom) = unit;
    if unit_bottom - unit_top > bottom - top {
        if unit_bottom <= viewport.0 {
            return bottom - unit_bottom;
        }
        if unit_top >= viewport.1 {
            return top - unit_top;
        }
        return px(0.);
    }
    if unit_top < top {
        top - unit_top
    } else if unit_bottom > bottom {
        bottom - unit_bottom
    } else {
        px(0.)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        after_removal, alert, current_description, focus_ring, heading, label, live_status,
        press_shift, reveal_delta, sections, status, AfterRemoval, LiveRegion as _, Opener,
        Removal,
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
        let node = node_of(&label("note", "정보원이 꺼져 있습니다"));
        assert_eq!(node.role(), Role::Label);
        assert_eq!(node.value(), Some("정보원이 꺼져 있습니다"));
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
    fn delta(top: f32, bottom: f32) -> f32 {
        let delta = reveal_delta((px(100.), px(500.)), (px(top), px(bottom)), px(12.));
        f32::from(delta)
    }

    #[test]
    fn a_unit_in_view_does_not_scroll() {
        assert_eq!(delta(112., 488.), 0.);
        assert_eq!(delta(200., 240.), 0.);
    }

    #[test]
    fn a_unit_below_or_above_scrolls_just_enough() {
        // Below: content moves up until its bottom sits 12 px over the edge.
        assert_eq!(delta(520., 560.), 488. - 560.);
        // Partly below.
        assert_eq!(delta(480., 520.), 488. - 520.);
        // Above: content moves down until its top sits 12 px under the edge.
        assert_eq!(delta(40., 80.), 112. - 40.);
        assert_eq!(delta(90., 130.), 112. - 90.);
    }

    #[test]
    fn a_unit_taller_than_the_view_scrolls_only_when_out_of_sight() {
        // Any part showing: the focused part may be the one in view.
        assert_eq!(delta(50., 900.), 0.);
        assert_eq!(delta(300., 900.), 0.);
        // Wholly below: its top comes in; wholly above: its bottom.
        assert_eq!(delta(600., 1200.), 112. - 600.);
        assert_eq!(delta(-800., 90.), 488. - 90.);
    }

    /// A 1000×800 window whose page column spans x 200–1000 and y 0–800,
    /// scrolled down 300 of 2000.
    fn shift(x: f32, y: f32) -> Option<f32> {
        press_shift(
            (1000., 800.),
            (200., 0., 1000., 800.),
            (-300., 2000.),
            (x, y),
        )
    }

    #[test]
    fn a_press_below_the_window_scrolls_its_point_to_the_middle() {
        // A button 500 px below the window's bottom: content moves up so it
        // sits at y 400.
        assert_eq!(shift(600., 1300.), Some(400. - 1300.));
        // Above the window (scrolled past): content moves down.
        assert_eq!(shift(600., -100.), Some(300.));
    }

    #[test]
    fn a_press_scrolls_only_as_far_as_the_content_goes() {
        // Near the content's end (offset can reach -2000): only 1700 more.
        assert_eq!(shift(600., 2450.), Some(-1700.));
    }

    #[test]
    fn a_press_in_the_window_or_another_column_is_left_alone() {
        // In the window: a real click, or a press on something in view.
        assert_eq!(shift(600., 500.), None);
        // Below the window but in the sidebar's column, not this view's.
        assert_eq!(shift(100., 1300.), None);
        // Past the end of the content.
        assert_eq!(shift(600., 2600.), None);
    }

    #[test]
    fn a_removed_row_hands_focus_to_the_next_row() {
        // 3 went to 휴지통; 4 moved up into its place.
        assert_eq!(
            after_removal(&[1, 2, 3, 4], &[3], &[1, 2, 4]),
            AfterRemoval::Row(4)
        );
        // The next row after a run of removed rows, skipping the removed.
        assert_eq!(
            after_removal(&[1, 2, 3, 4, 5], &[2, 3, 4], &[1, 5]),
            AfterRemoval::Row(5)
        );
        // A row the next page brought in counts only if it was drawn: the
        // order is what the user saw.
        assert_eq!(after_removal(&[1, 2], &[1], &[2, 31]), AfterRemoval::Row(2));
    }

    #[test]
    fn the_last_removed_row_hands_focus_back_then_to_the_heading() {
        assert_eq!(
            after_removal(&[1, 2, 3], &[3], &[1, 2]),
            AfterRemoval::Row(2)
        );
        // Scattered removals look from the first one.
        assert_eq!(
            after_removal(&[1, 2, 3, 4], &[2, 4], &[1, 3]),
            AfterRemoval::Row(3)
        );
        assert_eq!(after_removal(&[1, 2], &[1, 2], &[]), AfterRemoval::Heading);
        // An emptied last page reads the page before it, none of whose rows
        // was drawn.
        assert_eq!(
            after_removal(&[61], &[61], &(31..61).collect::<Vec<_>>()),
            AfterRemoval::Heading
        );
    }

    #[test]
    fn a_row_still_listed_keeps_focus() {
        // 관심 없어요 left the pick in place, or the write changed nothing.
        assert_eq!(
            after_removal(&[1, 2, 3], &[2], &[1, 2, 3]),
            AfterRemoval::Stay
        );
        assert_eq!(after_removal(&[1, 2], &[9], &[1, 2]), AfterRemoval::Stay);
    }

    #[test]
    fn a_removal_settles_only_on_the_read_that_shows_it() {
        let removal = || Removal {
            from: Opener::default(),
            order: vec![1, 2, 3],
            removed: vec![2],
            read: None,
        };
        // Before its write succeeded, no read shows it.
        let mut slot = Some(removal());
        assert!(Removal::settle(&mut slot, 4, &[1, 3]).is_none());
        assert!(slot.is_some());

        let mut slot = Some(removal());
        slot.as_mut().unwrap().read_by(5);
        // A read started before the write ended does not show it.
        assert!(Removal::settle(&mut slot, 4, &[1, 2, 3]).is_none());
        let (_, after) = Removal::settle(&mut slot, 5, &[1, 3]).expect("settled");
        assert_eq!(after, AfterRemoval::Row(3));
        assert!(slot.is_none());

        // A newer read that replaced it (a poll's refresh, an emptied page
        // read again) settles it as well.
        let mut slot = Some(removal());
        slot.as_mut().unwrap().read_by(5);
        let (_, after) = Removal::settle(&mut slot, 7, &[1]).expect("settled");
        assert_eq!(after, AfterRemoval::Row(1));
    }

    #[test]
    fn a_sections_root_keeps_its_role_and_name() {
        let root = sections()
            .id("feed-settings")
            .role(Role::Group)
            .aria_label("공지 피드")
            .child("피드");
        let node = node_of(&root);
        assert_eq!(node.role(), Role::Group);
        assert_eq!(node.label(), Some("공지 피드"));
    }
}
