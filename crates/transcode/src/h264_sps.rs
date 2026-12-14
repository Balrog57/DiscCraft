//! The few fields of an H.264 sequence parameter set (ITU-T H.264 7.3.2.1.1, and its VUI parameters: E.1.1) that
//! decide whether a stream can go on a Blu-ray as it is, and that tell a stream's picture without decoding it.

/// What a sequence parameter set says about its stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sps {
    /// profile_idc (77 Main, 100 High).
    pub profile: u8,
    /// level_idc (41 is level 4.1).
    pub level: u8,
    /// Coded width, pixels (whole macroblocks).
    pub width: u32,
    /// Coded height, pixels (whole macroblocks of a frame).
    pub height: u32,
    /// Every picture is a frame of frame macroblocks (progressive coding); else fields or MBAFF may be used.
    pub frame_mbs_only: bool,
    /// 4:2:0 at 8 bits.
    pub yuv420_8bit: bool,
    /// The size shown: the coded size less its cropping (1080 lines of a coded 1088).
    pub shown: (u32, u32),
    /// The shape of a pixel (width : height), when the stream says it.
    pub pixel_aspect: Option<(u32, u32)>,
    /// `num_units_in_tick` and `time_scale`, when the stream says them: a frame lasts two ticks.
    pub timing: Option<(u32, u32)>,
    /// What a slice header's first fields depend on (M12.42, [`field_order_in_annex_b`]).
    pub slice: SliceSyntax,
    /// M6.556: `video_full_range_flag` (E.2.1): the samples use the whole 0–255 rather than 16–235.
    pub full_range: bool,
    /// M6.556: `matrix_coefficients` (Table E-5: 1 BT.709, 2 unspecified, 5 and 6 BT.601), when the stream says it.
    pub matrix: Option<u8>,
    /// M6.645: the pictures say how they are shown (`pic_struct_present_flag`, E.2.1): the bits of the two delays
    /// a picture timing SEI message has before its `pic_struct` (`cpb_removal_delay` and `dpb_output_delay`, D.1.3;
    /// 0 without HRD parameters).
    pub pic_timing: Option<(u8, u8)>,
}

/// The fields of a sequence parameter set that a slice header's first fields depend on (7.3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SliceSyntax {
    /// `log2_max_frame_num_minus4 + 4`: the bits of `frame_num`.
    pub log2_max_frame_num: u8,
    /// `pic_order_cnt_type` (0, 1 or 2).
    pub poc_type: u8,
    /// `log2_max_pic_order_cnt_lsb_minus4 + 4` (picture order count type 0): the bits of `pic_order_cnt_lsb`.
    pub log2_max_poc_lsb: u8,
    /// `separate_colour_plane_flag` (4:4:4 coded as three planes): a slice says its `colour_plane_id`.
    pub separate_colour_plane: bool,
    /// `max_num_ref_frames`: the most frames others refer to at a time.
    pub references: u8,
    /// `mb_adaptive_frame_field_flag`: a frame's macroblocks are coded in pairs.
    pub mbaff: bool,
}

impl Sps {
    /// M6.993: whether a disc's video can go on with a stream that has `next` where it starts anew, at an IDR picture: the
    /// pictures are of one size, shape, rate and kind. (Those of two encoders, or of two settings of one, differ in the
    /// rest: the profile and level, what is referred to, how the pictures are numbered.)
    #[must_use]
    pub fn goes_on_with(&self, next: &Self) -> bool {
        let of = |sps: &Self| {
            (
                (sps.width, sps.height, sps.shown),
                (sps.frame_mbs_only, sps.yuv420_8bit, sps.full_range),
            )
        };
        // Two ratios.
        let same = |(a, b): (u32, u32), (c, d): (u32, u32)| {
            u64::from(a) * u64::from(d) == u64::from(b) * u64::from(c)
        };
        let shape = |sps: &Self| sps.pixel_aspect.unwrap_or((1, 1));
        of(self) == of(next)
            && same(shape(self), shape(next))
            && self
                .timing
                .zip(next.timing)
                .is_none_or(|(own, next)| same(own, next))
    }

    /// Frames a second, when the stream says its timing.
    #[must_use]
    pub fn frame_rate(&self) -> Option<f64> {
        let (tick, scale) = self.timing?;
        (tick > 0 && scale > 0).then(|| f64::from(scale) / (2.0 * f64::from(tick)))
    }
}

/// What follows `frame_mbs_only_flag`: the cropping and, of the VUI parameters, the pixel shape and the timing.
/// Each is `None` (the size: uncropped) when the stream leaves it out or the bytes end first.
#[derive(Default)]
struct Extras {
    crop: Option<(u32, u32, u32, u32)>,
    pixel_aspect: Option<(u32, u32)>,
    timing: Option<(u32, u32)>,
    full_range: bool,
    matrix: Option<u8>,
    pic_timing: Option<(u8, u8)>,
    /// M6.1034: the highest rate of the HRD parameters ([`max_rate`]).
    max_rate: Option<u64>,
    mbaff: bool,
    /// M6.931: where `nal_hrd_parameters_present_flag` is ([`hrd_place`]).
    hrd_at: Option<usize>,
}

/// The pixel shapes of `aspect_ratio_idc` 1 to 16 (Table E-1).
const PIXEL_ASPECTS: [(u32, u32); 16] = [
    (1, 1),
    (12, 11),
    (10, 11),
    (16, 11),
    (40, 33),
    (24, 11),
    (20, 11),
    (32, 11),
    (80, 33),
    (18, 11),
    (15, 11),
    (64, 33),
    (160, 99),
    (4, 3),
    (3, 2),
    (2, 1),
];

