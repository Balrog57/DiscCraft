//! M6.1040: DTS sound inside a video file (MKV, MP4 / QuickTime, a transport or a program stream) and in DTS files that
//! are more than core frames one after another (M6.1073: also in a WAV, [`crate::coded_words`]). DiscCraft has no decoder
//! for it, but a DVD and a Blu-ray carry its core
//! frames as they are, so a track's frames are taken out of their file here ([`write_dts`]): each where it is heard,
//! counted from the file's start as the decoded sound of the same file is ([`crate::file_start`],
//! [`crate::leading::video_start_90k`]), with silent frames of the same form where there is no sound.
//!
//! The frames are found by [`disccraft_psmux::es::dts::Cores`]: DTS-HD's extension is left out, as on an imported
//! Blu-ray ([`crate::bd_dts`]).
//!
//! A DTS stream of a transport stream is not listed by the media reader. Those a disc carries are listed behind the
//! streams it lists ([`crate::listed`]), so that the streams of projects made before keep their numbers.

use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use craft_media::ReadSeekSource;
use craft_media::isobmff;
use craft_media::matroska::{self, OpenOptions};
use craft_media::mpegts::{self, Codec, Kind, StreamId};
use disccraft_psmux::es::DtsForm;
use disccraft_psmux::es::dts::{self, Cores};

use crate::TranscodeError;
use crate::coded_words::{Unpacked, Words};
use crate::near_units::NearUnits;
use crate::placed_sound::{FrameLength, runs};
use crate::undecoded::listed_sound;

/// How many pieces (samples, packets) of a stream are looked at for its first core frame.
const TRIED: usize = 16;
/// The bytes of a DTS file read at a time.
const CHUNK: usize = 1 << 20;
/// The 90 kHz clock's ticks in a second.
const SECOND: i64 = 90_000;
/// The most silent frames written in a row: more than a day of them.
const MOST_SILENT: i64 = 10_000_000;

/// The DTS sound of a stream, by its first core frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DtsSound {
    /// What its frames have in common.
    pub form: DtsForm,
    /// The bytes of a frame.
    pub frame_bytes: usize,
}

impl DtsSound {
    /// The sound of the core frame `frame`.
    pub(crate) fn of(frame: &[u8]) -> Option<Self> {
        let (form, frame_bytes) = dts::frame_form(frame)?;
        Some(Self { form, frame_bytes })
    }

    /// What a disc's multiplexer asks of a frame.
    #[must_use]
    pub const fn frame(self) -> dts::DtsFrame {
        dts::DtsFrame {
            len: self.frame_bytes,
            sample_rate: self.form.sample_rate,
            channels: self.form.channels,
        }
    }

    /// Why a disc cannot carry it; `None` when it can.
    #[must_use]
    pub fn problem(self) -> Option<String> {
        dts::disc_problem(self.frame())
    }

    /// Its bits a second, as its frames have them.
    #[must_use]
    pub fn bit_rate(self) -> u32 {
        let bits = (self.frame_bytes as u64)
            .saturating_mul(8)
            .saturating_mul(u64::from(self.form.sample_rate));
        u32::try_from(bits / u64::from(self.form.frame_samples.max(1))).unwrap_or(u32::MAX)
    }

    /// As a remembered fact.
    pub(crate) fn told(self) -> String {
        let form = self.form;
        format!(
            "{},{},{},{},{},{}",
            form.sample_rate,
            form.frame_samples,
            form.channels,
            form.arrangement,
            u8::from(form.lfe),
            self.frame_bytes
        )
    }

    /// [`told`](Self::told) read back.
    pub(crate) fn heard(told: &str) -> Option<Self> {
        let mut parts = told.split(',').map(str::parse::<u32>);
        let mut next = || parts.next()?.ok();
        let form = DtsForm {
            sample_rate: next()?,
            frame_samples: next()?,
            channels: u8::try_from(next()?).ok()?,
            arrangement: u8::try_from(next()?).ok()?,
            lfe: next()? == 1,
        };
        let frame_bytes = usize::try_from(next()?).ok()?;
        Some(Self { form, frame_bytes })
    }
}

/// A DTS stream in its file.
struct Stream {
    /// How many pieces it has.
    count: usize,
    /// When each is heard (90 kHz from the file's start); `None`: after the one before.
    times: Vec<Option<i64>>,
    /// When the first one is, if it names no time.
    starts: i64,
    /// The first one that is heard (an edit list hides those before it).
    heard: usize,
    pieces: Pieces,
}

/// Where the pieces of a stream are.
enum Pieces {
    /// A DTS file, or the part of a WAV that is one (M6.1073), read in chunks.
    Raw {
        file: File,
        start: u64,
        end: u64,
        /// How its bits stand, when it is not the plain stream.
        words: Option<Words>,
    },
    /// The samples of an MKV or an MP4 file, each behind the same bytes some Matroska files leave out.
    Samples {
        file: File,
        places: Vec<(u64, u32)>,
        prefix: Vec<u8>,
    },
    /// The units of a stream of a transport or program stream.
    Units {
        source: Box<ReadSeekSource<File>>,
        file: Arc<mpegts::File>,
        stream: usize,
    },
}

/// Puts up to `size` bytes of `file` from `at` on behind those of `bytes`.
fn append(file: &mut File, at: u64, size: u64, bytes: &mut Vec<u8>) -> io::Result<()> {
    let _ = file.seek(SeekFrom::Start(at))?;
    let _ = file.take(size).read_to_end(bytes)?;
    Ok(())
}

