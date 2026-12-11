//! The design tokens of `docs/DESIGN.md` (its frontmatter is the normative
//! list) in one place, and the light/dark choice from the `theme` setting and
//! the OS appearance. A test checks the colors against
//! `.impeccable/design.json`; typography, radii and spacing are copied by
//! hand, so change them here together with `DESIGN.md`.

use crate::fonts;
// Not a glob: `gpui_kit::*` would replace the tests' `#[test]` with GPUI's.
use gpui_kit::{
    component::{ActiveTheme as _, Theme, ThemeMode},
    App, Global, Rgba, WindowAppearance,
};

/// The color tokens. `hover` is translucent, laid over whatever is below.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Palette {
    pub bg: Rgba,
    pub sidebar: Rgba,
    pub surface: Rgba,
    pub pane: Rgba,
    pub field: Rgba,
    pub text: Rgba,
    pub text_2: Rgba,
    pub secondary: Rgba,
    pub muted: Rgba,
    pub line: Rgba,
    pub line_strong: Rgba,
    pub hover: Rgba,
    pub accent: Rgba,
    pub accent_fill: Rgba,
    pub accent_text: Rgba,
    pub soft: Rgba,
    pub danger: Rgba,
    pub family_main: Rgba,
    pub family_computing: Rgba,
    pub family_engineering: Rgba,
    pub family_other: Rgba,
}

impl Palette {
    /// The board family's swatch color.
    pub(crate) fn family_color(&self, family: &str) -> Rgba {
        match family {
            "main" => self.family_main,
            "computing" => self.family_computing,
            "engineering" => self.family_engineering,
            _ => self.family_other,
        }
    }
}

const fn hex(value: u32) -> Rgba {
    translucent(value, 1.)
}

const fn translucent(value: u32, a: f32) -> Rgba {
    Rgba {
        r: ((value >> 16) & 0xff) as f32 / 255.,
        g: ((value >> 8) & 0xff) as f32 / 255.,
        b: (value & 0xff) as f32 / 255.,
        a,
    }
}

pub(crate) const LIGHT: Palette = Palette {
    bg: hex(0xffffff),
    sidebar: hex(0xf0f0f2),
    surface: hex(0xffffff),
    pane: hex(0xfafafb),
    field: hex(0xffffff),
    text: hex(0x1d1d1f),
    text_2: hex(0x3a3a3e),
    secondary: hex(0x5c5c61),
    muted: hex(0x68686d),
    line: hex(0xe4e4e7),
    line_strong: hex(0xcfcfd4),
    hover: translucent(0x000000, 0.045),
    accent: hex(0x0a62d0),
    accent_fill: hex(0x0a62d0),
    accent_text: hex(0xffffff),
    soft: hex(0xe3edfb),
    danger: hex(0xc0281c),
    family_main: hex(0xd0344a),
    family_computing: hex(0xd9730d),
    family_engineering: hex(0x1c9a5f),
    family_other: hex(0x8e8e93),
};

pub(crate) const DARK: Palette = Palette {
    bg: hex(0x1e1e20),
    sidebar: hex(0x29292c),
    surface: hex(0x232326),
    pane: hex(0x212124),
    field: hex(0x2a2a2d),
    text: hex(0xf2f2f5),
    text_2: hex(0xd6d6db),
    secondary: hex(0xafafb5),
    muted: hex(0x9c9ca3),
    line: hex(0x36363a),
    line_strong: hex(0x4a4a4f),
    hover: translucent(0xffffff, 0.06),
    accent: hex(0x6aa6ff),
    accent_fill: hex(0x2368d4),
    accent_text: hex(0xffffff),
    soft: hex(0x233753),
    danger: hex(0xff7c70),
    family_main: hex(0xff6b7d),
    family_computing: hex(0xffa24d),
    family_engineering: hex(0x3fcf8a),
    family_other: hex(0x98989f),
};

/// `DESIGN.md` specifies this navy for open first-level board categories
/// in both themes.
pub(crate) const CATEGORY_NAVY: Rgba = hex(0x001433);

/// `color-mix(in srgb, a weight, b)` for opaque colors: each sRGB channel
/// is `a` at `weight` (0–1) and `b` at the rest.
pub(crate) fn mix(a: Rgba, b: Rgba, weight: f32) -> Rgba {
    let channel = |a: f32, b: f32| a * weight + b * (1. - weight);
    Rgba {
        r: channel(a.r, b.r),
        g: channel(a.g, b.g),
        b: channel(a.b, b.b),
        a: channel(a.a, b.a),
    }
}

/// Text styles (`typography`). Letter spacing (display, pane title) is not
/// applied yet.
pub(crate) mod text {
    use crate::fonts;
    use gpui_kit::{px, relative, FontFeatures, FontWeight, Pixels, Styled};
    use std::sync::{Arc, LazyLock};

    static FEATURES: LazyLock<FontFeatures> = LazyLock::new(|| {
        FontFeatures(Arc::new(vec![
            ("tnum".into(), 1),
            ("calt".into(), 0),
            ("clig".into(), 0),
        ]))
    });

