//! M6.697: one thing the user does in the window is one Edit ▸ Undo, however many commands it runs. Each test does
//! one gesture, then one undo brings the project back as it was before it (the saved form compared), and one redo
//! as it was after it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use craft_dialogs::{Answer, Request};
use std::path::PathBuf;

use crate::ui_test::Window;

/// The project as it would be saved.
fn saved(window: &Window) -> String {
    disccraft_project::to_json(&window.app.session.project).unwrap()
}

/// Does `gesture` in `window` and checks it is one undo step: one undo is the project before it, one redo the
/// project after it. Gives the label of the step.
fn one_step(window: &mut Window, gesture: impl FnOnce(&mut Window)) -> &'static str {
    let before = saved(window);
    let steps = window.app.session.undo_depth();
    gesture(window);
    let after = saved(window);
    assert_ne!(after, before, "the gesture changed the project");
    assert_eq!(
        window.app.session.undo_depth(),
        steps + 1,
        "one step: {:?}",
        window.app.session.undo_labels()
    );
    let label = window.app.session.undo_label().unwrap();
    window.app.undo();
    let _ = window.settle();
    assert_eq!(saved(window), before, "one undo takes it all back");
    window.app.redo();
    let _ = window.settle();
    assert_eq!(saved(window), after, "one redo does it all again");
    label
}

/// A window whose file dialogs answer with `paths`.
fn window_answering(paths: Vec<PathBuf>) -> Window {
    let mut window = Window::new();
    window.answer_dialogs(move |request: &Request| match request {
        Request::File(_) => Answer::Paths(paths.clone()),
        Request::Message(_) => Answer::Cancelled,
    });
    window
}

/// File ▸ Import ▸ Asset… with several files chosen: they come in as one step (each file was a step).
#[test]
fn files_imported_together_are_one_step() {
    let dir = disccraft_test_support::TempDir::new("undo-import").unwrap();
    let files = crate::sweep_tests::write_files(&dir, false);
    assert!(files.len() >= 3, "{files:?}");
    let mut window = window_answering(files.clone());
    let label = one_step(&mut window, |window| {
        window.app.import_assets();
        let _ = window.settle();
    });
    assert_eq!(label, "Import Asset");
    assert_eq!(window.app.session.project.assets.len(), files.len());
}

/// Files dropped on the window together come in as one step.
#[test]
fn files_dropped_together_are_one_step() {
    let dir = disccraft_test_support::TempDir::new("undo-drop").unwrap();
    let files = crate::sweep_tests::write_files(&dir, false);
    let mut window = Window::new();
    let _ = window.settle();
    let _ = one_step(&mut window, |window| {
        let _ = window.drop_files(&files);
    });
    assert!(window.app.session.project.assets.len() >= 2);
}

/// File ▸ Import ▸ Menu… makes the menu, and the Title button and First Play play it when they were not set: one
/// step (they were three). Saving and the autosave in between change nothing about it.
#[test]
fn a_menu_imported_with_what_it_sets_is_one_step() {
    let dir = disccraft_test_support::TempDir::new("undo-menu").unwrap();
    let psd = dir.join("Menu.psd");
    let side = |left: u32| {
        let mut rgba = vec![0_u8; 320 * 240 * 4];
        for y in 150..180 {
            for x in left..left + 60 {
                let at = ((y * 320 + x) * 4) as usize;
                rgba[at..at + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        rgba
    };
    disccraft_photo::write_layered_psd(
        &psd,
        320,
        240,
        &[
            disccraft_photo::PsdLayer::Raster {
                name: "Background".to_owned(),
                rgba: vec![40; 320 * 240 * 4],
                visible: true,
            },
            disccraft_photo::PsdLayer::Group {
                name: "(+) Play".to_owned(),
                id: None,
                children: vec![disccraft_photo::PsdLayer::Raster {
                    name: "Text".to_owned(),
                    rgba: side(30),
                    visible: true,
                }],
            },
        ],
    )
    .unwrap();
    let mut window = window_answering(vec![psd]);
    window
        .app
        .recovery
        .set_interval(Some(std::time::Duration::from_millis(1)));
    let _ = window.settle();
    let before = saved(&window);
    let label = one_step(&mut window, |window| {
        window
            .app
            .import_menu_file(crate::menu_commands::MenuImport::Menu);
        let _ = window.settle();
    });
    assert_eq!(window.app.session.project.menus.len(), 1);
    let menu = *window.app.session.project.menus.keys().next().unwrap();
    let plays = disccraft_project::Link::Menu {
        id: menu,
        button: None,
    };
    assert_eq!(window.app.session.project.settings.first_play, plays);
    assert_eq!(window.app.session.project.settings.title_remote, plays);
    assert!(label.contains("Menu"), "{label}");

    // Saved, and autosaved over some passes: the step is still one undo away from the project before it.
    let project = dir.join("Saved.dcproj");
    window.app.session.save(Some(&project)).unwrap();
    for _ in 0..3 {
        let _ = window.settle();
    }
    window.app.undo();
    let _ = window.settle();
    assert_eq!(saved(&window), before);
    assert!(window.app.session.dirty, "the undo is a change to save");
}
