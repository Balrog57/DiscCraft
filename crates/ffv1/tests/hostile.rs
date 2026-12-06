//! Rule 1 (AGENTS.md): FFV1 bytes are hostile. Streams ffmpeg makes (versions 1 and 3, both coders, slices with CRCs)
//! are corrupted every way a damaged file can be (every short truncation, each byte of the headers set to 0x00, 0x01,
//! 0xFF and flipped, seeded random changes) and the decoder must answer each with a picture or an error: no panic,
//! no hang, no picture larger than the frame it was made for. The configuration record is corrupted the same way,
//! and sizes from the container are hostile too. ffmpeg makes the streams; skipped without it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use disccraft_test_support::{TempDir, ffmpeg};
use std::process::Command;
use std::time::{Duration, Instant};

use disccraft_ffv1::Decoder;

fn le32(bytes: &[u8], at: usize) -> usize {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
}

/// An AVI's first video stream: its width, height, the codec data after its BITMAPINFOHEADER, and its chunks.
fn read_avi(bytes: &[u8]) -> (u32, u32, Vec<u8>, Vec<Vec<u8>>) {
    fn walk(
        bytes: &[u8],
        mut at: usize,
        end: usize,
        out: &mut (Vec<u8>, (u32, u32), Vec<Vec<u8>>),
    ) {
        while at + 8 <= end {
            let id = &bytes[at..at + 4];
            let size = le32(bytes, at + 4);
            let body = at + 8;
            if id == b"LIST" {
                walk(bytes, body + 4, (body + size).min(end), out);
            } else if id == b"strf" && out.1 == (0, 0) {
                let bi_size = le32(bytes, body).min(size);
                out.1 = (le32(bytes, body + 4) as u32, le32(bytes, body + 8) as u32);
                out.0 = bytes[body + 40..body + bi_size.max(40)].to_vec();
            } else if &id[2..4] == b"dc" || &id[2..4] == b"db" {
                out.2.push(bytes[body..body + size].to_vec());
            }
            at = body + size + (size & 1);
        }
    }
    let mut out = (Vec::new(), (0, 0), Vec::new());
    walk(bytes, 12, bytes.len(), &mut out);
    (out.1.0, out.1.1, out.0, out.2)
}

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

/// Damaged copies of `bytes`: every truncation up to `short` bytes and every 61st after it, each of the first
/// `head` bytes set to 0x00, 0x01, 0xFF and flipped, and `random` copies with one to eight random bytes changed.
fn corruptions(bytes: &[u8], short: usize, head: usize, random: usize, seed: u64) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for length in (0..bytes.len()).filter(|&length| length < short || length % 61 == 0) {
        out.push(bytes[..length].to_vec());
    }
    for at in 0..bytes.len().min(head) {
        for value in [0x00, 0x01, 0xFF, bytes[at] ^ 0xFF] {
            if bytes[at] != value {
                let mut changed = bytes.to_vec();
                changed[at] = value;
                out.push(changed);
            }
        }
    }
    let mut noise = Noise(seed | 1);
    for _ in 0..random {
        let mut changed = bytes.to_vec();
        for _ in 0..1 + noise.below(8) {
            let at = noise.below(changed.len());
            changed[at] = (noise.next() & 0xFF) as u8;
        }
        out.push(changed);
    }
    out
}

/// An AVI of FFV1 ffmpeg makes from a moving test picture with `options`.
fn stream(
    dir: &TempDir,
    name: &str,
    options: &[&str],
) -> Option<(u32, u32, Vec<u8>, Vec<Vec<u8>>)> {
    let ffmpeg = ffmpeg()?;
    let path = dir.join(format!("{name}.avi"));
    let status = Command::new(ffmpeg)
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=64x48:rate=5",
            "-frames:v",
            "3",
        ])
        .args(["-c:v", "ffv1"])
        .args(options)
        .arg(&path)
        .status()
        .ok()?;
    assert!(status.success(), "ffmpeg made no {name}");
    Some(read_avi(&std::fs::read(&path).unwrap()))
}

/// Decodes `frame` (after `before`, the frames that come first) with a decoder for the stream's size and record,
/// and checks the answer is a picture of at most the frame's size or an error, in time.
fn decode_safely(size: (u32, u32), record: Option<&[u8]>, before: &[Vec<u8>], frame: &[u8]) {
    let started = Instant::now();
    if let Ok(mut decoder) = Decoder::new(size.0, size.1, record) {
        for earlier in before {
            let _ = decoder.decode(earlier);
        }
        if let Ok(picture) = decoder.decode(frame) {
            assert!(picture.width <= size.0 && picture.height <= size.1);
            let pixels = (picture.width as usize) * (picture.height as usize);
            for plane in &picture.planes {
                assert!(plane.len() <= pixels, "a plane of {} samples", plane.len());
            }
        }
    }
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "a damaged frame of {} bytes took {:?}",
        frame.len(),
        started.elapsed()
    );
}

#[test]
fn damaged_ffv1_frames_and_records_are_refused_or_decoded_safely() {
    let dir = TempDir::new("ffv1-hostile").unwrap();
    let cases: [(&str, &[&str]); 3] = [
        (
            "v3",
            &[
                "-level",
                "3",
                "-slices",
                "4",
                "-slicecrc",
                "1",
                "-pix_fmt",
                "yuv420p",
            ],
        ),
        (
            "v1-golomb",
            &[
                "-level", "1", "-coder", "0", "-pix_fmt", "yuv422p", "-g", "2",
            ],
        ),
        (
            "v1-range-rgb",
            &["-level", "1", "-coder", "1", "-pix_fmt", "bgr0", "-g", "2"],
        ),
    ];
    for (name, options) in cases {
        let Some((width, height, record, frames)) = stream(&dir, name, options) else {
            eprintln!("skipped: no ffmpeg");
            return;
        };
        let record = (!record.is_empty()).then_some(record);
        assert!(frames.len() >= 2, "{name}: {} frames", frames.len());
        let key = &frames[0];
        // The frame itself, damaged, on a fresh decoder; the second frame damaged after a good first one.
        for case in corruptions(key, 400, 96, 1_500, 0x6666_7631) {
            decode_safely((width, height), record.as_deref(), &[], &case);
        }
        for case in corruptions(&frames[1], 200, 64, 500, 0x6666_7632) {
            decode_safely((width, height), record.as_deref(), &frames[..1], &case);
        }
        // A damaged configuration record (version 3 keeps its states and slices there).
        if let Some(record) = &record {
            for case in corruptions(record, record.len(), record.len(), 500, 0x6666_7633) {
                decode_safely((width, height), Some(&case), &[], key);
            }
        }
        // Sizes from a hostile container: none, too large, not the stream's.
        for size in [
            (0, 0),
            (1, 1),
            (u32::MAX, u32::MAX),
            (65_536, 1),
            (width * 2, height),
            (width, height / 2),
        ] {
            decode_safely(size, record.as_deref(), &[], key);
        }
    }
}
