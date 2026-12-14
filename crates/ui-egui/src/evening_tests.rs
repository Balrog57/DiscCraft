//! What a user does with the window on an ordinary evening (M6.1061 and after): one project after another, files that
//! come and go.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::app::Selection;
use crate::i18n::Language;
use crate::ui_test::Window;
use crate::workspace::Panel;
use disccraft_project::{AssetId, TimelineId};
use serde_json::{Value, json};
use std::path::Path;

/// A second in the project's ticks.
const SECOND: i64 = 254_016_000_000;

/// An NTSC MPEG-2 stream of `seconds` seconds: the headers of its pictures, whose lengths are all that is asked for.
pub(crate) fn video(path: &Path, seconds: usize) {
    let mut stream = Vec::new();
    for picture in 0..seconds * 30 {
        if picture % 15 == 0 {
            // The sequence (720 x 480, 4:3, 29.97 frames a second) and its extension, and a closed group.
            stream.extend([
                0, 0, 1, 0xB3, 0x2D, 0x01, 0xE0, 0x24, 0x4E, 0x20, 0x23, 0x80,
            ]);
            stream.extend([0, 0, 1, 0xB5, 0x14, 0x82, 0x00, 0x01, 0x00, 0x00]);
            stream.extend([0, 0, 1, 0xB8, 0x00, 0x08, 0x00, 0x40]);
        }
        // An I picture, its coding extension and a slice of nothing.
        let order = u8::try_from(picture % 15).unwrap();
        stream.extend([0, 0, 1, 0x00, order >> 2, (order << 6) | 0x0F, 0xFF, 0xF8]);
        stream.extend([0, 0, 1, 0xB5, 0x8F, 0xFF, 0xF3, 0x41, 0x80]);
        stream.extend([0, 0, 1, 0x01, 0x22, 0x80, 0x80]);
    }
    std::fs::write(path, stream).unwrap();
}

fn number(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap()
}

/// A project of one timeline with the video at `path` and `chapters` chapter points a second apart, its timeline in the
/// viewer.
pub(crate) fn film(window: &mut Window, path: &Path, chapters: u32) -> (AssetId, TimelineId) {
    window.app.new_project();
    let asset = number(
        &window.run("asset.import", json!({ "path": path })),
        "asset",
    );
    let made = window.run("timeline.create", json!({ "asset": asset }));
    let timeline = number(&made, "timeline");
    for at in 1..=chapters {
        let time = i64::from(at) * SECOND;
        let _ = window.run(
            "timeline.addChapter",
            json!({ "timeline": timeline, "time": time }),
        );
    }
    let id = TimelineId(timeline);
    window.app.select(Selection::Timeline(id));
    window.app.show_panel(Panel::TimelineViewer);
    let _ = window.settle_media();
    (AssetId(asset), id)
}

/// The length the timeline viewer has for `timeline`, in whole seconds.
fn length(window: &Window, timeline: TimelineId) -> i64 {
    let measured = window.app.timeline_lengths.get(&timeline.0);
    measured.map_or(0, |length| length.seconds().round() as i64)
}

/// M6.1061: the second project of an evening opens at its own start: its timeline has the number the first one's had,
/// and opened with that one's length, playhead and chosen chapter (which Delete then took off this one).
#[test]
fn the_next_projects_timeline_starts_afresh() {
    let dir = disccraft_test_support::TempDir::new("next-project").unwrap();
    let (short, long) = (dir.join("short.m2v"), dir.join("long.m2v"));
    video(&short, 10);
    video(&long, 40);
    let mut window = Window::new();
    window.app.language = Language::En;
    let (_, first) = film(&mut window, &long, 4);
    assert_eq!(length(&window, first), 40);
    crate::timeline_view::set_playhead_seconds(&window.ctx, first, 33.0);
    crate::timeline_view::set_selected_chapter(&window.ctx, first, Some(3));
    let _ = window.settle();

    let (asset, second) = film(&mut window, &short, 4);
    assert_eq!(first, second, "the same number in both projects");
    assert_eq!(length(&window, second), 10);
    let playhead = crate::timeline_view::playhead_seconds(&window.ctx, second);
    assert!(playhead < 0.01, "{playhead}");
    let chosen = crate::timeline_view::selected_chapter(&window.ctx, second);
    assert_eq!(chosen, None);

    // Another file in the asset's place: its length.
    window.app.relink_asset_to(asset, &long);
    let _ = window.settle_media();
    assert_eq!(length(&window, second), 40, "{}", window.app.status);
    window.run("edit.undo", json!({}));
    let _ = window.settle_media();
    assert_eq!(length(&window, second), 10, "undone");
}

