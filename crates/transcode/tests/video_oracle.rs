//! M6.729: the picture of every kind of file DiscCraft reads comes out as ffmpeg decodes it. ffmpeg (the oracle,
//! AGENTS.md rule 9) makes two seconds of its moving test pattern at 720x480, 29.97 frames a second, marked for a 4:3
//! screen (pixels 8:9, the DVD's own), in each container and codec, and decodes it to 720x480 RGB as the reference;
//! [`disccraft_transcode::for_each_frame`] reads the same frames at the NTSC DVD's size for a 4:3 screen, so the two
//! have to agree frame for frame (no frame early or late) and pixel for pixel, as near as the two scalings and chroma
//! upsamplings allow. A file whose pixels DiscCraft takes for square comes out letterboxed (black bands at the top and
//! bottom, about 11 dB here), as it did for every format whose own bitstream does not say its pixel shape (VP8, VP9,
//! AV1, ProRes, Motion JPEG, PNG, FFV1, uncompressed) until M6.729. Skipped without ffmpeg.
//!
//! Not here yet:
//! - MPEG-4 Part 2: no decoder.
//!
//! M9.145: Motion JPEG in AVI (its pixel shape from the OpenDML `vprp` header, storytold/filmcraft#5708) and ProRes in
//! standard definition with its matrix unsaid (BT.601, storytold/filmcraft#5709), through the FilmCraft fork's fixes.
//!
//! M9.131: H.264 in 4:2:2 and in 10 bits (High 4:2:2 and High 10, storytold/craft-libs#1566) through the forks'
//! picture API (craft-libs PR #7041).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::{Path, PathBuf};
use std::process::Command;

use disccraft_test_support::{TempDir, ffmpeg, fixtures};

const WIDTH: usize = 720;
const HEIGHT: usize = 480;
const FRAME: usize = WIDTH * HEIGHT * 3;
/// The frames compared: a second and a half, past the first group of pictures.
const FRAMES: usize = 45;

