//! Recordings Audit Center, OxideTerm Extension Registry, and App Settings
//! (Theme, Terminal Font, Lock Screen Password + Full DB Re-Encryption, BT Cloud Sync).

use bt_core::BUILTIN_LANGUAGES;
use gpui_kit::assets::IconName;
use crate::tray::SystemTray;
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
    Window, div, px,
};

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
                        div()
                            .p_6()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("暂无录像记录。打开 SSH 终端并在右侧「录像审计」开启录制后将自动归档。")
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
                                            .child(
                                                Button::new(format!("del-rec-{rid}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Trash)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.delete_recording(rid, cx);
                                                    })),
                                            ),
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
                            .child("模块与 OxideTerm 扩展架构"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("基于 bt-core 的 SessionTransport / OutputFilter / EventBus 统一契约，后续可直接接入 OxideTerm 的 AI/MCP、端口转发、Docker/Mosh、触发器与 WASM 插件。"),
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

    pub fn render_settings_view(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let s = self.settings.clone();
        let has_lock = self.services.db.has_lock_password();

        div()
            .id("settings-scroll")
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .child(
                v_flex()
                    .max_w(px(740.0))
                    .gap_3()
                    .child(
                        div()
                            .text_base()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child("应用设置、安全锁屏与宝塔云同步"),
                    )
                    // Theme
                    .child(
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
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_semibold()
                                            .text_color(theme.foreground)
                                            .child("外观主题（Oxide Dark / Paper Light）"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child("同步切换 UI 组件主题与 GPU 终端调色板"),
                                    ),
                            )
                            .child(
                                Button::new("set-theme-toggle")
                                    .outline()
                                    .small()
                                    .icon(if s.dark_mode { IconName::Sun } else { IconName::Moon })
                                    .label(if s.dark_mode { "切换浅色" } else { "切换深色" })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_theme(window, cx);
                                    })),
                            ),
                    )
                    // Terminal Font
                    .child(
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
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_semibold()
                                            .text_color(theme.foreground)
                                            .child(format!(
                                                "终端字体与字号 ({:.0} px · 自动回退系统等宽字体)",
                                                s.terminal_font_size
                                            )),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .flex_wrap()
                                            .children(
                                                [
                                                    "Cascadia Mono",
                                                    "Consolas",
                                                    "JetBrains Mono",
                                                    "Courier New",
                                                ]
                                                .into_iter()
                                                .map(|fam| {
                                                    let active = s
                                                        .terminal_font_family
                                                        .eq_ignore_ascii_case(fam);
                                                    let btn = Button::new(format!("font-fam-{fam}"))
                                                        .xsmall()
                                                        .label(fam);
                                                    let btn = if active {
                                                        btn.primary()
                                                    } else {
                                                        btn.outline()
                                                    };
                                                    btn.on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.set_terminal_font_family(fam, cx);
                                                        },
                                                    ))
                                                }),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("set-font-dec")
                                            .outline()
                                            .small()
                                            .label("A-")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.adjust_terminal_font(-1.0, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("set-font-inc")
                                            .outline()
                                            .small()
                                            .label("A+")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.adjust_terminal_font(1.0, cx);
                                            })),
                                    ),
                            ),
                    )
                    // Lock Screen Password & Full DB Encryption
                    .child(
                        v_flex()
                            .p_3()
                            .gap_2()
                            .rounded(px(6.0))
                            .bg(theme.background)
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
                                                            this.clear_lock_password_action(cx);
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
                    // BT Cloud Encrypted Sync
                    .child(
                        v_flex()
                            .p_3()
                            .gap_2()
                            .rounded(px(6.0))
                            .bg(theme.background)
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
                                    .child(div().flex_1().child(Input::new(&self.cloud_secret_input))),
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
                    // Language / i18n
                    .child(
                        v_flex()
                            .p_3()
                            .gap_2()
                            .rounded(px(6.0))
                            .bg(theme.background)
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
                                    .child("内置 简体中文 / English / 繁體中文 / 日本語 / 한국어，并兼容加载 data/languages/<lang>/client.json (支持原 bt-client 全 36 语言包)"),
                            )
                            .child(h_flex().gap_1().flex_wrap().children(BUILTIN_LANGUAGES.iter().map(|lang| {
                                let code = lang.code;
                                let active = s.language == code;
                                let btn = Button::new(format!("lang-{code}"))
                                    .xsmall()
                                    .label(lang.title);
                                let btn = if active { btn.primary() } else { btn.outline() };
                                btn.on_click(cx.listener(move |this, _, _, cx| {
                                    this.set_language_action(code, cx);
                                }))
                            }))),
                    )
                    // System Tray, Update Checker & Custom RDP Launcher
                    .child(
                        v_flex()
                            .p_3()
                            .gap_2()
                            .rounded(px(6.0))
                            .bg(theme.background)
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
                    // Data directory info
                    .child(
                        v_flex()
                            .p_3()
                            .gap_1()
                            .rounded(px(6.0))
                            .bg(theme.background)
                            .border_1()
                            .border_color(theme.border)
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child("本地数据目录"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(self.services.data_dir.to_string_lossy().into_owned()),
                            ),
                    ),
            )
    }
}
