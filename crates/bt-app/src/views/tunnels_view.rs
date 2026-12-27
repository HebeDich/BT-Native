//! P0 SSH Tunnels (`-L`/`-R`/`-D`), Jump Host Chains, `known_hosts` Manager,
//! and One-Off Temporary Quick-Connect (`ssh://`, `telnet://`, `local://`).

use std::sync::Arc;

use bt_core::{
    LocalShellTransport, SshClient, SshHostInfo, TelnetTransport, TemporaryLink, TunnelMode,
    TunnelRule, TunnelRuntimeState, parse_temporary_link,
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
use gpui_kit::{Context, IntoElement, ParentElement, Styled, Window, div, px};
use uuid::Uuid;

use crate::state::{ActivitySection, TerminalTab, WorkspaceTab};
use crate::workspace::MainWorkspace;

impl MainWorkspace {
    /// Launches a temporary quick-connect session (`ssh://`, `ssh -p`, `telnet://`, `local://`)
    /// without requiring saving to the database.
    pub fn open_temporary_quick_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self
            .network
            .quick_connect_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        match parse_temporary_link(&raw) {
            Ok(TemporaryLink::LocalShell { shell }) => {
                self.open_local_shell_tab(&shell, window, cx);
                self.network
                    .quick_connect_input
                    .update(cx, |s, cx| s.set_value("", window, cx));
            }
            Ok(TemporaryLink::Telnet { host, port }) => {
                self.open_telnet_tab(host, port, window, cx);
                self.network
                    .quick_connect_input
                    .update(cx, |s, cx| s.set_value("", window, cx));
            }
            Ok(TemporaryLink::Ssh {
                host,
                port,
                username,
            }) => {
                // Pre-fill Add SSH modal or connect directly if host exists in inventory
                if let Some(existing) = self.ssh_hosts.iter().find(|h| {
                    h.host == host && h.port == port && h.username == username
                }) {
                    let id = existing.ssh_id;
                    self.open_ssh_terminal_tab(id, window, cx);
                } else {
                    self.open_add_ssh_modal(window, cx);
                    self.sf_title.update(cx, |s, cx| {
                        s.set_value(format!("{username}@{host}"), window, cx)
                    });
                    self.sf_host
                        .update(cx, |s, cx| s.set_value(host.clone(), window, cx));
                    self.sf_port
                        .update(cx, |s, cx| s.set_value(port.to_string(), window, cx));
                    self.sf_user
                        .update(cx, |s, cx| s.set_value(username, window, cx));
                    self.set_status(
                        format!("已解析临时 SSH 链接 {host}:{port}，请补充密码或私钥后连接"),
                        cx,
                    );
                }
                self.network
                    .quick_connect_input
                    .update(cx, |s, cx| s.set_value("", window, cx));
            }
            Err(e) => self.set_status(format!("临时链接解析失败: {e}"), cx),
        }
    }

    pub fn open_local_shell_tab(
        &mut self,
        shell: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab_id = Uuid::new_v4();
        let pane_id = Uuid::new_v4();
        let title: gpui_kit::SharedString = format!("本地 · {shell}").into();
        let host_label: gpui_kit::SharedString = format!("local://{shell}").into();
        let mut pane = self.create_terminal_pane(
            tab_id,
            pane_id,
            0,
            title.clone(),
            host_label,
            window,
            cx,
        );
        let shell_owned = shell.to_string();
        let _guard = self.services.tokio.enter();
        match LocalShellTransport::spawn(&shell_owned) {
            Ok(transport) => {
                pane.view
                    .update(cx, |v, cx| v.attach_transport(transport, cx));
                pane.connecting = false;
                pane.connected = true;
                pane.sftp_status = "本地终端模式".into();
                self.tabs.push(WorkspaceTab::Terminal(TerminalTab::single(
                    tab_id,
                    pane,
                    self.settings.terminal_show_command_bar,
                )));
                self.active_tab_id = Some(tab_id);
                self.active_section = ActivitySection::Terminals;
                self.hide_inactive_webviews(cx);
                self.set_status(format!("已启动本地终端: {shell_owned}"), cx);
            }
            Err(e) => self.set_status(format!("启动本地终端失败: {e}"), cx),
        }
    }

    pub fn open_telnet_tab(
        &mut self,
        host: String,
        port: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab_id = Uuid::new_v4();
        let pane_id = Uuid::new_v4();
        let title: gpui_kit::SharedString = format!("Telnet {host}").into();
        let host_label: gpui_kit::SharedString = format!("telnet://{host}:{port}").into();
        let pane = self.create_terminal_pane(
            tab_id,
            pane_id,
            0,
            title,
            host_label,
            window,
            cx,
        );
        let view = pane.view.clone();
        self.tabs.push(WorkspaceTab::Terminal(TerminalTab::single(
            tab_id,
            pane,
            self.settings.terminal_show_command_bar,
        )));
        self.active_tab_id = Some(tab_id);
        self.active_section = ActivitySection::Terminals;
        self.hide_inactive_webviews(cx);

        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let h = host.clone();
            let res = tokio
                .spawn(async move { TelnetTransport::connect(&h, port).await })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Ssh(e.to_string())));
            let _ = this.update(cx, |ws, cx| {
                if let Some(WorkspaceTab::Terminal(tab)) =
                    ws.tabs.iter_mut().find(|t| t.id() == tab_id)
                {
                    if let Some(p) = tab.pane_mut(pane_id) {
                        p.connecting = false;
                        match res {
                            Ok(tr) => {
                                view.update(cx, |v, cx| v.attach_transport(tr, cx));
                                p.connected = true;
                                p.sftp_status = "Telnet 会话".into();
                                ws.set_status(format!("Telnet 已连接 {host}:{port}"), cx);
                            }
                            Err(e) => {
                                p.connected = false;
                                view.update(cx, |v, cx| {
                                    v.write_local_banner(
                                        &format!("\r\n\x1b[31m✖ Telnet 失败: {e}\x1b[0m\r\n"),
                                        cx,
                                    );
                                });
                                ws.set_status(format!("Telnet 连接失败: {e}"), cx);
                            }
                        }
                    }
                }
            });
        })
        .detach();
    }

    pub fn add_tunnel_rule_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ssh_id = if self.network.form_ssh_id > 0 {
            self.network.form_ssh_id
        } else {
            self.ssh_hosts.first().map(|h| h.ssh_id).unwrap_or(0)
        };
        if ssh_id <= 0 {
            self.set_status("请先添加并选择至少一台 SSH 主机", cx);
            return;
        }
        let bind_port = self
            .network
            .form_bind_port
            .read(cx)
            .value()
            .trim()
            .parse::<u16>()
            .unwrap_or(0);
        let target_port = self
            .network
            .form_target_port
            .read(cx)
            .value()
            .trim()
            .parse::<u16>()
            .unwrap_or(0);
        let bind_host = self
            .network
            .form_bind_host
            .read(cx)
            .value()
            .trim()
            .to_string();
        let target_host = self
            .network
            .form_target_host
            .read(cx)
            .value()
            .trim()
            .to_string();
        let name = self.network.form_name.read(cx).value().trim().to_string();

        if bind_port == 0 {
            self.set_status("监听端口必须是 1-65535", cx);
            return;
        }
        if self.network.form_mode != TunnelMode::DynamicSocks5
            && (target_host.is_empty() || target_port == 0)
        {
            self.set_status("本地/远程转发需要有效的目标地址和目标端口", cx);
            return;
        }

        let rule = TunnelRule {
            id: Uuid::new_v4().simple().to_string(),
            name: if name.is_empty() {
                format!("{} :{bind_port}", self.network.form_mode.short_tag())
            } else {
                name
            },
            ssh_id,
            mode: self.network.form_mode,
            bind_host: if bind_host.is_empty() {
                "127.0.0.1".into()
            } else {
                bind_host
            },
            bind_port,
            target_host: if target_host.is_empty() {
                "127.0.0.1".into()
            } else {
                target_host
            },
            target_port,
            auto_start: false,
        };
        self.network.rules.push(rule);
        let _ = self
            .services
            .db
            .save_json_meta("ssh_tunnels", &self.network.rules, false);
        self.network
            .form_name
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.set_status("SSH 隧道规则已保存", cx);
    }

    pub fn toggle_tunnel_rule_action(&mut self, rule_id: String, cx: &mut Context<Self>) {
        let manager = self.network.manager.clone();
        if matches!(manager.state_of(&rule_id), TunnelRuntimeState::Active { .. }) {
            let tokio = self.services.tokio.clone();
            let rid = rule_id.clone();
            cx.spawn(async move |this, cx| {
                let _ = tokio
                    .spawn(async move { manager.stop_tunnel(&rid).await })
                    .await;
                let _ = this.update(cx, |ws, cx| {
                    ws.set_status("已停止 SSH 隧道", cx);
                });
            })
            .detach();
            return;
        }

        let Some(rule) = self
            .network
            .rules
            .iter()
            .find(|r| r.id == rule_id)
            .cloned()
        else {
            return;
        };
        let Some(host) = self
            .ssh_hosts
            .iter()
            .find(|h| h.ssh_id == rule.ssh_id)
            .cloned()
        else {
            self.set_status("未找到隧道绑定的 SSH 主机", cx);
            return;
        };

        // Reuse existing connected SshClient if available, otherwise establish a fresh one!
        let existing_ssh: Option<Arc<SshClient>> = self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) => tt.panes.iter().find_map(|p| {
                if p.ssh_id == rule.ssh_id {
                    p.ssh_client.clone()
                } else {
                    None
                }
            }),
            _ => None,
        });

        self.set_status(format!("正在启动隧道「{}」...", rule.name), cx);
        let services = self.services.clone();
        let jump_chain = self.resolve_jump_chain_for(host.ssh_id);
        let connect_opts = self.build_ssh_connect_options(&host);

        cx.spawn(async move |this, cx| {
            let tokio = services.tokio.clone();
            let res = tokio
                .spawn(async move {
                    let ssh = match existing_ssh {
                        Some(c) => c,
                        None => {
                            let proxy = services.db.get_proxy(host.proxy_id).ok().flatten();
                            Arc::new(
                                SshClient::connect_with_options(
                                    &host,
                                    proxy.as_ref(),
                                    &jump_chain,
                                    connect_opts,
                                )
                                .await?,
                            )
                        }
                    };
                    let port = manager.start_tunnel(rule.clone(), ssh).await?;
                    Ok::<_, bt_core::BtError>((rule.name, port))
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Ssh(e.to_string())));

            let _ = this.update(cx, |ws, cx| match res {
                Ok((name, port)) => ws.set_status(format!("隧道「{name}」已开启 (监听端口 :{port})"), cx),
                Err(e) => ws.set_status(format!("启动隧道失败: {e}"), cx),
            });
        })
        .detach();
    }

    pub fn delete_tunnel_rule_action(&mut self, rule_id: String, cx: &mut Context<Self>) {
        let manager = self.network.manager.clone();
        let rid = rule_id.clone();
        self.services.tokio.spawn(async move {
            manager.stop_tunnel(&rid).await;
        });
        self.network.rules.retain(|r| r.id != rule_id);
        let _ = self
            .services
            .db
            .save_json_meta("ssh_tunnels", &self.network.rules, false);
        self.set_status("已删除隧道规则", cx);
    }

    /// Resolves ordered jump-host chain `(host, proxy)` for `ssh_id`.
    pub fn resolve_jump_chain_for(&self, ssh_id: i64) -> Vec<(SshHostInfo, Option<bt_core::ProxyInfo>)> {
        let Some(ids) = self.network.jump_host_map.get(&ssh_id) else {
            return Vec::new();
        };
        ids.iter()
            .filter_map(|&jid| {
                let h = self.ssh_hosts.iter().find(|x| x.ssh_id == jid)?.clone();
                let p = self.services.db.get_proxy(h.proxy_id).ok().flatten();
                Some((h, p))
            })
            .collect()
    }

    pub fn build_ssh_connect_options(&self, host: &SshHostInfo) -> bt_core::SshConnectOptions {
        let host_port = format!("{}:{}", host.host, host.port);
        let expected_fingerprint = self
            .network
            .known_hosts
            .iter()
            .find(|k| k.host_port == host_port)
            .map(|k| k.fingerprint.clone());
        let otp_code = self
            .vault
            .otp_entries
            .iter()
            .find(|o| o.bound_ssh_id == Some(host.ssh_id))
            .and_then(|o| o.generate_now().ok().map(|(c, _)| c));
        bt_core::SshConnectOptions {
            algorithm_mode: self.settings.ssh_algorithm_mode,
            keepalive_secs: self.settings.ssh_keepalive_secs,
            otp_code,
            known_host_policy: self.settings.known_host_policy,
            expected_fingerprint,
        }
    }

    pub fn record_known_host_key(&mut self, host_port: &str, alg: String, fp: String) {
        let now = chrono::Utc::now().timestamp();
        if let Some(existing) = self
            .network
            .known_hosts
            .iter_mut()
            .find(|k| k.host_port == host_port)
        {
            existing.algorithm = alg;
            existing.fingerprint = fp;
            existing.last_seen_at = now;
        } else {
            self.network.known_hosts.push(bt_core::KnownHostRecord {
                host_port: host_port.to_string(),
                algorithm: alg,
                fingerprint: fp,
                first_seen_at: now,
                last_seen_at: now,
            });
        }
        let _ = self
            .services
            .db
            .save_json_meta("known_hosts", &self.network.known_hosts, false);
    }

    pub fn render_tunnels_view(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let hosts = self.ssh_hosts.clone();
        let rules = self.network.rules.clone();
        let mode = self.network.form_mode;
        let sel_ssh = if self.network.form_ssh_id > 0 {
            self.network.form_ssh_id
        } else {
            hosts.first().map(|h| h.ssh_id).unwrap_or(0)
        };
        let known_hosts = self.network.known_hosts.clone();
        let jump_target = if self.network.jump_selected_host_id > 0 {
            self.network.jump_selected_host_id
        } else {
            hosts.first().map(|h| h.ssh_id).unwrap_or(0)
        };
        let jump_bastion = self.network.jump_selected_bastion_id;

        v_flex()
            .id("tunnels-view-scroll")
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .gap_4()
            // 1. One-Off Quick Connect & Local Terminal Bar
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
                                    .child("快速直连 & 本机终端 / Telnet"),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("qc-local-ps")
                                            .outline()
                                            .xsmall()
                                            .icon(IconName::Terminal)
                                            .label("本机 PowerShell")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_local_shell_tab("powershell.exe", window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("qc-local-cmd")
                                            .outline()
                                            .xsmall()
                                            .label("CMD")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_local_shell_tab("cmd.exe", window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("qc-local-wsl")
                                            .outline()
                                            .xsmall()
                                            .label("WSL")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_local_shell_tab("wsl.exe", window, cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.network.quick_connect_input).cleanable(true)),
                            )
                            .child(
                                Button::new("qc-go-btn")
                                    .primary()
                                    .small()
                                    .icon(IconName::Play)
                                    .label("立即连接")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_temporary_quick_connect(window, cx);
                                    })),
                            ),
                    ),
            )
            // 2. SSH Port Forwarding Tunnels (-L / -R / -D)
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
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .child(format!(
                                        "SSH 端口转发隧道（运行中 {} / 共 {}）",
                                        self.network.manager.active_count(),
                                        rules.len()
                                    )),
                            )
                            .child(
                                h_flex().gap_1().children(
                                    [
                                        TunnelMode::Local,
                                        TunnelMode::Remote,
                                        TunnelMode::DynamicSocks5,
                                    ]
                                    .into_iter()
                                    .map(|m| {
                                        let active = mode == m;
                                        Button::new(format!("tun-mode-{m:?}"))
                                            .xsmall()
                                            .when(active, |b| b.primary())
                                            .when(!active, |b| b.outline())
                                            .label(m.label())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.network.form_mode = m;
                                                cx.notify();
                                            }))
                                    }),
                                ),
                            ),
                    )
                    // Select SSH host pills
                    .child(
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("通道主机:"),
                            )
                            .children(hosts.iter().filter(|h| !h.os_type.eq_ignore_ascii_case("windows")).take(12).map(|h| {
                                let hid = h.ssh_id;
                                let active = sel_ssh == hid;
                                Button::new(format!("tun-host-{hid}"))
                                    .xsmall()
                                    .when(active, |b| b.primary())
                                    .when(!active, |b| b.ghost())
                                    .label(h.title.clone())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.network.form_ssh_id = hid;
                                        cx.notify();
                                    }))
                            })),
                    )
                    // Rule inputs
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(div().w(px(140.0)).child(Input::new(&self.network.form_name)))
                            .child(div().w(px(110.0)).child(Input::new(&self.network.form_bind_host)))
                            .child(div().w(px(76.0)).child(Input::new(&self.network.form_bind_port)))
                            .when(mode != TunnelMode::DynamicSocks5, |row| {
                                row.child(div().text_xs().child("→"))
                                    .child(div().w(px(120.0)).child(Input::new(&self.network.form_target_host)))
                                    .child(div().w(px(76.0)).child(Input::new(&self.network.form_target_port)))
                            })
                            .child(
                                Button::new("tun-add-btn")
                                    .primary()
                                    .small()
                                    .icon(IconName::Plus)
                                    .label("添加隧道")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.add_tunnel_rule_action(window, cx);
                                    })),
                            ),
                    )
                    // Existing tunnel rules
                    .children(rules.into_iter().map(|r| {
                        let rid = r.id.clone();
                        let rid_del = r.id.clone();
                        let state = self.network.manager.state_of(&r.id);
                        let active = matches!(state, TunnelRuntimeState::Active { .. });
                        let host_title = hosts
                            .iter()
                            .find(|h| h.ssh_id == r.ssh_id)
                            .map(|h| h.title.as_str())
                            .unwrap_or("未知主机");
                        let route_desc = match r.mode {
                            TunnelMode::DynamicSocks5 => {
                                format!("SOCKS5 {}:{}  via {}", r.bind_host, r.bind_port, host_title)
                            }
                            TunnelMode::Local => format!(
                                "{}:{} → {}:{}  via {}",
                                r.bind_host, r.bind_port, r.target_host, r.target_port, host_title
                            ),
                            TunnelMode::Remote => format!(
                                "远端 {}:{} → 本地 {}:{}  via {}",
                                r.bind_host, r.bind_port, r.target_host, r.target_port, host_title
                            ),
                        };
                        let stats_desc = match state {
                            TunnelRuntimeState::Active {
                                actual_port,
                                active_conns,
                                bytes_tx,
                                bytes_rx,
                            } => format!(
                                "运行中 :{actual_port} · 连接 {active_conns} · ↑{}KB ↓{}KB",
                                bytes_tx / 1024,
                                bytes_rx / 1024
                            ),
                            TunnelRuntimeState::Stopped => "已停止".into(),
                            TunnelRuntimeState::Error(e) => format!("错误: {e}"),
                        };
                        h_flex()
                            .p_2()
                            .rounded(px(5.0))
                            .bg(theme.background)
                            .border_1()
                            .border_color(if active { theme.success } else { theme.border })
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .gap_0p5()
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .rounded(px(3.0))
                                                    .bg(theme.primary.opacity(0.15))
                                                    .text_xs()
                                                    .font_semibold()
                                                    .text_color(theme.primary)
                                                    .child(r.mode.short_tag()),
                                            )
                                            .child(div().text_xs().font_semibold().child(r.name))
                                            .child(
                                                div()
                                                    .font_family(theme.mono_font_family.clone())
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child(route_desc),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(if active {
                                                theme.success
                                            } else {
                                                theme.muted_foreground
                                            })
                                            .child(stats_desc),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new(format!("tun-tog-{rid}"))
                                            .xsmall()
                                            .when(active, |b| b.danger())
                                            .when(!active, |b| b.primary())
                                            .label(if active { "停止" } else { "启动" })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_tunnel_rule_action(rid.clone(), cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("tun-del-{rid_del}"))
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::Trash)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.delete_tunnel_rule_action(rid_del.clone(), cx);
                                            })),
                                    ),
                            )
                    })),
            )
            // 3. SSH Jump Host (Bastion) Chain Binding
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
                            .child("SSH 跳板机链路绑定 (Jump Host / Bastion)"),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .items_center()
                            .child(div().text_xs().text_color(theme.muted_foreground).child("目标主机:"))
                            .children(hosts.iter().take(10).map(|h| {
                                let hid = h.ssh_id;
                                Button::new(format!("jmp-tgt-{hid}"))
                                    .xsmall()
                                    .when(jump_target == hid, |b| b.primary())
                                    .when(jump_target != hid, |b| b.ghost())
                                    .label(h.title.clone())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.network.jump_selected_host_id = hid;
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .items_center()
                            .child(div().text_xs().text_color(theme.muted_foreground).child("经由跳板机:"))
                            .child(
                                Button::new("jmp-none")
                                    .xsmall()
                                    .when(jump_bastion == 0, |b| b.primary())
                                    .when(jump_bastion != 0, |b| b.ghost())
                                    .label("无 (直连)")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.network.jump_selected_bastion_id = 0;
                                        cx.notify();
                                    })),
                            )
                            .children(hosts.iter().filter(|h| h.ssh_id != jump_target).take(10).map(|h| {
                                let hid = h.ssh_id;
                                Button::new(format!("jmp-bas-{hid}"))
                                    .xsmall()
                                    .when(jump_bastion == hid, |b| b.primary())
                                    .when(jump_bastion != hid, |b| b.ghost())
                                    .label(h.title.clone())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.network.jump_selected_bastion_id = hid;
                                        cx.notify();
                                    }))
                            }))
                            .child(
                                Button::new("jmp-save-btn")
                                    .primary()
                                    .xsmall()
                                    .label(if jump_bastion == 0 {
                                        "清空链路"
                                    } else {
                                        "追加跳板"
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if jump_target <= 0 {
                                            return;
                                        }
                                        if jump_bastion == 0 {
                                            this.network.jump_host_map.remove(&jump_target);
                                            this.set_status("已清空该主机的跳板机链路", cx);
                                        } else {
                                            let chain = this
                                                .network
                                                .jump_host_map
                                                .entry(jump_target)
                                                .or_default();
                                            if chain.contains(&jump_bastion) {
                                                this.set_status("该跳板机已在链路中，已防止重复环路", cx);
                                                return;
                                            }
                                            chain.push(jump_bastion);
                                            let hop_count = chain.len();
                                            this.set_status(
                                                format!("已追加跳板节点（当前共 {hop_count} 跳）"),
                                                cx,
                                            );
                                        }
                                        let _ = this.services.db.save_json_meta(
                                            "ssh_jump_hosts",
                                            &this.network.jump_host_map,
                                            false,
                                        );
                                        cx.notify();
                                    })),
                            ),
                    )
                    .children({
                        let map_snapshot: Vec<(i64, Vec<i64>)> = self
                            .network
                            .jump_host_map
                            .iter()
                            .filter(|(_, v)| !v.is_empty())
                            .map(|(&k, v)| (k, v.clone()))
                            .collect();
                        let hosts_ref = hosts.clone();
                        map_snapshot
                            .into_iter()
                            .map(|(tid, hops)| {
                            let target_name = hosts_ref
                                .iter()
                                .find(|h| h.ssh_id == tid)
                                .map(|h| h.title.as_str())
                                .unwrap_or("未知目标")
                                .to_string();
                            let hop_names: Vec<String> = hops
                                .iter()
                                .map(|&hid| {
                                    hosts_ref
                                        .iter()
                                        .find(|h| h.ssh_id == hid)
                                        .map(|h| h.title.clone())
                                        .unwrap_or_else(|| format!("#{hid}"))
                                })
                                .collect();
                            h_flex()
                                .px_2()
                                .py_1()
                                .rounded(px(4.0))
                                .bg(theme.background)
                                .border_1()
                                .border_color(theme.border)
                                .justify_between()
                                .items_center()
                                .child(
                                    div()
                                        .font_family(theme.mono_font_family.clone())
                                        .text_xs()
                                        .child(format!("本机 → {} → {}", hop_names.join(" → "), target_name)),
                                )
                                .child(
                                    Button::new(format!("jmp-clr-{tid}"))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::Trash)
                                        .tooltip("移除此主机的跳板链路")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.network.jump_host_map.remove(&tid);
                                            let _ = this.services.db.save_json_meta(
                                                "ssh_jump_hosts",
                                                &this.network.jump_host_map,
                                                false,
                                            );
                                            this.set_status("已移除跳板链路绑定", cx);
                                        })),
                                )
                        })
                        .collect::<Vec<_>>()
                    }),
            )
            // 4. Known Hosts Fingerprint Manager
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
                            .child(format!("已信任 SSH 主机指纹 (known_hosts · {})", known_hosts.len())),
                    )
                    .children(known_hosts.into_iter().map(|kh| {
                        let hp = kh.host_port.clone();
                        h_flex()
                            .p_2()
                            .rounded(px(4.0))
                            .bg(theme.background)
                            .border_1()
                            .border_color(theme.border)
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .gap_0p5()
                                    .child(div().text_xs().font_semibold().child(format!(
                                        "{} ({})",
                                        kh.host_port, kh.algorithm
                                    )))
                                    .child(
                                        div()
                                            .font_family(theme.mono_font_family.clone())
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(kh.fingerprint),
                                    ),
                            )
                            .child(
                                Button::new(format!("kh-del-{hp}"))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Trash)
                                    .tooltip("移除指纹记录")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.network
                                            .known_hosts
                                            .retain(|k| k.host_port != hp);
                                        let _ = this.services.db.save_json_meta(
                                            "known_hosts",
                                            &this.network.known_hosts,
                                            false,
                                        );
                                        cx.notify();
                                    })),
                            )
                    })),
            )
    }
}
