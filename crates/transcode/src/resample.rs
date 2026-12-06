//! Encore's "Use Maximum Render Quality" (M6.327): a picture scaled down is filtered, so fine detail turns into what
//! the smaller picture can hold instead of aliasing as the usual two-by-two bilinear sampling lets it: by the area
//! average at first, since M6.656 by the three-lobed Lanczos kernel stretched by the scale (sharper; an interlaced
//! picture's fields keep the area average). M6.648: a picture scaled up is interpolated with the Lanczos kernel too
//! (it was linear between pixel centres, which blurs: a standard-definition picture made from an HD one and scaled back
//! up came 1.2 dB closer to the HD one); without "Use Maximum Render Quality" the chroma, which always comes through
//! here, is still averaged made smaller and interpolated linearly made larger ([`Enlarge`]). The rows of both passes
//! are shared out between the CPU's cores.

pub(crate) use disccraft_photo::taps::Enlarge;
use disccraft_photo::taps::{LOBES, ONE, Taps, axis_taps, lanczos, settle};

/// The extra bits the horizontal pass keeps for the vertical one.
const EXTRA: u32 = 8;

/// The fewest rows worth a thread of their own.
const ROWS_PER_WORKER: usize = 48;

/// A horizontal pass's sum (weights of [`ONE`]) kept with [`EXTRA`] more bits than a sample.
fn across_value(total: i64) -> i32 {
    let shift = 14 - EXTRA;
    i32::try_from((total + (1 << (shift - 1))) >> shift).unwrap_or(0)
}

/// A vertical pass's sum of [`across_value`]s as a sample: rounded, clamped to 0..=255 (an enlarging kernel's
/// negative lobes may overshoot either way).
fn sample_value(total: i64) -> u8 {
    let shift = 14 + EXTRA;
    u8::try_from(((total + (1 << (shift - 1))) >> shift).clamp(0, 255)).unwrap_or(u8::MAX)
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
    let columns = axis_taps(sw, cw, Enlarge::Lanczos);
    let rows = axis_taps(sh, ch, Enlarge::Lanczos);

    // Across: every source row to the picture's width, with EXTRA more bits.
    let mut across = vec![0i32; sh.checked_mul(cw)?.checked_mul(3)?];
    let across_row = |out: &mut [i32], source_row: usize| {
        let Some(row) = pixels.get(source_row * sw..(source_row + 1) * sw) else {
            return;
        };
        let (out, _) = out.as_chunks_mut::<3>();
        for (slot, taps) in out.iter_mut().zip(&columns) {
            let mut sum = [0i64; 3];
            for (offset, weight) in taps.weights.iter().enumerate() {
                if let Some(pixel) = row.get(taps.first + offset) {
                    let alpha = u32::from(pixel[3]);
                    for (total, channel) in sum.iter_mut().zip(pixel.iter().take(3)) {
                        // Composited onto black.
                        let value = (u32::from(*channel) * alpha + 127) / 255;
                        *total += i64::from(value) * i64::from(*weight);
                    }
                }
            }
            for (slot, total) in slot.iter_mut().zip(sum) {
                *slot = across_value(total);
            }
        }
    };
    in_rows(&mut across, cw * 3, |index, row| across_row(row, index));

    // Down: the picture's rows from those, into the output.
    let stride = ow * 3;
    let left = usize::try_from(x).ok()? * 3;
    let top = usize::try_from(y).ok()?;
    let content = rgb.get_mut(top * stride..(top + ch) * stride)?;
    let down_row = |out: &mut [u8], taps: &Taps| {
        let Some(out) = out.get_mut(left..left + cw * 3) else {
            return;
        };
        for (column, slot) in out.iter_mut().enumerate() {
            let mut total = 0i64;
            for (offset, weight) in taps.weights.iter().enumerate() {
                if let Some(value) = across.get((taps.first + offset) * cw * 3 + column) {
                    total += i64::from(*value) * i64::from(*weight);
                }
            }
            *slot = sample_value(total);
        }
    };
    in_rows(content, stride, |index, row| {
        if let Some(taps) = rows.get(index) {
            down_row(row, taps);
        }
    });
    Some(rgb)
}

