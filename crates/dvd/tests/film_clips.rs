//! M6.811: clips transcoded as film (Encore's NTSC DV 23.976 presets: each picture is shown for two or three fields) on
//! one timeline play as long as the timeline has them, and start on a frame's first field. Cut out of their transcodes
//! with the pulldown they had there, clips of 38 frames were 37.5 or 39, so on the disc each was earlier or later than
//! its sound than the one before it, and one that ended in the middle of a frame was followed by a wrong field. ffmpeg
//! makes the clips (skipped without it).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_dvd::{TitleStreams, load_title_streams};
use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, Format};
use disccraft_mpeg2venc::{Frame420, Standard};
use disccraft_project::{AssetId, ClipTrim, Link, Project, Tick, TimelineId};
use disccraft_test_support::{TempDir, ffmpeg};
use std::path::Path;
use std::process::Command;

/// The 27 MHz ticks of a field of 59.94 a second.
const FIELD: i64 = 450_450;

/// The middle luma sample of each picture, in display order.
fn lumas(title: &TitleStreams) -> Vec<u8> {
    let mut decoder = craft_video::mpeg2::Decoder::new();
    let mut frames = Vec::new();
    let stream = title.video_data.bytes(0..title.video_data.len()).unwrap();
    for (at, range) in craft_video::mpeg2::access_units(&stream)
        .into_iter()
        .enumerate()
    {
        frames.extend(decoder.decode(&stream[range], at as i64).unwrap());
    }
    frames.extend(decoder.flush());
    assert_eq!(decoder.errors(), 0, "{:?}", decoder.last_error());
    frames
        .iter()
        .map(|frame| frame.y[frame.y.len() / 2 + 360])
        .collect()
}

/// M6.883: and so do clips of film whose transcode settings are automatic, which go on as film too.
#[test]
fn film_clips_play_as_long_as_the_timeline_has_them() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("film-clips").unwrap();
    let mut project = Project::default();
    let colors = ["white", "black"].map(|color| {
        let video = dir.path().join(format!("{color}.mp4"));
        let made = Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!("color={color}:size=320x240:rate=24000/1001"))
            .args(["-t", "3", "-c:v", "libx264", "-pix_fmt", "yuv420p"])
            .arg(&video)
            .status();
        assert!(made.is_ok_and(|status| status.success()));
        project.add_asset(&video).unwrap()
    });
    // Frames of 29.97 a second: clips of no whole number of film pictures, one of a frame and one of two, and the last
    // whole (three seconds are 72 pictures, 90 frames).
    let trims = [
        (0, Some(38)),
        (5, Some(43)),
        (2, Some(3)),
        (10, Some(48)),
        (30, Some(32)),
        (16, Some(54)),
        (3, Some(44)),
        (0, None),
    ];
    let mut starts = vec![0_u32];
    for (start, end) in trims {
        starts.push(starts.last().unwrap() + end.unwrap_or(90) - start);
    }
    let timeline = timeline_of(&mut project, colors, &trims, &starts);
    let cache = dir.join("cache");
    assert_clips_start(&mut project, timeline, &cache, &starts);
    for asset in colors {
        let found = project.assets.get_mut(&asset).unwrap();
        found.transcode_kbps = Some(4000);
        found.transcode_film = true;
    }
    assert_clips_start(&mut project, timeline, &cache, &starts);

    // Another preset makes 29.97 pictures a second, and so do frames that are to be blended.
    let film = |project: &Project| {
        let title = load_title_streams(project, &cache, &mut |_, _| {})
            .unwrap()
            .remove(0);
        let mut pictures = title.video.pictures.iter();
        pictures.any(|picture| picture.repeat_first_field)
    };
    assert!(film(&project));
    for asset in colors {
        project.assets.get_mut(&asset).unwrap().transcode_film = false;
    }
    assert!(!film(&project));
    for asset in colors {
        let found = project.assets.get_mut(&asset).unwrap();
        (found.transcode_kbps, found.frame_blend) = (None, true);
    }
    assert!(!film(&project));
}

