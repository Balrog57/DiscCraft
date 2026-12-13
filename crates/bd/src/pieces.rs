//! Where the picture of a page of interactive graphics goes: into its buttons' states and into pieces beside them.
//!
//! The objects of a page must not overlap, and each is at least [`MIN_OBJECT_SIDE`] pixels each way. So a gap between
//! two buttons that is narrower than that is in no piece: one of the buttons takes it in. (M6.897: the picture was
//! not shown there.)

use std::collections::BTreeSet;

/// The smallest an interactive graphics object is each way (BD-ROM: 8 to 4096 pixels; Encore refuses a build with a
/// smaller one, "Spec 9.14.4.2.2.2.1.1.1").
pub(crate) const MIN_OBJECT_SIDE: u16 = 8;

/// A rectangle of the frame: left, top, width, height.
pub(crate) type Rect = (u16, u16, u16, u16);

/// The picture: the palette ids of a frame `width` pixels wide, row by row (0: nothing is drawn).
#[derive(Clone, Copy)]
pub(crate) struct Drawn<'a> {
    /// The frame's width.
    pub(crate) width: usize,
    /// The pixels.
    pub(crate) ids: &'a [u8],
}

/// Where the picture goes ([`lay_out`]).
#[derive(Debug)]
pub(crate) struct Layout {
    /// The buttons, in their order: each as it was, or with the narrow gaps beside it.
    pub(crate) buttons: Vec<Rect>,
    /// The pieces beside them, each shrunk to what it shows.
    pub(crate) pieces: Vec<Rect>,
}

/// How often the pieces are laid out anew with a button wider ([`lay_out`]).
const MOST_TRIES: usize = 64;

/// Lays the picture out in the rectangles of the buttons and in pieces beside them. None overlaps another (as long as
/// the buttons do not), and the pieces are at least [`MIN_OBJECT_SIDE`] each way. All of it is in one of them, but for
/// a few pixels where several narrow gaps meet.
pub(crate) fn lay_out(buttons: &[Rect], drawn: Drawn<'_>) -> Layout {
    let mut grid = Grid::new(buttons, drawn);
    let mut buttons: Vec<Span> = buttons.iter().map(|rect| grid.span(*rect)).collect();
    for button in &buttons {
        grid.take(*button);
    }
    grid.close_gaps(&mut buttons);
    let mut placed = grid.clone().place(buttons.clone());
    let mut best = placed.clone();
    for _ in 0..MOST_TRIES {
        // Something is left: once more, with the button beside it wider.
        let Some((index, wider)) = grid.wider_button(&buttons, &placed) else {
            break;
        };
        grid.take(wider);
        if let Some(button) = buttons.get_mut(index) {
            *button = wider;
        }
        placed = grid.clone().place(buttons.clone());
        if placed.left() < best.left() {
            best = placed.clone();
        }
    }
    let mut pieces: Vec<Rect> = best
        .pieces
        .iter()
        .filter_map(|piece| drawn.shrink(grid.pixels(*piece)))
        .collect();
    pieces.sort_unstable_by_key(|(x, y, ..)| (*y, *x));
    Layout {
        buttons: best.buttons.iter().map(|span| grid.rect(*span)).collect(),
        pieces,
    }
}

impl Drawn<'_> {
    /// The frame's height.
    fn height(self) -> usize {
        self.ids.len() / self.width.max(1)
    }

    /// The pixels `x0..x1` by `y0..y1` shrunk to what they show, at least [`MIN_OBJECT_SIDE`] each way where there is
    /// the room. `None`: they show nothing.
    fn shrink(self, (x0, y0, x1, y1): (usize, usize, usize, usize)) -> Option<Rect> {
        let mut columns: Option<(usize, usize)> = None;
        let mut rows: Option<(usize, usize)> = None;
        for y in y0..y1 {
            let Some(row) = self.ids.get(y * self.width + x0..y * self.width + x1) else {
                continue;
            };
            let Some(first) = row.iter().position(|id| *id != 0) else {
                continue;
            };
            let last = row.iter().rposition(|id| *id != 0).unwrap_or(first);
            let (a, b) = columns.unwrap_or((x0 + first, x0 + last));
            columns = Some((a.min(x0 + first), b.max(x0 + last)));
            rows = Some((rows.map_or(y, |(first, _)| first), y));
        }
        let (x, width) = at_least(columns?, (x0, x1))?;
        let (y, height) = at_least(rows?, (y0, y1))?;
        Some((x, y, width, height))
    }
}

