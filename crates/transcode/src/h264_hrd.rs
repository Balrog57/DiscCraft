//! M6.931: what DiscCraft's encoders leave out of their H.264 and a Blu-ray's has (every one of Encore CS6's): how large a
//! buffer a decoder needs for the stream, and when each picture is taken out of it and shown. It is written on the stream's
//! way onto the disc, so an encode in the cache stays as it is.
//!
//! - HRD parameters in the VUI of the sequence parameter set (ITU-T H.264 E.1.2), for the NAL units and for the VCL ones
//!   alike. M6.933: in place of the ones NVIDIA's encoder wrote itself before (there are encodes with them in caches):
//!   those asked for a buffer of a second at the peak rate, up to 40 Mbit, and their messages said times that are not the
//!   stream's.
//! - A buffering period SEI message (D.1.2) at each picture a player can start at.
//! - A picture timing SEI message (D.1.3) in each access unit, in place of the encoder's own.
//!
//! The delays come from the model of the decoder in Annex C ([`initial_delays`]). The buffer is 30 Mbit, what DiscCraft's
//! multiplexer keeps to. The rate it is filled at is the most a Blu-ray's video has, whatever the stream's own is: a
//! player's transport buffer empties at 1.2 times that rate (ITU-T H.222.0 2.14.3.1), and the packets of a clip come at
//! 47 Mbit/s. (A stream that fits the buffer at some rate fits it at any higher one, for the rate is the most it is filled
//! at, not what it is filled at all the time: `cbr_flag` is 0.)
//!
//! M6.934: the parts of a title may be different encoders' (a graphics card's clip, and the processor's groups of pictures
//! on its chapters and in its gaps), whose parameter sets are not the same. Each part starts with an IDR picture and its
//! own sets, which is where they may change (7.4.1.2.1). They all get the one buffer, whose times go on from part to part,
//! and say the same of the frames a decoder keeps ([`Keeps`]): one that goes by Annex C drops the pictures it has not shown
//! yet where that changes (C.4.4), and ffmpeg showed none of the next part's first 15 to 26.

use crate::h264_slice::{Reader, Writer, escape, picture_timing, plain, read_timing};
use crate::h264_sps::{self, Sps};
use crate::hd::AccessUnit;
use std::num::NonZeroU32;

/// The rate (bit/s) the buffer is filled at.
pub(crate) const BIT_RATE: u32 = 40_000_000;
/// The size (bits) of the buffer a Blu-ray player has for H.264 video.
pub const CPB_SIZE: u32 = 30_000_000;
/// `bit_rate_scale` and `cpb_size_scale` (E.2.2: the two in units of 2 to the power of 6 and of 4 more), the smallest
/// numbers.
const RATE_SCALE: u32 = 3;
const SIZE_SCALE: u32 = 3;
/// How long it takes to fill the empty buffer (90 kHz): the sum of a buffering period's two delays.
const FILLED: u32 = 67_500;
/// The bits of a picture's two delays ([`picture_timing`]).
const DELAY_BITS: u8 = 18;
/// The most bytes a picture timing and a buffering period message take: a start code, the NAL unit's and the message's
/// header, 41 or 42 bits and 139 at the most, the bits that end them, and what emulation prevention can add.
const TIMING_BYTES: usize = 4 + 1 + 2 + 6 + 1 + 4;
const PERIOD_BYTES: usize = 4 + 1 + 2 + 18 + 1 + 10;

/// When the pictures of an access unit leave the buffer and are shown, as their SEI messages say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Times {
    /// `initial_cpb_removal_delay` (90 kHz) of the buffering period it starts.
    starts: Option<u32>,
    /// `cpb_removal_delay`: the clock ticks after the first picture of the buffering period before it (0: the first one).
    removed: u32,
    /// `dpb_output_delay`, clock ticks.
    shown: u32,
}

/// What a title's access units from one on are: how many are before it, and the sequence parameter set (a NAL unit,
/// [`parameter_set`]) they have, when DiscCraft's encoders made them (`None`: they go on the disc as they are).
pub type Part = (usize, Option<Vec<u8>>);

/// A sequence parameter set of a title's.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Set {
    /// The NAL unit, and the one that takes its place.
    own: Vec<u8>,
    made: Vec<u8>,
    sps: Sps,
    /// `seq_parameter_set_id`.
    id: u32,
}

impl Set {
    /// The parameter set `own` with what [`with_hrd`] gives it.
    fn new(own: &[u8], even: Option<bool>, keeps: Option<Keeps>) -> Option<Self> {
        let sps = h264_sps::parse(own.get(1..)?)?;
        let (made, id) = with_hrd(own, even, keeps)?;
        Some(Self {
            own: own.to_vec(),
            made,
            sps,
            id,
        })
    }

    /// The most pictures an access unit is: a frame may be coded as its two fields.
    fn pictures(&self) -> usize {
        if self.sps.frame_mbs_only { 1 } else { 2 }
    }

    /// The most bytes the parameter sets of an access unit get longer: NVIDIA's encoder repeats them before the second
    /// field.
    fn longer(&self) -> usize {
        self.pictures() * self.made.len().saturating_sub(self.own.len())
    }

    /// The most bytes an access unit gets that starts a buffering period, or another.
    fn most(&self, starts: bool) -> usize {
        let start = if starts {
            PERIOD_BYTES + self.longer()
        } else {
            0
        };
        self.pictures() * TIMING_BYTES + start
    }
}

/// The buffer of a stream made by DiscCraft's encoders, for the SEI messages of its access units ([`Hrd::write`]).
#[derive(Debug, Clone)]
pub struct Hrd {
    sets: Vec<Set>,
    /// Which of `sets` the access units from one on have (`None`: they stay as they are).
    parts: Vec<(usize, Option<usize>)>,
    /// The times of each access unit. `None`: nothing is said of the buffer, and what an encoder said is taken out.
    times: Option<Vec<Times>>,
}

impl Hrd {
    /// The buffer of the access units `units` (in the order they are decoded in), whose sequence parameter set is `set`
    /// ([`parameter_set`]): [`Hrd::of`].
    #[must_use]
    pub fn new(set: &[u8], units: &[AccessUnit]) -> Option<Self> {
        Self::of(&[(0, Some(set.to_vec()))], units)
    }

    /// The buffer of a title's access units `units` (in the order they are decoded in), which are `parts`. When there is
    /// nothing true to say of it (the buffer does not hold them, or some of them are not DiscCraft's), what an encoder
    /// said of its own is taken out. `None`: they go on the disc as they are.
    #[must_use]
    pub fn of(parts: &[Part], units: &[AccessUnit]) -> Option<Self> {
        Self::said(parts, units).or_else(|| Self::unsaid(parts, units))
    }

