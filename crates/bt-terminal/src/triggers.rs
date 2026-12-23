//! OxideTerm Automated Terminal Trigger Engine.
//!
//! Scans incoming ANSI-stripped output lines against user-configured literal or regex triggers,
//! enforcing per-rule cooldowns and per-session mute overrides, and interpolating `${match}` and
//! named regex capture groups `${name}` into trigger actions.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use bt_core::{TerminalTriggerRule, TriggerAction, TriggerMatchMode};
use regex::{Captures, Regex, RegexBuilder};

#[derive(Clone, Debug)]
pub struct FiredTrigger {
    pub rule_id: String,
    pub rule_name: String,
    pub matched_text: String,
    pub action: TriggerAction,
}

struct CompiledTrigger {
    rule: TerminalTriggerRule,
    regex: Regex,
}

pub struct TriggerEngine {
    rules: Vec<CompiledTrigger>,
    last_fired: HashMap<String, Instant>,
    muted_ids: HashSet<String>,
    line_buf: String,
}

impl Default for TriggerEngine {
    fn default() -> Self {
        Self::new(&[])
    }
}

impl TriggerEngine {
    pub fn new(rules: &[TerminalTriggerRule]) -> Self {
        let compiled = compile_rules(rules);
        Self {
            rules: compiled,
            last_fired: HashMap::new(),
            muted_ids: HashSet::new(),
            line_buf: String::new(),
        }
    }

    pub fn update_rules(&mut self, rules: &[TerminalTriggerRule]) {
        self.rules = compile_rules(rules);
    }

    pub fn set_muted(&mut self, rule_id: &str, muted: bool) {
        if muted {
            self.muted_ids.insert(rule_id.to_string());
        } else {
            self.muted_ids.remove(rule_id);
        }
    }

    pub fn is_muted(&self, rule_id: &str) -> bool {
        self.muted_ids.contains(rule_id)
    }

    /// Feeds raw PTY output bytes, strips ANSI escape codes, and returns any fired triggers.
    pub fn feed(&mut self, raw: &[u8]) -> Vec<FiredTrigger> {
        if self.rules.is_empty() || raw.is_empty() {
            return Vec::new();
        }
        let clean = strip_ansi_escapes(&String::from_utf8_lossy(raw));
        let mut fired = Vec::new();

        for ch in clean.chars() {
            if ch == '\n' || ch == '\r' {
                if !self.line_buf.is_empty() {
                    let line = std::mem::take(&mut self.line_buf);
                    self.scan_line(&line, &mut fired);
                }
            } else if !ch.is_control() || ch == '\t' {
                if self.line_buf.len() < 4096 {
                    self.line_buf.push(ch);
                }
            }
        }
        // Also inspect partial prompt line (e.g. `password:` without trailing newline)
        if !self.line_buf.is_empty() {
            let snapshot = self.line_buf.clone();
            self.scan_line(&snapshot, &mut fired);
        }
        fired
    }

    fn scan_line(&mut self, line: &str, out: &mut Vec<FiredTrigger>) {
        let now = Instant::now();
        for compiled in &self.rules {
            if !compiled.rule.enabled || self.muted_ids.contains(&compiled.rule.id) {
                continue;
            }
            if let Some(prev) = self.last_fired.get(&compiled.rule.id) {
                let cooldown = Duration::from_millis(compiled.rule.cooldown_ms.max(250));
                if now.duration_since(*prev) < cooldown {
                    continue;
                }
            }
            if let Some(caps) = compiled.regex.captures(line) {
                let matched = caps.get(0).map(|m| m.as_str()).unwrap_or_default();
                if matched.is_empty() {
                    continue;
                }
                let action = interpolate_action(&compiled.rule.action, &compiled.regex, &caps);
                self.last_fired.insert(compiled.rule.id.clone(), now);
                out.push(FiredTrigger {
                    rule_id: compiled.rule.id.clone(),
                    rule_name: compiled.rule.name.clone(),
                    matched_text: matched.to_string(),
                    action,
                });
            }
        }
    }
}

fn compile_rules(rules: &[TerminalTriggerRule]) -> Vec<CompiledTrigger> {
    rules
        .iter()
        .filter(|r| !r.pattern.trim().is_empty())
        .filter_map(|r| {
            let pat = match r.mode {
                TriggerMatchMode::Literal => regex::escape(&r.pattern),
                TriggerMatchMode::Regex => r.pattern.clone(),
            };
            let regex = RegexBuilder::new(&pat)
                .case_insensitive(!r.case_sensitive)
                .build()
                .ok()?;
            Some(CompiledTrigger {
                rule: r.clone(),
                regex,
            })
        })
        .collect()
}

fn interpolate_template(template: &str, regex: &Regex, caps: &Captures<'_>) -> String {
    let mut out = template.replace(
        "${match}",
        caps.get(0).map(|m| m.as_str()).unwrap_or_default(),
    );
    for name in regex.capture_names().flatten() {
        if let Some(m) = caps.name(name) {
            out = out.replace(&format!("${{{name}}}"), m.as_str());
        }
    }
    out
}

fn interpolate_action(action: &TriggerAction, regex: &Regex, caps: &Captures<'_>) -> TriggerAction {
    match action {
        TriggerAction::SendText { text, append_enter } => TriggerAction::SendText {
            text: interpolate_template(text, regex, caps),
            append_enter: *append_enter,
        },
        TriggerAction::Notify { title, message } => TriggerAction::Notify {
            title: interpolate_template(title, regex, caps),
            message: interpolate_template(message, regex, caps),
        },
        TriggerAction::OpenUrl { url } => TriggerAction::OpenUrl {
            url: interpolate_template(url, regex, caps),
        },
    }
}

/// Strips ANSI CSI (`ESC[...m`) and OSC (`ESC]...BEL/ST`) sequences from terminal output.
pub fn strip_ansi_escapes(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'[' => {
                    i += 2;
                    while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
                        i += 1;
                    }
                    if i < bytes.len() {
                        i += 1;
                    }
                    continue;
                }
                b']' => {
                    i += 2;
                    while i < bytes.len() {
                        if bytes[i] == 0x07 {
                            i += 1;
                            break;
                        }
                        if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                            i += 2;
                            break;
                        }
                        i += 1;
                    }
                    continue;
                }
                _ => {
                    i += 2;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigger_matches_regex_captures_and_enforces_cooldown() {
        let rule = TerminalTriggerRule {
            id: "t1".into(),
            name: "Build failed".into(),
            pattern: r"BUILD FAILED: (?P<job>[A-Za-z0-9_-]+)".into(),
            mode: TriggerMatchMode::Regex,
            case_sensitive: true,
            enabled: true,
            cooldown_ms: 5000,
            action: TriggerAction::Notify {
                title: "CI Alert".into(),
                message: "Job ${job} failed (${match})".into(),
            },
        };
        let mut engine = TriggerEngine::new(&[rule]);
        let fired = engine.feed(b"\x1b[31mBUILD FAILED: web-prod\x1b[0m\r\n");
        assert_eq!(fired.len(), 1);
        match &fired[0].action {
            TriggerAction::Notify { message, .. } => {
                assert_eq!(message, "Job web-prod failed (BUILD FAILED: web-prod)");
            }
            _ => panic!("expected Notify"),
        }
        // Cooldown prevents immediate re-fire
        assert!(engine.feed(b"BUILD FAILED: web-prod\r\n").is_empty());
    }
}
