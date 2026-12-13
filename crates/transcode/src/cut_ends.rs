//! Where a recording that stops anywhere really ends (M6.783, GitHub #68).
//!
//! A tuner's file split by its size, a copy that stopped and a recording whose power went end in the middle of a picture.
//! That picture's start is there, so it has an entry in the file's index like any other, but it cannot be decoded: a
//! conversion stopped at it ("CABAC read past end of slice data"), and it went on the disc with video taken as it is.
//! The pictures decoded before it are whole, but the last of them may be shown after ones that would have come next: a P
//! picture is in the file before the B pictures shown in front of it.
//!
//! [`cuts`] finds where the whole pictures end, for the last recording in a file and for each one that is joined to
//! another ([`crate::ts_clock`]): at the last picture before which none is missing. [`take_out`] takes the ones after it
//! out of the index ([`crate::ts_index`]), so every reader of it ends there.
//!
//! What tells that a picture is cut:
//!
//! - In a transport stream, its PES packet. The next PES packet starts in a transport packet of its own, so the last one
//!   of a PES packet is filled up with stuffing bytes (ISO/IEC 13818-1 2.4.3.5: the adaptation field's) unless its bytes
//!   just fit, which one in 184 does. One that ends in a packet without stuffing is cut, or is whole by that chance:
//!   H.264 and HEVC are decoded to tell ([`is_damaged`]).
//! - In MPEG-1 and MPEG-2 video, its slices: each names its row of macroblocks (ISO/IEC 13818-2 6.2.4), and the last one
//!   of a picture is as far down as those of the pictures before it. They go down row by row: one that goes back up, or
//!   leaves rows out, is of what the recording is joined to, which starts in the middle of a picture. One cut in its last
//!   row has them all (M6.787): the transport stream's last packet tells, or the program stream's last pack
//!   ([`crate::pack_ends`]), unless something follows that slice.
//! - In H.264 the same: slices of another picture after its own ([`h264_sps::is_of_one_picture`]).

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use craft_media::mpegts::{Codec, File, Format, Kind, StreamId, Unit};
use craft_media::{CodecParams, ReadSeekSource};
use craft_video::TrackDecoder;

use crate::h264_sps::{self, PictureCoding};

/// How many units at a recording's end are looked at: more than any stream shows pictures out of order over.
const LAST: usize = 48;
/// How far back a key picture is looked for, whose parameter set tells an H.264 stream's fields apart.
const TO_A_KEY: usize = 600;
/// How much of the end of a file is read for the last packet of its video, and the most that is.
const TAIL: u64 = 1 << 20;
const LONGEST_TAIL: u64 = 64 << 20;
/// A transport packet, and what it starts with (ISO/IEC 13818-1 2.4.3.2).
const PACKET: usize = 188;
const SYNC: u8 = 0x47;
/// Where a time stamp starts again at 0: after 33 bits.
const CLOCK: i64 = 1 << 33;
/// Two pictures further apart than this many tenths of the usual have one missing between them (as
/// [`crate::lost_pictures`] has it).
const GAP_TENTHS: i64 = 17;

/// Where a recording is cut: its whole pictures are the units before `from`, and the recording's are those before `to`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cut {
    pub(crate) from: usize,
    pub(crate) to: usize,
}

/// The video stream of `file` whose end is looked at.
fn video(file: &File) -> Option<usize> {
    file.find(Kind::Video, |codec| {
        matches!(codec, Codec::Mpeg2Video | Codec::H264)
    })
    .or_else(|| file.find(Kind::Video, |_| true))
}

