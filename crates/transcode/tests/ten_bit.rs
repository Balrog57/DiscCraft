//! M6.735: 10-bit and 4:2:2 video converts to a DVD's MPEG-2 and to a Blu-ray's H.264 as well as 8-bit 4:2:0 does.
//! The conversions take a decoded picture's own planes (brought to 8-bit 4:2:0, M6.575 / M12.50), not RGB as
//! `video_oracle` does, so the 10-bit and the 4:2:2 planes (M9.131: H.264 High 10 and High 4:2:2, and 10-bit HEVC)
//! are checked here through [`disccraft_transcode::transcode`] and [`disccraft_transcode::hd::transcode_h264`].
//! ffmpeg (the oracle, AGENTS.md rule 9) makes two seconds of its moving test pattern at 720x480, 29.97 frames a
//! second, in each format, and measures the PSNR of each conversion against the source, frame by frame in order (its
//! own pairing by time puts a frame of a Matroska file, whose times are rounded to the millisecond, beside its
//! neighbour now and then). Each one's luma comes within 1.5 dB of the 8-bit H.264 source's on the same conversion
//! and its chroma above 45 dB (measured: luma 54.2 to 55.5 dB on the DVD and 44.7 to 45.6 on the Blu-ray, chroma 48 to
//! 66 dB). 4:2:2's chroma is made 4:2:0 by averaging two lines here and by ffmpeg's filter in the reference, which
//! puts it 2 to 16 dB below 4:2:0's; a chroma plane out of place or shifted by the wrong number of bits is below 35 dB.
//! Skipped without ffmpeg.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout
)]

use std::path::{Path, PathBuf};
use std::process::Command;

use disccraft_test_support::{TempDir, ffmpeg, fixtures};
use disccraft_transcode::hd::{HdCodec, HdOptions, transcode_h264};
use disccraft_transcode::{RateMode, Rendering, TranscodeOptions, transcode};

/// The 8-bit 4:2:0 source the others are measured against, then the others: name, ffmpeg's arguments.
const SOURCES: [(&str, &[&str]); 5] = [
    (
        "h264.mp4",
        &[
            "-c:v", "libx264", "-crf", "16", "-bf", "3", "-pix_fmt", "yuv420p",
        ],
    ),
    (
        "h264-high10.mkv",
        &[
            "-c:v",
            "libx264",
            "-crf",
            "16",
            "-bf",
            "3",
            "-pix_fmt",
            "yuv420p10le",
        ],
    ),
    (
        "h264-422.mp4",
        &[
            "-c:v", "libx264", "-crf", "16", "-bf", "3", "-pix_fmt", "yuv422p",
        ],
    ),
    (
        "h264-422-10.mov",
        &[
            "-c:v",
            "libx264",
            "-crf",
            "16",
            "-bf",
            "3",
            "-pix_fmt",
            "yuv422p10le",
        ],
    ),
    (
        "hevc-10.mkv",
        &[
            "-c:v",
            "libx265",
            "-crf",
            "18",
            "-pix_fmt",
            "yuv420p10le",
            "-x265-params",
            "log-level=error",
        ],
    ),
];

/// How far below the 8-bit source's PSNR a conversion's luma may come.
const LUMA_ROOM_DB: f64 = 1.5;

/// The least PSNR of a conversion's chroma.
const LEAST_CHROMA_DB: f64 = 45.0;

