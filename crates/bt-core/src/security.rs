//! Security, Identity, Importers & Generic Cloud Sync Suite (inspired by NyaTerm):
//! - Local Deterministic Command Risk Classifier (`assess_command_risk` for Batch / Broadcast / AI safety)
//! - RFC 4226 HOTP / RFC 6238 TOTP Authenticator (`OtpEntry`, `otpauth://` URI parser)
//! - Credential Regex Auto-Fill Rules (`CredentialAutofillRule`)
//! - In-App SSH Keypair Generator (Ed25519 / ECDSA P-256 / RSA) + Remote `authorized_keys` Deploy
//! - Multi-Client Session Importer (`~/.ssh/config`, Xshell, MobaXterm, WindTerm, FinalShell, SecureCRT, Electerm, Termius)
//! - Generic Encrypted Cloud Sync (WebDAV / S3-compatible / GitHub Gist)

use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use hmac::{Hmac, Mac};
use rand::rngs::OsRng;
use regex::Regex;
use russh::keys::{Algorithm, EcdsaCurve, HashAlg, PrivateKey};
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Sha256, Sha512};
use uuid::Uuid;

use crate::crypto::{aes_cbc_decrypt_b64, aes_cbc_encrypt_b64};
use crate::db::BtDatabase;
use crate::error::{BtError, Result};
use crate::ide::shell_quote_posix;
use crate::models::{SshAuthType, SshHostInfo};
use crate::ssh::SshClient;

// -----------------------------------------------------------------------------
// 1. Deterministic Local Command Risk Classifier (Guards Batch / Broadcast / AI)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CommandRiskLevel {
    Low,
    Medium,
    High,
    Critical,
}

impl CommandRiskLevel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "低风险",
            Self::Medium => "中风险",
            Self::High => "高风险",
            Self::Critical => "极危拦截",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandRiskAssessment {
    pub level: CommandRiskLevel,
    pub reason: String,
    pub matched_rule: String,
}

/// Evaluates shell commands deterministically before execution across Batch Ops,
/// Multi-Terminal Broadcast, Command Bar, and AI Agent workflows.
pub fn assess_command_risk(command: &str) -> CommandRiskAssessment {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return CommandRiskAssessment {
            level: CommandRiskLevel::Low,
            reason: "空命令".into(),
            matched_rule: String::new(),
        };
    }

    let critical_rules: &[(&str, &str)] = &[
        (r"(?i)\brm\s+(-[a-z]*[rf][a-z]*\s+)+(/(\*|\s|$)|--no-preserve-root)", "删除根目录或系统核心目录 (rm -rf /)"),
        (r"(?i)\bmkfs(\.[a-z0-9]+)?\b", "格式化磁盘分区 (mkfs)"),
        (r"(?i)\bdd\b[^\n]*\bof=/dev/", "直接覆写块设备 (dd of=/dev/...)"),
        (r":\(\)\s*\{\s*:\s*\|\s*:\s*&\s*\}\s*;\s*:", "Fork 炸弹"),
        (r"(?i)\b(wipefs|shred)\b", "不可逆擦除磁盘数据"),
        (r"(?i)\bdrop\s+(database|schema)\b", "删库 SQL 指令 (DROP DATABASE)"),
        (r"(?i)>\s*/dev/(sd[a-z]|nvme|vd[a-z]|hd[a-z])", "重定向覆写裸盘设备"),
    ];
    for &(pat, msg) in critical_rules {
        if Regex::new(pat).is_ok_and(|re| re.is_match(trimmed)) {
            return CommandRiskAssessment {
                level: CommandRiskLevel::Critical,
                reason: msg.into(),
                matched_rule: pat.into(),
            };
        }
    }

    let high_rules: &[(&str, &str)] = &[
        (r"(?i)\b(reboot|shutdown|poweroff|halt|init\s+[06])\b", "主机重启或关机命令"),
        (r"(?i)\brm\s+-[a-z]*r[a-z]*f|\brm\s+-[a-z]*f[a-z]*r", "强制递归删除文件 (rm -rf)"),
        (r"(?i)\bchmod\s+(-R\s+)?777\s+/", "递归放开根目录或系统目录 777 权限"),
        (r"(?i)\b(iptables|nft)\s+(-F|flush)\b", "清空防火墙规则（可能导致 SSH 断连）"),
        (r"(?i)\b(curl|wget)\b[^\n]*\|\s*(sudo\s+)?(ba|z|da)?sh\b", "从网络下载脚本并直接管道执行"),
        (r"(?i)\b(userdel|deluser|passwd)\b", "删除用户或修改账户口令"),
        (r"(?i)\bsystemctl\s+(stop|disable)\s+(sshd|ssh|networking|NetworkManager)\b", "停止 SSH 或网络核心服务"),
    ];
    for &(pat, msg) in high_rules {
        if Regex::new(pat).is_ok_and(|re| re.is_match(trimmed)) {
            return CommandRiskAssessment {
                level: CommandRiskLevel::High,
                reason: msg.into(),
                matched_rule: pat.into(),
            };
        }
    }

    let medium_rules: &[(&str, &str)] = &[
        (r"(?i)\b(kill\s+-9|killall|pkill)\b", "强制终止进程"),
        (r"(?i)\bsystemctl\s+(restart|stop|reload)\b", "变更系统服务运行状态"),
        (r"(?i)\bdocker\s+(rm|rmi|system\s+prune|stop)\b", "停止或清理容器/镜像"),
        (r"(?i)\b(apt|yum|dnf|pacman)\s+(remove|purge|erase)\b", "卸载系统软件包"),
        (r"(?i)\b(mv|rm)\b", "移动或删除文件"),
    ];
    for &(pat, msg) in medium_rules {
        if Regex::new(pat).is_ok_and(|re| re.is_match(trimmed)) {
            return CommandRiskAssessment {
                level: CommandRiskLevel::Medium,
                reason: msg.into(),
                matched_rule: pat.into(),
            };
        }
    }

    CommandRiskAssessment {
        level: CommandRiskLevel::Low,
        reason: "常规只读或低影响命令".into(),
        matched_rule: String::new(),
    }
}

