//! M6.573: an HD Blu-ray clip's encode as the build keeps it in its transcode cache, opened as a video source so that
//! the Project Preview shows the disc's picture. The cache holds it as an elementary stream (`hd-*.h264`: H.264, or
//! HEVC for an Ultra HD disc) with its access units listed in the index beside it (`hd-*.idx`, as
//! [`crate::hd::read_h264_index`] reads it: each unit's place in the stream, its 90 kHz times and whether a picture
//! can be decoded from it on). The media reader has no reader for a bare stream (M6.572), so the units are read here
//! by the index and decoded with craft-video's track decoder: from the key unit at or before the picture asked for,
//! and, for the picture after it (playback), on from where the decoder is.
//!
//! M6.580: an MPEG-2 video elementary stream (`.m2v`) is opened here too. The media reader read such a file whole into
//! memory (a tester's 5 GB title took 5 GB in the Project Preview); here its pictures are listed by DiscCraft's own
//! stream parser, reading the file a chunk at a time ([`disccraft_psmux::es::parse_video_reader`]), and each is read
//! when it is decoded. The pictures are shown one frame apart in display order, as the media reader showed them (a
//! stream with repeated fields is timed by the source's pulldown timeline as before).

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use craft_media::{CodecId, CodecParams};
use craft_video::TrackDecoder;
use craft_video::frame::{ColorFamily, Samples, VideoFrame as Decoded};
use filmcraft_color::{ColorInfo, Matrix, Primaries, Range, Transfer};
use filmcraft_frame::{AudioBuffer, Chroma, PixelData, VideoFrame};
use filmcraft_media::reader::{SharedReader, read_range};
use filmcraft_media::{
    FrameRequest, MediaError, MediaInfo, MediaKind, MediaSource, VideoStreamInfo,
};
use filmcraft_time::{FrameRate, Tick};

use crate::hd::{AccessUnit, read_h264_index};
use crate::{TICKS_PER_SECOND, TranscodeError};

/// Media ticks in one 90 kHz unit.
const TICKS_PER_90K: i64 = TICKS_PER_SECOND / 90_000;

/// The largest access unit read (an HD picture is a few megabytes at most; a larger length is a damaged index).
const MAX_UNIT_BYTES: u32 = 64 << 20;

/// The codec of an elementary stream that starts with `head`, by its first NAL unit's header after an Annex B start
/// code: H.264 (ITU-T H.264 7.3.1 and Table 7-1: an access unit delimiter, a sequence parameter set, SEI or an IDR
/// slice) or HEVC (ITU-T H.265 7.3.1.2 and Table 7-1: a delimiter, a parameter set or prefix SEI, in layer 0). `None`
/// for anything else (an MPEG-2 stream's start code, a container).
fn codec_of(head: &[u8]) -> Option<CodecId> {
    let rest = head
        .strip_prefix(&[0, 0, 0, 1])
        .or_else(|| head.strip_prefix(&[0, 0, 1]))?;
    let (&first, &second) = (rest.first()?, rest.get(1)?);
    if first & 0x80 != 0 {
        return None;
    }
    // HEVC's two-byte header: the type in bits 1 to 6, layer 0, a temporal id (plus 1) that is not 0. H.264's types
    // that the same byte would be (0, 2, 4, 6 with a reference, 14, 16, 19) do not start a High profile stream.
    if first & 0x01 == 0 && matches!(first >> 1, 32..=35 | 39) && (1..=7).contains(&second) {
        return Some(CodecId::Hevc);
    }
    matches!(first & 0x1f, 5 | 6 | 7 | 9).then_some(CodecId::H264)
}

