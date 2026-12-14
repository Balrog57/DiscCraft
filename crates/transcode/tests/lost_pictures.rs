//! M6.777 (GitHub #68): transport streams with pictures missing in the middle: packets lost (a broadcast), and a pause
//! while the clock ran on. They are read at their own rate with each picture at its time; before, the rate was the
//! pictures' count over the time, so H.264 ran slow up to the gap, and it stopped at the damaged picture. Needs ffmpeg
//! with libx264 (and libx265 for HEVC); skipped without.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_test_support::{TempDir, ffmpeg};
use std::path::{Path, PathBuf};
use std::process::Command;

const RATE: usize = 25;
/// A transport stream packet.
const PACKET: usize = 188;

/// Five seconds of SD, whose clock starts at `clock` seconds; `name` its file.
fn recording(
    ffmpeg: &Path,
    dir: &TempDir,
    name: &str,
    clock: u32,
    options: &[&str],
) -> Option<PathBuf> {
    let out = dir.join(name);
    Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size=720x576:rate={RATE},format=yuv420p"))
        .args(["-f", "lavfi", "-i", "sine=frequency=400:sample_rate=48000"])
        .args(["-t", "5", "-g", "12", "-bf", "2"])
        .args(options)
        .args(["-c:a", "ac3", "-output_ts_offset", &clock.to_string()])
        .args(["-f", "mpegts"])
        .arg(&out)
        .status()
        .is_ok_and(|status| status.success())
        .then_some(out)
}

/// The picture of `file` in the middle of frame `frame`.
fn picture(file: &Path, frame: usize) -> Vec<u8> {
    disccraft_transcode::frame_at(file, (frame as f64 + 0.4) / RATE as f64)
        .unwrap()
        .2
}

fn length_and_rate(file: &Path) -> (f64, f64) {
    let probe = disccraft_transcode::probe_video(file).unwrap();
    (probe.seconds, probe.fps)
}

#[test]
fn a_stream_with_pictures_missing_keeps_its_rate_and_each_picture_its_time() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("lost").unwrap();
    let x264 = "keyint=12:min-keyint=12:scenecut=0";
    let x265 = "keyint=12:min-keyint=12:scenecut=0:open-gop=0:log-level=error";
    let codecs: [(&str, &[&str]); 3] = [
        (
            "h264",
            &["-c:v", "libx264", "-b:v", "3M", "-x264-params", x264],
        ),
        (
            "hevc",
            &["-c:v", "libx265", "-b:v", "3M", "-x265-params", x265],
        ),
        ("mpeg2", &["-c:v", "mpeg2video", "-b:v", "6M"]),
    ];
    for (codec, options) in codecs {
        let file = |name: &str, clock| {
            recording(&ffmpeg, &dir, &format!("{codec}-{name}.ts"), clock, options)
        };
        let (Some(whole), Some(later)) = (file("whole", 1), file("later", 9)) else {
            eprintln!("ffmpeg cannot make {codec}; skipping it");
            continue;
        };
        assert!(!disccraft_transcode::has_lost_pictures(&whole), "{codec}");
        assert!(!disccraft_transcode::is_joined_apart(&whole), "{codec}");
        let bytes = std::fs::read(&whole).unwrap();

        // About half a second of packets lost from 1.9 seconds on.
        let packets = bytes.len() / PACKET;
        let (from, to) = (packets * 3 / 8 * PACKET, packets / 2 * PACKET);
        let lost = dir.join(format!("{codec}-lost.ts"));
        std::fs::write(&lost, [&bytes[..from], &bytes[to..]].concat()).unwrap();
        assert!(disccraft_transcode::has_lost_pictures(&lost), "{codec}");
        let (seconds, fps) = length_and_rate(&lost);
        assert!((seconds - 5.0).abs() < 0.02, "{codec}: {seconds}");
        assert!((fps - 25.0).abs() < 1e-6, "{codec}: {fps}");
        // Every frame shows something, and those away from the gap (a GOP after it) their own picture.
        for frame in 0..125 {
            let shown = picture(&lost, frame);
            if !(40..80).contains(&frame) {
                assert!(
                    shown == picture(&whole, frame),
                    "{codec}: lost: frame {frame}"
                );
            }
        }

        // Five seconds, three without anything, and five more, by one clock.
        let paused = dir.join(format!("{codec}-paused.ts"));
        std::fs::write(&paused, [bytes, std::fs::read(&later).unwrap()].concat()).unwrap();
        assert!(disccraft_transcode::has_lost_pictures(&paused), "{codec}");
        assert!(
            !disccraft_transcode::ts_index::is_joined(&paused),
            "{codec}"
        );
        let (seconds, fps) = length_and_rate(&paused);
        assert!((seconds - 13.0).abs() < 0.02, "{codec}: {seconds}");
        assert!((fps - 25.0).abs() < 1e-6, "{codec}: {fps}");
        for frame in [0, 60, 124, 125, 160, 199, 200, 201, 260, 324, 130, 10] {
            let own = match frame {
                0..125 => frame,
                125..200 => 124,
                _ => frame - 200,
            };
            assert!(
                picture(&paused, frame) == picture(&whole, own),
                "{codec}: paused: frame {frame}"
            );
        }
    }
}

