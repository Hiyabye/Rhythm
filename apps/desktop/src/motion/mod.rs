//! Motion: durations from `.impeccable/design.json`, the ease-out curve and
//! the reduced-motion policy (`docs/DESIGN.md`, "Motion").
//!
//! Reduced motion follows macOS: movement stops and fades stay, so an
//! entrance still shows that something arrived. GPUI's `with_animation` and
//! gpui-base's springs and presence draw their end state at once while
//! `App::reduce_motion` is set, so an entrance that keeps its fade goes
//! through [`Enter`]. gpui-base reads the OS setting into `reduce_motion` at
//! startup and [`follow_os`] reads it again.
//!
//! Each primitive has its own file and is used through this module
//! (`motion::presence`, `motion::Enter`); this file keeps the durations, the
//! curve and the fading level they share.

mod enter;
mod flip;
mod glide;
mod hover;
mod morph;
mod presence;
mod settling;
mod turning;

pub(crate) use {
    enter::{Enter, EnterExt},
    flip::{flip_list, FlipExt},
    glide::{glide, GlideTarget, GlideTargetExt},
    hover::{hover_layer, hover_outline, HoverOpacityExt, HoverTextColorExt},
    morph::{morph, Morph},
    presence::{presence, Presence},
    settling::settling,
    turning::turning,
};

use gpui_kit::App;
use std::time::{Duration, Instant};

/// Views, panes and page swaps fading in.
pub(crate) const ENTRY_FADE: u64 = 140;

/// The save notice rising into place and setup steps entering from the side.
pub(crate) const FLY: u64 = 180;

/// Opening a notice: the reader drills in from the right, and 뒤로 brings
/// the page back from the left.
pub(crate) const DRILL: u64 = 200;
pub(crate) const DRILL_SHIFT: f32 = 24.;

/// How far a month, a meal week or a list page enters from the side it
/// comes from, over [`FLY`].
pub(crate) const STEP_SHIFT: f32 = 12.;

/// An inserted picker chip growing in; GPUI has no element scale, so it
/// only fades.
pub(crate) const POP: u64 = 160;

/// A hover highlight fading in; quick, so it never lags the pointer.
pub(crate) const HOVER_IN: u64 = 80;

/// A hover highlight fading out; softer than the fade in.
pub(crate) const HOVER_OUT: u64 = 180;

/// A disclosure chevron turning between closed and open.
const TURN: u64 = 160;

/// A banner growing and fading in.
const REVEAL_IN: u64 = 180;

/// Leaving: a banner folding away or the save notice fading out; quicker
/// than the way in.
const REVEAL_OUT: u64 = 120;

/// A check mark settling: the period of its underdamped spring, its
/// damping ratio (overshooting by a fifth of its travel, to about 108 %)
/// and when it counts as at rest.
const SETTLE_RESPONSE: Duration = Duration::from_millis(300);
const SETTLE_DAMPING: f32 = 0.45;
const SETTLE_EPSILON: f32 = 0.005;

/// The response of a selection indicator's glide: the period of its
/// critically damped spring, which settles a little after it (`Spring`).
const GLIDE_RESPONSE: Duration = Duration::from_millis(280);

/// How close, in pixels, a glide must come to rest before it stops.
const GLIDE_EPSILON: f32 = 0.5;

/// A progress bar easing between status polls.
pub(crate) const PROGRESS: u64 = 400;

/// One pass of a running progress bar's sheen (`progress-sheen`).
pub(crate) const PROGRESS_SHEEN: u64 = 1800;

/// One pass of an indeterminate progress bar's sweep (`progress-sweep`).
pub(crate) const PROGRESS_SWEEP: u64 = 1300;

/// Cubic ease-out.
fn cubic_out(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

/// Reads the OS reduced-motion setting again. gpui-base reads it only at
/// startup and does not follow changes on macOS or Windows, so the window
/// calls this whenever it becomes active.
pub(crate) fn follow_os(cx: &mut App) {
    gpui_kit::base::apply_system_reduce_motion(cx);
}

/// The highlight's strength, 0 to 1, moving towards `target` since
/// `started` from `from`.
#[derive(Clone, Copy)]
struct Highlight {
    from: f32,
    target: f32,
    started: Instant,
}

impl Highlight {
    fn at_rest(level: f32, now: Instant) -> Self {
        Self {
            from: level,
            target: level,
            started: now,
        }
    }

    /// The strength `elapsed` into the change and whether it still moves.
    /// The fade in is quicker than the fade out, and a reversal mid-way
    /// takes only its share of the time.
    fn level(&self, elapsed: Duration) -> (f32, bool) {
        self.level_over(elapsed, HOVER_IN, HOVER_OUT)
    }

    /// As [`Self::level`], rising over `rise` and falling over `fall`
    /// milliseconds.
    fn level_over(&self, elapsed: Duration, rise: u64, fall: u64) -> (f32, bool) {
        let ms = if self.target > self.from { rise } else { fall };
        let duration = Duration::from_millis(ms).mul_f32((self.target - self.from).abs());
        if duration.is_zero() || elapsed >= duration {
            return (self.target, false);
        }
        let eased = cubic_out(elapsed.as_secs_f32() / duration.as_secs_f32());
        (self.from + (self.target - self.from) * eased, true)
    }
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

    #[test]
    fn a_highlight_fades_in_quickly_and_out_softly() {
        let now = Instant::now();
        let fade_in = Highlight {
            from: 0.,
            target: 1.,
            started: now,
        };
        assert_eq!(fade_in.level(Duration::ZERO), (0., true));
        assert_eq!(fade_in.level(Duration::from_millis(40)), (0.875, true));
        assert_eq!(fade_in.level(Duration::from_millis(HOVER_IN)), (1., false));
        let fade_out = Highlight {
            from: 1.,
            target: 0.,
            started: now,
        };
        assert_eq!(fade_out.level(Duration::from_millis(90)), (0.125, true));
        assert_eq!(
            fade_out.level(Duration::from_millis(HOVER_OUT)),
            (0., false)
        );
    }

    #[test]
    fn a_reversed_highlight_takes_only_its_share_of_the_time() {
        let half_out = Highlight {
            from: 0.5,
            target: 0.,
            started: Instant::now(),
        };
        assert_eq!(
            half_out.level(Duration::from_millis(HOVER_OUT / 2)),
            (0., false)
        );
        assert!(half_out.level(Duration::from_millis(HOVER_OUT / 4)).1);
        assert_eq!(
            Highlight::at_rest(1., Instant::now()).level(Duration::ZERO),
            (1., false)
        );
    }
}
