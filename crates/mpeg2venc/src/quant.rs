//! MPEG-2 quantisation, dequantisation, and inverse DCT helpers.
#![allow(dead_code)]

use crate::dct::idct8x8;

/// Default MPEG-2 intra quantiser matrix in row-major order.
pub(crate) const DEFAULT_INTRA_MATRIX: [u8; 64] = [
    8, 16, 19, 22, 26, 27, 29, 34, 16, 16, 22, 24, 27, 29, 34, 37, 19, 22, 26, 27, 29, 34, 34, 38,
    22, 22, 26, 27, 29, 34, 37, 40, 22, 26, 27, 29, 32, 35, 40, 48, 26, 27, 29, 32, 35, 40, 48, 58,
    26, 27, 29, 34, 38, 46, 56, 69, 27, 29, 35, 38, 46, 56, 69, 83,
];

/// The non-intra quantiser matrix in row-major order (M6.739): 16 + row + column, from 16 for the lowest frequency to
/// 30 for the highest, instead of 13818-2's default of a flat 16 (6.3.11). Finer steps where the eye sees the error
/// of a predicted block's residual and coarser ones in its fine detail: VMAF rose 0.9 on average (42 encodes of
/// natural footage for DVD and Blu-ray) at the same bit rate. Sent in every sequence header
/// ([`non_intra_matrix_zigzag`]).
pub(crate) const NON_INTRA_MATRIX: [u8; 64] = non_intra_matrix();

const fn non_intra_matrix() -> [u8; 64] {
    let mut matrix = [0u8; 64];
    let mut pos = 0;
    while pos < 64 {
        matrix[pos] = 16 + (pos / 8) as u8 + (pos % 8) as u8;
        pos += 1;
    }
    matrix
}

/// [`NON_INTRA_MATRIX`] in the order a sequence header carries it: the zig-zag scan (13818-2 6.3.11), whatever
/// scan the pictures use.
pub(crate) fn non_intra_matrix_zigzag() -> [u8; 64] {
    NON_INTRA_WEIGHTS
}

/// Zig-zag scan table: scan index to row-major coefficient position.
pub(crate) const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// [`DEFAULT_INTRA_MATRIX`] and [`NON_INTRA_MATRIX`] in the order the levels are in, the zig-zag scan's.
pub(crate) const INTRA_WEIGHTS: [u8; 64] = scanned(&DEFAULT_INTRA_MATRIX);
pub(crate) const NON_INTRA_WEIGHTS: [u8; 64] = scanned(&NON_INTRA_MATRIX);

const fn scanned(matrix: &[u8; 64]) -> [u8; 64] {
    let mut weights = [0u8; 64];
    let mut scan = 0;
    while scan < 64 {
        weights[scan] = matrix[ZIGZAG[scan] as usize];
        scan += 1;
    }
    weights
}

/// The coarsest quantiser scale there is (13818-2 table 7-6, quantiser_scale_code 31 with q_scale_type 1). M6.950: a
/// scale past it is coded with this one's steps ([`step`]), its levels chosen with its own price of a bit
/// ([`crate::trellis::lambda`]): what matters least is left out until about as few bits are left as steps that coarse
/// would take.
pub(crate) const COARSEST_SCALE: u16 = 112;

/// M6.950: the quantiser scale a picture of scale `qs` is written and read with.
#[inline(always)]
pub(crate) fn step(qs: u16) -> u16 {
    qs.min(COARSEST_SCALE)
}

/// M6.761: the coarsest quantiser scale whose pictures code the intra DC with 10 bits ([`dc_shift`]).
const DC_TEN_BITS_SCALE: u16 = 2;
/// M6.761: the coarsest quantiser scale whose pictures code the intra DC with 9 bits ([`dc_shift`]).
const DC_NINE_BITS_SCALE: u16 = 4;