impl Stream {
    /// Reads the pieces that `wanted` names by their numbers, in order, and gives each to `take`, until it says to stop.
    fn read(
        &mut self,
        mut wanted: impl Iterator<Item = usize>,
        mut take: impl FnMut(usize, &[u8]) -> io::Result<bool>,
    ) -> io::Result<()> {
        let mut bytes = Vec::new();
        match &mut self.pieces {
            Pieces::Raw {
                file,
                start,
                end,
                words,
            } => {
                let mut unpacked = words.map(Unpacked::new);
                let mut own = Vec::new();
                for piece in wanted {
                    let at = (piece as u64).saturating_mul(CHUNK as u64);
                    let at = at.saturating_add(*start);
                    let size = end.saturating_sub(at).min(CHUNK as u64);
                    bytes.clear();
                    append(file, at, size, &mut bytes)?;
                    if let Some(unpacked) = &mut unpacked {
                        own.clear();
                        unpacked.take(&bytes, at.saturating_add(size) >= *end, &mut own);
                        std::mem::swap(&mut bytes, &mut own);
                    }
                    if !take(piece, &bytes)? {
                        break;
                    }
                }
            }
            Pieces::Samples {
                file,
                places,
                prefix,
            } => {
                for piece in wanted {
                    let Some(&(at, size)) = places.get(piece) else {
                        break;
                    };
                    bytes.clear();
                    bytes.extend_from_slice(prefix);
                    append(file, at, u64::from(size), &mut bytes)?;
                    if !take(piece, &bytes)? {
                        break;
                    }
                }
            }
            Pieces::Units {
                source,
                file,
                stream,
            } => {
                let mut units = NearUnits::new(&**source, file, *stream);
                // (A unit that cannot be read leaves a gap, as a lost packet does.)
                while let Some(piece) = wanted.next()
                    && take(piece, &units.read(piece).unwrap_or_default())?
                {}
            }
        }
        Ok(())
    }

    /// Its first core frame.
    fn first_frame(&mut self) -> Option<Vec<u8>> {
        let mut cores = Cores::default();
        let mut first = None;
        let looked = self.heard..self.count.min(self.heard.saturating_add(TRIED));
        self.read(looked, |_, bytes| {
            first = cores.take(bytes, None).into_iter().next();
            Ok(first.is_none())
        })
        .ok()?;
        first.map(|(_, frame)| frame)
    }
}

/// The kinds of files looked into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Container {
    Raw,
    /// A WAV whose samples are DTS (M6.1073).
    Wave,
    Matroska,
    Mp4,
    Transport,
    Program,
}

impl Container {
    pub(crate) fn of(path: &Path) -> Option<Self> {
        if crate::undecoded::is_dts_file(path) {
            return Some(Self::Raw);
        }
        let mut head = Vec::new();
        let file = File::open(path).ok()?;
        let _ = file.take(4096).read_to_end(&mut head).ok()?;
        if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
            return Some(Self::Matroska);
        }
        if head.starts_with(&[0, 0, 1, 0xBA]) {
            return Some(Self::Program);
        }
        if matches!(head.get(..4), Some(b"RIFF" | b"RF64" | b"BW64")) {
            let coded = crate::coded_words::in_wave(path)?;
            return coded.is_dts().then_some(Self::Wave);
        }
        if matches!(
            head.get(4..8),
            Some(b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip")
        ) {
            return Some(Self::Mp4);
        }
        crate::ts_streams::packet_layout(&head).map(|_| Self::Transport)
    }
}

/// The DTS sound of the stream `stream` (as DiscCraft numbers a file's sound streams) of the file at `path`, as far as a
/// disc may carry it: its core frames. `None` for other sound, and for DTS without a core (DTS Express).
#[must_use]
pub fn dts_sound(path: &Path, stream: usize) -> Option<DtsSound> {
    static KNOWN: crate::Answers<(), Vec<Option<DtsSound>>> = crate::Answers::new();
    let look = || dts_streams(path, Container::of(path)?);
    let streams = KNOWN.of(path, (), look)?;
    streams.get(stream).copied().flatten()
}

/// [`dts_sound`] of every sound stream of the file at `path`; none of a file without DTS. `None` when it cannot be read.
fn dts_streams(path: &Path, container: Container) -> Option<Vec<Option<DtsSound>>> {
    let look = || {
        let streams = streams(path, container)?.into_iter();
        Some(
            streams
                .map(|stream| DtsSound::of(&stream?.first_frame()?))
                .collect(),
        )
    };
    match container {
        Container::Raw | Container::Wave => facts(path, look),
        Container::Transport => {
            let own = listed_sound(path);
            if !own.iter().any(|(_, sound)| sound.dts().is_some()) {
                return Some(Vec::new());
            }
            let before = crate::audio_stream_count(path).checked_sub(own.len())?;
            let own = own.into_iter().map(|(_, sound)| sound.dts());
            Some(std::iter::repeat_n(None, before).chain(own).collect())
        }
        Container::Matroska | Container::Mp4 | Container::Program => {
            // Only a file that has any is looked into, and the streams must be the ones the media reader lists, one for
            // one.
            let undecoded = crate::undecoded_streams(path);
            let mut kinds = undecoded.iter().flatten();
            if !kinds.any(|kind| crate::undecoded::is_dts_name(kind)) {
                return Some(Vec::new());
            }
            facts(path, look).filter(|found| found.len() == undecoded.len())
        }
    }
}

