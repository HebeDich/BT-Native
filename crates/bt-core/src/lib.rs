//! `bt-core`: headless Rust domain engine for BT-Client Native.
//!
//! Designed with clean OxideTerm-compatible trait boundaries so additional transports
//! (Local PTY, Docker, Mosh), terminal triggers, semantic prompts, transfer protocols,
//! and AI/MCP bridges can attach without touching storage or UI internals.

pub mod ai_notes;
pub mod batch;
pub mod cloud;
pub mod crypto;
pub mod db;
pub mod error;
pub mod extension;
pub mod i18n;
pub mod ide;
pub mod models;
pub mod panel;
pub mod proxy;
pub mod rdp;
pub mod remote_ops;
pub mod security;
pub mod ssh;
pub mod theme;
pub mod transfers;
pub mod tunnel;
pub mod updater;

use std::path::PathBuf;

pub use ai_notes::{
    AiChatMessage, AiCommandCard, AiConfig, AiProviderKind, OpsNote, export_diagnostics_bundle,
    extract_shell_commands_with_risk, send_ai_chat,
};
pub use batch::{
    HostExecOutput, SoftwareAction, build_crontab_sync_shell, deploy_crontab_to_hosts,
    execute_crontab_now, execute_script_on_hosts, execute_software_action, run_command_on_hosts,
};
pub use cloud::{CloudSyncClient, CloudSyncConfig};
pub use db::BtDatabase;
pub use error::{BtError, Result};
pub use extension::{
    EventBus, ExtensionCapability, ExtensionDescriptor, ExtensionRegistry, NotificationLevel,
    OutputFilter, SessionMetadata, SessionTransport, TransportKind, WorkspaceEvent,
};
pub use i18n::{BUILTIN_LANGUAGES, I18nCatalog, LanguageInfo};
pub use ide::{
    IdeSearchMatch, IdeSearchQuery, LineEnding, MAX_EDITABLE_FILE_SIZE, ProjectFileIndex,
    SUPPORTED_FILE_ENCODINGS, SearchPaths, TextFileFormat, decode_text_bytes,
    detect_remote_git_branch, detect_remote_git_status, encode_text_bytes,
    index_remote_project_files, search_remote_project, shell_quote_posix,
};
pub use models::*;
pub use panel::PanelClient;
pub use proxy::{Socks5RelayServer, Socks5RoutingTable, connect_via_proxy, test_proxy_connectivity};
pub use rdp::{RdpOptions, generate_rdp_file_content, launch_rdp, parse_mstsc_options};
pub use remote_ops::{
    DockerAction, DockerComposeProject, DockerContainer, DockerImage, DockerOverview,
    GpuDeviceInfo, PortExposure, PortProtocol, ProcessSignal, RemotePortEntry, RemoteProcess,
    RemoteServiceEntry, RemoteServicesSnapshot, ServiceAction, ServiceBackend, TelemetryHistory,
    TelemetryPoint, control_docker_container, control_remote_service, detect_os_badge,
    fetch_docker_logs, fetch_docker_overview, fetch_gpu_overview, list_remote_ports,
    list_remote_processes, list_remote_services, renice_remote_process, signal_remote_process,
};
pub use security::{
    CommandRiskAssessment, CommandRiskLevel, CredentialAutofillRule, ExternalImportFormat,
    ExternalImportReport, GeneratedSshKeypair, GenericSyncBackend, GenericSyncConfig, OtpAlgorithm,
    OtpEntry, OtpKind, SshKeyKind, assess_command_risk, build_encrypted_portable_snapshot,
    deploy_public_key_to_host, generate_ssh_keypair, import_sessions_from_path,
    import_sessions_from_str, parse_otpauth_uri, pull_generic_cloud_sync, push_generic_cloud_sync,
    restore_encrypted_portable_snapshot,
};
pub use ssh::{
    HostMonitor, KnownHostPolicy, KnownHostRecord, SftpClient, SshAlgorithmMode, SshClient,
    SshConnectOptions, SshShellTransport,
};
pub use theme::{
    AppearanceMode, BUILT_IN_THEMES, BuiltInTheme, CornerStyle, CustomThemeDef, OxideTerminalTheme,
    OxideThemeTokens, OxideUiColors, UiDensityProfile, UiMotionProfile, builtin_theme_by_id,
    color_contrast_ratio, color_relative_luminance, derive_ui_colors_from_terminal, format_hex_rgb,
    is_theme_light, parse_hex_rgb, resolve_builtin_ui, theme_display_name,
};
pub use transfers::{
    MAX_PREVIEW_BYTES, PreviewContent, TransferDirection, TransferItem, TransferQueue,
    TransferStatus, build_remote_preview, file_sha256_hex, spawn_external_edit_watcher,
};
pub use tunnel::{
    LocalShellTransport, TelnetTransport, TemporaryLink, TunnelManager, TunnelMode, TunnelRule,
    TunnelRuntimeState, default_local_shell, parse_temporary_link,
};
pub use updater::{UpdateCheckResult, check_for_updates, is_newer_version};

