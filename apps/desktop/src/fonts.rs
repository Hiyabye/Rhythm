//! Interlude 1.3.1 (Inter's Latin, Pretendard's CJK; SIL OFL 1.1,
//! `assets/licenses/Interlude-OFL.txt`), bundled unmodified as five static
//! faces from the release's `Interlude-1.3.1-ttf.zip`: the text family in
//! four weights and the Display family (optical size 32) in Bold for the two
//! large title styles (#637). The design's in-between weights round up to a
//! loaded face.

use gpui_kit::{App, FontWeight};
use std::borrow::Cow;

/// The text family (optical size 14), for everything but the large titles.
pub(crate) const FAMILY: &str = "Interlude";

/// The Display family (optical size 32), loaded in Bold only: the page title
/// and the pane title (`theme::text::DISPLAY`, `PANE_TITLE`).
pub(crate) const DISPLAY_FAMILY: &str = "Interlude Display";

/// The code face uses a system monospace font on macOS and Windows.
pub(crate) const MONO: &str = if cfg!(windows) { "Consolas" } else { "Menlo" };

const FACES: [&[u8]; 5] = [
    include_bytes!("../assets/fonts/Interlude-Regular.ttf"),
    include_bytes!("../assets/fonts/Interlude-Medium.ttf"),
    include_bytes!("../assets/fonts/Interlude-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Interlude-Bold.ttf"),
    include_bytes!("../assets/fonts/InterludeDisplay-Bold.ttf"),
];

/// Registers the faces. Text falls back to the system font without them.
pub(crate) fn register(cx: &mut App) {
    let faces = FACES.iter().map(|face| Cow::Borrowed(*face)).collect();
    if let Err(error) = cx.text_system().add_fonts(faces) {
        eprintln!("Interlude 글꼴을 불러오지 못했습니다: {error:#}");
    }
}

/// The loaded face for a design weight: 400, 500, 600 and 700 exactly,
/// anything between rounds up (550 → 600, 650 and 750 → 700).
pub(crate) const fn weight(design: u16) -> FontWeight {
    FontWeight(match design {
        ..=400 => 400.,
        401..=500 => 500.,
        501..=600 => 600.,
        _ => 700.,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn design_weights_round_up_to_a_loaded_face() {
        let faces: Vec<f32> = [400, 500, 550, 600, 650, 700, 750]
            .map(|design| weight(design).0)
            .into();
        assert_eq!(faces, [400., 500., 600., 600., 700., 700., 700.]);
    }
}
