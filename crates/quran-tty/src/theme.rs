//! Colours. The UI palette is fixed (it comes from the design mockups); the
//! page itself has two themes, cream and night, which map onto
//! [`quran_tty_core::Theme`] for the renderer.

use ratatui::style::Color;
use quran_tty_core::{Rgba, Theme};

const fn rgb(v: u32) -> Color {
    Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub const BG: Color = rgb(0x0D1117);
/// Status bar background.
pub const BG_DEEP: Color = rgb(0x0A0E13);
pub const BORDER: Color = rgb(0x263040);
pub const TEXT: Color = rgb(0xC9D1D9);
pub const BRIGHT: Color = rgb(0xE6EDF3);
pub const DIM: Color = rgb(0x8B95A3);
/// Row numbers in lists.
pub const DIMMER: Color = rgb(0x7D8794);
/// Secondary text (translations of unselected rows).
pub const SOFT: Color = rgb(0xAEB7C2);
pub const ACCENT: Color = rgb(0xE0B866);
pub const TEAL: Color = rgb(0x6CC5B0);
pub const SEL_BG: Color = rgb(0x1A222D);
/// Thin rules between list rows.
pub const ROW_RULE: Color = rgb(0x1A222D);
/// Popups and the selected study row.
pub const POP_BG: Color = rgb(0x131A22);
pub const POP_BORDER: Color = rgb(0x344155);
pub const POP_SEL: Color = rgb(0x1F2833);
pub const POP_FOOT: Color = rgb(0x0F151C);
pub const CHIP_SEARCH: Color = rgb(0xD7A6F0);
pub const CHIP_DOCTOR: Color = rgb(0x8B95A3);
pub const CHIP_LISTEN: Color = rgb(0x9DB4FF);
pub const CHIP_RECITE: Color = rgb(0x8FD694);
pub const CHIP_TAFSIR: Color = rgb(0xE8C27A);
pub const ERROR: Color = rgb(0xF08A8A);
/// Arabic drawn straight onto the dark background (study view).
pub const INK_ON_DARK: Rgba = Rgba::rgb(0xED, 0xE6, 0xD3);
pub const INK_ON_DARK_SEL: Rgba = Rgba::rgb(0xF5, 0xEF, 0xDF);

/// The colour of the mushaf page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum PageTheme {
    #[default]
    Cream,
    Night,
}

impl PageTheme {
    pub fn name(self) -> &'static str {
        match self {
            PageTheme::Cream => "cream",
            PageTheme::Night => "night",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "cream" | "day" | "light" => Some(PageTheme::Cream),
            "night" | "dark" => Some(PageTheme::Night),
            _ => None,
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            PageTheme::Cream => PageTheme::Night,
            PageTheme::Night => PageTheme::Cream,
        }
    }

    /// Colours handed to the page renderer.
    pub fn core(self) -> Theme {
        match self {
            PageTheme::Cream => Theme::CREAM,
            PageTheme::Night => Theme::NIGHT,
        }
    }

    /// The paper colour as a terminal colour (text fallback, padding).
    pub fn paper(self) -> Color {
        let Rgba(r, g, b, _) = self.core().paper;
        Color::Rgb(r, g, b)
    }

    pub fn ink(self) -> Color {
        let Rgba(r, g, b, _) = self.core().ink;
        Color::Rgb(r, g, b)
    }

    pub fn marker(self) -> Color {
        let Rgba(r, g, b, _) = self.core().marker;
        Color::Rgb(r, g, b)
    }

    /// The highlight colour already blended onto the paper.
    pub fn highlight_on_paper(self) -> Color {
        let t = self.core();
        let Rgba(r, g, b, _) = blend(t.highlight, t.paper);
        Color::Rgb(r, g, b)
    }
}

/// Ink-only theme for Arabic drawn on the dark UI background.
pub fn on_dark(selected: bool) -> Theme {
    Theme {
        paper: Rgba::TRANSPARENT,
        ink: if selected { INK_ON_DARK_SEL } else { INK_ON_DARK },
        marker: Rgba::rgb(0xB8, 0x9A, 0x5E),
        highlight: Rgba(0xE0, 0xB8, 0x66, 0x4D),
    }
}

/// `top` over an opaque `under`, straight alpha.
pub fn blend(top: Rgba, under: Rgba) -> Rgba {
    let a = top.3 as u32;
    let mix = |t: u8, u: u8| ((t as u32 * a + u as u32 * (255 - a) + 127) / 255) as u8;
    Rgba(mix(top.0, under.0), mix(top.1, under.1), mix(top.2, under.2), 255)
}

/// Bytes that identify a theme, for cache keys (`Theme` is not `Hash`).
pub fn theme_key(t: &Theme) -> [u8; 16] {
    let mut k = [0u8; 16];
    for (i, c) in [t.paper, t.ink, t.marker, t.highlight].iter().enumerate() {
        k[i * 4..i * 4 + 4].copy_from_slice(&[c.0, c.1, c.2, c.3]);
    }
    k
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_names_round_trip() {
        for t in [PageTheme::Cream, PageTheme::Night] {
            assert_eq!(PageTheme::parse(t.name()), Some(t));
            assert_eq!(t.toggled().toggled(), t);
        }
        assert_eq!(PageTheme::parse("sepia"), None);
    }

    #[test]
    fn blend_ends() {
        let under = Rgba::rgb(10, 20, 30);
        assert_eq!(blend(Rgba(200, 100, 50, 0), under), under);
        assert_eq!(blend(Rgba(200, 100, 50, 255), under), Rgba::rgb(200, 100, 50));
    }

    #[test]
    fn theme_keys_differ() {
        assert_ne!(theme_key(&Theme::CREAM), theme_key(&Theme::NIGHT));
    }
}
