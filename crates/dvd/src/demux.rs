//! MPEG-2 video and AC-3 in program and transport streams (`.vob`, `.mpg`, `.ts`) that can go on a DVD as they are.
//!
//! A raw elementary stream (`.m2v`, `.ac3`) of DVD video or audio is passed through; the same streams in a container
//! were transcoded, so a DVD's own VOB lost quality and took the time of a full encode. [`probe`] reads a container's
//! index (no decoding) and tells what of it can be passed through; [`demux_to_cache`] writes those streams to the
//! build cache as elementary streams, which then take the elementary-stream path.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use craft_media::ReadSeekSource;
use craft_media::mpegts::{self, Codec, File, Kind};
use disccraft_project::{DiscKind, VideoStandard};
use disccraft_psmux::es::parse_ac3;
use disccraft_transcode::{Answers, NearUnits, video_start_90k};

use crate::DvdError;
use crate::closed_up::ClosedUp;
use crate::prepare::{
    audio_cache_key, first_sequence_header_matches, first_sequence_header_size, part_number,
};

/// The fastest AC-3 a DVD carries, kbit/s.
const DVD_MAX_AC3_KBPS: u32 = 448;
/// The fastest AC-3 a Blu-ray carries, kbit/s.
const BD_MAX_AC3_KBPS: u32 = 640;
/// 90 kHz ticks of an AC-3 frame (1536 samples at 48 kHz).
const AC3_FRAME_90K: i64 = 2_880;
/// The latest an AC-3 stream may start after the first picture and still be passed through, kept that far behind
/// (90 kHz: one second). Later than that, it is transcoded.
const MAX_AUDIO_DELAY_90K: i64 = 90_000;

/// What of a program or transport stream can go on a DVD as it is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Probe {
    /// Its MPEG-2 video fits the disc's standard and starts as a title does, or is made to ([`crate::open_start`]).
    pub(crate) video: Option<VideoPlan>,
    /// Its first audio stream is AC-3 a DVD can carry.
    pub(crate) ac3: Option<Ac3Plan>,
    /// The same, moved with the pictures of `video` where they close up (M6.1055).
    pub(crate) moved_ac3: Option<Ac3Plan>,
}

/// AC-3 of a program or transport stream that goes on a DVD as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ac3Plan {
    /// The bytes kept: the frames from the video's first picture on.
    pub(crate) bytes: u64,
    /// How long after the first picture the first of them starts (27 MHz; at most [`MAX_AUDIO_DELAY_90K`]).
    pub(crate) delay: i64,
    /// Its bit rate, bits a second.
    pub(crate) rate: u32,
}

/// MPEG-2 video of a program or transport stream that goes on a DVD as it is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct VideoPlan {
    /// Its picture size.
    pub(crate) size: Option<(u16, u16)>,
    /// Its bytes.
    pub(crate) bytes: u64,
    /// Its GOPs: when the first picture of each is shown, seconds from the video's first, and whether it is closed.
    pub(crate) gops: Vec<(f64, bool)>,
    /// How many frames the pictures before each GOP are shown for.
    pub(crate) starts: Vec<i64>,
    /// How many frames its pictures are shown for.
    pub(crate) frames: i64,
    /// Some pictures are shown for more than a frame: film with soft pulldown.
    pub(crate) pulldown: bool,
    /// Its pictures in decoding order: the bytes, the fields it is shown for, and whether a GOP starts with it.
    pub(crate) pictures: Arc<Vec<(u64, i64, bool)>>,
    /// M6.1055: how they are moved as they are shown one after the other on the disc, when that is not at the file's times.
    pub(crate) closed_up: Option<Arc<ClosedUp>>,
}

/// What of `path` can go on a disc of `kind` and `standard` as it is (the video: on a DVD); `None` for a file that
/// is not a program or transport stream (or cannot be read as one). Read once per file and modification time.
pub(crate) fn probe(path: &Path, standard: VideoStandard, kind: DiscKind) -> Option<Arc<Probe>> {
    type Memo = Mutex<HashMap<(PathBuf, u64, u64, bool, bool), Option<Arc<Probe>>>>;
    static MEMO: OnceLock<Memo> = OnceLock::new();

    if !is_container(path) {
        return None;
    }
    // A transport stream whose programme lists neither MPEG video nor a stream that may be AC-3 (a Blu-ray's clip of
    // H.264 and LPCM, M6.429) has nothing that goes on a disc as it is: it is answered from its tables, not read
    // through to make its index.
    if disccraft_transcode::ts_stream_types(path).is_some_and(|types| {
        !types
            .iter()
            .any(|kind| matches!(kind, 0x01 | 0x02 | 0x06 | 0x81))
    }) {
        return None;
    }
    let metadata = fs::metadata(path).ok()?;
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos() as u64);
    let key = (
        path.to_path_buf(),
        metadata.len(),
        modified,
        standard == VideoStandard::Ntsc,
        kind == DiscKind::BluRay,
    );
    let memo = MEMO.get_or_init(Mutex::default);
    if let Some(known) = memo.lock().ok()?.get(&key) {
        return known.clone();
    }
    let probed = probe_file(path, standard, max_ac3_kbps(kind)).map(Arc::new);
    memo.lock().ok()?.insert(key, probed.clone());
    probed
}

/// The most kbit/s of AC-3 on a disc of `kind`.
const fn max_ac3_kbps(kind: DiscKind) -> u32 {
    match kind {
        DiscKind::BluRay => BD_MAX_AC3_KBPS,
        _ => DVD_MAX_AC3_KBPS,
    }
}

/// M6.1072: the AC-3 beside the Dolby TrueHD of the transport stream `path`, or (M6.1073) that of the WAV file `path`, taken
/// out of it, when that is its first sound and a disc of `kind` carries it as it is.
fn ac3_inside(path: &Path, kind: DiscKind) -> Option<disccraft_transcode::Ac3Inside> {
    disccraft_transcode::ac3_inside(path, 0).filter(|sound| {
        sound.sample_rate == 48_000
            && sound.bit_rate <= max_ac3_kbps(kind).saturating_mul(1000)
            && sound.delay <= MAX_AUDIO_DELAY_90K
    })
}

/// [`ac3_inside`] as [`Probe::ac3`] has another stream's.
pub(crate) fn inside_plan(path: &Path, kind: DiscKind) -> Option<Ac3Plan> {
    ac3_inside(path, kind).map(|sound| Ac3Plan {
        bytes: sound.bytes,
        delay: sound.delay.saturating_mul(300),
        rate: sound.bit_rate,
    })
}

/// That AC-3 in a file of `cache_dir` (once: a finished one is reused); `None` when there is none.
///
/// # Errors
///
/// I/O errors.
pub(crate) fn inside_to_cache(
    path: &Path,
    cache_dir: &Path,
    kind: DiscKind,
) -> Result<Option<PathBuf>, DvdError> {
    let Some(sound) = ac3_inside(path, kind) else {
        return Ok(None);
    };
    fs::create_dir_all(cache_dir).map_err(|err| crate::io_error(cache_dir, err))?;
    let key = audio_cache_key(path)?;
    let out = crate::cache::file(cache_dir, &format!("{key}.inside.ac3"));
    if !out.is_file() {
        let part = format!("{key}.inside.{}.part", part_number());
        let part = crate::cache::file(cache_dir, &part);
        let _ = fs::copy(&sound.path, &part).map_err(|err| crate::io_error(&part, err))?;
        fs::rename(&part, &out).map_err(|err| crate::io_error(&part, err))?;
    }
    Ok(Some(out))
}

/// Whether the file starts like a program or transport stream.
fn is_container(path: &Path) -> bool {
    static KNOWN: Answers<(), bool> = Answers::new();
    let look = || {
        let mut head = vec![0u8; 64 * 1024];
        let read = std::io::Read::read(&mut fs::File::open(path).ok()?, &mut head).ok()?;
        head.truncate(read);
        Some(mpegts::sniff(&head).is_some())
    };
    KNOWN.of(path, (), look).unwrap_or(false)
}

/// The file to read units from and its index, which is made once for a file and shared (`ts_index`: the index
/// takes a reading of the whole file).
fn open(path: &Path) -> Option<(ReadSeekSource<fs::File>, Arc<File>)> {
    disccraft_transcode::ts_index::open(path)
}

fn probe_file(path: &Path, standard: VideoStandard, max_ac3_kbps: u32) -> Option<Probe> {
    let (source, file) = open(path)?;
    let video = file.find(Kind::Video, |codec| *codec == Codec::Mpeg2Video);
    let video = video
        .filter(|index| {
            let fits = |head: &[u8]| first_sequence_header_matches(head, standard);
            joints_fit(path, &source, &file, *index, &fits)
        })
        .and_then(|index| {
            let joints = disccraft_transcode::ts_index::joints(path);
            video_plan(&source, &file, index, &joints, standard)
        });
    let ac3 = |closed_up| ac3_plan(&source, &file, closed_up, max_ac3_kbps);
    let closed_up = video.as_ref().and_then(|plan| plan.closed_up.as_deref());
    Some(Probe {
        ac3: ac3(None),
        moved_ac3: closed_up.and_then(|closed_up| ac3(Some(closed_up))),
        video,
    })
}

/// Whether the recordings put together in the video stream `index` of `path` (M6.776,
/// [`disccraft_transcode::ts_index::joints`]) are one stream on the disc: their pictures are of one kind, and each one's
/// first picture with its headers `fits`. M6.993: they may be made in different ways (bit rates, numbers of references,
/// profiles), as the clips of a title are. (Whether each starts as a stream does, or can be made to, is for
/// [`crate::open_start::recordings`] and [`crate::h264_open::opened`] to say.)
fn joints_fit(
    path: &Path,
    source: &ReadSeekSource<fs::File>,
    file: &File,
    index: usize,
    fits: &dyn Fn(&[u8]) -> bool,
) -> bool {
    let joints = disccraft_transcode::ts_index::joints(path);
    if joints.is_empty() {
        return true;
    }
    let Some(stream) = file.streams.get(index) else {
        return false;
    };
    let unit = |number: usize| file.read_unit(source, index, number).ok();
    // (M6.780: a recording may start in the middle of a GOP.)
    let head = |from: usize| {
        let first = match stream.codec {
            Codec::Mpeg2Video => stream
                .units
                .iter()
                .skip(from)
                .position(|unit| unit.picture.is_some_and(|picture| picture.gop))?
                .checked_add(from),
            _ => first_sequence_unit(source, file, index, from),
        };
        first.and_then(unit)
    };
    let Some(first) = head(0) else {
        return false;
    };
    joints.iter().all(|&joint| {
        head(joint)
            .filter(|head| fits(head))
            .is_some_and(|head| match stream.codec {
                Codec::Mpeg2Video => {
                    let kind = disccraft_transcode::Mpeg2Kind::first_in;
                    kind(&head).is_some_and(|of| kind(&first) == Some(of))
                }
                Codec::H264 => {
                    let sps = disccraft_transcode::h264_sps::first_in_annex_b;
                    sps(&head)
                        .is_some_and(|of| sps(&first).is_some_and(|first| first.goes_on_with(&of)))
                }
                _ => false,
            })
    })
}

/// The video's size and GOPs, when it can be passed through: a sequence header for this standard and a closed GOP at
/// the first unit of each recording in it (another one at each of the units `joints`), or a start that can be made anew
/// so ([`crate::open_start::recordings`]), and frame pictures only.
fn video_plan(
    source: &ReadSeekSource<fs::File>,
    file: &File,
    index: usize,
    joints: &[usize],
    standard: VideoStandard,
) -> Option<VideoPlan> {
    let stream = file.streams.get(index)?;
    let recordings = crate::open_start::recordings(source, file, index, joints)?;
    let start = video_start_90k(file);
    // (Which picture is held does not matter here.)
    let evened = start.and_then(|start| {
        crate::on_time::evened((source, file), index, &recordings, start, &|_| None)
    });
    let recordings = evened.unwrap_or(recordings);
    let head = match recordings.first()?.made.first() {
        Some(made) => made.bytes.clone(),
        None => file.read_unit(source, index, 0).ok()?,
    };
    if !first_sequence_header_matches(&head, standard) {
        return None;
    }
    // Each picture's bytes, time and fields and, at the start of a GOP, whether it is a closed one.
    let mut bytes = 0_u64;
    let mut pictures = Vec::with_capacity(stream.units.len());
    let mut sizes = Vec::with_capacity(stream.units.len());
    let mut shown = Vec::with_capacity(stream.units.len());
    for recording in &recordings {
        for made in &recording.made {
            let own = crate::on_time::shown_of_made(made);
            bytes = bytes.saturating_add(made.most_bytes());
            pictures.push((own.time, own.fields, made.key.then_some(true)));
            sizes.push((made.most_bytes(), own.fields, made.key));
            shown.push(own);
        }
        for number in recording.own.clone() {
            let own = crate::on_time::shown_of_own(stream, number)?;
            let unit = stream.units.get(number)?;
            let is_closed = unit.picture.is_some_and(|picture| picture.closed_gop);
            bytes = bytes.saturating_add(u64::from(unit.size));
            pictures.push((
                own.time,
                own.fields,
                own.starts_a_group.then_some(is_closed),
            ));
            sizes.push((u64::from(unit.size), own.fields, own.starts_a_group));
            shown.push(own);
        }
    }
    let closed_up = start.and_then(|start| ClosedUp::of(&shown, start, standard));
    let mut plan = gops(pictures.into_iter());
    plan.closed_up = closed_up.map(Arc::new);
    plan.bytes = bytes;
    plan.pictures = Arc::new(sizes);
    plan.size = first_sequence_header_size(&head, standard);
    Some(plan)
}

