//! Rate-distortion quantisation of a block's coefficients (trellis quantisation): the levels that cost the least
//! distortion plus `lambda` times their bits, choosing for each coefficient between its nearest level, the one below
//! and zero, across the whole block (a level's bits depend on the zeros before it, 13818-2 Tables B.14 and B.15).
//!
//! The distortion is measured on the coefficients, which is the picture's squared error since the DCT is
//! orthonormal (13818-2 Annex A). `lambda` follows the quantiser scale squared (the step of a non-intra level and of
//! an intra level of weight 16), the usual high-rate slope of distortion against bits for a uniform quantiser.

use std::sync::OnceLock;

use crate::quant::{DEFAULT_INTRA_MATRIX, NON_INTRA_MATRIX, ZIGZAG};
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

/// Bits of the run/level codes (sign included) of a table for runs 0 to 63 and levels 1 to 40; 0 where the table
/// has no code (an escape).
type CodeBits = [[u8; 41]; 64];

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
    let mut bits = [[0u8; 41]; 64];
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

/// The bits of `run` zeros and then a level of `magnitude` in `table`; `first` is the first coefficient of a
/// non-intra block, where table zero codes run 0 level 1 as `1s`.
fn coefficient_bits(table: DctTable, run: usize, magnitude: i32, first: bool) -> u8 {
    if first && table == DctTable::Zero && run == 0 && magnitude == 1 {
        return 2;
    }
    let codes = match table {
        DctTable::Zero => &tables().zero,
        DctTable::One => &tables().one,
    };
    let code = usize::try_from(magnitude)
        .ok()
        .and_then(|level| codes.get(run)?.get(level).copied())
        .unwrap_or(0);
    if code == 0 { ESCAPE_BITS } else { code }
}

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

/// One coefficient that may be coded: its scan position, the levels worth trying (largest first, 0 for none) with
/// their distortion, and its distortion left at zero.
#[derive(Clone, Copy, Default)]
struct Choice {
    scan: usize,
    negative: bool,
    levels: [(i32, f64); 2],
    count: usize,
    zero: f64,
}

/// The coefficient at scan position `scan`'s candidate levels, or none when zero is the nearest.
fn choice(coef: &[f64; 64], scan: usize, intra: bool, qs: u16) -> Option<Choice> {
    let pos = usize::from(ZIGZAG.get(scan).copied()?);
    let value = coef.get(pos).copied()?;
    if !value.is_finite() {
        return None;
    }
    let weight = if intra {
        DEFAULT_INTRA_MATRIX.get(pos).copied()?
    } else {
        NON_INTRA_MATRIX.get(pos).copied()?
    };
    let (weight, qs) = (i64::from(weight), i64::from(qs));
    let magnitude = value.abs();
    let step = (weight * qs) as f64 / 16.0;
    if step <= 0.0 {
        return None;
    }
    // The level whose reconstruction is nearest: an intra level reconstructs at level steps, a non-intra one at a
    // half step more (so 1 is nearer than 0 from three quarters of a step).
    let ratio = magnitude / step;
    let nearest = if intra {
        ratio.round()
    } else if ratio < 1.0 {
        if ratio >= 0.75 { 1.0 } else { 0.0 }
    } else {
        ratio.floor()
    };
    let nearest = (nearest.max(0.0) as i32).min(MAX_LEVEL);
    let zero = magnitude * magnitude;
    let mut found = Choice {
        scan,
        negative: value < 0.0,
        zero,
        ..Choice::default()
    };
    for level in [nearest, nearest - 1] {
        if level < 1 {
            continue;
        }
        let error = magnitude - reconstruction(intra, level, weight, qs);
        let distortion = error * error;
        // A level that is no closer than zero costs more bits for nothing.
        if distortion < zero
            && let Some(slot) = found.levels.get_mut(found.count)
        {
            *slot = (level, distortion);
            found.count += 1;
        }
    }
    (found.count > 0).then_some(found)
}

/// The best path ending with a coded coefficient at a [`Choice`]: its cost and the level and previous choice taken.
#[derive(Clone, Copy, Default)]
struct Node {
    cost: f64,
    level: i32,
    previous: Option<usize>,
}