/// The pixels `first..=last` as a place and a length, grown to [`MIN_OBJECT_SIDE`] inside `lo..hi`.
fn at_least((first, last): (usize, usize), (lo, hi): (usize, usize)) -> Option<(u16, u16)> {
    let side = usize::from(MIN_OBJECT_SIDE).min(hi.saturating_sub(lo));
    let length = (last.checked_sub(first)? + 1).max(side);
    let start = first.min(hi.checked_sub(length)?).max(lo);
    Some((u16::try_from(start).ok()?, u16::try_from(length).ok()?))
}

/// The four sides of a rectangle.
#[derive(Clone, Copy)]
enum Side {
    Left,
    Top,
    Right,
    Bottom,
}

impl Side {
    const ALL: [Side; 4] = [Side::Left, Side::Top, Side::Right, Side::Bottom];
}

/// A rectangle of the [`Grid`]'s cells: the columns `x0..x1` and the rows `y0..y1`.
#[derive(Clone, Copy, Debug)]
struct Span {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

impl Span {
    fn is_empty(&self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }

    /// The smallest span with both in it.
    fn with(self, other: Span) -> Span {
        Span {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }
}

/// The buttons, some of them wider, and the pieces beside them ([`Grid::place`]).
#[derive(Clone)]
struct Placed {
    buttons: Vec<Span>,
    pieces: Vec<Span>,
    /// What they leave.
    grid: Grid,
}

impl Placed {
    /// How many pixels of the picture are in no button and no piece.
    fn left(&self) -> usize {
        let cells = self.grid.taken.iter().zip(&self.grid.shown);
        cells
            .map(|(taken, shown)| if *taken { 0 } else { *shown })
            .sum()
    }
}

/// A part of a button or of a piece that takes in what is beside it.
struct Taking {
    /// How many pixels of the picture that is.
    shown: usize,
    /// Which one: the buttons, then the pieces.
    index: usize,
    /// The part of it.
    part: Span,
    /// The part with what it takes in.
    wider: Span,
}

/// The frame cut at every side of the buttons.
#[derive(Clone)]
struct Grid {
    /// The columns' sides, from 0 to the frame's width.
    xs: Vec<usize>,
    /// The rows' sides, from 0 to the frame's height.
    ys: Vec<usize>,
    /// Whether each cell is in a button or in a piece, row by row.
    taken: Vec<bool>,
    /// How many pixels of the picture each cell has.
    shown: Vec<usize>,
}

impl Grid {
    fn new(buttons: &[Rect], drawn: Drawn<'_>) -> Self {
        let (width, height) = (drawn.width, drawn.height());
        let mut xs = BTreeSet::from([0, width]);
        let mut ys = BTreeSet::from([0, height]);
        for &(x, y, w, h) in buttons {
            let (x, y) = (usize::from(x), usize::from(y));
            xs.extend([x.min(width), (x + usize::from(w)).min(width)]);
            ys.extend([y.min(height), (y + usize::from(h)).min(height)]);
        }
        let (xs, ys) = (Vec::from_iter(xs), Vec::from_iter(ys));
        let (columns, rows) = (xs.len() - 1, ys.len() - 1);
        let mut shown = vec![0_usize; columns * rows];
        for (row, top) in ys.windows(2).enumerate() {
            for y in top[0]..top[1] {
                for (column, side) in xs.windows(2).enumerate() {
                    let pixels = drawn.ids.get(y * width + side[0]..y * width + side[1]);
                    let count = pixels.map_or(0, |ids| ids.iter().filter(|id| **id != 0).count());
                    if let Some(cell) = shown.get_mut(row * columns + column) {
                        *cell += count;
                    }
                }
            }
        }
        Self {
            taken: vec![false; columns * rows],
            xs,
            ys,
            shown,
        }
    }