/// The file `name` in the fixtures: ffmpeg's `testsrc2` pattern, 720x480 at 30000/1001 for two seconds, marked 4:3,
/// encoded with `encode` (its codec and format arguments). Made once; made beside it and moved into place, as another
/// test binary may make it at the same time.
fn fixture(ffmpeg: &Path, name: &str, encode: &[&str]) -> PathBuf {
    let path = fixtures().join("video-oracle").join(name);
    if path.is_file() {
        return path;
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let part = disccraft_test_support::temp_path(&path);
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=720x480:rate=30000/1001:duration=2")
        .args(encode)
        .args(["-aspect", "4:3"])
        .arg(&part)
        .status()
        .unwrap();
    assert!(made.success(), "ffmpeg could not make {name}");
    disccraft_test_support::into_place(&part, &path).unwrap();
    path
}

/// ffmpeg's decode of `input` (made with `encode`) as 720x480 RGB, frame after frame as stored. ffmpeg turns 8-bit
/// 4:2:0 into RGB by its quick route, each chroma sample repeated as DiscCraft does; 10-bit 4:2:0 goes through its
/// filtering route, which on this pattern's sharp colour edges comes within 36 dB of its own quick route (M9.131,
/// measured), so a 10-bit 4:2:0 picture is brought to 8 bits first.
fn reference(ffmpeg: &Path, input: &Path, encode: &[&str], dir: &Path) -> Vec<u8> {
    let out = dir.join("reference.rgb");
    let filter = if encode.contains(&"yuv420p10le") {
        "format=yuv420p,scale=720:480:flags=lanczos"
    } else {
        "scale=720:480:flags=lanczos"
    };
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-i"])
        .arg(input)
        .args(["-fps_mode", "passthrough", "-frames:v"])
        .arg(FRAMES.to_string())
        .args(["-vf", filter, "-pix_fmt", "rgb24"])
        .args(["-f", "rawvideo"])
        .arg(&out)
        .status()
        .unwrap();
    assert!(
        made.success(),
        "ffmpeg could not decode {}",
        input.display()
    );
    std::fs::read(&out).unwrap()
}

/// The mean squared error between two frames.
fn error(a: &[u8], b: &[u8]) -> f64 {
    let sum: u64 = a
        .iter()
        .zip(b)
        .map(|(&a, &b)| u64::from(a.abs_diff(b)).pow(2))
        .sum();
    sum as f64 / a.len() as f64
}

/// Reads the fixture through DiscCraft and compares it with ffmpeg's decode: each frame nearest the reference frame
/// of its own number (not one up to three before or after), and a PSNR of at least `least_db` over them all.
fn check(name: &str, encode: &[&str], least_db: f64) {
    let Some(ffmpeg) = ffmpeg() else {
        println!("skipped: ffmpeg not found");
        return;
    };
    let input = fixture(&ffmpeg, name, encode);
    let dir = TempDir::new("video-oracle").unwrap();
    let theirs = reference(&ffmpeg, &input, encode, &dir);
    assert_eq!(theirs.len(), FRAMES * FRAME, "{name}: ffmpeg's frames");
    let mut ours = Vec::with_capacity(FRAMES * FRAME);
    disccraft_transcode::for_each_frame(
        &input,
        disccraft_transcode::Standard::Ntsc,
        FRAMES as u64,
        false,
        &mut |_, frame| {
            ours.extend_from_slice(frame);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(ours.len(), FRAMES * FRAME, "{name}: DiscCraft's frames");
    let ours = ours.as_chunks::<FRAME>().0;
    let theirs = theirs.as_chunks::<FRAME>().0;
    let mut total = 0.0;
    for (i, frame) in ours.iter().enumerate() {
        let own = error(frame, &theirs[i]);
        for j in i.saturating_sub(3)..(i + 4).min(FRAMES) {
            let other = error(frame, &theirs[j]);
            assert!(
                j == i || other > own,
                "{name}: frame {i} is nearer ffmpeg's frame {j} ({other:.1} against {own:.1})"
            );
        }
        total += own;
    }
    let db = 10.0 * (255.0 * 255.0 / (total / FRAMES as f64).max(1e-9)).log10();
    println!("{name}: {db:.1} dB");
    assert!(db >= least_db, "{name}: {db:.1} dB against ffmpeg's decode");
}

/// One test a file: `name`, ffmpeg's arguments, the least PSNR.
macro_rules! oracle {
    ($($test:ident: $name:literal, [$($arg:literal),*], $db:literal;)*) => {
        $(
            #[test]
            fn $test() {
                check($name, &[$($arg),*], $db);
            }
        )*
    };
}

// 4:2:0 pictures read as ffmpeg reads them come within about 48 dB; 40 leaves room. The chroma of 4:2:2 and 4:1:1 is
// filled in between its samples, where ffmpeg repeats them, which costs the sharp colour edges of the pattern about
// 30 dB; DNxHD is coded at 1280x720 and scaled by each. H.264's 4:2:2 repeats them as ffmpeg does (46 to 49 dB). A
// letterboxed or a stretched picture is about 11 dB.
oracle! {
    mpeg2_program_stream: "mpeg2.mpg", ["-c:v", "mpeg2video", "-b:v", "8M", "-bf", "2", "-g", "15", "-f", "vob"], 40.0;
    mpeg2_transport_stream: "mpeg2.ts", ["-c:v", "mpeg2video", "-b:v", "8M", "-bf", "2", "-g", "15", "-f", "mpegts"], 40.0;
    mpeg2_elementary: "mpeg2.m2v", ["-c:v", "mpeg2video", "-b:v", "8M", "-bf", "2", "-g", "15", "-f", "mpeg2video"], 40.0;
    mpeg2_mkv: "mpeg2.mkv", ["-c:v", "mpeg2video", "-b:v", "8M", "-bf", "2", "-g", "15"], 40.0;
    mpeg2_mxf: "mpeg2.mxf", ["-c:v", "mpeg2video", "-b:v", "8M", "-bf", "2", "-g", "15"], 40.0;
    mpeg1: "mpeg1.mpg", ["-c:v", "mpeg1video", "-b:v", "8M", "-bf", "2", "-g", "15", "-f", "mpeg"], 40.0;
    h264_mp4: "h264.mp4", ["-c:v", "libx264", "-crf", "16", "-bf", "3", "-g", "30", "-pix_fmt", "yuv420p"], 40.0;
    h264_mov: "h264.mov", ["-c:v", "libx264", "-crf", "16", "-bf", "3", "-g", "30", "-pix_fmt", "yuv420p"], 40.0;
    h264_mkv: "h264.mkv", ["-c:v", "libx264", "-crf", "16", "-bf", "3", "-g", "30", "-pix_fmt", "yuv420p"], 40.0;
    h264_ts: "h264.ts", ["-c:v", "libx264", "-crf", "16", "-bf", "3", "-g", "30", "-pix_fmt", "yuv420p", "-f", "mpegts"], 40.0;
    h264_high10_mkv: "h264-high10.mkv", ["-c:v", "libx264", "-crf", "16", "-bf", "3", "-g", "30", "-pix_fmt", "yuv420p10le"], 40.0;
    h264_422_mp4: "h264-422.mp4", ["-c:v", "libx264", "-crf", "16", "-bf", "3", "-g", "30", "-pix_fmt", "yuv422p"], 40.0;
    h264_422_10bit_mov: "h264-422-10.mov", ["-c:v", "libx264", "-crf", "16", "-bf", "3", "-g", "30", "-pix_fmt", "yuv422p10le"], 40.0;
    hevc_mp4: "hevc.mp4", ["-c:v", "libx265", "-crf", "18", "-pix_fmt", "yuv420p", "-x265-params", "log-level=error"], 40.0;
    hevc_mkv: "hevc.mkv", ["-c:v", "libx265", "-crf", "18", "-pix_fmt", "yuv420p", "-x265-params", "log-level=error"], 40.0;
    hevc_10bit_mkv: "hevc-10.mkv", ["-c:v", "libx265", "-crf", "18", "-pix_fmt", "yuv420p10le", "-x265-params", "log-level=error"], 40.0;
    vp8_webm: "vp8.webm", ["-c:v", "libvpx", "-b:v", "6M", "-pix_fmt", "yuv420p"], 40.0;
    vp9_webm: "vp9.webm", ["-c:v", "libvpx-vp9", "-crf", "20", "-b:v", "0", "-pix_fmt", "yuv420p"], 40.0;
    av1_mkv: "av1.mkv", ["-c:v", "libsvtav1", "-crf", "24", "-pix_fmt", "yuv420p"], 40.0;
    av1_mp4: "av1.mp4", ["-c:v", "libsvtav1", "-crf", "24", "-pix_fmt", "yuv420p"], 40.0;
    theora_ogv: "theora.ogv", ["-c:v", "libtheora", "-q:v", "8"], 40.0;
    ffv1_mkv: "ffv1.mkv", ["-c:v", "ffv1"], 40.0;
    png_mov: "png.mov", ["-c:v", "png"], 40.0;
    uyvy_mov: "uyvy.mov", ["-c:v", "rawvideo", "-pix_fmt", "uyvy422"], 40.0;
    mjpeg_mov: "mjpeg.mov", ["-c:v", "mjpeg", "-q:v", "2", "-pix_fmt", "yuvj422p"], 28.0;
    mjpeg_avi: "mjpeg.avi", ["-c:v", "mjpeg", "-q:v", "2", "-pix_fmt", "yuvj422p"], 28.0;
    prores_mov: "prores.mov", ["-c:v", "prores_ks", "-profile:v", "2"], 28.0;
    dnxhd_mov: "dnxhd.mov", ["-vf", "scale=1280:720", "-c:v", "dnxhd", "-b:v", "90M", "-pix_fmt", "yuv422p"], 28.0;
    dv: "dv.dv", ["-c:v", "dvvideo", "-pix_fmt", "yuv411p", "-f", "dv"], 26.0;
    dv_avi: "dv.avi", ["-c:v", "dvvideo", "-pix_fmt", "yuv411p"], 26.0;
}
