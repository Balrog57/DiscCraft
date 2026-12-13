//! H.264 in a Matroska file (`.mkv`) that can go on a Blu-ray as it is: its length-prefixed NAL units are written
//! to the build cache as an Annex B stream with access unit delimiters and parameter sets, and its times (Matroska
//! keeps presentation times only, often rounded to milliseconds) are put on the frame grid with decode times.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use craft_media::ReadSeekSource;
use craft_media::matroska::{Codec, Demuxer, OpenOptions, TrackKind};
use disccraft_transcode::hd::AccessUnit;

use crate::DvdError;
use crate::demux::{BdVideoFormat, sps_fits};
use crate::h264_cut::{A_MOMENT, Encoded, Part, TICKS_PER_SECOND};
use crate::prepare::{audio_cache_key, part_number};
use disccraft_project::Tick;
use disccraft_transcode::{h264_sps, h264_start};

/// The most parameter-set bytes taken from a track's configuration record.
const MAX_PARAMETER_SETS: usize = 64 * 1024;
/// The most pictures of one file (a day at 60 a second).
const MAX_PICTURES: usize = 60 * 60 * 24 * 60;

/// M6.788: how many seconds of a file whose edit hides the start of a group of pictures may be encoded, up to the first
/// group of which nothing is hidden.
const MOST_ENCODED: u32 = 60;
/// How many groups are tried as that one.
const GROUPS_TRIED: usize = 4;

/// An access unit delimiter that allows every slice type (7.3.2.4: primary_pic_type 7).
const DELIMITER: [u8; 6] = [0, 0, 0, 1, 9, 0xF0];

/// What an `avcC` record says: the bytes of each NAL's length, and its parameter sets as Annex B.
/// A sequence parameter set (what the MP4 side names it by).
pub(crate) type H264Sps = h264_sps::Sps;

pub(crate) struct Config {
    pub length_size: usize,
    pub parameter_sets: Vec<u8>,
    pub sps: Option<h264_sps::Sps>,
}

/// Reads an AVCDecoderConfigurationRecord (ISO/IEC 14496-15 5.2.4.1).
fn config(avcc: &[u8]) -> Option<Config> {
    if *avcc.first()? != 1 {
        return None;
    }
    let length_size = usize::from(*avcc.get(4)? & 3) + 1;
    let mut at = 5usize;
    let mut parameter_sets = Vec::new();
    let mut sps = None;
    // The sequence parameter sets (a 5-bit count), then the picture parameter sets (an 8-bit count).
    for mask in [0x1Fu8, 0xFF] {
        let count = *avcc.get(at)? & mask;
        at = at.checked_add(1)?;
        for _ in 0..count {
            let len = usize::from(u16::from_be_bytes([*avcc.get(at)?, *avcc.get(at + 1)?]));
            at = at.checked_add(2)?;
            let nal = avcc.get(at..at.checked_add(len)?)?;
            at = at.checked_add(len)?;
            if parameter_sets.len().saturating_add(len) > MAX_PARAMETER_SETS {
                return None;
            }
            if sps.is_none() && nal.first().is_some_and(|header| header & 0x1F == 7) {
                sps = nal.get(1..).and_then(h264_sps::parse);
            }
            parameter_sets.extend_from_slice(&[0, 0, 0, 1]);
            parameter_sets.extend_from_slice(nal);
        }
    }
    Some(Config {
        length_size,
        parameter_sets,
        sps,
    })
}

/// The NAL units of a length-prefixed sample; `None` when a length runs past the end.
pub(crate) fn nals(sample: &[u8], length_size: usize) -> Option<Vec<&[u8]>> {
    let mut found = Vec::new();
    let mut at = 0usize;
    while at < sample.len() {
        let prefix = sample.get(at..at.checked_add(length_size)?)?;
        let len = prefix
            .iter()
            .fold(0usize, |len, byte| len << 8 | usize::from(*byte));
        at = at.checked_add(length_size)?;
        let nal = sample.get(at..at.checked_add(len)?)?;
        at = at.checked_add(len)?;
        if !nal.is_empty() {
            found.push(nal);
        }
    }
    Some(found)
}

pub(crate) fn nal_type(nal: &[u8]) -> u8 {
    nal.first().map_or(0, |header| header & 0x1F)
}

/// A coded slice (1, or 5 of an IDR picture) that starts a picture: first_mb_in_slice is 0, whose Exp-Golomb code
/// is a single 1 bit.
fn starts_picture(nal: &[u8]) -> bool {
    matches!(nal_type(nal), 1 | 5) && nal.get(1).is_some_and(|byte| byte & 0x80 != 0)
}

/// M6.781: whether decoding can start at a sample a file calls a key frame: its first slice is of an IDR picture or an I
/// slice (`slice_type` 2 or 7 after a `first_mb_in_slice` of 0, table 7-6), or it has a recovery point. An MP4 without a
/// table of them calls every sample one, and each would get the parameter sets of the track, which are not always its
/// own (a camcorder's change with each group of pictures).
fn is_key(sample: &[u8], config: &Config) -> bool {
    nals(sample, config.length_size).is_some_and(|nals| {
        nals.iter()
            .find(|nal| matches!(nal_type(nal), 1 | 5))
            .is_some_and(|nal| {
                nal_type(nal) == 5
                    || nal
                        .get(1)
                        .is_some_and(|byte| byte & 0xF0 == 0xB0 || *byte == 0x88)
            })
            || nals
                .iter()
                .any(|nal| crate::demux_mp4::has_recovery_point(nal))
    })
}

/// One Matroska sample as Annex B: every picture in it (a frame, or the two fields of one) led by an access unit
/// delimiter, and a key frame without parameter sets of its own given the track's.
fn annex_b(sample: &[u8], config: &Config, keyframe: bool) -> Option<Vec<u8>> {
    annex_b_with(sample, config, &config.parameter_sets, keyframe)
}

