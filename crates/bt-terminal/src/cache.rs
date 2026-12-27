//! NyaTerm-inspired Terminal Performance & Assist Runtime:
//! - Bounded LRU `RowDecorationCache` keyed by row signature hash (skips regex on unchanged rows)
//! - DEC 2026 Synchronized Output (`\x1b[?2026h` .. `\x1b[?2026l`) frame buffer with 2 MiB overflow guard
//! - Presentation `TerminalVisibility` / `WorkPolicy` (background tabs skip snapshot & redraws)
//! - Fuzzy `CommandHistorySuggester` (auto-suppressed in alternate screen TUI apps)

use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use crate::highlight::{CellHighlightOverride, DetectedUrl};

// -----------------------------------------------------------------------------
// 1. Bounded Row-Signature LRU Decoration Cache
// -----------------------------------------------------------------------------

const MAX_CACHED_ROWS: usize = 256;

#[derive(Clone)]
pub struct CachedRowDecorations {
    pub highlights: Arc<[Option<CellHighlightOverride>]>,
    pub links: Arc<[DetectedUrl]>,
}

#[derive(Default)]
pub struct RowDecorationCache {
    map: HashMap<u64, CachedRowDecorations>,
    order: VecDeque<u64>,
    pub hits: u64,
    pub misses: u64,
}

impl RowDecorationCache {
    pub fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
        self.hits = 0;
        self.misses = 0;
    }

    pub fn row_key(
        row_text: &str,
        cols: usize,
        generation: u64,
        semantic_hl: bool,
        action_links: bool,
    ) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        row_text.hash(&mut h);
        cols.hash(&mut h);
        generation.hash(&mut h);
        semantic_hl.hash(&mut h);
        action_links.hash(&mut h);
        h.finish()
    }

    pub fn get_or_build(
        &mut self,
        key: u64,
        build: impl FnOnce() -> (Vec<Option<CellHighlightOverride>>, Vec<DetectedUrl>),
    ) -> CachedRowDecorations {
        if let Some(existing) = self.map.get(&key).cloned() {
            self.hits = self.hits.saturating_add(1);
            return existing;
        }
        self.misses = self.misses.saturating_add(1);
        let (hl, links) = build();
        let entry = CachedRowDecorations {
            highlights: hl.into(),
            links: links.into(),
        };
        if self.map.len() >= MAX_CACHED_ROWS {
            if let Some(oldest) = self.order.pop_front() {
                self.map.remove(&oldest);
            }
        }
        self.map.insert(key, entry.clone());
        self.order.push_back(key);
        entry
    }
}

// -----------------------------------------------------------------------------
// 2. DEC 2026 Synchronized Output Buffer (`CSI ? 2026 h` / `CSI ? 2026 l`)
// -----------------------------------------------------------------------------

const SYNC_BEGIN: &[u8] = b"\x1b[?2026h";
const SYNC_END: &[u8] = b"\x1b[?2026l";
const SYNC_MAX_PENDING_BYTES: usize = 2 * 1024 * 1024;

#[derive(Default)]
pub struct SynchronizedOutputBuffer {
    pub enabled: bool,
    active: bool,
    pending: Vec<u8>,
}

