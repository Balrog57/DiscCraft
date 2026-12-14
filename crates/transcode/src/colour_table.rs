//! M12.58: the colours of a source that the planes do not take (HDR: HLG or PQ; BT.2020; [`crate::plane_colour`]) as
//! a table the graphics card interpolates ([`crate::hd`]'s transcode on the card). The processor's path renders such
//! a picture through RGB: the media reader's `to_rgba8`, then DiscCraft's BT.709 matrix at 16–235. Each pixel's
//! colour there is its own (`to_rgba8` looks at nothing but the pixel), so the whole conversion is a function of one
//! Y'CbCr sample; the table holds it at a grid of samples, made by converting a picture of the grid exactly as the
//! processor's path converts a picture.
//!
//! M12.71: the processor interpolates it too ([`standard_picture`]), instead of making an RGB picture of every one: a 4K
//! HLG picture took it about a tenth of a second.

use std::sync::{Arc, Mutex, PoisonError};

use filmcraft_color::{ColorInfo, Matrix, Primaries, Range, Transfer};
use filmcraft_frame::{Chroma, PixelData, VideoFrame};
use filmcraft_time::Tick;
use rayon::prelude::*;

/// Points along each axis of a table: 64 cells, 16 code values apart at 10 bits (4 at 8).
pub(crate) const TABLE_POINTS: u32 = 65;

/// The code value of grid point `index` of `points` at `bits`: spread evenly over the whole range of codes.
fn code(index: u32, points: u32, bits: u32) -> u16 {
    let top = (1u32 << bits) - 1;
    let value = (index * top + (points - 1) / 2) / (points - 1);
    u16::try_from(value).unwrap_or(u16::MAX)
}

/// BT.709 Y'CbCr at 16–235 of an 8-bit RGB pixel, unrounded (the processor's `luma_u8` and `chroma_u8` before their
/// rounding).
fn bt709(pixel: [u8; 3]) -> [f32; 3] {
    standard(pixel, (0.2126, 0.0722))
}

/// Y'CbCr at 16–235 of an 8-bit RGB pixel, unrounded, by the matrix whose red and blue weigh `kr` and `kb`.
fn standard(pixel: [u8; 3], (kr, kb): (f64, f64)) -> [f32; 3] {
    let [r, g, b] = pixel.map(f64::from);
    let luma = kr * r + (1.0 - kr - kb) * g + kb * b;
    let values = [
        16.0 + 219.0 * luma / 255.0,
        128.0 + 224.0 * (b - luma) / (2.0 * (1.0 - kb) * 255.0),
        128.0 + 224.0 * (r - luma) / (2.0 * (1.0 - kr) * 255.0),
    ];
    // f32 holds them to a thousandth of a code.
    values.map(|value| value as f32)
}

/// The table of `color` at `bits` (8 to 10): for each grid point (Y', Cb, Cr) of [`TABLE_POINTS`] code values each,
/// Y' slowest and Cr fastest, its BT.709 Y'CbCr at 16–235 (three values, unrounded) as the processor's path makes it.
/// `None` for another depth.
pub(crate) fn colour_table(color: ColorInfo, bits: u32) -> Option<Vec<f32>> {
    let points = rgb_points(color, bits)?;
    Some(points.into_iter().flat_map(bt709).collect())
}

