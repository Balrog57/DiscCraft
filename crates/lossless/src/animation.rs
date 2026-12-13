//! QuickTime Animation (`rle `): the lines of a picture that changed since the one before, each as pixels skipped,
//! copied and repeated. 8 bits (a palette or grey), 16 (5 bits a colour), 24 and 32 bits (with transparency) a pixel.

use crate::{Error, Picture, Pixels};

/// A stream's decoder, which keeps the picture from frame to frame.
pub struct Decoder {
    width: usize,
    height: usize,
    depth: Depth,
    /// R, G, B, A.
    rgba: Vec<u8>,
}

/// How a pixel is written.
enum Depth {
    /// Four pixels at a time, each a number in these colours.
    Palette(Box<[[u8; 3]; 256]>),
    /// Two bytes: a bit not used, then 5 bits each of red, green and blue.
    Rgb555,
    /// Three bytes: red, green, blue.
    Rgb,
    /// Four bytes: transparency, red, green, blue.
    Argb,
}

impl Depth {
    /// How many bytes are read at a time, and how many pixels they are.
    fn group(&self) -> (usize, usize) {
        match self {
            Self::Palette(_) => (4, 4),
            Self::Rgb555 => (2, 1),
            Self::Rgb => (3, 1),
            Self::Argb => (4, 1),
        }
    }

    /// Writes the pixels of `group` at the start of `to` (R, G, B, A), those that fit.
    fn put(&self, group: &[u8], to: &mut [u8]) {
        if let Self::Palette(colours) = self {
            for (to, index) in to.as_chunks_mut::<4>().0.iter_mut().zip(group) {
                let [r, g, b] = colours
                    .get(usize::from(*index))
                    .copied()
                    .unwrap_or_default();
                *to = [r, g, b, 255];
            }
            return;
        }
        let Some((to, _)) = to.split_first_chunk_mut::<4>() else {
            return;
        };
        match *group {
            [high, low] => {
                let value = u16::from_be_bytes([high, low]);
                let wide = |shift: u16| {
                    let five = u8::try_from((value >> shift) & 31).unwrap_or(0);
                    (five << 3) | (five >> 2)
                };
                *to = [wide(10), wide(5), wide(0), 255];
            }
            [r, g, b] => *to = [r, g, b, 255],
            [a, r, g, b] => *to = [r, g, b, a],
            _ => {}
        }
    }
}

impl Decoder {
    /// A decoder of pictures of `width` by `height`, `depth` bits a pixel as the sample description says it (40 is 8
    /// bits of grey), with the colours `palette` of its colour table when it has one (else QuickTime's own 256).
    ///
    /// # Errors
    ///
    /// When the depth is one of the old ones under 8 bits, or none of QuickTime's.
    pub fn new(
        width: u32,
        height: u32,
        depth: u16,
        palette: &[(u8, [u8; 3])],
    ) -> Result<Self, Error> {
        let (columns, lines) = crate::size(width, height)?;
        let depth = match depth {
            8 => {
                let mut colours = Box::new(standard_colours());
                for (index, colour) in palette {
                    if let Some(entry) = colours.get_mut(usize::from(*index)) {
                        *entry = *colour;
                    }
                }
                Depth::Palette(colours)
            }
            // 0 is white.
            40 => Depth::Palette(Box::new(std::array::from_fn(|index| {
                [255 - u8::try_from(index).unwrap_or(255); 3]
            }))),
            16 => Depth::Rgb555,
            24 => Depth::Rgb,
            32 => Depth::Argb,
            other => {
                return Err(Error::Unsupported(format!(
                    "QuickTime Animation of {other} bits a pixel"
                )));
            }
        };
        let empty = if matches!(depth, Depth::Argb) {
            [0; 4]
        } else {
            [0, 0, 0, 255]
        };
        Ok(Self {
            width: columns,
            height: lines,
            depth,
            rgba: empty.repeat(columns * lines),
        })
    }

    /// The picture once `frame` has changed it.
    ///
    /// # Errors
    ///
    /// When the frame is cut short or is not as the format has it. The picture keeps what came before that.
    pub fn decode(&mut self, frame: &[u8]) -> Result<Picture, Error> {
        self.update(frame)?;
        Ok(Picture {
            width: u32::try_from(self.width).unwrap_or(0),
            height: u32::try_from(self.height).unwrap_or(0),
            pixels: Pixels::Rgba(self.rgba.clone()),
        })
    }

    fn update(&mut self, frame: &[u8]) -> Result<(), Error> {
        // Its length (4 bytes), then whether the lines it changes are named. A frame too short for any changes nothing.
        if frame.len() < 8 {
            return Ok(());
        }
        let mut data = Data(frame.get(4..).unwrap_or_default());
        let (first, count) = if data.word()? & 8 == 0 {
            (0, self.height)
        } else {
            let first = usize::from(data.word()?);
            let _ = data.word()?;
            let count = usize::from(data.word()?);
            let _ = data.word()?;
            (first, count)
        };
        let row_bytes = self.width * 4;
        for line in first..first.saturating_add(count).min(self.height) {
            // The numbers are one more than the pixels they skip; 0 ends the frame.
            let skip = data.byte()?;
            if skip == 0 {
                break;
            }
            let row = self
                .rgba
                .get_mut(line * row_bytes..(line + 1) * row_bytes)
                .ok_or(Error::Corrupt("a line outside the picture"))?;
            line_of(&mut data, &self.depth, row, usize::from(skip - 1))?;
        }
        Ok(())
    }
}

/// A frame's bytes yet to read.
struct Data<'a>(&'a [u8]);

