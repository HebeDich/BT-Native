//! Native Rust multi-host Batch Operations engine (replacing `electron/controller/batch.js`'s
//! closed-source Go sidecar on port 61415):
//! 1. Parallel Script Execution (`execute_script_on_hosts`)
//! 2. Multi-Host Crontab Deployment / Removal / Run-Now (`deploy_crontab_to_hosts`, `execute_crontab_now`)
//! 3. Multi-Host Software Store Status Check / Install / Uninstall (`execute_software_action`)

use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::db::BtDatabase;
use crate::models::{BatchCrontab, BatchExecRecord, BatchScript, BatchSoftware, SshHostInfo};
use crate::ssh::SshClient;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostExecOutput {
    pub ssh_id: i64,
    pub host_title: String,
    pub host_addr: String,
    pub success: bool,
    pub exit_code: Option<u32>,
    pub stdout: String,
    pub stderr: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoftwareAction {
    Check,
    Install,
    Uninstall,
}

impl SoftwareAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Check => "检测状态",
            Self::Install => "批量安装",
            Self::Uninstall => "批量卸载",
        }
    }
}

/// Core parallel SSH command runner with automatic SQLite audit logging.
pub async fn run_command_on_hosts(
    db: &BtDatabase,
    task_id: i64,
    task_label: &str,
    command: &str,
    hosts: Vec<SshHostInfo>,
) -> Vec<HostExecOutput> {
    let settings = db.load_settings().unwrap_or_default();
    let jump_map: std::collections::HashMap<i64, Vec<i64>> = db.load_json_meta("ssh_jump_hosts");
    let known_hosts: Vec<crate::ssh::KnownHostRecord> = db.load_json_meta("known_hosts");
    let all_hosts = db.list_ssh_hosts(None, None).unwrap_or_default();

    let mut handles = Vec::with_capacity(hosts.len());
    for host in hosts {
        let proxy = db.get_proxy(host.proxy_id).ok().flatten();
        let jump_chain: Vec<(SshHostInfo, Option<crate::models::ProxyInfo>)> = jump_map
            .get(&host.ssh_id)
            .map(|ids| {
                ids.iter()
                    .filter_map(|&jid| {
                        let jh = all_hosts.iter().find(|h| h.ssh_id == jid)?.clone();
                        let jp = db.get_proxy(jh.proxy_id).ok().flatten();
                        Some((jh, jp))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let host_port = format!("{}:{}", host.host, host.port);
        let expected_fp = known_hosts
            .iter()
            .find(|k| k.host_port == host_port)
            .map(|k| k.fingerprint.clone());
        let connect_opts = crate::ssh::SshConnectOptions {
            algorithm_mode: settings.ssh_algorithm_mode,
            keepalive_secs: settings.ssh_keepalive_secs,
            otp_code: None,
            known_host_policy: settings.known_host_policy,
            expected_fingerprint: expected_fp,
        };
        let cmd = command.to_string();
        handles.push(tokio::spawn(async move {
            let started = Instant::now();
            let host_addr = format!("{}:{}", host.host, host.port);
            match SshClient::connect_with_options(&host, proxy.as_ref(), &jump_chain, connect_opts).await {
                Ok(client) => {
                    let exec_res = client.exec(&cmd).await;
                    let _ = client.disconnect().await;
                    let elapsed = started.elapsed().as_millis() as u64;
                    match exec_res {
                        Ok((stdout, stderr, exit_code)) => HostExecOutput {
                            ssh_id: host.ssh_id,
                            host_title: host.title,
                            host_addr,
                            success: exit_code.unwrap_or(0) == 0,
                            exit_code,
                            stdout,
                            stderr,
                            duration_ms: elapsed,
                        },
                        Err(e) => HostExecOutput {
                            ssh_id: host.ssh_id,
                            host_title: host.title,
                            host_addr,
                            success: false,
                            exit_code: None,
                            stdout: String::new(),
                            stderr: e.to_string(),
                            duration_ms: elapsed,
                        },
                    }
                }
                Err(e) => HostExecOutput {
                    ssh_id: host.ssh_id,
                    host_title: host.title,
                    host_addr,
                    success: false,
                    exit_code: None,
                    stdout: String::new(),
                    stderr: format!("连接失败: {e}"),
                    duration_ms: started.elapsed().as_millis() as u64,
                },
            }
        }));
    }

    let mut results = Vec::with_capacity(handles.len());
    let now = chrono::Utc::now().timestamp();
    for h in handles {
        if let Ok(out) = h.await {
            let _ = db.insert_batch_record(&BatchExecRecord {
                record_id: 0,
                script_id: task_id,
                script_name: task_label.to_string(),
                ssh_id: out.ssh_id,
                host_title: out.host_title.clone(),
                success: out.success,
                exit_code: out.exit_code.map(|c| c as i32).unwrap_or(-1),
                output: if out.stderr.is_empty() {
                    out.stdout.clone()
                } else if out.stdout.is_empty() {
                    out.stderr.clone()
                } else {
                    format!("{}\n[stderr]\n{}", out.stdout, out.stderr)
                },
                duration_ms: out.duration_ms as i64,
                executed_at: now,
            });
            results.push(out);
        }
    }
    results
}

/// Runs `script` concurrently across all `hosts` using `russh` exec channels.
pub async fn execute_script_on_hosts(
    db: &BtDatabase,
    script: &BatchScript,
    hosts: Vec<SshHostInfo>,
) -> Vec<HostExecOutput> {
    run_command_on_hosts(db, script.script_id, &script.name, &script.content, hosts).await
}

/// Builds an idempotent Linux shell command that installs, updates, or removes
/// a tagged `# bt-native-cron:<id>` entry in the remote user's `crontab`.
pub fn build_crontab_sync_shell(cron: &BatchCrontab, install: bool) -> String {
    let marker = format!("# bt-native-cron:{}", cron.crontab_id);
    if !install || !cron.enabled {
        return format!(
            "(crontab -l 2>/dev/null | grep -vF '{marker}' || true) | crontab - && echo 'Crontab #{id} removed/disabled'",
            id = cron.crontab_id
        );
    }
    // Single-quote escape for shell safety
    let line = format!("{} {} {}", cron.schedule.trim(), cron.command.trim(), marker);
    let escaped = line.replace('\'', r"'\''");
    format!(
        "((crontab -l 2>/dev/null | grep -vF '{marker}' || true); printf '%s\\n' '{escaped}') | crontab - && crontab -l | grep -F '{marker}'"
    )
}

/// Deploys (or removes) a `BatchCrontab` across target Linux hosts via `crontab`.
pub async fn deploy_crontab_to_hosts(
    db: &BtDatabase,
    cron: &BatchCrontab,
    hosts: Vec<SshHostInfo>,
    install: bool,
) -> Vec<HostExecOutput> {
    let shell = build_crontab_sync_shell(cron, install);
    let label = if install && cron.enabled {
        format!("[Cron同步] {}", cron.name)
    } else {
        format!("[Cron移除] {}", cron.name)
    };
    run_command_on_hosts(db, cron.crontab_id, &label, &shell, hosts).await
}

/// Immediately runs a `BatchCrontab`'s command on all target hosts and updates `last_run_at`.
pub async fn execute_crontab_now(
    db: &BtDatabase,
    cron: &BatchCrontab,
    hosts: Vec<SshHostInfo>,
) -> Vec<HostExecOutput> {
    let label = format!("[Cron执行] {}", cron.name);
    let res = run_command_on_hosts(db, cron.crontab_id, &label, &cron.command, hosts).await;
    let _ = db.touch_batch_crontab_run(cron.crontab_id, chrono::Utc::now().timestamp());
    res
}

/// Checks status, installs, or uninstalls a `BatchSoftware` package concurrently across hosts.
pub async fn execute_software_action(
    db: &BtDatabase,
    soft: &BatchSoftware,
    action: SoftwareAction,
    hosts: Vec<SshHostInfo>,
) -> Vec<HostExecOutput> {
    let cmd = match action {
        SoftwareAction::Check => &soft.check_cmd,
        SoftwareAction::Install => &soft.install_cmd,
        SoftwareAction::Uninstall => &soft.uninstall_cmd,
    };
    let label = format!("[{}] {}", action.label(), soft.name);
    run_command_on_hosts(db, soft.soft_id, &label, cmd, hosts).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_idempotent_crontab_sync_shell() {
        let cron = BatchCrontab {
            crontab_id: 42,
            name: "Daily Backup".into(),
            schedule: "0 3 * * *".into(),
            command: "tar -czf /tmp/a.tgz /etc".into(),
            target_ssh_ids: "1,2".into(),
            enabled: true,
            last_run_at: 0,
            created_at: 0,
        };
        let add_cmd = build_crontab_sync_shell(&cron, true);
        assert!(add_cmd.contains("# bt-native-cron:42"));
        assert!(add_cmd.contains("0 3 * * * tar -czf /tmp/a.tgz /etc"));
        let rm_cmd = build_crontab_sync_shell(&cron, false);
        assert!(rm_cmd.contains("grep -vF '# bt-native-cron:42'"));
    }
}
