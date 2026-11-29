use gpui_kit::component::input::InputEvent;

/// Tells the Enter that commits an IME composition (a Hangul syllable)
/// from one that submits, as the Svelte `isComposing`/keyCode 229 check
/// does. gpui-base's `InputState` emits no `Change` for marked (composing)
/// text and reports no composition with `PressEnter`. On macOS the
/// composing Enter goes to the input method, which commits the syllable
/// (one `Change`) and then sends `insertNewline:`, which GPUI dispatches as
/// the Enter action (`PressEnter`) within the same key event, after the
/// marked range is gone. So a `Change` since the last frame marks that
/// Enter; a frame cannot run inside one key event. A typed letter and an
/// Enter both handled before one frame would also be held back, and the
/// next Enter submits.
#[derive(Default)]
pub(super) struct EnterGuard {
    edited: bool,
}

/// What an input field's event asks of the pane.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// An edit: call [`EnterGuard::frame`] after the next frame.
    AwaitFrame,
    Submit,
    /// Focus moved.
    Redraw,
    Nothing,
}

impl EnterGuard {
    pub(super) fn event(&mut self, event: &InputEvent) -> Step {
        match event {
            InputEvent::Change => {
                self.edited = true;
                Step::AwaitFrame
            }
            InputEvent::PressEnter { .. } if self.edited => Step::Nothing,
            InputEvent::PressEnter { .. } => Step::Submit,
            InputEvent::Focus | InputEvent::Blur => Step::Redraw,
        }
    }

    pub(super) fn frame(&mut self) {
        self.edited = false;
    }
}

#[cfg(test)]
mod tests {
    use super::{EnterGuard, InputEvent, Step};

    #[test]
    fn an_enter_with_the_edit_it_commits_is_ignored_and_a_later_one_submits() {
        let enter = InputEvent::PressEnter {
            secondary: false,
            shift: false,
        };
        let mut guard = EnterGuard::default();
        // Enter on untouched text submits.
        assert_eq!(guard.event(&enter), Step::Submit);
        // A Hangul syllable: the input method commits it (one Change) and the
        // same key event's Enter follows before any frame.
        assert_eq!(guard.event(&InputEvent::Change), Step::AwaitFrame);
        assert_eq!(guard.event(&enter), Step::Nothing);
        // The next Enter, after a frame, submits.
        guard.frame();
        assert_eq!(guard.event(&enter), Step::Submit);
        // Typing in ASCII: each letter is drawn before Enter is pressed.
        assert_eq!(guard.event(&InputEvent::Change), Step::AwaitFrame);
        guard.frame();
        assert_eq!(guard.event(&enter), Step::Submit);
        assert_eq!(guard.event(&InputEvent::Focus), Step::Redraw);
    }
}
