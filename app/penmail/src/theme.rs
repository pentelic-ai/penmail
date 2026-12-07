//! The Penmail house style, from the Doop canvas tokens (`AuTr-Z_6FV`, `doop tokens pull`):
//! one grey scale across dark and light themes, one link-blue accent, square corners, 1 pt
//! hairlines, OpenMono for headings and labels, Inter for body text, Newsreader for reading mode,
//! Geist Pixel for the wordmark only.

// The whole token set lives here, whether or not every screen uses every token yet.
#![allow(dead_code)]

use rune::color::hex;
use rune::{Color, ColorScheme, Family, TextStyle};

pub fn c(code: &str) -> Color {
    hex(code).unwrap_or(Color::WHITE)
}

/// Mixes `a` toward `b` by `t` in sRGB (matching CSS `color-mix(in srgb, ...)`), rather than
/// `Color::mix`'s linear-light interpolation which over-brightens dark-mode tints and washes out
/// light-mode tints.
pub fn srgb_mix(a: Color, b: Color, t: f32) -> Color {
    fn to_srgb(v: f32) -> f32 {
        let x = v.clamp(0.0, 1.0);
        if x <= 0.003_130_8 { x * 12.92 } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 }
    }
    fn to_linear(v: f32) -> f32 {
        let x = v.clamp(0.0, 1.0);
        if x <= 0.040_45 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
    }
    let mix = |x: f32, y: f32| to_linear(to_srgb(x) + (to_srgb(y) - to_srgb(x)) * t);
    Color { r: mix(a.r, b.r), g: mix(a.g, b.g), b: mix(a.b, b.b), a: a.a + (b.a - a.a) * t }
}

/// The user's appearance preference (Settings > Appearance, device pref `pref.appearance`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Appearance {
    /// Follow macOS system appearance (and Rune's `--theme` flag in headless/dev runs).
    #[default]
    System,
    Dark,
    Light,
}

impl Appearance {
    pub const ALL: [Self; 3] = [Self::Dark, Self::Light, Self::System];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "system" => Some(Self::System),
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            _ => None,
        }
    }

    /// Resolves whether the UI should render dark given `system_dark` from macOS / Rune.
    pub const fn is_dark(self, system_dark: bool) -> bool {
        match self {
            Self::System => system_dark,
            Self::Dark => true,
            Self::Light => false,
        }
    }

    /// Picks the matching palette for `system_dark`.
    pub fn ink(self, system_dark: bool) -> Ink {
        Ink::for_dark(self.is_dark(system_dark))
    }

    /// Maps to Rune's native window/app [`ColorScheme`].
    pub const fn color_scheme(self) -> ColorScheme {
        match self {
            Self::System => ColorScheme::System,
            Self::Dark => ColorScheme::Dark,
            Self::Light => ColorScheme::Light,
        }
    }
}

/// Optional CLI override via `--appearance light|dark|system` (in addition to Rune's `--theme`).
pub fn cli_appearance() -> Option<Appearance> {
    parse_appearance_args(std::env::args())
}

fn parse_appearance_args<I, S>(args: I) -> Option<Appearance>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        let a = arg.as_ref();
        if a == "--appearance" {
            return it.next().and_then(|v| Appearance::parse(v.as_ref()));
        }
        if let Some(v) = a.strip_prefix("--appearance=") {
            return Appearance::parse(v);
        }
    }
    None
}

/// The resolved colour palette (brand-03: dark and light 11-step neutral scales + accent/semantics).
#[derive(Clone, Copy, Debug, PartialEq)]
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

