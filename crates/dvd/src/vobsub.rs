//! VobSub (`.idx` + `.sub`): a DVD's own subtitles as files (the subpicture units of a DVD, their palette and their
//! times), as ffmpeg, VobSubRip and other tools write them from a disc. A DVD build passes the units through as they
//! are; only their four colour indices are moved to the title's palette ([`PaletteBuilder`]).

use std::path::{Path, PathBuf};

use crate::DvdError;

/// The first stream of a VobSub: its palette (RGB), language, and subpicture units with their times (ms from the
/// video's first picture, the file's delay and time offset applied).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VobSub {
    pub(crate) palette: [[u8; 3]; 16],
    pub(crate) language: Option<[u8; 2]>,
    pub(crate) units: Vec<(i64, Vec<u8>)>,
    /// The frame the subpictures are placed in (`size:`), when the file says.
    pub(crate) size: Option<(u16, u16)>,
}

fn invalid(path: &Path, what: &str) -> DvdError {
    DvdError::Invalid(format!("{}: {what}", path.display()))
}

/// Reads a VobSub's first stream from its `.idx` (and the `.sub` beside it).
///
/// # Errors
///
/// When either file cannot be read or is not VobSub.
pub(crate) fn read_vobsub(idx: &Path) -> Result<VobSub, DvdError> {
    let text = std::fs::read_to_string(idx).map_err(|err| crate::io_error(idx, err))?;
    let sub_path: PathBuf = idx.with_extension("sub");
    let sub = std::fs::read(&sub_path).map_err(|err| crate::io_error(&sub_path, err))?;
    parse_vobsub(&text, &sub, idx)
}

/// [`read_vobsub`] of the `.idx`'s `text` and the `.sub`'s bytes (`idx` names the file in errors). Both come from
/// outside (AGENTS.md rule 1, M6.678): times add without overflowing, a stream index past the 32 subpicture streams
/// is refused, and each subpicture is looked for only near its file position ([`units_of`]).
fn parse_vobsub(text: &str, sub: &[u8], idx: &Path) -> Result<VobSub, DvdError> {
    let sub_path: PathBuf = idx.with_extension("sub");
    let mut palette = None;
    let mut size = None;
    let mut language = None;
    let mut stream: Option<u8> = None;
    let mut offset_ms = 0i64;
    let mut entries: Vec<(i64, usize)> = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("palette:") {
            palette = Some(parse_palette(rest).ok_or_else(|| invalid(idx, "bad palette"))?);
        } else if let Some(rest) = line.strip_prefix("size:") {
            size = rest.trim().split_once('x').and_then(|(width, height)| {
                Some((width.trim().parse().ok()?, height.trim().parse().ok()?))
            });
        } else if let Some(rest) = line.strip_prefix("time offset:") {
            offset_ms = parse_signed_ms(rest).ok_or_else(|| invalid(idx, "bad time offset"))?;
        } else if let Some(rest) = line.strip_prefix("id:") {
            // Only the first stream: `id: en, index: 0`.
            if stream.is_some() {
                break;
            }
            let (lang, index) = rest
                .split_once(", index:")
                .ok_or_else(|| invalid(idx, "bad id line"))?;
            language = parse_language(lang.trim());
            stream = Some(
                index
                    .trim()
                    .parse()
                    .map_err(|_| invalid(idx, "bad stream index"))?,
            );
        } else if let Some(rest) = line.strip_prefix("delay:") {
            offset_ms = offset_ms
                .saturating_add(parse_signed_ms(rest).ok_or_else(|| invalid(idx, "bad delay"))?);
        } else if let Some(rest) = line.strip_prefix("timestamp:") {
            let (time, pos) = rest
                .split_once(", filepos:")
                .ok_or_else(|| invalid(idx, "bad timestamp line"))?;
            let ms = parse_signed_ms(time).ok_or_else(|| invalid(idx, "bad timestamp"))?;
            let pos =
                usize::from_str_radix(pos.trim(), 16).map_err(|_| invalid(idx, "bad filepos"))?;
            entries.push((ms.saturating_add(offset_ms), pos));
        }
    }
    let palette = palette.ok_or_else(|| invalid(idx, "no palette"))?;
    // Subpicture streams are 0x20 to 0x3F of private stream 1: 32 of them.
    let substream = stream
        .ok_or_else(|| invalid(idx, "no stream"))?
        .checked_add(0x20)
        .filter(|substream| *substream <= 0x3F)
        .ok_or_else(|| invalid(idx, "bad stream index"))?;
    let units = units_of(sub, entries, substream)
        .map_err(|pos| invalid(&sub_path, &format!("no subpicture at {pos:#x}")))?;
    Ok(VobSub {
        palette,
        language,
        units,
        size,
    })
}

/// M6.546: a VobSub on a Blu-ray: each subpicture unit as a PGS subtitle (its four colours and contrasts as the
/// palette, its picture scaled from the VobSub's frame to the title's `frame` by the nearest pixel), written by
/// `disccraft-pgs` as the segments of display sets (90 kHz from the video's first picture). A unit that does not
/// decode is left out; one without a stop time shows until the next (at most five seconds).
///
/// # Errors
///
/// When the files cannot be read, or the subtitles cannot be written as PGS.
pub(crate) fn vobsub_as_pgs(
    idx: &Path,
    (width, height): (u16, u16),
) -> Result<Vec<crate::PgSegment>, DvdError> {
    pgs_of(&read_vobsub(idx)?, idx, (width, height))
}