    fn said(parts: &[Part], units: &[AccessUnit]) -> Option<Self> {
        let own = parts
            .iter()
            .map(|(_, set)| set.as_deref())
            .collect::<Option<Vec<_>>>()?;
        let first = h264_sps::parse(own.first()?.get(1..)?)?;
        let clock = Clock::of(&first)?;
        let even = clock.shows_evenly(units);
        let keeps = own
            .iter()
            .enumerate()
            .map(|(part, set)| keeps(set, units_of(parts, part, units)?))
            .reduce(|one, other| Some(one?.and(other?)))?;
        // (What cannot be told stays unsaid, if it is the same in all parts.)
        if keeps.is_none() && own.iter().any(|set| Some(set) != own.first()) {
            return None;
        }
        let mut sets = Vec::new();
        let mut numbered = Vec::with_capacity(parts.len());
        for ((from, _), own) in parts.iter().zip(own) {
            let set = Set::new(own, Some(even), keeps)?;
            // (Their pictures are of one size, and as many a second.)
            let shape = |sps: &Sps| (sps.width, sps.height, sps.frame_mbs_only);
            if shape(&set.sps) != shape(&first) || !Clock::of(&set.sps)?.is_as(&clock) {
                return None;
            }
            numbered.push((*from, Some(number_of(&mut sets, set))));
        }
        let decoded = units
            .iter()
            .enumerate()
            .map(|(at, unit)| {
                let added = set_at(&sets, &numbered, at)?.most(unit.keyframe);
                Some(Decoded {
                    tick: clock.ticks(unit.dts)?,
                    bytes: u64::from(unit.len).checked_add(added as u64)?,
                    starts: unit.keyframe,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let delays = initial_delays(&decoded, &clock, !first.frame_mbs_only)?;
        let mut period = decoded.first()?.tick;
        let times = units
            .iter()
            .zip(&decoded)
            .zip(delays)
            .map(|((unit, decoded), starts)| {
                let most = |ticks: &i64| (0..1 << DELAY_BITS).contains(ticks);
                let removed = decoded.tick.checked_sub(period).filter(most)?;
                let shown = clock.ticks(unit.pts)?.checked_sub(decoded.tick);
                if starts.is_some() {
                    period = decoded.tick;
                }
                Some(Times {
                    starts,
                    removed: u32::try_from(removed).ok()?,
                    shown: u32::try_from(shown.filter(most)?).ok()?,
                })
            })
            .collect::<Option<_>>()?;
        Some(Self {
            sets,
            parts: numbered,
            times: Some(times),
        })
    }

    /// M6.933: `parts` without what an encoder said of the buffer. M6.934: those coded as fields say what [`keeps`] does, in
    /// front of any other. `None` when there is neither.
    fn unsaid(parts: &[Part], units: &[AccessUnit]) -> Option<Self> {
        let mut sets: Vec<Set> = Vec::new();
        let parts = parts
            .iter()
            .enumerate()
            .map(|(part, (from, set))| {
                let made = set.as_ref().and_then(|set| {
                    let own = match kept(set)? {
                        Some(_) => None,
                        None => {
                            keeps(set, units_of(parts, part, units)?).filter(|keeps| keeps.late > 0)
                        }
                    };
                    let says = own.is_some() || buffer_said(set).is_some();
                    says.then(|| Set::new(set, None, own))?
                });
                (*from, made.map(|set| number_of(&mut sets, set)))
            })
            .collect();
        (!sets.is_empty()).then_some(Self {
            sets,
            parts,
            times: None,
        })
    }

    /// The parameter set of the access unit `unit`.
    fn set(&self, unit: usize) -> Option<&Set> {
        set_at(&self.sets, &self.parts, unit)
    }

    /// The bytes [`Hrd::write`] adds to the access unit `unit`, at the most.
    #[must_use]
    pub fn added(&self, unit: usize) -> usize {
        let Some(set) = self.set(unit) else {
            return 0;
        };
        match &self.times {
            Some(times) => times
                .get(unit)
                .map_or(0, |times| set.most(times.starts.is_some())),
            None => set.most(false) + set.longer(),
        }
    }

    /// The access unit `unit`, whose bytes (Annex B) are `data`, with its SEI messages and its sequence parameter set with
    /// the HRD parameters. `None` when it is not made like the stream's first one.
    #[must_use]
    pub fn write(&self, unit: usize, data: &[u8]) -> Option<Vec<u8>> {
        let set = self.set(unit)?;
        let times = match &self.times {
            Some(times) => Some(times.get(unit)?),
            None => None,
        };
        let nals = nals(data, set.sps.frame_mbs_only);
        let pictures = pictures(data, &nals);
        let mut out = Vec::with_capacity(data.len().checked_add(self.added(unit))?);
        for (number, picture) in pictures.iter().enumerate() {
            let structure = pic_struct(data, picture, &set.sps)?;
            // Two pictures are the two fields of a frame, the second a tick after the first.
            let field = matches!(structure, 1 | 2);
            if pictures.len() > if field { 2 } else { 1 } {
                return None;
            }
            let mut messages = Vec::new();
            if let Some(times) = times {
                // (The one after a picture that starts a period is counted from that one.)
                let period = times.starts.filter(|_| number > 0).map(|_| 0);
                let removed = period.unwrap_or(times.removed);
                let removed = removed.checked_add(u32::try_from(number).ok()?)?;
                if let Some(delay) = times.starts.filter(|_| number == 0) {
                    messages.extend([0, 0, 0, 1]);
                    messages.extend(buffering_period(set.id, delay));
                }
                messages.extend([0, 0, 0, 1]);
                messages.extend(picture_timing(
                    (removed, times.shown),
                    structure,
                    (DELAY_BITS, DELAY_BITS),
                ));
            } else {
                messages.extend([0, 0, 0, 1]);
                messages.extend(picture_timing((0, 0), structure, (0, 0)));
            }
            // They come before the other messages, after the parameter sets (D.2.1, 7.4.1.2.3).
            let place = picture.iter().position(|nal| nal.kind <= SEI)?;
            for (at, nal) in picture.iter().enumerate() {
                if at == place {
                    out.append(&mut messages);
                }
                let bytes = data.get(nal.start..nal.end)?;
                match nal.kind {
                    SPS if bytes == set.own => {
                        out.extend_from_slice(data.get(nal.from..nal.start)?);
                        out.extend_from_slice(&set.made);
                    }
                    SPS => return None,
                    SEI => {
                        if let Some(kept) = other_messages(bytes)? {
                            out.extend_from_slice(data.get(nal.from..nal.start)?);
                            out.extend(kept);
                        }
                    }
                    _ => out.extend_from_slice(data.get(nal.from..nal.end)?),
                }
            }
        }
        (!pictures.is_empty()).then_some(out)
    }
}

/// The one of `sets` that the access unit `unit` of a title's `parts` ([`Hrd`]'s) has.
fn set_at<'a>(sets: &'a [Set], parts: &[(usize, Option<usize>)], unit: usize) -> Option<&'a Set> {
    let part = parts.partition_point(|(from, _)| *from <= unit);
    let (_, set) = parts.get(part.checked_sub(1)?)?;
    sets.get((*set)?)
}

/// Where `set` is in `sets`, added to them if it is not yet.
fn number_of(sets: &mut Vec<Set>, set: Set) -> usize {
    let known = sets.iter().position(|known| *known == set);
    known.unwrap_or_else(|| {
        sets.push(set);
        sets.len().saturating_sub(1)
    })
}

/// The access units of the part `part` of a title's `parts`, whose units are `units`.
fn units_of<'a>(parts: &[Part], part: usize, units: &'a [AccessUnit]) -> Option<&'a [AccessUnit]> {
    let (from, _) = parts.get(part)?;
    let end = parts.get(part + 1).map_or(units.len(), |(next, _)| *next);
    units.get(*from..end)
}

/// The sequence parameter set (a NAL unit) of a stream whose first access unit is `unit` (Annex B), when HRD parameters and
/// the messages can be written into the stream: it says how long a frame lasts, and how its pictures are shown.
#[must_use]
pub fn parameter_set(unit: &[u8]) -> Option<Vec<u8>> {
    let nals = nals(unit, false);
    let picture = *pictures(unit, &nals).first()?;
    let kinds = || picture.iter().map(|nal| nal.kind);
    let is_set = |kind: u8| matches!(kind, SPS | PPS);
    let ordered = kinds().rposition(is_set)? < kinds().position(|kind| kind <= SEI)?;
    if !ordered
        || !kinds().any(|kind| kind == 5)
        || kinds().filter(|kind| *kind == SPS).count() != 1
    {
        return None;
    }
    let nal = picture.iter().find(|nal| nal.kind == SPS)?;
    let set = unit.get(nal.start..nal.end)?;
    let sps = h264_sps::parse(set.get(1..)?)?;
    let _ = Clock::of(&sps)?;
    let _ = with_hrd(set, None, None)?;
    let _ = pic_struct(unit, picture, &sps)?;
    Some(set.to_vec())
}

/// The types of NAL units that are told apart here (table 7-1): those of slices are lower, and all others come before them.
const SEI: u8 = 6;
const SPS: u8 = 7;
const PPS: u8 = 8;

/// A NAL unit: its bytes (its header byte first) are `start..end`, with the start code before it `from..end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Nal {
    from: usize,
    start: usize,
    end: usize,
    kind: u8,
}

/// The NAL units of Annex B `unit` (B.1). `one`: it is one picture, and all from its first slice on is taken as one.
fn nals(unit: &[u8], one: bool) -> Vec<Nal> {
    let mut found: Vec<Nal> = Vec::new();
    let mut next = start_code(unit, 0);
    while let Some(code) = next {
        let start = code + 3;
        let Some(kind) = unit.get(start).map(|byte| byte & 0x1F) else {
            break;
        };
        next = if one && kind < SEI {
            None
        } else {
            start_code(unit, start)
        };
        // A zero byte before a start code is its own (`zero_byte`).
        let end = match next {
            Some(next) if next > start && unit.get(next - 1) == Some(&0) => next - 1,
            Some(next) => next,
            None => unit.len(),
        };
        found.push(Nal {
            from: found.last().map_or(0, |nal| nal.end),
            start,
            end,
            kind,
        });
    }
    found
}

/// Where the next start code (0, 0, 1) of `data` is from `from` on.
fn start_code(data: &[u8], from: usize) -> Option<usize> {
    // Where its last byte may be.
    let mut at = from.checked_add(2)?;
    loop {
        match data.get(at)? {
            0 => at += 1,
            1 if data.get(at - 2..at) == Some(&[0, 0]) => return Some(at - 2),
            _ => at += 3,
        }
    }
}

/// The NAL units `nals` of `unit`, picture by picture (7.4.1.2.3, 7.4.1.2.4).
fn pictures<'a>(unit: &[u8], nals: &'a [Nal]) -> Vec<&'a [Nal]> {
    let mut found = Vec::new();
    let (mut from, mut coded) = (0, false);
    for (at, nal) in nals.iter().enumerate() {
        let starts = match nal.kind {
            // A slice of a new picture: `first_mb_in_slice` 0 is a single 1 bit.
            1..SEI => unit.get(nal.start + 1).is_some_and(|byte| *byte >= 0x80),
            SEI..=9 | 14..=18 => true,
            _ => false,
        };
        if coded && starts {
            found.extend(nals.get(from..at));
            (from, coded) = (at, false);
        }
        coded |= nal.kind < SEI;
    }
    found.extend(nals.get(from..).filter(|_| coded));
    found
}

