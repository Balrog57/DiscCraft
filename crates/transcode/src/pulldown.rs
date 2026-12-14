//! The real display times of MPEG-2 video whose frames are not evenly spaced: soft pulldown (film coded at 23.976
//! progressive frames, each shown for two or three fields by `repeat_first_field`, as nearly every film or anime NTSC
//! DVD is) and streams that mix it with true 29.97 video.
//!
//! FilmCraft's MPEG source spaces the presented frames evenly at the coded rate (29.97), so 90 s of soft-pulldown
//! film reads as 71.5 s and frame `k` as shown at `k / 29.97`. [`Timeline`] holds each presented frame's real start
//! instead, from the program stream's presentation timestamps or, for an elementary stream (which has none), from the
//! pictures' `repeat_first_field` flags.

use std::io::Read;
use std::path::Path;

use filmcraft_time::{FrameRate, Tick};

use crate::TICKS_PER_SECOND;

/// Ticks per 90 kHz clock tick (MPEG presentation timestamps).
const TICKS_PER_90K: i64 = TICKS_PER_SECOND / 90_000;

/// When each presented frame starts (in display order, from 0) and how long the video lasts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Timeline {
    starts: Vec<Tick>,
    duration: Tick,
}

impl Timeline {
    /// The length of the video.
    pub(crate) fn duration(&self) -> Tick {
        self.duration
    }

    /// The presented frame showing at `time` (the first before 0, the last after the end).
    pub(crate) fn frame_at(&self, time: Tick) -> usize {
        self.starts
            .partition_point(|start| *start <= time)
            .saturating_sub(1)
    }

    /// The presented frame showing at `time` ([`Self::frame_at`]), when it starts and when the next one does (the last one:
    /// when the video ends). Of frames that start at the same time the last one is shown.
    pub(crate) fn shown_at(&self, time: Tick) -> Option<(usize, Tick, Tick)> {
        let frame = self.frame_at(time);
        let next = self.starts.get(frame.saturating_add(1));
        Some((
            frame,
            *self.starts.get(frame)?,
            *next.unwrap_or(&self.duration),
        ))
    }

    /// The timeline from the presented frames' durations in fields; `None` when there are no frames.
    pub(crate) fn from_fields(fields: &[u32], rate: FrameRate) -> Option<Self> {
        let mut starts = Vec::with_capacity(fields.len());
        let mut total = 0i64;
        for &count in fields {
            starts.push(field_tick(rate, total));
            total = total.checked_add(i64::from(count))?;
        }
        (!starts.is_empty()).then(|| Self {
            starts,
            duration: field_tick(rate, total),
        })
    }

    /// The timeline from the presented frames' timestamps (90 kHz, display order); `None` when one is missing, they
    /// go backwards, or there are fewer than two. The last frame lasts as long as the one before it.
    #[cfg(test)]
    pub(crate) fn from_pts(pts: &[Option<i64>]) -> Option<Self> {
        let first = (*pts.first()?)?;
        Self::from_pts_since(pts, first)
    }

    /// [`Timeline::from_pts`] counted from `origin` (90 kHz) instead of the first frame's time: the video's earliest
    /// time, before the first frame shown when leading pictures were left out (M6.769, [`crate::leading`]).
    pub(crate) fn from_pts_since(pts: &[Option<i64>], origin: i64) -> Option<Self> {
        let pts: Vec<i64> = pts.iter().copied().collect::<Option<_>>()?;
        let (&first, &last) = (pts.first()?, pts.last()?);
        if pts.len() < 2
            || first < origin
            || pts.array_windows().any(|[earlier, later]| later <= earlier)
        {
            return None;
        }
        let before_last = *pts.get(pts.len() - 2)?;
        let to_tick = |value: i64| Tick((value - origin).saturating_mul(TICKS_PER_90K));
        Some(Self {
            starts: pts.iter().map(|&value| to_tick(value)).collect(),
            duration: to_tick(last + (last - before_last)),
        })
    }