/// [`annex_b`] with the track's parameter sets given apart.
fn annex_b_with(
    sample: &[u8],
    config: &Config,
    parameter_sets: &[u8],
    keyframe: bool,
) -> Option<Vec<u8>> {
    let nals = nals(sample, config.length_size)?;
    // Where a delimiter is missing: in front of the sample, and in front of a second picture's first slice, ahead
    // of the supplemental and parameter NALs that lead it.
    let mut delimit = vec![false; nals.len()];
    let mut pictures = 0usize;
    for (index, nal) in nals.iter().enumerate() {
        if !starts_picture(nal) {
            continue;
        }
        pictures += 1;
        let mut lead = index;
        while lead > 0
            && nals
                .get(lead - 1)
                .is_some_and(|before| matches!(nal_type(before), 6..=8 | 14..=18))
        {
            lead -= 1;
        }
        let delimited = lead > 0 && nals.get(lead - 1).is_some_and(|nal| nal_type(nal) == 9);
        if !delimited && (pictures > 1 || lead == 0) {
            *delimit.get_mut(lead)? = true;
        }
    }
    let has_sps = nals.iter().any(|nal| nal_type(nal) == 7);
    let mut out = Vec::with_capacity(sample.len().saturating_add(64));
    let mut sets_pending = keyframe && !has_sps;
    for (index, nal) in nals.iter().enumerate() {
        if delimit.get(index).copied().unwrap_or(false) {
            out.extend_from_slice(&DELIMITER);
        }
        // The parameter sets go right after the first delimiter.
        if sets_pending && nal_type(nal) != 9 {
            out.extend_from_slice(parameter_sets);
            sets_pending = false;
        }
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(nal);
    }
    Some(out)
}

/// The frame number at `rate` of a time in nanoseconds (the nearest: Matroska times are rounded).
fn frame_of_ns(time_ns: i64, rate: (u32, u32)) -> Option<i64> {
    let denominator = i128::from(rate.1).checked_mul(1_000_000_000)?;
    if denominator == 0 {
        return None;
    }
    let numerator = i128::from(time_ns).checked_mul(i128::from(rate.0))?;
    let frame = numerator
        .checked_mul(2)?
        .checked_add(denominator)?
        .div_euclid(denominator.checked_mul(2)?);
    i64::try_from(frame).ok()
}

/// The 90 kHz time of a frame number at `rate`, rounded down.
pub(crate) fn frame_to_90k(frame: i64, rate: (u32, u32)) -> Option<i64> {
    if rate.0 == 0 {
        return None;
    }
    let value = i128::from(frame)
        .checked_mul(90_000)?
        .checked_mul(i128::from(rate.1))?
        .div_euclid(i128::from(rate.0));
    i64::try_from(value).ok()
}

/// The presentation and decode times (90 kHz, the first shown picture at frame `late`, which is less than 0 when the file
/// hides it) of pictures given in decode order
/// by their frame numbers. Each is decoded when the picture that many places into the display order is shown, less
/// the delay the stream's reordering needs, so decode times rise evenly and never pass a picture's own time.
/// `None` when two pictures share a frame. The first is not always the first shown (M6.778): an AVCHD camcorder's IDR
/// picture has two B pictures before it.
pub(crate) fn times(frames: &[i64], late: i64, rate: (u32, u32)) -> Option<Vec<(i64, i64)>> {
    let mut shown = frames.to_vec();
    shown.sort_unstable();
    if shown.array_windows().any(|[a, b]| a >= b) {
        return None;
    }
    let origin = shown.first()?.checked_sub(late)?;
    let delay = shown
        .iter()
        .zip(frames)
        .map(|(shown, own)| shown.saturating_sub(*own))
        .max()?
        .max(0);
    frames
        .iter()
        .zip(&shown)
        .map(|(own, shown)| {
            let pts = frame_to_90k(own.checked_sub(origin)?, rate)?;
            let dts = frame_to_90k(shown.checked_sub(delay)?.checked_sub(origin)?, rate)?;
            Some((pts, dts))
        })
        .collect()
}

/// An opened Matroska file's H.264 track, when a Blu-ray title of `format` can carry it as it is.
struct Fit {
    demuxer: Demuxer<ReadSeekSource<fs::File>>,
    track: usize,
    config: Config,
    bytes: u64,
    late: Late,
}

/// Opens `path` (its header only: no index is built) and checks its first video track against `format`.
fn fit(path: &Path, format: BdVideoFormat) -> Option<Fit> {
    let file = fs::File::open(path).ok()?;
    let bytes = file.metadata().ok()?.len();
    let source = ReadSeekSource::new(file).ok()?;
    let options = OpenOptions {
        index: false,
        verify_crc: false,
        index_limit: None,
    };
    let demuxer = Demuxer::with_options(source, options).ok()?;
    let track = demuxer.file().track_of_kind(TrackKind::Video)?;
    let info = demuxer.tracks().get(track)?;
    let Codec::Avc { avcc } = &info.codec else {
        return None;
    };
    // Compressed or encrypted frames are not read.
    if !info.encodings.is_empty() {
        return None;
    }
    let config = config(avcc)?;
    if !sps_fits(config.sps.as_ref()?, format) {
        return None;
    }
    let late = frames_late(path, format)?;
    // The frame rate, from the track's frame duration (M6.737: 24 is not 23.976).
    if !duration_is_rate(info.default_duration_ns?, format.rate) && !has_fields_of(path, format) {
        return None;
    }
    // No faster than a Blu-ray's video on average, the whole file counted as video.
    let seconds = demuxer.duration_ns()? as f64 / 1e9;
    if seconds <= 0.0 || bytes as f64 * 8.0 / seconds > crate::demux::BD_MAX_VIDEO_BITRATE {
        return None;
    }
    Some(Fit {
        demuxer,
        track,
        config,
        bytes,
        late,
    })
}

/// M6.778: whether the H.264 of the MP4, QuickTime or Matroska file `path` has frames in two samples, a field in each, at
/// the frame rate of `format`: the file's own rate (a field's, or one between the two when only some frames are so) does
/// not say it. Which samples they are is seen when they are read.
pub(crate) fn has_fields_of(path: &Path, format: BdVideoFormat) -> bool {
    disccraft_transcode::codes_fields_apart(path)
        && disccraft_transcode::probe_video(path)
            .is_ok_and(|probe| crate::demux::same_rate(probe.fps, format.rate))
}

/// When a file shows its first picture ([`frames_late`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Late {
    /// How many frames after its start; less than 0 when that many pictures are hidden (M6.788).
    pub(crate) frames: i64,
    /// How much later than that frame, in ticks (a picture is shown on a frame of the disc's).
    pub(crate) beside: i64,
}

