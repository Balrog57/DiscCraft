//! Encore's "Use Maximum Render Quality" (M6.327): a picture scaled down is filtered, so fine detail turns into what
//! the smaller picture can hold instead of aliasing as the usual two-by-two bilinear sampling lets it: by the area
//! average at first, since M6.656 by the three-lobed Lanczos kernel stretched by the scale (sharper; an interlaced
//! picture's fields keep the area average). M6.648: a picture scaled up is interpolated with the Lanczos kernel too
//! (it was linear between pixel centres, which blurs: a standard-definition picture made from an HD one and scaled back
//! up came 1.2 dB closer to the HD one); without "Use Maximum Render Quality" the chroma, which always comes through
//! here, is still averaged made smaller and interpolated linearly made larger ([`Enlarge`]). The rows of both passes
//! are shared out between the CPU's cores.

pub(crate) use disccraft_photo::taps::Enlarge;
use disccraft_photo::taps::{LOBES, ONE, Taps, axis_taps_at, axis_taps_with, lanczos, settle};

/// M6.767: an axis made smaller than half its size is filtered by the Lanczos kernel stretched by this times the scale,
/// a little sharper than the whole scale (1.0, M6.656). Measured on seven natural clips made DVDs from 1080p (scales
/// 2.67 and 2.25; one pass, scaled back up with Lanczos and compared with the 1080p source): 0.9 gained 0.41 VMAF
/// points on average at 4 Mbit/s (−0.05 to +1.08) and 0.76 at 7 Mbit/s (+0.14 to +1.59), PSNR 0.09 and 0.12 dB; 0.95
/// gained 0.27 and 0.47, 0.85 0.36 (one clip −0.32) and 0.86, 0.8 0.15 (−0.92) and 0.69; wider lost (1.1: −0.69 and
/// −1.30). Made 720p (scale 1.5) it gained nothing (MPEG-2 at 8 Mbit/s −0.05, H.264 at 4 Mbit/s −0.21), so an axis
/// made smaller by at most half keeps the whole scale; and a picture woven into fields with another moment's (1080i
/// made a DVD, M6.662) lost 1.4 and 1.8 points measured field by field against the 1080i source's fields (the same
/// footage made a progressive DVD gained 0.29 and 0.52), so it keeps the whole scale too ([`Shrink::Whole`]).
const SHRINK_WIDTH: f64 = 0.9;

/// M6.767: how a picture made smaller than half its size is filtered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shrink {
    /// By the kernel stretched by [`SHRINK_WIDTH`] times the scale (a progressive picture).
    Sharp,
    /// By the kernel stretched by the whole scale (a picture shown as fields: its lines alternate with another
    /// moment's, where the sharper kernel's detail flickers between them).
    Whole,
}

/// [`axis_taps_with`] at [`SHRINK_WIDTH`] for an axis made smaller than half its size by [`Shrink::Sharp`], at 1.0
/// otherwise.
pub(crate) fn axis_taps(source: usize, out: usize, enlarge: Enlarge, shrink: Shrink) -> Vec<Taps> {
    axis_taps_with(source, out, enlarge, shrink_width(source, out, shrink))
}

/// How many times the scale the kernel of an axis made `out` from `source` is stretched ([`axis_taps`]).
fn shrink_width(source: usize, out: usize, shrink: Shrink) -> f64 {
    if shrink == Shrink::Sharp && source > out.saturating_mul(2) {
        SHRINK_WIDTH
    } else {
        1.0
    }
}

/// M6.795: what the samples of a line of a plane are. Down, the chroma lines of 4:2:0 lie between two luma lines (an
/// interlaced frame's do in the frame), so both are the same there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Samples {
    /// A sample a pixel (luma).
    Pixels,
    /// 4:2:0's or 4:2:2's chroma: a sample on every second pixel, the first on the first (13818-2 6.1.1.8; H.264's and
    /// H.265's type 0, theirs when a stream says nothing), made chroma of another width.
    Chroma,
    /// That chroma made a sample a pixel (what the luma takes of it when a matrix changes).
    ChromaToPixels,
}

impl Samples {
    /// How much further along the source's samples an output sample's centre is than where the two lines' ends meeting
    /// puts it, for `source` samples made `out`. With `r` = source / out: luma sample `p` is made at
    /// `(p + 1/2) r - 1/2`, and chroma sample `c` lies on luma sample `2c`, so it is made at half of
    /// `(2c + 1/2) r - 1/2`: `(1 - r) / 4` after `(c + 1/2) r - 1/2`. It had been taken for a sample between two pixels:
    /// the colours of a 720 pixel picture made 1920 came out 0.83 pixels to one side, of a 1920 one made 720 0.31.
    fn shift(self, source: usize, out: usize) -> f64 {
        match self {
            Self::Pixels => 0.0,
            Self::Chroma if out == 0 => 0.0,
            Self::Chroma => (1.0 - source as f64 / out as f64) / 4.0,
            Self::ChromaToPixels => 0.25,
        }
    }
}

/// [`axis_taps`] across a line of `samples` (M6.795).
pub(crate) fn line_taps(
    (source, out): (usize, usize),
    samples: Samples,
    enlarge: Enlarge,
    shrink: Shrink,
) -> Vec<Taps> {
    let shift = samples.shift(source, out);
    axis_taps_at(
        source,
        out,
        enlarge,
        shrink_width(source, out, shrink),
        shift,
    )
}

