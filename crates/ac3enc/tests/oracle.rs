//! The encoded AC-3 decodes in ffmpeg (the external oracle) in step with its source: a click at 1.000 s is heard at
//! 1.000 s, so a soundtrack stays in sync with its picture. Skipped when ffmpeg is not available.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_test_support::ffmpeg;
use std::process::Command;

fn wav(channels: u16, samples: &[i16]) -> Vec<u8> {
    let data_len = u32::try_from(samples.len() * 2).unwrap();
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&48_000u32.to_le_bytes());
    out.extend_from_slice(&(48_000 * 2 * u32::from(channels)).to_le_bytes());
    out.extend_from_slice(&(2 * channels).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

/// The level of the tone at `freq` Hz in `samples` (48 kHz, full scale 1.0): its amplitude (Goertzel).
fn level(samples: &[f32], freq: f64) -> f64 {
    let w = std::f64::consts::TAU * freq / 48_000.0;
    let c = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
    for &x in samples {
        let s0 = f64::from(x) + c * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    (s1 * s1 + s2 * s2 - c * s1 * s2).sqrt() * 2.0 / samples.len() as f64
}

/// M6.725: a WAV of 5.1 (WAV's order: front left, front right, centre, LFE, surround left, surround right) becomes
/// 3/2 + LFE AC-3 at 448 kbit/s whose every channel ffmpeg (the oracle) decodes with its own tone: each channel's
/// tone is in that channel and in no other. This is how the order of the encoder's input planes was found (not from
/// its source).
#[test]
fn five_one_channels_land_where_they_belong() {
    let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg(), disccraft_test_support::ffprobe()) else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = disccraft_test_support::TempDir::new("ac3-five-one").unwrap();
    // Front left 300 Hz, front right 500, centre 700, LFE 60, surround left 1100, surround right 1300.
    let tones = [300.0, 500.0, 700.0, 60.0, 1100.0, 1300.0];
    let samples: Vec<i16> = (0..48_000 * 2)
        .flat_map(|n| {
            let t = f64::from(n) / 48_000.0;
            tones.map(|freq| ((std::f64::consts::TAU * freq * t).sin() * 0.3 * 32768.0) as i16)
        })
        .collect();
    let input = dir.join("six.wav");
    let ac3 = dir.join("six.ac3");
    let decoded = dir.join("six.raw");
    std::fs::write(&input, wav(6, &samples)).unwrap();
    let encoded = disccraft_ac3enc::encode_wav(&input, &ac3).unwrap();
    assert_eq!((encoded.channels, encoded.kbps), (6, 448));

    let probe = Command::new(&ffprobe)
        .args(["-v", "error", "-show_entries", "stream=channels,bit_rate"])
        .args(["-of", "csv=p=0", "-f", "ac3"])
        .arg(&ac3)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&probe.stdout).trim().to_string();
    assert_eq!(said, "6,448000");

    // As ffmpeg lays 3/2 + LFE out: front left, front right, centre, LFE, then the two surrounds.
    let status = Command::new(&ffmpeg)
        .args(["-v", "error", "-y", "-f", "ac3", "-i"])
        .arg(&ac3)
        .args(["-f", "s16le", "-c:a", "pcm_s16le"])
        .arg(&decoded)
        .status()
        .unwrap();
    assert!(status.success());
    let raw = std::fs::read(&decoded).unwrap();
    let pcm: Vec<f32> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0)
        .collect();
    let channels: Vec<Vec<f32>> = (0..6)
        .map(|c| {
            pcm.iter()
                .skip(c)
                .step_by(6)
                .skip(24_000)
                .take(48_000)
                .copied()
                .collect()
        })
        .collect();
    let found: Vec<Vec<f64>> = channels
        .iter()
        .map(|samples| {
            tones
                .iter()
                .copied()
                .filter(|&freq| level(samples, freq) > 0.05)
                .collect()
        })
        .collect();
    for (index, (samples, &freq)) in channels.iter().zip(&tones).enumerate() {
        assert!(
            level(samples, freq) > 0.2,
            "channel {index} lacks its {freq} Hz: the tones came out as {found:?}"
        );
        for &other in tones.iter().filter(|&&other| other != freq) {
            assert!(
                level(samples, other) < 0.01,
                "channel {index} has {other} Hz: the tones came out as {found:?}"
            );
        }
    }
}

#[test]
fn a_click_is_heard_when_it_was_made() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = std::env::temp_dir().join(format!("disccraft-ac3-oracle-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    // Two seconds of silence, stereo, with a click (a short burst) at exactly 1.000 s.
    let mut samples = vec![0i16; 2 * 96_000];
    for n in 48_000..48_008 {
        samples[2 * n] = 24_000;
        samples[2 * n + 1] = 24_000;
    }
    let input = dir.join("click.wav");
    let ac3 = dir.join("click.ac3");
    let decoded = dir.join("click.raw");
    std::fs::write(&input, wav(2, &samples)).unwrap();
    let encoded = disccraft_ac3enc::encode_wav(&input, &ac3).unwrap();
    assert_eq!(encoded.kbps, 192);

    let status = Command::new(&ffmpeg)
        .args(["-v", "error", "-y", "-f", "ac3", "-i"])
        .arg(&ac3)
        .args(["-f", "s16le", "-ac", "1"])
        .arg(&decoded)
        .status()
        .unwrap();
    assert!(status.success());
    let raw = std::fs::read(&decoded).unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    let pcm: Vec<i16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect();
    // As long as the source (to the frame), and the loudest sample within half a millisecond of 1.000 s.
    assert!(
        pcm.len() >= 96_000 && pcm.len() < 96_000 + 1536,
        "{} samples",
        pcm.len()
    );
    let peak = pcm
        .iter()
        .enumerate()
        .max_by_key(|(_, s)| s.unsigned_abs())
        .map(|(n, _)| n)
        .unwrap();
    assert!(peak.abs_diff(48_000) < 24, "the click is at sample {peak}");
}
