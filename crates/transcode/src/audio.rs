use std::path::{Path, PathBuf};

use filmcraft_frame::AudioBuffer;

use crate::source::Source;
use crate::wav::{MAX_DATA_BYTES, WavWriter};
use crate::{Standard, TranscodeError};

pub(crate) const SAMPLE_RATE: u32 = 48_000;
const CHUNK_FRAMES: usize = 48_000;
const CENTER_WEIGHT: f32 = 0.707;
/// A surround channel's part of its side of the stereo: −3 dB, as the centre (ITU-R BS.775's Lo / Ro downmix).
const SURROUND_WEIGHT: f32 = 0.707;

/// Extract and downmix source audio to a 48 kHz stereo WAV file, as long as `frames` pictures of `standard` (film's
/// 23.976 a second with `film`).
pub(crate) fn extract_audio(
    source: &Source,
    frames: u64,
    (standard, film): (Standard, bool),
    output_path: &Path,
) -> Result<Option<PathBuf>, TranscodeError> {
    if !source.has_audio() {
        return Ok(None);
    }

    let target_samples = target_sample_frames(frames, standard, film)
        .ok_or_else(|| TranscodeError::Unsupported("audio duration overflow".to_string()))?;

    if target_samples == 0 {
        return Ok(None);
    }

    write_audio_samples(source, target_samples, output_path)?;
    Ok(Some(output_path.to_path_buf()))
}

/// Extract and downmix exactly `sample_frames` audio frames to a WAV file.
pub(crate) fn extract_audio_samples(
    source: &Source,
    sample_frames: u64,
    output_path: &Path,
) -> Result<u64, TranscodeError> {
    if !source.has_audio() {
        return Err(TranscodeError::Unsupported(
            "input has no audio stream".to_string(),
        ));
    }

    write_audio_samples(source, sample_frames, output_path)
}

/// Convert a duration in seconds to 48 kHz sample frames, rounding up.
pub(crate) fn sample_frames_from_seconds(seconds: f64) -> Option<u64> {
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }

    let max_samples = MAX_DATA_BYTES / 4;
    let max_seconds = max_samples as f64 / f64::from(SAMPLE_RATE);

    if seconds > max_seconds {
        return None;
    }

    let scaled = seconds * f64::from(SAMPLE_RATE);
    if scaled <= 0.0 {
        return Some(0);
    }

    let rounded = scaled.ceil();
    if rounded > max_samples as f64 {
        return None;
    }

    // 0 ≤ rounded ≤ max_samples here, so the cast is exact.
    Some(rounded as u64)
}

/// Convert a FilmCraft tick duration to 48 kHz sample frames, rounding up.
pub(crate) fn sample_frames_from_ticks(ticks: i64) -> Option<u64> {
    if ticks <= 0 {
        return Some(0);
    }

    // In 128 bits: ticks times the sample rate passes 64 bits after 25 minutes.
    let ticks = u128::try_from(ticks).ok()?;
    let denominator = u128::try_from(crate::TICKS_PER_SECOND).ok()?;
    let numerator = ticks.checked_mul(u128::from(SAMPLE_RATE))?;
    let samples = u64::try_from(numerator.div_ceil(denominator)).ok()?;

    let max_samples = MAX_DATA_BYTES / 4;
    if samples > max_samples {
        return None;
    }

    Some(samples)
}