/// Opens `path` when it is an elementary stream with the build's index beside it (`<name>.idx`); `Ok(None)` when it is
/// not one (the other readers try it).
pub(crate) fn open(
    name: &str,
    path: &Path,
    reader: &SharedReader,
    head: &[u8],
) -> Result<Option<Arc<dyn MediaSource>>, TranscodeError> {
    if head.starts_with(&MPEG2_SEQUENCE_HEADER) {
        return open_mpeg2(name, path, reader).map(Some);
    }
    let Some(codec) = codec_of(head) else {
        return Ok(None);
    };
    let index = path.with_extension("idx");
    if !index.is_file() {
        return Ok(None);
    }
    let units = read_h264_index(&index)?;
    let source = EsSource::new(name, reader.clone(), units, codec)?;
    Ok(Some(Arc::new(source)))
}

/// The start of an MPEG-2 (or MPEG-1) video elementary stream: its sequence header's start code (ISO/IEC 13818-2
/// 6.2.2.1).
const MPEG2_SEQUENCE_HEADER: [u8; 4] = [0, 0, 1, 0xb3];

/// 90 kHz units a frame of MPEG-2 frame rate code `code` (ISO/IEC 13818-2 Table 6-4), 0 when it is not one.
fn mpeg2_frame_step(code: u8) -> i64 {
    match code {
        1 => 3754,
        2 => 3750,
        3 => 3600,
        4 => 3003,
        5 => 3000,
        6 => 1800,
        7 => 1501,
        8 => 1500,
        _ => 0,
    }
}

/// An MPEG-2 video elementary stream, its pictures listed by reading it a chunk at a time and shown one frame apart in
/// display order (M6.580).
fn open_mpeg2(
    name: &str,
    path: &Path,
    reader: &SharedReader,
) -> Result<Arc<dyn MediaSource>, TranscodeError> {
    let file = std::fs::File::open(path)
        .map_err(|error| TranscodeError::Decode(format!("{}: {error}", path.display())))?;
    let stream = disccraft_psmux::es::parse_video_reader(std::io::BufReader::new(file), 0)
        .map_err(|error| TranscodeError::Decode(format!("{name}: {error}")))?;
    let units = mpeg2_units(&stream)?;
    let source = EsSource::new(name, reader.clone(), units, CodecId::Mpeg2Video)?;
    Ok(Arc::new(source))
}

/// The access units of a parsed MPEG-2 stream in decode order, each picture timed by its place in display order (one
/// frame of the sequence's rate apart); an I picture is a key unit. M6.707: the B pictures right after the first I
/// picture of a GOP that is not closed and whose broken_link is set cannot be decoded (ITU-T H.262 6.3.8: the
/// reference before them is not the one they were coded against, as after an edit), so they are left out and the
/// picture before them shows on, as a player discards them; before, they were decoded from the wrong reference.
fn mpeg2_units(
    stream: &disccraft_psmux::es::VideoStream,
) -> Result<Vec<AccessUnit>, TranscodeError> {
    let step = match mpeg2_frame_step(stream.sequence.frame_rate_code) {
        0 => 3600,
        step => step,
    };
    // Display order from the parser's times (which count repeated fields), then one frame apart.
    let mut order: Vec<(i64, usize)> = stream
        .pictures
        .iter()
        .enumerate()
        .map(|(at, picture)| (picture.pts, at))
        .collect();
    order.sort_unstable();
    let mut shown_at = vec![0_i64; stream.pictures.len()];
    for (rank, (_, at)) in order.iter().enumerate() {
        if let Some(slot) = shown_at.get_mut(*at) {
            *slot = i64::try_from(rank).unwrap_or(i64::MAX).saturating_mul(step);
        }
    }
    let undecodable = undecodable_leading_pictures(&stream.pictures);
    stream
        .pictures
        .iter()
        .zip(shown_at)
        .enumerate()
        .filter(|(at, _)| !undecodable.get(*at).copied().unwrap_or(false))
        .map(|(at, (picture, pts))| {
            let len = u32::try_from(picture.len)
                .ok()
                .filter(|len| *len <= MAX_UNIT_BYTES)
                .ok_or_else(|| {
                    TranscodeError::Decode(format!(
                        "picture {at} is too large ({} bytes)",
                        picture.len
                    ))
                })?;
            Ok(AccessUnit {
                offset: u64::try_from(picture.offset).unwrap_or(u64::MAX),
                len,
                pts,
                // Decode order is the stream's: a step a picture.
                dts: i64::try_from(at).unwrap_or(i64::MAX).saturating_mul(step),
                keyframe: picture.kind == disccraft_psmux::es::PictureType::I,
            })
        })
        .collect()
}

