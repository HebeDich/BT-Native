//! Full SSH & Windows RDP Host Inventory sidebar:
//! - Add & Edit SSH/RDP hosts (Group, Proxy, Password/PrivateKey, Linux SSH vs Windows RDP, Auto-Record)
//! - Test Connection (round-trip latency + remote `uname -sn`)
//! - SSH Group filter pills + Group Manager
//! - Encrypted SSH Backup Export & Import (compatible with `bt-client` `term.js`)

use bt_core::{ExpireState, SshAuthType, evaluate_expire_state};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    date_picker::DatePicker,
    h_flex,
    input::Input,
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    Context, Hsla, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, Window, div, hsla, px,
};

use crate::state::{
    ActivitySection, ConfirmAction, date_picker_to_expire_ts, server_expire_presets,
};
use crate::workspace::MainWorkspace;

impl MainWorkspace {
    pub fn render_ssh_sidebar(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let hosts = self.filtered_ssh_hosts(cx);
        let groups = self.ssh_groups.clone();
        let sel_group = self.selected_ssh_group;
        let show_grp = self.show_ssh_group_mgr;
        let expire_only = self.ssh_expire_filter_only;
        let now_ts = chrono::Utc::now().timestamp();
        let expire_alert_cnt = self
            .ssh_hosts
            .iter()
            .filter(|h| {
                matches!(
                    evaluate_expire_state(h.end_time, now_ts),
                    ExpireState::Expired(_) | ExpireState::Soon(_)
                )
            })
            .count();

        v_flex()
            .w(px(295.0))
            .h_full()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .h(px(36.0))
                    .px_2p5()
                    .border_b_1()
                    .border_color(theme.border)
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(format!("主机 ({})", hosts.len())),
                    )
                    .child(
                        h_flex()
                            .gap_0p5()
                            .child(
                                Button::new("ssh-grp-btn")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Folder)
                                    .tooltip("管理 SSH 分组")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_ssh_group_mgr = !this.show_ssh_group_mgr;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ssh-local-shell-btn")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Terminal)
                                    .tooltip("打开本机终端 (PowerShell / CMD / Shell)")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_local_shell_tab(
                                            bt_core::default_local_shell(),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("ssh-ext-imp-btn")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::FolderPlus)
                                    .tooltip("从其他客户端导入会话 (~/.ssh/config / Xshell / MobaXterm / WindTerm / FinalShell / SecureCRT)")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.import_external_sessions_dialog(cx);
                                    })),
                            )
                            .child(
                                Button::new("ssh-imp-btn")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Upload)
                                    .tooltip("导入 SSH 备份文件 (.json，兼容原 bt-client)")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.import_ssh_with_dialog(cx);
                                    })),
                            )
                            .child(
                                Button::new("ssh-exp-btn")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Download)
                                    .tooltip("导出 SSH 加密备份 (ssh_import.json)")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.export_ssh_with_dialog(cx);
                                    })),
                            )
                            .child(
                                Button::new("btn-toggle-add-ssh")
                                    .primary()
                                    .xsmall()
                                    .icon(IconName::Plus)
                                    .label("新建")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_add_ssh_modal(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("btn-collapse-ssh-sidebar")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::PanelLeftClose)
                                    .tooltip("折叠主机列表 (Ctrl+Shift+B)")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ssh_sidebar_open = false;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            // Search + Group filter chips
            .child(
                v_flex()
                    .p_2()
                    .gap_1p5()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(Input::new(&self.ssh_search_input).cleanable(true))
                    .child(
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .child(self.ssh_group_pill("sg-all", "全部", -1, sel_group == -1, cx))
                            .child(self.ssh_group_pill("sg-0", "默认", 0, sel_group == 0, cx))
                            .children(groups.iter().map(|g| {
                                self.ssh_group_pill(
                                    &format!("sg-{}", g.group_id),
                                    &g.group_name,
                                    g.group_id,
                                    sel_group == g.group_id,
                                    cx,
                                )
                            }))
                            .when(expire_alert_cnt > 0 || expire_only, |el| {
                                el.child(
                                    Button::new("sg-expiring")
                                        .xsmall()
                                        .when(expire_only, |b| b.primary())
                                        .when(!expire_only, |b| b.outline())
                                        .label(format!("临期 {expire_alert_cnt}"))
                                        .tooltip("筛选 30 天内到期或已过期的主机")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ssh_expire_filter_only =
                                                !this.ssh_expire_filter_only;
                                            cx.notify();
                                        })),
                                )
                            }),
                    ),
            )
            // SSH Group Manager
            .when(show_grp, |this| {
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
                                .child(div().flex_1().child(Input::new(&self.new_ssh_group_input)))
                                .child(
                                    Button::new("btn-add-sg")
                                        .primary()
                                        .xsmall()
                                        .label("添加")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.create_ssh_group_action(window, cx);
                                        })),
                                ),
                        )
                        .child(h_flex().gap_1().flex_wrap().children(groups.iter().map(|g| {
                            let gid = g.group_id;
                            let gname = g.group_name.clone();
                            h_flex()
                                .gap_1()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(4.0))
                                .bg(theme.background)
                                .border_1()
                                .border_color(theme.border)
                                .items_center()
                                .child(div().text_xs().child(g.group_name.clone()))
                                .child(
                                    Button::new(format!("del-sg-{gid}"))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::X)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.request_confirm(
                                                ConfirmAction::DeleteSshGroup {
                                                    id: gid,
                                                    name: gname.clone(),
                                                },
                                                cx,
                                            );
                                        })),
                                )
                        }))),
                )
            })
            // Host list
            .child(
                div()
                    .id("ssh-host-list")
                    .flex_1()
                    .overflow_y_scroll()
                    .p_1p5()
                    .child(if hosts.is_empty() {
                        let has_any = !self.ssh_hosts.is_empty();
                        v_flex()
                            .w_full()
                            .py_10()
                            .px_3()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .size(px(36.0))
                                    .rounded_full()
                                    .bg(theme.secondary)
                                    .text_color(theme.muted_foreground)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(IconName::Terminal),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(theme.foreground)
                                    .child(if has_any {
                                        "无匹配主机"
                                    } else {
                                        "暂无 SSH / RDP 主机"
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(if has_any {
                                        "尝试清空搜索或切换分组"
                                    } else {
                                        "新建主机或导入备份文件"
                                    }),
                            )
                            .child(if has_any && expire_only {
                                Button::new("ssh-clear-exp-filter")
                                    .outline()
                                    .xsmall()
                                    .label("显示全部主机")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ssh_expire_filter_only = false;
                                        cx.notify();
                                    }))
                                    .into_any_element()
                            } else if !has_any {
                                Button::new("ssh-empty-add")
                                    .primary()
                                    .xsmall()
                                    .icon(IconName::Plus)
                                    .label("新建主机")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_add_ssh_modal(window, cx);
                                    }))
                                    .into_any_element()
                            } else {
                                div().into_any_element()
                            })
                            .into_any_element()
                    } else {
                        v_flex()
                            .gap_1()
                            .children(hosts.into_iter().map(|h| {
                                let ssh_id = h.ssh_id;
                                let h_edit = h.clone();
                                let del_title = h.title.clone();
                                let is_rdp = h.os_type.eq_ignore_ascii_case("windows");
                                let has_proxy = h.proxy_id > 0;
                                let now_ts = chrono::Utc::now().timestamp();
                                let exp_state = bt_core::evaluate_expire_state(h.end_time, now_ts);
                                let exp_badge = bt_core::expire_short_label(exp_state, h.end_time).map(|lbl| {
                                    let (fg, bg) = match exp_state {
                                        bt_core::ExpireState::Expired(_) => (theme.danger, theme.danger.opacity(0.14)),
                                        bt_core::ExpireState::Soon(_) => (theme.warning, theme.warning.opacity(0.15)),
                                        _ => (theme.muted_foreground, theme.secondary),
                                    };
                                    (lbl, fg, bg)
                                });
                                let addr = if self.hide_ip {
                                    format!("{}@••••:{}", h.username, h.port)
                                } else {
                                    format!("{}@{}:{}", h.username, h.host, h.port)
                                };
                                let addr = if !h.renew_price.trim().is_empty() {
                                    format!("{addr} · {}", h.renew_price.trim())
                                } else {
                                    addr
                                };
                                h_flex()
                                    .id(format!("ssh-row-{ssh_id}"))
                                    .px_2()
                                    .py_1p5()
                                    .gap_1p5()
                                    .rounded(px(6.0))
                                    .justify_between()
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme.list_hover))
                                    .on_click(cx.listener(move |this, ev: &gpui_kit::ClickEvent, window, cx| {
                                        if ev.click_count() >= 2 {
                                            this.connect_host_action(ssh_id, window, cx);
                                        }
                                    }))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .overflow_hidden()
                                            .child(
                                                h_flex()
                                                    .w_full()
                                                    .min_w(px(0.0))
                                                    .gap_1()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w(px(0.0))
                                                            .truncate()
                                                            .text_xs()
                                                            .font_medium()
                                                            .text_color(theme.foreground)
                                                            .child(h.title.clone()),
                                                    )
                                                    .when(has_proxy, |el| {
                                                        el.child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .text_color(theme.info)
                                                                .child(IconName::Shield),
                                                        )
                                                    })
                                                    .when(is_rdp, |el| {
                                                        el.child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .px_1()
                                                                .rounded(px(3.0))
                                                                .bg(theme.secondary)
                                                                .text_xs()
                                                                .text_color(theme.info)
                                                                .child("RDP"),
                                                        )
                                                    })
                                                    .when_some(exp_badge, |el, (lbl, fg, bg)| {
                                                        el.child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .px_1()
                                                                .rounded(px(3.0))
                                                                .bg(bg)
                                                                .text_xs()
                                                                .text_color(fg)
                                                                .child(lbl),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child(addr),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .flex_shrink_0()
                                            .gap_0p5()
                                            .child(
                                                Button::new(format!("ssh-conn-{ssh_id}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(if is_rdp {
                                                        IconName::ExternalLink
                                                    } else {
                                                        IconName::Terminal
                                                    })
                                                    .tooltip(if is_rdp {
                                                        "启动 Windows RDP 远程桌面"
                                                    } else {
                                                        "打开 SSH 终端（也可双击整行）"
                                                    })
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.connect_host_action(ssh_id, window, cx);
                                                    })),
                                            )
                                            .when(!is_rdp, |row| {
                                                row.child(
                                                    Button::new(format!("ssh-ide-{ssh_id}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .icon(IconName::Code)
                                                        .tooltip("在 OxideTerm Mini IDE 中打开远程项目")
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            this.open_mini_ide_for_host(
                                                                ssh_id, None, None, window, cx,
                                                            );
                                                        })),
                                                )
                                            })
                                            .child(
                                                Button::new(format!("ssh-edit-{ssh_id}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Pencil)
                                                    .tooltip("编辑主机")
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.begin_edit_ssh_host(
                                                            h_edit.clone(),
                                                            window,
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                Button::new(format!("ssh-del-{ssh_id}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Trash)
                                                    .tooltip("删除主机")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.request_confirm(
                                                            ConfirmAction::DeleteSshHost {
                                                                id: ssh_id,
                                                                title: del_title.clone(),
                                                            },
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
    }

    /// Full-window centered modal dialog for adding or editing SSH / Windows RDP hosts.
    pub fn render_ssh_modal(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let editing = self.editing_ssh_id > 0;
        let is_windows = self.ssh_form_is_windows;
        let auth_mode = self.ssh_form_auth_type;
        let auto_rec = self.ssh_form_recording;
        let form_gid = self.ssh_form_group_id;
        let form_pid = self.ssh_form_proxy_id;
        let show_add_group = self.show_ssh_form_add_group;
        let groups = self.ssh_groups.clone();
        let proxies = self.proxies.clone();
        let test_msg = self.ssh_test_status.clone();
        let err_msg = self.ssh_form_error.clone();

        let title_text = if editing {
            let cur_title = self.sf_title.read(cx).value().trim().to_string();
            if cur_title.is_empty() {
                "编辑主机".to_string()
            } else {
                format!("编辑 {cur_title}")
            }
        } else {
            "新建主机".to_string()
        };

        let expire_preview: Option<(Hsla, String)> = {
            let ts = date_picker_to_expire_ts(self.sf_expire.read(cx).date());
            if ts <= 0 {
                None
            } else {
                let now = chrono::Utc::now().timestamp();
                match evaluate_expire_state(ts, now) {
                    ExpireState::Expired(d) => Some((theme.danger, format!("已过期 {d} 天"))),
                    ExpireState::Soon(0) => Some((theme.warning, "今日到期".into())),
                    ExpireState::Soon(d) => Some((theme.warning, format!("剩余 {d} 天（即将到期）"))),
                    ExpireState::Normal(d) => Some((theme.success, format!("剩余 {d} 天"))),
                    ExpireState::Unset => None,
                }
            }
        };

        let form_row = |label: &'static str, content: gpui_kit::AnyElement| {
            h_flex()
                .w_full()
                .items_start()
                .gap_3()
                .child(
                    div()
                        .w(px(68.0))
                        .pt(px(6.0))
                        .flex_shrink_0()
                        .text_xs()
                        .font_medium()
                        .text_color(theme.muted_foreground)
                        .child(label),
                )
                .child(div().flex_1().min_w(px(0.0)).child(content))
        };

        div()
            .id("ssh-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(hsla(0.0, 0.0, 0.0, 0.5))
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .occlude()
            .child(
                v_flex()
                    .id("ssh-modal-card")
                    .w(px(540.0))
                    .max_w_full()
                    .max_h_full()
                    .rounded(px(10.0))
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .overflow_hidden()
                    .occlude()
                    // Header
                    .child(
                        h_flex()
                            .w_full()
                            .h(px(46.0))
                            .px_5()
                            .border_b_1()
                            .border_color(theme.border)
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .truncate()
                                    .child(title_text),
                            )
                            .child(
                                Button::new("ssh-modal-close")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::X)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_ssh_modal(cx);
                                    })),
                            ),
                    )
                    // Body
                    .child(
                        v_flex()
                            .id("ssh-modal-body")
                            .flex_1()
                            .min_h(px(0.0))
                            .p_5()
                            .gap_3()
                            .overflow_y_scroll()
                            // Protocol switcher
                            .child(
                                h_flex()
                                    .w_full()
                                    .p_1()
                                    .gap_1()
                                    .rounded(px(6.0))
                                    .bg(theme.secondary)
                                    .border_1()
                                    .border_color(theme.border)
                                    .child(
                                        div().flex_1().child(
                                            Button::new("sf-os-linux")
                                                .w_full()
                                                .small()
                                                .when(!is_windows, |b| b.primary())
                                                .when(is_windows, |b| b.ghost())
                                                .icon(IconName::Terminal)
                                                .label("Linux SSH")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.ssh_form_is_windows = false;
                                                    this.ssh_form_error.clear();
                                                    let p = this.sf_port.read(cx).value().trim().to_string();
                                                    if p == "3389" || p.is_empty() {
                                                        this.sf_port.update(cx, |s, cx| s.set_value("22", window, cx));
                                                    }
                                                    let u = this.sf_user.read(cx).value().trim().to_string();
                                                    if u == "Administrator" || u.is_empty() {
                                                        this.sf_user.update(cx, |s, cx| s.set_value("root", window, cx));
                                                    }
                                                    cx.notify();
                                                })),
                                        ),
                                    )
                                    .child(
                                        div().flex_1().child(
                                            Button::new("sf-os-win")
                                                .w_full()
                                                .small()
                                                .when(is_windows, |b| b.primary())
                                                .when(!is_windows, |b| b.ghost())
                                                .icon(IconName::ExternalLink)
                                                .label("Windows RDP")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.ssh_form_is_windows = true;
                                                    this.ssh_form_error.clear();
                                                    let p = this.sf_port.read(cx).value().trim().to_string();
                                                    if p == "22" || p.is_empty() {
                                                        this.sf_port.update(cx, |s, cx| s.set_value("3389", window, cx));
                                                    }
                                                    let u = this.sf_user.read(cx).value().trim().to_string();
                                                    if u == "root" || u.is_empty() {
                                                        this.sf_user.update(cx, |s, cx| s.set_value("Administrator", window, cx));
                                                    }
                                                    cx.notify();
                                                })),
                                        ),
                                    ),
                            )
                            .child(form_row(
                                "名称",
                                Input::new(&self.sf_title).into_any_element(),
                            ))
                            .child(form_row(
                                "主机地址",
                                h_flex()
                                    .w_full()
                                    .gap_2()
                                    .child(div().flex_1().child(Input::new(&self.sf_host)))
                                    .child(div().w(px(88.0)).child(Input::new(&self.sf_port)))
                                    .into_any_element(),
                            ))
                            .child(form_row(
                                "用户名",
                                Input::new(&self.sf_user).into_any_element(),
                            ))
                            .when(!is_windows, |el| {
                                el.child(form_row(
                                    "认证方式",
                                    h_flex()
                                        .w_full()
                                        .gap_1p5()
                                        .items_center()
                                        .flex_wrap()
                                        .child(
                                            Button::new("sf-auth-pwd")
                                                .xsmall()
                                                .label("密码认证")
                                                .when(auth_mode == SshAuthType::Password, |b| b.primary())
                                                .when(auth_mode != SshAuthType::Password, |b| b.outline())
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ssh_form_auth_type = SshAuthType::Password;
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("sf-auth-key")
                                                .xsmall()
                                                .label("私钥认证")
                                                .when(auth_mode == SshAuthType::PrivateKey, |b| b.primary())
                                                .when(auth_mode != SshAuthType::PrivateKey, |b| b.outline())
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ssh_form_auth_type = SshAuthType::PrivateKey;
                                                    cx.notify();
                                                })),
                                        )
                                        .child(div().pl_2().child(
                                            Button::new("sf-rec-toggle")
                                                .xsmall()
                                                .icon(IconName::Video)
                                                .label(if auto_rec { "自动录屏:开" } else { "自动录屏:关" })
                                                .when(auto_rec, |b| b.primary())
                                                .when(!auto_rec, |b| b.ghost())
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ssh_form_recording = !this.ssh_form_recording;
                                                    cx.notify();
                                                })),
                                        ))
                                        .into_any_element(),
                                ))
                            })
                            .child(if !is_windows && auth_mode == SshAuthType::PrivateKey {
                                form_row(
                                    "私钥",
                                    h_flex()
                                        .w_full()
                                        .gap_1p5()
                                        .items_center()
                                        .child(div().flex_1().child(Input::new(&self.sf_private_key)))
                                        .child(
                                            Button::new("sf-pick-key-file")
                                                .outline()
                                                .small()
                                                .icon(IconName::FolderOpen)
                                                .label("选择文件")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.pick_ssh_private_key_file(window, cx);
                                                })),
                                        )
                                        .into_any_element(),
                                )
                            } else {
                                form_row(
                                    "登录密码",
                                    Input::new(&self.sf_password).mask_toggle().into_any_element(),
                                )
                            })
                            // Group selector + inline quick add
                            .child(form_row(
                                "分组",
                                v_flex()
                                    .w_full()
                                    .gap_1p5()
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap_1p5()
                                            .flex_wrap()
                                            .items_center()
                                            .child(self.sf_group_btn("sfg-0", "默认", 0, form_gid, cx))
                                            .children(groups.iter().map(|g| {
                                                self.sf_group_btn(
                                                    &format!("sfg-{}", g.group_id),
                                                    &g.group_name,
                                                    g.group_id,
                                                    form_gid,
                                                    cx,
                                                )
                                            }))
                                            .child(
                                                Button::new("sf-toggle-add-group")
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Plus)
                                                    .label("添加分组")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.show_ssh_form_add_group =
                                                            !this.show_ssh_form_add_group;
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    .when(show_add_group, |col| {
                                        col.child(
                                            h_flex()
                                                .gap_1p5()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .child(Input::new(&self.new_ssh_group_input)),
                                                )
                                                .child(
                                                    Button::new("sf-confirm-add-group")
                                                        .primary()
                                                        .xsmall()
                                                        .label("创建")
                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                            this.create_ssh_group_action(window, cx);
                                                        })),
                                                ),
                                        )
                                    })
                                    .into_any_element(),
                            ))
                            // Proxy selector + quick jump
                            .child(form_row(
                                "代理",
                                h_flex()
                                    .w_full()
                                    .gap_1p5()
                                    .flex_wrap()
                                    .items_center()
                                    .child(self.sf_proxy_btn("sfp-0", "直连", 0, form_pid, cx))
                                    .children(proxies.iter().map(|pr| {
                                        self.sf_proxy_btn(
                                            &format!("sfp-{}", pr.proxy_id),
                                            &format!("{} ({})", pr.proxy_name, pr.proxy_ip),
                                            pr.proxy_id,
                                            form_pid,
                                            cx,
                                        )
                                    }))
                                    .child(
                                        Button::new("sf-manage-proxy")
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::Plus)
                                            .label("添加代理")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.close_ssh_modal(cx);
                                                this.active_section = ActivitySection::Proxies;
                                                cx.notify();
                                            })),
                                    )
                                    .into_any_element(),
                            ))
                            // Real DatePicker + renewal price
                            .child(form_row(
                                "到期时间",
                                v_flex()
                                    .w_full()
                                    .gap_1()
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap_2()
                                            .child(
                                                div().flex_1().child(
                                                    DatePicker::new(&self.sf_expire)
                                                        .cleanable(true)
                                                        .presets(server_expire_presets())
                                                        .placeholder("选择到期日期（留空为长期）"),
                                                ),
                                            )
                                            .child(
                                                div()
                                                    .w(px(150.0))
                                                    .child(Input::new(&self.sf_renew_price)),
                                            ),
                                    )
                                    .when_some(expire_preview, |col, (color, text)| {
                                        col.child(div().text_xs().text_color(color).child(text))
                                    })
                                    .into_any_element(),
                            )),
                    )
                    // Inline connection test / validation banner
                    .when(!err_msg.is_empty(), |card| {
                        card.child(
                            div()
                                .w_full()
                                .px_5()
                                .py_2()
                                .bg(theme.danger.opacity(0.1))
                                .border_t_1()
                                .border_color(theme.danger.opacity(0.25))
                                .text_xs()
                                .text_color(theme.danger)
                                .child(err_msg),
                        )
                    })
                    .when(self.ssh_form_error.is_empty() && !test_msg.is_empty(), |card| {
                        let is_fail = test_msg.contains("失败") || test_msg.contains("请先");
                        card.child(
                            div()
                                .w_full()
                                .px_5()
                                .py_2()
                                .bg(if is_fail {
                                    theme.danger.opacity(0.08)
                                } else {
                                    theme.info.opacity(0.1)
                                })
                                .border_t_1()
                                .border_color(theme.border)
                                .text_xs()
                                .text_color(if is_fail { theme.danger } else { theme.info })
                                .child(test_msg),
                        )
                    })
                    // Footer
                    .child(
                        h_flex()
                            .w_full()
                            .px_5()
                            .py_3()
                            .bg(theme.secondary.opacity(0.45))
                            .border_t_1()
                            .border_color(theme.border)
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                div().child(if !is_windows {
                                    Button::new("btn-test-ssh")
                                        .outline()
                                        .small()
                                        .icon(IconName::Wifi)
                                        .label("测试连接")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.test_ssh_form_connection(cx);
                                        }))
                                        .into_any_element()
                                } else {
                                    div().into_any_element()
                                }),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("btn-cancel-ssh")
                                            .outline()
                                            .small()
                                            .label("取消")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.close_ssh_modal(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("btn-save-ssh")
                                            .primary()
                                            .small()
                                            .icon(IconName::Check)
                                            .label(if editing { "保存" } else { "创建" })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.save_ssh_form(window, cx);
                                            })),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn ssh_group_pill(
        &self,
        id: &str,
        label: &str,
        gid: i64,
        active: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let btn = Button::new(id.to_string()).xsmall().label(label.to_string());
        let btn = if active { btn.primary() } else { btn.ghost() };
        btn.on_click(cx.listener(move |this, _, _, cx| {
            this.selected_ssh_group = gid;
            cx.notify();
        }))
    }

    fn sf_group_btn(
        &self,
        id: &str,
        label: &str,
        gid: i64,
        current: i64,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let btn = Button::new(id.to_string()).xsmall().label(label.to_string());
        let btn = if gid == current { btn.primary() } else { btn.outline() };
        btn.on_click(cx.listener(move |this, _, _, cx| {
            this.ssh_form_group_id = gid;
            cx.notify();
        }))
    }

    fn sf_proxy_btn(
        &self,
        id: &str,
        label: &str,
        pid: i64,
        current: i64,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let btn = Button::new(id.to_string()).xsmall().label(label.to_string());
        let btn = if pid == current { btn.primary() } else { btn.outline() };
        btn.on_click(cx.listener(move |this, _, _, cx| {
            this.ssh_form_proxy_id = pid;
            cx.notify();
        }))
    }
}