/// Reads on from `frame_mbs_only_flag` (already read), filling `extras` as far as the bytes go.
fn read_extras(bits: &mut Bits<'_>, frame_mbs_only: bool, extras: &mut Extras) -> Option<()> {
    if !frame_mbs_only {
        extras.mbaff = bits.read(1)? == 1;
    }
    let _direct_8x8 = bits.read(1)?;
    if bits.read(1)? == 1 {
        extras.crop = Some((bits.ue()?, bits.ue()?, bits.ue()?, bits.ue()?));
    }
    if bits.read(1)? == 0 {
        return Some(());
    }
    // VUI parameters.
    if bits.read(1)? == 1 {
        let idc = bits.read(8)?;
        extras.pixel_aspect = if idc == 255 {
            Some((bits.read(16)?, bits.read(16)?)).filter(|(w, h)| *w > 0 && *h > 0)
        } else {
            usize::try_from(idc)
                .ok()
                .and_then(|idc| idc.checked_sub(1))
                .and_then(|index| PIXEL_ASPECTS.get(index).copied())
        };
    }
    if bits.read(1)? == 1 {
        let _overscan_appropriate = bits.read(1)?;
    }
    if bits.read(1)? == 1 {
        // video_format (3 bits), video_full_range_flag.
        extras.full_range = bits.read(4)? & 1 == 1;
        if bits.read(1)? == 1 {
            // colour_primaries, transfer_characteristics, matrix_coefficients.
            extras.matrix = u8::try_from(bits.read(24)? & 0xFF).ok();
        }
    }
    if bits.read(1)? == 1 {
        let _top = bits.ue()?;
        let _bottom = bits.ue()?;
    }
    if bits.read(1)? == 1 {
        extras.timing = Some((bits.read(32)?, bits.read(32)?));
        let _fixed_frame_rate = bits.read(1)?;
    }
    extras.hrd_at = Some(bits.passed);
    extras.pic_timing = read_pic_timing(bits, &mut extras.max_rate)?;
    Some(())
}

/// M6.645: reads on from the VUI's timing: the HRD parameters (their delays' bits) and whether pictures say how
/// they are shown ([`Sps::pic_timing`]). The highest rate they say goes to `max_rate`.
fn read_pic_timing(bits: &mut Bits<'_>, max_rate: &mut Option<u64>) -> Option<Option<(u8, u8)>> {
    let mut hrd = || -> Option<Option<(u8, u8)>> {
        if bits.read(1)? == 0 {
            return Some(None);
        }
        let (delays, rate) = hrd_parameters(bits)?;
        *max_rate = (*max_rate).max(Some(rate));
        Some(Some(delays))
    };
    let (nal, vcl) = (hrd()?, hrd()?);
    if nal.is_some() || vcl.is_some() {
        let _low_delay = bits.read(1)?;
    }
    Some((bits.read(1)? == 1).then(|| nal.or(vcl).unwrap_or((0, 0))))
}

/// The most coded picture buffer specifications HRD parameters have (`cpb_cnt_minus1` up to 31, E.2.2).
const MAX_CPB_COUNT: u32 = 32;

/// Reads HRD parameters (E.1.2): the bits of `cpb_removal_delay` and of `dpb_output_delay`, and the highest bit rate.
fn hrd_parameters(bits: &mut Bits<'_>) -> Option<((u8, u8), u64)> {
    let count = bits.ue()?.checked_add(1)?;
    if count > MAX_CPB_COUNT {
        return None;
    }
    // bit_rate_scale, cpb_size_scale.
    let scale = bits.read(8)? >> 4;
    let mut rate = 0;
    for _ in 0..count {
        let value = u64::from(bits.ue()?).checked_add(1)?;
        rate = rate.max(value.checked_shl(scale.checked_add(6)?)?);
        let _cpb_size = bits.ue()?;
        let _cbr = bits.read(1)?;
    }
    let _initial_delay = bits.read(5)?;
    let removal = u8::try_from(bits.read(5)?).ok()?.checked_add(1)?;
    let output = u8::try_from(bits.read(5)?).ok()?.checked_add(1)?;
    let _time_offset = bits.read(5)?;
    Some(((removal, output), rate))
}

/// The first sequence parameter set (NAL type 7) in Annex B `data`.
pub fn first_in_annex_b(data: &[u8]) -> Option<Sps> {
    parse(payload_in_annex_b(data)?)
}

/// The payload of the first sequence parameter set in Annex B `data`, as [`parse`] takes it.
pub(crate) fn payload_in_annex_b(data: &[u8]) -> Option<&[u8]> {
    let start = data
        .array_windows()
        .position(|&[a, b, c, nal]| [a, b, c] == [0, 0, 1] && nal & 0x1F == 7)?;
    let body = data.get(start.checked_add(4)?..)?;
    // To the next start code (or the end).
    let end = body
        .array_windows()
        .position(|&[a, b, c]| [a, b, c] == [0, 0, 1])
        .unwrap_or(body.len());
    body.get(..end)
}

/// Parses a sequence parameter set's payload (the bytes after its NAL header, emulation prevention still in).
pub fn parse(payload: &[u8]) -> Option<Sps> {
    read(payload).map(|(sps, _)| sps)
}

/// M6.1034: the highest bit rate that a sequence parameter set's `payload` (as in [`parse`]) says the stream keeps to (the
/// `BitRate` of its HRD parameters, E.2.2), when it says one.
pub(crate) fn max_rate(payload: &[u8]) -> Option<u64> {
    read(payload)?.1.max_rate
}

