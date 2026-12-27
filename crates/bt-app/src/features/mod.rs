//! Focused domain feature states (P2 architecture refactor inspired by NyaTerm's `AGENTS.md`).
//!
//! Instead of proliferating flat fields on `MainWorkspace`, each domain owns its own
//! cohesive state struct, caches, and form entities:
//! - `RemoteOpsFeatureState`: Telemetry trend histories, Processes, Ports, Services, Docker, GPU
//! - `NetworkTunnelFeatureState`: SSH Tunnels (`-L`/`-R`/`-D`), Jump Host chains, `known_hosts`, Quick-Connect
//! - `TransfersFeatureState`: SFTP Transfer Queue, External Local Editor Watchers, Multi-Format Preview
//! - `SecurityVaultFeatureState`: OTP Authenticator, SSH Keygen, Autofill rules, Generic Cloud Sync, Danger Command Guard, Idle Lock
//! - `AiNotesFeatureState`: AI Assistant chat & config, Ops Notes Markdown tree, Command Autocomplete History, Wallpaper

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use bt_core::{
    AiChatMessage, AiConfig, CommandRiskAssessment, CredentialAutofillRule, DockerOverview,
    GeneratedSshKeypair, GenericSyncConfig, GpuDeviceInfo, KnownHostRecord, OpsNote, OtpEntry,
    PreviewContent, RemotePortEntry, RemoteProcess, RemoteServicesSnapshot, SshKeyKind,
    TelemetryHistory, TransferQueue, TunnelManager, TunnelMode, TunnelRule,
};
use bt_terminal::CommandHistorySuggester;
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::{AppContext, Context, Entity, Window};
use uuid::Uuid;

use crate::state::AppServices;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RemoteOpsSubTab {
    #[default]
    Overview,
    Processes,
    Ports,
    Services,
    Docker,
    Gpu,
}

impl RemoteOpsSubTab {
    pub fn label(self) -> &'static str {
        match self {
            Self::Overview => "概览趋势",
            Self::Processes => "进程",
            Self::Ports => "端口",
            Self::Services => "服务",
            Self::Docker => "Docker",
            Self::Gpu => "GPU",
        }
    }
}

pub struct RemoteOpsFeatureState {
    pub sub_tab: RemoteOpsSubTab,
    pub histories: HashMap<Uuid, TelemetryHistory>,
    pub processes: Vec<RemoteProcess>,
    pub ports: Vec<RemotePortEntry>,
    pub services: Option<RemoteServicesSnapshot>,
    pub docker: Option<DockerOverview>,
    pub docker_logs: Option<(String, String)>,
    pub gpus: Vec<GpuDeviceInfo>,
    pub loading: bool,
    pub last_error: Option<String>,
    pub filter_input: Entity<InputState>,
}

pub struct NetworkTunnelFeatureState {
    pub manager: Arc<TunnelManager>,
    pub rules: Vec<TunnelRule>,
    pub jump_host_map: HashMap<i64, Vec<i64>>,
    pub known_hosts: Vec<KnownHostRecord>,
    pub form_mode: TunnelMode,
    pub form_ssh_id: i64,
    pub form_name: Entity<InputState>,
    pub form_bind_host: Entity<InputState>,
    pub form_bind_port: Entity<InputState>,
    pub form_target_host: Entity<InputState>,
    pub form_target_port: Entity<InputState>,
    pub quick_connect_input: Entity<InputState>,
    pub jump_selected_host_id: i64,
    pub jump_selected_bastion_id: i64,
}

#[derive(Clone)]
pub struct RemotePreviewModal {
    pub title: String,
    pub remote_path: String,
    pub content: PreviewContent,
}

pub struct TransfersFeatureState {
    pub queue: Arc<TransferQueue>,
    pub external_watchers: HashMap<String, Arc<AtomicBool>>,
    pub preview_modal: Option<RemotePreviewModal>,
}

#[derive(Clone)]
pub enum DangerDispatchTarget {
    TerminalSingle { tab_id: Uuid },
    TerminalBroadcastAll,
    TerminalTabMultiline { tab_id: Uuid },
    BatchSelectedScript,
}

#[derive(Clone)]
pub struct DangerCommandConfirm {
    pub command: String,
    pub risk: CommandRiskAssessment,
    pub target_summary: String,
    pub target: DangerDispatchTarget,
}

pub struct SecurityVaultFeatureState {
    pub otp_entries: Vec<OtpEntry>,
    pub autofill_rules: Vec<CredentialAutofillRule>,
    pub generic_sync: GenericSyncConfig,
    pub keygen_kind: SshKeyKind,
    pub generated_keypair: Option<GeneratedSshKeypair>,
    pub pending_danger: Option<DangerCommandConfirm>,
    pub last_activity_at: Instant,
    pub autofill_cooldowns: HashMap<(Uuid, String), Instant>,

