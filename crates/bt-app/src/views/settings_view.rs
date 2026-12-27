//! Recordings Audit Center, OxideTerm Extension Registry, and Full Categorized OxideTerm Settings:
//! - Appearance: 33 built-in themes + independent Light/Dark App & Terminal schemes + live preview + custom theme JSON import/export + Density / Border Radius / UI Font / Motion / Zen Mode
//! - Terminal: Font Family/CJK/Weight/Size/LineHeight/Spacing/Padding, Cursor Style & Blink, Scrollback, Visual Bell, Bloom/CRT, Command Marks & Folding, Paste Protection, Smart Copy, Right-Click Action, Backspace/Delete, Session Logging
//! - Highlight & Triggers: Semantic Output Highlighting rules + Automated Regex/Literal Trigger rules
//! - Mini IDE: Auto Save, Word Wrap, Show Hidden Files, Editor Font Size override
//! - Security & Cloud Sync + General (Language, Tray, Updater, Custom RDP)

use bt_core::{
    AppearanceMode, BUILT_IN_THEMES, BUILTIN_LANGUAGES, KnownHostPolicy, SshAlgorithmMode,
    TerminalBackspaceSeq, TerminalBellStyle, TerminalCursorStyle, TerminalDeleteSeq,
    TerminalRightClickAction, TriggerMatchMode, UiDensityProfile, UiMotionProfile,
    WallpaperSizing, default_terminal_highlight_rules, is_theme_light, theme_display_name,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    Window, div, px, rgb,
};

use crate::state::{ConfirmAction, SettingsSubTab};
use crate::tray::SystemTray;
use crate::workspace::MainWorkspace;

