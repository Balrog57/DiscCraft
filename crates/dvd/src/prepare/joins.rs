//! The pictures where the clips of a DVD's title meet (M6.1036).
//!
//! A clip is converted on its own, from a full buffer on, and keeps to what the disc carries beside the sound. Where it
//! follows another clip, that one's last pictures may have taken the time for its first ones: their last packs cannot be
//! sent by the time they are decoded, and the multiplexer stops there ([`DvdError::Late`]). Then only the pictures around
//! such a join are converted again, a little smaller: the last second or so of the clip before it or, where that goes on
//! the disc as it is, the first of the clip after it. The others stay as they are. So are a film clip's that have a field
//! less time than they were made for, its pulldown being that of the clip ([`crate::film_pace`]).

use crate::DvdError;
use crate::film_pace::Share;
use crate::source::{self, START_DTS};
use disccraft_mpeg2venc::without_leading;
use disccraft_psmux::es::{Picture, parse_video};
use disccraft_psmux::mux::{CodedPicture, spare_times, time_of_packs};
use disccraft_transcode::{Standard, TranscodeError, TranscodeOptions, transcode_pictures};
use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// A stretch of a title's joined video: a clip, or the black in front of one.
pub(super) struct Piece {
    /// Its bytes in the joined video.
    pub(super) bytes: Range<u64>,
    /// What it was converted from; `None` when it was not.
    pub(super) made: Option<Made>,
    /// The frames film is shown for, and how its pictures share them.
    pub(super) film: Option<(u64, Share)>,
}

/// What a clip was converted from.
pub(super) struct Made {
    pub(super) input: PathBuf,
    pub(super) options: TranscodeOptions,
    /// The clip's first picture in the whole conversion.
    pub(super) first: u64,
}

/// A second (27 MHz).
const SECOND: i64 = 27_000_000;
/// A picture whose last pack goes less than this before it is decoded may be late: [`spare_times`] is a few packs from what
/// the multiplexer does.
const BARELY: i64 = SECOND / 200;
/// How long before it is decoded a picture's last pack is to go once the pictures before it were made smaller.
const AHEAD: i64 = SECOND / 100;
/// Packs go at 1.6 milliseconds from each other: a picture sent two later than in its clip alone is not late by the join.
const PACKS: i64 = SECOND / 300;
/// How long the stretches are that are made again, the shortest first.
const STRETCHES: [i64; 3] = [SECOND, 2 * SECOND, 3 * SECOND];
/// How often one stretch is made again, each time smaller.
const TRIES: usize = 3;

/// A picture, in decoding order.
#[derive(Clone, Copy)]
struct Coded {
    bytes: u64,
    /// How long it is shown (27 MHz).
    lasts: i64,
    /// Its place in its GOP as it is shown.
    shown: u16,
    /// How long before it is decoded it can be sent in its clip alone: no join is the cause when that is little.
    alone: i64,
    /// It was converted: it can be made smaller.
    made: bool,
}

impl Coded {
    /// How much earlier it would have to be sent than `spare` before it is decoded: `ahead` of that, or as early as in its
    /// clip alone.
    fn missing(&self, spare: i64, ahead: i64) -> i64 {
        let least = if self.made { BARELY } else { i64::MIN };
        let wanted = self.alone.saturating_sub(PACKS).min(ahead).max(least);
        wanted.saturating_sub(spare)
    }
}

/// Where a GOP's bytes are.
enum Place {
    /// In the joined video.
    Joined(Range<u64>),
    New(Vec<u8>),
}

struct Group {
    place: Place,
    /// The [`Piece`] it is in.
    piece: usize,
    pictures: Vec<Coded>,
}

impl Group {
    fn bytes(&self) -> u64 {
        self.pictures.iter().map(|picture| picture.bytes).sum()
    }

    fn lasts(&self) -> i64 {
        self.pictures.iter().map(|picture| picture.lasts).sum()
    }

    /// How long its pictures are shown, in the order they are.
    fn lasts_as_shown(&self) -> Vec<i64> {
        let mut pictures: Vec<&Coded> = self.pictures.iter().collect();
        pictures.sort_by_key(|picture| picture.shown);
        pictures.into_iter().map(|picture| picture.lasts).collect()
    }
}

