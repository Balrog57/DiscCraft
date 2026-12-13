/// Elementary stream parsing error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EsError(
    /// Human-readable error message.
    pub String,
);

impl std::fmt::Display for EsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for EsError {}

/// Timestamp clock used by this crate: 27 MHz.
pub const CLOCK_27M: i64 = 27_000_000;

/// Convert a 27 MHz timestamp to a 90 kHz timestamp.
pub fn to_90k(t: i64) -> i64 {
    t / 300
}

/// MPEG-2 video elementary stream parser.
pub mod mpeg2v;

/// AC-3 elementary stream parser.
pub mod ac3;

/// DTS elementary stream parser.
pub mod dts;

/// MPEG-1 Audio Layer II elementary stream parser.
pub mod mpa;

/// WAV to DVD LPCM parser.
pub mod wav;

pub use ac3::{Ac3Frame, Ac3Stream, parse_ac3};
pub use dts::{DtsFrame, DtsStream, parse_dts};
pub use mpa::{MpaStream, parse_mpa};
pub use mpeg2v::{
    FrameCounter, Picture, PictureType, SequenceInfo, VideoStream, parse_cut_video_reader,
    parse_video, parse_video_head, parse_video_reader, starts_whole,
};
pub use wav::{BD_LPCM_MAX_BITRATE, LpcmStream, parse_wav, parse_wav_for_bd};
