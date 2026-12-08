//! Sample rate conversion (M6.722): sound at a rate other than the one asked for (a 44.1 kHz CD rip, a 32 kHz DV
//! track, a 96 kHz master) is made at the disc's 48 kHz by band-limited interpolation, a sinc windowed by a Kaiser
//! window (J. F. Kaiser, "Nonrecursive digital filter design using the I0-sinh window function", 1974; the
//! interpolation as in J. O. Smith, "Digital Audio Resampling", CCRMA). Until M6.722 the media reader and the sound
//! file reader interpolated linearly between two samples, which took 1.4 dB off 8 to 12 kHz and 4.9 dB off 18 to
//! 20 kHz of a 44.1 kHz recording and let images of the treble fold back into the hearing range.
//!
//! The kernel's cutoff is the lower rate's Nyquist frequency, with [`ZERO_CROSSINGS`] zero crossings a side at the
//! lower rate and the window's β [`BETA`]: from 44.1 kHz to 48 kHz the passband is flat to 20 kHz (within 0.001 dB)
//! and the images of everything up to 20 kHz are 97 dB down; from 96 kHz to 48 kHz what would fold into 0 to 20 kHz is
//! 101 dB down. The kernel is tabulated at the conversion's own phases (160 from 44.1 to 48 kHz), or at
//! [`MAX_PHASES`] with linear interpolation between them for a rate pair that has more.
//!
//! Every output frame is computed from its own position in the input (frame `k` at `rate` sits at `k` × input rate /
//! `rate` there, a fraction of whole numbers), so the sound is the same however it is cut into reads.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// Zero crossings of the sinc on each side, counted at the lower of the two rates.
const ZERO_CROSSINGS: f64 = 40.0;
/// The Kaiser window's β.
const BETA: f64 = 9.5;
/// The most phases a table holds; a conversion with more is interpolated between them.
const MAX_PHASES: i128 = 4096;
/// The most taps on either side: a conversion down by more than 12 times keeps fewer zero crossings.
const MAX_HALF: usize = 480;
/// Conversions kept, the oldest dropped first.
const KEPT: usize = 8;

/// A conversion from `own` to `out` frames a second.
pub(crate) struct Conversion {
    own: i128,
    out: i128,
    /// Rows of the table less one: row `j` is the kernel at the fraction `j / phases` of an input frame.
    phases: i128,
    /// Taps on each side: an output frame between input frames `base` and `base + 1` is made from `base + 1 - half`
    /// to `base + half`.
    half: usize,
    /// `phases + 1` rows of `2 × half` taps, each row summing to 1.
    table: Vec<f32>,
}

/// The conversion from `own` to `out`, made once and kept; `None` for the same rate or a zero one.
pub(crate) fn conversion(own: u32, out: u32) -> Option<Arc<Conversion>> {
    if own == out || own == 0 || out == 0 {
        return None;
    }
    static MADE: OnceLock<Mutex<Vec<((u32, u32), Arc<Conversion>)>>> = OnceLock::new();
    let made = MADE.get_or_init(|| Mutex::new(Vec::new()));
    if let Some((_, found)) = made
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|(rates, _)| *rates == (own, out))
    {
        return Some(Arc::clone(found));
    }
    // Made outside the lock: a large table takes a while.
    let conversion = Arc::new(Conversion::new(own, out));
    let mut made = made.lock().unwrap_or_else(PoisonError::into_inner);
    if made.len() >= KEPT {
        made.remove(0);
    }
    made.push(((own, out), Arc::clone(&conversion)));
    Some(conversion)
}

