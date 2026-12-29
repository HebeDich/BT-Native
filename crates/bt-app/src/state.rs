//! Shared application state, runtime services, OxideTerm split-pane terminal models,
//! Mini IDE workspace state, and tab/rail models for `bt-app`.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use bt_core::{
    AppSettings, BtDatabase, EventBus, ExtensionRegistry, HostMonitor, HostTelemetry,
    IdeSearchMatch, ProjectFileIndex, RemoteDirEntry, RemoteUser, SftpClient, Socks5RelayServer,
    SshClient, TextFileFormat, default_data_dir, register_default_extensions,
};
use bt_proxy::PanelGatewayManager;
use bt_terminal::{SessionLogger, SessionRecorder, TerminalView};
use gpui_kit::{
    Entity, SharedString,
    component::{
        calendar::Date,
        date_picker::DateRangePreset,
        input::{EditorState, InputState},
    },
};
use tokio::runtime::Runtime;
use uuid::Uuid;

#[cfg(feature = "webview")]
use gpui_webview::WebView;

use crate::split_tree::SplitNode;

/// Left primary activity rail (OxideTerm quiet rail model + full bt-client sections).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivitySection {
    Panels,
    Terminals,
    Tunnels,
    Notes,
    Batch,
    Proxies,
    Recordings,
    Extensions,
    Settings,
}

/// Categorized settings pages aligned with OxideTerm's settings architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsSubTab {
    #[default]
    Appearance,
    Terminal,
    HighlightTriggers,
    MiniIde,
    VaultAi,
    SecuritySync,
    General,
}

/// Top tab bar scope filter (OxideTerm workspace scope selector).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TabScopeFilter {
    #[default]
    All,
    Terminals,
    MiniIde,
    Panels,
    Replays,
}

impl TabScopeFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "全部标签",
            Self::Terminals => "终端",
            Self::MiniIde => "IDE",
            Self::Panels => "面板",
            Self::Replays => "回放",
        }
    }

    pub fn matches(self, tab: &WorkspaceTab) -> bool {
        match self {
            Self::All => true,
            Self::Terminals => matches!(tab, WorkspaceTab::Terminal(_)),
            Self::MiniIde => matches!(tab, WorkspaceTab::MiniIde(_) | WorkspaceTab::RemoteEditor(_)),
            Self::Panels => matches!(tab, WorkspaceTab::PanelWebView(_)),
            Self::Replays => matches!(tab, WorkspaceTab::Replay(_)),
        }
    }
}

/// Top mode tab inside the Add Panel modal (matching `aaPanel/bt-client` `AddPanel/index.vue`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PanelModalMode {
    #[default]
    Bind,
    Install,
}

/// Pending destructive action awaiting confirmation in the shared modal.
#[derive(Debug, Clone)]
pub enum ConfirmAction {
    DeletePanel { id: i64, title: String },
    DeleteSshHost { id: i64, title: String },
    DeleteProxy { id: i64, name: String },
    DeletePanelGroup { id: i64, name: String },
    DeleteSshGroup { id: i64, name: String },
    DeleteRecording { id: i64, label: String },
    ClearLockPassword,
    CloseAllTabs { count: usize },
}

/// Sub-sections inside the multi-host Batch Operations center.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchSubTab {
    Scripts,
    Crontab,
    Software,
}

/// Right contextual host-tools rail for active SSH / Panel sessions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightToolSection {
    Sftp,
    Transfers,
    Monitor,
    Ai,
    Snippets,
    Recording,
    Downloads,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CmdTargetMode {
    #[default]
    CurrentPane,
    SyncGroup,
    AllTerminals,
}

impl CmdTargetMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::CurrentPane => "当前窗格",
            Self::SyncGroup => "同步组",
            Self::AllTerminals => "全部终端",
        }
    }
}