/// The cuts of the recordings in the video stream `file` (the program or transport stream `path`, read through `source`)
/// has, those after the first starting at its units `joints`: its number, and where they are, in order. Empty when every
/// recording ends with a whole picture.
pub(crate) fn cuts(
    path: &Path,
    source: &ReadSeekSource<fs::File>,
    file: &File,
    joints: &[usize],
) -> Option<(usize, Vec<Cut>)> {
    let stream = video(file)?;
    let info = file.streams.get(stream)?;
    let ends = packet_ends(path, file, stream, joints.len());
    let mut starts = vec![0];
    starts.extend_from_slice(joints);
    starts.push(info.units.len());
    let mut cuts = Vec::new();
    for (number, &[start, to]) in starts.array_windows::<2>().enumerate() {
        let read = |unit: usize| file.read_unit(source, stream, unit).ok();
        let units = info.units.get(start..to).unwrap_or_default();
        let is_mpeg = matches!(info.codec, Codec::Mpeg1Video | Codec::Mpeg2Video);
        let own = |unit: usize| read(start.saturating_add(unit));
        let end = match ends.get(number).copied().unwrap_or(End::Whole) {
            // M6.784: the next recording starts in the middle of a group of pictures, so it was cut anywhere: in the
            // middle of a picture, as good as always.
            End::Either(time)
                if !is_mpeg
                    && info
                        .units
                        .get(to)
                        .is_some_and(|unit| !starts_a_group(unit, &info.codec, &|| read(to))) =>
            {
                End::Mixed(time)
            }
            end => end,
        };
        let is_bad = match info.codec {
            _ if matches!(end, End::Mixed(_)) => true,
            _ if is_mpeg => {
                is_short(units, &own)
                    || (end == End::Cut
                        && units
                            .len()
                            .checked_sub(1)
                            .and_then(own)
                            .is_some_and(|bytes| ends_in_a_slice(&bytes)))
            }
            Codec::H264 | Codec::Hevc => {
                let is_mixed = info.codec == Codec::H264
                    && units
                        .len()
                        .checked_sub(1)
                        .and_then(own)
                        .is_some_and(|bytes| !h264_sps::is_of_one_picture(&bytes));
                is_mixed || (end != End::Whole && is_damaged(units, &info.codec, &own))
            }
            _ => end == End::Cut,
        };
        let damaged = match end {
            _ if !is_bad => 0,
            End::Mixed(time) | End::Either(time) => of_the_last_packet(units, time),
            End::Whole | End::Cut => 1,
        };
        let is_cut = damaged > 0;
        let mut whole = units.len().saturating_sub(damaged);
        if info.codec == Codec::H264 && (is_cut || ends_with_a_single_field(units)) {
            let field = is_a_first_field(whole, &|unit| read(start.saturating_add(unit)));
            whole = whole.saturating_sub(usize::from(field));
        }
        let units = units.get(..whole).unwrap_or_default();
        let whole = if is_mpeg {
            whole_groups(units)
        } else {
            let first = whole.saturating_sub(LAST);
            let times: Vec<Times> = units
                .iter()
                .skip(first)
                .map(|unit| (unit.pts, unit.dts))
                .collect();
            first.saturating_add(shown_to(&times))
        };
        // A recording of which nothing would be left stays as it is.
        let from = start.saturating_add(whole);
        if from < to && whole > 0 {
            cuts.push(Cut { from, to });
        }
    }
    Some((stream, cuts))
}

/// Takes the pictures its recordings are cut at out of `file` ([`cuts`]), and says whether there were any. `joints` are
/// then where the recordings after the first start without them.
pub(crate) fn take_out(
    path: &Path,
    source: &ReadSeekSource<fs::File>,
    file: &mut File,
    joints: &mut [usize],
) -> bool {
    let Some((stream, cuts)) =
        cuts(path, source, file, joints).filter(|(_, cuts)| !cuts.is_empty())
    else {
        return false;
    };
    for joint in joints {
        let gone = cuts
            .iter()
            .filter(|cut| cut.to <= *joint)
            .fold(0_usize, |gone, cut| gone + cut.to.saturating_sub(cut.from));
        *joint = joint.saturating_sub(gone);
    }
    if let Some(stream) = file.streams.get_mut(stream) {
        for cut in cuts.iter().rev() {
            let to = cut.to.min(stream.units.len());
            let _ = stream.units.drain(cut.from.min(to)..to);
        }
    }
    true
}

/// Whether the H.264 or HEVC of the program or transport stream `path` ends in the middle of a picture. Before M6.783 a
/// conversion stopped there, or went on to it: what was made of such a file is made again. The answer is remembered.
#[must_use]
pub fn ends_in_a_picture(path: &Path) -> bool {
    const FACT: &str = "cut end";
    if !crate::ts_probe::looks_like_ts(path) {
        return false;
    }
    if let Some(known) = crate::media_cache::fact(FACT, path) {
        return known == "1";
    }
    let cut = crate::ts_index::is_cut(path)
        && crate::ts_index::open(path).is_some_and(|(_, file)| stops_readers(&file));
    crate::media_cache::remember(FACT, path, if cut { "1" } else { "0" });
    cut
}

/// Whether the media reader, which read `file` from `path`, would stop at a picture cut in the middle. (Its MPEG-2
/// decoder passes over damage.)
pub(crate) fn is_cut_for_readers(path: &Path, file: &File) -> bool {
    stops_readers(file)
        && fs::File::open(path)
            .and_then(ReadSeekSource::new)
            .is_ok_and(|source| {
                let joints = video(file)
                    .and_then(|stream| file.streams.get(stream))
                    .map_or_else(Vec::new, |stream| crate::ts_clock::joints_of(&stream.units));
                cuts(path, &source, file, &joints).is_some_and(|(_, cuts)| !cuts.is_empty())
            })
}

/// Whether the media reader's decoder of the video in `file` stops at damage.
fn stops_readers(file: &File) -> bool {
    video(file)
        .and_then(|stream| file.streams.get(stream))
        .is_some_and(|stream| matches!(stream.codec, Codec::H264 | Codec::Hevc))
}

/// How the last PES packet of a recording ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Whole,
    /// In the middle, and so does the last picture in it, or (one in 184) its bytes just fit its transport packets.
    Cut,
    /// One of [`End::Whole`] and [`End::Mixed`].
    Either(Option<i64>),
    /// With bytes of something else, which may look like more pictures: what it was joined to was cut in the middle of
    /// one. It was to be decoded at this time (90 kHz, without what counts over 33 bits).
    Mixed(Option<i64>),
}

/// Whether a group of pictures starts with `unit` (H.264 or HEVC), whose bytes `read` gives.
fn starts_a_group(unit: &Unit, codec: &Codec, read: &dyn Fn() -> Option<Vec<u8>>) -> bool {
    unit.key || (*codec == Codec::H264 && read().is_some_and(|bytes| h264_sps::opens_a_gop(&bytes)))
}

