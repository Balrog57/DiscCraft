//! A DVCPRO HD picture (SMPTE ST 370:2013 §3.7 and §4; M6.712): the frame's four channels of DIF sequences (two for
//! a 720-line picture) each code one divided block of the picture, its video segments of five compressed macro
//! blocks read in the three passes of §4.6 as at 25 and 50 Mb/s. What differs from them:
//!
//! - The picture is horizontally resampled (1 920 to 1 280 at 1080/60i, to 1 440 at 1080/50i, 1 280 to 960 at
//!   720 lines; §4.1.1.3), 4:2:2, in macro blocks of 16 × 16 (Y 2 × 2 DCT blocks, CR and CB 2 × 1 down), and at the
//!   bottom of the 1080 lines a row of 32 × 8 ones (Y 4 across, CR and CB 2 across; Fig. 18).
//! - The macro blocks are moved about before they are shared out (Figs 20–25): at 1080/60i the top four rows and the
//!   bottom three and a half go to a column of ten on the right; at 1080/50i the top row and the bottom half-row make
//!   an edge unit of their own; rows of halfway blocks (9 macro blocks, 6 at 720 lines) go in turn to the four divided
//!   blocks; super blocks of 9 × 3 macro blocks (at 720 lines, two of 27 share 6 × 9; Figs 26–31).
//! - Each compressed macro block holds eight DCT blocks (Fig. 37); the DCT is 8-8 on a frame's lines or, at 1080 lines,
//!   on one field's lines of two blocks one above the other (Fig. 32), the coefficients always in the 8-8 order
//!   (Fig. 36); the weights are a quantizer matrix (Figs 33–35) and the quantisation step depends on the QNO and the
//!   class (Table 26).

use crate::video::{
    BLOCK, Block, DC_ERROR, ID, Layout, MACRO_BITS, Picture, SEQUENCE, idct88, read_segment,
    tables, unpack, video_block,
};
use crate::{DvError, Hd, Header, System};

/// The compressed-data areas of the eight DCT blocks (Y0–Y3, CR0, CR1, CB0, CB1) of a compressed macro block, in bits
/// from its first byte (STA and QNO): 10 bytes each, 8 for the two CB (Fig. 37).
const AREAS: [(usize, usize); 8] = [
    (8, 88),
    (88, 168),
    (168, 248),
    (248, 328),
    (328, 408),
    (408, 488),
    (488, 552),
    (552, 616),
];

/// The quantizer matrix of the 1080-line systems (Figs 33 and 34, the same), luminance and colour difference, by
/// `8 × v + h`.
const MATRIX_1080: [[u16; 64]; 2] = [
    [
        128, 16, 17, 18, 18, 19, 42, 44, //
        16, 17, 18, 18, 19, 38, 43, 45, //
        17, 18, 19, 19, 40, 41, 45, 48, //
        18, 18, 19, 40, 41, 42, 46, 49, //
        18, 19, 40, 41, 42, 43, 48, 101, //
        19, 38, 41, 42, 43, 44, 98, 104, //
        42, 43, 45, 46, 48, 98, 109, 116, //
        44, 45, 48, 49, 101, 104, 116, 123,
    ],
    [
        128, 16, 17, 25, 26, 26, 42, 44, //
        16, 17, 25, 25, 26, 38, 43, 91, //
        17, 25, 26, 27, 40, 41, 91, 96, //
        25, 25, 27, 40, 41, 84, 93, 197, //
        26, 26, 40, 41, 84, 86, 191, 203, //
        26, 38, 41, 84, 86, 177, 197, 209, //
        42, 43, 91, 93, 191, 197, 219, 232, //
        44, 91, 96, 197, 203, 209, 232, 246,
    ],
];

