//! The DVD's test of the same name, on a Blu-ray: projects put together at random are built and played by the preview's
//! HDMV interpreter and by the model of what their properties say, with the same random remote. Skipped when ffmpeg
//! (which makes the video) is not available.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_bd::build_bdmv_with;
use disccraft_project::{DiscKind, Link, PlaylistItem, Project, Tick};
use disccraft_test_support::{TempDir, ffmpeg, fixtures};
use disccraft_vm::{BdLocation, BdVm, Key, load_bdmv};
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "../../dvd/tests/navigation_model/mod.rs"]
#[allow(dead_code)] // The remote's Menu key, which a Blu-ray does not have.
mod navigation_model;
use navigation_model::{At, Dice, Viewer, described, random_project};

/// A second.
const SECOND: i64 = 254_016_000_000;

/// Four seconds of MPEG-2 that goes on the disc as it is, and a picture.
fn files() -> Option<(PathBuf, PathBuf)> {
    let files = (
        fixtures().join("bd_random.m2v"),
        fixtures().join("bd_random.png"),
    );
    if files.0.is_file() && files.1.is_file() {
        return Some(files);
    }
    let ffmpeg = ffmpeg()?;
    std::fs::create_dir_all(fixtures()).unwrap();
    let run = |arguments: &str, out: &Path| {
        let done = Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .args(arguments.split(' '))
            .arg(out)
            .status()
            .unwrap();
        assert!(done.success(), "ffmpeg could not create the fixture");
    };
    run(
        "testsrc=size=720x480:rate=30000/1001 -t 4 -vf setdar=4/3 -c:v mpeg2video -b:v 1500k -maxrate 6M \
         -bufsize 1835k -g 15 -bf 0 -pix_fmt yuv420p -f mpeg2video",
        &files.0,
    );
    run("color=red:size=720x480 -frames:v 1", &files.1);
    Some(files)
}

/// Where the player is, in the project's terms: the playlists are numbered as the build writes them, the timelines, the
/// slideshows, the chapter playlists and the menus.
fn place(project: &Project, vm: &BdVm<'_>) -> At {
    let BdLocation::Playing { playlist, mark } = vm.state().location else {
        return At::Stopped;
    };
    if let Some((_, view)) = vm.menu() {
        let titles =
            project.timelines.len() + project.slideshows.len() + project.chapter_playlists.len();
        let index = usize::try_from(playlist).unwrap() - titles - 1;
        let menu = project.menus.keys().nth(index).expect("a menu");
        return At::Menu(*menu, u8::try_from(view.button + 1).unwrap());
    }
    let timelines = project
        .timelines
        .keys()
        .map(|id| PlaylistItem::Timeline(*id));
    let shows = project
        .slideshows
        .keys()
        .map(|id| PlaylistItem::Slideshow(*id));
    let lists = project
        .chapter_playlists
        .keys()
        .map(|id| PlaylistItem::ChapterPlaylist(*id));
    let item = timelines
        .chain(shows)
        .chain(lists)
        .nth(usize::try_from(playlist).unwrap() - 1)
        .expect("a title");
    At::Title(item, u16::try_from(mark + 1).unwrap())
}

/// Builds and plays the project of `seed` with a random remote; what went wrong, if anything.
fn play(dir: &Path, files: &(PathBuf, PathBuf), seed: u64) -> Result<(), String> {
    let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let project = random_project(
        DiscKind::BluRay,
        (&files.0, &files.1),
        Tick(SECOND),
        &mut dice,
    );
    let out = dir.join(format!("disc{seed}"));
    let _ = build_bdmv_with(&project, &out, &dir.join("cache"), &mut |_, _| {})
        .map_err(|error| format!("{error}\n{}", described(&project)))?;
    let disc = load_bdmv(&out).map_err(|error| format!("{error}"))?;
    std::fs::remove_dir_all(&out).unwrap();
    let mut viewer = Viewer::start(&project);
    let mut keys = vec!["start".to_string()];
    let mut vm = match BdVm::start(&disc) {
        Ok(vm) => vm,
        Err(_) if viewer.steps > 100 => return Ok(()),
        Err(error) => return Err(format!("start: {error}\n{}", described(&project))),
    };
    for _ in 0..40 {
        let at = place(&project, &vm);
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
            // Back to a title left before another one played: the player's affair.
            At::Menu(menu, button)
                if viewer.overtaken && {
                    let menu = &project.menus[&menu];
                    let pressed = &menu.buttons[usize::from(button) - 1];
                    menu.end_action == Link::Resume || pressed.link == Link::Resume
                } =>
            {
                break;
            }
            At::Menu(menu, _) => match dice.below(8) {
                // A menu that is shown for a time.
                0 if project.menus[&menu].duration_seconds.is_some() => {
                    ("times out", vm.finish().map(|()| viewer.menu_times_out()))
                }
                0..=3 => {
                    let key = [Key::Up, Key::Down][dice.below(2)];
                    let done = vm.press(key).map(|()| {
                        // Where the arrows lead is the routes', not tried here.
                        if let (Some((_, view)), At::Menu(_, selected)) =
                            (vm.menu(), &mut viewer.at)
                        {
                            *selected = u8::try_from(view.button + 1).unwrap();
                        }
                    });
                    ("arrow", done)
                }
                _ => ("Enter", vm.press(Key::Enter).map(|()| viewer.enter())),
            },
            At::Title(..) => match dice.below(3) {
                0 => ("Top Menu", vm.top_menu().map(|()| viewer.title_key())),
                _ => ("ends", vm.finish().map(|()| viewer.title_ends())),
            },
        };
        keys.push(key.to_string());
        match done {
            Ok(()) => {}
            Err(_) if viewer.steps > 100 => break,
            Err(error) => {
                return Err(format!(
                    "{}: {error}\n{}",
                    keys.join(", "),
                    described(&project)
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn random_projects_play_as_their_properties_say() {
    let Some(files) = files() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("random-navigation-bd").unwrap();
    let count = std::env::var("DISCCRAFT_NAV_SEEDS")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(40);
    let failed: Vec<(u64, String)> = (1..=count)
        .filter_map(|seed| {
            play(dir.path(), &files, seed)
                .err()
                .map(|error| (seed, error))
        })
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
