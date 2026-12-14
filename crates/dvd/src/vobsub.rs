//! VobSub (`.idx` + `.sub`): a DVD's own subtitles as files (the subpicture units of a DVD, their palette and their
//! times), as ffmpeg, VobSubRip and other tools write them from a disc. A DVD build passes the units through as they
//! are; only their four colour indices are moved to the title's palette ([`PaletteBuilder`]).

use std::path::{Path, PathBuf};

use crate::DvdError;

/// One stream of a VobSub: its palette (RGB), language, and subpicture units with their times (ms from the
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

/// Reads a VobSub's stream `stream` (from 0, in the file's order) from its `.idx` (and the `.sub` beside it).
///
/// # Errors
///
/// When either file cannot be read or is not VobSub, or has no such stream.
pub(crate) fn read_vobsub(idx: &Path, stream: u8) -> Result<VobSub, DvdError> {
    // Plain ASCII but for the comments and the streams' names (`alt: Français`), which tools write in the encoding of
    // their computer.
    let text = crate::sup::read_file(idx)?;
    let text = String::from_utf8_lossy(&text);
    let sub_path: PathBuf = idx.with_extension("sub");
    let sub = crate::sup::read_file(&sub_path)?;
    parse_vobsub(&text, &sub, (idx, stream))
}

/// M6.834: the subtitle streams of the VobSub `idx` that hold subtitles: the number of each (what a track names it by)
/// and the language the file gives it (a two-letter code). Empty for a file that cannot be read or is no VobSub.
#[must_use]
pub fn vobsub_streams(idx: &Path) -> Vec<(u8, Option<String>)> {
    let Ok(text) = crate::sup::read_file(idx) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&text);
    let mut streams: Vec<(Option<String>, bool)> = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("id:") {
            let language = rest
                .split(',')
                .next()
                .and_then(|code| parse_language(code.trim()));
            let language = language.map(|code| code.map(char::from).iter().collect());
            streams.push((language, false));
        } else if line.starts_with("timestamp:")
            && let Some((_, used)) = streams.last_mut()
        {
            *used = true;
        }
    }
    (0u8..=u8::MAX)
        .zip(streams)
        .filter_map(|(number, (language, used))| used.then_some((number, language)))
        .collect()
}

/// The VobSub `idx` as the units of `track` on a DVD whose frame is `frame`: at their times on its timeline, placed in
/// that frame.
///
/// # Errors
///
/// When the files cannot be read or are not VobSub.
pub(crate) fn vobsub_for_dvd(
    idx: &Path,
    frame: (u16, u16),
    track: &disccraft_project::SubtitleTrack,
) -> Result<VobSub, DvdError> {
    let mut vobsub = read_vobsub(idx, track.stream)?;
    on_timeline(&mut vobsub, track);
    units_for_dvd(&mut vobsub, frame);
    Ok(vobsub)
}

