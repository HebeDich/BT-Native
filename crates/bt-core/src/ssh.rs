//! Real async SSH2 + SFTP + Linux `/proc` telemetry implementation powered by `russh` & `russh-sftp`.
//!
//! `SshShellTransport` implements `SessionTransport` so SSH sessions share the exact same
//! interface as future OxideTerm transports (Local PTY, Docker, Mosh, Serial).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use parking_lot::Mutex;
use russh::client::{self, Handle, Handler};
use russh::keys::{PrivateKeyWithHashAlg, decode_secret_key};
use russh::{ChannelMsg, Disconnect};
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::FileAttributes;
use tokio::sync::{broadcast, mpsc};
use uuid::Uuid;

use crate::crypto::md5_hex;
use crate::error::{BtError, Result};
use crate::extension::{
    EventBus, ExtensionRegistry, SessionMetadata, SessionTransport, TransportKind, WorkspaceEvent,
};
use crate::models::{HostTelemetry, ProxyInfo, RemoteDirEntry, RemoteUser, SshAuthType, SshHostInfo};
use crate::proxy::connect_via_proxy;

struct SshClientHandler;

impl Handler for SshClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        _server_public_key: &russh::keys::PublicKey,
    ) -> std::result::Result<bool, Self::Error> {
        // Multi-server management defaults to TOFU/accept (extensible to known_hosts verification).
        Ok(true)
    }
}

/// Active authenticated SSH2 session handle capable of multiplexing shell, exec, and SFTP channels.
pub struct SshClient {
    handle: Arc<Handle<SshClientHandler>>,
    host_info: SshHostInfo,
}

impl SshClient {
    pub async fn connect(host: &SshHostInfo, proxy: Option<&ProxyInfo>) -> Result<Self> {
        let mut cfg = client::Config::default();
        cfg.inactivity_timeout = Some(Duration::from_secs(300));
        cfg.keepalive_interval = Some(Duration::from_secs(25));
        cfg.keepalive_max = 3;
        let cfg = Arc::new(cfg);

        let mut handle = match proxy {
            Some(p) => {
                let stream = connect_via_proxy(&host.host, host.port, p).await?;
                client::connect_stream(cfg, stream, SshClientHandler)
                    .await
                    .map_err(|e| BtError::Ssh(format!("SSH handshake via proxy failed: {e}")))?
            }
            None => client::connect(cfg, (host.host.as_str(), host.port), SshClientHandler)
                .await
                .map_err(|e| BtError::Ssh(format!("SSH connect {}:{} failed: {e}", host.host, host.port)))?,
        };

        let authed = match host.auth_type {
            SshAuthType::Password => handle
                .authenticate_password(host.username.clone(), host.password.clone())
                .await
                .map_err(|e| BtError::Ssh(format!("password auth failed: {e}")))?,
            SshAuthType::PrivateKey => {
                let passphrase = if host.key_passphrase.is_empty() {
                    None
                } else {
                    Some(host.key_passphrase.as_str())
                };
                let key = decode_secret_key(&host.private_key, passphrase)
                    .map_err(|e| BtError::Ssh(format!("invalid private key: {e}")))?;
                let hash_alg = handle
                    .best_supported_rsa_hash()
                    .await
                    .map_err(|e| BtError::Ssh(format!("rsa hash negotiation failed: {e}")))?
                    .flatten();
                handle
                    .authenticate_publickey(
                        host.username.clone(),
                        PrivateKeyWithHashAlg::new(Arc::new(key), hash_alg),
                    )
                    .await
                    .map_err(|e| BtError::Ssh(format!("public key auth failed: {e}")))?
            }
        };

        if !authed.success() {
            return Err(BtError::Ssh(format!(
                "SSH authentication rejected for {}@{}:{}",
                host.username, host.host, host.port
            )));
        }

        Ok(Self {
            handle: Arc::new(handle),
            host_info: host.clone(),
        })
    }

    pub fn host_info(&self) -> &SshHostInfo {
        &self.host_info
    }

