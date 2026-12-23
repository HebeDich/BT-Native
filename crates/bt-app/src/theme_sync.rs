//! Synchronizes OxideTerm's 33 built-in & custom `OxideThemeTokens` into `gpui-kit`'s global `Theme`.
//!
//! Enforces OxideTerm's "Quiet Precision Instrument" design tokens:
//! - Unified monochrome canvas (`2B`) with neutral surface stepping (`bg`, `bg_panel`, `bg_sunken`, `bg_hover`, `bg_active`)
//! - Flat-at-rest (`Z = 0` shadow disabled on in-plane controls)
//! - Calibrated border radius, UI font family/size, and monospace font family/size

use bt_core::theme::mix;
use bt_core::{AppSettings, OxideThemeTokens, OxideUiColors};
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::{App, Hsla, Window, px, rgb};

fn hex_hsla(color: u32) -> Hsla {
    rgb(color).into()
}

/// Applies OxideTerm's resolved `OxideThemeTokens` to the global `gpui-kit` `Theme`,
/// refreshing every open window immediately.
pub fn apply_oxide_theme_to_gpui(
    settings: &AppSettings,
    window: Option<&mut Window>,
    cx: &mut App,
) -> OxideThemeTokens {
    let tokens = settings.resolve_theme_tokens();
    let mode = if tokens.ui.is_light() {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };

    // First switch base mode (so default syntax highlight theme & dark/light flags align)
    Theme::change(mode, window, cx);

    // Then project all OxideTerm semantic tokens onto gpui-kit ThemeColor + typography + radii
    let ui = tokens.ui;
    let ui_font = settings.ui_font_family.trim().to_string();
    let mono_font = settings.terminal_font_family.trim().to_string();
    let ui_font_size = tokens.ui_font_size;
    let mono_font_size = settings.terminal_font_size.clamp(10.0, 28.0);
    let radius = tokens.border_radius.clamp(0.0, 16.0);

    Theme::update(cx, |theme| {
        apply_ui_colors_to_theme(theme, ui);
        theme.radius = px(radius);
        theme.radius_lg = px((radius + 2.0).min(18.0));
        theme.shadow = false; // OxideTerm Flat-At-Rest rule (Z = 0)
        theme.font_size = px(ui_font_size);
        theme.mono_font_size = px(mono_font_size);
        if !ui_font.is_empty() {
            theme.font_family = ui_font.into();
        }
        if !mono_font.is_empty() {
            theme.mono_font_family = mono_font.into();
        }
    });

    tokens
}

