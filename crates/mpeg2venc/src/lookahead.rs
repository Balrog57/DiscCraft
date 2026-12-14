//! How many B pictures the next reference picture comes after (M6.647): fast motion predicts poorly across two or
//! three pictures, so fewer B pictures pay there, while a slow scene gains from more. Each choice for the frames
//! that wait is costed on small copies of their luma: the motion-compensated error of each P picture from the
//! reference before it, and of each B picture from the better of its two references or their average, the B
//! pictures' error weighed less (they are quantised coarser and nothing is predicted from them). The cheapest
//! choice wins; the decision depends on the source pictures only, so both passes of a two-pass encode take the same.

use std::borrow::Cow;
use std::collections::HashMap;

use rayon::prelude::*;

use crate::Frame420;
use crate::pixels;

/// The small copies are at most this wide (a DVD's halved, an HD picture's quartered).
const SMALL_WIDTH: usize = 480;

/// Block side in the small copies.
const BLOCK: usize = 8;

/// A B picture's error counts this much of a P picture's. Measured on natural pictures (M6.647): 0.5 and 0.6 kept
/// two B pictures everywhere; 0.7 to 0.85 gained 0.1 to 0.2 dB on DVDs and Blu-ray MPEG-2, best at 0.8 overall;
/// 0.9 took too few B pictures in slow scenes. M6.659: with open GOPs and the B pictures' vectors refined together
/// (better B pictures), 0.75 (VMAF 0.05 to 0.3 higher on DVDs than 0.8; 0.7 lower again).
const B_WEIGHT: f64 = 0.75;

/// M6.758: a frame that costs predicted from the frame before it at least this share of what it costs on its own starts
/// a new scene ([`Small::starts_scene`]). Measured on the small copies of DVD frames: the five cuts of a clip joined from
/// six scenes 0.83 to 0.96, every frame of seven single scenes (running water, a fast flight over water, fine leaves)
/// at most 0.51.
const SCENE_SHARE: f64 = 0.7;

/// M6.758: a frame whose blocks differ from their means by less than this a small pixel (nearly flat: black between
/// scenes, a fade's end) does not start a scene: its cost is too small to tell.
const SCENE_LEAST_DEVIATION: f64 = 1.0;

/// The motion search reaches this many small pixels a picture of distance, up to [`MOST_REACH`].
const REACH_PER_PICTURE: i32 = 4;
const MOST_REACH: i32 = 16;

/// The luma of a frame scaled down by a whole factor (each sample the mean of the factor-by-factor square), with
/// each block's cost coded on its own (its samples' distance from their mean).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Small {
    width: usize,
    height: usize,
    /// How many of the frame's samples across and down one of these is.
    factor: usize,
    luma: Vec<u8>,
    intra: Vec<u32>,
    /// M6.920: the search from the frame before it ([`Small::after`]), which a scene's start, a scan and the choice of
    /// B pictures all need.
    from_previous: Option<Motion>,
}

impl Small {
    /// M6.920: the small copy of `frame`, and its motion from `previous`, the frame right before it.
    pub(crate) fn after(previous: Option<&Small>, frame: &Frame420) -> Self {
        let mut small = Self::of(frame);
        small.from_previous = previous
            .filter(|previous| small.is_as_large_as(previous))
            .map(|previous| motion(&small, previous, reach(1)));
        small
    }

    fn is_as_large_as(&self, other: &Small) -> bool {
        (self.width, self.height) == (other.width, other.height)
    }