/// M12.69: [`line_taps`] ("Use Maximum Render Quality"'s Lanczos kernel; [`Samples::Pixels`] down a picture) as the
/// graphics card's kernels take them: the same number of weights for every output sample, those of one with fewer among
/// zeros, all within the source's samples.
pub(crate) fn tap_table(
    source: usize,
    out: usize,
    samples: Samples,
    shrink: Shrink,
) -> Option<crate::hd::GpuTaps> {
    let taps = line_taps((source, out), samples, Enlarge::Lanczos, shrink);
    let table = Table::new(&taps, source)?;
    let first = table.first.iter().map(|first| u32::try_from(*first).ok());
    Some(crate::hd::GpuTaps {
        count: u32::try_from(table.count).ok()?,
        first: first.collect::<Option<_>>()?,
        weights: table.weights.into_iter().map(i32::from).collect(),
    })
}

/// M12.72: the weights of a line's output samples one after the other, the same number for each.
pub(crate) struct Table {
    /// The weights of an output sample.
    count: usize,
    /// The first source sample of each output sample.
    first: Vec<usize>,
    /// `count` weights for each output sample in turn (none is over [`ONE`]).
    weights: Vec<i16>,
}

impl Table {
    /// `taps` of a line of `source` samples: those of an output sample with fewer weights than another among zeros, all
    /// within the source's samples.
    pub(crate) fn new(taps: &[Taps], source: usize) -> Option<Self> {
        let count = taps.iter().map(|taps| taps.weights.len()).max()?;
        let mut table = Self {
            count,
            first: Vec::with_capacity(taps.len()),
            weights: vec![0; taps.len().checked_mul(count)?],
        };
        for (taps, weights) in taps.iter().zip(table.weights.chunks_exact_mut(count)) {
            // At the source's end the zeros come before.
            let first = taps.first.min(source.checked_sub(count)?);
            let before = taps.first.checked_sub(first)?;
            let weights = weights.get_mut(before..before.checked_add(taps.weights.len())?)?;
            for (slot, weight) in weights.iter_mut().zip(&taps.weights) {
                *slot = i16::try_from(*weight).ok()?;
            }
            table.first.push(first);
        }
        Some(table)
    }

    /// The first source sample of each output sample, and its weights.
    pub(crate) fn samples(&self) -> impl Iterator<Item = (usize, &[i16])> {
        self.first
            .iter()
            .copied()
            .zip(self.weights.chunks_exact(self.count.max(1)))
    }
}

/// M12.72: every row of `source` (`sw` x `sh` samples) across to `columns`' samples, with [`EXTRA`] more bits: the first
/// pass of scaling a plane. The sums are made in 32 bits (a kernel's positive weights come to less than 1.3 times
/// [`ONE`], its negative ones to less than 0.3), which the processor does several at a time.
fn across_rows(source: &[u8], (sw, sh): (usize, usize), columns: &Table) -> Option<Vec<i32>> {
    let width = columns.first.len();
    let mut across = vec![0i32; sh.checked_mul(width)?];
    in_rows(&mut across, width, |source_row, row| {
        let Some(line) = source.get(source_row * sw..(source_row + 1) * sw) else {
            return;
        };
        for (slot, (first, weights)) in row.iter_mut().zip(columns.samples()) {
            let samples = line.get(first..first + weights.len()).unwrap_or_default();
            let total: i32 = samples
                .iter()
                .zip(weights)
                .map(|(sample, weight)| i32::from(i16::from(*sample)) * i32::from(*weight))
                .sum();
            *slot = across_value(total);
        }
    });
    Some(across)
}

/// M12.72: one output row of the second pass, down the rows `width` long of `across` ([`across_rows`]) by `taps`: a whole
/// row's part at a time, in 32 bits too (what the first pass keeps is under 2^17, so the sums stay under 2^31).
pub(crate) fn down_row(across: &[i32], width: usize, taps: &Taps, out: &mut [u8]) {
    const SHIFT: u32 = 14 + EXTRA;
    // Rounded.
    let mut sums = vec![1i32 << (SHIFT - 1); width];
    for (offset, weight) in taps.weights.iter().enumerate() {
        // (An interlaced picture's other field's lines have none.)
        if *weight == 0 {
            continue;
        }
        let start = (taps.first + offset) * width;
        let line = across.get(start..start + width).unwrap_or_default();
        for (sum, value) in sums.iter_mut().zip(line) {
            *sum = sum.wrapping_add(value.wrapping_mul(*weight));
        }
    }
    for (slot, sum) in out.iter_mut().zip(sums) {
        // (A kernel's negative weights may take it past either end.)
        *slot = u8::try_from((sum >> SHIFT).clamp(0, 255)).unwrap_or(u8::MAX);
    }
}

/// The extra bits the horizontal pass keeps for the vertical one.
const EXTRA: u32 = 8;

/// The fewest rows worth a thread of their own.
const ROWS_PER_WORKER: usize = 48;

/// A horizontal pass's sum (weights of [`ONE`]) kept with [`EXTRA`] more bits than a sample.
pub(crate) fn across_value(total: i32) -> i32 {
    let shift = 14 - EXTRA;
    (total + (1 << (shift - 1))) >> shift
}

