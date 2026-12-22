use serde::{Deserialize, Deserializer, Serialize, Serializer};

// -----------------------------------------------------------------------------
// Flexible Serde helpers for 100% compatibility with original `aaPanel/bt-client`
// SQLite rows & exported `panel_import.json` / `ssh_import.json` backups.
// -----------------------------------------------------------------------------

fn de_null_string<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    let opt = Option::<serde_json::Value>::deserialize(d)?;
    Ok(match opt {
        None | Some(serde_json::Value::Null) => String::new(),
        Some(serde_json::Value::String(s)) => s,
        Some(other) => other.to_string(),
    })
}

fn de_null_i64<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<i64, D::Error> {
    let opt = Option::<serde_json::Value>::deserialize(d)?;
    Ok(match opt {
        Some(serde_json::Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(serde_json::Value::String(s)) => s.trim().parse::<i64>().unwrap_or(0),
        Some(serde_json::Value::Bool(b)) => i64::from(b),
        _ => 0,
    })
}

fn de_null_i32<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<i32, D::Error> {
    de_null_i64(d).map(|v| v as i32)
}

fn de_ov_default<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<i32, D::Error> {
    let opt = Option::<serde_json::Value>::deserialize(d)?;
    Ok(match opt {
        Some(serde_json::Value::Number(n)) => n.as_i64().unwrap_or(-1) as i32,
        Some(serde_json::Value::String(s)) => s.trim().parse::<i32>().unwrap_or(-1),
        _ => -1,
    })
}

fn de_port_u16<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<u16, D::Error> {
    let opt = Option::<serde_json::Value>::deserialize(d)?;
    let v = match opt {
        Some(serde_json::Value::Number(n)) => n.as_i64().unwrap_or(22),
        Some(serde_json::Value::String(s)) => s.trim().parse::<i64>().unwrap_or(22),
        _ => 22,
    };
    Ok(v.clamp(1, 65535) as u16)
}

fn default_port_22() -> u16 {
    22
}

fn default_ov() -> i32 {
    -1
}

fn default_os_linux() -> String {
    "Linux".into()
}

fn default_empty_json_obj() -> String {
    "{}".into()
}

/// Serializes `bool` as SQLite integer (`0` or `1`) matching `aaPanel/bt-client` `ssh_info.is_recording`,
/// and deserializes from integer, boolean, string, or null.
mod bool_as_int {
    use super::*;

    pub fn serialize<S: Serializer>(v: &bool, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_i32(if *v { 1 } else { 0 })
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<bool, D::Error> {
        let opt = Option::<serde_json::Value>::deserialize(d)?;
        Ok(match opt {
            Some(serde_json::Value::Bool(b)) => b,
            Some(serde_json::Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
            Some(serde_json::Value::String(s)) => {
                matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes")
            }
            _ => false,
        })
    }
}

/// Accepts `mstsc_options` as either a JSON string `"{}"` (SQLite/export format)
/// or an inline JSON object `{...}` (frontend list format) and always serializes as a JSON string.
fn de_mstsc_options<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    let opt = Option::<serde_json::Value>::deserialize(d)?;
    Ok(match opt {
        None | Some(serde_json::Value::Null) => "{}".into(),
        Some(serde_json::Value::String(s)) => {
            if s.trim().is_empty() {
                "{}".into()
            } else {
                s
            }
        }
        Some(obj) => obj.to_string(),
    })
}

/// Authentication mode for a BT-Panel / aaPanel entry.
/// Matches `aaPanel/bt-client` runtime (`electron/controller/panel.js` & `bindPanel.vue`):
/// - `0`: None (direct open)
/// - `1`: Account (username + password + admin_path / BasicAuth)
/// - `2`: Api (BT-Panel API Token)
/// - `3`: AppToken (BT App binding Token)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum PanelAuthType {
    #[default]
    None = 0,
    Account = 1,
    Api = 2,
    AppToken = 3,
}

impl From<i32> for PanelAuthType {
    fn from(v: i32) -> Self {
        match v {
            1 => Self::Account,
            2 => Self::Api,
            3 => Self::AppToken,
            _ => Self::None,
        }
    }
}

impl Serialize for PanelAuthType {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_i32(*self as i32)
    }
}

