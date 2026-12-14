//! M6.847 check: H.264 that fits a Blu-ray title but is shown turned (a phone held upright: the matrix of an MP4's
//! track, the projection of a Matroska's) is converted, turned, rather than put on the disc lying on its side; the same
//! video not turned goes on as it is (ffmpeg makes the files and decodes the disc). M6.959: one that is shown mirrored
//! (a phone's front camera), turned a quarter too or not, is mirrored: it had gone on the disc as it is coded, its
//! writing backwards. Skipped when ffmpeg is not available.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_bd::build_bdmv;
use disccraft_dvd::{BdMismatch, BdVideoFormat, bd_mismatch};
use disccraft_project::{BdVideo, DiscKind, Link, Project};
use disccraft_test_support::{TempDir, ffmpeg};
use std::path::Path;
use std::process::Command;

/// Runs ffmpeg; false when it cannot (no libx264).
fn run(ffmpeg: &Path, arguments: &[&str]) -> bool {
    Command::new(ffmpeg)
        .args(["-v", "error", "-y"])
        .args(arguments)
        .status()
        .is_ok_and(|status| status.success())
}

/// Whether the middle of each quarter of the part of the picture from column `left` to column `right` is white, of the
/// title of a 720p disc with the one video `video`: above, left to right, then below. And whether it was encoded.
fn quarters(
    ffmpeg: &Path,
    video: &Path,
    out: &Path,
    (left, right): (usize, usize),
) -> ([bool; 4], bool) {
    let mut p = Project::default();
    p.settings.kind = DiscKind::BluRay;
    p.settings.bd_video = BdVideo::Hd720p59;
    let v = p.add_asset(video).unwrap();
    let t = p.add_timeline(v, Some("Main".to_string())).unwrap();
    p.settings.first_play = Link::Timeline { id: t, chapter: 0 };
    let _ = build_bdmv(&p, out).unwrap();
    let encoded = std::fs::read_dir(out.join("disccraft-cache"))
        .unwrap()
        .filter_map(Result::ok)
        .any(|entry| entry.file_name().to_string_lossy().starts_with("hd-"));
    let decoded = Command::new(ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(out.join("BDMV/STREAM/00001.m2ts"))
        .args(["-frames:v", "1", "-pix_fmt", "gray", "-f", "rawvideo", "-"])
        .output()
        .unwrap();
    assert!(decoded.status.success(), "{video:?}");
    assert_eq!(decoded.stdout.len(), 1280 * 720, "{video:?}");
    let quarter = (right - left) / 4;
    let white = |column: usize, line: usize| {
        decoded.stdout.get(line * 1280 + column).copied().unwrap() > 128
    };
    (
        [
            white(left + quarter, 180),
            white(right - quarter, 180),
            white(left + quarter, 540),
            white(right - quarter, 540),
        ],
        encoded,
    )
}

#[test]
fn video_shown_turned_is_turned_on_the_disc() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("turned-video").unwrap();
    // Black, its upper left quarter white.
    let coded = dir.path().join("coded.mp4");
    let made = run(
        &ffmpeg,
        &[
            "-f",
            "lavfi",
            "-i",
            "color=black:s=1280x720:r=60000/1001,drawbox=w=640:h=360:c=white:t=fill",
            "-frames:v",
            "30",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-profile:v",
            "high",
            "-level",
            "4.1",
            "-pix_fmt",
            "yuv420p",
            "-bf",
            "0",
            &coded.to_string_lossy(),
        ],
    );
    if !made {
        eprintln!("ffmpeg cannot make H.264 (no libx264?); skipping");
        return;
    }
    let p720 = BdVideoFormat::of_video(BdVideo::Hd720p59).unwrap();
    let whole = (0, 1280);
    // As wide as 720 lines are high in a picture 9 wide and 16 high.
    let upright = (438, 842);
    let plain = (&[][..], None);
    let left = (&["-display_rotation:v", "90"][..], Some(BdMismatch::Turned));
    let over = (
        &["-display_rotation:v", "180"][..],
        Some(BdMismatch::Turned),
    );
    let mirrored = Some(BdMismatch::Mirrored);
    let across = (&["-display_hflip:v"][..], mirrored);
    let down = (&["-display_vflip:v"][..], mirrored);
    // Mirrored left to right and then turned: the upper left corner comes to be the lower right one.
    let left_across = (
        &["-display_rotation:v", "90", "-display_hflip:v"][..],
        mirrored,
    );
    let left_down = (
        &["-display_rotation:v", "90", "-display_vflip:v"][..],
        mirrored,
    );
    for (name, (how, mismatch), across, expected) in [
        ("plain.mp4", plain, whole, [true, false, false, false]),
        // Counter-clockwise: the upper left corner comes to be the lower left one.
        ("left.mp4", left, upright, [false, false, true, false]),
        ("over.mp4", over, whole, [false, false, false, true]),
        ("left.mkv", left, upright, [false, false, true, false]),
        ("over.mkv", over, whole, [false, false, false, true]),
        ("across.mp4", across, whole, [false, true, false, false]),
        ("down.mp4", down, whole, [false, false, true, false]),
        (
            "left-across.mp4",
            left_across,
            upright,
            [false, false, false, true],
        ),
        (
            "left-down.mp4",
            left_down,
            upright,
            [true, false, false, false],
        ),
        ("across.mkv", across, whole, [false, true, false, false]),
        ("down.mkv", down, whole, [false, false, true, false]),
        (
            "left-across.mkv",
            left_across,
            upright,
            [false, false, false, true],
        ),
        (
            "left-down.mkv",
            left_down,
            upright,
            [true, false, false, false],
        ),
    ] {
        let video = dir.path().join(name);
        let mut arguments = how.to_vec();
        let (from, to) = (coded.to_string_lossy(), video.to_string_lossy());
        arguments.extend(["-i", &from, "-c", "copy", &to]);
        assert!(run(&ffmpeg, &arguments), "{name}");
        assert_eq!(bd_mismatch(&video, p720), mismatch, "{name}");
        let probe = disccraft_transcode::probe_video(&video).unwrap();
        let shown = (probe.width, probe.height, probe.wide);
        let on_its_side = across == upright;
        let expected_size = if on_its_side {
            (720, 1280, false)
        } else {
            (1280, 720, true)
        };
        assert_eq!(shown, expected_size, "{name}");
        let out = dir.path().join(format!("{name}-disc"));
        let (found, encoded) = quarters(&ffmpeg, &video, &out, across);
        assert_eq!(found, expected, "{name}");
        assert_eq!(encoded, mismatch.is_some(), "{name}");
    }
}