// -----------------------------------------------------------------------------
// 2. Built-in RFC 4226 HOTP / RFC 6238 TOTP Authenticator (`otpauth://`)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum OtpKind {
    #[default]
    Totp,
    Hotp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum OtpAlgorithm {
    #[default]
    Sha1,
    Sha256,
    Sha512,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OtpEntry {
    pub id: String,
    pub label: String,
    pub issuer: String,
    /// Base32-encoded shared secret.
    pub secret: String,
    #[serde(default)]
    pub kind: OtpKind,
    #[serde(default)]
    pub algorithm: OtpAlgorithm,
    #[serde(default = "default_otp_digits")]
    pub digits: u32,
    #[serde(default = "default_otp_period")]
    pub period: u64,
    #[serde(default)]
    pub counter: u64,
    /// Optional bound `ssh_id` for automatic SSH keyboard-interactive OTP filling.
    #[serde(default)]
    pub bound_ssh_id: Option<i64>,
}

fn default_otp_digits() -> u32 {
    6
}
fn default_otp_period() -> u64 {
    30
}

impl OtpEntry {
    pub fn generate_now(&self) -> Result<(String, u64)> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        self.generate_at(now)
    }

    pub fn generate_at(&self, unix_secs: u64) -> Result<(String, u64)> {
        let secret_bytes = decode_base32(&self.secret)?;
        let period = self.period.max(1);
        let digits = self.digits.clamp(6, 8);
        let (counter, remaining) = match self.kind {
            OtpKind::Totp => (unix_secs / period, period - (unix_secs % period)),
            OtpKind::Hotp => (self.counter, 0),
        };
        let msg = counter.to_be_bytes();
        let hash: Vec<u8> = match self.algorithm {
            OtpAlgorithm::Sha1 => {
                let mut mac = <Hmac<Sha1>>::new_from_slice(&secret_bytes)
                    .map_err(|e| BtError::Crypto(format!("HMAC-SHA1 init failed: {e}")))?;
                mac.update(&msg);
                mac.finalize().into_bytes().to_vec()
            }
            OtpAlgorithm::Sha256 => {
                let mut mac = <Hmac<Sha256>>::new_from_slice(&secret_bytes)
                    .map_err(|e| BtError::Crypto(format!("HMAC-SHA256 init failed: {e}")))?;
                mac.update(&msg);
                mac.finalize().into_bytes().to_vec()
            }
            OtpAlgorithm::Sha512 => {
                let mut mac = <Hmac<Sha512>>::new_from_slice(&secret_bytes)
                    .map_err(|e| BtError::Crypto(format!("HMAC-SHA512 init failed: {e}")))?;
                mac.update(&msg);
                mac.finalize().into_bytes().to_vec()
            }
        };
        let offset = (hash[hash.len() - 1] & 0x0f) as usize;
        let bin = ((hash[offset] as u32 & 0x7f) << 24)
            | ((hash[offset + 1] as u32) << 16)
            | ((hash[offset + 2] as u32) << 8)
            | (hash[offset + 3] as u32);
        let modulo = 10u32.pow(digits);
        let code = format!("{:0width$}", bin % modulo, width = digits as usize);
        Ok((code, remaining))
    }
}