    /// M6.1019: [`Timeline::from_pts_since`] of clips joined by copying. Two frames may have the same time (one clip may
    /// start with the last picture of the one before it): the second one is shown. A frame counts as shown a millisecond
    /// early, as the times of frames of film's rate are rounded ones.
    pub(crate) fn of_joined(pts: &[Option<i64>], origin: i64) -> Option<Self> {
        let pts: Vec<i64> = pts.iter().copied().collect::<Option<_>>()?;
        let (&first, &last) = (pts.first()?, pts.last()?);
        if first < origin || !pts.is_sorted() {
            return None;
        }
        // The last frame lasts as long as the last one of another time before it.
        let before_last = *pts.iter().rev().find(|time| **time != last)?;
        let to_tick = |value: i64| value.saturating_sub(origin).saturating_mul(TICKS_PER_90K);
        Some(Self {
            starts: pts
                .iter()
                .map(|&value| Tick(to_tick(value).saturating_sub(EARLY)))
                .collect(),
            duration: Tick(to_tick(
                last.saturating_add(last.saturating_sub(before_last)),
            )),
        })
    }

    /// M6.814: this timeline on a disc of film's own rate ([`film_times`]); `None` for one without film.
    pub(crate) fn as_film(&self) -> Option<Self> {
        Some(Self {
            starts: film_times(&self.starts)?,
            duration: self.duration,
        })
    }

    /// Whether the frames are spaced unevenly enough at `rate` to matter: a frame starts more than half a frame from
    /// where an even spacing puts it, or the length differs by more than one frame. Evenly spaced video is left to
    /// FilmCraft as it is.
    pub(crate) fn is_uneven(&self, rate: FrameRate) -> bool {
        let frame = rate.tick_of(1).0.max(1);
        let off = |a: Tick, b: Tick| (a.0 - b.0).abs();
        let count = i64::try_from(self.starts.len()).unwrap_or(i64::MAX);
        off(self.duration, rate.tick_of(count)) > frame
            || self
                .starts
                .iter()
                .enumerate()
                .any(|(index, &start)| off(start, rate.tick_of(index as i64)) * 2 > frame)
    }
}

/// Whether a disc of `rate` (numerator, denominator) pictures a second shows film a picture at a time.
pub(crate) fn is_film_rate(rate: (u32, u32)) -> bool {
    matches!(rate, (24_000, 1001) | (24, 1))
}

/// A field of NTSC video in ticks.
const FIELD: i64 = TICKS_PER_SECOND / 60_000 * 1001;
/// The fewest pictures shown for two and three fields in turn that are taken for film.
const FEWEST_FILM: usize = 8;
/// How much earlier than its time a film picture counts as shown: a millisecond, for times that are rounded.
const EARLY: i64 = TICKS_PER_SECOND / 1000;

/// M6.814: when pictures shown at `starts` start on a disc of film's own rate (23.976 or 24 pictures a second). Film on
/// NTSC video (3:2 pulldown) shows its pictures for two and three fields in turn: each second one starts half a field
/// later than evenly spaced ones would. A disc's pictures at that spacing took up to every second one twice and left the
/// next one out. Here those pictures start as they do in the film, up to half a field sooner; the others where they were.
/// `None` without any such.
pub(crate) fn film_times(starts: &[Tick]) -> Option<Vec<Tick>> {
    let fields = |index: usize| -> Option<i64> {
        let next = starts.get(index.checked_add(1)?)?;
        let long = next.0.checked_sub(starts.get(index)?.0)?;
        let fields = long.checked_add(FIELD / 2)?.div_euclid(FIELD);
        let off = long.checked_sub(fields.checked_mul(FIELD)?)?;
        (matches!(fields, 2 | 3) && off.abs() <= FIELD / 8).then_some(fields)
    };
    let mut times = starts.to_vec();
    let mut found = false;
    let mut first = 0;
    while first < starts.len() {
        let mut last = first;
        let mut long = fields(first);
        while let Some(now) = long {
            last += 1;
            long = fields(last).filter(|next| now + next == 5);
        }
        if last - first >= FEWEST_FILM
            && let Some(lead) = fields(first)
        {
            found = true;
            let mut short = lead == 2;
            for time in times.get_mut(first..=last).unwrap_or_default() {
                let sooner = if short { FIELD / 2 } else { 0 };
                *time = Tick(time.0.saturating_sub(sooner + EARLY));
                short = !short;
            }
        }
        first = last + 1;
    }
    found.then_some(times)
}

