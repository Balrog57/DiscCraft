//! M12.55: an HD transcode of a source the graphics card takes runs there (NVIDIA's decoder scales the pictures and its
//! encoder codes them, M12.54): a 10-bit HEVC MP4 and an H.264 Matroska file, made with ffmpeg, become 1080p H.264
//! whose every frame is the source's at its time (ffmpeg, the outside oracle, decodes it and compares it with its own
//! scaling of the source), with the index of its frames. M12.56: a 4:3 source at 29.97 frames a second into 1080p at
//! 23.976 (black bands beside it, some pictures left out), a wide one at 23.976 into 720p at 59.94 (bands above and
//! below, pictures shown two or three times) and a progressive one into 1080i (each frame coded as its two fields)
//! show, frame by frame, the pictures the CPU's path shows (ffmpeg decodes both); M12.57: so do MP4s turned by their
//! matrix (a phone held upright) a quarter either way and a half, turned on the card; a mirrored one goes the other
//! way. M12.58: so do HLG and PQ (HDR) at 10 bits and BT.2020 at 8, their colours converted on the card by a table of
//! the processor's path's conversion. M12.59: so do H.264 and HEVC in transport streams (`.m2ts`, `.ts`). The system's
//! hardware H.264 encoder dropped on several threads at once leaves the process standing (NVIDIA's encoder still had a
//! work item queued when it was released, 0xc0000005). It runs only on a computer with an NVIDIA card; elsewhere it
//! says why and passes (as without ffmpeg).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use disccraft_test_support::{ffmpeg, ffprobe};
use disccraft_transcode::hd::{HdCodec, HdOptions, read_h264_index, transcode_h264};

/// The tests switch the hardware on and off for the whole process: one at a time.
static HARDWARE: Mutex<()> = Mutex::new(());

fn run(ffmpeg: &Path, args: &[&str]) {
    let ok = Command::new(ffmpeg)
        .args(["-v", "error", "-y"])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "ffmpeg {args:?}");
}

/// 1080p 23.976 H.264 at 15 Mbit/s, as a Blu-ray takes it.
fn options() -> HdOptions {
    HdOptions {
        width: 1920,
        height: 1080,
        fps_num: 24_000,
        fps_den: 1001,
        target_kbps: 15_000,
        max_kbps: 40_000,
        codec: HdCodec::H264,
        quality: disccraft_transcode::BEST_QUALITY,
        rendering: disccraft_transcode::Rendering::default(),
        mode: disccraft_transcode::RateMode::Vbr,
        interlaced: false,
        wide: false,
    }
}

