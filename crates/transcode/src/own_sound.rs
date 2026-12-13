//! Sound DiscCraft reads itself (M6.825), where the media reader cannot or gets its rate wrong:
//!
//! - the codings of [`crate::sound_codes`] (G.711, the ADPCMs) in AVI, QuickTime and Matroska files, the sound of many
//!   digital cameras before about 2010 ([`with_own_sound`]), and in WAV files, of voice recorders and telephones
//!   ([`alone`]);
//! - Apple Lossless and FLAC above 65535 Hz in MP4 and M4A files. The sample entry has no room for such a rate (it is a
//!   16.16 number: ISO/IEC 14496-12, 12.2.3), so it says another one, and the codec's own setup says the true one. The
//!   media reader went by the sample entry, and 96 kHz sound came out as noise;
//! - Apple Lossless in Matroska files, and the PCM, G.711 and IMA ADPCM of Apple's CAF files (Apple, "Core Audio Format
//!   Specification 1.0").
//!
//! Only what is asked for is read from the file: the codings' blocks, and the packets of the lossless ones, decode by
//! themselves.

use std::collections::VecDeque;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use craft_audio::{SampleFormat, TrackDecoder};
use craft_media::isobmff::{self, CodecConfig, Mp4File};
use craft_media::matroska::{self, MkvFile, OpenOptions};
use filmcraft_frame::{AudioBuffer, VideoFrame};
use filmcraft_media::reader::{ByteReader, SharedReader};
use filmcraft_media::{
    AudioStreamInfo, FrameRequest, MediaError, MediaInfo, MediaKind, MediaSource,
};
use filmcraft_time::Tick;

use crate::TICKS_PER_SECOND;
use crate::avi::{code_at, le32, read};
use crate::own_source::{Shared, Silent};
use crate::sound_codes::{Coding, Format, ImaState, Pcm};

/// The largest sound format description read from a file.
const MOST_FORMAT: u32 = 1 << 16;
/// The most chunks of a WAV or a CAF file looked through for its sound.
const MOST_PARTS: usize = 1_024;
/// How many `ima4` packets apart the places to start decoding from are.
const IMA4_STRIDE: usize = 64;
/// Decoded packets kept, the last ones used.
const KEPT_PACKETS: usize = 6;
/// The most samples a channel of a packet decodes to.
const MOST_PACKET_FRAMES: usize = 1 << 20;

/// Pieces of a file read one after another as one stream of bytes (an AVI stream's chunks).
pub(crate) struct Chunks {
    reader: SharedReader,
    /// Each chunk's place in the file and its length, and (in `starts`) where it begins in the joined stream.
    chunks: Vec<(u64, u32)>,
    starts: Vec<u64>,
    length: u64,
}

impl Chunks {
    pub(crate) fn new(reader: SharedReader, chunks: impl IntoIterator<Item = (u64, u32)>) -> Self {
        // Chunks that follow each other in the file are one.
        let mut joined: Vec<(u64, u32)> = Vec::new();
        for (at, size) in chunks {
            if size == 0 {
                continue;
            }
            if let Some((start, length)) = joined.last_mut()
                && start.checked_add(u64::from(*length)) == Some(at)
                && let Some(longer) = length.checked_add(size)
            {
                *length = longer;
            } else {
                joined.push((at, size));
            }
        }
        let mut starts = Vec::with_capacity(joined.len());
        let mut length = 0u64;
        for &(_, size) in &joined {
            starts.push(length);
            length = length.saturating_add(u64::from(size));
        }
        Chunks {
            reader,
            chunks: joined,
            starts,
            length,
        }
    }
}

impl Chunks {
    /// The `length` bytes from `at` on of the file `reader` (M6.856).
    pub(crate) fn within(reader: SharedReader, at: u64, length: u64) -> Self {
        let most = u64::from(u32::MAX);
        let pieces = (0..length.div_ceil(most)).map(|piece| {
            let from = piece.saturating_mul(most);
            let size = length.saturating_sub(from).min(most);
            (at.saturating_add(from), u32::try_from(size).unwrap_or(0))
        });
        Self::new(reader, pieces)
    }
}

impl ByteReader for Chunks {
    fn len(&self) -> u64 {
        self.length
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let past_end =
            || io::Error::new(io::ErrorKind::UnexpectedEof, "past the end of the chunks");
        let mut at = offset;
        let mut filled = 0usize;
        while filled < buf.len() {
            // The chunk `at` falls in.
            let index = self
                .starts
                .partition_point(|&start| start <= at)
                .checked_sub(1)
                .ok_or_else(past_end)?;
            let (&(file_at, size), &start) = (
                self.chunks.get(index).ok_or_else(past_end)?,
                self.starts.get(index).ok_or_else(past_end)?,
            );
            let into = at - start;
            let left = u64::from(size)
                .checked_sub(into)
                .filter(|&left| left > 0)
                .ok_or_else(past_end)?;
            let count = usize::try_from(left)
                .unwrap_or(usize::MAX)
                .min(buf.len() - filled);
            let target = buf.get_mut(filled..filled + count).ok_or_else(past_end)?;
            self.reader.read_at(file_at.saturating_add(into), target)?;
            filled += count;
            at += count as u64;
        }
        Ok(())
    }
}

/// A sound whose samples are read by their number.
trait Samples: Send + Sync {
    fn rate(&self) -> u32;
    fn channels(&self) -> usize;
    /// Its length in sample frames.
    fn frames(&self) -> u64;
    /// The samples of each channel from frame `first` on: `count` of them, all before the end.
    fn read(&self, first: u64, count: usize) -> Result<Vec<Vec<f32>>, String>;
    /// How the file has them, for the asset's properties: the coding's name, and the bits a sample.
    fn described(&self) -> (String, Option<u32>);
}

