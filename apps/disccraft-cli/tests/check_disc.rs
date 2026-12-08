//! M6.710: `disccraft-cli check-disc` on a small Blu-ray folder written with DiscCraft's own BDMV writers: it passes
//! (exit 0) and says what it checked; a chapter mark moved past its play item makes it fail (exit 1) and name the
//! playlist and the mark, as text and as JSON.

use std::error::Error;
use std::path::Path;
use std::process::Command;

use disccraft_bdmv::clpi::{ClipInfo, write_clpi};
use disccraft_bdmv::index::{IndexTable, IndexTitle, write_index};
use disccraft_bdmv::mobj::{MovieObject, NavCommand, write_movie_objects};
use disccraft_bdmv::mpls::{PlayItem, PlayList, PlayListMark, write_mpls};
use disccraft_test_support::TempDir;
use serde_json::Value;

/// 45 kHz.
const SECOND: u32 = 45_000;

/// One aligned unit of null transport packets: a stream file of 32 source packets.
fn null_stream() -> Vec<u8> {
    let mut packet = vec![0u8; 4];
    packet.extend([0x47, 0x1F, 0xFF, 0x10]);
    packet.resize(192, 0xFF);
    packet.repeat(32)
}

/// A playlist of one play item, clip 00000 from 0 to 2 s, with marks at `marks`.
fn playlist(marks: &[u32]) -> Result<Vec<u8>, Box<dyn Error>> {
    let playlist = PlayList {
        items: vec![PlayItem {
            clip: *b"00000",
            in_time: 0,
            out_time: 2 * SECOND,
            ..PlayItem::default()
        }],
        marks: marks
            .iter()
            .map(|time| PlayListMark {
                play_item: 0,
                time: *time,
            })
            .collect(),
        ..PlayList::default()
    };
    Ok(write_mpls(&playlist)?)
}

/// Writes `data` to `BDMV/<name>` and to its copy under `BDMV/BACKUP` (a stream file has none).
fn put(disc: &Path, name: &str, data: &[u8], backup: bool) -> Result<(), Box<dyn Error>> {
    let mut places = vec![disc.join("BDMV").join(name)];
    if backup {
        places.push(disc.join("BDMV").join("BACKUP").join(name));
    }
    for path in places {
        std::fs::create_dir_all(path.parent().ok_or("no folder")?)?;
        std::fs::write(path, data)?;
    }
    Ok(())
}

fn small_disc(disc: &Path) -> Result<(), Box<dyn Error>> {
    let index = IndexTable {
        first_playback: 0,
        top_menu: 1,
        titles: vec![IndexTitle {
            movie_object: 2,
            interactive: false,
        }],
        video_format: 1,
        frame_rate: 4,
    };
    put(disc, "index.bdmv", &write_index(&index)?, true)?;
    let object = |commands: Vec<NavCommand>| MovieObject {
        resume_intention: true,
        menu_call_mask: false,
        title_search_mask: false,
        commands,
    };
    let objects = [
        object(vec![NavCommand::jump_title(1)]),
        object(vec![NavCommand::play_pl(0)]),
        object(vec![
            NavCommand::play_pl_mark(0, 1),
            NavCommand::jump_title(0),
        ]),
    ];
    put(
        disc,
        "MovieObject.bdmv",
        &write_movie_objects(&objects)?,
        true,
    )?;
    put(disc, "PLAYLIST/00000.mpls", &playlist(&[0, SECOND])?, true)?;
    let clip = ClipInfo {
        source_packets: 32,
        presentation_start: 0,
        presentation_end: 2 * SECOND,
        ..ClipInfo::default()
    };
    put(disc, "CLIPINF/00000.clpi", &write_clpi(&clip)?, true)?;
    put(disc, "STREAM/00000.m2ts", &null_stream(), false)?;
    Ok(())
}

struct Ran {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn check_disc(args: &[&str]) -> Result<Ran, Box<dyn Error>> {
    let output = Command::new(env!("CARGO_BIN_EXE_disccraft-cli"))
        .arg("check-disc")
        .args(args)
        .output()?;
    Ok(Ran {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

#[test]
fn a_disc_passes_and_a_mark_past_its_play_item_fails() -> Result<(), Box<dyn Error>> {
    let dir = TempDir::new("cli-check-disc")?;
    let disc = dir.join("disc");
    small_disc(&disc)?;
    let path = disc.to_string_lossy().into_owned();

    let ran = check_disc(&[&path])?;
    assert_eq!(ran.code, Some(0), "{}\n{}", ran.stdout, ran.stderr);
    assert!(
        ran.stdout.contains("Format: HDMV (Blu-ray)"),
        "{}",
        ran.stdout
    );
    assert!(ran.stdout.contains("1 playlists"), "{}", ran.stdout);
    assert!(
        ran.stdout.contains("Passed: no structural error"),
        "{}",
        ran.stdout
    );
    // The BDMV folder itself is the same disc.
    let bdmv = disc.join("BDMV").to_string_lossy().into_owned();
    assert_eq!(check_disc(&[&bdmv])?.code, Some(0));

    // The second chapter mark past the end of its play item, in the playlist and its copy.
    put(
        &disc,
        "PLAYLIST/00000.mpls",
        &playlist(&[0, 3 * SECOND])?,
        true,
    )?;
    let ran = check_disc(&[&path])?;
    assert_eq!(ran.code, Some(1), "{}\n{}", ran.stdout, ran.stderr);
    assert!(
        ran.stdout
            .contains("[range] BDMV/PLAYLIST/00000.mpls, mark 2: at 135000 (45 kHz), outside play item 1's IN 0 to OUT 90000"),
        "{}",
        ran.stdout
    );
    assert!(
        ran.stderr.contains("1 structural error in"),
        "{}",
        ran.stderr
    );

    let ran = check_disc(&[&path, "--json"])?;
    assert_eq!(ran.code, Some(1));
    let report: Value = serde_json::from_str(&ran.stdout)?;
    assert_eq!(report["format"], "HDMV (Blu-ray)");
    assert_eq!(report["passed"], false);
    assert_eq!(report["errors"], 1);
    let problem = &report["problems"][0];
    assert_eq!(problem["severity"], "error");
    assert_eq!(problem["kind"], "range");
    assert_eq!(problem["file"], "BDMV/PLAYLIST/00000.mpls");
    assert_eq!(problem["object"], "mark 2");

    // A folder that holds no disc is an error too.
    let empty = dir.join("empty");
    std::fs::create_dir_all(&empty)?;
    let ran = check_disc(&[&empty.to_string_lossy()])?;
    assert_eq!(ran.code, Some(1));
    assert!(ran.stdout.contains("[not-a-disc]"), "{}", ran.stdout);
    Ok(())
}
