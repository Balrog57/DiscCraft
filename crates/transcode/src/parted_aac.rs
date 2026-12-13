//! M6.856: an AAC file (ADTS) whose channels change: a broadcast has stereo, 5.1 and two programmes one after another, and
//! its sound taken out of a transport stream ([`crate::ts_audio`]) has them in one file. A decoder goes by the channels of
//! one of them, and the frames with others were silent. Here each stretch of frames of one kind is a file of its own
//! ([`crate::sound_file`]), and its channels go to their speakers of the one with the most, as loud as they were.

use std::path::Path;
use std::sync::Arc;

use filmcraft_frame::{AudioBuffer, VideoFrame};
use filmcraft_media::reader::SharedReader;
use filmcraft_media::{FrameRequest, MediaError, MediaInfo, MediaSource};
use filmcraft_time::Tick;

use crate::TICKS_PER_SECOND;
use crate::own_sound::Chunks;
use crate::speakers::Mix;

/// A stretch of the file: where it starts (in sample frames of the file's rate), and its sound, when it can be decoded,
/// with how its channels go into the file's.
struct Part {
    from: u64,
    sound: Option<(Arc<dyn MediaSource>, Mix)>,
}

struct Parted {
    parts: Vec<Part>,
    info: MediaInfo,
    rate: u32,
    channels: usize,
    frames: u64,
}

/// The remembered fact whether the channels of an AAC file change.
const PARTED: &str = "parted AAC";

/// The stretches of the AAC file `path` when there are several, else none. A file of one kind is not read through each
/// time it is asked for.
fn stretches(path: &Path) -> Vec<crate::aac::Part> {
    if crate::media_cache::fact(PARTED, path).as_deref() == Some("0") {
        return Vec::new();
    }
    let stretches = crate::aac::parts(path);
    let are_several = stretches.len() > 1;
    crate::media_cache::remember(PARTED, path, if are_several { "1" } else { "0" });
    if are_several { stretches } else { Vec::new() }
}

/// Whether `path` is an AAC file whose channels or rate change.
pub(crate) fn is_parted(path: &Path) -> bool {
    let is_aac = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("aac"));
    is_aac && !stretches(path).is_empty()
}

/// The AAC file `path`, read by `reader`, when its channels or its rate change in it.
pub(crate) fn open(name: &str, path: &Path, reader: &SharedReader) -> Option<Arc<dyn MediaSource>> {
    let stretches = stretches(path);
    if stretches.is_empty() {
        return None;
    }
    let all = crate::aac::widest(&stretches);
    let sounds: Vec<Option<(Arc<dyn MediaSource>, _)>> = stretches
        .iter()
        .map(|stretch| {
            let bytes = Chunks::within(reader.clone(), stretch.at, stretch.length);
            crate::sound_file::open_part(name, Arc::new(bytes), "aac").ok()
        })
        .collect();
    let streams = || {
        let infos = sounds.iter().flatten().map(|(sound, _)| sound.info());
        infos.filter_map(|info| info.audio_streams.first())
    };
    let rate = streams().map(|stream| stream.sample_rate).max()?;
    let mut info = sounds.iter().flatten().next()?.0.info().clone();
    let mut parts = Vec::with_capacity(stretches.len());
    let mut frames = 0_u64;
    for (stretch, sound) in stretches.iter().zip(sounds) {
        let sound = sound.and_then(|(sound, told)| {
            let channels = sound.info().audio_streams.first()?.channels;
            let channels = usize::try_from(channels).ok()?;
            let speakers = told
                .or_else(|| stretch.speakers.clone())
                .filter(|speakers| speakers.len() == channels)
                .unwrap_or_else(|| crate::speakers::usual(channels));
            let mix = Mix::between(&speakers, &all);
            Some((sound, mix))
        });
        parts.push(Part {
            from: frames,
            sound,
        });
        let length = u128::from(stretch.samples) * u128::from(rate);
        let length = length / u128::from(stretch.rate.max(1));
        frames = frames.saturating_add(u64::try_from(length).unwrap_or(u64::MAX));
    }
    let stream = info.audio_streams.first_mut()?;
    stream.sample_rate = rate;
    stream.channels = u32::try_from(all.len()).ok().filter(|&count| count > 0)?;
    let duration = i128::from(frames) * i128::from(TICKS_PER_SECOND) / i128::from(rate.max(1));
    info.duration = Tick(i64::try_from(duration).ok()?);
    info.file_size = Some(reader.len());
    Some(Arc::new(Parted {
        parts,
        info,
        rate,
        channels: all.len(),
        frames,
    }))
}

impl Parted {
    /// `count` frames at the file's own rate from frame `start` on, silent where there are none.
    fn own(&self, start: i64, count: usize) -> Result<Vec<Vec<f32>>, MediaError> {
        let mut out = vec![vec![0.0_f32; count]; self.channels];
        let from = u64::try_from(start.max(0)).unwrap_or(0);
        let end = start.saturating_add(i64::try_from(count).unwrap_or(i64::MAX));
        let end = u64::try_from(end.max(0)).unwrap_or(0).min(self.frames);
        let before = self
            .parts
            .partition_point(|part| part.from <= from)
            .saturating_sub(1);
        for (number, part) in self.parts.iter().enumerate().skip(before) {
            let next = self.parts.get(number.saturating_add(1));
            let first = part.from.max(from);
            let last = next.map_or(end, |next| next.from.min(end));
            if part.from >= end {
                break;
            }
            let (Some((sound, mix)), true) = (&part.sound, first < last) else {
                continue;
            };
            let length = usize::try_from(last - first).unwrap_or(0);
            let within = i64::try_from(first - part.from).unwrap_or(i64::MAX);
            let read = sound.audio(within, length, self.rate)?;
            let mixed = mix.planar(&read.channels, length);
            let at = i128::from(first) - i128::from(start);
            let at = usize::try_from(at).unwrap_or(usize::MAX);
            for (out, mixed) in out.iter_mut().zip(mixed) {
                for (out, sample) in out.iter_mut().skip(at).zip(mixed) {
                    *out = sample;
                }
            }
        }
        Ok(out)
    }
}

impl MediaSource for Parted {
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
        if frames == 0 || sample_rate == 0 {
            return Ok(AudioBuffer::silence(
                sample_rate.max(1),
                self.channels,
                frames,
            ));
        }
        let channels = if sample_rate == self.rate {
            self.own(start, frames)?
        } else {
            let conversion = crate::rate::conversion(self.rate, sample_rate)
                .ok_or_else(|| MediaError::Decode("no sound rate to convert".to_string()))?;
            let (first, count) = conversion
                .input_span(start, frames)
                .ok_or_else(|| MediaError::Decode("sound position out of range".to_string()))?;
            let source = self.own(first, count)?;
            conversion.convert(start, frames, first, &source, Some(self.frames))
        };
        Ok(AudioBuffer {
            sample_rate,
            channels,
        })
    }
}
