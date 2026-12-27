//! BT-Panel / aaPanel HTTP API client supporting:
//! - `PanelAuthType::Api` (MD5 signature `request_time` + `request_token`)
//! - `PanelAuthType::AppToken` (AES-128-ECB encrypted `form_data` + `client_bind_token`)
//! - Automatic self-signed TLS bypass and per-panel HTTP/HTTPS/SOCKS5 proxy routing.

use std::collections::HashMap;
use std::time::Duration;

use serde_json::Value;

use crate::crypto::{aes_ecb_decrypt_b64, aes_ecb_encrypt_b64, panel_api_sign, parse_app_token};
use crate::error::{BtError, Result};
use crate::models::{
    DiskMountInfo, InstallScriptItem, PanelAuthType, PanelInfo, PanelLoadSnapshot, ProxyInfo,
};

pub struct PanelClient {
    http: reqwest::Client,
}

impl PanelClient {
    pub fn build(proxy: Option<&ProxyInfo>, timeout: Duration) -> Result<Self> {
        let mut builder = reqwest::Client::builder()
            .danger_accept_invalid_certs(true)
            .timeout(timeout)
            .connect_timeout(timeout.min(Duration::from_secs(8)))
            .tcp_nodelay(true)
            .pool_max_idle_per_host(16)
            .user_agent("BT-Panel/PcClient 2.0");
        if let Some(p) = proxy {
            builder = builder.proxy(reqwest::Proxy::all(p.to_url_string())?);
        } else {
            // Direct panels must not silently fall back to OS / env system proxies.
            builder = builder.no_proxy();
        }
        Ok(Self {
            http: builder.build()?,
        })
    }

    /// Requests `/config?action=get_tmp_token` to obtain a one-time passwordless login URL.
    pub async fn get_tmp_login_url(&self, panel: &PanelInfo) -> Result<String> {
        let base = panel.url.trim_end_matches('/');
        match panel.auth_type {
            PanelAuthType::Api => {
                let body = self
                    .post_panel_api(base, &panel.api_token, "/config?action=get_tmp_token", HashMap::new())
                    .await?;
                let json: Value = serde_json::from_str(&body)?;
                if json.get("status").and_then(Value::as_bool).unwrap_or(false) {
                    if let Some(token) = json.get("msg").and_then(Value::as_str) {
                        return Ok(format!("{base}/login?tmp_token={token}"));
                    }
                }
                let msg = json
                    .get("msg")
                    .and_then(Value::as_str)
                    .unwrap_or("failed to obtain tmp_token");
                Err(BtError::PanelApi(msg.to_string()))
            }
            PanelAuthType::AppToken => {
                let json = self
                    .post_panel_app(base, &panel.api_token, "/config?action=get_tmp_token", serde_json::json!({}))
                    .await?;
                if json.get("status").and_then(Value::as_bool).unwrap_or(false) {
                    if let Some(token) = json.get("msg").and_then(Value::as_str) {
                        return Ok(format!("{base}/login?tmp_token={token}"));
                    }
                }
                let msg = json
                    .get("msg")
                    .and_then(Value::as_str)
                    .unwrap_or("failed to obtain tmp_token via app protocol");
                Err(BtError::PanelApi(msg.to_string()))
            }
            PanelAuthType::Account | PanelAuthType::None => {
                if !panel.admin_path.is_empty() {
                    let path = panel.admin_path.trim_start_matches('/');
                    Ok(format!("{base}/{path}"))
                } else {
                    Ok(base.to_string())
                }
            }
        }
    }

    /// Fetches official BT-Panel / aaPanel one-click install scripts (with built-in fallback).
    pub async fn fetch_install_scripts(&self) -> Vec<InstallScriptItem> {
        if let Ok(resp) = self
            .http
            .get("https://dj.bt.cn/index/get_install_scripts")
            .send()
            .await
        {
            if let Ok(json) = resp.json::<Value>().await {
                if let Some(arr) = json.get("data").and_then(Value::as_array) {
                    let parsed: Vec<InstallScriptItem> = arr
                        .iter()
                        .filter_map(|item| {
                            let name = item.get("name").or_else(|| item.get("title"))?.as_str()?;
                            let cmd = item.get("script").or_else(|| item.get("cmd"))?.as_str()?;
                            let desc = item
                                .get("desc")
                                .or_else(|| item.get("ps"))
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            Some(InstallScriptItem {
                                name: name.to_string(),
                                description: desc.to_string(),
                                command: cmd.to_string(),
                            })
                        })
                        .collect();
                    if !parsed.is_empty() {
                        return parsed;
                    }
                }
            }
        }
        vec![
            InstallScriptItem {
                name: "宝塔 Linux 面板 (通用官方脚本)".into(),
                description: "支持 CentOS / Ubuntu / Debian / Rocky / AlmaLinux".into(),
                command: "if [ -f /usr/bin/curl ];then curl -sSO https://download.bt.cn/install/install_panel.sh;else wget -O install_panel.sh https://download.bt.cn/install/install_panel.sh;fi;bash install_panel.sh ed8484bec".into(),
            },
            InstallScriptItem {
                name: "aaPanel (国际版通用脚本)".into(),
                description: "Overseas Ubuntu / Debian / CentOS".into(),
                command: "URL=https://www.aapanel.com/script/install_7.0_en.sh && if [ -f /usr/bin/curl ];then curl -ksSO \"$URL\" ;else wget --no-check-certificate -O install_7.0_en.sh \"$URL\";fi;bash install_7.0_en.sh aapanel".into(),
            },
        ]
    }

