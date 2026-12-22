//! Native GPU-accelerated GPUI `TerminalView` backed by `alacritty_terminal`,
//! engineered with OxideTerm "Quiet Precision Instrument" architecture:
//! - Guaranteed installed true monospace font probe (`Cascadia Mono` / `Consolas`) + CJK fallback cascade
//! - 100% cell-locked glyph & ASCII run rendering (zero proportional drift, zero space/CJK column shift)
//! - Hardware vector box-drawing & block elements (`U+2500..=U+259F`) for crisp `htop`/`btop`/`tmux` borders
//! - Focus-aware cursor (inverse-text block when focused, hollow outline when unfocused)
//! - Full `EntityInputHandler` OS IME composition (Chinese/CJK input + inline preedit + cursor popup anchor)
//! - Multi-click selection (char / semantic word / full line), scrollback search highlight & GPU scrollbar

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use alacritty_terminal::vte::ansi::{Color as AnsiColor, CursorShape, NamedColor};
use bt_core::{EventBus, SessionTransport};
use gpui_kit::{
    App, Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, Font, FontFallbacks, FontFeatures, FontStyle, FontWeight, Hsla,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, Point, Render, ScrollDelta, ScrollEvent, SharedString,
    StrikethroughStyle, Styled, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, canvas,
    div, fill, font, point, px, rgb, size,
};
use parking_lot::Mutex;
use tokio::runtime::Handle as TokioHandle;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::emulator::{RenderCell, TerminalEmulator, encode_special_keystroke};
use crate::palette::TerminalPalette;
use crate::recorder::CastRecording;
use crate::transfer::{TransferDetector, TransferTrigger, ZMODEM_CANCEL_SEQ};

const MISSING_FONT_PROBE: &str = "__bt_missing_mono_font_probe__";

const MONO_FONT_CANDIDATES: &[&str] = &[
    "Cascadia Mono",
    "Cascadia Code",
    "JetBrains Mono",
    "Consolas",
    "Courier New",
];

/// Emitted by [`TerminalView`] whenever the SSH PTY stream triggers `trzsz` (`trz`/`tsz`)
/// or `ZMODEM` (`rz`/`sz`) in-terminal file transfer.
pub struct TransferEvent {
    pub trigger: TransferTrigger,
    /// For `trzsz` transfers, holds the hijacked server-output channel for `#CFG`/`#DATA`/`#SUCC` frames.
    pub rx: Arc<Mutex<Option<mpsc::UnboundedReceiver<Vec<u8>>>>>,
}

/// UI actions emitted from keyboard shortcuts inside [`TerminalView`] to the host workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalActionEvent {
    ToggleSearch,
    FontZoomDelta(i32),
    FontZoomReset,
}

#[derive(Clone)]
struct CellMetrics {
    cell_w: f32,
    cell_h: f32,
    origin_x: f32,
    origin_y: f32,
    cursor_col: usize,
    cursor_row: usize,
}

#[derive(Clone, Copy, PartialEq)]
struct RunStyle {
    color: Hsla,
    bold: bool,
    italic: bool,
    underline: bool,
    strikeout: bool,
}

pub struct TerminalView {
    focus_handle: FocusHandle,
    emulator: Arc<TerminalEmulator>,
    transport: Option<Arc<dyn SessionTransport>>,
    tokio_handle: TokioHandle,
    palette: TerminalPalette,
    requested_font_family: SharedString,
    resolved_font_family: Option<SharedString>,
    font_size: f32,
    metrics: Arc<Mutex<CellMetrics>>,
    selecting: bool,
    ime_marked_text: String,
    status_label: SharedString,
    dirty_flag: Arc<std::sync::atomic::AtomicBool>,
    transfer_sink: Arc<Mutex<Option<mpsc::UnboundedSender<Vec<u8>>>>>,
    pending_transfer: Arc<Mutex<Option<TransferEvent>>>,
}

impl EventEmitter<TransferEvent> for TerminalView {}
impl EventEmitter<TerminalActionEvent> for TerminalView {}

