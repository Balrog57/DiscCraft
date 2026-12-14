//! The 8 x 8 DCT and its inverse (13818-2 Annex A), in double precision.
//!
//! M6.920: every sum adds the same terms in the same order as the plain formula, so that the coefficients (and with
//! them every coded byte) are the same to the last bit; only the loops are turned round. The eight sums of a row are
//! made side by side, which the compiler does with vector instructions, and an inverse transform leaves out the terms
//! that are zero (most of a coded block's: adding them changes nothing).

use std::sync::OnceLock;

const INV_SQRT2: f64 = 1.0 / std::f64::consts::SQRT_2;

/// Orthonormal 8-point DCT-II: X_k = 1/2 · c_k · Σ x_n cos(...), c_0 = 1/√2; here each frequency's 1/2 · c_k.
const SCALE: [f64; 8] = [0.5 * INV_SQRT2, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5];

/// The cosines, both ways round.
struct Cosines {
    /// For each frequency, its value at each sample.
    by_frequency: [[f64; 8]; 8],
    /// For each sample, each frequency's value at it.
    by_sample: [[f64; 8]; 8],
}

static COSINES: OnceLock<Cosines> = OnceLock::new();

fn build_cosines() -> Cosines {
    let mut by_frequency = [[0.0f64; 8]; 8];
    let mut by_sample = [[0.0f64; 8]; 8];
    for (freq, row) in by_frequency.iter_mut().enumerate() {
        for ((sample, cell), turned) in row.iter_mut().enumerate().zip(&mut by_sample) {
            let angle = (2 * sample + 1) as f64 * freq as f64 * std::f64::consts::PI / 16.0;
            *cell = angle.cos();
            if let Some(slot) = turned.get_mut(freq) {
                *slot = *cell;
            }
        }
    }
    Cosines {
        by_frequency,
        by_sample,
    }
}

fn cosines() -> &'static Cosines {
    COSINES.get_or_init(build_cosines)
}

/// Adds `factor` times each of `terms` to the sum beside it.
#[inline(always)]
fn add(sums: &mut [f64; 8], factor: f64, terms: &[f64; 8]) {
    for (sum, term) in sums.iter_mut().zip(terms) {
        *sum += factor * *term;
    }
}

/// Forward orthonormal 8x8 type-II DCT. Input and output are row-major.
#[inline]
pub(crate) fn forward_dct8x8<T: Copy + Into<f64>>(samples: &[T; 64]) -> [f64; 64] {
    let cos = cosines();
    let mut temp = [0.0f64; 64];
    for (line, out) in samples
        .as_chunks::<8>()
        .0
        .iter()
        .zip(temp.as_chunks_mut::<8>().0)
    {
        let mut sums = [0.0f64; 8];
        for (&sample, terms) in line.iter().zip(&cos.by_sample) {
            add(&mut sums, sample.into(), terms);
        }
        for ((slot, sum), scale) in out.iter_mut().zip(sums).zip(SCALE) {
            *slot = sum * scale;
        }
    }

    let mut out = [0.0f64; 64];
    for ((line, terms), scale) in out
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(&cos.by_frequency)
        .zip(SCALE)
    {
        let mut sums = [0.0f64; 8];
        for (row, &c) in temp.as_chunks::<8>().0.iter().zip(terms) {
            add(&mut sums, c, row);
        }
        for (slot, sum) in line.iter_mut().zip(sums) {
            *slot = sum * scale;
        }
    }
    out
}

/// Separable orthonormal inverse 8x8 DCT, each sample rounded (halves away from zero) and kept from -256 to 255
/// (13818-2 7.5). Input and output are row-major.
#[inline]
pub(crate) fn idct8x8(coef: &[i32; 64]) -> [i32; 64] {
    let cos = cosines();
    // The lines with a coefficient that is not zero, each its row and its sums.
    let mut lines = [(0usize, [0.0f64; 8]); 8];
    let mut count = 0;
    for (row, (line, scale)) in coef.as_chunks::<8>().0.iter().zip(SCALE).enumerate() {
        if line.iter().fold(0, |all, value| all | value) == 0 {
            continue;
        }
        let mut sums = [0.0f64; 8];
        for ((&value, terms), across) in line.iter().zip(&cos.by_frequency).zip(SCALE) {
            if value != 0 {
                add(&mut sums, f64::from(value) * across, terms);
            }
        }
        // The vertical pass's factor, the same for the whole line.
        for sum in &mut sums {
            *sum *= scale;
        }
        if let Some(slot) = lines.get_mut(count) {
            *slot = (row, sums);
            count += 1;
        }
    }
    let lines = lines.get(..count).unwrap_or(&lines);

    let mut out = [0i32; 64];
    for (samples, terms) in out.as_chunks_mut::<8>().0.iter_mut().zip(&cos.by_sample) {
        let mut sums = [0.0f64; 8];
        for (row, line) in lines {
            if let Some(&c) = terms.get(*row) {
                add(&mut sums, c, line);
            }
        }
        for (slot, sum) in samples.iter_mut().zip(sums) {
            *slot = clamp_round(sum);
        }
    }
    out
}