impl<'de> Deserialize<'de> for PanelAuthType {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let opt = Option::<serde_json::Value>::deserialize(d)?;
        Ok(match opt {
            Some(serde_json::Value::Number(n)) => Self::from(n.as_i64().unwrap_or(0) as i32),
            Some(serde_json::Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
                "1" | "account" | "password" => Self::Account,
                "2" | "api" => Self::Api,
                "3" | "apptoken" | "app_token" | "app" => Self::AppToken,
                _ => Self::None,
            },
            _ => Self::None,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PanelGroup {
    #[serde(default, deserialize_with = "de_null_i64")]
    pub group_id: i64,
    #[serde(default, deserialize_with = "de_null_string")]
    pub group_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PanelInfo {
    #[serde(default, deserialize_with = "de_null_i64")]
    pub panel_id: i64,
    #[serde(default, deserialize_with = "de_null_i64")]
    pub group_id: i64,
    #[serde(default, deserialize_with = "de_null_string")]
    pub title: String,
    #[serde(default, deserialize_with = "de_null_string")]
    pub url: String,
    #[serde(default)]
    pub auth_type: PanelAuthType,
    #[serde(default, deserialize_with = "de_null_string")]
    pub api_token: String,
    #[serde(default, deserialize_with = "de_null_string")]
    pub admin_path: String,
    #[serde(default, deserialize_with = "de_null_string")]
    pub username: String,
    #[serde(default, deserialize_with = "de_null_string")]
    pub password: String,
    #[serde(default, deserialize_with = "de_null_i64")]
    pub addtime: i64,
    #[serde(default, deserialize_with = "de_null_i32")]
    pub status: i32,
    #[serde(default = "default_ov", deserialize_with = "de_ov_default")]
    pub ov: i32,
    #[serde(default, deserialize_with = "de_null_string")]
    pub server_id: String,
    #[serde(default, deserialize_with = "de_null_i64")]
    pub proxy_id: i64,
    #[serde(default, deserialize_with = "de_null_i32")]
    pub common_use: i32,
    #[serde(default, deserialize_with = "de_null_string")]
    pub area: String,
    #[serde(default, deserialize_with = "de_null_string")]
    pub current_disk: String,
}

impl Default for PanelInfo {
    fn default() -> Self {
        Self {
            panel_id: 0,
            group_id: 0,
            title: String::new(),
            url: String::new(),
            auth_type: PanelAuthType::Api,
            api_token: String::new(),
            admin_path: String::new(),
            username: String::new(),
            password: String::new(),
            addtime: chrono::Utc::now().timestamp(),
            status: 0,
            ov: -1,
            server_id: String::new(),
            proxy_id: 0,
            common_use: 0,
            area: String::new(),
            current_disk: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DiskMountInfo {
    pub path: String,
    pub total: String,
    pub used: String,
    pub avail: String,
    pub percent: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PanelLoadSnapshot {
    pub panel_id: i64,
    pub title: String,
    pub cpu_percent: f64,
    #[serde(default)]
    pub cpu_cores: u32,
    pub mem_percent: f64,
    pub mem_used_mb: f64,
    pub mem_total_mb: f64,
    pub load_one: f64,
    pub load_five: f64,
    pub load_fifteen: f64,
    #[serde(default)]
    pub load_max: f64,
    pub net_up_kb: f64,
    pub net_down_kb: f64,
    pub disk_percent: f64,
    pub disks: Vec<DiskMountInfo>,
    #[serde(default)]
    pub panel_version: String,
    #[serde(default)]
    pub os_system: String,
    #[serde(default)]
    pub uptime: String,
    #[serde(default)]
    pub site_total: Option<u64>,
    #[serde(default)]
    pub db_total: Option<u64>,
    pub online: bool,
    pub error_msg: Option<String>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallScriptItem {
    pub name: String,
    pub description: String,
    pub command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteUser {
    pub uid: u32,
    pub gid: u32,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchScript {
    pub script_id: i64,
    pub name: String,
    pub category: String,
    pub content: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchExecRecord {
    pub record_id: i64,
    pub script_id: i64,
    pub script_name: String,
    pub ssh_id: i64,
    pub host_title: String,
    pub success: bool,
    pub exit_code: i32,
    pub output: String,
    pub duration_ms: i64,
    pub executed_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchCrontab {
    pub crontab_id: i64,
    pub name: String,
    /// Standard 5-field cron expression, e.g. `0 3 * * *` (daily at 03:00).
    pub schedule: String,
    pub command: String,
    /// Comma-separated target `ssh_id` list, e.g. `"1,2,3"`.
    pub target_ssh_ids: String,
    pub enabled: bool,
    pub last_run_at: i64,
    pub created_at: i64,
}

impl BatchCrontab {
    pub fn parsed_host_ids(&self) -> Vec<i64> {
        self.target_ssh_ids
            .split(',')
            .filter_map(|s| s.trim().parse::<i64>().ok())
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchSoftware {
    pub soft_id: i64,
    pub name: String,
    pub category: String,
    pub version: String,
    pub description: String,
    pub check_cmd: String,
    pub install_cmd: String,
    pub uninstall_cmd: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PanelDownload {
    pub download_id: i64,
    pub url: String,
    pub filename: String,
    pub file_size: i64,
    pub save_path: String,
    pub start_time: i64,
    pub end_time: i64,
    pub update_time: i64,
    pub time_consuming: i64,
    pub progress: i32,
    pub received_size: i64,
    pub speed: String,
    /// 0=paused, 1=downloading, 2=completed, -1=failed, -2=cancelled
    pub status: i32,
    pub error_msg: String,
}

/// Authentication mode for SSH hosts (matches `aaPanel/bt-client` `ssh_info.auth_type`: `0=Password`, `1=PrivateKey`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum SshAuthType {
    #[default]
    Password = 0,
    PrivateKey = 1,
}

impl From<i32> for SshAuthType {
    fn from(v: i32) -> Self {
        match v {
            1 => Self::PrivateKey,
            _ => Self::Password,
        }
    }
}

impl Serialize for SshAuthType {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_i32(*self as i32)
    }
}

impl<'de> Deserialize<'de> for SshAuthType {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let opt = Option::<serde_json::Value>::deserialize(d)?;
        Ok(match opt {
            Some(serde_json::Value::Number(n)) => Self::from(n.as_i64().unwrap_or(0) as i32),
            Some(serde_json::Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
                "1" | "privatekey" | "private_key" | "key" => Self::PrivateKey,
                _ => Self::Password,
            },
            _ => Self::Password,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SshGroup {
    #[serde(default, deserialize_with = "de_null_i64")]
    pub group_id: i64,
    #[serde(default, deserialize_with = "de_null_string")]
    pub group_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SshHostInfo {
    #[serde(default, deserialize_with = "de_null_i64")]
    pub ssh_id: i64,
    #[serde(default, deserialize_with = "de_null_i64")]
    pub group_id: i64,
    #[serde(default, deserialize_with = "de_null_string")]
    pub title: String,
    #[serde(default, deserialize_with = "de_null_string")]
    pub host: String,
    #[serde(default = "default_port_22", deserialize_with = "de_port_u16")]
    pub port: u16,
    #[serde(default)]
    pub auth_type: SshAuthType,
    #[serde(default, deserialize_with = "de_null_string")]
    pub username: String,
    #[serde(default, deserialize_with = "de_null_string")]
    pub password: String,
    #[serde(default, deserialize_with = "de_null_string")]
    pub private_key: String,
    #[serde(default, deserialize_with = "de_null_string")]
    pub key_passphrase: String,
    #[serde(default, deserialize_with = "de_null_i64")]
    pub addtime: i64,
    #[serde(default, deserialize_with = "de_null_i32")]
    pub status: i32,
    #[serde(default, deserialize_with = "de_null_i64")]
    pub proxy_id: i64,
    #[serde(default, deserialize_with = "de_null_i32")]
    pub common_use: i32,
    #[serde(default, with = "bool_as_int")]
    pub is_recording: bool,
    #[serde(default = "default_os_linux", deserialize_with = "de_null_string")]
    pub os_type: String,
    #[serde(default = "default_os_linux", deserialize_with = "de_null_string")]
    pub os_name: String,
    #[serde(default = "default_empty_json_obj", deserialize_with = "de_mstsc_options")]
    pub mstsc_options: String,
    #[serde(default, deserialize_with = "de_null_string")]
    pub area: String,
    #[serde(default, deserialize_with = "de_null_i32")]
    pub sort: i32,
}

impl Default for SshHostInfo {
    fn default() -> Self {
        Self {
            ssh_id: 0,
            group_id: 0,
            title: String::new(),
            host: String::new(),
            port: 22,
            auth_type: SshAuthType::Password,
            username: "root".into(),
            password: String::new(),
            private_key: String::new(),
            key_passphrase: String::new(),
            addtime: chrono::Utc::now().timestamp(),
            status: 0,
            proxy_id: 0,
            common_use: 0,
            is_recording: false,
            os_type: "Linux".into(),
            os_name: "Linux".into(),
            mstsc_options: "{}".into(),
            area: String::new(),
            sort: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum ProxyType {
    #[default]
    Http = 0,
    Https = 1,
    Socks5 = 2,
}

impl From<i32> for ProxyType {
    fn from(v: i32) -> Self {
        match v {
            1 => Self::Https,
            2 => Self::Socks5,
            _ => Self::Http,
        }
    }
}

impl Serialize for ProxyType {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_i32(*self as i32)
    }
}

impl<'de> Deserialize<'de> for ProxyType {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let opt = Option::<serde_json::Value>::deserialize(d)?;
        Ok(match opt {
            Some(serde_json::Value::Number(n)) => Self::from(n.as_i64().unwrap_or(0) as i32),
            Some(serde_json::Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
                "1" | "https" => Self::Https,
                "2" | "socks5" | "socks5h" => Self::Socks5,
                _ => Self::Http,
            },
            _ => Self::Http,
        })
    }
}

impl ProxyType {
    pub fn scheme(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
            Self::Socks5 => "socks5h",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyInfo {
    #[serde(default, deserialize_with = "de_null_i64")]
    pub proxy_id: i64,
    #[serde(default, deserialize_with = "de_null_string")]
    pub proxy_name: String,
    #[serde(default, deserialize_with = "de_null_string")]
    pub proxy_ip: String,
    #[serde(default = "default_port_22", deserialize_with = "de_port_u16")]
    pub proxy_port: u16,
    #[serde(default, deserialize_with = "de_null_i32")]
    pub proxy_status: i32,
    #[serde(default)]
    pub proxy_type: ProxyType,
    #[serde(default, deserialize_with = "de_null_string")]
    pub proxy_username: String,
    #[serde(default, deserialize_with = "de_null_string")]
    pub proxy_password: String,
    #[serde(default, deserialize_with = "de_null_i64")]
    pub addtime: i64,
    #[serde(default, deserialize_with = "de_null_i64")]
    pub update_time: i64,
}

impl ProxyInfo {
    /// Builds a proxy URL (`http://user:pass@ip:port` or `socks5h://...`).
    pub fn to_url_string(&self) -> String {
        let scheme = self.proxy_type.scheme();
        if !self.proxy_username.is_empty() || !self.proxy_password.is_empty() {
            format!(
                "{scheme}://{}:{}@{}:{}",
                self.proxy_username, self.proxy_password, self.proxy_ip, self.proxy_port
            )
        } else {
            format!("{scheme}://{}:{}", self.proxy_ip, self.proxy_port)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommonShell {
    pub shell_id: i64,
    pub title: String,
    pub content: String,
    pub total: i64,
    pub addtime: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScreenRecording {
    pub record_id: i64,
    pub ssh_id: i64,
    pub ssh_user: String,
    pub start_time: i64,
    pub end_time: i64,
    pub filename: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteDirEntry {
    pub name: String,
    pub full_path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub permissions: u32,
    pub modified_at: i64,
}

impl RemoteDirEntry {
    pub fn mode_string(&self) -> String {
        let p = self.permissions;
        let kind = if self.is_dir {
            'd'
        } else if self.is_symlink {
            'l'
        } else {
            '-'
        };
        let bit = |mask: u32, ch: char| if (p & mask) != 0 { ch } else { '-' };
        format!(
            "{}{}{}{}{}{}{}{}{}{}",
            kind,
            bit(0o400, 'r'),
            bit(0o200, 'w'),
            bit(0o100, 'x'),
            bit(0o040, 'r'),
            bit(0o020, 'w'),
            bit(0o010, 'x'),
            bit(0o004, 'r'),
            bit(0o002, 'w'),
            bit(0o001, 'x'),
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HostTelemetry {
    pub hostname: String,
    pub os_release: String,
    pub uptime_days: u64,
    pub load_one: f64,
    pub load_five: f64,
    pub load_fifteen: f64,
    pub process_running: u32,
    pub process_total: u32,
    pub cpu_model: String,
    pub cpu_cores: u32,
    pub cpu_percent: f64,
    pub mem_total_bytes: u64,
    pub mem_used_bytes: u64,
    pub mem_percent: f64,
    pub swap_total_bytes: u64,
    pub swap_used_bytes: u64,
    pub net_rx_bytes: u64,
    pub net_tx_bytes: u64,
    pub net_rx_per_sec: u64,
    pub net_tx_per_sec: u64,
    pub disk_read_per_sec: u64,
    pub disk_write_per_sec: u64,
    pub disk_iops: u64,
    pub sampled_at: i64,
}

fn default_true() -> bool {
    true
}

fn default_lang_zh() -> String {
    "zh".into()
}

fn default_font_family() -> String {
    "Cascadia Mono".into()
}

fn default_font_size() -> f32 {
    14.0
}

fn default_poll_secs() -> u64 {
    10
}

fn default_recordings_dir() -> String {
    "recordings".into()
}

fn default_update_feed() -> String {
    "https://api.github.com/repos/HebeDich/bt-native/releases/latest".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default = "default_true")]
    pub dark_mode: bool,
    #[serde(default = "default_font_family")]
    pub terminal_font_family: String,
    #[serde(default = "default_font_size")]
    pub terminal_font_size: f32,
    #[serde(default)]
    pub hide_ip_by_default: bool,
    #[serde(default)]
    pub prefer_external_browser_for_panel: bool,
    #[serde(default = "default_true")]
    pub auto_poll_panels: bool,
    #[serde(default = "default_poll_secs")]
    pub panel_poll_interval_secs: u64,
    #[serde(default = "default_true")]
    pub socks5_relay_enabled: bool,
    #[serde(default = "default_recordings_dir")]
    pub recordings_dir: String,
    #[serde(default = "default_lang_zh")]
    pub language: String,
    #[serde(default = "default_true")]
    pub tray_enabled: bool,
    #[serde(default = "default_update_feed")]
    pub update_feed_url: String,
    #[serde(default)]
    pub rdp_custom_command: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            dark_mode: true,
            terminal_font_family: default_font_family(),
            terminal_font_size: default_font_size(),
            hide_ip_by_default: false,
            prefer_external_browser_for_panel: false,
            auto_poll_panels: true,
            panel_poll_interval_secs: default_poll_secs(),
            socks5_relay_enabled: true,
            recordings_dir: default_recordings_dir(),
            language: default_lang_zh(),
            tray_enabled: true,
            update_feed_url: default_update_feed(),
            rdp_custom_command: String::new(),
        }
    }
}
