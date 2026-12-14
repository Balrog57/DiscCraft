//! M6.603: the UI sweep: what a person can press in DiscCraft's window, pressed by a test.
//!
//! A project with something of every kind is made through the engine's commands: a timeline with sound, subtitles
//! and chapters, an empty timeline (with nothing selected only: an error, the preview stays shut; the project is
//! otherwise whole, so the preview opens), menus whose buttons link to each other (and to the slideshow) and one with
//! no buttons (an item with several problems for Check Project), a picture, a shape and a text on the main menu, a
//! slideshow, a playlist and a chapter playlist, first play. For each kind of
//! selection (nothing, an asset, a timeline, a menu with its first button, a slideshow, a playlist, a chapter
//! playlist), every action of the menus and shortcuts ([`Action::ALL`]) runs; then the controls the window shows
//! (AccessKit's nodes that take a click) are clicked one after another, what each opens included, until none is left
//! or the budget is spent. The window's own controls are clicked once for each kind of selection, the ones an action
//! opened once for that action.
//!
//! M6.606: besides clicks ([`Gesture`]), the shortcuts and other keys as a keyboard sends them, keys and the wheel
//! over each part of the window, the items painted on canvases (a timeline's clips, a flowchart's boxes: a text over
//! a widget much larger than it, found with egui's hit test) clicked, double-clicked and dragged, and whatever takes a
//! drag dragged a step each way and onto the other parts of the window.
//!
//! What counts as a problem: a panic in a pass (it stops that run; the sweep goes on with a new window) or one the app
//! caught, a widget id used twice in a pass (egui paints "Second use of … ID"), a job that stopped unexpectedly, and a
//! pass slower than 10 s; a pass that does not end (a freeze) stops the tests with how it was reached. The sandbox
//! ([`crate::sandbox`]) keeps it all in the process: no program is started, no disc written, no sound played; file
//! dialogs are cancelled.
//!
//! `DISCCRAFT_SWEEP=deep` sweeps further (`cargo test -p disccraft-ui-egui --lib ui_sweep -- --nocapture
//! --test-threads 21`): no budget, every key over every part, file dialogs answered with the sweep's files, text typed
//! into the fields, right and double clicks. `cargo xtask coverage` measures how much of the window's code it reaches.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use craft_dialogs::{Answer, Kind, MessageResult, Request};
use disccraft_project::{AssetId, MenuId, TimelineId};
use egui::accesskit::{Action as Act, Node, NodeId, Role};
use serde_json::{Value, json};

use crate::actions::Action;
use crate::app::{DiscCraftApp, Selection};
use crate::sandbox::Sandbox;

/// The window's size in the sweep (points).
const SCREEN: egui::Vec2 = egui::vec2(1600.0, 1000.0);

/// What is selected when an action runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pick {
    Nothing,
    Asset,
    Timeline,
    Menu,
    /// The menu made from a layered PSD with a page (its Layers panel lists the PSD's layer tree).
    PsdMenu,
    /// The main menu's text object (its sheet in Properties, the Character panel, the actions on a text).
    MenuText,
    /// The main menu's picture layer (its sheet, its handles, the actions on a graphic).
    MenuGraphic,
    Slideshow,
    Playlist,
    ChapterPlaylist,
}

/// How far the sweep goes.
#[derive(Clone, Copy, Debug)]
struct Depth {
    /// Clicks after each action (the window's own controls are clicked in the first run of each selection).
    clicks: usize,
    /// Gestures after an action that brings a panel forward (Window ▸ Flowchart and the like).
    panel_clicks: usize,
    /// Save and folder dialogs answered in the sweep's folder (else cancelled; a folder starts a build). Open
    /// dialogs are always answered with the sweep's files.
    answer_files: bool,
    /// Text typed into the fields that take it.
    typing: bool,
    /// Right clicks on the controls.
    right_clicks: bool,
    /// Double clicks on the controls (the items painted on a canvas are always double-clicked).
    double_clicks: bool,
    /// The items painted on each canvas (a timeline's clips, a flowchart's boxes) clicked and dragged.
    canvas_items: usize,
    /// The places of the window a drag is let go over (besides a step each way).
    drop_places: usize,
    /// The small shapes on each canvas (ports, handles) dragged onto its items.
    canvas_marks: usize,
    /// In the run with nothing run: the gestures for what one of the window's own gestures opened (then Escape).
    opened: usize,
    /// Every key and wheel over each part of the window (else a few, over at most 10 parts of each window).
    all_part_inputs: bool,
    /// The steps each way a drag is tried with (right, down, left, up).
    drag_steps: usize,
    /// The windows the window's own gestures are done in, at most (a gesture such as New Project takes the rest off
    /// the screen: they are done in a new window).
    window_runs: usize,
}

impl Depth {
    fn from_env() -> Self {
        if std::env::var("DISCCRAFT_SWEEP").is_ok_and(|value| value == "deep") {
            Self {
                clicks: usize::MAX,
                panel_clicks: usize::MAX,
                answer_files: true,
                typing: true,
                right_clicks: true,
                double_clicks: true,
                canvas_items: 40,
                drop_places: 16,
                canvas_marks: 30,
                opened: usize::MAX,
                all_part_inputs: true,
                drag_steps: 4,
                window_runs: 20,
            }
        } else {
            Self {
                clicks: 12,
                panel_clicks: 40,
                answer_files: false,
                typing: false,
                right_clicks: false,
                double_clicks: false,
                canvas_items: 4,
                drop_places: 2,
                canvas_marks: 3,
                opened: 2,
                all_part_inputs: false,
                drag_steps: 1,
                window_runs: 4,
            }
        }
    }
}

thread_local! {
    /// The panics of this thread while a pass runs (the app's own catches included): message and place.
    static CAUGHT: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

/// Notes the sweep thread's panics in [`CAUGHT`]; every other panic goes to the hook there was.
fn install_panic_note() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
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
            let noted = CAUGHT
                .try_with(|caught| {
                    caught
                        .borrow_mut()
                        .as_mut()
                        .map(|list| list.push(format!("{message} (at {place})")))
                        .is_some()
                })
                .unwrap_or(false);
            if !noted {
                previous(info);
            }
        }));
    });
}

/// The project's items the selections pick.
#[derive(Clone, Copy, Debug)]
struct Ids {
    asset: AssetId,
    timeline: TimelineId,
    menu: MenuId,
    /// With [`Pick::PsdMenu`] only.
    psd_menu: Option<MenuId>,
    slideshow: u64,
    playlist: u64,
    chapter_playlist: u64,
    /// The main menu's buttons that play the real video (when the tests' fixtures are there) and the slideshow,
    /// counted from 1 as the preview counts them.
    bars_button: Option<u64>,
    photos_button: u64,
}

/// What the sweep does to a control.
#[derive(Clone, Debug)]
enum Gesture {
    /// A click (deep: then text typed into a field, or a right click).
    Click,
    /// Two clicks at once.
    DoubleClick,
    /// A click with the right button (a context menu).
    RightClick,
    /// Events (keys, typed text, the wheel) with the pointer over the control and `modifiers` held.
    Input {
        events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    },
    /// The pointer pressed on the control, moved to `to` and let go there.
    Drag { to: egui::Pos2 },
    /// A key pressed with the pointer over the control (a menu editor's tool), then a drag to `to` (a click when
    /// `to` is where it starts): what the tool draws or does.
    KeyDrag { key: egui::Key, to: egui::Pos2 },
}

impl Gesture {
    /// The kind, for the report: clicks, double clicks, keys and the wheel, drags, right clicks.
    fn rank(&self) -> u8 {
        match self {
            Self::Click => 0,
            Self::DoubleClick => 1,
            Self::Input { .. } => 2,
            Self::Drag { .. } | Self::KeyDrag { .. } => 3,
            Self::RightClick => 4,
        }
    }
}

impl Control {
    /// The order the sweep tries what a window offers in: clicks, double clicks, drags, keys over a part, the
    /// shortcuts (New Project and the like change the whole window), what closes something.
    fn tier(&self) -> u8 {
        if closes(&self.label) {
            return 9;
        }
        match self.gesture {
            Gesture::Click => 0,
            Gesture::DoubleClick | Gesture::RightClick => 1,
            Gesture::Drag { .. } | Gesture::KeyDrag { .. } => 2,
            Gesture::Input { .. } if self.key.starts_with("|keys|") => 4,
            Gesture::Input { .. } => 3,
        }
    }
}

/// A control the window shows (or a place in it) and what the sweep does there.
#[derive(Clone, Debug)]
struct Control {
    /// What it is and where (role, label, the window it is in), and the gesture.
    key: String,
    /// Its name for the report.
    label: String,
    at: egui::Pos2,
    /// A field that takes text.
    text: bool,
    /// AccessKit offers a click on it.
    clickable: bool,
    gesture: Gesture,
}

/// What a pass showed.
#[derive(Default)]
struct Seen {
    controls: Vec<Control>,
    /// Widget ids used twice.
    clashes: Vec<String>,
    /// The window's nodes and what was painted where, for [`World::more`].
    nodes: Vec<(NodeId, Node)>,
    texts: Vec<(String, egui::Rect)>,
    /// The small shapes painted (a port, a handle, an icon): where they are seen.
    marks: Vec<egui::Rect>,
    /// The drags and the items on canvases are in `controls` too.
    full: bool,
}

/// One window with the sweep's project, driven pass by pass.
struct World {
    ctx: egui::Context,
    app: DiscCraftApp,
    ids: Ids,
    time: f64,
    depth: Depth,
    /// The modifier keys held.
    held: egui::Modifiers,
    /// The last answer of [`Self::more`]: what the window showed, the drags and items on canvases in it.
    last_more: RefCell<Option<(u64, Vec<Control>)>>,
}

/// The files the project is made of (and file dialogs are answered with), in `dir`.
/// (`psd`: the layered PSD too, for [`Pick::PsdMenu`] alone: PhotoCraft starts some 30 threads for each read of a
/// PSD, which takes seconds on the gate's busy machine though 13 ms on a quiet one.)
pub(crate) fn write_files(dir: &Path, psd: bool) -> Vec<PathBuf> {
    std::fs::create_dir_all(dir).unwrap();
    // A second of quiet 48 kHz stereo sound.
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
    // A 64 × 48 picture.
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
    // A video file that is not one (what a damaged file looks like to DiscCraft).
    let video = dir.join("video.mp4");
    std::fs::write(&video, b"not a video").unwrap();
    // An image script (Encore's): a subtitle that is the picture.
    let script = dir.join("script.txt");
    std::fs::write(&script, "1 00:00:00:10 00:00:01:00 picture.png\n").unwrap();
    let mut files = vec![video, sound, picture, subtitles, script];
    if psd {
        files.push(write_menu_psd(dir));
    }
    // A real video when the tests' fixtures are there (made by the tests that use ffmpeg).
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/fixtures/ntsc_bars.m2v");
    if fixture.is_file() {
        let copy = dir.join("bars.m2v");
        if std::fs::copy(&fixture, &copy).is_ok() {
            files.push(copy);
        }
    }
    files
}

