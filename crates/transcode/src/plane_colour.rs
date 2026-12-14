//! M12.50: a decoded picture's Y'CbCr made the HD stream's (8-bit 4:2:0, BT.709 at 16–235) in its planes, without
//! going through RGB: the planes brought to 8 bits and 4:2:0 ([`plane_picture`]), then the colours moved from the
//! picture's matrix and range to BT.709's by an affine map of the samples ([`ColourMap`]). Turning the picture into
//! RGB and back took 3 to 9 of a 1080p frame's milliseconds (full range, 10 bits, 4:2:2), and the hardware encoder
//! waited on it.
//!
//! The map is the one the RGB path makes (the picture's Y'CbCr to R'G'B' by its matrix, R'G'B' to BT.709's Y'CbCr),
//! folded into one step: grey stays grey, so the luma is the picture's luma rescaled plus a part of its chroma (the
//! two matrices weigh the colours differently), and each chroma is a mix of the two chromas. The luma's part of the
//! chroma is interpolated to each pixel from where the chroma samples lie (M6.795: across on every second pixel, down
//! between two lines, of an interlaced picture two lines of their own field). Colours outside R'G'B' are kept rather
//! than clipped.

use crate::fine_planes::{fine_planes, is_fine};
use filmcraft_color::{ColorInfo, Matrix, Primaries, Range, Transfer};
use filmcraft_frame::{Chroma, PixelData, VideoFrame};
use rayon::prelude::*;
use std::borrow::Cow;

/// The fixed-point unit of the map's coefficients (16.16).
const ONE: f64 = 65_536.0;

/// Half of [`ONE`], for rounding.
const HALF: i32 = 1 << 15;

/// The fewest rows worth a thread of their own.
const ROWS_PER_WORKER: usize = 32;

/// A decoded picture's Y'CbCr as 8-bit planes, still in its own colours: 4:2:0, or (M6.790, an interlaced picture whose
/// fields' moments are made) 4:2:2 ([`full_chroma`]).
pub(crate) struct PlanePicture<'a> {
    pub(crate) y: Cow<'a, [u8]>,
    pub(crate) u: Cow<'a, [u8]>,
    pub(crate) v: Cow<'a, [u8]>,
    pub(crate) width: usize,
    pub(crate) height: usize,
}

impl PlanePicture<'_> {
    /// The lines of its chroma planes: half the luma's (4:2:0), or as many ([`full_chroma`]'s 4:2:2).
    pub(crate) fn chroma_lines(&self) -> usize {
        if self.u.len() >= (self.width / 2).saturating_mul(self.height) {
            self.height
        } else {
            self.height / 2
        }
    }
}

/// M6.790: whether `frame` has a chroma line for each of its luma's (4:2:2; NTSC DV's 4:1:1, decoded to it).
pub(crate) fn has_full_chroma(frame: &VideoFrame) -> bool {
    matches!(
        frame.data,
        PixelData::Yuv8 {
            chroma: Chroma::C422,
            ..
        } | PixelData::Yuv16 {
            chroma: Chroma::C422,
            ..
        }
    )
}

/// M6.790: an interlaced `frame`'s planes as 8 bits with all the chroma lines it has: those of 4:2:2 (8 to 16 bits;
/// NTSC DV's 4:1:1 is decoded to it), as many as the luma's, alternate between the fields as the luma's do. Made 4:2:0
/// as a progressive picture ([`plane_picture`]: each two lines averaged), each chroma line would hold both fields'
/// moments. Any other picture as [`plane_picture`] gives it.
pub(crate) fn full_chroma(frame: &VideoFrame) -> Option<PlanePicture<'_>> {
    if is_fine(frame) {
        return fine_planes(frame, None, true);
    }
    let width = usize::try_from(frame.width).ok()?;
    let height = usize::try_from(frame.height).ok()?;
    let luma = width.checked_mul(height)?;
    let [y, u, v] = match &frame.data {
        PixelData::Yuv8 {
            planes,
            chroma: Chroma::C422,
            ..
        } => planes
            .each_ref()
            .map(|plane| Cow::Borrowed(plane.as_slice())),
        PixelData::Yuv16 {
            planes,
            chroma: Chroma::C422,
            bits,
            ..
        } if (8..=16).contains(bits) => {
            let deep = Deep::of(*bits, frame.color.range);
            let [y, u, v] = planes.each_ref().map(|plane| plane.as_slice());
            [deep.luma(y), deep.chroma(u), deep.chroma(v)].map(Cow::Owned)
        }
        _ => return plane_picture(frame),
    };
    let half = luma / 2;
    let even = width > 0 && height > 0 && width.is_multiple_of(2) && height.is_multiple_of(2);
    (even && y.len() == luma && u.len() == half && v.len() == half).then_some(PlanePicture {
        y,
        u,
        v,
        width,
        height,
    })
}

