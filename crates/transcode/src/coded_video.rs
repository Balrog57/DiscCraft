//! M12.55: a video file's coded pictures as Annex B access units with their presentation times, for the HD transcode
//! on the graphics card ([`crate::hd`]): H.264 or HEVC from an MP4 / QuickTime file or a Matroska file, read by
//! craft-media; M12.59: or from a transport stream (`.m2ts`, `.mts`, `.ts`: a Blu-ray's, a camcorder's, a recorder's),
//! whose pictures are Annex B already, each in its PES packet, the parameter sets among them. The track's configuration record (`avcC` / `hvcC`, ISO/IEC 14496-15, as craft-media parses it) gives
//! the length of each NAL unit's size field and the parameter sets; each sample's length-prefixed NAL units are put
//! behind start codes, the parameter sets before the first. M12.56: a track turned or flipped by its matrix (a phone
//! held upright: the other paths show it turned) is not read here; M12.57: a turned one is, with its turn
//! ([`CodedVideo::turn`]), a mirrored one still not.

use std::fs;
use std::path::Path;

use craft_media::ReadSeekSource;
use craft_media::isobmff::{self, AvcConfig, CodecConfig, HevcConfig, Mp4File};
use craft_media::matroska::{self, Codec, Demuxer, OpenOptions};
use craft_media::mpegts;

/// The most parameter-set bytes taken from a configuration record.
const MAX_PARAMETER_SETS: usize = 64 * 1024;
/// The largest picture taken (a 4K intra picture at a high rate is a few megabytes).
const MAX_PICTURE: usize = 64 << 20;
/// 100 ns units in a second.
const UNITS_PER_SECOND: i128 = 10_000_000;
/// A transport stream's clock (90 kHz) and its wrap (33 bits).
const TS_CLOCK: i128 = 90_000;
const TS_WRAP: i64 = 1 << 33;

/// The coding of a [`CodedVideo`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CodedCodec {
    H264,
    Hevc,
}

/// Where the pictures come from.
enum Container {
    Mp4 {
        source: ReadSeekSource<fs::File>,
        file: Box<Mp4File>,
        track: usize,
        timescale: i128,
        /// The media time of the file's start.
        origin: i64,
        next: usize,
    },
    Mkv {
        demuxer: Box<Demuxer<ReadSeekSource<fs::File>>>,
        track: usize,
        /// The time of the file's start, nanoseconds (unknown: the first picture's).
        origin: Option<i64>,
    },
    Ts {
        source: ReadSeekSource<fs::File>,
        file: std::sync::Arc<mpegts::File>,
        stream: usize,
        /// The 90 kHz time of the first shown picture.
        origin: i64,
        /// The last time read (a unit without one shows after it).
        last: i64,
        next: usize,
    },
}

/// A video track's pictures, one access unit at a time ([`CodedVideo::next`]).
pub(crate) struct CodedVideo {
    pub(crate) codec: CodedCodec,
    /// How the pictures are turned to be shown: a, b, c, d of the track's matrix (each -1, 0 or 1), which takes a
    /// coded sample (x, y) to (a x + c y, b x + d y); `[1, 0, 0, 1]` not turned.
    pub(crate) turn: [i32; 4],
    container: Container,
    /// Bytes of each NAL unit's size field.
    length_size: usize,
    /// The parameter sets (Annex B), sent before the first picture.
    parameter_sets: Option<Vec<u8>>,
}

/// The parameter sets of a list of NAL units, as Annex B.
fn annex_b_sets<'a>(nals: impl Iterator<Item = &'a Vec<u8>>) -> Option<Vec<u8>> {
    let mut sets = Vec::new();
    for nal in nals {
        if sets.len().saturating_add(nal.len()) > MAX_PARAMETER_SETS {
            return None;
        }
        sets.extend_from_slice(&[0, 0, 0, 1]);
        sets.extend_from_slice(nal);
    }
    Some(sets)
}

pub(crate) fn avc_sets(avc: &AvcConfig) -> Option<(usize, Vec<u8>)> {
    Some((
        usize::from(avc.length_size),
        annex_b_sets(avc.sps.iter().chain(&avc.pps))?,
    ))
}

fn hevc_sets(hevc: &HevcConfig) -> Option<(usize, Vec<u8>)> {
    Some((
        usize::from(hevc.length_size),
        annex_b_sets(hevc.arrays.iter().flat_map(|array| array.nalus.iter()))?,
    ))
}