/// Whether the last of `units` (H.264 or HEVC, a recording's) cannot be decoded: those from the start of the group of
/// pictures before its own on are, so that the ones it refers to are there.
fn is_damaged(units: &[Unit], codec: &Codec, read: &dyn Fn(usize) -> Option<Vec<u8>>) -> bool {
    let Some(last) = units.len().checked_sub(1) else {
        return false;
    };
    let is_start = |number: usize| {
        let unit = units.get(number);
        unit.is_some_and(|unit| starts_a_group(unit, codec, &|| read(number)))
    };
    let mut starts = (last.saturating_sub(TO_A_KEY)..=last)
        .rev()
        .filter(|unit| is_start(*unit));
    let own = starts.next();
    let Some(first) = starts.next().or(own) else {
        return true;
    };
    let Ok(mut decoder) = TrackDecoder::new(&CodecParams::new(codec.codec_id())) else {
        return true;
    };
    let mut decode = |unit: usize| {
        let time = i64::try_from(unit).unwrap_or(i64::MAX);
        read(unit).is_some_and(|bytes| decoder.decode(&bytes, time).is_ok())
    };
    for unit in first..last {
        let _ = decode(unit);
    }
    !decode(last) || decoder.flush().is_err()
}

/// How many of the last of `units` are in the PES packet that is decoded at `time`: at least one.
fn of_the_last_packet(units: &[Unit], time: Option<i64>) -> usize {
    let is_its_first = |unit: &Unit| {
        time.zip(unit.dts.or(unit.pts))
            .is_some_and(|(time, unit)| unit.rem_euclid(CLOCK) == time)
    };
    // (A damaged one of them may have been given the same time: the first with it counts.)
    let last = units.get(units.len().saturating_sub(LAST)..);
    let last = last.unwrap_or_default();
    last.iter()
        .position(is_its_first)
        .map_or(1, |first| last.len().saturating_sub(first))
}

/// When a unit is shown and decoded (90 kHz), as far as the stream says.
type Times = (Option<i64>, Option<i64>);

/// How many of the units with these times, the last ones of a recording in decoding order, are shown before the first
/// moment for which no picture came: one whose time the decoding had not reached when the recording stopped. (A picture
/// missing earlier was lost.)
fn shown_to(times: &[Times]) -> usize {
    let mut count = times.len();
    let step = crate::ts_clock::usual_step(times.iter().filter_map(|(pts, _)| *pts).collect());
    while let Some(kept) = times.get(..count) {
        let Some(decoded) = kept.iter().rev().find_map(|(pts, dts)| dts.or(*pts)) else {
            break;
        };
        let mut shown: Vec<i64> = kept.iter().filter_map(|(pts, _)| *pts).collect();
        shown.sort_unstable();
        let hole = shown.array_windows::<2>().find(|&&[one, next]| {
            next.saturating_sub(one).saturating_mul(10) > step.saturating_mul(GAP_TENTHS)
                && one.saturating_add(step) > decoded
        });
        let after = hole.and_then(|[hole, _]| {
            kept.iter()
                .position(|(pts, _)| pts.is_some_and(|pts| pts > *hole))
        });
        let Some(after) = after else {
            break;
        };
        count = after;
    }
    count
}

/// How many of `units` (MPEG-1 or MPEG-2 video, a recording's, in decoding order) are shown before the first picture
/// that did not come any more: the B pictures shown before the last I or P picture are decoded after it, and are counted
/// by their temporal references.
fn whole_groups(units: &[Unit]) -> usize {
    let is_anchor = |unit: &Unit| {
        unit.picture
            .is_some_and(|picture| matches!(picture.coding_type, 1 | 2))
    };
    let Some(anchor) = units.iter().rposition(is_anchor) else {
        return units.len();
    };
    let group = |unit: usize| {
        units
            .get(..=unit)?
            .iter()
            .rposition(|unit| unit.picture.is_some_and(|picture| picture.gop))
    };
    let number = |unit: usize| Some(i64::from(units.get(unit)?.picture?.temporal_reference));
    let (Some(group), Some(last)) = (group(anchor), number(anchor)) else {
        return units.len();
    };
    // What is shown before the anchor: from the one before it on, or from the group's start.
    let before = units
        .get(group..anchor)
        .and_then(|units| units.iter().rposition(is_anchor))
        .and_then(|at| number(group.saturating_add(at)));
    // (The first group of a recording may have lost the pictures before its I picture.)
    if before.is_none() && (group == 0 || group != anchor) {
        return units.len();
    }
    let first = before.map_or(0, |before| before.saturating_add(1));
    let came: Vec<i64> = (anchor.saturating_add(1)..units.len())
        .filter_map(number)
        .collect();
    if (first..last).all(|number| came.contains(&number)) {
        units.len()
    } else {
        anchor
    }
}