/// The mean PSNR (dB) of the 1080p stream `es` against ffmpeg's own scaling of `source` to 1080p, and the frames of
/// each.
fn psnr(ffmpeg: &Path, es: &Path, source: &Path, dir: &Path) -> (f64, usize, usize) {
    let (got, want) = (dir.join("got.yuv"), dir.join("want.yuv"));
    run(
        ffmpeg,
        &[
            "-i",
            &es.to_string_lossy(),
            "-pix_fmt",
            "yuv420p",
            "-f",
            "rawvideo",
            &got.to_string_lossy(),
        ],
    );
    run(
        ffmpeg,
        &[
            "-i",
            &source.to_string_lossy(),
            "-vf",
            "scale=1920:1080:flags=lanczos",
            "-pix_fmt",
            "yuv420p",
            "-f",
            "rawvideo",
            &want.to_string_lossy(),
        ],
    );
    let frame = 1920 * 1080 * 3 / 2;
    let frames =
        |path: &Path| usize::try_from(std::fs::metadata(path).unwrap().len()).unwrap() / frame;
    let compared = Command::new(ffmpeg)
        .args([
            "-v",
            "info",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "yuv420p",
            "-s",
            "1920x1080",
            "-i",
        ])
        .arg(&got)
        .args([
            "-f",
            "rawvideo",
            "-pix_fmt",
            "yuv420p",
            "-s",
            "1920x1080",
            "-i",
        ])
        .arg(&want)
        .args(["-lavfi", "psnr", "-f", "null", "-"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&compared.stderr);
    let mean = said
        .split("average:")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(0.0);
    (mean, frames(&got), frames(&want))
}

#[test]
fn a_source_the_card_takes_is_transcoded_there() {
    let _one = HARDWARE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = std::env::temp_dir().join(format!("disccraft-gpu-transcode-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Two seconds each: 10-bit HEVC (as cameras and phones record) in an MP4 and H.264 in a Matroska file.
    let hevc = dir.join("hevc10.mp4");
    run(
        &ffmpeg,
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=2560x1440:rate=24000/1001",
            "-t",
            "2",
            "-c:v",
            "libx265",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p10le",
            "-x265-params",
            "log-level=error",
            &hevc.to_string_lossy(),
        ],
    );
    let mkv = dir.join("h264.mkv");
    run(
        &ffmpeg,
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=3840x2160:rate=24000/1001",
            "-t",
            "2",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            &mkv.to_string_lossy(),
        ],
    );

    disccraft_platform::use_for_transcodes(true);
    for source in [&hevc, &mkv] {
        let before = disccraft_platform::gpu_transcodes();
        let (es, index) = (dir.join("out.h264"), dir.join("out.idx"));
        let frames = transcode_h264(source, &es, &index, &options(), &mut |_| {}).unwrap();
        if disccraft_platform::gpu_transcodes() == before {
            // No NVIDIA decoder and encoder here: the transcode went another way.
            eprintln!("no NVIDIA card here; skipping");
            disccraft_platform::use_for_transcodes(false);
            return;
        }
        assert_eq!(frames, 48, "{}", source.display());
        let units = read_h264_index(&index).unwrap();
        assert_eq!(units.len(), 48);
        assert!(units[0].keyframe);
        // Each frame shows the source's frame at its time: ffmpeg's scaling of the source, frame for frame.
        let (mean, got, want) = psnr(&ffmpeg, &es, source, &dir);
        assert_eq!((got, want), (48, 48), "{}", source.display());
        assert!(mean > 38.0, "{}: {mean} dB", source.display());
        if let Some(ffprobe) = ffprobe() {
            let probed = Command::new(ffprobe)
                .args([
                    "-v",
                    "error",
                    "-show_entries",
                    "stream=profile,level,width,height",
                    "-of",
                    "csv=p=0",
                ])
                .arg(&es)
                .output()
                .unwrap();
            assert_eq!(
                String::from_utf8_lossy(&probed.stdout).trim(),
                "High,1920,1080,41"
            );
        }
    }
    disccraft_platform::use_for_transcodes(false);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `count` frames of `width` x `height` from `ffmpeg`'s test pattern at `rate` (a moving picture, a frame counter in
/// it), coded as H.264 in an MP4 `path`; `extra` arguments before the output.
fn pattern(ffmpeg: &Path, path: &Path, (width, height, rate): (u32, u32, &str), count: u32) {
    run(
        ffmpeg,
        &[
            "-f",
            "lavfi",
            "-i",
            &format!("testsrc2=s={width}x{height}:rate={rate}"),
            "-frames:v",
            &count.to_string(),
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-qp",
            "8",
            "-pix_fmt",
            "yuv420p",
            &path.to_string_lossy(),
        ],
    );
}

/// The luma planes of the stream `es` decoded by ffmpeg, each `width * height` bytes (as coded, 16–235).
fn luma_planes(ffmpeg: &Path, es: &Path, (width, height): (u32, u32)) -> Vec<Vec<u8>> {
    let raw = es.with_extension("yuv");
    run(
        ffmpeg,
        &[
            "-i",
            &es.to_string_lossy(),
            "-pix_fmt",
            "yuv420p",
            "-f",
            "rawvideo",
            &raw.to_string_lossy(),
        ],
    );
    let bytes = std::fs::read(&raw).unwrap();
    let size = usize::try_from(width * height).unwrap();
    bytes
        .chunks_exact(size + size / 2)
        .map(|frame| frame[..size].to_vec())
        .collect()
}

/// The PSNR (dB) of the luma `a` against `b`.
fn luma_psnr(a: &[u8], b: &[u8]) -> f64 {
    let error: f64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| (f64::from(*x) - f64::from(*y)).powi(2))
        .sum::<f64>()
        / a.len() as f64;
    if error == 0.0 {
        99.0
    } else {
        10.0 * (255.0 * 255.0 / error).log10()
    }
}

/// A stream's luma planes, one a frame.
type Planes = Vec<Vec<u8>>;

/// `source` transcoded with `options` on the graphics card and on the CPU: the two streams' luma planes and their
/// frames, or `None` when the card did not take it (no NVIDIA card, or one whose encoder does not code fields).
fn on_card_and_cpu(
    ffmpeg: &Path,
    source: &Path,
    options: &HdOptions,
    dir: &Path,
) -> Option<(Planes, Planes, u64)> {
    let (es, index) = (dir.join("card.h264"), dir.join("card.idx"));
    disccraft_platform::use_for_transcodes(true);
    let before = disccraft_platform::gpu_transcodes();
    let frames = transcode_h264(source, &es, &index, options, &mut |_| {}).unwrap();
    let on_card = disccraft_platform::gpu_transcodes() > before;
    disccraft_platform::use_for_transcodes(false);
    if !on_card {
        return None;
    }
    assert_eq!(
        read_h264_index(&index).unwrap().len(),
        usize::try_from(frames).unwrap()
    );
    let (cpu_es, cpu_index) = (dir.join("cpu.h264"), dir.join("cpu.idx"));
    let cpu_frames = transcode_h264(source, &cpu_es, &cpu_index, options, &mut |_| {}).unwrap();
    assert_eq!(frames, cpu_frames);
    let size = (options.width, options.height);
    Some((
        luma_planes(ffmpeg, &es, size),
        luma_planes(ffmpeg, &cpu_es, size),
        frames,
    ))
}

/// Each frame of `card` is `cpu`'s (the same picture of the source, coded by two encoders), and the columns
/// `columns` and rows `rows` of each are black.
fn same_frames(
    (card, cpu): (&[Vec<u8>], &[Vec<u8>]),
    width: usize,
    (columns, rows): (&[std::ops::Range<usize>], &[std::ops::Range<usize>]),
    what: &str,
) {
    assert_eq!(card.len(), cpu.len(), "{what}");
    for (at, (a, b)) in card.iter().zip(cpu).enumerate() {
        let psnr = luma_psnr(a, b);
        assert!(psnr > 34.0, "{what}: frame {at} at {psnr:.1} dB");
        let black = |x: usize, y: usize| a[y * width + x].abs_diff(16) <= 3;
        let height = a.len() / width;
        for range in columns {
            assert!(
                range
                    .clone()
                    .all(|x| (0..height).step_by(7).all(|y| black(x, y))),
                "{what}: frame {at}, columns {range:?} not black"
            );
        }
        for range in rows {
            assert!(
                range
                    .clone()
                    .all(|y| (0..width).step_by(7).all(|x| black(x, y))),
                "{what}: frame {at}, rows {range:?} not black"
            );
        }
    }
}

/// `from` with its track's matrix set by ffmpeg's `display` options (`how`) in `to`, the pictures as they are.
fn turn(ffmpeg: &Path, from: &Path, to: &Path, how: &[&str]) {
    let mut arguments = how.to_vec();
    let (from, to) = (from.to_string_lossy(), to.to_string_lossy());
    arguments.extend(["-i", &from, "-c", "copy", &to]);
    run(ffmpeg, &arguments);
}

#[test]
fn the_card_takes_other_shapes_rates_and_fields() {
    let _one = HARDWARE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir: PathBuf =
        std::env::temp_dir().join(format!("disccraft-gpu-shapes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // 4:3 at 29.97 into 1080p at 23.976: 1440 x 1080 in the middle (not scaled), black either side; four of each five
    // pictures, each frame the picture shown at its time.
    let square = dir.join("square.mp4");
    pattern(&ffmpeg, &square, (1440, 1080, "30000/1001"), 60);
    let Some((card, cpu, frames)) = on_card_and_cpu(&ffmpeg, &square, &options(), &dir) else {
        eprintln!("no NVIDIA card here; skipping");
        return;
    };
    assert_eq!(frames, 48);
    same_frames(
        (&card, &cpu),
        1920,
        (&[0..238, 1682..1920], &[]),
        "4:3 at 29.97 into 1080p23.976",
    );

    // 2.4:1 at 23.976 into 720p at 59.94: 1280 x 532 in the middle (not scaled), black above and below; each picture
    // shown two or three times.
    let wide = dir.join("wide.mp4");
    pattern(&ffmpeg, &wide, (1280, 532, "24000/1001"), 24);
    let p720 = HdOptions {
        width: 1280,
        height: 720,
        fps_num: 60_000,
        fps_den: 1001,
        ..options()
    };
    let (card, cpu, frames) = on_card_and_cpu(&ffmpeg, &wide, &p720, &dir).unwrap();
    assert_eq!(frames, 60);
    same_frames(
        (&card, &cpu),
        1280,
        (&[], &[0..92, 628..720]),
        "2.4:1 at 23.976 into 720p59.94",
    );

    // Progressive 29.97 into 1080i: each frame coded as its two fields, the top one first (on a card whose encoder
    // codes fields: NVIDIA's Blackwell cards).
    let progressive = dir.join("progressive.mp4");
    pattern(&ffmpeg, &progressive, (1920, 1080, "30000/1001"), 30);
    let i1080 = HdOptions {
        fps_num: 30_000,
        fps_den: 1001,
        interlaced: true,
        ..options()
    };
    match on_card_and_cpu(&ffmpeg, &progressive, &i1080, &dir) {
        Some((card, cpu, frames)) => {
            assert_eq!(frames, 30);
            same_frames((&card, &cpu), 1920, (&[], &[]), "29.97p into 1080i");
            if let Some(ffprobe) = ffprobe() {
                let probed = Command::new(ffprobe)
                    .args([
                        "-v",
                        "error",
                        "-show_entries",
                        "stream=field_order",
                        "-of",
                        "csv=p=0",
                    ])
                    .arg(dir.join("card.h264"))
                    .output()
                    .unwrap();
                assert_eq!(String::from_utf8_lossy(&probed.stdout).trim(), "tt");
            }
        }
        None => eprintln!("this card's encoder does not code fields; 1080i skipped"),
    }

    // M12.57: turned by its matrix (a phone held upright), a quarter either way and a half: turned on the card as the
    // other paths show it. Coded 1080 x 608, shown 608 x 1080 in the middle of 1080p (not scaled).
    let side = dir.join("side.mp4");
    pattern(&ffmpeg, &side, (1080, 608, "24000/1001"), 24);
    for (rotation, coded, columns) in [
        ("90", &side, vec![0..654, 1266..1920]),
        ("-90", &side, vec![0..654, 1266..1920]),
        ("180", &progressive, vec![]),
    ] {
        let turned = dir.join(format!("turned{rotation}.mp4"));
        turn(&ffmpeg, coded, &turned, &["-display_rotation:v", rotation]);
        let rate = if coded == &side {
            options()
        } else {
            i1080.clone()
        };
        let what = format!("turned {rotation}");
        match on_card_and_cpu(&ffmpeg, &turned, &rate, &dir) {
            Some((card, cpu, _)) => same_frames((&card, &cpu), 1920, (&columns, &[]), &what),
            // 1080i needs a card whose encoder codes fields.
            None => assert_eq!(rotation, "180", "{what} not on the card"),
        }
    }

    // M12.58: HDR and BT.2020 (the processor's path renders them through RGB): converted on the card by a table of
    // that conversion. HLG at 10 bits as phones record (1080p, and 1440p scaled: the card scales before it converts,
    // the processor after), PQ at 10 bits and SDR BT.2020 at 8 bits.
    for (name, size, codec, tags) in [
        (
            "hlg",
            "1920x1080",
            "libx265",
            "colorprim=bt2020:transfer=arib-std-b67:colormatrix=bt2020nc",
        ),
        (
            "hlg scaled",
            "2560x1440",
            "libx265",
            "colorprim=bt2020:transfer=arib-std-b67:colormatrix=bt2020nc",
        ),
        (
            "pq",
            "1920x1080",
            "libx265",
            "colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc",
        ),
        ("bt2020", "1920x1080", "libx264", ""),
    ] {
        let path = dir.join(format!("{}.mp4", name.replace(' ', "_")));
        let source = format!("testsrc2=s={size}:rate=24000/1001");
        let mut arguments = vec![
            "-f",
            "lavfi",
            "-i",
            &source,
            "-frames:v",
            "12",
            "-c:v",
            codec,
        ];
        let x265 = format!("log-level=error:{tags}");
        if codec == "libx265" {
            arguments.extend([
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p10le",
                "-x265-params",
                &x265,
            ]);
        } else {
            arguments.extend(["-preset", "ultrafast", "-pix_fmt", "yuv420p"]);
            arguments.extend(["-color_primaries", "bt2020", "-color_trc", "bt709"]);
            arguments.extend(["-colorspace", "bt2020nc"]);
        }
        let path_text = path.to_string_lossy();
        arguments.push(&path_text);
        run(&ffmpeg, &arguments);
        let (card, cpu, frames) = on_card_and_cpu(&ffmpeg, &path, &options(), &dir)
            .unwrap_or_else(|| panic!("{name} not on the card"));
        assert_eq!(frames, 12);
        same_frames((&card, &cpu), 1920, (&[], &[]), name);
    }

    // Mirrored: not on the card.
    let mirrored = dir.join("mirrored.mp4");
    turn(&ffmpeg, &side, &mirrored, &["-display_hflip"]);
    disccraft_platform::use_for_transcodes(true);
    let before = disccraft_platform::gpu_transcodes();
    let (es, index) = (dir.join("mirrored.h264"), dir.join("mirrored.idx"));
    let frames = transcode_h264(&mirrored, &es, &index, &options(), &mut |_| {}).unwrap();
    assert_eq!(disccraft_platform::gpu_transcodes(), before);
    assert_eq!(frames, 24);
    disccraft_platform::use_for_transcodes(false);
    let _ = std::fs::remove_dir_all(&dir);
}

/// M12.59: a transport stream (a Blu-ray's `.m2ts` with its 192-byte packets, a recorder's `.ts`) goes on the card
/// too: H.264 and 10-bit HEVC, put into each by ffmpeg as they are, become frames the CPU's path makes from them.
#[test]
fn transport_streams_go_on_the_card() {
    let _one = HARDWARE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = disccraft_test_support::TempDir::new("gpu-transport-streams").unwrap();
    let h264 = dir.join("h264.mp4");
    pattern(&ffmpeg, &h264, (1920, 1080, "24000/1001"), 48);
    let hevc = dir.join("hevc10.mp4");
    run(
        &ffmpeg,
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=2560x1440:rate=24000/1001",
            "-frames:v",
            "48",
            "-c:v",
            "libx265",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p10le",
            "-x265-params",
            "log-level=error",
            &hevc.to_string_lossy(),
        ],
    );
    let mut streams = Vec::new();
    for (from, name, m2ts) in [
        (&h264, "h264.m2ts", true),
        (&h264, "h264.ts", false),
        (&hevc, "hevc10.m2ts", true),
    ] {
        let to = dir.join(name);
        let mode = if m2ts { "1" } else { "0" };
        run(
            &ffmpeg,
            &[
                "-i",
                &from.to_string_lossy(),
                "-c",
                "copy",
                "-f",
                "mpegts",
                "-mpegts_m2ts_mode",
                mode,
                &to.to_string_lossy(),
            ],
        );
        streams.push(to);
    }
    // The MP4 says whether there is a card that takes these at all.
    if on_card_and_cpu(&ffmpeg, &h264, &options(), &dir).is_none() {
        eprintln!("no NVIDIA card here; skipping");
        return;
    }
    for source in &streams {
        let what = source.display().to_string();
        let (card, cpu, frames) = on_card_and_cpu(&ffmpeg, source, &options(), &dir)
            .unwrap_or_else(|| panic!("the card did not take {what}"));
        assert_eq!(frames, 48, "{what}");
        same_frames((&card, &cpu), 1920, (&[], &[]), &what);
    }
}

/// M12.60: an interlaced source whose fields stay apart (1080i H.264 into 1080i at its rate) goes on the card too:
/// decoded woven, scaled across only (1440 wide too), each frame coded as its two fields in the source's order (the
/// top first or the bottom), and its frames are the CPU's path's (which scales each field on its own).
#[test]
fn interlaced_sources_keep_their_fields_on_the_card() {
    let _one = HARDWARE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg(), ffprobe()) else {
        eprintln!("ffmpeg / ffprobe not found; skipping");
        return;
    };
    let dir = disccraft_test_support::TempDir::new("gpu-interlaced").unwrap();
    let mut interlaced = options();
    interlaced.interlaced = true;
    interlaced.fps_num = 30_000;
    interlaced.fps_den = 1001;
    // A progressive source into 1080i says whether the card here codes fields at all.
    let progressive = dir.join("progressive.mp4");
    pattern(&ffmpeg, &progressive, (1920, 1080, "30000/1001"), 30);
    if on_card_and_cpu(&ffmpeg, &progressive, &interlaced, &dir).is_none() {
        eprintln!("no NVIDIA card here that codes fields; skipping");
        return;
    }
    for (name, width, interleave, order, top_first) in [
        (
            "tff1920.m2ts",
            1920,
            "interleave_top",
            "tff=1:bframes=0",
            true,
        ),
        (
            "bff1920.m2ts",
            1920,
            "interleave_bottom",
            "bff=1:bframes=0",
            false,
        ),
        (
            "tff1440.m2ts",
            1440,
            "interleave_top",
            "tff=1:bframes=0",
            true,
        ),
    ] {
        let source = dir.join(name);
        run(
            &ffmpeg,
            &[
                "-f",
                "lavfi",
                "-i",
                &format!(
                    "testsrc2=s=1920x1080:rate=60000/1001,scale={width}:1080,tinterlace=mode={interleave},format=yuv420p"
                ),
                "-t",
                "1",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-qp",
                "10",
                "-flags",
                "+ildct+ilme",
                "-x264-params",
                order,
                "-aspect",
                "16:9",
                "-f",
                "mpegts",
                &source.to_string_lossy(),
            ],
        );
        let (card, cpu, frames) = on_card_and_cpu(&ffmpeg, &source, &interlaced, &dir)
            .unwrap_or_else(|| panic!("the card did not take {name}"));
        assert_eq!(frames, 30, "{name}");
        same_frames((&card, &cpu), 1920, (&[], &[]), name);
        // The card's stream is coded as fields, in the source's order.
        let probed = Command::new(&ffprobe)
            .args([
                "-v",
                "error",
                "-select_streams",
                "v:0",
                // A field a packet: the first frame takes two.
                "-read_intervals",
                "%+#4",
                "-show_entries",
                "frame=interlaced_frame,top_field_first",
                "-of",
                "csv=p=0",
            ])
            .arg(dir.join("card.h264"))
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&probed.stdout).into_owned();
        let first = text
            .lines()
            .next()
            .unwrap_or_default()
            .trim_end_matches(',');
        assert_eq!(
            first,
            if top_first { "1,1" } else { "1,0" },
            "{name}: {text}"
        );
    }
}

