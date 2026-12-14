//! M6.574: the Project Preview shows an interlaced disc's fields one after the other. A narrow white bar moves 48
//! pixels a field (59.94 fields a second, interlaced by x264 as 1080i, as in M12.37's test): each field as DiscCraft
//! gives it for the preview (`FrameReader::field_sized`) shows one bar, where that field's moment has it (the first
//! field the even moment, the second the odd one), for the top field first and for the bottom field first (DV's
//! order). `kept_fields` says which field is first at the disc's frame rate; a disc of another one is given the top field
//! first (M6.956, `tests/frame_a_field.rs`). ffmpeg makes the footage (skipped without it).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use disccraft_test_support::{ffmpeg, fixtures, temp_path};
use disccraft_transcode::{FrameReader, kept_fields};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The moving bar as 1080i H.264, the first field the top one or (`bottom_first`) the bottom one; `None` without
/// libx264.
fn bar(ffmpeg: &Path, bottom_first: bool) -> Option<PathBuf> {
    let (name, interleave, order) = if bottom_first {
        (
            "preview_fields_bar_bff.m2ts",
            "interleave_bottom",
            "bff=1:bframes=0",
        )
    } else {
        (
            "preview_fields_bar_tff.m2ts",
            "interleave_top",
            "tff=1:bframes=0",
        )
    };
    let video = fixtures().join(name);
    if video.is_file() {
        return Some(video);
    }
    std::fs::create_dir_all(fixtures()).unwrap();
    let part = temp_path(&video);
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("color=black:size=1920x1080:rate=60000/1001[bg];color=white:size=16x1080:rate=60000/1001[bar];[bg][bar]overlay=x='mod(n*48,1600)+100':y=0:shortest=1,tinterlace=mode={interleave},format=yuv420p"))
        .args(["-t", "1", "-c:v", "libx264", "-preset", "ultrafast", "-qp", "10"])
        .args(["-flags", "+ildct+ilme", "-x264-params", order])
        .args(["-aspect", "16:9", "-f", "mpegts"])
        .arg(&part)
        .status();
    if !made.is_ok_and(|status| status.success()) {
        let _ = std::fs::remove_file(&part);
        return None;
    }
    if std::fs::rename(&part, &video).is_err() {
        let _ = std::fs::remove_file(&part);
    }
    Some(video)
}

/// The left edge of the bright columns in the middle rows of a 1920 x 1080 RGB24 picture, and how many there are.
fn bar_at(rgb: &[u8]) -> (usize, usize) {
    let bright: Vec<usize> = (0..1920)
        .filter(|x| {
            (500..580).all(|y| {
                let at = (y * 1920 + x) * 3;
                rgb[at] > 128
            })
        })
        .collect();
    (bright.first().copied().unwrap_or(usize::MAX), bright.len())
}

#[test]
fn each_field_shows_its_own_moment() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    for bottom_first in [false, true] {
        let Some(video) = bar(&ffmpeg, bottom_first) else {
            eprintln!("no libx264; skipping");
            return;
        };
        assert_eq!(
            kept_fields(&video, (30_000, 1001)),
            Some(!bottom_first),
            "{}",
            video.display()
        );
        // M6.956: at another rate, the disc's own order.
        assert_eq!(kept_fields(&video, (25, 1)), Some(true));

        let reader = FrameReader::open(&video).unwrap();
        // The footage's first frame starts at some moment `first` (ffmpeg's interleaving leaves the first out): its
        // first field shows the bar there.
        let first_field = |frame: f64| {
            let top = !bottom_first;
            bar_at(&reader.field_sized(frame, 1920, 1080, top).unwrap().2).0
        };
        let first = (first_field(0.5 * 1001.0 / 30_000.0) - 100) / 48;
        for frame in [3_u32, 10, 21] {
            let seconds = (f64::from(frame) + 0.5) * 1001.0 / 30_000.0;
            // The first field shows moment `first` + 2·frame, the second the moment after it.
            for (second, top) in [(false, !bottom_first), (true, bottom_first)] {
                let moment = first as u32 + 2 * frame + u32::from(second);
                let expected = (moment * 48 % 1600 + 100) as usize;
                let (_, _, rgb) = reader.field_sized(seconds, 1920, 1080, top).unwrap();
                let (left, width) = bar_at(&rgb);
                eprintln!(
                    "bottom first {bottom_first}, frame {frame}, top {top}: bar at {left} ({width} wide), \
                     expected {expected}"
                );
                assert!(
                    left.abs_diff(expected) <= 2 && (12..=20).contains(&width),
                    "bottom first {bottom_first}, frame {frame}, top {top}: bar at {left} ({width} wide), \
                     expected {expected}"
                );
            }
        }
    }
}
