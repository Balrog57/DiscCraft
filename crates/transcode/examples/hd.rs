//! Encode a file to HD H.264 (Blu-ray settings), or HEVC (M12.43), or MPEG-2 (M6.760), and print the access-unit
//! index summary. M6.760: `DISCCRAFT_KBPS` another target rate, `DISCCRAFT_SCAN_FILE` where MPEG-2's one-pass VBR keeps
//! its scan (timing an encode at another rate that reads it). `DISCCRAFT_MAX_QUALITY=1`: "Use Maximum Render Quality".
//!
//! `cargo run --release -p disccraft-transcode --example hd -- <input> <out.h264> <out.idx> [h264|hevc|mpeg2]
//! [width height]`

use std::error::Error;
use std::path::Path;

use disccraft_transcode::hd::{HdCodec, HdOptions, read_h264_index, transcode_h264_range};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().collect();
    let (Some(input), Some(es), Some(index)) = (args.get(1), args.get(2), args.get(3)) else {
        return Err("usage: hd <input> <out.h264> <out.idx>".into());
    };
    let codec = match args.get(4).map(String::as_str) {
        Some("hevc") => HdCodec::Hevc,
        Some("mpeg2") => HdCodec::Mpeg2,
        _ => HdCodec::H264,
    };
    let size =
        |at: usize, default: u32| args.get(at).and_then(|n| n.parse().ok()).unwrap_or(default);
    let options = HdOptions {
        width: size(5, 1920),
        height: size(6, 1080),
        fps_num: 24000,
        fps_den: 1001,
        target_kbps: std::env::var("DISCCRAFT_KBPS")
            .ok()
            .and_then(|kbps| kbps.parse().ok())
            .unwrap_or(12_000),
        max_kbps: 30_000,
        codec,
        quality: disccraft_transcode::BEST_QUALITY,
        rendering: disccraft_transcode::Rendering {
            max_quality: std::env::var_os("DISCCRAFT_MAX_QUALITY").is_some_and(|on| on == "1"),
            ..disccraft_transcode::Rendering::default()
        },
        mode: disccraft_transcode::RateMode::Vbr,
        interlaced: false,
        wide: false,
    };
    let started = std::time::Instant::now();
    let scan = std::env::var_os("DISCCRAFT_SCAN_FILE").map(std::path::PathBuf::from);
    let frames = transcode_h264_range(
        Path::new(input),
        (Path::new(es), Path::new(index)),
        &options,
        (filmcraft_time::Tick(0), None),
        scan.as_deref(),
        &mut |_| {},
    )?;
    let units = read_h264_index(Path::new(index))?;
    let keyframes = units.iter().filter(|u| u.keyframe).count();
    println!(
        "frames {frames}, units {}, keyframes {keyframes}, first pts/dts {:?}, {:.1} s",
        units.len(),
        units.first().map(|u| (u.pts, u.dts)),
        started.elapsed().as_secs_f64()
    );
    Ok(())
}