/// A layered PSD made as menus are in Photoshop (M6.614): a background, a hidden layer, two button sets (one with a
/// subpicture layer), a plain group and a page's `(#)` group with its own buttons: imported as a menu with two pages.
/// Written once (its pages are then drawn from the menus' cache, kept by the file's time, in every run).
pub(crate) fn write_menu_psd(dir: &Path) -> PathBuf {
    use disccraft_photo::PsdLayer;
    let path = dir.join("menu.psd");
    if path.is_file() {
        return path;
    }
    let (w, h) = (720_u32, 480_u32);
    let fill = |(x0, y0, x1, y1): (u32, u32, u32, u32), colour: [u8; 4]| {
        let mut rgba = vec![0_u8; (w * h * 4) as usize];
        for y in y0..y1 {
            for x in x0..x1 {
                let at = ((y * w + x) * 4) as usize;
                rgba[at..at + 4].copy_from_slice(&colour);
            }
        }
        rgba
    };
    let raster = |name: &str, rgba: Vec<u8>, visible: bool| PsdLayer::Raster {
        name: name.to_owned(),
        rgba,
        visible,
    };
    let button = |name: &str, x: u32, y: u32, highlight: bool| {
        let mut children = vec![raster(
            name,
            fill((x, y, x + 160, y + 40), [255, 255, 255, 255]),
            true,
        )];
        if highlight {
            children.push(raster(
                "(=1) highlight",
                fill((x, y + 36, x + 160, y + 40), [255, 0, 0, 255]),
                true,
            ));
        }
        PsdLayer::Group {
            name: format!("(+) {name}"),
            id: None,
            children,
        }
    };
    disccraft_photo::write_layered_psd(
        &path,
        w,
        h,
        &[
            raster("Background", fill((0, 0, w, h), [20, 30, 90, 255]), true),
            raster("Hidden", fill((600, 20, 700, 80), [0, 200, 0, 255]), false),
            button("Play", 80, 320, true),
            button("Next", 400, 320, false),
            PsdLayer::Group {
                name: "Decor".to_owned(),
                id: None,
                children: vec![raster(
                    "Star",
                    fill((40, 40, 90, 90), [255, 220, 0, 255]),
                    true,
                )],
            },
            PsdLayer::Group {
                name: "(#) Episodes".to_owned(),
                id: None,
                children: vec![
                    raster(
                        "Episode art",
                        fill((500, 40, 620, 120), [200, 0, 0, 255]),
                        true,
                    ),
                    button("Episode 1", 80, 200, false),
                    button("Back", 400, 380, false),
                ],
            },
        ],
    )
    .unwrap();
    path
}

/// The first number in a command's answer under `key` (else any number in it).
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

impl World {
    /// (With `pick` [`Pick::Nothing`], the project has an empty timeline: an error Check Project shows, and the
    /// preview does not open. The other kinds of selection have a project the preview opens.)
    fn new(dir: &Path, depth: Depth, pick: Pick) -> Self {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        ctx.enable_accesskit();
        let mut app = DiscCraftApp::new(&ctx);
        app.welcome.open = false;
        let files = write_files(dir, pick == Pick::PsdMenu);
        let answer_files = depth.answer_files;
        let dir_owned = dir.to_path_buf();
        // M6.624: the PSD answers the open dialogs when deep only (Import as Menu read it in a timed pass: 13 s on
        // the gate's busy machine, PhotoCraft#19880).
        let all: Vec<PathBuf> = files
            .iter()
            .filter(|file| answer_files || file.extension().is_none_or(|ext| ext != "psd"))
            .cloned()
            .collect();
        app.dialogs.set_override(Some(Box::new(move |request| {
            answer(request, answer_files, &dir_owned, &all)
        })));
        let mut run = |id: &str, params: Value| -> Value {
            app.run_command_for(id, params.clone())
                .unwrap_or_else(|error| panic!("{id} {params}: {error}"))
        };
        let _ = run("file.saveAs", json!({ "path": dir.join("sweep.dcproj") }));
        let mut assets = Vec::new();
        // (The image script is for the file dialogs only; the PSD becomes a menu.)
        for file in files.iter().filter(|file| {
            file.extension()
                .is_none_or(|ext| ext != "txt" && ext != "psd")
        }) {
            assets.push(id_of(
                &run("asset.import", json!({ "path": file })),
                "asset",
            ));
        }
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
        let _ = app.run_command_for(
            "timeline.addChapter",
            json!({ "timeline": timeline, "time": 0, "name": "Start" }),
        );
        let bars = assets.get(4).and_then(|&real| {
            app.run_command_for("timeline.create", json!({ "asset": real, "name": "Bars" }))
                .ok()
                .map(|answer| id_of(&answer, "timeline"))
        });
        let mut run = |id: &str, params: Value| -> Value {
            app.run_command_for(id, params.clone())
                .unwrap_or_else(|error| panic!("{id} {params}: {error}"))
        };
        if pick == Pick::Nothing {
            let _ = run("timeline.create", json!({ "name": "Empty" }));
        }
        let menu = id_of(&run("menu.create", json!({ "name": "Main Menu" })), "menu");
        let chapters = id_of(&run("menu.create", json!({ "name": "Chapters" })), "menu");
        let _ = run("menu.create", json!({ "name": "No Buttons" }));
        // The first button (selected in the preview) plays the real video, when the tests' fixtures are there.
        if let Some(bars) = bars {
            let _ = run(
                "menu.addButton",
                json!({ "menu": menu, "label": "Play Bars", "target": { "timeline": bars, "chapter": 0 } }),
            );
        }
        let _ = run(
            "menu.addButton",
            json!({ "menu": menu, "label": "Play", "target": { "timeline": timeline, "chapter": 0 } }),
        );
        let _ = run(
            "menu.addButton",
            json!({ "menu": menu, "label": "Chapters", "target": { "menu": chapters } }),
        );
        let _ = run(
            "menu.addButton",
            json!({ "menu": menu, "label": "Nowhere" }),
        );
        let _ = run(
            "menu.addButton",
            json!({ "menu": chapters, "label": "Back", "target": { "menu": menu } }),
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
            "slideshow.addAudioClip",
            json!({ "slideshow": slideshow, "asset": sound }),
        );
        // The main menu's graphic layers: a picture, a shape and a text (selected, moved, resized, their sheets).
        let _ = run(
            "menu.addImage",
            json!({ "menu": menu, "asset": picture, "x": 420, "y": 60, "w": 120, "h": 90 }),
        );
        let _ = run(
            "menu.addShape",
            json!({ "menu": menu, "shape": "ellipse", "color": "#3080ff", "x": 80, "y": 330, "w": 100, "h": 60 }),
        );
        let _ = run(
            "menu.addText",
            json!({ "menu": menu, "text": "Welcome", "x": 260, "y": 40, "size": 36 }),
        );
        let photos_button = id_of(
            &run(
                "menu.addButton",
                json!({ "menu": menu, "label": "Photos", "target": { "slideshow": slideshow } }),
            ),
            "button",
        ) + 1;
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
        // (A chapter playlist with no entries stops the preview and the build: the project is otherwise whole.)
        let _ = run(
            "chapterplaylist.addChapter",
            json!({ "chapterPlaylist": chapter_playlist, "chapter": 0 }),
        );
        // A page of the main menu (its Layers panel's `(#)` rows), and the menu made from the PSD with a page.
        let _ = run("menu.addPage", json!({ "menu": menu }));
        let psd_menu = (pick == Pick::PsdMenu).then(|| {
            MenuId(id_of(
                &run("menu.import", json!({ "path": dir.join("menu.psd") })),
                "menu",
            ))
        });
        let _ = run("nav.setFirstPlay", json!({ "target": { "menu": menu } }));
        // M6.618: a dual-layer DVD with its break set by hand at the main timeline's start (the Build tab's Layer
        // Break takes input only on a DVD9, and shows its timeline, time and Playhead only for a manual break).
        let _ = run("disc.setCapacity", json!({ "capacity": "dvd9" }));
        let _ = run(
            "disc.setLayerBreak",
            json!({ "timeline": timeline, "time": 0 }),
        );
        // The library's own items (M6.616), one of each kind as Library ▸ New Item makes them from the main menu, and
        // a set of one's own with one in it (else the library has only its built-in items: placing, replacing and
        // removing one's own were never reached). Set here, not loaded: the sweeps' runs save the library.
        {
            use crate::user_library::{UserItem, UserItemKind, UserLibrary};
            let project = &app.session.project;
            let main = project.menu(MenuId(menu)).cloned().unwrap();
            let item = |name: &str, kind: UserItemKind, set: &str| UserItem {
                name: name.to_owned(),
                kind,
                set: set.to_owned(),
            };
            let items = vec![
                item(
                    "Saved Menu",
                    UserItemKind::Menu(project.menu_spec(MenuId(menu)).unwrap()),
                    "",
                ),
                item(
                    "Saved Button",
                    UserItemKind::Button(project.button_spec(MenuId(menu), 0).unwrap()),
                    "",
                ),
                item("Saved Text", UserItemKind::Text(main.texts[0].clone()), ""),
                item(
                    "Saved Colour",
                    UserItemKind::Background([20, 90, 40]),
                    "Mine",
                ),
                item(
                    "Saved Layers",
                    UserItemKind::Layers(app.layer_item(main.graphics.clone())),
                    "Mine",
                ),
            ];
            app.user_library = UserLibrary {
                items,
                sets: vec!["Mine".to_owned()],
                unread: Vec::new(),
            };
        }
        // M6.621: the PSD's pages and layer tree read here, outside the timed passes, into the caches the window draws
        // from (a read takes seconds on the gate's busy machine, PhotoCraft#19880; the passes are timed for freezes).
        if let Some(id) = psd_menu
            && let Some(found) = app.session.project.menu(id).cloned()
        {
            let _ = app.render_menu_picture(&found);
            let _ = crate::layers_panel::kept_psd_tree(&dir.join("menu.psd").to_string_lossy());
        }
        Self {
            ctx,
            app,
            ids: Ids {
                asset: AssetId(picture),
                timeline: TimelineId(timeline),
                menu: MenuId(menu),
                psd_menu,
                slideshow,
                playlist,
                chapter_playlist,
                bars_button: bars.map(|_| 1),
                photos_button,
            },
            time: 0.0,
            depth,
            held: egui::Modifiers::NONE,
            last_more: RefCell::new(None),
        }
    }

    fn select(&mut self, pick: Pick) {
        let ids = self.ids;
        let selection = match pick {
            Pick::Nothing => Selection::None,
            Pick::Asset => Selection::Asset(ids.asset),
            Pick::Timeline => Selection::Timeline(ids.timeline),
            Pick::Menu => Selection::Menu(ids.menu),
            Pick::PsdMenu => Selection::Menu(ids.psd_menu.unwrap_or(ids.menu)),
            Pick::MenuText | Pick::MenuGraphic => Selection::Menu(ids.menu),
            Pick::Slideshow => Selection::Slideshow(ids.slideshow),
            Pick::Playlist => Selection::Playlist(ids.playlist),
            Pick::ChapterPlaylist => Selection::ChapterPlaylist(ids.chapter_playlist),
        };
        self.app.select(selection);
        match pick {
            Pick::Menu | Pick::PsdMenu => self.app.selected_buttons = vec![0],
            Pick::MenuText => {
                self.app.selected_buttons.clear();
                self.app.select_menu_text(ids.menu, 0);
            }
            Pick::MenuGraphic => {
                self.app.selected_buttons.clear();
                self.app.select_menu_graphic(ids.menu, 0);
            }
            _ => {}
        }
    }

