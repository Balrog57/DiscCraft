//! Trimming H.264 that goes on a Blu-ray as it is ([`crate::demux_h264_for_bd`]): a clip can start only on a
//! picture that needs none before it (an IDR picture: ITU-T H.264 7.4.1.2.4, `nal_unit_type` 5; M6.782: or a plain I
//! picture that opens a GOP, which is made one: [`disccraft_transcode::h264_in_point`]) and end only in front of a key
//! picture, as an MPEG-2 clip is trimmed at its GOPs.
//!
//! A trim counts frames of the disc's standard rate (29.97 or 25 a second) from the file's first shown picture;
//! a key picture is "on" the frame its time rounds to.
//!
//! M6.788: what cannot be shown without pictures that are not of the clip is encoded beside its own pictures
//! ([`Encoded`]): those from the start of a file whose edit hides the start of a group of pictures up to the next one.
//! M6.789: an out point in front of an open group is where the first of the pictures shown before the group's I picture is:
//! those are decoded after that one. An older project's is on the I picture itself: its clip has them encoded.
//!
//! M6.990: clips that are one part of the file (one cut in two, the two side by side) are trimmed as one: nothing between
//! them is missing then, wherever the cut is. So an in point can be on the first of those pictures too, when the clip
//! before it ends there ([`CutPoints::nearest_beside`]); once that clip has gone, they are encoded.

use std::cell::RefCell;
use std::ops::Range;
use std::path::{Path, PathBuf};

use disccraft_project::{ClipTrim, Tick};
use disccraft_transcode::h264_in_point::{self, InPoint};
use disccraft_transcode::h264_start::Shift;
use disccraft_transcode::hd::AccessUnit;

use crate::{DvdError, H264Samples, Passthrough};

/// The trimmed part of a file's H.264 that goes on a Blu-ray as it is.
#[derive(Debug)]
pub enum TrimmedPassthrough {
    /// Units of an Annex B stream in the build cache (their offsets are in that file), timed from 0.
    Stream {
        /// The Annex B stream.
        es: PathBuf,
        /// The units that play, in decoding order.
        units: Vec<AccessUnit>,
    },
    /// Pictures left in their Matroska or MP4 file.
    Samples(H264Samples),
    /// Pictures left in their transport stream (M6.367).
    Transport(crate::TsUnits),
    /// HD MPEG-2 (M6.385): units of an elementary stream (the file itself, or the build cache's), timed from 0.
    Mpeg2Stream {
        /// The MPEG-2 video elementary stream.
        es: PathBuf,
        /// The units that play, in decoding order.
        units: Vec<AccessUnit>,
    },
    /// HD MPEG-2 pictures left in their transport stream (M6.385).
    Mpeg2Transport(crate::TsUnits),
}

impl TrimmedPassthrough {
    /// Whether the part is MPEG-2 video (else H.264).
    #[must_use]
    pub fn is_mpeg2(&self) -> bool {
        matches!(self, Self::Mpeg2Stream { .. } | Self::Mpeg2Transport(_))
    }
}

/// Ticks in a second (the project's time base).
pub(crate) const TICKS_PER_SECOND: i64 = 254_016_000_000;

/// How much before the middle of a frame a picture that is encoded is asked for, in ticks (a microsecond): an encoder that
/// counts a file's frames from its start takes the right one there even when the pictures are just half a frame beside
/// those.
pub(crate) const A_MOMENT: i64 = TICKS_PER_SECOND / 1_000_000;

/// M6.788: pictures of a clip that are encoded, beside its own ones that go on the disc as they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Encoded {
    /// A time in the file at which the first of them is shown: the middle of its frame.
    pub from: Tick,
    /// How many there are, one for each frame of the title.
    pub frames: u32,
}

/// What a trimmed clip plays ([`Passthrough::trimmed`]).
#[derive(Debug)]
pub struct TrimmedClip {
    /// What is encoded in front of its own pictures, if anything.
    pub before: Option<Encoded>,
    /// Its own pictures, timed from 0.
    pub own: TrimmedPassthrough,
    /// M6.789: what is encoded after them, if anything.
    pub after: Option<Encoded>,
}

/// The frame of the standard rate a 90 kHz time (from the first shown picture) rounds to.
pub(crate) fn frame_of(time: i64, rate: (u32, u32)) -> Option<i64> {
    let denominator = i128::from(rate.1).checked_mul(90_000)?;
    if denominator == 0 {
        return None;
    }
    let numerator = i128::from(time).checked_mul(i128::from(rate.0))?;
    let frame = numerator
        .checked_mul(2)?
        .checked_add(denominator)?
        .div_euclid(denominator.checked_mul(2)?);
    i64::try_from(frame).ok()
}

/// The first shown picture's time.
fn origin(units: &[AccessUnit]) -> Option<i64> {
    units.iter().map(|unit| unit.pts).min()
}

