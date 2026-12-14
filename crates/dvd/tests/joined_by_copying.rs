//! M6.1055: MPEG-2 joined by copying (ffmpeg's `concat`) goes on a DVD as it is, one picture after the other, though each
//! recording starts a little later than the last picture of the one before it has been shown, or on that picture: the
//! sound beside it was played at the file's own times, 77 ms late after twelve joints, and 0.4 s early where the
//! recordings overlapped. It is moved with its pictures, whether it goes on as it is or is converted. And where the
//! recording was paused while its clock ran on, the sound after that came as late as the pause was long.
//!
//! M6.1082: and everything that is at the file's times, as the timeline and the monitor have them (chapters, subtitles, the
//! end of the title), was off by as much. The last picture before such a place is shown for longer, or there is one less.
//!
//! M6.1104: Dolby Digital goes on as it is over a pause, too, with silent frames for as long as it lasts: it was converted.
//! ffmpeg makes the recordings (skipped without it).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

use disccraft_dvd::{TitleAudio, TitleStreams, load_title_streams, with_clip_sounds};
use disccraft_project::{ClipTrim, DiscKind, Project};
use disccraft_test_support::{TempDir, ffmpeg};

/// Pictures of a recording, and recordings.
const PICTURES: usize = 60;
const RECORDINGS: usize = 8;
/// The picture of each recording a tone starts with, and three white pictures.
const TONE: usize = 30;

fn seconds(pictures: usize) -> f64 {
    pictures as f64 * 1001.0 / 30_000.0
}

fn run(ffmpeg: &Path, args: &[&str]) {
    let status = Command::new(ffmpeg)
        .args(["-v", "fatal", "-y"])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "{args:?}");
}

/// [`RECORDINGS`] copies of a recording with sound of `codec`, joined by copying: each starts `apart` (seconds) after the
/// last picture of the one before has been shown, or `None` where its sound has ended, when that is later.
fn joined(ffmpeg: &Path, dir: &Path, codec: &str, apart: Option<f64>) -> PathBuf {
    let one = dir.join(format!("{codec}.mpg"));
    let length = seconds(PICTURES);
    if !one.exists() {
        let (from, to) = (seconds(TONE), seconds(TONE) + 0.1);
        let tone = format!("if(between(t,{from},{to}),0.5*sin(2*PI*1000*t),0)");
        let sound = format!("aevalsrc='{tone}|{tone}':s=48000:d={length}");
        let white = format!(
            "drawbox=t=fill:c=white:enable='between(n,{TONE},{})'",
            TONE + 2
        );
        let picture = format!("testsrc2=s=720x480:r=30000/1001:d={length},{white}");
        let inputs = ["-f", "lavfi", "-i", &picture, "-f", "lavfi", "-i", &sound];
        let video = "-c:v mpeg2video -pix_fmt yuv420p -aspect 4:3 -b:v 4M -maxrate 8M -bufsize 1835k -g 15 -bf 2 -flags +cgop -sc_threshold 1000000000";
        let rate = if codec == "dca" { "768k" } else { "192k" };
        let sound = ["-c:a", codec, "-strict", "-2", "-b:a", rate, "-f", "dvd"];
        let out = [one.to_str().unwrap()];
        let video: Vec<&str> = video.split(' ').collect();
        run(ffmpeg, &[&inputs[..], &video, &sound, &out].concat());
    }
    let name = apart.map_or("next".to_string(), |apart| format!("{apart:.3}"));
    let list = dir.join(format!("{codec}-{name}.txt"));
    let duration = apart.map_or(String::new(), |apart| {
        format!("duration {:.6}\n", length + apart)
    });
    let entry = format!("file '{codec}.mpg'\n{duration}");
    std::fs::write(&list, entry.repeat(RECORDINGS)).unwrap();
    let joined = dir.join(format!("{codec}-{name}.mpg"));
    let list = ["-f", "concat", "-safe", "0", "-i", list.to_str().unwrap()];
    let copy = ["-map", "0:v", "-map", "0:a", "-c", "copy", "-f", "dvd"];
    run(
        ffmpeg,
        &[&list[..], &copy, &[joined.to_str().unwrap()]].concat(),
    );
    joined
}

