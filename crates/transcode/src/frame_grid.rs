//! M6.813: files whose pictures' times are rounded to milliseconds (Matroska and WebM, and an MP4 that counts in them), on
//! a disc of nearly their rate. At 30 frames a second on an NTSC disc (29.97) the two drift apart by a thirtieth of a millisecond a picture, so every
//! 33 seconds one picture has to be left out. There the disc's times lie within a millisecond of the pictures' for
//! half a second, and times rounded up and down in turn put the one now before and now after the other: some 15 pictures
//! were left out and 13 others shown twice, a stutter instead of one step. A [`Grid`] tells when the pictures of such
//! a file are really shown, and which of them is asked for. M6.814: [`Film`] does so for a
//! file of film with 3:2 pulldown on a disc of film's rate.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use craft_media::ReadSeekSource;
use craft_media::isobmff;
use craft_media::matroska::{self, Demuxer, OpenOptions, open_with};
use filmcraft_time::{FrameRate, Tick};

use crate::TICKS_PER_SECOND;
use crate::pulldown::{film_times, is_film_rate};

/// A millisecond in ticks.
const MILLISECOND: i64 = TICKS_PER_SECOND / 1000;
/// How much earlier than its time a picture counts as shown (as on the graphics card's path).
const SLACK: i64 = MILLISECOND;
/// How far from its own time a picture's rounded one is taken to be at most (half a millisecond, and a little for where
/// the grid starts).
const ROUNDING: i64 = MILLISECOND * 3 / 4;
/// How many pictures of a file are read: as many as tell 60 from 59.94 frames a second by their times (2 ms).
const PICTURES: usize = 120;
/// The fewest pictures a rate is told by.
const FEWEST: usize = 90;
/// The rates looked for in a file's times: those of which no picture is a whole number of milliseconds long.
const RATES: [(i64, i64); 6] = [
    (24_000, 1001),
    (24, 1),
    (30_000, 1001),
    (30, 1),
    (60_000, 1001),
    (60, 1),
];

/// When the pictures of a file are really shown.
#[derive(Debug, Clone)]
pub(crate) enum Shown {
    Even(Grid),
    Film(Arc<Film>),
}

impl Shown {
    /// When the pictures of the file at `path` are shown, when its own times would choose the wrong ones on a disc of
    /// `rate` (numerator, denominator) frames a second; `None` for every other file.
    pub(crate) fn of(path: &Path, rate: (u32, u32)) -> Option<Self> {
        Film::of(path, rate)
            .map(|film| Self::Film(Arc::new(film)))
            .or_else(|| Grid::of(path, rate).map(Self::Even))
    }

    /// The time at which to ask for the picture shown at `time`.
    pub(crate) fn asked(&self, time: Tick) -> Tick {
        match self {
            Self::Even(grid) => grid.asked(time),
            Self::Film(film) => film.asked(time),
        }
    }

    /// `time` (100 ns units) of a picture, or when it is really shown.
    pub(crate) fn own_time(&self, time: i64) -> i64 {
        match self {
            Self::Even(grid) => grid.own_time(time),
            Self::Film(film) => film.own_time(time),
        }
    }
}

/// M6.814: the pictures of a Matroska file of film with 3:2 pulldown (a film DVD's MPEG-2, copied), on a disc of film's
/// rate: the file's time of each, and when the film has it ([`film_times`]).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Film {
    stored: Vec<Tick>,
    shown: Vec<Tick>,
}

impl Film {
    fn of(path: &Path, rate: (u32, u32)) -> Option<Self> {
        const FACT: &str = "pulled down";
        if !is_film_rate(rate) {
            return None;
        }
        let known = crate::media_cache::fact(FACT, path);
        if known.as_deref() == Some("0") {
            return None;
        }
        let film = read_film(path);
        if known.is_none() {
            let value = if film.is_some() { "1" } else { "0" };
            crate::media_cache::remember(FACT, path, value);
        }
        film
    }