/// The source picture (RGBA, composited onto black) scaled with [`axis_taps`] into the rectangle `(x, y, width,
/// height)` of an RGB24 output `output` large, black around it. `None` when the sizes do not fit.
pub(crate) fn render_rgb_filtered(
    rgba: &[u8],
    (source_width, source_height): (u32, u32),
    (x, y, width, height): (u32, u32, u32, u32),
    (output_width, output_height): (u32, u32),
) -> Option<Vec<u8>> {
    let ow = usize::try_from(output_width).ok()?;
    let oh = usize::try_from(output_height).ok()?;
    let mut rgb = vec![0u8; ow.checked_mul(oh)?.checked_mul(3)?];
    if width == 0 || height == 0 {
        return Some(rgb);
    }
    if x.checked_add(width)? > output_width || y.checked_add(height)? > output_height {
        return None;
    }
    let sw = usize::try_from(source_width).ok()?;
    let sh = usize::try_from(source_height).ok()?;
    if sw == 0 || sh == 0 {
        return None;
    }
    let (pixels, _) = rgba.as_chunks::<4>();
    let pixels = pixels.get(..sw.checked_mul(sh)?)?;
    let (cw, ch) = (usize::try_from(width).ok()?, usize::try_from(height).ok()?);
    let columns = Table::new(&axis_taps(sw, cw, Enlarge::Lanczos, Shrink::Sharp), sw)?;
    let rows = axis_taps(sh, ch, Enlarge::Lanczos, Shrink::Sharp);

    // Across: every source row to the picture's width, with EXTRA more bits.
    let mut across = vec![0i32; sh.checked_mul(cw)?.checked_mul(3)?];
    let across_row = |out: &mut [i32], source_row: usize| {
        let Some(row) = pixels.get(source_row * sw..(source_row + 1) * sw) else {
            return;
        };
        // Composited onto black.
        let row: Vec<[i32; 3]> = row
            .iter()
            .map(|&[r, g, b, alpha]| {
                [r, g, b].map(|channel| (i32::from(channel) * i32::from(alpha) + 127) / 255)
            })
            .collect();
        let (out, _) = out.as_chunks_mut::<3>();
        for (slot, (first, weights)) in out.iter_mut().zip(columns.samples()) {
            let mut sum = [0i32; 3];
            let pixels = row.get(first..first + weights.len()).unwrap_or_default();
            for (pixel, weight) in pixels.iter().zip(weights) {
                for (total, value) in sum.iter_mut().zip(pixel) {
                    *total += value * i32::from(*weight);
                }
            }
            *slot = sum.map(across_value);
        }
    };
    in_rows(&mut across, cw * 3, |index, row| across_row(row, index));

    // Down: the picture's rows from those, into the output.
    let stride = ow * 3;
    let left = usize::try_from(x).ok()? * 3;
    let top = usize::try_from(y).ok()?;
    let content = rgb.get_mut(top * stride..(top + ch) * stride)?;
    in_rows(content, stride, |index, row| {
        let row = row.get_mut(left..left + cw * 3);
        if let (Some(taps), Some(row)) = (rows.get(index), row) {
            down_row(&across, cw * 3, taps, row);
        }
    });
    Some(rgb)
}

