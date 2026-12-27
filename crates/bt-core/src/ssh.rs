//! Real async SSH2 + SFTP + Linux `/proc` telemetry implementation powered by `russh` & `russh-sftp`.
//!
//! `SshShellTransport` implements `SessionTransport` so SSH sessions share the exact same
//! interface as future OxideTerm transports (Local PTY, Docker, Mosh, Serial).

use std::borrow::Cow;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use parking_lot::Mutex;
use russh::client::{self, Handle, Handler, KeyboardInteractiveAuthResponse, Msg};
use russh::keys::{
    Algorithm, EcdsaCurve, HashAlg, PrivateKeyWithHashAlg, PublicKey, decode_secret_key,
};
use russh::{Channel, ChannelMsg, ChannelStream, Disconnect, Preferred, cipher, kex, mac};
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::FileAttributes;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex as AsyncMutex, broadcast, mpsc};
use uuid::Uuid;

use crate::crypto::md5_hex;
use crate::error::{BtError, Result};
use crate::extension::{
    EventBus, ExtensionRegistry, SessionMetadata, SessionTransport, TransportKind, WorkspaceEvent,
};
use crate::models::{HostTelemetry, ProxyInfo, RemoteDirEntry, RemoteUser, SshAuthType, SshHostInfo};
use crate::proxy::connect_via_proxy;

/// SSH negotiation preset inspired by NyaTerm's per-connection algorithm preferences.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum SshAlgorithmMode {
    /// Modern strong defaults (`russh::Preferred::DEFAULT`).
    #[default]
    Standard,
    /// Broad compatibility with older OpenSSH / CentOS 7 / Dropbear / switches.
    Compatible,
    /// Maximum legacy compatibility (includes `diffie-hellman-group1-sha1`, `3des-cbc`, `ssh-rsa`).
    Legacy,
}

impl SshAlgorithmMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "安全标准",
            Self::Compatible => "兼容模式",
            Self::Legacy => "老旧设备",
        }
    }

    pub fn to_preferred(self) -> Preferred {
        match self {
            Self::Standard => Preferred::DEFAULT,
            Self::Compatible => Preferred {
                kex: Cow::Owned(vec![
                    kex::CURVE25519,
                    kex::CURVE25519_PRE_RFC_8731,
                    kex::ECDH_SHA2_NISTP256,
                    kex::ECDH_SHA2_NISTP384,
                    kex::ECDH_SHA2_NISTP521,
                    kex::DH_G16_SHA512,
                    kex::DH_G14_SHA256,
                    kex::DH_GEX_SHA256,
                    kex::DH_G14_SHA1,
                    kex::DH_GEX_SHA1,
                    kex::EXTENSION_SUPPORT_AS_CLIENT,
                    kex::EXTENSION_OPENSSH_STRICT_KEX_AS_CLIENT,
                ]),
                key: Cow::Owned(vec![
                    Algorithm::Ed25519,
                    Algorithm::Ecdsa {
                        curve: EcdsaCurve::NistP256,
                    },
                    Algorithm::Ecdsa {
                        curve: EcdsaCurve::NistP384,
                    },
                    Algorithm::Rsa {
                        hash: Some(HashAlg::Sha512),
                    },
                    Algorithm::Rsa {
                        hash: Some(HashAlg::Sha256),
                    },
                    Algorithm::Rsa { hash: None },
                    Algorithm::Ecdsa {
                        curve: EcdsaCurve::NistP521,
                    },
                ]),
                cipher: Cow::Owned(vec![
                    cipher::CHACHA20_POLY1305,
                    cipher::AES_256_GCM,
                    cipher::AES_256_CTR,
                    cipher::AES_192_CTR,
                    cipher::AES_128_CTR,
                    cipher::AES_256_CBC,
                    cipher::AES_192_CBC,
                    cipher::AES_128_CBC,
                ]),
                mac: Cow::Owned(vec![
                    mac::HMAC_SHA512_ETM,
                    mac::HMAC_SHA256_ETM,
                    mac::HMAC_SHA512,
                    mac::HMAC_SHA256,
                    mac::HMAC_SHA1_ETM,
                    mac::HMAC_SHA1,
                ]),
                ..Preferred::DEFAULT
            },
            Self::Legacy => Preferred {
                kex: Cow::Owned(vec![
                    kex::CURVE25519,
                    kex::CURVE25519_PRE_RFC_8731,
                    kex::ECDH_SHA2_NISTP256,
                    kex::DH_G14_SHA256,
                    kex::DH_GEX_SHA256,
                    kex::DH_G14_SHA1,
                    kex::DH_GEX_SHA1,
                    kex::DH_G1_SHA1,
                    kex::EXTENSION_SUPPORT_AS_CLIENT,
                ]),
                key: Cow::Owned(vec![
                    Algorithm::Ed25519,
                    Algorithm::Rsa {
                        hash: Some(HashAlg::Sha512),
                    },
                    Algorithm::Rsa {
                        hash: Some(HashAlg::Sha256),
                    },
                    Algorithm::Rsa { hash: None },
                    Algorithm::Ecdsa {
                        curve: EcdsaCurve::NistP256,
                    },
                ]),
                cipher: Cow::Owned(vec![
                    cipher::CHACHA20_POLY1305,
                    cipher::AES_256_GCM,
                    cipher::AES_256_CTR,
                    cipher::AES_128_CTR,
                    cipher::AES_256_CBC,
                    cipher::AES_128_CBC,
                ]),
                mac: Cow::Owned(vec![
                    mac::HMAC_SHA256_ETM,
                    mac::HMAC_SHA256,
                    mac::HMAC_SHA1_ETM,
                    mac::HMAC_SHA1,
                ]),
                ..Preferred::DEFAULT
            },
        }
    }
}