/// Single terminal pane inside a [`TerminalTab`] (up to 16 panes per tab via [`SplitNode`]).
pub struct TerminalPane {
    pub pane_id: Uuid,
    pub ssh_id: i64,
    pub title: SharedString,
    pub host_label: SharedString,
    pub view: Entity<TerminalView>,
    pub ssh_client: Option<Arc<SshClient>>,
    pub sftp: Option<SftpClient>,
    pub monitor: Option<HostMonitor>,
    pub telemetry: Option<HostTelemetry>,
    pub sftp_path: String,
    pub sftp_entries: Vec<RemoteDirEntry>,
    pub sftp_users: Vec<RemoteUser>,
    pub sftp_status: String,
    pub recorder: Option<Arc<SessionRecorder>>,
    pub active_record_id: Option<i64>,
    pub session_logger: Option<Arc<SessionLogger>>,
    pub connecting: bool,
    pub connected: bool,
    pub connect_latency_ms: Option<u64>,
    pub broadcast_synced: bool,
    pub broadcast_isolated: bool,
    pub has_unread_output: bool,
    pub has_bell_alert: bool,
    pub _transfer_sub: Option<gpui_kit::Subscription>,
    pub _action_sub: Option<gpui_kit::Subscription>,
}

/// OxideTerm multi-pane terminal tab owning 1..=16 [`TerminalPane`]s in a recursive [`SplitNode`].
pub struct TerminalTab {
    pub id: Uuid,
    pub title: SharedString,
    pub split_tree: SplitNode,
    pub panes: Vec<TerminalPane>,
    pub active_pane_id: Uuid,
    pub zoomed_pane_id: Option<Uuid>,
    pub find_open: bool,
    pub cmd_bar_open: bool,
    pub cmd_multiline_open: bool,
    pub cmd_send_line_by_line: bool,
    pub cmd_send_interval_ms: u64,
    pub cmd_target_mode: CmdTargetMode,
    pub broadcast_active: bool,
    pub sync_popover_open: bool,
}

impl TerminalTab {
    pub fn single(id: Uuid, pane: TerminalPane, show_cmd_bar: bool) -> Self {
        let title = pane.title.clone();
        let pane_id = pane.pane_id;
        Self {
            id,
            title,
            split_tree: SplitNode::single(pane_id),
            panes: vec![pane],
            active_pane_id: pane_id,
            zoomed_pane_id: None,
            find_open: false,
            cmd_bar_open: show_cmd_bar,
            cmd_multiline_open: false,
            cmd_send_line_by_line: false,
            cmd_send_interval_ms: 100,
            cmd_target_mode: CmdTargetMode::CurrentPane,
            broadcast_active: false,
            sync_popover_open: false,
        }
    }

    pub fn active_pane(&self) -> Option<&TerminalPane> {
        self.panes
            .iter()
            .find(|p| p.pane_id == self.active_pane_id)
            .or_else(|| self.panes.first())
    }

    pub fn active_pane_mut(&mut self) -> Option<&mut TerminalPane> {
        let target = self.active_pane_id;
        if let Some(pos) = self.panes.iter().position(|p| p.pane_id == target) {
            return self.panes.get_mut(pos);
        }
        self.panes.first_mut()
    }

    pub fn pane(&self, pane_id: Uuid) -> Option<&TerminalPane> {
        self.panes.iter().find(|p| p.pane_id == pane_id)
    }

    pub fn pane_mut(&mut self, pane_id: Uuid) -> Option<&mut TerminalPane> {
        self.panes.iter_mut().find(|p| p.pane_id == pane_id)
    }

    pub fn has_unread(&self) -> bool {
        self.panes.iter().any(|p| p.has_unread_output)
    }

    pub fn has_bell(&self) -> bool {
        self.panes.iter().any(|p| p.has_bell_alert)
    }

    pub fn clear_alerts(&mut self) {
        for p in &mut self.panes {
            p.has_unread_output = false;
            p.has_bell_alert = false;
        }
    }
}

/// Floating OxideTerm terminal right-click context menu.
#[derive(Debug, Clone)]
pub struct TerminalContextMenuState {
    pub tab_id: Uuid,
    pub pane_id: Uuid,
    pub x: f32,
    pub y: f32,
    pub hovered_url: Option<String>,
    pub has_selection: bool,
}