impl Late {
    /// A first picture shown `seconds` after the file's start, on a disc of `rate`.
    pub(crate) fn of(seconds: f64, rate: (u32, u32)) -> Self {
        let rate = f64::from(rate.0.max(1)) / f64::from(rate.1.max(1));
        let frames = if seconds.abs() <= rate.recip().max(0.045) {
            0.0
        } else {
            (seconds * rate).round()
        };
        Self {
            // `as` saturates.
            frames: frames as i64,
            beside: ((seconds - frames / rate) * TICKS_PER_SECOND as f64).round() as i64,
        }
    }

    /// The same for a picture shown `ns` nanoseconds after that one.
    pub(crate) fn after(self, ns: i64, rate: (u32, u32)) -> Self {
        let frame = f64::from(rate.1) / f64::from(rate.0.max(1));
        let seconds = self.frames as f64 * frame + self.beside as f64 / TICKS_PER_SECOND as f64;
        Self::of(seconds + ns as f64 / 1e9, rate)
    }
}

/// M6.779: how many frames of `format` after the file's start the first picture of the MP4, QuickTime or Matroska file
/// `path` is shown; 0 within a frame or 45 ms of it (the sound is not noticed to be early up to there, Rec. ITU-R
/// BT.1359-1), less when the file starts in the middle of its pictures (M6.788: the edit of an MP4 or QuickTime file cut
/// out of a longer one). `None` when it cannot go on a disc as it is: the file starts so long before its pictures that the
/// first one cannot be held up to there (M6.781).
pub(crate) fn frames_late(path: &Path, format: BdVideoFormat) -> Option<Late> {
    let seconds = disccraft_transcode::first_picture_seconds(path).unwrap_or(0.0);
    let late = Late::of(seconds, format.rate);
    let longest = i64::from(crate::h264_open::longest_hold(format.rate));
    (late.frames <= longest && (late.frames >= 0 || crate::demux_mp4::is_mp4(path))).then_some(late)
}

/// Half a frame of `rate` in ticks, less a moment ([`A_MOMENT`]).
fn half_a_frame(rate: (u32, u32)) -> i64 {
    let half = TICKS_PER_SECOND.saturating_mul(i64::from(rate.1))
        / i64::from(rate.0.max(1)).saturating_mul(2);
    half.saturating_sub(A_MOMENT)
}

/// Whether a track's frame duration `duration_ns` is a frame of `rate` (a fraction), within
/// [`crate::demux::BD_RATE_TOLERANCE`].
fn duration_is_rate(duration_ns: u64, rate: (u32, u32)) -> bool {
    let expected = 1e9 * f64::from(rate.1) / f64::from(rate.0.max(1));
    (duration_ns as f64 - expected).abs() <= expected * crate::demux::BD_RATE_TOLERANCE
}

/// Whether `path` is a Matroska file whose H.264 a Blu-ray title of `format` carries as it is (from its header:
/// the pictures themselves are checked when they are taken out).
pub(crate) fn fits(path: &Path, format: BdVideoFormat) -> bool {
    is_matroska(path) && fit(path, format).is_some()
}

/// The sequence parameter set of the Matroska file's H.264 video track (from its header); `None` for another
/// codec or another kind of file.
pub(crate) fn sps_of(path: &Path) -> Option<h264_sps::Sps> {
    let source = ReadSeekSource::new(fs::File::open(path).ok()?).ok()?;
    let options = OpenOptions {
        index: false,
        verify_crc: false,
        index_limit: None,
    };
    let demuxer = Demuxer::with_options(source, options).ok()?;
    let track = demuxer.file().track_of_kind(TrackKind::Video)?;
    let Codec::Avc { avcc } = &demuxer.tracks().get(track)?.codec else {
        return None;
    };
    config(avcc)?.sps
}

/// Whether the file starts with an EBML header.
pub(crate) fn is_matroska(path: &Path) -> bool {
    let mut head = [0u8; 4];
    fs::File::open(path)
        .and_then(|mut file| std::io::Read::read_exact(&mut file, &mut head))
        .is_ok()
        && head == [0x1A, 0x45, 0xDF, 0xA3]
}

impl Pictures for Fit {
    fn config(&self) -> &Config {
        &self.config
    }

    fn bytes(&self) -> u64 {
        self.bytes
    }

    fn late(&self, _first: i64) -> Late {
        self.late
    }

    fn next(&mut self) -> Result<Option<Picture>, String> {
        loop {
            let Some(packet) = self.demuxer.next_packet().map_err(|err| err.to_string())? else {
                return Ok(None);
            };
            if packet.track == self.track {
                return Ok(Some(Picture {
                    data: packet.data,
                    keyframe: packet.keyframe,
                    time_ns: packet.pts_ns,
                    offset: packet.offset,
                }));
            }
        }
    }
}

/// [`crate::demux_h264_for_bd`] of a Matroska file.
pub(crate) fn demux_h264(
    path: &Path,
    cache_dir: &Path,
    format: BdVideoFormat,
    progress: &mut dyn FnMut(f32),
) -> Result<Option<H264Samples>, DvdError> {
    let mut open = || fit(path, format).map(|fit| Box::new(fit) as Box<dyn Pictures>);
    demux_pictures(path, cache_dir, format, &mut open, progress)
}

/// One coded picture (a frame, both fields of one, or one field) as a container holds it: length-prefixed NAL units.
pub(crate) struct Picture {
    pub data: Vec<u8>,
    /// Where a player can start.
    pub keyframe: bool,
    /// When it is shown, nanoseconds.
    pub time_ns: i64,
    /// Where `data` is in the file.
    pub offset: u64,
}

/// The H.264 pictures of an opened file, in decode order.
pub(crate) trait Pictures {
    fn config(&self) -> &Config;
    /// The file's size.
    fn bytes(&self) -> u64;
    /// When the first picture is shown ([`frames_late`]): the one whose time is `first`.
    fn late(&self, first: i64) -> Late;
    /// The next picture; an error when the file cannot be read.
    fn next(&mut self) -> Result<Option<Picture>, String>;
}

