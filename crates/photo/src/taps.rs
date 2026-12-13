//! The weights a scaler gives each output pixel's source pixels along an axis (M6.652: shared by the conversions'
//! scaler and the menus'): with [`Enlarge::Lanczos`] a three-lobed Lanczos kernel both ways, stretched by the scale
//! when a picture is made smaller (M6.656) so fine detail turns into what the smaller picture can hold instead of
//! aliasing, around the output pixel's centre when it is made larger (M6.648); with [`Enlarge::Linear`] an area filter
//! made smaller (each output pixel the average of the source pixels it covers) and linear interpolation made larger.

/// The weights of an output pixel's source pixels add up to this.
pub const ONE: i32 = 1 << 14;

/// The Lanczos kernel's lobes on each side (M6.648).
pub const LOBES: i64 = 3;

/// One output pixel's source pixels along an axis: the first one and their weights (adding up to [`ONE`]; an
/// enlarging kernel's weights may be negative).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Taps {
    /// The first source pixel.
    pub first: usize,
    /// The weights of it and the ones after it.
    pub weights: Vec<i32>,
}

/// How a picture is scaled (M6.648; M6.656: made smaller too).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enlarge {
    /// The area filter made smaller, linear interpolation between pixel centres made larger (the chroma without
    /// "Use Maximum Render Quality", as before).
    Linear,
    /// The three-lobed Lanczos kernel ("Use Maximum Render Quality"): stretched by the scale made smaller.
    Lanczos,
}

/// The taps of each of `out` output pixels along an axis of `source` source pixels: the source pixel itself when it
/// is kept; scaled down, the stretched Lanczos kernel with [`Enlarge::Lanczos`] (M6.656) or an area filter (each
/// output pixel the average of the source pixels it covers, the ones at its ends in part); scaled up, as `enlarge`
/// says around the output pixel's centre (the source's ends repeated past them).
pub fn axis_taps(source: usize, out: usize, enlarge: Enlarge) -> Vec<Taps> {
    axis_taps_with(source, out, enlarge, 1.0)
}

/// [`axis_taps`] with the Lanczos kernel of a picture made smaller stretched by `shrink_width` times the scale
/// (M6.767: 0.9 where a video conversion makes an axis smaller than half, sharper; 1.0 as [`axis_taps`]), never
/// narrower than the source's own pixels.
pub fn axis_taps_with(source: usize, out: usize, enlarge: Enlarge, shrink_width: f64) -> Vec<Taps> {
    axis_taps_at(source, out, enlarge, shrink_width, 0.0)
}

/// [`axis_taps_with`] with each output pixel's centre `shift` source pixels further along the axis than where the two
/// axes' ends meeting puts it (M6.795: a video's chroma samples lie on every second luma sample, not between two, so
/// the chroma of a picture made another width is not where its planes' ends say). `0.0` is [`axis_taps_with`].
pub fn axis_taps_at(
    source: usize,
    out: usize,
    enlarge: Enlarge,
    shrink_width: f64,
    shift: f64,
) -> Vec<Taps> {
    if source == 0 || out == 0 {
        return Vec::new();
    }
    let shifted = shift != 0.0 && shift.is_finite();
    let shift = if shifted { shift } else { 0.0 };
    (0..out)
        .map(|index| {
            if source > out && enlarge == Enlarge::Lanczos {
                lanczos_shrink_taps(source, out, index, (shrink_width, shift))
            } else if shifted && enlarge == Enlarge::Lanczos {
                lanczos_taps(source, out, index, shift)
            } else if shifted {
                covering_taps(source, out, index, shift)
            } else if source > out {
                // Output pixel `index` covers [index * source, (index + 1) * source) and source pixel j covers
                // [j * out, (j + 1) * out), both in units of 1 / (source * out) of the axis.
                let start = index * source;
                let end = start + source;
                let first = start / out;
                let past = end.div_ceil(out).min(source);
                let mut weights: Vec<i32> = (first..past)
                    .map(|j| {
                        let overlap = (end.min((j + 1) * out)).saturating_sub(start.max(j * out));
                        i32::try_from(overlap as u64 * ONE as u64 / source as u64).unwrap_or(0)
                    })
                    .collect();
                settle(&mut weights);
                Taps { first, weights }
            } else if source == out {
                Taps {
                    first: index,
                    weights: vec![ONE],
                }
            } else if enlarge == Enlarge::Lanczos {
                lanczos_taps(source, out, index, 0.0)
            } else {
                linear_taps(source, out, index)
            }
        })
        .collect()
}

/// Output pixel `index`'s centre in source pixels when the two axes' ends meet.
fn centre_of(source: usize, out: usize, index: usize) -> f64 {
    ((2 * index + 1) as f64 * source as f64 - out as f64) / (2.0 * out as f64)
}