/// M6.1061: a button copied in one project and pasted in the next keeps its look; its link goes nowhere, unless the
/// item of that number is the same one there (the project opened again).
#[test]
fn a_copied_button_does_not_play_the_next_projects_items() {
    let dir = disccraft_test_support::TempDir::new("copied-button").unwrap();
    let (one, other) = (dir.join("one.m2v"), dir.join("other.m2v"));
    video(&one, 2);
    video(&other, 2);
    let mut window = Window::new();
    window.app.language = Language::En;
    let menu = |window: &mut Window| {
        let made = window.run("menu.create", json!({ "name": "Main" }));
        let menu = disccraft_project::MenuId(number(&made, "menu"));
        window.app.select(Selection::Menu(menu));
        window.app.show_panel(Panel::MenuViewer);
        let _ = window.settle();
        menu
    };
    let (_, timeline) = film(&mut window, &one, 0);
    let from = menu(&mut window);
    let link = json!({ "timeline": timeline.0, "chapter": 0 });
    let button = window.run(
        "menu.addButton",
        json!({ "menu": from.0, "label": "Play", "target": link }),
    );
    let linked = |window: &Window, menu| {
        let menu = window.app.session.project.menu(menu).unwrap();
        menu.buttons.last().unwrap().link.clone()
    };
    assert_ne!(
        linked(&window, from),
        disccraft_project::Link::NotSet,
        "{button}"
    );
    window.app.selected_buttons = vec![0];
    let ctx = window.ctx.clone();
    assert!(window.app.copy_buttons(&ctx));

    for (path, kept) in [(&other, false), (&one, true)] {
        let (_, next) = film(&mut window, path, 0);
        assert_eq!(next, timeline, "the same number in every project");
        let menu = menu(&mut window);
        window.app.paste_buttons();
        let pasted = window.app.session.project.menu(menu).unwrap().buttons[0].clone();
        assert_eq!(pasted.label, "Play");
        let goes = pasted.link != disccraft_project::Link::NotSet;
        assert_eq!(goes, kept, "{}: {:?}", path.display(), pasted.link);
        assert_eq!(window.app.status.contains("another project"), !kept);
    }
}

/// M6.1061: the Project Preview of the project open before closes when another takes its place.
#[test]
fn the_preview_closes_with_its_project() {
    let dir = disccraft_test_support::TempDir::new("preview-closes").unwrap();
    let path = dir.join("film.m2v");
    video(&path, 2);
    let mut window = Window::new();
    window.app.language = Language::En;
    let (_, timeline) = film(&mut window, &path, 0);
    let link = json!({ "timeline": timeline.0, "chapter": 0 });
    let _ = window.run("nav.setFirstPlay", json!({ "target": link }));
    window.app.open_project_preview(json!({}));
    let _ = window.settle();
    assert!(
        window.app.project_preview.is_some(),
        "{}",
        window.app.status
    );
    window.app.new_project();
    let _ = window.settle();
    assert!(window.app.project_preview.is_none());
}

