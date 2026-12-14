//! Program and transport streams with pictures missing in the middle (M6.777, GitHub #68): a broadcast whose packets
//! the receiver lost, a tape with a dropout, a recording paused while its clock ran on.
//!
//! The media reader counts such a stream's pictures over the time they take together: 400 pictures of 50 a second in
//! 19 seconds were 39.5 a second. It showed H.264's that far apart, so they ran slow where none is missing and fast
//! over the gap, up to seconds beside the sound (MPEG-2's are shown at
//! their own times, but that rate was said of them too). And it stops at the first picture whose damage its decoder finds.
//!
//! [`are_in`] finds them: H.264 and HEVC are then read by [`crate::open_gops`], which puts each picture at its time and
//! passes over the damaged ones, and [`rate_beside_gaps`] gives the rate of the pictures there are.

use std::path::Path;

use craft_media::mpegts::{Codec, File, Kind};
use filmcraft_time::FrameRate;

use crate::field_pairs::{CodedFrame, coded_frames, near_rate, rate_of};

/// A picture is missing where the time to the next one is more than this many tenths of the usual. Soft pulldown shows
/// a picture up to half as long again as another (three fields after two), and a missing one doubles it.
const GAP_TENTHS: i64 = 17;

/// The most pictures in a row whose times may be later than that of one shown after them ([`in_order`]): those of a group.
const MOST_OUT_OF_ORDER: usize = 18;

/// M6.1086: `times` (90 kHz, as the decoder shows the pictures) without those that are later than one that comes after them:
/// what is left of a group whose middle was lost is shown in an order its times do not have, and those of clips joined by
/// copying that overlap go back where the stream does not say them all. Such a picture gets the time of that one. `None` for
/// times that are in order, as nearly all are, and for ones that are out of it for longer.
pub(crate) fn in_order(times: &[Option<i64>]) -> Option<Vec<Option<i64>>> {
    let mut times = times.iter().copied().collect::<Option<Vec<i64>>>()?;
    let (mut next, mut moved, mut in_a_row) = (i64::MAX, false, 0_usize);
    for time in times.iter_mut().rev() {
        if *time <= next {
            next = *time;
            in_a_row = 0;
            continue;
        }
        *time = next;
        moved = true;
        in_a_row = in_a_row.saturating_add(1);
        if in_a_row > MOST_OUT_OF_ORDER {
            return None;
        }
    }
    moved.then(|| times.into_iter().map(Some).collect())
}

/// The distances between the times (90 kHz, in order), without those where pictures are missing; `None` when none are.
fn steps_beside_gaps(times: &[i64]) -> Option<Vec<i64>> {
    let mut steps: Vec<i64> = times
        .array_windows::<2>()
        .map(|[one, next]| next.saturating_sub(*one))
        .filter(|step| *step > 0)
        .collect();
    let all = steps.len();
    let middle = all / 2;
    if all == 0 {
        return None;
    }
    let usual = *steps.select_nth_unstable(middle).1;
    steps.retain(|step| step.saturating_mul(10) <= usual.saturating_mul(GAP_TENTHS));
    (steps.len() < all).then_some(steps)
}

/// The frame rate of pictures shown at `times` (90 kHz, in order) some of which are missing: that of the others, and
/// whether those are evenly spaced (no soft pulldown). `None` when none are missing, or the others have no known rate.
pub(crate) fn rate_beside_gaps(times: &[i64]) -> Option<(FrameRate, bool)> {
    let steps = steps_beside_gaps(times)?;
    let (least, most) = (steps.iter().min()?, steps.iter().max()?);
    // A frame's length is no whole number of 90 kHz units at some rates.
    if most - least <= 2 {
        return Some((rate_of(times)?, true));
    }
    // Soft pulldown, of NTSC video: what they take together, which is a little off with a picture more of one length
    // than of the other (24 frames a second are 0.1 % from 23.976).
    let sum: i64 = steps.iter().sum();
    let rate = near_rate(sum as f64 / steps.len() as f64, 50.0, |(_, den)| den > 1)?;
    Some((rate, false))
}

/// Whether pictures of the stream of `codec` in `file` are missing between its `frames`, or it is damaged: H.264 and
/// HEVC are then not read as the media reader reads them.
pub(crate) fn are_in(file: &File, codec: &Codec, frames: &[CodedFrame]) -> bool {
    // The media reader's MPEG-2 decoder passes over damage itself.
    let damaged = matches!(codec, Codec::H264 | Codec::Hevc) && !file.warnings.is_empty();
    damaged || {
        // A stream that says the times of some of its pictures only says nothing of the others.
        let times: Option<Vec<i64>> = frames.iter().map(|frame| frame.pts).collect();
        times.is_some_and(|mut times| {
            times.sort_unstable();
            steps_beside_gaps(&times).is_some()
        })
    }
}

