//! Rule 1 (AGENTS.md): the bytes of HuffYUV, UT Video and QuickTime Animation are hostile. Streams ffmpeg makes are
//! corrupted every way a damaged file can be (every short truncation, each byte of the headers set to 0x00, 0x01, 0xFF
//! and flipped, seeded random changes), and so is their setup data; the decoders must answer each with a picture of the
//! size asked for or an error: no panic, no hang. ffmpeg makes the streams; skipped without it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use disccraft_lossless::{Error, Picture, Pixels, animation, huffyuv, utvideo};
use disccraft_test_support::{TempDir, ffmpeg};
use std::process::Command;
use std::time::{Duration, Instant};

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

/// Three frames ffmpeg makes from a moving test picture with `options`, in a file `name`.
fn made(dir: &TempDir, name: &str, options: &[&str]) -> Option<std::path::PathBuf> {
    let ffmpeg = ffmpeg()?;
    let path = dir.join(name);
    let status = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .args(["testsrc2=size=64x48:rate=5", "-frames:v", "3"])
        .args(options)
        .arg(&path)
        .status()
        .ok()?;
    assert!(status.success(), "ffmpeg made no {name}");
    Some(path)
}

/// Runs `decode` and checks that its answer is a whole picture of `size` or an error, in time.
fn safely(size: (u32, u32), bytes: &[u8], decode: impl FnOnce() -> Result<Picture, Error>) {
    let started = Instant::now();
    if let Ok(picture) = decode() {
        assert_eq!((picture.width, picture.height), size);
        let pixels = size.0 as usize * size.1 as usize;
        match &picture.pixels {
            Pixels::Rgba(rgba) => assert_eq!(rgba.len(), pixels * 4),
            Pixels::Yuv {
                planes,
                h_shift,
                v_shift,
            } => {
                assert_eq!(planes[0].len(), pixels);
                let chroma = (size.0 >> h_shift) as usize * (size.1 >> v_shift) as usize;
                assert_eq!((planes[1].len(), planes[2].len()), (chroma, chroma));
            }
        }
    }
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "a damaged frame of {} bytes took {:?}",
        bytes.len(),
        started.elapsed()
    );
}

const SIZES: [(u32, u32); 7] = [
    (0, 0),
    (1, 1),
    (u32::MAX, u32::MAX),
    (65_536, 1),
    (128, 48),
    (64, 24),
    (63, 47),
];

#[test]
fn damaged_huffyuv_and_ut_video_is_refused_or_decoded_safely() {
    let dir = TempDir::new("lossless-hostile").unwrap();
    let cases: [(&str, &str, &[&str]); 5] = [
        ("huffyuv", "yuv422p", &["-pred", "median"]),
        ("huffyuv", "bgra", &["-pred", "plane"]),
        ("utvideo", "yuv420p", &["-pred", "median", "-slices", "3"]),
        ("utvideo", "gbrap", &["-pred", "left"]),
        ("utvideo", "yuv444p", &["-pred", "none"]),
    ];
    for (codec, format, options) in cases {
        let mut args = vec!["-c:v", codec, "-pix_fmt", format];
        args.extend(options);
        let Some(path) = made(&dir, "made.avi", &args) else {
            eprintln!("skipped: no ffmpeg");
            return;
        };
        let bytes = std::fs::read(path).unwrap();
        let (width, height, setup, frames) = read_avi(&bytes);
        let code: [u8; 4] = match format {
            "yuv420p" => *b"ULY0",
            "yuv444p" => *b"ULY4",
            _ => *b"ULRA",
        };
        let decode = |size: (u32, u32), setup: &[u8], frame: &[u8]| {
            safely(size, frame, || {
                if codec == "huffyuv" {
                    huffyuv::Decoder::new(size.0, size.1, 24, setup)?.decode(frame)
                } else {
                    utvideo::Decoder::new(&code, size.0, size.1, setup)?.decode(frame)
                }
            });
        };
        for case in corruptions(&frames[0], 300, 300, 600, 0x6C6F_7373) {
            decode((width, height), &setup, &case);
        }
        for case in corruptions(&setup, setup.len(), setup.len(), 300, 0x6C6F_7374) {
            decode((width, height), &case, &frames[0]);
        }
        for size in SIZES {
            decode(size, &setup, &frames[0]);
        }
    }
}

#[test]
fn a_damaged_animation_is_refused_or_decoded_safely() {
    let dir = TempDir::new("lossless-hostile-rle").unwrap();
    for (format, depth) in [("rgb24", 24), ("argb", 32), ("rgb555be", 16), ("gray", 8)] {
        let options = ["-c:v", "qtrle", "-g", "1", "-pix_fmt", format];
        let Some(path) = made(&dir, "made.mov", &options) else {
            eprintln!("skipped: no ffmpeg");
            return;
        };
        // A MOV ffmpeg writes starts with its media: the first frame begins with its own length.
        let bytes = std::fs::read(path).unwrap();
        let media = bytes.windows(4).position(|at| at == b"mdat").unwrap() + 4;
        let length = bytes[media..].first_chunk::<4>().unwrap();
        let length = (u32::from_be_bytes(*length) & 0x3FFF_FFFF) as usize;
        let frame = &bytes[media..media + length];
        for case in corruptions(frame, 300, 100, 600, 0x726C_6520) {
            safely((64, 48), &case, || {
                let mut decoder = animation::Decoder::new(64, 48, depth, &[])?;
                let _ = decoder.decode(frame)?;
                decoder.decode(&case)
            });
        }
        for size in SIZES {
            safely(size, frame, || {
                animation::Decoder::new(size.0, size.1, depth, &[])?.decode(frame)
            });
        }
    }
}