fn write_audio_samples(
    source: &Source,
    sample_frames: u64,
    output_path: &Path,
) -> Result<u64, TranscodeError> {
    let data_bytes = sample_frames
        .checked_mul(4)
        .ok_or_else(|| TranscodeError::Unsupported("audio size overflow".to_string()))?;

    if data_bytes > MAX_DATA_BYTES {
        return Err(TranscodeError::Unsupported(
            "audio output exceeds 4 GiB".to_string(),
        ));
    }

    let mut writer = WavWriter::new(output_path)?;
    let mut produced: u64 = 0;

    while produced < sample_frames {
        // Progress panel ▸ Stop: between chunks of sound.
        crate::check_stop()?;
        let remaining = sample_frames
            .checked_sub(produced)
            .ok_or_else(|| TranscodeError::Unsupported("audio remaining overflow".to_string()))?;
        let request = usize::try_from(remaining.min(CHUNK_FRAMES as u64))
            .map_err(|_| TranscodeError::Unsupported("audio chunk too large".to_string()))?;
        let start = i64::try_from(produced)
            .map_err(|_| TranscodeError::Unsupported("audio start too large".to_string()))?;

        let buffer = source.audio(start, request, SAMPLE_RATE)?;
        let written = write_audio_buffer(&mut writer, &buffer, remaining)?;

        if written == 0 {
            write_silence(&mut writer, remaining)?;
            produced = sample_frames;
            break;
        }

        produced = produced
            .checked_add(written)
            .ok_or_else(|| TranscodeError::Unsupported("audio produced overflow".to_string()))?;
    }

    writer.finish()?;
    Ok(produced)
}

/// Writes exactly `sample_frames` frames made of `sources` played one after another (a slideshow's audio clips);
/// with `looped` the sequence starts over until the length is filled, otherwise silence pads the rest.
pub(crate) fn write_audio_sequence(
    sources: &[Source],
    sample_frames: u64,
    looped: bool,
    output_path: &Path,
) -> Result<u64, TranscodeError> {
    let data_bytes = sample_frames
        .checked_mul(4)
        .ok_or_else(|| TranscodeError::Unsupported("audio size overflow".to_string()))?;
    if data_bytes > MAX_DATA_BYTES {
        return Err(TranscodeError::Unsupported(
            "audio output exceeds 4 GiB".to_string(),
        ));
    }
    let mut writer = WavWriter::new(output_path)?;
    let mut produced: u64 = 0;
    let clips: Vec<&Source> = sources.iter().filter(|source| source.has_audio()).collect();

    'passes: while produced < sample_frames && !clips.is_empty() {
        let before_pass = produced;
        for source in &clips {
            let mut position: u64 = 0;
            loop {
                crate::check_stop()?;
                let remaining = sample_frames.saturating_sub(produced);
                if remaining == 0 {
                    break 'passes;
                }
                let request =
                    usize::try_from(remaining.min(CHUNK_FRAMES as u64)).map_err(|_| {
                        TranscodeError::Unsupported("audio chunk too large".to_string())
                    })?;
                let start = i64::try_from(position).map_err(|_| {
                    TranscodeError::Unsupported("audio start too large".to_string())
                })?;
                let buffer = source.audio(start, request, SAMPLE_RATE)?;
                let written = write_audio_buffer(&mut writer, &buffer, remaining)?;
                if written == 0 {
                    // The end of this clip.
                    break;
                }
                position = position.saturating_add(written);
                produced = produced.saturating_add(written);
            }
        }
        // Not looping, or a pass that produced nothing (empty clips): stop here.
        if !looped || produced == before_pass {
            break;
        }
    }
    if produced < sample_frames {
        write_silence(&mut writer, sample_frames.saturating_sub(produced))?;
        produced = sample_frames;
    }
    writer.finish()?;
    Ok(produced)
}

fn target_sample_frames(frames: u64, standard: Standard, film: bool) -> Option<u64> {
    let (num, den) = match (standard, film) {
        (Standard::Ntsc, true) => (48_000u64.checked_mul(1_001)?, 24_000u64),
        (Standard::Ntsc, false) => (48_000u64.checked_mul(1_001)?, 30_000u64),
        (Standard::Pal, _) => (48_000u64, 25u64),
    };

    let numerator = frames.checked_mul(num)?;
    let whole = numerator / den;
    let remainder = numerator % den;

    if remainder == 0 {
        Some(whole)
    } else {
        whole.checked_add(1)
    }
}

