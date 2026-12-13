//! M6.799: which of the two fields of an interlaced video's frames is the first in time, by its pictures: where its
//! headers contradict each other.
//!
//! An H.264 stream says it twice: by the order counts of the two fields (ITU-T H.264 8.2.1) and by the `pic_struct` of
//! its picture timing messages (D.2.3). Table D-1 does not let them differ (`pic_struct` 3 and 5, the top field first,
//! need a top field's count that is not above the bottom one's; 4 and 6 the other way), but ffmpeg's encodes with
//! libx264 do: `pic_struct` is what the encoder was told (`tff=1`, its default, or `bff=1`), the counts are the flags of
//! the source's frames. An interlaced encode of NTSC DV (the bottom field first, and flagged so) without `bff=1` has the
//! counts right; one of video without flags (which count as the bottom field first) with `tff=1` has `pic_struct` right.
//! Both streams say the same: no rule about the two headers is right for both, and players differ (measured: ffmpeg's
//! decoder goes by the counts, NVIDIA's by `pic_struct`).
//!
//! So the pictures decide. With the top field first, the fields follow each other as T0 B0 T1 B1: B0 and T1 are
//! neighbours, T0 and B1 are three fields apart; with the bottom one first (B0 T0 B1 T1) it is the other way round. What
//! moves is less far apart between neighbours, so a frame woven of the two neighbours' lines is less combed. Measured on
//! natural 1080i and 480i footage of both orders (uncompressed, and H.264 of 3 and 1 Mbit/s): over a clip the other
//! weave is combed 1.08 to 1.8 times as much, and no pair of frames says the other order; in progressive video and in
//! stills with noise the two are the same within 0.2 % over a clip, and within 1.5 % in a pair of frames (H.264 of
//! 0.6 Mbit/s).

use std::path::Path;
use std::sync::Mutex;

use filmcraft_frame::VideoFrame;
use filmcraft_time::Tick;

use crate::media_cache::FileKey;
use crate::source::Source;

/// The places looked at, in eighths of the video's length, until one of them tells.
const PLACES: [i64; 8] = [0, 4, 2, 6, 1, 3, 5, 7];
/// The frames looked at in each place: every step of a 3:2 pulldown, where some pairs have nothing between them.
const FRAMES: i64 = 6;
/// How much more combed the wrong weave is over a place's frames, in hundredths, and no pair of them the other way by
/// more than the second.
const TELLS: (u64, u64) = (104, 102);
/// The answers kept: the conversions and the displays ask for them again and again.
const MOST_KNOWN: usize = 64;

static KNOWN: Mutex<Vec<(FileKey, Option<bool>)>> = Mutex::new(Vec::new());

/// Whether the top field of the interlaced video at `path` comes first, by its pictures; `None` where nothing moves
/// between its fields (a still picture, or whole frames: the order shows nowhere), or they cannot be read.
pub(crate) fn top_first(path: &Path) -> Option<bool> {
    let key = FileKey::of(path)?;
    let known = || KNOWN.lock().ok();
    if let Some(answer) =
        known().and_then(|known| Some(known.iter().find(|(other, _)| *other == key)?.1))
    {
        return answer;
    }
    let answer = Source::open_own(path)
        .ok()
        .and_then(|source| PLACES.iter().find_map(|place| at(&source, *place)));
    if let Some(mut known) = known() {
        if known.len() >= MOST_KNOWN {
            let _ = known.remove(0);
        }
        known.push((key, answer));
    }
    answer
}

/// What the frames at `place` eighths of `source` tell.
fn at(source: &Source, place: i64) -> Option<bool> {
    let info = source.info();
    let rate = info.video.as_ref()?.frame_rate;
    if rate.num <= 0 || rate.den <= 0 {
        return None;
    }
    let length = rate.frame_at(info.duration);
    let first = length.checked_mul(place)? / 8;
    let frames: Vec<_> = (first..first.saturating_add(FRAMES).min(length))
        .map_while(|index| {
            let start = rate.tick_of(index).0;
            let end = rate.tick_of(index.saturating_add(1)).0;
            let middle = Tick(start.saturating_add(end.saturating_sub(start) / 2));
            source.video_frame(middle).ok()
        })
        .collect();
    let pairs = frames
        .array_windows()
        .map_while(|[now, next]| combing(now, next));
    told_by(pairs)
}

/// How combed the two weaves of neighbouring frames are: of the fields that follow each other with the top one first,
/// and with the bottom one first.
fn combing(now: &VideoFrame, next: &VideoFrame) -> Option<[u64; 2]> {
    let now = crate::plane_colour::plane_picture(now)?;
    let next = crate::plane_colour::plane_picture(next)?;
    if (now.width, now.height) != (next.width, next.height) {
        return None;
    }
    Some([
        combed(&next.y, &now.y, now.width),
        combed(&now.y, &next.y, now.width),
    ])
}

