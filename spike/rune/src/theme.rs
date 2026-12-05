//! Penmail house style, roughly: dark monochrome greys, one link-blue accent, square corners,
//! 1px hairlines, a monospace face for headings and Inter for body text.

use rune::color::hex;
use rune::{Color, TextStyle};
use rune_kit::{Kit, PaletteSeed};

pub fn c(code: &str) -> Color {
    hex(code).unwrap_or(Color::WHITE)
}

pub struct Ink {
    pub window: Color,
    pub pane: Color,
    pub raised: Color,
    pub selected: Color,
    pub hairline: Color,
    pub text: Color,
    pub muted: Color,
    pub faint: Color,
    pub accent: Color,
}

pub fn ink() -> Ink {
    Ink {
        window: c("#0c0c0c"),
        pane: c("#121212"),
        raised: c("#1a1a1a"),
        selected: c("#1f2329"),
        hairline: c("#262626"),
        text: c("#e8e8e8"),
        muted: c("#9a9a9a"),
        faint: c("#5e5e5e"),
        accent: c("#4c8dff"),
    }
}

/// Monospace headings (OpenMono), Inter for body.
pub const HEAD: TextStyle = TextStyle::new(11.0, 500.0).mono();
pub const HEAD_LG: TextStyle = TextStyle::new(14.0, 500.0).mono();
pub const MONO_SM: TextStyle = TextStyle::new(11.0, 400.0).mono();
pub const BODY: TextStyle = TextStyle::new(13.0, 400.0);
pub const BODY_MED: TextStyle = TextStyle::new(13.0, 600.0);
pub const SMALL: TextStyle = TextStyle::new(12.0, 400.0);

/// rune-kit tokens derived from the same palette, with every radius flattened to square.
pub fn kit() -> Kit {
    let i = ink();
    let mut k = Kit::from_palette(PaletteSeed { bg: i.pane, fg: i.text, accent: i.accent });
    k.radius = rune_kit::Radius { xs: 0.0, sm: 0.0, md: 0.0, lg: 0.0, xl: 0.0 };
    k
}

pub static FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/OpenMono-Regular.ttf"),
    include_bytes!("../assets/fonts/OpenMono-Medium.ttf"),
];
pub const FAMILIES: (&str, &str) = ("Inter", "OpenMono");