/// The quantizer matrix of the 720-line systems (Fig. 35). The colour difference one is printed with 192 at
/// (v 4, h 5) but 172 at (5, 4), where every other weight of the four matrices is the same mirrored (and twice the
/// 1080-line one, 86, would be 172). Kept as printed: ffmpeg's 720-line files decode closer to its own decoding with
/// 192 there (3 % less squared error in the colour difference).
const MATRIX_720: [[u16; 64]; 2] = [
    [
        128, 16, 17, 18, 18, 19, 42, 44, //
        16, 17, 18, 18, 19, 38, 43, 68, //
        17, 18, 19, 19, 40, 41, 68, 96, //
        18, 18, 19, 40, 41, 63, 92, 98, //
        18, 19, 40, 41, 63, 86, 96, 202, //
        19, 38, 41, 63, 86, 88, 196, 208, //
        42, 43, 68, 92, 96, 196, 218, 232, //
        44, 68, 96, 98, 202, 208, 232, 246,
    ],
    [
        128, 24, 26, 36, 36, 38, 84, 88, //
        24, 26, 36, 36, 38, 76, 86, 182, //
        26, 36, 38, 38, 80, 82, 182, 192, //
        36, 36, 38, 80, 82, 168, 186, 394, //
        36, 38, 80, 82, 168, 192, 382, 406, //
        38, 76, 82, 168, 172, 354, 394, 418, //
        84, 86, 182, 186, 382, 394, 438, 464, //
        88, 182, 192, 394, 406, 418, 464, 492,
    ],
];

/// The weighted coefficient is the coefficient of §4.2.1 times this over the matrix's weight. ST 370 does not say
/// how 8-bit samples are scaled before weighting (only that the DC is 9 bits, ±255, §4.3.2); 32 makes the DC weight of
/// 128 a quarter, so the DC of an 8-bit picture fills the 9 bits (as at 25 and 50 Mb/s, the DC is twice the mean
/// pixel), and it is what ffmpeg's DVCPRO HD files decode with (the oracle test: 16 or 64 give 16 to 20 dB).
const WEIGHT_SCALE: f32 = 32.0;

/// The quantisation step of class 0 by QNO (Table 26). QNO 0 is not in the table: it is taken as QNO 1's.
const STEPS: [i32; 16] = [1, 1, 2, 3, 4, 5, 6, 7, 8, 16, 18, 20, 22, 24, 28, 52];

/// The quantisation step of a block of class `class` in a macro block of QNO `qno` (Table 26): class 0's doubled for
/// each class above it. The table leaves out the classes a coefficient never needs at a QNO (the step already makes
/// it fit in 9 bits); those are doubled the same way.
fn step(qno: usize, class: usize) -> i32 {
    STEPS.get(qno).copied().unwrap_or(1) << class.min(3)
}

/// How the macro blocks of a picture are laid out: the line structure and the system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Structure {
    /// 1080/60i: 1 280 × 1 080.
    I60,
    /// 1080/50i: 1 440 × 1 080.
    I50,
    /// 720/60p and 720/50p: 960 × 720.
    P720,
}

/// The shape of a macro block on the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// Y 2 × 2 DCT blocks (16 × 16), CR and CB each 2 one above the other (8 × 16).
    Square,
    /// The 1080 lines' bottom row: Y 4 across (32 × 8), CR and CB each 2 across (16 × 8).
    Bottom,
}

/// A decoded macro block: its luma x and y, its shape, whether its DCT was on fields, and its eight blocks' pixels.
type Decoded = (usize, usize, Shape, bool, [[u8; 64]; 8]);

/// Decodes the picture of a DVCPRO HD frame whose header is `header`.
pub(crate) fn decode(frame: &[u8], header: &Header, hd: Hd) -> Result<Picture, DvError> {
    let n = header.system.sequences();
    if frame.len() < header.frame_bytes() {
        return Err(DvError(
            "the frame is shorter than its DIF sequences".to_owned(),
        ));
    }
    let structure = match (hd, header.system) {
        (Hd::Lines1080, System::Lines525) => Structure::I60,
        (Hd::Lines1080, System::Lines625) => Structure::I50,
        (Hd::Lines720 { .. }, _) => Structure::P720,
    };
    // The divided block coded by the frame's first channel: 2 for a 720-line picture that is the second of its DIF
    // frame (its blocks are placed as the first's, ST 370 §4.1.3.2, but shared out by their own number).
    let first = match hd {
        Hd::Lines720 { second: true, .. } => 2,
        _ => 0,
    };
    let (width, height) = (header.width(), header.height());
    let mut planes = Planes {
        y: vec![128; width * height],
        cb: vec![128; width / 2 * height],
        cr: vec![128; width / 2 * height],
        width,
    };
    // The DIF sequences are independent: shared out between threads, each decoding its sequences' segments.
    let units = header.channels() * n;
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .clamp(1, units);
    let decoded: Vec<Vec<Decoded>> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|worker| {
                scope.spawn(move || {
                    (worker..units)
                        .step_by(threads)
                        .flat_map(|unit| {
                            let (channel, sequence) = (unit / n, unit % n);
                            (0..27).filter_map(move |s| {
                                decode_segment(frame, structure, (channel, first, n), sequence, s)
                            })
                        })
                        .flatten()
                        .collect::<Vec<Decoded>>()
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap_or_default())
            .collect()
    });
    for (x, y, shape, field, pixels) in decoded.into_iter().flatten() {
        for (l, block) in pixels.iter().enumerate() {
            put(&mut planes, (x, y, shape, field), l, block);
        }
    }
    Ok(Picture {
        width,
        height,
        layout: Layout::Yuv422,
        y: planes.y,
        cb: planes.cb,
        cr: planes.cr,
    })
}

