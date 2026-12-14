//! M6.995: the menus and subtitles of damaged projects and files are drawn in a short time and a sensible amount of
//! memory. One wrong number (a content box 65,535 pixels high, whose text is half of that) or a text of megabytes made
//! DiscCraft ask for more memory than the computer has, and end, as soon as the project was opened.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use disccraft_menu::subtitle::{cue_overflows, render_cue};
use disccraft_menu::{RenderedMenu, button_routes, render_menu};
use disccraft_project::{Link, Menu, MenuText, Project, RouteOptions};
use disccraft_test_support::hostile::timed;
use serde_json::{Value, json};

/// A project with a menu of one button and one text.
fn project() -> (Project, Menu) {
    let mut project = Project::default();
    let id = project.add_menu(None).unwrap();
    project
        .add_button(id, "Play".to_owned(), None, Link::Stop)
        .unwrap();
    let mut menu = project.menu(id).unwrap().clone();
    let text: MenuText =
        serde_json::from_value(json!({"text": "One\nTwo", "x": 80, "y": 60})).unwrap();
    menu.texts.push(text);
    (project, menu)
}

/// The menu as a project file holds it with `value` at `place`.
fn damaged(menu: &Menu, place: &str, value: &Value) -> Menu {
    let mut file = serde_json::to_value(menu).unwrap();
    let (holder, name) = place.rsplit_once('/').unwrap();
    file.pointer_mut(holder).unwrap()[name] = value.clone();
    serde_json::from_value(file).unwrap_or_else(|e| panic!("{place} {value}: {e}"))
}

/// Draws the menu, in a limited time.
fn drawn(what: &str, project: &Project, menu: &Menu) -> RenderedMenu {
    let mut rendered = None;
    timed(what, &[], &mut |_, _| {
        rendered = Some(render_menu(project, menu).unwrap())
    });
    rendered.unwrap()
}

#[test]
fn a_menu_with_one_wrong_number_is_drawn() {
    let (project, menu) = project();
    let sound = drawn("the sound menu", &project, &menu);
    for (place, values) in [
        ("/buttons/0/rect/w", &[json!(65_535), json!(0)] as &[Value]),
        ("/buttons/0/rect/h", &[json!(65_535), json!(0)]),
        ("/buttons/0/rect/x", &[json!(65_535)]),
        (
            "/buttons/0/body",
            &[
                json!({"x": 0, "y": 0, "w": 300, "h": 65_535}),
                json!({"x": 0, "y": -32_768, "w": 65_535, "h": 32_767}),
            ],
        ),
        ("/texts/0/x", &[json!(65_535)]),
        ("/texts/0/size", &[json!(65_535), json!(0)]),
        (
            "/texts/0/format",
            &[
                json!({"leading": 32_767}),
                json!({"leading": -32_768}),
                json!({"tracking": 32_767}),
                json!({"baseline": 32_767}),
            ],
        ),
    ] {
        for value in values {
            let what = format!("{place} = {value}");
            let rendered = drawn(&what, &project, &damaged(&menu, place, value));
            assert_eq!(rendered.rgb.len(), sound.rgb.len(), "{what}");
        }
    }
}

/// The start of a text of a megabyte is drawn as the start of the text it was.
#[test]
fn a_menu_with_texts_of_a_megabyte_is_drawn() {
    let (project, menu) = project();
    for long in [
        "あいう ".repeat(80_000),
        "<b>a".repeat(250_000),
        "a\n".repeat(500_000),
    ] {
        for place in ["/buttons/0/label", "/texts/0/text"] {
            let what = format!(
                "{place} is {:?}...",
                long.chars().take(6).collect::<String>()
            );
            drawn(&what, &project, &damaged(&menu, place, &json!(long)));
        }
    }
}

/// Far more than a menu can be given (64 texts, 64 pictures, 36 buttons).
#[test]
fn a_menu_with_thousands_of_items_is_drawn() {
    let (project, mut menu) = project();
    let glow = json!({"outerGlow": {"size": 8, "spread": 10, "color": [1, 2, 3], "opacity": 80}});
    menu.texts[0].effects = serde_json::from_value(glow.clone()).unwrap();
    let shape = json!({
        "rect": {"x": 300, "y": 200, "w": 80, "h": 80},
        "kind": {"shape": {"shape": "ellipse", "color": [200, 90, 0]}},
        "effects": glow,
    });
    menu.graphics = vec![serde_json::from_value(shape).unwrap(); 3_000];
    menu.texts = vec![menu.texts[0].clone(); 3_000];
    menu.buttons = vec![menu.buttons[0].clone(); 3_000];
    let drawn = drawn("3,000 texts, pictures and buttons", &project, &menu);
    assert_eq!(drawn.buttons.len(), 3_000);
}

/// M6.999: such a menu is not written as a PSD, with a layer for each item (3,000 texts took more than 6 GB); one
/// with as many as are drawn is.
#[test]
fn a_menu_with_too_many_items_is_not_written_as_a_psd() {
    let (project, mut menu) = project();
    let folder = disccraft_test_support::TempDir::new("psd-of-many").unwrap();
    let file = folder.path().join("menu.psd");
    let write = |menu: &Menu| disccraft_menu::export_menu_psd(&project, menu, None, &file);
    write(&menu).unwrap();
    assert!(file.is_file());
    std::fs::remove_file(&file).unwrap();

    menu.texts[0].text = "a".to_owned();
    menu.texts = vec![menu.texts[0].clone(); 257];
    let error = write(&menu).unwrap_err().to_string();
    assert!(
        error.contains(&menu.name) && error.contains("257 items"),
        "{error}"
    );
    assert!(!file.exists());
}

#[test]
fn a_menu_with_thousands_of_buttons_has_no_routes() {
    let (_, mut menu) = project();
    let button = menu.buttons.remove(0);
    for at in 0..3_000_u16 {
        let mut button = button.clone();
        (button.rect.x, button.rect.y) = (at % 60 * 12, at / 60 * 9);
        menu.buttons.push(button);
    }
    let mut routes = Vec::new();
    timed("3,000 buttons", &[], &mut |_, _| {
        routes = button_routes(&menu, &RouteOptions::default())
    });
    assert_eq!(routes, vec![(0, 0, 0, 0); 3_000]);
    // As many as a disc numbers have them.
    menu.buttons.truncate(36);
    let routes = button_routes(&menu, &RouteOptions::default());
    assert!(routes.iter().all(|route| *route != (0, 0, 0, 0)));
}

#[test]
fn a_subtitle_of_a_megabyte_is_drawn() {
    for long in [
        "word ".repeat(200_000),
        "あ".repeat(300_000),
        "a\n".repeat(500_000),
    ] {
        timed("a long subtitle", long.as_bytes(), &mut |_, _| {
            assert!(cue_overflows(&long, 720, 480));
            let drawn = render_cue(&long, 720, 480).unwrap();
            assert!(
                drawn.width <= 720 && drawn.height <= 480,
                "{} x {}",
                drawn.width,
                drawn.height
            );
        });
    }
}
