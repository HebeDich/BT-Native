//! Native GPU-accelerated GPUI `TerminalView` powered by `alacritty_terminal` & OxideTerm engine:
//! - All 33 built-in OxideTerm palettes + custom themes
//! - Configurable Font Family, CJK Fallback, Weight, Size, Line Height, Letter Spacing, Padding
//! - Block / Underline / Beam cursor with 530ms blink & focus-aware hollow outline
//! - Hardware vector Box Drawing & Block Elements (`U+2500..=U+259F`)
//! - Shell Integration Command Marks gutter (`OSC 133`/`633`) with collapsible output blocks
//! - Live Semantic Output Highlighting (ERROR/WARN/OK/IPv4 + custom regex rules)
//! - Automated Terminal Triggers engine (regex/literal + capture interpolation + cooldowns)
//! - Clickable URLs (`http://`/`https://`) with hover underline & configurable modifier click
//! - Visual BEL pulse, optional Optical Bloom & CRT scanlines
//! - Paste Protection (Edit Before Paste), Clipboard Image Paste, Right-Click Modes & Broadcast Sync

use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::vte::ansi::{Color as AnsiColor, CursorShape, NamedColor};
use bt_core::{
    AppSettings, EventBus, SessionTransport, TerminalBackspaceSeq, TerminalBellStyle,
    TerminalCursorStyle, TerminalDeleteSeq, TerminalRightClickAction,
};
use gpui_kit::{
    App, Bounds, ClipboardEntry, ClipboardItem, Context, ElementInputHandler, EntityInputHandler,
    EventEmitter, FocusHandle, Focusable, Font, FontFallbacks, FontFeatures, FontStyle, FontWeight,
    Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render, ScrollDelta, ScrollEvent,
    SharedString, StrikethroughStyle, Styled, TextAlign, TextRun, UTF16Selection, UnderlineStyle,
    Window, canvas, div, fill, font, point, px, rgb, size,
};
use parking_lot::Mutex;
use tokio::runtime::Handle as TokioHandle;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::cache::{RowDecorationCache, TerminalVisibility, TerminalWorkPolicy};
use crate::emulator::{RenderCell, TerminalEmulator, encode_special_keystroke_with_options};
use crate::highlight::{DetectedUrl, LinkKind, OutputHighlighter};
use crate::palette::TerminalPalette;
use crate::recorder::CastRecording;
use crate::transfer::{TransferDetector, TransferTrigger, ZMODEM_CANCEL_SEQ};
use crate::triggers::{FiredTrigger, TriggerEngine};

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
    pub rx: Arc<Mutex<Option<mpsc::UnboundedReceiver<Vec<u8>>>>>,
}

/// Rich UI & OxideTerm actions emitted from [`TerminalView`] to the host workspace.
#[derive(Debug, Clone)]
pub enum TerminalActionEvent {
    ToggleSearch,
    FontZoomDelta(i32),
    FontZoomReset,
    Focused,
    NewOutput,
    BellRang,
    BroadcastInput(Vec<u8>),
    RequestEditBeforePaste(String),
    RequestImagePaste(Vec<u8>),
    RequestContextMenu {
        x: f32,
        y: f32,
        hovered_url: Option<String>,
        has_selection: bool,
    },
    ActionLinkClicked {
        kind: LinkKind,
        value: String,
    },
    TriggerFired(FiredTrigger),
}

#[derive(Clone)]
struct CellMetrics {
    cell_w: f32,
    cell_h: f32,
    origin_x: f32,
    origin_y: f32,
    gutter_w: f32,
    cursor_col: usize,
    cursor_row: usize,
    row_urls: Vec<Vec<DetectedUrl>>,
    row_fold_block_ids: Vec<Option<u64>>,
}

#[derive(Clone, Copy, PartialEq)]
struct RunStyle {
    color: Hsla,
    bold: bool,
    italic: bool,
    underline: bool,
    strikeout: bool,
}

#[derive(Clone)]
pub struct TerminalViewOptions {
    pub palette: TerminalPalette,
    pub font_family: SharedString,
    pub cjk_font_family: SharedString,
    pub font_weight: u16,
    pub font_size: f32,
    pub line_height: f32,
    pub letter_spacing: f32,
    pub padding_x: f32,
    pub padding_y: f32,
    pub cursor_style: TerminalCursorStyle,
    pub cursor_blink: bool,
    pub bell_style: TerminalBellStyle,
    pub optical_bloom: bool,
    pub crt_effect: bool,
    pub command_marks: bool,
    pub command_folding: bool,
    pub paste_protection: bool,
    pub smart_copy: bool,
    pub copy_on_select: bool,
    pub middle_click_paste: bool,
    pub right_click_action: TerminalRightClickAction,
    pub link_require_modifier: bool,
    pub backspace_seq: TerminalBackspaceSeq,
    pub delete_seq: TerminalDeleteSeq,
    pub semantic_highlight: bool,
    pub show_gutter_line_numbers: bool,
    pub show_gutter_timestamps: bool,
    pub action_links: bool,
    pub autocomplete: bool,
    pub sync_output: bool,
    pub large_output_guard: bool,
}

impl TerminalViewOptions {
    pub fn from_settings(settings: &AppSettings) -> Self {
        let tokens = settings.resolve_theme_tokens();
        let theme_name = bt_core::theme_display_name(
            settings.active_terminal_theme_id(),
            &settings.custom_themes,
        );
        Self {
            palette: TerminalPalette::from_oxide_theme(theme_name, &tokens.terminal),
            font_family: settings.terminal_font_family.clone().into(),
            cjk_font_family: settings.terminal_cjk_font_family.clone().into(),
            font_weight: settings.terminal_font_weight.clamp(300, 700),
            font_size: settings.terminal_font_size.clamp(10.0, 28.0),
            line_height: settings.terminal_line_height.clamp(1.0, 2.0),
            letter_spacing: settings.terminal_letter_spacing.clamp(-1.0, 4.0),
            padding_x: settings.terminal_padding_x.clamp(0.0, 32.0),
            padding_y: settings.terminal_padding_y.clamp(0.0, 32.0),
            cursor_style: settings.terminal_cursor_style,
            cursor_blink: settings.terminal_cursor_blink,
            bell_style: settings.terminal_bell_style,
            optical_bloom: settings.terminal_optical_bloom,
            crt_effect: settings.terminal_crt_effect,
            command_marks: settings.terminal_command_marks,
            command_folding: settings.terminal_command_folding,
            paste_protection: settings.terminal_paste_protection,
            smart_copy: settings.terminal_smart_copy,
            copy_on_select: settings.terminal_copy_on_select,
            middle_click_paste: settings.terminal_middle_click_paste,
            right_click_action: settings.terminal_right_click_action,
            link_require_modifier: settings.terminal_link_require_modifier,
            backspace_seq: settings.terminal_backspace_seq,
            delete_seq: settings.terminal_delete_seq,
            semantic_highlight: settings.terminal_semantic_highlight,
            show_gutter_line_numbers: settings.terminal_show_gutter_line_numbers,
            show_gutter_timestamps: settings.terminal_show_gutter_timestamps,
            action_links: settings.terminal_action_links,
            autocomplete: settings.terminal_autocomplete,
            sync_output: settings.terminal_sync_output,
            large_output_guard: settings.terminal_large_output_guard,
        }
    }
}

