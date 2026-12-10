//! How many B pictures the next reference picture comes after (M6.647): fast motion predicts poorly across two or
//! three pictures, so fewer B pictures pay there, while a slow scene gains from more. Each choice for the frames
//! that wait is costed on small copies of their luma: the motion-compensated error of each P picture from the
//! reference before it, and of each B picture from the better of its two references or their average, the B
//! pictures' error weighed less (they are quantised coarser and nothing is predicted from them). The cheapest
//! choice wins; the decision depends on the source pictures only, so both passes of a two-pass encode take the same.

use std::collections::HashMap;

use rayon::prelude::*;

use crate::Frame420;

/// The small copies are at most this wide (a DVD's halved, an HD picture's quartered).
const SMALL_WIDTH: usize = 480;

/// Block side in the small copies.
const BLOCK: usize = 8;

/// A B picture's error counts this much of a P picture's. Measured on natural pictures (M6.647): 0.5 and 0.6 kept
/// two B pictures everywhere; 0.7 to 0.85 gained 0.1 to 0.2 dB on DVDs and Blu-ray MPEG-2, best at 0.8 overall;
/// 0.9 took too few B pictures in slow scenes. M6.659: with open GOPs and the B pictures' vectors refined together
/// (better B pictures), 0.75 (VMAF 0.05 to 0.3 higher on DVDs than 0.8; 0.7 lower again).
const B_WEIGHT: f64 = 0.75;

/// The motion search reaches this many small pixels a picture of distance, up to [`MOST_REACH`].
const REACH_PER_PICTURE: i32 = 4;
const MOST_REACH: i32 = 16;

/// The luma of a frame scaled down by a whole factor (each sample the mean of the factor-by-factor square), with
/// each block's cost coded on its own (its samples' distance from their mean).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Small {
    width: usize,
    height: usize,
    luma: Vec<u8>,
    intra: Vec<u32>,
}

impl Small {
    pub(crate) fn of(frame: &Frame420) -> Self {
        let (width, height) = (usize::from(frame.width), usize::from(frame.height));
        let factor = width.div_ceil(SMALL_WIDTH).max(1);
        let (small_width, small_height) = (width / factor, height / factor);
        let area = (factor * factor) as u32;
        let mut luma = Vec::with_capacity(small_width * small_height);
        for row in 0..small_height {
            for col in 0..small_width {
                let mut sum = 0u32;
                for y in row * factor..(row + 1) * factor {
                    let start = y * width + col * factor;
                    if let Some(samples) = frame.y.get(start..start + factor) {
                        sum += samples.iter().map(|&v| u32::from(v)).sum::<u32>();
                    }
                }
                luma.push(u8::try_from((sum + area / 2) / area).unwrap_or(u8::MAX));
            }
        }
        let mut small = Self {
            width: small_width,
            height: small_height,
            luma,
            intra: Vec::new(),
        };
        small.intra = small.blocks().map(|at| small.intra_at(at)).collect();
        small
    }

    fn sample(&self, x: i32, y: i32) -> u8 {
        let x = usize::try_from(x.max(0))
            .unwrap_or(0)
            .min(self.width.saturating_sub(1));
        let y = usize::try_from(y.max(0))
            .unwrap_or(0)
            .min(self.height.saturating_sub(1));
        self.luma.get(y * self.width + x).copied().unwrap_or(0)
    }

    /// The block's row `row` at `(x, y)`, when the whole block is inside the picture.
    fn row(&self, (x, y): (i32, i32), row: usize) -> Option<&[u8]> {
        let (x, y) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
        if x + BLOCK > self.width || y + BLOCK > self.height {
            return None;
        }
        let start = (y + row) * self.width + x;
        self.luma.get(start..start + BLOCK)
    }

    fn blocks(&self) -> impl Iterator<Item = (i32, i32)> + use<> {
        let (cols, rows) = (self.width / BLOCK, self.height / BLOCK);
        (0..rows).flat_map(move |row| {
            (0..cols).map(move |col| {
                (
                    i32::try_from(col * BLOCK).unwrap_or(0),
                    i32::try_from(row * BLOCK).unwrap_or(0),
                )
            })
        })
    }

    /// Whether the block at `at` is off the picture's edges: what comes into a picture at its edges (a pan's new
    /// side) is coded the same whatever the pictures' types, and predicting it across more pictures only measures
    /// how far the edge's samples drift from it.
    fn inner(&self, (x, y): (i32, i32)) -> bool {
        let (x, y) = (
            usize::try_from(x).unwrap_or(0),
            usize::try_from(y).unwrap_or(0),
        );
        x >= BLOCK && y >= BLOCK && x + 2 * BLOCK <= self.width && y + 2 * BLOCK <= self.height
    }