    /// The film picture at `time`, asked for where the file has it.
    fn asked(&self, time: Tick) -> Tick {
        self.shown
            .partition_point(|shown| *shown <= time)
            .checked_sub(1)
            .and_then(|picture| self.stored.get(picture))
            .map_or(time, |stored| Tick(stored.0.saturating_add(ROUNDING)))
    }

    fn own_time(&self, time: i64) -> i64 {
        let own = || {
            let ticks = i128::from(time).checked_mul(i128::from(TICKS_PER_SECOND))? / 10_000_000;
            let after = Tick(i64::try_from(ticks).ok()?.checked_add(ROUNDING)?);
            let picture = self
                .stored
                .partition_point(|stored| *stored <= after)
                .checked_sub(1)?;
            let off = after.0.checked_sub(self.stored.get(picture)?.0)?;
            let shown = self.shown.get(picture)?.0.checked_add(SLACK)?;
            (off <= 2 * ROUNDING)
                .then(|| i128::from(shown) * 10_000_000 / i128::from(TICKS_PER_SECOND))
                .and_then(|own| i64::try_from(own).ok())
        };
        own().unwrap_or(time)
    }
}

/// The [`Film`] of the Matroska file at `path`: of MPEG-2, or with pulldown among its first pictures (the whole file's
/// index is read then).
fn read_film(path: &Path) -> Option<Film> {
    let head = head(path)?;
    if !head.mpeg2 {
        let times: Vec<Tick> = head.times.into_iter().map(Tick).collect();
        let _ = film_times(&times)?;
    }
    let options = OpenOptions {
        index: true,
        verify_crc: false,
        index_limit: None,
    };
    let file = open_with(fs::File::open(path).ok()?, &options).ok()?;
    let number = file.track_of_kind(matroska::TrackKind::Video)?;
    let start = crate::file_start::of_matroska(&file, number)?;
    let track = file.tracks.get(number)?;
    let mut stored = track
        .samples
        .iter()
        .map(|sample| {
            let time = crate::file_start::matroska_ns(sample.pts, track.timebase)?;
            ticks_of_ns(time.checked_sub(start)?).map(Tick)
        })
        .collect::<Option<Vec<Tick>>>()?;
    stored.sort_unstable();
    stored.dedup();
    let mut shown = film_times(&stored)?;
    // The others' times are rounded too.
    for (shown, stored) in shown.iter_mut().zip(&stored) {
        if shown == stored {
            *shown = Tick(stored.0.saturating_sub(SLACK));
        }
    }
    Some(Film { stored, shown })
}

/// Nanoseconds in ticks.
fn ticks_of_ns(time: i64) -> Option<i64> {
    i64::try_from(i128::from(time) * i128::from(TICKS_PER_SECOND) / 1_000_000_000).ok()
}

/// The pictures of a file shown one after the other, each as long: the first at `start` (ticks), the others `frame`
/// apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Grid {
    start: i64,
    frame: i64,
}

impl Grid {
    /// The grid of the file at `path` when its pictures' rounded times would choose the wrong ones on a disc of `rate`
    /// (numerator, denominator) frames a second; `None` for every other file.
    pub(crate) fn of(path: &Path, rate: (u32, u32)) -> Option<Self> {
        let known = rounded(path)?;
        let grid = Self {
            start: known.start,
            frame: known.rate.tick_of(1).0,
        };
        if !matches!(rate, (24 | 30 | 60, 1) | (24_000 | 30_000 | 60_000, 1001)) {
            return None;
        }
        // Both of the same family, the disc's times stay as far from the pictures' as they are at the first one: it
        // matters when some of the rounded times are more than half a millisecond (as much as counts as shown) after the
        // disc's and others are not.
        let drifts = (known.rate.den == 1) != (rate.1 == 1);
        let near = || {
            let latest = known.start.saturating_add(known.off);
            let latest = latest.rem_euclid(meeting(known.rate, rate));
            latest > MILLISECOND / 2 + MILLISECOND / 1000
                && latest - 2 * known.off <= MILLISECOND / 2
        };
        (drifts || near()).then_some(grid)
    }

