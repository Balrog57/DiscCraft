//! M6.829: the sound and the chapters of an HD Blu-ray's clips that go on it as they are stay with their pictures. The
//! timeline counts frames of 29.97 a second, such a clip has pictures of 23.976: 43 of them are 53.75 frames, 54 on the
//! timeline, so every clip started 8 ms earlier than the timeline has it for each one before it, a fifth of a second at
//! the end of these, and its sound did not. White clips with a tone and black ones without, in turn: each tone is heard
//! while its clip is seen, and each chapter is at its clip's first picture. ffmpeg makes the clips and reads the disc
//! (skipped without it).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_bd::build_bdmv_with;
use disccraft_project::{AudioClip, AudioTrack, BdVideo, DiscKind, Link, Project};
use disccraft_test_support::{TempDir, ffmpeg, ffprobe};
use std::path::Path;
use std::process::Command;

/// The pictures of each clip, the frames the timeline counts for it, and the clips.
const PICTURES: u32 = 43;
const FRAMES: u32 = 54;
const CLIPS: u32 = 24;
/// Seconds a picture is shown.
const PICTURE: f64 = 1001.0 / 24_000.0;

/// What `program` writes with `args` about `file`.
fn read(program: &Path, before: &[&str], file: &Path, after: &[&str]) -> Vec<u8> {
    let output = Command::new(program)
        .args(["-v", "error"])
        .args(before)
        .arg("-i")
        .arg(file)
        .args(after)
        .output()
        .unwrap();
    assert!(output.status.success(), "{file:?}");
    output.stdout
}

/// When stream `stream` of `file` starts, in seconds.
fn starts_at(ffprobe: &Path, file: &Path, stream: &str) -> f64 {
    let args = ["-select_streams", stream, "-show_entries"];
    let shown = ["stream=start_time", "-of", "csv=p=0"];
    let text = read(ffprobe, &[&args[..], &shown[..]].concat(), file, &[]);
    let text = String::from_utf8_lossy(&text);
    text.lines()
        .find_map(|line| line.trim().trim_end_matches(',').parse().ok())
        .unwrap()
}

/// The chapters of the disc's one title, in seconds from its start: the marks of its play list (45 kHz).
fn chapters(list: &Path) -> Vec<f64> {
    let list = disccraft_bdmv::mpls::read_mpls(&std::fs::read(list).unwrap()).unwrap();
    let start = list.items[0].in_time;
    list.marks
        .iter()
        .map(|mark| f64::from(mark.time - start) / 45_000.0)
        .collect()
}