/// `frame`'s planes as 8-bit 4:2:0: 8-bit 4:2:0 as decoded; 4:2:2 with each two chroma lines averaged into one;
/// 9 to 16 bits rounded to 8; M12.73: 4:4:4, and what an alpha plane leaves open on black ([`fine_planes`]). `None`
/// (rendered through RGB): RGB, an odd size, or planes that do not fit the size.
pub(crate) fn plane_picture(frame: &VideoFrame) -> Option<PlanePicture<'_>> {
    if is_fine(frame) {
        return fine_planes(frame, None, false);
    }
    let width = usize::try_from(frame.width).ok()?;
    let height = usize::try_from(frame.height).ok()?;
    if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
        return None;
    }
    let luma = width.checked_mul(height)?;
    let quarter = (width / 2).checked_mul(height / 2)?;
    let chroma_size = |chroma: Chroma| match chroma {
        Chroma::C420 => Some(quarter),
        Chroma::C422 => quarter.checked_mul(2),
        Chroma::C444 => None,
    };
    let picture = |y, u, v| PlanePicture {
        y,
        u,
        v,
        width,
        height,
    };
    match &frame.data {
        PixelData::Yuv8 {
            planes: [y, u, v],
            chroma,
            ..
        } => {
            let size = chroma_size(*chroma)?;
            if y.len() != luma || u.len() != size || v.len() != size {
                return None;
            }
            Some(picture(
                Cow::Borrowed(y.as_slice()),
                chroma8(u, *chroma, width / 2),
                chroma8(v, *chroma, width / 2),
            ))
        }
        PixelData::Yuv16 {
            planes: [y, u, v],
            chroma,
            bits,
            ..
        } => {
            if !(8..=16).contains(bits) {
                return None;
            }
            let size = chroma_size(*chroma)?;
            if y.len() != luma || u.len() != size || v.len() != size {
                return None;
            }
            let deep = Deep::of(*bits, frame.color.range);
            let chroma_plane = |plane: &[u16]| -> Vec<u8> {
                match chroma {
                    Chroma::C422 => deep.chroma_pairs(plane, width / 2),
                    _ => deep.chroma(plane),
                }
            };
            Some(picture(
                Cow::Owned(deep.luma(y)),
                Cow::Owned(chroma_plane(u)),
                Cow::Owned(chroma_plane(v)),
            ))
        }
        _ => None,
    }
}

/// `frame`'s planes as 8-bit 4:2:0 ([`plane_picture`]; with `fields`, an interlaced picture's fields kept apart,
/// [`crate::dvd_planes::field_picture`]), and what is left of `map` to do to their colours. M12.73: a matrix change of a picture
/// with a chroma sample for every pixel is made here, at each pixel ([`fine_planes`]).
pub(crate) fn mapped_picture(
    frame: &VideoFrame,
    map: Option<ColourMap>,
    fields: bool,
) -> Option<(PlanePicture<'_>, Option<ColourMap>)> {
    if fields {
        return Some((crate::dvd_planes::field_picture(frame)?, map));
    }
    match map {
        Some(map) if map.mixes() && is_fine(frame) => {
            Some((fine_planes(frame, Some(&map), false)?, None))
        }
        _ => Some((plane_picture(frame)?, map)),
    }
}

/// An 8-bit chroma plane as 4:2:0 (`width` samples a row): 4:2:0 as it is, 4:2:2 with each two lines averaged.
fn chroma8(plane: &[u8], chroma: Chroma, width: usize) -> Cow<'_, [u8]> {
    match chroma {
        Chroma::C422 => Cow::Owned(pair_lines(plane, width, |a, b| {
            narrow(u32::from(a) + u32::from(b), 1)
        })),
        _ => Cow::Borrowed(plane),
    }
}

/// How samples of 8 to 16 bits become 8-bit ones.
#[derive(Clone, Copy)]
pub(crate) enum Deep {
    /// At 16–235 each step of 8 bits is this power of two of theirs (BT.709, BT.2100: black at 16 x 2^n).
    Limited(u32),
    /// M6.796: at full range the highest value of the bits is white, 255 of 8 bits (H.273): 1023 of 10 bits,
    /// not 1020, and the chroma's middle 128 half of one more. They had been made 8-bit as 16–235's are, up to 0.75
    /// steps too bright.
    Full(u32),
}

impl Deep {
    /// For samples of `bits` (8 to 16) at `range`.
    pub(crate) fn of(bits: u32, range: Range) -> Self {
        let bits = bits.clamp(8, 16);
        match range {
            Range::Limited => Self::Limited(bits - 8),
            Range::Full => Self::Full(bits),
        }
    }

    /// How many steps of the samples make one of 8 bits.
    pub(crate) fn codes(self) -> f32 {
        match self {
            Self::Limited(shift) => (1u32 << shift) as f32,
            Self::Full(bits) => ((1u32 << bits) - 1) as f32 / 255.0,
        }
    }

