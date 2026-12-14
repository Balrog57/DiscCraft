//! A sound file read a block at a time (M6.583): AIFF, AAC (ADTS), MPEG audio (MP1 / MP2 / MP3), AC-3 / E-AC-3,
//! FLAC and, since M6.584, Ogg Vorbis / Opus without video, decoded with craft-audio's streaming `Decoder`. The media reader's source for such a file decodes all of it
//! when it is opened and keeps it while the file is open (measured: a 10-minute stereo file 275 to 400 MB, a
//! feature-length soundtrack over 1 GB). Here the native formats read their packets from the file as they are decoded
//! (an index of a few dozen bytes a packet); FLAC and Vorbis go through symphonia, which keeps the compressed file, a
//! fraction of its sound. The samples are the same as the media reader's: it decodes these formats with craft-audio too.
//!
//! Ogg came in with M6.584: craft-audio's decoder sought Ogg Vorbis half a block late and Ogg Opus with too little
//! pre-roll; the fixes (storytold/craft-libs PRs #4662 and #4660) are on the mOqOm fork DiscCraft patches craft-audio
//! to. An Ogg file with Theora video stays with the media reader and DiscCraft's own Theora (M6.567). WAV, MP4 and
//! Matroska stay with the media reader, which already reads them as they are played, and so does CAF, whose seeks
//! craft-audio documents as not sample-exact.
//!
//! Sound is decoded forward from where it is asked for: a read that continues the last one goes on decoding, any other
//! seeks, sample-exact. A few readers are kept, so the monitor playing a file and its waveform being drawn do not make
//! each other seek. A rate other than the file's is made by band-limited interpolation (`crate::rate`, M6.722; it was
//! linear between two samples, as the media reader's), each output sample placed exactly (its position in the file a
//! fraction of whole numbers).

use std::fs::File;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use craft_audio::{Container, DecodeOptions, Decoder, ReadSeekSource, SampleFormat};
use filmcraft_frame::{AudioBuffer, VideoFrame};
use filmcraft_media::reader::SharedReader;
use filmcraft_media::{
    AudioStreamInfo, FrameRequest, MediaError, MediaInfo, MediaKind, MediaSource,
};
use filmcraft_time::Tick;

use crate::TICKS_PER_SECOND;
use crate::speakers::{Mix, Speakers, widest};

/// Readers kept open on one file.
const READERS: usize = 3;
/// How far past a reader's position a read may start and still be decoded up to instead of sought: decoding a second
/// costs less than a seek's preroll.
const AHEAD_SECONDS: u64 = 1;
/// The most channels a file may have.
const MAX_CHANNELS: usize = 64;
/// The start of a Theora identification header (its packet type and name), in an Ogg stream's first page.
const THEORA_HEADER: &[u8] = b"\x80theora";

/// Opens `path` as a sound file read a block at a time, when it is one of the formats this reads (by its first bytes,
/// `head`, and its extension) and craft-audio can decode it. `None` leaves it to the media reader.
pub(crate) fn open(
    name: &str,
    path: &Path,
    reader: &SharedReader,
    head: &[u8],
) -> Option<Arc<dyn MediaSource>> {
    let ext = path.extension().and_then(|ext| ext.to_str());
    // M6.825: MP3 (or MP2) in a WAV file, M6.961: or Dolby Digital, read as the file of it that the WAV holds.
    if let Some((stream, extension)) = crate::own_sound::stream_in_wave(reader, head) {
        return SoundFile::open(name, Held::Part(Arc::new(stream), extension))
            .ok()
            .map(|sound| Arc::new(sound) as Arc<dyn MediaSource>);
    }
    let container = craft_audio::detect_container(head, ext)?;
    let wanted = match container {
        Container::Aiff
        | Container::Adts
        | Container::MpegAudio
        | Container::Ac3
        | Container::Flac
        // M6.825: the CAF files `crate::own_sound` does not read (AAC, Apple Lossless).
        | Container::Caf => true,
        // Every stream's first page comes before the rest of an Ogg file, so the head names a Theora stream.
        Container::Ogg => !contains(head, THEORA_HEADER),
        _ => false,
    };
    if !wanted {
        return None;
    }
    // M6.856: an AAC file whose channels change.
    if container == Container::Adts
        && let Some(parted) = crate::parted_aac::open(name, path, reader)
    {
        return Some(parted);
    }
    // A file craft-audio cannot decode is left to the media reader.
    let held = Held::File(path.to_path_buf(), ext.map(str::to_string));
    SoundFile::open(name, held)
        .ok()
        .map(|sound| Arc::new(sound) as Arc<dyn MediaSource>)
}