/// A timeline of clips that take turns with the two assets, cut to `trims` and starting on the frames `starts`.
fn timeline_of(
    project: &mut Project,
    colors: [AssetId; 2],
    trims: &[(u32, Option<u32>)],
    starts: &[u32],
) -> TimelineId {
    let rate = project.settings.frame_rate();
    let timeline = project
        .add_timeline(colors[0], Some("Clips".to_string()))
        .unwrap();
    for clip in 1..trims.len() {
        let join: Tick = rate.tick_of(i64::from(starts[clip]));
        project
            .append_timeline_video(timeline, colors[clip % 2], join)
            .unwrap();
    }
    project.timeline_mut(timeline).unwrap().video_trims = trims
        .iter()
        .map(|&(start, end)| ClipTrim { start, end })
        .collect();
    timeline
}

/// Builds the title of `timeline` and has each clip start in the field its frame of `starts` has (the last one is the
/// end), where the luma changes: the fields follow each other, every second one a frame's first.
fn assert_clips_start(project: &mut Project, timeline: TimelineId, cache: &Path, starts: &[u32]) {
    project.settings.first_play = Link::Timeline {
        id: timeline,
        chapter: 0,
    };

    let title = load_title_streams(project, cache, &mut |_, _| {})
        .unwrap()
        .remove(0);
    let mut pictures = title.video.pictures.clone();
    pictures.sort_by_key(|picture| picture.pts);
    let lumas = lumas(&title);
    assert_eq!(pictures.len(), lumas.len());

    // The field each picture is first shown in.
    let mut field = 0_i64;
    let mut changes = vec![0_i64];
    for (at, picture) in pictures.iter().enumerate() {
        let time = picture.pts - title.first_pts;
        assert!(
            time.abs_diff(field * FIELD) < FIELD as u64 / 4,
            "picture {at} is at {time}, not in field {field}"
        );
        assert_eq!(picture.top_field_first, field % 2 == 0, "picture {at}");
        if at > 0 && lumas[at].abs_diff(lumas[at - 1]) > 100 {
            changes.push(field);
        }
        field += if picture.repeat_first_field { 3 } else { 2 };
    }
    changes.push(field);
    let wanted: Vec<i64> = starts.iter().map(|frame| i64::from(*frame) * 2).collect();
    assert_eq!(
        changes, wanted,
        "the fields the clips start in, and the end"
    );
}

/// M6.812: film that goes on the disc as it is (a film DVD's video, here a stream of this encoder's) is cut where the
/// timeline has it, counted in frames, and each clip starts on a frame's first field though its first picture had the
/// second one in its stream.
#[test]
fn film_used_as_it_is_is_cut_where_the_timeline_has_it() {
    let dir = TempDir::new("film-as-it-is").unwrap();
    let mut project = Project::default();
    let colors = [235_u8, 16].map(|luma| {
        let mut encoder = Encoder::new(EncoderConfig {
            standard: Standard::Ntsc,
            gop_size: 10,
            bitrate: 6_000_000,
            max_bitrate: 8_000_000,
            wide: false,
            format: Format::Sd,
            pulldown: true,
        })
        .unwrap();
        let frame = Frame420 {
            width: 720,
            height: 480,
            y: vec![luma; 720 * 480],
            cb: vec![128; 360 * 240],
            cr: vec![128; 360 * 240],
        };
        // 40 pictures in 50 frames; the GOPs start on the fields 0, 25, 50 and 75.
        let mut stream = Vec::new();
        for _ in 0..40 {
            stream.extend(encoder.encode_frame(&frame).unwrap());
        }
        stream.extend(encoder.finish());
        let video = dir.path().join(format!("film{luma}.m2v"));
        std::fs::write(&video, stream).unwrap();
        project.add_asset(&video).unwrap()
    });
    let trims = [
        (13, Some(38)),
        (0, Some(13)),
        (25, None),
        (13, Some(25)),
        (0, None),
    ];
    let starts = [0, 25, 38, 63, 75, 125];
    let timeline = timeline_of(&mut project, colors, &trims, &starts);
    assert_clips_start(&mut project, timeline, &dir.join("cache"), &starts);
}