/// The 8-bit RGB pixel the media reader makes of each point of [`colour_table`]'s grid.
fn rgb_points(color: ColorInfo, bits: u32) -> Option<Vec<[u8; 3]>> {
    if !(8..=10).contains(&bits) {
        return None;
    }
    let points = TABLE_POINTS;
    let across = points * points;
    let codes = |index: u32| code(index, points, bits);
    // A 4:4:4 picture of the grid: row `y` holds every (Cb, Cr) for Y' point `y`, Cr fastest.
    let (luma, (cb, cr)): (Vec<u16>, (Vec<u16>, Vec<u16>)) = (0..points)
        .flat_map(|y| (0..across).map(move |column| (y, column / points, column % points)))
        .map(|(y, b, r)| (codes(y), (codes(b), codes(r))))
        .unzip();
    let data = if bits == 8 {
        let narrow = |plane: Vec<u16>| {
            Arc::new(
                plane
                    .into_iter()
                    .map(|value| u8::try_from(value).unwrap_or(u8::MAX))
                    .collect::<Vec<u8>>(),
            )
        };
        PixelData::Yuv8 {
            planes: [narrow(luma), narrow(cb), narrow(cr)],
            chroma: Chroma::C444,
            alpha: None,
        }
    } else {
        PixelData::Yuv16 {
            planes: [Arc::new(luma), Arc::new(cb), Arc::new(cr)],
            chroma: Chroma::C444,
            bits,
            alpha: None,
        }
    };
    let frame = VideoFrame {
        width: across,
        height: points,
        data,
        color,
        par: (1, 1),
        pts: Tick(0),
    };
    let rgba = frame.to_rgba8();
    let pixels = rgba.as_chunks::<4>().0;
    if pixels.len() != usize::try_from(across * points).ok()? {
        return None;
    }
    Some(pixels.iter().map(|&[r, g, b, _]| [r, g, b]).collect())
}

/// [`TABLE_POINTS`], as an index.
const POINTS: usize = 65;

/// From a point of the grid to the last of the eight around a sample, and one more.
const REACH: usize = POINTS * POINTS + POINTS + 2;

/// M12.71: a picture's colours as the standard's at 16–235 (BT.709's, or a DVD's BT.601), for each grid point one value
/// for the luma, the two chromas and nothing.
struct Table {
    values: Vec<[f32; 4]>,
    /// Grid cells a code value (of [`Self::bits`]).
    scale: f32,
    /// The depth of the samples it takes.
    bits: u32,
}

impl Table {
    fn new(color: ColorInfo, bits: u32, target: Matrix) -> Option<Self> {
        let weights = match target {
            Matrix::Bt601 => (0.299, 0.114),
            Matrix::Bt709 => (0.2126, 0.0722),
            Matrix::Bt2020Ncl => return None,
        };
        // (Samples of more than 10 bits fall between a 10-bit table's codes.)
        let bits = bits.min(10);
        let values = rgb_points(color, bits)?
            .into_iter()
            .map(|pixel| {
                let [y, cb, cr] = standard(pixel, weights);
                [y, cb, cr, 0.0]
            })
            .collect();
        let top = u16::try_from((1u32 << bits) - 1).ok()?;
        Some(Self {
            values,
            scale: (POINTS - 1) as f32 / f32::from(top),
            bits,
        })
    }

    /// The table's value at a place in its grid (in cells along each axis), between the eight points around it.
    #[inline(always)]
    fn at(&self, [y, cb, cr]: [f32; 3]) -> [f32; 4] {
        /// The cell a place is in, and how far in it. (`as` saturates: less than 0 is 0.)
        #[inline(always)]
        fn cell(place: f32) -> (usize, f32) {
            let cell = (place as usize).min(POINTS - 2);
            (cell, place - cell as f32)
        }
        #[inline(always)]
        fn between(a: [f32; 4], b: [f32; 4], part: f32) -> [f32; 4] {
            std::array::from_fn(|index| {
                let a = a.get(index).copied().unwrap_or_default();
                a + (b.get(index).copied().unwrap_or_default() - a) * part
            })
        }
        let ((y, in_y), (cb, in_cb), (cr, in_cr)) = (cell(y), cell(cb), cell(cr));
        let Some(near) = self
            .values
            .get((y * POINTS + cb) * POINTS + cr..)
            .and_then(|rest| rest.first_chunk::<REACH>())
        else {
            return [0.0; 4];
        };
        let face = |from: usize| {
            let point = |index: usize| near.get(from + index).copied().unwrap_or_default();
            between(
                between(point(0), point(1), in_cr),
                between(point(POINTS), point(POINTS + 1), in_cr),
                in_cb,
            )
        };
        between(face(0), face(POINTS * POINTS), in_y)
    }
}