    /// Queries `/plugin?action=get_soft_list` for `serverid` (matching `panel_api.js`).
    pub async fn get_server_id(&self, panel: &PanelInfo) -> Result<String> {
        let base = panel.url.trim_end_matches('/');
        let mut form = HashMap::new();
        form.insert("p".into(), "1".into());
        form.insert("type".into(), "8".into());
        form.insert("force".into(), "0".into());
        form.insert("query".into(), String::new());
        form.insert("row".into(), "1".into());
        let json: Value = match panel.auth_type {
            PanelAuthType::Api => {
                let s = self
                    .post_panel_api(base, &panel.api_token, "/plugin?action=get_soft_list", form)
                    .await?;
                serde_json::from_str(&s)?
            }
            PanelAuthType::AppToken => {
                self.post_panel_app(
                    base,
                    &panel.api_token,
                    "/plugin?action=get_soft_list",
                    serde_json::json!({"p":1,"type":8,"force":0,"query":"","row":1}),
                )
                .await?
            }
            _ => return Ok(String::new()),
        };
        Ok(json
            .get("serverid")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string())
    }

    /// Polls `/system?action=GetNetWork` for panel host CPU/RAM/Load/Net telemetry.
    pub async fn get_network_load(&self, panel: &PanelInfo) -> PanelLoadSnapshot {
        let now = chrono::Utc::now().timestamp();
        let base = panel.url.trim_end_matches('/');

        let fetched: Result<Value> = match panel.auth_type {
            PanelAuthType::Api => self
                .post_panel_api(base, &panel.api_token, "/system?action=GetNetWork", HashMap::new())
                .await
                .and_then(|s| serde_json::from_str(&s).map_err(BtError::from)),
            PanelAuthType::AppToken => {
                self.post_panel_app(base, &panel.api_token, "/system?action=GetNetWork", serde_json::json!({}))
                    .await
            }
            _ => {
                // Connectivity probe for account/none panels
                match self.http.get(base).send().await {
                    Ok(_) => {
                        return PanelLoadSnapshot {
                            panel_id: panel.panel_id,
                            online: true,
                            updated_at: now,
                            ..Default::default()
                        };
                    }
                    Err(e) => {
                        return PanelLoadSnapshot {
                            panel_id: panel.panel_id,
                            online: false,
                            error_msg: Some(e.to_string()),
                            updated_at: now,
                            ..Default::default()
                        };
                    }
                }
            }
        };

        match fetched {
            Ok(v) => Self::parse_network_json(panel.panel_id, &v, now),
            Err(e) => PanelLoadSnapshot {
                panel_id: panel.panel_id,
                online: false,
                error_msg: Some(e.to_string()),
                updated_at: now,
                ..Default::default()
            },
        }
    }