    /// Tests SSH connectivity & authentication, returning round-trip latency (ms) and remote `uname -sn`.
    pub async fn test_connection(
        host: &SshHostInfo,
        proxy: Option<&ProxyInfo>,
    ) -> Result<(u64, String)> {
        let start = std::time::Instant::now();
        let client = Self::connect(host, proxy).await?;
        let latency = start.elapsed().as_millis() as u64;
        let info = match client.exec("uname -sn").await {
            Ok((out, _, _)) => out.trim().to_string(),
            Err(_) => "SSH OK".into(),
        };
        let _ = client.disconnect().await;
        Ok((latency, info))
    }

    /// Runs a single command over an SSH exec channel and returns stdout + stderr + exit code.
    pub async fn exec(&self, command: &str) -> Result<(String, String, Option<u32>)> {
        let mut channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(|e| BtError::Ssh(format!("channel_open_session failed: {e}")))?;
        channel
            .exec(true, command)
            .await
            .map_err(|e| BtError::Ssh(format!("exec failed: {e}")))?;

        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut exit_code = None;

        while let Some(msg) = channel.wait().await {
            match msg {
                ChannelMsg::Data { data } => stdout.extend_from_slice(&data),
                ChannelMsg::ExtendedData { data, .. } => stderr.extend_from_slice(&data),
                ChannelMsg::ExitStatus { exit_status } => exit_code = Some(exit_status),
                ChannelMsg::Eof | ChannelMsg::Close => break,
                _ => {}
            }
        }

        Ok((
            String::from_utf8_lossy(&stdout).into_owned(),
            String::from_utf8_lossy(&stderr).into_owned(),
            exit_code,
        ))
    }

    /// Opens an interactive PTY shell wrapped as an OxideTerm-compatible `SessionTransport`.
    pub async fn open_shell(
        &self,
        cols: u16,
        rows: u16,
        term_type: &str,
        event_bus: EventBus,
        registry: ExtensionRegistry,
    ) -> Result<Arc<SshShellTransport>> {
        let mut channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(|e| BtError::Ssh(format!("open shell channel failed: {e}")))?;

        channel
            .request_pty(false, term_type, cols as u32, rows as u32, 0, 0, &[])
            .await
            .map_err(|e| BtError::Ssh(format!("request_pty failed: {e}")))?;
        channel
            .request_shell(false)
            .await
            .map_err(|e| BtError::Ssh(format!("request_shell failed: {e}")))?;

        let session_id = Uuid::new_v4();
        let metadata = SessionMetadata {
            session_id,
            title: self.host_info.title.clone(),
            host_label: format!("{}@{}:{}", self.host_info.username, self.host_info.host, self.host_info.port),
            kind: TransportKind::Ssh,
            ssh_id: Some(self.host_info.ssh_id),
            recording_enabled: self.host_info.is_recording,
        };

        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<ShellCommand>();
        let (out_tx, _) = broadcast::channel::<Vec<u8>>(512);
        let out_tx_task = out_tx.clone();
        let title_clone = metadata.title.clone();
        let bus_clone = event_bus.clone();
        let reg_clone = registry.clone();

        tokio::spawn(async move {
            bus_clone.publish(WorkspaceEvent::SessionConnected {
                session_id,
                title: title_clone,
            });
            loop {
                tokio::select! {
                    Some(cmd) = cmd_rx.recv() => {
                        match cmd {
                            ShellCommand::Write(bytes) => {
                                let filtered = reg_clone.process_client_input(session_id, &bytes);
                                if let Err(e) = channel.data(&filtered[..]).await {
                                    tracing::debug!("ssh write error: {e}");
                                    break;
                                }
                            }
                            ShellCommand::Resize(c, r) => {
                                let _ = channel.window_change(c as u32, r as u32, 0, 0).await;
                            }
                            ShellCommand::Close => {
                                let _ = channel.eof().await;
                                let _ = channel.close().await;
                                break;
                            }
                        }
                    }
                    msg = channel.wait() => {
                        match msg {
                            Some(ChannelMsg::Data { data }) => {
                                let filtered = reg_clone.process_server_output(session_id, &data);
                                let _ = out_tx_task.send(filtered);
                            }
                            Some(ChannelMsg::ExtendedData { data, .. }) => {
                                let filtered = reg_clone.process_server_output(session_id, &data);
                                let _ = out_tx_task.send(filtered);
                            }
                            Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => {
                                break;
                            }
                            _ => {}
                        }
                    }
                }
            }
            bus_clone.publish(WorkspaceEvent::SessionDisconnected {
                session_id,
                reason: "SSH channel closed".into(),
            });
        });

        Ok(Arc::new(SshShellTransport {
            metadata,
            cmd_tx,
            out_tx,
        }))
    }