/// OxideTerm Edit-Before-Paste modal state (triggered for multiline paste protection or context menu).
#[derive(Debug, Clone)]
pub struct PasteEditModalState {
    pub tab_id: Uuid,
    pub pane_id: Uuid,
    pub line_by_line: bool,
}

/// OxideTerm Parameterized Quick Command fill modal (`{{param.name}}`).
#[derive(Clone)]
pub struct QuickCmdParamModalState {
    #[allow(dead_code)]
    pub tab_id: Uuid,
    pub shell_id: i64,
    pub title: String,
    pub template: String,
    pub params: Vec<String>,
    pub broadcast: bool,
    pub inputs: Vec<Entity<InputState>>,
}

// -----------------------------------------------------------------------------
// OxideTerm Mini IDE Workspace State (`IDE(mini)`)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MarkdownViewMode {
    #[default]
    Source,
    Preview,
    Split,
}

pub struct IdeOpenFile {
    pub id: Uuid,
    pub remote_path: String,
    pub filename: String,
    pub language: &'static str,
    pub editor: Entity<EditorState>,
    pub saved_text: String,
    pub saved_mtime: i64,
    pub format: TextFileFormat,
    pub pinned: bool,
    pub loading: bool,
    pub saving: bool,
    pub error_msg: Option<String>,
    pub markdown_mode: MarkdownViewMode,
}

impl IdeOpenFile {
    pub fn is_dirty(&self, cx: &gpui_kit::App) -> bool {
        if self.loading {
            return false;
        }
        self.editor.read(cx).value().as_ref() != self.saved_text
    }

    pub fn is_markdown(&self) -> bool {
        let lower = self.filename.to_ascii_lowercase();
        lower.ends_with(".md") || lower.ends_with(".markdown")
    }
}

#[derive(Debug, Clone)]
pub struct IdeFolderPickerState {
    pub current_path: String,
    pub entries: Vec<RemoteDirEntry>,
    pub loading: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub enum IdeTreeInlineAction {
    NewFile { parent_dir: String },
    NewFolder { parent_dir: String },
    Rename {
        old_path: String,
        #[allow(dead_code)]
        is_dir: bool,
    },
}

#[derive(Debug, Clone)]
pub struct IdeTreeContextMenu {
    pub path: String,
    pub is_dir: bool,
    pub name: String,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone)]
pub struct IdeTabContextMenu {
    pub file_id: Uuid,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdeEncodingMenuMode {
    Reopen,
    SaveAs,
}

#[derive(Debug, Clone)]
pub struct IdeSaveConflict {
    pub file_id: Uuid,
    pub remote_path: String,
    pub local_mtime: i64,
    pub remote_mtime: i64,
}

#[derive(Debug, Clone)]
pub struct IdeDirtyCloseConfirm {
    pub file_ids: Vec<Uuid>,
    pub return_to_terminal: bool,
}

#[derive(Debug, Clone)]
pub struct IdeDeleteConfirm {
    pub path: String,
    pub is_dir: bool,
    pub name: String,
}

/// Complete native OxideTerm Mini IDE tab for a remote SSH host.
pub struct MiniIdeTab {
    pub id: Uuid,
    pub ssh_id: i64,
    pub title: SharedString,
    pub host_label: SharedString,
    pub ssh_client: Option<Arc<SshClient>>,
    pub sftp: Option<SftpClient>,
    pub origin_terminal_tab_id: Option<Uuid>,
    pub root_path: String,
    pub git_branch: Option<String>,
    pub git_status: HashMap<String, char>,
    pub tree_width: f32,
    pub expanded_dirs: HashSet<String>,
    pub dir_cache: HashMap<String, Vec<RemoteDirEntry>>,
    pub loading_dirs: HashSet<String>,
    pub selected_tree_path: Option<String>,
    pub connecting: bool,
    pub connected: bool,
    pub error_msg: Option<String>,
    pub status_msg: String,

    pub open_files: Vec<IdeOpenFile>,
    pub active_file_id: Option<Uuid>,

