//! HuffYUV, version 2 (`HFYU`): each sample predicted from its neighbours, the difference Huffman-coded with tables
//! the file carries. 4:2:2 (YUY2), RGB and RGB with transparency. Version 1 files carry no tables; they need the ones
//! built into the codec, which no description gives.

use crate::huffman::{Bits, Codes, Pairs};
use crate::{Error, Picture, Pixels, predict};

/// How a sample is predicted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prediction {
    Left,
    Gradient,
    Median,
}

/// A HuffYUV stream's decoder.
pub struct Decoder {
    width: usize,
    height: usize,
    prediction: Prediction,
    /// Whether blue and red are coded as their difference from green.
    from_green: bool,
    /// 16 (YUY2), 24 (RGB) or 32 (RGB and transparency).
    bits: u8,
    /// Whether the lines of the two fields are predicted apart.
    fields: bool,
    /// The codes of Y, U, V, or of B, G, R.
    codes: [Codes; 3],
}

impl Decoder {
    /// A decoder of pictures of `width` by `height`, whose BITMAPINFOHEADER says `bit_count` bits a pixel and has
    /// `extra` after it: the prediction, the true bits a pixel, the fields and the Huffman tables.
    ///
    /// # Errors
    ///
    /// When `extra` is missing (version 1) or is not as the format has it.
    pub fn new(width: u32, height: u32, bit_count: u16, extra: &[u8]) -> Result<Self, Error> {
        let (columns, lines) = crate::size(width, height)?;
        let Some((head, tables)) = extra.split_first_chunk::<4>() else {
            return Err(Error::Unsupported(
                "HuffYUV version 1 (its tables are not in the file)".to_owned(),
            ));
        };
        let [method, bits, fields, _] = *head;
        let bits = match bits {
            0 => u8::try_from(bit_count & !7).unwrap_or(0),
            bits => bits,
        };
        if !matches!(bits, 16 | 24 | 32) {
            return Err(Error::Unsupported(format!(
                "HuffYUV of {bits} bits a pixel"
            )));
        }
        // The lowest three of the bits a pixel may hold the method instead.
        let (prediction, from_green) = match (bit_count & 7, method) {
            (1, _) | (0, 0 | 0xFE) => (Prediction::Left, false),
            (2, _) | (0, 64) => (Prediction::Left, true),
            (3, _) | (0, 65) => (Prediction::Gradient, true),
            (0, 1) => (Prediction::Gradient, false),
            (4, _) | (0, 2) => (Prediction::Median, false),
            _ => {
                return Err(Error::Unsupported(format!(
                    "HuffYUV's prediction method {method}"
                )));
            }
        };
        if prediction == Prediction::Median && bits != 16 {
            return Err(Error::Unsupported("HuffYUV's median of RGB".to_owned()));
        }
        if bits == 16 && columns % 2 != 0 {
            return Err(Error::Corrupt("a 4:2:2 picture of an odd width"));
        }
        let mut rest = tables;
        let codes = [table(&mut rest)?, table(&mut rest)?, table(&mut rest)?];
        Ok(Self {
            width: columns,
            height: lines,
            prediction,
            from_green: from_green && bits != 16,
            bits,
            // The codec itself goes by the height; later writers say which it is.
            fields: match fields & 0x30 {
                0x10 => true,
                0x20 => false,
                _ => lines > 288,
            },
            codes,
        })
    }

    /// The picture of `frame`.
    ///
    /// # Errors
    ///
    /// When the frame is cut short or is not as the format has it.
    pub fn decode(&self, frame: &[u8]) -> Result<Picture, Error> {
        let (first, coded) = frame
            .split_first_chunk::<4>()
            .ok_or(Error::Corrupt("a HuffYUV frame without its first pixel"))?;
        let mut bits = Bits::new(coded);
        let pixels = if self.bits == 16 {
            self.yuv(*first, &mut bits)?
        } else {
            self.rgb(*first, &mut bits)?
        };
        Ok(Picture {
            width: u32::try_from(self.width).unwrap_or(0),
            height: u32::try_from(self.height).unwrap_or(0),
            pixels,
        })
    }

