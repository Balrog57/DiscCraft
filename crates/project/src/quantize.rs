//! Bringing many colours down to a few: a Blu-ray menu page, a PGS subtitle and a PSD button's subpicture layers in
//! their own colours (M6.335) have 255 palette entries at most.

use std::collections::{BTreeMap, HashMap};

/// A colour as it is seen: each channel times its opacity, and the opacity (0 to 255 each).
type Seen = [f32; 4];

fn seen(color: [u8; 4]) -> Seen {
    let [r, g, b, a] = color.map(f32::from);
    [r * a / 255.0, g * a / 255.0, b * a / 255.0, a]
}

/// [`seen`] the other way: straight RGBA, at least faintly there.
fn straight(seen: Seen) -> [u8; 4] {
    // `as` after clamping to a byte's range.
    let byte = |value: f32| value.round().clamp(0.0, 255.0) as u8;
    let [r, g, b, a] = seen;
    let alpha = a.max(1.0);
    let channel = |value: f32| byte(value * 255.0 / alpha);
    [channel(r), channel(g), channel(b), byte(alpha)]
}

/// How far apart two colours look: the squared differences over black and over white added up, so a faint colour's
/// hue counts for little.
fn distance(one: &Seen, other: &Seen) -> f32 {
    let alpha = one[3] - other[3];
    let mut sum = 0.0;
    for channel in 0..3 {
        let over_black = one[channel] - other[channel];
        let over_white = over_black - alpha;
        sum += over_black * over_black + over_white * over_white;
    }
    sum
}

/// The entry of `palette` that looks most like `color`: its index and its [`distance`].
fn nearest(palette: &[Seen], color: &Seen) -> (usize, f32) {
    palette
        .iter()
        .enumerate()
        .map(|(index, entry)| (index, distance(entry, color)))
        .fold(
            (0, f32::MAX),
            |best, found| {
                if found.1 < best.1 { found } else { best }
            },
        )
}

/// Colours that count together: where they lie, and how many pixels have them.
#[derive(Clone, Copy)]
struct Point {
    at: Seen,
    pixels: f64,
}

/// The mean of `points`, and how far they lie from it along each of the four axes (the squared distances added up).
fn spread(points: &[Point]) -> ([f64; 4], [f64; 4]) {
    let mut total = 0.0_f64;
    let (mut sums, mut squares) = ([0.0_f64; 4], [0.0_f64; 4]);
    for point in points {
        total += point.pixels;
        for (axis, value) in point.at.iter().enumerate() {
            let value = f64::from(*value);
            sums[axis] += value * point.pixels;
            squares[axis] += value * value * point.pixels;
        }
    }
    let total = total.max(1.0);
    let mean = sums.map(|sum| sum / total);
    let mut error = [0.0; 4];
    for axis in 0..4 {
        error[axis] = (squares[axis] - mean[axis] * mean[axis] * total).max(0.0);
    }
    (mean, error)
}

/// A group of points that will be one palette entry.
struct Group {
    points: Vec<Point>,
    mean: [f64; 4],
    error: [f64; 4],
}

impl Group {
    fn new(points: Vec<Point>) -> Self {
        let (mean, error) = spread(&points);
        Self {
            points,
            mean,
            error,
        }
    }

    /// The group as two, parted at its mean along the axis it spreads most on. `None` for points all in one place.
    fn split(self) -> Result<(Self, Self), Self> {
        let axis = (0..4).fold(0, |best, axis| {
            if self.error[axis] > self.error[best] {
                axis
            } else {
                best
            }
        });
        let middle = self.mean[axis];
        let (low, high): (Vec<Point>, Vec<Point>) = self
            .points
            .iter()
            .partition(|point| f64::from(point.at[axis]) <= middle);
        if low.is_empty() || high.is_empty() {
            return Err(self);
        }
        Ok((Self::new(low), Self::new(high)))
    }
}

/// The rounds in which the groups settle (k-means): after some eight the entries hardly move.
const ROUNDS: usize = 8;

