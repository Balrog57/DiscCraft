use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::{TranscodeError, io_error};

const HEADER_BYTES: u64 = 44;
const MAX_FILE_BYTES: u64 = 4_294_967_296;
pub(crate) const MAX_DATA_BYTES: u64 = MAX_FILE_BYTES - HEADER_BYTES;
/// The most sample frames a converted sound has: as many as a stereo WAV holds (about 6.2 hours at 48 kHz).
pub(crate) const MAX_FRAMES: u64 = MAX_DATA_BYTES / 4;
/// The most bytes of samples a WAV of more than two channels holds here (M6.725): [`MAX_FRAMES`] of eight channels.
/// Past 4 GiB the header's sizes say `0xFFFFFFFF` (as a streaming writer's do) and the samples run to the end of the
/// file: a 4 GiB WAV holds only about 2 hours 4 minutes of 5.1, less than many a feature film.
const MAX_LONG_DATA_BYTES: u64 = MAX_FRAMES * 16;

const SAMPLE_RATE: u32 = 48_000;
const BITS_PER_SAMPLE: u16 = 16;

/// Streaming PCM WAV writer with fixed sizes on finish.
pub(crate) struct WavWriter {
    path: PathBuf,
    writer: BufWriter<File>,
    data_bytes: u64,
    /// Bytes of one sample frame (2 a channel).
    block: u64,
}

impl WavWriter {
    /// Create a WAV file of `channels` channels (2, or 6 for 5.1 in WAV's order: front left, front right, centre, LFE,
    /// surround left, surround right) and write a placeholder header.
    pub(crate) fn new(path: &Path, channels: u16) -> Result<Self, TranscodeError> {
        if !(1..=8).contains(&channels) {
            return Err(TranscodeError::Unsupported(format!(
                "a WAV of {channels} channels"
            )));
        }
        let file = File::create(path).map_err(|error| io_error(path, error))?;
        let mut writer = BufWriter::new(file);
        write_header(&mut writer, path, channels)?;

        Ok(Self {
            path: path.to_path_buf(),
            writer,
            data_bytes: 0,
            block: u64::from(channels) * 2,
        })
    }

    /// The most bytes of samples this WAV takes: 4 GiB of stereo, [`MAX_FRAMES`] of more channels.
    fn max_data_bytes(&self) -> u64 {
        if self.block <= 4 {
            MAX_DATA_BYTES
        } else {
            MAX_LONG_DATA_BYTES
        }
    }

    /// Append interleaved 16-bit little-endian samples.
    pub(crate) fn write_samples(&mut self, samples: &[i16]) -> Result<(), TranscodeError> {
        let bytes = u64::try_from(samples.len())
            .ok()
            .and_then(|count| count.checked_mul(2))
            .ok_or_else(|| TranscodeError::Unsupported("sample count too large".to_string()))?;

        let next = self
            .data_bytes
            .checked_add(bytes)
            .ok_or_else(|| TranscodeError::Unsupported("WAV size overflow".to_string()))?;

        if next > self.max_data_bytes() {
            return Err(TranscodeError::Unsupported(
                "WAV output exceeds 4 GiB".to_string(),
            ));
        }

        for chunk in samples.chunks(4096) {
            let capacity = chunk
                .len()
                .checked_mul(2)
                .ok_or_else(|| TranscodeError::Unsupported("WAV chunk overflow".to_string()))?;
            let mut buffer = Vec::with_capacity(capacity);

            for sample in chunk {
                buffer.extend_from_slice(&sample.to_le_bytes());
            }

            self.writer
                .write_all(&buffer)
                .map_err(|error| io_error(&self.path, error))?;
        }

        self.data_bytes = next;
        Ok(())
    }

    /// Flush data and patch RIFF and data chunk sizes.
    pub(crate) fn finish(self) -> Result<(), TranscodeError> {
        let max_data_bytes = self.max_data_bytes();
        let mut writer = self.writer;
        writer
            .flush()
            .map_err(|error| io_error(&self.path, error))?;

        if self.data_bytes > max_data_bytes {
            return Err(TranscodeError::Unsupported(
                "WAV output exceeds 4 GiB".to_string(),
            ));
        }

        // Past what the header's 32 bits say: `0xFFFFFFFF`, the samples run to the end of the file.
        let riff_size = u32::try_from(self.data_bytes.saturating_add(36)).unwrap_or(u32::MAX);
        let data_size = u32::try_from(self.data_bytes).unwrap_or(u32::MAX);

        writer
            .seek(SeekFrom::Start(4))
            .map_err(|error| io_error(&self.path, error))?;
        write_u32(&mut writer, riff_size, &self.path)?;

        writer
            .seek(SeekFrom::Start(40))
            .map_err(|error| io_error(&self.path, error))?;
        write_u32(&mut writer, data_size, &self.path)?;

        writer
            .flush()
            .map_err(|error| io_error(&self.path, error))?;
        Ok(())
    }
}

