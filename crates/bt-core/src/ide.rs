//! OxideTerm Mini IDE Core Engine (`oxideterm-ide-core` + remote SFTP/SSH project adapter).
//!
//! Provides:
//! - Multi-encoding file decoding/encoding (UTF-8, UTF-8 BOM, UTF-16LE/BE, GBK, GB18030, Big5, Shift_JIS, EUC-KR, Windows-1252/1251)
//! - Line ending detection & conversion (LF / CRLF / CR)
//! - Fuzzy Quick Open file index (`Ctrl+P`)
//! - Project-wide content search (regex / literal, case-sensitive, glob filters) via SSH `rg`/`grep` with SFTP fallback
//! - Remote Git branch & file status detection (`M`/`A`/`?`/`D`)

use std::collections::{HashMap, HashSet};

use encoding_rs::Encoding;
use regex::{Regex, RegexBuilder, RegexSet};
use serde::{Deserialize, Serialize};

use crate::error::{BtError, Result};
use crate::ssh::{SftpClient, SshClient};

pub const MAX_EDITABLE_FILE_SIZE: usize = 5 * 1024 * 1024; // 5 MiB

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "UPPERCASE")]
pub enum LineEnding {
    #[default]
    Lf,
    CrLf,
    Cr,
}

impl LineEnding {
    pub fn label(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::CrLf => "CRLF",
            Self::Cr => "CR",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
            Self::Cr => "\r",
        }
    }

    pub fn detect(text: &str) -> Self {
        let mut crlf = 0usize;
        let mut lf = 0usize;
        let mut cr = 0usize;
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'\r' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                    crlf += 1;
                    i += 2;
                    continue;
                }
                cr += 1;
            } else if bytes[i] == b'\n' {
                lf += 1;
            }
            i += 1;
        }
        if crlf >= lf && crlf > 0 {
            Self::CrLf
        } else if lf > 0 {
            Self::Lf
        } else if cr > 0 {
            Self::Cr
        } else {
            Self::Lf
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TextFileFormat {
    pub encoding: String,
    pub has_bom: bool,
    pub line_ending: LineEnding,
}

impl Default for TextFileFormat {
    fn default() -> Self {
        Self {
            encoding: "UTF-8".into(),
            has_bom: false,
            line_ending: LineEnding::Lf,
        }
    }
}

/// Supported file encodings matching OxideTerm Mini IDE's encoding picker.
pub const SUPPORTED_FILE_ENCODINGS: &[(&str, bool)] = &[
    ("UTF-8", false),
    ("UTF-8", true),
    ("UTF-16LE", true),
    ("UTF-16BE", true),
    ("GBK", false),
    ("GB18030", false),
    ("Big5", false),
    ("Shift_JIS", false),
    ("EUC-KR", false),
    ("windows-1252", false),
    ("windows-1251", false),
];

/// Decodes raw remote file bytes into normalized LF UTF-8 text + detected `TextFileFormat`.
/// Rejects files exceeding `MAX_EDITABLE_FILE_SIZE` or containing binary NUL bytes (unless UTF-16).
pub fn decode_text_bytes(
    bytes: &[u8],
    override_encoding: Option<&str>,
) -> Result<(String, TextFileFormat)> {
    if bytes.len() > MAX_EDITABLE_FILE_SIZE {
        return Err(BtError::Sftp(format!(
            "文件过大 ({:.2} MiB)，超过编辑器 5 MiB 上限",
            bytes.len() as f64 / (1024.0 * 1024.0)
        )));
    }

    let (encoding_name, has_bom, payload) = if let Some(enc) = override_encoding {
        let bom = if enc.eq_ignore_ascii_case("UTF-8") && bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            true
        } else if enc.eq_ignore_ascii_case("UTF-16LE") && bytes.starts_with(&[0xFF, 0xFE]) {
            true
        } else if enc.eq_ignore_ascii_case("UTF-16BE") && bytes.starts_with(&[0xFE, 0xFF]) {
            true
        } else {
            false
        };
        let stripped = match (enc.to_ascii_uppercase().as_str(), bom) {
            ("UTF-8", true) => &bytes[3..],
            ("UTF-16LE", true) | ("UTF-16BE", true) => &bytes[2..],
            _ => bytes,
        };
        (enc.to_string(), bom, stripped)
    } else if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        ("UTF-8".to_string(), true, &bytes[3..])
    } else if bytes.starts_with(&[0xFF, 0xFE]) {
        ("UTF-16LE".to_string(), true, &bytes[2..])
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        ("UTF-16BE".to_string(), true, &bytes[2..])
    } else {
        // Quick binary check on the first 8 KiB
        let sample = &bytes[..bytes.len().min(8192)];
        if sample.contains(&0) {
            return Err(BtError::Sftp("检测到二进制文件，暂不支持文本编辑".into()));
        }
        if std::str::from_utf8(bytes).is_ok() {
            ("UTF-8".to_string(), false, bytes)
        } else {
            // Common legacy Chinese / East Asian fallback
            ("GB18030".to_string(), false, bytes)
        }
    };

    let raw_text = if encoding_name.eq_ignore_ascii_case("UTF-8") {
        if override_encoding.is_some() {
            String::from_utf8_lossy(payload).into_owned()
        } else {
            std::str::from_utf8(payload)
                .map(ToOwned::to_owned)
                .unwrap_or_else(|_| String::from_utf8_lossy(payload).into_owned())
        }
    } else {
        let enc = Encoding::for_label(encoding_name.as_bytes()).unwrap_or(encoding_rs::UTF_8);
        let (cow, _, _) = enc.decode(payload);
        cow.into_owned()
    };

    let line_ending = LineEnding::detect(&raw_text);
    // Normalize editor buffer to LF
    let normalized = match line_ending {
        LineEnding::Lf => raw_text,
        LineEnding::CrLf => raw_text.replace("\r\n", "\n"),
        LineEnding::Cr => raw_text.replace('\r', "\n"),
    };

    Ok((
        normalized,
        TextFileFormat {
            encoding: encoding_name,
            has_bom,
            line_ending,
        },
    ))
}

