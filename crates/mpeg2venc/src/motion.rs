use crate::Frame420;

fn clamp_i32(value: i32, len: usize) -> i32 {
    if len == 0 {
        return 0;
    }

    let max = i32::try_from(len - 1).unwrap_or(0);

    if value < 0 {
        0
    } else if value > max {
        max
    } else {
        value
    }
}

fn sample_plane(plane: &[u8], width: usize, height: usize, x: i32, y: i32) -> u8 {
    if width == 0 || height == 0 {
        return 0;
    }

    let x = clamp_i32(x, width);
    let y = clamp_i32(y, height);
    let xi = usize::try_from(x).unwrap_or(0);
    let yi = usize::try_from(y).unwrap_or(0);
    let index = yi.saturating_mul(width).saturating_add(xi);

    plane.get(index).copied().unwrap_or(0)
}

fn sample_y(frame: &Frame420, x: i32, y: i32) -> u8 {
    sample_plane(
        &frame.y,
        usize::from(frame.width),
        usize::from(frame.height),
        x,
        y,
    )
}

fn closer_to_zero(dx: i32, dy: i32, best_dx: i32, best_dy: i32) -> bool {
    let distance = dx.abs().saturating_add(dy.abs());
    let best_distance = best_dx.abs().saturating_add(best_dy.abs());

    if distance != best_distance {
        return distance < best_distance;
    }

    if dx.abs() != best_dx.abs() {
        return dx.abs() < best_dx.abs();
    }

    if dy.abs() != best_dy.abs() {
        return dy.abs() < best_dy.abs();
    }

    if dx != best_dx {
        return dx == 0 || dx > best_dx;
    }

    if dy != best_dy {
        return dy == 0 || dy > best_dy;
    }

    false
}

#[cfg(test)] // the 16-row block of the reference full search
fn sad_block(
    cur: &Frame420,
    reference: &Frame420,
    mbx: usize,
    mby: usize,
    dx: i32,
    dy: i32,
) -> u32 {
    sad_rows(cur, reference, (mbx, mby, 16), dx, dy)
}

/// [`sad_block`] of a block `rows` high (16, or 8 for a field of a macroblock).
fn sad_rows(
    cur: &Frame420,
    reference: &Frame420,
    (mbx, mby, rows): (usize, usize, usize),
    dx: i32,
    dy: i32,
) -> u32 {
    // The usual case (a search window keeps the displaced block inside the picture): rows compared as slices, which
    // the compiler turns into vector instructions. Edges clamp their samples, sample by sample.
    if let Some(sum) = sad_inside(cur, reference, (mbx, mby, rows), dx, dy) {
        return sum;
    }
    let mut sum = 0u32;

    for row in 0..rows {
        for col in 0..16 {
            let cur_x = i32::try_from(mbx + col).unwrap_or(i32::MAX);
            let cur_y = i32::try_from(mby + row).unwrap_or(i32::MAX);
            let ref_x = cur_x.saturating_add(dx);
            let ref_y = cur_y.saturating_add(dy);

            let a = sample_y(cur, cur_x, cur_y);
            let b = sample_y(reference, ref_x, ref_y);

            sum += if a > b {
                u32::from(a - b)
            } else {
                u32::from(b - a)
            };
        }
    }

    sum
}

/// [`sad_rows`] when the block and its displaced place both lie inside their pictures; `None` otherwise.
fn sad_inside(
    cur: &Frame420,
    reference: &Frame420,
    (mbx, mby, rows): (usize, usize, usize),
    dx: i32,
    dy: i32,
) -> Option<u32> {
    let (width, ref_width) = (usize::from(cur.width), usize::from(reference.width));
    let ref_x = usize::try_from(i64::try_from(mbx).ok()?.checked_add(i64::from(dx))?).ok()?;
    let ref_y = usize::try_from(i64::try_from(mby).ok()?.checked_add(i64::from(dy))?).ok()?;
    if mbx + 16 > width
        || mby + rows > usize::from(cur.height)
        || ref_x + 16 > ref_width
        || ref_y + rows > usize::from(reference.height)
    {
        return None;
    }
    let mut sum = 0u32;
    for row in 0..rows {
        let at = (mby + row) * width + mbx;
        let ref_at = (ref_y + row) * ref_width + ref_x;
        let a: &[u8; 16] = cur.y.get(at..at + 16)?.try_into().ok()?;
        let b: &[u8; 16] = reference.y.get(ref_at..ref_at + 16)?.try_into().ok()?;
        sum += a
            .iter()
            .zip(b)
            .map(|(x, y)| u32::from(x.abs_diff(*y)))
            .sum::<u32>();
    }
    Some(sum)
}

/// Search window for one macroblock, clipped to the reference frame.
struct Window {
    dx_min: i32,
    dx_max: i32,
    dy_min: i32,
    dy_max: i32,
}

impl Window {
    /// The window of a block `rows` high.
    fn rows(
        reference: &Frame420,
        (mbx, mby, rows): (usize, usize, usize),
        range: i32,
    ) -> Option<Self> {
        let (w, h) = (usize::from(reference.width), usize::from(reference.height));
        if w < 16 || h < rows {
            return None;
        }
        let (x, y) = (i32::try_from(mbx).ok()?, i32::try_from(mby).ok()?);
        let win = Window {
            dx_min: (-x).max(-range),
            dy_min: (-y).max(-range),
            dx_max: i32::try_from(w - 16).ok()?.saturating_sub(x).min(range),
            dy_max: i32::try_from(h - rows).ok()?.saturating_sub(y).min(range),
        };
        (win.dx_min <= win.dx_max && win.dy_min <= win.dy_max).then_some(win)
    }

    fn contains(&self, dx: i32, dy: i32) -> bool {
        (self.dx_min..=self.dx_max).contains(&dx) && (self.dy_min..=self.dy_max).contains(&dy)
    }
}

/// Best of the current candidate and `(dx, dy)`, preferring the vector closer to zero on ties.
fn better(best: (i32, i32, u32), dx: i32, dy: i32, sad: u32) -> bool {
    sad < best.2 || (sad == best.2 && closer_to_zero(dx, dy, best.0, best.1))
}