pub fn decode_base32(input: &str) -> Result<Vec<u8>> {
    let clean: String = input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-' && *c != '=')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if clean.is_empty() {
        return Err(BtError::InvalidArgument("OTP Secret 不能为空".into()));
    }
    let mut out = Vec::with_capacity(clean.len() * 5 / 8);
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for ch in clean.chars() {
        let val = match ch {
            'A'..='Z' => (ch as u32) - ('A' as u32),
            '2'..='7' => (ch as u32) - ('2' as u32) + 26,
            _ => {
                return Err(BtError::InvalidArgument(format!(
                    "无效 Base32 字符 '{ch}'"
                )))
            }
        };
        buf = (buf << 5) | val;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Ok(out)
}

/// Parses standard `otpauth://totp/Issuer:Account?secret=...&issuer=...&digits=6&period=30` URIs.
pub fn parse_otpauth_uri(uri: &str) -> Result<OtpEntry> {
    let u = url::Url::parse(uri.trim())
        .map_err(|e| BtError::InvalidArgument(format!("无效 otpauth URI: {e}")))?;
    if u.scheme() != "otpauth" {
        return Err(BtError::InvalidArgument("URI 必须以 otpauth:// 开头".into()));
    }
    let kind = match u.host_str().unwrap_or("totp") {
        "hotp" => OtpKind::Hotp,
        _ => OtpKind::Totp,
    };
    let raw_label = u.path().trim_start_matches('/').to_string();
    let mut secret = String::new();
    let mut issuer = String::new();
    let mut algorithm = OtpAlgorithm::Sha1;
    let mut digits = 6u32;
    let mut period = 30u64;
    let mut counter = 0u64;

    for (k, v) in u.query_pairs() {
        match k.to_ascii_lowercase().as_str() {
            "secret" => secret = v.to_string(),
            "issuer" => issuer = v.to_string(),
            "algorithm" => {
                algorithm = match v.to_ascii_uppercase().as_str() {
                    "SHA256" => OtpAlgorithm::Sha256,
                    "SHA512" => OtpAlgorithm::Sha512,
                    _ => OtpAlgorithm::Sha1,
                }
            }
            "digits" => digits = v.parse().unwrap_or(6),
            "period" => period = v.parse().unwrap_or(30),
            "counter" => counter = v.parse().unwrap_or(0),
            _ => {}
        }
    }
    if secret.is_empty() {
        return Err(BtError::InvalidArgument("otpauth URI 缺少 secret 参数".into()));
    }
    let _ = decode_base32(&secret)?;
    let (parsed_issuer, label) = match raw_label.split_once(':') {
        Some((iss, acc)) => (iss.to_string(), acc.trim().to_string()),
        None => (String::new(), raw_label),
    };
    if issuer.is_empty() {
        issuer = parsed_issuer;
    }

    Ok(OtpEntry {
        id: Uuid::new_v4().simple().to_string(),
        label: if label.is_empty() { "OTP".into() } else { label },
        issuer,
        secret,
        kind,
        algorithm,
        digits,
        period,
        counter,
        bound_ssh_id: None,
    })
}

/// Regex-based credential auto-fill rule (e.g. automatically fill sudo password or passphrase).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialAutofillRule {
    pub id: String,
    pub name: String,
    pub prompt_regex: String,
    pub secret_value: String,
    #[serde(default = "default_true_sec")]
    pub append_enter: bool,
    #[serde(default = "default_true_sec")]
    pub enabled: bool,
}

fn default_true_sec() -> bool {
    true
}

// -----------------------------------------------------------------------------
// 3. In-App SSH Keypair Generator (Ed25519 / ECDSA P-256 / RSA) + Deploy
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SshKeyKind {
    Ed25519,
    EcdsaP256,
    Rsa,
}

impl SshKeyKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ed25519 => "Ed25519 (推荐)",
            Self::EcdsaP256 => "ECDSA P-256",
            Self::Rsa => "RSA",
        }
    }
}

#[derive(Debug, Clone)]
pub struct GeneratedSshKeypair {
    pub private_openssh: String,
    pub public_openssh: String,
    pub fingerprint_sha256: String,
    pub algorithm: String,
}