/// M12.49: [`render_rgb_filtered`] on one plane of 8-bit samples (a Y'CbCr picture's luma, or one of its chroma planes,
/// as `samples` says: M6.795): `source` (`sw` x `sh`) scaled with [`line_taps`] across and [`axis_taps`] down into the
/// rectangle `(x, y, width, height)` of `out`, `stride` samples a row, scaled up as `enlarge` says and down as `shrink`
/// says; the rest of `out` is left as it is. `None` when the sizes do not fit.
pub(crate) fn scale_plane_filtered(
    source: &[u8],
    (sw, sh): (usize, usize),
    out: &mut [u8],
    stride: usize,
    (x, y, width, height): (usize, usize, usize, usize),
    (samples, enlarge, shrink): (Samples, Enlarge, Shrink),
) -> Option<()> {
    if width == 0 || height == 0 {
        return Some(());
    }
    if sw == 0
        || sh == 0
        || source.len() < sw.checked_mul(sh)?
        || x.checked_add(width)? > stride
        || out.len() < y.checked_add(height)?.checked_mul(stride)?
    {
        return None;
    }
    // Exactly half each way (a 4K picture's to 1080p's): each sample the average of the 2 x 2 it covers, which
    // is what the area filter's weights come to, in one go (the chroma's: an eighth, a half and three eighths across,
    // M6.795).
    // M6.656: under "Use Maximum Render Quality" (Lanczos) through the stretched kernel like any other size.
    if sw == width * 2
        && sh == height * 2
        && enlarge == Enlarge::Linear
        && samples == Samples::Chroma
    {
        let content = out.get_mut(y * stride..(y + height) * stride)?;
        in_rows(content, stride, |index, row| {
            let (Some(top), Some(bottom), Some(row)) = (
                source.get(2 * index * sw..(2 * index + 1) * sw),
                source.get((2 * index + 1) * sw..(2 * index + 2) * sw),
                row.get_mut(x..x + width),
            ) else {
                return;
            };
            let (top, _) = top.as_chunks::<2>();
            let (bottom, _) = bottom.as_chunks::<2>();
            let mut before = match (top.first(), bottom.first()) {
                (Some([a, _]), Some([c, _])) => u16::from(*a) + u16::from(*c),
                _ => 0,
            };
            for ((slot, [a, b]), [c, d]) in row.iter_mut().zip(top).zip(bottom) {
                let own = u16::from(*a) + u16::from(*c);
                let after = u16::from(*b) + u16::from(*d);
                *slot = u8::try_from((before + 4 * own + 3 * after + 8) / 16).unwrap_or(u8::MAX);
                before = after;
            }
        });
        return Some(());
    }
    if sw == width * 2
        && sh == height * 2
        && enlarge == Enlarge::Linear
        && samples == Samples::Pixels
    {
        let content = out.get_mut(y * stride..(y + height) * stride)?;
        in_rows(content, stride, |index, row| {
            let (Some(top), Some(bottom), Some(row)) = (
                source.get(2 * index * sw..(2 * index + 1) * sw),
                source.get((2 * index + 1) * sw..(2 * index + 2) * sw),
                row.get_mut(x..x + width),
            ) else {
                return;
            };
            let (top, _) = top.as_chunks::<2>();
            let (bottom, _) = bottom.as_chunks::<2>();
            for ((slot, [a, b]), [c, d]) in row.iter_mut().zip(top).zip(bottom) {
                let sum = u16::from(*a) + u16::from(*b) + u16::from(*c) + u16::from(*d);
                *slot = u8::try_from((sum + 2) / 4).unwrap_or(u8::MAX);
            }
        });
        return Some(());
    }
    let columns = line_taps((sw, width), samples, enlarge, shrink);
    let rows = axis_taps(sh, height, enlarge, shrink);
    let across = across_rows(source, (sw, sh), &Table::new(&columns, sw)?)?;
    let content = out.get_mut(y * stride..(y + height) * stride)?;
    in_rows(content, stride, |index, row| {
        if let (Some(taps), Some(row)) = (rows.get(index), row.get_mut(x..x + width)) {
            down_row(&across, width, taps, row);
        }
    });
    Some(())
}

/// M6.651: the taps of output line `row` (of `height`, its first at line `top` of the output frame, whose parity
/// gives its field) from the `lines` source lines of an interlaced picture, in source line numbers: only the lines
/// of the output line's own field, around where the line falls in the frame, made smaller by the average over as
/// many of the field's lines as the output line covers (an area filter in the field), made larger by the Lanczos
/// kernel in the field. Each field keeps its place in the frame: an output field line at frame position c (from
/// the picture's centre-aligned scale) is at field position (c - parity) / 2.
fn field_taps(row: usize, (top, height): (usize, usize), lines: usize) -> Taps {
    let parity = (top + row) % 2;
    let field_lines = (lines + 1 - parity.min(lines)) / 2;
    let line_of = |field_line: usize| (2 * field_line + parity).min(lines.saturating_sub(1));
    if field_lines == 0 || height == 0 {
        return Taps {
            first: 0,
            weights: vec![ONE],
        };
    }
    let ratio = lines as f64 / height as f64;
    let centre = ((row as f64 + 0.5) * ratio - 0.5 - parity as f64) / 2.0;
    let last = (field_lines - 1) as f64;
    let mut raw: Vec<(usize, f64)> = Vec::new();
    if ratio > 1.0 {
        // The output field line covers `ratio` field lines around its centre (pixel j covers [j - 0.5, j + 0.5)).
        // M6.656: not the stretched Lanczos kernel of whole pictures: in a field's lines it measured sharper (VMAF up
        // 4 to 5 points on 1080i made a DVD) but 0.1 to 0.2 dB further from the reference.
        let (from, to) = (centre - ratio / 2.0, centre + ratio / 2.0);
        let first = (from + 0.5).floor().max(0.0) as usize;
        let past = ((to + 0.5).ceil().max(0.0) as usize).min(field_lines);
        for j in first..past.max(first + 1) {
            let (low, high) = (j as f64 - 0.5, j as f64 + 0.5);
            let overlap = (high.min(to) - low.max(from)).max(0.0);
            raw.push((j.min(field_lines - 1), overlap));
        }
    } else {
        let nearest = centre.floor() as i64;
        for tap in nearest - LOBES + 1..=nearest + LOBES {
            let at = (tap.max(0) as f64).min(last) as usize;
            raw.push((at, lanczos(centre - tap as f64)));
        }
    }
    // Field lines to source lines, first to last, the weights of a line met twice (the ends) added.
    let lowest = raw.iter().map(|(j, _)| *j).min().unwrap_or(0);
    let highest = raw.iter().map(|(j, _)| *j).max().unwrap_or(0);
    let mut field_weights = vec![0.0f64; highest - lowest + 1];
    for (j, weight) in raw {
        if let Some(slot) = field_weights.get_mut(j - lowest) {
            *slot += weight;
        }
    }
    let total: f64 = field_weights.iter().sum();
    // In source lines: the other field's lines between take no weight.
    let first = line_of(lowest);
    let span = line_of(highest) - first + 1;
    let mut weights = vec![0i32; span];
    for (offset, weight) in field_weights.iter().enumerate() {
        let at = line_of(lowest + offset) - first;
        if let Some(slot) = weights.get_mut(at) {
            *slot += if total.abs() > f64::EPSILON {
                (weight / total * f64::from(ONE)).round() as i32
            } else {
                0
            };
        }
    }
    // The remainder to the largest weight (the other field's lines stay at 0).
    settle(&mut weights);
    Taps { first, weights }
}

