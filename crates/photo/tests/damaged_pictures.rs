//! Rule 1 (AGENTS.md) for the photos read a part at a time (M6.1078): JPEG and PNG files of every kind are damaged in the
//! ways a file can be, and in those a file made to do harm would be: cut short, bits turned, bytes put in or taken out;
//! a JPEG's size, components, tables, scans and restart markers and a PNG's header and chunks (with the right check sum)
//! changed to other ones. Everything that reads a picture (a thumbnail, a slide, a menu's picture, its size) has to answer
//! each with a picture or an error, soon: no panic, also none that is caught on the way, and no hang.
//!
//! A few files of each kind are read here; `DISCCRAFT_DAMAGED_PICTURES=<files of each seed>` reads more.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::{Path, PathBuf};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use disccraft_photo::{load_image, picture_size, reduced_picture, small_picture};
use disccraft_test_support::TempDir;

/// The damaged files made of each seed, without the variable.
const FILES: usize = 12;
/// The longest a picture may take (a debug build, on a machine that does something else too).
const LONGEST: Duration = Duration::from_secs(120);

/// A small deterministic generator (xorshift64*), so that a failing case is the same on every run.
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 8) as usize % n.max(1)
    }

    fn byte(&mut self) -> u8 {
        (self.next() >> 24) as u8
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }
}

/// Sizes a header may lie with.
const SIZES: [(u32, u32); 12] = [
    (0, 61),
    (97, 0),
    (1, 1),
    (1, 65_535),
    (65_535, 1),
    (65_535, 8),
    (8, 65_535),
    (65_535, 65_535),
    (25_000, 25_000),
    (65_535, 9_000),
    (3_000, 3_000),
    (194, 122),
];

/// Damage any file can have.
fn anywhere(bytes: &mut Vec<u8>, noise: &mut Noise) -> String {
    let at = noise.below(bytes.len());
    match noise.below(6) {
        0 => {
            bytes.truncate(at);
            format!("cut to {at}")
        }
        1 => {
            let count = 1 + noise.below(24);
            for _ in 0..count {
                let at = noise.below(bytes.len());
                bytes[at] ^= 1 << noise.below(8);
            }
            format!("{count} bits turned")
        }
        2 => {
            let count = 1 + noise.below(8);
            for _ in 0..count {
                let at = noise.below(bytes.len());
                bytes[at] = noise.byte();
            }
            format!("{count} bytes changed")
        }
        3 => {
            let end = (at + 1 + noise.below(200)).min(bytes.len());
            let value = noise.pick(&[0, 0xff, 0x7f, 1]);
            bytes[at..end].fill(value);
            format!("{at}..{end} = {value:#04x}")
        }
        4 => {
            let end = (at + 1 + noise.below(200)).min(bytes.len());
            bytes.drain(at..end);
            format!("{at}..{end} taken out")
        }
        _ => {
            let more: Vec<u8> = (0..1 + noise.below(200)).map(|_| noise.byte()).collect();
            let count = more.len();
            bytes.splice(at..at, more);
            format!("{count} bytes put in at {at}")
        }
    }
}

/// A JPEG's parts: the marker of each, what follows it (a scan's with its data).
fn jpeg_parts(bytes: &[u8]) -> Vec<(u8, Vec<u8>)> {
    let mut parts = Vec::new();
    let mut at = 2;
    while at + 4 <= bytes.len() && bytes[at + 1] != 0xd9 {
        let marker = bytes[at + 1];
        let length = usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
        let mut end = at + 2 + length;
        if marker == 0xda {
            while !(bytes[end] == 0xff && !matches!(bytes[end + 1], 0 | 0xd0..=0xd7)) {
                end += 1;
            }
        }
        parts.push((marker, bytes[at + 4..end].to_vec()));
        at = end;
    }
    parts
}

fn jpeg(parts: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xd8];
    for (marker, body) in parts {
        bytes.extend([0xff, *marker]);
        // (A scan's header: the count, two bytes a component, three more.)
        let length = match (marker, body.first()) {
            (0xda, Some(count)) => usize::from(*count) * 2 + 4,
            _ => body.len(),
        };
        bytes.extend((length as u16 + 2).to_be_bytes());
        bytes.extend(body);
    }
    bytes.extend([0xff, 0xd9]);
    bytes
}