    /// The time at which to ask for the picture shown at `time`: away from where one picture's rounded time gives way
    /// to the next one's. It is at most two milliseconds from `time`, so a part of the file with other times is shown
    /// as it was.
    pub(crate) fn asked(&self, time: Tick) -> Tick {
        let asked = || {
            let into = time.0.checked_sub(self.start)?.checked_add(SLACK)?;
            let picture = into.checked_div_euclid(self.frame)?;
            if picture < 0 {
                return None;
            }
            let shown = picture.checked_mul(self.frame)?.checked_add(self.start)?;
            let next = shown.checked_add(self.frame)?;
            Some(Tick(time.0.max(shown.checked_add(ROUNDING)?).min(
                next.checked_sub(ROUNDING.checked_add(MILLISECOND / 2)?)?,
            )))
        };
        asked().unwrap_or(time)
    }

    /// `time` (100 ns units) of a picture, or its own when it was rounded.
    pub(crate) fn own_time(&self, time: i64) -> i64 {
        let own = || {
            let ticks = i128::from(time).checked_mul(i128::from(TICKS_PER_SECOND))? / 10_000_000;
            let into = i64::try_from(ticks).ok()?.checked_sub(self.start)?;
            let picture = into
                .checked_add(self.frame / 2)?
                .checked_div_euclid(self.frame)?;
            let off = into.checked_sub(picture.checked_mul(self.frame)?)?;
            let own = picture.checked_mul(self.frame)?.checked_add(self.start)?;
            (off.abs() <= ROUNDING)
                .then(|| i128::from(own) * 10_000_000 / i128::from(TICKS_PER_SECOND))
                .and_then(|own| i64::try_from(own).ok())
        };
        own().unwrap_or(time)
    }
}

/// How far apart (in ticks) the times are at which a picture of `source` and one of a disc of `disc`, of the same family,
/// can start together: whole numbers of 1/120 s (or 1001/120000 s). A clip's in point, a whole number of 1/30 s (or
/// 1001/30000 s), can be the disc's first time.
fn meeting(source: FrameRate, disc: (u32, u32)) -> i64 {
    let units = |num: i64| match num {
        24 | 24_000 => 5,
        30 | 30_000 => 4,
        _ => 2,
    };
    let (source_units, disc_units) = (units(source.num), units(i64::from(disc.0)));
    let common = (1..=4)
        .rev()
        .find(|whole| {
            [source_units, disc_units, 4]
                .iter()
                .all(|units| units % whole == 0)
        })
        .unwrap_or(1);
    let unit = TICKS_PER_SECOND / 120_000 * if source.den == 1 { 1000 } else { 1001 };
    unit * common
}

/// A file's rate, when its first picture is shown (ticks from the file's start), and how far its times are from the
/// pictures' at most.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Known {
    rate: FrameRate,
    start: i64,
    off: i64,
}

/// The rate and the start of the file at `path` when its pictures are evenly spaced but for their rounding. The answer is
/// remembered.
fn rounded(path: &Path) -> Option<Known> {
    const FACT: &str = "rounded times";
    if let Some(known) = crate::media_cache::fact(FACT, path) {
        let mut numbers = known.split(' ').map(str::parse::<i64>);
        let mut number = || numbers.next()?.ok();
        let rate = FrameRate {
            num: number()?,
            den: number()?,
        };
        return RATES.contains(&(rate.num, rate.den)).then_some(Known {
            rate,
            start: number()?,
            off: number()?,
        });
    }
    let answer = head(path).and_then(|head| spaced(&head.times));
    let value = answer.map_or_else(
        || "-".to_string(),
        |known| {
            let Known { rate, start, off } = known;
            format!("{} {} {start} {off}", rate.num, rate.den)
        },
    );
    crate::media_cache::remember(FACT, path, &value);
    answer
}