/// [`vobsub_as_pgs`] of a VobSub already read (`idx` names the file in errors).
fn pgs_of(
    vobsub: &VobSub,
    idx: &Path,
    (width, height): (u16, u16),
) -> Result<Vec<crate::PgSegment>, DvdError> {
    let decoded: Vec<(i64, disccraft_spu::DecodedSpu)> = vobsub
        .units
        .iter()
        .filter_map(|(ms, spu)| Some((ms.saturating_mul(90), disccraft_spu::decode_spu(spu).ok()?)))
        .collect();
    // The frame the units are placed in: the file's, else a DVD's (576 lines when a unit reaches past 480).
    let (source_width, source_height) = vobsub.size.unwrap_or_else(|| {
        let bottom = decoded
            .iter()
            .map(|(_, spu)| u32::from(spu.params.y) + u32::from(spu.bitmap.height))
            .max()
            .unwrap_or(0);
        (720, if bottom > 480 { 576 } else { 480 })
    });
    if source_width == 0 || source_height == 0 {
        return Err(invalid(idx, "bad size"));
    }
    let sx = f64::from(width) / f64::from(source_width);
    let sy = f64::from(height) / f64::from(source_height);
    let mut subtitles = Vec::with_capacity(decoded.len());
    for (at, (start, spu)) in decoded.iter().enumerate() {
        let Ok(start_90k) = u64::try_from(*start) else {
            continue;
        };
        let next = decoded
            .get(at + 1)
            .and_then(|(next, _)| u64::try_from(*next).ok());
        let shown = spu
            .params
            .stop_delay
            .map_or(5 * 90_000, |delay| u64::from(delay) * 1024);
        let end = next.map_or(start_90k + shown, |next| next.min(start_90k + shown));
        if end <= start_90k {
            continue;
        }
        let Some(subtitle) = scaled_subtitle(spu, &vobsub.palette, (sx, sy), (width, height))
        else {
            continue;
        };
        subtitles.push(disccraft_pgs::Subtitle {
            start: start_90k,
            end,
            ..subtitle
        });
    }
    let segments = disccraft_pgs::encode_subtitles(&subtitles, width, height)
        .map_err(|error| invalid(idx, &error.to_string()))?;
    Ok(segments
        .into_iter()
        .filter_map(|segment| {
            Some(crate::PgSegment {
                pts: i64::try_from(segment.pts).ok()?,
                dts: i64::try_from(segment.dts).ok()?,
                data: segment.data,
            })
        })
        .collect())
}

/// A decoded subpicture unit as a PGS subtitle (no times yet): its picture scaled by `(sx, sy)` by the nearest pixel
/// and kept inside the `frame`, its four values the palette entries 0 to 3 (each value's colour of the VobSub's
/// `palette`, its contrast as the alpha). `None` for a picture with nothing left.
fn scaled_subtitle(
    spu: &disccraft_spu::DecodedSpu,
    palette: &[[u8; 3]; 16],
    (sx, sy): (f64, f64),
    (width, height): (u16, u16),
) -> Option<disccraft_pgs::Subtitle> {
    let bitmap = &spu.bitmap;
    // `as` on values inside the frame.
    let x = (f64::from(spu.params.x) * sx).floor() as u32;
    let y = (f64::from(spu.params.y) * sy).floor() as u32;
    let right = ((f64::from(spu.params.x) + f64::from(bitmap.width)) * sx).ceil() as u32;
    let bottom = ((f64::from(spu.params.y) + f64::from(bitmap.height)) * sy).ceil() as u32;
    let right = right.min(u32::from(width));
    let bottom = bottom.min(u32::from(height));
    if right <= x || bottom <= y {
        return None;
    }
    let (out_width, out_height) = (right - x, bottom - y);
    let mut pixels = Vec::with_capacity(usize::try_from(out_width * out_height).ok()?);
    for row in 0..out_height {
        // The source pixel whose area holds this one's centre.
        let source_row = ((f64::from(y + row) + 0.5) / sy - f64::from(spu.params.y)).floor();
        for column in 0..out_width {
            let source_column =
                ((f64::from(x + column) + 0.5) / sx - f64::from(spu.params.x)).floor();
            let value = if source_row < 0.0 || source_column < 0.0 {
                0
            } else {
                let (r, c) = (source_row as usize, source_column as usize);
                if r < usize::from(bitmap.height) && c < usize::from(bitmap.width) {
                    bitmap
                        .pixels
                        .get(r * usize::from(bitmap.width) + c)
                        .copied()
                        .unwrap_or(0)
                } else {
                    0
                }
            };
            pixels.push(value);
        }
    }
    let entries = (0u8..4)
        .map(|value| {
            let index = usize::from(spu.params.colors[usize::from(value)] & 15);
            let [r, g, b] = palette.get(index).copied().unwrap_or([0, 0, 0]);
            let alpha = spu.params.alpha[usize::from(value)].min(15) * 17;
            disccraft_pgs::rgba_to_entry(value, r, g, b, alpha)
        })
        .collect();
    Some(disccraft_pgs::Subtitle {
        forced: spu.params.forced,
        start: 0,
        end: 0,
        x: u16::try_from(x).ok()?,
        y: u16::try_from(y).ok()?,
        width: u16::try_from(out_width).ok()?,
        height: u16::try_from(out_height).ok()?,
        pixels,
        palette: entries,
    })
}