/// Where the key pictures of `units`, whose file starts at `origin`, are: the frame (of `rate`) each is on, with its
/// index, in order of the frames (one for a frame: the first in the stream).
fn key_frames(units: &[AccessUnit], origin: i64, rate: (u32, u32)) -> Vec<(i64, usize)> {
    let mut keys: Vec<(i64, usize)> = units
        .iter()
        .enumerate()
        .filter(|(_, unit)| unit.keyframe)
        .filter_map(|(index, unit)| Some((frame_of(unit.pts.checked_sub(origin)?, rate)?, index)))
        .collect();
    keys.sort_unstable();
    keys.dedup_by_key(|(frame, _)| *frame);
    keys
}

/// How many units before a picture are looked at for one shown after it: more than a decoder keeps waiting (16 pictures, of
/// two fields), and than are decoded and shown while it does. (Not all of them: that is asked of every group of a file.)
const WAITING: usize = 256;

/// M6.789: where a clip ends that ends in front of the key picture `index` of `units`, and how many pictures are shown from
/// there to that one: the first of those it leads (an open group's, shown before it but decoded after it). The key
/// picture's own time when there are none, or when one decoded before it is shown among them.
fn end_before(units: &[AccessUnit], index: usize) -> Option<(i64, u32)> {
    let key = units.get(index)?.pts;
    let leading = units
        .get(index.checked_add(1)?..)?
        .iter()
        .take_while(|unit| !unit.keyframe)
        .map(|unit| unit.pts)
        .filter(|pts| *pts < key);
    let Some(first) = leading.clone().min() else {
        return Some((key, 0));
    };
    let among = units
        .get(index.saturating_sub(WAITING)..index)?
        .iter()
        .any(|unit| (first..key).contains(&unit.pts));
    if among {
        return Some((key, 0));
    }
    Some((first, u32::try_from(leading.count()).ok()?))
}

/// What plays of a stream that is trimmed ([`trimmed_units`]).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Kept {
    /// The units, by their numbers in the whole stream; and the same, timed as a whole stream is (the first shown picture
    /// where the whole stream's was).
    pub(crate) indices: Vec<usize>,
    pub(crate) units: Vec<AccessUnit>,
    /// M6.990: the pictures before them from the in point on, which need the group before it: the time of the first in the
    /// stream, and how many there are.
    pub(crate) led: Option<(i64, u32)>,
    /// M6.789: the pictures after them up to the out point, which cannot be decoded without the one it is on: the time of
    /// the first in the stream, and how many there are.
    missed: Option<(i64, u32)>,
}

/// The units of `units`, whose file starts at `origin`, that play when the clip is trimmed to `trim`. `None` when the
/// trim's in point is neither on a key picture nor on the first of those it leads, or its out point is neither where a clip
/// can end in front of one ([`end_before`]), nor on one, nor at (or past) the end.
pub(crate) fn trimmed_units(
    units: &[AccessUnit],
    origin: i64,
    trim: ClipTrim,
    rate: (u32, u32),
) -> Option<Kept> {
    let keys = key_frames(units, origin, rate);
    let key_on = |frame: u32| {
        keys.iter()
            .find(|(on, _)| *on == i64::from(frame))
            .map(|(_, index)| *index)
    };
    let leads_on = |frame: u32| {
        keys.iter().find_map(|(_, index)| {
            let (end, count) = end_before(units, *index)?;
            let on = frame_of(end.checked_sub(origin)?, rate)?;
            (on == i64::from(frame)).then_some((*index, end, count))
        })
    };
    let ends_on = |frame: u32| leads_on(frame).map(|(index, end, _)| (index, end));
    let mut led = None;
    let (first, from) = if trim.start == 0 {
        // (What a file shows before its first unit is encoded: [`TrimmedClip::before`].)
        (0, units.iter().map(|unit| unit.pts).min())
    } else {
        let first = match (key_on(trim.start), leads_on(trim.start)) {
            (Some(first), _) => first,
            (None, Some((first, time, count))) => {
                led = (count > 0).then_some((time, count));
                first
            }
            (None, None) => return None,
        };
        (first, Some(units.get(first)?.pts))
    };
    let mut missed = None;
    let (last, to) = match trim.end {
        None => (units.len(), None),
        Some(end) => match (ends_on(end), key_on(end)) {
            (Some((last, to)), _) => (last, Some(to)),
            (None, Some(last)) => {
                let (to, count) = end_before(units, last)?;
                missed = (count > 0).then_some((to, count));
                (last, Some(to))
            }
            (None, None) => {
                // At or past the last picture: the clip plays to its end.
                let length = units
                    .iter()
                    .filter_map(|unit| frame_of(unit.pts.checked_sub(origin)?, rate))
                    .max()?
                    .checked_add(1)?;
                if i64::from(end) < length {
                    return None;
                }
                (units.len(), None)
            }
        },
    };
    if last <= first {
        return None;
    }
    // In decoding order from the in point's picture up to the out point's; pictures shown before the first (an open
    // GOP's leading pictures) or from the out point on do not belong to the part.
    let delta = from.map_or(0, |from| from.saturating_sub(origin));
    let mut indices = Vec::new();
    let mut kept = Vec::new();
    for (index, unit) in units.iter().enumerate().take(last).skip(first) {
        if from.is_some_and(|from| unit.pts < from) || to.is_some_and(|to| unit.pts >= to) {
            continue;
        }
        indices.push(index);
        kept.push(AccessUnit {
            offset: unit.offset,
            len: unit.len,
            pts: unit.pts.checked_sub(delta)?,
            dts: unit.dts.checked_sub(delta)?,
            keyframe: unit.keyframe,
        });
    }
    (!kept.is_empty()).then_some(Kept {
        indices,
        units: kept,
        led,
        missed,
    })
}