    // Quick Open (`Ctrl+P`), Project Search (`Ctrl+Shift+F`), Go-to-Line (`Ctrl+G`)
    pub quick_open_open: bool,
    pub file_index: ProjectFileIndex,
    pub indexing_files: bool,
    pub quick_open_selected: usize,

    pub search_open: bool,
    pub search_case_sensitive: bool,
    pub search_regex: bool,
    pub search_searching: bool,
    pub search_results: Vec<IdeSearchMatch>,
    pub search_truncated: bool,

    pub goto_line_open: bool,

    // Context menus, inline inputs, pickers & conflict dialogs
    pub folder_picker: Option<IdeFolderPickerState>,
    pub tree_inline_action: Option<IdeTreeInlineAction>,
    pub tree_context_menu: Option<IdeTreeContextMenu>,
    pub tab_context_menu: Option<IdeTabContextMenu>,
    pub encoding_menu: Option<IdeEncodingMenuMode>,
    pub eol_menu_open: bool,
    pub save_conflict: Option<IdeSaveConflict>,
    pub dirty_close_confirm: Option<IdeDirtyCloseConfirm>,
    pub delete_confirm: Option<IdeDeleteConfirm>,
    pub transfer_status: Option<String>,
}

impl MiniIdeTab {
    pub fn active_file(&self) -> Option<&IdeOpenFile> {
        let id = self.active_file_id?;
        self.open_files.iter().find(|f| f.id == id)
    }

    #[allow(dead_code)]
    pub fn active_file_mut(&mut self) -> Option<&mut IdeOpenFile> {
        let id = self.active_file_id?;
        self.open_files.iter_mut().find(|f| f.id == id)
    }

    pub fn dirty_count(&self, cx: &gpui_kit::App) -> usize {
        self.open_files.iter().filter(|f| f.is_dirty(cx)).count()
    }

    pub fn project_name(&self) -> String {
        let trimmed = self.root_path.trim_end_matches('/');
        if trimmed.is_empty() {
            "/".into()
        } else {
            trimmed
                .rsplit('/')
                .next()
                .unwrap_or(trimmed)
                .to_string()
        }
    }
}

pub struct PanelWebViewTab {
    pub id: Uuid,
    pub panel_id: i64,
    pub title: SharedString,
    #[allow(dead_code)]
    pub local_url: String,
    #[cfg(feature = "webview")]
    pub webview: Option<Entity<WebView>>,
    /// Keeps the per-panel `WebContext` alive for the entire lifetime of the WebView.
    ///
    /// `wry` requires the `WebContext` to outlive WebViews created with it (on Linux/WebKitGTK,
    /// dropping it tears down the isolated cookie & storage context while the view is still open).
    #[cfg(feature = "webview")]
    #[allow(dead_code)]
    pub webview_context: Option<wry::WebContext>,
    pub find_open: bool,
    #[allow(dead_code)]
    pub zoom: f64,
    pub load_error: Option<String>,
}

pub struct RemoteEditorTab {
    pub id: Uuid,
    #[allow(dead_code)]
    pub ssh_id: i64,
    pub remote_path: String,
    pub title: SharedString,
    pub editor: Entity<EditorState>,
    pub sftp: SftpClient,
    pub status_msg: String,
}

pub struct ReplayTab {
    pub id: Uuid,
    #[allow(dead_code)]
    pub record_id: i64,
    pub title: SharedString,
    pub view: Entity<TerminalView>,
}

pub enum WorkspaceTab {
    Terminal(TerminalTab),
    MiniIde(MiniIdeTab),
    PanelWebView(PanelWebViewTab),
    RemoteEditor(RemoteEditorTab),
    Replay(ReplayTab),
}

impl WorkspaceTab {
    pub fn id(&self) -> Uuid {
        match self {
            Self::Terminal(t) => t.id,
            Self::MiniIde(m) => m.id,
            Self::PanelWebView(p) => p.id,
            Self::RemoteEditor(e) => e.id,
            Self::Replay(r) => r.id,
        }
    }

