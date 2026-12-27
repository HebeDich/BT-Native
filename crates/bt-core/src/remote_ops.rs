//! Remote Linux/Unix Host Operations Suite inspired by NyaTerm's `nyaterm-remote-ops`:
//! - Rolling Telemetry History (`TelemetryHistory`) for CPU / RAM / Net trend charts
//! - OS / NAS Distro Detection (Ubuntu, Debian, CentOS, Rocky, Alpine, Proxmox, Synology, TrueNAS, Unraid, CasaOS...)
//! - Process Manager (`list_remote_processes`, `signal_remote_process`, `renice_remote_process`)
//! - Listening Ports Inspector (`list_remote_ports` via batched `ss`/`netstat` with exposure classification)
//! - System Services Manager (`list_remote_services`, `control_remote_service` for systemd/OpenRC/SysV)
//! - Docker / Podman & Compose Manager (`fetch_docker_overview`, container lifecycle, tail logs)
//! - NVIDIA GPU & Ascend NPU Accelerator Monitor (`fetch_gpu_overview`)

use std::collections::{HashMap, VecDeque};

use serde::{Deserialize, Serialize};

use crate::error::{BtError, Result};
use crate::ide::shell_quote_posix;
use crate::models::HostTelemetry;
use crate::ssh::SshClient;

// -----------------------------------------------------------------------------
// Telemetry History & OS / NAS Identity
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TelemetryPoint {
    pub timestamp: i64,
    pub cpu_percent: f32,
    pub mem_percent: f32,
    pub net_rx_bps: u64,
    pub net_tx_bps: u64,
    pub load_one: f32,
}

#[derive(Debug, Clone, Default)]
pub struct TelemetryHistory {
    pub points: VecDeque<TelemetryPoint>,
    pub max_points: usize,
}

impl TelemetryHistory {
    pub fn new(max_points: usize) -> Self {
        Self {
            points: VecDeque::with_capacity(max_points),
            max_points: max_points.max(16),
        }
    }

    pub fn push_from(&mut self, t: &HostTelemetry) {
        if self.max_points == 0 {
            self.max_points = 60;
        }
        if self.points.len() >= self.max_points {
            self.points.pop_front();
        }
        self.points.push_back(TelemetryPoint {
            timestamp: chrono::Utc::now().timestamp(),
            cpu_percent: t.cpu_percent as f32,
            mem_percent: t.mem_percent as f32,
            net_rx_bps: t.net_rx_per_sec,
            net_tx_bps: t.net_tx_per_sec,
            load_one: t.load_one as f32,
        });
    }
}

/// Identifies popular Linux distros & NAS / Hypervisor appliances from `/etc/os-release` & banners.
pub fn detect_os_badge(os_name: &str) -> &'static str {
    let low = os_name.to_ascii_lowercase();
    if low.contains("proxmox") || low.contains("pve") {
        "Proxmox VE"
    } else if low.contains("synology") || low.contains("dsm") {
        "Synology DSM"
    } else if low.contains("truenas") {
        "TrueNAS"
    } else if low.contains("unraid") {
        "Unraid"
    } else if low.contains("casaos") || low.contains("zimaos") {
        "CasaOS/ZimaOS"
    } else if low.contains("openmediavault") {
        "OpenMediaVault"
    } else if low.contains("qnap") || low.contains("qts") {
        "QNAP QTS"
    } else if low.contains("openwrt") {
        "OpenWrt"
    } else if low.contains("ubuntu") {
        "Ubuntu"
    } else if low.contains("debian") {
        "Debian"
    } else if low.contains("rocky") {
        "Rocky Linux"
    } else if low.contains("alma") {
        "AlmaLinux"
    } else if low.contains("centos") {
        "CentOS"
    } else if low.contains("alpine") {
        "Alpine"
    } else if low.contains("arch") {
        "Arch Linux"
    } else if low.contains("fedora") {
        "Fedora"
    } else {
        "Linux"
    }
}

// -----------------------------------------------------------------------------
// Remote Process Manager
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteProcess {
    pub pid: u32,
    pub ppid: u32,
    pub user: String,
    pub cpu_percent: f32,
    pub mem_percent: f32,
    pub rss_kb: u64,
    pub nice: i32,
    pub state: String,
    pub command: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessSignal {
    Term,
    Kill,
    Hup,
    Stop,
    Cont,
}

impl ProcessSignal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Term => "TERM",
            Self::Kill => "KILL",
            Self::Hup => "HUP",
            Self::Stop => "STOP",
            Self::Cont => "CONT",
        }
    }
}

