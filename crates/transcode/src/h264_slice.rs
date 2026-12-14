//! The slices of H.264 pictures, their headers read whole and written again (ITU-T H.264 7.3.3), and slices that repeat
//! the picture before them: what making a stream's start anew takes ([`crate::h264_start`], M6.781). The pictures
//! themselves (the slices' data, 7.3.4) are copied as they are.

use crate::h264_sps::Sps;

/// The bytes of a slice NAL unit its header is looked for in: more than the longest one (two tables of 32 weights).
const MOST_OF_A_HEADER: usize = 4096;
/// The most references a slice uses in a list (7.4.3: 32 fields).
const MOST_REFERENCES: u32 = 32;
/// The most operations of a list of them.
const MOST_OPERATIONS: usize = 67;

/// Reads bits of bytes without emulation prevention.
pub(crate) struct Reader<'a> {
    pub(crate) data: &'a [u8],
    /// The next bit.
    pub(crate) at: usize,
}

impl Reader<'_> {
    pub(crate) fn bit(&mut self) -> Option<bool> {
        let byte = *self.data.get(self.at / 8)?;
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at = self.at.checked_add(1)?;
        Some(bit == 1)
    }

    pub(crate) fn read(&mut self, count: u8) -> Option<u32> {
        let mut value = 0_u32;
        for _ in 0..count.min(32) {
            value = value << 1 | u32::from(self.bit()?);
        }
        Some(value)
    }

    /// An unsigned Exp-Golomb code (9.1).
    pub(crate) fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0_u8;
        while !self.bit()? {
            zeros = zeros.checked_add(1).filter(|zeros| *zeros <= 31)?;
        }
        let rest = self.read(zeros)?;
        (1_u32 << zeros).checked_sub(1)?.checked_add(rest)
    }

    /// A signed Exp-Golomb code (9.1.1).
    fn se(&mut self) -> Option<i32> {
        let code = self.ue()?;
        let magnitude = i32::try_from(code.div_ceil(2)).ok()?;
        Some(if code % 2 == 1 { magnitude } else { -magnitude })
    }
}

/// Writes bits, without emulation prevention.
#[derive(Default)]
pub(crate) struct Writer {
    pub(crate) bytes: Vec<u8>,
    /// The bits used of the last byte (0: it is full, or there is none).
    used: u8,
}

impl Writer {
    pub(crate) fn bit(&mut self, bit: bool) {
        if self.used == 0 {
            self.bytes.push(0);
        }
        if let Some(last) = self.bytes.last_mut() {
            *last |= u8::from(bit) << (7 - self.used);
        }
        self.used = (self.used + 1) % 8;
    }

    pub(crate) fn write(&mut self, value: u32, count: u8) {
        for at in (0..count.min(32)).rev() {
            self.bit(value >> at & 1 == 1);
        }
    }

    pub(crate) fn ue(&mut self, value: u32) {
        let code = u64::from(value) + 1;
        let length = 64 - code.leading_zeros();
        for _ in 1..length {
            self.bit(false);
        }
        for at in (0..length).rev() {
            self.bit(code >> at & 1 == 1);
        }
    }

    fn se(&mut self, value: i32) {
        let magnitude = value.unsigned_abs();
        self.ue(if value > 0 {
            magnitude.saturating_mul(2).saturating_sub(1)
        } else {
            magnitude.saturating_mul(2)
        });
    }

    /// Bits `from` up to `to` of `data`.
    pub(crate) fn copy(&mut self, data: &[u8], from: usize, to: usize) {
        let mut reader = Reader { data, at: from };
        while reader.at < to
            && let Some(bit) = reader.bit()
        {
            self.bit(bit);
        }
    }

    /// Fills the last byte with `bit`.
    pub(crate) fn align(&mut self, bit: bool) {
        while self.used != 0 {
            self.bit(bit);
        }
    }
}

/// Adds `bytes` to a NAL unit, with emulation prevention (7.4.1); `zeros` are the zero bytes it ends in.
pub(crate) fn escape(out: &mut Vec<u8>, bytes: &[u8], zeros: &mut u8) {
    for &byte in bytes {
        if *zeros >= 2 && byte <= 3 {
            out.push(3);
            *zeros = 0;
        }
        out.push(byte);
        *zeros = if byte == 0 {
            zeros.saturating_add(1)
        } else {
            0
        };
    }
}

/// The first bytes of a NAL unit without emulation prevention, each with where it is and the zero bytes before it.
pub(crate) struct Plain {
    pub(crate) bytes: Vec<u8>,
    places: Vec<(usize, u8)>,
}

/// `nal` (its header byte first) without emulation prevention, at most `limit` bytes of it.
pub(crate) fn plain(nal: &[u8], limit: usize) -> Plain {
    let mut found = Plain {
        bytes: Vec::with_capacity(nal.len().min(limit)),
        places: Vec::with_capacity(nal.len().min(limit)),
    };
    let mut zeros = 0_u8;
    for (at, &byte) in nal.iter().enumerate() {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        if found.bytes.len() >= limit {
            break;
        }
        found.bytes.push(byte);
        found.places.push((at, zeros));
        zeros = if byte == 0 {
            zeros.saturating_add(1)
        } else {
            0
        };
    }
    found
}