    fn columns(&self) -> usize {
        self.xs.len() - 1
    }

    fn rows(&self) -> usize {
        self.ys.len() - 1
    }

    /// The cells of a button's rectangle.
    fn span(&self, (x, y, width, height): Rect) -> Span {
        let at = |sides: &[usize], place: usize| sides.partition_point(|side| *side < place);
        let (x, y) = (usize::from(x), usize::from(y));
        let (columns, rows) = (self.columns(), self.rows());
        Span {
            x0: at(&self.xs, x).min(columns),
            y0: at(&self.ys, y).min(rows),
            x1: at(&self.xs, x + usize::from(width)).min(columns),
            y1: at(&self.ys, y + usize::from(height)).min(rows),
        }
    }

    /// The pixels of `span`: left, top, right, bottom.
    fn pixels(&self, span: Span) -> (usize, usize, usize, usize) {
        let at = |sides: &[usize], index: usize| sides.get(index).copied().unwrap_or(0);
        (
            at(&self.xs, span.x0),
            at(&self.ys, span.y0),
            at(&self.xs, span.x1),
            at(&self.ys, span.y1),
        )
    }

    /// The pixels of `span` as a rectangle.
    fn rect(&self, span: Span) -> Rect {
        let (x0, y0, x1, y1) = self.pixels(span);
        let short = |length: usize| u16::try_from(length).unwrap_or(u16::MAX);
        (
            short(x0),
            short(y0),
            short(x1.saturating_sub(x0)),
            short(y1.saturating_sub(y0)),
        )
    }

    /// The cells of `span`.
    fn cells(&self, span: Span) -> impl Iterator<Item = usize> + use<> {
        let columns = self.columns();
        (span.y0..span.y1).flat_map(move |y| (span.x0..span.x1).map(move |x| y * columns + x))
    }

    fn take(&mut self, span: Span) {
        for cell in self.cells(span) {
            if let Some(taken) = self.taken.get_mut(cell) {
                *taken = true;
            }
        }
    }

    /// How many pixels of the picture the cells of `span` have. `None`: one of them is taken.
    fn free(&self, span: Span) -> Option<usize> {
        self.cells(span).try_fold(0, |sum, cell| {
            let taken = self.taken.get(cell).copied().unwrap_or(true);
            (!taken).then(|| sum + self.shown.get(cell).copied().unwrap_or(0))
        })
    }

    /// How many pixels of the picture the cells of `span` have that are not taken.
    fn left(&self, span: Span) -> usize {
        let free = |cell: &usize| !self.taken.get(*cell).copied().unwrap_or(true);
        let cells = self.cells(span).filter(free);
        cells.filter_map(|cell| self.shown.get(cell)).sum()
    }

    /// The cells along one side of `span`, one deep. `None`: the frame ends there.
    fn along(&self, span: Span, side: Side) -> Option<Span> {
        let Span { x0, y0, x1, y1 } = span;
        let (x0, y0, x1, y1) = match side {
            Side::Left => (x0.checked_sub(1)?, y0, x0, y1),
            Side::Top => (x0, y0.checked_sub(1)?, x1, y0),
            Side::Right => (x1, y0, Some(x1 + 1).filter(|x| *x <= self.columns())?, y1),
            Side::Bottom => (x0, y1, x1, Some(y1 + 1).filter(|y| *y <= self.rows())?),
        };
        Some(Span { x0, y0, x1, y1 })
    }

