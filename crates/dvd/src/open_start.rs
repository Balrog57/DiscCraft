//! M6.771: MPEG-2 video cut out of a longer recording at an open GOP (an HDV camcorder's capture, a recorder's file)
//! goes on the disc as it is, like any other that fits it. The B pictures before its first I picture cannot be decoded
//! (they refer to a picture that was cut off) and a disc's title starts with a closed GOP, so its start, a fraction of
//! a second, is made anew ([`disccraft_mpeg2venc::close_start`]: those pictures repeat the I picture) and written over
//! the same bytes; the rest is the recording's own.
//!
//! M6.780: so does one cut anywhere (a tuner's recording, a file split by its size), which starts in the middle of a
//! group of pictures: [`new_start`] has the first I picture shown in place of the pictures before it
//! ([`disccraft_mpeg2venc::hold_start`]).
//!
//! M6.783: and so does each of the recordings joined end to end in one file ([`recordings`]).

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use crate::DvdError;
use craft_media::ReadSeekSource;
use craft_media::mpegts::{File, Unit};

/// The most of a stream's video read for its first pictures: an I picture, the B pictures shown before it and the
/// start of the next one, at any rate a disc carries.
pub(crate) const START_BYTES: u64 = 8 << 20;
/// The pictures read of a stream for the same.
const START_UNITS: usize = 18;

/// The new first bytes of the MPEG-2 video whose first bytes are `head`, when its first GOP is an open one that can be
/// closed; `None` when it is not (or is closed already). `whole` says that `head` is all of it.
pub(crate) fn closed(head: &[u8], whole: bool) -> Option<Vec<u8>> {
    disccraft_mpeg2venc::close_start(head, whole)
        .filter(|start| !start.is_empty() && disccraft_psmux::es::starts_whole(start))
}

/// The first bytes of the video of `path`, an elementary stream or a program stream.
fn video_head(path: &Path) -> Option<Vec<u8>> {
    let mut file = fs::File::open(path).ok()?;
    let mut first = [0_u8; 16];
    let known = file.read(&mut first).ok()?;
    let _ = file.seek(SeekFrom::Start(0)).ok()?;
    let mut head = Vec::new();
    if disccraft_psmux::demux::is_program_stream(first.get(..known)?) {
        let mut file = std::io::BufReader::with_capacity(1 << 20, file);
        let _ = disccraft_psmux::demux::demux(&mut file, Some(&mut head), None, Some(START_BYTES))
            .ok()?;
    } else {
        let _ = file.take(START_BYTES).read_to_end(&mut head).ok()?;
    }
    Some(head)
}

/// [`closed`] of the video of `path` (an elementary or a program stream).
pub(crate) fn closed_start(path: &Path) -> Option<Vec<u8>> {
    closed(&video_head(path)?, false)
}

/// Whether the video of `path` (an elementary or a program stream) starts with an open GOP that is closed when it goes
/// on the disc. Remembered while the file stays as it is.
pub(crate) fn is_closed_for_disc(path: &Path) -> bool {
    /// The most answers kept.
    const KEPT: usize = 10_000;
    type Key = (PathBuf, u64, Option<std::time::SystemTime>);
    static KNOWN: LazyLock<Mutex<HashMap<Key, bool>>> = LazyLock::new(Mutex::default);

    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    let key = (path.to_path_buf(), metadata.len(), metadata.modified().ok());
    if let Some(known) = KNOWN.lock().ok().and_then(|known| known.get(&key).copied()) {
        return known;
    }
    let found = closed_start(path).is_some();
    if let Ok(mut known) = KNOWN.lock() {
        if known.len() >= KEPT {
            known.clear();
        }
        let _ = known.insert(key, found);
    }
    found
}

/// Whether the MPEG-2 video of `path` (an elementary or a program stream), whose first bytes are `head`, starts as a
/// title does: with a closed GOP, or with an open one that is closed for the disc.
pub(crate) fn starts_a_title(path: &Path, head: &[u8]) -> bool {
    disccraft_psmux::es::starts_whole(head) || is_closed_for_disc(path)
}