fn contains(bytes: &[u8], wanted: &[u8]) -> bool {
    bytes.windows(wanted.len()).any(|window| window == wanted)
}

/// Where a sound's file is.
#[derive(Clone)]
enum Held {
    /// A file of its own, and its extension.
    File(std::path::PathBuf, Option<String>),
    /// Sound within another file, and the extension of such files: MPEG audio in a WAV (M6.825), AAC of one layout in an
    /// AAC file with several (M6.856).
    Part(SharedReader, &'static str),
}

impl Held {
    fn decoder(&self) -> Result<Decoder<'static>, MediaError> {
        match self {
            Self::File(path, ext) => open_decoder(path, ext.as_deref()),
            Self::Part(part, ext) => {
                let source = crate::own_source::Shared(part.clone());
                Decoder::open(source, Some(ext), &DecodeOptions::default()).map_err(decode_error)
            }
        }
    }

    /// What its Dolby Digital frames say.
    fn dolby_digital(&self) -> Option<crate::raw_ac3::Told> {
        match self {
            Self::File(path, _) => crate::raw_ac3::told(path),
            Self::Part(part, _) => {
                crate::raw_ac3::told_in(crate::own_source::Walk::new(part.clone()), part.len())
            }
        }
    }

    /// Whether its MPEG audio goes from mono to stereo, or back.
    fn has_mono_and_stereo(&self) -> bool {
        match self {
            Self::File(path, _) => crate::raw_mpa::file_has_both(path),
            Self::Part(part, _) => {
                crate::raw_mpa::has_both(crate::own_source::Walk::new(part.clone()), part.len())
            }
        }
    }

    fn len(&self) -> Option<u64> {
        match self {
            Self::File(path, _) => std::fs::metadata(path).ok().map(|metadata| metadata.len()),
            Self::Part(part, _) => Some(part.len()),
        }
    }
}

/// A sound file and the readers decoding it.
struct SoundFile {
    held: Held,
    /// Whether its decoder seeks to the sample (craft-audio says a CAF file's may not); one that does not is started
    /// again and decoded up to where it is asked for.
    seeks: bool,
    info: MediaInfo,
    /// The decoded sample rate and channel count.
    rate: u32,
    channels: usize,
    /// The length in sample frames.
    frames: u64,
    /// M6.853: of a sound whose channels change, where they do (in sample frames, from 0 on), and how they go into the
    /// file's. Empty for any other.
    changes: Vec<(u64, Mix)>,
    readers: Mutex<Readers>,
}

#[derive(Default)]
struct Readers {
    open: Vec<Reader>,
    /// Counts reads, to find the reader used longest ago.
    clock: u64,
}

/// One decoder and the sound it has decoded and not yet given out.
struct Reader {
    decoder: Decoder<'static>,
    /// Decoded frames from `first` on, one `Vec` a channel.
    held: Vec<Vec<f32>>,
    first: u64,
    /// The frame the decoder's next block starts at.
    next: u64,
    ended: bool,
    used: u64,
}

/// M6.856: the sound `part` within a file, as a file of its own with the extension `ext`, and the speakers its channels
/// are for, when the decoder knows.
pub(crate) fn open_part(
    name: &str,
    part: SharedReader,
    ext: &'static str,
) -> Result<(Arc<dyn MediaSource>, Option<Speakers>), MediaError> {
    let held = Held::Part(part, ext);
    let layout = held.decoder()?.info().layout;
    let sound = SoundFile::open(name, held)?;
    Ok((Arc::new(sound), crate::speakers::in_order(&layout)))
}

