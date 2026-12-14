//! M6.781: H.264 video that starts in the middle of a group of pictures (a recording cut out of a longer one, a tuner's
//! recording, a file split by its size) starts anew for a disc, its pictures as they are.
//!
//! A disc's stream starts with an IDR picture (ITU-T H.264 7.4.1.2.4: one that needs none before it, as neither do
//! those after it). Broadcasts and camcorders open their groups with plain I pictures instead, and the B pictures shown
//! before such a one refer to the group before, which a cut took away. [`new_start`] makes the first pictures anew:
//!
//! - The first I picture that a player can start at is copied as an IDR picture and shown in place of the first picture
//!   that cannot be decoded. Frames of skipped macroblocks ([`crate::h264_slice::repeat`]) show it on up to its own
//!   time, also in place of the B pictures before it.
//! - The pictures from there on are the stream's own. Only their headers change: an IDR picture starts the count of
//!   frames (`frame_num`) and the order they are shown in (`pic_order_cnt_lsb`) at 0, so both are counted from there,
//!   and what is said of reference pictures that were cut off is left out.
//!
//! Where the recording has IDR pictures of its own, nothing from the first of them on changes ([`Shift`]).

use crate::h264_refs::{Order, References};
use crate::h264_slice::{self, Header, Kind, Marking, Pps, Repeat, Slice};
use crate::h264_sps::{self, Sps};

/// How far into a stream its first I picture a player can start at is looked for, in pictures: more than three seconds
/// at the fastest rate, coded as fields.
const MOST_CUT_OFF: usize = 400;
/// The most pictures after it that can be shown before it (H.264 A.3.1: a decoder holds no more than 16 back).
const MOST_LEADING: usize = 48;
/// The most pictures looked through for the place from which only the counts change: some groups of pictures.
pub(crate) const MOST_MADE: usize = 400;

/// When a picture made anew is shown and decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// One more than the stream has.
    Held {
        /// Shown this many frames after the stream's start.
        shown: i64,
        /// Decoded this many frames before `unit`.
        before: i64,
        /// The stream's I picture, which it repeats.
        unit: usize,
    },
    /// In place of this unit of the stream, at its times.
    Unit(usize),
}

/// A picture made anew.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    /// The access unit (Annex B).
    pub bytes: Vec<u8>,
    /// Whether a player can start at it.
    pub key: bool,
    /// Its times.
    pub place: Place,
}

/// How a stream starts on a disc ([`new_start`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewStart {
    /// How many of the stream's first units `made` takes the place of.
    pub replaced: usize,
    /// The first pictures, in decoding order.
    pub made: Vec<Made>,
    /// What changes in the units after those, up to the one [`Shift::apply`] says is the last.
    pub shift: Option<Shift>,
}

/// The counts of a stream's pictures less those of the first one ([`new_start`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shift {
    pub(crate) frame_num: u32,
    order: u32,
    sets: Sets,
}

/// What [`Shift::apply`] makes of a unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shifted {
    /// The unit, counted from the new start.
    Unit(Vec<u8>),
    /// The same, and the last one: the next counts from itself.
    Last(Vec<u8>),
    /// It stays as it is, and so do those after it: it is an IDR picture.
    Ended,
}

impl Shift {
    /// The counts less `frame_num` and `order` (`pic_order_cnt_lsb`), in a stream with `sets`.
    pub(crate) fn new(frame_num: u32, order: u32, sets: Sets) -> Self {
        Self {
            frame_num,
            order,
            sets,
        }
    }

    /// Both shifts at once: this one, then `after`.
    #[must_use]
    pub fn then(&self, after: &Self) -> Self {
        Self {
            frame_num: self.frame_num.wrapping_add(after.frame_num),
            order: self.order.wrapping_add(after.order),
            sets: after.sets.clone(),
        }
    }

    /// The shift as bytes to be kept, as [`Self::from_bytes`] reads them.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.frame_num.to_le_bytes().to_vec();
        out.extend(self.order.to_le_bytes());
        out.extend_from_slice(&self.sets.bytes);
        out
    }

    /// The shift [`Self::to_bytes`] wrote; `None` for other bytes.
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (frame_num, rest) = bytes.split_first_chunk::<4>()?;
        let (order, rest) = rest.split_first_chunk::<4>()?;
        let mut sets = Sets::new(rest)?;
        for nal in nals(rest).into_iter().filter(|nal| nal.kind == 8) {
            sets.add(rest.get(nal.start..nal.end)?, false)?;
        }
        Some(Self {
            frame_num: u32::from_le_bytes(*frame_num),
            order: u32::from_le_bytes(*order),
            sets,
        })
    }

    /// The access unit `unit` (Annex B) counted from the new start. `None` when it cannot be read.
    #[must_use]
    pub fn apply(&self, unit: &[u8]) -> Option<Shifted> {
        if self.sets.end_at(unit)? {
            return Some(Shifted::Ended);
        }
        let coded = Coded::parse(unit, &mut self.sets.clone(), true)?;
        let mut changed = Vec::new();
        for (nal, slice) in coded.pictures.iter().flatten() {
            let header = self.header(&slice.header);
            changed.push((*nal, coded.slice_with(*nal, slice, &header, &self.sets)?));
        }
        let bytes = coded.with(&changed);
        Some(if coded.resets() {
            Shifted::Last(bytes)
        } else {
            Shifted::Unit(bytes)
        })
    }

    fn header(&self, header: &Header) -> Header {
        let syntax = self.sets.sps.slice;
        Header {
            frame_num: low_bits(
                header.frame_num.wrapping_sub(self.frame_num),
                syntax.log2_max_frame_num,
            ),
            order_lsb: low_bits(
                header.order_lsb.wrapping_sub(self.order),
                syntax.log2_max_poc_lsb,
            ),
            ..header.clone()
        }
    }
}

/// The last `bits` bits of `value`.
pub(crate) fn low_bits(value: u32, bits: u8) -> u32 {
    let mask = 1_u32
        .checked_shl(u32::from(bits))
        .map_or(u32::MAX, |size| size - 1);
    value & mask
}