/// Passes until `done`, at most 10 s.
fn until(window: &mut Window, done: impl Fn(&Window) -> bool) -> bool {
    for _ in 0..500 {
        let _ = window.pass(Vec::new());
        if done(window) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
}

/// M6.1062: a USB stick pulled out and put back while the project is open: its files are said to be gone, and are there
/// again (their length too) without opening the project anew.
#[test]
fn files_that_go_and_come_back_are_followed() {
    let dir = disccraft_test_support::TempDir::new("files-come-back").unwrap();
    let path = dir.join("film.m2v");
    video(&path, 20);
    let mut window = Window::new();
    window.app.language = Language::En;
    let (asset, timeline) = film(&mut window, &path, 0);
    assert_eq!(length(&window, timeline), 20);
    let revision = window.app.session.revision;
    let offline = move |window: &Window| window.app.session.project.assets[&asset].offline;
    let problem = |window: &Window| {
        let problems = &window.app.problems;
        problems
            .iter()
            .any(|problem| problem.code == "assetOffline")
    };

    std::fs::rename(&path, dir.join("away.m2v")).unwrap();
    window.focus(false);
    let _ = window.settle();
    assert!(!offline(&window));
    window.focus(true);
    assert!(until(&mut window, offline), "{}", window.app.status);
    let status = window.app.status.clone();
    assert!(status.contains("not found any more: 1 (film"), "{status}");
    let _ = window.settle();
    assert!(problem(&window), "{:?}", window.app.problems);
    // Neither an edit nor something to undo.
    assert_eq!(window.app.session.revision, revision);
    // What an edit says stays: the disc's size cannot be worked out without the file, which was said in its place.
    window.run("disc.setName", json!({ "name": "FILM" }));
    let edited = window.app.status.clone();
    let _ = window.settle();
    assert_eq!(window.app.status, edited);

    // Put back while the window has the focus.
    std::fs::rename(dir.join("away.m2v"), &path).unwrap();
    assert!(until(&mut window, move |window| !offline(window)));
    let status = window.app.status.clone();
    assert!(status.contains("found again: 1 (film"), "{status}");
    let _ = window.settle_media();
    assert!(!problem(&window));
    assert_eq!(length(&window, timeline), 20);
}

/// M6.1062: what an import could not take in, and which files cannot be read, is still said once the others are read
/// ("Media read" was all).
#[test]
fn what_an_import_lacks_stays_said() {
    let dir = disccraft_test_support::TempDir::new("import-lacks").unwrap();
    let [film, notes, damaged] =
        ["film.m2v", "notes.docx", "cut off.mp4"].map(|name| dir.join(name));
    video(&film, 5);
    std::fs::write(&notes, b"no media").unwrap();
    std::fs::write(&damaged, b"not a video at all").unwrap();
    let mut window = Window::new();
    window.app.language = Language::En;
    let _ = window.drop_files(&[film, notes]);
    let _ = window.settle_media();
    let said = "Imported 1 files. Not imported: 1 (notes.docx first).";
    assert_eq!(window.app.status, said);

    let _ = window.drop_files(&[damaged]);
    let _ = window.settle_media();
    let status = window.app.status.clone();
    assert!(
        status.starts_with("Files that cannot be read: 1 (cut off"),
        "{status}"
    );
    let asset = *window.app.session.project.assets.keys().last().unwrap();
    window.app.create_timeline(asset);
    let _ = window.settle_media();
    let status = window.app.status.clone();
    assert!(
        status.starts_with("“cut off.mp4” cannot be read"),
        "{status}"
    );
}

/// M6.1062: a file that another program still has for itself (a recording being finished) is read when it lets go. It was
/// taken for one that cannot be read until DiscCraft was started anew.
#[cfg(windows)]
#[test]
fn a_file_another_program_holds_is_read_when_it_lets_go() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let dir = disccraft_test_support::TempDir::new("held-file").unwrap();
    let path = dir.join("recording.m2v");
    video(&path, 5);
    let mut alone = std::fs::OpenOptions::new();
    let held = alone.read(true).share_mode(0).open(&path).unwrap();
    let mut window = Window::new();
    window.app.language = Language::En;
    let _ = window.drop_files(&[path]);
    let _ = window.settle_media();
    let says = |words: &'static str| move |window: &Window| window.app.status.starts_with(words);
    let opened = "Files that cannot be opened now: 1 (recording";
    assert!(until(&mut window, says(opened)), "{}", window.app.status);
    drop(held);
    assert!(until(&mut window, says("Files found again: 1 (recording")));
    let asset = *window.app.session.project.assets.keys().last().unwrap();
    window.app.create_timeline(asset);
    let timeline = *window.app.session.project.timelines.keys().last().unwrap();
    window.app.select(Selection::Timeline(timeline));
    window.app.show_panel(Panel::TimelineViewer);
    let read = until(&mut window, |window| length(window, timeline) == 5);
    assert!(read, "{}", window.app.status);
}

