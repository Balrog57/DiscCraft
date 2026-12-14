//! M6.781: H.264 cut out of a longer recording (a tuner's, a file split by its size) goes on a Blu-ray as it is, like any
//! other that fits it: its start, a fraction of a second whose pictures refer to ones that were cut off, is made anew
//! ([`disccraft_transcode::h264_start`]: its first whole picture is shown there), and the rest is the recording's own,
//! counted from there. M6.783: so does each of the recordings joined end to end in one file.

use std::fs;
use std::ops::Range;

use craft_media::ReadSeekSource;
use craft_media::mpegts::File;
use disccraft_transcode::CodedFrame;
use disccraft_transcode::h264_start::{NewStart, Place, Shift, Shifted};
use disccraft_transcode::hd::AccessUnit;

use crate::demux::BdVideoFormat;
use crate::demux_mkv::frame_to_90k;
use crate::h264_cut::frame_of;

/// A Blu-ray's most bits of video a second, and the bits its player's video buffer holds.
const MOST_BITS_A_SECOND: i64 = 40_000_000;
const BUFFER_BITS: i64 = 30_000_000;
/// The bits it holds of MPEG-2 (the largest buffer of Main Profile at High Level).
const MPEG2_BUFFER_BITS: i64 = 9_781_248;

/// The units of a recording, in decoding order, as its start made anew leaves them.
#[derive(Debug, Default)]
pub(crate) struct Opened {
    /// The pictures made anew, with their times, which take the place of the first `replaced` units of the stream.
    pub(crate) made: Vec<(Vec<u8>, AccessUnit)>,
    pub(crate) replaced: usize,
    /// How the units after those change, up to one that says it is the last.
    pub(crate) shift: Option<Shift>,
}

/// One of the recordings joined end to end in a stream (M6.776), or the only one, as it goes on the disc.
#[derive(Debug)]
pub(crate) struct Recording {
    /// Its first pictures made anew, with their times.
    pub(crate) made: Vec<(Vec<u8>, AccessUnit)>,
    /// The frames of the stream after those, up to the next recording.
    pub(crate) own: Range<usize>,
    /// How those change, up to one that says it is the last.
    pub(crate) shift: Option<Shift>,
}

/// The units `units` of a stream, whose headers are counted from a new start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Counted {
    pub(crate) units: Range<usize>,
    pub(crate) shift: Shift,
}

/// The unit `bytes` counted from the new start by `shift`.
pub(crate) fn counted(shift: &Shift, bytes: &[u8]) -> Option<Vec<u8>> {
    match shift.apply(bytes)? {
        Shifted::Unit(bytes) | Shifted::Last(bytes) => Some(bytes),
        Shifted::Ended => None,
    }
}

/// How many units before a joint are looked through for the last one decoded.
const BEFORE_A_JOINT: usize = 8;

/// M6.1057: how many frames the last pictures of a recording may be decoded after the first one of the next
/// ([`decoded_in_turn`]): no picture of a Blu-ray's H.264 waits for more others than its player holds.
const DECODED_LATE: i64 = 4;

/// M6.1057: gives the recording that starts at `first` of `units`, and what is before it, decode times one frame of `rate`
/// after the other. A recording whose pictures wait for fewer others to be shown than the next one's do has its last ones
/// decoded with that one's first: those, and as many before them as it takes, are decoded earlier. `None` for times that
/// cannot be.
pub(crate) fn decoded_in_turn(
    units: &mut [AccessUnit],
    first: usize,
    rate: (u32, u32),
) -> Option<()> {
    let frame = frame_to_90k(1, rate)?;
    for at in (1..=first.min(units.len().checked_sub(1)?)).rev() {
        let [before, after] = units.get_mut(at - 1..)?.first_chunk_mut::<2>()?;
        // (Times are rounded, and a file's are not always even.)
        if after.dts.checked_sub(before.dts)? > frame / 2 {
            break;
        }
        before.dts = after.dts.checked_sub(frame)?;
    }
    Some(())
}

