//! M6.1040: the DTS sound inside a video file goes onto a DVD and a Blu-ray as it is, in step with the picture: as the
//! video's own sound, and as an audio track that is moved, trimmed and joined. The frames on the disc are the ones that went
//! into the file, with silence where there is none. Needs ffmpeg; skipped without.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_bd::build_bdmv;
use disccraft_project::{
    AudioClip, AudioTrack, BdVideo, DiscKind, Link, Project, TimelineId, VideoStandard,
};
use disccraft_psmux::es::dts::frame_form;
use disccraft_test_support::{TempDir, ffmpeg, ffprobe};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Seconds of a DTS frame of 512 samples at 48 kHz.
const FRAME: f64 = 512.0 / 48_000.0;
/// Seconds that the sound starts after the picture.
const LATE: f64 = 0.35;
/// Seconds of a frame of an NTSC timeline, in which audio clips are placed.
const PICTURE: f64 = 1001.0 / 30_000.0;

fn run(dir: &TempDir, args: &[&str]) {
    let done = Command::new(ffmpeg().unwrap())
        .args(["-v", "error", "-nostdin", "-y"])
        .args(args)
        .current_dir(dir.path())
        .status()
        .unwrap();
    assert!(done.success(), "{args:?}");
}

/// The core frames of `stream`, which is nothing but them.
fn frames(mut stream: &[u8]) -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    while !stream.is_empty() {
        let (_, length) = frame_form(stream).expect("a core frame");
        let (frame, rest) = stream.split_at(length);
        frames.push(frame.to_vec());
        stream = rest;
    }
    frames
}

/// When the first packet of the stream `stream` of the file starts, seconds.
fn start(file: &Path, stream: &str) -> f64 {
    let out = Command::new(ffprobe().unwrap())
        .args(["-v", "error", "-select_streams", stream])
        .args(["-show_entries", "packet=pts_time", "-of", "csv=p=0"])
        .arg(file)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let times = text.split_whitespace().filter_map(|line| {
        let time = line.split(',').next()?;
        time.parse::<f64>().ok()
    });
    times.fold(f64::INFINITY, f64::min)
}

/// The disc of `project` built in `dir`, with the videos' own sounds on it as every build has them: the file that has its
/// title.
fn title(project: &Project, dir: &TempDir, name: &str) -> PathBuf {
    let project = &disccraft_dvd::with_clip_sounds(project);
    let out = dir.join(name);
    if project.settings.kind == DiscKind::Dvd {
        let cache = dir.join(format!("{name}-cache"));
        let _ = disccraft_dvd::build_video_ts_with(project, &out, &cache, &mut |_, _| {}).unwrap();
        out.join("VIDEO_TS/VTS_01_1.VOB")
    } else {
        build_bdmv(project, &out).unwrap();
        out.join("BDMV/STREAM/00001.m2ts")
    }
}

/// Checks the sound of the title `file`: `heard` says what second of the sound `sound` should be heard at a second of the
/// title, and each frame there is the one of that time within half a frame.
fn check(dir: &TempDir, file: &Path, sound: &[Vec<u8>], heard: impl Fn(f64) -> Option<f64>) {
    run(
        dir,
        &[
            "-i",
            file.to_str().unwrap(),
            "-map",
            "0:a:0",
            "-c",
            "copy",
            "taken.dts",
        ],
    );
    let taken = frames(&std::fs::read(dir.join("taken.dts")).unwrap());
    let first = start(file, "a:0") - start(file, "v:0");
    assert!((-0.001..FRAME).contains(&first), "{first}: {file:?}");
    let mut own = 0;
    for (number, frame) in taken.iter().enumerate() {
        let time = first + number as f64 * FRAME;
        // (In its middle: a part starts within the frame that has its first sound.)
        let expected = heard(time + FRAME / 2.0).map(|at| at - FRAME / 2.0);
        match sound.iter().position(|other| other == frame) {
            Some(found) => {
                own += 1;
                let off = expected.map(|at| (at - found as f64 * FRAME).abs());
                let off = off.unwrap_or_else(|| panic!("{time}: frame {found} in silence"));
                assert!(off <= FRAME / 2.0 + 0.001, "{time}: {off} off, {file:?}");
            }
            None => assert!(
                expected.is_none_or(|at| at < 0.001),
                "{time}: no sound, {file:?}"
            ),
        }
    }
    assert!(own > 100, "{own} of {}: {file:?}", taken.len());
    // It lasts as long as the picture.
    let length = first + taken.len() as f64 * FRAME;
    assert!((3.95..4.05).contains(&length), "{length}: {file:?}");
    // And a decoder finds nothing wrong with it.
    let decoded = Command::new(ffmpeg().unwrap())
        .args(["-v", "error", "-err_detect", "crccheck+explode", "-i"])
        .arg(file)
        .args(["-map", "0:a:0", "-f", "null", "-"])
        .output()
        .unwrap();
    assert!(decoded.stderr.is_empty(), "{decoded:?}");
}

