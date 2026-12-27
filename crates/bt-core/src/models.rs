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

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

/// Server expiration status evaluated against the local calendar date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpireState {
    Unset,
    /// Expired `days` calendar days ago (`days >= 1`).
    Expired(i64),
    /// Expires today (`0`) or within the next 30 days (`1..=30`).
    Soon(i64),
    /// Expires in more than 30 days.
    Normal(i64),
}

/// Parses an optional expiration date string (`""`, `"YYYY-MM-DD"`, `"YYYY/MM/DD"`,
/// or `"YYYY-MM-DD HH:MM"`) into a Unix timestamp (seconds).
/// Date-only inputs resolve to local `23:59:59` so a host expiring today stays valid all day.
pub fn parse_expire_date(raw: &str) -> std::result::Result<i64, String> {
    use chrono::{Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};

    let s = raw.trim();
    if s.is_empty() {
        return Ok(0);
    }
    let normalized = s.replace('/', "-");
    let naive_dt = if let Ok(dt) = NaiveDateTime::parse_from_str(&normalized, "%Y-%m-%d %H:%M:%S") {
        dt
    } else if let Ok(dt) = NaiveDateTime::parse_from_str(&normalized, "%Y-%m-%d %H:%M") {
        dt
    } else if let Ok(d) = NaiveDate::parse_from_str(&normalized, "%Y-%m-%d") {
        let eod = NaiveTime::from_hms_opt(23, 59, 59).unwrap();
        d.and_time(eod)
    } else {
        return Err("到期日期格式不正确，请使用 YYYY-MM-DD（例：2027-06-30）".into());
    };

    let local_dt = Local
        .from_local_datetime(&naive_dt)
        .earliest()
        .or_else(|| Local.from_local_datetime(&naive_dt).latest())
        .ok_or_else(|| "无法解析该日期对应的本地时间".to_string())?;
    Ok(local_dt.timestamp())
}

