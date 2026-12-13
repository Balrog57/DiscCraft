use crate::{EncodeError, Frame420};

/// Convert RGB24 row-major data to a studio-range BT.601 4:2:0 frame.
pub(crate) fn rgb_to_frame420(
    width: u16,
    height: u16,
    rgb: &[u8],
) -> Result<Frame420, EncodeError> {
    rgb_to_frame420_as(width, height, rgb, false)
}

/// [`rgb_to_frame420`], with `interlaced` the chroma of each field on its own (M12.26): chroma row `cy` belongs to
/// the top field when even and the bottom one when odd (13818-2 6.1.1.8, figure 6-1), and is made of two lines of
/// that field, so the colours of the two moments are not mixed: three quarters of the one it lies nearer to (the top
/// field's first, the bottom field's second) and one of the other (M6.795: it was their mean).
pub(crate) fn rgb_to_frame420_as(
    width: u16,
    height: u16,
    rgb: &[u8],
    interlaced: bool,
) -> Result<Frame420, EncodeError> {
    let w = usize::from(width);
    let h = usize::from(height);
    let expected = w
        .checked_mul(h)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| error("invalid frame size"))?;

    if rgb.len() != expected {
        return Err(error("rgb length mismatch"));
    }

    let cw = w.div_ceil(2);
    let ch = h.div_ceil(2);
    let c_len = cw
        .checked_mul(ch)
        .ok_or_else(|| error("invalid chroma size"))?;
    let mut y = vec![0u8; expected / 3];
    let mut cb = vec![0u8; c_len];
    let mut cr = vec![0u8; c_len];
    if w == 0 || h == 0 {
        return Ok(Frame420 {
            width,
            height,
            y,
            cb,
            cr,
        });
    }

    // Bands of whole chroma rows (two picture rows each), [`BAND_ROWS`] picture rows a band, converted on the shared
    // pool of worker threads (M6.499: they were threads started for each picture, M6.365, which several transcodes
    // side by side started by the thousand a second).
    use rayon::prelude::*;
    let band = (BAND_ROWS / 2).max(1);
    y.par_chunks_mut(band * 2 * w)
        .zip(cb.par_chunks_mut(band * cw))
        .zip(cr.par_chunks_mut(band * cw))
        .enumerate()
        .for_each(|(index, ((y_band, cb_band), cr_band))| {
            convert_band(
                rgb,
                (w, h, interlaced),
                index * band,
                y_band,
                (cb_band, cr_band),
            );
        });

    Ok(Frame420 {
        width,
        height,
        y,
        cb,
        cr,
    })
}

/// The picture rows one task of [`rgb_to_frame420`] converts.
const BAND_ROWS: usize = 48;

