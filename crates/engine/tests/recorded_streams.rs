//! M6.780: the timeline of a recording in a transport stream whose MPEG-2 goes on a DVD as it is: its chapters go to
//! its GOPs, and its ends are trimmed to them, as an elementary or a program stream's are; also when the recording
//! starts in the middle of a GOP. M6.789: HD MPEG-2 that goes on a Blu-ray as it is is cut where it can be without
//! encoding it. ffmpeg makes the recordings; skipped without it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use disccraft_engine::Session;
use disccraft_test_support::{TempDir, ffmpeg};
use serde_json::{Value, json};
use std::process::Command;

/// A frame of 25 a second, in ticks.
const FRAME: i64 = 254_016_000_000 / 25;

#[test]
fn a_recordings_chapters_and_trims_are_on_its_gops() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("recorded-streams").unwrap();
    let whole = dir.join("whole.ts");
    let args = "-v error -y -f lavfi -i testsrc2=size=720x576:rate=25 -t 6 -c:v mpeg2video -b:v 4M -maxrate 8M \
                -bufsize 1835k -aspect 4:3 -g 12 -bf 2 -sc_threshold 1000000000 -f mpegts";
    let made = Command::new(&ffmpeg)
        .args(args.split_whitespace())
        .arg(&whole)
        .status()
        .unwrap();
    assert!(made.success());
    // Its first GOP is a closed one of 10 pictures, the others are 12 long: 10, 22, 34, ...
    let packets = std::fs::read(&whole).unwrap();
    let split = dir.join("split.ts");
    std::fs::write(&split, &packets[packets.len() / 188 / 9 * 188..]).unwrap();

    for video in [&whole, &split] {
        let (starts, pictures) =
            disccraft_dvd::container_gop_starts(video, disccraft_project::VideoStandard::Pal)
                .unwrap();
        if video == &whole {
            assert_eq!(starts[..4], [0, 10, 22, 34]);
            assert_eq!(pictures, 150);
        }
        let mut session = Session::new();
        let mut run = |command: &str, params: Value| session.execute(command, &params).unwrap();
        let _ = run("file.new", json!({"kind": "dvd", "standard": "pal"}));
        let asset = run("asset.import", json!({"path": video.to_string_lossy()}))["asset"].clone();
        let timeline = run("timeline.create", json!({ "asset": asset }))["timeline"].clone();
        // A chapter goes to the GOP it is in.
        let (gop, next, last) = (starts[2], starts[3], starts[starts.len() - 2]);
        let chapter = run(
            "timeline.addChapter",
            json!({"timeline": timeline, "time": (gop + 5) * FRAME}),
        );
        assert_eq!(chapter["time"], json!(gop * FRAME), "{}", video.display());
        // An end goes to the GOP start nearest to it.
        let trimmed = run(
            "timeline.trimVideo",
            json!({"timeline": timeline, "clip": 0, "edge": "out", "time": (last + 2) * FRAME}),
        );
        assert_eq!(trimmed, json!({"start": 0, "end": last}));
        let trimmed = run(
            "timeline.trimVideo",
            json!({"timeline": timeline, "clip": 0, "edge": "in", "time": (next - 2) * FRAME}),
        );
        assert_eq!(trimmed, json!({"start": next, "end": last}));
    }
}

/// M6.789: an HD elementary stream of open GOPs (12 pictures, two of them shown before the I picture) on a Blu-ray. A clip
/// starts on an I picture and ends in front of the pictures a GOP shows before its own; its chapters are on its GOPs.
#[test]
fn an_hd_elementary_stream_is_cut_where_it_goes_on_a_bluray_as_it_is() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("recorded-hd-streams").unwrap();
    let video = dir.join("hd.m2v");
    let args = "-v error -y -f lavfi -i testsrc2=size=1920x1080:rate=25 -t 3 -c:v mpeg2video -profile:v 4 -level:v 4 \
                -b:v 18M -maxrate 25M -bufsize 9M -aspect 16:9 -g 12 -bf 2 -sc_threshold 1000000000 -flags +ildct+ilme \
                -pix_fmt yuv420p";
    let made = Command::new(&ffmpeg)
        .args(args.split_whitespace())
        .arg(&video)
        .status()
        .unwrap();
    assert!(made.success());

    let mut session = Session::new();
    let mut run = |command: &str, params: Value| session.execute(command, &params).unwrap();
    let _ = run("file.new", json!({"kind": "bluRay", "standard": "pal"}));
    let _ = run("disc.setBlurayVideo", json!({"video": "1080i50"}));
    let asset = run("asset.import", json!({"path": video.to_string_lossy()}))["asset"].clone();
    let timeline = run("timeline.create", json!({ "asset": asset }))["timeline"].clone();
    // The I pictures are the frames 0, 12, 24, ...; each GOP but the first shows its first picture two before its own.
    let mut trim = |edge: &str, frame: i64| {
        run(
            "timeline.trimVideo",
            json!({"timeline": timeline, "clip": 0, "edge": edge, "time": frame * FRAME}),
        )
    };
    assert_eq!(trim("out", 59), json!({"start": 0, "end": 58}));
    assert_eq!(trim("in", 11), json!({"start": 12, "end": 58}));
    // (The clip's 10th picture is the first one that the file's GOP after it shows.)
    let mut chapter = |frame: i64| {
        let params = json!({"timeline": timeline, "time": frame * FRAME});
        run("timeline.addChapter", params)["time"].clone()
    };
    assert_eq!(chapter(15), json!(10 * FRAME));
}