/// The parameter sets of a stream (one sequence parameter set: a disc's stream has no more).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sets {
    pub(crate) sps: Sps,
    pub(crate) pps: Vec<Pps>,
    /// The sets as they are in the stream (Annex B).
    bytes: Vec<u8>,
}

impl Sets {
    /// Those of a stream whose first whole picture is the access unit `unit`: its sequence parameter set alone.
    pub(crate) fn new(unit: &[u8]) -> Option<Self> {
        let nal = nals(unit).into_iter().find(|nal| nal.kind == 7)?;
        let bytes = unit.get(nal.start..nal.end)?;
        Some(Self {
            sps: h264_sps::parse(bytes.get(1..)?)?,
            pps: Vec::new(),
            bytes: [&[0, 0, 1], bytes].concat(),
        })
    }

    /// Whether the access unit `unit` is an IDR picture, from which on all is its own: also another sequence parameter set
    /// (M6.993: where a recording made in another way is joined). `None` when that one's pictures are of another kind.
    pub(crate) fn end_at(&self, unit: &[u8]) -> Option<bool> {
        if !is_idr(unit) {
            return Some(false);
        }
        h264_sps::first_in_annex_b(unit)
            .is_none_or(|next| self.sps.goes_on_with(&next))
            .then_some(true)
    }

    /// The picture parameter set the slice of `header` names.
    pub(crate) fn of(&self, header: &Header) -> Option<&Pps> {
        self.pps.iter().find(|pps| pps.id == header.pps)
    }

    /// Takes in the picture parameter set `nal`. `None` when slices are not written alike with the one that was there, or
    /// (with those it has `fixed`) there was none.
    fn add(&mut self, nal: &[u8], fixed: bool) -> Option<()> {
        let pps = Pps::parse(nal)?;
        match self.pps.iter_mut().find(|known| known.id == pps.id) {
            Some(known) if known.reads_as(&pps) => *known = pps,
            None if !fixed => {
                self.pps.push(pps);
                self.bytes.extend_from_slice(&[0, 0, 1]);
                self.bytes.extend_from_slice(nal);
            }
            _ => return None,
        }
        Some(())
    }
}

/// One NAL unit of an access unit: where its bytes are, and its type.
#[derive(Debug, Clone, Copy)]
struct Nal {
    start: usize,
    end: usize,
    kind: u8,
}

/// The NAL units of Annex B `unit` (B.1).
fn nals(unit: &[u8]) -> Vec<Nal> {
    let codes: Vec<usize> = unit
        .array_windows()
        .enumerate()
        .filter(|(_, window)| **window == [0, 0, 1])
        .map(|(at, _)| at)
        .collect();
    codes
        .iter()
        .enumerate()
        .filter_map(|(index, code)| {
            let start = code.checked_add(3)?;
            let next = codes.get(index + 1).copied().unwrap_or(unit.len());
            // Zero bytes before a start code are not the NAL unit's (its last byte is never 0).
            let zeros = unit
                .get(start..next)?
                .iter()
                .rev()
                .take_while(|byte| **byte == 0)
                .count();
            let end = next.checked_sub(zeros)?;
            let kind = unit.get(start..end)?.first()? & 0x1F;
            Some(Nal { start, end, kind })
        })
        .collect()
}

/// Whether the access unit `unit` (Annex B) is an IDR picture.
pub(crate) fn is_idr(unit: &[u8]) -> bool {
    nals(unit).iter().any(|nal| nal.kind == 5)
}

/// An access unit's slices: those of one picture, or of the two fields of a frame.
pub(crate) struct Coded<'a> {
    unit: &'a [u8],
    nals: Vec<Nal>,
    /// Each picture's slices, with the number of the NAL unit each is in.
    pub(crate) pictures: Vec<Vec<(usize, Slice)>>,
}

impl<'a> Coded<'a> {
    /// Reads `unit`, whose picture parameter sets go to `sets`. `None` when it cannot be read whole, has another sequence
    /// parameter set, or a picture parameter set slices are not written alike with (or, when those are `fixed`, one
    /// more).
    pub(crate) fn parse(unit: &'a [u8], sets: &mut Sets, fixed: bool) -> Option<Self> {
        let nals = nals(unit);
        let mut pictures: Vec<Vec<(usize, Slice)>> = Vec::new();
        for (index, nal) in nals.iter().enumerate() {
            let bytes = unit.get(nal.start..nal.end)?;
            match nal.kind {
                7 => {
                    if h264_sps::parse(bytes.get(1..)?)? != sets.sps {
                        return None;
                    }
                }
                8 => sets.add(bytes, fixed)?,
                1 | 5 => {
                    let slice = Slice::parse(bytes, &sets.sps, &sets.pps)?;
                    if slice.header.first_mb == 0 {
                        pictures.push(Vec::new());
                    }
                    pictures.last_mut()?.push((index, slice));
                }
                // A slice in parts: the Extended profile's.
                2..=4 => return None,
                _ => {}
            }
        }
        let fields: Vec<Option<bool>> = pictures
            .iter()
            .map(|picture| picture.first().map(|(_, slice)| slice.header.field))
            .collect::<Option<_>>()?;
        match fields.as_slice() {
            [_] => {}
            [Some(first), Some(second)] if first != second => {}
            _ => return None,
        }
        Some(Self {
            unit,
            nals,
            pictures,
        })
    }