pub fn generate_ssh_keypair(
    kind: SshKeyKind,
    comment: &str,
    passphrase: &str,
) -> Result<GeneratedSshKeypair> {
    let alg = match kind {
        SshKeyKind::Ed25519 => Algorithm::Ed25519,
        SshKeyKind::EcdsaP256 => Algorithm::Ecdsa {
            curve: EcdsaCurve::NistP256,
        },
        SshKeyKind::Rsa => Algorithm::Rsa { hash: None },
    };
    let mut rng = OsRng;
    let mut key = PrivateKey::random(&mut rng, alg.clone())
        .map_err(|e| BtError::Crypto(format!("生成 SSH 密钥失败: {e}")))?;
    if !comment.trim().is_empty() {
        key.set_comment(comment.trim());
    }
    let fp = key.fingerprint(HashAlg::Sha256).to_string();
    let pub_str = key
        .public_key()
        .to_openssh()
        .map_err(|e| BtError::Crypto(format!("导出公钥失败: {e}")))?;
    let final_key = if passphrase.is_empty() {
        key
    } else {
        key.encrypt(&mut rng, passphrase)
            .map_err(|e| BtError::Crypto(format!("加密私钥失败: {e}")))?
    };
    let priv_str = final_key
        .to_openssh(russh::keys::ssh_key::LineEnding::LF)
        .map_err(|e| BtError::Crypto(format!("导出私钥失败: {e}")))?
        .to_string();

    Ok(GeneratedSshKeypair {
        private_openssh: priv_str,
        public_openssh: pub_str,
        fingerprint_sha256: fp,
        algorithm: alg.to_string(),
    })
}

/// Idempotently appends `public_key` into remote `~/.ssh/authorized_keys` with strict permissions.
pub async fn deploy_public_key_to_host(ssh: &SshClient, public_key: &str) -> Result<String> {
    let clean = public_key.trim();
    if clean.is_empty() || clean.contains('\n') {
        return Err(BtError::InvalidArgument("公钥格式无效".into()));
    }
    let q = shell_quote_posix(clean);
    let script = format!(
        "mkdir -p ~/.ssh && chmod 700 ~/.ssh && touch ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys && (grep -qxF {q} ~/.ssh/authorized_keys || printf '%s\\n' {q} >> ~/.ssh/authorized_keys)"
    );
    let (_, err, code) = ssh.exec(&script).await?;
    if code.unwrap_or(0) != 0 {
        return Err(BtError::Ssh(format!("部署公钥失败: {}", err.trim())));
    }
    Ok("公钥已安全写入远端 ~/.ssh/authorized_keys".into())
}

// -----------------------------------------------------------------------------
// 4. Multi-Client Session Importer
//    (~/.ssh/config, Xshell, MobaXterm, WindTerm, FinalShell, SecureCRT, Electerm, Termius)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalImportFormat {
    Auto,
    OpenSshConfig,
    Xshell,
    MobaXterm,
    WindTerm,
    FinalShell,
    SecureCrt,
    ElectermOrTermius,
}

#[derive(Debug, Clone)]
pub struct ExternalImportReport {
    pub detected_format: &'static str,
    pub hosts: Vec<SshHostInfo>,
    pub skipped: usize,
}

pub fn import_sessions_from_path(path: &Path) -> Result<ExternalImportReport> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let content = std::fs::read_to_string(path)?;
    import_sessions_from_str(&content, &ext)
}

pub fn import_sessions_from_str(content: &str, ext_hint: &str) -> Result<ExternalImportReport> {
    let ext = ext_hint.to_ascii_lowercase();
    if ext == "mxtsessions" || content.contains("[Bookmarks") {
        return Ok(parse_mobaxterm_sessions(content));
    }
    if ext == "xsh" || content.contains("[CONNECTION]") {
        return Ok(parse_xshell_xsh(content));
    }
    if ext == "xml" || content.trim_start().starts_with("<?xml") || content.contains("<VanDyke") {
        return Ok(parse_securecrt_xml(content));
    }
    if ext == "sessions" || ext == "json" || content.trim_start().starts_with(['{', '[']) {
        return parse_json_sessions(content);
    }
    // Default fallback: OpenSSH `~/.ssh/config`
    Ok(parse_openssh_config(content))
}