/// Damage to what a JPEG says of itself.
fn in_jpeg(bytes: &mut Vec<u8>, noise: &mut Noise) -> String {
    let mut parts = jpeg_parts(bytes);
    let of = |parts: &[(u8, Vec<u8>)], wanted: &[u8]| -> Vec<usize> {
        (0..parts.len())
            .filter(|at| wanted.contains(&parts[*at].0))
            .collect()
    };
    let frame = of(&parts, &[0xc0, 0xc1, 0xc2])[0];
    let scans = of(&parts, &[0xda]);
    let what = match noise.below(11) {
        0..3 => {
            let (width, height) = noise.pick(&SIZES);
            let body = &mut parts[frame].1;
            body[1..3].copy_from_slice(&(height as u16).to_be_bytes());
            body[3..5].copy_from_slice(&(width as u16).to_be_bytes());
            format!("{width} x {height}")
        }
        3 => {
            let body = &mut parts[frame].1;
            let component = noise.below(usize::from(body[5]));
            let factors = noise.pick(&[
                0x00, 0x01, 0x10, 0x11, 0x12, 0x13, 0x14, 0x21, 0x22, 0x24, 0x31, 0x33, 0x41, 0x42,
                0x44, 0x88, 0xff,
            ]);
            body[7 + component * 3] = factors;
            format!("factors {factors:#04x} of {component}")
        }
        4 => {
            let marker = noise.pick(&[0xc0, 0xc1, 0xc2, 0xc3, 0xc5, 0xc9, 0xca]);
            parts[frame].0 = marker;
            format!("frame {marker:#04x}")
        }
        5 => {
            let interval = noise.pick(&[0u16, 1, 2, 7, 8, 100, 65_535]);
            parts.retain(|(marker, _)| *marker != 0xdd);
            parts.insert(0, (0xdd, interval.to_be_bytes().to_vec()));
            format!("restarts each {interval}")
        }
        6 => {
            let table = noise.pick(&of(&parts, &[0xc4, 0xdb]));
            let body = &mut parts[table].1;
            for _ in 0..1 + noise.below(6) {
                let at = noise.below(body.len());
                body[at] = noise.byte();
            }
            format!("table {table} changed")
        }
        7 => {
            let (scan, times) = (noise.pick(&scans), noise.pick(&[1, 3, 130, 400]));
            let again = parts[scan].clone();
            parts.splice(scan..scan, std::iter::repeat_n(again, times));
            format!("scan {scan} {times} times more")
        }
        8 => {
            let scan = noise.pick(&scans);
            let body = &mut parts[scan].1;
            let header = usize::from(body[0]) * 2 + 4;
            let at = noise.below(header);
            body[at] = noise.byte();
            format!("scan {scan}'s header at {at} = {:#04x}", body[at])
        }
        9 => {
            let (one, other) = (noise.below(parts.len()), noise.below(parts.len()));
            parts.swap(one, other);
            format!("parts {one} and {other} changed over")
        }
        _ => {
            let part = noise.below(parts.len());
            let (marker, _) = parts.remove(part);
            format!("without part {part} ({marker:#04x})")
        }
    };
    *bytes = jpeg(&parts);
    // A restart marker with another number, or where none belongs.
    if noise.below(4) == 0 {
        let start = bytes.len() / 2;
        let at = start + noise.below(bytes.len() - start - 2);
        let number = 0xd0 | noise.byte() & 7;
        bytes.splice(at..at, [0xff, number]);
        return format!("{what}, marker {number:#04x} at {at}");
    }
    what
}

/// A PNG's check sum (PNG, annex D).
fn check_sum(parts: &[&[u8]]) -> u32 {
    let mut sum = u32::MAX;
    for byte in parts.iter().flat_map(|part| part.iter()) {
        sum ^= u32::from(*byte);
        for _ in 0..8 {
            sum = if sum & 1 == 1 {
                0xedb8_8320 ^ sum >> 1
            } else {
                sum >> 1
            };
        }
    }
    !sum
}

/// A PNG's chunks.
type Chunks = Vec<([u8; 4], Vec<u8>)>;

