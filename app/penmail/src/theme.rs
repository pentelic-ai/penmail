//! The Penmail house style, from the Doop canvas tokens (`AuTr-Z_6FV`, `doop tokens pull`):
//! one grey scale, one link-blue accent, square corners, 1 pt hairlines, OpenMono for headings
//! and labels, Inter for body text, Geist Pixel for the wordmark only.

// The whole token set lives here, whether or not every screen uses every token yet.
#![allow(dead_code)]

use rune::color::hex;
use rune::{Color, Family, TextStyle};

pub fn c(code: &str) -> Color {
    hex(code).unwrap_or(Color::WHITE)
}

/// The dark theme (the canvas default).
#[derive(Clone, Copy, Debug)]
pub struct Ink {
    pub bg: Color,
    pub surface: Color,
    pub subtle: Color,
    pub hover: Color,
    pub border: Color,
    pub border_strong: Color,
    pub icon: Color,
    pub muted: Color,
    pub text: Color,
    pub emphasis: Color,
    pub ink: Color,
    pub on_ink: Color,
    pub accent: Color,
    pub accent_soft: Color,
    pub on_accent: Color,
    pub success: Color,
    pub warning: Color,
    pub danger: Color,
    pub scrim: Color,
    pub shadow: Color,
}

pub fn ink() -> Ink {
    Ink {
        bg: c("#0C0C0C"),
        surface: c("#161616"),
        subtle: c("#1A1A1A"),
        hover: c("#242424"),
        border: c("#2E2E2E"),
        border_strong: c("#4B4B4B"),
        icon: c("#6A6A6A"),
        muted: c("#8F8F8F"),
        text: c("#AEAEAE"),
        emphasis: c("#DBDBDB"),
        ink: c("#FAFAFA"),
        on_ink: c("#0C0C0C"),
        accent: c("#6B8FFF"),
        accent_soft: c("#6B8FFF").alpha(0.14),
        on_accent: c("#FFFFFF"),
        success: c("#4FB477"),
        warning: c("#E0A84A"),
        danger: c("#F2685C"),
        scrim: Color::BLACK.alpha(0.56),
        shadow: Color::BLACK.alpha(0.50),
    }
}

/// The eight account hues (`--acct-1..8`): only ever an 8 pt dot or a 2 pt rule.
pub fn account_hue(i: u8) -> Color {
    const HUES: [&str; 8] = ["#E5736A", "#D9A441", "#8DB654", "#4FB3A9", "#5AA7E0", "#9C86E8", "#D97BA8", "#8C96A3"];
    c(HUES[(i % 8) as usize])
}

const MONO_FEATURES: &str = "'calt' 0";

/// `--text-*` sizes.
pub mod size {
    pub const XS: f32 = 12.0;
    pub const SM: f32 = 13.0;
    pub const MD: f32 = 14.0;
    pub const BASE: f32 = 15.0;
    pub const LG: f32 = 17.0;
    pub const XL: f32 = 20.0;
    pub const XXL: f32 = 24.0;
    pub const XXXL: f32 = 32.0;
    pub const XL4: f32 = 44.0;
    pub const XL5: f32 = 64.0;
    pub const XL6: f32 = 88.0;
}

/// `--leading-*` line-height multipliers (brand-04).
pub mod leading {
    pub const TIGHT: f32 = 1.12;
    pub const SNUG: f32 = 1.3;
    pub const NORMAL: f32 = 1.5;
    pub const READ: f32 = 1.65;
}

/// `--tracking-*` letter-spacing multipliers in em (brand-04).
pub mod tracking {
    pub const TIGHT: f32 = -0.02;
    pub const LABEL: f32 = 0.06;
}

/// OpenMono at `size`, contextual alternates off as the canvas sets them.
pub const fn mono(size: f32) -> TextStyle {
    TextStyle::new(size, 400.0).mono().features(MONO_FEATURES)
}

/// Uppercase mono labels (eyebrows, field labels, titlebar titles): 12 pt, 0.06 em tracking.
pub const LABEL: TextStyle = TextStyle::new(size::XS, 400.0).mono().features(MONO_FEATURES).tracking(0.72);

/// Inter at `size` and `weight`.
pub const fn sans(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight)
}

/// The Geist Pixel wordmark face.
pub const fn pixel(size: f32) -> TextStyle {
    TextStyle::new(size, 400.0).family(Family::Named("Geist Pixel")).lh(size)
}

pub static FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/OpenMono-Regular.ttf"),
    include_bytes!("../assets/fonts/OpenMono-Medium.ttf"),
    include_bytes!("../assets/fonts/GeistPixel-Square.ttf"),
];
pub const FAMILIES: (&str, &str) = ("Inter", "OpenMono");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_tokens_and_type_scale_match_brand_spec() {
        let i = ink();
        assert_eq!(i.on_accent, c("#FFFFFF"));
        assert!((i.scrim.a - 0.56).abs() < 1e-4);
        assert!((i.shadow.a - 0.50).abs() < 1e-4);
        assert_eq!(size::LG, 17.0);
        assert_eq!(size::XL4, 44.0);
        assert_eq!(size::XL6, 88.0);
        assert_eq!(leading::TIGHT, 1.12);
        assert_eq!(leading::SNUG, 1.3);
        assert_eq!(leading::NORMAL, 1.5);
        assert_eq!(leading::READ, 1.65);
        assert_eq!(tracking::TIGHT, -0.02);
        assert_eq!(tracking::LABEL, 0.06);
    }
}
