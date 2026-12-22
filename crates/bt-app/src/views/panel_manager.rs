//! Full BT-Panel multi-server dashboard:
//! - Add & Edit panels (Group + Proxy binding, API/AppToken/BasicAuth/Direct)
//! - Group management (Create / Delete groups + filter pills with counts)
//! - Encrypted JSON Backup Import & Export (compatible with aaPanel/bt-client)
//! - One-click Install BT-Panel via SSH & Auto-Enable API Binding (`start_panel_api`)
//! - Structured, at-a-glance panel cards (4-zone layout: Identity/Status/Pin, Endpoint + 2x2 Config Spec,
//!   2x2 Semantic Telemetry Gauges + Net IO/Sync Timestamp, and Action Bar)

use bt_core::{DiskMountInfo, PanelAuthType, PanelInfo, PanelLoadSnapshot};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    clipboard::Clipboard,
    h_flex,
    input::Input,
    theme::Theme,
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    Context, Hsla, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px, relative,
};

use crate::workspace::MainWorkspace;

struct PanelCardMeta {
    group_name: String,
    route_label: String,
    is_proxied: bool,
}

impl MainWorkspace {
    pub fn render_panels_dashboard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let panels = self.filtered_panels(cx);
        let all_panels_len = self.panels.len();
        let default_group_count = self.panels.iter().filter(|p| p.group_id == 0).count();
        let groups = self.panel_groups.clone();
        let proxies = self.proxies.clone();
        let ssh_hosts = self.ssh_hosts.clone();
        let selected_group = self.selected_panel_group;
        let hide_ip = self.hide_ip;
        let show_add = self.show_add_panel_form;
        let show_groups = self.show_panel_group_mgr;
        let show_install = self.show_panel_install_form;
        let editing = self.editing_panel_id > 0;
        let auth_mode = self.panel_form_auth_type;
        let form_gid = self.panel_form_group_id;
        let form_pid = self.panel_form_proxy_id;
        let auto_poll = self.settings.auto_poll_panels;
        let install_ssh_id = self.install_selected_ssh_id;
        let install_scripts = self.install_scripts.clone();
        let install_idx = self.install_selected_script_idx;

        // Compute status summary across currently visible panels
        let mut online_cnt = 0usize;
        let mut offline_cnt = 0usize;
        let mut pending_cnt = 0usize;
        for p in &panels {
            match self.panel_loads.get(&p.panel_id) {
                Some(l) if l.online => online_cnt += 1,
                Some(_) => offline_cnt += 1,
                None => pending_cnt += 1,
            }
        }

        // Responsive equal-width column count based on live stage width
        let avail_w = (f32::from(window.viewport_size().width) - 76.0).max(320.0);
        let cols: usize = if avail_w >= 1720.0 {
            4
        } else if avail_w >= 1220.0 {
            3
        } else if avail_w >= 760.0 {
            2
        } else {
            1
        };