/// How the picture `nals` of `unit` is shown (D.2.3, table D-1): a field picture by its slices, a frame by the encoder's own
/// timing message, or a frame when all of the stream's are. `None` when nothing says it.
fn pic_struct(unit: &[u8], nals: &[Nal], sps: &Sps) -> Option<u32> {
    let slice = nals.iter().find(|nal| nal.kind < SEI)?;
    let coding = h264_sps::picture_coding(unit.get(slice.from..slice.end)?, sps)?;
    if let Some(bottom) = coding.field {
        return Some(if bottom { 2 } else { 1 });
    }
    let told = sps.pic_timing.and_then(|bits| {
        nals.iter()
            .filter(|nal| nal.kind == SEI)
            .find_map(|nal| read_timing(unit.get(nal.start..nal.end)?, bits))
    });
    match told {
        Some((.., shown @ (0 | 3 | 4))) => Some(shown),
        None if sps.frame_mbs_only => Some(0),
        _ => None,
    }
}

/// The SEI NAL unit `nal` without its buffering period and picture timing messages (types 0 and 1), `None` when it has no
/// others. Nothing when it cannot be read (7.3.2.3).
fn other_messages(nal: &[u8]) -> Option<Option<Vec<u8>>> {
    let whole = plain(nal, usize::MAX).bytes;
    // Up to the bits that end it.
    let last = whole.iter().rposition(|byte| *byte != 0)?;
    let messages = whole
        .get(..last)
        .filter(|_| whole.get(last) == Some(&0x80))?;
    let mut kept = messages.get(..1)?.to_vec();
    let mut at = 1_usize;
    while at < messages.len() {
        let from = at;
        let mut number = || {
            let mut value = 0_usize;
            loop {
                let byte = *messages.get(at)?;
                at += 1;
                value = value.checked_add(usize::from(byte))?;
                if byte != 0xFF {
                    return Some(value);
                }
            }
        };
        let (kind, size) = (number()?, number()?);
        at = at.checked_add(size)?;
        let message = messages.get(from..at)?;
        if kind > 1 {
            kept.extend_from_slice(message);
        }
    }
    if kept.len() == messages.len() {
        return Some(Some(nal.to_vec()));
    }
    if kept.len() < 2 {
        return Some(None);
    }
    kept.push(0x80);
    let mut out = Vec::with_capacity(nal.len());
    escape(&mut out, &kept, &mut 0);
    Some(Some(out))
}

/// The sequence parameter set `set` (a NAL unit) with HRD parameters in its VUI, in place of its own if it has any, and what
/// it `keeps`, everything else as it is, and its `seq_parameter_set_id`. `even`: the pictures are shown a frame apart all the
/// time, which a hardware encoder leaves unsaid (`fixed_frame_rate_flag`); without it, the set has no HRD parameters, only
/// the pictures say how they are shown. Without `keeps`, it says of that what it said. `None` when it has no clock
/// ([`Clock::of`]).
fn with_hrd(set: &[u8], even: Option<bool>, keeps: Option<Keeps>) -> Option<(Vec<u8>, u32)> {
    let place = h264_sps::hrd_place(set.get(1..)?)?.checked_add(8)?;
    let whole = plain(set, usize::MAX).bytes;
    // The profile, the constraints and the level are before the identifier.
    let id = Reader {
        data: &whole,
        at: 32,
    }
    .ue()?;
    // fixed_frame_rate_flag (the last of the clock's fields), nal_hrd_parameters_present_flag,
    // vcl_hrd_parameters_present_flag, low_delay_hrd_flag after either's parameters, and pic_struct_present_flag.
    let place = place.checked_sub(1)?;
    let mut bits = Reader {
        data: &whole,
        at: place,
    };
    let fixed = bits.bit()?;
    if skip_hrds(&mut bits)?.is_some() {
        let _low_delay = bits.bit()?;
    }
    let _pictures_say = bits.bit()?;
    // The bit that ends the parameter set.
    let byte = whole.iter().rposition(|byte| *byte != 0)?;
    let last = usize::try_from(whole.get(byte)?.trailing_zeros()).ok()?;
    let end = byte
        .checked_mul(8)?
        .checked_add(7_usize.checked_sub(last)?)?;
    if end < bits.at {
        return None;
    }
    let mut out = Writer::default();
    out.copy(&whole, 0, place);
    if let Some(even) = even {
        out.bit(fixed || even);
        for _ in 0..2 {
            out.bit(true);
            write_hrd(&mut out);
        }
        // low_delay_hrd_flag.
        out.bit(false);
    } else {
        out.bit(fixed);
        out.write(0, 2);
    }
    // pic_struct_present_flag.
    out.bit(true);
    if let Some(keeps) = keeps {
        let from = bits.at;
        if limits(&mut bits)? {
            out.copy(&whole, from, bits.at);
            let _own = (bits.ue()?, bits.ue()?);
        } else {
            // bitstream_restriction_flag, and what is inferred without it of the vectors and the sizes.
            out.write(0b11, 2);
            for value in [2, 1, 15, 15] {
                out.ue(value);
            }
        }
        out.ue(keeps.late);
        out.ue(keeps.frames);
    }
    out.copy(&whole, bits.at, end);
    out.bit(true);
    out.align(false);
    // (After the NAL unit's header, the profile and the constraints.)
    let sps = h264_sps::parse(set.get(1..)?)?;
    if let Some(level) = keeps.and_then(|keeps| level_for(&sps, keeps.frames)) {
        *out.bytes.get_mut(3)? = level;
    }
    let mut made = Vec::with_capacity(out.bytes.len() + 8);
    escape(&mut made, &out.bytes, &mut 0);
    Some((made, id))
}

/// What a parameter set says of the frames a decoder keeps (E.2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Keeps {
    /// The frames decoded before one that are shown after it, at the most (`max_num_reorder_frames`).
    late: u32,
    /// The frames it keeps (`max_dec_frame_buffering`).
    frames: u32,
}

impl Keeps {
    /// What is enough for both.
    fn and(self, other: Self) -> Self {
        Self {
            late: self.late.max(other.late),
            frames: self.frames.max(other.frames),
        }
    }
}

/// Reads `bitstream_restriction_flag`, its value, and if it is set the fields after it but the last two, [`Keeps`].
fn limits(bits: &mut Reader<'_>) -> Option<bool> {
    if !bits.bit()? {
        return Some(false);
    }
    let _vectors_over_the_edge = bits.bit()?;
    // The sizes of a picture and of a macroblock, the lengths of the vectors.
    for _ in 0..4 {
        let _ = bits.ue()?;
    }
    Some(true)
}

/// What the sequence parameter set `set` (a NAL unit) says of the frames a decoder keeps, if it says it.
fn kept(set: &[u8]) -> Option<Option<Keeps>> {
    let whole = plain(set, usize::MAX).bytes;
    let at = h264_sps::hrd_place(set.get(1..)?)?.checked_add(8)?;
    let mut bits = Reader { data: &whole, at };
    if skip_hrds(&mut bits)?.is_some() {
        let _low_delay = bits.bit()?;
    }
    let _pictures_say = bits.bit()?;
    if !limits(&mut bits)? {
        return Some(None);
    }
    Some(Some(Keeps {
        late: bits.ue()?,
        frames: bits.ue()?,
    }))
}

/// The frames a decoder keeps of `units`, whose parameter set is `set` (a NAL unit): as many as that says. NVIDIA's encoder
/// does not say it: as many as the level allows, which is what a decoder takes it for (E.2.1), none of them late if each
/// picture is shown after the one decoded before it. Of frames coded as their fields one is called late all the same:
/// ffmpeg's decoder, told of none, shows no picture of the part behind them until it has gone as far as their last group
/// of pictures.
fn keeps(set: &[u8], units: &[AccessUnit]) -> Option<Keeps> {
    if let Some(said) = kept(set)? {
        return Some(said);
    }
    let in_turn = units
        .array_windows()
        .all(|[before, after]| before.pts < after.pts);
    let sps = h264_sps::parse(set.get(1..)?)?;
    Some(Keeps {
        late: u32::from(!sps.frame_mbs_only),
        frames: allowed(&sps).filter(|_| in_turn)?,
    })
}

/// The least level of a Blu-ray's at which a decoder keeps `frames` pictures of the size of `sps`, when its own level has
/// room for fewer (M6.1087: 720p at level 3.1 in a title with a clip that keeps more than five).
fn level_for(sps: &Sps, frames: u32) -> Option<u8> {
    let has_room = |level| allowed(&Sps { level, ..*sps }).map(|most| most >= frames);
    if has_room(sps.level)? {
        return None;
    }
    let mut higher = [31, 32, 40].into_iter().filter(|level| *level > sps.level);
    higher.find(|level| has_room(*level) == Some(true))
}

/// The most frames a decoder keeps at the level of `sps` (`MaxDpbFrames`, A.3.1 and Table A-1), those of a Blu-ray and
/// around.
fn allowed(sps: &Sps) -> Option<u32> {
    let macroblocks: u32 = match sps.level {
        30 => 8_100,
        31 => 18_000,
        32 => 20_480,
        40 | 41 => 32_768,
        42 => 34_816,
        _ => return None,
    };
    let frame = (sps.width / 16).checked_mul(sps.height / 16)?;
    macroblocks
        .checked_div(frame)
        .map(|frames| frames.clamp(1, 16))
}

