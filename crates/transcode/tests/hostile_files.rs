//! Rule 1 (AGENTS.md): every byte of a source file is hostile. Small files of each container and codec DiscCraft
//! reads with its own code (AVI with FFV1, H.263, PNG, Hap, r210, r10k and
//! MPEG-2; raw DV and DV in AVI, QuickTime and MXF; Ogg Theora;
//! MPEG-2 elementary streams and program streams; raw AC-3; transport streams and Blu-ray clips with DTS; Matroska
//! and MP4 with subtitles, chapters and languages; WAV and AIFF) are damaged the ways a file can be (truncations,
//! the header bytes set to 0xFF and flipped, seeded random changes), and every reader the program runs on an import
//! (probes, first and later frames, field order, GOP starts, stream types, subtitles and their extraction, chapters,
//! languages, pixel aspect, Blu-ray PGS and DTS extraction) must answer each with a value or an error: no panic, no
//! hang. Each file is read on its own thread with a time limit, and every failure is collected before the test
//! fails, with the case that made it. ffmpeg makes the files; skipped without it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

use disccraft_test_support::{TempDir, ffmpeg};
use disccraft_transcode::BdSubtitlePart;

/// A small deterministic generator (xorshift64*), so a failing case is the same on every run.
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// Damaged copies of `bytes`, each with a description: about 60 truncations (all of the first 64 bytes' lengths
/// in steps of 4, then evenly through the file), the first 64 bytes and 32 bytes at an eighth, a quarter and a half
/// of the file set to 0xFF and flipped, and `random` copies with one to eight random bytes changed.
fn damaged(bytes: &[u8], random: usize, seed: u64) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let step = (bytes.len() / 40).max(1);
    for length in
        (0..bytes.len()).filter(|&length| (length < 64 && length % 4 == 0) || length % step == 0)
    {
        out.push((format!("cut to {length}"), bytes[..length].to_vec()));
    }
    let len = bytes.len();
    let spots = (0..64).chain(
        [len / 8, len / 4, len / 2]
            .into_iter()
            .flat_map(|from| from..from + 32),
    );
    for at in spots.filter(|&at| at < len) {
        for value in [0xFF, bytes[at] ^ 0xFF] {
            if bytes[at] != value {
                let mut changed = bytes.to_vec();
                changed[at] = value;
                out.push((format!("byte {at} = {value:#04x}"), changed));
            }
        }
    }
    let mut noise = Noise(seed | 1);
    for n in 0..random {
        let mut changed = bytes.to_vec();
        for _ in 0..1 + noise.below(8) {
            let at = noise.below(changed.len());
            changed[at] = (noise.next() & 0xFF) as u8;
        }
        out.push((format!("random {n}"), changed));
    }
    out
}

/// Everything the program reads from a source when it is imported and used.
fn read_everything(path: &Path, scratch: &Path) {
    use disccraft_transcode as t;
    let _ = t::probe_video(path);
    let _ = t::probe_seconds(path);
    let _ = t::probe_audio_seconds(path);
    let _ = t::audio_stream_count(path);
    let _ = t::first_frame(path);
    let _ = t::frame_at(path, 0.25);
    let _ = t::frame_at(path, 1.0e9);
    let _ = t::picture_decodes(path);
    let _ = t::field_type(path);
    let _ = t::kept_fields(path, (30_000, 1_001));
    let _ = t::is_film(path);
    let _ = t::mpeg2_gop_starts(path);
    let _ = t::ts_stream_types(path);
    let _ = t::file_chapters(path);
    let _ = t::audio_stream_languages(path);
    let _ = t::pixel_aspect(path);
    for subtitle in t::embedded_subtitles(path).iter().take(3) {
        let _ = t::extract_embedded_subtitle(path, subtitle.stream, scratch);
    }
    let parts = [BdSubtitlePart {
        file: path.to_path_buf(),
        from: 0,
        to: 90_000 * 3_600,
        at: 0,
    }];
    let go_on = || true;
    let _ = t::extract_bd_subtitle(&parts, 0x1200, &scratch.join("pgs.sup"), &go_on);
    let _ = t::extract_bd_dts(&parts, 0x1100, &scratch.join("dts.dts"), &go_on);
}

