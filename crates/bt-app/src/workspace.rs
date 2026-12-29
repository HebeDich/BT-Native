//! Main GPUI + GPUI Kit desktop workspace wiring full `aaPanel/bt-client` parity + OxideTerm readiness:
//! - Lock screen gate + full SQLite AES-128-ECB re-encryption
//! - Multi-panel dashboard (add/edit, groups, proxy binding, import/export, auto-poll, 1-click install & API bind)
//! - Multi-host SSH & Windows RDP workbench (add/edit, groups, proxy, test connection, backup import/export)
//! - Full SFTP file manager (touch, mkdir, upload, download, rename, chmod/chown, remote syntax-highlighted Editor)
//! - Full-bleed embedded Panel WebView (`F5`/`Ctrl+R` reload, `Ctrl+F` find, `Ctrl+`/`-`/`0` zoom)
//! - Native Rust multi-host parallel Batch Operations + audit log
//! - BT Cloud encrypted sync + keyboard shortcuts (Ctrl+1..9, Ctrl+Tab, Ctrl+W)

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bt_core::{
    AppearanceMode, AppSettings, BatchCrontab, BatchExecRecord, BatchScript, BatchSoftware,
    CloudSyncClient, CloudSyncConfig, CommandRiskLevel, CommonShell, CustomThemeDef,
    HostExecOutput, HostMonitor, I18nCatalog, InstallScriptItem, PanelAuthType, PanelClient,
    PanelDownload, PanelGroup, PanelInfo, PanelLoadSnapshot, ProxyInfo, ProxyType,
    ScreenRecording, SoftwareAction, SshAuthType, SshClient, SshGroup, SshHostInfo,
    TelemetryHistory, TerminalHighlightRule, TerminalTriggerRule, TriggerAction, TriggerMatchMode,
    WallpaperSizing, assess_command_risk, check_for_updates, deploy_crontab_to_hosts,
    execute_crontab_now, execute_script_on_hosts, execute_software_action, is_theme_light,
    launch_rdp, parse_mstsc_options, test_proxy_connectivity,
};
use bt_terminal::{
    CastRecording, SessionLogger, SessionRecorder, TerminalView, TerminalVisibility,
    TransferEvent, TransferTrigger, run_trzsz_download, run_trzsz_upload,
    trzsz_cancel_action_frame,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    date_picker::{DatePickerEvent, DatePickerState},
    h_flex,
    input::{Editor, EditorState, Input, InputEvent, InputState, Position, TextareaState},
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    Context, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, ObjectFit, ParentElement, PathPromptOptions, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, img, px,
};
use uuid::Uuid;

#[cfg(feature = "webview")]
use gpui_webview::WebView;

use crate::features::{
    AiNotesFeatureState, DangerCommandConfirm, DangerDispatchTarget, NetworkTunnelFeatureState,
    RemoteOpsFeatureState, SecurityVaultFeatureState, TransfersFeatureState,
};