/// M6.814: `presented`, when the frames of an MPEG-2 program or transport stream of NTSC video (`rate`) are shown (90 kHz,
/// display order), with those of film between the times the stream says (`stamped`, in order) spaced as film. A stream
/// need not say more than one time in 0.7 s (ITU-T H.222.0, 2.7.4), and one of film can say those of its I pictures only;
/// the media reader counts a frame for each of the others, whatever its
/// fields: twelve pictures of film took 24 fields, and the last of them was shown for eight. `None` when there are none.
pub(crate) fn film_between_times(
    presented: &[Option<i64>],
    stamped: &[i64],
    rate: FrameRate,
) -> Option<Vec<Option<i64>>> {
    /// A field in 90 kHz.
    const FIELD_90K: f64 = 1501.5;
    if !matches!((rate.num, rate.den), (24_000 | 30_000, 1001)) {
        return None;
    }
    let mut times = presented.iter().copied().collect::<Option<Vec<i64>>>()?;
    let said: Vec<usize> = times
        .iter()
        .enumerate()
        .filter(|(_, time)| stamped.binary_search(time).is_ok())
        .map(|(at, _)| at)
        .collect();
    // How many fields the pictures of a stretch take, and how many pictures it has.
    let mut pace: Option<(usize, usize)> = None;
    let mut changed = false;
    // Whether the picture before this one is shown for three fields.
    let mut long = false;
    let ends = said.iter().copied().skip(1).map(Some).chain([None]);
    for (from, to) in said.iter().copied().zip(ends) {
        let start = *times.get(from)?;
        let pictures = to.unwrap_or(times.len()).checked_sub(from)?;
        if let Some(to) = to {
            let fields = (times.get(to)?.checked_sub(start)? as f64 / FIELD_90K).round();
            if pictures == 1 {
                let is_film = fields == 3.0 || (long && fields == 2.0);
                pace = is_film.then_some((5, 2));
                long = fields == 3.0;
                continue;
            }
            let is_film =
                fields * 10.0 >= pictures as f64 * 22.0 && fields <= pictures as f64 * 3.0;
            pace = is_film.then_some((fields as usize, pictures));
        } else if pace.is_some() {
            // Nothing says when the last ones end: as film does.
            pace = Some((5, 2));
        }
        let Some((fields, of)) = pace else {
            long = false;
            continue;
        };
        // The nearest field; of two as near, the one that has two and three fields in turn.
        let begin = |picture: usize| {
            let twice = picture.saturating_mul(fields).saturating_mul(2);
            let up = if long { of.saturating_sub(1) } else { of };
            twice.saturating_add(up) / of.saturating_mul(2).max(1)
        };
        for picture in 1..pictures {
            let time = start.checked_add((begin(picture) as f64 * FIELD_90K).round() as i64)?;
            if let Some(slot) = times.get_mut(from + picture) {
                changed |= (*slot - time).abs() > 2;
                *slot = time;
            }
        }
        long = begin(pictures).saturating_sub(begin(pictures - 1)) == 3;
    }
    changed.then(|| times.into_iter().map(Some).collect())
}

/// The start of field `field` at frame rate `rate` (two fields a frame).
fn field_tick(rate: FrameRate, field: i64) -> Tick {
    // tick_of is exact on frame boundaries; a field in between is half a frame on.
    let whole = rate.tick_of(field / 2);
    if field % 2 == 0 {
        whole
    } else {
        Tick(whole.0 + (rate.tick_of(field / 2 + 1).0 - whole.0) / 2)
    }
}