    /// Opens an SFTP subsystem channel over the existing SSH connection.
    pub async fn open_sftp(&self) -> Result<SftpClient> {
        let channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(|e| BtError::Sftp(format!("open sftp channel failed: {e}")))?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|e| BtError::Sftp(format!("request sftp subsystem failed: {e}")))?;
        let sftp = SftpSession::new(channel.into_stream())
            .await
            .map_err(|e| BtError::Sftp(format!("init sftp session failed: {e}")))?;
        Ok(SftpClient {
            session: Arc::new(sftp),
        })
    }

    pub async fn disconnect(&self) -> Result<()> {
        let _ = self
            .handle
            .disconnect(Disconnect::ByApplication, "user disconnect", "en")
            .await;
        Ok(())
    }
}

enum ShellCommand {
    Write(Vec<u8>),
    Resize(u16, u16),
    Close,
}

pub struct SshShellTransport {
    metadata: SessionMetadata,
    cmd_tx: mpsc::UnboundedSender<ShellCommand>,
    out_tx: broadcast::Sender<Vec<u8>>,
}

#[async_trait]
impl SessionTransport for SshShellTransport {
    fn metadata(&self) -> &SessionMetadata {
        &self.metadata
    }

    async fn write_input(&self, data: &[u8]) -> Result<()> {
        self.cmd_tx
            .send(ShellCommand::Write(data.to_vec()))
            .map_err(|_| BtError::Ssh("shell channel is closed".into()))
    }

    async fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        self.cmd_tx
            .send(ShellCommand::Resize(cols, rows))
            .map_err(|_| BtError::Ssh("shell channel is closed".into()))
    }

    fn subscribe_output(&self) -> broadcast::Receiver<Vec<u8>> {
        self.out_tx.subscribe()
    }

    async fn close(&self) -> Result<()> {
        let _ = self.cmd_tx.send(ShellCommand::Close);
        Ok(())
    }
}

// -----------------------------------------------------------------------------
// SFTP File Operations
// -----------------------------------------------------------------------------

#[derive(Clone)]
pub struct SftpClient {
    session: Arc<SftpSession>,
}

