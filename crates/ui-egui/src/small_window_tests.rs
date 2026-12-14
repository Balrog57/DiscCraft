//! M6.1004: what a small window, a scaled display and long names leave of the panels: no text is cut at its side, no
//! control is out of reach, in both languages.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::app::Selection;
use crate::i18n::{Language, tl};
use crate::ui_test::Window;
use crate::workspace::Panel;
use std::sync::Arc;

/// A window of `size` points at `scale` with the sweep's project (something of everything), in the fonts DiscCraft is
/// drawn with.
fn filled(dir: &std::path::Path, language: Language, screen: (egui::Vec2, f32)) -> Window {
    let (ctx, mut app) = crate::sweep_tests::filled(dir);
    app.language = language;
    crate::fonts::install_fonts(&ctx);
    let mut window = Window::around(ctx, app, screen);
    let _ = window.settle();
    window
}

/// Both languages, each with a display's scale (125 % and 200 %). Japanese where the system surely has a font for it.
fn languages() -> impl Iterator<Item = (Language, f32)> {
    let japanese = cfg!(any(windows, target_os = "macos"));
    [(Language::En, 1.25), (Language::Ja, 2.0)]
        .into_iter()
        .filter(move |(language, _)| japanese || *language == Language::En)
}

/// One of each thing the property sheet shows.
fn everything(project: &disccraft_project::Project) -> Vec<Selection> {
    let mut all = vec![Selection::None];
    all.extend(project.assets.keys().next().map(|id| Selection::Asset(*id)));
    all.extend(
        project
            .timelines
            .keys()
            .next()
            .map(|id| Selection::Timeline(*id)),
    );
    all.extend(project.menus.keys().next().map(|id| Selection::Menu(*id)));
    all.extend(
        project
            .slideshows
            .keys()
            .next()
            .map(|id| Selection::Slideshow(*id)),
    );
    all.extend(
        project
            .playlists
            .keys()
            .next()
            .map(|id| Selection::Playlist(*id)),
    );
    all.extend(
        project
            .chapter_playlists
            .keys()
            .next()
            .map(|id| Selection::ChapterPlaylist(*id)),
    );
    all
}