/// M6.761: a picture's intra_dc_precision (13818-2 6.3.10: its bits beyond 8) at quantiser scale `qs`. At 8 bits an
/// intra block's mean is coded in steps of a whole sample level, coarser than a fine scale codes the first AC
/// coefficients: smooth, finely coded pictures (a mist, a dark gradient) gained up to 0.1 VMAF (0.3 dB PSNR) with 10
/// bits up to scale 2 and 9 bits up to 4, while 9 bits at the scales after that cost more bits than they gave back
/// in detail (VMAF -0.02; at every scale -0.04 with 9 bits, -0.13 with 10). 10 bits at most, as Main profile allows
/// (MP@ML on a DVD, MP@HL on a Blu-ray).
pub(crate) fn dc_shift(qs: u16) -> u32 {
    if qs == 0 {
        0
    } else if qs <= DC_TEN_BITS_SCALE {
        2
    } else if qs <= DC_NINE_BITS_SCALE {
        1
    } else {
        0
    }
}

/// Quantise intra coefficients. Output levels are in zig-zag scan order; the DC in steps of [`dc_shift`] (M6.761).
pub(crate) fn quantise_intra(coef: &[f64; 64], qs: u16) -> [i16; 64] {
    let mut levels = [0i16; 64];

    if let Some(slot) = levels.get_mut(0) {
        *slot = intra_dc(coef, qs);
    }

    if qs == 0 {
        return levels;
    }

    for scan in 1usize..64 {
        if let Some(level) = quantise_intra_ac(coef, qs, scan)
            && let Some(slot) = levels.get_mut(scan)
        {
            *slot = level;
        }
    }

    levels
}

/// The level of an intra block's DC coefficient, in steps of [`dc_shift`] (M6.761).
pub(crate) fn intra_dc(coef: &[f64; 64], qs: u16) -> i16 {
    let dc = coef.first().copied().unwrap_or(0.0);
    let shift = dc_shift(qs);
    clamp_round_i16(dc / f64::from(8u32 >> shift), 0, (256 << shift) - 1)
}

/// Quantise non-intra coefficients. Output levels are in zig-zag scan order.
pub(crate) fn quantise_non_intra(coef: &[f64; 64], qs: u16) -> [i16; 64] {
    let mut levels = [0i16; 64];

    if qs == 0 {
        return levels;
    }

    for scan in 0usize..64 {
        if let Some(level) = quantise_non_intra_level(coef, qs, scan)
            && let Some(slot) = levels.get_mut(scan)
        {
            *slot = level;
        }
    }

    levels
}

/// Dequantise intra levels from zig-zag scan order to row-major frequency coefficients; the DC in steps of
/// [`dc_shift`] (M6.761).
pub(crate) fn dequantise_intra(levels: &[i16; 64], qs: u16) -> [i32; 64] {
    let mut f = [0i32; 64];
    for ((&level, &pos), &weight) in levels.iter().zip(&ZIGZAG).zip(&INTRA_WEIGHTS).skip(1) {
        // Most levels are zero, and so is what they stand for.
        if level != 0
            && let Some(slot) = f.get_mut(usize::from(pos))
        {
            let numerator = 2 * i64::from(level) * i64::from(weight) * i64::from(step(qs));
            *slot = saturate_i32(numerator / 32);
        }
    }
    let dc = levels.first().copied().unwrap_or(0);
    if let Some(slot) = f.get_mut(0) {
        *slot = saturate_i32(i64::from(dc) * i64::from(8u32 >> dc_shift(qs)));
    }
    apply_mismatch_control(&mut f);
    f
}

/// Dequantise non-intra levels from zig-zag scan order to row-major frequency coefficients.
pub(crate) fn dequantise_non_intra(levels: &[i16; 64], qs: u16) -> [i32; 64] {
    let mut f = [0i32; 64];
    for ((&level, &pos), &weight) in levels.iter().zip(&ZIGZAG).zip(&NON_INTRA_WEIGHTS) {
        if level != 0
            && let Some(slot) = f.get_mut(usize::from(pos))
        {
            let sign = i64::from(level.signum());
            let numerator = (2 * i64::from(level) + sign) * i64::from(weight) * i64::from(step(qs));
            *slot = saturate_i32(numerator / 32);
        }
    }
    apply_mismatch_control(&mut f);
    f
}