impl Ink {
    /// The dark theme (brand-03 default: `#0C0C0C` to `#FAFAFA`).
    pub fn dark() -> Self {
        Self {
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

    /// The light theme (brand-03 `data-doop-theme="light"`: `#FBFBFB` to `#161616`).
    pub fn light() -> Self {
        Self {
            bg: c("#FBFBFB"),
            surface: c("#FFFFFF"),
            subtle: c("#F5F5F5"),
            hover: c("#EEEEEE"),
            border: c("#E0E0E0"),
            border_strong: c("#D2D2D2"),
            icon: c("#888888"),
            muted: c("#6B6B6B"),
            text: c("#5C5C5C"),
            emphasis: c("#3A3A3A"),
            ink: c("#161616"),
            on_ink: c("#FBFBFB"),
            accent: c("#3B5CF6"),
            accent_soft: c("#3B5CF6").alpha(0.08),
            on_accent: c("#FFFFFF"),
            success: c("#1B7A43"),
            warning: c("#9A6200"),
            danger: c("#D0372A"),
            scrim: c("#0C0C0C").alpha(0.24),
            shadow: Color::BLACK.alpha(0.10),
        }
    }

    /// Selects the dark or light palette.
    pub fn for_dark(dark: bool) -> Self {
        if dark { Self::dark() } else { Self::light() }
    }

    /// Applies macOS Increase Contrast (`NSWorkspace.accessibilityDisplayShouldIncreaseContrast`,
    /// surfaced via Rune's `Cx::system_increased_contrast`): borders promote to `border_strong`,
    /// muted text promotes to `text`, and quiet icons promote to `muted`.
    pub fn with_increased_contrast(self, increased: bool) -> Self {
        if !increased {
            return self;
        }
        Self { border: self.border_strong, icon: self.muted, muted: self.text, ..self }
    }

    /// Resolves dark/light theme plus system Increase Contrast.
    pub fn resolve(dark: bool, increased_contrast: bool) -> Self {
        Self::for_dark(dark).with_increased_contrast(increased_contrast)
    }

    /// Whether this palette is the dark theme.
    pub fn is_dark(&self) -> bool {
        self.bg.r < 0.5
    }
}

/// Whether Increase Contrast is active from the OS or the headless test override
/// (`PENMAIL_INCREASE_CONTRAST=1`, in addition to Rune's `RUNE_INCREASE_CONTRAST=1`).
pub fn effective_increased_contrast(system_increased: bool) -> bool {
    system_increased || std::env::var_os("PENMAIL_INCREASE_CONTRAST").is_some_and(|v| v != "0" && !v.is_empty())
}

/// The default (dark) palette. Prefer [`Ink::for_dark`] or [`Appearance::ink`] in views.
pub fn ink() -> Ink {
    Ink::dark()
}

/// The light scale (`data-doop-theme="light"`, brand-03), used for white-paper HTML email
/// canvases (`reading-06`) and PDF page previews (`reading-09`) inside dark chrome.
pub fn paper_ink() -> Ink {
    Ink { shadow: Color::BLACK.alpha(0.18), ..Ink::light() }
}

/// The eight account hues (`--acct-1..8`): only ever an 8 pt dot or a 2 pt rule.
pub fn account_hue(i: u8) -> Color {
    const HUES: [&str; 8] = ["#E5736A", "#D9A441", "#8DB654", "#4FB3A9", "#5AA7E0", "#9C86E8", "#D97BA8", "#8C96A3"];
    c(HUES[(i % 8) as usize])
}

const MONO_FEATURES: &str = "'calt' 0";

/// The bundled reading-mode serif family name (`--font-read`, brand-04).
pub const READ_FAMILY: &str = "Newsreader";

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

/// Newsreader 16pt at `size`, for reading mode and editorial prose (`--font-read`, brand-04).
pub const fn read(size: f32) -> TextStyle {
    TextStyle::new(size, 400.0).family(Family::Named(READ_FAMILY))
}

/// Newsreader 16pt italic at `size` (`--font-read`, brand-04).
pub const fn read_italic(size: f32) -> TextStyle {
    TextStyle::new(size, 400.0).family(Family::Named(READ_FAMILY)).italic()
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
    include_bytes!("../assets/fonts/Newsreader-Regular.ttf"),
    include_bytes!("../assets/fonts/Newsreader-Italic.ttf"),
    include_bytes!("../assets/fonts/GeistPixel-Square.ttf"),
];
pub const FAMILIES: (&str, &str) = ("Inter", "OpenMono");

/// Registers every bundled app font into Rune's process-wide font registry once before any test
/// `Runtime` is constructed, so parallel tests never observe mid-run font arrivals that trigger
/// unrequested relayouts and layout animations.
#[cfg(test)]
pub(crate) fn ensure_test_fonts() -> &'static [String] {
    static FAMILIES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    FAMILIES.get_or_init(|| {
        let mut families = Vec::new();
        for bytes in FONTS {
            families.extend(rune::text::add_font(*bytes));
        }
        // Apply the arrived faces to Rune's shared default collection inside the OnceLock so
        // concurrent test runtimes start already caught up on `full_faces::COUNT`.
        let _ = rune::text::TextSystem::default();
        families
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_tokens_and_type_scale_match_brand_spec() {
        let i = Ink::dark();
        assert!(i.is_dark());
        assert_eq!(i, ink());
        assert_eq!(i.bg, c("#0C0C0C"));
        assert_eq!(i.surface, c("#161616"));
        assert_eq!(i.subtle, c("#1A1A1A"));
        assert_eq!(i.hover, c("#242424"));
        assert_eq!(i.border, c("#2E2E2E"));
        assert_eq!(i.border_strong, c("#4B4B4B"));
        assert_eq!(i.icon, c("#6A6A6A"));
        assert_eq!(i.muted, c("#8F8F8F"));
        assert_eq!(i.text, c("#AEAEAE"));
        assert_eq!(i.emphasis, c("#DBDBDB"));
        assert_eq!(i.ink, c("#FAFAFA"));
        assert_eq!(i.on_ink, c("#0C0C0C"));
        assert_eq!(i.accent, c("#6B8FFF"));
        assert!((i.accent_soft.a - 0.14).abs() < 1e-4);
        assert_eq!(i.on_accent, c("#FFFFFF"));
        assert_eq!(i.success, c("#4FB477"));
        assert_eq!(i.warning, c("#E0A84A"));
        assert_eq!(i.danger, c("#F2685C"));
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
        assert_eq!(FONTS.len(), 8);
        assert_eq!(read(size::LG).size, 17.0);
        assert_eq!(read_italic(size::LG).size, 17.0);
    }

    #[test]
    fn light_tokens_match_brand_03_spec() {
        let i = Ink::light();
        assert!(!i.is_dark());
        assert_eq!(Ink::for_dark(false), i);
        assert_eq!(Ink::for_dark(true), Ink::dark());
        assert_eq!(i.bg, c("#FBFBFB"));
        assert_eq!(i.surface, c("#FFFFFF"));
        assert_eq!(i.subtle, c("#F5F5F5"));
        assert_eq!(i.hover, c("#EEEEEE"));
        assert_eq!(i.border, c("#E0E0E0"));
        assert_eq!(i.border_strong, c("#D2D2D2"));
        assert_eq!(i.icon, c("#888888"));
        assert_eq!(i.muted, c("#6B6B6B"));
        assert_eq!(i.text, c("#5C5C5C"));
        assert_eq!(i.emphasis, c("#3A3A3A"));
        assert_eq!(i.ink, c("#161616"));
        assert_eq!(i.on_ink, c("#FBFBFB"));
        assert_eq!(i.accent, c("#3B5CF6"));
        assert_eq!(i.accent_soft, c("#3B5CF6").alpha(0.08));
        assert_eq!(i.on_accent, c("#FFFFFF"));
        assert_eq!(i.success, c("#1B7A43"));
        assert_eq!(i.warning, c("#9A6200"));
        assert_eq!(i.danger, c("#D0372A"));
        assert_eq!(i.scrim, c("#0C0C0C").alpha(0.24));
        assert_eq!(i.shadow, Color::BLACK.alpha(0.10));
    }

    #[test]
    fn appearance_pref_resolves_and_parses() {
        assert_eq!(Appearance::default(), Appearance::System);
        assert!(Appearance::System.is_dark(true));
        assert!(!Appearance::System.is_dark(false));
        assert!(Appearance::Dark.is_dark(false));
        assert!(!Appearance::Light.is_dark(true));
        assert_eq!(Appearance::Dark.color_scheme(), ColorScheme::Dark);
        assert_eq!(Appearance::Light.color_scheme(), ColorScheme::Light);
        assert_eq!(Appearance::System.color_scheme(), ColorScheme::System);
        for a in Appearance::ALL {
            assert_eq!(Appearance::parse(a.as_str()), Some(a));
        }
        assert_eq!(Appearance::parse("LIGHT"), Some(Appearance::Light));
        assert_eq!(Appearance::parse("invalid"), None);
        assert_eq!(parse_appearance_args(["penmail", "--scene", "inbox", "--appearance", "light"]), Some(Appearance::Light));
        assert_eq!(parse_appearance_args(["penmail", "--appearance=dark"]), Some(Appearance::Dark));
        assert_eq!(parse_appearance_args(["penmail", "--scene", "inbox"]), None);
    }

    fn contrast_ratio(a: Color, b: Color) -> f32 {
        // Rune `Color` components are already in linear light.
        let lum = |c: Color| 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
        let (hi, lo) = {
            let (la, lb) = (lum(a), lum(b));
            if la >= lb { (la, lb) } else { (lb, la) }
        };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn every_text_token_meets_wcag_aa_on_all_surfaces() {
        for (name, palette) in [
            ("dark", Ink::dark()),
            ("light", Ink::light()),
            ("dark-hc", Ink::dark().with_increased_contrast(true)),
            ("light-hc", Ink::light().with_increased_contrast(true)),
        ] {
            let surfaces = [("bg", palette.bg), ("surface", palette.surface), ("subtle", palette.subtle)];
            let text_colors = [
                ("muted", palette.muted),
                ("text", palette.text),
                ("emphasis", palette.emphasis),
                ("ink", palette.ink),
                ("accent", palette.accent),
                ("success", palette.success),
                ("warning", palette.warning),
                ("danger", palette.danger),
            ];
            for (fg_name, fg) in text_colors {
                for (bg_name, bg) in surfaces {
                    let ratio = contrast_ratio(fg, bg);
                    assert!(ratio >= 4.5, "{name}: text token `{fg_name}` on `{bg_name}` has contrast {ratio:.2}:1 (< 4.5:1)");
                }
            }
            let on_ink_ratio = contrast_ratio(palette.on_ink, palette.ink);
            assert!(on_ink_ratio >= 4.5, "{name}: on_ink on ink has contrast {on_ink_ratio:.2}:1 (< 4.5:1)");
        }
    }

    #[test]
    fn increased_contrast_promotes_borders_and_muted_text() {
        for base in [Ink::dark(), Ink::light()] {
            let hc = base.with_increased_contrast(true);
            assert_eq!(hc.border, base.border_strong);
            assert_eq!(hc.muted, base.text);
            assert_eq!(hc.is_dark(), base.is_dark());
            assert_eq!(base.with_increased_contrast(false), base);
        }
    }
}