/// Not turned.
const UPRIGHT: [i32; 4] = [1, 0, 0, 1];

/// How a track header's matrix (ISO/IEC 14496-12 `tkhd`: a, b, u, c, d, v, x, y, w, a to d in 16.16 fixed point) turns
/// the pictures: its a, b, c, d as -1, 0 or 1 when it turns them a quarter, a half or three quarters, or not at all
/// (where it puts them aside); `None` for a mirror, a scale or any other matrix.
fn turn_of(matrix: &[i32; 9]) -> Option<[i32; 4]> {
    let [a, b, _, c, d, ..] = *matrix;
    let one = |value: i32| match value {
        0x0001_0000 => Some(1),
        0 => Some(0),
        -0x0001_0000 => Some(-1),
        _ => None,
    };
    let turn = [one(a)?, one(b)?, one(c)?, one(d)?];
    [UPRIGHT, [0, 1, -1, 0], [-1, 0, 0, -1], [0, -1, 1, 0]]
        .contains(&turn)
        .then_some(turn)
}

/// `sample`'s length-prefixed NAL units behind start codes; `None` when a size runs past the end.
pub(crate) fn annex_b(sample: &[u8], length_size: usize, sets: Option<Vec<u8>>) -> Option<Vec<u8>> {
    if !(1..=4).contains(&length_size) || sample.len() > MAX_PICTURE {
        return None;
    }
    let mut out = sets.unwrap_or_default();
    out.reserve(sample.len().saturating_add(16));
    let mut at = 0usize;
    while at < sample.len() {
        let size = sample
            .get(at..at.checked_add(length_size)?)?
            .iter()
            .fold(0usize, |size, byte| size << 8 | usize::from(*byte));
        at = at.checked_add(length_size)?;
        let nal = sample.get(at..at.checked_add(size)?)?;
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(nal);
        at = at.checked_add(size)?;
    }
    Some(out)
}

/// Puts the NAL units of `head`, the start of a sample, behind start codes after `out`; the last is as far as it goes.
pub(crate) fn annex_b_head(head: &[u8], length_size: usize, out: &mut Vec<u8>) {
    let mut rest = head;
    while let Some((prefix, behind)) = rest.split_at_checked(length_size.max(1)) {
        let size = prefix
            .iter()
            .fold(0usize, |size, byte| size << 8 | usize::from(*byte));
        let (nal, next) = behind.split_at(size.min(behind.len()));
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(nal);
        rest = next;
    }
}

impl CodedVideo {
    /// The first video track of `path` when it is H.264 or HEVC in an MP4 / QuickTime or Matroska file (no media is
    /// read yet).
    pub(crate) fn open(path: &Path) -> Option<Self> {
        // M6.732: a file cut short is decoded by the media reader, which ends it at the cut.
        if crate::cut_short::is_cut_short(path) {
            return None;
        }
        Self::open_mp4(path)
            .or_else(|| Self::open_mkv(path))
            .or_else(|| Self::open_ts(path))
    }

    /// M12.59: the first H.264 or HEVC stream of the transport stream `path` (its index as the media cache keeps it).
    fn open_ts(path: &Path) -> Option<Self> {
        // M6.776: what a recording joined to another starts with may need pictures that are not there: the reader on
        // the processor passes them over.
        if !crate::ts_index::joints(path).is_empty() {
            return None;
        }
        let (source, file) = crate::ts_index::open(path)?;
        let stream = file.find(mpegts::Kind::Video, |codec| {
            matches!(codec, mpegts::Codec::H264 | mpegts::Codec::Hevc)
        })?;
        let info = file.streams.get(stream)?;
        let codec = match info.codec {
            mpegts::Codec::H264 => CodedCodec::H264,
            mpegts::Codec::Hevc => CodedCodec::Hevc,
            _ => return None,
        };
        let origin = crate::leading::units_start_90k(&info.units)?;
        Some(Self {
            codec,
            turn: UPRIGHT,
            container: Container::Ts {
                source,
                file,
                stream,
                origin,
                last: origin,
                next: 0,
            },
            length_size: 0,
            parameter_sets: None,
        })
    }

