//! PGS segment builders.

use std::cmp::min;

use crate::PgsError;

const PDS_TYPE: u8 = 0x14;
pub(crate) const ODS_TYPE: u8 = 0x15;
pub(crate) const PCS_TYPE: u8 = 0x16;
pub(crate) const WDS_TYPE: u8 = 0x17;
pub(crate) const END_TYPE: u8 = 0x80;

/// The longest segment body made: a segment goes in a PES packet of its own with PTS and DTS, so its body is at most
/// 65535 (PES_packet_length) - 3 (PES header flags) - 10 (PTS and DTS) - 3 (segment header) bytes. Encore CS6 splits
/// its objects at the same size (2026-11-21); at the segment's own limit of 65535, the PES packet did not fit.
pub(crate) const MAX_SEGMENT_BODY: usize = 65519;
const MAX_U24: u32 = 0xFF_FFFF;
/// An object segment's own fields before its data: object id (2), version (1), sequence flags (1) and the object
/// data length (3).
const OBJECT_HEADER_LEN: usize = 7;
/// A segment sequence's first and last fragments (both on a segment that is the whole sequence).
const FIRST_IN_SEQUENCE: u8 = 0x80;
const LAST_IN_SEQUENCE: u8 = 0x40;

fn err(message: &str) -> PgsError {
    PgsError(message.to_string())
}

fn build_segment(segment_type: u8, body: Vec<u8>) -> Result<Vec<u8>, PgsError> {
    let length = u16::try_from(body.len()).map_err(|_| err("segment body too large"))?;

    let mut out = Vec::with_capacity(3 + usize::from(length));
    out.push(segment_type);
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

fn push_u24(out: &mut Vec<u8>, value: u32) {
    let bytes = value.to_be_bytes();
    out.extend(bytes.iter().skip(1).copied());
}

fn push_object_header(body: &mut Vec<u8>, object_id: u16, version: u8, flags: u8, data_len: u32) {
    body.extend_from_slice(&object_id.to_be_bytes());
    body.push(version);
    body.push(flags);
    push_u24(body, data_len);
}

/// A palette entry in YCrCb with alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaletteEntry {
    /// Palette entry id.
    pub id: u8,
    /// Luma component.
    pub y: u8,
    /// Chroma red component.
    pub cr: u8,
    /// Chroma blue component.
    pub cb: u8,
    /// Alpha component.
    pub alpha: u8,
}

/// The most lines of a standard-definition frame: the colours of a frame with more are BT.709's.
const SD_LINES: u16 = 576;

/// The straight RGBA colour as the palette entry `id` of a frame of `frame_height` lines (video range). M6.818: in
/// BT.709 for an HD frame, as the video under it, and in BT.601 for a standard-definition one; every frame had BT.601's,
/// which a player showed with the colours moved (a full red as 255, 24, 0).
pub fn rgba_to_entry(id: u8, [r, g, b, alpha]: [u8; 4], frame_height: u16) -> PaletteEntry {
    let (r, g, b) = (f64::from(r), f64::from(g), f64::from(b));
    let (kr, kb) = luma_weights(frame_height);
    let luma = kr * r + (1.0 - kr - kb) * g + kb * b;
    // `as` after clamping to the range.
    let byte = |value: f64, most: f64| value.round().clamp(16.0, most) as u8;
    PaletteEntry {
        id,
        y: byte(16.0 + luma * 219.0 / 255.0, 235.0),
        cr: byte(
            128.0 + (r - luma) / (2.0 * (1.0 - kr)) * 224.0 / 255.0,
            240.0,
        ),
        cb: byte(
            128.0 + (b - luma) / (2.0 * (1.0 - kb)) * 224.0 / 255.0,
            240.0,
        ),
        alpha,
    }
}

/// The straight RGBA colour of the palette entry `entry` of a frame of `frame_height` lines (the way back from
/// [`rgba_to_entry`], to a step of each channel or two).
#[must_use]
pub fn entry_to_rgba(entry: &PaletteEntry, frame_height: u16) -> [u8; 4] {
    let (kr, kb) = luma_weights(frame_height);
    let luma = (f64::from(entry.y) - 16.0) * 255.0 / 219.0;
    let chroma = |value: u8| (f64::from(value) - 128.0) * 255.0 / 224.0;
    let r = luma + 2.0 * (1.0 - kr) * chroma(entry.cr);
    let b = luma + 2.0 * (1.0 - kb) * chroma(entry.cb);
    let g = (luma - kr * r - kb * b) / (1.0 - kr - kb);
    // `as` after clamping to the range.
    let byte = |value: f64| value.round().clamp(0.0, 255.0) as u8;
    [byte(r), byte(g), byte(b), entry.alpha]
}

