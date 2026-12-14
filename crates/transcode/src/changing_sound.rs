//! M6.991: sound whose channels change on the way inside MP4, QuickTime and Matroska files: a broadcast's Dolby Digital
//! (stereo, 5.1, mono one after another) or MPEG audio (mono and stereo) put into one of them as it is. The media reader
//! gives such a sound the channels of its first frame: of 5.1 after stereo only the front left and right were heard, and of
//! stereo after 5.1 the right came out of the centre, the LFE and both surrounds. Its frames are read here as the raw file
//! they would be ([`crate::sound_file`], which plays every part from its own speakers), each at its time in the file.

use std::io;
use std::path::Path;
use std::sync::Arc;

use craft_media::CodecId;
use craft_media::isobmff;
use craft_media::matroska::{self, OpenOptions};
use filmcraft_media::MediaSource;
use filmcraft_media::reader::{ByteReader, FileReader, SharedReader};

use crate::own_sound::Chunks;
use crate::own_source::Shared;
use crate::placed_sound::{FrameLength, PlacedSound, runs, steadied};

/// The remembered fact whether a file has such a sound.
const CHANGES: &str = "changing sound";
/// The bytes of a frame its header is in.
const HEAD: usize = 8;

/// The containers looked into.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Container {
    Matroska,
    Mp4,
}

impl Container {
    fn of(head: &[u8]) -> Option<Self> {
        if head.get(..4) == Some(&[0x1A, 0x45, 0xDF, 0xA3]) {
            return Some(Self::Matroska);
        }
        matches!(
            head.get(4..8),
            Some(b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip")
        )
        .then_some(Self::Mp4)
    }
}

/// A sound's frames in its file.
struct Frames {
    codec: CodecId,
    places: Vec<(u64, u32)>,
    /// What goes in front of each: some Matroska files leave the same first bytes of every frame out.
    prefix: Vec<u8>,
    /// When each is heard (90 kHz on the file's clock; `None`: after the one before).
    times: Vec<Option<i64>>,
    /// The first one that is heard (a cut hides those before it).
    heard: usize,
}

/// What a frame says of its channels.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Said {
    Dolby(u8, bool),
    Mpeg(bool),
}

/// Whether the frames of `codec` say their channels each for itself.
fn is_told_by_frames(codec: CodecId) -> bool {
    matches!(
        codec,
        CodecId::Ac3 | CodecId::Eac3 | CodecId::Mp1 | CodecId::Mp2 | CodecId::Mp3
    )
}

impl Frames {
    fn said(&self, reader: &SharedReader, frame: usize) -> Option<Said> {
        let (at, size) = *self.places.get(frame)?;
        let mut head = self.prefix.clone();
        let wanted = HEAD.saturating_sub(head.len()).min(size as usize);
        head.extend(crate::avi::read(reader, at, wanted)?);
        if matches!(self.codec, CodecId::Ac3 | CodecId::Eac3) {
            let header = craft_audio::ac3::parse_header(&head).ok()?;
            let heard = header.is_primary();
            return heard.then_some(Said::Dolby(header.acmod, header.lfeon));
        }
        crate::raw_mpa::header(&head).map(|header| Said::Mpeg(header.mono))
    }

    /// Whether its channels change, as far as frames over the whole of it tell. `sounds`: how many the file has.
    fn change(&self, reader: &SharedReader, sounds: usize) -> bool {
        let mut first = None;
        crate::ts_audio::looked_at(self.places.len(), sounds)
            .into_iter()
            .filter_map(|frame| self.said(reader, frame))
            .any(|said| *first.get_or_insert(said) != said)
    }

    /// The sound, counted from the time `start` of the file (90 kHz).
    fn placed(&self, name: &str, reader: &SharedReader, start: i64) -> Option<PlacedSound> {
        let extension = match self.codec {
            CodecId::Ac3 => "ac3",
            CodecId::Eac3 => "eac3",
            CodecId::Mp3 => "mp3",
            _ => "mp2",
        };
        let chunks = || Chunks::new(reader.clone(), self.places.iter().copied());
        let bytes: SharedReader = if self.prefix.is_empty() {
            Arc::new(chunks())
        } else {
            Arc::new(Prefixed::new(reader.clone(), self)?)
        };
        let (media, _) = crate::sound_file::open_part(name, bytes, extension).ok()?;
        let info = media.info();
        let rate = info.audio_streams.first()?.sample_rate;
        let count = u64::try_from(self.places.len())
            .ok()
            .filter(|&count| count > 0)?;
        // (Whole samples: all but a raw file's last frame are alike.)
        let samples =
            i128::from(info.duration.0) * i128::from(rate) / i128::from(crate::TICKS_PER_SECOND);
        let length = FrameLength {
            samples: i64::try_from((samples + i128::from(count) / 2) / i128::from(count)).ok()?,
            rate: i64::from(rate),
        };
        let ahead = u64::try_from(self.heard).ok()?;
        let mut runs = runs(self.times.get(self.heard..)?, length);
        for run in &mut runs {
            run.frame = run.frame.saturating_add(ahead);
        }
        PlacedSound::new(media, &runs, count, start)
    }
}