/// M6.1082: whether some of the MPEG-2 pictures of the program or transport stream `path` are shown for longer, or left out,
/// when they go on a disc as they are, so that the others are at their times ([`crate::on_time`]): it is taken out by its
/// index then. The answer is remembered.
pub(crate) fn is_evened(path: &Path) -> bool {
    disccraft_transcode::remembered("shown on time", path, || {
        let (source, file) = open(path)?;
        let evened = || {
            let index = file.find(Kind::Video, |codec| *codec == Codec::Mpeg2Video)?;
            let joints = disccraft_transcode::ts_index::joints(path);
            let recordings = crate::open_start::recordings(&source, &file, index, &joints)?;
            let start = video_start_90k(&file)?;
            let none = |_| None;
            crate::on_time::evened((&source, &file), index, &recordings, start, &none)
        };
        Some(evened().is_some())
    })
}

/// When each GOP's first picture is shown (seconds from the stream's first shown picture) and whether it is closed:
/// the earliest presentation time among its pictures that carry one (a DVD stamps most, not all). `pictures` are in
/// decoding order, each with the fields it is shown for.
fn gops(pictures: impl Iterator<Item = (Option<i64>, i64, Option<bool>)>) -> VideoPlan {
    let mut gops: Vec<(Option<i64>, bool)> = Vec::new();
    let (mut starts, mut shown) = (Vec::new(), 0_i64);
    let mut pulldown = false;
    // (As the stream's own counter counts them, M6.812: half a frame is one.)
    let frames = |fields: i64| fields.saturating_add(1) / 2;
    for (pts, fields, gop) in pictures {
        if gop.is_some() || gops.is_empty() {
            gops.push((pts, gop.unwrap_or(false)));
            starts.push(frames(shown));
        } else if let (Some(last), Some(pts)) = (gops.last_mut(), pts) {
            last.0 = Some(last.0.map_or(pts, |start| start.min(pts)));
        }
        shown = shown.saturating_add(fields);
        pulldown |= fields > 2;
    }
    let start = gops.iter().filter_map(|gop| gop.0).min().unwrap_or(0);
    VideoPlan {
        size: None,
        bytes: 0,
        gops: gops
            .into_iter()
            .filter_map(|(pts, closed)| Some(((pts? - start) as f64 / 90_000.0, closed)))
            .collect(),
        starts,
        frames: frames(shown),
        pulldown,
        pictures: Arc::default(),
        closed_up: None,
    }
}

/// The first sound of the program or transport stream `file` as DiscCraft numbers its sounds: its DTS and its Dolby TrueHD
/// come behind the others. (M6.1072: the Dolby Digital that stands behind Dolby TrueHD was converted.)
fn first_sound(file: &File) -> Option<usize> {
    let is_listed = |codec: &Codec| !matches!(codec, Codec::Dts | Codec::TrueHd);
    file.find(Kind::Audio, is_listed)
}

/// The first audio stream's AC-3 kept for the disc (the frames from the video's start on; `closed_up`: moved with the
/// pictures), when it is AC-3 the disc can carry (48 kHz, at most `max_kbps`).
fn ac3_plan(
    source: &ReadSeekSource<fs::File>,
    file: &File,
    closed_up: Option<&ClosedUp>,
    max_kbps: u32,
) -> Option<Ac3Plan> {
    let index = first_sound(file)?;
    let stream = file.streams.get(index)?;
    if stream.codec != Codec::Ac3 {
        return None;
    }
    let first = file.read_unit(source, index, 0).ok()?;
    let parsed = parse_ac3(&first, 0).ok()?;
    if parsed.sample_rate != 48_000 || parsed.bit_rate_kbps > max_kbps {
        return None;
    }
    let kept = kept_audio_units(source, file, index, closed_up)?;
    let size = |unit: &Option<usize>| match unit {
        Some(unit) => stream
            .units
            .get(*unit)
            .map_or(0, |unit| u64::from(unit.size)),
        None => kept.silence.len() as u64,
    };
    let bytes = kept.units.iter().map(size).sum();
    Some(Ac3Plan {
        bytes,
        delay: kept.delay * 300,
        rate: parsed.bit_rate_kbps.saturating_mul(1000),
    })
}

/// Whether the first sound of the program or transport stream `path` is AC-3, as its index has it.
pub(crate) fn starts_with_ac3(path: &Path) -> bool {
    open(path).is_some_and(|(_, file)| {
        first_sound(&file)
            .and_then(|index| file.streams.get(index))
            .is_some_and(|stream| stream.codec == Codec::Ac3)
    })
}

/// The most AC-3 frames in a row that are played again where sound is missing (a tenth of a second): more are silent.
const MOST_REPEATED: i64 = 3;
/// The most silent frames put into a file's sound (an hour): times that say more are no recording's.
const MOST_SILENT: i64 = 112_500;
/// How many AC-3 frames (a second) have to be late, or early, before one is played again or left out.
const AGREEING: usize = 32;

/// The AC-3 of a file that goes on a disc as it is ([`kept_audio_units`]).
struct KeptAudio {
    /// The audio units kept, one after the other; `None`: a frame of `silence` there (M6.1104).
    units: Vec<Option<usize>>,
    /// A silent frame of the form of the others, when there are any such places.
    silence: Vec<u8>,
    /// How long after the first picture the first of them starts (90 kHz).
    delay: i64,
    /// M6.826: the times waver, and frames were left out and played again for it before ([`in_time`]).
    was_broken: bool,
}

/// The audio units kept so the audio starts with the video, and how long after the video's start it starts (90 kHz,
/// 0 when about with it): from the first unit that starts no earlier than half a frame before that, so audio
/// that starts first loses the frames ahead of the picture, and audio that starts later keeps that delay. With
/// `closed_up`, the units are moved with the pictures beside them (M6.1055). `None`
/// when it starts more than [`MAX_AUDIO_DELAY_90K`] after the video, no unit has a time, more than an hour of sound is
/// missing in it ([`in_time`]), or it changes on the way ([`whole_frames`]).
fn kept_audio_units(
    source: &ReadSeekSource<fs::File>,
    file: &File,
    index: usize,
    closed_up: Option<&ClosedUp>,
) -> Option<KeptAudio> {
    let (units, starts): (Vec<usize>, Vec<i64>) = whole_frames(source, file, index)?
        .into_iter()
        .filter_map(|(unit, time)| match closed_up {
            None => Some((unit, time)),
            Some(closed_up) => Some((unit, closed_up.on_disc(time)?)),
        })
        .unzip();
    let (first, delay) = match video_start_90k(file) {
        None => (0, 0),
        Some(video_start) => {
            let first = starts.partition_point(|&pts| pts < video_start - AC3_FRAME_90K / 2);
            (first, (*starts.get(first)? - video_start).max(0))
        }
    };
    if delay > MAX_AUDIO_DELAY_90K {
        return None;
    }
    let starts = starts.get(first..)?;
    let kept = in_time(starts, AGREEING)?;
    let silence = if kept.contains(&None) {
        silence_like(&file.read_unit(source, index, *units.get(first)?).ok()?)?
    } else {
        Vec::new()
    };
    // (Sound with silence in it was converted before M6.1104.)
    let was_broken =
        in_time(starts, 1).is_some_and(|before| !before.contains(&None) && before != kept);
    let unit = |frame: usize| units.get(frame.saturating_add(first)).copied();
    Some(KeptAudio {
        units: kept.into_iter().map(|frame| unit(frame?)).collect(),
        silence,
        delay,
        was_broken,
    })
}

/// M6.1104: a silent AC-3 frame of the form of `frame` (its channels and its bit rate), as long as it is.
fn silence_like(frame: &[u8]) -> Option<Vec<u8>> {
    let (rate, kbps, acmod, lfe) = disccraft_psmux::es::ac3::first_frame_format(frame)?;
    let silent = disccraft_ac3enc::silent_frame(acmod, lfe, kbps).ok()?;
    (rate == 48_000 && silent.len() == frame.len()).then_some(silent)
}

/// The AC-3 frames of stream `index`, by their numbers, and when each starts (90 kHz). M6.783: without damaged ones: a
/// recording that stops anywhere ends in the middle of a frame, and what it is joined to starts in the middle of one.
/// They are looked for where the times do not go on from one frame to the next, at the end, and where a frame is not as
/// long as the first. `None` when no frame has a time, or the frames are not all made the same way.
fn whole_frames(
    source: &ReadSeekSource<fs::File>,
    file: &File,
    index: usize,
) -> Option<Vec<(usize, i64)>> {
    /// How many frames on each side of such a place are looked at.
    const BESIDE: usize = 2;
    /// How far from its time (90 kHz) a frame still goes on from the one before.
    const ROUNDED: i64 = 90;
    let stream = file.streams.get(index)?;
    let times = audio_times(stream)?;
    let usual = stream.units.first()?.size;
    let jumps: Vec<usize> = times
        .array_windows::<2>()
        .enumerate()
        .filter(|(_, [one, next])| {
            (next.saturating_sub(*one).saturating_sub(AC3_FRAME_90K)).abs() > ROUNDED
        })
        .map(|(at, _)| at.saturating_add(1))
        .chain([times.len()])
        .collect();
    let mut frames = Vec::with_capacity(times.len());
    for (number, (unit, time)) in stream.units.iter().zip(times).enumerate() {
        let next = jumps.partition_point(|jump| jump.saturating_add(BESIDE) <= number);
        let is_beside = jumps
            .get(next)
            .is_some_and(|jump| jump.saturating_sub(BESIDE) <= number);
        if unit.size != usual || is_beside {
            let whole = file
                .read_unit(source, index, number)
                .is_ok_and(|bytes| disccraft_psmux::es::ac3::is_whole_frame(&bytes));
            if !whole {
                continue;
            }
            if unit.size != usual {
                return None;
            }
        }
        frames.push((number, time));
    }
    Some(frames)
}

/// The AC-3 frames that start at `starts` (90 kHz), by their numbers, so that each is played within half a frame of its
/// time though one follows the other without a gap (M6.776: at the joints of recordings put together, and where
/// packets were lost): one whose time is past already is left out, and the one before a gap is played again. Where more
/// than [`MOST_REPEATED`] frames are missing, there is silence (`None` in the answer; M6.1104: such sound was converted).
/// `None` when that comes to more than [`MOST_SILENT`] frames.
///
/// M6.826: only when the `agreeing` frames from there on ([`AGREEING`]) are all off the same way. Some programs write
/// times that are up to 60 ms off in turn, of sound that has no gap, and three frames a second were left out or played
/// again. (Sound whose clock runs away from the picture's is still put right, when even the least late frame of a second
/// is half a frame late.) Near the end, where too few are left to tell, such times are left as they are.
fn in_time(starts: &[i64], agreeing: usize) -> Option<Vec<Option<usize>>> {
    let origin = starts.first().copied().unwrap_or(0);
    // How many frames are missing before the one that starts at `start`, when `played` are there (negative: too many).
    let missing_at = |start: i64, played: i64| {
        start
            .saturating_sub(origin)
            .saturating_add(AC3_FRAME_90K / 2)
            .div_euclid(AC3_FRAME_90K)
            .saturating_sub(played)
    };
    let mut kept: Vec<Option<usize>> = Vec::with_capacity(starts.len());
    let mut silent = 0_i64;
    let mut wavers = false;
    for (unit, start) in starts.iter().enumerate() {
        let played = i64::try_from(kept.len()).unwrap_or(i64::MAX);
        let way = missing_at(*start, played).signum();
        let mut missing = 0;
        if way != 0 {
            let ahead = starts.get(unit..).unwrap_or_default();
            let agreed = ahead
                .iter()
                .zip(played..)
                .take(agreeing)
                .map(|(start, played)| missing_at(*start, played).saturating_mul(way))
                .min()
                .unwrap_or(0);
            if agreed <= 0 {
                wavers = true;
            } else if !wavers || ahead.len() >= agreeing {
                missing = agreed.saturating_mul(way);
            }
        }
        if missing < 0 {
            continue;
        }
        let mut put_there = Some(unit.saturating_sub(1));
        if missing > MOST_REPEATED {
            silent = silent.saturating_add(missing);
            if silent > MOST_SILENT {
                return None;
            }
            put_there = None;
        }
        for _ in 0..missing {
            kept.push(put_there);
        }
        kept.push(Some(unit));
    }
    Some(kept)
}

