//! M12.52: a DVD transcode with the pictures scaled and converted on the graphics card comes out as the processor's
//! "Use Maximum Render Quality" one does: ffmpeg (an outside oracle, AGENTS.md rule 9) makes a 1080p clip and decodes
//! both MPEG-2 streams, and their pictures are compared. Skipped without ffmpeg or a graphics card.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use disccraft_platform::{gpu_adapter, use_gpu_conversion};
use disccraft_test_support::{ffmpeg, temp_path};
use disccraft_transcode::{Rendering, TranscodeOptions, transcode};
use std::path::Path;
use std::process::Command;

fn yuv(ffmpeg: &Path, stream: &Path) -> Vec<u8> {
    let out = Command::new(ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(stream)
        .args(["-f", "rawvideo", "-pix_fmt", "yuv420p", "-"])
        .output()
        .unwrap();
    assert!(out.status.success());
    out.stdout
}

fn psnr(a: &[u8], b: &[u8]) -> f64 {
    let n = a.len().min(b.len());
    let mse = a[..n]
        .iter()
        .zip(&b[..n])
        .map(|(&x, &y)| (f64::from(x) - f64::from(y)).powi(2))
        .sum::<f64>()
        / n as f64;
    if mse == 0.0 {
        99.0
    } else {
        10.0 * (255.0 * 255.0 / mse).log10()
    }
}

#[test]
fn a_dvd_made_on_the_graphics_card_is_the_max_quality_one() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let Some(adapter) = gpu_adapter() else {
        eprintln!("no graphics card; skipping");
        return;
    };
    let dir = temp_path(&std::env::temp_dir().join("disccraft-gpu-conversion"));
    std::fs::create_dir_all(&dir).unwrap();
    let clip = dir.join("clip.mp4");
    let made = Command::new(&ffmpeg)
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "mandelbrot=size=1920x1080:rate=24000/1001",
        ])
        .args([
            "-t", "1", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "16",
        ])
        .arg(&clip)
        .status()
        .unwrap()
        .success();
    assert!(made);
    let options = TranscodeOptions {
        video_bitrate: 8_000_000,
        max_bitrate: 9_000_000,
        rendering: Rendering {
            max_quality: true,
            ..Rendering::default()
        },
        ..TranscodeOptions::default()
    };
    let mut streams = Vec::new();
    for on in [false, true] {
        use_gpu_conversion(on);
        let video = dir.join(format!("gpu-{on}.m2v"));
        let _ = transcode(&clip, &video, &dir.join("sound.wav"), &options, &mut |_| {}).unwrap();
        streams.push(yuv(&ffmpeg, &video));
    }
    let (cpu, gpu) = (&streams[0], &streams[1]);
    assert_eq!(cpu.len(), gpu.len());
    // The luma of every frame (the first 720 × 480 bytes of each 518 400-byte frame).
    let frame = 720 * 480 * 3 / 2;
    let luma = |s: &[u8]| -> Vec<u8> {
        s.chunks(frame)
            .flat_map(|f| f[..720 * 480].to_vec())
            .collect()
    };
    let db = psnr(&luma(cpu), &luma(gpu));
    eprintln!("{adapter}: luma {db:.1} dB against the processor's");
    assert!(db >= 40.0, "{db:.1} dB");
    let _ = std::fs::remove_dir_all(&dir);
}