/// M6.651: [`scale_plane_filtered`] of an interlaced picture: each output line made from the lines of its own field
/// only ([`field_taps`]), at its place in the frame, so the picture's two moments are not mixed and each field is
/// filtered as a picture of its own (it was sampled two by two). Across, the frame's filter (`enlarge` up), of `samples`
/// (M6.795).
pub(crate) fn scale_plane_fields_filtered(
    source: &[u8],
    (sw, sh): (usize, usize),
    out: &mut [u8],
    stride: usize,
    (x, y, width, height): (usize, usize, usize, usize),
    samples: Samples,
) -> Option<()> {
    if width == 0 || height == 0 {
        return Some(());
    }
    if sw == 0
        || sh == 0
        || source.len() < sw.checked_mul(sh)?
        || x.checked_add(width)? > stride
        || out.len() < y.checked_add(height)?.checked_mul(stride)?
    {
        return None;
    }
    let columns = line_taps((sw, width), samples, Enlarge::Lanczos, Shrink::Whole);
    let rows: Vec<Taps> = (0..height)
        .map(|row| field_taps(row, (y, height), sh))
        .collect();
    let across = across_rows(source, (sw, sh), &Table::new(&columns, sw)?)?;
    let content = out.get_mut(y * stride..(y + height) * stride)?;
    in_rows(content, stride, |index, row| {
        if let (Some(taps), Some(row)) = (rows.get(index), row.get_mut(x..x + width)) {
            down_row(&across, width, taps, row);
        }
    });
    Some(())
}