/// Makes `name` with ffmpeg (`args` between the inputs and the output) and reads every damaged copy of it, each on
/// a thread of its own with a time limit; fails with every case that panicked or did not come back.
fn hostile(name: &str, inputs: &[&str], args: &[&str], random: usize) {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("skipped: no ffmpeg");
        return;
    };
    let dir = TempDir::new(&format!("hostile-{}", name.replace('.', "-"))).unwrap();
    std::fs::write(
        dir.join("subs.srt"),
        "1\n00:00:00,000 --> 00:00:00,400\nHello\n\n2\n00:00:00,400 --> 00:00:00,800\nWorld\n\n",
    )
    .unwrap();
    std::fs::write(dir.join("chapters.txt"), ";FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=300\ntitle=One\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=300\nEND=800\ntitle=Two\n").unwrap();
    let clean = dir.join(name);
    let status = Command::new(ffmpeg)
        .current_dir(dir.path())
        .args(["-v", "error", "-y"])
        .args(inputs)
        .args(args)
        .arg(&clean)
        .status()
        .unwrap();
    assert!(status.success(), "ffmpeg made no {name}");
    // The clean file is read, or the damaged ones test nothing: its first picture, or (no picture) its sound.
    let sound_only = matches!(
        Path::new(name).extension().and_then(|e| e.to_str()),
        Some("ac3" | "wav" | "aiff")
    );
    if sound_only {
        assert!(
            disccraft_transcode::probe_audio_seconds(&clean).is_ok(),
            "{name}: its sound is not read"
        );
    } else {
        assert!(
            disccraft_transcode::first_frame(&clean).is_ok(),
            "{name}: its first picture is not read"
        );
    }
    let bytes = std::fs::read(&clean).unwrap();
    let extension = Path::new(name)
        .extension()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let mut failures = Vec::new();
    for (n, (what, case)) in damaged(&bytes, random, 0x686f_7374 ^ bytes.len() as u64)
        .into_iter()
        .enumerate()
    {
        // A name of its own each time: the readers remember what they learnt about a file by its path.
        let path: PathBuf = dir.join(format!("case{n}.{extension}"));
        let scratch = dir.join(format!("out{n}"));
        std::fs::write(&path, &case).unwrap();
        std::fs::create_dir_all(&scratch).unwrap();
        let (done, finished) = mpsc::channel();
        let (thread_path, thread_scratch) = (path.clone(), scratch.clone());
        let worker = std::thread::spawn(move || {
            read_everything(&thread_path, &thread_scratch);
            let _ = done.send(());
        });
        match finished.recv_timeout(Duration::from_secs(30)) {
            Ok(()) => {
                let _ = worker.join();
                let _ = std::fs::remove_file(&path);
                let _ = std::fs::remove_dir_all(&scratch);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let message = match worker.join() {
                    Err(payload) => payload
                        .downcast_ref::<String>()
                        .cloned()
                        .or_else(|| {
                            payload
                                .downcast_ref::<&str>()
                                .map(|text| (*text).to_owned())
                        })
                        .unwrap_or_default(),
                    Ok(()) => String::new(),
                };
                failures.push(format!("{name}, {what}: panicked: {message}"));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                failures.push(format!("{name}, {what}: no answer in 30 s"));
                break;
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

const PICTURE: [&str; 4] = ["-f", "lavfi", "-i", "testsrc2=size=64x48:rate=10"];
const SOUND: [&str; 4] = ["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"];

fn with_sound(picture: &str) -> Vec<&str> {
    vec![
        "-f",
        "lavfi",
        "-i",
        picture,
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000",
    ]
}

#[test]
fn hostile_avi_ffv1() {
    hostile(
        "a.avi",
        &[PICTURE, SOUND].concat(),
        &[
            "-frames:v",
            "4",
            "-shortest",
            "-c:v",
            "ffv1",
            "-c:a",
            "pcm_s16le",
        ],
        60,
    );
}

#[test]
fn hostile_avi_h263() {
    hostile(
        "a.avi",
        &["-f", "lavfi", "-i", "testsrc2=size=128x96:rate=10"],
        &["-frames:v", "4", "-c:v", "h263"],
        60,
    );
}

#[test]
fn hostile_avi_png_hap_and_10_bit_rgb() {
    for (name, codec) in [
        ("a.avi", "png"),
        ("b.avi", "hap"),
        ("c.avi", "r210"),
        ("d.avi", "r10k"),
    ] {
        hostile(name, &PICTURE, &["-frames:v", "3", "-c:v", codec], 40);
    }
}

#[test]
fn hostile_avi_mpeg2() {
    hostile(
        "a.avi",
        &[PICTURE, SOUND].concat(),
        &[
            "-frames:v",
            "4",
            "-shortest",
            "-c:v",
            "mpeg2video",
            "-c:a",
            "mp2",
        ],
        60,
    );
}

#[test]
fn hostile_dv() {
    for name in ["a.dv", "b.avi", "c.mov"] {
        hostile(
            name,
            &with_sound("testsrc2=size=720x480:rate=30000/1001"),
            &[
                "-frames:v",
                "3",
                "-shortest",
                "-c:v",
                "dvvideo",
                "-pix_fmt",
                "yuv411p",
                "-c:a",
                "pcm_s16le",
                "-ac",
                "2",
            ],
            30,
        );
    }
}

/// M6.794: the fields of these are read from their first frame and from their container's headers.
#[test]
fn hostile_interlaced_prores() {
    let small = "testsrc2=size=160x96:rate=30000/1001";
    let prores = ["-c:v", "prores_ks", "-pix_fmt", "yuv422p10le"];
    for name in ["a.mov", "b.mkv", "c.mxf"] {
        let fields = ["-vf", "setfield=bff", "-flags", "+ildct", "-frames:v", "2"];
        hostile(
            name,
            &["-f", "lavfi", "-i", small],
            &[&fields[..], &prores[..]].concat(),
            60,
        );
    }
}

#[test]
fn hostile_dv_mxf() {
    hostile(
        "a.mxf",
        &with_sound("testsrc2=size=720x576:rate=25"),
        &[
            "-frames:v",
            "3",
            "-shortest",
            "-c:v",
            "dvvideo",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "pcm_s16le",
            "-ac",
            "2",
        ],
        30,
    );
}

#[test]
fn hostile_ogg_theora() {
    hostile(
        "a.ogv",
        &[PICTURE, SOUND].concat(),
        &[
            "-frames:v",
            "4",
            "-shortest",
            "-c:v",
            "libtheora",
            "-c:a",
            "libvorbis",
        ],
        60,
    );
}

#[test]
fn hostile_mpeg2_streams() {
    hostile(
        "a.m2v",
        &PICTURE,
        &[
            "-frames:v",
            "6",
            "-c:v",
            "mpeg2video",
            "-g",
            "3",
            "-f",
            "mpeg2video",
        ],
        60,
    );
    hostile(
        "b.vob",
        &with_sound("testsrc2=size=720x480:rate=30000/1001"),
        &[
            "-frames:v",
            "6",
            "-shortest",
            "-c:v",
            "mpeg2video",
            "-g",
            "3",
            "-c:a",
            "ac3",
            "-f",
            "vob",
        ],
        40,
    );
}

#[test]
fn hostile_raw_ac3() {
    hostile("a.ac3", &SOUND, &["-t", "0.3", "-c:a", "ac3"], 60);
}

#[test]
fn hostile_transport_streams() {
    hostile(
        "a.ts",
        &[PICTURE, SOUND].concat(),
        &[
            "-frames:v",
            "6",
            "-shortest",
            "-c:v",
            "libx264",
            "-c:a",
            "ac3",
            "-f",
            "mpegts",
        ],
        40,
    );
    hostile(
        "b.m2ts",
        &[PICTURE, SOUND].concat(),
        &[
            "-frames:v",
            "6",
            "-shortest",
            "-c:v",
            "libx264",
            "-c:a",
            "dca",
            "-strict",
            "-2",
            "-f",
            "mpegts",
            "-mpegts_m2ts_mode",
            "1",
            "-streamid",
            "0:0x1011",
            "-streamid",
            "1:0x1100",
        ],
        40,
    );
}

#[test]
fn hostile_matroska_and_mp4_with_subtitles_chapters_and_languages() {
    let inputs = [
        &PICTURE[..],
        &SOUND[..],
        &["-i", "subs.srt", "-i", "chapters.txt"],
    ]
    .concat();
    let args = [
        "-frames:v",
        "8",
        "-shortest",
        "-map",
        "0:v",
        "-map",
        "1:a",
        "-map",
        "2:s",
        "-map_metadata",
        "3",
        "-map_chapters",
        "3",
        "-c:v",
        "libx264",
        "-c:a",
        "aac",
        "-metadata:s:a:0",
        "language=jpn",
    ];
    hostile(
        "a.mkv",
        &inputs,
        &[&args[..], &["-c:s", "srt"][..]].concat(),
        40,
    );
    hostile(
        "b.mp4",
        &inputs,
        &[&args[..], &["-c:s", "mov_text"][..]].concat(),
        40,
    );
}

#[test]
fn hostile_sound_files() {
    hostile("a.wav", &SOUND, &["-t", "0.3", "-c:a", "pcm_s16le"], 60);
    hostile("b.aiff", &SOUND, &["-t", "0.3", "-c:a", "pcm_s16be"], 60);
}