    fn open_mp4(path: &Path) -> Option<Self> {
        let source = ReadSeekSource::new(fs::File::open(path).ok()?).ok()?;
        let file = isobmff::open(&source).ok()?;
        let track = file.track_of_kind(isobmff::TrackKind::Video)?;
        let info = file.tracks.get(track)?;
        let turn = turn_of(&info.matrix)?;
        // One description for every sample.
        let [entry] = info.entries.as_slice() else {
            return None;
        };
        let (codec, (length_size, sets)) = match &entry.codec {
            CodecConfig::Avc(avc) => (CodedCodec::H264, avc_sets(avc)?),
            CodecConfig::Hevc(hevc) => (CodedCodec::Hevc, hevc_sets(hevc)?),
            _ => return None,
        };
        // The track plays from its first picture: no edit that cuts into it.
        if info
            .edits
            .iter()
            .filter(|edit| edit.media_time >= 0)
            .count()
            > 1
        {
            return None;
        }
        // M6.779: pictures that start after the sound keep their distance from it, and those the edit hides come
        // before 0.
        let origin = crate::file_start::origin_of_mp4(&file, track)?;
        let timescale = i128::from(info.timescale);
        if timescale == 0 {
            return None;
        }
        Some(Self {
            codec,
            turn,
            container: Container::Mp4 {
                source,
                file: Box::new(file),
                track,
                timescale,
                origin,
                next: 0,
            },
            length_size,
            parameter_sets: Some(sets),
        })
    }

    fn open_mkv(path: &Path) -> Option<Self> {
        let source = ReadSeekSource::new(fs::File::open(path).ok()?).ok()?;
        let options = OpenOptions {
            index: false,
            verify_crc: false,
            index_limit: None,
        };
        let demuxer = Demuxer::with_options(source, options).ok()?;
        let track = demuxer.file().track_of_kind(matroska::TrackKind::Video)?;
        let info = demuxer.tracks().get(track)?;
        // Compressed or encrypted frames are not read.
        if !info.encodings.is_empty() {
            return None;
        }
        let (codec, (length_size, sets)) = match &info.codec {
            Codec::Avc { avcc } => (CodedCodec::H264, avc_sets(&AvcConfig::parse(avcc).ok()?)?),
            Codec::Hevc { hvcc } => (CodedCodec::Hevc, hevc_sets(&HevcConfig::parse(hvcc).ok()?)?),
            _ => return None,
        };
        // M6.959: mirrored by it: not here.
        if info
            .video
            .as_ref()
            .is_some_and(|video| crate::turned::mirror_in(video).is_some())
        {
            return None;
        }
        // M6.847: turned by its projection, counter-clockwise.
        let turn = match info.video.as_ref().map_or(0, crate::turned::quarters_of) {
            1 => [0, -1, 1, 0],
            2 => [-1, 0, 0, -1],
            3 => [0, 1, -1, 0],
            _ => UPRIGHT,
        };
        // M6.779: the file's start, not its first picture's time: its sound may start before it, and an AVCHD
        // recording's first picture has two B pictures shown before it.
        let origin = fs::File::open(path)
            .ok()
            .and_then(|mut file| crate::mkv_probe::first_block_ns(&mut file, demuxer.file(), track))
            .and_then(|start| i64::try_from(start).ok());
        Some(Self {
            codec,
            turn,
            container: Container::Mkv {
                demuxer: Box::new(demuxer),
                track,
                origin,
            },
            length_size,
            parameter_sets: Some(sets),
        })
    }

