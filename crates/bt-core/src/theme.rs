//! OxideTerm "Quiet Precision Instrument" Theme Engine.
//!
//! Ported from `oxideterm-theme`:
//! - All 33 built-in dark & light palettes with independent terminal & UI color tokens
//! - Polarity-aware UI color derivation (`derive_ui_colors_from_terminal`)
//! - WCAG contrast verification & auto-balancing (`>= 4.5:1` text, `>= 3.0:1` semantic)
//! - UI Density (`Compact` / `Comfortable` / `Spacious`), Font Scaling, Border Radius, and Motion profiles
//! - Custom theme creation, editing, and JSON import/export

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OxideTerminalTheme {
    pub background: u32,
    pub foreground: u32,
    pub cursor: u32,
    pub selection_bg_rgba: u32,
    pub black: u32,
    pub red: u32,
    pub green: u32,
    pub yellow: u32,
    pub blue: u32,
    pub magenta: u32,
    pub cyan: u32,
    pub white: u32,
    pub bright_black: u32,
    pub bright_red: u32,
    pub bright_green: u32,
    pub bright_yellow: u32,
    pub bright_blue: u32,
    pub bright_magenta: u32,
    pub bright_cyan: u32,
    pub bright_white: u32,
}

impl OxideTerminalTheme {
    pub fn ansi_16(&self) -> [u32; 16] {
        [
            self.black,
            self.red,
            self.green,
            self.yellow,
            self.blue,
            self.magenta,
            self.cyan,
            self.white,
            self.bright_black,
            self.bright_red,
            self.bright_green,
            self.bright_yellow,
            self.bright_blue,
            self.bright_magenta,
            self.bright_cyan,
            self.bright_white,
        ]
    }

