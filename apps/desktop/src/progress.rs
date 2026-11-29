//! The progress bar (`Progress.svelte`): a 6 px rounded `line` track with an
//! `accent-fill` fill that glides to each new value instead of jumping
//! between status polls, with a slow sheen while it runs. Without a value it
//! is indeterminate and sweeps a segment; under reduced motion it shows a
//! calm full track instead. Screen readers get a progress indicator with its
//! label and, unless indeterminate, its percentage.

use crate::{motion, theme};
use gpui_kit::{
    base::{transition, Progress as BaseProgress, ProgressIndicator, Transition},
    component::StyledExt as _,
    prelude::FluentBuilder as _,
    *,
};
use std::time::Duration;

/// One pass of the running sheen (`progress-sheen`).
const SHEEN: u64 = 1800;
/// One pass of the indeterminate sweep (`progress-sweep`).
const SWEEP: u64 = 1300;
const SHEEN_WIDTH: f32 = 48.;
/// The indeterminate segment's share of the track.
const SEGMENT: f32 = 0.32;

/// How full the bar is, from 0 to 1, or `None` when indeterminate. A `max`
/// of 0 counts as 1, as `max || 1` does.
pub(crate) fn ratio(value: Option<f64>, max: f64) -> Option<f32> {
    let max = if max == 0. { 1. } else { max };
    value.map(|value| (value / max).clamp(0., 1.) as f32)
}

#[derive(IntoElement)]
pub(crate) struct Progress {
    id: ElementId,
    label: SharedString,
    value: Option<f64>,
    max: f64,
}

impl Progress {
    /// An indeterminate bar named `label` (the Svelte `<label>`'s text).
    pub(crate) fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            value: None,
            max: 1.,
        }
    }

    pub(crate) fn value(mut self, value: f64, max: f64) -> Self {
        self.value = Some(value);
        self.max = max;
        self
    }
}

impl RenderOnce for Progress {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = *theme::palette(cx);
        let ratio = ratio(self.value, self.max);
        let reduce_motion = cx.reduce_motion();
        // Finishes at once under reduced motion.
        let shown = transition(
            ElementId::from((self.id.clone(), "fill")),
            ratio.unwrap_or(0.),
            Transition::new(Duration::from_millis(motion::PROGRESS)),
            window,
            cx,
        );
        let fill = ProgressIndicator::new()
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .overflow_hidden()
            .rounded(px(3.))
            .bg(palette.accent_fill);
        let fill = match ratio {
            // The sweep would freeze as a stray segment.
            None if reduce_motion => fill.w_full().opacity(0.45).into_any_element(),
            None => fill
                .w(relative(SEGMENT))
                .with_animation(
                    ElementId::from((self.id.clone(), "sweep")),
                    Animation::new(Duration::from_millis(SWEEP))
                        .repeat()
                        .with_easing(ease_in_out),
                    // From just before the track to just past it.
                    |fill, delta| fill.left(relative(-SEGMENT + (1. + SEGMENT) * delta)),
                )
                .into_any_element(),
            Some(ratio) => fill
                .w(relative(shown))
                .when(ratio < 1. && !reduce_motion, |fill| {
                    fill.child(sheen(self.id.clone()))
                })
                .into_any_element(),
        };
        BaseProgress::new(self.id)
            .indeterminate(ratio.is_none())
            .value(ratio.unwrap_or(0.) * 100.)
            .accessibility_label(self.label)
            .relative()
            .w_full()
            .h(px(6.))
            .overflow_hidden()
            .rounded(px(3.))
            .bg(palette.line)
            .child(fill)
    }
}

/// A faint highlight passing over the fill, which says the transfer is still
/// alive between polls.
fn sheen(id: ElementId) -> impl IntoElement {
    let clear = white().opacity(0.);
    let bright = white().opacity(0.32);
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .w(px(SHEEN_WIDTH))
        .h_flex()
        .child(div().flex_1().h_full().bg(linear_gradient(
            90.,
            linear_color_stop(clear, 0.),
            linear_color_stop(bright, 1.),
        )))
        .child(div().flex_1().h_full().bg(linear_gradient(
            90.,
            linear_color_stop(bright, 0.),
            linear_color_stop(clear, 1.),
        )))
        .with_animation(
            ElementId::from((id, "sheen")),
            Animation::new(Duration::from_millis(SHEEN))
                .repeat()
                .with_easing(ease_in_out),
            // From fully left of the fill to fully right of it.
            |sheen, delta| {
                sheen
                    .left(relative(delta))
                    .ml(px(-SHEEN_WIDTH * (1. - delta)))
            },
        )
}

#[cfg(test)]
mod tests {
    use super::ratio;

    #[test]
    fn the_ratio_is_clamped_to_the_track() {
        assert_eq!(ratio(Some(25.), 100.), Some(0.25));
        assert_eq!(ratio(Some(0.), 100.), Some(0.));
        assert_eq!(ratio(Some(150.), 100.), Some(1.));
        assert_eq!(ratio(Some(-5.), 100.), Some(0.));
    }

    #[test]
    fn a_zero_max_counts_as_one() {
        assert_eq!(ratio(Some(0.), 0.), Some(0.));
        assert_eq!(ratio(Some(0.5), 0.), Some(0.5));
        assert_eq!(ratio(Some(3.), 0.), Some(1.));
    }

    #[test]
    fn no_value_is_indeterminate() {
        assert_eq!(ratio(None, 100.), None);
        assert_eq!(ratio(None, 0.), None);
    }
}
