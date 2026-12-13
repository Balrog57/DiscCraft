//! HuffYUV, UT Video and QuickTime Animation streams ffmpeg makes decode to exactly the samples ffmpeg decodes from
//! them (the formats lose nothing, so any difference is a decoding error). What ffmpeg's encoders do not make (UT
//! Video's gradient prediction and fields, HuffYUV's RGB without differences from green, its going by the height, an
//! Animation of 256 colours) is made by changing a few bytes of what they make, and both decode that. Skipped without
//! ffmpeg.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use disccraft_lossless::{Picture, Pixels, animation, huffyuv, utvideo};
use disccraft_test_support::{TempDir, ffmpeg};
use std::path::{Path, PathBuf};
use std::process::Command;

const FRAMES: usize = 3;

fn run(ffmpeg: &Path, args: &[&str]) -> Vec<u8> {
    let output = Command::new(ffmpeg)
        .args(["-v", "error", "-y"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

/// The samples of `path` as ffmpeg decodes them, as `format`.
fn decoded(ffmpeg: &Path, path: &Path, format: &str) -> Vec<u8> {
    let path = path.to_str().unwrap();
    let args = ["-i", path, "-f", "rawvideo", "-pix_fmt", format, "-"];
    run(ffmpeg, &args)
}

/// A picture that moves, with noise on it so that every kind of code comes, in a file of `options`.
fn made(ffmpeg: &Path, path: &Path, size: &str, frames: usize, options: &[&str]) {
    let source = format!("testsrc2=s={size}:r=25,noise=alls=12:allf=t:all_seed=7");
    let frames = frames.to_string();
    let mut args = vec!["-f", "lavfi", "-i", &source, "-frames:v", &frames];
    args.extend(options);
    args.push(path.to_str().unwrap());
    run(ffmpeg, &args);
}

/// The samples of `picture` in the order ffmpeg writes them.
fn raw(picture: &Picture) -> Vec<u8> {
    match &picture.pixels {
        Pixels::Rgba(rgba) => rgba.clone(),
        Pixels::Yuv { planes, .. } => planes.concat(),
    }
}

fn assert_same(what: &str, ours: &[u8], theirs: &[u8]) {
    assert_eq!(ours.len(), theirs.len(), "{what}: the size");
    let first = ours.iter().zip(theirs).position(|(a, b)| a != b);
    assert_eq!(first, None, "{what}: the first difference");
}

fn le32(bytes: &[u8], at: usize) -> usize {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
}

/// Where an AVI's first video stream has its format (`strf`) and its chunks: place and length.
type Place = (usize, usize);

fn places(bytes: &[u8]) -> (Place, Vec<Place>) {
    fn walk(bytes: &[u8], mut at: usize, end: usize, out: &mut (Place, Vec<Place>)) {
        while at + 8 <= end {
            let id = &bytes[at..at + 4];
            let (body, size) = (at + 8, le32(bytes, at + 4));
            if id == b"LIST" {
                walk(bytes, body + 4, (body + size).min(end), out);
            } else if id == b"strf" && out.0 == (0, 0) {
                out.0 = (body, size);
            } else if &id[2..4] == b"dc" || &id[2..4] == b"db" {
                out.1.push((body, size));
            }
            at = body + size + (size & 1);
        }
    }
    let mut out = ((0, 0), Vec::new());
    walk(bytes, 12, bytes.len(), &mut out);
    out
}

/// What [`avi`] is to compare: the codec, the size and format, the options, and the bytes changed.
struct Case<'a> {
    codec: &'a str,
    size: &'a str,
    format: &'a str,
    options: &'a [&'a str],
    /// Bytes of the setup data after the BITMAPINFOHEADER: (place, value).
    setup: &'a [(usize, u8)],
    /// The second byte of each frame's last word.
    method: Option<u8>,
}

/// Makes the file of `case`, changes it, and compares both decoders' pictures.
fn avi(ffmpeg: &Path, dir: &Path, case: &Case<'_>) {
    let what = format!(
        "{} {} {} {:?} {:?} {:?}",
        case.codec, case.size, case.format, case.options, case.setup, case.method
    );
    let path = dir.join("made.avi");
    let mut options = vec!["-c:v", case.codec, "-pix_fmt", case.format];
    options.extend(case.options);
    made(ffmpeg, &path, case.size, FRAMES, &options);
    let mut bytes = std::fs::read(&path).unwrap();
    let ((format, size), chunks) = places(&bytes);
    assert_eq!(chunks.len(), FRAMES, "{what}");
    for (at, value) in case.setup {
        bytes[format + 40 + at] = *value;
    }
    if let Some(method) = case.method {
        for (at, size) in &chunks {
            bytes[at + size - 3] = method;
        }
    }
    std::fs::write(&path, &bytes).unwrap();

    let header = &bytes[format..format + size];
    let (width, height) = (le32(header, 4) as u32, le32(header, 8) as u32);
    let extra = &header[40..];
    let frame = |(at, size): &Place| &bytes[*at..at + size];
    let ours: Vec<Picture> = if case.codec == "huffyuv" {
        let bits = u16::from_le_bytes([header[14], header[15]]);
        let decoder = huffyuv::Decoder::new(width, height, bits, extra).unwrap();
        chunks
            .iter()
            .map(|chunk| decoder.decode(frame(chunk)).expect(&what))
            .collect()
    } else {
        let code = header[16..20].try_into().unwrap();
        let decoder = utvideo::Decoder::new(&code, width, height, extra).unwrap();
        chunks
            .iter()
            .map(|chunk| decoder.decode(frame(chunk)).expect(&what))
            .collect()
    };
    let as_format = if matches!(ours[0].pixels, Pixels::Rgba(_)) {
        "rgba"
    } else {
        case.format
    };
    let ours: Vec<u8> = ours.iter().flat_map(raw).collect();
    assert_same(&what, &ours, &decoded(ffmpeg, &path, as_format));
}

#[test]
fn huffyuv_decodes_as_ffmpeg_decodes_it() {
    let Some(ffmpeg) = ffmpeg() else {
        return;
    };
    let dir = TempDir::new("lossless-huffyuv").unwrap();
    let check = |size: &str, format: &str, options: &[&str], setup: &[(usize, u8)]| {
        let case = Case {
            codec: "huffyuv",
            size,
            format,
            options,
            setup,
            method: None,
        };
        avi(&ffmpeg, dir.path(), &case);
    };
    for (format, methods) in [
        ("yuv422p", &["left", "plane", "median"][..]),
        ("rgb24", &["left", "plane"]),
        ("bgra", &["left", "plane"]),
    ] {
        for method in methods {
            let options = ["-pred", method];
            check("64x48", format, &options, &[]);
            // Two fields: the stream says so, or says nothing and is higher than 288 lines.
            check("64x48", format, &options, &[(2, 0x10)]);
            check("64x300", format, &options, &[(2, 0)]);
            check("64x288", format, &options, &[(2, 0)]);
        }
    }
    // Large enough to be shared out between threads.
    check("320x240", "yuv422p", &["-pred", "median"], &[]);
    check("320x240", "bgra", &["-pred", "plane"], &[]);
    // RGB as it is, not as differences from green.
    for format in ["rgb24", "bgra"] {
        check("64x48", format, &["-pred", "left"], &[(0, 0)]);
        check("64x48", format, &["-pred", "plane"], &[(0, 1)]);
    }
}

#[test]
fn ut_video_decodes_as_ffmpeg_decodes_it() {
    let Some(ffmpeg) = ffmpeg() else {
        return;
    };
    let dir = TempDir::new("lossless-utvideo").unwrap();
    for format in ["gbrp", "gbrap", "yuv420p", "yuv422p", "yuv444p"] {
        for (method, change) in [
            ("none", None),
            ("left", None),
            ("median", None),
            // The gradient, which ffmpeg decodes but does not make: the numbers are another picture's, for both alike.
            ("none", Some(2)),
        ] {
            // Five slices of 52 lines are cut between them (10.4 lines each; at 4:2:0 down to a pair of lines). With two
            // fields the cuts would be at other lines than the encoder's, but for 40 lines.
            // (The last is large enough to be shared out between threads.)
            for (slices, size) in [
                ("1", "64x52"),
                ("5", "64x52"),
                ("5", "64x40"),
                ("5", "320x240"),
            ] {
                // Byte 13 of the setup data says two fields.
                for fields in [&[][..], &[(13, 0x08)]] {
                    if !fields.is_empty() && (slices, size) == ("5", "64x52") {
                        continue;
                    }
                    avi(
                        &ffmpeg,
                        dir.path(),
                        &Case {
                            codec: "utvideo",
                            size,
                            format,
                            options: &["-pred", method, "-slices", slices],
                            setup: fields,
                            method: change,
                        },
                    );
                }
            }
        }
    }
}

/// The frames of `path`'s QuickTime Animation stream: ffmpeg copies their bytes one after another, and each starts
/// with its length.
fn animation_frames(ffmpeg: &Path, path: &Path) -> Vec<Vec<u8>> {
    let path = path.to_str().unwrap();
    let copied = ["-i", path, "-map", "0:v", "-c", "copy", "-f", "data", "-"];
    let bytes = run(ffmpeg, &copied);
    let mut frames = Vec::new();
    let mut rest = &bytes[..];
    while let Some(length) = rest.first_chunk::<4>() {
        let length = (u32::from_be_bytes(*length) & 0x3FFF_FFFF) as usize;
        let (frame, after) = rest.split_at(length);
        frames.push(frame.to_vec());
        rest = after;
    }
    frames
}

#[test]
fn quicktime_animation_decodes_as_ffmpeg_decodes_it() {
    let Some(ffmpeg) = ffmpeg() else {
        return;
    };
    let dir = TempDir::new("lossless-animation").unwrap();
    for (format, depth, changed) in [
        ("rgb24", 24, None),
        ("rgb555be", 16, None),
        ("argb", 32, None),
        ("gray", 40, None),
        ("gray", 40, Some(8)),
    ] {
        for (size, plain) in [("64x48", false), ("64x48", true), ("60x30", true)] {
            let path: PathBuf = dir.path().join("made.mov");
            let options = ["-c:v", "qtrle", "-g", "4", "-pix_fmt", format];
            if plain {
                // Without noise most of a picture is as the one before it, and its lines are skipped.
                let source = format!("testsrc2=s={size}:r=25");
                let mut args = vec!["-f", "lavfi", "-i", &source, "-frames:v", "10"];
                args.extend(options);
                args.push(path.to_str().unwrap());
                run(&ffmpeg, &args);
            } else {
                made(&ffmpeg, &path, size, 10, &options);
            }
            let frames = animation_frames(&ffmpeg, &path);
            assert_eq!(frames.len(), 10, "{format}");
            if let Some(depth) = changed {
                // The depth in the sample description, 82 bytes into the entry from its format on.
                let mut bytes = std::fs::read(&path).unwrap();
                let stsd = bytes.windows(4).position(|at| at == b"stsd").unwrap();
                let at = stsd + 16 + 4 + 74;
                assert_eq!(bytes[at + 1], 40);
                bytes[at + 1] = depth;
                std::fs::write(&path, bytes).unwrap();
            }
            let (width, height) = size.split_once('x').unwrap();
            let (width, height) = (width.parse().unwrap(), height.parse().unwrap());
            let depth = changed.map_or(depth, u16::from);
            let mut decoder = animation::Decoder::new(width, height, depth, &[]).unwrap();
            let mut ours: Vec<u8> = frames
                .iter()
                .flat_map(|frame| raw(&decoder.decode(frame).unwrap()))
                .collect();
            let mut theirs = decoded(&ffmpeg, &path, "rgba");
            if depth == 16 {
                // ffmpeg widens 5 bits its own way.
                for sample in ours.iter_mut().chain(&mut theirs) {
                    *sample &= 0xF8;
                }
            }
            assert_same(&format!("{format} {depth} {size}"), &ours, &theirs);
        }
    }
}