/// The part of a stream that a trimmed clip plays.
#[derive(Debug)]
pub(crate) struct Part {
    /// Its units, in decoding order, by their numbers in the whole stream; and the same, timed as a whole stream is.
    pub(crate) indices: Vec<usize>,
    pub(crate) units: Vec<AccessUnit>,
    /// M6.782: those that are not as they are in the stream, by their place in the part.
    pub(crate) made: Vec<(usize, Vec<u8>)>,
    /// The places of those whose headers are counted from the part's start, but for the ones of `made`, and how the
    /// file's own are.
    pub(crate) counted: Option<(Range<usize>, Shift)>,
}

impl Part {
    /// Makes the first units of the part, the units `whole` of an H.264 stream read by `read`, ones a title can start
    /// with. `counted` tells how the headers of a unit are counted already: nothing when they are the file's own, `None`
    /// when the unit is not in the file. `None` when that cannot be done.
    pub(crate) fn open(
        &mut self,
        whole: &[AccessUnit],
        progress: &mut dyn FnMut(f32),
        read: Read<'_>,
        counted: &dyn Fn(usize) -> Option<Option<Shift>>,
    ) -> Option<()> {
        let shown: Vec<i64> = whole.iter().map(|unit| unit.pts).collect();
        let InPoint {
            changed,
            next,
            shift,
        } = h264_in_point::in_point(*self.indices.first()?, &shown, read)?;
        for (unit, bytes) in changed {
            // (The part can end before the last of them.)
            if let Ok(at) = self.indices.binary_search(&unit) {
                self.units.get_mut(at)?.len = u32::try_from(bytes.len()).ok()?;
                self.made.push((at, bytes));
            }
        }
        let from = self.indices.partition_point(|unit| *unit < next);
        let rest = self.units.get_mut(from..)?;
        let Some(shift) = shift.filter(|_| !rest.is_empty()) else {
            return Some(());
        };
        let indices = &self.indices;
        let number = |at: usize| indices.get(at).copied();
        let until = crate::h264_open::count_from_start(&shift, from, rest, progress, &|at| {
            read(number(at)?)
        })?;
        let mut before = None;
        for at in from..until {
            let unit = number(at)?;
            match counted(unit) {
                Some(own) => {
                    let _ = before.get_or_insert(own);
                }
                None => {
                    let bytes = crate::h264_open::counted(&shift, &read(unit)?)?;
                    self.made.push((at, bytes));
                }
            }
        }
        let shift = match before.flatten() {
            Some(before) => before.then(&shift),
            None => shift,
        };
        self.counted = Some((from..until, shift));
        Some(())
    }
}

/// Reads a unit of a stream, by its number, as Annex B bytes.
type Read<'a> = &'a dyn Fn(usize) -> Option<Vec<u8>>;

/// Whether an Annex B access unit is an IDR picture: its first slice is a `nal_unit_type` 5.
#[must_use]
pub fn is_idr(unit: &[u8]) -> bool {
    let mut at = 0usize;
    while let Some(found) = unit
        .get(at..)
        .and_then(|rest| rest.windows(3).position(|code| code == [0, 0, 1]))
    {
        let header = at.saturating_add(found).saturating_add(3);
        match unit.get(header).map(|byte| byte & 0x1F) {
            Some(5) => return true,
            Some(1) | None => return false,
            Some(_) => at = header,
        }
    }
    false
}

impl Passthrough {
    /// The access units of the stream, in decoding order.
    ///
    /// # Errors
    ///
    /// When the index in the cache cannot be read.
    pub fn units(&self) -> Result<Vec<AccessUnit>, DvdError> {
        match self {
            Self::Samples(samples) => Ok(samples.units().to_vec()),
            Self::Transport(ts) | Self::TransportMpeg2(ts) => Ok(ts.units().to_vec()),
            Self::Stream { index, .. } | Self::Mpeg2 { index, .. } => {
                disccraft_transcode::hd::read_h264_index(index)
                    .map_err(|error| DvdError::Unsupported(format!("{}: {error}", index.display())))
            }
        }
    }

    /// The file the units are read from.
    fn file(&self) -> &Path {
        match self {
            Self::Samples(samples) => samples.path(),
            Self::Transport(ts) | Self::TransportMpeg2(ts) => ts.path(),
            Self::Stream { es, .. } | Self::Mpeg2 { es, .. } => es,
        }
    }

