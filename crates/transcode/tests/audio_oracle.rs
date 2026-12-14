//! M6.728: the sound of every kind of file DiscCraft reads comes out as ffmpeg decodes it. ffmpeg (the oracle, AGENTS.md
//! rule 9) makes three seconds of a 997 Hz tone in each container and codec, and decodes it to 48 kHz as the reference;
//! [`disccraft_transcode::transcode_audio`] converts it, and its first channel has to line up with the reference to
//! the sample, as clean as the codec and the 16-bit WAV allow, and not be shorter. The libraries that read the files
//! follow their upstream heads (craft-libs, FilmCraft): a container whose sound starts to move, skip or overlap fails
//! here (as Matroska PCM and FLAC did, M12.67 / M9.122). Skipped without ffmpeg.
//!
//! M9.132: Vorbis in Matroska and WebM, its packets placed back to back (FilmCraft placed them at their rounded
//! millisecond timestamps, storytold/filmcraft#5704 / #5717, M9.128).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::{Path, PathBuf};
use std::process::Command;

use disccraft_test_support::{TempDir, ffmpeg, ffmpeg_from, fixtures};

/// The file `name` in the fixtures: three seconds of 997 Hz in stereo (mono when `mono`) at `rate` Hz, encoded by
/// ffmpeg with `encode` (its codec and format arguments). Made once; made beside it and moved into place, as another
/// test binary may make it at the same time.
fn fixture(ffmpeg: &Path, name: &str, rate: u32, mono: bool, encode: &[&str]) -> PathBuf {
    let path = fixtures().join("audio-oracle").join(name);
    if path.is_file() {
        return path;
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let part = disccraft_test_support::temp_path(&path);
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("sine=frequency=997:sample_rate={rate}:duration=3"))
        .args(["-ac", if mono { "1" } else { "2" }])
        .args(encode)
        .arg(&part)
        .status()
        .unwrap();
    assert!(made.success(), "ffmpeg could not make {name}");
    disccraft_test_support::into_place(&part, &path).unwrap();
    path
}

/// ffmpeg's decode of the first channel of `input` at 48 kHz.
fn reference(ffmpeg: &Path, input: &Path, dir: &Path) -> Vec<f32> {
    let out = dir.join("reference.f32");
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-i"])
        .arg(input)
        .args(["-af", "pan=mono|c0=c0", "-ar", "48000"])
        .args(["-f", "f32le", "-c:a", "pcm_f32le"])
        .arg(&out)
        .status()
        .unwrap();
    assert!(
        made.success(),
        "ffmpeg could not decode {}",
        input.display()
    );
    std::fs::read(&out)
        .unwrap()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|bytes| f32::from_le_bytes(*bytes))
        .collect()
}

/// The first channel of the 16-bit WAV at `path`, as -1..1.
fn first_channel(path: &Path) -> Vec<f32> {
    let bytes = std::fs::read(path).unwrap();
    let mut at = 12;
    let mut channels = 0_usize;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = at + 8;
        if id == b"fmt " {
            channels = usize::from(u16::from_le_bytes([bytes[body + 2], bytes[body + 3]]));
            assert_eq!(
                u16::from_le_bytes([bytes[body + 14], bytes[body + 15]]),
                16,
                "16-bit"
            );
        } else if id == b"data" {
            let end = body.saturating_add(size).min(bytes.len());
            return bytes[body..end]
                .as_chunks::<2>()
                .0
                .iter()
                .step_by(channels.max(1))
                .map(|sample| f32::from(i16::from_le_bytes(*sample)) / 32768.0)
                .collect();
        }
        at = body + size + (size & 1);
    }
    panic!("no data in {}", path.display());
}

/// How far (in samples) `ours` is from `reference`: the shift that best lines up a stretch of the middle.
fn shift(ours: &[f32], reference: &[f32]) -> i64 {
    let range = 24_000..36_000;
    (-2400_i64..=2400)
        .min_by(|&a, &b| {
            let error = |shift: i64| -> f64 {
                range
                    .clone()
                    .step_by(3)
                    .map(|i| {
                        let j = i as i64 + shift;
                        let theirs = usize::try_from(j)
                            .ok()
                            .and_then(|j| reference.get(j))
                            .copied()
                            .unwrap_or(1.0);
                        f64::from(ours[i] - theirs).powi(2)
                    })
                    .sum()
            };
            error(a).total_cmp(&error(b))
        })
        .unwrap()
}

