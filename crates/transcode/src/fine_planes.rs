//! M12.73: the planes of pictures with a chroma sample for every pixel (4:4:4: ProRes 4444, H.264 High 4:4:4, FFV1, UT Video)
//! and of pictures with an alpha plane, as the 8-bit planes the conversions work in ([`crate::plane_colour`]), without
//! going through RGB.
//!
//! Colours that only change their matrix or range are moved at each pixel, with the pixel's own chroma, before the
//! chroma is made fewer: the luma's part of it keeps the detail that 4:2:0 has not (the RGB route's one advantage).
//! Across, a chroma sample is its own pixel's twice and those beside it once each (it lies on every second pixel,
//! M6.795); down, the mean of two lines.
//!
//! What alpha leaves open is black, as the RGB route composites a picture: R'G'B' times the alpha is the luma's distance
//! from black and the chroma's from its middle times the alpha.

use crate::plane_colour::{ColourMap, Deep, PlanePicture, rounded};
use filmcraft_color::Range;
use filmcraft_frame::{Chroma, PixelData, VideoFrame};
use rayon::prelude::*;
use std::borrow::Cow;

/// How many chroma lines are made by one thread at a time.
const LINES: usize = 8;

/// Whether `frame`'s planes are made here: 4:4:4, or with a pixel that is not opaque.
pub(crate) fn is_fine(frame: &VideoFrame) -> bool {
    match &frame.data {
        PixelData::Yuv8 { chroma, alpha, .. } => {
            *chroma == Chroma::C444 || alpha.as_ref().is_some_and(|alpha| is_open(alpha, u8::MAX))
        }
        PixelData::Yuv16 {
            chroma,
            bits,
            alpha,
            ..
        } => {
            *chroma == Chroma::C444
                || alpha
                    .as_ref()
                    .is_some_and(|alpha| is_open(alpha, highest(*bits)))
        }
        _ => false,
    }
}

/// Whether a value of `alpha` is below `opaque`.
fn is_open<T: Copy + Ord + Send + Sync>(alpha: &[T], opaque: T) -> bool {
    alpha.par_iter().any(|value| *value < opaque)
}

/// The highest value of a sample of `bits` bits.
fn highest(bits: u32) -> u16 {
    u16::MAX >> 16u32.saturating_sub(bits).min(15)
}

/// `frame`'s planes ([`is_fine`]) as 8 bits, their colours moved by `map`: 4:2:0, or with `every_line` (an interlaced
/// picture, whose lines are its two fields' in turn) 4:2:2. `None`: RGB, an odd size, planes that do not fit the size,
/// or, with `every_line`, 4:2:0 under an alpha plane.
pub(crate) fn fine_planes(
    frame: &VideoFrame,
    map: Option<&ColourMap>,
    every_line: bool,
) -> Option<PlanePicture<'static>> {
    let size = (
        usize::try_from(frame.width).ok()?,
        usize::try_from(frame.height).ok()?,
    );
    let black = match frame.color.range {
        Range::Limited => 16.0,
        Range::Full => 0.0,
    };
    let moves = map.map_or_else(|| Moves::none(black), Moves::of);
    match &frame.data {
        PixelData::Yuv8 {
            planes: [y, u, v],
            chroma,
            alpha,
        } => Fine {
            planes: [y, u, v],
            chroma: *chroma,
            alpha: alpha.as_ref().map(|alpha| alpha.as_slice()),
            codes: 1.0,
            middle: 128.0,
            opaque: f32::from(u8::MAX),
            size,
        }
        .planes(&moves, every_line),
        PixelData::Yuv16 {
            planes: [y, u, v],
            chroma,
            bits,
            alpha,
        } if (8..=16).contains(bits) => Fine {
            planes: [y, u, v],
            chroma: *chroma,
            alpha: alpha.as_ref().map(|alpha| alpha.as_slice()),
            codes: Deep::of(*bits, frame.color.range).codes(),
            middle: f32::from(1u16 << (bits - 1)),
            opaque: f32::from(highest(*bits)),
            size,
        }
        .planes(&moves, every_line),
        _ => None,
    }
}

