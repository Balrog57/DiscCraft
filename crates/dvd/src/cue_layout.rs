//! M6.805: subtitles of one track that are on the screen at the same time.
//!
//! A subtitle file may show two subtitles at once (two people speaking, a sign over a line of dialogue, the layers of
//! an ASS file, or simply times that run into each other), and its players draw them all. A disc's subtitle stream
//! holds one picture at a time: on a DVD a subpicture unit takes the place of the one before it, and a Blu-ray's
//! display sets follow one another. So the track is cut where a subtitle appears or goes, and each stretch gets one
//! picture of all that it shows.
//!
//! A subtitle that would lie on one already there moves clear of it (up from the lower half of the frame, down from
//! the upper half) and keeps that place while it is shown, so that no line jumps when another appears or goes. When
//! one runs into the next by less than [`SHORT`], it ends where the next starts: the two lines were meant to follow
//! one another.

use disccraft_menu::subtitle::CueBitmap;
use disccraft_project::Tick;

/// An overlap shorter than this (0.4 seconds, the shortest subtitle of the Timeline) is cut off the earlier subtitle.
const SHORT: i64 = 254_016_000_000 / 10 * 4;
/// The most subtitles shown together; one more takes the oldest off the screen.
const MOST_TOGETHER: usize = 6;
/// The most pixels of the pictures made of several subtitles in one track (a file from outside can overlap any number
/// of them): past that only the latest subtitle is shown.
const MOST_PIXELS: usize = 512 << 20;

/// A subtitle drawn for the disc's frame.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Drawn<L> {
    pub(crate) start: Tick,
    pub(crate) end: Tick,
    pub(crate) bitmap: CueBitmap,
    /// It stays where it is (a picture subtitle has its own place in the frame).
    pub(crate) fixed: bool,
    /// What its pixel values are drawn in.
    pub(crate) look: L,
    /// The next picture takes its place at once and still shows some of this one's subtitles, so it must not go off
    /// the screen before that.
    pub(crate) runs_on: bool,
}

impl<L> Drawn<L> {
    /// The same picture at the same place.
    fn same_picture(&self, other: &Self) -> bool
    where
        L: PartialEq,
    {
        self.look == other.look && self.bitmap == other.bitmap
    }
}

/// The track's subtitles as pictures that follow one another, in time order, none shown while another is. Subtitles
/// that do not overlap stay as they are. Pictures that show several subtitles take the look of the one there first.
pub(crate) fn one_at_a_time<L: Copy + PartialEq>(
    mut cues: Vec<Drawn<L>>,
    frame_height: u16,
) -> Vec<Drawn<L>> {
    cues.retain(|cue| cue.end > cue.start);
    cues.sort_by_key(|cue| cue.start);
    let apart = cues
        .windows(2)
        .all(|pair| matches!(pair, [earlier, later] if earlier.end <= later.start));
    if apart {
        return cues;
    }
    let mut kept = placed(cues, frame_height);
    kept.retain(|cue| cue.end > cue.start);
    stretches(&kept, frame_height)
}

/// The subtitles (sorted by start) with the same picture shown twice at once made one, short overlaps cut off, at
/// most [`MOST_TOGETHER`] at a time, and each moved clear of those shown when it appears.
fn placed<L: Copy + PartialEq>(cues: Vec<Drawn<L>>, frame_height: u16) -> Vec<Drawn<L>> {
    let mut kept: Vec<Drawn<L>> = Vec::with_capacity(cues.len());
    // Those of `kept` still shown when the next one starts, the oldest first.
    let mut shown: Vec<usize> = Vec::new();
    for mut cue in cues {
        shown.retain(|index| kept.get(*index).is_some_and(|other| other.end > cue.start));
        let mut again = false;
        for index in &shown {
            let Some(other) = kept.get_mut(*index) else {
                continue;
            };
            if other.same_picture(&cue) {
                other.end = other.end.max(cue.end);
                again = true;
                break;
            }
            let over = other.end.0.saturating_sub(cue.start.0);
            let alone = cue.start.0.saturating_sub(other.start.0);
            if over < SHORT && alone >= SHORT && other.end <= cue.end {
                other.end = cue.start;
            }
        }
        if again {
            continue;
        }
        shown.retain(|index| kept.get(*index).is_some_and(|other| other.end > cue.start));
        while shown.len() >= MOST_TOGETHER {
            let oldest = shown.remove(0);
            if let Some(other) = kept.get_mut(oldest) {
                other.end = cue.start;
            }
        }
        if !cue.fixed {
            let others: Vec<&CueBitmap> = shown
                .iter()
                .filter_map(|index| kept.get(*index).map(|other| &other.bitmap))
                .collect();
            cue.bitmap.y = clear_of(&cue.bitmap, &others, frame_height);
        }
        shown.push(kept.len());
        kept.push(cue);
    }
    kept
}

