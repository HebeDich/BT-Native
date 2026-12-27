//! AI Terminal Assistant Client (Ask & Agent modes, OpenAI / DeepSeek / Anthropic / Ollama),
//! Markdown Ops Notes Tree, and Redacted Diagnostics Bundle Exporter.

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use flate2::Compression;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{BtError, Result};
use crate::models::AppSettings;
use crate::security::{CommandRiskAssessment, assess_command_risk};

// -----------------------------------------------------------------------------
// 1. AI Terminal Assistant (Ask / Agent + Structured Risk-Assessed Command Cards)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum AiProviderKind {
    #[default]
    OpenAiCompatible,
    DeepSeek,
    Anthropic,
    Ollama,
}

impl AiProviderKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::OpenAiCompatible => "OpenAI 兼容",
            Self::DeepSeek => "DeepSeek",
            Self::Anthropic => "Anthropic Claude",
            Self::Ollama => "本地 Ollama",
        }
    }

    pub fn default_base_url(self) -> &'static str {
        match self {
            Self::OpenAiCompatible => "https://api.openai.com/v1",
            Self::DeepSeek => "https://api.deepseek.com/v1",
            Self::Anthropic => "https://api.anthropic.com/v1",
            Self::Ollama => "http://127.0.0.1:11434",
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            Self::OpenAiCompatible => "gpt-4o-mini",
            Self::DeepSeek => "deepseek-chat",
            Self::Anthropic => "claude-3-5-sonnet-latest",
            Self::Ollama => "qwen2.5-coder:7b",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiConfig {
    #[serde(default)]
    pub provider: AiProviderKind,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub model: String,
    #[serde(default = "default_ai_context_lines")]
    pub terminal_output_lines: usize,
    #[serde(default = "default_ai_temp")]
    pub temperature: f32,
}

fn default_ai_context_lines() -> usize {
    60
}
fn default_ai_temp() -> f32 {
    0.2
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            provider: AiProviderKind::OpenAiCompatible,
            base_url: AiProviderKind::OpenAiCompatible.default_base_url().into(),
            api_key: String::new(),
            model: AiProviderKind::OpenAiCompatible.default_model().into(),
            terminal_output_lines: default_ai_context_lines(),
            temperature: default_ai_temp(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiCommandCard {
    pub command: String,
    pub risk: CommandRiskAssessment,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiChatMessage {
    pub id: String,
    pub role: String, // "user" | "assistant" | "system"
    pub content: String,
    pub commands: Vec<AiCommandCard>,
    pub timestamp: i64,
}

impl AiChatMessage {
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4().simple().to_string(),
            role: "user".into(),
            content: content.into(),
            commands: Vec::new(),
            timestamp: chrono::Utc::now().timestamp(),
        }
    }

    pub fn assistant(content: String) -> Self {
        let commands = extract_shell_commands_with_risk(&content);
        Self {
            id: Uuid::new_v4().simple().to_string(),
            role: "assistant".into(),
            content,
            commands,
            timestamp: chrono::Utc::now().timestamp(),
        }
    }
}

/// Extracts fenced shell/bash/sh code blocks from an AI reply and runs the deterministic
/// local risk classifier on every suggested command.
pub fn extract_shell_commands_with_risk(markdown: &str) -> Vec<AiCommandCard> {
    let mut cards = Vec::new();
    let mut in_fence = false;
    let mut fence_is_shell = false;
    let mut buf = Vec::new();

    for line in markdown.lines() {
        let trimmed = line.trim();
        if let Some(lang) = trimmed.strip_prefix("```") {
            if !in_fence {
                in_fence = true;
                let l = lang.trim().to_ascii_lowercase();
                fence_is_shell = l.is_empty()
                    || matches!(l.as_str(), "sh" | "bash" | "zsh" | "shell" | "console" | "powershell" | "ps1");
                buf.clear();
            } else {
                in_fence = false;
                if fence_is_shell {
                    let cmd = buf.join("\n").trim().to_string();
                    if !cmd.is_empty() {
                        let risk = assess_command_risk(&cmd);
                        cards.push(AiCommandCard { command: cmd, risk });
                    }
                }
                buf.clear();
            }
        } else if in_fence && fence_is_shell {
            // Strip leading `$ ` prompt prefix if model included it
            let cleaned = line.strip_prefix("$ ").unwrap_or(line);
            buf.push(cleaned);
        }
    }
    cards
}

/// Calls the configured AI provider with optional recent terminal output context.
pub async fn send_ai_chat(
    cfg: &AiConfig,
    history: &[AiChatMessage],
    terminal_context: Option<&str>,
    agent_mode: bool,
) -> Result<AiChatMessage> {
    let base = if cfg.base_url.trim().is_empty() {
        cfg.provider.default_base_url()
    } else {
        cfg.base_url.trim().trim_end_matches('/')
    };
    let model = if cfg.model.trim().is_empty() {
        cfg.provider.default_model()
    } else {
        cfg.model.trim()
    };

    if cfg.provider != AiProviderKind::Ollama && cfg.api_key.trim().is_empty() {
        return Err(BtError::InvalidArgument(
            "请先在 AI 设置中填写 API Key（本地 Ollama 无需 Key）".into(),
        ));
    }

    let mut system_prompt = if agent_mode {
        "你是嵌入在 BT-Native Linux/SSH 运维工作台中的 Agent 运维助手。请根据当前终端上下文，分步骤给出精准、最小影响面的排查与修复命令，所有可执行 Shell 命令必须放入 ```bash 代码块中，并在执行前简要说明原理和风险。默认使用简洁中文回答。".to_string()
    } else {
        "你是嵌入在 BT-Native SSH 终端工作台中的运维助手。请用简洁中文解答命令生成、报错分析与配置诊断问题，并将推荐命令放入 ```bash 代码块中以便用户一键审批执行。".to_string()
    };
    if let Some(ctx) = terminal_context {
        if !ctx.trim().is_empty() {
            system_prompt.push_str("\n\n--- 当前活动终端最近输出上下文 ---\n");
            system_prompt.push_str(ctx);
        }
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()?;

    let reply_text = match cfg.provider {
        AiProviderKind::OpenAiCompatible | AiProviderKind::DeepSeek => {
            let mut msgs = vec![serde_json::json!({ "role": "system", "content": system_prompt })];
            for m in history.iter().rev().take(16).rev() {
                msgs.push(serde_json::json!({ "role": m.role, "content": m.content }));
            }
            let url = format!("{base}/chat/completions");
            let resp = client
                .post(&url)
                .bearer_auth(cfg.api_key.trim())
                .json(&serde_json::json!({
                    "model": model,
                    "temperature": cfg.temperature,
                    "messages": msgs,
                }))
                .send()
                .await?;
            let status = resp.status();
            let val: serde_json::Value = resp.json().await?;
            if !status.is_success() {
                return Err(BtError::PanelApi(format!(
                    "AI 请求失败 (HTTP {status}): {}",
                    val["error"]["message"].as_str().unwrap_or(&val.to_string())
                )));
            }
            val["choices"][0]["message"]["content"]
                .as_str()
                .unwrap_or("")
                .to_string()
        }
        AiProviderKind::Anthropic => {
            let mut msgs = Vec::new();
            for m in history.iter().rev().take(16).rev() {
                if m.role == "user" || m.role == "assistant" {
                    msgs.push(serde_json::json!({ "role": m.role, "content": m.content }));
                }
            }
            let url = format!("{base}/messages");
            let resp = client
                .post(&url)
                .header("x-api-key", cfg.api_key.trim())
                .header("anthropic-version", "2023-06-01")
                .json(&serde_json::json!({
                    "model": model,
                    "max_tokens": 2048,
                    "system": system_prompt,
                    "messages": msgs,
                }))
                .send()
                .await?;
            let status = resp.status();
            let val: serde_json::Value = resp.json().await?;
            if !status.is_success() {
                return Err(BtError::PanelApi(format!(
                    "Claude 请求失败 (HTTP {status}): {}",
                    val["error"]["message"].as_str().unwrap_or(&val.to_string())
                )));
            }
            val["content"][0]["text"].as_str().unwrap_or("").to_string()
        }
        AiProviderKind::Ollama => {
            let mut msgs = vec![serde_json::json!({ "role": "system", "content": system_prompt })];
            for m in history.iter().rev().take(16).rev() {
                msgs.push(serde_json::json!({ "role": m.role, "content": m.content }));
            }
            let url = format!("{base}/api/chat");
            let resp = client
                .post(&url)
                .json(&serde_json::json!({
                    "model": model,
                    "stream": false,
                    "messages": msgs,
                }))
                .send()
                .await?;
            let status = resp.status();
            let val: serde_json::Value = resp.json().await?;
            if !status.is_success() {
                return Err(BtError::PanelApi(format!("Ollama 请求失败: HTTP {status}")));
            }
            val["message"]["content"].as_str().unwrap_or("").to_string()
        }
    };

    Ok(AiChatMessage::assistant(reply_text))
}

// -----------------------------------------------------------------------------
// 2. Markdown Ops Notes Tree
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsNote {
    pub id: String,
    pub title: String,
    pub folder: String,
    pub content: String,
    pub updated_at: i64,
}

impl OpsNote {
    pub fn new(title: impl Into<String>, folder: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4().simple().to_string(),
            title: title.into(),
            folder: folder.into(),
            content: "# 运维笔记\n\n- 记录排障命令、变更步骤与注意事项\n".into(),
            updated_at: chrono::Utc::now().timestamp(),
        }
    }
}

// -----------------------------------------------------------------------------
// 3. Redacted Diagnostics Bundle Exporter (`.json.gz`)
// -----------------------------------------------------------------------------

pub fn export_diagnostics_bundle(
    dest_path: &Path,
    settings: &AppSettings,
    panel_count: usize,
    ssh_host_count: usize,
    active_tab_count: usize,
    recent_status: &str,
) -> Result<usize> {
    let report = serde_json::json!({
        "app": "BT-Native",
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "exportedAt": chrono::Utc::now().to_rfc3339(),
        "counts": {
            "panels": panel_count,
            "sshHosts": ssh_host_count,
            "activeTabs": active_tab_count,
        },
        "appearance": {
            "darkMode": settings.dark_mode,
            "appThemeDark": settings.app_theme_dark,
            "appThemeLight": settings.app_theme_light,
            "uiFontSize": settings.ui_font_size,
            "uiDensity": format!("{:?}", settings.ui_density),
            "terminalFontFamily": settings.terminal_font_family,
            "terminalFontSize": settings.terminal_font_size,
            "terminalScrollback": settings.terminal_scrollback,
        },
        "securityRedacted": true,
        "lastStatus": recent_status,
    });
    let raw = serde_json::to_vec_pretty(&report)?;
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(&raw)?;
    let gz = enc.finish()?;
    if let Some(p) = dest_path.parent() {
        std::fs::create_dir_all(p)?;
    }
    std::fs::write(dest_path, &gz)?;
    Ok(gz.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::CommandRiskLevel;

    #[test]
    fn extracts_command_cards_with_risk_levels() {
        let md = "检查磁盘：\n```bash\n$ df -h\n```\n危险示例：\n```sh\nrm -rf /\n```";
        let cards = extract_shell_commands_with_risk(md);
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].command, "df -h");
        assert_eq!(cards[0].risk.level, CommandRiskLevel::Low);
        assert_eq!(cards[1].risk.level, CommandRiskLevel::Critical);
    }
}