/// The compressed macro blocks of video segment `s` (0–26) of DIF sequence `sequence` of divided block `h`, in the
/// order of its five DIF blocks: each one's super block row and column and its macro block in the super block. `None`
/// for a sequence that codes no video (1080/50i's last in channels 1 to 3, 720/50p's last two).
fn segment(
    structure: Structure,
    h: usize,
    sequence: usize,
    s: usize,
) -> Option<[(usize, usize, usize); 5]> {
    // The segment's rows (the super block row `i` in Fig. 38's a to e) and the columns, in DIF block order (§3.7.2.1).
    let rows = |i: usize, count: usize| {
        [
            (i + 2) % count,
            (i + 6) % count,
            (i + 8) % count,
            i % count,
            (i + 4) % count,
        ]
    };
    let columns = [2, 1, 3, 0, 4];
    let numbered = |rows: [usize; 5], k: usize| std::array::from_fn(|m| (rows[m], columns[m], k));
    match structure {
        Structure::I60 | Structure::P720 => {
            // Segment g of the channel (5 DIF blocks a segment, 27 a sequence): DBN = 5 (g mod 27), DSN = g / 27,
            // and g = t + 5k + 135s with s and t the super block's vertical order (§3.7.2.1).
            let g = sequence * 27 + s;
            if g >= 270 {
                return None;
            }
            let (half, k, t) = (g / 135, (g % 135) / 5, g % 5);
            Some(numbered(rows(4 * h + half + 2 * t, 10), k))
        }
        Structure::I50 if sequence == 11 => {
            // The edge unit: channel 0's last sequence, its five super blocks in a row.
            (h == 0).then_some(std::array::from_fn(|m| (11, m, s)))
        }
        Structure::I50 => {
            // g = i + 11k.
            let g = sequence * 27 + s;
            if g >= 297 {
                return None;
            }
            let (k, i) = (g / 11, g % 11);
            Some(numbered(rows(4 * h + i, 11), k))
        }
    }
}

/// Where macro block `k` of super block (`i`, `j`) of divided block `h` is on the picture: its luma x and y and its
/// shape.
fn place(
    structure: Structure,
    h: usize,
    (i, j, k): (usize, usize, usize),
) -> (usize, usize, Shape) {
    match structure {
        Structure::P720 => {
            // Two super blocks (rows i and i + 1, i even) share 6 × 9 macro blocks, numbered across (Fig. 31).
            let at = 27 * (i % 2) + k;
            let row = 9 * (i / 2) + at / 6;
            // Halfway blocks of 6: those of divided blocks 0 and 2 the even ones, 1 and 3 the odd ones (Fig. 25).
            let column = 6 * (2 * j + h % 2) + at % 6;
            (16 * column, 16 * row, Shape::Square)
        }
        Structure::I50 if i == 11 => {
            // The edge unit: the top row of 90, then the 45 bottom macro blocks (Figs 21 and 29).
            let at = 27 * j + k;
            if at < 90 {
                (16 * at, 0, Shape::Square)
            } else {
                (32 * (at - 90), 1_072, Shape::Bottom)
            }
        }
        Structure::I50 | Structure::I60 => {
            // In the divided block: super blocks of 9 × 3 (Figs 26, 27, 28, 29). Rows of halfway blocks of 9 go in
            // turn to divided blocks 0 and 1 (even rows) and 2 and 3 (odd rows), each row's even halfway blocks to 0
            // and 2, odd ones to 1 and 3 (Figs 23 and 24).
            let row = 2 * (3 * i + k / 9) + h / 2;
            let column = 9 * (2 * j + h % 2) + k % 9;
            if structure == Structure::I50 {
                // The main unit is the rows below the top one (Fig. 21).
                return (16 * column, 16 * (row + 1), Shape::Square);
            }
            // 1080/60i: the rearranged 90 × 60 (Fig. 20). The left 80 columns are the rows below the top four; the
            // right 10 hold the top four rows (A0–A7: 10 across each, one above the other), the three rows above the
            // bottom (A8–A15), and the bottom macro blocks (B16: 40 in rows of 10).
            if column < 80 {
                return (16 * column, 16 * (row + 4), Shape::Square);
            }
            let across = column - 80;
            match row {
                0..32 => (
                    16 * (10 * (row / 4) + across),
                    16 * (row % 4),
                    Shape::Square,
                ),
                32..56 => {
                    let row = row - 32;
                    (
                        16 * (10 * (row / 3) + across),
                        16 * (64 + row % 3),
                        Shape::Square,
                    )
                }
                _ => (32 * (10 * (row - 56) + across), 1_072, Shape::Bottom),
            }
        }
    }
}