    fn nal(&self, index: usize) -> Option<&'a [u8]> {
        let nal = self.nals.get(index)?;
        self.unit.get(nal.start..nal.end)
    }

    /// The header of the first slice of the unit's first picture (0), or of its second one.
    pub(crate) fn header(&self, picture: usize) -> Option<&Header> {
        self.pictures
            .get(picture)?
            .first()
            .map(|(_, slice)| &slice.header)
    }

    pub(crate) fn is_idr(&self) -> bool {
        self.header(0).is_some_and(|header| header.idr)
    }

    /// Whether the references and counts start again after the unit (marking operation 5, 8.2.1).
    pub(crate) fn resets(&self) -> bool {
        self.pictures.iter().flatten().any(|(_, slice)| {
            matches!(&slice.header.marking, Marking::Operations(operations)
                if operations.iter().any(|(kind, _)| *kind == 5))
        })
    }

    /// How much later (in `pic_order_cnt`) the unit's second field is shown than its first; `None` for a frame.
    fn second_field(&self, sets: &Sets) -> Option<i64> {
        let (first, second) = (self.header(0)?, self.header(1)?);
        let size = Order::new(&sets.sps).size.max(1);
        let later = (i64::from(second.order_lsb) - i64::from(first.order_lsb)).rem_euclid(size);
        Some(if later < size - later {
            later
        } else {
            later - size
        })
    }

    /// The NAL unit number `nal`, `slice`, with another header.
    pub(crate) fn slice_with(
        &self,
        nal: usize,
        slice: &Slice,
        header: &Header,
        sets: &Sets,
    ) -> Option<Vec<u8>> {
        slice.with(header, self.nal(nal)?, &sets.sps, &sets.pps)
    }

    /// The unit with the NAL units `changed` (by number, in order) in place of its own.
    pub(crate) fn with(&self, changed: &[(usize, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.unit.len().saturating_add(64));
        let mut from = 0;
        for (index, bytes) in changed {
            let Some(nal) = self.nals.get(*index) else {
                continue;
            };
            out.extend_from_slice(self.unit.get(from..nal.start).unwrap_or_default());
            out.extend_from_slice(bytes);
            from = nal.end;
        }
        out.extend_from_slice(self.unit.get(from..).unwrap_or_default());
        out
    }

    /// The unit's first picture timing message.
    fn timing(&self, sps: &Sps) -> Option<Timing> {
        let bits = sps.pic_timing?;
        self.nals
            .iter()
            .enumerate()
            .filter(|(_, nal)| nal.kind == 6)
            .find_map(|(index, _)| h264_slice::read_timing(self.nal(index)?, bits))
            .map(|(removal, output, shown)| Timing {
                removal,
                output,
                shown,
            })
    }

    /// The NAL unit of the unit's first picture timing message with other times, as [`Self::with`] takes it; nothing
    /// when it has none.
    fn timed(&self, sps: &Sps, times: (u32, u32)) -> Vec<(usize, Vec<u8>)> {
        let Some(bits) = sps.pic_timing else {
            return Vec::new();
        };
        self.nals
            .iter()
            .enumerate()
            .filter(|(_, nal)| nal.kind == 6)
            .find_map(|(index, _)| {
                let message = h264_slice::with_timing(self.nal(index)?, bits, times)?;
                Some((index, message))
            })
            .into_iter()
            .collect()
    }
}

/// What a picture timing message (D.1.3) says: when the picture is taken out of the buffer (ticks after the first
/// picture of the last buffering period) and shown (ticks after that), and how it is shown (`pic_struct`, table D-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Timing {
    removal: u32,
    output: u32,
    shown: u32,
}

impl Timing {
    /// The same for a whole frame whose fields are shown in the same order.
    fn of_frame(self) -> Self {
        let shown = match self.shown {
            1 | 3 | 5 => 3,
            2 | 4 | 6 => 4,
            _ => 0,
        };
        Self { shown, ..self }
    }
}

/// The start on a disc of a stream whose units, in decoding order, are shown at `shown` (frames after the stream's
/// start) and read by `read` (Annex B). One that starts with an IDR picture there stays as it is (nothing made, nothing
/// changed). `None` when it cannot start a title: no picture to start at near its start, one more than `longest` frames
/// after it, or a stream that says what a disc's does not.
#[must_use]
pub fn new_start(
    shown: &[i64],
    longest: usize,
    read: &dyn Fn(usize) -> Option<Vec<u8>>,
) -> Option<NewStart> {
    let (first, bytes) = (0..shown.len().min(MOST_CUT_OFF)).find_map(|unit| {
        let bytes = read(unit)?;
        h264_sps::opens_a_gop(&bytes).then_some((unit, bytes))
    })?;
    let own = *shown.get(first)?;
    let leading = leading(first, shown);
    let lowest = leading
        .iter()
        .filter_map(|unit| shown.get(*unit).copied())
        .min()
        .unwrap_or(own);
    let held = usize::try_from(lowest)
        .ok()
        .filter(|held| *held <= longest)?;
    // Those shown before an IDR picture refer to it alone: they are the stream's own, as is all that follows.
    let unchanged = |made| NewStart {
        replaced: first,
        made,
        shift: None,
    };
    let idr = is_idr(&bytes);
    if idr && held == 0 {
        return Some(unchanged(Vec::new()));
    }
    let mut sets = Sets::new(&bytes)?;
    let coded = Coded::parse(&bytes, &mut sets, false)?;
    if idr {
        return Maker::new(&coded, &sets, first, own)?
            .held(held)
            .map(unchanged);
    }
    // Those shown before it come right after it, and none is missing: they are made to repeat it.
    let follows = leading
        .iter()
        .zip(first + 1..)
        .all(|(unit, next)| *unit == next);
    if !follows || usize::try_from(own - lowest).ok()? != leading.len() {
        return None;
    }
    Maker::new(&coded, &sets, first, own)?.opened_by_the_i_picture(shown, leading.len(), held, read)
}

/// The units after the I picture `first` that are shown before it, of a stream whose units are shown at `shown`.
pub(crate) fn leading(first: usize, shown: &[i64]) -> Vec<usize> {
    let own = shown.get(first);
    (first + 1..shown.len())
        .take(MOST_LEADING)
        .filter(|unit| shown.get(*unit) < own)
        .collect()
}

