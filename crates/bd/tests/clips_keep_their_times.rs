//! M6.810: the clips of an HD Blu-ray's timeline start where the timeline has them. The timeline counts frames of 29.97 a
//! second, a 720p 23.976 disc has four pictures for five of them: clips of 38 frames (30.4 pictures) were 30 pictures
//! each, so every one started 17 ms earlier than the one before it, and the sounds, chapters and subtitles stayed where
//! the timeline has them. Black and white clips in turn, and a gap: each change of colour is at the picture nearest its
//! time on the timeline, and the disc is as long as the timeline. ffmpeg makes the clips and reads the disc (skipped
//! without it).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_bd::{build_bdmv_with, hd_transcoded};
use disccraft_project::{BdVideo, ClipTrim, DiscKind, Link, Project};
use disccraft_test_support::{TempDir, ffmpeg};
use std::process::Command;

/// The frames of 29.97 a second each clip plays.
const CLIP: u32 = 38;
/// The clips, and the frames of the gap in front of the one after the middle.
const CLIPS: u32 = 9;
const GAP: u32 = 17;

#[test]
fn clips_start_where_the_timeline_has_them() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("clips-keep-their-times").unwrap();
    let mut project = Project::default();
    project.settings.kind = DiscKind::BluRay;
    project.settings.capacity = disccraft_project::Capacity::Bd25;
    project.settings.bd_video = BdVideo::Hd720p23;
    let colors = ["white", "black"].map(|color| {
        let video = dir.path().join(format!("{color}.mp4"));
        let made = Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!("color={color}:size=320x180:rate=30000/1001"))
            .args(["-t", "2", "-c:v", "libx264", "-pix_fmt", "yuv420p"])
            .arg(&video)
            .status();
        assert!(made.is_ok_and(|status| status.success()));
        project.add_asset(&video).unwrap()
    });
    let timeline = project
        .add_timeline(colors[0], Some("Clips".to_string()))
        .unwrap();
    let start = |clip: u32| clip * CLIP + if clip >= 4 { GAP } else { 0 };
    let rate = project.settings.frame_rate();
    for clip in 1..CLIPS {
        let join = rate.tick_of(i64::from(start(clip)));
        project
            .append_timeline_video(timeline, colors[clip as usize % 2], join)
            .unwrap();
    }
    {
        let timeline = project.timeline_mut(timeline).unwrap();
        timeline.video_trims = vec![
            ClipTrim {
                start: 5,
                end: Some(5 + CLIP),
            };
            CLIPS as usize
        ];
        // In front of a white clip, after a black one.
        timeline.video_gaps = (0..CLIPS)
            .map(|clip| if clip == 4 { GAP } else { 0 })
            .collect();
    }
    project.settings.first_play = Link::Timeline {
        id: timeline,
        chapter: 0,
    };

    let out = dir.path().join("bd");
    let cache = dir.path().join("cache");
    build_bdmv_with(&project, &out, &cache, &mut |_, _| {}).unwrap();

    // The pictures' brightness, in the order they are shown.
    let shown = Command::new(&ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(out.join("BDMV/STREAM/00001.m2ts"))
        .args(["-map", "0:v:0", "-vf", "scale=2:2,format=gray"])
        .args(["-f", "rawvideo", "-"])
        .output()
        .unwrap();
    let white: Vec<bool> = shown
        .stdout
        .chunks(4)
        .map(|picture| picture[0] > 128)
        .collect();
    // Frames of 29.97 a second as pictures of 23.976.
    let picture = |frame: u32| f64::from(frame) * 0.8;
    assert_eq!(
        white.len() as f64,
        picture(CLIPS * CLIP + GAP).round(),
        "the disc's length"
    );
    let changes: Vec<usize> = (1..white.len())
        .filter(|at| white[*at] != white[*at - 1])
        .collect();
    let wanted: Vec<u32> = (1..CLIPS).map(start).collect();
    assert_eq!(changes.len(), wanted.len(), "{changes:?}");
    for (at, wanted) in changes.iter().zip(wanted) {
        assert!(
            (*at as f64 - picture(wanted)).abs() <= 0.5,
            "a clip starts at picture {at}, not at {}: {changes:?}",
            picture(wanted)
        );
    }
    // The project's window still finds what the build made of them.
    for color in colors {
        assert!(hd_transcoded(&project, &cache, color));
    }
}
