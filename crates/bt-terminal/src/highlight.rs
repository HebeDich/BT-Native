//! OxideTerm Terminal Output Semantic Highlighter & Clickable URL Detector.

use bt_core::{TerminalHighlightRule, parse_hex_rgb};
use gpui_kit::{Hsla, rgb};
use regex::{Regex, RegexBuilder};

#[derive(Clone, Copy, Debug)]
pub struct CellHighlightOverride {
    pub fg: Option<Hsla>,
    pub bg: Option<Hsla>,
    pub bold: bool,
}

#[derive(Clone, Debug)]
pub struct DetectedUrl {
    pub start_col: usize,
    pub end_col: usize,
    pub url: String,
}

struct CompiledHighlightRule {
    regex: Regex,
    fg: Option<Hsla>,
    bg: Option<Hsla>,
    bold: bool,
}

pub struct OutputHighlighter {
    rules: Vec<CompiledHighlightRule>,
    url_regex: Regex,
}

impl Default for OutputHighlighter {
    fn default() -> Self {
        Self::new(&[])
    }
}

impl OutputHighlighter {
    pub fn new(rules: &[TerminalHighlightRule]) -> Self {
        let compiled = rules
            .iter()
            .filter(|r| r.enabled && !r.pattern.trim().is_empty())
            .filter_map(|r| {
                let re = RegexBuilder::new(&r.pattern)
                    .case_insensitive(!r.case_sensitive)
                    .build()
                    .ok()?;
                let fg = parse_hex_rgb(&r.fg_hex).map(|hex| rgb(hex).into());
                let bg = parse_hex_rgb(&r.bg_hex).map(|hex| rgb(hex).into());
                Some(CompiledHighlightRule {
                    regex: re,
                    fg,
                    bg,
                    bold: r.bold,
                })
            })
            .collect();

        let url_regex =
            Regex::new(r#"https?://[^\s<>"'`\)\]\},;]+"#).expect("valid url regex");

        Self {
            rules: compiled,
            url_regex,
        }
    }

    /// Evaluates highlight rules for a single terminal row's `(line_text, byte_to_col)` map.
    pub fn highlight_row(
        &self,
        line_text: &str,
        byte_to_col: &[(usize, usize)],
        cols: usize,
    ) -> Vec<Option<CellHighlightOverride>> {
        let mut out = vec![None; cols];
        if self.rules.is_empty() || line_text.is_empty() {
            return out;
        }
        for rule in &self.rules {
            for m in rule.regex.find_iter(line_text) {
                if m.start() >= m.end() {
                    continue;
                }
                let Some(&(start_col, _)) = byte_to_col.get(m.start()) else {
                    continue;
                };
                let Some(&(_, end_col)) = byte_to_col.get(m.end().saturating_sub(1)) else {
                    continue;
                };
                for col in start_col..end_col.min(cols) {
                    if out[col].is_none() {
                        out[col] = Some(CellHighlightOverride {
                            fg: rule.fg,
                            bg: rule.bg,
                            bold: rule.bold,
                        });
                    }
                }
            }
        }
        out
    }

    /// Detects clickable `http://` / `https://` URLs on a terminal row.
    pub fn detect_urls(
        &self,
        line_text: &str,
        byte_to_col: &[(usize, usize)],
    ) -> Vec<DetectedUrl> {
        let mut urls = Vec::new();
        if !line_text.contains("://") {
            return urls;
        }
        for m in self.url_regex.find_iter(line_text) {
            let trimmed = m.as_str().trim_end_matches(['.', ',', ':', ';', '!', '?']);
            if trimmed.is_empty() {
                continue;
            }
            let end_byte = m.start() + trimmed.len();
            if let (Some(&(start_col, _)), Some(&(_, end_col))) = (
                byte_to_col.get(m.start()),
                byte_to_col.get(end_byte.saturating_sub(1)),
            ) {
                urls.push(DetectedUrl {
                    start_col,
                    end_col,
                    url: trimmed.to_string(),
                });
            }
        }
        urls
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bt_core::default_terminal_highlight_rules;

    #[test]
    fn highlights_keywords_and_detects_urls() {
        let hl = OutputHighlighter::new(&default_terminal_highlight_rules());
        let text = "ERROR connecting to https://example.com/api: OK";
        let map: Vec<(usize, usize)> = (0..text.len()).map(|i| (i, i + 1)).collect();
        let cells = hl.highlight_row(text, &map, text.len());
        assert!(cells[0].is_some()); // 'E' of ERROR
        assert!(cells[0].unwrap().bold);
        let urls = hl.detect_urls(text, &map);
        assert_eq!(urls.len(), 1);
        assert_eq!(urls[0].url, "https://example.com/api");
    }
}
