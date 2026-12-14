//! SPU decoder.

use std::rc::Rc;

use crate::rle::decode_field;
use crate::{
    Bitmap, DecodedSpu, LineChange, MAX_DCSQS, MAX_HEIGHT, MAX_PIXELS, MAX_SPU_SIZE, MAX_WIDTH,
    SpuError, SpuParams, spu_error,
};

#[derive(Debug, Clone)]
struct DcsqState {
    x1: Option<u16>,
    y1: Option<u16>,
    x2: Option<u16>,
    y2: Option<u16>,
    top: Option<u16>,
    bottom: Option<u16>,
    colors: [u8; 4],
    alpha: [u8; 4],
    changes: Rc<Vec<LineChange>>,
    forced: bool,
    start_delay: Option<u16>,
    stop_delay: Option<u16>,
    /// What the colours were after each control sequence.
    looks: Vec<LookAt>,
}

/// M6.833: the colours of a unit from a time on.
#[derive(Debug, Clone)]
struct LookAt {
    delay: u16,
    colors: [u8; 4],
    alpha: [u8; 4],
    changes: Rc<Vec<LineChange>>,
}

/// M6.943: what a unit's pixel values stand for from a time on ([`decode_looks`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    /// When, in steps of 1024 / 90000 seconds from the unit's time.
    pub delay: u16,
    /// The palette index of each pixel value.
    pub colors: [u8; 4],
    /// The contrast of each pixel value.
    pub alpha: [u8; 4],
    /// The lines in which they stand for others.
    pub changes: Vec<LineChange>,
}

/// M6.943: what a subpicture unit shows one after another, from its start to its stop: its colours and contrasts, which
/// its control sequences may change while it is up (it fades in and out, or its words light up in turn). One for a unit
/// that stays as it is.
///
/// # Errors
///
/// When its control sequences cannot be read.
pub fn decode_looks(data: &[u8]) -> Result<Vec<Look>, SpuError> {
    let total = parse_header(data)?;
    let first = parse_first_dcsq(data, total)?;
    let mut state = DcsqState::new();
    parse_dcsqs(data, total, first, &mut state)?;
    let start = state.start_delay.unwrap_or(0);
    let mut looks: Vec<Look> = Vec::new();
    for look in &state.looks {
        if state.stop_delay.is_some_and(|stop| look.delay >= stop) {
            break;
        }
        // What is set before the unit shows is what it starts with; a time that goes back is now.
        let delay = look
            .delay
            .max(start)
            .max(looks.last().map_or(0, |last| last.delay));
        if looks.last().is_some_and(|last| last.delay == delay) {
            let _ = looks.pop();
        }
        if looks.last().is_some_and(|last| {
            (last.colors, last.alpha) == (look.colors, look.alpha) && last.changes == *look.changes
        }) {
            continue;
        }
        looks.push(Look {
            delay,
            colors: look.colors,
            alpha: look.alpha,
            changes: look.changes.to_vec(),
        });
    }
    Ok(looks)
}

impl DcsqState {
    /// The colours that the unit shows for the longest time between its start and its stop (a later one of two that
    /// it shows as long).
    fn longest_look(&self) -> Option<&LookAt> {
        let end = self.stop_delay.map_or(u32::MAX, u32::from);
        let start = u32::from(self.start_delay.unwrap_or(0));
        let ends = self.looks.iter().skip(1).map(|look| u32::from(look.delay));
        self.looks
            .iter()
            .zip(ends.chain([u32::MAX]))
            .max_by_key(|(look, next)| {
                let from = u32::from(look.delay).max(start);
                (*next).min(end).saturating_sub(from)
            })
            .map(|(look, _)| look)
    }

    fn new() -> Self {
        Self {
            x1: None,
            y1: None,
            x2: None,
            y2: None,
            top: None,
            bottom: None,
            colors: [0, 0, 0, 0],
            alpha: [0, 0, 0, 0],
            changes: Rc::default(),
            forced: false,
            start_delay: None,
            stop_delay: None,
            looks: Vec::new(),
        }
    }
}

