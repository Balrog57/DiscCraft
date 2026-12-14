//! The sound beside MPEG-2 pictures that go on the disc one after the other (M6.1055).
//!
//! The MPEG-2 of a program or transport stream that is a DVD's is copied: each picture is shown when the one before it has
//! been, for as many fields as it says, whatever times the file has for them. In most files those are the same. Clips
//! joined by copying (ffmpeg's `concat`) are not: the next one starts where the longer of sound and picture of the one
//! before ends, up to a frame of sound later than its last picture does, or on that picture; and a recording that was
//! paused, or lost packets, has no pictures for a while. The pictures close up, and the sound, played at the file's own
//! times, came later and later beside them.
//!
//! [`ClosedUp`] says by how much the pictures from each of a file's are moved, and the sound beside them is moved with
//! them.

use std::hash::{DefaultHasher, Hash, Hasher};

use disccraft_project::VideoStandard;

/// The pictures from a time on that are moved by the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Stretch {
    /// When the first of them is shown (90 kHz, on the file's clock).
    pub(crate) from: i64,
    /// What is added to their times on the disc (90 kHz).
    pub(crate) by: i64,
}

/// A picture of a file, as it says it is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shown {
    /// When (90 kHz), if the file says it of this one.
    pub(crate) time: Option<i64>,
    /// For how many fields.
    pub(crate) fields: i64,
    /// A group of pictures starts with it.
    pub(crate) starts_a_group: bool,
    /// Its number in the order those of its group are shown in (`temporal_reference`), if it is known.
    pub(crate) number: Option<u16>,
}

/// How the pictures of a file are moved when they go on the disc one after the other.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ClosedUp {
    /// When the first one is shown (90 kHz, on the file's clock).
    pub(crate) start: i64,
    /// Those that are moved, in order: the ones before them are not.
    pub(crate) stretches: Vec<Stretch>,
}

/// By how much (90 kHz: 5 ms) pictures may be off before they are said to be moved. Some programs write times that are
/// rounded, or waver by a little.
const NEAR: i64 = 450;
/// How many pictures in a row have to be off the same way.
const AGREEING: usize = 8;
/// What of the sound (90 kHz: a frame of Dolby Digital) there may be more of than pictures before it is left out: less is
/// for the frames to even out, each within half of its length of its time.
const SOUND_FRAME: i64 = 2_880;

fn middle(of: &[(i64, i64)]) -> i64 {
    let mut off: Vec<i64> = of.iter().map(|(_, off)| *off).collect();
    off.sort_unstable();
    off.get(off.len() / 2).copied().unwrap_or(0)
}

/// How long a frame is (90 kHz): a field is 1501.5 or 1800 units long.
pub(crate) fn frame_90k(standard: VideoStandard) -> i64 {
    match standard {
        VideoStandard::Ntsc => 3003,
        VideoStandard::Pal => 3600,
    }
}

/// The pictures of a file that say when they are shown, in the order they are.
struct Later {
    /// When each is shown, and how much later that is than when one follows the other, those of a group after those of the
    /// one before it (90 kHz).
    pictures: Vec<(i64, i64)>,
    /// How many of them are shown before each group.
    groups: Vec<usize>,
}

impl Later {
    /// Of `pictures` (in decoding order), the first of which is shown at `start`; `None` when it is not known in which order
    /// those of a group are shown.
    fn of(pictures: &[Shown], start: i64, standard: VideoStandard) -> Option<Self> {
        let mut fields_before = 0_i64;
        let mut later = Self {
            pictures: Vec::with_capacity(pictures.len()),
            groups: Vec::new(),
        };
        for group in pictures.chunk_by(|_, next| !next.starts_a_group) {
            later.groups.push(later.pictures.len());
            let mut group = group.to_vec();
            if group.iter().all(|picture| picture.number.is_some()) {
                group.sort_by_key(|picture| picture.number);
            } else if group.iter().all(|picture| picture.time.is_some()) {
                group.sort_by_key(|picture| picture.time);
            } else {
                return None;
            }
            for Shown { time, fields, .. } in group {
                let counted = fields_before.saturating_mul(frame_90k(standard)) / 2;
                if let Some(time) = time {
                    let off = time.saturating_sub(start).saturating_sub(counted);
                    later.pictures.push((time, off));
                }
                fields_before = fields_before.saturating_add(fields);
            }
        }
        Some(later)
    }
}