/// What goes on the disc beside a title's video.
#[derive(Clone, Copy)]
pub(super) struct Beside {
    /// The bits a second its sound takes in its packs.
    pub(super) sound: u32,
    /// The most packs of subtitles that go at once.
    pub(super) subtitles: u32,
}

impl Beside {
    /// How long before it is decoded each of `pictures` can be sent, with the time for the subtitles wherever they are.
    fn spare_times(self, pictures: &[CodedPicture]) -> Vec<i64> {
        let mut spare = spare_times(pictures, self.sound);
        for spare in &mut spare {
            *spare = spare.saturating_sub(time_of_packs(self.subtitles));
        }
        spare
    }
}

/// Writes the joined video `joined`, of `pieces`, to `out`, the pictures where they meet made small enough to be sent in
/// time `beside` the sound and the subtitles, as far as they can be; and says where the pieces are there. `progress`: how
/// much of it is done.
///
/// # Errors
///
/// As a conversion.
pub(super) fn mend(
    joined: &Path,
    pieces: &mut [Piece],
    beside: Beside,
    out: &Path,
    progress: &mut dyn FnMut(f32),
) -> Result<(), DvdError> {
    let file = File::open(joined).map_err(|error| crate::io_error(joined, error))?;
    let groups = groups(joined, pieces, beside)?;
    let mut title = Title {
        left: groups.iter().map(|group| group.pictures.len()).sum(),
        groups,
        file,
        path: joined,
        beside,
    };
    for piece in 0..pieces.len() {
        // `as`: a title has few clips.
        progress(piece as f32 / pieces.len() as f32);
        let mut done = 0;
        while let Some(late) = title.late(piece, done) {
            title.send_earlier(&late, pieces)?;
            done = late.last.saturating_add(1);
        }
    }
    title.write(pieces, out)
}

/// The GOPs of the video at `joined`.
fn groups(joined: &Path, pieces: &[Piece], beside: Beside) -> Result<Vec<Group>, DvdError> {
    let (video, _) = source::load_video(joined)?;
    let length = std::fs::metadata(joined)
        .map_err(|error| crate::io_error(joined, error))?
        .len();
    let mut groups = split(&video.pictures, |start, end| {
        Place::Joined(start..end.unwrap_or(length))
    });
    for group in &mut groups {
        let Place::Joined(bytes) = &group.place else {
            continue;
        };
        let at = pieces.partition_point(|piece| piece.bytes.start <= bytes.start);
        group.piece = at.saturating_sub(1);
    }
    for clip in groups.chunk_by_mut(|one, other| one.piece == other.piece) {
        let spare = beside.spare_times(&coded(clip));
        let piece = clip.first().and_then(|group| pieces.get(group.piece));
        let made = piece.is_some_and(|piece| piece.made.is_some());
        let pictures = clip.iter_mut().flat_map(|group| &mut group.pictures);
        for (picture, spare) in pictures.zip(spare) {
            (picture.alone, picture.made) = (spare, made);
        }
    }
    Ok(groups)
}

/// `pictures` as GOPs, each at the `place` of its first byte and the next one's (`None` after the last).
fn split(pictures: &[Picture], place: impl Fn(u64, Option<u64>) -> Place) -> Vec<Group> {
    // (An offset in a file fits.)
    let offset = |picture: &Picture| u64::try_from(picture.offset).unwrap_or(u64::MAX);
    let mut groups: Vec<Group> = Vec::new();
    let mut rest = pictures;
    while !rest.is_empty() {
        let next = rest.iter().skip(1).position(|picture| picture.gop_start);
        let (gop, after) = rest.split_at(next.map_or(rest.len(), |at| at.saturating_add(1)));
        // (What is before the first picture goes with it.)
        let start = match groups.is_empty() {
            true => 0,
            false => gop.first().map_or(0, offset),
        };
        groups.push(Group {
            place: place(start, after.first().map(offset)),
            piece: 0,
            pictures: gop
                .iter()
                .map(|picture| Coded {
                    bytes: u64::try_from(picture.len).unwrap_or(u64::MAX),
                    lasts: picture.duration,
                    shown: picture.temporal_reference,
                    alone: 0,
                    made: true,
                })
                .collect(),
        });
        rest = after;
    }
    groups
}

