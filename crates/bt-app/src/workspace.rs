//! Main GPUI + GPUI Kit desktop workspace wiring full `aaPanel/bt-client` parity + OxideTerm readiness:
//! - Lock screen gate + full SQLite AES-128-ECB re-encryption
//! - Multi-panel dashboard (add/edit, groups, proxy binding, import/export, auto-poll, 1-click install & API bind)
//! - Multi-host SSH & Windows RDP workbench (add/edit, groups, proxy, test connection, backup import/export)
//! - Full SFTP file manager (touch, mkdir, upload, download, rename, chmod/chown, remote syntax-highlighted Editor)
//! - Embedded Panel WebView toolbar (Back/Forward/Reload/External/Download Manager)
//! - Native Rust multi-host parallel Batch Operations + audit log
//! - BT Cloud encrypted sync + keyboard shortcuts (Ctrl+1..9, Ctrl+Tab, Ctrl+W)

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use bt_core::{
    AppSettings, BatchCrontab, BatchExecRecord, BatchScript, BatchSoftware, CloudSyncClient,
    CloudSyncConfig, CommonShell, HostExecOutput, HostMonitor, I18nCatalog, InstallScriptItem,
    PanelAuthType, PanelClient, PanelDownload, PanelGroup, PanelInfo, PanelLoadSnapshot, ProxyInfo,
    ProxyType, ScreenRecording, SoftwareAction, SshAuthType, SshClient, SshGroup, SshHostInfo,
    check_for_updates, deploy_crontab_to_hosts, execute_crontab_now, execute_script_on_hosts,
    execute_software_action, launch_rdp, parse_mstsc_options, test_proxy_connectivity,
};
use bt_terminal::{
    CastRecording, SessionRecorder, TerminalActionEvent, TerminalView, TransferEvent,
    TransferTrigger, run_trzsz_download, run_trzsz_upload, trzsz_cancel_action_frame,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Editor, EditorState, Input, InputState},
    theme::{Theme, ThemeMode},
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    Context, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, PathPromptOptions, Render, SharedString, StatefulInteractiveElement, Styled,
    Window, div, px,
};
use uuid::Uuid;

#[cfg(feature = "webview")]
use gpui_webview::WebView;

use crate::state::{
    ActivitySection, AppServices, BatchSubTab, PanelWebViewTab, RemoteEditorTab, ReplayTab,
    RightToolSection, TerminalTab, WorkspaceTab, detect_language_from_path,
};

pub struct MainWorkspace {
    pub focus_handle: FocusHandle,
    pub services: Arc<AppServices>,
    pub settings: AppSettings,
    pub i18n: I18nCatalog,
    pub active_section: ActivitySection,
    pub ssh_sidebar_open: bool,
    pub right_tool: RightToolSection,
    pub right_drawer_open: bool,

    // Lock screen
    pub locked: bool,
    pub lock_error: String,
    pub lock_password_input: Entity<InputState>,

    // Cached inventories
    pub panel_groups: Vec<PanelGroup>,
    pub panels: Vec<PanelInfo>,
    pub panel_loads: HashMap<i64, PanelLoadSnapshot>,
    pub panel_downloads: Vec<PanelDownload>,
    pub selected_panel_group: i64,
    pub hide_ip: bool,

    pub ssh_groups: Vec<SshGroup>,
    pub ssh_hosts: Vec<SshHostInfo>,
    pub selected_ssh_group: i64,
    pub proxies: Vec<ProxyInfo>,
    pub proxy_latencies: HashMap<i64, String>,
    pub common_shells: Vec<CommonShell>,
    pub recordings: Vec<ScreenRecording>,

    // Batch operations state (Scripts / Crontab / Software)
    pub batch_sub_tab: BatchSubTab,
    pub batch_scripts: Vec<BatchScript>,
    pub batch_crontabs: Vec<BatchCrontab>,
    pub batch_software: Vec<BatchSoftware>,
    pub batch_records: Vec<BatchExecRecord>,
    pub selected_batch_script_id: Option<i64>,
    pub batch_selected_hosts: HashSet<i64>,
    pub batch_running: bool,
    pub batch_results: Vec<HostExecOutput>,
    pub show_batch_script_form: bool,
    pub editing_batch_script_id: i64,
    pub bs_name: Entity<InputState>,
    pub bs_cat: Entity<InputState>,
    pub bs_content: Entity<InputState>,
    pub show_batch_cron_form: bool,
    pub editing_crontab_id: i64,
    pub bc_name: Entity<InputState>,
    pub bc_schedule: Entity<InputState>,
    pub bc_command: Entity<InputState>,
    pub show_batch_soft_form: bool,
    pub bsoft_name: Entity<InputState>,
    pub bsoft_cat: Entity<InputState>,
    pub bsoft_check: Entity<InputState>,
    pub bsoft_install: Entity<InputState>,
    pub bsoft_uninstall: Entity<InputState>,

    // Open center workspace tabs & WebView / Terminal find & command bars
    pub tabs: Vec<WorkspaceTab>,
    pub active_tab_id: Option<Uuid>,
    pub wv_find_input: Entity<InputState>,
    pub term_find_input: Entity<InputState>,
    pub term_cmd_input: Entity<InputState>,
    pub status_message: SharedString,

    // Panel search, groups, one-click install & add/edit form
    pub panel_search_input: Entity<InputState>,
    pub show_add_panel_form: bool,
    pub show_panel_group_mgr: bool,
    pub show_panel_install_form: bool,
    pub editing_panel_id: i64,
    pub panel_form_auth_type: PanelAuthType,
    pub panel_form_group_id: i64,
    pub panel_form_proxy_id: i64,
    pub pf_title: Entity<InputState>,
    pub pf_url: Entity<InputState>,
    pub pf_token: Entity<InputState>,
    pub pf_user: Entity<InputState>,
    pub pf_pass: Entity<InputState>,
    pub new_panel_group_input: Entity<InputState>,
    pub install_scripts: Vec<InstallScriptItem>,
    pub install_selected_ssh_id: Option<i64>,
    pub install_selected_script_idx: usize,
    pub install_panel_url_input: Entity<InputState>,

    // SSH search, groups & add/edit form
    pub ssh_search_input: Entity<InputState>,
    pub show_add_ssh_form: bool,
    pub show_ssh_group_mgr: bool,
    pub editing_ssh_id: i64,
    pub ssh_form_auth_type: SshAuthType,
    pub ssh_form_is_windows: bool,
    pub ssh_form_recording: bool,
    pub ssh_form_group_id: i64,
    pub ssh_form_proxy_id: i64,
    pub ssh_test_status: String,
    pub sf_title: Entity<InputState>,
    pub sf_host: Entity<InputState>,
    pub sf_port: Entity<InputState>,
    pub sf_user: Entity<InputState>,
    pub sf_password: Entity<InputState>,
    pub sf_private_key: Entity<InputState>,
    pub new_ssh_group_input: Entity<InputState>,

    // SFTP inline operation inputs
    pub show_sftp_ops_panel: bool,
    pub sftp_selected_target: Option<String>,
    pub sftp_new_name_input: Entity<InputState>,
    pub sftp_rename_input: Entity<InputState>,
    pub sftp_chmod_input: Entity<InputState>,
    pub sftp_chown_input: Entity<InputState>,

    // Proxy add/edit form
    pub editing_proxy_id: i64,
    pub proxy_form_type: ProxyType,
    pub px_name: Entity<InputState>,
    pub px_ip: Entity<InputState>,
    pub px_port: Entity<InputState>,
    pub px_user: Entity<InputState>,
    pub px_pass: Entity<InputState>,

    // Snippets, Lock password, Cloud Sync, Updater & Custom RDP inputs
    pub editing_snippet_id: i64,
    pub snippet_title_input: Entity<InputState>,
    pub snippet_cmd_input: Entity<InputState>,
    pub master_key_input: Entity<InputState>,
    pub cloud_token_input: Entity<InputState>,
    pub cloud_secret_input: Entity<InputState>,
    pub cloud_sync_pwd_input: Entity<InputState>,
    pub update_feed_input: Entity<InputState>,
    pub update_status: Option<String>,
    pub update_release_url: Option<String>,
    pub rdp_cmd_input: Entity<InputState>,
}

impl MainWorkspace {
    pub fn new(
        services: Arc<AppServices>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let settings = services.db.load_settings().unwrap_or_default();
        let i18n = I18nCatalog::load(&settings.language, &services.data_dir);
        let cloud_cfg = services.db.load_cloud_sync();
        let locked = services.db.has_lock_password();

        Theme::change(
            if settings.dark_mode {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            },
            Some(window),
            cx,
        );

        let panel_groups = services.db.list_panel_groups().unwrap_or_default();
        let panels = services.db.list_panels(None, None).unwrap_or_default();
        let panel_downloads = services.db.list_panel_downloads(30).unwrap_or_default();
        let ssh_groups = services.db.list_ssh_groups().unwrap_or_default();
        let ssh_hosts = services.db.list_ssh_hosts(None, None).unwrap_or_default();
        let proxies = services.db.list_proxies().unwrap_or_default();
        let common_shells = services.db.list_common_shells().unwrap_or_default();
        let recordings = services.db.list_recordings(None).unwrap_or_default();
        let batch_scripts = services.db.list_batch_scripts().unwrap_or_default();
        let batch_crontabs = services.db.list_batch_crontabs().unwrap_or_default();
        let batch_software = services.db.list_batch_software().unwrap_or_default();
        let batch_records = services.db.list_batch_records(50).unwrap_or_default();
        let first_script_id = batch_scripts.first().map(|s| s.script_id);

        let mk_input = |ph: &'static str,
                        def: &str,
                        masked: bool,
                        window: &mut Window,
                        cx: &mut Context<Self>| {
            let def_owned = def.to_string();
            cx.new(|cx| {
                let mut st = InputState::new(window, cx).placeholder(ph);
                if !def_owned.is_empty() {
                    st = st.default_value(def_owned);
                }
                if masked {
                    st = st.masked(true);
                }
                st
            })
        };

        // Background auto-poll timer for BT-Panel load snapshots (initial poll + 12s interval)
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            let _ = this.update(cx, |ws, cx| {
                if !ws.locked && ws.settings.auto_poll_panels && !ws.panels.is_empty() {
                    ws.poll_all_panels_load(cx);
                }
            });
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(12))
                    .await;
                let ok = this.update(cx, |ws, cx| {
                    if !ws.locked
                        && ws.settings.auto_poll_panels
                        && ws.active_section == ActivitySection::Panels
                        && !ws.panels.is_empty()
                    {
                        ws.poll_all_panels_load(cx);
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();

        let update_feed_default = settings.update_feed_url.clone();
        let rdp_cmd_default = settings.rdp_custom_command.clone();

        Self {
            focus_handle: cx.focus_handle(),
            services,
            hide_ip: settings.hide_ip_by_default,
            settings,
            i18n,
            active_section: ActivitySection::Panels,
            ssh_sidebar_open: true,
            right_tool: RightToolSection::Sftp,
            right_drawer_open: false,

            locked,
            lock_error: String::new(),
            lock_password_input: mk_input("输入锁屏管理密码...", "", true, window, cx),

            panel_groups,
            panels,
            panel_loads: HashMap::new(),
            panel_downloads,
            selected_panel_group: -1,

            ssh_groups,
            ssh_hosts,
            selected_ssh_group: -1,
            proxies,
            proxy_latencies: HashMap::new(),
            common_shells,
            recordings,

            batch_sub_tab: BatchSubTab::Scripts,
            batch_scripts,
            batch_crontabs,
            batch_software,
            batch_records,
            selected_batch_script_id: first_script_id,
            batch_selected_hosts: HashSet::new(),
            batch_running: false,
            batch_results: Vec::new(),
            show_batch_script_form: false,
            editing_batch_script_id: 0,
            bs_name: mk_input("脚本名称", "", false, window, cx),
            bs_cat: mk_input("分类 (如: 巡检/部署)", "巡检", false, window, cx),
            bs_content: mk_input("Shell 脚本命令 (支持多命令 && / ;)", "", false, window, cx),
            show_batch_cron_form: false,
            editing_crontab_id: 0,
            bc_name: mk_input("任务名称 (如: 每日日志归档)", "", false, window, cx),
            bc_schedule: mk_input("Cron 表达式", "0 3 * * *", false, window, cx),
            bc_command: mk_input("定时执行的 Shell 命令...", "", false, window, cx),
            show_batch_soft_form: false,
            bsoft_name: mk_input("软件名称", "", false, window, cx),
            bsoft_cat: mk_input("分类", "自定义", false, window, cx),
            bsoft_check: mk_input("检测命令 (如: command -v nginx)", "", false, window, cx),
            bsoft_install: mk_input("安装命令 (Shell)", "", false, window, cx),
            bsoft_uninstall: mk_input("卸载命令 (Shell)", "", false, window, cx),

            tabs: Vec::new(),
            active_tab_id: None,
            wv_find_input: mk_input("页内查找关键词 (Ctrl+F)...", "", false, window, cx),
            term_find_input: mk_input("搜索终端滚动历史 (Ctrl+Shift+F)...", "", false, window, cx),
            term_cmd_input: mk_input("输入命令发送至当前终端，或广播至全部活跃终端...", "", false, window, cx),
            status_message: "就绪 · GPUI 硬件加速工作台".into(),

            panel_search_input: mk_input("搜索面板名称 / URL...", "", false, window, cx),
            show_add_panel_form: false,
            show_panel_group_mgr: false,
            show_panel_install_form: false,
            editing_panel_id: 0,
            panel_form_auth_type: PanelAuthType::Api,
            panel_form_group_id: 0,
            panel_form_proxy_id: 0,
            pf_title: mk_input("面板名称 (如: 生产华东01)", "", false, window, cx),
            pf_url: mk_input("面板地址 (如: https://192.0.2.10:8888)", "", false, window, cx),
            pf_token: mk_input("API Token / App Token", "", false, window, cx),
            pf_user: mk_input("BasicAuth 用户名 (可选)", "", false, window, cx),
            pf_pass: mk_input("BasicAuth 密码 (可选)", "", true, window, cx),
            new_panel_group_input: mk_input("新面板分组名...", "", false, window, cx),
            install_scripts: Vec::new(),
            install_selected_ssh_id: None,
            install_selected_script_idx: 0,
            install_panel_url_input: mk_input("安装完成后的面板地址 (如 https://IP:8888，用于自动绑定)", "", false, window, cx),

            ssh_search_input: mk_input("搜索主机 IP / 名称...", "", false, window, cx),
            show_add_ssh_form: false,
            show_ssh_group_mgr: false,
            editing_ssh_id: 0,
            ssh_form_auth_type: SshAuthType::Password,
            ssh_form_is_windows: false,
            ssh_form_recording: false,
            ssh_form_group_id: 0,
            ssh_form_proxy_id: 0,
            ssh_test_status: String::new(),
            sf_title: mk_input("名称 (如: Web-01)", "", false, window, cx),
            sf_host: mk_input("主机 IP / 域名", "", false, window, cx),
            sf_port: mk_input("端口", "22", false, window, cx),
            sf_user: mk_input("用户名", "root", false, window, cx),
            sf_password: mk_input("SSH / RDP 密码", "", true, window, cx),
            sf_private_key: mk_input("OpenSSH 私钥 PEM 内容或点右侧选择文件", "", false, window, cx),
            new_ssh_group_input: mk_input("新 SSH 分组名...", "", false, window, cx),

            show_sftp_ops_panel: false,
            sftp_selected_target: None,
            sftp_new_name_input: mk_input("新文件或目录名...", "", false, window, cx),
            sftp_rename_input: mk_input("新文件名...", "", false, window, cx),
            sftp_chmod_input: mk_input("755", "644", false, window, cx),
            sftp_chown_input: mk_input("uid:gid (可选)", "", false, window, cx),

            editing_proxy_id: 0,
            proxy_form_type: ProxyType::Socks5,
            px_name: mk_input("代理名称", "", false, window, cx),
            px_ip: mk_input("代理 IP / 域名", "127.0.0.1", false, window, cx),
            px_port: mk_input("端口", "1080", false, window, cx),
            px_user: mk_input("用户名 (可选)", "", false, window, cx),
            px_pass: mk_input("密码 (可选)", "", true, window, cx),

            editing_snippet_id: 0,
            snippet_title_input: mk_input("命令名称", "", false, window, cx),
            snippet_cmd_input: mk_input("Shell 命令内容", "", false, window, cx),
            master_key_input: mk_input("输入新锁屏管理密码 (至少 4 位)...", "", true, window, cx),
            cloud_token_input: mk_input("宝塔云同步 Token", &cloud_cfg.token, false, window, cx),
            cloud_secret_input: mk_input("32位 Secret Key", &cloud_cfg.secret_key, false, window, cx),
            cloud_sync_pwd_input: mk_input("云同步端到端加密密码", &cloud_cfg.sync_password, true, window, cx),
            update_feed_input: mk_input("更新检测 Feed URL (GitHub Releases / JSON)...", &update_feed_default, false, window, cx),
            update_status: None,
            update_release_url: None,
            rdp_cmd_input: mk_input("自定义 RDP 命令模板 (可选，支持 {host} {port} {user} {pass} {rdp_file})", &rdp_cmd_default, false, window, cx),
        }
    }

    pub fn tr(&self, zh: &str) -> String {
        self.i18n.t(zh)
    }

    pub fn reload_all_inventories(&mut self, cx: &mut Context<Self>) {
        self.panel_groups = self.services.db.list_panel_groups().unwrap_or_default();
        self.panels = self.services.db.list_panels(None, None).unwrap_or_default();
        self.panel_downloads = self.services.db.list_panel_downloads(30).unwrap_or_default();
        self.ssh_groups = self.services.db.list_ssh_groups().unwrap_or_default();
        self.ssh_hosts = self.services.db.list_ssh_hosts(None, None).unwrap_or_default();
        self.proxies = self.services.db.list_proxies().unwrap_or_default();
        self.common_shells = self.services.db.list_common_shells().unwrap_or_default();
        self.recordings = self.services.db.list_recordings(None).unwrap_or_default();
        self.batch_scripts = self.services.db.list_batch_scripts().unwrap_or_default();
        self.batch_crontabs = self.services.db.list_batch_crontabs().unwrap_or_default();
        self.batch_software = self.services.db.list_batch_software().unwrap_or_default();
        self.batch_records = self.services.db.list_batch_records(50).unwrap_or_default();
        cx.notify();
    }

    pub fn set_status(&mut self, msg: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status_message = msg.into();
        cx.notify();
    }

    pub fn filtered_panels(&self, cx: &gpui_kit::App) -> Vec<PanelInfo> {
        let q = self.panel_search_input.read(cx).value().to_lowercase();
        self.panels
            .iter()
            .filter(|p| {
                (self.selected_panel_group < 0 || p.group_id == self.selected_panel_group)
                    && (q.is_empty()
                        || p.title.to_lowercase().contains(&q)
                        || p.url.to_lowercase().contains(&q))
            })
            .cloned()
            .collect()
    }

    pub fn filtered_ssh_hosts(&self, cx: &gpui_kit::App) -> Vec<SshHostInfo> {
        let q = self.ssh_search_input.read(cx).value().to_lowercase();
        self.ssh_hosts
            .iter()
            .filter(|h| {
                (self.selected_ssh_group < 0 || h.group_id == self.selected_ssh_group)
                    && (q.is_empty()
                        || h.title.to_lowercase().contains(&q)
                        || h.host.to_lowercase().contains(&q)
                        || h.username.to_lowercase().contains(&q))
            })
            .cloned()
            .collect()
    }

    // -------------------------------------------------------------------------
    // Lock Screen & Global Keyboard Shortcuts (Ctrl+1..9, Ctrl+Tab, Ctrl+W)
    // -------------------------------------------------------------------------

    pub fn try_unlock_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pwd = self.lock_password_input.read(cx).value().to_string();
        match self.services.db.verify_lock_password(&pwd) {
            Ok(true) => {
                self.locked = false;
                self.lock_error.clear();
                self.lock_password_input
                    .update(cx, |s, cx| s.set_value("", window, cx));
                self.reload_all_inventories(cx);
                if self.settings.auto_poll_panels && !self.panels.is_empty() {
                    self.poll_all_panels_load(cx);
                }
                self.set_status("已解锁并解密本地凭据库", cx);
            }
            Ok(false) => {
                self.lock_error = "管理密码错误，请重试".into();
                cx.notify();
            }
            Err(e) => {
                self.lock_error = format!("校验异常: {e}");
                cx.notify();
            }
        }
    }

    fn handle_global_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.locked {
            return;
        }
        let mods = &event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();

        // F5 reloads active embedded Panel WebView
        if key.eq_ignore_ascii_case("f5") && !mods.control && !mods.alt {
            self.reload_active_webview(cx);
            return;
        }

        if !(mods.control || mods.platform) {
            return;
        }
        if key == "tab" && !self.tabs.is_empty() {
            let next_idx = self
                .active_tab_id
                .and_then(|id| self.tabs.iter().position(|t| t.id() == id))
                .map(|i| (i + 1) % self.tabs.len())
                .unwrap_or(0);
            self.active_tab_id = Some(self.tabs[next_idx].id());
            self.active_section = ActivitySection::Terminals;
            self.hide_inactive_webviews(cx);
            cx.notify();
        } else if key.eq_ignore_ascii_case("w") {
            if let Some(id) = self.active_tab_id {
                let is_term = self
                    .tabs
                    .iter()
                    .any(|t| t.id() == id && matches!(t, WorkspaceTab::Terminal(_)));
                if !is_term || mods.shift {
                    self.close_tab(id, cx);
                }
            }
        } else if key.eq_ignore_ascii_case("b") && mods.shift {
            self.ssh_sidebar_open = !self.ssh_sidebar_open;
            cx.notify();
        } else if key.eq_ignore_ascii_case("f") {
            if let Some(id) = self.active_tab_id {
                if let Some(WorkspaceTab::PanelWebView(p)) =
                    self.tabs.iter_mut().find(|t| t.id() == id)
                {
                    p.find_open = !p.find_open;
                    cx.notify();
                }
            }
        } else if key.eq_ignore_ascii_case("r") {
            self.reload_active_webview(cx);
        } else if key.len() == 1 {
            if let Ok(num) = key.parse::<usize>() {
                if (1..=9).contains(&num) && num <= self.tabs.len() {
                    self.active_tab_id = Some(self.tabs[num - 1].id());
                    self.active_section = ActivitySection::Terminals;
                    self.hide_inactive_webviews(cx);
                    cx.notify();
                }
            }
        }
    }