/// The fields of a picture parameter set (7.3.2.2) that a slice's header and data depend on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pps {
    pub(crate) id: u32,
    /// `entropy_coding_mode_flag`: CABAC, else CAVLC.
    cabac: bool,
    /// `bottom_field_pic_order_in_frame_present_flag`.
    bottom_present: bool,
    /// How many references of each list a slice uses that does not say it.
    active: [u32; 2],
    weighted: bool,
    weighted_b: u32,
    /// `pic_init_qp_minus26`.
    qp: i32,
    deblocking_control: bool,
    redundant_present: bool,
}

impl Pps {
    /// Whether slices are written alike with `other`: in all but the quantiser they start from (a camcorder's parameter
    /// sets say another one with each group of pictures).
    pub(crate) fn reads_as(&self, other: &Self) -> bool {
        Self {
            qp: other.qp,
            ..*self
        } == *other
    }

    /// Reads a NAL unit of type 8; `None` also for slice groups, which a disc's video has none of.
    pub(crate) fn parse(nal: &[u8]) -> Option<Self> {
        let plain = plain(nal.get(1..)?, 256);
        let mut bits = Reader {
            data: &plain.bytes,
            at: 0,
        };
        let id = bits.ue().filter(|id| *id < 256)?;
        let _sps = bits.ue()?;
        let cabac = bits.bit()?;
        let bottom_present = bits.bit()?;
        if bits.ue()? != 0 {
            return None;
        }
        let mut count = || {
            bits.ue()
                .and_then(|count| count.checked_add(1))
                .filter(|count| *count <= MOST_REFERENCES)
        };
        let active = [count()?, count()?];
        let weighted = bits.bit()?;
        let weighted_b = bits.read(2)?;
        let qp = bits.se().filter(|qp| (-26..=25).contains(qp))?;
        let _qs = bits.se()?;
        let _chroma = bits.se()?;
        let deblocking_control = bits.bit()?;
        let _constrained_intra = bits.bit()?;
        let redundant_present = bits.bit()?;
        Some(Self {
            id,
            cabac,
            bottom_present,
            active,
            weighted,
            weighted_b,
            qp,
            deblocking_control,
            redundant_present,
        })
    }
}

/// What kind of slice it is (table 7-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    P,
    B,
    I,
}

/// What a reference picture's slices say of the references (7.3.3.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Marking {
    /// Nothing: the picture is none itself.
    None,
    /// An IDR picture's: there are no others.
    Idr,
    /// The oldest one goes when there are as many as the stream may have.
    Sliding,
    /// The operations: each a `memory_management_control_operation` and what it names.
    Operations(Vec<(u32, u32)>),
}

/// How one reference list is changed (7.3.3.1): `modification_of_pic_nums_idc` and its value, in order; `None` when
/// the list is as the pictures' order makes it.
pub(crate) type ListChange = Option<Vec<(u32, u32)>>;

/// A slice's header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Header {
    /// `nal_ref_idc`: 0 for a picture no other refers to.
    pub(crate) ref_idc: u8,
    pub(crate) idr: bool,
    pub(crate) first_mb: u32,
    pub(crate) slice_type: u32,
    pub(crate) kind: Kind,
    pub(crate) pps: u32,
    pub(crate) frame_num: u32,
    /// `None` for a frame, else whether it is the bottom field.
    pub(crate) field: Option<bool>,
    pub(crate) idr_id: u32,
    pub(crate) order_lsb: u32,
    /// `delta_pic_order_cnt_bottom`.
    pub(crate) order_bottom: i32,
    pub(crate) direct_spatial: bool,
    /// The references each list has, when the slice says it.
    pub(crate) active: Option<[u32; 2]>,
    pub(crate) lists: [ListChange; 2],
    pub(crate) marking: Marking,
}

/// A slice as it is in a NAL unit.
pub(crate) struct Slice {
    pub(crate) header: Header,
    /// The NAL unit's first bytes, without emulation prevention.
    plain: Plain,
    /// Where (in bits of `plain`) its weights are, and what follows the marking up to its data.
    weights: (usize, usize),
    rest: (usize, usize),
}

/// How many of each list a slice of `kind` uses.
pub(crate) fn active(header: &Header, pps: &Pps) -> [u32; 2] {
    let counts = header.active.unwrap_or(pps.active);
    match header.kind {
        Kind::I => [0, 0],
        Kind::P => [counts[0], 0],
        Kind::B => counts,
    }
}

