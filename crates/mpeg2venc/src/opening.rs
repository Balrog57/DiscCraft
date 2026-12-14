//! M6.771: closes the first GOP of an MPEG-2 stream cut out of a longer one, so that the stream can go on a disc as it
//! is. Such a stream often starts with an open GOP: its I picture, then the B pictures shown before it, which also
//! refer to a picture that was cut off and cannot be decoded. Each of them is replaced by a P picture that repeats the
//! I picture (every macroblock but the first and the last of a slice skipped, ISO/IEC 13818-2 7.6.6: the prediction
//! from the last I or P picture with no motion, exactly its samples), shown after it:
//!
//! | | decoded and stored | shown |
//! |---|---|---|
//! | before | I2 B0 B1 P5 B3 B4 | (B0) (B1) I2 B3 B4 P5 |
//! | after | I0 P1 P2 P5 B3 B4 | I0 P1 P2 B3 B4 P5 |
//!
//! Every later picture decodes to the same samples as before: the picture it refers to, I2 before, is now P2, a copy
//! of it. Each replaced picture is as long as it was (zero bytes fill it up, 13818-2 5.2.3 `next_start_code`), so the
//! number of pictures, the bytes, the rate and the buffer stay as they were.

use crate::bitwriter::BitWriter;
use crate::vlc;

/// More pictures than an open GOP has before its I picture: the stream is not what it seems.
const MAX_LEADING: usize = 16;
/// `picture_coding_type`s.
pub(crate) const TYPE_I: u8 = 1;
pub(crate) const TYPE_B: u8 = 3;
/// `picture_structure` of a frame picture.
pub(crate) const FRAME_PICTURE: u8 = 3;
/// The flags of a picture coding extension's fourth byte after its start code.
const TOP_FIELD_FIRST: u8 = 0x80;
const REPEAT_FIRST_FIELD: u8 = 0x02;

/// Where a unit's headers are (the byte after each start code) and what its picture's say.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Headers {
    pub(crate) sequence: Option<usize>,
    pub(crate) sequence_extension: Option<usize>,
    pub(crate) gop: Option<usize>,
    pub(crate) picture: usize,
    pub(crate) picture_extension: usize,
    pub(crate) temporal_reference: u16,
    pub(crate) kind: u8,
    pub(crate) vbv_delay: u16,
    pub(crate) structure: u8,
    pub(crate) top_field_first: bool,
    pub(crate) repeat_first_field: bool,
    pub(crate) progressive_frame: bool,
}

/// The first bytes of an MPEG-2 stream made anew where its first GOP is an open one (module doc): those of its I
/// picture and the B pictures shown before it, to be written over the same bytes of the stream (they are as many).
/// Empty when the GOP is closed already. `head` is the stream from its start on, at least up to the slices of the first
/// I or P picture after the first; what follows may be cut anywhere. With `whole` it is all of the stream, which may end
/// with those B pictures (M6.867).
///
/// `None` when it cannot be done: the stream does not start with a sequence header, a GOP header and an I picture, it
/// is MPEG-1 or codes fields as pictures, its pictures are not numbered from 0, no picture follows those shown before
/// the I picture, or a B picture is too short to hold the P picture that replaces it.
#[must_use]
pub fn close_start(head: &[u8], whole: bool) -> Option<Vec<u8>> {
    const SEQUENCE_END: &[u8] = &[0, 0, 1, 0xB7];
    let pictures = match head.strip_suffix(SEQUENCE_END) {
        Some(pictures) if whole => pictures,
        _ => head,
    };
    close_first_gop(&units(pictures, MAX_LEADING + 1), whole).map(|units| units.concat())
}

