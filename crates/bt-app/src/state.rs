//! Shared application state, runtime services, and tab/rail models for `bt-app`.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use bt_core::{
    AppSettings, BtDatabase, EventBus, ExtensionRegistry, HostMonitor, HostTelemetry,
    RemoteDirEntry, RemoteUser, SftpClient, Socks5RelayServer, SshClient, default_data_dir,
    register_default_extensions,
};
use bt_proxy::PanelGatewayManager;
use bt_terminal::{SessionRecorder, TerminalView};
use gpui_kit::{Entity, SharedString, component::input::EditorState};
use tokio::runtime::Runtime;
use uuid::Uuid;

#[cfg(feature = "webview")]
use gpui_webview::WebView;

/// Left primary activity rail (OxideTerm quiet rail model + full bt-client sections).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivitySection {
    Panels,
    Terminals,
    Batch,
    Proxies,
    Recordings,
    Extensions,
    Settings,
}

/// Top mode tab inside the Add Panel modal (matching `aaPanel/bt-client` `AddPanel/index.vue`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PanelModalMode {
    #[default]
    Bind,
    Install,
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
    Monitor,
    Snippets,
    Recording,
    Downloads,
}

pub struct TerminalTab {
    pub id: Uuid,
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
    pub connecting: bool,
    pub connected: bool,
    pub connect_latency_ms: Option<u64>,
    pub find_open: bool,
    pub cmd_bar_open: bool,
    pub _transfer_sub: Option<gpui_kit::Subscription>,
    pub _action_sub: Option<gpui_kit::Subscription>,
}

pub struct PanelWebViewTab {
    pub id: Uuid,
    pub panel_id: i64,
    pub title: SharedString,
    #[allow(dead_code)]
    pub local_url: String,
    #[cfg(feature = "webview")]
    pub webview: Option<Entity<WebView>>,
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
    PanelWebView(PanelWebViewTab),
    RemoteEditor(RemoteEditorTab),
    Replay(ReplayTab),
}

impl WorkspaceTab {
    pub fn id(&self) -> Uuid {
        match self {
            Self::Terminal(t) => t.id,
            Self::PanelWebView(p) => p.id,
            Self::RemoteEditor(e) => e.id,
            Self::Replay(r) => r.id,
        }
    }

    pub fn title(&self) -> SharedString {
        match self {
            Self::Terminal(t) => t.title.clone(),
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
    pub downloads_dir: PathBuf,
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
        let downloads_dir = data_dir.join("downloads");
        std::fs::create_dir_all(&recordings_dir)?;
        std::fs::create_dir_all(&downloads_dir)?;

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
            downloads_dir,
        })
    }
}

pub fn detect_language_from_path(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".rs") {
        "rust"
    } else if lower.ends_with(".py") {
        "python"
    } else if lower.ends_with(".js") || lower.ends_with(".mjs") {
        "javascript"
    } else if lower.ends_with(".ts") || lower.ends_with(".tsx") {
        "typescript"
    } else if lower.ends_with(".json") {
        "json"
    } else if lower.ends_with(".toml") {
        "toml"
    } else if lower.ends_with(".yaml") || lower.ends_with(".yml") {
        "yaml"
    } else if lower.ends_with(".sh") || lower.ends_with(".bash") || lower.ends_with(".zsh") {
        "bash"
    } else if lower.ends_with(".html") || lower.ends_with(".htm") {
        "html"
    } else if lower.ends_with(".css") || lower.ends_with(".scss") {
        "css"
    } else if lower.ends_with(".sql") {
        "sql"
    } else if lower.ends_with(".xml") || lower.ends_with(".plist") {
        "xml"
    } else if lower.ends_with(".md") {
        "markdown"
    } else if lower.ends_with(".go") {
        "go"
    } else if lower.ends_with(".c") || lower.ends_with(".h") {
        "c"
    } else if lower.ends_with(".cpp") || lower.ends_with(".hpp") {
        "cpp"
    } else {
        "nginx"
    }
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