/// Whether the last of `units` (MPEG-1 or MPEG-2 video) has fewer rows of slices, or fewer fields, than the ones like it
/// before it, which all have the same, or rows out of order.
fn is_short(units: &[Unit], read: &dyn Fn(usize) -> Option<Vec<u8>>) -> bool {
    /// How many pictures before the last one are compared.
    const COMPARED: usize = 4;
    let structure = |unit: usize| Some(units.get(unit)?.picture?.structure);
    let Some(last) = units.len().checked_sub(1) else {
        return false;
    };
    let before: Vec<Reach> = (last.saturating_sub(LAST)..last)
        .rev()
        .filter(|unit| structure(*unit) == structure(last))
        .take(COMPARED)
        .filter_map(|unit| read(unit).map(|bytes| reach(&bytes)))
        .collect();
    let Some(usual) = before.first() else {
        return false;
    };
    before.len() == COMPARED
        && before
            .iter()
            .all(|reach| (reach.pictures, reach.row) == (usual.pictures, usual.row))
        && read(last).is_none_or(|bytes| {
            let last = reach(&bytes);
            let widest = before.iter().map(|reach| reach.step).max();
            (last.pictures, last.row) != (usual.pictures, usual.row) || Some(last.step) > widest
        })
}

/// What an MPEG-2 unit's bytes have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Reach {
    /// How many pictures (two for fields).
    pictures: usize,
    /// The row of the last slice of the last one.
    row: u8,
    /// The most rows from one slice to the next one; [`u8::MAX`] when one goes back up.
    step: u8,
}

/// Whether nothing tells that the last slice in the bytes of an MPEG-2 unit is whole: no start code after it, and no
/// zero bytes, of which a slice has fewer in a row (ISO/IEC 13818-2 6.2.4: 23 zero bits end it).
fn ends_in_a_slice(bytes: &[u8]) -> bool {
    let last = bytes
        .windows(4)
        .rposition(|code| code.starts_with(&[0, 0, 1]));
    last.and_then(|at| bytes.get(at + 3..))
        .is_some_and(|slice| {
            matches!(slice.first(), Some(1..=0xAF))
                && ![&[0, 0, 0][..], &[0, 0, 1]]
                    .iter()
                    .any(|end| slice.ends_with(end))
        })
}

fn reach(bytes: &[u8]) -> Reach {
    let mut reached = Reach {
        pictures: 0,
        row: 0,
        step: 0,
    };
    for code in bytes.windows(4) {
        match code {
            [0, 0, 1, 0] => {
                reached.pictures += 1;
                reached.row = 0;
            }
            [0, 0, 1, row @ 1..=0xAF] => {
                let step = row.checked_sub(reached.row).unwrap_or(u8::MAX);
                reached.step = reached.step.max(step);
                reached.row = *row;
            }
            _ => {}
        }
    }
    reached
}

/// Whether the last of `units`, of which many have no time of their own (a frame's second field, M6.772), has one: its
/// frame has no second field.
fn ends_with_a_single_field(units: &[Unit]) -> bool {
    let last = units
        .get(units.len().saturating_sub(LAST)..)
        .unwrap_or_default();
    let seconds = last.iter().filter(|unit| unit.pts.is_none()).count();
    seconds.saturating_mul(3) > last.len() && last.last().is_some_and(|unit| unit.pts.is_some())
}

/// Whether the last of an H.264 recording's first `count` units is the first field of a frame whose fields are coded
/// apart. `read` gives a unit's bytes.
fn is_a_first_field(count: usize, read: &dyn Fn(usize) -> Option<Vec<u8>>) -> bool {
    let key = (count.saturating_sub(TO_A_KEY)..count)
        .rev()
        .find_map(|unit| Some((unit, h264_sps::first_in_annex_b(&read(unit)?)?)));
    let Some((key, sps)) = key.filter(|(_, sps)| !sps.frame_mbs_only) else {
        return false;
    };
    // The first field of the frame that is not complete yet.
    let mut open: Option<PictureCoding> = None;
    for unit in key..count {
        let now = read(unit).and_then(|bytes| h264_sps::picture_coding(&bytes, &sps));
        let is_second =
            matches!((open, now), (Some(first), Some(now)) if now.is_second_field_after(first));
        open = now.filter(|now| !is_second && now.field.is_some());
    }
    open.is_some()
}

/// How the last PES packet of each recording in video stream `stream` of `path` ends: of `joints` recordings that are
/// joined to another, then of the last one. Empty when it cannot be told. (Of a program stream, only the last one's is
/// looked at.)
fn packet_ends(path: &Path, file: &File, stream: usize, joints: usize) -> Vec<End> {
    let id = file.streams.get(stream).map(|stream| stream.id);
    if let Some(StreamId::Ps { stream_id, .. }) = id {
        let is_cut = fs::File::open(path)
            .is_ok_and(|mut input| crate::pack_ends::stops_in_video(&mut input, stream_id));
        let mut ends = vec![End::Whole; joints];
        ends.push(if is_cut { End::Cut } else { End::Whole });
        return ends;
    }
    let (Format::Ts { packet_size, .. }, Some(StreamId::Pid(pid))) = (file.format, id) else {
        return Vec::new();
    };
    let Ok(mut input) = fs::File::open(path) else {
        return Vec::new();
    };
    if joints == 0 {
        return last_end(&mut input, packet_size, pid).into_iter().collect();
    }
    let mut packets = Packets::new(pid);
    if for_each_packet(&mut input, packet_size, &mut |packet| packets.add(packet)).is_err() {
        return Vec::new();
    }
    // The joints, as the PES packets' own times tell them.
    let times: Vec<Option<i64>> = packets.started.iter().map(|packet| packet.time).collect();
    let found = crate::ts_clock::joints(&times, packets.states).0;
    if found.len() != joints {
        return Vec::new();
    }
    found
        .iter()
        .filter_map(|packet| packets.end_at_a_joint(*packet))
        .chain([packets.end()])
        .collect()
}