/// M6.1036: the group of pictures `gop`, all of its bytes, without the B pictures shown before its I picture: closed, the
/// others numbered from that on. So it follows pictures that were coded anew up to where those B pictures are shown, which
/// they are then part of; the rest decodes to the same samples as before.
///
/// `None` when that cannot be done: the group does not start with a GOP header and an I picture, it is MPEG-1 or codes
/// fields as pictures, or its pictures are not numbered as they have to be.
#[must_use]
pub fn without_leading(gop: &[u8]) -> Option<Vec<u8>> {
    let units = units(gop, usize::MAX);
    let first = headers(units.first()?)?;
    if first.kind != TYPE_I {
        return None;
    }
    let leading = first.temporal_reference;
    let mut out = Vec::with_capacity(gop.len());
    let mut left = leading;
    for (index, unit) in units.iter().enumerate() {
        let found = headers(unit)?;
        if found.structure != FRAME_PICTURE || found.gop.is_some() != (index == 0) {
            return None;
        }
        let Some(number) = found.temporal_reference.checked_sub(leading) else {
            if found.kind != TYPE_B {
                return None;
            }
            left = left.checked_sub(1)?;
            continue;
        };
        let start = out.len();
        out.extend_from_slice(unit);
        let unit = out.get_mut(start..)?;
        if let Some(gop) = found.gop {
            // closed_gop and broken_link, after the 25 bits of the time code.
            let link = unit.get_mut(gop.checked_add(3)?)?;
            *link = (*link & !0x20) | 0x40;
        }
        renumber(unit, &found, number)?;
    }
    (left == 0).then_some(out)
}

/// Writes the temporal reference `number` into the picture in `unit`, whose headers are at `found`.
pub(crate) fn renumber(unit: &mut [u8], found: &Headers, number: u16) -> Option<()> {
    if number > 0x3FF {
        return None;
    }
    // The ten bits after the picture's start code.
    let [high, low] = (number << 6).to_be_bytes();
    *unit.get_mut(found.picture)? = high;
    let byte = unit.get_mut(found.picture.checked_add(1)?)?;
    *byte = (*byte & 0x3F) | low;
    Some(())
}

/// The first pictures of the stream `head`, at most `most` of them and one more, each from the first header after the
/// slices of the one before.
fn units(head: &[u8], most: usize) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let (mut start, mut sliced, mut at) = (0_usize, false, 0_usize);
    while let Some((found, code)) = next_start_code(head, at) {
        let slice = (0x01..=0xAF).contains(&code);
        if sliced && !slice {
            out.extend(head.get(start..found));
            if out.len() > most {
                return out;
            }
            (start, sliced) = (found, false);
        }
        sliced |= slice;
        at = found.saturating_add(3);
    }
    out.extend(head.get(start..).filter(|rest| !rest.is_empty()));
    out
}

/// Where the next start code of `data` from `at` on starts, and the byte that says what it is.
pub(crate) fn next_start_code(data: &[u8], at: usize) -> Option<(usize, u8)> {
    let found = data
        .get(at..)?
        .windows(3)
        .position(|bytes| bytes == [0, 0, 1])?
        .checked_add(at)?;
    Some((found, *data.get(found.checked_add(3)?)?))
}

/// [`close_start`] of the stream's first pictures `units` (decoding order, each with the headers before it): the new
/// bytes of those changed. With `whole` there are no others.
pub(crate) fn close_first_gop(units: &[&[u8]], whole: bool) -> Option<Vec<Vec<u8>>> {
    let (first, rest) = units.split_first()?;
    let intra = headers(first)?;
    let (sequence, extension, gop) = (intra.sequence?, intra.sequence_extension?, intra.gop?);
    if intra.kind != TYPE_I || intra.structure != FRAME_PICTURE {
        return None;
    }
    // closed_gop and broken_link, after the 25 bits of the time code.
    let link = gop.checked_add(3)?;
    if first.get(link)? & 0x40 != 0 {
        return Some(Vec::new());
    }
    let (columns, rows) = macroblocks(first.get(sequence..)?, first.get(extension..)?)?;

    let mut leading = Vec::new();
    let mut ended = whole;
    for unit in rest {
        let picture = headers(unit)?;
        if picture.kind != TYPE_B {
            ended = true;
            break;
        }
        let number = u16::try_from(leading.len()).ok()?;
        if leading.len() >= MAX_LEADING
            || picture.structure != FRAME_PICTURE
            || picture.gop.is_some()
            || picture.temporal_reference != number
        {
            return None;
        }
        leading.push((picture, unit.len()));
    }
    if !ended || intra.temporal_reference != u16::try_from(leading.len()).ok()? {
        return None;
    }

    // Which field each of them shows first, and for how long (pulldown), stays in the order they are shown.
    let flags = |picture: &Headers| (picture.top_field_first, picture.repeat_first_field);
    let mut shown: Vec<(bool, bool)> = leading.iter().map(|(picture, _)| flags(picture)).collect();
    shown.push(flags(&intra));
    let (intra_flags, others) = shown.split_first()?;
    let interlaced = !intra.progressive_frame;
    if interlaced && shown.iter().any(|(_, repeat)| *repeat) {
        return None;
    }

    let mut out = Vec::with_capacity(units.len());
    let mut intra_unit = first.to_vec();
    let linked = intra_unit.get_mut(link)?;
    *linked = (*linked & !0x20) | 0x40;
    renumber(&mut intra_unit, &intra, 0)?;
    set_flags(&mut intra_unit, &intra, *intra_flags)?;
    out.push(intra_unit);

    for ((number, (picture, length)), flags) in (1_u16..).zip(&leading).zip(others) {
        let mut unit = repeat_picture(
            number,
            picture.vbv_delay,
            (flags.0, flags.1, intra.progressive_frame),
            (columns, rows),
        );
        if unit.len() > *length {
            return None;
        }
        unit.resize(*length, 0);
        out.push(unit);
    }
    Some(out)
}