impl SoundFile {
    fn open(name: &str, held: Held) -> Result<Self, MediaError> {
        let decoder = held.decoder()?;
        let mut sound = decoder.info().clone();
        if !decoder.length_known() {
            // No length in the headers (an MP3 without a Xing frame): counted by decoding the file once.
            sound = held.decoder()?.probe().map_err(decode_error)?;
        } else if sound.container == Container::Flac && !reaches_its_end(&held, &sound) {
            // M6.734: a FLAC file cut short, whose header gives the whole recording's length.
            if let Some(frames) = decoded_length(&held, sound.frames) {
                sound.frames = frames;
            }
        }
        let mut channels = usize::from(sound.channels);
        let mut changes = Vec::new();
        // M6.853: a Dolby Digital file with stereo and 5.1 one after the other has the most channels any of it does.
        if sound.container == Container::Ac3
            && let Some(told) = held.dolby_digital().filter(|told| told.layouts.len() > 1)
        {
            let all = widest(&told.layouts);
            channels = all.len();
            changes = told
                .layouts
                .iter()
                .map(|(from, speakers)| (*from, Mix::between(speakers, &all)))
                .collect();
        }
        // M6.991: MPEG audio with mono and stereo one after the other.
        if sound.container == Container::MpegAudio && channels == 1 && held.has_mono_and_stereo() {
            channels = 2;
        }
        if sound.sample_rate == 0 || channels == 0 || channels > MAX_CHANNELS {
            return Err(MediaError::Unsupported(format!(
                "{} Hz, {channels} channels",
                sound.sample_rate
            )));
        }
        let duration =
            i128::from(sound.frames) * i128::from(TICKS_PER_SECOND) / i128::from(sound.sample_rate);
        let info = MediaInfo {
            name: name.to_string(),
            kind: MediaKind::AudioOnly,
            duration: Tick(i64::try_from(duration).unwrap_or(i64::MAX)),
            video: None,
            audio_streams: vec![AudioStreamInfo {
                sample_rate: sound.sample_rate,
                channels: u32::try_from(channels).unwrap_or(u32::MAX),
                codec: sound.codec.name().to_string(),
                bits_per_sample: bits(sound.sample_format),
            }],
            container: sound.container.name().to_string(),
            start_timecode: None,
            file_size: held.len(),
        };
        let seeks = sound.container != Container::Caf;
        let first = Reader::new(decoder);
        Ok(Self {
            held,
            seeks,
            info,
            rate: sound.sample_rate,
            channels,
            frames: sound.frames,
            changes,
            readers: Mutex::new(Readers {
                open: vec![first],
                clock: 0,
            }),
        })
    }

    /// `frames` frames from frame `start` at `rate`.
    fn read(&self, start: i64, frames: usize, rate: u32) -> Result<AudioBuffer, MediaError> {
        if frames == 0 || rate == 0 {
            return Ok(AudioBuffer::silence(rate.max(1), self.channels, frames));
        }
        // The file's frame the read starts at, to choose the reader nearest it.
        let at = i128::from(start) * i128::from(self.rate) / i128::from(rate);
        let at = u64::try_from(at.max(0)).unwrap_or(u64::MAX);
        let mut readers = self.readers.lock().unwrap_or_else(PoisonError::into_inner);
        readers.clock = readers.clock.wrapping_add(1);
        let clock = readers.clock;
        let ahead = u64::from(self.rate).saturating_mul(AHEAD_SECONDS);
        let index = match readers
            .open
            .iter()
            .position(|reader| reader.first <= at && at <= reader.next.saturating_add(ahead))
        {
            Some(index) => index,
            None if readers.open.len() < READERS => {
                readers.open.push(Reader::new(self.held.decoder()?));
                readers.open.len() - 1
            }
            None => readers
                .open
                .iter()
                .enumerate()
                .min_by_key(|(_, reader)| reader.used)
                .map_or(0, |(index, _)| index),
        };
        let Some(reader) = readers.open.get_mut(index) else {
            return Err(MediaError::Decode("no sound reader".to_string()));
        };
        reader.used = clock;
        let channels = if rate == self.rate {
            self.read_from(reader, start, frames)?
        } else {
            self.converted(reader, start, frames, rate)?
        };
        Ok(AudioBuffer {
            sample_rate: rate,
            channels,
        })
    }
}

