//! OxideTerm Shell Integration & Semantic Command Marks (`OSC 133`, `OSC 633`, `OSC 7`).
//!
//! Tracks prompt start, command input, execution start, exit codes, CWD updates,
//! command navigation, and collapsible command output blocks.

use std::collections::VecDeque;

const MAX_COMMAND_BLOCKS: usize = 512;

#[derive(Debug, Clone)]
pub struct CommandBlock {
    pub id: u64,
    /// Monotonic line index (0 = first line ever produced in session; survives scrollback growth).
    pub prompt_line: u64,
    pub input_line: Option<u64>,
    pub output_start_line: Option<u64>,
    pub end_line: Option<u64>,
    pub command_text: String,
    pub exit_code: Option<i32>,
    pub folded: bool,
    pub finished: bool,
}

impl CommandBlock {
    pub fn hidden_output_lines(&self) -> u64 {
        let Some(out_start) = self.output_start_line else {
            return 0;
        };
        let Some(end) = self.end_line else {
            return 0;
        };
        end.saturating_sub(out_start)
    }

    pub fn can_fold(&self) -> bool {
        self.finished && self.hidden_output_lines() >= 2
    }
}

#[derive(Debug, Clone)]
pub enum SemanticSignal {
    PromptStart,
    InputStart,
    ExecStart { command: Option<String> },
    CommandFinished { exit_code: Option<i32> },
    CommandText(String),
    CwdChanged(String),
}

/// Streaming OSC scanner supporting split packets across SSH chunks.
#[derive(Default)]
pub struct SemanticTracker {
    osc_buf: Vec<u8>,
    in_osc: bool,
    prev_esc: bool,
    next_id: u64,
    pub blocks: VecDeque<CommandBlock>,
    pub last_cwd: String,
    pub last_exit_code: Option<i32>,
}

impl SemanticTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Scans `bytes` for `OSC 133`, `OSC 633`, and `OSC 7` markers, updating block state
    /// against the terminal's current monotonic `abs_line` (`history_size + cursor_line`).
    pub fn feed(&mut self, bytes: &[u8], abs_line: u64) -> Vec<SemanticSignal> {
        let mut signals = Vec::new();
        for &b in bytes {
            if self.in_osc {
                if b == 0x07 {
                    // BEL terminates OSC
                    let raw = std::mem::take(&mut self.osc_buf);
                    self.in_osc = false;
                    self.prev_esc = false;
                    if let Some(sig) = parse_osc_payload(&raw) {
                        self.apply_signal(&sig, abs_line);
                        signals.push(sig);
                    }
                    continue;
                }
                if self.prev_esc && b == b'\\' {
                    // ST (`ESC \`) terminates OSC
                    let _ = self.osc_buf.pop(); // drop trailing ESC
                    let raw = std::mem::take(&mut self.osc_buf);
                    self.in_osc = false;
                    self.prev_esc = false;
                    if let Some(sig) = parse_osc_payload(&raw) {
                        self.apply_signal(&sig, abs_line);
                        signals.push(sig);
                    }
                    continue;
                }
                if self.osc_buf.len() < 4096 {
                    self.osc_buf.push(b);
                } else {
                    // Guard against malformed unterminated OSC sequences
                    self.osc_buf.clear();
                    self.in_osc = false;
                }
                self.prev_esc = b == 0x1b;
            } else {
                if self.prev_esc && b == b']' {
                    self.in_osc = true;
                    self.osc_buf.clear();
                    self.prev_esc = false;
                } else {
                    self.prev_esc = b == 0x1b;
                }
            }
        }
        signals
    }

    fn apply_signal(&mut self, signal: &SemanticSignal, abs_line: u64) {
        match signal {
            SemanticSignal::PromptStart => {
                // Close any dangling previous block
                if let Some(prev) = self.blocks.back_mut() {
                    if !prev.finished {
                        prev.end_line = Some(abs_line);
                        prev.finished = true;
                    }
                }
                self.next_id += 1;
                self.blocks.push_back(CommandBlock {
                    id: self.next_id,
                    prompt_line: abs_line,
                    input_line: None,
                    output_start_line: None,
                    end_line: None,
                    command_text: String::new(),
                    exit_code: None,
                    folded: false,
                    finished: false,
                });
                while self.blocks.len() > MAX_COMMAND_BLOCKS {
                    self.blocks.pop_front();
                }
            }
            SemanticSignal::InputStart => {
                if let Some(cur) = self.blocks.back_mut() {
                    cur.input_line = Some(abs_line);
                }
            }
            SemanticSignal::CommandText(cmd) => {
                if let Some(cur) = self.blocks.back_mut() {
                    cur.command_text = cmd.clone();
                }
            }
            SemanticSignal::ExecStart { command } => {
                if let Some(cur) = self.blocks.back_mut() {
                    cur.output_start_line = Some(abs_line.saturating_add(1));
                    if let Some(cmd) = command {
                        if !cmd.is_empty() {
                            cur.command_text = cmd.clone();
                        }
                    }
                }
            }
            SemanticSignal::CommandFinished { exit_code } => {
                self.last_exit_code = *exit_code;
                if let Some(cur) = self.blocks.back_mut() {
                    cur.exit_code = *exit_code;
                    cur.end_line = Some(abs_line);
                    cur.finished = true;
                }
            }
            SemanticSignal::CwdChanged(cwd) => {
                if !cwd.is_empty() {
                    self.last_cwd = cwd.clone();
                }
            }
        }
    }

    pub fn toggle_fold_by_id(&mut self, id: u64) -> bool {
        if let Some(b) = self.blocks.iter_mut().find(|b| b.id == id && b.can_fold()) {
            b.folded = !b.folded;
            return true;
        }
        false
    }

    pub fn toggle_fold_latest(&mut self) -> bool {
        if let Some(b) = self.blocks.iter_mut().rev().find(|b| b.can_fold()) {
            b.folded = !b.folded;
            return true;
        }
        false
    }

    pub fn expand_all(&mut self) {
        for b in &mut self.blocks {
            b.folded = false;
        }
    }

    pub fn prev_command_line(&self, current_abs_line: u64) -> Option<u64> {
        self.blocks
            .iter()
            .rev()
            .map(|b| b.input_line.unwrap_or(b.prompt_line))
            .find(|&line| line < current_abs_line)
    }

    pub fn next_command_line(&self, current_abs_line: u64) -> Option<u64> {
        self.blocks
            .iter()
            .map(|b| b.input_line.unwrap_or(b.prompt_line))
            .find(|&line| line > current_abs_line)
    }

    pub fn block_at_line(&self, abs_line: u64) -> Option<&CommandBlock> {
        self.blocks.iter().rev().find(|b| {
            let end = b.end_line.unwrap_or(u64::MAX);
            abs_line >= b.prompt_line && abs_line <= end
        })
    }

    pub fn is_line_hidden_by_fold(&self, abs_line: u64) -> Option<&CommandBlock> {
        self.blocks.iter().find(|b| {
            if !b.folded {
                return false;
            }
            if let (Some(start), Some(end)) = (b.output_start_line, b.end_line) {
                abs_line >= start && abs_line < end
            } else {
                false
            }
        })
    }
}