    fn luma(self, plane: &[u16]) -> Vec<u8> {
        self.around(plane, 0.0)
    }

    fn chroma(self, plane: &[u16]) -> Vec<u8> {
        self.around(plane, 128.0)
    }

    /// `plane`'s samples, of a plane whose 8-bit black or middle is `middle`.
    fn around(self, plane: &[u16], middle: f32) -> Vec<u8> {
        match self {
            Self::Limited(shift) => each_sample(plane, |sample| narrow(u32::from(sample), shift)),
            Self::Full(_) => {
                let (codes, own) = (self.codes(), self.own(middle));
                each_sample(plane, |sample| {
                    rounded(middle + (f32::from(sample) - own) / codes)
                })
            }
        }
    }

    /// The samples' value of the 8-bit `middle` (0 or 128).
    fn own(self, middle: f32) -> f32 {
        match self {
            Self::Limited(bits) => middle * (1u32 << bits) as f32,
            Self::Full(bits) => middle * (1u32 << (bits - 8)) as f32,
        }
    }

    /// A 4:2:2 chroma plane (`width` samples a row) as 4:2:0 ([`pair_lines`]).
    fn chroma_pairs(self, plane: &[u16], width: usize) -> Vec<u8> {
        match self {
            Self::Limited(shift) => pair_lines(plane, width, |a, b| {
                narrow(u32::from(a) + u32::from(b), shift + 1)
            }),
            Self::Full(_) => {
                let (codes, own) = (2.0 * self.codes(), 2.0 * self.own(128.0));
                pair_lines(plane, width, |a, b| {
                    rounded(128.0 + (f32::from(a) + f32::from(b) - own) / codes)
                })
            }
        }
    }
}

/// `value` rounded to a sample (a cast takes what is below 0 as 0, what is above 255 as 255).
pub(crate) fn rounded(value: f32) -> u8 {
    (value + 0.5) as u8
}

/// `value` (a sample of 16 bits, or the sum of two) with its lowest `shift` bits rounded away, at most 255.
#[inline(always)]
fn narrow(value: u32, shift: u32) -> u8 {
    let half = (1_u32 << shift) >> 1;
    (value.wrapping_add(half) >> shift).min(255) as u8
}

/// The samples a thread takes at a time where a plane is gone through without regard to its lines: M6.921, whole runs, so
/// that the loop over one is the compiler's to make eight or sixteen at a time of.
const RUN: usize = 1 << 14;

/// Each sample of `plane` made one of 8 bits by `make`.
fn each_sample<T: Copy + Sync>(plane: &[T], make: impl Fn(T) -> u8 + Sync) -> Vec<u8> {
    let mut out = vec![0_u8; plane.len()];
    out.par_chunks_mut(RUN)
        .zip(plane.par_chunks(RUN))
        .for_each(|(out, samples)| {
            for (out, sample) in out.iter_mut().zip(samples) {
                *out = make(*sample);
            }
        });
    out
}

/// A 4:2:2 chroma plane (`width` samples a row) as 4:2:0: each two lines made one by `pair`.
fn pair_lines<T: Copy + Send + Sync>(
    plane: &[T],
    width: usize,
    pair: impl Fn(T, T) -> u8 + Send + Sync,
) -> Vec<u8> {
    let mut out = vec![0_u8; plane.len() / 2];
    if width == 0 {
        return out;
    }
    out.par_chunks_mut(width)
        .zip(plane.par_chunks(width.saturating_mul(2)))
        .for_each(|(row, lines)| {
            let (top, bottom) = lines.split_at(width.min(lines.len()));
            for ((out, a), b) in row.iter_mut().zip(top).zip(bottom) {
                *out = pair(*a, *b);
            }
        });
    out
}

/// How a picture's 8-bit Y'CbCr becomes BT.709's (or, M6.575, a DVD's BT.601) at 16–235: 16.16 fixed-point
/// coefficients of its samples less their black (the luma) and middle (the chroma).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ColourMap {
    /// The picture's black: 16 at limited range, 0 at full (what its bars are filled with).
    pub(crate) black: u8,
    /// The luma's own coefficient.
    luma: i32,
    /// The luma's part of each chroma (zero when the matrix stays BT.709).
    luma_chroma: [i32; 2],
    /// Cb from the two chromas, and Cr.
    cb: [i32; 2],
    cr: [i32; 2],
}

/// The map from `color` to BT.709 at 16–235. `None`: colours the planes do not take (BT.2020, wide primaries, an HDR
/// or linear transfer), which go by a table of the conversion through RGB (M12.71, [`crate::colour_table`]).
/// `Some(None)`: already BT.709 at 16–235.
pub(crate) fn colour_map(color: ColorInfo) -> Option<Option<ColourMap>> {
    colour_map_to(color, Matrix::Bt709)
}