/// The one title of `project`.
fn title(project: &Project, dir: &Path) -> TitleStreams {
    let mut titles = load_title_streams(project, &dir.join("cache"), &mut |_, _| {}).unwrap();
    titles.remove(0)
}

/// The numbers of the pictures of `title` at which white ones start.
fn white(ffmpeg: &Path, title: &TitleStreams, dir: &Path) -> Vec<usize> {
    let (coded, samples) = (dir.join("title.m2v"), dir.join("title.grey"));
    let data = &title.video_data;
    std::fs::write(&coded, data.bytes(0..data.len()).unwrap()).unwrap();
    let (from, to) = (coded.to_str().unwrap(), samples.to_str().unwrap());
    let small = "-vf scale=8:8 -pix_fmt gray -fps_mode passthrough -f rawvideo";
    let small: Vec<&str> = small.split(' ').collect();
    run(ffmpeg, &[&["-i", from][..], &small, &[to]].concat());
    let pictures = std::fs::read(&samples).unwrap();
    let pictures = pictures.as_chunks::<64>().0;
    assert_eq!(pictures.len(), title.video.pictures.len());
    let is_white = |at: usize| pictures[at].iter().all(|sample| *sample > 220);
    (1..pictures.len())
        .filter(|at| is_white(*at) && !is_white(at - 1))
        .collect()
}

/// When the tones of `title` start, in seconds from its first picture.
fn tones(ffmpeg: &Path, title: &TitleStreams, dir: &Path) -> Vec<f64> {
    let (first, data, name) = match &title.audio[0] {
        TitleAudio::Ac3 { stream, data, .. } => (stream.frames[0].pts, data, "sound.ac3"),
        TitleAudio::Dts { stream, data, .. } => (stream.frames[0].pts, data, "sound.dts"),
        other => panic!("{other:?}"),
    };
    let (coded, samples) = (dir.join(name), dir.join("sound.pcm"));
    std::fs::write(&coded, data.bytes(0..data.len()).unwrap()).unwrap();
    let (from, to) = (coded.to_str().unwrap(), samples.to_str().unwrap());
    let pcm = ["-ac", "1", "-ar", "48000", "-f", "s16le"];
    run(ffmpeg, &[&["-i", from][..], &pcm, &[to]].concat());
    let start = (first - title.first_pts) as f64 / 27_000_000.0;
    let mut found: Vec<f64> = Vec::new();
    for (at, sample) in std::fs::read(&samples)
        .unwrap()
        .as_chunks::<2>()
        .0
        .iter()
        .enumerate()
    {
        let time = start + at as f64 / 48_000.0;
        let is_loud = i16::from_le_bytes(*sample).unsigned_abs() > 4_000;
        if is_loud && found.last().is_none_or(|last| time > last + 0.5) {
            found.push(time);
        }
    }
    found
}

/// Whether every Dolby Digital frame of `title` is one of the recording `one`'s, or the silent one of its form.
fn is_not_converted(ffmpeg: &Path, title: &TitleStreams, one: &Path, dir: &Path) -> bool {
    let TitleAudio::Ac3 { stream, data, .. } = &title.audio[0] else {
        return false;
    };
    let own = dir.join("own.ac3");
    let (from, to) = (one.to_str().unwrap(), own.to_str().unwrap());
    run(ffmpeg, &["-i", from, "-map", "0:a", "-c", "copy", to]);
    let own = std::fs::read(&own).unwrap();
    let silent = disccraft_ac3enc::silent_frame(2, false, 192).unwrap();
    let data = data.bytes(0..data.len()).unwrap();
    let mut frames = stream
        .frames
        .iter()
        .map(|frame| &data[frame.offset..frame.offset + frame.len]);
    frames.all(|frame| frame == silent || own.chunks_exact(silent.len()).any(|own| own == frame))
}

