//! M6.923: the sums of [`crate::resample`]'s two passes on a processor with AVX2 (nearly all since 2013), two and a half
//! times as many a second as the compiler makes of the plain loops, which stay for what is left over at a row's end and
//! for other processors. The sums are the same: whole numbers, multiplied 16 bits by 16 into 32 and added. M6.924: and
//! [`crate::deinterlace`]'s.
//!
//! The instructions come through `pulp`, whose functions are safe to call on a value ([`Wide`]) that there is only where
//! the processor has them (this workspace forbids `unsafe`).

use std::arch::x86_64::{__m128i, __m256i};

use crate::deinterlace::Around;
use crate::resample::{EXTRA, LOW_BITS, PAIR};

/// The instructions, where the processor has them.
pub(crate) type Wide = pulp::x86::V3;

/// How many output samples [`across`] makes at a time, and [`down`].
pub(crate) const ACROSS: usize = 8;
pub(crate) const DOWN: usize = 16;

/// The numbers (of 16 bits) and the sums (of 32) in a register.
const NUMBERS: usize = 16;
const SUMS: usize = 8;

/// The instructions, when the processor has them.
pub(crate) fn wide() -> Option<Wide> {
    Wide::try_new()
}

/// The first pass of the two source lines `lines` for as many output samples as there are whole [`ACROSS`]es of: each
/// the sum of its `N` (a multiple of eight) `weights` by the samples from its `first` on, what is kept of it
/// ([`crate::resample::across_value`]) parted into `high` and `low`. How many output samples are done.
pub(crate) fn across<const N: usize>(
    wide: Wide,
    (first, weights): (&[usize], &[[i16; N]]),
    lines: (&[u8], &[u8]),
    (high, low): (&mut [i16], &mut [i16]),
) -> usize {
    let groups = first
        .as_chunks::<ACROSS>()
        .0
        .iter()
        .zip(weights.as_chunks::<ACROSS>().0);
    let done = groups.len() * ACROSS;
    wide.vectorize(
        #[inline(always)]
        || {
            let (avx, avx2) = (wide.avx, wide.avx2);
            let half = avx._mm256_set1_epi32(1 << (14 - EXTRA - 1));
            let lowest = avx._mm256_set1_epi32((1 << LOW_BITS) - 1);
            // An output sample's sums of both lines, each in four parts.
            let sum = |first: &usize, weights: &[i16; N]| -> __m256i {
                let mut sum = avx._mm256_setzero_si256();
                let of = |line: &[u8]| -> Option<[u8; N]> {
                    line.get(*first..)
                        .and_then(|line| line.first_chunk())
                        .copied()
                };
                let (Some(one), Some(other)) = (of(lines.0), of(lines.1)) else {
                    return sum;
                };
                let samples = one.as_chunks::<8>().0.iter().zip(other.as_chunks::<8>().0);
                for ((one, other), weights) in samples.zip(weights.as_chunks::<8>().0) {
                    let samples: __m128i = pulp::cast([*one, *other]);
                    let samples = avx2._mm256_cvtepu8_epi16(samples);
                    let weights = avx2._mm256_broadcastsi128_si256(pulp::cast(*weights));
                    sum = avx2._mm256_add_epi32(sum, avx2._mm256_madd_epi16(samples, weights));
                }
                sum
            };
            // What is kept of four output samples: the first line's, then the other's.
            let four = |sums: [__m256i; 4]| -> __m256i {
                let [a, b, c, d] = sums;
                let halves = (avx2._mm256_hadd_epi32(a, b), avx2._mm256_hadd_epi32(c, d));
                let sums = avx2._mm256_hadd_epi32(halves.0, halves.1);
                avx2._mm256_srai_epi32::<{ 14 - EXTRA as i32 }>(avx2._mm256_add_epi32(sums, half))
            };
            // Eight output samples' numbers, the two lines' side by side.
            let beside = |a: __m256i, b: __m256i| -> [i16; NUMBERS] {
                let [one, other]: [__m128i; 2] = pulp::cast(avx2._mm256_packs_epi32(a, b));
                pulp::cast([
                    wide.sse2._mm_unpacklo_epi16(one, other),
                    wide.sse2._mm_unpackhi_epi16(one, other),
                ])
            };
            let out = high
                .as_chunks_mut::<NUMBERS>()
                .0
                .iter_mut()
                .zip(low.as_chunks_mut::<NUMBERS>().0);
            for ((first, weights), (high, low)) in groups.zip(out) {
                let [f0, f1, f2, f3, f4, f5, f6, f7] = first;
                let [w0, w1, w2, w3, w4, w5, w6, w7] = weights;
                let a = four([sum(f0, w0), sum(f1, w1), sum(f2, w2), sum(f3, w3)]);
                let b = four([sum(f4, w4), sum(f5, w5), sum(f6, w6), sum(f7, w7)]);
                let over = |kept: __m256i| avx2._mm256_srai_epi32::<{ LOW_BITS as i32 }>(kept);
                *high = beside(over(a), over(b));
                *low = beside(
                    avx2._mm256_and_si256(a, lowest),
                    avx2._mm256_and_si256(b, lowest),
                );
            }
        },
    );
    done
}