    /// The app's OpenType features: tabular numerals (`tnum`, the Tabular
    /// Count Rule) and none of Pretendard's contextual alternates and
    /// ligatures (`calt`, `clig`), which draw an `x` between digits as `×`
    /// (an error code 0x80070001 read 0×80070001, #616) and `->` as an arrow,
    /// so text shows the characters it holds. Each window's root sets them,
    /// so all text inherits them; text outside those roots (the seat map's
    /// own `Font`, the confirmation dialog) sets them again.
    pub(crate) fn features() -> FontFeatures {
        FEATURES.clone()
    }

    #[derive(Clone, Copy, Debug)]
    pub(crate) struct Type {
        pub size: Pixels,
        pub weight: FontWeight,
        /// A multiple of the size; 1.5 where the design inherits the body's.
        pub line_height: f32,
    }

    impl Type {
        const fn new(size: f32, weight: u16, line_height: f32) -> Self {
            Self {
                size: px(size),
                weight: fonts::weight(weight),
                line_height,
            }
        }

        pub(crate) fn apply<E: Styled>(self, element: E) -> E {
            element
                .text_size(self.size)
                .font_weight(self.weight)
                .line_height(relative(self.line_height))
        }
    }

    pub(crate) const DISPLAY: Type = Type::new(26., 700, 1.25);
    pub(crate) const HEADLINE: Type = Type::new(15., 650, 1.5);
    pub(crate) const TITLE: Type = Type::new(14., 500, 1.45);
    pub(crate) const BODY: Type = Type::new(13., 400, 1.5);
    pub(crate) const META: Type = Type::new(12., 400, 1.5);
    pub(crate) const LABEL: Type = Type::new(11., 600, 1.5);
    pub(crate) const PANE_TITLE: Type = Type::new(20., 700, 1.3);
}

/// Corner radii (`rounded`).
pub(crate) mod radius {
    use gpui_kit::{px, Pixels};

    pub(crate) const BAR: Pixels = px(2.);
    pub(crate) const ROW: Pixels = px(6.);
    pub(crate) const PANEL: Pixels = px(8.);
    pub(crate) const CARD: Pixels = px(10.);
    pub(crate) const PILL: Pixels = px(13.);
}

/// Fixed widths and gaps (`spacing`). The week pane's `clamp()` width comes
/// with the week pane.
pub(crate) mod spacing {
    use gpui_kit::{px, Pixels};

    pub(crate) const COMPACT_WIDTH: Pixels = px(1100.);
    pub(crate) const NARROW_WIDTH: Pixels = px(800.);
    pub(crate) const SIDEBAR: Pixels = px(232.);
    pub(crate) const SIDEBAR_COMPACT: Pixels = px(200.);
    pub(crate) const SIDEBAR_ICON: Pixels = px(60.);
    pub(crate) const CONTENT_X: Pixels = px(32.);
    pub(crate) const CONTENT_X_COMPACT: Pixels = px(26.);
    pub(crate) const CONTENT_X_NARROW: Pixels = px(20.);
    pub(crate) const BLOCK_GAP: Pixels = px(28.);
    pub(crate) const SETTINGS_NAV: Pixels = px(176.);
    pub(crate) const SETTINGS_NAV_COMPACT: Pixels = px(150.);
    pub(crate) const SETTINGS_PANE: Pixels = px(680.);
}

/// The palette of the current mode.
pub(crate) fn palette(cx: &App) -> &'static Palette {
    if cx.theme().is_dark() {
        &DARK
    } else {
        &LIGHT
    }
}

/// The saved `theme` setting: `light`, `dark` or `system`.
struct Setting(String);

impl Global for Setting {}

/// Applies a `theme` setting, at startup and when it is saved.
pub(crate) fn set(setting: String, cx: &mut App) {
    cx.set_global(Setting(setting));
    refresh(cx);
}

