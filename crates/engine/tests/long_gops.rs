//! M6.1033: MPEG-2 with GOPs longer than a DVD allows is converted for one, and every command takes it so: its clips are
//! cut and its chapters put on any frame. Once those GOPs no longer play, it goes there as it is, cut at its GOPs.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use disccraft_engine::Session;
use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, Format};
use disccraft_mpeg2venc::{Frame420, Standard};
use disccraft_test_support::TempDir;
use serde_json::{Value, json};

/// The ticks of a frame of 29.97 a second.
const FRAME: i64 = 254_016_000_000 * 1001 / 30_000;

/// An NTSC elementary stream with GOPs of `gops` flat pictures. (The encoder starts one after as many as a DVD allows, so
/// its pictures are put together here.)
fn stream(gops: &[usize]) -> Vec<u8> {
    let frame = Frame420 {
        width: 720,
        height: 480,
        y: vec![100; 720 * 480],
        cb: vec![128; 360 * 240],
        cr: vec![128; 360 * 240],
    };
    let mut encoder = Encoder::new(EncoderConfig {
        standard: Standard::Ntsc,
        gop_size: 2,
        bitrate: 4_000_000,
        max_bitrate: 8_000_000,
        wide: false,
        format: Format::Sd,
        pulldown: false,
    })
    .unwrap();
    let pictures: Vec<Vec<u8>> = (0..4)
        .map(|_| encoder.encode_frame(&frame).unwrap())
        .collect();
    let mut stream = Vec::new();
    for place in gops.iter().flat_map(|length| 0..*length) {
        let mut picture = pictures[2 + place.min(1)].clone();
        // The picture header's temporal_reference: 10 bits behind its start code.
        let start = picture.windows(4).position(|code| code == [0, 0, 1, 0]);
        let header = start.unwrap() + 4;
        picture[header] = u8::try_from(place >> 2).unwrap();
        picture[header + 1] =
            (picture[header + 1] & 0x3F) | (u8::try_from(place & 3).unwrap() << 6);
        stream.extend(picture);
    }
    stream.extend([0, 0, 1, 0xB7]);
    stream
}

/// A DVD with a title of the file `gops` makes, and its asset and timeline.
fn title(dir: &TempDir, gops: &[usize]) -> (Session, Value, Value) {
    let path = dir.join(format!("{}.m2v", gops.len()));
    std::fs::write(&path, stream(gops)).unwrap();
    let mut session = Session::new();
    let asset = session
        .execute("asset.import", &json!({"path": path.to_string_lossy()}))
        .unwrap()["asset"]
        .clone();
    let timeline = session
        .execute("timeline.create", &json!({ "asset": asset }))
        .unwrap()["timeline"]
        .clone();
    (session, asset, timeline)
}

/// Trims the title's clip at `frame` of the timeline; the frames of the file it then plays from and up to.
fn trim(session: &mut Session, timeline: &Value, edge: &str, frame: i64) -> (i64, Option<i64>) {
    let cut = session
        .execute(
            "timeline.trimVideo",
            &json!({"timeline": timeline, "clip": 0, "edge": edge, "time": frame * FRAME}),
        )
        .unwrap();
    (cut["start"].as_i64().unwrap(), cut["end"].as_i64())
}

/// The state of the title's video for a DVD, and why it is converted.
fn status(session: &mut Session) -> (String, Value) {
    let found = session.execute("asset.transcodeStatus", &json!({}));
    let found = found.unwrap()["assets"][0].clone();
    assert_eq!(found["fitsDvd"], json!(found["dvdReason"].is_null()));
    (
        found["status"].as_str().unwrap().to_owned(),
        found["dvdReason"].clone(),
    )
}

/// The codes and messages of the project check.
fn problems(session: &mut Session) -> Vec<(String, String)> {
    let found = session.execute("project.check", &json!({})).unwrap();
    let found = found["problems"].as_array().unwrap().iter();
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    found
        .map(|problem| (text(&problem["code"]), text(&problem["message"])))
        .collect()
}

#[test]
fn a_video_with_a_long_gop_is_cut_on_any_frame_until_that_gop_is_left_out() {
    let dir = TempDir::new("engine-long-gops").unwrap();
    // The GOPs start on frames 0, 15, 30, 45, 60 and 75; the last is of 25 frames.
    let (mut session, _, timeline) = title(&dir, &[15, 15, 15, 15, 15, 25]);
    let (state, reason) = status(&mut session);
    assert_eq!(state, "untranscoded");
    assert_eq!(
        (&reason["code"], &reason["frames"], &reason["most"]),
        (&json!("longGop"), &json!(25), &json!(18))
    );
    assert_eq!(reason["timecode"], "00;00;02;15");
    let told = "has a GOP of 25 frames at frame 75, more than the 18 a DVD allows, and is converted for it";
    let mut found = problems(&mut session);
    found.retain(|(code, _)| code == "longGop");
    assert_eq!(found.len(), 1);
    assert!(found[0].1.ends_with(told), "{found:?}");
    // A chapter stays where it is put, and so does a trim that leaves the long GOP in (more than half of it).
    let chapter = session
        .execute(
            "timeline.addChapter",
            &json!({"timeline": timeline, "time": 50 * FRAME}),
        )
        .unwrap();
    assert_eq!(chapter["timecode"], "00;00;01;20");
    assert_eq!(trim(&mut session, &timeline, "out", 95), (0, Some(95)));
    assert_eq!(status(&mut session).1["code"], "longGop");
    // Without it the file goes on the disc as it is: the cut goes to the nearest GOP, and the next one too.
    assert_eq!(trim(&mut session, &timeline, "out", 72), (0, Some(75)));
    assert_eq!(status(&mut session), ("unneeded".to_owned(), Value::Null));
    assert_eq!(trim(&mut session, &timeline, "in", 17), (15, Some(75)));
    let chapter = session
        .execute(
            "timeline.addChapter",
            &json!({"timeline": timeline, "time": 20 * FRAME}),
        )
        .unwrap();
    assert_eq!(chapter["timecode"], "00;00;00;15");
    // Taken in again (the clip starts on frame 15 of the file), it is converted again.
    assert_eq!(trim(&mut session, &timeline, "out", 78), (15, Some(93)));
    assert_eq!(status(&mut session).0, "untranscoded");
    // Cut on a frame inside a GOP meanwhile, it stays so without the long one: the build would refuse the cut.
    assert_eq!(trim(&mut session, &timeline, "in", 5), (20, Some(93)));
    assert_eq!(trim(&mut session, &timeline, "out", 38), (20, Some(58)));
    let (state, reason) = status(&mut session);
    assert_eq!(
        (state.as_str(), &reason["code"]),
        ("untranscoded", &json!("cut"))
    );
    let found = problems(&mut session);
    let told = |code: &str| found.iter().any(|problem| problem.0 == code);
    assert!(!told("trimNotAtGop") && !told("longGop"), "{found:?}");
}

#[test]
fn a_video_within_the_limits_is_cut_at_its_gops_as_before() {
    let dir = TempDir::new("engine-short-gops").unwrap();
    let (mut session, _, timeline) = title(&dir, &[15, 18, 18, 18, 18]);
    assert_eq!(status(&mut session), ("unneeded".to_owned(), Value::Null));
    assert_eq!(trim(&mut session, &timeline, "out", 60), (0, Some(51)));
    assert_eq!(trim(&mut session, &timeline, "in", 13), (15, Some(51)));
}
