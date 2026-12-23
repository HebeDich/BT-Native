//! OxideTerm Command Palette (`Ctrl+Shift+P`).
//!
//! Instant searchable command launcher covering:
//! - Switching any of the 33 built-in & custom OxideTerm themes
//! - Light/Dark toggle & Zen Focus Mode (`Ctrl+Shift+Z`)
//! - Terminal actions (Split Right / Split Down / Zoom Pane / Tile All / Broadcast Sync / Paste Editor / Session Log)
//! - Opening any SSH host directly in Terminal or Mini IDE
//! - Direct navigation to Settings pages (Appearance, Terminal, Highlight/Triggers, Mini IDE)

use bt_core::BUILT_IN_THEMES;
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
    Context, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::split_tree::SplitAxis;
use crate::state::{ActivitySection, SettingsSubTab, WorkspaceTab};
use crate::workspace::MainWorkspace;

#[derive(Clone)]
pub enum PaletteCommand {
    ToggleLightDark,
    ToggleZenMode,
    ApplyAppAndTermTheme(String),
    GoSection(ActivitySection),
    OpenSettingsPage(SettingsSubTab),
    OpenSshTerminal(i64),
    OpenMiniIdeForHost(i64),
    ConvertActiveTerminalToIde,
    SplitActiveTerminal(SplitAxis),
    ToggleZoomActivePane,
    TileAllTerminalTabs,
    ToggleActiveBroadcast,
    ToggleActiveSessionLog,
    ToggleActiveCmdBar,
    OpenEditBeforePaste,
    LockApp,
}

struct PaletteEntry {
    category: &'static str,
    title: String,
    subtitle: String,
    shortcut: &'static str,
    icon: IconName,
    cmd: PaletteCommand,
}

impl MainWorkspace {
    pub fn open_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.command_palette_open = true;
        self.cmd_palette_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.cmd_palette_input
            .update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    pub fn close_command_palette(&mut self, cx: &mut Context<Self>) {
        self.command_palette_open = false;
        cx.notify();
    }

    pub fn execute_palette_command(
        &mut self,
        cmd: PaletteCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.command_palette_open = false;
        match cmd {
            PaletteCommand::ToggleLightDark => self.toggle_theme(window, cx),
            PaletteCommand::ToggleZenMode => {
                self.zen_mode = !self.zen_mode;
                self.set_status(
                    if self.zen_mode {
                        "已进入禅模式 (Ctrl+Shift+Z 退出)"
                    } else {
                        "已退出禅模式"
                    },
                    cx,
                );
            }
            PaletteCommand::ApplyAppAndTermTheme(id) => {
                self.apply_unified_oxide_theme(&id, window, cx);
            }
            PaletteCommand::GoSection(sec) => {
                self.active_section = sec;
                self.hide_inactive_webviews(cx);
                cx.notify();
            }
            PaletteCommand::OpenSettingsPage(sub) => {
                self.active_section = ActivitySection::Settings;
                self.settings_sub_tab = sub;
                self.hide_inactive_webviews(cx);
                cx.notify();
            }
            PaletteCommand::OpenSshTerminal(ssh_id) => {
                self.open_ssh_terminal_tab(ssh_id, window, cx);
            }
            PaletteCommand::OpenMiniIdeForHost(ssh_id) => {
                self.open_mini_ide_for_host(ssh_id, None, None, window, cx);
            }
            PaletteCommand::ConvertActiveTerminalToIde => {
                if let Some(tid) = self.active_tab_id {
                    self.convert_terminal_to_mini_ide(tid, window, cx);
                }
            }
            PaletteCommand::SplitActiveTerminal(axis) => {
                if let Some(tid) = self.active_tab_id {
                    self.split_active_terminal_pane(tid, axis, window, cx);
                }
            }
            PaletteCommand::ToggleZoomActivePane => {
                if let Some(tid) = self.active_tab_id {
                    self.toggle_zoom_active_pane(tid, cx);
                }
            }
            PaletteCommand::TileAllTerminalTabs => {
                self.batch_tile_open_terminals(cx);
            }
            PaletteCommand::ToggleActiveBroadcast => {
                if let Some(tid) = self.active_tab_id {
                    self.toggle_tab_broadcast(tid, cx);
                }
            }
            PaletteCommand::ToggleActiveSessionLog => {
                if let Some(tid) = self.active_tab_id {
                    self.toggle_active_pane_session_log(tid, cx);
                }
            }
            PaletteCommand::ToggleActiveCmdBar => {
                if let Some(tid) = self.active_tab_id {
                    if let Some(WorkspaceTab::Terminal(t)) =
                        self.tabs.iter_mut().find(|t| t.id() == tid)
                    {
                        t.cmd_bar_open = !t.cmd_bar_open;
                    }
                    cx.notify();
                }
            }
            PaletteCommand::OpenEditBeforePaste => {
                if let Some(tid) = self.active_tab_id {
                    let clip = cx
                        .read_from_clipboard()
                        .and_then(|c| c.text())
                        .unwrap_or_default();
                    if let Some(pane_id) = self.active_pane_id_of(tid) {
                        self.open_paste_edit_modal(tid, pane_id, clip, window, cx);
                    }
                }
            }
            PaletteCommand::LockApp => {
                if self.services.db.has_lock_password() {
                    self.locked = true;
                    self.hide_inactive_webviews(cx);
                    cx.notify();
                } else {
                    self.active_section = ActivitySection::Settings;
                    self.settings_sub_tab = SettingsSubTab::SecuritySync;
                    self.set_status("请先在安全设置中创建锁屏密码", cx);
                }
            }
        }
    }