    /// One pass with `events` and `modifiers` held (and `action` run first): what it showed, or the panic that
    /// stopped it.
    /// (`look`: what the window shows is gathered.)
    fn pass(
        &mut self,
        events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
        action: Option<Action>,
        look: bool,
    ) -> Result<Seen, String> {
        self.time += 0.25;
        let mut events = events;
        // The keys held change with an event of their own (they stay held until the next one).
        if modifiers != self.held {
            events.insert(0, egui::Event::ModifiersChanged(modifiers));
            self.held = modifiers;
        }
        let input = egui::RawInput {
            events,
            time: Some(self.time),
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            ..Default::default()
        };
        // The AccessKit tree only when what the window shows is gathered (building it every pass takes a while).
        if look {
            self.ctx.enable_accesskit();
        } else {
            self.ctx.disable_accesskit();
        }
        CAUGHT.with(|caught| *caught.borrow_mut() = Some(Vec::new()));
        let app = &mut self.app;
        let ctx = &self.ctx;
        // M6.697: once a pass: egui runs the pass's closure again when the pass asks for it (a sizing pass), and the
        // action ran twice then (two buttons for Add Button, every file imported twice), as a click in the window
        // never does (its action is taken from the menu bar once).
        let mut action = action;
        let ran = catch_unwind(AssertUnwindSafe(|| {
            let output = ctx.run_ui(input, |ui| {
                if let Some(action) = action.take() {
                    app.run_action(ui, action);
                }
                app.ui(ui);
            });
            app.dialogs.show_pending(None::<&eframe::Frame>);
            output
        }));
        let caught = CAUGHT.with(|caught| caught.borrow_mut().take().unwrap_or_default());
        let mut output = match ran {
            Ok(output) => output,
            Err(_) => return Err(caught.join(" / ")),
        };
        output.textures_delta.clear();
        if !caught.is_empty() {
            return Err(format!("caught by the app: {}", caught.join(" / ")));
        }
        let mut seen = Seen::default();
        let mut texts = Vec::new();
        let mut marks = Vec::new();
        for clipped in &output.shapes {
            shape_texts(&clipped.shape, clipped.clip_rect, &mut texts);
            if look {
                shape_marks(&clipped.shape, clipped.clip_rect, &mut marks);
            }
        }
        seen.clashes = texts
            .iter()
            .map(|(text, _)| text)
            .filter(|text| {
                (text.starts_with("Second use of") || text.starts_with("Double use of"))
                    && text.contains(" ID ")
            })
            .cloned()
            .collect();
        if look && let Some(update) = output.platform_output.accesskit_update.take() {
            seen.controls = self.gestures(&update.nodes, (&texts, &[]), None);
            seen.nodes = update.nodes;
            seen.texts = texts;
            seen.marks = marks;
        }
        Ok(seen)
    }

    /// Adds the drags and the items on canvases to what the last pass (`seen`) showed. Finding them takes a while
    /// (the widget at each place): they are looked for when the rest has been done.
    ///
    /// The controls and canvases in `skip` are left out (an action's run leaves the window's own to the window's
    /// test). When the window shows what it showed the last time they were looked for, that answer is used again.
    fn more(&self, seen: &mut Seen, skip: &HashSet<String>) {
        if seen.full {
            return;
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for (id, node) in &seen.nodes {
            id.hash(&mut hasher);
            node.label().hash(&mut hasher);
            node.value().hash(&mut hasher);
            if let Some(bounds) = node.bounds() {
                [bounds.x0, bounds.y0, bounds.x1, bounds.y1]
                    .map(|v| v as i32)
                    .hash(&mut hasher);
            }
        }
        for (text, rect) in &seen.texts {
            text.hash(&mut hasher);
            [rect.min.x, rect.min.y].map(|v| v as i32).hash(&mut hasher);
        }
        for rect in &seen.marks {
            [rect.min.x, rect.min.y].map(|v| v as i32).hash(&mut hasher);
        }
        skip.len().hash(&mut hasher);
        let signature = hasher.finish();
        let cached = self
            .last_more
            .borrow()
            .as_ref()
            .filter(|(last, _)| *last == signature)
            .map(|(_, controls)| controls.clone());
        seen.controls = cached.unwrap_or_else(|| {
            let controls = self.gestures(&seen.nodes, (&seen.texts, &seen.marks), Some(skip));
            *self.last_more.borrow_mut() = Some((signature, controls.clone()));
            controls
        });
        seen.full = true;
    }

    /// The small shapes on a canvas that take a drag (a flowchart's ports, a selected object's handles, a clip's
    /// edges): dragged a step and onto the items on the same canvas (`items`: their canvas, text and place).
    fn mark_drags(
        &self,
        marks: &[egui::Rect],
        canvases: &[egui::Rect],
        items: &[(egui::Rect, String, egui::Pos2)],
    ) -> Vec<Control> {
        let depth = self.depth;
        let mut out = Vec::new();
        let mut cells = HashSet::new();
        let mut on_canvas: std::collections::HashMap<usize, usize> =
            std::collections::HashMap::new();
        for mark in marks {
            let at = mark.center();
            let Some((index, canvas)) = canvases
                .iter()
                .enumerate()
                .find(|(_, canvas)| canvas.contains(at))
            else {
                continue;
            };
            if !cells.insert(((at.x / 8.0) as i32, (at.y / 8.0) as i32)) || !self.drags_itself(at) {
                continue;
            }
            let count = on_canvas.entry(index).or_default();
            if *count >= depth.canvas_marks {
                continue;
            }
            *count += 1;
            let key = format!(
                "canvas @{},{}|mark @{},{}",
                (canvas.min.x / 64.0) as i32,
                (canvas.min.y / 64.0) as i32,
                (at.x / 8.0) as i32,
                (at.y / 8.0) as i32
            );
            let targets = items
                .iter()
                .filter(|(item_canvas, _, _)| item_canvas == canvas)
                .take(depth.canvas_items)
                .map(|(_, item, to)| (item.clone(), *to))
                .chain(std::iter::once((
                    "a step right".to_owned(),
                    at + egui::vec2(48.0, 0.0),
                )));
            for (place, to) in targets {
                if (to - at).length() < 8.0 {
                    continue;
                }
                out.push(Control {
                    key: format!("{key} (dragged to {place})"),
                    label: format!("a mark at {:.0},{:.0} (dragged to {place})", at.x, at.y),
                    at,
                    text: false,
                    clickable: false,
                    gesture: Gesture::Drag { to },
                });
            }
        }
        out
    }

    /// Whether the widget at `at` takes a drag itself (not a scroll area under it).
    fn drags_itself(&self, at: egui::Pos2) -> bool {
        let (_, click, drag) = self
            .ctx
            .widgets_at(egui::ViewportId::ROOT, at)
            .unwrap_or_default();
        drag.is_some() && (click.is_none() || click == drag)
    }

    /// What the sweep can do in the window `nodes` describe: click (and, deep, double-click) the controls; press
    /// the shortcuts and other keys; press keys, type and turn the wheel over each part of the window; click,
    /// double-click and drag the items painted on canvases (from `texts`, what was painted where); drag what takes a
    /// drag a step each way and onto other parts of the window.
    /// (`full`: with the drags and the items on canvases, but for the controls and canvases it holds.)
    fn gestures(
        &self,
        nodes: &[(NodeId, Node)],
        (texts, marks): (&[(String, egui::Rect)], &[egui::Rect]),
        full: Option<&HashSet<String>>,
    ) -> Vec<Control> {
        let skip = full.cloned().unwrap_or_default();
        let full = full.is_some();
        let depth = self.depth;
        let hits = |at: egui::Pos2| {
            self.ctx
                .widgets_at(egui::ViewportId::ROOT, at)
                .unwrap_or_default()
        };
        // Whether the widget at `at` takes a drag itself (not a scroll area under it).
        let drags_itself = |at: egui::Pos2| {
            let (_, click, drag) = hits(at);
            drag.is_some() && (click.is_none() || click == drag)
        };
        let mut out = Vec::new();
        let mut starts = Vec::new();
        // The large controls that take a click or a drag: the canvases items are painted on.
        let mut canvases = Vec::new();
        for (control, rect) in controls(nodes) {
            let own = !skip.contains(&control.key);
            if full && own && rect.width() >= 120.0 && rect.height() >= 40.0 {
                canvases.push(rect);
            }
            if full && own && drags_itself(control.at) {
                starts.push(control.clone());
            }
            if !control.clickable {
                continue;
            }
            if depth.double_clicks && !control.text {
                out.push(Control {
                    key: format!("{} (double click)", control.key),
                    label: format!("{} (double click)", control.label),
                    gesture: Gesture::DoubleClick,
                    ..control.clone()
                });
            }
            out.push(control);
        }
        // The parts of the window: keys and the wheel over each, the places drags are let go over.
        let parts = parts(nodes);
        let mut per_window: std::collections::HashMap<&str, usize> =
            std::collections::HashMap::new();
        for part in &parts {
            let window = part.key.split('|').next().unwrap_or("");
            let count = per_window.entry(window).or_default();
            *count += 1;
            if !depth.all_part_inputs && *count > 10 {
                continue;
            }
            out.push(Control {
                key: format!("{} (right click)", part.key),
                label: format!("{} (right click)", part.label),
                at: part.at,
                text: false,
                clickable: false,
                gesture: Gesture::RightClick,
            });
            for (name, events, modifiers) in part_inputs(part.at, depth.all_part_inputs) {
                out.push(Control {
                    key: format!("{} ({name})", part.key),
                    label: format!("{} ({name})", part.label),
                    at: part.at,
                    text: false,
                    clickable: false,
                    gesture: Gesture::Input { events, modifiers },
                });
            }
        }
        // The shortcuts of the menus' actions, and the keys any part of the window may take, with the pointer in the
        // middle of the window.
        let middle = egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN).center();
        for (name, events, modifiers) in window_inputs() {
            out.push(Control {
                key: format!("|keys|{name}"),
                label: name.clone(),
                at: middle,
                text: false,
                clickable: false,
                gesture: Gesture::Input { events, modifiers },
            });
        }
        if !full {
            return out;
        }
        // The items painted on a canvas: a text over a widget much larger than it. (Only the texts on the large
        // widgets that take a click or a drag are looked at: finding the widget at a place takes a while.)
        let mut on_canvas: std::collections::HashMap<egui::Id, usize> =
            std::collections::HashMap::new();
        // The items found: their canvas, their text, where they are.
        let mut items: Vec<(egui::Rect, String, egui::Pos2)> = Vec::new();
        for (text, rect) in texts {
            let at = rect.center();
            let text = text.trim();
            if text.is_empty()
                || text.chars().count() > 40
                || !rect.is_finite()
                || !canvases.iter().any(|canvas| canvas.contains(at))
            {
                continue;
            }
            let (_, click, drag) = hits(at);
            let Some(canvas) = click.or(drag) else {
                continue;
            };
            let Some(widget) = self.ctx.widget_rect_last_pass(canvas) else {
                continue;
            };
            let big = widget.rect.width() > rect.width() * 2.0 + 40.0
                || widget.rect.height() > rect.height() * 2.0 + 20.0;
            if !big {
                continue;
            }
            let count = on_canvas.entry(canvas).or_default();
            if *count >= depth.canvas_items {
                continue;
            }
            *count += 1;
            let key = format!(
                "canvas @{},{}|{text}",
                (widget.rect.min.x / 64.0) as i32,
                (widget.rect.min.y / 64.0) as i32
            );
            items.push((widget.rect, text.to_owned(), at));
            let item = Control {
                key: key.clone(),
                label: format!("{text} (on a canvas)"),
                at,
                text: false,
                clickable: true,
                gesture: Gesture::Click,
            };
            out.push(Control {
                key: format!("{key} (double click)"),
                label: format!("{text} (double click on a canvas)"),
                gesture: Gesture::DoubleClick,
                ..item.clone()
            });
            out.push(Control {
                key: format!("{key} (right click)"),
                label: format!("{text} (right click on a canvas)"),
                gesture: Gesture::RightClick,
                ..item.clone()
            });
            if drags_itself(at) {
                starts.push(item.clone());
            }
            out.push(item);
        }
        out.extend(self.mark_drags(marks, &canvases, &items));
        out.extend(tool_drags(&canvases));
        // Drags: a step each way, and onto the parts of the window (spread over it).
        let mut places: Vec<(String, egui::Pos2)> = Vec::new();
        let mut cells = HashSet::new();
        for part in &parts {
            let cell = ((part.at.x / 200.0) as i32, (part.at.y / 200.0) as i32);
            if places.len() < depth.drop_places && cells.insert(cell) {
                places.push((part.key.clone(), part.at));
            }
        }
        for start in starts {
            let steps = [
                ("a step right", egui::vec2(48.0, 0.0)),
                ("a step down", egui::vec2(0.0, 48.0)),
                ("a step left", egui::vec2(-48.0, 0.0)),
                ("a step up", egui::vec2(0.0, -48.0)),
            ];
            let to_places = places.iter().map(|(key, at)| (key.as_str(), *at)).chain(
                steps
                    .iter()
                    .take(depth.drag_steps)
                    .map(|(name, by)| (*name, start.at + *by)),
            );
            for (place, to) in to_places {
                if (to - start.at).length() < 8.0 {
                    continue;
                }
                out.push(Control {
                    key: format!("{} (dragged to {place})", start.key),
                    label: format!("{} (dragged to {place})", start.label),
                    at: start.at,
                    text: false,
                    clickable: false,
                    gesture: Gesture::Drag { to },
                });
            }
        }
        out
    }
}