/// [`read_vobsub`] of the `.idx`'s `text` and the `.sub`'s bytes (`idx` names the file in errors): the stream
/// `wanted`, whose lines begin at the `wanted`th `id:` line and end at the next. Both come from
/// outside (AGENTS.md rule 1, M6.678): times add without overflowing, a stream index past the 32 subpicture streams
/// is refused, and each subpicture is looked for only near its file position ([`units_of`]).
fn parse_vobsub(text: &str, sub: &[u8], (idx, wanted): (&Path, u8)) -> Result<VobSub, DvdError> {
    let sub_path: PathBuf = idx.with_extension("sub");
    let mut palette = None;
    let mut size = None;
    let mut language = None;
    let mut stream: Option<u8> = None;
    let mut offset_ms = 0i64;
    // How many `id:` lines of streams before the wanted one are still to come.
    let mut before = wanted;
    let mut entries: Vec<(i64, usize)> = Vec::new();
    // In the lines of a stream before the wanted one.
    let mut skipping = false;
    for line in text.lines().map(str::trim) {
        if skipping
            && !["id:", "palette:", "size:"]
                .iter()
                .any(|kind| line.starts_with(kind))
        {
            continue;
        }
        if let Some(rest) = line.strip_prefix("palette:") {
            palette = Some(parse_palette(rest).ok_or_else(|| invalid(idx, "bad palette"))?);
        } else if let Some(rest) = line.strip_prefix("size:") {
            size = rest.trim().split_once('x').and_then(|(width, height)| {
                Some((width.trim().parse().ok()?, height.trim().parse().ok()?))
            });
        } else if let Some(rest) = line.strip_prefix("time offset:") {
            offset_ms = parse_signed_ms(rest).ok_or_else(|| invalid(idx, "bad time offset"))?;
        } else if let Some(rest) = line.strip_prefix("id:") {
            // `id: en, index: 0`.
            if stream.is_some() {
                break;
            }
            if let Some(left) = before.checked_sub(1) {
                before = left;
                skipping = true;
                continue;
            }
            skipping = false;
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
        .ok_or_else(|| match wanted.checked_add(1) {
            Some(number) if wanted > 0 => {
                invalid(idx, &format!("the file has no subtitle stream {number}"))
            }
            _ => invalid(idx, "no stream"),
        })?
        .checked_add(0x20)
        .filter(|substream| *substream <= 0x3F)
        .ok_or_else(|| invalid(idx, "bad stream index"))?;
    let units = units_of(sub, entries, substream)
        .map_err(|pos| invalid(&sub_path, &format!("no subpicture at {pos:#x}")))?;
    let units = from_the_start(units);
    Ok(VobSub {
        palette,
        language,
        units,
        size,
    })
}

/// The units in time order, from the video's first picture on (M6.809: a file whose lines are out of order, or with a
/// delay that takes the first subtitles before the start, stopped a DVD build). Of the units before the start only the
/// last can still be up at it: it is shown from there, for the time it has left.
fn from_the_start(mut units: Vec<(i64, Vec<u8>)>) -> Vec<(i64, Vec<u8>)> {
    units.sort_by_key(|(ms, _)| *ms);
    let inside = units.partition_point(|(ms, _)| *ms < 0);
    let mut kept = units.split_off(inside);
    if let Some((ms, spu)) = units.pop()
        && kept.first().is_none_or(|(next, _)| *next > 0)
        && let Some(spu) = without_the_first(&spu, ms.saturating_neg())
    {
        kept.insert(0, (0, spu));
    }
    kept
}

/// The unit without its first `ms` milliseconds; `None` when nothing is left (or it does not say when it ends).
fn without_the_first(spu: &[u8], ms: i64) -> Option<Vec<u8>> {
    let mut spu = disccraft_spu::decode_spu(spu).ok()?;
    // A stop time counts 1024 / 90000 seconds.
    let left = i64::from(spu.params.stop_delay?).saturating_sub(ms.saturating_mul(90) / 1024);
    spu.params.stop_delay = Some(u16::try_from(left).ok().filter(|left| *left > 0)?);
    spu.encode().ok()
}

/// The unit shown for `ms` milliseconds (a stop time reaches 12 minutes); `None` when it does not decode.
fn shown_for(spu: &[u8], ms: i64) -> Option<Vec<u8>> {
    let mut spu = disccraft_spu::decode_spu(spu).ok()?;
    let steps = ms.saturating_mul(90) / 1024;
    spu.params.stop_delay = Some(u16::try_from(steps.max(1)).unwrap_or(u16::MAX));
    spu.encode().ok()
}

/// M6.820: the units at their times on the timeline of `track`: moved with its clips, those in a part that was cut out
/// gone, one of which a part is left shown for that long. A unit that is whole stays byte for byte.
fn on_timeline(vobsub: &mut VobSub, track: &disccraft_project::SubtitleTrack) {
    if track.spans.is_empty() {
        return;
    }
    /// Ticks in a millisecond.
    const MS: i64 = 254_016_000;
    let tick = |ms: i64| disccraft_project::Tick(ms.saturating_mul(MS));
    let nearest = |tick: disccraft_project::Tick| tick.0.saturating_add(MS / 2) / MS;
    let units = std::mem::take(&mut vobsub.units);
    let starts: Vec<i64> = units.iter().map(|(ms, _)| *ms).collect();
    for (at, (ms, spu)) in units.into_iter().enumerate() {
        let next = starts.get(at.saturating_add(1)).copied();
        let stop = disccraft_spu::decode_spu(&spu)
            .ok()
            .and_then(|spu| spu.params.stop_delay)
            .map(|delay| ms.saturating_add(i64::from(delay) * 1024 / 90));
        // Without a stop time it shows until the next one (the last: five seconds, as on a Blu-ray).
        let end = match (stop, next) {
            (Some(stop), Some(next)) => stop.min(next),
            (Some(end), None) | (None, Some(end)) => end,
            (None, None) => ms.saturating_add(5000),
        };
        let Some((from, to)) = track.on_timeline(tick(ms), tick(end.max(ms.saturating_add(1))))
        else {
            continue;
        };
        let (from, to) = (nearest(from), nearest(to));
        let whole = to - from >= end - ms && stop.is_some();
        let spu = match whole {
            true => spu,
            false => shown_for(&spu, to - from).unwrap_or(spu),
        };
        vobsub.units.push((from, spu));
    }
}

/// The frame a VobSub's units are placed in: the file's `size:`, else a DVD's (576 lines when a unit reaches past
/// 480).
fn frame_of(size: Option<(u16, u16)>, decoded: &[&disccraft_spu::DecodedSpu]) -> (u16, u16) {
    size.unwrap_or_else(|| {
        let bottom = decoded
            .iter()
            .map(|spu| u32::from(spu.params.y) + u32::from(spu.bitmap.height))
            .max()
            .unwrap_or(0);
        (720, if bottom > 480 { 576 } else { 480 })
    })
}

/// M6.809: the units of a VobSub for a DVD whose frame is `frame`: as they are when the file is for that frame, else
/// (a PAL disc's on an NTSC one, where they lay below the picture, or the other way around) drawn anew at its size.
/// A unit that does not decode stays as it is.
pub(crate) fn units_for_dvd(vobsub: &mut VobSub, frame: (u16, u16)) {
    let decoded: Vec<Option<disccraft_spu::DecodedSpu>> = vobsub
        .units
        .iter()
        .map(|(_, spu)| disccraft_spu::decode_spu(spu).ok())
        .collect();
    let source = frame_of(vobsub.size, &decoded.iter().flatten().collect::<Vec<_>>());
    // Without its size, a file with nothing below line 480 may be for either.
    if source == frame
        || source.0 == 0
        || source.1 == 0
        || (vobsub.size.is_none() && source.1 < frame.1)
    {
        return;
    }
    let scale = (
        f64::from(frame.0) / f64::from(source.0),
        f64::from(frame.1) / f64::from(source.1),
    );
    for ((_, unit), spu) in vobsub.units.iter_mut().zip(decoded) {
        let scaled = spu.and_then(|spu| {
            let picture = scaled_picture(&spu, &spu.bitmap.pixels, scale, frame)?;
            let moved = picture.y;
            let mut bitmap = disccraft_spu::Bitmap {
                width: picture.width,
                height: picture.height,
                pixels: picture.pixels,
            };
            // Two fields: an even number of lines.
            if !bitmap.height.is_multiple_of(2) {
                bitmap.height = bitmap.height.checked_add(1)?;
                bitmap
                    .pixels
                    .extend(std::iter::repeat_n(0, usize::from(bitmap.width)));
            }
            let params = disccraft_spu::SpuParams {
                x: picture.x,
                y: picture.y.min(frame.1.saturating_sub(bitmap.height)),
                ..spu.params
            };
            crate::fit_subpicture(&mut bitmap, params.y, frame.1);
            let changes = scaled_changes(&spu.changes, scale, moved.saturating_sub(params.y));
            let scaled = disccraft_spu::DecodedSpu {
                bitmap,
                params,
                changes,
            };
            scaled.encode().ok()
        });
        if let Some(scaled) = scaled {
            *unit = scaled;
        }
    }
}

/// M6.546: a VobSub on a Blu-ray: each subpicture unit as a PGS subtitle (its four colours and contrasts as the
/// palette, its picture scaled from the VobSub's frame to the title's `frame` by the nearest pixel), written by
/// `disccraft-pgs` as the segments of display sets (90 kHz from the video's first picture). A unit that does not
/// decode is left out; one without a stop time shows until the next (at most five seconds). The times are those on the
/// timeline of `track` ([`on_timeline`]).
///
/// # Errors
///
/// When the files cannot be read, or the subtitles cannot be written as PGS.
pub(crate) fn vobsub_as_pgs(
    idx: &Path,
    (width, height): (u16, u16),
    track: &disccraft_project::SubtitleTrack,
) -> Result<Vec<crate::PgSegment>, DvdError> {
    let mut vobsub = read_vobsub(idx, track.stream)?;
    on_timeline(&mut vobsub, track);
    pgs_of(&vobsub, idx, (width, height))
}

/// [`vobsub_as_pgs`] of a VobSub already read (`idx` names the file in errors).
fn pgs_of(
    vobsub: &VobSub,
    idx: &Path,
    (width, height): (u16, u16),
) -> Result<Vec<crate::PgSegment>, DvdError> {
    // Each unit's time, what it is and what it shows one after another.
    let decoded: Vec<(i64, disccraft_spu::DecodedSpu, Vec<disccraft_spu::Look>)> = vobsub
        .units
        .iter()
        .filter_map(|(ms, unit)| {
            let spu = disccraft_spu::decode_spu(unit).ok()?;
            let looks = disccraft_spu::decode_looks(unit).ok()?;
            Some((ms.saturating_mul(90), spu, looks))
        })
        .collect();
    let (source_width, source_height) = frame_of(
        vobsub.size,
        &decoded.iter().map(|(_, spu, _)| spu).collect::<Vec<_>>(),
    );
    if source_width == 0 || source_height == 0 {
        return Err(invalid(idx, "bad size"));
    }
    let sx = f64::from(width) / f64::from(source_width);
    let sy = f64::from(height) / f64::from(source_height);
    let scale = (sx, sy);
    let mut subtitles = Vec::with_capacity(decoded.len());
    for (at, (start, spu, looks)) in decoded.iter().enumerate() {
        let Ok(start_90k) = u64::try_from(*start) else {
            continue;
        };
        let next = decoded
            .get(at + 1)
            .and_then(|(next, _, _)| u64::try_from(*next).ok());
        let shown = spu
            .params
            .stop_delay
            .map_or(5 * 90_000, |delay| u64::from(delay) * 1024);
        let end = next.map_or(start_90k + shown, |next| next.min(start_90k + shown));
        // Its first look is there from its start on, which need not be the unit's time.
        let times: Vec<u64> = looks
            .iter()
            .map(|look| start_90k + u64::from(look.delay) * 1024)
            .collect();
        let begins = times.first().copied().unwrap_or(start_90k);
        if end <= begins {
            continue;
        }
        let until = next.map_or(end, |next| end.min(next.saturating_sub(NEXT_DECODED)));
        let steps = palette_steps(&times, until);
        // One that has no time to show what it shows the longest (the next one cuts its fade short) is that from its start.
        let has_time = steps.iter().any(|(_, look)| {
            looks.get(*look).is_some_and(|look| {
                (look.colors, look.alpha) == (spu.params.colors, spu.params.alpha)
                    && look.changes == spu.changes
            })
        });
        let changing = (steps.len() > 1 && has_time)
            .then(|| changing_subtitle(spu, looks, &vobsub.palette, scale, (width, height)))
            .flatten();
        let (subtitle, palettes) = match changing {
            Some(changing) => changing,
            None => match scaled_subtitle(spu, &vobsub.palette, scale, (width, height)) {
                Some(subtitle) => (subtitle, Vec::new()),
                None => continue,
            },
        };
        let steps = steps
            .into_iter()
            .skip(1)
            .filter_map(|(at, look)| {
                let palette = palettes.get(look)?.clone();
                Some(disccraft_pgs::PaletteStep { at, palette })
            })
            .collect::<Vec<_>>();
        let subtitle = disccraft_pgs::Subtitle {
            start: begins,
            end,
            ..subtitle
        };
        subtitles.push((subtitle, steps));
    }
    let segments = disccraft_pgs::encode_changing_subtitles(&subtitles, width, height)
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

/// The least time (90 kHz) between two palettes of a subtitle: a picture's at 23.976 a second, the slowest video.
const PALETTE_STEP: u64 = 3754;
/// How long before a subtitle starts (90 kHz) the one before it stays as it is: a player clears the screen and decodes
/// the next one then ([`disccraft_pgs::time_display_sets`]).
const NEXT_DECODED: u64 = 9000;

/// M6.943: when a subtitle's looks, which begin at `times` (in their order), are shown: the time and the number of each,
/// at least [`PALETTE_STEP`] apart. One that comes too soon waits, and is left out when the one after it begins by
/// then; none but the first begins at `until` or later.
fn palette_steps(times: &[u64], until: u64) -> Vec<(u64, usize)> {
    let mut steps: Vec<(u64, usize)> = Vec::new();
    for (look, time) in times.iter().enumerate() {
        match steps.last_mut() {
            Some((begins, waiting)) if *time < *begins => *waiting = look,
            Some((begins, _)) => {
                let at = begins.saturating_add(PALETTE_STEP).max(*time);
                steps.push((at, look));
            }
            None => steps.push((*time, look)),
        }
    }
    let late = steps.iter().skip(1).position(|(at, _)| *at >= until);
    steps.truncate(late.map_or(steps.len(), |late| late.saturating_add(1)));
    steps
}

/// M6.943: a unit that changes its colours while it is up, as a PGS subtitle (no times yet) with the palette of each of
/// its `looks`: what shows the same in all of them is one entry. `None` when that takes more entries than a palette has.
fn changing_subtitle(
    spu: &disccraft_spu::DecodedSpu,
    looks: &[disccraft_spu::Look],
    palette: &[[u8; 3]; 16],
    scale: (f64, f64),
    frame: (u16, u16),
) -> Option<(
    disccraft_pgs::Subtitle,
    Vec<Vec<disccraft_pgs::PaletteEntry>>,
)> {
    /// The last entry is kept free, as a whole palette's usual transparent one.
    const MOST: usize = 255;
    // What each entry shows in the looks so far. The first one is nothing at all (around the picture), the second one
    // the picture's, until its pixels are told apart.
    let mut entries: Vec<Vec<u8>> = vec![Vec::new(); 2];
    let mut pixels = vec![1_u8; spu.bitmap.pixels.len()];
    let mut now = spu.clone();
    for look in looks {
        (now.params.colors, now.params.alpha) = (look.colors, look.alpha);
        now.changes.clone_from(&look.changes);
        let mut found: Vec<Option<u8>> = vec![None; 1 << 16];
        let mut next = vec![[entries.first()?.as_slice(), &[0]].concat()];
        for (pixel, shown) in pixels.iter_mut().zip(now.shown()) {
            // What has no contrast is nothing, whatever its colour.
            let shown = if shown & 15 == 0 { 0 } else { shown };
            let same = found.get_mut(usize::from(*pixel) << 8 | usize::from(shown))?;
            let entry = match *same {
                Some(entry) => entry,
                None => {
                    let entry = u8::try_from(next.len())
                        .ok()
                        .filter(|_| next.len() < MOST)?;
                    next.push([entries.get(usize::from(*pixel))?.as_slice(), &[shown]].concat());
                    *same.insert(entry)
                }
            };
            *pixel = entry;
        }
        entries = next;
    }
    let picture = scaled_picture(spu, &pixels, scale, frame)?;
    let palettes = (0..looks.len())
        .map(|look| {
            (0u8..)
                .zip(&entries)
                .filter_map(|(id, shown)| {
                    Some(palette_entry(palette, id, *shown.get(look)?, frame))
                })
                .collect()
        })
        .collect::<Vec<Vec<_>>>();
    let subtitle = disccraft_pgs::Subtitle {
        forced: spu.params.forced,
        start: 0,
        end: 0,
        x: picture.x,
        y: picture.y,
        width: picture.width,
        height: picture.height,
        pixels: picture.pixels,
        palette: palettes.first()?.clone(),
    };
    Some((subtitle, palettes))
}

/// The palette entry `id` on a Blu-ray's `frame` of what a pixel shows ([`disccraft_spu::DecodedSpu::shown`]): its colour
/// in the VobSub's `palette`, its contrast as the alpha.
fn palette_entry(
    palette: &[[u8; 3]; 16],
    id: u8,
    shown: u8,
    frame: (u16, u16),
) -> disccraft_pgs::PaletteEntry {
    let [r, g, b] = palette
        .get(usize::from(shown >> 4))
        .copied()
        .unwrap_or([0, 0, 0]);
    disccraft_pgs::rgba_to_entry(id, [r, g, b, (shown & 15) * 17], frame.1)
}

/// A subpicture's picture for another frame.
struct ScaledPicture {
    x: u16,
    y: u16,
    width: u16,
    height: u16,
    pixels: Vec<u8>,
}

/// M6.833: the colour changes of a unit whose picture is scaled by `(sx, sy)` ([`scaled_picture`]) and then moved up
/// by `up` lines: each line and column of the new picture changes as the one it is taken from.
fn scaled_changes(
    changes: &[disccraft_spu::LineChange],
    (sx, sy): (f64, f64),
    up: u16,
) -> Vec<disccraft_spu::LineChange> {
    // The first line (or column) whose centre lies at or after the start of `from`. `as` saturates.
    let start = |from: f64, scale: f64| (from * scale - 0.5).ceil().max(0.0) as u16;
    changes
        .iter()
        .filter_map(|change| {
            let first = start(f64::from(change.first), sy);
            let last = start(f64::from(change.last) + 1.0, sy).checked_sub(1)?;
            let columns = change.columns.iter().map(|column| {
                let mut column = column.clone();
                column.column = start(f64::from(column.column), sx);
                column
            });
            (first <= last).then(|| disccraft_spu::LineChange {
                first: first.saturating_sub(up),
                last: last.saturating_sub(up),
                columns: columns.collect(),
            })
        })
        .collect()
}

/// A decoded subpicture unit's picture (`pixels`, one byte each) scaled by `(sx, sy)` by the nearest pixel and kept
/// inside the `frame`. `None` for a picture with nothing left.
fn scaled_picture(
    spu: &disccraft_spu::DecodedSpu,
    source: &[u8],
    (sx, sy): (f64, f64),
    (width, height): (u16, u16),
) -> Option<ScaledPicture> {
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
                    source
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
    Some(ScaledPicture {
        x: u16::try_from(x).ok()?,
        y: u16::try_from(y).ok()?,
        width: u16::try_from(out_width).ok()?,
        height: u16::try_from(out_height).ok()?,
        pixels,
    })
}

/// A decoded subpicture unit as a PGS subtitle (no times yet): its [`scaled_picture`], its four values the palette
/// entries 0 to 3 (each value's colour of the VobSub's `palette`, its contrast as the alpha). In a unit that changes
/// its colours inside the picture (M6.833) each colour and contrast it shows is an entry.
fn scaled_subtitle(
    spu: &disccraft_spu::DecodedSpu,
    palette: &[[u8; 3]; 16],
    scale: (f64, f64),
    frame: (u16, u16),
) -> Option<disccraft_pgs::Subtitle> {
    let (picture, shown) = if spu.changes.is_empty() {
        let shown =
            |value: usize| (spu.params.colors[value] & 15) << 4 | spu.params.alpha[value].min(15);
        let picture = scaled_picture(spu, &spu.bitmap.pixels, scale, frame)?;
        (picture, [0, 1, 2, 3].map(shown).to_vec())
    } else {
        let mut picture = scaled_picture(spu, &spu.shown(), scale, frame)?;
        // What has no contrast is one entry, whatever its colour: at most 1 + 16 x 15 of the 255.
        let visible = |shown: u8| if shown & 15 == 0 { 0 } else { shown };
        let shown: std::collections::BTreeSet<u8> =
            picture.pixels.iter().map(|shown| visible(*shown)).collect();
        let shown: Vec<u8> = shown.into_iter().collect();
        for pixel in &mut picture.pixels {
            let entry = shown.binary_search(&visible(*pixel)).unwrap_or(0);
            *pixel = u8::try_from(entry).unwrap_or(0);
        }
        (picture, shown)
    };
    let entries = (0u8..)
        .zip(shown)
        .map(|(value, shown)| palette_entry(palette, value, shown, frame))
        .collect();
    Some(disccraft_pgs::Subtitle {
        forced: spu.params.forced,
        start: 0,
        end: 0,
        x: picture.x,
        y: picture.y,
        width: picture.width,
        height: picture.height,
        pixels: picture.pixels,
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

/// Where a subpicture unit names its four colours, so that they can be moved to other palette entries: the two bytes
/// of each SET_COLOR command (`0x03`), and those of each change inside the picture (CHG_COLCON, `0x07`; M6.833: a
/// player showed the changed part in whatever the title's palette had at the numbers of the old one).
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
                    let end = p + usize::from(u16::from_be_bytes([len[0], len[1]])).max(2);
                    let area = spu.get(p..end.min(spu.len())).unwrap_or_default();
                    let changed = disccraft_spu::changed_color_positions(area);
                    positions.extend(changed.into_iter().map(|at| p + at));
                    p = end;
                }
                _ => break,
            }
        }
        dcsq = next;
    }
    positions
}

/// A title's palette (16 entries, `00 Y Cr Cb`) built from the colours its subtitles use: the fixed entries of the
/// colour groups that drawn text is in, then each VobSub's colours, the same colour sharing an entry.
///
/// M6.822: when the subtitles have more than 16 colours together (tracks of several discs, speakers in colours of
/// their own), what comes after the palette is full takes the nearest colour there is; the title was refused before.
#[derive(Debug, Clone)]
pub(crate) struct PaletteBuilder {
    entries: [u32; 16],
    /// Which entries a subtitle uses.
    taken: [bool; 16],
}

impl PaletteBuilder {
    /// The first entry after those of drawn text: black, then fill, stroke and anti-alias of the three colour groups.
    const AFTER_TEXT: usize = 10;

    /// With the entries of the title's colour set table that drawn text in `groups` uses (black and three a group).
    pub(crate) fn new(text: [u32; 16], groups: [bool; 3]) -> Self {
        if groups == [false; 3] {
            return Self {
                entries: [0x0010_8080; 16],
                taken: [false; 16],
            };
        }
        let mut taken = [false; 16];
        for (index, taken) in taken.iter_mut().enumerate() {
            *taken = match index.checked_sub(1) {
                None => true,
                Some(entry) => groups.get(entry / 3).copied().unwrap_or(false),
            };
        }
        Self {
            entries: text,
            taken,
        }
    }

    /// The 16 entries (unused ones black, or a colour group's that no subtitle is in).
    pub(crate) fn palette(&self) -> [u32; 16] {
        self.entries
    }

    /// The 16 entries as RGB.
    pub(crate) fn rgb(&self) -> [[u8; 3]; 16] {
        self.entries.map(|entry| {
            let [_, y, cr, cb] = entry.to_be_bytes();
            let [r, g, b, _] = crate::pgs_spu::rgba([y, cr, cb, 255], false);
            [r, g, b]
        })
    }

    /// Moves `spu`'s colour indices (into `source`, a VobSub's RGB palette) to this palette's entries.
    pub(crate) fn remap(&mut self, spu: &mut [u8], source: &[[u8; 3]; 16]) {
        for pos in colour_positions(spu) {
            let Some(bytes) = spu.get_mut(pos..pos + 2) else {
                continue;
            };
            let nibbles = [bytes[0] >> 4, bytes[0] & 15, bytes[1] >> 4, bytes[1] & 15];
            let mapped = nibbles.map(|index| self.entry_for(ycrcb(source[usize::from(index)])));
            bytes[0] = (mapped[0] << 4) | mapped[1];
            bytes[1] = (mapped[2] << 4) | mapped[3];
        }
    }

    /// The entry of `colour`: the one that has it, else a free one (those of the colour groups last), else the
    /// nearest.
    fn entry_for(&mut self, colour: u32) -> u8 {
        let distance = |entry: u32| -> u32 {
            [16, 8, 0]
                .into_iter()
                .map(|shift| {
                    ((entry >> shift) & 255)
                        .abs_diff((colour >> shift) & 255)
                        .pow(2)
                })
                .sum()
        };
        let free = |index: &usize| !self.taken[*index];
        let text = self.taken.contains(&true) && self.taken[0];
        let first = if text { Self::AFTER_TEXT } else { 0 };
        let index = (0..16)
            .find(|index| self.entries[*index] == colour)
            .or_else(|| (first..16).chain(0..first).find(free))
            .or_else(|| (0..16).min_by_key(|index| distance(self.entries[*index])))
            .unwrap_or(0);
        if !self.taken[index] {
            self.entries[index] = colour;
            self.taken[index] = true;
        }
        u8::try_from(index).unwrap_or(0)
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
    use super::{
        PaletteBuilder, VobSub, colour_positions, from_the_start, parse_palette, parse_signed_ms,
        read_units, read_vobsub, units_for_dvd,
    };

    /// A subpicture of `lines` lines at `y`, shown for `steps` of 1024 / 90000 seconds.
    fn drawn(y: u16, lines: u16, steps: u16) -> Vec<u8> {
        disccraft_spu::encode_spu(
            &disccraft_spu::Bitmap {
                width: 40,
                height: lines,
                pixels: vec![1; 40 * usize::from(lines)],
            },
            &disccraft_spu::SpuParams {
                x: 300,
                y,
                colors: [0, 1, 2, 3],
                alpha: [0, 15, 15, 15],
                forced: true,
                stop_delay: Some(steps),
            },
        )
        .unwrap()
    }

    /// A track that shows its whole file at its own times.
    fn whole_file() -> disccraft_project::SubtitleTrack {
        disccraft_project::SubtitleTrack {
            stream: 0,
            asset: disccraft_project::AssetId(1),
            language: String::new(),
            group: 0,
            spans: Vec::new(),
        }
    }

    /// M6.820: after the first five seconds of the timeline were trimmed off, the units before them are gone, the one
    /// that is up there is shown for the time it has left, and the others are five seconds earlier, byte for byte.
    #[test]
    fn a_vobsub_follows_its_timelines_trimmed_head() {
        // 88 steps are 1.001 seconds.
        let unit = drawn(400, 30, 88);
        let units = |track: &disccraft_project::SubtitleTrack| {
            let mut vobsub = VobSub {
                palette: [[0; 3]; 16],
                language: None,
                units: [1000, 4500, 9000].map(|ms| (ms, unit.clone())).to_vec(),
                size: None,
            };
            super::on_timeline(&mut vobsub, track);
            vobsub.units
        };
        let mut track = whole_file();
        assert_eq!(units(&track).len(), 3);
        let seconds = |count: i64| disccraft_project::Tick(count * 254_016_000_000);
        track.spans = vec![disccraft_project::SubtitleSpan {
            start: seconds(5),
            end: None,
            offset: seconds(-5),
        }];
        let trimmed = units(&track);
        assert_eq!(trimmed.len(), 2);
        assert_eq!(trimmed[0].0, 0);
        let first = disccraft_spu::decode_spu(&trimmed[0].1).unwrap();
        // 0.501 seconds.
        assert_eq!(first.params.stop_delay, Some(44));
        assert_eq!(first.params.y, 400);
        assert_eq!(trimmed[1], (4000, unit.clone()));
    }

    /// M6.809: a PAL disc's subtitles on an NTSC DVD lay below its 480 lines; they are scaled to the disc's frame, and
    /// those of the disc's own frame stay byte for byte.
    #[test]
    fn a_vobsub_of_the_other_standard_is_scaled_to_the_dvds_frame() {
        let placed = |size, units: &[Vec<u8>], frame| {
            let mut vobsub = VobSub {
                palette: [[0; 3]; 16],
                language: None,
                units: units.iter().map(|unit| (0, unit.clone())).collect(),
                size,
            };
            units_for_dvd(&mut vobsub, frame);
            let places: Vec<(u16, u16)> = vobsub
                .units
                .iter()
                .map(|(_, unit)| {
                    let spu = disccraft_spu::decode_spu(unit).unwrap();
                    assert!(spu.params.forced && spu.params.stop_delay == Some(100));
                    assert_eq!((spu.params.x, spu.bitmap.width), (300, 40));
                    (spu.params.y, spu.bitmap.height)
                })
                .collect();
            let same = vobsub.units.iter().map(|(_, unit)| unit).eq(units);
            (places, same)
        };
        let (pal, ntsc) = ((720, 576), (720, 480));
        let low = [drawn(504, 36, 100)];
        assert_eq!(placed(Some(pal), &low, ntsc), (vec![(420, 30)], false));
        assert_eq!(placed(Some(pal), &low, pal), (vec![(504, 36)], true));
        // Without a size, only lines past the 480th say that it is PAL.
        assert_eq!(placed(None, &low, ntsc), (vec![(420, 30)], false));
        let high = [drawn(400, 30, 100)];
        assert_eq!(placed(None, &high, pal), (vec![(400, 30)], true));
        assert_eq!(placed(Some(ntsc), &high, pal), (vec![(480, 36)], false));
    }

    /// M6.809: lines out of order and times before the start (a delay in the file) stopped a DVD build.
    #[test]
    fn units_are_put_in_order_from_the_start() {
        // 88 steps are 1.001 seconds.
        let unit = drawn(400, 30, 88);
        let times = |times: &[i64]| -> Vec<(i64, u16)> {
            from_the_start(times.iter().map(|ms| (*ms, unit.clone())).collect())
                .iter()
                .map(|(ms, unit)| {
                    let spu = disccraft_spu::decode_spu(unit).unwrap();
                    assert_eq!((spu.params.y, spu.bitmap.height), (400, 30));
                    (*ms, spu.params.stop_delay.unwrap())
                })
                .collect()
        };
        assert_eq!(
            times(&[3000, 1000, 2000]),
            [(1000, 88), (2000, 88), (3000, 88)]
        );
        assert_eq!(times(&[-5000, -1500, 4000]), [(4000, 88)]);
        // One half of a second is 43 steps.
        assert_eq!(times(&[-5000, -500, 4000]), [(0, 45), (4000, 88)]);
        assert_eq!(times(&[-500, 0, 4000]), [(0, 88), (4000, 88)]);
        assert_eq!(times(&[-500]), [(0, 45)]);
        assert!(times(&[]).is_empty());
    }

    /// M6.809: a stream's name in the encoding of the computer that wrote the file made the `.idx` unreadable.
    #[test]
    fn an_idx_with_a_name_in_an_older_encoding_is_read() {
        let folder = disccraft_test_support::TempDir::new("vobsub-name").unwrap();
        let idx = folder.path().join("names.idx");
        let (text, sub) = files("0", 1, 0);
        let mut bytes = b"# alt: Fran\xE7ais\n".to_vec();
        bytes.extend_from_slice(text.as_bytes());
        std::fs::write(&idx, bytes).unwrap();
        std::fs::write(idx.with_extension("sub"), sub).unwrap();
        assert_eq!(read_vobsub(&idx, 0).unwrap().units.len(), 1);
    }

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
        let mut builder = PaletteBuilder::new(table, [true, false, false]);
        builder.remap(&mut unit, &source);
        // White and black are the text entries 1 and 0; red is new, after the ten text entries (10); the other
        // white shares entry 1.
        assert_eq!(&unit[13..15], &[0x10, 0xA1]);
        assert_eq!(&unit[..13], &spu()[..13]);
        assert_eq!(builder.palette()[10], super::ycrcb([255, 0, 0]));
    }

    /// M6.822: text and VobSubs with more than 16 colours together refused the DVD.
    #[test]
    fn more_than_sixteen_colours_take_the_nearest() {
        // `count` units of four colours each, all different.
        let colour = |n: u8| [n.wrapping_mul(67), n.wrapping_mul(29), 255 - n * 3];
        let mut builder = PaletteBuilder::new(
            crate::source::subtitle_palette(&disccraft_project::SubtitleColorSet::default()),
            [false, true, false],
        );
        let text = builder.palette();
        let mut shown = Vec::new();
        for unit in 0..6u8 {
            let mut source = [[0; 3]; 16];
            for (index, entry) in source.iter_mut().enumerate() {
                *entry = colour(unit * 4 + index as u8 % 4);
            }
            let mut spu = spu();
            builder.remap(&mut spu, &source);
            shown.push((source, spu));
        }
        let palette = builder.palette();
        // The group that text is in keeps its entries.
        assert_eq!(palette[0], text[0]);
        assert_eq!(palette[4..7], text[4..7]);
        for (unit, (source, spu)) in shown.iter().enumerate() {
            let written = [spu[13] >> 4, spu[13] & 15, spu[14] >> 4, spu[14] & 15];
            for (entry, index) in written.into_iter().zip([1usize, 2, 3, 4]) {
                let wanted = super::ycrcb(source[index]);
                let there = palette[usize::from(entry)];
                // Twelve entries are free: the first three units have their own colours, the others the nearest.
                if unit < 3 {
                    assert_eq!(there, wanted, "unit {unit}");
                } else {
                    let far = |entry: u32| -> u32 {
                        (0..3)
                            .map(|n| {
                                ((entry >> (n * 8)) & 255)
                                    .abs_diff((wanted >> (n * 8)) & 255)
                                    .pow(2)
                            })
                            .sum()
                    };
                    assert!(palette.iter().all(|other| far(there) <= far(*other)));
                }
            }
        }
    }

    /// M6.833: a unit whose colours change inside the picture (CHG_COLCON, a word in another colour): a DVD showed
    /// the changed part in whatever the title's palette had at the old numbers, and a Blu-ray left the subtitle out.
    /// On both, every pixel has the colour and the contrast that the file gives it; also in a frame of another size
    /// and for a part of its time.
    #[test]
    fn colours_that_change_inside_a_picture_are_the_files() {
        let mut source = [[0u8; 3]; 16];
        (source[3], source[7], source[12]) = ([255, 255, 255], [200, 30, 30], [30, 30, 200]);
        let column = |column, color, contrast| disccraft_spu::ColumnChange {
            column,
            colors: [0, color, 0, 0],
            alpha: [0, contrast, 0, 0],
        };
        // 40 x 10 at (100, 400), white but for lines 403 to 406: red from column 110 on, half blue from 130 on.
        let mut unit = disccraft_spu::decode_spu(&drawn(400, 10, 100)).unwrap();
        (unit.params.x, unit.params.colors) = (100, [0, 3, 0, 0]);
        unit.params.alpha = [0, 15, 0, 0];
        unit.changes = vec![disccraft_spu::LineChange {
            first: 403,
            last: 406,
            columns: vec![column(110, 7, 15), column(130, 12, 8)],
        }];
        // The middle of a pixel, in the file's frame.
        let wanted = |x: f64, y: f64| -> ([u8; 3], u8) {
            match ((403.0..407.0).contains(&y), x) {
                (true, 130.0..) => ([30, 30, 200], 8),
                (true, 110.0..) => ([200, 30, 30], 15),
                _ => ([255, 255, 255], 15),
            }
        };
        let vobsub = || VobSub {
            palette: source,
            language: None,
            units: vec![(1000, unit.encode().unwrap())],
            size: Some((720, 576)),
        };
        let mut part = whole_file();
        part.spans = vec![disccraft_project::SubtitleSpan {
            start: disccraft_project::Tick(254_016_000_000 * 3 / 2),
            end: None,
            offset: disccraft_project::Tick(0),
        }];

        // A DVD: the colour numbers are the title palette's, where the file's colours stand.
        for (frame, track) in [
            ((720, 576), whole_file()),
            ((720, 480), whole_file()),
            ((720, 576), part),
        ] {
            let mut found = vobsub();
            super::on_timeline(&mut found, &track);
            units_for_dvd(&mut found, frame);
            let mut builder = PaletteBuilder::new([0x0010_8080; 16], [false; 3]);
            let bytes = &mut found.units[0].1;
            builder.remap(bytes, &source);
            let palette = builder.palette();
            let shown = disccraft_spu::decode_spu(bytes).unwrap();
            let sy = f64::from(frame.1) / 576.0;
            for (at, pixel) in shown.shown().into_iter().enumerate() {
                let column = at % usize::from(shown.bitmap.width) + usize::from(shown.params.x);
                let line = at / usize::from(shown.bitmap.width) + usize::from(shown.params.y);
                let middle = (line as f64 + 0.5) / sy;
                // What the fields' even number of lines adds below is empty.
                if middle >= 410.0 {
                    continue;
                }
                let (colour, contrast) = wanted(column as f64 + 0.5, middle);
                let entry = palette[usize::from(pixel >> 4)];
                assert_eq!(
                    (entry, pixel & 15),
                    (super::ycrcb(colour), contrast),
                    "{column} {line}"
                );
            }
        }

        // A Blu-ray: 8/3 as wide, 15/8 as high.
        let frame = (1920, 1080);
        let segments = super::pgs_of(&vobsub(), std::path::Path::new("a.idx"), frame).unwrap();
        let screens = crate::pgs_spu::screens(&segments);
        assert_eq!(screens.len(), 1);
        let picture =
            crate::pgs_spu::screen(&segments[screens[0].segments.clone()], frame).unwrap();
        assert_eq!((picture.width, picture.height), (108, 19));
        for (at, pixel) in picture.rgba.iter().enumerate() {
            let column = at % usize::from(picture.width) + usize::from(picture.x);
            let line = at / usize::from(picture.width) + usize::from(picture.y);
            let (colour, contrast) = wanted(
                (column as f64 + 0.5) * 3.0 / 8.0,
                (line as f64 + 0.5) * 8.0 / 15.0,
            );
            let outside = !(100.0..140.0).contains(&((column as f64 + 0.5) * 3.0 / 8.0));
            if outside {
                assert_eq!(pixel[3], 0);
                continue;
            }
            let near = pixel.iter().zip(colour).all(|(a, b)| a.abs_diff(b) <= 4);
            assert!(
                near && pixel[3] == contrast * 17,
                "{column} {line} {pixel:?}"
            );
        }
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
        let segments = super::vobsub_as_pgs(&path, (1920, 1080), &whole_file()).unwrap();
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

    /// `unit` with more control sequences, each a time and its commands (without their end), in front of the last one: the
    /// one that stops it.
    fn with_sequences(unit: &[u8], more: &[(u16, &[u8])]) -> Vec<u8> {
        let number = |at: usize| usize::from(u16::from_be_bytes([unit[at], unit[at + 1]]));
        let first = number(2);
        let last = number(first + 2);
        let mut bytes = unit[..last].to_vec();
        let mut before = first;
        let stop = (
            u16::from_be_bytes([unit[last], unit[last + 1]]),
            &[2_u8][..],
        );
        for (delay, commands) in more.iter().copied().chain([stop]) {
            let at = bytes.len();
            let at_bytes = u16::try_from(at).unwrap().to_be_bytes();
            bytes[before + 2..before + 4].copy_from_slice(&at_bytes);
            bytes.extend(delay.to_be_bytes());
            bytes.extend(at_bytes);
            bytes.extend(commands);
            bytes.push(0xFF);
            before = at;
        }
        let size = u16::try_from(bytes.len()).unwrap().to_be_bytes();
        bytes[..2].copy_from_slice(&size);
        bytes
    }

    /// The compositions of PGS segments: the time, whether the palette alone changes, the count of objects and the
    /// contrasts of the palette that comes with each (by their entries' numbers).
    fn compositions(segments: &[crate::PgSegment]) -> Vec<(i64, bool, u8, Vec<u8>)> {
        let mut found: Vec<(i64, bool, u8, Vec<u8>)> = Vec::new();
        for segment in segments {
            match segment.data[0] {
                0x16 => found.push((
                    segment.pts,
                    segment.data[11] == 0x80,
                    segment.data[13],
                    Vec::new(),
                )),
                0x14 => {
                    found.last_mut().unwrap().3 =
                        segment.data[5..].chunks(5).map(|entry| entry[4]).collect();
                }
                _ => {}
            }
        }
        found
    }

    /// M6.943: a unit that fades in and out keeps its steps on a Blu-ray, as palettes of the one picture: at their times,
    /// a picture apart at least, and none so close to the next subtitle that it would still be there when that one is
    /// decoded. It was shown at once, in the contrast it had the longest, and gone at once.
    #[test]
    fn a_unit_that_fades_keeps_its_steps_as_pgs() {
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
            alpha: [0, 0, 0, 0],
            forced: false,
            stop_delay: Some(90),
        };
        let unit = disccraft_spu::encode_spu(&bitmap, &params).unwrap();
        // SET_CONTR's arguments: the two emphasis values, the pattern's (1) and the background's contrast. The outline
        // (value 2) is half as strong.
        let fading = with_sequences(
            &unit,
            &[
                (4, &[4, 0x02, 0x50]),
                (8, &[4, 0x05, 0xA0]),
                (12, &[4, 0x07, 0xF0]),
                // Two within a picture's time: the first one is left out.
                (80, &[4, 0x05, 0xA0]),
                (82, &[4, 0x02, 0x50]),
                (83, &[4, 0x01, 0x20]),
            ],
        );
        let vobsub = |times: &[i64]| super::VobSub {
            size: Some((720, 480)),
            palette: std::array::from_fn(|at| if at == 1 { [255; 3] } else { [0; 3] }),
            language: None,
            units: times.iter().map(|ms| (*ms, fading.clone())).collect(),
        };
        let path = std::path::Path::new("movie.idx");
        let segments = super::pgs_of(&vobsub(&[2000]), path, (1920, 1080)).unwrap();
        let (one, step) = (180_000_i64, 1024_i64);
        // The entries: nothing, the letters, their outline.
        assert_eq!(
            compositions(&segments),
            [
                (one, false, 1, vec![0, 0, 0]),
                (one + 4 * step, true, 1, vec![0, 5 * 17, 2 * 17]),
                (one + 8 * step, true, 1, vec![0, 10 * 17, 5 * 17]),
                (one + 12 * step, true, 1, vec![0, 15 * 17, 7 * 17]),
                (one + 80 * step, true, 1, vec![0, 10 * 17, 5 * 17]),
                (one + 80 * step + 3754, true, 1, vec![0, 2 * 17, 17]),
                (one + 90 * step, false, 0, vec![]),
            ]
        );
        // One picture, however many steps.
        let pictures = segments.iter().filter(|one| one.data[0] == 0x15);
        assert_eq!(pictures.count(), 1);
        // The next one starts when it stops: the fade ends a tenth of a second before.
        let next = 2000 + 90 * 1024 / 90;
        let segments = super::pgs_of(&vobsub(&[2000, next]), path, (1920, 1080)).unwrap();
        let shown = compositions(&segments);
        assert_eq!((shown[3].0, shown[4].0), (one + 12 * step, one + 80 * step));
        assert_eq!((shown[5].0, shown[5].1), (next * 90, false));
        // It starts before this one has faded in: what it shows the longest is there from its start.
        let segments = super::pgs_of(&vobsub(&[2000, 2150]), path, (1920, 1080)).unwrap();
        let shown = compositions(&segments);
        assert_eq!(shown[0].3[1..3], [15 * 17, 7 * 17]);
        assert_eq!((shown[1].0, shown[1].1), (2150 * 90, false));
    }

    /// M6.943: the looks of a unit that would be up for less than a picture are passed over, its last one is not.
    #[test]
    fn palettes_are_a_picture_apart() {
        let steps = |times: &[u64], until| super::palette_steps(times, until);
        assert_eq!(steps(&[], 100), []);
        assert_eq!(steps(&[7], 0), [(7, 0)]);
        assert_eq!(
            steps(&[0, 1024, 2048, 3072, 4096, 90_000], 100_000),
            [(0, 0), (3754, 3), (7508, 4), (90_000, 5)]
        );
        assert_eq!(steps(&[0, 5000, 10_000], 10_000), [(0, 0), (5000, 1)]);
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
        let segments = super::vobsub_as_pgs(&path, (1920, 1080), &whole_file()).unwrap();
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
        let vobsub = super::read_vobsub(&path, 0).unwrap();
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

    /// M6.834: a disc's subtitles in several languages are one `.idx`, a stream each; only the first was read. Every
    /// one of them has its own pictures, times and delay; a stream without subtitles is not offered.
    #[test]
    fn every_language_of_a_vobsub_is_read() {
        let dir = disccraft_test_support::TempDir::new("vobsub-languages").unwrap();
        let path = dir.path().join("film.idx");
        let units = [drawn(400, 10, 100), drawn(300, 20, 50)];
        // Each unit in a pack of its own, the second stream's first.
        let mut sub = pack(&[(0x22, 0, &units[1])]);
        let second = sub.len();
        sub.extend(pack(&[(0x20, 0, &units[0])]));
        let colours = ["000000"; 16].join(", ");
        let text = format!(
            "time offset: 00:00:01:000\npalette: {colours}\n\
             id: en, index: 0\ntimestamp: 00:00:02:000, filepos: {second:09x}\n\
             id: de, index: 1\n\
             id: fr, index: 2\ndelay: 00:00:00:500\ntimestamp: 00:00:04:000, filepos: 000000000\n\
             timestamp: 00:00:09:000, filepos: ffffffffff\n"
        );
        std::fs::write(&path, &text).unwrap();
        std::fs::write(path.with_extension("sub"), &sub).unwrap();
        let streams = super::vobsub_streams(&path);
        assert_eq!(
            streams,
            [(0, Some("en".to_owned())), (2, Some("fr".to_owned()))]
        );
        let read = |stream| read_vobsub(&path, stream);
        assert_eq!(read(0).unwrap().units, [(3000, units[0].clone())]);
        let french = read(2).unwrap();
        assert_eq!(french.units, [(5500, units[1].clone())]);
        assert_eq!(french.language, Some(*b"fr"));
        assert_eq!(read(1).unwrap().units, []);
        for missing in [3, 255] {
            assert!(read(missing).is_err());
        }
        assert!(super::vobsub_streams(std::path::Path::new("none.idx")).is_empty());
    }

    /// M6.678: a stream index past the 32 subpicture streams is refused (0x20 + 250 overflowed a byte before), and a
    /// file position past the end reads as no unit (it overflowed `usize` before).
    #[test]
    fn a_stream_or_position_out_of_range_is_refused() {
        let path = std::path::Path::new("hostile.idx");
        let (text, sub) = files("250", 1, 0);
        assert!(super::parse_vobsub(&text, &sub, (path, 0)).is_err());
        let (text, sub) = files("0", 1, 0);
        assert_eq!(
            super::parse_vobsub(&text, &sub, (path, 0))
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
        let read = super::parse_vobsub(&text, &sub, (std::path::Path::new("long.idx"), 0));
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
        super::parse_vobsub(&text, sub, (std::path::Path::new("t.idx"), 0))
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
            if let Ok(vobsub) = super::parse_vobsub(text, sub, (path, 0)) {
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