fn write_header(
    writer: &mut BufWriter<File>,
    path: &Path,
    channels: u16,
) -> Result<(), TranscodeError> {
    let block_align = channels * (BITS_PER_SAMPLE / 8);
    let byte_rate = SAMPLE_RATE * u32::from(block_align);
    writer
        .write_all(b"RIFF")
        .map_err(|error| io_error(path, error))?;
    write_u32(writer, 0, path)?;
    writer
        .write_all(b"WAVE")
        .map_err(|error| io_error(path, error))?;

    writer
        .write_all(b"fmt ")
        .map_err(|error| io_error(path, error))?;
    write_u32(writer, 16, path)?;
    write_u16(writer, 1, path)?;
    write_u16(writer, channels, path)?;
    write_u32(writer, SAMPLE_RATE, path)?;
    write_u32(writer, byte_rate, path)?;
    write_u16(writer, block_align, path)?;
    write_u16(writer, BITS_PER_SAMPLE, path)?;

    writer
        .write_all(b"data")
        .map_err(|error| io_error(path, error))?;
    write_u32(writer, 0, path)?;
    Ok(())
}

fn write_u32<W: Write>(writer: &mut W, value: u32, path: &Path) -> Result<(), TranscodeError> {
    writer
        .write_all(&value.to_le_bytes())
        .map_err(|error| io_error(path, error))
}

fn write_u16<W: Write>(writer: &mut W, value: u16, path: &Path) -> Result<(), TranscodeError> {
    writer
        .write_all(&value.to_le_bytes())
        .map_err(|error| io_error(path, error))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

    use super::WavWriter;
    use std::env;
    use std::fs;
    use std::path::PathBuf;
    use std::process;

    #[test]
    fn writes_header_and_sizes() -> Result<(), String> {
        let path = temp_path("wav");
        let _ = fs::remove_file(&path);

        {
            let mut writer = WavWriter::new(&path, 2).map_err(|error| error.to_string())?;
            writer
                .write_samples(&[0, 0, 0, 0])
                .map_err(|error| error.to_string())?;
            writer.finish().map_err(|error| error.to_string())?;
        }

        let data = fs::read(&path).map_err(|error| error.to_string())?;
        assert_eq!(data.len(), 52);
        assert_eq!(&data[0..4], b"RIFF");
        assert_eq!(&data[4..8], &44u32.to_le_bytes());
        assert_eq!(&data[8..12], b"WAVE");
        assert_eq!(&data[12..16], b"fmt ");
        assert_eq!(&data[20..22], &1u16.to_le_bytes());
        assert_eq!(&data[22..24], &2u16.to_le_bytes());
        assert_eq!(&data[24..28], &48_000u32.to_le_bytes());
        assert_eq!(&data[36..40], b"data");
        assert_eq!(&data[40..44], &8u32.to_le_bytes());

        let _ = fs::remove_file(&path);
        Ok(())
    }

    /// M6.725: a WAV of 5.1 says six channels, 12 bytes a sample frame; other counts are refused.
    #[test]
    fn a_five_one_header_says_six_channels() {
        let dir = disccraft_test_support::TempDir::new("wav-six").unwrap();
        let path = dir.join("six.wav");
        let mut writer = WavWriter::new(&path, 6).unwrap();
        writer.write_samples(&[1, 2, 3, 4, 5, 6]).unwrap();
        writer.finish().unwrap();
        let data = fs::read(&path).unwrap();
        assert_eq!(data.len(), 56);
        assert_eq!(&data[22..24], &6u16.to_le_bytes());
        assert_eq!(&data[28..32], &(48_000u32 * 12).to_le_bytes());
        assert_eq!(&data[32..34], &12u16.to_le_bytes());
        assert_eq!(&data[40..44], &12u32.to_le_bytes());
        assert!(WavWriter::new(&dir.join("none.wav"), 0).is_err());
        assert!(WavWriter::new(&dir.join("nine.wav"), 9).is_err());
    }

    fn temp_path(name: &str) -> PathBuf {
        env::temp_dir().join(format!(
            "disccraft-transcode-{}-{}.wav",
            process::id(),
            name
        ))
    }
}
