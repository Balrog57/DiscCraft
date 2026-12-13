//! M6.812: an MPEG-2 file that goes on the disc as it is is as long on the timeline as its pictures are shown, not as many
//! frames as it has pictures: film with soft pulldown (a film DVD's VOB) has four pictures in five frames, and video of
//! 59.94 pictures a second two in one. A file whose video is converted has no GOPs of the disc's at all.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use disccraft_engine::Session;
use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, Format, FrameRate};
use disccraft_mpeg2venc::{Frame420, Standard};
use disccraft_test_support::TempDir;
use serde_json::{Value, json};

/// The ticks of a frame of 29.97 a second.
const FRAME: i64 = 254_016_000_000 * 1001 / 30_000;

/// An elementary stream of `pictures` flat pictures, a GOP every `gop_size`.
fn stream(
    (standard, format, pulldown): (Standard, Format, bool),
    pictures: usize,
    gop_size: u16,
) -> Vec<u8> {
    let mut encoder = Encoder::new(EncoderConfig {
        standard,
        gop_size,
        bitrate: 6_000_000,
        max_bitrate: 8_000_000,
        wide: format != Format::Sd,
        format,
        pulldown,
    })
    .unwrap();
    let (width, height): (u16, u16) = match (format, standard) {
        (Format::Hd720, _) => (1280, 720),
        (_, Standard::Pal) => (720, 576),
        _ => (720, 480),
    };
    if format == Format::Hd720 {
        encoder.set_progressive(FrameRate::Fps59_94).unwrap();
    }
    let luma = usize::from(width) * usize::from(height);
    let frame = Frame420 {
        width,
        height,
        y: vec![100; luma],
        cb: vec![128; luma / 4],
        cr: vec![128; luma / 4],
    };
    let mut stream = Vec::new();
    for _ in 0..pictures {
        stream.extend(encoder.encode_frame(&frame).unwrap());
    }
    stream.extend(encoder.finish());
    stream
}

/// A timeline of the file on a new disc, and what runs its commands.
fn timeline_of(session: &mut Session, setup: &[(&str, Value)], path: &std::path::Path) -> Value {
    for (command, params) in setup {
        let _ = session.execute(command, params).unwrap();
    }
    let path = json!({"path": path.to_string_lossy()});
    let asset = session.execute("asset.import", &path).unwrap()["asset"].clone();
    session
        .execute("timeline.create", &json!({ "asset": asset }))
        .unwrap()["timeline"]
        .clone()
}

/// The frame of the timeline a chapter asked for at `frame` goes to, and how many frames the timeline has.
fn chapter_and_length(session: &mut Session, timeline: &Value, frame: i64) -> (i64, i64) {
    let mut run = |command: &str, params: Value| session.execute(command, &params).unwrap();
    let clips = run("timeline.clips", json!({ "timeline": timeline }));
    let chapter = run(
        "timeline.addChapter",
        json!({"timeline": timeline, "time": frame * FRAME}),
    );
    let of = |ticks: &Value| (ticks.as_i64().unwrap() + FRAME / 2) / FRAME;
    (of(&chapter["time"]), of(&clips["duration"]))
}

#[test]
fn film_is_as_long_as_it_is_shown() {
    let dir = TempDir::new("film-streams").unwrap();
    let path = dir.join("film.m2v");
    // 48 pictures in 60 frames, a GOP every 15.
    std::fs::write(&path, stream((Standard::Ntsc, Format::Sd, true), 48, 12)).unwrap();
    let mut session = Session::new();
    let new = [("file.new", json!({"kind": "dvd", "standard": "ntsc"}))];
    let timeline = timeline_of(&mut session, &new, &path);
    assert_eq!(chapter_and_length(&mut session, &timeline, 40), (30, 60));
    let mut trim = |edge: &str, frame: i64| {
        session
            .execute(
                "timeline.trimVideo",
                &json!({"timeline": timeline, "clip": 0, "edge": edge, "time": frame * FRAME}),
            )
            .unwrap()
    };
    assert_eq!(trim("out", 44), json!({"start": 0, "end": 45}));
    assert_eq!(trim("in", 16), json!({"start": 15, "end": 45}));
}

#[test]
fn video_of_another_rate_is_as_long_as_it_is_shown() {
    let dir = TempDir::new("other-rate-streams").unwrap();
    let new = ("file.new", json!({"kind": "bluRay", "standard": "ntsc"}));
    // 59.94 pictures a second, as they are on a Blu-ray of 720p59.94: 90 pictures are 45 frames, a GOP every 15.
    let path = dir.join("fast.m2v");
    let fast = stream((Standard::Ntsc, Format::Hd720, false), 90, 30);
    std::fs::write(&path, fast).unwrap();
    let mut session = Session::new();
    let setup = [
        new.clone(),
        ("disc.setBlurayVideo", json!({"video": "720p59.94"})),
    ];
    let timeline = timeline_of(&mut session, &setup, &path);
    assert_eq!(chapter_and_length(&mut session, &timeline, 40), (30, 45));

    // 25 pictures a second, converted: two seconds are 60 frames, and a chapter stays where it is put.
    let path = dir.join("pal.m2v");
    let pal = stream((Standard::Pal, Format::Sd, false), 50, 12);
    std::fs::write(&path, pal).unwrap();
    for setup in [
        &[
            new,
            ("disc.setBlurayVideo", json!({"video": "1080p23.976"})),
        ][..],
        &[("file.new", json!({"kind": "dvd", "standard": "ntsc"}))],
    ] {
        let mut session = Session::new();
        let timeline = timeline_of(&mut session, setup, &path);
        assert_eq!(chapter_and_length(&mut session, &timeline, 40), (40, 60));
    }
}