/// Decode an SPU byte string.
pub fn decode_spu(data: &[u8]) -> Result<DecodedSpu, SpuError> {
    let total = parse_header(data)?;
    let first = parse_first_dcsq(data, total)?;

    let mut state = DcsqState::new();
    parse_dcsqs(data, total, first, &mut state)?;
    if let Some(look) = state.longest_look().cloned() {
        (state.colors, state.alpha, state.changes) = (look.colors, look.alpha, look.changes);
    }

    let pixels = decode_pixels(data, total, first, &state)?;
    let (x, y, x2, y2) = get_area(&state)?;
    // SET_DAREA coordinates are inclusive.
    let width = x2
        .checked_sub(x)
        .and_then(|v| v.checked_add(1))
        .ok_or_else(|| spu_error("bad width"))?;
    let height = y2
        .checked_sub(y)
        .and_then(|v| v.checked_add(1))
        .ok_or_else(|| spu_error("bad height"))?;
    let params = make_params(&state, x, y);
    let bitmap = Bitmap {
        width,
        height,
        pixels,
    };
    Ok(DecodedSpu {
        bitmap,
        params,
        changes: state.changes.to_vec(),
    })
}

fn parse_header(data: &[u8]) -> Result<usize, SpuError> {
    let total = read_u16(data, data.len(), 0).ok_or_else(|| spu_error("missing header"))?;
    let total = usize::from(total);
    if !(4..=MAX_SPU_SIZE).contains(&total) || total > data.len() {
        return Err(spu_error("bad SPU size"));
    }
    Ok(total)
}

fn parse_first_dcsq(data: &[u8], total: usize) -> Result<usize, SpuError> {
    let first = read_u16(data, total, 2).ok_or_else(|| spu_error("missing first DCSQ offset"))?;
    let first = usize::from(first);
    if first < 4 || first >= total {
        return Err(spu_error("bad first DCSQ offset"));
    }
    Ok(first)
}

fn parse_dcsqs(
    data: &[u8],
    total: usize,
    first: usize,
    state: &mut DcsqState,
) -> Result<(), SpuError> {
    let mut offset = first;
    let mut count = 0usize;

    while count < MAX_DCSQS {
        count = count
            .checked_add(1)
            .ok_or_else(|| spu_error("DCSQ count overflow"))?;
        let (delay, next, cmd_start, limit) = parse_dcsq_header(data, total, offset)?;
        parse_commands(data, limit, cmd_start, delay, state)?;
        state.looks.push(LookAt {
            delay,
            colors: state.colors,
            alpha: state.alpha,
            changes: Rc::clone(&state.changes),
        });
        let next = usize::from(next);
        if next == offset {
            return Ok(());
        }
        offset = next;
    }
    Err(spu_error("too many DCSQs"))
}

fn parse_dcsq_header(
    data: &[u8],
    total: usize,
    offset: usize,
) -> Result<(u16, u16, usize, usize), SpuError> {
    if offset >= total {
        return Err(spu_error("DCSQ offset out of range"));
    }
    let delay = read_u16(data, total, offset).ok_or_else(|| spu_error("missing delay"))?;
    let next_pos = offset
        .checked_add(2)
        .ok_or_else(|| spu_error("offset overflow"))?;
    let next = read_u16(data, total, next_pos).ok_or_else(|| spu_error("missing next offset"))?;
    let cmd_start = offset
        .checked_add(4)
        .ok_or_else(|| spu_error("offset overflow"))?;
    if cmd_start > total {
        return Err(spu_error("DCSQ header out of range"));
    }

    let limit = if usize::from(next) == offset {
        total
    } else {
        let next_usize = usize::from(next);
        if next_usize <= offset || next_usize < cmd_start || next_usize >= total {
            return Err(spu_error("bad next DCSQ offset"));
        }
        next_usize
    };

    Ok((delay, next, cmd_start, limit))
}

