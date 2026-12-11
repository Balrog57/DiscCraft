//! Rule 1 (AGENTS.md): H.263 bytes are hostile. Pictures ffmpeg makes (I and P, sub-QCIF and QCIF, GOB headers,
//! quantizer changes) are corrupted every way a damaged file can be (every short truncation, each byte of the picture
//! header set to 0x00, 0x01, 0xFF and flipped, seeded random changes) and the decoder must answer each with a picture
//! of a standard size or an error: no panic, no hang. ffmpeg makes the streams; skipped without it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use disccraft_test_support::{TempDir, ffmpeg};
use std::process::Command;
use std::time::{Duration, Instant};

use disccraft_h263::Decoder;

fn le32(bytes: &[u8], at: usize) -> usize {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
}

fn avi_frames(bytes: &[u8]) -> Vec<Vec<u8>> {
    fn walk(bytes: &[u8], mut at: usize, end: usize, out: &mut Vec<Vec<u8>>) {
        while at + 8 <= end {
            let id = &bytes[at..at + 4];
            let size = le32(bytes, at + 4);
            let body = at + 8;
            if id == b"LIST" {
                walk(bytes, body + 4, (body + size).min(end), out);
            } else if &id[2..4] == b"dc" || &id[2..4] == b"db" {
                out.push(bytes[body..body + size].to_vec());
            }
            at = body + size + (size & 1);
        }
    }
    let mut frames = Vec::new();
    walk(bytes, 12, bytes.len(), &mut frames);
    frames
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

/// Damaged copies of `bytes`: every truncation up to `short` bytes and about 150 after it, each of the first
/// `head` bytes set to 0x00, 0x01, 0xFF and flipped, and `random` copies with one to eight random bytes changed.
fn corruptions(bytes: &[u8], short: usize, head: usize, random: usize, seed: u64) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let step = (bytes.len() / 150).max(61);
    for length in (0..bytes.len()).filter(|&length| length < short || length % step == 0) {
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

/// The pictures of an H.263 AVI ffmpeg makes at `size` with `options`.
fn stream(dir: &TempDir, name: &str, size: &str, options: &[&str]) -> Option<Vec<Vec<u8>>> {
    let ffmpeg = ffmpeg()?;
    let path = dir.join(format!("{name}.avi"));
    let status = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size={size}:rate=10"))
        .args([
            "-frames:v",
            "4",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "h263",
            "-g",
            "3",
        ])
        .args(options)
        .arg(&path)
        .status()
        .ok()?;
    assert!(status.success(), "ffmpeg made no {name}");
    Some(avi_frames(&std::fs::read(&path).unwrap()))
}

/// Decodes `picture` after `before` on a fresh decoder and checks the answer is a picture of a standard size whose
/// planes fit it, or an error, in time.
fn decode_safely(before: &[Vec<u8>], picture: &[u8]) {
    let started = Instant::now();
    let mut decoder = Decoder::new();
    for earlier in before {
        let _ = decoder.decode(earlier);
    }
    if let Ok(decoded) = decoder.decode(picture) {
        assert!(
            decoded.width <= 1408 && decoded.height <= 1152,
            "{}x{}",
            decoded.width,
            decoded.height
        );
        let pixels = decoded.width as usize * decoded.height as usize;
        assert!(
            decoded.y.len() <= pixels
                && decoded.cb.len() <= pixels / 4 + 1
                && decoded.cr.len() <= pixels / 4 + 1
        );
    }
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "a damaged picture of {} bytes took {:?}",
        picture.len(),
        started.elapsed()
    );
}

#[test]
fn damaged_h263_pictures_are_refused_or_decoded_safely() {
    let dir = TempDir::new("h263-hostile").unwrap();
    // The last field: how many random changes each picture gets. Small pictures keep the test quick; CIF and 4CIF
    // take the same paths (the GOB layout is the only difference, and GOB headers come from `-ps` here).
    let cases: [(&str, &str, &[&str], usize); 3] = [
        ("qcif", "176x144", &["-q:v", "4"], 500),
        ("sqcif-rate", "128x96", &["-b:v", "64k"], 500),
        ("qcif-gob", "176x144", &["-q:v", "8", "-ps", "100"], 500),
    ];
    for (name, size, options, random) in cases {
        let Some(pictures) = stream(&dir, name, size, options) else {
            eprintln!("skipped: no ffmpeg");
            return;
        };
        assert!(pictures.len() >= 2, "{name}: {} pictures", pictures.len());
        for case in corruptions(&pictures[0], 300, 48, random, 0x6832_3633) {
            decode_safely(&[], &case);
        }
        // A damaged P-picture after a good I-picture, and a P-picture with nothing before it.
        for case in corruptions(&pictures[1], 200, 32, random / 2, 0x6832_3634) {
            decode_safely(&pictures[..1], &case);
        }
        decode_safely(&[], &pictures[1]);
    }
}