/// Decodes video segment `s` of DIF sequence `sequence` of the frame's channel `channel` (coding divided block
/// `first + channel`; `n` sequences a channel): its five compressed macro blocks as pixels and where they go (`None`
/// when the sequence codes no video, or the frame is too short for it).
fn decode_segment(
    frame: &[u8],
    structure: Structure,
    (channel, first, n): (usize, usize, usize),
    sequence: usize,
    s: usize,
) -> Option<[Decoded; 5]> {
    let h = first + channel;
    let macro_blocks = segment(structure, h, sequence, s)?;
    let mut bits = [0u8; 5 * MACRO_BITS];
    let mut qno = [0usize; 5];
    for (m, chunk) in bits.as_chunks_mut::<MACRO_BITS>().0.iter_mut().enumerate() {
        let start = (channel * n + sequence) * SEQUENCE + video_block(5 * s + m) * BLOCK + ID;
        qno[m] = unpack(frame.get(start..start + MACRO_BITS / 8)?, chunk);
    }
    let blocks: [[Block; 8]; 5] = read_segment(&bits, &AREAS, &[], false);
    let matrices = if structure == Structure::P720 {
        &MATRIX_720
    } else {
        &MATRIX_1080
    };
    Some(std::array::from_fn(|m| {
        let (x, y, shape) = place(structure, h, macro_blocks[m]);
        // The DCT mode is DCT block 0's (the others' bit is reserved); the field DCT only at 1080 lines and only
        // where two blocks are one above the other.
        let field =
            structure != Structure::P720 && shape == Shape::Square && blocks[m][0].mode == 1;
        let pixels = std::array::from_fn(|l| {
            let matrix = &matrices[usize::from(l >= 4)];
            reconstruct(&blocks[m][l], qno[m], matrix)
        });
        (x, y, shape, field, pixels)
    }))
}

/// The 8 × 8 pixels of `block` (rows of 8), from its quantised coefficients: each times its quantisation step, and
/// its weight over [`WEIGHT_SCALE`] (§4.2.2, §4.3), through the inverse DCT of §4.2.1.
fn reconstruct(block: &Block, qno: usize, matrix: &[u16; 64]) -> [u8; 64] {
    if block.dc == DC_ERROR {
        // Not reproduced (the video error code, §4.6): left grey rather than taken for a dark block.
        return [128; 64];
    }
    let step = step(qno, block.class);
    let mut c = [0.0f32; 64];
    c[0] = block.dc as f32 * f32::from(matrix[0]) / WEIGHT_SCALE;
    for (i, &q) in block.coefficients.iter().enumerate().skip(1) {
        if q != 0 {
            c[i] = (q * step) as f32 * f32::from(matrix[i]) / WEIGHT_SCALE;
        }
    }
    let mut out = [0.0f32; 64];
    idct88(&c, &mut out, tables());
    let mut pixels = [0u8; 64];
    for (pixel, value) in pixels.iter_mut().zip(out) {
        *pixel = (value + 128.0).round().clamp(0.0, 255.0) as u8;
    }
    pixels
}

/// The planes being filled: Y `width` wide, CB and CR half that.
struct Planes {
    y: Vec<u8>,
    cb: Vec<u8>,
    cr: Vec<u8>,
    width: usize,
}