/// Closes the first GOP of the elementary stream `es`, a file in the cache, when it is an open one that can be.
pub(crate) fn close_in_place(es: &Path) -> Result<(), DvdError> {
    let Some(start) = closed_start(es) else {
        return Ok(());
    };
    let error = |error: std::io::Error| crate::io_error(es, error);
    let mut file = fs::OpenOptions::new().write(true).open(es).map_err(error)?;
    file.write_all(&start).map_err(error)?;
    file.flush().map_err(error)
}

/// The elementary stream `path`, whose first GOP is closed for the disc ([`is_closed_for_disc`]), copied to
/// `cache_dir` with it closed (once: a finished copy is used again).
pub(crate) fn closed_copy(path: &Path, cache_dir: &Path) -> Result<PathBuf, DvdError> {
    let key = crate::prepare::audio_cache_key(path)?;
    let out = crate::cache::file(cache_dir, &format!("{key}.closed.m2v"));
    let marker = crate::cache::file(cache_dir, &format!("{key}.closed.ok"));
    if marker.is_file() && out.is_file() {
        return Ok(out);
    }
    fs::create_dir_all(cache_dir).map_err(|error| crate::io_error(cache_dir, error))?;
    let number = crate::prepare::part_number();
    let part = crate::cache::file(cache_dir, &format!("{key}.closed.{number}.part"));
    let copied = fs::copy(path, &part)
        .map_err(|error| crate::io_error(path, error))
        .and_then(|_| close_in_place(&part));
    if let Err(error) = copied {
        let _ = fs::remove_file(&part);
        return Err(error);
    }
    fs::rename(&part, &out).map_err(|error| crate::io_error(&part, error))?;
    fs::write(&marker, b"ok").map_err(|error| crate::io_error(&marker, error))?;
    Ok(out)
}

/// A picture made anew for the start of a stream, in decoding order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MadePicture {
    /// Its bytes, with the headers before it.
    pub(crate) bytes: Vec<u8>,
    /// When it is shown and decoded (90 kHz, on the file's clock).
    pub(crate) pts: i64,
    pub(crate) dts: i64,
    /// Whether it is the I picture that starts a group of pictures.
    pub(crate) key: bool,
    /// Its number in the order those of its group are shown in, for one that is held ([`crate::on_time`]).
    pub(crate) number: Option<u16>,
}

impl MadePicture {
    /// The bytes it has, or may have: what is only worked out for a held picture has a black one ([`crate::on_time`]).
    pub(crate) fn most_bytes(&self) -> u64 {
        let is_still = self.key && self.number.is_some();
        let least = if is_still {
            crate::on_time::MOST_OF_A_STILL
        } else {
            0
        };
        u64::try_from(self.bytes.len().max(least)).unwrap_or(u64::MAX)
    }
}

/// One of the recordings joined end to end in an MPEG-2 stream (M6.776), or the only one, as it goes on the disc.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Recording {
    /// Its first pictures made anew; none for one that starts with a closed group.
    pub(crate) made: Vec<MadePicture>,
    /// The units of the stream after those, up to the next recording.
    pub(crate) own: Range<usize>,
}

/// How far into a stream its first whole group of pictures is looked for, in units: more than three seconds at the
/// fastest rate, coded as fields.
const MOST_CUT_OFF: usize = 400;
/// The most pictures of a group (a stream that says no more than one group's start is not a disc's).
const MOST_OF_A_GROUP: usize = 120;

/// The recordings in stream `index` of `file` (MPEG-2 video in a program or transport stream) on the disc: the first one,
/// and one from each of the units `joints` on. `None` when one of them cannot start there.
pub(crate) fn recordings(
    source: &ReadSeekSource<fs::File>,
    file: &File,
    index: usize,
    joints: &[usize],
) -> Option<Vec<Recording>> {
    let mut starts = vec![0];
    starts.extend_from_slice(joints);
    starts.push(file.streams.get(index)?.units.len());
    starts
        .array_windows::<2>()
        .map(|&[from, until]| new_start(source, file, index, from..until))
        .collect()
}

