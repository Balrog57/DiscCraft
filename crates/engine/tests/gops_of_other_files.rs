//! M6.800: an MP4, a Matroska file or an AVI is no MPEG-2 elementary stream, whatever its bytes hold, and whatever was
//! remembered of it: its chapters stay where they are put. (A program of its own: the remembered facts are kept for the
//! whole process.)

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use disccraft_engine::{Session, enable_media_cache};
use disccraft_test_support::TempDir;
use serde_json::{Value, json};

/// The start codes of an MPEG-2 video elementary stream of ten GOPs of 13 pictures.
fn ten_gops() -> Vec<u8> {
    let mut bytes = vec![
        0, 0, 1, 0xB3, 0x2D, 0x01, 0xE0, 0x24, 0x13, 0x88, 0x23, 0x80,
    ];
    // The sequence extension (its 4:3 is the picture's shape, not the pixels' as MPEG-1 would have it).
    bytes.extend([0, 0, 1, 0xB5, 0x14, 0x82, 0x00, 0x01, 0x00, 0x00]);
    for _ in 0..10 {
        bytes.extend([0, 0, 1, 0xB8, 0, 8, 0, 0x40]);
        for number in 0..13_u8 {
            bytes.extend([
                0,
                0,
                1,
                0,
                number >> 2,
                (number & 3) << 6 | 0x0F,
                0xFF,
                0xF8,
            ]);
            bytes.extend([0, 0, 1, 1, 0x13, 0xF8]);
        }
    }
    bytes
}

/// The timecode of a chapter asked for at one second of a timeline of the video `path`.
fn chapter_at_a_second(path: &Path) -> Option<String> {
    let mut session = Session::new();
    let asset = session.project.add_asset(path).unwrap();
    let timeline = session.project.add_timeline(asset, None).unwrap();
    // The interface has the file's GOPs read ahead.
    session.execute("asset.pending", &json!({})).unwrap();
    let chapter = session
        .execute(
            "timeline.addChapter",
            &json!({ "timeline": timeline.0, "timecode": "00;00;01;00" }),
        )
        .unwrap();
    chapter
        .get("timecode")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

#[test]
fn chapters_on_other_files_stay_where_they_are_put() {
    let dir = TempDir::new("gops-of-other-files").unwrap();
    enable_media_cache(&dir.join("cache"));
    // The stream itself, and after zero bytes (13818-2 5.2.3): the chapter goes to its GOP on frame 26.
    let stream = dir.join("stream.m2v");
    for zeros in [0, 1, 5000] {
        std::fs::write(&stream, [vec![0; zeros], ten_gops()].concat()).unwrap();
        let chapter = chapter_at_a_second(&stream);
        assert_eq!(chapter.as_deref(), Some("00;00;00;26"), "{zeros}");
    }
    // The first bytes of an MP4, a Matroska file and an AVI before the same ones.
    let heads: [(&str, &[u8]); 3] = [
        ("mp4", b"\0\0\0\x14ftypisom\0\0\x02\0isom\0\0\x20\0mdat"),
        ("mkv", b"\x1A\x45\xDF\xA3\x9F\x42\x86\x81\x01"),
        ("avi", b"RIFF\0\x20\0\0AVI LIST"),
    ];
    for (extension, head) in heads {
        let file = dir.join(format!("movie.{extension}"));
        std::fs::write(&file, [head, &ten_gops()].concat()).unwrap();
        let chapter = chapter_at_a_second(&file);
        assert_eq!(chapter.as_deref(), Some("00;00;01;00"), "{extension}");
        // What an earlier version remembered of such a file: a picture count, then its GOPs' starts.
        let file = dir.join(format!("remembered.{extension}"));
        std::fs::write(&file, [head, &ten_gops()].concat()).unwrap();
        let remembered: Vec<u8> = [130_i64, 0, 13, 26, 39]
            .iter()
            .flat_map(|number| number.to_le_bytes())
            .collect();
        disccraft_transcode::store_blob("gops1", &file, &remembered);
        let chapter = chapter_at_a_second(&file);
        assert_eq!(chapter.as_deref(), Some("00;00;01;00"), "{extension}");
    }
}
