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

/// M6.1051: the bytes of a stream that a parser asks for, a few at a time: of a file, which is not in memory.
type Bytes<'a> = dyn Fn(std::ops::Range<usize>) -> Result<Vec<u8>, EsError> + 'a;

/// The bytes of a stream in memory.
fn in_memory(data: &[u8]) -> impl Fn(std::ops::Range<usize>) -> Result<Vec<u8>, EsError> + '_ {
    |range| {
        let bytes = data.get(range).map(<[u8]>::to_vec);
        bytes.ok_or_else(|| EsError("past the end of the stream".to_string()))
    }
}

/// The bytes of a stream the multiplexer reads ([`crate::mux::FileBytes`]).
fn read_from(
    data: &dyn crate::mux::VideoBytes,
) -> impl Fn(std::ops::Range<usize>) -> Result<Vec<u8>, EsError> + '_ {
    |range| {
        data.bytes(range)
            .map_err(|error| EsError(error.to_string()))
    }
}

/// At most `most` of the `len` bytes of a stream, from the one at `from` on.
fn head(bytes: &Bytes<'_>, len: usize, from: usize, most: usize) -> Result<Vec<u8>, EsError> {
    bytes(from..from.saturating_add(most).min(len))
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

pub use ac3::{Ac3Frame, Ac3Stream, parse_ac3, parse_ac3_from};
pub use dts::{DtsForm, DtsFrame, DtsStream, parse_dts, parse_dts_from};
pub use mpa::{MpaStream, parse_mpa};
pub use mpeg2v::{
    FrameCounter, Picture, PictureType, SequenceInfo, VideoStream, parse_cut_video_reader,
    parse_video, parse_video_head, parse_video_reader, starts_whole,
};
pub use wav::{BD_LPCM_MAX_BITRATE, LpcmStream, WavSamples, open_wav, parse_wav, parse_wav_for_bd};
