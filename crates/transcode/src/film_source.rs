//! M6.883: whether a video is film: progressive pictures, some 24 of them a second and evenly spaced. An NTSC DVD shows
//! such a video by 3:2 pulldown, as the films of a shop do: 24 pictures a second that the player shows for two and three
//! fields in turn. Made into 29.97 pictures a second instead, every fourth one is there twice: the motion stops for a
//! moment six times a second, also on a player and a television that could show the film's own pictures.

use std::fs;
use std::path::Path;

use craft_media::ReadSeekSource;
use craft_media::isobmff;
use craft_media::matroska::{self, Demuxer, OpenOptions};

use crate::FieldType;
use crate::source::Source;

/// The slowest and the fastest rate taken for film's, pictures a second (23.976 and 24, and what a file that rounds its
/// times says of them).
const RATES: std::ops::RangeInclusive<f64> = 23.9..=24.1;
/// How long a picture of film is shown at least and at most, nanoseconds: 41.7 ms, and what rounding its times makes of
/// it (25 pictures a second are at 40 ms, so the rate above has to agree; 29.97 are at 33.4 and 59.94 at 16.7).
const SHOWN: std::ops::RangeInclusive<i64> = 36_700_000..=46_700_000;
/// The places in a Matroska file where the times of its pictures are read, in fifths of its length.
const PLACES: std::ops::Range<i64> = 0..5;
/// How many pictures are read at each, and how many of the last ones are left out (pictures shown before them may come
/// after them in the file).
const PICTURES: usize = 48;
const UNSETTLED: usize = 16;

/// Whether the video at `input` is film: progressive, with 23.976 or 24 pictures a second all along (or MPEG-2 film with
/// 3:2 pulldown). A file whose rate changes, or whose pictures are unevenly spaced, is not. The answer is remembered.
#[must_use]
pub fn is_film(input: &Path) -> bool {
    const FACT: &str = "film source";
    if let Some(known) = crate::media_cache::fact(FACT, input) {
        return known == "1";
    }
    let film = look(input);
    crate::media_cache::remember(FACT, input, if film { "1" } else { "0" });
    film
}

/// M6.955: how many pictures a second the MP4, QuickTime or Matroska file at `input` shows, by their times: a Matroska
/// file that says no rate is read as one of 25. `None` for another kind of file and one of a few pictures. The answer is
/// remembered.
pub(crate) fn rate_by_times(input: &Path) -> Option<f64> {
    const FACT: &str = "rate by times";
    if let Some(known) = crate::media_cache::fact(FACT, input) {
        return known.parse().ok();
    }
    let rate = spaces(input).and_then(|spaces| spaces.rate());
    let found = rate.map_or_else(|| "none".to_owned(), |rate| rate.to_string());
    crate::media_cache::remember(FACT, input, &found);
    rate
}

fn look(input: &Path) -> bool {
    if !matches!(
        crate::field_type(input),
        Some(FieldType::Progressive) | None
    ) {
        return false;
    }
    if crate::film_is_pulled_down(input, (24_000, 1001)) {
        return true;
    }
    if let Some(spaces) = spaces(input) {
        return spaces.are_film_s();
    }
    let Ok(source) = Source::open(input) else {
        return false;
    };
    let rate = source.info().video.as_ref().map(|video| video.frame_rate);
    !source.has_uneven_video_timing() && rate.is_some_and(|rate| RATES.contains(&rate.as_f64()))
}

/// The spaces between the pictures of the Matroska, MP4 or QuickTime file at `path` (some of these files say no rate, or
/// one that not all of their pictures have); `None` for another kind of file and for one that cannot be read.
fn spaces(path: &Path) -> Option<Spaces> {
    let mut head = [0u8; 8];
    std::io::Read::read_exact(&mut fs::File::open(path).ok()?, &mut head).ok()?;
    let source = ReadSeekSource::new(fs::File::open(path).ok()?).ok()?;
    if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        let options = OpenOptions {
            index: false,
            verify_crc: false,
            index_limit: None,
        };
        return matroska_spaces(Demuxer::with_options(source, options).ok()?);
    }
    if !matches!(
        head.get(4..),
        Some(b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip")
    ) {
        return None;
    }
    let file = isobmff::open(&source).ok()?;
    let number = file.track_of_kind(isobmff::TrackKind::Video)?;
    let track = file.tracks.get(number)?;
    let times = track
        .samples
        .iter()
        .filter_map(|sample| crate::file_start::mp4_ns(sample.pts, track.timescale))
        .collect();
    let mut spaces = Spaces::default();
    spaces.add(times);
    Some(spaces)
}

/// [`spaces`] of a Matroska file, by its pictures at a few places in it: to know all of their times, the whole file
/// would have to be read. One without cues is read at its start only (the others would be looked for through the file).
fn matroska_spaces(mut demuxer: Demuxer<ReadSeekSource<fs::File>>) -> Option<Spaces> {
    let track = demuxer.file().track_of_kind(matroska::TrackKind::Video)?;
    let length = demuxer
        .duration_ns()
        .and_then(|length| i64::try_from(length).ok())
        .filter(|_| !demuxer.file().cues.is_empty())
        .unwrap_or(0);
    let mut spaces = Spaces::default();
    for place in PLACES {
        let at = length / PLACES.end * place;
        if place > 0 && (at == 0 || demuxer.seek(track, at).is_err()) {
            break;
        }
        let mut times = Vec::with_capacity(PICTURES);
        while times.len() < PICTURES
            && let Ok(Some(packet)) = demuxer.next_packet()
        {
            if packet.track == track {
                times.push(packet.pts_ns);
            }
        }
        // (At the end of the file they are all there.)
        if times.len() == PICTURES {
            times.sort_unstable();
            times.truncate(PICTURES - UNSETTLED);
        }
        spaces.add(times);
    }
    Some(spaces)
}