    fn intra_at(&self, at: (i32, i32)) -> u32 {
        let rows: Vec<&[u8]> = (0..BLOCK).filter_map(|row| self.row(at, row)).collect();
        let sum: u32 = rows
            .iter()
            .flat_map(|row| row.iter())
            .map(|&v| u32::from(v))
            .sum();
        let mean = sum / (BLOCK * BLOCK) as u32;
        rows.iter()
            .flat_map(|row| row.iter())
            .map(|&v| u32::from(v).abs_diff(mean))
            .sum()
    }
}

/// The block at `at` of `current` against `reference` moved by `vector`: its sum of absolute differences.
fn sad(current: &Small, reference: &Small, at: (i32, i32), vector: (i32, i32)) -> u32 {
    let moved = (at.0 + vector.0, at.1 + vector.1);
    if reference.row(moved, 0).is_some() {
        return (0..BLOCK)
            .map(
                |row| match (current.row(at, row), reference.row(moved, row)) {
                    (Some(a), Some(b)) => a
                        .iter()
                        .zip(b)
                        .map(|(&a, &b)| u32::from(a.abs_diff(b)))
                        .sum(),
                    _ => 0,
                },
            )
            .sum();
    }
    let mut total = 0u32;
    for dy in 0..BLOCK as i32 {
        for dx in 0..BLOCK as i32 {
            let (x, y) = (at.0 + dx, at.1 + dy);
            let a = current.sample(x, y);
            let b = reference.sample(x + vector.0, y + vector.1);
            total += u32::from(a.abs_diff(b));
        }
    }
    total
}

/// The block's error against the average of two references at their vectors.
fn sad_both(
    current: &Small,
    (past, future): (&Small, &Small),
    at: (i32, i32),
    (forward, backward): ((i32, i32), (i32, i32)),
) -> u32 {
    let from_past = (at.0 + forward.0, at.1 + forward.1);
    let from_future = (at.0 + backward.0, at.1 + backward.1);
    if past.row(from_past, 0).is_some() && future.row(from_future, 0).is_some() {
        return (0..BLOCK)
            .map(|row| {
                match (
                    current.row(at, row),
                    past.row(from_past, row),
                    future.row(from_future, row),
                ) {
                    (Some(c), Some(a), Some(b)) => c
                        .iter()
                        .zip(a.iter().zip(b))
                        .map(|(&c, (&a, &b))| {
                            u32::from(c).abs_diff((u32::from(a) + u32::from(b)).div_ceil(2))
                        })
                        .sum(),
                    _ => 0,
                }
            })
            .sum();
    }
    let mut total = 0u32;
    for dy in 0..BLOCK as i32 {
        for dx in 0..BLOCK as i32 {
            let (x, y) = (at.0 + dx, at.1 + dy);
            let a = u32::from(past.sample(x + forward.0, y + forward.1));
            let b = u32::from(future.sample(x + backward.0, y + backward.1));
            total += u32::from(current.sample(x, y)).abs_diff((a + b).div_ceil(2));
        }
    }
    total
}

/// Each block's best vector and its error.
type Motion = Vec<((i32, i32), u32)>;

/// Each block's best vector from `reference` and its error: a diamond search from no motion and the block before's
/// vector, within `reach`.
fn motion(current: &Small, reference: &Small, reach: i32) -> Motion {
    const DIAMOND: [(i32, i32); 4] = [(0, -1), (0, 1), (-1, 0), (1, 0)];
    let mut found = Vec::new();
    let mut before = (0, 0);
    for at in current.blocks() {
        let mut best = ((0, 0), sad(current, reference, at, (0, 0)));
        if before != (0, 0) {
            let cost = sad(current, reference, at, before);
            if cost < best.1 {
                best = (before, cost);
            }
        }
        for _ in 0..2 * reach {
            let centre = best;
            for (ox, oy) in DIAMOND {
                let vector = (centre.0.0 + ox, centre.0.1 + oy);
                if vector.0.abs() > reach || vector.1.abs() > reach {
                    continue;
                }
                let cost = sad(current, reference, at, vector);
                if cost < best.1 {
                    best = (vector, cost);
                }
            }
            if best == centre {
                break;
            }
        }
        before = best.0;
        found.push(best);
    }
    found
}

