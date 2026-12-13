//! UT Video, 8 bits a sample: `ULRG` (RGB), `ULRA` (RGB and transparency), `ULY0`, `ULY2`, `ULY4` (Y'CbCr 4:2:0, 4:2:2
//! and 4:4:4 of BT.601) and `ULH0`, `ULH2`, `ULH4` (of BT.709). Each plane is cut into slices of whole lines that stand
//! alone, its differences Huffman-coded with the plane's own table.

use crate::huffman::{Bits, Codes, Pairs};
use crate::{Error, Picture, Pixels, predict};

/// A UT Video stream's decoder.
pub struct Decoder {
    width: usize,
    height: usize,
    layout: Layout,
    slices: usize,
    /// Whether the lines of the two fields are predicted apart.
    fields: bool,
}

/// A plane of a frame: its size, its codes (or the one value all of it is), and each slice's data and how many samples it
/// holds.
struct Plane<'a> {
    width: usize,
    height: usize,
    coding: Result<Codes, u8>,
    slices: Vec<(&'a [u8], usize)>,
}

/// A slice to decode: its data, its codes (or none, when all of it is `single`), and where its lines of `width` go.
struct Slice<'a> {
    coded: &'a [u8],
    table: Option<&'a Pairs<'a>>,
    single: u8,
    width: usize,
    samples: &'a mut [u8],
}

/// How a picture's planes are laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    /// G, B, R, each but G as its difference from G, and transparency after them.
    Rgb { alpha: bool },
    /// Y', Cb, Cr.
    Yuv { h_shift: u32, v_shift: u32 },
}

/// Whether `code` (a four-character code in capitals) is a kind of UT Video this decodes.
#[must_use]
pub fn is_code(code: &[u8; 4]) -> bool {
    layout(code).is_some()
}

/// Whether the Y'CbCr of the kind `code` is BT.709's (`ULH0`, `ULH2`, `ULH4`).
#[must_use]
pub fn is_bt709(code: &[u8; 4]) -> bool {
    code.starts_with(b"ULH")
}

fn layout(code: &[u8; 4]) -> Option<Layout> {
    let yuv = |h_shift, v_shift| Some(Layout::Yuv { h_shift, v_shift });
    match code {
        b"ULRG" => Some(Layout::Rgb { alpha: false }),
        b"ULRA" => Some(Layout::Rgb { alpha: true }),
        b"ULY0" | b"ULH0" => yuv(1, 1),
        b"ULY2" | b"ULH2" => yuv(1, 0),
        b"ULY4" | b"ULH4" => yuv(0, 0),
        _ => None,
    }
}

impl Decoder {
    /// A decoder of pictures of `width` by `height` of the kind `code`, with the codec's 16 bytes of setup data.
    ///
    /// # Errors
    ///
    /// When the kind is not known, the setup data is missing, or the picture has a size its chroma cannot have.
    pub fn new(code: &[u8; 4], width: u32, height: u32, extra: &[u8]) -> Result<Self, Error> {
        let (columns, lines) = crate::size(width, height)?;
        let layout = layout(code).ok_or_else(|| {
            Error::Unsupported(format!("UT Video's kind {}", String::from_utf8_lossy(code)))
        })?;
        if let Layout::Yuv { h_shift, v_shift } = layout
            && (columns % (1 << h_shift) != 0 || lines % (1 << v_shift) != 0)
        {
            return Err(Error::Corrupt("a picture of an odd size"));
        }
        let flags = extra
            .get(12..16)
            .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
            .map(u32::from_le_bytes)
            .ok_or(Error::Corrupt("UT Video's setup data is missing"))?;
        if flags & 1 == 0 {
            return Err(Error::Unsupported(
                "UT Video that is not Huffman-coded".to_owned(),
            ));
        }
        Ok(Self {
            width: columns,
            height: lines,
            layout,
            slices: (flags >> 24) as usize + 1,
            fields: flags & 0x800 != 0,
        })
    }