/// A sound of one of [`crate::sound_codes`]' codings.
struct Coded {
    format: Format,
    bytes: Chunks,
    frames: u64,
    /// Of `ima4`, where the packets before every [`IMA4_STRIDE`]th one leave off; made when it is first read.
    states: OnceLock<Vec<Vec<ImaState>>>,
}

impl Coded {
    /// `stated`: how many frames the file says it has, when it does.
    fn new(format: Format, bytes: Chunks, stated: Option<u64>) -> Option<Self> {
        let held = format.frames_in(bytes.len());
        let frames = stated
            .filter(|&frames| frames > 0)
            .map_or(held, |frames| held.min(frames));
        (frames > 0).then_some(Self {
            format,
            bytes,
            frames,
            states: OnceLock::new(),
        })
    }

    /// The bytes from `at` on, `length` of them or as many as there are.
    fn bytes(&self, at: u64, length: u64) -> Result<Vec<u8>, String> {
        let length = length.min(self.bytes.len().saturating_sub(at));
        let length = usize::try_from(length).map_err(|error| error.to_string())?;
        let mut bytes = vec![0u8; length];
        self.bytes
            .read_at(at, &mut bytes)
            .map_err(|error| error.to_string())?;
        Ok(bytes)
    }

    /// Where the `ima4` packet numbered `number` times [`IMA4_STRIDE`] goes on from.
    fn states_at(&self, number: u64) -> Result<Vec<ImaState>, String> {
        let states = match self.states.get() {
            Some(states) => states,
            None => {
                let stride = (self.format.block * IMA4_STRIDE) as u64;
                let mut now = vec![ImaState::default(); self.format.channels];
                let mut states = vec![now.clone()];
                let mut at = 0u64;
                while at.saturating_add(stride) < self.bytes.len() {
                    self.format.follow(&self.bytes(at, stride)?, &mut now);
                    states.push(now.clone());
                    at += stride;
                }
                self.states.get_or_init(|| states)
            }
        };
        usize::try_from(number)
            .ok()
            .and_then(|number| states.get(number).cloned())
            .ok_or_else(|| "past the end of the sound".to_owned())
    }
}

impl Samples for Coded {
    fn rate(&self) -> u32 {
        self.format.rate
    }

    fn channels(&self) -> usize {
        self.format.channels
    }

    fn frames(&self) -> u64 {
        self.frames
    }

    fn read(&self, first: u64, count: usize) -> Result<Vec<Vec<f32>>, String> {
        let (block, block_frames) = (self.format.block as u64, self.format.block_frames as u64);
        if block == 0 || block_frames == 0 {
            return Err("no samples".to_owned());
        }
        let mut from = first / block_frames;
        let last = first.saturating_add(count as u64).div_ceil(block_frames);
        let mut states = Vec::new();
        if self.format.coding == Coding::QuickTimeIma {
            let number = from / IMA4_STRIDE as u64;
            states = self.states_at(number)?;
            from = number * IMA4_STRIDE as u64;
        }
        let bytes = self.bytes(
            from.saturating_mul(block),
            last.saturating_sub(from).saturating_mul(block),
        )?;
        let mut samples: Vec<Vec<f32>> = vec![Vec::new(); self.format.channels];
        self.format.decode(&bytes, &mut states, &mut samples);
        let skip = usize::try_from(first - from * block_frames).unwrap_or(usize::MAX);
        for channel in &mut samples {
            channel.drain(..skip.min(channel.len()));
            channel.resize(count, 0.0);
        }
        Ok(samples)
    }

    fn described(&self) -> (String, Option<u32>) {
        (self.format.name().to_owned(), self.format.bits())
    }
}

/// Where a lossless sound's packets are.
enum Packets {
    Mp4 {
        reader: SharedReader,
        places: Vec<(u64, u32)>,
    },
    Matroska {
        source: Shared,
        file: Arc<MkvFile>,
        track: usize,
    },
}

impl Packets {
    fn read(&self, index: usize) -> Result<Vec<u8>, String> {
        match self {
            Self::Mp4 { reader, places } => places
                .get(index)
                .and_then(|&(at, size)| read(reader, at, size as usize))
                .ok_or_else(|| "a packet past the end of the file".to_owned()),
            Self::Matroska {
                source,
                file,
                track,
            } => file
                .read_sample(source, *track, index)
                .map_err(|error| error.to_string()),
        }
    }
}

/// A lossless sound in packets that decode by themselves (Apple Lossless, FLAC).
struct Lossless {
    packets: Packets,
    /// The frame each packet starts at.
    starts: Vec<u64>,
    frames: u64,
    rate: u32,
    channels: usize,
    name: String,
    bits: Option<u32>,
    state: Mutex<Decoding>,
}

/// A decoder and the packets it decoded last, each one's channels behind its number.
struct Decoding {
    decoder: TrackDecoder,
    kept: VecDeque<(usize, Vec<Vec<f32>>)>,
}

impl Lossless {
    /// The sound of `packets`, which start at the frames `starts` and end at `frames`, as `decoder` decodes it.
    fn new(decoder: TrackDecoder, packets: Packets, starts: Vec<u64>, frames: u64) -> Option<Self> {
        let rate = decoder.sample_rate();
        let channels = usize::from(decoder.channels());
        let bits = match decoder.sample_format() {
            SampleFormat::Int16 => Some(16),
            SampleFormat::Int24 => Some(24),
            SampleFormat::Int32 => Some(32),
            _ => None,
        };
        (rate > 0 && channels > 0 && frames > 0 && !starts.is_empty()).then(|| Self {
            packets,
            starts,
            frames,
            rate,
            channels,
            name: decoder.codec().name().to_owned(),
            bits,
            state: Mutex::new(Decoding {
                decoder,
                kept: VecDeque::new(),
            }),
        })
    }
}

impl Samples for Lossless {
    fn rate(&self) -> u32 {
        self.rate
    }

    fn channels(&self) -> usize {
        self.channels
    }

    fn frames(&self) -> u64 {
        self.frames
    }