impl SoundFile {
    /// The channels of the decoded `block`, which starts at the frame `at`, as the file's (M6.853; M6.991: of MPEG audio each
    /// block says itself how many it has).
    fn fitted(&self, at: u64, block: craft_audio::AudioBuffer) -> Vec<Vec<f32>> {
        let part = self
            .changes
            .partition_point(|(from, _)| *from <= at)
            .checked_sub(1)
            .and_then(|part| self.changes.get(part));
        match part {
            Some((_, mix)) => mix.planar(&block.channels, block.frames()),
            None if matches!((block.channels.len(), self.channels), (1, 2) | (2, 1)) => {
                let usual = crate::speakers::usual;
                Mix::between(&usual(block.channels.len()), &usual(self.channels))
                    .planar(&block.channels, block.frames())
            }
            None => block.channels,
        }
    }

    fn read_from(
        &self,
        reader: &mut Reader,
        start: i64,
        frames: usize,
    ) -> Result<Vec<Vec<f32>>, MediaError> {
        let again = (!self.seeks).then_some(&self.held);
        reader.read(start, frames, self, again)
    }

    /// [`SoundFile::read`] at a rate other than the file's: output frame `k` sits at the file's frame `k` × file rate
    /// / `rate` and is made by band-limited interpolation around it (`crate::rate`, M6.722; it was linear between the
    /// two frames around it). Each sample is placed by its own frame number, so the sound is the same however it is
    /// cut into reads.
    fn converted(
        &self,
        reader: &mut Reader,
        start: i64,
        frames: usize,
        rate: u32,
    ) -> Result<Vec<Vec<f32>>, MediaError> {
        let conversion = crate::rate::conversion(self.rate, rate)
            .ok_or_else(|| MediaError::Decode("no sound rate to convert".to_string()))?;
        let (first, count) = conversion
            .input_span(start, frames)
            .ok_or_else(|| MediaError::Decode("sound position out of range".to_string()))?;
        let source = self.read_from(reader, first, count)?;
        Ok(conversion.convert(start, frames, first, &source, Some(self.frames)))
    }
}

impl Reader {
    fn new(decoder: Decoder<'static>) -> Self {
        Self {
            decoder,
            held: Vec::new(),
            first: 0,
            next: 0,
            ended: false,
            used: 0,
        }
    }

    /// `count` frames from the file's frame `start`, silent before the start and past the end. With `again`, the decoder
    /// is not sought but opened again and decoded up to there.
    fn read(
        &mut self,
        start: i64,
        count: usize,
        file: &SoundFile,
        again: Option<&Held>,
    ) -> Result<Vec<Vec<f32>>, MediaError> {
        let (channels, length) = (file.channels, file.frames);
        let mut out = vec![vec![0.0f32; count]; channels];
        let end = start.saturating_add(i64::try_from(count).unwrap_or(i64::MAX));
        let from = u64::try_from(start.max(0)).unwrap_or(0);
        let to = u64::try_from(end.max(0)).unwrap_or(0).min(length);
        if from >= to {
            return Ok(out);
        }
        let ahead = u64::try_from(count).unwrap_or(u64::MAX).max(1 << 16);
        if from < self.first || from > self.next.saturating_add(ahead) {
            let at = match again {
                // On from where it is, unless that is past it already.
                Some(_) if from > self.next => self.next,
                Some(file) => {
                    self.decoder = file.decoder()?;
                    0
                }
                None => self.decoder.seek(from).map_err(decode_error)?,
            };
            self.held.clear();
            (self.first, self.next, self.ended) = (at, at, false);
        }
        // What is before the read is not asked for again.
        let done = usize::try_from(from.min(self.next) - self.first).unwrap_or(usize::MAX);
        for held in &mut self.held {
            held.drain(..done.min(held.len()));
        }
        self.first = self.first.saturating_add(done as u64);
        while self.next < to && !self.ended {
            let Some(block) = self.decoder.next_block().map_err(decode_error)? else {
                self.ended = true;
                break;
            };
            let frames = block.frames();
            let block = file.fitted(self.next, block);
            self.held.resize_with(channels, Vec::new);
            for (index, held) in self.held.iter_mut().enumerate() {
                match block.get(index) {
                    Some(samples) => {
                        held.extend_from_slice(samples.get(..frames).unwrap_or(samples))
                    }
                    None => held.resize(held.len() + frames, 0.0),
                }
            }
            self.next = self.next.saturating_add(frames as u64);
            // Decoded only to get where the read starts.
            if self.next <= from {
                self.held.iter_mut().for_each(Vec::clear);
                self.first = self.next;
            }
        }
        // `first` ≤ `from` here: copy what was decoded of [from, to), `from` - `start` into the read.
        let skip = usize::try_from(from.saturating_sub(self.first)).unwrap_or(usize::MAX);
        let offset = usize::try_from(i128::from(from) - i128::from(start)).unwrap_or(usize::MAX);
        let wanted = usize::try_from(to - from).unwrap_or(usize::MAX);
        for (out, held) in out.iter_mut().zip(&self.held) {
            let available = held.get(skip..).unwrap_or(&[]);
            let take = wanted.min(available.len());
            if let (Some(target), Some(source)) = (
                out.get_mut(offset..offset.saturating_add(take)),
                available.get(..take),
            ) {
                target.copy_from_slice(source);
            }
        }
        Ok(out)
    }
}