/// How large a buffer (bits) the HRD parameters of the sequence parameter set `set` (a NAL unit) ask for; `None` without
/// any.
#[must_use]
pub fn buffer_said(set: &[u8]) -> Option<u64> {
    let whole = plain(set, usize::MAX).bytes;
    let at = h264_sps::hrd_place(set.get(1..)?)?.checked_add(8)?;
    skip_hrds(&mut Reader { data: &whole, at })?
}

/// Reads past the HRD parameters of the NAL units and of the VCL ones, and the flags before them (E.1.1, E.1.2): the
/// largest buffer (bits) they ask for, if there are any.
fn skip_hrds(bits: &mut Reader<'_>) -> Option<Option<u64>> {
    let mut largest = None;
    for _ in 0..2 {
        if !bits.bit()? {
            continue;
        }
        // cpb_cnt_minus1, the two scales; a rate, a size and cbr_flag for each buffer; the four lengths.
        let buffers = bits.ue().filter(|more| *more < 32)?;
        let _rate_scale = bits.read(4)?;
        let scale = bits.read(4)?;
        for _ in 0..=buffers {
            let _rate = bits.ue()?;
            let size = (u64::from(bits.ue()?) + 1) << (4 + scale);
            largest = largest.max(Some(size));
            let _constant = bits.bit()?;
        }
        let _lengths = bits.read(20)?;
    }
    Some(largest)
}

/// Writes `hrd_parameters()` (E.1.2): one buffer.
fn write_hrd(bits: &mut Writer) {
    bits.ue(0);
    bits.write(RATE_SCALE, 4);
    bits.write(SIZE_SCALE, 4);
    bits.ue((BIT_RATE >> (6 + RATE_SCALE)) - 1);
    bits.ue((CPB_SIZE >> (4 + SIZE_SCALE)) - 1);
    // cbr_flag
    bits.bit(false);
    // The bits of the initial delays less one, of a picture's two less one, and of a clock time's offset (none is said;
    // its usual number).
    bits.write(31, 5);
    bits.write(u32::from(DELAY_BITS) - 1, 5);
    bits.write(u32::from(DELAY_BITS) - 1, 5);
    bits.write(24, 5);
}

/// The SEI NAL unit of a buffering period (D.1.2) of the parameter set `id`, whose `initial_cpb_removal_delay` is `delay`.
fn buffering_period(id: u32, delay: u32) -> Vec<u8> {
    let mut message = Writer::default();
    message.ue(id);
    // Of the NAL units, and of the VCL ones.
    for _ in 0..2 {
        message.write(delay, 32);
        message.write(FILLED.saturating_sub(delay), 32);
    }
    // (The identifier's code has an odd number of bits: never a whole number of bytes.)
    message.bit(true);
    message.align(false);
    let size = u8::try_from(message.bytes.len()).unwrap_or(u8::MAX);
    let mut whole = vec![SEI, 0, size];
    whole.append(&mut message.bytes);
    whole.push(0x80);
    let mut out = Vec::with_capacity(whole.len() + 8);
    escape(&mut out, &whole, &mut 0);
    out
}

/// The clock of a stream: a tick is `units / scale` seconds, a frame two ticks (E.2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Clock {
    units: i128,
    scale: i128,
}

impl Clock {
    fn of(sps: &Sps) -> Option<Self> {
        let (units, scale) = sps.timing?;
        (units > 0 && scale > 0).then_some(Self {
            units: units.into(),
            scale: scale.into(),
        })
    }

    /// Whether the other clock's ticks are as long as this one's.
    fn is_as(&self, other: &Self) -> bool {
        self.units * other.scale == other.units * self.scale
    }

    /// The tick of the 90 kHz time `time` of a frame, which is its frame's rounded: each is counted from the start, so it is
    /// never more than that off. `None` when the times are not a frame of this clock apart.
    fn ticks(&self, time: i64) -> Option<i64> {
        let frame = self.units * 2 * 90_000;
        let time = i128::from(time) * self.scale;
        let frames = (time + frame / 2).div_euclid(frame);
        if (time - frames * frame).abs() > self.scale {
            return None;
        }
        i64::try_from(frames * 2).ok()
    }

    /// Whether `units` are shown a frame after one another, none missing.
    fn shows_evenly(&self, units: &[AccessUnit]) -> bool {
        let mut shown: Vec<Option<i64>> = units.iter().map(|unit| self.ticks(unit.pts)).collect();
        shown.sort_unstable();
        shown
            .array_windows()
            .all(|[before, after]| before.is_some() && before.map(|tick| tick + 2) == *after)
    }
}

/// An access unit on its way through the buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Decoded {
    /// When it is taken out, clock ticks.
    tick: i64,
    /// How long it is.
    bytes: u64,
    /// A buffering period starts with it.
    starts: bool,
}