    fn collect_palette_entries(&self) -> Vec<PaletteEntry> {
        let mut items = vec![
            PaletteEntry {
                category: "外观",
                title: "切换浅色 / 深色方案".into(),
                subtitle: "在已配置的浅色与深色主题方案间切换".into(),
                shortcut: "",
                icon: if self.settings.dark_mode {
                    IconName::Sun
                } else {
                    IconName::Moon
                },
                cmd: PaletteCommand::ToggleLightDark,
            },
            PaletteEntry {
                category: "视图",
                title: if self.zen_mode {
                    "退出禅模式 (恢复侧栏与工具条)".into()
                } else {
                    "进入禅模式 (专注终端 / IDE)".into()
                },
                subtitle: "隐藏外围导航栏，聚焦当前工作区".into(),
                shortcut: "Ctrl+Shift+Z",
                icon: IconName::Maximize2,
                cmd: PaletteCommand::ToggleZenMode,
            },
            PaletteEntry {
                category: "设置",
                title: "打开外观与主题设置".into(),
                subtitle: "33 套 OxideTerm 主题、密度、圆角、字号与自定义主题".into(),
                shortcut: "",
                icon: IconName::Palette,
                cmd: PaletteCommand::OpenSettingsPage(SettingsSubTab::Appearance),
            },
            PaletteEntry {
                category: "设置",
                title: "打开终端设置".into(),
                subtitle: "字体、光标样式与闪烁、回滚、命令标记、粘贴保护、响铃".into(),
                shortcut: "",
                icon: IconName::Terminal,
                cmd: PaletteCommand::OpenSettingsPage(SettingsSubTab::Terminal),
            },
            PaletteEntry {
                category: "设置",
                title: "打开终端高亮与触发器设置".into(),
                subtitle: "管理语义高亮规则与正则自动触发器".into(),
                shortcut: "",
                icon: IconName::Zap,
                cmd: PaletteCommand::OpenSettingsPage(SettingsSubTab::HighlightTriggers),
            },
            PaletteEntry {
                category: "设置",
                title: "打开 Mini IDE 设置".into(),
                subtitle: "自动保存、自动换行、编辑器字号与隐藏文件显示".into(),
                shortcut: "",
                icon: IconName::Code,
                cmd: PaletteCommand::OpenSettingsPage(SettingsSubTab::MiniIde),
            },
        ];

        let active_is_terminal = self.active_tab_id.is_some_and(|id| {
            self.tabs
                .iter()
                .any(|t| t.id() == id && matches!(t, WorkspaceTab::Terminal(_)))
        });
        if active_is_terminal {
            items.extend([
                PaletteEntry {
                    category: "终端",
                    title: "向右分屏 (水平拆分窗格)".into(),
                    subtitle: "复用当前 SSH 连接开启右侧新终端窗格 (最多 16 窗格)".into(),
                    shortcut: "Ctrl+Shift+\\",
                    icon: IconName::Columns2,
                    cmd: PaletteCommand::SplitActiveTerminal(SplitAxis::Horizontal),
                },
                PaletteEntry {
                    category: "终端",
                    title: "向下分屏 (垂直拆分窗格)".into(),
                    subtitle: "复用当前 SSH 连接开启下方新终端窗格".into(),
                    shortcut: "Ctrl+Shift+-",
                    icon: IconName::Rows2,
                    cmd: PaletteCommand::SplitActiveTerminal(SplitAxis::Vertical),
                },
                PaletteEntry {
                    category: "终端",
                    title: "放大 / 还原当前分屏窗格".into(),
                    subtitle: "临时独占显示当前活动窗格并保留分屏布局".into(),
                    shortcut: "Ctrl+Shift+M",
                    icon: IconName::Maximize2,
                    cmd: PaletteCommand::ToggleZoomActivePane,
                },
                PaletteEntry {
                    category: "终端",
                    title: "将当前终端转换为 Mini IDE".into(),
                    subtitle: "复用当前 SSH/SFTP 会话并在当前工作目录打开 Mini IDE".into(),
                    shortcut: "",
                    icon: IconName::Code,
                    cmd: PaletteCommand::ConvertActiveTerminalToIde,
                },
                PaletteEntry {
                    category: "终端",
                    title: "切换交互广播同步".into(),
                    subtitle: "将当前窗格键盘输入同步广播至所有已选终端窗格".into(),
                    shortcut: "",
                    icon: IconName::Radio,
                    cmd: PaletteCommand::ToggleActiveBroadcast,
                },
                PaletteEntry {
                    category: "终端",
                    title: "打开粘贴前编辑弹窗".into(),
                    subtitle: "编辑剪贴板文本、移除 Markdown 代码块标记或逐行发送".into(),
                    shortcut: "",
                    icon: IconName::Clipboard,
                    cmd: PaletteCommand::OpenEditBeforePaste,
                },
                PaletteEntry {
                    category: "终端",
                    title: "切换纯文本会话日志录制".into(),
                    subtitle: "将当前终端输出实时写入本地 .log 文件".into(),
                    shortcut: "",
                    icon: IconName::FileText,
                    cmd: PaletteCommand::ToggleActiveSessionLog,
                },
                PaletteEntry {
                    category: "终端",
                    title: "显示 / 隐藏底部命令栏".into(),
                    subtitle: "切换 OxideTerm 双行命令发送器与工具条".into(),
                    shortcut: "",
                    icon: IconName::Command,
                    cmd: PaletteCommand::ToggleActiveCmdBar,
                },
            ]);
        }

        let term_tab_count = self
            .tabs
            .iter()
            .filter(|t| matches!(t, WorkspaceTab::Terminal(_)))
            .count();
        if term_tab_count >= 2 {
            items.push(PaletteEntry {
                category: "终端",
                title: format!("批量平铺全部已打开终端 ({term_tab_count} 个)"),
                subtitle: "将多个已打开终端合并到同一标签内均衡分屏显示".into(),
                shortcut: "",
                icon: IconName::LayoutGrid,
                cmd: PaletteCommand::TileAllTerminalTabs,
            });
        }

        // Quick jump to SSH hosts (Terminal & Mini IDE)
        for h in &self.ssh_hosts {
            let is_win = h.os_type.eq_ignore_ascii_case("windows");
            items.push(PaletteEntry {
                category: "连接",
                title: format!("连接终端: {}", h.title),
                subtitle: format!("{}@{}:{}", h.username, h.host, h.port),
                shortcut: "",
                icon: IconName::Terminal,
                cmd: PaletteCommand::OpenSshTerminal(h.ssh_id),
            });
            if !is_win {
                items.push(PaletteEntry {
                    category: "IDE",
                    title: format!("在 Mini IDE 中打开: {}", h.title),
                    subtitle: format!("远程代码项目工作区 · {}@{}", h.username, h.host),
                    shortcut: "",
                    icon: IconName::Code,
                    cmd: PaletteCommand::OpenMiniIdeForHost(h.ssh_id),
                });
            }
        }

        // All 33 built-in OxideTerm themes
        for bt in BUILT_IN_THEMES {
            let kind = if bt.terminal.is_light() { "浅色" } else { "深色" };
            items.push(PaletteEntry {
                category: "主题",
                title: format!("切换主题: {} ({kind})", bt.display_name),
                subtitle: format!("OxideTerm 内置配色 · {}", bt.id),
                shortcut: "",
                icon: IconName::Palette,
                cmd: PaletteCommand::ApplyAppAndTermTheme(bt.id.to_string()),
            });
        }

        // Navigation & Lock
        items.push(PaletteEntry {
            category: "导航",
            title: "前往宝塔面板管理".into(),
            subtitle: "查看全部已绑定宝塔面板与负载监控".into(),
            shortcut: "",
            icon: IconName::Server,
            cmd: PaletteCommand::GoSection(ActivitySection::Panels),
        });
        items.push(PaletteEntry {
            category: "安全",
            title: "立即锁定应用".into(),
            subtitle: "隐藏工作区内容，后台 SSH 连接继续保持".into(),
            shortcut: "",
            icon: IconName::Lock,
            cmd: PaletteCommand::LockApp,
        });

        items
    }

