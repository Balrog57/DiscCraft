//! M6.758 check: a DVD transcode starts a GOP (an I picture) on the first frame of a new scene, between its regular
//! GOP starts, and nowhere else: the same length of one scene keeps its regular GOPs. M6.759: an HD MPEG-2 one for a
//! Blu-ray too. ffmpeg makes the clips and ffprobe reads the picture types (skipped without them).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_test_support::{TempDir, ffmpeg, ffprobe};
use disccraft_transcode::hd::{HdCodec, HdOptions, transcode_h264};
use disccraft_transcode::{RateMode, TranscodeOptions, transcode};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The frames, in display order, that `video` has I pictures on.
fn intra_frames(ffprobe: &Path, video: &Path) -> Vec<usize> {
    let output = Command::new(ffprobe)
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries"])
        .args(["frame=pict_type", "-of", "csv=p=0"])
        .arg(video)
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .enumerate()
        .filter(|(_, kind)| kind.trim().trim_end_matches(',') == "I")
        .map(|(index, _)| index)
        .collect()
}

/// 80 frames of `graph` (`[0]` a test pattern, `[1]` another picture, both `size` at `rate`) as `<name>.mp4`.
fn clip(ffmpeg: &Path, dir: &Path, name: &str, (size, rate): (&str, &str), graph: &str) -> PathBuf {
    let clip = dir.join(format!("{name}.mp4"));
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size={size}:rate={rate}"))
        .args(["-f", "lavfi", "-i"])
        .arg(format!("mandelbrot=size={size}:rate={rate}"))
        .args(["-filter_complex", graph, "-map", "[v]"])
        .args(["-frames:v", "80", "-c:v", "libx264", "-pix_fmt", "yuv420p"])
        .arg(&clip)
        .status()
        .unwrap();
    assert!(made.success(), "{graph}");
    clip
}

/// One scene, then the same length of a test pattern cut to another picture at frame 40.
const ONE_SCENE: &str = "[0]null[v]";
const TWO_SCENES: &str = "[0]trim=end_frame=40,setpts=PTS-STARTPTS[a];[1]trim=end_frame=40,setpts=PTS-STARTPTS[b];\
                          [a][b]concat=n=2:v=1[v]";

/// The I pictures of the DVD video of `graph` (80 frames at 29.97).
fn transcoded(ffmpeg: &Path, ffprobe: &Path, dir: &Path, name: &str, graph: &str) -> Vec<usize> {
    let clip = clip(ffmpeg, dir, name, ("320x240", "30000/1001"), graph);
    let video = dir.join(format!("{name}.m2v"));
    let options = TranscodeOptions::default();
    let out = transcode(&clip, &video, &dir.join("audio.wav"), &options, &mut |_| {}).unwrap();
    assert_eq!(out.frames, 80);
    intra_frames(ffprobe, &video)
}

#[test]
fn a_new_scene_starts_a_gop() {
    let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg(), ffprobe()) else {
        eprintln!("ffmpeg or ffprobe not found; skipping");
        return;
    };
    let dir = TempDir::new("scene-cuts").unwrap();
    let one = transcoded(&ffmpeg, &ffprobe, &dir, "one", ONE_SCENE);
    let two = transcoded(&ffmpeg, &ffprobe, &dir, "two", TWO_SCENES);
    assert!(!one.contains(&40), "one scene: {one:?}");
    assert!(two.contains(&40), "the new scene's first frame: {two:?}");
    // The regular count starts again from it: the next regular start is a GOP's length after it.
    assert!(
        one.contains(&54) && !two.contains(&54),
        "{two:?} after {one:?}"
    );
    assert!(two.contains(&58), "{two:?}");
}

/// M6.759: a Blu-ray's HD MPEG-2 (720p at 59.94, a closed GOP every 58 frames) starts one on a new scene's first frame
/// too, the count starting again there, in the one pass that measures the clip first (its scan makes the same GOPs).
#[test]
fn a_new_scene_starts_an_hd_mpeg2_gop() {
    let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg(), ffprobe()) else {
        eprintln!("ffmpeg or ffprobe not found; skipping");
        return;
    };
    let dir = TempDir::new("hd-scene-cuts").unwrap();
    let options = HdOptions {
        width: 1280,
        height: 720,
        fps_num: 60_000,
        fps_den: 1001,
        target_kbps: 8_000,
        max_kbps: 20_000,
        codec: HdCodec::Mpeg2,
        quality: disccraft_transcode::BEST_QUALITY,
        rendering: disccraft_transcode::Rendering::default(),
        mode: RateMode::Vbr,
        interlaced: false,
        wide: false,
    };
    let intra = |name: &str, graph: &str| {
        let clip = clip(&ffmpeg, &dir, name, ("1280x720", "60000/1001"), graph);
        let video = dir.join(format!("{name}.m2v"));
        let index = dir.join(format!("{name}.idx"));
        assert_eq!(
            transcode_h264(&clip, &video, &index, &options, &mut |_| {}).unwrap(),
            80
        );
        intra_frames(&ffprobe, &video)
    };
    assert_eq!(intra("one", ONE_SCENE), vec![0, 58]);
    assert_eq!(intra("two", TWO_SCENES), vec![0, 40]);
}
