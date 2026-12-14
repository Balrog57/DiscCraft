//! M6.932: the pictures of a clip that goes on a Blu-ray as it is, with their bytes: how fast they have to be sent, a
//! player's buffer making up for a short peak and not for a long one, is told by them. (A file's headers say its highest
//! rate at the most, and mostly more than it ever has.)

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use craft_media::ReadSeekSource;
use craft_media::mpegts::{Codec, Kind};
use craft_media::{isobmff, matroska};
use disccraft_project::ClipTrim;
use disccraft_transcode::hd::AccessUnit;

/// The pictures of a file's video.
#[derive(Debug, Clone, PartialEq)]
struct Pictures {
    mpeg2: bool,
    /// In the order they are decoded in, each a picture's time after the one before, timed from the first one shown.
    units: Vec<AccessUnit>,
    /// A picture's time (90 kHz).
    frame: f64,
    /// The file is shown from its first picture on.
    from_first: bool,
}

impl Pictures {
    /// Pictures shown at `times`, `second` of them a second, with their bytes and whether a player can start with them.
    fn new(mpeg2: bool, second: f64, times: &[(i64, u32, bool)]) -> Option<Self> {
        let first = times.iter().map(|(time, ..)| *time).min()?;
        // `as` saturates.
        let shown = |time: i64| (time.saturating_sub(first) as f64 * 90_000.0 / second) as i64;
        let last = times.iter().map(|(time, ..)| shown(*time)).max()?;
        let between = times
            .len()
            .checked_sub(1)
            .filter(|_| second > 0.0 && last > 0)?;
        let frame = last as f64 / between as f64;
        let unit = |(at, &(time, len, keyframe)): (usize, &(i64, u32, bool))| AccessUnit {
            offset: 0,
            len,
            pts: shown(time),
            dts: (at as f64 * frame).round() as i64,
            keyframe,
        };
        Some(Self {
            mpeg2,
            units: times.iter().enumerate().map(unit).collect(),
            frame,
            from_first: true,
        })
    }

    /// Whether each has a frame of its own at `rate`: H.264 in which two share one (files joined carelessly) is converted.
    fn apart(&self, rate: (u32, u32)) -> bool {
        let second = f64::from(rate.0) / f64::from(rate.1.max(1)) / 90_000.0;
        // `as` saturates.
        let frames = self.units.iter();
        let mut frames: Vec<i64> = frames
            .map(|unit| (unit.pts as f64 * second).round() as i64)
            .collect();
        frames.sort_unstable();
        frames.array_windows().all(|[one, next]| one < next)
    }

    /// The part `trim` (frames of `rate`) of them; `None` when it cannot be cut there, and is converted. A title can start
    /// with the pictures that `starts` is said of.
    fn part(
        &self,
        trim: ClipTrim,
        rate: (u32, u32),
        starts: &dyn Fn(usize) -> bool,
    ) -> Option<Own> {
        let own = |sure: bool, units: &[AccessUnit]| {
            let decoded = |at: usize| (at as f64 * self.frame).round() as u64;
            let pictures = units.iter().enumerate();
            Own {
                mpeg2: self.mpeg2,
                sure: sure && self.from_first,
                pictures: pictures.map(|(at, unit)| (decoded(at), unit.len)).collect(),
            }
        };
        if trim == ClipTrim::default() {
            return Some(own(self.mpeg2 || starts(0), &self.units));
        }
        if let Some(kept) = crate::h264_cut::trimmed_units(&self.units, 0, trim, rate) {
            let first = kept.indices.first().copied().unwrap_or_default();
            let starts = self.mpeg2 || starts(first);
            return Some(own(starts && kept.led.is_none(), &kept.units));
        }
        if self.mpeg2 {
            return None;
        }
        // The pictures that open a group are not all known before the file is read through.
        let second = f64::from(rate.0.max(1)) / f64::from(rate.1.max(1)) / 90_000.0;
        let (from, to) = (i64::from(trim.start), trim.end.map_or(i64::MAX, i64::from));
        let within =
            |unit: &&AccessUnit| (from..to).contains(&((unit.pts as f64 * second).round() as i64));
        let units: Vec<AccessUnit> = self.units.iter().filter(within).cloned().collect();
        Some(own(false, &units))
    }
}