/// Each tool of the menu editor ([`crate::menu_text::Tool::ALL`], chosen with its key) on each canvas: a click and a
/// drag across it (a text, a frame, a selection, a move, a turn).
fn tool_drags(canvases: &[egui::Rect]) -> Vec<Control> {
    let mut out = Vec::new();
    for canvas in canvases {
        let from = canvas.lerp_inside(egui::vec2(0.35, 0.35));
        let across = canvas.lerp_inside(egui::vec2(0.6, 0.65));
        for (tool, key) in crate::menu_text::Tool::ALL {
            for (how, to) in [("a click", from), ("a drag", across)] {
                out.push(Control {
                    key: format!(
                        "canvas @{},{}|tool {tool:?} ({how})",
                        (canvas.min.x / 64.0) as i32,
                        (canvas.min.y / 64.0) as i32
                    ),
                    label: format!("the {tool:?} tool ({how} on a canvas)"),
                    at: from,
                    text: false,
                    clickable: false,
                    gesture: Gesture::KeyDrag { key, to },
                });
            }
        }
    }
    out
}

/// A part of the window (a panel, a canvas, a list): keys are pressed over it, drags let go over it.
struct Part {
    key: String,
    label: String,
    at: egui::Pos2,
}

/// The parts of the window: the containers (any node at least 100 × 50 points), one for each place (to 24 points)
/// their middles are at.
fn parts(nodes: &[(NodeId, Node)]) -> Vec<Part> {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN);
    let windows = windows_of(nodes);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (id, node) in nodes {
        let Some(bounds) = node.bounds() else {
            continue;
        };
        let rect = egui::Rect::from_min_max(
            egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
            egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
        );
        let at = rect.center();
        if rect.width() < 100.0 || rect.height() < 50.0 || !screen.contains(at) {
            continue;
        }
        if !seen.insert(((at.x / 24.0) as i32, (at.y / 24.0) as i32)) {
            continue;
        }
        let window = windows.get(id).map_or("", String::as_str);
        let label = node.label().unwrap_or("");
        out.push(Part {
            key: format!(
                "{window}|part|{:?}|{label} @{},{}",
                node.role(),
                (at.x / 32.0) as i32,
                (at.y / 32.0) as i32
            ),
            label: format!("{:?} {label} at {:.0},{:.0}", node.role(), at.x, at.y),
            at,
        });
    }
    out
}

fn key_event(key: egui::Key, modifiers: egui::Modifiers, pressed: bool) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    }
}

/// A key pressed and let go with `modifiers`.
fn press(key: egui::Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
    vec![
        key_event(key, modifiers, true),
        key_event(key, modifiers, false),
    ]
}

fn wheel(delta: egui::Vec2, modifiers: egui::Modifiers) -> Vec<egui::Event> {
    vec![egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers,
    }]
}

/// What the sweep presses over each part of the window: the keys of lists, canvases and fields, typing, the wheel.
/// (`all`: else a few of them: Delete, an arrow, Enter, Escape, typing, the wheel, the wheel with Ctrl.)
fn part_inputs(at: egui::Pos2, all: bool) -> Vec<(String, Vec<egui::Event>, egui::Modifiers)> {
    use egui::{Key, Modifiers};
    let none = Modifiers::NONE;
    let shift = Modifiers::SHIFT;
    let command = Modifiers::COMMAND;
    let alt = Modifiers::ALT;
    let mut out: Vec<(String, Vec<egui::Event>, Modifiers)> = Vec::new();
    let name = |modifiers: Modifiers, key: Key| {
        let mut name = String::new();
        for (held, text) in [
            (modifiers.command, "Ctrl+"),
            (modifiers.shift, "Shift+"),
            (modifiers.alt, "Alt+"),
        ] {
            if held {
                name.push_str(text);
            }
        }
        name.push_str(key.name());
        name
    };
    for (key, modifiers) in [
        (Key::Delete, none),
        (Key::Backspace, none),
        (Key::ArrowLeft, none),
        (Key::ArrowRight, none),
        (Key::ArrowUp, none),
        (Key::ArrowDown, none),
        (Key::ArrowLeft, shift),
        (Key::ArrowRight, shift),
        (Key::ArrowUp, shift),
        (Key::ArrowDown, shift),
        (Key::Home, none),
        (Key::End, none),
        (Key::PageUp, none),
        (Key::PageDown, none),
        (Key::Enter, none),
        (Key::Space, none),
        (Key::Tab, none),
        (Key::Tab, shift),
        (Key::A, command),
        (Key::C, command),
        (Key::X, command),
        (Key::V, command),
        (Key::Escape, none),
    ] {
        out.push((name(modifiers, key), press(key, modifiers), modifiers));
    }
    out.push((
        "typing".to_owned(),
        vec![egui::Event::Text("a1".to_owned())],
        none,
    ));
    for (name, delta, modifiers) in [
        ("wheel up", egui::vec2(0.0, 120.0), none),
        ("wheel down", egui::vec2(0.0, -120.0), none),
        ("wheel sideways", egui::vec2(0.0, -120.0), shift),
        ("wheel with Ctrl", egui::vec2(0.0, 120.0), command),
        ("wheel with Ctrl back", egui::vec2(0.0, -120.0), command),
        ("wheel with Alt", egui::vec2(0.0, 120.0), alt),
    ] {
        let mut events = vec![egui::Event::PointerMoved(at)];
        events.extend(wheel(delta, modifiers));
        out.push((name.to_owned(), events, modifiers));
    }
    if !all {
        const FEW: [&str; 7] = [
            "Delete",
            "Right",
            "Enter",
            "Escape",
            "typing",
            "wheel down",
            "wheel with Ctrl",
        ];
        out.retain(|(name, _, _)| FEW.contains(&name.as_str()));
    }
    out
}

/// The keys pressed with the pointer in the middle of the window: each action's shortcut (as the keyboard sends
/// it), the letters and digits alone (tools, the remote's keys), the function keys.
fn window_inputs() -> Vec<(String, Vec<egui::Event>, egui::Modifiers)> {
    use crate::actions::Trigger;
    use egui::{Key, Modifiers};
    let mut out = Vec::new();
    for action in Action::ALL {
        match action.trigger() {
            Some(Trigger::Key(shortcut)) => out.push((
                format!("{action:?} shortcut"),
                press(shortcut.logical_key, shortcut.modifiers),
                shortcut.modifiers,
            )),
            Some(Trigger::Text(text)) => out.push((
                format!("{action:?} shortcut"),
                vec![egui::Event::Text(text.to_owned())],
                Modifiers::NONE,
            )),
            Some(Trigger::KeypadShifted(text)) => out.push((
                format!("{action:?} shortcut"),
                vec![egui::Event::Text(text.to_owned())],
                Modifiers::SHIFT,
            )),
            None => {}
        }
    }
    let alone = [
        Key::A,
        Key::B,
        Key::C,
        Key::D,
        Key::E,
        Key::F,
        Key::G,
        Key::H,
        Key::I,
        Key::J,
        Key::K,
        Key::L,
        Key::M,
        Key::N,
        Key::O,
        Key::P,
        Key::Q,
        Key::R,
        Key::S,
        Key::T,
        Key::U,
        Key::V,
        Key::W,
        Key::X,
        Key::Y,
        Key::Z,
        Key::Num0,
        Key::Num1,
        Key::Num2,
        Key::Num5,
        Key::Num9,
        Key::F1,
        Key::F2,
        Key::F3,
        Key::F4,
        Key::F5,
        Key::F6,
        Key::F7,
        Key::F8,
        Key::F9,
        Key::F10,
        Key::F11,
        Key::F12,
        Key::Comma,
        Key::Period,
        Key::OpenBracket,
        Key::CloseBracket,
        Key::Plus,
        Key::Minus,
        Key::Equals,
    ];
    for key in alone {
        out.push((
            format!("{key:?}"),
            press(key, Modifiers::NONE),
            Modifiers::NONE,
        ));
    }
    out
}