/// Writes (top_field_first, repeat_first_field) into the picture in `unit`, whose headers are at `found`.
pub(crate) fn set_flags(unit: &mut [u8], found: &Headers, flags: (bool, bool)) -> Option<()> {
    let byte = unit.get_mut(found.picture_extension.checked_add(3)?)?;
    *byte = (*byte & !(TOP_FIELD_FIRST | REPEAT_FIRST_FIELD)) | flag_bits(flags);
    Some(())
}

/// The bits of a picture coding extension's fourth byte for (top_field_first, repeat_first_field).
fn flag_bits((top, repeat): (bool, bool)) -> u8 {
    (if top { TOP_FIELD_FIRST } else { 0 }) | (if repeat { REPEAT_FIRST_FIELD } else { 0 })
}

/// The headers of the picture in `unit`; `None` without a picture header and its coding extension before the first
/// slice.
pub(crate) fn headers(unit: &[u8]) -> Option<Headers> {
    let mut found = Headers::default();
    let mut at = 0_usize;
    loop {
        let (start, code) = next_start_code(unit, at)?;
        let body = start.checked_add(4)?;
        let byte = |offset: usize| unit.get(body.checked_add(offset)?).copied();
        match code {
            0xB3 => found.sequence = Some(body),
            0xB8 => found.gop = Some(body),
            0x00 => {
                let (a, b, c, d) = (byte(0)?, byte(1)?, byte(2)?, byte(3)?);
                found.picture = body;
                found.temporal_reference = (u16::from(a) << 2) | u16::from(b >> 6);
                found.kind = (b >> 3) & 0x07;
                found.vbv_delay =
                    (u16::from(b & 0x07) << 13) | (u16::from(c) << 5) | u16::from(d >> 3);
            }
            0xB5 => match byte(0)? >> 4 {
                1 => found.sequence_extension = Some(body),
                8 => {
                    let flags = byte(3)?;
                    found.picture_extension = body;
                    found.structure = byte(2)? & 0x03;
                    found.top_field_first = flags & TOP_FIELD_FIRST != 0;
                    found.repeat_first_field = flags & REPEAT_FIRST_FIELD != 0;
                    found.progressive_frame = byte(4)? & 0x80 != 0;
                }
                _ => {}
            },
            // A slice: the headers are over.
            0x01..=0xAF => {
                return (found.picture > 0 && found.picture_extension > found.picture)
                    .then_some(found);
            }
            _ => {}
        }
        at = body;
    }
}

/// A picture's macroblocks across and down, from the sequence header and its extension (the bytes after their start
/// codes): 4:2:0 of at least two macroblocks across and at most the rows one byte numbers.
pub(crate) fn macroblocks(header: &[u8], extension: &[u8]) -> Option<(u32, u8)> {
    let byte = |bytes: &[u8], at: usize| bytes.get(at).copied().map(u32::from);
    let (a, b, c) = (byte(header, 0)?, byte(header, 1)?, byte(header, 2)?);
    let (x, y) = (byte(extension, 1)?, byte(extension, 2)?);
    let width = (a << 4) | (b >> 4) | ((x & 1) << 13) | ((y >> 7) << 12);
    let height = ((b & 0x0F) << 8) | c | (((y >> 5) & 0x03) << 12);
    let (progressive, chroma) = (x & 0x08 != 0, (x >> 1) & 0x03);
    let rows = if progressive {
        height.div_ceil(16)
    } else {
        // Both fields a whole number of macroblocks high (6.3.3).
        height.div_ceil(32) * 2
    };
    let columns = width.div_ceil(16);
    (chroma == 1 && columns >= 2 && (1..=0xAF).contains(&rows))
        .then(|| Some((columns, u8::try_from(rows).ok()?)))
        .flatten()
}

