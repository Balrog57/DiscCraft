//! Rate-distortion quantisation of a block's coefficients (trellis quantisation): the levels that cost the least
//! distortion plus `lambda` times their bits, choosing for each coefficient between its nearest level, the one below
//! and zero, across the whole block (a level's bits depend on the zeros before it, 13818-2 Tables B.14 and B.15).
//!
//! The distortion is measured on the coefficients, which is the picture's squared error since the DCT is
//! orthonormal (13818-2 Annex A). `lambda` follows the quantiser scale squared (the step of a non-intra level and of
//! an intra level of weight 16), the usual high-rate slope of distortion against bits for a uniform quantiser. M6.950:
//! past the coarsest scale the levels stay that one's and `lambda` goes on growing, so that fewer and fewer are coded.

use std::sync::OnceLock;

use crate::quant::{INTRA_WEIGHTS, NON_INTRA_WEIGHTS, ZIGZAG, step};
use crate::vlc::{self, DctTable};

/// `lambda` is this times the quantiser scale squared (distortion per bit). Measured on natural pictures (M6.646): a
/// DVD at 4 Mbit/s gained 0.08 dB at 0.06, 0.42 to 0.47 dB from 0.18 to 0.22, 0.35 dB at 0.3 and lost at 0.75.
/// M6.660: by VMAF as well (with open GOPs, the B pictures' joint vectors and the plan followed), 0.15: 0.2 kept the
/// most PSNR (0.1 to 0.15 dB more on DVDs) but VMAF 0.05 to 0.35 lower, 0.1 VMAF higher still on HD -> DVD and lower
/// on 720p, and 0.07 lower everywhere.
const LAMBDA_PER_SCALE_SQUARED: f64 = 0.15;

/// The largest level a block may carry (12-bit escape, 13818-2 7.4.2).
const MAX_LEVEL: i32 = 2047;

/// An escape: its code, the run and the 12-bit level (13818-2 Table B.16).
const ESCAPE_BITS: u8 = 24;

/// Bits of the run/level codes (sign included) of a table for runs 0 to 63 and levels 1 to 40; an escape's where the
/// table has no code, and for every level past those (the last place).
type CodeBits = [[u8; LEVELS]; 64];
const LEVELS: usize = 42;

struct Tables {
    zero: CodeBits,
    one: CodeBits,
}

static TABLES: OnceLock<Tables> = OnceLock::new();

fn tables() -> &'static Tables {
    TABLES.get_or_init(|| Tables {
        zero: code_bits(DctTable::Zero),
        one: code_bits(DctTable::One),
    })
}

fn code_bits(table: DctTable) -> CodeBits {
    let mut bits = [[ESCAPE_BITS; LEVELS]; 64];
    for (run, row) in bits.iter_mut().enumerate() {
        for (level, slot) in row.iter_mut().enumerate().skip(1) {
            let code = u8::try_from(run)
                .ok()
                .and_then(|run| vlc::run_level_code(table, run, u32::try_from(level).ok()?));
            if let Some((_, len)) = code {
                *slot = len.saturating_add(1);
            }
        }
    }
    bits
}

/// The [`CodeBits`] of `table`.
fn bits_of(table: DctTable) -> &'static CodeBits {
    match table {
        DctTable::Zero => &tables().zero,
        DctTable::One => &tables().one,
    }
}

/// The bits of `run` zeros and then a level of `magnitude` by `codes`.
#[inline(always)]
fn code_length(codes: &CodeBits, run: usize, magnitude: i32) -> u8 {
    let level = usize::try_from(magnitude).map_or(LEVELS - 1, |level| level.min(LEVELS - 1));
    codes
        .get(run)
        .and_then(|row| row.get(level))
        .copied()
        .unwrap_or(ESCAPE_BITS)
}

/// The bits of `run` zeros and then a level of `magnitude` in `table`; `first` is the first coefficient of a
/// non-intra block, where table zero codes run 0 level 1 as `1s`.
fn coefficient_bits(table: DctTable, run: usize, magnitude: i32, first: bool) -> u8 {
    if first && table == DctTable::Zero && run == 0 && magnitude == 1 {
        return FEWEST_BITS;
    }
    code_length(bits_of(table), run, magnitude)
}