fn reach(distance: usize) -> i32 {
    (REACH_PER_PICTURE * i32::try_from(distance).unwrap_or(i32::MAX)).min(MOST_REACH)
}

/// The pictures of a decision: the reference (0) and the frames that wait (1 on), with the motion searches the
/// choices need, each done once.
struct Searches<'a> {
    pictures: Vec<&'a Small>,
    found: HashMap<(usize, usize), Motion>,
}

impl Searches<'_> {
    fn motion(&self, current: usize, reference: usize) -> Option<&Motion> {
        self.found.get(&(current, reference))
    }

    /// A P picture's cost: each block's error from its reference, or its own when that is less.
    fn p_cost(&self, current: usize, reference: usize) -> f64 {
        let (Some(picture), Some(found)) =
            (self.pictures.get(current), self.motion(current, reference))
        else {
            return f64::INFINITY;
        };
        found
            .iter()
            .zip(picture.blocks().zip(&picture.intra))
            .filter(|(_, (at, _))| picture.inner(*at))
            .map(|((_, error), (_, intra))| f64::from((*error).min(*intra)))
            .sum()
    }

    /// A B picture's cost between `past` and `future`.
    fn b_cost(&self, current: usize, (past, future): (usize, usize)) -> f64 {
        let (Some(picture), Some(before), Some(after)) = (
            self.pictures.get(current),
            self.pictures.get(past),
            self.pictures.get(future),
        ) else {
            return f64::INFINITY;
        };
        let (Some(forward), Some(backward)) =
            (self.motion(current, past), self.motion(current, future))
        else {
            return f64::INFINITY;
        };
        forward
            .iter()
            .zip(backward)
            .zip(picture.blocks().zip(&picture.intra))
            .filter(|(_, (at, _))| picture.inner(*at))
            .map(
                |((&(f, forward_error), &(b, backward_error)), (at, &intra))| {
                    let least = forward_error.min(backward_error).min(intra);
                    // The average only when it might beat the better reference.
                    let both = if least > 0 {
                        sad_both(picture, (before, after), at, (f, b))
                    } else {
                        least
                    };
                    f64::from(least.min(both))
                },
            )
            .sum()
    }

    /// The cost of `count` B pictures and then a P picture, then the rest of the waiting frames as P pictures.
    fn choice_cost(&self, count: usize) -> f64 {
        let anchor = count + 1;
        let mut cost = self.p_cost(anchor, 0);
        for picture in 1..anchor {
            cost += B_WEIGHT * self.b_cost(picture, (0, anchor));
        }
        for picture in anchor + 1..self.pictures.len() {
            cost += self.p_cost(picture, picture - 1);
        }
        cost
    }
}

/// The (current, reference) pairs [`Searches::choice_cost`] of `count` B pictures in `pictures` pictures needs.
fn pairs(count: usize, pictures: usize) -> Vec<(usize, usize)> {
    let anchor = count + 1;
    let mut needed = vec![(anchor, 0)];
    for picture in 1..anchor {
        needed.extend([(picture, 0), (picture, anchor)]);
    }
    needed.extend((anchor + 1..pictures).map(|picture| (picture, picture - 1)));
    needed
}

/// How many of `waiting` (in display order, after the reference `reference`) to code as B pictures before the next
/// P picture: the choice of 0 to `waiting.len() - 1` whose pictures, each choice's P picture and then the rest as P
/// pictures, cost the least. Ties go to more B pictures.
#[cfg(test)]
pub(crate) fn b_pictures(reference: &Small, waiting: &[&Small]) -> usize {
    plan(reference, waiting).0
}

/// How many of `waiting` (in display order, after the reference `reference`) to code as B pictures before the next
/// P picture: the choice of 0 to `waiting.len() - 1` whose pictures, each choice's P picture and then the rest as P
/// pictures, cost the least (ties go to more B pictures). With it, what each picture of the chosen group costs as it
/// is coded (M6.740), in display order: its B pictures' error from their references, then its P picture's.
pub(crate) fn plan(reference: &Small, waiting: &[&Small]) -> (usize, Vec<f64>) {
    let most = waiting.len().saturating_sub(1);
    let pictures: Vec<&Small> = std::iter::once(reference)
        .chain(waiting.iter().copied())
        .collect();
    let mut needed: Vec<(usize, usize)> = (0..=most)
        .flat_map(|count| pairs(count, pictures.len()))
        .collect();
    needed.sort_unstable();
    needed.dedup();
    let found = needed
        .into_par_iter()
        .filter_map(|(current, reference)| {
            let (picture, from) = (pictures.get(current)?, pictures.get(reference)?);
            let found = motion(picture, from, reach(current.abs_diff(reference)));
            Some(((current, reference), found))
        })
        .collect();
    let searches = Searches { pictures, found };
    let mut best = (most, f64::INFINITY);
    for count in (0..=most).rev() {
        let cost = searches.choice_cost(count);
        if cost < best.1 {
            best = (count, cost);
        }
    }
    let count = best.0;
    let anchor = count + 1;
    let costs = (1..anchor)
        .map(|picture| searches.b_cost(picture, (0, anchor)))
        .chain(std::iter::once(searches.p_cost(anchor, 0)))
        .collect();
    (count, costs)
}