    /// [`Self::undo`] for each of `planes`, side by side when they are large.
    fn undo_all<const N: usize>(&self, planes: [(&mut Vec<u8>, usize, usize); N]) {
        if self.width * self.height < 1 << 16 {
            for (samples, width, lead) in planes {
                self.undo(samples, width, lead);
            }
            return;
        }
        std::thread::scope(|scope| {
            for (samples, width, lead) in planes {
                scope.spawn(move || self.undo(samples, width, lead));
            }
        });
    }

    /// Turns the differences in `samples` (the first one a sample, not a difference), lines of `width`, into samples.
    /// The first line is predicted from the left, and with the median the first `lead` samples of the second one too.
    fn undo(&self, samples: &mut [u8], width: usize, lead: usize) {
        let line = if self.fields { width * 2 } else { width };
        let from = match self.prediction {
            Prediction::Left => samples.len(),
            Prediction::Gradient => line.min(samples.len()),
            Prediction::Median => (line + lead).min(samples.len()),
        };
        if let Some(led) = samples.get_mut(..from) {
            predict::left(led, 0);
        }
        match self.prediction {
            Prediction::Left => {}
            Prediction::Gradient => predict::gradient(samples, from, line),
            Prediction::Median => predict::middle(samples, from, line),
        }
    }

    fn yuv(&self, first: [u8; 4], bits: &mut Bits<'_>) -> Result<Pixels, Error> {
        let [y_codes, u_codes, v_codes] = &self.codes;
        let pairs = self.width / 2 * self.height;
        let mut y = Vec::with_capacity(pairs * 2);
        let mut u = Vec::with_capacity(pairs);
        let mut v = Vec::with_capacity(pairs);
        let [y0, u0, y1, v0] = first;
        y.extend([y0, y1.wrapping_sub(y0)]);
        u.push(u0);
        v.push(v0);
        let (with_u, with_v) = (Pairs::new(y_codes, u_codes), Pairs::new(y_codes, v_codes));
        for _ in 1..pairs {
            let [y0, cb] = bits.two(&with_u)?;
            let [y1, cr] = bits.two(&with_v)?;
            y.extend([y0, y1]);
            u.push(cb);
            v.push(cr);
        }
        self.undo_all([
            (&mut y, self.width, 4),
            (&mut u, self.width / 2, 2),
            (&mut v, self.width / 2, 2),
        ]);
        Ok(Pixels::Yuv {
            planes: [y, u, v],
            h_shift: 1,
            v_shift: 0,
        })
    }

    fn rgb(&self, first: [u8; 4], bits: &mut Bits<'_>) -> Result<Pixels, Error> {
        let [b_codes, g_codes, r_codes] = &self.codes;
        let count = self.width * self.height;
        let with_alpha = self.bits == 32;
        let mut planes: [Vec<u8>; 4] = std::array::from_fn(|_| Vec::with_capacity(count));
        let [b, g, r, a] = &mut planes;
        let (b0, g0, r0, a0) = match first {
            [b, g, r, a] if with_alpha => (b, g, r, a),
            [_, b, g, r] => (b, g, r, 255),
        };
        let green = if self.from_green { g0 } else { 0 };
        b.push(b0.wrapping_sub(green));
        g.push(g0);
        r.push(r0.wrapping_sub(green));
        a.push(a0);
        let two = if self.from_green {
            Pairs::new(g_codes, b_codes)
        } else {
            Pairs::new(b_codes, g_codes)
        };
        let with_a = Pairs::new(r_codes, r_codes);
        for _ in 1..count {
            let [one, other] = bits.two(&two)?;
            let (green, blue) = if self.from_green {
                (one, other)
            } else {
                (other, one)
            };
            g.push(green);
            b.push(blue);
            if with_alpha {
                let [red, alpha] = bits.two(&with_a)?;
                r.push(red);
                a.push(alpha);
            } else {
                r.push(bits.value(r_codes)?);
            }
        }
        if !with_alpha {
            a.clear();
        }
        let width = self.width;
        self.undo_all([&mut *b, &mut *g, &mut *r, &mut *a].map(|plane| (plane, width, 0)));
        // The lines come from the bottom up.
        let mut rgba = vec![255; count * 4];
        for (line, to) in rgba.chunks_exact_mut(width * 4).enumerate() {
            let from = (self.height - 1 - line) * width;
            let to = to.as_chunks_mut::<4>().0;
            let colours = line_of(r, from)
                .iter()
                .zip(line_of(g, from))
                .zip(line_of(b, from));
            for (to, ((r, g), b)) in to.iter_mut().zip(colours) {
                let green = if self.from_green { *g } else { 0 };
                *to = [r.wrapping_add(green), *g, b.wrapping_add(green), 255];
            }
            for (to, a) in to.iter_mut().zip(line_of(a, from)) {
                let [_, _, _, to] = to;
                *to = *a;
            }
        }
        Ok(Pixels::Rgba(rgba))
    }
}