impl SynchronizedOutputBuffer {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            active: false,
            pending: Vec::new(),
        }
    }

    pub fn is_buffering(&self) -> bool {
        self.active
    }

    /// Processes incoming PTY bytes and invokes `emit` with ready-to-parse slices.
    /// Synchronized frames (`?2026h` .. `?2026l`) are emitted atomically on end or 2 MiB cap.
    pub fn push(&mut self, data: &[u8], mut emit: impl FnMut(&[u8])) {
        if !self.enabled || data.is_empty() {
            if !self.pending.is_empty() {
                let flushed = std::mem::take(&mut self.pending);
                self.active = false;
                emit(&flushed);
            }
            emit(data);
            return;
        }

        let mut slice = data;
        while !slice.is_empty() {
            if !self.active {
                if let Some(idx) = find_subslice(slice, SYNC_BEGIN) {
                    if idx > 0 {
                        emit(&slice[..idx]);
                    }
                    self.active = true;
                    slice = &slice[idx + SYNC_BEGIN.len()..];
                } else {
                    emit(slice);
                    break;
                }
            } else if let Some(idx) = find_subslice(slice, SYNC_END) {
                self.pending.extend_from_slice(&slice[..idx]);
                self.active = false;
                let flushed = std::mem::take(&mut self.pending);
                if !flushed.is_empty() {
                    emit(&flushed);
                }
                slice = &slice[idx + SYNC_END.len()..];
            } else {
                self.pending.extend_from_slice(slice);
                if self.pending.len() >= SYNC_MAX_PENDING_BYTES {
                    self.active = false;
                    let flushed = std::mem::take(&mut self.pending);
                    emit(&flushed);
                }
                break;
            }
        }
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

// -----------------------------------------------------------------------------
// 3. Visibility Work Policy (Background tabs skip snapshot & paint work)
// -----------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TerminalVisibility {
    #[default]
    VisibleActive,
    VisibleInactive,
    Background,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalWorkPolicy {
    pub parse_output: bool,
    pub surface_notify: bool,
    pub active_decorations: bool,
}

impl TerminalWorkPolicy {
    pub const fn for_visibility(vis: TerminalVisibility) -> Self {
        match vis {
            TerminalVisibility::VisibleActive => Self {
                parse_output: true,
                surface_notify: true,
                active_decorations: true,
            },
            TerminalVisibility::VisibleInactive => Self {
                parse_output: true,
                surface_notify: true,
                active_decorations: false,
            },
            TerminalVisibility::Background => Self {
                parse_output: true,
                surface_notify: false,
                active_decorations: false,
            },
        }
    }
}

// -----------------------------------------------------------------------------
// 4. Fuzzy Command History Suggester (suppressed in alternate screen TUIs)
// -----------------------------------------------------------------------------

#[derive(Default, Clone)]
pub struct CommandHistorySuggester {
    entries: VecDeque<String>,
    max_entries: usize,
}

impl CommandHistorySuggester {
    pub fn new(max_entries: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            max_entries: max_entries.max(32),
        }
    }

    pub fn record(&mut self, cmd: &str) {
        let trimmed = cmd.trim();
        if trimmed.len() < 2 || trimmed.len() > 300 || trimmed.contains('\n') {
            return;
        }
        self.entries.retain(|c| c != trimmed);
        self.entries.push_front(trimmed.to_string());
        while self.entries.len() > self.max_entries {
            self.entries.pop_back();
        }
    }

    pub fn suggest(&self, prefix: &str, limit: usize) -> Vec<String> {
        let q = prefix.trim().to_ascii_lowercase();
        if q.is_empty() {
            return self.entries.iter().take(limit).cloned().collect();
        }
        let mut prefix_hits = Vec::new();
        let mut sub_hits = Vec::new();
        for item in &self.entries {
            let low = item.to_ascii_lowercase();
            if low == q {
                continue;
            }
            if low.starts_with(&q) {
                prefix_hits.push(item.clone());
            } else if low.contains(&q) {
                sub_hits.push(item.clone());
            }
        }
        prefix_hits.extend(sub_hits);
        prefix_hits.truncate(limit);
        prefix_hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffers_dec_2026_synchronized_output_frames() {
        let mut buf = SynchronizedOutputBuffer::new(true);
        let mut chunks: Vec<Vec<u8>> = Vec::new();
        buf.push(b"before\x1b[?2026hpart1-", |c| chunks.push(c.to_vec()));
        assert_eq!(chunks, vec![b"before".to_vec()]);
        assert!(buf.is_buffering());
        buf.push(b"part2\x1b[?2026lafter", |c| chunks.push(c.to_vec()));
        assert!(!buf.is_buffering());
        assert_eq!(
            chunks,
            vec![b"before".to_vec(), b"part1-part2".to_vec(), b"after".to_vec()]
        );
    }

    #[test]
    fn caches_row_decorations_and_suggests_history() {
        let mut cache = RowDecorationCache::default();
        let k = RowDecorationCache::row_key("ERROR line", 80, 1, true, true);
        let _ = cache.get_or_build(k, || (vec![None; 80], Vec::new()));
        let _ = cache.get_or_build(k, || panic!("must hit cache"));
        assert_eq!(cache.hits, 1);
        assert_eq!(cache.misses, 1);

        let mut sug = CommandHistorySuggester::new(50);
        sug.record("docker compose up -d");
        sug.record("systemctl status nginx");
        let hits = sug.suggest("doc", 5);
        assert_eq!(hits, vec!["docker compose up -d"]);
    }
}