/// What a clip plays of a video that goes on the disc as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Own {
    pub(super) mpeg2: bool,
    /// That it does is certain, and these are its pictures: none beside them is encoded, nor is the clip.
    pub(super) sure: bool,
    /// When each is decoded (90 kHz after the first one), and its bytes.
    pub(super) pictures: Vec<(u64, u32)>,
}

/// What a clip of `path`, whose video fits a disc of `fps` frames a second, plays of it as it is when it is trimmed to
/// `trim` (frames of `rate`); `None` when it cannot be cut there, or the file does not tell.
pub(super) fn own(path: &Path, trim: ClipTrim, rate: (u32, u32), fps: (u32, u32)) -> Option<Own> {
    let found = pictures(path)?;
    let own = found.part(trim, rate, &|first| starts(path, &found, first))?;
    Some(Own {
        sure: own.sure && (own.mpeg2 || found.apart(fps)),
        ..own
    })
}

/// Whether a title can start with the picture `first` of the H.264 of `path`, when that is easily told. (M6.1059: the
/// file's own first one too: one cut out of another by copying can start with an I picture that is no IDR picture, which
/// the build may have to convert the file for.)
fn starts(path: &Path, found: &Pictures, first: usize) -> bool {
    if let Some((_, read)) = crate::demux::ts_h264_units(path) {
        let shown: Vec<i64> = found.units.iter().map(|unit| unit.pts).collect();
        return disccraft_transcode::h264_in_point::in_point(first, &shown, &*read).is_some();
    }
    // (An MP4 or Matroska file's: an IDR picture.)
    let place = if crate::demux_mkv::is_matroska(path) {
        matroska_video(path).and_then(|(file, track)| {
            let sample = file.tracks.get(track)?.samples.get(first)?;
            Some((sample.offset, sample.size))
        })
    } else {
        mp4_video(path).and_then(|(file, track)| {
            let sample = file.tracks.get(track)?.samples.get(first)?;
            Some((sample.offset, sample.size))
        })
    };
    let read = || {
        let (offset, size) = place?;
        let mut file = fs::File::open(path).ok()?;
        let _ = file.seek(SeekFrom::Start(offset)).ok()?;
        let mut bytes = Vec::new();
        let _ = file.take(size.into()).read_to_end(&mut bytes).ok()?;
        let nals = crate::demux_mkv::nals(&bytes, 4)?;
        let mut kinds = nals.into_iter().map(crate::demux_mkv::nal_type);
        kinds.find(|kind| matches!(kind, 1..=5))
    };
    read() == Some(5)
}

/// The pictures of the video of `path`, found once (an elementary stream is read through for them; the others have an
/// index).
fn pictures(path: &Path) -> Option<Arc<Pictures>> {
    type Known = Mutex<HashMap<(PathBuf, u64, Option<SystemTime>), Option<Arc<Pictures>>>>;
    static KNOWN: OnceLock<Known> = OnceLock::new();
    let metadata = fs::metadata(path).ok()?;
    let key = (path.to_path_buf(), metadata.len(), metadata.modified().ok());
    let known = KNOWN.get_or_init(Mutex::default);
    if let Some(found) = known.lock().ok()?.get(&key) {
        return found.clone();
    }
    let found = if crate::demux_mkv::is_matroska(path) {
        of_matroska(path)
    } else if crate::demux_mp4::is_mp4(path) {
        of_mp4(path)
    } else {
        of_transport_stream(path).or_else(|| of_mpeg2_stream(path))
    };
    let found = found.map(Arc::new);
    let _ = known.lock().ok()?.insert(key, found.clone());
    found
}

fn of_transport_stream(path: &Path) -> Option<Pictures> {
    let (source, file) = disccraft_transcode::ts_index::open(path)?;
    let of = |wanted: Codec| file.find(Kind::Video, |codec| *codec == wanted);
    let (stream, mpeg2) = match of(Codec::H264) {
        Some(stream) => (stream, false),
        None => (of(Codec::Mpeg2Video)?, true),
    };
    let frames = disccraft_transcode::coded_frames(&source, &file, stream);
    let times = frames
        .iter()
        .map(|frame| Some((frame.pts?, frame.size, frame.key)));
    let found = Pictures::new(mpeg2, 90_000.0, &times.collect::<Option<Vec<_>>>()?)?;
    // (Recordings one after another, or one that starts in a group of pictures, are opened and joined.)
    let whole = disccraft_transcode::ts_index::joints(path).is_empty();
    let first = found.units.first();
    Some(Pictures {
        from_first: whole && first.is_some_and(|first| first.keyframe && first.pts == 0),
        ..found
    })
}