        v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .overflow_hidden()
            // Top toolbar
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .flex_wrap()
                            .child(
                                Button::new("btn-add-panel")
                                    .primary()
                                    .small()
                                    .icon(IconName::Plus)
                                    .label(if show_add && !editing { "收起表单" } else { "添加面板" })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if this.show_add_panel_form && this.editing_panel_id == 0 {
                                            this.show_add_panel_form = false;
                                        } else {
                                            this.reset_panel_form(window, cx);
                                            this.show_add_panel_form = true;
                                            this.show_panel_install_form = false;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("btn-oneclick-install")
                                    .outline()
                                    .small()
                                    .icon(IconName::Terminal)
                                    .label(self.tr("一键装面板"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_panel_install_form = !this.show_panel_install_form;
                                        if this.show_panel_install_form {
                                            this.show_add_panel_form = false;
                                            this.load_install_scripts_if_empty(cx);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("btn-refresh-panels")
                                    .outline()
                                    .small()
                                    .icon(IconName::RefreshCw)
                                    .label(self.tr("刷新负载"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.poll_all_panels_load(cx);
                                    })),
                            )
                            .child(
                                Button::new("btn-auto-poll")
                                    .small()
                                    .when(auto_poll, |b| b.primary())
                                    .when(!auto_poll, |b| b.ghost())
                                    .label(if auto_poll { "自动轮询:开" } else { "自动轮询:关" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings.auto_poll_panels = !this.settings.auto_poll_panels;
                                        let _ = this.services.db.save_settings(&this.settings);
                                        if this.settings.auto_poll_panels && !this.panels.is_empty() {
                                            this.poll_all_panels_load(cx);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("btn-import-panels")
                                    .outline()
                                    .small()
                                    .icon(IconName::Upload)
                                    .label(self.tr("导入"))
                                    .tooltip("选择面板备份文件 (.json，100% 兼容原 bt-client 导出格式)")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.import_panels_with_dialog(cx);
                                    })),
                            )
                            .child(
                                Button::new("btn-export-panels")
                                    .outline()
                                    .small()
                                    .icon(IconName::Download)
                                    .label(self.tr("导出"))
                                    .tooltip("导出为加密 panel_import.json（可被原 bt-client 直接导入）")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.export_panels_with_dialog(cx);
                                    })),
                            )
                            .child(
                                Button::new("btn-toggle-ip")
                                    .ghost()
                                    .small()
                                    .icon(if hide_ip { IconName::EyeOff } else { IconName::Eye })
                                    .label(if hide_ip { "显示IP" } else { "隐藏IP" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.hide_ip = !this.hide_ip;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .w(px(240.0))
                            .child(Input::new(&self.panel_search_input).cleanable(true)),
                    ),
            )
            // Group filter bar + Manage groups toggle + Live status summary strip
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .flex_wrap()
                            .child(self.group_pill(
                                "pg-all",
                                &format!("全部 ({all_panels_len})"),
                                -1,
                                selected_group == -1,
                                cx,
                            ))
                            .child(self.group_pill(
                                "pg-default",
                                &format!("默认 ({default_group_count})"),
                                0,
                                selected_group == 0,
                                cx,
                            ))
                            .children(groups.iter().map(|g| {
                                let cnt = self
                                    .panels
                                    .iter()
                                    .filter(|p| p.group_id == g.group_id)
                                    .count();
                                let id_str = format!("pg-{}", g.group_id);
                                self.group_pill(
                                    &id_str,
                                    &format!("{} ({cnt})", g.group_name),
                                    g.group_id,
                                    selected_group == g.group_id,
                                    cx,
                                )
                            }))
                            .child(
                                Button::new("pg-manage-btn")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Settings)
                                    .label("管理分组")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_panel_group_mgr = !this.show_panel_group_mgr;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(!panels.is_empty(), |bar| {
                        bar.child(
                            h_flex()
                                .gap_2p5()
                                .px_2p5()
                                .py_1()
                                .rounded(px(6.0))
                                .bg(theme.secondary.opacity(0.55))
                                .border_1()
                                .border_color(theme.border.opacity(0.8))
                                .items_center()
                                .text_xs()
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(
                                            div()
                                                .size(px(6.0))
                                                .rounded_full()
                                                .bg(theme.success),
                                        )
                                        .child(
                                            div()
                                                .text_color(theme.foreground)
                                                .child(format!("在线 {online_cnt}")),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(
                                            div()
                                                .size(px(6.0))
                                                .rounded_full()
                                                .bg(theme.danger),
                                        )
                                        .child(
                                            div()
                                                .text_color(if offline_cnt > 0 {
                                                    theme.danger
                                                } else {
                                                    theme.muted_foreground
                                                })
                                                .child(format!("异常 {offline_cnt}")),
                                        ),
                                )
                                .when(pending_cnt > 0, |s| {
                                    s.child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .child(
                                                div()
                                                    .size(px(6.0))
                                                    .rounded_full()
                                                    .bg(theme.muted_foreground),
                                            )
                                            .child(
                                                div()
                                                    .text_color(theme.muted_foreground)
                                                    .child(format!("待检 {pending_cnt}")),
                                            ),
                                    )
                                }),
                        )
                    }),
            )
            // Panel Group Manager drawer
            .when(show_groups, |this| {
                this.child(self.render_panel_group_drawer(&groups, &theme, cx))
            })
            // One-click Install BT-Panel & Auto-Bind drawer
            .when(show_install, |this| {
                this.child(self.render_panel_install_drawer(
                    &ssh_hosts,
                    install_ssh_id,
                    &install_scripts,
                    install_idx,
                    &theme,
                    cx,
                ))
            })
            // Add / Edit Panel Drawer Form
            .when(show_add, |this| {
                this.child(self.render_panel_form_drawer(
                    editing,
                    auth_mode,
                    form_gid,
                    form_pid,
                    &groups,
                    &proxies,
                    &theme,
                    cx,
                ))
            })
            // Responsive Equal-Width & Equal-Height Panel Cards Grid
            .child(
                div()
                    .id("panel-cards-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(if panels.is_empty() {
                        v_flex()
                            .w_full()
                            .py_12()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child("尚未添加宝塔面板 — 支持「添加面板」「导入 bt-client 备份」或「一键装面板」"),
                            )
                            .into_any_element()
                    } else {
                        let mut rows = Vec::new();
                        let mut iter = panels.into_iter().peekable();
                        while iter.peek().is_some() {
                            let chunk: Vec<PanelInfo> = iter.by_ref().take(cols).collect();
                            rows.push(chunk);
                        }

                        v_flex()
                            .w_full()
                            .pb_4()
                            .gap(px(14.0))
                            .children(rows.into_iter().map(|row| {
                                let missing = cols.saturating_sub(row.len());
                                h_flex()
                                    .w_full()
                                    .items_stretch()
                                    .gap(px(14.0))
                                    .children(row.into_iter().map(|p| {
                                        let load = self.panel_loads.get(&p.panel_id).cloned();
                                        let meta = self.resolve_panel_card_meta(&p);
                                        self.render_panel_card(p, load, meta, hide_ip, cx)
                                    }))
                                    .children((0..missing).map(|_| div().flex_1().min_w(px(0.0))))
                            }))
                            .into_any_element()
                    }),
            )
    }

    fn render_panel_group_drawer(
        &self,
        groups: &[bt_core::PanelGroup],
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        h_flex()
            .p_2()
            .gap_2()
            .rounded(px(6.0))
            .bg(theme.secondary)
            .border_1()
            .border_color(theme.border)
            .items_center()
            .flex_wrap()
            .child(div().w(px(180.0)).child(Input::new(&self.new_panel_group_input)))
            .child(
                Button::new("btn-create-pg")
                    .primary()
                    .xsmall()
                    .icon(IconName::Plus)
                    .label("新建分组")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.create_panel_group_action(window, cx);
                    })),
            )
            .children(groups.iter().map(|g| {
                let gid = g.group_id;
                h_flex()
                    .gap_1()
                    .px_2()
                    .py_0p5()
                    .rounded(px(4.0))
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .items_center()
                    .child(div().text_xs().child(g.group_name.clone()))
                    .child(
                        Button::new(format!("del-pg-{gid}"))
                            .ghost()
                            .xsmall()
                            .icon(IconName::X)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.delete_panel_group_action(gid, cx);
                            })),
                    )
            }))
            .into_any_element()
    }

    fn render_panel_install_drawer(
        &self,
        ssh_hosts: &[bt_core::SshHostInfo],
        install_ssh_id: Option<i64>,
        install_scripts: &[bt_core::InstallScriptItem],
        install_idx: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        v_flex()
            .p_3()
            .gap_2()
            .rounded(px(6.0))
            .bg(theme.secondary)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .text_xs()
                    .font_semibold()
                    .text_color(theme.foreground)
                    .child("一键安装宝塔面板并自动开启 API 绑定（选择 SSH 主机 -> 自动在终端执行安装 -> 一键写入 api.json 并绑定）"),
            )
            .child(
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .items_center()
                    .child(div().text_xs().text_color(theme.muted_foreground).child("目标主机:"))
                    .children(ssh_hosts.iter().map(|h| {
                        let hid = h.ssh_id;
                        let sel = install_ssh_id == Some(hid);
                        let btn = Button::new(format!("inst-ssh-{hid}"))
                            .xsmall()
                            .label(format!("{} ({})", h.title, h.host));
                        let btn = if sel { btn.primary() } else { btn.outline() };
                        btn.on_click(cx.listener(move |this, _, _, cx| {
                            this.install_selected_ssh_id = Some(hid);
                            cx.notify();
                        }))
                    })),
            )
            .child(
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .items_center()
                    .child(div().text_xs().text_color(theme.muted_foreground).child("安装脚本:"))
                    .children(install_scripts.iter().enumerate().map(|(idx, sc)| {
                        let sel = install_idx == idx;
                        let btn = Button::new(format!("inst-sc-{idx}"))
                            .xsmall()
                            .label(sc.name.clone());
                        let btn = if sel { btn.primary() } else { btn.outline() };
                        btn.on_click(cx.listener(move |this, _, _, cx| {
                            this.install_selected_script_idx = idx;
                            cx.notify();
                        }))
                    })),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().child(Input::new(&self.install_panel_url_input)))
                    .child(
                        Button::new("btn-launch-bt-install")
                            .primary()
                            .xsmall()
                            .icon(IconName::Play)
                            .label("在终端执行安装脚本")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.run_oneclick_panel_install(window, cx);
                            })),
                    )
                    .child(
                        Button::new("btn-enable-api-bind")
                            .outline()
                            .xsmall()
                            .icon(IconName::Check)
                            .label("开启面板 API 并自动绑定")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.auto_enable_panel_api_and_bind(cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_panel_form_drawer(
        &self,
        editing: bool,
        auth_mode: PanelAuthType,
        form_gid: i64,
        form_pid: i64,
        groups: &[bt_core::PanelGroup],
        proxies: &[bt_core::ProxyInfo],
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        v_flex()
            .w_full()
            .p_3()
            .gap_2()
            .rounded(px(6.0))
            .bg(theme.secondary)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .text_xs()
                    .font_semibold()
                    .text_color(theme.foreground)
                    .child(if editing {
                        "编辑宝塔面板（支持修改分组、代理路由与凭据）"
                    } else {
                        "添加宝塔面板（API / App Token / Basic Auth，经本地反代自动跳过自签名证书）"
                    }),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.pf_title)))
                    .child(div().w(px(360.0)).child(Input::new(&self.pf_url))),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(div().text_xs().text_color(theme.muted_foreground).child("认证:"))
                    .child(self.auth_mode_btn("pm-api", "API Token", PanelAuthType::Api, auth_mode, cx))
                    .child(self.auth_mode_btn("pm-app", "App Token", PanelAuthType::AppToken, auth_mode, cx))
                    .child(self.auth_mode_btn("pm-acc", "账号/Basic", PanelAuthType::Account, auth_mode, cx))
                    .child(self.auth_mode_btn("pm-none", "直接打开", PanelAuthType::None, auth_mode, cx))
                    .child(div().pl_2().text_xs().text_color(theme.muted_foreground).child("分组:"))
                    .child(self.form_group_btn("pfg-0", "默认", 0, form_gid, cx))
                    .children(groups.iter().map(|g| {
                        self.form_group_btn(
                            &format!("pfg-{}", g.group_id),
                            &g.group_name,
                            g.group_id,
                            form_gid,
                            cx,
                        )
                    })),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .flex_wrap()
                    .child(div().text_xs().text_color(theme.muted_foreground).child("代理:"))
                    .child(self.form_proxy_btn("pfp-0", "直连", 0, form_pid, cx))
                    .children(proxies.iter().map(|pr| {
                        self.form_proxy_btn(
                            &format!("pfp-{}", pr.proxy_id),
                            &pr.proxy_name,
                            pr.proxy_id,
                            form_pid,
                            cx,
                        )
                    })),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(div().w(px(300.0)).child(Input::new(&self.pf_token)))
                    .child(div().flex_1().child(Input::new(&self.pf_user)))
                    .child(div().flex_1().child(Input::new(&self.pf_pass))),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("btn-cancel-panel")
                            .ghost()
                            .small()
                            .label("取消")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.reset_panel_form(window, cx);
                                this.show_add_panel_form = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("btn-save-panel")
                            .primary()
                            .small()
                            .icon(IconName::Check)
                            .label(if editing { "更新面板" } else { "保存面板" })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_panel_form(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    fn resolve_panel_card_meta(&self, panel: &PanelInfo) -> PanelCardMeta {
        let group_name = if panel.group_id <= 0 {
            "默认分组".to_string()
        } else {
            self.panel_groups
                .iter()
                .find(|g| g.group_id == panel.group_id)
                .map(|g| g.group_name.clone())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| format!("分组 #{}", panel.group_id))
        };

        let (route_label, is_proxied) = if panel.proxy_id <= 0 {
            ("直连网络".to_string(), false)
        } else if let Some(px_info) = self.proxies.iter().find(|pr| pr.proxy_id == panel.proxy_id) {
            let scheme = px_info.proxy_type.scheme().to_uppercase();
            let name = if px_info.proxy_name.trim().is_empty() {
                format!("{}:{}", px_info.proxy_ip, px_info.proxy_port)
            } else {
                px_info.proxy_name.clone()
            };
            (format!("{name} · {scheme}"), true)
        } else {
            (format!("代理 #{} (未找到)", panel.proxy_id), true)
        };

        PanelCardMeta {
            group_name,
            route_label,
            is_proxied,
        }
    }

    fn group_pill(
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
            this.selected_panel_group = gid;
            cx.notify();
        }))
    }

    fn form_group_btn(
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
            this.panel_form_group_id = gid;
            cx.notify();
        }))
    }

    fn form_proxy_btn(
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
            this.panel_form_proxy_id = pid;
            cx.notify();
        }))
    }

    fn auth_mode_btn(
        &self,
        id: &str,
        label: &str,
        mode: PanelAuthType,
        current: PanelAuthType,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let btn = Button::new(id.to_string()).xsmall().label(label.to_string());
        let btn = if mode == current { btn.primary() } else { btn.outline() };
        btn.on_click(cx.listener(move |this, _, _, cx| {
            this.panel_form_auth_type = mode;
            cx.notify();
        }))
    }

    fn render_panel_card(
        &self,
        panel: PanelInfo,
        load: Option<PanelLoadSnapshot>,
        meta: PanelCardMeta,
        hide_ip: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let pid = panel.panel_id;
        let panel_edit = panel.clone();
        let is_pinned = panel.common_use > 0;

        let (status_text, status_fg, status_bg) = match load.as_ref() {
            None => ("待检测", theme.muted_foreground, theme.secondary),
            Some(l) if l.online => ("在线", theme.success, theme.success.opacity(0.14)),
            Some(_) => ("离线", theme.danger, theme.danger.opacity(0.14)),
        };

        let card_border = if load.as_ref().is_some_and(|l| !l.online) {
            theme.danger.opacity(0.45)
        } else if is_pinned {
            theme.primary.opacity(0.45)
        } else {
            theme.border
        };

        let edition_badge: Option<(&'static str, Hsla, Hsla)> = match panel.ov {
            2 => Some(("企业版", theme.warning, theme.warning.opacity(0.15))),
            1 => Some(("专业版", theme.primary, theme.primary.opacity(0.14))),
            0 => Some(("免费版", theme.muted_foreground, theme.secondary)),
            _ => None,
        };

        let (auth_value, auth_warn) = match panel.auth_type {
            PanelAuthType::Api => {
                if panel.api_token.trim().is_empty() {
                    ("API 免密 (缺密钥)".to_string(), true)
                } else {
                    ("API 免密".to_string(), false)
                }
            }
            PanelAuthType::AppToken => {
                if panel.api_token.trim().is_empty() {
                    ("App 令牌 (缺密钥)".to_string(), true)
                } else {
                    ("App 令牌".to_string(), false)
                }
            }
            PanelAuthType::Account => {
                if panel.username.trim().is_empty() {
                    ("账号密码 (Basic)".to_string(), false)
                } else {
                    (format!("账号 · {}", panel.username.trim()), false)
                }
            }
            PanelAuthType::None => ("免密直开".to_string(), false),
        };

        let version_text = load
            .as_ref()
            .map(|l| l.panel_version.trim())
            .filter(|s| !s.is_empty())
            .map(|v| {
                if v.starts_with('v') || v.starts_with('V') {
                    v.to_string()
                } else {
                    format!("v{v}")
                }
            });

        let (fourth_label, fourth_value) = if !panel.admin_path.trim().is_empty() {
            let p = panel.admin_path.trim().trim_start_matches('/');
            (
                "入口",
                if hide_ip {
                    "/••••".to_string()
                } else {
                    format!("/{p}")
                },
            )
        } else if let Some(l) = load.as_ref().filter(|l| !l.os_system.is_empty()) {
            if !l.uptime.is_empty() {
                ("系统", format!("{} · {}", l.os_system, l.uptime))
            } else {
                ("系统", l.os_system.clone())
            }
        } else if let Some(remote_title) = load
            .as_ref()
            .map(|l| l.title.trim())
            .filter(|s| !s.is_empty())
        {
            ("主机", remote_title.to_string())
        } else {
            ("编号", format!("#{pid}"))
        };

        let display_url = if hide_ip {
            mask_panel_url(&panel.url)
        } else {
            panel.url.clone()
        };
        let raw_url_for_copy = panel.url.clone();

        let title_display = if panel.title.trim().is_empty() {
            display_url.clone()
        } else {
            panel.title.clone()
        };

        v_flex()
            .id(format!("panel-card-{pid}"))
            .flex_1()
            .min_w(px(0.0))
            .p_3p5()
            .gap_3()
            .rounded(px(8.0))
            .bg(theme.background)
            .border_1()
            .border_color(card_border)
            .justify_between()
            .overflow_hidden()
            .hover(|s| s.border_color(theme.primary.opacity(0.6)))
            // Top Block (Zones 1 + 2 + 3)
            .child(
                v_flex()
                    .w_full()
                    .gap_2p5()
                    .overflow_hidden()
                    // ---------------------------------------------------------
                    // Zone 1: Card Header (Status Pill + Title + Edition + Pin/Refresh)
                    // ---------------------------------------------------------
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        h_flex()
                                            .flex_shrink_0()
                                            .gap_1()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(px(4.0))
                                            .bg(status_bg)
                                            .items_center()
                                            .child(
                                                div()
                                                    .size(px(6.0))
                                                    .rounded_full()
                                                    .bg(status_fg),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_medium()
                                                    .text_color(status_fg)
                                                    .child(status_text),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .text_sm()
                                            .font_semibold()
                                            .text_color(theme.foreground)
                                            .truncate()
                                            .child(title_display),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .gap_1()
                                    .items_center()
                                    .when_some(version_text, |el, ver| {
                                        el.child(
                                            div()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded(px(4.0))
                                                .bg(theme.secondary)
                                                .font_family(mono.clone())
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(ver),
                                        )
                                    })
                                    .when_some(edition_badge, |el, (label, fg, bg)| {
                                        el.child(
                                            div()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded(px(4.0))
                                                .bg(bg)
                                                .text_xs()
                                                .font_medium()
                                                .text_color(fg)
                                                .child(label),
                                        )
                                    })
                                    .child(
                                        Button::new(format!("pin-panel-{pid}"))
                                            .xsmall()
                                            .when(is_pinned, |b| b.primary())
                                            .when(!is_pinned, |b| b.ghost())
                                            .icon(IconName::Pin)
                                            .tooltip(if is_pinned {
                                                "取消置顶"
                                            } else {
                                                "置顶到列表顶部"
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_panel_pin(pid, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("poll-panel-{pid}"))
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::RefreshCw)
                                            .tooltip("刷新此面板负载")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.poll_single_panel_load(pid, cx);
                                            })),
                                    ),
                            ),
                    )
                    // ---------------------------------------------------------
                    // Zone 2: Structured Endpoint & 2x2 Configuration Spec Box
                    // ---------------------------------------------------------
                    .child(
                        v_flex()
                            .w_full()
                            .px_2p5()
                            .py_2()
                            .gap_1p5()
                            .rounded(px(6.0))
                            .bg(theme.secondary.opacity(0.42))
                            .border_1()
                            .border_color(theme.border.opacity(0.75))
                            // Endpoint URL + Area + Copy button
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        h_flex()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child(IconName::Globe),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .font_family(mono.clone())
                                                    .text_xs()
                                                    .text_color(theme.foreground)
                                                    .truncate()
                                                    .child(display_url),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .flex_shrink_0()
                                            .gap_1()
                                            .items_center()
                                            .when(!panel.area.trim().is_empty(), |el| {
                                                el.child(
                                                    h_flex()
                                                        .gap_0p5()
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .rounded(px(3.0))
                                                        .bg(theme.background)
                                                        .items_center()
                                                        .text_xs()
                                                        .text_color(theme.muted_foreground)
                                                        .child(IconName::MapPin)
                                                        .child(panel.area.trim().to_string()),
                                                )
                                            })
                                            .child(
                                                Clipboard::new(format!("copy-panel-url-{pid}"))
                                                    .value(raw_url_for_copy)
                                                    .tooltip("复制面板完整地址"),
                                            ),
                                    ),
                            )
                            // Hairline separator
                            .child(
                                div()
                                    .w_full()
                                    .h(px(1.0))
                                    .bg(theme.border.opacity(0.65)),
                            )
                            // 2x2 Key-Value Parameter Rows (Group | Auth, Proxy | Entry/Host)
                            .child(
                                v_flex()
                                    .w_full()
                                    .gap_1()
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap_3()
                                            .items_center()
                                            .child(spec_kv_cell(
                                                "分组",
                                                &meta.group_name,
                                                theme.foreground,
                                                &theme,
                                            ))
                                            .child(spec_kv_cell(
                                                "认证",
                                                &auth_value,
                                                if auth_warn {
                                                    theme.warning
                                                } else {
                                                    theme.foreground
                                                },
                                                &theme,
                                            )),
                                    )
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap_3()
                                            .items_center()
                                            .child(spec_kv_cell(
                                                "代理",
                                                &meta.route_label,
                                                if meta.is_proxied {
                                                    theme.info
                                                } else {
                                                    theme.foreground
                                                },
                                                &theme,
                                            ))
                                            .child(spec_kv_cell(
                                                fourth_label,
                                                &fourth_value,
                                                theme.foreground,
                                                &theme,
                                            )),
                                    ),
                            ),
                    )
                    // ---------------------------------------------------------
                    // Zone 3: Runtime Telemetry Matrix (2x2 Gauges + Net/Time)
                    // ---------------------------------------------------------
                    .child(self.render_panel_telemetry_zone(&panel, load.as_ref(), &theme, &mono, cx)),
            )
            // -----------------------------------------------------------------
            // Zone 4: Card Footer Action Bar
            // -----------------------------------------------------------------
            .child(
                h_flex()
                    .w_full()
                    .pt_2p5()
                    .border_t_1()
                    .border_color(theme.border)
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                Button::new(format!("open-panel-embed-{pid}"))
                                    .primary()
                                    .xsmall()
                                    .icon(IconName::Globe)
                                    .label("内嵌打开")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_panel_tab(pid, false, window, cx);
                                    })),
                            )
                            .child(
                                Button::new(format!("open-panel-ext-{pid}"))
                                    .outline()
                                    .xsmall()
                                    .icon(IconName::ExternalLink)
                                    .label("外部打开")
                                    .tooltip("经本地反代在系统浏览器中打开")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_panel_tab(pid, true, window, cx);
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                Button::new(format!("edit-panel-{pid}"))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Pencil)
                                    .label("编辑")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.begin_edit_panel(panel_edit.clone(), window, cx);
                                    })),
                            )
                            .child(
                                Button::new(format!("del-panel-{pid}"))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Trash)
                                    .tooltip("删除面板")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.delete_panel(pid, cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_panel_telemetry_zone(
        &self,
        panel: &PanelInfo,
        load: Option<&PanelLoadSnapshot>,
        theme: &Theme,
        mono: &SharedString,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let pid = panel.panel_id;
        let has_api_metrics = matches!(panel.auth_type, PanelAuthType::Api | PanelAuthType::AppToken);

        match load {
            // Case 1: Unpolled yet
            None => v_flex()
                .w_full()
                .min_h(px(144.0))
                .p_3()
                .rounded(px(6.0))
                .bg(theme.secondary.opacity(0.22))
                .border_1()
                .border_dashed()
                .border_color(theme.border)
                .items_center()
                .justify_center()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_medium()
                        .text_color(theme.foreground)
                        .child(if has_api_metrics {
                            "尚未拉取实时硬件与网络参数"
                        } else {
                            "尚未检测面板 HTTP 连通状态"
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .text_center()
                        .child(if has_api_metrics {
                            "检测后将展示 CPU · 内存容量 · 磁盘分区 · 1/5/15m 负载 · 实时上下行带宽"
                        } else {
                            "当前为账号/直开模式，点击下方按钮检测面板端口连通性"
                        }),
                )
                .child(
                    Button::new(format!("poll-now-empty-{pid}"))
                        .outline()
                        .xsmall()
                        .icon(IconName::RefreshCw)
                        .label("立即检测")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.poll_single_panel_load(pid, cx);
                        })),
                )
                .into_any_element(),

            // Case 2: Connection / API failure
            Some(l) if !l.online => {
                let err_text = l
                    .error_msg
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("无法连接目标面板或认证校验未通过");
                let sync_str = format_poll_time(l.updated_at);

                v_flex()
                    .w_full()
                    .min_h(px(144.0))
                    .p_3()
                    .rounded(px(6.0))
                    .bg(theme.danger.opacity(0.07))
                    .border_1()
                    .border_color(theme.danger.opacity(0.35))
                    .justify_between()
                    .gap_2()
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1p5()
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(theme.danger)
                                            .child(IconName::CircleAlert)
                                            .child("面板连接或接口异常"),
                                    )
                                    .child(
                                        div()
                                            .font_family(mono.clone())
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(format!("检测 {sync_str}")),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_xs()
                                    .text_color(theme.foreground)
                                    .line_clamp(3)
                                    .child(err_text.to_string()),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("请核对地址端口、代理路由及 API 密钥/IP 白名单"),
                            )
                            .child(
                                Button::new(format!("retry-poll-{pid}"))
                                    .outline()
                                    .xsmall()
                                    .icon(IconName::RefreshCw)
                                    .label("重试")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.poll_single_panel_load(pid, cx);
                                    })),
                            ),
                    )
                    .into_any_element()
            }

            // Case 3: Online Account / Direct mode (HTTP probe succeeded, no system API token)
            Some(l) if !has_api_metrics => {
                let sync_str = format_poll_time(l.updated_at);
                let entry_hint = if panel.admin_path.trim().is_empty() {
                    "未设置额外安全入口路径".to_string()
                } else {
                    format!("安全入口 /{}", panel.admin_path.trim().trim_start_matches('/'))
                };

                v_flex()
                    .w_full()
                    .min_h(px(144.0))
                    .p_3()
                    .rounded(px(6.0))
                    .bg(theme.secondary.opacity(0.25))
                    .border_1()
                    .border_color(theme.border.opacity(0.75))
                    .justify_between()
                    .gap_2()
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(theme.success)
                                            .child(IconName::Wifi)
                                            .child("HTTP 端口可达 · 网页直连模式"),
                                    )
                                    .child(
                                        div()
                                            .font_family(mono.clone())
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(format!("检测 {sync_str}")),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.foreground)
                                    .child(entry_hint),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("当前未启用 API/App 令牌，不拉取硬件指标；如需监控 CPU/内存/磁盘，可在「编辑」中配置 API Token。"),
                            ),
                    )
                    .into_any_element()
            }

            // Case 4: Full Live API / AppToken Telemetry (2x2 Metric Grid + Network/Sync Footer)
            Some(l) => {
                let cpu_pct = l.cpu_percent.clamp(0.0, 100.0);
                let mem_pct = l.mem_percent.clamp(0.0, 100.0);

                let selected_disk: Option<&DiskMountInfo> = if !panel.current_disk.trim().is_empty()
                {
                    l.disks
                        .iter()
                        .find(|d| d.path == panel.current_disk.trim())
                        .or_else(|| l.disks.first())
                } else {
                    l.disks.first()
                };

                let disk_pct = selected_disk
                    .map(|d| d.percent)
                    .unwrap_or(l.disk_percent)
                    .clamp(0.0, 100.0);
                let disk_label = match selected_disk {
                    Some(d) if !d.path.is_empty() => format!("磁盘 {}", d.path),
                    _ => "磁盘".to_string(),
                };
                let disk_sub = match selected_disk {
                    Some(d) if !d.used.is_empty() && !d.total.is_empty() => {
                        if l.disks.len() > 1 {
                            format!("{} / {} · {}分区", d.used, d.total, l.disks.len())
                        } else {
                            format!("{} / {}", d.used, d.total)
                        }
                    }
                    _ => "已挂载分区".to_string(),
                };

                let cpu_sub = if l.cpu_cores > 0 {
                    let state = if cpu_pct >= 85.0 {
                        "告警"
                    } else if cpu_pct >= 65.0 {
                        "繁忙"
                    } else {
                        "正常"
                    };
                    format!("{} 核 · {state}", l.cpu_cores)
                } else if cpu_pct >= 85.0 {
                    "高负载告警".to_string()
                } else if cpu_pct >= 65.0 {
                    "算力繁忙".to_string()
                } else if cpu_pct >= 25.0 {
                    "运行平稳".to_string()
                } else {
                    "轻载空闲".to_string()
                };

                let mem_sub = format_mem_mb(l.mem_used_mb, l.mem_total_mb);

                // Normalize 1m load against reported `load.max` when available, else 4.0 baseline
                let load_denom = if l.load_max > 0.0 {
                    l.load_max
                } else if l.cpu_cores > 0 {
                    f64::from(l.cpu_cores) * 2.0
                } else {
                    4.0
                };
                let load_bar_pct = (l.load_one / load_denom * 100.0).clamp(0.0, 100.0);
                let load_sub = format!(
                    "1/5/15m {:.2}/{:.2}/{:.2}",
                    l.load_one, l.load_five, l.load_fifteen
                );

                let up_str = format_rate_kb(l.net_up_kb);
                let down_str = format_rate_kb(l.net_down_kb);
                let sync_str = format_poll_time(l.updated_at);
                let svc_summary = match (l.site_total, l.db_total) {
                    (Some(s), Some(d)) => Some(format!("站 {s} · 库 {d}")),
                    (Some(s), None) => Some(format!("站 {s}")),
                    (None, Some(d)) => Some(format!("库 {d}")),
                    (None, None) => None,
                };

                v_flex()
                    .w_full()
                    .min_h(px(144.0))
                    .gap_2()
                    .justify_between()
                    // 2x2 Gauge Matrix
                    .child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap_2()
                                    .items_stretch()
                                    .child(metric_gauge_cell(
                                        "CPU",
                                        &format!("{cpu_pct:.1}%"),
                                        &cpu_sub,
                                        cpu_pct,
                                        theme,
                                        mono,
                                    ))
                                    .child(metric_gauge_cell(
                                        "内存",
                                        &format!("{mem_pct:.1}%"),
                                        &mem_sub,
                                        mem_pct,
                                        theme,
                                        mono,
                                    )),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap_2()
                                    .items_stretch()
                                    .child(metric_gauge_cell(
                                        &disk_label,
                                        &format!("{disk_pct:.0}%"),
                                        &disk_sub,
                                        disk_pct,
                                        theme,
                                        mono,
                                    ))
                                    .child(metric_gauge_cell(
                                        "系统负载",
                                        &format!("{:.2}", l.load_one),
                                        &load_sub,
                                        load_bar_pct,
                                        theme,
                                        mono,
                                    )),
                            ),
                    )
                    // Bottom Network Throughput & Last Sync Timestamp Strip
                    .child(
                        h_flex()
                            .w_full()
                            .px_1()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .child(
                                h_flex()
                                    .gap_2p5()
                                    .items_center()
                                    .font_family(mono.clone())
                                    .child(
                                        h_flex()
                                            .gap_0p5()
                                            .items_center()
                                            .child(div().text_color(theme.info).child("↑"))
                                            .child(div().text_color(theme.foreground).child(up_str)),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_0p5()
                                            .items_center()
                                            .child(div().text_color(theme.success).child("↓"))
                                            .child(
                                                div().text_color(theme.foreground).child(down_str),
                                            ),
                                    )
                                    .when_some(svc_summary, |el, svc| {
                                        el.child(
                                            div()
                                                .text_color(theme.muted_foreground)
                                                .child(svc),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .font_family(mono.clone())
                                    .text_color(theme.muted_foreground)
                                    .child(format!("同步 {sync_str}")),
                            ),
                    )
                    .into_any_element()
            }
        }
    }
}

