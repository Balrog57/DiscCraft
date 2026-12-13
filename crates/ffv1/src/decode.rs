//! Frames, slices and lines (RFC 9043 §4.4 to §4.9) and the samples in them (§3).

use crate::coder::{BitReader, RangeDecoder, Transitions, VlcState};
use crate::params::{CONTEXT_SIZE, Parameters, TableSet, crc, read_parameters};
use crate::{Error, Layout, Picture};
use rayon::prelude::*;

/// The most pixels of a frame (8192 x 4320): a hostile size asks for no more memory.
const MOST_PIXELS: usize = 8192 * 4320;
/// The most slices of a frame.
const MOST_SLICES: usize = 4096;
/// The most memory the slices' adaptive states may take.
const MOST_STATE_BYTES: usize = 1 << 30;

/// `log2_run` (§3.8.2.2.1).
const LOG2_RUN: [u32; 41] = [
    0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 9, 10, 11, 12, 13,
    14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
];

/// The adaptive states of one context slot (a quantization table set index of a slice: luma, chroma, transparency).
#[derive(Debug, Clone)]
pub(crate) struct SlotState {
    set: usize,
    range: Vec<[u8; CONTEXT_SIZE]>,
    vlc: Vec<VlcState>,
}

impl SlotState {
    fn new(set_index: usize, set: &TableSet) -> Self {
        let range = match &set.initial {
            Some(initial) => initial.clone(),
            None => vec![[128u8; CONTEXT_SIZE]; set.contexts],
        };
        Self {
            set: set_index,
            range,
            vlc: vec![VlcState::default(); set.contexts],
        }
    }
}

/// What a slice keeps from one frame to the next (until a key frame): its slots' states.
#[derive(Debug, Clone, Default)]
pub(crate) struct SliceState {
    slots: Vec<SlotState>,
}