/// Encodes LF editor text back into bytes with the specified encoding, BOM, and line endings.
pub fn encode_text_bytes(text_lf: &str, format: &TextFileFormat) -> Vec<u8> {
    let normalized_lf = text_lf.replace("\r\n", "\n");
    let with_eol = match format.line_ending {
        LineEnding::Lf => normalized_lf,
        LineEnding::CrLf => normalized_lf.replace('\n', "\r\n"),
        LineEnding::Cr => normalized_lf.replace('\n', "\r"),
    };

    let upper = format.encoding.to_ascii_uppercase();
    if upper == "UTF-16LE" {
        let mut out = Vec::with_capacity(with_eol.len() * 2 + 2);
        if format.has_bom {
            out.extend_from_slice(&[0xFF, 0xFE]);
        }
        for u in with_eol.encode_utf16() {
            out.extend_from_slice(&u.to_le_bytes());
        }
        return out;
    }
    if upper == "UTF-16BE" {
        let mut out = Vec::with_capacity(with_eol.len() * 2 + 2);
        if format.has_bom {
            out.extend_from_slice(&[0xFE, 0xFF]);
        }
        for u in with_eol.encode_utf16() {
            out.extend_from_slice(&u.to_be_bytes());
        }
        return out;
    }
    if upper == "UTF-8" {
        let mut out = Vec::with_capacity(with_eol.len() + 3);
        if format.has_bom {
            out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
        }
        out.extend_from_slice(with_eol.as_bytes());
        return out;
    }

    let enc = Encoding::for_label(format.encoding.as_bytes()).unwrap_or(encoding_rs::UTF_8);
    let (cow, _, _) = enc.encode(&with_eol);
    cow.into_owned()
}

