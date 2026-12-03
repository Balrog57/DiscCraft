//! M6.604: every command of the engine, given what a careless or hostile caller could send (AGENTS.md rule 1: numbers
//! from the input are hostile), answers with a result or an error and never panics.
//!
//! A project with something of every kind is made first (timelines with sound, subtitles and chapters, menus with
//! buttons and links, a slideshow, a playlist, a chapter playlist). Then each command (`commands()`) runs with no
//! parameters, with the project's own ids for the keys its description names, and with each of those keys in turn
//! set to a hostile value (huge, negative, fractional, of the wrong type, missing items, odd paths). A panic is
//! noted with the command and its parameters; the run goes on with a new project. A command that takes more than a
//! minute stops the run with its name. Files go to a temporary folder only (the working folder too: a bare name is a
//! file there).
//!
//! Then random mixes of careful and hostile values for all of a command's keys, so that the runs reach past the
//! first checks (seeded: a run repeats). `DISCCRAFT_SWEEP=deep` runs many more of them; `DISCCRAFT_SWEEP_TRACE=1`
//! prints each command before it runs (to find one that aborts the process).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use disccraft_engine::{Session, commands};
use serde_json::{Map, Value, json};

/// The panics while a command runs (any thread: a command's own threads too).
static CAUGHT: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn install_panic_note() {
    std::panic::set_hook(Box::new(|info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|text| (*text).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(no message)".to_owned());
        let place = info
            .location()
            .map(|at| format!("{}:{}", at.file(), at.line()))
            .unwrap_or_default();
        if let Ok(mut caught) = CAUGHT.lock() {
            caught.push(format!("{message} (at {place})"));
        }
    }));
}

/// The sweep's files: a video that is not one, a second of sound, a picture, subtitles, and the project's place.
fn write_files(dir: &Path) -> Vec<PathBuf> {
    std::fs::create_dir_all(dir).unwrap();
    let samples = 48_000_u32 * 2;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + samples * 2).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&48_000_u32.to_le_bytes());
    wav.extend_from_slice(&(48_000_u32 * 4).to_le_bytes());
    wav.extend_from_slice(&4_u16.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(samples * 2).to_le_bytes());
    wav.resize(wav.len() + (samples * 2) as usize, 0);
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
        "1\n00:00:00,500 --> 00:00:02,000\nHello\n\n2\n00:00:02,500 --> 00:00:04,000\nSecond line\n",
    )
    .unwrap();
    let video = dir.join("video.mp4");
    std::fs::write(&video, b"not a video").unwrap();
    vec![video, sound, picture, subtitles]
}

/// The number under `key` in a command's answer (else the first number in it).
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

/// A session with the sweep's project, and the ids of its items by the parameter names that take them.
fn project(dir: &Path) -> (Session, BTreeMap<&'static str, Value>) {
    let files = write_files(dir);
    let mut session = Session::new();
    let mut run = |id: &str, params: Value| -> Value {
        session
            .execute(id, &params)
            .unwrap_or_else(|error| panic!("{id} {params}: {error}"))
    };
    let _ = run("file.saveAs", json!({ "path": dir.join("sweep.dcproj") }));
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
    let playlist = id_of(
        &run(
            "playlist.create",
            json!({ "name": "All", "items": [timeline] }),
        ),
        "playlist",
    );
    let chapter_playlist = id_of(
        &run(
            "chapterplaylist.create",
            json!({ "timeline": timeline, "name": "Highlights" }),
        ),
        "chapterPlaylist",
    );
    let _ = run("nav.setFirstPlay", json!({ "target": { "menu": menu } }));
    let mut ids = BTreeMap::new();
    for (key, id) in [
        ("menu", menu),
        ("pageOf", menu),
        ("timeline", timeline),
        ("asset", picture),
        ("video", video),
        ("sound", sound),
        ("slideshow", slideshow),
        ("playlist", playlist),
        ("chapterPlaylist", chapter_playlist),
    ] {
        let _ = ids.insert(key, json!(id));
    }
    for index in [
        "button", "chapter", "track", "index", "entry", "slide", "at", "item", "page", "layer",
        "clip", "cue", "guide", "stream", "from", "to",
    ] {
        let _ = ids.insert(index, json!(0));
    }
    let _ = ids.insert("path", json!(dir.join("picture.png")));
    let _ = ids.insert("target", json!({ "menu": menu }));
    (session, ids)
}

