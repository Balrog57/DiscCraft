//! M6.1053 check: while a video is converted, for a DVD and for a Blu-ray, the media reader has room for the pictures that it
//! decodes ahead, beside what there is for the others; after it there is as much as before. No more than eight conversions go
//! over their pictures at a time, as the reader drops decoders beyond that, and one that waits for them stops when it is told.
//! ffmpeg makes the clip (skipped without it).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_test_support::{TempDir, ffmpeg};
use disccraft_transcode::hd::{HdCodec, HdOptions, transcode_h264};
use disccraft_transcode::{RateMode, Standard, TranscodeError, TranscodeOptions, transcode_video};
use filmcraft_codecs::{FRAME_BUDGET, gop::active_frame_budget};
use std::path::Path;
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(120);

#[test]
fn conversions_have_room_for_their_decoded_pictures() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("decoded-room").unwrap();
    let clip = dir.join("clip.mp4");
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=320x240:rate=30000/1001")
        .args(["-frames:v", "60", "-c:v", "libx264", "-pix_fmt", "yuv420p"])
        .arg(&clip)
        .status()
        .unwrap();
    assert!(made.success());
    assert_eq!(active_frame_budget(), FRAME_BUDGET);

    let mut least = usize::MAX;
    let mut seen = |done: f32| {
        // (The last is told when the pictures are over.)
        if done < 1.0 {
            least = least.min(active_frame_budget());
        }
    };
    for_a_dvd(&clip, &dir.join("video.m2v"), &mut seen).unwrap();
    assert!(least >= FRAME_BUDGET + (384 << 20), "DVD: {least}");
    assert_eq!(active_frame_budget(), FRAME_BUDGET);

    let mut least = usize::MAX;
    let mut seen = |done: f32| {
        if done > 0.0 && done < 1.0 {
            least = least.min(active_frame_budget());
        }
    };
    let options = HdOptions {
        width: 1280,
        height: 720,
        fps_num: 60_000,
        fps_den: 1001,
        target_kbps: 8_000,
        max_kbps: 20_000,
        codec: HdCodec::Mpeg2,
        quality: disccraft_transcode::BEST_QUALITY,
        rendering: disccraft_transcode::Rendering::default(),
        mode: RateMode::Vbr,
        interlaced: false,
        wide: false,
    };
    let (es, index) = (dir.join("video.es"), dir.join("video.idx"));
    transcode_h264(&clip, &es, &index, &options, &mut seen).unwrap();
    assert!(least >= FRAME_BUDGET + (384 << 20), "Blu-ray: {least}");
    assert_eq!(active_frame_budget(), FRAME_BUDGET);

    no_more_than_eight_at_a_time(&clip, &dir);
}

fn for_a_dvd(
    clip: &Path,
    out: &Path,
    progress: &mut dyn FnMut(f32),
) -> Result<u64, TranscodeError> {
    let options = TranscodeOptions {
        standard: Standard::Ntsc,
        video_bitrate: 4_000_000,
        ..TranscodeOptions::default()
    };
    transcode_video(clip, out, &options, progress)
}

/// Eight conversions held at a picture of theirs; the ninth does not begin, and is stopped as it waits.
fn no_more_than_eight_at_a_time(clip: &Path, dir: &Path) {
    let (begun, begins) = mpsc::channel();
    let (ended, ends) = mpsc::channel();
    let mut held = Vec::new();
    let mut start = |number: usize| {
        let (go, goes) = mpsc::channel::<()>();
        held.push(go);
        let (begun, ended) = (begun.clone(), ended.clone());
        let (clip, out) = (clip.to_path_buf(), dir.join(format!("{number}.m2v")));
        std::thread::spawn(move || {
            let mut first = true;
            let made = for_a_dvd(&clip, &out, &mut |_| {
                if std::mem::take(&mut first) {
                    let _ = begun.send(number);
                    let _ = goes.recv_timeout(WAIT);
                }
            });
            let _ = ended.send((number, made));
        });
    };
    (0..8).for_each(&mut start);
    let mut numbers: Vec<usize> = (0..8).map(|_| begins.recv_timeout(WAIT).unwrap()).collect();
    numbers.sort_unstable();
    assert_eq!(numbers, (0..8).collect::<Vec<_>>());
    start(8);
    let ninth = begins.recv_timeout(Duration::from_secs(1));
    assert!(ninth.is_err(), "the ninth waits: {ninth:?}");
    disccraft_transcode::request_stop();
    let first = ends.recv_timeout(WAIT);
    drop(held);
    let others: Vec<_> = (0..8).map(|_| ends.recv_timeout(WAIT).unwrap()).collect();
    disccraft_transcode::clear_stop();
    for (_, made) in [first.unwrap()].iter().chain(&others) {
        assert!(matches!(made, Err(TranscodeError::Stopped)), "{made:?}");
    }
    assert_eq!(others.iter().filter(|(number, _)| *number == 8).count(), 0);
    assert_eq!(active_frame_budget(), FRAME_BUDGET);
}