impl<'a> Data<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], Error> {
        let (taken, rest) = self
            .0
            .split_at_checked(count)
            .ok_or(Error::Corrupt("a frame that ends in the middle"))?;
        self.0 = rest;
        Ok(taken)
    }

    fn byte(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?.first().copied().unwrap_or(0))
    }

    fn word(&mut self) -> Result<u16, Error> {
        Ok(u16::from_be_bytes([self.byte()?, self.byte()?]))
    }
}

/// Changes `row` (R, G, B, A) as one line of `data` says, the first change after `skip` pixels (fours of them with a
/// palette). What reaches past the row's end is left out: with a palette a row is written to a whole number of fours.
fn line_of(data: &mut Data<'_>, depth: &Depth, row: &mut [u8], skip: usize) -> Result<(), Error> {
    let (bytes, pixels) = depth.group();
    let step = pixels * 4;
    let mut at = skip * step;
    let mut put = |group: &[u8], at: &mut usize| {
        if let Some(to) = row.get_mut(*at..) {
            depth.put(group, to);
        }
        *at = at.saturating_add(step);
    };
    loop {
        match data.byte()?.cast_signed() {
            -1 => return Ok(()),
            0 => {
                let skip = usize::from(data.byte()?);
                at = at.saturating_add(skip.saturating_sub(1) * step);
            }
            count if count > 0 => {
                let count = usize::from(count.unsigned_abs());
                for group in data.take(count * bytes)?.chunks_exact(bytes) {
                    put(group, &mut at);
                }
            }
            count => {
                let group = data.take(bytes)?;
                for _ in 0..count.unsigned_abs() {
                    put(group, &mut at);
                }
            }
        }
    }
}

/// QuickTime's own 256 colours, for 8 bits a pixel without a colour table: the 6 x 6 x 6 colours of 255, 204, 153, 102,
/// 51 and 0 from white on, without black; ten steps each of red, green, blue and grey between them; then black.
fn standard_colours() -> [[u8; 3]; 256] {
    const STEPS: [u8; 10] = [0xEE, 0xDD, 0xBB, 0xAA, 0x88, 0x77, 0x55, 0x44, 0x22, 0x11];
    std::array::from_fn(|index| {
        let level = |sixth: usize| 255 - u8::try_from(sixth % 6).unwrap_or(0) * 51;
        let step = |from: usize| STEPS.get(index.wrapping_sub(from)).copied().unwrap_or(0);
        match index {
            0..=214 => [level(index / 36), level(index / 6), level(index)],
            215..=224 => [step(215), 0, 0],
            225..=234 => [0, step(225), 0],
            235..=244 => [0, 0, step(235)],
            245..=254 => [step(245); 3],
            _ => [0; 3],
        }
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]

    use super::Decoder;
    use crate::{Error, Pixels};

    fn rgba(decoder: &mut Decoder, frame: &[u8]) -> Result<Vec<u8>, Error> {
        match decoder.decode(frame)?.pixels {
            Pixels::Rgba(rgba) => Ok(rgba),
            Pixels::Yuv { .. } => Err(Error::Corrupt("not RGB")),
        }
    }

    /// A whole picture, then one line of it changed, then a frame that changes nothing.
    #[test]
    fn a_frame_changes_the_picture_before_it() {
        let mut decoder = Decoder::new(3, 2, 24, &[]).unwrap();
        let first = [
            0, 0, 0, 24, 0, 0, // the length, no lines named
            1, 0xFD, 10, 20, 30, 0xFF, // three pixels the same
            1, 3, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0xFF, // three pixels one by one
        ];
        let one = rgba(&mut decoder, &first).unwrap();
        assert_eq!(one[..12], [10, 20, 30, 255].repeat(3));
        assert_eq!(one[12..], [1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255]);
        // From line 1, one line: a pixel skipped, one written, the last left.
        let second = [
            0, 0, 0, 20, 0, 8, 0, 1, 0, 0, 0, 1, 0, 0, 2, 1, 50, 60, 70, 0xFF,
        ];
        let two = rgba(&mut decoder, &second).unwrap();
        assert_eq!(two[..12], one[..12]);
        assert_eq!(two[12..], [1, 2, 3, 255, 50, 60, 70, 255, 7, 8, 9, 255]);
        assert_eq!(rgba(&mut decoder, &[0, 0, 0, 4]).unwrap(), two);
    }

    /// A colour table's entries take the place of the standard ones; pixels past the row's end are left out.
    #[test]
    fn eight_bits_are_numbers_in_a_palette() {
        let mut decoder = Decoder::new(2, 1, 8, &[(1, [9, 8, 7])]).unwrap();
        let frame = [0, 0, 0, 13, 0, 0, 1, 1, 0, 1, 2, 3, 0xFF];
        assert_eq!(
            rgba(&mut decoder, &frame).unwrap(),
            [255, 255, 255, 255, 9, 8, 7, 255]
        );
    }

    #[test]
    fn broken_frames_are_errors() {
        let mut decoder = Decoder::new(4, 4, 32, &[]).unwrap();
        assert!(decoder.decode(&[0, 0, 0, 9, 0, 0, 1, 100, 1]).is_err());
        assert!(decoder.decode(&[0, 0, 0, 9, 0, 8, 0, 1]).is_err());
        // Lines far outside the picture are none.
        let outside = [0, 0, 0, 14, 0, 8, 255, 255, 0, 0, 255, 255, 0, 0];
        assert!(decoder.decode(&outside).is_ok());
        assert!(Decoder::new(4, 4, 1, &[]).is_err());
        assert!(Decoder::new(0, 4, 32, &[]).is_err());
        assert!(Decoder::new(u32::MAX, 4, 32, &[]).is_err());
    }
}