/// The file `name` in the fixtures: ffmpeg's `testsrc2` pattern, 720x480 at 30000/1001 for two seconds, marked 4:3,
/// encoded with `encode`. Made once; made beside it and moved into place, as another test binary may make it at the
/// same time.
fn fixture(ffmpeg: &Path, name: &str, encode: &[&str]) -> PathBuf {
    let path = fixtures().join("ten-bit").join(name);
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

/// The colours a Blu-ray's H.264 is written in (BT.709 at 16-235), said to ffmpeg so that it converts nothing itself.
const BT709: &str = "setparams=colorspace=bt709:color_primaries=bt709:color_trc=bt709:range=tv";

/// The PSNR of each plane (Y, Cb, Cr) of `ours` (through the filter `as_ours`) against `source` (through `as_source`)
/// over the first 50 frames, frame by frame in order. (Each is cut to them before they meet: told to stop after 50,
/// ffmpeg 6.1 measured two more, mispaired, and the PSNR came out 11 dB lower, M6.972.)
fn psnr(
    ffmpeg: &Path,
    (ours, as_ours): (&Path, &str),
    (source, as_source): (&Path, &str),
) -> [f64; 3] {
    let graph = format!(
        "[0:v]{as_ours},format=yuv420p,trim=end_frame=50,setpts=N/TB[a];\
         [1:v]{as_source},format=yuv420p,trim=end_frame=50,setpts=N/TB[b];[a][b]psnr"
    );
    let out = Command::new(ffmpeg)
        .args(["-v", "info", "-i"])
        .arg(ours)
        .arg("-i")
        .arg(source)
        .args(["-lavfi", &graph, "-f", "null", "-"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stderr);
    let line = text
        .lines()
        .find(|line| line.contains("PSNR y:"))
        .unwrap_or_else(|| panic!("no PSNR for {}:\n{text}", ours.display()));
    ["y:", "u:", "v:"].map(|key| {
        line.split(key)
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|value| value.parse().ok())
            .unwrap_or_else(|| panic!("no {key} in {line}"))
    })
}

/// `source`'s (made with `encode`) PSNR on the DVD (MPEG-2, BT.601 as the source) and on an SD Blu-ray (H.264, its
/// colours moved to BT.709). The Blu-ray's reference is the source moved to BT.709 by ffmpeg's `colorspace` filter, the
/// matrix only (DiscCraft takes the source's primaries for BT.709's), at the source's own chroma: left to itself,
/// ffmpeg converts between the two by another route for each bit depth, which put the 10-bit 4:2:0 source's chroma
/// 5 to 7 dB lower than the 8-bit one's where DiscCraft's two pictures were the same.
fn convert(ffmpeg: &Path, (source, encode): (&Path, &[&str]), dir: &Path) -> ([f64; 3], [f64; 3]) {
    let name = source.file_name().unwrap().to_string_lossy().into_owned();
    let m2v = dir.join(format!("{name}.m2v"));
    let wav = dir.join(format!("{name}.wav"));
    transcode(
        source,
        &m2v,
        &wav,
        &TranscodeOptions::default(),
        &mut |_| {},
    )
    .unwrap();
    let es = dir.join(format!("{name}.264"));
    let index = dir.join(format!("{name}.index"));
    let options = HdOptions {
        width: 720,
        height: 480,
        fps_num: 30_000,
        fps_den: 1001,
        target_kbps: 8000,
        max_kbps: 15_000,
        codec: HdCodec::H264,
        quality: 5,
        rendering: Rendering::default(),
        mode: RateMode::Vbr,
        interlaced: false,
        wide: false,
    };
    transcode_h264(source, &es, &index, &options, &mut |_| {}).unwrap();
    let chroma = if encode.iter().any(|arg| arg.starts_with("yuv422p")) {
        "yuv422p"
    } else {
        "yuv420p"
    };
    let to_bt709 = format!(
        "setparams=colorspace=smpte170m:color_primaries=bt709:color_trc=bt709:range=tv,         colorspace=all=bt709:format={chroma},{BT709}"
    );
    (
        psnr(ffmpeg, (&m2v, "null"), (source, "null")),
        psnr(ffmpeg, (&es, BT709), (source, &to_bt709)),
    )
}

#[test]
fn ten_bit_and_four_two_two_convert_as_well_as_eight_bit() {
    let Some(ffmpeg) = ffmpeg() else {
        println!("skipped: ffmpeg not found");
        return;
    };
    let dir = TempDir::new("ten-bit").unwrap();
    let [(base_name, base_args), rest @ ..] = &SOURCES;
    let base = fixture(&ffmpeg, base_name, base_args);
    let (dvd, bd) = convert(&ffmpeg, (&base, base_args), dir.path());
    println!("{base_name}: DVD {dvd:.1?} dB, Blu-ray {bd:.1?} dB");
    for (name, args) in rest {
        let source = fixture(&ffmpeg, name, args);
        let (their_dvd, their_bd) = convert(&ffmpeg, (&source, args), dir.path());
        println!("{name}: DVD {their_dvd:.1?} dB, Blu-ray {their_bd:.1?} dB");
        for (disc, theirs, base) in [("DVD", their_dvd, dvd), ("Blu-ray", their_bd, bd)] {
            let [luma, cb, cr] = theirs;
            assert!(
                luma >= base[0] - LUMA_ROOM_DB,
                "{name} on the {disc}: luma {luma:.1} dB, the 8-bit source's {:.1}",
                base[0]
            );
            assert!(
                cb >= LEAST_CHROMA_DB && cr >= LEAST_CHROMA_DB,
                "{name} on the {disc}: chroma {cb:.1} and {cr:.1} dB"
            );
        }
    }
}