/// The pictures of `groups` as the multiplexer takes them.
fn coded(groups: &[Group]) -> Vec<CodedPicture> {
    let mut dts = START_DTS;
    let pictures = groups.iter().flat_map(|group| {
        let pictures = group.pictures.iter().enumerate();
        pictures.map(|(index, picture)| (index == 0, picture))
    });
    pictures
        .map(|(gop_start, picture)| {
            let coded = CodedPicture {
                bytes: picture.bytes,
                dts,
                gop_start,
            };
            dts = dts.saturating_add(picture.lasts);
            coded
        })
        .collect()
}

/// Pictures of a piece that cannot be sent in time, one soon after the other.
struct Late {
    piece: usize,
    /// The first and the last of them, counted from the piece's first in decoding order.
    first: usize,
    last: usize,
    /// They could in their clip alone: what is before it is the cause.
    joined: bool,
}

struct Title<'a> {
    groups: Vec<Group>,
    file: File,
    path: &'a Path,
    beside: Beside,
    /// How many pictures may be converted again: as many as there are. (With smaller peaks everywhere it is as many.)
    left: usize,
}

impl Title<'_> {
    /// Where piece `piece` is.
    fn groups_of(&self, piece: usize) -> Range<usize> {
        let start = self.groups.partition_point(|group| group.piece < piece);
        let end = self.groups.partition_point(|group| group.piece <= piece);
        start..end
    }

    fn at(&self, groups: Range<usize>) -> &[Group] {
        self.groups.get(groups).unwrap_or_default()
    }

    fn lasts(&self, groups: Range<usize>) -> i64 {
        self.at(groups).iter().map(Group::lasts).sum()
    }

    fn bytes(&self, groups: Range<usize>) -> u64 {
        self.at(groups).iter().map(Group::bytes).sum()
    }

    /// The pictures of `groups`, with when they are decoded (from any moment on) and how long before that they can be sent.
    fn sent(&self, groups: Range<usize>) -> Vec<(Coded, i64, i64)> {
        // (What is half a minute before them makes no difference.)
        let mut from = groups.start;
        while from > 0 && self.lasts(from..groups.start) < 30 * SECOND {
            from = from.saturating_sub(1);
        }
        let before = self.at(from..groups.start).iter();
        let before: usize = before.map(|group| group.pictures.len()).sum();
        let coded = coded(self.at(from..groups.end));
        let spare = self.beside.spare_times(&coded);
        let times = coded.iter().map(|picture| picture.dts).zip(spare);
        let pictures = self.at(groups).iter().flat_map(|group| &group.pictures);
        let sent = pictures.zip(times.skip(before));
        sent.map(|(picture, (dts, spare))| (*picture, dts, spare))
            .collect()
    }

    /// How much earlier the pictures of `groups` would have to be sent, the worst of them, to go `ahead` of when they are
    /// decoded.
    fn missing(&self, groups: Range<usize>, ahead: i64) -> i64 {
        let sent = self.sent(groups).into_iter();
        let missing = sent.map(|(picture, _, spare)| picture.missing(spare, ahead));
        missing.max().unwrap_or(0)
    }

    /// The first pictures of piece `piece` that may be late, after `done` of it.
    fn late(&self, piece: usize, done: usize) -> Option<Late> {
        let sent = self.sent(self.groups_of(piece)).into_iter().enumerate();
        let mut late = sent
            .skip(done)
            .filter(|(_, (picture, _, spare))| picture.missing(*spare, BARELY) > 0);
        let (first, (picture, mut dts, spare)) = late.next()?;
        let mut last = first;
        for (next, (_, at, _)) in late {
            if at.saturating_sub(dts) > SECOND {
                break;
            }
            (last, dts) = (next, at);
        }
        Some(Late {
            piece,
            first,
            last,
            joined: spare < picture.alone.saturating_sub(PACKS),
        })
    }

    /// Makes pictures before those that are `late` smaller, and them, for them to be sent in time, as far as it can be
    /// done. (The multiplexer may take what is left all the same: where the sound is over.)
    fn send_earlier(&mut self, late: &Late, pieces: &[Piece]) -> Result<(), DvdError> {
        for clip in self.clips_at(late) {
            let Some(made) = pieces.get(clip).and_then(|clip| clip.made.as_ref()) else {
                continue;
            };
            for (index, long) in STRETCHES.into_iter().enumerate() {
                let stretch = self.stretch(clip, late, long);
                let longer = STRETCHES.get(index.saturating_add(1));
                let longer = longer.map(|long| self.stretch(clip, late, *long));
                let more = longer.is_some_and(|longer| longer != stretch);
                if self.make_smaller(stretch, late, (made, more))? {
                    return Ok(());
                }
                if !more {
                    break;
                }
            }
        }
        Ok(())
    }

    /// The clips that the pictures that are `late` are in or come just after: where one before theirs is the cause, that,
    /// theirs, and then those before that one, when it is short.
    fn clips_at(&self, late: &Late) -> Vec<usize> {
        let Some(before) = late.piece.checked_sub(1).filter(|_| late.joined) else {
            return vec![late.piece];
        };
        let mut clips = vec![before, late.piece];
        let mut between = 0_i64;
        for clip in (0..before).rev() {
            between = between.saturating_add(self.lasts(self.groups_of(clip.saturating_add(1))));
            if between > 2 * SECOND {
                break;
            }
            clips.push(clip);
        }
        clips
    }

    /// The GOP of piece `piece` that its picture `number`, in decoding order, is in.
    fn group_at(&self, piece: usize, number: usize) -> usize {
        let of_piece = self.groups_of(piece);
        let mut pictures = 0_usize;
        let before = self.at(of_piece.clone()).iter().take_while(|group| {
            pictures = pictures.saturating_add(group.pictures.len());
            pictures <= number
        });
        of_piece.start.saturating_add(before.count())
    }

    /// The GOPs of clip `clip` to make smaller for those that are `late`, which last for `long` or a little longer: where
    /// these are in another one its last ones, else those up to the one after them.
    fn stretch(&self, clip: usize, late: &Late, long: i64) -> Range<usize> {
        let all = self.groups_of(clip);
        let (mut start, mut end) = (all.end, all.end);
        if clip == late.piece {
            start = self.group_at(clip, late.first);
            end = self
                .group_at(clip, late.last)
                .saturating_add(2)
                .min(all.end);
        }
        let upto = start;
        while start > all.start && self.lasts(start..upto) < long {
            start = start.saturating_sub(1);
        }
        while end < all.end && self.lasts(start..end) < long {
            end = end.saturating_add(1);
        }
        start..end
    }

    /// Makes `groups`, of the clip `made`, again, small enough for them, the pictures that are `late` and the GOP after
    /// them to be sent in time; says whether they are. When they are not, they stay as small as it helped. With `more`, when
    /// there is a longer stretch to make smaller: not when much of these would go.
    fn make_smaller(
        &mut self,
        mut groups: Range<usize>,
        late: &Late,
        (made, more): (&Made, bool),
    ) -> Result<bool, DvdError> {
        let checked = |title: &Self, groups: &Range<usize>| {
            let last = title.group_at(late.piece, late.last).saturating_add(1);
            let end = last.max(groups.end).saturating_add(1);
            groups.start..end.min(title.groups_of(late.piece).end)
        };
        let has = self.bytes(groups.clone());
        let least = has / 2;
        let mut missing = self.missing(checked(self, &groups), AHEAD);
        let by = bytes_in(missing, made.options.max_bitrate);
        if more && by > has / 4 {
            return Ok(false);
        }
        let mut size = has;
        for tried in 0..TRIES {
            if size <= least {
                break;
            }
            let by = bytes_in(missing, made.options.max_bitrate);
            // (A little less changes what is made too little to count on.)
            let least_step = if tried > 0 { has / 32 } else { 0 };
            let step = by.saturating_add(by / 10).max(least_step);
            size = size.saturating_sub(step).max(least);
            let Some((new, next)) = self.made_again(&groups, made, size)? else {
                continue;
            };
            let now = groups.start..groups.start.saturating_add(new.len());
            // With the GOP after them, when that has changed.
            let after = next.iter().len();
            let replaced = groups.start..groups.end.saturating_add(after);
            let new = new.into_iter().chain(next);
            let old: Vec<Group> = self.groups.splice(replaced, new).collect();
            // (Pictures that cannot be any finer take less than they are given.)
            size = size.min(self.bytes(now.clone()));
            let left = self.missing(checked(self, &now), AHEAD);
            if left >= missing {
                let now = now.start..now.end.saturating_add(after);
                let _ = self.groups.splice(now, old).count();
                continue;
            }
            (groups, missing) = (now, left);
            if self.missing(checked(self, &groups), BARELY) <= 0 {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The pictures of `groups`, of one clip, converted again in `size` bytes, and the GOP after them when its first
    /// pictures, which need the one before, are now among them. `None` when they cannot be coded so small.
    fn made_again(
        &mut self,
        groups: &Range<usize>,
        made: &Made,
        size: u64,
    ) -> Result<Option<(Vec<Group>, Option<Group>)>, DvdError> {
        let stretch = self.at(groups.clone());
        let before = self.at(0..groups.start);
        let Some(piece) = stretch.first().map(|group| group.piece) else {
            return Ok(None);
        };
        let mut lasts: Vec<i64> = stretch.iter().flat_map(Group::lasts_as_shown).collect();
        let mut next = None;
        if let Some(group) = self.groups.get(groups.end)
            && let Some(leading) = group.pictures.first().map(|picture| picture.shown)
            && (group.piece, leading > 0) == (piece, true)
        {
            lasts.extend(group.lasts_as_shown().iter().take(usize::from(leading)));
            let Some(closed) = self.closed(group, leading)? else {
                return Ok(None);
            };
            next = Some(closed);
        }

        let of_clip = before.iter().filter(|group| group.piece == piece);
        let skipped: usize = of_clip.map(|group| group.pictures.len()).sum();
        let first = u64::try_from(skipped).ok();
        let first = first.and_then(|skipped| made.first.checked_add(skipped));
        let last = u64::try_from(lasts.len()).ok();
        let last = first
            .zip(last)
            .and_then(|(first, count)| first.checked_add(count));
        let left = self.left.checked_sub(lasts.len());
        let (Some(first), Some(last), Some(left)) = (first, last, left) else {
            return Ok(None);
        };
        let options = TranscodeOptions {
            video_bitrate: bit_rate(size, lasts.len(), &made.options),
            ..made.options.clone()
        };
        // What can have come when the first of them is decoded: what is before it goes as it did. (They may use all of it
        // up, as a clip's pictures do; not the last of it, which may be late.)
        let sent = self.sent(groups.start.saturating_sub(1)..groups.start);
        let buffer = sent.last().map(|(picture, _, spare)| {
            let time = spare.saturating_add(picture.lasts).saturating_sub(AHEAD);
            bytes_in(time, options.max_bitrate).saturating_mul(8)
        });
        self.left = left;
        let data = match transcode_pictures(&made.input, first..last, &options, buffer) {
            Ok(data) => data,
            Err(TranscodeError::Encode(_)) => return Ok(None),
            Err(error) => return Err(super::transcode_error(&made.input, &error)),
        };
        let pictures = parse_video(&data, 0)
            .map_err(|error| DvdError::Invalid(format!("video parse error: {error}")))?
            .pictures;
        if pictures.len() != lasts.len() {
            return Ok(None);
        }
        let mut new = split(&pictures, |start, end| {
            let start = usize::try_from(start).unwrap_or(usize::MAX);
            let end = end.and_then(|end| usize::try_from(end).ok());
            let bytes = data.get(start..end.unwrap_or(data.len()));
            Place::New(bytes.unwrap_or_default().to_vec())
        });
        // Each is shown for as long as the one in its place was: film's are paced over the clip.
        let mut lasts = lasts.into_iter();
        for group in &mut new {
            group.piece = piece;
            let mut pictures: Vec<&mut Coded> = group.pictures.iter_mut().collect();
            pictures.sort_by_key(|picture| picture.shown);
            for (picture, lasts) in pictures.into_iter().zip(&mut lasts) {
                picture.lasts = lasts;
            }
        }
        Ok(Some((new, next)))
    }

    /// `group` without the `leading` pictures shown before its first one in decoding order.
    fn closed(&self, group: &Group, leading: u16) -> Result<Option<Group>, DvdError> {
        let Some(bytes) = without_leading(&self.read(group)?) else {
            return Ok(None);
        };
        let pictures = group.pictures.iter().filter_map(|picture| {
            let shown = picture.shown.checked_sub(leading)?;
            Some(Coded { shown, ..*picture })
        });
        let closed = Group {
            pictures: pictures.collect(),
            place: Place::New(bytes),
            piece: group.piece,
        };
        Ok(Some(closed))
    }

    /// The bytes of `group`.
    fn read(&self, group: &Group) -> Result<Vec<u8>, DvdError> {
        let bytes = match &group.place {
            Place::New(bytes) => return Ok(bytes.clone()),
            Place::Joined(bytes) => bytes,
        };
        let mut data = Vec::new();
        let mut file = &self.file;
        file.seek(SeekFrom::Start(bytes.start))
            .and_then(|_| {
                let length = bytes.end.saturating_sub(bytes.start);
                file.take(length).read_to_end(&mut data)
            })
            .map_err(|error| crate::io_error(self.path, error))?;
        Ok(data)
    }

    /// Writes the video to `out`, and where its `pieces` are there.
    fn write(&self, pieces: &mut [Piece], out: &Path) -> Result<(), DvdError> {
        let io = |error: std::io::Error| crate::io_error(out, error);
        let mut output = BufWriter::with_capacity(1 << 20, File::create(out).map_err(io)?);
        let mut at = 0_u64;
        for clip in self.groups.chunk_by(|one, other| one.piece == other.piece) {
            let start = at;
            for group in clip {
                // (A GOP is a second at most.)
                let data = self.read(group)?;
                output.write_all(&data).map_err(io)?;
                at = at.saturating_add(u64::try_from(data.len()).unwrap_or(u64::MAX));
            }
            let piece = clip.first().and_then(|group| pieces.get_mut(group.piece));
            if let Some(piece) = piece {
                piece.bytes = start..at;
            }
        }
        // (The video's end is made without its code.)
        if let Some(Place::New(_)) = self.groups.last().map(|group| &group.place) {
            output.write_all(&[0, 0, 1, 0xB7]).map_err(io)?;
        }
        output.flush().map_err(io)
    }
}

/// The average bit rate at which `count` pictures of a conversion with `options` take `size` bytes.
fn bit_rate(size: u64, count: usize, options: &TranscodeOptions) -> u32 {
    let picture = match (options.standard, options.film) {
        (Standard::Ntsc, true) => 1001.0 / 24_000.0,
        (Standard::Ntsc, false) => 1001.0 / 30_000.0,
        (Standard::Pal, _) => 1.0 / 25.0,
    };
    // `as` saturates; a few seconds of a DVD.
    (size as f64 * 8.0 / (count.max(1) as f64 * picture)).max(1.0) as u32
}

/// The bytes a stream of `rate` bits a second carries in `time` (27 MHz).
fn bytes_in(time: i64, rate: u32) -> u64 {
    let bits = i128::from(time.max(0)) * i128::from(rate) / i128::from(SECOND);
    u64::try_from(bits / 8).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::{Beside, Coded, Group, Late, Place, STRETCHES, Title};
    use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, Format};
    use disccraft_mpeg2venc::{Frame420, Standard};
    use disccraft_project::{AudioTrack, Link, Project};
    use disccraft_test_support::TempDir;
    use std::error::Error;
    use std::ops::Range;
    use std::path::{Path, PathBuf};

    /// Four seconds of silence: 16 bits, 48 kHz, stereo.
    fn sound() -> Vec<u8> {
        let data = vec![0_u8; 4 * 48_000 * 4];
        let length = u32::try_from(data.len()).unwrap_or(0);
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + length).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
        wav.extend(48_000_u32.to_le_bytes());
        wav.extend(192_000_u32.to_le_bytes());
        wav.extend(b"\x04\0\x10\0data");
        wav.extend(length.to_le_bytes());
        wav.extend(data);
        wav
    }

    /// Two seconds of NTSC video, the pictures `busy` of them noise, as large as a DVD carries it beside [`sound`].
    fn video(busy: &Range<usize>) -> Result<Vec<u8>, Box<dyn Error>> {
        let mut encoder = Encoder::new(EncoderConfig {
            standard: Standard::Ntsc,
            gop_size: 15,
            bitrate: 8_000_000,
            max_bitrate: 8_264_000,
            wide: false,
            format: Format::Sd,
            pulldown: false,
        })?;
        let mut stream = Vec::new();
        let mut seed = 1_u32;
        for index in 0..60 {
            let levels = if busy.contains(&index) { 160 } else { 4 };
            let mut noise = || {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (seed >> 16).to_le_bytes()[0] % levels
            };
            stream.extend(encoder.encode_frame(&Frame420 {
                width: 720,
                height: 480,
                y: (0..720 * 480).map(|_| 40 + noise()).collect(),
                cb: vec![128; 360 * 240],
                cr: vec![128; 360 * 240],
            })?);
        }
        stream.extend(encoder.finish());
        Ok(stream)
    }

    /// The files `dir` has whose names end in `end`, the oldest first.
    fn files(dir: &Path, end: &str) -> Result<Vec<PathBuf>, Box<dyn Error>> {
        let mut found = Vec::new();
        for file in std::fs::read_dir(dir)? {
            let file = file?;
            if file.file_name().to_string_lossy().ends_with(end) {
                found.push((file.metadata()?.modified()?, file.path()));
            }
        }
        found.sort();
        Ok(found.into_iter().map(|(_, path)| path).collect())
    }

    /// M6.1036: pictures in the middle of a film clip, which its pulldown gives less time than they were made for, are made
    /// smaller with those before them when the clip was converted. One that goes on the disc as it is cannot be, and no clip
    /// beside it is the cause.
    #[test]
    fn pictures_late_in_the_middle_of_a_clip_are_found() -> Result<(), Box<dyn Error>> {
        let dir = TempDir::new("late")?;
        let path = dir.path().join("a.m2v");
        std::fs::write(&path, [])?;
        // Two clips of ten GOPs at 24 pictures a second, 7 Mbit a second but for one GOP at 15 Mbit.
        let title = |made: bool, at_the_join: bool| -> Result<Title<'_>, Box<dyn Error>> {
            let mut groups = Vec::new();
            for number in 0..20 {
                let late = number == if at_the_join { 10 } else { 16 };
                let pictures = (0..12).map(|picture| Coded {
                    bytes: if late { 80_000 } else { 36_000 },
                    lasts: super::SECOND / 24,
                    shown: picture,
                    // (Not in time without what is before the clip either, or well before they are decoded.)
                    alone: if at_the_join { 1 } else { -10 } * super::SECOND / 10,
                    made,
                });
                groups.push(Group {
                    place: Place::New(Vec::new()),
                    piece: number / 10,
                    pictures: pictures.collect(),
                });
            }
            Ok(Title {
                left: 0,
                groups,
                file: std::fs::File::open(&path)?,
                path: &path,
                beside: Beside {
                    sound: 192_000,
                    subtitles: 0,
                },
            })
        };
        let found = title(true, false)?;
        assert!(found.late(0, 0).is_none());
        let late = found.late(1, 0).ok_or("not found")?;
        let Late {
            piece,
            first,
            last,
            joined,
        } = late;
        assert_eq!((piece, joined), (1, false));
        // In that GOP, the seventh, until the next one has caught up.
        assert!((72..84).contains(&first) && (84..96).contains(&last));
        assert!(found.late(1, last + 1).is_none());
        assert_eq!(found.clips_at(&late), [1]);
        let stretches = STRETCHES.map(|long| found.stretch(1, &late, long));
        assert_eq!(stretches, [14..19, 12..19, 10..19]);
        assert!(title(false, false)?.late(1, 0).is_none());

        // After another clip that took the time for them, that one first.
        let found = title(false, true)?;
        let late = found.late(1, 0).ok_or("not found")?;
        assert!(late.joined);
        assert_eq!(found.clips_at(&late), [0, 1]);
        assert_eq!(found.stretch(0, &late, STRETCHES[0]), 8..10);
        Ok(())
    }

    /// M6.1036: where a clip that ends in large pictures is followed by one that starts with them, only those pictures are
    /// converted again for the disc: the clips were all converted again, smaller throughout, and where the first goes on
    /// the disc as it is the build could end there. With film's pulldown too, and with a moment of black in between.
    #[test]
    fn only_the_pictures_where_clips_meet_are_made_smaller() -> Result<(), Box<dyn Error>> {
        let dir = TempDir::new("joins")?;
        let (one, other) = (dir.path().join("a.m2v"), dir.path().join("b.m2v"));
        std::fs::write(&one, video(&(25..60))?)?;
        std::fs::write(&other, video(&(0..35))?)?;
        let wav = dir.path().join("a.wav");
        std::fs::write(&wav, sound())?;
        for (name, converted, film, gap) in [
            ("as it is", false, false, 0),
            ("film", true, true, 0),
            ("gap", true, false, 2),
        ] {
            let mut project = Project::default();
            let clips = [project.add_asset(&one)?, project.add_asset(&other)?];
            for (clip, converted) in clips.into_iter().zip([converted, true]) {
                let found = project.assets.get_mut(&clip).ok_or("no asset")?;
                found.transcode_kbps = converted.then_some(8_000);
                found.transcode_film = film;
            }
            let [first, second] = clips;
            let timeline = project.add_timeline(first, None)?;
            project.settings.first_play = Link::Timeline {
                id: timeline,
                chapter: 0,
            };
            let sound = project.add_asset(&wav)?;
            let found = project.timeline_mut(timeline).ok_or("no timeline")?;
            found.audio = vec![AudioTrack::of(sound)];
            found.more_video = vec![second];
            found.video_gaps = vec![0, gap];
            let cache = dir.path().join(format!("cache {name}"));
            let out = dir.path().join(format!("disc {name}"));
            let built = crate::build_video_ts_with(&project, &out, &cache, &mut |_, _| {});
            assert!(built.is_ok(), "{name}: {built:?}");

            // Each clip is converted once, the video joined twice.
            let joined = files(&cache, ".joined.m2v")?;
            let conversions = files(&cache, ".m2v")?.len() - joined.len();
            assert_eq!(conversions, 1 + usize::from(converted), "{name}");
            let [before, after] = joined.as_slice() else {
                return Err(format!("{name}: {} joined videos", joined.len()).into());
            };
            let (old, new) = (std::fs::read(before)?, std::fs::read(after)?);
            let same = |one: &mut dyn Iterator<Item = (&u8, &u8)>| {
                one.take_while(|(one, other)| one == other).count()
            };
            let start = same(&mut old.iter().zip(&new));
            let end = same(&mut old.iter().rev().zip(new.iter().rev()));
            eprintln!(
                "{name}: {} of {} bytes, {start} at the start and {end} at the end the same",
                new.len(),
                old.len()
            );
            assert!(new.len() < old.len() && start + end > old.len() / 2);

            // As many pictures, which decode, shown for as long, the fields one after the other.
            let shown = |data: &[u8]| -> Result<_, Box<dyn Error>> {
                let mut decoder = craft_video::mpeg2::Decoder::new();
                let mut pictures = Vec::new();
                for (at, unit) in craft_video::mpeg2::access_units(data)
                    .into_iter()
                    .enumerate()
                {
                    pictures.extend(decoder.decode(&data[unit], at as i64)?);
                }
                pictures.extend(decoder.flush());
                let flags = pictures.iter();
                let flags: Vec<(bool, bool)> = flags
                    .map(|picture| (picture.top_field_first, picture.repeat_first_field))
                    .collect();
                Ok((decoder.errors(), flags))
            };
            let (old, new) = (shown(&old)?, shown(&new)?);
            assert_eq!(new, old, "{name}");
            assert_eq!(new.0, 0);
            if film {
                let mut fields = 0;
                for (top, repeat) in &new.1 {
                    assert_eq!(*top, fields % 2 == 0, "{name}: field {fields}");
                    fields += 2 + usize::from(*repeat);
                }
                assert_eq!(fields, 2 * 120);
            }
        }
        Ok(())
    }
}