/// Where a slice's symbols come from.
enum Symbols<'a> {
    Range(RangeDecoder<'a>),
    Golomb(BitReader<'a>),
}

/// A slice's place in the frame and how its samples are coded.
struct SliceInfo {
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    sets: Vec<usize>,
    picture_structure: u32,
    sar: (u32, u32),
}

/// The frame's planes being filled: one buffer of `u16` samples per plane, each `widths[p]` wide.
struct Planes {
    data: Vec<Vec<u16>>,
    widths: Vec<usize>,
}

/// A plane's part within a slice: its place in the plane, its width, and its samples row after row.
struct Part {
    x: usize,
    y: usize,
    width: usize,
    samples: Vec<u16>,
}

/// Decodes `frame` with `parameters` (from a configuration record, or `None` for versions 0 and 1, whose key frames
/// carry them: the last ones are kept in `kept`), carrying `slices`' states over from the frame before unless it is
/// a key frame.
pub(crate) fn decode_frame(
    frame: &[u8],
    (width, height): (usize, usize),
    record: Option<&Parameters>,
    kept: &mut Option<Parameters>,
    slices: &mut Vec<SliceState>,
) -> Result<Picture, Error> {
    if frame.is_empty() {
        return Err(Error::Corrupt("an empty frame"));
    }
    let mut first = RangeDecoder::new(frame);
    let mut key_state = 128u8;
    let tables_for_key = record.map_or_else(Transitions::default_tables, |record| {
        record.transitions.clone()
    });
    let keyframe = first.bit(&mut key_state, &tables_for_key);
    let parameters = match record {
        Some(record) => record.clone(),
        None => {
            if keyframe {
                let read = read_parameters(&mut first)?;
                if read.version >= 3 {
                    return Err(Error::Corrupt("version 3 parameters in a frame"));
                }
                *kept = Some(read);
            }
            kept.clone()
                .ok_or(Error::Corrupt("a frame before any key frame"))?
        }
    };
    if keyframe {
        slices.clear();
    }
    let mut planes = new_planes(&parameters, width, height)?;
    let mut structure = 0;
    let mut sar = (0, 0);
    if parameters.version >= 3 {
        let bounds = slice_bounds(frame, parameters.slice_crc)?;
        // Each slice keeps a range coder's 32 states and a Golomb-Rice state for every context of its sets.
        let contexts = parameters
            .sets
            .iter()
            .map(|set| set.contexts)
            .max()
            .unwrap_or(0);
        let per_slice = contexts
            .saturating_mul(parameters.index_count())
            .saturating_mul(CONTEXT_SIZE + 16);
        if bounds.len().saturating_mul(per_slice) > MOST_STATE_BYTES {
            return Err(Error::Unsupported(
                "so many slices and contexts".to_string(),
            ));
        }
        if !keyframe && slices.len() != bounds.len() {
            return Err(Error::Corrupt(
                "a frame whose slices differ from the key frame's",
            ));
        }
        if slices.len() < bounds.len() {
            slices.resize_with(bounds.len(), SliceState::default);
        }
        // The slices' headers, then their samples side by side (M12.74): each slice has its own coder and its own
        // states (§4.5), and fills its own part of the picture.
        let mut headed = Vec::with_capacity(bounds.len());
        let mut covered = 0usize;
        for (index, (start, size)) in bounds.into_iter().enumerate() {
            let bytes = frame
                .get(start..start + size)
                .ok_or(Error::Corrupt("a slice past the frame"))?;
            let mut coder = RangeDecoder::new(bytes);
            if index == 0 {
                let mut state = 128u8;
                let _keyframe = coder.bit(&mut state, &parameters.transitions);
            }
            let info = slice_header(&mut coder, &parameters, (width, height))?;
            if index == 0 {
                structure = info.picture_structure;
                sar = info.sar;
            }
            // Every slice takes memory of its size: they do not lie over one another (§4.6).
            covered = covered.saturating_add(info.width.saturating_mul(info.height));
            if covered > width.saturating_mul(height) {
                return Err(Error::Corrupt("slices over one another"));
            }
            headed.push((info, symbols_after_header(coder, bytes, &parameters)));
        }
        let parts = headed
            .into_par_iter()
            .zip(slices.par_iter_mut())
            .map(|((info, symbols), state)| decode_slice(symbols, &parameters, &info, state))
            .collect::<Result<Vec<_>, _>>()?;
        place(&parts, &mut planes);
    } else {
        let info = SliceInfo {
            x: 0,
            y: 0,
            width,
            height,
            sets: vec![0; parameters.index_count()],
            picture_structure: 0,
            sar: (0, 0),
        };
        if slices.is_empty() {
            slices.push(SliceState::default());
        }
        let state = slices.get_mut(0).ok_or(Error::Corrupt("a slice state"))?;
        let symbols = symbols_after_header(first, frame, &parameters);
        place(
            &[decode_slice(symbols, &parameters, &info, state)?],
            &mut planes,
        );
    }
    Ok(finish(planes, &parameters, (width, height), structure, sar))
}

/// The coder of a slice's samples after its range-coded head: the same range decoder, or (Golomb-Rice) bits from
/// where the range-coded part ends, found by reading its closing symbol of state 129 (§3.8.1.1.1, sentinel mode).
fn symbols_after_header<'a>(
    mut coder: RangeDecoder<'a>,
    bytes: &'a [u8],
    parameters: &Parameters,
) -> Symbols<'a> {
    if parameters.coder != 0 {
        return Symbols::Range(coder);
    }
    let mut sentinel = 129u8;
    let _ = coder.bit(&mut sentinel, &parameters.transitions);
    let start = coder.bytes_read().saturating_sub(1);
    Symbols::Golomb(BitReader::new(bytes.get(start..).unwrap_or_default()))
}

/// Each slice's start and size, from the footers at the ends of the slices (§4.9), read from the frame's end.
fn slice_bounds(frame: &[u8], with_crc: bool) -> Result<Vec<(usize, usize)>, Error> {
    let footer = 3 + if with_crc { 5 } else { 0 };
    let mut bounds = Vec::new();
    let mut end = frame.len();
    while end > 0 {
        if bounds.len() >= MOST_SLICES || end < footer {
            return Err(Error::Corrupt("a slice footer past the frame's start"));
        }
        let at = end - footer;
        let size_bytes = frame
            .get(at..at + 3)
            .ok_or(Error::Corrupt("a slice footer"))?;
        let size = (usize::from(size_bytes[0]) << 16)
            | (usize::from(size_bytes[1]) << 8)
            | usize::from(size_bytes[2]);
        let start = at
            .checked_sub(size)
            .ok_or(Error::Corrupt("a slice larger than its frame"))?;
        if with_crc {
            let whole = frame.get(start..end).ok_or(Error::Corrupt("a slice"))?;
            if crc(whole) != 0 {
                return Err(Error::Corrupt("a slice's CRC does not match"));
            }
        }
        bounds.push((start, size));
        if size == 0 && start == end {
            return Err(Error::Corrupt("an empty slice"));
        }
        end = start;
    }
    bounds.reverse();
    Ok(bounds)
}