/// M6.1082: lets the pictures before each group of `pictures` (in decoding order; the first is shown at `start`) be shown
/// for longer, or for less, where the group would come a frame or more before its time, or after it, on a disc of
/// `standard`. `even` is given the group's number and how many frames that is (negative: it would be late), does what it can,
/// and says how many it was.
pub(crate) fn even(
    pictures: &[Shown],
    start: i64,
    standard: VideoStandard,
    even: &mut dyn FnMut(usize, i64) -> i64,
) -> Option<()> {
    let later = Later::of(pictures, start, standard)?;
    let first = middle(later.pictures.get(..AGREEING)?);
    let frame = frame_90k(standard);
    let mut evened = 0_i64;
    for (group, before) in later.groups.iter().enumerate().skip(1) {
        let Some(ahead) = later.pictures.get(*before..before.saturating_add(AGREEING)) else {
            break;
        };
        let off = |(_, off): &(i64, i64)| {
            let expected = first.saturating_add(evened.saturating_mul(frame));
            off.saturating_sub(expected)
        };
        let way = ahead.first().map_or(0, |one| off(one).signum());
        // (As far as all of them agree, as for the sound: `in_time` in `demux.rs`.)
        let agreed = ahead.iter().map(|one| off(one).saturating_mul(way)).min();
        let Some(agreed) = agreed.filter(|agreed| *agreed >= frame.saturating_sub(NEAR)) else {
            continue;
        };
        let frames = agreed.saturating_add(frame / 2) / frame;
        evened = evened.saturating_add(even(group, frames.saturating_mul(way)));
    }
    Some(())
}

impl ClosedUp {
    /// How `pictures` (in decoding order), the first of which is shown at `start`, are moved on a disc of `standard`; `None`
    /// when none is, or the file does not say enough of when they are shown.
    pub(crate) fn of(pictures: &[Shown], start: i64, standard: VideoStandard) -> Option<Self> {
        let later = Later::of(pictures, start, standard)?.pictures;
        let first = middle(later.get(..AGREEING)?);
        let mut usual = first;
        let mut stretches = Vec::new();
        for (ahead, (time, off)) in later.windows(AGREEING).zip(&later) {
            let way = off.saturating_sub(usual);
            let is_off_so = |(_, off): &(i64, i64)| {
                let away = off.saturating_sub(usual);
                away.saturating_abs() > NEAR && away.signum() == way.signum()
            };
            if ahead.iter().all(is_off_so) {
                usual = middle(ahead);
                stretches.push(Stretch {
                    from: *time,
                    by: first.saturating_sub(usual),
                });
            }
        }
        (!stretches.is_empty()).then_some(Self { start, stretches })
    }

    /// For the names of what is made of the sound that is moved so: moved otherwise, it is another file.
    pub(crate) fn mark(&self) -> String {
        let mut hasher = DefaultHasher::new();
        self.hash(&mut hasher);
        format!("{:08x}", hasher.finish() >> 32)
    }

    /// When a frame of sound that the file plays at `time` (90 kHz) is played on the disc; `None` for one that sounds
    /// where the file has no pictures for longer than that: it would come under those after them.
    pub(crate) fn on_disc(&self, time: i64) -> Option<i64> {
        let half = SOUND_FRAME / 2;
        let next = self
            .stretches
            .partition_point(|stretch| stretch.from.saturating_sub(half) <= time);
        let by = next
            .checked_sub(1)
            .and_then(|now| self.stretches.get(now))
            .map_or(0, |stretch| stretch.by);
        let there = time.saturating_add(by);
        let is_gone = self.stretches.get(next).is_some_and(|after| {
            by.saturating_sub(after.by) > SOUND_FRAME
                && there >= after.from.saturating_add(after.by).saturating_sub(half)
        });
        (!is_gone).then_some(there)
    }

    /// [`ClosedUp::on_disc`] counted from the first picture, on both sides.
    pub(crate) fn since_the_start(&self, time: i64) -> Option<i64> {
        let there = self.on_disc(self.start.checked_add(time)?)?;
        there.checked_sub(self.start)
    }