/// The second pass, as [`crate::resample::down_pairs`], for as many samples of `out` as there are whole [`DOWN`]s of: how
/// many are done.
pub(crate) fn down(
    wide: Wide,
    (lines, length): (&[i16], usize),
    weights: &[[i16; PAIR]],
    out: &mut [u8],
) -> usize {
    const SHIFT: u32 = 14 + EXTRA;
    let tiles = out.as_chunks_mut::<DOWN>().0;
    let done = tiles.len() * DOWN;
    wide.vectorize(
        #[inline(always)]
        || {
            let (avx, avx2) = (wide.avx, wide.avx2);
            let half = avx._mm256_set1_epi32(1 << (SHIFT - 1));
            for (tile, slots) in tiles.iter_mut().enumerate() {
                let at = tile * DOWN * PAIR;
                let mut high = [avx._mm256_setzero_si256(); 2];
                let mut low = high;
                for (pair, weights) in weights.iter().enumerate() {
                    let start = pair * length * 2 + at;
                    let run = |start: usize| -> Option<[__m256i; 2]> {
                        let run = lines.get(start..)?.first_chunk::<{ 2 * NUMBERS }>()?;
                        Some(pulp::cast(*run))
                    };
                    let (Some(above), Some(below)) = (run(start), run(start + length)) else {
                        return;
                    };
                    let weights = avx._mm256_set1_epi32(pulp::cast(*weights));
                    for (sums, values) in [(&mut high, above), (&mut low, below)] {
                        for (sum, values) in sums.iter_mut().zip(values) {
                            let products = avx2._mm256_madd_epi16(values, weights);
                            *sum = avx2._mm256_add_epi32(*sum, products);
                        }
                    }
                }
                let sample = |high: __m256i, low: __m256i| {
                    let high = avx2._mm256_slli_epi32::<{ LOW_BITS as i32 }>(high);
                    let sum = avx2._mm256_add_epi32(avx2._mm256_add_epi32(high, low), half);
                    avx2._mm256_srai_epi32::<{ SHIFT as i32 }>(sum)
                };
                let ([high_a, high_b], [low_a, low_b]) = (high, low);
                // (The packs keep to the ends of a sample; they go half a register at a time.)
                let words = avx2._mm256_packs_epi32(sample(high_a, low_a), sample(high_b, low_b));
                let bytes: [u32; SUMS] = pulp::cast(avx2._mm256_packus_epi16(words, words));
                let [a, b, _, _, c, d, _, _] = bytes;
                *slots = pulp::cast([a, c, b, d]);
            }
        },
    );
    done
}