/// The spaces between the pictures of a file.
#[derive(Debug, Default)]
struct Spaces {
    all: usize,
    odd: usize,
    /// All of them together, nanoseconds.
    time: i64,
}

impl Spaces {
    /// Adds the spaces between the pictures shown at `times` (nanoseconds, in any order).
    fn add(&mut self, mut times: Vec<i64>) {
        times.sort_unstable();
        for pair in times.windows(2) {
            if let [one, next] = pair {
                self.all = self.all.saturating_add(1);
                let space = next.saturating_sub(*one);
                self.time = self.time.saturating_add(space);
                if !SHOWN.contains(&space) {
                    self.odd = self.odd.saturating_add(1);
                }
            }
        }
    }

    /// How many of them there are a second; `None` when they are too few to say.
    fn rate(&self) -> Option<f64> {
        (self.all >= 8 && self.time > 0).then(|| self.all as f64 * 1e9 / self.time as f64)
    }

    /// Whether they are film's, but for one in fifty (where a file was cut and joined), and (within a millisecond, as a
    /// file may round its times) its rate is.
    fn are_film_s(&self) -> bool {
        let length = |rate: f64| self.all as f64 * 1e9 / rate;
        let time = self.time as f64;
        self.all > 0
            && self.odd.saturating_mul(50) <= self.all
            && time > length(*RATES.end()) - 1e6
            && time < length(*RATES.start()) + 1e6
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::{is_film, rate_by_times};
    use crate::test_mkv;
    use disccraft_test_support::TempDir;
    use std::path::{Path, PathBuf};

    const PICTURES: usize = 170;

    /// A Matroska file of still pictures shown at `shown` (whole milliseconds).
    fn file(dir: &Path, name: &str, shown: fn(usize) -> i16) -> PathBuf {
        let path = dir.join(name);
        let bytes = test_mkv::file(&test_mkv::Spec {
            frames: vec![test_mkv::png(&[90; 6]); PICTURES],
            shown,
            sound_ms: 2000,
            cluster_ms: 0,
            duration_ms: f64::from(shown(PICTURES - 1)) + 16.0,
            tail: Vec::new(),
        });
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn rounded(index: usize, num: f64, den: f64) -> i16 {
        (index as f64 * 1000.0 * den / num).round() as i16
    }

    /// M6.955: a Matroska file that says no rate (read as one of 25) is taken for what its pictures' times say: 30 a second
    /// stay whole frames on an NTSC disc, 60 give each field one, 25 go by the fields.
    #[test]
    fn a_rate_is_told_by_the_pictures_times() {
        use crate::stream_fields::FieldsFrom;
        let dir = TempDir::new("film-source-rate").unwrap();
        let cases: [(&str, fn(usize) -> i16, f64, Option<FieldsFrom>); 3] = [
            ("30", |index| rounded(index, 30.0, 1.0), 30.0, None),
            (
                "60",
                |index| rounded(index, 60.0, 1.0),
                60.0,
                Some(FieldsFrom::Frames),
            ),
            (
                "25",
                |index| rounded(index, 25.0, 1.0),
                25.0,
                Some(FieldsFrom::Frames),
            ),
        ];
        for (name, shown, rate, fields) in cases {
            let path = file(dir.path(), &format!("{name}.mkv"), shown);
            for _ in 0..2 {
                let found = rate_by_times(&path).unwrap();
                assert!((found / rate - 1.0).abs() < 0.005, "{name}: {found}");
            }
            let disc = 30_000.0 / 1001.0;
            assert_eq!(FieldsFrom::at(&path, 25.0, disc), fields, "{name}");
        }
        assert_eq!(rate_by_times(&dir.path().join("missing.mkv")), None);
    }

    /// M6.883: 23.976 and 24 pictures a second are film's, also when a file rounds their times, and so is MPEG-2 film with
    /// 3:2 pulldown; other rates are not, nor a file of film's rate that goes on at another one.
    #[test]
    fn film_is_told_by_its_pictures() {
        let dir = TempDir::new("film-source").unwrap();
        let cases: [(&str, fn(usize) -> i16, bool); 7] = [
            ("23.976", |index| rounded(index, 24_000.0, 1001.0), true),
            ("24", |index| rounded(index, 24.0, 1.0), true),
            (
                "pulled down",
                |index| rounded((index * 5).div_ceil(2), 60_000.0, 1001.0),
                true,
            ),
            ("25", |index| rounded(index, 25.0, 1.0), false),
            ("29.97", |index| rounded(index, 30_000.0, 1001.0), false),
            ("59.94", |index| rounded(index, 60_000.0, 1001.0), false),
            (
                "film, then video",
                |index| {
                    let film = index.min(140);
                    rounded(film, 24_000.0, 1001.0) + rounded(index - film, 30_000.0, 1001.0)
                },
                false,
            ),
        ];
        for (name, shown, film) in cases {
            let path = file(dir.path(), &format!("{name}.mkv"), shown);
            assert_eq!(is_film(&path), film, "{name}");
            assert_eq!(is_film(&path), film, "{name}, remembered");
        }
        assert!(!is_film(&dir.path().join("missing.mkv")));
    }
}