/// Host key verification policy (TOFU / Strict / AcceptAll).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum KnownHostPolicy {
    #[default]
    TrustOnFirstUse,
    Strict,
    AcceptAll,
}

impl KnownHostPolicy {
    pub fn label(self) -> &'static str {
        match self {
            Self::TrustOnFirstUse => "首次信任 (TOFU)",
            Self::Strict => "严格校验",
            Self::AcceptAll => "全部允许",
        }
    }
}

/// Recorded SSH host key fingerprint for `known_hosts` verification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownHostRecord {
    pub host_port: String,
    pub algorithm: String,
    pub fingerprint: String,
    pub first_seen_at: i64,
    pub last_seen_at: i64,
}

/// Extra options passed when establishing an SSH2 session.
#[derive(Clone, Default)]
pub struct SshConnectOptions {
    pub algorithm_mode: SshAlgorithmMode,
    pub keepalive_secs: u64,
    pub otp_code: Option<String>,
    pub known_host_policy: KnownHostPolicy,
    /// Expected SHA-256 fingerprint for this `host:port`, if previously recorded.
    pub expected_fingerprint: Option<String>,
}

/// Incoming remote-forwarded TCP channel opened by the SSH server (`-R` tunnel).
pub struct RemoteForwardedChannel {
    pub channel: Channel<Msg>,
    pub connected_address: String,
    pub connected_port: u32,
}

struct SshClientHandler {
    policy: KnownHostPolicy,
    expected_fp: Option<String>,
    observed_key: Arc<Mutex<Option<(String, String)>>>,
    forwarded_tx: mpsc::UnboundedSender<RemoteForwardedChannel>,
}

impl Handler for SshClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKey,
    ) -> std::result::Result<bool, Self::Error> {
        let alg = server_public_key.algorithm().to_string();
        let fp = server_public_key.fingerprint(HashAlg::Sha256).to_string();
        *self.observed_key.lock() = Some((alg, fp.clone()));

        match self.policy {
            KnownHostPolicy::AcceptAll => Ok(true),
            KnownHostPolicy::TrustOnFirstUse => match &self.expected_fp {
                Some(expected) if !expected.is_empty() => Ok(expected == &fp),
                _ => Ok(true),
            },
            KnownHostPolicy::Strict => match &self.expected_fp {
                Some(expected) if !expected.is_empty() => Ok(expected == &fp),
                _ => Ok(false),
            },
        }
    }

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: Channel<Msg>,
        connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        _session: &mut client::Session,
    ) -> std::result::Result<(), Self::Error> {
        let _ = self.forwarded_tx.send(RemoteForwardedChannel {
            channel,
            connected_address: connected_address.to_string(),
            connected_port,
        });
        Ok(())
    }
}

