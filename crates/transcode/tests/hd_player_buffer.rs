//! M6.1027 / M6.1028: the H.264 of an HD Blu-ray is in the player's buffer in time, at the maximum bit rate: a picture that
//! fades in from black took twice what the buffer holds, and encodes of earlier versions in a cache are put right. Checked
//! with a leaky bucket of its own and ffmpeg as the decoder (skipped without it).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::path::{Path, PathBuf};
use std::process::Command;

use disccraft_test_support::{TempDir, ffmpeg};
use disccraft_transcode::RateMode;
use disccraft_transcode::hd::{
    AccessUnit, HdCodec, HdOptions, HdPart, fits_the_buffer, keep_h264_to_the_buffer,
    read_h264_index, transcode_h264, write_h264_index,
};

/// The pictures of a clip.
const PICTURES: usize = 40;

/// 1080p 23.976 at 35 Mbit/s, 40 at the most.
fn options() -> HdOptions {
    HdOptions {
        width: 1920,
        height: 1080,
        fps_num: 24_000,
        fps_den: 1001,
        target_kbps: 35_000,
        max_kbps: 40_000,
        codec: HdCodec::H264,
        quality: disccraft_transcode::BEST_QUALITY,
        rendering: disccraft_transcode::Rendering::default(),
        mode: RateMode::Vbr,
        interlaced: false,
        wide: false,
    }
}

fn clip(ffmpeg: &Path, dir: &TempDir, pictures: &str) -> PathBuf {
    let path = dir.join("clip.mp4");
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", pictures])
        .args(["-frames:v", &PICTURES.to_string(), "-c:v", "libx264"])
        .args(["-preset", "ultrafast", "-crf", "8", "-pix_fmt", "yuv420p"])
        .arg(&path)
        .status();
    assert!(made.is_ok_and(|status| status.success()));
    path
}

/// The most bits of `units` that wait in a player for their time when 40 Mbit come a second: those of a picture are there
/// when it is decoded, and no more than the buffer holds (30 Mbit) came before.
fn waiting(units: &[AccessUnit]) -> f64 {
    let (mut held, mut most) = (0_f64, 0_f64);
    let mut before = units[0].dts;
    for unit in units {
        let came = (unit.dts - before) as f64 / 90_000.0 * 40e6;
        held = (held - came).max(0.0) + f64::from(unit.len) * 8.0;
        most = most.max(held);
        before = unit.dts;
    }
    most
}

/// How many pictures ffmpeg makes of `stream`, without an error.
fn decoded(ffmpeg: &Path, stream: &Path) -> usize {
    let output = Command::new(ffmpeg)
        .args(["-v", "error", "-xerror", "-f", "h264", "-i"])
        .arg(stream)
        .args(["-f", "framecrc", "-"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success() && said.is_empty(), "{said}");
    let lines = String::from_utf8_lossy(&output.stdout).into_owned();
    lines.lines().filter(|line| !line.starts_with('#')).count()
}

/// The bytes of `units`, one after the other.
fn bytes(stream: &[u8], units: &[AccessUnit]) -> Vec<u8> {
    let of = |unit: &AccessUnit| &stream[unit.offset as usize..][..unit.len as usize];
    units.iter().flat_map(of).copied().collect()
}

#[test]
fn a_picture_that_fades_in_from_black_is_in_the_buffer_in_time() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("hd-player-buffer").unwrap();
    let source = clip(
        &ffmpeg,
        &dir,
        "testsrc2=s=1920x1080:r=24000/1001,format=yuv420p,noise=alls=40,fade=in:12:40",
    );
    let (es, index) = (dir.join("video.h264"), dir.join("video.idx"));
    let frames = transcode_h264(&source, &es, &index, &options(), &mut |_| {}).unwrap();
    let units = read_h264_index(&index).unwrap();
    assert_eq!((frames, units.len()), (PICTURES as u64, PICTURES));
    // (39 Mbit before.)
    let waiting = waiting(&units);
    assert!(waiting <= 30e6, "{waiting}");
    // It is not made smaller than it has to be.
    assert!(waiting > 24e6, "{waiting}");
    assert!(fits_the_buffer(&units, &options()));
    assert_eq!(decoded(&ffmpeg, &es), PICTURES);
    // Every picture is shown at its time.
    let mut shown: Vec<i64> = units.iter().map(|unit| unit.pts).collect();
    shown.sort_unstable();
    let times = (0..PICTURES as i64).map(|picture| picture * 90_000 * 1001 / 24_000);
    assert!(shown.into_iter().eq(times));
}

#[test]
fn an_encode_from_before_is_put_right() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("hd-player-buffer-cached").unwrap();
    let source = clip(&ffmpeg, &dir, "testsrc2=s=1920x1080:r=24000/1001");
    let (es, index) = (dir.join("video.h264"), dir.join("video.idx"));
    let options = options();
    let part = HdPart::default();
    let _ = transcode_h264(&source, &es, &index, &options, &mut |_| {}).unwrap();
    let keep = || keep_h264_to_the_buffer(&source, (&es, &index), &options, &part).unwrap();
    assert!(!keep());

    // The same stream with pictures of 4.8 Mbit in its second group (zeros behind their NAL units).
    let (stream, units) = (
        std::fs::read(&es).unwrap(),
        read_h264_index(&index).unwrap(),
    );
    let start = units.iter().skip(1).position(|unit| unit.keyframe).unwrap() + 1;
    let mut large = Vec::new();
    let mut places = units.clone();
    for (number, place) in places.iter_mut().enumerate() {
        let offset = large.len();
        large.extend(bytes(&stream, &units[number..=number]));
        if (start..start + 15).contains(&number) {
            large.resize(offset + 600_000, 0);
        }
        place.offset = offset as u64;
        place.len = (large.len() - offset) as u32;
    }
    assert!(waiting(&places) > 30e6);
    std::fs::write(&es, &large).unwrap();
    write_h264_index(&index, &places).unwrap();

    assert!(keep());
    let (kept, found) = (
        std::fs::read(&es).unwrap(),
        read_h264_index(&index).unwrap(),
    );
    assert!(fits_the_buffer(&found, &options) && waiting(&found) <= 30e6);
    assert_eq!(decoded(&ffmpeg, &es), PICTURES);
    let times = |units: &[AccessUnit]| {
        let time = |unit: &AccessUnit| (unit.pts, unit.dts, unit.keyframe);
        units.iter().map(time).collect::<Vec<_>>()
    };
    assert_eq!(times(&found), times(&units));
    // The group before it is as it was, in a file as long as it was.
    assert_eq!(found[..start], places[..start]);
    assert!(bytes(&kept, &found[..start]) == bytes(&stream, &units[..start]));
    assert_eq!(kept.len(), large.len());
    assert!(!keep());

    // Another encoder's (here: one that keeps a picture more) stays as it is.
    let set = (0..large.len() - 5).find(|at| large[*at..*at + 3] == [0x47, 0x8C, 0x18]);
    let mut other = large.clone();
    other[set.unwrap() + 4] ^= 0x10;
    std::fs::write(&es, &other).unwrap();
    write_h264_index(&index, &places).unwrap();
    assert!(!keep());
    assert!(std::fs::read(&es).unwrap() == other);
    assert_eq!(read_h264_index(&index).unwrap(), places);
}
