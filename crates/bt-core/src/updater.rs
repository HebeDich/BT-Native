//! Application release / update checker (native replacement for Electron `autoUpdater`).
//! Supports both GitHub Releases API (`/releases/latest`) and custom JSON feed manifests.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{BtError, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_url: String,
    pub release_notes: String,
}

/// Checks `feed_url` (GitHub Releases API or custom JSON `{version, url, notes}`)
/// and compares against `current_version`.
pub async fn check_for_updates(feed_url: &str, current_version: &str) -> Result<UpdateCheckResult> {
    let url = feed_url.trim();
    if url.is_empty() {
        return Err(BtError::InvalidArgument("更新源地址不能为空".into()));
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .user_agent("BT-Native-Updater/0.1")
        .build()?;
    let resp = client.get(url).send().await?;
    if !resp.status().is_success() {
        return Err(BtError::PanelApi(format!("检查更新失败: HTTP {}", resp.status())));
    }
    let v: serde_json::Value = resp.json().await?;
    let latest_raw = v
        .get("tag_name")
        .or_else(|| v.get("version"))
        .or_else(|| v.get("name"))
        .and_then(|x| x.as_str())
        .unwrap_or(current_version);
    let latest = latest_raw.trim().trim_start_matches(['v', 'V']).to_string();
    let release_url = v
        .get("html_url")
        .or_else(|| v.get("download_url"))
        .or_else(|| v.get("url"))
        .and_then(|x| x.as_str())
        .unwrap_or(url)
        .to_string();
    let release_notes = v
        .get("body")
        .or_else(|| v.get("notes"))
        .or_else(|| v.get("desc"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .chars()
        .take(600)
        .collect();

    Ok(UpdateCheckResult {
        current_version: current_version.to_string(),
        has_update: is_newer_version(current_version, &latest),
        latest_version: latest,
        release_url,
        release_notes,
    })
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    let parse = |s: &str| -> (u64, u64, u64) {
        let clean = s
            .trim()
            .trim_start_matches(['v', 'V'])
            .split('-')
            .next()
            .unwrap_or("");
        let mut parts = clean.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
        (
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
        )
    };
    parse(candidate) > parse(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_cleanly() {
        assert!(is_newer_version("0.1.0", "v0.2.0"));
        assert!(is_newer_version("1.9.3", "1.10.0"));
        assert!(!is_newer_version("1.2.0", "1.2.0"));
        assert!(!is_newer_version("2.0.0", "1.9.9"));
    }
}