/// What `look` finds out about the sound streams of the file at `path`, remembered. (Not when it cannot be read now.)
fn facts(
    path: &Path,
    look: impl FnOnce() -> Option<Vec<Option<DtsSound>>>,
) -> Option<Vec<Option<DtsSound>>> {
    // ("dts sound" was told before M6.1073, without DTS in words of 14 bits or with their low byte first.)
    const FACT: &str = "dts sound 2";
    if let Some(told) = crate::media_cache::fact(FACT, path) {
        return Some(told.split('|').map(DtsSound::heard).collect());
    }
    let found = look()?;
    let told: Vec<String> = found
        .iter()
        .map(|sound| sound.map(DtsSound::told).unwrap_or_default())
        .collect();
    crate::media_cache::remember(FACT, path, &told.join("|"));
    Some(found)
}

/// The sound streams of the file at `path`, in its order: `None` for those that are not DTS.
fn streams(path: &Path, container: Container) -> Option<Vec<Option<Stream>>> {
    match container {
        Container::Raw | Container::Wave => {
            let file = File::open(path).ok()?;
            let length = file.metadata().ok()?.len();
            let coded = match container {
                Container::Wave => Some(crate::coded_words::in_wave(path)?),
                _ => crate::coded_words::in_raw(path),
            };
            let (start, end) = coded.map_or((0, length), |coded| (coded.start, coded.end));
            let chunks = end.saturating_sub(start).div_ceil(CHUNK as u64);
            Some(vec![Some(Stream {
                count: usize::try_from(chunks).ok()?,
                times: Vec::new(),
                starts: coded.map_or(0, |coded| coded.at),
                heard: 0,
                pieces: Pieces::Raw {
                    file,
                    start,
                    end,
                    words: coded.map(|coded| coded.words),
                },
            })])
        }
        Container::Matroska => in_matroska(path),
        Container::Mp4 => in_mp4(path),
        Container::Transport | Container::Program => {
            let (_, file) = crate::ts_index::open(path)?;
            let sounds = file.streams.iter().enumerate();
            let sounds = sounds.filter(|(_, stream)| stream.kind() == Kind::Audio);
            let streams = sounds.map(|(number, stream)| {
                (stream.codec == Codec::Dts).then(|| in_stream(path, &file, number))?
            });
            Some(streams.collect())
        }
    }
}

/// The stream `stream`, as DiscCraft numbers a file's, of the file at `path`.
fn opened(path: &Path, stream: usize) -> Option<Stream> {
    let container = Container::of(path)?;
    if container != Container::Transport {
        return streams(path, container)?.get_mut(stream)?.take();
    }
    // (Those of a transport stream come after the ones the media reader lists.)
    let own = listed_sound(path);
    let before = crate::audio_stream_count(path).checked_sub(own.len())?;
    let (pid, _) = own.get(stream.checked_sub(before)?)?;
    let (_, file) = crate::ts_index::open(path)?;
    let is_it = |stream: &mpegts::Stream| matches!(stream.id, StreamId::Pid(id) if id == *pid);
    in_stream(path, &file, file.streams.iter().position(is_it)?)
}

/// Nanoseconds in the 90 kHz clock's ticks (the nearest one).
fn in_90k(ns: i64) -> i64 {
    let ticks = (i128::from(ns) * 9 + 50_000).div_euclid(100_000);
    i64::try_from(ticks).unwrap_or(i64::MAX)
}

fn in_mp4(path: &Path) -> Option<Vec<Option<Stream>>> {
    use crate::file_start::{mp4_ns, of_mp4, track_start};
    let source = ReadSeekSource::new(File::open(path).ok()?).ok()?;
    let file = isobmff::open(&source).ok()?;
    let sounds = file
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| track.kind == isobmff::TrackKind::Audio);
    let video = file
        .track_of_kind(isobmff::TrackKind::Video)
        .or_else(|| sounds.clone().next().map(|(number, _)| number))?;
    let start = of_mp4(&file, video)?;
    let streams = sounds.map(|(number, track)| {
        // (DTS there is often described as AAC: its first bytes tell.)
        let first = file.read_sample(&source, number, 0).ok()?;
        if !crate::undecoded::is_dts(&first) {
            return None;
        }
        let shown = track_start(track)?.checked_sub(track.edit_offset)?;
        let heard = track
            .samples
            .iter()
            .position(|sample| sample.pts.saturating_add(i64::from(sample.duration)) > shown)?;
        let time = |pts: i64| {
            let ns = mp4_ns(pts.checked_add(track.edit_offset)?, track.timescale)?;
            Some(in_90k(ns.checked_sub(start)?))
        };
        let samples = track.samples.iter();
        Some(Stream {
            count: track.samples.len(),
            times: samples.clone().map(|sample| time(sample.pts)).collect(),
            starts: 0,
            heard,
            pieces: Pieces::Samples {
                file: File::open(path).ok()?,
                places: samples.map(|sample| (sample.offset, sample.size)).collect(),
                prefix: Vec::new(),
            },
        })
    });
    Some(streams.collect())
}

