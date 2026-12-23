//! Complete OxideTerm-aligned Right Host-Tools Panel:
//! - Full SFTP File Manager (mkdir, touch, upload, download, rename, chmod/chown, remote editor, open local dir)
//! - Live `/proc` Host Telemetry Monitor
//! - Quick Commands / Snippets (Add, Edit, Send to Active, Broadcast to ALL Open Terminals)
//! - Session Recording toggle
//! - Panel Download Manager (`panel_download` progress & history)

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
    Window, div, px,
};

use crate::state::{RightToolSection, WorkspaceTab, format_human_bytes};
use crate::workspace::MainWorkspace;

impl MainWorkspace {
    pub fn render_right_host_tools(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let active_tool = self.right_tool;

        v_flex()
            .w(px(330.0))
            .h_full()
            .bg(theme.sidebar)
            .border_l_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .h(px(36.0))
                    .px_3()
                    .border_b_1()
                    .border_color(theme.border)
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(match active_tool {
                                RightToolSection::Sftp => "SFTP 文件管理器",
                                RightToolSection::Monitor => "主机实时监控 (/proc)",
                                RightToolSection::Snippets => "快捷命令 & 广播发送",
                                RightToolSection::Recording => "会话录像审计",
                                RightToolSection::Downloads => "面板下载管理器",
                            }),
                    )
                    .child(
                        Button::new("btn-close-right-drawer")
                            .ghost()
                            .xsmall()
                            .icon(IconName::X)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.right_drawer_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(match active_tool {
                RightToolSection::Sftp => self.render_sftp_tool(cx).into_any_element(),
                RightToolSection::Monitor => self.render_monitor_tool(cx).into_any_element(),
                RightToolSection::Snippets => self.render_snippets_tool(cx).into_any_element(),
                RightToolSection::Recording => self.render_recording_tool(cx).into_any_element(),
                RightToolSection::Downloads => self.render_downloads_tool(cx).into_any_element(),
            })
    }

    fn active_terminal_tab_index(&self) -> Option<usize> {
        let id = self.active_tab_id?;
        self.tabs
            .iter()
            .position(|t| t.id() == id && matches!(t, WorkspaceTab::Terminal(_)))
    }

