//! M12.58: the colours of a source that the planes do not take (HDR: HLG or PQ; BT.2020; [`crate::plane_colour`]) as
//! a table the graphics card interpolates ([`crate::hd`]'s transcode on the card). The processor's path renders such
//! a picture through RGB: the media reader's `to_rgba8`, then DiscCraft's BT.709 matrix at 16–235. Each pixel's
//! colour there is its own (`to_rgba8` looks at nothing but the pixel), so the whole conversion is a function of one
//! Y'CbCr sample; the table holds it at a grid of samples, made by converting a picture of the grid exactly as the
//! processor's path converts a picture.

use std::sync::Arc;

use filmcraft_color::ColorInfo;
use filmcraft_frame::{Chroma, PixelData, VideoFrame};
use filmcraft_time::Tick;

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
    let [r, g, b] = pixel.map(f64::from);
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let values = [
        16.0 + 219.0 * luma / 255.0,
        128.0 + 224.0 * (b - luma) / (1.8556 * 255.0),
        128.0 + 224.0 * (r - luma) / (1.5748 * 255.0),
    ];
    // f32 holds them to a thousandth of a code.
    values.map(|value| value as f32)
}

/// The table of `color` at `bits` (8 to 10): for each grid point (Y', Cb, Cr) of [`TABLE_POINTS`] code values each,
/// Y' slowest and Cr fastest, its BT.709 Y'CbCr at 16–235 (three values, unrounded) as the processor's path makes it.
/// `None` for another depth.
pub(crate) fn colour_table(color: ColorInfo, bits: u32) -> Option<Vec<f32>> {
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
    Some(
        pixels
            .iter()
            .flat_map(|&[r, g, b, _]| bt709([r, g, b]))
            .collect(),
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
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

    #[test]
    fn eight_bit_tables_and_other_depths() {
        let table = colour_table(colours()[0], 8).unwrap();
        assert_eq!(table.len(), (TABLE_POINTS.pow(3) * 3) as usize);
        assert!(colour_table(colours()[0], 12).is_none());
        assert_eq!(code(0, 65, 10), 0);
        assert_eq!(code(64, 65, 10), 1023);
        assert_eq!(code(64, 65, 8), 255);
    }
}