// -----------------------------------------------------------------------------
// Project Search & Glob Filtering (ported from `oxideterm-ide-core`)
// -----------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct IdeSearchQuery {
    pub root_path: String,
    pub pattern: String,
    pub regex: bool,
    pub case_sensitive: bool,
    pub include_hidden: bool,
    pub include_globs: Vec<String>,
    pub exclude_globs: Vec<String>,
    pub max_results: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IdeSearchMatch {
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub preview: String,
    pub match_start: usize,
    pub match_end: usize,
}

impl IdeSearchQuery {
    pub fn text_matcher(&self) -> Result<Regex> {
        let pat = if self.regex {
            self.pattern.clone()
        } else {
            regex::escape(&self.pattern)
        };
        RegexBuilder::new(&pat)
            .case_insensitive(!self.case_sensitive)
            .build()
            .map_err(|e| BtError::InvalidArgument(format!("搜索表达式无效: {e}")))
    }
}

impl IdeSearchMatch {
    pub fn from_line(
        path: &str,
        line_number: u32,
        line: &str,
        range: std::ops::Range<usize>,
    ) -> Self {
        let start = line[..range.start]
            .char_indices()
            .rev()
            .nth(79)
            .map_or(0, |(i, _)| i);
        let end = line[start..]
            .char_indices()
            .nth(200)
            .map_or(line.len(), |(i, _)| start + i);
        Self {
            path: path.into(),
            line: line_number,
            column: range.start as u32 + 1,
            preview: line[start..end].into(),
            match_start: range.start - start,
            match_end: range.end.min(end) - start,
        }
    }
}

pub struct SearchPaths {
    root: String,
    hidden: bool,
    includes: RegexSet,
    excludes: RegexSet,
}

impl SearchPaths {
    pub fn new(query: &IdeSearchQuery) -> Result<Self> {
        fn compile_globs(globs: &[String]) -> Result<RegexSet> {
            let patterns = globs.iter().filter(|g| !g.trim().is_empty()).map(|glob| {
                let mut pattern = String::from("^");
                if !glob.contains('/') {
                    pattern.push_str("(?:.*/)?");
                }
                let mut chars = glob.chars().peekable();
                while let Some(ch) = chars.next() {
                    match ch {
                        '*' if chars.peek() == Some(&'*') => {
                            chars.next();
                            if chars.peek() == Some(&'/') {
                                chars.next();
                                pattern.push_str("(?:.*/)?");
                            } else {
                                pattern.push_str(".*");
                            }
                        }
                        '*' => pattern.push_str("[^/]*"),
                        '?' => pattern.push_str("[^/]"),
                        other => pattern.push_str(&regex::escape(&other.to_string())),
                    }
                }
                pattern.push('$');
                pattern
            });
            RegexSet::new(patterns).map_err(|e| BtError::InvalidArgument(format!("过滤规则无效: {e}")))
        }
        Ok(Self {
            root: query.root_path.trim_end_matches('/').to_owned(),
            hidden: query.include_hidden,
            includes: compile_globs(&query.include_globs)?,
            excludes: compile_globs(&query.exclude_globs)?,
        })
    }

    pub fn allows(&self, path: &str) -> bool {
        let relative = path
            .strip_prefix(&self.root)
            .unwrap_or(path)
            .trim_start_matches('/');
        (self.hidden || !relative.split('/').any(|part| part.starts_with('.')))
            && (self.includes.is_empty() || self.includes.is_match(relative))
            && !self.excludes.is_match(relative)
    }
}

// -----------------------------------------------------------------------------
// Fuzzy Quick Open File Index (`Ctrl+P`)
// -----------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct ProjectFileIndex {
    pub root: String,
    pub files: Vec<String>,
}

impl ProjectFileIndex {
    pub fn new(root: impl Into<String>) -> Self {
        Self {
            root: root.into().trim_end_matches('/').to_string(),
            files: Vec::new(),
        }
    }