/// `value` rounded to the nearest whole number, halves away from zero as [`f64::round`], and kept from -256 to 255.
/// M6.920: without a call into the C library for each sample (there is no such instruction in x86-64's baseline).
#[inline(always)]
fn clamp_round(value: f64) -> i32 {
    let value = value.clamp(-256.0, 255.0);
    // Exact: the value is small, and the whole part of it is.
    let whole = value as i32;
    let rest = value - f64::from(whole);
    whole + i32::from(rest >= 0.5) - i32::from(rest <= -0.5)
}

#[cfg(test)]
mod tests {
    use super::{INV_SQRT2, clamp_round, cosines, forward_dct8x8, idct8x8};

    #[test]
    fn flat_block_has_only_dc() {
        let samples = [123u8; 64];
        let coeffs = forward_dct8x8(&samples);
        let dc = coeffs.first().copied().unwrap_or(0.0);
        assert!((dc - 8.0 * 123.0).abs() < 1e-6);
        for &coeff in coeffs.iter().skip(1) {
            assert!(coeff.abs() < 1e-6);
        }
    }

    /// A row of numbers that look random, the same each time.
    fn numbers(seed: u32) -> impl FnMut() -> u32 {
        let mut state = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
        move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state >> 12
        }
    }

    /// The forward transform by its formula, one sum after another.
    fn plain_forward(samples: &[f64; 64]) -> [f64; 64] {
        let cos = &cosines().by_frequency;
        let scale = |freq: usize| if freq == 0 { 0.5 * INV_SQRT2 } else { 0.5 };
        let mut temp = [0.0f64; 64];
        for row in 0..8 {
            for freq in 0..8 {
                let sum = (0..8).fold(0.0, |acc, x| acc + samples[row * 8 + x] * cos[freq][x]);
                temp[row * 8 + freq] = sum * scale(freq);
            }
        }
        let mut out = [0.0f64; 64];
        for col in 0..8 {
            for freq in 0..8 {
                let sum = (0..8).fold(0.0, |acc, y| acc + temp[y * 8 + col] * cos[freq][y]);
                out[freq * 8 + col] = sum * scale(freq);
            }
        }
        out
    }

    /// The inverse transform by its formula, every term added.
    fn plain_inverse(coef: &[i32; 64]) -> [i32; 64] {
        let cos = &cosines().by_frequency;
        let term = |freq: usize, sample: usize, value: f64| {
            let scale = if freq == 0 { 0.5 * INV_SQRT2 } else { 0.5 };
            value * scale * cos[freq][sample]
        };
        let mut temp = [0.0f64; 64];
        for row in 0..8 {
            for x in 0..8 {
                temp[row * 8 + x] =
                    (0..8).fold(0.0, |acc, u| acc + term(u, x, f64::from(coef[row * 8 + u])));
            }
        }
        let mut out = [0i32; 64];
        for y in 0..8 {
            for x in 0..8 {
                let sum = (0..8).fold(0.0, |acc, v| acc + term(v, y, temp[v * 8 + x]));
                out[y * 8 + x] = sum.round().clamp(-256.0, 255.0) as i32;
            }
        }
        out
    }

    /// M6.920: the transforms give what their formulas give to the last bit, for samples, for residuals and for blocks
    /// with few and with many coefficients.
    #[test]
    fn the_quick_transforms_are_the_plain_ones_to_the_last_bit() {
        for seed in 0..400 {
            let mut next = numbers(seed);
            let range = [4, 60, 256][seed as usize % 3];
            let samples: [u8; 64] = std::array::from_fn(|_| (next() % range) as u8);
            let residual: [i16; 64] =
                std::array::from_fn(|_| (next() % (2 * range)) as i16 - range as i16);
            let quick = forward_dct8x8(&samples).map(f64::to_bits);
            let plain = plain_forward(&samples.map(f64::from)).map(f64::to_bits);
            assert_eq!(quick, plain, "samples {seed}");
            let quick = forward_dct8x8(&residual).map(f64::to_bits);
            let plain = plain_forward(&residual.map(f64::from)).map(f64::to_bits);
            assert_eq!(quick, plain, "residual {seed}");

            let coded = [1, 2, 5, 20, 64][seed as usize % 5];
            let mut coef = [0i32; 64];
            for _ in 0..coded {
                let at = next() as usize % 64;
                coef[at] = (next() % 4096) as i32 / [1, 8, 64][seed as usize % 3] - 2048 / 64;
            }
            coef[63] ^= (seed % 2) as i32;
            assert_eq!(idct8x8(&coef), plain_inverse(&coef), "coefficients {seed}");
        }
        assert_eq!(idct8x8(&[0; 64]), [0; 64]);
    }

    /// M6.920: the rounding is [`f64::round`]'s at halves and right beside them, within the range.
    #[test]
    fn samples_round_halves_away_from_zero() {
        for whole in -300..=300 {
            for part in [0.0, 0.25, 0.5, 0.75] {
                let value = f64::from(whole) + part;
                for value in [value, value.next_down(), value.next_up()] {
                    let plain = value.round().clamp(-256.0, 255.0) as i32;
                    assert_eq!(clamp_round(value), plain, "{value:?}");
                }
            }
        }
    }
}