/// Reconstruct an intra block from zig-zag levels.
pub(crate) fn reconstruct_intra(levels: &[i16; 64], qs: u16) -> [u8; 64] {
    let f = dequantise_intra(levels, qs);
    let samples = idct8x8(&f);
    let mut out = [0u8; 64];

    for (i, &value) in samples.iter().enumerate() {
        let clamped = value.clamp(0, 255);

        if let Some(slot) = out.get_mut(i) {
            *slot = u8::try_from(clamped).unwrap_or(0);
        }
    }

    out
}

/// Reconstruct a residual block from zig-zag levels.
pub(crate) fn reconstruct_residual(levels: &[i16; 64], qs: u16) -> [i32; 64] {
    let f = dequantise_non_intra(levels, qs);
    idct8x8(&f)
}

fn quantise_intra_ac(coef: &[f64; 64], qs: u16, scan: usize) -> Option<i16> {
    let pos = usize::from(ZIGZAG.get(scan).copied()?);
    let coeff = coef.get(pos).copied()?;
    let weight = f64::from(DEFAULT_INTRA_MATRIX.get(pos).copied().unwrap_or(1));
    let denominator = weight * f64::from(step(qs));

    if denominator == 0.0 {
        return Some(0);
    }

    Some(clamp_round_i16(16.0 * coeff / denominator, -2047, 2047))
}

fn quantise_non_intra_level(coef: &[f64; 64], qs: u16, scan: usize) -> Option<i16> {
    let pos = usize::from(ZIGZAG.get(scan).copied()?);
    let coeff = coef.get(pos).copied()?;
    let weight = f64::from(NON_INTRA_MATRIX.get(pos).copied().unwrap_or(1));
    let denominator = weight * f64::from(step(qs));

    if denominator == 0.0 {
        return Some(0);
    }

    Some(clamp_trunc_i16(16.0 * coeff / denominator, -2047, 2047))
}

fn apply_mismatch_control(f: &mut [i32; 64]) {
    // The sum is odd when the number of odd coefficients is.
    if f.iter().fold(0, |all, value| all ^ value) & 1 != 0 {
        return;
    }

    if let Some(last) = f.get_mut(63) {
        *last = if *last % 2 != 0 { *last - 1 } else { *last + 1 };
    }
}

fn saturate_i32(value: i64) -> i32 {
    if value <= -2048 {
        -2048
    } else if value >= 2047 {
        2047
    } else {
        value as i32
    }
}

fn clamp_round_i16(value: f64, min: i32, max: i32) -> i16 {
    if !value.is_finite() {
        return 0;
    }

    let rounded = value.round();

    if rounded <= f64::from(min) {
        to_i16(min)
    } else if rounded >= f64::from(max) {
        to_i16(max)
    } else {
        to_i16(rounded as i32)
    }
}

fn clamp_trunc_i16(value: f64, min: i32, max: i32) -> i16 {
    if !value.is_finite() {
        return 0;
    }

    let truncated = value.trunc();

    if truncated <= f64::from(min) {
        to_i16(min)
    } else if truncated >= f64::from(max) {
        to_i16(max)
    } else {
        to_i16(truncated as i32)
    }
}