/// Predictive diamond search (full-pel): start from the best of (0, 0) and `preds` (the vector before, the last
/// picture's here), walk the large diamond until its centre is best, then refine with the small diamond. About 20–40
/// SAD evaluations instead of (2·range + 1)².
pub(crate) fn search_fast(
    cur: &Frame420,
    reference: &Frame420,
    (mbx, mby): (usize, usize),
    range: i32,
    preds: &[(i32, i32)],
) -> (i32, i32, u32) {
    search_fast_rows(cur, reference, (mbx, mby, 16), range, preds)
}

/// The bits a vector's coding takes, weighed against the prediction's error (M6.659: rate-constrained motion
/// search): `lambda` times the bits of the vector's difference from its predictor `pmv` (half pixels), as
/// [`crate::vlc::write_motion_delta`] writes them with `f_code`. A vector that costs few bits wins over one that is
/// barely closer, so neighbouring macroblocks keep alike vectors, cheap to code, and a B picture's macroblocks skip.
/// In a P picture no motion is free (`zero_free`): a macroblock without motion or coefficients is skipped.
#[derive(Debug, Clone, Copy)]
pub(crate) struct VectorCost {
    pub(crate) pmv: (i32, i32),
    pub(crate) lambda: u32,
    pub(crate) f_code: u8,
    pub(crate) zero_free: bool,
}

impl VectorCost {
    /// The cost of the vector `(vx, vy)` in half pixels.
    pub(crate) fn of(&self, (vx, vy): (i32, i32)) -> u32 {
        if self.lambda == 0 || (self.zero_free && (vx, vy) == (0, 0)) {
            return 0;
        }
        let bits = crate::vlc::motion_delta_bits(vx.saturating_sub(self.pmv.0), self.f_code)
            .saturating_add(crate::vlc::motion_delta_bits(
                vy.saturating_sub(self.pmv.1),
                self.f_code,
            ));
        self.lambda.saturating_mul(bits)
    }
}

/// [`search_fast`] with each vector's [`VectorCost`] added to its error, whole pixels then half pixels (when
/// `half_pel`). Returns the vector in half pixels and its error (without the cost).
pub(crate) fn search_costed(
    cur: &Frame420,
    reference: &Frame420,
    (mbx, mby): (usize, usize),
    (range, half_pel): (i32, bool),
    preds: &[(i32, i32)],
    cost: &VectorCost,
) -> (i32, i32, u32) {
    let whole = |dx: i32, dy: i32| cost.of((dx.saturating_mul(2), dy.saturating_mul(2)));
    let found = search_fast_cost(cur, reference, (mbx, mby, 16), range, preds, &whole);
    if half_pel {
        refine_half_cost(cur, reference, (mbx, mby, 16), found, range, &|vx, vy| {
            cost.of((vx, vy))
        })
    } else {
        (
            found.0.saturating_mul(2),
            found.1.saturating_mul(2),
            found.2,
        )
    }
}

/// [`search_fast`] of a block `rows` high (8: one field of a macroblock, in field pictures made by [`field`]).
pub(crate) fn search_fast_rows(
    cur: &Frame420,
    reference: &Frame420,
    (mbx, mby, rows): (usize, usize, usize),
    range: i32,
    preds: &[(i32, i32)],
) -> (i32, i32, u32) {
    search_fast_cost(cur, reference, (mbx, mby, rows), range, preds, &|_, _| 0)
}

/// [`search_fast_rows`] choosing by the error plus `cost` of each whole-pixel vector; returns the error alone.
fn search_fast_cost(
    cur: &Frame420,
    reference: &Frame420,
    (mbx, mby, rows): (usize, usize, usize),
    range: i32,
    preds: &[(i32, i32)],
    cost: &dyn Fn(i32, i32) -> u32,
) -> (i32, i32, u32) {
    const LARGE: [(i32, i32); 8] = [
        (0, -2),
        (0, 2),
        (-2, 0),
        (2, 0),
        (-1, -1),
        (1, -1),
        (-1, 1),
        (1, 1),
    ];
    const SMALL: [(i32, i32); 4] = [(0, -1), (0, 1), (-1, 0), (1, 0)];
    let Some(win) = Window::rows(reference, (mbx, mby, rows), range.max(0)) else {
        return (0, 0, 0);
    };
    // `best` compares the error plus the vector's cost; `error` is the best one's error alone.
    let zero = sad_rows(cur, reference, (mbx, mby, rows), 0, 0);
    let mut best = (0, 0, zero.saturating_add(cost(0, 0)));
    let mut error = zero;
    for (index, &pred) in preds.iter().enumerate() {
        if win.contains(pred.0, pred.1)
            && pred != (0, 0)
            && !preds
                .get(..index)
                .is_some_and(|before| before.contains(&pred))
        {
            let sad = sad_rows(cur, reference, (mbx, mby, rows), pred.0, pred.1);
            let total = sad.saturating_add(cost(pred.0, pred.1));
            if better(best, pred.0, pred.1, total) {
                best = (pred.0, pred.1, total);
                error = sad;
            }
        }
    }
    for pattern in [&LARGE[..], &SMALL[..]] {
        // The large diamond repeats while it moves; the small one runs once.
        let rounds = if pattern.len() == LARGE.len() {
            2 * range.max(1)
        } else {
            1
        };
        for _ in 0..rounds {
            let centre = best;
            for &(ox, oy) in pattern {
                let (dx, dy) = (centre.0 + ox, centre.1 + oy);
                if win.contains(dx, dy) {
                    let sad = sad_rows(cur, reference, (mbx, mby, rows), dx, dy);
                    let total = sad.saturating_add(cost(dx, dy));
                    if better(best, dx, dy, total) {
                        best = (dx, dy, total);
                        error = sad;
                    }
                }
            }
            if best == centre {
                break;
            }
        }
    }
    (best.0, best.1, error)
}