/// Converts the picture rows of the chroma rows from `first_cy` on: their luma into `y_band` (whole rows of
/// `width`), their chroma into `cb_band` / `cr_band` (whole rows of half the width). A chroma sample lies on every
/// second pixel across (M6.795; 13818-2 6.1.1.8 and figure 6-1: with the luma's) and between two lines: it is half the
/// chroma of that pixel and a quarter of each beside it, of the mean of the two lines; `interlaced`: of the two lines of
/// its field ([`rgb_to_frame420_as`]). The picture's ends are repeated past them.
fn convert_band(
    rgb: &[u8],
    (width, height, interlaced): (usize, usize, bool),
    first_cy: usize,
    y_band: &mut [u8],
    (cb_band, cr_band): (&mut [u8], &mut [u8]),
) {
    let cw = width.div_ceil(2);
    let row_bytes = width * 3;
    for (offset, (cb_row, cr_row)) in cb_band
        .chunks_mut(cw)
        .zip(cr_band.chunks_mut(cw))
        .enumerate()
    {
        let cy = first_cy + offset;
        let top = cy * 2;
        let source = |py: usize| {
            (py < height)
                .then(|| rgb.get(py * row_bytes..(py + 1) * row_bytes))
                .flatten()
        };
        let rows = [source(top), source(top + 1)];
        // The chroma of a field's chroma row: lines 2cy and 2cy + 2 for the top field, 2cy - 1 and 2cy + 1 for the
        // bottom one (the last line of the field again past the picture's bottom).
        let field_rows = if !interlaced {
            rows
        } else if cy.is_multiple_of(2) {
            [source(top), source(top + 2).or(source(top))]
        } else {
            [
                top.checked_sub(1).and_then(source),
                source(top + 1).or(source(top.saturating_sub(1))),
            ]
        };
        for (dy, row) in rows.iter().enumerate() {
            let Some(row) = row else {
                continue;
            };
            let at = (offset * 2 + dy) * width;
            if let Some(out) = y_band.get_mut(at..at + width) {
                for (slot, pixel) in out.iter_mut().zip(row.as_chunks::<3>().0) {
                    let [r, g, b] = *pixel;
                    *slot = luma_from_rgb(r, g, b);
                }
            }
        }
        let [Some(first), second] = field_rows else {
            continue;
        };
        let second = second.unwrap_or(first);
        let parts = line_parts(cy, interlaced);
        // A pixel's colour between the two lines, in quarters.
        let pixels = first
            .as_chunks::<3>()
            .0
            .iter()
            .zip(second.as_chunks::<3>().0);
        let mut pixels = pixels.map(|(first, second)| -> [i32; 3] {
            let [r0, g0, b0] = first.map(i32::from);
            let [r1, g1, b1] = second.map(i32::from);
            let (a, b) = parts;
            [a * r0 + b * r1, a * g0 + b * g1, a * b0 + b * b1]
        });
        let mut before = None;
        for (cb_slot, cr_slot) in cb_row.iter_mut().zip(cr_row.iter_mut()) {
            let Some(own) = pixels.next() else {
                break;
            };
            let after = pixels.next().unwrap_or(own);
            let (cb, cr) = chroma_around(before.unwrap_or(own), own, after);
            *cb_slot = cb;
            *cr_slot = cr;
            before = Some(after);
        }
    }
}

fn error(message: &str) -> EncodeError {
    EncodeError(message.to_string())
}

fn luma_from_rgb(r: u8, g: u8, b: u8) -> u8 {
    let value = ((66 * i32::from(r) + 129 * i32::from(g) + 25 * i32::from(b) + 128) >> 8) + 16;
    clamp_u8(value, 16, 235)
}

/// What chroma row `row` takes of each of the two lines it lies between, in quarters.
fn line_parts(row: usize, interlaced: bool) -> (i32, i32) {
    match (interlaced, row.is_multiple_of(2)) {
        (false, _) => (2, 2),
        (true, true) => (3, 1),
        (true, false) => (1, 3),
    }
}

/// Cb and Cr of a sample on the pixel `own` from it and the pixels `before` and `after` it (R, G, B in quarters).
fn chroma_around(before: [i32; 3], own: [i32; 3], after: [i32; 3]) -> (u8, u8) {
    let [r0, g0, b0] = before;
    let [r1, g1, b1] = own;
    let [r2, g2, b2] = after;
    // In sixteenths.
    let (r, g, b) = (r0 + 2 * r1 + r2, g0 + 2 * g1 + g2, b0 + 2 * b1 + b2);
    let value = |sum: i32| clamp_u8(((sum + 2048) >> 12) + 128, 16, 240);
    (
        value(-38 * r - 74 * g + 112 * b),
        value(112 * r - 94 * g - 18 * b),
    )
}

fn clamp_u8(value: i32, min: u8, max: u8) -> u8 {
    let min = i32::from(min);
    let max = i32::from(max);
    if value < min {
        min as u8
    } else if value > max {
        max as u8
    } else {
        value as u8
    }
}

#[cfg(test)]
mod tests {
    use super::rgb_to_frame420;

