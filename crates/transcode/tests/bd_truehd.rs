//! M6.736 check: the Dolby Digital (AC-3) frames a Blu-ray's Dolby TrueHD stream carries beside its own are taken out
//! of a clip as a `.ac3`, exactly those frames and in order, whatever the stream_id_extension of their PES packets. The
//! clip is written by hand from ITU-T H.222.0 (`disccraft_test_support::m2ts`): one PID carries PES packets of
//! stream_id 0xFD, units that are not AC-3 (as TrueHD's are not) with one stream_id_extension of the private range
//! (Table 2-27) and real AC-3 frames from DiscCraft's own encoder with another. A stream without AC-3 frames, and one
//! of E-AC-3 frames, give none. With ffmpeg (the outside oracle) the `.ac3` taken out decodes without an error under
//! its strictest checks, for as long as its frames play.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::Path;
use std::process::Command;

use disccraft_test_support::m2ts::{Pes, m2ts};
use disccraft_test_support::{TempDir, ffmpeg};
use disccraft_transcode::{BdSubtitlePart, TranscodeError, extract_bd_ac3};

/// The stream carrying TrueHD and AC-3.
const PID: u16 = 0x1100;
/// A TrueHD stream with no AC-3 in it.
const BARE: u16 = 0x1101;
/// Two stream_id_extension values of H.222.0's private_stream range (0x40 to 0x7F), one for each kind of unit.
const OTHER_EXTENSION: u8 = 0x41;
const AC3_EXTENSION: u8 = 0x5A;
/// Where the clip's sound starts (90 kHz), and an AC-3 frame's length (1,536 samples at 48 kHz).
const START: u64 = 900_000;
const FRAME: u64 = 2_880;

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
        let value = (f64::from(n) * 523.25 * std::f64::consts::TAU / 48_000.0).sin();
        let value = (value * 9_000.0) as i16;
        bytes.extend_from_slice(&value.to_le_bytes());
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    std::fs::write(&wav, bytes).unwrap();
    let ac3 = dir.join("tone.ac3");
    disccraft_ac3enc::encode_wav(&wav, &ac3).unwrap();
    let stream = std::fs::read(&ac3).unwrap();
    assert_eq!(stream.len() % 768, 0);
    stream.chunks(768).map(<[u8]>::to_vec).collect()
}

/// `count` bytes that are not AC-3 (seeded), the first two the AC-3 syncword when `synced`.
fn other_unit(seed: u32, count: usize, synced: bool) -> Vec<u8> {
    let mut state = seed | 1;
    let mut bytes: Vec<u8> = (0..count)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 24) as u8
        })
        .collect();
    if synced {
        bytes[..2].copy_from_slice(&[0x0B, 0x77]);
    }
    bytes
}

/// A PES packet of stream_id 0xFD on `pid`.
fn pes(pid: u16, extension: u8, pts: Option<u64>, payload: Vec<u8>) -> Pes {
    Pes {
        pid,
        stream_id: 0xFD,
        extension: Some(extension),
        pts,
        payload,
    }
}

/// A clip whose stream `PID` carries `frames` (each AC-3 frame in a packet of its own but for frames 20 and 21, which
/// share one), each at its time from [`START`] after a unit that is not AC-3 at the same time, and whose stream `BARE`
/// carries only units that are not AC-3. Gives the clip's file.
fn clip(dir: &Path, frames: &[Vec<u8>]) -> std::path::PathBuf {
    let mut packets = Vec::new();
    let mut index = 0;
    while index < frames.len() {
        let pts = START + index as u64 * FRAME;
        let seed = u32::try_from(index).unwrap() * 7 + 3;
        // Sizes and contents of all kinds, some starting with the AC-3 syncword.
        let size = 40 + (index * 97) % 1_900;
        packets.push(pes(
            PID,
            OTHER_EXTENSION,
            Some(pts),
            other_unit(seed, size, index % 5 == 0),
        ));
        packets.push(pes(
            BARE,
            OTHER_EXTENSION,
            Some(pts),
            other_unit(seed + 1, size, index % 3 == 0),
        ));
        let (payload, taken) = if index == 20 {
            ([frames[20].as_slice(), &frames[21]].concat(), 2)
        } else {
            (frames[index].clone(), 1)
        };
        // Every fourth AC-3 packet without a PTS: it follows the frame before it.
        let time = (index % 4 != 3).then_some(pts);
        packets.push(pes(PID, AC3_EXTENSION, time, payload));
        index += taken;
    }
    let file = dir.join("00001.m2ts");
    std::fs::write(&file, m2ts(&[(PID, 0x83), (BARE, 0x83)], &packets)).unwrap();
    file
}

/// A part of the clip `file` from frame `from` to frame `to` (on the clip's time line), laid at `at` (90 kHz on the
/// timeline).
fn part(file: &Path, from: u64, to: u64, at: i64) -> BdSubtitlePart {
    BdSubtitlePart {
        file: file.to_path_buf(),
        from: i64::try_from(START + from * FRAME).unwrap(),
        to: i64::try_from(START + to * FRAME).unwrap(),
        at,
    }
}

