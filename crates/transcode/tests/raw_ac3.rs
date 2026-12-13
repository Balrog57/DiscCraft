//! M12.20 check: a raw Dolby Digital file is heard (the monitor's sound, the waveform) though the media reader
//! opens no bare AC-3 stream; M6.853: converted, its channels are where it has them.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::Path;

use disccraft_test_support::{TempDir, fixtures};
use disccraft_transcode::{
    AudioReader, Fold, probe_audio_seconds, surrounds_were_folded, transcode_audio_stream,
};

#[test]
fn a_raw_ac3_file_is_heard() {
    let fixture = fixtures().join("ntsc.ac3");
    if !fixture.is_file() {
        eprintln!("ntsc.ac3 fixture not found; skipping");
        return;
    }
    // A copy of its own, so its decode is this test's.
    let dir = std::env::temp_dir().join(format!("disccraft-rawac3-it-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sound = dir.join("heard.ac3");
    std::fs::copy(&fixture, &sound).unwrap();

    // Its length comes from its first frame and its size.
    let seconds = probe_audio_seconds(&sound).unwrap();
    assert!((seconds - 20.0).abs() < 0.1, "{seconds}");

    let reader = AudioReader::open(&sound).unwrap();
    assert!((reader.duration_seconds() - seconds).abs() < 0.1);
    // A second from the middle, at an output rate that is not the file's: stereo, and not silent.
    let samples = reader.read_stereo(44_100 * 10, 44_100, 44_100).unwrap();
    assert_eq!(samples.len(), 44_100 * 2);
    let peak = samples
        .iter()
        .fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
    assert!(peak > 0.01 && peak <= 1.0, "{peak}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two seconds of a tone of its own in each of `tones.len()` channels, as Dolby Digital.
fn coded(dir: &Path, tones: &[f64]) -> Vec<u8> {
    let channels = u16::try_from(tones.len()).unwrap();
    let data: Vec<u8> = (0..96_000)
        .flat_map(|at| {
            tones.iter().flat_map(move |tone| {
                let value = 0.25 * (std::f64::consts::TAU * tone * f64::from(at) / 48_000.0).sin();
                ((value * 32_767.0) as i16).to_le_bytes()
            })
        })
        .collect();
    let mut wav = b"RIFF".to_vec();
    wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&48_000_u32.to_le_bytes());
    wav.extend_from_slice(&(96_000 * u32::from(channels)).to_le_bytes());
    wav.extend_from_slice(&(channels * 2).to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
    wav.extend_from_slice(&data);
    let (from, to) = (dir.join("tones.wav"), dir.join("tones.ac3"));
    std::fs::write(&from, wav).unwrap();
    disccraft_ac3enc::encode_wav(&from, &to).unwrap();
    std::fs::read(to).unwrap()
}

/// How loud each of `tones` is in each channel of the second of `samples` (interleaved, 48 kHz) from `from` on.
fn levels(samples: &[f64], channels: usize, from: usize, tones: &[f64]) -> Vec<Vec<f64>> {
    let part = &samples[from * channels..(from + 48_000) * channels];
    (0..channels)
        .map(|channel| {
            tones
                .iter()
                .map(|tone| {
                    let step = std::f64::consts::TAU * tone / 48_000.0;
                    let (mut re, mut im) = (0.0, 0.0);
                    for (at, frame) in part.chunks_exact(channels).enumerate() {
                        re += frame[channel] * (step * at as f64).cos();
                        im += frame[channel] * (step * at as f64).sin();
                    }
                    2.0 * re.hypot(im) / 48_000.0
                })
                .collect()
        })
        .collect()
}

/// M6.853: a 5.1 file stays one when it is converted (it became stereo), and one that is stereo first and 5.1 from its
/// second two seconds on has the stereo at the front left and right and then every channel in its own place.
#[test]
fn a_raw_ac3_files_channels_stay_where_they_are() {
    let dir = TempDir::new("rawac3-channels").unwrap();
    // The LFE's within its band.
    let tones = [300.0, 500.0, 700.0, 60.0, 900.0, 1_100.0];
    let five_one = coded(dir.path(), &tones);
    let stereo = coded(dir.path(), &tones[..2]);
    let converted = |name: &str, bytes: &[u8]| -> Vec<f64> {
        let (path, wav) = (dir.join(name), dir.join(format!("{name}.wav")));
        std::fs::write(&path, bytes).unwrap();
        transcode_audio_stream(&path, 0, &wav, None, Fold::FiveOne).unwrap();
        assert!(surrounds_were_folded(&path), "{name}");
        let bytes = std::fs::read(&wav).unwrap();
        assert_eq!(bytes[22], 6, "{name}: its channels");
        let head = bytes.windows(4).position(|four| four == b"data").unwrap() + 8;
        bytes[head..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|sample| f64::from(i16::from_le_bytes(*sample)) / 32_768.0)
            .collect()
    };
    let check = |name: &str, samples: &[f64], from: usize, heard: usize| {
        for (channel, levels) in levels(samples, 6, from, &tones).iter().enumerate() {
            for (tone, level) in levels.iter().enumerate() {
                let want = if tone == channel && channel < heard {
                    0.25
                } else {
                    0.0
                };
                assert!(
                    (level - want).abs() < 0.01,
                    "{name} from {from}: channel {channel}, tone {tone}: {level} for {want}"
                );
            }
        }
    };
    let alone = converted("alone.ac3", &five_one);
    check("alone", &alone, 24_000, 6);
    let joined = converted("joined.ac3", &[&stereo[..], &five_one].concat());
    check("joined", &joined, 24_000, 2);
    check("joined", &joined, 96_000 + 24_000, 6);
    // Stereo alone was right before.
    let path = dir.join("stereo.ac3");
    std::fs::write(&path, &stereo).unwrap();
    assert!(!surrounds_were_folded(&path));
}
