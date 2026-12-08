//! M6.678: a project file is the user's, and may have been edited by hand, cut short or written by another version
//! (AGENTS.md rule 1: numbers from the input are hostile). A project with something of every kind is saved; then
//! each number in its file in turn (a seeded choice of them) is set to a hostile value, and arrays are emptied or
//! doubled. Every variant opens or is refused without a panic or a hang, and what the panels ask of an opened one
//! (the check, the disc usage, the lists, the clips, the transcode status) answers or errors without one.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use disccraft_engine::Session;
use disccraft_test_support::TempDir;
use serde_json::{Value, json};

/// What a hostile file puts where a number was.
const NUMBERS: [&str; 10] = [
    "-1",
    "0",
    "999",
    "2147483647",
    "-9223372036854775808",
    "9223372036854775807",
    "18446744073709551615",
    "1e308",
    "0.5",
    "4294967296",
];

fn write_media(dir: &Path) -> Vec<PathBuf> {
    let samples = 48_000_u32;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + samples * 4).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&48_000_u32.to_le_bytes());
    wav.extend_from_slice(&(48_000_u32 * 4).to_le_bytes());
    wav.extend_from_slice(&4_u16.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(samples * 4).to_le_bytes());
    wav.resize(wav.len() + (samples * 4) as usize, 0);
    let sound = dir.join("sound.wav");
    std::fs::write(&sound, wav).unwrap();
    let picture = dir.join("picture.png");
    {
        let file = std::fs::File::create(&picture).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), 64, 48);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        let pixels: Vec<u8> = (0..64 * 48 * 3).map(|n| (n % 251) as u8).collect();
        writer.write_image_data(&pixels).unwrap();
    }
    let subtitles = dir.join("subtitles.srt");
    std::fs::write(
        &subtitles,
        "1\n00:00:00,500 --> 00:00:02,000\nHello\n\n2\n00:00:02,500 --> 00:00:04,000\nSecond\n",
    )
    .unwrap();
    let video = dir.join("video.mp4");
    std::fs::write(&video, b"not a video").unwrap();
    vec![video, sound, picture, subtitles]
}

fn id_of(value: &Value, key: &str) -> u64 {
    value
        .get(key)
        .and_then(Value::as_u64)
        .or_else(|| {
            value
                .as_object()
                .and_then(|object| object.values().find_map(Value::as_u64))
        })
        .unwrap_or_else(|| panic!("no {key} in {value}"))
}

/// Saves a project with something of every kind to `path`.
fn save_project(dir: &Path, path: &Path) {
    let files = write_media(dir);
    let mut session = Session::new();
    let mut run = |id: &str, params: Value| -> Value {
        session
            .execute(id, &params)
            .unwrap_or_else(|error| panic!("{id} {params}: {error}"))
    };
    let _ = run("file.saveAs", json!({ "path": path }));
    let assets: Vec<u64> = files
        .iter()
        .map(|file| id_of(&run("asset.import", json!({ "path": file })), "asset"))
        .collect();
    let (video, sound, picture, subtitles) = (assets[0], assets[1], assets[2], assets[3]);
    let timeline = id_of(
        &run("timeline.create", json!({ "asset": video, "name": "Main" })),
        "timeline",
    );
    let _ = run(
        "timeline.addAudioTrack",
        json!({ "timeline": timeline, "asset": sound, "language": "ja" }),
    );
    let _ = run(
        "timeline.addSubtitleTrack",
        json!({ "timeline": timeline, "asset": subtitles, "language": "ja" }),
    );
    let menu = id_of(&run("menu.create", json!({ "name": "Main Menu" })), "menu");
    let other = id_of(&run("menu.create", json!({ "name": "Chapters" })), "menu");
    let _ = run(
        "menu.addButton",
        json!({ "menu": menu, "label": "Play", "target": { "timeline": timeline, "chapter": 0 } }),
    );
    let _ = run(
        "menu.addButton",
        json!({ "menu": menu, "label": "Chapters", "target": { "menu": other } }),
    );
    let _ = run(
        "menu.addButton",
        json!({ "menu": other, "label": "Back", "target": { "menu": menu } }),
    );
    let slideshow = id_of(
        &run("slideshow.create", json!({ "name": "Photos" })),
        "slideshow",
    );
    let _ = run(
        "slideshow.addSlide",
        json!({ "slideshow": slideshow, "asset": picture }),
    );
    let _ = run(
        "playlist.create",
        json!({ "name": "All", "items": [timeline] }),
    );
    let _ = run(
        "chapterplaylist.create",
        json!({ "timeline": timeline, "name": "Highlights" }),
    );
    let _ = run("nav.setFirstPlay", json!({ "target": { "menu": menu } }));
    let _ = run("file.save", json!({}));
}

