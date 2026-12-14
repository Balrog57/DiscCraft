//! M6.856: sound whose channels change on the way: a broadcast goes from mono or stereo to 5.1 and back. Every part is
//! heard from its own speakers, in a raw AAC file and in a transport stream (AAC and Dolby Digital). The parts after the
//! first were silent, or had their channels in the wrong places. M6.991: Dolby Digital in MP4 and Matroska files too, and MPEG
//! audio that goes from mono to stereo and back, in each of them. ffmpeg makes the streams; skipped without it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::Path;

use craft_audio::aac::{Encoder, EncoderConfig, aac_order};
use disccraft_test_support::TempDir;
use disccraft_transcode::{AudioReader, Fold, stream_was_misplayed};

/// How long a part is, in sample frames: whole frames of AAC and of Dolby Digital.
const PART: usize = 92_160;
/// 5.1's tones in WAV's order, and the mono part's.
const TONES: [u32; 6] = [440, 550, 660, 60, 770, 880];
const ALONE: u32 = 990;

/// A tone of a tenth of full scale for each channel of a part.
fn tones(of: &[u32]) -> Vec<Vec<f32>> {
    let tone = |tone: &u32| -> Vec<f32> {
        let step = std::f64::consts::TAU * f64::from(*tone) / 48_000.0;
        (0..PART)
            .map(|at| (0.1 * (step * at as f64).sin()) as f32)
            .collect()
    };
    of.iter().map(tone).collect()
}

/// A part as AAC in ADTS frames; the encoder takes the channels in the order of AAC's elements.
fn as_aac(of: &[u32], order: Option<&[usize]>) -> Vec<u8> {
    let channels = tones(of);
    let config = EncoderConfig::cbr(48_000, of.len(), 64_000 * of.len() as u32).with_adts(true);
    let mut encoder = Encoder::new(config).unwrap();
    let usual: Vec<usize> = (0..of.len()).collect();
    let order = order.unwrap_or(&usual).iter();
    let planar: Vec<&[f32]> = order.map(|channel| &channels[*channel][..]).collect();
    encoder.encode(&planar).concat()
}

/// A part as Dolby Digital.
fn as_ac3(of: &[u32], dir: &Path) -> Vec<u8> {
    let channels = tones(of);
    let (wav, out) = (dir.join("part.wav"), dir.join("part.ac3"));
    let block = of.len() as u16 * 2;
    let size = PART as u32 * u32::from(block);
    let mut bytes = [b"RIFF", &(36 + size).to_le_bytes()[..], b"WAVEfmt "].concat();
    bytes.extend(16_u32.to_le_bytes());
    bytes.extend(
        [1_u16, of.len() as u16]
            .map(u16::to_le_bytes)
            .as_flattened(),
    );
    bytes.extend(
        [48_000, 48_000 * u32::from(block)]
            .map(u32::to_le_bytes)
            .as_flattened(),
    );
    bytes.extend([block, 16].map(u16::to_le_bytes).as_flattened());
    bytes.extend([&b"data"[..], &size.to_le_bytes()].concat());
    for at in 0..PART {
        for channel in &channels {
            bytes.extend(((channel[at] * 32_768.0) as i16).to_le_bytes());
        }
    }
    std::fs::write(&wav, bytes).unwrap();
    disccraft_ac3enc::encode_wav(&wav, &out).unwrap();
    std::fs::read(out).unwrap()
}

/// The sound a disc gets of `path`, six interleaved channels: the last four silent when it is stereo.
fn converted(path: &Path, out: &Path) -> Vec<f32> {
    disccraft_transcode::transcode_audio_stream(path, 0, out, None, Fold::FiveOne).unwrap();
    let bytes = std::fs::read(out).unwrap();
    let channels = usize::from(bytes[22]);
    assert!(matches!(channels, 2 | 6), "{}", path.display());
    let data = bytes.windows(4).position(|tag| tag == b"data").unwrap() + 8;
    let samples = bytes[data..].as_chunks::<2>().0.iter();
    let samples: Vec<f32> = samples
        .map(|sample| f32::from(i16::from_le_bytes(*sample)) / 32_768.0)
        .collect();
    samples
        .chunks_exact(channels)
        .flat_map(|frame| {
            let mut six = [0.0; 6];
            six[..channels].copy_from_slice(frame);
            six
        })
        .collect()
}