fn parse_commands(
    data: &[u8],
    limit: usize,
    mut pos: usize,
    delay: u16,
    state: &mut DcsqState,
) -> Result<(), SpuError> {
    while pos < limit {
        if data.get(pos) == Some(&0xFF) {
            return Ok(()); // CMD_END
        }
        pos = parse_one_command(data, limit, pos, delay, state)?;
    }
    Err(spu_error("missing CMD_END"))
}

fn parse_one_command(
    data: &[u8],
    limit: usize,
    pos: usize,
    delay: u16,
    state: &mut DcsqState,
) -> Result<usize, SpuError> {
    let cmd = *data.get(pos).ok_or_else(|| spu_error("missing command"))?;
    let next = pos
        .checked_add(1)
        .ok_or_else(|| spu_error("command overflow"))?;
    if next > limit {
        return Err(spu_error("command out of range"));
    }

    match cmd {
        0x00..=0x02 => {
            parse_no_arg(cmd, delay, state)?;
            Ok(next)
        }
        0x03 | 0x04 => parse_color_contr(cmd, data, limit, next, state),
        0x05 => parse_area(data, limit, next, state),
        0x06 => parse_dspxa(data, limit, next, state),
        0x07 => parse_changes(data, limit, next, state),
        0xFF => Ok(next),
        _ => Err(spu_error("unknown command")),
    }
}

fn parse_no_arg(cmd: u8, delay: u16, state: &mut DcsqState) -> Result<(), SpuError> {
    if cmd < 0x02 {
        state.start_delay.get_or_insert(delay);
    }
    match cmd {
        0x00 => state.forced = true,
        0x01 => state.forced = false,
        0x02 => state.stop_delay = Some(delay),
        _ => return Err(spu_error("bad no-arg command")),
    }
    Ok(())
}

fn parse_color_contr(
    cmd: u8,
    data: &[u8],
    limit: usize,
    pos: usize,
    state: &mut DcsqState,
) -> Result<usize, SpuError> {
    let val = read_u16(data, limit, pos).ok_or_else(|| spu_error("missing color/contrast args"))?;
    let end = pos
        .checked_add(2)
        .ok_or_else(|| spu_error("color/contrast overflow"))?;

    let e2 = ((val >> 12) & 0xF) as u8;
    let e1 = ((val >> 8) & 0xF) as u8;
    let p = ((val >> 4) & 0xF) as u8;
    let b = (val & 0xF) as u8;
    let values = [b, p, e1, e2];

    if cmd == 0x03 {
        state.colors = values;
    } else {
        state.alpha = values;
    }
    Ok(end)
}

/// M6.833: CHG_COLCON, whose parameters start with their size.
fn parse_changes(
    data: &[u8],
    limit: usize,
    pos: usize,
    state: &mut DcsqState,
) -> Result<usize, SpuError> {
    let size = read_u16(data, limit, pos).ok_or_else(|| spu_error("missing CHG_COLCON size"))?;
    let end = pos
        .checked_add(usize::from(size))
        .filter(|end| size >= 2 && *end <= limit)
        .ok_or_else(|| spu_error("bad CHG_COLCON size"))?;
    let area = data
        .get(pos..end)
        .ok_or_else(|| spu_error("CHG_COLCON args missing"))?;
    state.changes = Rc::new(crate::changes::line_changes(area));
    Ok(end)
}

fn parse_area(
    data: &[u8],
    limit: usize,
    pos: usize,
    state: &mut DcsqState,
) -> Result<usize, SpuError> {
    let (x1, x2, y1, y2, end) = read_area(data, limit, pos)?;
    validate_area(x1, x2, y1, y2)?;
    state.x1 = Some(x1);
    state.x2 = Some(x2);
    state.y1 = Some(y1);
    state.y2 = Some(y2);
    Ok(end)
}