/// What red and blue weigh in the brightness of a frame of `frame_height` lines: BT.709's for HD, else BT.601's.
fn luma_weights(frame_height: u16) -> (f64, f64) {
    if frame_height > SD_LINES {
        (0.2126, 0.0722)
    } else {
        (0.299, 0.114)
    }
}

/// Build a palette definition segment (PDS).
pub fn pds(palette_id: u8, version: u8, entries: &[PaletteEntry]) -> Result<Vec<u8>, PgsError> {
    let mut body = Vec::new();
    body.push(palette_id);
    body.push(version);

    for entry in entries {
        body.push(entry.id);
        body.push(entry.y);
        body.push(entry.cr);
        body.push(entry.cb);
        body.push(entry.alpha);
    }

    build_segment(PDS_TYPE, body)
}

fn ods_single(
    object_id: u16,
    version: u8,
    width: u16,
    height: u16,
    rle: &[u8],
    data_len: u32,
) -> Result<Vec<Vec<u8>>, PgsError> {
    let mut body = Vec::new();
    push_object_header(&mut body, object_id, version, 0xC0, data_len);
    body.extend_from_slice(&width.to_be_bytes());
    body.extend_from_slice(&height.to_be_bytes());
    body.extend_from_slice(rle);

    Ok(vec![build_segment(ODS_TYPE, body)?])
}

fn ods_split(
    object_id: u16,
    version: u8,
    width: u16,
    height: u16,
    rle: &[u8],
    data_len: u32,
) -> Result<Vec<Vec<u8>>, PgsError> {
    let first_header_len = 11usize;
    let max_first_rle = MAX_SEGMENT_BODY
        .checked_sub(first_header_len)
        .ok_or_else(|| err("invalid first ODS header"))?;

    let first_len = min(rle.len(), max_first_rle);
    let (first, rest) = rle.split_at(first_len);

    if rest.is_empty() {
        return Err(err("object data split produced no continuation"));
    }

    let mut segments = Vec::new();

    let mut body = Vec::new();
    // The sequence descriptor: first_in_sequence is 0x80 and last_in_sequence 0x40 (as in the ICS, and as
    // Encore CS6 writes its split objects). They were the other way round until M10.36.
    push_object_header(&mut body, object_id, version, FIRST_IN_SEQUENCE, data_len);
    body.extend_from_slice(&width.to_be_bytes());
    body.extend_from_slice(&height.to_be_bytes());
    body.extend_from_slice(first);
    segments.push(build_segment(ODS_TYPE, body)?);

    let mut remaining = rest;
    let continuation_header_len = 4usize;
    let max_part = MAX_SEGMENT_BODY
        .checked_sub(continuation_header_len)
        .ok_or_else(|| err("invalid continuation ODS header"))?;

    while !remaining.is_empty() {
        let part_len = min(remaining.len(), max_part);
        let (part, next) = remaining.split_at(part_len);
        let flags = if next.is_empty() {
            LAST_IN_SEQUENCE
        } else {
            0x00
        };

        let mut body = Vec::new();
        body.extend_from_slice(&object_id.to_be_bytes());
        body.push(version);
        body.push(flags);
        body.extend_from_slice(part);

        segments.push(build_segment(ODS_TYPE, body)?);
        remaining = next;
    }

    Ok(segments)
}