/// M12.49: [`render_rgb_filtered`] on one plane of 8-bit samples (a Y'CbCr picture's luma, or one of its chroma planes):
/// `source` (`sw` x `sh`) scaled with [`axis_taps`] into the rectangle `(x, y, width, height)` of `out`, `stride`
/// samples a row, scaled up as `enlarge` says; the rest of `out` is left as it is. `None` when the sizes do not fit.
pub(crate) fn scale_plane_filtered(
    source: &[u8],
    (sw, sh): (usize, usize),
    out: &mut [u8],
    stride: usize,
    (x, y, width, height): (usize, usize, usize, usize),
    enlarge: Enlarge,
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
    // Exactly half each way (a 4K picture's chroma to 1080p's): each sample the average of the 2 x 2 it covers, which
    // is what the area filter's weights come to, in one go.
    // M6.656: under "Use Maximum Render Quality" (Lanczos) through the stretched kernel like any other size.
    if sw == width * 2 && sh == height * 2 && enlarge == Enlarge::Linear {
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
    let columns = axis_taps(sw, width, enlarge);
    let rows = axis_taps(sh, height, enlarge);
    // Across: every source row to the picture's width, with EXTRA more bits.
    let mut across = vec![0i32; sh.checked_mul(width)?];
    in_rows(&mut across, width, |source_row, row| {
        let Some(line) = source.get(source_row * sw..(source_row + 1) * sw) else {
            return;
        };
        for (slot, taps) in row.iter_mut().zip(&columns) {
            let total: i64 = taps
                .weights
                .iter()
                .enumerate()
                .filter_map(|(offset, weight)| {
                    Some(i64::from(*line.get(taps.first + offset)?) * i64::from(*weight))
                })
                .sum();
            *slot = across_value(total);
        }
    });
    // Down: the picture's rows from those, into the output.
    let content = out.get_mut(y * stride..(y + height) * stride)?;
    in_rows(content, stride, |index, row| {
        let (Some(taps), Some(row)) = (rows.get(index), row.get_mut(x..x + width)) else {
            return;
        };
        for (column, slot) in row.iter_mut().enumerate() {
            let total: i64 = taps
                .weights
                .iter()
                .enumerate()
                .filter_map(|(offset, weight)| {
                    Some(
                        i64::from(*across.get((taps.first + offset) * width + column)?)
                            * i64::from(*weight),
                    )
                })
                .sum();
            *slot = sample_value(total);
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
/// filtered as a picture of its own (it was sampled two by two). Across, the frame's filter (`enlarge` up).
pub(crate) fn scale_plane_fields_filtered(
    source: &[u8],
    (sw, sh): (usize, usize),
    out: &mut [u8],
    stride: usize,
    (x, y, width, height): (usize, usize, usize, usize),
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
    let columns = axis_taps(sw, width, Enlarge::Lanczos);
    let rows: Vec<Taps> = (0..height)
        .map(|row| field_taps(row, (y, height), sh))
        .collect();
    let mut across = vec![0i32; sh.checked_mul(width)?];
    in_rows(&mut across, width, |source_row, row| {
        let Some(line) = source.get(source_row * sw..(source_row + 1) * sw) else {
            return;
        };
        for (slot, taps) in row.iter_mut().zip(&columns) {
            let total: i64 = taps
                .weights
                .iter()
                .enumerate()
                .filter_map(|(offset, weight)| {
                    Some(i64::from(*line.get(taps.first + offset)?) * i64::from(*weight))
                })
                .sum();
            *slot = across_value(total);
        }
    });
    let content = out.get_mut(y * stride..(y + height) * stride)?;
    in_rows(content, stride, |index, row| {
        let (Some(taps), Some(row)) = (rows.get(index), row.get_mut(x..x + width)) else {
            return;
        };
        for (column, slot) in row.iter_mut().enumerate() {
            let total: i64 = taps
                .weights
                .iter()
                .enumerate()
                .filter(|(_, weight)| **weight != 0)
                .filter_map(|(offset, weight)| {
                    Some(
                        i64::from(*across.get((taps.first + offset) * width + column)?)
                            * i64::from(*weight),
                    )
                })
                .sum();
            *slot = sample_value(total);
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
    use super::{Enlarge, ONE, render_rgb_filtered, scale_plane_filtered};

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
        scale_plane_filtered(&source, (4, 4), &mut out, 4, (1, 1, 2, 2), Enlarge::Linear).unwrap();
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
        scale_plane_filtered(&flat, (6, 5), &mut out, 4, (0, 0, 4, 3), Enlarge::Lanczos).unwrap();
        assert!(out.iter().all(|value| *value == 123));
        // Does not fit: a rectangle past the row, a short source, a short output.
        assert!(
            scale_plane_filtered(&flat, (6, 5), &mut out, 4, (1, 0, 4, 3), Enlarge::Lanczos)
                .is_none()
        );
        assert!(
            scale_plane_filtered(
                &flat[..10],
                (6, 5),
                &mut out,
                4,
                (0, 0, 4, 3),
                Enlarge::Lanczos
            )
            .is_none()
        );
        assert!(
            scale_plane_filtered(&flat, (6, 5), &mut out, 4, (0, 1, 4, 3), Enlarge::Lanczos)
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
            Enlarge::Lanczos,
        )
        .unwrap();
        let mut back = vec![0u8; wide * rows];
        scale_plane_filtered(
            &small,
            (narrow, rows),
            &mut back,
            wide,
            (0, 0, wide, rows),
            Enlarge::Lanczos,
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
            Enlarge::Lanczos,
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
        use super::{field_taps, scale_plane_fields_filtered};
        let (sw, sh) = (8usize, 1080usize);
        let source: Vec<u8> = (0..sh)
            .flat_map(|line| std::iter::repeat_n(if line % 2 == 0 { 50 } else { 200 }, sw))
            .collect();
        let mut out = vec![0u8; 8 * 480];
        scale_plane_fields_filtered(&source, (sw, sh), &mut out, 8, (0, 0, 8, 480)).unwrap();
        for (line, row) in out.chunks(8).enumerate() {
            let expected = if line % 2 == 0 { 50 } else { 200 };
            assert!(row.iter().all(|v| *v == expected), "line {line}: {row:?}");
        }
        let mut same = vec![0u8; sw * sh];
        let ramp: Vec<u8> = (0..sw * sh).map(|i| (i % 251) as u8).collect();
        scale_plane_fields_filtered(&ramp, (sw, sh), &mut same, sw, (0, 0, sw, sh)).unwrap();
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
        scale_plane_fields_filtered(&source, (sw, sh), &mut out, 8, (0, 1, 8, 480)).unwrap();
        assert!(out[8..16].iter().all(|v| *v == 200));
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