fn read_area(
    data: &[u8],
    limit: usize,
    pos: usize,
) -> Result<(u16, u16, u16, u16, usize), SpuError> {
    let end = pos
        .checked_add(6)
        .ok_or_else(|| spu_error("area overflow"))?;
    if end > limit {
        return Err(spu_error("area args out of range"));
    }
    let b = data
        .get(pos..end)
        .ok_or_else(|| spu_error("area args missing"))?;

    let b0 = *b.first().ok_or_else(|| spu_error("area byte"))?;
    let b1 = *b.get(1).ok_or_else(|| spu_error("area byte"))?;
    let b2 = *b.get(2).ok_or_else(|| spu_error("area byte"))?;
    let b3 = *b.get(3).ok_or_else(|| spu_error("area byte"))?;
    let b4 = *b.get(4).ok_or_else(|| spu_error("area byte"))?;
    let b5 = *b.get(5).ok_or_else(|| spu_error("area byte"))?;

    let x1 = (u16::from(b0) << 4) | u16::from(b1 >> 4);
    let x2 = ((u16::from(b1) & 0xF) << 8) | u16::from(b2);
    let y1 = (u16::from(b3) << 4) | u16::from(b4 >> 4);
    let y2 = ((u16::from(b4) & 0xF) << 8) | u16::from(b5);

    Ok((x1, x2, y1, y2, end))
}

fn validate_area(x1: u16, x2: u16, y1: u16, y2: u16) -> Result<(), SpuError> {
    if x1 > x2 || y1 > y2 {
        return Err(spu_error("inverted area"));
    }
    if x2 >= MAX_WIDTH || y2 >= MAX_HEIGHT {
        return Err(spu_error("area out of range"));
    }
    Ok(())
}

fn parse_dspxa(
    data: &[u8],
    limit: usize,
    pos: usize,
    state: &mut DcsqState,
) -> Result<usize, SpuError> {
    let top = read_u16(data, limit, pos).ok_or_else(|| spu_error("missing top offset"))?;
    let bottom_pos = pos
        .checked_add(2)
        .ok_or_else(|| spu_error("DSPXA overflow"))?;
    let bottom =
        read_u16(data, limit, bottom_pos).ok_or_else(|| spu_error("missing bottom offset"))?;
    let end = bottom_pos
        .checked_add(2)
        .ok_or_else(|| spu_error("DSPXA overflow"))?;

    state.top = Some(top);
    state.bottom = Some(bottom);
    Ok(end)
}

fn decode_pixels(
    data: &[u8],
    total: usize,
    first: usize,
    state: &DcsqState,
) -> Result<Vec<u8>, SpuError> {
    let (x1, y1, x2, y2) = get_area(state)?;
    let width = x2
        .checked_sub(x1)
        .and_then(|v| v.checked_add(1))
        .ok_or_else(|| spu_error("bad width"))?;
    let height = y2
        .checked_sub(y1)
        .and_then(|v| v.checked_add(1))
        .ok_or_else(|| spu_error("bad height"))?;
    let len = bitmap_len(width, height)?;

    let mut pixels = vec![0u8; len];
    let width_usize = usize::from(width);
    let height_usize = usize::from(height);
    let top_count = height_usize.div_ceil(2);
    let bottom_count = height_usize / 2;
    let (top, bottom) = validate_offsets(state, first, bottom_count)?;
    let (top_end, bottom_end) = field_ends(top, bottom, first, bottom_count);

    decode_field(data, top_end, top, 0, top_count, width_usize, &mut pixels)?;
    if bottom_count > 0 {
        decode_field(
            data,
            bottom_end,
            bottom,
            1,
            bottom_count,
            width_usize,
            &mut pixels,
        )?;
    }

    let _ = total;
    Ok(pixels)
}

fn get_area(state: &DcsqState) -> Result<(u16, u16, u16, u16), SpuError> {
    let x1 = state.x1.ok_or_else(|| spu_error("missing SET_DAREA"))?;
    let x2 = state.x2.ok_or_else(|| spu_error("missing SET_DAREA"))?;
    let y1 = state.y1.ok_or_else(|| spu_error("missing SET_DAREA"))?;
    let y2 = state.y2.ok_or_else(|| spu_error("missing SET_DAREA"))?;
    Ok((x1, y1, x2, y2))
}