impl Slice {
    /// Reads the header of the slice `nal` (type 1 or 5, its header byte first) of a stream with `sps`, with the
    /// picture parameter set it names. `None` when it ends too soon, or is of a kind a disc has none of (a switching
    /// slice, picture order count type 1, colour planes coded apart).
    pub(crate) fn parse(nal: &[u8], sps: &Sps, sets: &[Pps]) -> Option<Self> {
        let first = *nal.first()?;
        let idr = match first & 0x1F {
            1 => false,
            5 => true,
            _ => return None,
        };
        let ref_idc = first >> 5 & 3;
        let syntax = sps.slice;
        if syntax.separate_colour_plane || syntax.poc_type == 1 || !sps.yuv420_8bit {
            return None;
        }
        let plain = plain(nal, MOST_OF_A_HEADER);
        let mut bits = Reader {
            data: &plain.bytes,
            at: 8,
        };
        let first_mb = bits.ue()?;
        let slice_type = bits.ue().filter(|kind| *kind < 10)?;
        let kind = match slice_type % 5 {
            0 => Kind::P,
            1 => Kind::B,
            2 => Kind::I,
            _ => return None,
        };
        let id = bits.ue()?;
        let pps = sets.iter().find(|pps| pps.id == id)?;
        let frame_num = bits.read(syntax.log2_max_frame_num)?;
        let field = if !sps.frame_mbs_only && bits.bit()? {
            Some(bits.bit()?)
        } else {
            None
        };
        let idr_id = if idr { bits.ue()? } else { 0 };
        let (mut order_lsb, mut order_bottom) = (0, 0);
        if syntax.poc_type == 0 {
            order_lsb = bits.read(syntax.log2_max_poc_lsb)?;
            if pps.bottom_present && field.is_none() {
                order_bottom = bits.se()?;
            }
        }
        // A copy for when the first is lost: a disc has none.
        if pps.redundant_present && bits.ue()? != 0 {
            return None;
        }
        let direct_spatial = kind == Kind::B && bits.bit()?;
        let counts = counts_of_references(&mut bits, kind)?;
        let mut header = Header {
            ref_idc,
            idr,
            first_mb,
            slice_type,
            kind,
            pps: id,
            frame_num,
            field,
            idr_id,
            order_lsb,
            order_bottom,
            direct_spatial,
            active: counts,
            lists: [None, None],
            marking: Marking::None,
        };
        for list in 0..lists_of(kind) {
            if bits.bit()? {
                *header.lists.get_mut(list)? = Some(list_changes(&mut bits)?);
            }
        }
        let weights = bits.at;
        if (pps.weighted && kind == Kind::P) || (pps.weighted_b == 1 && kind == Kind::B) {
            skip_weights(&mut bits, &active(&header, pps))?;
        }
        let weights = (weights, bits.at);
        if ref_idc != 0 {
            header.marking = marking_of(&mut bits, idr)?;
        }
        let rest = bits.at;
        if pps.cabac && kind != Kind::I {
            let _init = bits.ue()?;
        }
        let _qp = bits.se()?;
        if pps.deblocking_control && bits.ue()? != 1 {
            let _alpha = bits.se()?;
            let _beta = bits.se()?;
        }
        let rest = (rest, bits.at);
        Some(Self {
            header,
            plain,
            weights,
            rest,
        })
    }

    /// The slice with `header` in place of its own: the NAL unit, its data (from `nal`, the one it was read from) as
    /// they were. `None` when its picture parameter set is not among `sets`, or its data do not begin in `nal`.
    pub(crate) fn with(
        &self,
        header: &Header,
        nal: &[u8],
        sps: &Sps,
        sets: &[Pps],
    ) -> Option<Vec<u8>> {
        let pps = sets.iter().find(|pps| pps.id == header.pps)?;
        let mut bits = Writer::default();
        write(header, &mut bits, sps, pps);
        let own = &self.plain.bytes;
        bits.copy(own, self.weights.0, self.weights.1);
        write_marking(header, &mut bits);
        bits.copy(own, self.rest.0, self.rest.1);
        let mut out = Vec::with_capacity(nal.len().saturating_add(16));
        out.push(header.ref_idc << 5 | if header.idr { 5 } else { 1 });
        let mut zeros = 0;
        if pps.cabac {
            // The data begin on a byte (7.3.4: cabac_alignment_one_bit).
            bits.align(true);
            escape(&mut out, &bits.bytes, &mut zeros);
            let from = self.rest.1.div_ceil(8);
            let &(mut at, mut before) = self.plain.places.get(from)?;
            // The same bytes, with the emulation prevention of where they are now; from the first that is not zero
            // on, that is what it was.
            while let Some(&byte) = nal.get(at) {
                at += 1;
                if before >= 2 && byte == 3 {
                    before = 0;
                    continue;
                }
                escape(&mut out, &[byte], &mut zeros);
                if byte != 0 {
                    break;
                }
                before = before.saturating_add(1);
            }
            out.extend_from_slice(nal.get(at..)?);
        } else {
            let data = plain(nal, usize::MAX).bytes;
            // Up to the bit that ends them (7.3.2.11).
            let last = data.iter().rposition(|byte| *byte != 0)?;
            let end = last
                .checked_mul(8)?
                .checked_add(8)?
                .checked_sub(data.get(last)?.trailing_zeros() as usize)?;
            if self.rest.1 >= end {
                return None;
            }
            bits.copy(&data, self.rest.1, end);
            bits.align(false);
            escape(&mut out, &bits.bytes, &mut zeros);
        }
        Some(out)
    }
}

/// How many reference lists a slice of `kind` has.
fn lists_of(kind: Kind) -> usize {
    match kind {
        Kind::I => 0,
        Kind::P => 1,
        Kind::B => 2,
    }
}

/// Reads how many references each list of a slice of `kind` has, when the slice says it.
fn counts_of_references(bits: &mut Reader<'_>, kind: Kind) -> Option<Option<[u32; 2]>> {
    if kind == Kind::I || !bits.bit()? {
        return Some(None);
    }
    let mut count = || {
        bits.ue()
            .and_then(|count| count.checked_add(1))
            .filter(|count| *count <= MOST_REFERENCES)
    };
    let first = count()?;
    let second = if kind == Kind::B { count()? } else { 1 };
    Some(Some([first, second]))
}