/// Puts DCT block `l` (0–3 Y, 4 and 5 CR, 6 and 7 CB) of the macro block at luma (`x`, `y`) on `planes`. A block of a
/// field DCT (Fig. 32) holds every other line: the upper block of a pair field 1's (the even lines), the lower field
/// 2's.
fn put(
    planes: &mut Planes,
    (x, y, shape, field): (usize, usize, Shape, bool),
    l: usize,
    pixels: &[u8; 64],
) {
    let width = planes.width;
    let (plane, plane_width, at_x, top) = match (shape, l) {
        (Shape::Square, 0..=3) => (&mut planes.y, width, x + 8 * (l % 2), l / 2),
        (Shape::Square, 4 | 5) => (&mut planes.cr, width / 2, x / 2, l - 4),
        (Shape::Square, 6 | 7) => (&mut planes.cb, width / 2, x / 2, l - 6),
        (Shape::Bottom, 0..=3) => (&mut planes.y, width, x + 8 * l, 0),
        (Shape::Bottom, 4 | 5) => (&mut planes.cr, width / 2, x / 2 + 8 * (l - 4), 0),
        (Shape::Bottom, 6 | 7) => (&mut planes.cb, width / 2, x / 2 + 8 * (l - 6), 0),
        _ => return,
    };
    for (r, row) in pixels.as_chunks::<8>().0.iter().enumerate() {
        let line = if field {
            y + 2 * r + top
        } else {
            y + 8 * top + r
        };
        let start = line * plane_width + at_x;
        if let Some(target) = plane.get_mut(start..start + 8) {
            target.copy_from_slice(row);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    /// The size of a structure's picture.
    fn size(structure: Structure) -> (usize, usize) {
        match structure {
            Structure::I60 => (1_280, 1_080),
            Structure::I50 => (1_440, 1_080),
            Structure::P720 => (960, 720),
        }
    }

    #[test]
    fn every_macro_block_of_every_segment_has_a_place_of_its_own() {
        for (structure, channels, sequences) in [
            (Structure::I60, 0..4, 10),
            (Structure::I50, 0..4, 12),
            (Structure::P720, 0..2, 12),
        ] {
            let (width, height) = size(structure);
            let mut covered = vec![0u8; width * height];
            let mut segments = 0;
            for h in channels {
                for sequence in 0..sequences {
                    for s in 0..27 {
                        let Some(macro_blocks) = segment(structure, h, sequence, s) else {
                            continue;
                        };
                        segments += 1;
                        for numbered in macro_blocks {
                            let (x, y, shape) = place(structure, h, numbered);
                            let (w, hh) = match shape {
                                Shape::Square => (16, 16),
                                Shape::Bottom => (32, 8),
                            };
                            for yy in y..y + hh {
                                for xx in x..x + w {
                                    covered[yy * width + xx] += 1;
                                }
                            }
                        }
                    }
                }
            }
            assert!(covered.iter().all(|&c| c == 1), "{structure:?}");
            // 1080/60i: 4 × 270; 1080/50i: 4 × 297 and the edge unit's 27; a 720-line picture: 2 × 270.
            let expected = match structure {
                Structure::I60 => 1_080,
                Structure::I50 => 1_215,
                Structure::P720 => 540,
            };
            assert_eq!(segments, expected, "{structure:?}");
        }
        // The second picture of a 720-line DIF frame (divided blocks 2 and 3) covers the picture the same way.
        let mut covered = vec![0u8; 960 * 720];
        for h in 2..4 {
            for sequence in 0..10 {
                for s in 0..27 {
                    for numbered in segment(Structure::P720, h, sequence, s).unwrap() {
                        let (x, y, _) = place(Structure::P720, h, numbered);
                        for yy in y..y + 16 {
                            for xx in x..x + 16 {
                                covered[yy * 960 + xx] += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(covered.iter().all(|&c| c == 1));
    }

    #[test]
    fn the_segments_follow_the_tables_of_the_standard() {
        // Table 22 (60 Hz): channel 0's first segment, CM 0,2,2,0 / 0,6,1,0 / 0,8,3,0 / 0,0,0,0 / 0,4,4,0; channel 1's
        // CM 1,6,2,0 / 1,0,1,0 / …; the last of channel 0's sequence 9, CM 0,3,4,26 in V134.
        assert_eq!(
            segment(Structure::I60, 0, 0, 0).unwrap(),
            [(2, 2, 0), (6, 1, 0), (8, 3, 0), (0, 0, 0), (4, 4, 0)]
        );
        assert_eq!(
            segment(Structure::I60, 1, 0, 0).unwrap()[..2],
            [(6, 2, 0), (0, 1, 0)]
        );
        assert_eq!(segment(Structure::I60, 3, 0, 0).unwrap()[0], (4, 2, 0));
        assert_eq!(segment(Structure::I60, 0, 9, 26).unwrap()[4], (3, 4, 26));
        // Table 23 (1080/50i): channel 3's first, CM 3,3,2,0 / 3,7,1,0 / 3,9,3,0 / 3,1,0,0 / 3,5,4,0; channel 0's
        // sequence 10 ends with CM 0,3,4,26; its sequence 11 is the edge unit, CM 0,11,0,k to 0,11,4,k.
        assert_eq!(
            segment(Structure::I50, 3, 0, 0).unwrap(),
            [(3, 2, 0), (7, 1, 0), (9, 3, 0), (1, 0, 0), (5, 4, 0)]
        );
        assert_eq!(segment(Structure::I50, 0, 10, 26).unwrap()[4], (3, 4, 26));
        assert_eq!(
            segment(Structure::I50, 0, 11, 5).unwrap(),
            [(11, 0, 5), (11, 1, 5), (11, 2, 5), (11, 3, 5), (11, 4, 5)]
        );
        assert_eq!(segment(Structure::I50, 1, 11, 0), None);
        // 720/50p codes no video in sequences 10 and 11 (Table 24).
        assert_eq!(segment(Structure::P720, 0, 10, 0), None);
    }

    #[test]
    fn the_rearranged_macro_blocks_of_1080_60i_come_back_to_their_places() {
        // Fig. 20: the top-left macro block (in A0) is the first of the right column; the first of A8 (row 64) is
        // row 32 of it; B16's 0 and 39 are the bottom row's first and last; the rest is moved down four rows.
        let at = |row: usize, column: usize| {
            // The super block and macro block of rearranged (row, column), as `place` numbers them.
            let h = 2 * (row % 2) + (column / 9) % 2;
            let i = (row / 2) / 3;
            let k = 9 * ((row / 2) % 3) + column % 9;
            let j = column / 18;
            place(Structure::I60, h, (i, j, k))
        };
        assert_eq!(at(0, 80), (0, 0, Shape::Square));
        assert_eq!(at(7, 89), (16 * 19, 16 * 3, Shape::Square));
        assert_eq!(at(32, 80), (0, 16 * 64, Shape::Square));
        assert_eq!(at(56, 80), (0, 1_072, Shape::Bottom));
        assert_eq!(at(59, 89), (32 * 39, 1_072, Shape::Bottom));
        assert_eq!(at(0, 0), (0, 64, Shape::Square));
        assert_eq!(at(59, 79), (16 * 79, 16 * 63, Shape::Square));
    }

    #[test]
    fn steps_follow_table_26() {
        assert_eq!(
            [step(1, 0), step(1, 1), step(1, 2), step(1, 3)],
            [1, 2, 4, 8]
        );
        assert_eq!([step(3, 0), step(3, 1), step(3, 2)], [3, 6, 12]);
        assert_eq!([step(9, 0), step(9, 1), step(9, 2)], [16, 32, 64]);
        assert_eq!([step(14, 0), step(14, 1), step(14, 2)], [28, 56, 112]);
        assert_eq!([step(15, 0), step(15, 1)], [52, 104]);
        // The quantizer matrices are symmetric, as printed, but for the one weight of the 720-line colour one.
        for (number, matrix) in MATRIX_1080.iter().chain(&MATRIX_720).enumerate() {
            for v in 0..8 {
                for h in 0..8 {
                    if number == 3 && [(4, 5), (5, 4)].contains(&(v, h)) {
                        assert_eq!((matrix[8 * 4 + 5], matrix[8 * 5 + 4]), (192, 172));
                    } else {
                        assert_eq!(matrix[8 * v + h], matrix[8 * h + v], "{number} {v} {h}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_dc_only_block_is_flat_at_half_its_dc() {
        let mut block = Block::new();
        block.dc = 40;
        block.done = true;
        let pixels = reconstruct(&block, 15, &MATRIX_1080[0]);
        assert!(pixels.iter().all(|&p| p == 148), "{pixels:?}");
        let pixels = reconstruct(&block, 15, &MATRIX_720[1]);
        assert!(pixels.iter().all(|&p| p == 148), "{pixels:?}");
    }
}