    pub fn set_files(&mut self, mut files: Vec<String>) {
        files.sort();
        files.dedup();
        self.files = files;
    }

    /// Scores and returns up to `limit` matching remote file paths for `query`.
    /// Supports filename queries (`demo.h`) and relative path queries (`src/config`).
    pub fn matches(&self, query: &str, limit: usize) -> Vec<String> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return self.files.iter().take(limit).cloned().collect();
        }
        let path_mode = q.contains('/');
        let mut scored: Vec<(i32, &String)> = Vec::new();

        for full in &self.files {
            let rel = full
                .strip_prefix(&self.root)
                .unwrap_or(full)
                .trim_start_matches('/');
            let rel_lower = rel.to_ascii_lowercase();
            let base = rel.rsplit('/').next().unwrap_or(rel);
            let base_lower = base.to_ascii_lowercase();

            let score = if path_mode {
                if rel_lower.contains(&q) {
                    200 - (rel.len() as i32).min(150)
                } else if let Some(s) = fuzzy_subsequence_score(&q, &rel_lower) {
                    s
                } else {
                    continue;
                }
            } else if base_lower == q {
                500
            } else if base_lower.starts_with(&q) {
                400 - (base.len() as i32).min(80)
            } else if base_lower.contains(&q) {
                300 - (base.len() as i32).min(80)
            } else if rel_lower.contains(&q) {
                200 - (rel.len() as i32).min(120)
            } else if let Some(s) = fuzzy_subsequence_score(&q, &base_lower) {
                100 + s
            } else if let Some(s) = fuzzy_subsequence_score(&q, &rel_lower) {
                s
            } else {
                continue;
            };

            scored.push((score, full));
        }

        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
        scored.into_iter().take(limit).map(|(_, p)| p.clone()).collect()
    }
}

fn fuzzy_subsequence_score(needle: &str, haystack: &str) -> Option<i32> {
    let mut n_chars = needle.chars();
    let mut cur = n_chars.next()?;
    let mut score = 0i32;
    let mut prev_matched = false;
    let mut prev_sep = true;

    for ch in haystack.chars() {
        if ch == cur {
            score += if prev_matched { 8 } else if prev_sep { 6 } else { 2 };
            prev_matched = true;
            match n_chars.next() {
                Some(next) => cur = next,
                None => return Some(score),
            }
        } else {
            prev_matched = false;
        }
        prev_sep = matches!(ch, '/' | '_' | '-' | '.' | ' ');
    }
    None
}

// -----------------------------------------------------------------------------
// Safe POSIX Quoting & Remote SSH/SFTP Project Operations
// -----------------------------------------------------------------------------