/// Reads what a reference picture (an IDR one, when `idr`) says of the references (7.3.3.3).
fn marking_of(bits: &mut Reader<'_>, idr: bool) -> Option<Marking> {
    if idr {
        let _keeps_prior = bits.bit()?;
        // A long-term reference: a disc's video has none.
        return (!bits.bit()?).then_some(Marking::Idr);
    }
    Some(if bits.bit()? {
        // Only those with one number each: a long-term reference's have others.
        Marking::Operations(marking_operations(bits)?)
    } else {
        Marking::Sliding
    })
}

/// Reads the changes of a reference list up to the 3 that ends them (7.3.3.1); `None` for one on long-term references.
fn list_changes(bits: &mut Reader<'_>) -> Option<Vec<(u32, u32)>> {
    let mut found = Vec::new();
    loop {
        let kind = bits.ue()?;
        if kind == 3 {
            return Some(found);
        }
        if kind > 1 || found.len() >= MOST_OPERATIONS {
            return None;
        }
        found.push((kind, bits.ue()?));
    }
}

/// Reads the marking operations up to the one that ends them (0, 7.3.3.3); `None` for one on long-term references.
fn marking_operations(bits: &mut Reader<'_>) -> Option<Vec<(u32, u32)>> {
    let mut found = Vec::new();
    loop {
        let operation = match bits.ue()? {
            0 => return Some(found),
            1 => (1, bits.ue()?),
            5 => (5, 0),
            _ => return None,
        };
        if found.len() >= MOST_OPERATIONS {
            return None;
        }
        found.push(operation);
    }
}

/// Reads past the prediction weights of a 4:2:0 slice's `active` references (7.3.3.2).
fn skip_weights(bits: &mut Reader<'_>, active: &[u32; 2]) -> Option<()> {
    let _luma = bits.ue()?;
    let _chroma = bits.ue()?;
    for count in active {
        for _ in 0..*count {
            if bits.bit()? {
                let _ = (bits.se()?, bits.se()?);
            }
            if bits.bit()? {
                for _ in 0..4 {
                    let _ = bits.se()?;
                }
            }
        }
    }
    Some(())
}

/// Writes `header` up to its prediction weights.
fn write(header: &Header, bits: &mut Writer, sps: &Sps, pps: &Pps) {
    bits.ue(header.first_mb);
    bits.ue(header.slice_type);
    bits.ue(header.pps);
    bits.write(header.frame_num, sps.slice.log2_max_frame_num);
    if !sps.frame_mbs_only {
        bits.bit(header.field.is_some());
        if let Some(bottom) = header.field {
            bits.bit(bottom);
        }
    }
    if header.idr {
        bits.ue(header.idr_id);
    }
    if sps.slice.poc_type == 0 {
        bits.write(header.order_lsb, sps.slice.log2_max_poc_lsb);
        if pps.bottom_present && header.field.is_none() {
            bits.se(header.order_bottom);
        }
    }
    if pps.redundant_present {
        bits.ue(0);
    }
    if header.kind == Kind::B {
        bits.bit(header.direct_spatial);
    }
    if header.kind != Kind::I {
        bits.bit(header.active.is_some());
        if let Some([first, second]) = header.active {
            bits.ue(first.saturating_sub(1));
            if header.kind == Kind::B {
                bits.ue(second.saturating_sub(1));
            }
        }
    }
    for list in header.lists.iter().take(lists_of(header.kind)) {
        bits.bit(list.is_some());
        if let Some(operations) = list {
            for (kind, value) in operations {
                bits.ue(*kind);
                bits.ue(*value);
            }
            bits.ue(3);
        }
    }
}

/// Writes what `header` says of the references.
fn write_marking(header: &Header, bits: &mut Writer) {
    match &header.marking {
        Marking::None => {}
        // no_output_of_prior_pics_flag, long_term_reference_flag.
        Marking::Idr => bits.write(0, 2),
        Marking::Sliding => bits.bit(false),
        Marking::Operations(operations) => {
            bits.bit(true);
            for (kind, value) in operations {
                bits.ue(*kind);
                if *kind == 1 {
                    bits.ue(*value);
                }
            }
            bits.ue(0);
        }
    }
}

/// A frame that repeats the one decoded before it ([`repeat`]).
pub(crate) struct Repeat {
    pub(crate) ref_idc: u8,
    pub(crate) frame_num: u32,
    pub(crate) order_lsb: u32,
    pub(crate) order_bottom: i32,
    pub(crate) marking: Marking,
}