    pub fn title(&self) -> SharedString {
        match self {
            Self::Terminal(t) => t.title.clone(),
            Self::MiniIde(m) => m.title.clone(),
            Self::PanelWebView(p) => p.title.clone(),
            Self::RemoteEditor(e) => e.title.clone(),
            Self::Replay(r) => r.title.clone(),
        }
    }
}

/// Global long-lived services owned by the application.
pub struct AppServices {
    pub tokio: Arc<Runtime>,
    pub db: BtDatabase,
    pub event_bus: EventBus,
    pub registry: ExtensionRegistry,
    pub gateway: PanelGatewayManager,
    pub socks5_addr: Option<SocketAddr>,
    pub _socks5_server: Option<Socks5RelayServer>,
    pub data_dir: PathBuf,
    pub recordings_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub downloads_dir: PathBuf,
    #[cfg_attr(not(feature = "webview"), allow(dead_code))]
    pub webview_data_dir: PathBuf,
}

/// Returns the per-panel isolated browser profile directory for an embedded panel tab.
///
/// Previously every embedded WebView shared `webview_data_dir` directly, so cookies (which
/// ignore port numbers and are shared across all `127.0.0.1` origins) and Web Storage leaked
/// across panels. A distinct directory per `panel_id` gives each panel its own cookie jar,
/// localStorage / IndexedDB and cache while keeping each panel's own history across restarts.
#[cfg(any(feature = "webview", test))]
pub fn panel_webview_profile_dir(base_dir: &std::path::Path, panel_id: i64) -> PathBuf {
    base_dir.join(format!("panel_{panel_id}"))
}

/// Deterministic 16-byte `WKWebsiteDataStore` identifier per `panel_id`.
///
/// On macOS, `wry` ignores `WebContext::data_directory` and uses the shared default data store
/// unless `with_data_store_identifier` is supplied. Giving each panel a stable identifier keeps
/// macOS WKWebView cookie / localStorage / IndexedDB storage isolated per panel too.
#[cfg(any(target_os = "macos", test))]
pub fn panel_data_store_identifier(panel_id: i64) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    bytes[0..4].copy_from_slice(b"BTPN");
    bytes[4..12].copy_from_slice(&panel_id.to_be_bytes());
    bytes[12..16].copy_from_slice(&panel_id.to_le_bytes()[..4]);
    // RFC 4122 version-4 / variant bits (not a random UUID, just stable per panel_id).
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    bytes
}

impl AppServices {
    pub fn initialize() -> anyhow::Result<Self> {
        let tokio = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_name("bt-tokio")
                .build()?,
        );

        let data_dir = default_data_dir();
        let recordings_dir = data_dir.join("recordings");
        let logs_dir = data_dir.join("logs").join("terminal");
        let downloads_dir = data_dir.join("downloads");
        let webview_data_dir = data_dir.join("webview2");
        std::fs::create_dir_all(&recordings_dir)?;
        std::fs::create_dir_all(&logs_dir)?;
        std::fs::create_dir_all(&downloads_dir)?;
        std::fs::create_dir_all(&webview_data_dir)?;

        let db = BtDatabase::open(data_dir.join("data.db"))?;
        db.seed_defaults_if_empty()?;
        let settings: AppSettings = db.load_settings().unwrap_or_default();

        let event_bus = EventBus::new(512);
        let registry = ExtensionRegistry::new();
        register_default_extensions(&registry);

        let gateway = PanelGatewayManager::new(
            Some(db.clone()),
            event_bus.clone(),
            downloads_dir.clone(),
        );

        let socks5_server = if settings.socks5_relay_enabled {
            tokio
                .block_on(Socks5RelayServer::start("127.0.0.1:0".parse().unwrap()))
                .ok()
        } else {
            None
        };
        let socks5_addr = socks5_server.as_ref().map(|s| s.addr);

        Ok(Self {
            tokio,
            db,
            event_bus,
            registry,
            gateway,
            socks5_addr,
            _socks5_server: socks5_server,
            data_dir,
            recordings_dir,
            logs_dir,
            downloads_dir,
            webview_data_dir,
        })
    }
}