    pub(crate) fn of(frame: &Frame420) -> Self {
        let (width, height) = (usize::from(frame.width), usize::from(frame.height));
        let factor = width.div_ceil(SMALL_WIDTH).max(1);
        let (small_width, small_height) = (width / factor, height / factor);
        let size = (small_width, small_height);
        let luma = match factor {
            1 => shrink::<1>(&frame.y, width, size),
            2 => shrink::<2>(&frame.y, width, size),
            3 => shrink::<3>(&frame.y, width, size),
            4 => shrink::<4>(&frame.y, width, size),
            _ => shrink_by(factor, &frame.y, width, size),
        };
        let mut small = Self {
            width: small_width,
            height: small_height,
            factor,
            luma,
            intra: Vec::new(),
            from_previous: None,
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
    #[inline(always)]
    fn row(&self, (x, y): (i32, i32), row: usize) -> Option<&[u8; BLOCK]> {
        let (x, y) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
        if x + BLOCK > self.width || y + BLOCK > self.height {
            return None;
        }
        pixels::run(&self.luma, (y + row) * self.width + x)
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
        let against = |level: u8| -> u32 {
            (0..BLOCK)
                .filter_map(|row| self.row(at, row))
                .map(|row| pixels::sad(row, &[level; BLOCK]))
                .sum()
        };
        // The mean of samples is one of their values.
        against((against(0) / (BLOCK * BLOCK) as u32) as u8)
    }
}

/// `plane`'s first `height` times `F` rows (`width` samples each) as `height` rows of `small_width` samples, each the
/// mean of a square of `F` by `F`.
fn shrink<const F: usize>(
    plane: &[u8],
    width: usize,
    (small_width, height): (usize, usize),
) -> Vec<u8> {
    let mut small = Vec::with_capacity(small_width * height);
    let area = (F * F) as u32;
    let mut sums = vec![0u16; small_width];
    for rows in plane.chunks_exact((width * F).max(1)).take(height) {
        sums.fill(0);
        for row in rows.chunks_exact(width.max(1)) {
            for (sum, samples) in sums.iter_mut().zip(row.as_chunks::<F>().0) {
                // At most 4 by 4 samples.
                *sum += samples.iter().map(|&v| u16::from(v)).sum::<u16>();
            }
        }
        small.extend(
            sums.iter()
                .map(|&sum| ((u32::from(sum) + area / 2) / area) as u8),
        );
    }
    small
}

/// [`shrink`] by any factor.
fn shrink_by(
    factor: usize,
    plane: &[u8],
    width: usize,
    (small_width, height): (usize, usize),
) -> Vec<u8> {
    let area = (factor * factor) as u32;
    let mut small = Vec::with_capacity(small_width * height);
    for row in 0..height {
        for col in 0..small_width {
            let mut sum = 0u32;
            for y in row * factor..(row + 1) * factor {
                let start = y * width + col * factor;
                if let Some(samples) = plane.get(start..start + factor) {
                    sum += samples.iter().map(|&v| u32::from(v)).sum::<u32>();
                }
            }
            small.push(u8::try_from((sum + area / 2) / area).unwrap_or(u8::MAX));
        }
    }
    small
}

/// The block at `at` of `current` against `reference` moved by `vector`: its sum of absolute differences.
fn sad(current: &Small, reference: &Small, at: (i32, i32), vector: (i32, i32)) -> u32 {
    let moved = (at.0 + vector.0, at.1 + vector.1);
    if reference.row(moved, 0).is_some() {
        return (0..BLOCK)
            .map(
                |row| match (current.row(at, row), reference.row(moved, row)) {
                    (Some(a), Some(b)) => pixels::sad(a, b),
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
                    (Some(c), Some(a), Some(b)) => pixels::sad(c, &pixels::average(a, b)),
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

/// M6.952: how many frames after an I or P picture are looked at for what is predicted from it ([`Weights`]). Measured on
/// the DVDs of seven clips at 4 and 7 Mbit/s: 15 gained 0.02 VMAF more than 8, 12 as much as 15.
pub(crate) const FOLLOWED: usize = 12;

/// M6.952: a block's quantiser scale goes by this power of what the pictures after it take from it and it holds itself,
/// over what it holds. (The square root gained the same on the mean of the clips, and less on running water.)
const WEIGHT_POWER: f64 = 1.0 / 3.0;

/// M6.952: what a picture after it holds counts this much (many are B pictures, quantised coarser, and nothing is
/// predicted from them).
const FOLLOWER_SHARE: f64 = 0.8;

/// M6.952: a block holds at least this much (a mean difference of one level from its mean): a flat one is not made ever
/// finer for the noise after it.
const LEAST_HELD: f64 = (BLOCK * BLOCK) as f64;

/// M6.952: a block that holds less than this (a mean difference of two levels from its mean) is never quantised coarser
/// than the picture: the steps of a sky's slopes show, and it costs little.
const FLAT_HELD: u32 = 2 * (BLOCK * BLOCK) as u32;

/// M6.952: how much finer or coarser than the picture each block of an I or P picture is quantised, from how much of the
/// pictures after it is predicted from it: what stands still or moves as a whole is seen again in all of them, and its
/// errors with it, while bits spent on a block that is gone in the next picture (running water, what something is about
/// to cover) are seen once. What each frame holds (its blocks' distance from their means, as [`Small`] has them) is
/// followed back along the frames' motion, less at each step by what the motion does not explain.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Weights {
    /// Each block's factor of the quantiser scale, row by row; about 1 on average (of the logarithms).
    factors: Vec<f32>,
    /// Blocks a row.
    cols: usize,
    /// A block's side in the frame's samples.
    side: usize,
}

impl Weights {
    /// `picture`'s, from the frames right after it in display order, each with its motion from the one before
    /// ([`Small::after`]); `None` without any, or when one is of another size or has no motion.
    pub(crate) fn of(picture: &Small, after: &[&Small]) -> Option<Self> {
        let (cols, rows) = (picture.width / BLOCK, picture.height / BLOCK);
        if after.is_empty() || cols == 0 || rows == 0 {
            return None;
        }
        // What the frames after the one at hand take from each of its blocks.
        let mut taken = vec![0.0_f64; cols * rows];
        for frame in after.iter().rev() {
            if !frame.is_as_large_as(picture) {
                return None;
            }
            let mut before = vec![0.0_f64; cols * rows];
            let blocks = frame.from_previous.as_ref()?.iter().zip(&frame.intra);
            for ((at, (&(vector, error), &held)), &passed) in frame.blocks().zip(blocks).zip(&taken)
            {
                let held = f64::from(held);
                let explained = 1.0 - f64::from(error) / held.max(1.0);
                let share = (FOLLOWER_SHARE * held + passed) * explained;
                if share > 0.0 {
                    picture.lay(at, vector, share, &mut before);
                }
            }
            taken = before;
        }
        let logarithms: Vec<f64> = taken
            .iter()
            .zip(&picture.intra)
            .map(|(taken, &held)| -(1.0 + taken / f64::from(held).max(LEAST_HELD)).log2())
            .collect();
        let mean = logarithms.iter().sum::<f64>() / logarithms.len().max(1) as f64;
        Some(Self {
            factors: logarithms
                .iter()
                .zip(&picture.intra)
                .map(|(value, &held)| {
                    let factor = ((value - mean) * WEIGHT_POWER).exp2() as f32;
                    if held < FLAT_HELD {
                        factor.min(1.0)
                    } else {
                        factor
                    }
                })
                .collect(),
            cols,
            side: BLOCK * picture.factor,
        })
    }

    /// The factor of the macroblock whose first sample is at `(x, y)` of the frame.
    pub(crate) fn of_macroblock(&self, (x, y): (usize, usize)) -> f64 {
        let side = self.side.max(1);
        let col = ((x + 8) / side).min(self.cols.saturating_sub(1));
        let row = (y + 8) / side;
        self.factors
            .get(row * self.cols + col)
            .map_or(1.0, |&factor| f64::from(factor))
    }
}

impl Small {
    /// Lays `share` on the blocks of `sums` that the block at `at`, moved by `vector`, covers, each its part.
    fn lay(&self, at: (i32, i32), vector: (i32, i32), share: f64, sums: &mut [f64]) {
        let cols = self.width / BLOCK;
        let place = |position: i32, blocks: usize| {
            let last = blocks.saturating_sub(1) * BLOCK;
            let position = usize::try_from(position).unwrap_or(0).min(last);
            (position / BLOCK, position % BLOCK)
        };
        let (col, right) = place(at.0.saturating_add(vector.0), cols);
        let (row, down) = place(at.1.saturating_add(vector.1), self.height / BLOCK);
        for (row, tall) in [(row, BLOCK - down), (row + 1, down)] {
            for (col, wide) in [(col, BLOCK - right), (col + 1, right)] {
                if tall * wide > 0
                    && let Some(sum) = sums.get_mut(row * cols + col)
                {
                    *sum += share * (tall * wide) as f64 / (BLOCK * BLOCK) as f64;
                }
            }
        }
    }
}

fn reach(distance: usize) -> i32 {
    (REACH_PER_PICTURE * i32::try_from(distance).unwrap_or(i32::MAX)).min(MOST_REACH)
}

/// The pictures of a decision: the reference (0) and the frames that wait (1 on), with the motion searches the
/// choices need, each done once.
struct Searches<'a> {
    pictures: Vec<&'a Small>,
    found: HashMap<(usize, usize), Cow<'a, Motion>>,
}

impl<'a> Searches<'a> {
    /// The searches `needed` (each the picture looked at and its reference) among `pictures`, which follow one another
    /// in display order: the one from the picture before is done already when the picture has it ([`Small::after`]).
    fn of(pictures: Vec<&'a Small>, needed: Vec<(usize, usize)>) -> Self {
        let found = needed
            .into_par_iter()
            .filter_map(|(current, reference)| {
                let (picture, from) = (*pictures.get(current)?, *pictures.get(reference)?);
                let found = match &picture.from_previous {
                    Some(found) if reference + 1 == current => Cow::Borrowed(found),
                    _ => Cow::Owned(motion(picture, from, reach(current.abs_diff(reference)))),
                };
                Some(((current, reference), found))
            })
            .collect();
        Self { pictures, found }
    }

    fn motion(&self, current: usize, reference: usize) -> Option<&Motion> {
        self.found.get(&(current, reference)).map(AsRef::as_ref)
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
    plan(reference, waiting, waiting.len()).0
}

/// How many of `waiting` (in display order, right after the reference `reference`) to code as B pictures before the next
/// P picture: the choice of 0 to `waiting.len() - 1` whose pictures, each choice's P picture and then the rest as P
/// pictures, cost the least (ties go to more B pictures). With it, what each picture of the chosen group costs as it
/// is coded (M6.740), in display order: its B pictures' error from their references, then its P picture's. M6.889: the
/// chosen group, its P picture counted, is no larger than `room`.
pub(crate) fn plan(reference: &Small, waiting: &[&Small], room: usize) -> (usize, Vec<f64>) {
    let most = waiting.len().min(room).saturating_sub(1);
    let pictures: Vec<&Small> = std::iter::once(reference)
        .chain(waiting.iter().copied())
        .collect();
    let mut needed: Vec<(usize, usize)> = (0..=most)
        .flat_map(|count| pairs(count, pictures.len()))
        .collect();
    needed.sort_unstable();
    needed.dedup();
    let searches = Searches::of(pictures, needed);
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
    let searches = Searches::of(all, needed);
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

    /// M6.758: whether the frame starts a new scene after `previous`, the frame before it: predicted from it, it costs
    /// at least [`SCENE_SHARE`] of what it costs on its own (and it is not nearly flat).
    pub(crate) fn starts_scene(&self, previous: &Small) -> bool {
        let inner = self.blocks().filter(|at| self.inner(*at)).count();
        let intra = self.intra_cost();
        let least = (inner * BLOCK * BLOCK) as f64 * SCENE_LEAST_DEVIATION;
        intra >= least && self.inter_cost(previous) >= SCENE_SHARE * intra
    }

    /// M6.741: the picture's cost predicted from `previous`, the frame before it (a P picture's one frame from its
    /// reference): each inner block's error at its best vector, or its own cost when that is less. A picture of
    /// another size than `previous` costs as on its own.
    pub(crate) fn inter_cost(&self, previous: &Small) -> f64 {
        if !self.is_as_large_as(previous) {
            return self.intra_cost();
        }
        Searches::of(vec![previous, self], vec![(1, 0)]).p_cost(1, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::{Small, Weights, b_costs, b_pictures, plan};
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

    /// M6.952: what the next pictures take from a block makes it finer: the left part of a picture stands still, the one
    /// beside it moves 8 pixels to the right every frame, the third is another one in each, and so is the flat strip at
    /// the bottom, which still is not coarser than the picture.
    #[test]
    fn what_the_next_pictures_take_is_weighed() {
        let (w, h) = (720_usize, 480_usize);
        let noise = |x: usize, y: usize, t: usize| {
            let mut n = (x as u32 / 8).wrapping_mul(0x9E37_79B1)
                ^ (y as u32 / 8).wrapping_mul(0x85EB_CA77)
                ^ (t as u32).wrapping_mul(0xC2B2_AE3D);
            n = (n ^ (n >> 15)).wrapping_mul(0x2C1B_3C6D);
            (n ^ (n >> 13)) % 81
        };
        let frame = |t: usize| Frame420 {
            width: w as u16,
            height: h as u16,
            y: (0..w * h)
                .map(|at| (at % w, at / w))
                .map(|(x, y)| match (x, y) {
                    (_, 384..) => 60 + (noise(x, y, t + 1) % 2) as u8,
                    (..240, _) => 80 + noise(x, y, 0) as u8,
                    (240..480, _) => 80 + noise(x + 800 - 8 * t, y, 0) as u8,
                    _ => 80 + noise(x, y, t + 1) as u8,
                })
                .collect(),
            cb: vec![128; w * h / 4],
            cr: vec![128; w * h / 4],
        };
        let mut looks = vec![Small::of(&frame(0))];
        for t in 1..=12 {
            let look = Small::after(looks.last(), &frame(t));
            looks.push(look);
        }
        let (picture, after) = looks.split_first().unwrap();
        let after: Vec<&Small> = after.iter().collect();
        let weights = Weights::of(picture, &after).unwrap();
        let factor = |x: usize, y: usize| weights.of_macroblock((x, y));
        for y in [64, 160, 304] {
            assert!(factor(96, y) < 0.85, "still: {}", factor(96, y));
            assert!(factor(304, y) < 0.85, "moving: {}", factor(304, y));
            assert!(factor(608, y) > 1.1, "new: {}", factor(608, y));
        }
        assert!(factor(96, 448) <= 1.0, "flat: {}", factor(96, 448));
        // Fewer frames after it tell less, and none nothing.
        let next = Weights::of(picture, after.get(..1).unwrap()).unwrap();
        assert!(next.of_macroblock((96, 160)) > factor(96, 160));
        assert_eq!(Weights::of(picture, &[]), None);
        // A frame that was not searched, or is of another size, cannot be followed.
        assert_eq!(Weights::of(picture, &[picture]), None);
        let large = Small::of(&Frame420 {
            width: 1920,
            height: 1088,
            y: vec![90; 1920 * 1088],
            cb: vec![128; 960 * 544],
            cr: vec![128; 960 * 544],
        });
        assert_eq!(Weights::of(&large, &after), None);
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
            plan(&frames[0], &waiting, waiting.len())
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

    /// M6.758: a new scene starts where the picture changes for another (after a flat picture too), not where it pans
    /// or holds still, and a flat picture does not start one.
    #[test]
    fn a_scene_starts_where_the_picture_changes_for_another() {
        let flat = |level: u8| {
            Small::of(&Frame420 {
                width: 720,
                height: 480,
                y: vec![level; 720 * 480],
                cb: vec![128; 360 * 240],
                cr: vec![128; 360 * 240],
            })
        };
        let (first, panned, zoomed_in) = (
            Small::of(&moved(0)),
            Small::of(&moved(3)),
            Small::of(&zoomed(1.01)),
        );
        assert!(!first.starts_scene(&first));
        assert!(!panned.starts_scene(&first));
        assert!(!zoomed_in.starts_scene(&Small::of(&zoomed(1.0))));
        assert!(first.starts_scene(&flat(16)), "out of black");
        assert!(!flat(16).starts_scene(&first), "into black");
        assert!(!flat(60).starts_scene(&flat(16)));
        let mut other = moved(0);
        for (index, sample) in other.y.iter_mut().enumerate() {
            *sample = 16 + ((index * 7 + index / 720 * 13) % 200) as u8;
        }
        assert!(Small::of(&other).starts_scene(&first), "another picture");
    }
}
