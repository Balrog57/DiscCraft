//! When an MP4 / QuickTime or Matroska file starts, as the media reader counts (M6.778): its time 0 is when the first of
//! its picture and its sound is shown or heard, so one that starts later than the other (a recording cut by a program
//! that copies it) keeps its distance. What reads the pictures of such a file by itself ([`crate::sample_fields`])
//! counts from there; M6.779: so do the graphics card's path ([`crate::coded_video`]), what asks whether the pictures
//! go on a Blu-ray as they are, and the file's subtitles and chapters.

use std::fs;
use std::path::Path;

use craft_media::ReadSeekSource;
use craft_media::isobmff::{self, Mp4File, Track};
use craft_media::matroska::{self, Demuxer, MkvFile, OpenOptions};
use filmcraft_time::Tick;

/// Nanoseconds in a second.
const SECOND: i128 = 1_000_000_000;
/// How many pictures of a Matroska file are read to find its first one shown (the pictures of an H.264 or HEVC stream
/// are at most 16 from their place, each of them in two samples when it is coded as fields).
const PICTURES: usize = 33;
/// The distance (nanoseconds) at which a conversion from before M6.779 is made again: the sound is noticed to be early
/// at 45 ms (Rec. ITU-R BT.1359-1).
const NOTICED: i64 = 20_000_000;

/// When the first picture or sound of `track` is shown or heard, in its own ticks on the file's time line.
pub(crate) fn track_start(track: &Track) -> Option<i64> {
    let first = track.samples.iter().map(|sample| sample.pts).min()?;
    let edits = track.edits.iter().map(|edit| edit.media_time);
    shown_from(first, edits, track.edit_offset)
}

/// When a track whose first sample's time is `first` starts: at its first edit (at `edits`, the media time of each, -1
/// for a pause) when that hides what is before it. `offset` is from its media's times to the file's.
fn shown_from(first: i64, mut edits: impl Iterator<Item = i64>, offset: i64) -> Option<i64> {
    let cut = edits.find(|time| *time >= 0).unwrap_or(first);
    first.max(cut).checked_add(offset)
}

/// The start of an MP4 / QuickTime file (nanoseconds on its time line), whose video track is `video`.
pub(crate) fn of_mp4(file: &Mp4File, video: usize) -> Option<i64> {
    file.tracks
        .iter()
        .enumerate()
        .filter(|(number, track)| *number == video || track.kind == isobmff::TrackKind::Audio)
        .filter_map(|(_, track)| mp4_ns(track_start(track)?, track.timescale))
        .min()
}

/// `ticks` of an MP4 track's `timescale`, in nanoseconds.
pub(crate) fn mp4_ns(ticks: i64, timescale: u32) -> Option<i64> {
    let ns = i128::from(ticks)
        .checked_mul(SECOND)?
        .checked_div_euclid(i128::from(timescale))?;
    i64::try_from(ns).ok()
}

/// The start of an MP4 / QuickTime file as media time of its track `track`: what its pictures' times are counted from.
pub(crate) fn origin_of_mp4(file: &Mp4File, track: usize) -> Option<i64> {
    media_time(file.tracks.get(track)?, of_mp4(file, track)?)
}

/// M6.825: [`origin_of_mp4`] for the sound track `track`, counted from the file's pictures too.
pub(crate) fn origin_of_mp4_sound(file: &Mp4File, track: usize) -> Option<i64> {
    let video = file.track_of_kind(isobmff::TrackKind::Video);
    media_time(
        file.tracks.get(track)?,
        of_mp4(file, video.unwrap_or(track))?,
    )
}

/// The time `start` (nanoseconds on the file's time line) in the media of `track`.
fn media_time(track: &Track, start: i64) -> Option<i64> {
    let ticks = i128::from(start)
        .checked_mul(i128::from(track.timescale))?
        .checked_add(SECOND / 2)?
        .div_euclid(SECOND);
    i64::try_from(ticks).ok()?.checked_sub(track.edit_offset)
}