fn write_audio_buffer(
    writer: &mut WavWriter,
    buffer: &AudioBuffer,
    limit: u64,
) -> Result<u64, TranscodeError> {
    let available = u64::try_from(buffer.frames())
        .map_err(|_| TranscodeError::Unsupported("audio frame count too large".to_string()))?;
    let count = available.min(limit);

    if count == 0 || buffer.channels.is_empty() {
        return Ok(0);
    }

    let count_usize = usize::try_from(count)
        .map_err(|_| TranscodeError::Unsupported("audio chunk too large".to_string()))?;
    let capacity = count_usize
        .checked_mul(2)
        .ok_or_else(|| TranscodeError::Unsupported("audio sample count overflow".to_string()))?;

    let mut samples = Vec::with_capacity(capacity);
    for frame in 0..count_usize {
        let [left, right] = stereo_at(buffer, frame);
        samples.push(sample_to_i16(left));
        samples.push(sample_to_i16(right));
    }

    writer.write_samples(&samples)?;
    Ok(count)
}

fn write_silence(writer: &mut WavWriter, frames: u64) -> Result<(), TranscodeError> {
    let mut remaining = frames;

    while remaining > 0 {
        let chunk = usize::try_from(remaining.min(CHUNK_FRAMES as u64))
            .map_err(|_| TranscodeError::Unsupported("silence chunk too large".to_string()))?;
        let sample_count = chunk.checked_mul(2).ok_or_else(|| {
            TranscodeError::Unsupported("silence sample count overflow".to_string())
        })?;

        let samples = vec![0i16; sample_count];
        writer.write_samples(&samples)?;

        let consumed = u64::try_from(chunk)
            .map_err(|_| TranscodeError::Unsupported("silence chunk too large".to_string()))?;
        remaining = remaining.checked_sub(consumed).ok_or_else(|| {
            TranscodeError::Unsupported("silence remaining underflow".to_string())
        })?;
    }

    Ok(())
}

/// The buffer as interleaved stereo (left, right), downmixed as the DVD audio is.
pub(crate) fn interleaved_stereo(buffer: &AudioBuffer) -> Vec<f32> {
    if buffer.channels.is_empty() {
        return Vec::new();
    }
    let frames = buffer.frames();
    let mut samples = Vec::with_capacity(frames.saturating_mul(2));
    for frame in 0..frames {
        let [left, right] = stereo_at(buffer, frame);
        samples.push(left);
        samples.push(right);
    }
    samples
}

fn stereo_at(buffer: &AudioBuffer, frame: usize) -> [f32; 2] {
    match buffer.channels.len() {
        0 => [0.0, 0.0],
        1 => {
            let value = channel(buffer, 0, frame);
            [value, value]
        }
        2 => [channel(buffer, 0, frame), channel(buffer, 1, frame)],
        count => {
            let centre = CENTER_WEIGHT * channel(buffer, 2, frame);
            let mut left = channel(buffer, 0, frame) + centre;
            let mut right = channel(buffer, 1, frame) + centre;
            // The gain of a full-scale sound in every channel of one side, which the sum is divided by so it never
            // clips (as before for the centre alone).
            let mut gain = 1.0 + CENTER_WEIGHT;
            let (pairs, back_centre) = surrounds(count);
            // Two pairs (7.1's back and side) share one surround's part.
            let share = if pairs.len() > 1 {
                SURROUND_WEIGHT * std::f32::consts::FRAC_1_SQRT_2
            } else {
                SURROUND_WEIGHT
            };
            for &(on_left, on_right) in pairs {
                left += share * channel(buffer, on_left, frame);
                right += share * channel(buffer, on_right, frame);
                gain += share;
            }
            if let Some(index) = back_centre {
                let value = share * std::f32::consts::FRAC_1_SQRT_2 * channel(buffer, index, frame);
                left += value;
                right += value;
                gain += share * std::f32::consts::FRAC_1_SQRT_2;
            }
            [left / gain, right / gain]
        }
    }
}