/// Applies the saved setting again, after the OS appearance changed.
pub(crate) fn refresh(cx: &mut App) {
    let forced = match cx.try_global::<Setting>().map(|setting| setting.0.as_str()) {
        Some("light") => Some(WindowAppearance::Light),
        Some("dark") => Some(WindowAppearance::Dark),
        _ => None,
    };
    // The window chrome (title bar) follows it on macOS; elsewhere a no-op.
    cx.set_window_appearance(forced);
    let dark = matches!(
        forced.unwrap_or_else(|| cx.window_appearance()),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    let palette = if dark { &DARK } else { &LIGHT };
    // Loads gpui-component's own theme for the mode; the colors its controls
    // read are then replaced with ours.
    Theme::change(
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    Theme::update(cx, |theme| {
        theme.font_family = fonts::FAMILY.into();
        theme.font_size = text::BODY.size;
        theme.radius = radius::ROW;
        theme.radius_lg = radius::CARD;
        theme.background = palette.bg.into();
        theme.foreground = palette.text.into();
        theme.border = palette.line.into();
        theme.input = palette.line_strong.into();
        theme.muted_foreground = palette.muted.into();
        theme.danger = palette.danger.into();
        theme.primary = palette.accent_fill.into();
        theme.primary_foreground = palette.accent_text.into();
        theme.secondary = palette.surface.into();
        theme.secondary_foreground = palette.text.into();
        theme.secondary_hover = palette.hover.into();
        // The switch: a `line` track and an `accent-text` knob, on or off.
        theme.switch = palette.line.into();
        theme.switch_thumb = palette.accent_text.into();
        theme.ring = palette.accent.into();
        theme.link = palette.accent.into();
        theme.selection = palette.soft.into();
        theme.popover = palette.surface.into();
        theme.popover_foreground = palette.text.into();
        theme.sidebar = palette.sidebar.into();
        theme.sidebar_foreground = palette.text.into();
        theme.sidebar_border = palette.line.into();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    fn tokens(palette: &Palette) -> BTreeMap<&'static str, Rgba> {
        BTreeMap::from([
            ("bg", palette.bg),
            ("sidebar", palette.sidebar),
            ("surface", palette.surface),
            ("pane", palette.pane),
            ("field", palette.field),
            ("text", palette.text),
            ("text-2", palette.text_2),
            ("secondary", palette.secondary),
            ("muted", palette.muted),
            ("line", palette.line),
            ("line-strong", palette.line_strong),
            ("hover", palette.hover),
            ("accent", palette.accent),
            ("accent-fill", palette.accent_fill),
            ("accent-text", palette.accent_text),
            ("soft", palette.soft),
            ("danger", palette.danger),
            ("family-main", palette.family_main),
            ("family-computing", palette.family_computing),
            ("family-engineering", palette.family_engineering),
            ("family-other", palette.family_other),
        ])
    }

    /// A CSS color as the sidecar writes it: `#rrggbb` or `rgb(r g b / a)`,
    /// as 8-bit channels and the alpha.
    fn css(value: &str) -> ([u8; 3], f32) {
        if let Some(hex) = value.strip_prefix('#') {
            assert_eq!(hex.len(), 6, "{value}");
            let channel = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).unwrap();
            return ([channel(0), channel(2), channel(4)], 1.);
        }
        let inner = value
            .strip_prefix("rgb(")
            .and_then(|rest| rest.strip_suffix(')'))
            .unwrap_or_else(|| panic!("unsupported color {value}"));
        let (rgb, alpha) = inner.split_once('/').unwrap_or((inner, "1"));
        let channels: Vec<u8> = rgb
            .split_whitespace()
            .map(|channel| channel.parse().unwrap())
            .collect();
        (channels.try_into().unwrap(), alpha.trim().parse().unwrap())
    }

    fn channels(color: Rgba) -> ([u8; 3], f32) {
        let byte = |channel: f32| (channel * 255.).round() as u8;
        ([byte(color.r), byte(color.g), byte(color.b)], color.a)
    }

    #[test]
    fn text_shows_the_characters_it_holds() {
        // Pretendard's `calt` and `clig` turn 0x80070001 into 0×80070001 (#616).
        let features = text::features();
        let set: BTreeMap<&str, u32> = features
            .tag_value_list()
            .iter()
            .map(|(tag, value)| (tag.as_str(), *value))
            .collect();
        assert_eq!(set, BTreeMap::from([("calt", 0), ("clig", 0), ("tnum", 1)]));
    }

    #[test]
    fn mix_weighs_each_channel_as_color_mix_does() {
        // #0a62d0 at 55% over #001433: 10·.55 + 0·.45 = 5.5 → 6, and so on.
        let (rgb, alpha) = channels(mix(LIGHT.accent_fill, CATEGORY_NAVY, 0.55));
        assert_eq!(rgb, [6, 63, 137]);
        assert_eq!(alpha, 1.);
        assert_eq!(
            channels(mix(LIGHT.accent, LIGHT.surface, 1.)).0,
            [10, 98, 208]
        );
        assert_eq!(
            channels(mix(LIGHT.accent, LIGHT.surface, 0.)).0,
            [255, 255, 255]
        );
    }

    #[test]
    fn colors_match_the_design_sidecar() {
        let sidecar: serde_json::Value =
            serde_json::from_str(include_str!("../../../.impeccable/design.json")).unwrap();
        let meta = sidecar["extensions"]["colorMeta"].as_object().unwrap();
        let value = |name: &str| meta[name]["canonical"].as_str().unwrap();
        // Every sidecar color is here, each with a dark value.
        let names: BTreeSet<&str> = meta
            .keys()
            .map(String::as_str)
            .filter(|name| !name.ends_with("-dark"))
            .collect();
        assert_eq!(names, tokens(&LIGHT).into_keys().collect());
        for (mode, palette, suffix) in [("light", &LIGHT, ""), ("dark", &DARK, "-dark")] {
            for (name, color) in tokens(palette) {
                let expected = css(value(&format!("{name}{suffix}")));
                let (rgb, alpha) = channels(color);
                assert_eq!(rgb, expected.0, "{mode} {name}");
                assert!((alpha - expected.1).abs() < 1e-6, "{mode} {name} alpha");
            }
        }
    }
}