/// How the sweep answers a dialog: No to a question, its own files (of the dialog's kinds) to an open dialog, and a
/// file or folder in its folder to the others when `files` (else Cancel).
fn answer(request: &Request, files: bool, dir: &Path, all: &[PathBuf]) -> Answer {
    match request {
        Request::Message(_) => Answer::Message(MessageResult::No),
        Request::File(dialog) if !files && !matches!(dialog.kind, Kind::Open { .. }) => {
            Answer::Cancelled
        }
        Request::File(dialog) => match dialog.kind {
            Kind::Folder => Answer::Paths(vec![dir.to_path_buf()]),
            Kind::Save => Answer::Saved {
                path: dir.join(format!(
                    "saved.{}",
                    dialog
                        .filters
                        .first()
                        .and_then(|filter| filter.extensions.first())
                        .map_or("bin", String::as_str)
                )),
                filter: None,
            },
            Kind::Open { .. } => {
                let wanted: Vec<String> = dialog
                    .filters
                    .iter()
                    .flat_map(|filter| filter.extensions.iter().map(|ext| ext.to_lowercase()))
                    .collect();
                let fits: Vec<PathBuf> = all
                    .iter()
                    .filter(|path| {
                        wanted.is_empty()
                            || path
                                .extension()
                                .and_then(|ext| ext.to_str())
                                .is_some_and(|ext| wanted.contains(&ext.to_lowercase()))
                    })
                    .cloned()
                    .collect();
                if fits.is_empty() {
                    Answer::Cancelled
                } else {
                    Answer::Paths(fits)
                }
            }
        },
    }
}

/// The texts painted (what they say, where they are seen: inside the clip rectangle).
fn shape_texts(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<(String, egui::Rect)>) {
    match shape {
        egui::Shape::Text(text) => {
            let rect = text.visual_bounding_rect().intersect(clip);
            if rect.is_positive() {
                out.push((text.galley.text().to_owned(), rect));
            }
        }
        egui::Shape::Vec(shapes) => shapes
            .iter()
            .for_each(|shape| shape_texts(shape, clip, out)),
        // M6.619: the egui fork's paint chunks (a quarter of a pass's texts were in them, never seen by the sweep):
        // their shapes moved by the chunk's transform and clipped by its rectangle.
        egui::Shape::PaintChunk(shapes) => {
            for clipped in shapes.iter() {
                let mut inner = Vec::new();
                shape_texts(&clipped.shape, egui::Rect::EVERYTHING, &mut inner);
                for (text, rect) in inner {
                    let rect = (clipped.transform_after_tessellation * rect)
                        .intersect(clipped.clip_rect)
                        .intersect(clip);
                    if rect.is_positive() {
                        out.push((text, rect));
                    }
                }
            }
        }
        _ => {}
    }
}

/// The small shapes painted (3 to 24 points across: ports, handles, icons), where they are seen.
fn shape_marks(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<egui::Rect>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes
            .iter()
            .for_each(|shape| shape_marks(shape, clip, out)),
        // M6.619: inside the fork's paint chunks too (see `shape_texts`).
        egui::Shape::PaintChunk(shapes) => {
            for clipped in shapes.iter() {
                let mut inner = Vec::new();
                shape_marks(&clipped.shape, egui::Rect::EVERYTHING, &mut inner);
                let seen = clipped.clip_rect.intersect(clip);
                out.extend(
                    inner
                        .into_iter()
                        .map(|rect| clipped.transform_after_tessellation * rect)
                        .filter(|rect| seen.contains(rect.center())),
                );
            }
        }
        egui::Shape::Text(_) | egui::Shape::Noop => {}
        shape => {
            let rect = shape.visual_bounding_rect();
            let size = rect.size();
            if rect.is_finite()
                && (3.0..=24.0).contains(&size.x)
                && (3.0..=24.0).contains(&size.y)
                && clip.contains(rect.center())
            {
                out.push(rect);
            }
        }
    }
}

/// The window (its label) each node is in, "" for the main window; with the panel (a tab's page) it is on, after a
/// "/" (M6.612: two panels of one dock show their menus' buttons in the same place).
fn windows_of(nodes: &[(NodeId, Node)]) -> BTreeMap<NodeId, String> {
    let by_id: BTreeMap<NodeId, &Node> = nodes.iter().map(|(id, node)| (*id, node)).collect();
    let mut parent: BTreeMap<NodeId, NodeId> = BTreeMap::new();
    for (id, node) in nodes {
        for child in node.children() {
            let _ = parent.insert(*child, *id);
        }
    }
    let window_of = |mut id: NodeId| -> String {
        let mut steps = 0;
        let mut panel = None;
        while let Some(up) = parent.get(&id) {
            if let Some(node) = by_id.get(up) {
                match node.role() {
                    Role::Window | Role::Dialog => {
                        let window = node.label().unwrap_or("window").to_owned();
                        return panel.map_or(window.clone(), |panel| format!("{window}/{panel}"));
                    }
                    Role::TabPanel if panel.is_none() => {
                        panel = Some(node.label().unwrap_or("panel").trim().to_owned());
                    }
                    _ => {}
                }
            }
            id = *up;
            steps += 1;
            if steps > 200 {
                break;
            }
        }
        panel.map_or_else(String::new, |panel| format!("/{panel}"))
    };
    nodes.iter().map(|(id, _)| (*id, window_of(*id))).collect()
}

/// The nodes that take a click or the keyboard's focus (enabled, on the screen), in the tree's order, keyed by
/// role, label and window.
fn controls(nodes: &[(NodeId, Node)]) -> Vec<(Control, egui::Rect)> {
    let windows = windows_of(nodes);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN);
    let mut out = Vec::new();
    for (id, node) in nodes {
        let clickable = node.supports_action(Act::Click);
        if node.is_disabled() || !(clickable || node.supports_action(Act::Focus)) {
            continue;
        }
        let Some(bounds) = node.bounds() else {
            continue;
        };
        let rect = egui::Rect::from_min_max(
            egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
            egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
        );
        let at = rect.center();
        if !screen.contains(at) || rect.width() < 1.0 || rect.height() < 1.0 {
            continue;
        }
        let label = node
            .label()
            .or_else(|| node.value())
            .unwrap_or("")
            .to_owned();
        let role = node.role();
        // Unnamed controls are told apart by where they are (to 16 points).
        let place = if label.is_empty() {
            format!(" @{},{}", (at.x / 16.0) as i32, (at.y / 16.0) as i32)
        } else {
            String::new()
        };
        out.push((
            Control {
                key: format!(
                    "{}|{role:?}|{label}{place}",
                    windows.get(id).map_or("", String::as_str)
                ),
                label: if label.is_empty() {
                    format!("{role:?}{place}")
                } else {
                    label
                },
                at,
                text: matches!(
                    role,
                    Role::TextInput | Role::MultilineTextInput | Role::SpinButton
                ),
                clickable,
                gesture: Gesture::Click,
            },
            rect,
        ));
    }
    // M6.612: controls of the same name in one window (each panel's menu button, each link's ▶) are told apart by
    // where they are too: else only the first one was ever pressed.
    let mut counts: HashMap<String, usize> = HashMap::new();
    for (control, _) in &out {
        *counts.entry(control.key.clone()).or_default() += 1;
    }
    for (control, _) in &mut out {
        if counts.get(&control.key).is_some_and(|count| *count > 1) {
            let _ = write!(
                control.key,
                " @{},{}",
                (control.at.x / 16.0) as i32,
                (control.at.y / 16.0) as i32
            );
        }
    }
    out
}

fn button(at: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: at,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn click(at: egui::Pos2, which: egui::PointerButton) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(at),
        button(at, which, true),
        button(at, which, false),
    ]
}

fn double_click(at: egui::Pos2) -> Vec<egui::Event> {
    let mut events = click(at, egui::PointerButton::Primary);
    events.push(button(at, egui::PointerButton::Primary, true));
    events.push(button(at, egui::PointerButton::Primary, false));
    events
}

/// Labels of controls that close what they are in: clicked last.
fn closes(label: &str) -> bool {
    const CLOSING: &[&str] = &[
        "OK",
        "Cancel",
        "Close",
        "Done",
        "Apply",
        "Yes",
        "No",
        "Save",
        "Don't Save",
        "Discard",
        "Quit",
        "Exit",
        "×",
        "✕",
        "キャンセル",
        "閉じる",
        "はい",
        "いいえ",
        "保存",
        "保存しない",
        "破棄",
        "適用",
        "完了",
        "終了",
    ];
    // (Escape pressed over a part closes what is open too, and so does a tab's close button, "Close  Main".)
    let label = label.trim();
    CLOSING.contains(&label)
        || label.ends_with("(Escape)")
        || label.starts_with("Close ")
        || label.starts_with("閉じる")
}

/// What the sweep found, and how far it went.
#[derive(Default)]
struct Report {
    problems: BTreeMap<String, String>,
    runs: usize,
    passes: usize,
    clicks: usize,
    /// The gestures done of each kind: clicks, double clicks, keys and the wheel, drags, right clicks.
    done: [usize; 5],
}

impl Report {
    fn problem(&mut self, what: &str, path: &[String]) {
        let _ = self
            .problems
            .entry(what.to_owned())
            .or_insert_with(|| path.join(" ▸ "));
    }
}

/// The sweep's state across runs: the controls clicked so far.
struct Sweep {
    /// The kind of selection (the watchdog's name for this sweep).
    name: String,
    /// The window's gestures since it was made: the selection, the action, each gesture's name (a problem's file).
    history: Vec<String>,
    /// The settings the window started with: the runs of a process share them (the language one of them chose).
    settings: Option<Vec<u8>>,
    depth: Depth,
    dir: PathBuf,
    clicked: HashSet<String>,
    report: Report,
    deadline: Instant,
}

/// M6.696: with `DISCCRAFT_SWEEP_TIMES=<file>`, each pass of at least `DISCCRAFT_SWEEP_TIMES_MS` (else 100) ms is
/// written to the end of that file as a line: the milliseconds, the sweep's name and the gestures that led there
/// (tab-separated): to find the passes that are slow without being a problem.
fn record_pass_time(name: &str, took: Duration, path: &[String]) {
    static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let Some(file) = std::env::var_os("DISCCRAFT_SWEEP_TIMES") else {
        return;
    };
    let least = std::env::var("DISCCRAFT_SWEEP_TIMES_MS")
        .ok()
        .and_then(|ms| ms.parse::<u64>().ok())
        .unwrap_or(100);
    let ms = took.as_millis();
    if ms < u128::from(least) {
        return;
    }
    let line = format!("{ms}\t{name}\t{}\n", path.join(" ▸ "));
    let _guard = WRITE.lock();
    if let Ok(mut out) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
    {
        use std::io::Write as _;
        let _ = out.write_all(line.as_bytes());
    }
}

/// M6.697: with `DISCCRAFT_SWEEP_UNDO=<file>`, each action or gesture that left more than one undo step is written to
/// the end of that file as a line: the steps, the sweep's name, the steps' labels and the gestures that led there
/// (tab-separated): one thing the user did should be one Edit ▸ Undo.
fn record_undo_steps(name: &str, world: &World, before: usize, path: &[String]) {
    static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let Some(file) = std::env::var_os("DISCCRAFT_SWEEP_UNDO") else {
        return;
    };
    let labels = world.app.session.undo_labels();
    let Some(added) = labels.get(before.min(labels.len())..) else {
        return;
    };
    if added.len() < 2 {
        return;
    }
    let line = format!(
        "{}\t{name}\t{}\t{}\n",
        added.len(),
        added.join(" + "),
        path.join(" ▸ ")
    );
    let _guard = WRITE.lock();
    if let Ok(mut out) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
    {
        use std::io::Write as _;
        let _ = out.write_all(line.as_bytes());
    }
}