/// How the last PES packet of `pid` in `input` ends.
fn last_end(input: &mut (impl Read + Seek), packet_size: usize, pid: u16) -> Option<End> {
    let length = input.seek(SeekFrom::End(0)).ok()?;
    let mut tail = TAIL;
    loop {
        let from = length.saturating_sub(tail);
        let _ = input.seek(SeekFrom::Start(from)).ok()?;
        let mut packets = Packets::new(pid);
        for_each_packet(input, packet_size, &mut |packet| packets.add(packet)).ok()?;
        if packets.last.is_some() {
            return Some(packets.end());
        }
        if from == 0 || tail >= LONGEST_TAIL {
            return None;
        }
        tail = tail.saturating_mul(4);
    }
}

/// A PES packet that started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Started {
    /// When it is decoded (90 kHz, counted on over the 33 bits' end).
    time: Option<i64>,
    /// How the one before it ended.
    before: End,
    /// Whether its continuity counter goes on from that one's.
    goes_on: bool,
}

/// What is known of a stream's PES packets from its transport packets.
struct Packets {
    pid: u16,
    started: Vec<Started>,
    /// The last transport packet with bytes of the stream: its continuity counter, and whether it was filled up.
    last: Option<(u8, bool)>,
    /// Whether bytes of something else are in the PES packet: what a recording starts with that was cut in the middle of
    /// a picture goes on from the one it is joined to. It came after packets that are not there, after one that was
    /// filled up, or after packets of another stream that are not there.
    is_mixed: bool,
    time: Option<i64>,
    /// Whether one says when it is decoded beside when it is shown.
    states: bool,
    /// The last continuity counters of the other streams (and of the tables), with how many PES packets had started
    /// then, and whether one of them did not go on since the PES packet started.
    others: HashMap<u16, (u8, usize)>,
    is_elsewhere_cut: bool,
    /// Between how many PES packets that had started and how many each of those did not go on.
    elsewhere_cut: Vec<(usize, usize)>,
}

impl Packets {
    fn new(pid: u16) -> Self {
        Self {
            pid,
            started: Vec::new(),
            last: None,
            is_mixed: false,
            time: None,
            states: false,
            others: HashMap::new(),
            is_elsewhere_cut: false,
            elsewhere_cut: Vec::new(),
        }
    }

    /// How the PES packet that came last ends.
    fn end(&self) -> End {
        if self.is_mixed {
            End::Mixed(self.time_before(self.started.len()))
        } else if self.last.is_none_or(|(_, filled)| filled) {
            End::Whole
        } else {
            End::Cut
        }
    }

    /// When the PES packet before number `next` is decoded (without what counts over 33 bits).
    fn time_before(&self, next: usize) -> Option<i64> {
        let packet = next.checked_sub(1)?;
        Some(self.started.get(packet)?.time?.rem_euclid(CLOCK))
    }

    /// How the PES packet before number `next` ends, where another recording starts with that one. When the counters of
    /// other streams did not go on there but this stream's did, all along, it did so by chance: either where that one
    /// starts, or before, where the rest of a picture came. A whole recording has its tables before its first picture,
    /// so without any of another stream before it the rest of a picture came (M6.784: it may look right to a decoder).
    fn end_at_a_joint(&self, next: usize) -> Option<End> {
        let started = self.started.get(next)?;
        let mut elsewhere = self
            .elsewhere_cut
            .iter()
            .filter(|(from, to)| (*from..=*to).contains(&next))
            .map(|(_, to)| *to)
            .peekable();
        let is_by_chance =
            started.before == End::Whole && started.goes_on && elsewhere.peek().is_some();
        Some(if !is_by_chance {
            started.before
        } else if elsewhere.any(|to| to == next) {
            End::Either(self.time_before(next))
        } else {
            End::Mixed(self.time_before(next))
        })
    }

    fn add(&mut self, packet: &[u8]) {
        let &[_, one, two, three, ..] = packet else {
            return;
        };
        // Damaged, a null packet, or without bytes of a stream (2.4.3.3).
        let pid = u16::from(one & 0x1F) << 8 | u16::from(two);
        if one & 0x80 != 0 || pid == 0x1FFF || three & 0x10 == 0 {
            return;
        }
        let counter = three & 0x0F;
        let goes_on = |before: u8| before == counter || before.wrapping_add(1) & 0x0F == counter;
        if pid != self.pid {
            let now = self.started.len();
            if let Some((before, then)) = self.others.insert(pid, (counter, now))
                && !goes_on(before)
            {
                self.is_elsewhere_cut = true;
                self.elsewhere_cut.push((then, now));
            }
            return;
        }
        let (filled, payload) = match three & 0x20 {
            0 => (false, packet.get(4..)),
            _ => {
                let field = packet.get(4..).unwrap_or_default();
                let length = field.first().copied().map_or(0, usize::from);
                (is_filled_up(field), field.get(length.saturating_add(1)..))
            }
        };
        if one & 0x40 != 0 {
            self.states |= payload.is_some_and(states_decoding);
            let time = payload.and_then(decoded).map(|time| self.unwrapped(time));
            self.started.push(Started {
                time,
                before: self.end(),
                goes_on: self.last.is_some_and(|(before, _)| goes_on(before)),
            });
            (self.is_mixed, self.is_elsewhere_cut) = (false, false);
        } else if let Some((before, was_filled)) = self.last {
            // The same packet again (2.4.3.3).
            if before == counter {
                return;
            }
            self.is_mixed |= was_filled || self.is_elsewhere_cut || !goes_on(before);
        }
        self.last = Some((counter, filled));
    }