    /// How many pixels `span` has each way.
    fn size(&self, span: Span) -> (usize, usize) {
        let (x0, y0, x1, y1) = self.pixels(span);
        (x1.saturating_sub(x0), y1.saturating_sub(y0))
    }

    /// Every button takes in what is between it and the next one (or the frame's side) where that is narrower than a
    /// piece can be and the page draws something there.
    fn close_gaps(&mut self, buttons: &mut [Span]) {
        let least = usize::from(MIN_OBJECT_SIDE);
        let mut grown = true;
        while grown {
            grown = false;
            for button in buttons.iter_mut() {
                for side in Side::ALL {
                    let (mut wider, mut shown) = (*button, 0);
                    while let Some(strip) = self.along(wider, side)
                        && let Some(pixels) = self.free(strip)
                    {
                        wider = wider.with(strip);
                        shown += pixels;
                    }
                    let (before, after) = (self.size(*button), self.size(wider));
                    if shown > 0 && after.0 - before.0 < least && after.1 - before.1 < least {
                        *button = wider;
                        self.take(wider);
                        grown = true;
                    }
                }
            }
        }
    }

    /// The pieces beside `buttons`: the largest first, and then what is left in those and in the buttons.
    fn place(mut self, mut buttons: Vec<Span>) -> Placed {
        let mut pieces = Vec::new();
        while let Some(piece) = self.largest_piece() {
            self.take(piece);
            pieces.push(piece);
        }
        self.take_the_rest_in(&mut buttons, &mut pieces);
        Placed {
            buttons,
            pieces,
            grid: self,
        }
    }

    /// The button that takes in the most of what `placed` left, made less than [`MIN_OBJECT_SIDE`] wider or higher
    /// for it. `None`: nothing is left beside a button.
    fn wider_button(&self, buttons: &[Span], placed: &Placed) -> Option<(usize, Span)> {
        let least = usize::from(MIN_OBJECT_SIDE);
        let mut best: Option<(usize, usize, Span)> = None;
        for (index, button) in buttons.iter().enumerate() {
            let before = self.size(*button);
            for side in Side::ALL {
                let (mut wider, mut left) = (*button, 0);
                while let Some(strip) = self.along(wider, side)
                    && self.free(strip).is_some()
                {
                    wider = wider.with(strip);
                    let after = self.size(wider);
                    if after.0 - before.0 >= least || after.1 - before.1 >= least {
                        break;
                    }
                    left += placed.grid.left(strip);
                    if left > best.map_or(0, |(most, ..)| most) {
                        best = Some((left, index, wider));
                    }
                }
            }
        }
        best.map(|(_, index, wider)| (index, wider))
    }

    /// The free rectangle that shows the most of the picture, at least [`MIN_OBJECT_SIDE`] each way. `None`: there is
    /// none that shows something.
    fn largest_piece(&self) -> Option<Span> {
        let least = usize::from(MIN_OBJECT_SIDE);
        let mut best: Option<(usize, Span)> = None;
        for y0 in 0..self.rows() {
            // What each column shows from `y0` down, while all of it is free.
            let mut columns = vec![Some(0_usize); self.columns()];
            for y1 in y0 + 1..=self.rows() {
                for (x, column) in columns.iter_mut().enumerate() {
                    let cell = Span {
                        x0: x,
                        y0: y1 - 1,
                        x1: x + 1,
                        y1,
                    };
                    *column = column.and_then(|shown| Some(shown + self.free(cell)?));
                }
                let mut x0 = 0;
                for run in columns.chunk_by(|a, b| a.is_some() == b.is_some()) {
                    let x1 = x0 + run.len();
                    let span = Span { x0, y0, x1, y1 };
                    let shown = run.iter().flatten().sum::<usize>();
                    let (width, height) = self.size(span);
                    let wanted = shown > best.map_or(0, |(most, _)| most);
                    if wanted && width >= least && height >= least {
                        best = Some((shown, span));
                    }
                    x0 = x1;
                }
            }
        }
        best.map(|(_, span)| span)
    }