/// Each AC-3 frame's presentation time (90 kHz): a PES packet stamps only the first frame it starts, so the others are
/// counted on from the frame before at the frame's length (before the first stamped one, back from it). `None` when
/// no frame is stamped.
fn audio_times(stream: &mpegts::Stream) -> Option<Vec<i64>> {
    let (first, first_pts) = stream
        .units
        .iter()
        .enumerate()
        .find_map(|(index, unit)| Some((index, unit.pts?)))?;
    let mut times = Vec::with_capacity(stream.units.len());
    let mut previous = first_pts - AC3_FRAME_90K * first as i64 - AC3_FRAME_90K;
    for unit in &stream.units {
        let time = unit.pts.unwrap_or(previous + AC3_FRAME_90K);
        times.push(time);
        previous = time;
    }
    Some(times)
}

/// Which stream [`demux_to_cache`] writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    /// The MPEG-2 video, as `.m2v`.
    Video,
    /// The first audio stream's AC-3 from the video's first picture on, as `.ac3`.
    Ac3,
}

/// What AC-3 taken out of a file is called that was broken before M6.826 ([`KeptAudio::was_broken`]).
const MENDED: &str = "demux-ac3-4";
/// And AC-3 that is moved with the pictures beside it (M6.1055): what it starts with, before how it is moved
/// ([`ClosedUp::mark`]).
const MOVED: &str = "demux-ac3-5-";

/// What tells the names of files made of `ac3`, which [`demux_to_cache`] gave, from those made before it was mended
/// (M6.826) or moved (M6.1055): nothing for most.
pub(crate) fn mended_mark(ac3: &Path) -> String {
    let name = ac3.file_name().and_then(std::ffi::OsStr::to_str);
    let name = name.unwrap_or_default();
    if let Some((_, moved)) = name.split_once(MOVED) {
        let mark = moved.split('.').next().unwrap_or_default();
        format!("-5-{mark}")
    } else if name.contains(MENDED) {
        "-4".to_owned()
    } else {
        String::new()
    }
}

/// What [`demux_to_cache`] writes, one after the other.
enum Piece {
    /// A picture made anew or a silent frame, and how many times.
    Made(Vec<u8>, usize),
    /// Units of the stream.
    Units(Vec<usize>),
}

/// Writes `part` of the program or transport stream `path` to `cache_dir` as an elementary stream (once: a finished
/// one is reused) and returns its path. `closed_up`: how the pictures that its sound is played beside are moved.
///
/// # Errors
///
/// [`DvdError::Unsupported`] when the file cannot be demuxed, and I/O errors.
pub(crate) fn demux_to_cache(
    path: &Path,
    cache_dir: &Path,
    part: Part,
    closed_up: Option<&ClosedUp>,
) -> Result<PathBuf, DvdError> {
    fs::create_dir_all(cache_dir).map_err(|err| crate::io_error(cache_dir, err))?;
    let key = audio_cache_key(path)?;
    let unsupported =
        |what: &str| DvdError::Unsupported(format!("demux {}: {what}", path.display()));
    let opened = || open(path).ok_or_else(|| unsupported("not a program or transport stream"));
    // The sound is worked out before it is looked for: that is quick (the index is kept), and tells its name.
    let sound = match part {
        Part::Video => None,
        Part::Ac3 => {
            let (source, file) = opened()?;
            let index = file
                .find(Kind::Audio, |codec| *codec == Codec::Ac3)
                .ok_or_else(|| unsupported("no AC-3"))?;
            let units = |closed_up| kept_audio_units(&source, &file, index, closed_up);
            let kept = units(closed_up).ok_or_else(|| {
                unsupported("the AC-3 starts long after the video, or changes on the way")
            })?;
            let moved = closed_up
                .filter(|_| units(None).is_none_or(|unmoved| unmoved.units != kept.units))
                .map(ClosedUp::mark);
            Some((index, kept, moved))
        }
    };
    let (name, extension) = match &sound {
        // "3": each at its time, where a recording was paused (M6.1082).
        None if is_evened(path) => ("demux-video-3".to_owned(), "m2v"),
        // "2": without the picture a recording is cut in (M6.783).
        None => ("demux-video-2".to_owned(), "m2v"),
        Some((.., Some(mark))) => (format!("{MOVED}{mark}"), "ac3"),
        // M6.826: files whose times waver only, so that the others' sound is not taken out again.
        Some((_, kept, _)) if kept.was_broken => (MENDED.to_owned(), "ac3"),
        // "2": each frame within half a frame of its time (M6.776); "3": without damaged ones (M6.783).
        Some(_) => ("demux-ac3-3".to_owned(), "ac3"),
    };
    let out = crate::cache::file(cache_dir, &format!("{key}.{name}.{extension}"));
    let marker = crate::cache::file(cache_dir, &format!("{key}.{name}.ok"));
    if marker.is_file() && out.is_file() {
        return Ok(out);
    }

    let (source, file) = opened()?;
    let video = file.find(Kind::Video, |codec| *codec == Codec::Mpeg2Video);
    let (stream, pieces) = match sound {
        None => {
            let index = video.ok_or_else(|| unsupported("no MPEG-2 video"))?;
            let joints = disccraft_transcode::ts_index::joints(path);
            let recordings = crate::open_start::recordings(&source, &file, index, &joints)
                .ok_or_else(|| unsupported("it does not start as a title does"))?;
            let evened = video_start_90k(&file).and_then(|start| {
                let reader = std::cell::OnceCell::new();
                // (The picture the monitor shows there.)
                let still = |time: i64| {
                    let seconds = time.saturating_sub(start) as f64 / 90_000.0;
                    let open = || disccraft_transcode::FrameReader::open(path).ok();
                    reader.get_or_init(open).as_ref()?.planes(seconds)
                };
                crate::on_time::evened((&source, &file), index, &recordings, start, &still)
            });
            let recordings = evened.unwrap_or(recordings);
            let pieces = recordings.into_iter().flat_map(|recording| {
                let made = recording.made.into_iter();
                let made = made.map(|picture| Piece::Made(picture.bytes, 1));
                made.chain([Piece::Units(recording.own.collect())])
            });
            (index, pieces.collect::<Vec<_>>())
        }
        Some((index, kept, _)) => {
            let runs = kept
                .units
                .chunk_by(|one, next| one.is_some() == next.is_some());
            let piece = |run: &[Option<usize>]| match run.first() {
                Some(None) => Piece::Made(kept.silence.clone(), run.len()),
                _ => Piece::Units(run.iter().flatten().copied().collect()),
            };
            (index, runs.map(piece).collect())
        }
    };

    let partial = crate::cache::file(cache_dir, &format!("{key}.{name}.{}.part", part_number()));
    let write = || -> Result<(), DvdError> {
        let created = fs::File::create(&partial).map_err(|err| crate::io_error(&partial, err))?;
        let mut writer = std::io::BufWriter::with_capacity(1 << 20, created);
        let mut read = NearUnits::new(&source, &file, stream);
        let mut put = |bytes: &[u8]| {
            let written = writer.write_all(bytes);
            written.map_err(|err| crate::io_error(&partial, err))
        };
        for piece in &pieces {
            match piece {
                Piece::Made(bytes, times) => (0..*times).try_for_each(|_| put(bytes))?,
                Piece::Units(units) => {
                    for unit in units {
                        let bytes = read.read(*unit);
                        put(&bytes.map_err(|err| unsupported(&err.to_string()))?)?;
                    }
                }
            }
        }
        writer.flush().map_err(|err| crate::io_error(&partial, err))
    };
    if let Err(err) = write() {
        fs::remove_file(&partial).unwrap_or(());
        return Err(err);
    }
    fs::rename(&partial, &out).map_err(|err| crate::io_error(&partial, err))?;
    fs::write(&marker, b"ok").map_err(|err| crate::io_error(&marker, err))?;
    Ok(out)
}

/// The highest H.264 level a Blu-ray carries (4.1).
const BD_MAX_H264_LEVEL: u8 = 41;
/// The fastest video a Blu-ray carries, bit/s.
pub(crate) const BD_MAX_VIDEO_BITRATE: f64 = 40_000_000.0;

/// How far a file's frame rate may be from a Blu-ray format's and its pictures still go on as they are, as a part of
/// the format's rate (M6.737): 0.05 %, half the step between 24 and 23.976 (and 30 and 29.97, 60 and 59.94), so a
/// 24 frame/s file is not taken for 23.976 (it was, at 0.5 %: its pictures went on a 23.976 disc as they were,
/// 0.1 % faster than the format says), while a rate written rounded (23.98) still is.
pub(crate) const BD_RATE_TOLERANCE: f64 = 0.0005;

/// Whether `fps` is the frame rate `rate` (a fraction) of a Blu-ray format, within 0.05 % (M6.737).
pub fn same_rate(fps: f64, rate: (u32, u32)) -> bool {
    let wanted = f64::from(rate.0) / f64::from(rate.1.max(1));
    (fps - wanted).abs() <= wanted * BD_RATE_TOLERANCE
}

/// The video of a Blu-ray HD title.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BdVideoFormat {
    /// Frame width, pixels.
    pub width: u32,
    /// Frame height, pixels.
    pub height: u32,
    /// Frames a second (numerator, denominator); an interlaced format's frames, not its fields.
    pub rate: (u32, u32),
    /// Interlaced (1080i).
    pub interlaced: bool,
}

impl BdVideoFormat {
    /// The HD video of format `video`; `None` for SD.
    #[must_use]
    pub fn of_video(video: disccraft_project::BdVideo) -> Option<Self> {
        let (_, height, num, den) = video.hd()?;
        Some(Self {
            // The width its video is coded at (M10.40: a 1440 x 1080 format's 1440).
            width: video.video_width()?,
            height,
            rate: (num, den),
            interlaced: video.interlaced(),
        })
    }

    /// The HD video the titles of the video file `path` are made in on `project`'s disc: its asset's own HD format
    /// (M6.325), else the project's; `None` when it is not a Blu-ray in an HD format.
    #[must_use]
    pub fn of_path(project: &disccraft_project::Project, path: &Path) -> Option<Self> {
        if project.settings.kind != DiscKind::BluRay {
            return None;
        }
        let video = project
            .assets
            .values()
            .find(|asset| asset.media_file().as_ref() == path)
            .map_or(project.settings.bd_video, |asset| {
                project.asset_bd_video(asset.id)
            });
        Self::of_video(video)
    }

    /// The video of `project`'s titles that the Blu-ray build encodes: an HD format's, or (M10.41) an SD H.264
    /// disc's 720 x 480 / 720 x 576, interlaced; `None` when it is not a Blu-ray, or an SD one in MPEG-2.
    #[must_use]
    pub fn of(project: &disccraft_project::Project) -> Option<Self> {
        if project.settings.kind != DiscKind::BluRay {
            return None;
        }
        if project.settings.bd_sd_h264() {
            let (height, rate) = match project.settings.standard {
                disccraft_project::VideoStandard::Ntsc => (480, (30_000, 1001)),
                disccraft_project::VideoStandard::Pal => (576, (25, 1)),
            };
            return Some(Self {
                width: 720,
                height,
                rate,
                interlaced: true,
            });
        }
        Self::of_video(project.settings.bd_video)
    }

    /// A name for cache files.
    pub(crate) fn key(self) -> String {
        format!(
            "{}x{}{}-{}-{}",
            self.width,
            self.height,
            if self.interlaced { "i" } else { "" },
            self.rate.0,
            self.rate.1
        )
    }
}

/// Whether pictures `width` wide are a Blu-ray's video of `format`: the format's width, or for the 1080-line
/// formats also 1440 (the anamorphic 1440 x 1080 of HDV and AVCHD camcorders, shown 16:9 as 1920 x 1080 is).
pub(crate) fn width_fits(width: u32, format: BdVideoFormat) -> bool {
    width == format.width || (width == 1440 && (format.width, format.height) == (1920, 1080))
}

/// Whether H.264 with this sequence parameter set is a Blu-ray's video of `format`: Main or High profile up to
/// level 4.1, 4:2:0 at 8 bits, the format's size (in whole macroblocks; 1440 wide too for 1080 lines), and coded
/// as the format is scanned (an interlaced format's stream may code fields, a progressive format's codes frames
/// only). M6.556: and in the disc's colours: 16–235 (a full-range stream's blacks and whites would be shown wrong),
/// with an HD format's BT.709 matrix (or none said; BT.601 too for standard definition). Other streams are converted,
/// which moves their colours ([`disccraft_transcode`]'s plane path, M12.50).
pub(crate) fn sps_fits(sps: &disccraft_transcode::h264_sps::Sps, format: BdVideoFormat) -> bool {
    matches!(sps.profile, 77 | 100)
        && sps.level <= BD_MAX_H264_LEVEL
        && sps.yuv420_8bit
        && width_fits(sps.width, format)
        && sps.height == format.height.div_ceil(16).saturating_mul(16)
        && sps.frame_mbs_only != format.interlaced
        && !sps.full_range
        && sps.matrix.is_none_or(|matrix| matrix_fits(matrix, format))
}

