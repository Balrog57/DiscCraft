//! Rule 1 (AGENTS.md): DV bytes are hostile. Frames ffmpeg makes (525/60 4:1:1, 625/50 4:2:0, DV50 4:2:2, with
//! sound; DVCPRO HD 1080/60i and 1080/50i with sound, 720/60p without, M6.712) are damaged every way a file can be
//! (truncations at every DIF block of the header section and about 150 more, the IDs and first packs of the header,
//! subcode and VAUX blocks set to 0x00, 0xFF and flipped, each AAUX pack byte of the first sequence changed, seeded
//! random changes) and the reader must answer each with a header, a picture of a DV size and sound of a DV rate, or
//! an error: no panic, no hang. ffmpeg makes the frames; skipped without it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use disccraft_test_support::{TempDir, ffmpeg};
use std::process::Command;
use std::time::{Duration, Instant};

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

/// Damaged copies of a DV frame (see the module comment).
fn corruptions(frame: &[u8], random: usize, seed: u64) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let step = (frame.len() / 150).max(80);
    for length in (0..frame.len())
        .filter(|&length| (length < 6 * 80 && length % 8 == 0) || length % step == 0)
    {
        out.push(frame[..length].to_vec());
    }
    // The header (block 0), subcode (1–2) and VAUX (3–5) blocks of the first DIF sequence: each block's ID and first
    // pack.
    let head = (0..6).flat_map(|block| block * 80..block * 80 + 8);
    for at in head.filter(|&at| at < frame.len()) {
        for value in [0x00, 0xFF, frame[at] ^ 0xFF] {
            if frame[at] != value {
                let mut changed = frame.to_vec();
                changed[at] = value;
                out.push(changed);
            }
        }
    }
    // The audio blocks of the first sequence: blocks 6, 22, 38, ... (one in every 16 from 6), their pack bytes.
    for block in (6..150).step_by(16) {
        for at in block * 80 + 3..block * 80 + 8 {
            if let Some(&byte) = frame.get(at) {
                for value in [0xFF, byte ^ 0xFF] {
                    let mut changed = frame.to_vec();
                    changed[at] = value;
                    out.push(changed);
                }
            }
        }
    }
    let mut noise = Noise(seed | 1);
    for _ in 0..random {
        let mut changed = frame.to_vec();
        for _ in 0..1 + noise.below(16) {
            let at = noise.below(changed.len());
            changed[at] = (noise.next() & 0xFF) as u8;
        }
        out.push(changed);
    }
    out
}

/// The first frame of a DV file ffmpeg makes (with sound but for 720 lines, which ffmpeg writes without).
fn first_frame(dir: &TempDir, name: &str, size: &str, rate: &str, pixels: &str) -> Option<Vec<u8>> {
    let ffmpeg = ffmpeg()?;
    let path = dir.join(format!("{name}.dv"));
    let sound = !size.ends_with("x720");
    let mut command = Command::new(ffmpeg);
    let _ = command
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size={size}:rate={rate}"));
    if sound {
        let _ = command.args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"]);
    }
    let _ = command.args(["-frames:v", "3", "-c:v", "dvvideo", "-pix_fmt", pixels]);
    if sound {
        let _ = command.args(["-c:a", "pcm_s16le", "-ac", "2"]);
    }
    let status = command.args(["-f", "dv"]).arg(&path).status().ok()?;
    assert!(status.success(), "ffmpeg made no {name}");
    let bytes = std::fs::read(&path).unwrap();
    let frame = disccraft_dv::header(&bytes).unwrap().frame_bytes();
    Some(bytes[..frame].to_vec())
}

fn read_safely(frame: &[u8]) {
    let started = Instant::now();
    let _ = disccraft_dv::sniff(frame);
    let _ = disccraft_dv::header(frame);
    if let Ok(picture) = disccraft_dv::decode_video(frame) {
        assert!(
            picture.width <= 1_440 && picture.height <= 1_080,
            "{}x{}",
            picture.width,
            picture.height
        );
        let pixels = picture.width * picture.height;
        assert!(
            picture.y.len() <= pixels && picture.cb.len() <= pixels && picture.cr.len() <= pixels
        );
    }
    for pair in 0..5 {
        if let Ok(Some(audio)) = disccraft_dv::decode_audio_pair(frame, pair) {
            assert!(
                matches!(audio.sample_rate, 32_000 | 44_100 | 48_000),
                "{} Hz",
                audio.sample_rate
            );
            assert!(audio.channels.len() <= 4);
            for channel in &audio.channels {
                // At most a frame of 48 kHz sound at 25 frames a second, with room for the AAUX count.
                assert!(channel.len() <= 2_000, "{} samples", channel.len());
            }
        }
    }
    let _ = disccraft_dv::decode_audio(frame);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "a damaged frame of {} bytes took {:?}",
        frame.len(),
        started.elapsed()
    );
}

#[test]
fn damaged_dv_frames_are_refused_or_read_safely() {
    let dir = TempDir::new("dv-hostile").unwrap();
    let cases = [
        ("ntsc", "720x480", "30000/1001", "yuv411p", 60),
        ("pal", "720x576", "25", "yuv420p", 60),
        ("dv50", "720x480", "30000/1001", "yuv422p", 30),
        ("hd1080i60", "1280x1080", "30000/1001", "yuv422p", 20),
        ("hd1080i50", "1440x1080", "25", "yuv422p", 20),
        ("hd720p60", "960x720", "60000/1001", "yuv422p", 20),
    ];
    for (name, size, rate, pixels, random) in cases {
        let Some(frame) = first_frame(&dir, name, size, rate, pixels) else {
            eprintln!("skipped: no ffmpeg");
            return;
        };
        assert!(
            disccraft_dv::decode_video(&frame).is_ok(),
            "{name}: the clean frame does not decode"
        );
        for case in corruptions(&frame, random, 0x6476_0001 ^ frame.len() as u64) {
            read_safely(&case);
        }
    }
}