/// Formats a Unix timestamp (seconds) as local `YYYY-MM-DD`, returning `""` for `<= 0`.
pub fn format_expire_date(end_time: i64) -> String {
    use chrono::{Local, TimeZone};

    if end_time <= 0 {
        return String::new();
    }
    Local
        .timestamp_opt(end_time, 0)
        .single()
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

/// Classifies `end_time` relative to `now_ts` using local calendar days.
pub fn evaluate_expire_state(end_time: i64, now_ts: i64) -> ExpireState {
    use chrono::{Local, TimeZone};

    if end_time <= 0 {
        return ExpireState::Unset;
    }
    let Some(end_dt) = Local.timestamp_opt(end_time, 0).single() else {
        return ExpireState::Unset;
    };
    let Some(now_dt) = Local.timestamp_opt(now_ts, 0).single() else {
        return ExpireState::Unset;
    };
    let diff_days = (end_dt.date_naive() - now_dt.date_naive()).num_days();
    if diff_days < 0 {
        ExpireState::Expired(-diff_days)
    } else if diff_days <= 30 {
        ExpireState::Soon(diff_days)
    } else {
        ExpireState::Normal(diff_days)
    }
}

/// Human-readable short badge text for an expiration state.
pub fn expire_short_label(state: ExpireState, end_time: i64) -> Option<String> {
    match state {
        ExpireState::Unset => None,
        ExpireState::Expired(d) => Some(format!("已过期 {d}天")),
        ExpireState::Soon(0) => Some("今日到期".into()),
        ExpireState::Soon(d) => Some(format!("剩 {d}天")),
        ExpireState::Normal(_) => {
            let ds = format_expire_date(end_time);
            if ds.is_empty() { None } else { Some(ds) }
        }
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
    #[serde(default, deserialize_with = "de_null_i64", skip_serializing_if = "is_zero_i64")]
    pub end_time: i64,
    #[serde(default, deserialize_with = "de_null_string", skip_serializing_if = "String::is_empty")]
    pub renew_price: String,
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
            end_time: 0,
            renew_price: String::new(),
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
    #[serde(default, deserialize_with = "de_null_i64", skip_serializing_if = "is_zero_i64")]
    pub end_time: i64,
    #[serde(default, deserialize_with = "de_null_string", skip_serializing_if = "String::is_empty")]
    pub renew_price: String,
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
            end_time: 0,
            renew_price: String::new(),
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
    ///
    /// Special characters in username/password are percent-encoded so `reqwest::Proxy`
    /// never fails to parse credentials containing `@`, `:`, `/`, `#`, `?`, or `%`.
    pub fn to_url_string(&self) -> String {
        let scheme = self.proxy_type.scheme();
        let host = if self.proxy_ip.contains(':') && !self.proxy_ip.starts_with('[') {
            format!("[{}]", self.proxy_ip)
        } else {
            self.proxy_ip.clone()
        };
        if !self.proxy_username.is_empty() || !self.proxy_password.is_empty() {
            format!(
                "{scheme}://{}:{}@{host}:{}",
                percent_encode_userinfo(&self.proxy_username),
                percent_encode_userinfo(&self.proxy_password),
                self.proxy_port
            )
        } else {
            format!("{scheme}://{host}:{}", self.proxy_port)
        }
    }
}

fn percent_encode_userinfo(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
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

fn default_app_theme_dark() -> String {
    "default".into()
}

fn default_app_theme_light() -> String {
    "code-light".into()
}

fn default_ui_font_size() -> f32 {
    13.0
}

fn default_border_radius() -> f32 {
    6.0
}

fn default_font_weight() -> u16 {
    400
}

fn default_term_line_height() -> f32 {
    1.38
}

fn default_term_pad_x() -> f32 {
    10.0
}

fn default_term_pad_y() -> f32 {
    8.0
}

fn default_scrollback() -> usize {
    10_000
}

/// Cursor rendering shape for OxideTerm GPU terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TerminalCursorStyle {
    #[default]
    Block,
    Underline,
    Beam,
}

impl TerminalCursorStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::Block => "方块 (Block)",
            Self::Underline => "下划线 (Underline)",
            Self::Beam => "竖线 (Beam)",
        }
    }
}

/// Visual BEL behavior when remote programs emit `\x07`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TerminalBellStyle {
    #[default]
    Visual,
    TabHighlight,
    None,
}

impl TerminalBellStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::Visual => "屏幕闪烁提示",
            Self::TabHighlight => "标签高亮提醒",
            Self::None => "静默",
        }
    }
}

/// Right-click behavior inside the terminal canvas (Shift+RightClick always opens context menu).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TerminalRightClickAction {
    #[default]
    ContextMenu,
    SmartCopyOrPaste,
    AlwaysPaste,
}

impl TerminalRightClickAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::ContextMenu => "打开右键菜单",
            Self::SmartCopyOrPaste => "有选区复制 / 无选区粘贴",
            Self::AlwaysPaste => "始终粘贴",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TerminalBackspaceSeq {
    #[default]
    Del7f,
    CtrlH08,
}

impl TerminalBackspaceSeq {
    pub fn label(self) -> &'static str {
        match self {
            Self::Del7f => "DEL (0x7F)",
            Self::CtrlH08 => "Ctrl+H (0x08)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TerminalDeleteSeq {
    #[default]
    Csi3Tilde,
    Del7f,
}

impl TerminalDeleteSeq {
    pub fn label(self) -> &'static str {
        match self {
            Self::Csi3Tilde => "CSI 3~ (标准)",
            Self::Del7f => "DEL (0x7F)",
        }
    }
}

/// OxideTerm semantic output highlight rule (applied live on rendered terminal rows).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalHighlightRule {
    pub id: String,
    pub label: String,
    pub pattern: String,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Hex RGB color (`#RRGGBB`), optional foreground override.
    #[serde(default)]
    pub fg_hex: String,
    /// Hex RGB color (`#RRGGBB`), optional background tint.
    #[serde(default)]
    pub bg_hex: String,
    #[serde(default)]
    pub bold: bool,
}

