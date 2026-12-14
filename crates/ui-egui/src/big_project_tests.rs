//! M6.888: how long the window takes with a project as large as a disc allows (measured by hand:
//! `cargo test -p disccraft-ui-egui --release --lib big_project -- --ignored --nocapture`).

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use crate::app::Selection;
use crate::ui_test::Window;
use crate::workspace::Panel;
use disccraft_project::{MenuId, TimelineId};
use serde_json::{Value, json};
use std::time::Instant;

fn id(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap()
}

/// The time of some passes with nothing happening, the slowest one and the mean (ms).
fn passes(window: &mut Window, what: &str) {
    for _ in 0..4 {
        let _ = window.pass(Vec::new());
    }
    let mut slowest = 0.0_f64;
    let start = Instant::now();
    let count = std::env::var("DISCCRAFT_BIG_PASSES").map_or(20, |count| count.parse().unwrap());
    for _ in 0..count {
        let one = Instant::now();
        let _ = window.pass(Vec::new());
        slowest = slowest.max(one.elapsed().as_secs_f64());
    }
    println!(
        "{what}: {:.1} ms a pass, slowest {:.1}",
        start.elapsed().as_secs_f64() * 1000.0 / f64::from(count),
        slowest * 1000.0
    );
}

#[test]
#[ignore = "a measurement"]
fn big_project() {
    let dir = disccraft_test_support::TempDir::new("big-project").unwrap();
    let mut window = Window::new();
    passes(&mut window, "an empty project");
    let started = Instant::now();
    let video = std::env::var("DISCCRAFT_BIG_VIDEO").unwrap();
    let mut cues = String::new();
    for k in 0..1440 {
        let at = |s: u32| format!("{:02}:{:02}:{:02},000", s / 3600, s / 60 % 60, s % 60);
        cues += &format!(
            "{}\n{} --> {}\nSubtitle {k}\n\n",
            k + 1,
            at(k * 5 + 1),
            at(k * 5 + 4)
        );
    }
    let srt = dir.join("s.srt");
    std::fs::write(&srt, cues).unwrap();
    let still = dir.join("still.png");
    std::fs::write(&still, b"\x89PNG\r\n\x1a\n").unwrap();
    let asset = |window: &mut Window, path: &std::path::Path| {
        id(
            &window.run("asset.import", json!({ "path": path })),
            "asset",
        )
    };
    let video = asset(&mut window, std::path::Path::new(&video));
    let srt = asset(&mut window, &srt);
    let still = asset(&mut window, &still);
    let mut timelines = Vec::new();
    for _ in 0..60 {
        let made = window.run("timeline.create", json!({ "asset": video }));
        timelines.push(id(&made, "timeline"));
    }
    for _ in 0..4 {
        let _ = window.run(
            "timeline.addSubtitleTrack",
            json!({ "timeline": timelines[0], "asset": srt }),
        );
    }
    println!("timelines: {:.1} s", started.elapsed().as_secs_f64());
    let started = Instant::now();
    for k in 1..99 {
        let time = k * 70 * 254_016_000_000_i64;
        let _ = window.run(
            "timeline.addChapter",
            json!({ "timeline": timelines[0], "time": time }),
        );
    }
    println!("98 chapters: {:.2} s", started.elapsed().as_secs_f64());
    let started = Instant::now();
    let mut menus = Vec::new();
    for m in 0..60 {
        let menu = id(
            &window.run("menu.create", json!({ "name": format!("M{m}") })),
            "menu",
        );
        for b in 0..18 {
            let _ = window.run(
                "menu.addButton",
                json!({ "menu": menu, "label": format!("B{b}"),
                    "target": { "timeline": timelines[0], "chapter": b },
                    "rect": { "x": 40 + b % 3 * 200, "y": 30 + b / 3 * 70, "w": 180, "h": 50 } }),
            );
        }
        menus.push(menu);
    }
    println!("60 menus: {:.2} s", started.elapsed().as_secs_f64());
    let started = Instant::now();
    let show = id(&window.run("slideshow.create", json!({})), "slideshow");
    for _ in 0..99 {
        let _ = window.run(
            "slideshow.addSlide",
            json!({ "slideshow": show, "asset": still }),
        );
    }
    println!("99 slides: {:.2} s", started.elapsed().as_secs_f64());

    if let Ok(file) = std::env::var("DISCCRAFT_BIG_SAVE") {
        let _ = window.run("file.saveAs", json!({ "path": file }));
    }
    passes(&mut window, "nothing selected");
    window
        .app
        .select(Selection::Timeline(TimelineId(timelines[0])));
    passes(&mut window, "timeline selected");
    window.app.select(Selection::Menu(MenuId(menus[0])));
    passes(&mut window, "menu selected");
    window.app.select(Selection::Slideshow(show));
    passes(&mut window, "slideshow selected");
    for panel in [
        Panel::Disc,
        Panel::Build,
        Panel::Flowchart,
        Panel::Menus,
        Panel::Timelines,
    ] {
        window.app.show_panel(panel);
        passes(&mut window, &format!("{panel:?}"));
    }
    // A change as a drag makes it: one a pass (the estimate and the check are worked out beside the window).
    window.app.wait_refresh = false;
    let started = Instant::now();
    for k in 0..20 {
        let _ = window.run(
            "timeline.addChapter",
            json!({ "timeline": timelines[1], "time": (k + 1) * 10 * 254_016_000_000_i64 }),
        );
        let _ = window.pass(Vec::new());
    }
    println!(
        "an edit and a pass: {:.1} ms",
        started.elapsed().as_secs_f64() * 50.0
    );
    let started = Instant::now();
    for _ in 0..20 {
        window.app.undo();
        let _ = window.pass(Vec::new());
    }
    println!(
        "an undo and a pass: {:.1} ms",
        started.elapsed().as_secs_f64() * 50.0
    );
}