/// `000000, f0f0f0, ...`: 16 RGB colours.
fn parse_palette(text: &str) -> Option<[[u8; 3]; 16]> {
    let mut palette = [[0u8; 3]; 16];
    let mut count = 0;
    for (slot, item) in palette.iter_mut().zip(text.split(',')) {
        let value = u32::from_str_radix(item.trim(), 16).ok()?;
        *slot = [(value >> 16) as u8, (value >> 8) as u8, value as u8];
        count += 1;
    }
    (count == 16).then_some(palette)
}

/// `hh:mm:ss:mmm` (also with a `-` in front), in ms.
fn parse_signed_ms(text: &str) -> Option<i64> {
    let text = text.trim();
    let (sign, text) = match text.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, text),
    };
    let parts: Vec<i64> = text
        .split(':')
        .map(|part| part.trim().parse().ok())
        .collect::<Option<_>>()?;
    let ms = match parts.as_slice() {
        [h, m, s, ms] => h
            .checked_mul(60)?
            .checked_add(*m)?
            .checked_mul(60)?
            .checked_add(*s)?
            .checked_mul(1000)?
            .checked_add(*ms)?,
        [ms] => *ms,
        _ => return None,
    };
    ms.checked_mul(sign)
}

fn parse_language(text: &str) -> Option<[u8; 2]> {
    let bytes = text.as_bytes();
    match bytes {
        [a, b] if a.is_ascii_alphabetic() && b.is_ascii_alphabetic() => {
            Some([a.to_ascii_lowercase(), b.to_ascii_lowercase()])
        }
        _ => None,
    }
}

/// Each `(time, file position)` entry's subpicture unit of `substream` in the `.sub`, in the entries' order (M6.704).
/// A unit belongs to the entry whose position it starts at or after and before the next entry's position (a unit
/// starting there is the next entry's); entries at the same position take the units starting there in turn. An entry
/// without its unit (a damaged or cut `.sub`) is left out rather than given a later entry's unit; when no entry has
/// one, the error is the first entry's position.
fn units_of(
    sub: &[u8],
    entries: Vec<(i64, usize)>,
    substream: u8,
) -> Result<Vec<(i64, Vec<u8>)>, usize> {
    let mut positions: Vec<usize> = entries.iter().map(|&(_, pos)| pos).collect();
    positions.sort_unstable();
    let groups: Vec<&[usize]> = positions.chunk_by(|a, b| a == b).collect();
    let mut found: std::collections::BTreeMap<usize, std::vec::IntoIter<Vec<u8>>> =
        std::collections::BTreeMap::new();
    for (at, group) in groups.iter().enumerate() {
        let Some(&pos) = group.first() else { continue };
        let limit = groups
            .get(at + 1)
            .and_then(|next| next.first())
            .copied()
            .unwrap_or(usize::MAX);
        found.insert(
            pos,
            read_units(sub, pos, limit, group.len(), substream).into_iter(),
        );
    }
    let first = entries.first().map(|&(_, pos)| pos);
    let units: Vec<(i64, Vec<u8>)> = entries
        .into_iter()
        .filter_map(|(ms, pos)| Some((ms, found.get_mut(&pos)?.next()?)))
        .collect();
    match first {
        Some(pos) if units.is_empty() => Err(pos),
        _ => Ok(units),
    }
}

/// The first `count` subpicture units of `substream` that start at or after `pos` of the `.sub` (an MPEG program
/// stream) and before `limit`, each gathered from as many PES packets as it spans. A unit's later packets may lie
/// past `limit` (other streams' packs come between), but not past [`MOST_UNIT_SPAN`] from `pos`. A PES packet whose
/// PTS_DTS_flags are `01` (forbidden, ITU-T H.222.0 2.4.3.7) is not read, and a unit it falls in is dropped; a unit
/// shorter than its own header is dropped. A packet with a PTS other than the open unit's starts a new unit (a PTS
/// belongs to the access unit that begins in its packet, H.222.0 2.4.3.7): the open one, still missing bytes, is
/// damaged and dropped (M6.709: before, the new unit's bytes completed it, a garbled subpicture on the disc).
fn read_units(sub: &[u8], pos: usize, limit: usize, count: usize, substream: u8) -> Vec<Vec<u8>> {
    let mut units = Vec::new();
    // The unit being gathered, when one has started, and the PTS of its first packet.
    let mut spu: Option<Vec<u8>> = None;
    let mut spu_pts: Option<u64> = None;
    let mut at = pos;
    // A unit is at most 64 KB, in packs of 2 KB that the other 31 subpicture streams' packs may come between: past
    // that it is not this unit (M6.678: without the bound each timestamp of a stream the `.sub` does not have read
    // to the end of the file, a hang for a long `.idx`).
    let end = sub.len().min(pos.saturating_add(MOST_UNIT_SPAN));
    while units.len() < count && at.saturating_add(4) <= end {
        if spu.is_none() && at >= limit {
            break;
        }
        if sub.get(at..at + 3) != Some(&[0, 0, 1][..]) {
            at += 1;
            continue;
        }
        let Some(&code) = sub.get(at + 3) else { break };
        match code {
            0xBA => {
                // Pack header: MPEG-2 (14 bytes + stuffing) or MPEG-1 (12 bytes).
                let Some(&first) = sub.get(at + 4) else { break };
                at += if first & 0xC0 == 0x40 {
                    let Some(&stuffing) = sub.get(at + 13) else {
                        break;
                    };
                    14 + usize::from(stuffing & 7)
                } else {
                    12
                };
            }
            0xB9 => break,
            _ => {
                let Some(length) = sub
                    .get(at + 4..at + 6)
                    .map(|bytes| usize::from(u16::from_be_bytes([bytes[0], bytes[1]])))
                else {
                    break;
                };
                let Some(body) = sub.get(at + 6..at + 6 + length) else {
                    break;
                };
                let packet_at = at;
                at += 6 + length;
                if code != 0xBD {
                    continue;
                }
                let Some(header) = body.get(2).map(|&len| usize::from(len) + 3) else {
                    continue;
                };
                if body.get(header) != Some(&substream) {
                    continue;
                }
                if body.get(1).is_some_and(|flags| flags >> 6 == 0b01) {
                    spu = None;
                    continue;
                }
                let Some(payload) = body.get(header + 1..) else {
                    continue;
                };
                let pts = pes_pts(body);
                if spu.is_some() && pts.is_some() && pts != spu_pts {
                    spu = None;
                    if packet_at >= limit {
                        break;
                    }
                }
                if spu.is_none() {
                    spu_pts = pts;
                }
                let gathered = spu.get_or_insert_with(Vec::new);
                gathered.extend_from_slice(payload);
                let Some(size) = gathered
                    .get(..2)
                    .map(|bytes| usize::from(u16::from_be_bytes([bytes[0], bytes[1]])))
                else {
                    continue;
                };
                // A finished unit; one shorter than its header is dropped.
                if gathered.len() >= size
                    && let Some(mut unit) = spu.take()
                    && size >= 4
                {
                    unit.truncate(size);
                    units.push(unit);
                }
            }
        }
    }
    units
}

