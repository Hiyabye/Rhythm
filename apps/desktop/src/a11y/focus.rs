//! Focus flow (#352). A view that opens something records the element that
//! had focus (`Opener`) and sends focus back to it on close; the elements
//! focus returns to keep view-owned handles (`Handles`), so they outlive the
//! frames in which they are not drawn (a list under the reader, a button
//! hidden while a form is open). A removal moves focus to the next row, else
//! the previous, else the list's heading (`after_removal`), and whatever
//! still vanishes under focus falls back to the page's heading or column
//! (`keep_focus_drawn`). Every such move goes through `focus`, which also
//! scrolls the target into view.

use gpui_kit::*;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    hash::Hash,
};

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
pub(super) struct RevealRequests(pub(super) HashMap<WindowId, WeakFocusHandle>);

impl Global for RevealRequests {}

/// Whether `focused` is the element this window asked to reveal. A request
/// whose element no longer has focus is dropped, so it never scrolls later
/// (a request for an element in no unit, such as the page column, would
/// otherwise stay).
pub(super) fn reveal_requested(
    focused: Option<&FocusHandle>,
    window: &Window,
    cx: &mut App,
) -> bool {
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
/// else the heading.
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
/// only on hover or keyboard focus. Focus that arrives by mouse does not count;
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

#[cfg(test)]
mod tests {
    use super::{after_removal, AfterRemoval, Opener, Removal};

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
}
