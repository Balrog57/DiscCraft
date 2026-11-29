//! M6.570: DV in MXF (SMPTE ST 383's DV-DIF mapping in the generic container) opens: 625/50 4:2:0, 525/60 4:1:1,
//! DVCPRO50 4:2:2 and 16:9, with the file's own sound, its length and its fields' order. Each picture is the one
//! DiscCraft makes of the same DV frames copied out into a raw DV file (the frames are found and in their places), and
//! close to ffmpeg's of that frame rather than of the next one. ffmpeg (the outside oracle) makes the files, copies the
//! frames out and decodes them for the comparison; skipped without it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_test_support::{ffmpeg, fixtures, temp_path};
use disccraft_transcode::{FieldType, FrameReader, field_type, probe_audio_seconds, probe_video};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Two seconds of moving test picture as DV in MXF, with a 440 Hz tone as 16-bit PCM: `size` at `rate`, coded from
/// `pixels`, shown at `aspect`, its fields in `order` (`tff` / `bff`).
fn mxf(
    ffmpeg: &Path,
    name: &str,
    size: &str,
    rate: &str,
    pixels: &str,
    aspect: &str,
    order: &str,
) -> PathBuf {
    let path = fixtures().join(name);
    if path.is_file() {
        return path;
    }
    std::fs::create_dir_all(fixtures()).unwrap();
    let part = temp_path(&path);
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size={size}:rate={rate}"))
        .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"])
        .args(["-vf", &format!("setfield={order}"), "-t", "2"])
        .args(["-c:v", "dvvideo", "-pix_fmt", pixels, "-aspect", aspect])
        .args(["-c:a", "pcm_s16le", "-ar", "48000", "-f", "mxf"])
        .arg(&part)
        .status()
        .unwrap()
        .success();
    assert!(made, "ffmpeg could not make {name}");
    if std::fs::rename(&part, &path).is_err() {
        let _ = std::fs::remove_file(&part);
        assert!(path.is_file(), "{name} could not be moved into place");
    }
    path
}

/// The DV frames of the MXF file `path` copied out by ffmpeg into a raw DV file beside it.
fn raw_dv(ffmpeg: &Path, path: &Path) -> PathBuf {
    let raw = path.with_extension("copied.dv");
    if raw.is_file() {
        return raw;
    }
    let part = temp_path(&raw);
    let copied = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-i"])
        .arg(path)
        .args(["-map", "0:v", "-c", "copy", "-f", "dv"])
        .arg(&part)
        .status()
        .unwrap()
        .success();
    assert!(
        copied,
        "ffmpeg could not copy the frames of {}",
        path.display()
    );
    if std::fs::rename(&part, &raw).is_err() {
        let _ = std::fs::remove_file(&part);
    }
    raw
}

/// Frame `index` of `path` as ffmpeg decodes it, RGB24 at `width` x `height`.
fn ffmpeg_frame(ffmpeg: &Path, path: &Path, index: u32, (width, height): (u32, u32)) -> Vec<u8> {
    let output = Command::new(ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(path)
        .arg("-vf")
        .arg(format!(
            "select=eq(n\\,{index}),scale={width}:{height}:flags=neighbor"
        ))
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .unwrap();
    assert!(output.status.success());
    output.stdout
}

/// The PSNR of `a` against `b` (8-bit samples), dB.
fn psnr(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let error: f64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| (f64::from(*x) - f64::from(*y)).powi(2))
        .sum::<f64>()
        / a.len() as f64;
    if error == 0.0 {
        return f64::INFINITY;
    }
    10.0 * (255.0 * 255.0 / error).log10()
}

#[test]
fn dv_in_mxf_opens_with_its_pictures_sound_and_fields() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let cases = [
        (
            "dv_mxf_pal.mxf",
            "720x576",
            "25",
            "yuv420p",
            "4:3",
            "bff",
            25.0,
            false,
            FieldType::LowerFirst,
        ),
        (
            "dv_mxf_ntsc.mxf",
            "720x480",
            "30000/1001",
            "yuv411p",
            "4:3",
            "bff",
            29.97,
            false,
            FieldType::LowerFirst,
        ),
        (
            "dv_mxf_dv50.mxf",
            "720x576",
            "25",
            "yuv422p",
            "4:3",
            "bff",
            25.0,
            false,
            FieldType::LowerFirst,
        ),
        (
            "dv_mxf_wide.mxf",
            "720x576",
            "25",
            "yuv420p",
            "16:9",
            "tff",
            25.0,
            true,
            FieldType::UpperFirst,
        ),
    ];
    for (name, size, rate, pixels, aspect, order, fps, wide, fields) in cases {
        let path = mxf(&ffmpeg, name, size, rate, pixels, aspect, order);
        let probe = probe_video(&path).unwrap();
        let height = if size.ends_with("576") { 576 } else { 480 };
        assert_eq!((probe.width, probe.height), (720, height), "{name}");
        assert!(
            (probe.fps - fps).abs() < 0.01,
            "{name}: {} frames a second",
            probe.fps
        );
        assert_eq!(probe.wide, wide, "{name}");
        assert!(probe.has_audio, "{name}: the MXF's sound track");
        assert!(
            (probe.seconds - 2.0).abs() < 0.05,
            "{name}: {} s",
            probe.seconds
        );
        let sound = probe_audio_seconds(&path).unwrap();
        assert!((sound - 2.0).abs() < 0.05, "{name}: {sound} s of sound");
        assert_eq!(field_type(&path), Some(fields), "{name}");
        let raw = raw_dv(&ffmpeg, &path);
        let reader = FrameReader::open(&path).unwrap();
        let raw_reader = FrameReader::open(&raw).unwrap();
        for index in [0_u32, 13, 37] {
            let seconds = (f64::from(index) + 0.5) / fps;
            let (width, picture_height, rgb) = reader.picture(seconds).unwrap();
            assert_eq!(
                raw_reader.picture(seconds).unwrap(),
                (width, picture_height, rgb.clone()),
                "{name} frame {index}: as the raw DV file's"
            );
            let expected = ffmpeg_frame(&ffmpeg, &path, index, (width, picture_height));
            let db = psnr(&rgb, &expected);
            let next = ffmpeg_frame(&ffmpeg, &path, index + 1, (width, picture_height));
            let next_db = psnr(&rgb, &next);
            eprintln!(
                "{name} frame {index}: {db:.1} dB against ffmpeg's, {next_db:.1} dB against the next"
            );
            assert!(db > 25.0, "{name} frame {index}: {db:.1} dB against ffmpeg");
            // The test picture moves: the frame after is another picture.
            assert!(
                next_db < db,
                "{name} frame {index} is not frame {}",
                index + 1
            );
        }
    }
}
