//! SSH Port Forwarding Tunnels (`-L` Local, `-R` Remote, `-D` Dynamic SOCKS5),
//! Temporary Quick-Connect Link Parser (`ssh://`, `ssh user@host -p 2222`, `telnet://`, `local://`),
//! Telnet RFC 854 Transport, and Local Shell Transport.

use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use async_trait::async_trait;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc, oneshot};
use uuid::Uuid;

use crate::error::{BtError, Result};
use crate::extension::{SessionMetadata, SessionTransport, TransportKind};
use crate::ssh::SshClient;

// -----------------------------------------------------------------------------
// SSH Port Forwarding Tunnels (-L / -R / -D)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TunnelMode {
    #[default]
    Local,
    Remote,
    DynamicSocks5,
}

impl TunnelMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Local => "本地转发 (-L)",
            Self::Remote => "远程转发 (-R)",
            Self::DynamicSocks5 => "动态 SOCKS5 (-D)",
        }
    }

    pub fn short_tag(self) -> &'static str {
        match self {
            Self::Local => "-L",
            Self::Remote => "-R",
            Self::DynamicSocks5 => "-D",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelRule {
    pub id: String,
    pub name: String,
    pub ssh_id: i64,
    pub mode: TunnelMode,
    pub bind_host: String,
    pub bind_port: u16,
    pub target_host: String,
    pub target_port: u16,
    #[serde(default)]
    pub auto_start: bool,
}

impl Default for TunnelRule {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().simple().to_string(),
            name: String::new(),
            ssh_id: 0,
            mode: TunnelMode::Local,
            bind_host: "127.0.0.1".into(),
            bind_port: 13306,
            target_host: "127.0.0.1".into(),
            target_port: 3306,
            auto_start: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TunnelRuntimeState {
    Stopped,
    Active {
        actual_port: u16,
        active_conns: u64,
        bytes_tx: u64,
        bytes_rx: u64,
    },
    Error(String),
}

struct ActiveTunnel {
    rule: TunnelRule,
    actual_port: u16,
    active_conns: Arc<AtomicU64>,
    bytes_tx: Arc<AtomicU64>,
    bytes_rx: Arc<AtomicU64>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    ssh_client: Arc<SshClient>,
}

/// Manages active `-L`, `-R`, and `-D` SSH tunnels asynchronously over multiplexed `SshClient` handles.
#[derive(Default)]
pub struct TunnelManager {
    active: Mutex<HashMap<String, ActiveTunnel>>,
}

impl TunnelManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state_of(&self, rule_id: &str) -> TunnelRuntimeState {
        let map = self.active.lock();
        match map.get(rule_id) {
            Some(t) => TunnelRuntimeState::Active {
                actual_port: t.actual_port,
                active_conns: t.active_conns.load(Ordering::Relaxed),
                bytes_tx: t.bytes_tx.load(Ordering::Relaxed),
                bytes_rx: t.bytes_rx.load(Ordering::Relaxed),
            },
            None => TunnelRuntimeState::Stopped,
        }
    }

    pub fn active_count(&self) -> usize {
        self.active.lock().len()
    }

    pub async fn start_tunnel(&self, rule: TunnelRule, ssh: Arc<SshClient>) -> Result<u16> {
        if self.active.lock().contains_key(&rule.id) {
            return Ok(self
                .active
                .lock()
                .get(&rule.id)
                .map(|t| t.actual_port)
                .unwrap_or(rule.bind_port));
        }

        let bind_host = if rule.bind_host.trim().is_empty() {
            "127.0.0.1".to_string()
        } else {
            rule.bind_host.trim().to_string()
        };
        let active_conns = Arc::new(AtomicU64::new(0));
        let bytes_tx = Arc::new(AtomicU64::new(0));
        let bytes_rx = Arc::new(AtomicU64::new(0));
        let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();

        let actual_port = match rule.mode {
            TunnelMode::Local => {
                let listener = TcpListener::bind((bind_host.as_str(), rule.bind_port))
                    .await
                    .map_err(|e| {
                        BtError::Proxy(format!(
                            "本地转发绑定 {bind_host}:{} 失败: {e}",
                            rule.bind_port
                        ))
                    })?;
                let port = listener.local_addr()?.port();
                let target_host = rule.target_host.clone();
                let target_port = rule.target_port;
                let ssh_c = ssh.clone();
                let conns = active_conns.clone();
                let tx_cnt = bytes_tx.clone();
                let rx_cnt = bytes_rx.clone();

                tokio::spawn(async move {
                    loop {
                        tokio::select! {
                            _ = &mut shutdown_rx => break,
                            accepted = listener.accept() => {
                                let Ok((mut inbound, peer)) = accepted else { break };
                                let ssh_c = ssh_c.clone();
                                let th = target_host.clone();
                                let conns = conns.clone();
                                let tx_cnt = tx_cnt.clone();
                                let rx_cnt = rx_cnt.clone();
                                tokio::spawn(async move {
                                    conns.fetch_add(1, Ordering::Relaxed);
                                    if let Ok(mut outbound) = ssh_c
                                        .open_direct_tcpip(&th, target_port, &peer.ip().to_string(), peer.port())
                                        .await
                                    {
                                        if let Ok((up, down)) = tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await {
                                            tx_cnt.fetch_add(up, Ordering::Relaxed);
                                            rx_cnt.fetch_add(down, Ordering::Relaxed);
                                        }
                                    }
                                    conns.fetch_sub(1, Ordering::Relaxed);
                                });
                            }
                        }
                    }
                });
                port
            }
            TunnelMode::DynamicSocks5 => {
                let listener = TcpListener::bind((bind_host.as_str(), rule.bind_port))
                    .await
                    .map_err(|e| {
                        BtError::Proxy(format!(
                            "动态 SOCKS5 绑定 {bind_host}:{} 失败: {e}",
                            rule.bind_port
                        ))
                    })?;
                let port = listener.local_addr()?.port();
                let ssh_c = ssh.clone();
                let conns = active_conns.clone();
                let tx_cnt = bytes_tx.clone();
                let rx_cnt = bytes_rx.clone();

                tokio::spawn(async move {
                    loop {
                        tokio::select! {
                            _ = &mut shutdown_rx => break,
                            accepted = listener.accept() => {
                                let Ok((inbound, peer)) = accepted else { break };
                                let ssh_c = ssh_c.clone();
                                let conns = conns.clone();
                                let tx_cnt = tx_cnt.clone();
                                let rx_cnt = rx_cnt.clone();
                                tokio::spawn(async move {
                                    conns.fetch_add(1, Ordering::Relaxed);
                                    let _ = handle_dynamic_socks5_client(
                                        inbound,
                                        peer,
                                        ssh_c,
                                        tx_cnt,
                                        rx_cnt,
                                    )
                                    .await;
                                    conns.fetch_sub(1, Ordering::Relaxed);
                                });
                            }
                        }
                    }
                });
                port
            }
            TunnelMode::Remote => {
                let bound = ssh.request_remote_forward(&bind_host, rule.bind_port).await?;
                let target_host = rule.target_host.clone();
                let target_port = rule.target_port;
                let ssh_c = ssh.clone();
                let conns = active_conns.clone();
                let tx_cnt = bytes_tx.clone();
                let rx_cnt = bytes_rx.clone();

                tokio::spawn(async move {
                    loop {
                        tokio::select! {
                            _ = &mut shutdown_rx => break,
                            incoming = ssh_c.accept_remote_forwarded() => {
                                let Some(fwd) = incoming else { break };
                                let th = target_host.clone();
                                let conns = conns.clone();
                                let tx_cnt = tx_cnt.clone();
                                let rx_cnt = rx_cnt.clone();
                                tokio::spawn(async move {
                                    conns.fetch_add(1, Ordering::Relaxed);
                                    let mut ssh_stream = fwd.channel.into_stream();
                                    if let Ok(mut local) = TcpStream::connect((th.as_str(), target_port)).await {
                                        if let Ok((up, down)) = tokio::io::copy_bidirectional(&mut ssh_stream, &mut local).await {
                                            tx_cnt.fetch_add(up, Ordering::Relaxed);
                                            rx_cnt.fetch_add(down, Ordering::Relaxed);
                                        }
                                    }
                                    conns.fetch_sub(1, Ordering::Relaxed);
                                });
                            }
                        }
                    }
                });
                bound
            }
        };

        self.active.lock().insert(
            rule.id.clone(),
            ActiveTunnel {
                rule,
                actual_port,
                active_conns,
                bytes_tx,
                bytes_rx,
                shutdown_tx: Some(shutdown_tx),
                ssh_client: ssh,
            },
        );
        Ok(actual_port)
    }

    pub async fn stop_tunnel(&self, rule_id: &str) {
        let removed = self.active.lock().remove(rule_id);
        if let Some(mut t) = removed {
            if let Some(tx) = t.shutdown_tx.take() {
                let _ = tx.send(());
            }
            if t.rule.mode == TunnelMode::Remote {
                let _ = t
                    .ssh_client
                    .cancel_remote_forward(&t.rule.bind_host, t.actual_port)
                    .await;
            }
        }
    }

    pub async fn stop_all(&self) {
        let ids: Vec<String> = self.active.lock().keys().cloned().collect();
        for id in ids {
            self.stop_tunnel(&id).await;
        }
    }
}

async fn handle_dynamic_socks5_client(
    mut stream: TcpStream,
    peer: std::net::SocketAddr,
    ssh: Arc<SshClient>,
    tx_cnt: Arc<AtomicU64>,
    rx_cnt: Arc<AtomicU64>,
) -> Result<()> {
    let mut header = [0u8; 2];
    stream.read_exact(&mut header).await?;
    if header[0] != 0x05 {
        return Err(BtError::Proxy("not SOCKS5".into()));
    }
    let nmethods = header[1] as usize;
    let mut methods = vec![0u8; nmethods];
    stream.read_exact(&mut methods).await?;
    // Reply: No Auth Required (0x00)
    stream.write_all(&[0x05, 0x00]).await?;

    let mut req = [0u8; 4];
    stream.read_exact(&mut req).await?;
    if req[1] != 0x01 {
        let _ = stream
            .write_all(&[0x05, 0x07, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
            .await;
        return Err(BtError::Proxy("only CONNECT supported".into()));
    }
    let target_host = match req[3] {
        0x01 => {
            let mut ip = [0u8; 4];
            stream.read_exact(&mut ip).await?;
            Ipv4Addr::from(ip).to_string()
        }
        0x03 => {
            let mut len = [0u8; 1];
            stream.read_exact(&mut len).await?;
            let mut dom = vec![0u8; len[0] as usize];
            stream.read_exact(&mut dom).await?;
            String::from_utf8_lossy(&dom).into_owned()
        }
        0x04 => {
            let mut ip = [0u8; 16];
            stream.read_exact(&mut ip).await?;
            Ipv6Addr::from(ip).to_string()
        }
        _ => return Err(BtError::Proxy("unsupported ATYP".into())),
    };
    let mut port_buf = [0u8; 2];
    stream.read_exact(&mut port_buf).await?;
    let target_port = u16::from_be_bytes(port_buf);

    match ssh
        .open_direct_tcpip(&target_host, target_port, &peer.ip().to_string(), peer.port())
        .await
    {
        Ok(mut remote) => {
            stream
                .write_all(&[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await?;
            if let Ok((up, down)) = tokio::io::copy_bidirectional(&mut stream, &mut remote).await {
                tx_cnt.fetch_add(up, Ordering::Relaxed);
                rx_cnt.fetch_add(down, Ordering::Relaxed);
            }
            Ok(())
        }
        Err(e) => {
            let _ = stream
                .write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await;
            Err(e)
        }
    }
}

// -----------------------------------------------------------------------------
// Temporary Quick-Connect Link Parser (`ssh://`, `ssh user@host -p 22`, `telnet://`, `local://`)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemporaryLink {
    Ssh {
        host: String,
        port: u16,
        username: String,
    },
    Telnet {
        host: String,
        port: u16,
    },
    LocalShell {
        shell: String,
    },
}

/// Parses one-off quick-connect strings without requiring saving a connection:
/// - `ssh://root@192.168.1.10:2222`
/// - `ssh -p 2222 ubuntu@10.0.0.5`
/// - `root@10.0.0.5:2222`
/// - `telnet://192.168.1.1:23` or `telnet 192.168.1.1 2323`
/// - `local://powershell`, `local://cmd`, `local://wsl`, `local`
pub fn parse_temporary_link(raw: &str) -> Result<TemporaryLink> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(BtError::InvalidArgument("请输入连接地址或命令".into()));
    }
    let lower = trimmed.to_ascii_lowercase();

    if lower == "local" || lower.starts_with("local://") {
        let shell = trimmed
            .get(8..)
            .unwrap_or("")
            .trim()
            .to_string();
        return Ok(TemporaryLink::LocalShell {
            shell: if shell.is_empty() {
                default_local_shell().to_string()
            } else {
                shell
            },
        });
    }

    if lower.starts_with("telnet://") || lower.starts_with("telnet ") {
        let rest = if lower.starts_with("telnet://") {
            &trimmed[9..]
        } else {
            trimmed[7..].trim()
        };
        let (host, port) = if let Some((h, p)) = rest.split_once(' ') {
            (
                h.trim().to_string(),
                p.trim().parse::<u16>().unwrap_or(23),
            )
        } else if let Some((h, p)) = rest.rsplit_once(':') {
            (
                h.trim_matches(['[', ']']).to_string(),
                p.trim().parse::<u16>().unwrap_or(23),
            )
        } else {
            (rest.trim().to_string(), 23)
        };
        if host.is_empty() {
            return Err(BtError::InvalidArgument("缺少 Telnet 主机地址".into()));
        }
        return Ok(TemporaryLink::Telnet { host, port });
    }

    if lower.starts_with("ssh://") {
        let u = url::Url::parse(trimmed)
            .map_err(|e| BtError::InvalidArgument(format!("无效 SSH URL: {e}")))?;
        let host = u
            .host_str()
            .ok_or_else(|| BtError::InvalidArgument("SSH URL 缺少主机名".into()))?
            .to_string();
        let port = u.port().unwrap_or(22);
        let username = if u.username().is_empty() {
            "root".to_string()
        } else {
            u.username().to_string()
        };
        return Ok(TemporaryLink::Ssh {
            host,
            port,
            username,
        });
    }

    // Parse CLI form: `ssh -p 2222 user@host` or `user@host:2222`
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    let mut i = if tokens.first().is_some_and(|t| t.eq_ignore_ascii_case("ssh")) {
        1
    } else {
        0
    };
    let mut port: Option<u16> = None;
    let mut user_flag: Option<String> = None;
    let mut target: Option<String> = None;

    while i < tokens.len() {
        let t = tokens[i];
        if t == "-p" && i + 1 < tokens.len() {
            port = Some(
                tokens[i + 1]
                    .parse::<u16>()
                    .map_err(|_| BtError::InvalidArgument("无效 SSH 端口号".into()))?,
            );
            i += 2;
        } else if let Some(p_str) = t.strip_prefix("-p") {
            if !p_str.is_empty() {
                port = Some(
                    p_str
                        .parse::<u16>()
                        .map_err(|_| BtError::InvalidArgument("无效 SSH 端口号".into()))?,
                );
            }
            i += 1;
        } else if t == "-l" && i + 1 < tokens.len() {
            user_flag = Some(tokens[i + 1].to_string());
            i += 2;
        } else if t.starts_with('-') {
            i += 1;
        } else {
            target = Some(t.to_string());
            i += 1;
        }
    }

    let target = target.ok_or_else(|| BtError::InvalidArgument("未识别到目标主机地址".into()))?;
    let (user_part, host_port) = match target.split_once('@') {
        Some((u, hp)) => (Some(u.to_string()), hp),
        None => (None, target.as_str()),
    };
    let (host, inline_port) = if let Some((h, p)) = host_port.rsplit_once(':') {
        if let Ok(parsed) = p.parse::<u16>() {
            (h.trim_matches(['[', ']']).to_string(), Some(parsed))
        } else {
            (host_port.to_string(), None)
        }
    } else {
        (host_port.to_string(), None)
    };
    if host.is_empty() {
        return Err(BtError::InvalidArgument("主机地址不能为空".into()));
    }

    Ok(TemporaryLink::Ssh {
        host,
        port: port.or(inline_port).unwrap_or(22),
        username: user_part.or(user_flag).unwrap_or_else(|| "root".into()),
    })
}

pub fn default_local_shell() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "powershell.exe"
    }
    #[cfg(not(target_os = "windows"))]
    {
        "/bin/bash"
    }
}