#[test]
fn each_clips_sound_is_heard_while_it_is_seen() {
    let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg(), ffprobe()) else {
        eprintln!("ffmpeg / ffprobe not found; skipping");
        return;
    };
    let dir = TempDir::new("passthrough-keeps-its-sound").unwrap();
    let mut project = Project::default();
    project.settings.kind = DiscKind::BluRay;
    project.settings.capacity = disccraft_project::Capacity::Bd25;
    project.settings.bd_video = BdVideo::Hd720p23;
    let tone = "sine=frequency=1000:sample_rate=48000";
    let silence = "anullsrc=sample_rate=48000:channel_layout=mono";
    let files = [("white", tone), ("black", silence)].map(|(color, sound)| {
        let video = dir.path().join(format!("{color}.mp4"));
        let made = Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!("color={color}:size=1280x720:rate=24000/1001"))
            .args(["-f", "lavfi", "-i", sound])
            .args(["-frames:v", &PICTURES.to_string()])
            .args(["-t", &format!("{:.6}", f64::from(PICTURES) * PICTURE)])
            .args(["-c:v", "libx264", "-preset", "ultrafast"])
            .args(["-profile:v", "high", "-level", "4.1", "-pix_fmt", "yuv420p"])
            .args(["-b:v", "2M", "-x264-params"])
            .arg("bframes=2:keyint=24:min-keyint=24:scenecut=0:aud=1:vbv-maxrate=15000:vbv-bufsize=15000")
            .args(["-c:a", "aac", "-b:a", "128k"])
            .arg(&video)
            .status();
        assert!(made.is_ok_and(|status| status.success()));
        project.add_asset(&video).unwrap()
    });
    let timeline = project
        .add_timeline(files[0], Some("Clips".to_string()))
        .unwrap();
    let rate = project.settings.frame_rate();
    for clip in 1..CLIPS {
        let join = rate.tick_of(i64::from(clip * FRAMES));
        let _ = project
            .append_timeline_video(timeline, files[clip as usize % 2], join)
            .unwrap();
    }
    // Each clip's own sound below it.
    project.timeline_mut(timeline).unwrap().audio = vec![AudioTrack {
        asset: files[0],
        language: String::new(),
        stream: 0,
        start: 0,
        trim_start: 0,
        trim_end: None,
        more: (1..CLIPS)
            .map(|clip| AudioClip {
                asset: files[clip as usize % 2],
                start: clip * FRAMES,
                trim_start: 0,
                trim_end: None,
            })
            .collect(),
    }];
    project.settings.first_play = Link::Timeline {
        id: timeline,
        chapter: 0,
    };
    let (out, cache) = (dir.path().join("bd"), dir.path().join("cache"));
    build_bdmv_with(&project, &out, &cache, &mut |_, _| {}).unwrap();
    let encoded = std::fs::read_dir(&cache)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|file| file.file_name().to_string_lossy().starts_with("hd-"))
        .count();
    assert_eq!(encoded, 0, "the clips were to go on the disc as they are");

    let stream = out.join("BDMV/STREAM/00001.m2ts");
    let small = ["-map", "0:v:0", "-vf", "scale=2:2", "-pix_fmt", "yuv420p"];
    let raw = ["-f", "rawvideo", "-"];
    let white: Vec<bool> = read(&ffmpeg, &[], &stream, &[&small[..], &raw[..]].concat())
        .chunks(6)
        .map(|picture| picture[0] > 128)
        .collect();
    assert_eq!(white.len(), (CLIPS * PICTURES) as usize);
    let mono = ["-map", "0:a:0", "-ac", "1", "-ar", "48000"];
    let sound = read(
        &ffmpeg,
        &[],
        &stream,
        &[&mono[..], &["-f", "s16le", "-"]].concat(),
    );
    // Whether the tone is heard, millisecond by millisecond.
    let heard: Vec<bool> = sound
        .chunks(96)
        .map(|ms| {
            let samples = ms.as_chunks::<2>().0;
            samples
                .iter()
                .any(|sample| i16::from_le_bytes(*sample).unsigned_abs() > 800)
        })
        .collect();
    let ahead = starts_at(&ffprobe, &stream, "a:0") - starts_at(&ffprobe, &stream, "v:0");
    // Where the tone starts, and where it ends for good (its zero crossings are shorter than that).
    let turns: Vec<(f64, bool)> = (5..heard.len().saturating_sub(5))
        .filter_map(|at| {
            let (before, after) = (&heard[at - 5..at], &heard[at..at + 5]);
            let now = heard[at] && !before.contains(&true);
            let gone = heard[at - 1] && !after.contains(&true);
            (now || gone).then(|| (at as f64 / 1000.0 + ahead, now))
        })
        .collect();
    for clip in 1..CLIPS {
        let at = f64::from(clip * PICTURES) * PICTURE;
        let seen = (clip * PICTURES) as usize;
        assert_ne!(white[seen], white[seen - 1], "clip {clip}");
        let starts = clip % 2 == 0;
        let off = turns
            .iter()
            .filter(|(_, now)| *now == starts)
            .map(|(time, _)| time - at)
            .min_by(|a, b| a.abs().total_cmp(&b.abs()))
            .unwrap();
        // To the frame of 29.97 nearest the picture, and what the encoder blurs.
        assert!(off.abs() < 0.024, "clip {clip}: {off:.3} s off");
    }
    // Each clip's chapter at its first picture.
    let chapters = chapters(&out.join("BDMV/PLAYLIST/00001.mpls"));
    assert_eq!(chapters.len(), CLIPS as usize, "{chapters:?}");
    for (clip, chapter) in (0..CLIPS).zip(&chapters) {
        let at = f64::from(clip * PICTURES) * PICTURE;
        assert!(
            (chapter - at).abs() < 0.001,
            "clip {clip}: {chapter} not {at}"
        );
    }
}