    fn read(&self, first: u64, count: usize) -> Result<Vec<Vec<f32>>, String> {
        let mut out = vec![vec![0.0f32; count]; self.channels];
        let end = first.saturating_add(count as u64);
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let from = self
            .starts
            .partition_point(|&start| start <= first)
            .saturating_sub(1);
        for (index, &start) in self.starts.iter().enumerate().skip(from) {
            if start >= end {
                break;
            }
            let place = match state.kept.iter().position(|(kept, _)| *kept == index) {
                Some(place) => place,
                None => {
                    let coded = self.packets.read(index)?;
                    // A damaged packet is silent, as the media reader has one.
                    let mut decoded = state
                        .decoder
                        .decode(&coded)
                        .map_or_else(|_| Vec::new(), |decoded| decoded.channels);
                    for channel in &mut decoded {
                        channel.truncate(MOST_PACKET_FRAMES);
                    }
                    if state.kept.len() >= KEPT_PACKETS {
                        state.kept.pop_front();
                    }
                    state.kept.push_back((index, decoded));
                    state.kept.len() - 1
                }
            };
            let Some((_, decoded)) = state.kept.get(place) else {
                continue;
            };
            // A packet ends where the next one starts.
            let next = self.starts.get(index + 1).copied().unwrap_or(end).min(end);
            let skip = usize::try_from(first.saturating_sub(start)).unwrap_or(usize::MAX);
            let at = usize::try_from(start.saturating_sub(first)).unwrap_or(usize::MAX);
            let length = usize::try_from(next.saturating_sub(start.max(first))).unwrap_or(0);
            for (out, samples) in out.iter_mut().zip(decoded) {
                let samples = samples.get(skip..).unwrap_or_default().iter().take(length);
                for (out, sample) in out.iter_mut().skip(at).zip(samples) {
                    *out = *sample;
                }
            }
        }
        Ok(out)
    }

    fn described(&self) -> (String, Option<u32>) {
        (self.name.clone(), self.bits)
    }
}

/// A sound in its file.
struct Placed {
    samples: Box<dyn Samples>,
    /// The sound's frame at the file's start (negative: it starts that much later), and the first one that is heard.
    at: i64,
    heard: i64,
}

impl Placed {
    fn from_the_start(samples: Box<dyn Samples>) -> Self {
        Self {
            samples,
            at: 0,
            heard: 0,
        }
    }

    /// `count` frames from frame `start` of the file on, silent where the sound is not.
    fn own(&self, start: i64, count: usize) -> Result<Vec<Vec<f32>>, String> {
        let mut out = vec![vec![0.0f32; count]; self.samples.channels()];
        let length = i64::try_from(self.samples.frames()).unwrap_or(i64::MAX);
        let start = start.saturating_add(self.at);
        let end = start.saturating_add(i64::try_from(count).unwrap_or(i64::MAX));
        let (first, last) = (start.max(self.heard).max(0), end.min(length));
        if first >= last {
            return Ok(out);
        }
        let wanted = usize::try_from(last - first).unwrap_or(0);
        let read = self
            .samples
            .read(u64::try_from(first).unwrap_or(0), wanted)?;
        let at = usize::try_from(first.saturating_sub(start)).unwrap_or(usize::MAX);
        for (out, read) in out.iter_mut().zip(&read) {
            for (out, sample) in out.iter_mut().skip(at).zip(read.iter().take(wanted)) {
                *out = *sample;
            }
        }
        Ok(out)
    }

    /// `frames` frames from `start` on at `rate`, which may be another than its own (`crate::rate`).
    fn audio(&self, start: i64, frames: usize, rate: u32) -> Result<AudioBuffer, MediaError> {
        let own = self.samples.rate();
        if frames == 0 || rate == 0 {
            return Ok(AudioBuffer::silence(
                rate.max(1),
                self.samples.channels(),
                frames,
            ));
        }
        let channels = if rate == own {
            self.own(start, frames)
        } else {
            self.converted(start, frames, rate)
        };
        Ok(AudioBuffer {
            sample_rate: rate,
            channels: channels.map_err(MediaError::Decode)?,
        })
    }

    fn converted(&self, start: i64, frames: usize, rate: u32) -> Result<Vec<Vec<f32>>, String> {
        let conversion = crate::rate::conversion(self.samples.rate(), rate)
            .ok_or_else(|| "no sound rate to convert".to_owned())?;
        let (first, count) = conversion
            .input_span(start, frames)
            .ok_or_else(|| "sound position out of range".to_owned())?;
        Ok(conversion.convert(start, frames, first, &self.own(first, count)?, None))
    }

    fn info(&self) -> AudioStreamInfo {
        let (codec, bits_per_sample) = self.samples.described();
        AudioStreamInfo {
            sample_rate: self.samples.rate(),
            channels: u32::try_from(self.samples.channels()).unwrap_or(0),
            codec,
            bits_per_sample,
        }
    }
}

/// A file with some of its sound read by DiscCraft, and the rest of it by the media reader.
struct WithOwnSound {
    info: MediaInfo,
    general: Arc<dyn MediaSource>,
    /// Each sound stream's, when it is DiscCraft's.
    sounds: Vec<Option<Placed>>,
}

impl MediaSource for WithOwnSound {
    fn info(&self) -> &MediaInfo {
        &self.info
    }

    fn video_frame(&self, req: FrameRequest) -> Result<Arc<VideoFrame>, MediaError> {
        self.general.video_frame(req)
    }