    /// `time` (33 bits) on a clock that counts on from the one before.
    fn unwrapped(&mut self, time: i64) -> i64 {
        let time = self.time.map_or(time, |last| {
            let on = time.saturating_sub(last).rem_euclid(CLOCK);
            last.saturating_add(if on > CLOCK / 2 { on - CLOCK } else { on })
        });
        self.time = Some(time);
        time
    }
}

/// Whether an adaptation field (from its length byte on) has stuffing bytes (2.4.3.5).
fn is_filled_up(field: &[u8]) -> bool {
    let Some(length) = field.first().copied().map(usize::from) else {
        return false;
    };
    // The length alone is one byte of it.
    let Some(flags) = field.get(1).copied().filter(|_| length > 0) else {
        return length == 0;
    };
    let mut used = 1_usize;
    for (flag, bytes) in [(0x10, 6), (0x08, 6), (0x04, 1)] {
        if flags & flag != 0 {
            used = used.saturating_add(bytes);
        }
    }
    // Private data and the extension say how long they are.
    for flag in [0x02, 0x01] {
        if flags & flag != 0 {
            let long = field.get(used.saturating_add(1)).copied().unwrap_or(0);
            used = used.saturating_add(usize::from(long)).saturating_add(1);
        }
    }
    length > used
}

/// Which time stamps the PES packet that `payload` starts has (2.4.3.6, PTS_DTS_flags).
fn stamps(payload: &[u8]) -> u8 {
    match payload {
        [0, 0, 1, _, _, _, flags, stamps, ..] if flags & 0xC0 == 0x80 => stamps >> 6,
        _ => 0,
    }
}

/// Whether the PES packet that `payload` starts says when it is decoded beside when it is shown.
fn states_decoding(payload: &[u8]) -> bool {
    stamps(payload) == 3
}

/// When the PES packet that `payload` starts is decoded (90 kHz; 2.4.3.6, 2.4.3.7).
fn decoded(payload: &[u8]) -> Option<i64> {
    let at: usize = match stamps(payload) {
        2 => 9,
        3 => 14,
        _ => return None,
    };
    let &[a, b, c, d, e] = payload.get(at..at.checked_add(5)?)? else {
        return None;
    };
    Some(
        i64::from(a >> 1 & 7) << 30
            | i64::from(b) << 22
            | i64::from(c >> 1) << 15
            | i64::from(d) << 7
            | i64::from(e >> 1),
    )
}

