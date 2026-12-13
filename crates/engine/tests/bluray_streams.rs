//! M6.901 check: importing a Blu-ray finds each sound by its PID in the clip file, whatever the order in which the
//! playlist and the file list their streams, and takes the streams of the playlist's longest clip. Until then a track
//! had the sound of the file's stream with the playlist's number, so a disc that lists its sounds otherwise than the
//! file (or not all of them) got English sound in the Japanese track; and only the sounds and subtitles of the first
//! clip came in, so a film behind a short logo had one sound and no subtitles. The disc is made by hand: playlists
//! (DiscCraft's own writer) and clips written from ITU-T H.222.0 (`disccraft_test_support::m2ts`) whose tables alone are
//! read. Needs no ffmpeg. M6.904: a damaged playlist or clip information file is read from its copy under `BACKUP`, and a
//! clip file cut short is named.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::{Path, PathBuf};

use disccraft_bdmv::clpi::{ClipInfo, write_clpi};
use disccraft_bdmv::mpls::{PlayItem, PlayList, StnTable, write_mpls};
use disccraft_bdmv::{Stream, StreamCoding};
use disccraft_engine::{NOT_IN_CLIP, Session};
use disccraft_project::{AudioTrack, TimelineId};
use disccraft_test_support::TempDir;
use disccraft_test_support::m2ts::{Pes, m2ts};
use serde_json::{Value, json};

/// The film's sounds and subtitles.
const LPCM: u16 = 0x1100;
const AC3: u16 = 0x1102;
const DTS: u16 = 0x1103;
const PG: u16 = 0x1200;
/// The logo's length and the film's, in seconds (45 kHz units a second).
const LOGO: u32 = 10;
const FILM: u32 = 60;

fn lpcm(language: &[u8; 3]) -> Stream {
    Stream {
        pid: LPCM,
        coding: StreamCoding::Lpcm {
            audio_format: 3,
            sample_rate: 1,
            language: *language,
        },
    }
}

fn ac3(pid: u16, language: &[u8; 3]) -> Stream {
    Stream {
        pid,
        coding: StreamCoding::Ac3 {
            audio_format: 3,
            sample_rate: 1,
            language: *language,
        },
    }
}

fn dts(language: &[u8; 3]) -> Stream {
    Stream {
        pid: DTS,
        coding: StreamCoding::Dts {
            audio_format: 3,
            sample_rate: 1,
            language: *language,
        },
    }
}

/// The play item of `seconds` of `clip` with the sounds `audio` and, with `subtitles`, the Japanese subtitles.
fn item(clip: &[u8; 5], seconds: u32, audio: Vec<Stream>, subtitles: bool) -> PlayItem {
    PlayItem {
        clip: *clip,
        in_time: 450_000,
        out_time: 450_000 + seconds * 45_000,
        streams: StnTable {
            video: vec![Stream {
                pid: 0x1011,
                coding: StreamCoding::H264Video {
                    video_format: 6,
                    frame_rate: 4,
                    aspect: 3,
                },
            }],
            audio,
            pg: subtitles
                .then_some(Stream {
                    pid: PG,
                    coding: StreamCoding::Pgs { language: *b"jpn" },
                })
                .into_iter()
                .collect(),
            ..StnTable::default()
        },
        ..PlayItem::default()
    }
}

/// A clip file of these streams (stream type and PID, in the order of its programme map table).
fn clip(bdmv: &Path, name: &str, streams: &[(u16, u8)]) {
    let packets: Vec<Pes> = (0..8)
        .map(|n| Pes {
            pid: 0x1011,
            stream_id: 0xE0,
            extension: None,
            pts: Some(900_000 + n * 3_003),
            payload: vec![0; 400],
        })
        .collect();
    std::fs::write(
        bdmv.join("STREAM").join(format!("{name}.m2ts")),
        m2ts(streams, &packets),
    )
    .unwrap();
}

/// A Blu-ray folder in `dir` whose only playlist has `items`: the film's clip 00002 lists its Dolby Digital, a Dolby
/// Digital Plus stream (which the playlist does not name) and its LPCM after its DTS; the logo's clip 00001 has one
/// sound.
fn disc(dir: &Path, items: Vec<PlayItem>) -> PathBuf {
    let root = dir.join("disc");
    let bdmv = root.join("BDMV");
    std::fs::create_dir_all(bdmv.join("PLAYLIST")).unwrap();
    std::fs::create_dir_all(bdmv.join("STREAM")).unwrap();
    clip(&bdmv, "00001", &[(0x1011, 0x1B), (LPCM, 0x81)]);
    clip(
        &bdmv,
        "00002",
        &[
            (0x1011, 0x1B),
            (DTS, 0x82),
            (AC3, 0x81),
            (0x1104, 0x84),
            (LPCM, 0x80),
            (PG, 0x90),
        ],
    );
    let playlist = PlayList {
        items,
        ..PlayList::default()
    };
    std::fs::write(
        bdmv.join("PLAYLIST").join("00001.mpls"),
        write_mpls(&playlist).unwrap(),
    )
    .unwrap();
    root
}