/// One picture of an elementary stream, in stream (decode) order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Picture {
    /// A GOP header came before it (since the previous picture).
    pub(crate) gop: bool,
    /// That GOP header's closed_gop flag.
    pub(crate) closed: bool,
    pub(crate) temporal_reference: u16,
    pub(crate) intra: bool,
    /// Fields it is shown for: 2, or 3 with repeat_first_field.
    pub(crate) fields: u32,
}

/// The presented frames' durations in fields, in display order, as FilmCraft presents an elementary stream: from
/// the first I picture, each picture keyed by the start of its GOP (its index there) plus its temporal_reference,
/// those keyed before the first I picture left out (leading pictures whose references are missing).
pub(crate) fn presented_fields(pictures: &[Picture]) -> Vec<u32> {
    let Some(first) = pictures.iter().position(|picture| picture.intra) else {
        return Vec::new();
    };
    let mut base = 0i64;
    let keyed: Vec<(i64, usize, u32)> = pictures
        .get(first..)
        .unwrap_or_default()
        .iter()
        .enumerate()
        .map(|(index, picture)| {
            let index = index as i64;
            if picture.gop || index == 0 {
                base = index;
            }
            (
                base + i64::from(picture.temporal_reference),
                index as usize,
                picture.fields,
            )
        })
        .collect();
    let Some(&(first_key, _, _)) = keyed.first() else {
        return Vec::new();
    };
    let mut shown: Vec<&(i64, usize, u32)> = keyed
        .iter()
        .filter(|(key, _, _)| *key >= first_key)
        .collect();
    shown.sort_by_key(|(key, index, _)| (*key, *index));
    shown.into_iter().map(|(_, _, fields)| *fields).collect()
}

/// The start of each GOP of an elementary stream: when its first picture is shown, from the stream's first shown
/// picture (every picture counted, as a DVD multiplexer times them), and whether it is closed. `rate` is the coded
/// frame rate.
pub(crate) fn gop_starts(pictures: &[Picture], rate: FrameRate) -> Vec<(Tick, bool)> {
    // Each picture's GOP (from 0) and display key: the decode index of its GOP's first picture plus its
    // temporal_reference.
    let mut closed = Vec::new();
    let mut base = 0i64;
    let mut keyed: Vec<(i64, usize, usize, u32)> = Vec::with_capacity(pictures.len());
    for (index, picture) in pictures.iter().enumerate() {
        if picture.gop || index == 0 {
            closed.push(picture.closed);
            base = index as i64;
        }
        let key = base + i64::from(picture.temporal_reference);
        keyed.push((key, index, closed.len().saturating_sub(1), picture.fields));
    }
    keyed.sort_by_key(|&(key, index, _, _)| (key, index));

    let mut starts: Vec<Option<Tick>> = vec![None; closed.len()];
    let mut fields = 0i64;
    for &(_, _, gop, count) in &keyed {
        let time = field_tick(rate, fields);
        if let Some(slot) = starts.get_mut(gop)
            && slot.is_none_or(|start| time < start)
        {
            *slot = Some(time);
        }
        fields += i64::from(count);
    }
    starts
        .into_iter()
        .zip(closed)
        .filter_map(|(start, closed)| start.map(|start| (start, closed)))
        .collect()
}

/// The frame rate of a sequence header's frame_rate_code.
pub(crate) fn frame_rate_of_code(code: u8) -> Option<FrameRate> {
    let (num, den) = match code {
        1 => (24000, 1001),
        2 => (24, 1),
        3 => (25, 1),
        4 => (30000, 1001),
        5 => (30, 1),
        6 => (50, 1),
        7 => (60000, 1001),
        8 => (60, 1),
        _ => return None,
    };
    Some(FrameRate { num, den })
}