    /// The pieces of the file's sound, counted from its first picture, that follow one another on the disc, at `rate`
    /// samples a second: the samples left out since the piece before (or the start), those kept, and those of silence
    /// after them. The last one goes on to the end.
    pub(crate) fn pieces(&self, rate: u32) -> Vec<Piece> {
        let sample = |time: i64| {
            let since = i128::from(time.saturating_sub(self.start).max(0));
            let sample = (since * i128::from(rate) + 45_000) / 90_000;
            u64::try_from(sample).unwrap_or(u64::MAX)
        };
        let unmoved = Stretch {
            from: self.start,
            by: 0,
        };
        let all: Vec<Stretch> = std::iter::once(unmoved)
            .chain(self.stretches.iter().copied())
            .collect();
        all.iter()
            .enumerate()
            .map(|(number, stretch)| {
                let from = sample(stretch.from);
                let length = all.get(number.saturating_add(1)).map(|next| {
                    let played =
                        |stretch: &Stretch| sample(stretch.from.saturating_add(stretch.by));
                    let there = played(next).saturating_sub(played(stretch));
                    (sample(next.from).saturating_sub(from), there)
                });
                Piece {
                    from,
                    keep: length.map(|(there_are, wanted)| there_are.min(wanted)),
                    silence: length
                        .map_or(0, |(there_are, wanted)| wanted.saturating_sub(there_are)),
                }
            })
            .collect()
    }
}

/// A piece of a file's sound, in samples ([`ClosedUp::pieces`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Piece {
    /// Where it starts in the file's sound.
    pub(crate) from: u64,
    /// How long it is; `None`: to the end.
    pub(crate) keep: Option<u64>,
    /// How much silence comes after it.
    pub(crate) silence: u64,
}

#[cfg(test)]
mod tests {
    use super::{ClosedUp, Piece, Shown, Stretch};
    use disccraft_project::VideoStandard::{Ntsc, Pal};

    /// Groups of twelve pictures in decoding order (I B B P B B ...), those of the recordings `parts` (when each starts and
    /// how many pictures it has).
    fn recordings(parts: &[(i64, i64)], step: i64) -> Vec<Shown> {
        let mut pictures = Vec::new();
        for (start, count) in parts {
            for at in 0..*count {
                // The last picture of three first, then the two before it.
                let shown = if at % 3 == 0 { at + 2 } else { at - 1 };
                pictures.push(Shown {
                    time: Some(start + shown * step),
                    fields: 2,
                    starts_a_group: at % 12 == 0,
                    number: u16::try_from(shown % 12).ok(),
                });
            }
        }
        pictures
    }

    #[test]
    fn pictures_at_their_own_times_are_not_moved() {
        let one = recordings(&[(9_000, 300)], 3600);
        assert_eq!(ClosedUp::of(&one, 9_000, Pal), None);
        // Nor those whose times are rounded, or waver by 4 ms.
        let wavering: Vec<_> = one
            .iter()
            .enumerate()
            .map(|(at, picture)| {
                let off = if at % 5 < 2 { 360 } else { -90 };
                let time = picture.time.map(|time| time + off);
                Shown { time, ..*picture }
            })
            .collect();
        assert_eq!(ClosedUp::of(&wavering, 9_000, Pal), None);
        // One picture's time wrong, one without a time, and hardly any.
        for time in [Some(90_000), None] {
            let mut wrong = one.clone();
            if let Some(picture) = wrong.get_mut(100) {
                picture.time = time;
            }
            assert_eq!(ClosedUp::of(&wrong, 9_000, Pal), None);
        }
        assert_eq!(ClosedUp::of(&one[..4], 9_000, Pal), None);
        assert_eq!(ClosedUp::of(&[], 0, Pal), None);
    }