/// What importing the disc of `items` answers, the project's audio tracks then, and the disc's list of playlists.
fn imported(items: Vec<PlayItem>) -> (Value, Vec<AudioTrack>, Value) {
    let dir = TempDir::new("bluray-streams").unwrap();
    let disc = disc(&dir, items);
    let mut session = Session::new();
    session.path = Some(dir.join("now.dcproj"));
    let listed = session
        .execute(
            "bluray.playlists",
            &json!({ "path": disc.to_string_lossy() }),
        )
        .unwrap();
    let answer = session
        .execute(
            "timeline.importBluray",
            &json!({ "path": disc.to_string_lossy(), "subtitlesLater": true }),
        )
        .unwrap();
    let timeline = TimelineId(answer["timeline"].as_u64().unwrap());
    let audio = session.project.timeline(timeline).unwrap().audio.clone();
    (answer, audio, listed)
}

#[test]
fn a_sound_is_found_by_its_pid() {
    // The playlist names the LPCM first and the Dolby Digital second: the file's third and first sounds.
    let (answer, audio, _) = imported(vec![item(
        b"00002",
        FILM,
        vec![lpcm(b"jpn"), ac3(AC3, b"eng")],
        false,
    )]);
    let found: Vec<(&str, u32)> = audio
        .iter()
        .map(|track| (track.language.as_str(), track.stream))
        .collect();
    assert_eq!(found, [("ja", 2), ("en", 0)], "{answer}");
    assert_eq!(answer["audioLeftOut"], json!([]), "{answer}");
    // Only one of them.
    let (answer, audio, _) = imported(vec![item(b"00002", FILM, vec![lpcm(b"jpn")], false)]);
    assert_eq!(audio.len(), 1, "{answer}");
    assert_eq!(audio[0].stream, 2);
    // One the clip has not got.
    let (answer, audio, _) = imported(vec![item(
        b"00002",
        FILM,
        vec![ac3(0x1105, b"fra"), ac3(AC3, b"eng")],
        false,
    )]);
    assert_eq!(audio.len(), 1, "{answer}");
    assert_eq!((audio[0].language.as_str(), audio[0].stream), ("en", 0));
    assert_eq!(answer["audioLeftOut"], json!(["fra AC-3"]), "{answer}");
}