/// [`colour_map`] to `target`'s matrix at 16–235 (M6.575: BT.601 for a DVD's pictures, as the RGB route's
/// conversion makes them). `Some(None)`: already in it at 16–235.
pub(crate) fn colour_map_to(color: ColorInfo, target: Matrix) -> Option<Option<ColourMap>> {
    if color.transfer != Transfer::Bt709
        || !matches!(
            color.primaries,
            Primaries::Bt709 | Primaries::Bt601_525 | Primaries::Bt601_625
        )
    {
        return None;
    }
    let coefficients = |matrix: Matrix| match matrix {
        Matrix::Bt601 => Some((0.299, 0.114)),
        Matrix::Bt709 => Some((0.2126, 0.0722)),
        Matrix::Bt2020Ncl => None,
    };
    let (kr, kb) = coefficients(color.matrix)?;
    let (target_kr, target_kb) = coefficients(target)?;
    if color.matrix == target && color.range == Range::Limited {
        return Some(None);
    }
    let (black, luma_span, chroma_span) = match color.range {
        Range::Limited => (16_u8, 219.0, 224.0),
        Range::Full => (0_u8, 255.0, 255.0),
    };
    // The picture's normalised Y' (0 to 1) and Pb, Pr (-0.5 to 0.5) as the target's, through R'G'B'.
    let to_bt709 = |y: f64, pb: f64, pr: f64| -> [f64; 3] {
        let r = y + 2.0 * (1.0 - kr) * pr;
        let b = y + 2.0 * (1.0 - kb) * pb;
        let g = (y - kr * r - kb * b) / (1.0 - kr - kb);
        let luma = target_kr * r + (1.0 - target_kr - target_kb) * g + target_kb * b;
        [
            luma,
            (b - luma) / (2.0 * (1.0 - target_kb)),
            (r - luma) / (2.0 * (1.0 - target_kr)),
        ]
    };
    let from_pb = to_bt709(0.0, 1.0, 0.0);
    let from_pr = to_bt709(0.0, 0.0, 1.0);
    let fixed = |value: f64| (value * ONE).round() as i32;
    Some(Some(ColourMap {
        black,
        luma: fixed(219.0 / luma_span),
        luma_chroma: [
            fixed(219.0 * from_pb[0] / chroma_span),
            fixed(219.0 * from_pr[0] / chroma_span),
        ],
        cb: [
            fixed(224.0 * from_pb[1] / chroma_span),
            fixed(224.0 * from_pr[1] / chroma_span),
        ],
        cr: [
            fixed(224.0 * from_pb[2] / chroma_span),
            fixed(224.0 * from_pr[2] / chroma_span),
        ],
    }))
}

/// The two chroma lines (of `lines`) that line `row` of a 4:2:0 picture lies between, the nearer first, and what it takes
/// of each in eighths. A progressive picture's chroma lines lie in the middle between two luma lines. M6.795, with
/// `fields`: an interlaced one's are its fields' in turn, each between two lines of its field, a quarter of their
/// distance below the first (the top field's) or three quarters (the bottom field's): 13818-2 6.1.1.8, H.264 figure 6-3.
/// (The two fields' moments were mixed in the luma.)
fn chroma_lines_of(row: usize, lines: usize, fields: bool) -> [(usize, i32); 2] {
    let last = lines.saturating_sub(1);
    if !fields || lines < 2 {
        let own = (row / 2).min(last);
        let other = if row.is_multiple_of(2) {
            own.saturating_sub(1)
        } else {
            (own + 1).min(last)
        };
        return [(own, 6), (other, 2)];
    }
    let (parity, line) = (row % 2, row / 2);
    // The field's chroma lines, numbered in the frame.
    let last = (lines - 1 - parity) / 2;
    let in_frame = |line: usize| 2 * line + parity;
    let own = (line / 2).min(last);
    let above = line.is_multiple_of(2);
    let other = if above {
        own.saturating_sub(1)
    } else {
        (own + 1).min(last)
    };
    // The pair's line above the chroma line is nearer to it in the top field, the one below it in the bottom field.
    let (near, far) = if above == (parity == 0) {
        (7, 1)
    } else {
        (5, 3)
    };
    [(in_frame(own), near), (in_frame(other), far)]
}

/// A fixed-point value rounded to a sample. (A sample times a few coefficients near 1 is far from an `i32`'s end.)
#[inline(always)]
fn sample(value: i32) -> u8 {
    (value.wrapping_add(HALF) >> 16).clamp(0, 255) as u8
}

impl ColourMap {
    /// Whether the luma takes a part of the chroma (the matrix changes, BT.601 to BT.709 or back), not only a new
    /// range: the chroma's resolution then shows in the luma.
    pub(crate) fn mixes(&self) -> bool {
        self.luma_chroma != [0, 0]
    }