/// The start of an indexed Matroska file (nanoseconds), whose video track is `video`. A sound track's samples are told
/// its codec delay early (what its decoder needs first, and nobody hears): it is heard from its first block's time.
pub(crate) fn of_matroska(file: &MkvFile, video: usize) -> Option<i64> {
    file.tracks
        .iter()
        .enumerate()
        .filter(|(number, track)| *number == video || track.kind == matroska::TrackKind::Audio)
        .filter_map(|(_, track)| {
            let first = track.samples.iter().map(|sample| sample.pts).min()?;
            let delay = i64::try_from(track.codec_delay_ns).ok()?;
            matroska_ns(first, track.timebase)?.checked_add(delay)
        })
        .min()
}

/// A time in units of `timebase` seconds, in nanoseconds (the nearest one).
pub(crate) fn matroska_ns(time: i64, (num, den): (u64, u64)) -> Option<i64> {
    let time = i128::from(time)
        .checked_mul(i128::from(num))?
        .checked_mul(SECOND)?;
    let den = i128::from(den);
    time.checked_add(den / 2)?
        .checked_div_euclid(den)
        .and_then(|time| i64::try_from(time).ok())
}

/// The start (seconds) of a Matroska file of which only the header was read, opened again from `path`; 0 without one.
pub(crate) fn of_matroska_head(path: &Path, file: &MkvFile) -> f64 {
    let first = || {
        let track = file
            .track_of_kind(matroska::TrackKind::Video)
            .or_else(|| file.track_of_kind(matroska::TrackKind::Audio))?;
        crate::mkv_probe::first_block_ns(&mut fs::File::open(path).ok()?, file, track)
    };
    first().unwrap_or(0) as f64 / 1e9
}

/// The most pictures an H.264 or HEVC stream holds back: the last one shown ends at most that long after the last one
/// in the file would if each was shown as it came.
const MOST_HELD_BACK: i128 = 16;

/// When the last picture of the MP4 / QuickTime file at `path` has been shown (nanoseconds from the file's start), for
/// a file that does not say where its picture starts (it has no edit list: a fragmented recording, or a file of a
/// program that leaves the list out). M6.827: its pictures are shown as late as its B pictures need from the start on,
/// so they end that much after the sum of their lengths, which is what the media reader gives. `None` for any other
/// file, and for one whose times say more than a stream can hold back.
pub(crate) fn pictures_end(path: &Path) -> Option<i64> {
    let mut head = [0u8; 8];
    std::io::Read::read_exact(&mut fs::File::open(path).ok()?, &mut head).ok()?;
    if !matches!(
        head.get(4..),
        Some(b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip")
    ) {
        return None;
    }
    let source = ReadSeekSource::new(fs::File::open(path).ok()?).ok()?;
    let file = isobmff::open(&source).ok()?;
    let number = file.track_of_kind(isobmff::TrackKind::Video)?;
    let track = file.tracks.get(number)?;
    if !track.edits.is_empty() {
        return None;
    }
    let start = origin_of_mp4(&file, number)?;
    let pictures = track
        .samples
        .iter()
        .map(|sample| (sample.pts, i64::from(sample.duration)));
    mp4_ns(held_back_end(start, pictures)?, track.timescale)
}

/// How long after `start` the last of pictures has been shown, each given as when it is shown and for how long: `None`
/// when that is no longer than they are together, or longer than by what a stream can hold back.
fn held_back_end(start: i64, pictures: impl Iterator<Item = (i64, i64)>) -> Option<i64> {
    let (mut count, mut together, mut end) = (0i128, 0i128, i64::MIN);
    for (time, length) in pictures {
        count += 1;
        together = together.checked_add(i128::from(length.max(0)))?;
        end = end.max(time.checked_add(length.max(0))?);
    }
    let end = end.checked_sub(start)?;
    let late = i128::from(end).checked_sub(together)?;
    (late > 0 && late.checked_mul(count)? <= MOST_HELD_BACK.checked_mul(together)?).then_some(end)
}

/// When pictures of a file are shown, nanoseconds from its start: the first one in it, and the first one shown.
struct FirstPictures {
    stored: i64,
    shown: i64,
}

fn first_pictures(path: &Path) -> Option<FirstPictures> {
    let mut head = [0u8; 8];
    std::io::Read::read_exact(&mut fs::File::open(path).ok()?, &mut head).ok()?;
    if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return first_of_matroska(path);
    }
    if !is_mp4(path)? {
        return None;
    }
    let source = ReadSeekSource::new(fs::File::open(path).ok()?).ok()?;
    let file = isobmff::open(&source).ok()?;
    let number = file.track_of_kind(isobmff::TrackKind::Video)?;
    let start = of_mp4(&file, number)?;
    let track = file.tracks.get(number)?;
    let time =
        |pts: i64| mp4_ns(pts.checked_add(track.edit_offset)?, track.timescale)?.checked_sub(start);
    Some(FirstPictures {
        stored: time(track.samples.first()?.pts)?,
        shown: time(track.samples.iter().map(|sample| sample.pts).min()?)?,
    })
}

