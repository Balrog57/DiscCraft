//! M6.855: AAC whose channels are told by a list of its elements (a program config element) instead of a number: 6.1,
//! for one. Each is heard from its own speaker, from an MP4 file, from a raw one, and from a transport stream, where the
//! sound was silent. ffmpeg makes the files; skipped without it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::Path;

use disccraft_test_support::TempDir;
use disccraft_transcode::{AudioReader, Fold, channels_were_misplaced, stream_was_misplayed};

/// 6.1's channels: front left and right, centre, LFE, back centre, side left and right.
const TONES: [u32; 7] = [440, 550, 660, 60, 770, 880, 990];

/// The level of `frequency` in channel `channel` of `samples` (six interleaved ones at 48 kHz) over the second second, 1.0
/// a full-scale tone.
fn level(samples: &[f32], channel: usize, frequency: u32) -> f64 {
    let step = std::f64::consts::TAU * f64::from(frequency) / 48_000.0;
    let (mut re, mut im) = (0.0, 0.0);
    for at in 0..48_000_usize {
        let sample = f64::from(samples[(48_000 + at) * 6 + channel]);
        re += sample * (step * at as f64).cos();
        im += sample * (step * at as f64).sin();
    }
    2.0 * re.hypot(im) / 48_000.0
}

/// The 5.1 a disc gets of the sound of `path`.
fn converted(path: &Path, out: &Path) -> Vec<f32> {
    disccraft_transcode::transcode_audio_stream(path, 0, out, None, Fold::FiveOne).unwrap();
    let bytes = std::fs::read(out).unwrap();
    assert_eq!(bytes[22], 6, "{}", path.display());
    let data = bytes.windows(4).position(|tag| tag == b"data").unwrap() + 8;
    bytes[data..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|sample| f32::from(i16::from_le_bytes(*sample)) / 32_768.0)
        .collect()
}

#[test]
fn each_is_heard_from_its_own_speaker() {
    let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
        eprintln!("skipped: no ffmpeg");
        return;
    };
    let dir = TempDir::new("listed-channels").unwrap();
    let run = |arguments: &[&str], out: &Path| {
        let status = std::process::Command::new(&ffmpeg)
            .args(["-v", "error", "-y"])
            .args(arguments)
            .arg(out)
            .status()
            .unwrap();
        assert!(status.success(), "{}", out.display());
    };
    let tones = TONES
        .map(|tone| format!("0.1*sin({tone}*2*PI*t)"))
        .join("|");
    let tones = format!("aevalsrc={tones}:c=6.1:s=48000:d=4");
    let raw = dir.join("raw.aac");
    let sound = ["-f", "lavfi", "-i", &tones];
    let coded = ["-c:a", "aac", "-b:a", "448k"];
    run(&[&sound[..], &coded].concat(), &raw);
    let raw_name = raw.to_str().unwrap();
    let mp4 = dir.join("sound.m4a");
    run(&["-i", raw_name, "-c", "copy"], &mp4);
    // The sound starts half a second before the picture, and its channels are listed at its start only.
    let picture = [
        "-itsoffset",
        "0.5",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=352x288:r=25:d=3",
    ];
    let stream = dir.join("stream.ts");
    let copied = [
        "-i",
        raw_name,
        "-map",
        "0",
        "-map",
        "1",
        "-c:v",
        "mpeg2video",
        "-c:a",
        "copy",
    ];
    run(&[&picture[..], &copied].concat(), &stream);

    assert!(stream_was_misplayed(&stream));
    assert!(!stream_was_misplayed(&raw));
    assert!(channels_were_misplaced(&mp4) && channels_were_misplaced(&raw));
    for path in [&raw, &mp4, &stream] {
        let name = path.file_name().unwrap().display();
        let samples = converted(path, &dir.join("made.wav"));
        for (channel, own) in [
            (0, vec![(440, 1.0)]),
            (1, vec![(550, 1.0)]),
            (2, vec![(660, 1.0)]),
            (3, vec![(60, 1.0)]),
            (4, vec![(770, 0.707), (880, 1.0)]),
            (5, vec![(770, 0.707), (990, 1.0)]),
        ] {
            for tone in TONES {
                let wanted = own
                    .iter()
                    .find(|(own, _)| *own == tone)
                    .map_or(0.0, |(_, gain)| gain * 0.1);
                let found = level(&samples, channel, tone);
                assert!(
                    (found - wanted).abs() < 0.008,
                    "{name}: {tone} Hz in channel {channel} at {found}, not {wanted}"
                );
            }
        }
        // Asked for in the middle first, it is the same as played up to there.
        let read =
            |from: u64, reader: &AudioReader| reader.read_stereo(from, 4_800, 48_000).unwrap();
        let sought = read(96_000, &AudioReader::open(path).unwrap());
        let reader = AudioReader::open(path).unwrap();
        let played: Vec<Vec<f32>> = (0..21).map(|part| read(part * 4_800, &reader)).collect();
        let most = sought
            .iter()
            .zip(&played[20])
            .map(|(sought, played)| (sought - played).abs())
            .fold(0.0, f32::max);
        assert!(most < 1e-4, "{name}: {most} off");
        assert!(sought.iter().any(|sample| sample.abs() > 0.05), "{name}");
    }
}