    fn reload_active_webview(&self, cx: &mut Context<Self>) {
        #[cfg(feature = "webview")]
        if let Some(id) = self.active_tab_id {
            if let Some(WorkspaceTab::PanelWebView(p)) = self.tabs.iter().find(|t| t.id() == id) {
                if let Some(ref wv) = p.webview {
                    wv.update(cx, |v, _| {
                        let _ = v.raw().reload();
                    });
                }
            }
        }
        #[cfg(not(feature = "webview"))]
        let _ = cx;
    }

    pub fn webview_find_in_page(&self, tab_id: Uuid, backwards: bool, cx: &mut Context<Self>) {
        #[cfg(feature = "webview")]
        {
            let query = self.wv_find_input.read(cx).value().to_string();
            if query.is_empty() {
                return;
            }
            if let Some(WorkspaceTab::PanelWebView(p)) = self.tabs.iter().find(|t| t.id() == tab_id)
            {
                if let Some(ref wv) = p.webview {
                    let escaped = query
                        .replace('\\', "\\\\")
                        .replace('"', "\\\"")
                        .replace('\r', "")
                        .replace('\n', "\\n");
                    let back = if backwards { "true" } else { "false" };
                    let js = format!("window.find(\"{escaped}\", false, {back}, true, false, false, false);");
                    wv.update(cx, |v, _| {
                        let _ = v.raw().evaluate_script(&js);
                    });
                }
            }
        }
        #[cfg(not(feature = "webview"))]
        let _ = (tab_id, backwards, cx);
    }

    pub fn webview_adjust_zoom(&mut self, tab_id: Uuid, delta: Option<f64>, cx: &mut Context<Self>) {
        #[cfg(feature = "webview")]
        if let Some(WorkspaceTab::PanelWebView(p)) =
            self.tabs.iter_mut().find(|t| t.id() == tab_id)
        {
            p.zoom = match delta {
                Some(d) => (p.zoom + d).clamp(0.5, 2.5),
                None => 1.0,
            };
            let z = p.zoom;
            if let Some(ref wv) = p.webview {
                wv.update(cx, |v, _| {
                    let _ = v.set_zoom(z);
                });
            }
            cx.notify();
        }
        #[cfg(not(feature = "webview"))]
        let _ = (tab_id, delta, cx);
    }

    // -------------------------------------------------------------------------
    // Panel CRUD, Groups, Import/Export & One-Click Install Actions
    // -------------------------------------------------------------------------

