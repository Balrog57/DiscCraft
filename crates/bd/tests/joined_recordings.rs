//! M6.776 (GitHub #68): a transport stream of H.264 recordings joined end to end (`copy /b` of a camcorder's files)
//! goes on a disc as it is, one recording after the other, with its AC-3 beside its pictures, when each starts as a
//! stream does and their pictures are of one kind (M6.993: whatever else differs); it is converted otherwise, and so is one
//! with lost packets. Needs ffmpeg with libx264; skipped without.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_bd::build_bdmv;
use disccraft_project::{BdVideo, DiscKind, Link, Project};
use disccraft_test_support::{TempDir, ffmpeg};
use std::path::Path;
use std::process::Command;

/// `seconds` of 720p50 H.264 of `level` with a tone of `hz` as AC-3.
fn recording(ffmpeg: &Path, out: &Path, clip: (&str, f64, u32), level: &str) -> bool {
    reordered(ffmpeg, out, clip, level, "2")
}

/// [`recording`] with up to `between` B pictures one after the other.
fn reordered(
    ffmpeg: &Path,
    out: &Path,
    (picture, seconds, hz): (&str, f64, u32),
    level: &str,
    between: &str,
) -> bool {
    Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("{picture}=size=1280x720:rate=50,format=yuv420p"))
        .args(["-f", "lavfi", "-i"])
        .arg(format!("sine=frequency={hz}:sample_rate=48000"))
        .args(["-t", &seconds.to_string()])
        .args(["-c:v", "libx264", "-preset", "ultrafast", "-threads", "1"])
        .args(["-level", level, "-bf", between, "-b_strategy", "0"])
        .args(["-x264-params", "b-pyramid=normal:cabac=1"])
        .args(["-g", "50", "-b:v", "8M", "-maxrate", "15M", "-bufsize"])
        .args(["15M", "-c:a", "ac3", "-b:a", "192k", "-f", "mpegts"])
        .arg(out)
        .status()
        .is_ok_and(|status| status.success())
}