/// M6.931: how many bits of a sequence parameter set's `payload` (as in [`parse`], emulation prevention not counted) are
/// before its VUI's `nal_hrd_parameters_present_flag` (E.1.1); `None` when it has no VUI parameters.
pub(crate) fn hrd_place(payload: &[u8]) -> Option<usize> {
    read(payload)?.1.hrd_at
}

/// [`parse`], and what else is read on the way.
fn read(payload: &[u8]) -> Option<(Sps, Extras)> {
    let mut bits = Bits::new(payload);
    let profile = u8::try_from(bits.read(8)?).ok()?;
    let _constraints = bits.read(8)?;
    let level = u8::try_from(bits.read(8)?).ok()?;
    let _id = bits.ue()?;
    let (yuv420_8bit, separate_colour_plane) = if matches!(
        profile,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        high_profile_fields(&mut bits)?
    } else {
        (true, false)
    };
    let log2_max_frame_num = u8::try_from(bits.ue()?.checked_add(4)?).ok()?;
    let (poc_type, log2_max_poc_lsb) = picture_order(&mut bits)?;
    let references = u8::try_from(bits.ue()?).ok()?;
    let _gaps = bits.read(1)?;
    let width_mbs = bits.ue()?.checked_add(1)?;
    let height_units = bits.ue()?.checked_add(1)?;
    let frame_mbs_only = bits.read(1)? == 1;
    let width = width_mbs.checked_mul(16)?;
    let height = height_units
        .checked_mul(16)?
        .checked_mul(if frame_mbs_only { 1 } else { 2 })?;
    let mut extras = Extras::default();
    let _ = read_extras(&mut bits, frame_mbs_only, &mut extras);
    // Cropping counts chroma samples: two pixels across, and two lines (four of an interlaced frame) down, in
    // 4:2:0. Other chroma formats are left uncropped.
    let shown = extras
        .crop
        .filter(|_| yuv420_8bit)
        .and_then(|(left, right, top, bottom)| {
            let lines = if frame_mbs_only { 2 } else { 4 };
            let across = left.checked_add(right)?.checked_mul(2)?;
            let down = top.checked_add(bottom)?.checked_mul(lines)?;
            Some((
                width.checked_sub(across).filter(|shown| *shown > 0)?,
                height.checked_sub(down).filter(|shown| *shown > 0)?,
            ))
        })
        .unwrap_or((width, height));
    let sps = Sps {
        profile,
        level,
        width,
        height,
        frame_mbs_only,
        yuv420_8bit,
        shown,
        pixel_aspect: extras.pixel_aspect,
        timing: extras.timing,
        slice: SliceSyntax {
            log2_max_frame_num,
            poc_type,
            log2_max_poc_lsb,
            separate_colour_plane,
            references,
            mbaff: extras.mbaff,
        },
        full_range: extras.full_range,
        matrix: extras.matrix,
        pic_timing: extras.pic_timing,
    };
    Some((sps, extras))
}

/// Reads the chroma format, bit depths and scaling matrix of a High-family profile: whether it is 4:2:0 at 8 bits,
/// and whether its colour planes are coded apart.
fn high_profile_fields(bits: &mut Bits<'_>) -> Option<(bool, bool)> {
    let chroma = bits.ue()?;
    let separate = chroma == 3 && bits.read(1)? == 1;
    let luma_depth = bits.ue()?;
    let chroma_depth = bits.ue()?;
    let _bypass = bits.read(1)?;
    if bits.read(1)? == 1 {
        let lists = if chroma == 3 { 12 } else { 8 };
        for list in 0..lists {
            if bits.read(1)? == 1 {
                skip_scaling_list(bits, if list < 6 { 16 } else { 64 })?;
            }
        }
    }
    Some((
        chroma == 1 && luma_depth == 0 && chroma_depth == 0,
        separate,
    ))
}

/// Reads the picture order count fields: the type, and (type 0) the bits of `pic_order_cnt_lsb`.
fn picture_order(bits: &mut Bits<'_>) -> Option<(u8, u8)> {
    let kind = bits.ue()?;
    let mut lsb_bits = 0;
    match kind {
        0 => {
            lsb_bits = u8::try_from(bits.ue()?.checked_add(4)?).ok()?;
        }
        1 => {
            let _always_zero = bits.read(1)?;
            let _non_ref = bits.se()?;
            let _top_to_bottom = bits.se()?;
            let cycle = bits.ue()?;
            if cycle > 255 {
                return None;
            }
            for _ in 0..cycle {
                let _offset = bits.se()?;
            }
        }
        _ => {}
    }
    Some((u8::try_from(kind).ok()?, lsb_bits))
}

/// The NAL units of Annex B `data`: each one's type and payload (the bytes after its header, to the next start
/// code).
fn nal_units(data: &[u8]) -> impl Iterator<Item = (u8, &[u8])> + '_ {
    let starts: Vec<usize> = data
        .array_windows()
        .enumerate()
        .filter(|(_, window)| **window == [0, 0, 1])
        .map(|(at, _)| at)
        .collect();
    (0..starts.len()).filter_map(move |index| {
        let header = starts.get(index)?.checked_add(3)?;
        let end = starts.get(index + 1).copied().unwrap_or(data.len());
        let kind = data.get(header)? & 0x1F;
        Some((kind, data.get(header.checked_add(1)?..end)?))
    })
}

/// What the first picture of an interlaced stream says of the order of its frame's two fields (`true`: the top one
/// first), each `None` where it says nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FieldOrder {
    /// By the two fields' order counts, the order in which a decoder gives them out (8.2.1), or by the parity of the
    /// field that is coded first. Nothing when the two counts are the same (clause 8.2.1 lets them be).
    pub counted: Option<bool>,
    /// M6.645: by its picture timing SEI message's `pic_struct`, "only a hint" of how to display it (D.2.3, Table D-1).
    pub hinted: Option<bool>,
}

