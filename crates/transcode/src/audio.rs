use std::path::{Path, PathBuf};

use filmcraft_frame::AudioBuffer;

use crate::source::Source;
use crate::wav::{MAX_DATA_BYTES, MAX_FRAMES, WavWriter};
use crate::{Standard, TranscodeError};

pub(crate) const SAMPLE_RATE: u32 = 48_000;
const CHUNK_FRAMES: usize = 48_000;
const CENTER_WEIGHT: f32 = 0.707;
/// A surround channel's part of its side of the stereo: −3 dB, as the centre (ITU-R BS.775's Lo / Ro downmix).
const SURROUND_WEIGHT: f32 = 0.707;

/// The channels of a converted sound's WAV (M6.725).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fold {
    /// Stereo: every source folded to two channels, a mono one on both (a DVD menu's sound, a slideshow's).
    #[default]
    Stereo,
    /// 5.1 (six channels in WAV's order: front left, front right, centre, LFE, surround left, surround right) for a
    /// source of five to eight channels, stereo for any other: a title's sound, made Dolby Digital 3/2 + LFE. 5.0 gets
    /// a silent LFE; 6.1's back centre goes into both surrounds at −3 dB; 7.1's back and side surrounds of a side go
    /// into its surround, each at −3 dB (as they share one surround's part of the stereo, M6.724).
    FiveOne,
}

/// The channels of the WAV a source of `source_channels` channels is converted to.
pub(crate) fn wav_channels(source_channels: usize, fold: Fold) -> u16 {
    match fold {
        Fold::FiveOne if (5..=8).contains(&source_channels) => 6,
        _ => 2,
    }
}

/// Extract and downmix source audio to a 48 kHz WAV file (stereo, or 5.1 as `fold` says), as long as `frames`
/// pictures of `standard` (film's 23.976 a second with `film`).
pub(crate) fn extract_audio(
    source: &Source,
    frames: u64,
    (standard, film): (Standard, bool),
    output_path: &Path,
    fold: Fold,
) -> Result<Option<PathBuf>, TranscodeError> {
    if !source.has_audio() {
        return Ok(None);
    }

    let target_samples = target_sample_frames(frames, standard, film)
        .ok_or_else(|| TranscodeError::Unsupported("audio duration overflow".to_string()))?;

    if target_samples == 0 {
        return Ok(None);
    }

    write_audio_samples(source, target_samples, output_path, fold)?;
    Ok(Some(output_path.to_path_buf()))
}