/// Makes the pictures of a [`NewStart`] out of the I picture a stream's first whole group starts with.
pub(crate) struct Maker<'a> {
    coded: &'a Coded<'a>,
    sets: Sets,
    /// Its unit, and when that is shown.
    unit: usize,
    shown: i64,
    /// The picture parameter set of its first picture, and how many slices that has.
    pps: Pps,
    slices: u32,
    timing: Option<Timing>,
}

impl<'a> Maker<'a> {
    /// `None` for a picture that is not one to make others of: no I picture, or one no other refers to.
    pub(crate) fn new(coded: &'a Coded<'a>, sets: &Sets, unit: usize, shown: i64) -> Option<Self> {
        let picture = coded.pictures.first()?;
        let header = coded.header(0)?;
        if header.ref_idc == 0
            || sets.sps.slice.references == 0
            || picture
                .iter()
                .any(|(_, slice)| slice.header.kind != Kind::I)
        {
            return None;
        }
        Some(Self {
            coded,
            sets: sets.clone(),
            unit,
            shown,
            pps: *sets.pps.iter().find(|pps| pps.id == header.pps)?,
            slices: u32::try_from(picture.len()).ok()?,
            timing: coded.timing(&sets.sps),
        })
    }

    /// The I picture as an IDR picture, the stream's first, shown `output` ticks after it is decoded.
    pub(crate) fn first(&self, output: Option<u32>) -> Option<Vec<u8>> {
        let sps = &self.sets.sps;
        // What its second field refers to: the first one, but in the stream there were others beside it.
        let mut references = References::cut_off(sps)?;
        let mut order = Order::new(sps);
        order.start_at(self.coded.header(0)?);
        let later = self.coded.second_field(&self.sets).unwrap_or(0);
        let mut changed = output.map_or_else(Vec::new, |output| self.coded.timed(sps, (0, output)));
        for (number, picture) in self.coded.pictures.iter().enumerate() {
            let first = &picture.first()?.1.header;
            let at = order.of(first);
            for (nal, slice) in picture {
                let own = &slice.header;
                let mut header = if number == 0 {
                    Header {
                        idr: true,
                        frame_num: 0,
                        // Not the number of the IDR picture this may be a copy of, which follows it.
                        idr_id: (own.idr_id + 1) % 0x1_0000,
                        // The first of its fields is shown at 0.
                        order_lsb: own.order_bottom.min(0).unsigned_abs(),
                        marking: Marking::Idr,
                        ..own.clone()
                    }
                } else {
                    Header {
                        frame_num: 0,
                        // Its second field is not shown before it (8.2.1: an IDR picture's count is 0).
                        order_lsb: u32::try_from(later).ok()?,
                        marking: match own.marking {
                            Marking::None => Marking::None,
                            _ => Marking::Sliding,
                        },
                        ..own.clone()
                    }
                };
                header.lists = references.lists(own, at, self.sets.of(own)?, &header)?;
                let slice = self.coded.slice_with(*nal, slice, &header, &self.sets)?;
                changed.push((*nal, slice));
            }
            references.decoded(first, at, Some(0));
        }
        changed.sort_by_key(|(nal, _)| *nal);
        Some(self.coded.with(&changed))
    }

    /// A frame that shows the picture before it again, with a delimiter and, as the stream's pictures have, a timing
    /// message.
    fn repeat(&self, frame: &Repeat, timing: Option<Timing>) -> Option<Vec<u8>> {
        // access_unit_delimiter: I and P slices (table 7-5).
        let mut out = vec![0, 0, 0, 1, 9, 0x30];
        if let Some((timing, bits)) = timing.zip(self.sets.sps.pic_timing) {
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend(h264_slice::picture_timing(
                (timing.removal, timing.output),
                timing.shown,
                bits,
            ));
        }
        for slice in h264_slice::repeat(frame, self.slices, &self.sets.sps, &self.pps)? {
            out.extend_from_slice(&[0, 0, 1]);
            out.extend(slice);
        }
        Some(out)
    }

    /// The `count` pictures before the I picture, all decoded before it: itself at the stream's start, then frames that
    /// repeat it.
    fn held(&self, count: usize) -> Option<Vec<Made>> {
        let count = i64::try_from(count).ok()?;
        (0..count)
            .map(|shown| {
                let before = count - shown;
                // In ticks, two to a frame: the I picture says how long it is held back, which says when it is decoded.
                let output = self.timing.and_then(|timing| {
                    let decoded = self.shown * 2 - i64::from(timing.output) - before * 2;
                    u32::try_from((shown * 2 - decoded).max(0)).ok()
                });
                let number = u32::try_from(shown).ok()?;
                let bytes = if shown == 0 {
                    self.first(output)?
                } else {
                    let syntax = self.sets.sps.slice;
                    let bottom = self.coded.header(0)?.order_bottom;
                    let frame = Repeat {
                        ref_idc: 1,
                        frame_num: low_bits(number, syntax.log2_max_frame_num),
                        order_lsb: low_bits(
                            number
                                .checked_mul(2)?
                                .checked_add(bottom.min(0).unsigned_abs())?,
                            syntax.log2_max_poc_lsb,
                        ),
                        order_bottom: bottom,
                        marking: Marking::Sliding,
                    };
                    let timing = self.timing.zip(output).map(|(timing, output)| Timing {
                        removal: number.saturating_mul(2),
                        output,
                        ..timing.of_frame()
                    });
                    self.repeat(&frame, timing)?
                };
                Some(Made {
                    bytes,
                    key: shown == 0,
                    place: Place::Held {
                        shown,
                        before,
                        unit: self.unit,
                    },
                })
            })
            .collect()
    }