/// A pass slower than this is a problem (the window would stop answering for that long):
/// `DISCCRAFT_SWEEP_SLOW_SECS`, else 10 s (`cargo xtask coverage` allows more, its build is slower).
fn slow_pass() -> Duration {
    Duration::from_secs(
        std::env::var("DISCCRAFT_SWEEP_SLOW_SECS")
            .ok()
            .and_then(|secs| secs.parse().ok())
            .unwrap_or(10),
    )
}

/// A pass that has not ended in this long is a freeze: the watchdog stops the tests with how it was reached.
const FROZEN_PASS: Duration = Duration::from_secs(180);

/// The pass each sweep is in: when it started and how it was reached.
static IN_PASS: std::sync::Mutex<BTreeMap<String, (Instant, String)>> =
    std::sync::Mutex::new(BTreeMap::new());

/// Starts the watchdog (once): a pass that does not end is reported and the process stopped, as a test cannot be
/// stopped from outside its thread.
fn start_watchdog() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("ui-sweep-watchdog".to_owned())
            .spawn(|| {
                loop {
                    std::thread::sleep(Duration::from_secs(1));
                    let frozen = IN_PASS.lock().ok().and_then(|passes| {
                        passes
                            .iter()
                            .find(|(_, (since, _))| since.elapsed() > FROZEN_PASS)
                            .map(|(name, (_, path))| format!("{name}: {path}"))
                    });
                    if let Some(frozen) = frozen {
                        eprintln!(
                            "UI sweep: a pass has not ended in {} s (the window froze): {frozen}",
                            FROZEN_PASS.as_secs()
                        );
                        std::process::exit(101);
                    }
                }
            });
    });
}

/// The file the settings of this process's windows are kept in.
fn settings_file() -> Option<PathBuf> {
    crate::workspace::settings_dir().map(|dir| dir.join("config.toml"))
}

impl Sweep {
    /// One run: a new window with `pick` selected and `action` run, then clicks on what it shows; `base` is what
    /// the window shows with nothing run (its controls are clicked once per selection).
    fn run(&mut self, pick: Pick, action: Option<Action>, base: &HashSet<String>) -> Option<Seen> {
        self.settings = settings_file().and_then(|file| std::fs::read(file).ok());
        let mut world = World::new(&self.dir, self.depth, pick);
        self.report.runs += 1;
        world.select(pick);
        let mut path = vec![
            format!("{pick:?}"),
            action.map_or("(nothing run)".to_owned(), |a| format!("{a:?}")),
        ];
        self.history.clone_from(&path);
        let steps_before = world.app.session.undo_depth();
        let mut seen = self.pass(
            &mut world,
            Vec::new(),
            egui::Modifiers::NONE,
            action,
            &path,
            true,
        )?;
        for _ in 0..2 {
            seen = self.pass(
                &mut world,
                Vec::new(),
                egui::Modifiers::NONE,
                None,
                &path,
                true,
            )?;
        }
        record_undo_steps(&self.name, &world, steps_before, &path);
        // The window's own controls once per selection (all of them in the run with nothing run), the ones an action
        // opened once for that action.
        let root = path[1].clone();
        let scope = |control: &Control| {
            if action.is_none() || base.contains(&control.key) {
                format!("{pick:?}/{}", control.key)
            } else {
                format!("{pick:?}/{root}/{}", control.key)
            }
        };
        // An action's run leaves the window's own drags and canvases to the window's test.
        let nothing = HashSet::new();
        let skip = if action.is_some() { base } else { &nothing };
        // The actions that bring a panel forward (Window ▸ …) get more: its canvas's items, drags and keys.
        let budget = match action {
            None => usize::MAX,
            Some(action) if format!("{action:?}").starts_with("Window") => self.depth.panel_clicks,
            Some(_) => self.depth.clicks,
        };
        let mut clicks = 0;
        // In the run with nothing run: the gestures since the last of the window's own.
        let mut since_base = 0;
        // What the window showed before the last gesture: what it shows now and did not then is what the gesture
        // opened (a menu's items, a dialog), done first.
        let mut before: HashSet<String> = HashSet::new();
        while clicks < budget && Instant::now() < self.deadline {
            // Enough of what the window's last gesture opened: closed, back to the window's own gestures.
            let limited = action.is_none() && since_base >= self.depth.opened;
            if limited && since_base == self.depth.opened {
                since_base += 1;
                for _ in 0..2 {
                    let none = egui::Modifiers::NONE;
                    let _ = self.pass(
                        &mut world,
                        press(egui::Key::Escape, none),
                        none,
                        None,
                        &path,
                        false,
                    )?;
                }
                seen = self.pass(
                    &mut world,
                    Vec::new(),
                    egui::Modifiers::NONE,
                    None,
                    &path,
                    true,
                )?;
            }
            // What the action (or the last click) opened comes first, the closing buttons last; the drags and the
            // items on canvases when the rest has been done.
            let clicked = &self.clicked;
            let next = |seen: &Seen| {
                let mut fresh: Vec<&Control> = seen
                    .controls
                    .iter()
                    .filter(|control| !clicked.contains(&scope(control)))
                    .filter(|control| !limited || base.contains(&control.key))
                    .collect();
                fresh.sort_by_key(|control| {
                    (
                        base.contains(&control.key),
                        before.contains(&control.key),
                        control.tier(),
                    )
                });
                fresh.first().map(|control| (*control).clone())
            };
            let mut chosen = next(&seen);
            // The drags and the items on canvases go before the keys and what closes: looked for when no click is
            // left.
            if !seen.full && chosen.as_ref().is_none_or(|control| control.tier() >= 2) {
                world.more(&mut seen, skip);
                chosen = next(&seen);
            }
            let Some(control) = chosen else {
                break;
            };
            let _ = self.clicked.insert(scope(&control));
            clicks += 1;
            self.report.clicks += 1;
            self.report.done[usize::from(control.gesture.rank())] += 1;
            if action.is_none() && base.contains(&control.key) {
                // Each of the window's own gestures starts from the window: the path too.
                since_base = 0;
                path.truncate(2);
            } else {
                since_base += 1;
            }
            path.push(control.label.clone());
            self.history.push(control.label.clone());
            if std::env::var_os("DISCCRAFT_SWEEP_TRACE").is_some() {
                eprintln!("{}: {}", self.name, path.join(" ▸ "));
            }
            before = seen
                .controls
                .iter()
                .map(|shown| shown.key.clone())
                .collect();
            let steps_before = world.app.session.undo_depth();
            seen = self.perform(&mut world, &control, &mut path)?;
            record_undo_steps(&self.name, &world, steps_before, &path);
            // Back to the window when what is open has nothing left to do (Escape closes it).
            let done = |seen: &Seen, clicked: &HashSet<String>| {
                let mut open = seen
                    .controls
                    .iter()
                    .filter(|control| !base.contains(&control.key))
                    .peekable();
                open.peek().is_some() && open.all(|control| clicked.contains(&scope(control)))
            };
            if action.is_some() && done(&seen, &self.clicked) && !seen.full {
                world.more(&mut seen, skip);
            }
            if action.is_some() && done(&seen, &self.clicked) {
                seen = self.pass(
                    &mut world,
                    press(egui::Key::Escape, egui::Modifiers::NONE),
                    egui::Modifiers::NONE,
                    None,
                    &path,
                    true,
                )?;
            }
        }
        Some(seen)
    }

    /// Does `control`'s gesture in `world` (`path`: how it was reached): what the window shows after it.
    fn perform(
        &mut self,
        world: &mut World,
        control: &Control,
        path: &mut Vec<String>,
    ) -> Option<Seen> {
        let none = egui::Modifiers::NONE;
        let at = control.at;
        let (primary, secondary) = (egui::PointerButton::Primary, egui::PointerButton::Secondary);
        let steps: Vec<(Vec<egui::Event>, egui::Modifiers)> = match &control.gesture {
            Gesture::Click => {
                let mut events = click(at, primary);
                if control.text && self.depth.typing {
                    events.extend(press(egui::Key::A, egui::Modifiers::COMMAND));
                    events.push(egui::Event::Text("-1".to_owned()));
                    events.extend(press(egui::Key::Enter, none));
                }
                vec![(events, none)]
            }
            Gesture::RightClick => vec![(click(at, secondary), none)],
            Gesture::DoubleClick => vec![(double_click(at), none)],
            Gesture::Input { events, modifiers } => {
                let mut all = vec![egui::Event::PointerMoved(at)];
                all.extend(events.iter().cloned());
                vec![(all, *modifiers)]
            }
            Gesture::KeyDrag { key, to } => {
                let mut steps = vec![(
                    {
                        let mut events = vec![egui::Event::PointerMoved(at)];
                        events.extend(press(*key, none));
                        events
                    },
                    none,
                )];
                steps.push((
                    vec![egui::Event::PointerMoved(at), button(at, primary, true)],
                    none,
                ));
                if *to != at {
                    steps.push((vec![egui::Event::PointerMoved(at.lerp(*to, 0.5))], none));
                    steps.push((vec![egui::Event::PointerMoved(*to)], none));
                }
                steps.push((vec![button(*to, primary, false)], none));
                steps
            }
            // Pressed, moved past egui's distance for a click, then the rest of the way, and let go.
            Gesture::Drag { to } => vec![
                (
                    vec![egui::Event::PointerMoved(at), button(at, primary, true)],
                    none,
                ),
                (vec![egui::Event::PointerMoved(at.lerp(*to, 0.5))], none),
                (vec![egui::Event::PointerMoved(*to)], none),
                (vec![button(*to, primary, false)], none),
            ],
        };
        for (events, modifiers) in steps {
            let _ = self.pass(world, events, modifiers, None, path, false)?;
        }
        let mut seen = self.pass(world, Vec::new(), none, None, path, true)?;
        if matches!(control.gesture, Gesture::Click) && self.depth.right_clicks && !control.text {
            path.push(format!("{} (right click)", control.label));
            let _ = self.pass(world, click(at, secondary), none, None, path, false)?;
            seen = self.pass(world, Vec::new(), none, None, path, true)?;
            let _ = path.pop();
        }
        Some(seen)
    }

    /// A pass of `world`; a panic, a clash or a job that stopped is noted with how it was reached.
    fn pass(
        &mut self,
        world: &mut World,
        events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
        action: Option<Action>,
        path: &[String],
        look: bool,
    ) -> Option<Seen> {
        self.report.passes += 1;
        let started = Instant::now();
        if let Ok(mut passes) = IN_PASS.lock() {
            let _ = passes.insert(self.name.clone(), (started, path.join(" ▸ ")));
        }
        let result = world.pass(events, modifiers, action, look);
        if let Ok(mut passes) = IN_PASS.lock() {
            let _ = passes.remove(&self.name);
        }
        let took = started.elapsed();
        record_pass_time(&self.name, took, path);
        if took > slow_pass() {
            self.note(
                &format!(
                    "a pass took {:.0} s ({})",
                    took.as_secs_f64(),
                    path.last().map_or("", String::as_str)
                ),
                path,
            );
        }
        match result {
            Ok(seen) => {
                for clash in &seen.clashes {
                    // The id differs from run to run: the place is in the path.
                    let what = clash.split(" ID ").next().unwrap_or(clash);
                    self.note(
                        &format!("{what} ID ({})", path.last().map_or("", String::as_str)),
                        path,
                    );
                }
                let status = world.app.status.to_lowercase();
                if status.contains("unexpectedly") || status.contains("panicked") {
                    self.note(&format!("status: {}", world.app.status), path);
                }
                Some(seen)
            }
            Err(panic) => {
                self.note(&format!("panic: {panic}"), path);
                None
            }
        }
    }
}

