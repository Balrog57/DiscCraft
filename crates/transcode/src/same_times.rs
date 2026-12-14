//! M6.1071: pictures of a Matroska file that are shown at the same time. Clips joined by copying have them: the next one
//! starts on the last picture of the one before, or so near that the file's milliseconds say the same. The media reader
//! keeps its pictures by their times, and decodes ahead of what is asked for: which of the two it gives depended on what
//! it had decoded by then, so the same title was not the same video when it was converted again. (Its MP4 reader counts
//! the pictures, and what reads a program or transport stream is asked for their numbers.)

use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use craft_media::matroska::{self, OpenOptions, open_with};
use filmcraft_frame::VideoFrame;
use filmcraft_time::{TICKS_PER_SECOND, Tick};

/// The most places of a file where it is looked at. A reader is opened for each.
const MOST: usize = 2000;
/// Of so many pictures at least, one at most shares its time with another: in a file whose fields are stored one by one all
/// of them do, which are no two pictures.
const ONE_OF: usize = 8;

/// Where pictures of a file are shown at the same time, and the one last taken.
pub(crate) struct SameTimes {
    /// From when to when they are shown, in order.
    places: Vec<(Tick, Tick)>,
    last: Mutex<Option<(Tick, Arc<VideoFrame>)>>,
}

impl SameTimes {
    /// Those of the Matroska file at `path`; `None` when there are none, and for every other file. The answer is remembered:
    /// the file is gone through once.
    pub(crate) fn of(path: &Path) -> Option<Self> {
        const FACT: &str = "pictures at the same time";
        let places = match crate::media_cache::fact(FACT, path) {
            Some(known) => read(&known),
            None => {
                let places = places_of(path).unwrap_or_default();
                crate::media_cache::remember(FACT, path, &written(&places));
                places
            }
        };
        (!places.is_empty()).then(|| Self {
            places,
            last: Mutex::new(None),
        })
    }

    /// The picture shown at `time`, when there are two: always the one that `ask`, which asks a reader that has decoded
    /// nothing yet, gives at the time it is told.
    pub(crate) fn picture<E>(
        &self,
        time: Tick,
        ask: impl FnOnce(Tick) -> Result<Arc<VideoFrame>, E>,
    ) -> Option<Result<Arc<VideoFrame>, E>> {
        let number = self.places.partition_point(|(from, _)| *from <= time);
        let (from, until) = *self.places.get(number.checked_sub(1)?)?;
        if time >= until {
            return None;
        }
        let last = || self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let known = last().as_ref().filter(|last| last.0 == from).cloned();
        if let Some((_, picture)) = known {
            return Some(Ok(picture));
        }
        // (Not at its edge, and not years after it where it is the last of the file.)
        let into = (until.0.saturating_sub(from.0) / 2).min(TICKS_PER_SECOND / 50);
        // (Nothing is held meanwhile: the thread may take up another conversion's that asks for it, too. M6.1106)
        let picture = ask(Tick(from.0.saturating_add(into)));
        if let Ok(picture) = &picture {
            *last() = Some((from, picture.clone()));
        }
        Some(picture)
    }
}