/// Parses standard `~/.ssh/config` (`Host`, `HostName`, `Port`, `User`, `IdentityFile`).
pub fn parse_openssh_config(content: &str) -> ExternalImportReport {
    let mut hosts = Vec::new();
    let mut cur_alias: Option<String> = None;
    let mut cur_host = String::new();
    let mut cur_port = 22u16;
    let mut cur_user = "root".to_string();
    let mut cur_key_path = String::new();

    let flush = |hosts: &mut Vec<SshHostInfo>,
                 alias: &mut Option<String>,
                 host: &mut String,
                 port: &mut u16,
                 user: &mut String,
                 key_path: &mut String| {
        if let Some(name) = alias.take() {
            let h = if host.is_empty() { name.clone() } else { host.clone() };
            if !name.contains('*') && !name.contains('?') && !h.is_empty() {
                let mut info = SshHostInfo {
                    title: name,
                    host: h,
                    port: *port,
                    username: user.clone(),
                    os_type: "Linux".into(),
                    os_name: "Linux".into(),
                    ..Default::default()
                };
                if !key_path.is_empty() {
                    let expanded = expand_tilde(key_path);
                    if let Ok(pem) = std::fs::read_to_string(&expanded) {
                        info.auth_type = SshAuthType::PrivateKey;
                        info.private_key = pem;
                    }
                }
                hosts.push(info);
            }
        }
        host.clear();
        *port = 22;
        *user = "root".into();
        key_path.clear();
    };

    for raw_line in content.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.splitn(2, |c: char| c.is_whitespace() || c == '=');
        let key = parts.next().unwrap_or("").trim().to_ascii_lowercase();
        let val = parts.next().unwrap_or("").trim().trim_matches('"');
        match key.as_str() {
            "host" => {
                flush(&mut hosts, &mut cur_alias, &mut cur_host, &mut cur_port, &mut cur_user, &mut cur_key_path);
                if let Some(first) = val.split_whitespace().next() {
                    cur_alias = Some(first.to_string());
                }
            }
            "hostname" => cur_host = val.to_string(),
            "port" => cur_port = val.parse().unwrap_or(22),
            "user" => cur_user = val.to_string(),
            "identityfile" => cur_key_path = val.to_string(),
            _ => {}
        }
    }
    flush(&mut hosts, &mut cur_alias, &mut cur_host, &mut cur_port, &mut cur_user, &mut cur_key_path);

    ExternalImportReport {
        detected_format: "OpenSSH Config (~/.ssh/config)",
        hosts,
        skipped: 0,
    }
}

fn expand_tilde(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
            return Path::new(&home).join(rest).to_string_lossy().into_owned();
        }
    }
    path.to_string()
}

/// Parses MobaXterm `.mxtsessions` INI files (`Name=#109#0%host%port%user%...`).
pub fn parse_mobaxterm_sessions(content: &str) -> ExternalImportReport {
    let mut hosts = Vec::new();
    let mut skipped = 0usize;
    for line in content.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('[') || t.starts_with("SubRep=") || t.starts_with("ImgNum=") {
            continue;
        }
        let Some((name, val)) = t.split_once('=') else { continue };
        // Format: #109#0%host%port%user%... (type 0 = SSH, type 4 = RDP)
        let Some(body) = val.split('#').nth(2) else {
            skipped += 1;
            continue;
        };
        let fields: Vec<&str> = body.split('%').collect();
        if fields.len() >= 4 && (fields[0] == "0" || fields[0] == "4") {
            let is_rdp = fields[0] == "4";
            let host = fields[1].trim();
            if host.is_empty() {
                skipped += 1;
                continue;
            }
            let port = fields[2]
                .trim()
                .parse::<u16>()
                .unwrap_or(if is_rdp { 3389 } else { 22 });
            let user = fields[3].trim();
            hosts.push(SshHostInfo {
                title: name.trim().to_string(),
                host: host.to_string(),
                port,
                username: if user.is_empty() { "root".into() } else { user.to_string() },
                os_type: if is_rdp { "Windows".into() } else { "Linux".into() },
                os_name: if is_rdp { "Windows".into() } else { "Linux".into() },
                ..Default::default()
            });
        } else {
            skipped += 1;
        }
    }
    ExternalImportReport {
        detected_format: "MobaXterm (.mxtsessions)",
        hosts,
        skipped,
    }
}

/// Parses Xshell `.xsh` INI session files.
pub fn parse_xshell_xsh(content: &str) -> ExternalImportReport {
    let mut host = String::new();
    let mut port = 22u16;
    let mut user = "root".to_string();
    let mut desc = String::new();
    for line in content.lines() {
        if let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "Host" => host = v.trim().to_string(),
                "Port" => port = v.trim().parse().unwrap_or(22),
                "UserName" => user = v.trim().to_string(),
                "Description" => desc = v.trim().to_string(),
                _ => {}
            }
        }
    }
    let mut hosts = Vec::new();
    if !host.is_empty() {
        hosts.push(SshHostInfo {
            title: if desc.is_empty() { host.clone() } else { desc },
            host,
            port,
            username: if user.is_empty() { "root".into() } else { user },
            os_type: "Linux".into(),
            os_name: "Linux".into(),
            ..Default::default()
        });
    }
    ExternalImportReport {
        detected_format: "Xshell (.xsh)",
        hosts,
        skipped: 0,
    }
}