/// The slices (NAL units) of a frame all of whose macroblocks are skipped (7.3.4, `mb_skip_flag` / `mb_skip_run`): it
/// shows the newest reference picture as it is (8.4.1.1: no macroblock of it moves). It is cut into `slices` as even as
/// rows of macroblock pairs go. `None` for a frame whose size is unknown.
pub(crate) fn repeat(frame: &Repeat, slices: u32, sps: &Sps, pps: &Pps) -> Option<Vec<Vec<u8>>> {
    let (across, rows) = (sps.width / 16, sps.height / 16);
    // A slice starts at a pair of rows where the rows may be of fields; in a frame of macroblock pairs
    // `first_mb_in_slice` counts those.
    let step = if sps.frame_mbs_only { 1 } else { 2 };
    let mbaff = sps.slice.mbaff;
    let pairs = rows.checked_div(step).filter(|pairs| *pairs > 0)?;
    let slices = slices.clamp(1, pairs);
    (0..slices)
        .map(|slice| {
            let from = pairs.checked_mul(slice)?.checked_div(slices)?;
            let to = pairs.checked_mul(slice + 1)?.checked_div(slices)?;
            let first_mb = from
                .checked_mul(if mbaff { 1 } else { step })?
                .checked_mul(across)?;
            let count = to
                .checked_sub(from)?
                .checked_mul(step)?
                .checked_mul(across)?;
            let header = Header {
                ref_idc: frame.ref_idc,
                idr: false,
                first_mb,
                // P, as are all the picture's.
                slice_type: 5,
                kind: Kind::P,
                pps: pps.id,
                frame_num: frame.frame_num,
                field: None,
                idr_id: 0,
                order_lsb: frame.order_lsb,
                order_bottom: frame.order_bottom,
                direct_spatial: false,
                active: Some([1, 1]),
                lists: [None, None],
                marking: frame.marking.clone(),
            };
            Some(skipped(&header, count, mbaff, sps, pps))
        })
        .collect()
}

/// The quantiser a slice of skipped macroblocks says it has: the one its first context starts nearest to certain with
/// (nothing is quantised).
const SKIPPED_QP: i32 = 51;

/// A P slice of `count` skipped macroblocks.
fn skipped(header: &Header, count: u32, mbaff: bool, sps: &Sps, pps: &Pps) -> Vec<u8> {
    let mut bits = Writer::default();
    write(header, &mut bits, sps, pps);
    if pps.weighted {
        // Weights of 1 (7.4.3.2: the denominators' logarithms are 0, and the one reference has none of its own).
        bits.ue(0);
        bits.ue(0);
        bits.write(0, 2);
    }
    write_marking(header, &mut bits);
    if pps.cabac {
        // cabac_init_idc
        bits.ue(0);
    }
    bits.se(SKIPPED_QP - 26 - pps.qp);
    if pps.deblocking_control {
        // The edges are not filtered (they would not be: no macroblock differs from the next).
        bits.ue(1);
    }
    if pps.cabac {
        bits.align(true);
        let mut coder = Arithmetic::new(&mut bits);
        let mut certainty = FIRST_CERTAINTY;
        for at in 0..count {
            coder.likely(certainty);
            certainty = (certainty + 1).min(MOST_CERTAIN);
            // After each macroblock, or pair of them, whether the slice ends (end_of_slice_flag).
            if !mbaff || at % 2 == 1 {
                coder.ends(at + 1 == count);
            }
        }
    } else {
        // mb_skip_run
        bits.ue(count);
        // rbsp_stop_one_bit
        bits.bit(true);
    }
    bits.align(false);
    let mut out = vec![header.ref_idc << 5 | 1];
    escape(&mut out, &bits.bytes, &mut 0);
    out
}

/// `pStateIdx` the context of a P slice's `mb_skip_flag` starts with (9.3.1.1: context 11, m = 23 and n = 33 with
/// `cabac_init_idc` 0, at [`SKIPPED_QP`]: 106, so 42 with 1 the likely value).
const FIRST_CERTAINTY: usize = 42;
/// The state a context stays in as long as the likely value comes (table 9-45).
const MOST_CERTAIN: usize = 62;

/// `rangeTabLPS` (table 9-44) of states [`FIRST_CERTAINTY`] to [`MOST_CERTAIN`]: the part of the range the unlikely
/// value has, for each quarter the range is in.
const UNLIKELY: [[u32; 4]; 21] = [
    [16, 20, 23, 27],
    [15, 19, 22, 25],
    [14, 18, 21, 24],
    [14, 17, 20, 23],
    [13, 16, 19, 22],
    [12, 15, 18, 21],
    [12, 14, 17, 20],
    [11, 14, 16, 19],
    [11, 13, 15, 18],
    [10, 12, 15, 17],
    [10, 12, 14, 16],
    [9, 11, 13, 15],
    [9, 11, 12, 14],
    [8, 10, 12, 14],
    [8, 9, 11, 13],
    [7, 9, 11, 12],
    [7, 9, 10, 12],
    [7, 8, 10, 11],
    [6, 8, 9, 11],
    [6, 7, 9, 10],
    [6, 7, 8, 9],
];

/// The arithmetic encoder (9.3.4.2), for the values a slice of skipped macroblocks has: the likely one of a context,
/// and whether the slice ends.
struct Arithmetic<'a> {
    bits: &'a mut Writer,
    low: u32,
    range: u32,
    outstanding: u32,
    first: bool,
}

impl<'a> Arithmetic<'a> {
    fn new(bits: &'a mut Writer) -> Self {
        Self {
            bits,
            low: 0,
            range: 510,
            outstanding: 0,
            first: true,
        }
    }

    /// Codes the likely value of a context in state `certainty` (9.3.4.2, EncodeDecision).
    fn likely(&mut self, certainty: usize) {
        let quarter = (self.range >> 6 & 3) as usize;
        let unlikely = UNLIKELY
            .get(certainty.saturating_sub(FIRST_CERTAINTY))
            .and_then(|row| row.get(quarter))
            .copied()
            .unwrap_or(2);
        self.range = self.range.saturating_sub(unlikely);
        self.renormalise();
    }

