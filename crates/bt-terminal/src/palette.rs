//! Terminal color palettes aligned with OxideTerm's "Quiet Precision Instrument" polarity rules.

use alacritty_terminal::vte::ansi::{Color as AnsiColor, NamedColor};
use gpui_kit::{Hsla, rgb};

#[derive(Debug, Clone)]
pub struct TerminalPalette {
    pub name: &'static str,
    pub background: Hsla,
    pub foreground: Hsla,
    pub cursor: Hsla,
    pub selection_bg: Hsla,
    pub ansi: [u32; 16],
}

impl TerminalPalette {
    pub fn oxide_dark() -> Self {
        Self {
            name: "Oxide Dark",
            background: rgb(0x111317).into(),
            foreground: rgb(0xe4e7ec).into(),
            cursor: rgb(0x3b82f6).into(),
            selection_bg: gpui_kit::rgba(0x3b82f655).into(),
            ansi: [
                0x1b1f27, // Black
                0xf87171, // Red
                0x4ade80, // Green
                0xfbbf24, // Yellow
                0x60a5fa, // Blue
                0xc084fc, // Magenta
                0x22d3ee, // Cyan
                0xd4d4d8, // White
                0x52525b, // Bright Black
                0xfca5a5, // Bright Red
                0x86efac, // Bright Green
                0xfde68a, // Bright Yellow
                0x93c5fd, // Bright Blue
                0xd8b4fe, // Bright Magenta
                0x67e8f9, // Bright Cyan
                0xfafafa, // Bright White
            ],
        }
    }

    pub fn paper_light() -> Self {
        Self {
            name: "Paper Oxide",
            background: rgb(0xf8f9fb).into(),
            foreground: rgb(0x1f2328).into(),
            cursor: rgb(0x0969da).into(),
            selection_bg: gpui_kit::rgba(0x0969da33).into(),
            ansi: [
                0x24292f, // Black
                0xcf222e, // Red
                0x116329, // Green
                0x9a6700, // Yellow
                0x0969da, // Blue
                0x8250df, // Magenta
                0x1b7c83, // Cyan
                0x6e7781, // White
                0x57606a, // Bright Black
                0xa40e26, // Bright Red
                0x1a7f37, // Bright Green
                0xbf8700, // Bright Yellow
                0x218bff, // Bright Blue
                0xa475f9, // Bright Magenta
                0x3192aa, // Bright Cyan
                0x8c959f, // Bright White
            ],
        }
    }

    pub fn resolve(&self, color: AnsiColor) -> Hsla {
        match color {
            AnsiColor::Spec(c) => {
                let hex = ((c.r as u32) << 16) | ((c.g as u32) << 8) | (c.b as u32);
                rgb(hex).into()
            }
            AnsiColor::Indexed(idx) => self.resolve_indexed(idx),
            AnsiColor::Named(named) => match named {
                NamedColor::Black => rgb(self.ansi[0]).into(),
                NamedColor::Red => rgb(self.ansi[1]).into(),
                NamedColor::Green => rgb(self.ansi[2]).into(),
                NamedColor::Yellow => rgb(self.ansi[3]).into(),
                NamedColor::Blue => rgb(self.ansi[4]).into(),
                NamedColor::Magenta => rgb(self.ansi[5]).into(),
                NamedColor::Cyan => rgb(self.ansi[6]).into(),
                NamedColor::White => rgb(self.ansi[7]).into(),
                NamedColor::BrightBlack => rgb(self.ansi[8]).into(),
                NamedColor::BrightRed => rgb(self.ansi[9]).into(),
                NamedColor::BrightGreen => rgb(self.ansi[10]).into(),
                NamedColor::BrightYellow => rgb(self.ansi[11]).into(),
                NamedColor::BrightBlue => rgb(self.ansi[12]).into(),
                NamedColor::BrightMagenta => rgb(self.ansi[13]).into(),
                NamedColor::BrightCyan => rgb(self.ansi[14]).into(),
                NamedColor::BrightWhite => rgb(self.ansi[15]).into(),
                NamedColor::Foreground | NamedColor::BrightForeground => self.foreground,
                NamedColor::DimForeground => self.foreground.opacity(0.65),
                NamedColor::Background => self.background,
                NamedColor::Cursor => self.cursor,
                NamedColor::DimBlack => rgb(self.ansi[0]).into(),
                NamedColor::DimRed => rgb(self.ansi[1]).into(),
                NamedColor::DimGreen => rgb(self.ansi[2]).into(),
                NamedColor::DimYellow => rgb(self.ansi[3]).into(),
                NamedColor::DimBlue => rgb(self.ansi[4]).into(),
                NamedColor::DimMagenta => rgb(self.ansi[5]).into(),
                NamedColor::DimCyan => rgb(self.ansi[6]).into(),
                NamedColor::DimWhite => rgb(self.ansi[7]).into(),
            },
        }
    }

    fn resolve_indexed(&self, idx: u8) -> Hsla {
        if idx < 16 {
            return rgb(self.ansi[idx as usize]).into();
        }
        if idx < 232 {
            let n = idx - 16;
            let r = n / 36;
            let g = (n % 36) / 6;
            let b = n % 6;
            let to_u8 = |v: u8| if v == 0 { 0u32 } else { (v as u32) * 40 + 55 };
            let hex = (to_u8(r) << 16) | (to_u8(g) << 8) | to_u8(b);
            return rgb(hex).into();
        }
        let gray = ((idx - 232) as u32) * 10 + 8;
        let hex = (gray << 16) | (gray << 8) | gray;
        rgb(hex).into()
    }
}