/// Resolves the default application data directory (`data.db`, recordings, downloads).
pub fn default_data_dir() -> PathBuf {
    if let Some(proj) = directories::ProjectDirs::from("com", "bt-native", "bt-client") {
        proj.data_dir().to_path_buf()
    } else {
        PathBuf::from("data")
    }
}

/// Registers the built-in capabilities plus planned OxideTerm extension slots.
pub fn register_default_extensions(registry: &ExtensionRegistry) {
    registry.register_extension(ExtensionDescriptor {
        id: "bt.transport.ssh".into(),
        name: "SSH2 & SFTP Engine (russh)".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        description: "Async SSH2 PTY shell, exec, SFTP file browser, and /proc host monitor.".into(),
        enabled: true,
        capabilities: vec![
            ExtensionCapability::TransportProvider(TransportKind::Ssh),
            ExtensionCapability::TransferProtocol("sftp".into()),
            ExtensionCapability::TransferProtocol("trzsz".into()),
            ExtensionCapability::TransferProtocol("zmodem".into()),
            ExtensionCapability::HostToolPanel("monitor".into()),
        ],
    });
    registry.register_extension(ExtensionDescriptor {
        id: "bt.panel.gateway".into(),
        name: "BT-Panel Per-Origin Reverse Proxy".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        description: "Local HTTP/WS reverse proxy solving self-signed TLS, BasicAuth, proxy routing & cookie isolation.".into(),
        enabled: true,
        capabilities: vec![ExtensionCapability::HostToolPanel("panel-webview".into())],
    });
    registry.register_extension(ExtensionDescriptor {
        id: "oxideterm.slot.ai-mcp".into(),
        name: "OxideTerm AI & MCP Bridge (Extension Slot)".into(),
        version: "0.1.0-slot".into(),
        description: "Subscribed to WorkspaceEvent & SessionTransport; ready to attach OxideTerm AI/MCP host tools.".into(),
        enabled: false,
        capabilities: vec![
            ExtensionCapability::AiMcpBridge,
            ExtensionCapability::SemanticPrompt,
            ExtensionCapability::TerminalTrigger,
        ],
    });
    registry.register_extension(ExtensionDescriptor {
        id: "oxideterm.slot.forwarding".into(),
        name: "OxideTerm Port Forwarding & Multiplexer (Extension Slot)".into(),
        version: "0.1.0-slot".into(),
        description: "Ready for local/remote/dynamic SSH port forwarding, Docker/Mosh transports, and broadcast input.".into(),
        enabled: false,
        capabilities: vec![
            ExtensionCapability::PortForwarding,
            ExtensionCapability::TransportProvider(TransportKind::Docker),
            ExtensionCapability::TransportProvider(TransportKind::Mosh),
        ],
    });
}