impl SftpClient {
    pub async fn list_dir(&self, dir: &str) -> Result<Vec<RemoteDirEntry>> {
        let clean = if dir.is_empty() { "/" } else { dir };
        let entries = self
            .session
            .read_dir(clean)
            .await
            .map_err(|e| BtError::Sftp(format!("read_dir {clean} failed: {e}")))?;
        let base = clean.trim_end_matches('/');
        let mut out = Vec::new();
        for entry in entries {
            let name = entry.file_name();
            if name == "." || name == ".." {
                continue;
            }
            let meta = entry.metadata();
            let full_path = if base.is_empty() {
                format!("/{name}")
            } else {
                format!("{base}/{name}")
            };
            out.push(RemoteDirEntry {
                name,
                full_path,
                is_dir: meta.is_dir(),
                is_symlink: meta.is_symlink(),
                size: meta.size.unwrap_or(0),
                permissions: meta.permissions.unwrap_or(0),
                modified_at: meta.mtime.unwrap_or(0) as i64,
            });
        }
        out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.cmp(&b.name)));
        Ok(out)
    }

    pub async fn read_file_bytes(&self, remote_path: &str) -> Result<Vec<u8>> {
        self.session
            .read(remote_path)
            .await
            .map_err(|e| BtError::Sftp(format!("read {remote_path} failed: {e}")))
    }

    pub async fn read_file_text(&self, remote_path: &str) -> Result<String> {
        let bytes = self.read_file_bytes(remote_path).await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub async fn write_file_bytes(&self, remote_path: &str, data: &[u8]) -> Result<()> {
        self.session
            .write(remote_path, data)
            .await
            .map_err(|e| BtError::Sftp(format!("write {remote_path} failed: {e}")))
    }

    pub async fn upload_file(&self, local_path: impl AsRef<Path>, remote_path: &str) -> Result<usize> {
        let bytes = tokio::fs::read(local_path).await?;
        let len = bytes.len();
        self.write_file_bytes(remote_path, &bytes).await?;
        Ok(len)
    }

    pub async fn download_file(&self, remote_path: &str, local_path: impl AsRef<Path>) -> Result<usize> {
        let bytes = self.read_file_bytes(remote_path).await?;
        let len = bytes.len();
        if let Some(parent) = local_path.as_ref().parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(local_path, &bytes).await?;
        Ok(len)
    }

    pub async fn create_dir(&self, remote_path: &str) -> Result<()> {
        self.session
            .create_dir(remote_path)
            .await
            .map_err(|e| BtError::Sftp(format!("mkdir {remote_path} failed: {e}")))
    }

    pub async fn remove_file(&self, remote_path: &str) -> Result<()> {
        self.session
            .remove_file(remote_path)
            .await
            .map_err(|e| BtError::Sftp(format!("remove_file {remote_path} failed: {e}")))
    }

    pub async fn remove_dir(&self, remote_path: &str) -> Result<()> {
        self.session
            .remove_dir(remote_path)
            .await
            .map_err(|e| BtError::Sftp(format!("remove_dir {remote_path} failed: {e}")))
    }

    pub async fn rename(&self, old_path: &str, new_path: &str) -> Result<()> {
        self.session
            .rename(old_path, new_path)
            .await
            .map_err(|e| BtError::Sftp(format!("rename failed: {e}")))
    }

    pub async fn chmod(&self, remote_path: &str, mode: u32) -> Result<()> {
        let mut attrs = FileAttributes::empty();
        attrs.permissions = Some(mode);
        self.session
            .set_metadata(remote_path, attrs)
            .await
            .map_err(|e| BtError::Sftp(format!("chmod {remote_path} failed: {e}")))
    }

    pub async fn chown(&self, remote_path: &str, uid: u32, gid: u32) -> Result<()> {
        let mut attrs = FileAttributes::empty();
        attrs.uid = Some(uid);
        attrs.gid = Some(gid);
        self.session
            .set_metadata(remote_path, attrs)
            .await
            .map_err(|e| BtError::Sftp(format!("chown {remote_path} failed: {e}")))
    }

    pub async fn touch(&self, remote_path: &str) -> Result<()> {
        self.write_file_bytes(remote_path, b"").await
    }

    pub async fn stat(&self, remote_path: &str) -> Result<RemoteDirEntry> {
        let meta = self
            .session
            .metadata(remote_path)
            .await
            .map_err(|e| BtError::Sftp(format!("stat {remote_path} failed: {e}")))?;
        let name = remote_path
            .rsplit('/')
            .next()
            .unwrap_or(remote_path)
            .to_string();
        Ok(RemoteDirEntry {
            name,
            full_path: remote_path.to_string(),
            is_dir: meta.is_dir(),
            is_symlink: meta.is_symlink(),
            size: meta.size.unwrap_or(0),
            permissions: meta.permissions.unwrap_or(0),
            modified_at: meta.mtime.unwrap_or(0) as i64,
        })
    }

    /// Reads `/etc/passwd` to list system users (port of `sftp.js:get_user_group`).
    pub async fn get_user_group(&self) -> Result<Vec<RemoteUser>> {
        let text = self.read_file_text("/etc/passwd").await?;
        let mut users = Vec::new();
        for line in text.lines() {
            let parts: Vec<&str> = line.split(':').collect();
            if parts.len() < 4 {
                continue;
            }
            let Ok(uid) = parts[2].parse::<u32>() else { continue };
            let Ok(gid) = parts[3].parse::<u32>() else { continue };
            if uid > 0 && uid < 1000 {
                continue;
            }
            users.push(RemoteUser {
                uid,
                gid,
                name: parts[0].to_string(),
            });
        }
        Ok(users)
    }

    /// Enables BT-Panel's API interface via SFTP (`/www/server/panel/config/api.json`)
    /// and returns the newly generated plaintext `api_token` (`token_crypt`),
    /// matching `electron/class/sftp.js:start_panel_api`.
    pub async fn enable_bt_panel_api(&self) -> Result<String> {
        let path = "/www/server/panel/config/api.json";
        let existing = self.read_file_text(path).await.unwrap_or_else(|_| "{}".into());
        let mut json: serde_json::Value =
            serde_json::from_str(&existing).unwrap_or_else(|_| serde_json::json!({}));

        let token_crypt = uuid::Uuid::new_v4().simple().to_string();
        let token_md5 = md5_hex(&token_crypt);
        if let Some(obj) = json.as_object_mut() {
            obj.insert("open".into(), serde_json::Value::Bool(true));
            obj.insert("token".into(), serde_json::Value::String(token_md5));
            obj.insert("token_crypt".into(), serde_json::Value::String(token_crypt.clone()));
            obj.insert("limit_addr".into(), serde_json::json!(["*"]));
        }
        self.write_file_bytes(path, json.to_string().as_bytes())
            .await?;
        Ok(token_crypt)
    }
}