fn parse_osc_payload(raw: &[u8]) -> Option<SemanticSignal> {
    let text = std::str::from_utf8(raw).ok()?;
    if let Some(rest) = text.strip_prefix("133;").or_else(|| text.strip_prefix("633;")) {
        let mut parts = rest.split(';');
        let tag = parts.next()?;
        match tag {
            "A" => {
                // Skip secondary continuation prompts (`k=s`)
                let is_secondary = parts.any(|p| p == "k=s");
                if is_secondary {
                    None
                } else {
                    Some(SemanticSignal::PromptStart)
                }
            }
            "B" => Some(SemanticSignal::InputStart),
            "C" => {
                let cmd = parts.find_map(|p| {
                    p.strip_prefix("cmdline_url=").map(percent_decode_simple)
                });
                Some(SemanticSignal::ExecStart { command: cmd })
            }
            "D" => {
                let code = parts.next().and_then(|s| s.parse::<i32>().ok());
                Some(SemanticSignal::CommandFinished { exit_code: code })
            }
            "E" => {
                let cmd = parts.next().unwrap_or_default().to_string();
                Some(SemanticSignal::CommandText(cmd))
            }
            _ => None,
        }
    } else if let Some(rest) = text.strip_prefix("7;") {
        let path = rest
            .strip_prefix("file://")
            .and_then(|tail| tail.find('/').map(|i| &tail[i..]))
            .unwrap_or(rest);
        let decoded = percent_decode_simple(path);
        if decoded.is_empty() {
            None
        } else {
            Some(SemanticSignal::CwdChanged(decoded))
        }
    } else {
        None
    }
}

fn percent_decode_simple(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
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
    fn tracks_osc133_blocks_exit_codes_cwd_and_folding() {
        let mut tracker = SemanticTracker::new();
        tracker.feed(b"\x1b]7;file://host/var/www/app%201\x07", 0);
        assert_eq!(tracker.last_cwd, "/var/www/app 1");

        tracker.feed(b"\x1b]133;A\x07prompt$ \x1b]133;B\x07ls -la", 1);
        tracker.feed(b"\x1b]133;C;cmdline_url=ls%20-la\x07", 1);
        tracker.feed(b"\x1b]133;D;0\x07", 12);

        assert_eq!(tracker.blocks.len(), 1);
        let blk = &tracker.blocks[0];
        assert_eq!(blk.command_text, "ls -la");
        assert_eq!(blk.exit_code, Some(0));
        assert!(blk.can_fold());
        assert_eq!(blk.hidden_output_lines(), 10);

        let id = blk.id;
        assert!(tracker.toggle_fold_by_id(id));
        assert!(tracker.is_line_hidden_by_fold(5).is_some());
        assert!(tracker.is_line_hidden_by_fold(1).is_none());
    }
}