impl Sweep {
    /// Notes a problem (once for each kind) with how it was reached, and writes the window's whole history to a file
    /// in the temporary folder that `DISCCRAFT_SWEEP_REPLAY` replays ([`ui_sweep_replay`]), and the settings it started
    /// with (`.toml`) and the problem (`.problem`) beside it.
    fn note(&mut self, what: &str, path: &[String]) {
        if self.report.problems.contains_key(what) {
            return;
        }
        // (The process's number in the name: two runs at once, such as a deep sweep and the gate's, keep their own.)
        let folder = std::env::temp_dir().join("disccraft-sweep-problems");
        let file = folder.join(format!(
            "{}-{}-{}.txt",
            self.name.replace([',', ' ', '/'], "_"),
            std::process::id(),
            self.report.problems.len() + 1
        ));
        let written = std::fs::create_dir_all(&folder)
            .and_then(|()| std::fs::write(&file, self.history.join("\n")))
            .is_ok();
        if let Some(settings) = &self.settings {
            let _ = std::fs::write(file.with_extension("toml"), settings);
        }
        // What it is, to read before the other windows of a long run are done.
        let _ = std::fs::write(
            file.with_extension("problem"),
            format!("{what}\n{}\n", path.join(" ▸ ")),
        );
        let mut text = path.join(" ▸ ");
        if written {
            let _ = write!(
                text,
                "\n    (to see it again: DISCCRAFT_SWEEP_REPLAY={})",
                file.display()
            );
        }
        let _ = self.report.problems.insert(what.to_owned(), text);
    }

    /// The controls the window shows with `pick` selected and nothing run.
    fn base(&mut self, pick: Pick) -> HashSet<String> {
        let mut world = World::new(&self.dir, self.depth, pick);
        world.select(pick);
        let path = vec![format!("{pick:?}"), "(the window)".to_owned()];
        let mut seen = None;
        for _ in 0..3 {
            seen = self.pass(
                &mut world,
                Vec::new(),
                egui::Modifiers::NONE,
                None,
                &path,
                true,
            );
        }
        seen.map(|mut seen| {
            world.more(&mut seen, &HashSet::new());
            seen.controls
                .into_iter()
                .map(|control| control.key)
                .collect()
        })
        .unwrap_or_default()
    }
}

/// Which part of a selection's sweep a test does (the parts run side by side).
#[derive(Clone, Copy, Debug)]
enum Share {
    /// The window's own gestures (and a little of what each opens).
    Window,
    /// Every second action of [`Action::ALL`] from the `n`th (0 or 1) and what each shows (the window's own
    /// gestures taken as done). (Alternate ones: the actions that bring a panel forward, which take longer, are
    /// together at the end of the list.)
    Actions(usize),
}

/// The actions at even places, those at odd ones.
const FIRST_HALF: Share = Share::Actions(0);
const SECOND_HALF: Share = Share::Actions(1);