pub fn shell_quote_posix(s: &str) -> String {
    if s.is_empty() {
        return "''".into();
    }
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

pub async fn detect_remote_git_branch(ssh: &SshClient, root_path: &str) -> Option<String> {
    let cmd = format!(
        "git -C {} rev-parse --abbrev-ref HEAD 2>/dev/null",
        shell_quote_posix(root_path)
    );
    let (stdout, _, code) = ssh.exec(&cmd).await.ok()?;
    if code == Some(0) {
        let branch = stdout.trim();
        if !branch.is_empty() {
            return Some(branch.to_string());
        }
    }
    None
}

/// Returns relative-to-root path -> single-char git status (`M`, `A`, `?`, `D`, `R`).
pub async fn detect_remote_git_status(ssh: &SshClient, root_path: &str) -> HashMap<String, char> {
    let mut map = HashMap::new();
    let cmd = format!(
        "git -C {} status --porcelain 2>/dev/null | head -n 500",
        shell_quote_posix(root_path)
    );
    let Ok((stdout, _, Some(0))) = ssh.exec(&cmd).await else {
        return map;
    };
    let root = root_path.trim_end_matches('/');
    for line in stdout.lines() {
        if line.len() < 4 {
            continue;
        }
        let code_chars: Vec<char> = line[..2].chars().collect();
        let status_ch = if code_chars[0] == '?' || code_chars[1] == '?' {
            '?'
        } else if code_chars[1] != ' ' {
            code_chars[1]
        } else {
            code_chars[0]
        };
        let rel = line[3..].trim().trim_matches('"');
        let rel = rel.rsplit(" -> ").next().unwrap_or(rel);
        let full = if root.is_empty() {
            format!("/{rel}")
        } else {
            format!("{root}/{rel}")
        };
        map.insert(full, status_ch);
    }
    map
}

/// Fast recursive file listing for Quick Open (`Ctrl+P`) using SSH `find` with SFTP fallback.
pub async fn index_remote_project_files(
    ssh: Option<&SshClient>,
    sftp: &SftpClient,
    root_path: &str,
    include_hidden: bool,
    max_files: usize,
) -> Vec<String> {
    let root = if root_path.is_empty() { "/" } else { root_path };
    if let Some(ssh_client) = ssh {
        let prune_hidden = if include_hidden {
            ""
        } else {
            "-o -name '.*'"
        };
        let cmd = format!(
            "find {} -maxdepth 6 \\( -name .git -o -name node_modules -o -name target -o -name __pycache__ -o -name dist -o -name .venv {prune_hidden} \\) -prune -o -type f -print 2>/dev/null | head -n {}",
            shell_quote_posix(root),
            max_files
        );
        if let Ok((stdout, _, _)) = ssh_client.exec(&cmd).await {
            let files: Vec<String> = stdout
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(ToOwned::to_owned)
                .collect();
            if !files.is_empty() {
                return files;
            }
        }
    }

    // SFTP BFS fallback
    let mut out = Vec::new();
    let mut queue = std::collections::VecDeque::new();
    let mut visited = HashSet::new();
    queue.push_back((root.to_string(), 0usize));
    while let Some((dir, depth)) = queue.pop_front() {
        if out.len() >= max_files || depth > 5 || !visited.insert(dir.clone()) {
            continue;
        }
        let Ok(entries) = sftp.list_dir(&dir).await else {
            continue;
        };
        for e in entries {
            if !include_hidden && e.name.starts_with('.') {
                continue;
            }
            if matches!(
                e.name.as_str(),
                ".git" | "node_modules" | "target" | "__pycache__" | ".venv"
            ) {
                continue;
            }
            if e.is_dir {
                queue.push_back((e.full_path, depth + 1));
            } else {
                out.push(e.full_path);
                if out.len() >= max_files {
                    break;
                }
            }
        }
    }
    out
}

/// Project-wide content search (`Ctrl+Shift+F`) over SSH `rg`/`grep` with pure SFTP fallback.
pub async fn search_remote_project(
    ssh: Option<&SshClient>,
    sftp: &SftpClient,
    query: &IdeSearchQuery,
) -> Result<(Vec<IdeSearchMatch>, bool)> {
    let trimmed = query.pattern.trim();
    if trimmed.is_empty() {
        return Ok((Vec::new(), false));
    }
    let matcher = query.text_matcher()?;
    let path_filter = SearchPaths::new(query)?;
    let max_results = query.max_results.clamp(1, 500);
    let root = if query.root_path.is_empty() {
        "/"
    } else {
        query.root_path.as_str()
    };

    if let Some(ssh_client) = ssh {
        let case_flag = if query.case_sensitive { "" } else { "-i" };
        let mode_flag = if query.regex { "-E" } else { "-F" };
        let hidden_rg = if query.include_hidden { "--hidden" } else { "" };
        let rg_mode = if query.regex { "" } else { "-F" };
        let q_pat = shell_quote_posix(trimmed);
        let q_root = shell_quote_posix(root);
        let cmd = format!(
            "if command -v rg >/dev/null 2>&1; then \
             rg --no-heading --with-filename --line-number --max-columns 400 --max-count 50 {case_flag} {rg_mode} {hidden_rg} -g '!.git' -g '!node_modules' -g '!target' -- {q_pat} {q_root} 2>/dev/null | head -n {}; \
             else \
             grep -rnI {case_flag} {mode_flag} --exclude-dir=.git --exclude-dir=node_modules --exclude-dir=target -- {q_pat} {q_root} 2>/dev/null | head -n {}; \
             fi",
            max_results + 1,
            max_results + 1
        );
        if let Ok((stdout, _, _)) = ssh_client.exec(&cmd).await {
            let mut results = Vec::new();
            let mut truncated = false;
            for raw_line in stdout.lines() {
                // Parse `<path>:<line_no>:<content>`
                let Some((file_path, rest)) = raw_line.split_once(':') else {
                    continue;
                };
                let Some((line_str, text)) = rest.split_once(':') else {
                    continue;
                };
                let Ok(line_no) = line_str.parse::<u32>() else {
                    continue;
                };
                if !path_filter.allows(file_path) {
                    continue;
                }
                let range = matcher
                    .find(text)
                    .map(|m| m.range())
                    .unwrap_or(0..text.len().min(1));
                results.push(IdeSearchMatch::from_line(file_path, line_no, text, range));
                if results.len() >= max_results {
                    truncated = true;
                    break;
                }
            }
            return Ok((results, truncated));
        }
    }

    // Pure SFTP fallback (scans up to 80 small text files)
    let files = index_remote_project_files(None, sftp, root, query.include_hidden, 80).await;
    let mut results = Vec::new();
    let mut truncated = false;
    for path in files {
        if !path_filter.allows(&path) {
            continue;
        }
        let Ok(bytes) = sftp.read_file_bytes(&path).await else {
            continue;
        };
        if bytes.len() > 512 * 1024 || bytes[..bytes.len().min(1024)].contains(&0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        for (idx, line) in text.lines().enumerate() {
            if let Some(m) = matcher.find(line) {
                results.push(IdeSearchMatch::from_line(&path, (idx + 1) as u32, line, m.range()));
                if results.len() >= max_results {
                    truncated = true;
                    return Ok((results, truncated));
                }
            }
        }
    }
    Ok((results, truncated))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_decodes_utf8_bom_gbk_and_crlf() {
        let gbk_bytes = encode_text_bytes(
            "你好 OxideTerm\n第二行",
            &TextFileFormat {
                encoding: "GBK".into(),
                has_bom: false,
                line_ending: LineEnding::CrLf,
            },
        );
        let (decoded, fmt) = decode_text_bytes(&gbk_bytes, Some("GBK")).unwrap();
        assert_eq!(decoded, "你好 OxideTerm\n第二行");
        assert_eq!(fmt.line_ending, LineEnding::CrLf);

        let bom_bytes = encode_text_bytes(
            "hello\nworld",
            &TextFileFormat {
                encoding: "UTF-8".into(),
                has_bom: true,
                line_ending: LineEnding::Lf,
            },
        );
        assert!(bom_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        let (decoded2, fmt2) = decode_text_bytes(&bom_bytes, None).unwrap();
        assert_eq!(decoded2, "hello\nworld");
        assert!(fmt2.has_bom);
        assert_eq!(fmt2.encoding, "UTF-8");
    }

    #[test]
    fn fuzzy_quick_open_and_search_globs() {
        let mut idx = ProjectFileIndex::new("/srv/app");
        idx.set_files(vec![
            "/srv/app/Cargo.toml".into(),
            "/srv/app/src/main.rs".into(),
            "/srv/app/src/config/theme.rs".into(),
            "/srv/app/README.md".into(),
        ]);
        let hits = idx.matches("theme", 10);
        assert_eq!(hits[0], "/srv/app/src/config/theme.rs");
        let path_hits = idx.matches("src/cfg", 10);
        assert_eq!(path_hits[0], "/srv/app/src/config/theme.rs");

        assert_eq!(shell_quote_posix("a'b c"), "'a'\\''b c'");
    }
}