    /// What the luma takes of a pixel's luma less its black and of its two chromas less their middle, and what the two
    /// chromas take of the two.
    pub(crate) fn coefficients(&self) -> ([f32; 3], [[f32; 2]; 2]) {
        let of = |value: i32| (f64::from(value) / ONE) as f32;
        let [cb, cr] = self.luma_chroma;
        (
            [self.luma, cb, cr].map(of),
            [self.cb.map(of), self.cr.map(of)],
        )
    }

    /// Moves a run of the two chromas.
    fn move_chroma(&self, u: &mut [u8], v: &mut [u8]) {
        for (cb, cr) in u.iter_mut().zip(v.iter_mut()) {
            let (b, r) = (i32::from(*cb) - 128, i32::from(*cr) - 128);
            *cb = sample(self.cb[0] * b + self.cb[1] * r + (128 << 16));
            *cr = sample(self.cr[0] * b + self.cr[1] * r + (128 << 16));
        }
    }

    /// Moves 4:2:0 planes of `width` x `height` (even) from the picture's colours to BT.709 at 16–235, in place: a
    /// progressive picture's, or with `fields` an interlaced one's, whose chroma lines are the two fields' in turn.
    /// `None` when the planes do not fit the size.
    pub(crate) fn apply(
        &self,
        (y, u, v): (&mut [u8], &mut [u8], &mut [u8]),
        (width, height): (usize, usize),
        fields: bool,
    ) -> Option<()> {
        let (cw, ch) = (width / 2, height / 2);
        let quarter = cw.checked_mul(ch)?;
        let pixels = width.checked_mul(height)?;
        if y.len() < pixels || u.len() < quarter || v.len() < quarter {
            return None;
        }
        if cw == 0 || ch == 0 {
            return Some(());
        }
        let (u, v) = (u.get_mut(..quarter)?, v.get_mut(..quarter)?);
        // The luma's part of each chroma sample, then the chroma itself.
        let mixes = self.luma_chroma != [0, 0];
        let mut part = vec![0_i32; if mixes { quarter } else { 0 }];
        let rows = ROWS_PER_WORKER.max(1);
        let chroma_rows = u
            .par_chunks_mut(cw.saturating_mul(rows))
            .zip(v.par_chunks_mut(cw.saturating_mul(rows)));
        if mixes {
            chroma_rows
                .zip(part.par_chunks_mut(cw.saturating_mul(rows)))
                .for_each(|((u, v), part)| {
                    for ((cb, cr), part) in u.iter_mut().zip(v.iter_mut()).zip(part.iter_mut()) {
                        let (b, r) = (i32::from(*cb) - 128, i32::from(*cr) - 128);
                        *part = self.luma_chroma[0] * b + self.luma_chroma[1] * r;
                        *cb = sample(self.cb[0] * b + self.cb[1] * r + (128 << 16));
                        *cr = sample(self.cr[0] * b + self.cr[1] * r + (128 << 16));
                    }
                });
        } else {
            chroma_rows.for_each(|(u, v)| self.move_chroma(u, v));
        }
        let black = i32::from(self.black);
        let own = |value: u8| (i32::from(value) - black) * self.luma + (16 << 16);
        let part = &part;
        y.get_mut(..pixels)?
            .par_chunks_mut(width)
            .enumerate()
            .for_each_init(Vec::new, |between: &mut Vec<i32>, (row, luma)| {
                let [(near, near_part), (far, far_part)] = chroma_lines_of(row, ch, fields);
                let line = |index: usize| part.get(index * cw..(index + 1) * cw);
                let lines = if mixes {
                    line(near).zip(line(far))
                } else {
                    None
                };
                let Some((near, far)) = lines else {
                    for value in luma.iter_mut() {
                        *value = sample(own(*value));
                    }
                    return;
                };
                // What this line takes of each chroma sample across, the last once more. Across, a chroma sample lies on
                // every second pixel (M6.795); the pixel between two has half of each.
                between.clear();
                between.extend(
                    near.iter()
                        .zip(far)
                        .map(|(near, far)| near_part * near + far_part * far),
                );
                between.extend(between.last().copied());
                let beside = between.get(1..).unwrap_or_default();
                let pairs = luma
                    .as_chunks_mut::<2>()
                    .0
                    .iter_mut()
                    .zip(between.iter().zip(beside));
                for ([first, second], (here, next)) in pairs {
                    *first = sample(own(*first) + (here + here) / 16);
                    *second = sample(own(*second) + (here + next) / 16);
                }
            });
        Some(())
    }

