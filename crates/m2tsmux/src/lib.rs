//! BDAV TS（m2ts）の多重化と、1 つのストリームの PES の読み戻し（[`pes_payloads`]。ISO/IEC 13818-1 の
//! トランスポートパケットと PES の形）。
//!
//! 層: L0（docs/architecture.md §5）。資料は crate の README を参照。
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

mod buffer;
mod lpcm;
mod mux;
mod packet;
#[cfg(test)]
mod player_tests;
mod psi;
mod read;
mod room;

pub use lpcm::{
    BdLpcmFormat, LpcmSource, LpcmUnits, bd_lpcm_layout, bd_lpcm_stored, bd_lpcm_units,
    bd_lpcm_units_of, read_bd_lpcm_header,
};
pub use mux::{STOPPED, mux_m2ts, mux_m2ts_stoppable, mux_m2ts_with, plan_m2ts};
pub use read::pes_payloads;
pub use room::{Buffer, Picture, Room, Sound, unit_packets};

use std::fmt;

/// PID of the program map table.
pub const PMT_PID: u16 = 0x0100;
/// PID that carries the program clock reference (adaptation-field-only packets).
pub const PCR_PID: u16 = 0x1001;
/// PID of the primary video stream.
pub const VIDEO_PID: u16 = 0x1011;
/// PID of the first primary audio stream (the n-th uses `AUDIO_PID + n`).
pub const AUDIO_PID: u16 = 0x1100;
/// PID of the first presentation graphics stream.
pub const PG_PID: u16 = 0x1200;
/// PID of the first interactive graphics stream.
pub const IG_PID: u16 = 0x1400;

/// Size of one source packet (`TP_extra_header` + transport packet).
pub const SOURCE_PACKET_SIZE: usize = 192;
/// Number of source packets in one aligned unit (6144 bytes).
pub const ALIGNED_UNIT_PACKETS: u32 = 32;

/// Error raised while multiplexing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct M2tsError(pub String);

impl fmt::Display for M2tsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for M2tsError {}

/// Kind of an elementary stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    /// MPEG-2 video.
    Mpeg2Video,
    /// H.264 / AVC video (Annex B access units).
    H264Video,
    /// BD LPCM audio (units already carry the 4-byte BD LPCM header).
    Lpcm,
    /// AC-3 audio.
    Ac3,
    /// DTS audio (core frames, M6.348).
    Dts,
    /// Presentation graphics (one segment per unit).
    Pgs,
    /// Interactive graphics (one segment per unit).
    Igs,
}

impl StreamKind {
    /// Return the PMT `stream_type`.
    #[must_use]
    pub fn stream_type(self) -> u8 {
        match self {
            Self::Mpeg2Video => 0x02,
            Self::H264Video => 0x1B,
            Self::Lpcm => 0x80,
            Self::Ac3 => 0x81,
            Self::Dts => 0x82,
            Self::Pgs => 0x90,
            Self::Igs => 0x91,
        }
    }

    /// Return the PES `stream_id`.
    #[must_use]
    pub fn stream_id(self) -> u8 {
        match self {
            Self::Mpeg2Video | Self::H264Video => 0xE0,
            Self::Lpcm | Self::Ac3 | Self::Dts | Self::Pgs | Self::Igs => 0xBD,
        }
    }

    /// Return whether this is a video stream (unbounded PES, EP map).
    #[must_use]
    pub fn is_video(self) -> bool {
        matches!(self, Self::Mpeg2Video | Self::H264Video)
    }

    /// Return whether this is a graphics stream (subtitles, menus and pop-ups).
    #[must_use]
    pub fn is_graphics(self) -> bool {
        matches!(self, Self::Pgs | Self::Igs)
    }
}

/// One access unit (or audio frame, or graphics segment) to put in one PES packet.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EsUnit {
    /// Presentation time stamp, 90 kHz.
    pub pts: u64,
    /// Decoding time stamp, 90 kHz (equal to `pts` when there is no separate DTS).
    pub dts: u64,
    /// PES payload.
    pub data: Vec<u8>,
    /// Whether decoding can start here (an I picture with its sequence header).
    pub random_access: bool,
}

/// Where a stream's unit data comes from when its units do not hold it ([`mux_m2ts_with`]): read one unit at a
/// time, as the multiplexer writes it.
pub trait UnitData {
    /// Unit `unit`'s bytes.
    ///
    /// # Errors
    ///
    /// When they cannot be read.
    fn read(&self, unit: usize) -> std::io::Result<Vec<u8>>;
    /// Unit `unit`'s length in bytes; of video (whose PES packets do not say theirs), no less than it is: what it takes to
    /// send is planned by it.
    fn len(&self, unit: usize) -> usize;
    /// How many bytes [`UnitData::read`] gives of unit `unit` (M6.1052: what [`plan_m2ts`] asks). Read to know it, unless
    /// the source does.
    ///
    /// # Errors
    ///
    /// When they cannot be read.
    fn size(&self, unit: usize) -> std::io::Result<usize> {
        self.read(unit).map(|data| data.len())
    }
}

/// One elementary stream of the clip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EsInput {
    /// Transport stream PID.
    pub pid: u16,
    /// Stream kind.
    pub kind: StreamKind,
    /// Units in decoding order.
    pub units: Vec<EsUnit>,
}

/// Multiplexer settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MuxConfig {
    /// Transport rate in bits per second (BD-ROM maximum 48 Mbps).
    pub mux_rate: u32,
}

impl Default for MuxConfig {
    fn default() -> Self {
        Self {
            mux_rate: 48_000_000,
        }
    }
}

/// One entry point of the video stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EpEntry {
    /// PTS of the random access unit, 90 kHz.
    pub pts: u64,
    /// Number of the source packet that starts its PES packet.
    pub spn: u32,
    /// How many source packets there are from that one to the last of its picture, both counted: what a player reads to
    /// have the whole picture.
    pub picture_packets: u32,
}

/// What the multiplexer wrote.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct M2tsLayout {
    /// Number of source packets written (a multiple of 32).
    pub source_packets: u32,
    /// Entry points of the first video stream.
    pub ep_map: Vec<EpEntry>,
    /// PID of the stream the EP map refers to.
    pub ep_pid: u16,
    /// Packets that arrived after their decoding time (should be 0).
    pub late_packets: u32,
    /// M6.1031: the decoding time (90 kHz) of the first of them.
    pub late_at: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::StreamKind;

    /// M6.348: DTS is stream type 0x82 in private stream 1, an audio stream.
    #[test]
    fn dts_is_a_private_stream_of_type_0x82() {
        assert_eq!(StreamKind::Dts.stream_type(), 0x82);
        assert_eq!(StreamKind::Dts.stream_id(), 0xBD);
        assert!(!StreamKind::Dts.is_video());
    }
}
