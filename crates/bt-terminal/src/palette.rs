//! Terminal color palettes powered by OxideTerm's 33 built-in & custom theme definitions.

use alacritty_terminal::vte::ansi::{Color as AnsiColor, NamedColor};
use bt_core::{OxideTerminalTheme, builtin_theme_by_id};
use gpui_kit::{Hsla, rgb, rgba};

#[derive(Debug, Clone)]
pub struct TerminalPalette {
    pub name: String,
    pub background: Hsla,
    pub foreground: Hsla,
    pub cursor: Hsla,
    pub selection_bg: Hsla,
    pub ansi: [u32; 16],
}

impl TerminalPalette {
    pub fn from_oxide_theme(name: impl Into<String>, theme: &OxideTerminalTheme) -> Self {
        Self {
            name: name.into(),
            background: rgb(theme.background).into(),
            foreground: rgb(theme.foreground).into(),
            cursor: rgb(theme.cursor).into(),
            selection_bg: rgba(theme.selection_bg_rgba).into(),
            ansi: theme.ansi_16(),
        }
    }

    pub fn from_theme_id(id: &str) -> Self {
        let bt = builtin_theme_by_id(id);
        Self::from_oxide_theme(bt.display_name, &bt.terminal)
    }

    pub fn oxide_dark() -> Self {
        Self::from_theme_id("default")
    }

    pub fn paper_light() -> Self {
        Self::from_theme_id("code-light")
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