/// Every place in `value` that holds a number or an array, as JSON pointers.
fn places(value: &Value, at: &str, out: &mut Vec<String>) {
    match value {
        Value::Number(_) => out.push(at.to_owned()),
        Value::Array(items) => {
            out.push(at.to_owned());
            for (index, item) in items.iter().enumerate() {
                places(item, &format!("{at}/{index}"), out);
            }
        }
        Value::Object(map) => {
            for (key, item) in map {
                places(
                    item,
                    &format!("{at}/{}", key.replace('~', "~0").replace('/', "~1")),
                    out,
                );
            }
        }
        _ => {}
    }
}

/// Opens `path` in a new session and asks what the panels ask; `what` names the variant in a failure. Whether it
/// opened.
fn open_and_ask(path: &Path, what: &str) -> bool {
    let start = Instant::now();
    let mut session = Session::new();
    let opened = session
        .execute("file.open", &json!({ "path": path }))
        .is_ok();
    if opened {
        for (id, params) in [
            ("project.check", json!({})),
            ("disc.usage", json!({})),
            ("asset.list", json!({})),
            ("timeline.list", json!({})),
            ("menu.list", json!({})),
            ("asset.transcodeStatus", json!({})),
        ] {
            let _ = session.execute(id, &params);
        }
        if let Ok(list) = session.execute("timeline.list", &json!({})) {
            let timelines: Vec<u64> = list
                .get("timelines")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.get("id").and_then(Value::as_u64))
                        .collect()
                })
                .unwrap_or_default();
            for timeline in timelines.into_iter().take(4) {
                let _ = session.execute("timeline.clips", &json!({ "timeline": timeline }));
            }
        }
    }
    let took = start.elapsed();
    assert!(took < Duration::from_secs(20), "{what} took {took:?}");
    opened
}

#[test]
fn hostile_project_files_open_without_a_panic() {
    let dir = TempDir::new("hostile-project").unwrap();
    let saved = dir.path().join("saved.dcproj");
    save_project(dir.path(), &saved);
    let text = std::fs::read_to_string(&saved).unwrap();
    let original: Value = serde_json::from_str(&text).unwrap();
    let mut pointers = Vec::new();
    places(&original, "", &mut pointers);
    assert!(pointers.len() > 50, "{} places", pointers.len());
    eprintln!("{} places", pointers.len());
    let variant = dir.path().join("variant.dcproj");
    // The file as it is opens.
    assert!(open_and_ask(&saved, "the saved file"));
    // Every place: each hostile number where a number is; an array emptied and with its first item twice.
    let (mut tried, mut opened) = (0usize, 0usize);
    for pointer in &pointers {
        let Some(slot) = original.pointer(pointer) else {
            continue;
        };
        let changes: Vec<(String, Value)> = match slot {
            Value::Array(items) => {
                let mut doubled = items.clone();
                if let Some(first) = items.first() {
                    doubled.push(first.clone());
                }
                vec![
                    (format!("{pointer} emptied"), Value::Array(Vec::new())),
                    (
                        format!("{pointer} with its first item twice"),
                        Value::Array(doubled),
                    ),
                ]
            }
            _ => NUMBERS
                .iter()
                .map(|number| {
                    (
                        format!("{pointer} = {number}"),
                        serde_json::from_str(number).unwrap_or(Value::Null),
                    )
                })
                .collect(),
        };
        for (what, change) in changes {
            let mut value = original.clone();
            if let Some(slot) = value.pointer_mut(pointer) {
                *slot = change;
            }
            std::fs::write(&variant, serde_json::to_string(&value).unwrap()).unwrap();
            tried += 1;
            opened += usize::from(open_and_ask(&variant, &what));
        }
    }
    // Most hostile values are of the field's type, so most variants open and are asked about.
    eprintln!("{opened} of {tried} variants opened");
    assert!(opened * 4 > tried, "{opened} of {tried} opened");
    // Cut short anywhere, and bytes that are not UTF-8.
    for end in (0..text.len()).step_by((text.len() / 60).max(1)) {
        std::fs::write(&variant, &text.as_bytes()[..end]).unwrap();
        let _ = open_and_ask(&variant, &format!("the first {end} bytes"));
    }
    let mut bytes = text.into_bytes();
    if let Some(byte) = bytes.get_mut(40) {
        *byte = 0xFF;
    }
    std::fs::write(&variant, &bytes).unwrap();
    let _ = open_and_ask(&variant, "a byte that is not UTF-8");
}