pub struct TerminalView {
    focus_handle: FocusHandle,
    emulator: Arc<TerminalEmulator>,
    transport: Option<Arc<dyn SessionTransport>>,
    tokio_handle: TokioHandle,
    opts: TerminalViewOptions,
    resolved_font_family: Option<SharedString>,
    highlighter: Arc<OutputHighlighter>,
    row_cache: Arc<Mutex<RowDecorationCache>>,
    cache_generation: u64,
    visibility: TerminalVisibility,
    visibility_atomic: Arc<std::sync::atomic::AtomicU8>,
    large_output_guard_atomic: Arc<std::sync::atomic::AtomicBool>,
    trigger_engine: Arc<Mutex<TriggerEngine>>,
    pending_triggers: Arc<Mutex<Vec<FiredTrigger>>>,
    metrics: Arc<Mutex<CellMetrics>>,
    selecting: bool,
    hovered_url: Option<(usize, usize, usize, String)>,
    ime_marked_text: String,
    status_label: SharedString,
    broadcast_enabled: bool,
    cursor_blink_on: bool,
    last_input_at: Instant,
    visual_bell_until: Option<Instant>,
    dirty_flag: Arc<std::sync::atomic::AtomicBool>,
    output_notified: Arc<std::sync::atomic::AtomicBool>,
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
        let mut settings = AppSettings::default();
        settings.dark_mode = dark_mode;
        settings.terminal_font_family = font_family.into().to_string();
        settings.terminal_font_size = font_size;
        Self::new_with_settings(tokio_handle, event_bus, &settings, cx)
    }

    pub fn new_with_settings(
        tokio_handle: TokioHandle,
        event_bus: EventBus,
        settings: &AppSettings,
        cx: &mut Context<Self>,
    ) -> Self {
        let session_id = Uuid::new_v4();
        let (reply_tx, mut reply_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let emulator = Arc::new(TerminalEmulator::new_with_scrollback(
            session_id,
            100,
            30,
            settings.terminal_scrollback,
            event_bus,
            Some(reply_tx),
        ));
        emulator.set_sync_output_enabled(settings.terminal_sync_output);
        let dirty_flag = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let output_notified = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let transfer_sink: Arc<Mutex<Option<mpsc::UnboundedSender<Vec<u8>>>>> =
            Arc::new(Mutex::new(None));
        let pending_transfer: Arc<Mutex<Option<TransferEvent>>> = Arc::new(Mutex::new(None));
        let pending_triggers: Arc<Mutex<Vec<FiredTrigger>>> = Arc::new(Mutex::new(Vec::new()));

        let opts = TerminalViewOptions::from_settings(settings);
        let resolved = Some(resolve_installed_mono_font(&opts.font_family, cx));
        let highlighter = Arc::new(OutputHighlighter::new(&settings.terminal_highlight_rules));
        let trigger_engine = Arc::new(Mutex::new(TriggerEngine::new(&settings.terminal_triggers)));
        let visibility_atomic = Arc::new(std::sync::atomic::AtomicU8::new(0));
        let large_output_guard_atomic =
            Arc::new(std::sync::atomic::AtomicBool::new(opts.large_output_guard));

        // Forward terminal DA1/DSR query responses (`TermEvent::PtyWrite`) back to transport
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                let mut batch = Vec::new();
                while let Ok(b) = reply_rx.try_recv() {
                    batch.push(b);
                }
                if batch.is_empty() {
                    if this.upgrade().is_none() {
                        break;
                    }
                    continue;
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

        // Adaptive 60Hz/30Hz dirty-check, large-output coalescer, bell & trigger poller
        let dirty_poll = dirty_flag.clone();
        let out_poll = output_notified.clone();
        let pending_poll = pending_transfer.clone();
        let trig_poll = pending_triggers.clone();
        let emu_poll = emulator.clone();
        let vis_poll = visibility_atomic.clone();
        let guard_poll = large_output_guard_atomic.clone();
        cx.spawn(async move |this, cx| {
            let mut prev_bytes = 0u64;
            loop {
                let cur_bytes = emu_poll.output_bytes_total();
                let burst = cur_bytes.saturating_sub(prev_bytes);
                prev_bytes = cur_bytes;
                let vis_code = vis_poll.load(std::sync::atomic::Ordering::Relaxed);
                let burst_guard = guard_poll.load(std::sync::atomic::Ordering::Relaxed);
                // Background tabs sleep 200ms; visible tabs coalesce bursts > 64 KiB when guard enabled
                let sleep_ms = if vis_code == 2 {
                    200
                } else if burst_guard && burst > 65_536 {
                    40
                } else {
                    16
                };
                cx.background_executor()
                    .timer(Duration::from_millis(sleep_ms))
                    .await;
                let maybe_ev = pending_poll.lock().take();
                let fired = {
                    let mut guard = trig_poll.lock();
                    if guard.is_empty() {
                        Vec::new()
                    } else {
                        std::mem::take(&mut *guard)
                    }
                };
                let is_dirty = dirty_poll.swap(false, std::sync::atomic::Ordering::AcqRel);
                let has_new_out = out_poll.swap(false, std::sync::atomic::Ordering::AcqRel);
                let bell_rang = emu_poll.take_bell_rang();

                if is_dirty || maybe_ev.is_some() || !fired.is_empty() || bell_rang || has_new_out {
                    let res = this.update(cx, |view, cx| {
                        let policy = TerminalWorkPolicy::for_visibility(view.visibility);
                        if let Some(ev) = maybe_ev {
                            cx.emit(ev);
                        }
                        for trig in fired {
                            cx.emit(TerminalActionEvent::TriggerFired(trig));
                        }
                        if bell_rang {
                            if view.opts.bell_style == TerminalBellStyle::Visual {
                                view.visual_bell_until =
                                    Some(Instant::now() + Duration::from_millis(180));
                            }
                            if view.opts.bell_style != TerminalBellStyle::None {
                                cx.emit(TerminalActionEvent::BellRang);
                            }
                        }
                        if has_new_out {
                            cx.emit(TerminalActionEvent::NewOutput);
                        }
                        if (is_dirty || bell_rang) && policy.surface_notify {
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

        // 530ms cursor blink & bell decay timer
        let vis_blink = visibility_atomic.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(530))
                    .await;
                if vis_blink.load(std::sync::atomic::Ordering::Relaxed) == 2 {
                    if this.upgrade().is_none() {
                        break;
                    }
                    continue;
                }
                let res = this.update(cx, |view, cx| {
                    let mut changed = false;
                    if let Some(until) = view.visual_bell_until {
                        if Instant::now() >= until {
                            view.visual_bell_until = None;
                            changed = true;
                        }
                    }
                    if view.opts.cursor_blink {
                        if view.last_input_at.elapsed() >= Duration::from_millis(450) {
                            view.cursor_blink_on = !view.cursor_blink_on;
                            changed = true;
                        } else if !view.cursor_blink_on {
                            view.cursor_blink_on = true;
                            changed = true;
                        }
                    } else if !view.cursor_blink_on {
                        view.cursor_blink_on = true;
                        changed = true;
                    }
                    if changed {
                        cx.notify();
                    }
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();

        Self {
            focus_handle: cx.focus_handle(),
            emulator,
            transport: None,
            tokio_handle,
            opts,
            resolved_font_family: resolved,
            highlighter,
            row_cache: Arc::new(Mutex::new(RowDecorationCache::default())),
            cache_generation: 1,
            visibility: TerminalVisibility::VisibleActive,
            visibility_atomic,
            large_output_guard_atomic,
            trigger_engine,
            pending_triggers,
            metrics: Arc::new(Mutex::new(CellMetrics {
                cell_w: 8.0,
                cell_h: 20.0,
                origin_x: 0.0,
                origin_y: 0.0,
                gutter_w: 0.0,
                cursor_col: 0,
                cursor_row: 0,
                row_urls: Vec::new(),
                row_fold_block_ids: Vec::new(),
            })),
            selecting: false,
            hovered_url: None,
            ime_marked_text: String::new(),
            status_label: "Disconnected".into(),
            broadcast_enabled: false,
            cursor_blink_on: true,
            last_input_at: Instant::now(),
            visual_bell_until: None,
            dirty_flag,
            output_notified,
            transfer_sink,
            pending_transfer,
        }
    }

    /// Applies all OxideTerm appearance & terminal settings dynamically without disconnecting.
    pub fn apply_settings(&mut self, settings: &AppSettings, cx: &mut Context<Self>) {
        let new_opts = TerminalViewOptions::from_settings(settings);
        self.resolved_font_family = Some(resolve_installed_mono_font(&new_opts.font_family, cx));
        self.emulator
            .set_sync_output_enabled(new_opts.sync_output);
        self.large_output_guard_atomic.store(
            new_opts.large_output_guard,
            std::sync::atomic::Ordering::Relaxed,
        );
        self.opts = new_opts;
        self.highlighter = Arc::new(OutputHighlighter::new(&settings.terminal_highlight_rules));
        self.cache_generation = self.cache_generation.wrapping_add(1);
        self.row_cache.lock().clear();
        self.trigger_engine
            .lock()
            .update_rules(&settings.terminal_triggers);
        cx.notify();
    }

    pub fn set_visibility(&mut self, visibility: TerminalVisibility, cx: &mut Context<Self>) {
        if self.visibility != visibility {
            self.visibility = visibility;
            let code = match visibility {
                TerminalVisibility::VisibleActive => 0,
                TerminalVisibility::VisibleInactive => 1,
                TerminalVisibility::Background => 2,
            };
            self.visibility_atomic
                .store(code, std::sync::atomic::Ordering::Relaxed);
            if visibility != TerminalVisibility::Background {
                cx.notify();
            }
        }
    }

    pub fn recent_output_text(&self, max_lines: usize) -> String {
        self.emulator.recent_output_text(max_lines)
    }

    pub fn is_alt_screen(&self) -> bool {
        self.emulator.is_alt_screen()
    }

    pub fn set_broadcast_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.broadcast_enabled = enabled;
        cx.notify();
    }

    pub fn set_trigger_muted(&self, rule_id: &str, muted: bool) {
        self.trigger_engine.lock().set_muted(rule_id, muted);
    }

    pub fn is_trigger_muted(&self, rule_id: &str) -> bool {
        self.trigger_engine.lock().is_muted(rule_id)
    }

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
            .unwrap_or_else(|| self.opts.font_family.clone())
    }

    pub fn font_size(&self) -> f32 {
        self.opts.font_size
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
    }

    pub fn set_dark_mode(&mut self, dark: bool, cx: &mut Context<Self>) {
        self.opts.palette = if dark {
            TerminalPalette::oxide_dark()
        } else {
            TerminalPalette::paper_light()
        };
        cx.notify();
    }

    pub fn set_palette(&mut self, palette: TerminalPalette, cx: &mut Context<Self>) {
        self.opts.palette = palette;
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
        self.opts.font_family = req;
        self.opts.font_size = size_px.clamp(10.0, 28.0);
        cx.notify();
    }

    pub fn status_label(&self) -> SharedString {
        self.status_label.clone()
    }

    pub fn write_local_banner(&mut self, text: &str, cx: &mut Context<Self>) {
        self.emulator.feed_bytes(text.as_bytes());
        self.dirty_flag
            .store(true, std::sync::atomic::Ordering::Release);
        cx.notify();
    }

    pub fn attach_transport(&mut self, transport: Arc<dyn SessionTransport>, cx: &mut Context<Self>) {
        let label = format!("Connected: {}", transport.metadata().host_label);
        self.status_label = label.into();
        let mut rx = transport.subscribe_output();
        let emu = self.emulator.clone();
        let dirty = self.dirty_flag.clone();
        let out_flag = self.output_notified.clone();
        let sink = self.transfer_sink.clone();
        let pending = self.pending_transfer.clone();
        let triggers = self.trigger_engine.clone();
        let pending_trigs = self.pending_triggers.clone();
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
                let fired = triggers.lock().feed(&chunk);
                if !fired.is_empty() {
                    pending_trigs.lock().extend(fired);
                }
                out_flag.store(true, std::sync::atomic::Ordering::Release);
                dirty.store(true, std::sync::atomic::Ordering::Release);
            }
            emu.feed_bytes(b"\r\n\x1b[33m[Session closed]\x1b[0m\r\n");
            dirty.store(true, std::sync::atomic::Ordering::Release);
        });

        self.transport = Some(transport);
        cx.notify();
    }

    pub fn send_bytes(&self, bytes: Vec<u8>) {
        if let Some(ref t) = self.transport {
            let t = t.clone();
            self.tokio_handle.spawn(async move {
                let _ = t.write_input(&bytes).await;
            });
        }
    }

    fn send_user_input(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        self.last_input_at = Instant::now();
        self.cursor_blink_on = true;
        if self.broadcast_enabled {
            cx.emit(TerminalActionEvent::BroadcastInput(bytes.clone()));
        }
        self.send_bytes(bytes);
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
            let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
            self.send_bytes(normalized.into_bytes());
        }
    }

    fn handle_paste_request(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        if let Some(text) = item.text() {
            if text.is_empty() {
                return;
            }
            if self.opts.paste_protection && (text.contains('\n') || text.contains('\r')) {
                cx.emit(TerminalActionEvent::RequestEditBeforePaste(text));
            } else {
                self.send_paste_text(&text);
            }
            return;
        }
        // OxideTerm feature: Paste clipboard screenshot image to SSH via SFTP
        for entry in item.entries() {
            if let ClipboardEntry::Image(img) = entry {
                let bytes = img.bytes().to_vec();
                if !bytes.is_empty() {
                    cx.emit(TerminalActionEvent::RequestImagePaste(bytes));
                    return;
                }
            }
        }
    }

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

    fn pixel_to_cell(&self, pos: Point<Pixels>) -> (usize, usize, bool) {
        let m = self.metrics.lock();
        let px_x = f32::from(pos.x);
        let in_gutter = m.gutter_w > 0.0 && px_x >= (m.origin_x - m.gutter_w) && px_x < m.origin_x;
        let x = (px_x - m.origin_x).max(0.0);
        let y = (f32::from(pos.y) - m.origin_y).max(0.0);
        let col = (x / m.cell_w.max(1.0)).floor() as usize;
        let row = (y / m.cell_h.max(1.0)).floor() as usize;
        (col, row, in_gutter)
    }

    fn link_at_cell(&self, col: usize, row: usize) -> Option<(usize, usize, String, LinkKind)> {
        let m = self.metrics.lock();
        let row_urls = m.row_urls.get(row)?;
        for u in row_urls {
            if col >= u.start_col && col < u.end_col {
                return Some((u.start_col, u.end_col, u.url.clone(), u.kind));
            }
        }
        None
    }

    fn url_at_cell(&self, col: usize, row: usize) -> Option<(usize, usize, String)> {
        self.link_at_cell(col, row).map(|(s, e, u, _)| (s, e, u))
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let mods = &ks.modifiers;
        let key = ks.key.as_str();
        let ctrl_or_cmd = mods.control || mods.platform;

        if ctrl_or_cmd && mods.shift && key.eq_ignore_ascii_case("f") {
            cx.stop_propagation();
            cx.emit(TerminalActionEvent::ToggleSearch);
            return;
        }

        if ctrl_or_cmd && mods.shift && key.eq_ignore_ascii_case("a") {
            cx.stop_propagation();
            self.emulator.select_all();
            cx.notify();
            return;
        }

        // Navigate command marks: Ctrl+Shift+Up / Ctrl+Shift+Down
        if ctrl_or_cmd && mods.shift && (key == "up" || key == "down") {
            cx.stop_propagation();
            if self.emulator.navigate_command(key == "up") {
                cx.notify();
            }
            return;
        }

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
                    self.handle_paste_request(cx);
                    return;
                }
                _ => {}
            }
        }

        // Copy: Ctrl+Shift+C (always) or Ctrl+C when smart_copy & selection active
        if ctrl_or_cmd && key.eq_ignore_ascii_case("c") {
            let has_sel = self.emulator.selection_text().filter(|s| !s.is_empty());
            if let Some(selected) = has_sel {
                if mods.shift || self.opts.smart_copy {
                    cx.stop_propagation();
                    cx.write_to_clipboard(ClipboardItem::new_string(selected));
                    self.emulator.clear_selection();
                    cx.notify();
                    return;
                }
            }
            if mods.shift {
                cx.stop_propagation();
                return;
            }
        }

        // Paste: Ctrl+Shift+V or Ctrl+V
        if ctrl_or_cmd && key.eq_ignore_ascii_case("v") {
            cx.stop_propagation();
            self.handle_paste_request(cx);
            return;
        }

        let app_cursor = self.emulator.is_app_cursor_mode();
        if let Some(seq) = encode_special_keystroke_with_options(
            key,
            ks.key_char.as_deref(),
            mods.control,
            mods.alt,
            mods.shift,
            app_cursor,
            self.opts.backspace_seq,
            self.opts.delete_seq,
        ) {
            cx.stop_propagation();
            self.emulator.clear_selection();
            self.emulator.scroll_to_bottom();
            self.send_user_input(seq, cx);
        }
    }

    fn handle_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        cx.emit(TerminalActionEvent::Focused);
        let (col, row, in_gutter) = self.pixel_to_cell(event.position);

        if event.button == MouseButton::Left {
            // Click in Command Marks gutter -> toggle fold on that command block
            if in_gutter && self.opts.command_folding {
                let maybe_block_id = self
                    .metrics
                    .lock()
                    .row_fold_block_ids
                    .get(row)
                    .copied()
                    .flatten();
                if let Some(bid) = maybe_block_id {
                    if self.emulator.toggle_fold_block(bid) {
                        cx.notify();
                        return;
                    }
                }
            }

            // Clickable URL / Smart Action Link opening
            let mod_ok = !self.opts.link_require_modifier
                || event.modifiers.control
                || event.modifiers.platform;
            if mod_ok && event.click_count == 1 {
                if let Some((_, _, target, kind)) = self.link_at_cell(col, row) {
                    if kind == LinkKind::Url {
                        let _ = open::that(&target);
                    } else {
                        cx.emit(TerminalActionEvent::ActionLinkClicked {
                            kind,
                            value: target,
                        });
                    }
                    return;
                }
            }

            self.emulator
                .start_selection_with_clicks(col, row, event.click_count);
            self.selecting = event.click_count <= 1;
            cx.notify();
        } else if event.button == MouseButton::Middle {
            if self.opts.middle_click_paste {
                self.handle_paste_request(cx);
            }
        } else if event.button == MouseButton::Right {
            let hovered_url = self.url_at_cell(col, row).map(|(_, _, u)| u);
            let has_selection = self
                .emulator
                .selection_text()
                .is_some_and(|s| !s.is_empty());

            // Shift+RightClick ALWAYS opens OxideTerm context menu
            if event.modifiers.shift
                || self.opts.right_click_action == TerminalRightClickAction::ContextMenu
            {
                cx.emit(TerminalActionEvent::RequestContextMenu {
                    x: f32::from(event.position.x),
                    y: f32::from(event.position.y),
                    hovered_url,
                    has_selection,
                });
                return;
            }

            match self.opts.right_click_action {
                TerminalRightClickAction::SmartCopyOrPaste => {
                    if let Some(sel) = self.emulator.selection_text().filter(|s| !s.is_empty()) {
                        cx.write_to_clipboard(ClipboardItem::new_string(sel));
                        self.emulator.clear_selection();
                        cx.notify();
                    } else {
                        self.handle_paste_request(cx);
                    }
                }
                TerminalRightClickAction::AlwaysPaste => {
                    self.handle_paste_request(cx);
                }
                TerminalRightClickAction::ContextMenu => {}
            }
        }
    }

    fn handle_mouse_move(&mut self, event: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let (col, row, _in_gutter) = self.pixel_to_cell(event.position);
        if self.selecting && event.pressed_button == Some(MouseButton::Left) {
            self.emulator.update_selection(col, row);
            cx.notify();
            return;
        }
        let next_hover = self
            .url_at_cell(col, row)
            .map(|(sc, ec, url)| (row, sc, ec, url));
        if next_hover != self.hovered_url {
            self.hovered_url = next_hover;
            cx.notify();
        }
    }

    fn handle_mouse_up(&mut self, _event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            self.selecting = false;
            if self.opts.copy_on_select {
                if let Some(sel) = self.emulator.selection_text().filter(|s| !s.is_empty()) {
                    cx.write_to_clipboard(ClipboardItem::new_string(sel));
                }
            }
        }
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
            self.send_user_input(text.as_bytes().to_vec(), cx);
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
                Some(resolve_installed_mono_font(&self.opts.font_family, cx));
        }

        let entity = cx.entity();
        let focus_handle = self.focus_handle.clone();
        let is_focused = self.focus_handle.is_focused(window);
        let ime_preedit = self.ime_marked_text.clone();
        let emu = self.emulator.clone();
        let transport = self.transport.clone();
        let tokio_handle = self.tokio_handle.clone();
        let opts = self.opts.clone();
        let opts_pre = opts.clone();
        let font_family = self.resolved_font_family();
        let font_family_pre = font_family.clone();
        let highlighter = self.highlighter.clone();
        let row_cache = self.row_cache.clone();
        let cache_gen = self.cache_generation;
        let hovered_url = self.hovered_url.clone();
        let cursor_blink_visible = !opts.cursor_blink || self.cursor_blink_on;
        let visual_bell_active = self
            .visual_bell_until
            .is_some_and(|until| Instant::now() < until);
        let metrics_arc = self.metrics.clone();
        let metrics_paint = self.metrics.clone();
        let bg = opts.palette.background;

        let mut root = div()
            .id("bt-terminal-surface")
            .size_full()
            .bg(bg)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::handle_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::handle_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::handle_mouse_down))
            .on_mouse_move(cx.listener(Self::handle_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::handle_mouse_up))
            .on_scroll(cx.listener(Self::handle_scroll));

        if hovered_url.is_some() {
            root = root.cursor_pointer();
        }

        root.child(
            canvas(
                move |bounds: Bounds<Pixels>, window: &mut Window, _cx: &mut App| {
                    let pad_x = opts_pre.padding_x;
                    let pad_y = opts_pre.padding_y;
                    let base_font = make_terminal_font(
                        font_family_pre.clone(),
                        &opts_pre.cjk_font_family,
                        opts_pre.font_weight,
                        false,
                        false,
                    );
                    let measure_run = TextRun {
                        len: 8,
                        font: base_font,
                        color: opts_pre.palette.foreground,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let shaped_sample = window.text_system().shape_line(
                        "00000000".into(),
                        px(opts_pre.font_size),
                        &[measure_run],
                        None,
                    );
                    let raw_cell_w = f32::from(shaped_sample.width) / 8.0;
                    let cell_w = (raw_cell_w + opts_pre.letter_spacing)
                        .round()
                        .max((opts_pre.font_size * 0.55).round())
                        .max(6.0);
                    let cell_h = (opts_pre.font_size * opts_pre.line_height)
                        .round()
                        .max(opts_pre.font_size + 4.0);

                    let has_blocks = opts_pre.command_marks && !emu.command_blocks().is_empty();
                    let gutter_w = (if has_blocks { 16.0 } else { 0.0 })
                        + (if opts_pre.show_gutter_line_numbers { 38.0 } else { 0.0 })
                        + (if opts_pre.show_gutter_timestamps { 58.0 } else { 0.0 });

                    let avail_w = (f32::from(bounds.size.width) - pad_x * 2.0 - gutter_w - 6.0)
                        .max(cell_w * 20.0);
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
                        m.gutter_w = gutter_w;
                        m.origin_x = f32::from(bounds.origin.x) + pad_x + gutter_w;
                        m.origin_y = f32::from(bounds.origin.y) + pad_y;
                        m.cursor_col = snap.cursor.col;
                        m.cursor_row = snap.cursor.row;
                    }

                    (cell_w, cell_h, pad_x, pad_y, gutter_w, snap)
                },
                move |bounds: Bounds<Pixels>,
                      (cell_w, cell_h, pad_x, pad_y, gutter_w, snap),
                      window: &mut Window,
                      cx: &mut App| {
                    window.handle_input(
                        &focus_handle,
                        ElementInputHandler::new(bounds, entity.clone()),
                        cx,
                    );

                    let palette = &opts.palette;
                    window.paint_quad(fill(bounds, palette.background));

                    let origin_x = f32::from(bounds.origin.x) + pad_x + gutter_w;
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
                    let link_color: Hsla = rgb(palette.ansi[4]).into();
                    let ok_dot: Hsla = rgb(palette.ansi[2]).into();
                    let err_dot: Hsla = rgb(palette.ansi[1]).into();

                    let mut all_row_urls: Vec<Vec<DetectedUrl>> = vec![Vec::new(); snap.rows];
                    let mut row_fold_ids: Vec<Option<u64>> = vec![None; snap.rows];

                    for (row_idx, row_cells) in rows.iter_mut().enumerate() {
                        let y = origin_y + (row_idx as f32) * cell_h;
                        let abs_line = snap.row_abs_lines.get(row_idx).copied().unwrap_or(0);

                        // Optional Line-Number & Timestamp Gutter (NyaTerm-style left rail)
                        if opts.show_gutter_line_numbers || opts.show_gutter_timestamps {
                            let mut gx_cur = f32::from(bounds.origin.x) + pad_x;
                            let muted_fg = palette.foreground.opacity(0.42);
                            if opts.show_gutter_timestamps {
                                if let Some(Some(packed)) = snap.row_timestamps.get(row_idx) {
                                    let hh = packed / 10000;
                                    let mm = (packed / 100) % 100;
                                    let ss = packed % 100;
                                    let ts_lbl = format!("{hh:02}:{mm:02}:{ss:02}");
                                    let run = build_text_run(
                                        ts_lbl.len(),
                                        &font_family,
                                        &opts.cjk_font_family,
                                        400,
                                        muted_fg,
                                        false,
                                        false,
                                        false,
                                        false,
                                    );
                                    let shaped = window.text_system().shape_line(
                                        SharedString::from(ts_lbl),
                                        px((opts.font_size - 2.5).max(9.0)),
                                        &[run],
                                        None,
                                    );
                                    let _ = shaped.paint(
                                        point(px(gx_cur), px(y + 1.0)),
                                        px(cell_h),
                                        TextAlign::Left,
                                        None,
                                        window,
                                        cx,
                                    );
                                }
                                gx_cur += 58.0;
                            }
                            if opts.show_gutter_line_numbers {
                                let ln_lbl = format!("{:>4}", abs_line + 1);
                                let run = build_text_run(
                                    ln_lbl.len(),
                                    &font_family,
                                    &opts.cjk_font_family,
                                    400,
                                    muted_fg,
                                    false,
                                    false,
                                    false,
                                    false,
                                );
                                let shaped = window.text_system().shape_line(
                                    SharedString::from(ln_lbl),
                                    px((opts.font_size - 2.0).max(9.0)),
                                    &[run],
                                    None,
                                );
                                let _ = shaped.paint(
                                    point(px(gx_cur), px(y + 1.0)),
                                    px(cell_h),
                                    TextAlign::Left,
                                    None,
                                    window,
                                    cx,
                                );
                            }
                            // Hairline separator between gutter and terminal cells
                            window.paint_quad(fill(
                                Bounds {
                                    origin: point(px(origin_x - 3.0), px(y)),
                                    size: size(px(1.0), px(cell_h)),
                                },
                                palette.foreground.opacity(0.10),
                            ));
                        }

                        // OxideTerm Command Marks gutter & folded output pill
                        if opts.command_marks && !snap.command_blocks.is_empty() {
                            if let Some(blk) = snap
                                .command_blocks
                                .iter()
                                .find(|b| b.prompt_line == abs_line)
                            {
                                let dot_color = match blk.exit_code {
                                    Some(0) => ok_dot,
                                    Some(_) => err_dot,
                                    None => palette.cursor.opacity(0.75),
                                };
                                let gx = f32::from(bounds.origin.x) + pad_x + 3.0;
                                if opts.command_folding && blk.can_fold() {
                                    row_fold_ids[row_idx] = Some(blk.id);
                                    let glyph = if blk.folded { "▸" } else { "▾" };
                                    let run = build_text_run(
                                        glyph.len(),
                                        &font_family,
                                        &opts.cjk_font_family,
                                        opts.font_weight,
                                        dot_color,
                                        true,
                                        false,
                                        false,
                                        false,
                                    );
                                    let shaped = window.text_system().shape_line(
                                        SharedString::from(glyph),
                                        px(opts.font_size * 0.85),
                                        &[run],
                                        None,
                                    );
                                    let _ = shaped.paint(
                                        point(px(gx), px(y)),
                                        px(cell_h),
                                        TextAlign::Left,
                                        None,
                                        window,
                                        cx,
                                    );
                                } else {
                                    window.paint_quad(fill(
                                        Bounds {
                                            origin: point(px(gx + 2.0), px(y + cell_h * 0.35)),
                                            size: size(px(5.0), px(5.0)),
                                        },
                                        dot_color,
                                    ));
                                }
                            }

                            // If this line belongs to a folded command's hidden output, render summary pill on first hidden line & skip remaining hidden rows
                            if opts.command_folding {
                                if let Some(folded_blk) = snap.command_blocks.iter().find(|b| {
                                    b.folded
                                        && b.output_start_line.is_some_and(|s| abs_line >= s)
                                        && b.end_line.is_some_and(|e| abs_line < e)
                                }) {
                                    if folded_blk.output_start_line == Some(abs_line) {
                                        let hidden = folded_blk.hidden_output_lines();
                                        let exit_tag = match folded_blk.exit_code {
                                            Some(c) if c != 0 => format!(" · exit {c}"),
                                            _ => String::new(),
                                        };
                                        let label = format!(
                                            "▸ 已折叠 {hidden} 行输出{exit_tag}（点击左侧 ▸ 展开）"
                                        );
                                        let pill_color = match folded_blk.exit_code {
                                            Some(c) if c != 0 => err_dot,
                                            _ => palette.foreground.opacity(0.75),
                                        };
                                        window.paint_quad(fill(
                                            Bounds {
                                                origin: point(px(origin_x), px(y + 1.0)),
                                                size: size(
                                                    px((snap.cols as f32 * cell_w).min(420.0)),
                                                    px((cell_h - 2.0).max(10.0)),
                                                ),
                                            },
                                            palette.cursor.opacity(0.12),
                                        ));
                                        let run = build_text_run(
                                            label.len(),
                                            &font_family,
                                            &opts.cjk_font_family,
                                            opts.font_weight,
                                            pill_color,
                                            false,
                                            true,
                                            false,
                                            false,
                                        );
                                        let shaped = window.text_system().shape_line(
                                            SharedString::from(label),
                                            px((opts.font_size - 1.0).max(10.0)),
                                            &[run],
                                            None,
                                        );
                                        let _ = shaped.paint(
                                            point(px(origin_x + 6.0), px(y)),
                                            px(cell_h),
                                            TextAlign::Left,
                                            None,
                                            window,
                                            cx,
                                        );
                                    }
                                    continue;
                                }
                            }
                        }

                        if row_cells.is_empty() {
                            continue;
                        }
                        row_cells.sort_by_key(|c| c.col);

                        // Build plain row text for semantic output highlighting & URL detection
                        let mut row_text = String::with_capacity(snap.cols);
                        let mut byte_to_col: Vec<(usize, usize)> = Vec::with_capacity(snap.cols);
                        for cell in row_cells.iter() {
                            if cell.wide_spacer {
                                continue;
                            }
                            let ch = if cell.ch == '\0' { ' ' } else { cell.ch };
                            let start_b = row_text.len();
                            row_text.push(ch);
                            let width = if cell.wide { 2 } else { 1 };
                            for _ in start_b..row_text.len() {
                                byte_to_col.push((cell.col, (cell.col + width).min(snap.cols)));
                            }
                        }

                        let row_key = RowDecorationCache::row_key(
                            &row_text,
                            snap.cols,
                            cache_gen,
                            opts.semantic_highlight,
                            opts.action_links,
                        );
                        let cached_dec = row_cache.lock().get_or_build(row_key, || {
                            let links = highlighter.detect_action_links(
                                &row_text,
                                &byte_to_col,
                                opts.action_links,
                            );
                            let hl = if opts.semantic_highlight {
                                highlighter.highlight_row(&row_text, &byte_to_col, snap.cols)
                            } else {
                                Vec::new()
                            };
                            (hl, links)
                        });
                        let hl_overrides = cached_dec.highlights;
                        let row_urls: Vec<DetectedUrl> = cached_dec.links.to_vec();
                        all_row_urls[row_idx] = row_urls;

                        // Pass A: Cell backgrounds, search highlights, semantic highlight bg & selection quads
                        for cell in row_cells.iter() {
                            if cell.wide_spacer {
                                continue;
                            }
                            if is_focused
                                && snap.cursor.visible
                                && cell.row == snap.cursor.row
                                && cell.col == snap.cursor.col
                            {
                                cursor_under_cell = Some((*cell).clone());
                            }

                            let (_fg_c, mut bg_c) = (cell.fg, cell.bg);
                            if cell.inverse {
                                bg_c = cell.fg;
                            }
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
                            } else if let Some(Some(hl)) = hl_overrides.get(cell.col) {
                                if let Some(hl_bg) = hl.bg {
                                    window.paint_quad(fill(cell_bounds, hl_bg.opacity(0.65)));
                                }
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
                                        &opts.cjk_font_family,
                                        opts.font_weight,
                                        st.color,
                                        st.bold,
                                        st.italic,
                                        st.underline,
                                        st.strikeout,
                                    );
                                    let shaped = window.text_system().shape_line(
                                        std::mem::take(text).into(),
                                        px(opts.font_size),
                                        &[run],
                                        Some(px(cell_w)),
                                    );
                                    let pos = point(px(origin_x + (sc as f32) * cell_w), px(y));
                                    if opts.optical_bloom {
                                        let _ = shaped.paint(
                                            point(px(origin_x + (sc as f32) * cell_w + 0.5), px(y)),
                                            px(cell_h),
                                            TextAlign::Left,
                                            None,
                                            window,
                                            cx,
                                        );
                                    }
                                    let _ = shaped.paint(
                                        pos,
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
                            let is_hovered_link = hovered_url.as_ref().is_some_and(
                                |(hr, sc, ec, _)| *hr == row_idx && cell.col >= *sc && cell.col < *ec,
                            );

                            let mut fg_hsla = resolve_cell_fg(cell, palette, search_fg);
                            let mut bold = cell.bold;
                            let underline = cell.underline || is_hovered_link;

                            if is_hovered_link {
                                fg_hsla = link_color;
                            } else if !cell.search_active
                                && cell.fg == AnsiColor::Named(NamedColor::Foreground)
                            {
                                if let Some(Some(hl)) = hl_overrides.get(cell.col) {
                                    if let Some(hl_fg) = hl.fg {
                                        fg_hsla = hl_fg;
                                    }
                                    bold = bold || hl.bold;
                                }
                            }

                            if ch == '\0' || ch == ' ' {
                                if underline || cell.strikeout {
                                    flush_ascii_run(
                                        &mut run_start_col,
                                        &mut run_text,
                                        &mut run_style,
                                        window,
                                        cx,
                                    );
                                    paint_cell_decorations(
                                        window,
                                        origin_x + (cell.col as f32) * cell_w,
                                        y,
                                        cell_w,
                                        cell_h,
                                        fg_hsla,
                                        underline,
                                        cell.strikeout,
                                    );
                                }
                                continue;
                            }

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

                            if !cell.wide && ('!'..='~').contains(&ch) {
                                let st = RunStyle {
                                    color: fg_hsla,
                                    bold,
                                    italic: cell.italic,
                                    underline,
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
                                    &opts.cjk_font_family,
                                    opts.font_weight,
                                    fg_hsla,
                                    bold,
                                    cell.italic,
                                    underline,
                                    cell.strikeout,
                                );
                                let shaped = window.text_system().shape_line(
                                    SharedString::from(s.to_string()),
                                    px(opts.font_size),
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

                    // Store detected URLs & fold hit targets for mouse events
                    {
                        let mut m = metrics_paint.lock();
                        m.row_urls = all_row_urls;
                        m.row_fold_block_ids = row_fold_ids;
                    }

                    // 3. Paint Focus-Aware & Blink-Aware OxideTerm Cursor
                    if snap.cursor.visible && snap.cursor.row < snap.rows {
                        let cx_px = origin_x + (snap.cursor.col as f32) * cell_w;
                        let cy_px = origin_y + (snap.cursor.row as f32) * cell_h;
                        let cur_w = if cursor_under_cell.as_ref().is_some_and(|c| c.wide) {
                            cell_w * 2.0
                        } else {
                            cell_w
                        };

                        if !is_focused {
                            paint_rect_outline(
                                window,
                                cx_px,
                                cy_px,
                                cur_w,
                                cell_h,
                                1.0,
                                palette.cursor.opacity(0.85),
                            );
                        } else if cursor_blink_visible {
                            // Combine app-requested VT cursor shape with user default style
                            let effective_shape = match snap.cursor.shape {
                                CursorShape::Underline => TerminalCursorStyle::Underline,
                                CursorShape::Beam => TerminalCursorStyle::Beam,
                                _ => opts.cursor_style,
                            };
                            match effective_shape {
                                TerminalCursorStyle::Underline => {
                                    window.paint_quad(fill(
                                        Bounds {
                                            origin: point(px(cx_px), px(cy_px + cell_h - 2.0)),
                                            size: size(px(cur_w), px(2.0)),
                                        },
                                        palette.cursor,
                                    ));
                                }
                                TerminalCursorStyle::Beam => {
                                    window.paint_quad(fill(
                                        Bounds {
                                            origin: point(px(cx_px), px(cy_px)),
                                            size: size(px(2.0), px(cell_h)),
                                        },
                                        palette.cursor,
                                    ));
                                }
                                TerminalCursorStyle::Block => {
                                    window.paint_quad(fill(
                                        Bounds {
                                            origin: point(px(cx_px), px(cy_px)),
                                            size: size(px(cur_w), px(cell_h)),
                                        },
                                        palette.cursor,
                                    ));
                                    if let Some(under) = cursor_under_cell {
                                        if under.ch != '\0' && under.ch != ' ' {
                                            let mut buf = [0u8; 4];
                                            let s = under.ch.encode_utf8(&mut buf);
                                            let run = build_text_run(
                                                s.len(),
                                                &font_family,
                                                &opts.cjk_font_family,
                                                opts.font_weight,
                                                palette.background,
                                                true,
                                                under.italic,
                                                false,
                                                false,
                                            );
                                            let shaped = window.text_system().shape_line(
                                                SharedString::from(s.to_string()),
                                                px(opts.font_size),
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

                        // 4. Native Anchor-Aligned GPUI IME Preedit (clamped inside viewport + 2px underline + beam caret)
                        if !ime_preedit.is_empty() {
                            let run = build_text_run(
                                ime_preedit.len(),
                                &font_family,
                                &opts.cjk_font_family,
                                opts.font_weight,
                                palette.foreground,
                                false,
                                false,
                                false,
                                false,
                            );
                            let shaped = window.text_system().shape_line(
                                SharedString::from(ime_preedit.clone()),
                                px(opts.font_size),
                                &[run],
                                None,
                            );
                            let vp_left = f32::from(bounds.origin.x) + pad_x;
                            let vp_right = f32::from(bounds.origin.x) + f32::from(bounds.size.width) - pad_x;
                            let pre_w = (f32::from(shaped.width) + 6.0).min((vp_right - vp_left).max(cell_w));
                            let pre_x = cx_px.min((vp_right - pre_w).max(vp_left));
                            let pre_bounds = Bounds {
                                origin: point(px(pre_x), px(cy_px)),
                                size: size(px(pre_w), px(cell_h)),
                            };
                            window.paint_quad(fill(pre_bounds, palette.background));
                            // Crisp 2px accent underline
                            window.paint_quad(fill(
                                Bounds {
                                    origin: point(px(pre_x), px(cy_px + cell_h - 2.0)),
                                    size: size(px(pre_w), px(2.0)),
                                },
                                palette.cursor,
                            ));
                            let _ = shaped.paint(
                                point(px(pre_x + 2.0), px(cy_px)),
                                px(cell_h),
                                TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                            // Crisp 2px insertion beam at end of composition text
                            let beam_x = (pre_x + 2.0 + f32::from(shaped.width)).min(pre_x + pre_w - 2.0);
                            window.paint_quad(fill(
                                Bounds {
                                    origin: point(px(beam_x), px(cy_px + 1.0)),
                                    size: size(px(2.0), px((cell_h - 3.0).max(6.0))),
                                },
                                palette.cursor,
                            ));
                        }
                    }

                    // 5. Optional subtle OxideTerm CRT scanlines overlay
                    if opts.crt_effect {
                        let top = f32::from(bounds.origin.y);
                        let height = f32::from(bounds.size.height);
                        let scan_color = palette.foreground.opacity(0.035);
                        let mut sy = top;
                        while sy < top + height {
                            window.paint_quad(fill(
                                Bounds {
                                    origin: point(bounds.origin.x, px(sy)),
                                    size: size(bounds.size.width, px(1.0)),
                                },
                                scan_color,
                            ));
                            sy += 3.0;
                        }
                    }

                    // 6. Visual Bell subtle border/flash overlay
                    if visual_bell_active {
                        window.paint_quad(fill(bounds, palette.cursor.opacity(0.11)));
                    }

                    // 7. Minimal GPU Scrollbar Thumb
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
                },
            )
            .size_full(),
        )
    }
}

pub fn resolve_installed_mono_font(requested: &str, cx: &App) -> SharedString {
    let ts = cx.text_system();
    let missing_id = ts.resolve_font(&font(MISSING_FONT_PROBE));

    // Support comma-separated font stacks like "'Sarasa Fixed SC', 'JetBrains Mono', monospace"
    for part in requested.split(',') {
        let cleaned = part.trim().trim_matches(|c| c == '\'' || c == '"');
        if !cleaned.is_empty()
            && !cleaned.eq_ignore_ascii_case("monospace")
            && ts.resolve_font(&font(cleaned.to_string())) != missing_id
        {
            return cleaned.to_string().into();
        }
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

fn terminal_font_fallbacks(custom_cjk: &str) -> FontFallbacks {
    let mut list: Vec<String> = Vec::new();
    let trimmed = custom_cjk.trim();
    if !trimmed.is_empty() {
        list.push(trimmed.to_string());
    }
    #[cfg(target_os = "windows")]
    {
        for f in [
            "Microsoft YaHei UI",
            "SimSun",
            "Segoe UI Symbol",
            "Segoe UI Emoji",
        ] {
            list.push(f.into());
        }
    }
    #[cfg(target_os = "macos")]
    {
        for f in ["PingFang SC", "Apple Symbols", "Apple Color Emoji"] {
            list.push(f.into());
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        for f in ["Noto Sans CJK SC", "DejaVu Sans Mono", "Noto Color Emoji"] {
            list.push(f.into());
        }
    }
    FontFallbacks::from_fonts(list)
}

fn make_terminal_font(
    family: SharedString,
    cjk_family: &str,
    weight_num: u16,
    bold: bool,
    italic: bool,
) -> Font {
    let weight = if bold {
        FontWeight::BOLD
    } else {
        match weight_num {
            ..=349 => FontWeight::LIGHT,
            350..=449 => FontWeight::NORMAL,
            450..=549 => FontWeight::MEDIUM,
            550..=649 => FontWeight::SEMIBOLD,
            _ => FontWeight::BOLD,
        }
    };
    Font {
        family,
        features: FontFeatures::default(),
        fallbacks: Some(terminal_font_fallbacks(cjk_family)),
        weight,
        style: if italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn build_text_run(
    byte_len: usize,
    family: &SharedString,
    cjk_family: &str,
    weight_num: u16,
    color: Hsla,
    bold: bool,
    italic: bool,
    underline: bool,
    strikeout: bool,
) -> TextRun {
    TextRun {
        len: byte_len,
        font: make_terminal_font(family.clone(), cjk_family, weight_num, bold, italic),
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
    window.paint_quad(fill(
        Bounds {
            origin: point(px(x), px(y)),
            size: size(px(w), px(t)),
        },
        color,
    ));
    window.paint_quad(fill(
        Bounds {
            origin: point(px(x), px(y + h - t)),
            size: size(px(w), px(t)),
        },
        color,
    ));
    window.paint_quad(fill(
        Bounds {
            origin: point(px(x), px(y + t)),
            size: size(px(t), px((h - t * 2.0).max(0.0))),
        },
        color,
    ));
    window.paint_quad(fill(
        Bounds {
            origin: point(px(x + w - t), px(y + t)),
            size: size(px(t), px((h - t * 2.0).max(0.0))),
        },
        color,
    ));
}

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
        '─' | '╌' | '┄' | '┈' | '═' => hline(window, x, x + w, if ch == '═' { heavy } else { light }),
        '━' => hline(window, x, x + w, heavy),
        '│' | '╎' | '┆' | '┊' | '║' => vline(window, y, y + h, if ch == '║' { heavy } else { light }),
        '┃' => vline(window, y, y + h, heavy),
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
