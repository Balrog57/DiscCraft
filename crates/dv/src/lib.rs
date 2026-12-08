//! DV decoding: the 25 Mb/s frames of IEC 61834-2 (consumer DV and DVCAM) and SMPTE 314M (DVCPRO), SMPTE 314M's
//! 50 Mb/s (DVCPRO50, 4:2:2), and SMPTE ST 370's 100 Mb/s (DVCPRO HD: 1080/60i, 1080/50i, 720/60p, 720/50p), as a
//! camera records them and a computer captures them into an AVI, a MOV, an MXF or a raw `.dv` file.
//!
//! - [`header`]: the frame's system (525/60 or 625/50; DVCPRO HD's 60 or 50 Hz), colour sampling and picture shape.
//! - [`decode_video`]: the picture (720 × 480 or 720 × 576; DVCPRO HD 1280 × 1080, 1440 × 1080 or 960 × 720, shown
//!   16:9 wider; 8-bit Y'CbCr).
//! - [`decode_audio`]: the sound carried in the frame: 16-bit at 48, 44.1 or 32 kHz, or a camcorder's 12-bit 32 kHz.
//!
//! Written from ITU-R BT.1618-1, SMPTE 314M-2005 and SMPTE ST 370:2013 (see the README for what comes from where); no
//! other DV implementation was read (AGENTS.md rule 3). Every length and number read from a frame is checked: a broken
//! frame gives a picture with the broken blocks grey, or an error, never a panic.
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

mod audio;
mod hd;
mod video;
mod vlc;

use std::error::Error;
use std::fmt;

pub use audio::{Audio, decode_audio, decode_audio_pair};
pub use video::{Layout, Picture};

/// Bytes of a DIF block.
pub const DIF_BLOCK: usize = 80;
/// Bytes of a DIF sequence (150 DIF blocks).
pub const SEQUENCE: usize = 150 * DIF_BLOCK;
/// Bytes of the longest frame: DVCPRO HD's 1080/50i, four channels of 12 DIF sequences.
pub const LONGEST_FRAME: usize = 4 * 12 * SEQUENCE;

/// An error from reading a DV frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DvError(pub String);

impl fmt::Display for DvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DV: {}", self.0)
    }
}

impl Error for DvError {}

/// The television system of a frame. For DVCPRO HD, the 60 Hz system (10 DIF sequences a channel) is `Lines525` and
/// the 50 Hz one (12) `Lines625`; [`Header`] gives its picture's size and rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    /// 525 lines, 29.97 frames a second: 480 picture lines, 10 DIF sequences.
    Lines525,
    /// 625 lines, 25 frames a second: 576 picture lines, 12 DIF sequences.
    Lines625,
}

impl System {
    /// DIF sequences in a frame.
    #[must_use]
    pub fn sequences(self) -> usize {
        match self {
            System::Lines525 => 10,
            System::Lines625 => 12,
        }
    }

    /// Bytes in a frame.
    #[must_use]
    pub fn frame_bytes(self) -> usize {
        self.sequences() * SEQUENCE
    }

    /// Picture lines.
    #[must_use]
    pub fn height(self) -> usize {
        match self {
            System::Lines525 => 480,
            System::Lines625 => 576,
        }
    }

    /// Frames a second as a fraction.
    #[must_use]
    pub fn frame_rate(self) -> (u32, u32) {
        match self {
            System::Lines525 => (30_000, 1_001),
            System::Lines625 => (25, 1),
        }
    }
}

/// How the colour difference of a frame is sampled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sampling {
    /// A sample every 4 pixels on every line: 525/60, and SMPTE 314M's 625/50 (DVCPRO).
    C411,
    /// A sample every 2 pixels on every other line: IEC 61834's 625/50 (consumer DV and DVCAM).
    C420,
    /// A sample every 2 pixels on every line: the 50 Mb/s structure (DVCPRO50), its frame in two channels, and
    /// DVCPRO HD.
    C422,
}