/// M6.556: whether `matrix_coefficients` `matrix` (H.264 Table E-5) is a Blu-ray's for `format`: BT.709 (1) or
/// unspecified (2), and for standard definition also BT.601 (5, 6).
fn matrix_fits(matrix: u8, format: BdVideoFormat) -> bool {
    match matrix {
        1 | 2 => true,
        5 | 6 => format.height <= 576,
        _ => false,
    }
}

/// Whether `path`'s H.264 would go on a Blu-ray title of `format` as it is ([`demux_h264_for_bd`]), told from the
/// file's headers without reading it through.
#[must_use]
pub fn h264_fits_bd(path: &Path, format: BdVideoFormat) -> bool {
    // Asked again and again as a project's size is estimated: answered once per file (its size and time).
    type Memo = Mutex<HashMap<(PathBuf, u64, u64, BdVideoFormat), bool>>;
    static MEMO: OnceLock<Memo> = OnceLock::new();

    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos() as u64);
    let key = (path.to_path_buf(), metadata.len(), modified, format);
    let memo = MEMO.get_or_init(Mutex::default);
    if let Some(known) = memo.lock().ok().and_then(|memo| memo.get(&key).copied()) {
        return known;
    }
    let fits = h264_fits_bd_now(path, format);
    if let Ok(mut memo) = memo.lock() {
        let _ = memo.insert(key, fits);
    }
    fits
}

/// Whether the H.264 of `path` is converted whatever the disc's format is: M6.732: a file cut short, as long as it
/// holds; M6.847: one that has its pictures shown turned (M6.959: or mirrored), which a disc cannot say of them.
fn is_never_as_it_is(path: &Path) -> bool {
    disccraft_transcode::is_cut_short(path) || disccraft_transcode::is_turned(path)
}

fn h264_fits_bd_now(path: &Path, format: BdVideoFormat) -> bool {
    if is_never_as_it_is(path) {
        return false;
    }
    if crate::demux_mkv::is_matroska(path) {
        return crate::demux_mkv::fits(path, format);
    }
    if crate::demux_mp4::is_mp4(path) {
        return crate::demux_mp4::fits(path, format);
    }
    if !is_container(path) {
        return false;
    }
    let Some((source, file)) = open(path) else {
        return false;
    };
    file.find(Kind::Video, |codec| *codec == Codec::H264)
        .is_some_and(|index| h264_fits(path, &source, &file, index, format))
        && video_start_90k(&file).is_some()
}

/// The H.264 pictures of the transport stream `path` as its index tells them (times in 90 kHz; offsets and
/// decode times are not worked out), and what reads one from the file. `None` when the file is not a transport stream
/// with H.264 video.
pub(crate) fn ts_h264_units(
    path: &Path,
) -> Option<(
    Vec<disccraft_transcode::hd::AccessUnit>,
    Box<dyn Fn(usize) -> Option<Vec<u8>> + Send>,
)> {
    if !is_container(path) {
        return None;
    }
    let (source, file) = open(path)?;
    let index = file.find(Kind::Video, |codec| *codec == Codec::H264)?;
    let frames = disccraft_transcode::coded_frames(&source, &file, index);
    let units = frames
        .iter()
        .map(|frame| {
            Some(disccraft_transcode::hd::AccessUnit {
                offset: 0,
                len: frame.size,
                pts: frame.pts?,
                dts: frame.pts?,
                keyframe: frame.key,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let read =
        move |frame: usize| crate::h264_open::read_frame(&source, &file, index, frames.get(frame)?);
    Some((units, Box::new(read)))
}

/// A file's H.264 that goes on a Blu-ray as it is ([`demux_h264_for_bd`]).
#[derive(Debug)]
pub enum Passthrough {
    /// H.264 left in its transport stream (M6.367), read from there through the stream's index as the clip is
    /// written.
    Transport(TsUnits),
    /// HD MPEG-2 left in its transport stream (M6.380), read from there in the same way.
    TransportMpeg2(TsUnits),
    /// Taken out of a transport stream into the build cache: an Annex B stream and its access-unit index.
    Stream {
        /// The Annex B stream.
        es: PathBuf,
        /// Its access-unit index (`disccraft_transcode::hd::read_h264_index`).
        index: PathBuf,
    },
    /// Left in its Matroska or MP4 file, and read from there as the clip is written.
    Samples(crate::H264Samples),
    /// HD MPEG-2 video (M10.22) taken out of a transport stream into the build cache: the elementary stream and
    /// its access-unit index (the same form as an H.264 stream's).
    Mpeg2 {
        /// The MPEG-2 video elementary stream.
        es: PathBuf,
        /// Its access-unit index.
        index: PathBuf,
    },
}

/// Video left in a transport stream (H.264 M6.367, HD MPEG-2 M6.380): each access unit is read from the file
/// through the stream's index
/// (held for the build, so it is not made again) as the disc's clip is written, so the video is not copied into
/// the build cache first.
#[derive(Clone)]
pub struct TsUnits {
    path: PathBuf,
    index: Arc<File>,
    stream: usize,
    /// For each access unit, the unit of the stream it is (the first, and how many: M6.772, the two fields of a
    /// frame coded apart are two units of the stream, and one of the disc's); 0 units: the one of `made` it is.
    picks: Vec<(usize, usize)>,
    /// M6.771: the pictures made anew, when the stream's start is ([`crate::open_start`], [`crate::h264_open`]); none
    /// otherwise.
    made: Arc<Vec<Vec<u8>>>,
    /// M6.781: the units of the stream whose headers are counted from new starts.
    counted: Arc<Vec<crate::h264_open::Counted>>,
    /// The access units: lengths, times (90 kHz from the first shown picture), key frames; offsets as in one
    /// stream of them.
    units: Vec<disccraft_transcode::hd::AccessUnit>,
}

impl std::fmt::Debug for TsUnits {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TsUnits")
            .field("path", &self.path)
            .field("stream", &self.stream)
            .field("units", &self.units.len())
            .finish_non_exhaustive()
    }
}

impl PartialEq for TsUnits {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
            && self.stream == other.stream
            && self.picks == other.picks
            && self.made == other.made
            && self.counted == other.counted
            && self.units == other.units
    }
}

impl TsUnits {
    /// The transport stream.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The access units, in decoding order.
    #[must_use]
    pub fn units(&self) -> &[disccraft_transcode::hd::AccessUnit] {
        &self.units
    }

    /// The units of `part` alone: a trimmed clip.
    pub(crate) fn keep(&self, part: crate::h264_cut::Part) -> Self {
        let mut picks: Vec<(usize, usize)> = part
            .indices
            .iter()
            .filter_map(|index| self.picks.get(*index).copied())
            .collect();
        let mut made = Arc::clone(&self.made);
        for (at, bytes) in part.made {
            if let Some(pick) = picks.get_mut(at) {
                let made = Arc::make_mut(&mut made);
                *pick = (made.len(), 0);
                made.push(bytes);
            }
        }
        let counted = match part.counted {
            Some((counted, shift)) => {
                // Those of the stream among them follow one another in it.
                let mut units = picks
                    .iter()
                    .enumerate()
                    .filter(|(at, (_, count))| *count > 0 && counted.contains(at))
                    .map(|(_, (unit, _))| *unit);
                match units.next() {
                    Some(from) => {
                        let until = units.next_back().unwrap_or(from).saturating_add(1);
                        // Another recording after them keeps its own (M6.783).
                        let after = self.counted.iter();
                        let after = after.filter(|counted| counted.units.start >= until);
                        let counted = crate::h264_open::Counted {
                            units: from..until,
                            shift,
                        };
                        Arc::new(std::iter::once(counted).chain(after.cloned()).collect())
                    }
                    None => Arc::clone(&self.counted),
                }
            }
            None => Arc::clone(&self.counted),
        };
        Self {
            path: self.path.clone(),
            index: Arc::clone(&self.index),
            stream: self.stream,
            picks,
            made,
            counted,
            units: part.units,
        }
    }

    /// How the headers of unit `unit` are counted: nothing when they are its own; `None` when it was made anew.
    pub(crate) fn counted(
        &self,
        unit: usize,
    ) -> Option<Option<&disccraft_transcode::h264_start::Shift>> {
        let (first, count) = *self.picks.get(unit)?;
        (count > 0).then(|| self.shift_of(first))
    }

    /// How the headers of unit `unit` of the stream are counted from a new start, when they are.
    fn shift_of(&self, unit: usize) -> Option<&disccraft_transcode::h264_start::Shift> {
        self.counted
            .iter()
            .find(|counted| counted.units.contains(&unit))
            .map(|counted| &counted.shift)
    }

    /// Access unit `unit` as Annex B bytes, read from `file` (the transport stream, opened).
    ///
    /// # Errors
    ///
    /// When the file cannot be read, or the unit is not as long as when the stream was indexed (the file changed).
    pub fn read(&self, file: &mut fs::File, unit: usize) -> std::io::Result<Vec<u8>> {
        let invalid = |what: String| std::io::Error::new(std::io::ErrorKind::InvalidData, what);
        let (Some(pick), Some(expected)) = (self.picks.get(unit), self.units.get(unit)) else {
            return Err(invalid(format!("no unit {unit}")));
        };
        let source = ReadSeekSource::new(file)?;
        let (first, count) = *pick;
        let bytes = match count {
            0 => self
                .made
                .get(first)
                .cloned()
                .ok_or_else(|| invalid(format!("no unit {unit}")))?,
            _ => {
                let read = |unit: usize| {
                    self.index
                        .read_unit(&source, self.stream, unit)
                        .map_err(|error| invalid(error.to_string()))
                };
                let mut bytes = read(first)?;
                for unit in (first..first.saturating_add(count)).skip(1) {
                    bytes.extend_from_slice(&read(unit)?);
                }
                match self.shift_of(first) {
                    Some(shift) => crate::h264_open::counted(shift, &bytes)
                        .ok_or_else(|| invalid(format!("unit {unit} cannot be read")))?,
                    None => bytes,
                }
            }
        };
        if u32::try_from(bytes.len()).ok() != Some(expected.len) {
            return Err(invalid(format!(
                "{}: the file changed since it was read",
                self.path.display()
            )));
        }
        Ok(bytes)
    }
}

/// The frame rate code of an MPEG-2 sequence header for `rate` (ISO/IEC 13818-2 table 6-4), 0 for none.
fn mpeg2_rate_code(rate: (u32, u32)) -> u8 {
    match rate {
        (24_000, 1001) => 1,
        (24, 1) => 2,
        (25, 1) => 3,
        (30_000, 1001) => 4,
        (30, 1) => 5,
        (50, 1) => 6,
        (60_000, 1001) => 7,
        (60, 1) => 8,
        _ => 0,
    }
}

/// Whether MPEG-2 video with this sequence header is a Blu-ray's video of `format`: Main profile at High or
/// High-1440 level, the format's size (1440 wide too for 1080 lines), frame rate and scan, at no more than
/// 40 Mbit/s.
pub(crate) fn mpeg2_sequence_fits(
    sequence: &disccraft_psmux::es::SequenceInfo,
    format: BdVideoFormat,
) -> bool {
    let height = u32::from(sequence.height);
    width_fits(u32::from(sequence.width), format)
        && (height == format.height || height == format.height.div_ceil(16).saturating_mul(16))
        && sequence.frame_rate_code != 0
        && sequence.frame_rate_code == mpeg2_rate_code(format.rate)
        && sequence.progressive_sequence != format.interlaced
        // profile_and_level_indication: Main profile (100), level High (0100) or High-1440 (0110).
        && matches!(sequence.profile_level, 0x44 | 0x46)
        && u64::from(sequence.bit_rate_400) * 400 <= BD_MAX_VIDEO_BPS
}

/// The fastest video a Blu-ray carries, bit/s.
const BD_MAX_VIDEO_BPS: u64 = 40_000_000;

/// Stream `index` of `file` when it is HD MPEG-2 a Blu-ray title of `format` carries as it is: for each recording in it
/// (another one at each of the units `joints`) the numbers of its pictures that play, and (M6.771) its first units made
/// anew when its first GOP is an open one ([`crate::open_start`]). `None` when it is not: another size, rate or level, a picture without a time, or
/// a stream that does not start with a sequence header and an I picture. Frames coded as two field pictures
/// (M10.45, as some broadcast and recorder video has them) go as they are when each unit holds a frame: the first
/// unit holds both fields of its frame, and every unit starts with a frame picture or a first field of the same
/// parity as the first unit's (a unit a field would alternate).
fn mpeg2_plan(
    source: &ReadSeekSource<fs::File>,
    file: &File,
    index: usize,
    joints: &[usize],
    format: BdVideoFormat,
) -> Option<Vec<(Vec<crate::open_start::MadePicture>, Vec<usize>)>> {
    let stream = file.streams.get(index)?;
    crate::open_start::recordings(source, file, index, joints)?
        .into_iter()
        .map(|recording| {
            let first = recording.own.start;
            let (first_field, begins) = match recording.made.first() {
                Some(made) => (3, made.pts),
                None => {
                    let unit = stream.units.get(first)?;
                    (unit.picture?.structure, unit.pts?)
                }
            };
            // The ES parser takes a unit of one field picture for a frame without its second field.
            let head = match recording.made.first() {
                Some(made) => made.bytes.clone(),
                None => file.read_unit(source, index, first).ok()?,
            };
            let parsed = disccraft_psmux::es::parse_video(&head, 0).ok()?;
            if !mpeg2_sequence_fits(&parsed.sequence, format) {
                return None;
            }
            let mut picks = Vec::with_capacity(recording.own.len());
            for number in recording.own {
                let unit = stream.units.get(number)?;
                let structure = unit.picture?.structure;
                if structure != 3 && structure != first_field {
                    return None;
                }
                if unit.pts? >= begins {
                    picks.push(number);
                }
            }
            Some((recording.made, picks))
        })
        .collect()
}

/// The head of an MPEG-2 video elementary stream (it starts with a sequence header), when `path` is one.
fn mpeg2_es_head(path: &Path) -> Option<Vec<u8>> {
    let mut head = vec![0u8; 512 * 1024];
    let mut file = fs::File::open(path).ok()?;
    let read = std::io::Read::read(&mut file, &mut head).ok()?;
    head.truncate(read);
    head.starts_with(&[0, 0, 1, 0xB3]).then_some(head)
}

/// The picture_structure of the first picture coding extension in `data` (3: a frame picture).
fn first_picture_structure(data: &[u8]) -> Option<u8> {
    data.windows(7)
        .find(|window| {
            window.starts_with(&[0, 0, 1, 0xB5]) && window.get(4).is_some_and(|byte| byte >> 4 == 8)
        })
        .and_then(|window| window.get(6))
        .map(|byte| byte & 0x03)
}

/// Whether the head of the elementary stream `path` says its video goes on a Blu-ray title of `format` as it is:
/// a sequence that fits, starting with an I picture after a GOP header (a frame picture or, M10.45, a frame of two
/// field pictures). M6.771: an open GOP at its start has to be one that can be closed for the disc.
fn mpeg2_es_head_fits(path: &Path, format: BdVideoFormat) -> bool {
    let Some(mut head) = mpeg2_es_head(path) else {
        return false;
    };
    if let Some(start) = crate::open_start::closed_start(path) {
        head = start;
    }
    let Ok(parsed) = disccraft_psmux::es::parse_video_head(&head, 0) else {
        return false;
    };
    mpeg2_sequence_fits(&parsed.sequence, format)
        && parsed.pictures.first().is_some_and(|picture| {
            picture.gop_start && picture.kind == disccraft_psmux::es::PictureType::I
        })
        && first_picture_structure(&head).is_some_and(|structure| structure != 0)
}

/// An HD MPEG-2 video elementary stream (`.m2v`, M6.370) as it is, for an HD title of `format`: the stream is read
/// from the file itself as the clip is written, so only its access-unit index (timed from its first shown
/// picture) goes in `cache_dir`; M6.771: one whose first GOP is an open one is copied there, with it closed. `None` when it does not fit
/// ([`mpeg2_es_head_fits`]).
fn mpeg2_es_for_bd(
    path: &Path,
    cache_dir: &Path,
    format: BdVideoFormat,
) -> Result<Option<Passthrough>, DvdError> {
    if !mpeg2_es_head_fits(path, format) {
        return Ok(None);
    }
    fs::create_dir_all(cache_dir).map_err(|err| crate::io_error(cache_dir, err))?;
    let key = format!("{}-{}", audio_cache_key(path)?, format.key());
    let index_path = crate::cache::file(cache_dir, &format!("{key}.passthrough.es.idx"));
    let marker = crate::cache::file(cache_dir, &format!("{key}.passthrough.es.ok"));
    let es = if crate::open_start::is_closed_for_disc(path) {
        crate::open_start::closed_copy(path, cache_dir)?
    } else {
        path.to_path_buf()
    };
    if marker.is_file() && index_path.is_file() {
        return Ok(Some(Passthrough::Mpeg2 {
            es,
            index: index_path,
        }));
    }
    let unsupported = |what: String| DvdError::Unsupported(format!("{}: {what}", path.display()));
    let file = fs::File::open(&es).map_err(|err| crate::io_error(&es, err))?;
    let video = disccraft_psmux::es::parse_video_reader(std::io::BufReader::new(file), 0)
        .map_err(|err| unsupported(err.to_string()))?;
    let Some(start) = video.pictures.first().map(|picture| picture.pts) else {
        return Ok(None);
    };
    // 27 MHz to 90 kHz.
    let units: Vec<disccraft_transcode::hd::AccessUnit> = video
        .pictures
        .iter()
        .filter(|picture| picture.pts >= start)
        .map(|picture| {
            Ok(disccraft_transcode::hd::AccessUnit {
                offset: u64::try_from(picture.offset)
                    .map_err(|_| unsupported("a picture is too far in".to_string()))?,
                len: u32::try_from(picture.len)
                    .map_err(|_| unsupported("a picture is too large".to_string()))?,
                pts: (picture.pts - start) / 300,
                dts: (picture.dts - start) / 300,
                keyframe: picture.kind == disccraft_psmux::es::PictureType::I,
            })
        })
        .collect::<Result<_, DvdError>>()?;
    let index_part = crate::cache::file(cache_dir, &format!("{key}.{}.es.idx.part", part_number()));
    disccraft_transcode::hd::write_h264_index(&index_part, &units)
        .map_err(|err| unsupported(err.to_string()))?;
    fs::rename(&index_part, &index_path).map_err(|err| crate::io_error(&index_part, err))?;
    fs::write(&marker, b"ok").map_err(|err| crate::io_error(&marker, err))?;
    Ok(Some(Passthrough::Mpeg2 {
        es,
        index: index_path,
    }))
}

/// The narrower width a 1080-line Blu-ray title of `timeline` is made in (M6.388 / M6.393): HDV's 1440, when more
/// of the title's clips that go on as they are (HD MPEG-2 that fits `format`, without a Blu-ray preset of its own)
/// are 1440 x 1080 than are the disc's width. The title's other clips and its gaps are then encoded at 1440 x 1080
/// (shown 16:9), so the HDV clips join them as they are (pictures of two widths do not share one stream). `None`:
/// the disc's width.
#[must_use]
pub fn narrow_mpeg2_width(
    project: &disccraft_project::Project,
    timeline: &disccraft_project::Timeline,
    format: BdVideoFormat,
) -> Option<u32> {
    const HDV_WIDTH: u32 = 1440;
    if (format.width, format.height) != (1920, 1080) {
        return None;
    }
    let (mut narrow, mut full) = (0_usize, 0_usize);
    for video in timeline.videos() {
        let Some(asset) = project.assets.get(&video) else {
            continue;
        };
        if asset.bluray_transcode.is_some() {
            continue;
        }
        let media = asset.media_file();
        let path: &Path = &media;
        if !mpeg2_fits_bd(path, format) {
            continue;
        }
        match disccraft_transcode::probe_video(path).map(|probe| (probe.width, probe.height)) {
            Ok((HDV_WIDTH, 1080)) => narrow += 1,
            Ok((width, _)) if width == format.width => full += 1,
            _ => {}
        }
    }
    (narrow > full).then_some(HDV_WIDTH)
}

/// Whether `path`'s MPEG-2 video would go on a Blu-ray title of `format` as it is ([`demux_mpeg2_for_bd`]):
/// HD MPEG-2 in a transport stream (HDV, a broadcast recording).
#[must_use]
pub fn mpeg2_fits_bd(path: &Path, format: BdVideoFormat) -> bool {
    type Memo = Mutex<HashMap<(PathBuf, u64, u64, BdVideoFormat), bool>>;
    static MEMO: OnceLock<Memo> = OnceLock::new();

    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos() as u64);
    let key = (path.to_path_buf(), metadata.len(), modified, format);
    let memo = MEMO.get_or_init(Mutex::default);
    if let Some(known) = memo.lock().ok().and_then(|memo| memo.get(&key).copied()) {
        return known;
    }
    let fits = if is_container(path) {
        open(path).is_some_and(|(source, file)| {
            file.find(Kind::Video, |codec| *codec == Codec::Mpeg2Video)
                .is_some_and(|index| {
                    let joints = disccraft_transcode::ts_index::joints(path);
                    // (Which looks at each one's sequence header.)
                    joints_fit(path, &source, &file, index, &|_| true)
                        && mpeg2_plan(&source, &file, index, &joints, format).is_some()
                })
        })
    } else {
        mpeg2_es_head_fits(path, format)
    };
    if let Ok(mut memo) = memo.lock() {
        let _ = memo.insert(key, fits);
    }
    fits
}

/// The first reason the video of a file does not go on a Blu-ray title as it is (M6.376), for the asset's
/// properties: what a tester asked about (why a large MKV became a much smaller title).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BdMismatch {
    /// Not H.264 (nor HD MPEG-2 that fits): HEVC, VP9, MPEG-4 part 2 and so on.
    Codec,
    /// An H.264 profile other than Main and High (`profile_idc`: 110 High 10, 122 High 4:2:2, …).
    Profile(u8),
    /// Not 4:2:0 with 8 bits.
    Chroma,
    /// An H.264 level above 4.1 (`level_idc`, 51 for 5.1).
    Level(u8),
    /// Another picture size.
    Size(u32, u32),
    /// Interlaced on a progressive format (`true`), or progressive on an interlaced one.
    Scan(bool),
    /// Another frame rate (frames a second).
    Rate(f64),
    /// Faster than a Blu-ray's video on average (Mbit/s, the whole file counted).
    Bitrate(f64),
    /// Pictures are missing in the middle of it (M6.777).
    Gaps,
    /// Its pictures start more than a second after its sound (M6.781).
    Start,
    /// Its pictures are shown turned (M6.847).
    Turned,
    /// Its pictures are shown mirrored (M6.959).
    Mirrored,
    /// The titles play pictures of another size, shape, rate or scan than its first ones (M6.994). [`bd_mismatch`] does not
    /// say it: the clips decide it ([`crate::plays_other_kinds`]).
    Changes,
}