    fn audio(
        &self,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, MediaError> {
        match self.sounds.first() {
            Some(Some(sound)) => sound.audio(start, frames, sample_rate),
            _ => self.general.audio(start, frames, sample_rate),
        }
    }

    fn audio_stream(
        &self,
        stream: usize,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, MediaError> {
        match self.sounds.get(stream) {
            Some(Some(sound)) => sound.audio(start, frames, sample_rate),
            _ => self
                .general
                .audio_stream(stream, start, frames, sample_rate),
        }
    }
}

/// `general`, the media reader's source of the file `reader` (its first bytes are `head`), with the sound it cannot
/// read, or reads at a wrong rate, read by DiscCraft. `general` itself when there is none.
pub(crate) fn with_own_sound(
    reader: &SharedReader,
    head: &[u8],
    general: Arc<dyn MediaSource>,
) -> Arc<dyn MediaSource> {
    let streams = &general.info().audio_streams;
    // By the names the media reader gives its codecs: a file of any other is not opened again here.
    let has = |wanted: &[&str]| {
        streams
            .iter()
            .any(|stream| wanted.iter().any(|name| stream.codec.starts_with(name)))
    };
    let sounds = if head.get(..4) == Some(b"RIFF") && head.get(8..12) == Some(b"AVI ") {
        (!streams.is_empty()).then(|| avi_sounds(reader)).flatten()
    } else if head.get(..4) == Some(&[0x1A, 0x45, 0xDF, 0xA3]) {
        has(&["A_MS/ACM", "A_ALAC"])
            .then(|| matroska_sounds(reader))
            .flatten()
    } else if matches!(
        head.get(4..8),
        Some(b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip")
    ) {
        has(&["alac", "flac", "unknown"])
            .then(|| mp4_sounds(reader))
            .flatten()
    } else {
        None
    };
    let Some(mut sounds) = sounds.filter(|sounds| sounds.len() == streams.len()) else {
        return general;
    };
    let mut info = general.info().clone();
    for (sound, stream) in sounds.iter_mut().zip(&mut info.audio_streams) {
        let Some(own) = sound.as_ref().map(Placed::info) else {
            continue;
        };
        // Lossless sound the media reader has at its true rate is left to it.
        if own.sample_rate == stream.sample_rate && matches!(&*stream.codec, "alac" | "flac") {
            *sound = None;
        } else {
            *stream = own;
        }
    }
    if sounds.iter().all(Option::is_none) {
        return general;
    }
    Arc::new(WithOwnSound {
        info,
        general,
        sounds,
    })
}

/// The sound streams of an AVI, with the ones of a coding DiscCraft reads.
fn avi_sounds(reader: &SharedReader) -> Option<Vec<Option<Placed>>> {
    let avi = crate::avi::read_avi(reader)?;
    let sounds = avi
        .streams
        .iter()
        .enumerate()
        .filter(|(_, stream)| &stream.kind == b"auds")
        .map(|(number, stream)| {
            let (at, size) = stream.format;
            let format = Format::of_wave(&read(reader, at, size.min(MOST_FORMAT) as usize)?)?;
            let bytes = Chunks::new(reader.clone(), avi.chunks(reader, number));
            let coded = Coded::new(format, bytes, None)?;
            Some(Placed::from_the_start(Box::new(coded)))
        });
    Some(sounds.collect())
}

/// `ticks` of `timescale` a second in frames of `rate` a second (the nearest one).
fn in_frames(ticks: i64, timescale: u32, rate: u32) -> Option<i64> {
    let scale = i128::from(timescale);
    (i128::from(ticks) * i128::from(rate) + scale / 2)
        .checked_div_euclid(scale)
        .and_then(|frames| i64::try_from(frames).ok())
}

/// Whether `path` is an MP4 or QuickTime file with Apple Lossless or FLAC whose rate is not the one its sample entry
/// says (above 65535 Hz, mostly): what was made of its sound before M6.825 is noise, and is made again. The answer is
/// remembered.
#[must_use]
pub fn sound_was_misread(path: &Path) -> bool {
    const FACT: &str = "sound rate";
    let mut head = [0u8; 8];
    let is_mp4 = std::fs::File::open(path)
        .and_then(|mut file| io::Read::read_exact(&mut file, &mut head))
        .is_ok_and(|()| head.get(4..) == Some(b"ftyp"));
    if !is_mp4 {
        return false;
    }
    if let Some(known) = crate::media_cache::fact(FACT, path) {
        return known == "1";
    }
    let answer = std::fs::File::open(path)
        .and_then(craft_audio::ReadSeekSource::new)
        .ok()
        .and_then(|source| isobmff::open(&source).ok())
        .is_some_and(|file| {
            file.tracks.iter().any(|track| {
                let entry = track.entries.first();
                let stated = entry.and_then(|entry| entry.audio.as_ref());
                let own = match entry.map(|entry| &entry.codec) {
                    // ALACSpecificConfig's last field, sampleRate.
                    Some(CodecConfig::Alac { cookie }) => cookie
                        .get(20..24)
                        .and_then(|rate| rate.first_chunk::<4>())
                        .map(|rate| u32::from_be_bytes(*rate)),
                    Some(CodecConfig::Flac(config)) => Some(config.sample_rate),
                    _ => None,
                };
                own.zip(stated).is_some_and(|(own, stated)| {
                    own > 0 && (stated.sample_rate - f64::from(own)).abs() >= 1.0
                })
            })
        });
    crate::media_cache::remember(FACT, path, if answer { "1" } else { "0" });
    answer
}

/// The sound tracks of an MP4 or QuickTime file, with the ones DiscCraft can read.
fn mp4_sounds(reader: &SharedReader) -> Option<Vec<Option<Placed>>> {
    let file = isobmff::open(Shared(reader.clone())).ok()?;
    let sounds = file
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| track.kind == isobmff::TrackKind::Audio)
        .map(|(number, _)| mp4_sound(reader, &file, number));
    Some(sounds.collect())
}

fn mp4_sound(reader: &SharedReader, file: &Mp4File, number: usize) -> Option<Placed> {
    let track = file.tracks.get(number)?;
    let entry = track.entries.first()?;
    let params = entry.audio.as_ref()?;
    let last = track.samples.last()?;
    if track.timescale == 0 || track.has_mixed_descriptions() {
        return None;
    }
    let places = || {
        track
            .samples
            .iter()
            .map(|sample| (sample.offset, sample.size))
    };
    let until = last.dts.checked_add(i64::from(last.duration))?;
    let frame =
        |ticks: i64, rate: u32| u64::try_from(in_frames(ticks, track.timescale, rate)?).ok();
    let samples: Box<dyn Samples> = match &entry.codec {
        CodecConfig::Unknown { fourcc, .. } => {
            let channels = usize::try_from(params.channels).ok()?;
            // `as` saturates, and makes a rate that is not a number 0, which is refused.
            let rate = params.sample_rate.round() as u32;
            let format = match &fourcc.0 {
                b"ulaw" => Format::plain(Coding::MuLaw, channels, rate)?,
                b"alaw" => Format::plain(Coding::ALaw, channels, rate)?,
                b"ima4" => Format::quicktime_ima(channels, rate)?,
                _ => return None,
            };
            let block = u32::try_from(format.block)
                .ok()
                .filter(|&block| block > 0)?;
            if !places().all(|(_, size)| size % block == 0) {
                return None;
            }
            let bytes = Chunks::new(reader.clone(), places());
            Box::new(Coded::new(format, bytes, frame(until, rate))?)
        }
        CodecConfig::Alac { .. } | CodecConfig::Flac(_) => {
            let decoder = TrackDecoder::new(&track.codec_params(), &[]).ok()?;
            let rate = decoder.sample_rate();
            let starts: Option<Vec<u64>> = track
                .samples
                .iter()
                .map(|sample| frame(sample.dts, rate))
                .collect();
            let packets = Packets::Mp4 {
                reader: reader.clone(),
                places: places().collect(),
            };
            Box::new(Lossless::new(
                decoder,
                packets,
                starts?,
                frame(until, rate)?,
            )?)
        }
        _ => return None,
    };
    let frame = |ticks: i64| in_frames(ticks, track.timescale, samples.rate());
    let at = frame(crate::file_start::origin_of_mp4_sound(file, number)?)?;
    let heard = frame(crate::file_start::track_start(track)?.checked_sub(track.edit_offset)?)?;
    Some(Placed { samples, at, heard })
}

/// The sound tracks of a Matroska file, with the ones DiscCraft can read.
fn matroska_sounds(reader: &SharedReader) -> Option<Vec<Option<Placed>>> {
    let options = OpenOptions {
        index: true,
        verify_crc: false,
        index_limit: None,
    };
    let file = Arc::new(matroska::open_with(Shared(reader.clone()), &options).ok()?);
    let tracks: Vec<usize> = file
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| track.kind == matroska::TrackKind::Audio)
        .map(|(number, _)| number)
        .collect();
    let video = file
        .track_of_kind(matroska::TrackKind::Video)
        .or_else(|| tracks.first().copied())?;
    let start = crate::file_start::of_matroska(&file, video)?;
    let sounds = tracks
        .iter()
        .map(|&number| matroska_sound(reader, &file, number, start));
    Some(sounds.collect())
}

fn matroska_sound(
    reader: &SharedReader,
    file: &Arc<MkvFile>,
    number: usize,
    start: i64,
) -> Option<Placed> {
    let track = file.tracks.get(number)?;
    let nanoseconds = |pts: i64| crate::file_start::matroska_ns(pts, track.timebase);
    let first = nanoseconds(track.samples.first()?.pts)?;
    let samples: Box<dyn Samples> = match track.codec_id.as_str() {
        "A_MS/ACM" if track.encodings.is_empty() => {
            let format = Format::of_wave(&track.codec_private)?;
            let places = track
                .samples
                .iter()
                .map(|sample| (sample.offset, sample.size));
            let bytes = Chunks::new(reader.clone(), places);
            Box::new(Coded::new(format, bytes, None)?)
        }
        "A_ALAC" => {
            let decoder = TrackDecoder::new(&track.codec_params(), &[]).ok()?;
            let rate = i128::from(decoder.sample_rate());
            // ALACSpecificConfig's frameLength: the samples of every packet but the last.
            let long = track
                .codec_private
                .first_chunk::<4>()
                .map(|bytes| u64::from(u32::from_be_bytes(*bytes)))
                .filter(|&long| long > 0 && long <= MOST_PACKET_FRAMES as u64)?;
            // A packet follows the one before, unless its time (kept in milliseconds) is another by far.
            let mut starts: Vec<u64> = Vec::with_capacity(track.samples.len());
            for sample in &track.samples {
                let ns = i128::from(nanoseconds(sample.pts)?.checked_sub(first)?).max(0);
                let told = u64::try_from((ns * rate + 500_000_000) / 1_000_000_000).ok()?;
                let due = starts.last().map_or(0, |start| start.saturating_add(long));
                let follows = told.abs_diff(due) <= u64::try_from(rate / 100).ok()?;
                starts.push(if follows { due } else { told.max(due) });
            }
            let frames = starts.last()?.checked_add(long)?;
            let packets = Packets::Matroska {
                source: Shared(reader.clone()),
                file: Arc::clone(file),
                track: number,
            };
            Box::new(Lossless::new(decoder, packets, starts, frames)?)
        }
        _ => return None,
    };
    let at = i128::from(start.checked_sub(first)?) * i128::from(samples.rate());
    let at = i64::try_from((at + 500_000_000).div_euclid(1_000_000_000)).ok()?;
    Some(Placed {
        samples,
        at,
        heard: 0,
    })
}

/// A sound file of a kind only DiscCraft reads: a WAV file of one of [`crate::sound_codes`]' codings, or a CAF file of
/// one of them or of PCM. `None` for any other.
pub(crate) fn alone(
    reader: &SharedReader,
    head: &[u8],
    name: &str,
) -> Option<Arc<dyn MediaSource>> {
    let (container, samples) = if head.get(..4) == Some(b"caff") {
        ("CAF", caf(reader)?)
    } else {
        let wave = wave_chunks(reader, head)?;
        let format = Format::of_wave(&wave.format)?;
        let bytes = Chunks::new(reader.clone(), [wave.sound]);
        ("WAV", Coded::new(format, bytes, wave.frames)?)
    };
    let sound = Placed::from_the_start(Box::new(samples));
    let duration = i128::from(sound.samples.frames()) * i128::from(TICKS_PER_SECOND)
        / i128::from(sound.samples.rate().max(1));
    let info = MediaInfo {
        name: name.to_owned(),
        kind: MediaKind::AudioOnly,
        duration: Tick(i64::try_from(duration).unwrap_or(i64::MAX)),
        video: None,
        audio_streams: vec![sound.info()],
        container: container.to_owned(),
        start_timecode: None,
        file_size: Some(reader.len()),
    };
    Some(Arc::new(WithOwnSound {
        general: Arc::new(Silent(info.clone())),
        info,
        sounds: vec![Some(sound)],
    }))
}

/// What a WAV file's chunks say: its format, how many samples it has (when it says), and where its sound is.
struct Wave {
    format: Vec<u8>,
    frames: Option<u64>,
    sound: (u64, u32),
}

/// Looks through the chunks of the WAV file `reader`, whose first bytes are `head`: `None` when it is not one.
fn wave_chunks(reader: &SharedReader, head: &[u8]) -> Option<Wave> {
    if head.get(..4) != Some(b"RIFF") || head.get(8..12) != Some(b"WAVE") {
        return None;
    }
    let mut at = 12u64;
    let (mut format, mut frames) = (None, None);
    for _ in 0..MOST_PARTS {
        let head = read(reader, at, 8)?;
        let size = le32(&head, 4);
        let body = at.checked_add(8)?;
        match &code_at(&head, 0) {
            b"fmt " => format = Some(read(reader, body, size.min(MOST_FORMAT) as usize)?),
            b"fact" => frames = read(reader, body, 4).map(|fact| u64::from(le32(&fact, 0))),
            b"data" => {
                // A writer that was stopped leaves 0, or more than the file has.
                let held = u32::try_from(reader.len().saturating_sub(body)).unwrap_or(u32::MAX);
                let size = if size == 0 { held } else { size.min(held) };
                return Some(Wave {
                    format: format?,
                    frames,
                    sound: (body, size),
                });
            }
            _ => {}
        }
        at = body.checked_add(u64::from(size) + u64::from(size & 1))?;
    }
    None
}

/// The MPEG audio a WAV file holds (`WAVE_FORMAT_MPEG`, `WAVE_FORMAT_MPEGLAYER3`), as the bytes of such a file.
pub(crate) fn mpeg_in_wave(reader: &SharedReader, head: &[u8]) -> Option<Chunks> {
    let wave = wave_chunks(reader, head)?;
    matches!(wave.format.get(..2), Some(&[0x50 | 0x55, 0]))
        .then(|| Chunks::new(reader.clone(), [wave.sound]))
}

/// The PCM, G.711 or `ima4` of a CAF file.
fn caf(reader: &SharedReader) -> Option<Coded> {
    let mut at = 8u64;
    let (mut format, mut frames, mut sound) = (None, None, None);
    for _ in 0..MOST_PARTS {
        let Some(head) = read(reader, at, 12) else {
            break;
        };
        let size = i64::from_be_bytes(*head.last_chunk::<8>()?);
        let body = at.checked_add(12)?;
        match &code_at(&head, 0) {
            b"desc" => format = Some(caf_format(&read(reader, body, 32)?)?),
            // mNumberPackets, then mNumberValidFrames.
            b"pakt" => {
                frames = read(reader, body, 16)
                    .and_then(|table| table.last_chunk::<8>().copied())
                    .and_then(|valid| u64::try_from(i64::from_be_bytes(valid)).ok());
            }
            b"data" => {
                // An edit count, then the sound: to the end of the file when the size is -1.
                let held = reader.len().saturating_sub(body);
                let size = u64::try_from(size).map_or(held, |size| size.min(held));
                sound = Some((body.checked_add(4)?, size.checked_sub(4)?));
            }
            _ => {}
        }
        let Ok(size) = u64::try_from(size) else {
            break;
        };
        at = body.checked_add(size)?;
    }
    let (mut from, mut left) = sound?;
    let mut parts = Vec::new();
    while left > 0 {
        let size = u32::try_from(left).unwrap_or(u32::MAX);
        parts.push((from, size));
        from = from.checked_add(u64::from(size))?;
        left -= u64::from(size);
    }
    Coded::new(format?, Chunks::new(reader.clone(), parts), frames)
}

/// The format a CAF file's audio description (`desc`) gives, when it is one read here.
fn caf_format(desc: &[u8]) -> Option<Format> {
    let rate = f64::from_be_bytes(*desc.first_chunk::<8>()?).round() as u32;
    let [flags, packet, channels, bits] =
        [12, 16, 24, 28].map(|at| u32::from_be_bytes(code_at(desc, at)));
    let channels = usize::try_from(channels).ok()?;
    match &code_at(desc, 8) {
        b"lpcm" => {
            let bytes = usize::try_from(packet).ok()?.checked_div(channels)?;
            // Samples in more bytes than they need are left to craft-audio.
            let pcm = Pcm {
                bytes,
                is_float: flags & 1 != 0,
                is_big_endian: flags & 2 == 0,
            };
            (bytes.checked_mul(8) == usize::try_from(bits).ok())
                .then(|| Format::plain(Coding::Pcm(pcm), channels, rate))
                .flatten()
        }
        b"ulaw" => Format::plain(Coding::MuLaw, channels, rate),
        b"alaw" => Format::plain(Coding::ALaw, channels, rate),
        b"ima4" => Format::quicktime_ima(channels, rate),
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

    use super::*;
    use std::process::Command;

    /// Bytes in memory as a reader.
    struct Bytes(Vec<u8>);

    impl ByteReader for Bytes {
        fn len(&self) -> u64 {
            self.0.len() as u64
        }

        fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
            let start = usize::try_from(offset).unwrap();
            let source = start
                .checked_add(buf.len())
                .and_then(|end| self.0.get(start..end))
                .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "past the end"))?;
            buf.copy_from_slice(source);
            Ok(())
        }
    }

    #[test]
    fn chunks_read_as_one_stream_across_their_ends() {
        let file: Vec<u8> = (0..100u8).collect();
        let reader: SharedReader = Arc::new(Bytes(file));
        // Bytes 10..13 and 13..15, then (an empty chunk) 40..43, then 70..80.
        let chunks = Chunks::new(reader, [(10, 3), (13, 2), (20, 0), (40, 3), (70, 10)]);
        assert_eq!((chunks.len(), chunks.chunks.len()), (18, 3));
        let mut all = vec![0u8; 18];
        chunks.read_at(0, &mut all).unwrap();
        let expected: Vec<u8> = (10..15).chain(40..43).chain(70..80).collect();
        assert_eq!(all, expected);
        let mut middle = [0u8; 4];
        chunks.read_at(3, &mut middle).unwrap();
        assert_eq!(middle, [13, 14, 40, 41]);
        assert!(chunks.read_at(15, &mut [0u8; 4]).is_err(), "past the end");
    }

    /// A sound whose every sample is its number.
    struct Numbers(u64);

    impl Samples for Numbers {
        fn rate(&self) -> u32 {
            48_000
        }

        fn channels(&self) -> usize {
            1
        }

        fn frames(&self) -> u64 {
            self.0
        }

        fn read(&self, first: u64, count: usize) -> Result<Vec<Vec<f32>>, String> {
            assert!(first + count as u64 <= self.0, "past the end");
            Ok(vec![
                (0..count).map(|at| (first + at as u64) as f32).collect(),
            ])
        }

        fn described(&self) -> (String, Option<u32>) {
            (String::new(), None)
        }
    }

    /// A sound that starts after its file does, and one whose first samples an edit hides.
    #[test]
    fn a_sound_is_silent_where_it_is_not() {
        let late = Placed {
            samples: Box::new(Numbers(5)),
            at: -3,
            heard: 1,
        };
        assert_eq!(
            late.own(0, 10).unwrap(),
            [[0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 0.0, 0.0]]
        );
        assert_eq!(late.own(-4, 2).unwrap(), [[0.0, 0.0]]);
        assert_eq!(late.own(100, 2).unwrap(), [[0.0, 0.0]]);
        let cut = Placed {
            samples: Box::new(Numbers(5)),
            at: 2,
            heard: 2,
        };
        assert_eq!(cut.own(-1, 5).unwrap(), [[0.0, 2.0, 3.0, 4.0, 0.0]]);
    }

    /// Files of noise behind each container's first bytes are refused or read, never a panic.
    #[test]
    fn hostile_files_are_read_safely() {
        let mut noise = 7u32;
        let mut byte = || {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (noise >> 24) as u8
        };
        let chunk = |id: &[u8; 4], size: [u8; 4], body: &[u8]| {
            let mut chunk = id.to_vec();
            chunk.extend(size);
            chunk.extend(body);
            chunk
        };
        for round in 0..400u32 {
            let mut file = b"RIFF\xFF\xFF\xFF\xFFWAVE".to_vec();
            let tag = [2u8, 6, 7, 0x11, 0x55][round as usize % 5];
            let mut format = vec![tag, 0, byte() % 4, 0, byte(), byte(), 0, 0, 0, 0, 0, 0];
            format.extend([byte(), byte() % 2, 4, 0, 4, 0]);
            format.extend((0..16).map(|_| byte()));
            file.extend(chunk(b"fmt ", [format.len() as u8, 0, 0, 0], &format));
            file.extend(chunk(
                b"fact",
                [4, 0, 0, 0],
                &[byte(), byte(), byte(), byte()],
            ));
            let sound: Vec<u8> = (0..700).map(|_| byte()).collect();
            file.extend(chunk(b"data", [byte(), byte(), byte() % 2, 0], &sound));
            let mut caf = b"caff\0\x01\0\0desc\0\0\0\0\0\0\0\x20".to_vec();
            caf.extend(8000f64.to_be_bytes());
            caf.extend([b"lpcm", b"ulaw", b"ima4", b"alaw"][round as usize % 4]);
            for value in [byte() % 4, byte(), byte() % 80, byte() % 10, byte()] {
                caf.extend([0, 0, 0, value]);
            }
            caf.extend(b"data");
            caf.extend([[0xFF; 8], [0, 0, 0, 0, 0, 0, 2, byte()]][round as usize % 2]);
            caf.extend(&sound);
            for file in [file, caf] {
                let head = file.get(..4096).unwrap_or(&file).to_vec();
                let reader: SharedReader = Arc::new(Bytes(file));
                let _ = mpeg_in_wave(&reader, &head);
                let Some(sound) = alone(&reader, &head, "noise") else {
                    continue;
                };
                assert!(sound.info().duration.0 > 0);
                for start in [-10, 0, 333, 100_000, 1 << 40] {
                    let read = sound.audio(start, 500, 48_000).unwrap();
                    assert!(read.channels.iter().all(|channel| channel.len() == 500));
                }
            }
        }
    }

    /// The first sound stream of `path` at its own rate, whole, read in pieces from its end to its start.
    fn own(path: &Path) -> (u32, Vec<Vec<f32>>, String) {
        let source = crate::source::Source::open_audio(path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let stream = source.info().audio_streams[0].clone();
        let media = source.media();
        let frames = source.info().duration.0 as i128 * i128::from(stream.sample_rate)
            / i128::from(TICKS_PER_SECOND);
        let frames = usize::try_from(frames).unwrap();
        let mut out = vec![vec![0.0f32; frames]; stream.channels as usize];
        const PIECE: usize = 4_999;
        for piece in (0..frames.div_ceil(PIECE)).rev() {
            let (at, count) = (piece * PIECE, PIECE.min(frames - piece * PIECE));
            let read = media
                .audio_stream(0, at as i64, count, stream.sample_rate)
                .unwrap();
            for (out, read) in out.iter_mut().zip(&read.channels) {
                out[at..at + count].copy_from_slice(read);
            }
        }
        (stream.sample_rate, out, stream.codec)
    }

    /// How far apart (the largest sample difference, in 16-bit steps) `path` is as DiscCraft reads it and as ffmpeg
    /// (the oracle) does, with what it is called. The last ADPCM block goes on past the end of the pictures.
    fn off(ffmpeg: &Path, path: &Path) -> (f64, u32, String) {
        let (rate, read, codec) = own(path);
        let made = Command::new(ffmpeg)
            .args(["-v", "error", "-i"])
            .arg(path)
            .args(["-map", "0:a:0", "-f", "f32le", "-"])
            .output()
            .unwrap();
        let channels = read.len();
        let wanted: Vec<f32> = made
            .stdout
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect();
        let frames = read[0].len().min(wanted.len() / channels);
        assert!(
            frames.abs_diff(wanted.len() / channels) < 2_100,
            "{}: {frames} frames of {}",
            path.display(),
            wanted.len() / channels
        );
        let mut off = 0.0f64;
        for frame in 0..frames {
            for (channel, read) in read.iter().enumerate() {
                let wanted = f64::from(wanted[frame * channels + channel]);
                off = off.max((f64::from(read[frame]) - wanted).abs() * 32768.0);
            }
        }
        (off, rate, codec)
    }

    /// M6.825: what the media reader has no decoder for, or reads at a wrong rate, made by ffmpeg and read as ffmpeg
    /// reads it: two sweeps, one a channel.
    #[test]
    fn sound_is_read_as_ffmpeg_reads_it() {
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("skipped: no ffmpeg");
            return;
        };
        let dir = disccraft_test_support::TempDir::new("own-sound").unwrap();
        // A file, its sound's codec, rate and channels, and what DiscCraft calls it.
        let cases: &[(&str, &str, u32, u32, &str)] = &[
            ("a.avi", "pcm_mulaw", 8_000, 1, "G.711 µ-law"),
            ("b.avi", "pcm_alaw", 11_025, 2, "G.711 A-law"),
            ("c.avi", "adpcm_ima_wav", 11_025, 1, "IMA ADPCM"),
            ("d.avi", "adpcm_ima_wav", 44_100, 2, "IMA ADPCM"),
            ("e.avi", "adpcm_ms", 22_050, 2, "Microsoft ADPCM"),
            ("f.mov", "pcm_mulaw", 8_000, 1, "G.711 µ-law"),
            ("g.mov", "pcm_alaw", 48_000, 2, "G.711 A-law"),
            ("h.mov", "adpcm_ima_qt", 8_000, 1, "IMA ADPCM"),
            ("i.mov", "adpcm_ima_qt", 44_100, 2, "IMA ADPCM"),
            ("j.mkv", "adpcm_ms", 48_000, 1, "Microsoft ADPCM"),
            ("k.mkv", "pcm_mulaw", 8_000, 2, "G.711 µ-law"),
            ("l.mkv", "alac", 44_100, 2, "ALAC"),
            ("m.wav", "pcm_alaw", 8_000, 1, "G.711 A-law"),
            ("n.wav", "adpcm_ms", 44_100, 1, "Microsoft ADPCM"),
            ("o.wav", "adpcm_ima_wav", 48_000, 2, "IMA ADPCM"),
            ("p.caf", "pcm_s16le", 44_100, 2, "PCM"),
            ("q.caf", "pcm_s24be", 96_000, 2, "PCM"),
            ("r.caf", "pcm_f32be", 48_000, 1, "PCM"),
            ("s.caf", "adpcm_ima_qt", 44_100, 2, "IMA ADPCM"),
            ("t.caf", "alac", 48_000, 2, "ALAC"),
            ("u.m4a", "alac", 88_200, 2, "ALAC"),
            ("v.m4a", "alac", 192_000, 1, "ALAC"),
            ("w.mp4", "flac", 96_000, 2, "FLAC"),
            ("x.mp4", "alac", 96_000, 2, "ALAC"),
        ];
        let mut wrong = Vec::new();
        for &(name, codec, rate, channels, called) in cases {
            let file = dir.join(name);
            let sweep = |from: u32| format!("0.4*sin(2*PI*({from}*t+{}*t*t))", rate / 20);
            let sides = (1..=channels)
                .map(|side| sweep(side * 150))
                .collect::<Vec<_>>()
                .join("|");
            let mut command = Command::new(&ffmpeg);
            command.args(["-v", "error", "-nostdin", "-y"]);
            let has_video = matches!(
                file.extension().and_then(|ext| ext.to_str()),
                Some("avi" | "mov" | "mkv" | "mp4")
            );
            if has_video {
                command.args(["-f", "lavfi", "-i", "testsrc2=s=160x120:r=15:d=3"]);
            }
            let made = command
                .args(["-f", "lavfi", "-i"])
                .arg(format!("aevalsrc={sides}:s={rate}:d=3"))
                .args(["-c:v", "mjpeg", "-q:v", "5", "-strict", "-2", "-c:a", codec])
                .arg(&file)
                .status()
                .unwrap();
            assert!(made.success(), "{name}");
            let (off, own_rate, codec) = off(&ffmpeg, &file);
            let has_high_rate = rate > 65_535 && !name.ends_with(".caf");
            assert_eq!(sound_was_misread(&file), has_high_rate, "{name}");
            println!("{name}: {off:.2} steps off, {own_rate} Hz, {codec}");
            if off > 0.1 || own_rate != rate || codec != called {
                wrong.push(format!("{name}: {off:.2} steps, {own_rate} Hz, {codec}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
}