// -----------------------------------------------------------------------------
// Telnet (RFC 854 IAC / NAWS) SessionTransport
// -----------------------------------------------------------------------------

enum TransportCmd {
    Write(Vec<u8>),
    Resize(u16, u16),
    Close,
}

pub struct TelnetTransport {
    metadata: SessionMetadata,
    cmd_tx: mpsc::UnboundedSender<TransportCmd>,
    out_tx: broadcast::Sender<Vec<u8>>,
}

impl TelnetTransport {
    pub async fn connect(host: &str, port: u16) -> Result<Arc<Self>> {
        let stream = TcpStream::connect((host, port))
            .await
            .map_err(|e| BtError::Ssh(format!("Telnet 连接 {host}:{port} 失败: {e}")))?;
        let (mut reader, mut writer) = stream.into_split();

        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<TransportCmd>();
        let (out_tx, _) = broadcast::channel::<Vec<u8>>(512);
        let out_tx_task = out_tx.clone();

        tokio::spawn(async move {
            let mut read_buf = [0u8; 4096];
            loop {
                tokio::select! {
                    Some(cmd) = cmd_rx.recv() => {
                        match cmd {
                            TransportCmd::Write(bytes) => {
                                // Escape literal 0xFF as IAC IAC
                                let mut escaped = Vec::with_capacity(bytes.len());
                                for b in bytes {
                                    escaped.push(b);
                                    if b == 0xFF {
                                        escaped.push(0xFF);
                                    }
                                }
                                if writer.write_all(&escaped).await.is_err() {
                                    break;
                                }
                            }
                            TransportCmd::Resize(cols, rows) => {
                                // RFC 1073 NAWS subnegotiation: IAC SB NAWS cols_hi cols_lo rows_hi rows_lo IAC SE
                                let c = cols.to_be_bytes();
                                let r = rows.to_be_bytes();
                                let frame = [255, 250, 31, c[0], c[1], r[0], r[1], 255, 240];
                                let _ = writer.write_all(&frame).await;
                            }
                            TransportCmd::Close => break,
                        }
                    }
                    res = reader.read(&mut read_buf) => {
                        match res {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                let (clean, replies) = strip_and_reply_telnet_iac(&read_buf[..n]);
                                if !replies.is_empty() {
                                    let _ = writer.write_all(&replies).await;
                                }
                                if !clean.is_empty() {
                                    let _ = out_tx_task.send(clean);
                                }
                            }
                        }
                    }
                }
            }
        });