fn png(chunks: &Chunks) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    for (kind, data) in chunks {
        bytes.extend((data.len() as u32).to_be_bytes());
        bytes.extend(kind);
        bytes.extend(data);
        bytes.extend(check_sum(&[kind, data]).to_be_bytes());
    }
    bytes
}

/// Where the passes of an interlaced PNG begin and how far apart their pixels are (PNG 8.1).
const PASSES: [[usize; 4]; 7] = [
    [0, 0, 8, 8],
    [4, 0, 8, 8],
    [0, 4, 4, 8],
    [2, 0, 4, 4],
    [0, 2, 2, 4],
    [1, 0, 2, 2],
    [0, 1, 1, 2],
];

/// The chunks of a PNG of 97 x 61 pixels of noise: its colour type, its bits a sample, whether it is interlaced.
fn png_chunks((colour, depth, interlaced): (u8, u8, bool), noise: &mut Noise) -> Chunks {
    let (width, height) = (97usize, 61usize);
    let samples = match colour {
        0 | 3 => 1,
        2 => 3,
        4 => 2,
        _ => 4,
    };
    let passes: &[[usize; 4]] = if interlaced { &PASSES } else { &[[0, 0, 1, 1]] };
    let mut rows = Vec::new();
    for [x, y, across, down] in passes {
        let pixels = (width - x).div_ceil(*across);
        for _ in (*y..height).step_by(*down) {
            rows.push(noise.below(5) as u8);
            rows.extend(
                (0..(pixels * samples * usize::from(depth)).div_ceil(8)).map(|_| noise.byte()),
            );
        }
    }
    let header = [
        &(width as u32).to_be_bytes()[..],
        &(height as u32).to_be_bytes(),
        &[depth, colour, 0, 0, u8::from(interlaced)],
    ];
    let mut chunks = vec![
        (*b"IHDR", header.concat()),
        (*b"gAMA", 45_455u32.to_be_bytes().to_vec()),
        // Turned: Exif's orientation 6.
        (
            *b"eXIf",
            b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0".to_vec(),
        ),
    ];
    if colour == 3 {
        let entries = 1usize << depth;
        chunks.push((*b"PLTE", (0..entries * 3).map(|_| noise.byte()).collect()));
        chunks.push((*b"tRNS", (0..entries / 2).map(|_| noise.byte()).collect()));
    }
    let data = miniz_oxide::deflate::compress_to_vec_zlib(&rows, 1);
    chunks.extend(data.chunks(2_000).map(|part| (*b"IDAT", part.to_vec())));
    chunks.push((*b"IEND", Vec::new()));
    chunks
}

/// Damage to what a PNG says of itself, its check sums right.
fn in_png(chunks: &mut Chunks, noise: &mut Noise) -> String {
    match noise.below(8) {
        0..3 => {
            let (width, height) = noise.pick(&SIZES);
            chunks[0].1[..4].copy_from_slice(&width.to_be_bytes());
            chunks[0].1[4..8].copy_from_slice(&height.to_be_bytes());
            format!("{width} x {height}")
        }
        3 => {
            let (at, value) = (
                8 + noise.below(5),
                noise.pick(&[0, 1, 2, 3, 4, 6, 8, 16, 255]),
            );
            chunks[0].1[at] = value;
            format!("header at {at} = {value}")
        }
        4 => {
            let (one, other) = (noise.below(chunks.len()), noise.below(chunks.len()));
            chunks.swap(one, other);
            format!("chunks {one} and {other} changed over")
        }
        5 => {
            let chunk = noise.below(chunks.len());
            chunks.remove(chunk);
            format!("without chunk {chunk}")
        }
        6 => {
            let (chunk, times) = (noise.below(chunks.len()), noise.pick(&[1, 2, 5_000]));
            let again = chunks[chunk].clone();
            chunks.splice(chunk..chunk, std::iter::repeat_n(again, times));
            format!("chunk {chunk} {times} times more")
        }
        _ => {
            let chunk = noise.below(chunks.len());
            let data = &mut chunks[chunk].1;
            for _ in 0..1 + noise.below(4) {
                if !data.is_empty() {
                    let at = noise.below(data.len());
                    data[at] = noise.byte();
                }
            }
            format!("chunk {chunk} changed")
        }
    }
}