/// M6.924: a line of the other field of an interlaced picture made whole, as [`crate::deinterlace`]'s `missing_line`, for
/// as many samples of `out` as there are whole [`NUMBERS`] of: how many are done. Forty times as many a second as a
/// sample at a time.
pub(crate) fn missing_line(wide: Wide, around: &Around<'_>, out: &mut [u8]) -> usize {
    let [far_above, above, below, far_below] = around.lines;
    let [[own_above, own, own_below], [then_above, then, then_below]] = around.moments;
    let further = around.further.unwrap_or(around.kept);
    let tiles = out.as_chunks_mut::<NUMBERS>().0;
    let done = tiles.len() * NUMBERS;
    wide.vectorize(
        #[inline(always)]
        || {
            let (avx, avx2) = (wide.avx, wide.avx2);
            let one = avx._mm256_set1_epi16(1);
            let (of_near, of_other) = (avx._mm256_set1_epi16(34), avx._mm256_set1_epi16(10));
            let (of_far, of_away) = (avx._mm256_set1_epi16(2), avx._mm256_set1_epi16(5));
            for (tile, slots) in tiles.iter_mut().enumerate() {
                let at = tile * NUMBERS;
                let (above, below) = (samples(wide, above, at), samples(wide, below, at));
                let (own, then) = (samples(wide, own, at), samples(wide, then, at));
                let near = avx2._mm256_add_epi16(above, below);
                let other = avx2._mm256_add_epi16(own, then);
                let far = two(wide, [far_above, far_below], at);
                let away = avx2._mm256_add_epi16(
                    two(wide, [own_above, own_below], at),
                    two(wide, [then_above, then_below], at),
                );
                let mut sum = avx._mm256_set1_epi16(32);
                sum = avx2._mm256_add_epi16(sum, avx2._mm256_mullo_epi16(near, of_near));
                sum = avx2._mm256_add_epi16(sum, avx2._mm256_mullo_epi16(other, of_other));
                sum = avx2._mm256_sub_epi16(sum, avx2._mm256_mullo_epi16(far, of_far));
                sum = avx2._mm256_sub_epi16(sum, avx2._mm256_mullo_epi16(away, of_away));
                let sum = avx2._mm256_srai_epi16::<6>(sum);
                let mut change = avx2._mm256_srai_epi16::<1>(apart(wide, then, own));
                for [line_above, line_below] in [around.kept, further] {
                    let moved = avx2._mm256_add_epi16(
                        apart(wide, above, samples(wide, line_above, at)),
                        apart(wide, below, samples(wide, line_below, at)),
                    );
                    let moved = avx2._mm256_srai_epi16::<1>(avx2._mm256_add_epi16(moved, one));
                    change = avx2._mm256_max_epi16(change, moved);
                }
                let estimate = avx2._mm256_srai_epi16::<1>(avx2._mm256_add_epi16(other, one));
                let least = avx2._mm256_sub_epi16(estimate, change);
                let most = avx2._mm256_add_epi16(estimate, change);
                let value = avx2._mm256_min_epi16(avx2._mm256_max_epi16(sum, least), most);
                let [a, b]: [__m128i; 2] = pulp::cast(value);
                *slots = pulp::cast(wide.sse2._mm_packus_epi16(a, b));
            }
        },
    );
    done
}

// (What is called between the instructions is `#[inline(always)]`: a function of its own, or a closure the compiler
// leaves one, cannot hold them, and each becomes a call.)

/// The samples of `line` from `at` on, as numbers of 16 bits (0 where the line ends before).
#[inline(always)]
fn samples(wide: Wide, line: &[u8], at: usize) -> __m256i {
    let samples = line
        .get(at..)
        .and_then(|line| line.first_chunk::<NUMBERS>());
    wide.avx2
        ._mm256_cvtepu8_epi16(pulp::cast(samples.copied().unwrap_or_default()))
}

/// The sums of two lines' samples.
#[inline(always)]
fn two(wide: Wide, [one, other]: [&[u8]; 2], at: usize) -> __m256i {
    wide.avx2
        ._mm256_add_epi16(samples(wide, one, at), samples(wide, other, at))
}

/// How far the numbers of `a` and `b` are from one another.
#[inline(always)]
fn apart(wide: Wide, a: __m256i, b: __m256i) -> __m256i {
    wide.avx2._mm256_abs_epi16(wide.avx2._mm256_sub_epi16(a, b))
}