pub fn detect_language_from_path(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or(&lower);
    if base == "dockerfile" || base.starts_with("dockerfile.") {
        return "dockerfile";
    }
    if base == "makefile" || base == "gnumakefile" {
        return "makefile";
    }
    if base == "cmakelists.txt" || lower.ends_with(".cmake") {
        return "cmake";
    }
    if lower.ends_with(".rs") {
        "rust"
    } else if lower.ends_with(".py") || lower.ends_with(".pyi") {
        "python"
    } else if lower.ends_with(".js") || lower.ends_with(".mjs") || lower.ends_with(".cjs") || lower.ends_with(".jsx") {
        "javascript"
    } else if lower.ends_with(".ts") || lower.ends_with(".tsx") || lower.ends_with(".mts") {
        "typescript"
    } else if lower.ends_with(".json") || lower.ends_with(".jsonc") {
        "json"
    } else if lower.ends_with(".toml") {
        "toml"
    } else if lower.ends_with(".yaml") || lower.ends_with(".yml") {
        "yaml"
    } else if lower.ends_with(".sh") || lower.ends_with(".bash") || lower.ends_with(".zsh") || base == ".bashrc" || base == ".zshrc" || base == ".profile" {
        "bash"
    } else if lower.ends_with(".html") || lower.ends_with(".htm") || lower.ends_with(".vue") || lower.ends_with(".svelte") {
        "html"
    } else if lower.ends_with(".css") || lower.ends_with(".scss") || lower.ends_with(".less") {
        "css"
    } else if lower.ends_with(".sql") {
        "sql"
    } else if lower.ends_with(".xml") || lower.ends_with(".plist") || lower.ends_with(".svg") {
        "xml"
    } else if lower.ends_with(".md") || lower.ends_with(".markdown") {
        "markdown"
    } else if lower.ends_with(".go") {
        "go"
    } else if lower.ends_with(".c") || lower.ends_with(".h") {
        "c"
    } else if lower.ends_with(".cpp") || lower.ends_with(".cc") || lower.ends_with(".cxx") || lower.ends_with(".hpp") || lower.ends_with(".hh") {
        "cpp"
    } else if lower.ends_with(".java") {
        "java"
    } else if lower.ends_with(".php") {
        "php"
    } else if lower.ends_with(".rb") {
        "ruby"
    } else if lower.ends_with(".lua") {
        "lua"
    } else if lower.ends_with(".ini") || lower.ends_with(".conf") || lower.ends_with(".cfg") || lower.ends_with(".service") || lower.ends_with(".env") {
        "ini"
    } else {
        "nginx"
    }
}