/// Build one or more object definition segments (ODS).
pub fn ods(
    object_id: u16,
    version: u8,
    width: u16,
    height: u16,
    rle: &[u8],
) -> Result<Vec<Vec<u8>>, PgsError> {
    let data_len = 4usize
        .checked_add(rle.len())
        .ok_or_else(|| err("object data length overflow"))?;
    let data_len_u32 = u32::try_from(data_len).map_err(|_| err("object data length too large"))?;

    if data_len_u32 > MAX_U24 {
        return Err(err("object data length exceeds 24 bits"));
    }

    // The segment's body is the object's id, version, sequence flag and data length (7 bytes), then its data
    // (width, height and run lengths): the data alone fitting is not enough. Until M6.588 an object of 65,509 to
    // 65,515 run-length bytes made one segment of up to 65,526 bytes, past the PES packet.
    let single_body = data_len
        .checked_add(OBJECT_HEADER_LEN)
        .ok_or_else(|| err("object data length overflow"))?;
    if single_body <= MAX_SEGMENT_BODY {
        return ods_single(object_id, version, width, height, rle, data_len_u32);
    }

    ods_split(object_id, version, width, height, rle, data_len_u32)
}

/// Build an end segment (END).
pub fn end() -> Vec<u8> {
    vec![END_TYPE, 0x00, 0x00]
}

/// A presentation window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    /// Window id.
    pub id: u8,
    /// X coordinate.
    pub x: u16,
    /// Y coordinate.
    pub y: u16,
    /// Window width.
    pub width: u16,
    /// Window height.
    pub height: u16,
}

/// Build a window definition segment (WDS).
pub fn wds(windows: &[Window]) -> Result<Vec<u8>, PgsError> {
    let count = u8::try_from(windows.len()).map_err(|_| err("too many windows"))?;

    let mut body = Vec::new();
    body.push(count);

    for window in windows {
        body.push(window.id);
        body.extend_from_slice(&window.x.to_be_bytes());
        body.extend_from_slice(&window.y.to_be_bytes());
        body.extend_from_slice(&window.width.to_be_bytes());
        body.extend_from_slice(&window.height.to_be_bytes());
    }

    build_segment(WDS_TYPE, body)
}

/// A composition object reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompositionObject {
    /// Object id.
    pub object_id: u16,
    /// Window id.
    pub window_id: u8,
    /// X coordinate.
    pub x: u16,
    /// Y coordinate.
    pub y: u16,
    /// M6.551: shown even while the stream is not (the forced_on_flag: a player with subtitles off still shows it
    /// from the selected stream).
    pub forced: bool,
}

/// The composition object flag of [`CompositionObject::forced`] (forced_on_flag; 0x80 is object_cropped_flag).
const FORCED_ON: u8 = 0x40;

/// The composition flag of [`Composition::palette_update`].
const PALETTE_UPDATE: u8 = 0x80;

/// A presentation composition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Composition {
    /// Presentation width.
    pub width: u16,
    /// Presentation height.
    pub height: u16,
    /// Composition number.
    pub number: u16,
    /// Composition state.
    pub state: u8,
    /// M6.943: only the palette changes (palette_update_flag): what is on the screen stays, in its new colours.
    pub palette_update: bool,
    /// Palette id.
    pub palette_id: u8,
    /// Composition objects.
    pub objects: Vec<CompositionObject>,
}

/// M6.884: has the segment `data`, when it is a composition, name the frame rate code `code` (4 bits) of the video it lies
/// on ([`pcs`] names 23.976 pictures a second).
pub fn name_frame_rate(data: &mut [u8], code: u8) {
    if data.first() == Some(&PCS_TYPE)
        && let Some(rate) = data.get_mut(7)
    {
        *rate = (code & 0x0F) << 4;
    }
}

/// M6.941: counts the compositions of `segments` from 0, in their order: a player takes one that has the number of the one
/// before it for the same and may leave it out, and the sets of a disc's own subtitles come with the numbers they had there
/// (two files joined on a timeline each count from 0). An acquisition point that repeats what is shown keeps its number.
pub fn number_compositions<'a>(segments: impl IntoIterator<Item = &'a mut Vec<u8>>) {
    /// The state of a set that brings again what is shown, for a player that starts there.
    const ACQUISITION_POINT: u8 = 0x40;
    let mut last: Option<([u8; 2], u16)> = None;
    for data in segments {
        if data.first() != Some(&PCS_TYPE) {
            continue;
        }
        let state = data.get(10).copied().unwrap_or(0);
        let Some(number) = data.get_mut(8..).and_then(|at| at.first_chunk_mut::<2>()) else {
            continue;
        };
        let own = *number;
        let counted = match last {
            None => 0,
            Some((before, counted)) if before == own && state == ACQUISITION_POINT => counted,
            Some((_, counted)) => counted.wrapping_add(1),
        };
        *number = counted.to_be_bytes();
        last = Some((own, counted));
    }
}