/// The PTS of a PES packet whose `body` follows its length field, when its PTS_DTS_flags say it has one (`10` or
/// `11`; ITU-T H.222.0 2.4.3.6: 3 + 15 + 15 bits between marker bits).
fn pes_pts(body: &[u8]) -> Option<u64> {
    if body.get(1).is_none_or(|flags| flags >> 7 == 0) {
        return None;
    }
    let p = body.get(3..8)?;
    Some(
        (u64::from(p[0] & 0x0E) << 29)
            | (u64::from(p[1]) << 22)
            | (u64::from(p[2] & 0xFE) << 14)
            | (u64::from(p[3]) << 7)
            | u64::from(p[4] >> 1),
    )
}

/// How far past its file position a subpicture unit's packets are looked for: 32 streams' worth of the 33 packs of
/// 2,048 bytes a 64 KB unit can take.
const MOST_UNIT_SPAN: usize = 32 * 33 * 2048;

/// The colour indices a subpicture unit sets (its SET_COLOR commands, `0x03`), with where each is in the unit, so
/// they can be moved to other palette entries: (byte offset, high nibble?) for each of the four.
fn colour_positions(spu: &[u8]) -> Vec<usize> {
    let mut positions = Vec::new();
    let Some(mut dcsq) = spu
        .get(2..4)
        .map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])))
    else {
        return positions;
    };
    let mut seen = Vec::new();
    while !seen.contains(&dcsq) && dcsq + 4 <= spu.len() {
        seen.push(dcsq);
        let next = usize::from(u16::from_be_bytes([spu[dcsq + 2], spu[dcsq + 3]]));
        let mut p = dcsq + 4;
        while let Some(&cmd) = spu.get(p) {
            p += 1;
            match cmd {
                0x00..=0x02 => {}
                0x03 => {
                    positions.push(p);
                    p += 2;
                }
                0x04 => p += 2,
                0x05 => p += 6,
                0x06 => p += 4,
                0x07 => {
                    let Some(len) = spu.get(p..p + 2) else { break };
                    p += usize::from(u16::from_be_bytes([len[0], len[1]]));
                }
                _ => break,
            }
        }
        dcsq = next;
    }
    positions
}

/// A title's palette (16 entries, `00 Y Cr Cb`) built from the colours its subtitles use: SRT tracks' fixed
/// entries, then each VobSub's colours, the same colour sharing an entry.
#[derive(Debug, Clone)]
pub(crate) struct PaletteBuilder {
    entries: Vec<u32>,
}

impl PaletteBuilder {
    /// The number of entries drawn text uses: black, then fill, stroke and anti-alias of the three colour groups.
    const TEXT_ENTRIES: usize = 10;

    /// With the entries drawn text uses (the first ten of the title's colour set table) when the title has any.
    pub(crate) fn new(text: Option<[u32; 16]>) -> Self {
        let entries = text.map_or_else(Vec::new, |table| {
            table.iter().copied().take(Self::TEXT_ENTRIES).collect()
        });
        Self { entries }
    }

    /// The 16 entries (unused ones black).
    pub(crate) fn palette(&self) -> [u32; 16] {
        let mut palette = [0x0010_8080u32; 16];
        for (slot, entry) in palette.iter_mut().zip(&self.entries) {
            *slot = *entry;
        }
        palette
    }