        Ok(Arc::new(Self {
            metadata: SessionMetadata {
                session_id: Uuid::new_v4(),
                title: format!("Telnet {host}:{port}"),
                host_label: format!("telnet://{host}:{port}"),
                kind: TransportKind::Custom("telnet".into()),
                ssh_id: None,
                recording_enabled: false,
            },
            cmd_tx,
            out_tx,
        }))
    }
}

/// Strips RFC 854 Telnet IAC commands from the display stream and generates minimal
/// WILL/WONT/DO/DONT negotiation replies (enabling SGA & NAWS, refusing unknown options).
pub fn strip_and_reply_telnet_iac(input: &[u8]) -> (Vec<u8>, Vec<u8>) {
    const IAC: u8 = 255;
    const DONT: u8 = 254;
    const DO: u8 = 253;
    const WONT: u8 = 252;
    const WILL: u8 = 251;
    const SB: u8 = 250;
    const SE: u8 = 240;
    const OPT_ECHO: u8 = 1;
    const OPT_SGA: u8 = 3;
    const OPT_NAWS: u8 = 31;

    let mut clean = Vec::with_capacity(input.len());
    let mut replies = Vec::new();
    let mut i = 0;
    while i < input.len() {
        if input[i] != IAC {
            clean.push(input[i]);
            i += 1;
            continue;
        }
        if i + 1 >= input.len() {
            break;
        }
        let cmd = input[i + 1];
        match cmd {
            IAC => {
                clean.push(IAC);
                i += 2;
            }
            DO | DONT | WILL | WONT => {
                if i + 2 >= input.len() {
                    break;
                }
                let opt = input[i + 2];
                match cmd {
                    DO => {
                        if opt == OPT_NAWS || opt == OPT_SGA {
                            replies.extend_from_slice(&[IAC, WILL, opt]);
                        } else {
                            replies.extend_from_slice(&[IAC, WONT, opt]);
                        }
                    }
                    WILL => {
                        if opt == OPT_ECHO || opt == OPT_SGA {
                            replies.extend_from_slice(&[IAC, DO, opt]);
                        } else {
                            replies.extend_from_slice(&[IAC, DONT, opt]);
                        }
                    }
                    _ => {}
                }
                i += 3;
            }
            SB => {
                i += 2;
                while i + 1 < input.len() {
                    if input[i] == IAC && input[i + 1] == SE {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
            }
            _ => i += 2,
        }
    }
    (clean, replies)
}

#[async_trait]
impl SessionTransport for TelnetTransport {
    fn metadata(&self) -> &SessionMetadata {
        &self.metadata
    }

    async fn write_input(&self, data: &[u8]) -> Result<()> {
        self.cmd_tx
            .send(TransportCmd::Write(data.to_vec()))
            .map_err(|_| BtError::Ssh("Telnet 连接已关闭".into()))
    }

    async fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        let _ = self.cmd_tx.send(TransportCmd::Resize(cols, rows));
        Ok(())
    }

    fn subscribe_output(&self) -> broadcast::Receiver<Vec<u8>> {
        self.out_tx.subscribe()
    }

    async fn close(&self) -> Result<()> {
        let _ = self.cmd_tx.send(TransportCmd::Close);
        Ok(())
    }
}

// -----------------------------------------------------------------------------
// Local Shell SessionTransport (PowerShell / CMD / WSL / Bash)
// -----------------------------------------------------------------------------

pub struct LocalShellTransport {
    metadata: SessionMetadata,
    cmd_tx: mpsc::UnboundedSender<TransportCmd>,
    out_tx: broadcast::Sender<Vec<u8>>,
}

impl LocalShellTransport {
    pub fn spawn(shell_program: &str) -> Result<Arc<Self>> {
        let prog = if shell_program.trim().is_empty() {
            default_local_shell()
        } else {
            shell_program.trim()
        };

        let mut cmd = tokio::process::Command::new(prog);
        if prog.to_ascii_lowercase().contains("powershell") || prog.eq_ignore_ascii_case("pwsh") {
            cmd.args(["-NoLogo", "-NoExit"]);
        }
        cmd.stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());

        #[cfg(target_os = "windows")]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| BtError::Ssh(format!("启动本地终端 `{prog}` 失败: {e}")))?;

        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| BtError::Ssh("无法获取本地终端 stdin".into()))?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| BtError::Ssh("无法获取本地终端 stdout".into()))?;
        let mut stderr = child
            .stderr
            .take()
            .ok_or_else(|| BtError::Ssh("无法获取本地终端 stderr".into()))?;

        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<TransportCmd>();
        let (out_tx, _) = broadcast::channel::<Vec<u8>>(512);
        let out_tx_stdout = out_tx.clone();
        let out_tx_stderr = out_tx.clone();

        tokio::spawn(async move {
            let mut buf = [0u8; 4096];
            while let Ok(n) = stdout.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                let converted = lf_to_crlf(&buf[..n]);
                let _ = out_tx_stdout.send(converted);
            }
        });

        tokio::spawn(async move {
            let mut buf = [0u8; 4096];
            while let Ok(n) = stderr.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                let converted = lf_to_crlf(&buf[..n]);
                let _ = out_tx_stderr.send(converted);
            }
        });

        let out_tx_echo = out_tx.clone();
        tokio::spawn(async move {
            while let Some(c) = cmd_rx.recv().await {
                match c {
                    TransportCmd::Write(bytes) => {
                        // Local piped shell does not echo back by itself, so provide local echo
                        let mut to_child = Vec::with_capacity(bytes.len());
                        let mut echo = Vec::with_capacity(bytes.len());
                        for b in bytes {
                            if b == b'\r' {
                                to_child.push(b'\n');
                                echo.extend_from_slice(b"\r\n");
                            } else {
                                to_child.push(b);
                                echo.push(b);
                            }
                        }
                        let _ = out_tx_echo.send(echo);
                        if stdin.write_all(&to_child).await.is_err() {
                            break;
                        }
                        let _ = stdin.flush().await;
                    }
                    TransportCmd::Resize(_, _) => {}
                    TransportCmd::Close => {
                        let _ = child.kill().await;
                        break;
                    }
                }
            }
        });

        Ok(Arc::new(Self {
            metadata: SessionMetadata {
                session_id: Uuid::new_v4(),
                title: format!("本地终端 ({prog})"),
                host_label: format!("local://{prog}"),
                kind: TransportKind::LocalPty,
                ssh_id: None,
                recording_enabled: false,
            },
            cmd_tx,
            out_tx,
        }))
    }
}

