//! DVD VM simulator for written VIDEO_TS folders, and the HDMV interpreter for written BDMV folders.
//!
//! This crate loads a VIDEO_TS folder through the project IFO readers and
//! executes the navigation subset documented in `docs/formats/dvd-video.md`; a BDMV folder ([`load_bdmv`]) runs in
//! [`BdVm`], the HDMV subset documented in `docs/formats/bdmv.md` (プレビューでの読み戻し). [`verify_disc`] checks a
//! built disc's structure (M6.710).
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]
#![forbid(unsafe_code)]
#![deny(clippy::cognitive_complexity)]
#![warn(missing_docs)]

use thiserror::Error;

mod bd;
mod exec;
mod explore;
mod files;
mod model;
mod verify;

pub use bd::{
    BdDisc, BdLocation, BdMenu, BdMenuView, BdPlaylist, BdState, BdVm, load_bdmv, load_bdmv_from,
};
pub use exec::{Key, Location, Registers, Vm};
pub use explore::{Report, explore};
pub use files::DiscFiles;
pub use model::{
    ButtonModel, CellCommand, Cmd, DiscModel, MenuPgcModel, ParentalModel, TitleModel,
    TitleSetModel, load_video_ts, load_video_ts_from,
};
pub use verify::{DiscFormat, Problem, Severity, VerifyReport, counted, verify_disc, verify_files};

/// Errors returned by the DVD VM simulator.
#[derive(Debug, Error)]
pub enum VmError {
    /// A file system error occurred while loading a VIDEO_TS folder.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// An IFO file could not be parsed.
    #[error("IFO error: {0}")]
    Ifo(String),

    /// Navigation data or a command argument is invalid.
    #[error("invalid: {0}")]
    Invalid(String),

    /// A VM command outside the supported subset was encountered.
    #[error("unsupported command: {0}")]
    Unsupported(String),

    /// Navigation fell off the end of a command chain without a final state.
    #[error("dead end")]
    DeadEnd,

    /// Navigation executed more than the allowed number of steps without user input.
    #[error("loop")]
    Loop,
}

pub(crate) fn invalid(msg: &str) -> VmError {
    VmError::Invalid(msg.to_string())
}