/// The modified Bessel function of the first kind, order 0, by its power series.
fn bessel_i0(x: f64) -> f64 {
    let quarter = x * x / 4.0;
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..200 {
        let k = f64::from(k);
        term *= quarter / (k * k);
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.abs()
}

impl Conversion {
    fn new(own: u32, out: u32) -> Self {
        let (own, out) = (i128::from(own), i128::from(out));
        let phases = (out / gcd(own, out).max(1)).clamp(1, MAX_PHASES);
        // The cutoff as a part of the input's Nyquist frequency: all of it going up, the output's going down.
        let scale = (out as f64 / own as f64).min(1.0);
        let reach = (ZERO_CROSSINGS / scale).min(MAX_HALF as f64);
        let half = (reach.ceil() as usize).clamp(1, MAX_HALF);
        let taps = 2 * half;
        let window_scale = bessel_i0(BETA);
        let rows = usize::try_from(phases).unwrap_or(1) + 1;
        let mut table = Vec::with_capacity(rows * taps);
        let mut row = vec![0.0f64; taps];
        for phase in 0..rows {
            let fraction = phase as f64 / phases as f64;
            for (tap, value) in row.iter_mut().enumerate() {
                // The input frame's distance from the output frame's position.
                let t = tap as f64 - (half as f64 - 1.0) - fraction;
                let x = t / reach;
                *value = if x.abs() >= 1.0 {
                    0.0
                } else {
                    let argument = std::f64::consts::PI * scale * t;
                    let sinc = if argument.abs() < 1e-12 {
                        1.0
                    } else {
                        argument.sin() / argument
                    };
                    scale * sinc * bessel_i0(BETA * (1.0 - x * x).sqrt()) / window_scale
                };
            }
            // Each row passes a constant as it is.
            let sum: f64 = row.iter().sum();
            let sum = if sum.abs() > 1e-9 { sum } else { 1.0 };
            table.extend(row.iter().map(|value| (value / sum) as f32));
        }
        Self {
            own,
            out,
            phases,
            half,
            table,
        }
    }

    /// The input frames that output frames `start..start + frames` are made from: the first and how many.
    pub(crate) fn input_span(&self, start: i64, frames: usize) -> Option<(i64, usize)> {
        let frames = i128::try_from(frames).ok()?;
        let base = |frame: i128| (frame * self.own).div_euclid(self.out);
        let half = i128::try_from(self.half).ok()?;
        let first = base(i128::from(start)) - (half - 1);
        let last = base(i128::from(start) + frames.max(1) - 1) + half;
        Some((
            i64::try_from(first).ok()?,
            usize::try_from(last - first + 1).ok()?,
        ))
    }

    /// Output frames `start..start + frames`, one `Vec` a channel, from `input`: its channels from input frame `first`
    /// on (a sample past one's end counts as silence). The frames before the start and, when the input's `length` is
    /// known, from its end on are silence.
    pub(crate) fn convert(
        &self,
        start: i64,
        frames: usize,
        first: i64,
        input: &[Vec<f32>],
        length: Option<u64>,
    ) -> Vec<Vec<f32>> {
        let taps = 2 * self.half;
        let mut out = vec![vec![0.0f32; frames]; input.len()];
        let mut weights = vec![0.0f32; taps];
        let length = length.map(i128::from);
        for index in 0..frames {
            let frame = i128::from(start) + index as i128;
            let position = frame * self.own;
            if position < 0 {
                continue;
            }
            let base = position.div_euclid(self.out);
            if length.is_some_and(|length| base >= length) {
                continue;
            }
            let scaled = position.rem_euclid(self.out) * self.phases;
            let row = usize::try_from(scaled / self.out).unwrap_or(0);
            let part = ((scaled % self.out) as f64 / self.out as f64) as f32;
            let (Some(left), Some(right)) = (
                self.table.get(row * taps..(row + 1) * taps),
                self.table.get((row + 1) * taps..(row + 2) * taps),
            ) else {
                continue;
            };
            if part == 0.0 {
                weights.copy_from_slice(left);
            } else {
                for ((weight, a), b) in weights.iter_mut().zip(left).zip(right) {
                    *weight = a + (b - a) * part;
                }
            }
            // Where tap 0 falls in the input.
            let at = base - (self.half as i128 - 1) - i128::from(first);
            for (samples, made) in input.iter().zip(out.iter_mut()) {
                let value = match usize::try_from(at)
                    .ok()
                    .and_then(|at| samples.get(at..at.checked_add(taps)?))
                {
                    Some(window) => window.iter().zip(&weights).map(|(s, w)| s * w).sum(),
                    None => weights
                        .iter()
                        .enumerate()
                        .map(|(tap, weight)| {
                            let sample = usize::try_from(at + tap as i128)
                                .ok()
                                .and_then(|at| samples.get(at))
                                .copied()
                                .unwrap_or(0.0);
                            sample * weight
                        })
                        .sum(),
                };
                if let Some(slot) = made.get_mut(index) {
                    *slot = value;
                }
            }
        }
        out
    }

    /// How many of the output frames from `start` on lie before the end of an input `length` frames long.
    pub(crate) fn frames_before(&self, start: i64, length: u64) -> u64 {
        // Frame k lies before the end while k × own < length × out.
        let end = (i128::from(length) * self.out + self.own - 1).div_euclid(self.own);
        u64::try_from(end - i128::from(start)).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::{Conversion, conversion};

    fn tone(rate: u32, hz: f64, frames: usize, from: i64) -> Vec<f32> {
        (0..frames)
            .map(|k| {
                let t = (from + k as i64) as f64 / f64::from(rate);
                (0.5 * (2.0 * std::f64::consts::PI * hz * t).sin()) as f32
            })
            .collect()
    }

    /// `out` frames at `out_rate` made from a tone at `own` (read whole), from frame `start`.
    fn converted(
        conversion: &Conversion,
        own: u32,
        hz: f64,
        start: i64,
        frames: usize,
    ) -> Vec<f32> {
        let (first, count) = conversion.input_span(start, frames).unwrap();
        let input = vec![tone(own, hz, count, first)];
        conversion
            .convert(start, frames, first, &input, None)
            .remove(0)
    }

    /// The level (dB) of `got` against `want` and the SNR (dB) of the difference.
    fn compare(want: &[f32], got: &[f32]) -> (f64, f64) {
        let power = |s: &[f32]| s.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>();
        let noise: f64 = want
            .iter()
            .zip(got)
            .map(|(a, b)| (f64::from(*a) - f64::from(*b)).powi(2))
            .sum();
        (
            10.0 * (power(got) / power(want)).log10(),
            10.0 * (power(want) / noise.max(1e-30)).log10(),
        )
    }

    /// M6.722: a tone from 44.1 kHz comes out at 48 kHz as the same tone, flat to 20 kHz and 90 dB clean (linear
    /// interpolation gave 1 kHz at 63 dB and took 2.4 dB off 15 kHz); from 32 kHz too (DV's rate); going down from
    /// 96 kHz, a tone the output cannot hold is gone, one it can comes through.
    #[test]
    fn tones_come_through_a_rate_change_as_they_are() {
        for (own, hz, least) in [
            (44_100, 1_000.0, 90.0),
            (44_100, 10_000.0, 90.0),
            (44_100, 15_000.0, 90.0),
            (44_100, 20_000.0, 80.0),
            (32_000, 1_000.0, 90.0),
            (32_000, 14_000.0, 80.0),
            (96_000, 1_000.0, 90.0),
            (96_000, 19_000.0, 90.0),
            (22_050, 9_000.0, 85.0),
        ] {
            let conversion = conversion(own, 48_000).unwrap();
            let got = converted(&conversion, own, hz, 1_000, 9_600);
            let want = tone(48_000, hz, 9_600, 1_000);
            let (level, snr) = compare(&want, &got);
            assert!(level.abs() < 0.01, "{own} Hz, {hz} Hz: {level:+.4} dB");
            assert!(snr > least, "{own} Hz, {hz} Hz: {snr:.1} dB");
        }
        // 30 kHz from 96 kHz has no place at 48 kHz: it would fold to 18 kHz.
        let conversion = conversion(96_000, 48_000).unwrap();
        let got = converted(&conversion, 96_000, 30_000.0, 1_000, 9_600);
        let (level, _) = compare(&tone(48_000, 18_000.0, 9_600, 1_000), &got);
        assert!(level < -90.0, "{level:.1} dB");
    }

    /// The sound is the same however it is cut into reads, a constant passes as it is, frames before the start and
    /// past a known end are silent, and a rate pair with more phases than the table holds converts as well.
    #[test]
    fn a_conversion_is_the_same_in_any_reads() {
        let conversion = conversion(44_100, 48_000).unwrap();
        let whole = converted(&conversion, 44_100, 3_000.0, 0, 20_000);
        let mut pieces = Vec::new();
        let mut at = 0;
        for size in [1usize, 7, 480, 1_001, 18_511] {
            pieces.extend(converted(&conversion, 44_100, 3_000.0, at, size));
            at += size as i64;
        }
        assert_eq!(whole, pieces);
        let (first, count) = conversion.input_span(5, 100).unwrap();
        let constant = conversion.convert(5, 100, first, &[vec![0.25; count]], None);
        assert!(constant[0].iter().all(|v| (v - 0.25).abs() < 1e-6));
        // Before the start and from the end of 441 frames (480 at 48 kHz) on: silence.
        let (first, count) = conversion.input_span(-50, 600).unwrap();
        let made = conversion.convert(-50, 600, first, &[vec![0.25; count]], Some(441));
        assert!(made[0][..50].iter().all(|v| *v == 0.0));
        assert!(made[0][50 + 480..].iter().all(|v| *v == 0.0));
        assert!(
            made[0][60..50 + 470]
                .iter()
                .all(|v| (v - 0.25).abs() < 1e-6)
        );
        assert_eq!(conversion.frames_before(0, 441), 480);
        assert_eq!(conversion.frames_before(100, 441), 380);
        assert_eq!(conversion.frames_before(500, 441), 0);
        // 44 101 Hz to 48 kHz has 48 000 phases: the table holds 4 096 and interpolates.
        let odd = super::Conversion::new(44_101, 48_000);
        assert_eq!(odd.phases, super::MAX_PHASES);
        let got = converted(&odd, 44_101, 5_000.0, 0, 9_600);
        let (level, snr) = compare(&tone(48_000, 5_000.0, 9_600, 0), &got);
        assert!(
            level.abs() < 0.01 && snr > 85.0,
            "{level:+.4} dB, {snr:.1} dB"
        );
        assert!(super::conversion(48_000, 48_000).is_none());
        assert!(super::conversion(0, 48_000).is_none());
    }
}