/// A 720p50 disc of `video` alone in `out`, and the names of what its build left in its cache.
fn disc(video: &Path, out: &Path) -> Vec<String> {
    let mut p = Project::default();
    p.settings.kind = DiscKind::BluRay;
    p.settings.bd_video = BdVideo::Hd720p50;
    let asset = p.add_asset(video).unwrap();
    let timeline = p.add_timeline(asset, Some("Main".to_string())).unwrap();
    p.settings.first_play = Link::Timeline {
        id: timeline,
        chapter: 0,
    };
    let _ = build_bdmv(&p, out).unwrap();
    std::fs::read_dir(out.join("disccraft-cache"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

/// The MD5 of each decoded picture of `file`'s video.
fn frame_md5s(ffmpeg: &Path, file: &Path) -> Vec<String> {
    let output = Command::new(ffmpeg)
        .args(["-v", "error", "-err_detect", "explode", "-i"])
        .arg(file)
        .args(["-map", "0:v:0", "-fps_mode", "passthrough"])
        .args(["-f", "framemd5", "-"])
        .output()
        .unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{file:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.rsplit(',').next().map(|hash| hash.trim().to_string()))
        .collect()
}

#[test]
fn h264_recordings_joined_end_to_end_go_on_the_disc_as_they_are() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("bd-joined").unwrap();
    let [one, two, other] = ["one.ts", "two.ts", "other.ts"].map(|name| dir.join(name));
    if !recording(&ffmpeg, &one, ("testsrc2", 2.0, 400), "4.1")
        || !recording(&ffmpeg, &two, ("testsrc", 3.0, 1000), "4.1")
        || !recording(&ffmpeg, &other, ("testsrc", 1.0, 1000), "4.0")
    {
        eprintln!("ffmpeg cannot make H.264; skipping");
        return;
    }
    let bytes = |path: &Path| std::fs::read(path).unwrap();
    let (joined, mixed) = (dir.join("joined.ts"), dir.join("mixed.ts"));
    std::fs::write(&joined, [bytes(&one), bytes(&two)].concat()).unwrap();
    std::fs::write(&mixed, [bytes(&one), bytes(&other)].concat()).unwrap();
    let format = disccraft_dvd::BdVideoFormat::of_video(BdVideo::Hd720p50).unwrap();
    assert!(disccraft_dvd::h264_fits_bd(&one, format));
    assert!(disccraft_dvd::h264_fits_bd(&other, format));
    assert!(disccraft_dvd::h264_fits_bd(&joined, format));
    assert!(
        disccraft_dvd::h264_fits_bd(&mixed, format),
        "one of another level"
    );

    let out = dir.join("disc");
    let cached = disc(&joined, &out);
    assert!(
        !cached.iter().any(|name| name.starts_with("hd-")),
        "{cached:?}"
    );
    // Every picture of the one, then of the other.
    let clip = out.join("BDMV/STREAM/00001.m2ts");
    let own = [frame_md5s(&ffmpeg, &one), frame_md5s(&ffmpeg, &two)].concat();
    assert_eq!(own.len(), 250);
    assert_eq!(frame_md5s(&ffmpeg, &clip), own);
    // And the sound: 400 Hz goes through zero 80 times in a tenth of a second, 1000 Hz 200 times.
    let sound = disccraft_transcode::AudioReader::open(&clip).unwrap();
    for (at, wanted) in [(0.1, 80), (1.85, 80), (2.05, 200), (4.8, 200)] {
        let samples = sound
            .read_stereo((at * 48_000.0) as u64, 4800, 48_000)
            .unwrap();
        let left: Vec<f32> = samples.iter().step_by(2).copied().collect();
        let heard = left
            .array_windows::<2>()
            .filter(|[one, next]| (*one < 0.0) != (*next < 0.0))
            .count();
        assert!(heard.abs_diff(wanted) <= 4, "{heard} at {at} s");
    }
}

/// M6.1057: so do recordings whose pictures wait for more or fewer others to be shown (another camera's, a tuner's after a
/// camera's): the last pictures of one are decoded a little earlier, before the first of the next. They were converted.
#[test]
fn recordings_that_reorder_their_pictures_otherwise_go_on_the_disc_as_they_are() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("bd-joined-reordered").unwrap();
    let parts = [("testsrc", "0"), ("testsrc2", "3"), ("testsrc", "1")];
    let mut joined = Vec::new();
    let mut own = Vec::new();
    for (picture, between) in parts {
        let part = dir.join(format!("{between}.ts"));
        if !reordered(&ffmpeg, &part, (picture, 2.0, 400), "4.1", between) {
            eprintln!("ffmpeg cannot make H.264; skipping");
            return;
        }
        joined.extend(std::fs::read(&part).unwrap());
        own.extend(frame_md5s(&ffmpeg, &part));
    }
    let video = dir.join("joined.ts");
    std::fs::write(&video, joined).unwrap();
    let format = disccraft_dvd::BdVideoFormat::of_video(BdVideo::Hd720p50).unwrap();
    assert_eq!(disccraft_dvd::bd_mismatch(&video, format), None);
    let out = dir.join("disc");
    let cached = disc(&video, &out);
    assert!(
        !cached.iter().any(|name| name.starts_with("hd-")),
        "{cached:?}"
    );
    let clip = out.join("BDMV/STREAM/00001.m2ts");
    assert_eq!(own.len(), 300);
    assert_eq!(frame_md5s(&ffmpeg, &clip), own);
    // Each picture a frame after the one before it, and decoded no sooner.
    let (source, file) = disccraft_transcode::ts_index::open(&clip).unwrap();
    let frames = disccraft_transcode::coded_frames(&source, &file, 0);
    assert_eq!(frames.len(), own.len());
    let mut shown: Vec<i64> = frames.iter().map(|frame| frame.pts.unwrap()).collect();
    shown.sort_unstable();
    let decoded: Vec<i64> = frames
        .iter()
        .map(|frame| frame.dts.or(frame.pts).unwrap())
        .collect();
    let steps = |times: &[i64]| -> Vec<i64> {
        let steps = times.array_windows().map(|[one, next]| next - one);
        steps.collect()
    };
    assert!(steps(&shown).iter().all(|step| *step == 1800));
    // (More where the next one's pictures wait for fewer others.)
    let decoded = steps(&decoded);
    assert!(decoded.iter().all(|step| *step >= 1800), "{decoded:?}");
}

/// M6.777: H.264 with packets lost in the middle is converted, and says why. Before, the build stopped at the damaged
/// picture.
#[test]
fn h264_with_lost_packets_is_converted() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("bd-lost").unwrap();
    let whole = dir.join("whole.ts");
    if !recording(&ffmpeg, &whole, ("testsrc2", 3.0, 400), "4.1") {
        eprintln!("ffmpeg cannot make H.264; skipping");
        return;
    }
    let format = disccraft_dvd::BdVideoFormat::of_video(BdVideo::Hd720p50).unwrap();
    assert!(disccraft_dvd::h264_fits_bd(&whole, format));
    let bytes = std::fs::read(&whole).unwrap();
    let packets = bytes.len() / 188;
    let (from, to) = (packets * 2 / 5 * 188, packets / 2 * 188);
    let lost = dir.join("lost.ts");
    std::fs::write(&lost, [&bytes[..from], &bytes[to..]].concat()).unwrap();
    assert!(!disccraft_dvd::h264_fits_bd(&lost, format));
    assert_eq!(
        disccraft_dvd::bd_mismatch(&lost, format),
        Some(disccraft_dvd::BdMismatch::Gaps)
    );
    let out = dir.join("disc");
    let cached = disc(&lost, &out);
    assert!(
        cached.iter().any(|name| name.starts_with("hd-")),
        "{cached:?}"
    );
    let pictures = frame_md5s(&ffmpeg, &out.join("BDMV/STREAM/00001.m2ts")).len();
    assert!(pictures.abs_diff(150) <= 1, "{pictures}");
}
