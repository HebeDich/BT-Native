//! BT Cloud encrypted synchronization client (port of `electron/service/user.js`).

use std::collections::HashMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::crypto::{aes_ecb_decrypt_b64, aes_ecb_encrypt_b64, derive_db_aes_key, md5_hex};
use crate::db::BtDatabase;
use crate::error::{BtError, Result};
use crate::models::PanelInfo;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CloudSyncConfig {
    pub enabled: bool,
    pub token: String,
    pub secret_key: String,
    pub sync_password: String,
    pub username: String,
}

impl CloudSyncConfig {
    fn transport_aes_key(&self) -> Result<String> {
        let key: String = self
            .secret_key
            .chars()
            .enumerate()
            .filter_map(|(i, c)| if i % 2 == 0 { Some(c) } else { None })
            .collect();
        if key.len() != 16 {
            return Err(BtError::Crypto("secret_key must be 32 characters".into()));
        }
        Ok(key)
    }

    fn payload_aes_key(&self) -> Result<String> {
        let hash = md5_hex(&md5_hex(&self.sync_password));
        derive_db_aes_key(&hash)
            .ok_or_else(|| BtError::Crypto("sync_password cannot be empty".into()))
    }
}

pub struct CloudSyncClient {
    http: reqwest::Client,
}

impl CloudSyncClient {
    pub fn new() -> Result<Self> {
        Ok(Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .user_agent("BT-Panel/PcClient 2.0")
                .build()?,
        })
    }

    /// Pushes all local panels encrypted with `sync_password` to BT Cloud (`https://dj.bt.cn/panel/add_panel`).
    pub async fn push_panels(&self, db: &BtDatabase, cfg: &CloudSyncConfig) -> Result<usize> {
        if cfg.token.is_empty() || cfg.secret_key.is_empty() || cfg.sync_password.is_empty() {
            return Err(BtError::InvalidArgument(
                "请先配置云同步 Token、Secret Key 与同步密码".into(),
            ));
        }
        let transport_key = cfg.transport_aes_key()?;
        let payload_key = cfg.payload_aes_key()?;
        let panels = db.list_panels(None, None)?;
        let groups: HashMap<i64, String> = db
            .list_panel_groups()?
            .into_iter()
            .map(|g| (g.group_id, g.group_name))
            .collect();

        let mut items = Vec::with_capacity(panels.len());
        for p in &panels {
            let mut val = serde_json::to_value(p)?;
            if let Some(obj) = val.as_object_mut() {
                obj.insert(
                    "group_name".into(),
                    Value::String(
                        groups
                            .get(&p.group_id)
                            .cloned()
                            .unwrap_or_else(|| "默认".into()),
                    ),
                );
            }
            let enc_panel = aes_ecb_encrypt_b64(&val.to_string(), &payload_key)?;
            items.push(serde_json::json!({
                "panel_hash": md5_hex(&p.url),
                "panel_info": enc_panel,
            }));
        }

        let enc_req = aes_ecb_encrypt_b64(&serde_json::to_string(&items)?, &transport_key)?;
        let resp = self
            .http
            .post("https://dj.bt.cn/panel/add_panel")
            .form(&[("data", enc_req.as_str()), ("token", cfg.token.as_str())])
            .send()
            .await?;
        let json: Value = resp.json().await?;
        if json.get("status").and_then(Value::as_bool) == Some(false) {
            let msg = json.get("msg").and_then(Value::as_str).unwrap_or("cloud push failed");
            return Err(BtError::PanelApi(msg.to_string()));
        }
        Ok(panels.len())
    }

    /// Pulls panels from BT Cloud (`https://dj.bt.cn/panel/get_panel_list`) and merges missing ones into SQLite.
    pub async fn pull_panels(&self, db: &BtDatabase, cfg: &CloudSyncConfig) -> Result<usize> {
        if cfg.token.is_empty() || cfg.secret_key.is_empty() || cfg.sync_password.is_empty() {
            return Err(BtError::InvalidArgument(
                "请先配置云同步 Token、Secret Key 与同步密码".into(),
            ));
        }
        let transport_key = cfg.transport_aes_key()?;
        let payload_key = cfg.payload_aes_key()?;
        let enc_req = aes_ecb_encrypt_b64("{}", &transport_key)?;

        let resp = self
            .http
            .post("https://dj.bt.cn/panel/get_panel_list")
            .form(&[("data", enc_req.as_str()), ("token", cfg.token.as_str())])
            .send()
            .await?;
        let json: Value = resp.json().await?;
        if json.get("status").and_then(Value::as_bool) == Some(false) {
            let msg = json.get("msg").and_then(Value::as_str).unwrap_or("cloud pull failed");
            return Err(BtError::PanelApi(msg.to_string()));
        }
        let raw_data = json
            .get("data")
            .and_then(Value::as_str)
            .ok_or_else(|| BtError::PanelApi("missing encrypted data field".into()))?;
        let decrypted_list = aes_ecb_decrypt_b64(raw_data, &transport_key)?;
        let entries: Vec<Value> = serde_json::from_str(&decrypted_list)?;

        let existing_urls: std::collections::HashSet<String> = db
            .list_panels(None, None)?
            .into_iter()
            .map(|p| p.url)
            .collect();
        let mut added = 0usize;
        for entry in entries {
            let Some(enc_info) = entry.get("panel_info").and_then(Value::as_str) else {
                continue;
            };
            let Ok(dec) = aes_ecb_decrypt_b64(enc_info, &payload_key) else {
                continue;
            };
            if let Ok(mut panel) = serde_json::from_str::<PanelInfo>(&dec) {
                if existing_urls.contains(&panel.url) {
                    continue;
                }
                panel.panel_id = 0;
                db.upsert_panel(&panel)?;
                added += 1;
            }
        }
        Ok(added)
    }
}