    /// Access unit `index` of `units` ([`Self::units`]) as Annex B bytes, read from `file` ([`Self::file`], opened).
    fn read_unit(
        &self,
        file: &mut std::fs::File,
        units: &[AccessUnit],
        index: usize,
    ) -> std::io::Result<Vec<u8>> {
        match self {
            Self::Samples(samples) => samples.read(file, index),
            Self::Transport(ts) | Self::TransportMpeg2(ts) => ts.read(file, index),
            Self::Stream { .. } | Self::Mpeg2 { .. } => {
                let unit = units
                    .get(index)
                    .ok_or_else(|| std::io::Error::other(format!("no unit {index}")))?;
                disccraft_transcode::hd::read_unit(file, unit.offset, unit.len)
            }
        }
    }

    /// M6.788: the pictures in front of its own ones that a clip from the start of the file plays, which are encoded: those
    /// of a group of pictures whose first ones the file's edit hides.
    #[must_use]
    pub fn encoded_start(&self) -> Option<Encoded> {
        match self {
            Self::Samples(samples) => samples.encoded_start(),
            _ => None,
        }
    }

    /// When the file starts, on the clock of `units` ([`Self::units`]).
    fn start(&self, units: &[AccessUnit]) -> Option<i64> {
        match self.encoded_start() {
            Some(_) => Some(0),
            None => origin(units),
        }
    }

    /// Whether the video is MPEG-2 (M6.385): a GOP's I picture starts it (the open GOP's leading B pictures are left
    /// out).
    fn is_mpeg2(&self) -> bool {
        matches!(self, Self::Mpeg2 { .. } | Self::TransportMpeg2(_))
    }

    /// The part of the stream that plays when the clip is trimmed to `trim` (frames of `rate`, the disc's
    /// standard rate). `None` when the stream cannot be cut there ([`trimmed_units`]), or no title can start with the in
    /// point's picture: the clip is then encoded. `progress` is told how far the part has been read (0 to 1), when it
    /// has to be.
    ///
    /// # Errors
    ///
    /// When the stream or its index cannot be read.
    pub fn trimmed(
        &self,
        trim: ClipTrim,
        rate: (u32, u32),
        progress: &mut dyn FnMut(f32),
    ) -> Result<Option<TrimmedClip>, DvdError> {
        let units = self.units()?;
        let start = self.start(&units);
        let Some(kept) = start.and_then(|start| trimmed_units(&units, start, trim, rate)) else {
            return Ok(None);
        };
        let beside = |pictures: Option<(i64, u32)>| {
            let (pictures, start) = pictures.zip(start)?;
            self.encoded_beside(&units, start, pictures)
        };
        let (led, after) = (beside(kept.led), beside(kept.missed));
        let mut part = Part {
            indices: kept.indices,
            units: kept.units,
            made: Vec::new(),
            counted: None,
        };
        if trim.start > 0 && !self.is_mpeg2() {
            let path = self.file();
            let file = std::fs::File::open(path).map_err(|error| crate::io_error(path, error))?;
            let file = RefCell::new(file);
            let read = |unit: usize| {
                self.read_unit(&mut *file.try_borrow_mut().ok()?, &units, unit)
                    .ok()
            };
            let opened = match self {
                Self::Samples(samples) => part.open(&units, progress, &read, &|unit| {
                    samples.counted(unit).map(Option::<&Shift>::cloned)
                }),
                Self::Transport(ts) => part.open(&units, progress, &read, &|unit| {
                    ts.counted(unit).map(Option::<&Shift>::cloned)
                }),
                _ => part
                    .indices
                    .first()
                    .and_then(|first| is_idr(&read(*first)?).then_some(())),
            };
            if opened.is_none() {
                return Ok(None);
            }
        }
        let own = match self {
            Self::Samples(samples) => TrimmedPassthrough::Samples(samples.keep(part)),
            Self::Transport(ts) => TrimmedPassthrough::Transport(ts.keep(part)),
            Self::TransportMpeg2(ts) => TrimmedPassthrough::Mpeg2Transport(ts.keep(part)),
            Self::Stream { es, .. } => TrimmedPassthrough::Stream {
                es: es.clone(),
                units: part.units,
            },
            Self::Mpeg2 { es, .. } => TrimmedPassthrough::Mpeg2Stream {
                es: es.clone(),
                units: part.units,
            },
        };
        let before = match trim.start {
            0 => self.encoded_start(),
            _ => led,
        };
        Ok(Some(TrimmedClip { before, own, after }))
    }

    /// When the picture is shown that a clip trimmed to start on the frame `frame` (of `rate`) starts with, on the clock of
    /// `units` ([`Self::units`]), whose file starts at `start`.
    fn shown_on(units: &[AccessUnit], start: i64, frame: u32, rate: (u32, u32)) -> Option<i64> {
        if frame == 0 {
            return Some(start);
        }
        let on = |unit: &AccessUnit| frame_of(unit.pts.checked_sub(start)?, rate);
        let frame = i64::from(frame);
        let key = units
            .iter()
            .find(|unit| unit.keyframe && on(unit) == Some(frame));
        let first = || units.iter().filter(|unit| on(unit) >= Some(frame));
        key.map(|unit| unit.pts)
            .or_else(|| first().map(|unit| unit.pts).min())
    }