/// For each picture (decode order), whether it is a B picture right after the first I picture of a GOP with
/// broken_link set that is not closed: those before the next I or P picture.
fn undecodable_leading_pictures(pictures: &[disccraft_psmux::es::Picture]) -> Vec<bool> {
    use disccraft_psmux::es::PictureType;
    let mut leading = false;
    pictures
        .iter()
        .map(|picture| match picture.kind {
            PictureType::I => {
                leading = picture.gop_start && picture.broken_link && !picture.closed_gop;
                false
            }
            PictureType::P => {
                leading = false;
                false
            }
            PictureType::B => leading,
        })
        .collect()
}

/// An elementary stream and its index.
struct EsSource {
    info: MediaInfo,
    reader: SharedReader,
    codec: CodecId,
    /// The access units in decode order.
    units: Vec<AccessUnit>,
    /// The pictures in presentation order: each one's time (90 kHz) and its unit.
    shown: Vec<(i64, usize)>,
    /// The units a picture can be decoded from on, in decode order.
    keys: Vec<usize>,
    /// Where the decoder is.
    state: Mutex<Option<Decoding>>,
}

/// A decoder part of the way through the stream.
struct Decoding {
    decoder: TrackDecoder,
    /// The next unit to give it.
    next: usize,
    /// Whether the end of the stream was given (no more frames come).
    flushed: bool,
    /// Pictures it returned that were not asked for yet, in presentation order.
    ready: VecDeque<Decoded>,
    /// The last picture handed out: its time (90 kHz) and the picture.
    last: Option<(i64, Arc<VideoFrame>)>,
}

/// The common frame rates, as the disc's pictures are timed (90 kHz units a frame from `num / den`).
const RATES: [(i64, i64); 8] = [
    (24_000, 1001),
    (24, 1),
    (25, 1),
    (30_000, 1001),
    (30, 1),
    (50, 1),
    (60_000, 1001),
    (60, 1),
];

/// The frame rate of pictures `step` 90 kHz units apart: the common rate nearest to it.
fn rate_of(step: i64) -> FrameRate {
    let (num, den) = RATES
        .into_iter()
        .min_by_key(|&(num, den)| (90_000 * den / num - step).abs())
        .unwrap_or((30_000, 1001));
    FrameRate { num, den }
}

