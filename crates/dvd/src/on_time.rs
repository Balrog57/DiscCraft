//! M6.1082: the MPEG-2 pictures of a recording at the times the file has for them, though they go on the disc as they are.
//!
//! On a disc one picture follows the other. Where a file has none for a while (the recording was paused while its clock ran
//! on, or packets were lost), everything after that was shown early: chapters, subtitles and the end of the title, which
//! are at the file's times as the timeline and the monitor have them, came later and later beside the pictures. And where
//! clips joined by copying overlap, each starts a picture later than the file says. The same files that are converted, and
//! those on an HD Blu-ray, are shown at their times.
//!
//! So the last picture before such a place goes on being shown, in as many pictures as are missing: P pictures that repeat
//! it while its group of pictures stays short enough for a disc, and groups of it alone after that
//! ([`disccraft_mpeg2venc::hold_end`], [`disccraft_mpeg2venc::hold_still`]); and where there is one too many, the picture
//! of that group decoded last is left out ([`disccraft_mpeg2venc::without_last`]). It is done between two groups, and the
//! others are the recording's own. What is less than a frame, the sound makes up for ([`crate::closed_up`]).

use std::fs;
use std::ops::Range;

use craft_media::ReadSeekSource;
use craft_media::mpegts::{File, Stream};
use disccraft_mpeg2venc::{Frame420, HeldPicture};
use disccraft_project::VideoStandard;

use crate::closed_up::{Shown, frame_90k};
use crate::open_start::{MadePicture, Recording};

/// The most bytes of an I picture that is held: what comes on a disc in less than two frames.
pub(crate) const MOST_OF_A_STILL: usize = 56 * 1024;
/// The fewest frames that get groups of pictures of their own: fewer wait for the next place.
const FEWEST_ALONE: usize = 6;
/// The frames that repeat the last picture before such groups, while the decoder's buffer fills for their I picture.
const AHEAD: usize = 2;
/// The most frames held in one place (ten minutes of an NTSC disc's): more is no pause.
const MOST_HELD: usize = 18_000;

/// Where a picture that goes on the disc comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// Picture number .1 made for recording .0.
    Made(usize, usize),
    /// This unit of the stream.
    Own(usize),
}

/// A picture that goes on the disc.
#[derive(Debug, Clone, Copy)]
struct Picture {
    from: Origin,
    shown: Shown,
}

/// The pictures of `recordings` in decoding order; `None` when some of them are fields.
fn pictures_of(stream: &Stream, recordings: &[Recording]) -> Option<Vec<Picture>> {
    let mut pictures = Vec::with_capacity(stream.units.len());
    for (number, recording) in recordings.iter().enumerate() {
        for (at, made) in recording.made.iter().enumerate() {
            pictures.push(Picture {
                from: Origin::Made(number, at),
                shown: shown_of_made(made),
            });
        }
        for unit in recording.own.clone() {
            pictures.push(Picture {
                from: Origin::Own(unit),
                shown: shown_of_own(stream, unit)?,
            });
        }
    }
    Some(pictures)
}

/// When and how long a picture made anew is shown.
pub(crate) fn shown_of_made(made: &MadePicture) -> Shown {
    let mut fields = disccraft_psmux::es::FrameCounter::default();
    made.bytes.iter().for_each(|byte| {
        let _ = fields.feed(*byte);
    });
    Shown {
        time: Some(made.pts),
        fields: i64::try_from(fields.fields()).unwrap_or(2),
        starts_a_group: made.key,
        number: made.number,
    }
}

/// When and how long the picture in unit `unit` is shown; `None` for a field.
pub(crate) fn shown_of_own(stream: &Stream, unit: usize) -> Option<Shown> {
    let unit = stream.units.get(unit)?;
    let picture = unit.picture.filter(|picture| picture.structure == 3)?;
    Some(Shown {
        time: unit.pts,
        fields: 2 + i64::from(picture.repeat_first_field),
        starts_a_group: picture.gop,
        number: Some(picture.temporal_reference),
    })
}

/// What is done at the end of a group of pictures.
#[derive(Debug, Default)]
struct End {
    /// The numbers of its pictures that are changed, and what they are then.
    changed: Vec<(usize, MadePicture)>,
    /// The last one is left out.
    is_shorter: bool,
    /// What comes after it.
    held: Vec<MadePicture>,
}