    /// The conversion a pixel at a time, as it was before M6.365 (M6.795: with the chroma on every second pixel): the new
    /// one gives the same bytes.
    fn reference(width: usize, height: usize, rgb: &[u8]) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let y: Vec<u8> = rgb
            .as_chunks::<3>()
            .0
            .iter()
            .map(|[r, g, b]| super::luma_from_rgb(*r, *g, *b))
            .collect();
        let (cw, ch) = (width.div_ceil(2), height.div_ceil(2));
        let (mut cb, mut cr) = (vec![0u8; cw * ch], vec![0u8; cw * ch]);
        for cy in 0..ch {
            for cx in 0..cw {
                let mut sums = [0i32; 3];
                for py in [cy * 2, (cy * 2 + 1).min(height - 1)] {
                    for (px, part) in [
                        ((cx * 2).saturating_sub(1), 1),
                        (cx * 2, 2),
                        ((cx * 2 + 1).min(width - 1), 1),
                    ] {
                        let at = (py * width + px) * 3;
                        for (sum, value) in sums.iter_mut().zip(rgb.get(at..at + 3).unwrap_or(&[]))
                        {
                            *sum += 2 * part * i32::from(*value);
                        }
                    }
                }
                let [r, g, b] = sums;
                let value = |sum: i32| super::clamp_u8(((sum + 2048) >> 12) + 128, 16, 240);
                if let Some(slot) = cb.get_mut(cy * cw + cx) {
                    *slot = value(-38 * r - 74 * g + 112 * b);
                }
                if let Some(slot) = cr.get_mut(cy * cw + cx) {
                    *slot = value(112 * r - 94 * g - 18 * b);
                }
            }
        }
        (y, cb, cr)
    }

    #[test]
    fn bands_give_the_pixel_at_a_time_bytes() -> Result<(), String> {
        for (width, height) in [
            (720, 480),
            (720, 576),
            (1920, 1080),
            (7, 5),
            (1, 1),
            (2, 97),
            (353, 241),
        ] {
            let mut seed = 0x1234_5678_u32 ^ (width as u32 * 31 + height as u32);
            let rgb: Vec<u8> = (0..width * height * 3)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed >> 24) as u8
                })
                .collect();
            let frame =
                rgb_to_frame420(width as u16, height as u16, &rgb).map_err(|e| e.to_string())?;
            let (y, cb, cr) = reference(width, height, &rgb);
            assert!(
                frame.y == y && frame.cb == cb && frame.cr == cr,
                "{width}x{height}"
            );
        }
        Ok(())
    }

    /// M12.26: interlaced, each chroma row is of one field: a picture whose top field is red and bottom field blue
    /// has red chroma rows (even) and blue ones (odd); as a progressive frame every row is their mix.
    #[test]
    fn interlaced_chroma_keeps_the_fields_apart() -> Result<(), String> {
        let (width, height) = (8_usize, 8_usize);
        let mut rgb = Vec::with_capacity(width * height * 3);
        for row in 0..height {
            let pixel = if row.is_multiple_of(2) {
                [255, 0, 0]
            } else {
                [0, 0, 255]
            };
            for _ in 0..width {
                rgb.extend_from_slice(&pixel);
            }
        }
        let fields = super::rgb_to_frame420_as(8, 8, &rgb, true).map_err(|e| e.to_string())?;
        let frame = rgb_to_frame420(8, 8, &rgb).map_err(|e| e.to_string())?;
        let cr_row =
            |frame: &crate::Frame420, row: usize| frame.cr.get(row * 4).copied().unwrap_or(0);
        // Red has a high Cr, blue a low one.
        for row in 0..4_usize {
            if row.is_multiple_of(2) {
                assert!(
                    cr_row(&fields, row) > 200,
                    "row {row}: {}",
                    cr_row(&fields, row)
                );
            } else {
                assert!(
                    cr_row(&fields, row) < 130,
                    "row {row}: {}",
                    cr_row(&fields, row)
                );
            }
            let mixed = cr_row(&frame, row);
            assert!((140..200).contains(&mixed), "row {row}: {mixed}");
        }
        // The luma is the same either way.
        assert_eq!(fields.y, frame.y);
        Ok(())
    }

    /// M6.795: each chroma sample has the colour of the pixel it lies on (every second one, from the first) and of the
    /// place between two lines, of the two lines of its field when interlaced: slopes across and down keep their places.
    #[test]
    fn chroma_lies_on_every_second_pixel() -> Result<(), String> {
        let (width, height) = (32_usize, 64_usize);
        // Cr of a red of `value` with no green or blue: 112 of 256 of it, over 128.
        let cr = |value: f64| 128.0 + 112.0 * value / 256.0;
        let slope = |value: &dyn Fn(usize, usize) -> usize| -> Vec<u8> {
            (0..width * height)
                .flat_map(|at| [value(at % width, at / width) as u8, 0, 0])
                .collect()
        };
        let across = slope(&|x, _| 4 * x);
        let down = slope(&|_, y| 4 * y);
        for interlaced in [false, true] {
            let frame = |rgb: &[u8]| {
                super::rgb_to_frame420_as(width as u16, height as u16, rgb, interlaced)
                    .map_err(|error| error.to_string())
            };
            let (across, down) = (frame(&across)?, frame(&down)?);
            let at = |frame: &crate::Frame420, x: usize, y: usize| {
                f64::from(frame.cr.get(y * width / 2 + x).copied().unwrap_or(0))
            };
            for x in 1..width / 2 - 1 {
                let (value, expected) = (at(&across, x, 6), cr((4 * 2 * x) as f64));
                assert!((value - expected).abs() <= 0.51, "{x}: {value} {expected}");
            }
            for y in 2..height / 2 - 2 {
                let (value, expected) = (at(&down, 3, y), cr(4.0 * (2.0 * y as f64 + 0.5)));
                assert!(
                    (value - expected).abs() <= 0.51,
                    "line {y}, interlaced {interlaced}: {value} {expected}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn white_is_studio_range() -> Result<(), String> {
        let rgb = vec![255u8; 12];
        let frame = rgb_to_frame420(2, 2, &rgb).map_err(|e| e.to_string())?;
        let y = frame.y.first().copied().ok_or("empty luma")?;
        let cb = frame.cb.first().copied().ok_or("empty cb")?;
        let cr = frame.cr.first().copied().ok_or("empty cr")?;
        assert_eq!(y, 235);
        assert_eq!(cb, 128);
        assert_eq!(cr, 128);
        Ok(())
    }

    #[test]
    fn black_is_studio_range() -> Result<(), String> {
        let rgb = vec![0u8; 12];
        let frame = rgb_to_frame420(2, 2, &rgb).map_err(|e| e.to_string())?;
        let y = frame.y.first().copied().ok_or("empty luma")?;
        let cb = frame.cb.first().copied().ok_or("empty cb")?;
        let cr = frame.cr.first().copied().ok_or("empty cr")?;
        assert_eq!(y, 16);
        assert_eq!(cb, 128);
        assert_eq!(cr, 128);
        Ok(())
    }

    #[test]
    fn red_is_studio_range() -> Result<(), String> {
        let mut rgb = Vec::with_capacity(12);
        rgb.extend_from_slice(&[255, 0, 0]);
        rgb.extend_from_slice(&[255, 0, 0]);
        rgb.extend_from_slice(&[255, 0, 0]);
        rgb.extend_from_slice(&[255, 0, 0]);

        let frame = rgb_to_frame420(2, 2, &rgb).map_err(|e| e.to_string())?;
        let y = frame.y.first().copied().ok_or("empty luma")?;
        let cb = frame.cb.first().copied().ok_or("empty cb")?;
        let cr = frame.cr.first().copied().ok_or("empty cr")?;

        assert!((i32::from(y) - 81).abs() <= 2);
        assert!((i32::from(cb) - 90).abs() <= 2);
        assert!((i32::from(cr) - 240).abs() <= 2);
        Ok(())
    }
}