/// How the recordings in stream `index` of the transport stream `file`, H.264 whose coded frames are `frames`, start in
/// a Blu-ray title of `format` whose time 0 is `origin`: the first one, and one at each of the units `joints`. `None`
/// when one of them cannot.
pub(crate) fn opened(
    source: &ReadSeekSource<fs::File>,
    file: &File,
    index: usize,
    frames: &[CodedFrame],
    joints: &[usize],
    origin: i64,
    format: BdVideoFormat,
) -> Option<Vec<Recording>> {
    let times: Vec<(i64, i64)> = frames
        .iter()
        .map(|frame| {
            let pts = frame.pts?.checked_sub(origin)?;
            Some((
                pts,
                frame.dts.map_or(Some(pts), |dts| dts.checked_sub(origin))?,
            ))
        })
        .collect::<Option<_>>()?;
    let mut starts = vec![0];
    for joint in joints {
        let frame = frames.partition_point(|frame| frame.unit < *joint);
        let starts_one = frames.get(frame).is_some_and(|frame| frame.unit == *joint);
        starts.push(starts_one.then_some(frame)?);
    }
    starts.push(frames.len());
    let mut recordings = Vec::with_capacity(joints.len().saturating_add(1));
    let mut before: Option<i64> = None;
    for &[from, until] in starts.array_windows::<2>() {
        let times = times.get(from..until)?;
        // When it starts: the first one with the title, another where the one before it ends.
        let units = file
            .streams
            .get(index)?
            .units
            .get(frames.get(from)?.unit..)?;
        let begins = disccraft_transcode::units_start_90k(units)?.checked_sub(origin)?;
        let own: Vec<(i64, i64)> = times
            .iter()
            .map(|(pts, dts)| Some((pts.checked_sub(begins)?, dts.checked_sub(begins)?)))
            .collect::<Option<_>>()?;
        let read =
            |unit: usize| read_frame(source, file, index, frames.get(from.checked_add(unit)?)?);
        let Opened {
            mut made,
            replaced,
            shift,
        } = start(&own, format, &read)?;
        for (_, unit) in &mut made {
            unit.pts = unit.pts.checked_add(begins)?;
            unit.dts = unit.dts.checked_add(begins)?;
        }
        // Its first picture is decoded after the last one of the recording before it, or only a little before that.
        let first = match made.first() {
            Some((_, unit)) => unit.dts,
            None => times.get(replaced)?.1,
        };
        let late = frame_to_90k(DECODED_LATE, format.rate)?;
        if before.is_some_and(|before| before >= first.saturating_add(late)) {
            return None;
        }
        before = times
            .iter()
            .rev()
            .take(BEFORE_A_JOINT)
            .map(|(_, dts)| *dts)
            .max();
        recordings.push(Recording {
            made,
            own: from.checked_add(replaced)?..until,
            shift,
        });
    }
    Some(recordings)
}

/// The bytes of `frame` of stream `index`: its access unit, or both of its fields'.
pub(crate) fn read_frame(
    source: &ReadSeekSource<fs::File>,
    file: &File,
    index: usize,
    frame: &CodedFrame,
) -> Option<Vec<u8>> {
    let mut bytes = file.read_unit(source, index, frame.unit).ok()?;
    for unit in (frame.unit..frame.unit.checked_add(frame.units)?).skip(1) {
        bytes.extend(file.read_unit(source, index, unit).ok()?);
    }
    Some(bytes)
}

/// The most frames of `rate` a picture is held at a title's start: a group of pictures lasts no more than a second.
pub(crate) fn longest_hold(rate: (u32, u32)) -> u32 {
    rate.0.div_ceil(rate.1.max(1))
}

/// How H.264 whose units have `times` (shown, decoded: 90 kHz from the title's start) and are read by `read` starts on a
/// title of `format`.
pub(crate) fn start(
    times: &[(i64, i64)],
    format: BdVideoFormat,
    read: &dyn Fn(usize) -> Option<Vec<u8>>,
) -> Option<Opened> {
    let rate = format.rate;
    let shown: Vec<i64> = times
        .iter()
        .map(|(pts, _)| frame_of(*pts, rate))
        .collect::<Option<_>>()?;
    let longest = usize::try_from(longest_hold(rate)).ok()?;
    let NewStart {
        replaced,
        made,
        shift,
    } = disccraft_transcode::h264_start::new_start(&shown, longest, read)?;
    let made: Vec<(Vec<u8>, AccessUnit)> = made
        .into_iter()
        .map(|picture| {
            let (pts, dts) = match picture.place {
                Place::Unit(unit) => *times.get(unit)?,
                Place::Held {
                    shown,
                    before,
                    unit,
                } => (
                    frame_to_90k(shown, rate)?,
                    times
                        .get(unit)?
                        .1
                        .checked_sub(frame_to_90k(before, rate)?)?,
                ),
            };
            let unit = AccessUnit {
                offset: 0,
                len: u32::try_from(picture.bytes.len()).ok()?,
                pts,
                dts,
                keyframe: picture.key,
            };
            Some((picture.bytes, unit))
        })
        .collect::<Option<_>>()?;
    in_time(
        made.iter().map(|(_, unit)| (unit.dts, unit.len)),
        BUFFER_BITS,
        MOST_BITS_A_SECOND,
    )
    .then_some(Opened {
        made,
        replaced,
        shift,
    })
}