fn apply_ui_colors_to_theme(theme: &mut Theme, ui: OxideUiColors) {
    let bg = hex_hsla(ui.bg);
    let bg_panel = hex_hsla(ui.bg_panel);
    let bg_card = hex_hsla(ui.bg_card);
    let bg_hover = hex_hsla(ui.bg_hover);
    let bg_active = hex_hsla(ui.bg_active);
    let bg_sunken = hex_hsla(ui.bg_sunken);
    let bg_elevated = hex_hsla(ui.bg_elevated);
    let text = hex_hsla(ui.text);
    let text_muted = hex_hsla(ui.text_muted);
    let border = hex_hsla(ui.border);
    let border_strong = hex_hsla(ui.border_strong);
    let accent = hex_hsla(ui.accent);
    let accent_hover = hex_hsla(ui.accent_hover);
    let accent_active = hex_hsla(mix(ui.accent_hover, ui.bg, 0.85));
    let accent_text = hex_hsla(ui.accent_text);
    let success = hex_hsla(ui.success);
    let warning = hex_hsla(ui.warning);
    let error = hex_hsla(ui.error);
    let info = hex_hsla(ui.info);
    let shell_bg = hex_hsla(ui.shell_bg());

    let c = &mut theme.colors;
    c.background = bg;
    c.foreground = text;
    c.border = border;
    c.input = border;
    c.ring = accent;
    c.caret = accent;
    c.selection = accent.opacity(0.28);

    // Unified monochrome shell & rails (OxideTerm 1A / 2B)
    c.title_bar = shell_bg;
    c.title_bar_border = border;
    c.status_bar = shell_bg;
    c.status_bar_border = border;
    c.sidebar = shell_bg;
    c.sidebar_foreground = text;
    c.sidebar_border = border;
    c.sidebar_accent = bg_hover;
    c.sidebar_accent_foreground = text;
    c.sidebar_primary = accent;
    c.sidebar_primary_foreground = accent_text;

    // Neutral stepping: secondary, muted, popover, tabs, lists, tables
    c.secondary = bg_panel;
    c.secondary_foreground = text;
    c.secondary_hover = bg_hover;
    c.secondary_active = bg_active;
    c.muted = bg_sunken;
    c.muted_foreground = text_muted;
    c.accent = bg_hover;
    c.accent_foreground = text;
    c.popover = bg_elevated;
    c.popover_foreground = text;
    c.group_box = bg_card;
    c.group_box_foreground = text;

    // Primary CTA buttons use OxideTerm accent
    c.primary = accent;
    c.primary_foreground = accent_text;
    c.primary_hover = accent_hover;
    c.primary_active = accent_active;
    c.button_primary = accent;
    c.button_primary_foreground = accent_text;
    c.button_primary_hover = accent_hover;
    c.button_primary_active = accent_active;

    // Outline / Ghost / Secondary buttons
    c.button = bg_panel;
    c.button_foreground = text;
    c.button_hover = bg_hover;
    c.button_active = bg_active;
    c.button_secondary = bg_panel;
    c.button_secondary_foreground = text;
    c.button_secondary_hover = bg_hover;
    c.button_secondary_active = bg_active;

    // Tabs (flush OxideTerm tabs)
    c.tab_bar = shell_bg;
    c.tab_bar_segmented = bg_sunken;
    c.tab = shell_bg;
    c.tab_foreground = text_muted;
    c.tab_active = bg;
    c.tab_active_foreground = text;

    // Lists & Tables
    c.list = bg;
    c.list_head = bg_panel;
    c.list_even = bg_card;
    c.list_hover = bg_hover;
    c.list_active = accent.opacity(0.14);
    c.list_active_border = accent;
    c.list_highlight_foreground = accent;
    c.table = bg;
    c.table_head = bg_panel;
    c.table_head_foreground = text_muted;
    c.table_even = bg_card;
    c.table_hover = bg_hover;
    c.table_active = accent.opacity(0.14);
    c.table_active_border = accent;
    c.table_row_border = border;

    // Scrollbar & Links & Progress
    c.scrollbar = bg.opacity(0.0);
    c.scrollbar_thumb = text_muted.opacity(0.32);
    c.scrollbar_thumb_hover = text_muted.opacity(0.55);
    c.link = info;
    c.link_hover = accent;
    c.link_active = accent_hover;
    c.progress_bar = accent;
    c.slider_bar = accent;
    c.slider_thumb = text;
    c.switch = border_strong;
    c.switch_thumb = text;
    c.drag_border = accent;
    c.drop_target = accent.opacity(0.18);

    // Semantic statuses
    c.success = success;
    c.success_hover = success.opacity(0.88);
    c.success_active = success.opacity(0.76);
    c.success_foreground = accent_text;
    c.button_success = success;
    c.button_success_hover = success.opacity(0.88);
    c.button_success_active = success.opacity(0.76);
    c.button_success_foreground = accent_text;

    c.warning = warning;
    c.warning_hover = warning.opacity(0.88);
    c.warning_active = warning.opacity(0.76);
    c.warning_foreground = hex_hsla(0x111111);
    c.button_warning = warning;
    c.button_warning_hover = warning.opacity(0.88);
    c.button_warning_active = warning.opacity(0.76);
    c.button_warning_foreground = hex_hsla(0x111111);

    c.danger = error;
    c.danger_hover = error.opacity(0.88);
    c.danger_active = error.opacity(0.76);
    c.danger_foreground = hex_hsla(0xffffff);
    c.button_danger = error;
    c.button_danger_hover = error.opacity(0.88);
    c.button_danger_active = error.opacity(0.76);
    c.button_danger_foreground = hex_hsla(0xffffff);

    c.info = info;
    c.info_hover = info.opacity(0.88);
    c.info_active = info.opacity(0.76);
    c.info_foreground = accent_text;
    c.button_info = info;
    c.button_info_hover = info.opacity(0.88);
    c.button_info_active = info.opacity(0.76);
    c.button_info_foreground = accent_text;
}