impl MediaSource for SoundFile {
    fn info(&self) -> &MediaInfo {
        &self.info
    }

    fn video_frame(&self, _req: FrameRequest) -> Result<Arc<VideoFrame>, MediaError> {
        Err(MediaError::NoStream("video"))
    }

    fn audio(
        &self,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, MediaError> {
        self.read(start, frames, sample_rate)
    }
}

/// Whether the sound of the file `held` decodes to within a tenth of a second of the length its header gives (M6.734),
/// from a second before it: a FLAC file cut short (a copy or a download that stopped) keeps its STREAMINFO's count of
/// the whole recording, and was silent from where it was cut to there. A file that cannot be read there counts as cut.
fn reaches_its_end(held: &Held, sound: &craft_audio::AudioInfo) -> bool {
    let Ok(mut decoder) = held.decoder() else {
        return false;
    };
    let rate = u64::from(sound.sample_rate);
    let wanted = sound.frames.saturating_sub(rate / 10);
    let Ok(mut at) = decoder.seek(sound.frames.saturating_sub(rate)) else {
        return false;
    };
    while at < wanted {
        match decoder.next_block() {
            Ok(Some(block)) if block.frames() > 0 => at = at.saturating_add(block.frames() as u64),
            _ => return false,
        }
    }
    true
}

/// How many of the first `frames` frames of the file `held` decode (M6.734, a file cut short): the last start that
/// decodes is found by halves to a block (a seek past the cut gives nothing), then decoded from to the end of what
/// does. `None` when the file cannot be read.
fn decoded_length(held: &Held, frames: u64) -> Option<u64> {
    let mut decoder = held.decoder().ok()?;
    let mut decodes_from = |at: u64| {
        decoder.seek(at).is_ok()
            && matches!(decoder.next_block(), Ok(Some(block)) if block.frames() > 0)
    };
    let (mut good, mut bad) = (0_u64, frames);
    if !decodes_from(0) {
        return Some(0);
    }
    while bad - good > 4096 {
        let middle = good + (bad - good) / 2;
        if decodes_from(middle) {
            good = middle;
        } else {
            bad = middle;
        }
    }
    let mut at = decoder.seek(good).ok()?;
    while let Ok(Some(block)) = decoder.next_block() {
        if block.frames() == 0 {
            break;
        }
        at = at.saturating_add(block.frames() as u64);
    }
    Some(at.min(frames))
}

pub(crate) fn open_decoder(path: &Path, ext: Option<&str>) -> Result<Decoder<'static>, MediaError> {
    let file = File::open(path).map_err(|error| MediaError::Io(error.to_string()))?;
    let source = ReadSeekSource::new(file).map_err(|error| MediaError::Io(error.to_string()))?;
    Decoder::open(source, ext, &DecodeOptions::default()).map_err(decode_error)
}

fn decode_error(error: craft_audio::AudioError) -> MediaError {
    MediaError::Decode(error.to_string())
}