/// Full-pel full search of a 16x16 luma block in +/- `range` pixels.
///
/// Returns `(dx, dy, SAD)`, with ties broken towards `(0, 0)`.
#[cfg(test)] // reference implementation for the tests of search_fast
pub(crate) fn search(
    cur: &Frame420,
    reference: &Frame420,
    mbx: usize,
    mby: usize,
    range: i32,
) -> (i32, i32, u32) {
    let range = range.max(0);
    let ref_w = usize::from(reference.width);
    let ref_h = usize::from(reference.height);

    if ref_w < 16 || ref_h < 16 {
        return (0, 0, 0);
    }

    let mbx_i = i32::try_from(mbx).unwrap_or(i32::MAX);
    let mby_i = i32::try_from(mby).unwrap_or(i32::MAX);

    let dx_min = (-mbx_i).max(-range);
    let dy_min = (-mby_i).max(-range);

    let dx_max = i32::try_from(ref_w - 16)
        .unwrap_or(0)
        .saturating_sub(mbx_i)
        .min(range);
    let dy_max = i32::try_from(ref_h - 16)
        .unwrap_or(0)
        .saturating_sub(mby_i)
        .min(range);

    if dx_min > dx_max || dy_min > dy_max {
        return (0, 0, 0);
    }

    let mut best_dx = 0i32;
    let mut best_dy = 0i32;
    let mut best_sad = u32::MAX;

    for dy in dy_min..=dy_max {
        for dx in dx_min..=dx_max {
            let sad = sad_block(cur, reference, mbx, mby, dx, dy);

            if sad < best_sad || (sad == best_sad && closer_to_zero(dx, dy, best_dx, best_dy)) {
                best_dx = dx;
                best_dy = dy;
                best_sad = sad;
            }
        }
    }

    if best_sad == u32::MAX {
        (0, 0, 0)
    } else {
        (best_dx, best_dy, best_sad)
    }
}

fn predict_chroma(
    plane: &[u8],
    (width, height, rows): (usize, usize, usize),
    x: i32,
    y: i32,
    fx: i32,
    fy: i32,
) -> [u8; 64] {
    let mut out = [0u8; 64];

    for row in 0..rows.min(8) {
        for col in 0..8 {
            let sx = x.saturating_add(i32::try_from(col).unwrap_or(0));
            let sy = y.saturating_add(i32::try_from(row).unwrap_or(0));

            let value = if fx == 0 && fy == 0 {
                sample_plane(plane, width, height, sx, sy)
            } else if fx != 0 && fy == 0 {
                let ax = if fx < 0 { sx - 1 } else { sx };
                let bx = if fx > 0 { sx + 1 } else { sx };
                let a = u32::from(sample_plane(plane, width, height, ax, sy));
                let b = u32::from(sample_plane(plane, width, height, bx, sy));
                u8::try_from((a + b + 1) >> 1).unwrap_or(255)
            } else if fx == 0 && fy != 0 {
                let ay = if fy < 0 { sy - 1 } else { sy };
                let by = if fy > 0 { sy + 1 } else { sy };
                let a = u32::from(sample_plane(plane, width, height, sx, ay));
                let b = u32::from(sample_plane(plane, width, height, sx, by));
                u8::try_from((a + b + 1) >> 1).unwrap_or(255)
            } else {
                let ax = if fx < 0 { sx - 1 } else { sx };
                let bx = if fx > 0 { sx + 1 } else { sx };
                let ay = if fy < 0 { sy - 1 } else { sy };
                let by = if fy > 0 { sy + 1 } else { sy };

                let a = u32::from(sample_plane(plane, width, height, ax, ay));
                let b = u32::from(sample_plane(plane, width, height, bx, ay));
                let c = u32::from(sample_plane(plane, width, height, ax, by));
                let d = u32::from(sample_plane(plane, width, height, bx, by));

                u8::try_from((a + b + c + d + 2) >> 2).unwrap_or(255)
            };

            if let Some(slot) = out.get_mut(row * 8 + col) {
                *slot = value;
            }
        }
    }

    out
}

/// The 16 x 16 luma prediction of the macroblock at (`mbx`, `mby`) for a vector in half pixels (13818-2 7.6.4):
/// the whole part of the vector moves the block, and an odd component averages each sample with its right or
/// lower neighbour (all four when both are odd), rounding up.
pub(crate) fn predict_luma(
    reference: &Frame420,
    mbx: usize,
    mby: usize,
    mv_x_half: i32,
    mv_y_half: i32,
) -> [u8; 256] {
    predict_luma_rows(reference, (mbx, mby, 16), mv_x_half, mv_y_half)
}