/// How far apart the lengths of a file's pictures are at most when they differ by rounding alone: a file made from one
/// whose times are milliseconds (an MKV copied into an MP4).
const ROUNDED: i64 = 1_100_000;
/// M6.838: how much later than asked for a picture of such a file is looked up: the media reader spaces its pictures
/// evenly from the first one stored, up to a millisecond from their own times.
const SLACK: i64 = 1_250_000;

/// M6.838: where the pictures of an MP4 / QuickTime file that was cut without converting start.
///
/// A program that cuts so (ffmpeg's `-c copy`, LosslessCut, a phone's trim) keeps the pictures from the last key picture
/// on and hides those before the cut with an edit. The edit's time is the one asked for, often rounded to a millisecond:
/// where that is a hair before a picture, the one before it is what the file shows at its time 0. A disc showed it for a
/// whole frame: the last picture of the scene that was cut off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CutStart {
    /// When the first picture is shown, in nanoseconds from the file's start.
    first: i64,
    /// How much earlier than their times the pictures are shown, less than half a picture: the rest of the picture before
    /// the cut.
    early: i64,
    /// [`SLACK`], or 0 for a file whose pictures are evenly long.
    slack: i64,
    /// Whether the first picture of the disc was the one before the cut.
    was_wrong: bool,
}

impl CutStart {
    /// The [`CutStart`] of the file at `path`, `None` for another kind of file and for one that shows its pictures from
    /// the first one on. The answer is remembered.
    pub(crate) fn of(path: &Path) -> Option<Self> {
        const FACT: &str = "cut start";
        if let Some(known) = crate::media_cache::fact(FACT, path) {
            let mut numbers = known.split(' ').map(str::parse::<i64>);
            let mut number = || numbers.next()?.ok();
            return Some(Self {
                first: number()?,
                early: number()?,
                slack: number()?,
                was_wrong: number()? != 0,
            });
        }
        let answer = Self::read(path);
        let value = answer.map_or_else(
            || "-".to_string(),
            |cut| {
                let wrong = u8::from(cut.was_wrong);
                format!("{} {} {} {wrong}", cut.first, cut.early, cut.slack)
            },
        );
        crate::media_cache::remember(FACT, path, &value);
        answer
    }

    fn read(path: &Path) -> Option<Self> {
        if !is_mp4(path)? {
            return None;
        }
        let source = ReadSeekSource::new(fs::File::open(path).ok()?).ok()?;
        let file = isobmff::open(&source).ok()?;
        let number = file.track_of_kind(isobmff::TrackKind::Video)?;
        let start = of_mp4(&file, number)?;
        let track = file.tracks.get(number)?;
        let time = |ticks: i64| mp4_ns(ticks, track.timescale)?.checked_sub(start);
        let times = track
            .samples
            .iter()
            .filter_map(|sample| time(sample.pts.checked_add(track.edit_offset)?))
            .collect();
        Self::among(time(track_start(track)?)?, times)
    }

