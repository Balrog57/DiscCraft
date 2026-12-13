//! M6.731 to M6.734: a file cut short (a copy or a download that stopped, a recording whose writer stopped)
//! opens as long as what it holds and converts to its end. ffmpeg (the oracle, AGENTS.md rule 9) makes four seconds
//! of a moving test picture and a tone as an MP4 with its header at the front (`faststart`, as a download is), a
//! fragmented MP4 (as a recorder writes one to survive a crash), a Matroska file and an uncompressed AVI, and four
//! seconds of a tone as FLAC, Matroska, M4A, WAV, MP3 and Opus; each is cut at 60 % of its bytes.
//!
//! The clip has to end where the last picture ffprobe decodes from the cut file stops being shown (within 3 frames;
//! M9.149: in the file's time, which for a fragmented file without an edit list starts at its reordering delay, and
//! counting the gaps a cut leaves where it drops B pictures, which the picture before them fills), every frame of it
//! has to convert, the picture has to move up to its last second (30 frames: the media reader takes the cut for an error,
//! not for the end of the file, so the pictures its decoder reads ahead for, to put B pictures in order and to keep
//! its threads busy, are not given, and the picture stops there; how far it gets varies with the threads, 7 to 15
//! frames here; ffmpeg gives them), and the sound has to convert. Before, the MP4s opened at the header's four
//! seconds and failed with "truncated data" at the cut, the Matroska file opened at four seconds with the picture
//! frozen and the sound silent after the cut, the AVI failed at its last, cut frame, and the FLAC and the Matroska
//! sound kept their headers' lengths, silent after the cut. A sound file has to open as long as the sound ffmpeg
//! decodes from it (within 0.1 s: a cut MP3 ends 50 ms before ffmpeg's decode, the others within 25 ms), the tone
//! to its end. Skipped without ffmpeg and ffprobe.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;

use disccraft_test_support::{TempDir, ffmpeg, ffprobe, fixtures};

/// Makes `name` in the fixtures with ffmpeg and `options` (beside it first, then moved into place), unless it is there.
fn whole(ffmpeg: &Path, name: &str, options: &[&str]) -> PathBuf {
    let path = fixtures().join("cut-files").join(name);
    if path.is_file() {
        return path;
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let part = disccraft_test_support::temp_path(&path);
    let status = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=320x180:rate=30000/1001:duration=4")
        .args(["-f", "lavfi", "-i", "sine=frequency=1000:duration=4"])
        .args(options)
        .arg(&part)
        .status()
        .unwrap();
    assert!(status.success(), "ffmpeg could not make {name}");
    disccraft_test_support::into_place(&part, &path).unwrap();
    path
}

/// The pictures ffprobe decodes from the video of `path`, and where the last of them stops being shown (seconds).
fn decoded_pictures(ffprobe: &Path, path: &Path) -> (u64, f64) {
    let output = Command::new(ffprobe)
        .args(["-v", "error", "-select_streams", "v:0"])
        .args([
            "-show_entries",
            "frame=best_effort_timestamp_time,duration_time",
        ])
        .args(["-of", "compact=p=0"])
        .arg(path)
        .output()
        .unwrap();
    let mut pictures = 0;
    let mut end = 0.0_f64;
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let field = |key: &str| {
            line.split('|')
                .find_map(|pair| pair.strip_prefix(key)?.strip_prefix('='))
                .and_then(|value| value.trim().parse::<f64>().ok())
        };
        let Some(at) = field("best_effort_timestamp_time") else {
            continue;
        };
        pictures += 1;
        end = end.max(at + field("duration_time").unwrap_or(1001.0 / 30_000.0));
    }
    assert!(
        pictures > 0,
        "ffprobe decoded no picture from {}",
        path.display()
    );
    (pictures, end)
}

/// Cuts the file `name` (made with `options`) at 60 % and checks it converts as long as it holds.
fn check(name: &str, options: &[&str]) {
    let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg(), ffprobe()) else {
        eprintln!("ffmpeg or ffprobe not found: skipped");
        return;
    };
    let whole = whole(&ffmpeg, name, options);
    assert!(!disccraft_transcode::is_cut_short(&whole));
    let dir = TempDir::new("cut-files").unwrap();
    let cut = dir.path().join(name);
    let bytes = std::fs::read(&whole).unwrap();
    std::fs::write(&cut, &bytes[..bytes.len() * 6 / 10]).unwrap();
    assert!(disccraft_transcode::is_cut_short(&cut));

    let (decoded, end) = decoded_pictures(&ffprobe, &cut);
    let expected = (end * 30_000.0 / 1001.0).round() as u64;
    let seconds = disccraft_transcode::FrameReader::open(&cut)
        .unwrap()
        .duration_seconds();
    let frames = (seconds * 30_000.0 / 1001.0).round() as u64;
    assert!(
        frames.abs_diff(expected) <= 3,
        "{name}: {seconds:.3} s ({frames} frames) for ffprobe's last picture ending at {end:.3} s ({expected} frames)"
    );

    let mut pictures = Vec::new();
    disccraft_transcode::for_each_frame(
        &cut,
        disccraft_transcode::Standard::Ntsc,
        frames,
        true,
        &mut |_, rgb| {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            rgb.hash(&mut hasher);
            pictures.push(hasher.finish());
            Ok(())
        },
    )
    .unwrap_or_else(|error| panic!("{name}: the picture did not convert: {error}"));
    assert_eq!(pictures.len() as u64, frames, "{name}");
    // The test picture moves every frame: at most the last second repeats.
    let moved = pictures.windows(2).rposition(|pair| pair[0] != pair[1]);
    assert!(
        moved.is_some_and(|last| last + 2 + 30 >= pictures.len()),
        "{name}: the picture stops moving at frame {moved:?} of {}",
        pictures.len()
    );

    eprintln!(
        "{name}: {frames} frames (ffprobe: {decoded} pictures, the last ending at frame {expected}), the picture moving to frame {}",
        moved.unwrap_or(0) + 1
    );
    let wav = dir.path().join("sound.wav");
    let written = disccraft_transcode::transcode_audio(&cut, &wav, None)
        .unwrap_or_else(|error| panic!("{name}: the sound did not convert: {error}"));
    assert!(
        (written - seconds).abs() < 0.05,
        "{name}: {written:.3} s of sound for {seconds:.3} s"
    );
}