/// M6.1019: clips joined by copying their streams (ffmpeg's concat). Each has sound that ends a little after its picture, so
/// the next one's first picture comes a little later than the last one's end: that is no picture missing. Or the next one
/// starts with the last one's last picture, when its sound ends earlier. Their pictures were shown evenly spread over the
/// whole file, so after many short clips they were far from their sound.
#[test]
fn clips_joined_a_little_apart_keep_each_picture_its_time() {
    const CLIPS: usize = 12;
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("joined-apart").unwrap();
    let x264 = "keyint=12:min-keyint=12:scenecut=0";
    let x265 = "keyint=12:min-keyint=12:scenecut=0:open-gop=0:log-level=error";
    let codecs: [(&str, &[&str]); 3] = [
        (
            "h264",
            &["-c:v", "libx264", "-b:v", "3M", "-x264-params", x264],
        ),
        (
            "hevc",
            &["-c:v", "libx265", "-b:v", "3M", "-x265-params", x265],
        ),
        ("mpeg2", &["-c:v", "mpeg2video", "-b:v", "6M"]),
    ];
    for (codec, options) in codecs {
        let one = |name: &str, options: &[&str]| {
            recording(&ffmpeg, &dir, &format!("{codec}-{name}.ts"), 1, options)
        };
        let (Some(long), Some(short)) = (
            one("long", options),
            one("short", &[options, &["-t", "1"]].concat()),
        ) else {
            eprintln!("ffmpeg cannot make {codec}; skipping it");
            continue;
        };
        // How long a short one of 25 pictures is until the next one.
        for length in [1.024, 0.96] {
            let name = |path: &Path| path.file_name().unwrap().to_str().unwrap().to_owned();
            let list = dir.join(format!("{codec}.txt"));
            let files = format!("file '{}'\nduration {length}\n", name(&short)).repeat(CLIPS);
            std::fs::write(&list, files + &format!("file '{}'\n", name(&long))).unwrap();
            let joined = dir.join(format!("{codec}-{length}.ts"));
            let made = Command::new(&ffmpeg)
                .args(["-v", "fatal", "-y", "-f", "concat", "-i"])
                .arg(&list)
                .args(["-c", "copy"])
                .arg(&joined)
                .status();
            assert!(made.unwrap().success());
            assert!(!disccraft_transcode::has_lost_pictures(&joined), "{codec}");
            assert!(
                !disccraft_transcode::ts_index::is_joined(&joined),
                "{codec}"
            );
            // MPEG-2's pictures were shown at their times, but for two that have the same.
            let was_wrong = codec != "mpeg2" || length < 1.0;
            assert!(
                disccraft_transcode::is_joined_apart(&joined) == was_wrong,
                "{codec}: {length}"
            );
            let (seconds, _) = length_and_rate(&joined);
            let last = CLIPS as f64 * length;
            assert!((seconds - last - 5.0).abs() < 0.05, "{codec}: {seconds}");
            let is_shown = |start: f64, frame: usize, of: &Path| {
                let time = start + (frame as f64 + 0.4) / RATE as f64;
                let shown = disccraft_transcode::frame_at(&joined, time).unwrap().2;
                assert!(
                    shown == picture(of, frame),
                    "{codec}: {length}: {start} s: frame {frame}"
                );
            };
            for clip in [0, 1, 6, CLIPS - 1] {
                for frame in [0, 1, 12, 23] {
                    is_shown(clip as f64 * length, frame, &short);
                }
            }
            for frame in [0, 1, 60, 124] {
                is_shown(last, frame, &long);
            }
        }
    }
}

