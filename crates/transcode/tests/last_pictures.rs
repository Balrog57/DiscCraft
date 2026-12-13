//! M6.827: an MP4 file whose B pictures hold its pictures back and that has no edit list (a fragmented recording, or a
//! file whose program leaves the list out) starts its pictures two frames behind its sound, and is as long as its last
//! one is shown: the last two pictures were left out. ffmpeg makes the files; skipped without it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::path::Path;
use std::process::Command;

use disccraft_test_support::{TempDir, ffmpeg};
use disccraft_transcode::{
    FrameReader, RateMode, TranscodeOptions, probe_audio_seconds, probe_video,
    seconds_without_the_last_pictures, transcode,
};

/// The pictures of each file.
const PICTURES: usize = 42;

fn seconds(frames: usize) -> f64 {
    frames as f64 * 1001.0 / 30_000.0
}

/// How bright picture `index` is.
fn level(index: usize) -> u8 {
    u8::try_from(40 + index % 8 * 25).unwrap()
}

/// [`PICTURES`] pictures, each of one [`level`], with a tone that goes on after them, in the MP4 `out` written with
/// `flags`.
fn make(ffmpeg: &Path, out: &Path, flags: &[&str]) {
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(
            "nullsrc=s=320x180:r=30000/1001,format=yuv420p,geq=lum='40+25*mod(N\\,8)':cb=128:cr=128",
        )
        .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=1.6"])
        .args(["-frames:v", "42", "-c:v", "libx264", "-preset", "fast"])
        .args(["-qp", "10", "-bf", "2", "-g", "20", "-c:a", "aac"])
        .args(flags)
        .arg(out)
        .status()
        .unwrap();
    assert!(made.success(), "{}", out.display());
}

/// The pictures of the DVD made of `input`, each as its index modulo eight.
fn shown(input: &Path) -> Vec<usize> {
    let (video, sound) = (input.with_extension("m2v"), input.with_extension("wav"));
    let options = TranscodeOptions {
        quality: 1,
        mode: RateMode::Vbr,
        ..TranscodeOptions::default()
    };
    let summary = transcode(input, &video, &sound, &options, &mut |_| {}).unwrap();
    let reader = FrameReader::open(&video).unwrap();
    (0..summary.frames)
        .map(|frame| {
            let seconds = (frame as f64 + 0.5) * 1001.0 / 30_000.0;
            let (_, _, rgb) = reader.frame(seconds).unwrap();
            let found = rgb[(240 * 720 + 360) * 3];
            // Studio levels made 0 to 255.
            let shown = |index: usize| (f64::from(level(index)) - 16.0) * 255.0 / 219.0;
            (0..8)
                .min_by(|one, other| {
                    let off = |index: usize| (shown(index) - f64::from(found)).abs();
                    off(*one).total_cmp(&off(*other))
                })
                .unwrap()
        })
        .collect()
}

#[test]
fn the_last_pictures_of_an_mp4_without_an_edit_list_go_on_the_disc() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("last-pictures").unwrap();
    for (name, flags) in [
        ("fragmented", ["-movflags", "frag_keyframe+empty_moov"]),
        ("no-edit-list", ["-use_editlist", "0"]),
    ] {
        let video = dir.path().join(format!("{name}.mp4"));
        make(&ffmpeg, &video, &flags);
        // It was as long as its pictures are together.
        let before = seconds_without_the_last_pictures(&video).unwrap();
        assert!(
            (before - seconds(PICTURES)).abs() < 1e-3,
            "{name}: {before}"
        );
        let probe = probe_video(&video).unwrap();
        assert!(
            (probe.seconds - seconds(PICTURES + 2)).abs() < 1e-3,
            "{name}: {probe:?}"
        );
        assert!((probe_audio_seconds(&video).unwrap() - probe.seconds).abs() < 1e-9);
        // The first picture is shown from the start on, two frames early.
        let wanted: Vec<usize> = [0, 0]
            .into_iter()
            .chain(0..PICTURES)
            .map(|index| index % 8)
            .collect();
        assert_eq!(shown(&video), wanted, "{name}");
    }
    // A file that says where its picture starts is as it was.
    let video = dir.path().join("usual.mp4");
    make(&ffmpeg, &video, &["-movflags", "+faststart"]);
    assert_eq!(seconds_without_the_last_pictures(&video), None);
    let probe = probe_video(&video).unwrap();
    assert!(
        (probe.seconds - seconds(PICTURES)).abs() < 1e-3,
        "{probe:?}"
    );
    let wanted: Vec<usize> = (0..PICTURES).map(|index| index % 8).collect();
    assert_eq!(shown(&video), wanted);
}