/// [`in_mp4`] of a Matroska file.
fn in_matroska(path: &Path) -> Option<Vec<Option<Stream>>> {
    use crate::file_start::{matroska_ns, of_matroska};
    let options = OpenOptions {
        index: true,
        verify_crc: false,
        index_limit: None,
    };
    let source = ReadSeekSource::new(File::open(path).ok()?).ok()?;
    let file = matroska::open_with(source, &options).ok()?;
    let video = file
        .track_of_kind(matroska::TrackKind::Video)
        .or_else(|| file.track_of_kind(matroska::TrackKind::Audio))?;
    let start = of_matroska(&file, video)?;
    let sounds = file
        .tracks
        .iter()
        .filter(|track| track.kind == matroska::TrackKind::Audio);
    let streams = sounds.map(|track| {
        if !track.codec_id.starts_with("A_DTS") || !track.frames_readable() {
            return None;
        }
        let delay = i64::try_from(track.codec_delay_ns).ok()?;
        // (The frames of one block have its time.)
        let time = |sample: &matroska::Sample| {
            let alone = sample.lace == 0;
            let time = alone.then(|| matroska_ns(sample.pts, track.timebase))??;
            Some(in_90k(time.checked_add(delay)?.checked_sub(start)?))
        };
        let samples = track.samples.iter();
        Some(Stream {
            count: track.samples.len(),
            times: samples.clone().map(time).collect(),
            starts: 0,
            heard: 0,
            pieces: Pieces::Samples {
                file: File::open(path).ok()?,
                places: samples.map(|sample| (sample.offset, sample.size)).collect(),
                prefix: track.stripped_header().unwrap_or_default().to_vec(),
            },
        })
    });
    Some(streams.collect())
}

/// The stream `stream` of the index `file` of the transport or program stream at `path`.
fn in_stream(path: &Path, file: &Arc<mpegts::File>, stream: usize) -> Option<Stream> {
    let units = &file.streams.get(stream)?.units;
    let start = crate::leading::video_start_90k(file)
        .or_else(|| units.iter().find_map(|unit| unit.pts))
        .unwrap_or(0);
    let time = |unit: &mpegts::Unit| unit.pts?.checked_sub(start);
    Some(Stream {
        count: units.len(),
        times: units.iter().map(time).collect(),
        starts: 0,
        heard: 0,
        pieces: Pieces::Units {
            source: Box::new(ReadSeekSource::new(File::open(path).ok()?).ok()?),
            file: Arc::clone(file),
            stream,
        },
    })
}

/// Whether the DTS file at `path` is core frames of one form one after another and nothing else, as a disc's
/// multiplexer takes it. One of DTS-HD, or cut short, is not. The answer is remembered.
#[must_use]
pub fn is_plain_dts(path: &Path) -> bool {
    const FACT: &str = "plain dts";
    if let Some(told) = crate::media_cache::fact(FACT, path) {
        return told == "1";
    }
    let look = || -> io::Result<bool> {
        let mut reader = BufReader::with_capacity(CHUNK, File::open(path)?);
        let mut first = None;
        let mut head = Vec::new();
        loop {
            head.clear();
            if reader.by_ref().take(16).read_to_end(&mut head)? == 0 {
                return Ok(first.is_some());
            }
            let Some((form, len)) = dts::frame_form(&head) else {
                return Ok(false);
            };
            let rest = len.saturating_sub(head.len()) as u64;
            if *first.get_or_insert(form) != form
                || io::copy(&mut reader.by_ref().take(rest), &mut io::sink())? != rest
            {
                return Ok(false);
            }
        }
    };
    let Ok(plain) = look() else {
        return false;
    };
    crate::media_cache::remember(FACT, path, if plain { "1" } else { "0" });
    plain
}

/// How long the sound of the file at `path` is (seconds), when it is DTS and nothing else. M6.1073: of one with more than
/// core frames (DTS-HD, whose frames have no one size, or a WAV) they are counted, all of it read for it once.
#[must_use]
pub fn dts_seconds(path: &Path) -> Option<f64> {
    const FACT: &str = "dts seconds";
    /// More than two frames.
    const TWO: u64 = 1 << 15;
    let container = Container::of(path)
        .filter(|container| matches!(container, Container::Raw | Container::Wave))?;
    if let Some(told) = crate::media_cache::fact(FACT, path) {
        let told = told.parse::<f64>().ok();
        return told.filter(|seconds| seconds.is_finite() && *seconds > 0.0);
    }
    let mut head = Vec::new();
    let file = File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let _ = file.take(TWO).read_to_end(&mut head).ok()?;
    let follows = |(_, size): (DtsForm, usize)| dts::frame_form(head.get(size..)?);
    if dts::frame_form(&head).and_then(follows).is_some() {
        return dts::seconds_of(&head, length);
    }
    let sound = dts_sound(path, 0)?;
    let mut stream = streams(path, container)?.pop()??;
    let mut cores = Cores::default();
    let mut frames = 0_i64;
    let count = stream.count;
    stream
        .read(0..count, |_, bytes| {
            let found = cores.take(bytes, None).len();
            frames = frames.saturating_add(i64::try_from(found).unwrap_or(0));
            Ok(true)
        })
        .ok()?;
    let length = frame_length(sound.form).ticks(frames);
    let seconds = stream.starts.saturating_add(length) as f64 / SECOND as f64;
    crate::media_cache::remember(FACT, path, &seconds.to_string());
    (frames > 0).then_some(seconds)
}

/// When sound that its file has at a time (90 kHz from the file's start) is heard; `None`: not at all.
pub type SoundMoved<'a> = &'a dyn Fn(i64) -> Option<i64>;

/// A part of a file's DTS sound, and where it goes (90 kHz).
#[derive(Clone, Copy)]
pub struct DtsClip<'a> {
    /// The file.
    pub path: &'a Path,
    /// The number of its sound stream.
    pub stream: usize,
    /// Where the part starts in what is written.
    pub at: i64,
    /// Where it starts in the file.
    pub from: i64,
    /// Where it ends there; `None`: with the sound.
    pub to: Option<i64>,
    /// M6.1070: when its sound is heard that is moved with the pictures beside it; `from` and `to` are of the moved sound.
    pub moved: Option<SoundMoved<'a>>,
}