impl EsSource {
    fn new(
        name: &str,
        reader: SharedReader,
        units: Vec<AccessUnit>,
        codec: CodecId,
    ) -> Result<Self, TranscodeError> {
        if units.is_empty() {
            return Err(TranscodeError::Decode(format!(
                "{name}: the index lists no pictures"
            )));
        }
        let length = reader.len();
        if units.iter().any(|unit| {
            unit.len > MAX_UNIT_BYTES
                || unit
                    .offset
                    .checked_add(u64::from(unit.len))
                    .is_none_or(|end| end > length)
        }) {
            return Err(TranscodeError::Decode(format!(
                "{name}: the index does not fit the stream"
            )));
        }
        let mut shown: Vec<(i64, usize)> = units
            .iter()
            .enumerate()
            .map(|(at, unit)| (unit.pts, at))
            .collect();
        shown.sort_unstable();
        let keys: Vec<usize> = units
            .iter()
            .enumerate()
            .filter_map(|(at, unit)| unit.keyframe.then_some(at))
            .collect();
        if keys.is_empty() {
            return Err(TranscodeError::Decode(format!(
                "{name}: the stream has no key pictures"
            )));
        }
        // The most common distance between two pictures is one frame.
        let mut steps: Vec<i64> = shown
            .windows(2)
            .filter_map(|pair| match pair {
                [(a, _), (b, _)] => b.checked_sub(*a).filter(|step| *step > 0),
                _ => None,
            })
            .collect();
        steps.sort_unstable();
        let step = steps.get(steps.len() / 2).copied().unwrap_or(3003);
        let rate = rate_of(step);
        let first = shown.first().map_or(0, |(pts, _)| *pts);
        let last = shown.last().map_or(0, |(pts, _)| *pts);
        let span = last.saturating_sub(first).saturating_add(step);
        let probe = Self::first_picture(&reader, &units, &keys, codec)?;
        let info = MediaInfo {
            name: name.to_owned(),
            kind: MediaKind::Movie,
            duration: Tick(span.saturating_mul(TICKS_PER_90K)),
            video: Some(VideoStreamInfo {
                width: probe.width(),
                height: probe.height(),
                frame_rate: rate,
                par: par_of(&probe),
                codec: match codec {
                    CodecId::Hevc => "HEVC".to_owned(),
                    CodecId::Mpeg2Video => "MPEG-2".to_owned(),
                    _ => "H.264".to_owned(),
                },
                pixel_format: if probe.bit_depth() > 8 {
                    "yuv420p10le".to_owned()
                } else {
                    "yuv420p".to_owned()
                },
                color: color_of(&probe),
                has_alpha: false,
                bitrate: None,
                hdr: None,
                color_assumed: None,
            }),
            audio_streams: Vec::new(),
            container: "elementary stream".to_owned(),
            start_timecode: None,
            file_size: Some(length),
        };
        Ok(Self {
            info,
            reader,
            codec,
            units,
            shown,
            keys,
            state: Mutex::new(None),
        })
    }

    /// The first picture of the stream (its size and colours).
    fn first_picture(
        reader: &SharedReader,
        units: &[AccessUnit],
        keys: &[usize],
        codec: CodecId,
    ) -> Result<Decoded, TranscodeError> {
        let decode = |error: craft_video::VideoError| TranscodeError::Decode(error.to_string());
        let mut decoder = TrackDecoder::new(&CodecParams::new(codec)).map_err(decode)?;
        let from = keys.first().copied().unwrap_or(0);
        for unit in units.iter().skip(from) {
            let data = read_unit(reader, unit)
                .map_err(|error| TranscodeError::Decode(error.to_string()))?;
            if let Some(frame) = decoder
                .decode(&data, unit.pts)
                .map_err(decode)?
                .into_iter()
                .next()
            {
                return Ok(frame);
            }
        }
        decoder
            .flush()
            .map_err(decode)?
            .into_iter()
            .next()
            .ok_or_else(|| TranscodeError::Decode("the stream gave no picture".to_owned()))
    }

    /// The time (90 kHz) of the picture showing at media time `time`, and its unit.
    fn showing(&self, time: Tick) -> (i64, usize) {
        let first = self.shown.first().map_or(0, |(pts, _)| *pts);
        let at = first.saturating_add(time.0 / TICKS_PER_90K);
        let index = self
            .shown
            .partition_point(|(pts, _)| *pts <= at)
            .saturating_sub(1);
        self.shown.get(index).copied().unwrap_or((first, 0))
    }

    /// The key unit to decode from for the picture at `pts` in unit `unit`: the last key unit before it in decode
    /// order that is not shown after it (a picture shown before its key unit needs the one before).
    fn key_for(&self, pts: i64, unit: usize) -> usize {
        let mut index = self
            .keys
            .partition_point(|key| *key <= unit)
            .saturating_sub(1);
        while index > 0
            && self
                .keys
                .get(index)
                .and_then(|key| self.units.get(*key))
                .is_some_and(|key| key.pts > pts)
        {
            index -= 1;
        }
        self.keys.get(index).copied().unwrap_or(0)
    }