impl FieldOrder {
    /// Whether the top field is first: as hinted, or as counted where there is no hint.
    #[must_use]
    pub fn top_first(self) -> Option<bool> {
        self.hinted.or(self.counted)
    }

    /// M6.799: the hint and the counts contradict each other, which Table D-1 does not allow: neither can be believed
    /// ([`crate::shown_order`]).
    #[must_use]
    pub fn is_disputed(self) -> bool {
        matches!((self.counted, self.hinted), (Some(counted), Some(hinted)) if counted != hinted)
    }
}

/// Whether the first picture of interlaced Annex B `data` (with its sequence parameter set `sps`) shows its top field
/// first ([`FieldOrder::top_first`]); `None` when the stream does not say.
#[must_use]
pub fn top_field_first_in_annex_b(data: &[u8], sps: &Sps) -> Option<bool> {
    field_order_in_annex_b(data, sps).top_first()
}

/// What the first picture of interlaced Annex B `data` (with its sequence parameter set `sps`) says of the order of its
/// fields. Counted (M12.42): a field picture's `bottom_field_flag` (the field coded first), or a frame's
/// `delta_pic_order_cnt_bottom` (7.3.3; 8.2.1: the bottom field's order count less the top field's, negative when
/// the bottom field comes first), the picture parameter set saying whether frames carry it (7.3.2.2); nothing when
/// the stream does not say so this way (no picture parameter set or slice in `data`, a picture order count of type
/// 1 or 2, a frame whose two fields have the same order count). Hinted (M6.645): its picture timing SEI message's
/// `pic_struct`, when the stream has them.
#[must_use]
pub fn field_order_in_annex_b(data: &[u8], sps: &Sps) -> FieldOrder {
    // Each picture parameter set's id and whether frames say their bottom field's order count.
    let mut parameter_sets: Vec<(u32, bool)> = Vec::new();
    let mut hinted = None;
    for (kind, payload) in nal_units(data) {
        match kind {
            6 => {
                if let Some(delays) = sps.pic_timing {
                    hinted = hinted.or_else(|| shown_top_field_first(payload, delays));
                }
            }
            8 => {
                let mut bits = Bits::new(payload);
                let mut read = || {
                    let id = bits.ue()?;
                    let _sps_id = bits.ue()?;
                    let _entropy = bits.read(1)?;
                    Some((id, bits.read(1)? == 1))
                };
                parameter_sets.extend(read());
            }
            1 | 5 => {
                return FieldOrder {
                    counted: slice_top_field_first(payload, kind == 5, sps, &parameter_sets),
                    hinted,
                };
            }
            _ => {}
        }
    }
    FieldOrder::default()
}

/// M6.645: the field an SEI NAL unit's picture timing message (payload type 1, D.1.3) shows first: its `pic_struct`
/// after the two delays (`delays`, their bits; 0 when the stream has no HRD parameters). Table D-1: 1, 3 and 5 the
/// top field first, 2, 4 and 6 the bottom one; a frame (0, 7, 8) says nothing.
fn shown_top_field_first(payload: &[u8], (removal, output): (u8, u8)) -> Option<bool> {
    let mut bits = Bits::new(payload);
    loop {
        let kind = sei_number(&mut bits)?;
        let size = sei_number(&mut bits)?;
        if kind == 1 {
            break;
        }
        for _ in 0..size {
            let _ = bits.read(8)?;
        }
    }
    let _removal = bits.read(removal)?;
    let _output = bits.read(output)?;
    match bits.read(4)? {
        1 | 3 | 5 => Some(true),
        2 | 4 | 6 => Some(false),
        _ => None,
    }
}

/// An SEI message's type or size: bytes of 255 and the byte after them, added up (7.3.2.3.1).
fn sei_number(bits: &mut Bits<'_>) -> Option<u32> {
    let mut value = 0u32;
    loop {
        let byte = bits.read(8)?;
        value = value.checked_add(byte)?;
        if byte != 0xFF {
            return Some(value);
        }
    }
}

/// [`FieldOrder::counted`], from a slice header's first fields (7.3.3).
fn slice_top_field_first(
    payload: &[u8],
    idr: bool,
    sps: &Sps,
    parameter_sets: &[(u32, bool)],
) -> Option<bool> {
    let syntax = sps.slice;
    let mut bits = Bits::new(payload);
    let _first_mb = bits.ue()?;
    let _slice_type = bits.ue()?;
    let pps_id = bits.ue()?;
    if syntax.separate_colour_plane {
        let _plane = bits.read(2)?;
    }
    let _frame_num = bits.read(syntax.log2_max_frame_num)?;
    let mut field_picture = false;
    if !sps.frame_mbs_only {
        field_picture = bits.read(1)? == 1;
        if field_picture {
            return Some(bits.read(1)? == 0);
        }
    }
    if idr {
        let _idr_pic_id = bits.ue()?;
    }
    let (_, bottom_present) = parameter_sets.iter().find(|(id, _)| *id == pps_id)?;
    if syntax.poc_type != 0 || !*bottom_present || field_picture {
        return None;
    }
    let _poc_lsb = bits.read(syntax.log2_max_poc_lsb)?;
    let delta = bits.se()?;
    (delta != 0).then_some(delta > 0)
}

/// How the first slice of an access unit says its picture is coded (7.3.3), as far as telling the two fields of a frame
/// coded apart goes (M6.772).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureCoding {
    /// `frame_num`: the same in both fields of a frame.
    pub frame_num: u32,
    /// `None` for a frame; `Some(bottom)` for a field picture (`field_pic_flag`), `bottom_field_flag` saying which.
    pub field: Option<bool>,
}