/// A core frame taken out: where it goes, and where it is in the file the frames were taken out into.
struct Taken {
    at: i64,
    place: u64,
    bytes: usize,
}

/// How long the frames of `form` are.
fn frame_length(form: DtsForm) -> FrameLength {
    FrameLength {
        samples: i64::from(form.frame_samples),
        rate: i64::from(form.sample_rate),
    }
}

/// The frames of `clip` that are heard, written to `out` (which has `written` bytes) one after another.
fn take_out(
    clip: &DtsClip<'_>,
    form: DtsForm,
    out: &mut impl Write,
    written: &mut u64,
) -> Result<Vec<Taken>, TranscodeError> {
    let fail =
        |message: &str| TranscodeError::Decode(format!("{}: {message}", clip.path.display()));
    let mut stream =
        opened(clip.path, clip.stream).ok_or_else(|| fail("its DTS sound cannot be read"))?;
    // Pieces far from the part are not read.
    let near = clip.from.saturating_sub(2 * SECOND)
        ..clip.to.map_or(i64::MAX, |to| to.saturating_add(2 * SECOND));
    let times = std::mem::take(&mut stream.times);
    let placed = |time: i64| clip.moved.map_or(Some(time), |moved| moved(time));
    let mut last = None;
    let is_near: Vec<bool> = times
        .iter()
        .map(|time| {
            last = time.and_then(placed).or(last);
            last.is_none_or(|time| near.contains(&time))
        })
        .collect();
    let wanted = |piece: &usize| is_near.get(*piece).copied().unwrap_or(true);
    let mut cores = Cores::default();
    let mut heard: Vec<Option<i64>> = Vec::new();
    let mut places: Vec<(u64, usize)> = Vec::new();
    let mut other_form = false;
    let pieces = (stream.heard..stream.count).filter(wanted);
    stream
        .read(pieces, |piece, bytes| {
            let time = times.get(piece).copied().flatten();
            for (time, frame) in cores.take(bytes, time) {
                if dts::frame_form(&frame).is_none_or(|(own, _)| own != form) {
                    other_form = true;
                    return Ok(false);
                }
                out.write_all(&frame)?;
                heard.push(time);
                places.push((*written, frame.len()));
                *written = written.saturating_add(frame.len() as u64);
            }
            Ok(true)
        })
        .map_err(|error| crate::io_error(clip.path, error))?;
    if other_form {
        return Err(fail(
            "its DTS sound changes its channels or its sampling frequency on the way, which a disc cannot carry",
        ));
    }
    // (A DTS file says no times: its frames follow each other from its start on.)
    if let Some(first) = heard.first_mut() {
        let _ = first.get_or_insert(stream.starts);
    }
    let length = frame_length(form);
    let runs = runs(&heard, length);
    let mut taken = Vec::with_capacity(places.len());
    for (number, (place, bytes)) in (0_u64..).zip(places) {
        let run = runs.partition_point(|run| run.frame <= number);
        let Some(run) = run.checked_sub(1).and_then(|run| runs.get(run)) else {
            continue;
        };
        let since = i64::try_from(number.saturating_sub(run.frame)).unwrap_or(i64::MAX);
        let Some(time) = placed(run.at.saturating_add(length.ticks(since))) else {
            continue;
        };
        // A frame is in the part that has its middle.
        let middle = time.saturating_add(length.ticks(1) / 2);
        let at = clip.at.saturating_add(time.saturating_sub(clip.from));
        if at >= 0 && middle >= clip.from && clip.to.is_none_or(|to| middle < to) {
            taken.push(Taken { at, place, bytes });
        }
    }
    Ok(taken)
}