    /// A decoder at key unit `key`.
    fn start(&self, key: usize) -> Result<Decoding, MediaError> {
        let decoder = TrackDecoder::new(&CodecParams::new(self.codec))
            .map_err(|error| MediaError::Decode(error.to_string()))?;
        Ok(Decoding {
            decoder,
            next: key,
            flushed: false,
            ready: VecDeque::new(),
            last: None,
        })
    }
}

/// Reads one access unit.
fn read_unit(reader: &SharedReader, unit: &AccessUnit) -> std::io::Result<Vec<u8>> {
    read_range(&**reader, unit.offset, unit.len as usize)
}

/// A picture's pixel aspect ratio (square when the stream does not say).
fn par_of(frame: &Decoded) -> (u32, u32) {
    frame
        .sar
        .filter(|(num, den)| *num > 0 && *den > 0)
        .unwrap_or((1, 1))
}

/// A picture's colours, from its stream's code points; where it does not say, by its size as the media reader takes
/// them (M6.580): BT.601 for SD (625 lines' primaries up to 576 lines, 525 lines' up to 480), BT.709 for HD.
fn color_of(frame: &Decoded) -> ColorInfo {
    let tags = frame.color;
    let height = frame.height();
    let sd = height <= 576;
    ColorInfo {
        matrix: Matrix::from_code(tags.matrix).unwrap_or(if sd {
            Matrix::Bt601
        } else {
            Matrix::Bt709
        }),
        transfer: Transfer::from_code(tags.transfer).unwrap_or(Transfer::Bt709),
        primaries: match tags.primaries {
            1 => Primaries::Bt709,
            5 => Primaries::Bt601_625,
            6 | 7 => Primaries::Bt601_525,
            9 => Primaries::Bt2020,
            _ if height <= 480 => Primaries::Bt601_525,
            _ if sd => Primaries::Bt601_625,
            _ => Primaries::Bt709,
        },
        range: if tags.full_range {
            Range::Full
        } else {
            Range::Limited
        },
    }
}

/// A decoded picture as the media reader's frame, its rows packed.
fn picture(frame: &Decoded, pts: Tick) -> Result<VideoFrame, MediaError> {
    let unsupported =
        || MediaError::Unsupported("a picture that is not Y'CbCr 4:2:0, 4:2:2 or 4:4:4".to_owned());
    if frame.family() != ColorFamily::YCbCr {
        return Err(unsupported());
    }
    let sub = frame.subsampling();
    let chroma = match (sub.x, sub.y) {
        (1, 1) => Chroma::C420,
        (1, 0) => Chroma::C422,
        (0, 0) => Chroma::C444,
        _ => return Err(unsupported()),
    };
    let [luma, cb, cr] = frame.planes() else {
        return Err(unsupported());
    };
    let short = || MediaError::Decode("a plane shorter than its rows".to_owned());
    let data = if frame.bit_depth() > 8 {
        let packed = |plane: &craft_video::frame::Plane| -> Result<Arc<Vec<u16>>, MediaError> {
            let Samples::U16(samples) = plane.samples() else {
                return Err(unsupported());
            };
            let (width, stride) = (plane.width() as usize, plane.stride());
            let mut out = Vec::with_capacity(width * plane.height() as usize);
            for row in 0..plane.height() as usize {
                let start = row * stride;
                out.extend_from_slice(samples.get(start..start + width).ok_or_else(short)?);
            }
            Ok(Arc::new(out))
        };
        PixelData::Yuv16 {
            planes: [packed(luma)?, packed(cb)?, packed(cr)?],
            chroma,
            bits: u32::from(frame.bit_depth()),
            alpha: None,
        }
    } else {
        let packed = |plane: &craft_video::frame::Plane| -> Result<Arc<Vec<u8>>, MediaError> {
            let Samples::U8(samples) = plane.samples() else {
                return Err(unsupported());
            };
            let (width, stride) = (plane.width() as usize, plane.stride());
            if stride == width {
                let all = width * plane.height() as usize;
                return Ok(Arc::new(samples.get(..all).ok_or_else(short)?.to_vec()));
            }
            let mut out = Vec::with_capacity(width * plane.height() as usize);
            for row in 0..plane.height() as usize {
                let start = row * stride;
                out.extend_from_slice(samples.get(start..start + width).ok_or_else(short)?);
            }
            Ok(Arc::new(out))
        };
        PixelData::Yuv8 {
            planes: [packed(luma)?, packed(cb)?, packed(cr)?],
            chroma,
            alpha: None,
        }
    };
    Ok(VideoFrame {
        width: frame.width(),
        height: frame.height(),
        data,
        color: color_of(frame),
        par: par_of(frame),
        pts,
    })
}