    /// The pictures shown at `times`, of a video that starts at `from`.
    fn among(from: i64, mut times: Vec<i64>) -> Option<Self> {
        times.sort_unstable();
        times.dedup();
        // The last picture that starts by then, with one before it that is hidden, or cut off itself.
        let shown = times.partition_point(|time| *time <= from);
        let before = *times.get(shown.checked_sub(1)?)?;
        if *times.first()? >= from {
            return None;
        }
        let (mut first, mut early) = (from, 0);
        if let Some(next) = times.get(shown)
            && let (Some(seen), Some(whole)) = (next.checked_sub(from), next.checked_sub(before))
            && before < from
            && seen < whole / 2
        {
            (first, early) = (*next, seen);
        }
        let lengths = || {
            times
                .windows(2)
                .filter_map(|pair| pair.last()?.checked_sub(*pair.first()?))
        };
        let spread = lengths().max()?.checked_sub(lengths().min()?)?;
        // (A tick of the file's own, at 90 kHz, is 11 microseconds.)
        let slack = if (20_000..=ROUNDED).contains(&spread) {
            SLACK
        } else {
            0
        };
        let near = from.checked_sub(before)? <= slack && slack > 0;
        Some(Self {
            first,
            early,
            slack,
            was_wrong: early > 0 || near,
        })
    }

    /// The time (ticks from the file's start) whose picture is shown at `time`. Every picture is shown that little bit
    /// earlier, not the first one alone: that one would be shown twice on a disc of the file's own rate.
    pub(crate) fn asked(&self, time: Tick) -> Tick {
        if self.early == 0 && self.slack == 0 {
            return time;
        }
        // The nearest tick, and one more: not before the picture.
        let ticks = |ns: i64| {
            let ticks = i128::from(ns) * i128::from(crate::TICKS_PER_SECOND) / SECOND;
            i64::try_from(ticks).map_or(0, |ticks| ticks.saturating_add(1))
        };
        let moved = time
            .0
            .saturating_add(ticks(self.early.saturating_add(self.slack)));
        Tick(moved.max(ticks(self.first.saturating_add(self.slack))))
    }

    /// Whether a picture is looked up later than asked for ([`SLACK`]), the file's times being rounded.
    pub(crate) fn looks_later(&self) -> bool {
        self.slack > 0
    }

    /// When the picture whose time in the file is `time` (100 ns units) is shown.
    pub(crate) fn shown_at(&self, time: i64) -> i64 {
        time.saturating_sub(self.early.div_euclid(100))
    }
}

/// M6.838: whether the first picture of a disc made from the video at `input` was the one before the file's cut (the
/// conversions' caches make it again).
#[must_use]
pub fn started_before_its_cut(input: &Path) -> bool {
    CutStart::of(input).is_some_and(|cut| cut.was_wrong)
}