/// DVCPRO HD's line structures (SMPTE ST 370:2013, 100 Mb/s; M6.712).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hd {
    /// 1080 lines, interlaced (1080/60i, 1080/50i): a frame of four channels of DIF sequences, its picture 1 280 × 1 080
    /// (60 Hz) or 1 440 × 1 080 (50 Hz) shown 1 920 wide (§4.1.1.3).
    Lines1080,
    /// 720 lines, progressive (720/60p, 720/50p): a DIF frame of four channels holds two pictures, the first in its
    /// channels 0 and 1, the second in 2 and 3 (§3.1.4, §4.1.3.2). A frame here is one picture: two channels,
    /// 960 × 720 shown 1 280 wide, at 59.94 or 50 a second.
    Lines720 {
        /// The picture is the second of its DIF frame (its channels are 2 and 3: the DIF blocks' FSP bit is 0).
        second: bool,
        /// The DIF frame shows one of its two pictures twice (the VAUX source control pack's FF = 0, Table 17): which,
        /// `false` the first (FS = 1) and `true` the second; `None` when it shows both in turn.
        twice: Option<bool>,
    },
}

/// How a frame's two fields are scanned (the VAUX source control pack's IL and FS flags, BT.1618-1 Table 14; for
/// DVCPRO HD its FS flag, ST 370 Table 16, where field 1 is the upper field).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scan {
    /// Interlaced, field 1 output first (FS = 1). Field 1 is the lower field of the frame (the first line of each
    /// pair of a DCT block's lines belongs to field 2, Fig. 15): DV's usual order, and the order without the pack.
    LowerFieldFirst,
    /// Interlaced, field 2 (the upper field) output first (FS = 0).
    UpperFieldFirst,
    /// Not interlaced (IL = 0).
    Progressive,
}

/// What a frame's header and auxiliary data say about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub system: System,
    pub sampling: Sampling,
    /// The picture is 16:9 (squeezed into the 720 pixels), not 4:3. DVCPRO HD's always is.
    pub wide: bool,
    /// How its fields are scanned.
    pub scan: Scan,
    /// DVCPRO HD (M6.712): its line structure; `None` for the 25 and 50 Mb/s formats.
    pub hd: Option<Hd>,
}

impl Header {
    /// Channels of DIF sequences in a frame: 4 for DVCPRO HD 1080 (2 for a 720-line picture), 2 for 50 Mb/s (4:2:2),
    /// else 1.
    #[must_use]
    pub fn channels(&self) -> usize {
        match self.hd {
            Some(Hd::Lines1080) => 4,
            Some(Hd::Lines720 { .. }) => 2,
            None if self.sampling == Sampling::C422 => 2,
            None => 1,
        }
    }

    /// Bytes in a frame: 120 000 / 144 000, twice that at 50 Mb/s, four times for DVCPRO HD 1080 (twice for a 720-line
    /// picture).
    #[must_use]
    pub fn frame_bytes(&self) -> usize {
        self.system.frame_bytes() * self.channels()
    }

    /// Pixels a line of the picture as coded: 720; DVCPRO HD 1 280 (1080/60i), 1 440 (1080/50i) or 960 (720 lines).
    #[must_use]
    pub fn width(&self) -> usize {
        match (self.hd, self.system) {
            (None, _) => 720,
            (Some(Hd::Lines1080), System::Lines525) => 1_280,
            (Some(Hd::Lines1080), System::Lines625) => 1_440,
            (Some(Hd::Lines720 { .. }), _) => 960,
        }
    }

    /// Lines of the picture: 480 or 576; DVCPRO HD 1 080 or 720.
    #[must_use]
    pub fn height(&self) -> usize {
        match self.hd {
            None => self.system.height(),
            Some(Hd::Lines1080) => 1_080,
            Some(Hd::Lines720 { .. }) => 720,
        }
    }

    /// Frames (pictures) a second as a fraction: the system's, but 59.94 or 50 for DVCPRO HD's 720 lines.
    #[must_use]
    pub fn frame_rate(&self) -> (u32, u32) {
        match (self.hd, self.system) {
            (Some(Hd::Lines720 { .. }), System::Lines525) => (60_000, 1_001),
            (Some(Hd::Lines720 { .. }), System::Lines625) => (50, 1),
            _ => self.system.frame_rate(),
        }
    }
}

/// Whether `bytes` start like a DV frame: a header DIF block, then the two subcode blocks and the first VAUX block.
#[must_use]
pub fn sniff(bytes: &[u8]) -> bool {
    let section = |block: usize| bytes.get(block * DIF_BLOCK).map(|&id| id >> 5);
    let header = bytes
        .get(..3)
        .is_some_and(|id| id[0] >> 5 == 0 && id[1] >> 4 == 0 && id[2] == 0);
    header && section(1) == Some(1) && section(2) == Some(1) && section(3) == Some(2)
}