impl MainWorkspace {
    pub fn render_recordings_view(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let recordings = self.recordings.clone();

        v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_base()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(format!("终端录像审计 ({})", recordings.len())),
                    )
                    .child(
                        Button::new("btn-reload-recs")
                            .outline()
                            .small()
                            .icon(IconName::RefreshCw)
                            .label("刷新列表")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reload_recordings(cx);
                            })),
                    ),
            )
            .child(
                div()
                    .id("recordings-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(if recordings.is_empty() {
                        v_flex()
                            .w_full()
                            .py_16()
                            .items_center()
                            .justify_center()
                            .gap_2p5()
                            .child(
                                div()
                                    .size(px(48.0))
                                    .rounded_full()
                                    .bg(theme.secondary)
                                    .border_1()
                                    .border_color(theme.border)
                                    .text_color(theme.muted_foreground)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(IconName::Video),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child("暂无会话录像"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("打开 SSH 终端并在右侧「会话录像」或底部工具栏开启录制后将自动归档在此。"),
                            )
                            .into_any_element()
                    } else {
                        v_flex()
                            .gap_2()
                            .children(recordings.into_iter().map(|r| {
                                let rid = r.record_id;
                                let path = r.filename.clone();
                                let start_str = chrono::DateTime::from_timestamp(r.start_time, 0)
                                    .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
                                    .unwrap_or_else(|| r.start_time.to_string());
                                h_flex()
                                    .p_3()
                                    .rounded(px(6.0))
                                    .bg(theme.background)
                                    .border_1()
                                    .border_color(theme.border)
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        v_flex()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_semibold()
                                                    .text_color(theme.foreground)
                                                    .child(format!("{} · {}", r.ssh_user, start_str)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child(path.clone()),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .child(
                                                Button::new(format!("play-rec-{rid}"))
                                                    .primary()
                                                    .xsmall()
                                                    .icon(IconName::Play)
                                                    .label("GPU 终端回放")
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.open_recording_replay_tab(
                                                            rid,
                                                            path.clone(),
                                                            window,
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child({
                                                let rec_label = format!("{} · {}", r.ssh_user, start_str);
                                                Button::new(format!("del-rec-{rid}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Trash)
                                                    .tooltip("删除录像")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.request_confirm(
                                                            ConfirmAction::DeleteRecording {
                                                                id: rid,
                                                                label: rec_label.clone(),
                                                            },
                                                            cx,
                                                        );
                                                    }))
                                            }),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
    }

    pub fn render_extensions_view(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let exts = self.services.registry.list_extensions();

        v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_base()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child("模块与 OxideTerm 引擎能力"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("已原生集成 OxideTerm 33 套主题外观引擎、16 窗格分屏 GPU 终端、语义高亮与触发器、广播同步及远程 Mini IDE。"),
                    ),
            )
            .child(
                div()
                    .id("exts-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(
                        v_flex().gap_2().children(exts.into_iter().map(|ext| {
                            let badge = if ext.enabled { "已启用" } else { "预留插槽" };
                            let badge_color = if ext.enabled {
                                theme.success
                            } else {
                                theme.muted_foreground
                            };
                            v_flex()
                                .p_3()
                                .gap_1()
                                .rounded(px(6.0))
                                .bg(theme.background)
                                .border_1()
                                .border_color(theme.border)
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .items_center()
                                        .child(
                                            h_flex()
                                                .gap_2()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .font_semibold()
                                                        .text_color(theme.foreground)
                                                        .child(ext.name),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(theme.muted_foreground)
                                                        .child(format!("v{}", ext.version)),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .px_2()
                                                .py_0p5()
                                                .rounded(px(4.0))
                                                .bg(theme.secondary)
                                                .text_xs()
                                                .text_color(badge_color)
                                                .child(badge),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(ext.description),
                                )
                        })),
                    ),
            )
    }

    /// Categorized OxideTerm Settings Workbench (`外观`, `终端`, `高亮与触发`, `IDE (Mini)`, `安全与云同步`, `常规`).
    pub fn render_settings_view(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let active_tab = self.settings_sub_tab;

        let nav_items: &[(SettingsSubTab, IconName, &str)] = &[
            (SettingsSubTab::Appearance, IconName::Palette, "外观与主题"),
            (SettingsSubTab::Terminal, IconName::Terminal, "终端与输入"),
            (SettingsSubTab::HighlightTriggers, IconName::Zap, "高亮与触发器"),
            (SettingsSubTab::MiniIde, IconName::Code, "IDE (Mini)"),
            (SettingsSubTab::SecuritySync, IconName::Shield, "锁屏与云同步"),
            (SettingsSubTab::VaultAi, IconName::KeyRound, "AI / OTP / 密钥 / 同步"),
            (SettingsSubTab::General, IconName::Settings, "常规与更新"),
        ];

        h_flex()
            .size_full()
            .overflow_hidden()
            // Left OxideTerm settings navigation sidebar
            .child(
                v_flex()
                    .w(px(196.0))
                    .h_full()
                    .flex_shrink_0()
                    .p_2()
                    .gap_1()
                    .bg(theme.sidebar)
                    .border_r_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .px_2()
                            .py_1p5()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.muted_foreground)
                            .child(format!("设置 · v{}", env!("CARGO_PKG_VERSION"))),
                    )
                    .children(nav_items.iter().map(|&(tab, icon, label)| {
                        let selected = active_tab == tab;
                        h_flex()
                            .id(format!("set-nav-{:?}", tab))
                            .h(px(32.0))
                            .px_2p5()
                            .gap_2()
                            .rounded(px(6.0))
                            .items_center()
                            .bg(if selected {
                                theme.list_active
                            } else {
                                theme.sidebar
                            })
                            .text_color(if selected {
                                theme.foreground
                            } else {
                                theme.muted_foreground
                            })
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.list_hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.settings_sub_tab = tab;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_color(if selected {
                                        theme.primary
                                    } else {
                                        theme.muted_foreground
                                    })
                                    .child(icon),
                            )
                            .child(div().text_xs().font_medium().child(label))
                    })),
            )
            // Right scrollable settings content
            .child(
                div()
                    .id("settings-scroll")
                    .flex_1()
                    .h_full()
                    .overflow_y_scroll()
                    .p_5()
                    .child(
                        v_flex().max_w(px(820.0)).gap_4().child(match active_tab {
                            SettingsSubTab::Appearance => {
                                self.render_appearance_settings_page(cx).into_any_element()
                            }
                            SettingsSubTab::Terminal => {
                                self.render_terminal_settings_page(cx).into_any_element()
                            }
                            SettingsSubTab::HighlightTriggers => {
                                self.render_highlight_triggers_page(cx).into_any_element()
                            }
                            SettingsSubTab::MiniIde => {
                                self.render_ide_settings_page(cx).into_any_element()
                            }
                            SettingsSubTab::SecuritySync => {
                                self.render_security_sync_settings_page(cx).into_any_element()
                            }
                            SettingsSubTab::VaultAi => self.render_vault_ai_settings_page(cx),
                            SettingsSubTab::General => {
                                self.render_general_settings_page(cx).into_any_element()
                            }
                        }),
                    ),
            )
    }

    // -------------------------------------------------------------------------
    // 1. Appearance Settings (33 Built-in OxideTerm Themes + Density + Radius + Zen)
    // -------------------------------------------------------------------------

    fn render_appearance_settings_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let s = self.settings.clone();
        let edit_dark = self.appearance_edit_dark;
        let tokens = s.resolve_theme_tokens();
        let t_pal = tokens.terminal;
        let active_app_id = if edit_dark {
            s.app_theme_dark.clone()
        } else {
            s.app_theme_light.clone()
        };
        let active_term_id = if edit_dark {
            s.terminal_theme_dark.clone()
        } else {
            s.terminal_theme_light.clone()
        };

        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(div().text_base().font_semibold().child("外观与主题 (OxideTerm Quiet Precision)"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("内置全套 33 款 OxideTerm 浅色与深色主题，支持独立配置应用界面主题与终端配色，并支持自定义主题 JSON 导入导出。"),
                    ),
            )
            // Live Theme Preview Card
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded(px(8.0))
                    .bg(rgb(t_pal.background))
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(div().size(px(10.0)).rounded_full().bg(rgb(t_pal.red)))
                                    .child(div().size(px(10.0)).rounded_full().bg(rgb(t_pal.yellow)))
                                    .child(div().size(px(10.0)).rounded_full().bg(rgb(t_pal.green)))
                                    .child(
                                        div()
                                            .pl_2()
                                            .font_family(theme.mono_font_family.clone())
                                            .text_xs()
                                            .text_color(rgb(t_pal.foreground))
                                            .child(format!(
                                                "应用: {}  ·  终端: {}",
                                                theme_display_name(s.active_app_theme_id(), &s.custom_themes),
                                                theme_display_name(s.active_terminal_theme_id(), &s.custom_themes),
                                            )),
                                    ),
                            )
                            .child(
                                h_flex().gap_1().children(
                                    [
                                        t_pal.red,
                                        t_pal.green,
                                        t_pal.yellow,
                                        t_pal.blue,
                                        t_pal.magenta,
                                        t_pal.cyan,
                                        t_pal.cursor,
                                    ]
                                    .into_iter()
                                    .map(|c| div().size(px(11.0)).rounded_full().bg(rgb(c))),
                                ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .child(div().text_color(rgb(t_pal.green)).child("demo@prod-01"))
                            .child(div().text_color(rgb(t_pal.blue)).child("~/deploy"))
                            .child(div().text_color(rgb(t_pal.foreground)).child("$ systemctl status nginx"))
                            .child(div().w(px(7.0)).h(px(14.0)).bg(rgb(t_pal.cursor))),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .child(div().text_color(rgb(t_pal.bright_green)).child("● active (running)"))
                            .child(div().text_color(rgb(t_pal.cyan)).child("192.168.1.10:443"))
                            .child(div().text_color(rgb(t_pal.yellow)).child("uptime 42d")),
                    ),
            )
            // Mode & Scheme selector
            .child(
                v_flex()
                    .p_3()
                    .gap_2p5()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_xs().font_semibold().child("明暗外观模式"))
                            .child(
                                h_flex().gap_1().children(
                                    [
                                        (AppearanceMode::Light, "固定浅色"),
                                        (AppearanceMode::Dark, "固定深色"),
                                        (AppearanceMode::FollowSystem, "跟随系统"),
                                    ]
                                    .into_iter()
                                    .map(|(mode, lbl)| {
                                        let active = s.appearance_mode == mode;
                                        Button::new(format!("app-mode-{:?}", mode))
                                            .xsmall()
                                            .when(active, |b| b.primary())
                                            .when(!active, |b| b.outline())
                                            .label(lbl)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.set_appearance_mode(mode, window, cx);
                                            }))
                                    }),
                                ),
                            ),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_xs().font_semibold().child("编辑配色方案"))
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("scheme-ed-light")
                                            .xsmall()
                                            .when(!edit_dark, |b| b.primary())
                                            .when(edit_dark, |b| b.outline())
                                            .icon(IconName::Sun)
                                            .label("浅色方案")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.appearance_edit_dark = false;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("scheme-ed-dark")
                                            .xsmall()
                                            .when(edit_dark, |b| b.primary())
                                            .when(!edit_dark, |b| b.outline())
                                            .icon(IconName::Moon)
                                            .label("深色方案")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.appearance_edit_dark = true;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("theme-import-json")
                                            .outline()
                                            .xsmall()
                                            .icon(IconName::Upload)
                                            .label("导入主题 JSON")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.import_custom_theme_dialog(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("theme-export-json")
                                            .outline()
                                            .xsmall()
                                            .icon(IconName::Download)
                                            .label("导出当前主题")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.export_current_theme_dialog(cx);
                                            })),
                                    ),
                            ),
                    ),
            )
            // Application Theme Picker (All 33 built-in + custom)
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div().text_xs().font_semibold().child(format!(
                                    "应用界面主题（{}）",
                                    if edit_dark { "深色方案" } else { "浅色方案" }
                                )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(theme_display_name(&active_app_id, &s.custom_themes)),
                            ),
                    )
                    .child(
                        h_flex().gap_1p5().flex_wrap().children(
                            BUILT_IN_THEMES.iter().map(|bt| {
                                let tid = bt.id.to_string();
                                let selected = active_app_id == bt.id;
                                let is_light = is_theme_light(bt.id, &[]);
                                h_flex()
                                    .id(format!("pick-app-th-{}", bt.id))
                                    .px_2()
                                    .py_1()
                                    .gap_1p5()
                                    .rounded(px(5.0))
                                    .items_center()
                                    .bg(if selected {
                                        theme.list_active
                                    } else {
                                        theme.background
                                    })
                                    .border_1()
                                    .border_color(if selected {
                                        theme.primary
                                    } else {
                                        theme.border
                                    })
                                    .cursor_pointer()
                                    .hover(|st| st.bg(theme.list_hover))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.set_scheme_app_theme(edit_dark, &tid, window, cx);
                                    }))
                                    .child(
                                        div()
                                            .size(px(10.0))
                                            .rounded_full()
                                            .bg(rgb(bt.terminal.background))
                                            .border_1()
                                            .border_color(rgb(bt.terminal.cursor)),
                                    )
                                    .child(
                                        div()
                                            .size(px(8.0))
                                            .rounded_full()
                                            .bg(rgb(bt.terminal.cursor)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.foreground)
                                            .child(format!(
                                                "{}{}",
                                                bt.display_name,
                                                if is_light { " ☀" } else { "" }
                                            )),
                                    )
                            }),
                        ),
                    ),
            )
            // Independent Terminal Theme Picker (All 33 built-in + custom)
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div().text_xs().font_semibold().child(format!(
                                    "终端配色主题（{}）",
                                    if edit_dark { "深色方案" } else { "浅色方案" }
                                )),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(theme_display_name(
                                                &active_term_id,
                                                &s.custom_themes,
                                            )),
                                    )
                                    .child({
                                        let sync_id = active_app_id.clone();
                                        Button::new("sync-term-to-app")
                                            .outline()
                                            .xsmall()
                                            .label("跟随应用主题")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.set_scheme_terminal_theme(
                                                    edit_dark, &sync_id, window, cx,
                                                );
                                            }))
                                    }),
                            ),
                    )
                    .child(
                        h_flex().gap_1p5().flex_wrap().children(
                            BUILT_IN_THEMES.iter().map(|bt| {
                                let tid = bt.id.to_string();
                                let selected = active_term_id == bt.id;
                                h_flex()
                                    .id(format!("pick-term-th-{}", bt.id))
                                    .px_2()
                                    .py_1()
                                    .gap_1p5()
                                    .rounded(px(5.0))
                                    .items_center()
                                    .bg(if selected {
                                        theme.list_active
                                    } else {
                                        theme.background
                                    })
                                    .border_1()
                                    .border_color(if selected {
                                        theme.primary
                                    } else {
                                        theme.border
                                    })
                                    .cursor_pointer()
                                    .hover(|st| st.bg(theme.list_hover))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.set_scheme_terminal_theme(edit_dark, &tid, window, cx);
                                    }))
                                    .child(
                                        div()
                                            .size(px(10.0))
                                            .rounded_full()
                                            .bg(rgb(bt.terminal.background))
                                            .border_1()
                                            .border_color(rgb(bt.terminal.green)),
                                    )
                                    .child(div().text_xs().child(bt.display_name))
                            }),
                        ),
                    ),
            )
            // Layout, Density, Radius, Font Size, Motion & Zen Mode
            .child(
                v_flex()
                    .p_3()
                    .gap_2p5()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(div().text_xs().font_semibold().child("布局、密度、圆角与动效"))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_xs().text_color(theme.muted_foreground).child("界面密度"))
                            .child(h_flex().gap_1().children(
                                [
                                    UiDensityProfile::Compact,
                                    UiDensityProfile::Comfortable,
                                    UiDensityProfile::Spacious,
                                ]
                                .into_iter()
                                .map(|d| {
                                    let active = s.ui_density == d;
                                    Button::new(format!("den-{:?}", d))
                                        .xsmall()
                                        .when(active, |b| b.primary())
                                        .when(!active, |b| b.outline())
                                        .label(d.label())
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.settings.ui_density = d;
                                            this.apply_appearance_settings(Some(window), cx);
                                        }))
                                }),
                            )),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!("控件圆角半径 ({:.0} px)", s.border_radius)),
                            )
                            .child(h_flex().gap_1().children([0.0f32, 4.0, 6.0, 8.0, 12.0].into_iter().map(
                                |r| {
                                    let active = (s.border_radius - r).abs() < 0.5;
                                    Button::new(format!("rad-{}", r as u32))
                                        .xsmall()
                                        .when(active, |b| b.primary())
                                        .when(!active, |b| b.outline())
                                        .label(format!("{}px", r as u32))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.settings.border_radius = r;
                                            this.apply_appearance_settings(Some(window), cx);
                                        }))
                                },
                            ))),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!("界面文字大小 ({:.0} px)", s.ui_font_size)),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("uif-dec")
                                            .outline()
                                            .xsmall()
                                            .label("A-")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.settings.ui_font_size =
                                                    (this.settings.ui_font_size - 1.0).clamp(11.0, 20.0);
                                                this.apply_appearance_settings(Some(window), cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("uif-rst")
                                            .outline()
                                            .xsmall()
                                            .label(format!("{:.0}px", s.ui_font_size))
                                            .tooltip("当前界面文字大小，点击恢复默认 13px")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.settings.ui_font_size = 13.0;
                                                this.apply_appearance_settings(Some(window), cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("uif-inc")
                                            .outline()
                                            .xsmall()
                                            .label("A+")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.settings.ui_font_size =
                                                    (this.settings.ui_font_size + 1.0).clamp(11.0, 20.0);
                                                this.apply_appearance_settings(Some(window), cx);
                                            })),
                                    )
                                    .when((s.ui_font_size - 13.0).abs() > 0.1, |row| {
                                        row.child(
                                            Button::new("uif-reset-explicit")
                                                .ghost()
                                                .xsmall()
                                                .label("重置")
                                                .tooltip("恢复默认 13px")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.settings.ui_font_size = 13.0;
                                                    this.apply_appearance_settings(Some(window), cx);
                                                })),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_xs().text_color(theme.muted_foreground).child("动效速度"))
                            .child(h_flex().gap_1().children(
                                [
                                    UiMotionProfile::Off,
                                    UiMotionProfile::Reduced,
                                    UiMotionProfile::Normal,
                                    UiMotionProfile::Fast,
                                ]
                                .into_iter()
                                .map(|m| {
                                    let active = s.animation_speed == m;
                                    Button::new(format!("mot-{:?}", m))
                                        .xsmall()
                                        .when(active, |b| b.primary())
                                        .when(!active, |b| b.outline())
                                        .label(m.label())
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.settings.animation_speed = m;
                                            this.apply_appearance_settings(Some(window), cx);
                                        }))
                                }),
                            )),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("禅模式保留顶栏标签条 (Ctrl+Shift+Z)"),
                            )
                            .child(
                                Button::new("zen-keep-tab")
                                    .xsmall()
                                    .when(s.zen_mode_keep_tabbar, |b| b.primary())
                                    .when(!s.zen_mode_keep_tabbar, |b| b.outline())
                                    .label(if s.zen_mode_keep_tabbar { "已开启" } else { "已关闭" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings.zen_mode_keep_tabbar =
                                            !this.settings.zen_mode_keep_tabbar;
                                        let _ = this.services.db.save_settings(&this.settings);
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            // Custom Wallpaper & Transparency card
            .child(
                v_flex()
                    .p_3()
                    .gap_2p5()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_xs().font_semibold().child("自定义背景壁纸与内容透明度"))
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("wp-pick-file")
                                            .primary()
                                            .xsmall()
                                            .icon(IconName::Image)
                                            .label("选择壁纸图片...")
                                            .on_click(cx.listener(|_this, _, _, cx| {
                                                let rx = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
                                                    files: true,
                                                    directories: false,
                                                    multiple: false,
                                                    prompt: Some("选择背景壁纸图片 (PNG/JPG/WEBP)".into()),
                                                });
                                                cx.spawn(async move |this, cx| {
                                                    let Ok(Ok(Some(paths))) = rx.await else {
                                                        return;
                                                    };
                                                    let Some(p) = paths.into_iter().next() else {
                                                        return;
                                                    };
                                                    let _ = this.update(cx, |ws, cx| {
                                                        ws.settings.wallpaper_path =
                                                            p.to_string_lossy().into_owned();
                                                        let _ = ws.services.db.save_settings(&ws.settings);
                                                        ws.set_status("已更新工作区背景壁纸", cx);
                                                    });
                                                })
                                                .detach();
                                            })),
                                    )
                                    .when(!s.wallpaper_path.is_empty(), |row| {
                                        row.child(
                                            Button::new("wp-clear")
                                                .outline()
                                                .xsmall()
                                                .label("清除壁纸")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.settings.wallpaper_path.clear();
                                                    let _ = this.services.db.save_settings(&this.settings);
                                                    cx.notify();
                                                })),
                                        )
                                    }),
                            ),
                    )
                    .when(!s.wallpaper_path.is_empty(), |el| {
                        el.child(
                            div()
                                .font_family(theme.mono_font_family.clone())
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .truncate()
                                .child(format!("当前壁纸: {}", s.wallpaper_path)),
                        )
                    })
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_xs().text_color(theme.muted_foreground).child("壁纸填充方式"))
                            .child(h_flex().gap_1().children(
                                [
                                    WallpaperSizing::Cover,
                                    WallpaperSizing::Contain,
                                    WallpaperSizing::Stretch,
                                    WallpaperSizing::Tile,
                                ]
                                .into_iter()
                                .map(|sz| {
                                    let active = s.wallpaper_sizing == sz;
                                    Button::new(format!("wps-{:?}", sz))
                                        .xsmall()
                                        .when(active, |b| b.primary())
                                        .when(!active, |b| b.outline())
                                        .label(sz.label())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.settings.wallpaper_sizing = sz;
                                            let _ = this.services.db.save_settings(&this.settings);
                                            cx.notify();
                                        }))
                                }),
                            )),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!(
                                        "壁纸可见度 {:.0}% · 内容遮罩不透明度 {:.0}%",
                                        s.wallpaper_opacity * 100.0,
                                        s.wallpaper_content_opacity * 100.0
                                    )),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("wp-op-dec")
                                            .outline()
                                            .xsmall()
                                            .label("壁纸-")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings.wallpaper_opacity =
                                                    (this.settings.wallpaper_opacity - 0.05).clamp(0.05, 1.0);
                                                let _ = this.services.db.save_settings(&this.settings);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("wp-op-inc")
                                            .outline()
                                            .xsmall()
                                            .label("壁纸+")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings.wallpaper_opacity =
                                                    (this.settings.wallpaper_opacity + 0.05).clamp(0.05, 1.0);
                                                let _ = this.services.db.save_settings(&this.settings);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("ct-op-dec")
                                            .outline()
                                            .xsmall()
                                            .label("遮罩-")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings.wallpaper_content_opacity =
                                                    (this.settings.wallpaper_content_opacity - 0.05)
                                                        .clamp(0.50, 1.0);
                                                let _ = this.services.db.save_settings(&this.settings);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("ct-op-inc")
                                            .outline()
                                            .xsmall()
                                            .label("遮罩+")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings.wallpaper_content_opacity =
                                                    (this.settings.wallpaper_content_opacity + 0.05)
                                                        .clamp(0.50, 1.0);
                                                let _ = this.services.db.save_settings(&this.settings);
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    ),
            )
    }

    // -------------------------------------------------------------------------
    // 2. Terminal Settings (OxideTerm Display, Font, Cursor, Command Marks, Input, Logging)
    // -------------------------------------------------------------------------

    fn render_terminal_settings_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let s = self.settings.clone();

        let toggle_row = |id: &'static str,
                          title: &'static str,
                          hint: &'static str,
                          value: bool,
                          on_toggle: Box<dyn Fn(&mut MainWorkspace, &mut Context<MainWorkspace>)>,
                          cx: &mut Context<MainWorkspace>| {
            let theme = cx.theme().clone();
            h_flex()
                .justify_between()
                .items_center()
                .gap_3()
                .child(
                    v_flex()
                        .child(div().text_xs().font_medium().text_color(theme.foreground).child(title))
                        .child(div().text_xs().text_color(theme.muted_foreground).child(hint)),
                )
                .child(
                    Button::new(id)
                        .xsmall()
                        .when(value, |b| b.primary())
                        .when(!value, |b| b.outline())
                        .label(if value { "已开启" } else { "已关闭" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            on_toggle(this, cx);
                        })),
                )
        };

        v_flex()
            .gap_3()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(div().text_base().font_semibold().child("终端显示、光标、Shell 集成与输入"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("所有设置修改后立即同步到全部已打开的 GPU 终端窗格。"),
                    ),
            )
            // Font & Typography card
            .child(
                v_flex()
                    .p_3()
                    .gap_2p5()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(div().text_xs().font_semibold().child("字体与排版"))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_xs().text_color(theme.muted_foreground).child("等宽字体族"))
                            .child(h_flex().gap_1().flex_wrap().children(
                                [
                                    "Cascadia Mono",
                                    "Cascadia Code",
                                    "JetBrains Mono",
                                    "Consolas",
                                    "Courier New",
                                ]
                                .into_iter()
                                .map(|fam| {
                                    let active = s.terminal_font_family.eq_ignore_ascii_case(fam);
                                    Button::new(format!("tfam-{fam}"))
                                        .xsmall()
                                        .when(active, |b| b.primary())
                                        .when(!active, |b| b.outline())
                                        .label(fam)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_terminal_font_family(fam, cx);
                                        }))
                                }),
                            )),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_xs().text_color(theme.muted_foreground).child("CJK 回退字体"))
                            .child(h_flex().gap_1().flex_wrap().children(
                                [
                                    ("", "自动"),
                                    ("Microsoft YaHei UI", "微软雅黑"),
                                    ("SimSun", "宋体"),
                                    ("Noto Sans CJK SC", "思源黑体"),
                                ]
                                .into_iter()
                                .map(|(fam, lbl)| {
                                    let active = s.terminal_cjk_font_family == fam;
                                    Button::new(format!("tcjk-{lbl}"))
                                        .xsmall()
                                        .when(active, |b| b.primary())
                                        .when(!active, |b| b.outline())
                                        .label(lbl)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.settings.terminal_cjk_font_family = fam.to_string();
                                            this.apply_terminal_settings_to_all_views(cx);
                                            let _ = this.services.db.save_settings(&this.settings);
                                            cx.notify();
                                        }))
                                }),
                            )),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!(
                                        "字号 {:.0}px · 行高 {:.2} · 字重 {}",
                                        s.terminal_font_size, s.terminal_line_height, s.terminal_font_weight
                                    )),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("tfs-dec")
                                            .outline()
                                            .xsmall()
                                            .label("A-")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.adjust_terminal_font(-1.0, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("tfs-inc")
                                            .outline()
                                            .xsmall()
                                            .label("A+")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.adjust_terminal_font(1.0, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("tlh-dec")
                                            .outline()
                                            .xsmall()
                                            .label("行高-")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings.terminal_line_height =
                                                    (this.settings.terminal_line_height - 0.06).clamp(1.05, 2.0);
                                                this.apply_terminal_settings_to_all_views(cx);
                                                let _ = this.services.db.save_settings(&this.settings);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("tlh-inc")
                                            .outline()
                                            .xsmall()
                                            .label("行高+")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings.terminal_line_height =
                                                    (this.settings.terminal_line_height + 0.06).clamp(1.05, 2.0);
                                                this.apply_terminal_settings_to_all_views(cx);
                                                let _ = this.services.db.save_settings(&this.settings);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("tfw-cyc")
                                            .outline()
                                            .xsmall()
                                            .label(format!("字重 {}", s.terminal_font_weight))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings.terminal_font_weight = match this.settings.terminal_font_weight {
                                                    ..=399 => 400,
                                                    400..=499 => 500,
                                                    500..=599 => 600,
                                                    _ => 300,
                                                };
                                                this.apply_terminal_settings_to_all_views(cx);
                                                let _ = this.services.db.save_settings(&this.settings);
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    ),
            )
            // Cursor, Buffer & Display Effects card
            .child(
                v_flex()
                    .p_3()
                    .gap_2p5()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(div().text_xs().font_semibold().child("光标、缓冲区与视觉效果"))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_xs().text_color(theme.muted_foreground).child("光标样式"))
                            .child(h_flex().gap_1().children(
                                [
                                    TerminalCursorStyle::Block,
                                    TerminalCursorStyle::Underline,
                                    TerminalCursorStyle::Beam,
                                ]
                                .into_iter()
                                .map(|st| {
                                    let active = s.terminal_cursor_style == st;
                                    Button::new(format!("cur-{:?}", st))
                                        .xsmall()
                                        .when(active, |b| b.primary())
                                        .when(!active, |b| b.outline())
                                        .label(st.label())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.settings.terminal_cursor_style = st;
                                            this.apply_terminal_settings_to_all_views(cx);
                                            let _ = this.services.db.save_settings(&this.settings);
                                            cx.notify();
                                        }))
                                }),
                            )),
                    )
                    .child(toggle_row(
                        "t-cur-blink",
                        "光标闪烁",
                        "聚焦且空闲时以 530ms 节拍柔和闪烁",
                        s.terminal_cursor_blink,
                        Box::new(|this, cx| {
                            this.settings.terminal_cursor_blink = !this.settings.terminal_cursor_blink;
                            this.apply_terminal_settings_to_all_views(cx);
                            let _ = this.services.db.save_settings(&this.settings);
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!("回滚缓冲区上限 ({} 行)", s.terminal_scrollback)),
                            )
                            .child(h_flex().gap_1().children(
                                [5_000usize, 10_000, 30_000, 50_000].into_iter().map(|n| {
                                    let active = s.terminal_scrollback == n;
                                    Button::new(format!("tsb-{n}"))
                                        .xsmall()
                                        .when(active, |b| b.primary())
                                        .when(!active, |b| b.outline())
                                        .label(format!("{n}"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.settings.terminal_scrollback = n;
                                            let _ = this.services.db.save_settings(&this.settings);
                                            cx.notify();
                                        }))
                                }),
                            )),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_xs().text_color(theme.muted_foreground).child("终端响铃 (BEL) 提示"))
                            .child(h_flex().gap_1().children(
                                [
                                    TerminalBellStyle::Visual,
                                    TerminalBellStyle::TabHighlight,
                                    TerminalBellStyle::None,
                                ]
                                .into_iter()
                                .map(|bs| {
                                    let active = s.terminal_bell_style == bs;
                                    Button::new(format!("tbell-{:?}", bs))
                                        .xsmall()
                                        .when(active, |b| b.primary())
                                        .when(!active, |b| b.outline())
                                        .label(bs.label())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.settings.terminal_bell_style = bs;
                                            this.apply_terminal_settings_to_all_views(cx);
                                            let _ = this.services.db.save_settings(&this.settings);
                                            cx.notify();
                                        }))
                                }),
                            )),
                    )
                    .child(toggle_row(
                        "t-unread",
                        "后台标签有新输出时高亮提示",
                        "非活动终端标签收到输出时在顶栏显示状态圆点",
                        s.terminal_highlight_tab_on_output,
                        Box::new(|this, cx| {
                            this.settings.terminal_highlight_tab_on_output =
                                !this.settings.terminal_highlight_tab_on_output;
                            let _ = this.services.db.save_settings(&this.settings);
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(toggle_row(
                        "t-bloom",
                        "OLED 光学辉光 (Optical Bloom)",
                        "为终端字符叠加柔和微光层次",
                        s.terminal_optical_bloom,
                        Box::new(|this, cx| {
                            this.settings.terminal_optical_bloom = !this.settings.terminal_optical_bloom;
                            this.apply_terminal_settings_to_all_views(cx);
                            let _ = this.services.db.save_settings(&this.settings);
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(toggle_row(
                        "t-crt",
                        "CRT 扫描线效果",
                        "叠加复古低对比度 CRT 水平扫描纹理",
                        s.terminal_crt_effect,
                        Box::new(|this, cx| {
                            this.settings.terminal_crt_effect = !this.settings.terminal_crt_effect;
                            this.apply_terminal_settings_to_all_views(cx);
                            let _ = this.services.db.save_settings(&this.settings);
                            cx.notify();
                        }),
                        cx,
                    )),
            )
            // Shell Integration, Input, Clipboard & Compatibility
            .child(
                v_flex()
                    .p_3()
                    .gap_2p5()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(div().text_xs().font_semibold().child("Shell 集成、剪贴板、输入兼容与会话日志"))
                    .child(toggle_row(
                        "t-cmarks",
                        "命令标记 (OSC 133 / OSC 633)",
                        "在终端左侧槽显示命令退出状态点并支持 Ctrl+Shift+↑/↓ 跳转",
                        s.terminal_command_marks,
                        Box::new(|this, cx| {
                            this.settings.terminal_command_marks = !this.settings.terminal_command_marks;
                            this.apply_terminal_settings_to_all_views(cx);
                            let _ = this.services.db.save_settings(&this.settings);
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(toggle_row(
                        "t-cfold",
                        "命令输出折叠",
                        "点击左侧 ▾/▸ 或底部按钮收起已完成命令的长输出并显示退出码",
                        s.terminal_command_folding,
                        Box::new(|this, cx| {
                            this.settings.terminal_command_folding = !this.settings.terminal_command_folding;
                            this.apply_terminal_settings_to_all_views(cx);
                            let _ = this.services.db.save_settings(&this.settings);
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(toggle_row(
                        "t-paste-prot",
                        "多行粘贴保护 (粘贴前编辑)",
                        "粘贴多行文本时弹出确认编辑框，支持一键移除 Markdown 代码块与逐行发送",
                        s.terminal_paste_protection,
                        Box::new(|this, cx| {
                            this.settings.terminal_paste_protection =
                                !this.settings.terminal_paste_protection;
                            this.apply_terminal_settings_to_all_views(cx);
                            let _ = this.services.db.save_settings(&this.settings);
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(toggle_row(
                        "t-smart-copy",
                        "智能复制 (Smart Copy)",
                        "存在选区时按 Ctrl+C 复制文本，无选区时发送中断信号 ^C",
                        s.terminal_smart_copy,
                        Box::new(|this, cx| {
                            this.settings.terminal_smart_copy = !this.settings.terminal_smart_copy;
                            this.apply_terminal_settings_to_all_views(cx);
                            let _ = this.services.db.save_settings(&this.settings);
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(toggle_row(
                        "t-cos",
                        "选中即自动复制 (Copy on Select)",
                        "鼠标拖选文本松开后自动写入系统剪贴板",
                        s.terminal_copy_on_select,
                        Box::new(|this, cx| {
                            this.settings.terminal_copy_on_select = !this.settings.terminal_copy_on_select;
                            this.apply_terminal_settings_to_all_views(cx);
                            let _ = this.services.db.save_settings(&this.settings);
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(toggle_row(
                        "t-link-mod",
                        "按住 Ctrl 点击打开终端链接",
                        "关闭后可直接单击终端中的 http/https URL 打开浏览器",
                        s.terminal_link_require_modifier,
                        Box::new(|this, cx| {
                            this.settings.terminal_link_require_modifier =
                                !this.settings.terminal_link_require_modifier;
                            this.apply_terminal_settings_to_all_views(cx);
                            let _ = this.services.db.save_settings(&this.settings);
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_xs().text_color(theme.muted_foreground).child("终端右键操作 (Shift+右键恒开菜单)"))
                            .child(h_flex().gap_1().children(
                                [
                                    TerminalRightClickAction::ContextMenu,
                                    TerminalRightClickAction::SmartCopyOrPaste,
                                    TerminalRightClickAction::AlwaysPaste,
                                ]
                                .into_iter()
                                .map(|act| {
                                    let active = s.terminal_right_click_action == act;
                                    Button::new(format!("trc-{:?}", act))
                                        .xsmall()
                                        .when(active, |b| b.primary())
                                        .when(!active, |b| b.outline())
                                        .label(act.label())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.settings.terminal_right_click_action = act;
                                            this.apply_terminal_settings_to_all_views(cx);
                                            let _ = this.services.db.save_settings(&this.settings);
                                            cx.notify();
                                        }))
                                }),
                            )),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_xs().text_color(theme.muted_foreground).child("退格键 / Delete 兼容序列"))
                            .child(
                                h_flex()
                                    .gap_1()
                                    .children([TerminalBackspaceSeq::Del7f, TerminalBackspaceSeq::CtrlH08].into_iter().map(|bseq| {
                                        let active = s.terminal_backspace_seq == bseq;
                                        Button::new(format!("tbs-{:?}", bseq))
                                            .xsmall()
                                            .when(active, |b| b.primary())
                                            .when(!active, |b| b.outline())
                                            .label(format!("BS: {}", bseq.label()))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.settings.terminal_backspace_seq = bseq;
                                                this.apply_terminal_settings_to_all_views(cx);
                                                let _ = this.services.db.save_settings(&this.settings);
                                                cx.notify();
                                            }))
                                    }))
                                    .children([TerminalDeleteSeq::Csi3Tilde, TerminalDeleteSeq::Del7f].into_iter().map(|dseq| {
                                        let active = s.terminal_delete_seq == dseq;
                                        Button::new(format!("tdel-{:?}", dseq))
                                            .xsmall()
                                            .when(active, |b| b.primary())
                                            .when(!active, |b| b.outline())
                                            .label(format!("Del: {}", dseq.label()))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.settings.terminal_delete_seq = dseq;
                                                this.apply_terminal_settings_to_all_views(cx);
                                                let _ = this.services.db.save_settings(&this.settings);
                                                cx.notify();
                                            }))
                                    })),
                            ),
                    )
                    .child(toggle_row(
                        "t-log-auto",
                        "新建终端自动记录纯文本会话日志",
                        "自动保存至 data/logs/terminal/*.log",
                        s.terminal_session_log_auto,
                        Box::new(|this, cx| {
                            this.settings.terminal_session_log_auto =
                                !this.settings.terminal_session_log_auto;
                            let _ = this.services.db.save_settings(&this.settings);
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(toggle_row(
                        "t-log-strip",
                        "纯文本日志剥离 ANSI 控制序列",
                        "写入 .log 时自动移除颜色转义符，方便 grep 与文本阅读",
                        s.terminal_session_log_strip_ansi,
                        Box::new(|this, cx| {
                            this.settings.terminal_session_log_strip_ansi =
                                !this.settings.terminal_session_log_strip_ansi;
                            let _ = this.services.db.save_settings(&this.settings);
                            cx.notify();
                        }),
                        cx,
                    )),
            )
            // Advanced Terminal UX, Performance, SSH Compatibility & Known-Host Policy
            .child(
                v_flex()
                    .p_3()
                    .gap_2p5()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(div().text_xs().font_semibold().child("终端侧槽、智能交互、性能与 SSH 协议兼容"))
                    .child(toggle_row(
                        "t-gutter-ln",
                        "左侧行号侧槽",
                        "在每行终端输出左侧显示实时行号",
                        s.terminal_show_gutter_line_numbers,
                        Box::new(|this, cx| {
                            this.settings.terminal_show_gutter_line_numbers =
                                !this.settings.terminal_show_gutter_line_numbers;
                            this.apply_terminal_settings_to_all_views(cx);
                            let _ = this.services.db.save_settings(&this.settings);
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(toggle_row(
                        "t-gutter-ts",
                        "左侧时间戳侧槽 (HH:MM:SS)",
                        "记录并显示每行输出到达的精确时间戳，便于定位故障时间点",
                        s.terminal_show_gutter_timestamps,
                        Box::new(|this, cx| {
                            this.settings.terminal_show_gutter_timestamps =
                                !this.settings.terminal_show_gutter_timestamps;
                            this.apply_terminal_settings_to_all_views(cx);
                            let _ = this.services.db.save_settings(&this.settings);
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(toggle_row(
                        "t-act-links",
                        "智能动作链接 (IPv4 / host:port / 归档文件)",
                        "识别终端中的 URL、IP、端口及 .tar.gz/.zip 归档，点击快速复制或生成解压命令",
                        s.terminal_action_links,
                        Box::new(|this, cx| {
                            this.settings.terminal_action_links = !this.settings.terminal_action_links;
                            this.apply_terminal_settings_to_all_views(cx);
                            let _ = this.services.db.save_settings(&this.settings);
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(toggle_row(
                        "t-ac-hist",
                        "命令栏历史模糊补全建议",
                        "输入时在底部命令栏上方显示高频历史命令提示（进入 vim/top 等全屏 TUI 自动退避）",
                        s.terminal_autocomplete,
                        Box::new(|this, cx| {
                            this.settings.terminal_autocomplete = !this.settings.terminal_autocomplete;
                            let _ = this.services.db.save_settings(&this.settings);
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(toggle_row(
                        "t-sync-2026",
                        "DEC 2026 同步输出抗撕裂缓冲",
                        "支持现代 TUI 应用的 ?2026h/?2026l 帧同步序列，消除滚动闪烁",
                        s.terminal_sync_output,
                        Box::new(|this, cx| {
                            this.settings.terminal_sync_output = !this.settings.terminal_sync_output;
                            this.apply_terminal_settings_to_all_views(cx);
                            let _ = this.services.db.save_settings(&this.settings);
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(toggle_row(
                        "t-burst-guard",
                        "大输出突发合并防卡顿保护",
                        "单帧遭遇海量日志刷屏时自动节流合并重绘并降低后台标签页刷新频率",
                        s.terminal_large_output_guard,
                        Box::new(|this, cx| {
                            this.settings.terminal_large_output_guard =
                                !this.settings.terminal_large_output_guard;
                            this.apply_terminal_settings_to_all_views(cx);
                            let _ = this.services.db.save_settings(&this.settings);
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(toggle_row(
                        "t-sftp-follow",
                        "SFTP 自动跟随终端工作目录 (OSC 7)",
                        "在 SSH 终端执行 cd 切换路径时自动同步右侧 SFTP 文件列表",
                        s.sftp_follow_cwd,
                        Box::new(|this, cx| {
                            this.settings.sftp_follow_cwd = !this.settings.sftp_follow_cwd;
                            let _ = this.services.db.save_settings(&this.settings);
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(toggle_row(
                        "t-sftp-mtime",
                        "SFTP 传输保留文件修改时间 (mtime)",
                        "上传/下载文件与目录后同步保留原始文件修改时间戳",
                        s.sftp_preserve_timestamps,
                        Box::new(|this, cx| {
                            this.settings.sftp_preserve_timestamps =
                                !this.settings.sftp_preserve_timestamps;
                            let _ = this.services.db.save_settings(&this.settings);
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!("SFTP 传输队列并发数 ({})", s.sftp_concurrency)),
                            )
                            .child(h_flex().gap_1().children([1usize, 2, 3, 5].into_iter().map(|n| {
                                let active = s.sftp_concurrency == n;
                                Button::new(format!("sftp-conc-{n}"))
                                    .xsmall()
                                    .when(active, |b| b.primary())
                                    .when(!active, |b| b.outline())
                                    .label(format!("{n} 并发"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.settings.sftp_concurrency = n;
                                        this.transfers.queue.set_concurrency(n);
                                        let _ = this.services.db.save_settings(&this.settings);
                                        cx.notify();
                                    }))
                            }))),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_xs().text_color(theme.muted_foreground).child("SSH 加密算法兼容模式"))
                            .child(h_flex().gap_1().children(
                                [
                                    SshAlgorithmMode::Standard,
                                    SshAlgorithmMode::Compatible,
                                    SshAlgorithmMode::Legacy,
                                ]
                                .into_iter()
                                .map(|mode| {
                                    let active = s.ssh_algorithm_mode == mode;
                                    Button::new(format!("ssh-alg-{:?}", mode))
                                        .xsmall()
                                        .when(active, |b| b.primary())
                                        .when(!active, |b| b.outline())
                                        .label(mode.label())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.settings.ssh_algorithm_mode = mode;
                                            let _ = this.services.db.save_settings(&this.settings);
                                            cx.notify();
                                        }))
                                }),
                            )),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_xs().text_color(theme.muted_foreground).child("SSH 主机指纹 (known_hosts) 策略"))
                            .child(h_flex().gap_1().children(
                                [
                                    KnownHostPolicy::TrustOnFirstUse,
                                    KnownHostPolicy::Strict,
                                    KnownHostPolicy::AcceptAll,
                                ]
                                .into_iter()
                                .map(|pol| {
                                    let active = s.known_host_policy == pol;
                                    Button::new(format!("ssh-khp-{:?}", pol))
                                        .xsmall()
                                        .when(active, |b| b.primary())
                                        .when(!active, |b| b.outline())
                                        .label(pol.label())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.settings.known_host_policy = pol;
                                            let _ = this.services.db.save_settings(&this.settings);
                                            cx.notify();
                                        }))
                                }),
                            )),
                    ),
            )
    }

    // -------------------------------------------------------------------------
    // 3. Semantic Output Highlighting & Automated Triggers Page
    // -------------------------------------------------------------------------

    fn render_highlight_triggers_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let s = self.settings.clone();
        let trig_regex = self.new_trigger_regex;
        let trig_action_kind = self.new_trigger_action_kind;

        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(div().text_base().font_semibold().child("终端语义高亮与自动触发器"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("支持实时正则着色输出关键词（ERROR/WARN/OK/IPv4）以及匹配输出行自动回复/弹窗通知（支持 ${match} 与命名捕获组 ${name}）。"),
                    ),
            )
            // Semantic Output Highlighting
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_xs().font_semibold().child("语义输出高亮规则"))
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("hl-reset-def")
                                            .outline()
                                            .xsmall()
                                            .label("恢复默认规则")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings.terminal_highlight_rules =
                                                    default_terminal_highlight_rules();
                                                this.apply_terminal_settings_to_all_views(cx);
                                                let _ = this.services.db.save_settings(&this.settings);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("hl-master-tog")
                                            .xsmall()
                                            .when(s.terminal_semantic_highlight, |b| b.primary())
                                            .when(!s.terminal_semantic_highlight, |b| b.outline())
                                            .label(if s.terminal_semantic_highlight {
                                                "高亮: 已开启"
                                            } else {
                                                "高亮: 已关闭"
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings.terminal_semantic_highlight =
                                                    !this.settings.terminal_semantic_highlight;
                                                this.apply_terminal_settings_to_all_views(cx);
                                                let _ = this.services.db.save_settings(&this.settings);
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    // Add Highlight Rule bar
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(div().w(px(120.0)).child(Input::new(&self.hl_label_input)))
                            .child(div().flex_1().child(Input::new(&self.hl_pattern_input)))
                            .child(div().w(px(96.0)).child(Input::new(&self.hl_fg_input)))
                            .child(
                                Button::new("hl-add-btn")
                                    .primary()
                                    .xsmall()
                                    .icon(IconName::Plus)
                                    .label("添加规则")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.add_highlight_rule_action(window, cx);
                                    })),
                            ),
                    )
                    .children(s.terminal_highlight_rules.iter().enumerate().map(|(idx, rule)| {
                        let rid = rule.id.clone();
                        let rid_del = rule.id.clone();
                        let fg_rgb = bt_core::parse_hex_rgb(&rule.fg_hex).unwrap_or(0xf87171);
                        h_flex()
                            .px_2p5()
                            .py_1p5()
                            .rounded(px(5.0))
                            .bg(theme.background)
                            .border_1()
                            .border_color(theme.border)
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap_2()
                                    .items_center()
                                    .child(div().size(px(10.0)).rounded_full().bg(rgb(fg_rgb)))
                                    .child(div().text_xs().font_medium().child(rule.label.clone()))
                                    .child(
                                        div()
                                            .flex_1()
                                            .font_family(theme.mono_font_family.clone())
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .truncate()
                                            .child(rule.pattern.clone()),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new(format!("hl-tog-{idx}"))
                                            .xsmall()
                                            .when(rule.enabled, |b| b.primary())
                                            .when(!rule.enabled, |b| b.outline())
                                            .label(if rule.enabled { "启用" } else { "停用" })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(r) = this
                                                    .settings
                                                    .terminal_highlight_rules
                                                    .iter_mut()
                                                    .find(|r| r.id == rid)
                                                {
                                                    r.enabled = !r.enabled;
                                                }
                                                this.apply_terminal_settings_to_all_views(cx);
                                                let _ = this.services.db.save_settings(&this.settings);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("hl-del-{idx}"))
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::Trash)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.settings
                                                    .terminal_highlight_rules
                                                    .retain(|r| r.id != rid_del);
                                                this.apply_terminal_settings_to_all_views(cx);
                                                let _ = this.services.db.save_settings(&this.settings);
                                                cx.notify();
                                            })),
                                    ),
                            )
                    })),
            )
            // Automated Terminal Triggers
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .child(format!("终端自动触发器 ({})", s.terminal_triggers.len())),
                    )
                    .child(
                        v_flex()
                            .p_2p5()
                            .gap_1p5()
                            .rounded(px(5.0))
                            .bg(theme.background)
                            .border_1()
                            .border_color(theme.border)
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .child(div().w(px(150.0)).child(Input::new(&self.trig_name_input)))
                                    .child(div().flex_1().child(Input::new(&self.trig_pattern_input)))
                                    .child(
                                        Button::new("trig-mode-btn")
                                            .xsmall()
                                            .when(trig_regex, |b| b.primary())
                                            .when(!trig_regex, |b| b.outline())
                                            .label(if trig_regex { ".* 正则" } else { "普通文本" })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.new_trigger_regex = !this.new_trigger_regex;
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .child(
                                        Button::new("trig-act-kind")
                                            .outline()
                                            .xsmall()
                                            .label(match trig_action_kind {
                                                0 => "动作: 通知提示",
                                                1 => "动作: 发送文本+回车",
                                                _ => "动作: 打开链接",
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.new_trigger_action_kind =
                                                    (this.new_trigger_action_kind + 1) % 3;
                                                cx.notify();
                                            })),
                                    )
                                    .child(div().flex_1().child(Input::new(&self.trig_value_input)))
                                    .child(
                                        Button::new("trig-add-btn")
                                            .primary()
                                            .xsmall()
                                            .icon(IconName::Plus)
                                            .label("添加触发器")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.add_trigger_rule_action(window, cx);
                                            })),
                                    ),
                            ),
                    )
                    .children(s.terminal_triggers.iter().enumerate().map(|(idx, tr)| {
                        let tid = tr.id.clone();
                        let tid_del = tr.id.clone();
                        let act_desc = match &tr.action {
                            bt_core::TriggerAction::SendText { text, .. } => {
                                format!("发送文本: {text}")
                            }
                            bt_core::TriggerAction::Notify { message, .. } => {
                                format!("通知: {message}")
                            }
                            bt_core::TriggerAction::OpenUrl { url } => format!("打开链接: {url}"),
                        };
                        h_flex()
                            .px_2p5()
                            .py_1p5()
                            .rounded(px(5.0))
                            .bg(theme.background)
                            .border_1()
                            .border_color(theme.border)
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(div().text_xs().font_semibold().child(tr.name.clone()))
                                            .child(
                                                div()
                                                    .px_1()
                                                    .rounded(px(3.0))
                                                    .bg(theme.secondary)
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child(if tr.mode == TriggerMatchMode::Regex {
                                                        "Regex"
                                                    } else {
                                                        "Literal"
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .font_family(theme.mono_font_family.clone())
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .truncate()
                                            .child(format!("{}  →  {}", tr.pattern, act_desc)),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new(format!("tr-tog-{idx}"))
                                            .xsmall()
                                            .when(tr.enabled, |b| b.primary())
                                            .when(!tr.enabled, |b| b.outline())
                                            .label(if tr.enabled { "启用" } else { "停用" })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(r) = this
                                                    .settings
                                                    .terminal_triggers
                                                    .iter_mut()
                                                    .find(|r| r.id == tid)
                                                {
                                                    r.enabled = !r.enabled;
                                                }
                                                this.apply_terminal_settings_to_all_views(cx);
                                                let _ = this.services.db.save_settings(&this.settings);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("tr-del-{idx}"))
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::Trash)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.settings
                                                    .terminal_triggers
                                                    .retain(|r| r.id != tid_del);
                                                this.apply_terminal_settings_to_all_views(cx);
                                                let _ = this.services.db.save_settings(&this.settings);
                                                cx.notify();
                                            })),
                                    ),
                            )
                    })),
            )
    }

    // -------------------------------------------------------------------------
    // 4. Mini IDE Settings Page
    // -------------------------------------------------------------------------

    fn render_ide_settings_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let s = self.settings.clone();

        v_flex()
            .gap_3()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(div().text_base().font_semibold().child("OxideTerm Mini IDE 设置"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("原生 GPUI 远程代码工作区，直接复用已有 SSH/SFTP 会话，无需重新认证或外部编辑器。"),
                    ),
            )
            .child(
                v_flex()
                    .p_3()
                    .gap_2p5()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .child(div().text_xs().font_medium().child("切换文件标签时自动保存"))
                                    .child(div().text_xs().text_color(theme.muted_foreground).child("在多个远程文件间切换时自动将修改写回远端")),
                            )
                            .child(
                                Button::new("ide-set-autosave")
                                    .xsmall()
                                    .when(s.ide_auto_save, |b| b.primary())
                                    .when(!s.ide_auto_save, |b| b.outline())
                                    .label(if s.ide_auto_save { "已开启" } else { "已关闭" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings.ide_auto_save = !this.settings.ide_auto_save;
                                        let _ = this.services.db.save_settings(&this.settings);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .child(div().text_xs().font_medium().child("编辑器自动换行 (Word Wrap)"))
                                    .child(div().text_xs().text_color(theme.muted_foreground).child("长代码行自动折行显示")),
                            )
                            .child(
                                Button::new("ide-set-wrap")
                                    .xsmall()
                                    .when(s.ide_word_wrap, |b| b.primary())
                                    .when(!s.ide_word_wrap, |b| b.outline())
                                    .label(if s.ide_word_wrap { "已开启" } else { "已关闭" })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.settings.ide_word_wrap = !this.settings.ide_word_wrap;
                                        this.apply_ide_settings_to_open_tabs(window, cx);
                                        let _ = this.services.db.save_settings(&this.settings);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .child(div().text_xs().font_medium().child("文件树显示隐藏文件 (点文件)"))
                                    .child(div().text_xs().text_color(theme.muted_foreground).child("展示 .env、.gitignore 等以点开头的文件与目录")),
                            )
                            .child(
                                Button::new("ide-set-hidden")
                                    .xsmall()
                                    .when(s.ide_show_hidden_files, |b| b.primary())
                                    .when(!s.ide_show_hidden_files, |b| b.outline())
                                    .label(if s.ide_show_hidden_files { "已开启" } else { "已关闭" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings.ide_show_hidden_files =
                                            !this.settings.ide_show_hidden_files;
                                        let _ = this.services.db.save_settings(&this.settings);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_xs().text_color(theme.muted_foreground).child("编辑器字号"))
                            .child(h_flex().gap_1().children(
                                [
                                    (None, "跟随终端"),
                                    (Some(12.0f32), "12px"),
                                    (Some(13.0), "13px"),
                                    (Some(14.0), "14px"),
                                    (Some(15.0), "15px"),
                                    (Some(16.0), "16px"),
                                ]
                                .into_iter()
                                .map(|(sz, lbl)| {
                                    let active = s.ide_font_size == sz;
                                    Button::new(format!("ide-fs-{lbl}"))
                                        .xsmall()
                                        .when(active, |b| b.primary())
                                        .when(!active, |b| b.outline())
                                        .label(lbl)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.settings.ide_font_size = sz;
                                            let _ = this.services.db.save_settings(&this.settings);
                                            cx.notify();
                                        }))
                                }),
                            )),
                    ),
            )
            .child(
                v_flex()
                    .p_3()
                    .gap_1p5()
                    .rounded(px(6.0))
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .child(div().text_xs().font_semibold().child("Mini IDE 快捷操作一览"))
                    .child(div().text_xs().text_color(theme.muted_foreground).child("• Ctrl+P：按文件名或相对路径模糊快速打开远程文件"))
                    .child(div().text_xs().text_color(theme.muted_foreground).child("• Ctrl+Shift+F：全项目内容搜索（优先调用远端 rg / grep，自动回退 SFTP 扫描）"))
                    .child(div().text_xs().text_color(theme.muted_foreground).child("• Ctrl+S：保存回远端并检测 mtime 外部变更冲突"))
                    .child(div().text_xs().text_color(theme.muted_foreground).child("• Ctrl+G：快速跳转行号 · 点击底栏编码/EOL 可在 UTF-8/GBK/UTF-16 与 LF/CRLF 间自由转换"))
                    .child(div().text_xs().text_color(theme.muted_foreground).child("• Markdown 文件支持 源码 / 预览 / 分栏 三态实时渲染")),
            )
    }

    // -------------------------------------------------------------------------
    // 5. Security & Cloud Sync (Preserved from BT-Native)
    // -------------------------------------------------------------------------

    fn render_security_sync_settings_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let has_lock = self.services.db.has_lock_password();

        v_flex()
            .gap_3()
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child(format!(
                                        "应用锁屏与 SQLite 全库字段加密 ({})",
                                        if has_lock { "已启用" } else { "未启用" }
                                    )),
                            )
                            .when(has_lock, |el| {
                                el.child(
                                    h_flex()
                                        .gap_1()
                                        .child(
                                            Button::new("btn-lock-now")
                                                .outline()
                                                .xsmall()
                                                .icon(IconName::Lock)
                                                .label("立即锁屏")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.locked = true;
                                                    this.lock_error.clear();
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("btn-clear-lock")
                                                .ghost()
                                                .xsmall()
                                                .label("取消锁屏并明文解密")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.request_confirm(
                                                        ConfirmAction::ClearLockPassword,
                                                        cx,
                                                    );
                                                })),
                                        ),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("设置后将自动对全部 panel_info / ssh_info / proxy_info 敏感字段执行 BTx: AES-128-ECB 重加密，并在下次启动时进入安全锁屏。"),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.master_key_input).mask_toggle()),
                            )
                            .child(
                                Button::new("btn-apply-master-key")
                                    .primary()
                                    .small()
                                    .icon(IconName::Lock)
                                    .label(if has_lock { "修改锁屏密码" } else { "启用锁屏加密" })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.set_lock_password_action(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child("宝塔官网云同步（兼容 dj.bt.cn AES-128-ECB 加密协议）"),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().child(Input::new(&self.cloud_token_input)))
                            .child(div().flex_1().child(Input::new(&self.cloud_secret_input).mask_toggle())),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.cloud_sync_pwd_input).mask_toggle()),
                            )
                            .child(
                                Button::new("btn-save-cloud")
                                    .outline()
                                    .small()
                                    .icon(IconName::Save)
                                    .label("保存配置")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_cloud_sync_config(cx);
                                    })),
                            )
                            .child(
                                Button::new("btn-push-cloud")
                                    .primary()
                                    .small()
                                    .icon(IconName::Upload)
                                    .label("推送到云端")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.push_panels_cloud_action(cx);
                                    })),
                            )
                            .child(
                                Button::new("btn-pull-cloud")
                                    .outline()
                                    .small()
                                    .icon(IconName::Download)
                                    .label("从云端拉取")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pull_panels_cloud_action(cx);
                                    })),
                            ),
                    ),
            )
    }

    // -------------------------------------------------------------------------
    // 6. General Settings (Language, Tray, Update Checker, Custom RDP, Data Dir)
    // -------------------------------------------------------------------------

    fn render_general_settings_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let s = self.settings.clone();

        v_flex()
            .gap_3()
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(self.tr("界面语言")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("内置 简体中文 / English / 繁體中文 / 日本語 / 한국어，并兼容加载 data/languages/<lang>/client.json"),
                    )
                    .child(h_flex().gap_1().flex_wrap().children(BUILTIN_LANGUAGES.iter().map(
                        |lang| {
                            let code = lang.code;
                            let active = s.language == code;
                            let btn = Button::new(format!("lang-{code}"))
                                .xsmall()
                                .label(lang.title);
                            let btn = if active { btn.primary() } else { btn.outline() };
                            btn.on_click(cx.listener(move |this, _, _, cx| {
                                this.set_language_action(code, cx);
                            }))
                        },
                    ))),
            )
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child(self.tr("系统托盘与更新")),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("set-tray-toggle")
                                            .xsmall()
                                            .when(s.tray_enabled, |b| b.primary())
                                            .when(!s.tray_enabled, |b| b.outline())
                                            .label(if s.tray_enabled { "系统托盘:开" } else { "系统托盘:关" })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings.tray_enabled = !this.settings.tray_enabled;
                                                let _ = this.services.db.save_settings(&this.settings);
                                                this.set_status("托盘开关已保存（重启后生效）", cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("set-hide-tray")
                                            .outline()
                                            .xsmall()
                                            .label("隐藏到托盘")
                                            .on_click(|_, _, _| {
                                                SystemTray::hide_to_tray();
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().flex_1().child(Input::new(&self.update_feed_input)))
                            .child(
                                Button::new("btn-check-update")
                                    .primary()
                                    .small()
                                    .icon(IconName::RefreshCw)
                                    .label(self.tr("检查更新"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.check_updates_action(cx);
                                    })),
                            ),
                    )
                    .when_some(self.update_status.clone(), |el, msg| {
                        let url_opt = self.update_release_url.clone();
                        el.child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .child(div().text_xs().text_color(theme.info).child(msg))
                                .when_some(url_opt, |row, u| {
                                    row.child(
                                        Button::new("btn-open-release")
                                            .outline()
                                            .xsmall()
                                            .icon(IconName::ExternalLink)
                                            .label("打开发布页")
                                            .on_click(move |_, _, _| {
                                                let _ = open::that(&u);
                                            }),
                                    )
                                }),
                        )
                    })
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().flex_1().child(Input::new(&self.rdp_cmd_input)))
                            .child(
                                Button::new("btn-save-rdp-cmd")
                                    .outline()
                                    .small()
                                    .label("保存 RDP 命令")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_rdp_cmd_action(cx);
                                    })),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .p_3()
                    .gap_2p5()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child("运维安全防护、自动锁屏、开机自启与诊断包"),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .child(div().text_xs().font_medium().child("高危命令本地风险拦截"))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child("对终端、批量脚本及 AI 生成的高危/致命命令 (rm -rf / mkfs / DROP 等) 弹出二次确认"),
                                    ),
                            )
                            .child(
                                Button::new("gen-danger-guard")
                                    .xsmall()
                                    .when(s.danger_command_guard, |b| b.primary())
                                    .when(!s.danger_command_guard, |b| b.outline())
                                    .label(if s.danger_command_guard { "已开启" } else { "已关闭" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings.danger_command_guard =
                                            !this.settings.danger_command_guard;
                                        let _ = this.services.db.save_settings(&this.settings);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .child(div().text_xs().font_medium().child("关闭全部标签页前二次确认"))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child("防止误点「关全部」意外断开正在执行的生产会话"),
                                    ),
                            )
                            .child(
                                Button::new("gen-confirm-close")
                                    .xsmall()
                                    .when(s.confirm_close_all_tabs, |b| b.primary())
                                    .when(!s.confirm_close_all_tabs, |b| b.outline())
                                    .label(if s.confirm_close_all_tabs { "已开启" } else { "已关闭" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings.confirm_close_all_tabs =
                                            !this.settings.confirm_close_all_tabs;
                                        let _ = this.services.db.save_settings(&this.settings);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("空闲自动锁屏超时 (需已设置锁屏管理密码)"),
                            )
                            .child(h_flex().gap_1().children(
                                [(0u32, "关闭"), (5, "5 分钟"), (15, "15 分钟"), (30, "30 分钟"), (60, "60 分钟")]
                                    .into_iter()
                                    .map(|(mins, lbl)| {
                                        let active = s.idle_lock_minutes == mins;
                                        Button::new(format!("gen-idle-{mins}"))
                                            .xsmall()
                                            .when(active, |b| b.primary())
                                            .when(!active, |b| b.outline())
                                            .label(lbl)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.settings.idle_lock_minutes = mins;
                                                let _ = this.services.db.save_settings(&this.settings);
                                                cx.notify();
                                            }))
                                    }),
                            )),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .child(div().text_xs().font_medium().child("Windows 开机自动启动"))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child("写入 HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
                                    ),
                            )
                            .child(
                                Button::new("gen-launch-login")
                                    .xsmall()
                                    .when(s.launch_at_login, |b| b.primary())
                                    .when(!s.launch_at_login, |b| b.outline())
                                    .label(if s.launch_at_login { "已启用" } else { "未启用" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let target = !this.settings.launch_at_login;
                                        match crate::features::set_windows_launch_at_login(target) {
                                            Ok(_) => {
                                                this.settings.launch_at_login = target;
                                                let _ = this.services.db.save_settings(&this.settings);
                                                this.set_status(
                                                    if target {
                                                        "已开启 Windows 开机自动启动"
                                                    } else {
                                                        "已关闭 Windows 开机自动启动"
                                                    },
                                                    cx,
                                                );
                                            }
                                            Err(e) => this.set_status(format!("设置开机自启失败: {e}"), cx),
                                        }
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .child(div().text_xs().font_medium().child("导出脱敏诊断包 (.json.gz)"))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child("打包系统环境、设置摘要与脱敏统计（自动剔除全部密码、密钥与 Token）"),
                                    ),
                            )
                            .child(
                                Button::new("gen-export-diag")
                                    .outline()
                                    .xsmall()
                                    .icon(IconName::Download)
                                    .label("导出诊断包...")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.export_diagnostics_dialog(cx);
                                    })),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .p_3()
                    .gap_1()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(div().text_xs().font_semibold().child("本地数据目录"))
                    .child(
                        div()
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(self.services.data_dir.to_string_lossy().into_owned()),
                    ),
            )
    }
}