/// Brings `colors` (each a straight-alpha RGBA colour with how many pixels have it) down to at most `max` colours
/// (at least 1): the palette, and for each colour of `colors` the index of the palette colour it becomes, the one that
/// looks most like it. Colours that already fit are kept as they are, in their order.
///
/// M6.818: the group of colours farthest from its mean is split there until there are `max`, and then every colour goes to
/// the nearest mean and the means are taken again, a few times (k-means). Before, the group with the widest range was
/// split at its median, whose entries went to colours few pixels had.
pub fn reduce_colors(colors: &[([u8; 4], u64)], max: usize) -> (Vec<[u8; 4]>, Vec<usize>) {
    let max = max.max(1);
    if colors.len() <= max {
        return (
            colors.iter().map(|(color, _)| *color).collect(),
            (0..colors.len()).collect(),
        );
    }
    // Colours that share the high bits of what is seen of them count as one, so a photograph's hundred thousand are some
    // thousands.
    let mut cells: BTreeMap<[u8; 4], ([f64; 4], f64)> = BTreeMap::new();
    for (color, count) in colors {
        let at = seen(*color);
        let pixels = (*count).max(1) as f64;
        let (sums, total) = cells.entry(at.map(|value| value as u8 >> 2)).or_default();
        for (sum, value) in sums.iter_mut().zip(at) {
            *sum += f64::from(value) * pixels;
        }
        *total += pixels;
    }
    let points: Vec<Point> = cells
        .into_values()
        .map(|(sums, pixels)| Point {
            at: sums.map(|sum| (sum / pixels) as f32),
            pixels,
        })
        .collect();
    let mut groups = vec![Group::new(points.clone())];
    let mut whole: Vec<Group> = Vec::new();
    while groups.len() + whole.len() < max {
        let Some((index, _)) = groups
            .iter()
            .enumerate()
            .map(|(index, group)| (index, group.error.iter().sum::<f64>()))
            .max_by(|a, b| a.1.total_cmp(&b.1))
        else {
            break;
        };
        match groups.swap_remove(index).split() {
            Ok((low, high)) => groups.extend([low, high]),
            Err(one) => whole.push(one),
        }
    }
    let mut means: Vec<Seen> = groups
        .iter()
        .chain(&whole)
        .map(|group| group.mean.map(|value| value as f32))
        .collect();
    for _ in 0..ROUNDS {
        let mut sums = vec![([0.0_f64; 4], 0.0_f64); means.len()];
        for point in &points {
            let (index, _) = nearest(&means, &point.at);
            if let Some((sum, total)) = sums.get_mut(index) {
                for (sum, value) in sum.iter_mut().zip(point.at) {
                    *sum += f64::from(value) * point.pixels;
                }
                *total += point.pixels;
            }
        }
        for (mean, (sum, total)) in means.iter_mut().zip(sums) {
            if total > 0.0 {
                *mean = sum.map(|value| (value / total) as f32);
            }
        }
    }
    let palette: Vec<[u8; 4]> = means.into_iter().map(straight).collect();
    let entries: Vec<Seen> = palette.iter().copied().map(seen).collect();
    let mapping = colors
        .iter()
        .map(|(color, _)| nearest(&entries, &seen(*color)).0)
        .collect();
    (palette, mapping)
}

/// An error smaller than this in every channel (of 255) is not handed on: flat parts stay flat.
const LEAST_ERROR: f32 = 1.5;