/// The pictures of an elementary stream and its sequence header's frame_rate_code.
pub(crate) struct Scanned {
    pub(crate) pictures: Vec<Picture>,
    pub(crate) frame_rate_code: u8,
}

/// Reads the pictures of an MPEG-2 video elementary stream (it starts with a sequence header) without decoding it.
/// `None` when it is not one, codes field pictures, or is a progressive sequence (whose repeat flags repeat frames,
/// not fields): those are left to FilmCraft.
pub(crate) fn scan_elementary_stream(path: &Path) -> std::io::Result<Option<Vec<Picture>>> {
    Ok(scan(path)?.map(|scanned| scanned.pictures))
}

/// [`scan_elementary_stream`], with the frame rate code.
pub(crate) fn scan(path: &Path) -> std::io::Result<Option<Scanned>> {
    let mut file = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(path)?);
    let mut scanner = Scanner::default();
    let mut window: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 1 << 20];
    loop {
        let read = file.read(&mut chunk)?;
        window.extend_from_slice(chunk.get(..read).unwrap_or_default());
        let done = read == 0;
        // A start code is read once its first bytes after it are here (or the file has ended).
        let keep = if done { 0 } else { HEADER_BYTES + 3 };
        let usable = window.len().saturating_sub(keep);
        let consumed = scanner.scan(&window, usable);
        if scanner.unsupported {
            return Ok(None);
        }
        window.drain(..consumed.min(window.len()));
        if done {
            break;
        }
    }
    Ok(scanner.started.then_some(Scanned {
        pictures: scanner.pictures,
        frame_rate_code: scanner.frame_rate_code,
    }))
}

/// The bytes after a start code the scanner reads.
const HEADER_BYTES: usize = 4;

#[derive(Default)]
struct Scanner {
    started: bool,
    /// The closed_gop flag of a GOP header not yet followed by its first picture.
    gop: Option<bool>,
    unsupported: bool,
    frame_rate_code: u8,
    pictures: Vec<Picture>,
}

impl Scanner {
    /// Reads the start codes that begin before `usable` in `data`; returns how many bytes are done with.
    fn scan(&mut self, data: &[u8], usable: usize) -> usize {
        let mut position = 0;
        while position + 3 < usable {
            if data.get(position..position + 3) != Some(&[0, 0, 1]) {
                position += 1;
                continue;
            }
            let code = data.get(position + 3).copied().unwrap_or(0);
            let payload = data.get(position + 4..).unwrap_or_default();
            self.start_code(code, payload);
            position += 4;
        }
        position
    }

