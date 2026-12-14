//! Paste into a password field (user decision, #627). gpui-kit 1.0 turns
//! each pasted line break into a space in a single-line input. A password
//! copied together with its line ending would then end in a space and fail
//! to log in, so the Cybercampus and mail password fields drop pasted line
//! breaks instead, as before 1.0. Spaces inside the copied text stay.

use gpui_kit::{component::input::InputState, App, ClipboardItem, Entity, Window};

/// A handler for `Input::on_paste` on a password field: inserts the
/// clipboard text without `\r` and `\n`, replacing the selection as the
/// input's own paste does (one undo step). A clipboard without text is left
/// to the input, which ignores it. `on_paste` already skips a disabled or
/// read-only input.
pub(crate) fn without_line_breaks(
    state: &Entity<InputState>,
) -> impl Fn(&ClipboardItem, &mut Window, &mut App) -> bool + 'static {
    let state = state.downgrade();
    move |clipboard, window, cx| {
        let Some(text) = clipboard.text().filter(|text| !text.is_empty()) else {
            return false;
        };
        let text = text.replace(['\r', '\n'], "");
        state
            .update(cx, |state, cx| {
                // `replace` writes even to a non-editable input.
                if state.is_editable() {
                    state.replace(text, window, cx);
                }
            })
            .is_ok()
    }
}
