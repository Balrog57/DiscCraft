//! MPEG-2 video encoder (ISO/IEC 13818-2): I pictures for menu stills, and I/P sequences for titles.
//!
//! MP@ML at a DVD's size (720 x 480 / 720 x 576), and MP@HL / MP@H-14 for a Blu-ray's HD formats: 1920 x 1080 and
//! 1440 x 1080 as 59.94i / 50i ([`encoder::Format::Hd1080`], [`encoder::Format::Hd1440`]) or progressive at 23.976 /
//! 24, and 1280 x 720 progressive at 23.976 / 24 / 50 / 59.94 ([`encoder::Format::Hd720`],
//! [`encoder::Encoder::set_progressive`], M12.35).
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

mod bitwriter;
mod color;
mod dct;
pub mod encoder;
mod held;
mod longer;
mod lookahead;
mod motion;
mod opening;
mod pixels;
mod quant;
mod trellis;
mod vlc;

use std::error::Error;
use std::fmt;

pub use held::{HeldPicture, hold_start};
pub use longer::{hold_end, hold_still, without_last};
pub use opening::{close_start, without_leading};

/// Error returned by the encoder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodeError(pub String);

impl fmt::Display for EncodeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Error for EncodeError {}

/// Broadcast standard used for the still picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standard {
    /// 720x480 at 30000/1001 fps.
    Ntsc,
    /// 720x576 at 25 fps.
    Pal,
}

/// 4:2:0 studio-range frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame420 {
    /// Width in pixels.
    pub width: u16,
    /// Height in pixels.
    pub height: u16,
    /// Luma plane, row-major.
    pub y: Vec<u8>,
    /// Cb plane, row-major, half resolution.
    pub cb: Vec<u8>,
    /// Cr plane, row-major, half resolution.
    pub cr: Vec<u8>,
}

/// Options for encoding a single I-picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StillOptions {
    /// Target broadcast standard.
    pub standard: Standard,
    /// The most bytes it may take (at most the VBV buffer's 224 KiB): the picture is coded as finely as fits.
    pub max_bytes: usize,
    /// 16:9 display (aspect_ratio_information 3) instead of 4:3 (2).
    pub wide: bool,
}

impl Default for StillOptions {
    /// Default DVD-menu still options: NTSC, 224 KiB.
    fn default() -> Self {
        Self {
            standard: Standard::Ntsc,
            max_bytes: 224 * 1024,
            wide: false,
        }
    }
}

/// Convert RGB24 row-major data to a studio-range BT.601 4:2:0 frame.
pub fn rgb_to_frame420(width: u16, height: u16, rgb: &[u8]) -> Result<Frame420, EncodeError> {
    color::rgb_to_frame420(width, height, rgb)
}

/// [`rgb_to_frame420`] for an interlaced picture (M12.26): each chroma row is made of the lines of its own field.
pub fn rgb_to_frame420_fields(
    width: u16,
    height: u16,
    rgb: &[u8],
) -> Result<Frame420, EncodeError> {
    color::rgb_to_frame420_as(width, height, rgb, true)
}

/// Encode one 4:2:0 frame of a DVD's size as an MPEG-2 I picture, a sequence of its own (a menu's still):
/// [`encoder::Encoder::encode_still`]. M6.816: by the titles' encoder, as finely as fits; a coder of its own had
/// quantised every menu alike (scale 8), coarser than the titles' pictures.
pub fn encode_still(frame: &Frame420, options: &StillOptions) -> Result<Vec<u8>, EncodeError> {
    let encoder = encoder::Encoder::new(encoder::EncoderConfig {
        standard: options.standard,
        gop_size: 1,
        bitrate: STILL_RATE,
        max_bitrate: STILL_RATE,
        wide: options.wide,
        format: encoder::Format::Sd,
        pulldown: false,
    })?;
    encoder.encode_still(frame, options.max_bytes)
}

/// The bit rate in a still's sequence header: the most a DVD's video has.
pub(crate) const STILL_RATE: u32 = 9_800_000;
