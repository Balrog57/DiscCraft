//! DVD subpicture unit encoder and decoder.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use std::fmt;

mod changes;
mod decode;
mod encode;
mod rle;

pub use changes::{ColumnChange, LineChange, changed_color_positions};
pub use decode::{Look, decode_looks, decode_spu};
pub use encode::encode_spu;

pub(crate) const MAX_SPU_SIZE: usize = 53_220;
pub(crate) const MAX_WIDTH: u16 = 720;
pub(crate) const MAX_HEIGHT: u16 = 576;
pub(crate) const MAX_PIXELS: usize = 720 * 576;
pub(crate) const MAX_DCSQS: usize = 64;

/// Error returned by SPU encoding and decoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpuError(pub String);

impl fmt::Display for SpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for SpuError {}

pub(crate) fn spu_error(msg: &str) -> SpuError {
    SpuError(msg.to_string())
}

/// Row-major 2-bit subpicture bitmap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bitmap {
    /// Bitmap width in pixels.
    pub width: u16,
    /// Bitmap height in pixels.
    pub height: u16,
    /// Pixel values, each in `0..=3`.
    pub pixels: Vec<u8>,
}

/// Display parameters for one SPU.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpuParams {
    /// Left coordinate of the display area.
    pub x: u16,
    /// Top coordinate of the display area.
    pub y: u16,
    /// Palette index for pixel values 0..=3.
    pub colors: [u8; 4],
    /// Alpha value for pixel values 0..=3.
    pub alpha: [u8; 4],
    /// Whether display is forced.
    pub forced: bool,
    /// Optional delay for a stop command.
    pub stop_delay: Option<u16>,
}

/// A decoded SPU.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedSpu {
    /// Decoded bitmap.
    pub bitmap: Bitmap,
    /// Decoded display parameters. A unit that changes its colours or contrasts while it is up (M6.833) has those it
    /// shows the longest.
    pub params: SpuParams,
    /// The lines in which the pixel values stand for other colours and contrasts (CHG_COLCON).
    pub changes: Vec<LineChange>,
}

impl DecodedSpu {
    /// The unit as an SPU byte string, with its colour changes.
    ///
    /// # Errors
    ///
    /// As [`encode_spu`]; also when the colour changes do not fit in a command.
    pub fn encode(&self) -> Result<Vec<u8>, SpuError> {
        encode::encode_changed(&self.bitmap, &self.params, &self.changes)
    }

    /// What each pixel shows, line by line: its palette index in the high four bits, its alpha value in the low ones.
    #[must_use]
    pub fn shown(&self) -> Vec<u8> {
        let of = |colors: &[u8; 4], alpha: &[u8; 4], value: u8| {
            let value = usize::from(value & 3);
            let color = colors.get(value).copied().unwrap_or(0) & 15;
            color << 4 | alpha.get(value).copied().unwrap_or(0).min(15)
        };
        let mut shown = Vec::with_capacity(self.bitmap.pixels.len());
        let lines = self
            .bitmap
            .pixels
            .chunks(usize::from(self.bitmap.width).max(1));
        for (line, pixels) in lines.enumerate() {
            let line = line.saturating_add(usize::from(self.params.y));
            let mut changes = self
                .changes
                .iter()
                .find(|change| (change.first.into()..=change.last.into()).contains(&line))
                .map_or(&[][..], |change| &change.columns)
                .iter()
                .peekable();
            let (mut colors, mut alpha) = (&self.params.colors, &self.params.alpha);
            for (column, value) in pixels.iter().enumerate() {
                let column = column.saturating_add(usize::from(self.params.x));
                while let Some(change) =
                    changes.next_if(|change| usize::from(change.column) <= column)
                {
                    (colors, alpha) = (&change.colors, &change.alpha);
                }
                shown.push(of(colors, alpha, *value));
            }
        }
        shown
    }
}

/// Convert a 90 kHz timestamp to SPU delay units, saturating to `u16`.
pub fn spu_delay_from_90k(t: u32) -> u16 {
    let v = t / 1024;
    if v > u32::from(u16::MAX) {
        u16::MAX
    } else {
        v as u16
    }
}

#[cfg(test)]
mod tests {
    use crate::{SpuError, spu_delay_from_90k};

    #[test]
    fn delay_conversion() {
        assert_eq!(spu_delay_from_90k(0), 0);
        assert_eq!(spu_delay_from_90k(1023), 0);
        assert_eq!(spu_delay_from_90k(1024), 1);
        assert_eq!(spu_delay_from_90k(u32::MAX), u16::MAX);
    }

    #[test]
    fn error_display() {
        let e = SpuError("bad".to_string());
        assert_eq!(e.to_string(), "bad");
    }
}