    /// The new start of a stream whose first group starts with an I picture that is no IDR picture: the `leading` units
    /// after it are shown before it, and `held` frames before those.
    fn opened_by_the_i_picture(
        &self,
        shown: &[i64],
        leading: usize,
        held: usize,
        read: &dyn Fn(usize) -> Option<Vec<u8>>,
    ) -> Option<NewStart> {
        let syntax = self.sets.sps.slice;
        let own = self.coded.header(0)?;
        if self.coded.resets() {
            return None;
        }
        let mut sets = self.sets.clone();
        let mut order = Order::new(&sets.sps);
        order.start_at(own);
        let start = order.of(own);
        let after = self.unit + 1;
        let leading = after..after.checked_add(leading)?;
        // How far before the I picture the first of those before it is, in the stream's count.
        let earliest = self.earliest(start, leading.clone(), &sets, read)?;

        // Copies of the I picture stand in the frames before its own ones. Without any it is an IDR picture itself,
        // shown after those its count says are before it (as Canon's camcorders start their recordings).
        let mut made = self.held(held)?;
        let copies = i64::try_from(held).ok()?;
        let count = if copies == 0 {
            0
        } else {
            copies * 2 + (start - earliest)
        };
        // A picture says only the last bits of its count: it is found when it is less than half their range from the
        // reference before it (8.2.1.1).
        if order.size > 0 && copies > 0 && start - earliest + 2 >= order.size / 2 {
            return None;
        }
        let shift = Shift {
            frame_num: low_bits(
                own.frame_num.wrapping_sub(u32::try_from(copies).ok()?),
                syntax.log2_max_frame_num,
            ),
            order: match order.size {
                0 => 0,
                size => u32::try_from((start - count).rem_euclid(size)).ok()?,
            },
            sets: sets.clone(),
        };
        let mut references = References::cut_off(&sets.sps)?;
        order.start_at(own);
        made.push(self.the_i_picture(&shift, copies, &mut references, &mut order)?);

        // The pictures after it, until only their counts change.
        let mut opened = 0;
        for unit in after..shown.len() {
            let is_leading = leading.contains(&unit);
            if !is_leading && !references.others {
                return Some(NewStart {
                    replaced: unit,
                    made,
                    shift: Some(Shift { sets, ..shift }),
                });
            }
            if unit - self.unit > MOST_MADE {
                return None;
            }
            let bytes = read(unit)?;
            let known = sets.pps.clone();
            let coded = Coded::parse(&bytes, &mut sets, false)?;
            if coded.is_idr() {
                return Some(NewStart {
                    replaced: unit,
                    made,
                    shift: None,
                });
            }
            if is_leading && sets.pps != known {
                // A parameter set that would go with the picture.
                return None;
            }
            if h264_sps::opens_a_gop(&bytes) {
                // Once another group has started, the next one has nothing of what was before this one.
                opened += 1;
                references.others &= opened < 2;
            }
            let shown_anew = if is_leading {
                self.in_its_place(&coded, &shift, &mut references, &mut order)?
            } else {
                shifted(&coded, &shift, &sets, &mut references, &mut order)?
            };
            made.push(Made {
                bytes: shown_anew,
                key: false,
                place: Place::Unit(unit),
            });
            if coded.resets() {
                return Some(NewStart {
                    replaced: unit + 1,
                    made,
                    shift: None,
                });
            }
        }
        Some(NewStart {
            replaced: shown.len(),
            made,
            shift: None,
        })
    }

    /// When the first of the units `leading`, shown before the I picture (at `start`), is shown; `start` without any.
    /// `None` when one of them says it is shown after it.
    fn earliest(
        &self,
        start: i64,
        leading: std::ops::Range<usize>,
        sets: &Sets,
        read: &dyn Fn(usize) -> Option<Vec<u8>>,
    ) -> Option<i64> {
        let mut sets = sets.clone();
        let mut order = Order::new(&sets.sps);
        order.start_at(self.coded.header(0)?);
        for picture in 0..self.coded.pictures.len() {
            let _ = order.of(self.coded.header(picture)?);
        }
        let mut earliest = start;
        for unit in leading {
            let bytes = read(unit)?;
            let coded = Coded::parse(&bytes, &mut sets, false)?;
            if coded.is_idr() || coded.resets() {
                return None;
            }
            for picture in 0..coded.pictures.len() {
                let at = order.of(coded.header(picture)?);
                if at >= start {
                    return None;
                }
                earliest = earliest.min(at);
            }
        }
        Some(earliest)
    }

    /// The I picture itself, the `copies` of it before it references no longer; an IDR picture when there are none.
    fn the_i_picture(
        &self,
        shift: &Shift,
        copies: i64,
        references: &mut References,
        order: &mut Order,
    ) -> Option<Made> {
        let mut changed = match self.timing {
            Some(timing) => {
                let removal = u32::try_from(copies.checked_mul(2)?).ok()?;
                self.coded.timed(&self.sets.sps, (removal, timing.output))
            }
            None => Vec::new(),
        };
        let gone = u32::try_from(copies)
            .ok()?
            .min(u32::try_from(references.most).ok()?);
        for (number, picture) in self.coded.pictures.iter().enumerate() {
            let own = &picture.first()?.1.header;
            let at = order.of(own);
            let marking = match (number, own.field) {
                (0, None) => Marking::Operations((0..gone).map(|back| (1, back)).collect()),
                // Both fields of each.
                (0, Some(_)) => Marking::Operations(
                    (0..gone)
                        .flat_map(|back| [(1, back * 2 + 1), (1, back * 2 + 2)])
                        .collect(),
                ),
                _ => references.marking(own)?,
            };
            for (nal, slice) in picture {
                let mut header = shift.header(&slice.header);
                header.marking = marking.clone();
                header.lists =
                    references.lists(&slice.header, at, self.sets.of(&slice.header)?, &header)?;
                let slice = self.coded.slice_with(*nal, slice, &header, &self.sets)?;
                changed.push((*nal, slice));
            }
            let taken_in = Header {
                marking: Marking::Sliding,
                ..own.clone()
            };
            references.decoded(&taken_in, at, Some(shift.header(own).frame_num));
        }
        changed.sort_by_key(|(nal, _)| *nal);
        Some(Made {
            bytes: if copies == 0 {
                self.first(None)?
            } else {
                self.coded.with(&changed)
            },
            key: true,
            place: Place::Unit(self.unit),
        })
    }

