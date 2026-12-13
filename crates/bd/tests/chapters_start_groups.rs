//! M6.877: every chapter of an HD Blu-ray's title starts a group of pictures, so a player that goes to it shows its first
//! picture and not up to a second of what is before it. The encoders start a group each second; only the groups a chapter
//! is in are encoded again, so a chapter that moves does not have the whole clip encoded again. Each picture of the clip has
//! a square of a brightness of its own: none is missing, twice or out of its place where the pieces meet. ffmpeg makes the clip and
//! reads the disc (skipped without it).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use disccraft_bd::build_bdmv_with;
use disccraft_project::{BdCodec, BdVideo, DiscKind, Link, Project, Tick, TimelineId};
use disccraft_test_support::{TempDir, ffmpeg, ffprobe};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The pictures of the clip: 8 seconds of 23.976 a second.
const PICTURES: i64 = 192;
const TICKS: i64 = 254_016_000_000;

/// The time of frame `frame` of the timeline (29.97 a second).
fn frame(frame: i64) -> Tick {
    Tick(frame * TICKS * 1001 / 30_000)
}

/// A project that plays `video` with chapters at `chapters` (frames of the timeline), and its timeline.
fn project(video: &Path, codec: BdCodec, chapters: &[i64]) -> (Project, TimelineId) {
    let mut project = Project::default();
    project.settings.kind = DiscKind::BluRay;
    project.settings.capacity = disccraft_project::Capacity::Bd25;
    project.settings.bd_video = BdVideo::Hd720p23;
    project.settings.bd_codec = codec;
    let asset = project.add_asset(video).unwrap();
    let timeline = project
        .add_timeline(asset, Some("Film".to_string()))
        .unwrap();
    for chapter in chapters {
        project
            .add_chapter(timeline, frame(*chapter), None)
            .unwrap();
    }
    project.settings.first_play = Link::Timeline {
        id: timeline,
        chapter: 0,
    };
    (project, timeline)
}

/// The brightness of the square in the pictures of the disc's title, in the order they are shown.
fn shown(ffmpeg: &Path, stream: &Path) -> Vec<f64> {
    let shown = Command::new(ffmpeg)
        .args(["-v", "error", "-xerror", "-i"])
        .arg(stream)
        .args(["-map", "0:v", "-fps_mode", "passthrough"])
        .args(["-vf", "crop=240:240:0:0,scale=16:16", "-pix_fmt", "gray"])
        .args(["-f", "rawvideo", "-"])
        .output()
        .unwrap();
    assert!(
        shown.status.success() && shown.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&shown.stderr)
    );
    shown
        .stdout
        .as_chunks::<256>()
        .0
        .iter()
        .map(|picture| picture.iter().map(|value| f64::from(*value)).sum::<f64>() / 256.0)
        .collect()
}

/// The pictures (counted from the first one shown) that start a group.
fn groups(ffprobe: &Path, stream: &Path) -> Vec<i64> {
    let found = Command::new(ffprobe)
        .args(["-v", "error", "-select_streams", "v:0"])
        .args(["-show_entries", "packet=pts,flags", "-of", "csv=p=0"])
        .arg(stream)
        .output()
        .unwrap();
    let packets: Vec<(i64, bool)> = String::from_utf8_lossy(&found.stdout)
        .lines()
        .filter_map(|line| {
            let (pts, flags) = line.split_once(',')?;
            Some((pts.parse().ok()?, flags.contains('K')))
        })
        .collect();
    let first = packets.iter().map(|(pts, _)| *pts).min().unwrap();
    packets
        .iter()
        .filter(|(_, key)| *key)
        .map(|(pts, _)| ((pts - first) as f64 * 24_000.0 / 1001.0 / 90_000.0).round() as i64)
        .collect()
}

/// The encodes in the cache, and how long each is.
fn encodes(cache: &Path) -> Vec<(String, u64)> {
    let mut found: Vec<(String, u64)> = std::fs::read_dir(cache)
        .unwrap()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().to_string_lossy().into_owned();
            name.ends_with(".h264")
                .then(|| (name, entry.metadata().map_or(0, |data| data.len())))
        })
        .collect();
    found.sort();
    found
}