/// A slice's header (§4.6), with its own states.
fn slice_header(
    coder: &mut RangeDecoder<'_>,
    parameters: &Parameters,
    (width, height): (usize, usize),
) -> Result<SliceInfo, Error> {
    let mut state = [128u8; CONTEXT_SIZE];
    let tables = &parameters.transitions;
    let mut unsigned = |coder: &mut RangeDecoder<'_>| -> Result<usize, Error> {
        let value = coder.symbol(&mut state, false, tables)?;
        usize::try_from(value).map_err(|_| Error::Corrupt("a negative slice header field"))
    };
    let slice_x = unsigned(coder)?;
    let slice_y = unsigned(coder)?;
    let slice_width = unsigned(coder)?.saturating_add(1);
    let slice_height = unsigned(coder)?.saturating_add(1);
    let (h, v) = (parameters.h_slices as usize, parameters.v_slices as usize);
    if slice_x.saturating_add(slice_width) > h || slice_y.saturating_add(slice_height) > v {
        return Err(Error::Corrupt("a slice outside the slice raster"));
    }
    let mut sets = Vec::with_capacity(parameters.index_count());
    for _ in 0..parameters.index_count() {
        let set = unsigned(coder)?;
        if set >= parameters.sets.len() {
            return Err(Error::Corrupt("a quantization table set past the stream's"));
        }
        sets.push(set);
    }
    let picture_structure = u32::try_from(unsigned(coder)?).unwrap_or(0);
    let sar_num = u32::try_from(unsigned(coder)?).unwrap_or(0);
    let sar_den = u32::try_from(unsigned(coder)?).unwrap_or(0);
    let x = slice_x * width / h;
    let y = slice_y * height / v;
    Ok(SliceInfo {
        x,
        y,
        width: (slice_x + slice_width) * width / h - x,
        height: (slice_y + slice_height) * height / v - y,
        sets,
        picture_structure,
        sar: if sar_num == 0 || sar_den == 0 {
            (0, 0)
        } else {
            (sar_num, sar_den)
        },
    })
}

/// The frame's planes, empty: Y (or G, B, R through the transform), the chroma planes, the transparency plane.
fn new_planes(parameters: &Parameters, width: usize, height: usize) -> Result<Planes, Error> {
    if width == 0 || height == 0 || width.saturating_mul(height) > MOST_PIXELS {
        return Err(Error::Unsupported(format!("a {width} x {height} frame")));
    }
    let chroma = (
        width.div_ceil(1 << parameters.h_shift),
        height.div_ceil(1 << parameters.v_shift),
    );
    let mut sizes = vec![(width, height)];
    if parameters.chroma_planes {
        if parameters.colorspace == 1 {
            sizes.push((width, height));
            sizes.push((width, height));
        } else {
            sizes.push(chroma);
            sizes.push(chroma);
        }
    }
    if parameters.extra_plane {
        sizes.push((width, height));
    }
    Ok(Planes {
        data: sizes.iter().map(|&(w, h)| vec![0u16; w * h]).collect(),
        widths: sizes.iter().map(|&(w, _)| w).collect(),
    })
}

/// The context slot of plane `p` (§3.6): luma 0, chroma 1, transparency 2 (or 1 without chroma, after version 3).
fn slot_of(plane: usize, parameters: &Parameters) -> usize {
    match plane {
        0 => 0,
        1 | 2 if parameters.chroma_planes => 1,
        _ => usize::from(parameters.version <= 3 || parameters.chroma_planes) + 1,
    }
}