/// The places in the Matroska file at `path`, as the media reader counts the time.
fn places_of(path: &Path) -> Option<Vec<(Tick, Tick)>> {
    let mut head = [0u8; 4];
    std::io::Read::read_exact(&mut fs::File::open(path).ok()?, &mut head).ok()?;
    if head != [0x1A, 0x45, 0xDF, 0xA3] {
        return None;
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
    let times = track.samples.iter().map(|sample| {
        let time = crate::file_start::matroska_ns(sample.pts, track.timebase)?;
        let ticks = i128::from(time.checked_sub(start)?) * i128::from(TICKS_PER_SECOND);
        i64::try_from(ticks.div_euclid(1_000_000_000)).ok()
    });
    Some(places(times.collect::<Option<Vec<i64>>>()?))
}

/// Where two or more of pictures shown at `times` (in any order) are shown at the same one: from then until the next one.
fn places(mut times: Vec<i64>) -> Vec<(Tick, Tick)> {
    times.sort_unstable();
    let mut places: Vec<(Tick, Tick)> = Vec::new();
    for group in times.chunk_by(|one, next| one == next) {
        let from = Tick(group.first().copied().unwrap_or_default());
        if let Some((_, until)) = places.last_mut().filter(|last| last.1 == last.0) {
            *until = from;
        }
        if group.len() > 1 {
            places.push((from, from));
        }
    }
    // (The last ones of the file are shown to its end.)
    if let Some((_, until)) = places.last_mut().filter(|last| last.1 == last.0) {
        *until = Tick(i64::MAX);
    }
    if places.len() > MOST || places.len().saturating_mul(ONE_OF) > times.len() {
        return Vec::new();
    }
    places
}

/// `places` as they are remembered.
fn written(places: &[(Tick, Tick)]) -> String {
    let places = places
        .iter()
        .map(|(from, until)| format!("{} {}", from.0, until.0));
    places.collect::<Vec<_>>().join(",")
}

/// The places that [`written`] wrote.
fn read(written: &str) -> Vec<(Tick, Tick)> {
    let place = |place: &str| {
        let (from, until) = place.split_once(' ')?;
        Some((Tick(from.parse().ok()?), Tick(until.parse().ok()?)))
    };
    written.split(',').filter_map(place).collect()
}

#[cfg(test)]
mod tests {
    use super::{SameTimes, places, read, written};
    use crate::source::Source;
    use filmcraft_time::{TICKS_PER_SECOND as SECOND, Tick};
    use std::sync::Mutex;

    #[test]
    fn places_are_where_two_pictures_have_one_time() {
        let mut times: Vec<i64> = (0..20).map(|at| at * 10).collect();
        assert_eq!(places(times.clone()), []);
        times.extend([70, 130, 130]);
        let found = [(70, 80), (130, 140)].map(|(from, until)| (Tick(from), Tick(until)));
        assert_eq!(places(times.clone()), found);
        assert_eq!(read(&written(&found)), found);
        assert_eq!(read(""), []);
        assert_eq!(read("x 1,5 6,7"), [(Tick(5), Tick(6))]);
        times.push(190);
        let last = places(times.clone()).last().copied();
        assert_eq!(last, Some((Tick(190), Tick(i64::MAX))));
        let same = SameTimes {
            places: places(times.clone()),
            last: Mutex::new(None),
        };
        for (time, asked) in [(75, Some(75)), (85, None), (500, Some(190 + SECOND / 50))] {
            let mut told = None;
            let _ = same.picture(Tick(time), |time| {
                told = Some(time.0);
                Err(())
            });
            assert_eq!(told, asked, "{time}");
        }
        // Fields stored one by one.
        times.extend((0..20).map(|at| at * 10));
        assert_eq!(places(times), []);
        assert_eq!(places(Vec::new()), []);
    }

    /// M6.1106: while the picture is read, the thread may take up another conversion's that asks for one of them, too.
    #[test]
    fn one_is_asked_for_while_another_is_read() {
        let (sender, done) = std::sync::mpsc::channel();
        let _ = std::thread::spawn(move || {
            let same = SameTimes {
                places: vec![(Tick(70), Tick(80))],
                last: Mutex::new(None),
            };
            let read = same.picture(Tick(75), |_| {
                let inside = same.picture(Tick(75), |_| Err(1));
                Err(inside.and_then(Result::err).unwrap_or(0))
            });
            let _ = sender.send(read.map(|read| read.map(drop)));
        });
        assert_eq!(
            done.recv_timeout(disccraft_test_support::LONGEST_WAIT),
            Ok(Some(Err(1)))
        );
    }

    /// Clips that ffmpeg joins by copying have such pictures. (That the media reader takes turns with them shows only when it
    /// is slow: `source::tests::two_pictures_of_one_time_do_not_take_turns` is sure of it.) Needs ffmpeg with libx264.
    #[test]
    fn clips_joined_by_copying_have_two_pictures_at_one_time() {
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("ffmpeg not found; skipping");
            return;
        };
        let dir = disccraft_test_support::TempDir::new("same-times").unwrap();
        let run = |args: &[&str]| {
            let mut ffmpeg = std::process::Command::new(&ffmpeg);
            let ffmpeg = ffmpeg.current_dir(&*dir).args(["-v", "error", "-y"]);
            ffmpeg.args(args).status().is_ok_and(|done| done.success())
        };
        for (name, picture) in [("one.ts", "testsrc2"), ("two.ts", "testsrc")] {
            let picture = format!("{picture}=size=320x180:rate=25:duration=2,format=yuv420p");
            let coded = ["-c:v", "libx264", "-bf", "2", "-g", "25", name];
            if !run(&[&["-f", "lavfi", "-i", &picture][..], &coded].concat()) {
                eprintln!("ffmpeg has no libx264; skipping");
                return;
            }
        }
        // The second one starts on the last picture of the first.
        std::fs::write(
            dir.join("list.txt"),
            "file one.ts\nduration 1.96\nfile two.ts\n",
        )
        .unwrap();
        let joined = ["-f", "concat", "-i", "list.txt", "-c", "copy", "joined.mkv"];
        assert!(run(&joined));
        let joined = dir.join("joined.mkv");
        assert_eq!(SameTimes::of(&joined).unwrap().places.len(), 1);
        assert!(SameTimes::of(&dir.join("one.ts")).is_none());

        let picture = |source: &Source, number: i64| {
            let time = Tick(SECOND * (2 * number + 1) / 50);
            crate::picture::rgb_frame_at(source, time).unwrap()
        };
        // Asked for by itself it is read from the key picture there, the second clip's first; in turn, from the first clip.
        let alone = picture(&Source::open_own(&joined).unwrap(), 49);
        let source = Source::open(&joined).unwrap().with_same_times();
        for pass in 0..3 {
            let in_turn: Vec<_> = (40..=50).map(|number| picture(&source, number)).collect();
            let [.., before, there, after] = in_turn.as_slice() else {
                panic!("too few");
            };
            assert!(*there == alone, "pass {pass}");
            assert!(*before != alone && *after != alone);
        }
    }
}