/// The seeds and what is made of each: a name, a file.
fn damaged_files(each: usize) -> Vec<(String, Vec<u8>)> {
    let mut noise = Noise(0x1078);
    let mut files = Vec::new();
    let jpegs = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/jpeg");
    let mut seeds: Vec<PathBuf> = std::fs::read_dir(jpegs)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "jpg"))
        .collect();
    seeds.sort();
    for seed in seeds {
        let name = seed.file_name().unwrap().to_str().unwrap();
        let whole = std::fs::read(&seed).unwrap();
        assert_eq!(jpeg(&jpeg_parts(&whole)).len(), whole.len(), "{name}");
        for n in 0..each {
            let mut bytes = whole.clone();
            let what = if n % 2 == 0 {
                in_jpeg(&mut bytes, &mut noise)
            } else {
                anywhere(&mut bytes, &mut noise)
            };
            files.push((format!("{name}: {what}"), bytes));
        }
    }
    for (colour, depth) in [
        (0, 1),
        (0, 8),
        (0, 16),
        (2, 8),
        (3, 2),
        (3, 8),
        (4, 8),
        (6, 16),
    ] {
        for interlaced in [false, true] {
            let whole = png_chunks((colour, depth, interlaced), &mut noise);
            for n in 0..each {
                let mut chunks = whole.clone();
                let (what, bytes) = if n % 2 == 0 {
                    (in_png(&mut chunks, &mut noise), png(&chunks))
                } else {
                    let mut bytes = png(&chunks);
                    (anywhere(&mut bytes, &mut noise), bytes)
                };
                let name = if interlaced { ", interlaced" } else { "" };
                files.push((format!("PNG {colour} of {depth} bits{name}: {what}"), bytes));
            }
        }
    }
    files
}

/// Where the panics were (the readers catch them, and give an error).
static PANICS: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[test]
fn a_damaged_or_hostile_picture_is_answered_soon_and_without_a_panic() {
    let each = std::env::var("DISCCRAFT_DAMAGED_PICTURES")
        .ok()
        .and_then(|count| count.parse().ok())
        .unwrap_or(FILES);
    std::panic::set_hook(Box::new(|info| {
        let place = info.location().map(ToString::to_string);
        PANICS
            .lock()
            .unwrap()
            .push(format!("{}: {info}", place.unwrap_or_default()));
    }));
    let dir = TempDir::new("photo-damaged").unwrap();
    let mut problems = Vec::new();
    let mut slowest = (Duration::ZERO, String::new());
    let files = damaged_files(each);
    let count = files.len();
    // Which of the readers gave a picture, so that the test does read some.
    let mut given = [0usize; 4];
    for (n, (what, bytes)) in files.into_iter().enumerate() {
        let path = dir.path().join(format!("{n}.img"));
        std::fs::write(&path, &bytes).unwrap();
        let (done, answer) = mpsc::channel();
        let start = Instant::now();
        let reader = {
            let path = path.clone();
            std::thread::spawn(move || {
                let answers = [
                    small_picture(&path, 64).is_ok(),
                    reduced_picture(&path, 0, |(width, height)| Some((width / 2, height / 2)))
                        .is_some(),
                    load_image(&path).is_ok(),
                    picture_size(&path).is_ok(),
                ];
                let _ = done.send(answers);
            })
        };
        match answer.recv_timeout(LONGEST) {
            Ok(answers) => {
                for (given, answer) in given.iter_mut().zip(answers) {
                    *given += usize::from(answer);
                }
                reader.join().unwrap();
            }
            Err(_) => problems.push(format!("{what}: no answer")),
        }
        let took = start.elapsed();
        if took > slowest.0 {
            slowest = (took, what.clone());
        }
        for panic in PANICS.lock().unwrap().drain(..) {
            problems.push(format!("{what}: {panic}"));
        }
        let _ = std::fs::remove_file(&path);
    }
    let _ = std::panic::take_hook();
    println!("{count} files, pictures of them: {given:?}; the slowest: {slowest:?}");
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert!(given.iter().all(|given| *given > count / 10), "{given:?}");
}
