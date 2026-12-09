//! M6.736 check: importing a Blu-ray whose sound is Dolby TrueHD brings in the Dolby Digital (AC-3) frames its stream
//! carries beside its own, as a `.ac3` audio track in the disc's language (the stream was left out). The list of the
//! disc's playlists shows the stream as read, for its Dolby Digital. A TrueHD stream without Dolby Digital in it is
//! left out, named with that reason, at once and when the window takes it out later. The disc is made by hand: a
//! playlist (DiscCraft's own writer, the audio streams' coding type set to TrueHD's) and a clip written from ITU-T
//! H.222.0 (`disccraft_test_support::m2ts`) whose TrueHD streams are PES packets of stream_id 0xFD, units that are not
//! AC-3 and real AC-3 frames from DiscCraft's own encoder, each kind with its own stream_id_extension of the private
//! range. Needs no ffmpeg.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::{Path, PathBuf};

use disccraft_bdmv::mpls::{PlayItem, PlayList, StnTable, write_mpls};
use disccraft_bdmv::{Stream, StreamCoding};
use disccraft_engine::{NO_DOLBY_DIGITAL, Session};
use disccraft_project::TimelineId;
use disccraft_test_support::TempDir;
use disccraft_test_support::m2ts::{Pes, m2ts};
use serde_json::json;

/// The English TrueHD stream, which carries Dolby Digital, and the Japanese one, which does not.
const WITH: u16 = 0x1100;
const WITHOUT: u16 = 0x1101;
/// Where the clip's sound starts (90 kHz), and an AC-3 frame's length (1,536 samples at 48 kHz).
const START: u32 = 900_000;
const FRAME: u32 = 2_880;

/// Frames of two seconds of a tone, stereo at 192 kbit/s (768 bytes each), from DiscCraft's own AC-3 encoder.
fn ac3_frames(dir: &Path) -> Vec<Vec<u8>> {
    let wav = dir.join("tone.wav");
    let samples = 96_000u32;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + samples * 4).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    for (value, width) in [
        (1u32, 2),
        (2, 2),
        (48_000, 4),
        (192_000, 4),
        (4, 2),
        (16, 2),
    ] {
        bytes.extend_from_slice(&value.to_le_bytes()[..width]);
    }
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(samples * 4).to_le_bytes());
    for n in 0..samples {
        let value = (f64::from(n) * 440.0 * std::f64::consts::TAU / 48_000.0).sin();
        let value = (value * 9_000.0) as i16;
        bytes.extend_from_slice(&value.to_le_bytes());
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    std::fs::write(&wav, bytes).unwrap();
    let ac3 = dir.join("tone.ac3");
    disccraft_ac3enc::encode_wav(&wav, &ac3).unwrap();
    let stream = std::fs::read(&ac3).unwrap();
    stream.chunks(768).map(<[u8]>::to_vec).collect()
}

/// A PES packet of stream_id 0xFD on `pid` at `pts` with the stream_id_extension `extension`.
fn pes(pid: u16, extension: u8, pts: u32, payload: Vec<u8>) -> Pes {
    Pes {
        pid,
        stream_id: 0xFD,
        extension: Some(extension),
        pts: Some(u64::from(pts)),
        payload,
    }
}

/// Bytes that are not AC-3 (as a TrueHD unit's are not), seeded.
fn other_unit(seed: u32, count: usize) -> Vec<u8> {
    let mut state = seed | 1;
    (0..count)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 24) as u8
        })
        .collect()
}

/// A Blu-ray folder in `dir` with one playlist of the clip whose English TrueHD stream carries `frames` and whose
/// Japanese one carries none. Gives the folder.
fn disc(dir: &Path, frames: &[Vec<u8>]) -> PathBuf {
    let root = dir.join("disc");
    let bdmv = root.join("BDMV");
    std::fs::create_dir_all(bdmv.join("PLAYLIST")).unwrap();
    std::fs::create_dir_all(bdmv.join("STREAM")).unwrap();
    let mut packets = Vec::new();
    for (index, frame) in frames.iter().enumerate() {
        let pts = START + u32::try_from(index).unwrap() * FRAME;
        let seed = u32::try_from(index).unwrap() * 5 + 1;
        packets.push(pes(WITH, 0x41, pts, other_unit(seed, 900)));
        packets.push(pes(WITH, 0x5A, pts, frame.clone()));
        packets.push(pes(WITHOUT, 0x41, pts, other_unit(seed + 2, 900)));
    }
    std::fs::write(
        bdmv.join("STREAM").join("00001.m2ts"),
        m2ts(&[(WITH, 0x83), (WITHOUT, 0x83)], &packets),
    )
    .unwrap();
    let audio = |pid: u16, language: &[u8; 3]| Stream {
        pid,
        coding: StreamCoding::Ac3 {
            audio_format: 3,
            sample_rate: 1,
            language: *language,
        },
    };
    let count = u32::try_from(frames.len()).unwrap();
    let playlist = PlayList {
        items: vec![PlayItem {
            clip: *b"00001",
            in_time: START / 2,
            out_time: (START + count * FRAME) / 2,
            streams: StnTable {
                video: vec![Stream {
                    pid: 0x1011,
                    coding: StreamCoding::H264Video {
                        video_format: 6,
                        frame_rate: 1,
                        aspect: 3,
                    },
                }],
                audio: vec![audio(WITH, b"eng"), audio(WITHOUT, b"jpn")],
                ..StnTable::default()
            },
            ..PlayItem::default()
        }],
        ..PlayList::default()
    };
    let mut bytes = write_mpls(&playlist).unwrap();
    // Each audio stream's entry (the main clip's PID) and its attributes: their length, then the coding type, AC-3's
    // made Dolby TrueHD's.
    for pid in [WITH, WITHOUT] {
        let [high, low] = pid.to_be_bytes();
        let entry = [0x09, 0x01, high, low, 0, 0, 0, 0, 0, 0, 0x05, 0x81];
        let at = bytes
            .windows(entry.len())
            .position(|window| window == entry)
            .unwrap();
        bytes[at + entry.len() - 1] = 0x83;
    }
    std::fs::write(bdmv.join("PLAYLIST").join("00001.mpls"), bytes).unwrap();
    root
}