/// ffmpeg decodes `ac3` without an error under its strictest checks, to `frames` frames of stereo sound: gives the
/// samples it decoded a channel.
fn assert_decodes(ffmpeg: &Path, ac3: &Path, frames: usize) {
    let decoded = Command::new(ffmpeg)
        .args([
            "-v",
            "error",
            "-xerror",
            "-err_detect",
            "+crccheck+bitstream+buffer+explode",
            "-i",
        ])
        .arg(ac3)
        .args(["-f", "s16le", "-ac", "2", "-"])
        .output()
        .unwrap();
    assert!(
        decoded.status.success() && decoded.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&decoded.stderr)
    );
    assert_eq!(decoded.stdout.len(), frames * 1_536 * 4);
}

#[test]
fn a_truehd_streams_dolby_digital_is_taken_out() {
    let dir = TempDir::new("bd-truehd").unwrap();
    let frames = ac3_frames(&dir);
    assert!(frames.len() >= 60, "{}", frames.len());
    let file = clip(&dir, &frames);

    // The whole clip: every AC-3 frame, in order, and nothing else.
    let out = dir.join("whole.ac3");
    let count = frames.len() as u64;
    let written = extract_bd_ac3(&[part(&file, 0, count, 0)], PID, &out, &|| true).unwrap();
    assert_eq!(written, frames.len());
    assert_eq!(std::fs::read(&out).unwrap(), frames.concat());

    // Two parts, joined: frames 10 to 19 (from a little after frame 10 starts), then 30 to 34 where the first ends.
    let mut first = part(&file, 10, 20, 0);
    first.from += 100;
    let at = first.to - first.from;
    let joined = dir.join("joined.ac3");
    let written =
        extract_bd_ac3(&[first, part(&file, 30, 35, at)], PID, &joined, &|| true).unwrap();
    assert_eq!(written, 15);
    assert_eq!(
        std::fs::read(&joined).unwrap(),
        [&frames[10..20], &frames[30..35]].concat().concat()
    );

    // The stream without AC-3: none, and no file.
    let bare = dir.join("bare.ac3");
    let error = extract_bd_ac3(&[part(&file, 0, count, 0)], BARE, &bare, &|| true).unwrap_err();
    assert!(matches!(error, TranscodeError::Unsupported(_)), "{error}");
    assert!(!bare.exists() && !dir.join("bare.ac3.part").exists());
    // Stopped: no file either.
    let stopped = dir.join("stopped.ac3");
    assert!(extract_bd_ac3(&[part(&file, 0, count, 0)], PID, &stopped, &|| false).is_err());
    assert!(!stopped.exists());

    if let Some(ffmpeg) = ffmpeg() {
        assert_decodes(&ffmpeg, &out, frames.len());
        assert_decodes(&ffmpeg, &joined, 15);
    } else {
        eprintln!("ffmpeg not found; the decode is not compared");
    }
}

/// E-AC-3 frames (made by ffmpeg) on a TrueHD stream's PID are not taken for AC-3: there is no Dolby Digital to take
/// out.
#[test]
fn e_ac3_frames_are_not_taken() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("bd-truehd-eac3").unwrap();
    let eac3 = dir.join("tone.eac3");
    let made = Command::new(&ffmpeg)
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-t",
            "1",
        ])
        .args(["-ac", "2", "-c:a", "eac3", "-b:a", "192k", "-f", "eac3"])
        .arg(&eac3)
        .status()
        .unwrap();
    assert!(made.success());
    let stream = std::fs::read(&eac3).unwrap();
    // Each E-AC-3 frame's size from its frmsiz (ETSI TS 102 366 Annex E.1.2.2: the words less one).
    let mut packets = Vec::new();
    let mut at = 0;
    let mut pts = START;
    while at + 4 <= stream.len() {
        assert_eq!(&stream[at..at + 2], &[0x0B, 0x77]);
        let words = usize::from(u16::from_be_bytes([stream[at + 2], stream[at + 3]]) & 0x07FF) + 1;
        let frame = stream[at..at + words * 2].to_vec();
        // bsid 16.
        assert_eq!(frame[5] >> 3, 16);
        packets.push(pes(
            PID,
            OTHER_EXTENSION,
            Some(pts),
            other_unit(9, 500, false),
        ));
        packets.push(pes(PID, AC3_EXTENSION, Some(pts), frame));
        at += words * 2;
        pts += FRAME;
    }
    assert!(packets.len() >= 60, "{}", packets.len());
    let file = dir.join("00001.m2ts");
    std::fs::write(&file, m2ts(&[(PID, 0x83)], &packets)).unwrap();
    let out = dir.join("eac3.ac3");
    let error = extract_bd_ac3(&[part(&file, 0, 1_000, 0)], PID, &out, &|| true).unwrap_err();
    assert!(matches!(error, TranscodeError::Unsupported(_)), "{error}");
    assert!(!out.exists());
}
