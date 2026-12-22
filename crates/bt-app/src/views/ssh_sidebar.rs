//! Full SSH & Windows RDP Host Inventory sidebar:
//! - Add & Edit SSH/RDP hosts (Group, Proxy, Password/PrivateKey, Linux SSH vs Windows RDP, Auto-Record)
//! - Test Connection (round-trip latency + remote `uname -sn`)
//! - SSH Group filter pills + Group Manager
//! - Encrypted SSH Backup Export & Import (compatible with `bt-client` `term.js`)

use bt_core::SshAuthType;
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
        let proxies = self.proxies.clone();
        let sel_group = self.selected_ssh_group;
        let show_add = self.show_add_ssh_form;
        let show_grp = self.show_ssh_group_mgr;
        let editing = self.editing_ssh_id > 0;
        let auth_mode = self.ssh_form_auth_type;
        let is_windows = self.ssh_form_is_windows;
        let auto_rec = self.ssh_form_recording;
        let form_gid = self.ssh_form_group_id;
        let form_pid = self.ssh_form_proxy_id;
        let test_msg = self.ssh_test_status.clone();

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
                                        if this.show_add_ssh_form && this.editing_ssh_id == 0 {
                                            this.show_add_ssh_form = false;
                                        } else {
                                            this.reset_ssh_form(window, cx);
                                            this.show_add_ssh_form = true;
                                        }
                                        cx.notify();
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
                            })),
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
                                            this.delete_ssh_group_action(gid, cx);
                                        })),
                                )
                        }))),
                )
            })
            // Add / Edit SSH/RDP Form
            .when(show_add, |this| {
                this.child(
                    v_flex()
                        .p_2()
                        .gap_1p5()
                        .border_b_1()
                        .border_color(theme.border)
                        .bg(theme.secondary)
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(theme.foreground)
                                .child(if editing { "编辑主机" } else { "新建主机" }),
                        )
                        .child(Input::new(&self.sf_title))
                        .child(
                            h_flex()
                                .gap_1()
                                .child(div().flex_1().child(Input::new(&self.sf_host)))
                                .child(div().w(px(64.0)).child(Input::new(&self.sf_port))),
                        )
                        .child(Input::new(&self.sf_user))
                        .child(
                            h_flex()
                                .gap_1()
                                .flex_wrap()
                                .child(
                                    Button::new("sf-os-linux")
                                        .xsmall()
                                        .label("Linux SSH")
                                        .when(!is_windows, |b| b.primary())
                                        .when(is_windows, |b| b.outline())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.ssh_form_is_windows = false;
                                            this.sf_port.update(cx, |s, cx| s.set_value("22", window, cx));
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("sf-os-win")
                                        .xsmall()
                                        .label("Windows RDP")
                                        .when(is_windows, |b| b.primary())
                                        .when(!is_windows, |b| b.outline())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.ssh_form_is_windows = true;
                                            this.sf_port.update(cx, |s, cx| s.set_value("3389", window, cx));
                                            cx.notify();
                                        })),
                                ),
                        )
                        .when(!is_windows, |el| {
                            el.child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("sf-auth-pwd")
                                            .xsmall()
                                            .label("密码")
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
                                            .label("私钥")
                                            .when(auth_mode == SshAuthType::PrivateKey, |b| b.primary())
                                            .when(auth_mode != SshAuthType::PrivateKey, |b| b.outline())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ssh_form_auth_type = SshAuthType::PrivateKey;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("sf-rec-toggle")
                                            .xsmall()
                                            .label(if auto_rec { "录屏:开" } else { "录屏:关" })
                                            .when(auto_rec, |b| b.primary())
                                            .when(!auto_rec, |b| b.ghost())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ssh_form_recording = !this.ssh_form_recording;
                                                cx.notify();
                                            })),
                                    ),
                            )
                        })
                        .child(if !is_windows && auth_mode == SshAuthType::PrivateKey {
                            h_flex()
                                .gap_1()
                                .items_center()
                                .child(div().flex_1().child(Input::new(&self.sf_private_key)))
                                .child(
                                    Button::new("sf-pick-key-file")
                                        .outline()
                                        .xsmall()
                                        .icon(IconName::FolderOpen)
                                        .tooltip("从本地选择私钥文件 (.pem / id_rsa)")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.pick_ssh_private_key_file(window, cx);
                                        })),
                                )
                                .into_any_element()
                        } else {
                            Input::new(&self.sf_password).mask_toggle().into_any_element()
                        })
                        // Group & Proxy chips
                        .child(
                            h_flex()
                                .gap_1()
                                .flex_wrap()
                                .items_center()
                                .child(div().text_xs().text_color(theme.muted_foreground).child("组:"))
                                .child(self.sf_group_btn("sfg-0", "默认", 0, form_gid, cx))
                                .children(groups.iter().map(|g| {
                                    self.sf_group_btn(
                                        &format!("sfg-{}", g.group_id),
                                        &g.group_name,
                                        g.group_id,
                                        form_gid,
                                        cx,
                                    )
                                })),
                        )
                        .child(
                            h_flex()
                                .gap_1()
                                .flex_wrap()
                                .items_center()
                                .child(div().text_xs().text_color(theme.muted_foreground).child("代理:"))
                                .child(self.sf_proxy_btn("sfp-0", "直连", 0, form_pid, cx))
                                .children(proxies.iter().map(|pr| {
                                    self.sf_proxy_btn(
                                        &format!("sfp-{}", pr.proxy_id),
                                        &pr.proxy_name,
                                        pr.proxy_id,
                                        form_pid,
                                        cx,
                                    )
                                })),
                        )
                        .when(!test_msg.is_empty(), |el| {
                            el.child(div().text_xs().text_color(theme.info).child(test_msg))
                        })
                        .child(
                            h_flex()
                                .justify_between()
                                .gap_1()
                                .child(
                                    Button::new("btn-test-ssh")
                                        .outline()
                                        .xsmall()
                                        .icon(IconName::Wifi)
                                        .label("测试连接")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.test_ssh_form_connection(cx);
                                        })),
                                )
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .child(
                                            Button::new("btn-cancel-ssh")
                                                .ghost()
                                                .xsmall()
                                                .label("取消")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.reset_ssh_form(window, cx);
                                                    this.show_add_ssh_form = false;
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("btn-save-ssh")
                                                .primary()
                                                .xsmall()
                                                .icon(IconName::Check)
                                                .label(if editing { "更新" } else { "保存" })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.save_ssh_form(window, cx);
                                                })),
                                        ),
                                ),
                        ),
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
                        div()
                            .p_4()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("暂无主机，点击右上角「新建」或导入备份。")
                            .into_any_element()
                    } else {
                        v_flex()
                            .gap_1()
                            .children(hosts.into_iter().map(|h| {
                                let ssh_id = h.ssh_id;
                                let h_edit = h.clone();
                                let is_rdp = h.os_type.eq_ignore_ascii_case("windows");
                                let addr = if self.hide_ip {
                                    format!("{}@••••:{}", h.username, h.port)
                                } else {
                                    format!("{}@{}:{}", h.username, h.host, h.port)
                                };
                                h_flex()
                                    .id(format!("ssh-row-{ssh_id}"))
                                    .px_2()
                                    .py_1p5()
                                    .rounded(px(5.0))
                                    .justify_between()
                                    .items_center()
                                    .hover(|s| s.bg(theme.list_hover))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .overflow_hidden()
                                            .child(
                                                h_flex()
                                                    .gap_1()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_medium()
                                                            .text_color(theme.foreground)
                                                            .child(h.title.clone()),
                                                    )
                                                    .when(is_rdp, |el| {
                                                        el.child(
                                                            div()
                                                                .px_1()
                                                                .rounded(px(3.0))
                                                                .bg(theme.secondary)
                                                                .text_xs()
                                                                .text_color(theme.info)
                                                                .child("RDP"),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child(addr),
                                            ),
                                    )
                                    .child(
                                        h_flex()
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
                                                        "打开 SSH 终端"
                                                    })
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.connect_host_action(ssh_id, window, cx);
                                                    })),
                                            )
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
                                                    .tooltip("删除")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.delete_ssh_host(ssh_id, cx);
                                                    })),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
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