/// Copies the slices' parts (those of each slice in the planes' order) into `planes`.
fn place(slices: &[Vec<Part>], planes: &mut Planes) {
    let frame = planes.data.par_iter_mut().zip(&planes.widths).enumerate();
    frame.for_each(|(p, (plane, &width))| {
        for part in slices.iter().filter_map(|slice| slice.get(p)) {
            let columns = part.width.min(width.saturating_sub(part.x));
            if columns == 0 || width == 0 {
                continue;
            }
            let rows = plane.chunks_mut(width).skip(part.y);
            for (row, samples) in rows.zip(part.samples.chunks(part.width)) {
                if let (Some(row), Some(samples)) = (
                    row.get_mut(part.x..part.x + columns),
                    samples.get(..columns),
                ) {
                    row.copy_from_slice(samples);
                }
            }
        }
    });
}

/// Decodes one slice's samples: each plane's part of them.
fn decode_slice(
    mut symbols: Symbols<'_>,
    parameters: &Parameters,
    info: &SliceInfo,
    state: &mut SliceState,
) -> Result<Vec<Part>, Error> {
    // States made for the slice's table sets when it starts afresh (a key frame), or when they do not fit.
    let fits = state.slots.len() == info.sets.len()
        && state
            .slots
            .iter()
            .zip(&info.sets)
            .all(|(slot, &set)| slot.set == set);
    if !fits {
        state.slots = info
            .sets
            .iter()
            .map(|&set| {
                parameters
                    .sets
                    .get(set)
                    .map(|table| SlotState::new(set, table))
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(Error::Corrupt("a quantization table set"))?;
    }
    let plane_count =
        1 + 2 * usize::from(parameters.chroma_planes) + usize::from(parameters.extra_plane);
    let rct = parameters.colorspace == 1;
    let bits = if rct {
        parameters.bits + 1
    } else {
        parameters.bits
    };
    let exception16 = !rct && parameters.bits == 16 && parameters.coder != 0;
    let mut parts: Vec<Part> = (0..plane_count)
        .map(|p| {
            let chroma = !rct && parameters.chroma_planes && (p == 1 || p == 2);
            let (h, v) = if chroma {
                (parameters.h_shift, parameters.v_shift)
            } else {
                (0, 0)
            };
            let (width, height) = (info.width.div_ceil(1 << h), info.height.div_ceil(1 << v));
            Part {
                x: info.x >> h,
                y: info.y >> v,
                width,
                samples: vec![0; width.saturating_mul(height)],
            }
        })
        .collect();
    let mut rows: Vec<Rows> = parts.iter().map(|part| Rows::new(part.width)).collect();
    let mut run_index = vec![0usize; plane_count];
    let mut line =
        |p: usize, symbols: &mut Symbols<'_>, rows: &mut [Rows], run_index: &mut [usize]| {
            let slot_index = slot_of(p, parameters);
            let slot = state
                .slots
                .get_mut(slot_index)
                .ok_or(Error::Corrupt("a context slot"))?;
            let set = parameters
                .sets
                .get(slot.set)
                .ok_or(Error::Corrupt("a quantization table set"))?;
            let plane_rows = rows.get_mut(p).ok_or(Error::Corrupt("a plane"))?;
            // The run index (§3.8.2.2.1) is each plane's, but one for all the planes of an RGB slice, whose lines take
            // turns (found against streams ffmpeg made: the RFC does not say).
            let run = run_index
                .get_mut(if rct { 0 } else { p })
                .ok_or(Error::Corrupt("a plane"))?;
            decode_line(
                symbols,
                slot,
                set,
                plane_rows,
                Line { bits, exception16 },
                run,
                &parameters.transitions,
            )
        };
    if rct {
        for y in 0..info.height {
            for p in 0..plane_count {
                line(p, &mut symbols, &mut rows, &mut run_index)?;
            }
            store_rct_row(&rows, parameters, y, &mut parts);
        }
    } else {
        for (p, part) in parts.iter_mut().enumerate() {
            if part.width == 0 {
                continue;
            }
            for out in part.samples.chunks_mut(part.width) {
                line(p, &mut symbols, &mut rows, &mut run_index)?;
                let decoded = rows.get(p).map(Rows::line).unwrap_or_default();
                for (out, sample) in out.iter_mut().zip(decoded) {
                    *out = u16::try_from(*sample).unwrap_or(0);
                }
            }
        }
    }
    if let Symbols::Golomb(reader) = &symbols
        && reader.exhausted()
    {
        return Err(Error::Corrupt("a slice shorter than its samples"));
    }
    Ok(parts)
}

/// How many samples of border a line has before its first: the two before it.
const BORDER: usize = 2;

/// The two lines before the one being decoded, and that one, of a plane within a slice, with the slice's border (§3.1)
/// about each: [`BORDER`] samples before it and one after. Above the slice the samples are 0; the one left of a line is the
/// first of the line above it, the one before that 0; the one right of it repeats the last.
struct Rows {
    current: Vec<i32>,
    above: Vec<i32>,
    above2: Vec<i32>,
    width: usize,
}

impl Rows {
    fn new(width: usize) -> Self {
        let line = vec![0; width + BORDER + 1];
        Self {
            current: line.clone(),
            above: line.clone(),
            above2: line,
            width,
        }
    }

    /// The line decoded last.
    fn line(&self) -> &[i32] {
        self.current
            .get(BORDER..BORDER + self.width)
            .unwrap_or_default()
    }
}

/// What a line's samples are.
#[derive(Clone, Copy)]
struct Line {
    bits: u32,
    exception16: bool,
}

/// Decodes one line of a plane (§4.8) into `rows.current`, the line before it moving up.
fn decode_line(
    symbols: &mut Symbols<'_>,
    slot: &mut SlotState,
    set: &TableSet,
    rows: &mut Rows,
    line: Line,
    run_index: &mut usize,
    tables: &Transitions,
) -> Result<(), Error> {
    let width = rows.width;
    match symbols {
        Symbols::Range(coder) => {
            let states = &mut slot.range;
            rows.decode(set, line, |_, context| {
                let states = states.get_mut(context).ok_or(Error::Corrupt("a context"))?;
                coder.symbol(states, true, tables)
            })
        }
        Symbols::Golomb(reader) => {
            let mut run = Run::default();
            let states = &mut slot.vlc;
            rows.decode(set, line, |x, context| {
                let state = states.get_mut(context).ok_or(Error::Corrupt("a context"))?;
                if context == 0 && run.mode == 0 {
                    run.mode = 1;
                }
                if run.mode == 0 {
                    return Ok(state.symbol(reader, line.bits));
                }
                if run.in_run(reader, run_index, width - x) {
                    return Ok(0);
                }
                let level = state.symbol(reader, line.bits);
                Ok(if level >= 0 { level + 1 } else { level })
            })
        }
    }
}

/// Golomb-Rice's run mode within a line (§3.8.2.2).
#[derive(Default)]
struct Run {
    /// 0 none, 1 a run whose length is read piece by piece, 2 its last piece.
    mode: u8,
    /// How many samples of the piece are left.
    count: i64,
}

impl Run {
    /// Whether the next sample, `left` before the line's end with it, is as foretold (a difference of 0); the run ends
    /// when it is not.
    fn in_run(&mut self, reader: &mut BitReader<'_>, run_index: &mut usize, left: usize) -> bool {
        let log2 = LOG2_RUN.get(*run_index).copied().unwrap_or(24);
        if self.count == 0 && self.mode == 1 {
            if reader.bits(1) == 1 {
                self.count = 1i64 << log2;
                if usize::try_from(self.count).is_ok_and(|count| count <= left) {
                    *run_index = (*run_index + 1).min(LOG2_RUN.len() - 1);
                }
            } else {
                self.count = i64::from(reader.bits(log2));
                *run_index = run_index.saturating_sub(1);
                self.mode = 2;
            }
        }
        self.count -= 1;
        if self.count >= 0 {
            return true;
        }
        *self = Self::default();
        false
    }
}

impl Rows {
    /// Decodes the next line: `difference` gives each sample's from the one foretold, given its place in the line and its
    /// context (not negative; the sign is taken back here).
    #[inline(always)]
    fn decode(
        &mut self,
        set: &TableSet,
        line: Line,
        mut difference: impl FnMut(usize, usize) -> Result<i32, Error>,
    ) -> Result<(), Error> {
        std::mem::swap(&mut self.above2, &mut self.above);
        std::mem::swap(&mut self.above, &mut self.current);
        let mask = if line.bits >= 32 {
            -1i32
        } else {
            (1i32 << line.bits) - 1
        };
        let [q0, q1, q2, q3, q4] = &set.tables;
        let quantized = |table: &[i32; 256], value: i32| table[(value & 0xFF) as usize];
        // The line's own border: the sample left of it.
        let mut left = self.above.get(BORDER).copied().unwrap_or(0);
        let mut left2 = 0;
        if let Some(border) = self.current.get_mut(BORDER - 1) {
            *border = left;
        }
        let end = BORDER + self.width;
        let out = self.current.get_mut(BORDER..end).unwrap_or_default();
        let above = self.above.get(BORDER - 1..).unwrap_or_default().windows(3);
        let above2 = self.above2.get(BORDER..end).unwrap_or_default();
        for (x, ((out, around), top2)) in out.iter_mut().zip(above).zip(above2).enumerate() {
            let &[top_left, top, top_right] = around else {
                break;
            };
            let context = quantized(q0, left - top_left)
                + quantized(q1, top_left - top)
                + quantized(q2, top - top_right)
                + quantized(q3, left2 - left)
                + quantized(q4, top2 - top);
            let index = context.unsigned_abs() as usize;
            if index >= set.contexts {
                return Err(Error::Corrupt("a context past the table set's"));
            }
            let difference = difference(x, index)?;
            let difference = if context < 0 { -difference } else { difference };
            let foretold = if line.exception16 {
                let signed = |v: i32| if v >= 32768 { v - 65536 } else { v };
                let (l, t) = (signed(left), signed(top));
                median(l, t, l + t - signed(top_left))
            } else {
                median(left, top, left + top - top_left)
            };
            let sample = foretold.wrapping_add(difference) & mask;
            *out = sample;
            (left2, left) = (left, sample);
        }
        if let Some(border) = self.current.get_mut(end) {
            *border = left;
        }
        Ok(())
    }
}

fn median(a: i32, b: i32, c: i32) -> i32 {
    a.max(b).min(a.min(b).max(c))
}

/// Line `y` of an RGB slice through the reversible transform (§3.7.2): the planes back to G, B, R (and transparency).
fn store_rct_row(rows: &[Rows], parameters: &Parameters, y: usize, parts: &mut [Part]) {
    let [green, blue, red, alpha @ ..] = parts else {
        return;
    };
    let [luma, cb, cr, others @ ..] = rows else {
        return;
    };
    let offset = 1i32 << parameters.bits;
    let swapped = (9..=15).contains(&parameters.bits) && !parameters.extra_plane;
    // Planes 0, 1, 2 hold G, B, R (or, in the exception, B, G, R) once transformed back.
    let (first, second) = if swapped {
        (blue, green)
    } else {
        (green, blue)
    };
    let sample = |value: i32| value.clamp(0, 65_535) as u16;
    let pixels = first
        .row_mut(y)
        .iter_mut()
        .zip(second.row_mut(y))
        .zip(red.row_mut(y));
    let coded = luma.line().iter().zip(cb.line()).zip(cr.line());
    for (((first, second), red), ((luma, cb), cr)) in pixels.zip(coded) {
        let (b_diff, r_diff) = (cb - offset, cr - offset);
        let base = luma - ((b_diff + r_diff) >> 2);
        *first = sample(base);
        *second = sample(b_diff + base);
        *red = sample(r_diff + base);
    }
    if let (Some(alpha), Some(coded)) = (alpha.first_mut(), others.first()) {
        for (out, value) in alpha.row_mut(y).iter_mut().zip(coded.line()) {
            *out = sample(*value);
        }
    }
}

impl Part {
    /// Row `y` of it.
    fn row_mut(&mut self, y: usize) -> &mut [u16] {
        let start = y.saturating_mul(self.width);
        self.samples
            .get_mut(start..start.saturating_add(self.width))
            .unwrap_or_default()
    }
}

/// The decoded planes as a picture.
fn finish(
    planes: Planes,
    parameters: &Parameters,
    (width, height): (usize, usize),
    picture_structure: u32,
    sar: (u32, u32),
) -> Picture {
    let layout = if parameters.colorspace == 1 {
        Layout::Gbr
    } else if parameters.chroma_planes {
        Layout::Yuv {
            h_shift: parameters.h_shift,
            v_shift: parameters.v_shift,
        }
    } else {
        Layout::Gray
    };
    Picture {
        width: u32::try_from(width).unwrap_or(0),
        height: u32::try_from(height).unwrap_or(0),
        bits: parameters.bits,
        layout,
        alpha: parameters.extra_plane,
        planes: planes.data,
        picture_structure,
        sample_aspect: (sar.0 != 0).then_some(sar),
    }
}
