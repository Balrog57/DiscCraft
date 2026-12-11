//! M6.712: DVCPRO HD (SMPTE ST 370) opens wherever DV is read: a raw DV file, a QuickTime movie (`dvh6` / `dvh5` /
//! `dvhp` / `dvhq`), MXF, AVI and Matroska. Each of its four formats (1080/60i at 1 280 pixels a line, 1080/50i at
//! 1 440, 720/60p and 720/50p at 960) is a 16:9 picture of its own size and rate, its fields in their order, with
//! its sound: a raw DV file's stereo pairs (CH1 / CH2 to CH7 / CH8 as streams 1 to 4), the others' own sound track.
//! Each picture is close to ffmpeg's of that frame rather than of the next one. ffmpeg (the outside oracle) makes the
//! files and decodes them for the comparison; skipped without it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_test_support::{ffmpeg, fixtures, temp_path};
use disccraft_transcode::{
    AudioReader, FieldType, FrameReader, audio_stream_count, field_type, probe_video,
};
use std::path::{Path, PathBuf};
use std::process::Command;

/// One second of moving test picture as DVCPRO HD of `size` at `rate` (frames a second; interlaced pictures are made
/// of fields at twice the rate, the upper first) in the container `format`, with `pairs` stereo pairs of tones (pair
/// `n` 440·(n+1) Hz on the left, 660·(n+1) Hz on the right): each its own stream in a raw DV file, else the first one
/// as the file's sound track.
fn fixture(
    ffmpeg: &Path,
    name: &str,
    (size, rate, interlaced): (&str, &str, bool),
    format: &str,
    pairs: usize,
) -> PathBuf {
    let path = fixtures().join(name);
    if path.is_file() {
        return path;
    }
    std::fs::create_dir_all(fixtures()).unwrap();
    let part = temp_path(&path);
    let mut command = Command::new(ffmpeg);
    let _ = command.args(["-v", "error", "-y", "-f", "lavfi", "-i"]);
    let video = if interlaced {
        let _ = command.arg(format!("testsrc2=size={size}:rate={rate}*2"));
        "[0]tinterlace=mode=interleave_top,setfield=tff[v]"
    } else {
        let _ = command.arg(format!("testsrc2=size={size}:rate={rate}"));
        "[0]null[v]"
    };
    for pair in 0..pairs {
        let (left, right) = (440 * (pair + 1), 660 * (pair + 1));
        let _ = command.args([
            "-f",
            "lavfi",
            "-i",
            &format!("aevalsrc=exprs=sin(2*PI*{left}*t)/2|sin(2*PI*{right}*t)/3:s=48000"),
        ]);
    }
    let _ = command.args(["-filter_complex", video, "-map", "[v]"]);
    for pair in 0..pairs {
        let _ = command.args(["-map", &format!("{}:a", pair + 1)]);
    }
    let _ = command.args(["-t", "1", "-c:v", "dvvideo", "-pix_fmt", "yuv422p"]);
    if interlaced {
        let _ = command.args(["-flags", "+ildct"]);
    }
    let made = command
        .args(["-c:a", "pcm_s16le", "-f", format])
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

/// Frame `index` of `path` as ffmpeg decodes it, RGB24 at `width` x `height`: its colour by ITU-R BT.709, as ST 370
/// says (ffmpeg's decoder does not say, and would be taken for BT.601), scaled by area as DiscCraft's pictures are.
fn ffmpeg_frame(ffmpeg: &Path, path: &Path, index: u32, (width, height): (u32, u32)) -> Vec<u8> {
    let output = Command::new(ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(path)
        .arg("-vf")
        .arg(format!(
            "select=eq(n\\,{index}),scale={width}:{height}:flags=area:in_color_matrix=bt709"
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

/// The tone in `samples` (one channel at 48 kHz): its frequency by its rising zero crossings, and its peak.
fn tone(samples: &[f32]) -> (f64, f32) {
    let crossings = samples
        .windows(2)
        .filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0)
        .count();
    let peak = samples.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
    (crossings as f64 * 48_000.0 / samples.len() as f64, peak)
}

/// What each file is: its name, format (size, rate, interlaced) and container, its stereo pairs, and what it opens
/// as: its size, frames a second and fields.
struct Case {
    name: &'static str,
    format: (&'static str, &'static str, bool),
    container: &'static str,
    pairs: usize,
    size: (u32, u32),
    fps: f64,
    fields: FieldType,
}

const I60: (&str, &str, bool) = ("1280x1080", "30000/1001", true);
const I50: (&str, &str, bool) = ("1440x1080", "25", true);
const P60: (&str, &str, bool) = ("960x720", "60000/1001", false);
const P50: (&str, &str, bool) = ("960x720", "50", false);

fn cases() -> Vec<Case> {
    let case = |name, format: (&'static str, &'static str, bool), container, pairs| {
        let (size, fps) = match format {
            I60 => ((1280, 1080), 29.97),
            I50 => ((1440, 1080), 25.0),
            P60 => ((960, 720), 59.94),
            _ => ((960, 720), 50.0),
        };
        Case {
            name,
            format,
            container,
            pairs,
            size,
            fps,
            // The VAUX source control pack's FS = 1 (ST 370 Table 16): field 1, the upper, first.
            fields: if format.2 {
                FieldType::UpperFirst
            } else {
                FieldType::Progressive
            },
        }
    };
    vec![
        // Raw DV: the sound in the frames (ffmpeg writes at most two pairs, and none in 720-line frames).
        case("dvcprohd_1080i60_2pairs.dv", I60, "dv", 2),
        case("dvcprohd_1080i50.dv", I50, "dv", 1),
        case("dvcprohd_720p60.dv", P60, "dv", 0),
        case("dvcprohd_720p50.dv", P50, "dv", 0),
        // The containers: their own sound track.
        case("dvcprohd_1080i60.mov", I60, "mov", 1),
        case("dvcprohd_720p60.mov", P60, "mov", 1),
        case("dvcprohd_1080i50.mxf", I50, "mxf", 1),
        case("dvcprohd_720p50.mxf", P50, "mxf", 1),
        case("dvcprohd_1080i50.avi", I50, "avi", 1),
        case("dvcprohd_720p60.avi", P60, "avi", 1),
        case("dvcprohd_1080i60.mkv", I60, "matroska", 1),
        case("dvcprohd_720p50.mkv", P50, "matroska", 1),
    ]
}

#[test]
fn dvcpro_hd_opens_in_every_container_with_its_pictures_sound_and_fields() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    for case in cases() {
        let name = case.name;
        let path = fixture(&ffmpeg, name, case.format, case.container, case.pairs);
        let probe = probe_video(&path).unwrap();
        assert_eq!((probe.width, probe.height), case.size, "{name}");
        assert!(
            (probe.fps - case.fps).abs() < 0.01,
            "{name}: {} frames a second",
            probe.fps
        );
        assert!(probe.wide, "{name}: DVCPRO HD is 16:9");
        assert!(
            (probe.seconds - 1.0).abs() < 0.05,
            "{name}: {} s",
            probe.seconds
        );
        assert_eq!(probe.has_audio, case.pairs > 0, "{name}");
        assert_eq!(field_type(&path), Some(case.fields), "{name}");
        // A raw DV file's pairs are streams of their own; a container's sound track is one.
        let streams = if case.container == "dv" {
            case.pairs
        } else {
            1
        };
        assert_eq!(audio_stream_count(&path), streams, "{name}");
        for pair in 0..streams {
            let reader = AudioReader::open_stream(&path, pair).unwrap();
            let stereo = reader.read_stereo(4_800, 24_000, 48_000).unwrap();
            assert_eq!(stereo.len(), 48_000, "{name} pair {pair}");
            for (channel, (hz, peak)) in [(0, (440.0, 0.5)), (1, (660.0, 1.0 / 3.0))] {
                let samples: Vec<f32> = stereo.iter().skip(channel).step_by(2).copied().collect();
                let (found, found_peak) = tone(&samples);
                let wanted = hz * (pair + 1) as f64;
                // M12.67: Matroska too (FilmCraft's reader placed PCM blocks at their millisecond times, a gap of 32
                // samples about every 1 024, until filmcraft#5682).
                assert!(
                    (found - wanted).abs() < wanted * 0.01,
                    "{name} pair {pair} channel {channel}: {found} Hz, not {wanted}"
                );
                assert!(
                    (found_peak - peak).abs() < 0.02,
                    "{name} pair {pair} channel {channel}: peak {found_peak}"
                );
            }
        }
        let reader = FrameReader::open(&path).unwrap();
        for index in [0_u32, 7, 21] {
            let seconds = (f64::from(index) + 0.5) / case.fps;
            let (width, height, rgb) = reader.picture(seconds).unwrap();
            let expected = ffmpeg_frame(&ffmpeg, &path, index, (width, height));
            let db = psnr(&rgb, &expected);
            let next = ffmpeg_frame(&ffmpeg, &path, index + 1, (width, height));
            let next_db = psnr(&rgb, &next);
            eprintln!(
                "{name} frame {index} ({width} x {height}): {db:.1} dB against ffmpeg's, {next_db:.1} dB against the next"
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