/// The tables made last (a source's pictures all have the same colours), the newest first.
fn table(color: ColorInfo, bits: u32, target: Matrix) -> Option<Arc<Table>> {
    type Made = ((ColorInfo, u32, Matrix), Arc<Table>);
    static MADE: Mutex<Vec<Made>> = Mutex::new(Vec::new());
    let key = (color, bits, target);
    let made = || MADE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, table)) = made().iter().find(|(of, _)| *of == key) {
        return Some(Arc::clone(table));
    }
    // Made outside the lock: a pictures' thread that waits for its own part of it may take up another picture, which wants
    // the table too (M6.1095).
    let table = Arc::new(Table::new(color, bits, target)?);
    let mut made = made();
    made.insert(0, (key, Arc::clone(&table)));
    made.truncate(4);
    Some(table)
}

/// A sample of a decoded plane.
trait Sample: Copy + Send + Sync {
    fn value(self) -> f32;
}

impl Sample for u8 {
    #[inline(always)]
    fn value(self) -> f32 {
        f32::from(self)
    }
}

impl Sample for u16 {
    #[inline(always)]
    fn value(self) -> f32 {
        f32::from(self)
    }
}

/// M12.71: a progressive `frame` in colours the planes do not take ([`crate::plane_colour::colour_map`]: HDR, BT.2020,
/// other primaries) as an 8-bit 4:2:0 one in `target`'s matrix at 16–235, by the table of the conversion through RGB
/// ([`Table`]): each pixel takes its chroma from between the samples around it, and a chroma sample is the mean of the
/// colours around it, as that conversion makes it (M6.795: across, its own pixel twice and the two beside it once each).
/// `None`: RGB, alpha, or an odd size.
pub(crate) fn standard_picture(frame: &VideoFrame, target: Matrix) -> Option<VideoFrame> {
    let size = (
        usize::try_from(frame.width).ok()?,
        usize::try_from(frame.height).ok()?,
    );
    let [y, u, v] = match &frame.data {
        PixelData::Yuv8 {
            planes: [y, u, v],
            chroma,
            alpha: None,
        } => {
            let table = table(frame.color, 8, target)?;
            converted(&table, 1.0, ([y, u, v], *chroma), size)?
        }
        PixelData::Yuv16 {
            planes: [y, u, v],
            chroma,
            bits,
            alpha: None,
        } if (8..=16).contains(bits) => {
            let table = table(frame.color, *bits, target)?;
            let codes = f32::from(u16::try_from(1u32 << (bits - table.bits)).ok()?);
            converted(&table, codes, ([y, u, v], *chroma), size)?
        }
        _ => return None,
    };
    Some(VideoFrame {
        width: frame.width,
        height: frame.height,
        data: PixelData::Yuv8 {
            planes: [Arc::new(y), Arc::new(u), Arc::new(v)],
            chroma: Chroma::C420,
            alpha: None,
        },
        color: ColorInfo {
            primaries: Primaries::Bt709,
            transfer: Transfer::Bt709,
            matrix: target,
            range: Range::Limited,
        },
        par: frame.par,
        pts: frame.pts,
    })
}