fn of_mpeg2_stream(path: &Path) -> Option<Pictures> {
    let file = std::io::BufReader::new(fs::File::open(path).ok()?);
    let video = disccraft_psmux::es::parse_video_reader(file, 0).ok()?;
    let times = video.pictures.iter().map(|picture| {
        let key = picture.kind == disccraft_psmux::es::PictureType::I;
        Some((picture.pts, u32::try_from(picture.len).ok()?, key))
    });
    Pictures::new(true, 27_000_000.0, &times.collect::<Option<Vec<_>>>()?)
}

/// An MP4 or QuickTime file's index, and which of its tracks is the video.
fn mp4_video(path: &Path) -> Option<(isobmff::Mp4File, usize)> {
    let source = ReadSeekSource::new(fs::File::open(path).ok()?).ok()?;
    let file = isobmff::open(&source).ok()?;
    let track = file.track_of_kind(isobmff::TrackKind::Video)?;
    Some((file, track))
}

fn of_mp4(path: &Path) -> Option<Pictures> {
    let (file, track) = mp4_video(path)?;
    let track = file.tracks.get(track)?;
    let times = track.samples.iter();
    let times: Vec<_> = times
        .map(|sample| (sample.pts, sample.size, sample.is_sync))
        .collect();
    let first = times.iter().map(|(time, ..)| *time).min()?;
    let mut edits = track.edits.iter().filter(|edit| edit.media_time >= 0);
    Some(Pictures {
        from_first: edits.all(|edit| edit.media_time <= first),
        ..Pictures::new(false, f64::from(track.timescale), &times)?
    })
}

/// A Matroska file's index, and which of its tracks is the video.
fn matroska_video(path: &Path) -> Option<(matroska::MkvFile, usize)> {
    let options = matroska::OpenOptions {
        index: true,
        verify_crc: false,
        index_limit: None,
    };
    let source = ReadSeekSource::new(fs::File::open(path).ok()?).ok()?;
    let file = matroska::open_with(source, &options).ok()?;
    let track = file.track_of_kind(matroska::TrackKind::Video)?;
    Some((file, track))
}

fn of_matroska(path: &Path) -> Option<Pictures> {
    let (file, track) = matroska_video(path)?;
    let track = file.tracks.get(track)?;
    let (num, den) = track.timebase;
    let times = track.samples.iter();
    let times: Vec<_> = times
        .map(|sample| (sample.pts, sample.size, sample.keyframe))
        .collect();
    Pictures::new(false, den as f64 / num as f64, &times)
}

#[cfg(test)]
mod tests {
    use super::{Own, Pictures};
    use disccraft_project::ClipTrim;

    const NTSC: (u32, u32) = (30_000, 1001);

    /// Pictures of 29.97 a second with these bytes, every fifth a key picture.
    fn video(mpeg2: bool, sizes: impl IntoIterator<Item = u32>) -> Pictures {
        let times = sizes.into_iter().enumerate();
        let times: Vec<_> = times
            .map(|(at, bytes)| (9 + at as i64 * 3003, bytes, at % 5 == 0))
            .collect();
        Pictures::new(mpeg2, 90_000.0, &times).unwrap()
    }

    fn part(video: &Pictures, start: u32, end: Option<u32>, starts: bool) -> Option<Own> {
        video.part(ClipTrim { start, end }, NTSC, &|_| starts)
    }

