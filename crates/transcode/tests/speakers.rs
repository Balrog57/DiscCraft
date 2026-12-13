//! M6.850: the speakers of a sound within a video file or a stream are those its first frame names. ffmpeg makes the
//! files; skipped without it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use disccraft_test_support::TempDir;
use disccraft_transcode::{Fold, channels_were_misplaced, transcode_audio_stream};

/// The level of `frequency` in channel `side` of interleaved stereo at 48 kHz, 1.0 a full-scale tone.
fn level(samples: &[f64], side: usize, frequency: f64) -> f64 {
    let step = std::f64::consts::TAU * frequency / 48_000.0;
    let (mut re, mut im, mut count) = (0.0, 0.0, 0_usize);
    for sample in samples.iter().skip(side).step_by(2) {
        re += sample * (step * count as f64).cos();
        im += sample * (step * count as f64).sin();
        count += 1;
    }
    2.0 * re.hypot(im) / count.max(1) as f64
}

/// Dolby Digital of a front left (300 Hz), a front right (500), a centre (700) and a back centre (900): the fourth was
/// taken for nothing that is heard.
#[test]
fn a_streams_first_frame_says_its_speakers() {
    let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
        eprintln!("skipped: no ffmpeg");
        return;
    };
    let dir = TempDir::new("speakers-stream").unwrap();
    let four = "aevalsrc=0.3*sin(2*PI*300*t)|0.3*sin(2*PI*500*t)|0.3*sin(2*PI*700*t)|0.3*sin(2*PI*900*t)\
                :s=48000:d=2:c=4.0";
    for name in ["four.mkv", "four.mp4", "four.mpg", "four.ts"] {
        let path = dir.join(name);
        let made = std::process::Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg("testsrc2=s=352x288:r=25:d=2")
            .args(["-f", "lavfi", "-i", four])
            .args(["-c:v", "mpeg2video", "-c:a", "ac3", "-b:a", "448k"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(made.success(), "{name}");
        let wav = dir.join(format!("{name}.wav"));
        transcode_audio_stream(&path, 0, &wav, Some(1.5), Fold::FiveOne).unwrap();
        let bytes = std::fs::read(&wav).unwrap();
        // The second half of it, after a header of 44 bytes.
        let samples: Vec<f64> = bytes[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .skip(48_000)
            .map(|sample| f64::from(i16::from_le_bytes(*sample)) / 32_768.0)
            .collect();
        for (side, front, other) in [(0, 300.0, 500.0), (1, 500.0, 300.0)] {
            for (tone, gain) in [(front, 1.0), (other, 0.0), (700.0, 0.707), (900.0, 0.5)] {
                let (got, want) = (level(&samples, side, tone), 0.3 * gain / 2.207);
                assert!(
                    (got - want).abs() < 0.003,
                    "{name} side {side} {tone} Hz: {got} for {want}"
                );
            }
        }
        assert!(channels_were_misplaced(&path), "{name}");
    }
}
