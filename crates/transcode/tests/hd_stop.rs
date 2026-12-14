//! M6.349: an HD encode that stops part way (the Progress panel's Stop, or an encode error) returns at once
//! instead of hanging: the decoding thread, a few pictures ahead, is let go. Before the fix it waited forever on
//! its full channel. M6.1050: so does one of several stretches at a time, stopped while they are looked at, while they are
//! encoded, and when all of them are but for the writing. ffmpeg makes the source (skipped without it).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use disccraft_test_support::ffmpeg;
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

use disccraft_transcode::hd::{HdCodec, HdOptions, transcode_h264};
use disccraft_transcode::{RateMode, TranscodeError};

#[test]
fn a_stopped_hd_encode_returns_instead_of_hanging() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = env::temp_dir().join(format!("disccraft-hd-stop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // 30 pictures a second, four seconds of them; and 12 a second for 40, which are four stretches.
    let few = made(&ffmpeg, &dir, ("1280x720", "30000/1001", 4));
    let many = made(&ffmpeg, &dir, ("320x256", "12", 40));
    let results: Vec<_> = [0.0, 0.99]
        .map(|fraction| stopped(&few, (1280, 720), (60_000, 1001), fraction))
        .into_iter()
        // At the first picture that is looked at, near the end of that and at it, in the middle of the encoding and at its end.
        // On a computer of many cores the stretches have all ended by the time it asks; it is stopped all the same.
        .chain(
            [0.0, 0.19, 0.2, 0.4, 0.99]
                .map(|fraction| stopped(&many, (320, 256), (12, 1), fraction)),
        )
        .collect();
    let _ = std::fs::remove_dir_all(&dir);
    // Their readers have no more room for decoded pictures than before.
    let room = filmcraft_codecs::gop::active_frame_budget();
    assert_eq!(room, filmcraft_codecs::FRAME_BUDGET);
    for result in results {
        assert!(
            matches!(result, Ok(Err(TranscodeError::Stopped))),
            "{result:?}"
        );
    }
}

/// `seconds` of moving pictures of `size`, `rate` a second.
fn made(ffmpeg: &Path, dir: &Path, (size, rate, seconds): (&str, &str, u32)) -> PathBuf {
    let source = dir.join(format!("{size}.mp4"));
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=s={size}:r={rate}"))
        .args(["-t", &seconds.to_string(), "-c:v", "libx264"])
        .args(["-preset", "ultrafast", "-pix_fmt", "yuv420p"])
        .arg(&source)
        .status()
        .unwrap();
    assert!(made.success());
    source
}

/// What an encode of `source` says that is stopped once it is past `fraction` of it.
fn stopped(
    source: &Path,
    (width, height): (u32, u32),
    (fps_num, fps_den): (u32, u32),
    fraction: f32,
) -> Result<Result<u64, TranscodeError>, mpsc::RecvTimeoutError> {
    let (done, finished) = mpsc::channel();
    let input = source.to_path_buf();
    // On a thread of its own, so a hang fails the test instead of holding it up.
    std::thread::spawn(move || {
        let options = HdOptions {
            width,
            height,
            fps_num,
            fps_den,
            target_kbps: 6_000,
            max_kbps: 20_000,
            codec: HdCodec::H264,
            quality: disccraft_transcode::BEST_QUALITY,
            rendering: disccraft_transcode::Rendering::default(),
            mode: RateMode::Vbr,
            interlaced: false,
            wide: false,
        };
        let (es, index) = (input.with_extension("es"), input.with_extension("idx"));
        // Stop once the first picture is encoded: the decoder is then ahead, its channel full.
        let mut asked = false;
        let result = transcode_h264(&input, &es, &index, &options, &mut |done| {
            if !asked && done >= fraction {
                asked = true;
                std::thread::sleep(Duration::from_millis(500));
                disccraft_transcode::request_stop();
            }
        });
        let _ = done.send(result);
    });
    let result = finished.recv_timeout(Duration::from_secs(120));
    disccraft_transcode::clear_stop();
    result
}