/// M6.795: [`Enlarge::Linear`]'s weights of output pixel `index` with its centre `shift` source pixels further: made
/// smaller, the average of the source pixels that its width covers there; made larger (or kept), between the two
/// source pixels around its centre (what a pixel's width covers there). The source's ends repeated past them.
fn covering_taps(source: usize, out: usize, index: usize, shift: f64) -> Taps {
    let last = (source - 1) as i64;
    let centre = centre_of(source, out, index) + shift;
    let reach = (source as f64 / out as f64).max(1.0) / 2.0;
    let (from, to) = (centre - reach, centre + reach);
    // Source pixel j covers [j - 0.5, j + 0.5).
    let (low, high) = ((from + 0.5).floor() as i64, (to + 0.5).ceil() as i64 - 1);
    let overlaps = (low..=high.max(low)).map(|tap| {
        let overlap = (tap as f64 + 0.5).min(to) - (tap as f64 - 0.5).max(from);
        (tap, overlap.max(0.0))
    });
    folded(overlaps, (low.clamp(0, last), high.clamp(0, last)))
}

/// The weights of the source pixels `lowest` to `highest` from those of `taps` (source pixels past the two are theirs),
/// adding up to [`ONE`].
fn folded(taps: impl Iterator<Item = (i64, f64)>, (lowest, highest): (i64, i64)) -> Taps {
    let first = usize::try_from(lowest).unwrap_or(0);
    let count = usize::try_from(highest - lowest + 1).unwrap_or(1).max(1);
    let mut raw = vec![0.0f64; count];
    for (tap, weight) in taps {
        let at = tap.clamp(lowest, highest.max(lowest));
        if let Some(slot) = usize::try_from(at - lowest)
            .ok()
            .and_then(|i| raw.get_mut(i))
        {
            *slot += weight;
        }
    }
    let total: f64 = raw.iter().sum();
    let mut weights: Vec<i32> = raw
        .iter()
        .map(|weight| {
            if total.abs() > f64::EPSILON {
                (weight / total * f64::from(ONE)).round() as i32
            } else {
                0
            }
        })
        .collect();
    settle(&mut weights);
    Taps { first, weights }
}

/// Linear interpolation between the two source pixels around output pixel `index`'s centre, the ends held.
fn linear_taps(source: usize, out: usize, index: usize) -> Taps {
    let last = source - 1;
    // The output pixel's centre in source pixels: ((2 index + 1) source - out) / (2 out).
    let numerator = (2 * index + 1) * source;
    let denominator = 2 * out;
    if numerator < out {
        return Taps {
            first: 0,
            weights: vec![ONE],
        };
    }
    let at = numerator - out;
    let first = at / denominator;
    if first >= last {
        return Taps {
            first: last,
            weights: vec![ONE],
        };
    }
    let fraction =
        i32::try_from((at % denominator) as u64 * ONE as u64 / denominator as u64).unwrap_or(0);
    Taps {
        first,
        weights: vec![ONE - fraction, fraction],
    }
}

/// Lanczos-3 weights of output pixel `index` of `out` from `source` (fewer) pixels: its centre is at
/// ((2 index + 1) source - out) / (2 out) source pixels; the source pixels within three of it, those past the ends
/// folded onto the end pixels. `shift`: the centre that much further (M6.795).
fn lanczos_taps(source: usize, out: usize, index: usize, shift: f64) -> Taps {
    let last = (source - 1) as i64;
    let centre = centre_of(source, out, index) + shift;
    let nearest = centre.floor() as i64;
    let taps = nearest - LOBES + 1..=nearest + LOBES;
    let ends = (
        (nearest - LOBES + 1).clamp(0, last),
        (nearest + LOBES).clamp(0, last),
    );
    folded(taps.map(|tap| (tap, lanczos(centre - tap as f64))), ends)
}

/// M6.656: the weights of output pixel `index` of `out` from `source` (more) pixels: the three-lobed Lanczos kernel
/// stretched by the scale (`source / out`), so it reaches three output pixels each way and passes what the smaller
/// picture can hold, sharper than the area average (a 1080p picture made a DVD's, scaled back up and compared with
/// the 1080p one, came 6 to 8 VMAF points and 0.2 to 0.3 dB nearer at 4 and 7 Mbit/s; two lobes gained less); the
/// source's ends repeated past them. `width` stretches it by that times the scale instead (M6.767), at least by 1;
/// `shift`: the centre that much further (M6.795).
fn lanczos_shrink_taps(
    source: usize,
    out: usize,
    index: usize,
    (width, shift): (f64, f64),
) -> Taps {
    taps_around(
        source,
        centre_of(source, out, index) + shift,
        source as f64 / out as f64 * width,
    )
}