    /// M6.990: how long after the first picture of the part that starts on the frame `from` (of `rate`) the first one of
    /// each clip is shown that starts on one of the frames `starts` within it (90 kHz).
    ///
    /// # Errors
    ///
    /// When the stream's index cannot be read.
    pub fn times_within(
        &self,
        from: u32,
        starts: &[u32],
        rate: (u32, u32),
    ) -> Result<Vec<Option<i64>>, DvdError> {
        let units = self.units()?;
        let times = |start: i64| {
            let first = Self::shown_on(&units, start, from, rate);
            let time =
                |frame: &u32| Self::shown_on(&units, start, *frame, rate)?.checked_sub(first?);
            starts.iter().map(time).collect()
        };
        Ok(self
            .start(&units)
            .map_or_else(|| vec![None; starts.len()], times))
    }

    /// M6.789: what is encoded for the `count` pictures from the time `first` of `units` on, whose file starts at `start`.
    fn encoded_beside(
        &self,
        units: &[AccessUnit],
        start: i64,
        (first, count): (i64, u32),
    ) -> Option<Encoded> {
        let ticks = |time: i64| time.checked_mul(TICKS_PER_SECOND / 90_000);
        let middle = match self {
            Self::Samples(samples) => samples.middle(),
            _ => {
                // Half the time to the picture shown next.
                let next = units.iter().map(|unit| unit.pts).filter(|pts| *pts > first);
                (ticks(next.min()?.checked_sub(first)?)? / 2).checked_sub(A_MOMENT)?
            }
        };
        let from = ticks(first.checked_sub(start)?)?.checked_add(middle)?;
        (count > 0).then_some(Encoded {
            from: Tick(from.max(0)),
            frames: count,
        })
    }
}

/// Where a clip of a file can be cut when its video goes on a Blu-ray as it is.
pub struct CutPoints {
    units: Vec<AccessUnit>,
    /// When the file starts, on their clock.
    origin: i64,
    /// The disc's standard rate.
    rate: (u32, u32),
    /// The frame each picture known to be a key picture is on, with its unit.
    keys: Vec<(i64, usize)>,
    /// Reads a unit; `None` when a clip can start on every key picture.
    read: Option<Box<dyn Fn(usize) -> Option<Vec<u8>> + Send>>,
}

impl std::fmt::Debug for CutPoints {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CutPoints")
            .field("keys", &self.keys)
            .finish_non_exhaustive()
    }
}

/// How far from the frame asked for key pictures are looked for that the file's index does not tell of, in seconds: a
/// Blu-ray's GOPs are up to two seconds long.
const LOOKED_AROUND: i64 = 2;
/// The most key pictures near an in point that are tried.
const MOST_TRIED: usize = 64;

impl CutPoints {
    fn new(units: Vec<AccessUnit>, origin: i64, rate: (u32, u32)) -> Self {
        Self {
            keys: key_frames(&units, origin, rate),
            units,
            origin,
            rate,
            read: None,
        }
    }

    /// The point nearest to the frame `asked` (of the disc's standard rate) at which a clip can be cut, of those on frames
    /// that are `allowed`. An in point (`start`) is on a key picture that a clip can start on; an out point in front of one,
    /// where the first picture is that cannot be decoded without it (M6.789: in front of an open GOP, the first of its
    /// leading pictures).
    #[must_use]
    pub fn nearest(&self, asked: i64, start: bool, allowed: &dyn Fn(i64) -> bool) -> Option<i64> {
        self.nearest_beside(asked, start, None, allowed)
    }

    /// [`Self::nearest`] for a clip beside another of the same file, without a gap between them, whose point at the cut is on
    /// the frame `beside` (its out point when this is an in point, and the other way round). M6.990: that frame is a point
    /// too, wherever it is: the two are one part of the file then, and nothing is missing between them. It takes the place
    /// of the group's whose pictures it is among: next to each of those points the two clips lost the pictures an open
    /// group shows before its I picture, for neither could have them alone.
    #[must_use]
    pub fn nearest_beside(
        &self,
        asked: i64,
        start: bool,
        beside: Option<i64>,
        allowed: &dyn Fn(i64) -> bool,
    ) -> Option<i64> {
        let mut near = self.around(asked);
        near.extend(&self.keys);
        for (frame, unit) in &mut near {
            let end = self.first_of((*frame, *unit));
            match beside {
                Some(beside) if (end..=*frame).contains(&beside) => *frame = beside,
                _ if !start => *frame = end,
                _ => {}
            }
        }
        // (It needs no picture of its own to be on.)
        let beside = beside.filter(|beside| allowed(*beside));
        let nearer = |found: Option<i64>| {
            found
                .into_iter()
                .chain(beside)
                .min_by_key(|frame| (frame.abs_diff(asked), *frame))
        };
        near.retain(|(frame, _)| allowed(*frame));
        near.sort_unstable_by_key(|(frame, unit)| (frame.abs_diff(asked), *frame, *unit));
        near.dedup_by_key(|(frame, _)| *frame);
        let own = near
            .into_iter()
            .take(if start { MOST_TRIED } else { 1 })
            .find(|(frame, unit)| {
                !start || *frame == 0 || Some(*frame) == beside || self.starts(*unit)
            });
        nearer(own.map(|(frame, _)| frame))
    }