/// The system's hardware H.264 encoder (Media Foundation's; NVIDIA's on an NVIDIA card) opened, fed a few small
/// pictures, finished and dropped over and over on four threads at once. NVIDIA's encoder can still have a work item
/// of its own queued when it is shut down: released at once, the item ran on the freed encoder (0xc0000005, the whole
/// test process gone, seen in the shapes test's mirrored source under the gate's load). Without the wait before the
/// release this test crashed in 1 to 17 seconds (6 runs of 6); the crash ends the process, so it fails by the
/// binary's exit code.
#[test]
fn encoders_dropped_on_several_threads_at_once_do_not_crash() {
    use disccraft_platform::{HwCodec, HwVideoConfig, HwVideoEncoder};

    const THREADS: usize = 4;
    const FRAMES: usize = 4;
    const RUNNING: std::time::Duration = std::time::Duration::from_secs(20);

    let _one = HARDWARE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let config = HwVideoConfig {
        codec: HwCodec::H264,
        width: 640,
        height: 360,
        fps_num: 24_000,
        fps_den: 1001,
        bitrate: 15_000_000,
        max_bitrate: 40_000_000,
        buffer_bits: 40_000_000,
        gop: 24,
        b_frames: 0,
        slices: 4,
        sar: (1, 1),
        cbr: false,
        fields: None,
    };
    if disccraft_platform::hardware_h264_encoders().is_empty() {
        eprintln!("no hardware H.264 encoder; skipping");
        return;
    }
    if let Err(error) = HwVideoEncoder::open(&config) {
        eprintln!("the hardware H.264 encoder refuses 640 x 360 ({error}); skipping");
        return;
    }
    let (width, height) = (640usize, 360usize);
    let round = |config: &HwVideoConfig| {
        let mut encoder = HwVideoEncoder::open(config).unwrap();
        let mut picture = vec![128u8; width * height * 3 / 2];
        let mut packets = 0;
        for frame in 0..FRAMES {
            for (index, byte) in picture.iter_mut().take(width * height).enumerate() {
                *byte = u8::try_from((index + frame * 7) % 200 + 16).unwrap();
            }
            let pts = i64::try_from(frame).unwrap() * 417_083;
            packets += encoder.encode(&picture, pts, frame == 0).unwrap().len();
        }
        packets += encoder.finish().unwrap().len();
        assert_eq!(packets, FRAMES);
    };
    let started = std::time::Instant::now();
    let rounds = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..THREADS {
            scope.spawn(|| {
                while started.elapsed() < RUNNING {
                    // Each encoder on a thread of its own, which ends after it.
                    std::thread::scope(|inner| {
                        inner.spawn(|| round(&config));
                    });
                    rounds.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            });
        }
    });
    eprintln!(
        "{} encoders opened and dropped in {:?}",
        rounds.into_inner(),
        started.elapsed()
    );
}