/// The frames of a sound one after another, each behind the same bytes.
struct Prefixed {
    reader: SharedReader,
    places: Vec<(u64, u32)>,
    prefix: Vec<u8>,
    /// Where each frame starts, and where the last one ends.
    starts: Vec<u64>,
}

impl Prefixed {
    fn new(reader: SharedReader, frames: &Frames) -> Option<Self> {
        let mut at = 0_u64;
        let mut starts = vec![at];
        for (_, size) in &frames.places {
            at = at.checked_add(u64::try_from(frames.prefix.len()).ok()?)?;
            at = at.checked_add(u64::from(*size))?;
            starts.push(at);
        }
        Some(Self {
            reader,
            places: frames.places.clone(),
            prefix: frames.prefix.clone(),
            starts,
        })
    }
}

impl ByteReader for Prefixed {
    fn len(&self) -> u64 {
        self.starts.last().copied().unwrap_or(0)
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let past_end = || io::Error::new(io::ErrorKind::UnexpectedEof, "past the end of the sound");
        let mut rest = buf;
        let mut at = offset;
        while !rest.is_empty() {
            let frame = self.starts.partition_point(|start| *start <= at);
            let frame = frame.checked_sub(1).ok_or_else(past_end)?;
            let (place, size) = *self.places.get(frame).ok_or_else(past_end)?;
            let start = self.starts.get(frame).copied().ok_or_else(past_end)?;
            let within = usize::try_from(at.saturating_sub(start)).map_err(|_| past_end())?;
            let count = match self.prefix.get(within..).filter(|left| !left.is_empty()) {
                Some(left) => {
                    let count = left.len().min(rest.len());
                    for (out, byte) in rest.iter_mut().zip(left) {
                        *out = *byte;
                    }
                    count
                }
                None => {
                    let within = within.saturating_sub(self.prefix.len());
                    let count = (size as usize).saturating_sub(within).min(rest.len());
                    let out = rest.get_mut(..count).filter(|out| !out.is_empty());
                    let out = out.ok_or_else(past_end)?;
                    self.reader
                        .read_at(place.saturating_add(within as u64), out)?;
                    count
                }
            };
            at = at.saturating_add(count as u64);
            rest = rest.get_mut(count..).ok_or_else(past_end)?;
        }
        Ok(())
    }
}

/// Nanoseconds in the 90 kHz clock's ticks (the nearest one).
fn in_90k(ns: i64) -> i64 {
    let ticks = (i128::from(ns) * 9 + 50_000).div_euclid(100_000);
    i64::try_from(ticks).unwrap_or(i64::MAX)
}

/// The sounds of an MP4 or QuickTime file whose frames say their channels, in its order (`None` for the others), and when
/// the file starts (90 kHz).
fn in_mp4(reader: &SharedReader) -> Option<(Vec<Option<Frames>>, i64)> {
    use crate::file_start::{mp4_ns, of_mp4, track_start};
    let file = isobmff::open(Shared(reader.clone())).ok()?;
    let sounds = file
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| track.kind == isobmff::TrackKind::Audio);
    let video = file
        .track_of_kind(isobmff::TrackKind::Video)
        .or_else(|| sounds.clone().next().map(|(number, _)| number))?;
    let start = in_90k(of_mp4(&file, video)?);
    let sounds = sounds.map(|(_, track)| {
        let codec = track.codec_params().codec;
        if !is_told_by_frames(codec) || track.has_mixed_descriptions() {
            return None;
        }
        let shown = track_start(track)?.checked_sub(track.edit_offset)?;
        let heard = track
            .samples
            .iter()
            .position(|sample| sample.pts.saturating_add(i64::from(sample.duration)) > shown)?;
        let time = |pts: i64| mp4_ns(pts.checked_add(track.edit_offset)?, track.timescale);
        Some(Frames {
            codec,
            places: track
                .samples
                .iter()
                .map(|sample| (sample.offset, sample.size))
                .collect(),
            prefix: Vec::new(),
            times: track
                .samples
                .iter()
                .map(|sample| time(sample.pts).map(in_90k))
                .collect(),
            heard,
        })
    });
    Some((sounds.collect(), start))
}