/// The planes of a `width` x `height` picture, `codes` of whose sample values make one of `table`'s, as 4:2:0 in
/// `table`'s colours.
fn converted<T: Sample>(
    table: &Table,
    codes: f32,
    ([y, u, v], chroma): ([&[T]; 3], Chroma),
    (width, height): (usize, usize),
) -> Option<[Vec<u8>; 3]> {
    if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
        return None;
    }
    let pixels = width.checked_mul(height)?;
    // How many times fewer chroma samples there are across and down.
    let (across, down) = match chroma {
        Chroma::C420 => (2, 2),
        Chroma::C422 => (2, 1),
        Chroma::C444 => (1, 1),
    };
    let (cw, ch) = (width / across, height / down);
    if y.len() != pixels || u.len() != cw * ch || v.len() != cw * ch {
        return None;
    }
    let scale = table.scale / codes;
    let half = width / 2;
    let mut out = [
        vec![0_u8; pixels],
        vec![0_u8; pixels / 4],
        vec![0_u8; pixels / 4],
    ];
    let [out_y, out_u, out_v] = &mut out;
    // Two lines of pixels and the chroma line they make, at a time; some of those for each thread.
    const PAIRS: usize = 8;
    out_y
        .par_chunks_mut(2 * width * PAIRS)
        .zip(out_u.par_chunks_mut(half * PAIRS))
        .zip(out_v.par_chunks_mut(half * PAIRS))
        .enumerate()
        .for_each_init(
            || (vec![0.0_f32; width], vec![0.0_f32; width]),
            |(cb, cr), (block, ((luma, out_u), out_v))| {
                let mut sums = vec![[0.0_f32; 2]; half];
                let lines = luma.chunks_mut(2 * width);
                let chroma_lines = out_u.chunks_mut(half).zip(out_v.chunks_mut(half));
                for (pair, (luma, (out_u, out_v))) in lines.zip(chroma_lines).enumerate() {
                    sums.fill([0.0; 2]);
                    for (odd, out) in luma.chunks_mut(width).enumerate() {
                        let row = 2 * (block * PAIRS + pair) + odd;
                        chroma_line(u, (cw, ch), (across, down), row, scale, cb);
                        chroma_line(v, (cw, ch), (across, down), row, scale, cr);
                        let source = y.get(row * width..).unwrap_or_default();
                        let pixels = out
                            .as_chunks_mut::<2>()
                            .0
                            .iter_mut()
                            .zip(source.as_chunks::<2>().0)
                            .zip(cb.as_chunks::<2>().0.iter().zip(cr.as_chunks::<2>().0));
                        // Each chroma sample lies on the first pixel of its two.
                        let mut before = None;
                        for (((out, luma), (cb, cr)), sum) in pixels.zip(&mut sums) {
                            let [own, beside] = [0, 1].map(|at: usize| {
                                let of = |values: &[f32; 2]| values.get(at).copied();
                                let luma = luma.get(at).map_or(0.0, |luma| luma.value() * scale);
                                let place = [luma, of(cb).unwrap_or(0.0), of(cr).unwrap_or(0.0)];
                                let [y, u, v, _] = table.at(place);
                                if let Some(out) = out.get_mut(at) {
                                    *out = rounded(y);
                                }
                                [u, v]
                            });
                            let last = before.unwrap_or(own);
                            for (((sum, last), own), beside) in
                                sum.iter_mut().zip(last).zip(own).zip(beside)
                            {
                                *sum += 0.25 * (last + beside) + 0.5 * own;
                            }
                            before = Some(beside);
                        }
                    }
                    for ((sum, u), v) in sums.iter().zip(out_u).zip(out_v) {
                        *u = rounded(sum[0] / 2.0);
                        *v = rounded(sum[1] / 2.0);
                    }
                }
            },
        );
    Some(out)
}

/// `value` as the nearest sample. (`as` saturates.)
#[inline(always)]
fn rounded(value: f32) -> u8 {
    (value + 0.5) as u8
}