use crate::split_tree::SplitAxis;
use crate::state::{
    ActivitySection, AppServices, BatchSubTab, ConfirmAction, PanelModalMode, PanelWebViewTab,
    PasteEditModalState, QuickCmdParamModalState, RemoteEditorTab, ReplayTab, RightToolSection,
    SettingsSubTab, TabScopeFilter, TerminalContextMenuState, TerminalTab, WorkspaceTab,
    date_picker_to_expire_ts, detect_language_from_path, expire_ts_to_date,
};
#[cfg(feature = "webview")]
use crate::state::panel_webview_profile_dir;
#[cfg(all(feature = "webview", target_os = "macos"))]
use crate::state::panel_data_store_identifier;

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
    pub panel_expire_filter_only: bool,
    pub hide_ip: bool,

    pub ssh_groups: Vec<SshGroup>,
    pub ssh_hosts: Vec<SshHostInfo>,
    pub selected_ssh_group: i64,
    pub ssh_expire_filter_only: bool,
    pub pending_confirm: Option<ConfirmAction>,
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

    // Panel search, groups, modal (Bind / One-click Install) & add/edit form
    pub panel_search_input: Entity<InputState>,
    pub show_panel_modal: bool,
    pub panel_modal_mode: PanelModalMode,
    pub show_panel_group_mgr: bool,
    pub show_panel_form_add_group: bool,
    pub editing_panel_id: i64,
    pub panel_form_auth_type: PanelAuthType,
    pub panel_form_group_id: i64,
    pub panel_form_proxy_id: i64,
    pub panel_form_error: String,
    pub pf_title: Entity<InputState>,
    pub pf_url: Entity<InputState>,
    pub pf_token: Entity<TextareaState>,
    pub pf_user: Entity<InputState>,
    pub pf_pass: Entity<InputState>,
    pub pf_expire: Entity<DatePickerState>,
    pub pf_renew_price: Entity<InputState>,
    pub _pf_expire_sub: gpui_kit::Subscription,
    pub new_panel_group_input: Entity<InputState>,
    pub install_scripts: Vec<InstallScriptItem>,
    pub install_selected_ssh_id: Option<i64>,
    pub install_selected_script_idx: usize,
    pub install_panel_url_input: Entity<InputState>,

    // SSH search, groups & modal add/edit form
    pub ssh_search_input: Entity<InputState>,
    pub show_ssh_modal: bool,
    pub show_ssh_group_mgr: bool,
    pub show_ssh_form_add_group: bool,
    pub editing_ssh_id: i64,
    pub ssh_form_auth_type: SshAuthType,
    pub ssh_form_is_windows: bool,
    pub ssh_form_recording: bool,
    pub ssh_form_group_id: i64,
    pub ssh_form_proxy_id: i64,
    pub ssh_test_status: String,
    pub ssh_form_error: String,
    pub sf_title: Entity<InputState>,
    pub sf_host: Entity<InputState>,
    pub sf_port: Entity<InputState>,
    pub sf_user: Entity<InputState>,
    pub sf_password: Entity<InputState>,
    pub sf_private_key: Entity<InputState>,
    pub sf_expire: Entity<DatePickerState>,
    pub sf_renew_price: Entity<InputState>,
    pub _sf_expire_sub: gpui_kit::Subscription,
    pub _enter_subs: Vec<gpui_kit::Subscription>,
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

    // OxideTerm Appearance, Command Palette, Zen Mode, Split Terminal & Mini IDE state
    pub settings_sub_tab: SettingsSubTab,
    pub appearance_edit_dark: bool,
    pub tab_scope_filter: TabScopeFilter,
    pub zen_mode: bool,
    pub command_palette_open: bool,
    pub cmd_palette_input: Entity<InputState>,
    pub terminal_context_menu: Option<TerminalContextMenuState>,
    pub paste_edit_modal: Option<PasteEditModalState>,
    pub paste_edit_textarea: Entity<TextareaState>,
    pub quick_cmd_param_modal: Option<QuickCmdParamModalState>,
    pub term_cmd_multiline: Entity<TextareaState>,
    pub ide_quick_open_input: Entity<InputState>,
    pub ide_search_input: Entity<InputState>,
    pub ide_folder_path_input: Entity<InputState>,
    pub ide_tree_name_input: Entity<InputState>,
    pub ide_goto_input: Entity<InputState>,
    pub hl_label_input: Entity<InputState>,
    pub hl_pattern_input: Entity<InputState>,
    pub hl_fg_input: Entity<InputState>,
    pub trig_name_input: Entity<InputState>,
    pub trig_pattern_input: Entity<InputState>,
    pub trig_value_input: Entity<InputState>,
    pub new_trigger_regex: bool,
    pub new_trigger_action_kind: u8,

    // P0/P1/P2 Domain Feature States (NyaTerm-inspired modular decomposition)
    pub remote_ops: RemoteOpsFeatureState,
    pub network: NetworkTunnelFeatureState,
    pub transfers: TransfersFeatureState,
    pub vault: SecurityVaultFeatureState,
    pub ai_notes: AiNotesFeatureState,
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

        crate::theme_sync::apply_oxide_theme_to_gpui(&settings, Some(window), cx);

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

        // Background idle auto-lock watcher (checks every 15s)
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(15))
                    .await;
                let ok = this.update(cx, |ws, cx| {
                    let mins = ws.settings.idle_lock_minutes;
                    if mins > 0
                        && !ws.locked
                        && ws.services.db.has_lock_password()
                        && ws.vault.last_activity_at.elapsed() >= Duration::from_secs(mins as u64 * 60)
                    {
                        ws.locked = true;
                        ws.lock_error.clear();
                        ws.hide_inactive_webviews(cx);
                        cx.notify();
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();

        // Smart 1s live UI refresh ticker (only redraws when Transfers / Active Tunnels / OTP panel is visible)
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(1))
                    .await;
                let ok = this.update(cx, |ws, cx| {
                    if ws.locked {
                        return;
                    }
                    let transfers_live = ws.right_drawer_open
                        && ws.right_tool == RightToolSection::Transfers
                        && ws.transfers.queue.active_count() > 0;
                    let tunnels_live = ws.active_section == ActivitySection::Tunnels
                        && ws.network.manager.active_count() > 0;
                    let otp_live = ws.active_section == ActivitySection::Settings
                        && ws.settings_sub_tab == SettingsSubTab::VaultAi
                        && !ws.vault.otp_entries.is_empty();
                    if transfers_live || tunnels_live || otp_live {
                        cx.notify();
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
        let pf_expire = cx.new(|cx| DatePickerState::new(window, cx).date_format("%Y-%m-%d"));
        let _pf_expire_sub = cx.subscribe(&pf_expire, |_, _, _: &DatePickerEvent, cx| cx.notify());
        let sf_expire = cx.new(|cx| DatePickerState::new(window, cx).date_format("%Y-%m-%d"));
        let _sf_expire_sub = cx.subscribe(&sf_expire, |_, _, _: &DatePickerEvent, cx| cx.notify());

        let lock_password_input = mk_input("输入锁屏管理密码...", "", true, window, cx);
        let wv_find_input = mk_input("页内查找关键词 (Ctrl+F)...", "", false, window, cx);
        let term_find_input = mk_input("搜索终端滚动历史 (Ctrl+Shift+F)...", "", false, window, cx);
        let term_cmd_input =
            mk_input("输入命令发送至当前窗格 / 所有窗格 / 同步组...", "", false, window, cx);
        let new_panel_group_input = mk_input("新面板分组名...", "", false, window, cx);
        let new_ssh_group_input = mk_input("新 SSH 分组名...", "", false, window, cx);

        let cmd_palette_input = mk_input(
            "搜索命令、33 套 OxideTerm 主题、主机、IDE 或设置...",
            "",
            false,
            window,
            cx,
        );
        let paste_edit_textarea = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("粘贴前可在此编辑内容，确认无误后再发送到终端...")
                .auto_grow(6, 16)
        });
        let term_cmd_multiline = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("多行命令输入（支持换行、移除围栏、发送到当前窗格/所有窗格/同步组）...")
                .auto_grow(3, 8)
        });
        let ide_quick_open_input =
            mk_input("输入文件名或路径片段快速打开 (Ctrl+P)...", "", false, window, cx);
        let ide_search_input =
            mk_input("项目内全文搜索 (回车使用 rg/grep 检索)...", "", false, window, cx);
        let ide_folder_path_input =
            mk_input("输入远程目录绝对路径 (如 /var/www) 回车跳转...", "", false, window, cx);
        let ide_tree_name_input = mk_input("输入文件或目录名称回车确认...", "", false, window, cx);
        let ide_goto_input = mk_input("行号 (如 120)", "", false, window, cx);
        let hl_label_input = mk_input("规则名称 (如 WARNING)", "", false, window, cx);
        let hl_pattern_input = mk_input("正则表达式 (如 \\bWARN\\b)", "", false, window, cx);
        let hl_fg_input = mk_input("前景色 Hex (如 #E5C07B)", "#E5C07B", false, window, cx);
        let trig_name_input = mk_input("触发器名称", "", false, window, cx);
        let trig_pattern_input = mk_input("匹配模式 (支持正则捕获组)", "", false, window, cx);
        let trig_value_input =
            mk_input("动作值 (通知内容 / 发送文本 / URL，支持 ${match})", "", false, window, cx);

        let remote_ops = RemoteOpsFeatureState::new(window, cx);
        let network = NetworkTunnelFeatureState::new(&services, window, cx);
        let transfers = TransfersFeatureState::new(settings.sftp_concurrency);
        let vault = SecurityVaultFeatureState::new(&services, window, cx);
        let ai_notes = AiNotesFeatureState::new(&services, window, cx);

        let _enter_subs = vec![
            cx.subscribe_in(&network.quick_connect_input, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { secondary: false, shift: false }) {
                    this.open_temporary_quick_connect(window, cx);
                }
            }),
            cx.subscribe_in(&ai_notes.chat_input, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { secondary: false, shift: false }) {
                    this.send_ai_prompt_action(None, true, window, cx);
                }
            }),
            cx.subscribe_in(&term_cmd_input, window, |_, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&lock_password_input, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { secondary: false, shift: false }) && this.locked {
                    this.try_unlock_app(window, cx);
                }
            }),
            cx.subscribe_in(&wv_find_input, window, |this, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::PressEnter { secondary: false, shift: false }) {
                    if let Some(id) = this.active_tab_id {
                        this.webview_find_in_page(id, false, cx);
                    }
                }
            }),
            cx.subscribe_in(&term_find_input, window, |this, _, ev: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { secondary: false, shift } = ev {
                    if let Some(id) = this.active_tab_id {
                        this.terminal_search_step(id, *shift, cx);
                    }
                }
            }),
            cx.subscribe_in(&term_cmd_input, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { secondary: false, shift: false }) {
                    if let Some(id) = this.active_tab_id {
                        this.dispatch_multiline_cmd(id, window, cx);
                    }
                }
            }),
            cx.subscribe_in(&new_panel_group_input, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { secondary: false, shift: false }) {
                    this.create_panel_group_action(window, cx);
                }
            }),
            cx.subscribe_in(&new_ssh_group_input, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { secondary: false, shift: false }) {
                    this.create_ssh_group_action(window, cx);
                }
            }),
            cx.subscribe_in(&cmd_palette_input, window, |_, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&ide_quick_open_input, window, |_, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&ide_search_input, window, |this, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::PressEnter { secondary: false, shift: false }) {
                    if let Some(id) = this.active_tab_id {
                        this.ide_run_project_search(id, cx);
                    }
                }
            }),
            cx.subscribe_in(&ide_tree_name_input, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { secondary: false, shift: false }) {
                    if let Some(id) = this.active_tab_id {
                        this.ide_submit_tree_inline_action(id, window, cx);
                    }
                }
            }),
            cx.subscribe_in(&ide_folder_path_input, window, |this, _, ev: &InputEvent, _window, cx| {
                if matches!(ev, InputEvent::PressEnter { secondary: false, shift: false }) {
                    if let Some(id) = this.active_tab_id {
                        let p = this.ide_folder_path_input.read(cx).value().trim().to_string();
                        if !p.is_empty() {
                            this.ide_folder_picker_load(id, p, cx);
                        }
                    }
                }
            }),
            cx.subscribe_in(&ide_goto_input, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { secondary: false, shift: false }) {
                    let raw = this.ide_goto_input.read(cx).value().trim().to_string();
                    if let Ok(line) = raw.parse::<u32>() {
                        if let Some(id) = this.active_tab_id {
                            if let Some(WorkspaceTab::MiniIde(m)) =
                                this.tabs.iter_mut().find(|t| t.id() == id)
                            {
                                m.goto_line_open = false;
                                if let Some(f) = m.active_file() {
                                    let ed = f.editor.clone();
                                    let l0 = line.saturating_sub(1);
                                    ed.update(cx, |s, cx| {
                                        s.set_cursor_position(Position::new(l0, 0), window, cx);
                                        s.focus(window, cx);
                                    });
                                }
                            }
                            cx.notify();
                        }
                    }
                }
            }),
        ];

        let appearance_edit_dark = settings.dark_mode;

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
            lock_password_input,

            panel_groups,
            panels,
            panel_loads: HashMap::new(),
            panel_downloads,
            selected_panel_group: -1,
            panel_expire_filter_only: false,

            ssh_groups,
            ssh_hosts,
            selected_ssh_group: -1,
            ssh_expire_filter_only: false,
            pending_confirm: None,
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
            wv_find_input,
            term_find_input,
            term_cmd_input,
            status_message: "就绪 · GPUI + OxideTerm 硬件加速工作台".into(),

            panel_search_input: mk_input("搜索面板名称 / URL...", "", false, window, cx),
            show_panel_modal: false,
            panel_modal_mode: PanelModalMode::Bind,
            show_panel_group_mgr: false,
            show_panel_form_add_group: false,
            editing_panel_id: 0,
            panel_form_auth_type: PanelAuthType::AppToken,
            panel_form_group_id: 0,
            panel_form_proxy_id: 0,
            panel_form_error: String::new(),
            pf_title: mk_input("请输入面板备注名称（留空则使用面板地址）", "", false, window, cx),
            pf_url: mk_input("例：https://192.0.2.10:8888", "", false, window, cx),
            pf_token: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder("请粘贴【堡塔APP】插件复制的绑定密钥（自动解析面板地址）")
                    .auto_grow(3, 5)
            }),
            pf_user: mk_input("请输入用户名 / BasicAuth 用户名", "", false, window, cx),
            pf_pass: mk_input("请输入密码 / BasicAuth 密码", "", true, window, cx),
            pf_expire,
            pf_renew_price: mk_input("续费价格 例：¥99/年（可选）", "", false, window, cx),
            _pf_expire_sub,
            new_panel_group_input,
            install_scripts: Vec::new(),
            install_selected_ssh_id: None,
            install_selected_script_idx: 0,
            install_panel_url_input: mk_input("安装完成后的面板地址 (如 https://IP:8888，用于自动绑定)", "", false, window, cx),

            ssh_search_input: mk_input("搜索主机 IP / 名称...", "", false, window, cx),
            show_ssh_modal: false,
            show_ssh_group_mgr: false,
            show_ssh_form_add_group: false,
            editing_ssh_id: 0,
            ssh_form_auth_type: SshAuthType::Password,
            ssh_form_is_windows: false,
            ssh_form_recording: false,
            ssh_form_group_id: 0,
            ssh_form_proxy_id: 0,
            ssh_test_status: String::new(),
            ssh_form_error: String::new(),
            sf_title: mk_input("请输入主机备注名称（留空则使用主机地址）", "", false, window, cx),
            sf_host: mk_input("例：198.51.100.10 或 host.example.com", "", false, window, cx),
            sf_port: mk_input("端口", "22", false, window, cx),
            sf_user: mk_input("用户名", "root", false, window, cx),
            sf_password: mk_input("登录密码", "", true, window, cx),
            sf_private_key: mk_input("OpenSSH 私钥 PEM 内容或点右侧选择文件", "", false, window, cx),
            sf_expire,
            sf_renew_price: mk_input("续费价格 例：¥99/年（可选）", "", false, window, cx),
            _sf_expire_sub,
            _enter_subs,
            new_ssh_group_input,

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

            settings_sub_tab: SettingsSubTab::Appearance,
            appearance_edit_dark,
            tab_scope_filter: TabScopeFilter::All,
            zen_mode: false,
            command_palette_open: false,
            cmd_palette_input,
            terminal_context_menu: None,
            paste_edit_modal: None,
            paste_edit_textarea,
            quick_cmd_param_modal: None,
            term_cmd_multiline,
            ide_quick_open_input,
            ide_search_input,
            ide_folder_path_input,
            ide_tree_name_input,
            ide_goto_input,
            hl_label_input,
            hl_pattern_input,
            hl_fg_input,
            trig_name_input,
            trig_pattern_input,
            trig_value_input,
            new_trigger_regex: true,
            new_trigger_action_kind: 0,

            remote_ops,
            network,
            transfers,
            vault,
            ai_notes,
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
        let now = chrono::Utc::now().timestamp();
        self.panels
            .iter()
            .filter(|p| {
                let group_ok = self.selected_panel_group < 0 || p.group_id == self.selected_panel_group;
                let search_ok = q.is_empty()
                    || p.title.to_lowercase().contains(&q)
                    || p.url.to_lowercase().contains(&q);
                let expire_ok = !self.panel_expire_filter_only
                    || matches!(
                        bt_core::evaluate_expire_state(p.end_time, now),
                        bt_core::ExpireState::Expired(_) | bt_core::ExpireState::Soon(_)
                    );
                group_ok && search_ok && expire_ok
            })
            .cloned()
            .collect()
    }

    pub fn filtered_ssh_hosts(&self, cx: &gpui_kit::App) -> Vec<SshHostInfo> {
        let q = self.ssh_search_input.read(cx).value().to_lowercase();
        let now = chrono::Utc::now().timestamp();
        self.ssh_hosts
            .iter()
            .filter(|h| {
                let grp_ok = self.selected_ssh_group < 0 || h.group_id == self.selected_ssh_group;
                let q_ok = q.is_empty()
                    || h.title.to_lowercase().contains(&q)
                    || h.host.to_lowercase().contains(&q)
                    || h.username.to_lowercase().contains(&q);
                let exp_ok = !self.ssh_expire_filter_only
                    || matches!(
                        bt_core::evaluate_expire_state(h.end_time, now),
                        bt_core::ExpireState::Expired(_) | bt_core::ExpireState::Soon(_)
                    );
                grp_ok && q_ok && exp_ok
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.locked {
            return;
        }
        self.vault.last_activity_at = Instant::now();
        let mods = &event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();

        // Esc closes active popups, command palette, context menus, confirm dialogs, or Mini IDE overlays
        if key.eq_ignore_ascii_case("escape") {
            if self.vault.pending_danger.is_some() {
                self.vault.pending_danger = None;
                cx.notify();
                return;
            }
            if self.transfers.preview_modal.is_some() {
                self.transfers.preview_modal = None;
                cx.notify();
                return;
            }
            if self.command_palette_open {
                self.close_command_palette(cx);
                return;
            }
            if self.terminal_context_menu.is_some() {
                self.terminal_context_menu = None;
                cx.notify();
                return;
            }
            if self.paste_edit_modal.is_some() {
                self.paste_edit_modal = None;
                cx.notify();
                return;
            }
            if self.quick_cmd_param_modal.is_some() {
                self.quick_cmd_param_modal = None;
                cx.notify();
                return;
            }
            if self.pending_confirm.is_some() {
                self.cancel_confirm(cx);
                return;
            }
            if self.show_panel_modal {
                self.close_panel_modal(cx);
                return;
            }
            if self.show_ssh_modal {
                self.close_ssh_modal(cx);
                return;
            }
            if let Some(id) = self.active_tab_id {
                if let Some(WorkspaceTab::MiniIde(m)) =
                    self.tabs.iter_mut().find(|t| t.id() == id)
                {
                    if m.quick_open_open
                        || m.folder_picker.is_some()
                        || m.goto_line_open
                        || m.tree_context_menu.is_some()
                        || m.tab_context_menu.is_some()
                        || m.encoding_menu.is_some()
                        || m.eol_menu_open
                        || m.tree_inline_action.is_some()
                    {
                        m.quick_open_open = false;
                        m.folder_picker = None;
                        m.goto_line_open = false;
                        m.tree_context_menu = None;
                        m.tab_context_menu = None;
                        m.encoding_menu = None;
                        m.eol_menu_open = false;
                        m.tree_inline_action = None;
                        cx.notify();
                        return;
                    }
                }
            }
        }

        // F5 reloads active embedded Panel WebView
        if key.eq_ignore_ascii_case("f5") && !mods.control && !mods.alt {
            self.reload_active_webview(cx);
            return;
        }

        if !(mods.control || mods.platform) {
            return;
        }

        // OxideTerm Global Shortcuts
        if key.eq_ignore_ascii_case("p") && mods.shift {
            if self.command_palette_open {
                self.close_command_palette(cx);
            } else {
                self.open_command_palette(window, cx);
            }
            return;
        }
        if key.eq_ignore_ascii_case("z") && mods.shift {
            self.zen_mode = !self.zen_mode;
            self.set_status(
                if self.zen_mode {
                    "已进入禅模式 (Ctrl+Shift+Z 退出)"
                } else {
                    "已退出禅模式"
                },
                cx,
            );
            return;
        }

        // Mini IDE Shortcuts when active tab is MiniIde
        if let Some(id) = self.active_tab_id {
            let is_ide = self
                .tabs
                .iter()
                .any(|t| t.id() == id && matches!(t, WorkspaceTab::MiniIde(_)));
            if is_ide && self.active_section == ActivitySection::Terminals {
                if key.eq_ignore_ascii_case("p") && !mods.shift {
                    if let Some(WorkspaceTab::MiniIde(m)) =
                        self.tabs.iter_mut().find(|t| t.id() == id)
                    {
                        m.quick_open_open = !m.quick_open_open;
                        m.quick_open_selected = 0;
                    }
                    self.ide_quick_open_input.update(cx, |s, cx| {
                        s.set_value("", window, cx);
                        s.focus(window, cx);
                    });
                    cx.notify();
                    return;
                }
                if key.eq_ignore_ascii_case("f") && mods.shift {
                    if let Some(WorkspaceTab::MiniIde(m)) =
                        self.tabs.iter_mut().find(|t| t.id() == id)
                    {
                        m.search_open = !m.search_open;
                    }
                    self.ide_search_input
                        .update(cx, |s, cx| s.focus(window, cx));
                    cx.notify();
                    return;
                }
                if key.eq_ignore_ascii_case("s") && !mods.shift {
                    let active_fid = self.tabs.iter().find_map(|t| match t {
                        WorkspaceTab::MiniIde(m) if m.id == id => m.active_file_id,
                        _ => None,
                    });
                    if let Some(fid) = active_fid {
                        self.ide_save_file(id, fid, false, cx);
                    }
                    return;
                }
                if key.eq_ignore_ascii_case("g") && !mods.shift {
                    if let Some(WorkspaceTab::MiniIde(m)) =
                        self.tabs.iter_mut().find(|t| t.id() == id)
                    {
                        m.goto_line_open = !m.goto_line_open;
                    }
                    self.ide_goto_input.update(cx, |s, cx| s.focus(window, cx));
                    cx.notify();
                    return;
                }
            }

            // Split Terminal shortcuts when active tab is Terminal
            let is_term = self
                .tabs
                .iter()
                .any(|t| t.id() == id && matches!(t, WorkspaceTab::Terminal(_)));
            if is_term && self.active_section == ActivitySection::Terminals && mods.shift {
                if key.eq_ignore_ascii_case("m") {
                    self.toggle_zoom_active_pane(id, cx);
                    return;
                }
                if key == "\\" || key == "|" {
                    self.split_active_terminal_pane(id, SplitAxis::Horizontal, window, cx);
                    return;
                }
                if key == "-" || key == "_" {
                    self.split_active_terminal_pane(id, SplitAxis::Vertical, window, cx);
                    return;
                }
            }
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
        } else if matches!(key, "+" | "=" | "-" | "0") {
            if let Some(id) = self.active_tab_id {
                if self
                    .tabs
                    .iter()
                    .any(|t| t.id() == id && matches!(t, WorkspaceTab::PanelWebView(_)))
                {
                    let delta = match key {
                        "+" | "=" => Some(0.1),
                        "-" => Some(-0.1),
                        _ => None,
                    };
                    self.webview_adjust_zoom(id, delta, cx);
                }
            }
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

    pub fn sync_panel_form_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (url_ph, tok_ph) = match self.panel_form_auth_type {
            PanelAuthType::AppToken => (
                "由 APP 密钥自动解析",
                "请粘贴【堡塔APP】插件复制的绑定密钥（自动解析面板地址）",
            ),
            PanelAuthType::Api => (
                "例：https://192.0.2.10:8888",
                "请输入面板 API 接口密钥",
            ),
            PanelAuthType::Account => (
                "例：https://192.0.2.10:8888/安全入口",
                "",
            ),
            PanelAuthType::None => (
                "例：https://192.0.2.10:8888/安全入口",
                "",
            ),
        };
        self.pf_url
            .update(cx, |s, cx| s.set_placeholder(url_ph, window, cx));
        if !tok_ph.is_empty() {
            self.pf_token
                .update(cx, |s, cx| s.set_placeholder(tok_ph, window, cx));
        }
    }

    pub fn reset_panel_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_panel_id = 0;
        self.panel_form_auth_type = PanelAuthType::AppToken;
        self.panel_form_group_id = self.selected_panel_group.max(0);
        self.panel_form_proxy_id = 0;
        self.panel_form_error.clear();
        self.show_panel_form_add_group = false;
        self.pf_title.update(cx, |s, cx| s.set_value("", window, cx));
        self.pf_url.update(cx, |s, cx| s.set_value("", window, cx));
        self.pf_token.update(cx, |s, cx| s.set_value("", window, cx));
        self.pf_user.update(cx, |s, cx| s.set_value("", window, cx));
        self.pf_pass.update(cx, |s, cx| s.set_value("", window, cx));
        self.pf_expire
            .update(cx, |s, cx| s.set_date(expire_ts_to_date(0), window, cx));
        self.pf_renew_price.update(cx, |s, cx| s.set_value("", window, cx));
        self.sync_panel_form_placeholders(window, cx);
    }

    pub fn open_add_panel_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reset_panel_form(window, cx);
        self.panel_modal_mode = PanelModalMode::Bind;
        self.show_panel_modal = true;
        cx.notify();
    }

    pub fn open_install_panel_modal(&mut self, cx: &mut Context<Self>) {
        self.editing_panel_id = 0;
        self.panel_form_error.clear();
        self.show_panel_form_add_group = false;
        self.panel_modal_mode = PanelModalMode::Install;
        self.show_panel_modal = true;
        self.load_install_scripts_if_empty(cx);
        cx.notify();
    }

    pub fn close_panel_modal(&mut self, cx: &mut Context<Self>) {
        self.show_panel_modal = false;
        self.show_panel_form_add_group = false;
        self.panel_form_error.clear();
        cx.notify();
    }

    pub fn begin_edit_panel(&mut self, p: PanelInfo, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_panel_id = p.panel_id;
        self.panel_modal_mode = PanelModalMode::Bind;
        self.panel_form_auth_type = p.auth_type;
        self.panel_form_group_id = p.group_id;
        self.panel_form_proxy_id = p.proxy_id;
        self.panel_form_error.clear();
        self.show_panel_form_add_group = false;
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
        self.pf_expire
            .update(cx, |s, cx| s.set_date(expire_ts_to_date(p.end_time), window, cx));
        self.pf_renew_price
            .update(cx, |s, cx| s.set_value(p.renew_price, window, cx));
        self.sync_panel_form_placeholders(window, cx);
        self.show_panel_modal = true;
        cx.notify();
    }

    pub fn save_panel_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.pf_title.read(cx).value().trim().to_string();
        let raw_url = self.pf_url.read(cx).value().trim().to_string();
        let raw_token = self.pf_token.read(cx).value().trim().to_string();
        let username = self.pf_user.read(cx).value().trim().to_string();
        let password = self.pf_pass.read(cx).value().to_string();
        let end_time = date_picker_to_expire_ts(self.pf_expire.read(cx).date());
        let renew_price = self.pf_renew_price.read(cx).value().trim().to_string();
        let auth = self.panel_form_auth_type;

        let (resolved_url, resolved_token, resolved_user, resolved_pass) = match auth {
            PanelAuthType::AppToken => {
                if raw_token.is_empty() {
                    self.panel_form_error = "请粘贴【堡塔APP】插件复制的绑定密钥".into();
                    cx.notify();
                    return;
                }
                match bt_core::crypto::parse_app_token(&raw_token) {
                    Ok(parsed) => (parsed.url, raw_token, String::new(), String::new()),
                    Err(e) => {
                        self.panel_form_error = format!("APP 密钥格式无效：{e}");
                        cx.notify();
                        return;
                    }
                }
            }
            PanelAuthType::Api => {
                let norm_url = match crate::views::panel_manager::normalize_api_panel_url(&raw_url) {
                    Ok(u) => u,
                    Err(msg) => {
                        self.panel_form_error = msg;
                        cx.notify();
                        return;
                    }
                };
                if raw_token.is_empty() {
                    self.panel_form_error = "请输入面板 API 接口密钥".into();
                    cx.notify();
                    return;
                }
                (norm_url, raw_token, String::new(), String::new())
            }
            PanelAuthType::Account => {
                let norm_url = match crate::views::panel_manager::validate_panel_url(&raw_url) {
                    Ok(u) => u,
                    Err(msg) => {
                        self.panel_form_error = msg;
                        cx.notify();
                        return;
                    }
                };
                if username.is_empty() && !password.is_empty() {
                    self.panel_form_error = "已填写密码时，请同时填写用户名".into();
                    cx.notify();
                    return;
                }
                (norm_url, String::new(), username, password)
            }
            PanelAuthType::None => {
                let norm_url = match crate::views::panel_manager::validate_panel_url(&raw_url) {
                    Ok(u) => u,
                    Err(msg) => {
                        self.panel_form_error = msg;
                        cx.notify();
                        return;
                    }
                };
                (norm_url, String::new(), String::new(), String::new())
            }
        };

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
        info.title = if title.is_empty() {
            resolved_url.clone()
        } else {
            title
        };
        info.url = resolved_url;
        info.auth_type = auth;
        info.api_token = resolved_token;
        info.username = resolved_user;
        info.password = resolved_pass;
        info.end_time = end_time;
        info.renew_price = renew_price;

        match self.services.db.upsert_panel(&info) {
            Ok(saved_id) => {
                self.panels = self.services.db.list_panels(None, None).unwrap_or_default();
                let updated = self.editing_panel_id > 0;
                if updated {
                    // Recycle any active reverse-proxy gateway for this panel so URL / proxy / BasicAuth
                    // changes take effect immediately on next navigation or reopen.
                    let gw = self.services.gateway.clone();
                    self.services.tokio.spawn(async move {
                        gw.close_panel(saved_id).await;
                    });
                }
                self.reset_panel_form(window, cx);
                self.show_panel_modal = false;
                self.poll_single_panel_load(saved_id, cx);
                let msg = if updated {
                    "面板信息已更新"
                } else if auth == PanelAuthType::AppToken {
                    "已添加面板，请确认已在【堡塔APP】插件点击【确认】完成绑定"
                } else {
                    "面板已绑定"
                };
                self.set_status(msg, cx);
            }
            Err(e) => {
                self.panel_form_error = format!("保存面板失败：{e}");
                cx.notify();
            }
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
        if let Ok(new_gid) = self.services.db.create_panel_group(&name) {
            self.panel_groups = self.services.db.list_panel_groups().unwrap_or_default();
            if self.show_panel_modal {
                self.panel_form_group_id = new_gid;
                self.show_panel_form_add_group = false;
            }
            self.new_panel_group_input
                .update(cx, |s, cx| s.set_value("", window, cx));
            self.set_status(format!("已创建面板分组「{name}」"), cx);
        }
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
        let jump_chain = self.resolve_jump_chain_for(host.ssh_id);
        let connect_opts = self.build_ssh_connect_options(&host);

        cx.spawn(async move |this, cx| {
            let tokio = services.tokio.clone();
            let res = tokio
                .spawn(async move {
                    let proxy = services.db.get_proxy(host.proxy_id).ok().flatten();
                    let client = SshClient::connect_with_options(
                        &host,
                        proxy.as_ref(),
                        &jump_chain,
                        connect_opts,
                    )
                    .await?;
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
                    ws.show_panel_modal = false;
                    ws.panel_form_error.clear();
                    ws.set_status(format!("已自动开启 API 并绑定面板: {panel_url}"), cx);
                }
                Err(e) => {
                    ws.panel_form_error = format!("自动开启面板 API 失败：{e}");
                    ws.set_status(format!("自动开启面板 API 失败: {e}"), cx);
                }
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
        #[cfg_attr(not(feature = "webview"), allow(unused_variables))] window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.panels.iter().find(|p| p.panel_id == panel_id).cloned() else {
            return;
        };
        let use_external = external_browser || self.settings.prefer_external_browser_for_panel;

        // If an embedded tab for this panel is already open, switch to it immediately instead
        // of spawning a redundant WebView2 instance and gateway request.
        if !use_external {
            if let Some(existing_id) = self.tabs.iter().find_map(|t| match t {
                WorkspaceTab::PanelWebView(p) if p.panel_id == panel_id => Some(p.id),
                _ => None,
            }) {
                self.active_tab_id = Some(existing_id);
                self.active_section = ActivitySection::Terminals;
                if self.right_drawer_open && self.right_tool != RightToolSection::Downloads {
                    self.right_drawer_open = false;
                }
                self.hide_inactive_webviews(cx);
                self.set_status(format!("已切换至已打开的面板「{}」", panel.title), cx);
                return;
            }
        }

        self.set_status(format!("正在为「{}」建立本地反代网关...", panel.title), cx);

        let services = self.services.clone();
        let tab_id = Uuid::new_v4();
        let title: SharedString = panel.title.clone().into();
        #[cfg(feature = "webview")]
        let win_handle = window.window_handle();
        #[cfg(all(feature = "webview", target_os = "windows"))]
        let raw_parent_handle: Option<wry::raw_window_handle::RawWindowHandle> =
            wry::raw_window_handle::HasWindowHandle::window_handle(&*window)
                .ok()
                .map(|h| h.as_raw());

        if !use_external {
            // Defer native WebView2 creation until outside this GPUI event handler's `App` borrow.
            // On Windows, `wry::WebViewBuilder::build_as_child` runs `webview2_com::wait_with_pump`,
            // a nested Win32 message loop that can dispatch GPUI timers (such as active SSH
            // `TerminalView` blink/poll tasks). Calling it while `App` is mutably borrowed causes
            // a re-entrant `RefCell` panic across the Win32 WndProc boundary (`0xc0000409`).
            self.tabs.push(WorkspaceTab::PanelWebView(PanelWebViewTab {
                id: tab_id,
                panel_id,
                title: title.clone(),
                local_url: String::new(),
                #[cfg(feature = "webview")]
                webview: None,
                #[cfg(feature = "webview")]
                webview_context: None,
                find_open: false,
                zoom: 1.0,
                load_error: None,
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
            // Each panel gets its own dedicated browser profile directory so cookies (which
            // ignore loopback port numbers) and localStorage/history never leak across panels.
            #[cfg(feature = "webview")]
            let webview_data_dir = {
                let dir = panel_webview_profile_dir(&services.webview_data_dir, panel_id);
                if let Err(err) = std::fs::create_dir_all(&dir) {
                    tracing::warn!("failed to create per-panel webview dir {dir:?}: {err}");
                }
                dir
            };
            let tokio = services.tokio.clone();
            let result: anyhow::Result<(String, Option<String>)> = tokio
                .spawn(async move {
                    let proxy = services.db.get_proxy(panel.proxy_id).ok().flatten();

                    // Start the local reverse proxy & warm the upstream TCP/TLS/proxy pool
                    // concurrently with `get_tmp_login_url` instead of waiting serially.
                    let fallback_url = if !panel.admin_path.is_empty() {
                        format!(
                            "{}/{}",
                            panel.url.trim_end_matches('/'),
                            panel.admin_path.trim_start_matches('/')
                        )
                    } else {
                        panel.url.clone()
                    };

                    let upstream_origin = bt_proxy::extract_upstream_origin(&panel.url)
                        .or_else(|| bt_proxy::extract_upstream_origin(&fallback_url));

                    let gw_mgr = services.gateway.clone();
                    let panel_for_gw = panel.clone();
                    let proxy_for_gw = proxy.clone();
                    let fallback_for_gw = fallback_url.clone();
                    let gw_fut = async move {
                        gw_mgr
                            .ensure_panel(&panel_for_gw, proxy_for_gw, &fallback_for_gw)
                            .await
                    };

                    let token_fut = async {
                        if matches!(
                            panel.auth_type,
                            PanelAuthType::Api | PanelAuthType::AppToken
                        ) {
                            let client =
                                PanelClient::build(proxy.as_ref(), Duration::from_secs(5))?;
                            match client.get_tmp_login_url(&panel).await {
                                Ok(u) => Ok::<String, anyhow::Error>(u),
                                Err(e) => {
                                    tracing::warn!("tmp_token fallback to panel url: {e}");
                                    Ok(fallback_url.clone())
                                }
                            }
                        } else {
                            Ok(fallback_url.clone())
                        }
                    };

                    let (gw_res, token_res) = tokio::join!(gw_fut, token_fut);
                    let (local_addr, _) = gw_res?;
                    let login_url = token_res.unwrap_or(fallback_url);
                    let mapped_url = bt_proxy::map_remote_url_to_local(local_addr, &login_url);
                    Ok((mapped_url, upstream_origin))
                })
                .await
                .unwrap_or_else(|e| Err(anyhow::anyhow!(e)));

            match result {
                Ok((mapped_url, upstream_origin)) => {
                    if use_external {
                        let _ = this.update(cx, |ws, cx| {
                            let _ = open::that(&mapped_url);
                            ws.set_status(format!("已在系统浏览器打开面板「{title}」"), cx);
                        });
                        return;
                    }

                    #[cfg(feature = "webview")]
                    {
                        // Skip creating the native WebView if the user already closed the tab.
                        let tab_still_open = this
                            .update(cx, |ws, _| ws.tabs.iter().any(|t| t.id() == tab_id))
                            .unwrap_or(false);
                        if !tab_still_open {
                            return;
                        }

                        #[cfg(target_os = "windows")]
                        let (web_ctx, raw_wv_res): (wry::WebContext, anyhow::Result<wry::WebView>) = {
                            // IMPORTANT: Executed here on the UI thread OUTSIDE any GPUI `App`
                            // borrow so `webview2_com::wait_with_pump` can pump Win32 messages
                            // safely without triggering re-entrant `App` `RefCell` borrow panics.
                            let mut web_ctx = wry::WebContext::new(Some(webview_data_dir.clone()));
                            match raw_parent_handle {
                                Some(raw) => {
                                    let parent_handle = RawParentWindowHandle(raw);
                                    let mut builder =
                                        wry::WebViewBuilder::new_with_web_context(&mut web_ctx)
                                            .with_url(&mapped_url);
                                    if let Some(ref origin) = upstream_origin {
                                        builder = builder.with_initialization_script_for_main_only(
                                            panel_origin_rewrite_script(origin),
                                            false,
                                        );
                                    }
                                    {
                                        use wry::WebViewBuilderExtWindows as _;
                                        // Local panel gateway binds strictly to 127.0.0.1; bypass
                                        // Windows WPAD/system proxy auto-detection so WebView2
                                        // never stalls seconds resolving proxy rules for loopback.
                                        builder = builder.with_additional_browser_args(
                                            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --no-proxy-server",
                                        );
                                    }
                                    let res = builder
                                        .build_as_child(&parent_handle)
                                        .map_err(anyhow::Error::from);
                                    (web_ctx, res)
                                }
                                None => (
                                    web_ctx,
                                    Err(anyhow::anyhow!("无法获取主窗口句柄")),
                                ),
                            }
                        };

                        let _ = win_handle.update(cx, |_, window, cx| {
                            #[cfg(target_os = "windows")]
                            let (webview_context, wv_entity_res): (
                                wry::WebContext,
                                anyhow::Result<Entity<WebView>>,
                            ) = {
                                let res = raw_wv_res.map(|raw_wv| {
                                    let wv = WebView::new(raw_wv, window, cx);
                                    cx.new(|_| wv)
                                });
                                (web_ctx, res)
                            };

                            #[cfg(not(target_os = "windows"))]
                            let (webview_context, wv_entity_res): (
                                wry::WebContext,
                                anyhow::Result<Entity<WebView>>,
                            ) = {
                                // `web_ctx` must outlive the WebView it created; we keep it in
                                // `webview_context` and store both on `PanelWebViewTab`.
                                let mut web_ctx =
                                    wry::WebContext::new(Some(webview_data_dir.clone()));
                                let mut builder =
                                    wry::WebViewBuilder::new_with_web_context(&mut web_ctx)
                                        .with_url(&mapped_url);
                                if let Some(ref origin) = upstream_origin {
                                    builder = builder.with_initialization_script_for_main_only(
                                        panel_origin_rewrite_script(origin),
                                        false,
                                    );
                                }
                                #[cfg(target_os = "macos")]
                                {
                                    use wry::WebViewBuilderExtDarwin as _;
                                    builder = builder
                                        .with_data_store_identifier(panel_data_store_identifier(panel_id));
                                }
                                let res = WebView::build(builder, window, cx)
                                    .map(|wv| cx.new(|_| wv))
                                    .map_err(anyhow::Error::from);
                                (web_ctx, res)
                            };

                            let _ = this.update(cx, |ws, cx| {
                                if let Some(WorkspaceTab::PanelWebView(tab)) =
                                    ws.tabs.iter_mut().find(|t| t.id() == tab_id)
                                {
                                    tab.local_url = mapped_url.clone();
                                    match wv_entity_res {
                                        Ok(wv_ent) => {
                                            tab.webview_context = Some(webview_context);
                                            tab.webview = Some(wv_ent);
                                            tab.load_error = None;
                                            ws.hide_inactive_webviews(cx);
                                            ws.set_status(format!("面板「{title}」已加载"), cx);
                                        }
                                        Err(err) => {
                                            drop(webview_context);
                                            tab.load_error =
                                                Some(format!("内嵌面板视图初始化失败: {err}"));
                                            ws.set_status(
                                                format!("打开面板失败: {err}"),
                                                cx,
                                            );
                                        }
                                    }
                                } else {
                                    // Tab was closed while WebView was initializing.
                                    // `wv_ent` is dropped at the end of this block, before `webview_context`.
                                    if let Ok(wv_ent) = wv_entity_res {
                                        wv_ent.update(cx, |v, _| v.hide());
                                    }
                                    drop(webview_context);
                                }
                            });
                        });
                    }

                    #[cfg(not(feature = "webview"))]
                    {
                        let _ = upstream_origin;
                        let _ = this.update(cx, |ws, cx| {
                            if let Some(WorkspaceTab::PanelWebView(tab)) =
                                ws.tabs.iter_mut().find(|t| t.id() == tab_id)
                            {
                                tab.local_url = mapped_url.clone();
                                tab.load_error = None;
                            }
                            ws.set_status(format!("面板「{title}」已就绪"), cx);
                        });
                    }
                }
                Err(err) => {
                    let _ = this.update(cx, |ws, cx| {
                        if let Some(WorkspaceTab::PanelWebView(tab)) =
                            ws.tabs.iter_mut().find(|t| t.id() == tab_id)
                        {
                            tab.load_error = Some(format!("面板加载失败: {err}"));
                        }
                        ws.set_status(format!("打开面板失败: {err}"), cx);
                    });
                }
            }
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
        self.ssh_form_group_id = self.selected_ssh_group.max(0);
        self.ssh_form_proxy_id = 0;
        self.ssh_test_status.clear();
        self.ssh_form_error.clear();
        self.show_ssh_form_add_group = false;
        self.sf_title.update(cx, |s, cx| s.set_value("", window, cx));
        self.sf_host.update(cx, |s, cx| s.set_value("", window, cx));
        self.sf_port.update(cx, |s, cx| s.set_value("22", window, cx));
        self.sf_user.update(cx, |s, cx| s.set_value("root", window, cx));
        self.sf_password.update(cx, |s, cx| s.set_value("", window, cx));
        self.sf_private_key.update(cx, |s, cx| s.set_value("", window, cx));
        self.sf_expire
            .update(cx, |s, cx| s.set_date(expire_ts_to_date(0), window, cx));
        self.sf_renew_price.update(cx, |s, cx| s.set_value("", window, cx));
    }

    pub fn open_add_ssh_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reset_ssh_form(window, cx);
        self.show_ssh_modal = true;
        cx.notify();
    }

    pub fn close_ssh_modal(&mut self, cx: &mut Context<Self>) {
        self.show_ssh_modal = false;
        self.show_ssh_form_add_group = false;
        self.ssh_form_error.clear();
        self.ssh_test_status.clear();
        cx.notify();
    }

    pub fn begin_edit_ssh_host(&mut self, h: SshHostInfo, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_ssh_id = h.ssh_id;
        self.ssh_form_auth_type = h.auth_type;
        self.ssh_form_is_windows = h.os_type.eq_ignore_ascii_case("windows");
        self.ssh_form_recording = h.is_recording;
        self.ssh_form_group_id = h.group_id;
        self.ssh_form_proxy_id = h.proxy_id;
        self.ssh_test_status.clear();
        self.ssh_form_error.clear();
        self.show_ssh_form_add_group = false;
        self.sf_title.update(cx, |s, cx| s.set_value(h.title, window, cx));
        self.sf_host.update(cx, |s, cx| s.set_value(h.host, window, cx));
        self.sf_port
            .update(cx, |s, cx| s.set_value(h.port.to_string(), window, cx));
        self.sf_user.update(cx, |s, cx| s.set_value(h.username, window, cx));
        self.sf_password
            .update(cx, |s, cx| s.set_value(h.password, window, cx));
        self.sf_private_key
            .update(cx, |s, cx| s.set_value(h.private_key, window, cx));
        self.sf_expire
            .update(cx, |s, cx| s.set_date(expire_ts_to_date(h.end_time), window, cx));
        self.sf_renew_price
            .update(cx, |s, cx| s.set_value(h.renew_price, window, cx));
        self.show_ssh_modal = true;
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
            end_time: date_picker_to_expire_ts(self.sf_expire.read(cx).date()),
            renew_price: self.sf_renew_price.read(cx).value().trim().to_string(),
            ..Default::default()
        }
    }

    pub fn save_ssh_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let info = self.build_ssh_info_from_form(cx);
        if info.host.is_empty() {
            self.ssh_form_error = "主机地址不能为空".into();
            cx.notify();
            return;
        }
        match self.services.db.upsert_ssh_host(&info) {
            Ok(_) => {
                self.ssh_hosts = self.services.db.list_ssh_hosts(None, None).unwrap_or_default();
                let updated = self.editing_ssh_id > 0;
                self.reset_ssh_form(window, cx);
                self.show_ssh_modal = false;
                self.set_status(if updated { "主机已更新" } else { "主机已保存" }, cx);
            }
            Err(e) => {
                self.ssh_form_error = format!("保存主机失败：{e}");
                cx.notify();
            }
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
        let jump_chain = self.resolve_jump_chain_for(info.ssh_id);
        let connect_opts = self.build_ssh_connect_options(&info);
        cx.spawn(async move |this, cx| {
            let tokio = services.tokio.clone();
            let res = tokio
                .spawn(async move {
                    let proxy = services.db.get_proxy(info.proxy_id).ok().flatten();
                    SshClient::test_connection_with_options(
                        &info,
                        proxy.as_ref(),
                        &jump_chain,
                        connect_opts,
                    )
                    .await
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
        if let Ok(new_gid) = self.services.db.create_ssh_group(&name) {
            self.ssh_groups = self.services.db.list_ssh_groups().unwrap_or_default();
            if self.show_ssh_modal {
                self.ssh_form_group_id = new_gid;
                self.show_ssh_form_add_group = false;
            }
            self.new_ssh_group_input
                .update(cx, |s, cx| s.set_value("", window, cx));
            self.set_status(format!("已创建 SSH 分组「{name}」"), cx);
        }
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

    pub fn open_ssh_terminal_tab(
        &mut self,
        ssh_id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        let pane_id = Uuid::new_v4();
        let host_label: SharedString = format!("{}@{}:{}", host.username, host.host, host.port).into();
        let title: SharedString = host.title.clone().into();

        let pane = self.create_terminal_pane(
            tab_id,
            pane_id,
            ssh_id,
            title.clone(),
            host_label,
            window,
            cx,
        );
        let tab = TerminalTab::single(tab_id, pane, self.settings.terminal_show_command_bar);

        self.tabs.push(WorkspaceTab::Terminal(tab));
        self.active_tab_id = Some(tab_id);
        self.active_section = ActivitySection::Terminals;
        self.right_drawer_open = true;
        self.hide_inactive_webviews(cx);
        self.set_status(format!("正在连接 SSH: {}...", host.title), cx);

        self.spawn_ssh_connect_for_pane(tab_id, pane_id, host, init_cmd, cx);
    }

    pub fn reconnect_terminal_tab(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
        let (pane_id, ssh_id, old_client, view) = match self.tabs.iter_mut().find(|t| t.id() == tab_id) {
            Some(WorkspaceTab::Terminal(tab)) => {
                let Some(pane) = tab.active_pane_mut() else {
                    return;
                };
                pane.connecting = true;
                pane.connected = false;
                pane.connect_latency_ms = None;
                pane.sftp = None;
                pane.monitor = None;
                pane.sftp_status = "正在重新连接...".into();
                (
                    pane.pane_id,
                    pane.ssh_id,
                    pane.ssh_client.take(),
                    pane.view.clone(),
                )
            }
            _ => return,
        };
        if let Some(c) = old_client {
            if !self.is_ssh_client_still_referenced(&c) {
                self.services.tokio.spawn(async move {
                    let _ = c.disconnect().await;
                });
            }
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
        self.spawn_ssh_connect_for_pane(tab_id, pane_id, host, None, cx);
    }

    pub fn spawn_ssh_connect_for_pane(
        &mut self,
        tab_id: Uuid,
        pane_id: Uuid,
        host: SshHostInfo,
        init_cmd: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(term_view) = self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => {
                tt.pane(pane_id).map(|p| p.view.clone())
            }
            _ => None,
        }) else {
            return;
        };

        let services = self.services.clone();
        let auto_rec = host.is_recording;
        let auto_log = self.settings.terminal_session_log_auto;
        let strip_ansi = self.settings.terminal_session_log_strip_ansi;
        let log_dir = self.effective_session_log_dir();
        let jump_chain = self.resolve_jump_chain_for(host.ssh_id);
        let connect_opts = self.build_ssh_connect_options(&host);

        cx.spawn(async move |this, cx| {
            let tokio = services.tokio.clone();
            let connect_res = tokio
                .spawn(async move {
                    let t0 = std::time::Instant::now();
                    let proxy = services.db.get_proxy(host.proxy_id).ok().flatten();
                    let client = Arc::new(
                        SshClient::connect_with_options(
                            &host,
                            proxy.as_ref(),
                            &jump_chain,
                            connect_opts,
                        )
                        .await?,
                    );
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
                    if let Some((alg, fp)) = client.server_key_fingerprint() {
                        let hp = format!("{}:{}", host.host, host.port);
                        ws.record_known_host_key(&hp, alg, fp);
                    }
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
                        if let Some(pane) = tab.pane_mut(pane_id) {
                            pane.connecting = false;
                            pane.connected = true;
                            pane.connect_latency_ms = Some(rtt_ms);
                            pane.ssh_client = Some(client);
                            pane.monitor = sftp.as_ref().map(|s| HostMonitor::new(s.clone()));
                            pane.sftp = sftp;
                            pane.sftp_entries = root_entries;
                            pane.sftp_users = users;
                            pane.sftp_status = "SFTP 已连接".into();
                            if auto_log && pane.session_logger.is_none() {
                                if let Ok(logger) =
                                    SessionLogger::start(&log_dir, &pane.title, strip_ansi)
                                {
                                    let logger = Arc::new(logger);
                                    pane.view
                                        .read(cx)
                                        .emulator()
                                        .set_logger(Some(logger.clone()));
                                    pane.session_logger = Some(logger);
                                }
                            }
                            should_start_rec = auto_rec && pane.recorder.is_none();
                        }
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
                        if let Some(pane) = tab.pane_mut(pane_id) {
                            pane.connecting = false;
                            pane.connected = false;
                            pane.sftp_status = format!("连接失败: {err}");
                        }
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
            let Some(pane) = tab.active_pane() else {
                return;
            };
            let emu = pane.view.read(cx).emulator();
            let (cur, total) = if query.trim().is_empty() {
                emu.clear_search();
                (0, 0)
            } else {
                let _ = emu.set_search_query(&query);
                emu.step_search(backwards)
            };
            pane.view.update(cx, |_, cx| cx.notify());
            if total > 0 {
                self.set_status(format!("终端匹配 {cur}/{total}"), cx);
            } else if !query.trim().is_empty() {
                self.set_status("未在终端缓冲区中找到匹配项", cx);
            }
        }
    }

    pub fn reset_terminal_font_size(&mut self, cx: &mut Context<Self>) {
        self.settings.terminal_font_size = 14.0;
        self.apply_terminal_settings_to_all_views(cx);
    }

    pub fn set_terminal_font_family(&mut self, family: &str, cx: &mut Context<Self>) {
        self.settings.terminal_font_family = family.to_string();
        self.apply_terminal_settings_to_all_views(cx);
        self.set_status(format!("已切换终端字体: {family}"), cx);
    }

    // -------------------------------------------------------------------------
    // Full SFTP File Operations (Navigate, Create File/Dir, Upload, Download, Rename, Chmod/Chown, Editor)
    // -------------------------------------------------------------------------

    pub fn sftp_navigate(&mut self, tab_id: Uuid, target_dir: String, cx: &mut Context<Self>) {
        let (pane_id, sftp) = match self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => {
                let p = tt.active_pane()?;
                Some((p.pane_id, p.sftp.clone()?))
            }
            _ => None,
        }) {
            Some(v) => v,
            None => return,
        };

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
                    if let Some(pane) = tab.pane_mut(pane_id) {
                        match res {
                            Ok(entries) => {
                                pane.sftp_path = target_dir;
                                pane.sftp_entries = entries;
                                pane.sftp_status = format!("共 {} 项", pane.sftp_entries.len());
                            }
                            Err(e) => pane.sftp_status = format!("读取失败: {e}"),
                        }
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
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => {
                let p = tt.active_pane()?;
                Some((p.sftp.clone()?, p.sftp_path.clone()))
            }
            _ => None,
        }) {
            Some(v) => v,
            None => return,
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
    pub fn handle_terminal_transfer_event(
        &mut self,
        tab_id: Uuid,
        _pane_id: Uuid,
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

    /// Opens native OS multi-file picker and enqueues all selected local files into the SFTP Transfer Queue.
    pub fn sftp_upload_with_dialog(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
        let (sftp, cur_dir) = match self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => {
                let p = tt.active_pane()?;
                Some((p.sftp.clone()?, p.sftp_path.clone()))
            }
            _ => None,
        }) {
            Some(v) => v,
            None => {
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
        let queue = self.transfers.queue.clone();
        let rt = self.services.tokio.handle().clone();
        let preserve = self.settings.sftp_preserve_timestamps;
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            if paths.is_empty() {
                return;
            }
            let count = paths.len();
            let mut ids = Vec::with_capacity(count);
            for p in paths {
                let fname = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("upload.bin");
                let remote = format!("{}/{}", cur_dir.trim_end_matches('/'), fname);
                let id = queue.enqueue(
                    &rt,
                    sftp.clone(),
                    bt_core::TransferDirection::Upload,
                    p,
                    remote,
                    false,
                    preserve,
                );
                ids.push(id);
            }
            let _ = this.update(cx, |ws, cx| {
                ws.right_tool = RightToolSection::Transfers;
                ws.right_drawer_open = true;
                ws.set_status(format!("已加入 {count} 个文件到 SFTP 上传队列"), cx);
            });
            // Wait until these queued uploads finish, then refresh SFTP listing
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(450))
                    .await;
                let snap = queue.snapshot();
                let still_active = ids.iter().any(|id| {
                    snap.iter().any(|it| {
                        it.id == *id
                            && matches!(
                                it.status,
                                bt_core::TransferStatus::Queued
                                    | bt_core::TransferStatus::Running
                                    | bt_core::TransferStatus::Paused
                            )
                    })
                });
                let _ = this.update(cx, |_, cx| cx.notify());
                if !still_active {
                    let _ = this.update(cx, |ws, cx| {
                        ws.sftp_navigate(tab_id, cur_dir.clone(), cx);
                        ws.set_status(format!("SFTP 队列上传批次完成 ({count} 个文件)"), cx);
                    });
                    break;
                }
            }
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
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => {
                let p = tt.active_pane()?;
                Some((p.sftp.clone()?, p.sftp_path.clone()))
            }
            _ => None,
        }) {
            Some(v) => v,
            None => return,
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
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => {
                let p = tt.active_pane()?;
                Some((p.sftp.clone()?, p.sftp_path.clone()))
            }
            _ => None,
        }) {
            Some(v) => v,
            None => return,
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

    /// Opens native OS Save-As dialog and enqueues the remote SFTP file into the SFTP Transfer Queue.
    pub fn sftp_download_with_dialog(
        &mut self,
        tab_id: Uuid,
        remote_path: String,
        cx: &mut Context<Self>,
    ) {
        let sftp = self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => tt.active_pane()?.sftp.clone(),
            _ => None,
        });
        let Some(sftp) = sftp else { return };
        let fname = remote_path.rsplit('/').next().unwrap_or("download.bin").to_string();
        let rx = cx.prompt_for_new_path(&self.services.downloads_dir, Some(&fname));
        let queue = self.transfers.queue.clone();
        let rt = self.services.tokio.handle().clone();
        let preserve = self.settings.sftp_preserve_timestamps;
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(dest))) = rx.await else {
                return;
            };
            queue.enqueue(
                &rt,
                sftp,
                bt_core::TransferDirection::Download,
                dest.clone(),
                remote_path.clone(),
                false,
                preserve,
            );
            let _ = this.update(cx, |ws, cx| {
                ws.right_tool = RightToolSection::Transfers;
                ws.right_drawer_open = true;
                ws.set_status(format!("已加入下载队列: {remote_path} -> {}", dest.display()), cx);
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
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => {
                let p = tt.active_pane()?;
                Some((p.sftp.clone()?, p.sftp_path.clone()))
            }
            _ => None,
        }) {
            Some(v) => v,
            None => return,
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
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => {
                let p = tt.active_pane()?;
                Some((p.ssh_id, p.sftp.clone()?))
            }
            _ => None,
        }) {
            Some(v) => v,
            None => return,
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
        let (pane_id, monitor, hostname) = match self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => {
                let p = tt.active_pane()?;
                Some((p.pane_id, p.monitor.clone()?, p.title.to_string()))
            }
            _ => None,
        }) {
            Some(v) => v,
            None => return,
        };
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move { monitor.sample(&hostname).await })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));
            let _ = this.update(cx, |ws, cx| {
                if let Ok(telemetry) = res {
                    ws.remote_ops
                        .histories
                        .entry(pane_id)
                        .or_insert_with(|| TelemetryHistory::new(60))
                        .push_from(&telemetry);
                    if let Some(WorkspaceTab::Terminal(tab)) =
                        ws.tabs.iter_mut().find(|t| t.id() == tab_id)
                    {
                        if let Some(p) = tab.pane_mut(pane_id) {
                            p.telemetry = Some(telemetry);
                        }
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
        let Some(pane) = tab.active_pane_mut() else {
            return;
        };
        if pane.recorder.is_some() {
            pane.recorder = None;
            pane.view.read(cx).emulator().set_recorder(None);
            if let Some(rid) = pane.active_record_id.take() {
                let _ = self
                    .services
                    .db
                    .finish_recording(rid, chrono::Utc::now().timestamp());
            }
            self.recordings = self.services.db.list_recordings(None).unwrap_or_default();
            self.set_status("已停止录像并保存", cx);
        } else {
            let sz = pane.view.read(cx).emulator().grid_size();
            match SessionRecorder::start(
                &self.services.recordings_dir,
                pane.ssh_id,
                sz.cols as u16,
                sz.rows as u16,
                Some(pane.title.to_string()),
            ) {
                Ok(rec) => {
                    let rec = Arc::new(rec);
                    let path_str = rec.path().to_string_lossy().into_owned();
                    let rid = self
                        .services
                        .db
                        .insert_recording(&ScreenRecording {
                            record_id: 0,
                            ssh_id: pane.ssh_id,
                            ssh_user: pane.host_label.to_string(),
                            start_time: chrono::Utc::now().timestamp(),
                            end_time: 0,
                            filename: path_str,
                        })
                        .ok();
                    pane.view.read(cx).emulator().set_recorder(Some(rec.clone()));
                    pane.recorder = Some(rec);
                    pane.active_record_id = rid;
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
        let host_count = self
            .ssh_hosts
            .iter()
            .filter(|h| self.batch_selected_hosts.contains(&h.ssh_id))
            .count();
        if host_count == 0 {
            self.set_status("请先勾选至少一台目标 SSH 主机", cx);
            return;
        }
        let risk = assess_command_risk(&script.content);
        if self.settings.danger_command_guard && risk.level >= CommandRiskLevel::High {
            self.vault.pending_danger = Some(DangerCommandConfirm {
                command: script.content.clone(),
                risk,
                target_summary: format!("批量脚本「{}」({host_count} 台主机)", script.name),
                target: DangerDispatchTarget::BatchSelectedScript,
            });
            cx.notify();
            return;
        }
        self.run_selected_batch_script_unchecked(cx);
    }

    pub fn run_selected_batch_script_unchecked(&mut self, cx: &mut Context<Self>) {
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
                if let Some(pane) = tab.active_pane() {
                    let mut payload = cmd.as_bytes().to_vec();
                    payload.push(b'\r');
                    pane.view.read(cx).send_bytes(payload);
                    if shell_id > 0 {
                        let _ = self.services.db.increment_shell_usage(shell_id);
                        self.common_shells = self.services.db.list_common_shells().unwrap_or_default();
                    }
                    self.set_status("命令已发送至当前终端窗格", cx);
                    return;
                }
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
                for p in &t.panes {
                    if p.connected {
                        p.view.read(cx).send_bytes(payload.clone());
                        sent += 1;
                    }
                }
            }
        }
        if sent > 0 {
            if shell_id > 0 {
                let _ = self.services.db.increment_shell_usage(shell_id);
                self.common_shells = self.services.db.list_common_shells().unwrap_or_default();
            }
            self.set_status(format!("已广播命令至 {sent} 个活跃 SSH 终端窗格"), cx);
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

    pub fn request_confirm(&mut self, action: ConfirmAction, cx: &mut Context<Self>) {
        self.pending_confirm = Some(action);
        cx.notify();
    }

    pub fn cancel_confirm(&mut self, cx: &mut Context<Self>) {
        self.pending_confirm = None;
        cx.notify();
    }

    pub fn execute_confirm(&mut self, cx: &mut Context<Self>) {
        let Some(action) = self.pending_confirm.take() else {
            return;
        };
        match action {
            ConfirmAction::DeletePanel { id, .. } => self.delete_panel(id, cx),
            ConfirmAction::DeleteSshHost { id, .. } => self.delete_ssh_host(id, cx),
            ConfirmAction::DeleteProxy { id, .. } => self.delete_proxy(id, cx),
            ConfirmAction::DeletePanelGroup { id, .. } => self.delete_panel_group_action(id, cx),
            ConfirmAction::DeleteSshGroup { id, .. } => self.delete_ssh_group_action(id, cx),
            ConfirmAction::DeleteRecording { id, .. } => self.delete_recording(id, cx),
            ConfirmAction::ClearLockPassword => self.clear_lock_password_action(cx),
            ConfirmAction::CloseAllTabs { .. } => self.close_all_tabs(cx),
        }
    }

    fn render_confirm_modal(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let Some(action) = self.pending_confirm.clone() else {
            return div().into_any_element();
        };
        let theme = cx.theme().clone();
        let (title, body, confirm_label) = match &action {
            ConfirmAction::DeletePanel { title, .. } => (
                "删除宝塔面板",
                format!("确定删除面板「{title}」？仅移除本地绑定记录，不会影响远端服务器。"),
                "确认删除",
            ),
            ConfirmAction::DeleteSshHost { title, .. } => (
                "删除主机",
                format!("确定删除主机「{title}」？删除后需重新添加或通过备份恢复。"),
                "确认删除",
            ),
            ConfirmAction::DeleteProxy { name, .. } => (
                "删除代理",
                format!("确定删除代理「{name}」？使用该代理的面板和主机需重新调整路由。"),
                "确认删除",
            ),
            ConfirmAction::DeletePanelGroup { name, .. } => (
                "删除面板分组",
                format!("确定删除分组「{name}」？该分组下的面板将自动移至「默认」分组。"),
                "确认删除",
            ),
            ConfirmAction::DeleteSshGroup { name, .. } => (
                "删除主机分组",
                format!("确定删除分组「{name}」？该分组下的主机将自动移至「默认」分组。"),
                "确认删除",
            ),
            ConfirmAction::DeleteRecording { label, .. } => (
                "删除录像记录",
                format!("确定删除录像「{label}」？此操作不可撤销。"),
                "确认删除",
            ),
            ConfirmAction::ClearLockPassword => (
                "取消锁屏并明文解密",
                "确定移除管理密码？本地 SQLite 中的全部面板、SSH 与代理敏感凭据将以明文保存。".to_string(),
                "确认取消锁屏",
            ),
            ConfirmAction::CloseAllTabs { count } => (
                "关闭全部会话标签页",
                format!("当前共有 {count} 个已打开的会话/编辑器标签页，确定全部关闭并断开连接吗？"),
                "确认全部关闭",
            ),
        };

        div()
            .id("confirm-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui_kit::hsla(0.0, 0.0, 0.0, 0.5))
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .occlude()
            .child(
                v_flex()
                    .id("confirm-modal-card")
                    .w(px(420.0))
                    .max_w_full()
                    .rounded(px(10.0))
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .overflow_hidden()
                    .occlude()
                    .child(
                        h_flex()
                            .w_full()
                            .px_5()
                            .pt_4()
                            .pb_2()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .size(px(28.0))
                                    .rounded_full()
                                    .bg(theme.danger.opacity(0.14))
                                    .text_color(theme.danger)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(IconName::TriangleAlert),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child(title),
                            ),
                    )
                    .child(
                        div()
                            .px_5()
                            .pb_4()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(body),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .px_5()
                            .py_3()
                            .bg(theme.secondary.opacity(0.45))
                            .border_t_1()
                            .border_color(theme.border)
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("confirm-modal-cancel")
                                    .outline()
                                    .small()
                                    .label("取消")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cancel_confirm(cx);
                                    })),
                            )
                            .child(
                                Button::new("confirm-modal-ok")
                                    .danger()
                                    .small()
                                    .label(confirm_label)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.execute_confirm(cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub fn save_proxy_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ip = self.px_ip.read(cx).value().trim().to_string();
        if ip.is_empty() {
            self.set_status("代理地址（IP / 域名）不能为空", cx);
            return;
        }
        let default_port: u16 = match self.proxy_form_type {
            ProxyType::Http => 8080,
            ProxyType::Https => 8443,
            ProxyType::Socks5 => 1080,
        };
        let port_str = self.px_port.read(cx).value().trim().to_string();
        let port = if port_str.is_empty() {
            default_port
        } else {
            match port_str.parse::<u16>() {
                Ok(p) if p > 0 => p,
                _ => {
                    self.set_status("代理端口必须是 1-65535 的整数", cx);
                    return;
                }
            }
        };
        let name = self.px_name.read(cx).value().trim().to_string();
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
        let saved_proxy_id = self.editing_proxy_id;
        if updated {
            // Recycle active gateways bound to this proxy so edited host/port/auth takes effect.
            let affected_panel_ids: Vec<i64> = self
                .panels
                .iter()
                .filter(|p| p.proxy_id == saved_proxy_id)
                .map(|p| p.panel_id)
                .collect();
            if !affected_panel_ids.is_empty() {
                let gw = self.services.gateway.clone();
                self.services.tokio.spawn(async move {
                    for pid in affected_panel_ids {
                        gw.close_panel(pid).await;
                    }
                });
            }
        }
        self.proxies = self.services.db.list_proxies().unwrap_or_default();
        self.reset_proxy_form(window, cx);
        self.set_status(if updated { "代理已更新" } else { "代理已保存" }, cx);
    }

    pub fn delete_proxy(&mut self, proxy_id: i64, cx: &mut Context<Self>) {
        let affected_panel_ids: Vec<i64> = self
            .panels
            .iter()
            .filter(|p| p.proxy_id == proxy_id)
            .map(|p| p.panel_id)
            .collect();
        let _ = self.services.db.delete_proxy(proxy_id);
        self.proxies = self.services.db.list_proxies().unwrap_or_default();
        self.panels = self.services.db.list_panels(None, None).unwrap_or_default();
        self.proxy_latencies.remove(&proxy_id);
        if !affected_panel_ids.is_empty() {
            let gw = self.services.gateway.clone();
            self.services.tokio.spawn(async move {
                for pid in affected_panel_ids {
                    gw.close_panel(pid).await;
                }
            });
        }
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
                let settings = self.settings.clone();
                let view = cx.new(|cx| {
                    let mut v = TerminalView::new_with_settings(tokio_handle, bus, &settings, cx);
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

    pub fn apply_appearance_settings(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        crate::theme_sync::apply_oxide_theme_to_gpui(&self.settings, window, cx);
        self.apply_terminal_settings_to_all_views(cx);
    }

    pub fn apply_terminal_settings_to_all_views(&self, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        for tab in &self.tabs {
            match tab {
                WorkspaceTab::Terminal(t) => {
                    for p in &t.panes {
                        p.view.update(cx, |v, cx| v.apply_settings(&settings, cx));
                    }
                }
                WorkspaceTab::Replay(r) => {
                    r.view.update(cx, |v, cx| v.apply_settings(&settings, cx));
                }
                _ => {}
            }
        }
        let _ = self.services.db.save_settings(&self.settings);
        cx.notify();
    }

    pub fn apply_ide_settings_to_open_tabs(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wrap = self.settings.ide_word_wrap;
        for tab in &self.tabs {
            if let WorkspaceTab::MiniIde(ide) = tab {
                for f in &ide.open_files {
                    f.editor.update(cx, |ed, cx| {
                        ed.set_soft_wrap(wrap, window, cx);
                    });
                }
            }
        }
        let _ = self.services.db.save_settings(&self.settings);
        cx.notify();
    }

    pub fn set_appearance_mode(
        &mut self,
        mode: AppearanceMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings.appearance_mode = mode;
        match mode {
            AppearanceMode::Light => {
                self.settings.dark_mode = false;
                self.appearance_edit_dark = false;
            }
            AppearanceMode::Dark => {
                self.settings.dark_mode = true;
                self.appearance_edit_dark = true;
            }
            AppearanceMode::FollowSystem => {
                let sys_dark = matches!(
                    window.appearance(),
                    gpui_kit::WindowAppearance::Dark | gpui_kit::WindowAppearance::VibrantDark
                );
                self.settings.dark_mode = sys_dark;
                self.appearance_edit_dark = sys_dark;
            }
        }
        self.apply_appearance_settings(Some(window), cx);
        let label = match mode {
            AppearanceMode::Light => "浅色",
            AppearanceMode::Dark => "深色",
            AppearanceMode::FollowSystem => "跟随系统",
        };
        self.set_status(format!("已切换外观模式: {label}"), cx);
    }

    pub fn set_scheme_app_theme(
        &mut self,
        for_dark: bool,
        theme_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if for_dark {
            self.settings.app_theme_dark = theme_id.to_string();
        } else {
            self.settings.app_theme_light = theme_id.to_string();
        }
        if self.settings.dark_mode == for_dark {
            self.apply_appearance_settings(Some(window), cx);
        } else {
            let _ = self.services.db.save_settings(&self.settings);
            cx.notify();
        }
    }

    pub fn set_scheme_terminal_theme(
        &mut self,
        for_dark: bool,
        theme_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if for_dark {
            self.settings.terminal_theme_dark = theme_id.to_string();
        } else {
            self.settings.terminal_theme_light = theme_id.to_string();
        }
        if self.settings.dark_mode == for_dark {
            self.apply_appearance_settings(Some(window), cx);
        } else {
            let _ = self.services.db.save_settings(&self.settings);
            cx.notify();
        }
    }

    pub fn apply_unified_oxide_theme(
        &mut self,
        theme_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_light = is_theme_light(theme_id, &self.settings.custom_themes);
        self.settings.dark_mode = !is_light;
        self.settings.appearance_mode = if is_light {
            AppearanceMode::Light
        } else {
            AppearanceMode::Dark
        };
        self.appearance_edit_dark = !is_light;
        if is_light {
            self.settings.app_theme_light = theme_id.to_string();
            self.settings.terminal_theme_light = theme_id.to_string();
        } else {
            self.settings.app_theme_dark = theme_id.to_string();
            self.settings.terminal_theme_dark = theme_id.to_string();
        }
        self.apply_appearance_settings(Some(window), cx);
        let label = bt_core::theme_display_name(theme_id, &self.settings.custom_themes);
        self.set_status(format!("已应用 OxideTerm 主题: {label}"), cx);
    }

    pub fn import_custom_theme_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("导入 OxideTerm 自定义主题 JSON".into()),
        });
        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let parsed = std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|s| serde_json::from_str::<CustomThemeDef>(&s).map_err(|e| e.to_string()));
            let _ = win_handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |ws, cx| match parsed {
                    Ok(def) => {
                        let id = def.id.clone();
                        let name = def.name.clone();
                        ws.settings.custom_themes.retain(|c| c.id != id);
                        ws.settings.custom_themes.push(def);
                        ws.apply_unified_oxide_theme(&id, window, cx);
                        ws.set_status(format!("已导入自定义主题「{name}」"), cx);
                    }
                    Err(e) => ws.set_status(format!("导入主题 JSON 失败: {e}"), cx),
                });
            });
        })
        .detach();
    }

    pub fn export_current_theme_dialog(&mut self, cx: &mut Context<Self>) {
        let active_id = self.settings.active_app_theme_id().to_string();
        let display = bt_core::theme_display_name(&active_id, &self.settings.custom_themes);
        let tokens = self.settings.resolve_theme_tokens();
        let def = CustomThemeDef {
            id: format!("custom-{active_id}"),
            name: format!("{display} (Export)"),
            is_light: tokens.ui.is_light(),
            ui: Some(tokens.ui),
            terminal: tokens.terminal,
        };
        let json = match serde_json::to_string_pretty(&def) {
            Ok(s) => s,
            Err(e) => {
                self.set_status(format!("导出序列化失败: {e}"), cx);
                return;
            }
        };
        let fname = format!("{active_id}-theme.json");
        let rx = cx.prompt_for_new_path(&self.services.downloads_dir, Some(&fname));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(dest))) = rx.await else {
                return;
            };
            let res = std::fs::write(&dest, json);
            let _ = this.update(cx, |ws, cx| match res {
                Ok(_) => ws.set_status(format!("已导出主题 JSON 至 {}", dest.display()), cx),
                Err(e) => ws.set_status(format!("导出主题失败: {e}"), cx),
            });
        })
        .detach();
    }

    pub fn add_highlight_rule_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = self.hl_label_input.read(cx).value().trim().to_string();
        let pattern = self.hl_pattern_input.read(cx).value().trim().to_string();
        let fg_hex = self.hl_fg_input.read(cx).value().trim().to_string();
        if label.is_empty() || pattern.is_empty() {
            self.set_status("高亮规则名称和正则表达式不能为空", cx);
            return;
        }
        if let Err(e) = regex::Regex::new(&pattern) {
            self.set_status(format!("正则表达式语法错误: {e}"), cx);
            return;
        }
        let fg = if fg_hex.starts_with('#') && fg_hex.len() == 7 {
            fg_hex
        } else {
            "#E5C07B".to_string()
        };
        self.settings
            .terminal_highlight_rules
            .push(TerminalHighlightRule {
                id: format!("hl-{}", Uuid::new_v4().simple()),
                label: label.clone(),
                pattern,
                case_sensitive: false,
                enabled: true,
                fg_hex: fg,
                bg_hex: String::new(),
                bold: true,
            });
        self.hl_label_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.hl_pattern_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.apply_terminal_settings_to_all_views(cx);
        self.set_status(format!("已添加语义高亮规则「{label}」"), cx);
    }

    pub fn add_trigger_rule_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.trig_name_input.read(cx).value().trim().to_string();
        let pattern = self.trig_pattern_input.read(cx).value().trim().to_string();
        let val = self.trig_value_input.read(cx).value().trim().to_string();
        if name.is_empty() || pattern.is_empty() {
            self.set_status("触发器名称与匹配模式不能为空", cx);
            return;
        }
        if self.new_trigger_regex {
            if let Err(e) = regex::Regex::new(&pattern) {
                self.set_status(format!("触发器正则无效: {e}"), cx);
                return;
            }
        }
        let action = match self.new_trigger_action_kind {
            1 => TriggerAction::SendText {
                text: val,
                append_enter: true,
            },
            2 => TriggerAction::OpenUrl {
                url: if val.is_empty() { "${match}".into() } else { val },
            },
            _ => TriggerAction::Notify {
                title: name.clone(),
                message: if val.is_empty() { "${match}".into() } else { val },
            },
        };
        self.settings.terminal_triggers.push(TerminalTriggerRule {
            id: format!("trg-{}", Uuid::new_v4().simple()),
            name: name.clone(),
            pattern,
            mode: if self.new_trigger_regex {
                TriggerMatchMode::Regex
            } else {
                TriggerMatchMode::Literal
            },
            case_sensitive: false,
            enabled: true,
            cooldown_ms: 2000,
            action,
        });
        self.trig_name_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.trig_pattern_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.trig_value_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.apply_terminal_settings_to_all_views(cx);
        self.set_status(format!("已添加终端触发器「{name}」"), cx);
    }

    pub fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.dark_mode = !self.settings.dark_mode;
        self.settings.appearance_mode = if self.settings.dark_mode {
            AppearanceMode::Dark
        } else {
            AppearanceMode::Light
        };
        self.appearance_edit_dark = self.settings.dark_mode;
        self.apply_appearance_settings(Some(window), cx);
    }

    pub fn adjust_terminal_font(&mut self, delta: f32, cx: &mut Context<Self>) {
        self.settings.terminal_font_size =
            (self.settings.terminal_font_size + delta).clamp(10.0, 24.0);
        self.apply_terminal_settings_to_all_views(cx);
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

    pub fn close_tab(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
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
        let mut removed = Vec::new();
        for tab in std::mem::take(&mut self.tabs) {
            if tab.id() == keep_id {
                kept.push(tab);
            } else {
                removed.push(tab);
            }
        }
        self.tabs = kept;
        for tab in removed {
            self.teardown_tab(tab, cx);
        }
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

    fn is_ssh_client_still_referenced(&self, client: &Arc<SshClient>) -> bool {
        self.tabs.iter().any(|tab| match tab {
            WorkspaceTab::Terminal(t) => t
                .panes
                .iter()
                .any(|p| p.ssh_client.as_ref().is_some_and(|c| Arc::ptr_eq(c, client))),
            WorkspaceTab::MiniIde(m) => {
                m.ssh_client.as_ref().is_some_and(|c| Arc::ptr_eq(c, client))
            }
            _ => false,
        })
    }

    fn teardown_tab(
        &self,
        removed: WorkspaceTab,
        #[cfg_attr(not(feature = "webview"), allow(unused_variables))] cx: &mut Context<Self>,
    ) {
        match removed {
            WorkspaceTab::Terminal(t) => {
                let mut disconnected: Vec<Arc<SshClient>> = Vec::new();
                for pane in t.panes {
                    if let Some(client) = pane.ssh_client {
                        let already = disconnected.iter().any(|d| Arc::ptr_eq(d, &client));
                        if !already && !self.is_ssh_client_still_referenced(&client) {
                            disconnected.push(client.clone());
                            self.services.tokio.spawn(async move {
                                let _ = client.disconnect().await;
                            });
                        }
                    }
                    if let Some(rid) = pane.active_record_id {
                        let _ = self
                            .services
                            .db
                            .finish_recording(rid, chrono::Utc::now().timestamp());
                    }
                }
            }
            WorkspaceTab::MiniIde(m) => {
                if let Some(client) = m.ssh_client {
                    if !self.is_ssh_client_still_referenced(&client) {
                        self.services.tokio.spawn(async move {
                            let _ = client.disconnect().await;
                        });
                    }
                }
            }
            WorkspaceTab::PanelWebView(p) => {
                #[cfg(feature = "webview")]
                if let Some(wv) = p.webview {
                    wv.update(cx, |v, _| v.hide());
                }
                let pid = p.panel_id;
                let still_referenced = self
                    .tabs
                    .iter()
                    .any(|t| matches!(t, WorkspaceTab::PanelWebView(other) if other.panel_id == pid));
                if !still_referenced {
                    let gw = self.services.gateway.clone();
                    self.services.tokio.spawn(async move {
                        gw.close_panel(pid).await;
                    });
                }
            }
            _ => {}
        }
    }

    pub fn hide_inactive_webviews(&self, cx: &mut Context<Self>) {
        let show_stage = !self.locked && self.active_section == ActivitySection::Terminals;
        for tab in &self.tabs {
            match tab {
                WorkspaceTab::PanelWebView(p) => {
                    #[cfg(feature = "webview")]
                    {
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
                    #[cfg(not(feature = "webview"))]
                    let _ = p;
                }
                WorkspaceTab::Terminal(t) => {
                    let tab_visible = show_stage && self.active_tab_id == Some(t.id);
                    for pane in &t.panes {
                        let vis = if !tab_visible {
                            TerminalVisibility::Background
                        } else if pane.pane_id == t.active_pane_id {
                            TerminalVisibility::VisibleActive
                        } else {
                            TerminalVisibility::VisibleInactive
                        };
                        pane.view.update(cx, |v, cx| v.set_visibility(vis, cx));
                    }
                }
                _ => {}
            }
        }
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
        let scope = self.tab_scope_filter;
        let zen = self.zen_mode;

        let scope_options = [
            TabScopeFilter::All,
            TabScopeFilter::Terminals,
            TabScopeFilter::MiniIde,
            TabScopeFilter::Panels,
            TabScopeFilter::Replays,
        ];

        h_flex()
            .w_full()
            .h(px(34.0))
            .px_2()
            .bg(theme.title_bar)
            .border_b_1()
            .border_color(theme.border)
            .items_center()
            .justify_between()
            .gap_1p5()
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .gap_1p5()
                    .items_center()
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .px_1p5()
                            .gap_1()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .font_bold()
                                    .text_color(theme.foreground)
                                    .child("BT-Native"),
                            ),
                    )
                    .child(div().flex_shrink_0().h(px(14.0)).w(px(1.0)).bg(theme.border))
                    // OxideTerm Tab Scope Filter Strip
                    .when(has_tabs, |row| {
                        row.child(
                            h_flex()
                                .flex_shrink_0()
                                .gap_0p5()
                                .items_center()
                                .children(scope_options.into_iter().filter_map(|opt| {
                                    let count = self.tabs.iter().filter(|t| opt.matches(t)).count();
                                    if opt != TabScopeFilter::All && count == 0 && scope != opt {
                                        return None;
                                    }
                                    let active_opt = scope == opt;
                                    Some(
                                        h_flex()
                                            .id(format!("scope-{opt:?}"))
                                            .px_1p5()
                                            .h(px(22.0))
                                            .rounded(px(4.0))
                                            .items_center()
                                            .gap_1()
                                            .cursor_pointer()
                                            .bg(if active_opt {
                                                theme.secondary
                                            } else {
                                                theme.transparent
                                            })
                                            .text_xs()
                                            .text_color(if active_opt {
                                                theme.foreground
                                            } else {
                                                theme.muted_foreground
                                            })
                                            .hover(|s| s.bg(theme.list_hover))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.tab_scope_filter = opt;
                                                cx.notify();
                                            }))
                                            .child(opt.label())
                                            .when(count > 0, |el| {
                                                el.child(
                                                    div()
                                                        .text_color(theme.muted_foreground)
                                                        .child(format!("{count}")),
                                                )
                                            }),
                                    )
                                })),
                        )
                        .child(div().flex_shrink_0().h(px(14.0)).w(px(1.0)).bg(theme.border))
                    })
                    // Flush rectangular OxideTerm tab strip with 2px top accent bar & unread/bell dots
                    .child(
                        h_flex()
                            .id("top-tab-strip")
                            .flex_1()
                            .min_w(px(0.0))
                            .h_full()
                            .items_center()
                            .overflow_hidden()
                            .children(self.tabs.iter().filter(|t| scope.matches(t)).map(|tab| {
                                let tid = tab.id();
                                let selected = self.active_section == ActivitySection::Terminals
                                    && active_id == Some(tid);
                                let (icon, pane_badge, has_unread, has_bell, dirty) = match tab {
                                    WorkspaceTab::Terminal(tt) => (
                                        IconName::Terminal,
                                        (tt.panes.len() > 1).then_some(format!("×{}", tt.panes.len())),
                                        tt.has_unread(),
                                        tt.has_bell(),
                                        false,
                                    ),
                                    WorkspaceTab::MiniIde(m) => (
                                        IconName::Code,
                                        None,
                                        false,
                                        false,
                                        m.open_files.iter().any(|f| f.is_dirty(cx)),
                                    ),
                                    WorkspaceTab::PanelWebView(_) => {
                                        (IconName::Globe, None, false, false, false)
                                    }
                                    WorkspaceTab::RemoteEditor(_) => {
                                        (IconName::FileText, None, false, false, false)
                                    }
                                    WorkspaceTab::Replay(_) => {
                                        (IconName::Video, None, false, false, false)
                                    }
                                };
                                v_flex()
                                    .id(format!("tab-{tid}"))
                                    .h_full()
                                    .max_w(px(196.0))
                                    .min_w(px(72.0))
                                    .bg(if selected { theme.tab_active } else { theme.tab })
                                    .border_r_1()
                                    .border_color(theme.border.opacity(0.75))
                                    .cursor_pointer()
                                    .hover(|s| {
                                        if selected {
                                            s
                                        } else {
                                            s.bg(theme.list_hover)
                                        }
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.active_section = ActivitySection::Terminals;
                                        this.active_tab_id = Some(tid);
                                        if let Some(WorkspaceTab::Terminal(tt)) =
                                            this.tabs.iter_mut().find(|t| t.id() == tid)
                                        {
                                            tt.clear_alerts();
                                        }
                                        let is_panel = this.tabs.iter().any(|t| {
                                            t.id() == tid && matches!(t, WorkspaceTab::PanelWebView(_))
                                        });
                                        if is_panel
                                            && this.right_drawer_open
                                            && this.right_tool != RightToolSection::Downloads
                                        {
                                            this.right_drawer_open = false;
                                        }
                                        this.hide_inactive_webviews(cx);
                                        cx.notify();
                                    }))
                                    // Crisp 2px top accent bar (OxideTerm active tab signature)
                                    .child(div().w_full().h(px(2.0)).bg(if selected {
                                        theme.primary
                                    } else {
                                        theme.transparent
                                    }))
                                    .child(
                                        h_flex()
                                            .flex_1()
                                            .w_full()
                                            .px_2()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_color(if selected {
                                                        theme.primary
                                                    } else {
                                                        theme.muted_foreground
                                                    })
                                                    .child(icon),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .truncate()
                                                    .text_xs()
                                                    .font_medium()
                                                    .text_color(if selected {
                                                        theme.tab_active_foreground
                                                    } else {
                                                        theme.tab_foreground
                                                    })
                                                    .child(tab.title()),
                                            )
                                            .when_some(pane_badge, |el, b| {
                                                el.child(
                                                    div()
                                                        .px_1()
                                                        .rounded(px(3.0))
                                                        .bg(theme.secondary)
                                                        .text_xs()
                                                        .text_color(theme.muted_foreground)
                                                        .child(b),
                                                )
                                            })
                                            .when(dirty, |el| {
                                                el.child(
                                                    div()
                                                        .size(px(6.0))
                                                        .rounded_full()
                                                        .bg(theme.warning),
                                                )
                                            })
                                            .when(!selected && has_bell, |el| {
                                                el.child(
                                                    div()
                                                        .size(px(6.0))
                                                        .rounded_full()
                                                        .bg(theme.warning),
                                                )
                                            })
                                            .when(!selected && !has_bell && has_unread, |el| {
                                                el.child(
                                                    div()
                                                        .size(px(6.0))
                                                        .rounded_full()
                                                        .bg(theme.info),
                                                )
                                            })
                                            .child(
                                                Button::new(format!("close-tab-{tid}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::X)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.close_tab(tid, cx);
                                                    })),
                                            ),
                                    )
                            })),
                    ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .items_center()
                    .child(
                        Button::new("top-cmd-palette-btn")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Search)
                            .label("命令面板")
                            .tooltip("打开 OxideTerm 命令面板 (Ctrl+Shift+P)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_command_palette(window, cx);
                            })),
                    )
                    .child(
                        Button::new("top-zen-btn")
                            .xsmall()
                            .when(zen, |b| b.primary())
                            .when(!zen, |b| b.ghost())
                            .icon(if zen {
                                IconName::Minimize2
                            } else {
                                IconName::Maximize2
                            })
                            .tooltip("切换禅模式 (Ctrl+Shift+Z)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.zen_mode = !this.zen_mode;
                                cx.notify();
                            })),
                    )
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
                                    if this.settings.confirm_close_all_tabs && !this.tabs.is_empty() {
                                        let count = this.tabs.len();
                                        this.request_confirm(
                                            ConfirmAction::CloseAllTabs { count },
                                            cx,
                                        );
                                    } else {
                                        this.close_all_tabs(cx);
                                    }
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
                            .tooltip("切换深浅主题方案")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_theme(window, cx);
                            })),
                    ),
            )
    }

    /// OxideTerm quiet left activity rail (42px width, 30×30px hit targets, 2px×16px outer accent bar).
    fn render_left_rail(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let active = self.active_section;

        let rail_btn = |id: &'static str,
                        icon: IconName,
                        tip: &'static str,
                        sec: ActivitySection,
                        cx: &mut Context<Self>| {
            let selected = active == sec;
            h_flex()
                .w_full()
                .h(px(34.0))
                .items_center()
                .relative()
                .child(
                    div()
                        .w(px(2.0))
                        .h(px(16.0))
                        .rounded_r(px(2.0))
                        .bg(if selected {
                            theme.primary
                        } else {
                            theme.transparent
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Button::new(id)
                                .ghost()
                                .small()
                                .icon(icon)
                                .tooltip(tip)
                                .when(selected, |b| b.text_color(theme.primary))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if sec == ActivitySection::Terminals
                                        && this.active_section == ActivitySection::Terminals
                                    {
                                        let on_panel_tab = this.active_tab_id.is_some_and(|aid| {
                                            this.tabs.iter().any(|t| {
                                                t.id() == aid
                                                    && matches!(t, WorkspaceTab::PanelWebView(_))
                                            })
                                        });
                                        if on_panel_tab {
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
                                })),
                        ),
                )
        };

        let hairline = || div().w(px(16.0)).h(px(1.0)).my_1().bg(theme.border.opacity(0.8));

        v_flex()
            .w(px(42.0))
            .h_full()
            .py_1p5()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .justify_between()
            .items_center()
            .child(
                v_flex()
                    .w_full()
                    .gap_0p5()
                    .items_center()
                    .child(rail_btn("rail-panels", IconName::Server, "宝塔面板多机管理", ActivitySection::Panels, cx))
                    .child(rail_btn("rail-terms", IconName::Terminal, "SSH / RDP 终端与 Mini IDE 工作区", ActivitySection::Terminals, cx))
                    .child(rail_btn("rail-tunnels", IconName::Network, "SSH 隧道 / 跳板机 / 临时直连", ActivitySection::Tunnels, cx))
                    .child(rail_btn("rail-notes", IconName::BookOpen, "Markdown 运维笔记知识库", ActivitySection::Notes, cx))
                    .child(hairline())
                    .child(rail_btn("rail-batch", IconName::Layers, "多机批量运维 (并发脚本)", ActivitySection::Batch, cx))
                    .child(rail_btn("rail-proxies", IconName::Shield, "代理池管理", ActivitySection::Proxies, cx))
                    .child(rail_btn("rail-recs", IconName::Video, "录像审计与回放", ActivitySection::Recordings, cx)),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_0p5()
                    .items_center()
                    .child(hairline())
                    .child(rail_btn("rail-exts", IconName::Sparkles, "引擎能力与扩展模块", ActivitySection::Extensions, cx))
                    .child(rail_btn("rail-settings", IconName::Settings, "OxideTerm 外观 / 终端 / IDE / 安全设置", ActivitySection::Settings, cx)),
            )
    }

    /// OxideTerm quiet right contextual tool rail (42px width, 2px×16px right outer accent bar).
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
            h_flex()
                .w_full()
                .h(px(34.0))
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Button::new(id)
                                .ghost()
                                .small()
                                .icon(icon)
                                .tooltip(tip)
                                .when(selected, |b| b.text_color(theme.primary))
                                .on_click(cx.listener(move |this, _, _, cx| {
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
                                })),
                        ),
                )
                .child(
                    div()
                        .w(px(2.0))
                        .h(px(16.0))
                        .rounded_l(px(2.0))
                        .bg(if selected {
                            theme.primary
                        } else {
                            theme.transparent
                        }),
                )
        };

        v_flex()
            .w(px(42.0))
            .h_full()
            .py_1p5()
            .gap_0p5()
            .bg(theme.sidebar)
            .border_l_1()
            .border_color(theme.border)
            .items_center()
            .child(tool_btn("rt-sftp", IconName::FolderOpen, "SFTP 文件管理器", RightToolSection::Sftp, cx))
            .child(tool_btn("rt-xfer", IconName::ArrowUpDown, "SFTP 传输队列 & 自动回传", RightToolSection::Transfers, cx))
            .child(tool_btn("rt-mon", IconName::Activity, "远程主机运维 (监控/进程/端口/服务/Docker/GPU)", RightToolSection::Monitor, cx))
            .child(tool_btn("rt-ai", IconName::Bot, "AI 终端运维助手", RightToolSection::Ai, cx))
            .child(tool_btn("rt-snip", IconName::Command, "快捷命令 & 参数化广播", RightToolSection::Snippets, cx))
            .child(tool_btn("rt-rec", IconName::Video, "会话录像", RightToolSection::Recording, cx))
            .child(tool_btn("rt-dl", IconName::Download, "面板下载管理器", RightToolSection::Downloads, cx))
    }

    fn render_active_tab_stage(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(active_id) = self.active_tab_id else {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_3()
                .child(
                    div()
                        .size(px(48.0))
                        .rounded_full()
                        .bg(theme.secondary)
                        .border_1()
                        .border_color(theme.border)
                        .text_color(theme.muted_foreground)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(IconName::Terminal),
                )
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .text_color(theme.foreground)
                        .child("多机终端、Mini IDE 与面板工作区"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("双击左侧主机建立分屏 SSH 终端，点击主机行的「IDE」打开远程 Mini IDE，或按 Ctrl+Shift+P 呼出命令面板。"),
                )
                .child(
                    h_flex()
                        .pt_1()
                        .gap_2()
                        .child(
                            Button::new("empty-stage-new-ssh")
                                .primary()
                                .small()
                                .icon(IconName::Plus)
                                .label("新建主机")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_add_ssh_modal(window, cx);
                                })),
                        )
                        .child(
                            Button::new("empty-stage-cmd-pal")
                                .outline()
                                .small()
                                .icon(IconName::Search)
                                .label("命令面板 (Ctrl+Shift+P)")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_command_palette(window, cx);
                                })),
                        )
                        .child(
                            Button::new("empty-stage-go-panels")
                                .outline()
                                .small()
                                .icon(IconName::Server)
                                .label("前往面板管理")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.active_section = ActivitySection::Panels;
                                    this.hide_inactive_webviews(cx);
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element();
        };

        let Some(tab) = self.tabs.iter().find(|t| t.id() == active_id) else {
            return div().size_full().into_any_element();
        };

        match tab {
            WorkspaceTab::Terminal(_) => self.render_oxide_terminal_stage(active_id, cx),
            WorkspaceTab::MiniIde(_) => self.render_mini_ide_stage(active_id, window, cx),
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
                #[cfg(not(feature = "webview"))]
                let local_url = p.local_url.clone();
                let load_error = p.load_error.clone();
                let find_open = p.find_open;
                #[cfg(feature = "webview")]
                let wv = p.webview.clone();

                v_flex()
                    .size_full()
                    .when_some(load_error, |el, err| {
                        el.child(
                            h_flex()
                                .h(px(30.0))
                                .px_3()
                                .bg(theme.secondary)
                                .border_b_1()
                                .border_color(theme.border)
                                .items_center()
                                .child(div().text_xs().text_color(theme.danger).child(err)),
                        )
                    })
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
                                v_flex()
                                    .flex_1()
                                    .items_center()
                                    .justify_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_semibold()
                                            .text_color(theme.foreground)
                                            .child(format!("正在连接面板「{}」", p.title)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child("正在通过本地反代网关建立安全连接，请稍候..."),
                                    )
                                    .into_any_element()
                            }
                        }
                        #[cfg(not(feature = "webview"))]
                        {
                            v_flex()
                                .flex_1()
                                .p_4()
                                .gap_2()
                                .items_start()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("当前构建未启用内嵌 WebView 特性，请在外部浏览器中打开。"),
                                )
                                .when(!local_url.is_empty(), |el| {
                                    let u = local_url.clone();
                                    el.child(
                                        Button::new("wv-ext-open")
                                            .outline()
                                            .xsmall()
                                            .icon(IconName::ExternalLink)
                                            .label("在外部浏览器打开")
                                            .on_click(move |_, _, _| {
                                                let _ = open::that(&u);
                                            }),
                                    )
                                })
                                .into_any_element()
                        }
                    })
                    .into_any_element()
            }
        }
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let relay_ok = self.services.socks5_addr.is_some();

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
            .child(div().flex_1().min_w(px(0.0)).truncate().child(self.status_message.clone()))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_3()
                    .items_center()
                    .child(format!("会话: {}", self.tabs.len()))
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                div()
                                    .size(px(6.0))
                                    .rounded_full()
                                    .bg(if relay_ok { theme.success } else { theme.muted_foreground }),
                            )
                            .child(if relay_ok { "代理中继: 就绪" } else { "代理中继: 离线" }),
                    )
                    .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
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
        let wallpaper_path = self.settings.wallpaper_path.clone();
        let has_wallpaper = !wallpaper_path.is_empty() && std::path::Path::new(&wallpaper_path).exists();
        let wallpaper_fit = match self.settings.wallpaper_sizing {
            WallpaperSizing::Cover => ObjectFit::Cover,
            WallpaperSizing::Contain => ObjectFit::Contain,
            WallpaperSizing::Stretch => ObjectFit::Fill,
            WallpaperSizing::Tile => ObjectFit::None,
        };
        let wallpaper_opacity = self.settings.wallpaper_opacity.clamp(0.05, 1.0);
        let root_bg = if has_wallpaper {
            theme
                .background
                .opacity(self.settings.wallpaper_content_opacity.clamp(0.50, 1.0))
        } else {
            theme.background
        };

        let section = self.active_section;
        let zen = self.zen_mode;
        let show_top_bar = !zen || self.settings.zen_mode_keep_tabbar;
        let active_is_panel_webview = self.active_tab_id.is_some_and(|id| {
            self.tabs
                .iter()
                .any(|t| t.id() == id && matches!(t, WorkspaceTab::PanelWebView(_)))
        });
        let active_is_mini_ide = self.active_tab_id.is_some_and(|id| {
            self.tabs
                .iter()
                .any(|t| t.id() == id && matches!(t, WorkspaceTab::MiniIde(_)))
        });
        let show_ssh_sidebar = !zen
            && section == ActivitySection::Terminals
            && self.ssh_sidebar_open
            && !active_is_panel_webview
            && !active_is_mini_ide;
        let show_right_rail = !zen
            && section == ActivitySection::Terminals
            && !active_is_panel_webview
            && !active_is_mini_ide;
        let right_open = !zen
            && section == ActivitySection::Terminals
            && self.right_drawer_open
            && !active_is_mini_ide
            && (!active_is_panel_webview || self.right_tool == RightToolSection::Downloads);

        let ctx_menu = self.terminal_context_menu.clone();
        let paste_modal = self.paste_edit_modal.clone();
        let param_modal = self.quick_cmd_param_modal.clone();

        v_flex()
            .relative()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.vault.last_activity_at = Instant::now();
                }),
            )
            .on_key_down(cx.listener(Self::handle_global_key_down))
            .when(has_wallpaper, |root| {
                root.child(
                    div()
                        .absolute()
                        .inset_0()
                        .overflow_hidden()
                        .child(
                            img(PathBuf::from(&wallpaper_path))
                                .size_full()
                                .object_fit(wallpaper_fit)
                                .opacity(wallpaper_opacity),
                        ),
                )
            })
            .child(
                v_flex()
                    .relative()
                    .size_full()
                    .bg(root_bg)
                    .when(show_top_bar, |root| root.child(self.render_top_bar(cx)))
                    .child(
                        h_flex()
                            .flex_1()
                            .w_full()
                            .overflow_hidden()
                            .when(!zen, |row| row.child(self.render_left_rail(cx)))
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
                                            self.render_active_tab_stage(window, cx).into_any_element()
                                        }
                                        ActivitySection::Tunnels => {
                                            self.render_tunnels_view(window, cx).into_any_element()
                                        }
                                        ActivitySection::Notes => {
                                            self.render_notes_view(window, cx).into_any_element()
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
                            .when(right_open, |row| {
                                row.child(self.render_right_host_tools(window, cx))
                            })
                            .when(show_right_rail, |row| row.child(self.render_right_rail_strip(cx))),
                    )
                    .when(!zen, |root| root.child(self.render_status_bar(cx))),
            )
            // Floating Zen Mode exit pill when top bar is hidden
            .when(zen && !show_top_bar, |root| {
                root.child(
                    div()
                        .absolute()
                        .top(px(8.0))
                        .right(px(12.0))
                        .child(
                            Button::new("zen-exit-float-btn")
                                .outline()
                                .xsmall()
                                .icon(IconName::Minimize2)
                                .label("退出禅模式 (Ctrl+Shift+Z)")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.zen_mode = false;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when(self.show_panel_modal, |root| {
                root.child(self.render_panel_modal(cx))
            })
            .when(self.show_ssh_modal, |root| {
                root.child(self.render_ssh_modal(cx))
            })
            .when(self.pending_confirm.is_some(), |root| {
                root.child(self.render_confirm_modal(cx))
            })
            .when(self.vault.pending_danger.is_some(), |root| {
                root.child(self.render_danger_command_modal(cx))
            })
            .when(self.transfers.preview_modal.is_some(), |root| {
                root.child(self.render_remote_preview_modal(cx))
            })
            .when_some(ctx_menu, |root, menu| {
                root.child(self.render_terminal_context_menu(menu, window, cx))
            })
            .when_some(paste_modal, |root, modal| {
                root.child(self.render_paste_edit_modal(modal, cx))
            })
            .when_some(param_modal, |root, modal| {
                root.child(self.render_quick_cmd_param_modal(modal, cx))
            })
            .when(self.command_palette_open, |root| {
                root.child(self.render_command_palette(cx))
            })
            .into_any_element()
    }
}

#[cfg(all(feature = "webview", target_os = "windows"))]
struct RawParentWindowHandle(wry::raw_window_handle::RawWindowHandle);

#[cfg(all(feature = "webview", target_os = "windows"))]
impl wry::raw_window_handle::HasWindowHandle for RawParentWindowHandle {
    fn window_handle(
        &self,
    ) -> std::result::Result<
        wry::raw_window_handle::WindowHandle<'_>,
        wry::raw_window_handle::HandleError,
    > {
        // SAFETY: Used synchronously on the UI thread while the parent GPUI window is alive.
        Ok(unsafe { wry::raw_window_handle::WindowHandle::borrow_raw(self.0) })
    }
}

/// Builds an initialization script injected into embedded BT-Panel WebViews so that
/// displayed and copied download/share links always use the panel's original upstream
/// origin instead of the local loopback reverse-proxy address (`http://127.0.0.1:<port>`),
/// while keeping actual page navigation, AJAX, and WebSocket traffic routed through the
/// local proxy.
#[cfg(feature = "webview")]
fn panel_origin_rewrite_script(upstream_origin: &str) -> String {
    let origin_json = serde_json::to_string(upstream_origin.trim_end_matches('/'))
        .unwrap_or_else(|_| "\"\"".to_string());
    format!(
        r#"(function(){{
  if (window.__btNativeOriginRewriteInstalled) return;
  window.__btNativeOriginRewriteInstalled = true;
  var UPSTREAM = {origin_json};
  if (!UPSTREAM) return;
  if (window.location.hostname !== '127.0.0.1' || !window.location.port) return;
  var LOCAL_ORIGIN = window.location.origin;
  var LOCAL_HOST = window.location.host;
  var UPSTREAM_URL;
  try {{ UPSTREAM_URL = new URL(UPSTREAM); }} catch (e) {{ return; }}
  var UPSTREAM_HOST = UPSTREAM_URL.host;
  var UPSTREAM_WS = (UPSTREAM_URL.protocol === 'https:' ? 'wss://' : 'ws://') + UPSTREAM_HOST;

  function escRe(s) {{ return s.replace(/[.*+?^${{}}()|[\]\\]/g, '\\$&'); }}
  var localOriginRe = new RegExp(escRe(LOCAL_ORIGIN), 'gi');
  var localHttpsRe = new RegExp('https://' + escRe(LOCAL_HOST), 'gi');
  var localWsRe = new RegExp('wss?://' + escRe(LOCAL_HOST), 'gi');
  var localProtoRelRe = new RegExp('//' + escRe(LOCAL_HOST), 'gi');
  var localBareHostRe = new RegExp('(^|[^\\w.-])' + escRe(LOCAL_HOST) + '(?=$|[/?#\\s"\'<>),;])', 'gi');
  var localUpstreamPortRe = (UPSTREAM_URL.hostname !== '127.0.0.1' && UPSTREAM_URL.port)
    ? new RegExp('https?://127\\.0\\.0\\.1:' + escRe(UPSTREAM_URL.port), 'gi')
    : null;

  function hasLocalRef(text) {{
    if (typeof text !== 'string') return false;
    if (text.indexOf(LOCAL_HOST) !== -1) return true;
    return !!(localUpstreamPortRe && text.indexOf('127.0.0.1:' + UPSTREAM_URL.port) !== -1);
  }}

  function rewrite(text) {{
    if (!hasLocalRef(text)) return text;
    var out = text
      .replace(localOriginRe, UPSTREAM)
      .replace(localHttpsRe, UPSTREAM)
      .replace(localWsRe, UPSTREAM_WS)
      .replace(localProtoRelRe, '//' + UPSTREAM_HOST)
      .replace(localBareHostRe, '$1' + UPSTREAM_HOST);
    if (localUpstreamPortRe) {{
      out = out.replace(localUpstreamPortRe, UPSTREAM);
    }}
    return out;
  }}

  // 1. Rewrite Navigator Clipboard API writes
  if (navigator.clipboard && typeof navigator.clipboard.writeText === 'function') {{
    var origWriteText = navigator.clipboard.writeText.bind(navigator.clipboard);
    try {{
      navigator.clipboard.writeText = function(text) {{
        return origWriteText(rewrite(String(text)));
      }};
    }} catch (_) {{}}
  }}

  // 2. Rewrite DataTransfer.setData (used by custom copy handlers & clipboard.js)
  if (typeof DataTransfer !== 'undefined' && DataTransfer.prototype && DataTransfer.prototype.setData) {{
    var origSetData = DataTransfer.prototype.setData;
    DataTransfer.prototype.setData = function(type, data) {{
      if (hasLocalRef(data)) {{
        data = rewrite(data);
      }}
      return origSetData.call(this, type, data);
    }};
  }}

  // 3. Rewrite default browser copy / document.execCommand('copy') selections
  document.addEventListener('copy', function(e) {{
    if (e.defaultPrevented || !e.clipboardData) return;
    var selected = '';
    var ae = document.activeElement;
    if (ae && (ae.tagName === 'INPUT' || ae.tagName === 'TEXTAREA') && typeof ae.selectionStart === 'number') {{
      selected = String(ae.value || '').slice(ae.selectionStart, ae.selectionEnd);
    }} else if (window.getSelection) {{
      selected = String(window.getSelection() || '');
    }}
    if (selected && hasLocalRef(selected)) {{
      e.clipboardData.setData('text/plain', rewrite(selected));
      e.preventDefault();
    }}
  }}, false);

  // 4. Rewrite programmatic <input>/<textarea> value assignments (share & download link boxes)
  function patchValueSetter(proto) {{
    var desc = proto && Object.getOwnPropertyDescriptor(proto, 'value');
    if (!desc || !desc.set || !desc.get) return;
    Object.defineProperty(proto, 'value', {{
      configurable: true,
      enumerable: desc.enumerable,
      get: desc.get,
      set: function(v) {{
        if (hasLocalRef(v) && this.type !== 'password' && this.type !== 'file') {{
          v = rewrite(v);
        }}
        return desc.set.call(this, v);
      }}
    }});
  }}
  try {{ patchValueSetter(HTMLInputElement.prototype); }} catch (_) {{}}
  try {{ patchValueSetter(HTMLTextAreaElement.prototype); }} catch (_) {{}}

  var origSetAttr = Element.prototype.setAttribute;
  Element.prototype.setAttribute = function(name, value) {{
    if (typeof name === 'string' && hasLocalRef(value)) {{
      var lower = name.toLowerCase();
      if (lower === 'data-clipboard-text' || (lower === 'value' && (this.tagName === 'INPUT' || this.tagName === 'TEXTAREA') && this.type !== 'password' && this.type !== 'file')) {{
        value = rewrite(value);
      }}
    }}
    return origSetAttr.call(this, name, value);
  }};

  // 5. Rewrite displayed text nodes & clipboard attributes dynamically rendered by Vue/jQuery/Layui
  var SKIP_TAGS = {{ SCRIPT: 1, STYLE: 1, NOSCRIPT: 1, TEXTAREA: 1 }};
  function scrubNode(node) {{
    if (!node) return;
    if (node.nodeType === 3) {{
      var parent = node.parentNode;
      if (parent && SKIP_TAGS[parent.nodeName]) return;
      var val = node.nodeValue;
      if (val && hasLocalRef(val)) {{
        var next = rewrite(val);
        if (next !== val) node.nodeValue = next;
      }}
      return;
    }}
    if (node.nodeType !== 1) return;
    if (node.tagName === 'INPUT' || node.tagName === 'TEXTAREA') {{
      if (node.type !== 'password' && node.type !== 'file' && hasLocalRef(node.value)) {{
        var nv = rewrite(node.value);
        if (nv !== node.value) node.value = nv;
      }}
    }}
    if (node.hasAttribute && node.hasAttribute('data-clipboard-text')) {{
      var cb = node.getAttribute('data-clipboard-text');
      if (cb && hasLocalRef(cb)) {{
        node.setAttribute('data-clipboard-text', rewrite(cb));
      }}
    }}
    var children = node.childNodes;
    if (children) {{
      for (var i = 0; i < children.length; i++) scrubNode(children[i]);
    }}
  }}

  function startObserver() {{
    if (!document.documentElement) return;
    scrubNode(document.body || document.documentElement);
    var obs = new MutationObserver(function(mutations) {{
      for (var i = 0; i < mutations.length; i++) {{
        var m = mutations[i];
        if (m.type === 'characterData') {{
          scrubNode(m.target);
        }} else if (m.type === 'attributes') {{
          scrubNode(m.target);
        }} else if (m.addedNodes) {{
          for (var j = 0; j < m.addedNodes.length; j++) scrubNode(m.addedNodes[j]);
        }}
      }}
    }});
    obs.observe(document.documentElement, {{
      childList: true,
      subtree: true,
      characterData: true,
      attributes: true,
      attributeFilter: ['value', 'data-clipboard-text']
    }});
  }}

  if (document.readyState === 'loading') {{
    document.addEventListener('DOMContentLoaded', startObserver, {{ once: true }});
  }} else {{
    startObserver();
  }}
}})();"#
    )
}
