//! OxideTerm-aligned extensible session, event bus, filter, and plugin interfaces.
//!
//! Designing these trait boundaries upfront allows future OxideTerm modules
//! (Local PTY, Mosh, Eternal Terminal, Docker, Port Forwarding, Terminal Triggers,
//! Semantic Prompts OSC-133, Broadcast Input, AI/MCP Host Tools, WASM Plugins)
//! to plug directly into `bt-core` and `bt-app` without refactoring core storage or UI.

use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::error::Result;
use crate::models::{HostTelemetry, PanelDownload};

/// Transport category (extensible to match OxideTerm's `connection/*` crates).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TransportKind {
    Ssh,
    LocalPty,
    Docker,
    Mosh,
    Serial,
    Rdp,
    Custom(String),
}

/// Unified metadata attached to any active terminal/remote session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMetadata {
    pub session_id: Uuid,
    pub title: String,
    pub host_label: String,
    pub kind: TransportKind,
    pub ssh_id: Option<i64>,
    pub recording_enabled: bool,
}

/// Abstract bidirectional byte stream for any terminal backend (SSH, Local PTY, Docker, Mosh...).
#[async_trait]
pub trait SessionTransport: Send + Sync {
    fn metadata(&self) -> &SessionMetadata;
    async fn write_input(&self, data: &[u8]) -> Result<()>;
    async fn resize(&self, cols: u16, rows: u16) -> Result<()>;
    fn subscribe_output(&self) -> broadcast::Receiver<Vec<u8>>;
    async fn close(&self) -> Result<()>;
}

/// Pluggable terminal stream filter (used for asciicast recording, trzsz/zmodem,
/// OSC 133 semantic prompt tracking, and OxideTerm-style regex triggers).
pub trait OutputFilter: Send + Sync {
    fn name(&self) -> &str;
    /// Inspects or transforms bytes flowing from remote server to terminal emulator.
    fn on_server_output(&self, session_id: Uuid, data: &[u8]) -> Vec<u8> {
        let _ = session_id;
        data.to_vec()
    }
    /// Inspects or transforms bytes flowing from user keyboard to remote server.
    fn on_client_input(&self, session_id: Uuid, data: &[u8]) -> Vec<u8> {
        let _ = session_id;
        data.to_vec()
    }
}

/// Cross-cutting workspace events consumed by UI panels, notifications, and future AI/MCP hooks.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum WorkspaceEvent {
    SessionConnected {
        session_id: Uuid,
        title: String,
    },
    SessionDisconnected {
        session_id: Uuid,
        reason: String,
    },
    /// Emitted when an OSC 133 / shell integration marker is detected (OxideTerm semantic hook).
    SemanticCommandFinished {
        session_id: Uuid,
        command: String,
        exit_code: Option<i32>,
    },
    HostTelemetryUpdated {
        ssh_id: i64,
        telemetry: HostTelemetry,
    },
    PanelDownloadUpdated(PanelDownload),
    Notification {
        level: NotificationLevel,
        title: String,
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotificationLevel {
    Info,
    Success,
    Warning,
    Error,
}

/// Broadcast event bus shared across `bt-core`, `bt-proxy`, `bt-terminal`, and `bt-app`.
#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<WorkspaceEvent>,
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity.max(64));
        Self { tx }
    }

    pub fn publish(&self, event: WorkspaceEvent) {
        let _ = self.tx.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<WorkspaceEvent> {
        self.tx.subscribe()
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(512)
    }
}

/// Capability tags for future OxideTerm-style plugins, AI assistants, and host tool rails.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ExtensionCapability {
    TransportProvider(TransportKind),
    TerminalTrigger,
    SemanticPrompt,
    TransferProtocol(String),
    HostToolPanel(String),
    AiMcpBridge,
    PortForwarding,
    WasmPlugin,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtensionDescriptor {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub enabled: bool,
    pub capabilities: Vec<ExtensionCapability>,
}

/// Runtime registry for built-in and future OxideTerm extensions & terminal stream filters.
#[derive(Clone, Default)]
pub struct ExtensionRegistry {
    descriptors: Arc<RwLock<Vec<ExtensionDescriptor>>>,
    filters: Arc<RwLock<Vec<Arc<dyn OutputFilter>>>>,
}

impl ExtensionRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_extension(&self, descriptor: ExtensionDescriptor) {
        let mut list = self.descriptors.write();
        if let Some(existing) = list.iter_mut().find(|d| d.id == descriptor.id) {
            *existing = descriptor;
        } else {
            list.push(descriptor);
        }
    }

    pub fn list_extensions(&self) -> Vec<ExtensionDescriptor> {
        self.descriptors.read().clone()
    }

    pub fn register_output_filter(&self, filter: Arc<dyn OutputFilter>) {
        self.filters.write().push(filter);
    }

    pub fn process_server_output(&self, session_id: Uuid, initial: &[u8]) -> Vec<u8> {
        let filters = self.filters.read();
        if filters.is_empty() {
            return initial.to_vec();
        }
        let mut buf = initial.to_vec();
        for f in filters.iter() {
            buf = f.on_server_output(session_id, &buf);
        }
        buf
    }

    pub fn process_client_input(&self, session_id: Uuid, initial: &[u8]) -> Vec<u8> {
        let filters = self.filters.read();
        if filters.is_empty() {
            return initial.to_vec();
        }
        let mut buf = initial.to_vec();
        for f in filters.iter() {
            buf = f.on_client_input(session_id, &buf);
        }
        buf
    }
}