/// Straight RGBA pixels, rows of `width`, in the colours of `palette`: each pixel's index, `None` for a transparent one.
/// What a pixel's entry is off is handed on to the ones beside and below it (error diffusion, Floyd and Steinberg,
/// every second row from the right), so a gradient or a photograph does not fall into bands of one colour (M6.818).
pub fn diffuse_colors(rgba: &[u8], width: usize, palette: &[[u8; 4]]) -> Vec<Option<usize>> {
    let pixels = rgba.as_chunks::<4>().0;
    let entries: Vec<Seen> = palette.iter().copied().map(seen).collect();
    let exact: HashMap<[u8; 4], usize> = palette
        .iter()
        .enumerate()
        .map(|(index, color)| (*color, index))
        .collect();
    if width == 0 || entries.is_empty() {
        return vec![None; pixels.len()];
    }
    // The nearest entry of a colour, by the colour's high bits: what is off is handed on all the same.
    let mut known: HashMap<[u8; 4], usize> = HashMap::new();
    let mut out = vec![None; pixels.len()];
    // The errors handed to this row and to the next, with a pixel more at either end.
    let mut here = vec![[0.0_f32; 4]; width + 2];
    let mut below = here.clone();
    for (row, (line, out)) in pixels.chunks(width).zip(out.chunks_mut(width)).enumerate() {
        let back = row % 2 == 1;
        for step in 0..line.len() {
            let x = if back { line.len() - 1 - step } else { step };
            let (Some(&color), Some(out)) = (line.get(x), out.get_mut(x)) else {
                continue;
            };
            if color[3] == 0 {
                continue;
            }
            let error = here.get(x + 1).copied().unwrap_or_default();
            let own = seen(color);
            if error == [0.0; 4]
                && let Some(index) = exact.get(&color)
            {
                *out = Some(*index);
                continue;
            }
            let mut wanted = own;
            for (value, error) in wanted.iter_mut().zip(error) {
                *value = (*value + error).clamp(0.0, 255.0);
            }
            let index = *known
                .entry(wanted.map(|value| value as u8 >> 1))
                .or_insert_with(|| nearest(&entries, &wanted).0);
            *out = Some(index);
            let entry = entries.get(index).copied().unwrap_or(wanted);
            let mut off = [0.0_f32; 4];
            for ((off, wanted), entry) in off.iter_mut().zip(wanted).zip(entry) {
                *off = wanted - entry;
            }
            if off.iter().all(|value| value.abs() < LEAST_ERROR) {
                continue;
            }
            let (ahead, behind) = if back { (x, x + 2) } else { (x + 2, x) };
            for (next_row, at, share) in [
                (false, ahead, 7.0),
                (true, behind, 3.0),
                (true, x + 1, 5.0),
                (true, ahead, 1.0),
            ] {
                let row = if next_row { &mut below } else { &mut here };
                if let Some(slot) = row.get_mut(at) {
                    for (slot, off) in slot.iter_mut().zip(off) {
                        *slot += off * share / 16.0;
                    }
                }
            }
        }
        std::mem::swap(&mut here, &mut below);
        below.fill([0.0; 4]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{diffuse_colors, reduce_colors};

    #[test]
    fn few_colours_are_kept_and_many_are_brought_down() {
        let few = [([255, 0, 0, 255], 4), ([0, 0, 255, 128], 1)];
        let (palette, mapping) = reduce_colors(&few, 255);
        assert_eq!(palette, vec![[255, 0, 0, 255], [0, 0, 255, 128]]);
        assert_eq!(mapping, vec![0, 1]);

        // A grey ramp of 256 colours into 4: each colour goes to the nearest quarter.
        let ramp: Vec<([u8; 4], u64)> = (0..=255_u8).map(|v| ([v, v, v, 255], 1)).collect();
        let (palette, mapping) = reduce_colors(&ramp, 4);
        assert_eq!(palette.len(), 4);
        assert_eq!(mapping.len(), 256);
        for (value, index) in mapping.iter().enumerate() {
            let grey = palette.get(*index).map_or(0, |colour| colour[0]);
            assert!(
                usize::from(grey).abs_diff(value) <= 32,
                "{value} became {grey}"
            );
        }
        // Many pixels of one colour keep it close.
        let mut weighted = ramp.clone();
        if let Some(entry) = weighted.get_mut(10) {
            entry.1 = 100_000;
        }
        let (palette, mapping) = reduce_colors(&weighted, 2);
        let ten = mapping.get(10).and_then(|index| palette.get(*index));
        assert!(ten.is_some_and(|colour| colour[0] <= 12), "{ten:?}");
        // Nothing asked for: one colour.
        assert_eq!(reduce_colors(&ramp, 0).0.len(), 1);
    }

    /// M6.818: a smooth picture in few colours: seen from a step away (four pixels together), its shades are near those
    /// it had, where the nearest colours alone make bands; a flat part stays flat, and a clear pixel clear.
    #[test]
    fn diffused_colours_keep_the_shades_between_them() {
        let (width, height) = (256_usize, 64_usize);
        let shade = |x: usize| u8::try_from(x / 2 + 60).unwrap_or(255);
        let mut rgba = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let pixel = match y {
                    0..48 => [shade(x), shade(x) / 2, 200, 255],
                    48..56 => [10, 20, 30, 128],
                    _ => [0; 4],
                };
                rgba.extend_from_slice(&pixel);
            }
        }
        let mut counts = std::collections::BTreeMap::new();
        for pixel in rgba.as_chunks::<4>().0.iter().filter(|pixel| pixel[3] > 0) {
            *counts.entry(*pixel).or_insert(0_u64) += 1;
        }
        let found: Vec<_> = counts.into_iter().collect();
        let (palette, mapping) = reduce_colors(&found, 9);
        assert_eq!(palette.len(), 9);
        let nearest: std::collections::HashMap<[u8; 4], usize> = found
            .iter()
            .zip(mapping)
            .map(|((colour, _), index)| (*colour, index))
            .collect();
        let diffused = diffuse_colors(&rgba, width, &palette);
        let red = |index: Option<usize>| {
            index
                .and_then(|index| palette.get(index))
                .map_or(0.0, |colour| f64::from(colour[0]))
        };
        // The largest difference of a block of 8 x 8 pixels' mean from the picture's (not at the ends, whose shades lie
        // outside the palette's).
        let off = |red_of: &dyn Fn(usize) -> f64| {
            let mut worst = 0.0_f64;
            for top in (0..48).step_by(8) {
                for left in (32..width - 32).step_by(8) {
                    let mut sum = 0.0;
                    for y in top..top + 8 {
                        for x in left..left + 8 {
                            sum += red_of(y * width + x) - f64::from(shade(x));
                        }
                    }
                    worst = worst.max((sum / 64.0).abs());
                }
            }
            worst
        };
        let bands = off(&|at| {
            let pixel = rgba.as_chunks::<4>().0.get(at).copied().unwrap_or_default();
            red(nearest.get(&pixel).copied())
        });
        let smooth = off(&|at| red(diffused.get(at).copied().flatten()));
        assert!(bands > 4.0, "{bands}");
        assert!(smooth < 2.5, "{smooth}");
        // The flat part: below the rows the gradient's error reaches.
        let flat = diffused.get(52 * width..56 * width).unwrap_or_default();
        let first = flat.first().copied().flatten();
        assert_eq!(
            first.and_then(|index| palette.get(index)),
            Some(&[10, 20, 30, 128])
        );
        assert!(flat.iter().all(|index| *index == first));
        assert!(
            diffused
                .get(56 * width..)
                .unwrap_or_default()
                .iter()
                .all(Option::is_none)
        );
    }
}