    /// Moves `spu`'s colour indices (into `source`, a VobSub's RGB palette) to this palette's entries.
    ///
    /// # Errors
    ///
    /// When the title's subtitles use more than 16 colours together.
    pub(crate) fn remap(&mut self, spu: &mut [u8], source: &[[u8; 3]; 16]) -> Result<(), DvdError> {
        for pos in colour_positions(spu) {
            let Some(bytes) = spu.get_mut(pos..pos + 2) else {
                continue;
            };
            let nibbles = [bytes[0] >> 4, bytes[0] & 15, bytes[1] >> 4, bytes[1] & 15];
            let mut mapped = [0u8; 4];
            for (out, &index) in mapped.iter_mut().zip(&nibbles) {
                *out = self.entry_for(ycrcb(source[usize::from(index)]))?;
            }
            bytes[0] = (mapped[0] << 4) | mapped[1];
            bytes[1] = (mapped[2] << 4) | mapped[3];
        }
        Ok(())
    }

    fn entry_for(&mut self, colour: u32) -> Result<u8, DvdError> {
        let index = match self.entries.iter().position(|&entry| entry == colour) {
            Some(index) => index,
            None if self.entries.len() < 16 => {
                self.entries.push(colour);
                self.entries.len() - 1
            }
            None => {
                return Err(DvdError::Unsupported(
                    "the title's subtitles use more than the 16 colours a DVD title has"
                        .to_string(),
                ));
            }
        };
        u8::try_from(index).map_err(|_| DvdError::Invalid("palette index".to_string()))
    }
}

/// An RGB colour as a palette entry, `00 Y Cr Cb` (BT.601, video range).
fn ycrcb([r, g, b]: [u8; 3]) -> u32 {
    let (r, g, b) = (f64::from(r), f64::from(g), f64::from(b));
    let y = 16.0 + (65.481 * r + 128.553 * g + 24.966 * b) / 255.0;
    let cb = 128.0 + (-37.797 * r - 74.203 * g + 112.0 * b) / 255.0;
    let cr = 128.0 + (112.0 * r - 93.786 * g - 18.214 * b) / 255.0;
    let byte = |value: f64| value.round().clamp(0.0, 255.0) as u32;
    (byte(y) << 16) | (byte(cr) << 8) | byte(cb)
}

#[cfg(test)]
mod tests {
    use super::{PaletteBuilder, colour_positions, parse_palette, parse_signed_ms, read_units};

    /// A minimal SPU: header, 4 bytes of "pixels", a DCSQ with SET_COLOR 0x1234, then end.
    fn spu() -> Vec<u8> {
        let mut spu = vec![0, 0, 0, 8, 0xAA, 0xBB, 0xCC, 0xDD];
        spu.extend_from_slice(&[0, 0, 0, 8, 0x03, 0x12, 0x34, 0xFF]);
        let size = spu.len() as u16;
        spu[0..2].copy_from_slice(&size.to_be_bytes());
        spu
    }

    #[test]
    fn idx_values_parse() {
        assert_eq!(parse_signed_ms("00:01:02:345"), Some(62_345));
        assert_eq!(parse_signed_ms("-00:00:00:500"), Some(-500));
        let palette = parse_palette(&["ff0000"; 16].join(", ")).unwrap();
        assert_eq!(palette[15], [255, 0, 0]);
        assert_eq!(parse_palette("ff0000, 00ff00"), None);
    }

    #[test]
    fn colours_move_to_the_title_palette_and_nothing_else_changes() {
        let mut unit = spu();
        assert_eq!(colour_positions(&unit), vec![13]);
        let mut source = [[0u8; 3]; 16];
        source[1] = [255, 255, 255];
        source[2] = [0, 0, 0];
        source[3] = [255, 0, 0];
        source[4] = [255, 255, 255];
        // A text table with white letters: black at 0, white at 1, the rest of its ten entries black.
        let mut table = [0x0010_8080u32; 16];
        table[1] = 0x00EB_8080;
        let mut builder = PaletteBuilder::new(Some(table));
        builder.remap(&mut unit, &source).unwrap();
        // White and black are the text entries 1 and 0; red is new, after the ten text entries (10); the other
        // white shares entry 1.
        assert_eq!(&unit[13..15], &[0x10, 0xA1]);
        assert_eq!(&unit[..13], &spu()[..13]);
        assert_eq!(builder.palette()[10], super::ycrcb([255, 0, 0]));
    }

    #[test]
    fn a_unit_is_gathered_from_its_pes_packets() {
        let unit = spu();
        let (first, second) = unit.split_at(10);
        let mut sub = Vec::new();
        for chunk in [first, second] {
            // MPEG-2 pack header (14 bytes, no stuffing), then a private stream 1 PES with substream 0x20.
            sub.extend_from_slice(&[0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xC3, 0xF8]);
            let payload_len = (3 + 1 + chunk.len()) as u16;
            sub.extend_from_slice(&[0, 0, 1, 0xBD]);
            sub.extend_from_slice(&payload_len.to_be_bytes());
            sub.extend_from_slice(&[0x81, 0x00, 0x00, 0x20]);
            sub.extend_from_slice(chunk);
        }
        assert_eq!(read_units(&sub, 0, usize::MAX, 1, 0x20), vec![unit]);
        assert!(read_units(&sub, 0, usize::MAX, 1, 0x21).is_empty());
    }