/// Build a presentation composition segment (PCS).
pub fn pcs(c: &Composition) -> Result<Vec<u8>, PgsError> {
    let count = u8::try_from(c.objects.len()).map_err(|_| err("too many composition objects"))?;

    let mut body = Vec::new();
    body.extend_from_slice(&c.width.to_be_bytes());
    body.extend_from_slice(&c.height.to_be_bytes());
    body.push(0x10);
    body.extend_from_slice(&c.number.to_be_bytes());
    body.push(c.state);
    body.push(if c.palette_update {
        PALETTE_UPDATE
    } else {
        0x00
    });
    body.push(c.palette_id);
    body.push(count);

    for object in &c.objects {
        body.extend_from_slice(&object.object_id.to_be_bytes());
        body.push(object.window_id);
        body.push(if object.forced { FORCED_ON } else { 0x00 });
        body.extend_from_slice(&object.x.to_be_bytes());
        body.extend_from_slice(&object.y.to_be_bytes());
    }

    build_segment(PCS_TYPE, body)
}

#[cfg(test)]
mod tests {
    use super::{
        Composition, CompositionObject, MAX_SEGMENT_BODY, PaletteEntry, Window, end, entry_to_rgba,
        ods, pcs, pds, rgba_to_entry, wds,
    };

    #[test]
    fn end_segment() {
        assert_eq!(end(), vec![0x80u8, 0x00, 0x00]);
    }

    #[test]
    fn pds_bytes() {
        let entries = vec![PaletteEntry {
            id: 0,
            y: 16,
            cr: 128,
            cb: 128,
            alpha: 255,
        }];

        let segment = pds(0, 0, &entries).unwrap_or_default();

        let expected = vec![0x14u8, 0x00, 0x07, 0x00, 0x00, 0x00, 0x10, 0x80, 0x80, 0xFF];
        assert_eq!(segment, expected);
    }

    #[test]
    fn wds_bytes() {
        let windows = vec![Window {
            id: 0,
            x: 1,
            y: 2,
            width: 3,
            height: 4,
        }];

        let segment = wds(&windows).unwrap_or_default();

        let expected = vec![
            0x17u8, 0x00, 0x0A, 0x01, 0x00, 0x00, 0x01, 0x00, 0x02, 0x00, 0x03, 0x00, 0x04,
        ];
        assert_eq!(segment, expected);
    }

    #[test]
    fn pcs_bytes() {
        let composition = Composition {
            width: 4,
            height: 5,
            number: 6,
            state: 0x80,
            palette_update: false,
            palette_id: 0,
            objects: vec![CompositionObject {
                object_id: 7,
                window_id: 0,
                x: 1,
                y: 2,
                forced: false,
            }],
        };

        let segment = pcs(&composition).unwrap_or_default();

        let expected = vec![
            0x16u8, 0x00, 0x13, 0x00, 0x04, 0x00, 0x05, 0x10, 0x00, 0x06, 0x80, 0x00, 0x00, 0x01,
            0x00, 0x07, 0x00, 0x00, 0x00, 0x01, 0x00, 0x02,
        ];
        assert_eq!(segment, expected);
    }

    #[test]
    fn ods_single_bytes() {
        let segments = ods(1, 2, 3, 4, &[0x00u8, 0x00]).unwrap_or_default();

        let expected = vec![
            0x15u8, 0x00, 0x0D, 0x00, 0x01, 0x02, 0xC0, 0x00, 0x00, 0x06, 0x00, 0x03, 0x00, 0x04,
            0x00, 0x00,
        ];

        assert_eq!(segments, vec![expected]);
    }