/// The ffmpeg release from which on its decode of the fixture `name` is a reference at both ends, when not every one's is
/// (M6.972): Matroska's sound begins after the encoder's delay, and its last Vorbis packet ends where the sound does, from
/// 8.1 on; AAC in MP4 and MOV ends where its edit list does from 9.0 on (the padding of the last frame was played).
fn reference_from(name: &str) -> Option<(u32, u32)> {
    let (stem, kind) = name.split_once('.')?;
    let codec = stem.split('-').next()?.trim_end_matches(char::is_numeric);
    match kind {
        "mp4" | "m4a" | "mov" if codec == "aac" => Some((9, 0)),
        "mkv" | "webm" if !matches!(codec, "pcm" | "flac" | "opus") => Some((8, 1)),
        _ => None,
    }
}

/// Converts the fixture and compares it with ffmpeg's decode: no shift, a signal-to-error ratio of at least
/// `least_db`, and not shorter than the reference (a few ms longer is the codec's last frame or padding).
fn check(name: &str, rate: u32, mono: bool, encode: &[&str], least_db: f64) {
    let found = reference_from(name).map_or_else(ffmpeg, ffmpeg_from);
    let Some(ffmpeg) = found else {
        println!("skipped: no ffmpeg to compare {name} with");
        return;
    };
    let input = fixture(&ffmpeg, name, rate, mono, encode);
    let dir = TempDir::new("audio-oracle").unwrap();
    let theirs = reference(&ffmpeg, &input, &dir);
    let wav = dir.join("ours.wav");
    disccraft_transcode::transcode_audio(&input, &wav, None).unwrap();
    let ours = first_channel(&wav);
    assert!(
        ours.len() + 48 >= theirs.len(),
        "{name}: {} samples, ffmpeg {}",
        ours.len(),
        theirs.len()
    );
    assert_eq!(shift(&ours, &theirs), 0, "{name}: moved against ffmpeg's");
    let (signal, error) = (4800..theirs.len().min(ours.len()) - 4800)
        .map(|i| {
            (
                f64::from(theirs[i]).powi(2),
                f64::from(ours[i] - theirs[i]).powi(2),
            )
        })
        .fold((0.0, 0.0), |(s, e), (a, b)| (s + a, e + b));
    let db = 10.0 * (signal / error.max(1e-20)).log10();
    println!(
        "{name}: {db:.1} dB, {} samples (ffmpeg {})",
        ours.len(),
        theirs.len()
    );
    assert!(db >= least_db, "{name}: {db:.1} dB against ffmpeg's decode");
}

/// One test a file: `name`, its rate, mono or not, ffmpeg's arguments, the least signal-to-error ratio.
macro_rules! oracle {
    ($($test:ident: $name:literal, $rate:literal, $mono:literal, [$($arg:literal),*], $db:literal;)*) => {
        $(
            #[test]
            fn $test() {
                check($name, $rate, $mono, &[$($arg),*], $db);
            }
        )*
    };
}

