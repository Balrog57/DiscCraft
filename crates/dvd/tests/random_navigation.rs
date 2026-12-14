//! Projects put together at random (titles, slideshows, menus, playlists, chapter playlists, end actions, overrides)
//! are played on the simulated DVD player and on a small model of what their properties say, with the same random
//! remote: both must be at the same place after every key. And one project of so many menus, playlists and overrides that
//! their commands go over several program chains.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_project::{DiscKind, Link, PlaylistItem, Project, Rect, Tick};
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

/// M6.945: a program chain holds at most 128 commands. The hidden ones that find the last menu, the playlist that plays and
/// the override go on in further ones, and lead to the same places; a title with the most chapters, its playlist and
/// override checks and a parental level has no more either.
#[test]
fn a_disc_of_many_menus_playlists_and_overrides_keeps_to_128_commands_a_chain() {
    const MENUS: usize = 131;
    let dir = TempDir::new("many-menus").unwrap();
    let clip = dir.path().join("clip.m2v");
    std::fs::write(&clip, b"not read").unwrap();
    let mut project = Project::default();
    project.settings.kind = DiscKind::Dvd;
    let video = project.add_asset(&clip).unwrap();
    let titles = [(); 2].map(|()| project.add_timeline(video, None).unwrap());
    for id in titles {
        for chapter in 1..99 {
            let _ = project
                .add_chapter(id, Tick(254_016_000_000 * chapter), None)
                .unwrap();
        }
        let found = project.timeline_mut(id).unwrap();
        found.menu_remote = Link::LastMenu;
        found.end_action = Link::LastMenu;
        found.parental_level = Some(5);
        found.parental_alternative = Link::LastMenu;
    }
    let menus = [(); MENUS].map(|()| project.add_menu(None).unwrap());
    for (index, menu) in menus.iter().enumerate() {
        let playlist = project.add_playlist(None).unwrap();
        for title in titles {
            let _ = project
                .add_playlist_entry(playlist, PlaylistItem::Timeline(title), None)
                .unwrap();
        }
        project.playlists.get_mut(&playlist).unwrap().end_action = Link::LastMenu;
        project.menu_mut(*menu).unwrap().buttons.clear();
        let title = |chapter| Link::Timeline {
            id: titles[0],
            chapter,
        };
        let links = [title(98), Link::Playlist { id: playlist }, title(0)];
        for (row, link) in links.into_iter().enumerate() {
            let rect = Rect {
                x: 100,
                y: [60, 160, 260][row],
                w: 200,
                h: 60,
            };
            let _ = project
                .add_button(*menu, format!("{row}"), Some(rect), link)
                .unwrap();
        }
        // (Five further: every menu comes up once.)
        project.menu_mut(*menu).unwrap().buttons[2].override_link = Some(Link::Menu {
            id: menus[(index + 5) % MENUS],
            button: None,
        });
    }
    project.settings.first_play = Link::Menu {
        id: menus[0],
        button: None,
    };

    let nav = disccraft_nav::compile(&project).unwrap();
    let model = disccraft_dvd::preview_model(&project).unwrap();
    assert_eq!(
        disccraft_nav::MAX_PGC_COMMANDS,
        disccraft_ifo::MAX_PGC_COMMANDS
    );
    let most = |lists: &mut dyn Iterator<Item = usize>| lists.max().unwrap();
    let of_menus = most(&mut model.vmgm.iter().map(|pgc| pgc.pre.len() + pgc.post.len()));
    let of_titles = most(
        &mut model
            .titles
            .iter()
            .map(|pgc| pgc.pre.len() + pgc.post.len()),
    );
    assert_eq!((of_menus, of_titles <= 128), (128, true), "{of_titles}");

    let mut viewer = Viewer::start(&project);
    let mut vm = Vm::start(&model).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    let step = |viewer: &mut Viewer<'_>, vm: &mut Vm<'_>, keys: &[&str]| {
        for key in keys {
            match *key {
                "enter" => {
                    vm.press(Key::Enter).unwrap();
                    viewer.enter();
                }
                "down" => {
                    vm.press(Key::Down).unwrap();
                    if let At::Menu(_, button) = &mut viewer.at {
                        *button += 1;
                    }
                }
                "menu" => {
                    vm.menu_key().unwrap();
                    viewer.menu_key();
                }
                _ => {
                    vm.finish_title().unwrap();
                    viewer.title_ends();
                }
            }
            viewer.steps = 0;
            assert_eq!(place(&project, &nav, *vm.location()), viewer.at, "{key}");
        }
    };
    for _ in 0..MENUS {
        if let At::Menu(menu, _) = viewer.at {
            seen.insert(menu);
        }
        step(&mut viewer, &mut vm, &["enter", "menu"]);
        step(
            &mut viewer,
            &mut vm,
            &["down", "enter", "ends", "menu", "down", "enter"],
        );
        step(
            &mut viewer,
            &mut vm,
            &["menu", "down", "enter", "ends", "ends"],
        );
        step(&mut viewer, &mut vm, &["down", "down", "enter", "ends"]);
    }
    assert_eq!(seen.len(), MENUS);
}
