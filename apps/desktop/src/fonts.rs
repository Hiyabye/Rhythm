//! Pretendard, bundled as four static faces (npm `pretendard` 1.3.9,
//! `dist/public/static/`; SIL OFL 1.1, `assets/licenses/Pretendard-OFL.txt`).
//! The Tauri app loads the variable font, which GPUI cannot pick weights
//! from, so the design's in-between weights round up to a loaded face.

use gpui_kit::{App, FontWeight};
use std::borrow::Cow;

pub(crate) const FAMILY: &str = "Pretendard";

/// The code face (`ui-monospace, SFMono-Regular, Consolas` in `app.css`): a
/// monospace font every macOS or Windows install has.
pub(crate) const MONO: &str = if cfg!(windows) { "Consolas" } else { "Menlo" };

const FACES: [&[u8]; 4] = [
    include_bytes!("../assets/fonts/Pretendard-Regular.otf"),
    include_bytes!("../assets/fonts/Pretendard-Medium.otf"),
    include_bytes!("../assets/fonts/Pretendard-SemiBold.otf"),
    include_bytes!("../assets/fonts/Pretendard-Bold.otf"),
];

/// Registers the faces. Text falls back to the system font without them.
pub(crate) fn register(cx: &mut App) {
    let faces = FACES.iter().map(|face| Cow::Borrowed(*face)).collect();
    if let Err(error) = cx.text_system().add_fonts(faces) {
        eprintln!("Pretendard 글꼴을 불러오지 못했습니다: {error:#}");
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