// The 16-bit WAV DiscCraft writes holds a tone of this level to about 77 dB; 60 dB leaves room for the codecs and the
// resampling of 44.1 and 96 kHz, and the 8-bit source is 49 dB itself.
oracle! {
    wav_16_bit: "s16.wav", 48000, false, ["-c:a", "pcm_s16le"], 60.0;
    wav_24_bit: "s24.wav", 48000, false, ["-c:a", "pcm_s24le"], 60.0;
    wav_float: "f32.wav", 48000, false, ["-c:a", "pcm_f32le"], 60.0;
    wav_8_bit_mono_44k: "u8-44.wav", 44100, true, ["-c:a", "pcm_u8"], 40.0;
    wav_44k: "s16-44.wav", 44100, false, ["-c:a", "pcm_s16le"], 60.0;
    wav_96k: "s24-96.wav", 96000, false, ["-c:a", "pcm_s24le"], 60.0;
    aiff: "s16be.aiff", 44100, false, ["-c:a", "pcm_s16be"], 60.0;
    flac_44k: "flac44.flac", 44100, false, ["-c:a", "flac"], 60.0;
    flac_24_bit: "flac24.flac", 48000, false, ["-c:a", "flac", "-sample_fmt", "s32"], 60.0;
    alac_m4a: "alac.m4a", 44100, false, ["-c:a", "alac"], 60.0;
    aac_m4a: "aac.m4a", 48000, false, ["-c:a", "aac", "-b:a", "192k"], 60.0;
    aac_mp4_44k: "aac44.mp4", 44100, false, ["-c:a", "aac", "-b:a", "192k"], 60.0;
    aac_mov: "aac.mov", 48000, false, ["-c:a", "aac", "-b:a", "192k"], 60.0;
    aac_ts: "aac.ts", 48000, false, ["-c:a", "aac", "-b:a", "192k", "-f", "mpegts"], 60.0;
    aac_mkv: "aac.mkv", 48000, false, ["-c:a", "aac", "-b:a", "192k"], 60.0;
    ac3_raw: "ac3.ac3", 48000, false, ["-c:a", "ac3", "-b:a", "192k"], 60.0;
    ac3_mkv: "ac3.mkv", 48000, false, ["-c:a", "ac3", "-b:a", "192k"], 60.0;
    ac3_program_stream: "ac3.mpg", 48000, false, ["-c:a", "ac3", "-b:a", "192k", "-f", "vob"], 60.0;
    ac3_ts: "ac3.ts", 48000, false, ["-c:a", "ac3", "-b:a", "192k", "-f", "mpegts"], 60.0;
    eac3_mkv: "eac3.mkv", 48000, false, ["-c:a", "eac3", "-b:a", "192k"], 60.0;
    mp2_raw: "mp2.mp2", 48000, false, ["-c:a", "mp2", "-b:a", "224k"], 60.0;
    mp2_program_stream: "mp2.mpg", 48000, false, ["-c:a", "mp2", "-b:a", "224k", "-f", "mpeg"], 60.0;
    mp2_ts: "mp2.ts", 48000, false, ["-c:a", "mp2", "-b:a", "224k", "-f", "mpegts"], 60.0;
    mp3_44k: "mp3-44.mp3", 44100, false, ["-c:a", "libmp3lame", "-b:a", "192k"], 60.0;
    mp3_48k: "mp3-48.mp3", 48000, false, ["-c:a", "libmp3lame", "-b:a", "192k"], 60.0;
    mp3_avi: "mp3.avi", 44100, false, ["-c:a", "libmp3lame", "-b:a", "192k"], 60.0;
    mp3_mkv: "mp3.mkv", 44100, false, ["-c:a", "libmp3lame", "-b:a", "192k"], 60.0;
    opus_ogg: "opus.opus", 48000, false, ["-c:a", "libopus", "-b:a", "160k"], 60.0;
    opus_webm: "opus.webm", 48000, false, ["-c:a", "libopus", "-b:a", "160k"], 60.0;
    vorbis_ogg: "vorbis.ogg", 44100, false, ["-c:a", "libvorbis", "-b:a", "160k"], 60.0;
    vorbis_mkv: "vorbis.mkv", 48000, false, ["-c:a", "libvorbis", "-b:a", "160k"], 60.0;
    vorbis_webm: "vorbis.webm", 48000, false, ["-c:a", "libvorbis", "-b:a", "160k"], 60.0;
    vorbis_mkv_44k_mono: "vorbis-44-mono.mkv", 44100, true, ["-c:a", "libvorbis", "-b:a", "96k"], 60.0;
    pcm_mkv: "pcm.mkv", 48000, false, ["-c:a", "pcm_s16le"], 60.0;
    flac_mkv: "flac.mkv", 44100, false, ["-c:a", "flac"], 60.0;
    pcm_big_endian_mov: "pcm-be.mov", 48000, false, ["-c:a", "pcm_s16be"], 60.0;
    pcm_24_bit_mov: "pcm24.mov", 48000, false, ["-c:a", "pcm_s24le"], 60.0;
    pcm_avi: "pcm.avi", 48000, false, ["-c:a", "pcm_s16le"], 60.0;
    lpcm_vob: "lpcm.vob", 48000, false, ["-c:a", "pcm_dvd", "-f", "vob"], 60.0;
}