/// The chroma of each pixel of line `row`, in the grid's cells, from `plane` (`cw` x `ch` samples, `across` and `down`
/// times fewer than the pixels): a sample lies between two lines, so a line takes three quarters of its own and one of
/// the neighbour on its other side, and on every second pixel (M6.795), so the pixel between two takes half of each.
fn chroma_line<T: Sample>(
    plane: &[T],
    (cw, ch): (usize, usize),
    (across, down): (usize, usize),
    row: usize,
    scale: f32,
    out: &mut [f32],
) {
    let line = |index: usize| {
        plane
            .get(index * cw..)
            .and_then(|rest| rest.get(..cw))
            .unwrap_or_default()
    };
    let beside = |at: usize, last: usize| {
        let own = at / 2;
        let other = if at.is_multiple_of(2) {
            own.saturating_sub(1)
        } else {
            (own + 1).min(last)
        };
        (own, other)
    };
    let (near, far) = if down == 2 {
        beside(row, ch.saturating_sub(1))
    } else {
        (row, row)
    };
    let (near, far) = (line(near), line(far));
    let of_lines = scale / 4.0;
    let down = |near: T, far: T| (3.0 * near.value() + far.value()) * of_lines;
    if across == 1 {
        for ((out, near), far) in out.iter_mut().zip(near).zip(far) {
            *out = down(*near, *far);
        }
        return;
    }
    // This sample at its own pixel, and between it and the one after it.
    let samples = || near.iter().zip(far).map(|(near, far)| down(*near, *far));
    let mut after = samples().skip(1);
    for (out, own) in out.as_chunks_mut::<2>().0.iter_mut().zip(samples()) {
        let next = after.next().unwrap_or(own);
        *out = [own, 0.5 * (own + next)];
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use filmcraft_color::{ColorInfo, Matrix, Primaries, Range, Transfer};

    use super::*;

    /// HLG (as phones record), PQ (HDR10) and SDR BT.2020, each at 10 bits.
    fn colours() -> [ColorInfo; 3] {
        let hdr = ColorInfo {
            primaries: Primaries::Bt2020,
            transfer: Transfer::Hlg,
            matrix: Matrix::Bt2020Ncl,
            range: Range::Limited,
        };
        [
            hdr,
            ColorInfo {
                transfer: Transfer::Pq,
                ..hdr
            },
            ColorInfo {
                transfer: Transfer::Bt709,
                ..hdr
            },
        ]
    }

    /// A 4:4:4 picture of `samples` (Y', Cb, Cr at 10 bits) in a row.
    fn picture(color: ColorInfo, samples: &[[u16; 3]]) -> VideoFrame {
        let plane = |at: usize| Arc::new(samples.iter().map(|sample| sample[at]).collect());
        VideoFrame {
            width: u32::try_from(samples.len()).unwrap(),
            height: 1,
            data: PixelData::Yuv16 {
                planes: [plane(0), plane(1), plane(2)],
                chroma: Chroma::C444,
                bits: 10,
                alpha: None,
            },
            color,
            par: (1, 1),
            pts: Tick(0),
        }
    }

    /// The table at a sample (10-bit codes), interpolated between its eight neighbours (as the card does).
    fn interpolated(table: &[f32], sample: [u16; 3]) -> [f32; 3] {
        let points = TABLE_POINTS as usize;
        let scale = (points - 1) as f32 / 1023.0;
        let at = sample.map(|value| f32::from(value) * scale);
        let cell = at.map(|value| (value.floor() as usize).min(points - 2));
        let fraction = [0, 1, 2].map(|axis| at[axis] - cell[axis] as f32);
        let mut out = [0.0; 3];
        for corner in 0..8 {
            let step = [corner >> 2 & 1, corner >> 1 & 1, corner & 1];
            let weight: f32 = (0..3)
                .map(|axis| {
                    if step[axis] == 1 {
                        fraction[axis]
                    } else {
                        1.0 - fraction[axis]
                    }
                })
                .product();
            let index =
                ((cell[0] + step[0]) * points + cell[1] + step[1]) * points + cell[2] + step[2];
            for channel in 0..3 {
                out[channel] += weight * table[index * 3 + channel];
            }
        }
        out
    }

    /// Samples spread over the codes a video uses (and a little past them).
    fn samples() -> Vec<[u16; 3]> {
        let mut seed = 0x9e37_79b9_u32;
        let mut next = |low: u16, high: u16| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            low + u16::try_from(seed % u32::from(high - low + 1)).unwrap()
        };
        (0..4000)
            .map(|_| [next(40, 960), next(40, 984), next(40, 984)])
            .collect()
    }

    #[test]
    fn a_pixels_colour_is_its_own() {
        // The same sample converted alone and among others comes out the same: the table holds the conversion.
        for color in colours() {
            let many = samples();
            let together = picture(color, &many).to_rgba8();
            for (at, sample) in many.iter().enumerate().step_by(97) {
                let alone = picture(color, &[*sample]).to_rgba8();
                assert_eq!(
                    alone[..3],
                    together[at * 4..at * 4 + 3],
                    "{color:?} {sample:?}"
                );
            }
        }
    }

    #[test]
    fn the_table_interpolates_the_conversion() {
        for color in colours() {
            let table = colour_table(color, 10).unwrap();
            assert_eq!(table.len(), (TABLE_POINTS.pow(3) * 3) as usize);
            let many = samples();
            let exact = picture(color, &many).to_rgba8();
            let (mut worst, mut total) = (0.0f32, 0.0f32);
            for (sample, rgba) in many.iter().zip(exact.as_chunks::<4>().0) {
                let want = bt709([rgba[0], rgba[1], rgba[2]]);
                let got = interpolated(&table, *sample);
                for channel in 0..3 {
                    let off = (got[channel] - want[channel]).abs();
                    worst = worst.max(off);
                    total += off;
                }
            }
            let mean = total / (many.len() * 3) as f32;
            eprintln!("{color:?}: worst {worst:.2}, mean {mean:.3} codes");
            assert!(mean < 0.5, "{color:?}: mean {mean}");
            assert!(worst < 4.0, "{color:?}: worst {worst}");
        }
    }

    /// M12.71: the processor's own pictures by the table: each colour as through RGB, in a DVD's matrix too, whatever the
    /// chroma's layout and the depth.
    #[test]
    fn a_picture_takes_the_tables_colours() {
        // Patches of 8 x 8 pixels of one colour each, as 4:2:0 to 4:4:4 have them alike.
        let (across, down) = (16usize, 8usize);
        let (width, height) = (across * 8, down * 8);
        let patches: Vec<[u16; 3]> = samples().into_iter().step_by(31).collect();
        let patch = |x: usize, y: usize| patches[(y / 8 * across + x / 8) % patches.len()];
        for color in colours() {
            for (chroma, bits) in [
                (Chroma::C420, 10),
                (Chroma::C422, 12),
                (Chroma::C444, 10),
                (Chroma::C420, 8),
            ] {
                let (w, h) = match chroma {
                    Chroma::C420 => (2, 2),
                    Chroma::C422 => (2, 1),
                    Chroma::C444 => (1, 1),
                };
                let plane = |at: usize, w: usize, h: usize| -> Vec<u16> {
                    (0..height / h)
                        .flat_map(|y| (0..width / w).map(move |x| (x * w, y * h)))
                        .map(|(x, y)| {
                            let code = patch(x, y)[at];
                            if bits >= 10 {
                                code << (bits - 10)
                            } else {
                                code >> (10 - bits)
                            }
                        })
                        .collect()
                };
                let planes = [plane(0, 1, 1), plane(1, w, h), plane(2, w, h)];
                let data = if bits == 8 {
                    PixelData::Yuv8 {
                        planes: planes
                            .map(|plane| Arc::new(plane.iter().map(|code| *code as u8).collect())),
                        chroma,
                        alpha: None,
                    }
                } else {
                    PixelData::Yuv16 {
                        planes: planes.map(Arc::new),
                        chroma,
                        bits,
                        alpha: None,
                    }
                };
                let frame = VideoFrame {
                    width: u32::try_from(width).unwrap(),
                    height: u32::try_from(height).unwrap(),
                    data,
                    color,
                    par: (1, 1),
                    pts: Tick(7),
                };
                let rgba = frame.to_rgba8();
                for (target, weights) in [
                    (Matrix::Bt709, (0.2126, 0.0722)),
                    (Matrix::Bt601, (0.299, 0.114)),
                ] {
                    let made = standard_picture(&frame, target).unwrap();
                    assert_eq!((made.pts, made.color.matrix), (Tick(7), target));
                    let PixelData::Yuv8 {
                        planes: [y, u, v],
                        chroma: Chroma::C420,
                        alpha: None,
                    } = &made.data
                    else {
                        panic!("not 8-bit 4:2:0");
                    };
                    let (mut worst, mut total) = (0.0f32, 0.0f32);
                    for at in 0..across * down {
                        // The middle of the patch, where nothing of its neighbours is.
                        let (x, row) = (at % across * 8 + 4, at / across * 8 + 4);
                        let pixel = (row * width + x) * 4;
                        let want =
                            standard([rgba[pixel], rgba[pixel + 1], rgba[pixel + 2]], weights);
                        let half = row / 2 * (width / 2) + x / 2;
                        let got = [y[row * width + x], u[half], v[half]];
                        for (want, got) in want.into_iter().zip(got) {
                            let off = (want - f32::from(got)).abs();
                            worst = worst.max(off);
                            total += off;
                        }
                    }
                    let mean = total / (across * down * 3) as f32;
                    assert!(
                        mean < 0.6 && worst < 4.5,
                        "{color:?} {chroma:?} {bits} {target:?}: worst {worst}, mean {mean}"
                    );
                }
            }
        }
        // RGB, and an odd width.
        let mut frame = picture(colours()[0], &[[500, 500, 500]; 3]);
        assert!(standard_picture(&frame, Matrix::Bt709).is_none());
        frame.data = PixelData::Rgba8(Arc::new(vec![0; 12]));
        assert!(standard_picture(&frame, Matrix::Bt709).is_none());
    }

    #[test]
    fn eight_bit_tables_and_other_depths() {
        let table = colour_table(colours()[0], 8).unwrap();
        assert_eq!(table.len(), (TABLE_POINTS.pow(3) * 3) as usize);
        assert!(colour_table(colours()[0], 12).is_none());
        assert_eq!(code(0, 65, 10), 0);
        assert_eq!(code(64, 65, 10), 1023);
        assert_eq!(code(64, 65, 8), 255);
    }

    /// M6.1095: films of other colours that are converted at the same time, on the same few threads, all get their tables.
    /// (A thread that made one held the lock over them, and while it waited for a part of its work it took up another film's
    /// picture, which waited for that lock.)
    #[test]
    fn tables_are_made_at_the_same_time() {
        const FILMS: usize = 2;
        let pool = rayon::ThreadPoolBuilder::new().num_threads(2);
        let pool = Arc::new(pool.build().unwrap());
        // (More than are kept.)
        let wanted: Vec<(ColorInfo, u32)> = colours()
            .into_iter()
            .flat_map(|color| [8, 10].map(|bits| (color, bits)))
            .collect();
        assert!(wanted.len() > 4);
        let (done, ended) = std::sync::mpsc::channel();
        for film in 0..FILMS {
            let (pool, wanted, done) = (Arc::clone(&pool), wanted.clone(), done.clone());
            let _ = std::thread::spawn(move || {
                let target = [Matrix::Bt601, Matrix::Bt709][film];
                for picture in 0..100 {
                    let (color, bits) = wanted[picture % wanted.len()];
                    assert!(pool.install(|| table(color, bits, target)).is_some());
                    let pause = (film * 5 + picture * 7) % 11;
                    std::thread::sleep(std::time::Duration::from_micros(pause as u64 * 300));
                }
                let _ = done.send(());
            });
        }
        for film in 0..FILMS {
            let limit = std::time::Duration::from_secs(60);
            assert_eq!(ended.recv_timeout(limit), Ok(()), "{film} of {FILMS}");
        }
    }
}