/// The start of the recording in the units `recording` of stream `index` of `file`: as it is when its first group of
/// pictures is a closed one, closed when it is an open one (M6.771), and M6.780: when it starts in the middle of a
/// group, its first whole group's I picture shown in place of the pictures before that group, which refer to ones that
/// were cut off. `None` when it cannot start a title.
fn new_start(
    source: &ReadSeekSource<fs::File>,
    file: &File,
    index: usize,
    recording: Range<usize>,
) -> Option<Recording> {
    let units = file.streams.get(index)?.units.get(recording.clone())?;
    let starts_a_gop = |unit: &Unit| unit.key && unit.picture.is_some_and(|picture| picture.gop);
    let first = units.first()?;
    if starts_a_gop(first) {
        if first.picture?.closed_gop {
            return Some(Recording {
                made: Vec::new(),
                own: recording,
            });
        }
        let made = closed_units(source, file, index, recording.clone())?;
        // Shown in the order they are decoded.
        let units = units.get(..made.len())?;
        let mut shown: Vec<i64> = units.iter().filter_map(|unit| unit.pts).collect();
        shown.sort_unstable();
        let made: Vec<MadePicture> = made
            .into_iter()
            .zip(units)
            .enumerate()
            .map(|(at, (bytes, unit))| {
                // Without a time of its own (a DVD's program stream stamps most pictures, not all) a picture only
                // keeps its place.
                let pts = unit.pts.or_else(|| shown.first().copied())?;
                Some(MadePicture {
                    bytes,
                    pts: shown.get(at).copied().unwrap_or(pts),
                    // A B picture is decoded when it is shown; the others say when.
                    dts: unit.dts.unwrap_or(pts).min(pts),
                    key: unit.key,
                    number: None,
                })
            })
            .collect::<Option<_>>()?;
        return Some(Recording {
            own: recording.start.checked_add(made.len())?..recording.end,
            made,
        });
    }
    held_units(source, file, index, recording)
}

/// [`new_start`] of a recording that starts in the middle of a group of pictures.
fn held_units(
    source: &ReadSeekSource<fs::File>,
    file: &File,
    index: usize,
    recording: Range<usize>,
) -> Option<Recording> {
    let units = file.streams.get(index)?.units.get(recording.clone())?;
    let starts_a_gop = |unit: &Unit| unit.picture.is_some_and(|picture| picture.gop);
    let first = units.iter().take(MOST_CUT_OFF).position(starts_a_gop)?;
    // An I picture before it could be shown: such a stream (without group headers at its start) is converted.
    if first == 0 || units.get(..first)?.iter().any(|unit| unit.key) {
        return None;
    }
    let group = units.get(first..)?;
    let count = group
        .iter()
        .skip(1)
        .take(MOST_OF_A_GROUP)
        .position(starts_a_gop)
        .map_or(group.len(), |at| at.saturating_add(1));
    if count > MOST_OF_A_GROUP {
        return None;
    }
    // One more: the picture that ends those shown before the I picture, when the group has no other.
    let read: Vec<Vec<u8>> = recording
        .clone()
        .skip(first)
        .take(count.saturating_add(1))
        .map(|unit| disccraft_transcode::read_unit(source, file, index, unit).ok())
        .collect::<Option<_>>()?;
    let frame = frame_90k(read.first()?)?;
    // The pictures of the group that its I picture is shown in place of, and when the first of them was.
    let own = group.get(..count)?;
    let leading = usize::from(own.first()?.picture?.temporal_reference);
    // (A DVD's program stream stamps most pictures, not all.)
    let start = own
        .iter()
        .take(leading.saturating_add(1))
        .filter_map(|unit| {
            let number = i64::from(unit.picture?.temporal_reference);
            unit.pts?.checked_sub(number.checked_mul(frame)?)
        })
        .min()?;
    let missing = start.checked_sub(disccraft_transcode::units_start_90k(units)?)?;
    if missing < 0 {
        return None;
    }
    let held = usize::try_from(missing.checked_add(frame / 2)?.checked_div(frame)?).ok()?;
    // A title's group of pictures is at most 36 fields long (30 at 25 frames a second).
    let longest = usize::try_from(54_100_i64.checked_div(frame)?).ok()?;
    let bytes: Vec<&[u8]> = read.iter().map(Vec::as_slice).collect();
    let pictures = disccraft_mpeg2venc::hold_start(&bytes, count, held, longest)?;
    let made = pictures
        .into_iter()
        .enumerate()
        .map(|(at, picture)| {
            let (pts, dts) = match at.checked_sub(held) {
                Some(number) if number > leading => {
                    let unit = own.get(number)?;
                    let pts = unit.pts.unwrap_or(start);
                    (pts, unit.dts.unwrap_or(pts).min(pts))
                }
                // The I picture and those that repeat it, one after the other.
                _ => {
                    let number = i64::try_from(at)
                        .ok()?
                        .checked_sub(i64::try_from(held).ok()?)?;
                    let pts = start.checked_add(number.checked_mul(frame)?)?;
                    (pts, pts.checked_sub(frame)?)
                }
            };
            Some(MadePicture {
                bytes: picture.data,
                pts,
                dts,
                key: picture.starts_gop,
                number: None,
            })
        })
        .collect::<Option<_>>()?;
    let replaced = first.checked_add(count)?;
    Some(Recording {
        made,
        own: recording.start.checked_add(replaced)?..recording.end,
    })
}