/// M6.1056: and of interlaced ones each field, where their frames are made one moment each (for a progressive disc, and
/// small pictures): which field is shown was told by an even spacing from the start of the file, so after a joint it was
/// up to half a frame from its time.
#[test]
fn interlaced_clips_joined_a_little_apart_show_each_field_at_its_time() {
    const CLIPS: usize = 12;
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("joined-fields").unwrap();
    // Flat fields, 50 a second, in five greys that take turns: clips of a second and one of five.
    let grey = |field: usize| 40 + 40 * (field % 5);
    let x264 = "keyint=12:min-keyint=12:scenecut=0:tff=1";
    let codecs: [(&str, &[&str]); 2] = [
        ("h264", &["-c:v", "libx264", "-x264-params", x264]),
        ("mpeg2", &["-c:v", "mpeg2video", "-g", "12", "-bf", "2"]),
    ];
    for (codec, options) in codecs {
        let clip = |name: &str, seconds: &str| {
            let clip = dir.join(format!("{codec}-{name}.ts"));
            let made = Command::new(&ffmpeg)
                .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
                .arg("color=size=720x576:rate=50,format=yuv420p,geq=lum=40+40*mod(N\\,5):cb=128:cr=128")
                .args(["-vf", "tinterlace=interleave_top", "-t", seconds])
                .args(options)
                .args(["-b:v", "6M", "-flags", "+ildct+ilme"])
                .arg(&clip)
                .status();
            made.is_ok_and(|status| status.success()).then_some(clip)
        };
        let (Some(_), Some(long)) = (clip("short", "1"), clip("long", "5")) else {
            eprintln!("ffmpeg cannot make {codec}; skipping it");
            continue;
        };
        // (12 ms from the last frame's end to the next one's start.)
        let length = 1.012;
        let list = dir.join(format!("{codec}.txt"));
        let files = format!("file '{codec}-short.ts'\nduration {length}\n").repeat(CLIPS);
        std::fs::write(&list, files + &format!("file '{codec}-long.ts'\n")).unwrap();
        let joined = dir.join(format!("{codec}-joined.ts"));
        let made = Command::new(&ffmpeg)
            .args(["-v", "fatal", "-y", "-f", "concat", "-i"])
            .arg(&list)
            .args(["-c", "copy"])
            .arg(&joined)
            .status();
        assert!(made.unwrap().success());
        // (What an earlier DiscCraft made of them is made again.)
        assert!(!disccraft_transcode::is_joined_apart(&long), "{codec}");
        assert!(disccraft_transcode::is_joined_apart(&joined), "{codec}");
        let reader = disccraft_transcode::FrameReader::open(&joined).unwrap();
        for clip in 0..=CLIPS {
            for field in [10, 11, 23, 36, 161, 228] {
                if clip < CLIPS && field >= 50 {
                    continue;
                }
                let time = clip as f64 * length + (field as f64 + 0.5) / 50.0;
                let (width, height, rgb) = reader.picture(time).unwrap();
                let middle = (height as usize / 2 * width as usize + width as usize / 2) * 3;
                // (RGB's white is 235 of the video's.)
                let seen = f64::from(rgb[middle]) * 219.0 / 255.0 + 16.0;
                assert!(
                    (seen - grey(field) as f64).abs() < 15.0,
                    "{codec}: clip {clip}, field {field}: {seen} instead of {}",
                    grey(field)
                );
            }
        }
    }
}

/// M6.1086: a program stream (not all of whose pictures say their times) whose middle was lost: what is left of a group is
/// shown in an order its times do not have. Each picture after that was a frame later for each such one, up to a quarter of a
/// second beside its sound.
#[test]
fn pictures_after_those_out_of_order_keep_their_times() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("out-of-order").unwrap();
    let coded = "-c:v mpeg2video -b:v 5M -maxrate 8M -bufsize 1835k -bf 2 -g 15 -c:a ac3 -f dvd";
    let whole = dir.join("whole.mpg");
    let made = Command::new(&ffmpeg)
        .args(["-v", "fatal", "-y", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size=720x576:rate={RATE},format=yuv420p"))
        .args(["-f", "lavfi", "-i", "sine=sample_rate=48000"])
        .args(["-t", "16"])
        .args(coded.split(' '))
        .arg(&whole)
        .status();
    assert!(made.unwrap().success());
    let bytes = std::fs::read(&whole).unwrap();
    let pack = 2048;
    let from = bytes.len() / pack / 2 * pack;
    let mut was_wrong = disccraft_transcode::is_joined_apart(&whole);
    assert!(!was_wrong);
    for packs in [30, 100, 150, 200] {
        let lost = dir.join(format!("lost-{packs}.mpg"));
        std::fs::write(
            &lost,
            [&bytes[..from], &bytes[from + packs * pack..]].concat(),
        )
        .unwrap();
        let (seconds, fps) = length_and_rate(&lost);
        assert!((seconds - 16.0).abs() < 0.02, "{packs}: {seconds}");
        assert!((fps - 25.0).abs() < 1e-6, "{packs}: {fps}");
        // (What an earlier DiscCraft made of it is made again.)
        was_wrong |= disccraft_transcode::is_joined_apart(&lost);
        for frame in [0, 100, 180, 300, 350, 399] {
            assert!(
                picture(&lost, frame) == picture(&whole, frame),
                "{packs}: frame {frame}"
            );
        }
    }
    assert!(was_wrong);
}