fn spec_kv_cell(
    label: &str,
    value: &str,
    value_color: Hsla,
    theme: &Theme,
) -> gpui_kit::AnyElement {
    h_flex()
        .flex_1()
        .min_w(px(0.0))
        .gap_1p5()
        .items_center()
        .text_xs()
        .child(
            div()
                .w(px(30.0))
                .flex_shrink_0()
                .text_color(theme.muted_foreground)
                .child(label.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .font_medium()
                .text_color(value_color)
                .truncate()
                .child(value.to_string()),
        )
        .into_any_element()
}

fn metric_gauge_cell(
    label: &str,
    primary_value: &str,
    sub_detail: &str,
    percent: f64,
    theme: &Theme,
    mono: &SharedString,
) -> gpui_kit::AnyElement {
    let ratio = (percent / 100.0).clamp(0.0, 1.0) as f32;
    let bar_color = usage_level_color(percent, theme);
    let val_color = if percent >= 85.0 {
        theme.danger
    } else if percent >= 65.0 {
        theme.warning
    } else {
        theme.foreground
    };

    v_flex()
        .flex_1()
        .min_w(px(0.0))
        .px_2p5()
        .py_1p5()
        .gap_1()
        .rounded(px(5.0))
        .bg(theme.secondary.opacity(0.24))
        .border_1()
        .border_color(theme.border.opacity(0.65))
        .overflow_hidden()
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .truncate()
                        .child(label.to_string()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(mono.clone())
                        .text_xs()
                        .font_semibold()
                        .text_color(val_color)
                        .child(primary_value.to_string()),
                ),
        )
        .child(
            div()
                .w_full()
                .h(px(4.0))
                .rounded_full()
                .bg(theme.secondary)
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(ratio))
                        .rounded_full()
                        .bg(bar_color),
                ),
        )
        .child(
            div()
                .w_full()
                .font_family(mono.clone())
                .text_xs()
                .text_color(theme.muted_foreground)
                .truncate()
                .child(sub_detail.to_string()),
        )
        .into_any_element()
}