/// Where `bitmap` goes so that it lies on none of `others`: its own place when that is free, else the nearest free one
/// up from it (down from it in the upper half of the frame). Its own place when there is no room.
fn clear_of(bitmap: &CueBitmap, others: &[&CueBitmap], frame_height: u16) -> u16 {
    let (left, right) = (
        u32::from(bitmap.x),
        u32::from(bitmap.x) + u32::from(bitmap.width),
    );
    let height = u32::from(bitmap.height);
    let gap = u32::from(frame_height) / 120;
    let up = u32::from(bitmap.y) * 2 + height >= u32::from(frame_height);
    let mut y = u32::from(bitmap.y);
    // Each step leaves at least one of the others behind.
    for _ in 0..=others.len() {
        let in_the_way = others.iter().find(|other| {
            let (top, bottom) = (
                u32::from(other.y),
                u32::from(other.y) + u32::from(other.height),
            );
            u32::from(other.x) < right
                && u32::from(other.x) + u32::from(other.width) > left
                && top < y + height
                && bottom > y
        });
        let Some(other) = in_the_way else {
            return u16::try_from(y).unwrap_or(bitmap.y);
        };
        let moved = if up {
            u32::from(other.y).checked_sub(height + gap)
        } else {
            let below = u32::from(other.y) + u32::from(other.height) + gap;
            (below + height <= u32::from(frame_height)).then_some(below)
        };
        match moved {
            Some(moved) => y = moved,
            None => return bitmap.y,
        }
    }
    bitmap.y
}

/// The stretches between the times at which a subtitle appears or goes, each with the picture of what it shows.
fn stretches<L: Copy>(cues: &[Drawn<L>], frame_height: u16) -> Vec<Drawn<L>> {
    let mut times: Vec<Tick> = cues.iter().flat_map(|cue| [cue.start, cue.end]).collect();
    times.sort_unstable();
    times.dedup();
    let mut waiting = cues.iter().peekable();
    let mut shown: Vec<&Drawn<L>> = Vec::new();
    let mut out = Vec::with_capacity(times.len());
    let mut pixels = 0usize;
    for pair in times.windows(2) {
        let &[start, end] = pair else { continue };
        shown.retain(|cue| cue.end > start);
        while let Some(cue) = waiting.next_if(|cue| cue.start <= start) {
            shown.push(cue);
        }
        let (Some(first), Some(last)) = (shown.first(), shown.last()) else {
            continue;
        };
        let runs_on = shown.iter().any(|cue| cue.end > end);
        let together = (shown.len() > 1 && pixels < MOST_PIXELS)
            .then(|| {
                let bitmaps: Vec<&CueBitmap> = shown.iter().map(|cue| &cue.bitmap).collect();
                together(&bitmaps, frame_height)
            })
            .flatten();
        let (bitmap, look) = match together {
            Some(bitmap) => {
                pixels = pixels.saturating_add(bitmap.pixels.len());
                (bitmap, first.look)
            }
            None => (last.bitmap.clone(), last.look),
        };
        out.push(Drawn {
            start,
            end,
            bitmap,
            fixed: true,
            look,
            runs_on,
        });
    }
    out
}

