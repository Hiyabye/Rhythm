//! Motion: durations from `.impeccable/design.json` "motion" (added as the
//! pages that use them are ported) and the ease-out curve the Tauri app uses
//! (`src/lib/motion.ts`).
//!
//! Reduced motion needs no zeroing here: GPUI animations and gpui-base
//! transitions draw their end state while `App::reduce_motion` is set, and
//! gpui-base reads the OS setting into it at startup ([`follow_os`] reads it
//! again).

use gpui_kit::{Animation, App};
use std::time::Duration;

/// Views, panes and page swaps fading in (`fade` in `motion.ts`).
pub(crate) const ENTRY_FADE: u64 = 140;

/// The save notice rising into place (`fly` in `motion.ts`).
pub(crate) const FLY: u64 = 180;

/// An inserted picker chip growing in (`pop` in `motion.ts`); GPUI has no
/// element scale, so it only fades.
pub(crate) const POP: u64 = 160;

/// A progress bar easing between status polls (`Progress.svelte`).
pub(crate) const PROGRESS: u64 = 400;

/// One pass of a running progress bar's sheen (`progress-sheen`).
pub(crate) const PROGRESS_SHEEN: u64 = 1800;

/// One pass of an indeterminate progress bar's sweep (`progress-sweep`).
pub(crate) const PROGRESS_SWEEP: u64 = 1300;

/// A one-shot ease-out animation of `ms` milliseconds.
pub(crate) fn ease_out(ms: u64) -> Animation {
    Animation::new(Duration::from_millis(ms)).with_easing(cubic_out)
}

/// Svelte's `cubicOut`.
fn cubic_out(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

/// Reads the OS reduced-motion setting again. gpui-base reads it only at
/// startup and does not follow changes on macOS or Windows, so the window
/// calls this whenever it becomes active.
pub(crate) fn follow_os(cx: &mut App) {
    gpui_kit::base::apply_system_reduce_motion(cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ease_out_starts_fast_and_ends_at_rest() {
        assert_eq!(cubic_out(0.), 0.);
        assert_eq!(cubic_out(1.), 1.);
        assert_eq!(cubic_out(0.5), 0.875);
    }
}