/// The bits of the shortest code of all, table zero's `1s`.
const FEWEST_BITS: u8 = 2;

fn end_of_block_bits(table: DctTable) -> u8 {
    match table {
        DctTable::Zero => 2,
        DctTable::One => 4,
    }
}

/// What the decoder makes of `level` (> 0) at weight `weight` and scale `qs` (13818-2 7.4.2.3, before the
/// saturation and mismatch control).
fn reconstruction(intra: bool, level: i32, weight: i64, qs: i64) -> f64 {
    let level = i64::from(level);
    let numerator = if intra {
        2 * level * weight * qs
    } else {
        (2 * level + 1) * weight * qs
    };
    (numerator / 32).min(i64::from(MAX_LEVEL)) as f64
}

/// One coefficient that may be coded: its scan position and the levels worth trying, the nearest first, with their
/// distortion.
#[derive(Clone, Copy, Default)]
struct Choice {
    scan: u8,
    negative: bool,
    /// How many of the two levels are worth trying.
    count: u8,
    levels: [i16; 2],
    distortions: [f64; 2],
}

/// The shares of its step below which a coefficient's nearest level is certainly zero (it is zero below a half of an
/// intra level's step and three quarters of a non-intra one's: [`choice`]); a little less than those, so that no
/// rounding matters.
const INTRA_LEAST: f64 = 0.49;
const NON_INTRA_LEAST: f64 = 0.74;

/// The candidate levels of a coefficient of `value` at scan position `scan`, its weight `weight`, or none when zero is
/// the nearest.
#[inline(always)]
fn choice(value: f64, scan: u8, weight: u8, intra: bool, qs: u16) -> Option<Choice> {
    if !value.is_finite() {
        return None;
    }
    let (weight, qs) = (i64::from(weight), i64::from(qs));
    let magnitude = value.abs();
    let step = (weight * qs) as f64 / 16.0;
    if step <= 0.0 {
        return None;
    }
    // The level whose reconstruction is nearest: an intra level reconstructs at level steps, a non-intra one at a
    // half step more (so 1 is nearer than 0 from three quarters of a step).
    let ratio = magnitude / step;
    // `as` drops the part after the point (and saturates): the ratio is not below zero.
    let whole = ratio as i32;
    let nearest = if intra {
        // Halves away from zero, as `f64::round`.
        whole.saturating_add(i32::from(ratio - f64::from(whole) >= 0.5))
    } else if ratio < 1.0 {
        i32::from(ratio >= 0.75)
    } else {
        whole
    };
    let nearest = nearest.min(MAX_LEVEL);
    let zero = magnitude * magnitude;
    let mut found = Choice {
        scan,
        negative: value < 0.0,
        ..Choice::default()
    };
    for level in [nearest, nearest - 1] {
        if level < 1 {
            continue;
        }
        let error = magnitude - reconstruction(intra, level, weight, qs);
        let distortion = error * error;
        // A level that is no closer than zero costs more bits for nothing.
        let at = usize::from(found.count);
        if distortion < zero
            && let (Some(slot), Some(error)) =
                (found.levels.get_mut(at), found.distortions.get_mut(at))
        {
            // At most `MAX_LEVEL`.
            *slot = level as i16;
            *error = distortion;
            found.count += 1;
        }
    }
    (found.count > 0).then_some(found)
}

/// The best path ending with a coded coefficient at a [`Choice`], beside its cost: the level and the previous choice
/// taken ([`FIRST`]: none).
#[derive(Clone, Copy)]
struct Node {
    level: i16,
    previous: u8,
}

/// No choice before: the first coded coefficient of its block.
const FIRST: u8 = u8::MAX;

/// Quantises an intra block's AC coefficients (scan positions 1 to 63, table one: `intra_vlc_format` 1) at scale
/// `qs`; the DC level is the coefficient over 8, as [`crate::quant::quantise_intra`] makes it. Levels in zig-zag
/// order.
pub(crate) fn quantise_intra(coef: &[f64; 64], qs: u16) -> [i16; 64] {
    let mut levels = [0i16; 64];
    if let Some(slot) = levels.get_mut(0) {
        *slot = crate::quant::intra_dc(coef, qs);
    }
    if qs > 0 {
        rd_levels(coef, qs, true, &mut levels);
    }
    levels
}