fn bitmap_len(width: u16, height: u16) -> Result<usize, SpuError> {
    let len = usize::from(width)
        .checked_mul(usize::from(height))
        .ok_or_else(|| spu_error("pixel overflow"))?;
    if len > MAX_PIXELS {
        return Err(spu_error("bitmap too large"));
    }
    Ok(len)
}

fn validate_offsets(
    state: &DcsqState,
    first: usize,
    bottom_count: usize,
) -> Result<(usize, usize), SpuError> {
    let top = usize::from(state.top.ok_or_else(|| spu_error("missing SET_DSPXA"))?);
    let bottom = usize::from(state.bottom.ok_or_else(|| spu_error("missing SET_DSPXA"))?);

    // M6.703: the pixel data lies between the unit's header and its control table; a field that starts in the header
    // would decode the unit's size and the control table's offset as pixels.
    if top < HEADER_SIZE || (bottom_count > 0 && bottom < HEADER_SIZE) {
        return Err(spu_error("field starts in the unit's header"));
    }
    if top >= first {
        return Err(spu_error("top field out of range"));
    }
    if bottom > first {
        return Err(spu_error("bottom field out of range"));
    }
    if bottom_count > 0 && bottom >= first {
        return Err(spu_error("bottom field out of range"));
    }
    Ok((top, bottom))
}

/// The size of a subpicture unit's header: its size and the offset of its control table (2 bytes each).
const HEADER_SIZE: usize = 4;

/// M6.703: where each field's run-length data ends: at the other field's start when that comes after it, else at
/// the control table (`first`). A field without lines (the bottom one of a one-line picture) bounds nothing, and two
/// fields given the same start share the data up to the control table. Without this a top field whose data ran short
/// decoded the bottom field's bytes as its own pixels instead of being refused.
fn field_ends(top: usize, bottom: usize, first: usize, bottom_count: usize) -> (usize, usize) {
    let top_end = if bottom_count > 0 && bottom > top {
        bottom
    } else {
        first
    };
    let bottom_end = if top > bottom { top } else { first };
    (top_end, bottom_end)
}

fn make_params(state: &DcsqState, x: u16, y: u16) -> SpuParams {
    SpuParams {
        x,
        y,
        colors: state.colors,
        alpha: state.alpha,
        forced: state.forced,
        stop_delay: state.stop_delay,
    }
}

fn read_u16(data: &[u8], limit: usize, pos: usize) -> Option<u16> {
    let end = pos.checked_add(2)?;
    if end > limit {
        return None;
    }
    let hi = data.get(pos)?;
    let lo = data.get(pos.checked_add(1)?)?;
    Some((u16::from(*hi) << 8) | u16::from(*lo))
}

#[cfg(test)]
mod tests {
    use crate::{Bitmap, SpuError, SpuParams, decode_spu, encode_spu, spu_error};

    fn valid_spu() -> Result<Vec<u8>, SpuError> {
        let bitmap = Bitmap {
            width: 2,
            height: 2,
            pixels: vec![0, 1, 2, 3],
        };
        let params = SpuParams {
            x: 0,
            y: 0,
            colors: [0, 1, 2, 3],
            alpha: [0, 5, 10, 15],
            forced: false,
            stop_delay: None,
        };
        encode_spu(&bitmap, &params)
    }

    fn u16_at(data: &[u8], pos: usize) -> Result<u16, SpuError> {
        let hi = data.get(pos).ok_or_else(|| spu_error("missing byte"))?;
        let lo = data
            .get(pos.checked_add(1).ok_or_else(|| spu_error("overflow"))?)
            .ok_or_else(|| spu_error("missing byte"))?;
        Ok((u16::from(*hi) << 8) | u16::from(*lo))
    }

    #[test]
    fn truncated_prefixes() -> Result<(), SpuError> {
        let data = valid_spu()?;
        for i in 0..=data.len() {
            if let Some(prefix) = data.get(0..i) {
                if i == data.len() {
                    assert!(decode_spu(prefix).is_ok());
                } else {
                    assert!(decode_spu(prefix).is_err());
                }
            }
        }
        Ok(())
    }