/// Writes the parts `clips` (in the order they go) of DTS sound into the file `out`, as core frames one after another
/// with no gap: silent frames where there is no sound, and a frame left out where the one before it still plays, so that
/// each is heard within half a frame (5.3 ms) of its time, and the first ones exactly at it. The answer is how long after
/// 0 the first frame starts (90 kHz; less than a frame).
///
/// # Errors
///
/// [`TranscodeError::Unsupported`] when a part is not DTS a disc carries, or they are of more than one form; another when
/// a file cannot be read or written.
pub fn write_dts(clips: &[DtsClip<'_>], out: &Path) -> Result<i64, TranscodeError> {
    let refuse = |path: &Path, message: &str| {
        TranscodeError::Unsupported(format!("{}: {message}", path.display()))
    };
    let mut form = None;
    for clip in clips {
        let sound = dts_sound(clip.path, clip.stream)
            .ok_or_else(|| refuse(clip.path, "it has no DTS sound that can be taken out"))?;
        if let Some(problem) = sound.problem() {
            return Err(refuse(clip.path, &problem));
        }
        if *form.get_or_insert(sound.form) != sound.form {
            let message = "its DTS sound has another form than the one before it";
            return Err(refuse(clip.path, message));
        }
    }
    let form = form.ok_or_else(|| refuse(out, "no DTS sound to write"))?;
    // The frames are taken out first, and put where they go from there.
    let aside = Aside::new(out);
    let failed = |error: io::Error| crate::io_error(&aside.0, error);
    let mut writer = BufWriter::with_capacity(CHUNK, File::create(&aside.0).map_err(failed)?);
    let mut written = 0u64;
    let mut taken: Vec<Taken> = Vec::new();
    for (number, clip) in clips.iter().enumerate() {
        let next = clips.get(number.saturating_add(1)).map(|clip| clip.at);
        let frames = take_out(clip, form, &mut writer, &mut written)?.into_iter();
        // Each ends where the next one starts.
        let half = frame_length(form).ticks(1) / 2;
        let is_before =
            |frame: &Taken| next.is_none_or(|next| frame.at.saturating_add(half) < next);
        taken.extend(frames.filter(is_before));
    }
    writer.flush().map_err(failed)?;
    drop(writer);

    let frames = File::open(&aside.0).map_err(failed)?;
    let failed = |error: io::Error| crate::io_error(out, error);
    let mut writer = BufWriter::with_capacity(CHUNK, File::create(out).map_err(failed)?);
    let silent = || {
        let clip = clips.first()?;
        let first = opened(clip.path, clip.stream)?.first_frame()?;
        dts::silent_frame(&first)
    };
    let delay = laid(&taken, frame_length(form), frames, &mut writer, silent).map_err(failed)?;
    writer.flush().map_err(failed)?;
    Ok(delay)
}

/// The file the frames are taken out into, which goes when it is done with.
struct Aside(PathBuf);

impl Aside {
    fn new(out: &Path) -> Self {
        let mut name = out.file_name().unwrap_or_default().to_os_string();
        name.push(".frames.part");
        Self(out.with_file_name(name))
    }
}

impl Drop for Aside {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Writes the frames `taken`, which are in `file` and of `length`, to `out`, each at its time, with the frame `silent`
/// makes where there is none. Gives the time of the first.
fn laid(
    taken: &[Taken],
    length: FrameLength,
    file: File,
    out: &mut impl Write,
    silent: impl FnOnce() -> Option<Vec<u8>>,
) -> io::Result<i64> {
    let frame = length.ticks(1).max(1);
    let mut silence = Silence {
        make: Some(silent),
        frame: Vec::new(),
    };
    let Some(first) = taken.first() else {
        // Nothing is heard there: the track is there all the same.
        silence.write(1, out)?;
        return Ok(0);
    };
    let mut count = first.at.max(0) / frame;
    let start = first.at.max(0).saturating_sub(length.ticks(count));
    silence.write(count, out)?;
    let mut reader = BufReader::with_capacity(CHUNK, file);
    let mut at = 0u64;
    let mut bytes = Vec::new();
    for taken in taken {
        let expected = start.saturating_add(length.ticks(count));
        let gap = taken.at.saturating_sub(expected);
        let missing = gap.saturating_add((frame - 1) / 2).div_euclid(frame);
        if missing < 0 {
            continue;
        }
        silence.write(missing, out)?;
        if taken.place != at {
            let _ = reader.seek(SeekFrom::Start(taken.place))?;
        }
        bytes.resize(taken.bytes, 0);
        reader.read_exact(&mut bytes)?;
        at = taken.place.saturating_add(taken.bytes as u64);
        out.write_all(&bytes)?;
        count = count.saturating_add(missing).saturating_add(1);
    }
    Ok(start)
}

/// A frame of silence, made when there is need of one.
struct Silence<M> {
    make: Option<M>,
    frame: Vec<u8>,
}

impl<M: FnOnce() -> Option<Vec<u8>>> Silence<M> {
    fn write(&mut self, count: i64, out: &mut impl Write) -> io::Result<()> {
        if count <= 0 {
            return Ok(());
        }
        let refuse = |message: &str| io::Error::new(io::ErrorKind::Unsupported, message.to_owned());
        if count > MOST_SILENT {
            return Err(refuse("DTS sound that starts more than a day in"));
        }
        if let Some(make) = self.make.take() {
            self.frame = make().unwrap_or_default();
        }
        if self.frame.is_empty() {
            return Err(refuse(
                "silence cannot be written in the form of this DTS sound (its channels are not laid out as usual)",
            ));
        }
        (0..count).try_for_each(|_| out.write_all(&self.frame))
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
    use disccraft_test_support::TempDir;
    use std::process::Command;

    /// A frame of 48 kHz in 90 kHz ticks.
    const FRAME: i64 = 960;

    /// Runs ffmpeg in `dir`.
    fn ffmpeg(dir: &TempDir, args: &[&str]) {
        let tool = disccraft_test_support::ffmpeg().unwrap();
        let done = Command::new(tool)
            .args(["-v", "error", "-nostdin", "-y"])
            .args(args)
            .current_dir(dir.join("."))
            .status()
            .unwrap();
        assert!(done.success(), "{args:?}");
    }

    /// Four seconds of noise as a DTS file (`s.dts`; no two frames are alike) and of a video (`v.mkv`); the frames.
    fn material(name: &str) -> Option<(TempDir, Vec<Vec<u8>>)> {
        if disccraft_test_support::ffmpeg().is_none() {
            eprintln!("skipped: no ffmpeg");
            return None;
        }
        let dir = TempDir::new(name).unwrap();
        let noise = "anoisesrc=r=48000:d=4:a=0.3:seed=5";
        let rate = ["-ac", "2", "-c:a", "dca", "-strict", "-2", "-b:a", "768k"];
        ffmpeg(
            &dir,
            &[&["-f", "lavfi", "-i", noise][..], &rate, &["s.dts"]].concat(),
        );
        let video = "testsrc2=s=320x240:r=25:d=4";
        let coding = ["-c:v", "mpeg2video", "-g", "12", "v.mkv"];
        ffmpeg(&dir, &[&["-f", "lavfi", "-i", video][..], &coding].concat());
        let frames = frames(&fs::read(dir.join("s.dts")).unwrap());
        assert_eq!(frames.len(), 375);
        Some((dir, frames))
    }

    /// The core frames of `stream`, which is nothing but them.
    fn frames(stream: &[u8]) -> Vec<Vec<u8>> {
        let mut frames = Vec::new();
        let mut rest = stream;
        while !rest.is_empty() {
            let (_, length) = dts::frame_form(rest).expect("a core frame");
            let (frame, behind) = rest.split_at(length);
            frames.push(frame.to_vec());
            rest = behind;
        }
        frames
    }

    /// Writes `clips` and checks every frame: `heard` tells what time of the sound should be heard at a time (90 kHz),
    /// and the frame written there must be it within half a frame (and the millisecond a Matroska file counts in). The
    /// answer is the delay and how many frames were written.
    fn checked(
        dir: &TempDir,
        name: &str,
        clips: &[DtsClip<'_>],
        sound: &[Vec<u8>],
        heard: impl Fn(i64) -> Option<i64>,
    ) -> (i64, usize) {
        let out = dir.join("out.dts");
        let delay = write_dts(clips, &out).unwrap();
        assert!((0..FRAME).contains(&delay), "{name}: {delay}");
        let written = frames(&fs::read(&out).unwrap());
        let silent = dts::silent_frame(&sound[0]).unwrap();
        for (number, frame) in (0..).zip(&written) {
            let time = delay + number * FRAME;
            // What should be heard where this frame starts (or in its middle, at the start of a part).
            let middle = || Some(heard(time + FRAME / 2)? - FRAME / 2);
            let is_expected = match (0..).zip(sound).find(|(_, own)| *own == frame) {
                Some((own, _)) => heard(time)
                    .or_else(middle)
                    .is_some_and(|at| (at - own * FRAME).abs() <= FRAME / 2 + 90),
                None => *frame == silent && heard(time + FRAME / 2).is_none(),
            };
            let found = (0..).zip(sound).find(|(_, own)| *own == frame);
            let found = found.map(|(own, _): (i64, _)| own);
            assert!(
                is_expected,
                "{name}: frame {number} at {time} is {found:?} (silent: {}), expected {:?}",
                *frame == silent,
                heard(time).map(|at| at / FRAME)
            );
        }
        assert!(!dir.join("out.dts.frames.part").exists(), "{name}");
        (delay, written.len())
    }

    /// M6.1040: the DTS of a file comes out of every container as the frames that went in, each when it is heard: whole,
    /// and a part of it put somewhere else.
    #[test]
    fn frames_come_out_of_every_container() {
        let Some((dir, sound)) = material("dts-containers") else {
            return;
        };
        for name in ["a.mkv", "a.mp4", "a.mov", "a.vob", "a.ts", "a.m2ts"] {
            let sources = ["-i", "v.mkv", "-i", "s.dts", "-c", "copy", "-strict", "-2"];
            ffmpeg(&dir, &[&sources[..], &[name]].concat());
            let path = dir.join(name);
            let found = dts_sound(&path, 0).unwrap_or_else(|| panic!("{name}"));
            assert_eq!(found.form.channels, 2, "{name}");
            assert_eq!(found.frame_bytes, sound[0].len(), "{name}");
            assert_eq!(found.problem(), None, "{name}");
            assert_eq!(dts_sound(&path, 1), None, "{name}");
            assert_eq!(crate::audio_stream_count(&path), 1, "{name}");
            assert_eq!(crate::unlisted_sound(&path), None, "{name}");

            let whole = DtsClip {
                path: &path,
                stream: 0,
                at: 0,
                from: 0,
                to: None,
                moved: None,
            };
            let (delay, count) = checked(&dir, name, &[whole], &sound, Some);
            assert_eq!((delay, count), (0, sound.len()), "{name}");
            // From second 1 to 2.5, half a second in: 47 silent frames, then 141 of its own.
            let part = DtsClip {
                at: SECOND / 2,
                from: SECOND,
                to: Some(SECOND * 5 / 2),
                ..whole
            };
            let own = |time: i64| (time >= SECOND / 2).then_some(time + SECOND / 2);
            let (_, count) = checked(&dir, name, &[part], &sound, own);
            assert!((187..=189).contains(&count), "{name}: {count}");
            // Two parts with silence between them.
            let first = DtsClip {
                to: Some(SECOND),
                ..whole
            };
            let second = DtsClip {
                at: SECOND * 2,
                from: SECOND * 3,
                ..whole
            };
            let own = |time: i64| match time {
                time if time < SECOND => Some(time),
                time if time >= SECOND * 2 => Some(time + SECOND),
                _ => None,
            };
            let (_, count) = checked(&dir, name, &[first, second], &sound, own);
            assert!((280..=282).contains(&count), "{name}: {count}");
        }
    }

    /// M6.1040: sound that starts after the picture keeps its place. Sound that starts before it is heard from its start in
    /// an MKV and an MP4, which start with the first of both, and from the picture in a transport or a program stream, as
    /// decoded sound is.
    #[test]
    fn frames_keep_step_with_the_picture() {
        let Some((dir, sound)) = material("dts-step") else {
            return;
        };
        for name in ["a.mkv", "a.mp4", "a.vob", "a.ts"] {
            for (late, early) in [("0.35", "0"), ("0", "0.4")] {
                let arguments = [
                    ["-itsoffset", early, "-i", "v.mkv"],
                    ["-itsoffset", late, "-i", "s.dts"],
                ];
                let coding = ["-map", "0:v", "-map", "1:a", "-c", "copy"];
                let out = ["-strict", "-2", name];
                ffmpeg(&dir, &[&arguments.concat()[..], &coding, &out].concat());
                let path = dir.join(name);
                let whole = DtsClip {
                    path: &path,
                    stream: 0,
                    at: 0,
                    from: 0,
                    to: None,
                    moved: None,
                };
                let shift = match (early, name) {
                    ("0", _) => -31_500,
                    (_, "a.mkv" | "a.mp4") => 0,
                    _ => 36_000,
                };
                let own = |time: i64| Some(time + shift).filter(|at| *at >= 0);
                let (_, count) = checked(&dir, name, &[whole], &sound, own);
                // (The silence before sound that starts late is no sign that it decodes.)
                let undecoded = crate::undecoded_sound(&path, 0);
                assert_eq!(undecoded.as_deref(), Some("DTS"), "{name} {late}");
                let expected = sound.len() as i64 - shift / FRAME;
                assert!(
                    (count as i64 - expected).abs() <= 1,
                    "{name} {late}: {count}"
                );
            }
        }
    }

    /// M6.1040: a DTS file is read however it starts and ends, and only one of nothing but core frames goes on a disc
    /// without being written again.
    #[test]
    fn files_of_more_than_core_frames_are_not_plain() {
        let Some((dir, sound)) = material("dts-plain") else {
            return;
        };
        let file = dir.join("s.dts");
        assert!(is_plain_dts(&file));
        assert_eq!(dts_sound(&file, 0).map(DtsSound::bit_rate), Some(768_000));
        let stream = sound.concat();
        // Cut short in the last frame, and with an extension substream (a header of 8 bytes, 64 in all) behind each.
        let cut = stream[..stream.len() - 100].to_vec();
        let mut extension = vec![0x64, 0x58, 0x20, 0x25];
        // (Behind 11 bits the header's size less 1 in 8 and the substream's in 16.)
        let sizes: u64 = 7 << 29 | 63 << 13;
        extension.extend_from_slice(&sizes.to_be_bytes()[2..]);
        extension.resize(64, 0x11);
        let joined = sound
            .iter()
            .flat_map(|frame| [&frame[..], &extension].concat());
        for (name, bytes, whole) in [
            ("cut.dts", cut, sound.len() - 1),
            ("hd.dts", joined.collect(), sound.len()),
        ] {
            let path = dir.join(name);
            fs::write(&path, bytes).unwrap();
            assert!(!is_plain_dts(&path), "{name}");
            let clip = DtsClip {
                path: &path,
                stream: 0,
                at: 0,
                from: 0,
                to: None,
                moved: None,
            };
            let out = dir.join("out.dts");
            assert_eq!(write_dts(&[clip], &out).unwrap(), 0, "{name}");
            let written = frames(&fs::read(&out).unwrap());
            assert!(written == sound[..whole], "{name}: {}", written.len());
        }
    }

    /// M6.1040: the DTS streams of a transport stream are listed behind the streams the media reader lists, so that those
    /// keep their numbers; each has its language.
    #[test]
    fn dts_of_a_transport_stream_is_listed_last() {
        let Some((dir, sound)) = material("dts-listed") else {
            return;
        };
        let sources = ["-i", "v.mkv", "-i", "s.dts"];
        let maps = ["-map", "0:v", "-map", "1:a", "-map", "1:a"];
        let coding = ["-c:v", "copy", "-c:a:0", "copy", "-c:a:1", "ac3"];
        let languages = [
            ["-metadata:s:a:0", "language=jpn"],
            ["-metadata:s:a:1", "language=fra"],
        ];
        let arguments = [&sources[..], &maps, &coding, &languages.concat(), &["a.ts"]];
        ffmpeg(&dir, &arguments.concat());
        let path = dir.join("a.ts");
        assert_eq!(crate::audio_stream_count(&path), 2);
        assert_eq!(dts_sound(&path, 0), None);
        let found = dts_sound(&path, 1).unwrap();
        assert_eq!(found.frame_bytes, sound[0].len());
        assert_eq!(crate::undecoded_sound(&path, 0), None);
        assert_eq!(crate::undecoded_sound(&path, 1).as_deref(), Some("DTS"));
        assert_eq!(crate::unlisted_sound(&path), None);
        let languages = crate::audio_stream_languages(&path);
        assert_eq!(languages, [Some("fra".to_owned()), Some("jpn".to_owned())]);
        // The one the reader decodes is read as before; the other one says what it is.
        let source = crate::source::Source::open(&path).unwrap();
        assert!(source.media().audio_stream(0, 0, 480, 48_000).is_ok());
        let refused = source.media().audio_stream(1, 0, 480, 48_000).unwrap_err();
        assert!(refused.to_string().contains("DTS"), "{refused}");
    }

    /// What is remembered of a sound is read back, and nonsense is nothing.
    #[test]
    fn a_sound_is_remembered() {
        let sound = DtsSound {
            form: DtsForm {
                sample_rate: 48_000,
                frame_samples: 512,
                channels: 6,
                arrangement: 9,
                lfe: true,
            },
            frame_bytes: 2012,
        };
        assert_eq!(DtsSound::heard(&sound.told()), Some(sound));
        assert_eq!(sound.bit_rate(), 1_509_000);
        for told in ["", "1", "48000,512,300,9,1,2012", "a,b,c,d,e,f"] {
            assert_eq!(DtsSound::heard(told), None, "{told}");
        }
    }
}
