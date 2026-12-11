//! M6.693: a menu PSD is read once while its file stays as it is. PhotoCraft's reader starts some 30 threads for each
//! file (photocraft#19880): seconds on a busy machine, and Create Subpicture read the PSD twice each time.
//!
//! In a test binary of its own: the count of reads is the process's.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_engine::Session;
use disccraft_photo::{PsdLayer, document_reads, write_layered_psd};
use serde_json::json;
use std::path::Path;

/// A 720 x 480 menu with two buttons, each a bar of `colour`.
fn write_menu(path: &Path, colour: [u8; 4]) {
    let (w, h) = (720_usize, 480_usize);
    let bar = |top: usize| {
        let mut rgba = vec![0_u8; w * h * 4];
        for y in top..top + 40 {
            for x in 100..300 {
                let at = (y * w + x) * 4;
                rgba[at..at + 4].copy_from_slice(&colour);
            }
        }
        rgba
    };
    let button = |name: &str, top: usize| PsdLayer::Group {
        name: format!("(+) {name}"),
        id: None,
        children: vec![PsdLayer::Raster {
            name: "bar".to_owned(),
            rgba: bar(top),
            visible: true,
        }],
    };
    write_layered_psd(
        path,
        720,
        480,
        &[
            PsdLayer::Raster {
                name: "Background".to_owned(),
                rgba: [0, 0, 80, 255].repeat(w * h),
                visible: true,
            },
            button("Play", 200),
            button("Next", 300),
        ],
    )
    .unwrap();
}

/// Importing a menu reads its PSD once, Create Subpicture reads it no more while the file is unchanged, and once
/// again after the file is written again (as Edit in PhotoCraft does).
#[test]
fn a_menu_psd_is_read_once_per_change() {
    let dir = disccraft_test_support::TempDir::new("psd-reads").unwrap();
    let path = dir.path().join("menu.psd");
    write_menu(&path, [240, 200, 40, 255]);
    let reads = || document_reads().0;
    let mut session = Session::new();

    let before = reads();
    let imported = session
        .execute("menu.import", &json!({ "path": path.to_string_lossy() }))
        .unwrap();
    let menu = imported
        .get("menu")
        .and_then(serde_json::Value::as_u64)
        .unwrap();
    assert_eq!(reads() - before, 1, "importing the menu");

    let before = reads();
    for buttons in [json!([0]), json!([1]), json!([0, 1])] {
        let made = session
            .execute(
                "button.createSubpicture",
                &json!({ "menu": menu, "buttons": buttons }),
            )
            .unwrap();
        assert!(made.get("buttons").is_some(), "{made}");
    }
    assert_eq!(
        reads() - before,
        0,
        "Create Subpicture on the unchanged PSD"
    );

    // Written again, with another size and time: read once more, and what it says now.
    std::thread::sleep(std::time::Duration::from_millis(20));
    write_menu(&path, [10, 200, 240, 255]);
    let before = reads();
    for _ in 0..3 {
        session
            .execute(
                "button.createSubpicture",
                &json!({ "menu": menu, "buttons": [0] }),
            )
            .unwrap();
    }
    assert_eq!(
        reads() - before,
        1,
        "Create Subpicture after the PSD changed"
    );
}