/// A P frame picture that repeats the last I or P picture: number `number` in its GOP, (top_field_first,
/// repeat_first_field, progressive_frame) as given.
pub(crate) fn repeat_picture(
    number: u16,
    vbv_delay: u16,
    (top, repeat, progressive): (bool, bool, bool),
    (columns, rows): (u32, u8),
) -> Vec<u8> {
    let mut writer = BitWriter::new();
    // picture_header: a P picture; its motion codes' MPEG-1 fields are 0 and 7 in MPEG-2.
    writer.write_start_code(0x00);
    writer.write_bits(u32::from(number), 10);
    writer.write_bits(2, 3);
    writer.write_bits(u32::from(vbv_delay), 16);
    writer.write_bits(0, 1);
    writer.write_bits(7, 3);
    writer.write_bits(0, 1);
    // picture_coding_extension: f_code 1 forwards, none backwards; a frame predicted and coded as a frame.
    writer.write_start_code(0xB5);
    writer.write_bits(8, 4);
    writer.write_bits(0x11FF, 16);
    writer.write_bits(0, 2);
    writer.write_bits(u32::from(FRAME_PICTURE), 2);
    writer.write_bit(top);
    writer.write_bit(true); // frame_pred_frame_dct
    writer.write_bits(0, 4); // concealment vectors, q_scale_type, intra_vlc_format, alternate_scan
    writer.write_bit(repeat);
    writer.write_bit(progressive); // chroma_420_type: the same
    writer.write_bit(progressive);
    writer.write_bit(false); // composite_display_flag
    for row in 1..=rows {
        writer.write_start_code(row);
        writer.write_bits(1, 5); // quantiser_scale_code: no coefficient follows
        writer.write_bit(false); // extra_bit_slice
        // The first macroblock and the last of a slice are never skipped (6.1.2).
        for skipped in [0, columns.saturating_sub(2)] {
            vlc::write_macroblock_address_increment_after(&mut writer, skipped);
            vlc::write_p_macroblock_type(&mut writer, vlc::PType::McNotCoded, false);
            vlc::write_motion_code(&mut writer, 0);
            vlc::write_motion_code(&mut writer, 0);
        }
    }
    writer.finish()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::{close_start, units};

    #[test]
    fn what_is_no_such_stream_is_left_alone() {
        assert_eq!(close_start(&[], false), None);
        assert_eq!(close_start(&[0, 0, 1], true), None);
        assert_eq!(close_start(&[0xFF; 64], false), None);
        // Headers alone, cut anywhere.
        let headers = [
            0, 0, 1, 0xB3, 0x2D, 0x01, 0xE0, 0x24, 0x13, 0x88, 0x23, 0x80, 0, 0, 1, 0xB5, 0x14,
            0x8A, 0, 1, 0, 0, 0, 0, 1, 0xB8, 0, 8, 0x0B, 0, 0, 0, 1, 0, 0, 0x8F, 0xFF, 0xF8, 0, 0,
            1, 0xB5, 0x8F, 0xFF, 0xF3, 0x41, 0x80, 0, 0, 0, 1, 1, 0x13,
        ];
        for end in 0..=headers.len() {
            assert_eq!(
                close_start(headers.get(..end).unwrap(), false),
                None,
                "{end}"
            );
        }
    }

    #[test]
    fn pictures_are_told_apart_by_their_first_header() {
        let slice = [0, 0, 1, 1, 9, 9, 0, 0, 1, 2, 9];
        let picture = [0, 0, 1, 0, 7];
        let gop = [0, 0, 1, 0xB8, 7];
        let stream = [&gop[..], &picture, &slice, &picture, &slice, &gop, &picture].concat();
        let lengths = |most| -> Vec<usize> {
            let units = units(&stream, most);
            units.iter().map(|unit| unit.len()).collect()
        };
        assert_eq!(lengths(usize::MAX), [21, 16, 10]);
        assert_eq!(lengths(1), [21, 16]);
        assert!(units(&[], 1).is_empty());
    }
}