const PROCESS_SCRIPT: &str = r#"
ps -eo pid=,ppid=,user=,pcpu=,pmem=,rss=,ni=,stat=,args= --sort=-pcpu 2>/dev/null | head -n 200 || ps -eo pid,ppid,user,pcpu,pmem,rss,ni,stat,args 2>/dev/null | tail -n +2 | head -n 200
"#;

pub async fn list_remote_processes(ssh: &SshClient) -> Result<Vec<RemoteProcess>> {
    let (out, _, _) = ssh
        .exec_with_stdin("sh -s", Some(PROCESS_SCRIPT.as_bytes()))
        .await?;
    Ok(parse_ps_output(&out))
}

pub fn parse_ps_output(output: &str) -> Vec<RemoteProcess> {
    let mut rows = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.splitn(9, char::is_whitespace);
        let Some(pid_s) = parts.next() else { continue };
        let Ok(pid) = pid_s.parse::<u32>() else { continue };
        // Re-split cleanly skipping multi-spaces
        let mut cols = Vec::with_capacity(9);
        let mut rest = trimmed;
        for _ in 0..8 {
            rest = rest.trim_start();
            if let Some(idx) = rest.find(char::is_whitespace) {
                cols.push(&rest[..idx]);
                rest = &rest[idx..];
            } else {
                break;
            }
        }
        let cmd = rest.trim_start();
        if cols.len() < 8 {
            continue;
        }
        rows.push(RemoteProcess {
            pid,
            ppid: cols[1].parse().unwrap_or(0),
            user: cols[2].to_string(),
            cpu_percent: cols[3].parse().unwrap_or(0.0),
            mem_percent: cols[4].parse().unwrap_or(0.0),
            rss_kb: cols[5].parse().unwrap_or(0),
            nice: cols[6].parse().unwrap_or(0),
            state: cols[7].to_string(),
            command: cmd.to_string(),
        });
    }
    rows
}

pub async fn signal_remote_process(
    ssh: &SshClient,
    pid: u32,
    signal: ProcessSignal,
) -> Result<String> {
    if pid <= 1 {
        return Err(BtError::InvalidArgument("禁止向 PID <= 1 系统初始化进程发送信号".into()));
    }
    let cmd = format!("kill -{} {} 2>&1", signal.as_str(), pid);
    let (out, err, code) = ssh.exec(&cmd).await?;
    if code.unwrap_or(0) != 0 {
        return Err(BtError::Ssh(format!(
            "发送 SIG{} 到 PID {} 失败: {}{}",
            signal.as_str(),
            pid,
            out.trim(),
            err.trim()
        )));
    }
    Ok(format!("已向 PID {pid} 发送 SIG{}", signal.as_str()))
}

pub async fn renice_remote_process(ssh: &SshClient, pid: u32, nice: i32) -> Result<String> {
    let nice = nice.clamp(-20, 19);
    let cmd = format!("renice -n {} -p {} 2>&1", nice, pid);
    let (out, err, code) = ssh.exec(&cmd).await?;
    if code.unwrap_or(0) != 0 {
        return Err(BtError::Ssh(format!("renice 失败: {}{}", out.trim(), err.trim())));
    }
    Ok(format!("已将 PID {pid} 优先级调整为 nice={nice}"))
}

// -----------------------------------------------------------------------------
// Listening Ports Inspector (`ss -tulnpe` / `netstat -tulnp`)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortProtocol {
    Tcp,
    Udp,
}

