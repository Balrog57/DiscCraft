//! Where the two fields of an interlaced stream's frames come from (a DVD's, a 1080i Blu-ray's): interlaced video at
//! the stream's own frame rate keeps its fields, each scaled on its own (M12.26, M12.37); video of another rate gives
//! each field the picture the source shows at that field's time. A progressive source of (about) twice as many frames,
//! or more, gives each field a frame of its own (M6.785: made whole frames, every second one of a 59.94p or 50p clip was
//! left out). M6.955: so do film and other progressive video whose pictures do not fill a whole number of the stream's
//! frames: film is shown for three fields and two in turn (3:2 pulldown) on an NTSC disc, for two fields, and three once
//! every half a second, on a PAL one (24 in 25: "24 @ 25 pulldown"). Made whole frames, one picture in four of it was
//! shown twice as long as the others on the first, one a second on the second, and the motion stopped for a moment
//! there.
//!
//! M6.956: and so does interlaced video of another rate (50i on an NTSC disc, 59.94i on a PAL one): each field the moment
//! of the source's field shown at its time, made a whole picture first. Made one moment a frame, 50 or 60 moments a second
//! came down to 30 or 25.

use std::path::Path;

use filmcraft_time::{FrameRate, Tick};

use crate::TICKS_PER_SECOND;
use crate::source::Source;

/// How an interlaced stream's frames take their two fields from the source; none of these: both from the one frame
/// shown at the frame's time, scaled whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldsFrom {
    /// The two fields of an interlaced source's frame at the same rate, the top one first or not.
    Fields(bool),
    /// M6.785: the pictures of a progressive source of another rate: the top field, the first, from the one shown at the
    /// frame's time, the bottom one from the one shown half a frame later.
    Frames,
    /// M6.956: the moments of an interlaced source of another rate, each made a whole picture ([`crate::deinterlace`]):
    /// the top field, the first, from the one at the frame's time, the bottom one from the one half a frame later.
    Moments,
}

impl FieldsFrom {
    /// Where the fields of a stream interlaced at `rate` (numerator, denominator) frames a second come from; `None`: each
    /// frame whole from one of the source's.
    pub(crate) fn of(source: &Source, rate: (u32, u32)) -> Option<Self> {
        let frames = source.info().video.as_ref()?.frame_rate;
        let disc = f64::from(rate.0) / f64::from(rate.1.max(1));
        Self::at(source.path(), a_second(frames)?, disc)
    }

    /// [`FieldsFrom::of`] the video at `input`, of `frames` a second as its file says, in a stream of `disc` frames a
    /// second.
    pub(crate) fn at(input: &Path, frames: f64, disc: f64) -> Option<Self> {
        match crate::field_type::field_type(input) {
            Some(order @ (crate::FieldType::UpperFirst | crate::FieldType::LowerFirst)) => {
                let top_first = order == crate::FieldType::UpperFirst;
                Some(if is_the_same(frames, disc) {
                    Self::Fields(top_first)
                } else {
                    Self::Moments
                })
            }
            Some(crate::FieldType::Progressive) | None => {
                goes_by_fields(shown_a_second(input, frames), disc).then_some(Self::Frames)
            }
        }
    }

    /// Whether the stream's top field comes first.
    pub(crate) fn top_first(self) -> bool {
        match self {
            Self::Fields(top_first) => top_first,
            Self::Frames | Self::Moments => true,
        }
    }
}

/// How many pictures a second the progressive video at `input` shows, its file saying `frames`: film with 3:2 pulldown
/// may say 29.97, and a Matroska file that says nothing is read as one of 25.
fn shown_a_second(input: &Path, frames: f64) -> f64 {
    if crate::is_film(input) {
        return FILM;
    }
    crate::film_source::rate_by_times(input)
        .filter(|shown| (shown / frames - 1.0).abs() > 0.03)
        .unwrap_or(frames)
}

/// Film's pictures a second.
const FILM: f64 = 24_000.0 / 1001.0;

/// `rate` as a number.
fn a_second(rate: FrameRate) -> Option<f64> {
    (rate.num > 0 && rate.den > 0).then(|| rate.num as f64 / rate.den as f64)
}

/// Whether an interlaced source of `frames` a second keeps its frames' fields in a stream of `rate`: the same rate, or
/// (M6.956) one so near it (30 and 29.97) that a frame in hundreds is left out or shown again.
fn is_the_same(frames: f64, rate: f64) -> bool {
    (frames - rate).abs() <= rate * 0.005
}

/// M6.785: whether a progressive source of `frames` a second gives each field of a stream interlaced at `rate` frames a
/// second a frame of its own: it has more than one and a half times as many (59.94 or 50 a second for a disc of 29.97
/// or 25, and 48 for either).
pub(crate) fn is_twice_as_fast(frames: f64, rate: f64) -> bool {
    frames.is_finite() && rate > 0.0 && frames > 1.5 * rate
}

/// M6.955: whether the pictures of a progressive source of `frames` a second are given to the fields of a stream
/// interlaced at `rate` frames a second, each field the one shown at its time, instead of to its frames: where a picture
/// is not shown for a whole number of frames. Film (23.976 and 24) is not for either disc, 25 a second are not for NTSC
/// nor 29.97 for PAL. 29.97 and 30 are for NTSC (and 25 for PAL, and 15 two frames each): their pictures keep both
/// fields of their frames. Within 3 % of that too: there is one step in half a minute at 30 pictures a second, and a phone's
/// uneven pictures would be split between two frames now and then. And so are pictures of less than a third of the rate,
/// whose steps are far longer than a field.
pub(crate) fn goes_by_fields(frames: f64, rate: f64) -> bool {
    if is_twice_as_fast(frames, rate) {
        return true;
    }
    if !frames.is_finite() || rate <= 0.0 || frames * 3.0 < rate {
        return false;
    }
    // How many frames a picture is shown for.
    let shown = rate / frames;
    let whole = shown.round().max(1.0);
    (shown / whole - 1.0).abs() > 0.03
}