/// Counts the units of a stream after those its new start replaced (`units`, from number `first` of it) from there by
/// `shift`: gives them the lengths they have then, marks those a player can start at, and gives the number of the first
/// that stays as it is. `read` gives a unit's bytes. `None` when one cannot be read.
pub(crate) fn count_from_start(
    shift: &Shift,
    first: usize,
    units: &mut [AccessUnit],
    progress: &mut dyn FnMut(f32),
    read: &dyn Fn(usize) -> Option<Vec<u8>>,
) -> Option<usize> {
    let total = units.len().max(1);
    for (at, unit) in units.iter_mut().enumerate() {
        let number = first.checked_add(at)?;
        let bytes = read(number)?;
        let (counted, last) = match shift.apply(&bytes)? {
            Shifted::Ended => return Some(number),
            Shifted::Unit(counted) => (counted, false),
            Shifted::Last(counted) => (counted, true),
        };
        unit.len = u32::try_from(counted.len()).ok()?;
        unit.keyframe |= disccraft_transcode::h264_sps::opens_a_gop(&bytes);
        if last {
            return number.checked_add(1);
        }
        if at % 256 == 0 {
            progress((at as f64 / total as f64) as f32);
        }
    }
    first.checked_add(total)
}

/// Whether the pictures of a title's video are all in a player's buffer when they are decoded (M6.788: where some of them
/// are encoded beside a file's own ones).
#[must_use]
pub fn fits_the_buffer(units: &[AccessUnit]) -> bool {
    fits_a_buffer(units, false)
}

/// [`fits_the_buffer`], or (`mpeg2`) the smaller one of MPEG-2 video.
#[must_use]
pub fn fits_a_buffer(units: &[AccessUnit], mpeg2: bool) -> bool {
    in_time(
        units.iter().map(|unit| (unit.dts, unit.len)),
        buffer_bits(mpeg2),
        MOST_BITS_A_SECOND,
    )
}

/// The bits a player's buffer holds of H.264 video, or (`mpeg2`) of MPEG-2.
pub(crate) fn buffer_bits(mpeg2: bool) -> i64 {
    if mpeg2 {
        MPEG2_BUFFER_BITS
    } else {
        BUFFER_BITS
    }
}

/// Whether pictures, each decoded at a time (90 kHz) and that many bytes long, are in a player's buffer (of `buffer` bits)
/// when they are decoded, if `rate` bits come a second (the I picture that opens a stream may be there twice).
pub(crate) fn in_time(pictures: impl Iterator<Item = (i64, u32)>, buffer: i64, rate: i64) -> bool {
    let mut held = buffer;
    let mut before = None;
    for (decoded, bytes) in pictures {
        let passed = decoded
            .saturating_sub(before.unwrap_or(decoded))
            .clamp(0, 90_000);
        held = (held + passed * rate / 90_000).min(buffer) - i64::from(bytes) * 8;
        if held < 0 {
            return false;
        }
        before = Some(decoded);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{BUFFER_BITS, MOST_BITS_A_SECOND, decoded_in_turn, in_time};
    use disccraft_transcode::hd::AccessUnit;

    /// M6.1057: only as many pictures as it takes are decoded earlier, up to a place where there is time.
    #[test]
    fn pictures_before_a_joint_make_room_for_the_next_recording() {
        let in_turn = |times: &[i64], first: usize| {
            let units = times.iter().map(|&dts| AccessUnit {
                offset: 0,
                len: 1,
                pts: 99_999,
                dts,
                keyframe: false,
            });
            let mut units: Vec<_> = units.collect();
            decoded_in_turn(&mut units, first, (25, 1))?;
            Some(units.iter().map(|unit| unit.dts).collect::<Vec<_>>())
        };
        let even = [0, 3600, 7200, 10_800];
        assert_eq!(in_turn(&even, 2), Some(even.to_vec()));
        assert_eq!(in_turn(&even, 9), Some(even.to_vec()));
        assert_eq!(in_turn(&[], 1), None);
        assert_eq!(
            in_turn(&[0, 7200, 10_800, 10_801, 14_401], 3),
            Some(vec![0, 3601, 7201, 10_801, 14_401])
        );
        assert_eq!(
            in_turn(&[0, 3600, 7200, 3600, 7200], 3),
            Some(vec![-7200, -3600, 0, 3600, 7200])
        );
        assert_eq!(in_turn(&[0, i64::MIN], 1), None);
    }

    #[test]
    fn an_i_picture_twice_at_the_start_fits_when_it_is_no_larger_than_half_the_buffer() {
        // 1.5 MB (12 Mbit) twice, a frame of 25 a second apart (1.6 Mbit come in between), then small ones.
        let pictures =
            |first: u32| [(0, first), (3600, first), (7200, 20_000), (10_800, 20_000)].into_iter();
        let fits = |first| in_time(pictures(first), BUFFER_BITS, MOST_BITS_A_SECOND);
        assert!(fits(1_500_000));
        assert!(!fits(2_100_000));
    }
}