/// Extract and downmix exactly `sample_frames` audio frames to a WAV file (stereo, or 5.1 as `fold` says).
pub(crate) fn extract_audio_samples(
    source: &Source,
    sample_frames: u64,
    output_path: &Path,
    fold: Fold,
) -> Result<u64, TranscodeError> {
    if !source.has_audio() {
        return Err(TranscodeError::Unsupported(
            "input has no audio stream".to_string(),
        ));
    }

    write_audio_samples(source, sample_frames, output_path, fold)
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
    fold: Fold,
) -> Result<u64, TranscodeError> {
    // As long as a stereo WAV holds (one of 5.1 that long passes 4 GiB: see `crate::wav`).
    if sample_frames > MAX_FRAMES {
        return Err(TranscodeError::Unsupported(
            "audio output exceeds 4 GiB".to_string(),
        ));
    }

    let channels = wav_channels(source.audio_channels(), fold);
    let mut writer = WavWriter::new(output_path, channels)?;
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
        let written = write_audio_buffer(&mut writer, &buffer, remaining, channels)?;

        if written == 0 {
            write_silence(&mut writer, remaining, channels)?;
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
/// with `looped` the sequence starts over until the length is filled, otherwise silence pads the rest. Stereo,
/// whatever the clips are (M6.725: a slideshow's sound stays stereo).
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
    let mut writer = WavWriter::new(output_path, 2)?;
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
                let written = write_audio_buffer(&mut writer, &buffer, remaining, 2)?;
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
        write_silence(&mut writer, sample_frames.saturating_sub(produced), 2)?;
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

/// Writes up to `limit` frames of `buffer` as `channels` channels (2, or 6: [`five_one_at`]); the frames written.
fn write_audio_buffer(
    writer: &mut WavWriter,
    buffer: &AudioBuffer,
    limit: u64,
    channels: u16,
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
        .checked_mul(usize::from(channels))
        .ok_or_else(|| TranscodeError::Unsupported("audio sample count overflow".to_string()))?;

    let mut samples = Vec::with_capacity(capacity);
    for frame in 0..count_usize {
        if channels == 6 {
            samples.extend(five_one_at(buffer, frame).map(sample_to_i16));
        } else {
            samples.extend(stereo_at(buffer, frame).map(sample_to_i16));
        }
    }

    writer.write_samples(&samples)?;
    Ok(count)
}

fn write_silence(writer: &mut WavWriter, frames: u64, channels: u16) -> Result<(), TranscodeError> {
    let mut remaining = frames;

    while remaining > 0 {
        let chunk = usize::try_from(remaining.min(CHUNK_FRAMES as u64))
            .map_err(|_| TranscodeError::Unsupported("silence chunk too large".to_string()))?;
        let sample_count = chunk.checked_mul(usize::from(channels)).ok_or_else(|| {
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

/// M6.725: frame `frame` of a source of five to eight channels as 5.1, in WAV's order (front left, front right,
/// centre, LFE, surround left, surround right). The fronts, the centre and the LFE stay as they are (5.0 has no LFE: it
/// is silent); the surrounds are [`surrounds`]' pairs, two of them (7.1's back and side) each at −3 dB, and 6.1's back
/// centre goes into both at −3 dB, as in the stereo fold ([`stereo_at`]). Nothing is scaled down for the rare moment
/// two full-scale surrounds add up past full scale: the sample is clamped then ([`sample_to_i16`]). A buffer of
/// another count (its stream said otherwise) puts its stereo on the fronts.
fn five_one_at(buffer: &AudioBuffer, frame: usize) -> [f32; 6] {
    let at = |index: usize| channel(buffer, index, frame);
    let count = buffer.channels.len();
    if !(5..=8).contains(&count) {
        let [left, right] = stereo_at(buffer, frame);
        return [left, right, 0.0, 0.0, 0.0, 0.0];
    }
    let (pairs, back_centre) = surrounds(count);
    let share = if pairs.len() > 1 {
        std::f32::consts::FRAC_1_SQRT_2
    } else {
        1.0
    };
    let (mut left, mut right) = (0.0_f32, 0.0_f32);
    for &(on_left, on_right) in pairs {
        left += share * at(on_left);
        right += share * at(on_right);
    }
    if let Some(index) = back_centre {
        let value = std::f32::consts::FRAC_1_SQRT_2 * at(index);
        left += value;
        right += value;
    }
    // 5.0's fourth channel is a surround, not the LFE.
    let lfe = if count >= 6 { at(3) } else { 0.0 };
    [at(0), at(1), at(2), lfe, left, right]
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

    use super::{
        Fold, five_one_at, sample_frames_from_ticks, sample_to_i16, stereo_at, wav_channels,
    };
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

    /// M6.725: 5.0, 5.1, 6.1 and 7.1 as 5.1 (WAV's order): the fronts, the centre and the LFE as they are (5.0's LFE
    /// silent), 6.1's back centre in both surrounds at −3 dB, 7.1's back and side of a side each at −3 dB in its
    /// surround; another count's stereo on the fronts. Only 5 to 8 channels are kept 5.1.
    #[test]
    fn five_to_eight_channels_fold_to_five_one() {
        let one = |count: usize, index: usize| {
            let mut channels = vec![vec![0.0_f32]; count];
            channels[index] = vec![0.5];
            five_one_at(
                &AudioBuffer {
                    sample_rate: 48_000,
                    channels,
                },
                0,
            )
        };
        let h = 0.5 * std::f32::consts::FRAC_1_SQRT_2;
        let near =
            |got: [f32; 6], want: [f32; 6]| got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
        // 5.0: front left, front right, centre, back left, back right.
        for (index, want) in [
            (0, [0.5, 0.0, 0.0, 0.0, 0.0, 0.0]),
            (2, [0.0, 0.0, 0.5, 0.0, 0.0, 0.0]),
            (3, [0.0, 0.0, 0.0, 0.0, 0.5, 0.0]),
            (4, [0.0, 0.0, 0.0, 0.0, 0.0, 0.5]),
        ] {
            assert!(
                near(one(5, index), want),
                "5.0 {index}: {:?}",
                one(5, index)
            );
        }
        // 5.1 as it is.
        for index in 0..6 {
            let mut want = [0.0; 6];
            want[index] = 0.5;
            assert!(
                near(one(6, index), want),
                "5.1 {index}: {:?}",
                one(6, index)
            );
        }
        // 6.1: front left, front right, centre, LFE, back centre, side left, side right.
        assert!(near(one(7, 3), [0.0, 0.0, 0.0, 0.5, 0.0, 0.0]));
        assert!(
            near(one(7, 4), [0.0, 0.0, 0.0, 0.0, h, h]),
            "{:?}",
            one(7, 4)
        );
        assert!(near(one(7, 5), [0.0, 0.0, 0.0, 0.0, 0.5, 0.0]));
        assert!(near(one(7, 6), [0.0, 0.0, 0.0, 0.0, 0.0, 0.5]));
        // 7.1: …, back left, back right, side left, side right.
        assert!(
            near(one(8, 4), [0.0, 0.0, 0.0, 0.0, h, 0.0]),
            "{:?}",
            one(8, 4)
        );
        assert!(near(one(8, 5), [0.0, 0.0, 0.0, 0.0, 0.0, h]));
        assert!(near(one(8, 6), [0.0, 0.0, 0.0, 0.0, h, 0.0]));
        assert!(near(one(8, 7), [0.0, 0.0, 0.0, 0.0, 0.0, h]));
        // Stereo in a buffer of another count: on the fronts.
        assert!(near(one(2, 1), [0.0, 0.5, 0.0, 0.0, 0.0, 0.0]));
        for count in [1, 2, 3, 4, 9, 12] {
            assert_eq!(wav_channels(count, Fold::FiveOne), 2, "{count}");
            assert_eq!(wav_channels(count, Fold::Stereo), 2, "{count}");
        }
        for count in 5..=8 {
            assert_eq!(wav_channels(count, Fold::FiveOne), 6, "{count}");
            assert_eq!(wav_channels(count, Fold::Stereo), 2, "{count}");
        }
    }

    /// M6.725: 5.0, 5.1 and 7.1 sources made by ffmpeg (the oracle; FLAC, whose decoder gives WAV's order) are
    /// converted to WAVs of 5.1 whose every channel has its own tones and no other's; the same sources folded for a
    /// menu stay stereo.
    #[test]
    fn surround_sources_become_five_one_wavs() {
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("skipped: no ffmpeg");
            return;
        };
        let dir = disccraft_test_support::TempDir::new("five-one-wav").unwrap();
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
        let all = [300.0, 500.0, 700.0, 60.0, 1100.0, 1300.0, 1700.0, 1900.0];
        // Each source's layout, its tones (one a channel, in WAV's order) and the tones each 5.1 channel has.
        let cases: [(&str, usize, [&[f64]; 6]); 3] = [
            (
                "5.0",
                5,
                [&[300.0], &[500.0], &[700.0], &[], &[60.0], &[1100.0]],
            ),
            (
                "5.1",
                6,
                [&[300.0], &[500.0], &[700.0], &[60.0], &[1100.0], &[1300.0]],
            ),
            (
                "7.1",
                8,
                [
                    &[300.0],
                    &[500.0],
                    &[700.0],
                    &[60.0],
                    &[1100.0, 1700.0],
                    &[1300.0, 1900.0],
                ],
            ),
        ];
        for (layout, count, wanted) in cases {
            let expression: Vec<String> = all[..count]
                .iter()
                .map(|freq| format!("0.3*sin(2*PI*{freq}*t)"))
                .collect();
            let source = dir.join(format!("{layout}.flac"));
            let made = std::process::Command::new(&ffmpeg)
                .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
                .arg(format!(
                    "aevalsrc={}:s=48000:d=2:c={layout}",
                    expression.join("|")
                ))
                .args(["-c:a", "flac", "-sample_fmt", "s16"])
                .arg(&source)
                .status()
                .unwrap();
            assert!(made.success(), "{layout}");
            assert_eq!(crate::converted_channels(&source, 0), 6, "{layout}");
            let wav = dir.join(format!("{layout}.wav"));
            crate::transcode_audio_stream(&source, 0, &wav, Some(1.5), Fold::FiveOne).unwrap();
            let bytes = std::fs::read(&wav).unwrap();
            assert_eq!(&bytes[22..24], &6u16.to_le_bytes(), "{layout}");
            let data = bytes.windows(4).position(|tag| tag == b"data").unwrap() + 8;
            let frames: Vec<[f32; 6]> = bytes[data..]
                .as_chunks::<12>()
                .0
                .iter()
                .skip(24_000)
                .take(24_000)
                .map(|frame| {
                    let (samples, _) = frame.as_chunks::<2>();
                    std::array::from_fn(|c| f32::from(i16::from_le_bytes(samples[c])) / 32768.0)
                })
                .collect();
            for (index, has) in wanted.iter().enumerate() {
                let channel: Vec<f32> = frames.iter().map(|frame| frame[index]).collect();
                for &freq in &all[..count] {
                    let found = level(&channel, freq);
                    if has.contains(&freq) {
                        // 0.3, or 0.3 at −3 dB for 7.1's surrounds.
                        assert!(found > 0.19, "{layout} channel {index} {freq} Hz: {found}");
                    } else {
                        assert!(
                            found < 0.01,
                            "{layout} channel {index} has {freq} Hz: {found}"
                        );
                    }
                }
            }
            // For a menu: stereo.
            let stereo = dir.join(format!("{layout}-menu.wav"));
            crate::transcode_audio(&source, &stereo, Some(0.5)).unwrap();
            assert_eq!(
                &std::fs::read(&stereo).unwrap()[22..24],
                &2u16.to_le_bytes()
            );
        }
        // A stereo source stays stereo.
        let source = dir.join("stereo.flac");
        let made = std::process::Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg("aevalsrc=0.3*sin(2*PI*300*t)|0.3*sin(2*PI*500*t):s=48000:d=1:c=stereo")
            .arg(&source)
            .status()
            .unwrap();
        assert!(made.success());
        assert_eq!(crate::converted_channels(&source, 0), 2);
        let wav = dir.join("stereo.wav");
        crate::transcode_audio_stream(&source, 0, &wav, None, Fold::FiveOne).unwrap();
        assert_eq!(&std::fs::read(&wav).unwrap()[22..24], &2u16.to_le_bytes());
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