    pub fn is_light(&self) -> bool {
        color_relative_luminance(self.background) >= 0.55
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OxideUiColors {
    pub bg: u32,
    pub bg_panel: u32,
    pub bg_card: u32,
    pub bg_hover: u32,
    pub bg_active: u32,
    pub bg_secondary: u32,
    pub bg_elevated: u32,
    pub bg_sunken: u32,
    pub text: u32,
    pub text_muted: u32,
    pub text_secondary: u32,
    pub text_heading: u32,
    pub border: u32,
    pub border_strong: u32,
    pub divider: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_text: u32,
    pub accent_secondary: u32,
    pub success: u32,
    pub warning: u32,
    pub error: u32,
    pub info: u32,
}

impl OxideUiColors {
    pub fn is_light(&self) -> bool {
        color_relative_luminance(self.bg) >= 0.55
    }

    pub fn shell_bg(&self) -> u32 {
        if !self.is_light() {
            if self.bg_panel != self.bg {
                self.bg_panel
            } else {
                self.bg_sunken
            }
        } else if color_relative_luminance(self.bg_panel) < color_relative_luminance(self.bg) {
            self.bg_panel
        } else {
            self.bg_sunken
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum AppearanceMode {
    #[default]
    Dark,
    Light,
    FollowSystem,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum UiDensityProfile {
    Compact,
    #[default]
    Comfortable,
    Spacious,
}

impl UiDensityProfile {
    pub fn scale(self) -> f32 {
        match self {
            Self::Compact => 0.85,
            Self::Comfortable => 1.0,
            Self::Spacious => 1.15,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Compact => "紧凑 (Compact)",
            Self::Comfortable => "舒适 (Comfortable)",
            Self::Spacious => "宽松 (Spacious)",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum UiMotionProfile {
    Off,
    Reduced,
    #[default]
    Normal,
    Fast,
}

impl UiMotionProfile {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "关闭",
            Self::Reduced => "减少",
            Self::Normal => "标准",
            Self::Fast => "快速",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum CornerStyle {
    #[default]
    Circular,
    Continuous,
}

/// User-defined or imported custom OxideTerm theme (JSON serializable).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomThemeDef {
    pub id: String,
    pub name: String,
    pub is_light: bool,
    pub terminal: OxideTerminalTheme,
    #[serde(default)]
    pub ui: Option<OxideUiColors>,
}

impl CustomThemeDef {
    pub fn resolved_ui(&self) -> OxideUiColors {
        let mut ui = self
            .ui
            .unwrap_or_else(|| derive_ui_colors_from_terminal(self.terminal));
        enforce_ui_contrast(&mut ui, self.terminal);
        ui
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BuiltInTheme {
    pub id: &'static str,
    pub display_name: &'static str,
    pub terminal: OxideTerminalTheme,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OxideThemeTokens {
    pub app_theme_id: &'static str,
    pub terminal_theme_id: &'static str,
    pub ui: OxideUiColors,
    pub terminal: OxideTerminalTheme,
    pub density: UiDensityProfile,
    pub motion: UiMotionProfile,
    pub border_radius: f32,
    pub ui_font_size: f32,
}

impl OxideThemeTokens {
    pub fn from_builtin_pair(app_id: &str, terminal_id: &str) -> Self {
        let app_bt = builtin_theme_by_id(app_id);
        let term_bt = builtin_theme_by_id(terminal_id);
        let ui = resolve_builtin_ui(app_bt);
        Self {
            app_theme_id: app_bt.id,
            terminal_theme_id: term_bt.id,
            ui,
            terminal: term_bt.terminal,
            density: UiDensityProfile::Comfortable,
            motion: UiMotionProfile::Normal,
            border_radius: 6.0,
            ui_font_size: 13.0,
        }
    }

    pub fn resolve(
        app_id: &str,
        terminal_id: &str,
        custom_themes: &[CustomThemeDef],
        density: UiDensityProfile,
        motion: UiMotionProfile,
        border_radius: f32,
        ui_font_size: f32,
    ) -> Self {
        let ui = if let Some(custom) = custom_themes.iter().find(|c| c.id == app_id) {
            custom.resolved_ui()
        } else {
            resolve_builtin_ui(builtin_theme_by_id(app_id))
        };

        let terminal = if let Some(custom) = custom_themes.iter().find(|c| c.id == terminal_id) {
            custom.terminal
        } else {
            builtin_theme_by_id(terminal_id).terminal
        };

        Self {
            app_theme_id: builtin_theme_by_id(app_id).id,
            terminal_theme_id: builtin_theme_by_id(terminal_id).id,
            ui,
            terminal,
            density,
            motion,
            border_radius: border_radius.clamp(0.0, 16.0),
            ui_font_size: ui_font_size.clamp(11.0, 20.0),
        }
    }
}

pub fn builtin_theme_by_id(id: &str) -> BuiltInTheme {
    BUILT_IN_THEMES
        .iter()
        .copied()
        .find(|t| t.id.eq_ignore_ascii_case(id))
        .unwrap_or(BUILT_IN_THEMES[0])
}

pub fn resolve_builtin_ui(theme: BuiltInTheme) -> OxideUiColors {
    let mut ui = apply_builtin_ui_overrides(
        if theme.id == "default" {
            "neutral"
        } else {
            theme.id
        },
        derive_ui_colors_from_terminal(theme.terminal),
    );
    enforce_ui_contrast(&mut ui, theme.terminal);
    ui
}

pub fn is_theme_light(id: &str, custom_themes: &[CustomThemeDef]) -> bool {
    if let Some(c) = custom_themes.iter().find(|c| c.id == id) {
        return c.is_light;
    }
    resolve_builtin_ui(builtin_theme_by_id(id)).is_light()
}

pub fn theme_display_name(id: &str, custom_themes: &[CustomThemeDef]) -> String {
    if let Some(c) = custom_themes.iter().find(|c| c.id == id) {
        return format!("{} (自定义)", c.name);
    }
    builtin_theme_by_id(id).display_name.to_string()
}

fn enforce_ui_contrast(ui: &mut OxideUiColors, terminal: OxideTerminalTheme) {
    if color_contrast_ratio(ui.accent_text, ui.accent) < 4.5 {
        ui.accent_text = highest_contrast_across(
            [ui.accent],
            [
                ui.bg,
                ui.text,
                terminal.bright_white,
                terminal.black,
                0xffffff,
                0x000000,
            ],
        );
    }
    if color_contrast_ratio(ui.text, ui.bg).min(color_contrast_ratio(ui.text, ui.bg_panel)) < 4.5 {
        ui.text = highest_contrast_across(
            [ui.bg, ui.bg_panel],
            [ui.text, ui.text_heading, terminal.bright_white, terminal.black],
        );
    }
    ui.success = ensure_minimum_contrast(ui.success, ui.bg, 3.0);
    ui.warning = ensure_minimum_contrast(ui.warning, ui.bg, 3.0);
    ui.error = ensure_minimum_contrast(ui.error, ui.bg, 3.0);
    ui.info = ensure_minimum_contrast(ui.info, ui.bg, 3.0);
}

pub fn derive_ui_colors_from_terminal(theme: OxideTerminalTheme) -> OxideUiColors {
    let is_light = color_relative_luminance(theme.background) >= 0.55;
    let accent = theme.cursor;
    if is_light {
        OxideUiColors {
            bg: theme.background,
            bg_panel: shift(theme.background, -8),
            bg_card: shift(theme.background, -3),
            bg_hover: shift(theme.background, -14),
            bg_active: shift(theme.background, -22),
            bg_secondary: shift(theme.background, -6),
            bg_elevated: shift(theme.background, 6),
            bg_sunken: shift(theme.background, -12),
            text: theme.foreground,
            text_muted: ensure_minimum_contrast(theme.bright_black, theme.background, 4.5),
            text_secondary: mix(theme.foreground, theme.bright_black, 0.5),
            text_heading: shift(theme.foreground, -10),
            border: shift(theme.background, -28),
            border_strong: mix(accent, theme.foreground, 0.45),
            divider: shift(theme.background, -18),
            accent,
            accent_hover: shift(accent, -18),
            accent_text: highest_contrast_across([accent], [0x111111, 0xffffff]),
            accent_secondary: theme.bright_black,
            success: theme.green,
            warning: theme.yellow,
            error: theme.red,
            info: theme.blue,
        }
    } else {
        OxideUiColors {
            bg: theme.background,
            bg_panel: shift(theme.background, 8),
            bg_card: shift(theme.background, 13),
            bg_hover: shift(theme.background, 20),
            bg_active: shift(theme.background, 28),
            bg_secondary: shift(theme.background, 6),
            bg_elevated: shift(theme.background, 18),
            bg_sunken: shift(theme.background, -7),
            text: theme.foreground,
            text_muted: ensure_minimum_contrast(theme.bright_black, theme.background, 3.2),
            text_secondary: mix(theme.foreground, theme.bright_black, 0.55),
            text_heading: shift(theme.foreground, 10),
            border: mix(theme.background, theme.foreground, 0.14),
            border_strong: mix(accent, theme.foreground, 0.45),
            divider: mix(theme.background, theme.foreground, 0.08),
            accent,
            accent_hover: shift(accent, -16),
            accent_text: highest_contrast_across([accent], [0x111111, 0xffffff]),
            accent_secondary: theme.bright_black,
            success: theme.green,
            warning: theme.yellow,
            error: theme.red,
            info: theme.blue,
        }
    }
}

fn shift(hex: u32, amount: i32) -> u32 {
    let r = (((hex >> 16) & 0xff) as i32 + amount).clamp(0, 255) as u32;
    let g = (((hex >> 8) & 0xff) as i32 + amount).clamp(0, 255) as u32;
    let b = ((hex & 0xff) as i32 + amount).clamp(0, 255) as u32;
    (r << 16) | (g << 8) | b
}

pub fn mix(c1: u32, c2: u32, ratio: f32) -> u32 {
    let inverse = 1.0 - ratio;
    let r =
        (((c1 >> 16) & 0xff) as f32 * ratio + ((c2 >> 16) & 0xff) as f32 * inverse).round() as u32;
    let g =
        (((c1 >> 8) & 0xff) as f32 * ratio + ((c2 >> 8) & 0xff) as f32 * inverse).round() as u32;
    let b = ((c1 & 0xff) as f32 * ratio + (c2 & 0xff) as f32 * inverse).round() as u32;
    (r.min(255) << 16) | (g.min(255) << 8) | b.min(255)
}

pub fn color_relative_luminance(color: u32) -> f32 {
    let channel = |shift: u32| {
        let value = ((color >> shift) & 0xff_u32) as f32 / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
}

pub fn color_contrast_ratio(foreground: u32, background: u32) -> f32 {
    let fg = color_relative_luminance(foreground);
    let bg = color_relative_luminance(background);
    let (lighter, darker) = if fg >= bg { (fg, bg) } else { (bg, fg) };
    (lighter + 0.05) / (darker + 0.05)
}

fn highest_contrast_across<const B: usize, const C: usize>(
    backgrounds: [u32; B],
    candidates: [u32; C],
) -> u32 {
    candidates
        .into_iter()
        .max_by(|left, right| {
            let lr = backgrounds
                .iter()
                .map(|bg| color_contrast_ratio(*left, *bg))
                .fold(f32::INFINITY, f32::min);
            let rr = backgrounds
                .iter()
                .map(|bg| color_contrast_ratio(*right, *bg))
                .fold(f32::INFINITY, f32::min);
            lr.total_cmp(&rr)
        })
        .unwrap_or(0xffffff)
}

fn ensure_minimum_contrast(color: u32, background: u32, minimum: f32) -> u32 {
    if color_contrast_ratio(color, background) >= minimum {
        return color;
    }
    let target = highest_contrast_across([background], [0x000000, 0xffffff]);
    for step in 1..=20 {
        let adjusted = mix(target, color, step as f32 / 20.0);
        if color_contrast_ratio(adjusted, background) >= minimum {
            return adjusted;
        }
    }
    target
}

/// Parses `#RRGGBB` or `RRGGBB` hex color strings.
pub fn parse_hex_rgb(raw: &str) -> Option<u32> {
    let s = raw.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    u32::from_str_radix(s, 16).ok()
}

pub fn format_hex_rgb(rgb: u32) -> String {
    format!("#{:06x}", rgb & 0x00ff_ffff)
}

// -----------------------------------------------------------------------------
// All 33 Built-in OxideTerm Themes
// -----------------------------------------------------------------------------

pub const BUILT_IN_THEMES: &[BuiltInTheme] = &[
    BuiltInTheme {
        id: "default",
        display_name: "OxideTerm Default",
        terminal: OxideTerminalTheme {
            background: 0x09090b,
            foreground: 0xf4f4f5,
            cursor: 0xea580c,
            selection_bg_rgba: 0xea580c4d,
            black: 0x09090b,
            red: 0xef4444,
            green: 0x22c55e,
            yellow: 0xeab308,
            blue: 0x3b82f6,
            magenta: 0xd946ef,
            cyan: 0x06b6d4,
            white: 0xf4f4f5,
            bright_black: 0x71717a,
            bright_red: 0xf87171,
            bright_green: 0x4ade80,
            bright_yellow: 0xfacc15,
            bright_blue: 0x60a5fa,
            bright_magenta: 0xe879f9,
            bright_cyan: 0x22d3ee,
            bright_white: 0xffffff,
        },
    },
    BuiltInTheme {
        id: "oxide",
        display_name: "Oxide Rust",
        terminal: OxideTerminalTheme {
            background: 0x1d1410,
            foreground: 0xded4cc,
            cursor: 0xc9683b,
            selection_bg_rgba: 0xc9683b48,
            black: 0x1d1410,
            red: 0xc76355,
            green: 0x7f9a72,
            yellow: 0xc29a5b,
            blue: 0x6f8fa5,
            magenta: 0x9b7893,
            cyan: 0x669a98,
            white: 0xded4cc,
            bright_black: 0x705b50,
            bright_red: 0xdf7b68,
            bright_green: 0x99b58a,
            bright_yellow: 0xd9b36e,
            bright_blue: 0x89a9bd,
            bright_magenta: 0xb594ac,
            bright_cyan: 0x80b4b1,
            bright_white: 0xf4ece6,
        },
    },
    BuiltInTheme {
        id: "dracula",
        display_name: "Dracula",
        terminal: OxideTerminalTheme {
            background: 0x282a36,
            foreground: 0xf8f8f2,
            cursor: 0xbd93f9,
            selection_bg_rgba: 0x44475a99,
            black: 0x21222c,
            red: 0xff5555,
            green: 0x50fa7b,
            yellow: 0xf1fa8c,
            blue: 0x8be9fd,
            magenta: 0xff79c6,
            cyan: 0x8be9fd,
            white: 0xf8f8f2,
            bright_black: 0x6272a4,
            bright_red: 0xff6e6e,
            bright_green: 0x69ff94,
            bright_yellow: 0xffffa5,
            bright_blue: 0xd6acff,
            bright_magenta: 0xff92df,
            bright_cyan: 0xa4ffff,
            bright_white: 0xffffff,
        },
    },
    BuiltInTheme {
        id: "nord",
        display_name: "Nord",
        terminal: OxideTerminalTheme {
            background: 0x2e3440,
            foreground: 0xd8dee9,
            cursor: 0x88c0d0,
            selection_bg_rgba: 0x4c566a99,
            black: 0x3b4252,
            red: 0xbf616a,
            green: 0xa3be8c,
            yellow: 0xebcb8b,
            blue: 0x81a1c1,
            magenta: 0xb48ead,
            cyan: 0x88c0d0,
            white: 0xe5e9f0,
            bright_black: 0x4c566a,
            bright_red: 0xbf616a,
            bright_green: 0xa3be8c,
            bright_yellow: 0xebcb8b,
            bright_blue: 0x81a1c1,
            bright_magenta: 0xb48ead,
            bright_cyan: 0x8fbcbb,
            bright_white: 0xeceff4,
        },
    },
    BuiltInTheme {
        id: "solarized-dark",
        display_name: "Solarized Dark",
        terminal: OxideTerminalTheme {
            background: 0x002b36,
            foreground: 0x839496,
            cursor: 0x93a1a1,
            selection_bg_rgba: 0x073642cc,
            black: 0x073642,
            red: 0xdc322f,
            green: 0x859900,
            yellow: 0xb58900,
            blue: 0x268bd2,
            magenta: 0xd33682,
            cyan: 0x2aa198,
            white: 0xeee8d5,
            bright_black: 0x002b36,
            bright_red: 0xcb4b16,
            bright_green: 0x586e75,
            bright_yellow: 0x657b83,
            bright_blue: 0x839496,
            bright_magenta: 0x6c71c4,
            bright_cyan: 0x93a1a1,
            bright_white: 0xfdf6e3,
        },
    },
    BuiltInTheme {
        id: "one-dark",
        display_name: "One Dark",
        terminal: OxideTerminalTheme {
            background: 0x282c34,
            foreground: 0xabb2bf,
            cursor: 0x528bff,
            selection_bg_rgba: 0x3e4451aa,
            black: 0x282c34,
            red: 0xe06c75,
            green: 0x98c379,
            yellow: 0xe5c07b,
            blue: 0x61afef,
            magenta: 0xc678dd,
            cyan: 0x56b6c2,
            white: 0xabb2bf,
            bright_black: 0x5c6370,
            bright_red: 0xe06c75,
            bright_green: 0x98c379,
            bright_yellow: 0xe5c07b,
            bright_blue: 0x61afef,
            bright_magenta: 0xc678dd,
            bright_cyan: 0x56b6c2,
            bright_white: 0xffffff,
        },
    },
    BuiltInTheme {
        id: "monokai",
        display_name: "Monokai",
        terminal: OxideTerminalTheme {
            background: 0x272822,
            foreground: 0xf8f8f2,
            cursor: 0xf8f8f0,
            selection_bg_rgba: 0x49483eaa,
            black: 0x272822,
            red: 0xf92672,
            green: 0xa6e22e,
            yellow: 0xf4bf75,
            blue: 0x66d9ef,
            magenta: 0xae81ff,
            cyan: 0xa1efe4,
            white: 0xf8f8f2,
            bright_black: 0x75715e,
            bright_red: 0xf92672,
            bright_green: 0xa6e22e,
            bright_yellow: 0xf4bf75,
            bright_blue: 0x66d9ef,
            bright_magenta: 0xae81ff,
            bright_cyan: 0xa1efe4,
            bright_white: 0xf9f8f5,
        },
    },
    BuiltInTheme {
        id: "catppuccin-mocha",
        display_name: "Catppuccin Mocha",
        terminal: OxideTerminalTheme {
            background: 0x1e1e2e,
            foreground: 0xcdd6f4,
            cursor: 0xf5e0dc,
            selection_bg_rgba: 0x585b70aa,
            black: 0x45475a,
            red: 0xf38ba8,
            green: 0xa6e3a1,
            yellow: 0xf9e2af,
            blue: 0x89b4fa,
            magenta: 0xf5c2e7,
            cyan: 0x94e2d5,
            white: 0xbac2de,
            bright_black: 0x585b70,
            bright_red: 0xf38ba8,
            bright_green: 0xa6e3a1,
            bright_yellow: 0xf9e2af,
            bright_blue: 0x89b4fa,
            bright_magenta: 0xf5c2e7,
            bright_cyan: 0x94e2d5,
            bright_white: 0xa6adc8,
        },
    },
    BuiltInTheme {
        id: "github-dark",
        display_name: "GitHub Dark",
        terminal: OxideTerminalTheme {
            background: 0x0d1117,
            foreground: 0xc9d1d9,
            cursor: 0x58a6ff,
            selection_bg_rgba: 0x388bfd66,
            black: 0x484f58,
            red: 0xff7b72,
            green: 0x3fb950,
            yellow: 0xd29922,
            blue: 0x58a6ff,
            magenta: 0xbc8cff,
            cyan: 0x39c5cf,
            white: 0xb1bac4,
            bright_black: 0x6e7681,
            bright_red: 0xffa198,
            bright_green: 0x56d364,
            bright_yellow: 0xe3b341,
            bright_blue: 0x79c0ff,
            bright_magenta: 0xd2a8ff,
            bright_cyan: 0x56d4dd,
            bright_white: 0xf0f6fc,
        },
    },
    BuiltInTheme {
        id: "verdigris",
        display_name: "Verdigris",
        terminal: OxideTerminalTheme {
            background: 0x10201d,
            foreground: 0xcedbd6,
            cursor: 0x55a996,
            selection_bg_rgba: 0x55a99648,
            black: 0x10201d,
            red: 0xc66b67,
            green: 0x65a889,
            yellow: 0xb99b62,
            blue: 0x688fa1,
            magenta: 0x927b9b,
            cyan: 0x5ba89f,
            white: 0xcedbd6,
            bright_black: 0x49645d,
            bright_red: 0xdf817b,
            bright_green: 0x7fc3a3,
            bright_yellow: 0xd1b477,
            bright_blue: 0x82a9ba,
            bright_magenta: 0xac95b4,
            bright_cyan: 0x75c2b8,
            bright_white: 0xedf4f1,
        },
    },
    BuiltInTheme {
        id: "silver-oxide",
        display_name: "Silver Oxide",
        terminal: OxideTerminalTheme {
            background: 0x191a1b,
            foreground: 0xd4d5d2,
            cursor: 0xa8aaa7,
            selection_bg_rgba: 0xa8aaa740,
            black: 0x191a1b,
            red: 0xad7472,
            green: 0x80977e,
            yellow: 0xa79768,
            blue: 0x748da2,
            magenta: 0x927f98,
            cyan: 0x75989b,
            white: 0xd4d5d2,
            bright_black: 0x5a5d5d,
            bright_red: 0xc98a87,
            bright_green: 0x98af95,
            bright_yellow: 0xc0af7d,
            bright_blue: 0x8da6ba,
            bright_magenta: 0xaa97b0,
            bright_cyan: 0x8eafb2,
            bright_white: 0xf1f2ef,
        },
    },
    BuiltInTheme {
        id: "cuprite",
        display_name: "Cuprite",
        terminal: OxideTerminalTheme {
            background: 0x211313,
            foreground: 0xdfd0cc,
            cursor: 0xb94f45,
            selection_bg_rgba: 0xb94f4548,
            black: 0x211313,
            red: 0xbc574f,
            green: 0x82906b,
            yellow: 0xbd955e,
            blue: 0x768b9b,
            magenta: 0x9e6f78,
            cyan: 0x739495,
            white: 0xdfd0cc,
            bright_black: 0x704d49,
            bright_red: 0xd66d62,
            bright_green: 0x9aa581,
            bright_yellow: 0xd4ad72,
            bright_blue: 0x8da3b3,
            bright_magenta: 0xb6878f,
            bright_cyan: 0x8babad,
            bright_white: 0xf6ebe7,
        },
    },
    BuiltInTheme {
        id: "chromium-oxide",
        display_name: "Chromium Oxide",
        terminal: OxideTerminalTheme {
            background: 0x111b13,
            foreground: 0xd0dacf,
            cursor: 0x5f9d63,
            selection_bg_rgba: 0x5f9d6348,
            black: 0x111b13,
            red: 0xbd6962,
            green: 0x679c68,
            yellow: 0xaaa05e,
            blue: 0x6e8fa3,
            magenta: 0x8d7b98,
            cyan: 0x629895,
            white: 0xd0dacf,
            bright_black: 0x4c604d,
            bright_red: 0xd57f76,
            bright_green: 0x80b57f,
            bright_yellow: 0xc2b874,
            bright_blue: 0x87a8bb,
            bright_magenta: 0xa694b0,
            bright_cyan: 0x7bb1ad,
            bright_white: 0xedf3ec,
        },
    },
    BuiltInTheme {
        id: "paper-oxide",
        display_name: "Paper Oxide",
        terminal: OxideTerminalTheme {
            background: 0xf1ede3,
            foreground: 0x393734,
            cursor: 0x8f6251,
            selection_bg_rgba: 0x8f625133,
            black: 0x393734,
            red: 0xa94f46,
            green: 0x5f7f5c,
            yellow: 0x9a792f,
            blue: 0x4f718d,
            magenta: 0x785b79,
            cyan: 0x4f7d7a,
            white: 0xe7e1d6,
            bright_black: 0x77716a,
            bright_red: 0xc56559,
            bright_green: 0x76966f,
            bright_yellow: 0xb28f45,
            bright_blue: 0x6688a3,
            bright_magenta: 0x916f91,
            bright_cyan: 0x669692,
            bright_white: 0xfffdf8,
        },
    },
    BuiltInTheme {
        id: "magnetite",
        display_name: "Magnetite",
        terminal: OxideTerminalTheme {
            background: 0x17191a,
            foreground: 0xd3d7d6,
            cursor: 0x789098,
            selection_bg_rgba: 0x78909845,
            black: 0x17191a,
            red: 0xb86662,
            green: 0x749176,
            yellow: 0xa58c5c,
            blue: 0x6f889b,
            magenta: 0x89778f,
            cyan: 0x6c9092,
            white: 0xd3d7d6,
            bright_black: 0x53595b,
            bright_red: 0xd07d77,
            bright_green: 0x8ba98d,
            bright_yellow: 0xbda471,
            bright_blue: 0x879fb1,
            bright_magenta: 0xa08fa6,
            bright_cyan: 0x84a8aa,
            bright_white: 0xeff2f1,
        },
    },
    BuiltInTheme {
        id: "cobalt",
        display_name: "Cobalt",
        terminal: OxideTerminalTheme {
            background: 0x101825,
            foreground: 0xd2d9e2,
            cursor: 0x4f79b8,
            selection_bg_rgba: 0x4f79b848,
            black: 0x101825,
            red: 0xbf6b6c,
            green: 0x729478,
            yellow: 0xaa935f,
            blue: 0x527bb6,
            magenta: 0x81779f,
            cyan: 0x5f8f9e,
            white: 0xd2d9e2,
            bright_black: 0x4b5b70,
            bright_red: 0xd68181,
            bright_green: 0x89ad8e,
            bright_yellow: 0xc2aa75,
            bright_blue: 0x6d95d0,
            bright_magenta: 0x998fb7,
            bright_cyan: 0x77a8b7,
            bright_white: 0xeef2f6,
        },
    },
    BuiltInTheme {
        id: "ochre",
        display_name: "Ochre",
        terminal: OxideTerminalTheme {
            background: 0x1d1811,
            foreground: 0xddd5c7,
            cursor: 0xbd7b32,
            selection_bg_rgba: 0xbd7b3248,
            black: 0x1d1811,
            red: 0xb96155,
            green: 0x7f8e63,
            yellow: 0xb78a38,
            blue: 0x6c8496,
            magenta: 0x8f7182,
            cyan: 0x698d88,
            white: 0xddd5c7,
            bright_black: 0x66594a,
            bright_red: 0xd07869,
            bright_green: 0x98a77a,
            bright_yellow: 0xd09f4b,
            bright_blue: 0x849bad,
            bright_magenta: 0xa88999,
            bright_cyan: 0x81a6a0,
            bright_white: 0xf4ede2,
        },
    },
    BuiltInTheme {
        id: "tokyo-night",
        display_name: "Tokyo Night",
        terminal: OxideTerminalTheme {
            background: 0x1a1b26,
            foreground: 0xc0caf5,
            cursor: 0xc0caf5,
            selection_bg_rgba: 0x515c7eaa,
            black: 0x15161e,
            red: 0xf7768e,
            green: 0x9ece6a,
            yellow: 0xe0af68,
            blue: 0x7aa2f7,
            magenta: 0xbb9af7,
            cyan: 0x7dcfff,
            white: 0xa9b1d6,
            bright_black: 0x414868,
            bright_red: 0xf7768e,
            bright_green: 0x9ece6a,
            bright_yellow: 0xe0af68,
            bright_blue: 0x7aa2f7,
            bright_magenta: 0xbb9af7,
            bright_cyan: 0x7dcfff,
            bright_white: 0xc0caf5,
        },
    },
    BuiltInTheme {
        id: "gruvbox-dark",
        display_name: "Gruvbox Dark",
        terminal: OxideTerminalTheme {
            background: 0x282828,
            foreground: 0xebdbb2,
            cursor: 0xebdbb2,
            selection_bg_rgba: 0x665c54aa,
            black: 0x282828,
            red: 0xcc241d,
            green: 0x98971a,
            yellow: 0xd79921,
            blue: 0x458588,
            magenta: 0xb16286,
            cyan: 0x689d6a,
            white: 0xa89984,
            bright_black: 0x928374,
            bright_red: 0xfb4934,
            bright_green: 0xb8bb26,
            bright_yellow: 0xfabd2f,
            bright_blue: 0x83a598,
            bright_magenta: 0xd3869b,
            bright_cyan: 0x8ec07c,
            bright_white: 0xebdbb2,
        },
    },
    BuiltInTheme {
        id: "rose-pine",
        display_name: "Rosé Pine",
        terminal: OxideTerminalTheme {
            background: 0x191724,
            foreground: 0xe0def4,
            cursor: 0x524f67,
            selection_bg_rgba: 0x403d52aa,
            black: 0x26233a,
            red: 0xeb6f92,
            green: 0x31748f,
            yellow: 0xf6c177,
            blue: 0x9ccfd8,
            magenta: 0xc4a7e7,
            cyan: 0xebbcba,
            white: 0xe0def4,
            bright_black: 0x6e6a86,
            bright_red: 0xeb6f92,
            bright_green: 0x31748f,
            bright_yellow: 0xf6c177,
            bright_blue: 0x9ccfd8,
            bright_magenta: 0xc4a7e7,
            bright_cyan: 0xebbcba,
            bright_white: 0x524f67,
        },
    },
    BuiltInTheme {
        id: "kanagawa",
        display_name: "Kanagawa",
        terminal: OxideTerminalTheme {
            background: 0x1f1f28,
            foreground: 0xdcd7ba,
            cursor: 0xc8c093,
            selection_bg_rgba: 0x2d4f67aa,
            black: 0x090618,
            red: 0xc34043,
            green: 0x76946a,
            yellow: 0xc0a36e,
            blue: 0x7e9cd8,
            magenta: 0x957fb8,
            cyan: 0x6a9589,
            white: 0xc8c093,
            bright_black: 0x727169,
            bright_red: 0xe82424,
            bright_green: 0x98bb6c,
            bright_yellow: 0xe6c384,
            bright_blue: 0x7fb4ca,
            bright_magenta: 0x938aa9,
            bright_cyan: 0x7aa89f,
            bright_white: 0xdcd7ba,
        },
    },
    BuiltInTheme {
        id: "synthwave-84",
        display_name: "Synthwave '84",
        terminal: OxideTerminalTheme {
            background: 0x2b213a,
            foreground: 0xffffff,
            cursor: 0xf97e72,
            selection_bg_rgba: 0x5c4f75aa,
            black: 0x2b213a,
            red: 0xfe4450,
            green: 0x72f1b8,
            yellow: 0xfede5d,
            blue: 0x03edf9,
            magenta: 0xff7edb,
            cyan: 0x03edf9,
            white: 0xffffff,
            bright_black: 0x6b5e87,
            bright_red: 0xfe4450,
            bright_green: 0x72f1b8,
            bright_yellow: 0xfede5d,
            bright_blue: 0x36f9f6,
            bright_magenta: 0xff7edb,
            bright_cyan: 0x36f9f6,
            bright_white: 0xffffff,
        },
    },
    BuiltInTheme {
        id: "azurite",
        display_name: "Azurite",
        terminal: OxideTerminalTheme {
            background: 0x0c1926,
            foreground: 0xd0d9e0,
            cursor: 0x3977a8,
            selection_bg_rgba: 0x3977a848,
            black: 0x0c1926,
            red: 0xbe6966,
            green: 0x71927b,
            yellow: 0xaa915d,
            blue: 0x3977a8,
            magenta: 0x80779b,
            cyan: 0x4d8c9b,
            white: 0xd0d9e0,
            bright_black: 0x455d70,
            bright_red: 0xd57f7a,
            bright_green: 0x88aa91,
            bright_yellow: 0xc1a873,
            bright_blue: 0x5591c1,
            bright_magenta: 0x988fb3,
            bright_cyan: 0x66a5b4,
            bright_white: 0xedf2f5,
        },
    },
    BuiltInTheme {
        id: "malachite",
        display_name: "Malachite",
        terminal: OxideTerminalTheme {
            background: 0x102019,
            foreground: 0xd2ddd7,
            cursor: 0x4f9b73,
            selection_bg_rgba: 0x4f9b7348,
            black: 0x102019,
            red: 0xbf6963,
            green: 0x559772,
            yellow: 0xaa945d,
            blue: 0x698b9e,
            magenta: 0x877799,
            cyan: 0x57928c,
            white: 0xd2ddd7,
            bright_black: 0x486458,
            bright_red: 0xd67f78,
            bright_green: 0x6fb18a,
            bright_yellow: 0xc1ab72,
            bright_blue: 0x82a4b6,
            bright_magenta: 0x9f8fb1,
            bright_cyan: 0x70aba4,
            bright_white: 0xedf4f0,
        },
    },
    BuiltInTheme {
        id: "hematite",
        display_name: "Hematite",
        terminal: OxideTerminalTheme {
            background: 0x1b191a,
            foreground: 0xd7d2d2,
            cursor: 0xa54f4c,
            selection_bg_rgba: 0xa54f4c48,
            black: 0x1b191a,
            red: 0xb55753,
            green: 0x778f72,
            yellow: 0xa58d5f,
            blue: 0x71889b,
            magenta: 0x8d7589,
            cyan: 0x6c8f91,
            white: 0xd7d2d2,
            bright_black: 0x5f5759,
            bright_red: 0xce6e69,
            bright_green: 0x8fa789,
            bright_yellow: 0xbda475,
            bright_blue: 0x89a0b2,
            bright_magenta: 0xa58da0,
            bright_cyan: 0x84a7a8,
            bright_white: 0xf2eeee,
        },
    },
    BuiltInTheme {
        id: "bismuth",
        display_name: "Bismuth",
        terminal: OxideTerminalTheme {
            background: 0x18151d,
            foreground: 0xd9d4dc,
            cursor: 0xa3679f,
            selection_bg_rgba: 0xa3679f48,
            black: 0x18151d,
            red: 0xba666f,
            green: 0x72917c,
            yellow: 0xad925f,
            blue: 0x667fa6,
            magenta: 0x9b6999,
            cyan: 0x5e9297,
            white: 0xd9d4dc,
            bright_black: 0x5c5265,
            bright_red: 0xd17c84,
            bright_green: 0x89a992,
            bright_yellow: 0xc5aa75,
            bright_blue: 0x7f98bf,
            bright_magenta: 0xb481b1,
            bright_cyan: 0x77aaaf,
            bright_white: 0xf2eef4,
        },
    },
    BuiltInTheme {
        id: "fairy-floss",
        display_name: "Fairy Floss",
        terminal: OxideTerminalTheme {
            background: 0x5a5475,
            foreground: 0xf8f8f2,
            cursor: 0xffb86c,
            selection_bg_rgba: 0x8076aaaa,
            black: 0x463c57,
            red: 0xff857f,
            green: 0x8cfccf,
            yellow: 0xe6c000,
            blue: 0xc5a3ff,
            magenta: 0xff857f,
            cyan: 0xc2ffdf,
            white: 0xf8f8f0,
            bright_black: 0x605770,
            bright_red: 0xffb8d9,
            bright_green: 0x8cfccf,
            bright_yellow: 0xe6c000,
            bright_blue: 0xc5a3ff,
            bright_magenta: 0xffb8d9,
            bright_cyan: 0xc2ffdf,
            bright_white: 0xf8f8f0,
        },
    },
    BuiltInTheme {
        id: "sakura",
        display_name: "Sakura",
        terminal: OxideTerminalTheme {
            background: 0x2c242a,
            foreground: 0xe6d2d9,
            cursor: 0xff79c6,
            selection_bg_rgba: 0x5c434faa,
            black: 0x3f3238,
            red: 0xf55d7a,
            green: 0x9ece6a,
            yellow: 0xf9f871,
            blue: 0x82aaff,
            magenta: 0xff79c6,
            cyan: 0x8be9fd,
            white: 0xf8f8f2,
            bright_black: 0x5c434f,
            bright_red: 0xff5555,
            bright_green: 0x50fa7b,
            bright_yellow: 0xf1fa8c,
            bright_blue: 0x6272a4,
            bright_magenta: 0xff92df,
            bright_cyan: 0x8be9fd,
            bright_white: 0xffffff,
        },
    },
    BuiltInTheme {
        id: "hot-pink",
        display_name: "Hot Pink",
        terminal: OxideTerminalTheme {
            background: 0xefdfe5,
            foreground: 0x8a3a5b,
            cursor: 0xe60073,
            selection_bg_rgba: 0xe6007333,
            black: 0xefdfe5,
            red: 0xd00055,
            green: 0x00aa55,
            yellow: 0xbfa000,
            blue: 0x0066cc,
            magenta: 0xcc00aa,
            cyan: 0x0099aa,
            white: 0x8a3a5b,
            bright_black: 0xa05070,
            bright_red: 0xff3388,
            bright_green: 0x33cc88,
            bright_yellow: 0xdcb000,
            bright_blue: 0x3399ff,
            bright_magenta: 0xff66cc,
            bright_cyan: 0x33ccdd,
            bright_white: 0x401020,
        },
    },
    BuiltInTheme {
        id: "spring-rice",
        display_name: "Spring Rice",
        terminal: OxideTerminalTheme {
            background: 0xe8ead0,
            foreground: 0x1e2350,
            cursor: 0xdcde78,
            selection_bg_rgba: 0x19197826,
            black: 0x1e2350,
            red: 0xa05a3e,
            green: 0x3a7a5e,
            yellow: 0x8a8520,
            blue: 0x191978,
            magenta: 0x4a4d8a,
            cyan: 0x3a6a72,
            white: 0x4a6a5a,
            bright_black: 0x3a4080,
            bright_red: 0xb86a4a,
            bright_green: 0x4a8a6a,
            bright_yellow: 0x9a9030,
            bright_blue: 0x4a5098,
            bright_magenta: 0x5a5aa0,
            bright_cyan: 0x4a7a85,
            bright_white: 0x5a7a6a,
        },
    },
    BuiltInTheme {
        id: "spring-green",
        display_name: "Spring Green",
        terminal: OxideTerminalTheme {
            background: 0xe2f5e9,
            foreground: 0x1a4d33,
            cursor: 0x16a34a,
            selection_bg_rgba: 0x16a34a33,
            black: 0xe2f5e9,
            red: 0xdc2626,
            green: 0x15803d,
            yellow: 0xb45309,
            blue: 0x2563eb,
            magenta: 0x7c3aed,
            cyan: 0x0891b2,
            white: 0x1a4d33,
            bright_black: 0xa3d9b5,
            bright_red: 0xef4444,
            bright_green: 0x22c55e,
            bright_yellow: 0xf59e0b,
            bright_blue: 0x3b82f6,
            bright_magenta: 0x8b5cf6,
            bright_cyan: 0x06b6d4,
            bright_white: 0x052e16,
        },
    },
    BuiltInTheme {
        id: "code-light",
        display_name: "Code Light",
        terminal: OxideTerminalTheme {
            background: 0xffffff,
            foreground: 0x333333,
            cursor: 0x007acc,
            selection_bg_rgba: 0x007acc40,
            black: 0x000000,
            red: 0xcd3131,
            green: 0x107c10,
            yellow: 0x949800,
            blue: 0x0451a5,
            magenta: 0xbc05bc,
            cyan: 0x0598bc,
            white: 0x555555,
            bright_black: 0x666666,
            bright_red: 0xcd3131,
            bright_green: 0x14ce14,
            bright_yellow: 0xb5ba00,
            bright_blue: 0x0451a5,
            bright_magenta: 0xbc05bc,
            bright_cyan: 0x0598bc,
            bright_white: 0xa5a5a5,
        },
    },
    BuiltInTheme {
        id: "solarized-light",
        display_name: "Solarized Light",
        terminal: OxideTerminalTheme {
            background: 0xfdf6e3,
            foreground: 0x657b83,
            cursor: 0x657b83,
            selection_bg_rgba: 0xeee8d5cc,
            black: 0x073642,
            red: 0xdc322f,
            green: 0x859900,
            yellow: 0xb58900,
            blue: 0x268bd2,
            magenta: 0xd33682,
            cyan: 0x2aa198,
            white: 0xeee8d5,
            bright_black: 0x002b36,
            bright_red: 0xcb4b16,
            bright_green: 0x586e75,
            bright_yellow: 0x657b83,
            bright_blue: 0x839496,
            bright_magenta: 0x6c71c4,
            bright_cyan: 0x93a1a1,
            bright_white: 0xfdf6e3,
        },
    },
];

fn apply_builtin_ui_overrides(theme_id: &str, mut ui: OxideUiColors) -> OxideUiColors {
    match theme_id {
        "neutral" => {
            ui.bg = 0x09090b;
            ui.bg_panel = 0x18181b;
            ui.bg_card = 0x1e1e22;
            ui.bg_hover = 0x27272a;
            ui.bg_elevated = 0x1f1f23;
            ui.bg_sunken = 0x050506;
            ui.border = 0x2e2e33;
            ui.border_strong = 0x3f3f46;
            ui.text = 0xf4f4f5;
            ui.text_muted = 0xa1a1aa;
            ui.text_heading = 0xfafafa;
            ui.accent = 0xea580c;
            ui.accent_hover = 0xc2410c;
            ui.success = 0x22c55e;
            ui.warning = 0xeab308;
            ui.error = 0xef4444;
        }
        "github-dark" => {
            ui.bg = 0x0d1117;
            ui.bg_panel = 0x161b22;
            ui.bg_card = 0x1c2129;
            ui.bg_hover = 0x21262d;
            ui.bg_elevated = 0x1c2332;
            ui.bg_sunken = 0x080c12;
            ui.border = 0x2d333b;
            ui.border_strong = 0x363b42;
            ui.text = 0xf0f6fc;
            ui.text_muted = 0x8b949e;
            ui.text_heading = 0xf0f6fc;
            ui.accent = 0x58a6ff;
            ui.accent_hover = 0x1f6feb;
            ui.success = 0x3fb950;
            ui.warning = 0xd29922;
            ui.error = 0xf85149;
        }
        "verdigris" => {
            ui.bg = 0x10201d;
            ui.bg_panel = 0x172b27;
            ui.bg_card = 0x1d3430;
            ui.bg_hover = 0x263f39;
            ui.bg_elevated = 0x213a35;
            ui.bg_sunken = 0x0a1715;
            ui.border = 0x2e4841;
            ui.border_strong = 0x3a5a51;
            ui.text = 0xcedbd6;
            ui.text_muted = 0x829c93;
            ui.text_heading = 0xe5eeea;
            ui.accent = 0x55a996;
            ui.accent_hover = 0x6bbca9;
            ui.success = 0x6fa887;
            ui.warning = 0xb99b62;
            ui.error = 0xc66b67;
        }
        "silver-oxide" => {
            ui.bg = 0x191a1b;
            ui.bg_panel = 0x222425;
            ui.bg_card = 0x292b2c;
            ui.bg_hover = 0x323536;
            ui.bg_elevated = 0x2d3031;
            ui.bg_sunken = 0x111213;
            ui.border = 0x3a3d3e;
            ui.border_strong = 0x4a4e4f;
            ui.text = 0xd4d5d2;
            ui.text_muted = 0x8d918f;
            ui.text_heading = 0xeceeeb;
            ui.accent = 0xa8aaa7;
            ui.accent_hover = 0xc0c2be;
            ui.success = 0x80977e;
            ui.warning = 0xa79768;
            ui.error = 0xad7472;
        }
        "cuprite" => {
            ui.bg = 0x211313;
            ui.bg_panel = 0x2c1a19;
            ui.bg_card = 0x35201f;
            ui.bg_hover = 0x402927;
            ui.bg_elevated = 0x3a2422;
            ui.bg_sunken = 0x160c0c;
            ui.border = 0x4a302d;
            ui.border_strong = 0x5c3b37;
            ui.text = 0xdfd0cc;
            ui.text_muted = 0xa78983;
            ui.text_heading = 0xf1e3df;
            ui.accent = 0xb94f45;
            ui.accent_hover = 0xce665b;
            ui.success = 0x82906b;
            ui.warning = 0xbd955e;
            ui.error = 0xbc574f;
        }
        "chromium-oxide" => {
            ui.bg = 0x111b13;
            ui.bg_panel = 0x19251b;
            ui.bg_card = 0x202e22;
            ui.bg_hover = 0x293a2b;
            ui.bg_elevated = 0x243425;
            ui.bg_sunken = 0x0b120d;
            ui.border = 0x304333;
            ui.border_strong = 0x3c5540;
            ui.text = 0xd0dacf;
            ui.text_muted = 0x869786;
            ui.text_heading = 0xe8efe7;
            ui.accent = 0x5f9d63;
            ui.accent_hover = 0x76b279;
            ui.success = 0x679c68;
            ui.warning = 0xaaa05e;
            ui.error = 0xbd6962;
        }
        "paper-oxide" => {
            ui.bg = 0xf1ede3;
            ui.bg_panel = 0xe9e4d9;
            ui.bg_card = 0xf7f3ea;
            ui.bg_hover = 0xe1dbcf;
            ui.bg_elevated = 0xfffaf1;
            ui.bg_sunken = 0xddd6ca;
            ui.border = 0xd2cabd;
            ui.border_strong = 0xbdb3a5;
            ui.text = 0x393734;
            ui.text_muted = 0x746f68;
            ui.text_heading = 0x252422;
            ui.accent = 0x8f6251;
            ui.accent_hover = 0x754c3e;
            ui.success = 0x5f7f5c;
            ui.warning = 0x9a792f;
            ui.error = 0xa94f46;
        }
        "oxide" => {
            ui.bg = 0x1d1410;
            ui.bg_panel = 0x291c16;
            ui.bg_card = 0x33231b;
            ui.bg_hover = 0x3e2b21;
            ui.bg_elevated = 0x38261d;
            ui.bg_sunken = 0x130d0a;
            ui.border = 0x493126;
            ui.border_strong = 0x5d3e2f;
            ui.text = 0xded4cc;
            ui.text_muted = 0x9d887b;
            ui.text_heading = 0xf2e8e0;
            ui.accent = 0xc9683b;
            ui.accent_hover = 0xdd7d4d;
            ui.success = 0x7f9a72;
            ui.warning = 0xc29a5b;
            ui.error = 0xc76355;
        }
        "dracula" => {
            ui.bg = 0x282a36;
            ui.bg_panel = 0x21222c;
            ui.bg_card = 0x2d2f3b;
            ui.bg_hover = 0x44475a;
            ui.bg_elevated = 0x2d2f3d;
            ui.bg_sunken = 0x1d1e28;
            ui.border = 0x3a3c4e;
            ui.border_strong = 0x6272a4;
            ui.text = 0xf8f8f2;
            ui.text_muted = 0x6272a4;
            ui.text_heading = 0xf8f8f2;
            ui.accent = 0xbd93f9;
            ui.accent_hover = 0xff79c6;
            ui.success = 0x50fa7b;
            ui.warning = 0xf1fa8c;
            ui.error = 0xff5555;
        }
        "nord" => {
            ui.bg = 0x2e3440;
            ui.bg_panel = 0x3b4252;
            ui.bg_card = 0x3f4759;
            ui.bg_hover = 0x434c5e;
            ui.bg_elevated = 0x434c5e;
            ui.bg_sunken = 0x272d38;
            ui.border = 0x4a5366;
            ui.border_strong = 0x4c566a;
            ui.text = 0xd8dee9;
            ui.text_muted = 0x7b88a1;
            ui.text_heading = 0xeceff4;
            ui.accent = 0x88c0d0;
            ui.accent_hover = 0x81a1c1;
            ui.success = 0xa3be8c;
            ui.warning = 0xebcb8b;
            ui.error = 0xbf616a;
        }
        "solarized-dark" => {
            ui.bg = 0x002b36;
            ui.bg_panel = 0x073642;
            ui.bg_card = 0x0c3d4a;
            ui.bg_hover = 0x164a58;
            ui.bg_elevated = 0x0a4050;
            ui.bg_sunken = 0x001f28;
            ui.border = 0x1a5260;
            ui.border_strong = 0x2aa198;
            ui.text = 0x93a1a1;
            ui.text_muted = 0x657b83;
            ui.text_heading = 0xeee8d5;
            ui.accent = 0x2aa198;
            ui.accent_hover = 0x268bd2;
            ui.success = 0x859900;
            ui.warning = 0xb58900;
            ui.error = 0xdc322f;
        }
        "one-dark" => {
            ui.bg = 0x282c34;
            ui.bg_panel = 0x21252b;
            ui.bg_card = 0x2f343e;
            ui.bg_hover = 0x363c48;
            ui.bg_elevated = 0x323844;
            ui.bg_sunken = 0x1d2026;
            ui.border = 0x3e4451;
            ui.border_strong = 0x565c64;
            ui.text = 0xabb2bf;
            ui.text_muted = 0x7f848e;
            ui.text_heading = 0xd7dae0;
            ui.accent = 0x61afef;
            ui.accent_hover = 0x528bff;
            ui.success = 0x98c379;
            ui.warning = 0xe5c07b;
            ui.error = 0xe06c75;
        }
        "monokai" => {
            ui.bg = 0x272822;
            ui.bg_panel = 0x1e1f1c;
            ui.bg_card = 0x2d2e27;
            ui.bg_hover = 0x3e3d32;
            ui.bg_elevated = 0x35362c;
            ui.bg_sunken = 0x1a1b17;
            ui.border = 0x48473b;
            ui.border_strong = 0x57564a;
            ui.text = 0xf8f8f2;
            ui.text_muted = 0x908c76;
            ui.text_heading = 0xf8f8f2;
            ui.accent = 0xa6e22e;
            ui.accent_hover = 0xf92672;
            ui.success = 0xa6e22e;
            ui.warning = 0xe6db74;
            ui.error = 0xf92672;
        }
        "catppuccin-mocha" => {
            ui.bg = 0x1e1e2e;
            ui.bg_panel = 0x181825;
            ui.bg_card = 0x232336;
            ui.bg_hover = 0x313244;
            ui.bg_elevated = 0x27273a;
            ui.bg_sunken = 0x14141f;
            ui.border = 0x393b50;
            ui.border_strong = 0x45475a;
            ui.text = 0xcdd6f4;
            ui.text_muted = 0x9399b2;
            ui.text_heading = 0xe4e8fb;
            ui.accent = 0x89b4fa;
            ui.accent_hover = 0xb4befe;
            ui.success = 0xa6e3a1;
            ui.warning = 0xf9e2af;
            ui.error = 0xf38ba8;
        }
        "magnetite" => {
            ui.bg = 0x17191a;
            ui.bg_panel = 0x202324;
            ui.bg_card = 0x272a2b;
            ui.bg_hover = 0x303536;
            ui.bg_elevated = 0x2b2f30;
            ui.bg_sunken = 0x0f1112;
            ui.border = 0x383d3e;
            ui.border_strong = 0x485052;
            ui.text = 0xd3d7d6;
            ui.text_muted = 0x899092;
            ui.text_heading = 0xe9edec;
            ui.accent = 0x789098;
            ui.accent_hover = 0x8fa7af;
            ui.success = 0x749176;
            ui.warning = 0xa58c5c;
            ui.error = 0xb86662;
        }
        "cobalt" => {
            ui.bg = 0x101825;
            ui.bg_panel = 0x172235;
            ui.bg_card = 0x1d2b40;
            ui.bg_hover = 0x263750;
            ui.bg_elevated = 0x213149;
            ui.bg_sunken = 0x0a101a;
            ui.border = 0x30425b;
            ui.border_strong = 0x3d5270;
            ui.text = 0xd2d9e2;
            ui.text_muted = 0x8290a4;
            ui.text_heading = 0xe8edf3;
            ui.accent = 0x4f79b8;
            ui.accent_hover = 0x668fc9;
            ui.success = 0x729478;
            ui.warning = 0xaa935f;
            ui.error = 0xbf6b6c;
        }
        "ochre" => {
            ui.bg = 0x1d1811;
            ui.bg_panel = 0x292219;
            ui.bg_card = 0x332a1e;
            ui.bg_hover = 0x403526;
            ui.bg_elevated = 0x392f22;
            ui.bg_sunken = 0x130f0a;
            ui.border = 0x4a3e2e;
            ui.border_strong = 0x5c4e39;
            ui.text = 0xddd5c7;
            ui.text_muted = 0x9a8d79;
            ui.text_heading = 0xf1e9dc;
            ui.accent = 0xbd7b32;
            ui.accent_hover = 0xd18e42;
            ui.success = 0x7f8e63;
            ui.warning = 0xb78a38;
            ui.error = 0xb96155;
        }
        "tokyo-night" => {
            ui.bg = 0x1a1b26;
            ui.bg_panel = 0x16161e;
            ui.bg_card = 0x1e1f2c;
            ui.bg_hover = 0x24283b;
            ui.bg_elevated = 0x1f2233;
            ui.bg_sunken = 0x12131c;
            ui.border = 0x2d3148;
            ui.border_strong = 0x3b4261;
            ui.text = 0xc0caf5;
            ui.text_muted = 0x787c99;
            ui.text_heading = 0xd5defa;
            ui.accent = 0x7aa2f7;
            ui.accent_hover = 0xbb9af7;
            ui.success = 0x9ece6a;
            ui.warning = 0xe0af68;
            ui.error = 0xf7768e;
        }
        "gruvbox-dark" => {
            ui.bg = 0x282828;
            ui.bg_panel = 0x1d2021;
            ui.bg_card = 0x2d2c2b;
            ui.bg_hover = 0x3c3836;
            ui.bg_elevated = 0x32302f;
            ui.bg_sunken = 0x1a1a1a;
            ui.border = 0x46423e;
            ui.border_strong = 0x504945;
            ui.text = 0xebdbb2;
            ui.text_muted = 0xa89984;
            ui.text_heading = 0xfbf1c7;
            ui.accent = 0xd79921;
            ui.accent_hover = 0xfabd2f;
            ui.success = 0xb8bb26;
            ui.warning = 0xd79921;
            ui.error = 0xfb4934;
        }
        "rose-pine" => {
            ui.bg = 0x191724;
            ui.bg_panel = 0x1f1d2e;
            ui.bg_card = 0x242234;
            ui.bg_hover = 0x26233a;
            ui.bg_elevated = 0x2a2740;
            ui.bg_sunken = 0x13111d;
            ui.border = 0x302d44;
            ui.border_strong = 0x3e3a52;
            ui.text = 0xe0def4;
            ui.text_muted = 0x908caa;
            ui.text_heading = 0xe0def4;
            ui.accent = 0xc4a7e7;
            ui.accent_hover = 0xebbcba;
            ui.success = 0x9ccfd8;
            ui.warning = 0xf6c177;
            ui.error = 0xeb6f92;
        }
        "kanagawa" => {
            ui.bg = 0x1f1f28;
            ui.bg_panel = 0x16161d;
            ui.bg_card = 0x24242e;
            ui.bg_hover = 0x2a2a37;
            ui.bg_elevated = 0x252530;
            ui.bg_sunken = 0x131318;
            ui.border = 0x333340;
            ui.border_strong = 0x3e3e4e;
            ui.text = 0xdcd7ba;
            ui.text_muted = 0x938aa9;
            ui.text_heading = 0xece7cd;
            ui.accent = 0x7e9cd8;
            ui.accent_hover = 0x7fb4ca;
            ui.success = 0x98bb6c;
            ui.warning = 0xdca561;
            ui.error = 0xe82424;
        }
        "synthwave-84" => {
            ui.bg = 0x2b213a;
            ui.bg_panel = 0x241b30;
            ui.bg_card = 0x302640;
            ui.bg_hover = 0x453655;
            ui.bg_elevated = 0x382a4a;
            ui.bg_sunken = 0x1e162c;
            ui.border = 0x4e3e62;
            ui.border_strong = 0x5e4a72;
            ui.text = 0xffffff;
            ui.text_muted = 0xb8adcc;
            ui.text_heading = 0xffffff;
            ui.accent = 0xff7edb;
            ui.accent_hover = 0x03edf9;
            ui.success = 0x72f1b8;
            ui.warning = 0xfede5d;
            ui.error = 0xfe4450;
        }
        "azurite" => {
            ui.bg = 0x0c1926;
            ui.bg_panel = 0x122335;
            ui.bg_card = 0x182c40;
            ui.bg_hover = 0x20384f;
            ui.bg_elevated = 0x1b3248;
            ui.bg_sunken = 0x07111a;
            ui.border = 0x29445c;
            ui.border_strong = 0x345672;
            ui.text = 0xd0d9e0;
            ui.text_muted = 0x7e91a1;
            ui.text_heading = 0xe7edf1;
            ui.accent = 0x3977a8;
            ui.accent_hover = 0x508dbd;
            ui.success = 0x71927b;
            ui.warning = 0xaa915d;
            ui.error = 0xbe6966;
        }
        "malachite" => {
            ui.bg = 0x102019;
            ui.bg_panel = 0x172b22;
            ui.bg_card = 0x1d352a;
            ui.bg_hover = 0x274236;
            ui.bg_elevated = 0x223b30;
            ui.bg_sunken = 0x0a1611;
            ui.border = 0x304c3e;
            ui.border_strong = 0x3b604d;
            ui.text = 0xd2ddd7;
            ui.text_muted = 0x84998e;
            ui.text_heading = 0xe9f0ec;
            ui.accent = 0x4f9b73;
            ui.accent_hover = 0x65af88;
            ui.success = 0x559772;
            ui.warning = 0xaa945d;
            ui.error = 0xbf6963;
        }
        "hematite" => {
            ui.bg = 0x1b191a;
            ui.bg_panel = 0x252223;
            ui.bg_card = 0x2d292b;
            ui.bg_hover = 0x373234;
            ui.bg_elevated = 0x312d2f;
            ui.bg_sunken = 0x121011;
            ui.border = 0x403a3c;
            ui.border_strong = 0x51494c;
            ui.text = 0xd7d2d2;
            ui.text_muted = 0x92898b;
            ui.text_heading = 0xeee9e9;
            ui.accent = 0xa54f4c;
            ui.accent_hover = 0xbc6561;
            ui.success = 0x778f72;
            ui.warning = 0xa58d5f;
            ui.error = 0xb55753;
        }
        "bismuth" => {
            ui.bg = 0x18151d;
            ui.bg_panel = 0x221e28;
            ui.bg_card = 0x2a2531;
            ui.bg_hover = 0x352f3e;
            ui.bg_elevated = 0x302a38;
            ui.bg_sunken = 0x100e14;
            ui.border = 0x403849;
            ui.border_strong = 0x51465d;
            ui.text = 0xd9d4dc;
            ui.text_muted = 0x93899c;
            ui.text_heading = 0xeeeaf0;
            ui.accent = 0xa3679f;
            ui.accent_hover = 0xb77db3;
            ui.success = 0x72917c;
            ui.warning = 0xad925f;
            ui.error = 0xba666f;
        }
        "fairy-floss" => {
            ui.bg = 0x5a5475;
            ui.bg_panel = 0x463c57;
            ui.bg_card = 0x504868;
            ui.bg_hover = 0x605770;
            ui.bg_elevated = 0x564d6a;
            ui.bg_sunken = 0x3e3858;
            ui.border = 0x6a6080;
            ui.border_strong = 0x7a7090;
            ui.text = 0xf8f8f2;
            ui.text_muted = 0xd8d0e8;
            ui.text_heading = 0xffffff;
            ui.accent = 0xff857f;
            ui.accent_hover = 0xffb8d9;
            ui.success = 0xa6e3a1;
            ui.warning = 0xe6c000;
            ui.error = 0xff857f;
        }
        "sakura" => {
            ui.bg = 0x2c242a;
            ui.bg_panel = 0x3f3238;
            ui.bg_card = 0x453840;
            ui.bg_hover = 0x5c434f;
            ui.bg_elevated = 0x4a3a42;
            ui.bg_sunken = 0x201a1e;
            ui.border = 0x664d5a;
            ui.border_strong = 0x755868;
            ui.text = 0xe6d2d9;
            ui.text_muted = 0xb098a3;
            ui.text_heading = 0xf2e0e7;
            ui.accent = 0xff79c6;
            ui.accent_hover = 0xff92df;
            ui.success = 0xa6e3a1;
            ui.warning = 0xf9e2af;
            ui.error = 0xf38ba8;
        }
        "hot-pink" => {
            ui.bg = 0xefdfe5;
            ui.bg_panel = 0xfcebf1;
            ui.bg_card = 0xf6e4ec;
            ui.bg_hover = 0xebcbd6;
            ui.bg_elevated = 0xfef0f5;
            ui.bg_sunken = 0xe5d5db;
            ui.border = 0xdcbcc6;
            ui.border_strong = 0xc8a0b0;
            ui.text = 0x8a3a5b;
            ui.text_muted = 0x8e4c68;
            ui.text_heading = 0x6e1e42;
            ui.accent = 0xe60073;
            ui.accent_hover = 0xc20061;
            ui.success = 0x16a34a;
            ui.warning = 0xca8a04;
            ui.error = 0xdc2626;
        }
        "spring-rice" => {
            ui.bg = 0xe8ead0;
            ui.bg_panel = 0xe6e8b8;
            ui.bg_card = 0xe2e4c0;
            ui.bg_secondary = 0xdce8e0;
            ui.bg_hover = 0xe8dd98;
            ui.bg_elevated = 0xf0f0d8;
            ui.bg_sunken = 0xd8dcc0;
            ui.bg_active = 0xd8e6f0;
            ui.text = 0x1e2350;
            ui.text_secondary = 0x3a4080;
            ui.text_muted = 0x5c6b7a;
            ui.text_heading = 0x0e1340;
            ui.accent = 0x4a5098;
            ui.accent_hover = 0x3a4080;
            ui.accent_text = 0xffffff;
            ui.accent_secondary = 0x8ca0b4;
            ui.border = 0xa8bcd0;
            ui.border_strong = 0x191978;
            ui.divider = 0xd8d0a0;
            ui.success = 0x2e7d5b;
            ui.warning = 0x8a6d10;
            ui.error = 0xb54b35;
            ui.info = 0x191978;
        }
        "spring-green" => {
            ui.bg = 0xe2f5e9;
            ui.bg_panel = 0xd1efdb;
            ui.bg_card = 0xd8f0e0;
            ui.bg_hover = 0xbfe9cc;
            ui.bg_elevated = 0xe8f8ee;
            ui.bg_sunken = 0xd4eadc;
            ui.border = 0xa3d9b5;
            ui.border_strong = 0x7cc99a;
            ui.text = 0x1a4d33;
            ui.text_muted = 0x3b7a5a;
            ui.text_heading = 0x0d3320;
            ui.accent = 0x16a34a;
            ui.accent_hover = 0x15803d;
            ui.success = 0x16a34a;
            ui.warning = 0xca8a04;
            ui.error = 0xdc2626;
        }
        "code-light" => {
            ui.bg = 0xffffff;
            ui.bg_panel = 0xf7f8fa;
            ui.bg_card = 0xfafbfc;
            ui.bg_hover = 0xf1f3f5;
            ui.bg_active = 0xe9ecef;
            ui.bg_secondary = 0xf4f5f7;
            ui.bg_elevated = 0xffffff;
            ui.bg_sunken = 0xf3f4f6;
            ui.text = 0x24292f;
            ui.text_muted = 0x6b7280;
            ui.text_secondary = 0x4b5563;
            ui.text_heading = 0x0f1419;
            ui.border = 0xe1e4e8;
            ui.border_strong = 0xc6cbd1;
            ui.divider = 0xebedf0;
            ui.accent = 0x007acc;
            ui.accent_hover = 0x0062a3;
            ui.accent_text = 0xffffff;
            ui.accent_secondary = 0x6b7280;
            ui.success = 0x107c10;
            ui.warning = 0x7a6f00;
            ui.error = 0xcd3131;
            ui.info = 0x0451a5;
        }
        "solarized-light" => {
            ui.bg = 0xfdf6e3;
            ui.bg_panel = 0xeee8d5;
            ui.bg_card = 0xf8f1de;
            ui.bg_hover = 0xe5decb;
            ui.bg_active = 0xded7c4;
            ui.bg_secondary = 0xf4edda;
            ui.bg_elevated = 0xfffbeb;
            ui.bg_sunken = 0xe7e0cd;
            ui.text = 0x586e75;
            ui.text_muted = 0x657b83;
            ui.text_secondary = 0x657b83;
            ui.text_heading = 0x073642;
            ui.border = 0xd8d1bd;
            ui.border_strong = 0xb8b09a;
            ui.divider = 0xe2dbc8;
            ui.accent = 0x268bd2;
            ui.accent_hover = 0x1b6f9f;
            ui.accent_text = 0xffffff;
            ui.accent_secondary = 0x657b83;
            ui.success = 0x6b7900;
            ui.warning = 0x8a6700;
            ui.error = 0xc52b2a;
            ui.info = 0x1b6f9f;
        }
        _ => {}
    }
    ui
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_33_builtin_themes_meet_contrast_requirements() {
        assert_eq!(BUILT_IN_THEMES.len(), 33);
        for theme in BUILT_IN_THEMES {
            let ui = resolve_builtin_ui(*theme);
            assert!(
                color_contrast_ratio(ui.text, ui.bg) >= 4.5,
                "{} text/bg contrast too low",
                theme.id
            );
            assert!(
                color_contrast_ratio(ui.accent_text, ui.accent) >= 4.5,
                "{} accent_text/accent contrast too low",
                theme.id
            );
            assert!(
                color_contrast_ratio(ui.error, ui.bg) >= 3.0,
                "{} error/bg contrast too low",
                theme.id
            );
        }
    }

    #[test]
    fn custom_theme_roundtrips_json() {
        let base = builtin_theme_by_id("tokyo-night");
        let custom = CustomThemeDef {
            id: "custom-midnight".into(),
            name: "Midnight Custom".into(),
            is_light: false,
            terminal: base.terminal,
            ui: None,
        };
        let json = serde_json::to_string(&custom).unwrap();
        let parsed: CustomThemeDef = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, custom);
        assert!(!parsed.resolved_ui().is_light());
    }
}