/// The H.264 pictures of a Matroska or MP4 file that go on a Blu-ray as they are. They stay in the file: each is
/// read from it and made an Annex B access unit ([`annex_b`]) as the disc's clip is written, so hours of video are
/// not written to the cache first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct H264Samples {
    path: PathBuf,
    length_size: usize,
    parameter_sets: Vec<u8>,
    /// Where each picture is in the file.
    samples: Vec<Place>,
    /// The access units they become: offsets in the Annex B stream, lengths, times (90 kHz from 0), key frames.
    units: Vec<AccessUnit>,
    /// M6.781: the pictures made anew for the stream's start ([`crate::h264_open`]), and how those counted from it
    /// change.
    made: Vec<Vec<u8>>,
    shift: Option<h264_start::Shift>,
    /// M6.788: how many pictures the file shows before the first of `units`, which refer to ones its edit hides; and the
    /// time in the file at which the middle of a title's first frame is.
    encoded: u32,
    middle: Tick,
}

/// Where a picture is in its file: the offset and length of its sample, and of the next one when each holds one of its
/// fields (M6.778; a length of 0: there is none).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    first: (u64, u32),
    second: (u64, u32),
    /// M6.781: whether its headers are counted from the stream's new start.
    counted: bool,
}

impl Place {
    /// Picture `number` of [`H264Samples::made`]: no sample (a length of 0).
    fn made(number: usize) -> Self {
        Self {
            first: (number as u64, 0),
            second: (0, 0),
            counted: false,
        }
    }
}

/// What the index of a file's pictures starts with (its version in the last byte).
const SAMPLES_MAGIC: &[u8; 8] = b"DCH264S\x04";
/// Bytes of one picture in the index: where it is (8 + 4, twice), its unit's length (4), times (8 + 8), key frame (1),
/// counted from the new start (1).
const SAMPLE_ENTRY: usize = 46;

impl H264Samples {
    /// The file the pictures are in.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The access units the pictures become.
    #[must_use]
    pub fn units(&self) -> &[AccessUnit] {
        &self.units
    }

    /// M6.788: the pictures the file shows before the first of [`Self::units`], which are encoded; `None` without any.
    pub(crate) fn encoded_start(&self) -> Option<Encoded> {
        (self.encoded > 0).then(|| Encoded {
            from: Tick(self.middle.0.max(0)),
            frames: self.encoded,
        })
    }

    /// The time in the file, in ticks, at which the middle of a title's first frame is.
    pub(crate) fn middle(&self) -> i64 {
        self.middle.0
    }

    /// The pictures of `part` alone: a trimmed clip.
    pub(crate) fn keep(&self, part: Part) -> Self {
        let mut samples: Vec<Place> = part
            .indices
            .iter()
            .filter_map(|index| self.samples.get(*index).copied())
            .collect();
        let mut made = self.made.clone();
        for (at, bytes) in part.made {
            if let Some(place) = samples.get_mut(at) {
                *place = Place::made(made.len());
                made.push(bytes);
            }
        }
        let shift = match part.counted {
            Some((counted, shift)) => {
                for (at, place) in samples.iter_mut().enumerate() {
                    place.counted = place.first.1 > 0 && counted.contains(&at);
                }
                Some(shift)
            }
            None => self.shift.clone(),
        };
        Self {
            path: self.path.clone(),
            length_size: self.length_size,
            parameter_sets: self.parameter_sets.clone(),
            samples,
            units: part.units,
            made,
            shift,
            encoded: 0,
            middle: self.middle,
        }
    }

    /// How the headers of picture `unit` are counted: nothing when they are its own; `None` when it was made anew.
    pub(crate) fn counted(&self, unit: usize) -> Option<Option<&h264_start::Shift>> {
        let place = self.samples.get(unit)?;
        (place.first.1 > 0).then(|| self.shift.as_ref().filter(|_| place.counted))
    }