// -----------------------------------------------------------------------------
// Linux `/proc` Telemetry Collector (port of `electron/class/system.js`)
// -----------------------------------------------------------------------------

#[derive(Default, Clone)]
struct PrevSample {
    cpu_total: u64,
    cpu_idle: u64,
    net_rx: u64,
    net_tx: u64,
    disk_read_sectors: u64,
    disk_write_sectors: u64,
    disk_ios: u64,
    timestamp_ms: i64,
    cpu_model: String,
    cpu_cores: u32,
    os_release: String,
}

#[derive(Clone)]
pub struct HostMonitor {
    sftp: SftpClient,
    prev: Arc<Mutex<PrevSample>>,
}

impl HostMonitor {
    pub fn new(sftp: SftpClient) -> Self {
        Self {
            sftp,
            prev: Arc::new(Mutex::new(PrevSample::default())),
        }
    }

    pub async fn sample(&self, hostname: &str) -> Result<HostTelemetry> {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let mut t = HostTelemetry {
            hostname: hostname.to_string(),
            sampled_at: now_ms / 1000,
            ..Default::default()
        };

        // Load static CPU/OS metadata once
        {
            let needs_static = self.prev.lock().cpu_cores == 0;
            if needs_static {
                if let Ok(cpuinfo) = self.sftp.read_file_text("/proc/cpuinfo").await {
                    let (model, cores) = parse_cpuinfo(&cpuinfo);
                    let mut p = self.prev.lock();
                    p.cpu_model = model;
                    p.cpu_cores = cores.max(1);
                }
                if let Ok(os_rel) = self.sftp.read_file_text("/etc/os-release").await {
                    let pretty = parse_os_release(&os_rel);
                    self.prev.lock().os_release = pretty;
                }
            }
            let p = self.prev.lock();
            t.cpu_model = p.cpu_model.clone();
            t.cpu_cores = p.cpu_cores;
            t.os_release = p.os_release.clone();
        }

        if let Ok(load) = self.sftp.read_file_text("/proc/loadavg").await {
            parse_loadavg(&load, &mut t);
        }
        if let Ok(uptime) = self.sftp.read_file_text("/proc/uptime").await {
            if let Some(secs) = uptime
                .split_whitespace()
                .next()
                .and_then(|s| s.parse::<f64>().ok())
            {
                t.uptime_days = (secs / 86400.0) as u64;
            }
        }
        if let Ok(mem) = self.sftp.read_file_text("/proc/meminfo").await {
            parse_meminfo(&mem, &mut t);
        }
        if let Ok(stat) = self.sftp.read_file_text("/proc/stat").await {
            let (total, idle) = parse_proc_stat(&stat);
            let mut p = self.prev.lock();
            if p.cpu_total > 0 && total > p.cpu_total {
                let dt = (total - p.cpu_total) as f64;
                let di = idle.saturating_sub(p.cpu_idle) as f64;
                t.cpu_percent = ((dt - di) / dt * 100.0).clamp(0.0, 100.0);
            }
            p.cpu_total = total;
            p.cpu_idle = idle;
        }
        if let Ok(net) = self.sftp.read_file_text("/proc/net/dev").await {
            let (rx, tx) = parse_net_dev(&net);
            t.net_rx_bytes = rx;
            t.net_tx_bytes = tx;
            let mut p = self.prev.lock();
            if p.timestamp_ms > 0 && now_ms > p.timestamp_ms {
                let secs = (now_ms - p.timestamp_ms) as f64 / 1000.0;
                t.net_rx_per_sec = (rx.saturating_sub(p.net_rx) as f64 / secs) as u64;
                t.net_tx_per_sec = (tx.saturating_sub(p.net_tx) as f64 / secs) as u64;
            }
            p.net_rx = rx;
            p.net_tx = tx;
        }
        if let Ok(disk) = self.sftp.read_file_text("/proc/diskstats").await {
            let (r_sec, w_sec, ios) = parse_diskstats(&disk);
            let mut p = self.prev.lock();
            if p.timestamp_ms > 0 && now_ms > p.timestamp_ms {
                let secs = (now_ms - p.timestamp_ms) as f64 / 1000.0;
                t.disk_read_per_sec =
                    (r_sec.saturating_sub(p.disk_read_sectors) as f64 * 512.0 / secs) as u64;
                t.disk_write_per_sec =
                    (w_sec.saturating_sub(p.disk_write_sectors) as f64 * 512.0 / secs) as u64;
                t.disk_iops = (ios.saturating_sub(p.disk_ios) as f64 / secs) as u64;
            }
            p.disk_read_sectors = r_sec;
            p.disk_write_sectors = w_sec;
            p.disk_ios = ios;
        }
        self.prev.lock().timestamp_ms = now_ms;
        Ok(t)
    }
}