    pub fn reset_panel_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_panel_id = 0;
        self.panel_form_auth_type = PanelAuthType::Api;
        self.panel_form_group_id = 0;
        self.panel_form_proxy_id = 0;
        self.pf_title.update(cx, |s, cx| s.set_value("", window, cx));
        self.pf_url.update(cx, |s, cx| s.set_value("", window, cx));
        self.pf_token.update(cx, |s, cx| s.set_value("", window, cx));
        self.pf_user.update(cx, |s, cx| s.set_value("", window, cx));
        self.pf_pass.update(cx, |s, cx| s.set_value("", window, cx));
    }

    pub fn begin_edit_panel(&mut self, p: PanelInfo, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_panel_id = p.panel_id;
        self.panel_form_auth_type = p.auth_type;
        self.panel_form_group_id = p.group_id;
        self.panel_form_proxy_id = p.proxy_id;
        self.pf_title
            .update(cx, |s, cx| s.set_value(p.title, window, cx));
        self.pf_url
            .update(cx, |s, cx| s.set_value(p.url, window, cx));
        self.pf_token
            .update(cx, |s, cx| s.set_value(p.api_token, window, cx));
        self.pf_user
            .update(cx, |s, cx| s.set_value(p.username, window, cx));
        self.pf_pass
            .update(cx, |s, cx| s.set_value(p.password, window, cx));
        self.show_add_panel_form = true;
        cx.notify();
    }

    pub fn save_panel_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.pf_title.read(cx).value().trim().to_string();
        let url = self.pf_url.read(cx).value().trim().to_string();
        if url.is_empty() {
            self.set_status("面板地址不能为空", cx);
            return;
        }
        let existing = if self.editing_panel_id > 0 {
            self.services
                .db
                .get_panel(self.editing_panel_id)
                .ok()
                .flatten()
        } else {
            None
        };
        let mut info = existing.unwrap_or_default();
        info.panel_id = self.editing_panel_id;
        info.group_id = self.panel_form_group_id;
        info.proxy_id = self.panel_form_proxy_id;
        info.title = if title.is_empty() { url.clone() } else { title };
        info.url = url;
        info.auth_type = self.panel_form_auth_type;
        info.api_token = self.pf_token.read(cx).value().trim().to_string();
        info.username = self.pf_user.read(cx).value().trim().to_string();
        info.password = self.pf_pass.read(cx).value().to_string();

        match self.services.db.upsert_panel(&info) {
            Ok(saved_id) => {
                self.panels = self.services.db.list_panels(None, None).unwrap_or_default();
                let updated = self.editing_panel_id > 0;
                self.reset_panel_form(window, cx);
                self.show_add_panel_form = false;
                self.poll_single_panel_load(saved_id, cx);
                self.set_status(if updated { "面板信息已更新" } else { "面板已保存" }, cx);
            }
            Err(e) => self.set_status(format!("保存面板失败: {e}"), cx),
        }
    }

    pub fn toggle_panel_pin(&mut self, panel_id: i64, cx: &mut Context<Self>) {
        let currently_pinned = self
            .panels
            .iter()
            .find(|p| p.panel_id == panel_id)
            .map(|p| p.common_use > 0)
            .unwrap_or(false);
        let next = !currently_pinned;
        if let Err(e) = self.services.db.set_panel_common_use(panel_id, next) {
            self.set_status(format!("更新置顶状态失败: {e}"), cx);
            return;
        }
        self.panels = self.services.db.list_panels(None, None).unwrap_or_default();
        self.set_status(if next { "已置顶常用面板" } else { "已取消置顶" }, cx);
    }

    pub fn poll_single_panel_load(&mut self, panel_id: i64, cx: &mut Context<Self>) {
        let Some(panel) = self.panels.iter().find(|p| p.panel_id == panel_id).cloned() else {
            return;
        };
        let title = panel.title.clone();
        let services = self.services.clone();
        cx.spawn(async move |this, cx| {
            let tokio = services.tokio.clone();
            let snapshot = tokio
                .spawn(async move {
                    let proxy = services.db.get_proxy(panel.proxy_id).ok().flatten();
                    match PanelClient::build(proxy.as_ref(), Duration::from_secs(6)) {
                        Ok(client) => client.get_network_load(&panel).await,
                        Err(e) => PanelLoadSnapshot {
                            panel_id: panel.panel_id,
                            online: false,
                            error_msg: Some(e.to_string()),
                            updated_at: chrono::Utc::now().timestamp(),
                            ..Default::default()
                        },
                    }
                })
                .await
                .ok();
            let _ = this.update(cx, |ws, cx| {
                if let Some(snap) = snapshot {
                    let ok = snap.online;
                    ws.panel_loads.insert(panel_id, snap);
                    ws.set_status(
                        format!(
                            "面板「{title}」检测完成 · {}",
                            if ok { "在线" } else { "连接异常" }
                        ),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub fn delete_panel(&mut self, panel_id: i64, cx: &mut Context<Self>) {
        let _ = self.services.db.delete_panel(panel_id);
        self.panels = self.services.db.list_panels(None, None).unwrap_or_default();
        self.panel_loads.remove(&panel_id);
        let gw = self.services.gateway.clone();
        self.services.tokio.spawn(async move {
            gw.close_panel(panel_id).await;
        });
        self.set_status("已删除面板", cx);
    }

    pub fn create_panel_group_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.new_panel_group_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            return;
        }
        let _ = self.services.db.create_panel_group(&name);
        self.panel_groups = self.services.db.list_panel_groups().unwrap_or_default();
        self.new_panel_group_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.set_status(format!("已创建面板分组「{name}」"), cx);
    }

    pub fn delete_panel_group_action(&mut self, gid: i64, cx: &mut Context<Self>) {
        let _ = self.services.db.delete_panel_group(gid);
        if self.selected_panel_group == gid {
            self.selected_panel_group = -1;
        }
        self.panel_groups = self.services.db.list_panel_groups().unwrap_or_default();
        self.panels = self.services.db.list_panels(None, None).unwrap_or_default();
        self.set_status("已删除面板分组（所属面板移至默认分组）", cx);
    }

    /// Opens native OS file picker and imports panels (100% compatible with original `aaPanel/bt-client` `panel_import.json`).
    pub fn import_panels_with_dialog(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择要导入的面板备份文件 (panel_import.json)".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let read_res = std::fs::read_to_string(&path);
            let _ = this.update(cx, |ws, cx| match read_res {
                Ok(content) => match ws.services.db.import_panels_backup(&content) {
                    Ok(n) => {
                        ws.panel_groups = ws.services.db.list_panel_groups().unwrap_or_default();
                        ws.panels = ws.services.db.list_panels(None, None).unwrap_or_default();
                        ws.set_status(format!("成功导入 {n} 台宝塔面板 ({})", path.display()), cx);
                    }
                    Err(e) => ws.set_status(format!("导入失败，请确认文件为有效 bt-client 备份: {e}"), cx),
                },
                Err(e) => ws.set_status(format!("读取备份文件失败: {e}"), cx),
            });
        })
        .detach();
    }

    /// Opens native OS Save-As dialog and exports panels in `aaPanel/bt-client`-compatible encrypted `panel_import.json`.
    pub fn export_panels_with_dialog(&mut self, cx: &mut Context<Self>) {
        let enc = match self.services.db.export_panels_encrypted() {
            Ok(s) => s,
            Err(e) => {
                self.set_status(format!("导出加密失败: {e}"), cx);
                return;
            }
        };
        let default_dir = self.services.downloads_dir.clone();
        let rx = cx.prompt_for_new_path(&default_dir, Some("panel_import.json"));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(dest))) = rx.await else {
                return;
            };
            let write_res = std::fs::write(&dest, enc);
            let _ = this.update(cx, |ws, cx| match write_res {
                Ok(_) => ws.set_status(format!("已导出面板加密备份至 {}", dest.display()), cx),
                Err(e) => ws.set_status(format!("保存备份失败: {e}"), cx),
            });
        })
        .detach();
    }

    pub fn load_install_scripts_if_empty(&mut self, cx: &mut Context<Self>) {
        if !self.install_scripts.is_empty() {
            return;
        }
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let scripts = tokio
                .spawn(async move {
                    PanelClient::build(None, Duration::from_secs(6))
                        .map(|c| c)
                        .ok()
                })
                .await
                .ok()
                .flatten();
            let items = if let Some(client) = scripts {
                tokio
                    .spawn(async move { client.fetch_install_scripts().await })
                    .await
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let _ = this.update(cx, |ws, cx| {
                ws.install_scripts = items;
                if ws.install_selected_ssh_id.is_none() {
                    ws.install_selected_ssh_id = ws.ssh_hosts.first().map(|h| h.ssh_id);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn run_oneclick_panel_install(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ssh_id) = self.install_selected_ssh_id else {
            self.set_status("请先在上方选择目标 SSH 主机", cx);
            return;
        };
        let Some(script) = self.install_scripts.get(self.install_selected_script_idx).cloned() else {
            self.set_status("安装脚本列表加载中，请稍候", cx);
            return;
        };
        // Open live GPU SSH terminal and auto-dispatch the official install script once connected
        let cmd = format!("{}\r", script.command);
        self.open_ssh_terminal_tab_with_init_cmd(ssh_id, Some(cmd), window, cx);
        self.set_status(format!("已启动「{}」安装流程，完成后可一键开启面板 API 并绑定", script.name), cx);
    }

    pub fn auto_enable_panel_api_and_bind(&mut self, cx: &mut Context<Self>) {
        let Some(ssh_id) = self.install_selected_ssh_id else {
            self.set_status("请先选择已安装面板的 SSH 主机", cx);
            return;
        };
        let Some(host) = self.ssh_hosts.iter().find(|h| h.ssh_id == ssh_id).cloned() else {
            return;
        };
        let panel_url_input = self
            .install_panel_url_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let panel_url = if panel_url_input.is_empty() {
            format!("https://{}:8888", host.host)
        } else {
            panel_url_input
        };
        self.set_status("正在通过 SFTP 自动开启 /www/server/panel/config/api.json ...", cx);
        let services = self.services.clone();

        cx.spawn(async move |this, cx| {
            let tokio = services.tokio.clone();
            let res = tokio
                .spawn(async move {
                    let proxy = services.db.get_proxy(host.proxy_id).ok().flatten();
                    let client = SshClient::connect(&host, proxy.as_ref()).await?;
                    let sftp = client.open_sftp().await?;
                    let token = sftp.enable_bt_panel_api().await?;
                    let _ = client.disconnect().await;
                    Ok::<_, bt_core::BtError>((host, token))
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Ssh(e.to_string())));

            let _ = this.update(cx, |ws, cx| match res {
                Ok((host, api_token)) => {
                    let _ = ws.services.db.upsert_panel(&PanelInfo {
                        title: format!("宝塔面板 ({})", host.title),
                        url: panel_url.clone(),
                        auth_type: PanelAuthType::Api,
                        api_token,
                        proxy_id: host.proxy_id,
                        ..Default::default()
                    });
                    ws.panels = ws.services.db.list_panels(None, None).unwrap_or_default();
                    ws.show_panel_install_form = false;
                    ws.set_status(format!("已自动开启 API 并绑定面板: {panel_url}"), cx);
                }
                Err(e) => ws.set_status(format!("自动开启面板 API 失败: {e}"), cx),
            });
        })
        .detach();
    }

    pub fn poll_all_panels_load(&mut self, cx: &mut Context<Self>) {
        let panels = self.panels.clone();
        if panels.is_empty() {
            return;
        }
        let services = self.services.clone();
        cx.spawn(async move |this, cx| {
            let tokio = services.tokio.clone();
            let snapshots: Vec<PanelLoadSnapshot> = tokio
                .spawn(async move {
                    let mut handles = Vec::with_capacity(panels.len());
                    for p in panels {
                        let proxy = services.db.get_proxy(p.proxy_id).ok().flatten();
                        handles.push(tokio::spawn(async move {
                            match PanelClient::build(proxy.as_ref(), Duration::from_secs(6)) {
                                Ok(client) => client.get_network_load(&p).await,
                                Err(e) => PanelLoadSnapshot {
                                    panel_id: p.panel_id,
                                    online: false,
                                    error_msg: Some(e.to_string()),
                                    updated_at: chrono::Utc::now().timestamp(),
                                    ..Default::default()
                                },
                            }
                        }));
                    }
                    let mut out = Vec::with_capacity(handles.len());
                    for h in handles {
                        if let Ok(s) = h.await {
                            out.push(s);
                        }
                    }
                    out
                })
                .await
                .unwrap_or_default();

            let _ = this.update(cx, |ws, cx| {
                let online = snapshots.iter().filter(|s| s.online).count();
                for s in snapshots {
                    ws.panel_loads.insert(s.panel_id, s);
                }
                ws.set_status(format!("负载已更新 · 在线 {online}/{}", ws.panels.len()), cx);
            });
        })
        .detach();
    }

    pub fn open_panel_tab(
        &mut self,
        panel_id: i64,
        external_browser: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.panels.iter().find(|p| p.panel_id == panel_id).cloned() else {
            return;
        };
        let use_external = external_browser || self.settings.prefer_external_browser_for_panel;
        self.set_status(format!("正在为「{}」建立本地反代网关...", panel.title), cx);

        let services = self.services.clone();
        let tab_id = Uuid::new_v4();
        let title: SharedString = panel.title.clone().into();
        let remote_url = panel.url.clone();

        if !use_external {
            #[cfg(feature = "webview")]
            let webview_entity = cx.new(|cx| {
                let builder = wry::WebViewBuilder::new();
                WebView::build(builder, window, cx).expect("failed to build gpui-webview")
            });

            self.tabs.push(WorkspaceTab::PanelWebView(PanelWebViewTab {
                id: tab_id,
                panel_id,
                title: title.clone(),
                remote_url: remote_url.clone(),
                local_url: String::new(),
                gateway_port: 0,
                #[cfg(feature = "webview")]
                webview: Some(webview_entity),
                find_open: false,
                zoom: 1.0,
                status_msg: "正在获取免密令牌并初始化本地反代...".into(),
            }));
            self.active_tab_id = Some(tab_id);
            self.active_section = ActivitySection::Terminals;
            if self.right_drawer_open && self.right_tool != RightToolSection::Downloads {
                self.right_drawer_open = false;
            }
            self.hide_inactive_webviews(cx);
            cx.notify();
        }

        cx.spawn(async move |this, cx| {
            let tokio = services.tokio.clone();
            let result: anyhow::Result<(u16, String)> = tokio
                .spawn(async move {
                    let proxy = services.db.get_proxy(panel.proxy_id).ok().flatten();
                    let client = PanelClient::build(proxy.as_ref(), Duration::from_secs(8))?;
                    let login_url = match client.get_tmp_login_url(&panel).await {
                        Ok(u) => u,
                        Err(e) => {
                            tracing::warn!("tmp_token fallback to panel url: {e}");
                            panel.url.clone()
                        }
                    };
                    let (addr, mapped_url) = services
                        .gateway
                        .ensure_panel(&panel, proxy, &login_url)
                        .await?;
                    Ok((addr.port(), mapped_url))
                })
                .await
                .unwrap_or_else(|e| Err(anyhow::anyhow!(e)));

            let _ = this.update(cx, |ws, cx| match result {
                Ok((port, mapped_url)) => {
                    if use_external {
                        let _ = open::that(&mapped_url);
                        ws.set_status(
                            format!("已在系统浏览器打开 (经本地反代 127.0.0.1:{port})"),
                            cx,
                        );
                    } else {
                        if let Some(WorkspaceTab::PanelWebView(tab)) =
                            ws.tabs.iter_mut().find(|t| t.id() == tab_id)
                        {
                            tab.gateway_port = port;
                            tab.local_url = mapped_url.clone();
                            tab.status_msg = format!("反代就绪 · 127.0.0.1:{port} -> {}", tab.remote_url);
                            #[cfg(feature = "webview")]
                            if let Some(ref wv) = tab.webview {
                                wv.update(cx, |view, _| {
                                    view.load_url(&mapped_url);
                                });
                            }
                        }
                        ws.set_status(format!("面板「{title}」已加载 (127.0.0.1:{port})"), cx);
                    }
                }
                Err(err) => {
                    if let Some(WorkspaceTab::PanelWebView(tab)) =
                        ws.tabs.iter_mut().find(|t| t.id() == tab_id)
                    {
                        tab.status_msg = format!("反代启动失败: {err}");
                    }
                    ws.set_status(format!("打开面板失败: {err}"), cx);
                }
            });
        })
        .detach();
    }

    // -------------------------------------------------------------------------
    // SSH / RDP Host CRUD, Groups, Test Connection & Backup Import/Export
    // -------------------------------------------------------------------------

    pub fn reset_ssh_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_ssh_id = 0;
        self.ssh_form_auth_type = SshAuthType::Password;
        self.ssh_form_is_windows = false;
        self.ssh_form_recording = false;
        self.ssh_form_group_id = 0;
        self.ssh_form_proxy_id = 0;
        self.ssh_test_status.clear();
        self.sf_title.update(cx, |s, cx| s.set_value("", window, cx));
        self.sf_host.update(cx, |s, cx| s.set_value("", window, cx));
        self.sf_port.update(cx, |s, cx| s.set_value("22", window, cx));
        self.sf_user.update(cx, |s, cx| s.set_value("root", window, cx));
        self.sf_password.update(cx, |s, cx| s.set_value("", window, cx));
        self.sf_private_key.update(cx, |s, cx| s.set_value("", window, cx));
    }

    pub fn begin_edit_ssh_host(&mut self, h: SshHostInfo, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_ssh_id = h.ssh_id;
        self.ssh_form_auth_type = h.auth_type;
        self.ssh_form_is_windows = h.os_type.eq_ignore_ascii_case("windows");
        self.ssh_form_recording = h.is_recording;
        self.ssh_form_group_id = h.group_id;
        self.ssh_form_proxy_id = h.proxy_id;
        self.ssh_test_status.clear();
        self.sf_title.update(cx, |s, cx| s.set_value(h.title, window, cx));
        self.sf_host.update(cx, |s, cx| s.set_value(h.host, window, cx));
        self.sf_port
            .update(cx, |s, cx| s.set_value(h.port.to_string(), window, cx));
        self.sf_user.update(cx, |s, cx| s.set_value(h.username, window, cx));
        self.sf_password
            .update(cx, |s, cx| s.set_value(h.password, window, cx));
        self.sf_private_key
            .update(cx, |s, cx| s.set_value(h.private_key, window, cx));
        self.show_add_ssh_form = true;
        cx.notify();
    }

    fn build_ssh_info_from_form(&self, cx: &gpui_kit::App) -> SshHostInfo {
        let host = self.sf_host.read(cx).value().trim().to_string();
        let title = self.sf_title.read(cx).value().trim().to_string();
        let default_port = if self.ssh_form_is_windows { 3389 } else { 22 };
        let port = self
            .sf_port
            .read(cx)
            .value()
            .trim()
            .parse::<u16>()
            .unwrap_or(default_port);
        let username = self.sf_user.read(cx).value().trim().to_string();
        SshHostInfo {
            ssh_id: self.editing_ssh_id,
            group_id: self.ssh_form_group_id,
            proxy_id: self.ssh_form_proxy_id,
            title: if title.is_empty() { host.clone() } else { title },
            host,
            port,
            auth_type: self.ssh_form_auth_type,
            username: if username.is_empty() {
                if self.ssh_form_is_windows {
                    "Administrator".into()
                } else {
                    "root".into()
                }
            } else {
                username
            },
            password: self.sf_password.read(cx).value().to_string(),
            private_key: self.sf_private_key.read(cx).value().to_string(),
            is_recording: self.ssh_form_recording,
            os_type: if self.ssh_form_is_windows {
                "Windows".into()
            } else {
                "Linux".into()
            },
            os_name: if self.ssh_form_is_windows {
                "Windows".into()
            } else {
                "Linux".into()
            },
            ..Default::default()
        }
    }

    pub fn save_ssh_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let info = self.build_ssh_info_from_form(cx);
        if info.host.is_empty() {
            self.set_status("主机地址不能为空", cx);
            return;
        }
        match self.services.db.upsert_ssh_host(&info) {
            Ok(_) => {
                self.ssh_hosts = self.services.db.list_ssh_hosts(None, None).unwrap_or_default();
                let updated = self.editing_ssh_id > 0;
                self.reset_ssh_form(window, cx);
                self.show_add_ssh_form = false;
                self.set_status(if updated { "主机已更新" } else { "主机已保存" }, cx);
            }
            Err(e) => self.set_status(format!("保存主机失败: {e}"), cx),
        }
    }

    pub fn test_ssh_form_connection(&mut self, cx: &mut Context<Self>) {
        let info = self.build_ssh_info_from_form(cx);
        if info.host.is_empty() {
            self.ssh_test_status = "请先填写主机地址".into();
            cx.notify();
            return;
        }
        self.ssh_test_status = "正在测试连接...".into();
        cx.notify();
        let services = self.services.clone();
        cx.spawn(async move |this, cx| {
            let tokio = services.tokio.clone();
            let res = tokio
                .spawn(async move {
                    let proxy = services.db.get_proxy(info.proxy_id).ok().flatten();
                    SshClient::test_connection(&info, proxy.as_ref()).await
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Ssh(e.to_string())));
            let _ = this.update(cx, |ws, cx| {
                ws.ssh_test_status = match res {
                    Ok((ms, banner)) => format!("连接成功 ({ms} ms · {banner})"),
                    Err(e) => format!("连接失败: {e}"),
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub fn create_ssh_group_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.new_ssh_group_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            return;
        }
        let _ = self.services.db.create_ssh_group(&name);
        self.ssh_groups = self.services.db.list_ssh_groups().unwrap_or_default();
        self.new_ssh_group_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.set_status(format!("已创建 SSH 分组「{name}」"), cx);
    }

    pub fn delete_ssh_group_action(&mut self, gid: i64, cx: &mut Context<Self>) {
        let _ = self.services.db.delete_ssh_group(gid);
        if self.selected_ssh_group == gid {
            self.selected_ssh_group = -1;
        }
        self.ssh_groups = self.services.db.list_ssh_groups().unwrap_or_default();
        self.ssh_hosts = self.services.db.list_ssh_hosts(None, None).unwrap_or_default();
        self.set_status("已删除 SSH 分组", cx);
    }

    /// Opens native OS Save-As dialog and exports SSH hosts in `aaPanel/bt-client`-compatible `ssh_import.json`.
    pub fn export_ssh_with_dialog(&mut self, cx: &mut Context<Self>) {
        let enc = match self.services.db.export_ssh_encrypted() {
            Ok(s) => s,
            Err(e) => {
                self.set_status(format!("导出 SSH 失败: {e}"), cx);
                return;
            }
        };
        let default_dir = self.services.downloads_dir.clone();
        let rx = cx.prompt_for_new_path(&default_dir, Some("ssh_import.json"));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(dest))) = rx.await else {
                return;
            };
            let write_res = std::fs::write(&dest, enc);
            let _ = this.update(cx, |ws, cx| match write_res {
                Ok(_) => ws.set_status(format!("已导出 SSH 加密备份至 {}", dest.display()), cx),
                Err(e) => ws.set_status(format!("保存 SSH 备份失败: {e}"), cx),
            });
        })
        .detach();
    }

    /// Opens native OS file picker and imports SSH hosts (100% compatible with original `aaPanel/bt-client` `ssh_import.json`).
    pub fn import_ssh_with_dialog(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择要导入的 SSH 备份文件 (ssh_import.json)".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let read_res = std::fs::read_to_string(&path);
            let _ = this.update(cx, |ws, cx| match read_res {
                Ok(content) => match ws.services.db.import_ssh_backup(&content) {
                    Ok(n) => {
                        ws.ssh_groups = ws.services.db.list_ssh_groups().unwrap_or_default();
                        ws.ssh_hosts = ws.services.db.list_ssh_hosts(None, None).unwrap_or_default();
                        ws.set_status(format!("成功导入 {n} 台 SSH 主机 ({})", path.display()), cx);
                    }
                    Err(e) => ws.set_status(format!("导入 SSH 备份失败: {e}"), cx),
                },
                Err(e) => ws.set_status(format!("读取 SSH 备份失败: {e}"), cx),
            });
        })
        .detach();
    }

    /// Opens native OS file picker to load a local OpenSSH private key (`.pem` / `id_rsa`) into the SSH form.
    pub fn pick_ssh_private_key_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择 OpenSSH 私钥文件 (.pem / id_rsa)".into()),
        });
        let key_input = self.sf_private_key.clone();
        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let content = std::fs::read_to_string(&path);
            let _ = win_handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |ws, cx| match content {
                    Ok(pem) => {
                        key_input.update(cx, |st, cx| st.set_value(pem, window, cx));
                        ws.set_status(format!("已载入私钥文件: {}", path.display()), cx);
                    }
                    Err(e) => ws.set_status(format!("读取私钥文件失败: {e}"), cx),
                });
            });
        })
        .detach();
    }

    pub fn delete_ssh_host(&mut self, ssh_id: i64, cx: &mut Context<Self>) {
        let _ = self.services.db.delete_ssh_host(ssh_id);
        self.ssh_hosts = self.services.db.list_ssh_hosts(None, None).unwrap_or_default();
        self.set_status("已删除主机", cx);
    }

    pub fn connect_host_action(&mut self, ssh_id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = self.ssh_hosts.iter().find(|h| h.ssh_id == ssh_id).cloned() else {
            return;
        };
        if host.os_type.eq_ignore_ascii_case("windows") {
            let mut opts = parse_mstsc_options(&host.mstsc_options);
            let custom = self.settings.rdp_custom_command.trim();
            if !custom.is_empty() {
                opts.custom_command = Some(custom.to_string());
            }
            match launch_rdp(&host, Some(opts)) {
                Ok(_) => self.set_status(format!("已启动 Windows RDP: {}:{}", host.host, host.port), cx),
                Err(e) => self.set_status(format!("启动 RDP 失败: {e}"), cx),
            }
            return;
        }
        self.open_ssh_terminal_tab_with_init_cmd(ssh_id, None, window, cx);
    }

    pub fn open_ssh_terminal_tab_with_init_cmd(
        &mut self,
        ssh_id: i64,
        init_cmd: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.ssh_hosts.iter().find(|h| h.ssh_id == ssh_id).cloned() else {
            return;
        };

        let tab_id = Uuid::new_v4();
        let tokio_handle = self.services.tokio.handle().clone();
        let event_bus = self.services.event_bus.clone();
        let dark = self.settings.dark_mode;
        let font_family = self.settings.terminal_font_family.clone();
        let font_size = self.settings.terminal_font_size;

        let term_view = cx.new(|cx| {
            let mut v = TerminalView::new(tokio_handle, event_bus, dark, font_family, font_size, cx);
            v.write_local_banner(
                &format!(
                    "\x1b[38;5;75m● SSH\x1b[0m \x1b[2m正在建立加密会话 {}@{}:{} ...\x1b[0m\r\n",
                    host.username, host.host, host.port
                ),
                cx,
            );
            v
        });
        term_view.update(cx, |v, cx| v.focus(window, cx));

        let host_label: SharedString = format!("{}@{}:{}", host.username, host.host, host.port).into();
        let title: SharedString = host.title.clone().into();

        // Subscribe to in-terminal `trzsz` (`trz`/`tsz`) and `ZMODEM` (`rz`/`sz`) transfer events
        let transfer_sub = cx.subscribe(&term_view, move |this, view, ev: &TransferEvent, cx| {
            this.handle_terminal_transfer_event(tab_id, view, ev, cx);
        });
        let action_sub =
            cx.subscribe(&term_view, move |this, _view, ev: &TerminalActionEvent, cx| {
                match *ev {
                    TerminalActionEvent::ToggleSearch => {
                        if let Some(WorkspaceTab::Terminal(tab)) =
                            this.tabs.iter_mut().find(|t| t.id() == tab_id)
                        {
                            tab.find_open = !tab.find_open;
                            if !tab.find_open {
                                tab.view.read(cx).emulator().clear_search();
                            }
                        }
                        cx.notify();
                    }
                    TerminalActionEvent::FontZoomDelta(d) => {
                        this.adjust_terminal_font(d as f32, cx);
                    }
                    TerminalActionEvent::FontZoomReset => {
                        this.reset_terminal_font_size(cx);
                    }
                }
            });

        self.tabs.push(WorkspaceTab::Terminal(TerminalTab {
            id: tab_id,
            ssh_id,
            title: title.clone(),
            host_label,
            view: term_view.clone(),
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
            connecting: true,
            connected: false,
            connect_latency_ms: None,
            find_open: false,
            cmd_bar_open: true,
            _transfer_sub: Some(transfer_sub),
            _action_sub: Some(action_sub),
        }));
        self.active_tab_id = Some(tab_id);
        self.active_section = ActivitySection::Terminals;
        self.right_drawer_open = true;
        self.hide_inactive_webviews(cx);
        self.set_status(format!("正在连接 SSH: {}...", host.title), cx);

        self.spawn_ssh_connect_for_tab(tab_id, host, init_cmd, cx);
    }

    pub fn reconnect_terminal_tab(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
        let (ssh_id, old_client, view) = match self.tabs.iter_mut().find(|t| t.id() == tab_id) {
            Some(WorkspaceTab::Terminal(tab)) => {
                tab.connecting = true;
                tab.connected = false;
                tab.connect_latency_ms = None;
                tab.sftp = None;
                tab.monitor = None;
                tab.sftp_status = "正在重新连接...".into();
                (tab.ssh_id, tab.ssh_client.take(), tab.view.clone())
            }
            _ => return,
        };
        if let Some(c) = old_client {
            self.services.tokio.spawn(async move {
                let _ = c.disconnect().await;
            });
        }
        let Some(host) = self.ssh_hosts.iter().find(|h| h.ssh_id == ssh_id).cloned() else {
            self.set_status("未找到原主机配置，无法重连", cx);
            return;
        };
        view.update(cx, |v, cx| {
            v.write_local_banner(
                &format!(
                    "\r\n\x1b[38;5;75m● SSH\x1b[0m \x1b[2m正在重新连接 {}@{}:{} ...\x1b[0m\r\n",
                    host.username, host.host, host.port
                ),
                cx,
            );
        });
        cx.notify();
        self.spawn_ssh_connect_for_tab(tab_id, host, None, cx);
    }

    fn spawn_ssh_connect_for_tab(
        &mut self,
        tab_id: Uuid,
        host: SshHostInfo,
        init_cmd: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(term_view) = self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => Some(tt.view.clone()),
            _ => None,
        }) else {
            return;
        };

        let services = self.services.clone();
        let auto_rec = host.is_recording;

        cx.spawn(async move |this, cx| {
            let tokio = services.tokio.clone();
            let connect_res = tokio
                .spawn(async move {
                    let t0 = std::time::Instant::now();
                    let proxy = services.db.get_proxy(host.proxy_id).ok().flatten();
                    let client = Arc::new(SshClient::connect(&host, proxy.as_ref()).await?);
                    let rtt_ms = t0.elapsed().as_millis() as u64;
                    let transport = client
                        .open_shell(
                            100,
                            30,
                            "xterm-256color",
                            services.event_bus.clone(),
                            services.registry.clone(),
                        )
                        .await?;
                    let sftp = client.open_sftp().await.ok();
                    let (root_entries, users) = match sftp {
                        Some(ref s) => (
                            s.list_dir("/").await.unwrap_or_default(),
                            s.get_user_group().await.unwrap_or_default(),
                        ),
                        None => (Vec::new(), Vec::new()),
                    };
                    Ok::<_, bt_core::BtError>((
                        client,
                        transport,
                        sftp,
                        root_entries,
                        users,
                        host,
                        rtt_ms,
                    ))
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Ssh(e.to_string())));

            let _ = this.update(cx, |ws, cx| match connect_res {
                Ok((client, transport, sftp, root_entries, users, host, rtt_ms)) => {
                    term_view.update(cx, |view, cx| {
                        view.attach_transport(transport, cx);
                        if let Some(cmd) = init_cmd {
                            view.send_bytes(cmd.into_bytes());
                        }
                    });
                    let mut should_start_rec = false;
                    if let Some(WorkspaceTab::Terminal(tab)) =
                        ws.tabs.iter_mut().find(|t| t.id() == tab_id)
                    {
                        tab.connecting = false;
                        tab.connected = true;
                        tab.connect_latency_ms = Some(rtt_ms);
                        tab.ssh_client = Some(client);
                        tab.monitor = sftp.as_ref().map(|s| HostMonitor::new(s.clone()));
                        tab.sftp = sftp;
                        tab.sftp_entries = root_entries;
                        tab.sftp_users = users;
                        tab.sftp_status = "SFTP 已连接".into();
                        should_start_rec = auto_rec && tab.recorder.is_none();
                    }
                    if should_start_rec {
                        ws.toggle_terminal_recording(tab_id, cx);
                    }
                    ws.sample_terminal_telemetry(tab_id, cx);
                    ws.set_status(
                        format!("SSH 已连接: {}@{} ({rtt_ms}ms)", host.username, host.host),
                        cx,
                    );
                }
                Err(err) => {
                    term_view.update(cx, |view, cx| {
                        view.write_local_banner(
                            &format!("\r\n\x1b[31m✖ 连接失败: {err}\x1b[0m\r\n"),
                            cx,
                        );
                    });
                    if let Some(WorkspaceTab::Terminal(tab)) =
                        ws.tabs.iter_mut().find(|t| t.id() == tab_id)
                    {
                        tab.connecting = false;
                        tab.connected = false;
                        tab.sftp_status = format!("连接失败: {err}");
                    }
                    ws.set_status(format!("SSH 连接失败: {err}"), cx);
                }
            });
        })
        .detach();
    }

    pub fn terminal_search_step(&mut self, tab_id: Uuid, backwards: bool, cx: &mut Context<Self>) {
        let query = self.term_find_input.read(cx).value().to_string();
        if let Some(WorkspaceTab::Terminal(tab)) = self.tabs.iter().find(|t| t.id() == tab_id) {
            let emu = tab.view.read(cx).emulator();
            let (cur, total) = if query.trim().is_empty() {
                emu.clear_search();
                (0, 0)
            } else {
                let _ = emu.set_search_query(&query);
                emu.step_search(backwards)
            };
            tab.view.update(cx, |_, cx| cx.notify());
            if total > 0 {
                self.set_status(format!("终端匹配 {cur}/{total}"), cx);
            } else if !query.trim().is_empty() {
                self.set_status("未在终端缓冲区中找到匹配项", cx);
            }
        }
    }

    pub fn dispatch_term_quick_cmd(
        &mut self,
        tab_id: Uuid,
        broadcast_all: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cmd = self.term_cmd_input.read(cx).value().trim().to_string();
        if cmd.is_empty() {
            return;
        }
        let payload = format!("{cmd}\r").into_bytes();
        let mut sent_cnt = 0usize;
        for tab in &self.tabs {
            if let WorkspaceTab::Terminal(tt) = tab {
                if broadcast_all || tt.id == tab_id {
                    tt.view.read(cx).send_bytes(payload.clone());
                    sent_cnt += 1;
                }
            }
        }
        self.term_cmd_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        if let Some(WorkspaceTab::Terminal(tt)) = self.tabs.iter().find(|t| t.id() == tab_id) {
            let v = tt.view.clone();
            v.update(cx, |view, cx| view.focus(window, cx));
        }
        if broadcast_all {
            self.set_status(format!("已向 {sent_cnt} 个终端广播执行命令"), cx);
        } else {
            cx.notify();
        }
    }

    pub fn reset_terminal_font_size(&mut self, cx: &mut Context<Self>) {
        self.settings.terminal_font_size = 14.0;
        let family = self.settings.terminal_font_family.clone();
        for tab in &self.tabs {
            match tab {
                WorkspaceTab::Terminal(t) => {
                    t.view.update(cx, |v, cx| v.set_font(family.clone(), 14.0, cx))
                }
                WorkspaceTab::Replay(r) => {
                    r.view.update(cx, |v, cx| v.set_font(family.clone(), 14.0, cx))
                }
                _ => {}
            }
        }
        let _ = self.services.db.save_settings(&self.settings);
        cx.notify();
    }

    pub fn set_terminal_font_family(&mut self, family: &str, cx: &mut Context<Self>) {
        self.settings.terminal_font_family = family.to_string();
        let size = self.settings.terminal_font_size;
        let fam = self.settings.terminal_font_family.clone();
        for tab in &self.tabs {
            match tab {
                WorkspaceTab::Terminal(t) => {
                    t.view.update(cx, |v, cx| v.set_font(fam.clone(), size, cx))
                }
                WorkspaceTab::Replay(r) => {
                    r.view.update(cx, |v, cx| v.set_font(fam.clone(), size, cx))
                }
                _ => {}
            }
        }
        let _ = self.services.db.save_settings(&self.settings);
        self.set_status(format!("已切换终端字体: {family}"), cx);
    }

    // -------------------------------------------------------------------------
    // Full SFTP File Operations (Navigate, Create File/Dir, Upload, Download, Rename, Chmod/Chown, Editor)
    // -------------------------------------------------------------------------

    pub fn sftp_navigate(&mut self, tab_id: Uuid, target_dir: String, cx: &mut Context<Self>) {
        let sftp = self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => tt.sftp.clone(),
            _ => None,
        });
        let Some(sftp) = sftp else { return };

        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let dir_clone = target_dir.clone();
            let res = tokio
                .spawn(async move { sftp.list_dir(&dir_clone).await })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));

            let _ = this.update(cx, |ws, cx| {
                if let Some(WorkspaceTab::Terminal(tab)) =
                    ws.tabs.iter_mut().find(|t| t.id() == tab_id)
                {
                    match res {
                        Ok(entries) => {
                            tab.sftp_path = target_dir;
                            tab.sftp_entries = entries;
                            tab.sftp_status = format!("共 {} 项", tab.sftp_entries.len());
                        }
                        Err(e) => tab.sftp_status = format!("读取失败: {e}"),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn sftp_create_entry(
        &mut self,
        tab_id: Uuid,
        is_dir: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.sftp_new_name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            return;
        }
        let (sftp, cur_dir) = match self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => Some((tt.sftp.clone(), tt.sftp_path.clone())),
            _ => None,
        }) {
            Some((Some(s), d)) => (s, d),
            _ => return,
        };
        let target = format!("{}/{}", cur_dir.trim_end_matches('/'), name.trim_start_matches('/'));
        self.sftp_new_name_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move {
                    if is_dir {
                        sftp.create_dir(&target).await
                    } else {
                        sftp.touch(&target).await
                    }
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));
            let _ = this.update(cx, |ws, cx| match res {
                Ok(_) => {
                    ws.set_status(if is_dir { "目录已创建" } else { "文件已创建" }, cx);
                    ws.sftp_navigate(tab_id, cur_dir, cx);
                }
                Err(e) => ws.set_status(format!("创建失败: {e}"), cx),
            });
        })
        .detach();
    }

    /// Handles `trzsz` (`trz`/`tsz`) and `ZMODEM` (`rz`/`sz`) triggers detected in the SSH PTY stream,
    /// presenting native OS file/folder pickers and streaming files cleanly without terminal garbage.
    fn handle_terminal_transfer_event(
        &mut self,
        tab_id: Uuid,
        view: Entity<TerminalView>,
        ev: &TransferEvent,
        cx: &mut Context<Self>,
    ) {
        let tokio = self.services.tokio.clone();
        match &ev.trigger {
            TransferTrigger::TrzszUpload { .. } => {
                let Some(transfer_rx) = ev.rx.lock().take() else {
                    return;
                };
                let Some(transport) = view.read(cx).transport() else {
                    view.read(cx).finish_transfer();
                    return;
                };
                self.set_status("检测到 trz 上传请求，请选择本地文件...", cx);
                let picker = cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: true,
                    prompt: Some("选择要通过 trzsz 上传到服务器的文件".into()),
                });
                cx.spawn(async move |this, cx| {
                    let chosen = match picker.await {
                        Ok(Ok(Some(paths))) => paths,
                        _ => Vec::new(),
                    };
                    if chosen.is_empty() {
                        let t_cancel = transport.clone();
                        let _ = tokio
                            .spawn(async move {
                                let _ = t_cancel.write_input(&trzsz_cancel_action_frame()).await;
                            })
                            .await;
                        let _ = this.update(cx, |ws, cx| {
                            view.update(cx, |v, cx| {
                                v.finish_transfer();
                                v.write_local_banner("\r\n\x1b[33m[trzsz] 已取消文件选择\x1b[0m\r\n", cx);
                            });
                            ws.set_status("已取消 trzsz 上传", cx);
                        });
                        return;
                    }
                    let tokio_send = tokio.handle().clone();
                    let t_send = transport.clone();
                    let res = tokio
                        .spawn(async move {
                            run_trzsz_upload(
                                chosen,
                                transfer_rx,
                                move |bytes| {
                                    let t = t_send.clone();
                                    tokio_send.spawn(async move {
                                        let _ = t.write_input(&bytes).await;
                                    });
                                    Ok(())
                                },
                                |_msg| {},
                            )
                            .await
                        })
                        .await
                        .unwrap_or_else(|e| Err(anyhow::anyhow!(e)));
                    let _ = this.update(cx, |ws, cx| {
                        view.update(cx, |v, cx| {
                            v.finish_transfer();
                            match &res {
                                Ok(msg) => v.write_local_banner(&format!("\r\n\x1b[32m[{msg}]\x1b[0m\r\n"), cx),
                                Err(e) => v.write_local_banner(&format!("\r\n\x1b[31m[trzsz 失败] {e}\x1b[0m\r\n"), cx),
                            }
                        });
                        match res {
                            Ok(msg) => ws.set_status(msg, cx),
                            Err(e) => ws.set_status(format!("trzsz 上传失败: {e}"), cx),
                        }
                    });
                })
                .detach();
            }
            TransferTrigger::TrzszDownload { .. } => {
                let Some(transfer_rx) = ev.rx.lock().take() else {
                    return;
                };
                let Some(transport) = view.read(cx).transport() else {
                    view.read(cx).finish_transfer();
                    return;
                };
                self.set_status("检测到 tsz 下载请求，请选择本地保存目录...", cx);
                let picker = cx.prompt_for_paths(PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: Some("选择 trzsz 下载保存目录".into()),
                });
                cx.spawn(async move |this, cx| {
                    let chosen_dir = match picker.await {
                        Ok(Ok(Some(paths))) => paths.into_iter().next(),
                        _ => None,
                    };
                    let Some(save_dir) = chosen_dir else {
                        let t_cancel = transport.clone();
                        let _ = tokio
                            .spawn(async move {
                                let _ = t_cancel.write_input(&trzsz_cancel_action_frame()).await;
                            })
                            .await;
                        let _ = this.update(cx, |ws, cx| {
                            view.update(cx, |v, cx| {
                                v.finish_transfer();
                                v.write_local_banner("\r\n\x1b[33m[trzsz] 已取消目录选择\x1b[0m\r\n", cx);
                            });
                            ws.set_status("已取消 trzsz 下载", cx);
                        });
                        return;
                    };
                    let tokio_send = tokio.handle().clone();
                    let t_send = transport.clone();
                    let res = tokio
                        .spawn(async move {
                            run_trzsz_download(
                                &save_dir,
                                transfer_rx,
                                move |bytes| {
                                    let t = t_send.clone();
                                    tokio_send.spawn(async move {
                                        let _ = t.write_input(&bytes).await;
                                    });
                                    Ok(())
                                },
                                |_msg| {},
                            )
                            .await
                        })
                        .await
                        .unwrap_or_else(|e| Err(anyhow::anyhow!(e)));
                    let _ = this.update(cx, |ws, cx| {
                        view.update(cx, |v, cx| {
                            v.finish_transfer();
                            match &res {
                                Ok(msg) => v.write_local_banner(&format!("\r\n\x1b[32m[{msg}]\x1b[0m\r\n"), cx),
                                Err(e) => v.write_local_banner(&format!("\r\n\x1b[31m[trzsz 失败] {e}\x1b[0m\r\n"), cx),
                            }
                        });
                        match res {
                            Ok(msg) => ws.set_status(msg, cx),
                            Err(e) => ws.set_status(format!("trzsz 下载失败: {e}"), cx),
                        }
                    });
                })
                .detach();
            }
            TransferTrigger::ZmodemUpload => {
                view.update(cx, |v, cx| {
                    v.write_local_banner(
                        "\r\n\x1b[36m[ZMODEM rz] 已通过内置 SFTP 桥接弹出文件选择框...\x1b[0m\r\n",
                        cx,
                    );
                });
                self.sftp_upload_with_dialog(tab_id, cx);
            }
            TransferTrigger::ZmodemDownload => {
                self.right_tool = RightToolSection::Sftp;
                self.right_drawer_open = true;
                view.update(cx, |v, cx| {
                    v.write_local_banner(
                        "\r\n\x1b[36m[ZMODEM sz] 已打开右侧 SFTP 面板供高速下载（或使用 tsz 原生协议传输）\x1b[0m\r\n",
                        cx,
                    );
                });
                self.set_status("检测到 sz 请求，已切换至 SFTP 面板（原生终端下载推荐使用 tsz）", cx);
            }
        }
    }

    /// Opens native OS multi-file picker and uploads all selected local files to the active SFTP directory.
    pub fn sftp_upload_with_dialog(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
        let (sftp, cur_dir) = match self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => Some((tt.sftp.clone(), tt.sftp_path.clone())),
            _ => None,
        }) {
            Some((Some(s), d)) => (s, d),
            _ => {
                self.set_status("当前终端 SFTP 通道尚未就绪", cx);
                return;
            }
        };
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(format!("选择要上传至 {cur_dir} 的本地文件").into()),
        });
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            if paths.is_empty() {
                return;
            }
            let count = paths.len();
            let _ = this.update(cx, |ws, cx| {
                ws.set_status(format!("正在通过 SFTP 上传 {count} 个文件至 {cur_dir}..."), cx);
            });
            let dir_for_upload = cur_dir.clone();
            let res = tokio
                .spawn(async move {
                    let mut total_bytes = 0u64;
                    let mut uploaded = 0usize;
                    for p in paths {
                        let fname = p
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("upload.bin");
                        let remote = format!("{}/{}", dir_for_upload.trim_end_matches('/'), fname);
                        let n = sftp.upload_file(&p, &remote).await?;
                        total_bytes += n as u64;
                        uploaded += 1;
                    }
                    Ok::<_, bt_core::BtError>((uploaded, total_bytes))
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));
            let _ = this.update(cx, |ws, cx| match res {
                Ok((n, bytes)) => {
                    ws.set_status(format!("SFTP 上传完成: {n} 个文件 ({bytes} B)"), cx);
                    ws.sftp_navigate(tab_id, cur_dir, cx);
                }
                Err(e) => ws.set_status(format!("SFTP 上传失败: {e}"), cx),
            });
        })
        .detach();
    }

    pub fn select_sftp_target(
        &mut self,
        full_path: String,
        mode_oct: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = full_path.rsplit('/').next().unwrap_or(&full_path).to_string();
        self.sftp_selected_target = Some(full_path);
        self.show_sftp_ops_panel = true;
        self.sftp_rename_input
            .update(cx, |s, cx| s.set_value(name, window, cx));
        self.sftp_chmod_input
            .update(cx, |s, cx| s.set_value(mode_oct, window, cx));
        cx.notify();
    }

    pub fn sftp_rename_entry(
        &mut self,
        tab_id: Uuid,
        old_path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let new_name = self.sftp_rename_input.read(cx).value().trim().to_string();
        if new_name.is_empty() {
            return;
        }
        let (sftp, cur_dir) = match self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => Some((tt.sftp.clone(), tt.sftp_path.clone())),
            _ => None,
        }) {
            Some((Some(s), d)) => (s, d),
            _ => return,
        };
        let parent = old_path.rsplit_once('/').map(|(p, _)| p).unwrap_or("");
        let new_path = format!("{}/{}", parent, new_name.trim_start_matches('/'));
        self.sftp_rename_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.sftp_selected_target = None;
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move { sftp.rename(&old_path, &new_path).await })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));
            let _ = this.update(cx, |ws, cx| match res {
                Ok(_) => {
                    ws.set_status("重命名成功", cx);
                    ws.sftp_navigate(tab_id, cur_dir, cx);
                }
                Err(e) => ws.set_status(format!("重命名失败: {e}"), cx),
            });
        })
        .detach();
    }

    pub fn sftp_apply_chmod_chown(
        &mut self,
        tab_id: Uuid,
        remote_path: String,
        cx: &mut Context<Self>,
    ) {
        let mode_str = self.sftp_chmod_input.read(cx).value().trim().to_string();
        let chown_str = self.sftp_chown_input.read(cx).value().trim().to_string();
        let Ok(mode) = u32::from_str_radix(&mode_str, 8) else {
            self.set_status("权限必须是八进制，如 755 或 644", cx);
            return;
        };
        let uid_gid = chown_str.split_once(':').and_then(|(u, g)| {
            Some((u.trim().parse::<u32>().ok()?, g.trim().parse::<u32>().ok()?))
        });

        let (sftp, cur_dir) = match self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => Some((tt.sftp.clone(), tt.sftp_path.clone())),
            _ => None,
        }) {
            Some((Some(s), d)) => (s, d),
            _ => return,
        };
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move {
                    sftp.chmod(&remote_path, mode).await?;
                    if let Some((uid, gid)) = uid_gid {
                        sftp.chown(&remote_path, uid, gid).await?;
                    }
                    Ok::<_, bt_core::BtError>(())
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));
            let _ = this.update(cx, |ws, cx| match res {
                Ok(_) => {
                    ws.set_status("权限/属主修改成功", cx);
                    ws.sftp_navigate(tab_id, cur_dir, cx);
                }
                Err(e) => ws.set_status(format!("修改权限失败: {e}"), cx),
            });
        })
        .detach();
    }

    /// Opens native OS Save-As dialog and downloads the remote SFTP file to the chosen path.
    pub fn sftp_download_with_dialog(
        &mut self,
        tab_id: Uuid,
        remote_path: String,
        cx: &mut Context<Self>,
    ) {
        let sftp = self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => tt.sftp.clone(),
            _ => None,
        });
        let Some(sftp) = sftp else { return };
        let fname = remote_path.rsplit('/').next().unwrap_or("download.bin").to_string();
        let rx = cx.prompt_for_new_path(&self.services.downloads_dir, Some(&fname));
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(dest))) = rx.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                ws.set_status(format!("正在下载 {remote_path} -> {}...", dest.display()), cx);
            });
            let dest_clone = dest.clone();
            let res = tokio
                .spawn(async move { sftp.download_file(&remote_path, &dest_clone).await })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));
            let _ = this.update(cx, |ws, cx| match res {
                Ok(n) => ws.set_status(format!("下载完成 ({n} B) -> {}", dest.display()), cx),
                Err(e) => ws.set_status(format!("SFTP 下载失败: {e}"), cx),
            });
        })
        .detach();
    }

    pub fn sftp_delete_entry(
        &mut self,
        tab_id: Uuid,
        remote_path: String,
        is_dir: bool,
        cx: &mut Context<Self>,
    ) {
        let (sftp, cur_dir) = match self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => Some((tt.sftp.clone(), tt.sftp_path.clone())),
            _ => None,
        }) {
            Some((Some(s), d)) => (s, d),
            _ => return,
        };
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move {
                    if is_dir {
                        sftp.remove_dir(&remote_path).await
                    } else {
                        sftp.remove_file(&remote_path).await
                    }
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));
            let _ = this.update(cx, |ws, cx| match res {
                Ok(_) => {
                    ws.set_status("已删除远程条目", cx);
                    ws.sftp_navigate(tab_id, cur_dir, cx);
                }
                Err(e) => ws.set_status(format!("删除失败: {e}"), cx),
            });
        })
        .detach();
    }

    pub fn open_remote_file_editor(
        &mut self,
        tab_id: Uuid,
        remote_path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (ssh_id, sftp) = match self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => Some((tt.ssh_id, tt.sftp.clone())),
            _ => None,
        }) {
            Some((id, Some(s))) => (id, s),
            _ => return,
        };

        let lang = detect_language_from_path(&remote_path);
        let editor_state = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(lang)
                .line_number(true)
                .default_value("Loading remote file...")
        });

        let editor_tab_id = Uuid::new_v4();
        let filename = remote_path
            .rsplit('/')
            .next()
            .unwrap_or(&remote_path)
            .to_string();

        self.tabs.push(WorkspaceTab::RemoteEditor(RemoteEditorTab {
            id: editor_tab_id,
            ssh_id,
            remote_path: remote_path.clone(),
            title: filename.into(),
            editor: editor_state.clone(),
            sftp: sftp.clone(),
            status_msg: "正在加载...".into(),
        }));
        self.active_tab_id = Some(editor_tab_id);
        self.hide_inactive_webviews(cx);
        cx.notify();

        let tokio = self.services.tokio.clone();
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move { sftp.read_file_text(&remote_path).await })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));

            let _ = window_handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |ws, cx| {
                    match res {
                        Ok(content) => {
                            editor_state.update(cx, |ed, cx| ed.set_value(content, window, cx));
                            if let Some(WorkspaceTab::RemoteEditor(et)) =
                                ws.tabs.iter_mut().find(|t| t.id() == editor_tab_id)
                            {
                                et.status_msg = format!("语言: {lang} · 已加载");
                            }
                        }
                        Err(e) => {
                            if let Some(WorkspaceTab::RemoteEditor(et)) =
                                ws.tabs.iter_mut().find(|t| t.id() == editor_tab_id)
                            {
                                et.status_msg = format!("加载失败: {e}");
                            }
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    pub fn save_remote_editor_tab(&mut self, editor_tab_id: Uuid, cx: &mut Context<Self>) {
        let (sftp, path, content) = match self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::RemoteEditor(et) if et.id == editor_tab_id => {
                let text = et.editor.read(cx).value().to_string();
                Some((et.sftp.clone(), et.remote_path.clone(), text))
            }
            _ => None,
        }) {
            Some(v) => v,
            None => return,
        };
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move { sftp.write_file_bytes(&path, content.as_bytes()).await })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));
            let _ = this.update(cx, |ws, cx| {
                let mut status_toast: Option<String> = None;
                if let Some(WorkspaceTab::RemoteEditor(et)) =
                    ws.tabs.iter_mut().find(|t| t.id() == editor_tab_id)
                {
                    match res {
                        Ok(_) => {
                            et.status_msg =
                                format!("已保存 · {}", chrono::Local::now().format("%H:%M:%S"));
                            status_toast = Some(format!("远程文件已保存: {}", et.remote_path));
                        }
                        Err(e) => {
                            et.status_msg = format!("保存失败: {e}");
                            status_toast = Some(format!("保存远程文件失败: {e}"));
                        }
                    }
                }
                if let Some(msg) = status_toast {
                    ws.set_status(msg, cx);
                } else {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn sample_terminal_telemetry(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
        let (monitor, hostname) = match self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => {
                Some((tt.monitor.clone(), tt.title.to_string()))
            }
            _ => None,
        }) {
            Some((Some(m), h)) => (m, h),
            _ => return,
        };
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move { monitor.sample(&hostname).await })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));
            let _ = this.update(cx, |ws, cx| {
                if let Ok(telemetry) = res {
                    if let Some(WorkspaceTab::Terminal(tab)) =
                        ws.tabs.iter_mut().find(|t| t.id() == tab_id)
                    {
                        tab.telemetry = Some(telemetry);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn toggle_terminal_recording(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
        let Some(WorkspaceTab::Terminal(tab)) = self.tabs.iter_mut().find(|t| t.id() == tab_id) else {
            return;
        };
        if tab.recorder.is_some() {
            tab.recorder = None;
            tab.view.read(cx).emulator().set_recorder(None);
            if let Some(rid) = tab.active_record_id.take() {
                let _ = self
                    .services
                    .db
                    .finish_recording(rid, chrono::Utc::now().timestamp());
            }
            self.recordings = self.services.db.list_recordings(None).unwrap_or_default();
            self.set_status("已停止录像并保存", cx);
        } else {
            let sz = tab.view.read(cx).emulator().grid_size();
            match SessionRecorder::start(
                &self.services.recordings_dir,
                tab.ssh_id,
                sz.cols as u16,
                sz.rows as u16,
                Some(tab.title.to_string()),
            ) {
                Ok(rec) => {
                    let rec = Arc::new(rec);
                    let path_str = rec.path().to_string_lossy().into_owned();
                    let rid = self
                        .services
                        .db
                        .insert_recording(&ScreenRecording {
                            record_id: 0,
                            ssh_id: tab.ssh_id,
                            ssh_user: tab.host_label.to_string(),
                            start_time: chrono::Utc::now().timestamp(),
                            end_time: 0,
                            filename: path_str,
                        })
                        .ok();
                    tab.view.read(cx).emulator().set_recorder(Some(rec.clone()));
                    tab.recorder = Some(rec);
                    tab.active_record_id = rid;
                    self.recordings = self.services.db.list_recordings(None).unwrap_or_default();
                    self.set_status("已开始录制当前终端 (Asciicast v2)", cx);
                }
                Err(e) => self.set_status(format!("开启录像失败: {e}"), cx),
            }
        }
    }

    // -------------------------------------------------------------------------
    // Batch Operations Actions
    // -------------------------------------------------------------------------

    pub fn begin_edit_batch_script(
        &mut self,
        s: BatchScript,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editing_batch_script_id = s.script_id;
        self.bs_name.update(cx, |st, cx| st.set_value(s.name, window, cx));
        self.bs_cat.update(cx, |st, cx| st.set_value(s.category, window, cx));
        self.bs_content
            .update(cx, |st, cx| st.set_value(s.content, window, cx));
        self.show_batch_script_form = true;
        cx.notify();
    }

    pub fn save_batch_script(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.bs_name.read(cx).value().trim().to_string();
        let content = self.bs_content.read(cx).value().trim().to_string();
        if name.is_empty() || content.is_empty() {
            return;
        }
        let cat = self.bs_cat.read(cx).value().trim().to_string();
        let _ = self.services.db.upsert_batch_script(&BatchScript {
            script_id: self.editing_batch_script_id,
            name,
            category: if cat.is_empty() { "通用".into() } else { cat },
            content,
            created_at: 0,
        });
        self.editing_batch_script_id = 0;
        self.show_batch_script_form = false;
        self.batch_scripts = self.services.db.list_batch_scripts().unwrap_or_default();
        self.bs_name.update(cx, |st, cx| st.set_value("", window, cx));
        self.bs_content.update(cx, |st, cx| st.set_value("", window, cx));
        self.set_status("批量脚本已保存", cx);
    }

    pub fn delete_batch_script(&mut self, script_id: i64, cx: &mut Context<Self>) {
        let _ = self.services.db.delete_batch_script(script_id);
        self.batch_scripts = self.services.db.list_batch_scripts().unwrap_or_default();
        if self.selected_batch_script_id == Some(script_id) {
            self.selected_batch_script_id = self.batch_scripts.first().map(|s| s.script_id);
        }
        cx.notify();
    }

    pub fn run_selected_batch_script(&mut self, cx: &mut Context<Self>) {
        let Some(sid) = self.selected_batch_script_id else {
            self.set_status("请先在左侧选择一个脚本", cx);
            return;
        };
        let Some(script) = self.batch_scripts.iter().find(|s| s.script_id == sid).cloned() else {
            return;
        };
        let hosts: Vec<SshHostInfo> = self
            .ssh_hosts
            .iter()
            .filter(|h| self.batch_selected_hosts.contains(&h.ssh_id))
            .cloned()
            .collect();
        if hosts.is_empty() {
            self.set_status("请先勾选至少一台目标 SSH 主机", cx);
            return;
        }
        self.batch_running = true;
        self.batch_results.clear();
        self.set_status(
            format!("正在 {} 台主机上并发执行「{}」...", hosts.len(), script.name),
            cx,
        );

        let services = self.services.clone();
        cx.spawn(async move |this, cx| {
            let tokio = services.tokio.clone();
            let outputs = tokio
                .spawn(async move { execute_script_on_hosts(&services.db, &script, hosts).await })
                .await
                .unwrap_or_default();
            let _ = this.update(cx, |ws, cx| {
                let ok_cnt = outputs.iter().filter(|o| o.success).count();
                let total = outputs.len();
                ws.batch_running = false;
                ws.batch_results = outputs;
                ws.batch_records = ws.services.db.list_batch_records(50).unwrap_or_default();
                ws.set_status(format!("批量执行完成 · 成功 {ok_cnt}/{total}"), cx);
            });
        })
        .detach();
    }

    pub fn begin_edit_crontab(
        &mut self,
        c: BatchCrontab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editing_crontab_id = c.crontab_id;
        self.bc_name.update(cx, |st, cx| st.set_value(c.name, window, cx));
        self.bc_schedule
            .update(cx, |st, cx| st.set_value(c.schedule, window, cx));
        self.bc_command
            .update(cx, |st, cx| st.set_value(c.command, window, cx));
        self.show_batch_cron_form = true;
        cx.notify();
    }

    pub fn save_batch_crontab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.bc_name.read(cx).value().trim().to_string();
        let schedule = self.bc_schedule.read(cx).value().trim().to_string();
        let command = self.bc_command.read(cx).value().trim().to_string();
        if name.is_empty() || schedule.is_empty() || command.is_empty() {
            self.set_status("计划任务名称、Cron 表达式与命令均不能为空", cx);
            return;
        }
        let ids: Vec<String> = self
            .batch_selected_hosts
            .iter()
            .map(|id| id.to_string())
            .collect();
        let _ = self.services.db.upsert_batch_crontab(&BatchCrontab {
            crontab_id: self.editing_crontab_id,
            name,
            schedule,
            command,
            target_ssh_ids: ids.join(","),
            enabled: true,
            last_run_at: 0,
            created_at: 0,
        });
        self.editing_crontab_id = 0;
        self.show_batch_cron_form = false;
        self.batch_crontabs = self.services.db.list_batch_crontabs().unwrap_or_default();
        self.bc_name.update(cx, |st, cx| st.set_value("", window, cx));
        self.bc_command.update(cx, |st, cx| st.set_value("", window, cx));
        self.set_status("批量计划任务已保存", cx);
    }

    pub fn delete_batch_crontab(&mut self, crontab_id: i64, cx: &mut Context<Self>) {
        let _ = self.services.db.delete_batch_crontab(crontab_id);
        self.batch_crontabs = self.services.db.list_batch_crontabs().unwrap_or_default();
        cx.notify();
    }

    fn selected_batch_linux_hosts(&self) -> Vec<SshHostInfo> {
        self.ssh_hosts
            .iter()
            .filter(|h| {
                self.batch_selected_hosts.contains(&h.ssh_id)
                    && !h.os_type.eq_ignore_ascii_case("windows")
            })
            .cloned()
            .collect()
    }

    pub fn deploy_crontab_action(&mut self, crontab_id: i64, install: bool, cx: &mut Context<Self>) {
        let Some(cron) = self
            .batch_crontabs
            .iter()
            .find(|c| c.crontab_id == crontab_id)
            .cloned()
        else {
            return;
        };
        let hosts = self.selected_batch_linux_hosts();
        if hosts.is_empty() {
            self.set_status("请先在上方勾选至少一台 Linux 目标主机", cx);
            return;
        }
        self.batch_running = true;
        self.batch_results.clear();
        self.set_status(
            format!(
                "正在 {} 台主机上{}计划任务「{}」...",
                hosts.len(),
                if install { "同步写入" } else { "移除" },
                cron.name
            ),
            cx,
        );
        let services = self.services.clone();
        cx.spawn(async move |this, cx| {
            let tokio = services.tokio.clone();
            let outputs = tokio
                .spawn(async move { deploy_crontab_to_hosts(&services.db, &cron, hosts, install).await })
                .await
                .unwrap_or_default();
            let _ = this.update(cx, |ws, cx| {
                let ok_cnt = outputs.iter().filter(|o| o.success).count();
                let total = outputs.len();
                ws.batch_running = false;
                ws.batch_results = outputs;
                ws.batch_records = ws.services.db.list_batch_records(50).unwrap_or_default();
                ws.set_status(format!("计划任务同步完成 · 成功 {ok_cnt}/{total}"), cx);
            });
        })
        .detach();
    }

    pub fn run_crontab_now_action(&mut self, crontab_id: i64, cx: &mut Context<Self>) {
        let Some(cron) = self
            .batch_crontabs
            .iter()
            .find(|c| c.crontab_id == crontab_id)
            .cloned()
        else {
            return;
        };
        let hosts = self.selected_batch_linux_hosts();
        if hosts.is_empty() {
            self.set_status("请先在上方勾选至少一台 Linux 目标主机", cx);
            return;
        }
        self.batch_running = true;
        self.batch_results.clear();
        self.set_status(format!("正在 {} 台主机上立即触发「{}」...", hosts.len(), cron.name), cx);
        let services = self.services.clone();
        cx.spawn(async move |this, cx| {
            let tokio = services.tokio.clone();
            let outputs = tokio
                .spawn(async move { execute_crontab_now(&services.db, &cron, hosts).await })
                .await
                .unwrap_or_default();
            let _ = this.update(cx, |ws, cx| {
                let ok_cnt = outputs.iter().filter(|o| o.success).count();
                let total = outputs.len();
                ws.batch_running = false;
                ws.batch_results = outputs;
                ws.batch_crontabs = ws.services.db.list_batch_crontabs().unwrap_or_default();
                ws.batch_records = ws.services.db.list_batch_records(50).unwrap_or_default();
                ws.set_status(format!("计划任务立即执行完成 · 成功 {ok_cnt}/{total}"), cx);
            });
        })
        .detach();
    }

    pub fn save_batch_software(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.bsoft_name.read(cx).value().trim().to_string();
        let install_cmd = self.bsoft_install.read(cx).value().trim().to_string();
        if name.is_empty() || install_cmd.is_empty() {
            self.set_status("软件名称和安装命令不能为空", cx);
            return;
        }
        let cat = self.bsoft_cat.read(cx).value().trim().to_string();
        let check_cmd = self.bsoft_check.read(cx).value().trim().to_string();
        let uninstall_cmd = self.bsoft_uninstall.read(cx).value().trim().to_string();
        let _ = self.services.db.upsert_batch_software(&BatchSoftware {
            soft_id: 0,
            name,
            category: if cat.is_empty() { "自定义".into() } else { cat },
            version: "custom".into(),
            description: "用户自定义批量部署软件包".into(),
            check_cmd: if check_cmd.is_empty() { "true".into() } else { check_cmd },
            install_cmd,
            uninstall_cmd: if uninstall_cmd.is_empty() {
                "echo '未配置卸载命令'".into()
            } else {
                uninstall_cmd
            },
            created_at: 0,
        });
        self.show_batch_soft_form = false;
        self.batch_software = self.services.db.list_batch_software().unwrap_or_default();
        self.bsoft_name.update(cx, |s, cx| s.set_value("", window, cx));
        self.bsoft_check.update(cx, |s, cx| s.set_value("", window, cx));
        self.bsoft_install.update(cx, |s, cx| s.set_value("", window, cx));
        self.bsoft_uninstall.update(cx, |s, cx| s.set_value("", window, cx));
        self.set_status("自定义软件已加入批量软件库", cx);
    }

    pub fn delete_batch_software(&mut self, soft_id: i64, cx: &mut Context<Self>) {
        let _ = self.services.db.delete_batch_software(soft_id);
        self.batch_software = self.services.db.list_batch_software().unwrap_or_default();
        cx.notify();
    }

    pub fn run_software_action(
        &mut self,
        soft_id: i64,
        action: SoftwareAction,
        cx: &mut Context<Self>,
    ) {
        let Some(soft) = self
            .batch_software
            .iter()
            .find(|s| s.soft_id == soft_id)
            .cloned()
        else {
            return;
        };
        let hosts = self.selected_batch_linux_hosts();
        if hosts.is_empty() {
            self.set_status("请先在上方勾选至少一台 Linux 目标主机", cx);
            return;
        }
        self.batch_running = true;
        self.batch_results.clear();
        self.set_status(
            format!("正在 {} 台主机上{}「{}」...", hosts.len(), action.label(), soft.name),
            cx,
        );
        let services = self.services.clone();
        cx.spawn(async move |this, cx| {
            let tokio = services.tokio.clone();
            let outputs = tokio
                .spawn(async move { execute_software_action(&services.db, &soft, action, hosts).await })
                .await
                .unwrap_or_default();
            let _ = this.update(cx, |ws, cx| {
                let ok_cnt = outputs.iter().filter(|o| o.success).count();
                let total = outputs.len();
                ws.batch_running = false;
                ws.batch_results = outputs;
                ws.batch_records = ws.services.db.list_batch_records(50).unwrap_or_default();
                ws.set_status(format!("{}完成 · 成功 {ok_cnt}/{total}", action.label()), cx);
            });
        })
        .detach();
    }

    pub fn set_language_action(&mut self, code: &str, cx: &mut Context<Self>) {
        self.settings.language = code.to_string();
        self.i18n = I18nCatalog::load(code, &self.services.data_dir);
        let _ = self.services.db.save_settings(&self.settings);
        self.set_status(format!("已切换界面语言: {code}"), cx);
    }

    pub fn check_updates_action(&mut self, cx: &mut Context<Self>) {
        let feed = self.update_feed_input.read(cx).value().trim().to_string();
        self.settings.update_feed_url = feed.clone();
        let _ = self.services.db.save_settings(&self.settings);
        self.update_status = Some("正在检查最新版本...".into());
        self.update_release_url = None;
        cx.notify();
        let tokio = self.services.tokio.clone();
        let current = env!("CARGO_PKG_VERSION").to_string();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move { check_for_updates(&feed, &current).await })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::PanelApi(e.to_string())));
            let _ = this.update(cx, |ws, cx| {
                match res {
                    Ok(info) => {
                        ws.update_release_url = Some(info.release_url);
                        ws.update_status = Some(if info.has_update {
                            format!("发现新版本 v{} (当前 v{})", info.latest_version, info.current_version)
                        } else {
                            format!("当前已是最新或更高版本 (当前 v{}, 远端 v{})", info.current_version, info.latest_version)
                        });
                    }
                    Err(e) => {
                        ws.update_status = Some(format!("更新检查失败: {e}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn save_rdp_cmd_action(&mut self, cx: &mut Context<Self>) {
        self.settings.rdp_custom_command = self.rdp_cmd_input.read(cx).value().trim().to_string();
        let _ = self.services.db.save_settings(&self.settings);
        self.set_status("自定义 RDP 启动命令已保存", cx);
    }

    // -------------------------------------------------------------------------
    // Snippets, Proxies, Downloads, Recordings, Lock & Cloud Sync Actions
    // -------------------------------------------------------------------------

    pub fn begin_edit_snippet(
        &mut self,
        s: CommonShell,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editing_snippet_id = s.shell_id;
        self.snippet_title_input
            .update(cx, |st, cx| st.set_value(s.title, window, cx));
        self.snippet_cmd_input
            .update(cx, |st, cx| st.set_value(s.content, window, cx));
        cx.notify();
    }

    pub fn save_snippet_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.snippet_title_input.read(cx).value().trim().to_string();
        let content = self.snippet_cmd_input.read(cx).value().trim().to_string();
        if title.is_empty() || content.is_empty() {
            return;
        }
        let _ = self.services.db.upsert_common_shell(&CommonShell {
            shell_id: self.editing_snippet_id,
            title,
            content,
            total: 0,
            addtime: 0,
        });
        self.editing_snippet_id = 0;
        self.common_shells = self.services.db.list_common_shells().unwrap_or_default();
        self.snippet_title_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.snippet_cmd_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    pub fn delete_snippet(&mut self, shell_id: i64, cx: &mut Context<Self>) {
        let _ = self.services.db.delete_common_shell(shell_id);
        self.common_shells = self.services.db.list_common_shells().unwrap_or_default();
        cx.notify();
    }

    pub fn send_snippet_to_active_terminal(
        &mut self,
        shell_id: i64,
        cmd: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.active_tab_id {
            if let Some(WorkspaceTab::Terminal(tab)) = self.tabs.iter().find(|t| t.id() == id) {
                let mut payload = cmd.as_bytes().to_vec();
                payload.push(b'\r');
                tab.view.read(cx).send_bytes(payload);
                let _ = self.services.db.increment_shell_usage(shell_id);
                self.common_shells = self.services.db.list_common_shells().unwrap_or_default();
                self.set_status("命令已发送至当前终端", cx);
                return;
            }
        }
        self.set_status("请先选中一个活跃的 SSH 终端标签页", cx);
    }

    pub fn broadcast_snippet_to_all_terminals(
        &mut self,
        shell_id: i64,
        cmd: &str,
        cx: &mut Context<Self>,
    ) {
        let mut payload = cmd.as_bytes().to_vec();
        payload.push(b'\r');
        let mut sent = 0usize;
        for tab in &self.tabs {
            if let WorkspaceTab::Terminal(t) = tab {
                if t.connected {
                    t.view.read(cx).send_bytes(payload.clone());
                    sent += 1;
                }
            }
        }
        if sent > 0 {
            let _ = self.services.db.increment_shell_usage(shell_id);
            self.common_shells = self.services.db.list_common_shells().unwrap_or_default();
            self.set_status(format!("已广播命令至 {sent} 个活跃 SSH 终端"), cx);
        } else {
            self.set_status("当前没有已连接的 SSH 终端", cx);
        }
    }

    pub fn reset_proxy_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_proxy_id = 0;
        self.proxy_form_type = ProxyType::Socks5;
        self.px_name.update(cx, |s, cx| s.set_value("", window, cx));
        self.px_ip.update(cx, |s, cx| s.set_value("127.0.0.1", window, cx));
        self.px_port.update(cx, |s, cx| s.set_value("1080", window, cx));
        self.px_user.update(cx, |s, cx| s.set_value("", window, cx));
        self.px_pass.update(cx, |s, cx| s.set_value("", window, cx));
    }

    pub fn begin_edit_proxy(&mut self, p: ProxyInfo, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_proxy_id = p.proxy_id;
        self.proxy_form_type = p.proxy_type;
        self.px_name
            .update(cx, |s, cx| s.set_value(p.proxy_name, window, cx));
        self.px_ip
            .update(cx, |s, cx| s.set_value(p.proxy_ip, window, cx));
        self.px_port
            .update(cx, |s, cx| s.set_value(p.proxy_port.to_string(), window, cx));
        self.px_user
            .update(cx, |s, cx| s.set_value(p.proxy_username, window, cx));
        self.px_pass
            .update(cx, |s, cx| s.set_value(p.proxy_password, window, cx));
        cx.notify();
    }

    pub fn save_proxy_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ip = self.px_ip.read(cx).value().trim().to_string();
        if ip.is_empty() {
            return;
        }
        let name = self.px_name.read(cx).value().trim().to_string();
        let port = self
            .px_port
            .read(cx)
            .value()
            .trim()
            .parse::<u16>()
            .unwrap_or(1080);
        let _ = self.services.db.upsert_proxy(&ProxyInfo {
            proxy_id: self.editing_proxy_id,
            proxy_name: if name.is_empty() { format!("{ip}:{port}") } else { name },
            proxy_ip: ip,
            proxy_port: port,
            proxy_status: 0,
            proxy_type: self.proxy_form_type,
            proxy_username: self.px_user.read(cx).value().trim().to_string(),
            proxy_password: self.px_pass.read(cx).value().to_string(),
            addtime: 0,
            update_time: 0,
        });
        let updated = self.editing_proxy_id > 0;
        self.proxies = self.services.db.list_proxies().unwrap_or_default();
        self.reset_proxy_form(window, cx);
        self.set_status(if updated { "代理已更新" } else { "代理已保存" }, cx);
    }

    pub fn delete_proxy(&mut self, proxy_id: i64, cx: &mut Context<Self>) {
        let _ = self.services.db.delete_proxy(proxy_id);
        self.proxies = self.services.db.list_proxies().unwrap_or_default();
        self.proxy_latencies.remove(&proxy_id);
        cx.notify();
    }

    pub fn test_proxy(&mut self, proxy_id: i64, cx: &mut Context<Self>) {
        let Some(proxy) = self.proxies.iter().find(|p| p.proxy_id == proxy_id).cloned() else {
            return;
        };
        self.proxy_latencies.insert(proxy_id, "测速中...".into());
        cx.notify();
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move { test_proxy_connectivity(&proxy).await })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Proxy(e.to_string())));
            let _ = this.update(cx, |ws, cx| {
                let text = match res {
                    Ok(ms) => format!("可用 · {ms} ms"),
                    Err(e) => format!("失败: {e}"),
                };
                ws.proxy_latencies.insert(proxy_id, text);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn reload_panel_downloads(&mut self, cx: &mut Context<Self>) {
        self.panel_downloads = self.services.db.list_panel_downloads(30).unwrap_or_default();
        cx.notify();
    }

    pub fn delete_panel_download_action(&mut self, id: i64, cx: &mut Context<Self>) {
        let _ = self.services.db.delete_panel_download(id);
        self.reload_panel_downloads(cx);
    }

    pub fn reload_recordings(&mut self, cx: &mut Context<Self>) {
        self.recordings = self.services.db.list_recordings(None).unwrap_or_default();
        cx.notify();
    }

    pub fn delete_recording(&mut self, record_id: i64, cx: &mut Context<Self>) {
        if let Some(rec) = self.recordings.iter().find(|r| r.record_id == record_id) {
            let _ = std::fs::remove_file(&rec.filename);
        }
        let _ = self.services.db.delete_recording(record_id);
        self.reload_recordings(cx);
    }

    pub fn open_recording_replay_tab(
        &mut self,
        record_id: i64,
        path: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match CastRecording::load_from_path(&path) {
            Ok(cast) => {
                let tab_id = Uuid::new_v4();
                let tokio_handle = self.services.tokio.handle().clone();
                let bus = self.services.event_bus.clone();
                let dark = self.settings.dark_mode;
                let ff = self.settings.terminal_font_family.clone();
                let fs = self.settings.terminal_font_size;
                let view = cx.new(|cx| {
                    let mut v = TerminalView::new(tokio_handle, bus, dark, ff, fs, cx);
                    v.play_recording(cast, 1.5, cx);
                    v
                });
                self.tabs.push(WorkspaceTab::Replay(ReplayTab {
                    id: tab_id,
                    record_id,
                    title: format!("回放 #{record_id}").into(),
                    view,
                }));
                self.active_tab_id = Some(tab_id);
                self.active_section = ActivitySection::Terminals;
                self.hide_inactive_webviews(cx);
                self.set_status(format!("正在回放录像 #{record_id} (1.5x)"), cx);
            }
            Err(e) => self.set_status(format!("读取录像失败: {e}"), cx),
        }
    }

    pub fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.dark_mode = !self.settings.dark_mode;
        let dark = self.settings.dark_mode;
        Theme::change(
            if dark { ThemeMode::Dark } else { ThemeMode::Light },
            Some(window),
            cx,
        );
        for tab in &self.tabs {
            match tab {
                WorkspaceTab::Terminal(t) => t.view.update(cx, |v, cx| v.set_dark_mode(dark, cx)),
                WorkspaceTab::Replay(r) => r.view.update(cx, |v, cx| v.set_dark_mode(dark, cx)),
                _ => {}
            }
        }
        let _ = self.services.db.save_settings(&self.settings);
        cx.notify();
    }

    pub fn adjust_terminal_font(&mut self, delta: f32, cx: &mut Context<Self>) {
        self.settings.terminal_font_size = (self.settings.terminal_font_size + delta).clamp(10.0, 24.0);
        let size = self.settings.terminal_font_size;
        let family = self.settings.terminal_font_family.clone();
        for tab in &self.tabs {
            match tab {
                WorkspaceTab::Terminal(t) => t.view.update(cx, |v, cx| v.set_font(family.clone(), size, cx)),
                WorkspaceTab::Replay(r) => r.view.update(cx, |v, cx| v.set_font(family.clone(), size, cx)),
                _ => {}
            }
        }
        let _ = self.services.db.save_settings(&self.settings);
        cx.notify();
    }

    pub fn set_lock_password_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pwd = self.master_key_input.read(cx).value().to_string();
        match self.services.db.set_lock_password(&pwd) {
            Ok(_) => {
                self.master_key_input
                    .update(cx, |s, cx| s.set_value("", window, cx));
                self.reload_all_inventories(cx);
                self.set_status("锁屏密码已设置并完成全库 BTx: AES-128-ECB 重加密", cx);
            }
            Err(e) => self.set_status(format!("设置锁屏密码失败: {e}"), cx),
        }
    }

    pub fn clear_lock_password_action(&mut self, cx: &mut Context<Self>) {
        match self.services.db.clear_lock_password() {
            Ok(_) => {
                self.reload_all_inventories(cx);
                self.set_status("已取消锁屏并将凭据库解密保存", cx);
            }
            Err(e) => self.set_status(format!("取消锁屏失败: {e}"), cx),
        }
    }

    fn current_cloud_cfg(&self, cx: &gpui_kit::App) -> CloudSyncConfig {
        CloudSyncConfig {
            enabled: true,
            token: self.cloud_token_input.read(cx).value().trim().to_string(),
            secret_key: self.cloud_secret_input.read(cx).value().trim().to_string(),
            sync_password: self.cloud_sync_pwd_input.read(cx).value().to_string(),
            username: String::new(),
        }
    }

    pub fn save_cloud_sync_config(&mut self, cx: &mut Context<Self>) {
        let cfg = self.current_cloud_cfg(cx);
        let _ = self.services.db.save_cloud_sync(&cfg);
        self.set_status("云同步配置已保存", cx);
    }

    pub fn push_panels_cloud_action(&mut self, cx: &mut Context<Self>) {
        let cfg = self.current_cloud_cfg(cx);
        let _ = self.services.db.save_cloud_sync(&cfg);
        self.set_status("正在加密推送面板至宝塔云端...", cx);
        let services = self.services.clone();
        cx.spawn(async move |this, cx| {
            let tokio = services.tokio.clone();
            let res = tokio
                .spawn(async move {
                    let client = CloudSyncClient::new()?;
                    client.push_panels(&services.db, &cfg).await
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::PanelApi(e.to_string())));
            let _ = this.update(cx, |ws, cx| match res {
                Ok(n) => ws.set_status(format!("已加密推送 {n} 台面板至云端"), cx),
                Err(e) => ws.set_status(format!("云端推送失败: {e}"), cx),
            });
        })
        .detach();
    }

    pub fn pull_panels_cloud_action(&mut self, cx: &mut Context<Self>) {
        let cfg = self.current_cloud_cfg(cx);
        let _ = self.services.db.save_cloud_sync(&cfg);
        self.set_status("正在从宝塔云端拉取并解密面板...", cx);
        let services = self.services.clone();
        cx.spawn(async move |this, cx| {
            let tokio = services.tokio.clone();
            let res = tokio
                .spawn(async move {
                    let client = CloudSyncClient::new()?;
                    client.pull_panels(&services.db, &cfg).await
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::PanelApi(e.to_string())));
            let _ = this.update(cx, |ws, cx| match res {
                Ok(n) => {
                    ws.reload_all_inventories(cx);
                    ws.set_status(format!("云端拉取完成，新增 {n} 台面板"), cx);
                }
                Err(e) => ws.set_status(format!("云端拉取失败: {e}"), cx),
            });
        })
        .detach();
    }

    // -------------------------------------------------------------------------
    // Tab Management
    // -------------------------------------------------------------------------

    fn close_tab(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
        if let Some(pos) = self.tabs.iter().position(|t| t.id() == tab_id) {
            let removed = self.tabs.remove(pos);
            self.teardown_tab(removed, cx);
            if self.active_tab_id == Some(tab_id) {
                self.active_tab_id = self.tabs.last().map(WorkspaceTab::id);
            }
            self.hide_inactive_webviews(cx);
            cx.notify();
        }
    }

    fn close_other_tabs(&mut self, keep_id: Uuid, cx: &mut Context<Self>) {
        let mut kept = Vec::new();
        for tab in std::mem::take(&mut self.tabs) {
            if tab.id() == keep_id {
                kept.push(tab);
            } else {
                self.teardown_tab(tab, cx);
            }
        }
        self.tabs = kept;
        self.active_tab_id = self.tabs.first().map(WorkspaceTab::id);
        self.hide_inactive_webviews(cx);
        cx.notify();
    }

    fn close_all_tabs(&mut self, cx: &mut Context<Self>) {
        for tab in std::mem::take(&mut self.tabs) {
            self.teardown_tab(tab, cx);
        }
        self.active_tab_id = None;
        cx.notify();
    }

    fn teardown_tab(&self, removed: WorkspaceTab, cx: &mut Context<Self>) {
        match removed {
            WorkspaceTab::Terminal(t) => {
                if let Some(client) = t.ssh_client {
                    self.services.tokio.spawn(async move {
                        let _ = client.disconnect().await;
                    });
                }
                if let Some(rid) = t.active_record_id {
                    let _ = self
                        .services
                        .db
                        .finish_recording(rid, chrono::Utc::now().timestamp());
                }
            }
            WorkspaceTab::PanelWebView(p) => {
                #[cfg(feature = "webview")]
                if let Some(wv) = p.webview {
                    wv.update(cx, |v, _| v.hide());
                }
                let gw = self.services.gateway.clone();
                let pid = p.panel_id;
                self.services.tokio.spawn(async move {
                    gw.close_panel(pid).await;
                });
            }
            _ => {}
        }
    }

    fn hide_inactive_webviews(&self, cx: &mut Context<Self>) {
        #[cfg(feature = "webview")]
        {
            let show_stage = !self.locked && self.active_section == ActivitySection::Terminals;
            for tab in &self.tabs {
                if let WorkspaceTab::PanelWebView(p) = tab {
                    let visible = show_stage && self.active_tab_id == Some(p.id);
                    if let Some(ref wv) = p.webview {
                        wv.update(cx, |view, _| {
                            if visible {
                                view.show();
                            } else {
                                view.hide();
                            }
                        });
                    }
                }
            }
        }
        #[cfg(not(feature = "webview"))]
        let _ = cx;
    }

    // -------------------------------------------------------------------------
    // Top Chrome, Left/Right Activity Rails & Main Stage Renderers
    // -------------------------------------------------------------------------

    fn render_top_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let active_id = self.active_tab_id;
        let is_dark = self.settings.dark_mode;
        let has_tabs = !self.tabs.is_empty();
        let has_lock = self.services.db.has_lock_password();

        h_flex()
            .w_full()
            .h(px(36.0))
            .px_2()
            .bg(theme.title_bar)
            .border_b_1()
            .border_color(theme.border)
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .px_2()
                            .text_xs()
                            .font_bold()
                            .text_color(theme.foreground)
                            .child("BT-Native"),
                    )
                    .child(div().h(px(16.0)).w(px(1.0)).bg(theme.border))
                    .child(h_flex().gap_1().items_center().children(self.tabs.iter().map(|tab| {
                        let tid = tab.id();
                        let selected =
                            self.active_section == ActivitySection::Terminals && active_id == Some(tid);
                        let icon = match tab {
                            WorkspaceTab::Terminal(_) => IconName::Terminal,
                            WorkspaceTab::PanelWebView(_) => IconName::Globe,
                            WorkspaceTab::RemoteEditor(_) => IconName::Code,
                            WorkspaceTab::Replay(_) => IconName::Video,
                        };
                        h_flex()
                            .id(format!("tab-{tid}"))
                            .h(px(26.0))
                            .px_2()
                            .gap_1p5()
                            .rounded(px(4.0))
                            .items_center()
                            .bg(if selected { theme.tab_active } else { theme.tab })
                            .border_1()
                            .border_color(if selected { theme.primary } else { theme.border })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.active_section = ActivitySection::Terminals;
                                this.active_tab_id = Some(tid);
                                let is_panel = this
                                    .tabs
                                    .iter()
                                    .any(|t| t.id() == tid && matches!(t, WorkspaceTab::PanelWebView(_)));
                                if is_panel
                                    && this.right_drawer_open
                                    && this.right_tool != RightToolSection::Downloads
                                {
                                    this.right_drawer_open = false;
                                }
                                this.hide_inactive_webviews(cx);
                                cx.notify();
                            }))
                            .child(div().text_color(theme.muted_foreground).child(icon))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if selected {
                                        theme.tab_active_foreground
                                    } else {
                                        theme.tab_foreground
                                    })
                                    .child(tab.title()),
                            )
                            .child(
                                Button::new(format!("close-tab-{tid}"))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::X)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.close_tab(tid, cx);
                                    })),
                            )
                    }))),
            )
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .when(has_tabs, |el| {
                        el.when_some(active_id, |el2, aid| {
                            el2.child(
                                Button::new("top-close-other")
                                    .ghost()
                                    .xsmall()
                                    .label("关其他")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.close_other_tabs(aid, cx);
                                    })),
                            )
                        })
                        .child(
                            Button::new("top-close-all")
                                .ghost()
                                .xsmall()
                                .label("关全部")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.close_all_tabs(cx);
                                })),
                        )
                    })
                    .when(has_lock, |el| {
                        el.child(
                            Button::new("top-lock-btn")
                                .ghost()
                                .xsmall()
                                .icon(IconName::Lock)
                                .tooltip("立即锁屏")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.locked = true;
                                    this.hide_inactive_webviews(cx);
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        Button::new("top-theme-btn")
                            .ghost()
                            .xsmall()
                            .icon(if is_dark { IconName::Sun } else { IconName::Moon })
                            .tooltip("切换深浅主题")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_theme(window, cx);
                            })),
                    ),
            )
    }

    fn render_left_rail(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let active = self.active_section;

        let rail_btn = |id: &'static str,
                        icon: IconName,
                        tip: &'static str,
                        sec: ActivitySection,
                        cx: &mut Context<Self>| {
            let selected = active == sec;
            let btn = Button::new(id).small().icon(icon).tooltip(tip);
            let btn = if selected { btn.primary() } else { btn.ghost() };
            btn.on_click(cx.listener(move |this, _, _, cx| {
                if sec == ActivitySection::Terminals && this.active_section == ActivitySection::Terminals {
                    let on_panel_tab = this.active_tab_id.is_some_and(|aid| {
                        this.tabs
                            .iter()
                            .any(|t| t.id() == aid && matches!(t, WorkspaceTab::PanelWebView(_)))
                    });
                    if on_panel_tab {
                        // Switch away from embedded panel WebView back to SSH workspace & show host sidebar
                        this.active_tab_id = this
                            .tabs
                            .iter()
                            .find(|t| !matches!(t, WorkspaceTab::PanelWebView(_)))
                            .map(WorkspaceTab::id);
                        this.ssh_sidebar_open = true;
                    } else {
                        this.ssh_sidebar_open = !this.ssh_sidebar_open;
                    }
                } else {
                    this.active_section = sec;
                }
                this.hide_inactive_webviews(cx);
                cx.notify();
            }))
        };

        v_flex()
            .w(px(44.0))
            .h_full()
            .py_2()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .justify_between()
            .items_center()
            .child(
                v_flex()
                    .gap_1p5()
                    .items_center()
                    .child(rail_btn("rail-panels", IconName::Server, "宝塔面板多机管理", ActivitySection::Panels, cx))
                    .child(rail_btn("rail-terms", IconName::Terminal, "SSH / RDP 终端与面板工作区", ActivitySection::Terminals, cx))
                    .child(rail_btn("rail-batch", IconName::Layers, "多机批量运维 (并发脚本)", ActivitySection::Batch, cx))
                    .child(rail_btn("rail-proxies", IconName::Shield, "代理池与本地 SOCKS5", ActivitySection::Proxies, cx))
                    .child(rail_btn("rail-recs", IconName::Video, "录像审计与回放", ActivitySection::Recordings, cx)),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .items_center()
                    .child(rail_btn("rail-exts", IconName::Sparkles, "OxideTerm 扩展槽", ActivitySection::Extensions, cx))
                    .child(rail_btn("rail-settings", IconName::Settings, "设置 · 锁屏加密 · 云同步", ActivitySection::Settings, cx)),
            )
    }

    fn render_right_rail_strip(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let active = self.right_tool;
        let open = self.right_drawer_open;

        let tool_btn = |id: &'static str,
                        icon: IconName,
                        tip: &'static str,
                        tool: RightToolSection,
                        cx: &mut Context<Self>| {
            let selected = open && active == tool;
            let btn = Button::new(id).small().icon(icon).tooltip(tip);
            let btn = if selected { btn.primary() } else { btn.ghost() };
            btn.on_click(cx.listener(move |this, _, _, cx| {
                if this.right_drawer_open && this.right_tool == tool {
                    this.right_drawer_open = false;
                } else {
                    this.right_tool = tool;
                    this.right_drawer_open = true;
                    if tool == RightToolSection::Downloads {
                        this.reload_panel_downloads(cx);
                    }
                }
                cx.notify();
            }))
        };

        v_flex()
            .w(px(42.0))
            .h_full()
            .py_2()
            .gap_1p5()
            .bg(theme.sidebar)
            .border_l_1()
            .border_color(theme.border)
            .items_center()
            .child(tool_btn("rt-sftp", IconName::FolderOpen, "SFTP 文件管理器", RightToolSection::Sftp, cx))
            .child(tool_btn("rt-mon", IconName::Activity, "主机实时监控", RightToolSection::Monitor, cx))
            .child(tool_btn("rt-snip", IconName::Command, "快捷命令 & 广播", RightToolSection::Snippets, cx))
            .child(tool_btn("rt-rec", IconName::Video, "会话录像", RightToolSection::Recording, cx))
            .child(tool_btn("rt-dl", IconName::Download, "面板下载管理器", RightToolSection::Downloads, cx))
    }

    fn render_terminal_tab_stage(
        &mut self,
        tab_id: Uuid,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let Some(WorkspaceTab::Terminal(t)) = self.tabs.iter().find(|t| t.id() == tab_id) else {
            return div().size_full().into_any_element();
        };

        let view = t.view.clone();
        let title = t.title.clone();
        let host_label = t.host_label.to_string();
        let connecting = t.connecting;
        let connected = t.connected;
        let rtt_ms = t.connect_latency_ms;
        let find_open = t.find_open;
        let cmd_bar_open = t.cmd_bar_open;
        let recording = t.recorder.is_some();
        let telemetry = t.telemetry.clone();

        let (emu, resolved_font, font_px) = {
            let v = view.read(cx);
            (v.emulator(), v.resolved_font_family(), v.font_size())
        };
        let grid_sz = emu.grid_size();
        let osc_cwd = emu.last_cwd();
        let display_offset = emu.snapshot().display_offset;
        let (match_cur, match_total) = emu.search_status();

        let open_term_count = self
            .tabs
            .iter()
            .filter(|tab| matches!(tab, WorkspaceTab::Terminal(_)))
            .count();

        let header = self.render_terminal_header_bar(
            tab_id,
            &title,
            &host_label,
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
            find_open,
            cmd_bar_open,
            telemetry.as_ref(),
            cx,
        );

        v_flex()
            .size_full()
            .overflow_hidden()
            .child(header)
            .when(find_open, |el| {
                el.child(self.render_terminal_find_bar(tab_id, match_cur, match_total, cx))
            })
            .child(div().flex_1().w_full().overflow_hidden().child(view))
            .when(cmd_bar_open, |el| {
                el.child(self.render_terminal_cmd_bar(tab_id, open_term_count, cx))
            })
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_terminal_header_bar(
        &self,
        tab_id: Uuid,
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
        find_open: bool,
        cmd_bar_open: bool,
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
            .bg(theme.secondary)
            .border_b_1()
            .border_color(theme.border)
            .justify_between()
            .items_center()
            .gap_2()
            .overflow_hidden()
            // Left: Sidebar toggle + Session status + Host + RTT + Grid + Live Telemetry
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
                            .tooltip(if self.ssh_sidebar_open {
                                "折叠 SSH 主机列表 (Ctrl+Shift+B)"
                            } else {
                                "展开 SSH 主机列表 (Ctrl+Shift+B)"
                            })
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
                        el.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(3.0))
                                .bg(theme.background)
                                .font_family(mono.clone())
                                .text_xs()
                                .text_color(theme.info)
                                .truncate()
                                .child(osc_cwd.to_string()),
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
                                .border_color(theme.border.opacity(0.7))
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
                                .label(format!("回滚 -{display_offset} 行"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Some(WorkspaceTab::Terminal(tab)) =
                                        this.tabs.iter().find(|t| t.id() == tab_id)
                                    {
                                        tab.view.read(cx).emulator().scroll_to_bottom();
                                        let v = tab.view.clone();
                                        v.update(cx, |view, cx| {
                                            view.focus(window, cx);
                                            cx.notify();
                                        });
                                    }
                                })),
                        )
                    }),
            )
            // Right: OxideTerm Terminal Controls
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .items_center()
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
                                        tab.view.read(cx).emulator().clear_search();
                                        tab.view.update(cx, |_, cx| cx.notify());
                                    }
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(format!("term-paste-{tab_id}"))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Copy)
                            .label("粘贴")
                            .tooltip("粘贴剪贴板内容 (支持 Bracketed Paste)")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(text) =
                                    cx.read_from_clipboard().and_then(|c| c.text())
                                {
                                    if let Some(WorkspaceTab::Terminal(tab)) =
                                        this.tabs.iter().find(|t| t.id() == tab_id)
                                    {
                                        tab.view.read(cx).send_paste_text(&text);
                                        let v = tab.view.clone();
                                        v.update(cx, |view, cx| view.focus(window, cx));
                                    }
                                }
                            })),
                    )
                    .child(
                        Button::new(format!("term-clear-{tab_id}"))
                            .ghost()
                            .xsmall()
                            .label("清屏")
                            .tooltip("清空当前屏幕")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(WorkspaceTab::Terminal(tab)) =
                                    this.tabs.iter().find(|t| t.id() == tab_id)
                                {
                                    tab.view.read(cx).emulator().clear_screen();
                                    let v = tab.view.clone();
                                    v.update(cx, |view, cx| {
                                        view.focus(window, cx);
                                        cx.notify();
                                    });
                                }
                            })),
                    )
                    .child(
                        Button::new(format!("term-reconn-{tab_id}"))
                            .outline()
                            .xsmall()
                            .icon(IconName::RefreshCw)
                            .label("重连")
                            .tooltip("在当前标签页重新建立 SSH 与 SFTP 会话")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.reconnect_terminal_tab(tab_id, cx);
                            })),
                    )
                    .child(
                        Button::new(format!("term-font-dec-{tab_id}"))
                            .ghost()
                            .xsmall()
                            .label("-")
                            .tooltip("缩小终端字号 (Ctrl+-)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.adjust_terminal_font(-1.0, cx);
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
                    .child(
                        Button::new(format!("term-font-inc-{tab_id}"))
                            .ghost()
                            .xsmall()
                            .label("+")
                            .tooltip("放大终端字号 (Ctrl+=)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.adjust_terminal_font(1.0, cx);
                            })),
                    )
                    .child(
                        Button::new(format!("term-rec-btn-{tab_id}"))
                            .xsmall()
                            .when(recording, |b| b.primary())
                            .when(!recording, |b| b.ghost())
                            .icon(IconName::Video)
                            .label(if recording { "录制中" } else { "录像" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_terminal_recording(tab_id, cx);
                            })),
                    )
                    .child(
                        Button::new(format!("term-cmdbar-btn-{tab_id}"))
                            .xsmall()
                            .when(cmd_bar_open, |b| b.primary())
                            .when(!cmd_bar_open, |b| b.ghost())
                            .icon(IconName::Terminal)
                            .tooltip("显示/隐藏底部快捷命令与多机广播栏")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(WorkspaceTab::Terminal(tab)) =
                                    this.tabs.iter_mut().find(|t| t.id() == tab_id)
                                {
                                    tab.cmd_bar_open = !tab.cmd_bar_open;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(format!("term-sftp-btn-{tab_id}"))
                            .outline()
                            .xsmall()
                            .icon(IconName::FolderOpen)
                            .label("SFTP")
                            .on_click(cx.listener(|this, _, _, cx| {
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

    fn render_terminal_find_bar(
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
                            tab.view.read(cx).emulator().clear_search();
                            let v = tab.view.clone();
                            v.update(cx, |view, cx| {
                                view.focus(window, cx);
                                cx.notify();
                            });
                        }
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn render_terminal_cmd_bar(
        &self,
        tab_id: Uuid,
        open_term_count: usize,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let quick_shells: Vec<CommonShell> = self.common_shells.iter().take(4).cloned().collect();

        h_flex()
            .w_full()
            .h(px(36.0))
            .px_2p5()
            .gap_1p5()
            .bg(theme.sidebar)
            .border_t_1()
            .border_color(theme.border)
            .items_center()
            .justify_between()
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap_1p5()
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
                            .min_w(px(140.0))
                            .child(Input::new(&self.term_cmd_input).cleanable(true)),
                    )
                    .child(
                        Button::new(format!("term-send-cmd-{tab_id}"))
                            .primary()
                            .xsmall()
                            .icon(IconName::Play)
                            .label("发送")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.dispatch_term_quick_cmd(tab_id, false, window, cx);
                            })),
                    )
                    .when(open_term_count > 1, |el| {
                        el.child(
                            Button::new(format!("term-bcast-cmd-{tab_id}"))
                                .outline()
                                .xsmall()
                                .icon(IconName::Layers)
                                .label(format!("广播 ({open_term_count})"))
                                .tooltip("同时发送并执行到所有打开的 SSH 终端")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.dispatch_term_quick_cmd(tab_id, true, window, cx);
                                })),
                        )
                    }),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .items_center()
                    .children(quick_shells.into_iter().map(|sh| {
                        let sid = sh.shell_id;
                        let cmd_text = format!("{}\r", sh.content);
                        Button::new(format!("term-qsh-{tab_id}-{sid}"))
                            .ghost()
                            .xsmall()
                            .label(sh.title)
                            .tooltip(sh.content)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(WorkspaceTab::Terminal(tt)) =
                                    this.tabs.iter().find(|t| t.id() == tab_id)
                                {
                                    tt.view.read(cx).send_bytes(cmd_text.as_bytes().to_vec());
                                    let v = tt.view.clone();
                                    v.update(cx, |view, cx| view.focus(window, cx));
                                }
                            }))
                    }))
                    .child(
                        Button::new(format!("term-more-snip-{tab_id}"))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Command)
                            .tooltip("打开右侧快捷命令库")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.right_tool = RightToolSection::Snippets;
                                this.right_drawer_open = true;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_active_tab_stage(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(active_id) = self.active_tab_id else {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .text_color(theme.foreground)
                        .child("GPUI 硬件加速多机终端与面板工作区"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("在左侧选择 SSH/RDP 主机建立连接，或在「面板管理」内嵌打开宝塔面板（Ctrl+1..9 快捷切换标签）。"),
                )
                .into_any_element();
        };

        let Some(tab) = self.tabs.iter().find(|t| t.id() == active_id) else {
            return div().size_full().into_any_element();
        };

        match tab {
            WorkspaceTab::Terminal(_) => self.render_terminal_tab_stage(active_id, cx),
            WorkspaceTab::Replay(r) => div().size_full().child(r.view.clone()).into_any_element(),
            WorkspaceTab::RemoteEditor(e) => {
                let et_id = e.id;
                let path = e.remote_path.clone();
                let msg = e.status_msg.clone();
                let ed = e.editor.clone();
                v_flex()
                    .size_full()
                    .child(
                        h_flex()
                            .h(px(34.0))
                            .px_3()
                            .bg(theme.secondary)
                            .border_b_1()
                            .border_color(theme.border)
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.foreground)
                                    .child(format!("{path}  ·  {msg}")),
                            )
                            .child(
                                Button::new(format!("save-ed-{et_id}"))
                                    .primary()
                                    .xsmall()
                                    .icon(IconName::Save)
                                    .label("保存回远端")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.save_remote_editor_tab(et_id, cx);
                                    })),
                            ),
                    )
                    .child(div().flex_1().w_full().child(Editor::new(&ed).h_full()))
                    .into_any_element()
            }
            WorkspaceTab::PanelWebView(p) => {
                let tid = p.id;
                let local_url = p.local_url.clone();
                let status = p.status_msg.clone();
                let find_open = p.find_open;
                let zoom_pct = (p.zoom * 100.0).round() as i32;
                #[cfg(feature = "webview")]
                let wv = p.webview.clone();
                #[cfg(feature = "webview")]
                let wv_back = wv.clone();
                #[cfg(feature = "webview")]
                let wv_fwd = wv.clone();
                #[cfg(feature = "webview")]
                let wv_rel = wv.clone();

                v_flex()
                    .size_full()
                    .child(
                        h_flex()
                            .h(px(34.0))
                            .px_2p5()
                            .bg(theme.secondary)
                            .border_b_1()
                            .border_color(theme.border)
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .child({
                                        #[cfg(feature = "webview")]
                                        {
                                            h_flex()
                                                .gap_0p5()
                                                .child(
                                                    Button::new("wv-back")
                                                        .ghost()
                                                        .xsmall()
                                                        .icon(IconName::ArrowLeft)
                                                        .tooltip("后退")
                                                        .on_click(move |_, _, cx| {
                                                            if let Some(ref w) = wv_back {
                                                                w.update(cx, |v, _| {
                                                                    let _ = v.back();
                                                                });
                                                            }
                                                        }),
                                                )
                                                .child(
                                                    Button::new("wv-fwd")
                                                        .ghost()
                                                        .xsmall()
                                                        .icon(IconName::ArrowRight)
                                                        .tooltip("前进")
                                                        .on_click(move |_, _, cx| {
                                                            if let Some(ref w) = wv_fwd {
                                                                w.update(cx, |v, _| {
                                                                    let _ = v.forward();
                                                                });
                                                            }
                                                        }),
                                                )
                                                .child(
                                                    Button::new("wv-reload")
                                                        .ghost()
                                                        .xsmall()
                                                        .icon(IconName::RefreshCw)
                                                        .tooltip("刷新面板页面 (F5)")
                                                        .on_click(move |_, _, cx| {
                                                            if let Some(ref w) = wv_rel {
                                                                w.update(cx, |v, _| {
                                                                    let _ = v.raw().reload();
                                                                });
                                                            }
                                                        }),
                                                )
                                                .into_any_element()
                                        }
                                        #[cfg(not(feature = "webview"))]
                                        div().into_any_element()
                                    })
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.foreground)
                                            .child(status),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .child(
                                        Button::new("wv-find-toggle")
                                            .xsmall()
                                            .when(find_open, |b| b.primary())
                                            .when(!find_open, |b| b.ghost())
                                            .icon(IconName::Search)
                                            .tooltip("页内查找 (Ctrl+F)")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(WorkspaceTab::PanelWebView(tab)) =
                                                    this.tabs.iter_mut().find(|t| t.id() == tid)
                                                {
                                                    tab.find_open = !tab.find_open;
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("wv-zoom-out")
                                            .ghost()
                                            .xsmall()
                                            .label("-")
                                            .tooltip("缩小页面")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.webview_adjust_zoom(tid, Some(-0.1), cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("wv-zoom-reset")
                                            .ghost()
                                            .xsmall()
                                            .label(format!("{zoom_pct}%"))
                                            .tooltip("重置 100% 缩放")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.webview_adjust_zoom(tid, None, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("wv-zoom-in")
                                            .ghost()
                                            .xsmall()
                                            .label("+")
                                            .tooltip("放大页面")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.webview_adjust_zoom(tid, Some(0.1), cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("wv-dl-mgr")
                                            .outline()
                                            .xsmall()
                                            .icon(IconName::Download)
                                            .label("下载记录")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.right_tool = RightToolSection::Downloads;
                                                this.right_drawer_open = true;
                                                this.reload_panel_downloads(cx);
                                            })),
                                    )
                                    .when(!local_url.is_empty(), |el| {
                                        let u = local_url.clone();
                                        el.child(
                                            Button::new("wv-ext-open")
                                                .outline()
                                                .xsmall()
                                                .icon(IconName::ExternalLink)
                                                .label("外部浏览器")
                                                .on_click(move |_, _, _| {
                                                    let _ = open::that(&u);
                                                }),
                                        )
                                    }),
                            ),
                    )
                    // Inline WebView Find-in-Page Bar (Ctrl+F)
                    .when(find_open, |el| {
                        el.child(
                            h_flex()
                                .h(px(34.0))
                                .px_2p5()
                                .gap_1p5()
                                .bg(theme.sidebar)
                                .border_b_1()
                                .border_color(theme.border)
                                .items_center()
                                .child(div().w(px(260.0)).child(Input::new(&self.wv_find_input)))
                                .child(
                                    Button::new("wv-find-prev")
                                        .outline()
                                        .xsmall()
                                        .icon(IconName::ChevronUp)
                                        .label("上一个")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.webview_find_in_page(tid, true, cx);
                                        })),
                                )
                                .child(
                                    Button::new("wv-find-next")
                                        .primary()
                                        .xsmall()
                                        .icon(IconName::ChevronDown)
                                        .label("下一个")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.webview_find_in_page(tid, false, cx);
                                        })),
                                )
                                .child(
                                    Button::new("wv-find-close")
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::X)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(WorkspaceTab::PanelWebView(tab)) =
                                                this.tabs.iter_mut().find(|t| t.id() == tid)
                                            {
                                                tab.find_open = false;
                                            }
                                            cx.notify();
                                        })),
                                ),
                        )
                    })
                    .child({
                        #[cfg(feature = "webview")]
                        {
                            if let Some(wv_ent) = wv {
                                div().flex_1().w_full().child(wv_ent).into_any_element()
                            } else {
                                div().flex_1().p_4().child("WebView 未初始化").into_any_element()
                            }
                        }
                        #[cfg(not(feature = "webview"))]
                        {
                            div()
                                .flex_1()
                                .p_4()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("当前构建未启用 webview 特性，请点击右上角「外部浏览器」经由本地反代访问。")
                                .into_any_element()
                        }
                    })
                    .into_any_element()
            }
        }
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let relay = self
            .services
            .socks5_addr
            .map(|a| format!("SOCKS5 {a}"))
            .unwrap_or_else(|| "SOCKS5 离线".into());
        let active_gw = self.services.gateway.active_count();
        let exts = self.services.registry.list_extensions().len();

        h_flex()
            .w_full()
            .h(px(24.0))
            .px_3()
            .bg(theme.title_bar)
            .border_t_1()
            .border_color(theme.border)
            .justify_between()
            .items_center()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(self.status_message.clone())
            .child(
                h_flex()
                    .gap_3()
                    .child(format!("会话: {}", self.tabs.len()))
                    .child(format!("活跃反代: {active_gw}"))
                    .child(relay)
                    .child(format!("扩展: {exts}")),
            )
    }
}