fn usage_level_color(pct: f64, theme: &Theme) -> Hsla {
    if pct >= 85.0 {
        theme.danger
    } else if pct >= 65.0 {
        theme.warning
    } else {
        theme.success
    }
}

fn mask_panel_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "••••••••".to_string();
    }
    let (scheme_prefix, rest) = match trimmed.split_once("://") {
        Some((s, r)) => (format!("{s}://"), r),
        None => (String::new(), trimmed),
    };
    let (authority, path_suffix) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    let port_suffix = match authority.rfind(':') {
        Some(colon_idx) if !authority[colon_idx + 1..].contains(']') => {
            let port_part = &authority[colon_idx + 1..];
            if !port_part.is_empty() && port_part.chars().all(|c| c.is_ascii_digit()) {
                format!(":{port_part}")
            } else {
                String::new()
            }
        }
        _ => String::new(),
    };
    let masked_path = if path_suffix.is_empty() || path_suffix == "/" {
        ""
    } else {
        "/••••"
    };
    format!("{scheme_prefix}••••••••{port_suffix}{masked_path}")
}

fn format_mem_mb(used_mb: f64, total_mb: f64) -> String {
    if total_mb <= 0.0 {
        return "-- / --".to_string();
    }
    if total_mb >= 1024.0 {
        format!("{:.1} / {:.1} GB", used_mb / 1024.0, total_mb / 1024.0)
    } else {
        format!("{:.0} / {:.0} MB", used_mb, total_mb)
    }
}