/// M6.1080: photos saved again in another app are the new ones, in the Project panel and in the menu that shows one, once
/// the window is back in front: the old ones stayed until the project was opened again.
#[test]
fn photos_saved_in_another_app_are_shown_anew() {
    let photo = |path: &Path, (width, height): (u32, u32)| {
        let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
        let mut png = png::Encoder::new(file, width, height);
        png.set_color(png::ColorType::Grayscale);
        let mut png = png.write_header().unwrap();
        let shade = u8::try_from(width % 256).unwrap();
        png.write_image_data(&vec![shade; (width * height) as usize])
            .unwrap();
    };
    let dir = disccraft_test_support::TempDir::new("photo-saved").unwrap();
    let paths = ["beach.png", "harbour.png"].map(|name| dir.join(name));
    for path in &paths {
        photo(path, (96, 48));
    }
    let mut window = Window::new();
    window.app.language = Language::En;
    window.app.new_project();
    let assets = paths.clone().map(|path| {
        let asset = window.run("asset.import", json!({ "path": path }));
        AssetId(number(&asset, "asset"))
    });
    let menu = number(
        &window.run("menu.create", json!({ "name": "Main" })),
        "menu",
    );
    let background = json!({ "menu": menu, "asset": assets[0].0 });
    let _ = window.run("menu.setBackground", background);
    let menu = disccraft_project::MenuId(menu);
    window.app.select(Selection::Menu(menu));
    window.app.show_panel(Panel::MenuViewer);
    let ctx = window.ctx.clone();
    let thumbnail = move |window: &mut Window, asset| {
        for _ in 0..500 {
            if let Some(texture) = window.app.asset_thumbnail(&ctx, asset) {
                return texture.size();
            }
            let _ = window.pass(Vec::new());
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("no thumbnail: {}", window.app.status)
    };
    let drawn = |window: &Window| {
        window
            .app
            .menu_texture
            .as_ref()
            .map(|menu| menu.handle.id())
    };
    let _ = window.settle_media();
    let wide = assets.map(|asset| thumbnail(&mut window, asset));
    assert!(wide[0][0] > wide[0][1] && wide[0] == wide[1], "{wide:?}");
    let first = drawn(&window);
    assert!(first.is_some(), "{}", window.app.status);

    // One of them, while the other app has the focus.
    let says = |words: &'static str| move |window: &Window| window.app.status.starts_with(words);
    window.focus(false);
    let _ = window.settle();
    photo(&paths[0], (48, 96));
    let _ = window.settle();
    assert_eq!(drawn(&window), first);
    window.focus(true);
    assert!(
        until(&mut window, says("Updated beach")),
        "{}",
        window.app.status
    );
    // (Not while it may still be being written.)
    let written = std::fs::metadata(&paths[0]).unwrap().modified().unwrap();
    assert!(written.elapsed().unwrap() >= std::time::Duration::from_secs(2));
    let _ = window.settle_media();
    let tall = assets.map(|asset| thumbnail(&mut window, asset));
    assert!(tall[0][0] < tall[0][1] && tall[1] == wide[1], "{tall:?}");
    let second = drawn(&window);
    assert!(second.is_some() && second != first);

    // Both, the first of them once more.
    window.focus(false);
    let _ = window.settle();
    photo(&paths[0], (64, 64));
    photo(&paths[1], (48, 96));
    window.focus(true);
    let both = "Files saved by another app, read again: 2 (beach";
    assert!(until(&mut window, says(both)), "{}", window.app.status);
    let _ = window.settle_media();
    let now = assets.map(|asset| thumbnail(&mut window, asset));
    assert!(now[0][0] == now[0][1] && now[1] == tall[0], "{now:?}");
    assert_ne!(drawn(&window), second);
}

/// M6.1064: the computer is asked to stay awake while a job runs, the window minimized or not, and while a film plays in
/// sight; not after.
#[test]
fn the_computer_stays_awake_for_a_job() {
    use disccraft_platform::Awake;
    let mut window = Window::new();
    let awake = |window: &Window| window.app.progress_watch.awake;
    let _ = window.settle();
    assert_eq!(awake(&window), Awake::No);

    let (end, ends) = std::sync::mpsc::channel::<()>();
    let options = disccraft_build::BuildOptions {
        output: disccraft_build::OutputKind::Folder,
        path: std::path::PathBuf::from("nowhere"),
        cache: None,
        audio_language: None,
        project_cache: None,
    };
    let project = window.app.session.project.clone();
    let job = move |_: &disccraft_project::Project,
                    _: &disccraft_build::BuildOptions,
                    _: &mut dyn FnMut(&str, f32)| {
        let _ = ends.recv();
        Err("ended".to_owned())
    };
    window.app.transcode_job.start(project, options, job, true);
    let _ = window.settle();
    assert_eq!(awake(&window), Awake::Working);
    let _ = window.hidden_pass();
    assert_eq!(awake(&window), Awake::Working);
    end.send(()).unwrap();
    for _ in 0..200 {
        let _ = window.hidden_pass();
        if awake(&window) == Awake::No {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("still kept awake: {}", window.app.status);
}
