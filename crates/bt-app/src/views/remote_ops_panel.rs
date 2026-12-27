//! P0 Remote Host Operations & Monitoring Panel (`Monitor` right-rail drawer upgraded):
//! - Overview + Live Trend Sparkline Charts (CPU / RAM / Network history + OS/NAS distro badge)
//! - Remote Process Manager (`ps`, SIGTERM, SIGKILL, renice)
//! - Listening Ports Inspector (`ss`/`netstat`, Loopback vs AllInterfaces exposure)
//! - System Services Manager (`systemd`/`OpenRC`/`SysV`, start/stop/restart/enable/disable)
//! - Docker / Podman & Compose Manager (containers, images, volumes, networks, logs)
//! - NVIDIA GPU / Ascend NPU Accelerator Monitor

use bt_core::{
    DockerAction, PortExposure, ProcessSignal, ServiceAction, control_docker_container,
    control_remote_service, detect_os_badge, fetch_docker_logs, fetch_docker_overview,
    fetch_gpu_overview, list_remote_ports, list_remote_processes, list_remote_services,
    renice_remote_process, signal_remote_process,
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
use gpui_kit::{Context, IntoElement, ParentElement, Styled, div, px};
use uuid::Uuid;

use crate::features::RemoteOpsSubTab;
use crate::state::WorkspaceTab;
use crate::workspace::MainWorkspace;

impl MainWorkspace {
    pub fn refresh_active_remote_ops(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
        let ssh = self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => tt.active_pane()?.ssh_client.clone(),
            _ => None,
        });
        let Some(ssh) = ssh else {
            self.remote_ops.last_error = Some("当前终端尚未建立 SSH 连接".into());
            cx.notify();
            return;
        };

        let sub = self.remote_ops.sub_tab;
        if sub == RemoteOpsSubTab::Overview {
            self.sample_terminal_telemetry(tab_id, cx);
            return;
        }

        self.remote_ops.loading = true;
        self.remote_ops.last_error = None;
        cx.notify();

        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            match sub {
                RemoteOpsSubTab::Processes => {
                    let res = tokio
                        .spawn(async move { list_remote_processes(&ssh).await })
                        .await
                        .unwrap_or_else(|e| Err(bt_core::BtError::Ssh(e.to_string())));
                    let _ = this.update(cx, |ws, cx| {
                        ws.remote_ops.loading = false;
                        match res {
                            Ok(rows) => ws.remote_ops.processes = rows,
                            Err(e) => ws.remote_ops.last_error = Some(e.to_string()),
                        }
                        cx.notify();
                    });
                }
                RemoteOpsSubTab::Ports => {
                    let res = tokio
                        .spawn(async move { list_remote_ports(&ssh).await })
                        .await
                        .unwrap_or_else(|e| Err(bt_core::BtError::Ssh(e.to_string())));
                    let _ = this.update(cx, |ws, cx| {
                        ws.remote_ops.loading = false;
                        match res {
                            Ok(rows) => ws.remote_ops.ports = rows,
                            Err(e) => ws.remote_ops.last_error = Some(e.to_string()),
                        }
                        cx.notify();
                    });
                }
                RemoteOpsSubTab::Services => {
                    let res = tokio
                        .spawn(async move { list_remote_services(&ssh).await })
                        .await
                        .unwrap_or_else(|e| Err(bt_core::BtError::Ssh(e.to_string())));
                    let _ = this.update(cx, |ws, cx| {
                        ws.remote_ops.loading = false;
                        match res {
                            Ok(snap) => ws.remote_ops.services = Some(snap),
                            Err(e) => ws.remote_ops.last_error = Some(e.to_string()),
                        }
                        cx.notify();
                    });
                }
                RemoteOpsSubTab::Docker => {
                    let res = tokio
                        .spawn(async move { fetch_docker_overview(&ssh).await })
                        .await
                        .unwrap_or_else(|e| Err(bt_core::BtError::Ssh(e.to_string())));
                    let _ = this.update(cx, |ws, cx| {
                        ws.remote_ops.loading = false;
                        match res {
                            Ok(ov) => ws.remote_ops.docker = Some(ov),
                            Err(e) => ws.remote_ops.last_error = Some(e.to_string()),
                        }
                        cx.notify();
                    });
                }
                RemoteOpsSubTab::Gpu => {
                    let res = tokio
                        .spawn(async move { fetch_gpu_overview(&ssh).await })
                        .await
                        .unwrap_or_else(|e| Err(bt_core::BtError::Ssh(e.to_string())));
                    let _ = this.update(cx, |ws, cx| {
                        ws.remote_ops.loading = false;
                        match res {
                            Ok(devs) => ws.remote_ops.gpus = devs,
                            Err(e) => ws.remote_ops.last_error = Some(e.to_string()),
                        }
                        cx.notify();
                    });
                }
                RemoteOpsSubTab::Overview => {}
            }
        })
        .detach();
    }

    pub fn send_process_signal_action(
        &mut self,
        tab_id: Uuid,
        pid: u32,
        sig: ProcessSignal,
        cx: &mut Context<Self>,
    ) {
        let Some(ssh) = self.active_ssh_client_of(tab_id) else {
            return;
        };
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move { signal_remote_process(&ssh, pid, sig).await })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Ssh(e.to_string())));
            let _ = this.update(cx, |ws, cx| match res {
                Ok(msg) => {
                    ws.set_status(msg, cx);
                    ws.refresh_active_remote_ops(tab_id, cx);
                }
                Err(e) => ws.set_status(format!("进程操作失败: {e}"), cx),
            });
        })
        .detach();
    }

    pub fn renice_process_action(
        &mut self,
        tab_id: Uuid,
        pid: u32,
        nice: i32,
        cx: &mut Context<Self>,
    ) {
        let Some(ssh) = self.active_ssh_client_of(tab_id) else {
            return;
        };
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move { renice_remote_process(&ssh, pid, nice).await })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Ssh(e.to_string())));
            let _ = this.update(cx, |ws, cx| match res {
                Ok(msg) => {
                    ws.set_status(msg, cx);
                    ws.refresh_active_remote_ops(tab_id, cx);
                }
                Err(e) => ws.set_status(format!("调整优先级失败: {e}"), cx),
            });
        })
        .detach();
    }

    pub fn control_service_action(
        &mut self,
        tab_id: Uuid,
        name: String,
        action: ServiceAction,
        cx: &mut Context<Self>,
    ) {
        let Some(ssh) = self.active_ssh_client_of(tab_id) else {
            return;
        };
        let backend = self
            .remote_ops
            .services
            .as_ref()
            .map(|s| s.backend)
            .unwrap_or(bt_core::ServiceBackend::Systemd);
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move { control_remote_service(&ssh, backend, &name, action).await })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Ssh(e.to_string())));
            let _ = this.update(cx, |ws, cx| match res {
                Ok(msg) => {
                    ws.set_status(msg, cx);
                    ws.refresh_active_remote_ops(tab_id, cx);
                }
                Err(e) => ws.set_status(format!("服务控制失败: {e}"), cx),
            });
        })
        .detach();
    }

    pub fn control_docker_action(
        &mut self,
        tab_id: Uuid,
        container_id: String,
        action: DockerAction,
        cx: &mut Context<Self>,
    ) {
        let Some(ssh) = self.active_ssh_client_of(tab_id) else {
            return;
        };
        let runtime = self
            .remote_ops
            .docker
            .as_ref()
            .map(|d| d.runtime_bin.clone())
            .unwrap_or_else(|| "docker".into());
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move {
                    control_docker_container(&ssh, &runtime, &container_id, action).await
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Ssh(e.to_string())));
            let _ = this.update(cx, |ws, cx| match res {
                Ok(msg) => {
                    ws.set_status(msg, cx);
                    ws.refresh_active_remote_ops(tab_id, cx);
                }
                Err(e) => ws.set_status(format!("容器操作失败: {e}"), cx),
            });
        })
        .detach();
    }

    pub fn inspect_docker_logs_action(
        &mut self,
        tab_id: Uuid,
        container_id: String,
        container_name: String,
        cx: &mut Context<Self>,
    ) {
        let Some(ssh) = self.active_ssh_client_of(tab_id) else {
            return;
        };
        let runtime = self
            .remote_ops
            .docker
            .as_ref()
            .map(|d| d.runtime_bin.clone())
            .unwrap_or_else(|| "docker".into());
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move { fetch_docker_logs(&ssh, &runtime, &container_id, 120).await })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Ssh(e.to_string())));
            let _ = this.update(cx, |ws, cx| match res {
                Ok(logs) => {
                    ws.remote_ops.docker_logs = Some((container_name, logs));
                    cx.notify();
                }
                Err(e) => ws.set_status(format!("读取容器日志失败: {e}"), cx),
            });
        })
        .detach();
    }

    pub fn active_ssh_client_of(&self, tab_id: Uuid) -> Option<std::sync::Arc<bt_core::SshClient>> {
        self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => tt.active_pane()?.ssh_client.clone(),
            _ => None,
        })
    }

    /// Upgraded right-rail `Monitor` & Remote Host Operations Suite.
    pub fn render_remote_ops_tool(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let active_info = self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if Some(tt.id) == self.active_tab_id => {
                let p = tt.active_pane()?;
                Some((tt.id, p.pane_id, p.telemetry.clone(), p.connected))
            }
            _ => None,
        });
        let Some((tab_id, pane_id, tel_opt, _connected)) = active_info else {
            return div()
                .p_4()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("请先连接一个 SSH 终端以启用远程主机监控、进程、端口、服务与 Docker 运维面板。")
                .into_any_element();
        };

        let sub = self.remote_ops.sub_tab;
        let filter_q = self
            .remote_ops
            .filter_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let sub_tabs = [
            RemoteOpsSubTab::Overview,
            RemoteOpsSubTab::Processes,
            RemoteOpsSubTab::Ports,
            RemoteOpsSubTab::Services,
            RemoteOpsSubTab::Docker,
            RemoteOpsSubTab::Gpu,
        ];

        let content: gpui_kit::AnyElement = match sub {
            RemoteOpsSubTab::Overview => {
                self.render_ops_overview_trend(tab_id, pane_id, tel_opt, cx)
            }
            RemoteOpsSubTab::Processes => self.render_ops_processes(tab_id, &filter_q, cx),
            RemoteOpsSubTab::Ports => self.render_ops_ports(&filter_q, cx),
            RemoteOpsSubTab::Services => self.render_ops_services(tab_id, &filter_q, cx),
            RemoteOpsSubTab::Docker => self.render_ops_docker(tab_id, &filter_q, cx),
            RemoteOpsSubTab::Gpu => self.render_ops_gpu(cx),
        };

        v_flex()
            .size_full()
            .p_2()
            .gap_2()
            .overflow_hidden()
            // Sub-tab switcher strip
            .child(
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .items_center()
                    .children(sub_tabs.into_iter().map(|st| {
                        let active = sub == st;
                        Button::new(format!("ops-sub-{st:?}"))
                            .xsmall()
                            .when(active, |b| b.primary())
                            .when(!active, |b| b.ghost())
                            .label(st.label())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remote_ops.sub_tab = st;
                                this.refresh_active_remote_ops(tab_id, cx);
                            }))
                    }))
                    .child(
                        Button::new("ops-refresh-now")
                            .outline()
                            .xsmall()
                            .icon(IconName::RefreshCw)
                            .tooltip("立即刷新当前视图")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.refresh_active_remote_ops(tab_id, cx);
                            })),
                    ),
            )
            .when(sub != RemoteOpsSubTab::Overview && sub != RemoteOpsSubTab::Gpu, |el| {
                el.child(Input::new(&self.remote_ops.filter_input).cleanable(true))
            })
            .when(self.remote_ops.loading, |el| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(theme.info)
                        .child("正在通过 SSH 采集远程主机状态..."),
                )
            })
            .when_some(self.remote_ops.last_error.clone(), |el, err| {
                el.child(div().text_xs().text_color(theme.danger).child(err))
            })
            .child(div().flex_1().w_full().overflow_hidden().child(content))
            .into_any_element()
    }

    fn render_ops_overview_trend(
        &self,
        tab_id: Uuid,
        pane_id: Uuid,
        tel_opt: Option<bt_core::HostTelemetry>,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let history = self.remote_ops.histories.get(&pane_id);
        let cpu_pts: Vec<f32> = history
            .map(|h| h.points.iter().map(|p| p.cpu_percent).collect())
            .unwrap_or_default();
        let mem_pts: Vec<f32> = history
            .map(|h| h.points.iter().map(|p| p.mem_percent).collect())
            .unwrap_or_default();

        let render_sparkline = |title: &'static str, pts: &[f32], color: gpui_kit::Hsla| {
            let max_bars = 28usize;
            let slice = if pts.len() > max_bars {
                &pts[pts.len() - max_bars..]
            } else {
                pts
            };
            let latest = slice.last().copied().unwrap_or(0.0);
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
                                .text_color(theme.muted_foreground)
                                .child(title),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(color)
                                .child(format!("{latest:.1}% ({} 样本)", pts.len())),
                        ),
                )
                .child(
                    h_flex()
                        .h(px(34.0))
                        .w_full()
                        .items_end()
                        .gap(px(2.0))
                        .children(slice.iter().map(|v| {
                            let h = ((v.clamp(0.0, 100.0) / 100.0) * 32.0).max(2.0);
                            div().flex_1().h(px(h)).rounded_t(px(1.5)).bg(color.opacity(0.85))
                        })),
                )
        };

        v_flex()
            .id("ops-overview-scroll")
            .size_full()
            .overflow_y_scroll()
            .gap_2()
            .child(match tel_opt {
                Some(t) => {
                    let badge = detect_os_badge(&t.os_release);
                    v_flex()
                        .gap_2()
                        .child(
                            h_flex()
                                .p_2()
                                .rounded(px(5.0))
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
                                                .text_xs()
                                                .font_semibold()
                                                .child(t.hostname.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(format!(
                                                    "{} · 运行 {} 天 · 进程 {}/{}",
                                                    t.os_release,
                                                    t.uptime_days,
                                                    t.process_running,
                                                    t.process_total
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(4.0))
                                        .bg(theme.primary.opacity(0.14))
                                        .text_xs()
                                        .font_medium()
                                        .text_color(theme.primary)
                                        .child(badge),
                                ),
                        )
                        .child(self.metric_block(
                            "CPU 使用率",
                            &format!("{:.1}%", t.cpu_percent),
                            &format!(
                                "{} 核 · Load {:.2} / {:.2} / {:.2}",
                                t.cpu_cores, t.load_one, t.load_five, t.load_fifteen
                            ),
                            Some(t.cpu_percent),
                            cx,
                        ))
                        .child(self.metric_block(
                            "内存使用率",
                            &format!("{:.1}%", t.mem_percent),
                            &format!(
                                "{:.2} / {:.2} GB",
                                t.mem_used_bytes as f64 / 1_073_741_824.0,
                                t.mem_total_bytes as f64 / 1_073_741_824.0
                            ),
                            Some(t.mem_percent),
                            cx,
                        ))
                        .child(
                            h_flex()
                                .p_2()
                                .rounded(px(5.0))
                                .bg(theme.background)
                                .border_1()
                                .border_color(theme.border)
                                .justify_between()
                                .text_xs()
                                .child(format!(
                                    "网络 ↓ {:.1} KB/s  ↑ {:.1} KB/s",
                                    t.net_rx_per_sec as f64 / 1024.0,
                                    t.net_tx_per_sec as f64 / 1024.0
                                ))
                                .child(format!(
                                    "磁盘 R {:.0} / W {:.0} KB/s",
                                    t.disk_read_per_sec as f64 / 1024.0,
                                    t.disk_write_per_sec as f64 / 1024.0
                                )),
                        )
                        .when(!cpu_pts.is_empty(), |el| {
                            el.child(render_sparkline("CPU 历史趋势", &cpu_pts, theme.primary))
                                .child(render_sparkline("内存历史趋势", &mem_pts, theme.info))
                        })
                        .into_any_element()
                }
                None => v_flex()
                    .p_3()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("尚未采样，点击下方按钮立即采集 /proc 指标并绘制趋势曲线。"),
                    )
                    .child(
                        Button::new("ops-first-sample")
                            .primary()
                            .xsmall()
                            .label("立即采样")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.sample_terminal_telemetry(tab_id, cx);
                            })),
                    )
                    .into_any_element(),
            })
            .into_any_element()
    }

    fn render_ops_processes(
        &self,
        tab_id: Uuid,
        q: &str,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let rows: Vec<_> = self
            .remote_ops
            .processes
            .iter()
            .filter(|p| {
                q.is_empty()
                    || p.command.to_ascii_lowercase().contains(q)
                    || p.user.to_ascii_lowercase().contains(q)
                    || p.pid.to_string().contains(q)
            })
            .take(80)
            .cloned()
            .collect();

        v_flex()
            .id("ops-proc-scroll")
            .size_full()
            .overflow_y_scroll()
            .gap_1()
            .children(rows.into_iter().map(|p| {
                let pid = p.pid;
                v_flex()
                    .p_2()
                    .gap_1()
                    .rounded(px(4.0))
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_xs()
                                    .font_semibold()
                                    .child(format!(
                                        "PID {} · {} · CPU {:.1}% · MEM {:.1}%",
                                        p.pid, p.user, p.cpu_percent, p.mem_percent
                                    )),
                            )
                            .child(
                                h_flex()
                                    .gap_0p5()
                                    .child(
                                        Button::new(format!("proc-nice-{pid}"))
                                            .ghost()
                                            .xsmall()
                                            .label("NI+10")
                                            .tooltip("降低进程优先级 (renice +10)")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.renice_process_action(tab_id, pid, 10, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("proc-term-{pid}"))
                                            .outline()
                                            .xsmall()
                                            .label("TERM")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.send_process_signal_action(
                                                    tab_id,
                                                    pid,
                                                    ProcessSignal::Term,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("proc-kill-{pid}"))
                                            .danger()
                                            .xsmall()
                                            .label("KILL")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.send_process_signal_action(
                                                    tab_id,
                                                    pid,
                                                    ProcessSignal::Kill,
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(p.command),
                    )
            }))
            .into_any_element()
    }

    fn render_ops_ports(&self, q: &str, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let rows: Vec<_> = self
            .remote_ops
            .ports
            .iter()
            .filter(|p| {
                q.is_empty()
                    || p.port.to_string().contains(q)
                    || p.process.to_ascii_lowercase().contains(q)
                    || p.address.to_ascii_lowercase().contains(q)
            })
            .cloned()
            .collect();

        v_flex()
            .id("ops-ports-scroll")
            .size_full()
            .overflow_y_scroll()
            .gap_1()
            .children(rows.into_iter().map(|p| {
                let exp_color = match p.exposure {
                    PortExposure::AllInterfaces => theme.warning,
                    PortExposure::Loopback => theme.success,
                    PortExposure::Interface => theme.info,
                };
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
                            .child(
                                div()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_xs()
                                    .font_semibold()
                                    .child(format!(
                                        "{} {}:{}",
                                        p.protocol.label(),
                                        p.address,
                                        p.port
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!(
                                        "{} {}",
                                        if p.process.is_empty() {
                                            "未知进程"
                                        } else {
                                            &p.process
                                        },
                                        p.pid.map(|id| format!("(PID {id})")).unwrap_or_default()
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.0))
                            .bg(exp_color.opacity(0.14))
                            .text_xs()
                            .text_color(exp_color)
                            .child(p.exposure.label()),
                    )
            }))
            .into_any_element()
    }

    fn render_ops_services(
        &self,
        tab_id: Uuid,
        q: &str,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let Some(snap) = self.remote_ops.services.as_ref() else {
            return div()
                .p_3()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("点击上方刷新按钮加载远程系统服务列表。")
                .into_any_element();
        };
        let rows: Vec<_> = snap
            .entries
            .iter()
            .filter(|s| {
                q.is_empty()
                    || s.name.to_ascii_lowercase().contains(q)
                    || s.description.to_ascii_lowercase().contains(q)
            })
            .take(80)
            .cloned()
            .collect();

        v_flex()
            .id("ops-svc-scroll")
            .size_full()
            .overflow_y_scroll()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(format!(
                        "服务管理器: {} · 共 {} 项",
                        snap.backend.label(),
                        snap.entries.len()
                    )),
            )
            .children(rows.into_iter().map(|s| {
                let name = s.name.clone();
                let n1 = name.clone();
                let n2 = name.clone();
                let n3 = name.clone();
                let state_color = match s.active_state.as_str() {
                    "active" => theme.success,
                    "failed" => theme.danger,
                    _ => theme.muted_foreground,
                };
                v_flex()
                    .p_2()
                    .gap_1()
                    .rounded(px(4.0))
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
                                    .truncate()
                                    .child(s.name),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(state_color)
                                    .child(format!("{} {}", s.active_state, s.enabled_state)),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new(format!("svc-start-{name}"))
                                    .ghost()
                                    .xsmall()
                                    .label("启动")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.control_service_action(
                                            tab_id,
                                            n1.clone(),
                                            ServiceAction::Start,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new(format!("svc-restart-{name}"))
                                    .outline()
                                    .xsmall()
                                    .label("重启")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.control_service_action(
                                            tab_id,
                                            n2.clone(),
                                            ServiceAction::Restart,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new(format!("svc-stop-{name}"))
                                    .ghost()
                                    .xsmall()
                                    .label("停止")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.control_service_action(
                                            tab_id,
                                            n3.clone(),
                                            ServiceAction::Stop,
                                            cx,
                                        );
                                    })),
                            ),
                    )
            }))
            .into_any_element()
    }

    fn render_ops_docker(
        &self,
        tab_id: Uuid,
        q: &str,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let Some(ov) = self.remote_ops.docker.as_ref() else {
            return div()
                .p_3()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("点击上方刷新按钮检测远端 Docker / Podman 运行时。")
                .into_any_element();
        };
        if !ov.available {
            return div()
                .p_3()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("远端主机未安装 Docker 或 Podman。")
                .into_any_element();
        }
        let containers: Vec<_> = ov
            .containers
            .iter()
            .filter(|c| {
                q.is_empty()
                    || c.name.to_ascii_lowercase().contains(q)
                    || c.image.to_ascii_lowercase().contains(q)
            })
            .cloned()
            .collect();

        v_flex()
            .id("ops-docker-scroll")
            .size_full()
            .overflow_y_scroll()
            .gap_1p5()
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(format!(
                        "{} · 容器 {} · 镜像 {} · 卷 {} · Compose {}",
                        ov.version,
                        ov.containers.len(),
                        ov.images.len(),
                        ov.volumes.len(),
                        ov.compose_projects.len()
                    )),
            )
            .when_some(self.remote_ops.docker_logs.clone(), |el, (cname, logs)| {
                el.child(
                    v_flex()
                        .p_2()
                        .gap_1()
                        .rounded(px(5.0))
                        .bg(theme.background)
                        .border_1()
                        .border_color(theme.primary)
                        .child(
                            h_flex()
                                .justify_between()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_semibold()
                                        .child(format!("日志: {cname}")),
                                )
                                .child(
                                    Button::new("docker-close-logs")
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::X)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.remote_ops.docker_logs = None;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .id("docker-logs-scroll")
                                .max_h(px(180.0))
                                .overflow_y_scroll()
                                .font_family(theme.mono_font_family.clone())
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(logs),
                        ),
                )
            })
            .children(containers.into_iter().map(|c| {
                let cid = c.id.clone();
                let cname = c.name.clone();
                let c1 = cid.clone();
                let c2 = cid.clone();
                let c3 = cid.clone();
                let c4 = cid.clone();
                let running = c.state.eq_ignore_ascii_case("running");
                v_flex()
                    .p_2()
                    .gap_1()
                    .rounded(px(4.0))
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .justify_between()
                            .child(div().text_xs().font_semibold().truncate().child(c.name))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if running {
                                        theme.success
                                    } else {
                                        theme.muted_foreground
                                    })
                                    .child(c.state),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(format!("{} · {}", c.image, c.status)),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new(format!("dk-start-{cid}"))
                                    .ghost()
                                    .xsmall()
                                    .label(if running { "停止" } else { "启动" })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.control_docker_action(
                                            tab_id,
                                            c1.clone(),
                                            if running {
                                                DockerAction::Stop
                                            } else {
                                                DockerAction::Start
                                            },
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new(format!("dk-rst-{cid}"))
                                    .outline()
                                    .xsmall()
                                    .label("重启")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.control_docker_action(
                                            tab_id,
                                            c2.clone(),
                                            DockerAction::Restart,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new(format!("dk-log-{cid}"))
                                    .ghost()
                                    .xsmall()
                                    .label("日志")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.inspect_docker_logs_action(
                                            tab_id,
                                            c3.clone(),
                                            cname.clone(),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new(format!("dk-rm-{cid}"))
                                    .danger()
                                    .xsmall()
                                    .label("删除")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.control_docker_action(
                                            tab_id,
                                            c4.clone(),
                                            DockerAction::Remove,
                                            cx,
                                        );
                                    })),
                            ),
                    )
            }))
            .into_any_element()
    }

    fn render_ops_gpu(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        if self.remote_ops.gpus.is_empty() {
            return div()
                .p_3()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("未检测到 NVIDIA GPU (nvidia-smi) 或昇腾 NPU (npu-smi) 设备。")
                .into_any_element();
        }
        v_flex()
            .id("ops-gpu-scroll")
            .size_full()
            .overflow_y_scroll()
            .gap_2()
            .children(self.remote_ops.gpus.iter().map(|g| {
                let vram_pct = if g.mem_total_mb > 0 {
                    (g.mem_used_mb as f64 / g.mem_total_mb as f64) * 100.0
                } else {
                    0.0
                };
                v_flex()
                    .p_2p5()
                    .gap_1()
                    .rounded(px(5.0))
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .child(format!("#{} {} ({})", g.index, g.name, g.vendor)),
                    )
                    .child(self.metric_block(
                        "算力利用率",
                        &format!("{:.0}%", g.util_percent),
                        "",
                        Some(g.util_percent as f64),
                        cx,
                    ))
                    .child(self.metric_block(
                        "显存占用",
                        &format!("{vram_pct:.0}%"),
                        &format!("{} / {} MB", g.mem_used_mb, g.mem_total_mb),
                        Some(vram_pct),
                        cx,
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "温度: {} · 功耗: {}",
                                g.temp_c
                                    .map(|c| format!("{c:.0}°C"))
                                    .unwrap_or_else(|| "-".into()),
                                g.power_w
                                    .map(|w| format!("{w:.1}W"))
                                    .unwrap_or_else(|| "-".into()),
                            )),
                    )
            }))
            .into_any_element()
    }
}