/// The clip, made by ffmpeg in `dir`.
fn steps(ffmpeg: &Path, dir: &TempDir) -> PathBuf {
    let video = dir.path().join("steps.mp4");
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(
            "nullsrc=size=320x180:rate=24000/1001,geq=\
             lum='if(lt(X,64)*lt(Y,64),30+N,128+50*sin(X/9)*sin(Y/7))':cb=128:cr=128",
        )
        .args(["-frames:v", &PICTURES.to_string()])
        .args(["-c:v", "libx264", "-qp", "4", "-pix_fmt", "yuv420p"])
        .arg(&video)
        .status();
    assert!(made.is_ok_and(|status| status.success()));
    video
}

#[test]
fn every_chapter_starts_a_group_of_pictures() {
    let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg(), ffprobe()) else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("chapters-start-groups").unwrap();
    let video = steps(&ffmpeg, &dir);

    for codec in [BdCodec::H264, BdCodec::Mpeg2] {
        let name = format!("{codec:?}");
        let out = dir.path().join(format!("bd-{name}"));
        let cache = dir.path().join(format!("cache-{name}"));
        let stream = out.join("BDMV/STREAM/00001.m2ts");
        let build = |chapters: &[i64]| {
            let (project, _) = project(&video, codec, chapters);
            build_bdmv_with(&project, &out, &cache, &mut |_, _| {}).unwrap();
            (shown(&ffmpeg, &stream), groups(&ffprobe, &stream))
        };
        let (plain, regular) = build(&[]);
        assert_eq!(plain.len() as i64, PICTURES, "{name}");
        let long = encodes(&cache);
        assert_eq!(long.len(), 1, "{name}: {long:?}");

        // Frames 70, 121 (picture 96.8, next to the start of a group) and 200 of the timeline are pictures 56, 97 and 160 of
        // the disc.
        let (pictures, starts) = build(&[70, 121, 200]);
        for chapter in [56, 97, 160] {
            assert!(!regular.contains(&chapter), "{name}: {regular:?}");
            assert!(starts.contains(&chapter), "{name}: {starts:?}");
        }
        // The same pictures, in the same places.
        assert_eq!(pictures.len() as i64, PICTURES, "{name}");
        for (at, (picture, plain)) in pictures.iter().zip(&plain).enumerate() {
            assert!(
                (picture - plain).abs() < 0.5,
                "{name}: picture {at} is {picture}, {plain} without chapters"
            );
        }

        // A chapter that moves has its own groups encoded, and nothing else.
        let before = encodes(&cache);
        assert!(long.iter().all(|file| before.contains(file)), "{name}");
        let (_, starts) = build(&[70, 121, 215]);
        assert!(starts.contains(&172), "{name}: {starts:?}");
        let after = encodes(&cache);
        assert!(before.iter().all(|file| after.contains(file)), "{name}");
        let more = after.len() - before.len();
        assert!((2..=4).contains(&more), "{name}: {after:?}");
        let longest = long.first().map_or(0, |(_, length)| *length);
        assert!(
            after
                .iter()
                .filter(|file| !before.contains(file))
                .all(|(_, length)| *length < longest / 2),
            "{name}: {after:?}"
        );
    }
}

/// M6.878: so does a chapter in the black in front of a clip.
#[test]
fn a_chapter_in_a_gap_starts_a_group_too() {
    let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg(), ffprobe()) else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("chapters-in-gaps").unwrap();
    let video = steps(&ffmpeg, &dir);
    let (mut project, timeline) = project(&video, BdCodec::H264, &[]);
    // 40 frames of the timeline are 32 pictures of the disc, and 25 are 20.
    project.timeline_mut(timeline).unwrap().video_gaps = vec![40];
    project.add_chapter(timeline, frame(25), None).unwrap();
    let out = dir.path().join("bd");
    build_bdmv_with(&project, &out, &dir.path().join("cache"), &mut |_, _| {}).unwrap();
    let stream = out.join("BDMV/STREAM/00001.m2ts");
    let starts = groups(&ffprobe, &stream);
    assert!(starts.contains(&20) && starts.contains(&32), "{starts:?}");
    let pictures = shown(&ffmpeg, &stream);
    assert_eq!(pictures.len() as i64, PICTURES + 32);
    assert!(pictures[..32].iter().all(|picture| *picture < 5.0));
    assert!(pictures[32] > 10.0);
}