/// Active authenticated SSH2 session handle capable of multiplexing shell, exec,
/// SFTP, jump-host forwarding, and Local/Remote/Dynamic tunnels.
pub struct SshClient {
    handle: Arc<AsyncMutex<Handle<SshClientHandler>>>,
    host_info: SshHostInfo,
    server_key: Option<(String, String)>,
    forwarded_rx: Arc<AsyncMutex<mpsc::UnboundedReceiver<RemoteForwardedChannel>>>,
    _jump_parents: Vec<Arc<SshClient>>,
}

impl SshClient {
    pub async fn connect(host: &SshHostInfo, proxy: Option<&ProxyInfo>) -> Result<Self> {
        Self::connect_with_options(host, proxy, &[], SshConnectOptions::default()).await
    }

    /// Connects to `host`, optionally traversing an ordered chain of SSH jump hosts
    /// (`jump_hosts = [(jump_host, jump_proxy), ...]`) with cycle detection and
    /// configurable algorithm mode, host-key policy, keep-alive, and OTP keyboard-interactive auth.
    pub async fn connect_with_options(
        host: &SshHostInfo,
        proxy: Option<&ProxyInfo>,
        jump_hosts: &[(SshHostInfo, Option<ProxyInfo>)],
        opts: SshConnectOptions,
    ) -> Result<Self> {
        // Cycle guard on jump chain
        let mut seen_ids = HashSet::new();
        if host.ssh_id > 0 {
            seen_ids.insert(host.ssh_id);
        }
        for (jh, _) in jump_hosts {
            if jh.ssh_id > 0 && !seen_ids.insert(jh.ssh_id) {
                return Err(BtError::Ssh(format!(
                    "检测到跳板机循环引用 (host_id={})",
                    jh.ssh_id
                )));
            }
        }

        // Recursively establish jump chain if configured
        let mut jump_parents: Vec<Arc<SshClient>> = Vec::new();
        if !jump_hosts.is_empty() {
            for (idx, (jh, jp)) in jump_hosts.iter().enumerate() {
                let hop_opts = SshConnectOptions {
                    algorithm_mode: opts.algorithm_mode,
                    keepalive_secs: opts.keepalive_secs,
                    otp_code: None,
                    known_host_policy: KnownHostPolicy::AcceptAll,
                    expected_fingerprint: None,
                };
                let hop = if idx == 0 {
                    Box::pin(Self::connect_single_hop(jh, jp.as_ref(), None, hop_opts)).await?
                } else {
                    let prev = jump_parents.last().cloned();
                    Box::pin(Self::connect_single_hop(jh, None, prev, hop_opts)).await?
                };
                jump_parents.push(Arc::new(hop));
            }
        }

        let parent = jump_parents.last().cloned();
        let mut client = Self::connect_single_hop(host, proxy, parent, opts).await?;
        client._jump_parents = jump_parents;
        Ok(client)
    }

    async fn connect_single_hop(
        host: &SshHostInfo,
        proxy: Option<&ProxyInfo>,
        jump_parent: Option<Arc<SshClient>>,
        opts: SshConnectOptions,
    ) -> Result<Self> {
        let keepalive = if opts.keepalive_secs == 0 {
            25
        } else {
            opts.keepalive_secs.clamp(5, 300)
        };
        let mut cfg = client::Config::default();
        cfg.inactivity_timeout = Some(Duration::from_secs(300));
        cfg.keepalive_interval = Some(Duration::from_secs(keepalive));
        cfg.keepalive_max = 3;
        cfg.preferred = opts.algorithm_mode.to_preferred();
        let cfg = Arc::new(cfg);

        let observed_key = Arc::new(Mutex::new(None));
        let (forwarded_tx, forwarded_rx) = mpsc::unbounded_channel();
        let handler = SshClientHandler {
            policy: opts.known_host_policy,
            expected_fp: opts.expected_fingerprint.clone(),
            observed_key: observed_key.clone(),
            forwarded_tx,
        };

        let mut handle = if let Some(parent) = jump_parent {
            let stream = parent
                .open_direct_tcpip(&host.host, host.port, "127.0.0.1", 0)
                .await?;
            client::connect_stream(cfg, stream, handler)
                .await
                .map_err(|e| BtError::Ssh(format!("经由跳板机握手失败: {e}")))?
        } else if let Some(p) = proxy {
            let stream = connect_via_proxy(&host.host, host.port, p).await?;
            client::connect_stream(cfg, stream, handler)
                .await
                .map_err(|e| BtError::Ssh(format!("经由代理握手失败: {e}")))?
        } else {
            client::connect(cfg, (host.host.as_str(), host.port), handler)
                .await
                .map_err(|e| {
                    BtError::Ssh(format!(
                        "SSH 连接 {}:{} 失败 (若为老旧主机请尝试切换兼容/老旧算法模式): {e}",
                        host.host, host.port
                    ))
                })?
        };

        let mut authed = match host.auth_type {
            SshAuthType::Password => handle
                .authenticate_password(host.username.clone(), host.password.clone())
                .await
                .map_err(|e| BtError::Ssh(format!("password auth failed: {e}")))?
                .success(),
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
                    .success()
            }
        };