impl PictureCoding {
    /// Whether a picture coded like this is the second field of the frame whose first one is `first`, the picture
    /// decoded just before it: a field of the other parity with the same `frame_num` (3.30: the two fields of a
    /// complementary field pair are consecutive access units).
    #[must_use]
    pub fn is_second_field_after(self, first: Self) -> bool {
        matches!((first.field, self.field), (Some(before), Some(now)) if before != now)
            && first.frame_num == self.frame_num
    }
}

/// Whether the picture of Annex B `data` opens a GOP a player can start at (M6.772): its sequence parameter set is with
/// it, and it is an IDR picture, an I picture (`slice_type` 2 or 7, table 7-6: a camcorder's open GOPs, which say no
/// more than that), or has a recovery point SEI message (D.1.8, payload type 6) that says its own frame is the first
/// right one (`recovery_frame_cnt` 0).
#[must_use]
pub fn opens_a_gop(data: &[u8]) -> bool {
    let (mut sets, mut recovers) = (false, false);
    for (kind, payload) in nal_units(data) {
        match kind {
            7 => sets = true,
            6 => recovers |= recovers_at_once(payload),
            5 => return sets,
            1 | 2 => return sets && (recovers || is_intra_slice(payload)),
            _ => {}
        }
    }
    false
}

/// Whether the slices of Annex B `data` are those of one picture (M6.783): each starts further on in it than the one
/// before it (7.4.3: `first_mb_in_slice`, but in the Baseline profile's order of its own), and all of them or none are
/// an IDR picture's (7.4.1.2.4).
pub(crate) fn is_of_one_picture(data: &[u8]) -> bool {
    let mut last: Option<(bool, u32)> = None;
    nal_units(data)
        .filter(|(kind, _)| matches!(kind, 1 | 2 | 5))
        .all(|(kind, payload)| {
            let Some(first_mb) = Bits::new(payload).ue() else {
                return true;
            };
            let follows = last.is_none_or(|(idr, before)| idr == (kind == 5) && first_mb > before);
            last = Some((kind == 5, first_mb));
            follows
        })
}

/// Whether a slice's header says it is an I slice (7.3.3: `first_mb_in_slice`, then `slice_type`).
fn is_intra_slice(payload: &[u8]) -> bool {
    let mut bits = Bits::new(payload);
    bits.ue()
        .and_then(|_| bits.ue())
        .is_some_and(|kind| matches!(kind, 2 | 7))
}

/// Whether an SEI NAL unit's payload has a recovery point message with a `recovery_frame_cnt` of 0.
fn recovers_at_once(payload: &[u8]) -> bool {
    let mut bits = Bits::new(payload);
    while let (Some(kind), Some(size)) = (sei_number(&mut bits), sei_number(&mut bits)) {
        if kind == 6 {
            return bits.ue() == Some(0);
        }
        for _ in 0..size {
            if bits.read(8).is_none() {
                return false;
            }
        }
    }
    false
}

/// How the first picture of Annex B `data`, of a stream with the sequence parameter set `sps`, is coded (M6.772);
/// `None` when `data` has no slice, or it ends too soon.
#[must_use]
pub fn picture_coding(data: &[u8], sps: &Sps) -> Option<PictureCoding> {
    // Slices of a whole picture (types 1 and 5) and a partitioned one's first part (type 2, 7.3.2.9.1) start alike.
    let mut from = 0usize;
    let payload = loop {
        let rest = data.get(from..)?;
        let at = rest
            .array_windows()
            .position(|window| *window == [0, 0, 1])?;
        let header = from.checked_add(at)?.checked_add(3)?;
        if matches!(data.get(header)? & 0x1F, 1 | 2 | 5) {
            break data.get(header.checked_add(1)?..)?;
        }
        from = header;
    };
    let mut bits = Bits::new(payload);
    let _first_mb = bits.ue()?;
    let _slice_type = bits.ue()?;
    let _pps_id = bits.ue()?;
    if sps.slice.separate_colour_plane {
        let _plane = bits.read(2)?;
    }
    let frame_num = bits.read(sps.slice.log2_max_frame_num)?;
    let field = if !sps.frame_mbs_only && bits.read(1)? == 1 {
        Some(bits.read(1)? == 1)
    } else {
        None
    };
    Some(PictureCoding { frame_num, field })
}

/// Skips a scaling list of `size` entries (7.3.2.1.1.1).
fn skip_scaling_list(bits: &mut Bits<'_>, size: u32) -> Option<()> {
    let (mut last, mut next) = (8i64, 8i64);
    for _ in 0..size {
        if next != 0 {
            let delta = i64::from(bits.se()?);
            next = (last + delta).rem_euclid(256);
        }
        if next != 0 {
            last = next;
        }
    }
    Some(())
}