/// The keys a command's parameter description names (`"menu": id, "path"?: string`).
fn keys(params: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = params;
    while let Some(start) = rest.find('"') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('"') else {
            break;
        };
        let name = &after[..end];
        let tail = after[end + 1..].trim_start();
        let tail = tail.strip_prefix('?').unwrap_or(tail).trim_start();
        if tail.starts_with(':')
            && !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric())
            && !out.iter().any(|known| known == name)
        {
            out.push(name.to_owned());
        }
        rest = &after[end + 1..];
    }
    out
}

/// What a hostile caller sends for a parameter (`dir`: the sweep's folder, for paths).
fn hostile(dir: &Path) -> Vec<Value> {
    vec![
        Value::Null,
        json!(true),
        json!(-1),
        json!(1),
        json!(2),
        json!(7),
        json!(255),
        json!(65_535),
        json!(4_294_967_295_u64),
        json!(u64::MAX),
        json!(i64::MIN),
        json!(1.5),
        json!(-0.000_1),
        json!(1e308),
        json!(-1e308),
        json!(""),
        json!("x"),
        json!("-1"),
        json!("NaN"),
        json!("99:99:99;99"),
        json!("x".repeat(20_000)),
        json!("日本語\u{0}\u{202e}"),
        json!([]),
        json!([0]),
        json!([-1, u64::MAX]),
        json!(vec![0; 2_000]),
        json!({}),
        json!({ "menu": u64::MAX, "timeline": -1, "chapter": 1e308 }),
        json!(dir.join("missing").join("nothing.psd")),
        json!(dir),
        json!(dir.join("sweep.dcproj")),
    ]
}

/// Values a careful caller sends (for the random mixes that reach past the first checks).
fn plausible(ids: &BTreeMap<&'static str, Value>) -> Vec<Value> {
    let mut out: Vec<Value> = ids.values().cloned().collect();
    out.extend([
        json!(0),
        json!(1),
        json!(3),
        json!(10),
        json!(100),
        json!(0.5),
        json!("x"),
        json!("ja"),
        json!("en"),
        json!(true),
        json!(false),
        json!("00:00:01;00"),
        json!("#ff8000"),
        json!([0]),
        json!([0, 1]),
        json!({ "x": 0, "y": 0, "w": 100, "h": 50 }),
        json!({ "timeline": ids.get("timeline"), "chapter": 0 }),
        json!("stop"),
    ]);
    out
}

/// A small random number source (xorshift), seeded so a run can be repeated.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

/// Runs `id` with `params` on a thread of its own, at most a minute: the panics it made, or that it did not end.
fn run_one(session: &mut Session, id: &str, params: &Value) -> Result<(), String> {
    if std::env::var_os("DISCCRAFT_SWEEP_TRACE").is_some() {
        eprintln!("{id} {}", truncated(params));
    }
    if let Ok(mut caught) = CAUGHT.lock() {
        caught.clear();
    }
    let started = Instant::now();
    let finished = Arc::new(Mutex::new(false));
    let watching = Arc::clone(&finished);
    let name = format!("{id} {}", truncated(params));
    let watchdog = std::thread::spawn(move || {
        while started.elapsed() < Duration::from_secs(60) {
            if watching.lock().map(|done| *done).unwrap_or(true) {
                return;
            }
            std::thread::park_timeout(Duration::from_millis(200));
        }
        eprintln!("command sweep: {name} has run for a minute");
        std::process::exit(101);
    });
    let result = catch_unwind(AssertUnwindSafe(|| session.execute(id, params)));
    if let Ok(mut done) = finished.lock() {
        *done = true;
    }
    watchdog.thread().unpark();
    let _ = watchdog.join();
    let caught = CAUGHT
        .lock()
        .map(|caught| caught.clone())
        .unwrap_or_default();
    match result {
        Err(_) => Err(caught.join(" / ")),
        Ok(_) if !caught.is_empty() => Err(format!("caught: {}", caught.join(" / "))),
        Ok(_) => Ok(()),
    }
}