fn bits(format: SampleFormat) -> Option<u32> {
    match format {
        SampleFormat::Int8 => Some(8),
        SampleFormat::Int16 => Some(16),
        SampleFormat::Int24 => Some(24),
        SampleFormat::Int32 | SampleFormat::Float32 => Some(32),
        SampleFormat::Float64 => Some(64),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use filmcraft_media::MediaSource;
    use filmcraft_media::reader::{FileReader, SharedReader, open_reader};
    use std::path::Path;
    use std::process::Command;
    use std::sync::Arc;

    /// [`super::open`] of the file `path`.
    fn open(name: &str, path: &Path, head: &[u8]) -> Option<Arc<dyn MediaSource>> {
        let reader: SharedReader = Arc::new(FileReader::open(path).unwrap());
        super::open(name, path, &reader, head)
    }

    /// Signal-to-noise ratio of `got` against `want` in dB (a large number when they are equal).
    fn snr(want: &[f32], got: &[f32]) -> f64 {
        let (mut signal, mut noise) = (0f64, 0f64);
        for (a, b) in want.iter().zip(got) {
            signal += f64::from(*a).powi(2);
            noise += (f64::from(*a) - f64::from(*b)).powi(2);
        }
        if noise == 0.0 {
            200.0
        } else {
            10.0 * (signal / noise).log10()
        }
    }

    /// The whole of `source`'s sound at `rate`, read in `chunk`-frame reads, one `Vec` a channel.
    fn read_all(source: &dyn MediaSource, rate: u32, chunk: usize) -> Vec<Vec<f32>> {
        let frames = usize::try_from(
            i128::from(source.info().duration.0) * i128::from(rate)
                / i128::from(crate::TICKS_PER_SECOND),
        )
        .unwrap();
        let channels = source.info().audio_streams[0].channels as usize;
        let mut out = vec![Vec::new(); channels];
        let mut at = 0;
        while at < frames {
            let count = chunk.min(frames - at);
            let buffer = source.audio(at as i64, count, rate).unwrap();
            assert_eq!(buffer.frames(), count);
            for (channel, samples) in out.iter_mut().zip(&buffer.channels) {
                channel.extend_from_slice(samples);
            }
            at += count;
        }
        out
    }

    fn old_source(path: &Path) -> Arc<dyn MediaSource> {
        let reader: SharedReader = Arc::new(FileReader::open(path).unwrap());
        let name = path.file_name().unwrap().to_str().unwrap();
        open_reader(
            name,
            reader,
            &filmcraft_codecs::reader_openers(),
            &filmcraft_codecs::openers(),
        )
        .unwrap()
    }

    fn new_source(path: &Path) -> Arc<dyn MediaSource> {
        let name = path.file_name().unwrap().to_str().unwrap();
        let head = std::fs::read(path).unwrap();
        open(name, path, head.get(..4096).unwrap_or(&head)).expect("read by craft-audio")
    }

    /// ffmpeg's decoding of `path` at 48 kHz, one `Vec` a channel.
    fn ffmpeg_decoded(ffmpeg: &Path, path: &Path, channels: usize) -> Vec<Vec<f32>> {
        let out = Command::new(ffmpeg)
            .args(["-v", "error", "-i"])
            .arg(path)
            .args(["-f", "f32le", "-ar", "48000", "-"])
            .output()
            .unwrap();
        let samples: Vec<f32> = out
            .stdout
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect();
        (0..channels)
            .map(|c| samples.iter().skip(c).step_by(channels).copied().collect())
            .collect()
    }

    /// Sound files made by ffmpeg (the oracle): a 440 Hz tone on the left, a sweep on the right; a 5.1 AAC.
    fn made(ffmpeg: &Path, dir: &Path) -> Vec<(std::path::PathBuf, &'static str)> {
        let stereo = "aevalsrc=0.5*sin(2*PI*440*t)|0.3*sin(2*PI*(200+300*t)*t):s=48000:d=8";
        let six = "aevalsrc=0.4*sin(2*PI*220*t)|0.4*sin(2*PI*330*t)|0.4*sin(2*PI*440*t)|0.2*sin(2*PI*60*t)|\
                   0.3*sin(2*PI*550*t)|0.3*sin(2*PI*660*t):s=48000:d=5:c=5.1";
        let cases: [(&str, &str, &[&str]); 9] = [
            ("tone.aiff", stereo, &["-c:a", "pcm_s16be"]),
            ("tone.aac", stereo, &["-c:a", "aac", "-b:a", "192k"]),
            ("tone.mp2", stereo, &["-c:a", "mp2", "-b:a", "192k"]),
            (
                "tone.mp3",
                stereo,
                &["-ar", "44100", "-c:a", "libmp3lame", "-b:a", "192k"],
            ),
            ("tone.flac", stereo, &["-c:a", "flac"]),
            ("tone.ac3", stereo, &["-c:a", "ac3", "-b:a", "192k"]),
            ("six.aac", six, &["-c:a", "aac", "-b:a", "384k"]),
            ("tone.ogg", stereo, &["-c:a", "libvorbis"]),
            ("tone.opus", stereo, &["-c:a", "libopus", "-b:a", "192k"]),
        ];
        cases
            .into_iter()
            .map(|(name, source, extra)| {
                let path = dir.join(name);
                let status = Command::new(ffmpeg)
                    .args(["-v", "error", "-y", "-f", "lavfi", "-i", source])
                    .args(extra)
                    .arg(&path)
                    .status()
                    .unwrap();
                assert!(status.success(), "{name}");
                (path, name)
            })
            .collect()
    }

    /// M6.583: a sound file read a block at a time sounds as the media reader made it when it decoded the file whole:
    /// the same length, rate and channels and the same samples at the file's rate (bit for bit), and as ffmpeg decodes
    /// it (at 48 kHz); a read anywhere gives what reading from the start gives there, and the
    /// sound at another rate is the same however it is cut into reads. A raw AC-3 file, which the media reader does
    /// not open, is checked against ffmpeg alone.
    #[test]
    fn a_sound_file_sounds_as_the_media_reader_made_it() {
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("ffmpeg not found; skipping");
            return;
        };
        let dir = std::env::temp_dir().join(format!("disccraft-sound-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (path, name) in made(&ffmpeg, &dir) {
            let new = new_source(&path);
            let info = new.info();
            let sound = read_all(&*new, 48_000, 12_000);
            let reference = ffmpeg_decoded(&ffmpeg, &path, sound.len());
            assert_eq!(
                reference[0].len(),
                sound[0].len(),
                "{name}: length against ffmpeg"
            );
            for (channel, (want, got)) in reference.iter().zip(&sound).enumerate() {
                // AC-3 fills zero-bit mantissas with decoder-specific dither (craft-audio's README).
                let least = if name.ends_with(".ac3") {
                    40.0
                } else if name.ends_with(".mp3") {
                    30.0
                } else {
                    70.0
                };
                let snr = snr(want, got);
                assert!(
                    snr > least,
                    "{name} channel {channel}: {snr:.1} dB from ffmpeg"
                );
            }
            if !name.ends_with(".ac3") {
                let old = old_source(&path);
                let was = old.info();
                assert_eq!(was.duration, info.duration, "{name}");
                assert_eq!(
                    was.audio_streams[0].sample_rate, info.audio_streams[0].sample_rate,
                    "{name}"
                );
                assert_eq!(
                    was.audio_streams[0].channels, info.audio_streams[0].channels,
                    "{name}"
                );
                // At the file's own rate: at another, the media reader interpolates linearly and this reader does
                // not (M6.722).
                let rate = info.audio_streams[0].sample_rate;
                for (channel, (want, got)) in read_all(&*old, rate, 12_000)
                    .iter()
                    .zip(&read_all(&*new_source(&path), rate, 12_000))
                    .enumerate()
                {
                    let snr = snr(want, got);
                    // M9.122: craft-audio decodes Ogg Vorbis with its own decoder (craft-libs #2734), the media
                    // reader another: the same sound within float rounding (139 dB, far past 16 bits' 98 dB).
                    let least = if name.ends_with(".ogg") { 120.0 } else { 200.0 };
                    assert!(
                        snr >= least,
                        "{name} channel {channel}: {snr:.1} dB from the media reader"
                    );
                }
            }
            // Reads anywhere, forward and back, from a source that has read nothing yet.
            let fresh = new_source(&path);
            let total = sound[0].len();
            let mut seed = 12_345u64;
            for _ in 0..24 {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                let at = (seed >> 33) as usize % total;
                let count = (1 + (seed >> 13) as usize % 20_000).min(total - at);
                let buffer = fresh.audio(at as i64, count, 48_000).unwrap();
                for (channel, samples) in buffer.channels.iter().enumerate() {
                    // Opus has no exact seek: its decoder settles over the pre-roll (about 90 dB on noise).
                    let least = if name.ends_with(".opus") { 60.0 } else { 90.0 };
                    let snr = snr(&sound[channel][at..at + count], samples);
                    assert!(snr > least, "{name} channel {channel} at {at}: {snr:.1} dB");
                }
            }
            // Before the start and past the end: silence, the read as long as asked.
            let edge = fresh.audio(-100, 200, 48_000).unwrap();
            assert!(
                edge.channels
                    .iter()
                    .all(|samples| samples.len() == 200 && samples[..99].iter().all(|s| *s == 0.0))
            );
            let past = fresh.audio(total as i64 + 10, 50, 48_000).unwrap();
            assert!(
                past.channels
                    .iter()
                    .all(|samples| samples.len() == 50 && samples.iter().all(|s| *s == 0.0))
            );
            // At 44.1 kHz (32 kHz for the 44.1 kHz file), in small and in large reads: the same samples.
            let other = if info.audio_streams[0].sample_rate == 44_100 {
                32_000
            } else {
                44_100
            };
            let small = read_all(&*new_source(&path), other, 1_001);
            let large = read_all(&*new_source(&path), other, 300_000);
            assert_eq!(small, large, "{name}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A damaged sound file (bytes overwritten in its middle, its end cut off) opens or is refused, and reads without a
    /// crash: what cannot be decoded is an error or silence.
    #[test]
    fn a_damaged_sound_file_does_not_crash() {
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("ffmpeg not found; skipping");
            return;
        };
        let dir =
            std::env::temp_dir().join(format!("disccraft-sound-damaged-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (path, name) in made(&ffmpeg, &dir) {
            let mut bytes = std::fs::read(&path).unwrap();
            let length = bytes.len();
            let mut seed = 99u64;
            for byte in &mut bytes[length / 3..length / 2] {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                *byte = (seed >> 56) as u8;
            }
            bytes.truncate(length * 3 / 4);
            let damaged = dir.join(format!("damaged-{name}"));
            std::fs::write(&damaged, &bytes).unwrap();
            let Some(source) = open(name, &damaged, &bytes[..4096]) else {
                continue;
            };
            let frames = usize::try_from(
                i128::from(source.info().duration.0) * 48_000 / i128::from(crate::TICKS_PER_SECOND),
            )
            .unwrap();
            for at in (0..frames + 48_000)
                .step_by(12_000)
                .chain([30_000, 0, 200_000, 5])
            {
                if let Ok(buffer) = source.audio(at as i64, 12_000, 48_000) {
                    assert_eq!(buffer.frames(), 12_000, "{name}");
                }
                let _ = source.audio(at as i64, 12_000, 44_100);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// WAV and MP4 stay with the media reader, which reads them as they are played, and so does an Ogg file with Theora
    /// video; so does a file craft-audio cannot decode.
    #[test]
    fn other_files_are_left_to_the_media_reader() {
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("ffmpeg not found; skipping");
            return;
        };
        let dir = std::env::temp_dir().join(format!("disccraft-sound-left-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (name, codec) in [("a.wav", "pcm_s16le"), ("a.m4a", "aac")] {
            let path = dir.join(name);
            let status = Command::new(&ffmpeg)
                .args([
                    "-v",
                    "error",
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=f=440:r=48000:d=1",
                    "-c:a",
                    codec,
                ])
                .arg(&path)
                .status()
                .unwrap();
            assert!(status.success(), "{name}");
            let head = std::fs::read(&path).unwrap();
            assert!(
                open(name, &path, &head[..head.len().min(4096)]).is_none(),
                "{name}"
            );
        }
        // An Ogg file of Theora video and Vorbis sound: its video is DiscCraft's own (M6.567).
        let path = dir.join("movie.ogg");
        let status = Command::new(&ffmpeg)
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=160x120:rate=10:duration=1",
            ])
            .args(["-f", "lavfi", "-i", "sine=f=440:r=48000:d=1"])
            .args(["-c:v", "libtheora", "-c:a", "libvorbis"])
            .arg(&path)
            .status()
            .unwrap();
        if status.success() {
            let head = std::fs::read(&path).unwrap();
            assert!(open("movie.ogg", &path, &head[..head.len().min(4096)]).is_none());
        }
        // Named as MP3, but not one.
        let path = dir.join("noise.mp3");
        std::fs::write(&path, [0x55u8; 5000]).unwrap();
        assert!(open("noise.mp3", &path, &[0x55; 4096]).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