/// The weights of an output pixel whose centre is `centre` along an axis of `source` pixels (the first one's centre at
/// 0; anywhere, not only where [`axis_taps`] puts an output pixel: M6.801, a slide that pans and zooms): the three-lobed
/// Lanczos kernel stretched by `width` source pixels, at least by 1; the source's ends repeated past them.
pub fn taps_around(source: usize, centre: f64, width: f64) -> Taps {
    let last = source.saturating_sub(1) as i64;
    let ratio = width.max(1.0);
    let reach = LOBES as f64 * ratio;
    let low = (centre - reach).floor() as i64;
    let high = (centre + reach).ceil() as i64;
    folded(
        (low..=high).map(|tap| (tap, lanczos((centre - tap as f64) / ratio))),
        (low.clamp(0, last), high.clamp(0, last)),
    )
}

/// The three-lobed Lanczos kernel: sinc(x) sinc(x / 3) within three of 0.
pub fn lanczos(x: f64) -> f64 {
    let lobes = LOBES as f64;
    if x.abs() < 1e-9 {
        return 1.0;
    }
    if x.abs() >= lobes {
        return 0.0;
    }
    let pi_x = std::f64::consts::PI * x;
    lobes * pi_x.sin() * (pi_x / lobes).sin() / (pi_x * pi_x)
}