/// The level of `frequency` in channel `channel` of the second from `from` on of `samples` (six interleaved channels at
/// 48 kHz), 1.0 the part's tone.
fn level(samples: &[f32], from: usize, channel: usize, frequency: u32) -> f64 {
    let step = std::f64::consts::TAU * f64::from(frequency) / 48_000.0;
    let (mut re, mut im) = (0.0, 0.0);
    for at in 0..48_000 {
        let sample = f64::from(samples[(from + at) * 6 + channel]);
        re += sample * (step * at as f64).cos();
        im += sample * (step * at as f64).sin();
    }
    2.0 * re.hypot(im) / 48_000.0 / 0.1
}

/// Whether `samples`, a file of the parts `parts` (how many channels each has), have each channel where it belongs.
fn check(name: &str, samples: &[f32], parts: &[usize]) {
    for (number, part) in parts.iter().enumerate() {
        let from = number * PART + 20_000;
        for channel in 0..6 {
            for tone in TONES.iter().chain([&ALONE]) {
                let own = match part {
                    1 => channel == 2 && *tone == ALONE,
                    2 => channel < 2 && *tone == TONES[channel],
                    _ => *tone == TONES[channel],
                };
                let found = level(samples, from, channel, *tone);
                assert!(
                    (found - f64::from(u8::from(own))).abs() < 0.05,
                    "{name}, part {number}: {tone} Hz in channel {channel} at {found}"
                );
            }
        }
    }
}

#[test]
fn every_part_is_heard_from_its_own_speakers() {
    let dir = TempDir::new("changing-channels").unwrap();
    let parts = [1, 2, 6, 2];
    let of = |channels: usize| -> &[u32] {
        if channels == 1 {
            &[ALONE]
        } else {
            &TONES[..channels]
        }
    };
    let aac = parts.map(|part| as_aac(of(part), aac_order(part))).concat();
    let ac3 = parts.map(|part| as_ac3(of(part), dir.path())).concat();
    let made = dir.join("made.wav");
    for (name, sound) in [("sound.aac", aac), ("sound.ac3", ac3)] {
        let raw = dir.join(name);
        std::fs::write(&raw, sound).unwrap();
        check(name, &converted(&raw, &made), &parts);
        assert_eq!(stream_was_misplayed(&raw), name == "sound.aac");
        // Asked for in the middle first, it is the same as played up to there.
        let read =
            |from: u64, reader: &AudioReader| reader.read_stereo(from, 4_800, 48_000).unwrap();
        let sought = read(240_000, &AudioReader::open(&raw).unwrap());
        let reader = AudioReader::open(&raw).unwrap();
        let played: Vec<Vec<f32>> = (0..51).map(|part| read(part * 4_800, &reader)).collect();
        let pairs = sought.iter().zip(&played[50]);
        let most = pairs.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(most < 1e-4, "{name}: {most} off");
        assert!(sought.iter().any(|sample| sample.abs() > 0.02), "{name}");

        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("skipped: no ffmpeg");
            continue;
        };
        let stream = dir.join(format!("{name}.ts"));
        let picture = "testsrc2=s=352x288:r=25:d=8";
        let status = std::process::Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", picture, "-i"])
            .arg(&raw)
            .args([
                "-map",
                "0",
                "-map",
                "1",
                "-c:v",
                "mpeg2video",
                "-c:a",
                "copy",
            ])
            .arg(&stream)
            .status()
            .unwrap();
        assert!(status.success());
        assert!(stream_was_misplayed(&stream));
        check(&format!("{name}.ts"), &converted(&stream, &made), &parts);
        if name == "sound.ac3" {
            in_other_files(&ffmpeg, &raw, &made, &|name, samples| {
                check(name, samples, &parts)
            });
        }
    }
}