/// Whether the file at `path` is an MP4 or a QuickTime file, by its first box.
fn is_mp4(path: &Path) -> Option<bool> {
    let mut head = [0u8; 8];
    std::io::Read::read_exact(&mut fs::File::open(path).ok()?, &mut head).ok()?;
    Some(matches!(
        head.get(4..),
        Some(b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip")
    ))
}

fn first_of_matroska(path: &Path) -> Option<FirstPictures> {
    let source = ReadSeekSource::new(fs::File::open(path).ok()?).ok()?;
    let options = OpenOptions {
        index: false,
        verify_crc: false,
        index_limit: None,
    };
    let mut demuxer = Demuxer::with_options(source, options).ok()?;
    let track = demuxer.file().track_of_kind(matroska::TrackKind::Video)?;
    let start =
        crate::mkv_probe::first_block_ns(&mut fs::File::open(path).ok()?, demuxer.file(), track)?;
    let start = i64::try_from(start).ok()?;
    let mut times = Vec::with_capacity(PICTURES);
    while times.len() < PICTURES
        && let Ok(Some(packet)) = demuxer.next_packet()
    {
        if packet.track == track {
            times.push(packet.pts_ns.checked_sub(start)?);
        }
    }
    Some(FirstPictures {
        stored: *times.first()?,
        shown: *times.iter().min()?,
    })
}

/// How many seconds after its start an MP4, QuickTime or Matroska file shows its first picture: more than 0 when its
/// sound starts first, less when its edit hides its first pictures (a file cut within a group of pictures). `None` for
/// another kind of file.
#[must_use]
pub fn first_picture_seconds(path: &Path) -> Option<f64> {
    first_pictures(path).map(|first| first.shown as f64 / 1e9)
}

/// Whether the pictures of `path`, an MP4, QuickTime or Matroska file, do not start with the file, or its first one is
/// not the first shown: the graphics card showed them that much too early before M6.779, and what was made of them is
/// made again. The answer is remembered.
#[must_use]
pub fn starts_apart(path: &Path) -> bool {
    const FACT: &str = "starts apart";
    if let Some(known) = crate::media_cache::fact(FACT, path) {
        return known == "1";
    }
    let answer = first_pictures(path)
        .is_some_and(|first| first.stored.abs() > NOTICED || first.shown.abs() > NOTICED);
    crate::media_cache::remember(FACT, path, if answer { "1" } else { "0" });
    answer
}

#[cfg(test)]
mod tests {
    use super::{CutStart, held_back_end, matroska_ns, mp4_ns, shown_from};
    use filmcraft_time::Tick;

    /// M6.838: a file cut 2.5 ms before a picture starts with that picture, one cut in the first half of a picture with
    /// the one it was cut in.
    #[test]
    fn a_cut_just_before_a_picture_starts_with_it() {
        const FRAME: i64 = 33_366_667;
        let cut = |at: i64| (0..300).map(|index| index * FRAME - at).collect();
        let just_before = CutStart {
            first: 2_500_000,
            early: 2_500_000,
            slack: 0,
            was_wrong: true,
        };
        let found = CutStart::among(0, cut(75 * FRAME - 2_500_000));
        assert_eq!(found, Some(just_before));
        // Every picture from its own start on, on a disc of the file's rate.
        let ticks = |ns: i64| i128::from(ns) * i128::from(crate::TICKS_PER_SECOND) / 1_000_000_000;
        for index in [0, 1, 2, 1000] {
            let asked = just_before.asked(Tick(i64::try_from(ticks(index * FRAME)).unwrap_or(0)));
            let picture = ticks(2_500_000 + index * FRAME);
            assert!(
                (0..=2).contains(&(i128::from(asked.0) - picture)),
                "{index}: {asked:?}"
            );
        }
        // The graphics card's times, 100 ns: the picture before the cut, the first one, the second one.
        assert_eq!(
            [-308_666, 25_000, 358_666].map(|time| just_before.shown_at(time)),
            [-333_666, 0, 333_666]
        );
        // Cut in the first half of a picture, and on one: the times stay.
        for at in [75 * FRAME + 10_000_000, 75 * FRAME] {
            let found = CutStart::among(0, cut(at));
            assert!(
                found.is_some_and(|cut| !cut.was_wrong && cut.asked(Tick(5)) == Tick(5)),
                "{at}: {found:?}"
            );
        }
        // Not cut, whether the sound starts first or not.
        assert_eq!(CutStart::among(0, cut(0)), None);
        assert_eq!(CutStart::among(0, cut(-500_000_000)), None);
        // The sound starts first, and the picture's edit is there.
        let late: Vec<i64> = cut(75 * FRAME - 2_500_000);
        let late = CutStart::among(500, late.iter().map(|time| time + 500).collect());
        assert_eq!(
            late,
            Some(CutStart {
                first: 2_500_500,
                ..just_before
            })
        );
        assert_eq!(CutStart::among(0, vec![0]), None);
        assert_eq!(CutStart::among(0, Vec::new()), None);
        let far = CutStart::among(0, vec![i64::MIN, i64::MAX]);
        assert_eq!(far, None);
    }

    /// M6.838: the pictures of an MKV copied into an MP4 have their times rounded to milliseconds: cut on one, the media
    /// reader, which spaces them evenly, has it up to a millisecond later.
    #[test]
    fn a_cut_on_a_rounded_time_starts_with_its_picture() {
        let rounded = |index: i64| (index * 1_001_000 + 15_000) / 30_000 * 1_000_000;
        let times: Vec<i64> = (62..500)
            .map(|index| rounded(index) - rounded(91))
            .collect();
        let cut = CutStart::among(0, times);
        assert!(
            cut.is_some_and(|cut| cut.was_wrong && cut.early == 0 && cut.shown_at(7) == 7),
            "{cut:?}"
        );
        let asked = cut.map_or(0, |cut| cut.asked(Tick(0)).0);
        let even = (29 * 1_001_000_i64) * 100 / 3 - (rounded(91) - rounded(62));
        let asked_ns = i128::from(asked) * 1_000_000_000 / i128::from(crate::TICKS_PER_SECOND);
        assert!(even > 0 && asked_ns > i128::from(even), "{asked_ns} {even}");
        assert!(asked_ns < 2_000_000, "{asked_ns}");
    }

    /// 1/12800 s a tick, the first picture two frames into the media (what its B pictures need).
    #[test]
    fn a_track_starts_at_its_first_picture_that_is_not_cut_off() {
        let start = |edits: &[i64], offset| shown_from(1024, edits.iter().copied(), offset);
        assert_eq!(start(&[], 0), Some(1024));
        assert_eq!(start(&[1024], -1024), Some(0));
        // A second later than the file (a pause first).
        assert_eq!(start(&[-1, 1024], 11_776), Some(12_800));
        // Cut half a second into the first GOP.
        assert_eq!(start(&[1024 + 6400], -1024 - 6400), Some(0));
        assert_eq!(start(&[i64::MAX], i64::MAX), None);
    }

    /// M6.827: pictures of 512 ticks, each shown two of them later than it would be without B pictures.
    #[test]
    fn pictures_held_back_end_later_than_they_are_long() {
        let end = |start: i64, times: &[i64]| {
            held_back_end(start * 512, times.iter().map(|time| (time * 512, 512)))
        };
        // The sound starts with the file.
        assert_eq!(end(0, &[2, 5, 3, 4, 8, 6, 7]), Some(9 * 512));
        assert_eq!(end(90, &[92, 95, 93, 94, 98, 96, 97]), Some(9 * 512));
        // The file starts with its first picture, or each is shown as it comes.
        assert_eq!(end(2, &[2, 5, 3, 4, 8, 6, 7]), None);
        assert_eq!(end(0, &[0, 1, 2]), None);
        assert_eq!(end(0, &[]), None);
        // Times no stream needs.
        assert_eq!(end(0, &[2, 5, 3, 4, 8, 6, 7_000]), None);
        assert_eq!(held_back_end(0, [(i64::MAX, 1)].into_iter()), None);
        assert_eq!(held_back_end(i64::MIN, [(5, 1)].into_iter()), None);
        assert_eq!(held_back_end(0, [(5, i64::MIN), (7, 0)].into_iter()), None);
    }

    #[test]
    fn times_are_in_nanoseconds() {
        assert_eq!(mp4_ns(11_776, 12_800), Some(920_000_000));
        assert_eq!(mp4_ns(-1, 2), Some(-500_000_000));
        assert_eq!(mp4_ns(1, 0), None);
        assert_eq!(matroska_ns(-5, (1, 1000)), Some(-5_000_000));
        assert_eq!(matroska_ns(1, (1, 3)), Some(333_333_333));
        assert_eq!(matroska_ns(1, (1, 0)), None);
    }
}