/// [`in_mp4`] of a Matroska file. One without any such sound is not read through for its index.
fn in_matroska(reader: &SharedReader) -> Option<(Vec<Option<Frames>>, i64)> {
    use crate::file_start::{matroska_ns, of_matroska};
    let opened = |index: bool| {
        let options = OpenOptions {
            index,
            verify_crc: false,
            index_limit: None,
        };
        matroska::open_with(Shared(reader.clone()), &options).ok()
    };
    let is_told = |track: &matroska::Track| {
        track.kind == matroska::TrackKind::Audio
            && is_told_by_frames(track.codec_params().codec)
            && track.frames_readable()
    };
    if !opened(false)?.tracks.iter().any(is_told) {
        return None;
    }
    let file = opened(true)?;
    let video = file
        .track_of_kind(matroska::TrackKind::Video)
        .or_else(|| file.track_of_kind(matroska::TrackKind::Audio))?;
    let start = in_90k(of_matroska(&file, video)?);
    let sounds = file
        .tracks
        .iter()
        .filter(|track| track.kind == matroska::TrackKind::Audio)
        .map(|track| {
            let delay = i64::try_from(track.codec_delay_ns).ok()?;
            // (The frames of one block have its time.)
            let time = |sample: &matroska::Sample| {
                let alone = sample.lace == 0;
                let time = alone.then(|| matroska_ns(sample.pts, track.timebase))??;
                time.checked_add(delay).map(in_90k)
            };
            is_told(track).then(|| Frames {
                codec: track.codec_params().codec,
                places: track
                    .samples
                    .iter()
                    .map(|sample| (sample.offset, sample.size))
                    .collect(),
                prefix: track.stripped_header().unwrap_or_default().to_vec(),
                times: track.samples.iter().map(time).collect(),
                heard: 0,
            })
        });
    Some((sounds.collect(), start))
}

/// The sounds of the file `reader` (a `container`) whose channels change, in its order, and when the file starts; `None`
/// when there are none.
fn changing(reader: &SharedReader, container: Container) -> Option<(Vec<Option<Frames>>, i64)> {
    let (mut sounds, start) = match container {
        Container::Matroska => in_matroska(reader)?,
        Container::Mp4 => in_mp4(reader)?,
    };
    let count = sounds.len();
    for sound in &mut sounds {
        if sound
            .as_ref()
            .is_some_and(|frames| !frames.change(reader, count))
        {
            *sound = None;
        }
    }
    sounds
        .iter()
        .any(Option::is_some)
        .then_some((sounds, start))
}

/// `general`, the media reader's source of the file `path` (read by `reader`; its first bytes are `head`), with the sounds
/// whose channels change read here; `general` itself when it has none.
pub(crate) fn with_changing_sound(
    path: &Path,
    reader: &SharedReader,
    head: &[u8],
    general: Arc<dyn MediaSource>,
) -> Arc<dyn MediaSource> {
    let streams = general.info().audio_streams.len();
    let Some(container) = Container::of(head).filter(|_| streams > 0) else {
        return general;
    };
    if crate::media_cache::fact(CHANGES, path).as_deref() == Some("0") {
        return general;
    }
    let found = changing(reader, container);
    crate::media_cache::remember(CHANGES, path, if found.is_some() { "1" } else { "0" });
    let Some((sounds, start)) = found.filter(|(sounds, _)| sounds.len() == streams) else {
        return general;
    };
    let name = &general.info().name;
    let placed = sounds
        .iter()
        .map(|sound| sound.as_ref()?.placed(name, reader, start));
    let placed = placed.collect();
    steadied(general, placed)
}

/// Whether the file `path` is an MP4, QuickTime or Matroska file with a sound whose channels change: what was made of it
/// before M6.991 is made again. The answer is remembered.
pub(crate) fn has_changing_sound(path: &Path) -> bool {
    if let Some(known) = crate::media_cache::fact(CHANGES, path) {
        return known == "1";
    }
    let Ok(reader) = FileReader::open(path) else {
        return false;
    };
    let reader: SharedReader = Arc::new(reader);
    let found = crate::avi::read(&reader, 0, HEAD)
        .and_then(|head| Container::of(&head))
        .is_some_and(|container| changing(&reader, container).is_some());
    crate::media_cache::remember(CHANGES, path, if found { "1" } else { "0" });
    found
}