impl MediaSource for EsSource {
    fn info(&self) -> &MediaInfo {
        &self.info
    }

    fn video_frame(&self, req: FrameRequest) -> Result<Arc<VideoFrame>, MediaError> {
        let (target, unit) = self.showing(req.time);
        let first = self.shown.first().map_or(0, |(pts, _)| *pts);
        let media_time = Tick(target.saturating_sub(first).saturating_mul(TICKS_PER_90K));
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((pts, frame)) = state.as_ref().and_then(|decoding| decoding.last.as_ref())
            && *pts == target
        {
            return Ok(frame.clone());
        }
        // On from where the decoder is when the picture is ahead of it in the group it decodes; from the picture's key
        // unit when it is behind, or in a later group (decoding the groups between would take longer).
        let key = self.key_for(target, unit);
        let restart = state.as_ref().is_none_or(|decoding| {
            decoding.last.as_ref().is_some_and(|(pts, _)| *pts > target) || decoding.next < key
        });
        if restart {
            *state = Some(self.start(key)?);
        }
        let Some(decoding) = state.as_mut() else {
            return Err(MediaError::NoStream("video"));
        };
        loop {
            // Pictures before the one asked for are passed by.
            while decoding
                .ready
                .front()
                .is_some_and(|frame| frame.pts.unwrap_or(i64::MIN) < target)
            {
                decoding.ready.pop_front();
            }
            if let Some(frame) = decoding.ready.pop_front() {
                // The picture, or the first after it when it did not decode.
                let pts = frame.pts.unwrap_or(target);
                let frame = Arc::new(picture(&frame, media_time)?);
                decoding.last = Some((pts, frame.clone()));
                return Ok(frame);
            }
            let decoded = match self.units.get(decoding.next) {
                Some(unit) => {
                    let data = read_unit(&self.reader, unit)
                        .map_err(|error| MediaError::Io(error.to_string()))?;
                    decoding.next += 1;
                    decoding.decoder.decode(&data, unit.pts)
                }
                None if !decoding.flushed => {
                    decoding.flushed = true;
                    decoding.decoder.flush()
                }
                // The end: the last picture there was.
                None => {
                    return decoding
                        .last
                        .as_ref()
                        .map(|(_, frame)| frame.clone())
                        .ok_or(MediaError::NoStream("video"));
                }
            }
            .map_err(|error| MediaError::Decode(error.to_string()))?;
            decoding.ready.extend(decoded);
        }
    }