/// The length of a frame (90 kHz, to the nearest tick) of the MPEG-2 stream whose first unit is `head` (ISO/IEC 13818-2
/// table 6-4).
fn frame_90k(head: &[u8]) -> Option<i64> {
    let sequence = head.windows(4).position(|code| code == [0, 0, 1, 0xB3])?;
    Some(match head.get(sequence.checked_add(7)?)? & 0x0F {
        1 => 3754,
        2 => 3750,
        3 => 3600,
        4 => 3003,
        5 => 3000,
        6 => 1800,
        7 => 1502,
        8 => 1500,
        _ => return None,
    })
}

/// The new first ones of the units `recording` of stream `index` of `file` (MPEG-2 video in a program or transport
/// stream), when the first GOP there is an open one that can be closed: as many and as long as they were.
fn closed_units(
    source: &ReadSeekSource<fs::File>,
    file: &File,
    index: usize,
    recording: Range<usize>,
) -> Option<Vec<Vec<u8>>> {
    let units: Vec<Vec<u8>> = recording
        .take(START_UNITS)
        .map(|unit| disccraft_transcode::read_unit(source, file, index, unit).ok())
        .collect::<Option<_>>()?;
    overlaid(closed(&units.concat(), false)?, units)
}

/// The first of `units` with `start` written over their first bytes: those it reaches.
fn overlaid(start: Vec<u8>, units: Vec<Vec<u8>>) -> Option<Vec<Vec<u8>>> {
    let mut rest = start.as_slice();
    let mut made = Vec::new();
    for mut unit in units {
        if rest.is_empty() {
            break;
        }
        let (here, after) = rest.split_at(rest.len().min(unit.len()));
        unit.get_mut(..here.len())?.copy_from_slice(here);
        made.push(unit);
        rest = after;
    }
    rest.is_empty().then_some(made)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::{close_in_place, closed_copy, is_closed_for_disc, overlaid, starts_a_title};
    use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, Format, GopStart};
    use disccraft_mpeg2venc::{Frame420, Standard};
    use disccraft_psmux::es::{parse_cut_video_reader, parse_video, starts_whole};

    /// An NTSC stream of 30 pictures with two B pictures, its second GOP (from the fifteenth on) an open one: whole,
    /// and from that GOP on.
    fn streams() -> (Vec<u8>, Vec<u8>) {
        let mut encoder = Encoder::new(EncoderConfig {
            standard: Standard::Ntsc,
            gop_size: 15,
            bitrate: 5_000_000,
            max_bitrate: 8_000_000,
            wide: false,
            format: Format::Sd,
            pulldown: false,
        })
        .unwrap();
        encoder.set_b_frames(2);
        encoder.set_open_gops(true);
        let mut pictures = Vec::new();
        for index in 0..30_usize {
            let start = match index {
                0 => GopStart::Closed,
                15 => GopStart::Open,
                _ => GopStart::Continue,
            };
            let y = (0..720 * 480)
                .map(|at| (40 + (at / 5 + index * 3 + (at / 720) * 7) % 150) as u8)
                .collect();
            let frame = Frame420 {
                width: 720,
                height: 480,
                y,
                cb: vec![120; 360 * 240],
                cr: vec![130; 360 * 240],
            };
            pictures.extend(encoder.push(&frame, start).unwrap());
        }
        pictures.extend(encoder.flush().unwrap());
        let second = (1..pictures.len())
            .find(|&at| pictures[at].gop_start)
            .unwrap();
        let bytes = |range: &[disccraft_mpeg2venc::encoder::CodedPicture]| -> Vec<u8> {
            range
                .iter()
                .flat_map(|picture| picture.data.clone())
                .collect()
        };
        (bytes(&pictures), bytes(&pictures[second..]))
    }

    #[test]
    fn a_stream_cut_at_an_open_gop_is_closed_for_the_disc() {
        let dir = disccraft_test_support::TempDir::new("open-start").unwrap();
        let (whole, cut) = streams();
        let (whole_path, cut_path) = (dir.join("whole.m2v"), dir.join("cut.m2v"));
        std::fs::write(&whole_path, &whole).unwrap();
        std::fs::write(&cut_path, &cut).unwrap();
        assert!(starts_whole(&whole) && !starts_whole(&cut));
        assert!(!is_closed_for_disc(&whole_path) && is_closed_for_disc(&cut_path));
        assert!(starts_a_title(&whole_path, &whole) && starts_a_title(&cut_path, &cut));

        let copy = closed_copy(&cut_path, &dir.join("cache")).unwrap();
        assert_eq!(closed_copy(&cut_path, &dir.join("cache")).unwrap(), copy);
        let made = std::fs::read(&copy).unwrap();
        assert_eq!(made.len(), cut.len());
        let before = parse_cut_video_reader(&cut[..], 0).unwrap();
        let after = parse_video(&made, 0).unwrap();
        let places = |stream: &disccraft_psmux::es::VideoStream| -> Vec<(usize, usize)> {
            stream
                .pictures
                .iter()
                .map(|picture| (picture.offset, picture.len))
                .collect()
        };
        assert_eq!(places(&before), places(&after));
        // All but the first three pictures is the recording's own.
        let third = after.pictures[3].offset;
        assert!(made[third..] == cut[third..]);
        // The source itself is as it was, and a stream that starts whole stays as it is.
        assert!(std::fs::read(&cut_path).unwrap() == cut);
        close_in_place(&whole_path).unwrap();
        assert!(std::fs::read(&whole_path).unwrap() == whole);
        assert!(!is_closed_for_disc(&dir.join("none.m2v")));
    }

    /// M6.990: a clip cut in two at an open GOP, the two side by side, is the recording's own bytes again: nothing at the cut
    /// is closed, and no picture is repeated there.
    #[test]
    fn a_clip_cut_in_two_is_joined_as_it_was() {
        use disccraft_project::{ClipTrim, Project, VideoStandard};
        let dir = disccraft_test_support::TempDir::new("cut-in-two").unwrap();
        let (whole, _) = streams();
        let path = dir.join("whole.m2v");
        std::fs::write(&path, &whole).unwrap();
        let cut = crate::prepare::read_through(&path).unwrap().starts[1];
        let cut = u32::try_from(cut).unwrap();
        let mut project = Project::default();
        project.settings.standard = VideoStandard::Ntsc;
        let asset = project.add_asset(&path).unwrap();
        let id = project.add_timeline(asset, None).unwrap();
        let join = project.settings.frame_rate().tick_of(i64::from(cut));
        let _ = project.append_timeline_video(id, asset, join).unwrap();
        let mut joined = |trims: [(u32, Option<u32>); 2]| {
            let trims = trims.map(|(start, end)| ClipTrim { start, end });
            project.timeline_mut(id).unwrap().video_trims = trims.to_vec();
            let budget = crate::prepare::budget(&project).unwrap();
            let timeline = project.timeline(id).unwrap();
            let cache = dir.join("cache");
            let made =
                crate::prepare::prepare_title(&project, timeline, &cache, &budget, &mut |_, _| {})
                    .unwrap();
            std::fs::read(made.video_path).unwrap()
        };
        assert!(joined([(0, Some(cut)), (cut, None)]) == whole);
        // The other way round, its second group starts the title: closed.
        let turned = joined([(cut, None), (0, Some(cut))]);
        assert!(turned != whole && starts_whole(&turned));
    }

    #[test]
    fn the_new_start_goes_over_the_units_it_reaches() {
        let units = || vec![vec![1_u8, 1, 1], vec![2, 2], vec![3, 3]];
        assert_eq!(
            overlaid(vec![9, 9, 9, 9], units()),
            Some(vec![vec![9, 9, 9], vec![9, 2]])
        );
        assert_eq!(overlaid(vec![9; 8], units()), None);
    }
}