    /// What is in no piece yet goes to the button, the piece or the part of a piece beside it that takes in the most of
    /// it: a piece is cut in up to three for that.
    fn take_the_rest_in(&mut self, buttons: &mut [Span], pieces: &mut Vec<Span>) {
        while let Some(taking) = self.best_taking(buttons, pieces) {
            self.take(taking.wider);
            if let Some(button) = buttons.get_mut(taking.index) {
                *button = taking.wider;
                continue;
            }
            let Some(piece) = pieces.get_mut(taking.index - buttons.len()) else {
                return;
            };
            let (whole, part) = (std::mem::replace(piece, taking.wider), taking.part);
            let others = [
                Span {
                    x1: part.x0,
                    ..whole
                },
                Span {
                    x0: part.x1,
                    ..whole
                },
                Span {
                    y1: part.y0,
                    ..whole
                },
                Span {
                    y0: part.y1,
                    ..whole
                },
            ];
            pieces.extend(others.iter().filter(|span| !span.is_empty()));
        }
    }

    /// The button, the piece or the part of one that takes in the most of what is left beside it.
    fn best_taking(&self, buttons: &[Span], pieces: &[Span]) -> Option<Taking> {
        let mut best: Option<Taking> = None;
        let mut look = |index: usize, part: Span, side: Side| {
            let (mut wider, mut shown) = (part, 0);
            while shown == 0
                && let Some(strip) = self.along(wider, side)
                && let Some(pixels) = self.free(strip)
            {
                wider = wider.with(strip);
                shown = pixels;
            }
            if shown > best.as_ref().map_or(0, |best| best.shown) {
                best = Some(Taking {
                    shown,
                    index,
                    part,
                    wider,
                });
            }
        };
        for (index, span) in buttons.iter().chain(pieces).enumerate() {
            for side in Side::ALL {
                look(index, *span, side);
            }
        }
        for (index, piece) in pieces.iter().enumerate() {
            let index = buttons.len() + index;
            for (x0, x1) in self.parts(&self.xs, piece.x0, piece.x1) {
                let part = Span { x0, x1, ..*piece };
                look(index, part, Side::Top);
                look(index, part, Side::Bottom);
            }
            for (y0, y1) in self.parts(&self.ys, piece.y0, piece.y1) {
                let part = Span { y0, y1, ..*piece };
                look(index, part, Side::Left);
                look(index, part, Side::Right);
            }
        }
        best
    }