/// The video stream `index` of `file` whose `recordings` go on a disc, the first picture shown at `start` (90 kHz): they and
/// what is held in between, or `None` when there is nothing to do, or it cannot be. `still` gives the picture the file shows
/// at a time (90 kHz); a black one is held where it has none.
pub(crate) fn evened(
    (source, file): (&ReadSeekSource<fs::File>, &File),
    index: usize,
    recordings: &[Recording],
    start: i64,
    still: &dyn Fn(i64) -> Option<Frame420>,
) -> Option<Vec<Recording>> {
    let stream = file.streams.get(index)?;
    let standard = standard_of(&match recordings.first()?.made.first() {
        Some(made) => made.bytes.clone(),
        None => file.read_unit(source, index, 0).ok()?,
    })?;
    let pictures = pictures_of(stream, recordings)?;
    let shown: Vec<Shown> = pictures.iter().map(|picture| picture.shown).collect();
    let mut groups: Vec<Range<usize>> = Vec::new();
    for group in shown.chunk_by(|_, next| !next.starts_a_group) {
        let from = groups.last().map_or(0, |last| last.end);
        groups.push(from..from.checked_add(group.len())?);
    }
    let bytes = |picture: &Picture| match picture.from {
        Origin::Made(recording, at) => Some(recordings.get(recording)?.made.get(at)?.bytes.clone()),
        Origin::Own(unit) => disccraft_transcode::read_unit(source, file, index, unit).ok(),
    };
    let group_of = |group: &Range<usize>| pictures.get(group.clone());
    let mut ends: Vec<(usize, End)> = Vec::new();
    let place = Place {
        frame: frame_90k(standard),
        longest: match standard {
            VideoStandard::Ntsc => 18,
            VideoStandard::Pal => 15,
        },
        still,
    };
    crate::closed_up::even(&shown, start, standard, &mut |number, frames| {
        let mut end = || {
            let before = number.checked_sub(1)?;
            let group = group_of(groups.get(before)?)?;
            let after = group_of(groups.get(number)?)?;
            let read: Vec<Vec<u8>> = group.iter().map(bytes).collect::<Option<_>>()?;
            let end = place.end(group, &read, (after, &bytes(after.first()?)?), frames)?;
            ends.push((before, end.0));
            Some(end.1)
        };
        end().unwrap_or(0)
    })?;
    if ends.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    let mut ends = ends.into_iter().peekable();
    for (number, group) in groups.iter().enumerate() {
        let mut end = ends
            .next_if(|(at, _)| *at == number)
            .map_or_else(End::default, |(_, end)| end);
        let group = group_of(group)?;
        let count = group.len().checked_sub(usize::from(end.is_shorter))?;
        for (at, picture) in group.iter().take(count).enumerate() {
            let changed = end.changed.iter().position(|(changed, _)| *changed == at);
            match (changed, picture.from) {
                (Some(changed), _) => add_made(&mut out, end.changed.swap_remove(changed).1),
                (None, Origin::Own(unit)) => add_own(&mut out, unit),
                (None, Origin::Made(recording, at)) => {
                    add_made(&mut out, recordings.get(recording)?.made.get(at)?.clone());
                }
            }
        }
        end.held.into_iter().for_each(|one| add_made(&mut out, one));
    }
    Some(out)
}

/// The TV standard of a stream whose first unit is `head`, by its frame rate.
fn standard_of(head: &[u8]) -> Option<VideoStandard> {
    let sequence = head.windows(4).position(|code| code == [0, 0, 1, 0xB3])?;
    match head.get(sequence.checked_add(7)?)? & 0x0F {
        3 => Some(VideoStandard::Pal),
        4 => Some(VideoStandard::Ntsc),
        _ => None,
    }
}

/// The next picture is `unit` of the stream.
fn add_own(out: &mut Vec<Recording>, unit: usize) {
    match out.last_mut() {
        Some(last) if last.own.is_empty() => last.own = unit..unit.saturating_add(1),
        Some(last) if last.own.end == unit => last.own.end = unit.saturating_add(1),
        _ => out.push(Recording {
            made: Vec::new(),
            own: unit..unit.saturating_add(1),
        }),
    }
}

/// The next picture is `made`.
fn add_made(out: &mut Vec<Recording>, made: MadePicture) {
    match out.last_mut() {
        Some(last) if last.own.is_empty() => last.made.push(made),
        _ => out.push(Recording {
            made: vec![made],
            own: 0..0,
        }),
    }
}

/// What is done between two groups of pictures, and with what.
struct Place<'a> {
    /// How long a frame is (90 kHz).
    frame: i64,
    /// The most frames a group is shown for.
    longest: usize,
    still: &'a dyn Fn(i64) -> Option<Frame420>,
}