    async fn post_panel_api(
        &self,
        base_url: &str,
        api_token: &str,
        uri: &str,
        mut form: HashMap<String, String>,
    ) -> Result<String> {
        let ts = chrono::Utc::now().timestamp();
        let sign = panel_api_sign(api_token, ts);
        form.insert("request_time".into(), ts.to_string());
        form.insert("request_token".into(), sign);

        let resp = self
            .http
            .post(format!("{base_url}{uri}"))
            .form(&form)
            .send()
            .await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(BtError::PanelApi(format!("HTTP {status}: {text}")));
        }
        Ok(text)
    }

    async fn post_panel_app(
        &self,
        base_url: &str,
        raw_app_token: &str,
        uri: &str,
        mut payload: Value,
    ) -> Result<Value> {
        let parsed = parse_app_token(raw_app_token)?;
        let ts = chrono::Utc::now().timestamp();
        let sign = panel_api_sign(&parsed.request_token, ts);
        if let Some(map) = payload.as_object_mut() {
            map.insert("request_time".into(), Value::from(ts));
            map.insert("request_token".into(), Value::from(sign));
        }
        let encrypted = aes_ecb_encrypt_b64(&payload.to_string(), &parsed.app_key)?;
        let mut form = HashMap::new();
        form.insert("client_bind_token", parsed.app_token);
        form.insert("form_data", encrypted);

        let resp = self
            .http
            .post(format!("{base_url}{uri}"))
            .form(&form)
            .send()
            .await?;
        let text = resp.text().await?;
        if text.trim_start().starts_with('{') {
            let err_json: Value = serde_json::from_str(&text)?;
            let msg = err_json
                .get("msg")
                .and_then(Value::as_str)
                .unwrap_or("panel app error");
            return Err(BtError::PanelApi(msg.to_string()));
        }
        let decrypted = aes_ecb_decrypt_b64(&text, &parsed.app_key)?;
        let mut json: Value = serde_json::from_str(&decrypted)?;
        if json.get("status").and_then(Value::as_bool).unwrap_or(false) {
            if let Some(inner) = json.get("data").cloned() {
                json = inner;
            }
        }
        Ok(json)
    }

    fn parse_network_json(panel_id: i64, v: &Value, now: i64) -> PanelLoadSnapshot {
        let cpu_arr = v.get("cpu").and_then(Value::as_array);
        let cpu_percent = cpu_arr
            .and_then(|arr| arr.first())
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let cpu_cores = cpu_arr
            .and_then(|arr| arr.get(1))
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32;

        let mem_total_mb = v
            .pointer("/mem/memTotal")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let mem_used_mb = v
            .pointer("/mem/memRealUsed")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let mem_percent = if mem_total_mb > 0.0 {
            (mem_used_mb / mem_total_mb * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };

        let load_one = v.pointer("/load/one").and_then(Value::as_f64).unwrap_or(0.0);
        let load_five = v.pointer("/load/five").and_then(Value::as_f64).unwrap_or(0.0);
        let load_fifteen = v
            .pointer("/load/fifteen")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let load_max = v.pointer("/load/max").and_then(Value::as_f64).unwrap_or(0.0);

        let net_up_kb = v.get("up").and_then(Value::as_f64).unwrap_or(0.0);
        let net_down_kb = v.get("down").and_then(Value::as_f64).unwrap_or(0.0);

        let title = v
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        let panel_version = v
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();

        let raw_system = v
            .get("system")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let os_system = raw_system
            .split("(Py")
            .next()
            .unwrap_or(raw_system)
            .trim()
            .to_string();

        let uptime = v
            .get("time")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();

        let site_total = v.get("site_total").and_then(|x| {
            x.as_u64()
                .or_else(|| x.as_str().and_then(|s| s.parse::<u64>().ok()))
        });
        let db_total = v.get("database_total").and_then(|x| {
            x.as_u64()
                .or_else(|| x.as_str().and_then(|s| s.parse::<u64>().ok()))
        });

        let disks: Vec<DiskMountInfo> = v
            .get("disk")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .map(|d| {
                        let path = d.get("path").and_then(Value::as_str).unwrap_or("/").to_string();
                        let sizes = d.get("size").and_then(Value::as_array);
                        let get_s = |idx: usize| {
                            sizes
                                .and_then(|s| s.get(idx))
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string()
                        };
                        let pct = get_s(3)
                            .trim_end_matches('%')
                            .parse::<f64>()
                            .unwrap_or(0.0);
                        DiskMountInfo {
                            path,
                            total: get_s(0),
                            used: get_s(1),
                            avail: get_s(2),
                            percent: pct,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        let disk_percent = disks.first().map(|d| d.percent).unwrap_or(0.0);

        PanelLoadSnapshot {
            panel_id,
            title,
            cpu_percent,
            cpu_cores,
            mem_percent,
            mem_used_mb,
            mem_total_mb,
            load_one,
            load_five,
            load_fifteen,
            load_max,
            net_up_kb,
            net_down_kb,
            disk_percent,
            disks,
            panel_version,
            os_system,
            uptime,
            site_total,
            db_total,
            online: true,
            error_msg: None,
            updated_at: now,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_full_bt_get_network_payload() {
        let sample = serde_json::json!({
            "cpu": [23.5, 8],
            "mem": { "memTotal": 16384, "memRealUsed": 4096 },
            "load": { "one": 1.2, "five": 0.95, "fifteen": 0.72, "max": 16 },
            "up": 512.4,
            "down": 2048.0,
            "title": "Prod-East-01",
            "version": "9.2.0",
            "system": "Ubuntu 22.04.4 LTS x86_64(Py3.12.3)",
            "time": "42天",
            "site_total": 15,
            "database_total": 6,
            "disk": [
                { "path": "/", "size": ["100G", "38G", "62G", "38%"] }
            ]
        });

        let snap = PanelClient::parse_network_json(9, &sample, 1700000000);
        assert!(snap.online);
        assert_eq!(snap.cpu_cores, 8);
        assert!((snap.cpu_percent - 23.5).abs() < 1e-6);
        assert!((snap.mem_percent - 25.0).abs() < 1e-6);
        assert_eq!(snap.panel_version, "9.2.0");
        assert_eq!(snap.os_system, "Ubuntu 22.04.4 LTS x86_64");
        assert_eq!(snap.uptime, "42天");
        assert_eq!(snap.site_total, Some(15));
        assert_eq!(snap.db_total, Some(6));
        assert_eq!(snap.disks.len(), 1);
        assert_eq!(snap.disks[0].used, "38G");
    }
}