/// A share of the sweep with `pick` selected: the window's own gestures, or actions (those whose name has
/// `DISCCRAFT_SWEEP_ONLY` in it, when it is set) and what each shows.
fn sweep(pick: Pick, share: Share) {
    install_panic_note();
    let _sandbox = Sandbox::open();
    let depth = Depth::from_env();
    let only = std::env::var("DISCCRAFT_SWEEP_ONLY").ok();
    let name = match share {
        Share::Window => format!("{pick:?}, the window"),
        Share::Actions(n) => format!("{pick:?}, actions {} of 2", n + 1),
    };
    let dir = std::env::temp_dir().join(format!(
        "disccraft-sweep-{}-{pick:?}-{}",
        std::process::id(),
        match share {
            Share::Window => 0,
            Share::Actions(n) => n + 1,
        }
    ));
    let started = Instant::now();
    // `DISCCRAFT_SWEEP_LIMIT_SECS` (`cargo xtask coverage`: its build is slower), else 10 minutes (a busy machine
    // takes twice as long as a quiet one), 3 hours deep.
    let limit = std::env::var("DISCCRAFT_SWEEP_LIMIT_SECS")
        .ok()
        .and_then(|secs| secs.parse().ok())
        .map_or(
            if depth.clicks == usize::MAX {
                Duration::from_secs(3 * 3600)
            } else {
                Duration::from_secs(600)
            },
            Duration::from_secs,
        );
    start_watchdog();
    let mut sweep = Sweep {
        name: name.clone(),
        history: Vec::new(),
        settings: None,
        depth,
        dir: dir.clone(),
        clicked: HashSet::new(),
        report: Report::default(),
        deadline: started + limit,
    };
    let base = sweep.base(pick);
    match share {
        Share::Window if only.is_none() => {
            // The window's own gestures, in a new window while some are left that the last one did (a gesture such
            // as New Project takes the rest off the screen; a panic stops a run).
            let left = |sweep: &Sweep| {
                base.iter()
                    .filter(|key| !sweep.clicked.contains(&format!("{pick:?}/{key}")))
                    .count()
            };
            let mut before = usize::MAX;
            for _ in 0..depth.window_runs {
                let _ = sweep.run(pick, None, &base);
                let now = left(&sweep);
                if now == 0 || now >= before {
                    break;
                }
                before = now;
            }
            if Instant::now() >= sweep.deadline {
                sweep.report.problem(
                    "the sweep ran out of time",
                    &[format!("{pick:?}"), "(the window)".to_owned()],
                );
            }
        }
        Share::Window => {}
        Share::Actions(n) => {
            // The window's own gestures are the window share's.
            sweep
                .clicked
                .extend(base.iter().map(|key| format!("{pick:?}/{key}")));
            for action in Action::ALL.into_iter().skip(n).step_by(2) {
                if Instant::now() >= sweep.deadline {
                    sweep.report.problem(
                        "the sweep ran out of time",
                        &[format!("{pick:?}"), format!("{action:?}")],
                    );
                    break;
                }
                if only
                    .as_deref()
                    .is_some_and(|only| !format!("{action:?}").contains(only))
                {
                    continue;
                }
                // M6.621: an action that does the same whatever part of the menu is selected runs with the button
                // selected only (quick; deep: with each). Edit Menu in PhotoCraft writes the viewer's menu as a PSD:
                // three of those at once took 10 to 13 s on the gate's machine (PhotoCraft#19880).
                if depth.clicks != usize::MAX
                    && matches!(pick, Pick::MenuText | Pick::MenuGraphic)
                    && action == Action::EditMenuInPhotoCraft
                {
                    continue;
                }
                let _ = sweep.run(pick, Some(action), &base);
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    let report = &sweep.report;
    let mut text = format!(
        "UI sweep ({name}): {} gestures in the window, {} runs, {} passes, {} gestures ({} clicks, {} double \
         clicks, {} keys and turns of the wheel, {} drags, {} right clicks) in {:.0} s; kept from happening: {:?}\n",
        base.len(),
        report.runs,
        report.passes,
        report.clicks,
        report.done[0],
        report.done[1],
        report.done[2],
        report.done[3],
        report.done[4],
        started.elapsed().as_secs_f64(),
        Sandbox::noted()
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>(),
    );
    for (what, path) in &report.problems {
        let _ = writeln!(text, "- {what}\n    {path}");
    }
    println!("{text}");
    assert!(report.problems.is_empty(), "{text}");
}

/// The sweep's tests: for each kind of selection, the window's own gestures and the two halves of the actions.
macro_rules! sweeps {
    ($($name:ident: $pick:expr, $share:expr;)*) => {
        $(
            #[test]
            fn $name() {
                sweep($pick, $share);
            }
        )*
    };
}

// M6.603 / M6.606: no panic, no widget id used twice, no job stopped unexpectedly, no pass slow or frozen.
sweeps! {
    ui_sweep_nothing_selected_window: Pick::Nothing, Share::Window;
    ui_sweep_nothing_selected_actions_1: Pick::Nothing, FIRST_HALF;
    ui_sweep_nothing_selected_actions_2: Pick::Nothing, SECOND_HALF;
    ui_sweep_asset_selected_window: Pick::Asset, Share::Window;
    ui_sweep_asset_selected_actions_1: Pick::Asset, FIRST_HALF;
    ui_sweep_asset_selected_actions_2: Pick::Asset, SECOND_HALF;
    ui_sweep_timeline_selected_window: Pick::Timeline, Share::Window;
    ui_sweep_timeline_selected_actions_1: Pick::Timeline, FIRST_HALF;
    ui_sweep_timeline_selected_actions_2: Pick::Timeline, SECOND_HALF;
    ui_sweep_menu_selected_window: Pick::Menu, Share::Window;
    ui_sweep_menu_selected_actions_1: Pick::Menu, FIRST_HALF;
    ui_sweep_menu_selected_actions_2: Pick::Menu, SECOND_HALF;
    ui_sweep_psd_menu_selected_window: Pick::PsdMenu, Share::Window;
    ui_sweep_psd_menu_selected_actions_1: Pick::PsdMenu, FIRST_HALF;
    ui_sweep_psd_menu_selected_actions_2: Pick::PsdMenu, SECOND_HALF;
    ui_sweep_menu_text_selected_window: Pick::MenuText, Share::Window;
    ui_sweep_menu_text_selected_actions_1: Pick::MenuText, FIRST_HALF;
    ui_sweep_menu_text_selected_actions_2: Pick::MenuText, SECOND_HALF;
    ui_sweep_menu_graphic_selected_window: Pick::MenuGraphic, Share::Window;
    ui_sweep_menu_graphic_selected_actions_1: Pick::MenuGraphic, FIRST_HALF;
    ui_sweep_menu_graphic_selected_actions_2: Pick::MenuGraphic, SECOND_HALF;
    ui_sweep_slideshow_selected_window: Pick::Slideshow, Share::Window;
    ui_sweep_slideshow_selected_actions_1: Pick::Slideshow, FIRST_HALF;
    ui_sweep_slideshow_selected_actions_2: Pick::Slideshow, SECOND_HALF;
    ui_sweep_playlist_selected_window: Pick::Playlist, Share::Window;
    ui_sweep_playlist_selected_actions_1: Pick::Playlist, FIRST_HALF;
    ui_sweep_playlist_selected_actions_2: Pick::Playlist, SECOND_HALF;
    ui_sweep_chapter_playlist_selected_window: Pick::ChapterPlaylist, Share::Window;
    ui_sweep_chapter_playlist_selected_actions_1: Pick::ChapterPlaylist, FIRST_HALF;
    ui_sweep_chapter_playlist_selected_actions_2: Pick::ChapterPlaylist, SECOND_HALF;
}

/// The sweep's project, its main menu chosen, in an app of its own (files in `dir`) for other tests of the window.
pub(crate) fn filled(dir: &Path) -> (egui::Context, DiscCraftApp) {
    let mut world = World::new(dir, Depth::from_env(), Pick::Menu);
    world.select(Pick::Menu);
    (world.ctx, world.app)
}

/// M6.606: the sweep's project opens the project preview (unless the empty timeline is in it): the preview's code is
/// in the sweep. (A chapter playlist with no entries and a timeline with no video had kept it shut.)
#[test]
fn the_sweeps_project_opens_the_preview() {
    install_panic_note();
    let _sandbox = Sandbox::open();
    let dir = std::env::temp_dir().join(format!("disccraft-sweep-{}-preview", std::process::id()));
    for (pick, opens) in [(Pick::Timeline, true), (Pick::Nothing, false)] {
        let mut world = World::new(&dir, Depth::from_env(), pick);
        world.select(pick);
        let none = egui::Modifiers::NONE;
        let shown = world.pass(Vec::new(), none, Some(Action::Preview), true);
        assert!(shown.is_ok(), "{:?}", shown.err());
        for _ in 0..2 {
            let shown = world.pass(Vec::new(), none, None, true);
            assert!(shown.is_ok(), "{:?}", shown.err());
        }
        assert_eq!(
            world.app.project_preview.is_some(),
            opens,
            "{pick:?}: {}",
            world.app.status
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// M6.614: with the PSD's menu selected, the Layers panel lists the PSD's layer tree (its groups, the hidden layer, the
/// button sets, the page's `(#)` group) and a click on the page's group shows that page; with the main menu, its page's
/// `(#)` row: the sweep reaches both.
#[test]
fn the_sweeps_menus_list_their_layers_and_pages() {
    install_panic_note();
    let _sandbox = Sandbox::open();
    let dir = std::env::temp_dir().join(format!("disccraft-sweep-{}-layers", std::process::id()));
    let none = egui::Modifiers::NONE;
    let texts = |world: &mut World, events: Vec<egui::Event>| -> Vec<(String, egui::Rect)> {
        let shown = world.pass(events, none, None, true);
        assert!(shown.is_ok(), "{:?}", shown.err());
        let shown = world.pass(Vec::new(), none, None, true);
        shown.map(|seen| seen.texts).unwrap_or_default()
    };
    let mut world = World::new(&dir, Depth::from_env(), Pick::PsdMenu);
    world.select(Pick::PsdMenu);
    world.app.show_panel(crate::workspace::Panel::Layers);
    let seen = texts(&mut world, Vec::new());
    for name in [
        "(#) Episodes",
        "(+) Play",
        "(+) Next",
        "Decor",
        "Hidden",
        "Background",
    ] {
        assert!(
            seen.iter().any(|(text, _)| text == name),
            "{name} not in the Layers panel: {:?}",
            seen.iter().map(|(text, _)| text).collect::<Vec<_>>()
        );
    }
    let page = seen
        .iter()
        .find(|(text, _)| text == "(#) Episodes")
        .map(|(_, rect)| rect.center())
        .unwrap();
    let _ = texts(&mut world, click(page, egui::PointerButton::Primary));
    let pages = world
        .app
        .session
        .project
        .menu_pages(world.ids.psd_menu.unwrap());
    assert_eq!(pages.len(), 2);
    assert_eq!(world.app.selection, Selection::Menu(pages[1]));
    let mut world = World::new(&dir, Depth::from_env(), Pick::Menu);
    world.select(Pick::Menu);
    world.app.show_panel(crate::workspace::Panel::Layers);
    let seen = texts(&mut world, Vec::new());
    assert!(
        seen.iter().any(|(text, _)| text.starts_with("(#) ")),
        "no page row: {:?}",
        seen.iter().map(|(text, _)| text).collect::<Vec<_>>()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// M6.623: the project preview's picture full screen on the first display (Encore's preview on another monitor):
/// drawn in a window of its own (inside the test's, headless), the remote's keys still the preview's; Escape brings
/// the picture back into the preview's window. Skipped on a machine with no display.
#[test]
fn the_preview_goes_full_screen_and_escape_brings_it_back() {
    install_panic_note();
    let _sandbox = Sandbox::open();
    if disccraft_platform::displays().is_empty() {
        return;
    }
    // M6.634: a folder that goes when the test ends, failed or not.
    let dir = disccraft_test_support::TempDir::new("sweep-fullscreen").unwrap();
    let mut world = World::new(&dir, Depth::from_env(), Pick::Timeline);
    world.select(Pick::Timeline);
    let none = egui::Modifiers::NONE;
    let shown = world.pass(Vec::new(), none, Some(Action::Preview), true);
    assert!(shown.is_ok(), "{:?}", shown.err());
    world
        .app
        .project_preview
        .as_mut()
        .unwrap()
        .set_fullscreen(Some(1));
    for _ in 0..3 {
        let shown = world.pass(Vec::new(), none, None, true);
        assert!(shown.is_ok(), "{:?}", shown.err());
    }
    assert!(
        world
            .app
            .project_preview
            .as_ref()
            .unwrap()
            .fullscreen()
            .is_some()
    );
    let shown = world.pass(press(egui::Key::Escape, none), none, None, true);
    assert!(shown.is_ok(), "{:?}", shown.err());
    // M6.634: a few passes, as for going full screen (one was not always enough when the machine was busy).
    let back = |world: &World| {
        world
            .app
            .project_preview
            .as_ref()
            .is_none_or(|open| open.fullscreen().is_none())
    };
    for _ in 0..5 {
        if back(&world) {
            break;
        }
        let _ = world.pass(Vec::new(), none, None, true);
    }
    assert!(
        back(&world),
        "Escape brings the picture back (or ends the preview)"
    );
}

/// M6.617: the selections of the main menu's text and picture hold through the window's passes (the sweeps of those
/// selections start from them).
#[test]
fn the_sweeps_text_and_picture_selections_hold() {
    install_panic_note();
    let _sandbox = Sandbox::open();
    let dir = std::env::temp_dir().join(format!("disccraft-sweep-{}-parts", std::process::id()));
    let none = egui::Modifiers::NONE;
    for pick in [Pick::MenuText, Pick::MenuGraphic] {
        let mut world = World::new(&dir, Depth::from_env(), pick);
        world.select(pick);
        for _ in 0..3 {
            let shown = world.pass(Vec::new(), none, None, true);
            assert!(shown.is_ok(), "{:?}", shown.err());
        }
        let menu = world.ids.menu;
        let held = match pick {
            Pick::MenuText => world.app.selected_menu_text(menu),
            _ => world.app.selected_menu_graphic(menu),
        };
        assert_eq!(held, Some(0), "{pick:?}");
        assert!(world.app.selected_buttons.is_empty(), "{pick:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// M6.609: replays a window's history the sweep wrote with a problem (`DISCCRAFT_SWEEP_REPLAY=<file>`: the selection,
/// the action or "(nothing run)", then a gesture's name a line; `DISCCRAFT_SWEEP=deep` when the sweep was deep), and
/// prints how long each gesture's passes took: to see the problem again in a window of its own. Does nothing without
/// the variable.
#[test]
fn ui_sweep_replay() {
    let Some(file) = std::env::var_os("DISCCRAFT_SWEEP_REPLAY") else {
        return;
    };
    install_panic_note();
    let _sandbox = Sandbox::open();
    let text = std::fs::read_to_string(&file).unwrap();
    let mut lines = text.lines();
    let pick_name = lines.next().unwrap_or_default();
    let pick = [
        Pick::Nothing,
        Pick::Asset,
        Pick::Timeline,
        Pick::Menu,
        Pick::PsdMenu,
        Pick::MenuText,
        Pick::MenuGraphic,
        Pick::Slideshow,
        Pick::Playlist,
        Pick::ChapterPlaylist,
    ]
    .into_iter()
    .find(|pick| format!("{pick:?}") == pick_name)
    .unwrap_or_else(|| panic!("no selection {pick_name:?}"));
    let action_name = lines.next().unwrap_or_default();
    let action = Action::ALL
        .into_iter()
        .find(|action| format!("{action:?}") == action_name);
    let depth = Depth::from_env();
    let dir = std::env::temp_dir().join(format!("disccraft-sweep-replay-{}", std::process::id()));
    let mut sweep = Sweep {
        name: "replay".to_owned(),
        history: Vec::new(),
        settings: None,
        depth,
        dir: dir.clone(),
        clicked: HashSet::new(),
        report: Report::default(),
        deadline: Instant::now() + Duration::from_secs(3600),
    };
    if let Some(to) = settings_file()
        && let Ok(settings) = std::fs::read(Path::new(&file).with_extension("toml"))
    {
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(&to, settings).unwrap();
    }
    let mut world = World::new(&dir, depth, pick);
    world.select(pick);
    let mut path = vec![pick_name.to_owned(), action_name.to_owned()];
    let none = egui::Modifiers::NONE;
    let mut seen = sweep.pass(&mut world, Vec::new(), none, action, &path, true);
    for _ in 0..2 {
        seen = sweep.pass(&mut world, Vec::new(), none, None, &path, true);
    }
    for (step, label) in lines.enumerate() {
        let Some(mut shown) = seen.take() else {
            println!("the window stopped (a panic) before step {step}");
            break;
        };
        let find = |shown: &Seen| {
            shown
                .controls
                .iter()
                .find(|control| control.label == label)
                .cloned()
        };
        let mut control = find(&shown);
        if control.is_none() {
            world.more(&mut shown, &HashSet::new());
            control = find(&shown);
        }
        let Some(control) = control else {
            println!("step {step}: {label:?} is not in the window, which shows:");
            for control in &shown.controls {
                println!("    {}", control.label);
            }
            break;
        };
        path.push(label.to_owned());
        let started = Instant::now();
        seen = sweep.perform(&mut world, &control, &mut path);
        let took = started.elapsed().as_secs_f64();
        if took > 0.5 {
            println!("step {step}: {took:.2} s  {label}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    for (what, path) in &sweep.report.problems {
        println!("- {what}\n    {path}");
    }
}

/// M6.610: the preview plays what the main menu's buttons link to: the real video (a title, when the tests'
/// fixtures are there) and the slideshow. (The sweep reached the preview's playback only by chance: Enter goes to
/// the preview only when nothing has the keyboard's focus.)
#[test]
fn the_preview_plays_a_title_and_a_slideshow() {
    install_panic_note();
    let _sandbox = Sandbox::open();
    let dir = std::env::temp_dir().join(format!("disccraft-sweep-{}-plays", std::process::id()));
    let mut world = World::new(&dir, Depth::from_env(), Pick::Timeline);
    let none = egui::Modifiers::NONE;
    let buttons = [world.ids.bars_button, Some(world.ids.photos_button)];
    for button in buttons.into_iter().flatten() {
        world
            .app
            .open_project_preview(json!({ "menu": 1, "button": button }));
        assert!(world.app.project_preview.is_some(), "{}", world.app.status);
        for _ in 0..2 {
            let shown = world.pass(Vec::new(), none, None, true);
            assert!(shown.is_ok(), "{:?}", shown.err());
        }
        world.app.send_remote(crate::monitor::RemoteKey::Enter);
        for _ in 0..8 {
            let shown = world.pass(Vec::new(), none, None, true);
            assert!(shown.is_ok(), "{:?}", shown.err());
        }
        assert!(
            world.app.preview.title.is_some(),
            "button {button}: {:?}",
            world.app.preview.label
        );
        assert!(world.app.preview_playback.is_some(), "button {button}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