/// The beginning of a file whose times are milliseconds.
struct Head {
    /// When its first pictures are shown, in ticks from the file's start, in order.
    times: Vec<i64>,
    /// Whether its video is MPEG-2.
    mpeg2: bool,
}

/// The [`Head`] of the Matroska, MP4 or QuickTime file at `path`; `None` for another kind of file and for one whose times
/// are finer.
fn head(path: &Path) -> Option<Head> {
    let mut head = [0u8; 8];
    std::io::Read::read_exact(&mut fs::File::open(path).ok()?, &mut head).ok()?;
    if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return head_of_matroska(path);
    }
    if !matches!(
        head.get(4..),
        Some(b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip")
    ) {
        return None;
    }
    let source = ReadSeekSource::new(fs::File::open(path).ok()?).ok()?;
    let file = isobmff::open(&source).ok()?;
    let number = file.track_of_kind(isobmff::TrackKind::Video)?;
    let track = file
        .tracks
        .get(number)
        .filter(|track| track.timescale == 1000)?;
    let start = crate::file_start::of_mp4(&file, number)?;
    let times = track
        .samples
        .iter()
        .take(PICTURES)
        .map(|sample| {
            let time = sample.pts.checked_add(track.edit_offset)?;
            let time = crate::file_start::mp4_ns(time, track.timescale)?;
            ticks_of_ns(time.checked_sub(start)?)
        })
        .collect::<Option<_>>()?;
    Some(Head {
        times: in_order(times),
        mpeg2: false,
    })
}

/// `times`, one after the other.
fn in_order(mut times: Vec<i64>) -> Vec<i64> {
    times.sort_unstable();
    times.dedup();
    times
}

/// [`head`] of a Matroska file.
fn head_of_matroska(path: &Path) -> Option<Head> {
    let source = ReadSeekSource::new(fs::File::open(path).ok()?).ok()?;
    let options = OpenOptions {
        index: false,
        verify_crc: false,
        index_limit: None,
    };
    let mut demuxer = Demuxer::with_options(source, options).ok()?;
    if demuxer.file().info.timestamp_scale < 500_000 {
        return None;
    }
    let track = demuxer.file().track_of_kind(matroska::TrackKind::Video)?;
    let mpeg2 = demuxer
        .file()
        .tracks
        .get(track)
        .is_some_and(|track| track.codec_id == "V_MPEG2");
    let start =
        crate::mkv_probe::first_block_ns(&mut fs::File::open(path).ok()?, demuxer.file(), track)?;
    let start = i64::try_from(start).ok()?;
    let mut times = Vec::with_capacity(PICTURES);
    while times.len() < PICTURES
        && let Ok(Some(packet)) = demuxer.next_packet()
    {
        if packet.track == track {
            times.push(ticks_of_ns(packet.pts_ns.checked_sub(start)?)?);
        }
    }
    Some(Head {
        times: in_order(times),
        mpeg2,
    })
}

/// The rate pictures shown at `times` (ticks, in order) have when each is within a rounding of evenly spaced, and when
/// the first one really is; `None` when they are not, or exactly so.
fn spaced(times: &[i64]) -> Option<Known> {
    let first = *times.first()?;
    if times.len() < FEWEST {
        return None;
    }
    RATES.into_iter().find_map(|(num, den)| {
        let rate = FrameRate { num, den };
        let frame = rate.tick_of(1).0.max(1);
        let (mut earliest, mut latest) = (0i64, 0i64);
        for time in times {
            let into = time.checked_sub(first)?;
            let picture = into.checked_add(frame / 2)?.div_euclid(frame);
            let off = into.checked_sub(picture.checked_mul(frame)?)?;
            earliest = earliest.min(off);
            latest = latest.max(off);
        }
        let spread = latest - earliest;
        (MILLISECOND / 4..=MILLISECOND * 21 / 20)
            .contains(&spread)
            .then_some(Known {
                rate,
                start: first.checked_add(earliest + spread / 2)?,
                off: spread / 2,
            })
    })
}