    fn audio(
        &self,
        _start: i64,
        _frames: usize,
        _sample_rate: u32,
    ) -> Result<AudioBuffer, MediaError> {
        Err(MediaError::NoStream("audio"))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::{codec_of, mpeg2_units, rate_of};
    use craft_media::CodecId;
    use filmcraft_media::reader::SharedReader;
    use std::sync::Arc;

    /// M6.580: an MPEG-2 video elementary stream opened here, a picture at a time, shows what the media reader showed
    /// when it read the file whole: the same size, rate and length, and at each time the same picture with the same
    /// colours (SD PAL interlaced, NTSC progressive with B pictures, HD interlaced; ffmpeg made the streams).
    #[test]
    fn an_mpeg2_stream_shows_what_the_media_reader_showed() {
        use filmcraft_media::{FrameRequest, MediaSource};
        use filmcraft_time::Tick;
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("ffmpeg not found; skipping");
            return;
        };
        let dir = std::env::temp_dir().join(format!("disccraft-m2v-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cases: [(&str, &str, &[&str]); 3] = [
            (
                "pal.m2v",
                "testsrc2=size=720x576:rate=25:duration=3",
                &[
                    "-flags",
                    "+ildct+ilme",
                    "-vf",
                    "setfield=tff",
                    "-g",
                    "12",
                    "-bf",
                    "2",
                ],
            ),
            (
                "ntsc.m2v",
                "testsrc2=size=720x480:rate=30000/1001:duration=3",
                &["-g", "15", "-bf", "2"],
            ),
            (
                "hd.m2v",
                "testsrc2=size=1920x1080:rate=25:duration=2",
                &[
                    "-flags",
                    "+ildct+ilme",
                    "-vf",
                    "setfield=tff",
                    "-g",
                    "12",
                    "-bf",
                    "2",
                ],
            ),
        ];
        for (name, source, extra) in cases {
            let path = dir.join(name);
            let status = std::process::Command::new(&ffmpeg)
                .args([
                    "-v",
                    "error",
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                    source,
                    "-c:v",
                    "mpeg2video",
                    "-b:v",
                    "8M",
                ])
                .args(extra)
                .args(["-f", "mpeg2video"])
                .arg(&path)
                .status()
                .unwrap();
            assert!(status.success(), "{name}");
            let reader: SharedReader =
                Arc::new(filmcraft_media::reader::FileReader::open(&path).unwrap());
            let whole =
                filmcraft_codecs::mpeg::MpegSource::open_reader(name, reader.clone()).unwrap();
            let ours = super::open_mpeg2(name, &path, &reader).unwrap();
            let (a, b) = (whole.info(), ours.info());
            let (va, vb) = (a.video.as_ref().unwrap(), b.video.as_ref().unwrap());
            assert_eq!((va.width, va.height), (vb.width, vb.height), "{name}");
            assert_eq!(va.frame_rate, vb.frame_rate, "{name}");
            assert_eq!(a.duration, b.duration, "{name}");
            let step = Tick(crate::TICKS_PER_SECOND * va.frame_rate.den / va.frame_rate.num);
            // Forwards, then back (a seek), then on.
            for frame in [0_i64, 1, 2, 5, 13, 40, 3, 26, 27, 28] {
                let time = Tick(step.0 * frame);
                let x = whole.video_frame(FrameRequest::full(time)).unwrap();
                let y = ours.video_frame(FrameRequest::full(time)).unwrap();
                assert_eq!((x.width, x.height), (y.width, y.height), "{name} {frame}");
                assert_eq!(x.color, y.color, "{name} {frame}: colours");
                let planes = |data: &filmcraft_frame::PixelData| match data {
                    filmcraft_frame::PixelData::Yuv8 { planes, chroma, .. } => (
                        format!("{chroma:?}"),
                        planes
                            .iter()
                            .map(|plane| plane.as_slice().to_vec())
                            .collect::<Vec<_>>(),
                    ),
                    other => (format!("{other:?}").chars().take(40).collect(), Vec::new()),
                };
                let (pa, pb) = (planes(&x.data), planes(&y.data));
                assert_eq!(pa.0, pb.0, "{name} {frame}: chroma");
                assert!(
                    !pa.1.is_empty() && pa.1 == pb.1,
                    "{name} {frame}: the picture differs"
                );
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// M6.707: the B pictures right after the first I picture of an open GOP with broken_link set are left off the
    /// timeline (they cannot be decoded); those of an open GOP without it, of a closed GOP, and after a P picture stay.
    #[test]
    fn leading_b_pictures_after_a_broken_link_are_left_out() {
        use disccraft_psmux::es::{Picture, PictureType, SequenceInfo, VideoStream};
        // (kind, GOP start, closed, broken link, display rank)
        let list: [(PictureType, bool, bool, bool, i64); 12] = [
            (PictureType::I, true, true, false, 0),
            (PictureType::P, false, false, false, 3),
            (PictureType::B, false, false, false, 1),
            (PictureType::B, false, false, false, 2),
            // An open GOP after an edit: its two leading B pictures cannot be decoded.
            (PictureType::I, true, false, true, 6),
            (PictureType::B, false, false, false, 4),
            (PictureType::B, false, false, false, 5),
            (PictureType::P, false, false, false, 9),
            (PictureType::B, false, false, false, 7),
            (PictureType::B, false, false, false, 8),
            // An open GOP without it: its leading B picture stays.
            (PictureType::I, true, false, false, 11),
            (PictureType::B, false, false, false, 10),
        ];
        let pictures = list
            .iter()
            .enumerate()
            .map(
                |(at, &(kind, gop_start, closed_gop, broken_link, rank))| Picture {
                    offset: at * 100,
                    len: 100,
                    kind,
                    temporal_reference: 0,
                    gop_start,
                    closed_gop,
                    broken_link,
                    has_sequence_header: gop_start,
                    top_field_first: true,
                    repeat_first_field: false,
                    progressive_frame: true,
                    duration: 1_080_000,
                    pts: rank * 1_080_000,
                    dts: 0,
                },
            )
            .collect();
        let stream = VideoStream {
            sequence: SequenceInfo {
                width: 720,
                height: 576,
                aspect_code: 2,
                frame_rate_code: 3,
                bit_rate_400: 1000,
                vbv_buffer_size: 112,
                progressive_sequence: false,
                profile_level: 0x48,
            },
            pictures,
            has_sequence_end: false,
        };
        let units = mpeg2_units(&stream).unwrap();
        let offsets: Vec<u64> = units.iter().map(|unit| unit.offset).collect();
        assert_eq!(offsets, [0, 100, 200, 300, 400, 700, 800, 900, 1000, 1100]);
        // The others keep their times (25 fps: 3,600 a frame).
        let times: Vec<i64> = units.iter().map(|unit| unit.pts / 3600).collect();
        assert_eq!(times, [0, 3, 1, 2, 6, 9, 7, 8, 11, 10]);
    }

    #[test]
    fn a_streams_codec_is_its_first_units() {
        // H.264: a delimiter, a sequence parameter set.
        assert_eq!(codec_of(&[0, 0, 0, 1, 0x09, 0xf0]), Some(CodecId::H264));
        assert_eq!(codec_of(&[0, 0, 1, 0x67, 0x64]), Some(CodecId::H264));
        // HEVC: a delimiter, a video parameter set.
        assert_eq!(codec_of(&[0, 0, 0, 1, 0x46, 0x01]), Some(CodecId::Hevc));
        assert_eq!(codec_of(&[0, 0, 0, 1, 0x40, 0x01]), Some(CodecId::Hevc));
        // MPEG-2 video, a transport stream, nothing.
        assert_eq!(codec_of(&[0, 0, 1, 0xb3, 0x2d]), None);
        assert_eq!(codec_of(&[0x47, 0x40, 0x00, 0x10]), None);
        assert_eq!(codec_of(&[]), None);
    }

    #[test]
    fn the_frame_rate_is_the_common_one_nearest_to_the_step() {
        assert_eq!(rate_of(3003).num, 30_000);
        assert_eq!(rate_of(3754).num, 24_000);
        assert_eq!(rate_of(3600).num, 25);
        assert_eq!(rate_of(1501).num, 60_000);
        assert_eq!(rate_of(1800).num, 50);
    }
}