    /// Access unit `unit`, read from `file` (the opened [`Self::path`]).
    ///
    /// # Errors
    ///
    /// When it cannot be read, or the file is no longer what was indexed.
    pub fn read(&self, file: &mut fs::File, unit: usize) -> std::io::Result<Vec<u8>> {
        use std::io::{Read, Seek, SeekFrom};
        let changed = || std::io::Error::other(format!("{} has changed", self.path.display()));
        let (Some(place), Some(wanted)) = (self.samples.get(unit), self.units.get(unit)) else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("no unit {unit}"),
            ));
        };
        if place.first.1 == 0 {
            return usize::try_from(place.first.0)
                .ok()
                .and_then(|number| self.made.get(number).cloned())
                .ok_or_else(changed);
        }
        let config = Config {
            length_size: self.length_size,
            parameter_sets: Vec::new(),
            sps: None,
        };
        let mut read = |(offset, len): (u64, u32), keyframe| {
            file.seek(SeekFrom::Start(offset))?;
            let mut sample = vec![0u8; len as usize];
            file.read_exact(&mut sample)?;
            annex_b_with(&sample, &config, &self.parameter_sets, keyframe).ok_or_else(changed)
        };
        let mut bytes = read(place.first, wanted.keyframe)?;
        if place.second.1 > 0 {
            bytes.extend(read(place.second, false)?);
        }
        if place.counted {
            bytes = self
                .shift
                .as_ref()
                .and_then(|shift| crate::h264_open::counted(shift, &bytes))
                .ok_or_else(changed)?;
        }
        if bytes.len() != wanted.len as usize {
            return Err(changed());
        }
        Ok(bytes)
    }

    /// M6.778: marks the I pictures that open the GOPs of a camcorder's or a broadcast's stream as the key pictures
    /// they are (as a transport stream's are): the file calls IDR pictures so only. Their parameter sets are with them,
    /// so the units stay as they were measured.
    fn mark_open_gops(&mut self, progress: &mut dyn FnMut(f32)) {
        let Ok(file) = fs::File::open(&self.path) else {
            return;
        };
        let file = std::cell::RefCell::new(file);
        let mut units = self.units.clone();
        crate::demux::mark_open_gops(&mut units, progress, &|unit| {
            self.read(&mut *file.try_borrow_mut().ok()?, unit).ok()
        });
        self.units = units;
    }

    /// Writes the index, as [`Self::load`] reads it.
    fn store(&self, out: &Path) -> std::io::Result<()> {
        let mut writer = std::io::BufWriter::new(fs::File::create(out)?);
        writer.write_all(SAMPLES_MAGIC)?;
        writer.write_all(&[self.length_size as u8])?;
        writer.write_all(&(self.parameter_sets.len() as u32).to_le_bytes())?;
        writer.write_all(&self.parameter_sets)?;
        let shift = self.shift.as_ref().map(h264_start::Shift::to_bytes);
        writer.write_all(&(self.made.len() as u32).to_le_bytes())?;
        for bytes in self.made.iter().chain([&shift.unwrap_or_default()]) {
            writer.write_all(&(bytes.len() as u32).to_le_bytes())?;
            writer.write_all(bytes)?;
        }
        writer.write_all(&self.middle.0.to_le_bytes())?;
        writer.write_all(&self.encoded.to_le_bytes())?;
        writer.write_all(&(self.samples.len() as u64).to_le_bytes())?;
        for (place, unit) in self.samples.iter().zip(&self.units) {
            for (offset, len) in [place.first, place.second] {
                writer.write_all(&offset.to_le_bytes())?;
                writer.write_all(&len.to_le_bytes())?;
            }
            writer.write_all(&unit.len.to_le_bytes())?;
            writer.write_all(&unit.pts.to_le_bytes())?;
            writer.write_all(&unit.dts.to_le_bytes())?;
            writer.write_all(&[u8::from(unit.keyframe), u8::from(place.counted)])?;
        }
        writer.flush()
    }

    /// Reads an index of `path`'s pictures; `None` when it is not one (cut short, another version).
    fn load(index: &Path, path: &Path) -> Option<Self> {
        let bytes = fs::read(index).ok()?;
        let rest = bytes.strip_prefix(SAMPLES_MAGIC)?;
        let (&length_size, rest) = rest.split_first()?;
        let (sets_len, rest) = rest.split_first_chunk::<4>()?;
        let sets_len = u32::from_le_bytes(*sets_len) as usize;
        if !(1..=4).contains(&length_size) || sets_len > MAX_PARAMETER_SETS {
            return None;
        }
        let (parameter_sets, rest) = rest.split_at_checked(sets_len)?;
        // The pictures made anew, then the shift (empty without one).
        let (blocks, mut rest) = rest.split_first_chunk::<4>()?;
        let mut made = Vec::new();
        for _ in 0..=u32::from_le_bytes(*blocks) {
            let (len, after) = rest.split_first_chunk::<4>()?;
            let (block, after) = after.split_at_checked(u32::from_le_bytes(*len) as usize)?;
            made.push(block.to_vec());
            rest = after;
        }
        let shift = match made.pop()? {
            none if none.is_empty() => None,
            bytes => Some(h264_start::Shift::from_bytes(&bytes)?),
        };
        let (middle, rest) = rest.split_first_chunk::<8>()?;
        let (encoded, rest) = rest.split_first_chunk::<4>()?;
        let (count, rest) = rest.split_first_chunk::<8>()?;
        let count = usize::try_from(u64::from_le_bytes(*count)).ok()?;
        if count > MAX_PICTURES || rest.len() != count.checked_mul(SAMPLE_ENTRY)? {
            return None;
        }
        let mut samples = Vec::with_capacity(count);
        let mut units = Vec::with_capacity(count);
        let mut at = 0u64;
        for entry in rest.as_chunks::<SAMPLE_ENTRY>().0 {
            let field = |from: usize, len: usize| entry.get(from..from.checked_add(len)?);
            let place = |from: usize| {
                let offset = u64::from_le_bytes(field(from, 8)?.try_into().ok()?);
                let len = u32::from_le_bytes(field(from.checked_add(8)?, 4)?.try_into().ok()?);
                Some((offset, len))
            };
            let unit_len = u32::from_le_bytes(field(24, 4)?.try_into().ok()?);
            samples.push(Place {
                first: place(0)?,
                second: place(12)?,
                counted: *entry.get(45)? != 0,
            });
            units.push(AccessUnit {
                offset: at,
                len: unit_len,
                pts: i64::from_le_bytes(field(28, 8)?.try_into().ok()?),
                dts: i64::from_le_bytes(field(36, 8)?.try_into().ok()?),
                keyframe: *entry.get(44)? != 0,
            });
            at = at.checked_add(u64::from(unit_len))?;
        }
        Some(Self {
            path: path.to_path_buf(),
            length_size: usize::from(length_size),
            parameter_sets: parameter_sets.to_vec(),
            samples,
            units,
            made,
            shift,
            encoded: u32::from_le_bytes(*encoded),
            middle: Tick(i64::from_le_bytes(*middle)),
        })
    }

    /// M6.781: the pictures as a title carries them: their start made anew when it cannot open one ([`crate::h264_open`]:
    /// an I picture that is no IDR picture, pictures of a group whose start was cut off, or a first one shown after the
    /// sound has begun). `None` when it cannot be made.
    fn opened(mut self, format: BdVideoFormat, progress: &mut dyn FnMut(f32)) -> Option<Self> {
        let times: Vec<(i64, i64)> = self.units.iter().map(|unit| (unit.pts, unit.dts)).collect();
        let file = std::cell::RefCell::new(fs::File::open(&self.path).ok()?);
        let read = |unit: usize| self.read(&mut *file.try_borrow_mut().ok()?, unit).ok();
        let opened = crate::h264_open::start(&times, format, &read)?;
        if opened.made.is_empty() && opened.replaced == 0 {
            return Some(self);
        }
        let mut units = self.units.get(opened.replaced..)?.to_vec();
        let mut samples = self.samples.get(opened.replaced..)?.to_vec();
        if let Some(shift) = &opened.shift {
            let first = opened.replaced;
            let until =
                crate::h264_open::count_from_start(shift, first, &mut units, progress, &read)?;
            for place in samples.iter_mut().take(until.checked_sub(first)?) {
                place.counted = true;
            }
        }
        self.samples = (0..opened.made.len())
            .map(Place::made)
            .chain(samples)
            .collect();
        let (made, starts): (Vec<Vec<u8>>, Vec<AccessUnit>) = opened.made.into_iter().unzip();
        self.units = starts.into_iter().chain(units).collect();
        self.made = made;
        self.shift = opened.shift;
        self.lay_out();
        Some(self)
    }

    /// Puts the units one after another in the stream they make.
    fn lay_out(&mut self) {
        let mut offset = 0u64;
        for unit in &mut self.units {
            unit.offset = offset;
            offset = offset.saturating_add(u64::from(unit.len));
        }
    }

    /// M6.788: the pictures of a file that starts in the middle of a group of pictures (those shown before 0 are hidden),
    /// as a title of `rate` carries them: its own from the first group on of which nothing is hidden, which starts as a
    /// trimmed clip does ([`Part::open`]); those before it are encoded, as the others they refer to have no place to be
    /// shown. `None` when there is no such group near the start.
    fn opened_at_a_group(&self, rate: (u32, u32), progress: &mut dyn FnMut(f32)) -> Option<Self> {
        let file = std::cell::RefCell::new(fs::File::open(&self.path).ok()?);
        let read = |unit: usize| self.read(&mut *file.try_borrow_mut().ok()?, unit).ok();
        let latest = i64::from(MOST_ENCODED).checked_mul(90_000)?;
        let mut opened = |first: usize| {
            let start = self.units.get(first)?.pts;
            let own = self.units.iter().enumerate().skip(first);
            let (indices, units): (Vec<usize>, Vec<AccessUnit>) = own
                .filter(|(_, unit)| unit.pts >= start)
                .map(|(index, unit)| (index, unit.clone()))
                .unzip();
            let mut part = Part {
                indices,
                units,
                made: Vec::new(),
                counted: None,
            };
            part.open(&self.units, progress, &read, &|_| Some(None))?;
            let frames = crate::h264_cut::frame_of(start, rate)?;
            Some((u32::try_from(frames).ok()?, part))
        };
        let (frames, part) = self
            .units
            .iter()
            .enumerate()
            .filter(|(_, unit)| unit.pts >= 0)
            .take_while(|(_, unit)| unit.pts <= latest)
            .filter(|(unit, _)| read(*unit).is_some_and(|bytes| h264_sps::opens_a_gop(&bytes)))
            .take(GROUPS_TRIED)
            .find_map(|(unit, _)| opened(unit))?;
        let mut samples = self.keep(part);
        samples.units.first_mut()?.keyframe = true;
        samples.lay_out();
        samples.encoded = frames;
        Some(samples)
    }
}