    /// M6.992: the first frame each group of pictures shows, of those that are known without a look into the file: all of an
    /// MPEG-2 file's.
    #[must_use]
    pub fn groups(&self) -> Vec<i64> {
        self.keys.iter().map(|key| self.first_of(*key)).collect()
    }

    /// The first frame that the group of the key picture in `unit`, on the frame `own`, shows.
    fn first_of(&self, (own, unit): (i64, usize)) -> i64 {
        end_before(&self.units, unit)
            .and_then(|(first, _)| frame_of(first.checked_sub(self.origin)?, self.rate))
            .unwrap_or(own)
    }

    /// M6.992: the frame a player starts at when it jumps to the frame `frame`: the I picture of the group of pictures it is
    /// in. (An open group's starts with the pictures shown before its I picture, so that can be a little after `frame`.)
    #[must_use]
    pub fn plays_from(&self, frame: i64) -> Option<i64> {
        self.around(frame)
            .iter()
            .chain(&self.keys)
            .filter(|key| self.first_of(**key) <= frame)
            .map(|(own, _)| *own)
            .max()
    }

    /// The pictures near the frame `asked` that open GOPs, but are not known as key pictures: the frame each is on, with
    /// its unit.
    fn around(&self, asked: i64) -> Vec<(i64, usize)> {
        let Some(read) = &self.read else {
            return Vec::new();
        };
        let reach = LOOKED_AROUND * i64::from(self.rate.0.div_ceil(self.rate.1.max(1)));
        crate::demux::without_keys(&self.units)
            .into_iter()
            .flatten()
            .filter_map(|unit| {
                let frame = frame_of(
                    self.units.get(unit)?.pts.checked_sub(self.origin)?,
                    self.rate,
                )?;
                let opens = frame.abs_diff(asked) <= reach.unsigned_abs()
                    && disccraft_transcode::h264_sps::opens_a_gop(&read(unit)?);
                opens.then_some((frame, unit))
            })
            .collect()
    }

    /// Whether a clip can start on the key picture in unit `unit`.
    fn starts(&self, unit: usize) -> bool {
        let Some(read) = &self.read else {
            return true;
        };
        let shown: Vec<i64> = self.units.iter().map(|unit| unit.pts).collect();
        h264_in_point::in_point(unit, &shown, read).is_some()
    }
}

/// Where the clips of `path` can be cut on `project`'s disc without encoding them: `None` when the file's video
/// does not go on the disc as it is (not an HD Blu-ray, or H.264 the disc cannot carry). A Matroska or MP4
/// file's pictures are indexed in `index_dir` (a small file); a transport stream is read where it is.
///
/// # Errors
///
/// As [`crate::demux_h264_for_bd`].
pub fn bd_cut_points(
    project: &disccraft_project::Project,
    path: &Path,
    index_dir: &Path,
) -> Result<Option<CutPoints>, DvdError> {
    // In the format of the file's titles (its asset's own, M6.325).
    let Some(format) = crate::BdVideoFormat::of_path(project, path) else {
        return Ok(None);
    };
    let rate = if project.settings.standard == disccraft_project::VideoStandard::Ntsc {
        (30_000, 1001)
    } else {
        (25, 1)
    };
    // HD MPEG-2 that goes on the disc as it is (M6.385) is cut at its GOPs: every I picture starts one.
    if !crate::h264_fits_bd(path, format) {
        if !crate::mpeg2_fits_bd(path, format) {
            return Ok(None);
        }
        let Some(passthrough) = crate::demux_mpeg2_for_bd(path, index_dir, format)? else {
            return Ok(None);
        };
        let units = passthrough.units()?;
        let start = passthrough.start(&units).unwrap_or_default();
        return Ok(Some(CutPoints::new(units, start, rate)));
    }
    // A transport stream's pictures are found by its index, without writing its video out first.
    if let Some((units, read)) = crate::demux::ts_h264_units(path) {
        let start = origin(&units).unwrap_or_default();
        return Ok(Some(CutPoints {
            read: Some(read),
            ..CutPoints::new(units, start, rate)
        }));
    }
    let Some(passthrough) = crate::demux_h264_for_bd(path, index_dir, format, &mut |_| {})? else {
        return Ok(None);
    };
    let units = passthrough.units()?;
    let path = passthrough.file();
    let file = std::fs::File::open(path).map_err(|error| crate::io_error(path, error))?;
    let file = RefCell::new(file);
    let start = passthrough.start(&units).unwrap_or_default();
    let cut = CutPoints::new(units.clone(), start, rate);
    Ok(Some(CutPoints {
        read: Some(Box::new(move |unit| {
            passthrough
                .read_unit(&mut *file.try_borrow_mut().ok()?, &units, unit)
                .ok()
        })),
        ..cut
    }))
}