/// Parses SecureCRT XML exports using `quick-xml`.
pub fn parse_securecrt_xml(content: &str) -> ExternalImportReport {
    use quick_xml::Reader;
    use quick_xml::events::Event;

    let mut reader = Reader::from_str(content);
    reader.config_mut().trim_text(true);
    let mut hosts = Vec::new();
    let mut cur_name = String::new();
    let mut cur_host = String::new();
    let mut cur_user = String::new();
    let mut cur_port = 22u16;
    let mut cur_tag_key = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                let mut attr_name = String::new();
                for a in e.attributes().flatten() {
                    if a.key.as_ref() == b"name" {
                        attr_name = String::from_utf8_lossy(a.value.as_ref()).into_owned();
                    }
                }
                if tag == "key" && !attr_name.is_empty() && attr_name != "Sessions" {
                    cur_name = attr_name;
                    cur_host.clear();
                    cur_user.clear();
                    cur_port = 22;
                } else if tag == "string" || tag == "dword" {
                    cur_tag_key = attr_name;
                }
            }
            Ok(Event::Text(t)) => {
                let val = String::from_utf8_lossy(t.as_ref()).into_owned();
                match cur_tag_key.as_str() {
                    "Hostname" => cur_host = val,
                    "Username" => cur_user = val,
                    "[SSH2] Port" | "Port" => cur_port = val.parse().unwrap_or(22),
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if tag == "key" && !cur_host.is_empty() {
                    hosts.push(SshHostInfo {
                        title: if cur_name.is_empty() { cur_host.clone() } else { cur_name.clone() },
                        host: cur_host.clone(),
                        port: cur_port,
                        username: if cur_user.is_empty() { "root".into() } else { cur_user.clone() },
                        os_type: "Linux".into(),
                        os_name: "Linux".into(),
                        ..Default::default()
                    });
                    cur_host.clear();
                }
                cur_tag_key.clear();
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }

    ExternalImportReport {
        detected_format: "SecureCRT (.xml)",
        hosts,
        skipped: 0,
    }
}