/// Calls `each` with every transport packet of `input`, whose packets are `size` bytes apart; what is between them where
/// the stream is out of step is passed over.
fn for_each_packet(
    input: &mut impl Read,
    size: usize,
    each: &mut dyn FnMut(&[u8]),
) -> std::io::Result<()> {
    /// How many packets in a row say where they start.
    const IN_STEP: usize = 4;
    const CHUNK: usize = 4 << 20;
    let size = size.max(PACKET);
    let mut held: Vec<u8> = Vec::new();
    let mut chunk = vec![0_u8; CHUNK];
    let mut is_in_step = false;
    loop {
        let mut filled = 0;
        while let Some(space) = chunk.get_mut(filled..).filter(|space| !space.is_empty()) {
            match input.read(space) {
                Ok(0) => break,
                Ok(read) => filled = filled.saturating_add(read),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        held.extend_from_slice(chunk.get(..filled).unwrap_or_default());
        let is_end = filled < CHUNK;
        let sync = |at: usize| held.get(at).is_none_or(|byte| *byte == SYNC);
        // Enough after each packet to see whether the next ones are in step, but at the end.
        let reserve = if is_end { PACKET } else { size * IN_STEP };
        let mut at = 0_usize;
        while at.saturating_add(reserve) <= held.len() {
            let here = sync(at);
            if here && (is_in_step || (1..IN_STEP).all(|on| sync(at + on * size))) {
                is_in_step = true;
                if let Some(packet) = held.get(at..at + PACKET) {
                    each(packet);
                }
                at += size;
            } else {
                is_in_step = false;
                at += 1;
            }
        }
        let used = at.min(held.len());
        let _ = held.drain(..used);
        if is_end {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::{
        End, Packets, Started, Times, ends_in_a_slice, for_each_packet, is_filled_up, reach,
        shown_to,
    };

    /// Units shown and decoded at these frames (3600 each).
    fn units(frames: &[(i64, i64)]) -> Vec<Times> {
        frames
            .iter()
            .map(|(shown, decoded)| (Some(shown * 3600), Some(decoded * 3600)))
            .collect()
    }

    #[test]
    fn pictures_after_one_that_did_not_come_are_cut_off() {
        // I P B b b, as B pictures of which others refer to one are coded: decoded two frames before they are shown.
        let whole = units(&[
            (2, 0),
            (6, 1),
            (4, 2),
            (3, 3),
            (5, 4),
            (10, 5),
            (8, 6),
            (7, 7),
            (9, 8),
            (14, 9),
            (12, 10),
            (11, 11),
            (13, 12),
        ]);
        assert_eq!(shown_to(&whole), 13);
        // Without the last B picture, the P picture is shown after a gap, and those that refer to it go with it.
        for count in 9..13 {
            assert_eq!(shown_to(&whole[..count]), 9, "{count}");
        }
        assert_eq!(shown_to(&whole[..8]), 5);
        // A picture lost earlier stays lost: those after it are the recording's.
        let mut lost = whole.clone();
        let _ = lost.remove(3);
        assert_eq!(shown_to(&lost), 12);
        // No times: nothing is said.
        assert_eq!(shown_to(&[(None, None); 3]), 3);
        assert_eq!(shown_to(&[]), 0);
        // A frame's second field has none of its own.
        let mut fields: Vec<Times> = Vec::new();
        for unit in &whole {
            fields.extend([*unit, (None, None)]);
        }
        assert_eq!(shown_to(&fields), 26);
        assert_eq!(shown_to(&fields[..24]), 18);
    }

    #[test]
    fn stuffing_is_told_from_what_an_adaptation_field_holds() {
        // Its length alone, flags alone, and a byte more.
        assert!(is_filled_up(&[0]));
        assert!(!is_filled_up(&[1, 0]));
        assert!(is_filled_up(&[2, 0, 0xFF]));
        // A clock reference, and one with stuffing.
        assert!(!is_filled_up(&[7, 0x10, 0, 0, 0, 0, 0, 0]));
        assert!(is_filled_up(&[8, 0x10, 0, 0, 0, 0, 0, 0, 0xFF]));
        // Three bytes of private data.
        assert!(!is_filled_up(&[5, 0x02, 3, 1, 2, 3]));
        assert!(is_filled_up(&[6, 0x02, 3, 1, 2, 3, 0xFF]));
        assert!(!is_filled_up(&[]));
    }

    /// A packet of stream 0x100 with this counter: whether it starts a PES packet (with this time), and whether it is
    /// filled up.
    fn packet(counter: u8, starts: Option<i64>, filled: bool) -> Vec<u8> {
        let mut packet = vec![0x47, 0x01, 0x00, 0x10 | counter];
        if starts.is_some() {
            packet[1] |= 0x40;
        }
        if filled {
            packet[3] |= 0x20;
            packet.extend([3, 0, 0xFF, 0xFF]);
        }
        if let Some(time) = starts {
            let bits = |shift: i64, mask: i64| u8::try_from(time >> shift & mask).unwrap();
            packet.extend([0, 0, 1, 0xE0, 0, 0, 0x80, 0x80, 5]);
            packet.extend([
                0x21 | bits(30, 7) << 1,
                bits(22, 0xFF),
                bits(15, 0x7F) << 1 | 1,
                bits(7, 0xFF),
                bits(0, 0x7F) << 1 | 1,
            ]);
        }
        packet.resize(188, 0xAA);
        packet
    }

    #[test]
    fn a_pes_packet_is_whole_when_its_last_packet_is_filled_up() {
        let ends = |list: &[Vec<u8>]| {
            let mut packets = Packets::new(0x100);
            for packet in list {
                packets.add(packet);
            }
            (packets.end(), packets.started)
        };
        let started = |time: i64, before: End, goes_on: bool| Started {
            time: Some(time),
            before,
            goes_on,
        };
        let start = packet(0, Some(90_000), false);
        assert_eq!(ends(&[start.clone(), packet(1, None, false)]).0, End::Cut);
        assert_eq!(ends(&[start.clone(), packet(1, None, true)]).0, End::Whole);
        // A clock reference without bytes of the stream in between, the packet sent twice.
        let mut clock = packet(1, None, true);
        clock[3] = 0x21;
        let twice = packet(1, None, true);
        let list = [start.clone(), twice.clone(), twice, clock];
        assert_eq!(ends(&list).0, End::Whole);
        // Another recording follows.
        let mixed = End::Mixed(Some(90_000));
        let first = [start.clone(), packet(1, None, true)];
        let whole_one = [&first[..], &[packet(8, Some(900), true)]].concat();
        assert_eq!(ends(&whole_one).1[1], started(900, End::Whole, false));
        let cut_one = [start.clone(), packet(8, Some(900), true)];
        assert_eq!(ends(&cut_one).1[1], started(900, End::Cut, false));
        // One that was cut in the middle of a picture: the rest of that one is in the last picture of the first, whether
        // its counter happens to go on or not.
        for counter in [7, 2] {
            let rest = [packet(counter, None, true), packet(8, Some(900), true)];
            let list = [&first[..], &rest].concat();
            assert_eq!(ends(&list).1[1].before, mixed, "{counter}");
        }
        // And when both were cut in the middle of one: told by the other streams' counters.
        let other = |counter: u8| {
            let mut packet = packet(counter, None, true);
            packet[2] = 0x01;
            packet
        };
        for (counter, end) in [(4, End::Whole), (9, mixed)] {
            let list = [
                start.clone(),
                other(3),
                packet(1, None, false),
                other(counter),
                packet(2, None, true),
                packet(3, Some(900), true),
            ];
            assert_eq!(ends(&list).1[1].before, end, "{counter}");
        }
        // Or by those that come after the next one's start only.
        let time = Some(90_000);
        let at_the_joint = |before: &[u8], after: &[u8]| {
            let mut list = vec![
                start.clone(),
                other(3),
                packet(1, None, false),
                packet(2, None, true),
            ];
            list.extend(before.iter().map(|counter| other(*counter)));
            list.extend([packet(3, Some(900), true), packet(4, Some(4500), true)]);
            list.extend(after.iter().map(|counter| other(*counter)));
            list.push(packet(5, Some(8100), true));
            let mut packets = Packets::new(0x100);
            for packet in &list {
                packets.add(packet);
            }
            assert_eq!(packets.started[1].before, End::Whole);
            assert_eq!(packets.end_at_a_joint(9), None);
            packets.end_at_a_joint(1)
        };
        assert_eq!(at_the_joint(&[], &[4, 5]), Some(End::Whole));
        assert_eq!(at_the_joint(&[], &[9, 10]), Some(End::Mixed(time)));
        // Its tables come first: a whole one, or the rest of a picture before them.
        assert_eq!(at_the_joint(&[9], &[10]), Some(End::Either(time)));
        assert_eq!(at_the_joint(&[4], &[5]), Some(End::Whole));
        // A clock that starts again after its 33 bits goes on.
        let wraps = [
            packet(0, Some((1 << 33) - 1800), true),
            packet(1, Some(1800), true),
        ];
        assert_eq!(ends(&wraps).1[1].time, Some((1 << 33) + 1800));
    }

    #[test]
    fn packets_are_found_again_where_files_were_joined() {
        let found = |bytes: &[u8], size: usize| {
            let mut counters = Vec::new();
            for_each_packet(&mut &bytes[..], size, &mut |packet| {
                counters.push(packet[3] & 0x0F);
            })
            .unwrap();
            counters
        };
        let packets: Vec<u8> = (0..6).flat_map(|at| packet(at, None, false)).collect();
        assert_eq!(found(&packets, 188), [0, 1, 2, 3, 4, 5]);
        // The rest of a packet, whole ones, the start of one, and the next file.
        let parts = [&packets[100..], &packets[..90], &packets[..]].concat();
        assert_eq!(found(&parts, 188), [1, 2, 3, 4, 5, 0, 1, 2, 3, 4, 5]);
        // With four bytes before each, as a Blu-ray's.
        let timed: Vec<u8> = (0..6)
            .flat_map(|at| [vec![0; 4], packet(at, None, false)].concat())
            .collect();
        assert_eq!(found(&timed, 192), [0, 1, 2, 3, 4, 5]);
        assert!(found(&[0x47; 100], 188).is_empty());
    }

    #[test]
    fn an_mpeg2_picture_reaches_as_far_as_its_last_slice() {
        let slices = |rows: std::ops::RangeInclusive<u8>| -> Vec<u8> {
            rows.flat_map(|row| [0, 0, 1, row, 0x55, 0x55]).collect()
        };
        let reached = |bytes: &[u8]| {
            let reach = reach(bytes);
            (reach.pictures, reach.row, reach.step)
        };
        let picture = [vec![0, 0, 1, 0, 9], slices(1..=18)].concat();
        assert_eq!(reached(&picture), (1, 18, 1));
        assert_eq!(reached(&picture[..65]), (1, 10, 1));
        let fields = [picture.clone(), picture.clone()].concat();
        assert_eq!(reached(&fields), (2, 18, 1));
        assert_eq!(reached(&fields[..picture.len() + 30]).0, 2);
        assert!(reached(&fields[..picture.len() + 30]).1 < 18);
        assert_eq!(reached(&[]), (0, 0, 0));
        // With the rest of another picture, up to the same row: rows left out, and ones it has twice.
        let mixed = |own: usize, other: u8| {
            reached(&[&picture[..5 + own * 6], &slices(other..=18)].concat())
        };
        assert_eq!(mixed(10, 14), (1, 18, 4));
        assert_eq!(mixed(10, 5), (1, 18, u8::MAX));
        assert_eq!(mixed(10, 11), (1, 18, 1));
    }

    #[test]
    fn a_slice_is_whole_when_something_follows_it() {
        let slice = [0, 0, 1, 18, 0x55, 0x55, 0, 0];
        let picture = [&[0, 0, 1, 0, 9], &slice[..]].concat();
        assert!(ends_in_a_slice(&picture));
        assert!(!ends_in_a_slice(&[&picture[..], &[0]].concat()));
        assert!(!ends_in_a_slice(&[&picture[..], &[1]].concat()));
        for code in [0, 0xB3, 0xB7, 0xB8] {
            let next = [&picture[..], &[1, code, 0x55]].concat();
            assert!(!ends_in_a_slice(&next), "{code:X}");
        }
        assert!(!ends_in_a_slice(&[]));
    }
}