/// Checks the sound of `raw` put as it is into an MP4 and a Matroska file beside a picture.
fn in_other_files(ffmpeg: &Path, raw: &Path, made: &Path, check: &dyn Fn(&str, &[f32])) {
    for extension in ["mp4", "mkv"] {
        let file = raw.with_extension(extension);
        let status = std::process::Command::new(ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .args(["testsrc2=s=352x288:r=25:d=8", "-i"])
            .arg(raw)
            .args(["-map", "0", "-map", "1", "-c:v", "mpeg4", "-c:a", "copy"])
            .arg(&file)
            .status()
            .unwrap();
        assert!(status.success());
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        assert!(stream_was_misplayed(&file), "{name}");
        check(&name, &converted(&file, made));
    }
}

/// M6.991: MPEG audio whose frames have one channel in some parts and two in others, as a file of its own and in the files a
/// broadcast is put in. The mono parts are heard on both sides, as a mono file is.
#[test]
fn mpeg_audio_goes_from_mono_to_stereo_and_back() {
    let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
        eprintln!("skipped: no ffmpeg");
        return;
    };
    let dir = TempDir::new("changing-mpeg-audio").unwrap();
    let made = dir.join("made.wav");
    // A part of whole frames of 1152 samples.
    let part = |channels: usize| -> Vec<u8> {
        let wav = dir.join("part.wav");
        let tones = if channels == 1 {
            &[ALONE][..]
        } else {
            &TONES[..2]
        };
        let _ = as_ac3(tones, dir.path());
        let out = dir.join("part.mp2");
        let status = std::process::Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-i"])
            .arg(&wav)
            .args(["-c:a", "mp2", "-b:a", "192k"])
            .arg(&out)
            .status()
            .unwrap();
        assert!(status.success());
        std::fs::read(out).unwrap()
    };
    for parts in [[1, 2, 1], [2, 1, 2]] {
        let raw = dir.join("sound.mp2");
        std::fs::write(&raw, parts.map(part).concat()).unwrap();
        let check = |name: &str, samples: &[f32]| {
            for (number, part) in parts.iter().enumerate() {
                for channel in 0..6 {
                    for tone in [TONES[0], TONES[1], ALONE] {
                        let own =
                            channel < 2 && tone == if *part == 1 { ALONE } else { TONES[channel] };
                        let found = level(samples, number * PART + 20_000, channel, tone);
                        assert!(
                            (found - f64::from(u8::from(own))).abs() < 0.05,
                            "{name} {parts:?}, part {number}: {tone} Hz in channel {channel} at {found}"
                        );
                    }
                }
            }
        };
        check("sound.mp2", &converted(&raw, &made));
        assert!(stream_was_misplayed(&raw));
        let stream = raw.with_extension("ts");
        let status = std::process::Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .args(["testsrc2=s=352x288:r=25:d=6", "-i"])
            .arg(&raw)
            .args([
                "-map",
                "0",
                "-map",
                "1",
                "-c:v",
                "mpeg2video",
                "-c:a",
                "copy",
            ])
            .arg(&stream)
            .status()
            .unwrap();
        assert!(status.success());
        assert!(stream_was_misplayed(&stream));
        check("sound.ts", &converted(&stream, &made));
        in_other_files(&ffmpeg, &raw, &made, &check);
        // A file of one kind is left as it was.
        std::fs::write(&raw, part(parts[0])).unwrap();
        assert!(!stream_was_misplayed(&raw));
    }
}

/// AAC's seventh layout has its channels in an order of its own: the centre first, the LFE last.
#[test]
fn aac_of_the_seventh_layout_is_heard_from_its_own_speakers() {
    let dir = TempDir::new("seventh-layout").unwrap();
    // The centre, the two beside it, the fronts, the surrounds, the LFE.
    let tones = [660, 1_100, 1_210, 440, 550, 770, 880, 60];
    let path = dir.join("seven.aac");
    std::fs::write(&path, as_aac(&tones, None)).unwrap();
    let samples = converted(&path, &dir.join("made.wav"));
    for (channel, tone) in TONES.into_iter().enumerate() {
        for other in TONES {
            let found = level(&samples, 20_000, channel, other);
            let wanted = f64::from(u8::from(other == tone));
            assert!(
                (found - wanted).abs() < 0.05,
                "{other} Hz in {channel}: {found}"
            );
        }
        let beside = [
            level(&samples, 20_000, channel, 1_100),
            level(&samples, 20_000, channel, 1_210),
        ];
        let wanted = match channel {
            0 => [0.707, 0.0],
            1 => [0.0, 0.707],
            2 => [0.707, 0.707],
            _ => [0.0, 0.0],
        };
        let far = |(found, wanted): (&f64, f64)| (found - wanted).abs() > 0.05;
        assert!(
            !beside.iter().zip(wanted).any(far),
            "beside the centre in {channel}: {beside:?}"
        );
    }
}