/// Quantises a non-intra block (table zero) at scale `qs`. Levels in zig-zag order.
pub(crate) fn quantise_non_intra(coef: &[f64; 64], qs: u16) -> [i16; 64] {
    let mut levels = [0i16; 64];
    if qs > 0 {
        rd_levels(coef, qs, false, &mut levels);
    }
    levels
}

/// Writes the rate-distortion levels of the AC (intra) or all (non-intra) coefficients into `levels`, zeros until now.
fn rd_levels(coef: &[f64; 64], qs: u16, intra: bool, levels: &mut [i16; 64]) {
    let from = usize::from(intra);
    let (weights, least) = if intra {
        (&INTRA_WEIGHTS, INTRA_LEAST)
    } else {
        (&NON_INTRA_WEIGHTS, NON_INTRA_LEAST)
    };
    let least = least * f64::from(step(qs)) / 16.0;

    // The coefficients that are not far nearer to zero than to a level, as most are: their scan positions and values,
    // noted without a branch (which way it went could not be foretold).
    let mut near = [(0u8, 0.0f64); 64];
    let mut count = 0usize;
    for (scan, (&pos, &weight)) in (0u8..).zip(ZIGZAG.iter().zip(weights)).skip(from) {
        let value = coef.get(usize::from(pos)).copied().unwrap_or(0.0);
        if let Some(slot) = near.get_mut(count) {
            *slot = (scan, value);
        }
        // Written so that what is not a number stays out.
        count += usize::from(value.abs() >= least * f64::from(weight));
    }
    let near = near.get(..count).unwrap_or(&[]);

    let mut choices = [Choice::default(); 64];
    // zeros[k]: the distortion of choices 0..k all left at zero.
    let mut zeros = [0.0f64; 65];
    let mut sum = 0.0f64;
    let mut count = 0usize;
    for &(scan, value) in near {
        let weight = weights.get(usize::from(scan)).copied().unwrap_or(1);
        if let Some(found) = choice(value, scan, weight, intra, step(qs))
            && let (Some(slot), Some(zero)) = (choices.get_mut(count), zeros.get_mut(count + 1))
        {
            *slot = found;
            let magnitude = value.abs();
            sum += magnitude * magnitude;
            *zero = sum;
            count += 1;
        }
    }
    if count == 0 {
        return;
    }
    let choices = choices.get(..count).unwrap_or(&[]);

    let table = if intra { DctTable::One } else { DctTable::Zero };
    let codes = bits_of(table);
    let lambda = lambda(qs);

    let mut costs = [f64::INFINITY; 64];
    let mut nodes = [Node {
        level: 0,
        previous: FIRST,
    }; 64];
    // gains[k]: the least of the costs of choices 0..=k less the distortion of what is left at zero up to them.
    let mut gains = [f64::INFINITY; 64];
    let mut gain = f64::INFINITY;
    for (k, found) in choices.iter().enumerate() {
        let (cost, node) = best_node(
            (choices, &costs, &zeros, &gains),
            (k, found),
            (codes, from, lambda),
        );
        gain = gain.min(cost - zeros.get(k + 1).copied().unwrap_or(0.0));
        if let (Some(slot), Some(of_node), Some(of_gain)) =
            (costs.get_mut(k), nodes.get_mut(k), gains.get_mut(k))
        {
            *slot = cost;
            *of_node = node;
            *of_gain = gain;
        }
    }

    // The end: after the last coded choice (or none), the rest left at zero and an end of block (a non-intra block
    // with nothing coded has none: its coded_block_pattern leaves it out).
    let eob = lambda * f64::from(end_of_block_bits(table));
    let mut best_cost = sum + if intra { eob } else { 0.0 };
    let mut last = usize::from(FIRST);
    for (k, (cost, zeros)) in costs
        .iter()
        .zip(zeros.iter().skip(1))
        .enumerate()
        .take(count)
    {
        let cost = cost + (sum - zeros) + eob;
        if cost < best_cost {
            best_cost = cost;
            last = k;
        }
    }

    while let (Some(node), Some(found)) = (nodes.get(last), choices.get(last)) {
        if let Some(slot) = levels.get_mut(usize::from(found.scan)) {
            *slot = if found.negative {
                -node.level
            } else {
                node.level
            };
        }
        last = usize::from(node.previous);
    }
}