    #[test]
    fn ods_splits_to_fit_a_pes_packet() {
        let rle = vec![0u8; 70000];
        let segments = ods(0, 0, 1, 1, &rle).unwrap_or_default();

        // Each segment fits a PES packet with PTS and DTS (65535 - 13): 65519 bytes of body, as Encore CS6 makes.
        assert_eq!(segments.len(), 2);
        assert_eq!(segments.first().map(|segment| segment.len()), Some(65522));
        assert_eq!(segments.get(1).map(|segment| segment.len()), Some(4499));
        // First in sequence 0x80, last 0x40 (Encore's split objects; they were swapped before M10.36).
        assert_eq!(
            segments.first().and_then(|segment| segment.get(6)).copied(),
            Some(0x80)
        );
        assert_eq!(
            segments.get(1).and_then(|segment| segment.get(6)).copied(),
            Some(0x40)
        );
        // A middle fragment is neither.
        let three = ods(0, 0, 1, 1, &vec![0u8; 140_000]).unwrap_or_default();
        let flags: Vec<u8> = three
            .iter()
            .filter_map(|segment| segment.get(6).copied())
            .collect();
        assert_eq!(flags, [0x80, 0x00, 0x40]);
    }

    #[test]
    fn no_object_segment_passes_the_pes_packet() {
        // Around the edge where an object stops fitting one segment: the 7 header bytes count too. Before M6.588,
        // 65,509 to 65,515 bytes of run lengths made one segment whose body was 65,520 to 65,526 bytes.
        for rle_len in 65_490..65_540 {
            let segments = ods(1, 0, 8, 8, &vec![0u8; rle_len]).unwrap_or_default();
            assert!(!segments.is_empty(), "{rle_len}");
            for segment in &segments {
                assert!(
                    segment.len() <= 3 + MAX_SEGMENT_BODY,
                    "{rle_len}: {}",
                    segment.len()
                );
                let body = usize::from(u16::from_be_bytes([segment[1], segment[2]]));
                assert_eq!(body + 3, segment.len());
            }
            // All the run lengths are there, once.
            let data: usize = segments
                .iter()
                .enumerate()
                .map(|(i, segment)| segment.len() - 3 - if i == 0 { 11 } else { 4 })
                .sum();
            assert_eq!(data, rle_len, "{rle_len}");
        }
        assert_eq!(
            ods(1, 0, 8, 8, &vec![0u8; 65_508])
                .unwrap_or_default()
                .len(),
            1
        );
        assert_eq!(
            ods(1, 0, 8, 8, &vec![0u8; 65_509])
                .unwrap_or_default()
                .len(),
            2
        );
    }

    /// M6.818: BT.601 (ITU-R BT.601-7, 2.5) up to 576 lines, BT.709 (ITU-R BT.709-6, 3) above.
    #[test]
    fn colours_are_those_of_the_frames_video() {
        let entry = |colour, lines| {
            let entry = rgba_to_entry(1, colour, lines);
            [entry.y, entry.cb, entry.cr, entry.alpha]
        };
        for lines in [480, 576] {
            assert_eq!(entry([255, 0, 0, 255], lines), [81, 90, 240, 255]);
            assert_eq!(entry([0, 255, 0, 128], lines), [145, 54, 34, 128]);
            assert_eq!(entry([0, 0, 255, 255], lines), [41, 240, 110, 255]);
        }
        for lines in [720, 1080] {
            assert_eq!(entry([255, 0, 0, 255], lines), [63, 102, 240, 255]);
            assert_eq!(entry([0, 255, 0, 128], lines), [173, 42, 26, 128]);
            assert_eq!(entry([0, 0, 255, 255], lines), [32, 240, 118, 255]);
        }
    }

    #[test]
    fn an_entry_goes_back_to_its_colour() {
        for lines in [480, 1080] {
            for step in 0..512_u32 {
                let level = |by: u32| u8::try_from((step * by) % 256).unwrap_or(0);
                let colour = [level(37), level(91), level(13), level(5)];
                let back = entry_to_rgba(&rgba_to_entry(1, colour, lines), lines);
                for (a, b) in colour.iter().zip(back) {
                    assert!(a.abs_diff(b) <= 2, "{colour:?} {back:?}");
                }
            }
        }
    }

    #[test]
    fn rgba_to_entry_black_and_white() {
        let black = rgba_to_entry(0, [0, 0, 0, 255], 480);
        assert_eq!(black.y, 16);
        assert_eq!(black.cr, 128);
        assert_eq!(black.cb, 128);
        assert_eq!(black.alpha, 255);

        let white = rgba_to_entry(0, [255, 255, 255, 0], 1080);
        assert_eq!(white.y, 235);
        assert_eq!(white.cr, 128);
        assert_eq!(white.cb, 128);
        assert_eq!(white.alpha, 0);
    }
}
