//! Synchronizes OxideTerm's 33 built-in & custom `OxideThemeTokens` into `gpui-kit`'s global `Theme`.
//!
//! Enforces OxideTerm's "Quiet Precision Instrument" design tokens:
//! - Unified monochrome canvas (`2B`) with neutral surface stepping (`bg`, `bg_panel`, `bg_sunken`, `bg_hover`, `bg_active`)
//! - Flat-at-rest (`Z = 0` shadow disabled on in-plane controls)
//! - Calibrated border radius, UI font family/size, and monospace font family/size

use std::time::Duration;

use bt_core::theme::mix;
use bt_core::{AppSettings, OxideThemeTokens, OxideUiColors, UiMotionProfile};
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::{App, Hsla, Window, px, rems, rgb};

fn hex_hsla(color: u32) -> Hsla {
    rgb(color).into()
}

/// Computes GPUI root `rem_size` from OxideTerm's `ui_font_size` (13px baseline -> 16px rem).
/// GPUI's `.text_xs()`, `.text_sm()`, `.text_base()`, `.text_lg()` and spacing utilities all scale
/// directly from `window.rem_size()`, so updating it makes `A-` / `A+` resize the entire UI immediately.
pub fn compute_window_rem_px(settings: &AppSettings) -> f32 {
    let base = settings.ui_font_size.clamp(11.0, 20.0);
    let density_delta = match settings.ui_density {
        bt_core::UiDensityProfile::Compact => -0.5,
        bt_core::UiDensityProfile::Comfortable => 0.0,
        bt_core::UiDensityProfile::Spacious => 0.5,
    };
    (((base / 13.0) * 16.0) + density_delta).clamp(12.5, 25.0)
}

/// Applies OxideTerm's resolved `OxideThemeTokens` to the global `gpui-kit` `Theme`,
/// updates the window's root `rem_size` so `A-` / `A+` UI font scaling takes effect immediately,
/// and refreshes every open window.
pub fn apply_oxide_theme_to_gpui(
    settings: &AppSettings,
    mut window: Option<&mut Window>,
    cx: &mut App,
) -> OxideThemeTokens {
    let tokens = settings.resolve_theme_tokens();
    let mode = if tokens.ui.is_light() {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };

    // First switch base mode (so default syntax highlight theme & dark/light flags align)
    Theme::change(mode, window.as_deref_mut(), cx);

    // Then project all OxideTerm semantic tokens onto gpui-kit ThemeColor + typography + radii
    let ui = tokens.ui;
    let ui_font = settings.ui_font_family.trim().to_string();
    let mono_font = settings.terminal_font_family.trim().to_string();
    let rem_px = compute_window_rem_px(settings);
    let mono_font_size = settings.terminal_font_size.clamp(10.0, 28.0);
    let radius = tokens.border_radius.clamp(0.0, 16.0);
    let motion_profile = settings.animation_speed;

    Theme::update(cx, |theme| {
        apply_ui_colors_to_theme(theme, ui);
        theme.radius = px(radius);
        theme.radius_lg = px((radius + 2.0).min(18.0));
        theme.shadow = false; // OxideTerm Flat-At-Rest rule (Z = 0)
        // gpui-component's RootPlugin::prepare calls `window.set_rem_size(cx.theme().font_size)` every frame!
        // Setting `theme.font_size = px(rem_px)` keeps Root, tooltips, dialogs, buttons, inputs,
        // and all `.text_xs()/.text_sm()/.text_base()` labels 100% aligned with A- / A+.
        theme.font_size = px(rem_px);
        theme.mono_font_size = px(mono_font_size);
        apply_motion_profile(&mut theme.motion, motion_profile);
        if !ui_font.is_empty() {
            theme.font_family = ui_font.into();
        }
        if !mono_font.is_empty() {
            theme.mono_font_family = mono_font.into();
        }
    });

    // Apply GPUI root rem_size immediately and refresh open windows
    if let Some(w) = window {
        w.set_rem_size(px(rem_px));
        w.refresh();
    } else {
        for handle in cx.windows() {
            let _ = handle.update(cx, |_, w, _| {
                w.set_rem_size(px(rem_px));
                w.refresh();
            });
        }
    }

    tokens
}

pub fn apply_motion_profile(
    motion: &mut gpui_kit::component::theme::MotionTokens,
    profile: UiMotionProfile,
) {
    match profile {
        UiMotionProfile::Off => {
            motion.duration_fast = Duration::ZERO;
            motion.duration_normal = Duration::ZERO;
            motion.duration_slow = Duration::ZERO;
            motion.distance_short = rems(0.0);
            motion.distance_medium = rems(0.0);
        }
        UiMotionProfile::Reduced => {
            motion.duration_fast = Duration::from_millis(60);
            motion.duration_normal = Duration::from_millis(90);
            motion.duration_slow = Duration::from_millis(140);
            motion.distance_short = rems(0.125);
            motion.distance_medium = rems(0.25);
        }
        UiMotionProfile::Normal => {
            motion.duration_fast = Duration::from_millis(120);
            motion.duration_normal = Duration::from_millis(180);
            motion.duration_slow = Duration::from_millis(280);
            motion.distance_short = rems(0.25);
            motion.distance_medium = rems(0.5);
        }
        UiMotionProfile::Fast => {
            motion.duration_fast = Duration::from_millis(70);
            motion.duration_normal = Duration::from_millis(110);
            motion.duration_slow = Duration::from_millis(170);
            motion.distance_short = rems(0.25);
            motion.distance_medium = rems(0.5);
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_font_size_controls_window_rem_size_monotonically() {
        let mut s = AppSettings::default();
        s.ui_density = bt_core::UiDensityProfile::Comfortable;
        s.ui_font_size = 13.0;
        let rem_default = compute_window_rem_px(&s);
        assert!((rem_default - 16.0).abs() < 0.01);

        s.ui_font_size = 12.0;
        let rem_smaller = compute_window_rem_px(&s);
        assert!(rem_smaller < rem_default);

        s.ui_font_size = 16.0;
        let rem_larger = compute_window_rem_px(&s);
        assert!(rem_larger > rem_default);

        s.ui_density = bt_core::UiDensityProfile::Compact;
        assert!(compute_window_rem_px(&s) < rem_larger);
    }

    #[test]
    fn motion_profile_updates_theme_durations() {
        let mut m = gpui_kit::component::theme::MotionTokens::default();
        apply_motion_profile(&mut m, UiMotionProfile::Off);
        assert_eq!(m.duration_normal, Duration::ZERO);
        apply_motion_profile(&mut m, UiMotionProfile::Fast);
        assert!(m.duration_normal > Duration::ZERO && m.duration_normal < Duration::from_millis(180));
        apply_motion_profile(&mut m, UiMotionProfile::Normal);
        assert_eq!(m.duration_normal, Duration::from_millis(180));
    }
}
