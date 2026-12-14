//! Compare the original FLAC samples with the LPCM intermediate read by the disc muxer.

use std::{path::Path, process::Command};

use disccraft_test_support::{TempDir, ffmpeg};
use disccraft_transcode::BluRayFlac;

fn make_flac(
    ffmpeg: &Path,
    path: &Path,
    signal: &str,
    format: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let output = Command::new(ffmpeg)
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            signal,
            "-c:a",
            "flac",
            "-sample_fmt",
            format,
        ])
        .arg(path)
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

fn pcm(ffmpeg: &Path, path: &Path) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let output = Command::new(ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "s24le", "-c:a", "pcm_s24le", "-"])
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output.stdout)
}

#[test]
fn preserves_24_bit_multichannel_and_16_bit_stereo_flac() -> Result<(), Box<dyn std::error::Error>>
{
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found: skipped");
        return Ok(());
    };
    let dir = TempDir::new("bd-flac-lpcm")?;
    for (name, signal, format, bitrate) in [
        (
            "surround",
            "aevalsrc=-1|0.99|0.3|-0.2|0.15|-0.125|0.09|-0.055:c=7.1:s=96000:d=0.1",
            "s32",
            18_432_000,
        ),
        (
            "stereo",
            "aevalsrc=-1|0.99:c=stereo:s=48000:d=0.1",
            "s16",
            1_536_000,
        ),
    ] {
        let input = dir.path().join(format!("{name}.flac"));
        let output = input.with_extension("wav");
        make_flac(&ffmpeg, &input, signal, format)?;
        let flac = BluRayFlac::probe(&input).ok_or("compatible FLAC was rejected")?;
        assert_eq!(flac.bitrate(), bitrate);
        // M6.1089: one with another name too, and after a tag of the kind MP3 files have (here 3 bytes of padding).
        let renamed = dir.path().join(format!("{name}.bin"));
        std::fs::copy(&input, &renamed)?;
        assert_eq!(BluRayFlac::probe(&renamed), Some(flac));
        let mut tagged = b"ID3\x04\0\0\0\0\0\x03\0\0\0".to_vec();
        tagged.extend(std::fs::read(&input)?);
        std::fs::write(&renamed, tagged)?;
        assert!(disccraft_transcode::is_flac(&renamed));
        flac.write_wav(&input, &output)?;
        assert!(
            pcm(&ffmpeg, &input)? == pcm(&ffmpeg, &output)?,
            "PCM differs for {name}"
        );
        let bytes = std::fs::read(output)?;
        assert!(disccraft_psmux::es::parse_wav_for_bd(&bytes).is_ok());
    }
    Ok(())
}

#[test]
fn leaves_out_of_profile_flac_to_the_existing_transcoder() -> Result<(), Box<dyn std::error::Error>>
{
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found: skipped");
        return Ok(());
    };
    let dir = TempDir::new("bd-invalid-flac-lpcm")?;
    let input = dir.path().join("44k.flac");
    make_flac(&ffmpeg, &input, "sine=r=44100:d=0.1", "s16")?;
    assert!(BluRayFlac::probe(&input).is_none() && disccraft_transcode::is_flac(&input));
    // What another file is called does not make it one.
    let wav = dir.path().join("sound.flac");
    std::fs::write(&wav, b"RIFF\x04\0\0\0WAVE")?;
    assert!(!disccraft_transcode::is_flac(&wav));
    assert!(!disccraft_transcode::is_flac(&dir.path().join("gone.flac")));
    Ok(())
}