/// The `initial_cpb_removal_delay` (90 kHz) of each buffering period of `units` in the model of Annex C: an access unit's
/// bits come at [`BIT_RATE`] after those of the one before it (C.1.1), no earlier than the two delays before it is taken
/// out, which is a whole number of ticks after the period started (C.1.2). `None` when one is not all in by then.
///
/// - The buffer never holds too much: what is in it came in the last [`FILLED`], which is how long it takes to fill it.
/// - The longest delay is the one that leaves the most time, and it may be no longer than the time that has passed since the
///   bits before the period were in (C.3): a player that starts there has them as early as one that does not.
/// - `fields`: an access unit may be two, a frame's fields, the second taken out (and so to come, too) a tick later. All of it
///   is in before the first is taken out, though none of it comes before the second may.
fn initial_delays(units: &[Decoded], clock: &Clock, fields: bool) -> Option<Vec<Option<u32>>> {
    // All in parts of a second that the ticks, the bits and 90 kHz are whole numbers of.
    let rate = i128::from(BIT_RATE);
    let tick = clock.units * rate * 90_000;
    let bit = clock.scale * 90_000;
    let unit_90k = clock.scale * rate;
    let filled = i128::from(FILLED) * unit_90k;
    let second = if fields { tick } else { 0 };
    let mut delays = Vec::with_capacity(units.len());
    // When the bits before are in.
    let mut arrived = None;
    let mut before = None;
    for unit in units {
        if before.is_some_and(|before| unit.tick <= before) {
            return None;
        }
        before = Some(unit.tick);
        let removed = i128::from(unit.tick) * tick;
        let delay = if unit.starts {
            let passed = arrived.map_or(filled, |arrived| removed - arrived) / unit_90k;
            let delay = u32::try_from(passed.min(FILLED.into())).ok()?;
            Some(NonZeroU32::new(delay)?.get())
        } else {
            // (The stream's first one starts a period.)
            let _ = arrived?;
            None
        };
        let waits = delay.map_or(filled, |delay| i128::from(delay) * unit_90k);
        let starts = (removed - waits).max(removed + second - filled);
        let comes = arrived.map_or(starts, |arrived: i128| arrived.max(starts));
        let bits = i128::from(unit.bytes) * 8;
        let in_by = comes + bits * bit;
        if in_by > removed {
            return None;
        }
        arrived = Some(in_by);
        delays.push(delay);
    }
    Some(delays)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;
    use crate::h264_sps::tests::{SPS_1080I, bits};

    /// The parameter sets of the processor's 1080p 23.976, 1080i 59.94 and 720p 50 (whose clock has bytes that look like a
    /// start code), and of a graphics card's 1080p 23.976.
    const FRAMES: [u8; 29] = [
        0x67, 0x64, 0x00, 0x29, 0xac, 0x2c, 0xa4, 0x01, 0xe0, 0x08, 0x9f, 0x97, 0x01, 0x6a, 0x02,
        0x02, 0x02, 0x80, 0x00, 0x01, 0xf4, 0x80, 0x00, 0x5d, 0xc0, 0x47, 0x8c, 0x18, 0x89,
    ];
    const FIELDS: [u8; 29] = [
        0x67, 0x64, 0x00, 0x29, 0xac, 0x2c, 0xa4, 0x01, 0xe0, 0x11, 0x3f, 0x78, 0x0b, 0x50, 0x10,
        0x10, 0x14, 0x00, 0x00, 0x0f, 0xa4, 0x00, 0x03, 0xa9, 0x82, 0x7c, 0x60, 0xc4, 0x48,
    ];
    const FIFTY: [u8; 30] = [
        0x67, 0x64, 0x00, 0x29, 0xac, 0x2c, 0xa4, 0x01, 0x40, 0x16, 0xec, 0x05, 0xa8, 0x08, 0x08,
        0x0a, 0x00, 0x00, 0x03, 0x00, 0x02, 0x00, 0x00, 0x03, 0x00, 0xc9, 0x1e, 0x30, 0x62, 0x24,
    ];
    const CARD: [u8; 28] = [
        0x67, 0x64, 0x00, 0x29, 0xac, 0x2b, 0x40, 0x3c, 0x01, 0x13, 0xf2, 0xe0, 0x2d, 0x40, 0x40,
        0x40, 0x50, 0x00, 0x00, 0x3e, 0x90, 0x00, 0x0b, 0xb8, 0x00, 0xf1, 0xc2, 0xaa,
    ];

    /// What NVIDIA's encoder writes for 1080i 59.94 as fields and for 1080p 23.976, and what it wrote before M6.933.
    const CARD_FIELDS: [u8; 26] = [
        0x67, 0x64, 0x00, 0x29, 0xac, 0x2c, 0xac, 0x07, 0x80, 0x44, 0x7d, 0xe0, 0x2d, 0x40, 0x40,
        0x40, 0x50, 0x00, 0x00, 0x3e, 0x90, 0x00, 0x0e, 0xa6, 0x08, 0x40,
    ];
    const CARD_FRAMES: [u8; 26] = [
        0x67, 0x64, 0x00, 0x29, 0xac, 0x2b, 0x20, 0x0f, 0x00, 0x44, 0xfc, 0xb8, 0x0b, 0x50, 0x10,
        0x10, 0x14, 0x00, 0x00, 0x0f, 0xa4, 0x00, 0x02, 0xee, 0x02, 0x10,
    ];
    const OLD_FIELDS: [u8; 41] = [
        0x67, 0x64, 0x00, 0x29, 0xac, 0x2c, 0xac, 0x07, 0x80, 0x44, 0x7d, 0xe0, 0x2d, 0x40, 0x40,
        0x40, 0x50, 0x00, 0x00, 0x3e, 0x90, 0x00, 0x0e, 0xa6, 0x0e, 0x00, 0x00, 0x03, 0x00, 0x26,
        0x25, 0xa0, 0x00, 0x00, 0x13, 0x12, 0xd0, 0x2e, 0xf2, 0xe0, 0xa0,
    ];
    const OLD_FRAMES: [u8; 40] = [
        0x67, 0x64, 0x00, 0x29, 0xac, 0x2b, 0x20, 0x0f, 0x00, 0x44, 0xfc, 0xb8, 0x0b, 0x50, 0x10,
        0x10, 0x14, 0x00, 0x00, 0x0f, 0xa4, 0x00, 0x02, 0xee, 0x03, 0x80, 0x00, 0x00, 0x1c, 0x9c,
        0x38, 0x00, 0x00, 0x39, 0x38, 0x70, 0xbb, 0xcb, 0x82, 0x80,
    ];

    /// The bits of a parameter set before its trailing ones.
    fn bits_of(set: &[u8]) -> Vec<bool> {
        let whole = plain(set, usize::MAX).bytes;
        let mut reader = Reader {
            data: &whole,
            at: 0,
        };
        let mut found = Vec::new();
        while let Some(bit) = reader.bit() {
            found.push(bit);
        }
        let last = found.iter().rposition(|bit| *bit).unwrap();
        found.truncate(last);
        found
    }

    /// [`with_hrd`], with the frames a title of nothing else keeps.
    fn with(set: &[u8], even: bool) -> (Vec<u8>, u32) {
        with_hrd(set, Some(even), keeps(set, &[])).unwrap()
    }

    #[test]
    fn a_parameter_set_gets_the_buffer_and_stays_as_it_is_otherwise() {
        for (set, said, even) in [
            (&FRAMES[..], 0, false),
            (&FIELDS, 1, false),
            (&FIFTY, 0, false),
            (&CARD, 0, true),
        ] {
            let before = h264_sps::parse(&set[1..]).unwrap();
            let (made, id) = with(set, even);
            assert_eq!(id, 0);
            assert!(
                !made
                    .array_windows()
                    .any(|bytes| matches!(bytes, [0, 0, 0..3]))
            );
            let after = h264_sps::parse(&made[1..]).unwrap();
            let same = Sps {
                pic_timing: Some((18, 18)),
                ..before
            };
            assert_eq!(after, same);
            // The flags that were there (no HRD parameters, and whether the pictures say how they are shown), and what is
            // in their place.
            let place = h264_sps::hrd_place(&set[1..]).unwrap() + 8;
            let (own, new) = (bits_of(set), bits_of(&made));
            let longer = new.len() - own.len();
            assert_eq!(own[..place - 1], new[..place - 1]);
            assert_eq!((own[place - 1], new[place - 1]), (!even, true));
            assert_eq!(own[place..place + 3], [false, false, said == 1]);
            assert_eq!(own[place + 3..], new[place + 3 + longer..]);
            let whole = plain(&made, usize::MAX).bytes;
            let mut reader = Reader {
                data: &whole,
                at: place,
            };
            for _ in 0..2 {
                assert!(reader.bit().unwrap());
                assert_eq!(reader.ue(), Some(0));
                let (rate, size) = (reader.read(4).unwrap(), reader.read(4).unwrap());
                assert_eq!((reader.ue().unwrap() + 1) << (6 + rate), 40_000_000);
                assert_eq!((reader.ue().unwrap() + 1) << (4 + size), 30_000_000);
                assert_eq!(reader.bit(), Some(false));
                assert_eq!(reader.read(20), Some(31 << 15 | 17 << 10 | 17 << 5 | 24));
            }
            assert_eq!(reader.read(2), Some(0b01));
            assert_eq!(reader.at, place + 3 + longer);
            // Not twice; and they can be taken out again.
            assert_eq!(with(&made, even).0, made);
            let without = with_hrd(&made, None, None).unwrap().0;
            assert_eq!(buffer_said(&without), None);
            assert_eq!(with(&without, even).0, made);
        }
    }

    /// M6.933: an encode made before NVIDIA's encoder was told to say nothing of the buffer: its parameter sets of 1080i
    /// 59.94 and 1080p 23.976, which ask for 40 Mbit and for 30.
    #[test]
    fn a_cards_own_buffer_is_replaced() {
        for (old, set, asked, delays) in [
            (&OLD_FIELDS[..], &CARD_FIELDS[..], 40_000_000, (16, 6)),
            (&OLD_FRAMES, &CARD_FRAMES, 30_000_000, (16, 6)),
        ] {
            assert_eq!(buffer_said(old), Some(asked));
            assert_eq!(buffer_said(set), None);
            let sps = h264_sps::parse(&old[1..]).unwrap();
            assert_eq!(sps.pic_timing, Some(delays));
            // The same as the ones it writes now get.
            let (made, _) = with(old, true);
            assert_eq!(made, with(set, true).0);
            assert_eq!(buffer_said(&made), Some(u64::from(CPB_SIZE)));
            assert_eq!(with(old, false).0, made);
        }
        let with = [&[0x67][..], &SPS_1080I].concat();
        assert_eq!(buffer_said(&with), Some(49_600_000));
        assert_eq!(buffer_said(&FRAMES), None);
        for at in 0..OLD_FIELDS.len() {
            let _ = with_hrd(&OLD_FIELDS[..at], None, None);
            let _ = buffer_said(&OLD_FIELDS[..at]);
        }
    }

    /// The time (90 kHz) of frame `number` at 23.976 frames a second, as an index has it.
    fn film(number: i64) -> i64 {
        (number * 1001 * 90_000).div_euclid(24_000)
    }

    fn film_clock() -> Clock {
        Clock {
            units: 1001,
            scale: 48_000,
        }
    }

    /// Three hours of 23.976, whose frames' times are rounded: each is two ticks after the one before it.
    #[test]
    fn rounded_times_never_drift() {
        let clock = film_clock();
        for frame in -2..3 * 3600 * 24 {
            assert_eq!(clock.ticks(film(frame)), Some(frame * 2));
        }
        // Not this clock's frames: 24 a second, from the second one on for long.
        assert_eq!(clock.ticks(3750), None);
        assert_eq!(clock.ticks(i64::MAX), None);
    }

    /// An access unit every frame, a period starting every `group` of them.
    fn decoded(sizes: &[u64], group: usize) -> Vec<Decoded> {
        sizes
            .iter()
            .enumerate()
            .map(|(at, bytes)| Decoded {
                tick: at as i64 * 2,
                bytes: *bytes,
                starts: at % group == 0,
            })
            .collect()
    }

    /// The model of Annex C with each bit's time in seconds: whether the delays hold (nothing late, the buffer never over
    /// its size, no delay longer than C.3 allows).
    fn holds(units: &[Decoded], delays: &[Option<u32>], clock: &Clock) -> bool {
        const CLOSE: f64 = 1e-9;
        let tick = clock.units as f64 / clock.scale as f64;
        let filled = f64::from(FILLED) / 90_000.0;
        let first = f64::from(delays[0].unwrap()) / 90_000.0;
        let removed = |unit: &Decoded| first + (unit.tick - units[0].tick) as f64 * tick;
        let mut came: Vec<(f64, f64)> = Vec::new();
        for (unit, delay) in units.iter().zip(delays) {
            let before = came.last().map_or(0.0, |(_, end)| *end);
            let waits = delay.map_or(filled, |delay| f64::from(delay) / 90_000.0);
            if !came.is_empty() && delay.is_some() && waits > removed(unit) - before + CLOSE {
                return false;
            }
            let from = before.max(removed(unit) - waits);
            let end = from + unit.bytes as f64 * 8.0 / f64::from(BIT_RATE);
            if end > removed(unit) + CLOSE {
                return false;
            }
            came.push((from, end));
        }
        // The most is in right before a picture is taken out.
        units.iter().enumerate().all(|(at, unit)| {
            let now = removed(unit);
            let held: f64 = came
                .iter()
                .skip(at)
                .map(|(from, end)| (now.min(*end) - from).max(0.0) * f64::from(BIT_RATE))
                .sum();
            held <= f64::from(CPB_SIZE) + 1.0
        })
    }

    #[test]
    fn the_delays_are_those_of_the_model() {
        let clock = film_clock();
        // Frames of 208,541 bytes are 40 Mbit/s. At 100,000 the buffer is as full as may be before each period.
        let steady = decoded(&[100_000; 60], 24);
        let delays = initial_delays(&steady, &clock, false).unwrap();
        assert_eq!(delays[0], Some(FILLED));
        assert_eq!(delays.iter().flatten().count(), 3);
        assert_eq!(delays[24], Some(FILLED));
        assert!(holds(&steady, &delays, &clock));
        // After a large picture the next period starts with less in front of it, as long as all comes in time.
        let mut sizes = vec![50_000; 48];
        sizes[20] = 3_700_000;
        let burst = decoded(&sizes, 24);
        let delays = initial_delays(&burst, &clock, false).unwrap();
        // 3.75 MB were there when picture 20 was taken out: the last bits 0.01 s before that, then those of three more.
        // The fourth is taken out 4 frames (15,015) later.
        let in_by = 15_015 + 900 - 3 * 900;
        let found = delays[24].unwrap();
        assert!(found.abs_diff(in_by) <= 1, "{found}");
        assert!(holds(&burst, &delays, &clock));
        // One that starts a period later than the bits allow is not what C.3 allows.
        let mut late = delays.clone();
        late[24] = Some(found + 10);
        assert!(!holds(&burst, &late, &clock));
        // Too large for the buffer, and too much for the rate.
        sizes[20] = 3_760_000;
        assert_eq!(initial_delays(&decoded(&sizes, 24), &clock, false), None);
        let much = decoded(&[230_000; 480], 24);
        assert_eq!(initial_delays(&much, &clock, false), None);
        assert!(initial_delays(&much[..150], &clock, false).is_some());
        // The second field of a frame comes no earlier than a tick after the first: so much less fits.
        let sizes = [3_700_000, 10_000, 10_000];
        assert!(initial_delays(&decoded(&sizes, 24), &clock, false).is_some());
        assert_eq!(initial_delays(&decoded(&sizes, 24), &clock, true), None);
        // A stream that does not start with a period, and times that do not go on.
        assert_eq!(initial_delays(&steady[1..], &clock, false), None);
        let mut back = steady.clone();
        back[5].tick = back[4].tick;
        assert_eq!(initial_delays(&back, &clock, false), None);
        assert_eq!(initial_delays(&[], &clock, false), Some(Vec::new()));
    }

    /// Sizes all over the place: what the model lets through holds, coded as frames or as fields (each its own unit then),
    /// and much of it goes through.
    #[test]
    fn delays_that_are_found_hold() {
        let mut seed = 1_u64;
        let mut random = |most: u64| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963);
            (seed >> 33) % most
        };
        let clock = film_clock();
        let mut found = 0;
        for _ in 0..300 {
            let most = 1 + random(500_000);
            let key = random(3_000_000);
            let group = 2 + random(40) as usize;
            let sizes: Vec<u64> = (0..120)
                .map(|at| 1 + random(most) + if at % group == 0 { key } else { 0 })
                .collect();
            let units = decoded(&sizes, group);
            if let Some(delays) = initial_delays(&units, &clock, false) {
                assert!(holds(&units, &delays, &clock));
                found += 1;
            }
            if let Some(delays) = initial_delays(&units, &clock, true) {
                // Each unit's two fields, of any share of it.
                let mut fields = Vec::new();
                let mut said = Vec::new();
                for (unit, delay) in units.iter().zip(&delays) {
                    let first = random(unit.bytes + 1);
                    fields.push(Decoded {
                        bytes: first,
                        ..*unit
                    });
                    fields.push(Decoded {
                        tick: unit.tick + 1,
                        bytes: unit.bytes - first,
                        starts: false,
                    });
                    said.extend([*delay, None]);
                }
                assert!(holds(&fields, &said, &clock));
            }
        }
        assert!((100..300).contains(&found), "{found}");
    }

    const CODE: [u8; 4] = [0, 0, 0, 1];
    const DELIMITER: [u8; 2] = [9, 0x10];
    const PICTURE_SET: [u8; 4] = [0x68, 0xee, 0xbc, 0xb0];
    /// A user data message, as an encoder signs its stream with.
    const SIGNED: [u8; 7] = [6, 5, 3, 0xAB, 0xCD, 0xEF, 0x80];
    const IDR: [u8; 3] = [0x65, 0xb8, 0x22];
    const SECOND: [u8; 3] = [0x65, 0x40, 0x22];

    /// The access unit of `nals`.
    fn unit(nals: &[&[u8]]) -> Vec<u8> {
        nals.iter()
            .flat_map(|nal| CODE.iter().chain(*nal).copied())
            .collect()
    }

    /// The NAL units of `data`.
    fn of(data: &[u8]) -> Vec<&[u8]> {
        nals(data, false)
            .iter()
            .map(|nal| &data[nal.start..nal.end])
            .collect()
    }

    /// A 23.976 stream I P B B P B B, in groups of `group`, each unit of `sizes` bytes.
    fn index(sizes: &[u32], group: usize) -> Vec<AccessUnit> {
        let mut offset = 0;
        sizes
            .iter()
            .enumerate()
            .map(|(at, len)| {
                let (start, place) = (at / group * group, at % group);
                let shown = match place {
                    0 => 0,
                    _ if place % 3 == 1 => (place + 2).min(group - 1),
                    _ => place - 1,
                };
                offset += u64::from(*len);
                AccessUnit {
                    offset: offset - u64::from(*len),
                    len: *len,
                    pts: film((start + shown) as i64),
                    dts: film(at as i64 - 1),
                    keyframe: place == 0,
                }
            })
            .collect()
    }

    #[test]
    fn every_picture_says_when_it_is_taken_out_and_shown() {
        let first = unit(&[&DELIMITER, &FRAMES, &PICTURE_SET, &SIGNED, &IDR, &SECOND]);
        let set = parameter_set(&first).unwrap();
        assert_eq!(set, FRAMES);
        let index = index(&[60_000; 14], 7);
        let hrd = Hrd::new(&set, &index).unwrap();
        let made = with(&FRAMES, false).0;
        let timing =
            |removed, shown, structure| picture_timing((removed, shown), structure, (18, 18));
        let written = hrd.write(0, &first).unwrap();
        assert_eq!(
            of(&written),
            [
                &DELIMITER[..],
                &made,
                &PICTURE_SET,
                &buffering_period(0, FILLED),
                &timing(0, 2, 0),
                &SIGNED,
                &IDR,
                &SECOND,
            ]
        );
        assert!(written.len() <= first.len() + hrd.added(0));
        // P (shown three frames after it is taken out), B, B.
        let other = unit(&[&DELIMITER, &[0x41, 0x9a, 0x22], &[0x41, 0x42]]);
        for (at, removed, shown) in [(1, 2, 6), (2, 4, 0), (3, 6, 0), (4, 8, 6)] {
            let written = hrd.write(at, &other).unwrap();
            let expected = timing(removed, shown, 0);
            assert_eq!(
                of(&written),
                [
                    &DELIMITER[..],
                    &expected,
                    &[0x41, 0x9a, 0x22],
                    &[0x41, 0x42]
                ]
            );
            assert!(written.len() <= other.len() + hrd.added(at));
        }
        // The next group's is counted from this one's, and starts a period of its own.
        let written = hrd.write(7, &first).unwrap();
        assert_eq!(
            of(&written)[3..5],
            [buffering_period(0, FILLED), timing(14, 2, 0)]
        );
        assert_eq!(of(&hrd.write(8, &other).unwrap())[1], timing(2, 6, 0));
        assert_eq!(hrd.write(14, &first), None);
        // DiscCraft's own reader finds them: the delays after the parameter set's bits, and no first field.
        let sps = h264_sps::first_in_annex_b(&written).unwrap();
        assert_eq!(sps.pic_timing, Some((18, 18)));
        assert_eq!(read_timing(of(&written)[4], (18, 18)), Some((14, 2, 0)));
    }

    /// The 1080i formats: a frame is said to be shown as the encoder says it, in place of its own message; its two fields
    /// are two pictures, a tick apart.
    #[test]
    fn frames_of_fields_keep_their_order() {
        // `pic_struct` 3 (the top field first) or 4, as the encoder writes it without HRD parameters.
        let own = |structure: u8| [6, 1, 1, structure << 4 | 2, 0x80];
        // first_mb 0, type I, set 0, four bits more of frame_num than in SPS_1080I: field_pic_flag, bottom_field_flag.
        let slice = |header: u8, rest: &str| {
            let text = format!("1 0001000 1 00000000 {rest}");
            [&[header][..], &bits(&text)].concat()
        };
        let frame = unit(&[
            &DELIMITER,
            &FIELDS,
            &PICTURE_SET,
            &own(4),
            &slice(0x65, "0 1 1"),
        ]);
        let set = parameter_set(&frame).unwrap();
        let time = |at: i64| at * 3003;
        let index: Vec<AccessUnit> = (0..4)
            .map(|at| AccessUnit {
                offset: at as u64 * 50_000,
                len: 50_000,
                pts: time(at),
                dts: time(at),
                keyframe: at == 0 || at == 3,
            })
            .collect();
        let hrd = Hrd::new(&set, &index).unwrap();
        let written = hrd.write(0, &frame).unwrap();
        let timing = |removed, structure| picture_timing((removed, 0), structure, (18, 18));
        assert_eq!(
            of(&written)[3..],
            [
                buffering_period(0, FILLED),
                timing(0, 4),
                slice(0x65, "0 1 1")
            ]
        );
        let sps = h264_sps::first_in_annex_b(&written).unwrap();
        assert_eq!(
            h264_sps::top_field_first_in_annex_b(&written, &sps),
            Some(false)
        );
        // The fields of the second frame, the bottom one first; filler data between them, as a card writes it.
        let (bottom, top) = (slice(0x41, "1 1 1"), slice(0x41, "1 0 1"));
        let pair = unit(&[
            &DELIMITER,
            &own(2),
            &bottom,
            &[12, 0xFF, 0x80],
            &DELIMITER,
            &own(1),
            &top,
        ]);
        let written = hrd.write(1, &pair).unwrap();
        assert_eq!(
            of(&written),
            [
                &DELIMITER[..],
                &timing(2, 2),
                &bottom,
                &[12, 0xFF, 0x80],
                &DELIMITER,
                &timing(3, 1),
                &top,
            ]
        );
        assert!(written.len() <= pair.len() + hrd.added(1));
        // A period that starts with two fields: the second is counted from the first.
        let first = slice(0x65, "1 0 1 1");
        let pair = unit(&[
            &DELIMITER,
            &FIELDS,
            &PICTURE_SET,
            &own(1),
            &first,
            &DELIMITER,
            &own(2),
            &bottom,
        ]);
        let written = hrd.write(3, &pair).unwrap();
        assert_eq!(
            of(&written)[3..],
            [
                &buffering_period(0, FILLED)[..],
                &timing(6, 1),
                &first,
                &DELIMITER,
                &timing(1, 2),
                &bottom,
            ]
        );
        // A frame that does not say its order, and two frames in a unit.
        assert_eq!(
            hrd.write(2, &unit(&[&DELIMITER, &slice(0x41, "0 1")])),
            None
        );
        let frame = [&DELIMITER[..], &own(3), &slice(0x41, "0 1")];
        assert!(hrd.write(2, &unit(&frame)).is_some());
        assert_eq!(hrd.write(2, &unit(&[frame, frame].concat())), None);
    }

    /// M6.933: frames NVIDIA's encoder coded as their two fields, as it wrote them before (a buffer of its own, with a
    /// period in each field of a frame that starts one) and as it does now: the same on the disc. Beside a clip that goes
    /// on as it is, nothing is said of their buffer.
    #[test]
    fn what_a_card_said_of_its_buffer_is_gone() {
        let slice = |header: u8, rest: &str| {
            let text = format!("1 0001000 1 00000000 {rest}");
            [&[header][..], &bits(&text)].concat()
        };
        let (top, bottom) = (slice(0x65, "1 0 1 1"), slice(0x61, "1 1 1"));
        // Its own messages, the delays in 16 and 6 bits.
        let own = |removed, structure| picture_timing((removed, 2), structure, (16, 6));
        let period = [6, 0, 7, 0x80, 0x9E, 0x34, 0, 0x11, 0x94, 0x40, 0x80];
        let first = |set: &[u8], said: bool| {
            let mut nals = Vec::new();
            for (field, slice) in [(1, &top), (2, &bottom)] {
                nals.extend([DELIMITER.to_vec(), set.to_vec(), PICTURE_SET.to_vec()]);
                if said {
                    nals.extend([period.to_vec(), own(field - 1, field)]);
                }
                nals.push(slice.clone());
            }
            let nals: Vec<&[u8]> = nals.iter().map(Vec::as_slice).collect();
            unit(&nals)
        };
        let (old, new) = (first(&OLD_FIELDS, true), first(&CARD_FIELDS, false));
        let index: Vec<AccessUnit> = (0..40)
            .map(|at| AccessUnit {
                offset: at as u64 * 50_000,
                len: 50_000,
                pts: at * 3003,
                dts: at * 3003,
                keyframe: at % 30 == 0,
            })
            .collect();
        let written = |unit: &[u8], at: usize| {
            let hrd = Hrd::new(&parameter_set(unit).unwrap(), &index).unwrap();
            let written = hrd.write(at, unit).unwrap();
            assert!(written.len() <= unit.len() + hrd.added(at));
            written
        };
        let timing = |removed, structure| picture_timing((removed, 0), structure, (18, 18));
        let made = with(&CARD_FIELDS, true).0;
        for (at, removed) in [(0, 0), (30, 60)] {
            assert_eq!(written(&old, at), written(&new, at));
            assert_eq!(
                of(&written(&old, at)),
                [
                    &DELIMITER[..],
                    &made,
                    &PICTURE_SET,
                    &buffering_period(0, FILLED),
                    &timing(removed, 1),
                    &top,
                    &DELIMITER,
                    &made,
                    &PICTURE_SET,
                    &timing(1, 2),
                    &bottom,
                ]
            );
        }
        // In front of a clip that goes on as it is, which starts with the third unit. M6.934: the frames a decoder keeps
        // are said there too.
        let bare = with_hrd(&OLD_FIELDS, None, keeps(&OLD_FIELDS, &[]))
            .unwrap()
            .0;
        let shown = |structure| picture_timing((0, 0), structure, (0, 0));
        for (first, at) in [&old, &new]
            .iter()
            .flat_map(|first| [0, 1, 4].map(|at| (*first, at)))
        {
            let set = parameter_set(first);
            let hrd = Hrd::of(&[(0, set.clone()), (2, None), (4, set)], &index).unwrap();
            let written = hrd.write(at, first).unwrap();
            assert!(written.len() <= first.len() + hrd.added(at));
            assert_eq!((hrd.write(2, first), hrd.added(2)), (None, 0));
            assert_eq!(
                of(&written),
                [
                    &DELIMITER[..],
                    &bare,
                    &PICTURE_SET,
                    &shown(1),
                    &top,
                    &DELIMITER,
                    &bare,
                    &PICTURE_SET,
                    &shown(2),
                    &bottom,
                ]
            );
        }
        // The processor's have nothing to take out and all of it said, and the card's frames get nothing.
        for set in [&FIELDS[..], &CARD_FRAMES] {
            assert!(Hrd::of(&[(0, Some(set.to_vec())), (2, None)], &index).is_none());
        }
        // And a stream the buffer does not hold says nothing of it.
        let large: Vec<AccessUnit> = index
            .iter()
            .map(|unit| AccessUnit {
                len: 3_800_000,
                ..unit.clone()
            })
            .collect();
        let hrd = Hrd::new(&OLD_FIELDS, &large).unwrap();
        assert_eq!(of(&hrd.write(0, &old).unwrap())[1], bare);
        assert!(Hrd::new(&FIELDS, &large).is_none());
    }

    /// M6.934: a title of a clip a graphics card encoded, a group of pictures of the processor's on a chapter, and one of
    /// NVIDIA's: one buffer whose times go on, and as many frames kept in each parameter set as any of them needs.
    #[test]
    fn the_parts_of_a_title_have_one_buffer() {
        // I P, I P B B, I P, decoded a frame before the first one is shown.
        let shown = [0, 1, 2, 5, 3, 4, 6, 7];
        let index: Vec<AccessUnit> = (0..8)
            .map(|at| AccessUnit {
                offset: at as u64 * 60_000,
                len: 60_000,
                pts: film(shown[at]),
                dts: film(at as i64 - 1),
                keyframe: matches!(at, 0 | 2 | 6),
            })
            .collect();
        let first = |set: &[u8]| unit(&[&DELIMITER, set, &PICTURE_SET, &IDR]);
        let title = |sets: [&[u8]; 3]| {
            let parts = [0, 2, 6].iter().zip(sets);
            let parts: Vec<Part> = parts
                .map(|(from, set)| (*from, parameter_set(&first(set))))
                .collect();
            Hrd::of(&parts, &index)
        };
        assert_eq!(
            [&CARD[..], &FRAMES, &CARD_FRAMES, &CARD_FIELDS].map(|set| {
                let keeps = keeps(set, &[]).unwrap();
                (kept(set).unwrap().is_some(), keeps.late, keeps.frames)
            }),
            [(true, 0, 1), (true, 1, 3), (false, 0, 4), (false, 1, 4)]
        );
        let most = Some(Keeps { late: 1, frames: 4 });
        for last in [&CARD_FRAMES[..], &OLD_FRAMES] {
            let hrd = title([&CARD, &FRAMES, last]).unwrap();
            for (at, set, removed) in [(0, &CARD[..], 0), (2, &FRAMES, 4), (6, last, 8)] {
                let written = hrd.write(at, &first(set)).unwrap();
                let made = with_hrd(set, Some(true), most).unwrap().0;
                assert_eq!(kept(&made).unwrap(), most);
                assert_eq!(
                    of(&written),
                    [
                        &DELIMITER[..],
                        &made,
                        &PICTURE_SET,
                        &buffering_period(0, FILLED),
                        &picture_timing((removed, 2), 0, (18, 18)),
                        &IDR,
                    ]
                );
                assert!(written.len() <= first(set).len() + hrd.added(at));
                // Not another part's.
                assert_eq!(hrd.write((at + 4) % 8, &first(set)), None);
            }
        }
        // What a parameter set says without the fields that limit a decoder (E.2.1), and how many frames it keeps.
        let place = h264_sps::hrd_place(&CARD_FRAMES[1..]).unwrap() + 8;
        let added = bits_of(&with_hrd(&CARD_FRAMES, Some(true), most).unwrap().0);
        assert_eq!(bits_of(&CARD_FRAMES)[place..], [false; 4]);
        let text: String = added[added.len() - 34..]
            .iter()
            .map(|bit| if *bit { '1' } else { '0' })
            .collect();
        assert_eq!(
            text,
            ["11", "011", "010", "000010000", "000010000", "010", "00101"].concat()
        );
        // Pictures of another size or clock have no buffer together: only what a card said of its own is taken out.
        assert!(title([&CARD, &FIFTY, &CARD]).is_none());
        let old = title([&OLD_FRAMES, &FIFTY, &FIFTY]).unwrap();
        let written = old.write(0, &first(&OLD_FRAMES)).unwrap();
        assert_eq!(buffer_said(of(&written)[1]), None);
        assert_eq!(old.write(2, &first(&FIFTY)), None);
        // Nor has a set that does not say how many frames are shown late, when some are; alone, it has one all the same.
        assert!(title([&CARD, &CARD_FRAMES, &CARD]).is_none());
        let alone = title([&CARD_FRAMES; 3]).unwrap();
        let made = with_hrd(&CARD_FRAMES, Some(true), None).unwrap().0;
        assert_eq!(kept(&made), Some(None));
        assert_eq!(
            of(&alone.write(2, &first(&CARD_FRAMES)).unwrap())[1..4],
            [&made[..], &PICTURE_SET, &buffering_period(0, FILLED)]
        );
        // As many frames as the levels allow (A.3.1): of 1080 lines, 720 and 576.
        for (level, width, height, frames) in [
            (40, 1920, 1088, 4),
            (41, 1280, 720, 9),
            (31, 1280, 720, 5),
            (30, 720, 576, 5),
        ] {
            let sps = Sps {
                level,
                width,
                height,
                ..h264_sps::parse(&CARD_FRAMES[1..]).unwrap()
            };
            assert_eq!(allowed(&sps), Some(frames), "{level}: {height}");
        }
    }

    /// M6.1087: a parameter set that is told to keep more frames than its level allows says a level that does.
    #[test]
    fn a_level_has_room_for_the_frames_kept() {
        let said = |level: u8, frames: u32| {
            let mut set = CARD_FRAMES;
            set[3] = level;
            let keeps = Some(Keeps { late: 1, frames });
            let (made, _) = with_hrd(&set, Some(true), keeps).unwrap();
            assert_eq!(kept(&made).unwrap(), keeps);
            h264_sps::parse(&made[1..]).unwrap().level
        };
        // Of 1080 lines: two at levels 3.1 and 3.2, four at 4 and 4.1.
        assert_eq!(
            [31, 32, 40, 41].map(|level| said(level, 2)),
            [31, 32, 40, 41]
        );
        assert_eq!(
            [31, 32, 40, 41].map(|level| said(level, 4)),
            [40, 40, 40, 41]
        );
        // More than any allows, and a level that is not known: as it was.
        assert_eq!([31, 41, 51].map(|level| said(level, 9)), [31, 41, 51]);
    }

    /// What is not a stream of DiscCraft's encoders stays as it is.
    #[test]
    fn other_streams_are_left_alone() {
        // Not an IDR picture, no parameter set, two of them, and one behind a message.
        let slice = [0x41, 0x9a, 0x22];
        assert_eq!(
            parameter_set(&unit(&[&DELIMITER, &FRAMES, &PICTURE_SET, &slice])),
            None
        );
        assert_eq!(parameter_set(&unit(&[&DELIMITER, &IDR])), None);
        assert_eq!(parameter_set(&unit(&[&FRAMES, &FRAMES, &IDR])), None);
        assert_eq!(
            parameter_set(&unit(&[&FRAMES, &SIGNED, &PICTURE_SET, &IDR])),
            None
        );
        assert_eq!(parameter_set(&[]), None);
        let hrd = Hrd::new(&FRAMES, &index(&[60_000; 4], 4)).unwrap();
        // Another parameter set in the middle of the stream.
        assert_eq!(
            hrd.write(0, &unit(&[&DELIMITER, &CARD, &PICTURE_SET, &IDR])),
            None
        );
        assert_eq!(hrd.write(0, &[]), None);
        // Times of another rate, a picture shown before it is taken out, and more than the buffer holds.
        let mut other = index(&[60_000; 4], 4);
        for unit in &mut other {
            unit.dts = unit.dts * 1000 / 1001 * 24 / 25;
        }
        assert!(Hrd::new(&FRAMES, &other).is_none());
        let mut early = index(&[60_000; 4], 4);
        early[1].pts = film(-1);
        assert!(Hrd::new(&FRAMES, &early).is_none());
        assert!(Hrd::new(&FRAMES, &index(&[3_800_000; 4], 4)).is_none());
        assert!(Hrd::new(&FRAMES, &[]).is_none());
        // A card's stream says its frames are evenly apart when they are.
        let even = |index: &[AccessUnit]| {
            let hrd = Hrd::new(&CARD, index).unwrap();
            let place = h264_sps::hrd_place(&CARD[1..]).unwrap() + 7;
            bits_of(&hrd.sets[0].made)[place]
        };
        assert!(even(&index(&[60_000; 8], 4)));
        let mut gap = index(&[60_000; 8], 4);
        gap.pop();
        for unit in &mut gap[4..] {
            (unit.pts, unit.dts) = (unit.pts + 2 * 3754, unit.dts + 2 * 3754);
        }
        assert!(!even(&gap));
    }

    #[test]
    fn hostile_streams_never_panic() {
        let whole = unit(&[&DELIMITER, &FRAMES, &PICTURE_SET, &SIGNED, &IDR, &SECOND]);
        let hrd = Hrd::new(&FRAMES, &index(&[60_000; 4], 4)).unwrap();
        let fields = Hrd::new(
            &FIELDS,
            &[AccessUnit {
                offset: 0,
                len: 9,
                pts: 0,
                dts: 0,
                keyframe: true,
            }],
        )
        .unwrap();
        for at in 0..whole.len() {
            let _ = parameter_set(&whole[..at]);
            let _ = hrd.write(0, &whole[..at]);
            for value in [0, 1, 3, 0x7F, 0x80, 0xFF] {
                let mut changed = whole.clone();
                changed[at] = value;
                if let Some(set) = parameter_set(&changed) {
                    let _ = Hrd::new(&set, &index(&[60_000; 4], 4));
                }
                let _ = hrd.write(0, &changed);
                let _ = fields.write(0, &changed);
            }
        }
        for set in [&FRAMES[..], &FIELDS, &FIFTY, &CARD] {
            for at in 0..set.len() {
                let _ = with_hrd(&set[..at], Some(true), keeps(&set[..at], &[]));
                let _ = with_hrd(&set[..at], Some(true), keeps(set, &[]));
                let _ = Hrd::new(&set[..at], &index(&[9; 4], 2));
            }
        }
        for message in [
            &[6][..],
            &[6, 5],
            &[6, 5, 0xFF],
            &[6, 5, 200, 1, 0x80],
            &[6, 0xFF, 0xFF, 0x80],
        ] {
            assert_eq!(other_messages(message), None, "{message:?}");
        }
        let far = [i64::MIN, -1, 0, i64::MAX];
        for pts in far {
            for dts in far {
                let unit = AccessUnit {
                    offset: u64::MAX,
                    len: u32::MAX,
                    pts,
                    dts,
                    keyframe: true,
                };
                let _ = Hrd::new(&FRAMES, &[unit.clone(), unit]);
            }
        }
    }

    /// Messages whose bytes look like a start code are told from one (7.4.1), and the longest are as long as is said.
    #[test]
    fn the_messages_are_no_longer_than_planned() {
        for delay in [1, 256, 65_536, FILLED] {
            for id in [0, 1, 31] {
                let message = buffering_period(id, delay);
                assert!(message.len() + 4 <= PERIOD_BYTES);
                assert_eq!(start_code(&message, 0), None);
                let whole = plain(&message, usize::MAX).bytes;
                let mut reader = Reader {
                    data: &whole,
                    at: 24,
                };
                assert_eq!(reader.ue(), Some(id));
                for _ in 0..2 {
                    assert_eq!(reader.read(32), Some(delay));
                    assert_eq!(reader.read(32), Some(FILLED - delay));
                }
            }
        }
        for removed in [0, 1, 2, 3, 4, 256, 1024, (1 << 18) - 1] {
            for shown in [0, 1, 16, 64, (1 << 18) - 1] {
                for structure in 0..=4 {
                    let message = picture_timing((removed, shown), structure, (18, 18));
                    assert!(message.len() + 4 <= TIMING_BYTES);
                    assert_eq!(start_code(&message, 0), None);
                    assert_eq!(
                        read_timing(&message, (18, 18)),
                        Some((removed, shown, structure))
                    );
                }
            }
        }
    }
}