#[test]
fn a_truehd_streams_dolby_digital_comes_in() {
    let dir = TempDir::new("bluray-truehd").unwrap();
    let frames = ac3_frames(&dir);
    assert!(frames.len() >= 60, "{}", frames.len());
    let disc = disc(&dir, &frames);
    let path = json!({ "path": disc.to_string_lossy() });

    // The list shows both TrueHD streams as read, for their Dolby Digital.
    let mut session = Session::new();
    session.path = Some(dir.join("now.dcproj"));
    let listed = session.execute("bluray.playlists", &path).unwrap();
    let audio = &listed["playlists"][0]["audio"];
    assert_eq!(
        audio,
        &json!([
            {"language": "eng", "format": "Dolby TrueHD", "readable": true, "part": "Dolby Digital"},
            {"language": "jpn", "format": "Dolby TrueHD", "readable": true, "part": "Dolby Digital"},
        ]),
        "{listed}"
    );

    // Taken out at once: the English stream's Dolby Digital is an audio track in English, exactly its frames; the
    // Japanese stream is left out for having none.
    let imported = session.execute("timeline.importBluray", &path).unwrap();
    assert_eq!(imported["audioTracks"], 1, "{imported}");
    assert_eq!(
        imported["audioLeftOut"],
        json!([format!("jpn Dolby TrueHD ({NO_DOLBY_DIGITAL})")]),
        "{imported}"
    );
    let timeline = imported["timeline"].as_u64().unwrap();
    let found = session.project.timeline(TimelineId(timeline)).unwrap();
    assert_eq!(found.audio.len(), 1);
    assert_eq!(found.audio[0].language, "en");
    let taken = PathBuf::from(&session.project.assets[&found.audio[0].asset].path);
    assert_eq!(taken.extension().and_then(|e| e.to_str()), Some("ac3"));
    assert!(
        taken.starts_with(dir.join("now.subtitles")),
        "{}",
        taken.display()
    );
    assert_eq!(std::fs::read(&taken).unwrap(), frames.concat());
    // An ordinary Dolby Digital file: as long as its frames play.
    let seconds = disccraft_transcode::probe_audio_seconds(&taken).unwrap();
    let expected = frames.len() as f64 * 0.032;
    assert!(
        (seconds - expected).abs() < 0.001,
        "{seconds} s, not {expected} s"
    );

    // Taken out later (the window's way): a job of each, the English one laid as an audio track once it is out, the
    // Japanese one failing with the reason the window names.
    let mut session = Session::new();
    session.path = Some(dir.join("later.dcproj"));
    let imported = session
        .execute(
            "timeline.importBluray",
            &json!({ "path": disc.to_string_lossy(), "subtitlesLater": true }),
        )
        .unwrap();
    assert_eq!(imported["audioTracks"], 0, "{imported}");
    assert_eq!(imported["audioLeftOut"], json!([]), "{imported}");
    let jobs = imported["subtitleJobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 2, "{imported}");
    assert!(jobs.iter().all(|job| job["kind"] == "ac3"), "{imported}");
    assert_eq!(jobs[0]["name"], "eng Dolby TrueHD");
    disccraft_engine::take_bluray_subtitle(&jobs[0], &|| true).unwrap();
    let added = session
        .execute("timeline.addBluraySubtitle", &json!({ "job": jobs[0] }))
        .unwrap();
    assert_eq!(added["kind"], "audio", "{added}");
    assert_eq!(added["track"], 0, "{added}");
    let timeline = imported["timeline"].as_u64().unwrap();
    let found = session.project.timeline(TimelineId(timeline)).unwrap();
    let taken = &session.project.assets[&found.audio[0].asset].path;
    assert_eq!(std::fs::read(taken).unwrap(), frames.concat());
    assert_eq!(
        disccraft_engine::take_bluray_subtitle(&jobs[1], &|| true),
        Err(NO_DOLBY_DIGITAL.to_owned())
    );
    // A job of an unknown kind is refused, not guessed.
    let mut odd = jobs[0].clone();
    odd["kind"] = json!("truehd");
    assert!(disccraft_engine::take_bluray_subtitle(&odd, &|| true).is_err());
}