/// [`predict_luma`] of a block `rows` high (the first `rows` × 16 samples of the result).
pub(crate) fn predict_luma_rows(
    reference: &Frame420,
    (mbx, mby, rows): (usize, usize, usize),
    mv_x_half: i32,
    mv_y_half: i32,
) -> [u8; 256] {
    let rows = rows.min(16);
    let mut luma = [0u8; 256];
    let (width, height) = (usize::from(reference.width), usize::from(reference.height));
    // Floor division: -3 half pixels is 2 whole pixels back and a half forward.
    let ref_x = i32::try_from(mbx)
        .unwrap_or(0)
        .saturating_add(mv_x_half >> 1);
    let ref_y = i32::try_from(mby)
        .unwrap_or(0)
        .saturating_add(mv_y_half >> 1);
    let (half_x, half_y) = (mv_x_half & 1 != 0, mv_y_half & 1 != 0);

    // The usual case, all samples inside the picture: rows are read as slices.
    let inside = usize::try_from(ref_x)
        .ok()
        .zip(usize::try_from(ref_y).ok())
        .filter(|(x, y)| {
            x + 16 + usize::from(half_x) <= width && y + rows + usize::from(half_y) <= height
        });
    if let Some((x, y)) = inside {
        let step = usize::from(half_x);
        for row in 0..rows {
            let top = (y + row) * width + x;
            let bottom = top + if half_y { width } else { 0 };
            let (Some(a), Some(b), Some(out)) = (
                reference.y.get(top..top + 16 + step),
                reference.y.get(bottom..bottom + 16 + step),
                luma.get_mut(row * 16..row * 16 + 16),
            ) else {
                continue;
            };
            for (col, slot) in out.iter_mut().enumerate() {
                let sum = match (half_x, half_y) {
                    (false, false) => u16::from(a[col]),
                    (true, false) => (u16::from(a[col]) + u16::from(a[col + 1]) + 1) >> 1,
                    (false, true) => (u16::from(a[col]) + u16::from(b[col]) + 1) >> 1,
                    (true, true) => {
                        (u16::from(a[col])
                            + u16::from(a[col + 1])
                            + u16::from(b[col])
                            + u16::from(b[col + 1])
                            + 2)
                            >> 2
                    }
                };
                *slot = u8::try_from(sum).unwrap_or(255);
            }
        }
        return luma;
    }

    let (step_x, step_y) = (i32::from(half_x), i32::from(half_y));
    for row in 0..rows {
        for col in 0..16 {
            let x = ref_x.saturating_add(i32::try_from(col).unwrap_or(0));
            let y = ref_y.saturating_add(i32::try_from(row).unwrap_or(0));
            let a = u16::from(sample_y(reference, x, y));
            let b = u16::from(sample_y(reference, x + step_x, y));
            let c = u16::from(sample_y(reference, x, y + step_y));
            let d = u16::from(sample_y(reference, x + step_x, y + step_y));
            if let Some(slot) = luma.get_mut(row * 16 + col) {
                *slot = u8::try_from((a + b + c + d + 2) >> 2).unwrap_or(255);
            }
        }
    }
    luma
}

/// The sum of absolute differences between the macroblock of `cur` at (`mbx`, `mby`) and a prediction of it.
pub(crate) fn sad_prediction(
    cur: &Frame420,
    mbx: usize,
    mby: usize,
    prediction: &[u8; 256],
) -> u32 {
    sad_prediction_rows(cur, (mbx, mby, 16), prediction)
}

/// [`sad_prediction`] of a block `rows` high.
pub(crate) fn sad_prediction_rows(
    cur: &Frame420,
    (mbx, mby, rows): (usize, usize, usize),
    prediction: &[u8; 256],
) -> u32 {
    let width = usize::from(cur.width);
    let mut sum = 0u32;
    for row in 0..rows.min(16) {
        let start = (mby + row) * width + mbx;
        let (Some(line), Some(predicted)) = (
            cur.y.get(start..start + 16),
            prediction.get(row * 16..row * 16 + 16),
        ) else {
            return u32::MAX;
        };
        for (a, b) in line.iter().zip(predicted) {
            sum += u32::from(a.abs_diff(*b));
        }
    }
    sum
}

/// Refines a whole-pixel vector (`best`: dx, dy and its SAD, from [`search_fast`]) to half a pixel: the eight
/// half-pixel places around it that stay inside the picture and inside +/- `range` pixels. Returns the vector in
/// half pixels and its SAD.
pub(crate) fn refine_half(
    cur: &Frame420,
    reference: &Frame420,
    (mbx, mby): (usize, usize),
    best: (i32, i32, u32),
    range: i32,
) -> (i32, i32, u32) {
    refine_half_rows(cur, reference, (mbx, mby, 16), best, range)
}

/// [`refine_half`] of a block `rows` high.
pub(crate) fn refine_half_rows(
    cur: &Frame420,
    reference: &Frame420,
    (mbx, mby, rows): (usize, usize, usize),
    best: (i32, i32, u32),
    range: i32,
) -> (i32, i32, u32) {
    refine_half_cost(cur, reference, (mbx, mby, rows), best, range, &|_, _| 0)
}

/// [`refine_half_rows`] choosing by the error plus `cost` of each half-pixel vector; returns the error alone.
fn refine_half_cost(
    cur: &Frame420,
    reference: &Frame420,
    (mbx, mby, rows): (usize, usize, usize),
    best: (i32, i32, u32),
    range: i32,
    cost: &dyn Fn(i32, i32) -> u32,
) -> (i32, i32, u32) {
    let centre = (best.0.saturating_mul(2), best.1.saturating_mul(2));
    let mut found = (centre.0, centre.1, best.2);
    let mut total = best.2.saturating_add(cost(centre.0, centre.1));
    let Some(win) = Window::rows(reference, (mbx, mby, rows), range.max(0)) else {
        return found;
    };
    // A half-pixel component reads one sample further right or down.
    let fits = |half: i32, min: i32, max: i32| {
        let whole = half >> 1;
        whole >= min && whole + (half & 1) <= max
    };
    for oy in -1..=1 {
        for ox in -1..=1 {
            let (vx, vy) = (centre.0 + ox, centre.1 + oy);
            if (ox, oy) == (0, 0)
                || !fits(vx, win.dx_min, win.dx_max)
                || !fits(vy, win.dy_min, win.dy_max)
            {
                continue;
            }
            let extra = cost(vx, vy);
            let Some(limit) = total.checked_sub(extra) else {
                continue;
            };
            let sad = sad_half_rows(cur, reference, (mbx, mby, rows), (vx, vy), limit);
            if sad < limit {
                found = (vx, vy, sad);
                total = sad.saturating_add(extra);
            }
        }
    }
    found
}