#[cfg(test)]
mod tests {
    use super::{CutPoints, Kept, end_before, is_idr, key_frames};
    use disccraft_project::ClipTrim;
    use disccraft_transcode::hd::AccessUnit;

    const NTSC: (u32, u32) = (30_000, 1001);

    /// Three GOPs of six pictures at 29.97 (I B B P B B in display order; the stream holds I P B B ... with the
    /// B pictures of an open GOP leading its I picture), `open` GOPs after the first when asked.
    fn stream(open: bool) -> Vec<AccessUnit> {
        let mut units = Vec::new();
        let mut push = |frame: i64, keyframe: bool| {
            let at = units.len() as i64;
            units.push(AccessUnit {
                offset: at as u64 * 100,
                len: 100,
                pts: 3003 + frame * 3003,
                dts: at * 3003,
                keyframe,
            });
        };
        for gop in 0..3_i64 {
            let base = gop * 6;
            if open && gop > 0 {
                // I at base + 2, its leading B pictures at base and base + 1, then P at base + 5 with two B.
                push(base + 2, true);
                push(base, false);
                push(base + 1, false);
                push(base + 5, false);
                push(base + 3, false);
                push(base + 4, false);
            } else {
                push(base, true);
                push(base + 3, false);
                push(base + 1, false);
                push(base + 2, false);
                push(base + 5, false);
                push(base + 4, false);
            }
        }
        units
    }

    /// The numbers of the units that play, and the units.
    fn cut(
        units: &[AccessUnit],
        origin: i64,
        trim: ClipTrim,
        rate: (u32, u32),
    ) -> Option<(Vec<usize>, Vec<AccessUnit>)> {
        super::trimmed_units(units, origin, trim, rate).map(|kept| (kept.indices, kept.units))
    }

    fn frames(units: &[AccessUnit]) -> Vec<i64> {
        let mut shown: Vec<i64> = units.iter().map(|unit| unit.pts / 3003 - 1).collect();
        shown.sort_unstable();
        shown
    }

    #[test]
    fn a_closed_gop_stream_is_cut_at_its_key_pictures() {
        let units = stream(false);
        assert_eq!(key_frames(&units, 3003, NTSC), [(0, 0), (6, 6), (12, 12)]);
        // The whole clip.
        let (indices, kept) = cut(&units, 3003, ClipTrim::default(), NTSC).unwrap();
        assert_eq!(indices, (0..18).collect::<Vec<_>>());
        assert_eq!(kept, units);
        // The middle GOP: its six pictures, timed as the stream's first six were.
        let trim = ClipTrim {
            start: 6,
            end: Some(12),
        };
        let (indices, kept) = cut(&units, 3003, trim, NTSC).unwrap();
        assert_eq!(indices, (6..12).collect::<Vec<_>>());
        assert_eq!(frames(&kept), (0..6).collect::<Vec<_>>());
        assert_eq!(kept[0].offset, 600);
        assert_eq!(
            kept[0].pts - kept[0].dts,
            units[6].pts - units[6].dts,
            "the delay between decoding and showing stays"
        );
        // An out point at or past the end plays to the end; one inside a GOP cannot be cut.
        let to_end = ClipTrim {
            start: 12,
            end: Some(18),
        };
        assert_eq!(cut(&units, 3003, to_end, NTSC).unwrap().0.len(), 6);
        for (start, end) in [(5, None), (6, Some(11)), (6, Some(6)), (12, Some(6))] {
            assert!(
                cut(&units, 3003, ClipTrim { start, end }, NTSC).is_none(),
                "{start} {end:?}"
            );
        }
    }

    #[test]
    fn an_open_gops_leading_pictures_go_with_the_cut() {
        let units = stream(true);
        assert_eq!(key_frames(&units, 3003, NTSC), [(0, 0), (8, 6), (14, 12)]);
        // From the second key picture: its two leading B pictures (frames 6 and 7) are not shown.
        let trim = ClipTrim {
            start: 8,
            end: None,
        };
        let (indices, kept) = cut(&units, 3003, trim, NTSC).unwrap();
        assert_eq!(indices, [6, 9, 10, 11, 12, 13, 14, 15, 16, 17]);
        assert_eq!(frames(&kept), (0..10).collect::<Vec<_>>());
        // Up to the second key picture: the frames before its leading pictures.
        let trim = ClipTrim {
            start: 0,
            end: Some(8),
        };
        let (indices, kept) = cut(&units, 3003, trim, NTSC).unwrap();
        assert_eq!(indices, (0..6).collect::<Vec<_>>());
        assert_eq!(frames(&kept), (0..6).collect::<Vec<_>>());
    }