    // Inputs
    pub otp_uri_input: Entity<InputState>,
    pub otp_label_input: Entity<InputState>,
    pub otp_secret_input: Entity<InputState>,
    pub keygen_comment_input: Entity<InputState>,
    pub keygen_pass_input: Entity<InputState>,
    pub af_name_input: Entity<InputState>,
    pub af_regex_input: Entity<InputState>,
    pub af_secret_input: Entity<InputState>,
    pub gsync_url_input: Entity<InputState>,
    pub gsync_user_input: Entity<InputState>,
    pub gsync_token_input: Entity<InputState>,
    pub gsync_pass_input: Entity<InputState>,
}

pub struct AiNotesFeatureState {
    pub ai_config: AiConfig,
    pub agent_mode: bool,
    pub messages: Vec<AiChatMessage>,
    pub thinking: bool,
    pub chat_input: Entity<InputState>,
    pub ai_url_input: Entity<InputState>,
    pub ai_key_input: Entity<InputState>,
    pub ai_model_input: Entity<InputState>,

    pub notes: Vec<OpsNote>,
    pub active_note_id: Option<String>,
    pub note_preview: bool,
    pub note_title_input: Entity<InputState>,
    pub note_folder_input: Entity<InputState>,
    pub note_editor: Entity<TextareaState>,
    pub note_search_input: Entity<InputState>,

    pub cmd_history: CommandHistorySuggester,
}

fn mk_feat_input<V: 'static>(
    ph: &'static str,
    def: &str,
    masked: bool,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<InputState> {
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
}

impl RemoteOpsFeatureState {
    pub fn new<V: 'static>(window: &mut Window, cx: &mut Context<V>) -> Self {
        Self {
            sub_tab: RemoteOpsSubTab::Overview,
            histories: HashMap::new(),
            processes: Vec::new(),
            ports: Vec::new(),
            services: None,
            docker: None,
            docker_logs: None,
            gpus: Vec::new(),
            loading: false,
            last_error: None,
            filter_input: mk_feat_input("筛选进程 / 端口 / 服务 / 容器...", "", false, window, cx),
        }
    }
}

impl NetworkTunnelFeatureState {
    pub fn new<V: 'static>(
        services: &AppServices,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let rules: Vec<TunnelRule> = services.db.load_json_meta("ssh_tunnels");
        let jump_host_map: HashMap<i64, Vec<i64>> = services.db.load_json_meta("ssh_jump_hosts");
        let known_hosts: Vec<KnownHostRecord> = services.db.load_json_meta("known_hosts");
        Self {
            manager: Arc::new(TunnelManager::new()),
            rules,
            jump_host_map,
            known_hosts,
            form_mode: TunnelMode::Local,
            form_ssh_id: 0,
            form_name: mk_feat_input("隧道名称 (如 MySQL 转发)", "", false, window, cx),
            form_bind_host: mk_feat_input("监听地址", "127.0.0.1", false, window, cx),
            form_bind_port: mk_feat_input("监听端口", "13306", false, window, cx),
            form_target_host: mk_feat_input("目标主机", "127.0.0.1", false, window, cx),
            form_target_port: mk_feat_input("目标端口", "3306", false, window, cx),
            quick_connect_input: mk_feat_input(
                "快速直连: ssh://root@IP:22 · telnet://IP:23 · local://powershell",
                "",
                false,
                window,
                cx,
            ),
            jump_selected_host_id: 0,
            jump_selected_bastion_id: 0,
        }
    }
}

impl TransfersFeatureState {
    pub fn new(concurrency: usize) -> Self {
        Self {
            queue: Arc::new(TransferQueue::new(concurrency)),
            external_watchers: HashMap::new(),
            preview_modal: None,
        }
    }
}

impl SecurityVaultFeatureState {
    pub fn new<V: 'static>(
        services: &AppServices,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let otp_entries: Vec<OtpEntry> = services.db.load_json_meta("otp_entries");
        let autofill_rules: Vec<CredentialAutofillRule> =
            services.db.load_json_meta("credential_autofill_rules");
        let generic_sync: GenericSyncConfig = services.db.load_json_meta("generic_sync_config");
        let gs_url = generic_sync.endpoint_url.clone();
        let gs_user = generic_sync.username.clone();
        let gs_tok = generic_sync.secret_token.clone();
        let gs_pass = generic_sync.encryption_passphrase.clone();