        // Keyboard-interactive fallback (handles PAM password & TOTP/OTP multifactor prompts)
        if !authed && (!host.password.is_empty() || opts.otp_code.is_some()) {
            if let Ok(mut resp) = handle
                .authenticate_keyboard_interactive_start(host.username.clone(), None)
                .await
            {
                for _ in 0..4 {
                    match resp {
                        KeyboardInteractiveAuthResponse::Success => {
                            authed = true;
                            break;
                        }
                        KeyboardInteractiveAuthResponse::Failure { .. } => break,
                        KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                            let answers: Vec<String> = prompts
                                .iter()
                                .map(|p| {
                                    let low = p.prompt.to_ascii_lowercase();
                                    if (low.contains("verification")
                                        || low.contains("otp")
                                        || low.contains("token")
                                        || low.contains("code")
                                        || low.contains("authenticator"))
                                        && opts.otp_code.is_some()
                                    {
                                        opts.otp_code.clone().unwrap_or_default()
                                    } else {
                                        host.password.clone()
                                    }
                                })
                                .collect();
                            match handle.authenticate_keyboard_interactive_respond(answers).await {
                                Ok(next) => resp = next,
                                Err(_) => break,
                            }
                        }
                    }
                }
            }
        }

        if !authed {
            return Err(BtError::Ssh(format!(
                "SSH authentication rejected for {}@{}:{}",
                host.username, host.host, host.port
            )));
        }

        let server_key = observed_key.lock().clone();
        Ok(Self {
            handle: Arc::new(AsyncMutex::new(handle)),
            host_info: host.clone(),
            server_key,
            forwarded_rx: Arc::new(AsyncMutex::new(forwarded_rx)),
            _jump_parents: Vec::new(),
        })
    }

    pub fn host_info(&self) -> &SshHostInfo {
        &self.host_info
    }

    /// Returns observed `(algorithm, SHA256:...)` server host key after handshake.
    pub fn server_key_fingerprint(&self) -> Option<(String, String)> {
        self.server_key.clone()
    }

    /// Opens a `direct-tcpip` stream through this SSH session (used by `-L`, `-D` tunnels & Jump Hosts).
    pub async fn open_direct_tcpip(
        &self,
        target_host: &str,
        target_port: u16,
        originator_address: &str,
        originator_port: u16,
    ) -> Result<ChannelStream<Msg>> {
        let handle = self.handle.lock().await;
        let ch = handle
            .channel_open_direct_tcpip(
                target_host,
                target_port as u32,
                originator_address,
                originator_port as u32,
            )
            .await
            .map_err(|e| {
                BtError::Ssh(format!(
                    "direct-tcpip {target_host}:{target_port} failed: {e}"
                ))
            })?;
        Ok(ch.into_stream())
    }

    /// Requests remote TCP port forwarding (`-R`) on the SSH server. Returns the bound remote port.
    pub async fn request_remote_forward(&self, bind_host: &str, bind_port: u16) -> Result<u16> {
        let mut handle = self.handle.lock().await;
        let port = handle
            .tcpip_forward(bind_host, bind_port as u32)
            .await
            .map_err(|e| {
                BtError::Ssh(format!(
                    "remote tcpip_forward {bind_host}:{bind_port} failed: {e}"
                ))
            })?;
        Ok(if port == 0 { bind_port } else { port as u16 })
    }

    /// Cancels a previously requested remote TCP forward (`-R`).
    pub async fn cancel_remote_forward(&self, bind_host: &str, bind_port: u16) -> Result<()> {
        let handle = self.handle.lock().await;
        handle
            .cancel_tcpip_forward(bind_host, bind_port as u32)
            .await
            .map_err(|e| BtError::Ssh(format!("cancel_tcpip_forward failed: {e}")))
    }

    /// Receives the next incoming `-R` remote-forwarded TCP channel.
    pub async fn accept_remote_forwarded(&self) -> Option<RemoteForwardedChannel> {
        self.forwarded_rx.lock().await.recv().await
    }

    /// Tests SSH connectivity & authentication with full options & jump chain,
    /// returning round-trip latency (ms) and remote `uname -sn`.
    pub async fn test_connection_with_options(
        host: &SshHostInfo,
        proxy: Option<&ProxyInfo>,
        jump_hosts: &[(SshHostInfo, Option<ProxyInfo>)],
        opts: SshConnectOptions,
    ) -> Result<(u64, String)> {
        let start = std::time::Instant::now();
        let client = Self::connect_with_options(host, proxy, jump_hosts, opts).await?;
        let latency = start.elapsed().as_millis() as u64;
        let info = match client.exec("uname -sn").await {
            Ok((out, _, _)) => out.trim().to_string(),
            Err(_) => "SSH OK".into(),
        };
        let _ = client.disconnect().await;
        Ok((latency, info))
    }

    /// Tests SSH connectivity & authentication, returning round-trip latency (ms) and remote `uname -sn`.
    pub async fn test_connection(
        host: &SshHostInfo,
        proxy: Option<&ProxyInfo>,
    ) -> Result<(u64, String)> {
        Self::test_connection_with_options(host, proxy, &[], SshConnectOptions::default()).await
    }

    /// Runs a single command over an SSH exec channel and returns stdout + stderr + exit code.
    pub async fn exec(&self, command: &str) -> Result<(String, String, Option<u32>)> {
        self.exec_with_stdin(command, None).await
    }

    /// Runs a command over an SSH exec channel, optionally feeding a script over stdin
    /// (Dropbear-safe & avoids remote `ARG_MAX` limits for batched ops scripts).
    pub async fn exec_with_stdin(
        &self,
        command: &str,
        stdin_bytes: Option<&[u8]>,
    ) -> Result<(String, String, Option<u32>)> {
        let mut channel = {
            let handle = self.handle.lock().await;
            handle
                .channel_open_session()
                .await
                .map_err(|e| BtError::Ssh(format!("channel_open_session failed: {e}")))?
        };
        channel
            .exec(true, command)
            .await
            .map_err(|e| BtError::Ssh(format!("exec failed: {e}")))?;

        if let Some(input) = stdin_bytes {
            if !input.is_empty() {
                let _ = channel.data(input).await;
            }
            let _ = channel.eof().await;
        }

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
        let mut channel = {
            let handle = self.handle.lock().await;
            handle
                .channel_open_session()
                .await
                .map_err(|e| BtError::Ssh(format!("open shell channel failed: {e}")))?
        };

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
        let channel = {
            let handle = self.handle.lock().await;
            handle
                .channel_open_session()
                .await
                .map_err(|e| BtError::Sftp(format!("open sftp channel failed: {e}")))?
        };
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
        let handle = self.handle.lock().await;
        let _ = handle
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

    /// Updates remote file modification & access time (Unix epoch seconds).
    pub async fn set_mtime(&self, remote_path: &str, mtime_secs: u32) -> Result<()> {
        let mut attrs = FileAttributes::empty();
        attrs.mtime = Some(mtime_secs);
        attrs.atime = Some(mtime_secs);
        self.session
            .set_metadata(remote_path, attrs)
            .await
            .map_err(|e| BtError::Sftp(format!("set_mtime {remote_path} failed: {e}")))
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