    /// The picture of `frame`.
    ///
    /// # Errors
    ///
    /// When the frame is cut short or is not as the format has it.
    pub fn decode(&self, frame: &[u8]) -> Result<Picture, Error> {
        let (coded, info) = frame
            .split_last_chunk::<4>()
            .ok_or(Error::Corrupt("an empty UT Video frame"))?;
        let method = (u32::from_le_bytes(*info) >> 8) & 3;
        let whole = (self.width, self.height);
        let shapes = match self.layout {
            Layout::Rgb { alpha } => vec![(whole, 1); if alpha { 4 } else { 3 }],
            Layout::Yuv { h_shift, v_shift } => {
                let chroma = ((self.width >> h_shift, self.height >> v_shift), 1);
                vec![(whole, 1 << v_shift), chroma, chroma]
            }
        };
        let mut rest = coded;
        let planes = shapes
            .iter()
            .map(|(size, step)| self.plane(&mut rest, *size, *step))
            .collect::<Result<Vec<Plane<'_>>, Error>>()?;
        let mut samples = self.samples(&planes, method)?.into_iter();
        let mut next = || samples.next().unwrap_or_default();
        let pixels = match self.layout {
            Layout::Rgb { .. } => {
                let (g, b, r, a) = (next(), next(), next(), next());
                // Blue and red are their difference from green, around the middle.
                let with = |value: u8, green: u8| value.wrapping_add(green).wrapping_sub(128);
                let mut rgba = vec![255; g.len() * 4];
                let colours = r.iter().zip(&g).zip(&b);
                for (to, ((r, g), b)) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(colours) {
                    *to = [with(*r, *g), *g, with(*b, *g), 255];
                }
                for (to, a) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(&a) {
                    let [_, _, _, to] = to;
                    *to = *a;
                }
                Pixels::Rgba(rgba)
            }
            Layout::Yuv { h_shift, v_shift } => Pixels::Yuv {
                planes: [next(), next(), next()],
                h_shift,
                v_shift,
            },
        };
        Ok(Picture {
            width: u32::try_from(self.width).unwrap_or(0),
            height: u32::try_from(self.height).unwrap_or(0),
            pixels,
        })
    }

