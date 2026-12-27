//! OxideTerm Multi-Pane Split Terminal Stage, 2-Row Bottom Command Bar,
//! Expandable Multi-Line Command Sender, Broadcast Sync Groups, Right-Click Context Menu,
//! Edit-Before-Paste Protection Modal, and Parameterized Quick Command Modal.

use std::sync::Arc;
use std::time::Duration;

use bt_core::{CommonShell, HostMonitor};
use bt_terminal::{SessionLogger, TerminalActionEvent, TerminalView, TransferEvent};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState, Textarea},
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    ClipboardItem, Context, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px, relative,
};
use uuid::Uuid;

use crate::split_tree::{MAX_PANES_PER_TAB, SplitAxis, SplitNode};
use crate::state::{
    ActivitySection, CmdTargetMode, PasteEditModalState, QuickCmdParamModalState,
    RightToolSection, TerminalContextMenuState, TerminalPane, TerminalTab, WorkspaceTab,
    extract_quick_cmd_params, interpolate_quick_cmd, strip_markdown_code_fences,
};
use crate::workspace::MainWorkspace;

impl MainWorkspace {
    pub fn active_pane_id_of(&self, tab_id: Uuid) -> Option<Uuid> {
        self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => Some(tt.active_pane_id),
            _ => None,
        })
    }

    pub fn focus_terminal_pane(
        &mut self,
        tab_id: Uuid,
        pane_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = if let Some(WorkspaceTab::Terminal(tab)) =
            self.tabs.iter_mut().find(|t| t.id() == tab_id)
        {
            tab.active_pane_id = pane_id;
            if let Some(p) = tab.pane_mut(pane_id) {
                p.has_unread_output = false;
                p.has_bell_alert = false;
                Some(p.view.clone())
            } else {
                None
            }
        } else {
            None
        };
        if let Some(v) = view {
            v.update(cx, |tv, cx| tv.focus(window, cx));
        }
        cx.notify();
    }

    /// Splits the active pane horizontally (Right) or vertically (Down), reusing the
    /// existing `SshClient` connection when connected (OxideTerm "Connect once, reuse everywhere").
    pub fn split_active_terminal_pane(
        &mut self,
        tab_id: Uuid,
        axis: SplitAxis,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (target_pane_id, ssh_id, existing_client, existing_sftp, host_label, title) =
            match self.tabs.iter().find(|t| t.id() == tab_id) {
                Some(WorkspaceTab::Terminal(tab)) => {
                    if tab.split_tree.pane_count() >= MAX_PANES_PER_TAB {
                        self.set_status("单标签页最多支持 16 个分屏窗格", cx);
                        return;
                    }
                    let Some(p) = tab.active_pane() else {
                        return;
                    };
                    (
                        p.pane_id,
                        p.ssh_id,
                        p.ssh_client.clone(),
                        p.sftp.clone(),
                        p.host_label.clone(),
                        p.title.clone(),
                    )
                }
                _ => return,
            };

        let new_pane_id = Uuid::new_v4();
        let pane = self.create_terminal_pane(
            tab_id,
            new_pane_id,
            ssh_id,
            title.clone(),
            host_label.clone(),
            window,
            cx,
        );
        let new_view = pane.view.clone();

        if let Some(WorkspaceTab::Terminal(tab)) =
            self.tabs.iter_mut().find(|t| t.id() == tab_id)
        {
            tab.zoomed_pane_id = None;
            tab.split_tree.split_pane(target_pane_id, new_pane_id, axis);
            tab.panes.push(pane);
            tab.active_pane_id = new_pane_id;
        }
        cx.notify();

        if let Some(client) = existing_client {
            // Reuse existing authenticated SSH2 multiplexed connection immediately!
            let services = self.services.clone();
            let auto_log = self.settings.terminal_session_log_auto;
            let strip_ansi = self.settings.terminal_session_log_strip_ansi;
            let log_dir = self.effective_session_log_dir();
            cx.spawn(async move |this, cx| {
                let tokio = services.tokio.clone();
                let client_clone = client.clone();
                let res = tokio
                    .spawn(async move {
                        let transport = client_clone
                            .open_shell(
                                100,
                                30,
                                "xterm-256color",
                                services.event_bus.clone(),
                                services.registry.clone(),
                            )
                            .await?;
                        let sftp = match existing_sftp {
                            Some(s) => Some(s),
                            None => client_clone.open_sftp().await.ok(),
                        };
                        Ok::<_, bt_core::BtError>((transport, sftp))
                    })
                    .await
                    .unwrap_or_else(|e| Err(bt_core::BtError::Ssh(e.to_string())));

                let _ = this.update(cx, |ws, cx| {
                    if let Some(WorkspaceTab::Terminal(tab)) =
                        ws.tabs.iter_mut().find(|t| t.id() == tab_id)
                    {
                        if let Some(p) = tab.pane_mut(new_pane_id) {
                            match res {
                                Ok((transport, sftp)) => {
                                    new_view.update(cx, |v, cx| v.attach_transport(transport, cx));
                                    p.connecting = false;
                                    p.connected = true;
                                    p.ssh_client = Some(client);
                                    p.monitor = sftp.as_ref().map(|s| HostMonitor::new(s.clone()));
                                    p.sftp = sftp;
                                    p.sftp_status = "SFTP 已复用连接".into();
                                    if auto_log {
                                        if let Ok(logger) =
                                            SessionLogger::start(&log_dir, &p.title, strip_ansi)
                                        {
                                            let logger = Arc::new(logger);
                                            p.view
                                                .read(cx)
                                                .emulator()
                                                .set_logger(Some(logger.clone()));
                                            p.session_logger = Some(logger);
                                        }
                                    }
                                }
                                Err(e) => {
                                    p.connecting = false;
                                    p.connected = false;
                                    new_view.update(cx, |v, cx| {
                                        v.write_local_banner(
                                            &format!("\r\n\x1b[31m✖ 分屏通道打开失败: {e}\x1b[0m\r\n"),
                                            cx,
                                        );
                                    });
                                }
                            }
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        } else if let Some(host) = self.ssh_hosts.iter().find(|h| h.ssh_id == ssh_id).cloned() {
            self.spawn_ssh_connect_for_pane(tab_id, new_pane_id, host, None, cx);
        }
    }

    /// Creates a new `TerminalPane` entity wired with all OxideTerm transfer, broadcast,
    /// trigger, bell, context-menu, paste-protection, and image-paste subscriptions.
    pub fn create_terminal_pane(
        &mut self,
        tab_id: Uuid,
        pane_id: Uuid,
        ssh_id: i64,
        title: SharedString,
        host_label: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TerminalPane {
        let tokio_handle = self.services.tokio.handle().clone();
        let event_bus = self.services.event_bus.clone();
        let settings = self.settings.clone();

        let term_view = cx.new(|cx| {
            let mut v = TerminalView::new_with_settings(tokio_handle, event_bus, &settings, cx);
            v.write_local_banner(
                &format!(
                    "\x1b[38;5;75m● SSH\x1b[0m \x1b[2m正在建立会话 {host_label} ...\x1b[0m\r\n"
                ),
                cx,
            );
            v
        });
        term_view.update(cx, |v, cx| v.focus(window, cx));

        let transfer_sub = cx.subscribe(&term_view, move |this, view, ev: &TransferEvent, cx| {
            this.handle_terminal_transfer_event(tab_id, pane_id, view, ev, cx);
        });

        let action_sub =
            cx.subscribe_in(&term_view, window, move |this, _view, ev: &TerminalActionEvent, window, cx| {
                this.handle_terminal_action_event(tab_id, pane_id, ev.clone(), window, cx);
            });

        TerminalPane {
            pane_id,
            ssh_id,
            title,
            host_label,
            view: term_view,
            ssh_client: None,
            sftp: None,
            monitor: None,
            telemetry: None,
            sftp_path: "/".into(),
            sftp_entries: Vec::new(),
            sftp_users: Vec::new(),
            sftp_status: "正在连接...".into(),
            recorder: None,
            active_record_id: None,
            session_logger: None,
            connecting: true,
            connected: false,
            connect_latency_ms: None,
            broadcast_synced: true,
            broadcast_isolated: false,
            has_unread_output: false,
            has_bell_alert: false,
            _transfer_sub: Some(transfer_sub),
            _action_sub: Some(action_sub),
        }
    }

    fn handle_terminal_action_event(
        &mut self,
        tab_id: Uuid,
        pane_id: Uuid,
        ev: TerminalActionEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            TerminalActionEvent::Focused => {
                if let Some(WorkspaceTab::Terminal(tab)) =
                    self.tabs.iter_mut().find(|t| t.id() == tab_id)
                {
                    if tab.active_pane_id != pane_id {
                        tab.active_pane_id = pane_id;
                    }
                    if let Some(p) = tab.pane_mut(pane_id) {
                        p.has_unread_output = false;
                        p.has_bell_alert = false;
                    }
                }
                self.terminal_context_menu = None;
                cx.notify();
            }
            TerminalActionEvent::NewOutput => {
                let is_active_pane = self.active_section == ActivitySection::Terminals
                    && self.active_tab_id == Some(tab_id)
                    && self.active_pane_id_of(tab_id) == Some(pane_id);
                if !is_active_pane && self.settings.terminal_highlight_tab_on_output {
                    if let Some(WorkspaceTab::Terminal(tab)) =
                        self.tabs.iter_mut().find(|t| t.id() == tab_id)
                    {
                        if let Some(p) = tab.pane_mut(pane_id) {
                            if !p.has_unread_output {
                                p.has_unread_output = true;
                                cx.notify();
                            }
                        }
                    }
                }

                // Follow terminal OSC 7 CWD in SFTP panel automatically
                if self.settings.sftp_follow_cwd {
                    let sync_cwd = self.tabs.iter().find_map(|t| match t {
                        WorkspaceTab::Terminal(tab) if tab.id == tab_id => {
                            let p = tab.pane(pane_id)?;
                            if p.sftp.is_none() {
                                return None;
                            }
                            let cwd = p.view.read(cx).emulator().last_cwd();
                            if cwd.starts_with('/') && cwd != p.sftp_path {
                                Some(cwd)
                            } else {
                                None
                            }
                        }
                        _ => None,
                    });
                    if let Some(cwd) = sync_cwd {
                        self.sftp_navigate(tab_id, cwd, cx);
                    }
                }

                // Credential regex auto-fill rules (with 4s per-rule cooldown)
                if self.vault.autofill_rules.iter().any(|r| r.enabled) {
                    let pane_view = self.tabs.iter().find_map(|t| match t {
                        WorkspaceTab::Terminal(tab) if tab.id == tab_id => {
                            tab.pane(pane_id).map(|p| p.view.clone())
                        }
                        _ => None,
                    });
                    if let Some(view) = pane_view {
                        let tail = view.read(cx).recent_output_text(3);
                        let last_line = tail
                            .lines()
                            .rev()
                            .find(|l| !l.trim().is_empty())
                            .unwrap_or("");
                        if !last_line.is_empty() {
                            let now = std::time::Instant::now();
                            let rules = self.vault.autofill_rules.clone();
                            for rule in rules {
                                if !rule.enabled || rule.secret_value.is_empty() {
                                    continue;
                                }
                                let key = (pane_id, rule.id.clone());
                                if let Some(prev) = self.vault.autofill_cooldowns.get(&key) {
                                    if prev.elapsed() < Duration::from_secs(4) {
                                        continue;
                                    }
                                }
                                if let Ok(re) = regex::Regex::new(&rule.prompt_regex) {
                                    if re.is_match(last_line) {
                                        let mut bytes = rule.secret_value.into_bytes();
                                        if rule.append_enter {
                                            bytes.push(b'\r');
                                        }
                                        view.read(cx).send_bytes(bytes);
                                        self.vault.autofill_cooldowns.insert(key, now);
                                        self.set_status(
                                            format!("凭据自动填充规则「{}」已响应", rule.name),
                                            cx,
                                        );
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            TerminalActionEvent::ActionLinkClicked { kind, value } => {
                match kind {
                    bt_terminal::LinkKind::Url => {
                        let _ = open::that(&value);
                        self.set_status(format!("已打开链接: {value}"), cx);
                    }
                    bt_terminal::LinkKind::Ipv4 | bt_terminal::LinkKind::HostPort => {
                        cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                        self.set_status(format!("已复制地址到剪贴板: {value}"), cx);
                    }
                    bt_terminal::LinkKind::ArchiveFile => {
                        let lower = value.to_ascii_lowercase();
                        let cmd = if lower.ends_with(".zip") {
                            format!("unzip {}", bt_core::shell_quote_posix(&value))
                        } else if lower.ends_with(".gz") && !lower.ends_with(".tar.gz") {
                            format!("gunzip {}", bt_core::shell_quote_posix(&value))
                        } else {
                            format!("tar -xf {}", bt_core::shell_quote_posix(&value))
                        };
                        if let Some(WorkspaceTab::Terminal(tab)) =
                            self.tabs.iter_mut().find(|t| t.id() == tab_id)
                        {
                            tab.cmd_bar_open = true;
                            tab.cmd_multiline_open = false;
                        }
                        self.term_cmd_input
                            .update(cx, |s, cx| s.set_value(cmd, window, cx));
                        self.set_status(
                            format!("已为归档文件 {value} 填充解压命令，回车即可执行"),
                            cx,
                        );
                    }
                }
            }
            TerminalActionEvent::BellRang => {
                let is_active = self.active_tab_id == Some(tab_id);
                if !is_active {
                    if let Some(WorkspaceTab::Terminal(tab)) =
                        self.tabs.iter_mut().find(|t| t.id() == tab_id)
                    {
                        if let Some(p) = tab.pane_mut(pane_id) {
                            p.has_bell_alert = true;
                        }
                    }
                    cx.notify();
                }
            }
            TerminalActionEvent::ToggleSearch => {
                if let Some(WorkspaceTab::Terminal(tab)) =
                    self.tabs.iter_mut().find(|t| t.id() == tab_id)
                {
                    tab.find_open = !tab.find_open;
                    if !tab.find_open {
                        if let Some(p) = tab.active_pane() {
                            p.view.read(cx).emulator().clear_search();
                        }
                    }
                }
                cx.notify();
            }
            TerminalActionEvent::FontZoomDelta(d) => {
                self.adjust_terminal_font(d as f32, cx);
            }
            TerminalActionEvent::FontZoomReset => {
                self.reset_terminal_font_size(cx);
            }
            TerminalActionEvent::BroadcastInput(bytes) => {
                self.broadcast_raw_bytes_from_pane(tab_id, pane_id, bytes, cx);
            }
            TerminalActionEvent::RequestEditBeforePaste(text) => {
                self.open_paste_edit_modal(tab_id, pane_id, text, window, cx);
            }
            TerminalActionEvent::RequestImagePaste(img_bytes) => {
                self.upload_clipboard_image_to_ssh(tab_id, pane_id, img_bytes, cx);
            }
            TerminalActionEvent::RequestContextMenu {
                x,
                y,
                hovered_url,
                has_selection,
            } => {
                self.terminal_context_menu = Some(TerminalContextMenuState {
                    tab_id,
                    pane_id,
                    x,
                    y,
                    hovered_url,
                    has_selection,
                });
                cx.notify();
            }
            TerminalActionEvent::TriggerFired(trig) => {
                match trig.action {
                    bt_core::TriggerAction::SendText { text, append_enter } => {
                        let mut payload = text.into_bytes();
                        if append_enter {
                            payload.push(b'\r');
                        }
                        if let Some(WorkspaceTab::Terminal(tab)) =
                            self.tabs.iter().find(|t| t.id() == tab_id)
                        {
                            if let Some(p) = tab.pane(pane_id) {
                                p.view.read(cx).send_bytes(payload);
                            }
                        }
                        self.set_status(format!("触发器「{}」已发送响应", trig.rule_name), cx);
                    }
                    bt_core::TriggerAction::Notify { title, message } => {
                        self.set_status(format!("[触发器] {title}: {message}"), cx);
                    }
                    bt_core::TriggerAction::OpenUrl { url } => {
                        let _ = open::that(&url);
                        self.set_status(format!("触发器「{}」已打开链接", trig.rule_name), cx);
                    }
                }
            }
        }
    }

    fn broadcast_raw_bytes_from_pane(
        &self,
        source_tab_id: Uuid,
        source_pane_id: Uuid,
        bytes: Vec<u8>,
        cx: &mut Context<Self>,
    ) {
        // Send to all other synced & non-isolated panes in the same tab (or across all tabs if broadcast active)
        for tab in &self.tabs {
            if let WorkspaceTab::Terminal(tt) = tab {
                if !tt.broadcast_active && tt.id != source_tab_id {
                    continue;
                }
                for pane in &tt.panes {
                    if pane.pane_id == source_pane_id {
                        continue;
                    }
                    if pane.broadcast_synced && !pane.broadcast_isolated {
                        pane.view.read(cx).send_bytes(bytes.clone());
                    }
                }
            }
        }
    }

    /// Uploads clipboard image PNG/bytes via SFTP to `~/.cache/oxideterm/clipboard-images/`
    /// and inserts the remote path into the active SSH terminal.
    fn upload_clipboard_image_to_ssh(
        &mut self,
        tab_id: Uuid,
        pane_id: Uuid,
        bytes: Vec<u8>,
        cx: &mut Context<Self>,
    ) {
        const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
        if bytes.len() > MAX_IMAGE_BYTES {
            self.set_status("剪贴板图片超过 20 MiB 上限，无法上传", cx);
            return;
        }
        let (ssh_client, sftp, view) = match self.tabs.iter().find(|t| t.id() == tab_id) {
            Some(WorkspaceTab::Terminal(tab)) => match tab.pane(pane_id) {
                Some(p) => (p.ssh_client.clone(), p.sftp.clone(), p.view.clone()),
                None => return,
            },
            _ => return,
        };
        let Some(sftp) = sftp else {
            self.set_status("当前终端未连接 SFTP，无法粘贴剪贴板图片", cx);
            return;
        };
        self.set_status("正在通过 SFTP 上传剪贴板图片至远端...", cx);
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move {
                    let home = if let Some(ref ssh) = ssh_client {
                        let (out, _, _) = ssh.exec("echo $HOME").await.unwrap_or_default();
                        let h = out.trim();
                        if h.starts_with('/') {
                            h.to_string()
                        } else {
                            "/tmp".to_string()
                        }
                    } else {
                        "/tmp".to_string()
                    };
                    let dir = format!("{}/.cache/oxideterm/clipboard-images", home.trim_end_matches('/'));
                    if let Some(ref ssh) = ssh_client {
                        let _ = ssh.exec(&format!("mkdir -p {}", bt_core::shell_quote_posix(&dir))).await;
                    } else {
                        let _ = sftp.create_dir(&dir).await;
                    }
                    let ts = chrono::Utc::now().format("%Y%m%d_%H%M%S_%3f");
                    let remote_path = format!("{dir}/clip_{ts}.png");
                    sftp.write_file_bytes(&remote_path, &bytes).await?;
                    Ok::<_, bt_core::BtError>(remote_path)
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));

            let _ = this.update(cx, |ws, cx| match res {
                Ok(path) => {
                    let quoted = bt_core::shell_quote_posix(&path);
                    view.read(cx).send_bytes(quoted.into_bytes());
                    ws.set_status(format!("已上传剪贴板图片并填入路径: {path}"), cx);
                }
                Err(e) => ws.set_status(format!("剪贴板图片上传失败: {e}"), cx),
            });
        })
        .detach();
    }

    pub fn close_terminal_pane(&mut self, tab_id: Uuid, pane_id: Uuid, cx: &mut Context<Self>) {
        let should_close_tab = if let Some(WorkspaceTab::Terminal(tab)) =
            self.tabs.iter_mut().find(|t| t.id() == tab_id)
        {
            if tab.panes.len() <= 1 {
                true
            } else {
                if let Some(pos) = tab.panes.iter().position(|p| p.pane_id == pane_id) {
                    let removed = tab.panes.remove(pos);
                    if let Some(rid) = removed.active_record_id {
                        let _ = self
                            .services
                            .db
                            .finish_recording(rid, chrono::Utc::now().timestamp());
                    }
                    // Only disconnect ssh_client if no sibling pane shares the same Arc
                    if let Some(client) = removed.ssh_client {
                        let shared = tab.panes.iter().any(|p| {
                            p.ssh_client
                                .as_ref()
                                .is_some_and(|c| Arc::ptr_eq(c, &client))
                        });
                        if !shared {
                            self.services.tokio.spawn(async move {
                                let _ = client.disconnect().await;
                            });
                        }
                    }
                }
                let prev_tree = std::mem::replace(&mut tab.split_tree, SplitNode::single(pane_id));
                if let Some(new_tree) = prev_tree.remove_pane(pane_id) {
                    tab.split_tree = new_tree;
                    if tab.active_pane_id == pane_id {
                        tab.active_pane_id = tab
                            .panes
                            .first()
                            .map(|p| p.pane_id)
                            .unwrap_or(pane_id);
                    }
                    if tab.zoomed_pane_id == Some(pane_id) {
                        tab.zoomed_pane_id = None;
                    }
                    if tab.panes.len() == 1 {
                        tab.title = tab.panes[0].title.clone();
                    }
                    false
                } else {
                    true
                }
            }
        } else {
            false
        };

        if should_close_tab {
            self.close_tab(tab_id, cx);
        } else {
            cx.notify();
        }
    }

    pub fn detach_pane_to_new_tab(&mut self, tab_id: Uuid, pane_id: Uuid, cx: &mut Context<Self>) {
        let extracted = if let Some(WorkspaceTab::Terminal(tab)) =
            self.tabs.iter_mut().find(|t| t.id() == tab_id)
        {
            if tab.panes.len() <= 1 {
                return;
            }
            let Some(pos) = tab.panes.iter().position(|p| p.pane_id == pane_id) else {
                return;
            };
            let pane = tab.panes.remove(pos);
            let prev_tree = std::mem::replace(&mut tab.split_tree, SplitNode::single(pane_id));
            if let Some(new_tree) = prev_tree.remove_pane(pane_id) {
                tab.split_tree = new_tree;
                if tab.active_pane_id == pane_id {
                    tab.active_pane_id = tab.panes[0].pane_id;
                }
                if tab.zoomed_pane_id == Some(pane_id) {
                    tab.zoomed_pane_id = None;
                }
                Some(pane)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(pane) = extracted {
            let new_tab_id = Uuid::new_v4();
            let title = pane.title.clone();
            let show_cmd = self.settings.terminal_show_command_bar;
            self.tabs.push(WorkspaceTab::Terminal(TerminalTab::single(
                new_tab_id, pane, show_cmd,
            )));
            self.active_tab_id = Some(new_tab_id);
            self.set_status(format!("已将「{title}」拆出至新标签页"), cx);
        }
    }

    pub fn toggle_zoom_active_pane(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
        if let Some(WorkspaceTab::Terminal(tab)) =
            self.tabs.iter_mut().find(|t| t.id() == tab_id)
        {
            if tab.panes.len() <= 1 {
                tab.zoomed_pane_id = None;
            } else if tab.zoomed_pane_id.is_some() {
                tab.zoomed_pane_id = None;
            } else {
                tab.zoomed_pane_id = Some(tab.active_pane_id);
            }
            cx.notify();
        }
    }

    /// OxideTerm "Batch Tile Open Terminals": merges 2..=16 open terminal tabs into one balanced grid tab.
    pub fn batch_tile_open_terminals(&mut self, cx: &mut Context<Self>) {
        let mut all_panes: Vec<TerminalPane> = Vec::new();
        let mut kept_tabs: Vec<WorkspaceTab> = Vec::new();
        for tab in std::mem::take(&mut self.tabs) {
            match tab {
                WorkspaceTab::Terminal(mut tt) => {
                    if all_panes.len() + tt.panes.len() <= MAX_PANES_PER_TAB {
                        all_panes.append(&mut tt.panes);
                    } else {
                        kept_tabs.push(WorkspaceTab::Terminal(tt));
                    }
                }
                other => kept_tabs.push(other),
            }
        }
        if all_panes.is_empty() {
            self.tabs = kept_tabs;
            return;
        }
        let ids: Vec<Uuid> = all_panes.iter().map(|p| p.pane_id).collect();
        let count = all_panes.len();
        let first_id = ids[0];
        let tab_id = Uuid::new_v4();
        let split_tree = SplitNode::from_balanced_grid(&ids)
            .unwrap_or_else(|| SplitNode::single(first_id));
        let tiled = TerminalTab {
            id: tab_id,
            title: format!("平铺工作区 ({count})").into(),
            split_tree,
            panes: all_panes,
            active_pane_id: first_id,
            zoomed_pane_id: None,
            find_open: false,
            cmd_bar_open: self.settings.terminal_show_command_bar,
            cmd_multiline_open: false,
            cmd_send_line_by_line: false,
            cmd_send_interval_ms: 100,
            cmd_target_mode: CmdTargetMode::SyncGroup,
            broadcast_active: false,
            sync_popover_open: false,
        };
        kept_tabs.push(WorkspaceTab::Terminal(tiled));
        self.tabs = kept_tabs;
        self.active_tab_id = Some(tab_id);
        self.active_section = ActivitySection::Terminals;
        self.hide_inactive_webviews(cx);
        self.set_status(format!("已将 {count} 个终端平铺至同一标签页"), cx);
    }

    pub fn toggle_tab_broadcast(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
        let new_state = if let Some(WorkspaceTab::Terminal(tab)) =
            self.tabs.iter_mut().find(|t| t.id() == tab_id)
        {
            tab.broadcast_active = !tab.broadcast_active;
            let active = tab.broadcast_active;
            for p in &tab.panes {
                let enabled = active && p.broadcast_synced && !p.broadcast_isolated;
                p.view
                    .update(cx, |v, cx| v.set_broadcast_enabled(enabled, cx));
            }
            Some(active)
        } else {
            None
        };
        if let Some(active) = new_state {
            self.set_status(
                if active {
                    "已开启交互广播同步（键盘输入将同步发送到所有已勾选窗格）"
                } else {
                    "已暂停交互广播同步"
                },
                cx,
            );
        }
    }

    pub fn effective_session_log_dir(&self) -> std::path::PathBuf {
        let cfg = self.settings.terminal_session_log_dir.trim();
        if !cfg.is_empty() {
            std::path::PathBuf::from(cfg)
        } else {
            self.services.logs_dir.clone()
        }
    }

    pub fn toggle_active_pane_session_log(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
        let log_dir = self.effective_session_log_dir();
        let strip_ansi = self.settings.terminal_session_log_strip_ansi;
        let msg = if let Some(WorkspaceTab::Terminal(tab)) =
            self.tabs.iter_mut().find(|t| t.id() == tab_id)
        {
            if let Some(p) = tab.active_pane_mut() {
                if p.session_logger.is_some() {
                    p.session_logger = None;
                    p.view.read(cx).emulator().set_logger(None);
                    Some("已停止当前终端纯文本会话日志".to_string())
                } else {
                    match SessionLogger::start(&log_dir, &p.title, strip_ansi) {
                        Ok(logger) => {
                            let path_str = logger.path().to_string_lossy().into_owned();
                            let logger = Arc::new(logger);
                            p.view.read(cx).emulator().set_logger(Some(logger.clone()));
                            p.session_logger = Some(logger);
                            Some(format!("已开启会话日志: {path_str}"))
                        }
                        Err(e) => Some(format!("开启会话日志失败: {e}")),
                    }
                }
            } else {
                None
            }
        } else {
            None
        };
        if let Some(m) = msg {
            self.set_status(m, cx);
        }
    }

    // -------------------------------------------------------------------------
    // Paste Protection / Edit Before Paste Modal & Parameterized Quick Commands
    // -------------------------------------------------------------------------

    pub fn open_paste_edit_modal(
        &mut self,
        tab_id: Uuid,
        pane_id: Uuid,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.paste_edit_textarea
            .update(cx, |s, cx| s.set_value(text, window, cx));
        self.paste_edit_modal = Some(PasteEditModalState {
            tab_id,
            pane_id,
            line_by_line: false,
        });
        cx.notify();
    }

    pub fn confirm_paste_edit_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.paste_edit_modal.take() else {
            return;
        };
        let text = self.paste_edit_textarea.read(cx).value().to_string();
        if text.is_empty() {
            cx.notify();
            return;
        }
        let view = self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == modal.tab_id => {
                tt.pane(modal.pane_id).map(|p| p.view.clone())
            }
            _ => None,
        });
        let Some(view) = view else {
            cx.notify();
            return;
        };

        if modal.line_by_line {
            let lines: Vec<String> = text.lines().map(ToOwned::to_owned).collect();
            let ends_nl = text.ends_with('\n');
            let total = lines.len();
            let view_clone = view.clone();
            cx.spawn(async move |_this, cx| {
                for (i, line) in lines.into_iter().enumerate() {
                    let is_last = i + 1 == total;
                    let mut bytes = line.into_bytes();
                    if !is_last || ends_nl {
                        bytes.push(b'\r');
                    }
                    view_clone.update(cx, |v, _| v.send_bytes(bytes));
                    if !is_last {
                        cx.background_executor()
                            .timer(Duration::from_millis(100))
                            .await;
                    }
                }
            })
            .detach();
            self.set_status(format!("已开始逐行发送 {total} 行命令 (100ms 间隔)"), cx);
        } else {
            view.read(cx).send_paste_text(&text);
            view.update(cx, |v, cx| v.focus(window, cx));
            cx.notify();
        }
    }

    pub fn trigger_quick_command(
        &mut self,
        tab_id: Uuid,
        shell: &CommonShell,
        broadcast: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let params = extract_quick_cmd_params(&shell.content);
        if !params.is_empty() {
            let inputs: Vec<_> = params
                .iter()
                .map(|name| {
                    let ph = format!("输入参数 {name}...");
                    cx.new(|cx| InputState::new(window, cx).placeholder(ph))
                })
                .collect();
            self.quick_cmd_param_modal = Some(QuickCmdParamModalState {
                tab_id,
                shell_id: shell.shell_id,
                title: shell.title.clone(),
                template: shell.content.clone(),
                params,
                broadcast,
                inputs,
            });
            cx.notify();
            return;
        }
        if broadcast {
            self.dispatch_command_with_risk_guard(
                shell.content.clone(),
                crate::features::DangerDispatchTarget::TerminalBroadcastAll,
                format!("快捷命令广播「{}」", shell.title),
                window,
                cx,
            );
        } else {
            self.dispatch_command_with_risk_guard(
                shell.content.clone(),
                crate::features::DangerDispatchTarget::TerminalSingle { tab_id },
                format!("快捷命令「{}」", shell.title),
                window,
                cx,
            );
        }
    }

    pub fn dispatch_multiline_cmd(
        &mut self,
        tab_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let multiline_open = match self.tabs.iter().find(|t| t.id() == tab_id) {
            Some(WorkspaceTab::Terminal(t)) => t.cmd_multiline_open,
            _ => return,
        };
        let raw = if multiline_open {
            self.term_cmd_multiline.read(cx).value().to_string()
        } else {
            self.term_cmd_input.read(cx).value().to_string()
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        self.dispatch_command_with_risk_guard(
            trimmed.to_string(),
            crate::features::DangerDispatchTarget::TerminalTabMultiline { tab_id },
            "终端命令发送栏",
            window,
            cx,
        );
    }

    pub fn dispatch_multiline_cmd_unchecked(
        &mut self,
        tab_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (multiline_open, line_by_line, interval_ms, target_mode) =
            match self.tabs.iter().find(|t| t.id() == tab_id) {
                Some(WorkspaceTab::Terminal(t)) => (
                    t.cmd_multiline_open,
                    t.cmd_send_line_by_line,
                    t.cmd_send_interval_ms,
                    t.cmd_target_mode,
                ),
                _ => return,
            };

        let raw = if multiline_open {
            self.term_cmd_multiline.read(cx).value().to_string()
        } else {
            self.term_cmd_input.read(cx).value().to_string()
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }

        let target_views: Vec<gpui_kit::Entity<TerminalView>> = match target_mode {
            CmdTargetMode::CurrentPane => self
                .tabs
                .iter()
                .find_map(|t| match t {
                    WorkspaceTab::Terminal(tt) if tt.id == tab_id => {
                        tt.active_pane().map(|p| vec![p.view.clone()])
                    }
                    _ => None,
                })
                .unwrap_or_default(),
            CmdTargetMode::SyncGroup => self
                .tabs
                .iter()
                .find_map(|t| match t {
                    WorkspaceTab::Terminal(tt) if tt.id == tab_id => Some(
                        tt.panes
                            .iter()
                            .filter(|p| p.broadcast_synced && !p.broadcast_isolated)
                            .map(|p| p.view.clone())
                            .collect(),
                    ),
                    _ => None,
                })
                .unwrap_or_default(),
            CmdTargetMode::AllTerminals => self
                .tabs
                .iter()
                .filter_map(|t| match t {
                    WorkspaceTab::Terminal(tt) => Some(tt.panes.iter().map(|p| p.view.clone())),
                    _ => None,
                })
                .flatten()
                .collect(),
        };

        if target_views.is_empty() {
            return;
        }
        let target_count = target_views.len();

        if multiline_open && line_by_line {
            let lines: Vec<String> = trimmed.lines().map(ToOwned::to_owned).collect();
            let delay = interval_ms.clamp(20, 5000);
            cx.spawn(async move |_this, cx| {
                for line in lines {
                    let payload = format!("{line}\r").into_bytes();
                    for v in &target_views {
                        let _ = v.update(cx, |tv, _| tv.send_bytes(payload.clone()));
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(delay))
                        .await;
                }
            })
            .detach();
            self.set_status(
                format!("已向 {target_count} 个终端窗格按行发送命令 ({delay}ms 间隔)"),
                cx,
            );
        } else {
            let payload = format!("{trimmed}\r").into_bytes();
            for v in &target_views {
                v.read(cx).send_bytes(payload.clone());
            }
            if target_count > 1 {
                self.set_status(format!("已向 {target_count} 个终端窗格发送命令"), cx);
            }
        }

        if multiline_open {
            self.term_cmd_multiline
                .update(cx, |s, cx| s.set_value("", window, cx));
        } else {
            self.term_cmd_input
                .update(cx, |s, cx| s.set_value("", window, cx));
        }

        if let Some(WorkspaceTab::Terminal(tt)) = self.tabs.iter().find(|t| t.id() == tab_id) {
            if let Some(p) = tt.active_pane() {
                let v = p.view.clone();
                v.update(cx, |tv, cx| tv.focus(window, cx));
            }
        }
        cx.notify();
    }

    // -------------------------------------------------------------------------
    // OxideTerm Multi-Pane Terminal Stage Rendering
    // -------------------------------------------------------------------------

    pub fn render_oxide_terminal_stage(
        &mut self,
        tab_id: Uuid,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let Some(WorkspaceTab::Terminal(t)) = self.tabs.iter().find(|t| t.id() == tab_id) else {
            return div().size_full().into_any_element();
        };
        let Some(active_pane) = t.active_pane() else {
            return div().size_full().into_any_element();
        };

        let pane_count = t.panes.len();
        let active_pane_id = t.active_pane_id;
        let zoomed_pane_id = t.zoomed_pane_id;
        let split_tree = t.split_tree.clone();
        let find_open = t.find_open;
        let cmd_bar_open = t.cmd_bar_open;
        let cmd_multiline_open = t.cmd_multiline_open;
        let cmd_line_by_line = t.cmd_send_line_by_line;
        let cmd_target_mode = t.cmd_target_mode;
        let broadcast_active = t.broadcast_active;
        let sync_popover_open = t.sync_popover_open;

        let active_view = active_pane.view.clone();
        let active_title = active_pane.title.clone();
        let active_host_label = active_pane.host_label.to_string();
        let connecting = active_pane.connecting;
        let connected = active_pane.connected;
        let rtt_ms = active_pane.connect_latency_ms;
        let recording = active_pane.recorder.is_some();
        let logging = active_pane.session_logger.is_some();
        let telemetry = active_pane.telemetry.clone();
        let sftp_path = active_pane.sftp_path.clone();

        let (emu, resolved_font, font_px) = {
            let v = active_view.read(cx);
            (v.emulator(), v.resolved_font_family(), v.font_size())
        };
        let grid_sz = emu.grid_size();
        let osc_cwd = emu.last_cwd();
        let display_cwd = if !osc_cwd.is_empty() {
            osc_cwd.clone()
        } else {
            sftp_path
        };
        let display_offset = emu.snapshot().display_offset;
        let (match_cur, match_total) = emu.search_status();
        let cmd_block_count = emu.command_blocks().len();

        let open_term_tabs = self
            .tabs
            .iter()
            .filter(|tab| matches!(tab, WorkspaceTab::Terminal(_)))
            .count();

        let header = self.render_oxide_terminal_header(
            tab_id,
            active_pane_id,
            &active_title,
            &active_host_label,
            &osc_cwd,
            connecting,
            connected,
            rtt_ms,
            grid_sz.cols,
            grid_sz.rows,
            display_offset,
            &resolved_font,
            font_px,
            recording,
            logging,
            find_open,
            pane_count,
            zoomed_pane_id.is_some(),
            broadcast_active,
            telemetry.as_ref(),
            cx,
        );

        let stage_body = if let Some(zoomed_id) = zoomed_pane_id {
            self.render_single_pane_box(tab_id, zoomed_id, active_pane_id, true, true, cx)
        } else {
            self.render_split_node(tab_id, &split_tree, active_pane_id, pane_count > 1, cx)
        };

        let show_quick_bar = self.settings.terminal_show_quick_bar;

        v_flex()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(header)
            .when(find_open, |el| {
                el.child(self.render_oxide_find_bar(tab_id, match_cur, match_total, cx))
            })
            .child(div().flex_1().w_full().min_h(px(0.0)).overflow_hidden().child(stage_body))
            .when(sync_popover_open, |el| {
                el.child(self.render_sync_group_bar(tab_id, cx))
            })
            .when(show_quick_bar, |el| {
                el.child(self.render_horizontal_quick_bar(tab_id, cx))
            })
            .child(self.render_oxide_bottom_tool_strip(
                tab_id,
                active_pane_id,
                &display_cwd,
                cmd_bar_open,
                broadcast_active,
                sync_popover_open,
                logging,
                recording,
                cmd_block_count,
                open_term_tabs,
                cx,
            ))
            .when(cmd_bar_open, |el| {
                el.child(self.render_oxide_command_sender(
                    tab_id,
                    cmd_multiline_open,
                    cmd_line_by_line,
                    cmd_target_mode,
                    cx,
                ))
            })
            .into_any_element()
    }

    fn render_split_node(
        &self,
        tab_id: Uuid,
        node: &SplitNode,
        active_pane_id: Uuid,
        show_pane_chrome: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        match node {
            SplitNode::Leaf(pane_id) => {
                self.render_single_pane_box(tab_id, *pane_id, active_pane_id, show_pane_chrome, false, cx)
            }
            SplitNode::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let first_el =
                    self.render_split_node(tab_id, first, active_pane_id, show_pane_chrome, cx);
                let second_el =
                    self.render_split_node(tab_id, second, active_pane_id, show_pane_chrome, cx);
                let r1 = ratio.clamp(0.15, 0.85);
                let r2 = (1.0 - r1).max(0.15);
                match axis {
                    SplitAxis::Horizontal => h_flex()
                        .size_full()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(r1))
                                .min_w(px(80.0))
                                .overflow_hidden()
                                .child(first_el),
                        )
                        .child(div().w(px(1.0)).h_full().bg(theme.border))
                        .child(
                            div()
                                .h_full()
                                .w(relative(r2))
                                .min_w(px(80.0))
                                .overflow_hidden()
                                .child(second_el),
                        )
                        .into_any_element(),
                    SplitAxis::Vertical => v_flex()
                        .size_full()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .overflow_hidden()
                        .child(
                            div()
                                .w_full()
                                .h(relative(r1))
                                .min_h(px(60.0))
                                .overflow_hidden()
                                .child(first_el),
                        )
                        .child(div().h(px(1.0)).w_full().bg(theme.border))
                        .child(
                            div()
                                .w_full()
                                .h(relative(r2))
                                .min_h(px(60.0))
                                .overflow_hidden()
                                .child(second_el),
                        )
                        .into_any_element(),
                }
            }
        }
    }

    fn render_single_pane_box(
        &self,
        tab_id: Uuid,
        pane_id: Uuid,
        active_pane_id: Uuid,
        show_chrome: bool,
        is_zoomed: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let Some(WorkspaceTab::Terminal(tab)) = self.tabs.iter().find(|t| t.id() == tab_id) else {
            return div().size_full().into_any_element();
        };
        let Some(pane) = tab.pane(pane_id) else {
            return div().size_full().into_any_element();
        };

        let is_active = pane_id == active_pane_id;
        let view = pane.view.clone();
        let title = pane.title.clone();
        let connected = pane.connected;
        let connecting = pane.connecting;
        let synced = tab.broadcast_active && pane.broadcast_synced && !pane.broadcast_isolated;
        let isolated = pane.broadcast_isolated;

        let mut container = v_flex()
            .id(format!("term-pane-{pane_id}"))
            .size_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.focus_terminal_pane(tab_id, pane_id, window, cx);
                }),
            );

        if show_chrome {
            let dot_color = if connecting {
                theme.warning
            } else if connected {
                theme.success
            } else {
                theme.danger
            };

            container = container.child(
                h_flex()
                    .h(px(24.0))
                    .w_full()
                    .px_2()
                    .gap_1p5()
                    .bg(if is_active {
                        theme.secondary
                    } else {
                        theme.sidebar
                    })
                    .border_b_1()
                    .border_color(if is_active {
                        theme.primary
                    } else {
                        theme.border
                    })
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap_1p5()
                            .items_center()
                            .child(div().size(px(6.0)).rounded_full().bg(dot_color))
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(if is_active {
                                        theme.foreground
                                    } else {
                                        theme.muted_foreground
                                    })
                                    .truncate()
                                    .child(title),
                            )
                            .when(synced, |el| {
                                el.child(
                                    div()
                                        .px_1()
                                        .rounded(px(3.0))
                                        .bg(theme.primary.opacity(0.18))
                                        .text_xs()
                                        .text_color(theme.primary)
                                        .child("广播中"),
                                )
                            })
                            .when(isolated, |el| {
                                el.child(
                                    div()
                                        .px_1()
                                        .rounded(px(3.0))
                                        .bg(theme.warning.opacity(0.18))
                                        .text_xs()
                                        .text_color(theme.warning)
                                        .child("已隔离"),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_0p5()
                            .items_center()
                            .child(
                                Button::new(format!("pane-zoom-{pane_id}"))
                                    .ghost()
                                    .xsmall()
                                    .icon(if is_zoomed {
                                        IconName::Minimize2
                                    } else {
                                        IconName::Maximize2
                                    })
                                    .tooltip(if is_zoomed { "还原分屏" } else { "放大此窗格" })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(WorkspaceTab::Terminal(tt)) =
                                            this.tabs.iter_mut().find(|t| t.id() == tab_id)
                                        {
                                            tt.active_pane_id = pane_id;
                                            tt.zoomed_pane_id = if tt.zoomed_pane_id == Some(pane_id) {
                                                None
                                            } else {
                                                Some(pane_id)
                                            };
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(format!("pane-detach-{pane_id}"))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::ExternalLink)
                                    .tooltip("移至新标签页")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.detach_pane_to_new_tab(tab_id, pane_id, cx);
                                    })),
                            )
                            .child(
                                Button::new(format!("pane-close-{pane_id}"))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::X)
                                    .tooltip("关闭此窗格")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.close_terminal_pane(tab_id, pane_id, cx);
                                    })),
                            ),
                    ),
            );
        }

        container
            .child(div().flex_1().w_full().min_h(px(0.0)).overflow_hidden().child(view))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_oxide_terminal_header(
        &self,
        tab_id: Uuid,
        pane_id: Uuid,
        title: &SharedString,
        host_label: &str,
        osc_cwd: &str,
        connecting: bool,
        connected: bool,
        rtt_ms: Option<u64>,
        cols: usize,
        rows: usize,
        display_offset: usize,
        resolved_font: &SharedString,
        font_px: f32,
        recording: bool,
        logging: bool,
        find_open: bool,
        pane_count: usize,
        is_zoomed: bool,
        broadcast_active: bool,
        telemetry: Option<&bt_core::HostTelemetry>,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();

        let (state_label, state_fg, state_bg) = if connecting {
            ("连接中", theme.warning, theme.warning.opacity(0.15))
        } else if connected {
            ("在线", theme.success, theme.success.opacity(0.15))
        } else {
            ("已断开", theme.danger, theme.danger.opacity(0.15))
        };

        let display_host = if self.hide_ip {
            match host_label.split_once('@') {
                Some((u, rest)) => {
                    let port = rest.rsplit_once(':').map(|(_, p)| p).unwrap_or("22");
                    format!("{u}@••••••••:{port}")
                }
                None => "••••••••".to_string(),
            }
        } else {
            host_label.to_string()
        };

        h_flex()
            .w_full()
            .h(px(34.0))
            .px_2p5()
            .bg(theme.sidebar)
            .border_b_1()
            .border_color(theme.border)
            .justify_between()
            .items_center()
            .gap_2()
            .overflow_hidden()
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap_2()
                    .items_center()
                    .overflow_hidden()
                    .child(
                        Button::new(format!("term-toggle-ssh-list-{tab_id}"))
                            .ghost()
                            .xsmall()
                            .icon(if self.ssh_sidebar_open {
                                IconName::PanelLeftClose
                            } else {
                                IconName::PanelLeftOpen
                            })
                            .tooltip("折叠/展开主机列表 (Ctrl+Shift+B)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ssh_sidebar_open = !this.ssh_sidebar_open;
                                cx.notify();
                            })),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .gap_1()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.0))
                            .bg(state_bg)
                            .items_center()
                            .child(div().size(px(6.0)).rounded_full().bg(state_fg))
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(state_fg)
                                    .child(match rtt_ms {
                                        Some(ms) if connected => format!("{state_label} {ms}ms"),
                                        _ => state_label.to_string(),
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(title.clone()),
                    )
                    .child(
                        div()
                            .font_family(mono.clone())
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(display_host),
                    )
                    .when(!osc_cwd.is_empty(), |el| {
                        let cwd_owned = osc_cwd.to_string();
                        el.child(
                            div()
                                .id(format!("term-cwd-pill-{tab_id}-{pane_id}"))
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(3.0))
                                .bg(theme.background)
                                .font_family(mono.clone())
                                .text_xs()
                                .text_color(theme.info)
                                .truncate()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.right_tool = RightToolSection::Sftp;
                                    this.right_drawer_open = true;
                                    this.sftp_navigate(tab_id, cwd_owned.clone(), cx);
                                    cx.notify();
                                }))
                                .child(osc_cwd.to_string()),
                        )
                    })
                    .when(pane_count > 1, |el| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(3.0))
                                .bg(theme.secondary)
                                .text_xs()
                                .text_color(theme.foreground)
                                .child(format!("{pane_count} 分屏")),
                        )
                    })
                    .when(broadcast_active, |el| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(3.0))
                                .bg(theme.primary.opacity(0.18))
                                .text_xs()
                                .font_semibold()
                                .text_color(theme.primary)
                                .child("● 广播同步"),
                        )
                    })
                    .when_some(telemetry, |el, tel| {
                        el.child(
                            h_flex()
                                .id(format!("term-tel-pill-{tab_id}"))
                                .flex_shrink_0()
                                .gap_2()
                                .px_2()
                                .py_0p5()
                                .rounded(px(4.0))
                                .bg(theme.background)
                                .border_1()
                                .border_color(theme.border)
                                .font_family(mono.clone())
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.right_tool = RightToolSection::Monitor;
                                    this.right_drawer_open = true;
                                    this.sample_terminal_telemetry(tab_id, cx);
                                    cx.notify();
                                }))
                                .child(format!("CPU {:.0}%", tel.cpu_percent))
                                .child(format!("RAM {:.0}%", tel.mem_percent))
                                .child(format!("Load {:.2}", tel.load_one)),
                        )
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_family(mono)
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("{cols}×{rows} · {resolved_font}")),
                    )
                    .when(display_offset > 0, |el| {
                        el.child(
                            Button::new(format!("term-scroll-bot-{tab_id}"))
                                .primary()
                                .xsmall()
                                .icon(IconName::ArrowDown)
                                .label(format!("回滚 -{display_offset}"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Some(WorkspaceTab::Terminal(tab)) =
                                        this.tabs.iter().find(|t| t.id() == tab_id)
                                    {
                                        if let Some(p) = tab.pane(pane_id) {
                                            p.view.read(cx).emulator().scroll_to_bottom();
                                            let v = p.view.clone();
                                            v.update(cx, |view, cx| {
                                                view.focus(window, cx);
                                                cx.notify();
                                            });
                                        }
                                    }
                                })),
                        )
                    }),
            )
            // Right quick controls
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .items_center()
                    .child(
                        Button::new(format!("term-split-h-{tab_id}"))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Columns2)
                            .tooltip("向右分屏 (复用连接)")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.split_active_terminal_pane(
                                    tab_id,
                                    SplitAxis::Horizontal,
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new(format!("term-split-v-{tab_id}"))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Rows2)
                            .tooltip("向下分屏 (复用连接)")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.split_active_terminal_pane(
                                    tab_id,
                                    SplitAxis::Vertical,
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .when(pane_count > 1, |el| {
                        el.child(
                            Button::new(format!("term-zoom-btn-{tab_id}"))
                                .xsmall()
                                .when(is_zoomed, |b| b.primary())
                                .when(!is_zoomed, |b| b.ghost())
                                .icon(if is_zoomed {
                                    IconName::Minimize2
                                } else {
                                    IconName::Maximize2
                                })
                                .tooltip("放大 / 还原当前窗格 (Ctrl+Shift+M)")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_zoom_active_pane(tab_id, cx);
                                })),
                        )
                    })
                    .child(
                        Button::new(format!("term-to-ide-{tab_id}"))
                            .outline()
                            .xsmall()
                            .icon(IconName::Code)
                            .label("IDE")
                            .tooltip("转换为 Mini IDE (沿用当前目录与 SSH 会话)")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.convert_terminal_to_mini_ide(tab_id, window, cx);
                            })),
                    )
                    .child(
                        Button::new(format!("term-find-btn-{tab_id}"))
                            .xsmall()
                            .when(find_open, |b| b.primary())
                            .when(!find_open, |b| b.ghost())
                            .icon(IconName::Search)
                            .tooltip("搜索终端历史 (Ctrl+Shift+F)")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(WorkspaceTab::Terminal(tab)) =
                                    this.tabs.iter_mut().find(|t| t.id() == tab_id)
                                {
                                    tab.find_open = !tab.find_open;
                                    if !tab.find_open {
                                        if let Some(p) = tab.active_pane() {
                                            p.view.read(cx).emulator().clear_search();
                                            p.view.update(cx, |_, cx| cx.notify());
                                        }
                                    }
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(format!("term-clear-{tab_id}"))
                            .ghost()
                            .xsmall()
                            .label("清屏")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(WorkspaceTab::Terminal(tab)) =
                                    this.tabs.iter().find(|t| t.id() == tab_id)
                                {
                                    if let Some(p) = tab.pane(pane_id) {
                                        p.view.read(cx).emulator().clear_screen();
                                        let v = p.view.clone();
                                        v.update(cx, |view, cx| {
                                            view.focus(window, cx);
                                            cx.notify();
                                        });
                                    }
                                }
                            })),
                    )
                    .child(
                        Button::new(format!("term-reconn-{tab_id}"))
                            .outline()
                            .xsmall()
                            .icon(IconName::RefreshCw)
                            .label("重连")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.reconnect_terminal_tab(tab_id, cx);
                            })),
                    )
                    .child(
                        Button::new(format!("term-font-rst-{tab_id}"))
                            .ghost()
                            .xsmall()
                            .label(format!("{font_px:.0}px"))
                            .tooltip("重置 14px 字号 (Ctrl+0)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reset_terminal_font_size(cx);
                            })),
                    )
                    .when(logging || recording, |el| {
                        el.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(3.0))
                                .bg(theme.danger.opacity(0.18))
                                .text_xs()
                                .text_color(theme.danger)
                                .child(if recording { "● REC" } else { "● LOG" }),
                        )
                    })
                    .child(
                        Button::new(format!("term-sftp-btn-{tab_id}"))
                            .outline()
                            .xsmall()
                            .icon(IconName::FolderOpen)
                            .label("SFTP")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.right_drawer_open && this.right_tool == RightToolSection::Sftp
                                {
                                    this.right_drawer_open = false;
                                } else {
                                    this.right_tool = RightToolSection::Sftp;
                                    this.right_drawer_open = true;
                                }
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_oxide_find_bar(
        &self,
        tab_id: Uuid,
        match_cur: usize,
        match_total: usize,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        h_flex()
            .w_full()
            .h(px(34.0))
            .px_2p5()
            .gap_1p5()
            .bg(theme.sidebar)
            .border_b_1()
            .border_color(theme.border)
            .items_center()
            .child(
                div()
                    .w(px(260.0))
                    .child(Input::new(&self.term_find_input).cleanable(true)),
            )
            .child(
                Button::new(format!("term-find-prev-{tab_id}"))
                    .outline()
                    .xsmall()
                    .icon(IconName::ChevronUp)
                    .label("上一个")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.terminal_search_step(tab_id, true, cx);
                    })),
            )
            .child(
                Button::new(format!("term-find-next-{tab_id}"))
                    .primary()
                    .xsmall()
                    .icon(IconName::ChevronDown)
                    .label("下一个")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.terminal_search_step(tab_id, false, cx);
                    })),
            )
            .child(
                div()
                    .px_2()
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(format!("{match_cur}/{match_total}")),
            )
            .child(
                Button::new(format!("term-find-close-{tab_id}"))
                    .ghost()
                    .xsmall()
                    .icon(IconName::X)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(WorkspaceTab::Terminal(tab)) =
                            this.tabs.iter_mut().find(|t| t.id() == tab_id)
                        {
                            tab.find_open = false;
                            if let Some(p) = tab.active_pane() {
                                p.view.read(cx).emulator().clear_search();
                                let v = p.view.clone();
                                v.update(cx, |view, cx| {
                                    view.focus(window, cx);
                                    cx.notify();
                                });
                            }
                        }
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// Upper quiet tool strip matching OxideTerm's `SSHTERMINAL.png` bottom chrome (`28px`).
    #[allow(clippy::too_many_arguments)]
    fn render_oxide_bottom_tool_strip(
        &self,
        tab_id: Uuid,
        pane_id: Uuid,
        cwd: &str,
        cmd_bar_open: bool,
        broadcast_active: bool,
        sync_popover_open: bool,
        logging: bool,
        recording: bool,
        cmd_block_count: usize,
        open_term_tabs: usize,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let cwd_display = if cwd.is_empty() { "/".to_string() } else { cwd.to_string() };
        let cwd_for_sftp = cwd_display.clone();

        h_flex()
            .w_full()
            .h(px(28.0))
            .px_2()
            .gap_1p5()
            .bg(theme.sidebar)
            .border_t_1()
            .border_color(theme.border)
            .items_center()
            .justify_between()
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .min_w(px(0.0))
                    .child(
                        Button::new(format!("tb-cmdbar-{tab_id}"))
                            .ghost()
                            .xsmall()
                            .icon(if cmd_bar_open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronUp
                            })
                            .tooltip("展开/收起底部命令发送器")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(WorkspaceTab::Terminal(tt)) =
                                    this.tabs.iter_mut().find(|t| t.id() == tab_id)
                                {
                                    tt.cmd_bar_open = !tt.cmd_bar_open;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        h_flex()
                            .id(format!("tb-cwd-chip-{tab_id}"))
                            .gap_1()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.list_hover))
                            .items_center()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.right_tool = RightToolSection::Sftp;
                                this.right_drawer_open = true;
                                this.sftp_navigate(tab_id, cwd_for_sftp.clone(), cx);
                            }))
                            .child(div().text_color(theme.muted_foreground).child(IconName::Folder))
                            .child(
                                div()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .max_w(px(260.0))
                                    .truncate()
                                    .child(cwd_display),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_0p5()
                    .items_center()
                    .when(cmd_block_count > 0, |el| {
                        el.child(
                            Button::new(format!("tb-prev-cmd-{tab_id}"))
                                .ghost()
                                .xsmall()
                                .icon(IconName::ChevronUp)
                                .tooltip("跳转到上一条命令 (Ctrl+Shift+↑)")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(WorkspaceTab::Terminal(tt)) =
                                        this.tabs.iter().find(|t| t.id() == tab_id)
                                    {
                                        if let Some(p) = tt.pane(pane_id) {
                                            p.view.read(cx).emulator().navigate_command(true);
                                            p.view.update(cx, |_, cx| cx.notify());
                                        }
                                    }
                                })),
                        )
                        .child(
                            Button::new(format!("tb-next-cmd-{tab_id}"))
                                .ghost()
                                .xsmall()
                                .icon(IconName::ChevronDown)
                                .tooltip("跳转到下一条命令 (Ctrl+Shift+↓)")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(WorkspaceTab::Terminal(tt)) =
                                        this.tabs.iter().find(|t| t.id() == tab_id)
                                    {
                                        if let Some(p) = tt.pane(pane_id) {
                                            p.view.read(cx).emulator().navigate_command(false);
                                            p.view.update(cx, |_, cx| cx.notify());
                                        }
                                    }
                                })),
                        )
                        .child(
                            Button::new(format!("tb-fold-cmd-{tab_id}"))
                                .ghost()
                                .xsmall()
                                .icon(IconName::ListFilter)
                                .tooltip("折叠/展开最近命令输出")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(WorkspaceTab::Terminal(tt)) =
                                        this.tabs.iter().find(|t| t.id() == tab_id)
                                    {
                                        if let Some(p) = tt.pane(pane_id) {
                                            p.view
                                                .read(cx)
                                                .emulator()
                                                .toggle_fold_latest_command();
                                            p.view.update(cx, |_, cx| cx.notify());
                                        }
                                    }
                                })),
                        )
                    })
                    .when(open_term_tabs >= 2, |el| {
                        el.child(
                            Button::new(format!("tb-tile-{tab_id}"))
                                .ghost()
                                .xsmall()
                                .icon(IconName::LayoutGrid)
                                .tooltip("批量平铺已打开终端")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.batch_tile_open_terminals(cx);
                                })),
                        )
                    })
                    .child(
                        Button::new(format!("tb-sync-grp-{tab_id}"))
                            .xsmall()
                            .when(broadcast_active || sync_popover_open, |b| b.primary())
                            .when(!(broadcast_active || sync_popover_open), |b| b.ghost())
                            .icon(IconName::Radio)
                            .tooltip("交互广播同步目标与临时隔离")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(WorkspaceTab::Terminal(tt)) =
                                    this.tabs.iter_mut().find(|t| t.id() == tab_id)
                                {
                                    tt.sync_popover_open = !tt.sync_popover_open;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(format!("tb-qbar-{tab_id}"))
                            .xsmall()
                            .when(self.settings.terminal_show_quick_bar, |b| b.primary())
                            .when(!self.settings.terminal_show_quick_bar, |b| b.ghost())
                            .icon(IconName::Zap)
                            .tooltip("显示/隐藏横向快捷命令条")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.terminal_show_quick_bar =
                                    !this.settings.terminal_show_quick_bar;
                                let _ = this.services.db.save_settings(&this.settings);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(format!("tb-hl-{tab_id}"))
                            .xsmall()
                            .when(self.settings.terminal_semantic_highlight, |b| b.primary())
                            .when(!self.settings.terminal_semantic_highlight, |b| b.ghost())
                            .icon(IconName::Sparkles)
                            .tooltip("开关语义高亮 (ERROR/WARN/OK/IP)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.terminal_semantic_highlight =
                                    !this.settings.terminal_semantic_highlight;
                                this.apply_terminal_settings_to_all_views(cx);
                                let _ = this.services.db.save_settings(&this.settings);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(format!("tb-paste-ed-{tab_id}"))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Clipboard)
                            .tooltip("粘贴前编辑 (支持移除 Markdown 代码块 / 逐行发送)")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let clip = cx
                                    .read_from_clipboard()
                                    .and_then(|c| c.text())
                                    .unwrap_or_default();
                                this.open_paste_edit_modal(tab_id, pane_id, clip, window, cx);
                            })),
                    )
                    .child(
                        Button::new(format!("tb-log-{tab_id}"))
                            .xsmall()
                            .when(logging, |b| b.primary())
                            .when(!logging, |b| b.ghost())
                            .icon(IconName::FileText)
                            .tooltip("开始/停止纯文本会话日志 (.log)")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_active_pane_session_log(tab_id, cx);
                            })),
                    )
                    .child(
                        Button::new(format!("tb-rec-{tab_id}"))
                            .xsmall()
                            .when(recording, |b| b.primary())
                            .when(!recording, |b| b.ghost())
                            .icon(IconName::Video)
                            .tooltip("开始/停止 Asciicast v2 录像")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_terminal_recording(tab_id, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_sync_group_bar(&self, tab_id: Uuid, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let Some(WorkspaceTab::Terminal(tab)) = self.tabs.iter().find(|t| t.id() == tab_id) else {
            return div().into_any_element();
        };
        let active = tab.broadcast_active;
        let panes_meta: Vec<(Uuid, SharedString, bool, bool)> = tab
            .panes
            .iter()
            .map(|p| (p.pane_id, p.title.clone(), p.broadcast_synced, p.broadcast_isolated))
            .collect();

        h_flex()
            .w_full()
            .px_2p5()
            .py_1p5()
            .gap_2()
            .bg(theme.secondary)
            .border_t_1()
            .border_color(theme.border)
            .items_center()
            .justify_between()
            .flex_wrap()
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .flex_wrap()
                    .child(
                        Button::new(format!("sync-toggle-main-{tab_id}"))
                            .xsmall()
                            .when(active, |b| b.primary())
                            .when(!active, |b| b.outline())
                            .icon(IconName::Radio)
                            .label(if active { "暂停同步" } else { "启用广播同步" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_tab_broadcast(tab_id, cx);
                            })),
                    )
                    .children(panes_meta.into_iter().enumerate().map(|(idx, (pid, title, synced, isolated))| {
                        h_flex()
                            .gap_1()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.0))
                            .bg(theme.background)
                            .border_1()
                            .border_color(if synced && !isolated {
                                theme.primary
                            } else {
                                theme.border
                            })
                            .items_center()
                            .child(
                                Button::new(format!("sync-mem-{idx}-{pid}"))
                                    .ghost()
                                    .xsmall()
                                    .label(format!("{} {}", if synced { "☑" } else { "☐" }, title))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(WorkspaceTab::Terminal(tt)) =
                                            this.tabs.iter_mut().find(|t| t.id() == tab_id)
                                        {
                                            let b_active = tt.broadcast_active;
                                            if let Some(p) = tt.pane_mut(pid) {
                                                p.broadcast_synced = !p.broadcast_synced;
                                                let en = b_active && p.broadcast_synced && !p.broadcast_isolated;
                                                p.view.update(cx, |v, cx| v.set_broadcast_enabled(en, cx));
                                            }
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(format!("sync-iso-{idx}-{pid}"))
                                    .ghost()
                                    .xsmall()
                                    .label(if isolated { "恢复" } else { "隔离" })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(WorkspaceTab::Terminal(tt)) =
                                            this.tabs.iter_mut().find(|t| t.id() == tab_id)
                                        {
                                            let b_active = tt.broadcast_active;
                                            if let Some(p) = tt.pane_mut(pid) {
                                                p.broadcast_isolated = !p.broadcast_isolated;
                                                let en = b_active && p.broadcast_synced && !p.broadcast_isolated;
                                                p.view.update(cx, |v, cx| v.set_broadcast_enabled(en, cx));
                                            }
                                        }
                                        cx.notify();
                                    })),
                            )
                    })),
            )
            .child(
                Button::new(format!("sync-close-{tab_id}"))
                    .ghost()
                    .xsmall()
                    .icon(IconName::X)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(WorkspaceTab::Terminal(tt)) =
                            this.tabs.iter_mut().find(|t| t.id() == tab_id)
                        {
                            tt.sync_popover_open = false;
                        }
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn render_horizontal_quick_bar(&self, tab_id: Uuid, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let shells = self.common_shells.clone();
        h_flex()
            .w_full()
            .h(px(30.0))
            .px_2()
            .gap_1()
            .bg(theme.secondary)
            .border_t_1()
            .border_color(theme.border)
            .items_center()
            .overflow_hidden()
            .child(div().text_color(theme.primary).child(IconName::Zap))
            .children(shells.into_iter().take(12).map(|sh| {
                let sh_clone = sh.clone();
                Button::new(format!("hqb-{tab_id}-{}", sh.shell_id))
                    .outline()
                    .xsmall()
                    .label(sh.title)
                    .tooltip(sh.content)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.trigger_quick_command(tab_id, &sh_clone, false, window, cx);
                    }))
            }))
            .child(
                Button::new(format!("hqb-mgr-{tab_id}"))
                    .ghost()
                    .xsmall()
                    .icon(IconName::Plus)
                    .tooltip("管理快捷命令库")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.right_tool = RightToolSection::Snippets;
                        this.right_drawer_open = true;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// Lower OxideTerm Command Sender (`> 输入命令...`, expandable to multi-line with target & line-by-line send).
    fn render_oxide_command_sender(
        &self,
        tab_id: Uuid,
        multiline_open: bool,
        line_by_line: bool,
        target_mode: CmdTargetMode,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();

        if !multiline_open {
            let cur_text = self.term_cmd_input.read(cx).value().trim().to_string();
            let in_alt = self
                .tabs
                .iter()
                .find_map(|t| match t {
                    WorkspaceTab::Terminal(tt) if tt.id == tab_id => {
                        tt.active_pane().map(|p| p.view.read(cx).is_alt_screen())
                    }
                    _ => None,
                })
                .unwrap_or(false);
            let suggestions = if self.settings.terminal_autocomplete && !in_alt && !cur_text.is_empty() {
                self.ai_notes.cmd_history.suggest(&cur_text, 5)
            } else {
                Vec::new()
            };

            return v_flex()
                .w_full()
                .when(!suggestions.is_empty(), |box_el| {
                    box_el.child(
                        h_flex()
                            .w_full()
                            .px_2p5()
                            .py_1()
                            .gap_1()
                            .bg(theme.sidebar)
                            .border_t_1()
                            .border_color(theme.border)
                            .items_center()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("历史补全:"),
                            )
                            .children(suggestions.into_iter().enumerate().map(|(idx, sug)| {
                                let s_fill = sug.clone();
                                Button::new(format!("cmd-ac-{tab_id}-{idx}"))
                                    .outline()
                                    .xsmall()
                                    .label(sug)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.term_cmd_input.update(cx, |st, cx| {
                                            st.set_value(s_fill.clone(), window, cx);
                                        });
                                        cx.notify();
                                    }))
                            })),
                    )
                })
                .child(
                    h_flex()
                        .w_full()
                        .h(px(34.0))
                        .px_2p5()
                        .gap_1p5()
                        .bg(theme.background)
                        .border_t_1()
                        .border_color(theme.border)
                        .items_center()
                        .child(
                            div()
                                .font_family(theme.mono_font_family.clone())
                                .text_xs()
                                .font_semibold()
                                .text_color(theme.primary)
                                .child("❯"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(120.0))
                                .child(Input::new(&self.term_cmd_input).cleanable(true)),
                        )
                        .child(
                            Button::new(format!("cmd-expand-{tab_id}"))
                                .ghost()
                                .xsmall()
                                .icon(IconName::Maximize2)
                                .tooltip("展开多行命令发送器 (支持逐行定时发送与目标选择)")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(WorkspaceTab::Terminal(tt)) =
                                        this.tabs.iter_mut().find(|t| t.id() == tab_id)
                                    {
                                        tt.cmd_multiline_open = true;
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new(format!("cmd-send-1-{tab_id}"))
                                .primary()
                                .xsmall()
                                .icon(IconName::Play)
                                .label("发送")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.dispatch_multiline_cmd(tab_id, window, cx);
                                })),
                        )
                        .child(
                            Button::new(format!("cmd-qopen-{tab_id}"))
                                .ghost()
                                .xsmall()
                                .icon(IconName::Zap)
                                .tooltip("打开快捷命令库")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.right_tool = RightToolSection::Snippets;
                                    this.right_drawer_open = true;
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element();
        }

        // Expanded Multi-Line OxideTerm Command Sender
        v_flex()
            .w_full()
            .p_2()
            .gap_1p5()
            .bg(theme.sidebar)
            .border_t_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child("多行命令发送器"),
                            )
                            .children([
                                CmdTargetMode::CurrentPane,
                                CmdTargetMode::SyncGroup,
                                CmdTargetMode::AllTerminals,
                            ].into_iter().map(|mode| {
                                let active = target_mode == mode;
                                Button::new(format!("cmd-tgt-{tab_id}-{:?}", mode))
                                    .xsmall()
                                    .when(active, |b| b.primary())
                                    .when(!active, |b| b.outline())
                                    .label(mode.label())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(WorkspaceTab::Terminal(tt)) =
                                            this.tabs.iter_mut().find(|t| t.id() == tab_id)
                                        {
                                            tt.cmd_target_mode = mode;
                                        }
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                Button::new(format!("cmd-lbl-{tab_id}"))
                                    .xsmall()
                                    .when(line_by_line, |b| b.primary())
                                    .when(!line_by_line, |b| b.outline())
                                    .label(if line_by_line { "按行发送 (100ms)" } else { "整块发送" })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(WorkspaceTab::Terminal(tt)) =
                                            this.tabs.iter_mut().find(|t| t.id() == tab_id)
                                        {
                                            tt.cmd_send_line_by_line = !tt.cmd_send_line_by_line;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(format!("cmd-send-ml-{tab_id}"))
                                    .primary()
                                    .xsmall()
                                    .icon(IconName::Play)
                                    .label("开始发送")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.dispatch_multiline_cmd(tab_id, window, cx);
                                    })),
                            )
                            .child(
                                Button::new(format!("cmd-collapse-{tab_id}"))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Minimize2)
                                    .tooltip("收起为单行命令栏")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(WorkspaceTab::Terminal(tt)) =
                                            this.tabs.iter_mut().find(|t| t.id() == tab_id)
                                        {
                                            tt.cmd_multiline_open = false;
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(Textarea::new(&self.term_cmd_multiline))
            .into_any_element()
    }

    // -------------------------------------------------------------------------
    // Floating Terminal Right-Click Context Menu, Paste Edit Modal & Quick Cmd Param Modal
    // -------------------------------------------------------------------------

    pub fn render_terminal_context_menu(
        &mut self,
        menu: TerminalContextMenuState,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let vp = window.viewport_size();
        let menu_w = 216.0f32;
        let menu_h = 330.0f32;
        let x = menu.x.min((f32::from(vp.width) - menu_w - 8.0).max(8.0)).max(8.0);
        let y = menu.y.min((f32::from(vp.height) - menu_h - 8.0).max(8.0)).max(8.0);

        let tid = menu.tab_id;
        let pid = menu.pane_id;
        let hovered_url = menu.hovered_url.clone();

        let item_row = |id: String,
                        icon: IconName,
                        label: &'static str,
                        shortcut: &'static str,
                        on_click: Box<dyn Fn(&mut MainWorkspace, &mut Window, &mut Context<MainWorkspace>)>,
                        cx: &mut Context<MainWorkspace>| {
            let theme = cx.theme().clone();
            h_flex()
                .id(id)
                .h(px(28.0))
                .px_2p5()
                .gap_2()
                .rounded(px(4.0))
                .items_center()
                .justify_between()
                .cursor_pointer()
                .hover(|s| s.bg(theme.list_hover))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.terminal_context_menu = None;
                    on_click(this, window, cx);
                }))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().text_color(theme.muted_foreground).child(icon))
                        .child(div().text_xs().text_color(theme.foreground).child(label)),
                )
                .when(!shortcut.is_empty(), |el| {
                    el.child(
                        div()
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(shortcut),
                    )
                })
        };

        let mut list = v_flex()
            .w(px(menu_w))
            .p_1()
            .rounded(px(7.0))
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        if let Some(url) = hovered_url {
            let url_open = url.clone();
            list = list
                .child(item_row(
                    "tcm-open-url".into(),
                    IconName::ExternalLink,
                    "打开链接",
                    "",
                    Box::new(move |_, _, _| {
                        let _ = open::that(&url_open);
                    }),
                    cx,
                ))
                .child(div().my_1().h(px(1.0)).w_full().bg(theme.border));
        }

        if menu.has_selection {
            list = list.child(item_row(
                "tcm-copy".into(),
                IconName::Copy,
                "复制",
                "Ctrl+C",
                Box::new(move |this, _, cx| {
                    if let Some(WorkspaceTab::Terminal(t)) =
                        this.tabs.iter().find(|t| t.id() == tid)
                    {
                        if let Some(p) = t.pane(pid) {
                            if let Some(sel) = p.view.read(cx).emulator().selection_text() {
                                cx.write_to_clipboard(ClipboardItem::new_string(sel));
                                p.view.read(cx).emulator().clear_selection();
                                p.view.update(cx, |_, cx| cx.notify());
                            }
                        }
                    }
                }),
                cx,
            ));
        }

        list = list
            .child(item_row(
                "tcm-paste".into(),
                IconName::Clipboard,
                "粘贴",
                "Ctrl+V",
                Box::new(move |this, window, cx| {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        if this.settings.terminal_paste_protection && text.contains('\n') {
                            this.open_paste_edit_modal(tid, pid, text, window, cx);
                        } else if let Some(WorkspaceTab::Terminal(t)) =
                            this.tabs.iter().find(|t| t.id() == tid)
                        {
                            if let Some(p) = t.pane(pid) {
                                p.view.read(cx).send_paste_text(&text);
                                let v = p.view.clone();
                                v.update(cx, |tv, cx| tv.focus(window, cx));
                            }
                        }
                    }
                }),
                cx,
            ))
            .child(item_row(
                "tcm-paste-edit".into(),
                IconName::Pencil,
                "粘贴前编辑...",
                "",
                Box::new(move |this, window, cx| {
                    let clip = cx
                        .read_from_clipboard()
                        .and_then(|c| c.text())
                        .unwrap_or_default();
                    this.open_paste_edit_modal(tid, pid, clip, window, cx);
                }),
                cx,
            ))
            .child(item_row(
                "tcm-select-all".into(),
                IconName::Check,
                "全选",
                "Ctrl+Shift+A",
                Box::new(move |this, _, cx| {
                    if let Some(WorkspaceTab::Terminal(t)) =
                        this.tabs.iter().find(|t| t.id() == tid)
                    {
                        if let Some(p) = t.pane(pid) {
                            p.view.read(cx).emulator().select_all();
                            p.view.update(cx, |_, cx| cx.notify());
                        }
                    }
                }),
                cx,
            ))
            .child(item_row(
                "tcm-find".into(),
                IconName::Search,
                "搜索历史",
                "Ctrl+Shift+F",
                Box::new(move |this, _, cx| {
                    if let Some(WorkspaceTab::Terminal(t)) =
                        this.tabs.iter_mut().find(|t| t.id() == tid)
                    {
                        t.find_open = true;
                    }
                    cx.notify();
                }),
                cx,
            ))
            .child(div().my_1().h(px(1.0)).w_full().bg(theme.border))
            .child(item_row(
                "tcm-split-h".into(),
                IconName::Columns2,
                "向右分屏",
                "",
                Box::new(move |this, window, cx| {
                    this.split_active_terminal_pane(tid, SplitAxis::Horizontal, window, cx);
                }),
                cx,
            ))
            .child(item_row(
                "tcm-split-v".into(),
                IconName::Rows2,
                "向下分屏",
                "",
                Box::new(move |this, window, cx| {
                    this.split_active_terminal_pane(tid, SplitAxis::Vertical, window, cx);
                }),
                cx,
            ))
            .child(item_row(
                "tcm-to-ide".into(),
                IconName::Code,
                "转换为 Mini IDE",
                "",
                Box::new(move |this, window, cx| {
                    this.convert_terminal_to_mini_ide(tid, window, cx);
                }),
                cx,
            ))
            .child(div().my_1().h(px(1.0)).w_full().bg(theme.border))
            .child(item_row(
                "tcm-log".into(),
                IconName::FileText,
                "开始/停止会话日志",
                "",
                Box::new(move |this, _, cx| {
                    this.toggle_active_pane_session_log(tid, cx);
                }),
                cx,
            ))
            .child(item_row(
                "tcm-clear".into(),
                IconName::Trash,
                "清屏",
                "",
                Box::new(move |this, window, cx| {
                    if let Some(WorkspaceTab::Terminal(t)) =
                        this.tabs.iter().find(|t| t.id() == tid)
                    {
                        if let Some(p) = t.pane(pid) {
                            p.view.read(cx).emulator().clear_screen();
                            let v = p.view.clone();
                            v.update(cx, |tv, cx| {
                                tv.focus(window, cx);
                                cx.notify();
                            });
                        }
                    }
                }),
                cx,
            ));

        div()
            .id("term-ctx-menu-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.terminal_context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.terminal_context_menu = None;
                    cx.notify();
                }),
            )
            .child(div().absolute().left(px(x)).top(px(y)).child(list))
    }

    pub fn render_paste_edit_modal(
        &mut self,
        modal: PasteEditModalState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let line_by_line = modal.line_by_line;

        div()
            .id("paste-edit-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui_kit::rgba(0x00000077))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.paste_edit_modal = None;
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .w(px(540.0))
                    .p_4()
                    .gap_3()
                    .rounded(px(8.0))
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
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
                                            .child("粘贴前编辑（多行粘贴保护）"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child("检查并编辑即将发送到远端终端的多行内容，防止误执行危险命令。"),
                                    ),
                            )
                            .child(
                                Button::new("pe-close")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::X)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.paste_edit_modal = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(Textarea::new(&self.paste_edit_textarea))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .child(
                                        Button::new("pe-strip-md")
                                            .outline()
                                            .xsmall()
                                            .label("移除代码块标记 ```")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let cur = this.paste_edit_textarea.read(cx).value().to_string();
                                                let stripped = strip_markdown_code_fences(&cur);
                                                this.paste_edit_textarea.update(cx, |s, cx| {
                                                    s.set_value(stripped, window, cx)
                                                });
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("pe-lbl-toggle")
                                            .xsmall()
                                            .when(line_by_line, |b| b.primary())
                                            .when(!line_by_line, |b| b.outline())
                                            .label(if line_by_line {
                                                "☑ 逐行发送 (100ms)"
                                            } else {
                                                "☐ 逐行发送"
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(m) = this.paste_edit_modal.as_mut() {
                                                    m.line_by_line = !m.line_by_line;
                                                }
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .child(
                                        Button::new("pe-cancel")
                                            .outline()
                                            .small()
                                            .label("取消")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.paste_edit_modal = None;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("pe-send")
                                            .primary()
                                            .small()
                                            .icon(IconName::Play)
                                            .label("粘贴发送")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.confirm_paste_edit_modal(window, cx);
                                            })),
                                    ),
                            ),
                    ),
            )
    }

    pub fn render_quick_cmd_param_modal(
        &mut self,
        modal: QuickCmdParamModalState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let values: Vec<(String, String)> = modal
            .params
            .iter()
            .zip(modal.inputs.iter())
            .map(|(k, inp)| (k.clone(), inp.read(cx).value().to_string()))
            .collect();
        let preview = interpolate_quick_cmd(&modal.template, &values);

        div()
            .id("qcmd-param-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui_kit::rgba(0x00000077))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.quick_cmd_param_modal = None;
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .w(px(480.0))
                    .p_4()
                    .gap_3()
                    .rounded(px(8.0))
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(format!("填写快捷命令参数 · {}", modal.title)),
                    )
                    .children(modal.params.iter().zip(modal.inputs.iter()).map(|(name, inp)| {
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(theme.muted_foreground)
                                    .child(format!("param.{name}")),
                            )
                            .child(Input::new(inp))
                    }))
                    .child(
                        v_flex()
                            .p_2()
                            .gap_0p5()
                            .rounded(px(5.0))
                            .bg(theme.muted)
                            .border_1()
                            .border_color(theme.border)
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("命令预览:"),
                            )
                            .child(
                                div()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_xs()
                                    .text_color(theme.foreground)
                                    .child(preview.clone()),
                            ),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("qcp-cancel")
                                    .outline()
                                    .small()
                                    .label("取消")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.quick_cmd_param_modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("qcp-run")
                                    .primary()
                                    .small()
                                    .icon(IconName::Play)
                                    .label(if modal.broadcast { "广播执行" } else { "执行" })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let Some(m) = this.quick_cmd_param_modal.take() else {
                                            return;
                                        };
                                        let vals: Vec<(String, String)> = m
                                            .params
                                            .iter()
                                            .zip(m.inputs.iter())
                                            .map(|(k, inp)| {
                                                (k.clone(), inp.read(cx).value().to_string())
                                            })
                                            .collect();
                                        let resolved = interpolate_quick_cmd(&m.template, &vals);
                                        if m.broadcast {
                                            this.broadcast_snippet_to_all_terminals(
                                                m.shell_id, &resolved, cx,
                                            );
                                        } else {
                                            this.send_snippet_to_active_terminal(
                                                m.shell_id, &resolved, cx,
                                            );
                                        }
                                    })),
                            ),
                    ),
            )
    }
}