/// `plane` from the sample `from` on (nothing past its end).
fn line_of(plane: &[u8], from: usize) -> &[u8] {
    plane.get(from..).unwrap_or_default()
}

/// The next Huffman table of `data`, run-length coded: a byte's lower five bits are a code length, its upper three how
/// many times it comes, or 0 when the next byte says how many.
fn table(data: &mut &[u8]) -> Result<Codes, Error> {
    const SHORT: Error = Error::Corrupt("HuffYUV's tables are cut short");
    let mut lengths = Vec::with_capacity(256);
    while lengths.len() < 256 {
        let (&byte, rest) = data.split_first().ok_or(SHORT)?;
        *data = rest;
        let times = match byte >> 5 {
            0 => {
                let (&times, rest) = data.split_first().ok_or(SHORT)?;
                *data = rest;
                times
            }
            times => times,
        };
        if times == 0 {
            return Err(Error::Corrupt("HuffYUV's tables are damaged"));
        }
        lengths.extend(std::iter::repeat_n(byte & 31, usize::from(times)));
    }
    let lengths: Vec<(u8, u8)> = (0..=255_u8)
        .zip(lengths)
        .filter(|(_, length)| *length > 0)
        .collect();
    Codes::new(&lengths)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]

    use super::Decoder;
    use crate::Error;

    /// Three tables of 256 values of 8 bits each.
    const FLAT: [u8; 9] = [8, 200, 8, 56, 8, 255, 0x28, 8, 255];

    fn setup(method: u8, bits: u8) -> Vec<u8> {
        let mut extra = vec![method, bits, 0, 0];
        extra.extend(FLAT);
        extra.push(0x28);
        extra
    }

    #[test]
    fn what_cannot_be_decoded_says_so() {
        let refused = |method: u8, bits: u8, count: u16| {
            matches!(
                Decoder::new(16, 16, count, &setup(method, bits)),
                Err(Error::Unsupported(_))
            )
        };
        assert!(Decoder::new(16, 16, 24, &setup(64, 24)).is_ok());
        assert!(refused(2, 24, 24));
        assert!(refused(7, 24, 24));
        assert!(refused(0, 12, 12));
        // Version 1: no tables.
        assert!(matches!(
            Decoder::new(16, 16, 24, &[]),
            Err(Error::Unsupported(_))
        ));
        // Tables cut short, a run of none, an odd width.
        assert!(Decoder::new(16, 16, 24, &setup(64, 24)[..8]).is_err());
        assert!(Decoder::new(16, 16, 24, &[64, 24, 0, 0, 8, 0, 8]).is_err());
        assert!(Decoder::new(15, 16, 16, &setup(0, 16)).is_err());
        // The bits a pixel may say the method.
        assert!(Decoder::new(16, 16, 25, &setup(7, 24)).is_ok());
    }

    #[test]
    fn a_short_frame_is_an_error() {
        let decoder = Decoder::new(16, 16, 24, &setup(64, 24)).unwrap();
        assert!(decoder.decode(&[1, 2, 3]).is_err());
        assert!(decoder.decode(&[0; 16 * 16 * 3 - 8]).is_err());
        assert!(decoder.decode(&[0; 16 * 16 * 3 + 4]).is_ok());
    }
}