/// How a pixel's 8-bit samples, less the picture's black and the chroma's middle, become the output's.
struct Moves {
    /// The picture's black, and the output's.
    black: [f32; 2],
    /// What the luma takes of the three.
    luma: [f32; 3],
    /// What the two chromas take of the two.
    chroma: [[f32; 2]; 2],
}

impl Moves {
    /// The colours stay: the picture's black is `black`.
    fn none(black: f32) -> Self {
        Self {
            black: [black; 2],
            luma: [1.0, 0.0, 0.0],
            chroma: [[1.0, 0.0], [0.0, 1.0]],
        }
    }

    fn of(map: &ColourMap) -> Self {
        let (luma, chroma) = map.coefficients();
        Self {
            black: [f32::from(map.black), 16.0],
            luma,
            chroma,
        }
    }
}

/// A picture's planes as decoded.
struct Fine<'a, T> {
    planes: [&'a [T]; 3],
    chroma: Chroma,
    alpha: Option<&'a [T]>,
    /// How many of its samples' values make one of 8 bits.
    codes: f32,
    /// The middle of its chroma.
    middle: f32,
    /// The alpha of an opaque pixel.
    opaque: f32,
    size: (usize, usize),
}

impl<T: Copy + Send + Sync + Into<f32>> Fine<'_, T> {
    fn planes(&self, moves: &Moves, every_line: bool) -> Option<PlanePicture<'static>> {
        let (width, height) = self.size;
        // How many times fewer chroma samples there are across and down.
        let (across, down) = match self.chroma {
            Chroma::C420 => (2, 2),
            Chroma::C422 => (2, 1),
            Chroma::C444 => (1, 1),
        };
        // 4:2:0's chroma lines are an interlaced picture's two fields' in turn, not each two luma lines'.
        if every_line && down == 2 {
            return None;
        }
        if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
            return None;
        }
        let pixels = width.checked_mul(height)?;
        let (half, chroma_width) = (width / 2, width / across);
        let samples = chroma_width.checked_mul(height / down)?;
        let [y, u, v] = self.planes;
        if y.len() != pixels
            || u.len() != samples
            || v.len() != samples
            || self.alpha.is_some_and(|alpha| alpha.len() != pixels)
        {
            return None;
        }
        // The luma lines a chroma line is made of.
        let rows = if every_line { 1 } else { 2 };
        let chroma_size = half.checked_mul(height / rows)?;
        let mut out_y = vec![0u8; pixels];
        let mut out_u = vec![0u8; chroma_size];
        let mut out_v = vec![0u8; chroma_size];
        // A chroma sample's sum is of four pixels' worth a line.
        let share = if every_line { 0.25 } else { 0.125 };
        out_y
            .par_chunks_mut(width * rows * LINES)
            .zip(out_u.par_chunks_mut(half * LINES))
            .zip(out_v.par_chunks_mut(half * LINES))
            .enumerate()
            .for_each_init(
                || Lines::new(width),
                |lines, (block, ((luma, out_u), out_v))| {
                    let chroma = out_u.chunks_mut(half).zip(out_v.chunks_mut(half));
                    let made = luma.chunks_mut(width * rows).zip(chroma);
                    for (at, (luma, (out_u, out_v))) in made.enumerate() {
                        lines.sums.iter_mut().for_each(|sums| sums.fill(0.0));
                        for (row, out) in luma.chunks_mut(width).enumerate() {
                            let row = (block * LINES + at) * rows + row;
                            self.line(row, (chroma_width, across, down), moves, (lines, out));
                        }
                        let [cb, cr] = &lines.sums;
                        for (((out_u, out_v), cb), cr) in
                            out_u.iter_mut().zip(out_v).zip(cb).zip(cr)
                        {
                            let of = |[b, r]: [f32; 2]| rounded(128.0 + (b * cb + r * cr) * share);
                            *out_u = of(moves.chroma[0]);
                            *out_v = of(moves.chroma[1]);
                        }
                    }
                },
            );
        Some(PlanePicture {
            y: Cow::Owned(out_y),
            u: Cow::Owned(out_u),
            v: Cow::Owned(out_v),
            width,
            height,
        })
    }

    /// Luma line `row` into `out`, and what it gives the chroma line it belongs to added to `lines.sums`.
    fn line(
        &self,
        row: usize,
        (chroma_width, across, down): (usize, usize, usize),
        moves: &Moves,
        (lines, out): (&mut Lines, &mut [u8]),
    ) {
        let width = out.len();
        let Lines {
            alpha,
            chroma,
            sums,
        } = lines;
        if let Some(plane) = self.alpha {
            let line = plane.get(row * width..).unwrap_or_default();
            for (out, value) in alpha.iter_mut().zip(line) {
                *out = ((*value).into() / self.opaque).min(1.0);
            }
        }
        // Each pixel's chroma, less its middle.
        let [y, planes @ ..] = self.planes;
        for ((plane, line), sums) in planes.into_iter().zip(chroma.iter_mut()).zip(sums) {
            let start = row / down * chroma_width;
            let samples = plane.get(start..start + chroma_width).unwrap_or_default();
            let value = |sample: &T| ((*sample).into() - self.middle) / self.codes;
            if across == 1 {
                for (out, sample) in line.iter_mut().zip(samples) {
                    *out = value(sample);
                }
                if self.alpha.is_some() {
                    for (out, alpha) in line.iter_mut().zip(alpha.iter()) {
                        *out *= alpha;
                    }
                }
                around(line, sums.iter_mut(), |sum, around| *sum += around);
            } else {
                // (Only under an alpha plane.) A sample has the alpha of the pixels it is of.
                let both = sums.iter_mut().zip(samples);
                around(alpha, both, |(sum, sample), around| {
                    *sum += value(sample) * around;
                });
                // The pixel between two samples has half of each.
                for (at, (out, alpha)) in line.iter_mut().zip(alpha.iter()).enumerate() {
                    let of = |at: usize| samples.get(at).or(samples.last()).map_or(0.0, value);
                    *out = (of(at / 2) + of(at.div_ceil(2))) / 2.0 * alpha;
                }
            }
        }
        let line = y.get(row * width..).unwrap_or_default();
        let [black, out_black] = moves.black;
        let [from_y, from_cb, from_cr] = moves.luma;
        let [cb, cr] = chroma;
        let pixels = out.iter_mut().zip(line);
        if self.alpha.is_some() {
            for ((((out, y), alpha), cb), cr) in pixels.zip(alpha).zip(cb).zip(cr) {
                let y = ((*y).into() / self.codes - black) * *alpha;
                *out = rounded(out_black + from_y * y + from_cb * *cb + from_cr * *cr);
            }
        } else {
            for (((out, y), cb), cr) in pixels.zip(cb).zip(cr) {
                let y = (*y).into() / self.codes - black;
                *out = rounded(out_black + from_y * y + from_cb * *cb + from_cr * *cr);
            }
        }
    }
}