    fn render_sftp_tool(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(tab_idx) = self.active_terminal_tab_index() else {
            return div()
                .p_4()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("请先打开并选中一个 SSH 终端标签页")
                .into_any_element();
        };

        let (tab_id, ssh_id, current_path, entries, users, status_msg, has_sftp) =
            match &self.tabs[tab_idx] {
                WorkspaceTab::Terminal(t) => match t.active_pane() {
                    Some(p) => (
                        t.id,
                        p.ssh_id,
                        p.sftp_path.clone(),
                        p.sftp_entries.clone(),
                        p.sftp_users.clone(),
                        p.sftp_status.clone(),
                        p.sftp.is_some(),
                    ),
                    None => return div().into_any_element(),
                },
                _ => return div().into_any_element(),
            };

        let parent_path = {
            let trimmed = current_path.trim_end_matches('/');
            match trimmed.rfind('/') {
                Some(0) | None => "/".to_string(),
                Some(pos) => trimmed[..pos].to_string(),
            }
        };
        let show_ops = self.show_sftp_ops_panel;
        let selected_target = self.sftp_selected_target.clone();
        let dl_dir = self.services.downloads_dir.clone();

        v_flex()
            .flex_1()
            .overflow_hidden()
            // Path toolbar
            .child(
                h_flex()
                    .p_2()
                    .gap_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .items_center()
                    .child(
                        Button::new("sftp-up")
                            .ghost()
                            .xsmall()
                            .icon(IconName::ArrowLeft)
                            .tooltip("上级目录")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.sftp_navigate(tab_id, parent_path.clone(), cx);
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(theme.background)
                            .border_1()
                            .border_color(theme.border)
                            .text_xs()
                            .text_color(theme.foreground)
                            .overflow_hidden()
                            .child(current_path.clone()),
                    )
                    .child(
                        Button::new("sftp-upload-picker")
                            .primary()
                            .xsmall()
                            .icon(IconName::Upload)
                            .tooltip("选择本地文件上传到当前目录 (支持多选)")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.sftp_upload_with_dialog(tab_id, cx);
                            })),
                    )
                    .child(
                        Button::new("sftp-ops-toggle")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Plus)
                            .tooltip("新建文件/目录 · 重命名 · 改权限")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_sftp_ops_panel = !this.show_sftp_ops_panel;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("sftp-open-local-dl")
                            .ghost()
                            .xsmall()
                            .icon(IconName::FolderOpen)
                            .tooltip("打开本地下载目录")
                            .on_click(move |_, _, _| {
                                let _ = open::that(&dl_dir);
                            }),
                    )
                    .child(
                        Button::new("sftp-open-ide")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Code)
                            .tooltip("在 Mini IDE 中打开此目录")
                            .on_click(cx.listener({
                                let ide_dir = current_path.clone();
                                move |this, _, window, cx| {
                                    this.open_mini_ide_for_host(
                                        ssh_id,
                                        Some(ide_dir.clone()),
                                        Some(tab_id),
                                        window,
                                        cx,
                                    );
                                }
                            })),
                    )
                    .child(
                        Button::new("sftp-refresh")
                            .ghost()
                            .xsmall()
                            .icon(IconName::RefreshCw)
                            .tooltip("刷新目录")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.sftp_navigate(tab_id, current_path.clone(), cx);
                            })),
                    ),
            )
            // Inline SFTP operations bar (touch, mkdir, upload, rename, chmod/chown)
            .when(show_ops, |this| {
                this.child(
                    v_flex()
                        .p_2()
                        .gap_1p5()
                        .border_b_1()
                        .border_color(theme.border)
                        .bg(theme.secondary)
                        .child(
                            h_flex()
                                .gap_1()
                                .child(div().flex_1().child(Input::new(&self.sftp_new_name_input)))
                                .child(
                                    Button::new("sftp-touch")
                                        .outline()
                                        .xsmall()
                                        .label("建文件")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.sftp_create_entry(tab_id, false, window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("sftp-mkdir")
                                        .primary()
                                        .xsmall()
                                        .label("建目录")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.sftp_create_entry(tab_id, true, window, cx);
                                        })),
                                ),
                        )
                        .when_some(selected_target.clone(), |el, target_path| {
                            let tp_ren = target_path.clone();
                            let tp_chm = target_path.clone();
                            el.child(
                                v_flex()
                                    .pt_1()
                                    .gap_1()
                                    .border_t_1()
                                    .border_color(theme.border)
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(theme.primary)
                                            .child(format!("已选: {target_path}")),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .child(div().flex_1().child(Input::new(&self.sftp_rename_input)))
                                            .child(
                                                Button::new("sftp-do-rename")
                                                    .outline()
                                                    .xsmall()
                                                    .label("重命名")
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.sftp_rename_entry(
                                                            tab_id,
                                                            tp_ren.clone(),
                                                            window,
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .child(div().w(px(72.0)).child(Input::new(&self.sftp_chmod_input)))
                                            .child(div().flex_1().child(Input::new(&self.sftp_chown_input)))
                                            .child(
                                                Button::new("sftp-do-chmod")
                                                    .primary()
                                                    .xsmall()
                                                    .label("改权限")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.sftp_apply_chmod_chown(
                                                            tab_id,
                                                            tp_chm.clone(),
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    )
                                    .when(!users.is_empty(), |u_el| {
                                        u_el.child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(format!(
                                                    "系统用户: {}",
                                                    users
                                                        .iter()
                                                        .take(5)
                                                        .map(|u| format!("{}({}:{})", u.name, u.uid, u.gid))
                                                        .collect::<Vec<_>>()
                                                        .join(", ")
                                                )),
                                        )
                                    }),
                            )
                        }),
                )
            })
            .when(!status_msg.is_empty(), |this| {
                this.child(
                    div()
                        .px_2()
                        .py_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .border_b_1()
                        .border_color(theme.border)
                        .child(status_msg),
                )
            })
            // Directory listing
            .child(
                div()
                    .id("sftp-entries-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .p_1p5()
                    .child(if !has_sftp {
                        div()
                            .p_3()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("正在初始化 SFTP 通道...")
                            .into_any_element()
                    } else if entries.is_empty() {
                        div()
                            .p_3()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("目录为空或点击右上角刷新加载")
                            .into_any_element()
                    } else {
                        v_flex()
                            .gap_0p5()
                            .children(entries.into_iter().enumerate().map(|(i, e)| {
                                let full_path = e.full_path.clone();
                                let full_path_sel = e.full_path.clone();
                                let full_path_dl = e.full_path.clone();
                                let full_path_del = e.full_path.clone();
                                let is_dir = e.is_dir;
                                let mode_oct = format!("{:03o}", e.permissions & 0o777);
                                let meta_str = if is_dir {
                                    e.mode_string()
                                } else {
                                    format!("{} · {}", format_human_bytes(e.size), e.mode_string())
                                };

                                h_flex()
                                    .id(format!("sftp-row-{i}"))
                                    .px_2()
                                    .py_1()
                                    .rounded(px(4.0))
                                    .items_center()
                                    .justify_between()
                                    .hover(|s| s.bg(theme.list_hover))
                                    .child(
                                        h_flex()
                                            .flex_1()
                                            .gap_1p5()
                                            .items_center()
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .text_color(if is_dir {
                                                        theme.info
                                                    } else {
                                                        theme.muted_foreground
                                                    })
                                                    .child(if is_dir {
                                                        IconName::Folder
                                                    } else {
                                                        IconName::File
                                                    }),
                                            )
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .overflow_hidden()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(theme.foreground)
                                                            .child(e.name.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(theme.muted_foreground)
                                                            .child(meta_str),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_0p5()
                                            .child(if is_dir {
                                                Button::new(format!("sftp-open-dir-{i}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::ChevronRight)
                                                    .tooltip("进入目录")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.sftp_navigate(tab_id, full_path.clone(), cx);
                                                    }))
                                                    .into_any_element()
                                            } else {
                                                Button::new(format!("sftp-edit-{i}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Code)
                                                    .tooltip("在内置代码编辑器打开")
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.open_remote_file_editor(
                                                            tab_id,
                                                            full_path.clone(),
                                                            window,
                                                            cx,
                                                        );
                                                    }))
                                                    .into_any_element()
                                            })
                                            .child(
                                                Button::new(format!("sftp-prop-{i}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Pencil)
                                                    .tooltip("重命名 / 改权限")
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.select_sftp_target(
                                                            full_path_sel.clone(),
                                                            mode_oct.clone(),
                                                            window,
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .when(!is_dir, |row| {
                                                row.child(
                                                    Button::new(format!("sftp-dl-{i}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .icon(IconName::Download)
                                                        .tooltip("另存到本地...")
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.sftp_download_with_dialog(
                                                                tab_id,
                                                                full_path_dl.clone(),
                                                                cx,
                                                            );
                                                        })),
                                                )
                                            })
                                            .child(
                                                Button::new(format!("sftp-rm-{i}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Trash)
                                                    .tooltip("删除")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.sftp_delete_entry(
                                                            tab_id,
                                                            full_path_del.clone(),
                                                            is_dir,
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
            .into_any_element()
    }

    fn render_monitor_tool(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(tab_idx) = self.active_terminal_tab_index() else {
            return div()
                .p_4()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("请先打开并选中一个 SSH 终端标签页")
                .into_any_element();
        };

        let (tab_id, telemetry) = match &self.tabs[tab_idx] {
            WorkspaceTab::Terminal(t) => (t.id, t.active_pane().and_then(|p| p.telemetry.clone())),
            _ => return div().into_any_element(),
        };

        v_flex()
            .id("monitor-scroll")
            .flex_1()
            .p_3()
            .gap_2p5()
            .overflow_y_scroll()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("通过 SFTP 直读远程 /proc"),
                    )
                    .child(
                        Button::new("btn-sample-telemetry")
                            .outline()
                            .xsmall()
                            .icon(IconName::RefreshCw)
                            .label("立即采样")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.sample_terminal_telemetry(tab_id, cx);
                            })),
                    ),
            )
            .child(match telemetry {
                None => div()
                    .p_3()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("尚未采集数据，点击「立即采样」刷新指标。")
                    .into_any_element(),
                Some(t) => v_flex()
                    .gap_2()
                    .child(self.metric_block(
                        "系统概览",
                        &format!("{} · 运行 {} 天", t.os_release, t.uptime_days),
                        &format!(
                            "Load: {:.2} / {:.2} / {:.2} · 进程: {}/{}",
                            t.load_one, t.load_five, t.load_fifteen, t.process_running, t.process_total
                        ),
                        None,
                        cx,
                    ))
                    .child(self.metric_block(
                        &format!("CPU ({} 核)", t.cpu_cores),
                        &format!("{:.1}%", t.cpu_percent),
                        &t.cpu_model,
                        Some(t.cpu_percent),
                        cx,
                    ))
                    .child(self.metric_block(
                        "内存",
                        &format!(
                            "{} / {} ({:.1}%)",
                            format_human_bytes(t.mem_used_bytes),
                            format_human_bytes(t.mem_total_bytes),
                            t.mem_percent
                        ),
                        &format!(
                            "Swap: {} / {}",
                            format_human_bytes(t.swap_used_bytes),
                            format_human_bytes(t.swap_total_bytes)
                        ),
                        Some(t.mem_percent),
                        cx,
                    ))
                    .child(self.metric_block(
                        "网络 IO",
                        &format!(
                            "↓ {}/s · ↑ {}/s",
                            format_human_bytes(t.net_rx_per_sec),
                            format_human_bytes(t.net_tx_per_sec)
                        ),
                        &format!(
                            "累计 ↓ {} · ↑ {}",
                            format_human_bytes(t.net_rx_bytes),
                            format_human_bytes(t.net_tx_bytes)
                        ),
                        None,
                        cx,
                    ))
                    .child(self.metric_block(
                        "磁盘 IO",
                        &format!(
                            "读 {}/s · 写 {}/s",
                            format_human_bytes(t.disk_read_per_sec),
                            format_human_bytes(t.disk_write_per_sec)
                        ),
                        &format!("IOPS: {}", t.disk_iops),
                        None,
                        cx,
                    ))
                    .into_any_element(),
            })
            .into_any_element()
    }

    fn metric_block(
        &self,
        title: &str,
        primary: &str,
        detail: &str,
        percent: Option<f64>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        v_flex()
            .p_2p5()
            .gap_1()
            .rounded(px(5.0))
            .bg(theme.background)
            .border_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(title.to_string()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.primary)
                            .child(primary.to_string()),
                    ),
            )
            .when_some(percent, |el, pct| {
                let ratio = (pct / 100.0).clamp(0.0, 1.0) as f32;
                let bar_color = if pct > 85.0 {
                    theme.danger
                } else if pct > 65.0 {
                    theme.warning
                } else {
                    theme.primary
                };
                el.child(
                    div()
                        .w_full()
                        .h(px(4.0))
                        .rounded_full()
                        .bg(theme.secondary)
                        .overflow_hidden()
                        .child(div().h_full().w(gpui_kit::relative(ratio)).bg(bar_color)),
                )
            })
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(detail.to_string()),
            )
    }

    fn render_snippets_tool(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let shells = self.common_shells.clone();
        let editing = self.editing_snippet_id > 0;

        v_flex()
            .flex_1()
            .p_2()
            .gap_2()
            .overflow_hidden()
            .child(
                v_flex()
                    .gap_1()
                    .p_2()
                    .rounded(px(5.0))
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .child(Input::new(&self.snippet_title_input))
                    .child(Input::new(&self.snippet_cmd_input))
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_1()
                            .when(editing, |el| {
                                el.child(
                                    Button::new("btn-cancel-snip")
                                        .ghost()
                                        .xsmall()
                                        .label("取消")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.editing_snippet_id = 0;
                                            this.snippet_title_input
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            this.snippet_cmd_input
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                Button::new("btn-add-snippet")
                                    .primary()
                                    .xsmall()
                                    .icon(if editing { IconName::Save } else { IconName::Plus })
                                    .label(if editing { "更新命令" } else { "保存命令" })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_snippet_form(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id("snippets-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(
                        v_flex().gap_1p5().children(shells.into_iter().map(|s| {
                            let sid = s.shell_id;
                            let s_edit = s.clone();
                            v_flex()
                                .p_2()
                                .gap_1()
                                .rounded(px(5.0))
                                .bg(theme.background)
                                .border_1()
                                .border_color(theme.border)
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .text_color(theme.foreground)
                                                .child(format!("{} ({})", s.title, s.total)),
                                        )
                                        .child(
                                            h_flex()
                                                .gap_0p5()
                                                .child(
                                                    Button::new(format!("run-snip-{sid}"))
                                                        .primary()
                                                        .xsmall()
                                                        .icon(IconName::Play)
                                                        .tooltip("发送到当前活跃终端 (支持 {{param.name}} 参数模板)")
                                                        .on_click(cx.listener({
                                                            let s_run = s.clone();
                                                            move |this, _, window, cx| {
                                                                if let Some(aid) = this.active_tab_id {
                                                                    this.trigger_quick_command(
                                                                        aid, &s_run, false, window, cx,
                                                                    );
                                                                }
                                                            }
                                                        })),
                                                )
                                                .child(
                                                    Button::new(format!("bcast-snip-{sid}"))
                                                        .outline()
                                                        .xsmall()
                                                        .icon(IconName::Layers)
                                                        .tooltip("广播到全部已打开的 SSH 终端 (OxideTerm)")
                                                        .on_click(cx.listener({
                                                            let s_bcast = s.clone();
                                                            move |this, _, window, cx| {
                                                                if let Some(aid) = this.active_tab_id {
                                                                    this.trigger_quick_command(
                                                                        aid, &s_bcast, true, window, cx,
                                                                    );
                                                                }
                                                            }
                                                        })),
                                                )
                                                .child(
                                                    Button::new(format!("edit-snip-{sid}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .icon(IconName::Pencil)
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            this.begin_edit_snippet(
                                                                s_edit.clone(),
                                                                window,
                                                                cx,
                                                            );
                                                        })),
                                                )
                                                .child(
                                                    Button::new(format!("del-snip-{sid}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .icon(IconName::Trash)
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.delete_snippet(sid, cx);
                                                        })),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(s.content.clone()),
                                )
                        })),
                    ),
            )
            .into_any_element()
    }

    fn render_recording_tool(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(tab_idx) = self.active_terminal_tab_index() else {
            return div()
                .p_4()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("请先打开并选中一个 SSH 终端标签页")
                .into_any_element();
        };

        let (tab_id, is_recording) = match &self.tabs[tab_idx] {
            WorkspaceTab::Terminal(t) => (
                t.id,
                t.active_pane().is_some_and(|p| p.recorder.is_some()),
            ),
            _ => return div().into_any_element(),
        };

        v_flex()
            .flex_1()
            .p_3()
            .gap_3()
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
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(if is_recording {
                                "● 正在录制当前终端 (Asciicast v2)"
                            } else {
                                "当前会话未开启录屏"
                            }),
                    )
                    .child(
                        Button::new("btn-toggle-session-rec")
                            .small()
                            .when(is_recording, |b| b.danger())
                            .when(!is_recording, |b| b.primary())
                            .icon(IconName::Video)
                            .label(if is_recording { "停止录像" } else { "开始录像" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_terminal_recording(tab_id, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_downloads_tool(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let downloads = self.panel_downloads.clone();
        let dl_dir = self.services.downloads_dir.clone();

        v_flex()
            .flex_1()
            .p_2()
            .gap_2()
            .overflow_hidden()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        Button::new("dl-open-dir")
                            .outline()
                            .xsmall()
                            .icon(IconName::FolderOpen)
                            .label("打开下载目录")
                            .on_click(move |_, _, _| {
                                let _ = open::that(&dl_dir);
                            }),
                    )
                    .child(
                        Button::new("dl-refresh")
                            .ghost()
                            .xsmall()
                            .icon(IconName::RefreshCw)
                            .label("刷新")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reload_panel_downloads(cx);
                            })),
                    ),
            )
            .child(
                div()
                    .id("panel-dl-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(if downloads.is_empty() {
                        div()
                            .p_4()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("暂无面板下载记录。在宝塔面板内触发文件下载时将自动经本地反代拦截追踪。")
                            .into_any_element()
                    } else {
                        v_flex().gap_1p5().children(downloads.into_iter().map(|d| {
                            let did = d.download_id;
                            let status_txt = match d.status {
                                2 => "已完成",
                                1 => "下载中",
                                0 => "暂停",
                                _ => "失败",
                            };
                            v_flex()
                                .p_2()
                                .gap_1()
                                .rounded(px(5.0))
                                .bg(theme.background)
                                .border_1()
                                .border_color(theme.border)
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .text_color(theme.foreground)
                                                .child(d.filename.clone()),
                                        )
                                        .child(
                                            Button::new(format!("del-pdl-{did}"))
                                                .ghost()
                                                .xsmall()
                                                .icon(IconName::Trash)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.delete_panel_download_action(did, cx);
                                                })),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(format!(
                                            "{status_txt} · {}% · {} · {}",
                                            d.progress,
                                            format_human_bytes(d.received_size.max(0) as u64),
                                            d.speed
                                        )),
                                )
                        }))
                        .into_any_element()
                    }),
            )
            .into_any_element()
    }
}