    /// M6.789: a clip ends where the pictures shown before an open group's I picture begin: that is after the last one it can
    /// show. One that ends on the I picture (as older projects do) tells what it misses.
    #[test]
    fn a_clip_ends_in_front_of_an_open_gops_leading_pictures() {
        let units = stream(true);
        let time = |frame: i64| 3003 + frame * 3003;
        assert_eq!(end_before(&units, 6), Some((time(6), 2)));
        assert_eq!(end_before(&units, 12), Some((time(12), 2)));
        assert_eq!(end_before(&units, 0), Some((time(0), 0)));
        let kept = |end| {
            let trim = ClipTrim {
                start: 0,
                end: Some(end),
            };
            super::trimmed_units(&units, 3003, trim, NTSC)
        };
        let six = |missed| {
            Some(Kept {
                indices: (0..6).collect(),
                units: units[..6].to_vec(),
                led: None,
                missed,
            })
        };
        assert_eq!(kept(6), six(None));
        assert_eq!(kept(8), six(Some((time(6), 2))));
        assert_eq!(kept(7), None);
        let cuts = CutPoints::new(units.clone(), 3003, NTSC);
        for (asked, end) in [(0, 0), (4, 6), (7, 6), (8, 6), (11, 12), (17, 12)] {
            assert_eq!(cuts.nearest(asked, false, &|_| true), Some(end), "{asked}");
        }
        assert_eq!(cuts.nearest(7, true, &|_| true), Some(8));
        // A closed group's is on its I picture.
        let closed = stream(false);
        assert_eq!(end_before(&closed, 6), Some((time(6), 0)));
        // Pictures decoded before the I picture and shown among those it leads: it ends on the I picture.
        let mut mixed = units.clone();
        mixed[3].pts = time(7);
        assert_eq!(end_before(&mixed, 6), Some((time(8), 0)));
        assert_eq!(end_before(&units, 18), None);
    }

    /// M6.990: a clip beside another of the same file is cut where that one is, so nothing is missing between them.
    #[test]
    fn a_clip_goes_on_where_the_one_beside_it_is_cut() {
        let units = stream(true);
        let time = |frame: i64| 3003 + frame * 3003;
        let cuts = CutPoints::new(units.clone(), 3003, NTSC);
        let cut = |asked, start, beside| cuts.nearest_beside(asked, start, beside, &|_| true);
        // After one that ends in front of the pictures the second group's I picture (8) leads, and before one that starts on
        // that; asked for anywhere near.
        for asked in 5..=10 {
            assert_eq!(cut(asked, true, Some(6)), Some(6), "{asked}");
            assert_eq!(cut(asked, false, Some(8)), Some(8), "{asked}");
        }
        // The other groups' points are what they were, and a cut between them is a point too.
        assert_eq!(cut(13, true, Some(6)), Some(14));
        assert_eq!(cut(13, false, Some(8)), Some(12));
        assert_eq!(cut(10, true, Some(10)), Some(10));
        // M6.992: a player that jumps to a frame starts at the I picture of its group.
        let played: Vec<_> = (0..=9).map(|frame| cuts.plays_from(frame)).collect();
        assert_eq!(played, [0, 0, 0, 0, 0, 0, 8, 8, 8, 8].map(Some));
        // Once the clip before it has gone, the pictures up to its I picture are encoded.
        let trim = ClipTrim {
            start: 6,
            end: None,
        };
        let kept = super::trimmed_units(&units, 3003, trim, NTSC).unwrap();
        assert_eq!(kept.indices, [6, 9, 10, 11, 12, 13, 14, 15, 16, 17]);
        assert_eq!(kept.led, Some((time(6), 2)));
        assert_eq!(frames(&kept.units), (0..10).collect::<Vec<_>>());
    }

    /// M6.788: a file that shows four pictures before the first of its units (they are encoded).
    #[test]
    fn a_stream_that_starts_after_its_file_is_cut_by_the_files_time() {
        let units = stream(false);
        let start = 3003 - 4 * 3003;
        assert_eq!(key_frames(&units, start, NTSC), [(4, 0), (10, 6), (16, 12)]);
        // From the start: its own pictures, timed from 0.
        let shown = |start_at, end| {
            let trim = ClipTrim {
                start: start_at,
                end,
            };
            cut(&units, start, trim, NTSC)
                .map(|(indices, units)| (indices, units.iter().map(|unit| unit.pts).min().unwrap()))
        };
        assert_eq!(shown(0, Some(10)), Some(((0..6).collect(), start)));
        assert_eq!(shown(4, Some(16)), Some(((0..12).collect(), start)));
        assert_eq!(shown(10, None), Some(((6..18).collect(), start)));
        // None of them in it.
        assert_eq!(shown(0, Some(4)), None);
        assert_eq!(shown(2, None), None);
    }

    #[test]
    fn an_idr_picture_is_told_by_its_first_slice() {
        // Access unit delimiter, SPS, PPS, then the slice.
        let head = [0, 0, 0, 1, 0x09, 0xF0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 2];
        let unit = |slice: u8| [head.as_slice(), &[0, 0, 1, slice, 0x88]].concat();
        assert!(is_idr(&unit(0x65)));
        assert!(!is_idr(&unit(0x41)));
        // A non-IDR slice first, whatever follows.
        assert!(!is_idr(&[unit(0x41).as_slice(), &[0, 0, 1, 0x65]].concat()));
        assert!(!is_idr(&head));
        assert!(!is_idr(&[]));
    }
}