/// Parses WindTerm (`.sessions`), FinalShell (`.json`), Electerm, Termius & generic JSON session arrays.
pub fn parse_json_sessions(content: &str) -> Result<ExternalImportReport> {
    let val: serde_json::Value = serde_json::from_str(content)
        .map_err(|e| BtError::InvalidArgument(format!("JSON 解析失败: {e}")))?;

    let mut items: Vec<&serde_json::Value> = Vec::new();
    let label = if let Some(arr) = val.as_array() {
        items.extend(arr.iter());
        "WindTerm / JSON Sessions"
    } else if let Some(arr) = val.get("bookmarks").and_then(|v| v.as_array()) {
        items.extend(arr.iter());
        "Electerm Bookmarks"
    } else if let Some(arr) = val.get("hosts").and_then(|v| v.as_array()) {
        items.extend(arr.iter());
        "Termius / Generic JSON"
    } else if val.is_object() {
        items.push(&val);
        "FinalShell / Single Session JSON"
    } else {
        "JSON"
    };

    let mut hosts = Vec::new();
    let mut skipped = 0usize;
    for obj in items {
        let host = obj
            .get("host")
            .or_else(|| obj.get("hostname"))
            .or_else(|| obj.get("address"))
            .or_else(|| obj.get("session.target"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if host.is_empty() {
            skipped += 1;
            continue;
        }
        let port = obj
            .get("port")
            .or_else(|| obj.get("session.port"))
            .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
            .unwrap_or(22) as u16;
        let user = obj
            .get("username")
            .or_else(|| obj.get("user"))
            .or_else(|| obj.get("user_name"))
            .and_then(|v| v.as_str())
            .unwrap_or("root");
        let title = obj
            .get("title")
            .or_else(|| obj.get("name"))
            .or_else(|| obj.get("label"))
            .or_else(|| obj.get("session.label"))
            .and_then(|v| v.as_str())
            .unwrap_or(host);
        let password = obj
            .get("password")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        hosts.push(SshHostInfo {
            title: title.to_string(),
            host: host.to_string(),
            port,
            username: if user.is_empty() { "root".into() } else { user.to_string() },
            password,
            os_type: "Linux".into(),
            os_name: "Linux".into(),
            ..Default::default()
        });
    }

    Ok(ExternalImportReport {
        detected_format: label,
        hosts,
        skipped,
    })
}

// -----------------------------------------------------------------------------
// 5. Generic Encrypted Cloud Sync (WebDAV / S3-Compatible / GitHub Gist)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum GenericSyncBackend {
    #[default]
    WebDav,
    S3Compatible,
    GitHubGist,
}

impl GenericSyncBackend {
    pub fn label(self) -> &'static str {
        match self {
            Self::WebDav => "WebDAV",
            Self::S3Compatible => "S3 兼容存储",
            Self::GitHubGist => "GitHub Gist",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GenericSyncConfig {
    pub backend: GenericSyncBackend,
    /// WebDAV full file URL (e.g. `https://dav.example.com/bt-native/snapshot.btsync`),
    /// S3 presigned/bucket object URL, or GitHub Gist ID.
    pub endpoint_url: String,
    pub username: String,
    /// Password (WebDAV) or Personal Access Token (GitHub Gist) or Bearer token (S3).
    pub secret_token: String,
    /// End-to-end encryption passphrase for snapshot payload.
    pub encryption_passphrase: String,
    pub last_sync_at: i64,
}

/// Builds a gzip-compressed + AES-CBC encrypted portable snapshot of panels + SSH hosts.
pub fn build_encrypted_portable_snapshot(db: &BtDatabase, passphrase: &str) -> Result<String> {
    if passphrase.len() < 4 {
        return Err(BtError::InvalidArgument("同步加密密码至少需要 4 位".into()));
    }
    let panels = db.list_panels(None, None)?;
    let ssh_hosts = db.list_ssh_hosts(None, None)?;
    let proxies = db.list_proxies()?;
    let payload = serde_json::json!({
        "format": "bt-native-snapshot-v1",
        "exportedAt": chrono::Utc::now().timestamp(),
        "panels": panels,
        "sshHosts": ssh_hosts,
        "proxies": proxies,
    });
    let json_bytes = serde_json::to_vec(&payload)?;
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(&json_bytes)?;
    let compressed = gz.finish()?;
    let key_hex = crate::crypto::md5_hex(passphrase);
    let b64 = base64::engine::general_purpose::STANDARD.encode(&compressed);
    aes_cbc_encrypt_b64(&b64, &key_hex[..16], &key_hex[16..32])
}

/// Decrypts & restores a portable snapshot into SQLite (upserting missing hosts/panels).
pub fn restore_encrypted_portable_snapshot(
    db: &BtDatabase,
    ciphertext: &str,
    passphrase: &str,
) -> Result<(usize, usize)> {
    let key_hex = crate::crypto::md5_hex(passphrase);
    let b64 = aes_cbc_decrypt_b64(ciphertext.trim(), &key_hex[..16], &key_hex[16..32])?;
    let compressed = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map_err(|e| BtError::Crypto(format!("快照解码失败: {e}")))?;
    let mut gz = GzDecoder::new(&compressed[..]);
    let mut json_bytes = Vec::new();
    gz.read_to_end(&mut json_bytes)?;
    let val: serde_json::Value = serde_json::from_slice(&json_bytes)?;

    let mut panels_added = 0usize;
    let mut ssh_added = 0usize;
    if let Some(arr) = val.get("panels").and_then(|v| v.as_array()) {
        for item in arr {
            if let Ok(mut p) = serde_json::from_value::<crate::models::PanelInfo>(item.clone()) {
                p.panel_id = 0;
                if db.upsert_panel(&p).is_ok() {
                    panels_added += 1;
                }
            }
        }
    }
    if let Some(arr) = val.get("sshHosts").and_then(|v| v.as_array()) {
        for item in arr {
            if let Ok(mut h) = serde_json::from_value::<SshHostInfo>(item.clone()) {
                h.ssh_id = 0;
                if db.upsert_ssh_host(&h).is_ok() {
                    ssh_added += 1;
                }
            }
        }
    }
    Ok((panels_added, ssh_added))
}

pub async fn push_generic_cloud_sync(cfg: &GenericSyncConfig, encrypted_blob: &str) -> Result<String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()?;
    let url = cfg.endpoint_url.trim();
    if url.is_empty() {
        return Err(BtError::InvalidArgument("请先填写云同步 Endpoint URL 或 Gist ID".into()));
    }
    match cfg.backend {
        GenericSyncBackend::WebDav | GenericSyncBackend::S3Compatible => {
            let mut req = client.put(url).body(encrypted_blob.to_string());
            if !cfg.username.is_empty() {
                req = req.basic_auth(&cfg.username, Some(&cfg.secret_token));
            } else if !cfg.secret_token.is_empty() {
                req = req.bearer_auth(&cfg.secret_token);
            }
            let resp = req.send().await?;
            if !resp.status().is_success() {
                return Err(BtError::PanelApi(format!(
                    "{} 推送失败: HTTP {}",
                    cfg.backend.label(),
                    resp.status()
                )));
            }
            Ok(format!("{} 加密快照推送成功", cfg.backend.label()))
        }
        GenericSyncBackend::GitHubGist => {
            let api_url = if url.starts_with("http") {
                url.to_string()
            } else {
                format!("https://api.github.com/gists/{url}")
            };
            let body = serde_json::json!({
                "description": "BT-Native Encrypted Sync Snapshot",
                "files": {
                    "bt-native-snapshot.enc": {
                        "content": encrypted_blob
                    }
                }
            });
            let resp = client
                .patch(&api_url)
                .header("User-Agent", "BT-Native")
                .bearer_auth(&cfg.secret_token)
                .json(&body)
                .send()
                .await?;
            if !resp.status().is_success() {
                return Err(BtError::PanelApi(format!(
                    "GitHub Gist 推送失败: HTTP {}",
                    resp.status()
                )));
            }
            Ok("GitHub Gist 加密快照推送成功".into())
        }
    }
}

pub async fn pull_generic_cloud_sync(cfg: &GenericSyncConfig) -> Result<String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()?;
    let url = cfg.endpoint_url.trim();
    if url.is_empty() {
        return Err(BtError::InvalidArgument("请先填写云同步 Endpoint URL 或 Gist ID".into()));
    }
    match cfg.backend {
        GenericSyncBackend::WebDav | GenericSyncBackend::S3Compatible => {
            let mut req = client.get(url);
            if !cfg.username.is_empty() {
                req = req.basic_auth(&cfg.username, Some(&cfg.secret_token));
            } else if !cfg.secret_token.is_empty() {
                req = req.bearer_auth(&cfg.secret_token);
            }
            let resp = req.send().await?;
            if !resp.status().is_success() {
                return Err(BtError::PanelApi(format!(
                    "{} 拉取失败: HTTP {}",
                    cfg.backend.label(),
                    resp.status()
                )));
            }
            Ok(resp.text().await?)
        }
        GenericSyncBackend::GitHubGist => {
            let api_url = if url.starts_with("http") {
                url.to_string()
            } else {
                format!("https://api.github.com/gists/{url}")
            };
            let resp = client
                .get(&api_url)
                .header("User-Agent", "BT-Native")
                .bearer_auth(&cfg.secret_token)
                .send()
                .await?;
            if !resp.status().is_success() {
                return Err(BtError::PanelApi(format!(
                    "GitHub Gist 拉取失败: HTTP {}",
                    resp.status()
                )));
            }
            let json: serde_json::Value = resp.json().await?;
            let content = json["files"]["bt-native-snapshot.enc"]["content"]
                .as_str()
                .ok_or_else(|| BtError::PanelApi("Gist 中未找到 bt-native-snapshot.enc".into()))?;
            Ok(content.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_dangerous_commands_deterministically() {
        assert_eq!(assess_command_risk("ls -la /var/log").level, CommandRiskLevel::Low);
        assert_eq!(assess_command_risk("systemctl restart nginx").level, CommandRiskLevel::Medium);
        assert_eq!(assess_command_risk("reboot").level, CommandRiskLevel::High);
        assert_eq!(assess_command_risk("rm -rf /").level, CommandRiskLevel::Critical);
        assert_eq!(assess_command_risk("mkfs.ext4 /dev/sda1").level, CommandRiskLevel::Critical);
    }

    #[test]
    fn generates_rfc6238_totp_and_parses_otpauth_uri() {
        // RFC 6238 SHA1 test vector: secret = "12345678901234567890" (Base32: GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ), t=59 => 287082 (6 digits)
        let entry = parse_otpauth_uri(
            "otpauth://totp/BT:root@prod?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=BT&digits=6&period=30",
        )
        .unwrap();
        let (code, rem) = entry.generate_at(59).unwrap();
        assert_eq!(code, "287082");
        assert_eq!(rem, 1);
    }

    #[test]
    fn generates_ed25519_ssh_keypair() {
        let kp = generate_ssh_keypair(SshKeyKind::Ed25519, "bt-native@test", "").unwrap();
        assert!(kp.public_openssh.starts_with("ssh-ed25519 "));
        assert!(kp.private_openssh.contains("BEGIN OPENSSH PRIVATE KEY"));
        assert!(kp.fingerprint_sha256.starts_with("SHA256:"));
    }

    #[test]
    fn imports_openssh_mobaxterm_and_json_sessions() {
        let ssh_cfg = "Host prod-web\n  HostName 10.0.0.10\n  Port 2222\n  User deploy\n";
        let r1 = import_sessions_from_str(ssh_cfg, "config").unwrap();
        assert_eq!(r1.hosts.len(), 1);
        assert_eq!(r1.hosts[0].port, 2222);

        let moba = "[Bookmarks]\nSubRep=\nWeb1=#109#0%192.168.1.5%22%root%%\n";
        let r2 = import_sessions_from_str(moba, "mxtsessions").unwrap();
        assert_eq!(r2.hosts.len(), 1);
        assert_eq!(r2.hosts[0].host, "192.168.1.5");

        let json = r#"[{"name":"db1","host":"10.1.1.2","port":2200,"username":"ops"}]"#;
        let r3 = import_sessions_from_str(json, "sessions").unwrap();
        assert_eq!(r3.hosts.len(), 1);
        assert_eq!(r3.hosts[0].title, "db1");
    }
}
