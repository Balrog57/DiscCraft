//! Prepare DVD title media by choosing passthrough or cached transcodes.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use disccraft_project::{
    AssetId, AssetKind, BdVideo, Capacity, ClipTrim, DiscKind, Project, Slideshow, Tick, Timeline,
    TimelineId, VideoStandard,
};
use disccraft_transcode::slideshow::{
    Motion, SlideFit, SlideInput, SlideTransition, Transition, render_slideshow,
    render_slideshow_audio, render_slideshow_hd,
};
use disccraft_transcode::{
    Answers, BluRayFlac, OneLook, Standard, TranscodeOptions, probe_seconds,
};

use crate::DvdError;
use crate::dts_track::DtsTrack;
use disccraft_psmux::mux::{packed_lpcm_rate, packed_mpeg_rate, video_room};

mod as_it_is;
mod extras;
use extras::Extras;
pub(crate) use extras::subtitle_packs;
mod gops;
pub(crate) use gops::file_gops;
#[cfg(test)]
pub(crate) use gops::read_through;
pub use gops::{BdLongGop, LongGop, bd_long_gops, long_gop_cuts};
mod hd_budget;
mod joins;
pub use hd_budget::{HdBudget, hd_budget, hd_default_kbps, hd_menu_kbps};
mod over_room;
pub use over_room::{ClipOverRoom, OverRoom, clips_over_room, title_room_kbps};

/// LPCM stereo bitrate (a WAV audio track, used as it is).
pub(crate) const LPCM_STEREO_BITRATE: u32 = 1_536_000;
/// The bitrate of transcoded audio: AC-3 stereo at 192 kbit/s (Dolby Digital, as Encore transcodes a soundtrack).
pub(crate) const AC3_STEREO_BITRATE: u32 = disccraft_ac3enc::STEREO_KBPS * 1000;
/// The bitrate of transcoded 5.1 audio (M6.725): AC-3 3/2 + LFE at 448 kbit/s, a DVD's most.
pub(crate) const AC3_FIVE_ONE_BITRATE: u32 = disccraft_ac3enc::FIVE_ONE_KBPS * 1000;
/// The version of the AC-3 soundtracks in the cache (made from the cached WAVs). A new one whenever the encoder
/// makes other sound, so a project built before is encoded again from its WAVs (quick: the WAVs stay): `ac3-2` is
/// M9.124's encoder.
const AC3_CACHE_VERSION: &str = "ac3-2";
/// The versions before [`AC3_CACHE_VERSION`]: their soundtracks go when the new one is made.
const OLD_AC3_CACHE_VERSIONS: [&str; 1] = ["ac3-1"];

/// Maximum video bitrate accepted by the program stream muxer.
pub(crate) const MAX_MUX_VIDEO_BITRATE: u32 = 9_800_000;

const MIN_VIDEO_BITRATE: u32 = 2_000_000;
/// The lowest bit rate that the titles' videos are given to fit the disc.
const LOWEST_FITTED: f64 = 1_000_000.0;
/// The part of a disc that [`capacity_bits`] keeps free for what multiplexing adds.
const RESERVE: f64 = 0.04;
const MAX_LPCM_AUDIO_BITRATE: u32 = 5 * LPCM_STEREO_BITRATE;
/// What a Blu-ray's transport stream carries of its elementary streams, bits a second: its 48 Mbit/s less the
/// packets' overhead (M6.347).
pub(crate) const BD_STREAMS_BITRATE: u32 = 46_000_000;

const HEAD_BYTES: usize = 65_536;
const SEQUENCE_HEADER_BYTES: usize = 11;
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
const CACHE_VERSION: &str = "disccraft-mpeg2venc-2";
const SLIDE_RENDER_VERSION: &str = "slides-4";
const TICKS_PER_SECOND: i64 = 254_016_000_000;

/// Bitrate budget for transcoded titles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Budget {
    /// Target video bitrate in bits per second.
    pub(crate) video_bitrate: u32,
    /// Maximum video bitrate in bits per second.
    pub(crate) max_bitrate: u32,
    /// The most a video's own average rate (M6.251) is taken for: `max_bitrate`, or less ([`Budget::with_peaks`]).
    pub(crate) max_average: u32,
    /// 16:9 anamorphic output (from the project settings).
    pub(crate) wide: bool,
    /// Largest audio bitrate among transcoded titles.
    pub(crate) audio_bitrate: u32,
    /// M6.1036: where clips meet, the pictures that cannot be sent in time are made smaller ([`joins`]).
    pub(crate) mended: bool,
}

impl Budget {
    /// This one, with the highest rate at `percent` of it, and the average one below that: at the highest rate all along,
    /// the encoder fills its buffer with the first pictures, which is what cannot be sent where clips meet.
    pub(crate) fn with_peaks(&self, percent: u32) -> Self {
        let max_bitrate = (self.max_bitrate / 100).saturating_mul(percent);
        let max_average = max_bitrate / 100 * 95;
        Self {
            max_bitrate,
            max_average,
            video_bitrate: self.video_bitrate.min(max_average),
            ..*self
        }
    }

    /// What `timeline`'s video is converted with, one after the other, when it cannot be sent beside its sound: first as it
    /// was but for the pictures where clips meet (M6.1036); then with the highest rate that the packs of the sound leave,
    /// where that is less (M6.1037: the packs of some PCM are far from full); then with lower peaks.
    pub(crate) fn after_late(&self, project: &Project, timeline: &Timeline) -> Vec<Self> {
        /// How much of the usual maximum bit rate it is then.
        const LOWER_PEAKS: [u32; 2] = [85, 70];
        let mended = Self {
            mended: true,
            ..*self
        };
        // (Less by half a percent is not what made it late. Whether the sound leaves too little for any video, only the
        // disc can tell: of a still picture it is enough.)
        let less = MIN_VIDEO_BITRATE..self.max_bitrate / 1000 * 995;
        let room = video_room_beside(project, timeline).filter(|room| less.contains(room));
        // (A little less again, for what is in whole packs on the disc and not here.)
        let room = room.map(|room| room / 100 * 99);
        let within = room.map(|room| Self {
            max_bitrate: room,
            max_average: self.max_average.min(room),
            video_bitrate: self.video_bitrate.min(room),
            ..mended
        });
        let lower = LOWER_PEAKS.map(|percent| mended.with_peaks(percent));
        let lower = lower
            .into_iter()
            .filter(|lower| room.is_none_or(|room| lower.max_bitrate < room));
        let joined = is_joined(timeline).then_some(mended);
        joined.into_iter().chain(within).chain(lower).collect()
    }
}

/// The highest bit rate the video of a DVD's `timeline` can have all along beside its sound (M6.1037). `None` when that
/// sound cannot be read.
fn video_room_beside(project: &Project, timeline: &Timeline) -> Option<u32> {
    let sound = title_sound(project, timeline, f64::INFINITY).ok()?;
    Some(video_room(sound.packed))
}

/// The DVD's timelines with video to convert whose sound leaves that hardly anything, and what (M6.1037): beside PCM of
/// seven or eight channels, only one frame of which goes in a pack, 200 kbit/s.
#[must_use]
pub fn rooms_too_small(project: &Project) -> Vec<(TimelineId, u32)> {
    if project.settings.kind != DiscKind::Dvd {
        return Vec::new();
    }
    let timelines = project.timelines.values();
    let converted = timelines.filter(|timeline| converts_video(project, timeline));
    let rooms = converted.filter_map(|timeline| {
        let room = video_room_beside(project, timeline)?;
        Some((timeline.id, room))
    });
    rooms
        .filter(|(_, room)| *room < MIN_VIDEO_BITRATE)
        .collect()
}

/// Whether some of `timeline`'s video is converted.
pub(crate) fn converts_video(project: &Project, timeline: &Timeline) -> bool {
    let alternatives = timeline.parental_chapters.iter();
    timeline
        .videos()
        .into_iter()
        .chain(alternatives.map(|chapter| chapter.alternative))
        .any(|video| asset_path(project, video).is_ok_and(|path| !passes_through(project, &path)))
}

/// One prepared audio track for muxing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PreparedAudio {
    /// AC-3 elementary stream passed through.
    Ac3(PathBuf),
    /// DTS elementary stream passed through.
    Dts(PathBuf),
    /// DTS core frames taken out of their files ([`crate::dts_track`]), the first starting `delay` (27 MHz) after the
    /// title's first picture.
    DelayedDts { path: PathBuf, delay: i64 },
    /// MPEG-1 Layer II elementary stream passed through (a PAL DVD).
    Mp2(PathBuf),
    /// AC-3 demuxed from a program or transport stream, starting `delay` (27 MHz) after the title's first picture
    /// as it did there.
    DelayedAc3 { path: PathBuf, delay: i64 },
    /// LPCM WAV stream passed through or transcoded.
    Wav(PathBuf),
}

/// Prepared video and optional audio paths for one title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreparedTitle {
    /// Path to the video elementary stream used for muxing.
    pub(crate) video_path: PathBuf,
    /// Optional path to transcoded LPCM audio.
    pub(crate) transcoded_audio: Option<PathBuf>,
    /// Whether the title was transcoded rather than passed through.
    pub(crate) transcoded: bool,
    /// How long after the first picture `transcoded_audio` starts (27 MHz): an AC-3 demuxed as it is keeps the delay
    /// it had in its program stream.
    pub(crate) soundtrack_delay: i64,
    /// Prepared explicit audio tracks, in timeline order.
    pub(crate) audio_tracks: Vec<PreparedAudio>,
}

/// Internal scan result used to allocate bitrate.
#[derive(Default)]
struct Scan {
    passthrough_bits: u64,
    transcode_seconds: f64,
    audio_bits: f64,
    transcode_count: usize,
    largest_audio_bitrate: u32,
    /// What the packs of a DVD's sound leave empty (M6.1037).
    empty_bits: f64,
}

/// Internal classification of an audio asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AudioKind {
    Ac3,
    Dts,
    Wav,
    Transcode,
}

/// Return whether a video asset can be passed through unchanged: an MPEG-2 video elementary stream (`.m2v` /
/// `.mpv`) or the video of an MPEG-2 program stream (`.mpg`, `.vob` and the like, whatever the name) whose sequence
/// header fits the disc. Such a video is repackaged, not encoded again. M6.770: it must start as a title does, with a
/// closed GOP or (M6.771) an open one that is closed for the disc ([`crate::open_start`]); one cut out of a longer
/// recording in the middle of a GOP is encoded.
pub(crate) fn is_passthrough(path: &Path, standard: VideoStandard) -> bool {
    static KNOWN: Answers<bool, bool> = Answers::new();
    let look = || {
        let data = read_head(path)?;
        if disccraft_psmux::demux::is_program_stream(&data) {
            return Some(program_stream_fits(path, standard));
        }
        Some(
            has_passthrough_extension(path)
                && first_sequence_header_matches(&data, standard)
                && crate::open_start::starts_a_title(path, &data),
        )
    };
    KNOWN.of(path, is_ntsc(standard), look).unwrap_or(false)
}

/// The TV standard as the answers about a file are kept by.
fn is_ntsc(standard: VideoStandard) -> bool {
    standard == VideoStandard::Ntsc
}

/// Whether the file at `path` is an MPEG-2 program stream (a `.mpg` / `.vob`): video and sound packed together.
pub(crate) fn is_program_stream_file(path: &Path) -> bool {
    static KNOWN: Answers<(), bool> = Answers::new();
    let look = || Some(disccraft_psmux::demux::is_program_stream(&read_head(path)?));
    KNOWN.of(path, (), look).unwrap_or(false)
}

/// Whether the program stream at `path` carries video that goes on a disc of `standard` as it is: the sequence
/// header of the start of its video is looked at, as for an elementary stream.
fn program_stream_fits(path: &Path, standard: VideoStandard) -> bool {
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut head = Vec::new();
    let limit = u64::try_from(HEAD_BYTES).unwrap_or(u64::MAX);
    disccraft_psmux::demux::demux(&mut file, Some(&mut head), None, Some(limit)).is_ok()
        && first_sequence_header_matches(&head, standard)
        && crate::open_start::starts_a_title(path, &head)
        // M6.783: what follows such a start is taken by the index, which knows where a recording ends.
        && !disccraft_transcode::ts_index::is_in_pieces(path)
        && !crate::demux::is_evened(path)
}

/// The video elementary stream and the AC-3 sound (when it has any) of the program stream at `path`, taken out
/// once into the cache: the video goes on the disc as it is (repackaged, not encoded again), and so does the
/// sound. `None` for the sound when the stream has no AC-3.
fn demuxed_streams(path: &Path, cache_dir: &Path) -> Result<(PathBuf, Option<PathBuf>), DvdError> {
    let metadata =
        disccraft_transcode::document_metadata(path).map_err(|err| crate::io_error(path, err))?;
    let (secs, nanos) = modified_time(&metadata)?;
    let mut seed = fnv1a64(absolute_path_string(path).as_bytes(), FNV_OFFSET);
    seed = fnv1a64(metadata.len().to_string().as_bytes(), seed);
    seed = fnv1a64(secs.to_string().as_bytes(), seed);
    seed = fnv1a64(nanos.to_string().as_bytes(), seed);
    seed = fnv1a64(b"demux", seed);
    // M6.771: the first GOP closed (one taken out before was not, and stopped the build).
    if crate::open_start::is_closed_for_disc(path) {
        seed = fnv1a64(b"closed", seed);
    }
    seed = fnv1a64(CACHE_VERSION.as_bytes(), seed);
    let video = crate::cache::file(cache_dir, &format!("{seed:016x}.demux.m2v"));
    let sound = crate::cache::file(cache_dir, &format!("{seed:016x}.demux.ac3"));
    let marker = crate::cache::file(cache_dir, &format!("{seed:016x}.demux.ok"));
    if !(marker.is_file() && video.is_file()) {
        fs::create_dir_all(cache_dir).map_err(|err| crate::io_error(cache_dir, err))?;
        let number = part_number();
        let video_part =
            crate::cache::file(cache_dir, &format!("{seed:016x}.demux.{number}.m2v.part"));
        let sound_part =
            crate::cache::file(cache_dir, &format!("{seed:016x}.demux.{number}.ac3.part"));
        let taken = (|| -> Result<disccraft_psmux::demux::Demuxed, DvdError> {
            use std::io::Write;
            let input = fs::File::open(path).map_err(|err| crate::io_error(path, err))?;
            let mut input = std::io::BufReader::with_capacity(1 << 20, input);
            let create = |part: &Path| {
                fs::File::create(part)
                    .map(|file| std::io::BufWriter::with_capacity(1 << 20, file))
                    .map_err(|err| crate::io_error(part, err))
            };
            let (mut video_out, mut sound_out) = (create(&video_part)?, create(&sound_part)?);
            let found = disccraft_psmux::demux::demux(
                &mut input,
                Some(&mut video_out),
                Some(&mut sound_out),
                None,
            )
            .map_err(|err| crate::io_error(path, err))?;
            video_out
                .flush()
                .map_err(|err| crate::io_error(&video_part, err))?;
            sound_out
                .flush()
                .map_err(|err| crate::io_error(&sound_part, err))?;
            drop((video_out, sound_out));
            crate::open_start::close_in_place(&video_part)?;
            Ok(found)
        })();
        let found = match taken {
            Ok(found) if found.video_bytes > 0 => found,
            other => {
                let _ = fs::remove_file(&video_part);
                let _ = fs::remove_file(&sound_part);
                return Err(other.err().unwrap_or_else(|| {
                    DvdError::Unsupported(format!(
                        "{}: no video in the program stream",
                        path.display()
                    ))
                }));
            }
        };
        fs::rename(&video_part, &video).map_err(|err| crate::io_error(&video, err))?;
        if found.ac3_bytes > 0 {
            fs::rename(&sound_part, &sound).map_err(|err| crate::io_error(&sound, err))?;
        } else {
            let _ = fs::remove_file(&sound_part);
            let _ = fs::remove_file(&sound);
        }
        fs::write(&marker, b"ok").map_err(|err| crate::io_error(&marker, err))?;
    }
    Ok((video.clone(), sound.is_file().then_some(sound)))
}

/// The file whose bytes are the video elementary stream of a video that goes on the disc as it is: the file itself
/// (M6.771: a copy in the cache when its first GOP is an open one, closed there), or for a program or transport stream
/// its video taken out into the cache. M6.590: a transport stream (a Blu-ray's
/// `.m2ts` clip, imported trimmed to its play item) was given back as it was, and a timeline of trimmed or joined
/// clips took its packets for the video ("stream must start with sequence header").
fn passthrough_video(
    path: &Path,
    standard: VideoStandard,
    cache_dir: &Path,
) -> Result<PathBuf, DvdError> {
    // M6.780: a program stream that starts in the middle of a GOP is taken out by its index, which makes its start
    // (a Video CD's MPEG-1 has none).
    let by_index = || container_video(path, standard).is_some();
    if is_program_stream_file(path) && (program_stream_fits(path, standard) || !by_index()) {
        Ok(demuxed_streams(path, cache_dir)?.0)
    } else if by_index() {
        crate::demux::demux_to_cache(path, cache_dir, crate::demux::Part::Video, None)
    } else if crate::open_start::is_closed_for_disc(path) {
        crate::open_start::closed_copy(path, cache_dir)
    } else {
        Ok(path.to_path_buf())
    }
}

/// The source's own sound as AC-3, for a title whose video is not transcoded with its sound: a program stream's
/// AC-3 as it is, any other sound decoded and encoded (kept in the cache). `None` when the video has no sound.
fn own_sound(input: &Path, cache_dir: &Path) -> Result<Option<PathBuf>, DvdError> {
    if is_program_stream_file(input)
        && !crate::demux::starts_with_ac3(input)
        && let (_, Some(sound)) = demuxed_streams(input, cache_dir)?
    {
        return Ok(Some(sound));
    }
    let metadata =
        disccraft_transcode::document_metadata(input).map_err(|err| crate::io_error(input, err))?;
    let (secs, nanos) = modified_time(&metadata)?;
    let mut seed = fnv1a64(absolute_path_string(input).as_bytes(), FNV_OFFSET);
    seed = fnv1a64(metadata.len().to_string().as_bytes(), seed);
    seed = fnv1a64(secs.to_string().as_bytes(), seed);
    seed = fnv1a64(nanos.to_string().as_bytes(), seed);
    seed = fnv1a64(b"own sound", seed);
    seed = fnv1a64(CACHE_VERSION.as_bytes(), seed);
    let wav = crate::cache::file(cache_dir, &format!("{seed:016x}.sound.wav"));
    let silent = crate::cache::file(cache_dir, &format!("{seed:016x}.sound.none"));
    if wav.is_file() {
        return Ok(Some(ac3_soundtrack(&wav)?));
    }
    if silent.is_file() {
        return Ok(None);
    }
    fs::create_dir_all(cache_dir).map_err(|err| crate::io_error(cache_dir, err))?;
    let part = crate::cache::file(
        cache_dir,
        &format!("{seed:016x}.sound.{}.wav.part", part_number()),
    );
    // A program stream the media readers cannot open (a VCD's MPEG-1 system stream, M6.350): its MPEG audio taken
    // out by our own demultiplexer, and that converted.
    // M6.725: 5.1 stays 5.1.
    let decoded = transcode_sound(input, &part).or_else(|error| {
        if !is_program_stream_file(input) {
            return Err(error);
        }
        let mp2 = crate::cache::file(
            cache_dir,
            &format!("{seed:016x}.sound.{}.mp2", part_number()),
        );
        let taken = (|| -> std::io::Result<u64> {
            let mut reader = std::io::BufReader::new(fs::File::open(input)?);
            let mut writer = std::io::BufWriter::new(fs::File::create(&mp2)?);
            let written = disccraft_psmux::demux::demux_mpeg_audio(&mut reader, &mut writer)?;
            std::io::Write::flush(&mut writer)?;
            Ok(written)
        })();
        let converted = match taken {
            Ok(written) if written > 0 => transcode_sound(&mp2, &part),
            _ => Err(error),
        };
        let _ = fs::remove_file(&mp2);
        converted
    });
    match decoded {
        Ok(_) => {
            fs::rename(&part, &wav).map_err(|err| crate::io_error(&wav, err))?;
            Ok(Some(ac3_soundtrack(&wav)?))
        }
        // A video without sound (or one whose sound cannot be read): the title has no soundtrack of its own, as
        // after a transcode of such a video. Remembered, so the next build does not look again.
        Err(_) => {
            let _ = fs::remove_file(&part);
            fs::write(&silent, b"").map_err(|err| crate::io_error(&silent, err))?;
            Ok(None)
        }
    }
}

/// The whole of the first sound stream of `input` as a title's WAV: 5.1 for a source of five to eight channels, else
/// stereo (M6.725).
fn transcode_sound(input: &Path, wav: &Path) -> Result<f64, disccraft_transcode::TranscodeError> {
    disccraft_transcode::transcode_audio_stream(
        input,
        0,
        wav,
        None,
        disccraft_transcode::Fold::FiveOne,
    )
}

/// Whether a video asset's video goes on the disc as it is: a raw elementary stream ([`is_passthrough`]), or the
/// MPEG-2 of a program or transport stream that fits the standard (demuxed, not transcoded).
pub(crate) fn video_passes_through(path: &Path, standard: VideoStandard) -> bool {
    is_passthrough(path, standard)
        || container(path, standard).is_some_and(|probe| probe.video.is_some())
}

/// The bytes and GOPs of a program or transport stream's MPEG-2 video that goes on the disc as it is.
pub(crate) fn container_video(
    path: &Path,
    standard: VideoStandard,
) -> Option<crate::demux::VideoPlan> {
    container(path, standard)?.video.clone()
}

/// What of a program or transport stream that may have MPEG-2 video goes on the disc as it is.
fn container(path: &Path, standard: VideoStandard) -> Option<std::sync::Arc<crate::demux::Probe>> {
    // A transport stream whose programme has no MPEG video (H.264 from a camcorder or a Blu-ray) cannot pass
    // through: it is answered from its tables, not read through to make its index (M6.429).
    if disccraft_transcode::ts_stream_types(path)
        .is_some_and(|types| !types.iter().any(|kind| matches!(kind, 0x01 | 0x02)))
    {
        return None;
    }
    crate::demux::probe(path, standard, DiscKind::Dvd)
}

/// Where the GOPs of the MPEG-2 video of the program or transport stream `path` start on a DVD of `standard` when it
/// goes there as it is (the frames shown before each), and how many frames it plays there (M6.780).
#[must_use]
pub fn container_gop_starts(path: &Path, standard: VideoStandard) -> Option<(Vec<i64>, i64)> {
    container_video(path, standard).map(|plan| (plan.starts, plan.frames))
}

/// M6.1082: whether the MPEG-2 pictures of the program or transport stream `path` are put at the file's times where they go on
/// a disc as they are (the recording was paused, or packets were lost): it plays for longer, or for less, than its pictures
/// make, and [`container_gop_starts`] tells where its GOPs are. It is remembered of the file.
#[must_use]
pub fn is_put_on_time(path: &Path) -> bool {
    crate::demux::is_evened(path)
}

/// A program or transport stream's AC-3 that goes on `project`'s disc as it is (M6.1072: also that beside Dolby TrueHD).
fn container_ac3(project: &Project, path: &Path) -> Option<crate::demux::Ac3Plan> {
    let kind = project.settings.kind;
    if closed_up(project, path).is_some() {
        return crate::demux::probe(path, project.settings.standard, kind)?.moved_ac3;
    }
    let own = crate::demux::probe(path, VideoStandard::Ntsc, kind).and_then(|probe| probe.ac3);
    own.or_else(|| crate::demux::inside_plan(path, kind))
}

/// Puts that AC-3 ([`container_ac3`]) into a file of its own in `cache_dir`.
fn ac3_to_cache(project: &Project, path: &Path, cache_dir: &Path) -> Result<PathBuf, DvdError> {
    let closed_up = closed_up(project, path);
    let kind = project.settings.kind;
    if closed_up.is_none()
        && crate::demux::probe(path, VideoStandard::Ntsc, kind).is_none_or(|own| own.ac3.is_none())
        && let Some(inside) = crate::demux::inside_to_cache(path, cache_dir, kind)?
    {
        return Ok(inside);
    }
    crate::demux::demux_to_cache(
        path,
        cache_dir,
        crate::demux::Part::Ac3,
        closed_up.as_deref(),
    )
}

/// M6.1055: how the pictures of the program or transport stream `path`, which go on `project`'s disc as they are, are moved
/// there as they are shown one after the other; `None` for most files, where that is at the file's own times. Its sound is
/// moved with them. (Pictures that are converted are shown at the file's times, and so are those of an HD Blu-ray.)
pub(crate) fn closed_up(
    project: &Project,
    path: &Path,
) -> Option<std::sync::Arc<crate::closed_up::ClosedUp>> {
    if crate::BdVideoFormat::of_path(project, path).is_some() {
        return None;
    }
    let found = container(path, project.settings.standard)?;
    let closed_up = found.video.as_ref()?.closed_up.clone()?;
    // (Sound laid under another video keeps its own times.)
    let is_played = !played_parts(project, path).is_empty() && passes_through(project, path);
    is_played.then_some(closed_up)
}

/// The decoded sound `wav` of the file `path`, whose name in `cache_dir` is `key`, and that name: moved with the file's
/// pictures where they are ([`closed_up`]).
fn beside_the_pictures(
    project: &Project,
    path: &Path,
    cache_dir: &Path,
    (wav, key): (PathBuf, String),
) -> Result<(PathBuf, String), DvdError> {
    let Some(closed_up) = closed_up(project, path) else {
        return Ok((wav, key));
    };
    let key = format!("{key}.beside-{}", closed_up.mark());
    let wav = reshaped_wav(&wav, cache_dir, &key, WavShape::Moved(&closed_up))?;
    Ok((wav, key))
}

/// Allocate a transcode bitrate budget for a project.
///
/// # Errors
///
/// Returns [`DvdError::Invalid`] when durations or capacity are unusable, and
/// I/O errors when passthrough asset sizes cannot be read.
pub(crate) fn budget(project: &Project) -> Result<Budget, DvdError> {
    budget_with_probe(project, &|path| {
        probe_seconds(path)
            .map_err(|err| DvdError::Invalid(format!("probe {}: {err}", path.display())))
    })
}

/// Prepare one title for muxing, using the transcode cache when needed.
///
/// Transcodes every title that needs it (timelines and slideshows) into `cache_dir`, several at a time (one per
/// CPU core: the MPEG-2 encoder uses one core each), so the builds that follow find them in the cache. The output
/// is the same as transcoding them one by one. `progress` hears from every transcode, on the calling thread.
///
/// # Errors
///
/// The first title that cannot be prepared (in project order).
pub(crate) fn prepare_all(
    project: &Project,
    cache_dir: &Path,
    budget: &Budget,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<(), DvdError> {
    prepare_all_of(project, cache_dir, budget, progress, true, None)
}

/// Whether `timeline` plays `asset`: as one of its video clips or on an audio track.
pub(crate) fn timeline_uses(timeline: &Timeline, asset: AssetId) -> bool {
    timeline.videos().contains(&asset) || timeline.audio.iter().any(|track| track.asset == asset)
}

/// [`prepare_all`], the timelines' videos only when `timelines` (a Blu-ray in HD encodes them on its own). With
/// `only`, just the timelines that play that asset (Transcode Now of one asset), and no slideshows.
pub(crate) fn prepare_all_of(
    project: &Project,
    cache_dir: &Path,
    budget: &Budget,
    progress: &mut dyn FnMut(&str, f32),
    timelines: bool,
    only: Option<AssetId>,
) -> Result<(), DvdError> {
    // The titles' video is made elsewhere (HD Blu-ray titles): neither the timelines' nor the slideshows' DVD video
    // is wanted, but their sound is made here side by side (M6.381), so the titles loaded one by one afterwards
    // find it in the cache.
    if !timelines {
        let jobs: Vec<&Timeline> = project
            .timelines
            .values()
            .filter(|timeline| only.is_none_or(|asset| timeline_uses(timeline, asset)))
            .collect();
        let results = crate::parallel::run(&jobs, progress, |timeline, _report| {
            prepare_title_sound(project, timeline, cache_dir).map(|_| ())
        });
        for result in results {
            result?;
        }
        return Ok(());
    }
    // M6.495: the clips of the timelines of several clips first, side by side (each on a core of its own, as the
    // titles are); the timelines then join them from the cache. Before, a timeline's clips were made one after
    // another on one core (a Blu-ray's playlist of 7 clips imported took as long as all of them in a row).
    let clips = clips_to_transcode(project, budget, only);
    let results = crate::parallel::run(&clips, progress, |(one, outer), report| {
        prepare_title_video(project, one, cache_dir, outer, report).map(|_| ())
    });
    for result in results {
        result?;
    }
    enum Job<'a> {
        Timeline(&'a Timeline),
        Slideshow(&'a Slideshow),
    }
    // One job per video (timelines of the same video share its transcode) and per slideshow picture.
    let mut videos = std::collections::BTreeSet::new();
    let mut jobs: Vec<Job<'_>> = project
        .timelines
        .values()
        // Not the timelines when their video is made elsewhere (HD Blu-ray titles).
        .filter(|timeline| only.is_none_or(|asset| timeline_uses(timeline, asset)))
        .filter(|timeline| timelines && videos.insert(timeline.video))
        .map(Job::Timeline)
        .collect();
    let mut shows = std::collections::BTreeSet::new();
    for id in crate::slideshow_ids(project) {
        if let Some(slideshow) = project.slideshows.get(&id)
            && only.is_none()
            && slideshow_cache_key(project, slideshow, budget).map_or(true, |key| shows.insert(key))
        {
            jobs.push(Job::Slideshow(slideshow));
        }
    }
    let results = crate::parallel::run(&jobs, progress, |job, report| match job {
        Job::Timeline(timeline) => prepare_title(project, timeline, cache_dir, budget, report),
        Job::Slideshow(slideshow) => {
            prepare_slideshow(project, slideshow, cache_dir, budget, report)
        }
    });
    for result in results {
        result?;
    }
    Ok(())
}

/// The rate a timeline's video is made at: its first video's own transcode setting (M6.251) in the place of the rate
/// that fits the disc, as [`prepare_title_video`] takes it.
fn timeline_budget(project: &Project, timeline: &Timeline, budget: &Budget) -> Budget {
    match fixed_video_bitrate(project, timeline.video) {
        Some(fixed) => Budget {
            video_bitrate: fixed.min(budget.max_average),
            ..*budget
        },
        None => *budget,
    }
}

/// The clips [`joined_clips`] would transcode (M6.495), each as the timeline of that one video it transcodes it as,
/// with the rate it is given: every clip of a timeline of several clips (or trimmed, or after a gap) that is not used
/// as it is, each video and rate once. With `only`, that asset's clips.
fn clips_to_transcode(
    project: &Project,
    budget: &Budget,
    only: Option<AssetId>,
) -> Vec<(Timeline, Budget)> {
    let mut seen = std::collections::BTreeSet::new();
    let mut clips = Vec::new();
    for timeline in project.timelines.values() {
        if !is_joined(timeline) {
            continue;
        }
        let outer = timeline_budget(project, timeline, budget);
        for video in timeline.videos() {
            if only.is_some_and(|asset| asset != video) {
                continue;
            }
            let Ok(source) = asset_path(project, video) else {
                continue;
            };
            if passes_through(project, &source) || !seen.insert((video, outer.video_bitrate)) {
                continue;
            }
            // As `joined_clips` makes it: the clip alone, without the timeline's other clips, trims and gaps.
            let mut one = timeline.clone();
            one.video = video;
            one.more_video.clear();
            one.video_trims.clear();
            one.video_gaps.clear();
            clips.push((one, outer));
        }
    }
    clips
}

/// File ▸ Render ▸ Slideshow: transcodes the slideshows (`only`: one of them) into `cache_dir` at the rate the
/// whole project gives them, as a build would. Returns how many.
///
/// # Errors
///
/// As [`prepare_slideshow`].
pub(crate) fn prepare_slideshows(
    project: &Project,
    cache_dir: &Path,
    budget: &Budget,
    progress: &mut dyn FnMut(&str, f32),
    only: Option<u64>,
) -> Result<usize, DvdError> {
    let shows: Vec<&Slideshow> = crate::slideshow_ids(project)
        .into_iter()
        .filter(|id| only.is_none_or(|wanted| *id == wanted))
        .filter_map(|id| project.slideshows.get(&id))
        .collect();
    let results = crate::parallel::run(&shows, progress, |slideshow, report| {
        prepare_slideshow(project, slideshow, cache_dir, budget, report)
    });
    for result in results {
        let _ = result?;
    }
    Ok(shows.len())
}

/// How a slide's pan and zoom (Encore's slide Effect) moves its picture in the build, and in the preview.
#[must_use]
pub fn slide_motion(effect: disccraft_project::SlideEffect) -> Motion {
    Motion {
        pan: match effect.pan {
            disccraft_project::SlidePan::None => (0, 0),
            disccraft_project::SlidePan::Left => (-1, 0),
            disccraft_project::SlidePan::Right => (1, 0),
            disccraft_project::SlidePan::Up => (0, -1),
            disccraft_project::SlidePan::Down => (0, 1),
        },
        zoom: match effect.zoom {
            disccraft_project::SlideZoom::In => 1,
            disccraft_project::SlideZoom::Out => -1,
            disccraft_project::SlideZoom::None => 0,
        },
    }
}

/// Stops a rendering step that is not a transcode when the build or Transcode Now was asked to stop.
pub(crate) fn check_stop() -> Result<(), DvdError> {
    if disccraft_transcode::stop_requested() {
        return Err(DvdError::Unsupported(
            disccraft_transcode::STOPPED.to_string(),
        ));
    }
    Ok(())
}

/// A number for a transcode's part files, so two transcodes running at once never write the same file (the one
/// that finishes last publishes its result; both are the same).
pub(crate) fn part_number() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// A short black MPEG-2 video in the cache: the DVD video of a title whose pictures are made elsewhere.
fn stand_in_video(
    cache_dir: &Path,
    standard: VideoStandard,
    wide: bool,
) -> Result<PathBuf, DvdError> {
    fs::create_dir_all(cache_dir).map_err(|err| crate::io_error(cache_dir, err))?;
    let stand_in = crate::cache::file(
        cache_dir,
        &format!(
            "stand-in.{CACHE_VERSION}.{}.{}.m2v",
            standard_tag(standard),
            if wide { "wide" } else { "full" }
        ),
    );
    if !stand_in.is_file() {
        let frames = match standard {
            VideoStandard::Ntsc => 15,
            VideoStandard::Pal => 12,
        };
        let part = crate::cache::file(cache_dir, &format!("stand-in.{}.part", part_number()));
        fs::write(&part, black_video((frames, &[]), standard, wide)?)
            .map_err(|err| crate::io_error(&part, err))?;
        fs::rename(&part, &stand_in).map_err(|err| crate::io_error(&stand_in, err))?;
    }
    Ok(stand_in)
}

/// Prepares a slideshow whose pictures are made elsewhere (an HD Blu-ray title is encoded from the slides as
/// H.264): its sound as usual, and in place of the DVD video a short black stand-in. No MPEG-2 encode of the slides runs, where [`prepare_slideshow`] would spend
/// the time on one that is thrown away.
///
/// # Errors
///
/// I/O or invalid-project errors when cache or asset access fails, [`DvdError::Unsupported`] when the sound
/// cannot be made.
pub(crate) fn prepare_slideshow_without_video(
    project: &Project,
    slideshow: &Slideshow,
    cache_dir: &Path,
) -> Result<PreparedTitle, DvdError> {
    let standard = project.settings.standard;
    let stand_in = stand_in_video(cache_dir, standard, project.settings.widescreen)?;

    let mut seed = fnv1a64(b"slideshow-sound", FNV_OFFSET);
    seed = fnv1a64(CACHE_VERSION.as_bytes(), seed);
    seed = fnv1a64(standard_tag(standard).as_bytes(), seed);
    seed = slideshow_seed(project, slideshow, seed)?;
    let audio_out = crate::cache::file(cache_dir, &format!("{seed:016x}.wav"));
    if !audio_out.is_file() {
        let part = crate::cache::file(
            cache_dir,
            &format!("{seed:016x}.{}.wav.part", part_number()),
        );
        let slides = slideshow_inputs(project, slideshow)?;
        let audio = slideshow_audio_paths(project, slideshow)?;
        if let Err(err) = render_slideshow_audio(
            &slides,
            &audio,
            slideshow.loop_audio,
            &part,
            transcode_standard(standard),
        ) {
            let _ = fs::remove_file(&part);
            return Err(DvdError::Unsupported(format!(
                "slideshow {} audio: {err}",
                slideshow.name
            )));
        }
        fs::rename(&part, &audio_out).map_err(|err| crate::io_error(&audio_out, err))?;
    }
    Ok(PreparedTitle {
        video_path: stand_in,
        transcoded_audio: Some(ac3_soundtrack(&audio_out)?),
        transcoded: true,
        soundtrack_delay: 0,
        audio_tracks: Vec::new(),
    })
}

/// # Errors
///
/// Returns [`DvdError::Unsupported`] when transcoding fails, and I/O or
/// invalid-project errors when cache or asset access fails.
pub(crate) fn prepare_title(
    project: &Project,
    timeline: &Timeline,
    cache_dir: &Path,
    budget: &Budget,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<PreparedTitle, DvdError> {
    let mut prepared = prepare_title_as_made(project, timeline, cache_dir, budget, progress)?;
    // Video used as it is says the title's shape (M6.323): the title is 16:9 or 4:3 (the timeline's, as Interpret
    // Footage makes a new one), so its sequence headers say so too.
    if !prepared.transcoded {
        prepared.video_path = with_display_aspect(
            &prepared.video_path,
            timeline.wide(&project.settings),
            cache_dir,
        )?;
    }
    Ok(prepared)
}

/// The aspect_ratio_information (ISO/IEC 13818-2 6.2.2.1: 2 is 4:3, 3 is 16:9) and the width of the first sequence
/// header of the MPEG-2 video `path`, when one is in its first megabyte.
fn first_display_aspect(path: &Path) -> Result<Option<(u8, u16)>, DvdError> {
    use std::io::Read;
    let file = fs::File::open(path).map_err(|err| crate::io_error(path, err))?;
    let mut head = Vec::new();
    let _ = file
        .take(1 << 20)
        .read_to_end(&mut head)
        .map_err(|err| crate::io_error(path, err))?;
    Ok(head
        .windows(8)
        .find(|bytes| bytes.starts_with(&[0, 0, 1, 0xB3]))
        .and_then(|bytes| {
            let width = (u16::from(*bytes.get(4)?) << 4) | u16::from(*bytes.get(5)? >> 4);
            Some((*bytes.get(7)? >> 4, width))
        }))
}

/// The MPEG-2 video `path` with every sequence header saying the title's display aspect (`wide`: 16:9, else 4:3):
/// the file itself when it already does (or says neither, or is narrower than a 16:9 DVD picture may be), else a copy
/// in `cache_dir` with those four bits of each sequence header changed, named after the file and the aspect.
fn with_display_aspect(path: &Path, wide: bool, cache_dir: &Path) -> Result<PathBuf, DvdError> {
    let wanted: u8 = if wide { 3 } else { 2 };
    let Some((said, width)) = first_display_aspect(path)? else {
        return Ok(path.to_path_buf());
    };
    // Only 4:3 and 16:9 are a DVD's; a 352-wide picture cannot be 16:9.
    if said == wanted || !matches!(said, 2 | 3) || (wide && width < 704) {
        return Ok(path.to_path_buf());
    }
    let metadata = fs::metadata(path).map_err(|err| crate::io_error(path, err))?;
    let (secs, nanos) = modified_time(&metadata)?;
    let mut seed = fnv1a64(absolute_path_string(path).as_bytes(), FNV_OFFSET);
    seed = fnv1a64(metadata.len().to_string().as_bytes(), seed);
    seed = fnv1a64(secs.to_string().as_bytes(), seed);
    seed = fnv1a64(nanos.to_string().as_bytes(), seed);
    seed = fnv1a64(format!("display aspect {wanted}").as_bytes(), seed);
    let out = crate::cache::file(cache_dir, &format!("{seed:016x}.aspect.m2v"));
    if out.is_file() {
        return Ok(out);
    }
    fs::create_dir_all(cache_dir).map_err(|err| crate::io_error(cache_dir, err))?;
    let part = crate::cache::file(
        cache_dir,
        &format!("{seed:016x}.{}.aspect.part", part_number()),
    );
    let written = rewrite_display_aspect(path, &part, wanted);
    if let Err(error) = written {
        let _ = fs::remove_file(&part);
        return Err(error);
    }
    fs::rename(&part, &out).map_err(|err| crate::io_error(&out, err))?;
    Ok(out)
}

/// Copies the MPEG-2 video `from` to `to` with the aspect_ratio_information of every sequence header set to
/// `aspect`, a megabyte at a time (a header split between two reads is carried over).
fn rewrite_display_aspect(from: &Path, to: &Path, aspect: u8) -> Result<(), DvdError> {
    use std::io::{Read, Write};
    // A sequence header's start code and the three bytes before its aspect: the fourth byte after them has it.
    const REACH: usize = 7;
    let mut input = fs::File::open(from).map_err(|err| crate::io_error(from, err))?;
    let mut output =
        std::io::BufWriter::new(fs::File::create(to).map_err(|err| crate::io_error(to, err))?);
    let mut window: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 1 << 20];
    loop {
        let read = input
            .read(&mut chunk)
            .map_err(|err| crate::io_error(from, err))?;
        window.extend_from_slice(chunk.get(..read).unwrap_or_default());
        let done = read == 0;
        let mut at = 0;
        while at + REACH < window.len() {
            if window.get(at..at + 4) == Some(&[0, 0, 1, 0xB3])
                && let Some(byte) = window.get_mut(at + REACH)
            {
                *byte = (aspect << 4) | (*byte & 0x0F);
            }
            at += 1;
        }
        // Everything but the last few bytes (a header may begin there) is done.
        let keep = if done { 0 } else { REACH.min(window.len()) };
        let ready = window.len() - keep;
        output
            .write_all(window.get(..ready).unwrap_or_default())
            .map_err(|err| crate::io_error(to, err))?;
        let _ = window.drain(..ready);
        if done {
            break;
        }
    }
    output.flush().map_err(|err| crate::io_error(to, err))
}

/// [`prepare_title`] as the video is made: transcoded, joined or taken as it is. The audio tracks are made on a
/// thread of their own beside the video (M6.414): they share nothing with it, and a minute of sound takes seconds
/// to make into AC-3.
fn prepare_title_as_made(
    project: &Project,
    timeline: &Timeline,
    cache_dir: &Path,
    budget: &Budget,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<PreparedTitle, DvdError> {
    std::thread::scope(|scope| {
        let tracks = scope.spawn(|| prepare_audio_tracks(project, timeline, cache_dir));
        let video = prepare_title_video(project, timeline, cache_dir, budget, progress);
        let audio_tracks = tracks
            .join()
            .map_err(|_| DvdError::Unsupported("the audio tracks' thread failed".to_string()))??;
        let mut prepared = video?;
        prepared.audio_tracks = audio_tracks;
        Ok(prepared)
    })
}

/// Whether the video of `timeline` is more than one whole clip.
fn is_joined(timeline: &Timeline) -> bool {
    !timeline.more_video.is_empty() || !timeline.video_trims.is_empty() || timeline.has_video_gaps()
}

/// [`prepare_title_as_made`]'s video (and the video's own sound), without the audio tracks.
fn prepare_title_video(
    project: &Project,
    timeline: &Timeline,
    cache_dir: &Path,
    budget: &Budget,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<PreparedTitle, DvdError> {
    let asset = project
        .assets
        .get(&timeline.video)
        .ok_or_else(|| DvdError::Invalid("referenced asset does not exist".to_string()))?;
    // The asset's own transcode setting (M6.251) takes the place of the rate that fits the disc.
    let budget = &timeline_budget(project, timeline, budget);
    let media = asset.media_file();
    let input: &Path = &media;
    // Made beside this by `prepare_title_as_made`.
    let audio_tracks = Vec::new();

    if is_joined(timeline) {
        return Ok(PreparedTitle {
            video_path: joined_clips(project, timeline, cache_dir, budget, progress)?,
            transcoded_audio: None,
            transcoded: false,
            soundtrack_delay: 0,
            audio_tracks,
        });
    }

    // A program or transport stream (a DVD's own VOB, an .mpg) whose MPEG-2 fits the disc: demuxed, not transcoded
    // (unless a DVD preset of its own transcodes it all the same, M6.322). Its soundtrack (for a timeline without
    // audio tracks) is its AC-3 as it is when a DVD can carry it, else transcoded alone.
    if container_video(input, project.settings.standard).is_some() && passes_through(project, input)
    {
        let video_path =
            crate::demux::demux_to_cache(input, cache_dir, crate::demux::Part::Video, None)?;
        let (transcoded_audio, soundtrack_delay) =
            match (timeline.audio.is_empty(), container_ac3(project, input)) {
                (false, _) => (None, 0),
                (true, Some(sound)) => {
                    (Some(ac3_to_cache(project, input, cache_dir)?), sound.delay)
                }
                (true, None) => (
                    prepare_title_sound(project, timeline, cache_dir)?.transcoded_audio,
                    0,
                ),
            };
        return Ok(PreparedTitle {
            video_path,
            transcoded_audio,
            transcoded: false,
            soundtrack_delay,
            audio_tracks,
        });
    }

    if passes_through(project, input) {
        // A program stream's video is taken out and used as it is; its sound comes along when the timeline has no
        // audio track of its own (as the sound of a transcoded video does).
        let transcoded_audio = if is_program_stream_file(input) && timeline.audio.is_empty() {
            own_sound(input, cache_dir)?
        } else {
            None
        };
        return Ok(PreparedTitle {
            video_path: passthrough_video(input, project.settings.standard, cache_dir)?,
            transcoded_audio,
            transcoded: false,
            soundtrack_delay: 0,
            audio_tracks,
        });
    }

    let wide = timeline.wide(&project.settings);
    let gop_starts = asset_gop_starts(project, input);
    let key = cache_key(project, input, budget, (wide, &gop_starts))?;
    let video_out = crate::cache::file(cache_dir, &format!("{key}.m2v"));
    // (M6.963: its picture, with or without its sound.)
    let is_made = cached(cache_dir, &key, "m2v");
    let is_whole = crate::cache::file(cache_dir, &format!("{key}.ok")).is_file();
    // Named also when the transcode is kept, so that the scan stays for a transcode at another rate.
    let scan_file = scan_file(project, input, cache_dir, (wide, &gop_starts))?;

    // The video's own sound is the title's only when the timeline has no audio track of its own
    // (`source::load_title`): it is not made into AC-3 otherwise (M6.414).
    let own_sound = timeline.audio.is_empty();
    if is_made && (is_whole || !own_sound) {
        let audio_out = crate::cache::file(cache_dir, &format!("{key}.wav"));
        let transcoded_audio = match audio_out.is_file() && own_sound {
            true => Some(soundtrack_of(project, timeline.video, &audio_out)?),
            false => None,
        };
        return Ok(PreparedTitle {
            video_path: video_out,
            transcoded_audio,
            transcoded: true,
            soundtrack_delay: 0,
            audio_tracks,
        });
    }

    let options = TranscodeOptions {
        scan_file,
        ..title_options(project, input, budget, (wide, gop_starts))
    };
    if !is_made {
        let name = asset.name.as_str();
        transcode_to_cache(name, input, cache_dir, &key, &options, progress)?;
    }
    // (Of a picture made before for a title with other sound, the sound is made now.)
    let transcoded_audio = own_sound
        .then(|| title_sound_to_cache(input, cache_dir, &key, &options))
        .transpose()?
        .flatten()
        .map(|wav| soundtrack_of(project, timeline.video, &wav))
        .transpose()?;

    Ok(PreparedTitle {
        video_path: video_out,
        transcoded_audio,
        transcoded: true,
        soundtrack_delay: 0,
        audio_tracks,
    })
}

/// How the video `input` is converted for a title, `wide` or not, with GOPs starting on `gop_starts`.
fn title_options(
    project: &Project,
    input: &Path,
    budget: &Budget,
    (wide, gop_starts): (bool, Vec<u64>),
) -> TranscodeOptions {
    TranscodeOptions {
        standard: transcode_standard(project.settings.standard),
        video_bitrate: budget.video_bitrate,
        max_bitrate: budget.max_bitrate,
        wide,
        gop_starts,
        mode: rate_mode(project, input),
        film: film_of(project, input),
        quality: quality_of(project, input),
        rendering: rendering_of(project, input),
        scan_file: None,
    }
}

/// Whether asset `asset`'s converted sound goes on the disc as PCM (its transcode setting; a DVD's).
fn wants_pcm(project: &Project, asset: disccraft_project::AssetId) -> bool {
    project.settings.kind == DiscKind::Dvd
        && project
            .assets
            .get(&asset)
            .is_some_and(|asset| asset.transcode_audio == disccraft_project::TranscodeAudio::Pcm)
}

/// The clips of `track` joined as Dolby Digital without decoding them, when they are all AC-3 files of one form
/// (48 kHz, one bit rate and channel layout): each clip's part of its file cut at its frames (as a trimmed clip is),
/// placed where the clip starts by silent frames of the same form in between (to the nearest frame, 32 ms). M6.844: a
/// clip's last frame sounds on behind its end, so a clip ends at the frame nearest to where the next one starts: every
/// clip was up to a frame later than the one before it, 16 ms on average, and half a second behind its picture after
/// thirty. `None` when they are not all of one form (they are
/// decoded and joined then). Kept in `cache_dir`, named by the clips.
///
/// # Errors
///
/// [`DvdError::Unsupported`] when a file cannot be read as AC-3, and I/O errors.
fn ac3_clip_sequence(
    project: &Project,
    track: &disccraft_project::AudioTrack,
    cache_dir: &Path,
) -> Result<Option<PathBuf>, DvdError> {
    use std::hash::{Hash, Hasher};
    use std::io::Write;
    let clips = track.clips();
    let mut files = Vec::with_capacity(clips.len());
    let mut form = None;
    for (_, clip) in &clips {
        let Some(asset) = project.assets.get(&clip.asset) else {
            return Ok(None);
        };
        let path = asset.media_file().to_path_buf();
        if audio_kind(&path, project.settings.kind) != AudioKind::Ac3 {
            return Ok(None);
        }
        let Some(own) =
            read_head(&path).and_then(|head| disccraft_psmux::es::ac3::first_frame_format(&head))
        else {
            return Ok(None);
        };
        if own.0 != 48_000 || form.is_some_and(|form| form != own) {
            return Ok(None);
        }
        form = Some(own);
        files.push((*clip, path));
    }
    let Some((_, kbps, acmod, lfe)) = form else {
        return Ok(None);
    };
    let frame = if project.settings.standard == VideoStandard::Ntsc {
        1001.0 / 30_000.0
    } else {
        1.0 / 25.0
    };
    fs::create_dir_all(cache_dir).map_err(|err| crate::io_error(cache_dir, err))?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for (clip, path) in &files {
        (
            audio_cache_key(path)?,
            clip.start,
            clip.trim_start,
            clip.trim_end,
        )
            .hash(&mut hasher);
    }
    // Where each clip's first frame sounds, and how many frames it has (by the length of its file: frames of 48 kHz are
    // 32 ms, all of one size).
    let mut pieces = Vec::with_capacity(files.len());
    for (clip, path) in &files {
        let length = fs::metadata(path)
            .map_err(|err| crate::io_error(path, err))?
            .len();
        let all = length / u64::from(kbps).saturating_mul(4).max(1);
        let (late, frames) = ac3_frames_of(clip, frame, all);
        let start = delay_samples(clip.start, project.settings.standard).saturating_add(late);
        pieces.push((start, frames));
    }
    let next_of = |index: usize| pieces.get(index.saturating_add(1)).map(|(start, _)| *start);
    let mut at = 0u64;
    let ends_early = pieces.iter().enumerate().any(|(index, (start, frames))| {
        next_ac3_piece(&mut at, *start, *frames, next_of(index)).1 < *frames
    });
    if ends_early {
        "each ends at the next".hash(&mut hasher);
    }
    let out = crate::cache::file(cache_dir, &format!("ac3seq{:016x}.ac3", hasher.finish()));
    if out.is_file() {
        return Ok(Some(out));
    }
    let silent = disccraft_ac3enc::silent_frame(acmod, lfe, kbps)
        .map_err(|err| DvdError::Unsupported(err.to_string()))?;
    let part = crate::cache::file(cache_dir, &format!("ac3seq.{}.ac3.part", part_number()));
    let mut writer = std::io::BufWriter::with_capacity(
        1 << 20,
        fs::File::create(&part).map_err(|err| crate::io_error(&part, err))?,
    );
    // Where the stream has got to, in samples.
    let mut at = 0u64;
    let mut write = |writer: &mut std::io::BufWriter<fs::File>| -> Result<(), DvdError> {
        for (index, ((clip, path), (start, _))) in files.iter().zip(&pieces).enumerate() {
            let trimmed = clip.trim_start > 0 || clip.trim_end.is_some();
            let cut = if trimmed {
                trimmed_ac3(
                    path,
                    cache_dir,
                    &audio_cache_key(path)?,
                    0,
                    (
                        f64::from(clip.trim_start) * frame,
                        clip.trim_end.map(|end| f64::from(end) * frame),
                    ),
                )?
                .0
            } else {
                path.clone()
            };
            let mut data = fs::read(&cut).map_err(|err| crate::io_error(&cut, err))?;
            let frames = disccraft_psmux::es::parse_ac3(&data, 0)
                .map_err(|err| DvdError::Unsupported(format!("{}: {err}", cut.display())))?
                .frames;
            let count = u64::try_from(frames.len()).unwrap_or(0);
            let (silence, heard) = next_ac3_piece(&mut at, *start, count, next_of(index));
            if let Some(behind) = usize::try_from(heard)
                .ok()
                .and_then(|heard| frames.get(heard))
            {
                data.truncate(behind.offset);
            }
            for _ in 0..silence {
                writer
                    .write_all(&silent)
                    .map_err(|err| crate::io_error(&part, err))?;
            }
            writer
                .write_all(&data)
                .map_err(|err| crate::io_error(&part, err))?;
        }
        writer.flush().map_err(|err| crate::io_error(&part, err))
    };
    if let Err(err) = write(&mut writer) {
        drop(writer);
        fs::remove_file(&part).unwrap_or(());
        return Err(err);
    }
    drop(writer);
    fs::rename(&part, &out).map_err(|err| crate::io_error(&part, err))?;
    Ok(Some(out))
}

/// How long (samples) after the in point of `clip`, of an AC-3 file of `all` frames, the first of its frames that starts
/// in it does, and how many of them do, as [`trimmed_ac3`] takes them. `frame` is a frame of the disc in seconds.
fn ac3_frames_of(clip: &disccraft_project::AudioClip, frame: f64, all: u64) -> (u64, u64) {
    const CLOCK: f64 = 27_000_000.0;
    const LENGTH: u64 = 864_000;
    // `as` saturates; times are far inside the range.
    let ticks = |frames: u32| (f64::from(frames) * frame * CLOCK).round() as u64;
    let (from, to) = (ticks(clip.trim_start), clip.trim_end.map(ticks));
    let first = from.div_ceil(LENGTH);
    let end = to.map_or(all, |to| to.div_ceil(LENGTH).min(all));
    let late = first.saturating_mul(LENGTH).saturating_sub(from);
    (
        late.saturating_mul(48_000) / 27_000_000,
        end.saturating_sub(first),
    )
}

/// The samples of an AC-3 frame.
const AC3_FRAME_SAMPLES: u64 = 1536;

/// How many silent frames go in front of a clip of `frames` AC-3 frames that starts at `start` (samples), and how many of
/// its own are heard before the one that starts at `next`, each to the nearest frame. `at` is where the stream has got to,
/// and goes behind them.
fn next_ac3_piece(at: &mut u64, start: u64, frames: u64, next: Option<u64>) -> (u64, u64) {
    let nearest = |samples: u64| samples.saturating_add(AC3_FRAME_SAMPLES / 2) / AC3_FRAME_SAMPLES;
    let silence = nearest(start.saturating_sub(*at));
    let begins = at.saturating_add(silence.saturating_mul(AC3_FRAME_SAMPLES));
    let heard = next.map_or(frames, |next| {
        frames.min(nearest(next.saturating_sub(begins)))
    });
    *at = begins.saturating_add(heard.saturating_mul(AC3_FRAME_SAMPLES));
    (silence, heard)
}

/// Whether every clip of `track` is a WAV file: its sound then stays LPCM when it is moved, trimmed or joined.
fn all_wav(project: &Project, track: &disccraft_project::AudioTrack) -> bool {
    track.clips().iter().all(|(_, clip)| {
        project.assets.get(&clip.asset).is_some_and(|asset| {
            audio_kind(&asset.media_file(), project.settings.kind) == AudioKind::Wav
        })
    })
}

/// An audio track made of the converted sound `wav` of asset `asset`: LPCM as it is when the asset asks for PCM
/// (and it is 48 kHz 16-bit), else Dolby Digital made from it.
fn converted_sound(
    project: &Project,
    asset: disccraft_project::AssetId,
    wav: PathBuf,
) -> Result<PreparedAudio, DvdError> {
    if wants_pcm(project, asset) && wav_is_disc_lpcm(&wav) {
        Ok(PreparedAudio::Wav(wav))
    } else {
        Ok(PreparedAudio::Ac3(ac3_soundtrack(&wav)?))
    }
}

/// The soundtrack a title takes from the converted sound `wav` of video asset `video`: the WAV itself as LPCM when
/// the asset asks for PCM (and it is 48 kHz 16-bit), else Dolby Digital made from it.
fn soundtrack_of(
    project: &Project,
    video: disccraft_project::AssetId,
    wav: &Path,
) -> Result<PathBuf, DvdError> {
    if wants_pcm(project, video) && wav_is_disc_lpcm(wav) {
        Ok(wav.to_path_buf())
    } else {
        ac3_soundtrack(wav)
    }
}

/// Prepare one timeline's sound only, for a Blu-ray title whose video is encoded in HD on its own: its audio tracks
/// and, when it has none, the video asset's soundtrack (AC-3) that the SD transcode would have brought.
///
/// # Errors
///
/// [`DvdError::Unsupported`] when the audio cannot be transcoded, and I/O or invalid-project errors.
pub(crate) fn prepare_title_sound(
    project: &Project,
    timeline: &Timeline,
    cache_dir: &Path,
) -> Result<PreparedTitle, DvdError> {
    let asset = project
        .assets
        .get(&timeline.video)
        .ok_or_else(|| DvdError::Invalid("referenced asset does not exist".to_string()))?;
    let media = asset.media_file();
    let input: &Path = &media;
    let audio_tracks = prepare_audio_tracks(project, timeline, cache_dir)?;
    // The source's own sound, as a transcode of the whole title would bring it: only a timeline of one clip.
    let has_sound = || {
        timeline.more_video.is_empty()
            && disccraft_transcode::probe_video(input).is_ok_and(|probe| probe.has_audio)
    };
    // A trimmed clip's sound is the same part of the file's (M10.21): a program or transport stream's AC-3 by
    // its frames (M12.22), any other decoded, cut and made AC-3.
    let trim = timeline.video_trim(0);
    let trimmed = timeline.audio.is_empty()
        && timeline.more_video.is_empty()
        && trim != disccraft_project::ClipTrim::default();
    let frame = if project.settings.standard == VideoStandard::Ntsc {
        1001.0 / 30_000.0
    } else {
        1.0 / 25.0
    };
    let part = (
        f64::from(trim.start) * frame,
        trim.end.map(|end| f64::from(end) * frame),
    );
    if trimmed && let Some(sound) = container_ac3(project, input) {
        let ac3 = ac3_to_cache(project, input, cache_dir)?;
        let mark = crate::demux::mended_mark(&ac3);
        let key = format!("{}{mark}", audio_cache_key(input)?);
        let (cut, delay) = trimmed_ac3(&ac3, cache_dir, &key, sound.delay, part)?;
        return Ok(PreparedTitle {
            video_path: input.to_path_buf(),
            transcoded_audio: Some(cut),
            transcoded: false,
            soundtrack_delay: delay,
            audio_tracks,
        });
    }
    if trimmed && has_sound() {
        let key = format!("{}-soundtrack", decoded_sound_key(input)?);
        let wav = transcode_audio_to_cache(input, cache_dir, (&key, 0))?;
        let (wav, key) = beside_the_pictures(project, input, cache_dir, (wav, key))?;
        let cut = trimmed_wav(&wav, cache_dir, &key, part.0, part.1)?;
        return Ok(PreparedTitle {
            video_path: input.to_path_buf(),
            transcoded_audio: Some(soundtrack_of(project, timeline.video, &cut)?),
            transcoded: false,
            soundtrack_delay: 0,
            audio_tracks,
        });
    }
    // A program or transport stream's AC-3 the disc can carry goes on it as it is, keeping its delay.
    let container = container_ac3(project, input);
    let (transcoded_audio, soundtrack_delay) = match (timeline.audio.is_empty(), container) {
        (true, Some(sound)) => (Some(ac3_to_cache(project, input, cache_dir)?), sound.delay),
        (true, None) if has_sound() => {
            let key = format!("{}-soundtrack", decoded_sound_key(input)?);
            let wav = transcode_audio_to_cache(input, cache_dir, (&key, 0))?;
            let (wav, _) = beside_the_pictures(project, input, cache_dir, (wav, key))?;
            (Some(soundtrack_of(project, timeline.video, &wav)?), 0)
        }
        _ => (None, 0),
    };
    Ok(PreparedTitle {
        video_path: input.to_path_buf(),
        transcoded_audio,
        transcoded: false,
        soundtrack_delay,
        audio_tracks,
    })
}

/// Prepare one slideshow title for muxing, using the transcode cache when needed.
///
/// # Errors
///
/// Returns [`DvdError::Unsupported`] when transcoding fails, and I/O or
/// invalid-project errors when cache or asset access fails.
pub(crate) fn prepare_slideshow(
    project: &Project,
    slideshow: &Slideshow,
    cache_dir: &Path,
    budget: &Budget,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<PreparedTitle, DvdError> {
    let key = slideshow_cache_key(project, slideshow, budget)?;
    let video_out = crate::cache::file(cache_dir, &format!("{key}.m2v"));
    let audio_out = crate::cache::file(cache_dir, &format!("{key}.wav"));
    let marker = crate::cache::file(cache_dir, &format!("{key}.ok"));

    if marker.is_file() && video_out.is_file() && audio_out.is_file() {
        return Ok(PreparedTitle {
            video_path: video_out,
            transcoded_audio: Some(ac3_soundtrack(&audio_out)?),
            transcoded: true,
            soundtrack_delay: 0,
            audio_tracks: Vec::new(),
        });
    }

    let (video_path, transcoded_audio) =
        transcode_slideshow_to_cache(project, slideshow, cache_dir, &key, budget, progress)?;
    let transcoded_audio = transcoded_audio
        .map(|wav| ac3_soundtrack(&wav))
        .transpose()?;

    Ok(PreparedTitle {
        video_path,
        transcoded_audio,
        transcoded: true,
        soundtrack_delay: 0,
        audio_tracks: Vec::new(),
    })
}

/// Allocate bitrate using an injectable duration probe.
fn budget_with_probe(
    project: &Project,
    probe: &dyn Fn(&Path) -> Result<f64, DvdError>,
) -> Result<Budget, DvdError> {
    let mut capacity_bits = capacity_bits(project, Extras::of(project, probe))?;
    if project.settings.kind == DiscKind::BluRay {
        capacity_bits = bd_stream_bits(capacity_bits, played_seconds(project, probe));
    }
    let scan = scan_project(project, probe)?;

    let audio_bitrate = if scan.transcode_count == 0 {
        LPCM_STEREO_BITRATE
    } else {
        scan.largest_audio_bitrate
    };

    let max_bitrate = max_bitrate_for_audio_bitrate(audio_bitrate, project.settings.kind)?;

    if scan.transcode_count == 0 {
        return Ok(Budget {
            video_bitrate: 0,
            max_bitrate,
            max_average: max_bitrate,
            wide: project.settings.widescreen,
            audio_bitrate,
            mended: false,
        });
    }

    // Every transcoded title has a bit rate of its own: nothing is left to share out.
    let video_bitrate = if scan.transcode_seconds > 0.0 {
        let video_bitrate = allocate_video_bitrate(capacity_bits, &scan, max_bitrate)?;
        beside_empty_packs(project, probe, (&scan, capacity_bits, video_bitrate))?
    } else {
        0
    };

    Ok(Budget {
        video_bitrate,
        max_bitrate,
        max_average: max_bitrate,
        wide: project.settings.widescreen,
        audio_bitrate,
        mended: false,
    })
}

/// The video bit rate (bit/s) asset `video` is transcoded at by its own transcode setting for the disc's kind (the
/// DVD setting on a DVD, the Blu-ray one on a Blu-ray); `None`: the rate that fits the disc.
pub(crate) fn fixed_video_bitrate(
    project: &Project,
    video: disccraft_project::AssetId,
) -> Option<u32> {
    let asset = project.assets.get(&video)?;
    let kbps = match project.settings.kind {
        DiscKind::Dvd => asset.transcode_kbps?,
        DiscKind::BluRay => asset.bluray_transcode.as_ref()?.kbps,
    };
    kbps.clamp(
        disccraft_project::MIN_TRANSCODE_KBPS,
        disccraft_project::MAX_TRANSCODE_KBPS,
    )
    .checked_mul(1000)
}

/// How the video of `input` is transcoded: its asset's own setting (Encore's quality presets), one-pass VBR for
/// anything else.
pub(crate) fn rate_mode(project: &Project, input: &Path) -> disccraft_transcode::RateMode {
    use disccraft_project::TranscodeMode;
    use disccraft_transcode::RateMode;
    let asset = project
        .assets
        .values()
        .find(|asset| asset.media_file().as_ref() == input);
    // A Blu-ray's: its own Blu-ray setting's (Encore's presets are one-pass VBR; a preset of the user's may take
    // two passes or keep the rate constant, M6.328).
    let mode = if project.settings.kind == DiscKind::BluRay {
        asset
            .and_then(|asset| asset.bluray_transcode.as_ref())
            .map(|setting| setting.mode)
    } else {
        asset.map(|asset| asset.transcode_mode)
    };
    match mode.unwrap_or_default() {
        TranscodeMode::Vbr => RateMode::Vbr,
        TranscodeMode::Vbr2Pass => RateMode::Vbr2Pass,
        TranscodeMode::Cbr => RateMode::Cbr,
    }
}

/// Whether the video of `input` is transcoded as film (Encore's NTSC DV 23.976 presets: 23.976 progressive pictures
/// shown by 3:2 pulldown), on an NTSC DVD: as its asset's own setting says, and (M6.883) when that is Automatic, a video
/// that is film ([`disccraft_transcode::is_film`]). Every fourth of its pictures was on the disc twice before. Not one
/// whose frames are to be blended: they are for a disc of another rate than its own.
pub(crate) fn film_of(project: &Project, input: &Path) -> bool {
    project.settings.kind == DiscKind::Dvd
        && project.settings.standard == VideoStandard::Ntsc
        && project
            .assets
            .values()
            .find(|asset| asset.media_file().as_ref() == input)
            .is_some_and(|asset| match asset.transcode_kbps {
                Some(_) => asset.transcode_film,
                None => !asset.frame_blend && disccraft_transcode::is_film(input),
            })
}

/// How hard the transcode of `input` searches for motion (M6.326, Encore's quality): its asset's DVD preset's on a
/// DVD (with a rate of its own), its Blu-ray preset's on a Blu-ray (an SD one's MPEG-2); else the best.
pub(crate) fn quality_of(project: &Project, input: &Path) -> u8 {
    use disccraft_project::{BEST_QUALITY, MIN_QUALITY};
    let asset = project
        .assets
        .values()
        .find(|asset| asset.media_file().as_ref() == input);
    let quality = match project.settings.kind {
        DiscKind::Dvd => asset
            .filter(|asset| asset.transcode_kbps.is_some())
            .map(|asset| asset.transcode_quality),
        DiscKind::BluRay => asset
            .and_then(|asset| asset.bluray_transcode.as_ref())
            .map(|setting| setting.quality),
    };
    quality
        .unwrap_or(BEST_QUALITY)
        .clamp(MIN_QUALITY, BEST_QUALITY)
}

/// How the transcode of `input` makes its pictures (M6.327): its asset's Encore rendering checkboxes, for either
/// kind of disc.
pub(crate) fn rendering_of(project: &Project, input: &Path) -> disccraft_transcode::Rendering {
    project
        .assets
        .values()
        .find(|asset| asset.media_file().as_ref() == input)
        .map_or_else(Default::default, |asset| disccraft_transcode::Rendering {
            max_quality: asset.max_render_quality,
            frame_blend: asset.frame_blend,
        })
}

/// The bits of the disc the titles may take: its capacity less a 4 percent reserve, the ROM content (the files that go on
/// the disc beside the video) and what the menus and the subtitles take (M6.930). These are taken off in steps of half a
/// percent of the capacity (M6.936): the titles' rate is fitted to the rest, and a word corrected in a subtitle or a ROM
/// file a little larger would have every title transcoded again.
fn capacity_bits(project: &Project, extras: Extras) -> Result<u64, DvdError> {
    let capacity = project.settings.capacity.bytes();
    let room = capacity
        .checked_mul(96)
        .map(|bytes| bytes / 100)
        .filter(|bytes| *bytes <= u64::MAX / 8)
        .ok_or_else(|| DvdError::Invalid("disc capacity overflow".to_string()))?;
    let rom = rom_bytes(project)?;
    if rom > room {
        return Err(DvdError::Invalid(
            "the ROM content is larger than the disc capacity".to_string(),
        ));
    }
    let taken = rom.saturating_add(extras.off_the_titles(capacity));
    let stepped = taken
        .checked_next_multiple_of(capacity / 200)
        .filter(|stepped| *stepped <= room)
        .unwrap_or(taken);
    room.checked_sub(stepped)
        .map(|bytes| bytes.saturating_mul(8))
        .ok_or_else(|| {
            DvdError::Invalid(
                "the menus and the subtitles take more than the disc capacity leaves".to_string(),
            )
        })
}

/// The bytes the project's ROM content takes on the disc.
fn rom_bytes(project: &Project) -> Result<u64, DvdError> {
    let content = project.rom_content().map_err(DvdError::Invalid)?;
    Ok(disccraft_project::rom_disc_bytes(&content.files))
}

/// Return the muxer video bitrate ceiling after an audio bitrate: a DVD's 10.08 Mbit/s, or on a Blu-ray (M6.347)
/// what its transport stream leaves, at most the SD video's 9.8 Mbit/s.
fn max_bitrate_for_audio_bitrate(audio_bitrate: u32, kind: DiscKind) -> Result<u32, DvdError> {
    if kind == DiscKind::BluRay {
        return BD_STREAMS_BITRATE
            .checked_sub(audio_bitrate)
            .filter(|room| *room >= MIN_VIDEO_BITRATE)
            .map(|room| room.min(MAX_MUX_VIDEO_BITRATE))
            .ok_or_else(|| {
                DvdError::Invalid(format!(
                    "the sound ({audio_bitrate} bit/s) takes too much of the Blu-ray's stream"
                ))
            });
    }
    let max_bitrate = MAX_MUX_VIDEO_BITRATE
        .checked_sub(audio_bitrate)
        .ok_or_else(|| {
            DvdError::Invalid("too many audio tracks for the DVD mux rate".to_string())
        })?;

    if audio_bitrate >= MAX_LPCM_AUDIO_BITRATE || max_bitrate < MIN_VIDEO_BITRATE {
        return Err(DvdError::Invalid(format!(
            "too many audio tracks for the DVD mux rate ({max_bitrate} bit/s video headroom)"
        )));
    }

    Ok(max_bitrate)
}

/// Scan all timelines and slideshows and accumulate bitrate requirements.
fn scan_project(
    project: &Project,
    probe: &dyn Fn(&Path) -> Result<f64, DvdError>,
) -> Result<Scan, DvdError> {
    let mut scan = scan_timelines(project, probe)?;
    scan_slideshows(project, &mut scan)?;
    Ok(scan)
}

/// Scan all timelines and accumulate passthrough and transcode requirements.
fn scan_timelines(
    project: &Project,
    probe: &dyn Fn(&Path) -> Result<f64, DvdError>,
) -> Result<Scan, DvdError> {
    let mut scan = Scan::default();

    for timeline in project.timelines.values() {
        scan_timeline(project, timeline, probe, &mut scan)?;
    }

    Ok(scan)
}

/// Scan one timeline as either passthrough or transcode.
fn scan_timeline(
    project: &Project,
    timeline: &Timeline,
    probe: &dyn Fn(&Path) -> Result<f64, DvdError>,
    scan: &mut Scan,
) -> Result<(), DvdError> {
    // M6.868: the videos that play in place of parental chapters are on the disc as well. Not counted, one beside video
    // that goes there as it is got no rate at all, which stopped the build, and the others took from the reserve.
    let extended = crate::parental::with_alternatives(project, timeline);
    let timeline = extended.as_ref().unwrap_or(timeline);
    let video_path = asset_path(project, timeline.video)?;
    let video_path: &Path = &video_path;

    // More than one clip: joined as they are (the build refuses clips that would need a transcode).
    if !timeline.more_video.is_empty()
        || !timeline.video_trims.is_empty()
        || timeline.has_video_gaps()
        || passes_through(project, video_path)
    {
        scan_passthrough(project, timeline, probe, scan)
    } else {
        scan_transcode(project, timeline, video_path, probe, scan)
    }
}

/// Add passthrough video and audio file sizes to the scan.
fn scan_passthrough(
    project: &Project,
    timeline: &Timeline,
    probe: &dyn Fn(&Path) -> Result<f64, DvdError>,
    scan: &mut Scan,
) -> Result<(), DvdError> {
    let video_path = asset_path(project, timeline.video)?;
    let video_path: &Path = &video_path;
    // M6.496: how long the timeline plays, for its sound.
    let timeline_seconds = timeline_play_seconds(project, timeline, probe);
    let mut transcodes = false;
    for (index, video) in timeline.videos().into_iter().enumerate() {
        let path = asset_path(project, video)?;
        let path: &Path = &path;
        if passes_through(project, path) {
            // A container's video is its MPEG-2 alone.
            let found = container(path, project.settings.standard);
            let video_bytes = match found.as_ref().and_then(|found| found.video.as_ref()) {
                Some(plan) => plan.bytes,
                None => file_size(path)?,
            };
            scan.passthrough_bits = add_bits(scan.passthrough_bits, video_bytes)?;
        } else {
            // A clip of a joined timeline that needs a transcode: its picture takes part of the bitrate budget (the
            // part it is trimmed to: the rest of the transcode is not on the disc, M6.409). M6.496: one with a rate
            // of its own (or the timeline's first video's, as the join gives it to every clip) takes that much of the
            // disc, as a title of its own does; it was counted in the shared budget.
            let seconds = trimmed_seconds(
                positive_seconds(probe(path)?)?,
                timeline.video_trim(index),
                project.settings.standard,
            );
            match fixed_video_bitrate(project, video)
                .or_else(|| fixed_video_bitrate(project, timeline.video))
            {
                Some(fixed) => {
                    // `as` saturates; bits of a clip.
                    let bits = (seconds * f64::from(fixed)).ceil() as u64;
                    scan.passthrough_bits = scan.passthrough_bits.saturating_add(bits);
                }
                None => scan.transcode_seconds += seconds,
            }
            scan.transcode_count = scan
                .transcode_count
                .checked_add(1)
                .ok_or_else(|| DvdError::Invalid("too many timelines".to_string()))?;
            transcodes = true;
        }
    }

    // M6.502: transcoded clips share the mux rate with the timeline's sound, as a title of one video does: the
    // encoder's maximum leaves it room. Without it, the clips were made for 9.8 Mbit/s beside the sound, more than
    // the mux carries, and a long loud passage failed the build after the whole transcode.
    if transcodes {
        let secs = match timeline_seconds.filter(|secs| *secs > 0.0) {
            Some(secs) => secs,
            None => positive_seconds(probe(video_path)?)?,
        };
        let sound = title_sound(project, timeline, secs)?;
        scan.largest_audio_bitrate = scan.largest_audio_bitrate.max(sound.playing);
    }

    // The whole timeline's length (M6.496: it was its first clip's).
    let seconds = || match timeline_seconds.filter(|secs| *secs > 0.0) {
        Some(secs) => Ok(secs),
        None => positive_seconds(probe(video_path)?),
    };
    for track in &timeline.audio {
        let audio_path = asset_path(project, track.asset)?;
        let audio_path: &Path = &audio_path;
        let kind = audio_kind(audio_path, project.settings.kind);
        // (DTS taken out of a video counts by its own rate, M6.1040; M6.1073: and out of a file of DTS-HD, whose size is
        // not its core's.)
        let is_dts_inside = !is_plain_dts(audio_path, kind)
            && crate::dts_track::disc_dts(audio_path, track.stream).is_some();
        let whole = track.is_whole() && track.stream == 0 && !is_dts_inside;
        let bits = match kind {
            AudioKind::Ac3 | AudioKind::Dts | AudioKind::Wav if whole => {
                let bytes = file_size(audio_path)?;
                bits_in_title(bytes, file_rate(project, audio_path), timeline_seconds)?
            }
            AudioKind::Transcode
                if whole && let Some(sound) = container_ac3(project, audio_path) =>
            {
                bits_in_title(sound.bytes, Some(sound.rate), timeline_seconds)?
            }
            // M6.868: every clip of the track, joined with silence between them (the first one's file alone was
            // counted). M6.985: and any sound that is converted, moved or trimmed as a converted title's: PCM and
            // MPEG audio by their own rates (they were counted as Dolby Digital), each to where it ends.
            _ => {
                let secs = seconds()?;
                bits_for_seconds(secs, track_sound(project, track, secs)?.average)?
            }
        };
        scan.passthrough_bits = scan.passthrough_bits.saturating_add(bits);
        if let Ok(secs) = seconds()
            && let Ok(sound) = track_sound(project, track, secs)
        {
            scan.empty_bits += f64::from(sound.empty) * secs;
        }
    }
    // M6.985: one clip without an audio track plays its file's own sound, which was not counted.
    if timeline.audio.is_empty() && timeline.more_video.is_empty() {
        let bits = match container_ac3(project, video_path) {
            Some(sound) => bits_in_title(sound.bytes, Some(sound.rate), timeline_seconds)?,
            None if disccraft_transcode::probe_video(video_path)
                .is_ok_and(|probe| probe.has_audio) =>
            {
                let secs = seconds()?;
                let sound = own_sound_rate(project, timeline, secs)?;
                scan.empty_bits += f64::from(sound.empty) * secs;
                bits_for_seconds(secs, sound.average)?
            }
            None => 0,
        };
        scan.passthrough_bits = scan.passthrough_bits.saturating_add(bits);
    }

    Ok(())
}

/// How long `timeline` plays: its clips as trimmed and the gaps before them (M6.496); `None` when a clip's length
/// cannot be read.
fn timeline_play_seconds(
    project: &Project,
    timeline: &Timeline,
    probe: &dyn Fn(&Path) -> Result<f64, DvdError>,
) -> Option<f64> {
    clip_spans(project, timeline, probe)
        .map(|spans| spans.last().map_or(0.0, |span| span.1 + span.2))
}

/// Where each clip of `timeline` plays (M6.498): (the clip's video, its start on the timeline and its length, in
/// seconds), the gaps before them counted; `None` when a clip's length cannot be read.
fn clip_spans(
    project: &Project,
    timeline: &Timeline,
    probe: &dyn Fn(&Path) -> Result<f64, DvdError>,
) -> Option<Vec<(AssetId, f64, f64)>> {
    let frame_seconds = frame_ticks(project.settings.standard) as f64 / 254_016_000_000.0;
    let mut spans = Vec::new();
    let mut at = 0.0_f64;
    for (index, video) in timeline.videos().into_iter().enumerate() {
        let path = asset_path(project, video).ok()?;
        let seconds = probe(&path).ok().filter(|seconds| seconds.is_finite())?;
        let start = at + f64::from(timeline.video_gap(index)) * frame_seconds;
        let length = trimmed_seconds(
            seconds,
            timeline.video_trim(index),
            project.settings.standard,
        );
        spans.push((video, start, length));
        at = start + length;
    }
    Some(spans)
}

/// How long the part of a clip `seconds` long that `trim` keeps plays (its frames at the disc's rate).
fn trimmed_seconds(
    seconds: f64,
    trim: disccraft_project::ClipTrim,
    standard: VideoStandard,
) -> f64 {
    let frame = frame_ticks(standard) as f64 / 254_016_000_000.0;
    let start = f64::from(trim.start) * frame;
    let end = trim
        .end
        .map_or(seconds, |end| (f64::from(end) * frame).min(seconds));
    (end - start).max(0.0)
}

/// Add transcode duration and audio bitrate to the scan.
fn scan_transcode(
    project: &Project,
    timeline: &Timeline,
    video_path: &Path,
    probe: &dyn Fn(&Path) -> Result<f64, DvdError>,
    scan: &mut Scan,
) -> Result<(), DvdError> {
    let seconds = positive_seconds(probe(video_path)?)?;
    scan.transcode_count = scan
        .transcode_count
        .checked_add(1)
        .ok_or_else(|| DvdError::Invalid("too many timelines".to_string()))?;

    let sound = title_sound(project, timeline, seconds)?;
    scan.largest_audio_bitrate = scan.largest_audio_bitrate.max(sound.playing);
    scan.empty_bits += f64::from(sound.empty) * seconds;
    let audio_bitrate = sound.average;
    // A video with a bit rate of its own (M6.251) takes that much of the disc, whatever is left for the others.
    if let Some(fixed) = fixed_video_bitrate(project, timeline.video) {
        // `as` saturates; bits of a title.
        let bits = (seconds * (f64::from(fixed) + f64::from(audio_bitrate))).ceil() as u64;
        scan.passthrough_bits = scan.passthrough_bits.saturating_add(bits);
        return Ok(());
    }
    scan.transcode_seconds += seconds;
    scan.audio_bits += f64::from(audio_bitrate) * seconds;
    Ok(())
}

/// Add slideshow durations to the scan as transcoded material with one LPCM track.
fn scan_slideshows(project: &Project, scan: &mut Scan) -> Result<(), DvdError> {
    for slideshow in project.slideshows.values() {
        if slideshow.slides.is_empty() {
            return Err(DvdError::Invalid("slideshow has no slides".to_string()));
        }

        let seconds = slideshow_seconds(project, slideshow)?;
        scan.transcode_seconds += seconds;
        if !scan.transcode_seconds.is_finite() {
            return Err(DvdError::Invalid("slideshow duration overflow".to_string()));
        }

        scan.transcode_count = scan
            .transcode_count
            .checked_add(1)
            .ok_or_else(|| DvdError::Invalid("too many slideshows".to_string()))?;

        scan.largest_audio_bitrate = scan.largest_audio_bitrate.max(AC3_STEREO_BITRATE);
        scan.audio_bits += f64::from(AC3_STEREO_BITRATE) * seconds;

        if !scan.audio_bits.is_finite() {
            return Err(DvdError::Invalid("audio bitrate overflow".to_string()));
        }
    }

    Ok(())
}

/// How long a slideshow plays: M6.874: as built, so that a few slides stretched to an hour of music count as the hour
/// (they had counted as their own lengths, and the titles were coded too big for the disc). Without its sound file it
/// is the slides' own.
fn slideshow_seconds(project: &Project, slideshow: &Slideshow) -> Result<f64, DvdError> {
    let mut own = 0.0_f64;
    for slide in &slideshow.slides {
        own += slide_seconds(slide.duration)?;
    }
    let built = effective_slide_durations(project, slideshow).map(|durations| {
        durations
            .iter()
            .map(|duration| duration.0 as f64)
            .sum::<f64>()
    });
    Ok(built.map_or(own, |ticks| ticks / TICKS_PER_SECOND_F64))
}

/// Convert a slide duration to seconds.
fn slide_seconds(duration: Tick) -> Result<f64, DvdError> {
    if duration.0 < 0 {
        return Err(DvdError::Invalid("slide duration is negative".to_string()));
    }

    let seconds = duration.0 as f64 / TICKS_PER_SECOND as f64;
    if !seconds.is_finite() || seconds <= 0.0 {
        return Err(DvdError::Invalid("slide duration out of range".to_string()));
    }

    Ok(seconds)
}

/// Reject non-positive or non-finite durations.
fn positive_seconds(seconds: f64) -> Result<f64, DvdError> {
    if seconds.is_finite() && seconds > 0.0 {
        Ok(seconds)
    } else {
        Err(DvdError::Invalid(
            "video duration must be positive".to_string(),
        ))
    }
}

/// The bits a second a title's sound takes (M6.868).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SoundRate {
    /// While it plays: what the video beside it has to leave free.
    pub(crate) playing: u32,
    /// On the average of the whole title, where a sound that ends before the video leaves the rest to it.
    pub(crate) average: u32,
    /// M6.1037: while it plays, with what a DVD's packs leave empty beside its frames: what it takes of the mux rate.
    pub(crate) packed: u32,
    /// On the average of the whole title, what its packs leave empty.
    pub(crate) empty: u32,
}

impl SoundRate {
    /// Of sound that goes on as long as the title, or is made to.
    fn steady(rate: u32) -> Self {
        Self::for_part(rate, 1.0)
    }

    /// Of sound of `rate` bits a second that fills `share` of the title ([`track_share`]).
    fn for_part(rate: u32, share: f64) -> Self {
        Self {
            playing: rate,
            // `as` saturates; no more than the rate.
            average: (f64::from(rate) * share).ceil() as u32,
            packed: rate,
            empty: 0,
        }
    }

    /// The same, of sound whose packs take as much of the mux rate as `packed` says of its own.
    fn packed_as(self, packed: fn(u32) -> u32) -> Self {
        self.in_packs_of(self.playing, packed(self.playing))
    }

    /// The same, of sound of `rate` bits a second whose packs take `packed` of the mux rate.
    fn in_packs_of(self, rate: u32, packed: u32) -> Self {
        let empty = u64::from(packed.saturating_sub(rate)).saturating_mul(u64::from(self.average));
        Self {
            packed,
            empty: u32::try_from(empty / u64::from(rate.max(1))).unwrap_or(u32::MAX),
            ..self
        }
    }

    /// Of `bytes` of sound whose frames are of `rate` bits a second, in a title of `seconds`. It was counted as its
    /// bytes over the title's time alone: the video beside a sound that ends early was coded at a rate the multiplexer
    /// cannot send with it, and a sound longer than the title, the rest of which is left off, took the video's room (or
    /// stopped the build).
    fn of_file(bytes: u64, rate: Option<u32>, seconds: f64) -> Result<Self, DvdError> {
        let bits = bits_in_title(bytes, rate, Some(seconds))?;
        let average = bits as f64 / seconds;
        if !average.is_finite() || average > f64::from(u32::MAX) {
            return Err(DvdError::Invalid("audio bitrate overflow".to_string()));
        }
        // Inside `u32` (checked above).
        let average = average as u32;
        // (One as long as the title keeps the rate it was always counted at: the video made beside it stays good.)
        let as_long = rate.is_none_or(|rate| f64::from(average) >= f64::from(rate) * AS_LONG);
        let playing = rate.filter(|_| !as_long).unwrap_or(average);
        Ok(Self {
            playing,
            average,
            packed: rate.unwrap_or(playing),
            empty: 0,
        })
    }
}

/// The share of the title a sound covers that is taken for as long as it.
const AS_LONG: f64 = 0.99;

/// The bits of `bytes` of sound, of `rate` bits a second, that go on the disc in a title of `seconds`: what plays past
/// its end is left off.
fn bits_in_title(bytes: u64, rate: Option<u32>, seconds: Option<f64>) -> Result<u64, DvdError> {
    let bits = bytes
        .checked_mul(8)
        .ok_or_else(|| DvdError::Invalid("audio size overflow".to_string()))?;
    let title = rate
        .zip(seconds.filter(|seconds| seconds.is_finite() && *seconds > 0.0))
        .map(|(rate, seconds)| f64::from(rate) * seconds)
        .filter(|title| bits as f64 * AS_LONG > *title);
    // `as` saturates; less than the file's own bits here.
    Ok(title.map_or(bits, |title| title.ceil() as u64))
}

/// The bit rate of a sound file that goes on the disc as it is, as its first frame or its header has it.
fn file_rate(project: &Project, path: &Path) -> Option<u32> {
    match audio_kind(path, project.settings.kind) {
        AudioKind::Ac3 => ac3_rate(path),
        AudioKind::Dts => {
            let (rate, packed) = dts_rates(path)?;
            Some(match project.settings.kind {
                DiscKind::Dvd => packed,
                DiscKind::BluRay => rate,
            })
        }
        AudioKind::Wav => wav_bitrate(path, project.settings.kind),
        AudioKind::Transcode => None,
    }
}

/// The bit rate of the DTS file `path`, as its first frame says, and what it takes of a DVD's mux rate.
fn dts_rates(path: &Path) -> Option<(u32, u32)> {
    use disccraft_psmux::es::dts;
    let head = read_head(path)?;
    let rate = dts::first_frame_bit_rate_kbps(&head)?.checked_mul(1000)?;
    let frame = dts::first_frame(&head)?;
    Some((rate, disccraft_psmux::mux::packed_dts_rate(rate, frame)))
}

/// The bit rate of the Dolby Digital file `path`, as its first frame says.
fn ac3_rate(path: &Path) -> Option<u32> {
    static KNOWN: Answers<(), Option<u32>> = Answers::new();
    let look = || {
        let kbps = disccraft_psmux::es::ac3::first_frame_bit_rate_kbps(&read_head(path)?);
        Some(kbps.and_then(|kbps| kbps.checked_mul(1000)))
    };
    KNOWN.of(path, (), look).flatten()
}

/// What the sound of `timeline`, which plays for `seconds`, takes.
pub(crate) fn title_sound(
    project: &Project,
    timeline: &Timeline,
    seconds: f64,
) -> Result<SoundRate, DvdError> {
    // The video's own soundtrack, transcoded to AC-3 (or kept as PCM, as its asset asks).
    if timeline.audio.is_empty() {
        return own_sound_rate(project, timeline, seconds);
    }
    let mut total = SoundRate::default();
    for track in &timeline.audio {
        let sound = track_sound(project, track, seconds)?;
        let add = |one: u32, other: u32| {
            one.checked_add(other)
                .ok_or_else(|| DvdError::Invalid("audio bitrate exceeds u32".to_string()))
        };
        total = SoundRate {
            playing: add(total.playing, sound.playing)?,
            average: add(total.average, sound.average)?,
            packed: add(total.packed, sound.packed)?,
            empty: add(total.empty, sound.empty)?,
        };
    }
    Ok(total)
}

/// The share of a title of `seconds` that the sound of `track` fills: up to the end of its last clip (the silence in
/// front of its clips is written). M6.985: PCM, sound that is converted and a track of several clips were counted to
/// the title's end, though nothing follows them on the disc: a short 5.1 WAV under a long title took the room of twice
/// the video. 1 when the sound is as long as the title, or a file's length cannot be read.
fn track_share(project: &Project, track: &disccraft_project::AudioTrack, seconds: f64) -> f64 {
    if !(seconds.is_finite() && seconds > 0.0) {
        return 1.0;
    }
    let Some(end) = track_end(project, track) else {
        return 1.0;
    };
    let share = end / seconds;
    if share < AS_LONG { share } else { 1.0 }
}

/// When the last clip of `track` ends, in seconds of the title; `None` when a file's length cannot be read.
fn track_end(project: &Project, track: &disccraft_project::AudioTrack) -> Option<f64> {
    let standard = project.settings.standard;
    let frame = frame_ticks(standard) as f64 / 254_016_000_000.0;
    let mut end = 0.0_f64;
    for (_, clip) in track.clips() {
        // A clip with an out point needs no look at its file.
        let file = match clip.trim_end {
            Some(_) => f64::INFINITY,
            None => sound_seconds(project, clip.asset)?,
        };
        let trim = disccraft_project::ClipTrim {
            start: clip.trim_start,
            end: clip.trim_end,
        };
        let start = f64::from(clip.start) * frame;
        end = end.max(start + trimmed_seconds(file, trim, standard));
    }
    Some(end)
}

/// How long the sound of `asset` plays: a video's as long as its video.
fn sound_seconds(project: &Project, asset: AssetId) -> Option<f64> {
    let path = asset_path(project, asset).ok()?;
    let kind = project.assets.get(&asset)?.kind;
    let seconds = if kind == disccraft_project::AssetKind::Video {
        probe_seconds(&path)
    } else {
        // (M6.1073: DTS has no decoder to tell its length.)
        disccraft_transcode::dts_seconds(&path)
            .map_or_else(|| disccraft_transcode::probe_audio_seconds(&path), Ok)
    };
    seconds
        .ok()
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
}

/// What one audio track of a title that plays for `seconds` takes.
fn track_sound(
    project: &Project,
    track: &disccraft_project::AudioTrack,
    seconds: f64,
) -> Result<SoundRate, DvdError> {
    let path = asset_path(project, track.asset)?;
    let path: &Path = &path;
    let kind = audio_kind(path, project.settings.kind);
    // M6.1040: DTS keeps its rate, moved, trimmed, joined or out of a video (a whole DTS file counts below).
    // M6.1037: on a DVD at what its packs take all along, so that they leave nothing more to count.
    if let DtsTrack::All(sound) = crate::dts_track::of_track(project, track)
        && !(is_plain_dts(path, kind) && track.is_whole())
    {
        let rate = crate::dts_track::bit_rate(sound, project.settings.kind);
        return Ok(SoundRate::for_part(
            rate,
            track_share(project, track, seconds),
        ));
    }
    let container = (kind == AudioKind::Transcode)
        .then(|| container_ac3(project, path))
        .flatten();
    // A moved clip is made Dolby Digital; 24-bit / 96 kHz PCM goes on a DVD as it is, at its own rate. A sound
    // that is converted is LPCM when its asset asks for PCM.
    let converted = !track.is_whole()
        || !track.more.is_empty()
        || (kind == AudioKind::Transcode
            && container.is_none()
            && wav_is_fine_lpcm(path, project.settings.kind).is_none());
    // A track of several clips that are not all WAV is joined as Dolby Digital (M6.308): it counts so
    // (M6.346), not as the LPCM of its first clip's WAV. M6.725: at 448 kbit/s when a clip is 5.1, or at a
    // Dolby Digital clip's own rate when it is more (clips of one form are joined by their frames).
    let mixed = !track.more.is_empty() && !all_wav(project, track);
    let as_it_is = blu_ray_flac(project, track, path)
        .map(BluRayFlac::bitrate)
        .or_else(|| wav_is_fine_lpcm(path, project.settings.kind))
        .map(|rate| (rate, packed_lpcm_rate as fn(u32) -> u32))
        .or_else(|| dvd_mp2(path, project).map(|rate| (rate, packed_mpeg_rate as _)));
    let for_its_part = |rate: u32| SoundRate::for_part(rate, track_share(project, track, seconds));
    let lpcm = |rate: u32| for_its_part(rate).packed_as(packed_lpcm_rate);
    Ok(match as_it_is {
        _ if converted && wants_pcm(project, track.asset) => lpcm(converted_lpcm_bitrate(
            track_converted_channels(project, track),
        )),
        _ if mixed => for_its_part(mixed_track_bitrate(project, track)),
        Some((bitrate, packed)) if track.is_whole() => for_its_part(bitrate).packed_as(packed),
        _ => match (kind, container) {
            // A program or transport stream's AC-3 that goes on the disc as it is counts at its own rate (M6.985: moved
            // or trimmed, it is converted).
            (AudioKind::Transcode, Some(sound)) if track.is_whole() && track.stream == 0 => {
                SoundRate::of_file(sound.bytes, Some(sound.rate), seconds)?
            }
            (AudioKind::Ac3 | AudioKind::Dts, _) => {
                let rate = file_rate(project, path);
                let file = SoundRate::of_file(file_size(path)?, rate, seconds)?;
                let file = match kind {
                    AudioKind::Dts => dts_rates(path)
                        .map_or(file, |(rate, packed)| file.in_packs_of(rate, packed)),
                    _ => file,
                };
                match rate.filter(|_| !track.is_whole()).map(for_its_part) {
                    // M6.985: the silence in front of a moved one counts, what is cut off a trimmed one does not.
                    Some(part) if part.average < part.playing || file.average < file.playing => {
                        part
                    }
                    _ => file,
                }
            }
            // M6.725: a WAV used as it is at its own rate (its channels: it was counted as stereo); one moved or
            // trimmed is converted, 5.1 for five to eight channels.
            (AudioKind::Wav, _) if track.is_whole() && track.more.is_empty() => lpcm(
                wav_bitrate(path, project.settings.kind)
                    .unwrap_or(LPCM_STEREO_BITRATE)
                    .max(LPCM_STEREO_BITRATE),
            ),
            (AudioKind::Wav, _) => lpcm(converted_lpcm_bitrate(track_converted_channels(
                project, track,
            ))),
            (AudioKind::Transcode, _) => for_its_part(converted_ac3_bitrate(
                track_converted_channels(project, track),
            )),
        },
    })
}

/// The bit rate of the Dolby Digital a conversion makes of sound of `channels` channels as
/// [`disccraft_transcode::converted_channels`] counts them (M6.725): 448 kbit/s for 5.1, else 192.
fn converted_ac3_bitrate(channels: u16) -> u32 {
    if channels > 2 {
        AC3_FIVE_ONE_BITRATE
    } else {
        AC3_STEREO_BITRATE
    }
}

/// The bit rate of the 48 kHz 16-bit LPCM a conversion of `channels` channels is (M6.725): 1.536 Mbit/s stereo,
/// 4.608 Mbit/s 5.1.
fn converted_lpcm_bitrate(channels: u16) -> u32 {
    LPCM_STEREO_BITRATE / 2 * u32::from(channels.max(2))
}

/// The channels the conversion of `track`'s sound has: its file's sound stream's ([`disccraft_transcode::
/// converted_channels`]), or of several clips the most of theirs (the joined sound has the most, M6.725).
fn track_converted_channels(project: &Project, track: &disccraft_project::AudioTrack) -> u16 {
    let stream = track.stream as usize;
    track
        .clips()
        .iter()
        .filter_map(|(_, clip)| asset_path(project, clip.asset).ok())
        .map(|path| {
            // A clip's file with fewer streams plays its first (`audio_clip_sequence`): both are counted.
            let channels = disccraft_transcode::converted_channels(&path, stream);
            if stream == 0 {
                channels
            } else {
                channels.max(disccraft_transcode::converted_channels(&path, 0))
            }
        })
        .max()
        .unwrap_or(2)
}

/// The bit rate of a track of several clips joined as Dolby Digital: the conversion's ([`converted_ac3_bitrate`] of
/// the most channels of the clips), or a Dolby Digital clip's own rate when it is more (clips of one form are joined
/// by their frames, `ac3_clip_sequence`).
fn mixed_track_bitrate(project: &Project, track: &disccraft_project::AudioTrack) -> u32 {
    let own = track
        .clips()
        .iter()
        .filter_map(|(_, clip)| asset_path(project, clip.asset).ok())
        .filter(|path| audio_kind(path, project.settings.kind) == AudioKind::Ac3)
        .filter_map(|path| ac3_rate(&path))
        .max()
        .unwrap_or(0);
    converted_ac3_bitrate(track_converted_channels(project, track)).max(own)
}

/// The bit rate of a timeline's own soundtrack (its video's sound, without audio tracks): the conversion's (M6.725:
/// 448 kbit/s for 5.1, else 192; LPCM as its asset asks), or for a Blu-ray title encoded in HD, which keeps a program or
/// transport stream's Dolby Digital as it is (`prepare_title_sound`), that one's own rate (its file is not opened to
/// count its channels: a Blu-ray's clip is read through to be opened).
fn own_sound_rate(
    project: &Project,
    timeline: &Timeline,
    seconds: f64,
) -> Result<SoundRate, DvdError> {
    let video = asset_path(project, timeline.video)?;
    if wants_pcm(project, timeline.video) {
        let channels = disccraft_transcode::converted_channels(&video, 0);
        let sound = SoundRate::steady(converted_lpcm_bitrate(channels));
        return Ok(sound.packed_as(packed_lpcm_rate));
    }
    if project.settings.bd_encodes_titles()
        && timeline.more_video.is_empty()
        && let Some(sound) = container_ac3(project, &video)
    {
        let own = SoundRate::of_file(sound.bytes, Some(sound.rate), seconds)?;
        return Ok(SoundRate {
            playing: own.playing.max(AC3_STEREO_BITRATE),
            average: own.average.max(AC3_STEREO_BITRATE),
            packed: own.packed.max(AC3_STEREO_BITRATE),
            empty: own.empty,
        });
    }
    let channels = disccraft_transcode::converted_channels(&video, 0);
    Ok(SoundRate::steady(converted_ac3_bitrate(channels)))
}

/// The bits of sound at `bitrate` for a duration in seconds.
fn bits_for_seconds(seconds: f64, bitrate: u32) -> Result<u64, DvdError> {
    if !seconds.is_finite() || seconds < 0.0 {
        return Err(DvdError::Invalid(
            "audio duration must be finite".to_string(),
        ));
    }

    let bits = f64::from(bitrate) * seconds;
    if !bits.is_finite() || bits > u64::MAX as f64 {
        return Err(DvdError::Invalid("audio bitrate overflow".to_string()));
    }

    // Finite and within u64 (checked above), so the cast is exact up to rounding.
    Ok(bits.ceil() as u64)
}

/// The bit rate `video_bitrate` of a DVD's titles, or the lower one at which they fit it with what the packs of their sound
/// leave empty (M6.1038): the reserve of [`capacity_bits`] is for what multiplexing adds to full ones, and an hour with
/// 5.1 PCM, or two and a half with stereo, came out larger than the disc. What fits keeps its rate, and the videos made
/// at it.
fn beside_empty_packs(
    project: &Project,
    probe: &dyn Fn(&Path) -> Result<f64, DvdError>,
    (scan, capacity_bits, video_bitrate): (&Scan, u64, u32),
) -> Result<u32, DvdError> {
    if project.settings.kind != DiscKind::Dvd || scan.empty_bits <= 0.0 {
        return Ok(video_bitrate);
    }
    let capacity = project.settings.capacity.bytes();
    let seconds = played_seconds(project, probe);
    // (Bits.)
    let sound = scan.passthrough_bits as f64 + scan.audio_bits;
    let full = sound + scan.empty_bits + scan.transcode_seconds * f64::from(video_bitrate);
    // `as` saturates; bytes of a disc.
    let full = (full / 8.0) as u64;
    let extras = Extras::of(project, probe);
    let disc = [mux_bytes(full, seconds), extras.menu_bytes]
        .into_iter()
        .chain([extras.subtitle_bytes, rom_bytes(project)?])
        .fold(full, u64::saturating_add);
    if disc <= capacity {
        return Ok(video_bitrate);
    }
    // All the disc but the menus, the subtitles and the ROM content in their steps, and 0.2 % for the .IFO files and the
    // file system; less the NAV packs, in full packs.
    let room = capacity_bits as f64 + capacity as f64 * 8.0 * (RESERVE - 0.002);
    let streams = (room - mux_bytes(0, seconds) as f64 * 8.0) / (1.0 + 32.0 / 2016.0);
    let video = (streams - sound - scan.empty_bits) / scan.transcode_seconds;
    // `as` saturates; no more than the rate. (Where even the lowest is too much, the Project Check says how much.)
    Ok(video_bitrate.min(video.max(LOWEST_FITTED) as u32))
}

/// Allocate the remaining bitrate to video after passthrough and audio.
fn allocate_video_bitrate(
    capacity_bits: u64,
    scan: &Scan,
    max_bitrate: u32,
) -> Result<u32, DvdError> {
    if !scan.transcode_seconds.is_finite() || scan.transcode_seconds <= 0.0 {
        return Err(DvdError::Invalid("transcode duration overflow".to_string()));
    }
    if !scan.audio_bits.is_finite() {
        return Err(DvdError::Invalid("audio bitrate overflow".to_string()));
    }

    let remaining_bits = capacity_bits
        .checked_sub(scan.passthrough_bits)
        .ok_or_else(|| DvdError::Invalid("passthrough media exceeds disc capacity".to_string()))?;

    let total_bits_per_second = remaining_bits as f64 / scan.transcode_seconds;
    let average_audio_bitrate = scan.audio_bits / scan.transcode_seconds;
    let video_bitrate = total_bits_per_second - average_audio_bitrate;

    if !video_bitrate.is_finite() || video_bitrate < LOWEST_FITTED {
        return Err(DvdError::Invalid(format!(
            "the timelines are too long for the disc capacity ({:.0} s at {:.0} kbit/s)",
            scan.transcode_seconds,
            video_bitrate / 1_000.0
        )));
    }

    let capped = video_bitrate.min(f64::from(max_bitrate));

    if capped >= 8_000_000.0 {
        return Ok(8_000_000);
    }

    u32::try_from(capped as u64)
        .map_err(|_| DvdError::Invalid("video bitrate overflow".to_string()))
}

/// Add a byte size converted to bits with checked arithmetic.
fn add_bits(total: u64, bytes: u64) -> Result<u64, DvdError> {
    let bits = bytes
        .checked_mul(8)
        .ok_or_else(|| DvdError::Invalid("asset size overflow".to_string()))?;

    total
        .checked_add(bits)
        .ok_or_else(|| DvdError::Invalid("passthrough size overflow".to_string()))
}

/// The video of a timeline with more than one clip: the clips' elementary streams one after another, as one file
/// in the cache (a clip's sequence end code is left out, so the stream runs on into the next clip). Every clip
/// must be an MPEG-2 elementary stream of the disc's standard that is used as it is. M6.1036: as `budget` says, with the
/// pictures where they meet made small enough to be sent in time ([`joins`]).
///
/// # Errors
///
/// [`DvdError::Unsupported`] when a clip would need a transcode.
fn joined_clips(
    project: &Project,
    timeline: &Timeline,
    cache_dir: &Path,
    budget: &Budget,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<PathBuf, DvdError> {
    let mut seed = fnv1a64(b"joined clips", FNV_OFFSET);
    let mut clips = Vec::new();
    let mut joined_size: Option<(u16, bool)> = None;
    let in_gaps = marks_in_gaps(project, timeline);
    // The clips that are part of the file with the one before them.
    let mut taken = 0;
    for (index, video) in timeline.videos().into_iter().enumerate() {
        if index < taken {
            continue;
        }
        let source = asset_path(project, video)?;
        let source: &Path = &source;
        let mut trim = timeline.video_trim(index);
        // M6.990: clips used as they are that are one part of their file are cut out of it as one: the GOP the cut is at,
        // an open one, stays as it is (it was closed, the I picture shown in place of those before it).
        if passes_through(project, source) {
            let (count, all) = timeline.video_stretch(index);
            trim = all;
            taken = index.saturating_add(count);
        }
        // The frames a clip of film with pulldown plays on the timeline (M6.811), and whether its trim counts pictures.
        let mut film_frames = None;
        let mut count = Count::Frames;
        let mut made = None;
        // A clip that needs a transcode is transcoded on its own (as a timeline of that one video would be), and
        // its result is joined. Its whole file is transcoded, with closed GOPs starting on the trim's frames
        // ([`asset_gop_starts`]), and the trim is cut out of it as out of a stream used as it is (M6.409).
        let path: PathBuf = if passes_through(project, source) {
            let path = passthrough_video(source, project.settings.standard, cache_dir)?;
            // M6.812: the film of a stream used as it is (a film DVD's VOB) too.
            if let Some(frames) = pulldown_frames(&path)? {
                let end = trim.end.map_or(frames, |end| u64::from(end).min(frames));
                film_frames = Some(end.saturating_sub(u64::from(trim.start)));
            }
            path
        } else {
            // The clip alone, without the timeline's gaps (M6.409: kept, they made it a joined timeline again, which
            // came back here until the stack ran out).
            let mut one = timeline.clone();
            one.video = video;
            one.more_video.clear();
            one.video_trims.clear();
            one.video_gaps.clear();
            // The trim in the transcode's pictures (a film transcode's are 23.976 a second).
            if film_of(project, source) {
                film_frames = clip_frames(project, source, trim);
                trim = film_trim(trim);
                count = Count::Pictures;
            }
            if budget.mended {
                let budget = timeline_budget(project, &one, budget);
                let form = (
                    one.wide(&project.settings),
                    asset_gop_starts(project, source),
                );
                made = Some(joins::Made {
                    input: source.to_path_buf(),
                    options: title_options(project, source, &budget, form),
                    first: u64::from(trim.start),
                });
            }
            prepare_title(project, &one, cache_dir, budget, progress)?.video_path
        };
        let metadata = fs::metadata(&path).map_err(|err| crate::io_error(&path, err))?;
        let (secs, nanos) = modified_time(&metadata)?;
        seed = fnv1a64(absolute_path_string(&path).as_bytes(), seed);
        seed = fnv1a64(metadata.len().to_string().as_bytes(), seed);
        seed = fnv1a64(secs.to_string().as_bytes(), seed);
        seed = fnv1a64(nanos.to_string().as_bytes(), seed);
        seed = fnv1a64(
            format!("trim:{}:{:?}", trim.start, trim.end).as_bytes(),
            seed,
        );
        // M6.780: an open GOP that starts a trimmed clip is closed.
        if trim.start > 0 {
            seed = fnv1a64(b"closed", seed);
        }
        // M6.811: the pulldown of a film clip is its own here (the keys of the others stay as they were).
        if let Some(frames) = film_frames {
            seed = fnv1a64(format!("film:{frames}").as_bytes(), seed);
        }
        // The clips of one title share a picture size and coding (a title has one: MPEG-1 video is joined only to
        // MPEG-1, M6.350); a gap's black is made at full size.
        let (size, mpeg1) = if passes_through(project, source) {
            (
                dvd_picture_size(source, project.settings.standard)
                    .or_else(|| container_video(source, project.settings.standard)?.size)
                    .unwrap_or((720, 0)),
                is_mpeg1_video(source),
            )
        } else {
            ((720, 0), false)
        };
        let first_size = *joined_size.get_or_insert((size.0, mpeg1));
        if first_size != (size.0, mpeg1) || (timeline.has_video_gaps() && size.0 != 720) {
            return Err(DvdError::Unsupported(format!(
                "timeline \"{}\": its video clips must have the same picture width and coding (MPEG-1 or \
                 MPEG-2; 720 wide when there are gaps between them)",
                timeline.name
            )));
        }
        let gap = timeline.video_gap(index);
        if gap > 0 {
            seed = fnv1a64(
                format!("gap:{gap}:{}", timeline.wide(&project.settings)).as_bytes(),
                seed,
            );
            // M6.837: the chapters in it (the keys of the others stay as they were).
            for mark in in_gaps.get(index).into_iter().flatten() {
                seed = fnv1a64(format!("mark:{mark}").as_bytes(), seed);
            }
        }
        clips.push((path, (trim, count), (index, gap), (film_frames, made)));
    }
    let mended = budget.mended.then(|| joins::Beside {
        sound: sound_beside(project, timeline).packed,
        subtitles: subtitle_packs(timeline),
    });
    if let Some(joins::Beside { sound, subtitles }) = mended {
        let mark = format!("mended beside {sound} and {subtitles}");
        seed = fnv1a64(mark.as_bytes(), seed);
    }
    seed = fnv1a64(CACHE_VERSION.as_bytes(), seed);
    let joined = crate::cache::file(cache_dir, &format!("{seed:016x}.joined.m2v"));
    // (M6.867: not one made before a clip of the last pictures of its file was closed, which no title starts with.)
    if joined.is_file()
        && disccraft_psmux::es::starts_whole(&read_head(&joined).unwrap_or_default())
    {
        return Ok(joined);
    }
    fs::create_dir_all(cache_dir).map_err(|err| crate::io_error(cache_dir, err))?;
    let part = crate::cache::file(
        cache_dir,
        &format!("{seed:016x}.joined.{}.part", part_number()),
    );
    let again = crate::cache::file(
        cache_dir,
        &format!("{seed:016x}.joined.{}.part", part_number()),
    );
    let last = clips.len().saturating_sub(1);
    let written = (|| -> Result<(), DvdError> {
        use std::io::{Seek, Write};
        let io = |err: std::io::Error| crate::io_error(&part, err);
        let file = fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&part)
            .map_err(io)?;
        let mut out = std::io::BufWriter::new(file);
        let mut pieces = Vec::new();
        for (index, (path, trim, (clip, gap), (film_frames, made))) in clips.into_iter().enumerate()
        {
            // The empty stretch in front of the clip plays black.
            let mut from = out.stream_position().map_err(io)?;
            if gap > 0 {
                let chapters = in_gaps.get(clip).map_or(&[][..], Vec::as_slice);
                let black = black_video(
                    (gap, chapters),
                    project.settings.standard,
                    timeline.wide(&project.settings),
                )?;
                out.write_all(&black).map_err(io)?;
                let start = std::mem::replace(&mut from, out.stream_position().map_err(io)?);
                pieces.push(joins::Piece {
                    bytes: start..from,
                    made: None,
                    film: None,
                });
            }
            write_clip(&path, trim, index == last, &mut out)?;
            let share = match trim.1 {
                Count::Frames => crate::film_pace::Share::AsTheyDo,
                Count::Pictures => crate::film_pace::Share::Evenly,
            };
            pieces.push(joins::Piece {
                bytes: from..out.stream_position().map_err(io)?,
                made,
                film: film_frames.map(|frames| (frames, share)),
            });
        }
        let mut file = out
            .into_inner()
            .map_err(|error| crate::io_error(&part, error.into_error()))?;
        pace_film(&mut file, &mut pieces).map_err(io)?;
        if let Some(beside) = mended {
            drop(file);
            let mut done = |fraction: f32| progress(&timeline.name, fraction);
            joins::mend(&part, &mut pieces, beside, &again, &mut done)?;
            fs::rename(&again, &part).map_err(io)?;
            let file = fs::File::options().read(true).write(true).open(&part);
            pace_film(&mut file.map_err(io)?, &mut pieces).map_err(io)?;
        }
        Ok(())
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&part);
        let _ = fs::remove_file(&again);
        return Err(error);
    }
    fs::rename(&part, &joined).map_err(|err| crate::io_error(&joined, err))?;
    Ok(joined)
}

/// Has the film among `pieces` of the joined video `file` shown for as long as its clips are ([`crate::film_pace`]). One
/// that is not stays as it was converted, whole.
fn pace_film(file: &mut fs::File, pieces: &mut [joins::Piece]) -> std::io::Result<()> {
    for piece in pieces {
        if let Some((frames, share)) = piece.film {
            let range = (piece.bytes.start, piece.bytes.end);
            if !crate::film_pace::pace(file, range, frames, share)? {
                piece.made = None;
            }
        }
    }
    Ok(())
}

/// What the sound tracks of `timeline` take while they play.
fn sound_beside(project: &Project, timeline: &Timeline) -> SoundRate {
    // (At their own rates, however long they play: those of a title without end.)
    let tracks = timeline.audio.iter();
    let sounds = tracks.filter_map(|track| track_sound(project, track, f64::INFINITY).ok());
    sounds.fold(SoundRate::default(), |sum, sound| SoundRate {
        playing: sum.playing.saturating_add(sound.playing),
        average: sum.average.saturating_add(sound.average),
        packed: sum.packed.saturating_add(sound.packed),
        empty: sum.empty.saturating_add(sound.empty),
    })
}

/// The most frames of black one gap is encoded as (three hours of NTSC; a longer gap is refused).
const MAX_GAP_FRAMES: u32 = 30 * 60 * 60 * 3;

/// `frames` pictures of black as an MPEG-2 elementary stream of the disc's standard (closed GOPs, its own sequence
/// header, no sequence end code): what plays in a gap between video clips. A GOP starts at each of the frames
/// `gop_starts` (a chapter in the gap, whose cell starts there).
fn black_video(
    (frames, gop_starts): (u32, &[u32]),
    standard: VideoStandard,
    wide: bool,
) -> Result<Vec<u8>, DvdError> {
    use disccraft_mpeg2venc::Frame420;
    use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig};
    if frames > MAX_GAP_FRAMES {
        return Err(DvdError::Unsupported(
            "a gap between video clips is too long".to_string(),
        ));
    }
    let (standard, height, gop_size) = match standard {
        VideoStandard::Ntsc => (disccraft_mpeg2venc::Standard::Ntsc, 480_u16, 15_u16),
        VideoStandard::Pal => (disccraft_mpeg2venc::Standard::Pal, 576, 12),
    };
    let encode = |error: disccraft_mpeg2venc::EncodeError| DvdError::Invalid(error.0);
    let mut encoder = Encoder::new(EncoderConfig {
        standard,
        gop_size,
        bitrate: 1_000_000,
        max_bitrate: 8_000_000,
        wide,
        format: disccraft_mpeg2venc::encoder::Format::Sd,
        pulldown: false,
    })
    .map_err(encode)?;
    let (width, luma) = (720_u16, usize::from(height) * 720);
    let black = Frame420 {
        width,
        height,
        y: vec![16; luma],
        cb: vec![128; luma / 4],
        cr: vec![128; luma / 4],
    };
    let mut stream = Vec::new();
    // Counted from the last GOP's start, as the encoder counts them on its own.
    let mut in_gop = 0_u16;
    for frame in 0..frames {
        let starts = in_gop >= gop_size || gop_starts.contains(&frame);
        in_gop = if starts { 1 } else { in_gop.saturating_add(1) };
        let coded = encoder.encode_frame_gop(&black, starts);
        stream.extend_from_slice(&coded.map_err(encode)?);
    }
    Ok(stream)
}

/// Writes the trimmed part of the MPEG-2 elementary stream at `path` to `out`: the headers before its first GOP
/// (every clip brings its own sequence header), then the GOPs from the trim's start up to its end. A sequence end
/// code is left out unless this is the last clip (it would end the stream there). An open GOP that starts a trimmed
/// clip is closed ([`crate::open_start`], M6.780: its leading B pictures need the GOP before it, which is gone, and a
/// title cannot start with one: the build stopped), or marked as a broken link when it cannot be.
fn write_clip(
    path: &Path,
    (trim, count): (disccraft_project::ClipTrim, Count),
    is_last: bool,
    out: &mut impl std::io::Write,
) -> Result<(), DvdError> {
    use std::io::{Seek, SeekFrom};
    let io = |err: std::io::Error| crate::io_error(path, err);
    let mut input = fs::File::open(path).map_err(io)?;
    let mut length = input.metadata().map_err(io)?.len();
    if length >= 4 {
        let mut tail = [0_u8; 4];
        let _ = input.seek(SeekFrom::End(-4)).map_err(io)?;
        input.read_exact(&mut tail).map_err(io)?;
        let ends = tail == [0, 0, 1, 0xB7];
        // The end code goes when another clip follows, or when the clip's end is trimmed off.
        if ends && (!is_last || trim.end.is_some()) {
            length = length.saturating_sub(4);
        }
    }
    let _ = input.seek(SeekFrom::Start(0)).map_err(io)?;
    if trim == disccraft_project::ClipTrim::default() {
        let _ = std::io::copy(&mut input.take(length), out).map_err(io)?;
        return Ok(());
    }

    let stream = stream_gops(path)?;
    let gops = &stream.gops;
    let place = |gop: &Gop| match count {
        Count::Frames => gop.frames,
        Count::Pictures => gop.pictures,
    };
    // The GOP that starts on the frame; of film used as it is, the nearest one (M6.812: the trims of a project made
    // when it was counted by its pictures are on other frames).
    let film = count == Count::Frames && stream.has_pulldown();
    let gop_at = |frame: u32| {
        let frame = u64::from(frame);
        gops.iter().find(|gop| place(gop) == frame).or_else(|| {
            gops.iter()
                .min_by_key(|gop| place(gop).abs_diff(frame))
                .filter(|_| film)
        })
    };
    let offset_of = |frame: u32| gop_at(frame).map(|gop| gop.offset);
    // Where the clip stops: in front of the headers of the GOP that starts on the end frame.
    let end_of = |frame: u32| {
        gop_at(frame)
            .filter(|gop| {
                // (Nearer to the stream's end than to a GOP.)
                let frame = u64::from(frame);
                place(gop).abs_diff(frame) <= stream.frames.abs_diff(frame)
            })
            .map(|gop| gop.headers)
    };
    let invalid = || {
        DvdError::Invalid(format!(
            "{}: the clip's trim is not on a GOP start",
            path.display()
        ))
    };
    let first = gops.first().map(|gop| gop.offset).ok_or_else(invalid)?;
    let from = offset_of(trim.start).ok_or_else(invalid)?;
    let to = match trim.end {
        Some(end) => end_of(end).unwrap_or(length).min(length),
        None => length,
    };
    if to <= from {
        return Err(invalid());
    }
    // The headers before the first GOP.
    let mut start = Vec::new();
    let _ = (&mut input)
        .take(first)
        .read_to_end(&mut start)
        .map_err(io)?;
    let headers = start.len();
    let _ = input.seek(SeekFrom::Start(from)).map_err(io)?;
    if trim.start > 0 {
        let length = to.saturating_sub(from);
        let read = length.min(crate::open_start::START_BYTES);
        let _ = (&mut input)
            .take(read)
            .read_to_end(&mut start)
            .map_err(io)?;
        if let Some(made) = crate::open_start::closed(&start, read == length)
            && let Some(rest) = start.get(made.len()..)
        {
            out.write_all(&made).map_err(io)?;
            out.write_all(rest).map_err(io)?;
            let _ = std::io::copy(&mut input.take(length.saturating_sub(read)), out).map_err(io)?;
            return Ok(());
        }
        start.truncate(headers);
        let _ = input.seek(SeekFrom::Start(from)).map_err(io)?;
    }
    out.write_all(&start).map_err(io)?;
    let mut head = [0_u8; 8];
    let head_len = usize::try_from(to.saturating_sub(from).min(8)).unwrap_or(8);
    let head = head.get_mut(..head_len).ok_or_else(invalid)?;
    input.read_exact(head).map_err(io)?;
    // Group header: start code, 25 bits of time code, closed_gop, broken_link.
    if trim.start > 0
        && let Some(flags) = head.get_mut(7)
        && *flags & 0x40 == 0
    {
        *flags |= 0x20;
    }
    out.write_all(head).map_err(io)?;
    let rest = to
        .saturating_sub(from)
        .saturating_sub(u64::try_from(head_len).unwrap_or(8));
    let _ = std::io::copy(&mut input.take(rest), out).map_err(io)?;
    Ok(())
}

/// What the frames of a clip's trim count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Count {
    /// The frames the pictures are shown for, which the timeline counts.
    Frames,
    /// The pictures of a film transcode ([`film_trim`]).
    Pictures,
}

/// A GOP of an MPEG-2 video elementary stream.
#[derive(Debug, PartialEq, Eq)]
struct Gop {
    /// The byte offset of its group start code.
    offset: u64,
    /// The pictures before it, and the frames they are shown for (the frame the GOP starts on, in display order).
    pictures: u64,
    frames: u64,
    /// Where its own headers begin: the sequence header in front of the group start code when there is one, else the
    /// group start code.
    headers: u64,
}

/// The GOPs of an MPEG-2 video elementary stream, its pictures and the frames they are shown for.
#[derive(Debug, Default, PartialEq, Eq)]
struct StreamGops {
    gops: Vec<Gop>,
    pictures: u64,
    frames: u64,
}

impl StreamGops {
    /// Whether pictures are shown for longer than a frame (film with soft pulldown).
    fn has_pulldown(&self) -> bool {
        self.frames > self.pictures
    }
}

/// The frames the pictures of the MPEG-2 video elementary stream `path` are shown for, when there are fewer pictures than
/// that (film with soft pulldown); `None` for other streams. Remembered on disk while the file stays as it is.
fn pulldown_frames(path: &Path) -> Result<Option<u64>, DvdError> {
    const BLOB: &str = "pulldown1";
    let known = disccraft_transcode::cached_blob(BLOB, path)
        .and_then(|bytes| Some(u64::from_le_bytes(bytes.try_into().ok()?)));
    let frames = match known {
        Some(frames) => frames,
        None => {
            let stream = stream_gops(path)?;
            let frames = if stream.has_pulldown() {
                stream.frames
            } else {
                0
            };
            disccraft_transcode::store_blob(BLOB, path, &frames.to_le_bytes());
            frames
        }
    };
    Ok((frames > 0).then_some(frames))
}

/// Whether a title can start with the GOP at `offset` of the MPEG-2 video elementary stream at `path`, whose first GOP is
/// at `first`: a closed one, or an open one that [`write_clip`] closes.
pub(crate) fn starts_a_title(path: &Path, first: u64, offset: u64) -> Option<bool> {
    use std::io::{Seek, SeekFrom};
    let mut file = fs::File::open(path).ok()?;
    let mut start = Vec::new();
    let _ = (&mut file).take(first).read_to_end(&mut start).ok()?;
    let _ = file.seek(SeekFrom::Start(offset)).ok()?;
    let length = crate::open_start::START_BYTES;
    let read = (&mut file).take(length).read_to_end(&mut start).ok()?;
    let whole = u64::try_from(read).is_ok_and(|read| read < length);
    Some(
        crate::open_start::closed(&start, whole).is_some()
            || disccraft_psmux::es::starts_whole(&start),
    )
}

/// The GOPs of the MPEG-2 video elementary stream at `path`.
fn stream_gops(path: &Path) -> Result<StreamGops, DvdError> {
    let io = |err: std::io::Error| crate::io_error(path, err);
    let mut input = fs::File::open(path).map_err(io)?;
    let mut reader = GopReader::default();
    let mut buffer = vec![0_u8; 1 << 20];
    loop {
        match input.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => reader.read(buffer.get(..read).unwrap_or_default()),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(io(error)),
        }
    }
    Ok(StreamGops {
        frames: reader.counter.frames(),
        gops: reader.gops,
        pictures: reader.pictures,
    })
}

/// Finds the GOPs of an MPEG-2 video stream as its bytes come.
#[derive(Default)]
struct GopReader {
    gops: Vec<Gop>,
    pictures: u64,
    counter: disccraft_psmux::es::FrameCounter,
    /// The sequence header seen since the last picture began.
    header: Option<u64>,
    position: u64,
}

impl GopReader {
    fn read(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            match self.counter.feed(byte) {
                Some(0x00) => {
                    self.pictures = self.pictures.saturating_add(1);
                    self.header = None;
                }
                Some(0xB3) => {
                    self.header = self.header.or(Some(self.position.saturating_sub(3)));
                }
                // The start code began three bytes back.
                Some(0xB8) => {
                    let start = self.position.saturating_sub(3);
                    self.gops.push(Gop {
                        offset: start,
                        pictures: self.pictures,
                        frames: self.counter.frames(),
                        headers: self.header.take().unwrap_or(start),
                    });
                }
                _ => {}
            }
            self.position = self.position.saturating_add(1);
        }
    }
}

/// Return the file size in bytes.
fn file_size(path: &Path) -> Result<u64, DvdError> {
    fs::metadata(path)
        .map(|metadata| metadata.len())
        .map_err(|err| crate::io_error(path, err))
}

/// Borrow the filesystem path for an asset id.
fn asset_path(project: &Project, id: AssetId) -> Result<std::borrow::Cow<'_, Path>, DvdError> {
    project
        .assets
        .get(&id)
        .map(disccraft_project::Asset::media_file)
        .ok_or_else(|| DvdError::Invalid("referenced asset does not exist".to_string()))
}

/// Only an unedited standalone FLAC audio track can use the native LPCM path.
fn blu_ray_flac(
    project: &Project,
    track: &disccraft_project::AudioTrack,
    path: &Path,
) -> Option<BluRayFlac> {
    (project.settings.kind == DiscKind::BluRay
        && track.stream == 0
        && track.is_whole()
        && track.more.is_empty())
    .then(|| BluRayFlac::probe(path))
    .flatten()
}

/// [`blu_ray_flac`], or why a FLAC file of `track` would be made Dolby Digital on a Blu-ray that is to have FLAC as LPCM only
/// (M6.1089, GitHub PR #138): the same answer for Project Check and the build. Every clip counts: a track that starts with a
/// WAV and goes on with a FLAC is converted whole.
pub(crate) fn checked_flac(
    project: &Project,
    track: &disccraft_project::AudioTrack,
    path: &Path,
) -> Result<Option<BluRayFlac>, String> {
    let settings = &project.settings;
    let candidate = blu_ray_flac(project, track, path);
    if candidate.is_some() || settings.kind != DiscKind::BluRay || !settings.bd_require_flac_lpcm {
        return Ok(candidate);
    }
    let clips = track.clips();
    let mut assets = clips
        .iter()
        .filter_map(|(_, clip)| project.assets.get(&clip.asset));
    let flac = assets.find(|asset| {
        let media = asset.media_file();
        // (One that is not there, or cannot be read, has an error of its own.)
        disccraft_transcode::is_flac(&media) && sound_problem(&media, settings.kind).is_none()
    });
    let Some(flac) = flac else {
        return Ok(None);
    };
    let takes = if track.stream == 0 && track.is_whole() && track.more.is_empty() {
        FLAC_FORMATS
    } else {
        FLAC_WHOLE
    };
    Err(format!(
        "\"{}\" would be converted to Dolby Digital, and Require LPCM for FLAC is on: {takes}",
        flac.name
    ))
}

/// The FLAC files a Blu-ray's LPCM takes.
const FLAC_FORMATS: &str =
    "Blu-ray LPCM takes FLAC of 16 or 24 bits at 48, 96 or 192 kHz, in a speaker layout it has";
/// How a timeline has to use them.
const FLAC_WHOLE: &str =
    "Blu-ray LPCM takes a FLAC file used whole, not cut, moved or joined to another clip";

fn flac_to_cache(
    input: &Path,
    cache_dir: &Path,
    flac: BluRayFlac,
    require_lpcm: bool,
) -> Result<Option<PathBuf>, DvdError> {
    fs::create_dir_all(cache_dir).map_err(|error| crate::io_error(cache_dir, error))?;
    let key = audio_cache_key(input)?;
    let output = crate::cache::file(cache_dir, &format!("{key}.flac-lpcm.wav"));
    if output.is_file() {
        return Ok(Some(output));
    }
    let partial = crate::cache::file(
        cache_dir,
        &format!("{key}.flac-lpcm.{}.part", part_number()),
    );
    if let Err(error) = flac.write_wav(input, &partial) {
        let _ = fs::remove_file(&partial);
        return match error {
            // The existing converter can recover the usable frames of some damaged FLACs.
            disccraft_transcode::TranscodeError::Decode(_) if !require_lpcm => Ok(None),
            disccraft_transcode::TranscodeError::Decode(reason) => {
                Err(DvdError::Unsupported(format!(
                    "{}: Require LPCM for FLAC stopped Dolby Digital fallback after a decode error: {reason}. Check the source or clear Require LPCM for FLAC to allow conversion.",
                    input.display()
                )))
            }
            error => Err(DvdError::Unsupported(format!(
                "FLAC to LPCM {}: {error}",
                input.display()
            ))),
        };
    }
    if let Err(error) = fs::rename(&partial, &output) {
        let _ = fs::remove_file(&partial);
        return Err(crate::io_error(&partial, error));
    }
    Ok(Some(output))
}

/// Prepare explicit audio tracks, transcoding unsupported formats into cache.
fn prepare_audio_tracks(
    project: &Project,
    timeline: &Timeline,
    cache_dir: &Path,
) -> Result<Vec<PreparedAudio>, DvdError> {
    let mut out = Vec::with_capacity(timeline.audio.len());

    for track in &timeline.audio {
        let asset = project
            .assets
            .get(&track.asset)
            .ok_or_else(|| DvdError::Invalid("referenced asset does not exist".to_string()))?;
        let media = asset.media_file();
        let path: &Path = &media;

        // M6.1040: DTS goes on the disc as it is, whatever file it is in and however it is cut.
        match crate::dts_track::of_track(project, track) {
            DtsTrack::None => {}
            DtsTrack::All(_) => {
                out.push(crate::dts_track::prepared(project, track, cache_dir)?);
                continue;
            }
            DtsTrack::Part => {
                return Err(DvdError::Unsupported(format!(
                    "{}: DTS sound cannot be on one track with other sound (it goes on the disc as it is)",
                    path.display()
                )));
            }
        }
        if let Some(flac) = checked_flac(project, track, path).map_err(DvdError::Unsupported)?
            && let Some(wav) =
                flac_to_cache(path, cache_dir, flac, project.settings.bd_require_flac_lpcm)?
        {
            out.push(PreparedAudio::Wav(wav));
            continue;
        }

        // Another sound stream of the file than its first (M6.418): decoded from that stream, cut, and made Dolby
        // Digital (or PCM, as its asset asks), whatever the file's first stream could go on the disc as.
        if track.stream > 0 && track.more.is_empty() {
            out.push(other_stream(project, track, path, cache_dir)?);
            continue;
        }
        // Several clips on the track (M6.269): each is decoded and cut, and they are written one after the
        // other with silence between, as one Dolby Digital stream.
        if !track.more.is_empty() {
            // Clips that are all Dolby Digital of one form are joined by their frames, not decoded (M6.309).
            if track.stream == 0
                && let Some(ac3) = ac3_clip_sequence(project, track, cache_dir)?
            {
                out.push(PreparedAudio::Ac3(ac3));
                continue;
            }
            let wav = audio_clip_sequence(project, track, cache_dir)?;
            // Clips that are all PCM stay PCM, joined (M6.308).
            out.push(if all_wav(project, track) && wav_is_disc_lpcm(&wav) {
                PreparedAudio::Wav(wav)
            } else {
                converted_sound(project, track.asset, wav)?
            });
            continue;
        }

        // A Blu-ray's LPCM takes more than two channels on the speakers of a channel assignment (M6.347): a WAV
        // of others is converted like other sound files.
        let kind = match audio_kind(path, project.settings.kind) {
            // A disc also carries 24-bit and 96 kHz PCM (a Blu-ray 192 kHz) as LPCM, as it is.
            AudioKind::Transcode if wav_is_fine_lpcm(path, project.settings.kind).is_some() => {
                AudioKind::Wav
            }
            AudioKind::Wav
                if project.settings.kind != DiscKind::Dvd
                    && !wav_format_of(path)
                        .is_some_and(|(_, channels, _, _, mask)| bd_layout(channels, mask)) =>
            {
                AudioKind::Transcode
            }
            kind => kind,
        };
        // MPEG-1 Layer II is a PAL DVD's own audio: the file goes on the disc as it is.
        if track.is_whole() && dvd_mp2(path, project).is_some() {
            out.push(PreparedAudio::Mp2(path.to_path_buf()));
            continue;
        }
        // A clip moved along its track starts with silence, and a trimmed one (M6.254) is a part of its file:
        // the sound is decoded, cut, the silence put in front, and the whole made Dolby Digital (whatever it was:
        // a stream used as it is cannot start late by minutes).
        if !track.is_whole() {
            let key = decoded_sound_key(path)?;
            let mut samples = delay_samples(track.start, project.settings.standard);
            let frame = if project.settings.standard == VideoStandard::Ntsc {
                1001.0 / 30_000.0
            } else {
                1.0 / 25.0
            };
            let part = (
                f64::from(track.trim_start) * frame,
                track.trim_end.map(|end| f64::from(end) * frame),
            );
            // The trim names the files made of the part.
            let part_key_of = |key: &str| match (track.is_trimmed(), track.trim_end) {
                (false, _) => key.to_string(),
                (true, Some(end)) => format!("{key}.t{}-{end}", track.trim_start),
                (true, None) => format!("{key}.t{}-", track.trim_start),
            };
            let delayed = match kind {
                // Dolby Digital stays as it is: its frames of the part, and silent frames of its own form in
                // front.
                AudioKind::Ac3 => PreparedAudio::Ac3({
                    let cut = if track.is_trimmed() {
                        let (cut, late) = trimmed_ac3(path, cache_dir, &key, 0, part)?;
                        // The first frame kept starts a little after the in point (less than a frame).
                        let late = u64::try_from(late.max(0)).unwrap_or(0);
                        samples = samples.saturating_add(late.saturating_mul(48_000) / 27_000_000);
                        cut
                    } else {
                        path.to_path_buf()
                    };
                    if track.start > 0 {
                        delayed_ac3(&cut, cache_dir, &part_key_of(&key), samples)?
                    } else {
                        cut
                    }
                }),
                // (DTS a disc carries is cut above.)
                AudioKind::Dts => {
                    let problem = sound_problem(path, project.settings.kind);
                    return Err(DvdError::Unsupported(format!(
                        "{}: {}",
                        path.display(),
                        problem.unwrap_or_else(|| "its DTS cannot be cut".to_string())
                    )));
                }
                AudioKind::Wav | AudioKind::Transcode => {
                    let wav = transcode_audio_to_cache(path, cache_dir, (&key, 0))?;
                    let (mut wav, key) = beside_the_pictures(project, path, cache_dir, (wav, key))?;
                    let part_key = part_key_of(&key);
                    if track.is_trimmed() {
                        wav = trimmed_wav(&wav, cache_dir, &key, part.0, part.1)?;
                    }
                    if track.start > 0 {
                        wav = delayed_wav(&wav, cache_dir, &part_key, samples)?;
                    }
                    // A WAV stays PCM, cut and with its silence in front (M6.308); other sound is made Dolby
                    // Digital (or PCM, as its asset asks).
                    if kind == AudioKind::Wav && wav_is_disc_lpcm(&wav) {
                        PreparedAudio::Wav(wav)
                    } else {
                        converted_sound(project, track.asset, wav)?
                    }
                }
            };
            out.push(delayed);
            continue;
        }
        let prepared = match kind {
            AudioKind::Ac3 => PreparedAudio::Ac3(path.to_path_buf()),
            AudioKind::Dts => PreparedAudio::Dts(path.to_path_buf()),
            AudioKind::Wav => PreparedAudio::Wav(path.to_path_buf()),
            AudioKind::Transcode => match container_ac3(project, path) {
                // The AC-3 of a program or transport stream, as it is, when a DVD can carry it.
                Some(sound) => PreparedAudio::DelayedAc3 {
                    path: ac3_to_cache(project, path, cache_dir)?,
                    delay: sound.delay,
                },
                // The AC-3 sound of a program stream read by the muxer's own demuxer (M6.783: not one the index knows,
                // which cannot go on as it is: it has gaps, or starts late).
                None if is_program_stream_file(path)
                    && !crate::demux::starts_with_ac3(path)
                    && let (_, Some(sound)) = demuxed_streams(path, cache_dir)? =>
                {
                    PreparedAudio::Ac3(sound)
                }
                None => {
                    let key = decoded_sound_key(path)?;
                    let wav = transcode_audio_to_cache(path, cache_dir, (&key, 0))?;
                    let (wav, _) = beside_the_pictures(project, path, cache_dir, (wav, key))?;
                    converted_sound(project, track.asset, wav)?
                }
            },
        };

        out.push(prepared);
    }

    Ok(out)
}

/// [`audio_cache_key`] for the sound of the file at `input` decoded: a name of its own when the sound under its last
/// pictures was left out with them before M6.827.
fn decoded_sound_key(input: &Path) -> Result<String, DvdError> {
    let mut key = audio_cache_key(input)?;
    if disccraft_transcode::seconds_without_the_last_pictures(input).is_some() {
        key.push_str(".whole");
    }
    // M6.859: or went on after the picture of an AVI.
    if disccraft_transcode::seconds_with_the_sound_after(input).is_some() {
        key.push_str(".end");
    }
    Ok(key)
}

/// `key` for sound stream `stream` of the file: the first stream's is the key itself (as before M6.418).
fn stream_key(key: String, stream: usize) -> String {
    if stream == 0 {
        key
    } else {
        format!("{key}.s{stream}")
    }
}

/// A one-clip track of sound stream `track.stream` (not the first) of the file at `path`: decoded, trimmed, with
/// its silence in front, and made Dolby Digital or PCM (M6.418).
fn other_stream(
    project: &Project,
    track: &disccraft_project::AudioTrack,
    path: &Path,
    cache_dir: &Path,
) -> Result<PreparedAudio, DvdError> {
    let stream = track.stream as usize;
    let key = stream_key(decoded_sound_key(path)?, stream);
    let wav = transcode_audio_to_cache(path, cache_dir, (&key, stream))?;
    let (mut wav, key) = beside_the_pictures(project, path, cache_dir, (wav, key))?;
    let frame = if project.settings.standard == VideoStandard::Ntsc {
        1001.0 / 30_000.0
    } else {
        1.0 / 25.0
    };
    if track.is_trimmed() {
        wav = trimmed_wav(
            &wav,
            cache_dir,
            &key,
            f64::from(track.trim_start) * frame,
            track.trim_end.map(|end| f64::from(end) * frame),
        )?;
    }
    if track.start > 0 {
        let part_key = match (track.is_trimmed(), track.trim_end) {
            (false, _) => key.clone(),
            (true, Some(end)) => format!("{key}.t{}-{end}", track.trim_start),
            (true, None) => format!("{key}.t{}-", track.trim_start),
        };
        let samples = delay_samples(track.start, project.settings.standard);
        wav = delayed_wav(&wav, cache_dir, &part_key, samples)?;
    }
    converted_sound(project, track.asset, wav)
}

/// The clips of `track` as one WAV file in `cache_dir`: each clip's part of its file where the clip is on the
/// timeline, silence where there is none. Where two clips overlap (the commands do not let them), the earlier
/// one sounds to its end.
fn audio_clip_sequence(
    project: &Project,
    track: &disccraft_project::AudioTrack,
    cache_dir: &Path,
) -> Result<PathBuf, DvdError> {
    use std::hash::{Hash, Hasher};
    let frame = if project.settings.standard == VideoStandard::Ntsc {
        1001.0 / 30_000.0
    } else {
        1.0 / 25.0
    };
    let mut parts = Vec::new();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut first_key = String::new();
    for (_, clip) in track.clips() {
        let asset = project
            .assets
            .get(&clip.asset)
            .ok_or_else(|| DvdError::Invalid("referenced asset does not exist".to_string()))?;
        let media = asset.media_file();
        let path: &Path = &media;
        // The track's sound stream (M6.418) of each of its clips' files (M6.429: a Blu-ray's commentary runs on
        // through its clips); a file with fewer streams plays its first.
        let stream = if track.stream == 0
            || clip.asset == track.asset
            || disccraft_transcode::audio_stream_count(path) > track.stream as usize
        {
            track.stream as usize
        } else {
            0
        };
        let key = stream_key(decoded_sound_key(path)?, stream);
        let wav = transcode_audio_to_cache(path, cache_dir, (&key, stream))?;
        let (mut wav, key) = beside_the_pictures(project, path, cache_dir, (wav, key))?;
        let trimmed = clip.trim_start > 0 || clip.trim_end.is_some();
        if trimmed {
            wav = trimmed_wav(
                &wav,
                cache_dir,
                &key,
                f64::from(clip.trim_start) * frame,
                clip.trim_end.map(|end| f64::from(end) * frame),
            )?;
        }
        let part_key = match (trimmed, clip.trim_end) {
            (false, _) => key.clone(),
            (true, Some(end)) => format!("{key}.t{}-{end}", clip.trim_start),
            (true, None) => format!("{key}.t{}-", clip.trim_start),
        };
        // With its silence in front (none for a clip at the start: the file is then only written in the
        // plain form the joining reads).
        let samples = delay_samples(clip.start, project.settings.standard);
        parts.push(delayed_wav(&wav, cache_dir, &part_key, samples)?);
        (part_key.as_str(), samples).hash(&mut hasher);
        if first_key.is_empty() {
            first_key = key;
        }
    }
    joined_wav(
        &parts,
        cache_dir,
        &format!("{first_key}.seq{:016x}", hasher.finish()),
    )
}

/// The bytes in front of the samples of a WAV file as [`reshaped_wav`] writes it.
const PLAIN_WAV_HEAD: u64 = 44;

/// WAV files that all start at the same moment (as [`delayed_wav`] makes them), laid over one another as
/// `{name}.wav` in `cache_dir`: each sounds from where the ones before it have ended.
fn joined_wav(parts: &[PathBuf], cache_dir: &Path, name: &str) -> Result<PathBuf, DvdError> {
    use std::io::{Read, Seek, SeekFrom, Write};
    let out = crate::cache::file(cache_dir, &format!("{name}.wav"));
    if out.is_file() {
        return Ok(out);
    }
    // The format of the first part, and of the part with the most channels (the joined sound's).
    let mut first: Option<[u8; 16]> = None;
    let mut format: Option<[u8; 16]> = None;
    // Each part's file, how many sample frames it holds, and its bytes a sample frame.
    let mut inputs = Vec::with_capacity(parts.len());
    for part in parts {
        let unsupported = |what: &str| DvdError::Unsupported(format!("{}: {what}", part.display()));
        let mut input = fs::File::open(part).map_err(|err| crate::io_error(part, err))?;
        let mut head = [0u8; 44];
        input
            .read_exact(&mut head)
            .map_err(|err| crate::io_error(part, err))?;
        let own: [u8; 16] = head
            .get(20..36)
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or_else(|| unsupported("no format"))?;
        if head.get(0..4) != Some(b"RIFF")
            || head.get(12..16) != Some(b"fmt ")
            || head.get(36..40) != Some(b"data")
        {
            return Err(unsupported("not a plain WAV file"));
        }
        // The same samples (format tag, rate, bits) as the other clips'; the channels may differ (M6.725).
        let same = |a: &[u8; 16], b: &[u8; 16]| {
            a.get(0..2) == b.get(0..2)
                && a.get(4..8) == b.get(4..8)
                && a.get(14..16) == b.get(14..16)
        };
        if !same(first.get_or_insert(own), &own) {
            return Err(unsupported(
                "its samples are stored another way than the other clips'",
            ));
        }
        if format.is_none_or(|format| wav_channels(&format) < wav_channels(&own)) {
            format = Some(own);
        }
        let block = u64::from(u16::from_le_bytes([own[12], own[13]])).max(1);
        let size = input
            .metadata()
            .map_err(|err| crate::io_error(part, err))?
            .len()
            .saturating_sub(PLAIN_WAV_HEAD);
        inputs.push((part, input, size / block, block, wav_channels(&own)));
    }
    let format =
        format.ok_or_else(|| DvdError::Invalid("an audio track without clips".to_string()))?;
    let channels = wav_channels(&format);
    let block = u64::from(u16::from_le_bytes([format[12], format[13]])).max(1);
    // M6.725: a stereo clip among 5.1 ones is put on the front left and right, the other channels silent; parts of
    // other counts are not joined.
    if let Some((part, ..)) = inputs
        .iter()
        .find(|(.., own)| *own != channels && !(*own == 2 && channels == 6))
    {
        return Err(DvdError::Unsupported(format!(
            "{}: its samples are stored another way than the other clips'",
            part.display()
        )));
    }
    let frames = inputs
        .iter()
        .map(|(_, _, frames, ..)| *frames)
        .max()
        .unwrap_or(0);
    let total = frames.saturating_mul(block);
    // A WAV of 5.1 may pass 4 GiB (`0xFFFFFFFF` in its header: to the end of the file, as the cache's are).
    if channels <= 2 && total > u64::from(u32::MAX) - 36 {
        return Err(DvdError::Unsupported(
            "the track's sound is longer than a WAV file holds".to_string(),
        ));
    }
    let partial = crate::cache::file(cache_dir, &format!("{name}.{}.wav.part", part_number()));
    let mut write = || -> std::io::Result<()> {
        let mut writer = std::io::BufWriter::with_capacity(1 << 20, fs::File::create(&partial)?);
        writer.write_all(b"RIFF")?;
        writer.write_all(
            &u32::try_from(total.saturating_add(36))
                .unwrap_or(u32::MAX)
                .to_le_bytes(),
        )?;
        writer.write_all(b"WAVEfmt ")?;
        writer.write_all(&16u32.to_le_bytes())?;
        writer.write_all(&format)?;
        writer.write_all(b"data")?;
        writer.write_all(&u32::try_from(total).unwrap_or(u32::MAX).to_le_bytes())?;
        // Sample frames written so far.
        let mut written = 0u64;
        for (_, input, frames, own_block, _) in &mut inputs {
            if *frames <= written {
                continue;
            }
            input.seek(SeekFrom::Start(PLAIN_WAV_HEAD + written * *own_block))?;
            let more = (*frames - written) * *own_block;
            let copied = if *own_block == block {
                std::io::copy(&mut input.take(more), &mut writer)?
            } else {
                widened(&mut input.take(more), &mut writer, *own_block, block)?
            };
            if copied != more {
                return Err(std::io::Error::other("the sound ended early"));
            }
            written = *frames;
        }
        writer.flush()
    };
    if let Err(err) = write() {
        fs::remove_file(&partial).unwrap_or(());
        return Err(crate::io_error(&partial, err));
    }
    fs::rename(&partial, &out).map_err(|err| crate::io_error(&partial, err))?;
    Ok(out)
}

/// The channels a WAV's `fmt ` chunk (its first 16 bytes) says.
fn wav_channels(format: &[u8; 16]) -> u16 {
    u16::from_le_bytes([format[2], format[3]])
}

/// Copies the sample frames of `input` (`from` bytes each) to `output` as frames of `to` bytes, the rest of each
/// silent: stereo put on 5.1's front left and right (M6.725). The bytes read.
fn widened(
    input: &mut impl std::io::Read,
    output: &mut impl std::io::Write,
    from: u64,
    to: u64,
) -> std::io::Result<u64> {
    let (from, to) = (
        usize::try_from(from).unwrap_or(usize::MAX),
        usize::try_from(to).unwrap_or(0),
    );
    if from == 0 || to < from {
        return Err(std::io::Error::other(
            "the clips' channels cannot be joined",
        ));
    }
    let mut buffer = vec![0u8; from * 4096];
    let mut wide = Vec::with_capacity(to * 4096);
    let mut read = 0u64;
    loop {
        // Whole frames only: a read that ends inside one is filled up first.
        let mut filled = 0;
        while filled < buffer.len() {
            let got = input.read(buffer.get_mut(filled..).unwrap_or_default())?;
            if got == 0 {
                break;
            }
            filled += got;
        }
        if filled == 0 {
            return Ok(read);
        }
        read += filled as u64;
        wide.clear();
        for frame in buffer.get(..filled).unwrap_or_default().chunks(from) {
            wide.extend_from_slice(frame);
            wide.resize(wide.len() + (to - frame.len()), 0);
        }
        output.write_all(&wide)?;
    }
}

/// The 48 kHz samples of `frames` frames of the disc's standard rate, to the nearest sample.
pub(crate) fn delay_samples(frames: u32, standard: VideoStandard) -> u64 {
    let frames = u64::from(frames);
    match standard {
        // 48000 * 1001 / 30000 samples a frame.
        VideoStandard::Ntsc => (frames * 48_000 * 1001 + 15_000) / 30_000,
        VideoStandard::Pal => frames * 1920,
    }
}

/// The AC-3 stream `path` with silence in front for `samples` samples (to the nearest frame of 1536), kept in
/// `cache_dir` as `{key}.delay{frames}f.ac3`. The silent frames are in the stream's own form (coding mode, LFE,
/// bit rate), so the stream is not decoded.
///
/// # Errors
///
/// [`DvdError::Unsupported`] when the file is not 48 kHz AC-3 or its form cannot be made, and I/O errors.
pub(crate) fn delayed_ac3(
    path: &Path,
    cache_dir: &Path,
    key: &str,
    samples: u64,
) -> Result<PathBuf, DvdError> {
    use std::io::Write;
    let frames = (samples + 768) / 1536;
    fs::create_dir_all(cache_dir).map_err(|err| crate::io_error(cache_dir, err))?;
    let out = crate::cache::file(cache_dir, &format!("{key}.delay{frames}f.ac3"));
    if out.is_file() {
        return Ok(out);
    }
    let unsupported = |what: String| DvdError::Unsupported(format!("{}: {what}", path.display()));
    let head = read_head(path).ok_or_else(|| unsupported("cannot be read".to_string()))?;
    let (rate, kbps, acmod, lfe) = disccraft_psmux::es::ac3::first_frame_format(&head)
        .ok_or_else(|| unsupported("not an AC-3 stream".to_string()))?;
    if rate != 48_000 {
        return Err(unsupported(format!("AC-3 at {rate} Hz cannot start later")));
    }
    let silent = disccraft_ac3enc::silent_frame(acmod, lfe, kbps)
        .map_err(|err| unsupported(err.to_string()))?;
    let part = crate::cache::file(
        cache_dir,
        &format!("{key}.delay{frames}f.{}.ac3.part", part_number()),
    );
    let write = || -> std::io::Result<()> {
        let mut writer = std::io::BufWriter::with_capacity(1 << 20, fs::File::create(&part)?);
        for _ in 0..frames {
            writer.write_all(&silent)?;
        }
        let _ = std::io::copy(&mut fs::File::open(path)?, &mut writer)?;
        writer.flush()
    };
    if let Err(err) = write() {
        fs::remove_file(&part).unwrap_or(());
        return Err(crate::io_error(&part, err));
    }
    fs::rename(&part, &out).map_err(|err| crate::io_error(&part, err))?;
    Ok(out)
}

/// `wav` (a cached transcode: 16-bit PCM) with `samples` sample frames of silence in front, kept next to it in
/// `cache_dir` as `{key}.delay{samples}.wav`.
///
/// # Errors
///
/// [`DvdError::Unsupported`] when the file is not a PCM WAV or would pass a WAV's 4 GiB, and I/O errors.
pub(crate) fn delayed_wav(
    wav: &Path,
    cache_dir: &Path,
    key: &str,
    samples: u64,
) -> Result<PathBuf, DvdError> {
    reshaped_wav(
        wav,
        cache_dir,
        &format!("{key}.delay{samples}"),
        WavShape::Delay(samples),
    )
}

/// The part of `wav` (a cached transcode: 16-bit PCM) from `start` seconds up to `end` seconds (`None`: its end),
/// kept next to it in `cache_dir`: the sound of a video clip trimmed to that part.
///
/// # Errors
///
/// As [`delayed_wav`].
pub(crate) fn trimmed_wav(
    wav: &Path,
    cache_dir: &Path,
    key: &str,
    start: f64,
    end: Option<f64>,
) -> Result<PathBuf, DvdError> {
    // The times in milliseconds name the file.
    let ms = |seconds: f64| (seconds * 1000.0).round() as u64;
    let name = match end {
        Some(end) => format!("{key}.cut{}-{}", ms(start), ms(end)),
        None => format!("{key}.cut{}-", ms(start)),
    };
    reshaped_wav(wav, cache_dir, &name, WavShape::Cut(start, end))
}

/// The frames of the AC-3 stream `ac3`, whose first frame sounds `delay` (27 MHz) after the file's first
/// picture, that start from `start` seconds up to `end` seconds of the file (`None`: to its end): kept in
/// `cache_dir`, with how long after the trimmed clip's first picture the first of them starts (less than a
/// frame: 32 ms).
///
/// # Errors
///
/// [`DvdError::Unsupported`] when the stream is not AC-3 or no frame is left, and I/O errors.
fn trimmed_ac3(
    ac3: &Path,
    cache_dir: &Path,
    key: &str,
    delay: i64,
    (start, end): (f64, Option<f64>),
) -> Result<(PathBuf, i64), DvdError> {
    const CLOCK: f64 = 27_000_000.0;
    let data = fs::read(ac3).map_err(|err| crate::io_error(ac3, err))?;
    let stream = disccraft_psmux::es::parse_ac3(&data, 0)
        .map_err(|err| DvdError::Unsupported(format!("{}: {err}", ac3.display())))?;
    // `as` saturates; times are far inside the range.
    let from = (start.max(0.0) * CLOCK).round() as i64;
    let to = end.map(|end| (end.max(0.0) * CLOCK).round() as i64);
    let at = |frame: &disccraft_psmux::es::Ac3Frame| frame.pts.saturating_add(delay);
    let kept: Vec<&disccraft_psmux::es::Ac3Frame> = stream
        .frames
        .iter()
        .filter(|frame| at(frame) >= from && to.is_none_or(|to| at(frame) < to))
        .collect();
    let first = kept.first().ok_or_else(|| {
        DvdError::Unsupported(format!(
            "{}: the trimmed clip has no sound left",
            ac3.display()
        ))
    })?;
    let new_delay = at(first).saturating_sub(from);
    // The times in milliseconds name the file.
    let ms = |ticks: i64| ticks / 27_000;
    let out = crate::cache::file(
        cache_dir,
        &match to {
            Some(to) => format!("{key}.cut{}-{}.ac3", ms(from), ms(to)),
            None => format!("{key}.cut{}-.ac3", ms(from)),
        },
    );
    if out.is_file() {
        return Ok((out, new_delay));
    }
    let mut bytes = Vec::new();
    for frame in kept {
        let end = frame.offset.saturating_add(frame.len);
        bytes.extend_from_slice(data.get(frame.offset..end).unwrap_or_default());
    }
    let part = crate::cache::file(cache_dir, &format!("{key}.cut.{}.ac3.part", part_number()));
    fs::write(&part, &bytes).map_err(|err| crate::io_error(&part, err))?;
    fs::rename(&part, &out).map_err(|err| crate::io_error(&part, err))?;
    Ok((out, new_delay))
}

/// What [`reshaped_wav`] makes of a WAV file.
#[derive(Clone, Copy)]
enum WavShape<'a> {
    /// Sample frames of silence in front.
    Delay(u64),
    /// Only the part between these seconds (to the end when `None`).
    Cut(f64, Option<f64>),
    /// Moved with the pictures of its file.
    Moved(&'a crate::closed_up::ClosedUp),
}

/// `wav` reshaped ([`WavShape`]), kept in `cache_dir` as `{name}.wav`.
fn reshaped_wav(
    wav: &Path,
    cache_dir: &Path,
    name: &str,
    shape: WavShape<'_>,
) -> Result<PathBuf, DvdError> {
    use std::io::{Read, Seek, SeekFrom, Write};
    let out = crate::cache::file(cache_dir, &format!("{name}.wav"));
    if out.is_file() {
        return Ok(out);
    }
    let unsupported = |what: &str| DvdError::Unsupported(format!("{}: {what}", wav.display()));
    let io = |err: std::io::Error| crate::io_error(wav, err);
    let mut input = fs::File::open(wav).map_err(io)?;
    let mut head = vec![0u8; 64 * 1024];
    let mut filled = 0usize;
    while filled < head.len() {
        let got = input
            .read(head.get_mut(filled..).unwrap_or_default())
            .map_err(io)?;
        if got == 0 {
            break;
        }
        filled += got;
    }
    head.truncate(filled);
    // The chunks of the RIFF file: "fmt " (how the samples are stored) and "data" (where they start).
    if head.get(0..4) != Some(b"RIFF") || head.get(8..12) != Some(b"WAVE") {
        return Err(unsupported("not a WAV file"));
    }
    let mut at = 12usize;
    let mut format: Option<[u8; 16]> = None;
    let (data_start, data_len) = loop {
        let name = head
            .get(at..at + 4)
            .ok_or_else(|| unsupported("no sound data"))?;
        let len = head
            .get(at + 4..at + 8)
            .and_then(|bytes| bytes.try_into().ok())
            .map(u32::from_le_bytes)
            .ok_or_else(|| unsupported("no sound data"))?;
        let body = at + 8;
        if name == b"data" {
            break (body as u64, u64::from(len));
        }
        if name == b"fmt " {
            format = head
                .get(body..body + 16)
                .and_then(|bytes| bytes.try_into().ok());
        }
        at = body
            .checked_add(len as usize)
            .and_then(|end| end.checked_add(len as usize & 1))
            .ok_or_else(|| unsupported("no sound data"))?;
    };
    let format = format.ok_or_else(|| unsupported("no format"))?;
    let block = u64::from(u16::from_le_bytes([format[12], format[13]]));
    if u16::from_le_bytes([format[0], format[1]]) != 1 || block == 0 {
        return Err(unsupported("not PCM"));
    }
    // What is really there (a file cut short has less than its header says; `0xFFFFFFFF`, a WAV of 5.1 past 4 GiB,
    // runs to the end of the file).
    let size = input.metadata().map_err(io)?.len();
    let rest = size.saturating_sub(data_start);
    let data_len = if data_len == u64::from(u32::MAX) {
        rest
    } else {
        data_len.min(rest)
    };
    let data_len = data_len - data_len % block;
    let rate = u32::from_le_bytes([format[4], format[5], format[6], format[7]]);
    let sample_rate = f64::from(rate);
    // Sample frames left out at the head, how many are kept, and sample frames of silence after them.
    let whole = data_len / block;
    // `as` saturates; times are far inside the range.
    let at = |seconds: f64| ((seconds.max(0.0) * sample_rate).round() as u64).min(whole);
    let pieces = match shape {
        WavShape::Delay(samples) => vec![(0, 0, samples), (0, whole, 0)],
        WavShape::Cut(start, end) => {
            let skip = at(start);
            vec![(skip, end.map_or(whole, at).saturating_sub(skip), 0)]
        }
        // (The sound may end before the pictures do.)
        WavShape::Moved(closed_up) => closed_up
            .pieces(rate)
            .into_iter()
            .take_while(|piece| piece.from < whole)
            .map(|piece| {
                let rest = whole.saturating_sub(piece.from);
                let keep = piece.keep.map_or(rest, |keep| keep.min(rest));
                (piece.from, keep, piece.silence)
            })
            .collect(),
    };
    // A WAV of more than two channels (5.1, M6.725) may pass 4 GiB, as the cache's do: `0xFFFFFFFF` in its header.
    let total = pieces
        .iter()
        .try_fold(0_u64, |all, (_, keep, silence)| {
            all.checked_add(keep.checked_add(*silence)?)
        })
        .and_then(|samples| samples.checked_mul(block))
        .ok_or_else(|| unsupported("the clip is too far along"))?;
    let total = Some(total)
        .filter(|total| wav_channels(&format) > 2 || *total <= u64::from(u32::MAX) - 36)
        .ok_or_else(|| unsupported("the sound with its silence is longer than a WAV file holds"))?;

    let part = crate::cache::file(cache_dir, &format!("{name}.{}.wav.part", part_number()));
    let mut write = || -> std::io::Result<()> {
        let mut writer = std::io::BufWriter::with_capacity(1 << 20, fs::File::create(&part)?);
        writer.write_all(b"RIFF")?;
        writer.write_all(
            &u32::try_from(total.saturating_add(36))
                .unwrap_or(u32::MAX)
                .to_le_bytes(),
        )?;
        writer.write_all(b"WAVEfmt ")?;
        writer.write_all(&16u32.to_le_bytes())?;
        writer.write_all(&format)?;
        writer.write_all(b"data")?;
        writer.write_all(&u32::try_from(total).unwrap_or(u32::MAX).to_le_bytes())?;
        for (skip, keep, silence) in &pieces {
            let from = data_start.saturating_add(skip.saturating_mul(block));
            let length = keep.saturating_mul(block);
            input.seek(SeekFrom::Start(from))?;
            let copied = std::io::copy(&mut (&mut input).take(length), &mut writer)?;
            if copied != length {
                return Err(std::io::Error::other("the sound ended early"));
            }
            let silence = silence.saturating_mul(block);
            let _ = std::io::copy(&mut std::io::repeat(0).take(silence), &mut writer)?;
        }
        writer.flush()
    };
    if let Err(err) = write() {
        fs::remove_file(&part).unwrap_or(());
        return Err(crate::io_error(&part, err));
    }
    fs::rename(&part, &out).map_err(|err| crate::io_error(&part, err))?;
    Ok(out)
}

/// Whether the file at `path` starts with a frame a disc of `kind` does not carry: an E-AC-3 syncframe (Dolby Digital Plus:
/// `bsid` above 10, ATSC A/52 Annex E), an AC-3 one at 44.1 or 32 kHz (`fscod` 1 and 2, 5.3.2), or on a DVD one at more
/// than 448 kbit/s (`frmsizecod` from 32 on, M6.947).
fn is_foreign_ac3(path: &Path, kind: DiscKind) -> bool {
    let mut head = [0u8; 6];
    let read =
        fs::File::open(path).and_then(|mut file| std::io::Read::read_exact(&mut file, &mut head));
    read.is_ok()
        && matches!(head, [0x0B, 0x77, _, _, rate, bsi] if bsi >> 3 > 10
            || matches!(rate >> 6, 1 | 2)
            || (kind == DiscKind::Dvd && rate & 0x3F >= 32))
}

/// Why the sound file at `path` cannot be put on a disc of `kind` at all (an empty file, one that is something else); `None` when
/// it can be read.
pub(crate) fn sound_problem(path: &Path, kind: DiscKind) -> Option<String> {
    let none = || "no frame of sound in it".to_string();
    let head = || read_head(path).unwrap_or_default();
    // M6.1073: DTS-HD and DTS in a WAV too, by the core frames that go on the disc.
    if disccraft_transcode::is_dts_alone(path) {
        return match disccraft_transcode::dts_sound(path, 0) {
            Some(sound) => sound.problem(),
            None => Some(none()),
        };
    }
    match audio_kind(path, kind) {
        AudioKind::Ac3 => disccraft_psmux::es::ac3::first_frame_bit_rate_kbps(&head())
            .is_none()
            .then(none),
        AudioKind::Dts => Some(none()),
        AudioKind::Wav => None,
        AudioKind::Transcode => disccraft_transcode::probe_audio_seconds(path)
            .err()
            .map(|error| error.to_string()),
    }
}

/// What the sound stream `stream` of the file at `path` is when a track of it has to be decoded for a disc of `kind` and cannot
/// be (M6.962). (M6.1073: of a file that is DTS alone, [`sound_problem`] says why no disc takes it.)
pub(crate) fn undecoded_track(path: &Path, stream: u32, kind: DiscKind) -> Option<String> {
    (audio_kind(path, kind) == AudioKind::Transcode
        && !disccraft_transcode::is_dts_alone(path)
        && crate::dts_track::disc_dts(path, stream).is_none())
    .then(|| disccraft_transcode::undecoded_sound(path, stream as usize))
    .flatten()
}

/// Whether the sound file at `path`, which a disc does `kind` with, is DTS that goes on it as the file is.
fn is_plain_dts(path: &Path, kind: AudioKind) -> bool {
    kind == AudioKind::Dts && disccraft_transcode::is_plain_dts(path)
}

/// What a disc of `kind` does with the sound file at `path`, by its extension.
fn audio_kind(path: &Path, kind: DiscKind) -> AudioKind {
    match path.extension().and_then(|ext| ext.to_str()) {
        // An E-AC-3 stream named .ac3 (M6.565), AC-3 at 44.1 or 32 kHz (M6.867), or on a DVD at a rate above its 448
        // kbit/s (M6.947, as AC-3 in a container) is converted like the other sound files (an .eac3 always is).
        Some(ext) if ext.eq_ignore_ascii_case("ac3") && !is_foreign_ac3(path, kind) => {
            AudioKind::Ac3
        }
        Some(ext) if ext.eq_ignore_ascii_case("dts") => AudioKind::Dts,
        // A WAV goes on the disc as LPCM only as 16-bit 48 kHz PCM; any other (44.1 kHz, 24-bit, float) is
        // converted like the other sound files.
        Some(ext) if ext.eq_ignore_ascii_case("wav") => {
            if !path.is_file() || wav_is_disc_lpcm(path) {
                AudioKind::Wav
            } else {
                AudioKind::Transcode
            }
        }
        _ => AudioKind::Transcode,
    }
}

/// The bitrate of a WAV file a disc carries as LPCM as it is although it is not 16-bit 48 kHz: integer PCM of 20
/// or 24 bits (20 carried as 24) or at 96 kHz (or both), with no more channels than a DVD stream's 6.144 Mbit/s
/// allow (96 kHz 24-bit is stereo). A Blu-ray's (M6.347) is also 192 kHz, up to 27.648 Mbit/s, on the speakers
/// of a channel assignment, an odd count of channels stored with one more. `None` for any other file.
pub(crate) fn wav_is_fine_lpcm(path: &Path, kind: DiscKind) -> Option<u32> {
    if !path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
    {
        return None;
    }
    let (tag, channels, rate, bits, mask) = wav_format_of(path)?;
    let bits = if bits == 20 { 24 } else { bits };
    let rates: &[u32] = match kind {
        DiscKind::Dvd => &[48_000, 96_000],
        DiscKind::BluRay => &[48_000, 96_000, 192_000],
    };
    let hi_res = tag == 1
        && rates.contains(&rate)
        && matches!(bits, 16 | 24)
        && !(rate == 48_000 && bits == 16);
    let bitrate = match kind {
        DiscKind::Dvd => {
            let bitrate = u64::from(rate) * u64::from(bits) * u64::from(channels);
            ((1..=8).contains(&channels) && bitrate <= 6_144_000).then_some(bitrate)?
        }
        DiscKind::BluRay => {
            // M6.544: the channels the stream stores (2.1, 4.1, 6.1 … on a larger assignment).
            let stored = u8::try_from(channels)
                .ok()
                .and_then(|channels| disccraft_m2tsmux::bd_lpcm_stored(channels, mask))?;
            let bitrate = bd_lpcm_bitrate(u16::from(stored), rate, bits);
            (bitrate <= disccraft_psmux::es::BD_LPCM_MAX_BITRATE).then_some(bitrate)?
        }
    };
    hi_res.then(|| u32::try_from(bitrate).ok()).flatten()
}

/// Whether a Blu-ray's LPCM has a channel assignment for a WAV's `channels` on speakers `mask` (M6.347; M6.544: also
/// on a larger one).
fn bd_layout(channels: u16, mask: u32) -> bool {
    u8::try_from(channels)
        .ok()
        .and_then(|channels| disccraft_m2tsmux::bd_lpcm_layout(channels, mask))
        .is_some()
}

/// The bits a second of a Blu-ray's LPCM stream of `channels` (an odd count stored with one more, mono as two).
fn bd_lpcm_bitrate(channels: u16, rate: u32, bits: u16) -> u64 {
    u64::from(rate) * u64::from(bits) * u64::from(channels.max(2).next_multiple_of(2))
}

/// The bit rate of an MPEG-1 Layer II file (`.mp2`, `.mpa`) that goes on the disc as it is: on a PAL DVD (whose
/// players all decode MPEG audio; an NTSC disc's need not), at 48 kHz. `None` for any other file or disc: the
/// file is then converted like other sound.
pub(crate) fn dvd_mp2(path: &Path, project: &Project) -> Option<u32> {
    if project.settings.kind != DiscKind::Dvd
        || project.settings.standard != VideoStandard::Pal
        || !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mp2") || ext.eq_ignore_ascii_case("mpa"))
    {
        return None;
    }
    let (rate, kbps, _) = disccraft_psmux::es::mpa::first_frame_format(&read_head(path)?)?;
    (rate == 48_000).then(|| kbps.checked_mul(1000)).flatten()
}

/// The bitrate of a WAV file's PCM (sampling frequency x word length x channels), from its `fmt ` chunk; on a
/// Blu-ray, of the channels its stream stores (M6.544: mono as two, 2.1 and the like on a larger assignment).
fn wav_bitrate(path: &Path, kind: DiscKind) -> Option<u32> {
    let (_, channels, rate, bits, mask) = wav_format_of(path)?;
    let channels = match kind {
        DiscKind::Dvd => channels,
        DiscKind::BluRay => u8::try_from(channels)
            .ok()
            .and_then(|channels| disccraft_m2tsmux::bd_lpcm_stored(channels, mask))
            .map_or(channels, u16::from),
    };
    u32::try_from(u64::from(rate) * u64::from(bits) * u64::from(channels)).ok()
}

/// Whether a WAV file holds what a disc carries as LPCM without conversion: integer PCM, 16 bits, 48 kHz, up to
/// 8 channels (read from its `fmt ` chunk).
fn wav_is_disc_lpcm(path: &Path) -> bool {
    wav_format_of(path).is_some_and(|(tag, channels, rate, bits, _)| {
        tag == 1 && (1..=8).contains(&channels) && rate == 48_000 && bits == 16
    })
}

/// [`wav_format`] of the file `path`. M6.1073: of one whose samples are coded sound none, as it is no PCM.
fn wav_format_of(path: &Path) -> Option<WavFormat> {
    static KNOWN: Answers<(), Option<WavFormat>> = Answers::new();
    let look = || {
        let format = wav_format(&read_head(path)?);
        Some(format.filter(|_| !disccraft_transcode::is_coded_wave(path)))
    };
    KNOWN.of(path, (), look).flatten()
}

/// What [`wav_format`] tells.
type WavFormat = (u16, u16, u32, u16, u32);

/// The format tag (1 = integer PCM; the PCM sub-format of an extensible header counts as 1), channel count,
/// sample rate, bits per sample and speakers (an extensible header's channel mask, else 0) of a RIFF WAVE file's
/// `fmt ` chunk.
fn wav_format(data: &[u8]) -> Option<WavFormat> {
    if data.get(..4)? != b"RIFF" || data.get(8..12)? != b"WAVE" {
        return None;
    }
    let u16_at = |at: usize| -> Option<u16> {
        Some(u16::from_le_bytes(
            data.get(at..at.checked_add(2)?)?.try_into().ok()?,
        ))
    };
    let u32_at = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(
            data.get(at..at.checked_add(4)?)?.try_into().ok()?,
        ))
    };
    let mut at = 12usize;
    loop {
        let id = data.get(at..at.checked_add(4)?)?;
        let size = usize::try_from(u32_at(at.checked_add(4)?)?).ok()?;
        let body = at.checked_add(8)?;
        if id == b"fmt " {
            let mut tag = u16_at(body)?;
            let mut mask = 0;
            // WAVE_FORMAT_EXTENSIBLE: the real format is the first two bytes of the sub-format.
            if tag == 0xFFFE && size >= 26 {
                tag = u16_at(body.checked_add(24)?)?;
                mask = u32_at(body.checked_add(20)?)?;
            }
            return Some((
                tag,
                u16_at(body.checked_add(2)?)?,
                u32_at(body.checked_add(4)?)?,
                u16_at(body.checked_add(14)?)?,
                mask,
            ));
        }
        // Chunks are padded to an even size.
        at = body.checked_add(size)?.checked_add(size % 2)?;
    }
}

/// Return whether the extension is an MPEG video elementary stream.
fn has_passthrough_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["m2v", "mpv", "m1v"]
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
        })
}

/// Read at most the first 64 KiB of a file.
fn read_head(path: &Path) -> Option<Vec<u8>> {
    let mut file = fs::File::open(path).ok()?;
    let mut buf = vec![0u8; HEAD_BYTES];
    let mut total = 0usize;

    while total < buf.len() {
        let (_, rest) = buf.split_at_mut(total);

        match file.read(rest) {
            Ok(0) => break,
            Ok(n) => {
                total = total.checked_add(n)?;
            }
            Err(_) => return None,
        }
    }

    buf.truncate(total);
    Some(buf)
}

/// Validate the first MPEG-2 sequence header in the buffer.
pub(crate) fn first_sequence_header_matches(data: &[u8], standard: VideoStandard) -> bool {
    let mut pos = 0usize;

    while let Some(slice) = data.get(pos..pos.saturating_add(SEQUENCE_HEADER_BYTES)) {
        if slice.starts_with(&[0x00, 0x00, 0x01, 0xB3]) {
            return sequence_header_matches(slice, standard);
        }

        pos = pos.saturating_add(1);
    }

    false
}

/// Check whether a sequence header matches DVD passthrough constraints.
fn sequence_header_matches(slice: &[u8], standard: VideoStandard) -> bool {
    sequence_header_size(slice, standard).is_some_and(|(width, _)| width == 720)
}

/// The picture size of a sequence header that goes on a DVD of `standard` as it is: one of the DVD sizes (720 or
/// 704 wide at full height; 352 wide at full or half height, 4:3 only), at the standard's frame rate, 4:3 or 16:9,
/// within the bit rate a DVD plays. `None` for anything else.
fn sequence_header_size(slice: &[u8], standard: VideoStandard) -> Option<(u16, u16)> {
    let (ifo_standard, want_rate) = match standard {
        VideoStandard::Ntsc => (disccraft_ifo::Standard::Ntsc, 4u8),
        VideoStandard::Pal => (disccraft_ifo::Standard::Pal, 3u8),
    };
    let byte = |index: usize| slice.get(index).copied();
    let (b0, b1, b2, b3) = (byte(4)?, byte(5)?, byte(6)?, byte(7)?);
    let (b4, b5, b6) = (byte(8)?, byte(9)?, byte(10)?);

    let width = (u16::from(b0) << 4) | (u16::from(b1) >> 4);
    let height = (u16::from(b1 & 0x0F) << 8) | u16::from(b2);
    let aspect = b3 >> 4;
    let rate = b3 & 0x0F;
    let bit_rate = (u32::from(b4) << 10) | (u32::from(b5) << 2) | (u32::from(b6) >> 6);

    let resolution = disccraft_ifo::Resolution::of_picture(width, height, ifo_standard)?;
    let small = matches!(
        resolution,
        disccraft_ifo::Resolution::Half | disccraft_ifo::Resolution::Quarter
    );
    let fits = (aspect == 2 || (aspect == 3 && !small))
        && rate == want_rate
        && bit_rate
            .checked_mul(400)
            .is_some_and(|bits| bits <= MAX_MUX_VIDEO_BITRATE);
    fits.then_some((width, height))
}

/// The picture size in the first sequence header of `data`, when it goes on a DVD as it is (MPEG-1 video too,
/// M6.350).
pub(crate) fn first_sequence_header_size(
    data: &[u8],
    standard: VideoStandard,
) -> Option<(u16, u16)> {
    let pos = data
        .windows(4)
        .position(|window| window == [0x00, 0x00, 0x01, 0xB3])?;
    let slice = data.get(pos..pos.saturating_add(SEQUENCE_HEADER_BYTES))?;
    if is_mpeg1_at(data, pos) {
        return mpeg1_header_size(slice, standard);
    }
    sequence_header_size(slice, standard)
}

/// Whether the sequence header at `pos` of `data` is MPEG-1's: MPEG-2's is followed at once by its sequence
/// extension (start code `00 00 01 B5`), MPEG-1's by anything else (ISO/IEC 13818-2 §6.2.2: a sequence header
/// without its extension is ISO/IEC 11172-2). Its quantiser matrices hold no zero byte, so the next start code is
/// the next `00 00 01`.
fn is_mpeg1_at(data: &[u8], pos: usize) -> bool {
    let after = pos.saturating_add(SEQUENCE_HEADER_BYTES + 1);
    data.get(after..)
        .and_then(|rest| {
            rest.windows(4)
                .find(|window| window.starts_with(&[0, 0, 1]))
        })
        .is_some_and(|code| code.get(3) != Some(&0xB5))
}

/// The picture size of an MPEG-1 sequence header that goes on a DVD of `standard` as it is (M6.350): 352x240 at
/// 29.97 or 352x288 at 25 frames a second, up to 1.856 Mbit/s (any pixel aspect ratio: the title is 4:3).
fn mpeg1_header_size(slice: &[u8], standard: VideoStandard) -> Option<(u16, u16)> {
    mpeg1_header(slice, standard)
        .filter(|(_, bit_rate)| u64::from(*bit_rate) * 400 <= crate::source::MPEG1_MAX_BITRATE)
        .map(|(size, _)| size)
}

/// The picture size and bit rate field (units of 400 bit/s) of an MPEG-1 sequence header whose picture goes on a
/// DVD of `standard` (352x240 at 29.97 or 352x288 at 25 frames a second), whatever its rate.
fn mpeg1_header(slice: &[u8], standard: VideoStandard) -> Option<((u16, u16), u32)> {
    let (height, want_rate) = match standard {
        VideoStandard::Ntsc => (240, 4u8),
        VideoStandard::Pal => (288, 3u8),
    };
    let byte = |index: usize| slice.get(index).copied();
    let (b0, b1, b2, b3) = (byte(4)?, byte(5)?, byte(6)?, byte(7)?);
    let (b4, b5, b6) = (byte(8)?, byte(9)?, byte(10)?);
    let size = (
        (u16::from(b0) << 4) | (u16::from(b1) >> 4),
        (u16::from(b1 & 0x0F) << 8) | u16::from(b2),
    );
    let bit_rate = (u32::from(b4) << 10) | (u32::from(b5) << 2) | (u32::from(b6) >> 6);
    let fits = size == (352, height) && b3 & 0x0F == want_rate && b3 >> 4 != 0;
    fits.then_some((size, bit_rate))
}

/// The picture size of an MPEG-1 video marked variable (M6.362) whose first sequence header in `head` (its head)
/// fits a DVD of `standard`: `None` for anything else. Whether its rate fits is measured over the whole stream
/// ([`measured_mpeg1_rate`]).
fn variable_mpeg1_size(head: &[u8], standard: VideoStandard) -> Option<(u16, u16)> {
    let pos = head
        .windows(4)
        .position(|window| window == [0x00, 0x00, 0x01, 0xB3])?;
    if !is_mpeg1_at(head, pos) {
        return None;
    }
    let slice = head.get(pos..pos.saturating_add(SEQUENCE_HEADER_BYTES))?;
    mpeg1_header(slice, standard)
        .filter(|(_, bit_rate)| *bit_rate == crate::source::MPEG1_VARIABLE_RATE)
        .map(|(size, _)| size)
}

/// Counts the bytes of each picture of an MPEG-1 / MPEG-2 video elementary stream written to it (from one picture
/// start code `00 00 01 00` to the next).
struct PictureMeter {
    /// The last four bytes seen.
    tail: u32,
    /// The bytes since the current picture's start code began.
    since: u64,
    started: bool,
    sizes: Vec<u64>,
}

impl PictureMeter {
    fn new() -> Self {
        Self {
            tail: u32::MAX,
            since: 0,
            started: false,
            sizes: Vec::new(),
        }
    }

    /// Each picture's bytes, once the whole stream is written.
    fn sizes(mut self) -> Vec<u64> {
        if self.started {
            self.sizes.push(self.since);
        }
        self.sizes
    }
}

impl std::io::Write for PictureMeter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        for byte in data {
            self.since = self.since.saturating_add(1);
            self.tail = (self.tail << 8) | u32::from(*byte);
            if self.tail == 0x0000_0100 {
                if self.started {
                    self.sizes.push(self.since.saturating_sub(4));
                }
                self.started = true;
                self.since = 4;
            }
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The measured peak rate (bit/s) of the video at `path` (an elementary stream, or the video of a program
/// stream), read whole once and remembered by the file's path, size and time while the program runs.
fn measured_mpeg1_rate(path: &Path, standard: VideoStandard) -> Option<u64> {
    type Key = (PathBuf, u64, Option<std::time::SystemTime>, bool);
    static MEASURED: std::sync::Mutex<Option<std::collections::HashMap<Key, Option<u64>>>> =
        std::sync::Mutex::new(None);
    let metadata = fs::metadata(path).ok()?;
    let key = (
        path.to_path_buf(),
        metadata.len(),
        metadata.modified().ok(),
        standard == VideoStandard::Ntsc,
    );
    if let Some(known) = MEASURED
        .lock()
        .ok()
        .and_then(|cache| cache.as_ref().and_then(|cache| cache.get(&key).copied()))
    {
        return known;
    }
    let measure = || -> Option<u64> {
        let mut file = fs::File::open(path).ok()?;
        let mut meter = PictureMeter::new();
        let head = read_head(path)?;
        if disccraft_psmux::demux::is_program_stream(&head) {
            let _ = disccraft_psmux::demux::demux(&mut file, Some(&mut meter), None, None).ok()?;
        } else {
            let _ = std::io::copy(&mut std::io::BufReader::new(file), &mut meter).ok()?;
        }
        Some(crate::source::peak_bit_rate(meter.sizes(), standard))
    };
    let measured = measure();
    if let Ok(mut cache) = MEASURED.lock() {
        let cache = cache.get_or_insert_with(std::collections::HashMap::new);
        if cache.len() > 256 {
            cache.clear();
        }
        let _ = cache.insert(key, measured);
    }
    measured
}

/// Whether the video at `path` (an elementary stream, or the video of a program stream) is MPEG-1 (M6.350).
fn is_mpeg1_video(path: &Path) -> bool {
    let Some(mut data) = read_head(path) else {
        return false;
    };
    if disccraft_psmux::demux::is_program_stream(&data) {
        let Ok(mut file) = fs::File::open(path) else {
            return false;
        };
        let mut head = Vec::new();
        let limit = u64::try_from(HEAD_BYTES).unwrap_or(u64::MAX);
        if disccraft_psmux::demux::demux(&mut file, Some(&mut head), None, Some(limit)).is_err() {
            return false;
        }
        data = head;
    }
    data.windows(4)
        .position(|window| window == [0x00, 0x00, 0x01, 0xB3])
        .is_some_and(|pos| is_mpeg1_at(&data, pos))
}

/// The bit rate (bit/s) in the first sequence header of the video at `path` (an elementary stream, or the video of
/// a program stream): the most the stream says it uses. An MPEG-1 video marked variable is measured (M6.362).
fn header_bit_rate(path: &Path, standard: VideoStandard) -> Option<u32> {
    static KNOWN: Answers<bool, u32> = Answers::new();
    KNOWN.of(path, is_ntsc(standard), || stated_bit_rate(path, standard))
}

/// [`header_bit_rate`] from the file.
fn stated_bit_rate(path: &Path, standard: VideoStandard) -> Option<u32> {
    let mut data = read_head(path)?;
    if disccraft_psmux::demux::is_program_stream(&data) {
        let mut file = fs::File::open(path).ok()?;
        let mut head = Vec::new();
        let limit = u64::try_from(HEAD_BYTES).unwrap_or(u64::MAX);
        disccraft_psmux::demux::demux(&mut file, Some(&mut head), None, Some(limit)).ok()?;
        data = head;
    }
    let at = data
        .windows(4)
        .position(|window| window == [0x00, 0x00, 0x01, 0xB3])?;
    let byte = |index: usize| data.get(at.checked_add(index)?).copied().map(u32::from);
    let rate = (byte(8)? << 10) | (byte(9)? << 2) | (byte(10)? >> 6);
    if rate == crate::source::MPEG1_VARIABLE_RATE && is_mpeg1_at(&data, at) {
        return measured_mpeg1_rate(path, standard).and_then(|rate| u32::try_from(rate).ok());
    }
    rate.checked_mul(400)
}

/// What the streams of a timeline ask of a DVD each second, for a timeline whose video goes on the disc as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimelineRate {
    /// The timeline's id.
    pub timeline: u64,
    /// The video's bit rate (the highest of its clips' sequence headers), in bit/s.
    pub video: u32,
    /// The audio tracks' bit rates added up, in bit/s.
    pub audio: u32,
    /// What they take of the disc's bit rate with what their packs leave empty (M6.1037): PCM a twentieth more or, of an
    /// uneven number of channels, up to four fifths.
    pub packed: u32,
}

impl TimelineRate {
    /// The most a DVD's video, audio and subtitles may use together, in bit/s.
    pub const LIMIT: u32 = MAX_MUX_VIDEO_BITRATE;

    /// Video and audio together.
    #[must_use]
    pub fn total(&self) -> u32 {
        self.video.saturating_add(self.audio)
    }

    /// What Project Check says of a timeline over the [`TimelineRate::LIMIT`], or of one whose streams cannot be sent in
    /// time although the headers keep to it, to follow its name.
    #[must_use]
    pub fn problem(&self) -> String {
        if self.total() <= Self::LIMIT {
            return format!(
                "has peaks of its bit rate that leave the sound no room (video {}, audio {}, {} with its packs)",
                self.video, self.audio, self.packed
            );
        }
        format!(
            "bit rate {} exceeds {} bits per second (video {}, audio {})",
            self.total(),
            Self::LIMIT,
            self.video,
            self.audio
        )
    }
}

/// The stream rates of the timelines whose video goes on a DVD as it is (the transcoded ones get a rate that
/// fits, from the disc's budget). Timelines whose files cannot be read are left out.
#[must_use]
pub fn timeline_rates(project: &Project) -> Vec<TimelineRate> {
    let _look = OneLook::new();
    // (With the clips' own sounds, which the build joins.)
    let project = &with_clip_sounds(project);
    project
        .timelines
        .values()
        .filter_map(|timeline| {
            let video = timeline
                .videos()
                .iter()
                .filter_map(|id| {
                    let path = asset_path(project, *id).ok()?;
                    let path: &Path = &path;
                    passes_through(project, path)
                        .then(|| header_bit_rate(path, project.settings.standard))
                        .flatten()
                })
                .max()?;
            let sound = match timeline.audio.is_empty() {
                true if timeline.more_video.is_empty() => sound_brought(project, timeline)?,
                true => SoundRate::default(),
                false => sound_beside(project, timeline),
            };
            Some(TimelineRate {
                timeline: timeline.id.0,
                video,
                audio: sound.playing,
                packed: sound.packed,
            })
        })
        .collect()
}

/// What the sound that the one clip of a DVD's `timeline`, whose video goes on it as it is, brings along takes while it
/// plays. M6.1037: converted, at what it is converted to (PCM when its asset asks for that, 5.1 for more than two
/// channels); it counted as stereo, and that of a transport stream not at all.
fn sound_brought(project: &Project, timeline: &Timeline) -> Option<SoundRate> {
    let path = asset_path(project, timeline.video).ok()?;
    if let Some(sound) = container_ac3(project, &path) {
        return Some(SoundRate::steady(sound.rate));
    }
    match disccraft_transcode::probe_video(&path) {
        Ok(probe) if probe.has_audio => own_sound_rate(project, timeline, f64::INFINITY).ok(),
        // (A Video CD's is not read there.)
        Err(_) if is_program_stream_file(&path) => Some(SoundRate::steady(AC3_STEREO_BITRATE)),
        _ => Some(SoundRate::default()),
    }
}

/// The picture size of a video that goes on a DVD as it is (an elementary stream, or the video of a program
/// stream): 720 wide, or one of the smaller DVD sizes. `None` when the video would be transcoded; M6.770: also one
/// that does not start as a title does ([`is_passthrough`]).
fn dvd_picture_size(path: &Path, standard: VideoStandard) -> Option<(u16, u16)> {
    static KNOWN: Answers<bool, Option<(u16, u16)>> = Answers::new();
    let look = || Some(dvd_picture_size_in(path, read_head(path)?, standard));
    KNOWN.of(path, is_ntsc(standard), look).flatten()
}

/// [`dvd_picture_size`] of the file `path` that starts with `data`.
fn dvd_picture_size_in(
    path: &Path,
    mut data: Vec<u8>,
    standard: VideoStandard,
) -> Option<(u16, u16)> {
    if disccraft_psmux::demux::is_program_stream(&data) {
        let mut file = fs::File::open(path).ok()?;
        let mut head = Vec::new();
        let limit = u64::try_from(HEAD_BYTES).unwrap_or(u64::MAX);
        disccraft_psmux::demux::demux(&mut file, Some(&mut head), None, Some(limit)).ok()?;
        // M6.783: what its index would have to put together ([`container_video`]), M6.1082: or keep at its times.
        if disccraft_transcode::ts_index::is_in_pieces(path) || crate::demux::is_evened(path) {
            return None;
        }
        data = head;
    } else if !has_passthrough_extension(path) {
        return None;
    }
    if !crate::open_start::starts_a_title(path, &data) {
        return None;
    }
    first_sequence_header_size(&data, standard)
        .or_else(|| variable_mpeg1_fits(path, &data, standard))
}

/// The picture size of an MPEG-1 video marked variable ([`variable_mpeg1_size`]) whose measured rate a DVD
/// carries (M6.362).
fn variable_mpeg1_fits(path: &Path, head: &[u8], standard: VideoStandard) -> Option<(u16, u16)> {
    let size = variable_mpeg1_size(head, standard)?;
    measured_mpeg1_rate(path, standard)
        .filter(|rate| *rate <= crate::source::MPEG1_MAX_BITRATE)
        .map(|_| size)
}

/// Whether the video at `path` goes on the project's disc as it is: it fits ([`fits_as_is`]) and is not transcoded
/// all the same (a DVD quality preset of its own, as Encore transcodes a DVD-compliant asset a preset is picked for).
pub(crate) fn passes_through(project: &Project, path: &Path) -> bool {
    fits_as_is(project, path) && !transcode_forced(project, path)
}

/// Whether the video at `path` would go on the disc transcoded although it fits as it is, by its first pictures: its asset
/// has a setting of its own for the disc's kind (a DVD or a Blu-ray quality preset; Encore's "Don't Transcode" is no
/// setting), or M6.994: its pictures change where a title plays it ([`plays_other_kinds`]).
pub(crate) fn transcode_forced(project: &Project, path: &Path) -> bool {
    let has_preset = project.assets.values().any(|asset| {
        asset.media_file().as_ref() == path
            && match project.settings.kind {
                DiscKind::Dvd => asset.transcode_kbps.is_some(),
                DiscKind::BluRay => asset.bluray_transcode.is_some(),
            }
    });
    has_preset || plays_other_kinds(project, path)
}

/// The parts of the video at `path` that the titles play: how each clip of it is trimmed, and all of it where it stands in
/// for a chapter (a parental alternative, M13.17).
fn played_parts(project: &Project, path: &Path) -> Vec<ClipTrim> {
    let is_it = |video: &AssetId| {
        let asset = project.assets.get(video);
        asset.is_some_and(|asset| asset.media_file().as_ref() == path)
    };
    let mut parts = Vec::new();
    for timeline in project.timelines.values() {
        for (clip, video) in timeline.videos().iter().enumerate() {
            if is_it(video) {
                parts.push(timeline.video_trim(clip));
            }
        }
        let alternatives = timeline.parental_chapters.iter();
        let alternatives = alternatives.filter(|chapter| is_it(&chapter.alternative));
        parts.extend(alternatives.map(|_| ClipTrim::default()));
    }
    parts
}

/// M6.994: whether a title plays pictures of the video at `path` that are of another size, shape, rate or scan than its first
/// ones ([`disccraft_transcode::other_kinds`]): a disc says what a title's pictures are once, for all of them. They are
/// transcoded then, each shown in its own shape. A title whose clip is trimmed to the first ones takes them as they are.
#[must_use]
pub fn plays_other_kinds(project: &Project, path: &Path) -> bool {
    let parts = played_parts(project, path);
    // (The file is not looked into when no title plays it.)
    if parts.is_empty() {
        return false;
    }
    let others = disccraft_transcode::other_kinds(path);
    let rate = project.settings.frame_rate();
    let half = rate.tick_of(1).seconds() / 2.0;
    let time = |frame: u32| rate.tick_of(i64::from(frame)).seconds();
    parts.iter().any(|trim| {
        let end = trim.end.map_or(f64::INFINITY, time) - half;
        let start = time(trim.start) + half;
        others.iter().any(|(from, to)| *from < end && start < *to)
    })
}

/// M6.839: whether a 4:3 title plays the 16:9 video at `path`, or a 16:9 title the 4:3 one: it is transcoded with black
/// bars, as any other video is. As it is it would only say the title's shape ([`with_display_aspect`]) and fill its
/// frame, its picture too tall or too wide. The shape Interpret Footage gives the video is its shape here, so one whose
/// file says the wrong one goes on as it is once that is set. (Of SD video: on an HD Blu-ray the frame's size is the
/// shape.)
fn has_another_shape(project: &Project, path: &Path) -> bool {
    let mut shapes = project
        .timelines
        .values()
        .filter(|timeline| plays(project, timeline, path))
        .map(|timeline| timeline.wide(&project.settings))
        .peekable();
    // (The file is not looked into when no title plays it.)
    if shapes.peek().is_none() {
        return false;
    }
    disccraft_transcode::probe_video(path).is_ok_and(|video| shapes.any(|wide| wide != video.wide))
}

/// Whether one of `timeline`'s clips is the video at `path`.
fn plays(project: &Project, timeline: &Timeline, path: &Path) -> bool {
    timeline.videos().iter().any(|video| {
        project
            .assets
            .get(video)
            .is_some_and(|asset| asset.media_file().as_ref() == path)
    })
}

/// Whether the video of asset `asset` goes on the project's disc as it is: it fits ([`video_fits_as_is`]) and no preset
/// of its own transcodes it all the same; `false` for an asset that is not there.
#[must_use]
pub fn asset_goes_as_is(project: &Project, asset: AssetId) -> bool {
    project.assets.get(&asset).is_some_and(|found| {
        video_fits_as_is(project, asset) && !transcode_forced(project, &found.media_file())
    })
}

/// Whether video asset `asset` fits the project's disc as it is (so its setting may be "Don't Transcode", or a
/// preset that transcodes it all the same): an SD stream, or on an HD Blu-ray video of the disc's format.
#[must_use]
pub fn video_fits_as_is(project: &Project, asset: AssetId) -> bool {
    video_fits_disc(project, asset, project.settings.kind)
}

/// Whether video asset `asset` would fit a disc of `kind` as it is, with the project's TV standard and Blu-ray
/// format: on a DVD an MPEG-2 stream of a DVD picture size; on an HD Blu-ray video of its format; on an SD
/// Blu-ray a 720-wide MPEG-2 stream.
#[must_use]
pub fn video_fits_disc(project: &Project, asset: AssetId, kind: DiscKind) -> bool {
    let Some(found) = project
        .assets
        .get(&asset)
        .filter(|found| found.kind == AssetKind::Video)
    else {
        return false;
    };
    let media = found.media_file();
    let path: &Path = &media;
    let standard = project.settings.standard;
    match kind {
        DiscKind::Dvd => is_dvd_video(path, standard) && dvd_misfit(project, path).is_none(),
        // In the asset's own HD format (M6.325), else the project's.
        DiscKind::BluRay => video_fits_bluray_as(project, asset, project.asset_bd_video(asset)),
    }
}

/// Whether video asset `asset` would fit a Blu-ray title in `video` as it is (the Transcode Settings dialog asks
/// for a format being chosen, M6.325): an SD format takes a 720-wide MPEG-2 stream of the TV standard.
#[must_use]
pub fn video_fits_bluray_as(project: &Project, asset: AssetId, video: BdVideo) -> bool {
    let Some(found) = project
        .assets
        .get(&asset)
        .filter(|found| found.kind == AssetKind::Video)
    else {
        return false;
    };
    let media = found.media_file();
    if plays_other_kinds(project, &media) {
        return false;
    }
    match crate::BdVideoFormat::of_video(video) {
        Some(format) => crate::video_fits_bd(&media, format),
        None => {
            video_passes_through(&media, project.settings.standard)
                && !has_another_shape(project, &media)
        }
    }
}

/// Whether the video at `path` is a DVD's by its first pictures: an elementary stream, or the MPEG-2 of a program or
/// transport stream, that fits `standard`. A DVD takes the smaller DVD picture sizes too (704x480, 352x480, 352x240 and
/// their 576 / 288 line counterparts); a Blu-ray's SD video is 720 wide only.
fn is_dvd_video(path: &Path, standard: VideoStandard) -> bool {
    video_passes_through(path, standard) || dvd_picture_size(path, standard).is_some()
}

/// Why a video that is a DVD's by its first pictures is converted for the disc all the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DvdMisfit {
    /// It is 4:3 on a 16:9 title, or the other way round (M6.839).
    Shape,
    /// Its pictures change on the way ([`plays_other_kinds`], M6.994).
    Changes,
    /// It has a GOP longer than DVD-Video allows (M6.1033).
    LongGop(LongGop),
    /// Such a GOP no longer plays, but a clip was cut inside another one while the video was converted for it.
    Cut,
}

impl DvdMisfit {
    /// The reason in a word, for a program.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Shape => "shape",
            Self::Changes => "changes",
            Self::LongGop(_) => "longGop",
            Self::Cut => "cut",
        }
    }
}

/// Says what does not fit, to follow the video's name.
impl std::fmt::Display for DvdMisfit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Shape => write!(f, "has another shape than a timeline that plays it"),
            Self::Changes => write!(
                f,
                "changes its picture size, shape, frame rate or scanning on the way"
            ),
            Self::LongGop(gop) => write!(
                f,
                "has a GOP of {} frames at frame {}, more than the {} a DVD allows",
                gop.frames(),
                gop.start,
                gop.most_frames()
            ),
            Self::Cut => write!(f, "is cut inside a GOP"),
        }
    }
}

/// What keeps the video at `path`, a DVD's by its first pictures ([`is_dvd_video`]), from going on a DVD as it is in the
/// titles that play it.
fn dvd_misfit(project: &Project, path: &Path) -> Option<DvdMisfit> {
    if has_another_shape(project, path) {
        Some(DvdMisfit::Shape)
    } else if plays_other_kinds(project, path) {
        Some(DvdMisfit::Changes)
    } else {
        gops::misfit(project, path)
    }
}

/// Why video asset `asset`, MPEG-2 that a DVD would take by its first pictures, is converted for one; `None` when it goes
/// there as it is, or is other video. (A quality preset of its own converts it whatever it is.)
#[must_use]
pub fn dvd_mismatch(project: &Project, asset: AssetId) -> Option<DvdMisfit> {
    let found = project.assets.get(&asset);
    let media = found
        .filter(|found| found.kind == AssetKind::Video)?
        .media_file();
    is_dvd_video(&media, project.settings.standard)
        .then(|| dvd_misfit(project, &media))
        .flatten()
}

/// The videos of `project`'s titles that are converted for its DVD for nothing but a GOP longer than DVD-Video allows
/// (M6.1033), each with its longest one. One with a quality preset of its own is converted for that.
#[must_use]
pub fn long_gops(project: &Project) -> Vec<(AssetId, DvdMisfit)> {
    if project.settings.kind != DiscKind::Dvd {
        return Vec::new();
    }
    let videos = project.assets.values().filter(|asset| {
        let path = asset.media_file();
        asset.kind == AssetKind::Video
            && asset.transcode_kbps.is_none()
            && !played_parts(project, &path).is_empty()
    });
    videos
        .filter_map(|asset| Some((asset.id, dvd_mismatch(project, asset.id)?)))
        .filter(|(_, misfit)| matches!(misfit, DvdMisfit::LongGop(_)))
        .collect()
}

/// Whether the video at `path` fits the project's disc as it is.
pub(crate) fn fits_as_is(project: &Project, path: &Path) -> bool {
    let standard = project.settings.standard;
    match project.settings.kind {
        DiscKind::Dvd => is_dvd_video(path, standard) && dvd_misfit(project, path).is_none(),
        // In the titles that play it (M6.839).
        DiscKind::BluRay => {
            video_passes_through(path, standard)
                && !(project.settings.bd_video.is_sd() && has_another_shape(project, path))
        }
    }
}

/// Compute a 16 hex digit cache key for a transcode (`wide`: the title's aspect, and `gop_starts`: the frames its
/// GOPs must start at; both part of the output).
fn cache_key(
    project: &Project,
    input: &Path,
    budget: &Budget,
    (wide, gop_starts): (bool, &[u64]),
) -> Result<String, DvdError> {
    let seed = cache_seed(project, input, Some(budget), (wide, gop_starts))?;
    Ok(format!("{seed:016x}"))
}

/// M6.756: the cache file of one-pass VBR's scan of a transcode ([`TranscodeOptions::scan_file`]): `<`[`scan_key`]`>.scan`.
/// `None` for the other rate modes, which make no scan.
fn scan_file(
    project: &Project,
    input: &Path,
    cache_dir: &Path,
    (wide, gop_starts): (bool, &[u64]),
) -> Result<Option<PathBuf>, DvdError> {
    if rate_mode(project, input) != disccraft_transcode::RateMode::Vbr {
        return Ok(None);
    }
    let key = scan_key(project, input, (wide, gop_starts))?;
    Ok(Some(crate::cache::file(cache_dir, &format!("{key}.scan"))))
}

/// M6.756: the cache key of one-pass VBR's scan of a transcode: as the transcode's ([`cache_key`]) but for its bit
/// rates, so that a transcode at another rate reads the scan instead of decoding the source once more to make it.
fn scan_key(
    project: &Project,
    input: &Path,
    (wide, gop_starts): (bool, &[u64]),
) -> Result<String, DvdError> {
    let seed = cache_seed(project, input, None, (wide, gop_starts))?;
    Ok(format!("{:016x}", fnv1a64(b"scan", seed)))
}

/// The hash of a transcode's source and settings ([`cache_key`]); without its bit rates when `budget` is `None`.
fn cache_seed(
    project: &Project,
    input: &Path,
    budget: Option<&Budget>,
    (wide, gop_starts): (bool, &[u64]),
) -> Result<u64, DvdError> {
    // At the asset's own bit rate (M6.251), also when asked for the file alone (its transcode status).
    let budget = budget.map(|budget| {
        project
            .assets
            .iter()
            .find(|(id, asset)| {
                asset.media_file().as_ref() == input && fixed_video_bitrate(project, **id).is_some()
            })
            .and_then(|(id, _)| fixed_video_bitrate(project, *id))
            .map_or(*budget, |fixed| Budget {
                video_bitrate: fixed.min(budget.max_average),
                ..*budget
            })
    });
    let metadata =
        disccraft_transcode::document_metadata(input).map_err(|err| crate::io_error(input, err))?;
    let (secs, nanos) = modified_time(&metadata)?;
    let path = absolute_path_string(input);

    let mut seed = fnv1a64(path.as_bytes(), FNV_OFFSET);
    seed = fnv1a64(metadata.len().to_string().as_bytes(), seed);
    seed = fnv1a64(secs.to_string().as_bytes(), seed);
    seed = fnv1a64(nanos.to_string().as_bytes(), seed);
    seed = fnv1a64(standard_tag(project.settings.standard).as_bytes(), seed);
    if let Some(budget) = budget {
        seed = fnv1a64(budget.video_bitrate.to_string().as_bytes(), seed);
        seed = fnv1a64(budget.max_bitrate.to_string().as_bytes(), seed);
    }
    seed = fnv1a64(if wide { b"16:9" } else { b"4:3" }, seed);
    // Two passes or a constant rate make another stream (one-pass VBR leaves the older keys as they were).
    match rate_mode(project, input) {
        disccraft_transcode::RateMode::Vbr => {}
        disccraft_transcode::RateMode::Vbr2Pass => seed = fnv1a64(b"vbr2pass", seed),
        disccraft_transcode::RateMode::Cbr => seed = fnv1a64(b"cbr", seed),
    }
    // Film (23.976 by 3:2 pulldown) makes another stream (the keys of the others stay as they were).
    if film_of(project, input) {
        seed = fnv1a64(b"film", seed);
    }
    // A lower quality (Encore's "Low quality" presets) makes another stream (the best leaves the keys as they were).
    let quality = quality_of(project, input);
    if quality != disccraft_transcode::BEST_QUALITY {
        seed = fnv1a64(format!("quality:{quality}").as_bytes(), seed);
    }
    // So do Encore's rendering checkboxes (both off leaves the keys as they were).
    let rendering = rendering_of(project, input);
    if rendering.max_quality {
        seed = fnv1a64(b"max-render-quality", seed);
    }
    if rendering.frame_blend {
        seed = fnv1a64(b"frame-blend", seed);
    }
    // Interpret Footage: pixels of another shape make another picture (the keys of the others stay as they were).
    if let Some((width, height)) = disccraft_transcode::chosen_pixel_aspect(input) {
        seed = fnv1a64(format!("par:{width}:{height}").as_bytes(), seed);
    }
    // Only a video with chapters past its start has GOP starts: the keys of the others stay as they were.
    if !gop_starts.is_empty() {
        let frames: Vec<String> = gop_starts.iter().map(u64::to_string).collect();
        seed = fnv1a64(format!("gop:{}", frames.join(",")).as_bytes(), seed);
    }
    seed = misread_sound_seed(input, mirrored_seed(input, leading_seed(input, seed)));
    // M6.772: H.264 coded as fields was converted at the wrong speed before it was counted in frames.
    if disccraft_transcode::codes_fields_apart(input) {
        seed = fnv1a64(b"field pairs", seed);
    }
    // M6.773: an MPEG-2 stream of 23.976 or 59.94 frames a second was converted with its pictures at the wrong times.
    if disccraft_transcode::is_mpeg2_of_broken_frames(input) {
        seed = fnv1a64(b"broken frames", seed);
    }
    // M6.776: recordings joined end to end were converted with one's pictures between another's.
    if disccraft_transcode::ts_index::is_joined(input) {
        seed = fnv1a64(b"joined", seed);
    }
    // M6.777: a stream with pictures missing, or damaged, was converted with the others at the wrong times.
    if disccraft_transcode::has_lost_pictures(input) {
        seed = fnv1a64(b"lost pictures", seed);
    }
    // M6.1019: clips joined by copying were converted with their pictures evenly spread over the file.
    if disccraft_transcode::is_joined_apart(input) {
        seed = fnv1a64(b"joined apart", seed);
    }
    // M6.783: one that stops in the middle of a picture was converted up to that one.
    if disccraft_transcode::ends_in_a_picture(input) {
        seed = fnv1a64(b"cut end", seed);
    }
    seed = fields_seed(project, input, seed);
    // M6.790: interlaced video with more than 8-bit 4:2:0 was converted with its two fields' colours moved towards one
    // another, or scaled a field at a time.
    if disccraft_transcode::is_interlaced_with_full_chroma(input) {
        seed = fnv1a64(b"full chroma", seed);
    }
    // M6.794: interlaced ProRes, DNxHD, FFV1, … was converted as progressive video, its two fields mixed, and some
    // progressive video (FFV1, HEVC, …) as interlaced video.
    if disccraft_transcode::fields_were_misread(input) {
        seed = fnv1a64(b"container fields", seed);
    }
    // M6.799: the fields of some H.264 (its order counts against its `pic_struct`) were taken the wrong way round.
    if disccraft_transcode::fields_were_swapped(input) {
        seed = fnv1a64(b"swapped fields", seed);
    }
    // M6.836: a picture between black bars at its left and right (4:3 on a 16:9 title, an upright one) was too narrow.
    if disccraft_transcode::was_drawn_narrow(
        input,
        transcode_standard(project.settings.standard),
        wide,
    ) {
        seed = fnv1a64(b"side bars", seed);
    }
    // M6.951: scaled without "Use Maximum Render Quality", the pictures came out a little dark.
    if !rendering.max_quality
        && disccraft_transcode::is_resized(
            input,
            transcode_standard(project.settings.standard),
            wide,
        )
    {
        seed = fnv1a64(b"whole levels", seed);
    }
    // M6.838: the first picture was the one before the file's cut.
    if disccraft_transcode::started_before_its_cut(input) {
        seed = fnv1a64(b"cut start", seed);
    }
    // M6.813: the pictures of a Matroska file of nearly the disc's rate were chosen by their rounded times.
    let rate = if film_of(project, input) {
        (24_000, 1001)
    } else {
        disc_rate(project.settings.standard)
    };
    if disccraft_transcode::times_are_rounded(input, rate) {
        seed = fnv1a64(b"rounded times", seed);
    }
    // M6.814: film with 3:2 pulldown was made with its pictures at the wrong times.
    if disccraft_transcode::film_is_pulled_down(input, rate) {
        seed = fnv1a64(b"pulled down", seed);
    }
    seed = end_seed(project, input, seed);
    seed = fnv1a64(CACHE_VERSION.as_bytes(), seed);
    Ok(seed)
}

/// A video whose pictures or fields are given to the disc's fields one by one is made again where they were given to its
/// frames.
fn fields_seed(project: &Project, input: &Path, seed: u64) -> u64 {
    let mut seed = seed;
    if film_of(project, input) {
        // M6.956: interlaced video made film was mixed whole frames at a time, two moments in each, with frame blending.
        if rendering_of(project, input).frame_blend && disccraft_transcode::is_interlaced(input) {
            seed = fnv1a64(b"mixed moments", seed);
        }
        return seed;
    }
    let rate = disc_rate(project.settings.standard);
    // M6.785: progressive video of about twice the disc's frames was converted with every second one.
    if disccraft_transcode::has_a_frame_a_field(input, rate) {
        seed = fnv1a64(b"a frame a field", seed);
    }
    // M6.955: film and other progressive video of another rate was converted a whole frame at a time, one of its pictures
    // in a few shown twice as long as the others.
    if disccraft_transcode::is_paced_by_fields(input, rate) {
        seed = fnv1a64(b"by fields", seed);
    }
    // M6.956: interlaced video of another rate was converted one moment a frame, half of them left out.
    if disccraft_transcode::has_moments_of_another_rate(input, rate) {
        seed = fnv1a64(b"moments", seed);
    }
    seed
}

/// A video that ended at the wrong place is made again where it plays to its end.
fn end_seed(project: &Project, input: &Path, seed: u64) -> u64 {
    let mut seed = seed;
    if !plays_to_its_end(project, input) {
        return seed;
    }
    // M6.827: the last pictures of an MP4 that holds them back were left out, which a clip that does not stop before
    // them shows.
    if disccraft_transcode::seconds_without_the_last_pictures(input).is_some() {
        seed = fnv1a64(b"last pictures", seed);
    }
    // M6.859: the last picture of an AVI was held for as long as its sound ran on.
    if disccraft_transcode::seconds_with_the_sound_after(input).is_some() {
        seed = fnv1a64(b"held picture", seed);
    }
    seed
}

/// Whether the video at `path` plays to its end somewhere: a timeline's clip of it has no out point, or it is on no
/// timeline.
fn plays_to_its_end(project: &Project, path: &Path) -> bool {
    let mut ends = project.timelines.values().flat_map(|timeline| {
        timeline
            .videos()
            .into_iter()
            .enumerate()
            .filter(|(_, video)| {
                project
                    .assets
                    .get(video)
                    .is_some_and(|asset| asset.media_file().as_ref() == path)
            })
            .map(|(clip, _)| timeline.video_trim(clip).end)
            .collect::<Vec<_>>()
    });
    match ends.next() {
        None => true,
        Some(first) => first.is_none() || ends.any(|end| end.is_none()),
    }
}

/// M6.769: a file that starts with pictures that are not shown (an open GOP's leading ones) starts at their time, so
/// its picture and its sound are made again (the keys of the others stay as they were).
fn leading_seed(input: &Path, seed: u64) -> u64 {
    if disccraft_transcode::starts_with_unshown_pictures(input) {
        fnv1a64(b"leading", seed)
    } else {
        seed
    }
}

/// M6.959: a video whose pictures the file says are shown mirrored was converted as they are coded.
fn mirrored_seed(input: &Path, seed: u64) -> u64 {
    if disccraft_transcode::is_mirrored(input) {
        fnv1a64(b"mirrored", seed)
    } else {
        seed
    }
}

/// The sound of a file that was read wrong is made again (the keys of the others stay as they were).
fn misread_sound_seed(input: &Path, seed: u64) -> u64 {
    let mut seed = seed;
    // M6.825: that of an MP4 or M4A file above 65535 Hz was read at the wrong rate.
    if disccraft_transcode::sound_was_misread(input) {
        seed = fnv1a64(b"sound rate", seed);
    }
    // M6.850: channels other than those of the common layouts went to other speakers than their own.
    if disccraft_transcode::channels_were_misplaced(input) {
        seed = fnv1a64(b"speakers", seed);
    }
    // M6.853: Dolby Digital of more than two channels decoded from a file of its own became stereo.
    if disccraft_transcode::surrounds_were_folded(input) {
        seed = fnv1a64(b"own surrounds", seed);
    }
    // M6.854: sound whose times waver was cut and stretched by them. M6.855: AAC that lists its channels was silent in a
    // transport stream. M6.856: what comes after a change of the channels had them in the wrong places, or was silent.
    if disccraft_transcode::stream_was_misplayed(input) {
        seed = fnv1a64(b"torn", seed);
    }
    // M6.964: that of a CAF file with AAC or MP3 started with the encoder's priming, and lost as much at its end.
    if disccraft_transcode::priming_was_heard(input) {
        seed = fnv1a64(b"primed", seed);
    }
    // M6.1075: that of a MOV with mono tracks had one side of each pair.
    if disccraft_transcode::has_mono_pairs(input) {
        seed = fnv1a64(b"mono pairs", seed);
    }
    seed
}

/// The disc's frames a second (numerator, denominator).
pub(crate) fn disc_rate(standard: VideoStandard) -> (u32, u32) {
    match standard {
        VideoStandard::Ntsc => (30_000, 1001),
        VideoStandard::Pal => (25, 1),
    }
}

/// Ticks (254,016,000,000 a second) of one frame at the disc's rate: 1001/30000 s for NTSC, 1/25 s for PAL.
fn frame_ticks(standard: VideoStandard) -> u64 {
    match standard {
        VideoStandard::Ntsc => 8_475_667_200,
        VideoStandard::Pal => 10_160_640_000,
    }
}

/// The frame (at the disc's rate) nearest to `ticks` from the start of a title.
pub(crate) fn frame_at(ticks: i64, standard: VideoStandard) -> u64 {
    nearest_frame(ticks, frame_ticks(standard))
}

/// Ticks of one film picture (1001/24000 s), as a film transcode makes them.
const FILM_FRAME_TICKS: u64 = 10_594_584_000;

/// The frame `per_frame` ticks long nearest to `ticks`.
fn nearest_frame(ticks: i64, per_frame: u64) -> u64 {
    u64::try_from(ticks).map_or(0, |ticks| {
        ticks.saturating_add(per_frame / 2) / per_frame.max(1)
    })
}

/// The manual layer break's time in `timeline`, when the disc is a dual-layer DVD (DVD9) and the break is in it.
pub(crate) fn layer_break_time(project: &Project, timeline: &Timeline) -> Option<Tick> {
    project
        .settings
        .layer_break
        .filter(|point| point.timeline == timeline.id)
        .filter(|_| project.settings.capacity == Capacity::Dvd9)
        .map(|point| point.time)
}

/// The output frames where the transcode of video `path` must start a GOP: every chapter that falls in a clip of it on
/// a timeline, and the manual layer break of a dual-layer DVD there (it gets its own cell, so its own GOP), so each
/// chapter's cell begins exactly at its frame (the GOPs otherwise fall every 15 or 12 frames, and a cell would start
/// at the nearest of them); and the in and out points of every trimmed clip of it (M6.409: the clip is cut out of the
/// transcode there). M6.493: in every clip of a timeline, not only its first (a Blu-ray's playlist imported is a
/// timeline of several clips): where a clip starts on the timeline is the gaps and the trimmed lengths of the clips
/// before it, each clip's length as the timeline lays it out (its probe at the disc's rate). Past a clip whose length
/// cannot be read, the chapters fall on the nearest GOP.
fn asset_gop_starts(project: &Project, path: &Path) -> Vec<u64> {
    let frame = frame_ticks(project.settings.standard);
    // A film transcode's pictures are 23.976 a second.
    let film = film_of(project, path);
    let per_frame = if film { FILM_FRAME_TICKS } else { frame };
    let ticks_of = |frames: i64| frames.saturating_mul(i64::try_from(frame).unwrap_or(i64::MAX));
    let plays = |video: &AssetId| {
        project
            .assets
            .get(video)
            .is_some_and(|asset| asset.media_file().as_ref() == path)
    };
    let mut frames: Vec<u64> = Vec::new();
    for timeline in project.timelines.values() {
        let videos = timeline.videos();
        // The clips up to the last that plays the file are walked (the ones after it do not move it).
        let Some(last) = videos.iter().rposition(plays) else {
            continue;
        };
        let marks = cell_marks(project, timeline);
        // Where the clip starts on the timeline, in frames.
        let mut at: Option<i64> = Some(0);
        for (index, video) in videos.iter().enumerate().take(last + 1) {
            let trim = timeline.video_trim(index);
            let begin = at.map(|at| at.saturating_add(i64::from(timeline.video_gap(index))));
            let kept = clip_length(project, *video, trim);
            at = begin
                .zip(kept)
                .map(|(begin, kept)| begin.saturating_add(kept));
            if !plays(video) {
                continue;
            }
            let cuts = if film { film_trim(trim) } else { trim };
            frames.extend(
                [Some(cuts.start), cuts.end]
                    .into_iter()
                    .flatten()
                    .map(u64::from),
            );
            let Some(begin) = begin.map(ticks_of) else {
                continue;
            };
            // A time on the timeline is in the file the trimmed frames later, from where the clip starts.
            let end = kept.map(|kept| begin.saturating_add(ticks_of(kept)));
            let start = ticks_of(i64::from(trim.start));
            frames.extend(
                marks
                    .iter()
                    .filter(|time| time.0 >= begin && end.is_none_or(|end| time.0 < end))
                    .map(|time| nearest_frame(time.0 - begin + start, per_frame)),
            );
        }
    }
    frames.retain(|frame| *frame > 0);
    frames.sort_unstable();
    frames.dedup();
    frames
}

/// The times on `timeline` where a DVD cell starts: its chapters, and the manual layer break in it.
fn cell_marks(project: &Project, timeline: &Timeline) -> Vec<Tick> {
    timeline
        .chapters
        .iter()
        .map(|chapter| chapter.time)
        .chain(layer_break_time(project, timeline))
        .collect()
}

/// How many of the disc's frames the clip of `video` trimmed by `trim` plays, as the timeline lays it out (its probe at
/// the disc's rate). `None` when its length cannot be read.
pub(crate) fn clip_length(
    project: &Project,
    video: AssetId,
    trim: disccraft_project::ClipTrim,
) -> Option<i64> {
    let end = trim
        .end
        .map(i64::from)
        .or_else(|| video_frames(project, video))?;
    Some(end.saturating_sub(i64::from(trim.start)).max(0))
}

/// How many of the disc's frames the whole video `video` is shown for, as a timeline lays it out. `None` when its length
/// cannot be read.
pub(crate) fn video_frames(project: &Project, video: AssetId) -> Option<i64> {
    let probe = disccraft_transcode::probe_video(&asset_path(project, video).ok()?).ok()?;
    // `as` saturates; a clip's length is far inside the range.
    Some((probe.seconds * project.settings.frame_rate().as_f64()).round() as i64)
}

/// M6.837: for each clip of `timeline`, the frames of the black in front of it ([`Timeline::video_gap`]) where a cell
/// starts: a chapter there fell on the nearest of the black's GOPs, up to a quarter of a second away. None past a clip
/// whose length cannot be read.
fn marks_in_gaps(project: &Project, timeline: &Timeline) -> Vec<Vec<u32>> {
    if !timeline.has_video_gaps() {
        return Vec::new();
    }
    let standard = project.settings.standard;
    let marks: Vec<u64> = cell_marks(project, timeline)
        .into_iter()
        .map(|time| frame_at(time.0, standard))
        .collect();
    let mut at = Some(0_u64);
    let mut found = Vec::new();
    for (index, video) in timeline.videos().into_iter().enumerate() {
        let gap = u64::from(timeline.video_gap(index));
        let mut here: Vec<u32> = at.map_or_else(Vec::new, |at| {
            marks
                .iter()
                .filter_map(|mark| mark.checked_sub(at))
                .filter(|frame| *frame > 0 && *frame < gap)
                .filter_map(|frame| u32::try_from(frame).ok())
                .collect()
        });
        here.sort_unstable();
        here.dedup();
        found.push(here);
        at = at
            .zip(clip_length(project, video, timeline.video_trim(index)))
            .and_then(|(at, kept)| at.checked_add(gap)?.checked_add(u64::try_from(kept).ok()?));
    }
    found
}

/// The trim `trim` of a clip that is transcoded as film, in the film's pictures. M6.811: at least as many as its frames
/// can be made of (a picture is shown for two or three fields), so a clip of a frame or two is a picture or two.
fn film_trim(trim: disccraft_project::ClipTrim) -> disccraft_project::ClipTrim {
    let frame = frame_ticks(VideoStandard::Ntsc);
    let picture = |at: u32| {
        let ticks = u64::from(at).saturating_mul(frame);
        u32::try_from(nearest_frame(
            i64::try_from(ticks).unwrap_or(i64::MAX),
            FILM_FRAME_TICKS,
        ))
        .unwrap_or(u32::MAX)
    };
    let start = picture(trim.start);
    disccraft_project::ClipTrim {
        start,
        end: trim.end.map(|end| {
            let frames = end.saturating_sub(trim.start);
            let fewest = frames.saturating_mul(2).div_ceil(3);
            picture(end).clamp(
                start.saturating_add(fewest),
                start
                    .saturating_add(frames)
                    .max(start.saturating_add(fewest)),
            )
        }),
    }
}

/// The frames the part of the video `path` that `trim` keeps plays on a timeline: its length at the disc's rate, as the
/// timeline lays it out. `None` when its length cannot be read.
fn clip_frames(project: &Project, path: &Path, trim: disccraft_project::ClipTrim) -> Option<u64> {
    let seconds = disccraft_transcode::probe_video(path).ok()?.seconds;
    // `as` saturates; a clip's length is far inside the range.
    let whole = (seconds * project.settings.frame_rate().as_f64()).round() as u64;
    let end = trim.end.map_or(whole, |end| u64::from(end).min(whole));
    Some(end.saturating_sub(u64::from(trim.start)))
}

/// The aspect a video asset is transcoded with: the first timeline that plays it (else the disc's).
fn asset_wide(project: &Project, path: &Path) -> bool {
    project
        .timelines
        .values()
        .find(|timeline| plays(project, timeline, path))
        .map_or(project.settings.widescreen, |timeline| {
            timeline.wide(&project.settings)
        })
}

/// Compute a 16 hex digit cache key for an audio transcode.
pub(crate) fn audio_cache_key(input: &Path) -> Result<String, DvdError> {
    let metadata =
        disccraft_transcode::document_metadata(input).map_err(|err| crate::io_error(input, err))?;
    let (secs, nanos) = modified_time(&metadata)?;
    let path = absolute_path_string(input);

    let mut seed = fnv1a64(path.as_bytes(), FNV_OFFSET);
    seed = fnv1a64(metadata.len().to_string().as_bytes(), seed);
    seed = fnv1a64(secs.to_string().as_bytes(), seed);
    seed = fnv1a64(nanos.to_string().as_bytes(), seed);
    seed = fnv1a64(b"audio-lpcm", seed);
    seed = misread_sound_seed(input, leading_seed(input, seed));
    seed = fnv1a64(CACHE_VERSION.as_bytes(), seed);

    Ok(format!("{seed:016x}"))
}

/// Compute a 16 hex digit cache key for a slideshow transcode.
fn slideshow_cache_key(
    project: &Project,
    slideshow: &Slideshow,
    budget: &Budget,
) -> Result<String, DvdError> {
    let mut seed = fnv1a64(b"slideshow", FNV_OFFSET);
    seed = fnv1a64(CACHE_VERSION.as_bytes(), seed);
    // The slide renderer's version (2: M10.6 gave tall slides their right width; 3: M6.320 a DVD-sized still has SD
    // pixels; 4: M6.802 a GOP starts on each slide, and the slides start on the frames of their times).
    seed = fnv1a64(SLIDE_RENDER_VERSION.as_bytes(), seed);
    seed = fnv1a64(standard_tag(project.settings.standard).as_bytes(), seed);
    seed = fnv1a64(budget.video_bitrate.to_string().as_bytes(), seed);
    seed = fnv1a64(budget.max_bitrate.to_string().as_bytes(), seed);
    seed = fnv1a64(if budget.wide { b"16:9" } else { b"4:3" }, seed);
    seed = slideshow_seed(project, slideshow, seed)?;

    Ok(format!("{seed:016x}"))
}

/// `seed` with what a slideshow's pictures and audio are made of: the slides (files, lengths, fits, transitions),
/// the show's transition and its audio clips.
fn slideshow_seed(project: &Project, slideshow: &Slideshow, seed: u64) -> Result<u64, DvdError> {
    let mut seed = seed;
    seed = fnv1a64(slideshow.slides.len().to_string().as_bytes(), seed);
    seed = fnv1a64(slideshow.transition.as_str().as_bytes(), seed);
    seed = fnv1a64(slideshow.transition_duration.0.to_string().as_bytes(), seed);

    for slide in &slideshow.slides {
        if slide.duration.0 < 0 {
            return Err(DvdError::Invalid("slide duration is negative".to_string()));
        }

        let path = asset_path(project, slide.asset)?;

        let path: &Path = &path;
        let metadata = disccraft_transcode::document_metadata(path)
            .map_err(|err| crate::io_error(path, err))?;
        let (secs, nanos) = modified_time(&metadata)?;

        seed = fnv1a64(absolute_path_string(path).as_bytes(), seed);
        seed = fnv1a64(metadata.len().to_string().as_bytes(), seed);
        seed = fnv1a64(secs.to_string().as_bytes(), seed);
        seed = fnv1a64(nanos.to_string().as_bytes(), seed);
        seed = fnv1a64(slide.duration.0.to_string().as_bytes(), seed);
        seed = fnv1a64(slide.scale.as_str().as_bytes(), seed);
        // A picture whose alpha is ignored is another picture (none ignored leaves older keys as they were).
        if project
            .assets
            .get(&slide.asset)
            .is_some_and(|asset| asset.ignore_alpha)
        {
            seed = fnv1a64(b"opaque", seed);
        }
        // M6.797: a photo whose colours are not sRGB's was shown in the wrong colours.
        if disccraft_transcode::has_own_colours(path) {
            seed = fnv1a64(b"in srgb", seed);
        }
        // Interpret Footage: pixels of another shape make another picture (as a video's transcode key has it; the
        // keys of the others stay as they were).
        if let Some((width, height)) = disccraft_transcode::chosen_pixel_aspect(path) {
            seed = fnv1a64(format!("par:{width}:{height}").as_bytes(), seed);
        }
        match slide.transition {
            Some(own) => {
                seed = fnv1a64(own.kind.as_str().as_bytes(), seed);
                seed = fnv1a64(own.duration.0.to_string().as_bytes(), seed);
            }
            None => seed = fnv1a64(b"show", seed),
        }
    }
    // The pan and zoom each slide plays with (none at all leaves the keys of older builds as they were). M6.801: slides
    // that moved by an "effect" stood still in the transitions.
    for index in 0..slideshow.slides.len() {
        if let Some(effect) = slideshow.slide_effect(index) {
            seed = fnv1a64(format!("moving {index}").as_bytes(), seed);
            seed = fnv1a64(effect.pan.as_str().as_bytes(), seed);
            seed = fnv1a64(effect.zoom.as_str().as_bytes(), seed);
        }
    }
    // M6.802: after a slide the disc waits on, the transition and its pan and zoom are timed otherwise.
    let held = slideshow.held_slides(project.most_chapters());
    for (index, held) in held.into_iter().enumerate() {
        if held {
            seed = fnv1a64(format!("held {index}").as_bytes(), seed);
        }
    }

    let clips = slideshow.audio_list();
    if clips.is_empty() {
        seed = fnv1a64(b"none", seed);
    }
    // M6.851: only the first sound was heard, once, though others follow it or it starts over.
    if let Some(first) = clips.first()
        && (slideshow.loop_audio || clips.len() > 1)
        && let Ok(first) = disccraft_transcode::probe_audio_seconds(&asset_path(project, *first)?)
    {
        let show: f64 = effective_slide_durations(project, slideshow)?
            .iter()
            .map(|duration| duration.0 as f64)
            .sum();
        if first + 0.05 < show / TICKS_PER_SECOND_F64 {
            seed = fnv1a64(b"all sounds", seed);
        }
    }
    for asset in clips {
        let path = asset_path(project, asset)?;
        let path: &Path = &path;
        let metadata = disccraft_transcode::document_metadata(path)
            .map_err(|err| crate::io_error(path, err))?;
        let (secs, nanos) = modified_time(&metadata)?;

        seed = fnv1a64(absolute_path_string(path).as_bytes(), seed);
        seed = fnv1a64(metadata.len().to_string().as_bytes(), seed);
        seed = fnv1a64(secs.to_string().as_bytes(), seed);
        seed = fnv1a64(nanos.to_string().as_bytes(), seed);
        seed = misread_sound_seed(path, seed);
    }
    seed = fnv1a64(
        if slideshow.loop_audio {
            b"loop"
        } else {
            b"once"
        },
        seed,
    );
    seed = fnv1a64(
        if slideshow.fit_to_audio {
            b"fit"
        } else {
            b"own"
        },
        seed,
    );
    // M6.1047: slides of different lengths were fitted to the sound in proportion, not equally.
    if slideshow.fit_to_audio && !slideshow.audio_list().is_empty() && slideshow.lengths_differ() {
        seed = fnv1a64(b"equal lengths", seed);
    }
    // M6.1048: those of a show of more slides than its sound has room for were shorter.
    if slideshow.fit_to_audio
        && !slideshow.audio_list().is_empty()
        && effective_slide_durations(project, slideshow)?
            .first()
            .is_some_and(|length| *length == disccraft_project::SHORTEST_FITTED)
    {
        seed = fnv1a64(b"tenths", seed);
    }

    Ok(seed)
}

/// Return an absolute path string, falling back to the original path.
fn absolute_path_string(path: &Path) -> String {
    std::path::absolute(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// Return modified time as seconds and nanoseconds since the UNIX epoch.
fn modified_time(metadata: &fs::Metadata) -> Result<(u64, u64), DvdError> {
    let time = metadata
        .modified()
        .map_err(|err| DvdError::Invalid(format!("cannot read modified time: {err}")))?;
    let duration = time.duration_since(UNIX_EPOCH).unwrap_or_default();

    Ok((duration.as_secs(), u64::from(duration.subsec_nanos())))
}

/// Return the cache standard tag.
fn standard_tag(standard: VideoStandard) -> &'static str {
    match standard {
        VideoStandard::Ntsc => "ntsc",
        VideoStandard::Pal => "pal",
    }
}

/// Convert the project standard to the transcode standard.
fn transcode_standard(standard: VideoStandard) -> Standard {
    match standard {
        VideoStandard::Ntsc => Standard::Ntsc,
        VideoStandard::Pal => Standard::Pal,
    }
}

/// The marker that only the picture of the transcode `key` is finished (M6.963), not its sound: the titles made of it
/// have other sound. A DiscCraft that does not know it finds no finished transcode (`{key}.ok`) and makes one.
fn picture_marker(key: &str) -> String {
    format!("{key}.video.ok")
}

/// Transcode the picture of `input` into a cache part file and publish it atomically as `{key}.m2v`. Its sound is made
/// apart ([`title_sound_to_cache`]), and only for a title that plays it (M6.963: it was made for every one, 1.4 GB for
/// two hours; and the build stopped at sound that does not decode though another track took its place).
fn transcode_to_cache(
    asset_name: &str,
    input: &Path,
    cache_dir: &Path,
    key: &str,
    options: &TranscodeOptions,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<(), DvdError> {
    fs::create_dir_all(cache_dir).map_err(|err| crate::io_error(cache_dir, err))?;

    let video_part = crate::cache::file(cache_dir, &format!("{key}.{}.m2v.part", part_number()));
    let mut progress_cb = |fraction: f32| progress(asset_name, fraction);

    if let Err(err) =
        disccraft_transcode::transcode_video(input, &video_part, options, &mut progress_cb)
    {
        let _ = fs::remove_file(&video_part);
        return Err(transcode_error(input, &err));
    }

    let video_out = crate::cache::file(cache_dir, &format!("{key}.m2v"));
    if let Err(err) = fs::rename(&video_part, &video_out) {
        let _ = fs::remove_file(&video_part);
        return Err(crate::io_error(&video_part, err));
    }
    let marker = crate::cache::file(cache_dir, &picture_marker(key));
    fs::write(&marker, b"ok").map_err(|err| {
        let _ = fs::remove_file(&video_out);
        crate::io_error(&marker, err)
    })
}

/// The sound of the transcode `key` of `input`, whose picture is made ([`transcode_to_cache`]), published as
/// `{key}.wav`: `None` when the file has none. The transcode is then a whole one (`{key}.ok`).
fn title_sound_to_cache(
    input: &Path,
    cache_dir: &Path,
    key: &str,
    options: &TranscodeOptions,
) -> Result<Option<PathBuf>, DvdError> {
    let audio_part = crate::cache::file(cache_dir, &format!("{key}.{}.wav.part", part_number()));
    let audio_out = crate::cache::file(cache_dir, &format!("{key}.wav"));
    let made = disccraft_transcode::transcode_title_sound(input, &audio_part, options);
    let made = made.map_err(|err| {
        let _ = fs::remove_file(&audio_part);
        transcode_error(input, &err)
    })?;
    if made.is_some()
        && let Err(err) = fs::rename(&audio_part, &audio_out)
    {
        let _ = fs::remove_file(&audio_part);
        return Err(crate::io_error(&audio_part, err));
    }
    let marker = crate::cache::file(cache_dir, &format!("{key}.ok"));
    fs::write(&marker, b"ok").map_err(|err| crate::io_error(&marker, err))?;
    let _ = fs::remove_file(crate::cache::file(cache_dir, &picture_marker(key)));
    Ok(made.map(|_| audio_out))
}

fn transcode_error(input: &Path, err: &disccraft_transcode::TranscodeError) -> DvdError {
    DvdError::Unsupported(format!("transcode {}: {err}", input.display()))
}

/// Transcode one slideshow into cache part files and publish them atomically.
fn transcode_slideshow_to_cache(
    project: &Project,
    slideshow: &Slideshow,
    cache_dir: &Path,
    key: &str,
    budget: &Budget,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<(PathBuf, Option<PathBuf>), DvdError> {
    fs::create_dir_all(cache_dir).map_err(|err| crate::io_error(cache_dir, err))?;

    let video_part = crate::cache::file(cache_dir, &format!("{key}.{}.m2v.part", part_number()));
    let audio_part = crate::cache::file(cache_dir, &format!("{key}.{}.wav.part", part_number()));
    let options = TranscodeOptions {
        standard: transcode_standard(project.settings.standard),
        video_bitrate: budget.video_bitrate,
        max_bitrate: budget.max_bitrate,
        wide: budget.wide,
        gop_starts: Vec::new(),
        mode: disccraft_transcode::RateMode::Vbr,
        film: false,
        quality: disccraft_transcode::BEST_QUALITY,
        rendering: disccraft_transcode::Rendering::default(),
        scan_file: None,
    };

    let slide_inputs = slideshow_inputs(project, slideshow)?;
    let audio_paths = slideshow_audio_paths(project, slideshow)?;
    let name = slideshow.name.as_str();
    let transition = Transition {
        kind: transition_kind(slideshow.transition),
        seconds: slide_seconds(slideshow.transition_duration)?,
    };

    let mut progress_cb = |fraction: f32| progress(name, fraction);

    if let Err(err) = render_slideshow(
        &slide_inputs,
        transition,
        &audio_paths,
        slideshow.loop_audio,
        &video_part,
        &audio_part,
        &options,
        &mut progress_cb,
    ) {
        remove_parts(&video_part, &audio_part);
        return Err(DvdError::Unsupported(format!(
            "transcode slideshow {name}: {err}"
        )));
    }

    let video_out = crate::cache::file(cache_dir, &format!("{key}.m2v"));
    let audio_out = crate::cache::file(cache_dir, &format!("{key}.wav"));
    let marker = crate::cache::file(cache_dir, &format!("{key}.ok"));

    if let Err(err) = fs::rename(&video_part, &video_out) {
        remove_parts(&video_part, &audio_part);
        return Err(crate::io_error(&video_part, err));
    }

    if !audio_part.is_file() {
        cleanup_outputs(&video_out, None);
        return Err(DvdError::Unsupported("slideshow audio missing".to_string()));
    }

    if let Err(err) = fs::rename(&audio_part, &audio_out) {
        remove_parts(&video_part, &audio_part);
        cleanup_outputs(&video_out, None);
        return Err(crate::io_error(&audio_part, err));
    }

    if let Err(err) = fs::write(&marker, b"ok") {
        cleanup_outputs(&video_out, Some(&audio_out));
        return Err(crate::io_error(&marker, err));
    }

    Ok((video_out, Some(audio_out)))
}

/// An HD Blu-ray disc's slideshow title: its pictures as H.264 of `options` (ROADMAP M10.6), encoded once and
/// kept in `cache_dir` (by the slides, the show's settings and the format). Returns the elementary stream's file
/// and its access-unit index's ([`disccraft_transcode::hd::read_h264_index`]).
///
/// # Errors
///
/// When a slide cannot be read or encoded, or the cache cannot be written.
pub fn encode_hd_slideshow(
    project: &Project,
    slideshow: &Slideshow,
    cache_dir: &Path,
    options: &disccraft_transcode::hd::HdOptions,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<(PathBuf, PathBuf), DvdError> {
    let mut seed = fnv1a64(b"hd-slideshow", FNV_OFFSET);
    seed = fnv1a64(SLIDE_RENDER_VERSION.as_bytes(), seed);
    let format = format!(
        "{}x{} {}/{} {} {}",
        options.width,
        options.height,
        options.fps_num,
        options.fps_den,
        options.target_kbps,
        options.max_kbps
    );
    seed = fnv1a64(format.as_bytes(), seed);
    // 1080i coded as H.264 (M12.28) is another stream than the format's MPEG-2, and so is a progressive format coded
    // as MPEG-2 (M10.39) than its H.264 (the keys of the others as they were).
    if options.interlaced {
        seed = fnv1a64(b"h264-interlaced", seed);
    }
    let progressive = !matches!((options.fps_num, options.fps_den), (30_000, 1001) | (25, 1));
    if options.codec == disccraft_transcode::hd::HdCodec::Mpeg2 && progressive {
        seed = fnv1a64(b"mpeg2-progressive", seed);
    }
    // An SD Blu-ray's H.264 shown 16:9 (M10.41): its pixels are another shape.
    if options.wide {
        seed = fnv1a64(b"wide", seed);
    }
    // M6.875: a GOP starts on each slide of an H.264 show (as MPEG-2's did already).
    if options.codec != disccraft_transcode::hd::HdCodec::Mpeg2 && slideshow.slides.len() > 1 {
        seed = fnv1a64(b"a gop a slide", seed);
    }
    seed = slideshow_seed(project, slideshow, seed)?;
    let es = crate::cache::file(cache_dir, &format!("hd-{seed:016x}.h264"));
    let index = crate::cache::file(cache_dir, &format!("hd-{seed:016x}.idx"));
    // M6.1029: one from before with pictures a Blu-ray player gets late is made again.
    let late = || {
        disccraft_transcode::hd::read_h264_index(&index)
            .is_ok_and(|units| !disccraft_transcode::hd::fits_the_buffer(&units, options))
    };
    if es.is_file() && index.is_file() && !late() {
        return Ok((es, index));
    }

    fs::create_dir_all(cache_dir).map_err(|err| crate::io_error(cache_dir, err))?;
    let es_part = crate::cache::file(
        cache_dir,
        &format!("hd-{seed:016x}.{}.h264.part", part_number()),
    );
    let index_part = crate::cache::file(
        cache_dir,
        &format!("hd-{seed:016x}.{}.idx.part", part_number()),
    );
    let slides = slideshow_inputs(project, slideshow)?;
    let transition = Transition {
        kind: transition_kind(slideshow.transition),
        seconds: slide_seconds(slideshow.transition_duration)?,
    };
    let label = format!("HD: {}", slideshow.name);
    if let Err(err) = render_slideshow_hd(
        &slides,
        transition,
        (&es_part, &index_part),
        options,
        &mut |fraction| progress(&label, fraction),
    ) {
        remove_parts(&es_part, &index_part);
        return Err(DvdError::Unsupported(format!(
            "transcode slideshow {}: {err}",
            slideshow.name
        )));
    }
    // The index last: the stream is only taken with its index.
    if let Err(err) = fs::rename(&es_part, &es) {
        remove_parts(&es_part, &index_part);
        return Err(crate::io_error(&es_part, err));
    }
    if let Err(err) = fs::rename(&index_part, &index) {
        remove_parts(&es_part, &index_part);
        return Err(crate::io_error(&index_part, err));
    }
    Ok((es, index))
}

/// The renderer's transition kind for the project's.
fn transition_kind(kind: disccraft_project::TransitionKind) -> SlideTransition {
    match kind {
        disccraft_project::TransitionKind::None => SlideTransition::None,
        disccraft_project::TransitionKind::CrossDissolve => SlideTransition::CrossDissolve,
        disccraft_project::TransitionKind::DipToBlack => SlideTransition::DipToBlack,
        disccraft_project::TransitionKind::Wipe => SlideTransition::Wipe,
    }
}

fn slideshow_inputs(project: &Project, slideshow: &Slideshow) -> Result<Vec<SlideInput>, DvdError> {
    let mut inputs = Vec::with_capacity(slideshow.slides.len());

    let durations = effective_slide_durations(project, slideshow)?;
    let held = slideshow.held_slides(project.most_chapters());
    for (index, (slide, duration)) in slideshow.slides.iter().zip(durations).enumerate() {
        let path = asset_path(project, slide.asset)?;
        let path: &Path = &path;
        let seconds = slide_seconds(duration)?;
        inputs.push(SlideInput {
            image: path.to_path_buf(),
            seconds,
            fit: match slide.scale {
                disccraft_project::SlideScale::ScaleAndMatte => SlideFit::ScaleAndMatte,
                disccraft_project::SlideScale::ScaleAndCrop => SlideFit::ScaleAndCrop,
                disccraft_project::SlideScale::NoScale => SlideFit::NoScale,
            },
            transition: match slide.transition {
                Some(own) => Some(Transition {
                    kind: transition_kind(own.kind),
                    seconds: slide_seconds(own.duration)?,
                }),
                None => None,
            },
            // The slide's own pan and zoom, or a random one when the show asks for them.
            motion: slideshow.slide_effect(index).map(slide_motion),
            opaque: project
                .assets
                .get(&slide.asset)
                .is_some_and(|asset| asset.ignore_alpha),
            held: held.get(index).copied().unwrap_or(false),
        });
    }

    Ok(inputs)
}

fn slideshow_audio_paths(
    project: &Project,
    slideshow: &Slideshow,
) -> Result<Vec<PathBuf>, DvdError> {
    slideshow
        .audio_list()
        .into_iter()
        .map(|asset| asset_path(project, asset).map(std::borrow::Cow::into_owned))
        .collect()
}

/// The slides' durations as built: their own, or — with "Fit Slideshow to Audio Duration" — equal ones, so that the
/// show lasts as long as the audio clips together ([`Slideshow::lengths_shown`]).
pub(crate) fn effective_slide_durations(
    project: &Project,
    slideshow: &Slideshow,
) -> Result<Vec<Tick>, DvdError> {
    if !slideshow.fit_to_audio {
        return Ok(slideshow.lengths_shown(None));
    }
    let clips = slideshow_audio_paths(project, slideshow)?;
    let mut audio_seconds = 0.0_f64;
    for clip in &clips {
        // M6.852: files of sound alone (they were asked for their picture, and the build stopped).
        audio_seconds += disccraft_transcode::probe_audio_seconds(clip)
            .map_err(|err| DvdError::Invalid(format!("probe {}: {err}", clip.display())))?;
    }
    Ok(slideshow.lengths_shown(Some(audio_seconds)))
}

/// Ticks per second of [`Tick`], as a float for scaling.
const TICKS_PER_SECOND_F64: f64 = 254_016_000_000.0;

/// Transcode sound stream `stream` (0: the first) of one audio asset into cache part files and publish it
/// atomically.
fn transcode_audio_to_cache(
    input: &Path,
    cache_dir: &Path,
    (key, stream): (&str, usize),
) -> Result<PathBuf, DvdError> {
    fs::create_dir_all(cache_dir).map_err(|err| crate::io_error(cache_dir, err))?;

    let wav_out = crate::cache::file(cache_dir, &format!("{key}.wav"));
    let marker = crate::cache::file(cache_dir, &format!("{key}.ok"));

    if marker.is_file() && wav_out.is_file() {
        return Ok(wav_out);
    }

    let part = crate::cache::file(cache_dir, &format!("{key}.{}.wav.part", part_number()));

    if let Err(err) = disccraft_transcode::transcode_audio_stream(
        input,
        stream,
        &part,
        None,
        disccraft_transcode::Fold::FiveOne,
    ) {
        fs::remove_file(&part).unwrap_or(());
        return Err(DvdError::Unsupported(format!(
            "transcode audio {}: {err}",
            input.display()
        )));
    }

    if let Err(err) = fs::rename(&part, &wav_out) {
        fs::remove_file(&part).unwrap_or(());
        return Err(crate::io_error(&part, err));
    }

    if let Err(err) = fs::write(&marker, b"ok") {
        fs::remove_file(&wav_out).unwrap_or(());
        return Err(crate::io_error(&marker, err));
    }

    Ok(wav_out)
}

/// The AC-3 soundtrack made from a cached transcode's WAV (Dolby Digital, as Encore transcodes audio), cached next to
/// it: `{wav stem}.ac3-2.ac3`, written through a part file so an interrupted encode is never taken for a finished one.
/// One made by an encoder before ([`OLD_AC3_CACHE_VERSIONS`]) is not used, and goes when the new one is there.
///
/// # Errors
///
/// [`DvdError::Unsupported`] when the WAV cannot be encoded, and I/O errors.
pub(crate) fn ac3_soundtrack(wav: &Path) -> Result<PathBuf, DvdError> {
    let stem = wav
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let out = wav.with_file_name(format!("{stem}.{AC3_CACHE_VERSION}.ac3"));
    if out.is_file() {
        return Ok(out);
    }
    let part = wav.with_file_name(format!(
        "{stem}.{AC3_CACHE_VERSION}.{}.ac3.part",
        part_number()
    ));
    if let Err(err) = disccraft_ac3enc::encode_wav(wav, &part) {
        fs::remove_file(&part).unwrap_or(());
        return Err(DvdError::Unsupported(format!(
            "AC-3 {}: {err}",
            wav.display()
        )));
    }
    if let Err(err) = fs::rename(&part, &out) {
        fs::remove_file(&part).unwrap_or(());
        return Err(crate::io_error(&part, err));
    }
    for old in OLD_AC3_CACHE_VERSIONS {
        fs::remove_file(wav.with_file_name(format!("{stem}.{old}.ac3"))).unwrap_or(());
    }
    Ok(out)
}

/// Remove transcode part files, ignoring missing files.
fn remove_parts(video_part: &Path, audio_part: &Path) {
    fs::remove_file(video_part).unwrap_or(());
    fs::remove_file(audio_part).unwrap_or(());
}

/// Remove published cache outputs after a late failure.
fn cleanup_outputs(video_out: &Path, audio_out: Option<&Path>) {
    fs::remove_file(video_out).unwrap_or(());
    if let Some(path) = audio_out {
        fs::remove_file(path).unwrap_or(());
    }
}

/// Compute FNV-1a 64 over bytes starting from a seed.
fn fnv1a64(bytes: &[u8], seed: u64) -> u64 {
    let mut hash = seed;

    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }

    hash
}

#[cfg(test)]
mod tests {
    /// M6.837: a chapter in the empty place between two clips (or in front of the first) starts a GOP of the black there,
    /// so its DVD cell starts on its frame. It fell on the nearest of the black's own GOPs, up to a quarter of a second
    /// away.
    #[test]
    fn a_chapter_in_the_black_between_clips_starts_a_gop() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let first = project.add_asset(Path::new("first.m2v"))?;
        let second = project.add_asset(Path::new("second.m2v"))?;
        let id = project.add_timeline(first, Some("Gaps".to_string()))?;
        let frame = i64::try_from(super::frame_ticks(VideoStandard::Ntsc))?;
        let timeline = project.timeline_mut(id).ok_or("no timeline")?;
        timeline.more_video = vec![second];
        // 20 frames of black, 100 frames, 60 frames of black, 50 frames.
        timeline.video_gaps = vec![20, 60];
        timeline.video_trims = [(10, 110), (0, 50)]
            .map(|(start, end)| disccraft_project::ClipTrim {
                start,
                end: Some(end),
            })
            .to_vec();
        assert_eq!(
            super::marks_in_gaps(&project, timeline_of(&project, id)?),
            [[]; 2] as [[u32; 0]; 2]
        );
        // In the first black, in the first clip, at the start of the second black, twice in it (one of them between two
        // frames, as a chapter typed in seconds is), at the start of the second clip.
        for at in [
            7 * frame,
            70 * frame,
            120 * frame,
            127 * frame + frame / 3,
            163 * frame,
            180 * frame,
        ] {
            project.add_chapter(id, disccraft_project::Tick(at), None)?;
        }
        let marks = super::marks_in_gaps(&project, timeline_of(&project, id)?);
        assert_eq!(marks, [vec![7], vec![7, 43]]);

        // The GOPs of the second black: the chapters', and no GOP is longer than the 15 frames it had.
        let stream = super::black_video((60, &[7, 43]), VideoStandard::Ntsc, true)?;
        let (mut pictures, mut gops) = (0_u32, Vec::new());
        for code in stream.windows(4) {
            match code {
                [0, 0, 1, 0xB8] => gops.push(pictures),
                [0, 0, 1, 0] => pictures += 1,
                _ => {}
            }
        }
        assert_eq!(pictures, 60);
        assert_eq!(gops, [0, 7, 22, 37, 43, 58]);
        Ok(())
    }

    fn timeline_of(
        project: &Project,
        id: disccraft_project::TimelineId,
    ) -> Result<&disccraft_project::Timeline, Box<dyn Error>> {
        Ok(project.timelines.get(&id).ok_or("no timeline")?)
    }

    /// M6.723: a soundtrack made by the AC-3 encoder before M9.124 (`ac3-1`) is not used again: the cached WAV is
    /// encoded anew, and the old soundtrack goes.
    #[test]
    fn an_older_encoders_soundtrack_is_made_again() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("ac3-again")?;
        // A tenth of a second of a 1 kHz tone, stereo, 48 kHz, 16 bits.
        let frames = 4_800_u32;
        let mut wav = b"RIFF".to_vec();
        wav.extend_from_slice(&(36 + frames * 4).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&[1, 0, 2, 0]);
        wav.extend_from_slice(&48_000_u32.to_le_bytes());
        wav.extend_from_slice(&192_000_u32.to_le_bytes());
        wav.extend_from_slice(&[4, 0, 16, 0]);
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 4).to_le_bytes());
        for frame in 0..frames {
            let phase = f64::from(frame) * std::f64::consts::TAU * 1_000.0 / 48_000.0;
            let sample = (phase.sin() * 8_000.0) as i16;
            wav.extend_from_slice(&sample.to_le_bytes());
            wav.extend_from_slice(&sample.to_le_bytes());
        }
        let source = dir.join("sound.wav");
        fs::write(&source, wav)?;
        let old = dir.join("sound.ac3-1.ac3");
        fs::write(&old, b"made by the encoder before")?;

        let made = super::ac3_soundtrack(&source)?;
        assert_eq!(made, dir.join("sound.ac3-2.ac3"));
        assert_eq!(
            fs::read(&made)?.get(..2),
            Some(&[0x0B, 0x77][..]),
            "an AC-3 frame"
        );
        assert!(!old.exists(), "the old soundtrack goes");
        // The next build takes the new one as it is.
        let stamp = fs::metadata(&made)?.modified()?;
        assert_eq!(super::ac3_soundtrack(&source)?, made);
        assert_eq!(fs::metadata(&made)?.modified()?, stamp);
        Ok(())
    }

    /// A clip moved along its track: its WAV gets that much silence in front, sample for sample.
    #[test]
    fn a_moved_audio_clip_starts_with_silence() {
        assert_eq!(super::delay_samples(0, VideoStandard::Ntsc), 0);
        // 30 NTSC frames are 1.001 s; 25 PAL frames one second.
        assert_eq!(super::delay_samples(30, VideoStandard::Ntsc), 48_048);
        assert_eq!(super::delay_samples(1, VideoStandard::Ntsc), 1602);
        assert_eq!(super::delay_samples(25, VideoStandard::Pal), 48_000);

        let dir = std::env::temp_dir().join(format!("disccraft-delay-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A stereo WAV with a "LIST" chunk before its data, and a data length that says more than is there.
        let sound: Vec<u8> = (1..=40u8).collect();
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF\0\0\0\0WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&[1, 0, 2, 0, 0x80, 0xBB, 0, 0, 0, 0xEE, 2, 0, 4, 0, 16, 0]);
        wav.extend_from_slice(b"LIST");
        wav.extend_from_slice(&3u32.to_le_bytes());
        wav.extend_from_slice(b"abc\0");
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&1000u32.to_le_bytes());
        wav.extend_from_slice(&sound);
        // A torn last frame is left out.
        wav.extend_from_slice(&[9, 9]);
        let input = dir.join("in.wav");
        std::fs::write(&input, &wav).unwrap();
        let out = super::delayed_wav(&input, &dir, "key", 3).unwrap();
        assert_eq!(out.file_name().unwrap(), "key.delay3.wav");
        let made = std::fs::read(&out).unwrap();
        assert_eq!(&made[0..4], b"RIFF");
        assert_eq!(
            u32::from_le_bytes(made[4..8].try_into().unwrap()),
            36 + 12 + 40
        );
        assert_eq!(&made[20..36], &wav[20..36]);
        assert_eq!(&made[36..40], b"data");
        assert_eq!(
            u32::from_le_bytes(made[40..44].try_into().unwrap()),
            12 + 40
        );
        assert_eq!(&made[44..56], &[0u8; 12]);
        assert_eq!(&made[56..], &sound[..]);
        // Asked again, it is there already.
        std::fs::remove_file(&input).unwrap();
        assert_eq!(super::delayed_wav(&input, &dir, "key", 3).unwrap(), out);
        // Not a WAV: refused, nothing left behind.
        let junk = dir.join("junk.wav");
        std::fs::write(&junk, b"not a wave file at all").unwrap();
        assert!(super::delayed_wav(&junk, &dir, "junk", 3).is_err());
        assert!(!dir.join("junk.delay3.wav").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::{
        AC3_STEREO_BITRATE, AudioKind, Budget, LPCM_STEREO_BITRATE, MAX_MUX_VIDEO_BITRATE,
        TICKS_PER_SECOND, TranscodeStatus, VideoStandard, audio_cache_key, audio_kind,
        budget_with_probe, clips_to_transcode, estimate_with_probe, fnv1a64, is_passthrough,
        max_bitrate_for_audio_bitrate, passes_through, slideshow_cache_key, transcode_status,
        video_fits_as_is,
    };
    use crate::DvdError;
    use disccraft_project::{Capacity, DiscKind, Project, Tick};
    use std::error::Error;
    use std::fs;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::time::SystemTime;

    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

    #[test]
    fn fnv1a64_known_values() {
        assert_eq!(fnv1a64(b"", FNV_OFFSET), FNV_OFFSET);
        assert_eq!(fnv1a64(b"a", FNV_OFFSET), 0xaf63dc4c8601ec8c);
    }

    #[test]
    fn is_passthrough_checks_sequence_header() -> Result<(), Box<dyn Error>> {
        let path = temp_path("m2v");
        write_sequence_header(&path)?;

        assert!(is_passthrough(&path, VideoStandard::Ntsc));
        assert!(!is_passthrough(&path, VideoStandard::Pal));
        // The smaller DVD picture sizes: sequence headers of 704x480, 352x480 and 352x240 at 29.97, 4:3, 4 Mbps;
        // 352 wide is 4:3 only, and other sizes are not DVD sizes.
        let header = |width: u16, height: u16, aspect: u8| {
            let [w_hi, w_lo] = (width << 4).to_be_bytes();
            let [h_hi, h_lo] = height.to_be_bytes();
            vec![
                0,
                0,
                1,
                0xB3,
                w_hi,
                w_lo | h_hi,
                h_lo,
                (aspect << 4) | 4,
                0x09,
                0xC4,
                0x20,
            ]
        };
        let size = |width, height, aspect| {
            super::first_sequence_header_size(&header(width, height, aspect), VideoStandard::Ntsc)
        };
        assert_eq!(size(720, 480, 2), Some((720, 480)));
        assert_eq!(size(704, 480, 3), Some((704, 480)));
        assert_eq!(size(352, 480, 2), Some((352, 480)));
        assert_eq!(size(352, 240, 2), Some((352, 240)));
        assert_eq!(size(352, 480, 3), None);
        assert_eq!(size(640, 480, 2), None);
        assert_eq!(size(352, 288, 2), None);
        fs::remove_file(&path).unwrap_or(());

        let mp4 = temp_path("mp4");
        write_sequence_header(&mp4)?;

        assert!(!is_passthrough(&mp4, VideoStandard::Ntsc));
        fs::remove_file(&mp4).unwrap_or(());

        Ok(())
    }

    /// M6.770: a DVD-sized stream goes on the disc as it is only when it starts with a closed GOP: one cut out of a
    /// longer recording at an open GOP, or in the middle of one, is transcoded (the build's parser refuses it).
    #[test]
    fn a_stream_cut_out_of_a_longer_one_is_transcoded() -> Result<(), Box<dyn Error>> {
        // 720x480, 4:3, 29.97: a sequence header and its extension, a GOP header, an I picture and its extension.
        let sequence = [
            0, 0, 1, 0xB3, 0x2D, 0x01, 0xE0, 0x24, 0x13, 0x88, 0x23, 0x80, 0, 0, 1, 0xB5, 0x14,
            0x8A, 0, 1, 0, 0,
        ];
        let gop = |closed: bool| [0, 0, 1, 0xB8, 0, 8, 0x0B, if closed { 0x40 } else { 0 }];
        let picture = [
            0, 0, 1, 0, 0, 0x8F, 0xFF, 0xF8, 0, 0, 1, 0xB5, 0x8F, 0xFF, 0xF3, 0x41, 0x80, 0, 0, 0,
            1, 1,
        ];
        let data = vec![0xFF; 4096];
        for (name, bytes, whole) in [
            (
                "a closed GOP",
                [&sequence[..], &gop(true), &picture, &data].concat(),
                true,
            ),
            (
                "an open GOP",
                [&sequence[..], &gop(false), &picture, &data].concat(),
                false,
            ),
            (
                "the middle of a GOP",
                [&picture[..], &data, &sequence, &gop(true), &picture, &data].concat(),
                false,
            ),
        ] {
            let path = temp_path("m2v");
            fs::write(&path, bytes)?;
            assert_eq!(is_passthrough(&path, VideoStandard::Ntsc), whole, "{name}");
            let size = super::dvd_picture_size(&path, VideoStandard::Ntsc);
            assert_eq!(size, whole.then_some((720, 480)), "{name}");
            fs::remove_file(&path)?;
        }
        Ok(())
    }

    #[test]
    fn estimate_lists_the_size_of_each_timeline() -> Result<(), Box<dyn Error>> {
        let m2v = temp_path("m2v");
        write_sequence_header(&m2v)?;
        let size = fs::metadata(&m2v)?.len();

        let mut project = Project::default();
        let compliant = project.add_asset(&m2v)?;
        let movie = project.add_asset(Path::new("movie.mp4"))?;
        let as_is = project.add_timeline(compliant, None)?;
        let transcoded = project.add_timeline(movie, None)?;

        let estimate = estimate_with_probe(&project, &|_path: &Path| Ok::<f64, DvdError>(60.0));
        fs::remove_file(&m2v).unwrap_or(());
        let estimate = estimate?;

        let sizes: Vec<_> = estimate.timelines.clone();
        // M6.498: each with what multiplexing adds to it.
        let muxed = |bytes: u64| bytes + super::mux_bytes(bytes, 60.0);
        assert_eq!(sizes.first(), Some(&(as_is, muxed(size))));
        // 60 seconds at the video bitrate plus its AC-3 soundtrack.
        let expected =
            (60 * (u64::from(estimate.video_bitrate) + u64::from(AC3_STEREO_BITRATE))) / 8;
        assert_eq!(sizes.get(1), Some(&(transcoded, muxed(expected))));
        Ok(())
    }

    #[test]
    fn transcode_status_classifies_assets() -> Result<(), Box<dyn Error>> {
        let m2v = temp_path("m2v");
        write_sequence_header(&m2v)?;
        let mp3 = temp_path("mp3");
        fs::write(&mp3, b"not really mp3")?;
        let cache = temp_path("cache");
        fs::create_dir_all(&cache)?;

        let mut project = Project::default();
        let compliant = project.add_asset(&m2v)?;
        let other_video = project.add_asset(Path::new("missing-source.mp4"))?;
        let wav = project.add_asset(Path::new("narration.wav"))?;
        let music = project.add_asset(&mp3)?;
        let still = project.add_asset(Path::new("cover.png"))?;

        let status = transcode_status(&project, None);
        assert_eq!(status.get(&compliant), Some(&TranscodeStatus::Unneeded));
        assert_eq!(
            status.get(&other_video),
            Some(&TranscodeStatus::Untranscoded)
        );
        assert_eq!(status.get(&wav), Some(&TranscodeStatus::Unneeded));
        assert_eq!(status.get(&music), Some(&TranscodeStatus::Untranscoded));
        assert_eq!(status.get(&still), Some(&TranscodeStatus::NotApplicable));

        // M6.315: a DVD quality preset of its own transcodes a video that fits all the same (Encore's preset picked
        // for a DVD-compliant asset); it still fits, so "Don't Transcode" (no setting) puts it back.
        assert!(video_fits_as_is(&project, compliant));
        assert!(!video_fits_as_is(&project, other_video));
        assert!(!video_fits_as_is(&project, still));
        // M6.324: asked for each kind of disc, whatever the project's.
        assert!(super::video_fits_disc(
            &project,
            compliant,
            disccraft_project::DiscKind::Dvd
        ));
        assert!(!super::video_fits_disc(
            &project,
            other_video,
            disccraft_project::DiscKind::BluRay
        ));
        assert!(!super::video_fits_disc(
            &project,
            still,
            disccraft_project::DiscKind::Dvd
        ));
        // M6.325: and for a Blu-ray format being chosen: the SD MPEG-2 fits an SD title, not an HD one.
        assert!(super::video_fits_bluray_as(
            &project,
            compliant,
            super::BdVideo::Sd
        ));
        assert!(!super::video_fits_bluray_as(
            &project,
            compliant,
            super::BdVideo::Hd1080p23
        ));
        assert!(!super::video_fits_bluray_as(
            &project,
            still,
            super::BdVideo::Sd
        ));
        project.set_asset_transcode(compliant, Some(4_000))?;
        let status = transcode_status(&project, None);
        assert_eq!(status.get(&compliant), Some(&TranscodeStatus::Untranscoded));
        assert!(video_fits_as_is(&project, compliant));
        assert!(!passes_through(&project, &m2v));
        // On a Blu-ray the DVD setting does not count.
        project.settings.kind = disccraft_project::DiscKind::BluRay;
        assert!(passes_through(&project, &m2v));
        project.settings.kind = disccraft_project::DiscKind::Dvd;
        project.set_asset_transcode(compliant, None)?;
        assert!(passes_through(&project, &m2v));

        // A finished audio transcode (the file and its marker) in the cache.
        let key = audio_cache_key(&mp3)?;
        fs::write(cache.join(format!("{key}.wav")), b"")?;
        fs::write(cache.join(format!("{key}.ok")), b"")?;
        let status = transcode_status(&project, Some(&cache));
        assert_eq!(status.get(&music), Some(&TranscodeStatus::Transcoded));

        fs::remove_dir_all(&cache).unwrap_or(());
        fs::remove_file(&m2v).unwrap_or(());
        fs::remove_file(&mp3).unwrap_or(());
        Ok(())
    }

    #[test]
    fn budget_clamps_single_long_timeline() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        project.settings.capacity = Capacity::Dvd5;

        let asset = project.add_asset(Path::new("fake.mp4"))?;
        project.add_timeline(asset, None)?;

        let budget = budget_with_probe(&project, &|_path: &Path| Ok::<f64, DvdError>(3600.0))?;

        assert_eq!(budget.video_bitrate, 8_000_000);
        assert_eq!(
            budget.max_bitrate,
            MAX_MUX_VIDEO_BITRATE - AC3_STEREO_BITRATE
        );

        Ok(())
    }

    /// M6.868: a video that plays in place of a chapter is converted too, and gets a rate: beside video that goes on the
    /// disc as it is it got none, and the build stopped; beside others it took from the reserve.
    #[test]
    fn a_chapters_alternative_is_in_the_budget() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("alternative-budget")?;
        let kept = dir.path().join("film.m2v");
        write_sequence_header(&kept)?;
        // Two hours each.
        let probe = |_path: &Path| Ok::<f64, DvdError>(7200.0);
        let mut rates = Vec::new();
        for first in [kept.as_path(), Path::new("film.mp4")] {
            let mut project = Project::default();
            project.settings.capacity = Capacity::Dvd9;
            let film = project.add_asset(first)?;
            let other = project.add_asset(Path::new("other.mp4"))?;
            let timeline = project.add_timeline(film, None)?;
            let before = budget_with_probe(&project, &probe)?;
            let found = project.timeline_mut(timeline).ok_or("timeline")?;
            found
                .parental_chapters
                .push(disccraft_project::ParentalChapter {
                    chapter: 0,
                    level: 5,
                    alternative: other,
                });
            let budget = budget_with_probe(&project, &probe)?;
            rates.push((before.video_bitrate, budget.video_bitrate));
            assert!(budget.max_bitrate < MAX_MUX_VIDEO_BITRATE);
        }
        let [(none, alone), (one, two)] = rates[..] else {
            return Err("rates".into());
        };
        assert_eq!(none, 0);
        assert!((7_000_000..=8_000_000).contains(&alone), "{alone}");
        assert_eq!(one, alone);
        assert!((4_000_000..=4_600_000).contains(&two), "{two}");
        Ok(())
    }

    /// M6.251: a video with a bit rate of its own is transcoded at it, and the others share what it leaves.
    #[test]
    fn an_assets_own_bit_rate_is_taken_off_the_budget() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        project.settings.capacity = Capacity::Dvd5;
        let first = project.add_asset(Path::new("first.mp4"))?;
        let second = project.add_asset(Path::new("second.mp4"))?;
        let one = project.add_timeline(first, None)?;
        let two = project.add_timeline(second, None)?;
        // Two titles of 80 minutes: 3.5 Mbit/s each fits.
        let probe = |_path: &Path| Ok::<f64, DvdError>(4800.0);
        let shared = budget_with_probe(&project, &probe)?.video_bitrate;
        assert!((3_400_000..3_700_000).contains(&shared), "{shared}");
        let even = estimate_with_probe(&project, &probe)?;

        // The first at 2 Mbit/s: the second gets what that leaves.
        project.set_asset_transcode(first, Some(2_000))?;
        assert_eq!(super::fixed_video_bitrate(&project, first), Some(2_000_000));
        assert_eq!(super::fixed_video_bitrate(&project, second), None);
        let budget = budget_with_probe(&project, &probe)?;
        assert!(
            (4_900_000..5_300_000).contains(&budget.video_bitrate),
            "{budget:?}"
        );
        let estimate = estimate_with_probe(&project, &probe)?;
        let bytes = |estimate: &super::Estimate, id| {
            estimate
                .timelines
                .iter()
                .find(|(timeline, _)| *timeline == id)
                .map_or(0, |(_, bytes)| *bytes)
        };
        // 80 minutes at 2 Mbit/s and 192 kbit/s of sound, multiplexed (M6.498).
        let expected = 4800 * (2_000_000 + u64::from(AC3_STEREO_BITRATE)) / 8;
        let expected = expected + super::mux_bytes(expected, 4800.0);
        assert!(bytes(&estimate, one).abs_diff(expected) < 1_000);
        assert!(bytes(&estimate, one) < bytes(&even, one));
        assert!(bytes(&estimate, two) > bytes(&even, two));
        assert!(estimate.estimated_bytes.abs_diff(even.estimated_bytes) < 10_000_000);

        // Both with a rate of their own: nothing is left to share out, and the disc may overflow.
        project.set_asset_transcode(second, Some(8_000))?;
        let budget = budget_with_probe(&project, &probe)?;
        assert_eq!(budget.video_bitrate, 0);
        let estimate = estimate_with_probe(&project, &probe)?;
        assert!(estimate.estimated_bytes > Capacity::Dvd5.bytes());
        // A rate outside what a disc carries is refused.
        assert!(project.set_asset_transcode(first, Some(500)).is_err());
        assert!(project.set_asset_transcode(first, Some(50_000)).is_err());
        project.set_asset_transcode(first, None)?;
        assert_eq!(super::fixed_video_bitrate(&project, first), None);
        Ok(())
    }

    /// M6.496: the clips of a timeline of several clips are counted at their own rates (or the first clip's, as the
    /// join gives it), and the timeline's transcoded sound for the whole timeline, not its first clip.
    #[test]
    fn a_joined_timelines_own_rates_and_sound_are_counted() -> Result<(), Box<dyn Error>> {
        use disccraft_project::{AudioClip, AudioTrack};
        let mut project = Project::default();
        let first = project.add_asset(Path::new("first.mp4"))?;
        let second = project.add_asset(Path::new("second.mp4"))?;
        let timeline = project.add_timeline(first, None)?;
        let found = project.timelines.get_mut(&timeline).ok_or("no timeline")?;
        found.more_video = vec![second];
        found.audio.push(AudioTrack {
            more: vec![AudioClip {
                asset: second,
                start: 143_856,
                trim_start: 0,
                trim_end: None,
            }],
            ..AudioTrack::of(first)
        });
        // Two clips of 80 minutes: the first at 2 Mbit/s, the second at 3 Mbit/s.
        let probe = |_path: &Path| Ok::<f64, DvdError>(4800.0);
        project.set_asset_transcode(first, Some(2_000))?;
        project.set_asset_transcode(second, Some(3_000))?;
        let estimate = estimate_with_probe(&project, &probe)?;
        let expected = (4800 * (2_000_000 + 3_000_000) + 9600 * u64::from(AC3_STEREO_BITRATE)) / 8;
        let expected = expected + super::mux_bytes(expected, 9600.0);
        let bytes = estimate.timelines.first().map_or(0, |(_, bytes)| *bytes);
        assert!(
            bytes.abs_diff(expected) < expected / 50,
            "{bytes} against {expected}"
        );
        let budget = budget_with_probe(&project, &probe)?;
        assert_eq!(budget.video_bitrate, 0);
        // M6.502: the clips' encoder leaves the timeline's sound its room in the mux (it was 9.8 Mbit/s).
        assert_eq!(
            budget.max_bitrate,
            MAX_MUX_VIDEO_BITRATE - AC3_STEREO_BITRATE
        );
        // The second without one: at the first clip's, as the join makes it.
        project.set_asset_transcode(second, None)?;
        let estimate = estimate_with_probe(&project, &probe)?;
        let expected = (9600 * (2_000_000 + u64::from(AC3_STEREO_BITRATE))) / 8;
        let expected = expected + super::mux_bytes(expected, 9600.0);
        let bytes = estimate.timelines.first().map_or(0, |(_, bytes)| *bytes);
        assert!(
            bytes.abs_diff(expected) < expected / 50,
            "{bytes} against {expected}"
        );
        Ok(())
    }

    /// M6.498: a DVD9 with a manual layer break is estimated on each layer: its timeline up to the break (each clip
    /// at its rate, the sound evenly) on layer 0, the rest on layer 1; without a manual break, or on a single
    /// layer, there is no split.
    #[test]
    fn a_manual_layer_break_splits_the_estimate() -> Result<(), Box<dyn Error>> {
        use disccraft_project::{AudioTrack, LayerBreakPoint};
        let mut project = Project::default();
        project.settings.capacity = Capacity::Dvd9;
        let first = project.add_asset(Path::new("first.mp4"))?;
        let second = project.add_asset(Path::new("second.mp4"))?;
        let timeline = project.add_timeline(first, None)?;
        let found = project.timelines.get_mut(&timeline).ok_or("no timeline")?;
        found.more_video = vec![second];
        found.audio.push(AudioTrack::of(first));
        project.set_asset_transcode(first, Some(2_000))?;
        project.set_asset_transcode(second, Some(4_000))?;
        let probe = |_path: &Path| Ok::<f64, DvdError>(4800.0);
        assert_eq!(estimate_with_probe(&project, &probe)?.layers, None);
        // 20 minutes into the second clip.
        project.settings.layer_break = Some(LayerBreakPoint {
            timeline,
            time: Tick(6000 * TICKS_PER_SECOND),
        });
        let estimate = estimate_with_probe(&project, &probe)?;
        let layers = estimate.layers.ok_or("no layers")?;
        let whole = estimate.timelines.first().map_or(0, |(_, bytes)| *bytes);
        // Up to the break: 80 min at 2 Mbit/s and 20 at 4, and 100 min of sound, of the whole.
        let share = (2e6 * 4800.0 + 4e6 * 1200.0 + 192e3 * 6000.0)
            / (2e6 * 4800.0 + 4e6 * 4800.0 + 192e3 * 9600.0);
        let expected = (whole as f64 * share) as u64;
        assert!(layers.layer0_bytes.abs_diff(expected) < 1_000, "{layers:?}");
        assert_eq!(
            layers.layer0_bytes + layers.layer1_bytes,
            estimate.estimated_bytes
        );
        assert_eq!(layers.layer0_max, 2_086_912 * 2048);
        project.settings.capacity = Capacity::Dvd5;
        assert_eq!(estimate_with_probe(&project, &probe)?.layers, None);
        Ok(())
    }

    /// M6.350: an MPEG-1 sequence header (no sequence extension after it) fits a DVD at 352x240 / 352x288, the
    /// standard's rate and up to 1.856 Mbit/s; MPEG-2's is checked as before.
    #[test]
    fn mpeg1_video_fits_a_dvd_at_its_own_size() {
        // 352x240, pixel aspect 12, 29.97, 1150 kbit/s (2875 x 400), then a GOP header.
        let header = |width: u16, height: u16, rate: u8, bits_400: u32, next: u8| -> Vec<u8> {
            let mut data = vec![0, 0, 1, 0xB3];
            data.push((width >> 4) as u8);
            data.push((((width & 0x0F) << 4) as u8) | ((height >> 8) as u8));
            data.push((height & 0xFF) as u8);
            data.push(0xC0 | rate);
            data.push((bits_400 >> 10) as u8);
            data.push((bits_400 >> 2) as u8);
            data.push((((bits_400 & 0x03) << 6) as u8) | 0x20);
            data.extend_from_slice(&[0x10, 0x00]);
            data.extend_from_slice(&[0, 0, 1, next, 0, 0, 0, 0]);
            data
        };
        let ntsc = VideoStandard::Ntsc;
        let vcd = header(352, 240, 4, 2875, 0xB8);
        assert!(super::is_mpeg1_at(&vcd, 0));
        assert_eq!(
            super::first_sequence_header_size(&vcd, ntsc),
            Some((352, 240))
        );
        // On a PAL disc it is 352x288 at 25.
        assert_eq!(
            super::first_sequence_header_size(&vcd, VideoStandard::Pal),
            None
        );
        let pal = header(352, 288, 3, 2875, 0x00);
        assert_eq!(
            super::first_sequence_header_size(&pal, VideoStandard::Pal),
            Some((352, 288))
        );
        // Too fast (2 Mbit/s), marked variable (0x3FFFF), or full size: not as it is.
        assert_eq!(
            super::first_sequence_header_size(&header(352, 240, 4, 5000, 0xB8), ntsc),
            None
        );
        assert_eq!(
            super::first_sequence_header_size(&header(352, 240, 4, 0x3FFFF, 0xB8), ntsc),
            None
        );
        assert_eq!(
            super::first_sequence_header_size(&header(720, 480, 4, 2875, 0xB8), ntsc),
            None
        );
        // With its sequence extension it is MPEG-2 (whose 352x240 needs a 4:3 aspect code, which 12 is not).
        let mpeg2 = header(352, 240, 4, 2875, 0xB5);
        assert!(!super::is_mpeg1_at(&mpeg2, 0));
        assert_eq!(super::first_sequence_header_size(&mpeg2, ntsc), None);
        // M6.362: marked variable, its size is known from the head and its rate is measured.
        assert_eq!(
            super::variable_mpeg1_size(&header(352, 240, 4, 0x3FFFF, 0xB8), ntsc),
            Some((352, 240))
        );
        assert_eq!(super::variable_mpeg1_size(&vcd, ntsc), None);
        assert_eq!(
            super::variable_mpeg1_size(&header(352, 240, 4, 0x3FFFF, 0xB5), ntsc),
            None
        );
    }

    /// M6.362: the pictures of a stream are counted from one picture start code to the next, written in any
    /// pieces; the peak is the most of a second's run of them.
    #[test]
    fn a_streams_pictures_are_measured() -> Result<(), Box<dyn std::error::Error>> {
        use std::io::Write;
        let mut stream = vec![0, 0, 1, 0xB3, 9, 9, 9, 9];
        let mut sizes = Vec::new();
        for picture in 0..40u32 {
            // Pictures of 1000 bytes, and 4000 for ten of them.
            let size = if (10..20).contains(&picture) {
                4000
            } else {
                1000
            };
            stream.extend_from_slice(&[0, 0, 1, 0]);
            stream.resize(stream.len() + size - 4, 0x55);
            sizes.push(size as u64);
        }
        let mut meter = super::PictureMeter::new();
        for piece in stream.chunks(7) {
            meter.write_all(piece)?;
        }
        let measured = meter.sizes();
        // The header's bytes go with no picture; the first picture starts at its start code.
        assert_eq!(measured, sizes);
        // 30 pictures: 20 of 1000 and 10 of 4000 bytes at 29.97 a second.
        let peak = crate::source::peak_bit_rate(measured.iter().copied(), VideoStandard::Ntsc);
        assert_eq!(peak, 60_000 * 8 * 1000 / 1001);
        assert_eq!(
            crate::source::peak_bit_rate([1000; 25], VideoStandard::Pal),
            200_000
        );
        assert_eq!(crate::source::peak_bit_rate([], VideoStandard::Pal), 0);
        Ok(())
    }

    /// A WAV is taken as LPCM only as 16-bit 48 kHz integer PCM; the header is read, also an extensible one.
    #[test]
    fn a_wav_header_tells_whether_it_is_disc_lpcm() {
        fn wav(tag: u16, channels: u16, rate: u32, bits: u16, extensible: bool) -> Vec<u8> {
            let mut fmt = Vec::new();
            fmt.extend_from_slice(&(if extensible { 0xFFFE } else { tag }).to_le_bytes());
            fmt.extend_from_slice(&channels.to_le_bytes());
            fmt.extend_from_slice(&rate.to_le_bytes());
            fmt.extend_from_slice(&[0; 6]);
            fmt.extend_from_slice(&bits.to_le_bytes());
            if extensible {
                // 5.1 with side surrounds.
                fmt.extend_from_slice(&[22, 0, 0, 0, 0x0F, 0x06, 0, 0]);
                fmt.extend_from_slice(&tag.to_le_bytes());
                fmt.extend_from_slice(&[0; 14]);
            }
            let mut out = b"RIFF\0\0\0\0WAVE".to_vec();
            // An odd-sized chunk in front of the format, to check the padding.
            out.extend_from_slice(b"LIST\x03\0\0\0abc\0");
            out.extend_from_slice(b"fmt ");
            out.extend_from_slice(&u32::try_from(fmt.len()).unwrap_or(0).to_le_bytes());
            out.extend_from_slice(&fmt);
            out
        }
        assert_eq!(
            super::wav_format(&wav(1, 2, 48_000, 16, false)),
            Some((1, 2, 48_000, 16, 0))
        );
        assert_eq!(
            super::wav_format(&wav(1, 6, 48_000, 24, true)),
            Some((1, 6, 48_000, 24, 0x60F))
        );
        assert_eq!(
            super::wav_format(&wav(3, 2, 44_100, 32, false)),
            Some((3, 2, 44_100, 32, 0))
        );
        assert_eq!(super::wav_format(b"RIFF....AVI "), None);
        assert_eq!(super::wav_format(&[]), None);
    }

    #[test]
    fn prepared_audio_kind_by_extension() -> Result<(), Box<dyn Error>> {
        assert!(matches!(
            audio_kind(Path::new("track.ac3"), DiscKind::Dvd),
            AudioKind::Ac3
        ));
        // M6.565: Dolby Digital Plus is converted, also when it is named .ac3.
        assert!(matches!(
            audio_kind(Path::new("track.eac3"), DiscKind::Dvd),
            AudioKind::Transcode
        ));
        let plus = temp_path("ac3");
        fs::write(&plus, [0x0B, 0x77, 0x00, 0x5F, 0x3F, 0x80, 0x00, 0x00])?;
        assert!(matches!(
            audio_kind(&plus, DiscKind::Dvd),
            AudioKind::Transcode
        ));
        fs::write(&plus, [0x0B, 0x77, 0x00, 0x00, 0x14, 0x40, 0x00, 0x00])?;
        assert!(matches!(audio_kind(&plus, DiscKind::Dvd), AudioKind::Ac3));
        // M6.867: and Dolby Digital at 44.1 or 32 kHz (it stopped the build).
        for rate in [0x54, 0x94] {
            fs::write(&plus, [0x0B, 0x77, 0x00, 0x00, rate, 0x40, 0x00, 0x00])?;
            assert!(matches!(
                audio_kind(&plus, DiscKind::Dvd),
                AudioKind::Transcode
            ));
        }
        // M6.947: a DVD's Dolby Digital has 448 kbit/s at the most (it went there as it is), a Blu-ray's 640.
        for (rate, dvd) in [(0x1E, true), (0x1F, true), (0x20, false), (0x25, false)] {
            fs::write(&plus, [0x0B, 0x77, 0x00, 0x00, rate, 0x40, 0x00, 0x00])?;
            let as_it_is = |kind| matches!(audio_kind(&plus, kind), AudioKind::Ac3);
            assert_eq!(as_it_is(DiscKind::Dvd), dvd, "{rate:#x}");
            assert!(as_it_is(DiscKind::BluRay), "{rate:#x}");
        }
        fs::remove_file(&plus)?;
        assert!(matches!(
            audio_kind(Path::new("track.WAV"), DiscKind::Dvd),
            AudioKind::Wav
        ));
        assert!(matches!(
            audio_kind(Path::new("track.mp3"), DiscKind::Dvd),
            AudioKind::Transcode
        ));
        Ok(())
    }

    #[test]
    fn max_bitrate_two_lpcm_tracks() -> Result<(), Box<dyn Error>> {
        let audio_bitrate = 2 * LPCM_STEREO_BITRATE;
        assert_eq!(
            max_bitrate_for_audio_bitrate(audio_bitrate, DiscKind::Dvd)?,
            6_728_000
        );
        Ok(())
    }

    #[test]
    fn max_bitrate_five_lpcm_tracks_errors() {
        let audio_bitrate = 5 * LPCM_STEREO_BITRATE;
        assert!(max_bitrate_for_audio_bitrate(audio_bitrate, DiscKind::Dvd).is_err());
    }

    /// M6.347: a Blu-ray keeps as LPCM a WAV of 192 kHz, of 20 bits (as 24) and of more than two channels on the
    /// speakers of a channel assignment, up to 27.648 Mbit/s as stored; a DVD none of these past its 6.144.
    #[test]
    fn a_blu_ray_keeps_more_wavs_as_lpcm() -> Result<(), Box<dyn Error>> {
        let wav =
            |channels: u16, rate: u32, bits: u16, mask: Option<u32>| -> Result<_, Box<dyn Error>> {
                let mut fmt = Vec::new();
                fmt.extend_from_slice(&(if mask.is_some() { 0xFFFE_u16 } else { 1 }).to_le_bytes());
                fmt.extend_from_slice(&channels.to_le_bytes());
                fmt.extend_from_slice(&rate.to_le_bytes());
                fmt.extend_from_slice(&[0; 6]);
                fmt.extend_from_slice(&bits.to_le_bytes());
                if let Some(mask) = mask {
                    fmt.extend_from_slice(&22_u16.to_le_bytes());
                    fmt.extend_from_slice(&bits.to_le_bytes());
                    fmt.extend_from_slice(&mask.to_le_bytes());
                    fmt.extend_from_slice(&1_u16.to_le_bytes());
                    fmt.extend_from_slice(&[0; 14]);
                }
                let mut out = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
                out.extend_from_slice(&u32::try_from(fmt.len())?.to_le_bytes());
                out.extend_from_slice(&fmt);
                let path = temp_path("wav");
                fs::write(&path, out)?;
                Ok(path)
            };
        let bd = |path: &Path| super::wav_is_fine_lpcm(path, DiscKind::BluRay);
        let dvd = |path: &Path| super::wav_is_fine_lpcm(path, DiscKind::Dvd);
        // 5.1 at 192 kHz, 24 bits: the Blu-ray's most.
        let most = wav(6, 192_000, 24, Some(0x60F))?;
        assert_eq!(bd(&most), Some(27_648_000));
        assert_eq!(dvd(&most), None);
        // Five channels are stored as six; seven of 24 bits at 192 kHz as eight, too many.
        let five = wav(5, 96_000, 24, None)?;
        assert_eq!(bd(&five), Some(13_824_000));
        let seven = wav(7, 192_000, 24, Some(0x637))?;
        assert_eq!(bd(&seven), None);
        // 20 bits count as 24.
        let twenty = wav(2, 48_000, 20, None)?;
        assert_eq!(bd(&twenty), Some(2_304_000));
        assert_eq!(dvd(&twenty), Some(2_304_000));
        // M6.544: 2.1 goes on 3/2 with LFE (six channels stored); seven channels that name no speakers are 6.1, on
        // 3/4 with LFE (eight).
        let two_one = wav(3, 96_000, 24, Some(0b1011))?;
        assert_eq!(bd(&two_one), Some(13_824_000));
        let unnamed = wav(7, 96_000, 16, None)?;
        assert_eq!(bd(&unnamed), Some(12_288_000));
        // The 16-bit 48 kHz ones are the disc's plain LPCM (not "fine"): 5.1 and 2.1 stay LPCM on a Blu-ray.
        let plain = wav(6, 48_000, 16, None)?;
        assert_eq!(bd(&plain), None);
        assert!(super::bd_layout(6, 0));
        assert!(super::bd_layout(3, 0b1011));
        // Speakers no assignment takes even so: converted.
        assert!(!super::bd_layout(3, 0b1_0000_1100));
        for path in [most, five, seven, twenty, two_one, unnamed, plain] {
            fs::remove_file(&path).unwrap_or(());
        }
        Ok(())
    }

    /// M6.347: a Blu-ray's stream leaves the SD video its 9.8 Mbit/s beside much more sound (six channels of 24-bit
    /// 192 kHz LPCM), and refuses only sound that leaves it too little.
    #[test]
    fn a_blu_ray_leaves_the_video_its_rate_beside_more_sound() -> Result<(), Box<dyn Error>> {
        let audio_bitrate = 27_648_000;
        assert!(max_bitrate_for_audio_bitrate(audio_bitrate, DiscKind::Dvd).is_err());
        assert_eq!(
            max_bitrate_for_audio_bitrate(audio_bitrate, DiscKind::BluRay)?,
            MAX_MUX_VIDEO_BITRATE
        );
        assert_eq!(
            max_bitrate_for_audio_bitrate(40_000_000, DiscKind::BluRay)?,
            6_000_000
        );
        assert!(max_bitrate_for_audio_bitrate(45_000_000, DiscKind::BluRay).is_err());
        Ok(())
    }

    #[test]
    fn slideshow_cache_key_changes_with_slide_duration() -> Result<(), Box<dyn Error>> {
        let path = temp_path("png");
        fs::write(&path, b"")?;

        let mut project = Project::default();
        let asset = project.add_asset(&path)?;
        let id = project.add_slideshow(None)?;
        project.add_slide(id, asset, Tick(2 * TICKS_PER_SECOND))?;

        let budget = Budget {
            video_bitrate: 6_000_000,
            max_bitrate: 9_800_000,
            max_average: 9_800_000,
            wide: false,
            audio_bitrate: LPCM_STEREO_BITRATE,
            mended: false,
        };

        let key1 = {
            let slideshow = project.slideshow(id).ok_or("missing slideshow")?;
            slideshow_cache_key(&project, slideshow, &budget)?
        };

        {
            let slideshow = project.slideshow_mut(id).ok_or("missing slideshow")?;
            let slide = slideshow.slides.first_mut().ok_or("missing slide")?;
            slide.duration = Tick(3 * TICKS_PER_SECOND);
        }

        let key2 = {
            let slideshow = project.slideshow(id).ok_or("missing slideshow")?;
            slideshow_cache_key(&project, slideshow, &budget)?
        };

        assert_ne!(key1, key2);
        fs::remove_file(&path).unwrap_or(());

        Ok(())
    }

    /// M6.300: a video transcoded in two passes or at a constant rate is another stream: its cache key changes, and
    /// one-pass VBR keeps the key it had.
    #[test]
    fn the_cache_key_follows_the_encoding() -> Result<(), Box<dyn Error>> {
        use disccraft_project::TranscodeMode;
        let path = temp_path("mpg");
        fs::write(&path, b"video")?;
        let mut project = Project::default();
        let asset = project.add_asset(&path)?;
        let budget = Budget {
            video_bitrate: 6_000_000,
            max_bitrate: 9_800_000,
            max_average: 9_800_000,
            wide: false,
            audio_bitrate: LPCM_STEREO_BITRATE,
            mended: false,
        };
        let key = |project: &Project| super::cache_key(project, &path, &budget, (false, &[]));
        let vbr = key(&project)?;
        let mut keys = vec![vbr.clone()];
        for mode in [TranscodeMode::Vbr2Pass, TranscodeMode::Cbr] {
            if let Some(found) = project.assets.get_mut(&asset) {
                found.transcode_mode = mode;
            }
            assert_eq!(
                super::rate_mode(&project, &path),
                match mode {
                    TranscodeMode::Vbr2Pass => disccraft_transcode::RateMode::Vbr2Pass,
                    _ => disccraft_transcode::RateMode::Cbr,
                }
            );
            keys.push(key(&project)?);
        }
        if let Some(found) = project.assets.get_mut(&asset) {
            found.transcode_mode = TranscodeMode::Vbr;
        }
        assert_eq!(key(&project)?, vbr);
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), 3);
        fs::remove_file(&path).unwrap_or(());
        Ok(())
    }

    /// M6.326: the quality is the DVD preset's (with a rate of its own) on a DVD, the Blu-ray preset's on a Blu-ray,
    /// else the best; a lower one is another stream (another cache key), the best keeps the key it had.
    #[test]
    fn the_cache_key_follows_the_quality() -> Result<(), Box<dyn Error>> {
        use disccraft_project::BEST_QUALITY;
        let path = temp_path("mpg");
        fs::write(&path, b"video")?;
        let mut project = Project::default();
        let asset = project.add_asset(&path)?;
        let budget = Budget {
            video_bitrate: 6_000_000,
            max_bitrate: 9_800_000,
            max_average: 9_800_000,
            wide: false,
            audio_bitrate: LPCM_STEREO_BITRATE,
            mended: false,
        };
        let key = |project: &Project| super::cache_key(project, &path, &budget, (false, &[]));
        let best = key(&project)?;
        let set = |project: &mut Project, kbps: Option<u32>, quality: u8| {
            if let Some(found) = project.assets.get_mut(&asset) {
                found.transcode_kbps = kbps;
                found.transcode_quality = quality;
            }
        };
        // Automatic has no quality of its own.
        set(&mut project, None, 2);
        assert_eq!(super::quality_of(&project, &path), BEST_QUALITY);
        set(&mut project, Some(4_000), 2);
        assert_eq!(super::quality_of(&project, &path), 2);
        let low = key(&project)?;
        set(&mut project, Some(4_000), BEST_QUALITY);
        let own = key(&project)?;
        assert_ne!(low, own);
        set(&mut project, None, BEST_QUALITY);
        assert_eq!(key(&project)?, best);
        // On a Blu-ray, the Blu-ray preset's (an SD Blu-ray's MPEG-2).
        project.settings.kind = disccraft_project::DiscKind::BluRay;
        if let Some(found) = project.assets.get_mut(&asset) {
            found.transcode_kbps = Some(4_000);
            found.transcode_quality = 2;
            found.bluray_transcode = Some(disccraft_project::BlurayTranscode {
                kbps: 9_000,
                max_kbps: 11_000,
                preset: String::new(),
                quality: 3,
                mode: disccraft_project::TranscodeMode::Vbr,
            });
        }
        assert_eq!(super::quality_of(&project, &path), 3);
        fs::remove_file(&path).unwrap_or(());
        Ok(())
    }

    /// M6.328: on a Blu-ray the rate is kept as its Blu-ray setting says (one-pass VBR without one), not as the
    /// DVD setting does; another way is another cache key.
    #[test]
    fn a_blu_ray_keeps_its_rate_as_its_setting_says() -> Result<(), Box<dyn Error>> {
        use disccraft_project::TranscodeMode;
        use disccraft_transcode::RateMode;
        let path = temp_path("mpg");
        fs::write(&path, b"video")?;
        let mut project = Project::default();
        project.settings.kind = disccraft_project::DiscKind::BluRay;
        let asset = project.add_asset(&path)?;
        let budget = Budget {
            video_bitrate: 6_000_000,
            max_bitrate: 9_800_000,
            max_average: 9_800_000,
            wide: false,
            audio_bitrate: LPCM_STEREO_BITRATE,
            mended: false,
        };
        if let Some(found) = project.assets.get_mut(&asset) {
            found.transcode_mode = TranscodeMode::Cbr;
        }
        assert_eq!(super::rate_mode(&project, &path), RateMode::Vbr);
        let one = super::cache_key(&project, &path, &budget, (false, &[]))?;
        if let Some(found) = project.assets.get_mut(&asset) {
            found.bluray_transcode = Some(disccraft_project::BlurayTranscode {
                kbps: 6_000,
                max_kbps: 9_000,
                preset: String::new(),
                quality: disccraft_project::BEST_QUALITY,
                mode: TranscodeMode::Vbr2Pass,
            });
        }
        assert_eq!(super::rate_mode(&project, &path), RateMode::Vbr2Pass);
        assert_ne!(
            super::cache_key(&project, &path, &budget, (false, &[]))?,
            one
        );
        fs::remove_file(&path).unwrap_or(());
        Ok(())
    }

    /// M6.327: Encore's rendering checkboxes make another stream each (another cache key); both off keeps the key
    /// it had.
    #[test]
    fn the_cache_key_follows_the_rendering() -> Result<(), Box<dyn Error>> {
        let path = temp_path("mpg");
        fs::write(&path, b"video")?;
        let mut project = Project::default();
        let asset = project.add_asset(&path)?;
        let budget = Budget {
            video_bitrate: 6_000_000,
            max_bitrate: 9_800_000,
            max_average: 9_800_000,
            wide: false,
            audio_bitrate: LPCM_STEREO_BITRATE,
            mended: false,
        };
        let mut keys = Vec::new();
        for flags in [(false, false), (true, false), (false, true), (true, true)] {
            if let Some(found) = project.assets.get_mut(&asset) {
                (found.max_render_quality, found.frame_blend) = flags;
            }
            let rendering = super::rendering_of(&project, &path);
            assert_eq!((rendering.max_quality, rendering.frame_blend), flags);
            keys.push(super::cache_key(&project, &path, &budget, (false, &[]))?);
        }
        let plain = keys.first().cloned();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), 4);
        if let Some(found) = project.assets.get_mut(&asset) {
            (found.max_render_quality, found.frame_blend) = (false, false);
        }
        assert_eq!(
            Some(super::cache_key(&project, &path, &budget, (false, &[]))?),
            plain
        );
        fs::remove_file(&path).unwrap_or(());
        Ok(())
    }

    /// M6.306: a DVD title whose video asks for PCM keeps its converted sound as LPCM (counted at 1.536 Mbit/s),
    /// Dolby Digital otherwise; a Blu-ray's stays Dolby Digital.
    #[test]
    fn a_pcm_soundtrack_is_counted_as_lpcm() -> Result<(), Box<dyn Error>> {
        use disccraft_project::TranscodeAudio;
        let path = temp_path("mp4");
        fs::write(&path, b"video")?;
        let mut project = Project::default();
        let video = project.add_asset(&path)?;
        let timeline_id = project.add_timeline(video, None)?;
        let rate = |project: &Project| -> Result<u32, crate::DvdError> {
            let timeline = project
                .timeline(timeline_id)
                .ok_or_else(|| crate::DvdError::Invalid("no timeline".to_string()))?;
            Ok(super::title_sound(project, timeline, 60.0)?.playing)
        };
        assert_eq!(rate(&project)?, AC3_STEREO_BITRATE);
        if let Some(asset) = project.assets.get_mut(&video) {
            asset.transcode_audio = TranscodeAudio::Pcm;
        }
        assert_eq!(rate(&project)?, LPCM_STEREO_BITRATE);
        assert!(super::wants_pcm(&project, video));
        project.settings.kind = disccraft_project::DiscKind::BluRay;
        assert!(!super::wants_pcm(&project, video));
        fs::remove_file(&path).unwrap_or(());
        Ok(())
    }

    /// M6.346: a track of WAV clips stays LPCM and counts so; one that mixes a WAV with a Dolby Digital clip is
    /// joined as Dolby Digital and counts as that.
    #[test]
    fn a_track_mixing_wav_and_dolby_digital_counts_as_dolby_digital() -> Result<(), Box<dyn Error>>
    {
        use disccraft_project::AudioClip;
        let video_path = temp_path("mp4");
        fs::write(&video_path, b"video")?;
        let wav_path = temp_path("wav");
        // A second of 48 kHz 16-bit stereo silence: a WAV that goes on the disc as LPCM.
        let samples = 48_000u32;
        let mut wav_bytes = Vec::new();
        wav_bytes.extend_from_slice(b"RIFF");
        wav_bytes.extend_from_slice(&(36 + samples * 4).to_le_bytes());
        wav_bytes.extend_from_slice(b"WAVEfmt ");
        wav_bytes.extend_from_slice(&16u32.to_le_bytes());
        wav_bytes.extend_from_slice(&1u16.to_le_bytes());
        wav_bytes.extend_from_slice(&2u16.to_le_bytes());
        wav_bytes.extend_from_slice(&48_000u32.to_le_bytes());
        wav_bytes.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
        wav_bytes.extend_from_slice(&4u16.to_le_bytes());
        wav_bytes.extend_from_slice(&16u16.to_le_bytes());
        wav_bytes.extend_from_slice(b"data");
        wav_bytes.extend_from_slice(&(samples * 4).to_le_bytes());
        wav_bytes.resize(wav_bytes.len() + (samples * 4) as usize, 0);
        fs::write(&wav_path, &wav_bytes)?;
        let ac3_path = temp_path("ac3");
        fs::write(&ac3_path, b"ac3")?;
        let mut project = Project::default();
        let video = project.add_asset(&video_path)?;
        let wav = project.add_asset(&wav_path)?;
        let ac3 = project.add_asset(&ac3_path)?;
        let timeline_id = project.add_timeline(video, None)?;
        let rate = |project: &Project| -> Result<u32, crate::DvdError> {
            let timeline = project
                .timeline(timeline_id)
                .ok_or_else(|| crate::DvdError::Invalid("no timeline".to_string()))?;
            Ok(super::title_sound(project, timeline, 60.0)?.playing)
        };
        let set_track = |project: &mut Project, more: Vec<AudioClip>| {
            if let Some(timeline) = project.timeline_mut(timeline_id) {
                let mut track = disccraft_project::AudioTrack::of(wav);
                track.more = more;
                timeline.audio = vec![track];
            }
        };
        let clip = |asset| AudioClip {
            asset,
            start: 3000,
            trim_start: 0,
            trim_end: None,
        };
        // Two WAV clips: LPCM.
        set_track(&mut project, vec![clip(wav)]);
        assert_eq!(rate(&project)?, LPCM_STEREO_BITRATE);
        // A WAV and a Dolby Digital clip: Dolby Digital.
        set_track(&mut project, vec![clip(ac3)]);
        assert_eq!(rate(&project)?, AC3_STEREO_BITRATE);
        for path in [video_path, wav_path, ac3_path] {
            fs::remove_file(&path).unwrap_or(());
        }
        Ok(())
    }

    /// M6.868: sound that goes on the disc as it is counts at its own rate beside the video, however much of the title it
    /// plays for (its bytes over the title's time were counted: the video made beside a sound that ends early could not
    /// be sent with it), and takes the bits that are on the disc: none past the video's end, which is left off, and all
    /// of a track's clips.
    #[test]
    fn a_sound_counts_at_its_own_rate_for_as_long_as_it_plays() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("sound-rate")?;
        let (video_path, sound_path) = (dir.path().join("a.mp4"), dir.path().join("a.ac3"));
        fs::write(&video_path, b"video")?;
        let mut project = Project::default();
        let video = project.add_asset(&video_path)?;
        // Dolby Digital of 192 kbit/s, `seconds` of it.
        let write = |seconds: usize| {
            let mut frame = vec![0x0B, 0x77, 0x00, 0x00, 0x14, 0x40, 0x00, 0x00];
            frame.resize(768, 0);
            let bytes: Vec<u8> = frame.into_iter().cycle().take(24_000 * seconds).collect();
            fs::write(&sound_path, bytes)
        };
        write(60)?;
        let sound = project.add_asset(&sound_path)?;
        let timeline = project.add_timeline(video, None)?;
        let found = project.timeline_mut(timeline).ok_or("no timeline")?;
        found.audio = vec![disccraft_project::AudioTrack::of(sound)];
        // A minute of video. (At 99 % and more of it the sound counts as it always did.)
        for (seconds, playing, average) in [
            (60, 192_000, 192_000),
            (30, 192_000, 96_000),
            (600, 192_000, 192_000),
        ] {
            write(seconds)?;
            let timeline = project.timeline(timeline).ok_or("no timeline")?;
            let rate = super::title_sound(&project, timeline, 60.0)?;
            assert_eq!((rate.playing, rate.average), (playing, average));
            let budget = budget_with_probe(&project, &|_| Ok(60.0))?;
            assert_eq!(budget.max_bitrate, MAX_MUX_VIDEO_BITRATE - 192_000);
        }

        // Beside video that goes on the disc as it is: the same bits, and those of every clip of a track.
        let m2v = dir.path().join("a.m2v");
        write_sequence_header(&m2v)?;
        let as_is = project.add_asset(&m2v)?;
        let found = project.timeline_mut(timeline).ok_or("no timeline")?;
        found.video = as_is;
        let video_bits = fs::metadata(&m2v)?.len() * 8;
        let passes = |project: &Project| {
            super::scan_project(project, &|_| Ok(60.0)).map(|scan| scan.passthrough_bits)
        };
        for (seconds, clips, sound_seconds) in [(30, 1, 30), (600, 1, 60), (15, 2, 60)] {
            write(seconds)?;
            let found = project.timeline_mut(timeline).ok_or("no timeline")?;
            let mut track = disccraft_project::AudioTrack::of(sound);
            let more = disccraft_project::AudioClip {
                asset: sound,
                start: 1_350,
                trim_start: 0,
                trim_end: None,
            };
            track.more = vec![more; clips - 1];
            found.audio = vec![track];
            assert_eq!(passes(&project)?, video_bits + 192_000 * sound_seconds);
        }
        Ok(())
    }

    /// M6.985: PCM (and any sound that is converted) beside a longer video counts to where it ends, with the silence in
    /// front of it and without what is trimmed off. It counted to the title's end: the video was coded at a lower rate
    /// than the disc has room for, or the build was refused as too long for the disc.
    #[test]
    fn a_sound_that_ends_early_counts_to_its_end() -> Result<(), Box<dyn Error>> {
        use disccraft_project::AudioTrack;
        let dir = disccraft_test_support::TempDir::new("prepare-short-pcm")?;
        let write = |name: &str, seconds: u32| -> Result<PathBuf, Box<dyn Error>> {
            let path = dir.path().join(name);
            let length = seconds * 48_000 * 4;
            let mut bytes = b"RIFF".to_vec();
            bytes.extend_from_slice(&(36 + length).to_le_bytes());
            bytes.extend_from_slice(b"WAVEfmt ");
            bytes.extend_from_slice(&16_u32.to_le_bytes());
            bytes.extend_from_slice(&1_u16.to_le_bytes());
            bytes.extend_from_slice(&2_u16.to_le_bytes());
            bytes.extend_from_slice(&48_000_u32.to_le_bytes());
            bytes.extend_from_slice(&192_000_u32.to_le_bytes());
            bytes.extend_from_slice(&4_u16.to_le_bytes());
            bytes.extend_from_slice(&16_u16.to_le_bytes());
            bytes.extend_from_slice(b"data");
            bytes.extend_from_slice(&length.to_le_bytes());
            bytes.resize(44 + usize::try_from(length)?, 0);
            fs::write(&path, bytes)?;
            Ok(path)
        };
        let m2v = dir.path().join("a.m2v");
        write_sequence_header(&m2v)?;
        let mut project = Project::default();
        let movie = project.add_asset(Path::new("movie.mp4"))?;
        let sound = project.add_asset(&write("a.wav", 6)?)?;
        let passing = project.add_asset(&m2v)?;
        let timeline = project.add_timeline(movie, None)?;
        let whole = AudioTrack::of(sound);
        // 60 seconds of video: the whole file, moved to 900 frames (30.03 s), and its first 60 frames (2.002 s).
        let moved = AudioTrack {
            start: 900,
            ..whole.clone()
        };
        let cut = AudioTrack {
            trim_end: Some(60),
            ..whole.clone()
        };
        for (track, seconds) in [(whole.clone(), 6.0), (moved, 36.03), (cut, 2.002)] {
            let found = project.timeline_mut(timeline).ok_or("no timeline")?;
            found.audio = vec![track];
            found.video = movie;
            let found = project.timeline(timeline).ok_or("no timeline")?;
            let rate = super::title_sound(&project, found, 60.0)?;
            assert_eq!(rate.playing, LPCM_STEREO_BITRATE);
            let bits = f64::from(LPCM_STEREO_BITRATE) * seconds;
            assert!((f64::from(rate.average) * 60.0 - bits).abs() < 100.0);
            // Beside video that goes on the disc as it is.
            let found = project.timeline_mut(timeline).ok_or("no timeline")?;
            found.video = passing;
            let scan = super::scan_project(&project, &|_| Ok(60.0))?;
            let sound_bits = scan.passthrough_bits - fs::metadata(&m2v)?.len() * 8;
            // (A whole file counts with its header.)
            assert!((sound_bits as f64 - bits).abs() < 400.0, "{sound_bits}");
        }
        // As long as the title, the rate is the sound's own.
        let found = project.timeline_mut(timeline).ok_or("no timeline")?;
        found.audio = vec![whole];
        let found = project.timeline(timeline).ok_or("no timeline")?;
        let rate = super::title_sound(&project, found, 6.03)?;
        assert_eq!(rate.average, LPCM_STEREO_BITRATE);
        Ok(())
    }

    /// A program stream of two seconds of video that goes on a DVD as it is, with a second of Dolby Digital of `kbps`; and
    /// the bytes of both without the packs.
    fn video_with_sound(kbps: u32) -> Result<(Vec<u8>, usize), Box<dyn Error>> {
        use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, Format};
        let mut encoder = Encoder::new(EncoderConfig {
            standard: disccraft_mpeg2venc::Standard::Ntsc,
            gop_size: 15,
            bitrate: 2_000_000,
            max_bitrate: 8_000_000,
            wide: false,
            format: Format::Sd,
            pulldown: false,
        })?;
        let picture = disccraft_mpeg2venc::Frame420 {
            width: 720,
            height: 480,
            y: vec![120; 720 * 480],
            cb: vec![128; 360 * 240],
            cr: vec![128; 360 * 240],
        };
        // A program stream: a pack for each of 60 pictures and of 31 frames of Dolby Digital (a second).
        let sound =
            disccraft_ac3enc::silent_frame(2, false, kbps).map_err(|err| err.to_string())?;
        let mut packed = Vec::new();
        let mut pack = |id: u8, pts: u32, payload: &[u8]| -> Result<(), Box<dyn Error>> {
            packed.extend_from_slice(&[0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xC3, 0xF8]);
            packed.extend_from_slice(&[0, 0, 1, id]);
            packed.extend_from_slice(&u16::try_from(8 + payload.len())?.to_be_bytes());
            let time = [
                0x21 | u8::try_from(pts >> 30)? << 1,
                u8::try_from(pts >> 22 & 0xFF)?,
                u8::try_from(pts >> 14 & 0xFE)? | 1,
                u8::try_from(pts >> 7 & 0xFF)?,
                u8::try_from(pts << 1 & 0xFE)? | 1,
            ];
            packed.extend_from_slice(&[0x81, 0x80, 5]);
            packed.extend_from_slice(&time);
            packed.extend_from_slice(payload);
            Ok(())
        };
        let mut video_bytes = 0;
        for index in 0..60_u32 {
            let coded = encoder.encode_frame(&picture)?;
            video_bytes += coded.len();
            pack(0xE0, 90_000 + index * 3003, &coded)?;
            if index < 31 {
                let payload = [&[0x80, 1, 0, 1][..], &sound].concat();
                pack(0xBD, 90_000 + index * 2880, &payload)?;
            }
        }
        let bytes = video_bytes + 31 * sound.len();
        Ok((packed, bytes))
    }

    /// M6.1038: titles converted at the automatic rate fit the disc with what the packs of their PCM leave empty (an hour
    /// and a half with 5.1 was 1.4 % larger than a DVD-5); those that fitted keep their rate.
    #[test]
    fn the_automatic_rate_leaves_room_for_the_empty_part_of_pcms_packs()
    -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("prepare-packs-fit")?;
        for (channels, minutes, fitted) in [
            (2_u16, 100.0, true),
            (2, 170.0, false),
            (6, 55.0, true),
            (6, 90.0, false),
        ] {
            let path = dir.path().join(format!("{channels}.wav"));
            let block = channels * 2;
            let mut bytes = [b"RIFF", &[0xFF; 4][..], b"WAVEfmt ", &[16, 0, 0, 0, 1, 0]].concat();
            bytes.extend(channels.to_le_bytes());
            bytes.extend(48_000_u32.to_le_bytes());
            bytes.extend((48_000 * u32::from(block)).to_le_bytes());
            bytes.extend([block, 16].map(u16::to_le_bytes).as_flattened());
            bytes.extend([b"data", &4800_u32.to_le_bytes()[..], &[0; 4800]].concat());
            fs::write(&path, bytes)?;
            let mut project = Project::default();
            let movie = project.add_asset(Path::new("movie.mp4"))?;
            let sound = project.add_asset(&path)?;
            let timeline = project.add_timeline(movie, None)?;
            let found = project.timeline_mut(timeline).ok_or("no timeline")?;
            // (As long as the title, whatever the file says.)
            let track = disccraft_project::AudioTrack {
                trim_end: Some(u32::MAX),
                ..disccraft_project::AudioTrack::of(sound)
            };
            found.audio = vec![track];
            let probe = |_: &Path| Ok(minutes * 60.0);
            let estimate = super::estimate_with_probe(&project, &probe)?;
            let scan = super::scan_project(&project, &probe)?;
            let max = super::budget_with_probe(&project, &probe)?.max_bitrate;
            let bits = super::capacity_bits(&project, super::Extras::of(&project, &probe))?;
            let before = super::allocate_video_bitrate(bits, &scan, max)?;
            let case = format!("{channels} channels, {minutes} min: {estimate:?}, was {before}");
            assert_eq!(estimate.video_bitrate == before, fitted, "{case}");
            let full = estimate.capacity_bytes;
            assert!(estimate.estimated_bytes <= full, "{case}");
            assert!(
                fitted || estimate.estimated_bytes > full / 100 * 99,
                "{case}"
            );
        }
        Ok(())
    }

    /// M6.985: a title whose video goes on the disc as it is and that has no audio track plays its file's own sound,
    /// which counted as nothing.
    #[test]
    fn a_titles_own_sound_counts_beside_video_used_as_it_is() -> Result<(), Box<dyn Error>> {
        let (packed, bytes) = video_with_sound(384)?;
        let dir = disccraft_test_support::TempDir::new("prepare-own-sound")?;
        let path = dir.path().join("a.mpg");
        fs::write(&path, packed)?;
        let mut project = Project::default();
        let video = project.add_asset(&path)?;
        let timeline = project.add_timeline(video, None)?;
        assert!(passes_through(&project, &path));
        assert_eq!(
            project.timeline(timeline).map(|found| found.audio.len()),
            Some(0)
        );
        let scan = super::scan_project(&project, &|_| Ok(2.002))?;
        assert_eq!(scan.passthrough_bits, u64::try_from(bytes)? * 8);
        Ok(())
    }

    /// M6.1037: the sound a clip brings along that is converted counts in the timeline's rate at what it is converted to,
    /// PCM when its asset asks for that, in its packs. It counted as 192 kbit/s of Dolby Digital: a video without the room
    /// for PCM was refused only at the end of the build.
    #[test]
    fn a_clips_own_sound_counts_at_what_it_is_converted_to() -> Result<(), Box<dyn Error>> {
        use disccraft_project::TranscodeAudio;
        let dir = disccraft_test_support::TempDir::new("prepare-brought-sound")?;
        let mut project = Project::default();
        // 640 kbit/s is more than a DVD has.
        for (kbps, sound, said) in [
            (384, TranscodeAudio::Pcm, (384_000, 384_000)),
            (640, TranscodeAudio::DolbyDigital, (192_000, 192_000)),
            (640, TranscodeAudio::Pcm, (1_536_000, 1_612_800)),
        ] {
            let path = dir.path().join(format!("{kbps}.mpg"));
            fs::write(&path, video_with_sound(kbps)?.0)?;
            project.timelines.clear();
            let video = project.add_asset(&path)?;
            let found = project.assets.get_mut(&video).ok_or("no asset")?;
            found.transcode_audio = sound;
            let timeline = project.add_timeline(video, None)?;
            let found = project.timeline_mut(timeline).ok_or("no timeline")?;
            found.audio.clear();
            let rates = super::timeline_rates(&project);
            let rates: Vec<_> = rates.iter().map(|rate| (rate.audio, rate.packed)).collect();
            assert_eq!(rates, [said], "{kbps} {sound:?}");
        }
        Ok(())
    }

    /// M6.309: Dolby Digital clips of one form on a track are joined by their frames: the first clip's frames as
    /// they are, silent frames of the same form up to where the second starts, then its frames as they are.
    #[test]
    fn dolby_digital_clips_are_joined_without_decoding() -> Result<(), Box<dyn Error>> {
        use disccraft_project::{AudioClip, AudioTrack};
        let dir = temp_path("ac3join");
        fs::create_dir_all(&dir)?;
        // A second of a 440 Hz tone, encoded as AC-3.
        let wav = dir.join("tone.wav");
        let samples = 48_000u32;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + samples * 4).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&48_000u32.to_le_bytes());
        bytes.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
        bytes.extend_from_slice(&4u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&(samples * 4).to_le_bytes());
        for n in 0..samples {
            let value =
                ((f64::from(n) * 440.0 * std::f64::consts::TAU / 48_000.0).sin() * 8_000.0) as i16;
            for _ in 0..2 {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        fs::write(&wav, &bytes)?;
        let ac3 = dir.join("tone.ac3");
        disccraft_ac3enc::encode_wav(&wav, &ac3).map_err(|err| err.to_string())?;
        let source = fs::read(&ac3)?;
        let source_frames = disccraft_psmux::es::parse_ac3(&source, 0)
            .map_err(|err| err.to_string())?
            .frames
            .len();

        let mut project = Project::default();
        let sound = project.add_asset(&ac3)?;
        // The whole file at the start, and again 2 seconds (60 NTSC frames) in.
        let track = AudioTrack {
            more: vec![AudioClip {
                asset: sound,
                start: 60,
                trim_start: 0,
                trim_end: None,
            }],
            ..AudioTrack::of(sound)
        };
        let joined =
            super::ac3_clip_sequence(&project, &track, &dir.join("cache"))?.ok_or("not joined")?;
        let data = fs::read(&joined)?;
        let stream = disccraft_psmux::es::parse_ac3(&data, 0).map_err(|err| err.to_string())?;
        // 2.002 s = 62.56 frames of 1536 samples: 63 frames before the second clip.
        let gap = 63usize.saturating_sub(source_frames);
        assert_eq!(stream.frames.len(), source_frames * 2 + gap);
        // The clips' frames are the file's own bytes.
        assert_eq!(data.get(..source.len()), Some(source.as_slice()));
        assert_eq!(
            data.get(data.len() - source.len()..),
            Some(source.as_slice())
        );
        // A WAV among them: not joined this way.
        let other = project.add_asset(&wav)?;
        let mixed = AudioTrack {
            more: vec![AudioClip {
                asset: other,
                start: 60,
                trim_start: 0,
                trim_end: None,
            }],
            ..AudioTrack::of(sound)
        };
        assert!(super::ac3_clip_sequence(&project, &mixed, &dir.join("cache"))?.is_none());
        fs::remove_dir_all(&dir).unwrap_or(());
        Ok(())
    }

    /// M6.844: clips of Dolby Digital one after another each start within half a frame (16 ms) of their place, however
    /// many there are: 13 disc frames are 13.6 of its frames, and 14 of them sound in each.
    #[test]
    fn dolby_digital_clips_do_not_get_later_and_later() -> Result<(), Box<dyn Error>> {
        use disccraft_project::{AudioClip, AudioTrack};
        const CLIPS: u32 = 40;
        const LENGTH: u32 = 13;
        let dir = temp_path("ac3late");
        fs::create_dir_all(&dir)?;
        // 32 frames, each telling which one it is: a whole second of them.
        let silent =
            disccraft_ac3enc::silent_frame(2, false, 192).map_err(|err| err.to_string())?;
        let frames: Vec<Vec<u8>> = (0..32_u8)
            .map(|number| {
                let mut frame = silent.clone();
                if let Some(last) = frame.iter_mut().rev().nth(20) {
                    *last = number;
                }
                frame
            })
            .collect();
        let ac3 = dir.join("counted.ac3");
        fs::write(&ac3, frames.concat())?;
        let mut project = Project::default();
        let sound = project.add_asset(&ac3)?;
        let clip = |index: u32, trim_start: u32| AudioClip {
            asset: sound,
            start: index * LENGTH,
            trim_start,
            trim_end: Some(trim_start + LENGTH),
        };
        let joined = |first: AudioClip, more: Vec<AudioClip>| -> Result<Vec<u8>, Box<dyn Error>> {
            let track = AudioTrack {
                trim_start: first.trim_start,
                trim_end: first.trim_end,
                more,
                ..AudioTrack::of(sound)
            };
            let joined = super::ac3_clip_sequence(&project, &track, &dir.join("cache"))?
                .ok_or("not joined")?;
            let data = fs::read(joined)?;
            Ok(data
                .chunks(silent.len())
                .map(|frame| frame.iter().rev().nth(20).copied().unwrap_or(255))
                .collect())
        };
        // Every clip the same part of the file, or from 2 frames (just behind the start of one of its own) in.
        for from in [0, 2] {
            let more = (1..CLIPS).map(|index| clip(index, from)).collect();
            let heard = joined(clip(0, from), more)?;
            let first = u8::try_from((from * 1602).div_ceil(1536))?;
            let late = u64::from(first) * 1536 - u64::from(from) * 8008 / 5;
            let starts: Vec<u64> = (0_u64..)
                .zip(&heard)
                .filter(|(_, number)| **number == first)
                .map(|(place, _)| place * 1536)
                .collect();
            assert_eq!(starts.len(), CLIPS as usize, "{heard:?}");
            for (index, start) in (0..CLIPS).zip(starts) {
                let wanted = u64::from(index * LENGTH) * 8008 / 5 + late;
                assert!(
                    start.abs_diff(wanted) <= 769,
                    "{index}: {start}, not {wanted}"
                );
            }
        }
        // A file cut in two and left where it was is the file.
        let heard = joined(clip(0, 0), vec![clip(1, LENGTH)])?;
        assert_eq!(heard, (0..28).collect::<Vec<u8>>());
        fs::remove_dir_all(&dir).unwrap_or(());
        Ok(())
    }

    /// M6.495: the clips of a timeline of several clips are transcoded side by side before the timeline joins them,
    /// each video once, at the rate the join gives it (the first clip's own setting, else the disc's); a timeline of
    /// one whole clip is made as a title, not here; `only` keeps that asset's clips.
    #[test]
    fn the_clips_of_a_joined_timeline_are_listed_once_each() -> Result<(), Box<dyn Error>> {
        let dir = temp_path("clips");
        fs::create_dir_all(&dir)?;
        let (first, second) = (dir.join("first.mp4"), dir.join("second.mp4"));
        fs::write(&first, b"not a stream that goes on the disc as it is")?;
        fs::write(&second, b"nor this")?;
        let mut project = Project::default();
        let one = project.add_asset(&first)?;
        let two = project.add_asset(&second)?;
        let joined = project.add_timeline(one, Some("Joined".to_owned()))?;
        project
            .timelines
            .get_mut(&joined)
            .ok_or("no timeline")?
            .more_video = vec![two, one];
        let _alone = project.add_timeline(two, Some("Alone".to_owned()))?;
        let budget = Budget {
            video_bitrate: 5_000_000,
            max_bitrate: 9_000_000,
            max_average: 9_000_000,
            wide: false,
            audio_bitrate: AC3_STEREO_BITRATE,
            mended: false,
        };
        let listed = |project: &Project, only| -> Vec<(u64, u32)> {
            clips_to_transcode(project, &budget, only)
                .iter()
                .map(|(timeline, budget)| (timeline.video.0, budget.video_bitrate))
                .collect()
        };
        assert_eq!(
            listed(&project, None),
            [(one.0, 5_000_000), (two.0, 5_000_000)]
        );
        assert_eq!(listed(&project, Some(two)), [(two.0, 5_000_000)]);
        // Each listed as the timeline of that one clip.
        let clips = clips_to_transcode(&project, &budget, None);
        assert!(
            clips
                .iter()
                .all(|(timeline, _)| timeline.more_video.is_empty())
        );
        // The first clip's own rate is the joined timeline's, as the join gives it to every clip.
        project
            .assets
            .get_mut(&one)
            .ok_or("no asset")?
            .transcode_kbps = Some(4_000);
        assert_eq!(
            listed(&project, None),
            [(one.0, 4_000_000), (two.0, 4_000_000)]
        );
        fs::remove_dir_all(&dir).unwrap_or(());
        Ok(())
    }

    fn temp_path(ext: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();

        std::env::temp_dir().join(format!(
            "disccraft-prepare-{}-{}.{ext}",
            std::process::id(),
            nanos
        ))
    }

    fn write_sequence_header(path: &Path) -> Result<(), Box<dyn Error>> {
        let mut file = fs::File::create(path)?;
        file.write_all(&sequence_header_bytes())?;
        Ok(())
    }

    fn sequence_header_bytes() -> Vec<u8> {
        let mut bytes = vec![0x00, 0x00, 0x01, 0xB3];
        let width = 720u32;
        let height = 480u32;
        let aspect = 2u32;
        let rate = 4u32;
        let bit_rate = 24_500u32;

        push_u8(&mut bytes, width >> 4);
        push_u8(&mut bytes, ((width & 0x0F) << 4) | ((height >> 8) & 0x0F));
        push_u8(&mut bytes, height & 0xFF);
        push_u8(&mut bytes, (aspect << 4) | rate);
        push_u8(&mut bytes, bit_rate >> 10);
        push_u8(&mut bytes, (bit_rate >> 2) & 0xFF);
        push_u8(&mut bytes, (bit_rate & 0x03) << 6);

        bytes
    }

    fn push_u8(bytes: &mut Vec<u8>, value: u32) {
        bytes.push(u8::try_from(value).unwrap_or(0));
    }
}

/// Size estimate of a DVD build, without transcoding anything.
#[derive(Debug, Clone, PartialEq)]
pub struct Estimate {
    /// Disc capacity in bytes.
    pub capacity_bytes: u64,
    /// Bytes of material that is used as is (passthrough video and explicit audio files).
    pub passthrough_bytes: u64,
    /// Seconds of material that will be transcoded.
    pub transcode_seconds: f64,
    /// Video bitrate the transcoder will use (0 when nothing is transcoded).
    pub video_bitrate: u32,
    /// Estimated bytes of the finished disc: the title VOBs (their streams and what multiplexing adds), the menus, the
    /// subtitles and the ROM content.
    pub estimated_bytes: u64,
    /// M6.930: what the menus take of it (moving ones at their rate, still ones about what a photo takes).
    pub menu_bytes: u64,
    /// M6.930: what the subtitles take of it, about.
    pub subtitle_bytes: u64,
    /// M6.498: what multiplexing adds to the titles' streams, in `estimated_bytes` ([`mux_bytes`]); 0 on an HD Blu-ray,
    /// whose rates are counted with it.
    pub mux_bytes: u64,
    /// Bytes of the ROM content (the files beside the video; 0 without any).
    pub rom_bytes: u64,
    /// Estimated bytes of each timeline (video, audio and multiplexing), in timeline order.
    pub timelines: Vec<(TimelineId, u64)>,
    /// M6.498: on a DVD9 with a manual layer break, how the estimate falls on the two layers.
    pub layers: Option<LayerEstimate>,
}

/// How a DVD9's estimate falls on its layers at a manual layer break (M6.498): the titles before the break's timeline
/// and its timeline up to the break (at each clip's rate, its sound evenly) on layer 0, the rest on layer 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerEstimate {
    /// Bytes on layer 0.
    pub layer0_bytes: u64,
    /// The most layer 0 of a dual-layer disc holds (2,086,912 sectors).
    pub layer0_max: u64,
    /// Bytes on layer 1, which holds no more than layer 0 (DVD+R DL / DVD-R DL, opposite track path).
    pub layer1_bytes: u64,
}

/// Sectors of the largest layer 0 of a DVD+R DL / DVD-R DL.
pub const LAYER0_MAX_SECTORS: u64 = 2_086_912;

/// What a DVD's multiplexing adds to `stream_bytes` of streams playing `seconds` (M6.498): each 2048-byte pack carries
/// about 2016 bytes of a stream after its pack header and PES header, and each VOBU of about half a second begins with
/// a NAV pack. A 3-hour DVD-9 build measured 2.25 % over its streams; this gives 2.27 % for it.
#[must_use]
pub fn mux_bytes(stream_bytes: u64, seconds: f64) -> u64 {
    let packs = stream_bytes.saturating_mul(32) / 2016;
    // `as` saturates; seconds of a disc.
    let navs = (seconds.max(0.0) * 2.0 * 2048.0) as u64;
    packs.saturating_add(navs)
}

/// What a Blu-ray's transport stream adds to `stream_bytes` of SD titles' streams playing `seconds` (M6.930, with a DVD's
/// multiplexing before, which came out 2 to 6 % too small): a 192-byte packet carries 184 bytes of a stream, and the
/// tables, the clock and what the last packet of each picture and sound frame leaves empty take 142 kbit/s (measured
/// at 1.8 to 5 Mbit/s).
#[must_use]
fn bd_mux_bytes(stream_bytes: u64, seconds: f64) -> u64 {
    let packets = stream_bytes.saturating_mul(8) / 184;
    // `as` saturates; seconds of a disc.
    packets.saturating_add((seconds.max(0.0) * BD_SD_TABLES_BITRATE / 8.0) as u64)
}

/// The bits a second of [`bd_mux_bytes`] that do not depend on the streams' size.
const BD_SD_TABLES_BITRATE: f64 = 142_000.0;

/// The bits that SD titles playing `seconds` may take of `capacity_bits` of a Blu-ray before they are multiplexed. The
/// transport stream comes out as large as [`bd_mux_bytes`] says: half of the reserve ([`capacity_bits`]) is enough.
fn bd_stream_bits(capacity_bits: u64, seconds: f64) -> u64 {
    let bits = capacity_bits as f64 * 1.02 - seconds * BD_SD_TABLES_BITRATE;
    // `as` saturates, and takes no negative number.
    (bits * 184.0 / 192.0) as u64
}

/// How long the project's timelines and slideshows play (one whose files cannot be read counts nothing).
fn played_seconds(project: &Project, probe: &dyn Fn(&Path) -> Result<f64, DvdError>) -> f64 {
    let timelines = project
        .timelines
        .values()
        .filter_map(|timeline| timeline_play_seconds(project, timeline, probe));
    let slideshows = project
        .slideshows
        .values()
        .filter_map(|slideshow| slideshow_seconds(project, slideshow).ok());
    timelines.chain(slideshows).sum()
}

/// Estimate the disc usage of `project` (probes media durations; fails like a build would when the content cannot fit).
///
/// # Errors
///
/// Returns the same errors as the bitrate allocation of a build: unreadable or unsupported media, or content too long for the capacity.
pub fn estimate(project: &Project) -> Result<Estimate, DvdError> {
    let _look = OneLook::new();
    let probe = |path: &Path| {
        probe_seconds(path)
            .map_err(|err| DvdError::Unsupported(format!("probe {}: {err}", path.display())))
    };
    // Counted as the build makes it: with the clips' own sound (M6.378). An empty timeline (M6.579: no video yet)
    // puts nothing on the disc; the project check reports it.
    let mut counted = with_clip_sounds(project);
    counted.timelines.retain(|_, timeline| !timeline.is_empty());
    estimate_with_probe(&counted, &probe)
}

/// The project as a build plays it (M6.378): a title of several clips (or with an empty stretch before a clip) and
/// no audio tracks gets an audio track of its clips' own sounds, each where its clip is on the timeline and cut as
/// its clip is, as the preview plays it. Clips without sound leave silence. A title of one clip keeps playing its
/// file's own sound as before (on an HD Blu-ray trimmed with it, M10.21); on a DVD or an SD Blu-ray a trimmed one
/// gets the track (M6.409: its video is cut out as a joined title's, which brings no sound of its own). M6.1040: so does
/// one whose own sound is DTS, which goes on the disc as a track does. Titles whose files cannot be read are left as they
/// are.
#[must_use]
pub fn with_clip_sounds(project: &Project) -> Project {
    let mut out = project.clone();
    let rate = project.settings.frame_rate();
    let sd = crate::BdVideoFormat::of(project).is_none();
    for timeline in out.timelines.values_mut() {
        let trimmed = timeline.video_trim(0) != disccraft_project::ClipTrim::default();
        let is_one_clip = timeline.more_video.is_empty() && !timeline.has_video_gaps();
        if !timeline.audio.is_empty()
            || (is_one_clip && !(sd && trimmed) && !plays_its_dts(project, timeline.video))
        {
            continue;
        }
        let mut frames = 0_i64;
        let mut clips = Vec::new();
        let mut readable = true;
        for (index, video) in timeline.videos().into_iter().enumerate() {
            frames = frames.saturating_add(i64::from(timeline.video_gap(index)));
            let Some(probe) = asset_path(project, video)
                .ok()
                .and_then(|path| disccraft_transcode::probe_video(&path).ok())
            else {
                readable = false;
                break;
            };
            // `as` saturates; a clip's length is far inside the range.
            let length = (probe.seconds * rate.as_f64()).round() as i64;
            let trim = timeline.video_trim(index);
            let end = trim.end.map_or(length, |end| i64::from(end).min(length));
            let kept = end.saturating_sub(i64::from(trim.start)).max(0);
            if probe.has_audio
                && let (Ok(start), Ok(trim_end)) = (u32::try_from(frames), u32::try_from(end))
            {
                clips.push(disccraft_project::AudioClip {
                    asset: video,
                    start,
                    trim_start: trim.start,
                    trim_end: Some(trim_end),
                });
            }
            frames = frames.saturating_add(kept);
        }
        if !readable {
            continue;
        }
        if let Some(first) = clips.first().copied() {
            timeline.audio.push(disccraft_project::AudioTrack {
                more: clips.get(1..).unwrap_or(&[]).to_vec(),
                asset: first.asset,
                stream: 0,
                language: String::new(),
                start: first.start,
                trim_start: first.trim_start,
                trim_end: first.trim_end,
            });
        }
    }
    out
}

/// Whether the own sound of the video `asset` is DTS that goes on the disc as it is. (A program stream's Dolby Digital is
/// taken before it.)
pub(crate) fn plays_its_dts(project: &Project, asset: AssetId) -> bool {
    asset_path(project, asset).is_ok_and(|path| {
        crate::dts_track::disc_dts(&path, 0).is_some() && container_ac3(project, &path).is_none()
    })
}

/// [`estimate`] with the media durations from `probe`.
fn estimate_with_probe(
    project: &Project,
    probe: &dyn Fn(&Path) -> Result<f64, DvdError>,
) -> Result<Estimate, DvdError> {
    let rom_bytes = rom_bytes(project)?;
    // A Blu-ray in HD encodes every title's video at the HD bitrate, whatever the sources are.
    if let Some(hd) = hd_budget::hd_budget_with_probe(project, probe)? {
        return Ok(Estimate {
            capacity_bytes: project.settings.capacity.bytes(),
            passthrough_bytes: (hd.passthrough_bits / 8.0) as u64,
            transcode_seconds: hd.video_seconds,
            video_bitrate: hd.target_kbps.saturating_mul(1000),
            estimated_bytes: hd.estimated_bytes().saturating_add(rom_bytes),
            menu_bytes: hd.extras.menu_bytes,
            subtitle_bytes: hd.extras.subtitle_bytes,
            mux_bytes: 0,
            rom_bytes,
            timelines: hd
                .timelines
                .iter()
                .map(|(id, seconds, audio_bits)| (*id, hd.timeline_bytes(*seconds, *audio_bits)))
                .collect(),
            layers: None,
        });
    }
    let scan = scan_project(project, probe)?;
    let budget = budget_with_probe(project, probe)?;
    let audio_bps = if scan.transcode_seconds > 0.0 {
        scan.audio_bits / scan.transcode_seconds
    } else {
        0.0
    };
    let transcode_bytes =
        (scan.transcode_seconds * (f64::from(budget.video_bitrate) + audio_bps) / 8.0) as u64;
    // M6.1037: with what the packs of a DVD's sound leave empty.
    let mux = |streams: u64, seconds: f64, empty_bits: f64| match project.settings.kind {
        DiscKind::BluRay => bd_mux_bytes(streams, seconds),
        DiscKind::Dvd => {
            // `as` saturates; bytes of a disc.
            let empty = (empty_bits / 8.0) as u64;
            mux_bytes(streams.saturating_add(empty), seconds).saturating_add(empty)
        }
    };
    let mut timelines = Vec::with_capacity(project.timelines.len());
    for timeline in project.timelines.values() {
        let mut one = Scan::default();
        scan_timeline(project, timeline, probe, &mut one)?;
        let transcoded =
            (one.transcode_seconds * f64::from(budget.video_bitrate) + one.audio_bits) / 8.0;
        let streams = (one.passthrough_bits / 8).saturating_add(transcoded as u64);
        // M6.498: with what multiplexing adds to them.
        let seconds = timeline_play_seconds(project, timeline, probe).unwrap_or(0.0);
        let mux = mux(streams, seconds, one.empty_bits);
        timelines.push((timeline.id, streams.saturating_add(mux)));
    }
    let streams = (scan.passthrough_bits / 8).saturating_add(transcode_bytes);
    let mux = mux(streams, played_seconds(project, probe), scan.empty_bits);
    let extras = Extras::of(project, probe);
    let estimated_bytes = [mux, extras.menu_bytes, extras.subtitle_bytes, rom_bytes]
        .into_iter()
        .fold(streams, u64::saturating_add);
    let layers = layer_estimate(
        (project, &budget, probe),
        &timelines,
        (extras.menu_bytes, estimated_bytes),
    );
    Ok(Estimate {
        capacity_bytes: project.settings.capacity.bytes(),
        passthrough_bytes: scan.passthrough_bits / 8,
        transcode_seconds: scan.transcode_seconds,
        video_bitrate: budget.video_bitrate,
        estimated_bytes,
        menu_bytes: extras.menu_bytes,
        subtitle_bytes: extras.subtitle_bytes,
        mux_bytes: mux,
        rom_bytes,
        timelines,
        layers,
    })
}

/// How the estimate of a DVD9 with a manual layer break falls on its layers (M6.498; `None` otherwise, or when a
/// clip's length cannot be read): the menus, the titles before the break's timeline (they are laid out in timeline order)
/// and its timeline up to the break on layer 0, the rest on layer 1. Within the timeline its bytes are shared out by each
/// clip's video rate (its own, the first clip's, or the disc's) and its sound evenly; the encoder's own spread within
/// a clip is not known before it runs.
fn layer_estimate(
    (project, budget, probe): (&Project, &Budget, &dyn Fn(&Path) -> Result<f64, DvdError>),
    timelines: &[(TimelineId, u64)],
    (menus, total): (u64, u64),
) -> Option<LayerEstimate> {
    let point = project
        .settings
        .layer_break
        .filter(|_| project.settings.capacity == Capacity::Dvd9)?;
    let timeline = project.timelines.get(&point.timeline)?;
    let before: u64 = timelines
        .iter()
        .filter(|(id, _)| *id < point.timeline)
        .map(|(_, bytes)| *bytes)
        .sum();
    let whole = timelines.iter().find(|(id, _)| *id == point.timeline)?.1;
    let spans = clip_spans(project, timeline, probe)?;
    let length = spans.last().map_or(0.0, |span| span.1 + span.2);
    let at = point.time.0 as f64 / TICKS_PER_SECOND as f64;
    // The sound's rate is the same all along; the video's is each clip's.
    let sound = f64::from(AC3_STEREO_BITRATE) * timeline.audio.len().max(1) as f64;
    let rate = |video: AssetId| {
        f64::from(
            fixed_video_bitrate(project, video)
                .or_else(|| fixed_video_bitrate(project, timeline.video))
                .unwrap_or(budget.video_bitrate),
        )
    };
    let weight = |until: f64| -> f64 {
        let video: f64 = spans
            .iter()
            .map(|(video, start, seconds)| rate(*video) * (until - start).clamp(0.0, *seconds))
            .sum();
        video + sound * until.clamp(0.0, length)
    };
    let all = weight(length);
    if all <= 0.0 {
        return None;
    }
    // `as` saturates; bytes of a disc.
    let up_to = (whole as f64 * (weight(at) / all)) as u64;
    let layer0 = menus.saturating_add(before).saturating_add(up_to);
    Some(LayerEstimate {
        layer0_bytes: layer0,
        layer0_max: LAYER0_MAX_SECTORS * 2048,
        layer1_bytes: total.saturating_sub(layer0),
    })
}

/// Whether a build uses an asset as is, transcodes it, or already has its transcode in the cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscodeStatus {
    /// Not transcodable media (images, subtitles, other files).
    NotApplicable,
    /// Already DVD-compliant: used as is.
    Unneeded,
    /// The build will transcode it.
    Untranscoded,
    /// The transcode for the current settings is in the cache.
    Transcoded,
}

/// The transcode status of every asset in `project`. With `cache_dir` (the build's transcode cache), assets
/// whose transcode for the current bitrate budget is already cached are [`TranscodeStatus::Transcoded`].
#[must_use]
pub fn transcode_status(
    project: &Project,
    cache_dir: Option<&Path>,
) -> std::collections::BTreeMap<AssetId, TranscodeStatus> {
    let _look = OneLook::new();
    // The video cache key depends on the bitrate budget of the whole project; without it nothing is "cached".
    let budget = cache_dir.and_then(|_| budget(project).ok());
    project
        .assets
        .values()
        .map(|asset| {
            let media = asset.media_file();
            let path: &Path = &media;
            let status = match asset.kind {
                AssetKind::Video => video_status(project, path, cache_dir, budget.as_ref()),
                // 24-bit / 96 kHz PCM is a DVD's LPCM as it is.
                AssetKind::Audio
                    if wav_is_fine_lpcm(path, project.settings.kind).is_some()
                        || dvd_mp2(path, project).is_some() =>
                {
                    TranscodeStatus::Unneeded
                }
                AssetKind::Audio => audio_status(project, path, cache_dir),
                AssetKind::Image | AssetKind::Subtitle | AssetKind::Other => {
                    TranscodeStatus::NotApplicable
                }
            };
            (asset.id, status)
        })
        .collect()
}

/// Status of a video asset: passthrough, or the cached `<key>.m2v` with its `.ok` marker.
fn video_status(
    project: &Project,
    path: &Path,
    cache_dir: Option<&Path>,
    budget: Option<&Budget>,
) -> TranscodeStatus {
    if passes_through(project, path) {
        return TranscodeStatus::Unneeded;
    }
    // On an HD Blu-ray, H.264 the disc carries goes on it as it is (unless a Blu-ray preset of its own transcodes
    // it all the same, M6.324).
    if !transcode_forced(project, path)
        && crate::BdVideoFormat::of_path(project, path)
            .is_some_and(|format| crate::video_fits_bd(path, format))
    {
        return TranscodeStatus::Unneeded;
    }
    let cached = cache_dir
        .zip(budget)
        .and_then(|(dir, budget)| cached_m2v(project, path, dir, budget))
        .is_some();
    if cached {
        TranscodeStatus::Transcoded
    } else {
        TranscodeStatus::Untranscoded
    }
}

/// The cached `<key>.m2v` of video file `path` in `dir`, when its transcode for the project as it is now (`budget`)
/// is there with its `.ok` marker.
fn cached_m2v(project: &Project, path: &Path, dir: &Path, budget: &Budget) -> Option<PathBuf> {
    let gop_starts = asset_gop_starts(project, path);
    let key = cache_key(
        project,
        path,
        budget,
        (asset_wide(project, path), &gop_starts),
    )
    .ok()?;
    cached(dir, &key, "m2v").then(|| dir.join(format!("{key}.m2v")))
}

/// M6.572: the disc's SD video of video asset `asset` (the whole file, from its start, as the disc encodes it) in the
/// build's transcode cache `cache_dir`, for the Project Preview to show the disc's picture: `None` when it is not
/// transcoded yet, or goes on the disc as it is (then its own file is the disc's picture).
#[must_use]
pub fn transcoded_video(project: &Project, cache_dir: &Path, asset: AssetId) -> Option<PathBuf> {
    let media = project.assets.get(&asset)?.media_file();
    let path: &Path = &media;
    if passes_through(project, path) {
        return None;
    }
    let budget = budget(project).ok()?;
    cached_m2v(project, path, cache_dir, &budget)
}

/// The video assets the build would convert whose pictures are known not to decode (a codec form the decoder does
/// not read, such as interlaced H.264): the build would stop at them. Each as its asset id and name. Only what is
/// known without a wait is told (`disccraft_transcode::picture_decodes`).
#[must_use]
pub fn undecodable_videos(project: &Project) -> Vec<(AssetId, String)> {
    let mut found = Vec::new();
    for asset in project.assets.values() {
        if asset.kind != AssetKind::Video
            || !project
                .timelines
                .values()
                .any(|timeline| timeline.videos().contains(&asset.id))
        {
            continue;
        }
        let media = asset.media_file();
        let path: &Path = &media;
        if video_status(project, path, None, None) == TranscodeStatus::Untranscoded
            && disccraft_transcode::picture_decodes(path) == Some(false)
        {
            found.push((asset.id, asset.name.clone()));
        }
    }
    found
}

/// Encore's Revert to Original: removes what the cache in `cache_dir` holds of `asset`'s transcodes for a DVD (its
/// MPEG-2 video for the project's bitrates and its scan, its converted sound and what was made from them), so the next build
/// (or Transcode Now) makes them again. Returns how many files went.
///
/// # Errors
///
/// When the cache folder cannot be read.
pub fn revert_transcodes(
    project: &Project,
    cache_dir: &Path,
    asset: AssetId,
) -> Result<usize, DvdError> {
    let Some(found) = project.assets.get(&asset) else {
        return Err(DvdError::Invalid("asset does not exist".to_string()));
    };
    let media = found.media_file();
    let path: &Path = &media;
    if !cache_dir.is_dir() {
        return Ok(0);
    }
    // The names of its cache files start with its keys: the sound's, and the video's for the project's budget.
    let mut keys = Vec::new();
    if let Ok(key) = audio_cache_key(path) {
        keys.push(key);
    }
    if found.kind == AssetKind::Video
        && let Ok(budget) = budget(project)
    {
        let gop_starts = asset_gop_starts(project, path);
        let wide = asset_wide(project, path);
        if let Ok(key) = cache_key(project, path, &budget, (wide, &gop_starts)) {
            keys.push(key);
        }
        // M6.756: and one-pass VBR's scan of it (made again with the transcode).
        if let Ok(key) = scan_key(project, path, (wide, &gop_starts)) {
            keys.push(key);
        }
    }
    let mut removed = 0usize;
    let entries = fs::read_dir(cache_dir).map_err(|err| crate::io_error(cache_dir, err))?;
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        // M6.725: also the sound of a Blu-ray title's video made apart from its picture (`{key}-soundtrack…`), so a
        // 5.1 source's soundtrack converted to stereo before is made again, in 5.1.
        let ours = keys.iter().any(|key| {
            name.strip_prefix(key.as_str())
                .is_some_and(|rest| rest.starts_with('.') || rest.starts_with("-soundtrack."))
        });
        if ours && entry.path().is_file() && fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

/// Status of an audio asset: AC-3 and WAV are used as is, anything else is converted to LPCM.
fn audio_status(project: &Project, path: &Path, cache_dir: Option<&Path>) -> TranscodeStatus {
    let is_made = audio_kind(path, project.settings.kind) == AudioKind::Transcode
        && container_ac3(project, path).is_none();
    if !is_made {
        return TranscodeStatus::Unneeded;
    }
    let cached = cache_dir
        .and_then(|dir| {
            let key = audio_cache_key(path).ok()?;
            Some(cached(dir, &key, "wav"))
        })
        .unwrap_or(false);
    if cached {
        TranscodeStatus::Transcoded
    } else {
        TranscodeStatus::Untranscoded
    }
}

/// Whether the cache holds a finished `<key>.<extension>` (written with its `<key>.ok` marker; M6.963: a picture also
/// with one of its own).
fn cached(dir: &Path, key: &str, extension: &str) -> bool {
    let is_finished = dir.join(format!("{key}.ok")).is_file()
        || (extension == "m2v" && dir.join(picture_marker(key)).is_file());
    is_finished && dir.join(format!("{key}.{extension}")).is_file()
}

#[cfg(test)]
mod clip_tests {
    use super::{Count, write_clip};
    use disccraft_project::ClipTrim;

    /// A clip whose end is trimmed stops before the sequence header that leads the cut-off GOP: left at the very
    /// end of a title, that header had nothing after it and the stream no longer parsed.
    #[test]
    fn a_trimmed_end_leaves_no_header_behind() -> Result<(), Box<dyn std::error::Error>> {
        let sequence = [0, 0, 1, 0xB3, 9, 9, 0, 0, 1, 0xB5, 8, 8];
        let group = [0, 0, 1, 0xB8, 0, 0, 0, 0x40];
        let picture = [0, 0, 1, 0x00, 7, 7, 0, 0, 1, 0x01, 6, 6];
        let mut stream = Vec::new();
        for _ in 0..3 {
            stream.extend_from_slice(&sequence);
            stream.extend_from_slice(&group);
            stream.extend_from_slice(&picture);
        }
        stream.extend_from_slice(&[0, 0, 1, 0xB7]);
        let path =
            std::env::temp_dir().join(format!("disccraft-clip-trim-{}.m2v", std::process::id()));
        std::fs::write(&path, &stream)?;
        let run = |trim: ClipTrim, is_last: bool| -> Result<Vec<u8>, Box<dyn std::error::Error>> {
            let mut out = Vec::new();
            write_clip(&path, (trim, Count::Frames), is_last, &mut out)?;
            Ok(out)
        };
        let one: Vec<u8> = [&sequence[..], &group[..], &picture[..]].concat();
        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
            // The first GOP only.
            let trim = ClipTrim {
                start: 0,
                end: Some(1),
            };
            assert_eq!(run(trim, true)?, one);
            assert_eq!(run(trim, false)?, one);
            // The middle GOP: the file's headers, then the GOP (closed, so no broken link).
            let trim = ClipTrim {
                start: 1,
                end: Some(2),
            };
            assert_eq!(run(trim, true)?, one);
            // From the last GOP to the end: the end code stays on the last clip only.
            let trim = ClipTrim {
                start: 2,
                end: None,
            };
            let mut ended = one.clone();
            ended.extend_from_slice(&[0, 0, 1, 0xB7]);
            assert_eq!(run(trim, true)?, ended);
            assert_eq!(run(trim, false)?, one);
            Ok(())
        })();
        let _ = std::fs::remove_file(&path);
        result
    }
}

/// M6.725: sound of five to eight channels is converted to 5.1 and made Dolby Digital 3/2 + LFE at 448 kbit/s, and
/// counted so.
#[cfg(test)]
mod five_one {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use super::{
        AC3_FIVE_ONE_BITRATE, AC3_STEREO_BITRATE, LPCM_STEREO_BITRATE, MAX_MUX_VIDEO_BITRATE,
        ac3_soundtrack, budget_with_probe, joined_wav, revert_transcodes, title_sound,
        transcode_audio_to_cache,
    };
    use disccraft_project::{AudioTrack, Project, TimelineId, TranscodeAudio};
    use disccraft_test_support::TempDir;
    use std::path::Path;
    use std::process::Command;

    /// M6.852: "Fit Slideshow to Audio Duration" with files of sound alone: the slides last as long as the sounds
    /// together, and the show's key is made. M6.1047: each for the same time, whatever its own length is (they had been
    /// stretched in proportion), and such a show has another key than before; one of equal lengths keeps its.
    #[test]
    fn a_slideshow_fits_its_sounds() {
        let dir = disccraft_test_support::TempDir::new("fit-show").unwrap();
        let mut project = disccraft_project::Project::default();
        let picture = dir.join("slide.png");
        std::fs::write(&picture, b"").unwrap();
        let picture = project.add_asset(&picture).unwrap();
        let show = project.add_slideshow(None).unwrap();
        for seconds in [2, 4] {
            let length = disccraft_project::Tick(seconds * super::TICKS_PER_SECOND);
            project.add_slide(show, picture, length).unwrap();
        }
        for (name, frames) in [("one.wav", 48_000), ("two.wav", 96_000)] {
            let sound = dir.join(name);
            std::fs::write(&sound, wav(2, 48_000, frames, |_, _| 0)).unwrap();
            let sound = project.add_asset(&sound).unwrap();
            project.add_slideshow_audio(show, sound).unwrap();
        }
        project.slideshow_mut(show).unwrap().fit_to_audio = true;
        let show = project.slideshow(show).unwrap();
        let lengths: Vec<i64> = super::effective_slide_durations(&project, show)
            .unwrap()
            .iter()
            .map(|length| length.0)
            .collect();
        let half = super::TICKS_PER_SECOND * 3 / 2;
        assert_eq!(lengths, [half, half]);
        assert!(super::slideshow_seed(&project, show, 0).is_ok());
        // M6.874: and the disc's room is counted with those lengths; with the slides' own without the sound file.
        let seconds = |project: &disccraft_project::Project| {
            let show = project.slideshows.values().next().unwrap();
            super::slideshow_seconds(project, show).unwrap()
        };
        assert!((seconds(&project) - 3.0).abs() < 0.01);
        std::fs::remove_file(dir.join("two.wav")).unwrap();
        assert!((seconds(&project) - 6.0).abs() < 0.01);
    }

    /// A RIFF WAVE file of 16-bit PCM: `frames` sample frames of `channels` channels at `rate`, sample `(frame,
    /// channel)` from `sample`.
    fn wav(channels: u16, rate: u32, frames: u32, sample: impl Fn(u32, u16) -> i16) -> Vec<u8> {
        let block = u32::from(channels) * 2;
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&(36 + frames * block).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * block).to_le_bytes());
        out.extend_from_slice(&(block as u16).to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(frames * block).to_le_bytes());
        for frame in 0..frames {
            for channel in 0..channels {
                out.extend_from_slice(&sample(frame, channel).to_le_bytes());
            }
        }
        out
    }

    /// A project of one timeline of a (fake) video, and the timeline.
    fn project(dir: &Path) -> (Project, TimelineId) {
        let video = dir.join("video.mp4");
        std::fs::write(&video, b"video").unwrap();
        let mut project = Project::default();
        let asset = project.add_asset(&video).unwrap();
        let timeline = project.add_timeline(asset, None).unwrap();
        (project, timeline)
    }

    fn rate(project: &Project, timeline: TimelineId) -> u32 {
        title_sound(project, project.timeline(timeline).unwrap(), 60.0)
            .unwrap()
            .playing
    }

    /// A converted sound of 5.1 counts at 448 kbit/s (it counted at 192), as LPCM at six channels' 4.608 Mbit/s
    /// when its asset asks for PCM (it counted as stereo's 1.536), and so does a 5.1 WAV used as it is; stereo stays
    /// at 192. The disc's budget leaves the 5.1 its room beside the video.
    #[test]
    fn a_five_one_conversion_is_counted_at_448_kbits() {
        let dir = TempDir::new("five-one-budget").unwrap();
        let (mut project, timeline) = project(&dir);
        let silent = |_, _| 0;
        // 44.1 kHz: converted. 48 kHz: a WAV a DVD carries as it is.
        let six = dir.join("six.wav");
        std::fs::write(&six, wav(6, 44_100, 4_410, silent)).unwrap();
        let stereo = dir.join("stereo.wav");
        std::fs::write(&stereo, wav(2, 44_100, 4_410, silent)).unwrap();
        let six_lpcm = dir.join("six48.wav");
        std::fs::write(&six_lpcm, wav(6, 48_000, 4_800, silent)).unwrap();
        let six_asset = project.add_asset(&six).unwrap();
        let stereo_asset = project.add_asset(&stereo).unwrap();
        let lpcm_asset = project.add_asset(&six_lpcm).unwrap();
        let set = |project: &mut Project, track: AudioTrack| {
            project.timeline_mut(timeline).unwrap().audio = vec![track];
        };

        set(&mut project, AudioTrack::of(six_asset));
        assert_eq!(rate(&project, timeline), AC3_FIVE_ONE_BITRATE);
        let budget = budget_with_probe(&project, &|_| Ok(60.0)).unwrap();
        assert_eq!(budget.audio_bitrate, AC3_FIVE_ONE_BITRATE);
        assert_eq!(
            budget.max_bitrate,
            MAX_MUX_VIDEO_BITRATE - AC3_FIVE_ONE_BITRATE
        );
        // Moved along its track: converted all the same.
        let mut moved = AudioTrack::of(six_asset);
        moved.start = 30;
        set(&mut project, moved);
        assert_eq!(rate(&project, timeline), AC3_FIVE_ONE_BITRATE);
        // PCM asked for: six channels of LPCM.
        set(&mut project, AudioTrack::of(six_asset));
        project.assets.get_mut(&six_asset).unwrap().transcode_audio = TranscodeAudio::Pcm;
        assert_eq!(rate(&project, timeline), 3 * LPCM_STEREO_BITRATE);

        set(&mut project, AudioTrack::of(stereo_asset));
        assert_eq!(rate(&project, timeline), AC3_STEREO_BITRATE);
        set(&mut project, AudioTrack::of(lpcm_asset));
        assert_eq!(rate(&project, timeline), 3 * LPCM_STEREO_BITRATE);
    }

    /// A stereo clip joined with 5.1 ones is put on the front left and right (the joining refused clips of other
    /// forms); clips of other counts are still refused.
    #[test]
    fn stereo_and_five_one_clips_join_as_five_one() {
        let dir = TempDir::new("five-one-join").unwrap();
        let stereo = dir.join("a.wav");
        std::fs::write(
            &stereo,
            wav(2, 48_000, 4, |frame, channel| {
                (frame as i16 + 1) * if channel == 0 { 1 } else { -1 }
            }),
        )
        .unwrap();
        let six = dir.join("b.wav");
        std::fs::write(
            &six,
            wav(6, 48_000, 6, |frame, channel| {
                100 * (frame as i16 + 1) + channel as i16
            }),
        )
        .unwrap();
        let joined = joined_wav(&[stereo.clone(), six.clone()], &dir, "joined").unwrap();
        let bytes = std::fs::read(&joined).unwrap();
        assert_eq!(&bytes[22..24], &6u16.to_le_bytes());
        assert_eq!(&bytes[32..34], &12u16.to_le_bytes());
        assert_eq!(&bytes[40..44], &72u32.to_le_bytes());
        let samples: Vec<i16> = bytes[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| i16::from_le_bytes(*pair))
            .collect();
        let mut want = Vec::new();
        for frame in 0..4i16 {
            want.extend([frame + 1, -(frame + 1), 0, 0, 0, 0]);
        }
        for frame in 4..6i16 {
            want.extend((0..6).map(|channel| 100 * (frame + 1) + channel));
        }
        assert_eq!(samples, want);
        let mono = dir.join("c.wav");
        std::fs::write(&mono, wav(1, 48_000, 4, |_, _| 1)).unwrap();
        assert!(joined_wav(&[mono, six], &dir, "refused").is_err());
    }

    /// Revert to Original takes away the sound of a Blu-ray title's video made apart from its picture too
    /// (`{key}-soundtrack`, which stayed), so a 5.1 source converted to stereo before is converted again.
    #[test]
    fn revert_takes_a_video_titles_own_soundtrack_too() {
        let dir = TempDir::new("five-one-revert").unwrap();
        let source = dir.join("sound.wav");
        std::fs::write(&source, wav(6, 44_100, 441, |_, _| 0)).unwrap();
        let mut project = Project::default();
        let asset = project.add_asset(&source).unwrap();
        let cache = dir.join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        let key = super::audio_cache_key(&source).unwrap();
        for name in [
            format!("{key}.wav"),
            format!("{key}-soundtrack.wav"),
            format!("{key}-soundtrack.ac3-2.ac3"),
            format!("{key}-other.wav"),
        ] {
            std::fs::write(cache.join(name), b"x").unwrap();
        }
        assert_eq!(revert_transcodes(&project, &cache, asset).unwrap(), 3);
        assert!(cache.join(format!("{key}-other.wav")).is_file());
    }

    /// The level of the tone at `freq` Hz in `samples` (48 kHz, full scale 1.0): its amplitude (Goertzel).
    fn level(samples: &[f32], freq: f64) -> f64 {
        let w = std::f64::consts::TAU * freq / 48_000.0;
        let c = 2.0 * w.cos();
        let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
        for &x in samples {
            let s0 = f64::from(x) + c * s1 - s2;
            s2 = s1;
            s1 = s0;
        }
        (s1 * s1 + s2 * s2 - c * s1 * s2).sqrt() * 2.0 / samples.len() as f64
    }

    /// 5.1 sources and a 7.1 one made by ffmpeg (the oracle) go through the conversion and the AC-3 encoder as a
    /// build makes them: Dolby Digital 3/2 + LFE (acmod 7) at 448 kbit/s that ffprobe reads as six channels, and
    /// ffmpeg decodes with each channel's tone in that channel (7.1's back and side ones in its surrounds) and in no
    /// other. They became stereo at 192 kbit/s.
    #[test]
    fn a_five_one_source_becomes_five_one_dolby_digital() {
        let (Some(ffmpeg), Some(ffprobe)) = (
            disccraft_test_support::ffmpeg(),
            disccraft_test_support::ffprobe(),
        ) else {
            eprintln!("skipped: ffmpeg not found");
            return;
        };
        let dir = TempDir::new("five-one-ac3").unwrap();
        let tones = [300.0, 500.0, 700.0, 60.0, 1100.0, 1300.0, 1700.0, 1900.0];
        let source = |name: &str, layout: &str, count: usize, codec: &[&str]| {
            let expression: Vec<String> = tones[..count]
                .iter()
                .map(|freq| format!("0.3*sin(2*PI*{freq}*t)"))
                .collect();
            let path = dir.join(name);
            let made = Command::new(&ffmpeg)
                .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
                .arg(format!(
                    "aevalsrc={}:s=48000:d=3:c={layout}",
                    expression.join("|")
                ))
                .args(codec)
                .arg(&path)
                .status()
                .unwrap();
            made.success().then_some(path)
        };
        let five_one: [&[f64]; 6] = [&[300.0], &[500.0], &[700.0], &[60.0], &[1100.0], &[1300.0]];
        let seven_one: [&[f64]; 6] = [
            &[300.0],
            &[500.0],
            &[700.0],
            &[60.0],
            &[1100.0, 1700.0],
            &[1300.0, 1900.0],
        ];
        let cases = [
            (source("six.flac", "5.1", 6, &["-c:a", "flac"]), 6, five_one),
            (
                source("six.m4a", "5.1", 6, &["-c:a", "aac", "-b:a", "384k"]),
                6,
                five_one,
            ),
            (
                source("eight.flac", "7.1", 8, &["-c:a", "flac"]),
                8,
                seven_one,
            ),
        ];
        for (index, (path, count, wanted)) in cases.into_iter().enumerate() {
            let Some(path) = path else {
                eprintln!("skipped case {index}: ffmpeg could not make it");
                continue;
            };
            let name = path.display().to_string();
            let wav = transcode_audio_to_cache(&path, &dir, (&format!("k{index}"), 0)).unwrap();
            let ac3 = ac3_soundtrack(&wav).unwrap();
            let head = std::fs::read(&ac3).unwrap();
            assert_eq!(
                disccraft_psmux::es::ac3::first_frame_format(&head),
                Some((48_000, 448, 7, true)),
                "{name}"
            );
            let probe = Command::new(&ffprobe)
                .args(["-v", "error", "-show_entries", "stream=channels,bit_rate"])
                .args(["-of", "csv=p=0", "-f", "ac3"])
                .arg(&ac3)
                .output()
                .unwrap();
            assert_eq!(
                String::from_utf8_lossy(&probe.stdout).trim(),
                "6,448000",
                "{name}"
            );
            let decoded = Command::new(&ffmpeg)
                .args(["-v", "error", "-f", "ac3", "-i"])
                .arg(&ac3)
                .args(["-f", "s16le", "-c:a", "pcm_s16le", "-"])
                .output()
                .unwrap();
            assert!(decoded.status.success(), "{name}");
            let pcm: Vec<f32> = decoded
                .stdout
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| f32::from(i16::from_le_bytes(*pair)) / 32768.0)
                .collect();
            for (channel, has) in wanted.iter().enumerate() {
                let samples: Vec<f32> = pcm
                    .iter()
                    .skip(channel)
                    .step_by(6)
                    .skip(48_000)
                    .take(48_000)
                    .copied()
                    .collect();
                for &freq in &tones[..count] {
                    let found = level(&samples, freq);
                    if has.contains(&freq) {
                        assert!(found > 0.17, "{name} channel {channel} {freq} Hz: {found}");
                    } else {
                        assert!(
                            found < 0.01,
                            "{name} channel {channel} has {freq} Hz: {found}"
                        );
                    }
                }
            }
        }
    }
}