    /// M6.1082: where the pictures after a joint would come a frame or more before their times, or after them, as many more
    /// or fewer are asked for there; again at the next group for what could not be done, and once for joints that are each
    /// less than a frame off, when they add up to one.
    #[test]
    fn whole_frames_are_made_up_for_between_the_groups() {
        let asked = |parts: &[(i64, i64)], can: &dyn Fn(usize) -> bool| {
            let mut asked = Vec::new();
            let pictures = recordings(parts, 3600);
            let found = super::even(&pictures, 0, Pal, &mut |group, frames| {
                asked.push((group, frames));
                if can(group) { frames } else { 0 }
            });
            assert_eq!(found, Some(()));
            asked
        };
        assert_eq!(asked(&[(0, 300)], &|_| true), []);
        // Two seconds without pictures, and a recording that starts on the last picture of the one before.
        let parts = [(0, 60), (110 * 3600, 60), (169 * 3600, 60)];
        assert_eq!(asked(&parts, &|_| true), [(5, 50), (10, -1)]);
        let late = |group: usize| !matches!(group, 5 | 6 | 10);
        assert_eq!(
            asked(&parts, &late),
            [(5, 50), (6, 50), (7, 50), (10, -1), (11, -1)]
        );
        // Ten milliseconds at each of nine joints.
        let parts = [0, 1, 2, 3, 4, 5, 6, 7, 8].map(|at| (at * (60 * 3600 + 900), 60));
        assert_eq!(asked(&parts, &|_| true), [(20, 1), (40, 1)]);
        // Nothing is asked for pictures of which too few say when they are shown.
        let few = recordings(&[(0, 5)], 3600);
        assert_eq!(super::even(&few, 0, Pal, &mut |_, _| 1), None);
    }

    #[test]
    fn what_follows_a_joint_is_moved_by_what_the_pictures_close_up() {
        // The second starts 10 ms after the first has ended, the third on the last picture of the second.
        let parts = [(0, 60), (60 * 3600 + 900, 60), (119 * 3600 + 900, 60)];
        let pictures = recordings(&parts, 3600);
        let found = ClosedUp::of(&pictures, 0, Pal);
        let wanted = ClosedUp {
            start: 0,
            stretches: vec![
                Stretch {
                    from: 60 * 3600 + 900,
                    by: -900,
                },
                Stretch {
                    from: 119 * 3600 + 900,
                    by: 2700,
                },
            ],
        };
        assert_eq!(found, Some(wanted.clone()));
        // Not all pictures say when they are shown, or the numbers are not known.
        let of = |change: fn(usize, Shown) -> Shown| {
            let pictures = pictures.iter().enumerate();
            let pictures: Vec<_> = pictures.map(|(at, one)| change(at, *one)).collect();
            ClosedUp::of(&pictures, 0, Pal)
        };
        let some = |at: usize, one: Shown| Shown {
            time: one.time.filter(|_| at % 3 < 2),
            ..one
        };
        assert_eq!(of(some).map(|found| found.stretches.len()), Some(2));
        assert_eq!(
            of(|_, one| Shown {
                number: None,
                ..one
            }),
            found
        );
        assert_eq!(
            of(|at, one| Shown {
                number: None,
                time: one.time.filter(|_| at != 70),
                ..one
            }),
            None
        );
        for (time, there) in [
            (0, 0),
            (200_000, 200_000),
            (216_900, 216_000),
            (300_000, 299_100),
            (429_300, 432_000),
        ] {
            assert_eq!(wanted.on_disc(time), Some(there), "{time}");
        }
        // 48 kHz: 1.875 units a sample.
        let piece = |from, keep, silence| Piece {
            from,
            keep,
            silence,
        };
        assert_eq!(
            wanted.pieces(48_000),
            [
                piece(0, Some(115_200), 0),
                piece(115_680, Some(113_280), 1_920),
                piece(228_960, None, 0)
            ]
        );
    }

    #[test]
    fn sound_where_pictures_are_missing_for_long_is_left_out() -> Result<(), &'static str> {
        // Film with every other picture shown for three fields, four seconds of which are missing.
        let film = |start: i64| {
            (0..60_i64).map(move |at| {
                let fields = at / 2 * 5 + at % 2 * 3;
                Shown {
                    time: Some(start + fields * 3003 / 2),
                    fields: if at % 2 == 0 { 3 } else { 2 },
                    starts_a_group: at % 12 == 0,
                    number: u16::try_from(at % 12).ok(),
                }
            })
        };
        let length = 150 * 3003 / 2;
        let pictures: Vec<_> = film(0).chain(film(length + 360_000)).collect();
        let found = ClosedUp::of(&pictures, 0, Ntsc).ok_or("pictures are missing")?;
        assert_eq!(found.stretches.len(), 1);
        assert_eq!(found.on_disc(length - 2000), Some(length - 2000));
        assert_eq!(found.on_disc(length - 1000), None);
        assert_eq!(found.on_disc(length + 300_000), None);
        assert_eq!(found.on_disc(length + 360_000), Some(length));
        assert_eq!(found.on_disc(length + 450_000), Some(length + 90_000));
        Ok(())
    }
}
