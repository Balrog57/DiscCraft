//! Projects put together at random (titles, slideshows, menus, playlists, chapter playlists, end actions, overrides)
//! are played on the simulated DVD player and on a small model of what their properties say, with the same random
//! remote: both must be at the same place after every key.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_project::{DiscKind, PlaylistItem, Project, Tick};
use disccraft_test_support::TempDir;
use disccraft_vm::{Key, Location, Vm, VmError};
use std::path::Path;

mod navigation_model;
use navigation_model::{At, Dice, Viewer, described, random_project};

/// Where the player is, in the project's terms.
fn place(project: &Project, nav: &disccraft_nav::CompiledNav, location: Location) -> At {
    match location {
        Location::Stopped => At::Stopped,
        Location::Menu { pgcn, button } => {
            let index = usize::from(pgcn) - 1;
            At::Menu(*project.menus.keys().nth(index).expect("a menu"), button)
        }
        Location::Title { title, chapter } => {
            let timeline = nav.titles.iter().find(|found| found.title == title);
            let show = nav.slideshows.iter().find(|found| found.title == title);
            let list = nav
                .chapter_playlists
                .iter()
                .find(|found| found.title == title);
            let item = timeline
                .map(|found| PlaylistItem::Timeline(found.timeline))
                .or(show.map(|found| PlaylistItem::Slideshow(found.slideshow)))
                .or(list.map(|found| PlaylistItem::ChapterPlaylist(found.chapter_playlist)));
            At::Title(item.expect("a title"), chapter)
        }
        Location::VtsMenu { .. } => panic!("a title set's menu"),
    }
}

/// Plays the project of `seed` with a random remote; what went wrong, if anything.
fn play(dir: &Path, seed: u64) -> Result<(), String> {
    let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let files = (dir.join("clip.m2v"), dir.join("slide.png"));
    let step = Tick(254_016_000_000 * 10);
    let project = random_project(DiscKind::Dvd, (&files.0, &files.1), step, &mut dice);
    let model = disccraft_dvd::preview_model(&project).map_err(|error| format!("{error}"))?;
    let nav = disccraft_nav::compile(&project).map_err(|error| format!("{error}"))?;
    let mut viewer = Viewer::start(&project);
    let mut keys = vec!["start".to_string()];
    let mut vm = match Vm::start(&model) {
        Ok(vm) => vm,
        Err(VmError::Loop) if viewer.steps > 100 => return Ok(()),
        Err(error) => return Err(format!("start: {error}")),
    };
    for _ in 0..40 {
        let at = place(&project, &nav, *vm.location());
        if at != viewer.at {
            return Err(format!(
                "{}: the player is at {at:?}, the project says {:?}\n{}",
                keys.join(", "),
                viewer.at,
                described(&project)
            ));
        }
        viewer.steps = 0;
        let (key, done) = match at {
            At::Stopped => break,
            At::Menu(..) => match dice.below(8) {
                0 => (
                    "times out",
                    vm.time_out_menu().map(|_| viewer.menu_times_out()),
                ),
                1 => ("Title", vm.title_key().map(|_| viewer.title_key())),
                2..=4 => {
                    let key = [Key::Up, Key::Down][dice.below(2)];
                    let done = vm.press(key).map(|location| {
                        // Where the arrows lead is the routes', not tried here.
                        let button = match location {
                            Location::Menu { button, .. } => *button,
                            _ => 0,
                        };
                        if let At::Menu(_, selected) = &mut viewer.at {
                            *selected = button;
                        }
                    });
                    ("arrow", done)
                }
                _ => ("Enter", vm.press(Key::Enter).map(|_| viewer.enter())),
            },
            At::Title(..) => match dice.below(6) {
                0 => ("Title", vm.title_key().map(|_| viewer.title_key())),
                1 | 2 => ("Menu", vm.menu_key().map(|_| viewer.menu_key())),
                _ => ("ends", vm.finish_title().map(|_| viewer.title_ends())),
            },
        };
        keys.push(key.to_string());
        match done {
            Ok(()) => {}
            Err(VmError::Loop) if viewer.steps > 100 => break,
            Err(error) => return Err(format!("{}: {error}", keys.join(", "))),
        }
    }
    Ok(())
}

#[test]
fn random_projects_play_as_their_properties_say() {
    let dir = TempDir::new("random-navigation").unwrap();
    std::fs::write(dir.path().join("clip.m2v"), b"not read").unwrap();
    std::fs::write(dir.path().join("slide.png"), b"not read").unwrap();
    let count = std::env::var("DISCCRAFT_NAV_SEEDS")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(400);
    let failed: Vec<(u64, String)> = (1..=count)
        .filter_map(|seed| play(dir.path(), seed).err().map(|error| (seed, error)))
        .collect();
    for (seed, error) in failed.iter().take(6) {
        eprintln!("seed {seed}: {error}");
    }
    assert!(
        failed.is_empty(),
        "{} of {count} projects play otherwise",
        failed.len()
    );
}