    fn start_code(&mut self, code: u8, payload: &[u8]) {
        let byte = |index: usize| payload.get(index).copied().unwrap_or(0);
        match code {
            0xB3 => {
                self.started = true;
                self.frame_rate_code = byte(3) & 0x0F;
            }
            // GOP header: time code (25 bits), then closed_gop.
            0xB8 => self.gop = Some(byte(3) & 0x40 != 0),
            0x00 if self.started => {
                let temporal_reference = (u16::from(byte(0)) << 2) | u16::from(byte(1) >> 6);
                let coding_type = (byte(1) >> 3) & 7;
                let gop = self.gop.take();
                self.pictures.push(Picture {
                    gop: gop.is_some(),
                    closed: gop.unwrap_or(false),
                    temporal_reference,
                    intra: coding_type == 1,
                    fields: 2,
                });
            }
            0xB5 => match byte(0) >> 4 {
                // Sequence extension: progressive_sequence.
                1 if byte(1) & 0x08 != 0 => self.unsupported = true,
                // Picture coding extension: picture_structure, repeat_first_field.
                8 => {
                    if byte(2) & 0x03 != 3 {
                        self.unsupported = true;
                    } else if byte(3) & 0x02 != 0
                        && let Some(picture) = self.pictures.last_mut()
                    {
                        picture.fields = 3;
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::{FIELD, Picture, Timeline, film_between_times, film_times, presented_fields};
    use filmcraft_time::{FrameRate, Tick};

    const NTSC: FrameRate = FrameRate {
        num: 30000,
        den: 1001,
    };

    fn picture(gop: bool, temporal_reference: u16, intra: bool, fields: u32) -> Picture {
        Picture {
            gop,
            closed: false,
            temporal_reference,
            intra,
            fields,
        }
    }

    #[test]
    fn soft_pulldown_lasts_five_fourths_longer() {
        // 2:3 pulldown: 24 film frames are 60 fields, one second at 29.97.
        let fields: Vec<u32> = (0..24)
            .map(|index| if index % 2 == 0 { 2 } else { 3 })
            .collect();
        let timeline = Timeline::from_fields(&fields, NTSC).unwrap();
        assert_eq!(timeline.duration(), NTSC.tick_of(30));
        assert!(timeline.is_uneven(NTSC));
        // Frame 4 starts after 2 + 3 + 2 + 3 = 10 fields, five frame periods.
        assert_eq!(timeline.frame_at(NTSC.tick_of(5)), 4);
        assert_eq!(timeline.frame_at(Tick(NTSC.tick_of(5).0 - 1)), 3);
        assert_eq!(timeline.frame_at(Tick(-1)), 0);
        assert_eq!(timeline.frame_at(NTSC.tick_of(1000)), 23);
    }

    #[test]
    fn evenly_spaced_frames_are_left_alone() {
        let timeline = Timeline::from_fields(&[2; 30], NTSC).unwrap();
        assert_eq!(timeline.duration(), NTSC.tick_of(30));
        assert!(!timeline.is_uneven(NTSC));
    }

    /// M6.1019: clips of three pictures of 25 a second: the second one starts on the last picture of the first, the third
    /// one 0.6 of a picture after the end of the second.
    #[test]
    fn clips_joined_by_copying_are_shown_at_their_times() {
        let pts = [0, 3600, 7200, 7200, 10_800, 14_400, 20_160, 23_760, 27_360].map(Some);
        assert_eq!(Timeline::from_pts(&pts), None);
        let timeline = Timeline::of_joined(&pts, 0).unwrap();
        assert_eq!(timeline.duration(), Tick(30_960 * super::TICKS_PER_90K));
        let shown = |time: i64| timeline.frame_at(Tick(time * super::TICKS_PER_90K));
        let times = [
            0, 3600, 7200, 10_800, 14_400, 18_000, 20_000, 20_160, 27_360,
        ];
        assert_eq!(times.map(shown), [0, 1, 3, 4, 5, 5, 5, 6, 8]);
        // A time rounded up to 90 kHz is its picture's all the same.
        assert_eq!(shown(3599), 1);
        assert_eq!(Timeline::of_joined(&pts, 1), None);
        assert_eq!(Timeline::of_joined(&[Some(3600), Some(0)], 0), None);
        assert_eq!(Timeline::of_joined(&[Some(0), Some(0)], 0), None);
    }

    #[test]
    fn timestamps_give_the_timeline() {
        // 23.976 frames: 3753.75 ticks of 90 kHz apart, as 3754 / 3753.
        let pts: Vec<Option<i64>> = (0..48)
            .map(|index| Some(1000 + index * 90_090 / 24))
            .collect();
        let timeline = Timeline::from_pts(&pts).unwrap();
        assert!(timeline.is_uneven(NTSC));
        let seconds = timeline.duration().0 as f64 / crate::TICKS_PER_SECOND as f64;
        assert!((seconds - 2.002).abs() < 0.001, "{seconds}");
        assert_eq!(Timeline::from_pts(&[Some(0), None, Some(6000)]), None);
        assert_eq!(Timeline::from_pts(&[Some(0), Some(0)]), None);
    }

    /// M6.769: counted from two frames before the first one shown, that one is shown from the start on and the next
    /// ones that much later.
    #[test]
    fn a_timeline_starts_before_its_first_frame() {
        let pts = [Some(9006), Some(12_009), Some(15_012)];
        let timeline = Timeline::from_pts_since(&pts, 3000).unwrap();
        let at = |pts: i64| Tick(pts * super::TICKS_PER_90K);
        assert_eq!(timeline.frame_at(Tick(0)), 0);
        assert_eq!(timeline.frame_at(at(9008)), 0);
        assert_eq!(timeline.frame_at(at(9009)), 1);
        assert_eq!(timeline.duration(), at(15_015));
        assert_eq!(Timeline::from_pts_since(&pts, 9007), None);
    }

    #[test]
    fn gops_start_at_their_first_shown_picture() {
        // Closed GOP I P (2 + 3 fields), then an open GOP I B B whose leading B pictures are shown first, 2 fields
        // each.
        let mut first = picture(true, 0, true, 2);
        first.closed = true;
        let pictures = [
            first,
            picture(false, 1, false, 3),
            picture(true, 2, true, 2),
            picture(false, 0, false, 2),
            picture(false, 1, false, 2),
        ];
        let starts = super::gop_starts(&pictures, NTSC);
        // The open GOP starts with its first B picture, after 5 fields.
        assert_eq!(
            starts,
            vec![(Tick(0), true), (super::field_tick(NTSC, 5), false)]
        );
    }

    #[test]
    fn display_order_follows_temporal_reference_and_drops_leading_pictures() {
        // Open GOP from mid-stream: B B (leading, dropped) after the I, then P B B.
        let pictures = [
            picture(true, 2, true, 3),
            picture(false, 0, false, 2),
            picture(false, 1, false, 3),
            picture(false, 5, false, 2),
            picture(false, 3, false, 3),
            picture(false, 4, false, 2),
        ];
        // Display order: I(2) B(3) B(4) P(5).
        assert_eq!(presented_fields(&pictures), vec![3, 3, 2, 2]);
        assert!(presented_fields(&[picture(true, 0, false, 2)]).is_empty());
    }

    /// The frames a disc of 23.976 pictures a second shows of a video whose frames are shown for `fields`, from field
    /// `from` on.
    fn on_a_film_disc(fields: &[u32], from: i64) -> Vec<usize> {
        let timeline = Timeline::from_fields(fields, NTSC).unwrap();
        let film = timeline.as_film().unwrap();
        assert_eq!(film.duration(), timeline.duration());
        (0..)
            .map(|picture| Tick(from * FIELD + picture * FIELD * 5 / 2))
            .take_while(|time| time.0 < timeline.duration().0)
            .map(|time| film.frame_at(time))
            .collect()
    }

    /// M6.814: whichever of two and three fields comes first, and from whatever frame of the video on, a disc of film's
    /// rate shows each picture of the film once, also where an edit of the video broke the turns.
    #[test]
    fn film_on_a_film_disc_shows_each_picture_once() {
        let turns = |first: u32, pictures: usize| -> Vec<u32> {
            (0..pictures)
                .map(|index| if index % 2 == 0 { first } else { 5 - first })
                .collect()
        };
        let all: Vec<usize> = (0..48).collect();
        assert_eq!(on_a_film_disc(&turns(2, 48), 0), all);
        assert_eq!(on_a_film_disc(&turns(3, 48), 0), all);
        for from in (0..20).step_by(2) {
            for first in [2, 3] {
                // (The last one is also there for what is left of it.)
                let mut shown = on_a_film_disc(&turns(first, 48), from);
                let _ = shown.pop();
                assert!(
                    shown.windows(2).all(|pair| pair[1] == pair[0] + 1),
                    "{first} fields first, from field {from}: {shown:?}"
                );
            }
        }
        // Two threes in a row: half a picture later from there on.
        let edited = [turns(2, 20), turns(3, 20)].concat();
        let shown = on_a_film_disc(&edited, 0);
        assert!(
            shown.windows(2).all(|pair| pair[1] - pair[0] <= 1),
            "{shown:?}"
        );
        assert!(shown.windows(2).filter(|pair| pair[1] == pair[0]).count() <= 1);
    }

    /// Frames of 29.97 a second, and a few pictures of two and three fields among them, stay where they were.
    #[test]
    fn video_is_not_film() {
        let even = |fields: &[u32]| Timeline::from_fields(fields, NTSC).unwrap().as_film();
        assert_eq!(even(&[2; 40]), None);
        assert_eq!(even(&[2, 3, 2, 3, 2, 2, 2, 2, 2, 3, 2, 2]), None);
        assert_eq!(film_times(&[]), None);
        assert_eq!(film_times(&[Tick(i64::MIN), Tick(i64::MAX), Tick(0)]), None);
        let mixed = [vec![2; 10], vec![3, 2, 3, 2, 3, 2, 3, 2, 3, 2], vec![2; 10]].concat();
        let timeline = Timeline::from_fields(&mixed, NTSC).unwrap();
        let film = timeline.as_film().unwrap();
        assert_eq!(film.starts[..10], timeline.starts[..10]);
        assert_eq!(film.starts[21..], timeline.starts[21..]);
        assert_ne!(film.starts[10..21], timeline.starts[10..21]);
    }

    /// The fields from one to the next of pictures that take `fields`, as a stream that says the times of those of
    /// `said` only is read: the reader counts two fields for each of the others.
    fn read_back(fields: &[i64], said: impl Fn(usize) -> bool) -> Option<Vec<i64>> {
        let at = |field: i64| 900_000 + field * 3003 / 2;
        let (mut stamped, mut presented, mut start) = (Vec::new(), Vec::new(), 0);
        for (index, fields) in fields.iter().enumerate() {
            if said(index) {
                stamped.push(at(start));
                presented.push(Some(at(start)));
            } else {
                presented.push(presented.last().copied().flatten().map(|time| time + 3003));
            }
            start += fields;
        }
        let times = film_between_times(&presented, &stamped, NTSC)?;
        Some(
            times
                .windows(2)
                .map(|pair| (pair[1].unwrap() - pair[0].unwrap() + 750) * 2 / 3003)
                .collect(),
        )
    }

    /// M6.814: film whose stream says when some of its pictures are shown has all of them at their fields: with a time
    /// for each group of twelve, for each I and P picture, and for all but one here and there.
    #[test]
    fn film_between_the_times_a_stream_says_is_spaced_as_film() {
        for first in [2, 3] {
            let film: Vec<i64> = (0..60)
                .map(|index| if index % 2 == 0 { first } else { 5 - first })
                .collect();
            // Nothing tells which of two and three fields comes first in a group: three.
            let groups = read_back(&film, |index| index % 12 == 0).unwrap();
            let three_first: Vec<i64> = (0..59).map(|index| 3 - index % 2).collect();
            assert_eq!(groups, three_first);
            assert_eq!(
                read_back(&film, |index| index % 3 == 0).unwrap(),
                film[..59]
            );
            assert_eq!(
                read_back(&film, |index| index % 13 != 5).unwrap(),
                film[..59]
            );
            // Every one said: nothing to do.
            assert_eq!(read_back(&film, |_| true), None);
        }
        // Video (two fields a picture), and video with a picture missing, stay as they are read.
        let mut video = vec![2; 60];
        assert_eq!(read_back(&video, |index| index % 12 == 0), None);
        video[20] = 4;
        assert_eq!(read_back(&video, |index| index % 12 == 0), None);
        assert_eq!(film_between_times(&[], &[], NTSC), None);
        assert_eq!(film_between_times(&[Some(1), None], &[1], NTSC), None);
        let odd = [Some(i64::MIN), Some(0), Some(i64::MAX)];
        assert_eq!(film_between_times(&odd, &[i64::MIN, i64::MAX], NTSC), None);
    }
}