    /// The next plane of `data`, `width` by `height`, its slices starting at a multiple of `step` lines (of twice as
    /// many in a picture of two fields): 256 code lengths, where each slice ends, the slices.
    fn plane<'a>(
        &self,
        data: &mut &'a [u8],
        (width, height): (usize, usize),
        step: usize,
    ) -> Result<Plane<'a>, Error> {
        const SHORT: Error = Error::Corrupt("a UT Video frame cut short");
        let (lengths, rest) = data.split_first_chunk::<256>().ok_or(SHORT)?;
        let (ends, rest) = rest.split_at_checked(self.slices * 4).ok_or(SHORT)?;
        // A length of 0: every sample is that value, and nothing is coded. 255: the value does not come.
        let single = (0..=255_u8).zip(lengths).find(|(_, length)| **length == 0);
        let coding = match single {
            Some((value, _)) => Err(value),
            // Of two values with codes of one length, the higher has the lower code.
            None => Ok(Codes::new(
                &(0..=255_u8)
                    .zip(*lengths)
                    .rev()
                    .filter(|(_, length)| *length != 255)
                    .collect::<Vec<_>>(),
            )?),
        };
        let step = if self.fields { step * 2 } else { step };
        let top = |slice: usize| {
            if slice == self.slices {
                height
            } else {
                height * slice / self.slices / step * step
            }
        };
        let mut from = 0_usize;
        let mut slices = Vec::with_capacity(self.slices);
        for (slice, end) in ends.as_chunks::<4>().0.iter().enumerate() {
            let end = u32::from_le_bytes(*end) as usize;
            let coded = rest.get(from..end).ok_or(SHORT)?;
            from = end;
            slices.push((coded, top(slice + 1).saturating_sub(top(slice)) * width));
        }
        *data = rest.get(from..).ok_or(SHORT)?;
        Ok(Plane {
            width,
            height,
            coding,
            slices,
        })
    }

    /// The samples of each of `planes`, whose slices stand alone: shared out between threads.
    fn samples(&self, planes: &[Plane<'_>], method: u32) -> Result<Vec<Vec<u8>>, Error> {
        let mut out: Vec<Vec<u8>> = planes
            .iter()
            .map(|plane| vec![0; plane.width * plane.height])
            .collect();
        let tables: Vec<Option<Pairs<'_>>> = planes
            .iter()
            .map(|plane| {
                plane
                    .coding
                    .as_ref()
                    .ok()
                    .map(|codes| Pairs::new(codes, codes))
            })
            .collect();
        let mut work = Vec::new();
        for ((plane, table), mut to) in planes
            .iter()
            .zip(&tables)
            .zip(out.iter_mut().map(Vec::as_mut_slice))
        {
            for &(coded, count) in &plane.slices {
                let (slice, rest) = to
                    .split_at_mut_checked(count)
                    .ok_or(Error::Corrupt("UT Video's slices are damaged"))?;
                to = rest;
                work.push(Slice {
                    coded,
                    table: table.as_ref(),
                    single: plane.coding.as_ref().err().copied().unwrap_or(0),
                    width: plane.width,
                    samples: slice,
                });
            }
        }
        // A small picture is not worth the threads.
        let threads = if self.width * self.height < 1 << 16 {
            1
        } else {
            std::thread::available_parallelism()
                .map_or(1, usize::from)
                .min(work.len())
        };
        if threads <= 1 {
            work.into_iter()
                .try_for_each(|slice| self.slice(slice, method))?;
            return Ok(out);
        }
        let mut shares: Vec<Vec<Slice<'_>>> = (0..threads).map(|_| Vec::new()).collect();
        for (at, slice) in work.into_iter().enumerate() {
            if let Some(share) = shares.get_mut(at % threads) {
                share.push(slice);
            }
        }
        std::thread::scope(|scope| {
            let workers: Vec<_> = shares
                .into_iter()
                .map(|share| {
                    scope.spawn(move || {
                        share
                            .into_iter()
                            .try_for_each(|slice| self.slice(slice, method))
                    })
                })
                .collect();
            workers.into_iter().try_for_each(|worker| {
                worker
                    .join()
                    .unwrap_or(Err(Error::Corrupt("a UT Video slice that cannot be read")))
            })
        })?;
        Ok(out)
    }

    /// Decodes a slice into its samples.
    fn slice(&self, slice: Slice<'_>, method: u32) -> Result<(), Error> {
        let Slice {
            coded,
            table,
            single,
            width,
            samples,
        } = slice;
        match table {
            Some(table) => {
                let mut bits = Bits::new(coded);
                let (pairs, last) = samples.as_chunks_mut::<2>();
                for pair in pairs {
                    *pair = bits.two(table)?;
                }
                for sample in last {
                    *sample = bits.value(table.first())?;
                }
            }
            None => samples.fill(single),
        }
        self.undo(samples, width, method);
        Ok(())
    }

    /// Turns the differences in `samples`, a slice's lines of `width`, into samples.
    fn undo(&self, samples: &mut [u8], width: usize, method: u32) {
        let line = if self.fields { width * 2 } else { width };
        let from = match method {
            0 => return,
            1 => samples.len(),
            _ => line.min(samples.len()),
        };
        if let Some(led) = samples.get_mut(..from) {
            predict::left(led, 128);
        }
        match method {
            2 => predict::gradient_by_line(samples, from, line),
            3 => {
                predict::above(samples, from, line);
                predict::middle(samples, from + 1, line);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]

    use super::Decoder;
    use crate::{Error, Pixels};

    fn setup(flags: u32) -> Vec<u8> {
        let mut extra = vec![0; 12];
        extra.extend(flags.to_le_bytes());
        extra
    }

    /// Planes of one value each, which have nothing coded: the differences 0 from 128 on.
    #[test]
    fn planes_of_one_value() {
        let decoder = Decoder::new(b"ULY0", 4, 2, &setup(1)).unwrap();
        let mut frame = Vec::new();
        for value in [0_usize, 0, 0] {
            let mut lengths = vec![255_u8; 256];
            lengths[value] = 0;
            frame.extend(lengths);
            frame.extend([0; 4]);
        }
        frame.extend(0x100_u32.to_le_bytes());
        let picture = decoder.decode(&frame).unwrap();
        let Pixels::Yuv { planes, .. } = picture.pixels else {
            panic!("not Y'CbCr");
        };
        assert_eq!(planes, [vec![128; 8], vec![128; 2], vec![128; 2]]);
        for cut in [0, 3, 200, 300, frame.len() - 8] {
            assert!(decoder.decode(&frame[..cut]).is_err(), "{cut}");
        }
    }

    #[test]
    fn what_cannot_be_decoded_says_so() {
        assert!(matches!(
            Decoder::new(b"ULY0", 4, 2, &setup(0)),
            Err(Error::Unsupported(_))
        ));
        assert!(matches!(
            Decoder::new(b"UQY2", 4, 2, &setup(1)),
            Err(Error::Unsupported(_))
        ));
        assert!(Decoder::new(b"ULY0", 4, 3, &setup(1)).is_err());
        assert!(Decoder::new(b"ULY2", 3, 2, &setup(1)).is_err());
        assert!(Decoder::new(b"ULRG", 3, 3, &setup(1)).is_ok());
        assert!(Decoder::new(b"ULRG", 3, 3, &[1; 8]).is_err());
    }
}