/// Why the video of `path` is converted rather than going on a Blu-ray title of `format` as it is: the first
/// thing that does not fit, read from the file's headers. `None` when it goes on as it is, or nothing is known.
#[must_use]
pub fn bd_mismatch(path: &Path, format: BdVideoFormat) -> Option<BdMismatch> {
    if video_fits_bd(path, format) {
        return None;
    }
    let sps = if crate::demux_mkv::is_matroska(path) {
        crate::demux_mkv::sps_of(path)
    } else if crate::demux_mp4::is_mp4(path) {
        crate::demux_mp4::sps_of(path)
    } else if is_container(path) {
        open(path).and_then(|(source, file)| {
            let index = file.find(Kind::Video, |codec| *codec == Codec::H264)?;
            disccraft_transcode::h264_sps::first_in_annex_b(
                &file.read_unit(&source, index, 0).ok()?,
            )
        })
    } else {
        None
    };
    let Some(sps) = sps else {
        return Some(BdMismatch::Codec);
    };
    if !matches!(sps.profile, 77 | 100) {
        return Some(BdMismatch::Profile(sps.profile));
    }
    if !sps.yuv420_8bit {
        return Some(BdMismatch::Chroma);
    }
    if sps.level > BD_MAX_H264_LEVEL {
        return Some(BdMismatch::Level(sps.level));
    }
    if disccraft_transcode::is_turned(path) {
        return Some(if disccraft_transcode::is_mirrored(path) {
            BdMismatch::Mirrored
        } else {
            BdMismatch::Turned
        });
    }
    if !width_fits(sps.width, format) || sps.height != format.height.div_ceil(16).saturating_mul(16)
    {
        let height = if sps.height == 1088 { 1080 } else { sps.height };
        return Some(BdMismatch::Size(sps.width, height));
    }
    if sps.frame_mbs_only == format.interlaced {
        return Some(BdMismatch::Scan(!sps.frame_mbs_only));
    }
    let probe = disccraft_transcode::probe_video(path).ok()?;
    if !same_rate(probe.fps, format.rate) {
        return Some(BdMismatch::Rate(probe.fps));
    }
    let bytes = fs::metadata(path).ok()?.len();
    if probe.seconds > 0.0 {
        let bits = bytes as f64 * 8.0 / probe.seconds;
        if bits > BD_MAX_VIDEO_BITRATE {
            return Some(BdMismatch::Bitrate(bits / 1e6));
        }
    }
    if crate::demux_mkv::frames_late(path, format).is_none() || !can_open_a_title(path, format) {
        return Some(BdMismatch::Start);
    }
    disccraft_transcode::has_lost_pictures(path).then_some(BdMismatch::Gaps)
}

/// Whether a title of `format` can start where the H.264 of `path` does, when that is a transport stream
/// ([`crate::h264_open`]); true for other files.
fn can_open_a_title(path: &Path, format: BdVideoFormat) -> bool {
    let Some((source, file)) = is_container(path).then(|| open(path)).flatten() else {
        return true;
    };
    let Some(index) = file.find(Kind::Video, |codec| *codec == Codec::H264) else {
        return true;
    };
    let frames = disccraft_transcode::coded_frames(&source, &file, index);
    let joints = disccraft_transcode::ts_index::joints(path);
    video_start_90k(&file).is_some_and(|origin| {
        crate::h264_open::opened(&source, &file, index, &frames, &joints, origin, format).is_some()
    })
}