/// What may be lost to rounding between two ways of adding up the same costs, as a share of them: far more than it is
/// (a few sums of numbers with 53 bits).
const ROUNDING: f64 = 1e-9;

/// The cheapest way to reach choice `k` coded, and its cost: each of its levels after the best previous coded choice
/// (or none); of ways that cost the same, the one after the earliest choice, and there the larger level. M6.920: from
/// the nearest choice back, which is nearly always the best, so that the ones before it are left out by their cost
/// alone (no code is shorter than [`FEWEST_BITS`], and adding to a cost never lowers it), and all before them once
/// `gains` says that none can be cheaper.
#[inline(always)]
fn best_node(
    (choices, costs, zeros, gains): (&[Choice], &[f64; 64], &[f64; 65], &[f64; 64]),
    (k, found): (usize, &Choice),
    (codes, from, lambda): (&CodeBits, usize, f64),
) -> (f64, Node) {
    let mut best = f64::INFINITY;
    let mut node = Node {
        level: 0,
        previous: FIRST,
    };
    let before = zeros.get(k).copied().unwrap_or(0.0);
    let count = usize::from(found.count).min(2);
    let (levels, distortions) = (
        found.levels.get(..count).unwrap_or(&[]),
        found.distortions.get(..count).unwrap_or(&[]),
    );
    // The least the choice itself adds to any path.
    let nearest = distortions
        .iter()
        .fold(f64::INFINITY, |least, distortion| least.min(*distortion));
    let fewest = lambda * f64::from(FEWEST_BITS);
    for (j, (((cost, prior), after), gain)) in costs
        .iter()
        .zip(choices)
        .zip(zeros.iter().skip(1))
        .zip(gains)
        .take(k)
        .enumerate()
        .rev()
    {
        let path = cost + (before - after);
        if path + nearest + fewest > best {
            // None of the choices up to this one: what they cost at least, with room for rounding.
            if (before + gain + nearest) - ROUNDING * (before + best) > best {
                break;
            }
            continue;
        }
        let run = usize::from(found.scan).saturating_sub(usize::from(prior.scan) + 1);
        for (&level, distortion) in levels.iter().zip(distortions).rev() {
            let bits = code_length(codes, run, i32::from(level));
            let cost = path + distortion + lambda * f64::from(bits);
            if cost <= best {
                best = cost;
                node = Node {
                    level,
                    // Below 64.
                    previous: j as u8,
                };
            }
        }
    }
    // As the first coded coefficient, everything before it left at zero.
    if before + nearest + fewest > best {
        return (best, node);
    }
    let run = usize::from(found.scan).saturating_sub(from);
    for (&level, distortion) in levels.iter().zip(distortions).rev() {
        let bits = if from == 0 && run == 0 && level == 1 {
            FEWEST_BITS
        } else {
            code_length(codes, run, i32::from(level))
        };
        let cost = before + distortion + lambda * f64::from(bits);
        if cost <= best {
            best = cost;
            node = Node {
                level,
                previous: FIRST,
            };
        }
    }
    (best, node)
}

/// M6.663: the trellis's `lambda` at scale `qs` (distortion per bit).
pub(crate) fn lambda(qs: u16) -> f64 {
    LAMBDA_PER_SCALE_SQUARED * f64::from(qs) * f64::from(qs)
}