/// M6.724: the surround channels of a source of `count` channels, as pairs (left, right), and the back centre of 6.1,
/// in the order the decoders give the channels: WAV's (front left, front right, centre, LFE, then the back and the
/// side ones). Measured for WAV, FLAC, ALAC, AAC, Opus, Vorbis and AC-3 in Matroska and MP4 (the test
/// `a_five_one_source_keeps_its_surrounds_in_stereo`). Before, the stereo took only the fronts and the centre: the
/// surrounds were lost. Three and four channels do not tell which they are (2.1 or 3.0, quad or 3.1), so of them only
/// the third is taken, as the centre, as before. The LFE is left out, as ITU-R BS.775's downmix does.
fn surrounds(count: usize) -> (&'static [(usize, usize)], Option<usize>) {
    match count {
        // 5.0: front left, front right, centre, back left, back right.
        5 => (&[(3, 4)], None),
        // 5.1.
        6 => (&[(4, 5)], None),
        // 6.1: the back centre, then the sides.
        7 => (&[(5, 6)], Some(4)),
        // 7.1: the backs, then the sides.
        8 => (&[(4, 5), (6, 7)], None),
        _ => (&[], None),
    }
}

fn channel(buffer: &AudioBuffer, index: usize, frame: usize) -> f32 {
    buffer
        .channels
        .get(index)
        .and_then(|data| data.get(frame).copied())
        .unwrap_or(0.0)
}