/// Whether `path`'s video goes on a Blu-ray title of `format` as it is: H.264 ([`h264_fits_bd`]) or HD MPEG-2
/// ([`mpeg2_fits_bd`]).
#[must_use]
pub fn video_fits_bd(path: &Path, format: BdVideoFormat) -> bool {
    h264_fits_bd(path, format) || mpeg2_fits_bd(path, format)
}

/// A file's video that goes on a Blu-ray title of `format` as it is: its H.264 ([`demux_h264_for_bd`]), else its
/// HD MPEG-2 ([`demux_mpeg2_for_bd`]).
///
/// # Errors
///
/// As those.
pub fn demux_video_for_bd(
    path: &Path,
    cache_dir: &Path,
    format: BdVideoFormat,
    progress: &mut dyn FnMut(f32),
) -> Result<Option<Passthrough>, DvdError> {
    if let Some(found) = demux_h264_for_bd(path, cache_dir, format, progress)? {
        return Ok(Some(found));
    }
    demux_mpeg2_for_bd(path, cache_dir, format)
}

/// A transport stream's HD MPEG-2 video (HDV, a broadcast recording) as it is, for an HD title of `format`,
/// timed from its first shown picture: written once to `cache_dir` as an elementary stream and its access-unit
/// index. `None` when the file has no such video ([`mpeg2_fits_bd`]).
///
/// # Errors
///
/// I/O errors, and [`DvdError::Unsupported`] when a picture cannot be read.
pub fn demux_mpeg2_for_bd(
    path: &Path,
    cache_dir: &Path,
    format: BdVideoFormat,
) -> Result<Option<Passthrough>, DvdError> {
    if !is_container(path) {
        return mpeg2_es_for_bd(path, cache_dir, format);
    }
    let Some((source, file)) = open(path) else {
        return Ok(None);
    };
    let Some(index) = file.find(Kind::Video, |codec| *codec == Codec::Mpeg2Video) else {
        return Ok(None);
    };
    if !joints_fit(path, &source, &file, index, &|_| true) {
        return Ok(None);
    }
    let joints = disccraft_transcode::ts_index::joints(path);
    let Some(recordings) = mpeg2_plan(&source, &file, index, &joints, format) else {
        return Ok(None);
    };
    let Some(stream) = file.streams.get(index) else {
        return Ok(None);
    };
    let Some(origin) = recordings
        .iter()
        .flat_map(|(made, kept)| {
            kept.iter()
                .filter_map(|number| stream.units.get(*number)?.pts)
                .chain(made.iter().map(|made| made.pts))
        })
        .min()
    else {
        return Ok(None);
    };

    // M6.380: left in the file; what an earlier version copied into the cache goes.
    let key = format!("{}-{}", audio_cache_key(path)?, format.key());
    for extension in ["m2v", "m2v.idx", "m2v.ok"] {
        let _ = fs::remove_file(crate::cache::file(
            cache_dir,
            &format!("{key}.passthrough.{extension}"),
        ));
    }
    let unsupported =
        |what: String| DvdError::Unsupported(format!("demux {}: {what}", path.display()));
    let mut units = Vec::with_capacity(stream.units.len());
    let mut picks = Vec::with_capacity(stream.units.len());
    let mut made = Vec::new();
    let mut offset = 0u64;
    for (pictures, kept) in recordings {
        for picture in pictures {
            let len = u32::try_from(picture.bytes.len())
                .map_err(|_| unsupported("a picture is too large".to_string()))?;
            units.push(disccraft_transcode::hd::AccessUnit {
                offset,
                len,
                pts: picture.pts - origin,
                dts: picture.dts - origin,
                keyframe: picture.key,
            });
            offset += u64::from(len);
            picks.push((made.len(), 0));
            made.push(picture.bytes);
        }
        for number in kept {
            let Some(unit) = stream.units.get(number) else {
                continue;
            };
            let pts = unit
                .pts
                .ok_or_else(|| unsupported("a picture has no time".to_string()))?;
            units.push(disccraft_transcode::hd::AccessUnit {
                offset,
                len: unit.size,
                pts: pts - origin,
                // A B picture is decoded when it is shown; the others say when.
                dts: unit.dts.unwrap_or(pts).min(pts) - origin,
                keyframe: unit.key,
            });
            offset += u64::from(unit.size);
            picks.push((number, 1));
        }
    }
    drop(source);
    Ok(Some(Passthrough::TransportMpeg2(TsUnits {
        path: path.to_path_buf(),
        index: Arc::clone(&file),
        stream: index,
        picks,
        made: Arc::new(made),
        counted: Arc::default(),
        units,
    })))
}

/// A Blu-ray's H.264 from a transport stream (`.m2ts`, `.ts`), a Matroska file (`.mkv`) or an MP4 / QuickTime file
/// (`.mp4`, `.m4v`, `.mov`) as it is, for an HD title
/// of `format`, timed from its first shown picture, as an encode of the title would be. A transport stream's is
/// written once to `cache_dir` as an Annex B stream and its access-unit index; a Matroska or MP4 file's stays in
/// the file, and only where its pictures are is kept in `cache_dir`. `None` when the file has no such video: not one of those
/// containers, not H.264, another size or rate, progressive for an interlaced format (or the reverse), a profile
/// other than High or Main or a level above 4.1, faster than 40 Mbit/s on average, not starting at a key frame, or
/// a picture without a time. `progress` is told how far the file has been read (0 to 1).
///
/// # Errors
///
/// I/O errors, and [`DvdError::Unsupported`] when a unit cannot be read.
pub fn demux_h264_for_bd(
    path: &Path,
    cache_dir: &Path,
    format: BdVideoFormat,
    progress: &mut dyn FnMut(f32),
) -> Result<Option<Passthrough>, DvdError> {
    if is_never_as_it_is(path) {
        return Ok(None);
    }
    if crate::demux_mkv::is_matroska(path) {
        let samples = crate::demux_mkv::demux_h264(path, cache_dir, format, progress)?;
        return Ok(samples.map(Passthrough::Samples));
    }
    if crate::demux_mp4::is_mp4(path) {
        let samples = crate::demux_mp4::demux_h264(path, cache_dir, format, progress)?;
        return Ok(samples.map(Passthrough::Samples));
    }
    if !is_container(path) {
        return Ok(None);
    }
    let Some((source, file)) = open(path) else {
        return Ok(None);
    };
    let Some(index) = file.find(Kind::Video, |codec| *codec == Codec::H264) else {
        return Ok(None);
    };
    if !h264_fits(path, &source, &file, index, format) {
        return Ok(None);
    }
    let Some(origin) = video_start_90k(&file) else {
        return Ok(None);
    };

    // M6.367: left in the file; what an earlier version copied into the cache goes.
    let key = format!("{}-{}", audio_cache_key(path)?, format.key());
    for extension in ["h264", "idx", "ok"] {
        let _ = fs::remove_file(crate::cache::file(
            cache_dir,
            &format!("{key}.passthrough.{extension}"),
        ));
    }
    let unsupported =
        |what: String| DvdError::Unsupported(format!("demux {}: {what}", path.display()));
    let frames = disccraft_transcode::coded_frames(&source, &file, index);
    let joints = disccraft_transcode::ts_index::joints(path);
    let Some(recordings) =
        crate::h264_open::opened(&source, &file, index, &frames, &joints, origin, format)
    else {
        return Ok(None);
    };
    let read =
        |frame: usize| crate::h264_open::read_frame(&source, &file, index, frames.get(frame)?);
    let mut units = Vec::with_capacity(frames.len());
    let mut picks = Vec::with_capacity(frames.len());
    let mut made = Vec::new();
    let mut counted = Vec::new();
    let mut starts = Vec::with_capacity(recordings.len());
    for recording in recordings {
        starts.push(units.len());
        for (bytes, unit) in recording.made {
            picks.push((made.len(), 0));
            made.push(bytes);
            units.push(unit);
        }
        let first = units.len();
        for frame in frames.get(recording.own.clone()).unwrap_or_default() {
            let pts = frame
                .pts
                .ok_or_else(|| unsupported("a picture has no time".to_string()))?;
            picks.push((frame.unit, frame.units));
            units.push(disccraft_transcode::hd::AccessUnit {
                offset: 0,
                len: frame.size,
                pts: pts - origin,
                dts: frame.dts.unwrap_or(pts) - origin,
                keyframe: frame.key,
            });
        }
        // M6.781: those counted from the new start are as long as that makes them.
        let Some(shift) = recording.shift else {
            continue;
        };
        // One that cannot (its parameter sets change on the way) is converted.
        let Some(until) = crate::h264_open::count_from_start(
            &shift,
            recording.own.start,
            units.get_mut(first..).unwrap_or_default(),
            progress,
            &read,
        ) else {
            return Ok(None);
        };
        let stream_unit = |frame: usize| {
            frames
                .get(frame)
                .map_or(usize::MAX, |frame: &disccraft_transcode::CodedFrame| {
                    frame.unit
                })
        };
        counted.push(crate::h264_open::Counted {
            units: stream_unit(recording.own.start)..stream_unit(until.min(recording.own.end)),
            shift,
        });
    }
    // M6.1057: each recording is decoded after the one before it, also when its pictures wait for more others.
    for start in starts {
        if crate::h264_open::decoded_in_turn(&mut units, start, format.rate).is_none() {
            return Ok(None);
        }
    }
    mark_open_gops(&mut units, progress, &|unit| match *picks.get(unit)? {
        (at, 0) => made.get(at).cloned(),
        (first, _) => read(frames.partition_point(|frame| frame.unit < first)),
    });
    let mut offset = 0u64;
    for unit in &mut units {
        unit.offset = offset;
        offset += u64::from(unit.len);
    }
    progress(1.0);
    drop(source);
    Ok(Some(Passthrough::Transport(TsUnits {
        path: path.to_path_buf(),
        index: Arc::clone(&file),
        stream: index,
        picks,
        made: Arc::new(made),
        counted: Arc::new(counted),
        units,
    })))
}

/// How far apart (90 kHz) the key pictures of a stream may be before the I pictures between them are looked for: a
/// Blu-ray's GOPs are up to two seconds long.
const KEYS_APART: i64 = 2 * 90_000 + 9_000;

/// M6.772: marks the I pictures that open the GOPs of a camcorder's or a broadcast's stream (a recovery point message:
/// [`disccraft_transcode::h264_sps::opens_a_gop`]) as the key pictures they are: places a player can start at. A
/// transport stream's index knows the IDR pictures only, and such a stream can have but one, at its start: the disc's
/// clip would have had one place to jump to. They are looked for where IDR pictures are far apart; `read` gives a
/// unit's bytes, `progress` is told how far it is.
pub(crate) fn mark_open_gops(
    units: &mut [disccraft_transcode::hd::AccessUnit],
    progress: &mut dyn FnMut(f32),
    read: &dyn Fn(usize) -> Option<Vec<u8>>,
) {
    let total = units.len().max(1);
    for unit in without_keys(units).into_iter().flatten() {
        let opens =
            read(unit).is_some_and(|bytes| disccraft_transcode::h264_sps::opens_a_gop(&bytes));
        if opens && let Some(unit) = units.get_mut(unit) {
            unit.keyframe = true;
        }
        if unit % 256 == 0 {
            progress((unit as f64 / total as f64) as f32);
        }
    }
}

/// The units before the first key picture of `units`, and those between two that are further apart than a Blu-ray's.
pub(crate) fn without_keys(
    units: &[disccraft_transcode::hd::AccessUnit],
) -> Vec<std::ops::Range<usize>> {
    let mut keys: Vec<usize> = (0..units.len())
        .filter(|unit| units.get(*unit).is_some_and(|unit| unit.keyframe))
        .collect();
    keys.push(units.len());
    let before = 0..keys.first().copied().unwrap_or_default();
    let time = |unit: usize| units.get(unit).map(|unit| unit.pts);
    let between = keys
        .array_windows::<2>()
        .filter(|&&[from, to]| {
            time(from)
                .zip(time(to.saturating_sub(1)))
                .is_some_and(|(start, end)| end.saturating_sub(start) > KEYS_APART)
        })
        .map(|&[from, to]| from.saturating_add(1)..to);
    std::iter::once(before).chain(between).collect()
}