/// M6.663: what quantising a block's coefficients `coef` as `levels` (zig-zag order, at scale `qs`) costs by the
/// measure [`quantise_intra`] and [`quantise_non_intra`] minimise: the squared error of every coefficient (the
/// picture's, the DCT being orthonormal) plus `lambda` times the bits of its run/level codes and end of block. An
/// intra block's DC (coded apart, the same way whatever the block) is left out; a non-intra block with nothing coded
/// costs no bits (its coded_block_pattern leaves it out). Two ways of cutting a macroblock into blocks (frame or field
/// DCT) compare by the sum of their blocks' costs.
pub(crate) fn block_cost(coef: &[f64; 64], levels: &[i16; 64], qs: u16, intra: bool) -> f64 {
    let from = usize::from(intra);
    let table = if intra { DctTable::One } else { DctTable::Zero };
    let lambda = lambda(qs);
    let mut distortion = 0.0;
    let mut bits = 0u32;
    let mut run = 0usize;
    let mut coded = false;
    let weights = if intra {
        &INTRA_WEIGHTS
    } else {
        &NON_INTRA_WEIGHTS
    };
    for ((&pos, &level), &weight) in ZIGZAG.iter().zip(levels).zip(weights).skip(from) {
        let value = coef.get(usize::from(pos)).copied().unwrap_or(0.0);
        let value = if value.is_finite() { value } else { 0.0 };
        if level == 0 {
            distortion += value * value;
            run += 1;
            continue;
        }
        let magnitude = i32::from(level.unsigned_abs().min(2047));
        let rebuilt = reconstruction(intra, magnitude, i64::from(weight), i64::from(step(qs)));
        let rebuilt = if level < 0 { -rebuilt } else { rebuilt };
        let error = value - rebuilt;
        distortion += error * error;
        bits += u32::from(coefficient_bits(table, run, magnitude, !coded && from == 0));
        run = 0;
        coded = true;
    }
    if coded || intra {
        bits += u32::from(end_of_block_bits(table));
    }
    distortion + lambda * f64::from(bits)
}

#[cfg(test)]
mod tests {
    use super::{block_cost, lambda, quantise_intra, quantise_non_intra};
    use crate::quant;

    fn block(seed: u32) -> [f64; 64] {
        let mut state = seed;
        let mut coef = [0.0f64; 64];
        for (i, slot) in coef.iter_mut().enumerate() {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let noise = f64::from((state >> 16) % 200) - 100.0;
            // Larger at low frequencies, as a picture's coefficients are.
            *slot = noise * 4.0 / (1.0 + i as f64 / 4.0);
        }
        coef[0] = 800.0;
        coef
    }

    fn error(coef: &[f64; 64], reconstructed: &[i32; 64]) -> f64 {
        coef.iter()
            .zip(reconstructed)
            .map(|(c, r)| (c - f64::from(*r)).powi(2))
            .sum()
    }

    fn coded(levels: &[i16; 64]) -> usize {
        levels.iter().filter(|level| **level != 0).count()
    }

    #[test]
    fn levels_never_grow_past_the_nearest() {
        for seed in 0..50 {
            let coef = block(seed);
            for qs in [2u16, 8, 24, 62] {
                let plain = quant::quantise_non_intra(&coef, qs);
                let rd = quantise_non_intra(&coef, qs);
                for (a, b) in plain.iter().zip(&rd) {
                    // Truncation is at most one below the nearest; the trellis never goes above it.
                    assert!(b.unsigned_abs() <= a.unsigned_abs() + 1, "{a} {b} at {qs}");
                    assert!(*b == 0 || a.signum() == b.signum() || *a == 0);
                }
                let plain = quant::quantise_intra(&coef, qs);
                let rd = quantise_intra(&coef, qs);
                assert_eq!(plain[0], rd[0], "the DC level is kept");
                for (a, b) in plain.iter().zip(&rd) {
                    assert!(b.unsigned_abs() <= a.unsigned_abs());
                }
            }
        }
    }

    #[test]
    fn a_coarser_scale_drops_more_and_the_error_stays_near() {
        let mut fewer = 0;
        for seed in 0..50 {
            let coef = block(seed);
            let qs = 16;
            let plain = quant::quantise_intra(&coef, qs);
            let rd = quantise_intra(&coef, qs);
            if coded(&rd) < coded(&plain) {
                fewer += 1;
            }
            let plain_error = error(&coef, &quant::dequantise_intra(&plain, qs));
            let rd_error = error(&coef, &quant::dequantise_intra(&rd, qs));
            // The trellis gives up a little distortion for bits, never much.
            assert!(
                rd_error < plain_error * 1.6 + 64.0,
                "{rd_error} {plain_error}"
            );
        }
        assert!(fewer > 25, "{fewer} of 50 blocks lost a coefficient");
    }

