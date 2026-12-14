//! DiscCraft エンジン（L4）。
//!
//! This crate owns the interactive editing session, the command registry, and
//! undo/redo state. It operates on the serializable document model from
//! `disccraft-project` and exposes commands in the same shape as FilmCraft's
//! `CommandSpec`.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use serde_json::Value;

mod commands;
mod gop;
pub mod metadata;
pub mod metadata_edit;
mod old_lengths;
mod own_files;
mod params;
mod player;
mod session;
mod small_pictures;
mod time_stretch;
mod undecoded;
pub mod waveform;
pub mod xmp_schemas;

/// Keeps what media files were found to be (length, picture size, thumbnails) in `dir` between runs, so a long
/// video is not read again each time (`disccraft_transcode::enable_probe_cache`). Called by an application once
/// at start.
pub fn enable_media_cache(dir: &std::path::Path) {
    disccraft_transcode::enable_probe_cache(dir);
}

/// The folder of the media cache ([`enable_media_cache`]), when one is kept.
#[must_use]
pub fn media_cache_dir() -> Option<std::path::PathBuf> {
    disccraft_transcode::probe_cache_dir()
}

/// Empties the media cache (Encore's Preferences ▸ Media ▸ Media Cache Database ▸ Clean): what was remembered of
/// media files is forgotten and read again when next needed. Returns how many files went.
pub fn clear_media_cache() -> usize {
    disccraft_transcode::clear_probe_cache()
}

/// Reads a media file again that could not be opened while another program held it (M6.1062).
pub use disccraft_transcode::open_again as open_media_again;
pub use player::{
    AudioFeed, FrameLoader, FrameRequest, FrameSource, MAX_HEARD_SPEED, Player, PlayerAudio,
    PlayerAudioPart, PlayerFrame, PlayerStatus, audio_stream_count, audio_track_parts, kept_fields,
    remember_timeline_picture, remembered_timeline_picture,
};
pub use session::{Session, UNDO_LIMIT};
pub use undecoded::{UndecodedMessage, is_dts_track, undecoded_file_message, undecoded_message};

/// Result type returned by engine commands.
pub type CommandResult = Result<Value, String>;

/// A declarative engine command.
#[derive(Clone, Copy)]
pub struct CommandSpec {
    /// Stable command id, for example `timeline.addChapter`.
    pub id: &'static str,
    /// Human-readable label.
    pub label: &'static str,
    /// Menu paths. An empty slice means the command is hidden from menus.
    pub menu: &'static [&'static str],
    /// Optional keyboard shortcut.
    pub shortcut: Option<&'static str>,
    /// Short parameter description intended for agents.
    pub params: &'static str,
    /// Returns `Err(reason)` when the command cannot currently run.
    pub enabled: fn(&Session) -> Result<(), String>,
    /// Executes the command.
    pub run: fn(&mut Session, &Value) -> CommandResult,
    /// Whether the command is an undoable project edit.
    pub journal: bool,
}

pub use commands::{NO_DOLBY_DIGITAL, NOT_IN_CLIP, commands, find_command, take_bluray_subtitle};
pub use own_files::{clean_up as clean_up_left_files, subtitle_folder_of};