/// The SAD of `rows` rows of the macroblock of `cur` at (`mbx`, `mby`) against `reference` predicted at the vector
/// (`vx`, `vy`) in half pixels (M6.577): [`predict_luma_rows`] and [`sad_prediction_rows`] in one pass with the same
/// arithmetic (the prediction is not stored), stopping at the end of a row once the sum reaches `limit` (a vector no
/// better than the best so far: the sum returned is then `limit` or more). The half-pixel refinement took two thirds
/// of the motion search, most of it writing and reading back the eight predictions.
fn sad_half_rows(
    cur: &Frame420,
    reference: &Frame420,
    (mbx, mby, rows): (usize, usize, usize),
    (vx, vy): (i32, i32),
    limit: u32,
) -> u32 {
    let rows = rows.min(16);
    let width = usize::from(reference.width);
    let height = usize::from(reference.height);
    let (half_x, half_y) = (vx & 1 != 0, vy & 1 != 0);
    let place = |base: usize, half: i32| {
        i32::try_from(base)
            .ok()
            .and_then(|base| base.checked_add(half >> 1))
            .and_then(|at| usize::try_from(at).ok())
    };
    let inside = place(mbx, vx).zip(place(mby, vy)).filter(|(x, y)| {
        x + 16 + usize::from(half_x) <= width
            && y + rows + usize::from(half_y) <= height
            && usize::from(cur.width) == width
    });
    let Some((x, y)) = inside else {
        // At the picture's edge: the prediction with its samples clamped, as before.
        let prediction = predict_luma_rows(reference, (mbx, mby, rows), vx, vy);
        return sad_prediction_rows(cur, (mbx, mby, rows), &prediction);
    };
    let step = usize::from(half_x);
    let mut sum = 0u32;
    for row in 0..rows {
        let top = (y + row) * width + x;
        let bottom = top + if half_y { width } else { 0 };
        let start = (mby + row) * width + mbx;
        let (Some(a), Some(b), Some(line)) = (
            reference.y.get(top..top + 16 + step),
            reference.y.get(bottom..bottom + 16 + step),
            cur.y.get(start..start + 16),
        ) else {
            return u32::MAX;
        };
        let (a0, a1, b0, b1) = (a.iter(), a.iter().skip(step), b.iter(), b.iter().skip(step));
        sum += match (half_x, half_y) {
            (false, false) => line
                .iter()
                .zip(a0)
                .map(|(c, p)| u32::from(c.abs_diff(*p)))
                .sum::<u32>(),
            (true, false) => line
                .iter()
                .zip(a0.zip(a1))
                .map(|(c, (p, q))| {
                    let predicted = (u16::from(*p) + u16::from(*q) + 1) >> 1;
                    u32::from(u16::from(*c).abs_diff(predicted))
                })
                .sum::<u32>(),
            (false, true) => line
                .iter()
                .zip(a0.zip(b0))
                .map(|(c, (p, q))| {
                    let predicted = (u16::from(*p) + u16::from(*q) + 1) >> 1;
                    u32::from(u16::from(*c).abs_diff(predicted))
                })
                .sum::<u32>(),
            (true, true) => line
                .iter()
                .zip(a0.zip(a1).zip(b0.zip(b1)))
                .map(|(c, ((p, q), (r, t)))| {
                    let predicted =
                        (u16::from(*p) + u16::from(*q) + u16::from(*r) + u16::from(*t) + 2) >> 2;
                    u32::from(u16::from(*c).abs_diff(predicted))
                })
                .sum::<u32>(),
        };
        if sum >= limit {
            return sum;
        }
    }
    sum
}