    /// M6.950: past the coarsest scale (112) the levels stay that one's, fewer and fewer of them, until none is left.
    #[test]
    fn past_the_coarsest_scale_fewer_levels_are_coded() {
        let coef = block(7).map(|value| value * 20.0);
        for of in [quantise_non_intra, quantise_intra] {
            let coarsest = of(&coef, 112);
            let mut before = coded(&coarsest);
            assert!(before > 4, "{before}");
            for qs in [224, 448, 896, 1792, 7168] {
                let levels = of(&coef, qs);
                let count = coded(&levels);
                assert!(count <= before, "{qs}: {count} of {before}");
                for (level, most) in levels.iter().zip(&coarsest) {
                    assert!(level.unsigned_abs() <= most.unsigned_abs().saturating_add(1));
                }
                before = count;
            }
            // (An intra block keeps its DC.)
            assert!(before <= 1, "{before}");
        }
    }

    #[test]
    fn a_lone_small_coefficient_far_down_the_scan_is_dropped() {
        let mut coef = [0.0f64; 64];
        coef[0] = 1024.0;
        // One coefficient just above a step at the last zig-zag position: a long run and an escape-sized code (the
        // step is the matrix's weight there times the scale over 16: M6.739).
        let step = f64::from(quant::NON_INTRA_MATRIX[63]) * 12.0 / 16.0;
        coef[63] = step * 1.02;
        let levels = quant::quantise_non_intra(&coef, 12);
        assert_ne!(levels[63], 0);
        assert_eq!(quantise_non_intra(&coef, 12)[63], 0);
        // A strong one stays.
        coef[63] = 400.0;
        assert_ne!(quantise_non_intra(&coef, 12)[63], 0);
    }

    #[test]
    fn a_flat_block_is_left_alone() {
        let coef = [0.0f64; 64];
        assert_eq!(quantise_non_intra(&coef, 8), [0i16; 64]);
        let mut dc = [0.0f64; 64];
        dc[0] = 640.0;
        assert_eq!(quantise_intra(&dc, 8), quant::quantise_intra(&dc, 8));
    }

    /// M6.663: a block's cost is its coefficients' squared error plus lambda times its bits: one non-intra level 1
    /// that rebuilds its coefficient exactly costs its code ("1s", the first coefficient) and the end of block, 4 bits
    /// and no error; left out, it costs its square and no bits.
    #[test]
    fn a_blocks_cost_is_its_error_and_its_bits() {
        let mut coef = [0.0f64; 64];
        // Scale 4, weight 16: a non-intra level 1 rebuilds as (2 + 1) * 16 * 4 / 32 = 6.
        coef[0] = 6.0;
        let mut one = [0i16; 64];
        one[0] = 1;
        let coded = block_cost(&coef, &one, 4, false);
        assert!((coded - lambda(4) * 4.0).abs() < 1e-9, "{coded}");
        let dropped = block_cost(&coef, &[0i16; 64], 4, false);
        assert!((dropped - 36.0).abs() < 1e-9, "{dropped}");
        assert_eq!(quantise_non_intra(&coef, 4)[0], 1, "the cheaper is kept");
    }

    /// M6.663: by its own measure the trellis's levels are never worse than all zeros or the nearest levels, which
    /// are among the choices it weighs.
    #[test]
    fn the_trellis_is_the_cheapest_by_its_own_measure() {
        for seed in 0..50 {
            let coef = block(seed);
            for qs in [2u16, 8, 24, 62] {
                let rd = quantise_non_intra(&coef, qs);
                let mut nearest = [0i16; 64];
                for (scan, slot) in nearest.iter_mut().enumerate() {
                    let value = coef[usize::from(quant::ZIGZAG[scan])];
                    let ratio = value.abs() / f64::from(qs);
                    let level = if ratio < 1.0 {
                        if ratio >= 0.75 { 1.0 } else { 0.0 }
                    } else {
                        ratio.floor()
                    };
                    let level = level.min(2047.0) as i16;
                    *slot = if value < 0.0 { -level } else { level };
                }
                let cost = block_cost(&coef, &rd, qs, false);
                assert!(cost <= block_cost(&coef, &[0i16; 64], qs, false) + 1e-6);
                assert!(
                    cost <= block_cost(&coef, &nearest, qs, false) + 1e-6,
                    "seed {seed} at {qs}"
                );
            }
        }
    }
}