    /// A picture that repeats the I picture in place of `coded`, which is shown before it and cannot be decoded.
    fn in_its_place(
        &self,
        coded: &Coded<'_>,
        shift: &Shift,
        references: &mut References,
        order: &mut Order,
    ) -> Option<Vec<u8>> {
        let own = coded.header(0)?;
        let before = references.clone();
        for picture in 0..coded.pictures.len() {
            let header = coded.header(picture)?;
            // (What it says of the references is as it should be.)
            let _ = references.marking(header)?;
            let at = order.of(header);
            references.decoded(header, at, Some(shift.header(header).frame_num));
        }
        let ref_idc = coded
            .pictures
            .iter()
            .flatten()
            .map(|(_, slice)| slice.header.ref_idc)
            .max()?;
        let mut header = shift.header(own);
        header.field = None;
        let marking = match own.marking {
            _ if ref_idc == 0 => Marking::None,
            Marking::Operations(_) => before.marking_to(references, &header)?,
            _ => Marking::Sliding,
        };
        let frame = Repeat {
            ref_idc,
            frame_num: header.frame_num,
            order_lsb: header.order_lsb,
            order_bottom: match coded.second_field(&self.sets) {
                Some(later) => i32::try_from(later).ok()?,
                None => own.order_bottom,
            },
            marking,
        };
        self.repeat(&frame, coded.timing(&self.sets.sps).map(Timing::of_frame))
    }
}