#[test]
fn an_mp4_with_its_header_in_front() {
    check(
        "faststart.mp4",
        &[
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-g",
            "30",
            "-c:a",
            "aac",
            "-movflags",
            "+faststart",
        ],
    );
}

#[test]
fn a_fragmented_mp4() {
    check(
        "fragmented.mp4",
        &[
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-g",
            "30",
            "-c:a",
            "aac",
            "-movflags",
            "frag_keyframe+empty_moov",
        ],
    );
}

#[test]
fn a_matroska_file() {
    check(
        "matroska.mkv",
        &[
            "-c:v", "libx264", "-preset", "veryfast", "-g", "30", "-c:a", "aac",
        ],
    );
}

/// M6.733: an AVI of uncompressed video and PCM sound (as a capture card's): its last, cut frame failed the
/// conversion ("frame ... is too short").
#[test]
fn an_uncompressed_avi() {
    check(
        "uncompressed.avi",
        &[
            "-c:v",
            "rawvideo",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "pcm_s16le",
        ],
    );
}

/// The seconds of sound ffmpeg decodes from `path` (its first channel at 48 kHz, as 16-bit samples).
fn decoded_seconds(ffmpeg: &Path, path: &Path) -> f64 {
    let output = Command::new(ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-ac", "1", "-ar", "48000", "-f", "s16le", "-"])
        .output()
        .unwrap();
    output.stdout.len() as f64 / 2.0 / 48_000.0
}

/// Makes the sound file `name` (four seconds of a tone, with ffmpeg and `options`), cuts it at 60 % and checks it opens
/// as long as the sound ffmpeg decodes from it, and converts with the tone to its end.
fn check_sound(name: &str, options: &[&str]) {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found: skipped");
        return;
    };
    let path = fixtures().join("cut-files").join(name);
    if !path.is_file() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let part = disccraft_test_support::temp_path(&path);
        let status = Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg("sine=frequency=1000:duration=4")
            .args(["-ac", "2"])
            .args(options)
            .arg(&part)
            .status()
            .unwrap();
        assert!(status.success(), "ffmpeg could not make {name}");
        disccraft_test_support::into_place(&part, &path).unwrap();
    }
    let dir = TempDir::new("cut-sound").unwrap();
    let cut = dir.path().join(name);
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&cut, &bytes[..bytes.len() * 6 / 10]).unwrap();
    let expected = decoded_seconds(&ffmpeg, &cut);
    let seconds = disccraft_transcode::AudioReader::open(&cut)
        .unwrap()
        .duration_seconds();
    assert!(
        (seconds - expected).abs() < 0.1,
        "{name}: {seconds:.3} s for the {expected:.3} s ffmpeg decodes"
    );
    let wav = dir.path().join("sound.wav");
    disccraft_transcode::transcode_audio(&cut, &wav, None)
        .unwrap_or_else(|error| panic!("{name}: the sound did not convert: {error}"));
    let wav = std::fs::read(&wav).unwrap();
    let data = wav.windows(4).position(|bytes| bytes == b"data").unwrap() + 8;
    let left: Vec<i16> = wav[data..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|frame| i16::from_le_bytes([frame[0], frame[1]]))
        .collect();
    let sounding = left.iter().rposition(|sample| sample.unsigned_abs() > 300);
    let to = sounding.unwrap_or(0) as f64 / 48_000.0;
    eprintln!("{name}: {seconds:.3} s ({expected:.3} s by ffmpeg), the tone to {to:.3} s");
    assert!(
        to > seconds - 0.05,
        "{name}: the tone stops at {to:.3} s of {seconds:.3} s"
    );
}

/// M6.734: FLAC keeps the whole recording's length in its header (STREAMINFO): a FLAC file cut short was silent from
/// the cut to there.
#[test]
fn a_flac_file() {
    check_sound("tone.flac", &["-c:a", "flac"]);
}

/// M6.734: a Matroska file of sound alone kept its header's Duration, silent from the cut.
#[test]
fn a_matroska_file_of_sound() {
    check_sound("tone.mka", &["-c:a", "aac"]);
}

/// The other sound files read as long as they hold (as before): an M4A with its header in front (M6.732), WAV, MP3
/// and Opus.
#[test]
fn other_sound_files() {
    check_sound("tone.m4a", &["-c:a", "aac", "-movflags", "+faststart"]);
    check_sound("tone.wav", &["-c:a", "pcm_s16le"]);
    check_sound("tone.mp3", &["-c:a", "libmp3lame", "-b:a", "192k"]);
    check_sound("tone.opus", &["-c:a", "libopus"]);
}