impl Place<'_> {
    /// The end of `group`, whose pictures' bytes are `read`, when it is shown for `frames` more (negative: one fewer), before
    /// the group `after`, whose first picture's bytes are the second; and how many frames it was.
    fn end(
        &self,
        group: &[Picture],
        read: &[Vec<u8>],
        (after, first): (&[Picture], &[u8]),
        frames: i64,
    ) -> Option<(End, i64)> {
        let units: Vec<&[u8]> = read.iter().map(Vec::as_slice).collect();
        if frames < 0 {
            return self.shorter(group, &units, first);
        }
        // (What is held has quantiser matrices of its own: the pictures after it say theirs.)
        if !first.starts_with(&[0, 0, 1, 0xB3]) {
            return None;
        }
        let count = usize::try_from(frames).ok()?;
        if count > MOST_HELD {
            return None;
        }
        let fields: i64 = group.iter().map(|picture| picture.shown.fields).sum();
        let room = self
            .longest
            .saturating_sub(usize::try_from(fields.saturating_add(1) / 2).ok()?);
        // When the first picture of the group after it is shown.
        let next = after.iter().filter_map(|one| one.shown.time).min()?;
        let time_of = |left: usize| {
            let frames = i64::try_from(left).unwrap_or(i64::MAX);
            next.saturating_sub(frames.saturating_mul(self.frame))
        };
        let mut held = Vec::new();
        let repeated = if count <= room {
            count
        } else {
            room.min(AHEAD)
        };
        if let Some(made) = disccraft_mpeg2venc::hold_end(&units, first, repeated) {
            held = made;
        }
        let left = count.checked_sub(held.len())?;
        if left > 0 {
            if left < FEWEST_ALONE {
                return None;
            }
            let of = |still: &Frame420| {
                let groups = (left, self.longest);
                disccraft_mpeg2venc::hold_still(&units, first, still, groups, MOST_OF_A_STILL)
            };
            let still = (self.still)(time_of(count).saturating_sub(self.frame / 2));
            let alone = still
                .as_ref()
                .and_then(of)
                .or_else(|| of(&black(&units, first)?))?;
            held.extend(alone);
        }
        let mut number = group.iter().filter_map(|one| one.shown.number).max();
        let made = (0..count)
            .zip(held)
            .map(|(at, HeldPicture { data, starts_gop })| {
                number = if starts_gop {
                    Some(0)
                } else {
                    number.and_then(|number| number.checked_add(1))
                };
                let pts = time_of(count.saturating_sub(at));
                MadePicture {
                    bytes: data,
                    pts,
                    dts: pts.saturating_sub(self.frame),
                    key: starts_gop,
                    number,
                }
            })
            .collect();
        let end = End {
            held: made,
            ..End::default()
        };
        Some((end, frames))
    }

    /// [`Place::end`] of a group of pictures `units` that is shown for one frame less.
    fn shorter(&self, group: &[Picture], units: &[&[u8]], first: &[u8]) -> Option<(End, i64)> {
        let is_closed = disccraft_psmux::es::starts_whole(first);
        let changed = disccraft_mpeg2venc::without_last(units, is_closed)?
            .into_iter()
            .map(|(number, bytes)| {
                let shown = group.get(number)?.shown;
                // (One without a time of its own has that of the one left out, which it is shown in place of.)
                let pts = shown.time.or(group.last()?.shown.time)?;
                Some((
                    number,
                    MadePicture {
                        bytes,
                        pts: pts.saturating_sub(self.frame),
                        dts: pts.saturating_sub(self.frame.saturating_mul(2)),
                        key: shown.starts_a_group,
                        number: shown.number.and_then(|number| number.checked_sub(1)),
                    },
                ))
            })
            .collect::<Option<_>>()?;
        let end = End {
            changed,
            is_shorter: true,
            held: Vec::new(),
        };
        Some((end, -1))
    }
}

/// A black picture of the size of the stream's.
fn black(units: &[&[u8]], first: &[u8]) -> Option<Frame420> {
    let header = units
        .iter()
        .chain([&first])
        .find_map(|unit| unit.strip_prefix(&[0, 0, 1, 0xB3]))?;
    let byte = |at: usize| header.get(at).copied().map(u16::from);
    let (a, b, c) = (byte(0)?, byte(1)?, byte(2)?);
    let (width, height) = ((a << 4) | (b >> 4), ((b & 0x0F) << 8) | c);
    let luma = usize::from(width).checked_mul(usize::from(height))?;
    Some(Frame420 {
        width,
        height,
        y: vec![16; luma],
        cb: vec![128; luma / 4],
        cr: vec![128; luma / 4],
    })
}