/// [`demux_h264_for_bd`] as it was before M6.367, copying the stream into the cache: kept for the tests that
/// compare the two.
#[cfg(test)]
fn copy_h264_for_bd(path: &Path, cache_dir: &Path) -> Result<(PathBuf, PathBuf), DvdError> {
    let (source, file) = open(path).ok_or_else(|| DvdError::Invalid("not a stream".to_string()))?;
    let index = file
        .find(Kind::Video, |codec| *codec == Codec::H264)
        .ok_or_else(|| DvdError::Invalid("no H.264".to_string()))?;
    let stream = file
        .streams
        .get(index)
        .ok_or_else(|| DvdError::Invalid("no H.264".to_string()))?;
    let origin =
        video_start_90k(&file).ok_or_else(|| DvdError::Invalid("no origin".to_string()))?;
    fs::create_dir_all(cache_dir).map_err(|err| crate::io_error(cache_dir, err))?;
    let key = audio_cache_key(path)?;
    let es = crate::cache::file(cache_dir, &format!("{key}.copied.h264"));
    let index_path = crate::cache::file(cache_dir, &format!("{key}.copied.idx"));
    let marker = crate::cache::file(cache_dir, &format!("{key}.copied.ok"));
    let unsupported =
        |what: String| DvdError::Unsupported(format!("demux {}: {what}", path.display()));
    let number = part_number();
    let es_part = crate::cache::file(cache_dir, &format!("{key}.{number}.h264.part"));
    let index_part = crate::cache::file(cache_dir, &format!("{key}.{number}.idx.part"));
    let write = || -> Result<(), DvdError> {
        let created = fs::File::create(&es_part).map_err(|err| crate::io_error(&es_part, err))?;
        let mut writer = std::io::BufWriter::with_capacity(1 << 20, created);
        let mut units = Vec::with_capacity(stream.units.len());
        let mut offset = 0u64;
        for (number, unit) in stream.units.iter().enumerate() {
            let bytes = file
                .read_unit(&source, index, number)
                .map_err(|err| unsupported(err.to_string()))?;
            writer
                .write_all(&bytes)
                .map_err(|err| crate::io_error(&es_part, err))?;
            let pts = unit
                .pts
                .ok_or_else(|| unsupported("a picture has no time".to_string()))?;
            let len = u32::try_from(bytes.len())
                .map_err(|_| unsupported("a picture is too large".to_string()))?;
            units.push(disccraft_transcode::hd::AccessUnit {
                offset,
                len,
                pts: pts - origin,
                dts: unit.dts.unwrap_or(pts) - origin,
                keyframe: unit.key,
            });
            offset += u64::from(len);
        }
        writer
            .flush()
            .map_err(|err| crate::io_error(&es_part, err))?;
        disccraft_transcode::hd::write_h264_index(&index_part, &units)
            .map_err(|err| unsupported(err.to_string()))
    };
    if let Err(err) = write() {
        fs::remove_file(&es_part).unwrap_or(());
        fs::remove_file(&index_part).unwrap_or(());
        return Err(err);
    }
    fs::rename(&es_part, &es).map_err(|err| crate::io_error(&es_part, err))?;
    fs::rename(&index_part, &index_path).map_err(|err| crate::io_error(&index_part, err))?;
    fs::write(&marker, b"ok").map_err(|err| crate::io_error(&marker, err))?;
    Ok((es, index_path))
}

/// How far into an H.264 stream its first sequence parameter set is looked for, in units: more than three seconds at the
/// fastest rate, coded as fields.
const UNITS_TO_A_SEQUENCE: usize = 400;

/// The first unit of the H.264 stream `index` of `file`, from unit `from` on, with a sequence parameter set: its first
/// key picture's.
fn first_sequence_unit(
    source: &ReadSeekSource<fs::File>,
    file: &File,
    index: usize,
    from: usize,
) -> Option<usize> {
    let units = from..file.streams.get(index)?.units.len();
    units.take(UNITS_TO_A_SEQUENCE).find(|unit| {
        file.read_unit(source, index, *unit)
            .is_ok_and(|bytes| disccraft_transcode::h264_sps::first_in_annex_b(&bytes).is_some())
    })
}

/// Whether stream `index` of `file` is H.264 a Blu-ray HD title of `format` can carry as it is.
fn h264_fits(
    path: &Path,
    source: &ReadSeekSource<fs::File>,
    file: &File,
    index: usize,
    format: BdVideoFormat,
) -> bool {
    // M6.772: the frames of a stream coded as fields (camcorders' AVCHD), whose second fields have no time.
    let frames = disccraft_transcode::coded_frames(source, file, index);
    // Profile and level from the first sequence parameter set (M6.781: a recording may start in the middle of a GOP).
    let sps = first_sequence_unit(source, file, index, 0)
        .and_then(|unit| file.read_unit(source, index, unit).ok())
        .and_then(|bytes| disccraft_transcode::h264_sps::first_in_annex_b(&bytes));
    let fits = |head: &[u8]| {
        disccraft_transcode::h264_sps::first_in_annex_b(head)
            .is_some_and(|sps| sps_fits(&sps, format))
    };
    if !sps.is_some_and(|sps| sps_fits(&sps, format))
        || !joints_fit(path, source, file, index, &fits)
    {
        return false;
    }
    let joints = disccraft_transcode::ts_index::joints(path);
    let Some(recordings) = video_start_90k(file).and_then(|origin| {
        crate::h264_open::opened(source, file, index, &frames, &joints, origin, format)
    }) else {
        return false;
    };
    let pictures: usize = recordings
        .iter()
        .map(|recording| recording.made.len().saturating_add(recording.own.len()))
        .sum();
    // Size, rate and average bitrate as the media reader sees them.
    let Ok(probe) = disccraft_transcode::probe_video(path) else {
        return false;
    };
    let bytes: u64 = frames.iter().map(|frame| u64::from(frame.size)).sum();
    // M6.777: with pictures missing (all but a few of a long recording's) it is converted, those before them held.
    let fills_its_time = !disccraft_transcode::has_lost_pictures(path)
        || same_rate(pictures as f64 / probe.seconds, format.rate);
    width_fits(probe.width, format)
        && probe.height == format.height
        && same_rate(probe.fps, format.rate)
        && probe.seconds > 0.0
        && fills_its_time
        && bytes as f64 * 8.0 / probe.seconds <= BD_MAX_VIDEO_BITRATE
}

#[cfg(test)]
mod direct_tests {
    use super::{
        BdVideoFormat, Passthrough, copy_h264_for_bd, demux_h264_for_bd, same_rate, sps_fits,
    };
    use std::path::PathBuf;

    /// M6.737: a file's frame rate is a Blu-ray format's only when it is that rate: 24 is not 23.976, 30 not 29.97,
    /// 60 not 59.94 (they are 0.1 % apart), and 25 not 24; a rate written rounded is still its format's.
    #[test]
    fn a_rate_a_tenth_of_a_percent_off_is_another_rate() {
        assert!(!same_rate(24.0, (24000, 1001)));
        assert!(!same_rate(24000.0 / 1001.0, (24, 1)));
        assert!(!same_rate(30.0, (30000, 1001)));
        assert!(!same_rate(60.0, (60000, 1001)));
        assert!(!same_rate(60000.0 / 1001.0, (60, 1)));
        assert!(!same_rate(25.0, (24, 1)));
        assert!(same_rate(24000.0 / 1001.0, (24000, 1001)));
        assert!(same_rate(23.98, (24000, 1001)));
        assert!(same_rate(29.97, (30000, 1001)));
        assert!(same_rate(59.94, (60000, 1001)));
        assert!(same_rate(24.0, (24, 1)));
        assert!(same_rate(25.0, (25, 1)));
    }