    /// The next picture in decoding order: its access unit (Annex B) and when it is shown, 100 ns from the file's
    /// start (a transport stream's is its first shown picture); `None` at the end.
    ///
    /// # Errors
    ///
    /// When the file cannot be read or a picture is malformed.
    pub(crate) fn next(&mut self) -> Result<Option<(Vec<u8>, i64)>, String> {
        let (data, time) = match &mut self.container {
            Container::Mp4 {
                source,
                file,
                track,
                timescale,
                origin,
                next,
            } => {
                let Some(sample) = file
                    .tracks
                    .get(*track)
                    .and_then(|info| info.samples.get(*next))
                else {
                    return Ok(None);
                };
                let pts = sample.pts;
                let data = file
                    .read_sample(source, *track, *next)
                    .map_err(|error| error.to_string())?;
                *next += 1;
                let time = (i128::from(pts) - i128::from(*origin)) * UNITS_PER_SECOND / *timescale;
                (data, time)
            }
            Container::Mkv {
                demuxer,
                track,
                origin,
            } => loop {
                let Some(packet) = demuxer.next_packet().map_err(|error| error.to_string())? else {
                    return Ok(None);
                };
                if packet.track != *track {
                    continue;
                }
                let first = *origin.get_or_insert(packet.pts_ns);
                break (
                    packet.data,
                    (i128::from(packet.pts_ns) - i128::from(first)) / 100,
                );
            },
            Container::Ts {
                source,
                file,
                stream,
                origin,
                last,
                next,
            } => {
                let Some(unit) = file
                    .streams
                    .get(*stream)
                    .and_then(|info| info.units.get(*next))
                else {
                    return Ok(None);
                };
                let pts = unit.pts.map_or(*last, |pts| unwrapped(pts, *origin));
                *last = pts;
                let data = file
                    .read_unit(source, *stream, *next)
                    .map_err(|error| error.to_string())?;
                *next += 1;
                if data.len() > MAX_PICTURE {
                    return Err("a picture too large".to_string());
                }
                let time = (i128::from(pts) - i128::from(*origin)) * UNITS_PER_SECOND / TS_CLOCK;
                let time = i64::try_from(time)
                    .map_err(|_| "a picture's time is out of range".to_string())?;
                // Annex B already, the parameter sets among the units.
                return Ok(Some((data, time)));
            }
        };
        let time =
            i64::try_from(time).map_err(|_| "a picture's time is out of range".to_string())?;
        let unit = annex_b(&data, self.length_size, self.parameter_sets.take())
            .ok_or_else(|| "a malformed picture".to_string())?;
        Ok(Some((unit, time)))
    }
}

/// A 90 kHz time as it goes on after `origin`: one that wrapped past 2^33 counts on from there.
fn unwrapped(pts: i64, origin: i64) -> i64 {
    if pts < origin && origin - pts > TS_WRAP / 2 {
        pts.saturating_add(TS_WRAP)
    } else {
        pts
    }
}

#[cfg(test)]
mod tests {
    use super::{TS_WRAP, annex_b, turn_of, unwrapped};

    /// M12.59: a transport stream's time that wrapped past 2^33 goes on after the first one.
    #[test]
    fn a_wrapped_clock_goes_on() {
        assert_eq!(unwrapped(900, 0), 900);
        assert_eq!(unwrapped(100, TS_WRAP - 900), TS_WRAP + 100);
        // Shown before the first picture (a B picture): not a wrap.
        assert_eq!(unwrapped(1000, 4000), 1000);
    }

    #[test]
    fn a_tracks_matrix_says_how_it_is_turned() {
        let (one, w) = (0x0001_0000, 0x4000_0000);
        assert_eq!(
            turn_of(&[one, 0, 0, 0, one, 0, 0, 0, w]),
            Some([1, 0, 0, 1])
        );
        // Turned a quarter (a phone held upright), either way, moved back into view.
        assert_eq!(
            turn_of(&[0, one, 0, -one, 0, 0, 1080 << 16, 0, w]),
            Some([0, 1, -1, 0])
        );
        assert_eq!(
            turn_of(&[0, -one, 0, one, 0, 0, 0, 1920 << 16, w]),
            Some([0, -1, 1, 0])
        );
        assert_eq!(
            turn_of(&[-one, 0, 0, 0, -one, 0, 0, 0, w]),
            Some([-1, 0, 0, -1])
        );
        // Mirrored, or scaled: not read.
        assert_eq!(turn_of(&[-one, 0, 0, 0, one, 0, 0, 0, w]), None);
        assert_eq!(turn_of(&[2 * one, 0, 0, 0, 2 * one, 0, 0, 0, w]), None);
    }

    #[test]
    fn a_samples_nal_units_go_behind_start_codes() {
        // Two NAL units with 4-byte sizes, the parameter sets before them.
        let sample = [0, 0, 0, 2, 0x65, 0x88, 0, 0, 0, 1, 0x06];
        let out = annex_b(&sample, 4, Some(vec![0, 0, 0, 1, 0x67])).unwrap();
        assert_eq!(
            out,
            [0, 0, 0, 1, 0x67, 0, 0, 0, 1, 0x65, 0x88, 0, 0, 0, 1, 0x06]
        );
        // 2-byte sizes.
        assert_eq!(annex_b(&[0, 1, 0x41], 2, None).unwrap(), [0, 0, 0, 1, 0x41]);
        // A size that runs past the end.
        assert!(annex_b(&[0, 0, 0, 9, 0x65], 4, None).is_none());
        assert!(annex_b(&[0, 1, 0x41], 0, None).is_none());
    }
}