/// The pictures drawn into one, the later over the earlier; `None` for none.
fn together(bitmaps: &[&CueBitmap], frame_height: u16) -> Option<CueBitmap> {
    let left = bitmaps.iter().map(|bitmap| bitmap.x).min()?;
    let mut top = bitmaps.iter().map(|bitmap| bitmap.y).min()?;
    let right = bitmaps
        .iter()
        .map(|bitmap| bitmap.x.saturating_add(bitmap.width))
        .max()?;
    let mut bottom = bitmaps
        .iter()
        .map(|bitmap| bitmap.y.saturating_add(bitmap.height))
        .max()?;
    // An even number of lines, as a subpicture's two fields take.
    if !bottom.saturating_sub(top).is_multiple_of(2) {
        if bottom < frame_height {
            bottom += 1;
        } else {
            top = top.saturating_sub(1);
        }
    }
    let (width, height) = (right.saturating_sub(left), bottom.saturating_sub(top));
    let row = usize::from(width);
    let mut pixels = vec![0u8; row.checked_mul(usize::from(height))?];
    for bitmap in bitmaps {
        let from = usize::from(bitmap.x.saturating_sub(left));
        let first = usize::from(bitmap.y.saturating_sub(top));
        let columns = usize::from(bitmap.width);
        if columns == 0 {
            continue;
        }
        for (line, source) in bitmap.pixels.chunks(columns).enumerate() {
            let at = (first + line) * row + from;
            let Some(target) = pixels.get_mut(at..at + source.len()) else {
                continue;
            };
            for (to, value) in target.iter_mut().zip(source) {
                if *value != 0 {
                    *to = *value;
                }
            }
        }
    }
    Some(CueBitmap {
        x: left,
        y: top,
        width,
        height,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::{Drawn, MOST_TOGETHER, one_at_a_time};
    use disccraft_menu::subtitle::CueBitmap;
    use disccraft_project::Tick;

    /// A subtitle of `value` pixels, 8 x 10 at (`x`, `y`), shown from `start` to `end` (tenths of a second).
    fn cue(start: i64, end: i64, (x, y): (u16, u16), value: u8) -> Drawn<u8> {
        Drawn {
            start: Tick(start * 25_401_600_000),
            end: Tick(end * 25_401_600_000),
            bitmap: CueBitmap {
                x,
                y,
                width: 8,
                height: 10,
                pixels: vec![value; 80],
            },
            fixed: false,
            look: value,
            runs_on: false,
        }
    }

    /// When each picture is shown (tenths of a second), and where in the frame (480 lines) each value of it lies.
    type Shown = (i64, i64, Vec<(u8, u16, u16)>);

    fn shown(cues: &[Drawn<u8>]) -> Vec<Shown> {
        cues.iter()
            .map(|cue| {
                let width = usize::from(cue.bitmap.width);
                let mut places = Vec::new();
                for (index, value) in cue.bitmap.pixels.iter().enumerate() {
                    if *value != 0 && !places.iter().any(|(seen, _, _)| seen == value) {
                        let x = cue.bitmap.x + u16::try_from(index % width).unwrap_or(0);
                        let y = cue.bitmap.y + u16::try_from(index / width).unwrap_or(0);
                        places.push((*value, x, y));
                    }
                }
                let tenths = |tick: Tick| tick.0 / 25_401_600_000;
                (tenths(cue.start), tenths(cue.end), places)
            })
            .collect()
    }

    #[test]
    fn subtitles_that_follow_one_another_stay_as_they_are() {
        let cues = vec![cue(0, 20, (4, 400), 1), cue(20, 30, (4, 400), 2)];
        assert_eq!(one_at_a_time(cues.clone(), 480), cues);
        // In time order, and nothing that is never shown.
        let mixed = vec![
            cues[1].clone(),
            cue(25, 25, (4, 400), 3),
            cue(40, 35, (4, 400), 3),
            cues[0].clone(),
        ];
        assert_eq!(one_at_a_time(mixed, 480), cues);
    }

    #[test]
    fn a_subtitle_inside_another_is_shown_with_it() {
        // A line of 6 seconds with another inside it at the same place: above it, 4 lines (480 / 120) between.
        let out = one_at_a_time(
            vec![cue(60, 120, (4, 400), 1), cue(80, 90, (4, 400), 2)],
            480,
        );
        assert_eq!(
            shown(&out),
            [
                (60, 80, vec![(1, 4, 400)]),
                (80, 90, vec![(2, 4, 386), (1, 4, 400)]),
                (90, 120, vec![(1, 4, 400)]),
            ]
        );
        // The first line lasts over both changes.
        assert_eq!(
            out.iter().map(|cue| cue.runs_on).collect::<Vec<_>>(),
            [true, true, false]
        );
        assert!(out.iter().all(|cue| cue.bitmap.height.is_multiple_of(2)));
    }

    #[test]
    fn a_subtitle_keeps_its_place_when_the_other_goes() {
        let out = one_at_a_time(vec![cue(0, 20, (4, 400), 1), cue(10, 40, (4, 400), 2)], 480);
        assert_eq!(
            shown(&out),
            [
                (0, 10, vec![(1, 4, 400)]),
                (10, 20, vec![(2, 4, 386), (1, 4, 400)]),
                (20, 40, vec![(2, 4, 386)]),
            ]
        );
        // At the top of the frame the second goes below; one that is not in the way, or has its own place, stays.
        let top = one_at_a_time(vec![cue(0, 20, (4, 40), 1), cue(10, 40, (4, 40), 2)], 480);
        assert_eq!(
            shown(&top).get(1),
            Some(&(10, 20, vec![(1, 4, 40), (2, 4, 54)]))
        );
        let beside = one_at_a_time(
            vec![cue(0, 20, (4, 400), 1), cue(10, 40, (12, 400), 2)],
            480,
        );
        assert_eq!(
            shown(&beside).get(1),
            Some(&(10, 20, vec![(1, 4, 400), (2, 12, 400)]))
        );
        let mut picture = cue(10, 40, (4, 395), 2);
        picture.fixed = true;
        let over = one_at_a_time(vec![cue(0, 20, (4, 400), 1), picture], 480);
        assert_eq!(
            shown(&over).get(1),
            Some(&(10, 20, vec![(2, 4, 395), (1, 4, 405)]))
        );
    }

    #[test]
    fn a_short_overlap_is_cut_off() {
        // 0.3 seconds: the lines were meant to follow one another.
        let out = one_at_a_time(vec![cue(0, 23, (4, 400), 1), cue(20, 40, (4, 400), 2)], 480);
        assert_eq!(
            shown(&out),
            [(0, 20, vec![(1, 4, 400)]), (20, 40, vec![(2, 4, 400)])]
        );
        // Two that appear together stay together, however short.
        let pair = one_at_a_time(vec![cue(0, 3, (4, 400), 1), cue(0, 20, (4, 400), 2)], 480);
        assert_eq!(
            shown(&pair),
            [
                (0, 3, vec![(2, 4, 386), (1, 4, 400)]),
                (3, 20, vec![(2, 4, 386)])
            ]
        );
    }

    #[test]
    fn the_same_subtitle_twice_is_shown_once() {
        // The layers of an ASS file (a shadow under the letters) are the same text at the same time.
        let out = one_at_a_time(vec![cue(0, 20, (4, 400), 1), cue(0, 30, (4, 400), 1)], 480);
        assert_eq!(shown(&out), [(0, 30, vec![(1, 4, 400)])]);
    }

    #[test]
    fn any_number_at_once_stays_inside_the_frame() {
        let many: Vec<_> = (0..200)
            .map(|index| {
                cue(
                    index,
                    1000,
                    (4, 100),
                    1 + u8::try_from(index).unwrap_or(0) % 3,
                )
            })
            .collect();
        let out = one_at_a_time(many, 120);
        assert!(!out.is_empty());
        for pair in out.windows(2) {
            assert!(pair[0].end <= pair[1].start);
        }
        for cue in &out {
            assert!(cue.bitmap.y + cue.bitmap.height <= 120);
            assert!(
                cue.bitmap
                    .pixels
                    .iter()
                    .filter(|value| **value != 0)
                    .count()
                    <= 80 * MOST_TOGETHER
            );
        }
    }
}