fn truncated(value: &Value) -> String {
    let text = value.to_string();
    if text.len() > 160 {
        format!("{}…", text.chars().take(160).collect::<String>())
    } else {
        text
    }
}

#[test]
fn every_command_takes_hostile_parameters_without_a_panic() {
    install_panic_note();
    let dir = std::env::temp_dir().join(format!("disccraft-command-sweep-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // A command given a bare name ("NaN", "-1") writes it in the working folder: the sweep's folder, not the repository.
    std::env::set_current_dir(&dir).unwrap();
    let started = Instant::now();
    let values = hostile(&dir);
    let deep = std::env::var("DISCCRAFT_SWEEP").is_ok_and(|value| value == "deep");
    let mut problems: BTreeMap<String, String> = BTreeMap::new();
    let mut runs = 0_usize;
    for spec in commands() {
        let (mut session, ids) = project(&dir);
        let names = keys(spec.params);
        // The project's own ids for the keys that take them.
        let mut base = Map::new();
        for name in &names {
            if let Some(value) = ids.get(name.as_str()) {
                let _ = base.insert(name.clone(), value.clone());
            }
        }
        let mut tries = vec![
            json!({}),
            Value::Object(base.clone()),
            Value::Null,
            json!([1, 2]),
        ];
        for name in &names {
            for value in &values {
                let mut params = base.clone();
                let _ = params.insert(name.clone(), value.clone());
                tries.push(Value::Object(params));
            }
        }
        // Random mixes of careful and hostile values for all the keys (`DISCCRAFT_SWEEP=deep`: many more).
        let careful = plausible(&ids);
        let mixes = if deep { 3_000 } else { 120 };
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15 ^ spec.id.len() as u64 ^ (runs as u64) << 20);
        for _ in 0..mixes {
            let mut params = Map::new();
            for name in &names {
                match dice.below(10) {
                    0 => continue,
                    1..=2 => {
                        let _ =
                            params.insert(name.clone(), values[dice.below(values.len())].clone());
                    }
                    _ => {
                        let _ =
                            params.insert(name.clone(), careful[dice.below(careful.len())].clone());
                    }
                }
            }
            tries.push(Value::Object(params));
        }
        for (n, params) in tries.into_iter().enumerate() {
            // What earlier runs removed comes back now and then.
            if n % 60 == 59 {
                session = project(&dir).0;
            }
            runs += 1;
            if let Err(panic) = run_one(&mut session, spec.id, &params) {
                let _ = problems
                    .entry(format!("{}: {panic}", spec.id))
                    .or_insert_with(|| truncated(&params));
                // The project may be half changed: go on with a new one.
                session = project(&dir).0;
            }
        }
    }
    std::env::set_current_dir(std::env::temp_dir()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let mut text = format!(
        "command sweep: {} commands, {runs} runs in {:.0} s\n",
        commands().len(),
        started.elapsed().as_secs_f64()
    );
    for (what, params) in &problems {
        text.push_str(&format!("- {what}\n    {params}\n"));
    }
    println!("{text}");
    assert!(problems.is_empty(), "{text}");
}

#[test]
fn the_keys_are_read_from_a_description() {
    assert_eq!(
        keys(r#"{"menu": id, "path"?: "menu.psd", "preset"?: string, "spec"?: MenuSpec}"#),
        ["menu", "path", "preset", "spec"]
    );
    assert_eq!(keys(r#"{"target": Link}"#), ["target"]);
    assert_eq!(keys("{}"), Vec::<String>::new());
}