/// M6.740: what each of `pictures` costs as a B picture between `past` and `future` (an open GOP's leading B pictures,
/// between the GOP before's last reference picture and the GOP's I picture).
pub(crate) fn b_costs(past: &Small, future: &Small, pictures: &[&Small]) -> Vec<f64> {
    let mut all: Vec<&Small> = vec![past];
    all.extend(pictures.iter().copied());
    all.push(future);
    let anchor = all.len() - 1;
    let needed: Vec<(usize, usize)> = (1..anchor)
        .flat_map(|picture| [(picture, 0), (picture, anchor)])
        .collect();
    let found = needed
        .into_par_iter()
        .filter_map(|(current, reference)| {
            let (picture, from) = (all.get(current)?, all.get(reference)?);
            let found = motion(picture, from, reach(current.abs_diff(reference)));
            Some(((current, reference), found))
        })
        .collect();
    let searches = Searches {
        pictures: all,
        found,
    };
    (1..anchor)
        .map(|picture| searches.b_cost(picture, (0, anchor)))
        .collect()
}

impl Small {
    /// M6.740: the picture's cost coded on its own (an I picture's): its inner blocks' distance from their means.
    pub(crate) fn intra_cost(&self) -> f64 {
        self.blocks()
            .zip(&self.intra)
            .filter(|(at, _)| self.inner(*at))
            .map(|(_, &intra)| f64::from(intra))
            .sum()
    }