fn lf_to_crlf(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 16);
    let mut prev = 0u8;
    for &b in bytes {
        if b == b'\n' && prev != b'\r' {
            out.push(b'\r');
        }
        out.push(b);
        prev = b;
    }
    out
}

#[async_trait]
impl SessionTransport for LocalShellTransport {
    fn metadata(&self) -> &SessionMetadata {
        &self.metadata
    }

    async fn write_input(&self, data: &[u8]) -> Result<()> {
        self.cmd_tx
            .send(TransportCmd::Write(data.to_vec()))
            .map_err(|_| BtError::Ssh("本地终端已退出".into()))
    }

    async fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        let _ = self.cmd_tx.send(TransportCmd::Resize(cols, rows));
        Ok(())
    }

    fn subscribe_output(&self) -> broadcast::Receiver<Vec<u8>> {
        self.out_tx.subscribe()
    }

    async fn close(&self) -> Result<()> {
        let _ = self.cmd_tx.send(TransportCmd::Close);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_temporary_ssh_telnet_and_local_links() {
        assert_eq!(
            parse_temporary_link("ssh://deploy@10.0.0.8:2222").unwrap(),
            TemporaryLink::Ssh {
                host: "10.0.0.8".into(),
                port: 2222,
                username: "deploy".into(),
            }
        );
        assert_eq!(
            parse_temporary_link("ssh -p 2022 -l admin 192.168.1.9").unwrap(),
            TemporaryLink::Ssh {
                host: "192.168.1.9".into(),
                port: 2022,
                username: "admin".into(),
            }
        );
        assert_eq!(
            parse_temporary_link("telnet://192.168.1.1:2323").unwrap(),
            TemporaryLink::Telnet {
                host: "192.168.1.1".into(),
                port: 2323,
            }
        );
        assert!(matches!(
            parse_temporary_link("local://pwsh").unwrap(),
            TemporaryLink::LocalShell { shell } if shell == "pwsh"
        ));
    }

    #[test]
    fn strips_telnet_iac_and_replies_naws() {
        let raw = [255, 253, 31, b'O', b'K', 255, 251, 1];
        let (clean, reply) = strip_and_reply_telnet_iac(&raw);
        assert_eq!(clean, b"OK");
        assert_eq!(reply, [255, 251, 31, 255, 253, 1]);
    }
}