/// How much later than its time a field is looked for in a progressive source: a picture that starts with it may be a
/// little later by its file's rounded times (a millisecond, as on the graphics card's path).
pub(crate) const SLACK: i64 = TICKS_PER_SECOND / 1000;

/// The moments of a frame's two fields, the first at `time`, the second half a frame of `rate` later, in a source as
/// long as `duration` (past its end: the first's moment again).
pub(crate) fn moments(time: Tick, rate: (u32, u32), duration: Tick) -> [Tick; 2] {
    moments_later(time, rate, (SLACK, duration))
}

/// M6.955: [`moments`] in the progressive `source`: the times to ask it for the pictures of the two fields at, by its
/// own [`Source::field_slack`].
pub(crate) fn picture_times(source: &Source, time: Tick, rate: (u32, u32)) -> [Tick; 2] {
    moments_later(time, rate, (source.field_slack(), source.info().duration))
}

/// [`moments`], each looked for `slack` later.
fn moments_later(time: Tick, (num, den): (u32, u32), (slack, duration): (i64, Tick)) -> [Tick; 2] {
    let half = i128::from(TICKS_PER_SECOND) * i128::from(den) / (2 * i128::from(num.max(1)));
    let within = |time: i64| Some(time).filter(|time| *time < duration.0);
    let first = time.0.checked_add(slack).and_then(within).unwrap_or(time.0);
    let second = i64::try_from(half)
        .ok()
        .and_then(|half| first.checked_add(half))
        .and_then(within)
        .unwrap_or(first);
    [Tick(first), Tick(second)]
}

#[cfg(test)]
mod tests {
    use super::{SLACK, goes_by_fields, is_twice_as_fast, moments};
    use filmcraft_time::Tick;

    const NTSC: (u32, u32) = (30_000, 1001);
    const PAL: (u32, u32) = (25, 1);

    #[test]
    fn a_fast_progressive_source_gives_each_field_a_frame() {
        let discs = [30_000.0 / 1001.0, 25.0];
        for frames in [
            60_000.0 / 1001.0,
            60.0,
            50.0,
            48_000.0 / 1001.0,
            120.0,
            240.0,
        ] {
            for disc in discs {
                assert!(is_twice_as_fast(frames, disc), "{frames} for {disc}");
            }
        }
        for frames in [24_000.0 / 1001.0, 24.0, 25.0, 30_000.0 / 1001.0, 30.0, 0.0] {
            for disc in discs {
                assert!(!is_twice_as_fast(frames, disc), "{frames} for {disc}");
            }
        }
        for (frames, disc) in [(f64::NAN, 25.0), (f64::INFINITY, 25.0), (50.0, 0.0)] {
            assert!(!is_twice_as_fast(frames, disc), "{frames} for {disc}");
        }
        assert!(!is_twice_as_fast(50.0, f64::NAN));
    }

    /// M6.955: film and other video whose pictures fill no whole number of a disc's frames goes by its fields.
    #[test]
    fn pictures_that_fill_no_whole_frames_go_by_fields() {
        let (ntsc, pal) = (30_000.0 / 1001.0, 25.0);
        let film = 24_000.0 / 1001.0;
        for (frames, disc) in [
            (film, ntsc),
            (24.0, ntsc),
            (25.0, ntsc),
            (20.0, ntsc),
            (12.0, ntsc),
            (60.0, ntsc),
            (film, pal),
            (24.0, pal),
            (ntsc, pal),
            (30.0, pal),
            (15.0, pal),
            (50.0, pal),
        ] {
            assert!(goes_by_fields(frames, disc), "{frames} for {disc}");
        }
        for (frames, disc) in [
            (ntsc, ntsc),
            (30.0, ntsc),
            (29.5, ntsc),
            (15.0, ntsc),
            (10.0, ntsc),
            (5.0, ntsc),
            (25.0, pal),
            (24.99, pal),
            (12.5, pal),
            (8.0, pal),
            (0.0, pal),
            (f64::NAN, pal),
            (f64::INFINITY, pal),
            (24.0, 0.0),
            (24.0, f64::NAN),
        ] {
            assert!(!goes_by_fields(frames, disc), "{frames} for {disc}");
        }
    }

    #[test]
    fn the_second_field_is_half_a_frame_later() {
        let long = Tick(i64::MAX);
        // 1001/60000 and 1/50 of 254,016,000,000, and a millisecond.
        assert_eq!(
            moments(Tick(1000), NTSC, long),
            [Tick(1000 + SLACK), Tick(4_237_834_600 + SLACK)]
        );
        assert_eq!(
            moments(Tick(0), PAL, long),
            [Tick(SLACK), Tick(5_080_320_000 + SLACK)]
        );
        // At the source's end its last frame is both.
        assert_eq!(
            moments(Tick(10), PAL, Tick(5_080_320_010)),
            [Tick(10 + SLACK), Tick(10 + SLACK)]
        );
        assert_eq!(moments(Tick(7), PAL, Tick(SLACK)), [Tick(7), Tick(7)]);
        assert_eq!(
            moments(Tick(i64::MAX), PAL, long),
            [Tick(i64::MAX), Tick(i64::MAX)]
        );
        assert_eq!(moments(Tick(7), (0, 1), Tick(8)), [Tick(7), Tick(7)]);
    }
}