    /// M6.1031: what a clip plays is what the build leaves of it: cut at key pictures, the rest converted.
    #[test]
    fn a_clip_is_cut_as_the_build_cuts_it() {
        let own = |sure, sizes: std::ops::Range<u32>, mpeg2| {
            let times = sizes.enumerate();
            Some(Own {
                mpeg2,
                sure,
                pictures: times.map(|(at, bytes)| (at as u64 * 3003, bytes)).collect(),
            })
        };
        let mpeg2 = video(true, 100..120);
        assert_eq!(part(&mpeg2, 0, None, false), own(true, 100..120, true));
        assert_eq!(part(&mpeg2, 5, Some(15), false), own(true, 105..115, true));
        assert_eq!(part(&mpeg2, 6, Some(15), false), None);
        assert_eq!(part(&mpeg2, 5, Some(14), false), None);
        // A title cannot start with every key picture of H.264, and not all that open a group are known.
        let h264 = video(false, 100..120);
        assert_eq!(part(&h264, 5, Some(15), true), own(true, 105..115, false));
        assert_eq!(part(&h264, 5, Some(15), false), own(false, 105..115, false));
        assert_eq!(part(&h264, 0, Some(15), true), own(true, 100..115, false));
        assert_eq!(part(&h264, 0, Some(15), false), own(false, 100..115, false));
        assert_eq!(part(&h264, 0, None, true), own(true, 100..120, false));
        assert_eq!(part(&h264, 0, None, false), own(false, 100..120, false));
        assert_eq!(part(&h264, 6, Some(14), true), own(false, 106..114, false));
        // At fewer frames a second two of its pictures share one.
        assert!(video(false, 100..120).apart(NTSC));
        assert!(!video(false, 100..120).apart((24_000, 1001)));
        // A file that hides its first pictures.
        let hidden = Pictures {
            from_first: false,
            ..h264
        };
        assert_eq!(part(&hidden, 0, None, true), own(false, 100..120, false));
    }

    /// M6.1059: a file cut out of another one by copying, which starts with an I picture that is no IDR picture: whether it
    /// goes on the disc as it is, the build tells. Needs ffmpeg with libx264.
    #[test]
    fn a_file_that_starts_in_the_middle_of_another_is_not_judged_before_the_build() {
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("ffmpeg not found; skipping");
            return;
        };
        let dir = disccraft_test_support::TempDir::new("as-it-is-cut").unwrap();
        let run = |args: &[&str]| {
            let mut ffmpeg = std::process::Command::new(&ffmpeg);
            let ffmpeg = ffmpeg.current_dir(&*dir).args(["-v", "error", "-y"]);
            ffmpeg.args(args).status().is_ok_and(|done| done.success())
        };
        let picture = "testsrc2=size=1280x720:rate=24000/1001:duration=4";
        let groups = "keyint=12:min-keyint=12:scenecut=0:open-gop=1:bframes=2";
        let coded = ["-c:v", "libx264", "-x264-params", groups, "whole.mkv"];
        if !run(&[&["-f", "lavfi", "-i", picture][..], &coded].concat()) {
            eprintln!("ffmpeg has no libx264; skipping");
            return;
        }
        let rate = (24_000, 1001);
        let sure = |name: &str| {
            let own = super::own(&dir.join(name), ClipTrim::default(), rate, rate);
            own.map(|own| (own.sure, own.pictures.len()))
        };
        for name in ["whole", "cut"] {
            let (from, to) = (format!("{name}.mkv"), format!("{name}.mp4"));
            if name == "cut" {
                let cut = ["-ss", "2.1", "-i", "whole.mkv", "-c", "copy", &from];
                assert!(run(&cut));
            }
            assert!(run(&["-i", &from, "-c", "copy", &to]));
        }
        for name in ["whole.mkv", "whole.mp4"] {
            assert_eq!(sure(name), Some((true, 96)), "{name}");
        }
        for name in ["cut.mkv", "cut.mp4"] {
            let (sure, pictures) = sure(name).unwrap();
            assert!(!sure && pictures < 96, "{name}: {sure}, {pictures}");
        }
    }

    #[test]
    fn odd_files_say_nothing() {
        assert_eq!(Pictures::new(true, 90_000.0, &[]), None);
        assert_eq!(
            Pictures::new(true, 0.0, &[(0, 1, true), (9, 1, true)]),
            None
        );
        assert_eq!(
            Pictures::new(true, f64::NAN, &[(0, 1, true), (9, 1, true)]),
            None
        );
        assert_eq!(Pictures::new(true, 1.0, &[(5, 9, true); 4]), None);
        let odd = [
            (i64::MIN, u32::MAX, true),
            (i64::MAX, u32::MAX, true),
            (0, 0, false),
        ];
        let odd = Pictures::new(false, 1.0, &odd).unwrap();
        for (start, end) in [
            (0, None),
            (1, None),
            (0, Some(1)),
            (u32::MAX, Some(u32::MAX)),
        ] {
            let _ = part(&odd, start, end, true);
        }
    }
}