    /// Codes whether the slice ends (EncodeTerminate), and then what is left (EncodeFlush).
    fn ends(&mut self, ends: bool) {
        self.range = self.range.saturating_sub(2);
        if !ends {
            self.renormalise();
            return;
        }
        self.low += self.range;
        self.range = 2;
        self.renormalise();
        self.put(self.low >> 9 & 1 == 1);
        // The last of these bits is the one that ends the slice's data.
        self.bits.write(self.low >> 7 & 3 | 1, 2);
    }

    /// RenormE.
    fn renormalise(&mut self) {
        while self.range < 256 {
            if self.low < 256 {
                self.put(false);
            } else if self.low >= 512 {
                self.low -= 512;
                self.put(true);
            } else {
                self.low -= 256;
                self.outstanding += 1;
            }
            self.range <<= 1;
            self.low <<= 1;
        }
    }

    /// PutBit.
    fn put(&mut self, bit: bool) {
        if self.first {
            self.first = false;
        } else {
            self.bits.bit(bit);
        }
        for _ in 0..std::mem::take(&mut self.outstanding) {
            self.bits.bit(!bit);
        }
    }
}

/// Reads past the messages of a supplemental enhancement NAL unit (`plain`, its header byte first) up to its picture
/// timing one (payload type 1, 7.3.2.3.1); `None` when it has none.
fn timing_message(plain: &[u8]) -> Option<Reader<'_>> {
    let mut bits = Reader { data: plain, at: 8 };
    let number = |bits: &mut Reader<'_>| {
        let mut value = 0_u32;
        loop {
            let byte = bits.read(8)?;
            value = value.checked_add(byte)?;
            if byte != 0xFF {
                return Some(value);
            }
        }
    };
    loop {
        let (kind, size) = (number(&mut bits)?, number(&mut bits)?);
        if kind == 1 {
            return Some(bits);
        }
        let past = usize::try_from(size).ok()?.checked_mul(8)?;
        bits.at = bits.at.checked_add(past)?;
    }
}

/// The picture timing message (D.1.3) in the supplemental enhancement NAL unit `nal`, whose delays have `bits`: when
/// the picture is taken out of the buffer, how long after that it is shown, and `pic_struct`.
pub(crate) fn read_timing(nal: &[u8], bits: (u8, u8)) -> Option<(u32, u32, u32)> {
    let plain = plain(nal, MOST_OF_A_HEADER).bytes;
    let mut message = timing_message(&plain)?;
    Some((
        message.read(bits.0)?,
        message.read(bits.1)?,
        message.read(4)?,
    ))
}

/// The supplemental enhancement NAL unit `nal` with the two delays of its picture timing message (of `bits`) being
/// `times`.
pub(crate) fn with_timing(nal: &[u8], bits: (u8, u8), times: (u32, u32)) -> Option<Vec<u8>> {
    let plain = plain(nal, usize::MAX).bytes;
    let at = timing_message(&plain)?.at;
    let mut changed = Writer::default();
    changed.copy(&plain, 0, at);
    changed.write(times.0, bits.0);
    changed.write(times.1, bits.1);
    let after = at + usize::from(bits.0) + usize::from(bits.1);
    changed.copy(&plain, after, plain.len().checked_mul(8)?);
    let mut out = Vec::with_capacity(nal.len().saturating_add(2));
    escape(&mut out, &changed.bytes, &mut 0);
    Some(out)
}

/// A supplemental enhancement NAL unit with a picture timing message: the two delays (of `bits`) and `pic_struct`, and
/// no clock times (D.1.3).
pub(crate) fn picture_timing(times: (u32, u32), shown: u32, bits: (u8, u8)) -> Vec<u8> {
    let mut message = Writer::default();
    message.write(times.0, bits.0);
    message.write(times.1, bits.1);
    message.write(shown, 4);
    // NumClockTS flags (table D-1): one for a frame or a field, two for both fields.
    message.write(0, if shown < 3 { 1 } else { 2 });
    if message.used != 0 {
        message.bit(true);
        message.align(false);
    }
    let mut plain = vec![6, 1, u8::try_from(message.bytes.len()).unwrap_or(u8::MAX)];
    plain.extend(message.bytes);
    // rbsp_trailing_bits
    plain.push(0x80);
    let mut out = Vec::with_capacity(plain.len() + 2);
    escape(&mut out, &plain, &mut 0);
    out
}

/// Streams to test with: their parameter sets, and slices whose data are any bytes.
#[cfg(test)]
pub(crate) mod made {
    use super::{Header, Kind, Marking, Pps, Slice, Sps, Writer, escape, write, write_marking};

    /// The picture parameter set 0, with CABAC or CAVLC: two references a list, deblocking said by each slice, a
    /// quantiser of `qp`.
    pub(crate) fn pps(cabac: bool, qp: i32) -> Vec<u8> {
        let mut bits = Writer::default();
        bits.ue(0);
        bits.ue(0);
        bits.bit(cabac);
        // Frames do not say how far apart their fields are shown; one slice group.
        bits.bit(false);
        bits.ue(0);
        bits.ue(1);
        bits.ue(1);
        bits.write(0, 3);
        bits.se(qp - 26);
        bits.se(0);
        bits.se(0);
        bits.write(0b100, 3);
        bits.bit(true);
        bits.align(false);
        let mut out = vec![0x68];
        escape(&mut out, &bits.bytes, &mut 0);
        out
    }