/// 1024 x 600 points (a notebook, or 2048 x 1200 at 200 %): the sheets and the panels beside the viewers are whole. (In
/// the viewers a table or a canvas scrolls sideways.)
#[test]
fn the_panels_are_whole_in_a_small_window() {
    let dir = disccraft_test_support::TempDir::new("small-window").unwrap();
    let mut wrong = Vec::new();
    for (language, scale) in languages() {
        let mut window = filled(dir.path(), language, (egui::vec2(1024.0, 600.0), scale));
        window.app.disc.drives = Arc::new(crate::disc_writer_tests::MadeUp::default());
        window.app.show_panel(Panel::Build);
        let mut look = |window: &Window, what: &str| {
            for cut in &window.cut {
                // The right column, and the Build panel at the left.
                if cut.seen.left() > 798.0 || cut.seen.right() < 358.0 && cut.seen.top() < 385.0 {
                    // A path or a label too long for its place is whole under the pointer.
                    let long =
                        cut.text.contains(std::path::MAIN_SEPARATOR) || cut.text.ends_with(':');
                    if !(cut.dots && long) {
                        wrong.push(format!("{} {what}: {cut:?}", language.code()));
                    }
                }
            }
        };
        for selection in everything(&window.app.session.project) {
            window.app.select(selection);
            let _ = window.settle();
            window.app.show_panel(Panel::Properties);
            let _ = window.settle();
            look(&window, &format!("{selection:?}"));
        }
        for panel in [Panel::Character, Panel::Library, Panel::Styles] {
            window.app.show_panel(panel);
            let _ = window.settle();
            look(&window, &format!("{panel:?}"));
            if panel == Panel::Library {
                // Its list ends above the buttons under it.
                let over = window
                    .shown
                    .iter()
                    .find(|(_, at)| at.left() > 798.0 && at.bottom() > 546.0 && at.top() < 566.0);
                assert!(over.is_none(), "{over:?}");
            }
        }
        let browse = tl!("Browse…");
        assert!(window.shows(browse), "{browse}: {:?}", window.shown);
        // The Build panel for a disc, in place of a folder.
        window.app.disc.chosen = true;
        let _ = window.settle();
        look(&window, "a disc");
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// In a window 1600 wide the two tables of a chapter playlist and the buttons between them are whole (the last column,
/// where a chapter begins, was cut in Japanese, and "Remove" was "Rem…"), and so are the colors of a color set in the
/// property sheet (the third was out of sight).
#[test]
fn the_chapter_tables_and_the_color_sets_are_whole() {
    let dir = disccraft_test_support::TempDir::new("chapter-tables").unwrap();
    let size = egui::vec2(1600.0, 1000.0);
    let mut window = filled(dir.path(), Language::En, (size, 1.0));
    let project = &window.app.session.project;
    let id = *project.chapter_playlists.keys().next().unwrap();
    let show = *project.slideshows.keys().next().unwrap();
    for (language, _) in languages() {
        window.app.language = language;
        window.app.select(Selection::Slideshow(show));
        window.app.show_panel(Panel::Properties);
        let _ = window.settle();
        let _ = window.settle();
        // Each group takes two lines, not three: the fill and the stroke are beside each other.
        let wells = window.shown.iter().filter(|(text, at)| {
            text == "%" && at.left() > 1530.0 && (400.0..520.0).contains(&at.top())
        });
        assert!(wells.count() > 1, "{:?}", window.shown);
        let lost: Vec<_> = window
            .cut
            .iter()
            .filter(|cut| cut.seen.left() > 1247.0 && (90.0..520.0).contains(&cut.seen.top()))
            .collect();
        assert!(lost.is_empty(), "{} {lost:?}", language.code());
        window.app.select(Selection::ChapterPlaylist(id));
        let _ = window.settle();
        let _ = window.settle();
        let lost: Vec<_> = window
            .cut
            .iter()
            .filter(|cut| (562.0..1246.0).contains(&cut.seen.left()) && cut.seen.top() > 90.0)
            .filter(|cut| cut.seen.top() < 640.0)
            .collect();
        assert!(lost.is_empty(), "{} {lost:?}", language.code());
        // (A button with too little room shows a shorter text of its own.)
        assert!(window.shows(tl!("Remove")));
    }
}

/// A name as long as a camera or a download gives them takes nothing else's place: the other tabs, the length of a
/// slideshow's audio and its ×; a duration fits its column; a message too long for the status bar ends in "…".
#[test]
fn a_long_name_leaves_the_rest_in_sight() {
    let dir = disccraft_test_support::TempDir::new("long-names").unwrap();
    let size = egui::vec2(1600.0, 1000.0);
    let mut window = filled(dir.path(), Language::En, (size, 1.0));
    let long = "A very long name of the holiday film that a camera or a download gives 2026-12-14 (2) [1080p] final";
    let project = &mut window.app.session.project;
    for asset in project.assets.values_mut() {
        asset.name = long.repeat(2);
        asset.path = format!("{}/{long}.mp4", dir.path().display());
    }
    for menu in project.menus.values_mut() {
        menu.name = long.to_owned();
    }
    let all = everything(project);
    for selection in all {
        if matches!(
            selection,
            Selection::Timeline(_) | Selection::Menu(_) | Selection::Slideshow(_)
        ) {
            window.app.select(selection);
            let _ = window.settle();
        }
    }
    window.app.show_panel(Panel::Project);
    window.app.status = format!("{long} {long} {long}");
    let _ = window.settle();

    // The monitor says why it has no picture, the name in it or not.
    window.app.show_panel(Panel::Monitor);
    let _ = window.settle();
    let note = |text: &str| text.starts_with("The picture cannot be shown");
    assert!(window.shown.iter().any(|(text, _)| note(text)));
    assert!(!window.cut.iter().any(|cut| note(&cut.text)));
    window.app.show_panel(Panel::MenuViewer);
    let _ = window.settle();

    // The Metadata panel's button beside the file's name.
    let asset = *window.app.session.project.assets.keys().next().unwrap();
    window.app.select(Selection::Asset(asset));
    window.app.show_panel(Panel::Metadata);
    let _ = window.settle();
    assert!(window.shows("Reload"), "{:?}", window.shown);
    assert!(!window.cut.iter().any(|cut| cut.text == "Reload"));

    // The viewers' tabs, beside the menu's.
    for tab in ["Monitor", "Flowchart"] {
        let found = window
            .shown
            .iter()
            .any(|(text, at)| text == tab && at.top() < 90.0 && at.width() > 20.0);
        assert!(found, "{tab}: {:?}", window.shown);
    }
    // The slideshow's options. (Beside them are the Layers, below.)
    let lost: Vec<_> = window
        .cut
        .iter()
        .filter(|cut| cut.seen.top() > 640.0 && cut.seen.top() < 970.0)
        .filter(|cut| cut.seen.left() < 1247.0)
        // (The slide's name ends in its tile.)
        .filter(|cut| !(cut.dots && cut.seen.right() < 140.0))
        .collect();
    assert!(lost.is_empty(), "{lost:?}");
    // The Project panel's durations.
    let short = window.shown.iter().find(|(text, _)| {
        text.contains("...") && text.starts_with("00;00") && !text.starts_with("00;00...")
    });
    assert!(short.is_none(), "{short:?}");
    let status = window.cut.iter().find(|cut| cut.seen.top() > 970.0);
    assert!(status.is_some_and(|cut| cut.dots), "{status:?}");

    // M6.1060: the names in the Layers panel are shortened (they ran out of it).
    let menus = &window.app.session.project.menus;
    let with_image = menus.values().find(|menu| !menu.graphics.is_empty());
    let menu = with_image.unwrap().id;
    window.app.select(Selection::Menu(menu));
    window.app.show_panel(Panel::Layers);
    let _ = window.settle();
    let named = |(text, _): &&(String, egui::Rect)| text.starts_with("Image: ");
    let name = window.shown.iter().find(named).unwrap();
    assert!(
        name.0.contains("...") && name.0.ends_with("final"),
        "{name:?}"
    );
    let cut = window.cut.iter().find(|cut| cut.text == name.0);
    assert!(cut.is_none(), "{cut:?}");
}

/// A row that runs out of a sheet (a long text in one line) does not take the fields under it along.
#[test]
fn a_field_ends_with_its_sheet() {
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    let mut field = 0.0;
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        ui.set_max_width(300.0);
        crate::properties::begin_sheet(ui);
        let _ = ui.allocate_space(egui::vec2(500.0, 20.0));
        let _ = ui.horizontal(|ui| field = crate::properties::field_width(ui, 0.0));
    });
    output.textures_delta.clear();
    assert!((200.0..=300.0).contains(&field), "{field}");
}