    pub fn render_command_palette(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let query = self
            .cmd_palette_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();

        let filtered: Vec<PaletteEntry> = self
            .collect_palette_entries()
            .into_iter()
            .filter(|e| {
                query.is_empty()
                    || e.title.to_lowercase().contains(&query)
                    || e.subtitle.to_lowercase().contains(&query)
                    || e.category.to_lowercase().contains(&query)
            })
            .take(40)
            .collect();

        div()
            .id("oxide-command-palette-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui_kit::rgba(0x00000077))
            .flex()
            .items_start()
            .justify_center()
            .pt(px(64.0))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.close_command_palette(cx);
                }),
            )
            .child(
                v_flex()
                    .w(px(580.0))
                    .max_h(px(480.0))
                    .rounded(px(8.0))
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .h(px(42.0))
                            .px_3()
                            .gap_2()
                            .items_center()
                            .border_b_1()
                            .border_color(theme.border)
                            .child(div().text_color(theme.muted_foreground).child(IconName::Search))
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.cmd_palette_input).cleanable(true)),
                            )
                            .child(
                                Button::new("cmd-pal-close")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::X)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_command_palette(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .id("cmd-pal-list")
                            .flex_1()
                            .overflow_y_scroll()
                            .p_1p5()
                            .child(if filtered.is_empty() {
                                div()
                                    .py_8()
                                    .text_center()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("未找到匹配的命令或主题")
                                    .into_any_element()
                            } else {
                                v_flex()
                                    .gap_0p5()
                                    .children(filtered.into_iter().enumerate().map(|(idx, item)| {
                                        let cmd = item.cmd.clone();
                                        h_flex()
                                            .id(format!("cmd-pal-item-{idx}"))
                                            .px_2p5()
                                            .py_1p5()
                                            .gap_2()
                                            .rounded(px(5.0))
                                            .items_center()
                                            .justify_between()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme.list_hover))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.execute_palette_command(cmd.clone(), window, cx);
                                            }))
                                            .child(
                                                h_flex()
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .gap_2()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_color(theme.primary)
                                                            .child(item.icon),
                                                    )
                                                    .child(
                                                        v_flex()
                                                            .flex_1()
                                                            .min_w(px(0.0))
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .font_medium()
                                                                    .text_color(theme.foreground)
                                                                    .truncate()
                                                                    .child(item.title),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(theme.muted_foreground)
                                                                    .truncate()
                                                                    .child(item.subtitle),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap_1p5()
                                                    .items_center()
                                                    .flex_shrink_0()
                                                    .when(!item.shortcut.is_empty(), |el| {
                                                        el.child(
                                                            div()
                                                                .px_1p5()
                                                                .py_0p5()
                                                                .rounded(px(3.0))
                                                                .bg(theme.muted)
                                                                .font_family(theme.mono_font_family.clone())
                                                                .text_xs()
                                                                .text_color(theme.muted_foreground)
                                                                .child(item.shortcut),
                                                        )
                                                    })
                                                    .child(
                                                        div()
                                                            .px_1p5()
                                                            .py_0p5()
                                                            .rounded(px(3.0))
                                                            .bg(theme.secondary)
                                                            .text_xs()
                                                            .text_color(theme.muted_foreground)
                                                            .child(item.category),
                                                    ),
                                            )
                                    }))
                                    .into_any_element()
                            }),
                    ),
            )
    }
}
