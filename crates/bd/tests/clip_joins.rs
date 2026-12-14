//! M6.1030: the clips of a Blu-ray's title are in the player's buffer in time where one is joined to the next. Each is encoded
//! by itself, from a full buffer on; the clip before it may have left it empty. Needs ffmpeg to make the clips; skipped
//! without.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use disccraft_bd::build_bdmv_with;
use disccraft_project::{
    BdCodec, BdVideo, BlurayTranscode, DiscKind, Link, Project, Tick, TranscodeMode,
};
use disccraft_test_support::{TempDir, ffmpeg};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The pictures of each clip, 23.976 a second.
const PICTURES: usize = 48;
/// The buffer of MPEG-2 video (bits), and how fast it fills.
const BUFFER: f64 = 9_781_248.0;
const RATE: f64 = 40e6;

/// A clip whose pictures are hard to encode (full of noise) when `hard` says so.
fn clip(ffmpeg: &Path, dir: &TempDir, (name, hard): (&str, &str)) -> PathBuf {
    let path = dir.join(name);
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!(
            "testsrc2=s=1920x1080:r=24000/1001,format=yuv420p,noise=alls=50:allf=t:enable='{hard}'"
        ))
        .args(["-frames:v", &PICTURES.to_string(), "-c:v", "libx264"])
        .args(["-preset", "ultrafast", "-crf", "10"])
        .arg(&path)
        .status();
    assert!(made.is_ok_and(|status| status.success()));
    path
}

/// A 1080p disc whose title plays `clips` one after the other, encoded as MPEG-2 at 32 Mbit/s, 40 at the most.
fn disc(clips: &[&Path]) -> Project {
    let mut p = Project::default();
    p.settings.kind = DiscKind::BluRay;
    p.settings.bd_video = BdVideo::Hd1080p23;
    p.settings.bd_codec = BdCodec::Mpeg2;
    let mut timeline = None;
    for (number, clip) in clips.iter().enumerate() {
        let asset = p.add_asset(clip).unwrap();
        p.assets.get_mut(&asset).unwrap().bluray_transcode = Some(BlurayTranscode {
            kbps: 32_000,
            max_kbps: 40_000,
            preset: String::new(),
            quality: 5,
            mode: TranscodeMode::Vbr,
        });
        match timeline {
            None => timeline = Some(p.add_timeline(asset, None).unwrap()),
            Some(timeline) => {
                // (The pictures of 2.002 seconds: 60 frames of the timeline's.)
                let start = Tick(number as i64 * 60 * 254_016_000_000 * 1001 / 30_000);
                p.append_timeline_video(timeline, asset, start).unwrap();
            }
        }
    }
    p.settings.first_play = Link::Timeline {
        id: timeline.unwrap(),
        chapter: 0,
    };
    p
}

/// The most bits of `units` that a player has to hold for one that is decoded.
fn held(units: &[Vec<u8>]) -> f64 {
    let comes = RATE * 1001.0 / 24_000.0;
    let (mut held, mut most) = (0_f64, 0_f64);
    for unit in units {
        held = (held - comes).max(0.0) + unit.len() as f64 * 8.0;
        most = most.max(held);
    }
    most
}

#[test]
fn a_clip_after_a_hard_one_is_in_time() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("bd-clip-joins").unwrap();
    let ends = clip(&ffmpeg, &dir, ("ends.mp4", "gte(n,36)"));
    let starts = clip(&ffmpeg, &dir, ("starts.mp4", "lte(n,30)"));
    let cache = dir.join("cache");
    let build = |name: &str, clips: &[&Path]| {
        let out = dir.join(name);
        let _ = build_bdmv_with(&disc(clips), &out, &cache, &mut |_, _| {}).unwrap();
        let stream = out.join("BDMV/STREAM/00001.m2ts");
        let units =
            disccraft_m2tsmux::pes_payloads(&std::fs::read(&stream).unwrap(), 0x1011).unwrap();
        assert_eq!(units.len(), clips.len() * PICTURES);
        (stream, units)
    };
    // Each by itself is in time, with next to nothing left of the buffer.
    let (_, first) = build("first", &[&ends]);
    let (_, second) = build("second", &[&starts]);
    for units in [&first, &second] {
        assert!((7e6..=BUFFER).contains(&held(units)), "{}", held(units));
    }
    let together = held(&[first.clone(), second.clone()].concat());
    assert!(together > 1.2 * BUFFER, "{together}");

    let (stream, joined) = build("joined", &[&ends, &starts]);
    assert!(held(&joined) <= BUFFER, "{}", held(&joined));
    // What is far from the join is as it was, and what is at it not much smaller.
    assert!(joined[..22] == first[..22] && joined[92..] == second[44..]);
    let size = |units: &[Vec<u8>]| units.iter().map(Vec::len).sum::<usize>() as f64;
    let kept = size(&joined) / (size(&first) + size(&second));
    assert!((0.8..1.0).contains(&kept), "{kept}");
    let decoded = Command::new(&ffmpeg)
        .args(["-v", "error", "-xerror", "-i"])
        .arg(&stream)
        .args(["-map", "0:v", "-fps_mode", "passthrough"])
        .args(["-f", "framecrc", "-"])
        .output()
        .unwrap();
    assert!(decoded.status.success() && decoded.stderr.is_empty());
    let pictures = String::from_utf8_lossy(&decoded.stdout)
        .lines()
        .filter(|line| !line.starts_with('#'))
        .count();
    assert_eq!(pictures, 2 * PICTURES);
}