/// M6.659: a B macroblock's interpolated prediction (the average of a forward and a backward one) refined with
/// both vectors together: each vector found on its own is the best for that reference alone, and the average of
/// the two is often better with one moved by half a pixel or so (each reference's error partly cancelling the
/// other's). Each vector in turn moves to the best of its eight half-pixel neighbours while that lowers the
/// average's error plus the two vectors' [`VectorCost`]s, the other kept, for `rounds` rounds or until neither
/// moves. The vectors stay inside `range` of the macroblock and inside the pictures. Returns the two vectors (half
/// pixels) and the average's error (without the costs).
#[allow(clippy::too_many_arguments)]
pub(crate) fn refine_bidirectional(
    cur: &Frame420,
    (past, future): (&Frame420, &Frame420),
    (mbx, mby): (usize, usize),
    (forward, backward): ((i32, i32), (i32, i32)),
    range: i32,
    (forward_cost, backward_cost): (&VectorCost, &VectorCost),
    rounds: usize,
) -> ((i32, i32), (i32, i32), u32) {
    fn average(a: &[u8; 256], b: &[u8; 256]) -> [u8; 256] {
        let mut out = [0u8; 256];
        for ((slot, x), y) in out.iter_mut().zip(a).zip(b) {
            *slot = u8::try_from((u16::from(*x) + u16::from(*y) + 1) >> 1).unwrap_or(u8::MAX);
        }
        out
    }
    let windows = (
        Window::rows(past, (mbx, mby, 16), range.max(0)),
        Window::rows(future, (mbx, mby, 16), range.max(0)),
    );
    // A half-pixel vector inside a window: a half-pixel component reads one sample further right or down.
    let fits = |win: &Option<Window>, (vx, vy): (i32, i32)| {
        win.as_ref().is_some_and(|win| {
            let inside = |half: i32, min: i32, max: i32| {
                let whole = half >> 1;
                whole >= min && whole + (half & 1) <= max
            };
            inside(vx, win.dx_min, win.dx_max) && inside(vy, win.dy_min, win.dy_max)
        })
    };
    let mut vectors = [forward, backward];
    let mut predictions = [
        predict_luma(past, mbx, mby, forward.0, forward.1),
        predict_luma(future, mbx, mby, backward.0, backward.1),
    ];
    let costs = [forward_cost, backward_cost];
    let error = |a: &[u8; 256], b: &[u8; 256]| sad_prediction(cur, mbx, mby, &average(a, b));
    let total = |error: u32, vectors: &[(i32, i32); 2]| {
        error
            .saturating_add(costs[0].of(vectors[0]))
            .saturating_add(costs[1].of(vectors[1]))
    };
    let mut best_error = error(&predictions[0], &predictions[1]);
    let mut best = total(best_error, &vectors);
    for _ in 0..rounds {
        let mut moved = false;
        for side in 0..2 {
            let (reference, win) = if side == 0 {
                (past, &windows.0)
            } else {
                (future, &windows.1)
            };
            // At most a few steps: the vectors found on their own are close.
            for _ in 0..4 {
                let centre = vectors[side];
                let mut step = None;
                for oy in -1..=1 {
                    for ox in -1..=1 {
                        let candidate = (centre.0 + ox, centre.1 + oy);
                        if (ox, oy) == (0, 0) || !fits(win, candidate) {
                            continue;
                        }
                        let prediction =
                            predict_luma(reference, mbx, mby, candidate.0, candidate.1);
                        let candidate_error = if side == 0 {
                            error(&prediction, &predictions[1])
                        } else {
                            error(&predictions[0], &prediction)
                        };
                        let mut tried = vectors;
                        tried[side] = candidate;
                        let candidate_total = total(candidate_error, &tried);
                        if candidate_total < best {
                            best = candidate_total;
                            best_error = candidate_error;
                            step = Some((candidate, prediction));
                        }
                    }
                }
                let Some((vector, prediction)) = step else {
                    break;
                };
                vectors[side] = vector;
                predictions[side] = prediction;
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
    (vectors[0], vectors[1], best_error)
}

/// Predict a macroblock from `reference` using a motion vector in luma half-pel units.
///
/// Chroma vectors are luma vectors divided by two, in chroma half-pel units, with half-pel chroma averaging as
/// required by MPEG-2.
pub(crate) fn predict(
    reference: &Frame420,
    mbx: usize,
    mby: usize,
    mv_x_half: i32,
    mv_y_half: i32,
) -> ([u8; 256], [u8; 64], [u8; 64]) {
    let luma = predict_luma(reference, mbx, mby, mv_x_half, mv_y_half);

    let chroma_width = usize::from(reference.width) / 2;
    let chroma_height = usize::from(reference.height) / 2;

    let chroma_vx = mv_x_half / 2;
    let chroma_vy = mv_y_half / 2;

    let chroma_x = i32::try_from(mbx / 2)
        .unwrap_or(0)
        .saturating_add(chroma_vx / 2);
    let chroma_y = i32::try_from(mby / 2)
        .unwrap_or(0)
        .saturating_add(chroma_vy / 2);

    let fx = chroma_vx % 2;
    let fy = chroma_vy % 2;

    let cb = predict_chroma(
        &reference.cb,
        (chroma_width, chroma_height, 8),
        chroma_x,
        chroma_y,
        fx,
        fy,
    );
    let cr = predict_chroma(
        &reference.cr,
        (chroma_width, chroma_height, 8),
        chroma_x,
        chroma_y,
        fx,
        fy,
    );

    (luma, cb, cr)
}

/// One field of `frame` as a picture of its own (13818-2 6.1.1.4): its lines `parity`, `parity` + 2, … of each plane
/// (0: the top field), half as high.
pub(crate) fn field(frame: &Frame420, parity: usize) -> Frame420 {
    let (w, h) = (usize::from(frame.width), usize::from(frame.height));
    let lines = |plane: &[u8], width: usize, height: usize| -> Vec<u8> {
        (parity..height)
            .step_by(2)
            .flat_map(|row| {
                plane
                    .get(row * width..(row + 1) * width)
                    .unwrap_or(&[])
                    .iter()
                    .copied()
            })
            .collect()
    };
    Frame420 {
        width: frame.width,
        height: frame.height / 2,
        y: lines(&frame.y, w, h),
        cb: lines(&frame.cb, w / 2, h / 2),
        cr: lines(&frame.cr, w / 2, h / 2),
    }
}

/// The 16 x 8 luma and 8 x 4 chroma prediction of one field of the macroblock at (`mbx`, `mby`) of a frame picture
/// (`mby` in the frame's lines) from the reference field `reference` (a [`field`] picture), for a field vector in
/// half pixels (its vertical part in field lines): chroma from the vector halved, toward zero (13818-2 7.6.3.7).
pub(crate) fn predict_field(
    reference: &Frame420,
    (mbx, mby): (usize, usize),
    (mv_x_half, mv_y_half): (i32, i32),
) -> ([u8; 256], [u8; 64], [u8; 64]) {
    let luma = predict_luma_rows(reference, (mbx, mby / 2, 8), mv_x_half, mv_y_half);
    let (chroma_width, chroma_height) = (
        usize::from(reference.width) / 2,
        usize::from(reference.height) / 2,
    );
    let (chroma_vx, chroma_vy) = (mv_x_half / 2, mv_y_half / 2);
    let chroma_x = i32::try_from(mbx / 2)
        .unwrap_or(0)
        .saturating_add(chroma_vx / 2);
    let chroma_y = i32::try_from(mby / 4)
        .unwrap_or(0)
        .saturating_add(chroma_vy / 2);
    let chroma = |plane: &[u8]| {
        predict_chroma(
            plane,
            (chroma_width, chroma_height, 4),
            chroma_x,
            chroma_y,
            chroma_vx % 2,
            chroma_vy % 2,
        )
    };
    (luma, chroma(&reference.cb), chroma(&reference.cr))
}

/// Intra cost of a 16x16 luma block: sum of absolute deviations from the block mean.
pub(crate) fn intra_cost(cur: &Frame420, mbx: usize, mby: usize) -> u32 {
    // A macroblock inside the picture (always, for the encoder's frames): its rows as slices.
    let width = usize::from(cur.width);
    if mbx + 16 <= width && mby + 16 <= usize::from(cur.height) {
        let rows: Option<Vec<&[u8]>> = (0..16)
            .map(|row| {
                let at = (mby + row) * width + mbx;
                cur.y.get(at..at + 16)
            })
            .collect();
        if let Some(rows) = rows {
            let sum: u32 = rows
                .iter()
                .flat_map(|row| row.iter())
                .map(|&v| u32::from(v))
                .sum();
            let mean = sum / 256;
            return rows
                .iter()
                .flat_map(|row| row.iter())
                .map(|&v| u32::from(v).abs_diff(mean))
                .sum();
        }
    }
    let mut sum = 0u32;

    for row in 0..16 {
        for col in 0..16 {
            let x = i32::try_from(mbx + col).unwrap_or(i32::MAX);
            let y = i32::try_from(mby + row).unwrap_or(i32::MAX);
            sum += u32::from(sample_y(cur, x, y));
        }
    }

    let mean = sum / 256;
    let mut cost = 0u32;

    for row in 0..16 {
        for col in 0..16 {
            let x = i32::try_from(mbx + col).unwrap_or(i32::MAX);
            let y = i32::try_from(mby + row).unwrap_or(i32::MAX);
            let value = u32::from(sample_y(cur, x, y));

            cost += value.abs_diff(mean);
        }
    }

    cost
}

#[cfg(test)]
mod tests {
    use super::{predict, search};
    use crate::Frame420;

    fn blank_frame(width: u16, height: u16) -> Frame420 {
        let w = usize::from(width);
        let h = usize::from(height);
        let cw = w / 2;
        let ch = h / 2;

        Frame420 {
            width,
            height,
            y: vec![0u8; w * h],
            cb: vec![0u8; cw * ch],
            cr: vec![0u8; cw * ch],
        }
    }

    /// A picture of varied samples (a fixed pseudo-random pattern).
    fn varied_frame(width: u16, height: u16, seed: u32) -> Frame420 {
        let mut frame = blank_frame(width, height);
        let mut state = seed;
        for sample in &mut frame.y {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            *sample = (state >> 16) as u8;
        }
        frame
    }

    #[test]
    fn the_sad_of_rows_inside_the_picture_is_the_sad_sample_by_sample() {
        // M6.414: rows inside both pictures are compared as slices; the answer is the clamped one's, for blocks of
        // 16 and 8 rows, inside the pictures, at their edges and past them.
        let (cur, reference) = (varied_frame(64, 48, 1), varied_frame(64, 48, 2));
        for rows in [16usize, 8] {
            for (mbx, mby) in [(0usize, 0usize), (16, 16), (48, 48 - rows), (32, 8)] {
                for dy in -20..=20 {
                    for dx in -20..=20 {
                        let mut slow = 0u32;
                        for row in 0..rows {
                            for col in 0..16 {
                                let (x, y) = ((mbx + col) as i32, (mby + row) as i32);
                                let a = super::sample_y(&cur, x, y);
                                let b = super::sample_y(&reference, x + dx, y + dy);
                                slow += u32::from(a.abs_diff(b));
                            }
                        }
                        let fast = super::sad_rows(&cur, &reference, (mbx, mby, rows), dx, dy);
                        assert_eq!(fast, slow, "({mbx}, {mby}) {rows} rows by ({dx}, {dy})");
                    }
                }
            }
            let intra_slow = {
                let samples: Vec<u32> = (0..16)
                    .flat_map(|row| (0..16).map(move |col| (row, col)))
                    .map(|(row, col)| u32::from(super::sample_y(&cur, 16 + col, 16 + row)))
                    .collect();
                let mean = samples.iter().sum::<u32>() / 256;
                samples.iter().map(|v| v.abs_diff(mean)).sum::<u32>()
            };
            assert_eq!(super::intra_cost(&cur, 16, 16), intra_slow);
        }
    }

    #[test]
    fn search_finds_shifted_block() {
        let mut cur = blank_frame(32, 32);
        let mut reference = blank_frame(32, 32);

        for row in 0..16 {
            for col in 0..16 {
                let value = (row * 16 + col) as u8;
                if let Some(slot) = cur.y.get_mut(row * 32 + col) {
                    *slot = value;
                }
                if let Some(slot) = reference.y.get_mut((row + 2) * 32 + (col + 3)) {
                    *slot = value;
                }
            }
        }

        let (dx, dy, sad) = search(&cur, &reference, 0, 0, 15);
        assert_eq!(dx, 3);
        assert_eq!(dy, 2);
        assert_eq!(sad, 0);
    }

    #[test]
    fn predict_odd_luma_vector_averages_chroma() {
        let mut reference = blank_frame(16, 16);

        if let Some(slot) = reference.cb.get_mut(0) {
            *slot = 10;
        }
        if let Some(slot) = reference.cb.get_mut(1) {
            *slot = 20;
        }

        let (_, cb_pred, _) = predict(&reference, 0, 0, 2, 0);
        assert_eq!(cb_pred.first().copied(), Some(15));
    }

    /// A frame whose luma is `f(x, y)`.
    fn frame_of(width: u16, height: u16, f: impl Fn(usize, usize) -> u8) -> Frame420 {
        let mut frame = blank_frame(width, height);
        for y in 0..usize::from(height) {
            for x in 0..usize::from(width) {
                frame.y[y * usize::from(width) + x] = f(x, y);
            }
        }
        frame
    }

    /// M12.12: an odd vector component averages a sample with its right (lower) neighbour, rounding up; the whole
    /// part is the floor, so -3 half pixels is two pixels back and half a pixel forward.
    #[test]
    fn predict_luma_averages_at_half_pixels() {
        let reference = frame_of(64, 64, |x, y| (x * 3 + y * 5) as u8);
        let at = |x: usize, y: usize| u16::from(reference.y[y * 64 + x]);
        let whole = super::predict_luma(&reference, 16, 16, 4, -2);
        assert_eq!(u16::from(whole[0]), at(18, 15));
        let right = super::predict_luma(&reference, 16, 16, 1, 0);
        assert_eq!(u16::from(right[0]), (at(16, 16) + at(17, 16) + 1) >> 1);
        let back = super::predict_luma(&reference, 16, 16, -3, 0);
        assert_eq!(u16::from(back[0]), (at(14, 16) + at(15, 16) + 1) >> 1);
        let both = super::predict_luma(&reference, 16, 16, 1, -1);
        assert_eq!(
            u16::from(both[17]),
            (at(17, 16) + at(18, 16) + at(17, 17) + at(18, 17) + 2) >> 2
        );
        // At the picture's edge the samples outside repeat the edge (never read by a vector the search gives).
        let edge = super::predict_luma(&reference, 48, 48, 1, 1);
        assert_eq!(u16::from(edge[255]), at(63, 63));
    }

    /// M6.577: the fused half-pixel SAD is the SAD of the stored prediction, for every half-pixel phase, block height
    /// and place (inside and at the picture's edges), and stops no lower than its limit.
    #[test]
    fn the_fused_half_pixel_sad_is_the_predictions() {
        let textured = |width: u16, height: u16, seed: u32| {
            let mut frame = blank_frame(width, height);
            let mut state = seed;
            for sample in &mut frame.y {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                *sample = u8::try_from((state >> 16) % 220 + 16).unwrap_or(16);
            }
            frame
        };
        let (cur, reference) = (textured(64, 48, 7), textured(64, 48, 99));
        for rows in [16, 8] {
            for (mbx, mby) in [(16, 16), (0, 0), (48, 32), (32, 0)] {
                for vy in -5..=5 {
                    for vx in -5..=5 {
                        let prediction =
                            super::predict_luma_rows(&reference, (mbx, mby, rows), vx, vy);
                        let stored =
                            super::sad_prediction_rows(&cur, (mbx, mby, rows), &prediction);
                        let fused = super::sad_half_rows(
                            &cur,
                            &reference,
                            (mbx, mby, rows),
                            (vx, vy),
                            u32::MAX,
                        );
                        assert_eq!(
                            fused, stored,
                            "rows {rows} at ({mbx}, {mby}) vector ({vx}, {vy})"
                        );
                        let limit = stored / 2;
                        let stopped = super::sad_half_rows(
                            &cur,
                            &reference,
                            (mbx, mby, rows),
                            (vx, vy),
                            limit,
                        );
                        assert!(
                            stopped >= limit,
                            "stopped below its limit: {stopped} < {limit}"
                        );
                    }
                }
            }
        }
    }

    /// The refinement finds a picture moved by half a pixel, and stays inside the picture and the range.
    #[test]
    fn refine_half_finds_half_pixel_motion() {
        let texture = |x: usize, y: usize| ((x * 37 + y * 11 + (x * y) % 13) % 200) as u8 + 20;
        let reference = frame_of(64, 64, texture);
        // The current picture is the reference half a pixel to the right and down.
        let current = frame_of(64, 64, |x, y| {
            let sum = u16::from(texture(x, y))
                + u16::from(texture(x + 1, y))
                + u16::from(texture(x, y + 1))
                + u16::from(texture(x + 1, y + 1));
            ((sum + 2) >> 2) as u8
        });
        let whole = (0, 0, super::sad_block(&current, &reference, 16, 16, 0, 0));
        assert!(whole.2 > 0);
        assert_eq!(
            super::refine_half(&current, &reference, (16, 16), whole, 15),
            (1, 1, 0)
        );

        // In the last macroblock there is nothing to the right or below to average with: only vectors back.
        let corner = (0, 0, u32::MAX);
        let (vx, vy, _) = super::refine_half(&current, &reference, (48, 48), corner, 15);
        assert!(vx <= 0 && vy <= 0, "({vx}, {vy})");
        // With no range the vector stays.
        assert_eq!(
            super::refine_half(&current, &reference, (16, 16), (0, 0, 7), 0),
            (0, 0, 7)
        );
    }
    /// M6.659: where every vector predicts as well (a flat picture), the costed search takes the vector that costs
    /// the fewest bits, its predictor; without a cost, no motion.
    #[test]
    fn a_vector_costs_its_bits() {
        let flat = frame_of(64, 64, |_, _| 100);
        let cost = super::VectorCost {
            pmv: (6, -4),
            lambda: 4,
            f_code: 2,
            zero_free: false,
        };
        let starts = [(3, -2)];
        let found = super::search_costed(&flat, &flat, (16, 16), (15, true), &starts, &cost);
        assert_eq!(found, (6, -4, 0));
        let free = super::VectorCost { lambda: 0, ..cost };
        let found = super::search_costed(&flat, &flat, (16, 16), (15, true), &starts, &free);
        assert_eq!(found, (0, 0, 0));
        // A vector's cost is its bits times the weight; the predictor itself costs one bit a component.
        assert_eq!(cost.of((6, -4)), 4 * 2);
        assert!(cost.of((8, -4)) > cost.of((6, -4)));
        // In a P picture no motion costs nothing (the macroblock may be skipped): it wins the tie.
        let skippable = super::VectorCost {
            zero_free: true,
            ..cost
        };
        let found = super::search_costed(&flat, &flat, (16, 16), (15, true), &starts, &skippable);
        assert_eq!(found, (0, 0, 0));
    }

    /// M6.659: a picture that is the average of two references moved apart is predicted exactly once both vectors
    /// are refined together, from a forward vector a pixel off.
    #[test]
    fn the_two_vectors_of_an_average_are_refined_together() {
        let first = |x: usize, y: usize| ((x * 37 + y * 11 + (x * y) % 13) % 200) as u8 + 20;
        let second = |x: usize, y: usize| ((x * 7 + y * 29 + (x + y * y) % 17) % 180) as u8 + 30;
        let past = frame_of(64, 64, first);
        let future = frame_of(64, 64, second);
        // The past one pixel to the right, the future one pixel to the left, averaged rounding up.
        let current = frame_of(64, 64, |x, y| {
            let a = u16::from(first(x + 1, y));
            let b = u16::from(second(x.saturating_sub(1), y));
            ((a + b + 1) >> 1) as u8
        });
        let free = super::VectorCost {
            pmv: (0, 0),
            lambda: 0,
            f_code: 2,
            zero_free: false,
        };
        let start = ((0, 0), (-2, 0));
        let ((forward, backward), error) = {
            let (f, b, e) = super::refine_bidirectional(
                &current,
                (&past, &future),
                (16, 16),
                start,
                15,
                (&free, &free),
                1,
            );
            ((f, b), e)
        };
        assert_eq!((forward, backward, error), ((2, 0), (-2, 0), 0));
        // Without a round the vectors stay, and their average is off.
        let (f, b, e) = super::refine_bidirectional(
            &current,
            (&past, &future),
            (16, 16),
            start,
            15,
            (&free, &free),
            0,
        );
        assert_eq!((f, b), start);
        assert!(e > 0);
    }
}