    /// M6.741: the picture's cost predicted from `previous`, the frame before it (a P picture's one frame from its
    /// reference): each inner block's error at its best vector, or its own cost when that is less. A picture of
    /// another size than `previous` costs as on its own.
    pub(crate) fn inter_cost(&self, previous: &Small) -> f64 {
        if (self.width, self.height) != (previous.width, previous.height) {
            return self.intra_cost();
        }
        let searches = Searches {
            pictures: vec![previous, self],
            found: HashMap::from([((1, 0), motion(self, previous, reach(1)))]),
        };
        searches.p_cost(1, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::{Small, b_costs, b_pictures, plan};
    use crate::Frame420;

    /// A smoothly textured picture moved `shift` pixels to the right.
    fn moved(shift: usize) -> Frame420 {
        let (w, h) = (720usize, 480usize);
        let texture = |x: f64, y: f64| -> u8 {
            let v =
                128.0 + 50.0 * (x / 13.0).sin() * (y / 17.0).cos() + 30.0 * ((x + y) / 7.0).sin();
            v.round().clamp(16.0, 235.0) as u8
        };
        let y = (0..h)
            .flat_map(|row| (0..w).map(move |col| texture(col as f64 - shift as f64, row as f64)))
            .collect();
        Frame420 {
            width: w as u16,
            height: h as u16,
            y,
            cb: vec![128; w * h / 4],
            cr: vec![128; w * h / 4],
        }
    }

    #[test]
    fn the_small_copy_is_the_mean_of_its_squares() {
        let frame = Frame420 {
            width: 1920,
            height: 1080,
            y: (0..1920 * 1080)
                .map(|i| ((i % 1920) / 4 % 256) as u8)
                .collect(),
            cb: vec![128; 960 * 540],
            cr: vec![128; 960 * 540],
        };
        let small = Small::of(&frame);
        assert_eq!((small.width, small.height), (480, 270));
        assert_eq!(small.luma.get(3), Some(&3));
        assert_eq!(small.intra.len(), 60 * 33);
    }

    /// The smooth texture zoomed in by `scale` about the picture's centre.
    fn zoomed(scale: f64) -> Frame420 {
        let (w, h) = (720usize, 480usize);
        let y = (0..h)
            .flat_map(|row| {
                (0..w).map(move |col| {
                    let x = (col as f64 - 360.0) / scale;
                    let y = (row as f64 - 240.0) / scale;
                    let v = 128.0
                        + 50.0 * (x / 13.0).sin() * (y / 17.0).cos()
                        + 30.0 * ((x + y) / 7.0).sin();
                    v.round().clamp(16.0, 235.0) as u8
                })
            })
            .collect();
        Frame420 {
            width: w as u16,
            height: h as u16,
            y,
            cb: vec![128; w * h / 4],
            cr: vec![128; w * h / 4],
        }
    }

    #[test]
    fn a_fast_zoom_takes_fewer_b_pictures() {
        // 4 % a picture: a block's error grows with the distance faster than B pictures save.
        let frames: Vec<Small> = (0..4)
            .map(|t| Small::of(&zoomed(1.04f64.powi(t))))
            .collect();
        let waiting: Vec<&Small> = frames.iter().skip(1).collect();
        assert!(b_pictures(&frames[0], &waiting) < 2);
    }

    #[test]
    fn a_still_or_slow_scene_takes_two_b_pictures() {
        for step in [0, 2] {
            let frames: Vec<Small> = (0..4).map(|t| Small::of(&moved(t * step))).collect();
            let waiting: Vec<&Small> = frames.iter().skip(1).collect();
            assert_eq!(b_pictures(&frames[0], &waiting), 2, "{step} px a picture");
        }
    }

    /// M6.740: the costs the rate control foretells pictures by: the chosen group's (its B pictures', then its P
    /// picture's), an open GOP's leading B pictures' and an I picture's, more for a picture that changes or has more
    /// detail.
    #[test]
    fn the_costs_grow_with_the_change_and_the_detail() {
        let still: Vec<Small> = (0..4).map(|_| Small::of(&moved(0))).collect();
        let zoom: Vec<Small> = (0..4)
            .map(|t| Small::of(&zoomed(1.04f64.powi(t))))
            .collect();
        let group = |frames: &[Small]| {
            let waiting: Vec<&Small> = frames.iter().skip(1).collect();
            plan(&frames[0], &waiting)
        };
        let (count, quiet) = group(&still);
        assert_eq!(quiet.len(), count + 1);
        let (count, busy) = group(&zoom);
        assert_eq!(busy.len(), count + 1);
        let last = |costs: &[f64]| costs.last().copied().unwrap_or(f64::NAN);
        assert!(
            last(&busy) > 10.0 * last(&quiet).max(1.0),
            "{busy:?} {quiet:?}"
        );

        let between = |frames: &[Small]| b_costs(&frames[0], &frames[3], &[&frames[1], &frames[2]]);
        let (quiet, busy) = (between(&still), between(&zoom));
        assert_eq!((quiet.len(), busy.len()), (2, 2));
        assert!(
            busy.iter()
                .zip(&quiet)
                .all(|(busy, quiet)| busy > &(10.0 * quiet.max(1.0))),
            "{busy:?} {quiet:?}"
        );

        let flat = Small::of(&Frame420 {
            width: 720,
            height: 480,
            y: vec![128; 720 * 480],
            cb: vec![128; 360 * 240],
            cr: vec![128; 360 * 240],
        });
        assert_eq!(flat.intra_cost(), 0.0);
        assert!(still[0].intra_cost() > 0.0);
    }

    /// M6.741: a picture's cost from the frame before it: nothing for a still, little for a slow pan (the vector finds
    /// it), and no more than its cost on its own after a cut or between pictures of different sizes.
    #[test]
    fn the_cost_from_the_frame_before_follows_the_change() {
        let (first, still, panned) = (
            Small::of(&moved(0)),
            Small::of(&moved(0)),
            Small::of(&moved(2)),
        );
        assert_eq!(still.inter_cost(&first), 0.0);
        assert!(panned.inter_cost(&first) < 0.1 * panned.intra_cost());
        let flat = Small::of(&Frame420 {
            width: 720,
            height: 480,
            y: vec![128; 720 * 480],
            cb: vec![128; 360 * 240],
            cr: vec![128; 360 * 240],
        });
        assert!(first.inter_cost(&flat) <= first.intra_cost());
        let other = Small::of(&Frame420 {
            width: 352,
            height: 240,
            y: vec![128; 352 * 240],
            cb: vec![128; 176 * 120],
            cr: vec![128; 176 * 120],
        });
        assert_eq!(first.inter_cost(&other), first.intra_cost());
    }
}