/// What a thread works in: a line's pixels, and the sums of a chroma line's samples.
struct Lines {
    /// Each pixel's alpha, 1 where it is opaque.
    alpha: Vec<f32>,
    /// Each pixel's two chromas, less their middle, times its alpha.
    chroma: [Vec<f32>; 2],
    sums: [Vec<f32>; 2],
}

impl Lines {
    fn new(width: usize) -> Self {
        Self {
            alpha: vec![1.0; width],
            chroma: [vec![0.0; width], vec![0.0; width]],
            sums: [vec![0.0; width / 2], vec![0.0; width / 2]],
        }
    }
}

/// Hands `add` each of `samples` with the sum around its pixel of `line` (every second one): the pixel's value twice and
/// those beside it once each, the line's first one's again before it.
fn around<S>(line: &[f32], samples: impl Iterator<Item = S>, add: impl Fn(S, f32)) {
    let mut before = line.first().copied().unwrap_or(0.0);
    for (sample, [own, beside]) in samples.zip(line.as_chunks::<2>().0) {
        add(sample, before + 2.0 * own + beside);
        before = *beside;
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::{fine_planes, is_fine};
    use crate::plane_colour::{PlanePicture, colour_map_to};
    use filmcraft_color::{ColorInfo, Matrix, Range};
    use filmcraft_frame::{Chroma, PixelData, VideoFrame};
    use std::sync::Arc;

    const WIDTH: usize = 64;
    const HEIGHT: usize = 34;

    /// A picture of `bits` bits whose samples are `sample(plane, x, y)` (8-bit codes; plane 3 the alpha, 0 to 255).
    fn picture(
        (chroma, bits): (Chroma, u32),
        color: ColorInfo,
        alpha: bool,
        sample: impl Fn(usize, usize, usize) -> f64,
    ) -> VideoFrame {
        let (across, down) = match chroma {
            Chroma::C420 => (2, 2),
            Chroma::C422 => (2, 1),
            Chroma::C444 => (1, 1),
        };
        let top = f64::from((1u32 << bits) - 1);
        let plane = |at: usize| -> Vec<u16> {
            let (across, down) = if at == 1 || at == 2 {
                (across, down)
            } else {
                (1, 1)
            };
            let codes = if at == 3 {
                top / 255.0
            } else {
                f64::from(1u32 << (bits - 8))
            };
            (0..HEIGHT / down * (WIDTH / across))
                .map(|i| (i % (WIDTH / across) * across, i / (WIDTH / across) * down))
                .map(|(x, y)| (sample(at, x, y) * codes).round().min(top) as u16)
                .collect()
        };
        let (planes, alpha) = ([plane(0), plane(1), plane(2)], alpha.then(|| plane(3)));
        let data = if bits == 8 {
            let eight =
                |plane: Vec<u16>| Arc::new(plane.iter().map(|s| *s as u8).collect::<Vec<_>>());
            PixelData::Yuv8 {
                planes: planes.map(eight),
                chroma,
                alpha: alpha.map(eight),
            }
        } else {
            PixelData::Yuv16 {
                planes: planes.map(Arc::new),
                chroma,
                bits,
                alpha: alpha.map(Arc::new),
            }
        };
        VideoFrame {
            width: WIDTH as u32,
            height: HEIGHT as u32,
            data,
            color,
            par: (1, 1),
            pts: filmcraft_time::Tick(0),
        }
    }

    /// Smooth colours with an edge in them, and an alpha that fades across.
    fn scene(plane: usize, x: usize, y: usize) -> f64 {
        let (x, y) = (x as f64, y as f64);
        let edge = if x + y > 50.0 { 24.0 } else { 0.0 };
        match plane {
            0 => 70.0 + x + y + edge,
            1 => 110.0 + x / 2.0 - y / 3.0 + edge / 2.0,
            2 => 140.0 - x / 3.0 + y / 2.0 - edge,
            _ => (x * 5.0).min(255.0),
        }
    }

    /// What the RGB route makes of `frame`: its pixels on black, in `target` at 16–235, the chroma of each two pixels by
    /// two from their own and those beside them.
    fn through_rgb(frame: &VideoFrame, target: Matrix, every_line: bool) -> [Vec<f64>; 3] {
        let rgba = frame.to_rgba8();
        let (kr, kb) = match target {
            Matrix::Bt601 => (0.299, 0.114),
            _ => (0.2126, 0.0722),
        };
        let pixel = |x: usize, y: usize| -> [f64; 3] {
            let at = (y * WIDTH + x) * 4;
            let alpha = f64::from(rgba[at + 3]) / 255.0;
            let [r, g, b] = [0, 1, 2].map(|c| f64::from(rgba[at + c]) * alpha / 255.0);
            let luma = kr * r + (1.0 - kr - kb) * g + kb * b;
            [
                16.0 + 219.0 * luma,
                128.0 + 224.0 * (b - luma) / (2.0 * (1.0 - kb)),
                128.0 + 224.0 * (r - luma) / (2.0 * (1.0 - kr)),
            ]
        };
        let rows = if every_line { 1 } else { 2 };
        let chroma = |plane: usize| -> Vec<f64> {
            (0..HEIGHT / rows * (WIDTH / 2))
                .map(|i| (i % (WIDTH / 2) * 2, i / (WIDTH / 2) * rows))
                .map(|(x, y)| {
                    (0..rows)
                        .map(|row| {
                            let of = |x: usize| pixel(x, y + row)[plane];
                            (of(x.saturating_sub(1)) + 2.0 * of(x) + of(x + 1)) / 4.0
                        })
                        .sum::<f64>()
                        / rows as f64
                })
                .collect()
        };
        let luma = (0..WIDTH * HEIGHT).map(|i| pixel(i % WIDTH, i / WIDTH)[0]);
        [luma.collect(), chroma(1), chroma(2)]
    }

    fn compare(
        made: &PlanePicture<'_>,
        wanted: &[Vec<f64>; 3],
        (worst, mean): (f64, f64),
        of: &str,
    ) {
        for (plane, wanted) in [&made.y, &made.u, &made.v].into_iter().zip(wanted) {
            assert_eq!(plane.len(), wanted.len(), "{of}");
            let off: Vec<f64> = plane
                .iter()
                .zip(wanted)
                .map(|(made, wanted)| (f64::from(*made) - wanted).abs())
                .collect();
            let (most, sum) = off
                .iter()
                .fold((0.0f64, 0.0), |(m, s), v| (m.max(*v), s + v));
            let average = sum / off.len() as f64;
            assert!(
                most <= worst && average <= mean,
                "{of}: worst {most}, mean {average}"
            );
        }
    }

    /// M12.73: 4:4:4 pictures, and those of every layout with an alpha plane, come out as through RGB: kept in their
    /// matrix, moved to the other one, from full range, of 8 to 16 bits, with a chroma line for each two luma lines or for
    /// each.
    #[test]
    fn fine_pictures_come_out_as_through_rgb() {
        let limited = ColorInfo::default();
        let full = ColorInfo {
            range: Range::Full,
            ..limited
        };
        for (color, target) in [
            (limited, Matrix::Bt709),
            (limited, Matrix::Bt601),
            (full, Matrix::Bt709),
            (full, Matrix::Bt601),
        ] {
            let map = colour_map_to(color, target).unwrap();
            for bits in [8, 10, 12, 16] {
                for (chroma, alpha) in [
                    (Chroma::C444, false),
                    (Chroma::C444, true),
                    (Chroma::C422, true),
                    (Chroma::C420, true),
                ] {
                    let frame = picture((chroma, bits), color, alpha, scene);
                    assert!(is_fine(&frame));
                    for every_line in [false, true] {
                        let of =
                            format!("{color:?} {target:?} {bits} {chroma:?} {alpha} {every_line}");
                        let made = fine_planes(&frame, map.as_ref(), every_line);
                        if every_line && chroma == Chroma::C420 {
                            assert!(made.is_none(), "{of}");
                            continue;
                        }
                        // 4:2:2 and 4:2:0 have the RGB conversion's own way to each pixel's chroma in them.
                        let limits = if chroma == Chroma::C444 {
                            (1.6, 0.45)
                        } else {
                            (9.0, 1.0)
                        };
                        let wanted = through_rgb(&frame, target, every_line);
                        compare(&made.unwrap(), &wanted, limits, &of);
                    }
                }
            }
        }
    }

    /// An opaque alpha plane is none, black is what is wholly open, and planes of another size are not taken.
    #[test]
    fn alpha_leaves_black_open() {
        let color = ColorInfo::default();
        for bits in [8, 10] {
            let of = |alpha: f64| {
                let sample = move |plane: usize, x: usize, y: usize| match plane {
                    3 => alpha,
                    _ => scene(plane, x, y),
                };
                picture((Chroma::C422, bits), color, true, sample)
            };
            assert!(!is_fine(&of(255.0)), "{bits}");
            let open = fine_planes(&of(0.0), None, false).unwrap();
            assert!(open.y.iter().all(|y| *y == 16), "{bits}");
            assert!(
                open.u.iter().chain(open.v.iter()).all(|c| *c == 128),
                "{bits}"
            );
        }
        let mut short = picture((Chroma::C444, 8), color, false, scene);
        short.height += 2;
        assert!(fine_planes(&short, None, false).is_none());
        short.height -= 1;
        assert!(fine_planes(&short, None, false).is_none());
        let rgb = VideoFrame::rgba8(2, 2, vec![0; 16]);
        assert!(!is_fine(&rgb) && fine_planes(&rgb, None, false).is_none());
    }
}