#[test]
fn a_film_after_a_logo_keeps_its_sounds_and_subtitles() {
    let logo = || item(b"00001", LOGO, vec![ac3(LPCM, b"eng")], false);
    let film = |audio: Vec<Stream>| item(b"00002", FILM, audio, true);
    let start = LOGO * 30_000 / 1_001;

    // The film's Dolby Digital is its first sound, and so is the logo's: one track of both. Its LPCM starts after the
    // logo, and its DTS cannot.
    let (answer, audio, listed) = imported(vec![
        logo(),
        film(vec![ac3(AC3, b"eng"), lpcm(b"jpn"), dts(b"deu")]),
    ]);
    assert_eq!(answer["clips"], 2, "{answer}");
    assert_eq!(audio.len(), 2, "{answer}");
    assert_eq!((audio[0].language.as_str(), audio[0].stream), ("en", 0));
    assert_eq!((audio[0].start, audio[0].more.len()), (0, 1));
    assert_eq!((audio[1].language.as_str(), audio[1].stream), ("ja", 2));
    assert!(audio[1].start.abs_diff(start) <= 1, "{}", audio[1].start);
    assert!(audio[1].more.is_empty());
    assert_ne!(audio[0].asset, audio[1].asset);
    assert_eq!(
        answer["audioLeftOut"],
        json!([format!("deu DTS{NOT_IN_CLIP}00001)")]),
        "{answer}"
    );
    // The subtitles: from the film's clip alone, where it is on the timeline.
    let jobs = answer["subtitleJobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 1, "{answer}");
    assert_eq!(jobs[0]["kind"], "subtitle", "{answer}");
    let parts = jobs[0]["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 1, "{answer}");
    let at = parts[0]["at"].as_i64().unwrap();
    assert!((at - i64::from(LOGO) * 90_000).abs() <= 3_003, "{at}");
    // The list of playlists names the film's streams too.
    let audio: Vec<&str> = listed["playlists"][0]["audio"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|stream| stream["language"].as_str())
        .collect();
    assert_eq!(audio, ["eng", "jpn", "deu"], "{listed}");
    assert_eq!(
        listed["playlists"][0]["subtitles"],
        json!(["jpn"]),
        "{listed}"
    );

    // The film's LPCM first: the logo's only sound is another number in its file, so the track starts with the film,
    // and the import says so.
    let (answer, audio, _) = imported(vec![logo(), film(vec![lpcm(b"jpn"), ac3(AC3, b"eng")])]);
    assert_eq!(audio.len(), 2, "{answer}");
    assert_eq!((audio[0].language.as_str(), audio[0].stream), ("ja", 2));
    assert!(audio[0].start.abs_diff(start) <= 1, "{}", audio[0].start);
    assert_eq!((audio[1].language.as_str(), audio[1].stream), ("en", 0));
    assert_eq!(
        answer["audioLeftOut"],
        json!([format!("jpn LPCM{NOT_IN_CLIP}00001)")]),
        "{answer}"
    );

    // A logo after the film: the DTS comes in, from the film alone.
    let (answer, _, _) = imported(vec![film(vec![dts(b"deu")]), logo()]);
    let jobs = answer["subtitleJobs"].as_array().unwrap();
    assert_eq!(jobs[0]["kind"], "dts", "{answer}");
    assert_eq!(
        jobs[0]["parts"].as_array().map(Vec::len),
        Some(1),
        "{answer}"
    );
}

/// M6.904: until then the import took another playlist without a word when the film's could not be read, though the disc
/// has each of them twice, and laid a clip file cut short on the timeline at its whole length.
#[test]
fn a_damaged_disc_is_read_from_its_copies_or_named() {
    let dir = TempDir::new("bluray-damaged").unwrap();
    let film = || item(b"00002", FILM, vec![ac3(AC3, b"eng")], false);
    let root = disc(&dir, vec![film()]);
    let bdmv = root.join("BDMV");
    let folder = |name: &str| {
        let folder = bdmv.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    };
    let film_list = folder("PLAYLIST").join("00001.mpls");
    let whole = std::fs::read(&film_list).unwrap();
    let copy = folder("BACKUP").join("PLAYLIST").join("00001.mpls");
    folder("BACKUP/PLAYLIST");
    std::fs::write(&copy, &whole).unwrap();
    // A short playlist beside it.
    let short = PlayList {
        items: vec![item(b"00001", LOGO, vec![ac3(LPCM, b"eng")], false)],
        ..PlayList::default()
    };
    let short = write_mpls(&short).unwrap();
    std::fs::write(folder("PLAYLIST").join("00002.mpls"), short).unwrap();
    // The film's clip starts 2 seconds before the play item; as long as the file is.
    let stream = folder("STREAM").join("00002.m2ts");
    let size = std::fs::metadata(&stream).unwrap().len();
    let information = write_clpi(&ClipInfo {
        source_packets: u32::try_from(size / 192).unwrap(),
        presentation_start: 360_000,
        presentation_end: 450_000 + FILM * 45_000,
        ..ClipInfo::default()
    })
    .unwrap();
    std::fs::write(folder("CLIPINF").join("00002.clpi"), &information[..50]).unwrap();
    std::fs::write(folder("BACKUP/CLIPINF").join("00002.clpi"), &information).unwrap();

    let import = || {
        let mut session = Session::new();
        session.path = Some(dir.join("now.dcproj"));
        session
            .execute(
                "timeline.importBluray",
                &json!({ "path": root.to_string_lossy(), "subtitlesLater": true }),
            )
            .map(|answer| {
                let timeline = TimelineId(answer["timeline"].as_u64().unwrap());
                let found = session.project.timeline(timeline).unwrap();
                (
                    answer["playlist"].as_u64(),
                    found.video_trims.first().map(|trim| trim.start),
                )
            })
    };
    let expected = Ok((Some(1), Some(60)));
    assert_eq!(import(), expected);
    std::fs::write(&film_list, &whole[..whole.len() / 2]).unwrap();
    assert_eq!(import(), expected);
    std::fs::remove_file(&film_list).unwrap();
    assert_eq!(import(), expected);

    let data = std::fs::read(&stream).unwrap();
    std::fs::write(&stream, &data[..data.len() - 192]).unwrap();
    let error = import().unwrap_err();
    assert!(error.contains("00002.m2ts is cut short"), "{error}");
}