    /// M6.737: 1080p H.264 at 24 frames a second, made by ffmpeg (the oracle) in a transport stream, a Matroska
    /// and an MP4 file, goes on a 1080p24 Blu-ray as it is and not on a 1080p23.976 one (it did: 0.1 % off was
    /// within 0.5 %), and 23.976's the reverse.
    #[test]
    fn h264_of_24_frames_a_second_is_not_taken_for_23_976() {
        #![allow(clippy::unwrap_used)]
        use disccraft_project::BdVideo;
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("skipped: ffmpeg not found");
            return;
        };
        let dir = disccraft_test_support::TempDir::new("bd-rate").unwrap();
        let p24 = BdVideoFormat::of_video(BdVideo::Hd1080p24).unwrap();
        let p23 = BdVideoFormat::of_video(BdVideo::Hd1080p23).unwrap();
        for (rate, name) in [("24", "24"), ("24000/1001", "23")] {
            for extension in ["m2ts", "mkv", "mp4"] {
                let path = dir.join(format!("{name}.{extension}"));
                let made = std::process::Command::new(&ffmpeg)
                    .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
                    .arg(format!("testsrc2=s=1920x1080:r={rate}:d=1"))
                    .args([
                        "-c:v",
                        "libx264",
                        "-preset",
                        "veryfast",
                        "-profile:v",
                        "high",
                    ])
                    .args(["-level:v", "4.1", "-pix_fmt", "yuv420p", "-g", "24"])
                    .arg(&path)
                    .status()
                    .unwrap();
                if !made.success() {
                    eprintln!("skipped: ffmpeg could not make {}", path.display());
                    return;
                }
                let (right, wrong) = if name == "24" { (p24, p23) } else { (p23, p24) };
                assert!(super::h264_fits_bd(&path, right), "{name}.{extension}");
                assert!(!super::h264_fits_bd(&path, wrong), "{name}.{extension}");
            }
        }
    }

    /// M6.556: H.264 goes on a Blu-ray as it is only in the disc's colours: a full-range stream, or an HD one that
    /// says the BT.601 matrix, is converted; BT.709 and an unsaid matrix go as they are (the sequence parameter set
    /// of a full-range BT.601 1080p stream from libx264, and the same with its colours changed).
    #[test]
    fn only_streams_in_the_discs_colours_go_as_they_are() -> Result<(), Box<dyn std::error::Error>>
    {
        use disccraft_transcode::h264_sps::{Sps, parse};
        let bytes = [
            0x64, 0x00, 0x29, 0xac, 0xd9, 0x40, 0x78, 0x02, 0x27, 0xe5, 0xc0, 0x5b, 0x81, 0x01,
            0x03, 0x20, 0x00, 0x00, 0x7d, 0x20, 0x00, 0x17, 0x70, 0x01, 0xe3, 0x06, 0x32, 0xc0,
        ];
        let sps = parse(&bytes).ok_or("no sps")?;
        let format =
            BdVideoFormat::of_video(disccraft_project::BdVideo::Hd1080p23).ok_or("no format")?;
        let with = |full_range, matrix| Sps {
            full_range,
            matrix,
            ..sps
        };
        assert!(!sps_fits(&sps, format));
        assert!(!sps_fits(&with(true, Some(1)), format));
        assert!(!sps_fits(&with(false, Some(6)), format));
        assert!(!sps_fits(&with(false, Some(9)), format));
        assert!(sps_fits(&with(false, Some(1)), format));
        assert!(sps_fits(&with(false, Some(2)), format));
        assert!(sps_fits(&with(false, None), format));
        Ok(())
    }

    /// M6.772: in a stream whose IDR pictures are far apart (here: one, at the start), the I pictures that open its
    /// GOPs are found and marked; one whose IDR pictures are near each other is not read.
    #[test]
    fn open_gops_are_found_where_idr_pictures_are_far_apart() {
        use disccraft_transcode::hd::AccessUnit;
        let stream = |idr_every: usize| -> Vec<AccessUnit> {
            (0..150_usize)
                .map(|at| AccessUnit {
                    offset: 0,
                    len: 1,
                    pts: at as i64 * 3600,
                    dts: at as i64 * 3600,
                    keyframe: at % idr_every == 0,
                })
                .collect()
        };
        let reads = std::cell::Cell::new(0);
        // Every twelfth picture is an I picture with its parameter set, the others P pictures.
        let read = |unit: usize| {
            reads.set(reads.get() + 1);
            Some(if unit.is_multiple_of(12) {
                vec![0, 0, 1, 0x67, 100, 0, 0, 1, 0x41, 0b1000_1000]
            } else {
                vec![0, 0, 1, 0x41, 0b1001_1000]
            })
        };
        let keys = |units: &[AccessUnit]| -> Vec<usize> {
            (0..units.len())
                .filter(|unit| units.get(*unit).is_some_and(|unit| unit.keyframe))
                .collect()
        };
        let mut units = stream(1000);
        super::mark_open_gops(&mut units, &mut |_| {}, &read);
        assert_eq!(keys(&units), (0..150).step_by(12).collect::<Vec<_>>());
        assert_eq!(reads.get(), 149);
        reads.set(0);
        let mut units = stream(25);
        super::mark_open_gops(&mut units, &mut |_| {}, &read);
        assert_eq!(keys(&units), (0..150).step_by(25).collect::<Vec<_>>());
        assert_eq!(reads.get(), 0);
        super::mark_open_gops(&mut [], &mut |_| {}, &read);
    }

    /// M6.367: H.264 left in its transport stream gives, unit for unit, the access units and bytes that the copy
    /// into the cache had; a trimmed part reads its own units.
    #[test]
    fn units_read_from_the_stream_are_the_copied_ones() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/fixtures/h264_1080i_tones.m2ts");
        if !fixture.is_file() {
            eprintln!("h264_1080i_tones.m2ts fixture not found; skipping");
            return Ok(());
        }
        let dir = std::env::temp_dir().join(format!("disccraft-ts-direct-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let format =
            BdVideoFormat::of_video(disccraft_project::BdVideo::Hd1080i59).ok_or("no format")?;
        let Some(Passthrough::Transport(ts)) =
            demux_h264_for_bd(&fixture, &dir, format, &mut |_| {})?
        else {
            return Err("not left in the transport stream".into());
        };
        // Nothing of the video was written to the cache.
        let written = std::fs::read_dir(&dir).map_or(0, |entries| entries.count());
        assert_eq!(written, 0);
        let (es, index) = copy_h264_for_bd(&fixture, &dir)?;
        let copied = disccraft_transcode::hd::read_h264_index(&index)?;
        assert_eq!(ts.units(), copied.as_slice());
        assert!(copied.len() >= 60, "{}", copied.len());
        let data = std::fs::read(&es)?;
        let mut file = std::fs::File::open(&fixture)?;
        let bytes_of = |unit: &disccraft_transcode::hd::AccessUnit| {
            let start = usize::try_from(unit.offset).unwrap_or(usize::MAX);
            data.get(start..start.saturating_add(unit.len as usize))
                .map(<[u8]>::to_vec)
        };
        for (number, unit) in copied.iter().enumerate() {
            assert_eq!(
                Some(ts.read(&mut file, number)?),
                bytes_of(unit),
                "{number}"
            );
        }
        let (second, third) = (
            copied.get(2).cloned().ok_or("short")?,
            copied.get(3).cloned().ok_or("short")?,
        );
        let units = vec![second, third.clone()];
        let part = ts.keep(crate::h264_cut::Part {
            indices: vec![2, 3],
            units: units.clone(),
            made: Vec::new(),
            counted: None,
        });
        assert_eq!(Some(part.read(&mut file, 1)?), bytes_of(&third));
        assert!(part.read(&mut file, 2).is_err());
        // M6.782: the first of them made anew.
        let mut units = units;
        units.first_mut().ok_or("short")?.len = 3;
        let part = ts.keep(crate::h264_cut::Part {
            indices: vec![2, 3],
            units,
            made: vec![(0, vec![1, 2, 3])],
            counted: None,
        });
        assert_eq!(part.read(&mut file, 0)?, [1, 2, 3]);
        assert_eq!(Some(part.read(&mut file, 1)?), bytes_of(&third));
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{AC3_FRAME_90K, AGREEING, in_time};

    /// M6.1072: the Dolby Digital that comes with Dolby TrueHD goes on the disc frame by frame: on a PID of its own behind
    /// it, and (as a Blu-ray has it) on the same one; at 640 kbit/s on a Blu-ray only.
    #[test]
    fn the_dolby_digital_of_a_truehd_film_is_not_converted()
    -> Result<(), Box<dyn std::error::Error>> {
        use super::{inside_plan, inside_to_cache, open, probe, starts_with_ac3};
        use disccraft_project::{DiscKind, VideoStandard};
        use disccraft_test_support::m2ts::{Pes, m2ts};
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("ffmpeg not found; skipping");
            return Ok(());
        };
        let dir = disccraft_test_support::TempDir::new("dvd-true-hd")?;
        for kbps in [448_u32, 640] {
            let two = dir.join(format!("two{kbps}.ts"));
            let arguments = "-f lavfi -i testsrc2=s=320x240:r=25:d=2 -f lavfi -i sine=d=2:r=48000 -map 0 -map 1 -map 1 \
                -c:v mpeg2video -bf 0 -ac 6 -c:a:0 truehd -strict -2 -c:a:1 ac3";
            let made = std::process::Command::new(&ffmpeg)
                .args(["-v", "error", "-nostdin", "-y"])
                .args(arguments.split_whitespace())
                .args(["-b:a:1", &format!("{kbps}k")])
                .arg(&two)
                .status()?;
            assert!(made.success());
            let (source, file) = open(&two).ok_or("not opened")?;
            let packets = |stream: usize, pid: u16| -> Vec<Pes> {
                let units = file
                    .streams
                    .get(stream)
                    .map_or(0, |stream| stream.units.len());
                let pts = |unit: usize| file.streams.get(stream)?.units.get(unit)?.pts;
                let pes = |unit: usize| Pes {
                    pid,
                    stream_id: if stream == 0 { 0xE0 } else { 0xBD },
                    extension: None,
                    pts: pts(unit).and_then(|pts| u64::try_from(pts).ok()),
                    payload: file.read_unit(&source, stream, unit).unwrap_or_default(),
                };
                (0..units).map(pes).collect()
            };
            let of_sound: Vec<u8> = packets(2, 0)
                .into_iter()
                .flat_map(|pes| pes.payload)
                .collect();
            for pid in [0x1100, 0x1101] {
                let mut all = [packets(0, 0x1011), packets(1, 0x1100), packets(2, pid)].concat();
                all.sort_by_key(|pes| pes.pts);
                let types = [(0x1011, 0x02), (0x1100, 0x83), (0x1101, 0x81)];
                let count = if pid == 0x1100 { 2 } else { 3 };
                let film = dir.join(format!("film{kbps}-{pid:x}.m2ts"));
                std::fs::write(&film, m2ts(types.get(..count).unwrap_or_default(), &all))?;
                assert_eq!(starts_with_ac3(&film), pid == 0x1101);
                for kind in [DiscKind::Dvd, DiscKind::BluRay] {
                    let fits = kbps == 448 || kind == DiscKind::BluRay;
                    let own = probe(&film, VideoStandard::Ntsc, kind).and_then(|probe| probe.ac3);
                    let inside = inside_plan(&film, kind);
                    let cached = inside_to_cache(&film, &dir.join("cache"), kind)?;
                    let (plan, other) = match pid {
                        0x1100 => (inside, own),
                        _ => (own, inside),
                    };
                    let what = format!("{kbps} kbit/s on {pid:x}, {kind:?}");
                    assert!(other.is_none(), "{what}");
                    let told = plan.map(|plan| (plan.rate, plan.bytes, plan.delay));
                    let whole = (kbps * 1000, of_sound.len() as u64, 0);
                    assert_eq!(told, fits.then_some(whole), "{what}");
                    assert_eq!(cached.is_some(), fits && pid == 0x1100, "{what}");
                    if let Some(cached) = cached {
                        assert!(std::fs::read(cached)? == of_sound, "{what}");
                    }
                }
            }
        }
        Ok(())
    }

    /// M6.776: one frame after the other plays each at its time, over the joints of recordings and lost packets.
    #[test]
    fn ac3_frames_stay_at_their_times() {
        let in_time = |starts: &[i64]| in_time(starts, AGREEING);
        let units = |units: &[usize]| Some(units.iter().copied().map(Some).collect::<Vec<_>>());
        let at = |frames: &[f64]| -> Vec<i64> {
            frames
                .iter()
                .map(|frame| 777 + (frame * AC3_FRAME_90K as f64) as i64)
                .collect()
        };
        assert_eq!(in_time(&at(&[0.0, 1.0, 2.0, 3.0])), units(&[0, 1, 2, 3]));
        assert_eq!(in_time(&[]), Some(vec![]));
        // The next recording's sound starts while the last frame of the one before still plays.
        assert_eq!(
            in_time(&at(&[0.0, 1.0, 1.3, 2.3, 3.3])),
            units(&[0, 1, 3, 4])
        );
        // Or a little later, which leaves it less than half a frame early.
        assert_eq!(in_time(&at(&[0.0, 1.0, 2.4, 3.4])), units(&[0, 1, 2, 3]));
        // Two frames lost: the one before them is played again. A long gap is silent (M6.1104), up to an hour.
        assert_eq!(
            in_time(&at(&[0.0, 1.0, 4.0, 5.0])),
            units(&[0, 1, 1, 1, 2, 3])
        );
        assert_eq!(
            in_time(&at(&[0.0, 1.0, 6.0, 7.0])),
            Some([&[Some(0), Some(1)][..], &[None; 4], &[Some(2), Some(3)]].concat())
        );
        let paused = |frames: f64| in_time(&at(&[0.0, 1.0 + frames])).map(|kept| kept.len());
        assert_eq!(paused(112_500.0), Some(112_502));
        assert_eq!(paused(112_501.0), None);
        assert_eq!(in_time(&[0, i64::MAX]), None);
        // Many joints, each 0.3 of a frame later than the sound before it ends: never half a frame off.
        let starts = at(&(0..400)
            .map(|frame| f64::from(frame) + f64::from(frame / 10) * 0.3)
            .collect::<Vec<_>>());
        let kept = in_time(&starts).unwrap_or_default();
        assert!(kept.len() > 400);
        for (played, unit) in kept.iter().enumerate() {
            let late = starts[unit.unwrap_or(0)] - 777 - played as i64 * AC3_FRAME_90K;
            let again = played > 0 && kept.get(played - 1) == Some(unit);
            assert!(
                again || late.abs() <= AC3_FRAME_90K / 2 + 1,
                "{played}: {late}"
            );
        }
    }

    /// Times of `count` AC-3 frames whose sound has no gap, as ffmpeg writes them in an MPEG-1 program stream (measured):
    /// a few frames go without one, the others are up to 60 ms off, some early, some late. `clock`: how many ticks are
    /// counted for a million of the sound.
    fn wavering(count: usize, clock: i64) -> Vec<i64> {
        // Milliseconds off; none: counted on from the frame before.
        const OFF: [Option<i64>; 48] = {
            let (n, a, b, c, d, e) = (None, Some(0), Some(-16), Some(8), Some(32), Some(-8));
            let (f, g, h, i, j, k) = (
                Some(16),
                Some(-24),
                Some(-32),
                Some(24),
                Some(40),
                Some(-48),
            );
            [
                a, n, n, b, c, n, n, b, c, n, d, n, c, e, n, n, f, e, n, g, n, a, f, n, a, n, b, n,
                h, n, b, n, c, i, n, c, j, n, k, n, c, d, n, n, g, i, n, n,
            ]
        };
        let mut times: Vec<i64> = Vec::with_capacity(count);
        for frame in 0..count {
            let on_time = 777 + frame as i64 * AC3_FRAME_90K * (1_000_000 + clock) / 1_000_000;
            let time = match OFF[frame % OFF.len()] {
                Some(off) => on_time + off * 90,
                None => times[frame - 1] + AC3_FRAME_90K,
            };
            times.push(time);
        }
        times
    }

    /// M6.826: sound that has no gap is left whole though its times waver, and where frames are really lost, as many are
    /// put back.
    #[test]
    fn times_that_waver_leave_the_sound_whole() {
        for frames in (190..240).chain([112_500]) {
            let starts = wavering(frames, 0);
            let kept = in_time(&starts, AGREEING).unwrap_or_default();
            assert_eq!(kept, (0..frames).map(Some).collect::<Vec<_>>(), "{frames}");
            // What it did before, which names the files it is made again for.
            assert_ne!(in_time(&starts, 1), Some(kept), "{frames}");
        }
        for lost in 1..=3 {
            let starts: Vec<i64> = wavering(3000, 0)
                .into_iter()
                .enumerate()
                .filter(|(frame, _)| !(1000..1000 + lost).contains(frame))
                .map(|(_, time)| time)
                .collect();
            let kept = in_time(&starts, AGREEING).unwrap_or_default();
            // A single frame may be too little to tell from the waver; of more at most one is still missing.
            assert!(
                kept.len() + 1 >= 3000 && kept.len() <= 3000,
                "{lost}: {}",
                kept.len()
            );
            assert!(lost == 1 || kept.len() > starts.len(), "{lost}");
            let whole: Vec<_> = (0..990).map(Some).collect();
            assert_eq!(kept.get(..990), Some(&whole[..]));
        }
    }

    /// M6.826: an hour of sound whose clock is 0.01 % off the picture's stays with it, wavering or not: put right once for
    /// each frame it has run away, never to and fro.
    #[test]
    fn an_hour_of_sound_does_not_run_away() {
        for clock in [100, -100] {
            let steady: Vec<i64> = (0..112_500)
                .map(|frame| 777 + frame * AC3_FRAME_90K * (1_000_000 + clock) / 1_000_000)
                .collect();
            for (starts, most) in [(steady.clone(), 16), (wavering(112_500, clock), 50)] {
                let kept = in_time(&starts, AGREEING).unwrap_or_default();
                let kept: Vec<usize> = kept.into_iter().flatten().collect();
                // (The wavering one's eleventh is not told yet: 11.25 frames in the hour.)
                let steps = kept.array_windows::<2>();
                let steps = steps.filter(|[one, next]| one + 1 != *next).count();
                assert!((10..=11).contains(&steps), "{clock}: {steps}");
                assert_eq!(kept.len().abs_diff(112_500), steps, "{clock}");
                for (played, unit) in kept.iter().enumerate() {
                    let late = (steady[*unit] - 777 - played as i64 * AC3_FRAME_90K).abs();
                    // (The one played again is early by as much as it is late the second time.)
                    assert!(
                        late <= most * 90 + AC3_FRAME_90K / 90,
                        "{clock}: {played}: {late}"
                    );
                }
            }
        }
    }
}