/// Reads through the pictures of `path`, opened by `open` (`None` when a Blu-ray title of `format` cannot carry
/// them), and keeps where each is and the access unit it becomes in `cache_dir`. `None` when the file does not
/// fit; that the pictures themselves did not is remembered in the cache, so the file is not read through again.
pub(crate) fn demux_pictures(
    path: &Path,
    cache_dir: &Path,
    format: BdVideoFormat,
    open: &mut dyn FnMut() -> Option<Box<dyn Pictures>>,
    progress: &mut dyn FnMut(f32),
) -> Result<Option<H264Samples>, DvdError> {
    fs::create_dir_all(cache_dir).map_err(|err| crate::io_error(cache_dir, err))?;
    let key = format!("{}-{}", audio_cache_key(path)?, format.key());
    let index_path = crate::cache::file(cache_dir, &format!("{key}.passthrough.src"));
    // What a file that was read and found unfit leaves, so it is not read through again ("4": M6.788 takes more).
    let refused = crate::cache::file(cache_dir, &format!("{key}.passthrough.no4"));
    if let Some(known) = H264Samples::load(&index_path, path) {
        return Ok(Some(known));
    }
    if refused.is_file() {
        return Ok(None);
    }
    let Some(mut source) = open() else {
        return Ok(None);
    };

    let unsupported =
        |what: String| DvdError::Unsupported(format!("demux {}: {what}", path.display()));
    let mut scan = || -> Result<Option<H264Samples>, DvdError> {
        // Each picture's place in the file, its unit's length, its time and whether it is a key frame.
        let mut pictures: Vec<(Place, u32, i64, bool)> = Vec::new();
        // M6.778: how the picture before was coded, in a stream whose frames may be coded as two fields.
        let sps = source.config().sps.filter(|sps| !sps.frame_mbs_only);
        let mut before: Option<h264_sps::PictureCoding> = None;
        let mut reported = 0u64;
        let total = source.bytes().max(1);
        while let Some(picture) = source.next().map_err(unsupported)? {
            let keyframe = picture.keyframe && is_key(&picture.data, source.config());
            let Some(bytes) = annex_b(&picture.data, source.config(), keyframe) else {
                return Ok(None);
            };
            let too_large = |_| unsupported("a picture is too large".to_string());
            let len = u32::try_from(picture.data.len()).map_err(too_large)?;
            let coding = sps
                .as_ref()
                .and_then(|sps| h264_sps::picture_coding(&bytes, sps));
            let is_second = matches!((before, coding), (Some(first), Some(now)) if now.is_second_field_after(first));
            before = coding.filter(|_| !is_second);
            if is_second && let Some((place, unit_len, ..)) = pictures.last_mut() {
                // The second field of the frame whose first one the sample before holds.
                let Some(bytes) = annex_b(&picture.data, source.config(), false) else {
                    return Ok(None);
                };
                place.second = (picture.offset, len);
                let second = u32::try_from(bytes.len()).map_err(too_large)?;
                *unit_len = unit_len.saturating_add(second);
                continue;
            }
            let unit_len = u32::try_from(bytes.len()).map_err(too_large)?;
            if pictures.len() >= MAX_PICTURES {
                return Ok(None);
            }
            let place = Place {
                first: (picture.offset, len),
                second: (0, 0),
                counted: false,
            };
            pictures.push((place, unit_len, picture.time_ns, keyframe));
            if picture.offset.abs_diff(reported) >= 64 << 20 {
                reported = picture.offset;
                progress((picture.offset as f64 / total as f64).min(1.0) as f32);
            }
        }
        // Their frame numbers, from the first one shown on.
        let origin = pictures
            .iter()
            .map(|picture| picture.2)
            .min()
            .unwrap_or_default();
        let frames: Option<Vec<i64>> = pictures
            .iter()
            .map(|picture| frame_of_ns(picture.2.checked_sub(origin)?, format.rate))
            .collect();
        let Some(frames) = frames else {
            return Ok(None);
        };
        // M6.778: with frames coded as fields, the count of samples does not say whether all of them are there.
        let in_fields = pictures.iter().any(|picture| picture.0.second.1 > 0);
        let shown = frames.iter().max().map_or(0.0, |last| *last as f64 + 1.0);
        if in_fields && shown - frames.len() as f64 > shown * crate::demux::BD_RATE_TOLERANCE {
            return Ok(None);
        }
        let late = source.late(origin);
        let Some(times) = times(&frames, late.frames, format.rate) else {
            return Ok(None);
        };
        let mut offset = 0u64;
        let mut units = Vec::with_capacity(pictures.len());
        for (&(_, len, _, keyframe), (pts, dts)) in pictures.iter().zip(times) {
            units.push(AccessUnit {
                offset,
                len,
                pts,
                dts,
                keyframe,
            });
            offset += u64::from(len);
        }
        let config = source.config();
        let samples = H264Samples {
            path: path.to_path_buf(),
            length_size: config.length_size,
            parameter_sets: config.parameter_sets.clone(),
            samples: pictures.iter().map(|picture| picture.0).collect(),
            units,
            made: Vec::new(),
            shift: None,
            encoded: 0,
            middle: Tick(late.beside.saturating_add(half_a_frame(format.rate))),
        };
        let opened = if late.frames < 0 {
            samples.opened_at_a_group(format.rate, progress)
        } else {
            samples.opened(format, progress)
        };
        let Some(mut samples) = opened else {
            return Ok(None);
        };
        samples.mark_open_gops(progress);
        Ok(Some(samples))
    };
    let Some(samples) = scan()? else {
        fs::write(&refused, b"no").map_err(|err| crate::io_error(&refused, err))?;
        return Ok(None);
    };
    let part = crate::cache::file(cache_dir, &format!("{key}.{}.src.part", part_number()));
    if let Err(err) = samples.store(&part) {
        fs::remove_file(&part).unwrap_or(());
        return Err(crate::io_error(&part, err));
    }
    fs::rename(&part, &index_path).map_err(|err| crate::io_error(&part, err))?;
    // The copy of the video an earlier version kept here is not read any more.
    for old in ["h264", "idx", "ok"] {
        fs::remove_file(crate::cache::file(
            cache_dir,
            &format!("{key}.passthrough.{old}"),
        ))
        .unwrap_or(());
    }
    progress(1.0);
    Ok(Some(samples))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// M6.737: a track of 24 frames a second (41,666,667 ns a frame) is not a 23.976 format's (41,708,333 ns), nor
    /// the reverse; each is its own.
    #[test]
    fn a_frame_duration_a_tenth_of_a_percent_off_is_another_rate() {
        assert!(!duration_is_rate(41_666_667, (24000, 1001)));
        assert!(!duration_is_rate(41_708_333, (24, 1)));
        assert!(!duration_is_rate(33_333_333, (30000, 1001)));
        assert!(duration_is_rate(41_708_333, (24000, 1001)));
        assert!(duration_is_rate(41_666_667, (24, 1)));
        assert!(duration_is_rate(33_366_667, (30000, 1001)));
        assert!(duration_is_rate(40_000_000, (25, 1)));
    }

    #[test]
    fn decode_times_follow_the_display_order_less_the_reorder_delay() {
        // I P B B P B B in decode order.
        let frames = [0, 3, 1, 2, 6, 4, 5];
        let times = times(&frames, 0, (30_000, 1001));
        let expected: Vec<(i64, i64)> = [(0, -1), (3, 0), (1, 1), (2, 2), (6, 3), (4, 4), (5, 5)]
            .iter()
            .map(|&(pts, dts)| (pts * 3003, dts * 3003))
            .collect();
        assert_eq!(times, Some(expected));
    }

    #[test]
    fn no_reordering_decodes_each_picture_when_it_is_shown() {
        assert_eq!(
            times(&[10, 11, 12], 0, (25, 1)),
            Some(vec![(0, 0), (3600, 3600), (7200, 7200)])
        );
    }

    #[test]
    fn a_repeated_frame_is_refused() {
        assert_eq!(times(&[0, 1, 1], 0, (25, 1)), None);
        assert_eq!(times(&[], 0, (25, 1)), None);
    }

    /// M6.778: a camcorder's IDR picture is shown after the two B pictures that follow it.
    #[test]
    fn the_first_picture_may_be_shown_later() {
        let expected: Vec<(i64, i64)> = [(2, -1), (0, 0), (1, 1), (5, 2), (3, 3), (4, 4)]
            .iter()
            .map(|&(pts, dts)| (pts * 3600, dts * 3600))
            .collect();
        assert_eq!(times(&[4, 2, 3, 7, 5, 6], 0, (25, 1)), Some(expected));
        // M6.781: and the first one shown five frames after the sound has begun.
        assert_eq!(
            times(&[4, 2, 3], 5, (25, 1)),
            Some(vec![(25_200, 14_400), (18_000, 18_000), (21_600, 21_600)])
        );
    }

    #[test]
    fn millisecond_times_land_on_their_frames() {
        let rate = (30_000, 1001);
        for (ns, frame) in [
            (0, 0),
            (33_000_000, 1),
            (67_000_000, 2),
            (1_001_000_000, 30),
        ] {
            assert_eq!(frame_of_ns(ns, rate), Some(frame));
        }
    }

    fn sample(nals: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        for nal in nals {
            out.extend_from_slice(&u32::try_from(nal.len()).unwrap_or(0).to_be_bytes());
            out.extend_from_slice(nal);
        }
        out
    }

    fn types(annex_b: &[u8]) -> Vec<u8> {
        annex_b
            .array_windows()
            .filter(|&&[a, b, c, _]| [a, b, c] == [0, 0, 1])
            .map(|&[_, _, _, nal]| nal & 0x1F)
            .collect()
    }

    fn test_config() -> Config {
        Config {
            length_size: 4,
            parameter_sets: vec![0, 0, 0, 1, 0x67, 100, 0, 41, 0, 0, 0, 1, 0x68, 0xEE],
            sps: None,
        }
    }

    #[test]
    fn a_bare_key_frame_gets_a_delimiter_and_the_parameter_sets() {
        let out = annex_b(&sample(&[&[0x65, 0x88, 1]]), &test_config(), true);
        assert_eq!(out.as_deref().map(types), Some(vec![9, 7, 8, 5]));
    }

    /// M6.781: an MP4 without a table of its key frames calls every sample one.
    #[test]
    fn a_key_frame_starts_with_an_i_slice_or_says_it_is_one() {
        let key = |nals: &[&[u8]]| is_key(&sample(nals), &test_config());
        assert!(key(&[&[9, 0xF0], &[0x65, 0x88, 1]]));
        // An I slice (all of the picture's, or this one), a P slice and a B slice.
        assert!(key(&[&[0x61, 0x88]]));
        assert!(key(&[&[0x61, 0xB1]]));
        assert!(!key(&[&[0x61, 0x9A]]));
        assert!(!key(&[&[9, 0xF0], &[0x01, 0x9E]]));
        // A P slice of a picture with a recovery point.
        assert!(key(&[&[6, 6, 1, 0x84, 0x80], &[0x61, 0x9A]]));
        assert!(!key(&[]));
    }

    #[test]
    fn a_delimited_sample_with_its_own_sets_is_kept() {
        let input = sample(&[&[9, 0xF0], &[0x67, 1], &[0x68, 2], &[6, 1], &[0x65, 0x88]]);
        let out = annex_b(&input, &test_config(), true);
        assert_eq!(out.as_deref().map(types), Some(vec![9, 7, 8, 6, 5]));
    }

    #[test]
    fn the_second_field_of_a_sample_gets_its_own_delimiter() {
        // Two field pictures (each a first slice and a second), the second led by an SEI.
        let input = sample(&[
            &[9, 0xF0],
            &[0x41, 0x9A],
            &[0x41, 0x1A],
            &[6, 1],
            &[0x41, 0x9A],
            &[0x41, 0x1A],
        ]);
        let out = annex_b(&input, &test_config(), false);
        assert_eq!(out.as_deref().map(types), Some(vec![9, 1, 1, 9, 6, 1, 1]));
    }

    /// Pictures stay in their file: the index says where, and each is read back as the unit it was measured as.
    #[test]
    fn pictures_are_indexed_and_read_from_their_file() {
        struct Two(Config, Vec<Picture>);
        impl Pictures for Two {
            fn config(&self) -> &Config {
                &self.0
            }
            fn bytes(&self) -> u64 {
                100
            }
            fn late(&self, _: i64) -> Late {
                Late::default()
            }
            fn next(&mut self) -> Result<Option<Picture>, String> {
                Ok((!self.1.is_empty()).then(|| self.1.remove(0)))
            }
        }
        let dir = std::env::temp_dir().join(format!("disccraft-samples-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let cache = dir.join("cache");
        // A file with two samples in it, among other bytes: an IDR slice, then a P slice with its own delimiter.
        let (idr, p) = (
            sample(&[&[0x65, 0x88, 1]]),
            sample(&[&[9, 0xF0], &[0x41, 0x9A]]),
        );
        let mut file = vec![0xEE; 10];
        file.extend_from_slice(&idr);
        file.extend_from_slice(&[0xEE; 5]);
        file.extend_from_slice(&p);
        let video = dir.join("video.bin");
        fs::write(&video, &file).unwrap();
        let format = BdVideoFormat {
            width: 1920,
            height: 1080,
            rate: (24, 1),
            interlaced: false,
        };
        let picture = |data: &Vec<u8>, offset, frame: i64, keyframe| Picture {
            data: data.clone(),
            keyframe,
            time_ns: frame * 1_000_000_000 / 24,
            offset,
        };
        let pictures = || vec![picture(&idr, 10, 0, true), picture(&p, 22, 1, false)];
        let mut opens = 0;
        let mut open = || {
            opens += 1;
            Some(Box::new(Two(test_config(), pictures())) as Box<dyn Pictures>)
        };
        let made = demux_pictures(&video, &cache, format, &mut open, &mut |_| ())
            .unwrap()
            .unwrap();
        // Asked again, the index is read: the file is not gone through a second time.
        let again = demux_pictures(&video, &cache, format, &mut open, &mut |_| ())
            .unwrap()
            .unwrap();
        assert_eq!(opens, 1);
        assert_eq!(made, again);
        assert_eq!(made.units().len(), 2);
        let mut opened = fs::File::open(made.path()).unwrap();
        let first = made.read(&mut opened, 0).unwrap();
        let second = made.read(&mut opened, 1).unwrap();
        assert_eq!(types(&first), [9, 7, 8, 5]);
        assert_eq!(types(&second), [9, 1]);
        assert_eq!(made.units()[1].offset, first.len() as u64);
        assert_eq!(made.units()[1].pts, 3750);
        assert!(made.read(&mut opened, 2).is_err());
        // The file changed under the index: the unit is not what was measured.
        let mut other = file.clone();
        other[10 + 3] = 9; // the length of the first NAL
        fs::write(&video, &other).unwrap();
        let mut opened = fs::File::open(made.path()).unwrap();
        assert!(made.read(&mut opened, 0).is_err());
        // An index cut short is not one.
        let index = fs::read_dir(&cache)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| path.extension().is_some_and(|ext| ext == "src"))
            .unwrap();
        let bytes = fs::read(&index).unwrap();
        fs::write(&index, &bytes[..bytes.len() - 1]).unwrap();
        assert!(H264Samples::load(&index, &video).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_length_past_the_end_is_refused() {
        assert!(annex_b(&[0, 0, 0, 9, 0x65], &test_config(), true).is_none());
        assert!(annex_b(&[0, 0], &test_config(), true).is_none());
    }

    #[test]
    fn reads_a_configuration_record() {
        let avcc = [
            1, 100, 0, 41, 0xFF, 0xE1, 0, 2, 0x67, 100, 1, 0, 2, 0x68, 0xEE,
        ];
        let config = config(&avcc);
        assert_eq!(config.as_ref().map(|config| config.length_size), Some(4));
        assert_eq!(
            config.map(|config| config.parameter_sets),
            Some(vec![0, 0, 0, 1, 0x67, 100, 0, 0, 0, 1, 0x68, 0xEE])
        );
        for len in 0..avcc.len() {
            let _ = super::config(&avcc[..len]);
        }
    }
}