/// The unit `coded`, shown after the first I picture, counted from the new start and without what it says of the
/// references that were cut off.
fn shifted(
    coded: &Coded<'_>,
    shift: &Shift,
    sets: &Sets,
    references: &mut References,
    order: &mut Order,
) -> Option<Vec<u8>> {
    let mut changed = Vec::new();
    for picture in &coded.pictures {
        let first = &picture.first()?.1.header;
        let at = order.of(first);
        let marking = references.marking(first)?;
        for (nal, slice) in picture {
            let own = &slice.header;
            let mut header = shift.header(own);
            header.marking = marking.clone();
            if references.others {
                header.lists = references.lists(own, at, sets.of(own)?, &header)?;
            }
            changed.push((*nal, coded.slice_with(*nal, slice, &header, sets)?));
        }
        references.decoded(first, at, Some(shift.header(first).frame_num));
    }
    Some(coded.with(&changed))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
pub(crate) mod tests {
    use super::*;
    use crate::h264_refs::tests::Meant;
    use crate::h264_slice::made;
    use crate::h264_sps::tests::SPS_1080I;

    /// The frames of a group of pictures.
    pub(crate) const GROUP: i64 = 12;
    /// The sizes the sequence parameter set gives `frame_num` and `pic_order_cnt_lsb`.
    const FRAMES: u32 = 16;
    const ORDERS: i64 = 32;

    /// How a stream to cut is coded.
    #[derive(Debug, Clone, Copy)]
    pub(crate) struct Coding {
        pub(crate) cabac: bool,
        /// Whether the pictures are fields.
        pub(crate) fields: bool,
        /// Whether a B picture has two references in each list, not one.
        pub(crate) two: bool,
        /// How many B pictures are shown before a group's I picture (0 or 2).
        pub(crate) leading: i64,
        /// Whether others refer to the first of two B pictures, which the next P picture then takes away.
        pub(crate) reference_b: bool,
        /// The groups that start with an IDR picture: every how many, from which one on.
        pub(crate) idr: (i64, i64),
    }

    impl Coding {
        /// Each way to code a stream but for its IDR pictures: there are none.
        pub(crate) fn each() -> impl Iterator<Item = Self> {
            (0..16).map(|n| Self {
                cabac: n & 1 == 0,
                leading: n & 2,
                reference_b: n & 4 == 0,
                fields: n & 8 != 0,
                two: false,
                idr: (9, 9),
            })
        }
    }

    /// Marking operations 1 that take away the references `back` frames before a picture of `fields` or a frame.
    fn away(back: u32, fields: bool) -> Marking {
        Marking::Operations(if fields {
            vec![(1, back * 2 - 1), (1, back * 2)]
        } else {
            vec![(1, back - 1)]
        })
    }

    /// Four groups of pictures as `coding` says: the units, in decoding order, and the frames they are shown at.
    pub(crate) fn stream(coding: Coding) -> (Vec<Vec<u8>>, Vec<i64>) {
        let sps = h264_sps::parse(&SPS_1080I).unwrap();
        let pps_nal = made::pps(coding.cabac, 30);
        let pps = Pps::parse(&pps_nal).unwrap();
        let (mut units, mut shown) = (Vec::new(), Vec::new());
        // The counts go on from a recording's that started long before.
        let (mut frame_num, mut first) = (13_u32, -7_i64);
        for group in 0..4 {
            let start = group * GROUP;
            let anchors: &[i64] = if coding.leading == 0 {
                &[0, 3, 6, 9, 11]
            } else {
                &[2, 5, 8, 11]
            };
            let idr = group >= coding.idr.1 && (group - coding.idr.1) % coding.idr.0 == 0;
            let mut before = -1;
            for &anchor in anchors {
                let between = (before + 1..anchor).map(|at| (at, Kind::B, at == before + 1));
                let opens = before == -1;
                let kind = if opens { Kind::I } else { Kind::P };
                for (at, kind, referred) in
                    std::iter::once((anchor, kind, true)).chain(between.clone())
                {
                    let referred = referred && (kind != Kind::B || coding.reference_b);
                    let mut header = made::header(kind, if referred { 2 } else { 0 });
                    if kind == Kind::I && idr {
                        (frame_num, first) = (0, start + at);
                        header.idr = true;
                        header.marking = Marking::Idr;
                    }
                    header.frame_num = frame_num % FRAMES;
                    header.order_lsb =
                        u32::try_from((2 * (start + at - first)).rem_euclid(ORDERS)).unwrap();
                    if kind == Kind::B {
                        let count = if coding.two { 2 } else { 1 };
                        header.active = Some([count, count]);
                        if opens && referred && !idr {
                            // The last P picture of the group before goes.
                            header.marking = away(2, coding.fields);
                        }
                    }
                    if kind == Kind::P && coding.reference_b && !(before == 0 && anchor == 3) {
                        // The B picture decoded last goes; the first reference of the list is the one before it.
                        header.marking = away(1, coding.fields);
                        header.active = Some([1, 1]);
                        header.lists = [Some(vec![(0, if coding.fields { 3 } else { 1 })]), None];
                    }
                    let mut unit = vec![0, 0, 0, 1, 9, 0xF0];
                    if kind == Kind::I {
                        unit.extend_from_slice(&[0, 0, 0, 1, 0x67]);
                        unit.extend_from_slice(&SPS_1080I);
                        unit.extend_from_slice(&[0, 0, 0, 1]);
                        unit.extend_from_slice(&pps_nal);
                    }
                    let number = u32::try_from(units.len()).unwrap();
                    unit.extend_from_slice(&[0, 0, 0, 1]);
                    unit.extend(h264_slice::picture_timing(
                        (number % 13 * 2, 4),
                        3,
                        sps.pic_timing.unwrap(),
                    ));
                    let pictures: &[Option<bool>] = if coding.fields {
                        &[Some(false), Some(true)]
                    } else {
                        &[None]
                    };
                    for &field in pictures {
                        header.field = field;
                        if field == Some(true) {
                            // The second field of an I picture is a P field; what had to go is gone.
                            if kind == Kind::I {
                                let own = header.order_lsb;
                                header = Header {
                                    frame_num: header.frame_num,
                                    order_lsb: own,
                                    field,
                                    ..made::header(Kind::P, 2)
                                };
                            }
                            header.order_lsb += 1;
                            if referred {
                                header.marking = Marking::Sliding;
                            }
                        }
                        // Two slices, with the number of the unit among their data.
                        for first_mb in [0, 2040] {
                            header.first_mb = first_mb;
                            unit.extend_from_slice(&[0, 0, 1]);
                            unit.extend(made::slice(&header, &data_of(units.len()), &sps, &pps));
                        }
                    }
                    units.push(unit);
                    shown.push(start + at);
                    frame_num += u32::from(referred);
                }
                before = anchor;
            }
        }
        (units, shown)
    }

    fn data_of(unit: usize) -> [u8; 6] {
        [0, 0, 1, 0x80 | u8::try_from(unit).unwrap(), 0, 0]
    }

    /// A stream's unit as it is on the disc: its bytes, when it is shown, and which of the stream's it is, with its
    /// data.
    pub(crate) struct Unit {
        pub(crate) bytes: Vec<u8>,
        pub(crate) shown: i64,
        pub(crate) own: Option<usize>,
    }

    /// The stream `units`, shown at `shown`, with its new start.
    fn opened(units: &[Vec<u8>], shown: &[i64]) -> Option<(NewStart, Vec<Unit>)> {
        let start = new_start(shown, 30, &|unit| units.get(unit).cloned())?;
        let key = (0..units.len()).find(|unit| h264_sps::opens_a_gop(&units[*unit]))?;
        let mut found: Vec<Unit> = start
            .made
            .iter()
            .map(|made| match made.place {
                Place::Held { shown, unit, .. } => {
                    assert_eq!(unit, key);
                    Unit {
                        bytes: made.bytes.clone(),
                        shown,
                        own: None,
                    }
                }
                Place::Unit(unit) => Unit {
                    bytes: made.bytes.clone(),
                    shown: shown[unit],
                    own: (shown[unit] >= shown[key]).then_some(unit),
                },
            })
            .collect();
        let mut shift = start.shift.clone();
        for unit in start.replaced..units.len() {
            let bytes = match shift
                .as_ref()
                .map(|shift| shift.apply(&units[unit]).unwrap())
            {
                Some(Shifted::Unit(bytes)) => bytes,
                Some(Shifted::Last(_)) => panic!("no unit says it is the last"),
                Some(Shifted::Ended) | None => {
                    shift = None;
                    units[unit].clone()
                }
            };
            found.push(Unit {
                bytes,
                shown: shown[unit],
                own: Some(unit),
            });
        }
        Some((start, found))
    }

    /// What the pictures of each of `units` refer to: each reference list of each, and the references there are after it,
    /// by the number `own` of the unit a reference is in (and which fields of it). `starts`: the first unit has none
    /// before it.
    fn meant(units: &[(&[u8], Option<usize>)], starts: bool) -> Vec<Vec<Meant>> {
        let mut sets = Sets::new(units[0].0).unwrap();
        let mut order = Order::new(&sets.sps);
        let mut references = References::cut_off(&sets.sps).unwrap();
        references.others = !starts;
        units
            .iter()
            .map(|(bytes, own)| {
                let coded = Coded::parse(bytes, &mut sets, false).unwrap();
                let own = own.map(|own| u32::try_from(own).unwrap());
                (0..coded.pictures.len())
                    .map(|picture| {
                        let header = coded.header(picture).unwrap();
                        let at = order.of(header);
                        let pps = sets.of(header).unwrap();
                        references.meant(header, at, pps, own)
                    })
                    .collect()
            })
            .collect()
    }

    /// The stream of `units`, made from the stream `from`, is one a decoder can start at: an IDR picture first, the
    /// frames counted one by one, shown in the order and as far apart as they are, nothing said of a reference that is
    /// not there, and each index of a reference list that meant a picture still there means that one.
    pub(crate) fn check(units: &[Unit], from: &[Vec<u8>], name: &str) {
        let mut sets = Sets::new(&units[0].bytes).unwrap();
        let mut order = Order::new(&sets.sps);
        let mut references = References::cut_off(&sets.sps).unwrap();
        references.others = false;
        let (mut last, mut apart) = (0, None);
        for (at, unit) in units.iter().enumerate() {
            let name = format!("{name}, unit {at}");
            let coded = Coded::parse(&unit.bytes, &mut sets, false).unwrap();
            let header = coded.header(0).unwrap();
            assert!(at > 0 || header.idr, "{name}");
            if header.idr {
                apart = None;
                assert_eq!(header.frame_num, 0, "{name}");
            } else {
                assert_eq!(header.frame_num, (last + 1) % FRAMES, "{name}");
            }
            for picture in 0..coded.pictures.len() {
                let header = coded.header(picture).unwrap();
                if header.ref_idc > 0 {
                    last = header.frame_num;
                }
                assert!(references.marking(header).is_some(), "{name}: {header:?}");
                let count = order.of(header);
                references.decoded(header, count, None);
                let distance = count - unit.shown * 2 - i64::from(picture == 1);
                assert_eq!(*apart.get_or_insert(distance), distance, "{name}");
            }
            assert!(coded.timing(&sets.sps).is_some(), "{name}");
            if let Some(own) = unit.own {
                for (nal, _) in coded.pictures.iter().flatten() {
                    let data = made::data(coded.nal(*nal).unwrap(), &sets.sps, &sets.pps[0]);
                    assert_eq!(data.as_deref(), Some(&data_of(own)[..]), "{name}");
                }
            }
        }
        let whole: Vec<(&[u8], Option<usize>)> = from
            .iter()
            .enumerate()
            .map(|(own, bytes)| (bytes.as_slice(), Some(own)))
            .collect();
        let part: Vec<(&[u8], Option<usize>)> = units
            .iter()
            .map(|unit| (unit.bytes.as_slice(), unit.own))
            .collect();
        let whole = meant(&whole, false);
        let there = |own: u32| part.iter().any(|unit| unit.1 == usize::try_from(own).ok());
        for (found, (_, own)) in meant(&part, true).iter().zip(&part) {
            let Some(own) = own else {
                continue;
            };
            assert_eq!(found.len(), whole[*own].len(), "{name}, {own}");
            for (found, wanted) in found.iter().zip(&whole[*own]) {
                found.is_that_of(wanted, &there, &format!("{name}, unit {own} of the stream"));
            }
        }
    }

    /// Each kind of stream, cut before each of the units of its first groups: every frame from the first one on is
    /// there, and from the first I picture on they are the stream's own.
    #[test]
    fn a_stream_cut_anywhere_starts_with_its_first_i_picture() {
        for coding in Coding::each() {
            for idr in [(9, 9), (9, 2), (1, 0)] {
                let coding = Coding { idr, ..coding };
                let (whole, shown) = stream(coding);
                for cut in 0..20 {
                    let name = format!("{coding:?} cut at {cut}");
                    let units = &whole[cut..];
                    let first = shown[cut..].iter().min().unwrap();
                    let shown: Vec<i64> = shown[cut..].iter().map(|at| at - first).collect();
                    let (start, opened) =
                        opened(units, &shown).unwrap_or_else(|| panic!("{name}: no new start"));
                    let mut frames: Vec<i64> = opened.iter().map(|unit| unit.shown).collect();
                    frames.sort_unstable();
                    // (A cut can leave a B picture whose neighbour, decoded before it, is gone.)
                    assert_eq!(
                        frames,
                        (0..=*shown.iter().max().unwrap()).collect::<Vec<_>>(),
                        "{name}"
                    );
                    if start.made.is_empty() {
                        assert!(
                            units[0].windows(4).any(|nal| nal == [0, 0, 1, 0x45]),
                            "{name}"
                        );
                    }
                    // Its own data have the number of the unit in the whole stream.
                    let opened: Vec<Unit> = opened
                        .into_iter()
                        .map(|unit| Unit {
                            own: unit.own.map(|own| own + cut),
                            ..unit
                        })
                        .collect();
                    check(&opened, &whole, &name);
                    if let Some(shift) = &start.shift {
                        assert_eq!(Shift::from_bytes(&shift.to_bytes()).as_ref(), Some(shift));
                    }
                }
            }
        }
    }

    #[test]
    fn what_cannot_start_a_title_is_refused() {
        let coding = Coding::each().nth(2).unwrap();
        assert_eq!((coding.leading, coding.reference_b), (2, true));
        let (units, shown) = stream(coding);
        let read = |unit: usize| units.get(unit).cloned();
        // The first I picture is too far from the start, or there is none.
        let later: Vec<i64> = shown.iter().map(|at| at + 31).collect();
        assert_eq!(new_start(&later, 30, &read), None);
        assert_eq!(new_start(&shown[1..8], 30, &|unit| read(unit + 1)), None);
        assert_eq!(new_start(&[], 30, &read), None);
        // Another picture parameter set comes with a picture that would be shown anew, or after it.
        for with in [1, 3] {
            let mut units = units.clone();
            units[with].extend_from_slice(&[0, 0, 1]);
            units[with].extend_from_slice(&made::pps(true, 20));
            let found = new_start(&shown, 30, &|unit| units.get(unit).cloned());
            assert_eq!(found.is_some(), with == 3, "{with}");
        }
        assert_eq!(Shift::from_bytes(&[0; 7]), None);
        assert_eq!(Shift::from_bytes(&[0; 40]), None);
    }

    #[test]
    fn hostile_streams_never_panic() {
        let coding = Coding {
            idr: (9, 2),
            ..Coding::each().nth(3).unwrap()
        };
        let (units, shown) = stream(coding);
        let (units, shown) = (&units[3..], &shown[3..]);
        for unit in 9..16 {
            for at in 0..units[unit].len() {
                for change in [0x01, 0x80, 0xFF] {
                    let read = |number: usize| {
                        let mut bytes = units.get(number)?.clone();
                        if number == unit {
                            bytes[at] ^= change;
                        }
                        Some(bytes)
                    };
                    if let Some(NewStart {
                        replaced,
                        shift: Some(shift),
                        ..
                    }) = new_start(shown, 30, &read)
                    {
                        let _ = read(replaced.max(unit)).map(|bytes| shift.apply(&bytes));
                    }
                }
            }
        }
    }
}