/// Reads the header of the DV frame `frame` (its first DIF sequence is enough; [`Header::frame_bytes`] says how
/// long the whole frame is).
///
/// # Errors
/// When the bytes do not start with a header DIF block, or are shorter than a DIF sequence.
pub fn header(frame: &[u8]) -> Result<Header, DvError> {
    let block = frame
        .get(..8)
        .ok_or_else(|| DvError("the frame is too short".to_owned()))?;
    if block[0] >> 5 != 0 {
        return Err(DvError(
            "the frame does not start with a header DIF block".to_owned(),
        ));
    }
    // DSF: 12 DIF sequences (625/50) or 10 (525/60).
    let system = if block[3] & 0x80 != 0 {
        System::Lines625
    } else {
        System::Lines525
    };
    if frame.len() < SEQUENCE {
        return Err(DvError(format!(
            "the frame has {} bytes, less than a DIF sequence",
            frame.len()
        )));
    }
    // The VAUX source pack's signal type: 4:2:2 is the 50 Mb/s structure of two channels; DVCPRO HD's (ST 370
    // Table 14) 10100 (10101: 1 035 active lines) is 1080 lines, 11000 720. Otherwise APT 000 is IEC 61834 (625/50 in
    // 4:2:0); 001 is SMPTE 314M (4:1:1 in both systems).
    let signal = vaux_pack(frame, system, 0x60).map(|pack| pack[3] & 0x1F);
    // The VAUX source control pack (Table 14): PC2's display select mode (010 is 16:9), PC3's frame/field flag (bit 7),
    // interlace flag (bit 4) and first/second field flag (bit 6).
    let control = vaux_pack(frame, system, 0x61);
    let flags = control.map(|pack| pack[3]);
    if let Some(signal @ (0b10100 | 0b10101 | 0b11000)) = signal {
        // DVCPRO HD: always 16:9. 1080 lines: field 1 (the upper) first when FS = 1 or without the pack (Table 16).
        // 720 lines: progressive; the picture's channels by the FSP bit of its first DIF block's ID (Table 5).
        let hd = if signal == 0b11000 {
            Hd::Lines720 {
                second: block[1] & 0x04 == 0,
                twice: flags
                    .filter(|flags| flags & 0x80 == 0)
                    .map(|flags| flags & 0x40 == 0),
            }
        } else {
            Hd::Lines1080
        };
        let scan = match (hd, flags) {
            (Hd::Lines720 { .. }, _) => Scan::Progressive,
            (_, Some(flags)) if flags & 0x40 == 0 => Scan::LowerFieldFirst,
            _ => Scan::UpperFieldFirst,
        };
        return Ok(Header {
            system,
            sampling: Sampling::C422,
            wide: true,
            scan,
            hd: Some(hd),
        });
    }
    let sampling = if signal == Some(0b00100) {
        Sampling::C422
    } else {
        match (system, block[4] & 0x07) {
            (System::Lines625, 0) => Sampling::C420,
            _ => Sampling::C411,
        }
    };
    let wide = control.is_some_and(|pack| pack[2] & 0x07 == 0b010);
    let scan = match flags {
        Some(flags) if flags & 0x10 == 0 => Scan::Progressive,
        Some(flags) if flags & 0x40 == 0 => Scan::UpperFieldFirst,
        _ => Scan::LowerFieldFirst,
    };
    Ok(Header {
        system,
        sampling,
        wide,
        scan,
        hd: None,
    })
}

/// The first VAUX pack whose header is `id` (fifteen 5-byte packs in each VAUX DIF block, Fig. 7).
fn vaux_pack(frame: &[u8], system: System, id: u8) -> Option<[u8; 5]> {
    for sequence in 0..system.sequences() {
        for block in 3..6 {
            let start = sequence * SEQUENCE + block * DIF_BLOCK + 3;
            for pack in 0..15 {
                let at = start + 5 * pack;
                if let Some(bytes) = frame.get(at..at + 5)
                    && bytes[0] == id
                {
                    let mut found = [0u8; 5];
                    found.copy_from_slice(bytes);
                    return Some(found);
                }
            }
        }
    }
    None
}

/// Decodes the picture of the DV frame `frame`.
///
/// # Errors
/// As [`header`].
pub fn decode_video(frame: &[u8]) -> Result<Picture, DvError> {
    let header = header(frame)?;
    match header.hd {
        Some(hd) => hd::decode(frame, &header, hd),
        None => video::decode(frame, &header),
    }
}