/// Extracts `{{param.name}}` or `{{param.name|sh}}` placeholder names in order of appearance.
pub fn extract_quick_cmd_params(template: &str) -> Vec<String> {
    let Ok(re) = regex::Regex::new(r"\{\{\s*param\.([A-Za-z0-9_]+)(?:\|[A-Za-z0-9_]+)?\s*\}\}") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for cap in re.captures_iter(template) {
        if let Some(m) = cap.get(1) {
            let name = m.as_str().to_string();
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

/// Interpolates `{{param.name}}` and `{{param.name|sh}}` (POSIX single-quoted) placeholders.
pub fn interpolate_quick_cmd(template: &str, values: &[(String, String)]) -> String {
    let Ok(re) = regex::Regex::new(r"\{\{\s*param\.([A-Za-z0-9_]+)(\|[A-Za-z0-9_]+)?\s*\}\}") else {
        return template.to_string();
    };
    re.replace_all(template, |caps: &regex::Captures<'_>| {
        let key = caps.get(1).map(|m| m.as_str()).unwrap_or_default();
        let filter = caps.get(2).map(|m| m.as_str()).unwrap_or_default();
        let raw = values
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .unwrap_or_default();
        if filter == "|sh" {
            bt_core::shell_quote_posix(raw)
        } else {
            raw.to_string()
        }
    })
    .into_owned()
}

/// Strips outer Markdown fenced code block delimiters (` ```lang ... ``` `) from clipboard drafts.
pub fn strip_markdown_code_fences(text: &str) -> String {
    let trimmed = text.trim();
    if !trimmed.starts_with("```") {
        return text.to_string();
    }
    let mut lines: Vec<&str> = trimmed.lines().collect();
    if lines.len() >= 2 && lines.first().is_some_and(|l| l.trim_start().starts_with("```")) {
        lines.remove(0);
        if lines.last().is_some_and(|l| l.trim() == "```") {
            lines.pop();
        }
        return lines.join("\n");
    }
    text.to_string()
}

/// Converts an optional Unix timestamp (`<= 0` = unset) to a `gpui-component` `Date`.
pub fn expire_ts_to_date(end_time: i64) -> Date {
    if end_time <= 0 {
        return Date::Single(None);
    }
    let s = bt_core::format_expire_date(end_time);
    Date::Single(s.parse::<jiff::civil::Date>().ok())
}

/// Converts a `gpui-component` `Date` back to a Unix timestamp (`0` when empty).
pub fn date_picker_to_expire_ts(date: Date) -> i64 {
    match date {
        Date::Single(Some(d)) => bt_core::parse_expire_date(&d.to_string()).unwrap_or(0),
        _ => 0,
    }
}

/// Quick renewal presets shown inside the server expiration `DatePicker` popup.
pub fn server_expire_presets() -> Vec<DateRangePreset> {
    use chrono::{Datelike, Local, Months};

    let today = Local::now().date_naive();
    let mk = |label: &'static str, months: u32| -> Option<DateRangePreset> {
        let d = today.checked_add_months(Months::new(months))?;
        let jd = jiff::civil::date(d.year() as i16, d.month() as i8, d.day() as i8);
        Some(DateRangePreset::single(label, jd))
    };
    [
        mk("1 个月后", 1),
        mk("3 个月后", 3),
        mk("半年后", 6),
        mk("1 年后", 12),
        mk("3 年后", 36),
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub fn format_human_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let v = bytes as f64;
    if v >= GB {
        format!("{:.2} GB", v / GB)
    } else if v >= MB {
        format!("{:.1} MB", v / MB)
    } else if v >= KB {
        format!("{:.1} KB", v / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_expire_timestamp_and_datepicker_date_roundtrip() {
        assert_eq!(expire_ts_to_date(0), Date::Single(None));
        assert_eq!(date_picker_to_expire_ts(Date::Single(None)), 0);

        let ts = bt_core::parse_expire_date("2027-06-30").unwrap();
        let d = expire_ts_to_date(ts);
        assert_eq!(d, Date::Single(Some(jiff::civil::date(2027, 6, 30))));
        assert_eq!(date_picker_to_expire_ts(d), ts);
        assert_eq!(server_expire_presets().len(), 5);
    }

    #[test]
    fn per_panel_webview_profile_dirs_are_isolated_and_stable() {
        let base = std::path::Path::new("/tmp/bt-native/webview2");
        let a1 = panel_webview_profile_dir(base, 1);
        let a2 = panel_webview_profile_dir(base, 2);
        assert_ne!(a1, a2);
        assert_eq!(a1, panel_webview_profile_dir(base, 1));
        assert_eq!(a1.parent(), Some(base));
    }

    #[test]
    fn panel_data_store_identifiers_are_distinct_and_stable() {
        let a = panel_data_store_identifier(1);
        let b = panel_data_store_identifier(2);
        assert_ne!(a, b);
        assert_eq!(a, panel_data_store_identifier(1));
        assert_eq!(a[6] & 0xf0, 0x40);
        assert_eq!(a[8] & 0xc0, 0x80);
    }

    #[test]
    fn quick_cmd_params_and_markdown_fence_strip() {
        let tpl = "tail -n {{param.lines}} {{param.file|sh}}";
        assert_eq!(extract_quick_cmd_params(tpl), vec!["lines", "file"]);
        let out = interpolate_quick_cmd(
            tpl,
            &[
                ("lines".into(), "50".into()),
                ("file".into(), "/var/log/my app.log".into()),
            ],
        );
        assert_eq!(out, "tail -n 50 '/var/log/my app.log'");

        let fenced = "```bash\necho hello\nls -la\n```";
        assert_eq!(strip_markdown_code_fences(fenced), "echo hello\nls -la");
    }
}