pub fn parse_loadavg(content: &str, out: &mut HostTelemetry) {
    let parts: Vec<&str> = content.split_whitespace().collect();
    if parts.len() >= 4 {
        out.load_one = parts[0].parse().unwrap_or(0.0);
        out.load_five = parts[1].parse().unwrap_or(0.0);
        out.load_fifteen = parts[2].parse().unwrap_or(0.0);
        if let Some((running, total)) = parts[3].split_once('/') {
            out.process_running = running.parse().unwrap_or(0);
            out.process_total = total.parse().unwrap_or(0);
        }
    }
}

pub fn parse_meminfo(content: &str, out: &mut HostTelemetry) {
    let (mut total, mut free, mut buffers, mut cached, mut shmem, mut sreclaim, mut swap_t, mut swap_f) =
        (0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
    for line in content.lines() {
        let Some((k, rest)) = line.split_once(':') else { continue };
        let val_bytes = rest
            .split_whitespace()
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0)
            * 1024;
        match k.trim() {
            "MemTotal" => total = val_bytes,
            "MemFree" => free = val_bytes,
            "Buffers" => buffers = val_bytes,
            "Cached" => cached = val_bytes,
            "Shmem" => shmem = val_bytes,
            "SReclaimable" => sreclaim = val_bytes,
            "SwapTotal" => swap_t = val_bytes,
            "SwapFree" => swap_f = val_bytes,
            _ => {}
        }
    }
    let avail_used = total
        .saturating_sub(free)
        .saturating_sub(buffers)
        .saturating_sub((cached + sreclaim).saturating_sub(shmem));
    out.mem_total_bytes = total;
    out.mem_used_bytes = avail_used;
    out.mem_percent = if total > 0 {
        (avail_used as f64 / total as f64 * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    out.swap_total_bytes = swap_t;
    out.swap_used_bytes = swap_t.saturating_sub(swap_f);
}

fn parse_cpuinfo(content: &str) -> (String, u32) {
    let mut model = String::new();
    let mut cores = 0u32;
    for line in content.lines() {
        if let Some((k, v)) = line.split_once(':') {
            match k.trim() {
                "model name" if model.is_empty() => model = v.trim().to_string(),
                "processor" => cores += 1,
                _ => {}
            }
        }
    }
    (model, cores)
}

fn parse_os_release(content: &str) -> String {
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("PRETTY_NAME=") {
            return rest.trim().trim_matches('"').to_string();
        }
    }
    "Linux".into()
}

fn parse_proc_stat(content: &str) -> (u64, u64) {
    if let Some(first) = content.lines().find(|l| l.starts_with("cpu ")) {
        let nums: Vec<u64> = first
            .split_whitespace()
            .skip(1)
            .filter_map(|s| s.parse().ok())
            .collect();
        let total: u64 = nums.iter().sum();
        let idle = nums.get(3).copied().unwrap_or(0) + nums.get(4).copied().unwrap_or(0);
        return (total, idle);
    }
    (0, 0)
}

fn parse_net_dev(content: &str) -> (u64, u64) {
    let (mut rx, mut tx) = (0u64, 0u64);
    for line in content.lines().skip(2) {
        let Some((iface, rest)) = line.split_once(':') else { continue };
        if iface.trim() == "lo" {
            continue;
        }
        let cols: Vec<u64> = rest
            .split_whitespace()
            .filter_map(|s| s.parse().ok())
            .collect();
        if cols.len() >= 9 {
            rx += cols[0];
            tx += cols[8];
        }
    }
    (rx, tx)
}

fn parse_diskstats(content: &str) -> (u64, u64, u64) {
    let (mut r_sec, mut w_sec, mut ios) = (0u64, 0u64, 0u64);
    for line in content.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 10 {
            let name = cols[2];
            if name.starts_with("loop") || name.starts_with("ram") {
                continue;
            }
            let r_ops: u64 = cols[3].parse().unwrap_or(0);
            let r_s: u64 = cols[5].parse().unwrap_or(0);
            let w_ops: u64 = cols[7].parse().unwrap_or(0);
            let w_s: u64 = cols[9].parse().unwrap_or(0);
            ios += r_ops + w_ops;
            r_sec += r_s;
            w_sec += w_s;
        }
    }
    (r_sec, w_sec, ios)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_linux_proc_metrics() {
        let mut t = HostTelemetry::default();
        parse_loadavg("0.42 0.35 0.28 2/318 4512", &mut t);
        assert!((t.load_one - 0.42).abs() < 1e-6);
        assert_eq!(t.process_running, 2);
        assert_eq!(t.process_total, 318);

        let mem = "MemTotal:       16384000 kB\nMemFree:         2048000 kB\nBuffers:          512000 kB\nCached:          4096000 kB\nShmem:            256000 kB\nSReclaimable:     512000 kB\nSwapTotal:       2097152 kB\nSwapFree:        1048576 kB\n";
        parse_meminfo(mem, &mut t);
        assert_eq!(t.mem_total_bytes, 16384000 * 1024);
        assert!(t.mem_percent > 50.0 && t.mem_percent < 65.0);
        assert_eq!(t.swap_used_bytes, 1048576 * 1024);
    }
}