/// Quantises an intra block's AC coefficients (scan positions 1 to 63, table one: `intra_vlc_format` 1) at scale
/// `qs`; the DC level is the coefficient over 8, as [`crate::quant::quantise_intra`] makes it. Levels in zig-zag
/// order.
pub(crate) fn quantise_intra(coef: &[f64; 64], qs: u16) -> [i16; 64] {
    let mut levels = crate::quant::quantise_intra(coef, qs);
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

/// Writes the rate-distortion levels of the AC (intra) or all (non-intra) coefficients into `levels`.
fn rd_levels(coef: &[f64; 64], qs: u16, intra: bool, levels: &mut [i16; 64]) {
    let from = usize::from(intra);
    let table = if intra { DctTable::One } else { DctTable::Zero };
    let lambda = LAMBDA_PER_SCALE_SQUARED * f64::from(qs) * f64::from(qs);

    let mut choices = [Choice::default(); 64];
    let mut count = 0;
    for scan in from..64 {
        if let Some(found) = choice(coef, scan, intra, qs)
            && let Some(slot) = choices.get_mut(count)
        {
            *slot = found;
            count += 1;
        }
    }
    let choices = choices.get(..count).unwrap_or(&[]);

    // zeros[k]: the distortion of choices 0..k all left at zero.
    let mut zeros = [0.0f64; 65];
    for (k, found) in choices.iter().enumerate() {
        let before = zeros.get(k).copied().unwrap_or(0.0);
        if let Some(slot) = zeros.get_mut(k + 1) {
            *slot = before + found.zero;
        }
    }
    let zeros_between = |after: Option<usize>, before: usize| {
        let start = after.map_or(0, |j| j + 1);
        zeros.get(before).copied().unwrap_or(0.0) - zeros.get(start).copied().unwrap_or(0.0)
    };

    let mut nodes = [Node::default(); 64];
    for (k, found) in choices.iter().enumerate() {
        let node = best_node(
            choices,
            &nodes,
            k,
            found,
            (table, from, lambda),
            &zeros_between,
        );
        if let Some(slot) = nodes.get_mut(k) {
            *slot = node;
        }
    }

    // The end: after the last coded choice (or none), the rest left at zero and an end of block (a non-intra block
    // with nothing coded has none: its coded_block_pattern leaves it out).
    let eob = lambda * f64::from(end_of_block_bits(table));
    let mut best_cost = zeros_between(None, count) + if intra { eob } else { 0.0 };
    let mut last = None;
    for (k, node) in nodes.iter().enumerate().take(count) {
        let cost = node.cost + zeros_between(Some(k), count) + eob;
        if cost < best_cost {
            best_cost = cost;
            last = Some(k);
        }
    }

    for slot in levels.iter_mut().skip(from) {
        *slot = 0;
    }
    while let Some(k) = last {
        let (Some(node), Some(found)) = (nodes.get(k), choices.get(k)) else {
            break;
        };
        let level = i16::try_from(node.level).unwrap_or(0);
        if let Some(slot) = levels.get_mut(found.scan) {
            *slot = if found.negative { -level } else { level };
        }
        last = node.previous;
    }
}

/// The cheapest way to reach choice `k` coded: each of its levels after the best previous coded choice (or none).
fn best_node(
    choices: &[Choice],
    nodes: &[Node; 64],
    k: usize,
    found: &Choice,
    (table, from, lambda): (DctTable, usize, f64),
    zeros_between: &dyn Fn(Option<usize>, usize) -> f64,
) -> Node {
    let mut best = Node {
        cost: f64::INFINITY,
        level: 0,
        previous: None,
    };
    let previous = std::iter::once(None).chain((0..k).map(Some));
    for before in previous {
        let (base, run, first) = match before {
            None => (0.0, found.scan - from, from == 0),
            Some(j) => {
                let (Some(node), Some(prior)) = (nodes.get(j), choices.get(j)) else {
                    continue;
                };
                (node.cost, found.scan - prior.scan - 1, false)
            }
        };
        let path = base + zeros_between(before, k);
        for &(level, distortion) in found.levels.iter().take(found.count) {
            let bits = coefficient_bits(table, run, level, first);
            let cost = path + distortion + lambda * f64::from(bits);
            if cost < best.cost {
                best = Node {
                    cost,
                    level,
                    previous: before,
                };
            }
        }
    }
    best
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
    let lambda = LAMBDA_PER_SCALE_SQUARED * f64::from(qs) * f64::from(qs);
    let mut distortion = 0.0;
    let mut bits = 0u32;
    let mut run = 0usize;
    let mut coded = false;
    for scan in from..64 {
        let (Some(&pos), Some(&level)) = (ZIGZAG.get(scan), levels.get(scan)) else {
            continue;
        };
        let pos = usize::from(pos);
        let value = coef.get(pos).copied().unwrap_or(0.0);
        let value = if value.is_finite() { value } else { 0.0 };
        if level == 0 {
            distortion += value * value;
            run += 1;
            continue;
        }
        let weight = if intra {
            DEFAULT_INTRA_MATRIX.get(pos).copied().unwrap_or(16)
        } else {
            NON_INTRA_MATRIX.get(pos).copied().unwrap_or(16)
        };
        let magnitude = i32::from(level.unsigned_abs().min(2047));
        let rebuilt = reconstruction(intra, magnitude, i64::from(weight), i64::from(qs));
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