    /// M6.551: a VobSub unit with the forced start command (shown with subtitles off on a DVD) becomes a PGS display
    /// set whose composition object is forced (forced_on_flag 0x40); an ordinary one does not.
    #[test]
    fn a_forced_unit_stays_forced_as_pgs() {
        let dir =
            std::env::temp_dir().join(format!("disccraft-vobsub-forced-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let unit = |forced: bool| {
            let bitmap = disccraft_spu::Bitmap {
                width: 40,
                height: 10,
                pixels: vec![1; 400],
            };
            let params = disccraft_spu::SpuParams {
                x: 100,
                y: 400,
                colors: [0, 1, 2, 3],
                alpha: [0, 15, 15, 0],
                forced,
                stop_delay: Some(disccraft_spu::spu_delay_from_90k(90_000)),
            };
            disccraft_spu::encode_spu(&bitmap, &params).unwrap()
        };
        let header = "size: 720x480\npalette: 000000, ffffff, ff0000, 000000, 000000, 000000, 000000, 000000, \
                      000000, 000000, 000000, 000000, 000000, 000000, 000000, 000000\n";
        let (idx, sub) = disccraft_transcode::vobsub_files(
            header,
            Some("ja"),
            &[(1.0, unit(true)), (3.0, unit(false))],
        );
        let path = dir.join("movie.idx");
        std::fs::write(&path, idx).unwrap();
        std::fs::write(path.with_extension("sub"), sub).unwrap();
        let segments = super::vobsub_as_pgs(&path, (1920, 1080)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        // Each PCS with an object: (its time, the object's flags). The body is 11 bytes before the objects (after the
        // 3-byte segment header), and the flags follow the object id and the window id.
        let shown: Vec<(i64, u8)> = segments
            .iter()
            .filter(|segment| {
                segment.data.first() == Some(&0x16) && segment.data.get(13) == Some(&1)
            })
            .map(|segment| (segment.pts, segment.data[17]))
            .collect();
        assert_eq!(shown, [(90_000, 0x40), (270_000, 0x00)]);
    }

    /// M6.546: a VobSub on a Blu-ray: each unit a PGS display set at its time (and one that clears it at its stop
    /// time), its picture scaled from 720 x 480 to 1920 x 1080 at its place, its colours and contrasts the palette.
    #[test]
    fn a_vobsub_becomes_pgs_on_a_blu_ray() {
        let dir = std::env::temp_dir().join(format!("disccraft-vobsub-pgs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 40 x 10 at (100, 400): the left half value 1, the right half value 2; shown for one second.
        let bitmap = disccraft_spu::Bitmap {
            width: 40,
            height: 10,
            pixels: (0..400)
                .map(|at| if at % 40 < 20 { 1 } else { 2 })
                .collect(),
        };
        let params = disccraft_spu::SpuParams {
            x: 100,
            y: 400,
            colors: [0, 1, 2, 3],
            alpha: [0, 15, 8, 0],
            forced: false,
            stop_delay: Some(disccraft_spu::spu_delay_from_90k(90_000)),
        };
        let spu = disccraft_spu::encode_spu(&bitmap, &params).unwrap();
        let header = "size: 720x480\npalette: 000000, ffffff, ff0000, 000000, 000000, 000000, 000000, 000000, \
                      000000, 000000, 000000, 000000, 000000, 000000, 000000, 000000\n";
        let (idx, sub) = disccraft_transcode::vobsub_files(header, Some("ja"), &[(2.0, spu)]);
        let path = dir.join("movie.1.jpn.idx");
        std::fs::write(&path, idx).unwrap();
        std::fs::write(path.with_extension("sub"), sub).unwrap();
        let segments = super::vobsub_as_pgs(&path, (1920, 1080)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        // The PCS that shows it at two seconds, and the one that clears it at its stop time (a second in the unit's
        // steps of 1024 / 90000 s: 87 of them).
        let shows: Vec<i64> = segments
            .iter()
            .filter(|segment| segment.data.first() == Some(&0x16))
            .map(|segment| segment.pts)
            .collect();
        assert_eq!(shows, [180_000, 180_000 + 87 * 1024]);
        let stream: Vec<u8> = segments
            .iter()
            .flat_map(|segment| segment.data.clone())
            .collect();
        let objects = disccraft_pgs::read::objects(&stream);
        let object = objects.first().unwrap();
        // 100..140 × 8/3 = 266..374, 400..410 × 9/4 = 900..923.
        assert_eq!((object.width, object.height), (108, 23));
        // Inside the picture, the left half value 1 and the right half 2 (the frame's edges round outward).
        assert_eq!(object.pixels[10 * 108 + 5], 1);
        assert_eq!(object.pixels[10 * 108 + 100], 2);
        let palettes = disccraft_pgs::read::palettes(&stream);
        let entries = &palettes.first().unwrap().1;
        let entry = |id: u8| {
            entries
                .iter()
                .find(|entry| entry.id == id)
                .copied()
                .unwrap()
        };
        // White fully opaque, red about half; the background transparent.
        assert_eq!((entry(1).y, entry(1).alpha), (235, 255));
        assert_eq!(entry(2).alpha, 136);
        assert!(entry(2).cr > 200);
        assert_eq!(entry(0).alpha, 0);
    }

    /// M6.542: a VobSub that `disccraft-transcode` writes (from an MKV's `S_VOBSUB` track) reads back: its palette,
    /// language, and each unit with its time, one of them spanning packs.
    #[test]
    fn a_vobsub_taken_out_of_an_mkv_reads_back() {
        let dir = std::env::temp_dir().join(format!("disccraft-vobsub-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut large = vec![0u8; 5000];
        large[..2].copy_from_slice(&5000u16.to_be_bytes());
        for (at, byte) in large.iter_mut().enumerate().skip(2) {
            *byte = (at % 253) as u8;
        }
        let header = "size: 720x480\npalette: 000000, ffffff, ff0000, 000000, 000000, 000000, 000000, 000000, \
                      000000, 000000, 000000, 000000, 000000, 000000, 000000, 0000ff\n";
        let (idx, sub) = disccraft_transcode::vobsub_files(
            header,
            Some("ja"),
            &[(0.5, spu()), (3.25, large.clone())],
        );
        let path = dir.join("movie.1.jpn.idx");
        std::fs::write(&path, idx).unwrap();
        std::fs::write(path.with_extension("sub"), sub).unwrap();
        let vobsub = super::read_vobsub(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(vobsub.units, vec![(500, spu()), (3250, large)]);
        assert_eq!(vobsub.language, Some(*b"ja"));
        assert_eq!(vobsub.palette[2], [255, 0, 0]);
        assert_eq!(vobsub.palette[15], [0, 0, 255]);
    }

    /// M6.678: `.idx` values whose times overflow are refused, not added or multiplied past the type (a panic in a
    /// debug build before).
    #[test]
    fn idx_times_that_overflow_are_refused() {
        assert_eq!(parse_signed_ms("99999999999999:00:00:000"), None);
        assert_eq!(
            parse_signed_ms("00:00:00:9223372036854775807"),
            Some(i64::MAX)
        );
        assert_eq!(parse_signed_ms("-9223372036854775807"), Some(-i64::MAX));
    }

    /// The `.idx` and `.sub` of one stream with `count` timestamps all at file position 0, whose unit is past the
    /// `filler` bytes.
    fn files(index: &str, count: usize, filler: usize) -> (String, Vec<u8>) {
        let mut text = format!(
            "size: 720x480
palette: {}
id: en, index: {index}
",
            ["ff0000"; 16].join(", ")
        );
        for n in 0..count {
            text.push_str(&format!(
                "timestamp: 00:00:{:02}:000, filepos: 000000000
",
                n % 60
            ));
        }
        let mut sub = vec![0u8; filler];
        let unit = spu();
        sub.extend_from_slice(&[0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xC3, 0xF8]);
        let payload_len = (3 + 1 + unit.len()) as u16;
        sub.extend_from_slice(&[0, 0, 1, 0xBD]);
        sub.extend_from_slice(&payload_len.to_be_bytes());
        sub.extend_from_slice(&[0x81, 0x00, 0x00, 0x20]);
        sub.extend_from_slice(&unit);
        (text, sub)
    }

    /// M6.678: a stream index past the 32 subpicture streams is refused (0x20 + 250 overflowed a byte before), and a
    /// file position past the end reads as no unit (it overflowed `usize` before).
    #[test]
    fn a_stream_or_position_out_of_range_is_refused() {
        let path = std::path::Path::new("hostile.idx");
        let (text, sub) = files("250", 1, 0);
        assert!(super::parse_vobsub(&text, &sub, path).is_err());
        let (text, sub) = files("0", 1, 0);
        assert_eq!(
            super::parse_vobsub(&text, &sub, path)
                .map(|vobsub| vobsub.units.len())
                .ok(),
            Some(1)
        );
        assert!(read_units(&sub, usize::MAX, usize::MAX, 1, 0x20).is_empty());
    }

    /// M6.678: each timestamp's unit is looked for near its file position only. Before, 3,000 timestamps at position
    /// 0 of a unit 4 MB in read the 4 MB 3,000 times (minutes); now the first one is not found and the file refused.
    #[test]
    fn timestamps_do_not_each_read_the_whole_sub() {
        let (text, sub) = files("0", 3_000, 4 * 1024 * 1024);
        let start = std::time::Instant::now();
        let read = super::parse_vobsub(&text, &sub, std::path::Path::new("long.idx"));
        assert!(read.is_err());
        assert!(
            start.elapsed() < std::time::Duration::from_secs(2),
            "{:?}",
            start.elapsed()
        );
    }

    /// A 2,048-byte pack: an MPEG-2 pack header, a private stream 1 PES packet for each (substream, PTS_DTS_flags,
    /// payload), then a padding packet.
    fn pack(packets: &[(u8, u8, &[u8])]) -> Vec<u8> {
        let mut pack = vec![0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xC3, 0xF8];
        for &(substream, flags, payload) in packets {
            let pts: &[u8] = if flags == 0 { &[] } else { &[0x21, 0, 1, 0, 1] };
            let length = (3 + pts.len() + 1 + payload.len()) as u16;
            pack.extend_from_slice(&[0, 0, 1, 0xBD]);
            pack.extend_from_slice(&length.to_be_bytes());
            pack.extend_from_slice(&[0x81, flags << 6, pts.len() as u8]);
            pack.extend_from_slice(pts);
            pack.push(substream);
            pack.extend_from_slice(payload);
        }
        let padding = (2048 - pack.len() - 6) as u16;
        pack.extend_from_slice(&[0, 0, 1, 0xBE]);
        pack.extend_from_slice(&padding.to_be_bytes());
        pack.resize(2048, 0xFF);
        pack
    }

    /// [`spu`] told apart by `tag` (its first byte of pixels).
    fn tagged(tag: u8) -> Vec<u8> {
        let mut unit = spu();
        unit[4] = tag;
        unit
    }

    /// The units read for an `.idx` of stream 0 with a timestamp at each of `positions` (the n-th at n seconds).
    fn units_at(positions: &[usize], sub: &[u8]) -> Option<Vec<(i64, Vec<u8>)>> {
        let mut text = format!(
            "palette: {}
id: en, index: 0
",
            ["ff0000"; 16].join(", ")
        );
        for (n, pos) in positions.iter().enumerate() {
            text.push_str(&format!(
                "timestamp: 00:00:{n:02}:000, filepos: {pos:09x}
"
            ));
        }
        super::parse_vobsub(&text, sub, std::path::Path::new("t.idx"))
            .ok()
            .map(|vobsub| vobsub.units)
    }

    /// M6.704: a unit starting at the next entry's position is that entry's. Before, an entry whose pack had no unit
    /// of its stream took the next entry's unit (shown twice, the first time early).
    #[test]
    fn a_unit_starting_at_the_next_entry_is_not_taken() {
        let (a, b) = (tagged(1), tagged(2));
        let sub = [pack(&[(0x21, 2, &a)]), pack(&[(0x20, 2, &b)])].concat();
        assert_eq!(units_at(&[0, 0x800], &sub), Some(vec![(1000, b)]));
    }

    /// M6.713: with `.idx` positions out of order, an entry's unit is looked for only up to the smallest position
    /// above its own, so an entry whose pack has no unit does not take a later entry's (the same check as the
    /// craft-captions review on #4669).
    #[test]
    fn positions_out_of_order_keep_each_unit_with_its_entry() {
        let (a, b) = (tagged(1), tagged(2));
        let sub = [
            pack(&[(0x21, 2, &a)]),
            pack(&[(0x20, 2, &b)]),
            pack(&[(0x21, 2, &a)]),
        ]
        .concat();
        assert_eq!(units_at(&[0, 0x1000, 0x800], &sub), Some(vec![(2000, b)]));
    }

    /// M6.704: entries at the same position take the units starting there in turn (before, each took the first).
    #[test]
    fn entries_in_one_pack_take_its_units_in_turn() {
        let (a, b) = (tagged(1), tagged(2));
        let sub = pack(&[(0x20, 2, &a), (0x20, 2, &b)]);
        assert_eq!(units_at(&[0, 0], &sub), Some(vec![(0, a), (1000, b)]));
    }

    /// M6.704: an entry whose unit is missing (here a `.sub` cut in its pack) is left out; before, the whole VobSub was
    /// refused. With no unit at all it still is.
    #[test]
    fn an_entry_without_its_unit_is_left_out() {
        let (a, b) = (tagged(1), tagged(2));
        let mut sub = [pack(&[(0x20, 2, &a)]), pack(&[(0x20, 2, &b)])].concat();
        sub.truncate(0x800 + 30);
        assert_eq!(units_at(&[0, 0x800], &sub), Some(vec![(0, a)]));
        assert_eq!(units_at(&[0x800], &sub), None);
    }

    /// M6.704: a PES packet whose PTS_DTS_flags are `01` (forbidden) is not read, and a unit it is part of is dropped.
    #[test]
    fn a_packet_with_forbidden_pts_flags_is_not_read() {
        let (a, b) = (tagged(1), tagged(2));
        let sub = [pack(&[(0x20, 1, &a)]), pack(&[(0x20, 2, &b)])].concat();
        assert_eq!(units_at(&[0, 0x800], &sub), Some(vec![(1000, b)]));
        let (head, tail) = a.split_at(8);
        let split = pack(&[(0x20, 2, head), (0x20, 1, tail)]);
        assert_eq!(units_at(&[0], &split), None);
    }

    /// `pack`'s first PES packet with the PTS `pts` (below 2^15) instead of 0.
    fn timed(mut pack: Vec<u8>, pts: u16) -> Vec<u8> {
        let low = ((u32::from(pts) << 1) | 1) as u16;
        pack[26..28].copy_from_slice(&low.to_be_bytes());
        pack
    }

    /// M6.709: a unit cut short (its last packet lost) is dropped when the next unit's first packet, with its own
    /// PTS, comes. Before, that packet's bytes completed the cut unit: a garbled subpicture at its time. A packet
    /// that carries the open unit's own PTS still continues it.
    #[test]
    fn a_cut_unit_does_not_take_the_next_units_bytes() {
        let (a, b) = (tagged(1), tagged(2));
        let (head, tail) = a.split_at(8);
        let cut = [
            pack(&[(0x20, 2, head)]),
            timed(pack(&[(0x20, 2, &b)]), 9000),
        ]
        .concat();
        assert_eq!(units_at(&[0, 0x800], &cut), Some(vec![(1000, b)]));
        let whole = [pack(&[(0x20, 2, head)]), pack(&[(0x20, 2, tail)])].concat();
        assert_eq!(units_at(&[0], &whole), Some(vec![(0, a)]));
    }

    /// M6.678: a VobSub from outside is hostile (AGENTS.md rule 1): its `.idx` and `.sub` variants read, decode and
    /// convert to PGS without a panic or a hang.
    #[test]
    fn hostile_vobsubs_never_panic() {
        let path = std::path::Path::new("hostile.idx");
        let (text, sub) = files("0", 3, 64);
        let convert = |text: &str, sub: &[u8]| {
            if let Ok(vobsub) = super::parse_vobsub(text, sub, path) {
                let _ = super::pgs_of(&vobsub, path, (1920, 1080));
            }
        };
        disccraft_test_support::hostile::for_each_variant(text.as_bytes(), 1500, |_, variant| {
            convert(&String::from_utf8_lossy(variant), &sub);
        });
        disccraft_test_support::hostile::for_each_variant(&sub, 1500, |_, variant| {
            convert(&text, variant);
        });
    }
}