/// Whether the monitor shows a white picture of the video at `time`.
fn monitor_is_white(monitor: &disccraft_transcode::FrameReader, time: f64) -> bool {
    let (_, _, picture) = monitor.frame(time).unwrap();
    picture.iter().step_by(101).all(|sample| *sample > 220)
}

#[test]
fn joined_recordings_are_on_the_disc_as_the_timeline_has_them() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("joined-by-copying").unwrap();
    // (M6.1070: DTS goes on a disc as it is, and a standard-definition Blu-ray has the same pictures.)
    let (dvd, blu_ray) = (DiscKind::Dvd, DiscKind::BluRay);
    let kinds = [("ac3", dvd), ("ac3", blu_ray), ("mp2", dvd)];
    for (codec, kind) in kinds.into_iter().chain([("dca", dvd), ("dca", blu_ray)]) {
        // (A picture is 33 ms long.)
        for apart in [None, Some(-seconds(1)), Some(0.02), Some(2.0)] {
            let case = format!("{codec}, {kind:?}, {apart:?} apart");
            let mut project = Project::default();
            project.settings.kind = kind;
            let file = joined(&ffmpeg, &dir, codec, apart);
            let video = project.add_asset(&file).unwrap();
            let timeline = project.add_timeline(video, None).unwrap();
            assert!(disccraft_dvd::asset_goes_as_is(&project, video));
            let whole = title(&with_clip_sounds(&project), &dir);
            let starts = white(&ffmpeg, &whole, &dir);
            assert_eq!(starts.len(), RECORDINGS, "{case}: {starts:?}");

            if codec == "ac3" {
                let one = dir.join("ac3.mpg");
                assert!(is_not_converted(&ffmpeg, &whole, &one, &dir), "{case}");
            }

            // Each picture is there when the monitor shows it, and the title is as long as the timeline. (Whatever the
            // sound is.)
            let monitor = disccraft_transcode::FrameReader::open(&file).unwrap();
            for start in starts.iter().filter(|_| codec == "ac3") {
                let is_white = |pictures: f64| {
                    let time = seconds(*start) + pictures * seconds(1);
                    monitor_is_white(&monitor, time)
                };
                assert!(!is_white(-1.5) && is_white(1.5), "{case}: {starts:?}");
            }
            let length = seconds(whole.video.pictures.len());
            let due = match apart {
                // (Its length is said by the count of its pictures.)
                Some(apart) if apart < 0.0 => seconds(RECORDINGS * (PICTURES - 1) + 1),
                _ => monitor.duration_seconds(),
            };
            assert!(
                (length - due).abs() < 2.0 * seconds(1),
                "{case}: {length}, {due}"
            );

            for first in [0, 3] {
                let mut start = 0;
                if first > 0 {
                    start = starts[first] - TONE;
                    project.timeline_mut(timeline).unwrap().video_trims = vec![ClipTrim {
                        start: u32::try_from(start).unwrap(),
                        end: None,
                    }];
                }
                let part = title(&with_clip_sounds(&project), &dir);
                assert_eq!(
                    part.video.pictures.len() + start,
                    whole.video.pictures.len()
                );
                let found = tones(&ffmpeg, &part, &dir);
                assert_eq!(found.len(), RECORDINGS - first, "{case}: {found:?}");
                for (white, heard) in starts[first..].iter().zip(&found) {
                    let due = seconds(white - start);
                    // Half a frame of Dolby Digital (a third of that of DTS), what is not told from a wrong time, and the decoder's 5 ms.
                    assert!(
                        (heard - due).abs() < 0.016 + 0.005 + 0.006,
                        "{case}, from {first}: {heard} instead of {due}: {found:?}"
                    );
                }
            }
        }
    }
}