    /// The parts of `from..to` between two of the `sides` that are a piece's size and leave that or nothing on both
    /// sides.
    fn parts(&self, sides: &[usize], from: usize, to: usize) -> Vec<(usize, usize)> {
        let at = |index: usize| sides.get(index).copied().unwrap_or(0);
        let enough = |a: usize, b: usize| at(b).saturating_sub(at(a)) >= MIN_OBJECT_SIDE.into();
        let mut found = Vec::new();
        for a in (from..to).filter(|a| *a == from || enough(from, *a)) {
            let ends = (a + 1..=to).filter(|b| *b == to || enough(*b, to));
            found.extend(ends.filter(|b| enough(a, *b)).map(|b| (a, b)));
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::{Drawn, Layout, MIN_OBJECT_SIDE, Rect, lay_out};

    /// How many drawn pixels are in no rectangle; panics when two overlap, one is too small or is outside.
    fn left_out(layout: &Layout, drawn: Drawn<'_>) -> usize {
        let mut covered = vec![false; drawn.ids.len()];
        let least = MIN_OBJECT_SIDE;
        for &(x, y, width, height) in layout.buttons.iter().chain(&layout.pieces) {
            assert!(width >= least && height >= least, "{layout:?}");
            for row in usize::from(y)..usize::from(y + height) {
                for col in usize::from(x)..usize::from(x + width) {
                    assert!(col < drawn.width, "{layout:?}");
                    let pixel = &mut covered[row * drawn.width + col];
                    assert!(!*pixel, "two overlap at {col},{row}: {layout:?}");
                    *pixel = true;
                }
            }
        }
        let pixels = drawn.ids.iter().zip(&covered);
        pixels.filter(|(id, in_one)| **id != 0 && !**in_one).count()
    }

    /// A line one pixel high above the buttons grows to a piece's size, and one in the gap of 3 pixels between two
    /// buttons is in one of them (it was left out).
    #[test]
    fn a_line_in_a_narrow_gap_is_in_a_button() {
        let width = 64;
        let mut ids = vec![0_u8; width * 40];
        for x in 0..width {
            ids[2 * width + x] = 1;
        }
        for y in 10..30 {
            ids[y * width + 21] = 1;
        }
        let drawn = Drawn { width, ids: &ids };
        let layout = lay_out(&[(0, 10, 20, 20), (23, 10, 20, 20)], drawn);
        assert_eq!(left_out(&layout, drawn), 0);
        assert_eq!(layout.buttons, [(0, 10, 23, 20), (23, 10, 20, 20)]);
        assert_eq!(layout.pieces, [(0, 2, 64, 8)]);
    }

    /// Where nothing is drawn beside the buttons they stay as they are, and there is no piece.
    #[test]
    fn an_empty_gap_stays_empty() {
        let width = 64;
        let mut ids = vec![0_u8; width * 40];
        ids[15 * width + 5] = 1;
        let buttons = [(0, 10, 20, 20), (23, 10, 20, 20)];
        let layout = lay_out(&buttons, Drawn { width, ids: &ids });
        assert_eq!(layout.buttons, buttons);
        assert!(layout.pieces.is_empty());
    }

    /// A panel over a small frame, with up to 8 buttons a few pixels apart or a few pixels off: it is in the buttons and
    /// the pieces but for a few specks, however the buttons lie.
    #[test]
    fn all_of_a_panel_is_shown() {
        let mut state = 20_261_213_u32;
        let mut random = |below: u16| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            u16::try_from((state >> 16) % u32::from(below)).unwrap_or(0)
        };
        let (width, height) = (240_u16, 160_u16);
        let ids = vec![1_u8; usize::from(width) * usize::from(height)];
        let drawn = Drawn {
            width: usize::from(width),
            ids: &ids,
        };
        let (mut sum, mut worst, mut most) = (0, 0, 0);
        for _ in 0..400 {
            let mut buttons: Vec<Rect> = Vec::new();
            for _ in 0..60 {
                let (w, h) = (8 + random(60), 8 + random(30));
                let rect = match buttons.get(usize::from(random(12))) {
                    Some(&(x, y, w0, _)) if random(2) == 0 => (
                        x + w0 + random(12),
                        (y + 6).saturating_sub(random(12)),
                        w,
                        h,
                    ),
                    Some(&(x, y, _, h0)) => (
                        (x + 6).saturating_sub(random(12)),
                        y + h0 + random(12),
                        w,
                        h,
                    ),
                    None => (random(width), random(height), w, h),
                };
                let (x, y, w, h) = rect;
                let apart = buttons
                    .iter()
                    .all(|b| x + w <= b.0 || b.0 + b.2 <= x || y + h <= b.1 || b.1 + b.3 <= y);
                if apart && x + w <= width && y + h <= height && buttons.len() < 8 {
                    buttons.push(rect);
                }
            }
            let layout = lay_out(&buttons, drawn);
            let left = left_out(&layout, drawn);
            (sum, worst) = (sum + left, worst.max(left));
            most = most.max(layout.pieces.len());
        }
        assert!(sum <= 600 && worst <= 100, "{sum} pixels, {worst} in one");
        assert!(most <= 30, "{most} pieces");
    }
}