/// Whether the pictures of the file at `input` were chosen by their rounded times, the wrong ones now and then, on a disc
/// of `rate` (numerator, denominator) frames a second before M6.813 (the conversions' caches make those again).
#[must_use]
pub fn times_are_rounded(input: &Path, rate: (u32, u32)) -> bool {
    Grid::of(input, rate).is_some()
}

/// Whether the video at `input` is film with 3:2 pulldown whose pictures were shown at the wrong times on a disc of
/// `rate` (numerator, denominator) frames a second before M6.814 (the conversions' caches make those again): on one of
/// film's own rate, where up to every second picture was left out and the one before it shown twice, and on every one when the stream does
/// not say the times of all of its pictures. The answer is remembered.
#[must_use]
pub fn film_is_pulled_down(input: &Path, rate: (u32, u32)) -> bool {
    const FACT: &str = "film stream";
    let on_film = is_film_rate(rate);
    let is_stream =
        || crate::ts_probe::looks_like_ps(input) || crate::ts_probe::looks_like_ts(input);
    if !on_film && !is_stream() {
        return false;
    }
    let known = crate::media_cache::fact(FACT, input).unwrap_or_else(|| {
        let (film, between) = if Film::of(input, (24_000, 1001)).is_some() {
            (true, false)
        } else {
            crate::source::Source::open(input).map_or((false, false), |source| source.pulldown())
        };
        let value = if between {
            "between"
        } else if film {
            "1"
        } else {
            "0"
        };
        crate::media_cache::remember(FACT, input, value);
        value.to_string()
    });
    known == "between" || (on_film && known == "1")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::{Grid, film_is_pulled_down, spaced, times_are_rounded};
    use crate::hd::{HdCodec, HdOptions, transcode_h264};
    use crate::source::Source;
    use crate::{
        FrameReader, MenuVideo, Standard, TICKS_PER_SECOND, TranscodeOptions, test_mkv, transcode,
    };
    use disccraft_test_support::TempDir;
    use filmcraft_time::Tick;
    use std::path::{Path, PathBuf};

    const NTSC: (u32, u32) = (30_000, 1001);
    const FILM: (u32, u32) = (24_000, 1001);
    const FAST: (u32, u32) = (60_000, 1001);
    /// How many pictures the files have.
    const PICTURES: usize = 170;

    /// How bright picture `index` is, all over: eight levels in turn.
    fn level(index: usize) -> u8 {
        u8::try_from(40 + index % 8 * 25).unwrap()
    }

    /// The time of picture `index`, shown `num / den` a second from `start` milliseconds on, to the nearest
    /// millisecond.
    fn rounded(index: usize, (num, den): (u32, u32), start: f64) -> i16 {
        (index as f64 * 1000.0 * f64::from(den) / f64::from(num) + start).round() as i16
    }

    /// A Matroska file of pictures shown at `shown` (whole milliseconds), and of sound from 0 on.
    fn file(dir: &Path, name: &str, shown: fn(usize) -> i16) -> PathBuf {
        let path = dir.join(name);
        let last = f64::from(shown(PICTURES - 1));
        let bytes = test_mkv::file(&test_mkv::Spec {
            frames: (0..PICTURES)
                .map(|index| test_mkv::png(&[level(index); 6]))
                .collect(),
            shown,
            sound_ms: 2000,
            cluster_ms: 0,
            duration_ms: last + 16.0,
            tail: Vec::new(),
        });
        std::fs::write(&path, bytes).unwrap();
        path
    }

    /// The level in the middle of a 720 x 480 RGB24 picture.
    fn middle(rgb: &[u8]) -> u8 {
        rgb[(240 * 720 + 360) * 3]
    }

    /// How many pictures on each of `levels`' pictures is from the one before it (within eight).
    fn steps(levels: &[u8]) -> Vec<usize> {
        let numbers: Vec<usize> = levels
            .iter()
            .map(|found| {
                (0..8)
                    .min_by_key(|index| level(*index).abs_diff(*found))
                    .unwrap()
            })
            .collect();
        numbers
            .windows(2)
            .map(|pair| (pair[1] + 8 - pair[0]) % 8)
            .collect()
    }

    /// The steps between the pictures a disc of `rate` shows of `source`.
    fn steps_of(source: &Source, rate: (u32, u32), frames: i64) -> Vec<usize> {
        let levels: Vec<u8> = (0..frames)
            .map(|index| {
                let time = index * TICKS_PER_SECOND / i64::from(rate.0) * i64::from(rate.1);
                middle(&crate::picture::rgb_frame_at(source, Tick(time)).unwrap())
            })
            .collect();
        steps(&levels)
    }

    /// M6.813: the pictures of 30, 60 and 24 frames a second drift past the disc's times once in a file: one of them
    /// is left out there, none is shown twice. (By their rounded times some ten were left out, and as many shown twice.)
    #[test]
    fn one_picture_is_left_out_where_a_rounded_rate_drifts_past_the_disc() {
        let dir = TempDir::new("frame-grid").unwrap();
        let cases: [(&str, fn(usize) -> i16, (u32, u32), i64, usize); 4] = [
            ("30", |index| rounded(index, (30, 1), 37.0), NTSC, 150, 1),
            ("60", |index| rounded(index, (60, 1), 19.0), FAST, 150, 1),
            (
                "60 on 30",
                |index| rounded(index, (60, 1), 18.0),
                NTSC,
                80,
                2,
            ),
            ("24", |index| rounded(index, (24, 1), 46.0), FILM, 150, 1),
        ];
        for (name, shown, rate, frames, usual) in cases {
            let path = file(dir.path(), &format!("{name}.mkv"), shown);
            assert!(times_are_rounded(&path, rate), "{name}");
            let found = steps_of(
                &Source::open(&path).unwrap().on_a_disc_of(rate),
                rate,
                frames,
            );
            // The first pictures of the disc are before the file's first one.
            let found = &found[3..];
            let other: Vec<usize> = found
                .iter()
                .copied()
                .filter(|step| *step != usual)
                .collect();
            assert_eq!(other, [usual + 1], "{name}: {found:?}");
        }
    }

    /// M6.813: at the disc's own rate the pictures stay where the first one is: when that is less than a millisecond after
    /// one of the disc's times, rounded ones were left out and shown twice all along. Elsewhere, and where the times are
    /// whole milliseconds (25 frames a second) or the disc has another standard's rate, nothing was wrong.
    #[test]
    fn a_rounded_rate_of_the_disc_s_own_matters_only_at_its_edge() {
        let dir = TempDir::new("frame-grid-own").unwrap();
        let edge = file(dir.path(), "edge.mkv", |index| rounded(index, NTSC, 34.0));
        assert!(times_are_rounded(&edge, NTSC) && times_are_rounded(&edge, FILM));
        assert!(!times_are_rounded(&edge, (25, 1)) && !times_are_rounded(&edge, (50, 1)));
        let source = Source::open(&edge).unwrap().on_a_disc_of(NTSC);
        assert_eq!(steps_of(&source, NTSC, 150)[2..], [1; 147]);

        let cases: [(&str, fn(usize) -> i16); 3] = [
            ("start", |index| rounded(index, NTSC, 0.0)),
            ("middle", |index| rounded(index, NTSC, 20.0)),
            ("25", |index| rounded(index, (25, 1), 34.0)),
        ];
        for (name, shown) in cases {
            let path = file(dir.path(), &format!("{name}.mkv"), shown);
            assert!(!times_are_rounded(&path, NTSC), "{name}");
            assert!(!times_are_rounded(&path, (25, 1)), "{name}");
        }
        assert!(!times_are_rounded(&dir.path().join("missing.mkv"), NTSC));
    }

    /// M6.813: what is made for a DVD and for a Blu-ray has the pictures [`Source::on_a_disc_of`] gives.
    #[test]
    fn the_conversions_leave_out_one_picture() {
        let dir = TempDir::new("frame-grid-discs").unwrap();
        let input = file(dir.path(), "30.mkv", |index| rounded(index, (30, 1), 35.4));
        let (dvd, sound) = (dir.path().join("dvd.m2v"), dir.path().join("dvd.wav"));
        let options = TranscodeOptions {
            quality: 1,
            ..TranscodeOptions::default()
        };
        let _ = transcode(&input, &dvd, &sound, &options, &mut |_| {}).unwrap();
        let options = HdOptions {
            width: 1280,
            height: 720,
            fps_num: FILM.0,
            fps_den: FILM.1,
            target_kbps: 8000,
            max_kbps: 10_000,
            codec: HdCodec::Mpeg2,
            quality: 1,
            rendering: crate::Rendering::default(),
            mode: crate::RateMode::Vbr,
            interlaced: false,
            wide: false,
        };
        let (hd, index) = (dir.path().join("hd.m2v"), dir.path().join("hd.idx"));
        let input = file(dir.path(), "24.mkv", |index| rounded(index, (24, 1), 44.4));
        let _ = transcode_h264(&input, &hd, &index, &options, &mut |_| {}).unwrap();
        for (made, rate) in [(&dvd, NTSC), (&hd, FILM)] {
            let reader = FrameReader::open(made).unwrap();
            let levels: Vec<u8> = (3..80)
                .map(|frame| {
                    let seconds = (f64::from(frame) + 0.5) * f64::from(rate.1) / f64::from(rate.0);
                    middle(&reader.frame(seconds).unwrap().2)
                })
                .collect();
            let found = steps(&levels);
            let other: Vec<usize> = found.iter().copied().filter(|step| *step != 1).collect();
            assert_eq!(other, [2], "{}: {found:?}", made.display());
        }
    }

    /// When picture `index` of film with 3:2 pulldown is shown, in whole milliseconds: a film DVD's, copied to Matroska.
    fn pulled_down(index: usize) -> i16 {
        rounded((index * 5).div_ceil(2), FAST, 0.0)
    }

    /// M6.814: each picture of a film with 3:2 pulldown is shown once on a disc of its own rate (every second one was
    /// left out, the one before it shown twice); on a disc of 29.97 frames a second for two and three fields, as before.
    #[test]
    fn film_with_pulldown_is_shown_a_picture_at_a_time() {
        let dir = TempDir::new("frame-grid-film").unwrap();
        let path = file(dir.path(), "film.mkv", pulled_down);
        assert!(film_is_pulled_down(&path, FILM) && film_is_pulled_down(&path, (24, 1)));
        assert!(!film_is_pulled_down(&path, NTSC) && !times_are_rounded(&path, NTSC));
        let source = Source::open(&path).unwrap();
        let film = source.clone().on_a_disc_of(FILM);
        assert_eq!(steps_of(&film, FILM, 160), [1; 159]);
        let usual = steps_of(&source, NTSC, 160);
        assert_eq!(steps_of(&source.on_a_disc_of(NTSC), NTSC, 160), usual);
        // For the graphics card's path, in 100 ns: the second picture, at 50 ms, half a field sooner.
        assert_eq!(film.own_time(830_000), 830_000);
        let shown = film.own_time(500_000);
        assert!((shown - 416_583).abs() <= 1, "{shown}");

        let even = file(dir.path(), "even.mkv", |index| rounded(index, FILM, 0.0));
        assert!(!film_is_pulled_down(&even, FILM));
    }

    /// M6.828: the video behind a moving menu, and the ones in its buttons, show the pictures a title does.
    #[test]
    fn the_videos_of_a_menu_show_the_pictures_a_title_does() {
        let dir = TempDir::new("frame-grid-menu").unwrap();
        let input = file(dir.path(), "30.mkv", |index| rounded(index, (30, 1), 37.0));
        let mut behind = MenuVideo::dvd(&input, Standard::Ntsc, false).unwrap();
        let behind: Vec<u8> = (3..150)
            .map(|frame| middle(&behind.frame(frame).unwrap().rgb().unwrap()))
            .collect();
        let times: Vec<f64> = (3..150)
            .map(|frame| f64::from(frame) * f64::from(NTSC.1) / f64::from(NTSC.0))
            .collect();
        let button = FrameReader::open(&input).unwrap().on_a_disc_of(NTSC);
        let button: Vec<u8> = button
            .pictures(&times, (16, 16))
            .into_iter()
            .map(|picture| picture.unwrap().2[0])
            .collect();
        for levels in [behind, button] {
            let found = steps(&levels);
            let other: Vec<usize> = found.iter().copied().filter(|step| *step != 1).collect();
            assert_eq!(other, [2], "{found:?}");
        }

        let film = file(dir.path(), "film.mkv", pulled_down);
        let options = HdOptions {
            width: 1280,
            height: 720,
            fps_num: FILM.0,
            fps_den: FILM.1,
            target_kbps: 8000,
            max_kbps: 10_000,
            codec: HdCodec::H264,
            quality: 1,
            rendering: crate::Rendering::default(),
            mode: crate::RateMode::Vbr,
            interlaced: false,
            wide: true,
        };
        let mut behind = MenuVideo::hd(&film, &options).unwrap();
        let levels: Vec<u8> = (0..160)
            .map(|frame| behind.frame(frame).unwrap().rgb().unwrap()[(360 * 1280 + 640) * 3])
            .collect();
        assert_eq!(steps(&levels), [1; 159]);
    }

    /// A rate is told by 90 pictures or more, all within a rounding of where they would be evenly spaced.
    #[test]
    fn a_rate_is_told_by_the_rounded_times() {
        let ticks = |frames: usize, times: fn(usize) -> i16| {
            let times: Vec<i64> = (0..frames)
                .map(|index| i64::from(times(index)) * TICKS_PER_SECOND / 1000)
                .collect();
            spaced(&times).map(|known| (known.rate.num, known.rate.den))
        };
        assert_eq!(
            ticks(90, |index| rounded(index, (60, 1), 5.0)),
            Some((60, 1))
        );
        assert_eq!(
            ticks(90, |index| rounded(index, FAST, 5.0)),
            Some((60_000, 1001))
        );
        assert_eq!(
            ticks(90, |index| rounded(index, FILM, 5.0)),
            Some((24_000, 1001))
        );
        assert_eq!(ticks(89, |index| rounded(index, (60, 1), 5.0)), None);
        assert_eq!(ticks(120, |index| rounded(index, (25, 1), 5.0)), None);
        // Pictures that come nine milliseconds later from one on.
        assert_eq!(
            ticks(120, |index| rounded(index, (30, 1), 5.0)
                + i16::from(index > 60) * 9),
            None
        );
    }

    /// Far from its pictures' times the grid leaves a time as it is, and never moves one by more than two milliseconds.
    #[test]
    fn a_time_is_moved_by_two_milliseconds_at_most() {
        let frame = TICKS_PER_SECOND / 30;
        let grid = Grid {
            start: TICKS_PER_SECOND / 100,
            frame,
        };
        let millisecond = TICKS_PER_SECOND / 1000;
        for step in -200..2000 {
            let time = step * millisecond / 10;
            let asked = grid.asked(Tick(time)).0;
            assert!((asked - time).abs() <= 2 * millisecond, "{time}: {asked}");
        }
        let middle = Tick(grid.start + frame * 7 / 2);
        assert_eq!(grid.asked(middle), middle);
        for odd in [i64::MIN, -1, i64::MAX] {
            assert!(
                (grid.asked(Tick(odd)).0 as i128 - i128::from(odd)).abs()
                    <= i128::from(2 * millisecond)
            );
            let _ = grid.own_time(odd);
        }
        // In 100 ns: 43.3 ms, rounded to 43.
        assert_eq!(grid.own_time(430_000), 433_333);
        assert_eq!(grid.own_time(500_000), 500_000);
    }
}