fn format_rate_kb(kb_per_sec: f64) -> String {
    let kb = kb_per_sec.max(0.0);
    if kb >= 1024.0 * 1024.0 {
        format!("{:.2} GB/s", kb / (1024.0 * 1024.0))
    } else if kb >= 1024.0 {
        format!("{:.2} MB/s", kb / 1024.0)
    } else if kb >= 10.0 {
        format!("{:.0} KB/s", kb)
    } else {
        format!("{:.1} KB/s", kb)
    }
}

fn format_poll_time(ts: i64) -> String {
    if ts <= 0 {
        return "--:--:--".to_string();
    }
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|dt| dt.with_timezone(&chrono::Local).format("%H:%M:%S").to_string())
        .unwrap_or_else(|| "--:--:--".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_panel_urls_while_preserving_scheme_and_port() {
        assert_eq!(
            mask_panel_url("https://192.168.1.100:8888"),
            "https://••••••••:8888"
        );
        assert_eq!(
            mask_panel_url("http://panel.example.com:28888/my_entry"),
            "http://••••••••:28888/••••"
        );
        assert_eq!(
            mask_panel_url("https://[2001:db8::1]:8888/"),
            "https://••••••••:8888"
        );
        assert_eq!(mask_panel_url("https://[2001:db8::1]"), "https://••••••••");
    }

    #[test]
    fn formats_memory_and_network_units_cleanly() {
        assert_eq!(format_mem_mb(512.0, 980.0), "512 / 980 MB");
        assert_eq!(format_mem_mb(2457.6, 8192.0), "2.4 / 8.0 GB");
        assert_eq!(format_rate_kb(3.45), "3.5 KB/s");
        assert_eq!(format_rate_kb(128.4), "128 KB/s");
        assert_eq!(format_rate_kb(2048.0), "2.00 MB/s");
    }
}