    /// M6.575: the part of the chroma that each luma sample takes when the matrix changes ([`ColourMap::mixes`]),
    /// for each chroma sample of `u` and `v`, in luma steps around 128 (128: none). Scaled to the luma's samples as the
    /// luma is, it stands in for the chroma at the luma's resolution, which the RGB route has (each pixel's own
    /// colour) and the picture made smaller does not.
    pub(crate) fn luma_part(&self, u: &[u8], v: &[u8]) -> Vec<u8> {
        let mut out = vec![0_u8; u.len().min(v.len())];
        out.par_chunks_mut(RUN)
            .zip(u.par_chunks(RUN).zip(v.par_chunks(RUN)))
            .for_each(|(out, (u, v))| {
                for (out, (cb, cr)) in out.iter_mut().zip(u.iter().zip(v)) {
                    let (b, r) = (i32::from(*cb) - 128, i32::from(*cr) - 128);
                    let part = (self.luma_chroma[0] * b + self.luma_chroma[1] * r + HALF) >> 16;
                    *out = (part + 128).clamp(0, 255) as u8;
                }
            });
        out
    }

    /// [`ColourMap::apply`] with the luma's part of the chroma given for each luma sample (`part`, from
    /// [`ColourMap::luma_part`] scaled to the luma's samples), not worked out from the 4:2:0 chroma beside it.
    pub(crate) fn apply_with_part(
        &self,
        (y, u, v): (&mut [u8], &mut [u8], &mut [u8]),
        part: &[u8],
        (width, height): (usize, usize),
    ) -> Option<()> {
        let quarter = (width / 2).checked_mul(height / 2)?;
        let pixels = width.checked_mul(height)?;
        if y.len() < pixels || part.len() < pixels || u.len() < quarter || v.len() < quarter {
            return None;
        }
        let (u, v) = (u.get_mut(..quarter)?, v.get_mut(..quarter)?);
        u.par_chunks_mut(RUN)
            .zip(v.par_chunks_mut(RUN))
            .for_each(|(u, v)| self.move_chroma(u, v));
        let black = i32::from(self.black);
        y.get_mut(..pixels)?
            .par_chunks_mut(RUN)
            .zip(part.get(..pixels)?.par_chunks(RUN))
            .for_each(|(luma, part)| {
                for (value, part) in luma.iter_mut().zip(part) {
                    let out = (i32::from(*value) - black) * self.luma
                        + (16 << 16)
                        + ((i32::from(*part) - 128) << 16);
                    *value = sample(out);
                }
            });
        Some(())
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn frame(data: PixelData, (width, height): (u32, u32), color: ColorInfo) -> VideoFrame {
        VideoFrame {
            width,
            height,
            data,
            color,
            par: (1, 1),
            pts: filmcraft_time::Tick(0),
        }
    }

    /// 4:2:2 chroma lines are averaged in pairs, 10-bit samples rounded to 8 (4:2:0 and 4:2:2), 8-bit 4:2:0 is
    /// borrowed as it is, under an opaque alpha plane too; planes that do not fit are not taken.
    #[test]
    fn planes_are_brought_to_eight_bit_four_two_zero() {
        let color = ColorInfo::default();
        let size = (4, 2);
        let yuv8 = |chroma, u: Vec<u8>| PixelData::Yuv8 {
            planes: [Arc::new(vec![50; 8]), Arc::new(u.clone()), Arc::new(u)],
            chroma,
            alpha: None,
        };
        let same = frame(yuv8(Chroma::C420, vec![10, 20]), size, color);
        let planes = plane_picture(&same).unwrap();
        assert!(matches!(planes.u, Cow::Borrowed(_)));
        assert_eq!(&*planes.u, &[10, 20]);
        let four_two_two = frame(yuv8(Chroma::C422, vec![10, 20, 13, 30]), size, color);
        assert_eq!(&*plane_picture(&four_two_two).unwrap().u, &[12, 25]);
        let ten = |chroma, u: Vec<u16>| PixelData::Yuv16 {
            planes: [
                Arc::new(vec![64, 65, 66, 1023, 940, 941, 942, 0]),
                Arc::new(u.clone()),
                Arc::new(u),
            ],
            chroma,
            bits: 10,
            alpha: None,
        };
        let ten_420 = frame(ten(Chroma::C420, vec![512, 514]), size, color);
        let planes = plane_picture(&ten_420).unwrap();
        assert_eq!(&*planes.y, &[16, 16, 17, 255, 235, 235, 236, 0]);
        assert_eq!(&*planes.u, &[128, 129]);
        let ten_422 = frame(ten(Chroma::C422, vec![512, 514, 516, 1023]), size, color);
        let planes = plane_picture(&ten_422).unwrap();
        assert_eq!(&*planes.u, &[129, 192]);
        assert!(plane_picture(&frame(yuv8(Chroma::C444, vec![0; 4]), size, color)).is_none());
        assert!(plane_picture(&frame(yuv8(Chroma::C420, vec![0; 3]), size, color)).is_none());
        let mut with_alpha = same.clone();
        if let PixelData::Yuv8 { alpha, .. } = &mut with_alpha.data {
            *alpha = Some(Arc::new(vec![255; 8]));
        }
        let planes = plane_picture(&with_alpha).unwrap();
        assert!(matches!(planes.u, Cow::Borrowed(_)));
        assert_eq!((&*planes.y, &*planes.u), (&[50; 8][..], &[10, 20][..]));
        assert!(plane_picture(&frame(yuv8(Chroma::C420, vec![0; 2]), (3, 2), color)).is_none());
    }

    /// M6.796: at full range the highest value of 10 to 16 bits is white and the middle of the chroma 128, in every layout and
    /// for an interlaced picture's lines too.
    #[test]
    fn deep_full_range_ends_at_white() {
        let color = ColorInfo {
            range: Range::Full,
            ..ColorInfo::default()
        };
        for bits in [10u32, 12, 16] {
            let (top, middle) = (((1u32 << bits) - 1) as u16, 1u16 << (bits - 1));
            let three_quarters = (f64::from(top) * 0.75).round() as u16;
            for chroma in [Chroma::C420, Chroma::C422, Chroma::C444] {
                let samples = match chroma {
                    Chroma::C420 => 2,
                    Chroma::C422 => 4,
                    Chroma::C444 => 8,
                };
                let luma = vec![0, top, three_quarters, top, 0, top, three_quarters, top];
                let data = PixelData::Yuv16 {
                    planes: [
                        Arc::new(luma),
                        Arc::new(vec![middle; samples]),
                        Arc::new(vec![top; samples]),
                    ],
                    chroma,
                    bits,
                    alpha: None,
                };
                let frame = frame(data, (4, 2), color);
                for picture in [plane_picture(&frame), full_chroma(&frame)] {
                    let picture = picture.unwrap();
                    let of = format!("{bits} {chroma:?}");
                    assert_eq!(&*picture.y, &[0, 255, 191, 255, 0, 255, 191, 255], "{of}");
                    assert!(picture.u.iter().all(|sample| *sample == 128), "{of}");
                    assert!(picture.v.iter().all(|sample| *sample == 255), "{of}");
                }
            }
        }
    }

    /// M6.795: the luma takes its part of the chroma from where the chroma lies: on every second pixel across, between
    /// two lines down; of an interlaced picture between two lines of the same field, so a picture whose two fields have
    /// each one grey and one colour keeps each field flat.
    #[test]
    fn the_luma_takes_the_chroma_beside_it() {
        let map = colour_map_to(ColorInfo::default(), Matrix::Bt601)
            .unwrap()
            .unwrap();
        let (w, h) = (64usize, 32usize);
        // Cr climbs by two every pixel across, or every line down (a chroma line lies half a line below the first of
        // its two; of an interlaced picture too, in the frame).
        let moved = |cr: &dyn Fn(usize, usize) -> u8, fields: bool| {
            let mut y = vec![100u8; w * h];
            let mut u = vec![128u8; w * h / 4];
            let mut v: Vec<u8> = (0..w * h / 4)
                .map(|i| cr(i % (w / 2), i / (w / 2)))
                .collect();
            map.apply((&mut y, &mut u, &mut v), (w, h), fields).unwrap();
            y
        };
        // The luma of a flat picture of each Cr, unrounded.
        let flat = |cr: f64| {
            let part = f64::from(map.luma_chroma[1]) * (cr - 128.0);
            (f64::from(84 * map.luma) + part) / ONE + 16.0
        };
        let near = |value: u8, expected: f64| (f64::from(value) - expected).abs() <= 0.51;
        let across = moved(&|x, _| (68 + 4 * x) as u8, false);
        for x in 2..w - 2 {
            assert!(
                near(across[5 * w + x], flat((68 + 2 * x) as f64)),
                "pixel {x}"
            );
        }
        for fields in [false, true] {
            let down = moved(&|_, y| (69 + 8 * y) as u8, fields);
            for y in 4..h - 4 {
                let expected = flat(69.0 + 8.0 * (y as f64 - 0.5) / 2.0);
                assert!(near(down[y * w + 9], expected), "line {y}, fields {fields}");
            }
        }
        let apart = moved(&|_, y| if y % 2 == 0 { 90 } else { 200 }, true);
        for (y, line) in apart.chunks(w).enumerate() {
            let expected = flat(if y % 2 == 0 { 90.0 } else { 200.0 });
            assert!(
                line.iter().all(|value| near(*value, expected)),
                "line {y}: {line:?}"
            );
        }
    }

    /// M6.921: the picture is moved a row at a time: the same samples as one by one, each luma sample from the chroma
    /// samples beside it on its two lines.
    #[test]
    fn a_row_moved_at_once_is_its_pixels() {
        let (w, h) = (38usize, 24usize);
        let (cw, ch) = (w / 2, h / 2);
        let noise = |seed: usize| (seed.wrapping_mul(2_654_435_761) >> 13) as u8;
        let full = ColorInfo {
            range: Range::Full,
            ..ColorInfo::default()
        };
        for color in [ColorInfo::default(), full] {
            let map = colour_map_to(color, Matrix::Bt601).unwrap().unwrap();
            for fields in [false, true] {
                let y: Vec<u8> = (0..w * h).map(|at| noise(at + 1)).collect();
                let u: Vec<u8> = (0..cw * ch).map(|at| noise(at + 7_000)).collect();
                let v: Vec<u8> = (0..cw * ch).map(|at| noise(at + 90_000)).collect();
                let (mut luma, mut cb, mut cr) = (y.clone(), u.clone(), v.clone());
                map.apply((&mut luma, &mut cb, &mut cr), (w, h), fields)
                    .unwrap();
                let chroma = |at: usize| (i32::from(u[at]) - 128, i32::from(v[at]) - 128);
                for at in 0..cw * ch {
                    let (b, r) = chroma(at);
                    let moved = |[of_b, of_r]: [i32; 2]| sample(of_b * b + of_r * r + (128 << 16));
                    assert_eq!((cb[at], cr[at]), (moved(map.cb), moved(map.cr)), "{at}");
                }
                for (at, value) in luma.iter().enumerate() {
                    let (x, row) = (at % w, at / w);
                    let part = |line: usize, x: usize| {
                        let (b, r) = chroma(line * cw + x.min(cw - 1));
                        map.luma_chroma[0] * b + map.luma_chroma[1] * r
                    };
                    let lines = chroma_lines_of(row, ch, fields);
                    let sum: i32 = lines
                        .iter()
                        .map(|(line, share)| {
                            share * (part(*line, x / 2) + part(*line, x.div_ceil(2)))
                        })
                        .sum();
                    let own = (i32::from(y[at]) - i32::from(map.black)) * map.luma;
                    assert_eq!(*value, sample(own + (16 << 16) + sum / 16), "{x}, {row}");
                }
            }
        }
    }

    /// BT.709 at 16–235 needs no map; BT.2020, wide primaries and HDR transfers are not taken; BT.601 and full range
    /// keep black black, white white and grey grey, and map the colour bars' primaries where BT.709's matrix puts them.
    #[test]
    fn the_map_takes_each_colour_where_bt709_puts_it() {
        let hd = ColorInfo::default();
        assert_eq!(colour_map(hd), Some(None));
        for other in [
            ColorInfo {
                matrix: Matrix::Bt2020Ncl,
                ..hd
            },
            ColorInfo {
                primaries: Primaries::Bt2020,
                ..hd
            },
            ColorInfo {
                transfer: Transfer::Pq,
                ..hd
            },
        ] {
            assert_eq!(colour_map(other), None, "{other:?}");
        }
        let bt709 = |[r, g, b]: [f64; 3]| -> [f64; 3] {
            let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            [
                16.0 + 219.0 * y,
                128.0 + 224.0 * (b - y) / 1.8556,
                128.0 + 224.0 * (r - y) / 1.5748,
            ]
        };
        for (matrix, (kr, kb)) in [
            (Matrix::Bt601, (0.299, 0.114)),
            (Matrix::Bt709, (0.2126, 0.0722)),
        ] {
            for range in [Range::Limited, Range::Full] {
                let color = ColorInfo {
                    matrix,
                    range,
                    ..hd
                };
                let Some(Some(map)) = colour_map(color) else {
                    assert_eq!((matrix, range), (Matrix::Bt709, Range::Limited));
                    continue;
                };
                let (black, luma, chroma) = match range {
                    Range::Limited => (16.0, 219.0, 224.0),
                    Range::Full => (0.0, 255.0, 255.0),
                };
                for rgb in [
                    [0.0, 0.0, 0.0],
                    [1.0, 1.0, 1.0],
                    [0.5, 0.5, 0.5],
                    [0.75, 0.0, 0.0],
                    [0.0, 0.75, 0.0],
                    [0.0, 0.0, 0.75],
                    [0.75, 0.75, 0.0],
                ] {
                    // The colour in the picture's own Y'CbCr, a flat 2 x 2.
                    let [r, g, b] = rgb;
                    let y = kr * r + (1.0 - kr - kb) * g + kb * b;
                    let at = |value: f64| value.round().clamp(0.0, 255.0) as u8;
                    let mut planes = (
                        vec![at(black + luma * y); 4],
                        vec![at(128.0 + chroma * (b - y) / (2.0 * (1.0 - kb)))],
                        vec![at(128.0 + chroma * (r - y) / (2.0 * (1.0 - kr)))],
                    );
                    map.apply((&mut planes.0, &mut planes.1, &mut planes.2), (2, 2), false)
                        .unwrap();
                    let expected = bt709(rgb);
                    let got = [planes.0[0], planes.1[0], planes.2[0]];
                    for (got, expected) in got.iter().zip(expected) {
                        assert!(
                            (f64::from(*got) - expected).abs() <= 1.5,
                            "{matrix:?} {range:?} {rgb:?}: {got:?} vs {expected:?}"
                        );
                    }
                }
            }
        }
    }
}