impl PortProtocol {
    pub fn label(self) -> &'static str {
        match self {
            Self::Tcp => "TCP",
            Self::Udp => "UDP",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortExposure {
    Loopback,
    AllInterfaces,
    Interface,
}

impl PortExposure {
    pub fn label(self) -> &'static str {
        match self {
            Self::Loopback => "仅本机",
            Self::AllInterfaces => "全网卡暴露",
            Self::Interface => "指定网卡",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemotePortEntry {
    pub protocol: PortProtocol,
    pub address: String,
    pub port: u16,
    pub pid: Option<u32>,
    pub process: String,
    pub exposure: PortExposure,
}

const PORTS_SCRIPT: &str = r#"
if command -v ss >/dev/null 2>&1; then
  echo "@@FORMAT ss"
  ss -tulnp 2>/dev/null || ss -tuln 2>/dev/null
elif command -v netstat >/dev/null 2>&1; then
  echo "@@FORMAT netstat"
  netstat -tulnp 2>/dev/null || netstat -tuln 2>/dev/null
else
  echo "@@FORMAT none"
fi
"#;

pub fn classify_port_exposure(addr: &str) -> PortExposure {
    let clean = addr
        .trim_matches(['[', ']'])
        .split('%')
        .next()
        .unwrap_or(addr);
    match clean {
        "*" | "0.0.0.0" | "::" | "" => PortExposure::AllInterfaces,
        "::1" | "localhost" => PortExposure::Loopback,
        a if a.starts_with("127.") => PortExposure::Loopback,
        _ => PortExposure::Interface,
    }
}

pub async fn list_remote_ports(ssh: &SshClient) -> Result<Vec<RemotePortEntry>> {
    let (out, _, _) = ssh
        .exec_with_stdin("sh -s", Some(PORTS_SCRIPT.as_bytes()))
        .await?;
    Ok(parse_ports_output(&out))
}

pub fn parse_ports_output(output: &str) -> Vec<RemotePortEntry> {
    let mut format = "";
    let mut entries = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if let Some(f) = trimmed.strip_prefix("@@FORMAT ") {
            format = f.trim();
            continue;
        }
        if trimmed.is_empty()
            || trimmed.starts_with("Netid")
            || trimmed.starts_with("Proto")
            || trimmed.starts_with("Active")
        {
            continue;
        }
        let cols: Vec<&str> = trimmed.split_whitespace().collect();
        match format {
            "ss" if cols.len() >= 5 => {
                let proto = if cols[0].starts_with("udp") {
                    PortProtocol::Udp
                } else {
                    PortProtocol::Tcp
                };
                let local = cols[4];
                if let Some((addr, port)) = split_addr_port(local) {
                    let proc_col = cols.get(6).copied().unwrap_or("");
                    let (pid, proc_name) = parse_ss_users(proc_col);
                    entries.push(RemotePortEntry {
                        protocol: proto,
                        exposure: classify_port_exposure(&addr),
                        address: addr,
                        port,
                        pid,
                        process: proc_name,
                    });
                }
            }
            "netstat" if cols.len() >= 4 => {
                let proto = if cols[0].starts_with("udp") {
                    PortProtocol::Udp
                } else {
                    PortProtocol::Tcp
                };
                let local = cols[3];
                if let Some((addr, port)) = split_addr_port(local) {
                    let pid_prog = cols.last().copied().unwrap_or("");
                    let (pid, proc_name) = match pid_prog.split_once('/') {
                        Some((p, n)) => (p.parse::<u32>().ok(), n.to_string()),
                        None => (None, String::new()),
                    };
                    entries.push(RemotePortEntry {
                        protocol: proto,
                        exposure: classify_port_exposure(&addr),
                        address: addr,
                        port,
                        pid,
                        process: proc_name,
                    });
                }
            }
            _ => {}
        }
    }
    entries.sort_by_key(|e| (e.port, e.protocol as u8));
    entries.dedup_by(|a, b| a.protocol == b.protocol && a.address == b.address && a.port == b.port);
    entries
}

fn split_addr_port(s: &str) -> Option<(String, u16)> {
    let (addr, port_s) = s.rsplit_once(':')?;
    let port = port_s.parse::<u16>().ok()?;
    Some((addr.trim_matches(['[', ']']).to_string(), port))
}

fn parse_ss_users(col: &str) -> (Option<u32>, String) {
    // users:(("nginx",pid=1234,fd=6))
    let name = col
        .split('"')
        .nth(1)
        .unwrap_or("")
        .to_string();
    let pid = col
        .split("pid=")
        .nth(1)
        .and_then(|rest| rest.split([',', ')']).next())
        .and_then(|p| p.parse::<u32>().ok());
    (pid, name)
}

// -----------------------------------------------------------------------------
// System Services Manager (systemd / OpenRC / SysV)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceBackend {
    Systemd,
    OpenRc,
    SysV,
    Unknown,
}

impl ServiceBackend {
    pub fn label(self) -> &'static str {
        match self {
            Self::Systemd => "systemd",
            Self::OpenRc => "OpenRC",
            Self::SysV => "SysV init",
            Self::Unknown => "未知",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceAction {
    Start,
    Stop,
    Restart,
    Enable,
    Disable,
}

impl ServiceAction {
    pub fn verb(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
            Self::Enable => "enable",
            Self::Disable => "disable",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "启动",
            Self::Stop => "停止",
            Self::Restart => "重启",
            Self::Enable => "开机自启",
            Self::Disable => "禁用自启",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteServiceEntry {
    pub name: String,
    pub active_state: String,
    pub sub_state: String,
    pub enabled_state: String,
    pub description: String,
}

#[derive(Debug, Clone)]
pub struct RemoteServicesSnapshot {
    pub backend: ServiceBackend,
    pub entries: Vec<RemoteServiceEntry>,
}

const SERVICES_SCRIPT: &str = r#"
if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then
  echo "@@BACKEND systemd"
  echo "@@UNITS"
  systemctl list-units --type=service --all --no-legend --no-pager --plain 2>/dev/null | head -n 300
  echo "@@FILES"
  systemctl list-unit-files --type=service --no-legend --no-pager 2>/dev/null | head -n 400
elif command -v rc-status >/dev/null 2>&1; then
  echo "@@BACKEND openrc"
  rc-status -a -C 2>/dev/null
elif command -v service >/dev/null 2>&1; then
  echo "@@BACKEND sysv"
  service --status-all 2>&1
else
  echo "@@BACKEND unknown"
fi
"#;

pub fn validate_service_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.len() > 200
        || name
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, ';' | '&' | '|' | '`' | '$'))
    {
        return Err(BtError::InvalidArgument(format!("非法服务名称: {name}")));
    }
    Ok(())
}

pub async fn list_remote_services(ssh: &SshClient) -> Result<RemoteServicesSnapshot> {
    let (out, _, _) = ssh
        .exec_with_stdin("sh -s", Some(SERVICES_SCRIPT.as_bytes()))
        .await?;
    Ok(parse_services_output(&out))
}

pub fn parse_services_output(output: &str) -> RemoteServicesSnapshot {
    let mut backend = ServiceBackend::Unknown;
    let mut section = "";
    let mut units: Vec<RemoteServiceEntry> = Vec::new();
    let mut enabled_map: HashMap<String, String> = HashMap::new();

    for line in output.lines() {
        let trimmed = line.trim();
        if let Some(b) = trimmed.strip_prefix("@@BACKEND ") {
            backend = match b.trim() {
                "systemd" => ServiceBackend::Systemd,
                "openrc" => ServiceBackend::OpenRc,
                "sysv" => ServiceBackend::SysV,
                _ => ServiceBackend::Unknown,
            };
            continue;
        }
        if trimmed == "@@UNITS" || trimmed == "@@FILES" {
            section = trimmed;
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        match backend {
            ServiceBackend::Systemd => {
                if section == "@@UNITS" {
                    let mut parts = trimmed.split_whitespace();
                    let Some(name) = parts.next() else { continue };
                    let _load = parts.next().unwrap_or("");
                    let active = parts.next().unwrap_or("");
                    let sub = parts.next().unwrap_or("");
                    let desc: String = parts.collect::<Vec<_>>().join(" ");
                    units.push(RemoteServiceEntry {
                        name: name.to_string(),
                        active_state: active.to_string(),
                        sub_state: sub.to_string(),
                        enabled_state: String::new(),
                        description: desc,
                    });
                } else if section == "@@FILES" {
                    let mut parts = trimmed.split_whitespace();
                    if let (Some(name), Some(state)) = (parts.next(), parts.next()) {
                        enabled_map.insert(name.to_string(), state.to_string());
                    }
                }
            }
            ServiceBackend::SysV => {
                // [ + ]  nginx
                if let Some(rest) = trimmed.strip_prefix('[') {
                    if let Some((flag, name)) = rest.split_once(']') {
                        let active = match flag.trim() {
                            "+" => "active",
                            "-" => "inactive",
                            _ => "unknown",
                        };
                        units.push(RemoteServiceEntry {
                            name: name.trim().to_string(),
                            active_state: active.to_string(),
                            sub_state: String::new(),
                            enabled_state: String::new(),
                            description: String::new(),
                        });
                    }
                }
            }
            ServiceBackend::OpenRc => {
                if let Some((left, right)) = trimmed.split_once('[') {
                    let name = left.trim();
                    let state = right.trim_end_matches(']').trim();
                    if !name.is_empty() {
                        units.push(RemoteServiceEntry {
                            name: name.to_string(),
                            active_state: if state == "started" { "active" } else { state }.to_string(),
                            sub_state: state.to_string(),
                            enabled_state: String::new(),
                            description: String::new(),
                        });
                    }
                }
            }
            ServiceBackend::Unknown => {}
        }
    }

    for u in &mut units {
        if let Some(en) = enabled_map.get(&u.name) {
            u.enabled_state = en.clone();
        }
    }
    units.sort_by(|a, b| {
        let rank = |s: &str| match s {
            "failed" => 0,
            "active" => 1,
            _ => 2,
        };
        rank(&a.active_state)
            .cmp(&rank(&b.active_state))
            .then_with(|| a.name.cmp(&b.name))
    });

    RemoteServicesSnapshot {
        backend,
        entries: units,
    }
}

pub async fn control_remote_service(
    ssh: &SshClient,
    backend: ServiceBackend,
    name: &str,
    action: ServiceAction,
) -> Result<String> {
    validate_service_name(name)?;
    let q = shell_quote_posix(name);
    let verb = action.verb();
    let cmd = match backend {
        ServiceBackend::Systemd => format!("systemctl {verb} {q} 2>&1"),
        ServiceBackend::OpenRc => match action {
            ServiceAction::Enable => format!("rc-update add {q} default 2>&1"),
            ServiceAction::Disable => format!("rc-update del {q} default 2>&1"),
            _ => format!("rc-service {q} {verb} 2>&1"),
        },
        ServiceBackend::SysV | ServiceBackend::Unknown => format!("service {q} {verb} 2>&1"),
    };
    let (out, err, code) = ssh.exec(&cmd).await?;
    if code.unwrap_or(0) != 0 {
        return Err(BtError::Ssh(format!(
            "服务 {name} 执行 {} 失败: {}{}",
            action.label(),
            out.trim(),
            err.trim()
        )));
    }
    Ok(format!("服务 {name} 已执行{}", action.label()))
}

// -----------------------------------------------------------------------------
// Docker / Podman & Compose Manager
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerContainer {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub status: String,
    pub ports: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerImage {
    pub id: String,
    pub repository: String,
    pub tag: String,
    pub size: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerComposeProject {
    pub name: String,
    pub status: String,
    pub config_files: String,
}

#[derive(Debug, Clone, Default)]
pub struct DockerOverview {
    pub available: bool,
    pub runtime_bin: String,
    pub version: String,
    pub containers: Vec<DockerContainer>,
    pub images: Vec<DockerImage>,
    pub volumes: Vec<String>,
    pub networks: Vec<String>,
    pub compose_projects: Vec<DockerComposeProject>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockerAction {
    Start,
    Stop,
    Restart,
    Remove,
}

impl DockerAction {
    pub fn verb(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
            Self::Remove => "rm -f",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "启动",
            Self::Stop => "停止",
            Self::Restart => "重启",
            Self::Remove => "删除",
        }
    }
}

const DOCKER_SCRIPT: &str = r#"
BIN=""
if command -v docker >/dev/null 2>&1; then BIN="docker"
elif command -v podman >/dev/null 2>&1; then BIN="podman"
fi
if [ -z "$BIN" ]; then
  echo "@@NONE"
  exit 0
fi
echo "@@BIN $BIN"
echo "@@VER $($BIN --version 2>/dev/null | head -n 1)"
echo "@@PS"
$BIN ps -a --format '{{.ID}}|{{.Names}}|{{.Image}}|{{.State}}|{{.Status}}|{{.Ports}}' 2>/dev/null
echo "@@IMAGES"
$BIN images --format '{{.ID}}|{{.Repository}}|{{.Tag}}|{{.Size}}' 2>/dev/null | head -n 100
echo "@@VOLUMES"
$BIN volume ls --format '{{.Name}}' 2>/dev/null | head -n 100
echo "@@NETWORKS"
$BIN network ls --format '{{.Name}} ({{.Driver}})' 2>/dev/null | head -n 100
echo "@@COMPOSE"
$BIN compose ls --format json 2>/dev/null || true
"#;

pub async fn fetch_docker_overview(ssh: &SshClient) -> Result<DockerOverview> {
    let (out, _, _) = ssh
        .exec_with_stdin("sh -s", Some(DOCKER_SCRIPT.as_bytes()))
        .await?;
    Ok(parse_docker_overview(&out))
}

pub fn parse_docker_overview(output: &str) -> DockerOverview {
    let mut ov = DockerOverview::default();
    let mut section = "";
    let mut compose_buf = String::new();

    for line in output.lines() {
        let t = line.trim();
        if t == "@@NONE" {
            return ov;
        }
        if let Some(bin) = t.strip_prefix("@@BIN ") {
            ov.available = true;
            ov.runtime_bin = bin.trim().to_string();
            continue;
        }
        if let Some(ver) = t.strip_prefix("@@VER ") {
            ov.version = ver.trim().to_string();
            continue;
        }
        if matches!(t, "@@PS" | "@@IMAGES" | "@@VOLUMES" | "@@NETWORKS" | "@@COMPOSE") {
            section = t;
            continue;
        }
        if t.is_empty() {
            continue;
        }
        match section {
            "@@PS" => {
                let cols: Vec<&str> = t.splitn(6, '|').collect();
                if cols.len() >= 5 {
                    ov.containers.push(DockerContainer {
                        id: cols[0].to_string(),
                        name: cols[1].to_string(),
                        image: cols[2].to_string(),
                        state: cols[3].to_string(),
                        status: cols[4].to_string(),
                        ports: cols.get(5).copied().unwrap_or("").to_string(),
                    });
                }
            }
            "@@IMAGES" => {
                let cols: Vec<&str> = t.splitn(4, '|').collect();
                if cols.len() >= 4 {
                    ov.images.push(DockerImage {
                        id: cols[0].to_string(),
                        repository: cols[1].to_string(),
                        tag: cols[2].to_string(),
                        size: cols[3].to_string(),
                    });
                }
            }
            "@@VOLUMES" => ov.volumes.push(t.to_string()),
            "@@NETWORKS" => ov.networks.push(t.to_string()),
            "@@COMPOSE" => compose_buf.push_str(t),
            _ => {}
        }
    }

    if let Ok(arr) = serde_json::from_str::<Vec<serde_json::Value>>(&compose_buf) {
        for item in arr {
            ov.compose_projects.push(DockerComposeProject {
                name: item["Name"].as_str().unwrap_or("").to_string(),
                status: item["Status"].as_str().unwrap_or("").to_string(),
                config_files: item["ConfigFiles"].as_str().unwrap_or("").to_string(),
            });
        }
    }
    ov
}

pub async fn control_docker_container(
    ssh: &SshClient,
    runtime_bin: &str,
    container_id: &str,
    action: DockerAction,
) -> Result<String> {
    let bin = if runtime_bin == "podman" {
        "podman"
    } else {
        "docker"
    };
    let q = shell_quote_posix(container_id);
    let cmd = format!("{bin} {} {q} 2>&1", action.verb());
    let (out, err, code) = ssh.exec(&cmd).await?;
    if code.unwrap_or(0) != 0 {
        return Err(BtError::Ssh(format!(
            "容器 {} {} 失败: {}{}",
            container_id,
            action.label(),
            out.trim(),
            err.trim()
        )));
    }
    Ok(format!("容器 {container_id} 已{}", action.label()))
}

pub async fn fetch_docker_logs(
    ssh: &SshClient,
    runtime_bin: &str,
    container_id: &str,
    tail: usize,
) -> Result<String> {
    let bin = if runtime_bin == "podman" {
        "podman"
    } else {
        "docker"
    };
    let q = shell_quote_posix(container_id);
    let cmd = format!("{bin} logs --tail {} {q} 2>&1", tail.clamp(20, 500));
    let (out, err, _) = ssh.exec(&cmd).await?;
    Ok(if out.is_empty() { err } else { out })
}

// -----------------------------------------------------------------------------
// NVIDIA GPU & Ascend NPU Accelerator Monitor
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct GpuDeviceInfo {
    pub vendor: String,
    pub index: u32,
    pub name: String,
    pub util_percent: f32,
    pub mem_used_mb: u64,
    pub mem_total_mb: u64,
    pub temp_c: Option<f32>,
    pub power_w: Option<f32>,
}

const GPU_SCRIPT: &str = r#"
if command -v nvidia-smi >/dev/null 2>&1; then
  echo "@@NVIDIA"
  nvidia-smi --query-gpu=index,name,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw --format=csv,noheader,nounits 2>/dev/null
elif command -v npu-smi >/dev/null 2>&1; then
  echo "@@ASCEND"
  npu-smi info 2>/dev/null | head -n 40
fi
"#;

pub async fn fetch_gpu_overview(ssh: &SshClient) -> Result<Vec<GpuDeviceInfo>> {
    let (out, _, _) = ssh
        .exec_with_stdin("sh -s", Some(GPU_SCRIPT.as_bytes()))
        .await?;
    Ok(parse_gpu_output(&out))
}

pub fn parse_gpu_output(output: &str) -> Vec<GpuDeviceInfo> {
    let mut devices = Vec::new();
    let mut mode = "";
    for line in output.lines() {
        let t = line.trim();
        if t == "@@NVIDIA" || t == "@@ASCEND" {
            mode = t;
            continue;
        }
        if mode == "@@NVIDIA" && !t.is_empty() {
            let cols: Vec<&str> = t.split(',').map(|s| s.trim()).collect();
            if cols.len() >= 5 {
                devices.push(GpuDeviceInfo {
                    vendor: "NVIDIA".into(),
                    index: cols[0].parse().unwrap_or(0),
                    name: cols[1].to_string(),
                    util_percent: cols[2].parse().unwrap_or(0.0),
                    mem_used_mb: cols[3].parse().unwrap_or(0),
                    mem_total_mb: cols[4].parse().unwrap_or(0),
                    temp_c: cols.get(5).and_then(|s| s.parse().ok()),
                    power_w: cols.get(6).and_then(|s| s.parse().ok()),
                });
            }
        }
    }
    devices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ports_services_docker_and_gpu() {
        let ss_out = "@@FORMAT ss\nNetid State Recv-Q Send-Q Local Address:Port Peer Address:Port Process\ntcp LISTEN 0 511 0.0.0.0:80 0.0.0.0:* users:((\"nginx\",pid=420,fd=6))\ntcp LISTEN 0 128 127.0.0.1:3306 0.0.0.0:* users:((\"mysqld\",pid=888,fd=20))\n";
        let ports = parse_ports_output(ss_out);
        assert_eq!(ports.len(), 2);
        assert_eq!(ports[0].port, 80);
        assert_eq!(ports[0].exposure, PortExposure::AllInterfaces);
        assert_eq!(ports[0].pid, Some(420));
        assert_eq!(ports[0].process, "nginx");
        assert_eq!(ports[1].exposure, PortExposure::Loopback);

        let svc_out = "@@BACKEND systemd\n@@UNITS\nnginx.service loaded active running A high performance web server\n@@FILES\nnginx.service enabled\n";
        let svcs = parse_services_output(svc_out);
        assert_eq!(svcs.backend, ServiceBackend::Systemd);
        assert_eq!(svcs.entries[0].name, "nginx.service");
        assert_eq!(svcs.entries[0].enabled_state, "enabled");

        let dock_out = "@@BIN docker\n@@VER Docker version 27.1.1\n@@PS\nabc123|web|nginx:latest|running|Up 2 hours|0.0.0.0:80->80/tcp\n@@IMAGES\nimg1|nginx|latest|187MB\n";
        let ov = parse_docker_overview(dock_out);
        assert!(ov.available);
        assert_eq!(ov.containers.len(), 1);
        assert_eq!(ov.images.len(), 1);

        let gpu_out = "@@NVIDIA\n0, NVIDIA GeForce RTX 4090, 42, 6144, 24564, 58, 210.5\n";
        let gpus = parse_gpu_output(gpu_out);
        assert_eq!(gpus.len(), 1);
        assert_eq!(gpus[0].mem_total_mb, 24564);
    }
}
