//! M6.846: the monitor and the Project Preview show the pictures the disc does, also of a file whose times are rounded to
//! milliseconds: at 30 frames a second on an NTSC disc (29.97), one picture has to be left out every 33 seconds, and for
//! half a second around it they showed every second or third picture twice and left another out. ffmpeg makes the file;
//! skipped without it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use disccraft_engine::{FrameLoader, FrameRequest, Player, PlayerFrame, PlayerStatus};
use disccraft_test_support::{TempDir, ffmpeg};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const FPS: f64 = 30_000.0 / 1001.0;
const SIZE: (u32, u32) = (64, 48);

/// 34.5 seconds of pictures at 30 a second, each 5 levels brighter than the one before it, 40 times over.
fn brighter_and_brighter(ffmpeg: &Path, video: &Path) {
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("color=black:size=64x48:rate=30,geq=lum='20+5*mod(N,40)':cb=128:cr=128")
        .args(["-frames:v", "1035", "-c:v", "libx264", "-crf", "4"])
        .args(["-pix_fmt", "yuv420p"])
        .arg(video)
        .status();
    assert!(made.is_ok_and(|status| status.success()));
}

/// Which of the 40 pictures `frame` is.
fn picture(frame: &PlayerFrame) -> i64 {
    let middle = (SIZE.1 / 2 * SIZE.0 + SIZE.0 / 2) as usize * 3;
    let level = f64::from(frame.rgb[middle]) * 219.0 / 255.0 + 16.0;
    ((level - 20.0) / 5.0).round() as i64
}

fn still(loader: &FrameLoader, path: &Path, frame: i64) -> PlayerFrame {
    loader.request(FrameRequest {
        path: path.to_path_buf(),
        seconds: frame as f64 / FPS,
        size: SIZE,
        fps: FPS,
        key: (1, frame),
    });
    let asked = Instant::now();
    loop {
        if let Some((request, picture)) = loader.take()
            && request.key.1 == frame
        {
            return picture.unwrap();
        }
        assert!(asked.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn the_monitor_shows_the_pictures_of_the_disc() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("monitor-pictures").unwrap();
    let video: PathBuf = dir.path().join("30.mkv");
    brighter_and_brighter(&ffmpeg, &video);

    // Frame by frame, as the monitor stands still: from 31.7 seconds to 34.
    let loader = FrameLoader::new();
    let stills: Vec<i64> = (950..1020)
        .map(|frame| picture(&still(&loader, &video, frame)))
        .collect();
    let steps: Vec<i64> = stills
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).rem_euclid(40))
        .collect();
    let others: Vec<i64> = steps.iter().copied().filter(|step| *step != 1).collect();
    assert_eq!(others, [2], "{steps:?}");

    // And as it plays (a busy computer leaves some out): the same pictures at the same times.
    let player = Player::start_sized(video, None, 950.0 / FPS, FPS, Some(SIZE));
    let started = Instant::now();
    let mut played = Vec::new();
    while player.status() == PlayerStatus::Playing && started.elapsed() < Duration::from_secs(60) {
        if let Some(frame) = player.take_frame() {
            played.push(((frame.seconds * FPS).round() as usize, picture(&frame)));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let compared: Vec<(i64, i64)> = played
        .iter()
        .filter_map(|(at, seen)| Some((*stills.get(at.checked_sub(950)?)?, *seen)))
        .collect();
    assert!(compared.len() > 5, "{played:?}");
    assert!(
        compared.iter().all(|(still, seen)| still == seen),
        "{compared:?}"
    );
}