    /// A frame's slice: of `kind`, its counts 0.
    pub(crate) fn header(kind: Kind, ref_idc: u8) -> Header {
        Header {
            ref_idc,
            idr: false,
            first_mb: 0,
            slice_type: match kind {
                Kind::P => 5,
                Kind::B => 6,
                Kind::I => 7,
            },
            kind,
            pps: 0,
            frame_num: 0,
            field: None,
            idr_id: 0,
            order_lsb: 0,
            order_bottom: 0,
            direct_spatial: kind == Kind::B,
            active: None,
            lists: [None, None],
            marking: if ref_idc == 0 {
                Marking::None
            } else {
                Marking::Sliding
            },
        }
    }

    /// The slice with `header` and `data`.
    pub(crate) fn slice(header: &Header, data: &[u8], sps: &Sps, pps: &Pps) -> Vec<u8> {
        let mut bits = Writer::default();
        write(header, &mut bits, sps, pps);
        write_marking(header, &mut bits);
        if pps.cabac && header.kind != Kind::I {
            bits.ue(1);
        }
        bits.se(-3);
        // The edges are filtered, by the usual amount.
        bits.ue(0);
        bits.se(0);
        bits.se(0);
        if pps.cabac {
            bits.align(true);
        }
        bits.copy(data, 0, data.len() * 8);
        bits.bit(true);
        bits.align(false);
        let mut out = vec![header.ref_idc << 5 | if header.idr { 5 } else { 1 }];
        escape(&mut out, &bits.bytes, &mut 0);
        out
    }

    /// The data of a slice [`slice`] wrote.
    pub(crate) fn data(nal: &[u8], sps: &Sps, pps: &Pps) -> Option<Vec<u8>> {
        let slice = Slice::parse(nal, sps, &[*pps])?;
        let from = if pps.cabac {
            slice.rest.1.next_multiple_of(8)
        } else {
            slice.rest.1
        };
        let whole = super::plain(nal, usize::MAX).bytes;
        let mut bits = Writer::default();
        bits.copy(&whole, from, whole.len() * 8);
        // Without the bit that ends them and what fills the last byte.
        let last = bits.bytes.iter().rposition(|byte| *byte != 0)?;
        bits.bytes.truncate(last);
        Some(bits.bytes)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::h264_sps::tests::SPS_1080I;

    fn sps() -> Sps {
        crate::h264_sps::parse(&SPS_1080I).unwrap()
    }

    /// Data with what emulation prevention is for, at their start too.
    const DATA: [u8; 12] = [0, 0, 1, 0, 0, 0, 0, 3, 0xAB, 0, 0, 2];

    #[test]
    fn numbers_and_bytes_are_read_as_they_were_written() {
        let mut bits = Writer::default();
        let numbers = [0, 1, 2, 7, 8, 254, 255, 65_535, 1 << 30];
        for number in numbers {
            bits.ue(number);
            bits.se(number as i32);
            bits.se(-(number as i32));
            bits.write(number, 31);
        }
        let mut read = Reader {
            data: &bits.bytes,
            at: 0,
        };
        for number in numbers {
            assert_eq!(read.ue(), Some(number));
            assert_eq!(read.se(), Some(number as i32));
            assert_eq!(read.se(), Some(-(number as i32)));
            assert_eq!(read.read(31), Some(number));
        }
        let mut escaped = Vec::new();
        escape(&mut escaped, &DATA, &mut 0);
        assert_eq!(escaped, [0, 0, 3, 1, 0, 0, 3, 0, 0, 3, 3, 0xAB, 0, 0, 3, 2]);
        assert_eq!(plain(&escaped, usize::MAX).bytes, DATA);
    }

    /// Every kind of slice, its header written as it was read, and with other counts, its data untouched.
    #[test]
    fn a_header_changes_and_the_data_stay() {
        let interlaced = sps();
        let mut progressive = interlaced;
        progressive.frame_mbs_only = true;
        let mut with_changes = made::header(Kind::B, 2);
        with_changes.active = Some([3, 1]);
        with_changes.lists = [Some(vec![(0, 2), (1, 4)]), None];
        with_changes.marking = Marking::Operations(vec![(1, 0), (1, 2)]);
        let mut field = made::header(Kind::P, 1);
        field.field = Some(true);
        field.frame_num = 9;
        field.order_lsb = 31;
        let mut idr = made::header(Kind::I, 3);
        idr.idr = true;
        idr.idr_id = 300;
        idr.marking = Marking::Idr;
        let later = made::header(Kind::P, 2);
        let headers = [
            with_changes,
            field,
            idr,
            Header {
                first_mb: 240,
                ..later
            },
            made::header(Kind::B, 0),
        ];
        for sps in [interlaced, progressive] {
            for cabac in [true, false] {
                let pps = Pps::parse(&made::pps(cabac, 30)).unwrap();
                for header in &headers {
                    if sps.frame_mbs_only && header.field.is_some() {
                        continue;
                    }
                    let nal = made::slice(header, &DATA, &sps, &pps);
                    let read = Slice::parse(&nal, &sps, &[pps]).unwrap();
                    assert_eq!(&read.header, header);
                    assert_eq!(read.with(header, &nal, &sps, &[pps]).unwrap(), nal);
                    for count in [0, 3, 15] {
                        let mut other = header.clone();
                        other.frame_num = count;
                        other.order_lsb = count * 2;
                        if let Marking::Operations(operations) = &mut other.marking {
                            operations.truncate(count as usize);
                        }
                        let changed = read.with(&other, &nal, &sps, &[pps]).unwrap();
                        assert_eq!(changed, made::slice(&other, &DATA, &sps, &pps));
                        assert_eq!(made::data(&changed, &sps, &pps).unwrap(), DATA);
                    }
                }
            }
        }
    }

    /// Cut short anywhere, or with any of its bits another way, a slice is read or refused.
    #[test]
    fn hostile_slices_never_panic() {
        let sps = sps();
        let pps = Pps::parse(&made::pps(true, 26)).unwrap();
        let mut header = made::header(Kind::B, 2);
        header.lists = [Some(vec![(0, 2)]), Some(vec![(1, 0)])];
        header.marking = Marking::Operations(vec![(1, 0)]);
        let nal = made::slice(&header, &DATA, &sps, &pps);
        for end in 0..nal.len() {
            if let Some(slice) = Slice::parse(&nal[..end], &sps, &[pps]) {
                let _ = slice.with(&header, &nal[..end], &sps, &[pps]);
            }
        }
        for bit in 0..nal.len() * 8 {
            let mut other = nal.clone();
            other[bit / 8] ^= 1 << (bit % 8);
            if let Some(slice) = Slice::parse(&other, &sps, &[pps]) {
                let _ = slice.with(&slice.header, &other, &sps, &[pps]);
            }
        }
    }

    /// Reads the data of a CABAC slice of skipped macroblocks as a decoder does (9.3.3.2): how many there are. The
    /// unlikely value, or an end elsewhere than the data's, fails.
    fn skipped_macroblocks(data: &[u8], at: usize, mbaff: bool) -> u32 {
        let mut bits = Reader { data, at };
        let (mut range, mut offset) = (510, bits.read(9).unwrap());
        let renormalise = |bits: &mut Reader<'_>, range: &mut u32, offset: &mut u32| {
            while *range < 256 {
                *range <<= 1;
                *offset = *offset << 1 | bits.read(1).unwrap();
            }
        };
        let mut certainty = FIRST_CERTAINTY;
        let mut count = 0;
        loop {
            range -= UNLIKELY[certainty - FIRST_CERTAINTY][(range >> 6 & 3) as usize];
            assert!(offset < range, "macroblock {count} is not skipped");
            renormalise(&mut bits, &mut range, &mut offset);
            certainty = (certainty + 1).min(MOST_CERTAIN);
            count += 1;
            if mbaff && count % 2 == 1 {
                continue;
            }
            range -= 2;
            if offset >= range {
                // The last bit read is the one that ends the slice's data.
                bits.at -= 1;
                assert_eq!(bits.bit(), Some(true));
                while let Some(bit) = bits.bit() {
                    assert!(!bit);
                }
                return count;
            }
            renormalise(&mut bits, &mut range, &mut offset);
        }
    }