/// What pairs of frames tell ([`combing`]).
fn told_by(pairs: impl Iterator<Item = [u64; 2]>) -> Option<bool> {
    let more = |one: u64, other: u64, hundredths: u64| {
        u128::from(one) * 100 > u128::from(other) * u128::from(hundredths)
    };
    let (mut sums, mut top, mut bottom) = ([0u64; 2], false, false);
    for [if_top, if_bottom] in pairs {
        top |= more(if_bottom, if_top, TELLS.1);
        bottom |= more(if_top, if_bottom, TELLS.1);
        sums = [
            sums[0].saturating_add(if_top),
            sums[1].saturating_add(if_bottom),
        ];
    }
    let [if_top, if_bottom] = sums;
    match (
        more(if_bottom, if_top, TELLS.0),
        more(if_top, if_bottom, TELLS.0),
    ) {
        (true, _) if !bottom => Some(true),
        (_, true) if !top => Some(false),
        _ => None,
    }
}

/// How combed the picture of the even lines of `top` and the odd ones of `bottom` is (luma planes, `width` samples a
/// line): how far its lines are from the mean of those above and below, added up.
fn combed(top: &[u8], bottom: &[u8], width: usize) -> u64 {
    let width = width.max(1);
    let line = |number: usize| {
        let from = if number.is_multiple_of(2) {
            top
        } else {
            bottom
        };
        let start = number.checked_mul(width)?;
        from.get(start..start.checked_add(width)?)
    };
    let mut sum = 0u64;
    for number in 1.. {
        let (Some(above), Some(this), Some(below)) =
            (line(number - 1), line(number), line(number + 1))
        else {
            break;
        };
        // At most 510 a sample.
        let of_line: u32 = above
            .iter()
            .zip(this)
            .zip(below)
            .map(|((above, this), below)| {
                (i32::from(*above) + i32::from(*below) - 2 * i32::from(*this)).unsigned_abs()
            })
            .fold(0, u32::saturating_add);
        sum = sum.saturating_add(u64::from(of_line));
    }
    sum
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::{combed, told_by};

    const SIZE: (usize, usize) = (96, 64);

    /// A blob whose brightness falls off smoothly, at the moment `moment` of its way across the picture.
    fn sample(x: usize, y: usize, moment: f64) -> u8 {
        let (x, y) = (x as f64 - 20.0 - 3.0 * moment, y as f64 - 30.0 - moment);
        (16.0 + 200.0 * (-(x * x + y * y) / 120.0).exp()) as u8
    }

    /// A frame whose fields are of the moments `top` and `bottom`.
    fn frame(top: f64, bottom: f64) -> Vec<u8> {
        (0..SIZE.0 * SIZE.1)
            .map(|at| {
                let (x, y) = (at % SIZE.0, at / SIZE.0);
                sample(x, y, if y % 2 == 0 { top } else { bottom })
            })
            .collect()
    }

    fn told(frames: &[Vec<u8>]) -> Option<bool> {
        told_by(
            frames
                .array_windows()
                .map(|[now, next]| [combed(next, now, SIZE.0), combed(now, next, SIZE.0)]),
        )
    }

    /// The fields that are neighbours in time are the most alike; whole frames, a still picture, and pictures that tell
    /// both do not say.
    #[test]
    fn what_moves_tells_which_field_is_first() {
        let frames = |of: &dyn Fn(f64) -> Vec<u8>| -> Vec<Vec<u8>> {
            (0..6).map(|index| of(f64::from(index))).collect()
        };
        let top = frames(&|at| frame(2.0 * at, 2.0 * at + 1.0));
        let bottom = frames(&|at| frame(2.0 * at + 1.0, 2.0 * at));
        assert_eq!(told(&top), Some(true));
        assert_eq!(told(&bottom), Some(false));
        assert_eq!(told(&frames(&|at| frame(2.0 * at, 2.0 * at))), None);
        assert_eq!(told(&frames(&|_| frame(1.0, 1.0))), None);
        // A still of two moments.
        assert_eq!(told(&frames(&|_| frame(1.0, 2.0))), None);
        assert_eq!(told(&[&top[..3], &bottom[..3]].concat()), None);
        assert_eq!(told(&top[..1]), None);
        assert_eq!(told(&[]), None);
        // Film with 3:2 pulldown, the top field first: A A, B B, B C, C D, D D.
        let film = [(0, 0), (1, 1), (1, 2), (2, 3), (3, 3), (4, 4)]
            .map(|(top, bottom)| frame(2.5 * f64::from(top), 2.5 * f64::from(bottom)));
        assert_eq!(told(&film), Some(true));
        // Planes shorter than they should be.
        assert_eq!(combed(&top[0][..100], &[], 96), 0);
        assert_eq!(combed(&[], &[], 0), 0);
    }
}