/// Whether pictures are missing in the middle of `path`, a program or transport stream, or its H.264 or HEVC is
/// damaged. Before M6.777 such a file was read at another rate: what was made of it is made again. The answer is
/// remembered.
#[must_use]
pub fn has_lost_pictures(path: &Path) -> bool {
    const FACT: &str = "lost pictures";
    if !crate::ts_probe::looks_like_ts(path) && !crate::ts_probe::looks_like_ps(path) {
        return false;
    }
    if let Some(known) = crate::media_cache::fact(FACT, path) {
        return known == "1";
    }
    let lost = crate::ts_index::open(path).is_some_and(|(source, file)| {
        file.find(Kind::Video, |_| true)
            .and_then(|stream| {
                let codec = &file.streams.get(stream)?.codec;
                Some(are_in(&file, codec, &coded_frames(&source, &file, stream)))
            })
            .unwrap_or(false)
    });
    crate::media_cache::remember(FACT, path, if lost { "1" } else { "0" });
    lost
}

/// M6.1019: whether `path`, a program or transport stream, is of clips joined by copying that are up to a picture apart, or
/// that start on the last picture of the one before. Before M6.1019 its pictures were shown evenly spread over the whole
/// file: what was made of it is made again. So is (M6.1056) what was made of interlaced ones of all codecs: the fields
/// shown on a progressive disc were up to half a picture from their times; and (M6.1086) what was made of those whose
/// pictures are out of order ([`in_order`]). The answer is remembered.
#[must_use]
pub fn is_joined_apart(path: &Path) -> bool {
    const FACT: &str = "joined apart, fields and order too";
    if !crate::ts_probe::looks_like_ts(path) && !crate::ts_probe::looks_like_ps(path) {
        return false;
    }
    if let Some(known) = crate::media_cache::fact(FACT, path) {
        return known == "1";
    }
    let Ok(source) = crate::source::Source::open(path) else {
        return false;
    };
    let apart = source.is_joined_apart();
    crate::media_cache::remember(FACT, path, if apart { "1" } else { "0" });
    apart
}

#[cfg(test)]
mod tests {
    use super::{in_order, rate_beside_gaps, steps_beside_gaps};

    #[test]
    fn a_picture_later_than_the_next_ones_gets_their_time() {
        let of = |times: &[i64]| in_order(&times.iter().copied().map(Some).collect::<Vec<_>>());
        assert_eq!(of(&[0, 10, 20, 20, 30]), None);
        let found = [0, 10, 11, 11, 20, 30].map(Some).to_vec();
        assert_eq!(of(&[0, 10, 70, 11, 20, 30]), Some(found));
        // A clock that was set back is no group out of order.
        let back: Vec<i64> = (0..40).chain(5..40).collect();
        assert_eq!(of(&back), None);
        assert_eq!(in_order(&[Some(5), None, Some(1)]), None);
    }

    /// `count` frames at `rate` from 0 on (90 kHz), those of `lost` left out.
    fn times(count: i64, (num, den): (i64, i64), lost: std::ops::Range<i64>) -> Vec<i64> {
        (0..count)
            .filter(|frame| !lost.contains(frame))
            .map(|frame| (frame * 90_000 * den + num / 2) / num)
            .collect()
    }

    fn rate(times: &[i64]) -> Option<(i64, i64)> {
        rate_beside_gaps(times).map(|(rate, _)| (rate.num, rate.den))
    }

    #[test]
    fn a_missing_picture_is_a_gap_and_leaves_the_rate() {
        for of in [(25, 1), (50, 1), (24_000, 1001), (60_000, 1001), (24, 1)] {
            assert_eq!(rate(&times(500, of, 0..0)), None, "{of:?}");
            assert_eq!(rate(&times(500, of, 100..101)), Some(of), "{of:?}");
            assert_eq!(rate(&times(500, of, 200..480)), Some(of), "{of:?}");
        }
        assert_eq!(rate(&[]), None);
        assert_eq!(rate(&[5]), None);
        assert_eq!(steps_beside_gaps(&[5, 5, 5]), None);
    }

    /// Film on a DVD: a picture is shown for two fields, the next for three.
    #[test]
    fn soft_pulldown_is_no_gap() {
        let film: Vec<i64> = (0..400)
            .map(|frame| (frame * 15_015 + 2) / 4 + if frame % 2 == 1 { -750 } else { 0 })
            .collect();
        assert!(
            film.array_windows::<2>()
                .any(|[one, next]| next - one > 4500)
        );
        assert_eq!(rate(&film), None);
        let lost = [film.get(..100), film.get(150..)].map(Option::unwrap_or_default);
        assert_eq!(rate(&lost.concat()), Some((24_000, 1001)));
    }
}
