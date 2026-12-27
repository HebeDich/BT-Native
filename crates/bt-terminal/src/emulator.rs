//! Headless VT100 / xterm-256color terminal state machine powered by `alacritty_terminal`,
//! upgraded with full OxideTerm shell integration (OSC 133 / OSC 633 / OSC 7),
//! command block tracking & folding, visual BEL tracking, plaintext session logging,
//! scrollback search, multi-click semantic/line selection, and configurable Backspace/Delete encoding.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use alacritty_terminal::event::{Event as TermEvent, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags as CellFlags;
use alacritty_terminal::term::{Config as TermConfig, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color as AnsiColor, CursorShape, Processor};
use bt_core::{EventBus, TerminalBackspaceSeq, TerminalDeleteSeq, WorkspaceEvent};
use parking_lot::Mutex;
use uuid::Uuid;

use crate::cache::SynchronizedOutputBuffer;
use crate::logger::SessionLogger;
use crate::recorder::SessionRecorder;
use crate::semantic::{CommandBlock, SemanticSignal, SemanticTracker};

#[derive(Debug, Clone, Copy)]
pub struct GridSize {
    pub cols: usize,
    pub rows: usize,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

#[derive(Clone)]
pub struct TerminalEventProxy {
    title: Arc<Mutex<String>>,
    reply_tx: Option<tokio::sync::mpsc::UnboundedSender<Vec<u8>>>,
    bell_count: Arc<AtomicU64>,
}

impl TerminalEventProxy {
    pub fn new(reply_tx: Option<tokio::sync::mpsc::UnboundedSender<Vec<u8>>>) -> Self {
        Self {
            title: Arc::new(Mutex::new(String::new())),
            reply_tx,
            bell_count: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn title(&self) -> String {
        self.title.lock().clone()
    }

    pub fn bell_count(&self) -> u64 {
        self.bell_count.load(Ordering::Acquire)
    }
}

impl EventListener for TerminalEventProxy {
    fn send_event(&self, event: TermEvent) {
        match event {
            TermEvent::Title(t) => {
                *self.title.lock() = t;
            }
            TermEvent::ResetTitle => {
                self.title.lock().clear();
            }
            TermEvent::Bell => {
                self.bell_count.fetch_add(1, Ordering::AcqRel);
            }
            TermEvent::PtyWrite(text) => {
                if let Some(ref tx) = self.reply_tx {
                    let _ = tx.send(text.into_bytes());
                }
            }
            _ => {}
        }
    }
}

/// Snapshot of a single rendered cell extracted under lock for lock-free GPUI painting.
#[derive(Debug, Clone)]
pub struct RenderCell {
    pub col: usize,
    pub row: usize,
    pub ch: char,
    pub fg: AnsiColor,
    pub bg: AnsiColor,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikeout: bool,
    pub inverse: bool,
    pub wide: bool,
    pub wide_spacer: bool,
    pub selected: bool,
    pub search_match: bool,
    pub search_active: bool,
}

#[derive(Debug, Clone)]
pub struct RenderCursor {
    pub col: usize,
    pub row: usize,
    pub shape: CursorShape,
    pub visible: bool,
}

#[derive(Debug, Clone)]
pub struct TerminalSnapshot {
    pub cols: usize,
    pub rows: usize,
    pub display_offset: usize,
    pub history_size: usize,
    /// Monotonic absolute line number for each visible row (`0..rows`).
    pub row_abs_lines: Vec<u64>,
    /// Optional local `HHMMSS` packed timestamp recorded when each line received output.
    pub row_timestamps: Vec<Option<u32>>,
    pub command_blocks: Vec<CommandBlock>,
    pub cells: Vec<RenderCell>,
    pub cursor: RenderCursor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SearchMatchSpan {
    grid_line: i32,
    start_col: usize,
    end_col: usize,
}

#[derive(Default)]
struct SearchState {
    query: String,
    matches: Vec<SearchMatchSpan>,
    active_idx: usize,
}

/// Thread-safe headless terminal emulator combining `alacritty_terminal::Term`,
/// VT parser, optional asciicast recorder & plaintext logger, scrollback search,
/// and OxideTerm OSC 133/633/7 semantic prompt & command block tracker.
pub struct TerminalEmulator {
    session_id: Uuid,
    term: Mutex<Term<TerminalEventProxy>>,
    parser: Mutex<Processor>,
    proxy: TerminalEventProxy,
    recorder: Mutex<Option<Arc<SessionRecorder>>>,
    logger: Mutex<Option<Arc<SessionLogger>>>,
    event_bus: EventBus,
    size: Mutex<GridSize>,
    semantic: Mutex<SemanticTracker>,
    search: Mutex<SearchState>,
    sync_output: Mutex<SynchronizedOutputBuffer>,
    line_timestamps: Mutex<HashMap<u64, u32>>,
    output_bytes: AtomicU64,
    last_seen_bell: AtomicU64,
}

impl TerminalEmulator {
    pub fn new(
        session_id: Uuid,
        cols: u16,
        rows: u16,
        event_bus: EventBus,
        pty_reply_tx: Option<tokio::sync::mpsc::UnboundedSender<Vec<u8>>>,
    ) -> Self {
        Self::new_with_scrollback(session_id, cols, rows, 10_000, event_bus, pty_reply_tx)
    }

    pub fn new_with_scrollback(
        session_id: Uuid,
        cols: u16,
        rows: u16,
        scrollback: usize,
        event_bus: EventBus,
        pty_reply_tx: Option<tokio::sync::mpsc::UnboundedSender<Vec<u8>>>,
    ) -> Self {
        let size = GridSize {
            cols: (cols as usize).max(20),
            rows: (rows as usize).max(5),
        };
        let mut cfg = TermConfig::default();
        cfg.scrolling_history = scrollback.clamp(1_000, 100_000);
        let proxy = TerminalEventProxy::new(pty_reply_tx);
        let term = Term::new(cfg, &size, proxy.clone());

        Self {
            session_id,
            term: Mutex::new(term),
            parser: Mutex::new(Processor::new()),
            proxy,
            recorder: Mutex::new(None),
            logger: Mutex::new(None),
            event_bus,
            size: Mutex::new(size),
            semantic: Mutex::new(SemanticTracker::new()),
            search: Mutex::new(SearchState::default()),
            sync_output: Mutex::new(SynchronizedOutputBuffer::new(true)),
            line_timestamps: Mutex::new(HashMap::new()),
            output_bytes: AtomicU64::new(0),
            last_seen_bell: AtomicU64::new(0),
        }
    }

    pub fn set_sync_output_enabled(&self, enabled: bool) {
        self.sync_output.lock().enabled = enabled;
    }

    /// Returns true when the terminal is currently in Alternate Screen mode (`vim`, `htop`, `less`, `tmux`).
    pub fn is_alt_screen(&self) -> bool {
        self.term.lock().mode().contains(TermMode::ALT_SCREEN)
    }

    /// Returns the last `max_lines` non-empty lines from scrollback + screen for AI Assistant context.
    pub fn recent_output_text(&self, max_lines: usize) -> String {
        let term = self.term.lock();
        let grid = term.grid();
        let cols = term.columns();
        let screen_lines = term.screen_lines() as i32;
        let history = grid.history_size() as i32;
        let start_line = (-history).max(screen_lines - (max_lines.clamp(10, 300) as i32));
        let mut lines = Vec::new();
        for idx in start_line..screen_lines {
            let row = &grid[Line(idx)];
            let mut s = String::with_capacity(cols);
            for c in 0..cols {
                let cell = &row[Column(c)];
                if !cell.flags.contains(CellFlags::WIDE_CHAR_SPACER) {
                    s.push(if cell.c == '\0' { ' ' } else { cell.c });
                }
            }
            let trimmed = s.trim_end();
            if !trimmed.is_empty() {
                lines.push(trimmed.to_string());
            }
        }
        if lines.len() > max_lines {
            lines = lines.split_off(lines.len() - max_lines);
        }
        lines.join("\n")
    }

    pub fn set_recorder(&self, rec: Option<Arc<SessionRecorder>>) {
        *self.recorder.lock() = rec;
    }

    pub fn is_recording(&self) -> bool {
        self.recorder.lock().is_some()
    }

    pub fn set_logger(&self, logger: Option<Arc<SessionLogger>>) {
        *self.logger.lock() = logger;
    }

    pub fn is_logging(&self) -> bool {
        self.logger.lock().is_some()
    }

    pub fn log_path(&self) -> Option<PathBuf> {
        self.logger.lock().as_ref().map(|l| l.path().to_path_buf())
    }

    pub fn title(&self) -> String {
        self.proxy.title()
    }

    pub fn last_cwd(&self) -> String {
        self.semantic.lock().last_cwd.clone()
    }

    pub fn last_exit_code(&self) -> Option<i32> {
        self.semantic.lock().last_exit_code
    }

    pub fn command_blocks(&self) -> Vec<CommandBlock> {
        self.semantic.lock().blocks.iter().cloned().collect()
    }

    pub fn toggle_fold_block(&self, block_id: u64) -> bool {
        self.semantic.lock().toggle_fold_by_id(block_id)
    }

    pub fn toggle_fold_latest_command(&self) -> bool {
        self.semantic.lock().toggle_fold_latest()
    }

    pub fn expand_all_folds(&self) {
        self.semantic.lock().expand_all();
    }

    pub fn output_bytes_total(&self) -> u64 {
        self.output_bytes.load(Ordering::Acquire)
    }

    pub fn take_bell_rang(&self) -> bool {
        let cur = self.proxy.bell_count();
        let prev = self.last_seen_bell.swap(cur, Ordering::AcqRel);
        cur > prev
    }

    pub fn grid_size(&self) -> GridSize {
        *self.size.lock()
    }

    /// Feeds raw bytes from SSH/PTY or replay stream into `alacritty_terminal`.
    pub fn feed_bytes(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.output_bytes.fetch_add(bytes.len() as u64, Ordering::AcqRel);

        if let Some(ref rec) = *self.recorder.lock() {
            rec.record_output(bytes);
        }
        if let Some(ref log) = *self.logger.lock() {
            log.write_output(bytes);
        }

        let abs_line_before = {
            let term = self.term.lock();
            let hist = term.grid().history_size() as u64;
            let cur_line = term.grid().cursor.point.line.0.max(0) as u64;
            hist + cur_line
        };

        // Advance VT parser through DEC 2026 synchronized output frame buffer
        {
            let mut term = self.term.lock();
            let mut parser = self.parser.lock();
            let mut sync = self.sync_output.lock();
            sync.push(bytes, |ready| {
                parser.advance(&mut *term, ready);
            });
        }

        let abs_line_after = {
            let term = self.term.lock();
            let hist = term.grid().history_size() as u64;
            let cur_line = term.grid().cursor.point.line.0.max(0) as u64;
            hist + cur_line
        };

        // Record HHMMSS timestamp for newly touched lines (bounded at 4096 entries)
        {
            use chrono::Timelike;
            let now = chrono::Local::now();
            let packed = now.hour() * 10000 + now.minute() * 100 + now.second();
            let mut ts = self.line_timestamps.lock();
            if ts.len() > 4096 {
                let cutoff = abs_line_after.saturating_sub(2048);
                ts.retain(|&k, _| k >= cutoff);
            }
            for l in abs_line_before..=abs_line_after.min(abs_line_before + 64) {
                ts.entry(l).or_insert(packed);
            }
        }

        let signals = self
            .semantic
            .lock()
            .feed(bytes, abs_line_after.max(abs_line_before));

        for sig in signals {
            if let SemanticSignal::CommandFinished { exit_code } = sig {
                let cmd = self
                    .semantic
                    .lock()
                    .blocks
                    .back()
                    .map(|b| b.command_text.clone())
                    .unwrap_or_default();
                self.event_bus
                    .publish(WorkspaceEvent::SemanticCommandFinished {
                        session_id: self.session_id,
                        command: cmd,
                        exit_code,
                    });
            }
        }
    }

    /// Jumps viewport to previous (`backwards = true`) or next (`backwards = false`)
    /// shell-integrated command mark.
    pub fn navigate_command(&self, backwards: bool) -> bool {
        let (current_abs, history, rows, current_offset) = {
            let term = self.term.lock();
            let history = term.grid().history_size() as u64;
            let offset = term.grid().display_offset() as u64;
            let rows = term.screen_lines() as u64;
            // Viewport middle absolute line
            let top_abs = history.saturating_sub(offset);
            let anchor = if backwards {
                top_abs.saturating_add(1)
            } else {
                top_abs.saturating_add(rows / 2)
            };
            (anchor, history, rows, offset as i32)
        };

        let target_abs = {
            let sem = self.semantic.lock();
            if backwards {
                sem.prev_command_line(current_abs)
            } else {
                sem.next_command_line(current_abs)
            }
        };

        let Some(target) = target_abs else {
            return false;
        };

        let target_grid_line = (target as i64 - history as i64) as i32;
        let desired_offset = ((rows as i32 / 4) - target_grid_line).clamp(0, history as i32);
        let delta = desired_offset - current_offset;
        if delta != 0 {
            self.term.lock().scroll_display(Scroll::Delta(delta));
        }
        true
    }

    /// Extracts plain text of the most recent completed command block's output.
    pub fn copy_latest_command_output(&self) -> Option<String> {
        let (start_abs, end_abs) = {
            let sem = self.semantic.lock();
            let blk = sem.blocks.iter().rev().find(|b| b.finished)?;
            (blk.output_start_line?, blk.end_line?)
        };
        if end_abs <= start_abs {
            return None;
        }
        let term = self.term.lock();
        let grid = term.grid();
        let history = grid.history_size() as i64;
        let cols = term.columns();
        let screen_lines = term.screen_lines() as i32;
        let mut lines = Vec::new();
        for abs in start_abs..end_abs {
            let grid_line = (abs as i64 - history) as i32;
            if grid_line < -(history as i32) || grid_line >= screen_lines {
                continue;
            }
            let row = &grid[Line(grid_line)];
            let mut s = String::with_capacity(cols);
            for col in 0..cols {
                let cell = &row[Column(col)];
                if cell.flags.contains(CellFlags::WIDE_CHAR_SPACER) {
                    continue;
                }
                s.push(if cell.c == '\0' { ' ' } else { cell.c });
            }
            lines.push(s.trim_end().to_string());
        }
        if lines.is_empty() {
            None
        } else {
            Some(lines.join("\n"))
        }
    }

    pub fn resize(&self, cols: u16, rows: u16) -> bool {
        let new_cols = (cols as usize).max(20);
        let new_rows = (rows as usize).max(5);
        let mut sz = self.size.lock();
        if sz.cols == new_cols && sz.rows == new_rows {
            return false;
        }
        *sz = GridSize {
            cols: new_cols,
            rows: new_rows,
        };
        self.term.lock().resize(*sz);
        true
    }

    pub fn scroll_lines(&self, delta: i32) {
        self.term.lock().scroll_display(Scroll::Delta(delta));
    }

    pub fn scroll_page_up(&self) {
        self.term.lock().scroll_display(Scroll::PageUp);
    }

    pub fn scroll_page_down(&self) {
        self.term.lock().scroll_display(Scroll::PageDown);
    }

    pub fn scroll_to_top(&self) {
        self.term.lock().scroll_display(Scroll::Top);
    }

    pub fn scroll_to_bottom(&self) {
        self.term.lock().scroll_display(Scroll::Bottom);
    }

    pub fn clear_screen(&self) {
        self.feed_bytes(b"\x1b[2J\x1b[H");
    }

    /// Starts selection supporting single-click (`Simple`), double-click (`Semantic` word),
    /// and triple-click (`Lines`).
    pub fn start_selection_with_clicks(&self, col: usize, row: usize, click_count: usize) {
        let mut term = self.term.lock();
        let cols = term.columns();
        let rows = term.screen_lines();
        let clamped_col = col.min(cols.saturating_sub(1));
        let clamped_row = row.min(rows.saturating_sub(1));
        let offset = term.grid().display_offset();
        let point = Point::new(Line(clamped_row as i32 - offset as i32), Column(clamped_col));
        let sel_type = match click_count {
            2 => SelectionType::Semantic,
            n if n >= 3 => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        term.selection = Some(Selection::new(
            sel_type,
            point,
            alacritty_terminal::index::Side::Left,
        ));
    }

    pub fn start_selection(&self, col: usize, row: usize) {
        self.start_selection_with_clicks(col, row, 1);
    }

    pub fn update_selection(&self, col: usize, row: usize) {
        let mut term = self.term.lock();
        let cols = term.columns();
        let rows = term.screen_lines();
        let clamped_col = col.min(cols.saturating_sub(1));
        let clamped_row = row.min(rows.saturating_sub(1));
        let offset = term.grid().display_offset();
        let point = Point::new(Line(clamped_row as i32 - offset as i32), Column(clamped_col));
        if let Some(ref mut sel) = term.selection {
            sel.update(point, alacritty_terminal::index::Side::Right);
        }
    }

    pub fn select_all(&self) {
        let mut term = self.term.lock();
        let top = -(term.grid().history_size() as i32);
        let bottom = term.screen_lines().saturating_sub(1) as i32;
        let last_col = term.columns().saturating_sub(1);
        let mut sel = Selection::new(
            SelectionType::Lines,
            Point::new(Line(top), Column(0)),
            alacritty_terminal::index::Side::Left,
        );
        sel.update(
            Point::new(Line(bottom), Column(last_col)),
            alacritty_terminal::index::Side::Right,
        );
        term.selection = Some(sel);
    }

    pub fn clear_selection(&self) {
        self.term.lock().selection = None;
    }

    pub fn selection_text(&self) -> Option<String> {
        self.term.lock().selection_to_string()
    }

    pub fn is_app_cursor_mode(&self) -> bool {
        self.term.lock().mode().contains(TermMode::APP_CURSOR)
    }

    pub fn is_bracketed_paste(&self) -> bool {
        self.term.lock().mode().contains(TermMode::BRACKETED_PASTE)
    }

    /// Updates scrollback + viewport case-insensitive search query and returns `(current_1based, total)`.
    pub fn set_search_query(&self, query: &str) -> (usize, usize) {
        let trimmed = query.trim();
        let mut search = self.search.lock();
        search.query = trimmed.to_string();
        search.matches.clear();
        search.active_idx = 0;
        if trimmed.is_empty() {
            return (0, 0);
        }
        let needle = trimmed.to_lowercase();
        drop(search);

        let matches = self.scan_grid_matches(&needle);
        let total = matches.len();
        let active = total.saturating_sub(1);

        {
            let mut search = self.search.lock();
            search.matches = matches;
            search.active_idx = active;
        }

        if total > 0 {
            self.scroll_to_match_index(active);
            (active + 1, total)
        } else {
            (0, 0)
        }
    }

    pub fn clear_search(&self) {
        let mut search = self.search.lock();
        search.query.clear();
        search.matches.clear();
        search.active_idx = 0;
    }

    /// Steps to previous (`backwards = true`) or next (`backwards = false`) search match.
    pub fn step_search(&self, backwards: bool) -> (usize, usize) {
        let query = self.search.lock().query.clone();
        if query.is_empty() {
            return (0, 0);
        }
        let needle = query.to_lowercase();
        let matches = self.scan_grid_matches(&needle);
        let total = matches.len();
        if total == 0 {
            let mut search = self.search.lock();
            search.matches.clear();
            search.active_idx = 0;
            return (0, 0);
        }

        let next_idx = {
            let mut search = self.search.lock();
            let cur = search.active_idx.min(total - 1);
            let idx = if backwards {
                if cur == 0 { total - 1 } else { cur - 1 }
            } else {
                (cur + 1) % total
            };
            search.matches = matches;
            search.active_idx = idx;
            idx
        };

        self.scroll_to_match_index(next_idx);
        (next_idx + 1, total)
    }

    pub fn search_status(&self) -> (usize, usize) {
        let s = self.search.lock();
        if s.matches.is_empty() {
            (0, 0)
        } else {
            (s.active_idx.min(s.matches.len() - 1) + 1, s.matches.len())
        }
    }

    fn scan_grid_matches(&self, needle_lower: &str) -> Vec<SearchMatchSpan> {
        let term = self.term.lock();
        let grid = term.grid();
        let cols = term.columns();
        let screen_lines = term.screen_lines() as i32;
        let history = grid.history_size() as i32;
        let mut out = Vec::new();

        for line_idx in (-history)..screen_lines {
            let row = &grid[Line(line_idx)];
            let mut line_str = String::with_capacity(cols);
            let mut byte_to_col: Vec<(usize, usize)> = Vec::with_capacity(cols);

            for col in 0..cols {
                let cell = &row[Column(col)];
                if cell.flags.contains(CellFlags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let ch = if cell.c == '\0' { ' ' } else { cell.c };
                for lc in ch.to_lowercase() {
                    let start_b = line_str.len();
                    line_str.push(lc);
                    let width = if cell.flags.contains(CellFlags::WIDE_CHAR) {
                        2
                    } else {
                        1
                    };
                    for _ in start_b..line_str.len() {
                        byte_to_col.push((col, (col + width).min(cols)));
                    }
                }
            }

            let mut search_from = 0usize;
            while let Some(rel) = line_str[search_from..].find(needle_lower) {
                let b_start = search_from + rel;
                let b_end = b_start + needle_lower.len();
                if let (Some(&(start_col, _)), Some(&(_, end_col))) = (
                    byte_to_col.get(b_start),
                    byte_to_col.get(b_end.saturating_sub(1)),
                ) {
                    out.push(SearchMatchSpan {
                        grid_line: line_idx,
                        start_col,
                        end_col,
                    });
                }
                search_from = b_start + needle_lower.chars().next().map_or(1, char::len_utf8);
                if search_from >= line_str.len() {
                    break;
                }
            }
        }
        out
    }

    fn scroll_to_match_index(&self, idx: usize) {
        let target_line = {
            let s = self.search.lock();
            s.matches.get(idx).map(|m| m.grid_line)
        };
        let Some(grid_line) = target_line else {
            return;
        };
        let mut term = self.term.lock();
        let rows = term.screen_lines() as i32;
        let history = term.grid().history_size() as i32;
        let current_offset = term.grid().display_offset() as i32;
        let vp_line = grid_line + current_offset;
        if vp_line < 0 || vp_line >= rows {
            let desired_offset = ((rows / 2) - grid_line).clamp(0, history);
            let delta = desired_offset - current_offset;
            if delta != 0 {
                term.scroll_display(Scroll::Delta(delta));
            }
        }
    }

    /// Captures a consistent snapshot of all visible cells + cursor + command blocks for GPU rendering.
    pub fn snapshot(&self) -> TerminalSnapshot {
        let (active_span, match_cells) = {
            let s = self.search.lock();
            if s.matches.is_empty() {
                (None, HashSet::new())
            } else {
                let active = s.matches.get(s.active_idx).copied();
                let mut set = HashSet::new();
                for m in &s.matches {
                    for c in m.start_col..m.end_col {
                        set.insert((m.grid_line, c));
                    }
                }
                (active, set)
            }
        };

        let command_blocks: Vec<CommandBlock> = self.semantic.lock().blocks.iter().cloned().collect();

        let term = self.term.lock();
        let content = term.renderable_content();
        let cols = term.columns();
        let rows = term.screen_lines();
        let display_offset = content.display_offset;
        let history_size = term.grid().history_size();
        let selection = content.selection;

        let mut row_abs_lines = Vec::with_capacity(rows);
        for vp_row in 0..rows {
            let grid_line = vp_row as i64 - display_offset as i64;
            let abs = (history_size as i64 + grid_line).max(0) as u64;
            row_abs_lines.push(abs);
        }
        let row_timestamps = {
            let ts = self.line_timestamps.lock();
            row_abs_lines.iter().map(|l| ts.get(l).copied()).collect()
        };

        let mut cells = Vec::with_capacity(cols * rows);
        for indexed in content.display_iter {
            let grid_line = indexed.point.line.0;
            let vp_line = grid_line + display_offset as i32;
            if vp_line < 0 || (vp_line as usize) >= rows {
                continue;
            }
            let col = indexed.point.column.0;
            if col >= cols {
                continue;
            }
            let flags = indexed.cell.flags;
            let selected = selection.as_ref().is_some_and(|s| {
                s.contains_cell(&indexed, content.cursor.point, content.cursor.shape)
            });
            let search_match =
                !match_cells.is_empty() && match_cells.contains(&(grid_line, col));
            let search_active = active_span.is_some_and(|a| {
                a.grid_line == grid_line && col >= a.start_col && col < a.end_col
            });

            cells.push(RenderCell {
                col,
                row: vp_line as usize,
                ch: indexed.cell.c,
                fg: indexed.cell.fg,
                bg: indexed.cell.bg,
                bold: flags.contains(CellFlags::BOLD),
                dim: flags.contains(CellFlags::DIM),
                italic: flags.contains(CellFlags::ITALIC),
                underline: flags.contains(CellFlags::UNDERLINE),
                strikeout: flags.contains(CellFlags::STRIKEOUT),
                inverse: flags.contains(CellFlags::INVERSE),
                wide: flags.contains(CellFlags::WIDE_CHAR),
                wide_spacer: flags.contains(CellFlags::WIDE_CHAR_SPACER),
                selected,
                search_match,
                search_active,
            });
        }

        let cursor_vp_line = content.cursor.point.line.0 + display_offset as i32;
        let cursor_visible = content.mode.contains(TermMode::SHOW_CURSOR)
            && cursor_vp_line >= 0
            && (cursor_vp_line as usize) < rows;

        TerminalSnapshot {
            cols,
            rows,
            display_offset,
            history_size,
            row_abs_lines,
            row_timestamps,
            command_blocks,
            cells,
            cursor: RenderCursor {
                col: content.cursor.point.column.0,
                row: cursor_vp_line.max(0) as usize,
                shape: content.cursor.shape,
                visible: cursor_visible,
            },
        }
    }

    /// Reads visible screen lines as plain text.
    pub fn visible_text(&self) -> String {
        let snap = self.snapshot();
        let mut grid = vec![vec![' '; snap.cols]; snap.rows];
        for c in snap.cells {
            if !c.wide_spacer && c.row < snap.rows && c.col < snap.cols {
                grid[c.row][c.col] = c.ch;
            }
        }
        grid.into_iter()
            .map(|row| row.into_iter().collect::<String>().trim_end().to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Encodes non-character / modifier keystrokes into xterm/VT100 escape sequences
/// with OxideTerm-configurable Backspace (`DEL 0x7F` / `Ctrl+H 0x08`) and Delete (`CSI 3~` / `DEL 0x7F`).
#[allow(clippy::too_many_arguments)]
pub fn encode_special_keystroke_with_options(
    key: &str,
    key_char: Option<&str>,
    ctrl: bool,
    alt: bool,
    shift: bool,
    app_cursor: bool,
    backspace_seq: TerminalBackspaceSeq,
    delete_seq: TerminalDeleteSeq,
) -> Option<Vec<u8>> {
    if ctrl && !alt && key.len() == 1 {
        let b = key.as_bytes()[0].to_ascii_lowercase();
        if b.is_ascii_lowercase() {
            return Some(vec![b - b'a' + 1]);
        }
        match b {
            b'[' => return Some(vec![0x1b]),
            b'\\' => return Some(vec![0x1c]),
            b']' => return Some(vec![0x1d]),
            b'^' | b'6' => return Some(vec![0x1e]),
            b'_' | b'-' => return Some(vec![0x1f]),
            b' ' | b'2' | b'@' => return Some(vec![0x00]),
            _ => {}
        }
    }

    let xterm_mod = 1 + usize::from(shift) + usize::from(alt) * 2 + usize::from(ctrl) * 4;

    match key {
        "enter" => return Some(if alt { b"\x1b\r".to_vec() } else { b"\r".to_vec() }),
        "backspace" => {
            let base = match backspace_seq {
                TerminalBackspaceSeq::Del7f => 0x7f,
                TerminalBackspaceSeq::CtrlH08 => 0x08,
            };
            return Some(if ctrl {
                b"\x17".to_vec()
            } else if alt {
                vec![0x1b, base]
            } else {
                vec![base]
            });
        }
        "tab" => return Some(if shift { b"\x1b[Z".to_vec() } else { b"\t".to_vec() }),
        "escape" => return Some(b"\x1b".to_vec()),
        "up" | "down" | "right" | "left" | "home" | "end" => {
            let final_ch = match key {
                "up" => 'A',
                "down" => 'B',
                "right" => 'C',
                "left" => 'D',
                "home" => 'H',
                _ => 'F',
            };
            if xterm_mod > 1 {
                return Some(format!("\x1b[1;{xterm_mod}{final_ch}").into_bytes());
            }
            let prefix = if app_cursor { "\x1bO" } else { "\x1b[" };
            return Some(format!("{prefix}{final_ch}").into_bytes());
        }
        "pageup" => {
            return Some(if xterm_mod > 1 {
                format!("\x1b[5;{xterm_mod}~").into_bytes()
            } else {
                b"\x1b[5~".to_vec()
            });
        }
        "pagedown" => {
            return Some(if xterm_mod > 1 {
                format!("\x1b[6;{xterm_mod}~").into_bytes()
            } else {
                b"\x1b[6~".to_vec()
            });
        }
        "insert" => return Some(b"\x1b[2~".to_vec()),
        "delete" => {
            if delete_seq == TerminalDeleteSeq::Del7f && xterm_mod == 1 {
                return Some(vec![0x7f]);
            }
            return Some(if xterm_mod > 1 {
                format!("\x1b[3;{xterm_mod}~").into_bytes()
            } else {
                b"\x1b[3~".to_vec()
            });
        }
        "f1" => return Some(b"\x1bOP".to_vec()),
        "f2" => return Some(b"\x1bOQ".to_vec()),
        "f3" => return Some(b"\x1bOR".to_vec()),
        "f4" => return Some(b"\x1bOS".to_vec()),
        "f5" => return Some(b"\x1b[15~".to_vec()),
        "f6" => return Some(b"\x1b[17~".to_vec()),
        "f7" => return Some(b"\x1b[18~".to_vec()),
        "f8" => return Some(b"\x1b[19~".to_vec()),
        "f9" => return Some(b"\x1b[20~".to_vec()),
        "f10" => return Some(b"\x1b[21~".to_vec()),
        "f11" => return Some(b"\x1b[23~".to_vec()),
        "f12" => return Some(b"\x1b[24~".to_vec()),
        _ => {}
    }

    if alt && !ctrl {
        if key == "space" {
            return Some(b"\x1b ".to_vec());
        }
        if let Some(ch) = key_char.filter(|s| !s.is_empty()) {
            let mut out = vec![0x1b];
            out.extend_from_slice(ch.as_bytes());
            return Some(out);
        }
        if key.len() == 1 {
            let mut out = vec![0x1b];
            out.extend_from_slice(key.as_bytes());
            return Some(out);
        }
    }

    None
}

pub fn encode_special_keystroke(
    key: &str,
    key_char: Option<&str>,
    ctrl: bool,
    alt: bool,
    shift: bool,
    app_cursor: bool,
) -> Option<Vec<u8>> {
    encode_special_keystroke_with_options(
        key,
        key_char,
        ctrl,
        alt,
        shift,
        app_cursor,
        TerminalBackspaceSeq::Del7f,
        TerminalDeleteSeq::Csi3Tilde,
    )
}

pub fn encode_keystroke(
    key: &str,
    key_char: Option<&str>,
    ctrl: bool,
    alt: bool,
    shift: bool,
    app_cursor: bool,
) -> Option<Vec<u8>> {
    if let Some(special) = encode_special_keystroke(key, key_char, ctrl, alt, shift, app_cursor) {
        return Some(special);
    }
    if key == "space" {
        return Some(b" ".to_vec());
    }
    if let Some(ch) = key_char.filter(|s| !s.is_empty()) {
        return Some(ch.as_bytes().to_vec());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emulator_parses_ansi_colors_osc133_and_bell() {
        let bus = EventBus::new(32);
        let mut rx = bus.subscribe();
        let emu = TerminalEmulator::new(Uuid::new_v4(), 80, 24, bus, None);

        emu.feed_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07echo hi\x1b]133;C;cmdline_url=echo%20hi\x07\r\n\x1b[32mhello\x1b[0m world\x07\r\n\x1b]133;D;0\x07");
        let text = emu.visible_text();
        assert!(text.contains("hello world"));
        assert_eq!(emu.last_exit_code(), Some(0));
        assert!(emu.take_bell_rang());
        assert!(!emu.take_bell_rang());

        let evt = rx.try_recv().unwrap();
        match evt {
            WorkspaceEvent::SemanticCommandFinished { exit_code, command, .. } => {
                assert_eq!(exit_code, Some(0));
                assert_eq!(command, "echo hi");
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn encodes_configurable_backspace_and_delete() {
        assert_eq!(
            encode_special_keystroke_with_options(
                "backspace",
                None,
                false,
                false,
                false,
                false,
                TerminalBackspaceSeq::CtrlH08,
                TerminalDeleteSeq::Csi3Tilde,
            ),
            Some(vec![0x08])
        );
        assert_eq!(
            encode_special_keystroke_with_options(
                "delete",
                None,
                false,
                false,
                false,
                false,
                TerminalBackspaceSeq::Del7f,
                TerminalDeleteSeq::Del7f,
            ),
            Some(vec![0x7f])
        );
    }
}