pub fn default_terminal_highlight_rules() -> Vec<TerminalHighlightRule> {
    vec![
        TerminalHighlightRule {
            id: "hl-error".into(),
            label: "错误 / Fatal".into(),
            pattern: r"\b(ERROR|FATAL|PANIC|CRITICAL|Exception|Failed|FAILED)\b".into(),
            case_sensitive: false,
            enabled: true,
            fg_hex: "#f87171".into(),
            bg_hex: "#451a1a".into(),
            bold: true,
        },
        TerminalHighlightRule {
            id: "hl-warn".into(),
            label: "警告 / Warning".into(),
            pattern: r"\b(WARN|WARNING|DEPRECATED)\b".into(),
            case_sensitive: false,
            enabled: true,
            fg_hex: "#fbbf24".into(),
            bg_hex: String::new(),
            bold: true,
        },
        TerminalHighlightRule {
            id: "hl-ok".into(),
            label: "成功 / OK".into(),
            pattern: r"\b(OK|SUCCESS|PASSED|READY|ACTIVE|RUNNING)\b".into(),
            case_sensitive: true,
            enabled: true,
            fg_hex: "#4ade80".into(),
            bg_hex: String::new(),
            bold: true,
        },
        TerminalHighlightRule {
            id: "hl-ipv4".into(),
            label: "IPv4 地址".into(),
            pattern: r"\b(?:\d{1,3}\.){3}\d{1,3}(?::\d{1,5})?\b".into(),
            case_sensitive: false,
            enabled: true,
            fg_hex: "#38bdf8".into(),
            bg_hex: String::new(),
            bold: false,
        },
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TriggerMatchMode {
    #[default]
    Literal,
    Regex,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum TriggerAction {
    SendText { text: String, append_enter: bool },
    Notify { title: String, message: String },
    OpenUrl { url: String },
}

/// OxideTerm automated terminal output trigger rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalTriggerRule {
    pub id: String,
    pub name: String,
    pub pattern: String,
    #[serde(default)]
    pub mode: TriggerMatchMode,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub cooldown_ms: u64,
    pub action: TriggerAction,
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

    // --- OxideTerm Appearance Settings ---
    #[serde(default)]
    pub appearance_mode: crate::theme::AppearanceMode,
    #[serde(default = "default_app_theme_dark")]
    pub app_theme_dark: String,
    #[serde(default = "default_app_theme_light")]
    pub app_theme_light: String,
    #[serde(default = "default_app_theme_dark")]
    pub terminal_theme_dark: String,
    #[serde(default = "default_app_theme_light")]
    pub terminal_theme_light: String,
    #[serde(default)]
    pub ui_density: crate::theme::UiDensityProfile,
    #[serde(default)]
    pub ui_font_family: String,
    #[serde(default = "default_ui_font_size")]
    pub ui_font_size: f32,
    #[serde(default = "default_border_radius")]
    pub border_radius: f32,
    #[serde(default)]
    pub corner_style: crate::theme::CornerStyle,
    #[serde(default)]
    pub animation_speed: crate::theme::UiMotionProfile,
    #[serde(default = "default_true")]
    pub zen_mode_keep_tabbar: bool,
    #[serde(default)]
    pub custom_themes: Vec<crate::theme::CustomThemeDef>,

    // --- OxideTerm Terminal Settings ---
    #[serde(default)]
    pub terminal_cjk_font_family: String,
    #[serde(default = "default_font_weight")]
    pub terminal_font_weight: u16,
    #[serde(default = "default_term_line_height")]
    pub terminal_line_height: f32,
    #[serde(default)]
    pub terminal_letter_spacing: f32,
    #[serde(default = "default_term_pad_x")]
    pub terminal_padding_x: f32,
    #[serde(default = "default_term_pad_y")]
    pub terminal_padding_y: f32,
    #[serde(default)]
    pub terminal_cursor_style: TerminalCursorStyle,
    #[serde(default = "default_true")]
    pub terminal_cursor_blink: bool,
    #[serde(default = "default_scrollback")]
    pub terminal_scrollback: usize,
    #[serde(default)]
    pub terminal_bell_style: TerminalBellStyle,
    #[serde(default = "default_true")]
    pub terminal_highlight_tab_on_output: bool,
    #[serde(default)]
    pub terminal_optical_bloom: bool,
    #[serde(default)]
    pub terminal_crt_effect: bool,
    #[serde(default = "default_true")]
    pub terminal_command_marks: bool,
    #[serde(default = "default_true")]
    pub terminal_command_folding: bool,
    #[serde(default = "default_true")]
    pub terminal_paste_protection: bool,
    #[serde(default = "default_true")]
    pub terminal_smart_copy: bool,
    #[serde(default)]
    pub terminal_copy_on_select: bool,
    #[serde(default = "default_true")]
    pub terminal_middle_click_paste: bool,
    #[serde(default)]
    pub terminal_right_click_action: TerminalRightClickAction,
    #[serde(default = "default_true")]
    pub terminal_link_require_modifier: bool,
    #[serde(default)]
    pub terminal_backspace_seq: TerminalBackspaceSeq,
    #[serde(default)]
    pub terminal_delete_seq: TerminalDeleteSeq,
    #[serde(default = "default_true")]
    pub terminal_show_command_bar: bool,
    #[serde(default)]
    pub terminal_show_quick_bar: bool,
    #[serde(default)]
    pub terminal_confirm_quick_cmd: bool,
    #[serde(default = "default_true")]
    pub terminal_semantic_highlight: bool,
    #[serde(default = "default_terminal_highlight_rules")]
    pub terminal_highlight_rules: Vec<TerminalHighlightRule>,
    #[serde(default)]
    pub terminal_triggers: Vec<TerminalTriggerRule>,
    #[serde(default)]
    pub terminal_session_log_auto: bool,
    #[serde(default)]
    pub terminal_session_log_dir: String,
    #[serde(default = "default_true")]
    pub terminal_session_log_strip_ansi: bool,

    // --- OxideTerm Mini IDE Settings ---
    #[serde(default)]
    pub ide_auto_save: bool,
    #[serde(default)]
    pub ide_word_wrap: bool,
    #[serde(default)]
    pub ide_font_family: String,
    #[serde(default)]
    pub ide_font_size: Option<f32>,
    #[serde(default)]
    pub ide_line_height: Option<f32>,
    #[serde(default)]
    pub ide_show_hidden_files: bool,

    // --- NyaTerm P0/P1/P2 Network, Terminal, SFTP, Security & Appearance Extensions ---
    #[serde(default)]
    pub ssh_algorithm_mode: crate::ssh::SshAlgorithmMode,
    #[serde(default = "default_keepalive_secs")]
    pub ssh_keepalive_secs: u64,
    #[serde(default)]
    pub known_host_policy: crate::ssh::KnownHostPolicy,
    #[serde(default = "default_true")]
    pub sftp_follow_cwd: bool,
    #[serde(default = "default_sftp_concurrency")]
    pub sftp_concurrency: usize,
    #[serde(default = "default_true")]
    pub sftp_preserve_timestamps: bool,
    #[serde(default)]
    pub terminal_show_gutter_line_numbers: bool,
    #[serde(default)]
    pub terminal_show_gutter_timestamps: bool,
    #[serde(default = "default_true")]
    pub terminal_action_links: bool,
    #[serde(default = "default_true")]
    pub terminal_autocomplete: bool,
    #[serde(default = "default_true")]
    pub terminal_sync_output: bool,
    #[serde(default = "default_true")]
    pub terminal_large_output_guard: bool,
    #[serde(default)]
    pub idle_lock_minutes: u32,
    #[serde(default)]
    pub launch_at_login: bool,
    #[serde(default = "default_true")]
    pub confirm_close_all_tabs: bool,
    #[serde(default = "default_true")]
    pub danger_command_guard: bool,
    #[serde(default)]
    pub wallpaper_path: String,
    #[serde(default)]
    pub wallpaper_sizing: WallpaperSizing,
    #[serde(default = "default_wallpaper_opacity")]
    pub wallpaper_opacity: f32,
    #[serde(default = "default_wallpaper_content_opacity")]
    pub wallpaper_content_opacity: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum WallpaperSizing {
    #[default]
    Cover,
    Contain,
    Stretch,
    Tile,
}

impl WallpaperSizing {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cover => "铺满裁切 (Cover)",
            Self::Contain => "完整适配 (Contain)",
            Self::Stretch => "拉伸填充 (Stretch)",
            Self::Tile => "平铺 (Tile)",
        }
    }
}

fn default_keepalive_secs() -> u64 {
    25
}
fn default_sftp_concurrency() -> usize {
    3
}
fn default_wallpaper_opacity() -> f32 {
    0.25
}
fn default_wallpaper_content_opacity() -> f32 {
    0.92
}

impl AppSettings {
    pub fn active_app_theme_id(&self) -> &str {
        if self.dark_mode {
            &self.app_theme_dark
        } else {
            &self.app_theme_light
        }
    }

    pub fn active_terminal_theme_id(&self) -> &str {
        if self.dark_mode {
            &self.terminal_theme_dark
        } else {
            &self.terminal_theme_light
        }
    }

    pub fn resolve_theme_tokens(&self) -> crate::theme::OxideThemeTokens {
        crate::theme::OxideThemeTokens::resolve(
            self.active_app_theme_id(),
            self.active_terminal_theme_id(),
            &self.custom_themes,
            self.ui_density,
            self.animation_speed,
            self.border_radius,
            self.ui_font_size,
        )
    }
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
            appearance_mode: crate::theme::AppearanceMode::Dark,
            app_theme_dark: default_app_theme_dark(),
            app_theme_light: default_app_theme_light(),
            terminal_theme_dark: default_app_theme_dark(),
            terminal_theme_light: default_app_theme_light(),
            ui_density: crate::theme::UiDensityProfile::Comfortable,
            ui_font_family: String::new(),
            ui_font_size: default_ui_font_size(),
            border_radius: default_border_radius(),
            corner_style: crate::theme::CornerStyle::Circular,
            animation_speed: crate::theme::UiMotionProfile::Normal,
            zen_mode_keep_tabbar: true,
            custom_themes: Vec::new(),
            terminal_cjk_font_family: String::new(),
            terminal_font_weight: default_font_weight(),
            terminal_line_height: default_term_line_height(),
            terminal_letter_spacing: 0.0,
            terminal_padding_x: default_term_pad_x(),
            terminal_padding_y: default_term_pad_y(),
            terminal_cursor_style: TerminalCursorStyle::Block,
            terminal_cursor_blink: true,
            terminal_scrollback: default_scrollback(),
            terminal_bell_style: TerminalBellStyle::Visual,
            terminal_highlight_tab_on_output: true,
            terminal_optical_bloom: false,
            terminal_crt_effect: false,
            terminal_command_marks: true,
            terminal_command_folding: true,
            terminal_paste_protection: true,
            terminal_smart_copy: true,
            terminal_copy_on_select: false,
            terminal_middle_click_paste: true,
            terminal_right_click_action: TerminalRightClickAction::ContextMenu,
            terminal_link_require_modifier: true,
            terminal_backspace_seq: TerminalBackspaceSeq::Del7f,
            terminal_delete_seq: TerminalDeleteSeq::Csi3Tilde,
            terminal_show_command_bar: true,
            terminal_show_quick_bar: false,
            terminal_confirm_quick_cmd: false,
            terminal_semantic_highlight: true,
            terminal_highlight_rules: default_terminal_highlight_rules(),
            terminal_triggers: Vec::new(),
            terminal_session_log_auto: false,
            terminal_session_log_dir: String::new(),
            terminal_session_log_strip_ansi: true,
            ide_auto_save: false,
            ide_word_wrap: false,
            ide_font_family: String::new(),
            ide_font_size: None,
            ide_line_height: None,
            ide_show_hidden_files: false,
            ssh_algorithm_mode: crate::ssh::SshAlgorithmMode::Standard,
            ssh_keepalive_secs: default_keepalive_secs(),
            known_host_policy: crate::ssh::KnownHostPolicy::TrustOnFirstUse,
            sftp_follow_cwd: true,
            sftp_concurrency: default_sftp_concurrency(),
            sftp_preserve_timestamps: true,
            terminal_show_gutter_line_numbers: false,
            terminal_show_gutter_timestamps: false,
            terminal_action_links: true,
            terminal_autocomplete: true,
            terminal_sync_output: true,
            terminal_large_output_guard: true,
            idle_lock_minutes: 0,
            launch_at_login: false,
            confirm_close_all_tabs: true,
            danger_command_guard: true,
            wallpaper_path: String::new(),
            wallpaper_sizing: WallpaperSizing::Cover,
            wallpaper_opacity: default_wallpaper_opacity(),
            wallpaper_content_opacity: default_wallpaper_content_opacity(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_formats_and_evaluates_server_expiration() {
        assert_eq!(parse_expire_date("").unwrap(), 0);
        assert_eq!(parse_expire_date("   ").unwrap(), 0);
        assert!(parse_expire_date("not-a-date").is_err());

        let ts = parse_expire_date("2027/06/30").unwrap();
        assert_eq!(format_expire_date(ts), "2027-06-30");
        assert_eq!(format_expire_date(0), "");

        let today = parse_expire_date("2026-12-23").unwrap();
        let noon_today = parse_expire_date("2026-12-23 12:00").unwrap();
        assert_eq!(evaluate_expire_state(0, noon_today), ExpireState::Unset);
        assert_eq!(evaluate_expire_state(today, noon_today), ExpireState::Soon(0));
        assert_eq!(
            expire_short_label(ExpireState::Soon(0), today).as_deref(),
            Some("今日到期")
        );

        let expired_3 = parse_expire_date("2026-12-20").unwrap();
        assert_eq!(
            evaluate_expire_state(expired_3, noon_today),
            ExpireState::Expired(3)
        );
        assert_eq!(
            expire_short_label(ExpireState::Expired(3), expired_3).as_deref(),
            Some("已过期 3天")
        );

        let soon_10 = parse_expire_date("2027-01-02").unwrap();
        assert_eq!(
            evaluate_expire_state(soon_10, noon_today),
            ExpireState::Soon(10)
        );

        let normal = parse_expire_date("2027-06-30").unwrap();
        assert!(matches!(
            evaluate_expire_state(normal, noon_today),
            ExpireState::Normal(d) if d > 30
        ));
    }

    #[test]
    fn encodes_proxy_credentials_and_ipv6_hosts() {
        let px = ProxyInfo {
            proxy_id: 1,
            proxy_name: "p".into(),
            proxy_ip: "::1".into(),
            proxy_port: 1080,
            proxy_status: 0,
            proxy_type: ProxyType::Socks5,
            proxy_username: "user@corp".into(),
            proxy_password: "p:w/d#1%".into(),
            addtime: 0,
            update_time: 0,
        };
        assert_eq!(
            px.to_url_string(),
            "socks5h://user%40corp:p%3Aw%2Fd%231%25@[::1]:1080"
        );
    }
}
