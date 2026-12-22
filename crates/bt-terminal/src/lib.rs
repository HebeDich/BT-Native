//! `bt-terminal`: `alacritty_terminal` headless emulator, asciicast v1/v2 recorder & player,
//! OxideTerm-compatible semantic hooks, and native GPU-accelerated GPUI `TerminalView`.

pub mod emulator;
pub mod palette;
pub mod recorder;
pub mod transfer;
pub mod view;

pub use emulator::{
    GridSize, RenderCell, RenderCursor, TerminalEmulator, TerminalSnapshot, encode_keystroke,
    encode_special_keystroke,
};
pub use palette::TerminalPalette;
pub use recorder::{CastFrame, CastHeader, CastRecording, SessionRecorder};
pub use transfer::{
    TransferDetector, TransferTrigger, ZMODEM_CANCEL_SEQ, run_trzsz_download, run_trzsz_upload,
    trzsz_cancel_action_frame,
};
pub use view::{TerminalActionEvent, TerminalView, TransferEvent};
