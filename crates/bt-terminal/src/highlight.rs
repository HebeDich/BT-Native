//! OxideTerm + NyaTerm Terminal Output Semantic Highlighter & Smart Action Link Detector
//! (URLs, IPv4 addresses, `host:port` endpoints, and archive filenames).

use bt_core::{TerminalHighlightRule, parse_hex_rgb};
use gpui_kit::{Hsla, rgb};
use regex::{Regex, RegexBuilder};

#[derive(Clone, Copy, Debug)]
pub struct CellHighlightOverride {
    pub fg: Option<Hsla>,
    pub bg: Option<Hsla>,
    pub bold: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkKind {
    Url,
    Ipv4,
    HostPort,
    ArchiveFile,
}

impl LinkKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Url => "链接",
            Self::Ipv4 => "IPv4 地址",
            Self::HostPort => "主机端口",
            Self::ArchiveFile => "归档文件",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedUrl {
    pub start_col: usize,
    pub end_col: usize,
    pub url: String,
    pub kind: LinkKind,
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
    host_port_regex: Regex,
    ipv4_regex: Regex,
    archive_regex: Regex,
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

        let url_regex = Regex::new(r#"https?://[^\s<>"'`\)\]\},;]+"#).expect("valid url regex");
        let host_port_regex = Regex::new(
            r"\b(?:(?:\d{1,3}\.){3}\d{1,3}|[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?(?:\.[a-zA-Z0-9-]+)+):(?:[1-9]\d{0,4})\b",
        )
        .expect("valid host:port regex");
        let ipv4_regex = Regex::new(
            r"\b(?:(?:25[0-5]|2[0-4]\d|1?\d?\d)\.){3}(?:25[0-5]|2[0-4]\d|1?\d?\d)\b",
        )
        .expect("valid ipv4 regex");
        let archive_regex = Regex::new(
            r"(?i)\b[a-zA-Z0-9._-]+\.(?:tar\.gz|tar\.xz|tar\.bz2|tar\.zst|tgz|zip|7z|rar)\b",
        )
        .expect("valid archive regex");

        Self {
            rules: compiled,
            url_regex,
            host_port_regex,
            ipv4_regex,
            archive_regex,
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

    /// Detects clickable URLs only (backward-compatible helper).
    pub fn detect_urls(
        &self,
        line_text: &str,
        byte_to_col: &[(usize, usize)],
    ) -> Vec<DetectedUrl> {
        self.detect_action_links(line_text, byte_to_col, false)
    }

    /// Detects clickable URLs plus optional NyaTerm-style smart action links
    /// (`host:port`, `IPv4`, archive filenames), deduplicating overlapping spans.
    pub fn detect_action_links(
        &self,
        line_text: &str,
        byte_to_col: &[(usize, usize)],
        include_smart_links: bool,
    ) -> Vec<DetectedUrl> {
        let mut out: Vec<DetectedUrl> = Vec::new();

        let push_non_overlapping = |out: &mut Vec<DetectedUrl>, start_col: usize, end_col: usize, text: String, kind: LinkKind| {
            let overlaps = out
                .iter()
                .any(|existing| start_col < existing.end_col && end_col > existing.start_col);
            if !overlaps {
                out.push(DetectedUrl {
                    start_col,
                    end_col,
                    url: text,
                    kind,
                });
            }
        };

        if line_text.contains("://") {
            for m in self.url_regex.find_iter(line_text) {
                let trimmed = m.as_str().trim_end_matches(['.', ',', ':', ';', '!', '?']);
                if trimmed.is_empty() {
                    continue;
                }
                let end_byte = m.start() + trimmed.len();
                if let (Some(&(sc, _)), Some(&(_, ec))) = (
                    byte_to_col.get(m.start()),
                    byte_to_col.get(end_byte.saturating_sub(1)),
                ) {
                    push_non_overlapping(&mut out, sc, ec, trimmed.to_string(), LinkKind::Url);
                }
            }
        }

        if include_smart_links && !line_text.is_empty() {
            if line_text.contains(':') {
                for m in self.host_port_regex.find_iter(line_text) {
                    if let (Some(&(sc, _)), Some(&(_, ec))) = (
                        byte_to_col.get(m.start()),
                        byte_to_col.get(m.end().saturating_sub(1)),
                    ) {
                        push_non_overlapping(
                            &mut out,
                            sc,
                            ec,
                            m.as_str().to_string(),
                            LinkKind::HostPort,
                        );
                    }
                }
            }
            if line_text.contains('.') {
                for m in self.ipv4_regex.find_iter(line_text) {
                    if let (Some(&(sc, _)), Some(&(_, ec))) = (
                        byte_to_col.get(m.start()),
                        byte_to_col.get(m.end().saturating_sub(1)),
                    ) {
                        push_non_overlapping(
                            &mut out,
                            sc,
                            ec,
                            m.as_str().to_string(),
                            LinkKind::Ipv4,
                        );
                    }
                }
                for m in self.archive_regex.find_iter(line_text) {
                    if let (Some(&(sc, _)), Some(&(_, ec))) = (
                        byte_to_col.get(m.start()),
                        byte_to_col.get(m.end().saturating_sub(1)),
                    ) {
                        push_non_overlapping(
                            &mut out,
                            sc,
                            ec,
                            m.as_str().to_string(),
                            LinkKind::ArchiveFile,
                        );
                    }
                }
            }
        }

        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bt_core::default_terminal_highlight_rules;

    #[test]
    fn highlights_keywords_and_detects_smart_action_links() {
        let hl = OutputHighlighter::new(&default_terminal_highlight_rules());
        let text = "ERROR https://example.com/api 10.0.0.5:8080 192.168.1.9 backup.tar.gz";
        let map: Vec<(usize, usize)> = (0..text.len()).map(|i| (i, i + 1)).collect();
        let cells = hl.highlight_row(text, &map, text.len());
        assert!(cells[0].is_some());
        let links = hl.detect_action_links(text, &map, true);
        assert_eq!(links.len(), 4);
        assert_eq!(links[0].kind, LinkKind::Url);
        assert_eq!(links[1].kind, LinkKind::HostPort);
        assert_eq!(links[2].kind, LinkKind::Ipv4);
        assert_eq!(links[3].kind, LinkKind::ArchiveFile);
    }
}