        Self {
            otp_entries,
            autofill_rules,
            generic_sync,
            keygen_kind: SshKeyKind::Ed25519,
            generated_keypair: None,
            pending_danger: None,
            last_activity_at: Instant::now(),
            autofill_cooldowns: HashMap::new(),

            otp_uri_input: mk_feat_input("粘贴 otpauth://totp/... URI 快速导入", "", false, window, cx),
            otp_label_input: mk_feat_input("备注名称 (如 Prod Root)", "", false, window, cx),
            otp_secret_input: mk_feat_input("Base32 Secret 密钥", "", true, window, cx),
            keygen_comment_input: mk_feat_input("密钥备注 (如 ops@bt-native)", "ops@bt-native", false, window, cx),
            keygen_pass_input: mk_feat_input("私钥口令 (可选，留空无密码)", "", true, window, cx),
            af_name_input: mk_feat_input("规则名 (如 sudo 口令)", "", false, window, cx),
            af_regex_input: mk_feat_input("匹配终端提示正则 (如 \\[sudo\\] password)", r"\[sudo\] password", false, window, cx),
            af_secret_input: mk_feat_input("自动填充内容", "", true, window, cx),
            gsync_url_input: mk_feat_input("WebDAV/S3 完整文件 URL 或 GitHub Gist ID", &gs_url, false, window, cx),
            gsync_user_input: mk_feat_input("用户名 (WebDAV 可选)", &gs_user, false, window, cx),
            gsync_token_input: mk_feat_input("密码 / Bearer Token / GitHub PAT", &gs_tok, true, window, cx),
            gsync_pass_input: mk_feat_input("端到端快照加密口令 (至少 4 位)", &gs_pass, true, window, cx),
        }
    }
}

impl AiNotesFeatureState {
    pub fn new<V: 'static>(
        services: &AppServices,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let ai_config: AiConfig = services.db.load_json_meta("ai_config");
        let mut notes: Vec<OpsNote> = services.db.load_json_meta("ops_notes");
        if notes.is_empty() {
            notes.push(OpsNote {
                id: "welcome-note".into(),
                title: "运维排障速查笔记".into(),
                folder: "默认".into(),
                content: "# 运维排障速查笔记\n\n- `ss -tulnp` 查看所有监听端口\n- `journalctl -u nginx -n 100 --no-pager` 查看 Nginx 最近日志\n- `df -h && free -h` 检查磁盘与内存\n".into(),
                updated_at: chrono::Utc::now().timestamp(),
            });
        }
        let first_note = notes.first().cloned();
        let active_note_id = first_note.as_ref().map(|n| n.id.clone());
        let init_title = first_note.as_ref().map(|n| n.title.as_str()).unwrap_or("");
        let init_folder = first_note.as_ref().map(|n| n.folder.as_str()).unwrap_or("默认");
        let init_body = first_note.as_ref().map(|n| n.content.clone()).unwrap_or_default();

        let note_editor = cx.new(|cx| {
            let mut ta = TextareaState::new(window, cx)
                .placeholder("在此编写 Markdown 运维笔记（自动保存到本地 SQLite）...")
                .auto_grow(14, 40);
            if !init_body.is_empty() {
                ta = ta.default_value(init_body);
            }
            ta
        });

        let ai_url = ai_config.base_url.clone();
        let ai_key = ai_config.api_key.clone();
        let ai_model = ai_config.model.clone();

        let mut cmd_history = CommandHistorySuggester::new(200);
        for preset in [
            "systemctl status nginx",
            "docker ps -a",
            "docker compose logs --tail 100",
            "ss -tulnp",
            "df -h && free -h",
            "journalctl -xe --no-pager | tail -n 80",
            "tail -f /var/log/syslog",
        ] {
            cmd_history.record(preset);
        }

        Self {
            ai_config,
            agent_mode: false,
            messages: Vec::new(),
            thinking: false,
            chat_input: mk_feat_input("向 AI 提问、生成命令或排障 (回车发送)...", "", false, window, cx),
            ai_url_input: mk_feat_input("API Base URL (如 https://api.openai.com/v1)", &ai_url, false, window, cx),
            ai_key_input: mk_feat_input("API Key (Ollama 本地可留空)", &ai_key, true, window, cx),
            ai_model_input: mk_feat_input("模型名 (如 gpt-4o-mini / deepseek-chat)", &ai_model, false, window, cx),

            notes,
            active_note_id,
            note_preview: false,
            note_title_input: mk_feat_input("笔记标题", init_title, false, window, cx),
            note_folder_input: mk_feat_input("分组目录", init_folder, false, window, cx),
            note_editor,
            note_search_input: mk_feat_input("搜索笔记标题或正文...", "", false, window, cx),
            cmd_history,
        }
    }
}

/// Applies or removes Windows Launch-at-Login registry entry (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`).
pub fn set_windows_launch_at_login(enabled: bool) -> std::result::Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use winreg::RegKey;
        use winreg::enums::*;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (run_key, _) = hkcu
            .create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")
            .map_err(|e| e.to_string())?;
        if enabled {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let val = format!("\"{}\"", exe.display());
            run_key
                .set_value("BT-Native", &val)
                .map_err(|e| e.to_string())?;
        } else {
            let _ = run_key.delete_value("BT-Native");
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = enabled;
        Ok(())
    }
}
