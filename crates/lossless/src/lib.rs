//! Decoders of older lossless video formats, as a QuickTime, an AVI or a Matroska file carries them (M6.792):
//!
//! - [`animation`]: QuickTime Animation (`rle `), After Effects' and Final Cut's lossless movies.
//! - [`huffyuv`]: HuffYUV version 2 (`HFYU`), video captured from tape.
//! - [`utvideo`]: UT Video (`ULRG`, `ULRA`, `ULY0`, `ULY2`, `ULY4` and their BT.709 kinds).
//!
//! Written from descriptions of the formats in prose, named in the README; no other implementation was read
//! (AGENTS.md rule 3). What they leave open was settled by decoding streams ffmpeg made and comparing with ffmpeg's own
//! decoding (rule 9, an outside oracle). Every number read from a stream is checked: a broken frame is an error, never
//! a panic.
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

pub mod animation;
mod huffman;
pub mod huffyuv;
mod predict;
pub mod utvideo;

use std::error::Error as StdError;
use std::fmt;

/// The most pixels a picture may have (8192 x 4320): a hostile header asks for no more memory.
const MOST_PIXELS: u64 = 8192 * 4320;

/// Why a stream or a frame could not be decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The data breaks the format.
    Corrupt(&'static str),
    /// The data uses something these decoders do not decode.
    Unsupported(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Corrupt(what) => f.write_str(what),
            Self::Unsupported(what) => write!(f, "{what} is not supported"),
        }
    }
}

impl StdError for Error {}

/// A picture's samples, top row first, rows not padded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pixels {
    /// R, G, B, A, 8 bits each (A is 255 in a format without transparency).
    Rgba(Vec<u8>),
    /// Y', Cb, Cr planes, 8 bits a sample, the chroma `1 << h_shift` and `1 << v_shift` times smaller across and down.
    Yuv {
        /// The planes.
        planes: [Vec<u8>; 3],
        /// log2 of the chroma's horizontal subsampling.
        h_shift: u32,
        /// log2 of the chroma's vertical subsampling.
        v_shift: u32,
    },
}

/// A decoded picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// Its width in pixels.
    pub width: u32,
    /// Its height in pixels.
    pub height: u32,
    /// Its samples.
    pub pixels: Pixels,
}

/// `width` and `height` as sizes in memory, when a picture may be that large.
fn size(width: u32, height: u32) -> Result<(usize, usize), Error> {
    let refused = || Error::Unsupported(format!("a picture of {width} x {height}"));
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MOST_PIXELS {
        return Err(refused());
    }
    match (usize::try_from(width), usize::try_from(height)) {
        (Ok(width), Ok(height)) => Ok((width, height)),
        _ => Err(refused()),
    }
}
