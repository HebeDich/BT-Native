//! `bt-terminal`: `alacritty_terminal` headless emulator, asciicast v1/v2 session recorder & player,
//! OxideTerm shell integration (OSC 133/633/7), semantic output highlighting, regex triggers,
//! plaintext session logger, and native GPU-accelerated GPUI `TerminalView`.

pub mod cache;
pub mod emulator;
pub mod highlight;
pub mod logger;
pub mod palette;
pub mod recorder;
pub mod semantic;
pub mod transfer;
pub mod triggers;
pub mod view;

pub use cache::{
    CommandHistorySuggester, RowDecorationCache, SynchronizedOutputBuffer, TerminalVisibility,
    TerminalWorkPolicy,
};
pub use emulator::{
    GridSize, RenderCell, RenderCursor, TerminalEmulator, TerminalSnapshot, encode_keystroke,
    encode_special_keystroke, encode_special_keystroke_with_options,
};
pub use highlight::{CellHighlightOverride, DetectedUrl, LinkKind, OutputHighlighter};
pub use logger::SessionLogger;
pub use palette::TerminalPalette;
pub use recorder::{CastFrame, CastHeader, CastRecording, SessionRecorder};
pub use semantic::{CommandBlock, SemanticSignal, SemanticTracker};
pub use transfer::{
    TransferDetector, TransferTrigger, ZMODEM_CANCEL_SEQ, run_trzsz_download, run_trzsz_upload,
    trzsz_cancel_action_frame,
};
pub use triggers::{FiredTrigger, TriggerEngine, strip_ansi_escapes};
pub use view::{TerminalActionEvent, TerminalView, TerminalViewOptions, TransferEvent};