/// A sample (1.0 = full scale) as 16-bit PCM. The scale is 32768, the one the decoders and the AC-3
/// encoder read 16-bit samples with, so a 16-bit source comes back bit-exact (M6.720: it was 32767,
/// which took 1 off every sample above half scale).
pub(crate) fn sample_to_i16(value: f32) -> i16 {
    if !value.is_finite() {
        return 0;
    }
    // `as` saturates; the clamp only keeps the intent visible.
    (value * 32768.0).round().clamp(-32768.0, 32767.0) as i16
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

    use super::{sample_frames_from_ticks, sample_to_i16, stereo_at};
    use filmcraft_frame::AudioBuffer;

    /// Sound longer than 25 minutes was refused ("audio duration out of range"): ticks times the sample rate
    /// overflowed 64 bits.
    #[test]
    fn hours_of_sound_have_a_length() {
        let second = crate::TICKS_PER_SECOND;
        assert_eq!(sample_frames_from_ticks(second), Some(48_000));
        assert_eq!(sample_frames_from_ticks(second + 1), Some(48_001));
        assert_eq!(
            sample_frames_from_ticks(second * 3600 * 3),
            Some(48_000 * 3600 * 3)
        );
        // More than a WAV file holds (4 GiB of 16-bit stereo: about 6.2 hours).
        assert_eq!(sample_frames_from_ticks(second * 3600 * 7), None);
        assert_eq!(sample_frames_from_ticks(i64::MAX), None);
        assert_eq!(sample_frames_from_ticks(-5), Some(0));
    }

    #[test]
    fn mono_duplicates() -> Result<(), String> {
        let buffer = AudioBuffer {
            sample_rate: 48_000,
            channels: vec![vec![0.5, -0.25]],
        };

        let [left, right] = stereo_at(&buffer, 0);
        assert!((left - 0.5).abs() < 1e-6);
        assert!((right - 0.5).abs() < 1e-6);

        let [left, right] = stereo_at(&buffer, 1);
        assert!((left + 0.25).abs() < 1e-6);
        assert!((right + 0.25).abs() < 1e-6);
        Ok(())
    }

    #[test]
    fn stereo_passthrough() -> Result<(), String> {
        let buffer = AudioBuffer {
            sample_rate: 48_000,
            channels: vec![vec![0.25], vec![-0.75]],
        };

        let [left, right] = stereo_at(&buffer, 0);
        assert!((left - 0.25).abs() < 1e-6);
        assert!((right + 0.75).abs() < 1e-6);
        Ok(())
    }

    #[test]
    fn center_downmix_scales() -> Result<(), String> {
        let buffer = AudioBuffer {
            sample_rate: 48_000,
            channels: vec![vec![1.0], vec![0.0], vec![1.0]],
        };

        let [left, right] = stereo_at(&buffer, 0);
        assert!((left - 1.0).abs() < 1e-3);
        assert!((right - 0.414).abs() < 1e-3);
        Ok(())
    }

    #[test]
    fn extra_channels_ignore_surround() -> Result<(), String> {
        let buffer = AudioBuffer {
            sample_rate: 48_000,
            channels: vec![vec![1.0], vec![1.0], vec![1.0], vec![1.0]],
        };

        let [left, right] = stereo_at(&buffer, 0);
        assert!((left - 1.0).abs() < 1e-3);
        assert!((right - 1.0).abs() < 1e-3);
        Ok(())
    }

    /// M6.724: 5.1's surrounds go to their sides at −3 dB (they were lost), the LFE nowhere, and nothing clips.
    #[test]
    fn five_one_folds_its_surrounds() {
        let one = |index: usize| {
            let mut channels = vec![vec![0.0_f32]; 6];
            channels[index] = vec![1.0];
            stereo_at(
                &AudioBuffer {
                    sample_rate: 48_000,
                    channels,
                },
                0,
            )
        };
        let gain = 1.0 + 0.707 + 0.707;
        let [left, right] = one(4);
        assert!((left - 0.707 / gain).abs() < 1e-4, "{left}");
        assert!(right.abs() < 1e-6);
        let [left, right] = one(5);
        assert!(left.abs() < 1e-6);
        assert!((right - 0.707 / gain).abs() < 1e-4, "{right}");
        assert_eq!(one(3), [0.0, 0.0], "the LFE is left out");
        let [left, right] = one(2);
        assert!((left - right).abs() < 1e-6 && (left - 0.707 / gain).abs() < 1e-4);
        let full = stereo_at(
            &AudioBuffer {
                sample_rate: 48_000,
                channels: vec![vec![1.0]; 6],
            },
            0,
        );
        assert!(
            full.iter().all(|side| (side - 1.0).abs() < 1e-4),
            "{full:?}"
        );
    }

    /// M6.724: a 5.1 source made by ffmpeg (the oracle) in the formats whose decoders give its channels: each
    /// surround's tone comes out on its own side of the converted stereo, with the front's, and the centre's on both.
    /// Checks the channel order [`super::surrounds`] counts on.
    #[test]
    fn a_five_one_source_keeps_its_surrounds_in_stereo() {
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("skipped: no ffmpeg");
            return;
        };
        let dir = disccraft_test_support::TempDir::new("fold-five-one").unwrap();
        // Front left 300 Hz, front right 500, centre 700, LFE 60, surround left 1100, surround right 1300.
        let six = "aevalsrc=0.3*sin(2*PI*300*t)|0.3*sin(2*PI*500*t)|0.3*sin(2*PI*700*t)|0.3*sin(2*PI*60*t)|\
                   0.3*sin(2*PI*1100*t)|0.3*sin(2*PI*1300*t):s=48000:d=2:c=5.1";
        let level = |samples: &[f32], freq: f64| {
            let w = std::f64::consts::TAU * freq / 48_000.0;
            let c = 2.0 * w.cos();
            let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
            for &x in samples {
                let s0 = f64::from(x) + c * s1 - s2;
                s2 = s1;
                s1 = s0;
            }
            (s1 * s1 + s2 * s2 - c * s1 * s2).sqrt() * 2.0 / samples.len() as f64
        };
        for (name, codec) in [
            ("six.m4a", ["-c:a", "aac", "-b:a", "384k"]),
            ("six.mka", ["-c:a", "libopus", "-b:a", "384k"]),
            ("six.flac", ["-c:a", "flac", "-sample_fmt", "s16"]),
        ] {
            let source = dir.join(name);
            let made = std::process::Command::new(&ffmpeg)
                .args(["-v", "error", "-y", "-f", "lavfi", "-i", six])
                .args(codec)
                .arg(&source)
                .status()
                .unwrap();
            if !made.success() {
                eprintln!("skipped {name}: ffmpeg could not make it");
                continue;
            }
            let wav = dir.join(format!("{name}.wav"));
            crate::transcode_audio(&source, &wav, Some(1.5)).unwrap();
            let bytes = std::fs::read(&wav).unwrap();
            let data = bytes.windows(4).position(|tag| tag == b"data").unwrap() + 8;
            // Half a second from the middle, past the codecs' start.
            let frames: Vec<[f32; 2]> = bytes[data..]
                .as_chunks::<4>()
                .0
                .iter()
                .skip(24_000)
                .take(24_000)
                .map(|&[l0, l1, r0, r1]| {
                    let side = |low, high| f32::from(i16::from_le_bytes([low, high])) / 32768.0;
                    [side(l0, l1), side(r0, r1)]
                })
                .collect();
            let left: Vec<f32> = frames.iter().map(|frame| frame[0]).collect();
            let right: Vec<f32> = frames.iter().map(|frame| frame[1]).collect();
            // 0.3 at 0.707 / 2.414 is about 0.088.
            for (side, has, lacks) in [
                ("left", &left, [500.0, 1300.0]),
                ("right", &right, [300.0, 1100.0]),
            ] {
                let surround = if side == "left" { 1100.0 } else { 1300.0 };
                let front = if side == "left" { 300.0 } else { 500.0 };
                for freq in [front, surround, 700.0] {
                    assert!(
                        level(has, freq) > 0.05,
                        "{name} {side} {freq} Hz: {}",
                        level(has, freq)
                    );
                }
                for freq in lacks {
                    assert!(
                        level(has, freq) < 0.01,
                        "{name} {side} has {freq} Hz: {}",
                        level(has, freq)
                    );
                }
                assert!(level(has, 60.0) < 0.01, "{name} {side} has the LFE");
            }
        }
    }

    /// M6.724: 7.1's back and side surrounds share one surround's part; 6.1's back centre goes to both sides.
    #[test]
    fn seven_one_and_six_one_fold_their_surrounds() {
        let full = |count: usize| {
            stereo_at(
                &AudioBuffer {
                    sample_rate: 48_000,
                    channels: vec![vec![1.0]; count],
                },
                0,
            )
        };
        for count in [5, 7, 8] {
            let sides = full(count);
            assert!(
                sides.iter().all(|side| (side - 1.0).abs() < 1e-4),
                "{count}: {sides:?}"
            );
        }
        let mut channels = vec![vec![0.0_f32]; 8];
        channels[6] = vec![1.0];
        let [left, right] = stereo_at(
            &AudioBuffer {
                sample_rate: 48_000,
                channels,
            },
            0,
        );
        assert!(left > 0.15 && right.abs() < 1e-6, "{left} {right}");
        let mut channels = vec![vec![0.0_f32]; 7];
        channels[4] = vec![1.0];
        let [left, right] = stereo_at(
            &AudioBuffer {
                sample_rate: 48_000,
                channels,
            },
            0,
        );
        assert!(left > 0.1 && (left - right).abs() < 1e-6, "{left} {right}");
    }

    #[test]
    fn sample_clamping() {
        assert_eq!(sample_to_i16(1.0), 32767);
        assert_eq!(sample_to_i16(2.0), 32767);
        assert_eq!(sample_to_i16(-1.0), -32768);
        assert_eq!(sample_to_i16(-2.0), -32768);
        assert_eq!(sample_to_i16(f32::NAN), 0);
        assert_eq!(sample_to_i16(f32::INFINITY), 0);
        assert_eq!(sample_to_i16(f32::NEG_INFINITY), 0);
    }

    /// M6.720: every 16-bit value read as value / 32768 comes back as itself (with 32767 as the
    /// scale, every sample above half scale lost 1).
    #[test]
    fn sixteen_bit_samples_come_back_bit_exact() {
        for value in i16::MIN..=i16::MAX {
            assert_eq!(
                sample_to_i16(f32::from(value) / 32768.0),
                value,
                "sample {value}"
            );
        }
    }
}