impl TerminalView {
    pub fn new(
        tokio_handle: TokioHandle,
        event_bus: EventBus,
        dark_mode: bool,
        font_family: impl Into<SharedString>,
        font_size: f32,
        cx: &mut Context<Self>,
    ) -> Self {
        let session_id = Uuid::new_v4();
        let (reply_tx, mut reply_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let emulator = Arc::new(TerminalEmulator::new(
            session_id,
            100,
            30,
            event_bus,
            Some(reply_tx),
        ));
        let dirty_flag = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let transfer_sink: Arc<Mutex<Option<mpsc::UnboundedSender<Vec<u8>>>>> =
            Arc::new(Mutex::new(None));
        let pending_transfer: Arc<Mutex<Option<TransferEvent>>> = Arc::new(Mutex::new(None));

        let requested: SharedString = font_family.into();
        let resolved = Some(resolve_installed_mono_font(&requested, cx));

        // Forward terminal DA1/DSR query responses (`TermEvent::PtyWrite`) back to transport
        cx.spawn(async move |this, cx| {
            while let Ok(reply_bytes) = reply_rx.try_recv() {
                let _ = this.update(cx, |v, _| v.send_bytes(reply_bytes));
            }
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let mut batch = Vec::new();
                while let Ok(b) = reply_rx.try_recv() {
                    batch.push(b);
                }
                let alive = this.update(cx, |v, _| {
                    for b in batch {
                        v.send_bytes(b);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        // Lightweight 60Hz dirty-check poller that only notifies GPUI when new terminal bytes
        // or in-terminal transfer triggers arrived.
        let dirty_poll = dirty_flag.clone();
        let pending_poll = pending_transfer.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let maybe_ev = pending_poll.lock().take();
                let is_dirty = dirty_poll.swap(false, std::sync::atomic::Ordering::AcqRel);
                if is_dirty || maybe_ev.is_some() {
                    let res = this.update(cx, |_view, cx| {
                        if let Some(ev) = maybe_ev {
                            cx.emit(ev);
                        }
                        if is_dirty {
                            cx.notify();
                        }
                    });
                    if res.is_err() {
                        break;
                    }
                }
            }
        })
        .detach();

        Self {
            focus_handle: cx.focus_handle(),
            emulator,
            transport: None,
            tokio_handle,
            palette: if dark_mode {
                TerminalPalette::oxide_dark()
            } else {
                TerminalPalette::paper_light()
            },
            requested_font_family: requested,
            resolved_font_family: resolved,
            font_size: font_size.clamp(10.0, 28.0),
            metrics: Arc::new(Mutex::new(CellMetrics {
                cell_w: 8.0,
                cell_h: 20.0,
                origin_x: 0.0,
                origin_y: 0.0,
                cursor_col: 0,
                cursor_row: 0,
            })),
            selecting: false,
            ime_marked_text: String::new(),
            status_label: "Disconnected".into(),
            dirty_flag,
            transfer_sink,
            pending_transfer,
        }
    }

    /// Releases the `trzsz` protocol hijack so normal terminal output resumes.
    pub fn finish_transfer(&self) {
        *self.transfer_sink.lock() = None;
    }

    pub fn transport(&self) -> Option<Arc<dyn SessionTransport>> {
        self.transport.clone()
    }

    pub fn emulator(&self) -> Arc<TerminalEmulator> {
        self.emulator.clone()
    }

    pub fn resolved_font_family(&self) -> SharedString {
        self.resolved_font_family
            .clone()
            .unwrap_or_else(|| self.requested_font_family.clone())
    }

    pub fn font_size(&self) -> f32 {
        self.font_size
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
    }

    pub fn set_dark_mode(&mut self, dark: bool, cx: &mut Context<Self>) {
        self.palette = if dark {
            TerminalPalette::oxide_dark()
        } else {
            TerminalPalette::paper_light()
        };
        cx.notify();
    }

    pub fn set_font(
        &mut self,
        family: impl Into<SharedString>,
        size_px: f32,
        cx: &mut Context<Self>,
    ) {
        let req: SharedString = family.into();
        self.resolved_font_family = Some(resolve_installed_mono_font(&req, cx));
        self.requested_font_family = req;
        self.font_size = size_px.clamp(10.0, 28.0);
        cx.notify();
    }

    pub fn status_label(&self) -> SharedString {
        self.status_label.clone()
    }

    /// Writes local informational text directly into the terminal screen (e.g. connect banner).
    pub fn write_local_banner(&mut self, text: &str, cx: &mut Context<Self>) {
        self.emulator.feed_bytes(text.as_bytes());
        self.dirty_flag
            .store(true, std::sync::atomic::Ordering::Release);
        cx.notify();
    }

    /// Attaches any `SessionTransport` (SSH, Local PTY, Docker, Mosh...) and starts pumping output.
    pub fn attach_transport(&mut self, transport: Arc<dyn SessionTransport>, cx: &mut Context<Self>) {
        let label = format!("Connected: {}", transport.metadata().host_label);
        self.status_label = label.into();
        let mut rx = transport.subscribe_output();
        let emu = self.emulator.clone();
        let dirty = self.dirty_flag.clone();
        let sink = self.transfer_sink.clone();
        let pending = self.pending_transfer.clone();
        let sz = emu.grid_size();
        let t_resize = transport.clone();

        self.tokio_handle.spawn(async move {
            let _ = t_resize.resize(sz.cols as u16, sz.rows as u16).await;
            let mut detector = TransferDetector::new();
            while let Ok(chunk) = rx.recv().await {
                if let Some(tx) = sink.lock().clone() {
                    if tx.send(chunk).is_ok() {
                        continue;
                    } else {
                        *sink.lock() = None;
                        continue;
                    }
                }

                if let Some(trigger) = detector.feed(&chunk) {
                    match &trigger {
                        TransferTrigger::TrzszUpload { .. }
                        | TransferTrigger::TrzszDownload { .. } => {
                            let (tx, transfer_rx) = mpsc::unbounded_channel();
                            *sink.lock() = Some(tx);
                            *pending.lock() = Some(TransferEvent {
                                trigger,
                                rx: Arc::new(Mutex::new(Some(transfer_rx))),
                            });
                            dirty.store(true, std::sync::atomic::Ordering::Release);
                            continue;
                        }
                        TransferTrigger::ZmodemUpload | TransferTrigger::ZmodemDownload => {
                            let _ = t_resize.write_input(ZMODEM_CANCEL_SEQ).await;
                            *pending.lock() = Some(TransferEvent {
                                trigger,
                                rx: Arc::new(Mutex::new(None)),
                            });
                            dirty.store(true, std::sync::atomic::Ordering::Release);
                            continue;
                        }
                    }
                }

                emu.feed_bytes(&chunk);
                dirty.store(true, std::sync::atomic::Ordering::Release);
            }
            emu.feed_bytes(b"\r\n\x1b[33m[Session closed]\x1b[0m\r\n");
            dirty.store(true, std::sync::atomic::Ordering::Release);
        });

        self.transport = Some(transport);
        cx.notify();
    }

    /// Sends raw bytes to the attached transport (used by keyboard input & quick-command snippets).
    pub fn send_bytes(&self, bytes: Vec<u8>) {
        if let Some(ref t) = self.transport {
            let t = t.clone();
            self.tokio_handle.spawn(async move {
                let _ = t.write_input(&bytes).await;
            });
        }
    }

    /// Sends pasted text respecting `BRACKETED_PASTE` (`\x1b[200~...\x1b[201~`).
    pub fn send_paste_text(&self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.emulator.scroll_to_bottom();
        if self.emulator.is_bracketed_paste() {
            let mut wrapped = Vec::with_capacity(text.len() + 12);
            wrapped.extend_from_slice(b"\x1b[200~");
            wrapped.extend_from_slice(text.as_bytes());
            wrapped.extend_from_slice(b"\x1b[201~");
            self.send_bytes(wrapped);
        } else {
            // Normalize CRLF -> CR when pasting directly into raw shell
            let normalized = text.replace("\r\n", "\r");
            self.send_bytes(normalized.into_bytes());
        }
    }

    /// Plays back a recorded asciicast session inside this GPU terminal view.
    pub fn play_recording(&mut self, recording: CastRecording, speed: f64, cx: &mut Context<Self>) {
        self.status_label = format!(
            "Replay ({:.1}s, {} frames)",
            recording.duration_secs(),
            recording.frames.len()
        )
        .into();
        self.emulator.clear_screen();
        self.emulator
            .resize(recording.header.width.max(40), recording.header.height.max(12));
        let emu = self.emulator.clone();
        let dirty = self.dirty_flag.clone();
        let rate = speed.clamp(0.25, 16.0);

        self.tokio_handle.spawn(async move {
            let mut prev = 0.0f64;
            for frame in recording.frames {
                let dt = ((frame.time_secs - prev).max(0.0) / rate).min(2.0);
                prev = frame.time_secs;
                if dt > 0.002 {
                    tokio::time::sleep(Duration::from_secs_f64(dt)).await;
                }
                emu.feed_bytes(frame.data.as_bytes());
                dirty.store(true, std::sync::atomic::Ordering::Release);
            }
            emu.feed_bytes(b"\r\n\x1b[36m[Playback finished]\x1b[0m\r\n");
            dirty.store(true, std::sync::atomic::Ordering::Release);
        });
        cx.notify();
    }

    fn pixel_to_cell(&self, pos: Point<Pixels>) -> (usize, usize) {
        let m = self.metrics.lock();
        let x = (f32::from(pos.x) - m.origin_x).max(0.0);
        let y = (f32::from(pos.y) - m.origin_y).max(0.0);
        let col = (x / m.cell_w.max(1.0)).floor() as usize;
        let row = (y / m.cell_h.max(1.0)).floor() as usize;
        (col, row)
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let mods = &ks.modifiers;
        let key = ks.key.as_str();
        let ctrl_or_cmd = mods.control || mods.platform;

        // Search inside terminal: Ctrl+Shift+F
        if ctrl_or_cmd && mods.shift && key.eq_ignore_ascii_case("f") {
            cx.stop_propagation();
            cx.emit(TerminalActionEvent::ToggleSearch);
            return;
        }

        // Select All: Ctrl+Shift+A
        if ctrl_or_cmd && mods.shift && key.eq_ignore_ascii_case("a") {
            cx.stop_propagation();
            self.emulator.select_all();
            cx.notify();
            return;
        }

        // Font Zoom shortcuts: Ctrl+= / Ctrl++ / Ctrl+- / Ctrl+0
        if ctrl_or_cmd && !mods.alt {
            if key == "=" || key == "+" {
                cx.stop_propagation();
                cx.emit(TerminalActionEvent::FontZoomDelta(1));
                return;
            }
            if key == "-" {
                cx.stop_propagation();
                cx.emit(TerminalActionEvent::FontZoomDelta(-1));
                return;
            }
            if key == "0" {
                cx.stop_propagation();
                cx.emit(TerminalActionEvent::FontZoomReset);
                return;
            }
        }

        // Scrollback navigation: Shift+PageUp / Shift+PageDown / Shift+Home / Shift+End
        if mods.shift && !ctrl_or_cmd && !mods.alt {
            match key {
                "pageup" => {
                    cx.stop_propagation();
                    self.emulator.scroll_page_up();
                    cx.notify();
                    return;
                }
                "pagedown" => {
                    cx.stop_propagation();
                    self.emulator.scroll_page_down();
                    cx.notify();
                    return;
                }
                "home" => {
                    cx.stop_propagation();
                    self.emulator.scroll_to_top();
                    cx.notify();
                    return;
                }
                "end" => {
                    cx.stop_propagation();
                    self.emulator.scroll_to_bottom();
                    cx.notify();
                    return;
                }
                "insert" => {
                    cx.stop_propagation();
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.send_paste_text(&text);
                    }
                    return;
                }
                _ => {}
            }
        }

        // Copy: Ctrl+Shift+C (or Ctrl+C when selection is non-empty)
        if ctrl_or_cmd && key.eq_ignore_ascii_case("c") {
            if let Some(selected) = self.emulator.selection_text().filter(|s| !s.is_empty()) {
                cx.stop_propagation();
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
                self.emulator.clear_selection();
                cx.notify();
                return;
            }
            if mods.shift {
                cx.stop_propagation();
                return;
            }
        }

        // Paste: Ctrl+Shift+V or Ctrl+V
        if ctrl_or_cmd && key.eq_ignore_ascii_case("v") {
            cx.stop_propagation();
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                self.send_paste_text(&text);
            }
            return;
        }

        // Special VT keys & Ctrl/Alt combinations (printable chars without Ctrl/Alt go through EntityInputHandler / IME)
        let app_cursor = self.emulator.is_app_cursor_mode();
        if let Some(seq) = encode_special_keystroke(
            key,
            ks.key_char.as_deref(),
            mods.control,
            mods.alt,
            mods.shift,
            app_cursor,
        ) {
            cx.stop_propagation();
            self.emulator.clear_selection();
            self.emulator.scroll_to_bottom();
            self.send_bytes(seq);
        }
    }

    fn handle_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        if event.button == MouseButton::Left {
            let (col, row) = self.pixel_to_cell(event.position);
            self.emulator
                .start_selection_with_clicks(col, row, event.click_count);
            self.selecting = event.click_count <= 1;
            cx.notify();
        } else if event.button == MouseButton::Right {
            // Classic OxideTerm / SSH client right-click: copy active selection, otherwise paste
            if let Some(sel) = self.emulator.selection_text().filter(|s| !s.is_empty()) {
                cx.write_to_clipboard(ClipboardItem::new_string(sel));
                self.emulator.clear_selection();
                cx.notify();
            } else if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                self.send_paste_text(&text);
            }
        }
    }

    fn handle_mouse_move(&mut self, event: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && event.pressed_button == Some(MouseButton::Left) {
            let (col, row) = self.pixel_to_cell(event.position);
            self.emulator.update_selection(col, row);
            cx.notify();
        }
    }

    fn handle_mouse_up(&mut self, _event: &MouseUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        self.selecting = false;
    }

    fn handle_scroll(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let delta_lines = match event.delta {
            ScrollDelta::Lines(p) => (p.y * 3.0).round() as i32,
            ScrollDelta::Pixels(p) => (f32::from(p.y) / 18.0).round() as i32,
        };
        if delta_lines != 0 {
            self.emulator.scroll_lines(delta_lines);
            cx.notify();
        }
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        _range: Range<usize>,
        _adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        Some(self.ime_marked_text.clone())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let len = self.ime_marked_text.encode_utf16().count();
        Some(UTF16Selection {
            range: len..len,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        if self.ime_marked_text.is_empty() {
            None
        } else {
            Some(0..self.ime_marked_text.encode_utf16().count())
        }
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.ime_marked_text.is_empty() {
            self.ime_marked_text.clear();
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ime_marked_text.clear();
        if !text.is_empty() {
            self.emulator.clear_selection();
            self.emulator.scroll_to_bottom();
            self.send_bytes(text.as_bytes().to_vec());
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ime_marked_text = new_text.to_string();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let m = self.metrics.lock();
        let x = m.origin_x + (m.cursor_col as f32) * m.cell_w;
        let y = m.origin_y + (m.cursor_row as f32) * m.cell_h;
        Some(Bounds {
            origin: point(
                px(x.max(f32::from(element_bounds.origin.x))),
                px(y.max(f32::from(element_bounds.origin.y))),
            ),
            size: size(px(m.cell_w), px(m.cell_h)),
        })
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(0)
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.resolved_font_family.is_none() {
            self.resolved_font_family =
                Some(resolve_installed_mono_font(&self.requested_font_family, cx));
        }

        let entity = cx.entity();
        let focus_handle = self.focus_handle.clone();
        let is_focused = self.focus_handle.is_focused(window);
        let ime_preedit = self.ime_marked_text.clone();
        let emu = self.emulator.clone();
        let transport = self.transport.clone();
        let tokio_handle = self.tokio_handle.clone();
        let palette = self.palette.clone();
        let palette_pre = palette.clone();
        let font_family = self.resolved_font_family();
        let font_family_pre = font_family.clone();
        let font_size = self.font_size;
        let metrics_arc = self.metrics.clone();
        let metrics_paint = self.metrics.clone();
        let bg = palette.background;

        div()
            .id("bt-terminal-surface")
            .size_full()
            .bg(bg)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::handle_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::handle_mouse_down))
            .on_mouse_move(cx.listener(Self::handle_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::handle_mouse_up))
            .on_scroll(cx.listener(Self::handle_scroll))
            .child(
                canvas(
                    move |bounds: Bounds<Pixels>, window: &mut Window, _cx: &mut App| {
                        let pad_x = 10.0f32;
                        let pad_y = 8.0f32;
                        let base_font = make_terminal_font(font_family_pre.clone(), false, false);
                        let measure_run = TextRun {
                            len: 8,
                            font: base_font,
                            color: palette_pre.foreground,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        // Average across 8 monospace characters and snap to crisp pixel pitch
                        let shaped_sample = window.text_system().shape_line(
                            "00000000".into(),
                            px(font_size),
                            &[measure_run],
                            None,
                        );
                        let raw_cell_w = f32::from(shaped_sample.width) / 8.0;
                        let cell_w = raw_cell_w.round().max((font_size * 0.55).round()).max(6.0);
                        let cell_h = (font_size * 1.42).round().max(font_size + 4.0);

                        // Leave 8px on the right for the overlay scrollbar
                        let avail_w =
                            (f32::from(bounds.size.width) - pad_x * 2.0 - 6.0).max(cell_w * 20.0);
                        let avail_h =
                            (f32::from(bounds.size.height) - pad_y * 2.0).max(cell_h * 4.0);
                        let target_cols = ((avail_w / cell_w).floor() as u16).clamp(20, 400);
                        let target_rows = ((avail_h / cell_h).floor() as u16).clamp(4, 200);

                        if emu.resize(target_cols, target_rows) {
                            if let Some(ref t) = transport {
                                let t = t.clone();
                                tokio_handle.spawn(async move {
                                    let _ = t.resize(target_cols, target_rows).await;
                                });
                            }
                        }

                        let snap = emu.snapshot();
                        {
                            let mut m = metrics_arc.lock();
                            m.cell_w = cell_w;
                            m.cell_h = cell_h;
                            m.origin_x = f32::from(bounds.origin.x) + pad_x;
                            m.origin_y = f32::from(bounds.origin.y) + pad_y;
                            m.cursor_col = snap.cursor.col;
                            m.cursor_row = snap.cursor.row;
                        }

                        (cell_w, cell_h, pad_x, pad_y, snap)
                    },
                    move |bounds: Bounds<Pixels>,
                          (cell_w, cell_h, pad_x, pad_y, snap),
                          window: &mut Window,
                          cx: &mut App| {
                        // Register OS text / IME input handler on this surface
                        window.handle_input(
                            &focus_handle,
                            ElementInputHandler::new(bounds, entity.clone()),
                            cx,
                        );

                        // 1. Paint solid Oxide terminal background
                        window.paint_quad(fill(bounds, palette.background));

                        let origin_x = f32::from(bounds.origin.x) + pad_x;
                        let origin_y = f32::from(bounds.origin.y) + pad_y;

                        // Subtle active prompt row guide when focused at live bottom
                        if is_focused
                            && snap.display_offset == 0
                            && snap.cursor.visible
                            && snap.cursor.row < snap.rows
                        {
                            let row_guide = Bounds {
                                origin: point(
                                    bounds.origin.x,
                                    px(origin_y + (snap.cursor.row as f32) * cell_h),
                                ),
                                size: size(bounds.size.width, px(cell_h)),
                            };
                            window.paint_quad(fill(row_guide, palette.cursor.opacity(0.045)));
                        }

                        // Bucket cells per visible row
                        let mut rows: Vec<Vec<&RenderCell>> = vec![Vec::new(); snap.rows];
                        for cell in &snap.cells {
                            if cell.row < snap.rows {
                                rows[cell.row].push(cell);
                            }
                        }

                        let mut cursor_under_cell: Option<RenderCell> = None;
                        let search_match_bg: Hsla = rgb(0xeab308).into();
                        let search_active_bg: Hsla = rgb(0xf97316).into();
                        let search_fg: Hsla = rgb(0x111317).into();

                        for (row_idx, row_cells) in rows.iter_mut().enumerate() {
                            if row_cells.is_empty() {
                                continue;
                            }
                            row_cells.sort_by_key(|c| c.col);
                            let y = origin_y + (row_idx as f32) * cell_h;

                            // Pass A: Cell backgrounds, search highlights & selection quads
                            for cell in row_cells.iter() {
                                if cell.wide_spacer {
                                    continue;
                                }
                                if is_focused
                                    && snap.cursor.visible
                                    && snap.cursor.shape == CursorShape::Block
                                    && cell.row == snap.cursor.row
                                    && cell.col == snap.cursor.col
                                {
                                    cursor_under_cell = Some((*cell).clone());
                                }

                                let (mut fg_c, mut bg_c) = (cell.fg, cell.bg);
                                if cell.inverse {
                                    std::mem::swap(&mut fg_c, &mut bg_c);
                                }
                                let _ = fg_c;
                                let width_cols = if cell.wide { 2.0 } else { 1.0 };
                                let cell_bounds = Bounds {
                                    origin: point(px(origin_x + (cell.col as f32) * cell_w), px(y)),
                                    size: size(px(cell_w * width_cols), px(cell_h)),
                                };

                                if cell.search_active {
                                    window.paint_quad(fill(cell_bounds, search_active_bg));
                                } else if cell.search_match {
                                    window.paint_quad(fill(cell_bounds, search_match_bg.opacity(0.45)));
                                } else if cell.selected {
                                    window.paint_quad(fill(cell_bounds, palette.selection_bg));
                                } else if bg_c != AnsiColor::Named(NamedColor::Background) {
                                    window.paint_quad(fill(cell_bounds, palette.resolve(bg_c)));
                                }
                            }

                            // Pass B: Cell-locked foreground glyphs & hardware box-drawing
                            let mut run_start_col: Option<usize> = None;
                            let mut run_end_col: usize = 0;
                            let mut run_text = String::new();
                            let mut run_style: Option<RunStyle> = None;

                            let flush_ascii_run = |start_col: &mut Option<usize>,
                                                   text: &mut String,
                                                   style: &mut Option<RunStyle>,
                                                   window: &mut Window,
                                                   cx: &mut App| {
                                if let (Some(sc), Some(st)) = (start_col.take(), style.take()) {
                                    if !text.is_empty() {
                                        let run = build_text_run(
                                            text.len(),
                                            &font_family,
                                            st.color,
                                            st.bold,
                                            st.italic,
                                            st.underline,
                                            st.strikeout,
                                        );
                                        let shaped = window.text_system().shape_line(
                                            std::mem::take(text).into(),
                                            px(font_size),
                                            &[run],
                                            Some(px(cell_w)),
                                        );
                                        let _ = shaped.paint(
                                            point(px(origin_x + (sc as f32) * cell_w), px(y)),
                                            px(cell_h),
                                            TextAlign::Left,
                                            None,
                                            window,
                                            cx,
                                        );
                                    } else {
                                        text.clear();
                                    }
                                }
                            };

                            for cell in row_cells.iter() {
                                if cell.wide_spacer {
                                    continue;
                                }
                                let ch = cell.ch;
                                if ch == '\0' || ch == ' ' {
                                    // Still draw underline/strikeout on styled spaces if present
                                    if cell.underline || cell.strikeout {
                                        flush_ascii_run(
                                            &mut run_start_col,
                                            &mut run_text,
                                            &mut run_style,
                                            window,
                                            cx,
                                        );
                                        let fg_hsla = resolve_cell_fg(cell, &palette, search_fg);
                                        paint_cell_decorations(
                                            window,
                                            origin_x + (cell.col as f32) * cell_w,
                                            y,
                                            cell_w,
                                            cell_h,
                                            fg_hsla,
                                            cell.underline,
                                            cell.strikeout,
                                        );
                                    }
                                    continue;
                                }

                                let fg_hsla = resolve_cell_fg(cell, &palette, search_fg);

                                // 1) Pixel-perfect vector Box Drawing & Block Elements (`U+2500..=U+259F`)
                                if ('\u{2500}'..='\u{259F}').contains(&ch)
                                    && paint_box_or_block_glyph(
                                        window,
                                        ch,
                                        origin_x + (cell.col as f32) * cell_w,
                                        y,
                                        cell_w,
                                        cell_h,
                                        fg_hsla,
                                    )
                                {
                                    flush_ascii_run(
                                        &mut run_start_col,
                                        &mut run_text,
                                        &mut run_style,
                                        window,
                                        cx,
                                    );
                                    continue;
                                }

                                // 2) Contiguous printable ASCII single-width run (`'!'..='~'`)
                                if !cell.wide && ('!'..='~').contains(&ch) {
                                    let st = RunStyle {
                                        color: fg_hsla,
                                        bold: cell.bold,
                                        italic: cell.italic,
                                        underline: cell.underline,
                                        strikeout: cell.strikeout,
                                    };
                                    if run_start_col.is_some()
                                        && cell.col == run_end_col
                                        && run_style == Some(st)
                                    {
                                        run_text.push(ch);
                                        run_end_col = cell.col + 1;
                                    } else {
                                        flush_ascii_run(
                                            &mut run_start_col,
                                            &mut run_text,
                                            &mut run_style,
                                            window,
                                            cx,
                                        );
                                        run_start_col = Some(cell.col);
                                        run_end_col = cell.col + 1;
                                        run_style = Some(st);
                                        run_text.push(ch);
                                    }
                                } else {
                                    // 3) CJK wide char / Unicode symbol: anchored strictly inside its own 1x or 2x cell box
                                    flush_ascii_run(
                                        &mut run_start_col,
                                        &mut run_text,
                                        &mut run_style,
                                        window,
                                        cx,
                                    );
                                    let slot_w = cell_w * if cell.wide { 2.0 } else { 1.0 };
                                    let mut buf = [0u8; 4];
                                    let s = ch.encode_utf8(&mut buf);
                                    let run = build_text_run(
                                        s.len(),
                                        &font_family,
                                        fg_hsla,
                                        cell.bold,
                                        cell.italic,
                                        cell.underline,
                                        cell.strikeout,
                                    );
                                    let shaped = window.text_system().shape_line(
                                        SharedString::from(s.to_string()),
                                        px(font_size),
                                        &[run],
                                        None,
                                    );
                                    let glyph_w = f32::from(shaped.width);
                                    let x_offset = ((slot_w - glyph_w) * 0.5).max(0.0);
                                    let _ = shaped.paint(
                                        point(
                                            px(origin_x + (cell.col as f32) * cell_w + x_offset),
                                            px(y),
                                        ),
                                        px(cell_h),
                                        TextAlign::Left,
                                        None,
                                        window,
                                        cx,
                                    );
                                }
                            }

                            flush_ascii_run(
                                &mut run_start_col,
                                &mut run_text,
                                &mut run_style,
                                window,
                                cx,
                            );
                        }

                        // 3. Paint Focus-Aware OxideTerm Cursor
                        if snap.cursor.visible && snap.cursor.row < snap.rows {
                            let cx_px = origin_x + (snap.cursor.col as f32) * cell_w;
                            let cy_px = origin_y + (snap.cursor.row as f32) * cell_h;
                            let cur_w = if cursor_under_cell.as_ref().is_some_and(|c| c.wide) {
                                cell_w * 2.0
                            } else {
                                cell_w
                            };

                            if !is_focused {
                                // Unfocused: crisp 1px hollow outline box
                                paint_rect_outline(
                                    window,
                                    cx_px,
                                    cy_px,
                                    cur_w,
                                    cell_h,
                                    1.0,
                                    palette.cursor.opacity(0.85),
                                );
                            } else {
                                match snap.cursor.shape {
                                    CursorShape::Underline => {
                                        window.paint_quad(fill(
                                            Bounds {
                                                origin: point(px(cx_px), px(cy_px + cell_h - 2.0)),
                                                size: size(px(cur_w), px(2.0)),
                                            },
                                            palette.cursor,
                                        ));
                                    }
                                    CursorShape::Beam => {
                                        window.paint_quad(fill(
                                            Bounds {
                                                origin: point(px(cx_px), px(cy_px)),
                                                size: size(px(2.0), px(cell_h)),
                                            },
                                            palette.cursor,
                                        ));
                                    }
                                    _ => {
                                        window.paint_quad(fill(
                                            Bounds {
                                                origin: point(px(cx_px), px(cy_px)),
                                                size: size(px(cur_w), px(cell_h)),
                                            },
                                            palette.cursor,
                                        ));
                                        // Redraw character underneath block cursor in inverse background color
                                        if let Some(under) = cursor_under_cell {
                                            if under.ch != '\0' && under.ch != ' ' {
                                                let mut buf = [0u8; 4];
                                                let s = under.ch.encode_utf8(&mut buf);
                                                let run = build_text_run(
                                                    s.len(),
                                                    &font_family,
                                                    palette.background,
                                                    true,
                                                    under.italic,
                                                    false,
                                                    false,
                                                );
                                                let shaped = window.text_system().shape_line(
                                                    SharedString::from(s.to_string()),
                                                    px(font_size),
                                                    &[run],
                                                    None,
                                                );
                                                let x_off =
                                                    ((cur_w - f32::from(shaped.width)) * 0.5).max(0.0);
                                                let _ = shaped.paint(
                                                    point(px(cx_px + x_off), px(cy_px)),
                                                    px(cell_h),
                                                    TextAlign::Left,
                                                    None,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }
                                    }
                                }
                            }

                            // 4. Inline IME Composition Preedit Box at Cursor
                            if !ime_preedit.is_empty() {
                                let run = build_text_run(
                                    ime_preedit.len(),
                                    &font_family,
                                    palette.foreground,
                                    false,
                                    false,
                                    true,
                                    false,
                                );
                                let shaped = window.text_system().shape_line(
                                    SharedString::from(ime_preedit.clone()),
                                    px(font_size),
                                    &[run],
                                    None,
                                );
                                let pre_w = f32::from(shaped.width) + 8.0;
                                let pre_bounds = Bounds {
                                    origin: point(px(cx_px), px(cy_px)),
                                    size: size(px(pre_w), px(cell_h)),
                                };
                                window.paint_quad(fill(pre_bounds, palette.background));
                                paint_rect_outline(
                                    window,
                                    cx_px,
                                    cy_px,
                                    pre_w,
                                    cell_h,
                                    1.0,
                                    palette.cursor,
                                );
                                let _ = shaped.paint(
                                    point(px(cx_px + 4.0), px(cy_px)),
                                    px(cell_h),
                                    TextAlign::Left,
                                    None,
                                    window,
                                    cx,
                                );
                            }
                        }

                        // 5. Minimal GPU Scrollbar Thumb & Scrollback Indicator
                        if snap.history_size > 0 {
                            let total_lines = (snap.history_size + snap.rows).max(1) as f32;
                            let track_h = (f32::from(bounds.size.height) - 8.0).max(24.0);
                            let thumb_h =
                                ((snap.rows as f32 / total_lines) * track_h).clamp(20.0, track_h);
                            let max_scroll = snap.history_size as f32;
                            let ratio_from_top =
                                ((max_scroll - snap.display_offset as f32) / max_scroll)
                                    .clamp(0.0, 1.0);
                            let thumb_y = f32::from(bounds.origin.y)
                                + 4.0
                                + ratio_from_top * (track_h - thumb_h);
                            let thumb_x =
                                f32::from(bounds.origin.x) + f32::from(bounds.size.width) - 6.0;
                            let alpha = if snap.display_offset > 0 { 0.55 } else { 0.22 };
                            window.paint_quad(fill(
                                Bounds {
                                    origin: point(px(thumb_x), px(thumb_y)),
                                    size: size(px(4.0), px(thumb_h)),
                                },
                                palette.foreground.opacity(alpha),
                            ));
                        }

                        let _ = &metrics_paint;
                    },
                )
                .size_full(),
            )
    }
}

/// Probes whether `requested` is actually installed in DirectWrite / CoreText / Fontconfig;
/// if missing (e.g. `"JetBrains Mono"` on stock Windows), automatically selects `"Cascadia Mono"`
/// or `"Consolas"` so terminal rendering NEVER falls back to a proportional UI font.
pub fn resolve_installed_mono_font(requested: &str, cx: &App) -> SharedString {
    let ts = cx.text_system();
    let missing_id = ts.resolve_font(&font(MISSING_FONT_PROBE));

    let req_trimmed = requested.trim();
    if !req_trimmed.is_empty() && ts.resolve_font(&font(req_trimmed.to_string())) != missing_id {
        return req_trimmed.to_string().into();
    }

    for &candidate in MONO_FONT_CANDIDATES {
        if ts.resolve_font(&font(candidate)) != missing_id {
            return candidate.into();
        }
    }

    cx.global::<gpui_kit::component::theme::Theme>()
        .mono_font_family
        .clone()
}

fn terminal_font_fallbacks() -> FontFallbacks {
    #[cfg(target_os = "windows")]
    {
        FontFallbacks::from_fonts(vec![
            "Microsoft YaHei UI".into(),
            "SimSun".into(),
            "Segoe UI Symbol".into(),
            "Segoe UI Emoji".into(),
        ])
    }
    #[cfg(target_os = "macos")]
    {
        FontFallbacks::from_fonts(vec![
            "PingFang SC".into(),
            "Apple Symbols".into(),
            "Apple Color Emoji".into(),
        ])
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        FontFallbacks::from_fonts(vec![
            "Noto Sans CJK SC".into(),
            "DejaVu Sans Mono".into(),
            "Noto Color Emoji".into(),
        ])
    }
}

fn make_terminal_font(family: SharedString, bold: bool, italic: bool) -> Font {
    Font {
        family,
        features: FontFeatures::default(),
        fallbacks: Some(terminal_font_fallbacks()),
        weight: if bold {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        },
        style: if italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
    }
}

fn build_text_run(
    byte_len: usize,
    family: &SharedString,
    color: Hsla,
    bold: bool,
    italic: bool,
    underline: bool,
    strikeout: bool,
) -> TextRun {
    TextRun {
        len: byte_len,
        font: make_terminal_font(family.clone(), bold, italic),
        color,
        background_color: None,
        underline: underline.then_some(UnderlineStyle {
            thickness: px(1.0),
            color: Some(color),
            wavy: false,
        }),
        strikethrough: strikeout.then_some(StrikethroughStyle {
            thickness: px(1.0),
            color: Some(color),
        }),
    }
}

fn resolve_cell_fg(cell: &RenderCell, palette: &TerminalPalette, search_fg: Hsla) -> Hsla {
    if cell.search_active {
        return search_fg;
    }
    let fg_c = if cell.inverse { cell.bg } else { cell.fg };
    let base = palette.resolve(fg_c);
    if cell.dim {
        base.opacity(0.62)
    } else {
        base
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_cell_decorations(
    window: &mut Window,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    color: Hsla,
    underline: bool,
    strikeout: bool,
) {
    if underline {
        window.paint_quad(fill(
            Bounds {
                origin: point(px(x), px(y + h - 2.0)),
                size: size(px(w), px(1.0)),
            },
            color,
        ));
    }
    if strikeout {
        window.paint_quad(fill(
            Bounds {
                origin: point(px(x), px(y + (h * 0.5).floor())),
                size: size(px(w), px(1.0)),
            },
            color,
        ));
    }
}

fn paint_rect_outline(
    window: &mut Window,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    t: f32,
    color: Hsla,
) {
    // Top
    window.paint_quad(fill(
        Bounds {
            origin: point(px(x), px(y)),
            size: size(px(w), px(t)),
        },
        color,
    ));
    // Bottom
    window.paint_quad(fill(
        Bounds {
            origin: point(px(x), px(y + h - t)),
            size: size(px(w), px(t)),
        },
        color,
    ));
    // Left
    window.paint_quad(fill(
        Bounds {
            origin: point(px(x), px(y + t)),
            size: size(px(t), px((h - t * 2.0).max(0.0))),
        },
        color,
    ));
    // Right
    window.paint_quad(fill(
        Bounds {
            origin: point(px(x + w - t), px(y + t)),
            size: size(px(t), px((h - t * 2.0).max(0.0))),
        },
        color,
    ));
}

/// Hardware pixel-aligned box-drawing and block element renderer (`U+2500..=U+259F`)
/// so TUI apps (`htop`, `btop`, `tmux`, `mc`, `dialog`) render seamless lines at any font size.
fn paint_box_or_block_glyph(
    window: &mut Window,
    ch: char,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    color: Hsla,
) -> bool {
    let mid_x = x + (w * 0.5).floor();
    let mid_y = y + (h * 0.5).floor();
    let light = 1.0f32;
    let heavy = 2.0f32;

    let hline = |window: &mut Window, x0: f32, x1: f32, th: f32| {
        window.paint_quad(fill(
            Bounds {
                origin: point(px(x0), px(mid_y - (th * 0.5).floor())),
                size: size(px((x1 - x0).max(1.0)), px(th)),
            },
            color,
        ));
    };
    let vline = |window: &mut Window, y0: f32, y1: f32, th: f32| {
        window.paint_quad(fill(
            Bounds {
                origin: point(px(mid_x - (th * 0.5).floor()), px(y0)),
                size: size(px(th), px((y1 - y0).max(1.0))),
            },
            color,
        ));
    };

    match ch {
        // Horizontal & Vertical lines
        '─' | '╌' | '┄' | '┈' | '═' => hline(window, x, x + w, if ch == '═' { heavy } else { light }),
        '━' => hline(window, x, x + w, heavy),
        '│' | '╎' | '┆' | '┊' | '║' => vline(window, y, y + h, if ch == '║' { heavy } else { light }),
        '┃' => vline(window, y, y + h, heavy),

        // Corners
        '┌' | '╭' | '╔' => {
            let th = if ch == '╔' { heavy } else { light };
            hline(window, mid_x, x + w, th);
            vline(window, mid_y, y + h, th);
        }
        '┏' => {
            hline(window, mid_x, x + w, heavy);
            vline(window, mid_y, y + h, heavy);
        }
        '┐' | '╮' | '╗' => {
            let th = if ch == '╗' { heavy } else { light };
            hline(window, x, mid_x + th, th);
            vline(window, mid_y, y + h, th);
        }
        '┓' => {
            hline(window, x, mid_x + heavy, heavy);
            vline(window, mid_y, y + h, heavy);
        }
        '└' | '╰' | '╚' => {
            let th = if ch == '╚' { heavy } else { light };
            hline(window, mid_x, x + w, th);
            vline(window, y, mid_y + th, th);
        }
        '┗' => {
            hline(window, mid_x, x + w, heavy);
            vline(window, y, mid_y + heavy, heavy);
        }
        '┘' | '╯' | '╝' => {
            let th = if ch == '╝' { heavy } else { light };
            hline(window, x, mid_x + th, th);
            vline(window, y, mid_y + th, th);
        }
        '┛' => {
            hline(window, x, mid_x + heavy, heavy);
            vline(window, y, mid_y + heavy, heavy);
        }

        // Tees & Crosses
        '├' | '╠' => {
            let th = if ch == '╠' { heavy } else { light };
            vline(window, y, y + h, th);
            hline(window, mid_x, x + w, th);
        }
        '┣' => {
            vline(window, y, y + h, heavy);
            hline(window, mid_x, x + w, heavy);
        }
        '┤' | '╣' => {
            let th = if ch == '╣' { heavy } else { light };
            vline(window, y, y + h, th);
            hline(window, x, mid_x + th, th);
        }
        '┫' => {
            vline(window, y, y + h, heavy);
            hline(window, x, mid_x + heavy, heavy);
        }
        '┬' | '╦' => {
            let th = if ch == '╦' { heavy } else { light };
            hline(window, x, x + w, th);
            vline(window, mid_y, y + h, th);
        }
        '┳' => {
            hline(window, x, x + w, heavy);
            vline(window, mid_y, y + h, heavy);
        }
        '┴' | '╩' => {
            let th = if ch == '╩' { heavy } else { light };
            hline(window, x, x + w, th);
            vline(window, y, mid_y + th, th);
        }
        '┻' => {
            hline(window, x, x + w, heavy);
            vline(window, y, mid_y + heavy, heavy);
        }
        '┼' | '╬' => {
            let th = if ch == '╬' { heavy } else { light };
            hline(window, x, x + w, th);
            vline(window, y, y + h, th);
        }
        '╋' => {
            hline(window, x, x + w, heavy);
            vline(window, y, y + h, heavy);
        }

        // Block Elements (used heavily by `btop`, `htop`, progress bars & TUI sparklines)
        '█' => window.paint_quad(fill(
            Bounds {
                origin: point(px(x), px(y)),
                size: size(px(w), px(h)),
            },
            color,
        )),
        '▀' => window.paint_quad(fill(
            Bounds {
                origin: point(px(x), px(y)),
                size: size(px(w), px((h * 0.5).ceil())),
            },
            color,
        )),
        '▄' => {
            let half = (h * 0.5).floor();
            window.paint_quad(fill(
                Bounds {
                    origin: point(px(x), px(y + half)),
                    size: size(px(w), px(h - half)),
                },
                color,
            ));
        }
        '▌' => window.paint_quad(fill(
            Bounds {
                origin: point(px(x), px(y)),
                size: size(px((w * 0.5).ceil()), px(h)),
            },
            color,
        )),
        '▐' => {
            let half = (w * 0.5).floor();
            window.paint_quad(fill(
                Bounds {
                    origin: point(px(x + half), px(y)),
                    size: size(px(w - half), px(h)),
                },
                color,
            ));
        }
        '▁'..='▇' => {
            let step = ((ch as u32) - ('▁' as u32) + 1) as f32 / 8.0;
            let bar_h = (h * step).max(1.0);
            window.paint_quad(fill(
                Bounds {
                    origin: point(px(x), px(y + h - bar_h)),
                    size: size(px(w), px(bar_h)),
                },
                color,
            ));
        }
        '\u{2589}'..='\u{258F}' => {
            let eighths = 7u32.saturating_sub((ch as u32) - ('\u{2589}' as u32)).max(1);
            let bar_w = (w * (eighths as f32 / 8.0)).clamp(1.0, w);
            window.paint_quad(fill(
                Bounds {
                    origin: point(px(x), px(y)),
                    size: size(px(bar_w), px(h)),
                },
                color,
            ));
        }
        '░' => window.paint_quad(fill(
            Bounds {
                origin: point(px(x), px(y)),
                size: size(px(w), px(h)),
            },
            color.opacity(0.25),
        )),
        '▒' => window.paint_quad(fill(
            Bounds {
                origin: point(px(x), px(y)),
                size: size(px(w), px(h)),
            },
            color.opacity(0.50),
        )),
        '▓' => window.paint_quad(fill(
            Bounds {
                origin: point(px(x), px(y)),
                size: size(px(w), px(h)),
            },
            color.opacity(0.75),
        )),
        _ => return false,
    }
    true
}
