//! M6.813: H.264 in a Matroska file, and in an MP4 that counts in milliseconds, made for a DVD: where 30 frames a second
//! drift past the disc's 29.97 one picture is left out (a stutter of half a second there before), and a file whose
//! pictures start a frame and a bit after its sound has every picture once (two of three were left out or shown twice).
//! ffmpeg makes the files; skipped without it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::path::Path;
use std::process::Command;

use disccraft_test_support::{TempDir, ffmpeg};
use disccraft_transcode::{FrameReader, RateMode, TranscodeOptions, times_are_rounded, transcode};

const NTSC: (u32, u32) = (30_000, 1001);

/// How bright picture `index` is.
fn level(index: usize) -> u8 {
    u8::try_from(40 + index % 8 * 25).unwrap()
}

/// `out`: four seconds of pictures, each of one [`level`], `rate` a second, `late` seconds after the start of the sound.
fn make(ffmpeg: &Path, out: &Path, rate: &str, late: &str) {
    let pictures = out.with_extension("pictures.mkv");
    let sound = out.with_extension("sound.wav");
    for (file, args) in [
        (
            &pictures,
            format!(
                "-f lavfi -i nullsrc=s=320x180:r={rate}:d=4,format=yuv420p,geq=lum='40+25*mod(N\\,8)':cb=128:cr=128 \
                 -c:v libx264 -preset ultrafast -qp 10 -bf 2"
            ),
        ),
        (
            &sound,
            "-f lavfi -i sine=frequency=440:sample_rate=48000:duration=4".to_string(),
        ),
    ] {
        let made = Command::new(ffmpeg)
            .args(["-v", "error", "-y"])
            .args(args.split_whitespace())
            .arg(file)
            .status()
            .unwrap();
        assert!(made.success(), "{}", file.display());
    }
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-itsoffset", late, "-i"])
        .arg(&pictures)
        .arg("-i")
        .arg(&sound)
        .args("-map 0:v -map 1:a -c:v copy -c:a ac3 -video_track_timescale 1000".split(' '))
        .arg(out)
        .status()
        .unwrap();
    assert!(made.success(), "{}", out.display());
}

/// The steps between the pictures 3 to 100 of the DVD made of `input` (modulo eight).
fn steps(input: &Path) -> Vec<usize> {
    let (video, sound) = (input.with_extension("m2v"), input.with_extension("wav"));
    let options = TranscodeOptions {
        quality: 1,
        mode: RateMode::Vbr,
        ..TranscodeOptions::default()
    };
    let _ = transcode(input, &video, &sound, &options, &mut |_| {}).unwrap();
    let reader = FrameReader::open(&video).unwrap();
    let pictures: Vec<usize> = (3..100)
        .map(|frame| {
            let seconds = (f64::from(frame) + 0.5) * 1001.0 / 30_000.0;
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
        .collect();
    pictures
        .windows(2)
        .map(|pair| (pair[1] + 8 - pair[0]) % 8)
        .collect()
}

#[test]
fn pictures_with_rounded_times_go_on_a_disc_one_after_the_other() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("rounded-times").unwrap();
    for extension in ["mkv", "mp4"] {
        let drift = dir.path().join(format!("drift.{extension}"));
        make(&ffmpeg, &drift, "30", "0.036");
        assert!(times_are_rounded(&drift, NTSC), "{extension}");
        let found = steps(&drift);
        let other: Vec<usize> = found.iter().copied().filter(|step| *step != 1).collect();
        assert_eq!(other, [2], "{extension}: {found:?}");

        let edge = dir.path().join(format!("edge.{extension}"));
        make(&ffmpeg, &edge, "30000/1001", "0.034");
        assert!(times_are_rounded(&edge, NTSC), "{extension}");
        assert_eq!(steps(&edge), [1; 96], "{extension}");

        let usual = dir.path().join(format!("usual.{extension}"));
        make(&ffmpeg, &usual, "30000/1001", "0");
        assert!(!times_are_rounded(&usual, NTSC), "{extension}");
    }
}

/// M6.838: an MP4 cut without converting, its edit a little before a picture (a time asked for in milliseconds), starts
/// with that picture, in the app and on the disc, and one copied out of a Matroska file (its times rounded) does so when
/// it is cut on a picture. The last picture before the cut, of another scene, was there for a frame.
#[test]
fn a_file_cut_just_before_a_picture_starts_with_it() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("cut-start").unwrap();
    let copy = |input: &Path, from: &str, out: &Path| {
        let made = Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-ss", from, "-i"])
            .arg(input)
            .args(["-c", "copy"])
            .arg(out)
            .status()
            .unwrap();
        assert!(made.success(), "{}", out.display());
    };
    let whole = dir.join("whole.mkv");
    make(&ffmpeg, &whole, "30000/1001", "0");
    let exact = dir.join("exact.mp4");
    let made = Command::new(&ffmpeg)
        .args(["-v", "error", "-y", "-r", "30000/1001", "-i"])
        .arg(&whole)
        .args(
            "-map 0:v -c:v libx264 -preset ultrafast -qp 10 -bf 2 -video_track_timescale 30000"
                .split(' '),
        )
        .arg(&exact)
        .status()
        .unwrap();
    assert!(made.success());
    // Picture 31 starts at 1.034367 s, 1.034 s in the Matroska file.
    for (input, from, name) in [
        (&exact, "1.033", "early.mp4"),
        (&whole, "1.034", "rounded.mp4"),
    ] {
        let cut = dir.join(name);
        copy(input, from, &cut);
        let source = FrameReader::open(&cut).unwrap();
        let (width, height, rgb) = source.frame(0.0).unwrap();
        let middle = (height / 2 * width + width / 2) * 3;
        let found = rgb[usize::try_from(middle).unwrap()];
        let shown = (f64::from(level(31)) - 16.0) * 255.0 / 219.0;
        assert!(
            (shown - f64::from(found)).abs() < 8.0,
            "{name}: {shown} {found}"
        );
        assert!(disccraft_transcode::started_before_its_cut(&cut), "{name}");
        let steps = steps(&cut);
        // (It is 2.97 seconds long.)
        assert!(
            steps[..80].iter().all(|step| *step == 1),
            "{name}: {steps:?}"
        );
    }
    assert!(!disccraft_transcode::started_before_its_cut(&exact));
    assert!(!disccraft_transcode::started_before_its_cut(&whole));
}