/// Makes `weights` add up to [`ONE`] exactly (what rounding down left goes to the largest).
pub fn settle(weights: &mut [i32]) {
    let total: i32 = weights.iter().sum();
    let largest = weights
        .iter()
        .enumerate()
        .max_by_key(|(_, weight)| **weight)
        .map(|(index, _)| index);
    if let Some(weight) = largest.and_then(|index| weights.get_mut(index)) {
        *weight = weight.saturating_add(ONE.saturating_sub(total));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing)]
    use super::{Enlarge, ONE, Taps, axis_taps, axis_taps_with};

    #[test]
    fn taps_cover_the_source_and_add_up() {
        // 1920 to 720 by the area filter: each output pixel covers 2 2/3 source pixels.
        let taps = axis_taps(1920, 720, Enlarge::Linear);
        assert_eq!(taps.len(), 720);
        assert!(
            taps.iter()
                .all(|tap| tap.weights.iter().sum::<i32>() == ONE)
        );
        assert_eq!(taps[0].first, 0);
        assert_eq!(taps[0].weights.len(), 3);
        assert_eq!(taps[719].first + taps[719].weights.len(), 1920);
        // Halving by the area filter: two source pixels each, half and half.
        assert_eq!(
            axis_taps(4, 2, Enlarge::Linear),
            [
                Taps {
                    first: 0,
                    weights: vec![ONE / 2, ONE / 2]
                },
                Taps {
                    first: 2,
                    weights: vec![ONE / 2, ONE / 2]
                }
            ]
        );
        // Kept: each pixel itself.
        assert!(
            axis_taps(5, 5, Enlarge::Lanczos)
                .iter()
                .enumerate()
                .all(|(index, tap)| tap.first == index && tap.weights == [ONE])
        );
        // Enlarged linearly (the chroma without "Use Maximum Render Quality"): between pixel centres, the ends held.
        let up = axis_taps(2, 4, Enlarge::Linear);
        assert_eq!(up[0].weights, [ONE]);
        // Output pixel 1's centre is a quarter of the way from source pixel 0 to 1.
        assert_eq!(
            (up[1].first, up[1].weights.clone()),
            (0, vec![3 * ONE / 4, ONE / 4])
        );
        assert_eq!(up[3].weights, [ONE]);
        // M6.648: enlarged, a Lanczos-3 kernel: up to six pixels around the output pixel's centre, adding up, with
        // negative lobes; the ends repeated past them (two source pixels: everything within them).
        let up = axis_taps(2, 4, Enlarge::Lanczos);
        assert!(up.iter().all(|tap| tap.weights.iter().sum::<i32>() == ONE));
        assert!(
            up.iter()
                .all(|tap| tap.first == 0 && tap.weights.len() == 2)
        );
        let up = axis_taps(720, 1920, Enlarge::Lanczos);
        assert!(up.iter().all(|tap| tap.weights.iter().sum::<i32>() == ONE));
        assert!(up.iter().all(|tap| tap.weights.len() <= 6));
        assert!(up[960].weights.iter().any(|weight| *weight < 0));
        // Output pixel 959's centre ((2 * 959 + 1) * 720 - 1920) / 3840 = 359.3125: weighed most on 359, then 360.
        let middle = &up[959];
        let at = |pixel: usize| middle.weights[pixel - middle.first];
        assert!(at(359) > at(360) && at(360) > 0 && at(358) < 0 && at(361) < 0);
        assert!(axis_taps(0, 4, Enlarge::Lanczos).is_empty());
    }

    /// M6.656: made smaller with the Lanczos kernel stretched by the scale: about six output pixels' worth of source
    /// pixels (16 for 1920 to 720), adding up, positive at the centre and negative in the first side lobes, the ends
    /// repeated past them; a flat line stays flat and a one-pixel stripe pattern (more than the smaller picture can
    /// hold) is nearly flat.
    #[test]
    fn a_picture_made_smaller_takes_the_stretched_kernel() {
        let taps = axis_taps(1920, 720, Enlarge::Lanczos);
        assert_eq!(taps.len(), 720);
        assert!(
            taps.iter()
                .all(|tap| tap.weights.iter().sum::<i32>() == ONE)
        );
        assert!(taps.iter().all(|tap| tap.weights.len() <= 18));
        let middle = &taps[360];
        assert!(middle.weights.len() >= 15, "{}", middle.weights.len());
        assert!(middle.weights.iter().any(|weight| *weight < 0));
        // Output pixel 360's centre: ((2 * 360 + 1) * 1920 - 720) / (2 * 720) = 960.83, nearest source pixel 961.
        let peak = middle.weights[961 - middle.first];
        assert!(middle.weights.iter().all(|weight| *weight <= peak));
        assert_eq!(taps[0].first, 0);
        assert_eq!(taps[719].first + taps[719].weights.len(), 1920);
        let apply = |line: &[i32]| -> Vec<f64> {
            taps.iter()
                .map(|tap| {
                    tap.weights
                        .iter()
                        .enumerate()
                        .map(|(offset, weight)| {
                            f64::from(line[tap.first + offset]) * f64::from(*weight)
                        })
                        .sum::<f64>()
                        / f64::from(ONE)
                })
                .collect()
        };
        assert!(
            apply(&[100; 1920])
                .iter()
                .all(|value| (value - 100.0).abs() < 0.01)
        );
        let stripes: Vec<i32> = (0..1920)
            .map(|x| if x % 2 == 0 { 255 } else { 0 })
            .collect();
        let shrunk = apply(&stripes);
        assert!(
            shrunk[20..700]
                .iter()
                .all(|value| (value - 127.5).abs() < 12.0)
        );
    }

    /// M6.767: the video conversions' kernel, stretched by 0.9 times the scale: fewer source pixels (about 15 for
    /// 1920 to 720), still adding up and flat on a flat line; detail the smaller picture can hold (a wave of three
    /// output pixels) keeps more of its contrast than through the kernel stretched by the whole scale; never
    /// narrower than the source's own pixels; 1.0 is [`axis_taps`].
    #[test]
    fn the_video_kernel_is_a_little_narrower() {
        let wide = axis_taps(1920, 720, Enlarge::Lanczos);
        let narrow = axis_taps_with(1920, 720, Enlarge::Lanczos, 0.9);
        assert_eq!(axis_taps_with(1920, 720, Enlarge::Lanczos, 1.0), wide);
        assert_eq!(narrow.len(), 720);
        assert!(
            narrow
                .iter()
                .all(|tap| tap.weights.iter().sum::<i32>() == ONE)
        );
        assert!(narrow[360].weights.len() < wide[360].weights.len());
        assert!(
            narrow[360].weights.len() >= 13,
            "{}",
            narrow[360].weights.len()
        );
        let apply = |taps: &[Taps], line: &[f64]| -> Vec<f64> {
            taps.iter()
                .map(|tap| {
                    tap.weights
                        .iter()
                        .enumerate()
                        .map(|(offset, weight)| line[tap.first + offset] * f64::from(*weight))
                        .sum::<f64>()
                        / f64::from(ONE)
                })
                .collect()
        };
        assert!(
            apply(&narrow, &[100.0; 1920])
                .iter()
                .all(|value| (value - 100.0).abs() < 0.01)
        );
        // A wave of eight source pixels: three output pixels, under the smaller picture's limit of two.
        let wave: Vec<f64> = (0..1920)
            .map(|x| 128.0 + 100.0 * (std::f64::consts::TAU * x as f64 / 8.0).sin())
            .collect();
        let swing = |values: &[f64]| {
            let middle = &values[20..700];
            middle.iter().copied().fold(f64::MIN, f64::max)
                - middle.iter().copied().fold(f64::MAX, f64::min)
        };
        let (kept_wide, kept_narrow) = (swing(&apply(&wide, &wave)), swing(&apply(&narrow, &wave)));
        assert!(kept_narrow > kept_wide + 2.0, "{kept_narrow} {kept_wide}");
        // Barely smaller and stretched by less than one: the kernel of the source's own pixels.
        assert_eq!(
            axis_taps_with(1000, 900, Enlarge::Lanczos, 0.5),
            axis_taps_with(1000, 900, Enlarge::Lanczos, 0.9)
        );
    }
}