    #[test]
    fn a_repeated_frame_is_all_skipped_macroblocks() {
        let interlaced = sps();
        let mut progressive = interlaced;
        progressive.frame_mbs_only = true;
        progressive.slice.mbaff = false;
        let mut fields = interlaced;
        fields.slice.mbaff = false;
        let frame = Repeat {
            ref_idc: 1,
            frame_num: 5,
            order_lsb: 12,
            order_bottom: 0,
            marking: Marking::Sliding,
        };
        for (sps, cabac) in [interlaced, progressive, fields]
            .into_iter()
            .flat_map(|sps| [(sps, true), (sps, false)])
        {
            let pps = Pps::parse(&made::pps(cabac, 20)).unwrap();
            for slices in [1, 4, 34, 1000] {
                let nals = repeat(&frame, slices, &sps, &pps).unwrap();
                let pairs = if sps.frame_mbs_only { 68 } else { 34 };
                assert_eq!(nals.len(), slices.min(pairs) as usize);
                let mut next = 0;
                for nal in &nals {
                    let slice = Slice::parse(nal, &sps, &[pps]).unwrap();
                    let in_frame = if sps.slice.mbaff { 2 } else { 1 };
                    assert_eq!(slice.header.first_mb * in_frame, next);
                    assert_eq!((slice.header.frame_num, slice.header.order_lsb), (5, 12));
                    let data = plain(nal, usize::MAX).bytes;
                    next += if cabac {
                        let at = slice.rest.1.next_multiple_of(8);
                        skipped_macroblocks(&data, at, sps.slice.mbaff)
                    } else {
                        let mut bits = Reader {
                            data: &data,
                            at: slice.rest.1,
                        };
                        let count = bits.ue().unwrap();
                        assert_eq!(bits.bit(), Some(true));
                        count
                    };
                }
                assert_eq!(next, 120 * 68);
            }
        }
    }

    #[test]
    fn a_timing_message_says_other_times() {
        let bits = (13, 7);
        let message = picture_timing((5, 2), 3, bits);
        assert_eq!(read_timing(&message, bits), Some((5, 2, 3)));
        // Behind another message, and with bytes to escape.
        let mut two = vec![6, 5, 2, 0xAA, 0xBB];
        two.extend_from_slice(&message[1..]);
        let changed = with_timing(&two, bits, (0, 1)).unwrap();
        assert_eq!(read_timing(&changed, bits), Some((0, 1, 3)));
        assert_eq!(changed[..5], two[..5]);
        assert_eq!(read_timing(&[6, 5, 2, 0xAA, 0xBB, 0x80], bits), None);
    }
}