/// A bit reader over a NAL payload that steps over emulation prevention bytes (00 00 03).
struct Bits<'a> {
    data: &'a [u8],
    /// The next byte.
    at: usize,
    /// Bits of the current byte already read.
    used: u8,
    /// Zero bytes just before `at`.
    zeros: u8,
    /// How many bits were read.
    passed: usize,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            at: 0,
            used: 0,
            zeros: 0,
            passed: 0,
        }
    }

    fn bit(&mut self) -> Option<u32> {
        if self.used == 0 && self.zeros >= 2 && self.data.get(self.at) == Some(&3) {
            self.at = self.at.checked_add(1)?;
            self.zeros = 0;
        }
        let byte = *self.data.get(self.at)?;
        let bit = (byte >> (7 - self.used)) & 1;
        self.used += 1;
        self.passed = self.passed.saturating_add(1);
        if self.used == 8 {
            self.used = 0;
            self.at = self.at.checked_add(1)?;
            self.zeros = if byte == 0 {
                self.zeros.saturating_add(1)
            } else {
                0
            };
        }
        Some(u32::from(bit))
    }

    fn read(&mut self, count: u8) -> Option<u32> {
        let mut value = 0u32;
        for _ in 0..count.min(32) {
            value = value << 1 | self.bit()?;
        }
        Some(value)
    }

    /// An unsigned Exp-Golomb code (9.1).
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0u8;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        let rest = self.read(zeros)?;
        (1u32 << zeros).checked_sub(1)?.checked_add(rest)
    }

    /// A signed Exp-Golomb code (9.1.1).
    fn se(&mut self) -> Option<i32> {
        let code = self.ue()?;
        let magnitude = i32::try_from(code.div_ceil(2)).ok()?;
        Some(if code % 2 == 1 { magnitude } else { -magnitude })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The sequence parameter set of a 1080i High@4.1 stream (frame_mbs_only_flag 0), with emulation prevention.
    pub(crate) const SPS_1080I: [u8; 41] = [
        0x64, 0x00, 0x29, 0xac, 0xd1, 0x40, 0x78, 0x04, 0x4f, 0xde, 0x02, 0x84, 0x04, 0x04, 0x05,
        0x00, 0x00, 0x03, 0x03, 0xe9, 0x00, 0x00, 0xea, 0x60, 0xe6, 0xa0, 0x00, 0x17, 0xa6, 0xb0,
        0x00, 0x0b, 0xd3, 0x5a, 0x4c, 0x30, 0x0f, 0x8b, 0x16, 0x00, 0x00,
    ];

    #[test]
    fn reads_an_interlaced_1080_sps() {
        let sps = parse(&SPS_1080I);
        assert_eq!(
            sps,
            Some(Sps {
                profile: 100,
                level: 41,
                width: 1920,
                height: 1088,
                frame_mbs_only: false,
                yuv420_8bit: true,
                shown: (1920, 1080),
                pixel_aspect: Some((1, 1)),
                timing: Some((1001, 60_000)),
                slice: SliceSyntax {
                    log2_max_frame_num: 4,
                    poc_type: 0,
                    log2_max_poc_lsb: 5,
                    separate_colour_plane: false,
                    references: 4,
                    mbaff: true,
                },
                full_range: false,
                matrix: Some(1),
                // HRD parameters with 13- and 7-bit delays, then pic_struct_present_flag (as ffmpeg's trace reads it).
                pic_timing: Some((13, 7)),
            })
        );
        assert_eq!(super::max_rate(&SPS_1080I), Some(49_600_000));
        assert_eq!(super::max_rate(&SPS_1080P_FULL_601), None);
        let rate = sps.and_then(|sps| sps.frame_rate()).unwrap_or_default();
        assert!((rate - 30_000.0 / 1001.0).abs() < 1e-9, "{rate}");
    }

    /// M6.556: a 1080p High@4.1 stream's sequence parameter set (libx264, 23.976) that says full range and the
    /// BT.601 matrix (6, SMPTE 170M) in its VUI.
    const SPS_1080P_FULL_601: [u8; 28] = [
        0x64, 0x00, 0x29, 0xac, 0xd9, 0x40, 0x78, 0x02, 0x27, 0xe5, 0xc0, 0x5b, 0x81, 0x01, 0x03,
        0x20, 0x00, 0x00, 0x7d, 0x20, 0x00, 0x17, 0x70, 0x01, 0xe3, 0x06, 0x32, 0xc0,
    ];

    /// M6.556: the VUI's video signal type is read: full range and the matrix.
    #[test]
    fn reads_the_range_and_matrix() {
        let sps = parse(&SPS_1080P_FULL_601);
        assert_eq!(
            sps.map(|sps| (sps.width, sps.shown, sps.full_range, sps.matrix)),
            Some((1920, (1920, 1080), true, Some(6)))
        );
    }

    #[test]
    fn finds_the_sps_in_annex_b() {
        let mut data = vec![0, 0, 0, 1, 9, 0xF0, 0, 0, 0, 1, 0x67];
        data.extend_from_slice(SPS_1080I.get(..24).unwrap_or_default());
        data.extend_from_slice(&[0, 0, 1, 0x68, 0xEE]);
        let sps = first_in_annex_b(&data);
        assert_eq!(sps.map(|sps| (sps.width, sps.height)), Some((1920, 1088)));
    }

    /// Bytes from a string of bits (spaces ignored), the last byte padded with zeros.
    pub(crate) fn bits(text: &str) -> Vec<u8> {
        let digits: Vec<u8> = text
            .bytes()
            .filter(|b| *b != b' ')
            .map(|b| b - b'0')
            .collect();
        digits
            .chunks(8)
            .map(|chunk| {
                chunk
                    .iter()
                    .chain(std::iter::repeat(&0))
                    .take(8)
                    .fold(0u8, |byte, bit| byte << 1 | bit)
            })
            .collect()
    }

    /// An Annex B stream: the 1080i SPS, a PPS (`bottom_present`: frames say their bottom field's order count), and
    /// an IDR slice whose header continues with `slice_rest` (after `first_mb`, `slice_type` 7, `pps_id` 0 and a
    /// four-bit `frame_num`).
    fn stream(bottom_present: bool, slice_rest: &str) -> Vec<u8> {
        let mut data = vec![0, 0, 0, 1, 0x67];
        data.extend_from_slice(&SPS_1080I);
        data.extend_from_slice(&[0, 0, 0, 1, 0x68]);
        data.extend(bits(&format!("1 1 0 {} 1", u8::from(bottom_present))));
        data.extend_from_slice(&[0, 0, 0, 1, 0x65]);
        data.extend(bits(&format!("1 0001000 1 0000 {slice_rest} 1")));
        data
    }

    /// `bytes` with emulation prevention (7.4.1): a 3 after two zeros before a byte of 3 or less.
    fn escaped(bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut zeros = 0;
        for &byte in bytes {
            if zeros >= 2 && byte <= 3 {
                out.push(3);
                zeros = 0;
            }
            out.push(byte);
            zeros = if byte == 0 { zeros + 1 } else { 0 };
        }
        out
    }

    /// [`stream`] with an SEI NAL unit before the slice: a user data message (type 5, two bytes), then a picture
    /// timing message whose 13- and 7-bit delays (the 1080i SPS's) are zero and whose `pic_struct` is given.
    fn stream_with_timing(pic_struct: u8, slice_rest: &str) -> Vec<u8> {
        let plain = stream(true, slice_rest);
        let slice = plain
            .windows(5)
            .position(|window| window == [0, 0, 0, 1, 0x65])
            .unwrap_or(plain.len());
        let mut sei = vec![5, 2, 0xAB, 0xCD, 1, 4];
        sei.extend(bits(&format!(
            "{} {} {pic_struct:04b} 00 1",
            "0".repeat(13),
            "0".repeat(7)
        )));
        let mut data = plain.get(..slice).unwrap_or_default().to_vec();
        data.extend_from_slice(&[0, 0, 0, 1, 0x06]);
        data.extend(escaped(&sei));
        data.extend_from_slice(plain.get(slice..).unwrap_or_default());
        data
    }

    /// M6.645: a picture timing message's `pic_struct` says which field is shown first before the order counts do
    /// (ffmpeg's libx264 can write the top field first there and the bottom one in the counts); a frame's
    /// `pic_struct` (0) leaves it to the counts, and a stream whose SPS says its pictures have none is read by them.
    #[test]
    fn the_shown_order_comes_before_the_order_counts() {
        let sps = parse(&SPS_1080I).expect("the 1080i SPS");
        // Counts: the bottom field first (-1), or the top (+1).
        let (bottom, top) = ("0 1 00000 011", "0 1 00000 010");
        assert_eq!(
            top_field_first_in_annex_b(&stream_with_timing(3, bottom), &sps),
            Some(true)
        );
        assert_eq!(
            top_field_first_in_annex_b(&stream_with_timing(4, top), &sps),
            Some(false)
        );
        assert_eq!(
            top_field_first_in_annex_b(&stream_with_timing(6, top), &sps),
            Some(false)
        );
        assert_eq!(
            top_field_first_in_annex_b(&stream_with_timing(0, bottom), &sps),
            Some(false)
        );
        let untimed = Sps {
            pic_timing: None,
            ..sps
        };
        assert_eq!(
            top_field_first_in_annex_b(&stream_with_timing(3, bottom), &untimed),
            Some(false)
        );
        // M6.799: the two may not contradict each other (Table D-1); equal counts and a hint, or one of them alone, do
        // not.
        for (stream, counted, hinted, disputed) in [
            (stream_with_timing(3, bottom), Some(false), Some(true), true),
            (stream_with_timing(5, bottom), Some(false), Some(true), true),
            (stream_with_timing(4, top), Some(true), Some(false), true),
            (stream_with_timing(3, top), Some(true), Some(true), false),
            (
                stream_with_timing(4, bottom),
                Some(false),
                Some(false),
                false,
            ),
            (stream_with_timing(0, bottom), Some(false), None, false),
            (
                stream_with_timing(4, "0 1 00000 1"),
                None,
                Some(false),
                false,
            ),
            // Field pictures: the bottom one coded first, hinted as a top one; and as what it is.
            (stream_with_timing(1, "1 1"), Some(false), Some(true), true),
            (
                stream_with_timing(2, "1 1"),
                Some(false),
                Some(false),
                false,
            ),
            (stream(true, top), Some(true), None, false),
        ] {
            let order = field_order_in_annex_b(&stream, &sps);
            assert_eq!(order, FieldOrder { counted, hinted });
            assert_eq!(order.is_disputed(), disputed, "{order:?}");
            assert_eq!(order.top_first(), hinted.or(counted));
        }
        // Cut anywhere: no panic.
        let whole = stream_with_timing(4, top);
        for len in 0..whole.len() {
            let _ = top_field_first_in_annex_b(whole.get(..len).unwrap_or_default(), &sps);
        }
    }

    /// M6.772: a slice header says whether its picture is a frame or a field, and the two fields of a frame have the
    /// same `frame_num` and are of different parity.
    #[test]
    fn reads_whether_a_picture_is_a_field() {
        let sps = parse(&SPS_1080I).expect("the 1080i SPS");
        let coding = |rest: &str| picture_coding(&stream(false, rest), &sps);
        let of = |frame_num, field| PictureCoding { frame_num, field };
        assert_eq!(coding("0 1 00000"), Some(of(0, None)));
        let (top, bottom) = (of(0, Some(false)), of(0, Some(true)));
        assert_eq!(coding("1 0"), Some(top));
        assert_eq!(coding("1 1"), Some(bottom));
        assert!(bottom.is_second_field_after(top) && top.is_second_field_after(bottom));
        assert!(!top.is_second_field_after(top));
        assert!(!of(1, Some(true)).is_second_field_after(top));
        assert!(!of(0, None).is_second_field_after(top));
        assert!(!bottom.is_second_field_after(of(0, None)));
        // A progressive stream's slices have no field flag.
        let progressive = Sps {
            frame_mbs_only: true,
            ..sps
        };
        assert_eq!(
            picture_coding(&stream(false, "1 1"), &progressive),
            Some(of(0, None))
        );
        // No slice, and cut anywhere.
        assert_eq!(picture_coding(&[0, 0, 1, 9, 0xF0], &sps), None);
        let whole = stream(false, "1 1");
        for len in 0..whole.len() {
            let _ = picture_coding(whole.get(..len).unwrap_or_default(), &sps);
        }
    }

    /// M6.772: the pictures a player can start at: IDR pictures, I pictures with the parameter set (a camcorder's open
    /// GOPs), and pictures with a recovery point at their own frame.
    #[test]
    fn finds_the_pictures_that_open_a_gop() {
        let sets = [0, 0, 1, 0x67, 100, 0, 41];
        let nal = |header: u8, text: &str| [&[0, 0, 1, header][..], &bits(text)].concat();
        // first_mb 0, then slice_type 7 (I), 2 (I) and 5 (P).
        let (all_i, i, p) = ("1 0001000 1", "1 011 1", "1 00110 1");
        assert!(opens_a_gop(&[&sets[..], &nal(0x65, all_i)].concat()));
        assert!(opens_a_gop(&[&sets[..], &nal(0x41, all_i)].concat()));
        assert!(opens_a_gop(&[&sets[..], &nal(0x41, i)].concat()));
        assert!(!opens_a_gop(&[&sets[..], &nal(0x41, p)].concat()));
        assert!(!opens_a_gop(&nal(0x41, all_i)));
        assert!(!opens_a_gop(&nal(0x65, all_i)));
        // Recovery points (type 6, one byte): recovery_frame_cnt 0 (the code 1), and 3 (00100).
        let point = |count: &str| [&[0, 0, 1, 6, 5, 1, 0xAA, 6, 1][..], &bits(count)].concat();
        let at_once = [&sets[..], &point("1 1"), &nal(0x41, p)].concat();
        assert!(opens_a_gop(&at_once));
        assert!(!opens_a_gop(
            &[&sets[..], &point("00100 1"), &nal(0x41, p)].concat()
        ));
        assert!(!opens_a_gop(&[]));
        assert!(!opens_a_gop(&sets));
        for len in 0..at_once.len() {
            let _ = opens_a_gop(at_once.get(..len).unwrap_or_default());
        }
    }

    /// M6.783: slices of two pictures in one unit, as where recordings cut in the middle of a picture were joined.
    #[test]
    fn slices_of_another_picture_are_told() {
        let slice = |header: u8, first_mb: &str| {
            [&[0, 0, 1, header][..], &bits(&format!("{first_mb} 1 1"))].concat()
        };
        // first_mb_in_slice 0, 1, 3 and 1 again.
        let (none, one, three) = ("1", "010", "00100");
        let whole = [slice(0x41, none), slice(0x41, one), slice(0x41, three)].concat();
        assert!(is_of_one_picture(&whole));
        assert!(!is_of_one_picture(
            &[&whole[..], &slice(0x41, three)].concat()
        ));
        assert!(!is_of_one_picture(
            &[&whole[..], &slice(0x41, one)].concat()
        ));
        let idr = [slice(0x41, none), slice(0x65, one)].concat();
        assert!(!is_of_one_picture(&idr));
        assert!(is_of_one_picture(
            &[slice(0x65, none), slice(0x65, one)].concat()
        ));
        assert!(is_of_one_picture(&[]));
        for len in 0..whole.len() {
            assert!(
                is_of_one_picture(whole.get(..len).unwrap_or_default()),
                "{len}"
            );
        }
    }

    /// M12.42: the first picture says which field comes first: a frame by the sign of `delta_pic_order_cnt_bottom`
    /// (when the PPS says frames carry it), a field picture by `bottom_field_flag`.
    #[test]
    fn reads_which_field_comes_first() {
        let sps = parse(&SPS_1080I).expect("the 1080i SPS");
        // Frames (field_pic_flag 0), idr_pic_id 0, a five-bit pic_order_cnt_lsb, then se(v) -1 or +1.
        assert_eq!(
            top_field_first_in_annex_b(&stream(true, "0 1 00000 011"), &sps),
            Some(false)
        );
        assert_eq!(
            top_field_first_in_annex_b(&stream(true, "0 1 00000 010"), &sps),
            Some(true)
        );
        assert_eq!(
            top_field_first_in_annex_b(&stream(true, "0 1 00000 1"), &sps),
            None
        );
        assert_eq!(
            top_field_first_in_annex_b(&stream(false, "0 1 00000"), &sps),
            None
        );
        // Field pictures: the bottom field coded first, or the top.
        assert_eq!(
            top_field_first_in_annex_b(&stream(false, "1 1"), &sps),
            Some(false)
        );
        assert_eq!(
            top_field_first_in_annex_b(&stream(false, "1 0"), &sps),
            Some(true)
        );
        // Cut anywhere, or nothing like a stream: no answer, no panic.
        let whole = stream(true, "0 1 00000 011");
        for len in 0..whole.len() {
            let _ = top_field_first_in_annex_b(whole.get(..len).unwrap_or_default(), &sps);
        }
        assert_eq!(top_field_first_in_annex_b(&[0xFF; 64], &sps), None);
        assert_eq!(
            top_field_first_in_annex_b(&[0, 0, 1, 0x65, 0, 0, 1], &sps),
            None
        );
    }

    #[test]
    fn hostile_bytes_do_not_panic() {
        for len in 0..SPS_1080I.len() {
            let _ = parse(SPS_1080I.get(..len).unwrap_or_default());
        }
        let _ = parse(&[0xFF; 64]);
        let _ = parse(&[0x00; 64]);
        let _ = first_in_annex_b(&[0, 0, 1, 7]);
    }
}