    #[test]
    fn corruptions_do_not_panic() -> Result<(), SpuError> {
        let data = valid_spu()?;
        assert!(!data.is_empty());
        for i in 0..200 {
            let mut corrupted = data.clone();
            if let Some(b) = corrupted.get_mut(i % data.len()) {
                *b ^= 0x5A;
            }
            let _ = decode_spu(&corrupted);
        }
        Ok(())
    }

    #[test]
    fn rejects_unknown_commands() -> Result<(), SpuError> {
        let data = valid_spu()?;
        let first = usize::from(u16_at(&data, 2)?);
        let cmd_pos = first.checked_add(4).ok_or_else(|| spu_error("overflow"))?;

        let mut c1 = data.clone();
        if let Some(b) = c1.get_mut(cmd_pos) {
            *b = 0x07;
        }
        assert!(decode_spu(&c1).is_err());

        let mut c2 = data.clone();
        if let Some(b) = c2.get_mut(cmd_pos) {
            *b = 0x08;
        }
        assert!(decode_spu(&c2).is_err());
        Ok(())
    }

    /// Sets the unit's SET_DSPXA offsets (the first control sequence's, found after SET_DAREA).
    fn with_offsets(data: &[u8], top: u16, bottom: u16) -> Result<Vec<u8>, SpuError> {
        let first = usize::from(u16_at(data, 2)?);
        let at = (first + 4..data.len())
            .find(|&at| data.get(at) == Some(&0x06))
            .ok_or_else(|| spu_error("no SET_DSPXA"))?;
        let mut out = data.to_vec();
        out[at + 1..at + 3].copy_from_slice(&top.to_be_bytes());
        out[at + 3..at + 5].copy_from_slice(&bottom.to_be_bytes());
        Ok(out)
    }

    /// M6.703: a field's data ends where the other field's starts. Here the bottom field is moved into the middle of
    /// the top field's data (a three-line picture: lines 0 and 2 in the top field, line 1 in the bottom): the top field
    /// then has only its first line's byte, and is refused instead of decoding its second line from the bytes after.
    #[test]
    fn a_field_does_not_run_into_the_other_field() -> Result<(), SpuError> {
        let bitmap = Bitmap {
            width: 2,
            height: 3,
            pixels: vec![0, 1, 2, 3, 1, 2],
        };
        let params = SpuParams {
            x: 0,
            y: 0,
            colors: [0, 1, 2, 3],
            alpha: [0, 5, 10, 15],
            forced: false,
            stop_delay: None,
        };
        let data = encode_spu(&bitmap, &params)?;
        assert_eq!(decode_spu(&data)?.bitmap.pixels, bitmap.pixels);
        // Each line of two pixels is one byte: the top field's two lines at 4 and 5, the bottom field's at 6.
        let moved = with_offsets(&data, 4, 5)?;
        assert!(decode_spu(&moved).is_err());
        Ok(())
    }

    /// M6.703: a field that starts inside the unit's header (its size and the control table's offset) is refused.
    #[test]
    fn a_field_in_the_header_is_refused() -> Result<(), SpuError> {
        let data = valid_spu()?;
        for top in 0..4 {
            assert!(
                decode_spu(&with_offsets(&data, top, 5)?).is_err(),
                "top at {top}"
            );
        }
        assert!(
            decode_spu(&with_offsets(&data, 4, 2)?).is_err(),
            "bottom at 2"
        );
        Ok(())
    }

    /// M6.678: the full hostile variants of a subpicture unit decode without a panic or a hang, and a picture never
    /// claims more pixels than its size.
    #[test]
    fn every_hostile_variant_decodes_without_a_panic() -> Result<(), SpuError> {
        let data = valid_spu()?;
        disccraft_test_support::hostile::for_each_variant(&data, 4000, |_, variant| {
            if let Ok(decoded) = decode_spu(variant) {
                assert_eq!(
                    decoded.bitmap.pixels.len(),
                    usize::from(decoded.bitmap.width) * usize::from(decoded.bitmap.height)
                );
            }
        });
        Ok(())
    }
}
