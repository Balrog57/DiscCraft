//! M6.1055: MPEG-2 joined by copying (ffmpeg's `concat`) goes on a DVD as it is, one picture after the other, though each
//! recording starts a little later than the last picture of the one before it has been shown, or on that picture: the
//! sound beside it was played at the file's own times, 77 ms late after twelve joints, and 0.4 s early where the
//! recordings overlapped. It is moved with its pictures, whether it goes on as it is or is converted. And where the
//! recording was paused while its clock ran on, the sound after that came as late as the pause was long. ffmpeg makes the
//! recordings (skipped without it).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

use disccraft_dvd::{TitleAudio, load_title_streams, with_clip_sounds};
use disccraft_project::{ClipTrim, DiscKind, Project};
use disccraft_test_support::{TempDir, ffmpeg};

/// Pictures of a recording, and recordings.
const PICTURES: usize = 60;
const RECORDINGS: usize = 8;
/// The picture of each recording a tone starts with.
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
        let picture = format!("testsrc2=s=720x480:r=30000/1001:d={length}");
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

/// When the tones of the one title of `project` start, in seconds from its first picture.
fn tones(ffmpeg: &Path, project: &Project, dir: &Path) -> Vec<f64> {
    let title = load_title_streams(project, &dir.join("cache"), &mut |_, _| {})
        .unwrap()
        .remove(0);
    let pictures = title.video.pictures.len();
    assert_eq!(pictures % PICTURES, 0);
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
    assert_eq!(found.len(), pictures / PICTURES, "{found:?}");
    found
}

#[test]
fn the_sound_of_joined_recordings_stays_beside_their_pictures() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("joined-by-copying").unwrap();
    // (M6.1070: DTS goes on a disc as it is, and a standard-definition Blu-ray has the same pictures.)
    let (dvd, blu_ray) = (DiscKind::Dvd, DiscKind::BluRay);
    for (codec, kind) in [("ac3", dvd), ("mp2", dvd), ("dca", dvd), ("dca", blu_ray)] {
        // (A picture is 33 ms long.)
        for apart in [None, Some(-seconds(1)), Some(0.02), Some(2.0)] {
            let mut project = Project::default();
            project.settings.kind = kind;
            let video = project
                .add_asset(&joined(&ffmpeg, &dir, codec, apart))
                .unwrap();
            let timeline = project.add_timeline(video, None).unwrap();
            assert!(disccraft_dvd::asset_goes_as_is(&project, video));
            for first in [0, 3] {
                if first > 0 {
                    let start = u32::try_from(first * PICTURES).unwrap();
                    project.timeline_mut(timeline).unwrap().video_trims =
                        vec![ClipTrim { start, end: None }];
                }
                let found = tones(&ffmpeg, &with_clip_sounds(&project), &dir);
                assert_eq!(found.len(), RECORDINGS - first);
                for (recording, heard) in found.iter().enumerate() {
                    let due = seconds(recording * PICTURES + TONE);
                    // Half a frame of Dolby Digital (a third of that of DTS), what is not told from a wrong time, and the decoder's 5 ms.
                    assert!(
                        (heard - due).abs() < 0.016 + 0.005 + 0.006,
                        "{codec}, {kind:?}, {apart:?} apart, from {first}: {heard} instead of {due}: {found:?}"
                    );
                }
            }
        }
    }
}
