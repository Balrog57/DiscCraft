//! Decode whole native FLAC tracks to Blu-ray LPCM without changing their samples.
//! FLAC's sample widths and channel ordering are documented in RFC 9639, sections 8.2 and 9.1.

use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use craft_audio::pcm_export::{self, PcmContainer, SampleFormat as WavFormat};
use craft_audio::{CodecId, Container, Decoder, SampleFormat, Speaker};
use disccraft_m2tsmux::{LpcmSource, bd_lpcm_layout};

use crate::{TranscodeError, check_stop, io_error, sound_file::open_decoder};

/// Whether the file at `path` is a native FLAC file, whatever its name (M6.1089), as the import goes by what is in a file: it
/// starts with `fLaC` (RFC 9639, section 6), after an ID3v2 tag where a tagging program wrote one.
#[must_use]
pub fn is_flac(path: &Path) -> bool {
    starts_with_flac(path).unwrap_or(false)
}

fn starts_with_flac(path: &Path) -> std::io::Result<bool> {
    let mut file = File::open(path)?;
    let mut marker = [0; 4];
    file.read_exact(&mut marker)?;
    if marker.starts_with(b"ID3") {
        // The rest of the tag's header: its version, its flags, and the size of what follows in 7 bits a byte.
        let mut rest = [0; 6];
        file.read_exact(&mut rest)?;
        let [_, flags, size @ ..] = rest;
        let size = size
            .iter()
            .fold(0, |size, byte| size << 7 | u64::from(byte & 0x7F));
        let footer = if flags & 0x10 == 0 { 0 } else { 10 };
        file.seek(SeekFrom::Start(10 + size + footer))?;
        file.read_exact(&mut marker)?;
    }
    Ok(marker == *b"fLaC")
}

/// A whole FLAC track that can be represented exactly by the current Blu-ray LPCM writer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BluRayFlac {
    channels: u16,
    rate: u32,
    bits: u16,
    mask: u32,
    frames: u64,
    bitrate: u32,
}

impl BluRayFlac {
    /// Probe a standalone FLAC. Sources that need resampling, mixing or RF64 use the ordinary audio path.
    #[must_use]
    pub fn probe(path: &Path) -> Option<Self> {
        if !is_flac(path) {
            return None;
        }
        Self::from_decoder(&open_decoder(path, Some("flac")).ok()?)
    }

    fn from_decoder(decoder: &Decoder<'_>) -> Option<Self> {
        let info = decoder.info();
        if info.container != Container::Flac
            || info.codec != CodecId::Flac
            || !decoder.length_known()
            || info.frames == 0
            || !matches!(info.sample_rate, 48_000 | 96_000 | 192_000)
        {
            return None;
        }
        let bits = match info.sample_format {
            SampleFormat::Int16 => 16,
            SampleFormat::Int24 => 24,
            _ => return None,
        };
        let mask = info.layout.mask()?;
        let stereo = Speaker::FrontLeft.mask_bit() | Speaker::FrontRight.mask_bit();
        if (info.channels == 1 && mask != Speaker::FrontCenter.mask_bit())
            || (info.channels == 2 && mask != stereo)
        {
            return None;
        }
        let (_, order) = bd_lpcm_layout(u8::try_from(info.channels).ok()?, mask)?;
        if order
            .iter()
            .any(|slot| !matches!(slot, LpcmSource::Channel(_)))
        {
            return None;
        }
        let stored = u64::try_from(order.len().next_multiple_of(2)).ok()?;
        let bitrate = stored * u64::from(info.sample_rate) * u64::from(bits);
        if bitrate > disccraft_psmux::es::BD_LPCM_MAX_BITRATE {
            return None;
        }
        let format = Self {
            channels: info.channels,
            rate: info.sample_rate,
            bits,
            mask,
            frames: info.frames,
            bitrate: u32::try_from(bitrate).ok()?,
        };
        // The current disc WAV reader takes RIFF, not RF64.
        format.header()?;
        Some(format)
    }

    /// The elementary stream bitrate, including any silent padding channel.
    #[must_use]
    pub fn bitrate(self) -> u32 {
        self.bitrate
    }

    fn wav_format(self) -> WavFormat {
        if self.bits == 16 {
            WavFormat::Int16
        } else {
            WavFormat::Int24
        }
    }

    fn header(self) -> Option<Vec<u8>> {
        let mut header = pcm_export::header(
            PcmContainer::Wav,
            self.channels,
            self.rate,
            self.wav_format(),
            self.frames,
        )
        .ok()?;
        if header.get(..4)? != b"RIFF" {
            return None;
        }
        // The shared writer uses a default speaker mask. The extensible fmt chunk stores it at byte 40.
        if self.channels > 2 {
            header
                .get_mut(40..44)?
                .copy_from_slice(&self.mask.to_le_bytes());
        }
        Some(header)
    }

    /// Write the decoded samples to a new WAV for the native disc muxer.
    ///
    /// # Errors
    ///
    /// The file might have changed, contain damaged frames, or fail to read or write.
    pub fn write_wav(self, input: &Path, output: &Path) -> Result<(), TranscodeError> {
        let mut decoder = open_decoder(input, Some("flac"))
            .map_err(|error| TranscodeError::Decode(error.to_string()))?;
        if Self::from_decoder(&decoder) != Some(self) {
            return Err(TranscodeError::Decode(
                "FLAC format changed before export".into(),
            ));
        }
        let header = self
            .header()
            .ok_or_else(|| TranscodeError::Unsupported("FLAC needs an RF64 WAV".into()))?;
        let mut writer = BufWriter::new(File::create(output).map_err(|err| io_error(output, err))?);
        let write_error = |err| io_error(output, err);
        writer.write_all(&header).map_err(write_error)?;

        let sample_bytes = self.wav_format().bytes();
        // FLAC's signed integer samples decode as f32 divided by a power of two.
        // Invert that scale exactly, including the negative full-scale sample.
        let scale = (1_u32 << (self.bits - 1)) as f32;
        let mut frames = 0u64;
        let mut bytes = Vec::new();
        loop {
            check_stop()?;
            let Some(block) = decoder
                .next_block()
                .map_err(|error| TranscodeError::Decode(error.to_string()))?
            else {
                break;
            };
            frames = frames.saturating_add(block.frames() as u64);
            if frames > self.frames
                || block.sample_rate != self.rate
                || block.num_channels() != self.channels
            {
                return Err(TranscodeError::Decode(
                    "FLAC blocks disagree with the stream format".into(),
                ));
            }
            bytes.clear();
            for sample in block.interleaved() {
                let value = (sample * scale).round() as i32;
                let sample = value.to_le_bytes();
                if let Some(sample) = sample.get(..sample_bytes) {
                    bytes.extend_from_slice(sample);
                }
            }
            writer.write_all(&bytes).map_err(write_error)?;
        }
        if frames != self.frames || decoder.info().damaged > 0 {
            return Err(TranscodeError::Decode(
                "FLAC has missing or damaged frames".into(),
            ));
        }
        writer
            .write_all(pcm_export::pad(
                self.frames,
                self.channels,
                self.wav_format(),
            ))
            .map_err(write_error)?;
        writer.flush().map_err(write_error)
    }
}