fn to_i16(value: i32) -> i16 {
    i16::try_from(value).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::{
        dc_shift, dequantise_intra, dequantise_non_intra, quantise_intra, quantise_non_intra,
        reconstruct_intra, reconstruct_residual,
    };
    use crate::dct::{forward_dct8x8, idct8x8};

    #[test]
    fn intra_mismatch_toggles_even_sum() {
        let levels = [0i16; 64];
        let f = dequantise_intra(&levels, 2);

        assert_eq!(f.get(63).copied(), Some(1));

        let sum = f.iter().fold(0i64, |acc, &value| acc + i64::from(value));
        assert_eq!(sum % 2, 1);
    }

    #[test]
    fn non_intra_mismatch_toggles_even_sum() {
        let levels = [0i16; 64];
        let f = dequantise_non_intra(&levels, 2);

        assert_eq!(f.get(63).copied(), Some(1));

        let sum = f.iter().fold(0i64, |acc, &value| acc + i64::from(value));
        assert_eq!(sum % 2, 1);
    }

    #[test]
    fn non_intra_odd_sum_does_not_toggle() {
        let mut levels = [0i16; 64];
        if let Some(slot) = levels.get_mut(1) {
            *slot = 1;
        }

        let f = dequantise_non_intra(&levels, 2);

        assert_eq!(f.get(1).copied(), Some(3));
        assert_eq!(f.get(63).copied(), Some(0));
    }

    #[test]
    fn idct_dc_only_is_flat() {
        let mut coef = [0i32; 64];
        if let Some(slot) = coef.get_mut(0) {
            *slot = 40;
        }

        let out = idct8x8(&coef);
        assert!(out.iter().all(|&value| value == 5));
    }

    #[test]
    fn intra_round_trip_constant() {
        let samples = [128u8; 64];
        let coeffs = forward_dct8x8(&samples);
        let levels = quantise_intra(&coeffs, 2);
        let recon = reconstruct_intra(&levels, 2);

        for (i, (&orig, &rec)) in samples.iter().zip(recon.iter()).enumerate() {
            let diff = i32::from(orig) - i32::from(rec);
            assert!(diff.abs() <= 3, "index {i} diff {diff}");
        }
    }

    #[test]
    fn non_intra_residual_round_trip() {
        let residual = [40i32; 64];
        let mut sample = [0u8; 64];

        for (i, &r) in residual.iter().enumerate() {
            let value = 128 + r;
            if let Some(slot) = sample.get_mut(i) {
                *slot = u8::try_from(value).unwrap_or(128);
            }
        }

        let sample_coeffs = forward_dct8x8(&sample);
        let base_coeffs = forward_dct8x8(&[128u8; 64]);
        let mut coeffs = [0.0f64; 64];

        for (i, (s, b)) in sample_coeffs.iter().zip(base_coeffs.iter()).enumerate() {
            if let Some(slot) = coeffs.get_mut(i) {
                *slot = *s - *b;
            }
        }

        let levels = quantise_non_intra(&coeffs, 2);
        let recon = reconstruct_residual(&levels, 2);

        for (i, (&orig, &rec)) in residual.iter().zip(recon.iter()).enumerate() {
            let diff = orig - rec;
            assert!(diff.abs() <= 4, "index {i} diff {diff}");
        }
    }

    /// M6.761: the intra DC in steps of 2 (10 bits) up to scale 2, 4 (9 bits) up to 4, else 8, within the range of
    /// its bits; dequantised by the same step.
    #[test]
    fn the_intra_dc_is_finer_at_fine_scales() {
        assert_eq!(
            [0, 1, 2, 3, 4, 5, 8, 112].map(dc_shift),
            [0, 2, 2, 1, 1, 0, 0, 0]
        );
        let dc = |value: f64, qs: u16| {
            let mut coef = [0.0; 64];
            coef[0] = value;
            let level = quantise_intra(&coef, qs)[0];
            (level, dequantise_intra(&quantise_intra(&coef, qs), qs)[0])
        };
        assert_eq!(dc(1001.0, 1), (501, 1002));
        assert_eq!(dc(1001.0, 3), (250, 1000));
        assert_eq!(dc(1001.0, 5), (125, 1000));
        assert_eq!(dc(2100.0, 1), (1023, 2046));
        assert_eq!(dc(2100.0, 5), (255, 2040));
        assert_eq!(dc(-5.0, 1), (0, 0));
    }
}