/// Runs `fill` on each `stride`-long row of `buffer` (with its index), the rows shared out between threads.
pub(crate) fn in_rows<T: Send>(
    buffer: &mut [T],
    stride: usize,
    fill: impl Fn(usize, &mut [T]) + Sync,
) {
    if stride == 0 {
        return;
    }
    let count = buffer.len() / stride;
    if count <= ROWS_PER_WORKER {
        for (index, row) in buffer.chunks_mut(stride).enumerate() {
            fill(index, row);
        }
        return;
    }
    // M6.499: blocks of rows on the shared pool of worker threads, not threads started for each picture (several
    // transcodes side by side started them by the thousand a second, and waited on the system for them).
    use rayon::prelude::*;
    buffer
        .par_chunks_mut(ROWS_PER_WORKER * stride)
        .enumerate()
        .for_each(|(block, rows)| {
            for (offset, row) in rows.chunks_mut(stride).enumerate() {
                fill(block * ROWS_PER_WORKER + offset, row);
            }
        });
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing)]
    use super::{
        Enlarge, ONE, Samples, Shrink, axis_taps, render_rgb_filtered, scale_plane_fields_filtered,
        scale_plane_filtered,
    };
    use disccraft_photo::taps::axis_taps_with;

    /// M6.767: an axis of a progressive picture made smaller than half its size (1080p's to a DVD's) takes the kernel
    /// stretched by 0.9 times the scale; one made smaller by at most half (to 720p, or exactly half), enlarged, or of a
    /// picture shown as fields keeps the whole scale's.
    #[test]
    fn only_a_large_reduction_takes_the_narrower_kernel() {
        let taps = |source, out, shrink| axis_taps(source, out, Enlarge::Lanczos, shrink);
        let with = |source, out, width| axis_taps_with(source, out, Enlarge::Lanczos, width);
        assert_eq!(taps(1920, 720, Shrink::Sharp), with(1920, 720, 0.9));
        assert_ne!(taps(1920, 720, Shrink::Sharp), with(1920, 720, 1.0));
        assert_eq!(taps(1080, 480, Shrink::Sharp), with(1080, 480, 0.9));
        for (source, out) in [(1920, 1280), (1080, 720), (1920, 960), (720, 1920)] {
            assert_eq!(
                taps(source, out, Shrink::Sharp),
                with(source, out, 1.0),
                "{source} to {out}"
            );
        }
        assert_eq!(taps(1920, 720, Shrink::Whole), with(1920, 720, 1.0));
        assert_eq!(taps(1080, 480, Shrink::Whole), with(1080, 480, 1.0));
    }

    /// M12.49: one plane scaled into a rectangle of a larger plane: exactly half each way is each sample the
    /// rounded average of the 2 x 2 it covers (with the area filter, `Enlarge::Linear`; M6.656: the Lanczos kernel
    /// takes halving like any other size); another size the filter's weights (a flat plane stays flat);
    /// the samples around the rectangle are left as they were; sizes that do not fit are refused.
    #[test]
    fn a_plane_is_scaled_into_its_rectangle() {
        let source: Vec<u8> = vec![
            10, 20, 30, 40, //
            50, 61, 70, 80, //
            90, 100, 110, 120, //
            130, 140, 150, 161,
        ];
        let mut out = vec![7_u8; 4 * 3];
        scale_plane_filtered(
            &source,
            (4, 4),
            &mut out,
            4,
            (1, 1, 2, 2),
            (Samples::Pixels, Enlarge::Linear, Shrink::Sharp),
        )
        .unwrap();
        assert_eq!(
            out,
            [
                7, 7, 7, 7, //
                7, 35, 55, 7, //
                7, 115, 135, 7,
            ]
        );
        // A flat plane to another size stays flat.
        let flat = vec![123_u8; 6 * 5];
        let mut out = vec![0_u8; 4 * 3];
        scale_plane_filtered(
            &flat,
            (6, 5),
            &mut out,
            4,
            (0, 0, 4, 3),
            (Samples::Pixels, Enlarge::Lanczos, Shrink::Sharp),
        )
        .unwrap();
        assert!(out.iter().all(|value| *value == 123));
        // Does not fit: a rectangle past the row, a short source, a short output.
        assert!(
            scale_plane_filtered(
                &flat,
                (6, 5),
                &mut out,
                4,
                (1, 0, 4, 3),
                (Samples::Pixels, Enlarge::Lanczos, Shrink::Sharp)
            )
            .is_none()
        );
        assert!(
            scale_plane_filtered(
                &flat[..10],
                (6, 5),
                &mut out,
                4,
                (0, 0, 4, 3),
                (Samples::Pixels, Enlarge::Lanczos, Shrink::Sharp)
            )
            .is_none()
        );
        assert!(
            scale_plane_filtered(
                &flat,
                (6, 5),
                &mut out,
                4,
                (0, 1, 4, 3),
                (Samples::Pixels, Enlarge::Lanczos, Shrink::Sharp)
            )
            .is_none()
        );
    }

    /// M6.648: a detailed row made smaller and then larger again comes back closer to itself with the Lanczos kernel
    /// than by linear interpolation between pixel centres (as before), and an edge's overshoot stays in 0..=255.
    #[test]
    fn an_enlarged_picture_keeps_its_detail() {
        let (wide, narrow, rows) = (1920usize, 720usize, 4usize);
        let row: Vec<u8> = (0..wide)
            .map(|x| {
                let x = x as f64;
                (128.0 + 60.0 * (x / 9.0).sin() + 40.0 * (x / 23.0).cos()).round() as u8
            })
            .collect();
        let source = row.repeat(rows);
        let mut small = vec![0u8; narrow * rows];
        scale_plane_filtered(
            &source,
            (wide, rows),
            &mut small,
            narrow,
            (0, 0, narrow, rows),
            (Samples::Pixels, Enlarge::Lanczos, Shrink::Sharp),
        )
        .unwrap();
        let mut back = vec![0u8; wide * rows];
        scale_plane_filtered(
            &small,
            (narrow, rows),
            &mut back,
            wide,
            (0, 0, wide, rows),
            (Samples::Pixels, Enlarge::Lanczos, Shrink::Sharp),
        )
        .unwrap();
        // Linear between pixel centres, the ends held.
        let linear: Vec<u8> = (0..wide)
            .map(|x| {
                let centre =
                    ((2 * x + 1) as f64 * narrow as f64 - wide as f64) / (2.0 * wide as f64);
                let centre = centre.clamp(0.0, (narrow - 1) as f64);
                let (low, fraction) = (centre.floor() as usize, centre.fract());
                let high = (low + 1).min(narrow - 1);
                (f64::from(small[low]) * (1.0 - fraction) + f64::from(small[high]) * fraction)
                    .round() as u8
            })
            .collect();
        let error = |picture: &[u8]| {
            let mse = picture
                .iter()
                .zip(&row)
                .map(|(a, b)| (f64::from(*a) - f64::from(*b)).powi(2))
                .sum::<f64>()
                / wide as f64;
            10.0 * (255.0 * 255.0 / mse).log10()
        };
        let (lanczos, linear) = (error(&back[..wide]), error(&linear));
        assert!(
            lanczos > linear + 1.0,
            "{lanczos:.2} dB against {linear:.2}"
        );
        // A hard edge enlarged: the lobes overshoot, clamped.
        let edge: Vec<u8> = (0..16).map(|x| if x < 8 { 0 } else { 255 }).collect();
        let mut out = vec![0u8; 64];
        scale_plane_filtered(
            &edge,
            (16, 1),
            &mut out,
            64,
            (0, 0, 64, 1),
            (Samples::Pixels, Enlarge::Lanczos, Shrink::Sharp),
        )
        .unwrap();
        assert_eq!((out[0], out[63]), (0, 255));
        assert!(
            out.windows(2).any(|pair| pair[0] > pair[1]),
            "a lobe's ripple"
        );
    }

    /// M6.651: an interlaced picture's lines are made from its own field's lines only: a top field of 50 and a
    /// bottom field of 200 stay apart made smaller (sampled across the frame they mixed), kept at the same size it
    /// is the picture itself, and each line's weights add up with none on the other field's lines.
    #[test]
    fn each_field_is_scaled_in_its_own_lines() {
        use super::field_taps;
        let (sw, sh) = (8usize, 1080usize);
        let source: Vec<u8> = (0..sh)
            .flat_map(|line| std::iter::repeat_n(if line % 2 == 0 { 50 } else { 200 }, sw))
            .collect();
        let mut out = vec![0u8; 8 * 480];
        scale_plane_fields_filtered(
            &source,
            (sw, sh),
            &mut out,
            8,
            (0, 0, 8, 480),
            Samples::Pixels,
        )
        .unwrap();
        for (line, row) in out.chunks(8).enumerate() {
            let expected = if line % 2 == 0 { 50 } else { 200 };
            assert!(row.iter().all(|v| *v == expected), "line {line}: {row:?}");
        }
        let mut same = vec![0u8; sw * sh];
        let ramp: Vec<u8> = (0..sw * sh).map(|i| (i % 251) as u8).collect();
        scale_plane_fields_filtered(
            &ramp,
            (sw, sh),
            &mut same,
            sw,
            (0, 0, sw, sh),
            Samples::Pixels,
        )
        .unwrap();
        assert_eq!(same, ramp);
        for (row, height) in [
            (0, 480),
            (1, 480),
            (239, 480),
            (479, 480),
            (5, 1080),
            (700, 1440),
        ] {
            let taps = field_taps(row, (0, height), sh);
            assert_eq!(taps.weights.iter().sum::<i32>(), ONE, "{row} of {height}");
            for (offset, weight) in taps.weights.iter().enumerate() {
                if (taps.first + offset) % 2 != row % 2 {
                    assert_eq!(
                        *weight,
                        0,
                        "{row} of {height}: line {}",
                        taps.first + offset
                    );
                }
            }
        }
        // Placed from an odd line: the first output line is a bottom field's.
        let mut out = vec![0u8; 8 * 481];
        scale_plane_fields_filtered(
            &source,
            (sw, sh),
            &mut out,
            8,
            (0, 1, 8, 480),
            Samples::Pixels,
        )
        .unwrap();
        assert!(out[8..16].iter().all(|v| *v == 200));
    }

    /// M6.795: a chroma sample lies on every second pixel, the first on the first (13818-2 6.1.1.8): a picture whose
    /// chroma is its luma at those pixels still is so made another size, smaller and larger, by every filter, fields
    /// apart too, and made a sample a pixel it is the luma. (As samples between two pixels the colours had moved: by
    /// 0.83 pixels of a 720 pixel picture made 1920.)
    #[test]
    fn the_chroma_stays_on_its_pixels() {
        let height = 8usize;
        // A slope across: the place of a sample is its value.
        let across = |width: usize| move |x: f64| 20.0 + 200.0 * x / width as f64;
        for (sw, width) in [
            (720usize, 1920usize),
            (1920, 720),
            (1920, 1280),
            (3840, 1920),
        ] {
            let at = across(sw);
            let plane = |samples: usize, step: usize| -> Vec<u8> {
                let line: Vec<u8> = (0..samples)
                    .map(|x| at((x * step) as f64).round() as u8)
                    .collect();
                line.repeat(height)
            };
            let (luma, chroma) = (plane(sw, 1), plane(sw / 2, 2));
            let scale = width as f64 / sw as f64;
            // What the slope is at pixel `x` of the new picture.
            let wanted = |x: usize| at((x as f64 + 0.5) / scale - 0.5);
            for (enlarge, fields) in [
                (Enlarge::Linear, false),
                (Enlarge::Lanczos, false),
                (Enlarge::Lanczos, true),
            ] {
                let scaled = |source: &[u8], (from, to): (usize, usize), samples: Samples| {
                    let mut out = vec![0u8; to * height];
                    let place = (0, 0, to, height);
                    let size = (from, height);
                    if fields {
                        scale_plane_fields_filtered(source, size, &mut out, to, place, samples)
                    } else {
                        let how = (samples, enlarge, Shrink::Sharp);
                        scale_plane_filtered(source, size, &mut out, to, place, how)
                    }
                    .unwrap();
                    out
                };
                let of_luma = scaled(&luma, (sw, width), Samples::Pixels);
                let of_chroma = scaled(&chroma, (sw / 2, width / 2), Samples::Chroma);
                let of_pixels = scaled(&chroma, (sw / 2, width), Samples::ChromaToPixels);
                // The ends are repeated past them, so the slope ends there.
                for x in (width / 10..width * 9 / 10).filter(|x| x % 2 == 0) {
                    for (name, value) in [
                        ("luma", of_luma[width + x]),
                        ("chroma", of_chroma[width / 2 + x / 2]),
                        ("chroma at the pixels", of_pixels[width + x]),
                    ] {
                        let error = f64::from(value) - wanted(x);
                        assert!(
                            error.abs() < 0.8,
                            "{sw} to {width}, {enlarge:?}, fields {fields}: {name} at {x} is {error:.2} off"
                        );
                    }
                }
            }
        }
        // Exactly half each way goes by its own way, with the same weights.
        let noise: Vec<u8> = (0..64 * 64u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
            .collect();
        let mut out = vec![0u8; 32 * 32];
        let half = (Samples::Chroma, Enlarge::Linear, Shrink::Sharp);
        scale_plane_filtered(&noise, (64, 64), &mut out, 32, (0, 0, 32, 32), half).unwrap();
        let taps = super::line_taps((64, 32), Samples::Chroma, Enlarge::Linear, Shrink::Sharp);
        assert_eq!(
            (taps[5].first, &*taps[5].weights),
            (9, &[ONE / 8, ONE / 2, 3 * ONE / 8][..])
        );
        for (index, value) in out.iter().enumerate() {
            let (line, taps) = (index / 32 * 2, &taps[index % 32]);
            let sum: f64 = [line, line + 1]
                .into_iter()
                .flat_map(|line| taps.weights.iter().zip(&noise[line * 64 + taps.first..]))
                .map(|(weight, sample)| f64::from(*weight) * f64::from(*sample))
                .sum();
            let expected = sum / f64::from(ONE) / 2.0;
            assert!(
                (f64::from(*value) - expected).abs() <= 0.5,
                "{index}: {value} {expected}"
            );
        }
    }

    /// M12.72: the passes' sums in 32 bits, several samples at a time, are those of every weight in 64 bits, of black and
    /// white at random too (the largest sums a kernel can make).
    #[test]
    fn the_quick_sums_are_the_plain_ones() {
        let mut seed = 0x2545_F491_u32;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        for (source, out) in [
            ((1920usize, 24usize), (720usize, 10usize)),
            ((720, 10), (1920, 22)),
            ((97, 31), (41, 64)),
            ((64, 16), (32, 8)),
            ((5, 3), (40, 30)),
        ] {
            for extreme in [false, true] {
                let plane: Vec<u8> = (0..source.0 * source.1)
                    .map(|_| match (extreme, random() >> 16) {
                        (true, value) => (value % 2 * 255) as u8,
                        (false, value) => (value % 256) as u8,
                    })
                    .collect();
                for (samples, enlarge) in [
                    (Samples::Pixels, Enlarge::Lanczos),
                    (Samples::Chroma, Enlarge::Lanczos),
                    (Samples::ChromaToPixels, Enlarge::Linear),
                ] {
                    let how = (samples, enlarge, Shrink::Sharp);
                    let mut scaled = vec![0u8; out.0 * out.1];
                    let place = (0, 0, out.0, out.1);
                    scale_plane_filtered(&plane, source, &mut scaled, out.0, place, how).unwrap();
                    let columns =
                        super::line_taps((source.0, out.0), samples, enlarge, Shrink::Sharp);
                    let rows = axis_taps(source.1, out.1, enlarge, Shrink::Sharp);
                    let weighed = |taps: &disccraft_photo::taps::Taps,
                                   of: &dyn Fn(usize) -> i64| {
                        let weights = taps.weights.iter().enumerate();
                        weights
                            .map(|(at, weight)| of(taps.first + at) * i64::from(*weight))
                            .sum::<i64>()
                    };
                    for (at, value) in scaled.iter().enumerate() {
                        let (column, row) = (&columns[at % out.0], &rows[at / out.0]);
                        let across = |line: usize| {
                            let line = &plane[line * source.0..];
                            (weighed(column, &|x| i64::from(line[x])) + 32) >> 6
                        };
                        let plain = (weighed(row, &across) + (1 << 21)) >> 22;
                        assert_eq!(
                            i64::from(*value),
                            plain.clamp(0, 255),
                            "{source:?} to {out:?}, {samples:?}, {enlarge:?}: {at}"
                        );
                    }
                }
            }
        }
    }

    /// A one-pixel checkerboard scaled down averages to grey (the bilinear sampler picks pixels of it and shows
    /// a pattern); a flat colour stays itself.
    #[test]
    fn fine_detail_averages_out() {
        let (sw, sh) = (1920u32, 1080u32);
        let mut rgba = Vec::with_capacity((sw * sh * 4) as usize);
        for y in 0..sh {
            for x in 0..sw {
                let value = if (x + y) % 2 == 0 { 255 } else { 0 };
                rgba.extend_from_slice(&[value, value, value, 255]);
            }
        }
        let rgb = render_rgb_filtered(&rgba, (sw, sh), (0, 0, 720, 480), (720, 480)).unwrap();
        let (low, high) = rgb.iter().fold((255u8, 0u8), |(low, high), value| {
            (low.min(*value), high.max(*value))
        });
        assert!(low >= 100 && high <= 155, "{low}..{high}");
        let bilinear =
            crate::hd::render_rgb_at(&rgba, (sw, sh), (0, 0, 720, 480), (720, 480)).unwrap();
        let (low, high) = bilinear.iter().fold((255u8, 0u8), |(low, high), value| {
            (low.min(*value), high.max(*value))
        });
        assert!(high - low > 150, "{low}..{high}");

        let flat = [200u8, 100, 50, 255].repeat(64 * 48);
        let rgb = render_rgb_filtered(&flat, (64, 48), (4, 2, 20, 10), (30, 14)).unwrap();
        assert_eq!(&rgb[(2 * 30 + 4) * 3..(2 * 30 + 5) * 3], [200, 100, 50]);
        assert_eq!(&rgb[..3], [0, 0, 0]);
        // Upscaled, too.
        let rgb = render_rgb_filtered(&flat, (64, 48), (0, 0, 640, 480), (640, 480)).unwrap();
        assert!(rgb.chunks(3).all(|pixel| pixel == [200, 100, 50]));
        // Out of the output: refused.
        assert_eq!(
            render_rgb_filtered(&flat, (64, 48), (0, 0, 31, 14), (30, 14)),
            None
        );
    }
}