impl Focusable for MainWorkspace {
    fn focus_handle(&self, _cx: &gpui_kit::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for MainWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.locked {
            return self
                .render_lock_screen(window, cx)
                .into_any_element();
        }

        let theme = cx.theme().clone();
        let section = self.active_section;
        let active_is_panel_webview = self.active_tab_id.is_some_and(|id| {
            self.tabs
                .iter()
                .any(|t| t.id() == id && matches!(t, WorkspaceTab::PanelWebView(_)))
        });
        let show_ssh_sidebar = section == ActivitySection::Terminals
            && self.ssh_sidebar_open
            && !active_is_panel_webview;
        let show_right_rail = section == ActivitySection::Terminals && !active_is_panel_webview;
        let right_open = section == ActivitySection::Terminals
            && self.right_drawer_open
            && (!active_is_panel_webview || self.right_tool == RightToolSection::Downloads);

        v_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_global_key_down))
            .child(self.render_top_bar(cx))
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .child(self.render_left_rail(cx))
                    .when(show_ssh_sidebar, |row| {
                        row.child(self.render_ssh_sidebar(window, cx))
                    })
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .overflow_hidden()
                            .child(match section {
                                ActivitySection::Panels => {
                                    self.render_panels_dashboard(window, cx).into_any_element()
                                }
                                ActivitySection::Terminals => {
                                    self.render_active_tab_stage(cx).into_any_element()
                                }
                                ActivitySection::Batch => {
                                    self.render_batch_view(window, cx).into_any_element()
                                }
                                ActivitySection::Proxies => {
                                    self.render_proxies_view(window, cx).into_any_element()
                                }
                                ActivitySection::Recordings => {
                                    self.render_recordings_view(window, cx).into_any_element()
                                }
                                ActivitySection::Extensions => {
                                    self.render_extensions_view(window, cx).into_any_element()
                                }
                                ActivitySection::Settings => {
                                    self.render_settings_view(window, cx).into_any_element()
                                }
                            }),
                    )
                    .when(right_open, |row| row.child(self.render_right_host_tools(window, cx)))
                    .when(show_right_rail, |row| row.child(self.render_right_rail_strip(cx))),
            )
            .child(self.render_status_bar(cx))
            .into_any_element()
    }
}