#[test]
fn dts_inside_a_video_goes_on_the_disc_in_step() {
    if ffmpeg().is_none() || ffprobe().is_none() {
        eprintln!("skipped: no ffmpeg");
        return;
    }
    let dir = TempDir::new("dts-inside").unwrap();
    let noise = "anoisesrc=r=48000:d=4.2:a=0.3:seed=7";
    let coding = "-ac 6 -c:a dca -strict -2 -b:a 1509k s.dts";
    let coding: Vec<&str> = coding.split(' ').collect();
    run(&dir, &[&["-f", "lavfi", "-i", noise][..], &coding].concat());
    let sound = frames(&std::fs::read(dir.join("s.dts")).unwrap());
    let late = LATE.to_string();
    let picture = "testsrc2=s=1280x720:r=24000/1001:d=4";
    let coding =
        "-map 0:v -map 1:a -c:v libx264 -preset veryfast -g 12 -bf 0 -pix_fmt yuv420p -c:a copy";
    let coding: Vec<&str> = coding.split(' ').collect();
    for name in ["a.mkv", "a.ts"] {
        let sources = ["-f", "lavfi", "-i", picture, "-itsoffset", &late];
        let sources = [&sources[..], &["-i", "s.dts"]].concat();
        run(&dir, &[&sources[..], &coding, &[name]].concat());
    }

    for (kind, file) in [
        (DiscKind::Dvd, "a.mkv"),
        (DiscKind::Dvd, "a.ts"),
        (DiscKind::BluRay, "a.mkv"),
        (DiscKind::BluRay, "a.ts"),
    ] {
        let mut project = Project::default();
        project.settings.kind = kind;
        project.settings.standard = VideoStandard::Ntsc;
        if kind == DiscKind::BluRay {
            project.settings.bd_video = BdVideo::Hd720p23;
        }
        let asset = project.add_asset(&dir.join(file)).unwrap();
        let timeline: TimelineId = project.add_timeline(asset, None).unwrap();
        project.settings.first_play = Link::Timeline {
            id: timeline,
            chapter: 0,
        };
        // The video's own sound.
        let name = format!("{kind:?}-{file}");
        let built = title(&project, &dir, &name);
        check(&dir, &built, &sound, |time| {
            Some(time - LATE).filter(|at| *at >= 0.0)
        });
        // From its second 1 on, half a second in, for a second; then its start again at second 2.
        let track = AudioTrack {
            start: 15,
            trim_start: 30,
            trim_end: Some(60),
            more: vec![AudioClip {
                asset,
                start: 60,
                trim_start: 0,
                trim_end: None,
            }],
            ..AudioTrack::of(asset)
        };
        project.timeline_mut(timeline).unwrap().audio = vec![track];
        let built = title(&project, &dir, &format!("{name}-track"));
        let at = |frames: u32| f64::from(frames) * PICTURE;
        check(&dir, &built, &sound, |time| {
            if time >= at(60) {
                Some(time - at(60) - LATE).filter(|at| *at >= 0.0)
            } else if (at(15)..at(45)).contains(&time) {
                Some(time - at(15) + at(30) - LATE)
            } else {
                None
            }
        });
    }
}

/// The own sound of a title's videos is one track on the disc: DTS plays on into DTS there, and not into other sound, which
/// the check says before the build stops at it.
#[test]
fn dts_beside_other_sound_is_found() {
    if ffmpeg().is_none() {
        eprintln!("skipped: no ffmpeg");
        return;
    }
    let dir = TempDir::new("dts-beside").unwrap();
    for (name, coding) in [("a.mkv", "dca"), ("b.mkv", "dca"), ("c.mkv", "ac3")] {
        let video = ["-f", "lavfi", "-i", "testsrc2=s=720x480:r=30000/1001:d=1"];
        let sound = ["-f", "lavfi", "-i", "sine=r=48000:d=1", "-ac", "2"];
        let coding = ["-c:v", "mpeg2video", "-c:a", coding, "-strict", "-2", name];
        run(&dir, &[&video[..], &sound, &coding].concat());
    }
    let is_found = |files: [&str; 2]| {
        let mut project = Project::default();
        let [first, second] = files.map(|file| project.add_asset(&dir.join(file)).unwrap());
        let timeline = project.add_timeline(first, None).unwrap();
        project.timeline_mut(timeline).unwrap().more_video = vec![second];
        let stops = disccraft_dvd::build_stops(&project);
        stops.iter().any(|stop| stop.code == "partOfDts")
    };
    assert!(!is_found(["a.mkv", "b.mkv"]));
    assert!(is_found(["a.mkv", "c.mkv"]));
    assert!(is_found(["c.mkv", "a.mkv"]));
}
