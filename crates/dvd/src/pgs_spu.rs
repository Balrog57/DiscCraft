//! M6.541: a Blu-ray's PGS subtitles (`.sup`, as one taken out of an MKV) on a DVD.
//!
//! A DVD's subpicture has four pixel values, each one of the title's 16 colours with a contrast of 16 steps, where a
//! PGS object has up to 256 colours each with its own alpha. So each picture a PGS track shows is drawn (its objects
//! at their places, through its palette), scaled to the DVD's frame, and its pixels are put into four values: the
//! transparent background and three colours found from all of the track's pictures together (so that the title's
//! 16 colours hold them), each value with the mean contrast of its pixels. White letters with a black edge, as most
//! Blu-ray subtitles are, come out as white, black and the grey between.
//!
//! The PGS layout is the one [`crate::sup`] passes through to a Blu-ray and `disccraft-pgs` writes: display sets of a
//! presentation composition (PCS: the video's size, the composition state, the palette and the objects shown with
//! their places and cropping), palette definitions (PDS: entries of Y, Cr, Cb and alpha), object definitions (ODS:
//! run-length coded, in fragments) and an END. An epoch start drops the definitions before it. A picture shows from
//! its PCS's time until the next PCS's (a PCS without objects clears the screen). Palettes of a video taller than 576
//! lines are BT.709, else BT.601.

use std::collections::BTreeMap;
use std::path::Path;

use crate::DvdError;

const PDS: u8 = 0x14;
const ODS: u8 = 0x15;
const PCS: u8 = 0x16;
const END: u8 = 0x80;
/// Composition state bit of an epoch start.
const EPOCH_START: u8 = 0x80;
/// Composition object flags.
const CROPPED: u8 = 0x80;
const FORCED: u8 = 0x40;
/// ODS sequence flags.
const FIRST_IN_SEQUENCE: u8 = 0x80;
const LAST_IN_SEQUENCE: u8 = 0x40;
/// The most objects an epoch holds, and the most bytes of one object's run-length data.
const MAX_OBJECTS: usize = 64;
const MAX_OBJECT_DATA: usize = 4 << 20;
/// The most pictures read from one track.
const MAX_PICTURES: usize = 100_000;
/// The most runs of one colour the pictures read from one track have together (512 MiB).
const MAX_RUNS: usize = 1 << 26;
/// The most pixels of one object (a 4096 × 4096 plane).
const MAX_OBJECT_PIXELS: usize = 4096 * 4096;
/// The most pixels of an epoch's objects together (M6.705: one 4096 × 4096 plane's worth, eight 1920 × 1080 screens;
/// before, 64 objects of the size above could take 1 GiB).
const MAX_EPOCH_PIXELS: u64 = 4096 * 4096;
/// The most pixels of objects read and drawn for one picture of [`screen`].
const MAX_SCREEN_PIXELS: u64 = 4 * MAX_EPOCH_PIXELS;
/// Pixels less opaque than this are the background.
const SOLID: u8 = 64;
/// The most pixels the track's colours are found from.
const MAX_SAMPLES: usize = 200_000;
/// How long a picture no later PCS ends shows, 90 kHz (five seconds).
const LAST_SHOWS: i64 = 5 * 90_000;

/// A PGS track as a DVD's subpicture units: the palette its units' colour indices point into (RGB; entry 0 the
/// background) and each unit with its time (90 kHz, as the `.sup` has it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PgsUnits {
    pub(crate) palette: [[u8; 3]; 16],
    pub(crate) units: Vec<(i64, Vec<u8>)>,
}

/// One picture a track shows, scaled to the DVD's frame: from `pts` for `duration` (90 kHz), at `x`, `y`, its pixels
/// (straight RGBA).
pub(crate) struct Picture {
    pts: i64,
    duration: i64,
    forced: bool,
    pub(crate) x: u16,
    pub(crate) y: u16,
    pub(crate) width: u16,
    pub(crate) height: u16,
    pub(crate) rgba: Pixels,
}

/// The pixels of a picture as runs of one colour: all the pictures of a track are held at once, and a subtitle is
/// mostly nothing and a few colours (M6.830: before, each pixel took its four bytes, some hundred megabytes a film).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Pixels(Vec<(u32, [u8; 4])>);

impl Pixels {
    fn push(&mut self, pixel: [u8; 4]) {
        match self.0.last_mut() {
            Some((count, same)) if *same == pixel && *count < u32::MAX => *count += 1,
            _ => self.0.push((1, pixel)),
        }
    }

    /// Each pixel in turn, line by line.
    pub(crate) fn iter(&self) -> impl Iterator<Item = [u8; 4]> + '_ {
        self.0
            .iter()
            .flat_map(|(count, pixel)| (0..*count).map(|_| *pixel))
    }
}

/// A composition object of a PCS.
struct Shown {
    object: u16,
    x: u16,
    y: u16,
    crop: Option<[u16; 4]>,
    forced: bool,
}

/// A PCS waiting for its display set's END.
struct Composition {
    pts: i64,
    video: (u16, u16),
    palette: u8,
    objects: Vec<Shown>,
}

/// An object being read: its size and run-length data so far.
struct Partial {
    width: u16,
    height: u16,
    data: Vec<u8>,
}

/// Reads the PGS file `path` as subpicture units for a DVD whose frame is `frame` (720 × 480 or 576), at their times on
/// the timeline of `track`.
///
/// # Errors
///
/// When the file cannot be read or is not PGS.
pub(crate) fn read_pgs_for_dvd(
    path: &Path,
    frame: (u16, u16),
    track: &disccraft_project::SubtitleTrack,
) -> Result<PgsUnits, DvdError> {
    let segments = crate::sup::read_sup(path)?;
    let pictures = on_timeline(pictures(&segments, frame), track);
    units(&pictures).map_err(|error| DvdError::Invalid(format!("{}: {error}", path.display())))
}

/// When the timeline of `track` shows what its `.sup` shows from `start` to `end` (90 kHz).
fn shown(track: &disccraft_project::SubtitleTrack, start: i64, end: i64) -> Option<(i64, i64)> {
    /// Ticks in 1/90000 second.
    const TICKS: i64 = 2_822_400;
    let tick = |time: i64| disccraft_project::Tick(time.saturating_mul(TICKS));
    let nearest = |tick: disccraft_project::Tick| tick.0.saturating_add(TICKS / 2) / TICKS;
    track
        .on_timeline(tick(start), tick(end))
        .map(|(start, end)| (nearest(start), nearest(end)))
        .filter(|(start, end)| start < end)
}

/// M6.820: the pictures at their times on the timeline of `track`; those in a part that was cut out of it are gone.
fn on_timeline(pictures: Vec<Picture>, track: &disccraft_project::SubtitleTrack) -> Vec<Picture> {
    if track.spans.is_empty() {
        return pictures;
    }
    pictures
        .into_iter()
        .filter_map(|mut picture| {
            let end = picture.pts.saturating_add(picture.duration);
            let (start, end) = shown(track, picture.pts, end)?;
            (picture.pts, picture.duration) = (start, end - start);
            Some(picture)
        })
        .collect()
}

/// M6.820: the track's display sets moved to where the timeline of `track` shows them, as they are but for their times.
/// `None` when that cannot be done without drawing them anew: a subtitle of which a part was cut out, or a display set
/// that goes on from one that went (it uses the objects and the palette of that one).
fn moved_whole(
    segments: &[crate::sup::PgSegment],
    track: &disccraft_project::SubtitleTrack,
) -> Option<Vec<crate::sup::PgSegment>> {
    // Each display set: where its segments start, its time, whether it starts an epoch and whether it shows anything.
    let mut sets: Vec<(usize, i64, bool, bool)> = Vec::new();
    for (at, segment) in segments.iter().enumerate() {
        if let Some((&PCS, rest)) = segment.data.split_first() {
            let body = rest.get(2..)?;
            let objects = parse_pcs(0, body)?.objects.len();
            let epoch = body.get(7).is_some_and(|state| state & EPOCH_START != 0);
            sets.push((at, segment.pts, epoch, objects > 0));
        }
    }
    let mut kept = Vec::with_capacity(segments.len());
    // How far the set before this one moved (`None`: it went), and when it ends.
    let mut before: Option<i64> = None;
    for (number, (at, start, epoch, shows)) in sets.iter().copied().enumerate() {
        let next = sets.get(number.saturating_add(1));
        let by = if shows {
            let end = next.map_or(start.saturating_add(LAST_SHOWS), |next| next.1);
            match shown(track, start, end) {
                // Shown for no time at all: what it draws may still be used by the next one.
                None if end <= start => return None,
                None => None,
                Some((from, to)) if to - from == end - start => Some(from - start),
                Some(_) => return None,
            }
        } else {
            // It takes the subtitle before it off the screen, unless the next one takes its place at once.
            before.filter(|by| {
                let follows = next.and_then(|next| {
                    let end = sets
                        .get(number.saturating_add(2))
                        .map_or(next.1.saturating_add(LAST_SHOWS), |after| after.1);
                    shown(track, next.1, end).filter(|_| next.3)
                });
                follows.is_none_or(|(from, _)| from > start.saturating_add(*by))
            })
        };
        if by.is_some() && !epoch && before.is_none() {
            return None;
        }
        if let Some(by) = by {
            let end = next.map_or(segments.len(), |next| next.0);
            kept.extend(
                segments
                    .get(at..end)?
                    .iter()
                    .map(|segment| crate::sup::PgSegment {
                        pts: segment.pts.saturating_add(by),
                        dts: segment.dts.saturating_add(by),
                        data: segment.data.clone(),
                    }),
            );
        }
        before = by;
    }
    Some(kept)
}

/// The `segments` of `track`'s file for a title whose graphics frame is `frame`, at their times on its timeline: as they
/// are when their pictures are placed in a frame of that size, else (M6.809: a 1920 × 1080 disc's subtitles on a 720p
/// or an SD title, where they lay too low and too far right, most of them outside the picture) each picture scaled to
/// it.
///
/// # Errors
///
/// When the scaled pictures cannot be written as PGS.
pub(crate) fn pgs_for_title(
    segments: Vec<crate::sup::PgSegment>,
    frame: (u16, u16),
    track: &disccraft_project::SubtitleTrack,
) -> Result<Vec<crate::sup::PgSegment>, String> {
    let fits = segments
        .iter()
        .filter_map(|segment| segment.data.split_first())
        .filter(|(kind, _)| **kind == PCS)
        .filter_map(|(_, rest)| parse_pcs(0, rest.get(2..)?))
        .all(|composition| composition.video == frame);
    if fits && track.spans.is_empty() {
        return Ok(segments);
    }
    if fits && let Some(moved) = moved_whole(&segments, track) {
        return Ok(moved);
    }
    let subtitles: Vec<disccraft_pgs::Subtitle> = on_timeline(pictures(&segments, frame), track)
        .iter()
        .filter_map(|picture| indexed(picture, frame.1))
        .collect();
    let scaled = disccraft_pgs::encode_subtitles(&subtitles, frame.0, frame.1)
        .map_err(|error| error.to_string())?;
    Ok(scaled
        .into_iter()
        .filter_map(|segment| {
            Some(crate::sup::PgSegment {
                pts: i64::try_from(segment.pts).ok()?,
                dts: i64::try_from(segment.dts).ok()?,
                data: segment.data,
            })
        })
        .collect())
}

/// A picture with at most 255 colours and the transparent one (a PGS palette's 256 entries): those of its own when
/// they are no more, else brought down to that many (M6.818: [`disccraft_project::reduce_colors`]). `None` when its time
/// is none of a file's. `lines`: the frame's, for its colours.
fn indexed(picture: &Picture, lines: u16) -> Option<disccraft_pgs::Subtitle> {
    let mut counts: BTreeMap<[u8; 4], u64> = BTreeMap::new();
    for (pixels, pixel) in picture.rgba.0.iter().filter(|(_, pixel)| pixel[3] != 0) {
        let count = counts.entry(*pixel).or_default();
        *count = count.saturating_add(u64::from(*pixels));
    }
    let found: Vec<([u8; 4], u64)> = counts.into_iter().collect();
    let (colours, mapping) = disccraft_project::reduce_colors(&found, 255);
    let mut palette = vec![disccraft_pgs::rgba_to_entry(0, [0; 4], lines)];
    palette.extend(
        (1u8..=255)
            .zip(&colours)
            .map(|(id, colour)| disccraft_pgs::rgba_to_entry(id, *colour, lines)),
    );
    let numbers: BTreeMap<[u8; 4], u8> = found
        .iter()
        .zip(mapping)
        .filter_map(|((colour, _), index)| Some((*colour, u8::try_from(index + 1).ok()?)))
        .collect();
    let pixels = picture
        .rgba
        .iter()
        .map(|pixel| numbers.get(&pixel).copied().unwrap_or(0))
        .collect();
    let start = u64::try_from(picture.pts).ok()?;
    Some(disccraft_pgs::Subtitle {
        start,
        end: start.saturating_add(u64::try_from(picture.duration).ok()?),
        x: picture.x,
        y: picture.y,
        width: picture.width,
        height: picture.height,
        pixels,
        palette,
        forced: picture.forced,
    })
}

/// A picture of a track of display sets: when it shows (90 kHz), and the segments that decide it, from the start of
/// its epoch to the end of its own display set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScreenAt {
    pub(crate) from: i64,
    pub(crate) to: i64,
    pub(crate) segments: std::ops::Range<usize>,
}

/// M6.830: where each picture that `segments` show is found, in time order, without drawing any: [`screen`] draws one
/// of them.
pub(crate) fn screens(segments: &[crate::sup::PgSegment]) -> Vec<ScreenAt> {
    // Each composition: its time, whether it shows anything, its epoch's first segment and its own last.
    let mut sets: Vec<(i64, bool, std::ops::Range<usize>)> = Vec::new();
    let mut epoch = 0usize;
    let mut pending: Option<(i64, bool)> = None;
    for (at, segment) in segments.iter().enumerate() {
        let Some((&kind, rest)) = segment.data.split_first() else {
            continue;
        };
        let body = rest.get(2..).unwrap_or_default();
        match kind {
            PCS => {
                let Some(composition) = parse_pcs(segment.pts, body) else {
                    continue;
                };
                if body.get(7).is_some_and(|state| state & EPOCH_START != 0) {
                    epoch = at;
                }
                pending = Some((composition.pts, !composition.objects.is_empty()));
            }
            END => {
                if let Some((pts, shows)) = pending.take() {
                    sets.push((pts, shows, epoch..at.saturating_add(1)));
                    if sets.len() >= MAX_PICTURES {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    sets.sort_by_key(|(pts, _, _)| *pts);
    let ends: Vec<Option<i64>> = (0..sets.len())
        .map(|at| sets.get(at + 1).map(|(pts, _, _)| *pts))
        .collect();
    sets.into_iter()
        .zip(ends)
        .filter(|((_, shows, _), _)| *shows)
        .map(|((from, _, segments), end)| ScreenAt {
            from,
            to: end.unwrap_or(from.saturating_add(LAST_SHOWS)),
            segments,
        })
        .filter(|screen| screen.from < screen.to)
        .collect()
}

/// The picture that `segments`, those of a [`ScreenAt`], come to, scaled to `frame`. `None` when it shows nothing, or
/// when so much would have to be read for it that a window that draws it would stand still (no disc has that).
pub(crate) fn screen(segments: &[crate::sup::PgSegment], frame: (u16, u16)) -> Option<Picture> {
    // The pixels of all the objects, read once and drawn as often as the picture shows objects.
    let (mut pixels, mut objects) = (0u64, 0u64);
    for (kind, rest) in segments.iter().filter_map(|one| one.data.split_first()) {
        let body = rest.get(2..).unwrap_or_default();
        if *kind == ODS
            && body
                .get(3)
                .is_some_and(|flags| flags & FIRST_IN_SEQUENCE != 0)
        {
            let (width, height) = (be16(body, 7).unwrap_or(0), be16(body, 9).unwrap_or(0));
            pixels = pixels.saturating_add(u64::from(width) * u64::from(height));
        } else if *kind == PCS {
            objects = u64::from(body.get(10).copied().unwrap_or(0));
        }
    }
    if pixels.saturating_mul(objects.saturating_add(1)) > MAX_SCREEN_PIXELS {
        return None;
    }
    let last = segments
        .iter()
        .rposition(|segment| segment.data.first() == Some(&END))?;
    compositions(segments, frame, |at| at == last)
        .pop()
        .and_then(|(_, picture)| picture)
}

/// The pictures the segments show, in time order, scaled to `frame`.
fn pictures(segments: &[crate::sup::PgSegment], frame: (u16, u16)) -> Vec<Picture> {
    let mut shown = compositions(segments, frame, |_| true);
    shown.sort_by_key(|(pts, _)| *pts);
    let ends: Vec<Option<i64>> = (0..shown.len())
        .map(|at| shown.get(at + 1).map(|(pts, _)| *pts))
        .collect();
    shown
        .into_iter()
        .zip(ends)
        .filter_map(|((pts, picture), end)| {
            let mut picture = picture?;
            picture.duration = end.map_or(LAST_SHOWS, |end| end.saturating_sub(pts));
            (picture.duration > 0).then_some(picture)
        })
        .collect()
}

/// Each composition of the segments, in their order: its time and what it shows, scaled to `frame` (nothing for one
/// that clears the screen, and for one whose END segment, counted from 0, `draws` does not ask for).
fn compositions(
    segments: &[crate::sup::PgSegment],
    frame: (u16, u16),
    draws: impl Fn(usize) -> bool,
) -> Vec<(i64, Option<Picture>)> {
    let mut palettes: BTreeMap<u8, BTreeMap<u8, [u8; 4]>> = BTreeMap::new();
    let mut objects: BTreeMap<u16, (u16, u16, Vec<u8>)> = BTreeMap::new();
    let mut partial: BTreeMap<u16, Partial> = BTreeMap::new();
    let mut pending: Option<Composition> = None;
    let mut shown: Vec<(i64, Option<Picture>)> = Vec::new();
    let mut runs = 0usize;
    for (at, segment) in segments.iter().enumerate() {
        let Some((&kind, rest)) = segment.data.split_first() else {
            continue;
        };
        let body = rest.get(2..).unwrap_or_default();
        match kind {
            PCS => {
                let Some(composition) = parse_pcs(segment.pts, body) else {
                    continue;
                };
                if body.get(7).is_some_and(|state| state & EPOCH_START != 0) {
                    palettes.clear();
                    objects.clear();
                    partial.clear();
                }
                pending = Some(composition);
            }
            PDS => parse_pds(body, &mut palettes),
            ODS => parse_ods(body, &mut objects, &mut partial, MAX_EPOCH_PIXELS),
            END => {
                if let Some(composition) = pending.take() {
                    let colours = palettes
                        .get(&composition.palette)
                        .cloned()
                        .unwrap_or_default();
                    let hd = composition.video.1 > 576;
                    let picture = draws(at)
                        .then(|| draw(&composition, &objects, &colours, hd, frame))
                        .flatten();
                    runs = runs.saturating_add(picture.as_ref().map_or(0, |one| one.rgba.0.len()));
                    shown.push((composition.pts, picture));
                    if shown.len() >= MAX_PICTURES || runs >= MAX_RUNS {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    shown
}

fn be16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*bytes.get(at)?, *bytes.get(at + 1)?]))
}

/// A PCS body: width, height, frame rate, composition number (2), state, palette update flag, palette id, object
/// count, then each object: id (2), window, flags, x (2), y (2) and, when cropped, the crop's x, y, width, height.
fn parse_pcs(pts: i64, body: &[u8]) -> Option<Composition> {
    let width = be16(body, 0)?;
    let height = be16(body, 2)?;
    let palette = *body.get(9)?;
    let count = usize::from(*body.get(10)?);
    let mut objects = Vec::with_capacity(count.min(MAX_OBJECTS));
    let mut at = 11usize;
    for _ in 0..count.min(MAX_OBJECTS) {
        let object = be16(body, at)?;
        let flags = *body.get(at + 3)?;
        let x = be16(body, at + 4)?;
        let y = be16(body, at + 6)?;
        at += 8;
        let crop = if flags & CROPPED != 0 {
            let crop = [
                be16(body, at)?,
                be16(body, at + 2)?,
                be16(body, at + 4)?,
                be16(body, at + 6)?,
            ];
            at += 8;
            Some(crop)
        } else {
            None
        };
        objects.push(Shown {
            object,
            x,
            y,
            crop,
            forced: flags & FORCED != 0,
        });
    }
    (width > 0 && height > 0).then_some(Composition {
        pts,
        video: (width, height),
        palette,
        objects,
    })
}

/// A PDS body: palette id, version, then entries of id, Y, Cr, Cb, alpha (an entry updates the palette's own).
fn parse_pds(body: &[u8], palettes: &mut BTreeMap<u8, BTreeMap<u8, [u8; 4]>>) {
    let Some(&id) = body.first() else {
        return;
    };
    let palette = palettes.entry(id).or_default();
    for &[index, y, cr, cb, alpha] in body.get(2..).unwrap_or_default().as_chunks::<5>().0 {
        let _ = palette.insert(index, [y, cr, cb, alpha]);
    }
}

/// An ODS body: object id (2), version, sequence flags and, in the first fragment, the data's length (3), width (2)
/// and height (2) before the run-length data; later fragments carry more data. An object whose data is complete is
/// decoded to palette indices (left out when it does not decode, or when the epoch's objects would hold more than
/// `max_pixels` with it).
fn parse_ods(
    body: &[u8],
    objects: &mut BTreeMap<u16, (u16, u16, Vec<u8>)>,
    partial: &mut BTreeMap<u16, Partial>,
    max_pixels: u64,
) {
    let (Some(id), Some(&flags)) = (be16(body, 0), body.get(3)) else {
        return;
    };
    if flags & FIRST_IN_SEQUENCE != 0 {
        let (Some(width), Some(height)) = (be16(body, 7), be16(body, 9)) else {
            return;
        };
        let _ = partial.insert(
            id,
            Partial {
                width,
                height,
                data: body.get(11..).unwrap_or_default().to_vec(),
            },
        );
    } else if let Some(object) = partial.get_mut(&id) {
        object
            .data
            .extend_from_slice(body.get(4..).unwrap_or_default());
    }
    if partial
        .get(&id)
        .is_some_and(|object| object.data.len() > MAX_OBJECT_DATA)
    {
        let _ = partial.remove(&id);
        return;
    }
    if flags & LAST_IN_SEQUENCE != 0
        && let Some(object) = partial.remove(&id)
    {
        let pixels = usize::from(object.width).saturating_mul(usize::from(object.height));
        if pixels == 0 || pixels > MAX_OBJECT_PIXELS {
            return;
        }
        if objects.len() >= MAX_OBJECTS && !objects.contains_key(&id) {
            return;
        }
        // The other objects of the epoch (one with the same id is replaced).
        let others: u64 = objects
            .iter()
            .filter(|(other, _)| **other != id)
            .map(|(_, (width, height, _))| u64::from(*width) * u64::from(*height))
            .sum();
        if others.saturating_add(u64::try_from(pixels).unwrap_or(u64::MAX)) > max_pixels {
            return;
        }
        if let Ok(indices) = disccraft_pgs::rle_decode(object.width, object.height, &object.data) {
            let _ = objects.insert(id, (object.width, object.height, indices));
        }
    }
}

/// A palette entry (Y, Cr, Cb, alpha) as straight RGBA (`hd`: BT.709, else BT.601; video range).
pub(crate) fn rgba([y, cr, cb, alpha]: [u8; 4], hd: bool) -> [u8; 4] {
    let y = 1.164 * (f64::from(y) - 16.0);
    let cr = f64::from(cr) - 128.0;
    let cb = f64::from(cb) - 128.0;
    let (r, g, b) = if hd {
        (y + 1.793 * cr, y - 0.213 * cb - 0.533 * cr, y + 2.112 * cb)
    } else {
        (y + 1.596 * cr, y - 0.392 * cb - 0.813 * cr, y + 2.017 * cb)
    };
    // `as` after clamping to a byte's range.
    let byte = |value: f64| value.round().clamp(0.0, 255.0) as u8;
    [byte(r), byte(g), byte(b), alpha]
}

/// The composition's objects drawn through the palette `colours` and scaled to `frame`; `None` when it shows nothing.
fn draw(
    composition: &Composition,
    objects: &BTreeMap<u16, (u16, u16, Vec<u8>)>,
    colours: &BTreeMap<u8, [u8; 4]>,
    hd: bool,
    frame: (u16, u16),
) -> Option<Picture> {
    let (video_width, video_height) = composition.video;
    // Each object's part shown: where it goes in the video, its size, and where in the object it starts.
    let mut parts = Vec::new();
    for shown in &composition.objects {
        let Some((width, height, indices)) = objects.get(&shown.object) else {
            continue;
        };
        let [cx, cy, cw, ch] = shown.crop.unwrap_or([0, 0, *width, *height]);
        let cw = cw
            .min(width.saturating_sub(cx))
            .min(video_width.saturating_sub(shown.x));
        let ch = ch
            .min(height.saturating_sub(cy))
            .min(video_height.saturating_sub(shown.y));
        if cw == 0 || ch == 0 {
            continue;
        }
        parts.push((shown.x, shown.y, cw, ch, cx, cy, *width, indices));
    }
    let left = parts.iter().map(|part| u32::from(part.0)).min()?;
    let top = parts.iter().map(|part| u32::from(part.1)).min()?;
    let right = parts
        .iter()
        .map(|part| u32::from(part.0) + u32::from(part.2))
        .max()?;
    let bottom = parts
        .iter()
        .map(|part| u32::from(part.1) + u32::from(part.3))
        .max()?;
    let right = right.min(u32::from(video_width));
    let bottom = bottom.min(u32::from(video_height));
    if right <= left || bottom <= top {
        return None;
    }
    let (source_width, source_height) = (right - left, bottom - top);
    let width = usize::try_from(source_width).ok()?;
    // M6.830: a composition's video may say 65535 × 65535, which took 16 GiB here.
    let dots = width
        .checked_mul(usize::try_from(source_height).ok()?)
        .filter(|dots| *dots <= MAX_OBJECT_PIXELS)?;
    let mut canvas = vec![[0u8; 4]; dots];
    let lookup: BTreeMap<u8, [u8; 4]> = colours
        .iter()
        .map(|(index, entry)| (*index, rgba(*entry, hd)))
        .collect();
    for (x, y, cw, ch, cx, cy, object_width, indices) in parts {
        for row in 0..u32::from(ch) {
            let into_y = u32::from(y) + row;
            if into_y < top || into_y >= bottom {
                continue;
            }
            for column in 0..u32::from(cw) {
                let into_x = u32::from(x) + column;
                if into_x < left || into_x >= right {
                    continue;
                }
                let from = usize::try_from(
                    (u32::from(cy) + row) * u32::from(object_width) + u32::from(cx) + column,
                )
                .ok()?;
                let Some(colour) = indices.get(from).and_then(|index| lookup.get(index)) else {
                    continue;
                };
                let to = usize::try_from((into_y - top) * source_width + (into_x - left)).ok()?;
                if let Some(pixel) = canvas.get_mut(to) {
                    *pixel = over(*colour, *pixel);
                }
            }
        }
    }
    scale(
        &canvas,
        (left, top, source_width, source_height),
        composition,
        frame,
    )
}

/// `top` drawn over `under` (straight RGBA, source-over): where objects overlap, a later object's translucent pixels
/// let the earlier one show through (M6.705; before, a later pixel that was not fully transparent replaced the
/// earlier one).
fn over(top: [u8; 4], under: [u8; 4]) -> [u8; 4] {
    let (a_top, a_under) = (u32::from(top[3]), u32::from(under[3]));
    if a_top == 255 || a_under == 0 {
        return top;
    }
    if a_top == 0 {
        return under;
    }
    // In 255ths of 255ths: the result's alpha is top + under × (1 - top).
    let under_weight = a_under * (255 - a_top);
    let total = a_top * 255 + under_weight;
    let byte = |value: u32| u8::try_from(value).unwrap_or(u8::MAX);
    let channel = |t: u8, u: u8| {
        byte((u32::from(t) * a_top * 255 + u32::from(u) * under_weight + total / 2) / total)
    };
    [
        channel(top[0], under[0]),
        channel(top[1], under[1]),
        channel(top[2], under[2]),
        byte((total + 127) / 255),
    ]
}

/// `canvas` (the part `left`, `top`, `width` × `height` of the composition's video) scaled to `frame`, each pixel the
/// mean of the video's pixels it covers (colours weighted by their alpha).
fn scale(
    canvas: &[[u8; 4]],
    (left, top, width, height): (u32, u32, u32, u32),
    composition: &Composition,
    (frame_width, frame_height): (u16, u16),
) -> Option<Picture> {
    let (video_width, video_height) = composition.video;
    let sx = f64::from(frame_width) / f64::from(video_width);
    let sy = f64::from(frame_height) / f64::from(video_height);
    // `as` on values inside the frame.
    let x0 = (f64::from(left) * sx).floor() as u32;
    let y0 = (f64::from(top) * sy).floor() as u32;
    let x1 = ((f64::from(left + width) * sx).ceil() as u32).min(u32::from(frame_width));
    let y1 = ((f64::from(top + height) * sy).ceil() as u32).min(u32::from(frame_height));
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let mut rgba = Pixels::default();
    // The video's pixels from `a` to `b` of the frame's (rounded to whole pixels, at least one), within the canvas.
    let span = |a: u32, b: u32, scale: f64, origin: u32, size: u32| {
        let from = ((f64::from(a) / scale).round() as u32).max(origin);
        let to = ((f64::from(b) / scale).round() as u32).max(from + 1);
        (from - origin, (to - origin).min(size))
    };
    for ty in y0..y1 {
        let (row_from, row_to) = span(ty, ty + 1, sy, top, height);
        for tx in x0..x1 {
            let (column_from, column_to) = span(tx, tx + 1, sx, left, width);
            let mut sum = [0.0f64; 4];
            let mut count = 0.0f64;
            for row in row_from..row_to {
                for column in column_from..column_to {
                    let Some(pixel) = usize::try_from(row * width + column)
                        .ok()
                        .and_then(|at| canvas.get(at))
                    else {
                        continue;
                    };
                    let alpha = f64::from(pixel[3]);
                    for (total, value) in sum.iter_mut().zip(&pixel[..3]) {
                        *total += f64::from(*value) * alpha;
                    }
                    sum[3] += alpha;
                    count += 1.0;
                }
            }
            let pixel = if sum[3] > 0.0 && count > 0.0 {
                // `as` after rounding values of a byte's range.
                [
                    (sum[0] / sum[3]).round() as u8,
                    (sum[1] / sum[3]).round() as u8,
                    (sum[2] / sum[3]).round() as u8,
                    (sum[3] / count).round() as u8,
                ]
            } else {
                [0; 4]
            };
            rgba.push(pixel);
        }
    }
    Some(Picture {
        pts: composition.pts,
        duration: 0,
        forced: !composition.objects.is_empty()
            && composition.objects.iter().all(|shown| shown.forced),
        x: u16::try_from(x0).ok()?,
        y: u16::try_from(y0).ok()?,
        width: u16::try_from(x1 - x0).ok()?,
        height: u16::try_from(y1 - y0).ok()?,
        rgba,
    })
}

/// The squared distance between two colours.
fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(&b).map(|(x, y)| (x - y) * (x - y)).sum()
}

/// The track's three colours (RGB) and their pixels' mean alpha, found from all of its pictures' solid pixels: the
/// commonest colour, the one farthest from it, and the one farthest from both start a k-means that sorts the pixels
/// into three groups; each group's colour is then its commonest (so that white letters stay white and a black edge
/// black, not the mean of the blend at their border).
fn track_colours(pictures: &[Picture]) -> [([f64; 3], f64); 3] {
    let solid = || {
        pictures
            .iter()
            .flat_map(|picture| picture.rgba.iter())
            .filter(|pixel| pixel[3] >= SOLID)
    };
    let step = solid().count().div_ceil(MAX_SAMPLES).max(1);
    let samples: Vec<[f64; 4]> = solid()
        .step_by(step)
        .map(|pixel| pixel.map(f64::from))
        .collect();
    let colour = |pixel: &[f64; 4]| [pixel[0], pixel[1], pixel[2]];
    let Some(first) = commonest(samples.iter()) else {
        return [([255.0; 3], 255.0), ([0.0; 3], 255.0), ([128.0; 3], 255.0)];
    };
    let farthest = |from: &[[f64; 3]]| {
        samples
            .iter()
            .map(|pixel| {
                let near = from
                    .iter()
                    .map(|centre| distance(*centre, colour(pixel)))
                    .fold(f64::INFINITY, f64::min);
                (near, colour(pixel))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map_or(first, |(_, colour)| colour)
    };
    let second = farthest(&[first]);
    let third = farthest(&[first, second]);
    let mut centres = [first, second, third];
    for _ in 0..12 {
        let mut sums = [[0.0f64; 4]; 3];
        for pixel in &samples {
            if let Some(sum) = sums.get_mut(nearest(&centres, colour(pixel))) {
                for (total, value) in sum.iter_mut().zip(colour(pixel)) {
                    *total += value * pixel[3];
                }
                sum[3] += pixel[3];
            }
        }
        for (centre, sum) in centres.iter_mut().zip(sums) {
            if sum[3] > 0.0 {
                *centre = [sum[0] / sum[3], sum[1] / sum[3], sum[2] / sum[3]];
            }
        }
    }
    let mut out = [([0.0; 3], 255.0); 3];
    for (group, slot) in out.iter_mut().enumerate() {
        let members: Vec<&[f64; 4]> = samples
            .iter()
            .filter(|pixel| nearest(&centres, colour(pixel)) == group)
            .collect();
        let centre = centres.get(group).copied().unwrap_or([0.0; 3]);
        let alpha = if members.is_empty() {
            255.0
        } else {
            // `as`: a count of pixels.
            members.iter().map(|pixel| pixel[3]).sum::<f64>() / members.len() as f64
        };
        *slot = (commonest(members.into_iter()).unwrap_or(centre), alpha);
    }
    out
}

/// The commonest colour of `pixels` (weighted by alpha): the mean of the pixels in the fullest of 16 × 16 × 16 boxes.
fn commonest<'a>(pixels: impl Iterator<Item = &'a [f64; 4]> + Clone) -> Option<[f64; 3]> {
    // `as` on colour values of a byte's range.
    let bin = |pixel: &[f64; 4]| {
        let level = |value: f64| (value.clamp(0.0, 255.0) as usize) / 16;
        (level(pixel[0]) * 16 + level(pixel[1])) * 16 + level(pixel[2])
    };
    let mut weights = vec![0.0f64; 4096];
    for pixel in pixels.clone() {
        if let Some(weight) = weights.get_mut(bin(pixel)) {
            *weight += pixel[3];
        }
    }
    let (fullest, weight) = weights
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))?;
    if *weight <= 0.0 {
        return None;
    }
    let mut sum = [0.0f64; 4];
    for pixel in pixels.filter(|pixel| bin(pixel) == fullest) {
        for (total, value) in sum.iter_mut().zip(pixel.iter().take(3)) {
            *total += value * pixel[3];
        }
        sum[3] += pixel[3];
    }
    (sum[3] > 0.0).then(|| [sum[0] / sum[3], sum[1] / sum[3], sum[2] / sum[3]])
}

/// The centre nearest `colour`.
fn nearest(centres: &[[f64; 3]; 3], colour: [f64; 3]) -> usize {
    let mut best = 0usize;
    let mut best_distance = f64::INFINITY;
    for (index, centre) in centres.iter().enumerate() {
        let d = distance(*centre, colour);
        if d < best_distance {
            best = index;
            best_distance = d;
        }
    }
    best
}

/// The pictures as subpicture units: pixel value 0 the background, 1 to 3 the track's colours.
fn units(pictures: &[Picture]) -> Result<PgsUnits, String> {
    let colours = track_colours(pictures);
    let mut palette = [[0u8; 3]; 16];
    let mut alpha = [0u8; 4];
    for (index, (centre, mean)) in colours.iter().enumerate() {
        // `as` after rounding values of a byte's range.
        if let Some(slot) = palette.get_mut(index + 1) {
            *slot = centre.map(|value| value.round().clamp(0.0, 255.0) as u8);
        }
        if let Some(slot) = alpha.get_mut(index + 1) {
            *slot = ((mean * 15.0 / 255.0).round().clamp(1.0, 15.0)) as u8;
        }
    }
    let centres = [colours[0].0, colours[1].0, colours[2].0];
    let mut units = Vec::with_capacity(pictures.len());
    for picture in pictures {
        let pixels: Vec<u8> = picture
            .rgba
            .iter()
            .map(|pixel| {
                if pixel[3] < SOLID {
                    0
                } else {
                    let colour = [pixel[0], pixel[1], pixel[2]].map(f64::from);
                    // 1 to 3: `nearest` is below 3.
                    u8::try_from(nearest(&centres, colour) + 1).unwrap_or(1)
                }
            })
            .collect();
        let bitmap = disccraft_spu::Bitmap {
            width: picture.width,
            height: picture.height,
            pixels,
        };
        let params = disccraft_spu::SpuParams {
            x: picture.x,
            y: picture.y,
            colors: [0, 1, 2, 3],
            alpha,
            forced: picture.forced,
            stop_delay: Some(disccraft_spu::spu_delay_from_90k(
                u32::try_from(picture.duration).unwrap_or(u32::MAX),
            )),
        };
        let spu = disccraft_spu::encode_spu(&bitmap, &params).map_err(|error| error.0)?;
        units.push((picture.pts, spu));
    }
    Ok(PgsUnits { palette, units })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::{
        Composition, PgsUnits, Shown, draw, indexed, over, parse_ods, pgs_for_title, pictures,
        rgba, units,
    };
    use crate::sup::PgSegment;
    use std::collections::BTreeMap;

    /// A 1920 × 1080 PGS track of `subtitles` (as `disccraft-pgs` writes a Blu-ray's), read back as segments.
    fn segments(subtitles: &[disccraft_pgs::Subtitle]) -> Vec<PgSegment> {
        disccraft_pgs::encode_subtitles(subtitles, 1920, 1080)
            .unwrap()
            .into_iter()
            .map(|segment| PgSegment {
                pts: i64::try_from(segment.pts).unwrap(),
                dts: i64::try_from(segment.dts).unwrap(),
                data: segment.data,
            })
            .collect()
    }

    /// White letters with a black edge: a 200 × 40 white box inside a black frame 4 pixels wide, on nothing.
    fn letters(start: u64, end: u64) -> disccraft_pgs::Subtitle {
        let (width, height) = (208u16, 48u16);
        let mut pixels = vec![0u8; usize::from(width) * usize::from(height)];
        for y in 0..usize::from(height) {
            for x in 0..usize::from(width) {
                let edge = x < 4 || y < 4 || x >= 204 || y >= 44;
                pixels[y * usize::from(width) + x] = if edge { 2 } else { 1 };
            }
        }
        disccraft_pgs::Subtitle {
            forced: false,
            start,
            end,
            x: 856,
            y: 900,
            width,
            height,
            pixels,
            palette: vec![
                disccraft_pgs::rgba_to_entry(0, [0, 0, 0, 0], 480),
                disccraft_pgs::rgba_to_entry(1, [255, 255, 255, 255], 480),
                disccraft_pgs::rgba_to_entry(2, [0, 0, 0, 255], 480),
            ],
        }
    }

    /// A Blu-ray's subtitles on a DVD (M6.541): each shows at its time until the screen clears, scaled from 1920 ×
    /// 1080 to 720 × 480 at its place, in white and black.
    #[test]
    fn a_blurays_subtitles_become_a_dvds() {
        let segments = segments(&[letters(90_000, 270_000), letters(450_000, 540_000)]);
        let shown = pictures(&segments, (720, 480));
        assert_eq!(shown.len(), 2);
        assert_eq!((shown[0].pts, shown[0].duration), (90_000, 180_000));
        assert_eq!((shown[1].pts, shown[1].duration), (450_000, 90_000));
        // 856 × 0.375 = 321, 900 × 4/9 = 400; 208 × 0.375 = 78, 48 × 4/9 ≈ 22.
        assert_eq!((shown[0].x, shown[0].y), (321, 400));
        assert_eq!((shown[0].width, shown[0].height), (78, 22));
        let PgsUnits { palette, units } = units(&shown).unwrap();
        assert_eq!(units.len(), 2);
        assert_eq!(units[0].0, 90_000);
        let colours: Vec<[u8; 3]> = palette[1..4].to_vec();
        let near = |want: [u8; 3]| {
            colours
                .iter()
                .any(|got| got.iter().zip(&want).all(|(a, b)| a.abs_diff(*b) <= 12))
        };
        assert!(near([255, 255, 255]), "{colours:?}");
        assert!(near([0, 0, 0]), "{colours:?}");
        let decoded = disccraft_spu::decode_spu(&units[0].1).unwrap();
        assert_eq!((decoded.params.x, decoded.params.y), (321, 400));
        assert_eq!((decoded.bitmap.width, decoded.bitmap.height), (78, 22));
        // The middle is the white, the corner the black; both solid.
        let at = |x: usize, y: usize| decoded.bitmap.pixels[y * 78 + x];
        let white = at(39, 11);
        let black = at(0, 0);
        assert_ne!(white, black);
        assert!(white != 0 && black != 0);
        assert!(near(
            palette[usize::from(decoded.params.colors[usize::from(white)])]
        ));
        assert!(
            palette[usize::from(decoded.params.colors[usize::from(white)])]
                .iter()
                .map(|value| u32::from(*value))
                .sum::<u32>()
                > 600
        );
        assert_eq!(decoded.params.alpha[usize::from(white)], 15);
        assert!(decoded.params.stop_delay.is_some());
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

    /// M6.820: a `.sup` follows the timeline's edits. Where no subtitle is cut its segments move as they are, each
    /// screen with what clears it; one that is cut is drawn anew for the time it has left.
    #[test]
    fn a_tracks_segments_follow_the_timelines_edits() {
        let span = |start: i64, end: Option<i64>, offset: i64| disccraft_project::SubtitleSpan {
            start: disccraft_project::Tick(start * 254_016_000_000),
            end: end.map(|end| disccraft_project::Tick(end * 254_016_000_000)),
            offset: disccraft_project::Tick(offset * 254_016_000_000),
        };
        let full = segments(&[
            letters(90_000, 3 * 90_000),
            letters(5 * 90_000, 6 * 90_000),
            letters(8 * 90_000, 10 * 90_000),
        ]);
        let frame = (1920, 1080);
        let shown = |segments: &[PgSegment]| -> Vec<(i64, i64)> {
            pictures(segments, frame)
                .iter()
                .map(|picture| (picture.pts / 900, picture.duration / 900))
                .collect()
        };
        let edited = |spans: Vec<disccraft_project::SubtitleSpan>| {
            let track = disccraft_project::SubtitleTrack {
                spans,
                ..whole_file()
            };
            let moved = pgs_for_title(full.clone(), frame, &track).unwrap();
            // A subtitle that passes through is the same bytes but for its times.
            let same = moved
                .iter()
                .all(|segment| full.iter().any(|old| old.data == segment.data));
            (shown(&moved), same)
        };
        // Four seconds off the head: the first one goes with what clears it.
        assert_eq!(
            edited(vec![span(4, None, -4)]),
            (vec![(100, 100), (400, 200)], true)
        );
        // Two seconds: one second of the first is left.
        assert_eq!(
            edited(vec![span(2, None, -2)]),
            (vec![(0, 100), (300, 100), (600, 200)], false)
        );
        // From the sixth to the eighth second taken out: the last follows the one before at once.
        assert_eq!(
            edited(vec![span(0, Some(6), 0), span(8, None, -2)]),
            (vec![(100, 200), (500, 100), (600, 200)], true)
        );
        // The second clip moved away by a second.
        assert_eq!(
            edited(vec![span(0, Some(4), 0), span(4, None, 1)]),
            (vec![(100, 200), (600, 100), (900, 200)], true)
        );
        assert_eq!(edited(vec![span(0, Some(0), 0)]), (vec![], true));
    }

    /// M6.809: a 1920 × 1080 track on a 720p title: the same subtitles at the same times, at two thirds of the size
    /// and the place; one already in the title's frame passes through.
    #[test]
    fn a_track_of_another_frame_is_scaled_to_the_titles() {
        let full = segments(&[letters(90_000, 270_000), letters(450_000, 540_000)]);
        assert_eq!(
            pgs_for_title(full.clone(), (1920, 1080), &whole_file()).unwrap(),
            full
        );
        let scaled = pgs_for_title(full.clone(), (1280, 720), &whole_file()).unwrap();
        let shown = pictures(&scaled, (1280, 720));
        let places: Vec<_> = shown
            .iter()
            .map(|p| (p.pts, p.duration, p.x, p.y, p.width, p.height))
            .collect();
        // 856 × 2/3 = 570.7 to 709.3, 900 × 2/3 = 600 to 632.
        assert_eq!(
            places,
            [
                (90_000, 180_000, 570, 600, 140, 32),
                (450_000, 90_000, 570, 600, 140, 32)
            ]
        );
        // The frame the compositions name, and a white middle.
        assert!(
            scaled
                .iter()
                .filter(|segment| segment.data[0] == 0x16)
                .all(|segment| segment.data[3..7] == [0x05, 0x00, 0x02, 0xD0])
        );
        let middle = shown[0].rgba.iter().nth(16 * 140 + 70).unwrap();
        assert!(middle.iter().all(|value| *value >= 253), "{middle:?}");
        // On an SD title as well.
        let sd = pictures(
            &pgs_for_title(full, (720, 480), &whole_file()).unwrap(),
            (720, 480),
        );
        assert_eq!((sd[0].x, sd[0].y), (321, 400));
    }

    /// M6.830: each picture of a track drawn on its own is the one drawn with all of them, also one whose display set
    /// uses the object of the set before it; nothing else of the track is read for it.
    #[test]
    fn one_picture_is_drawn_as_with_the_whole_track() {
        let mut all = segments(&[letters(90_000, 270_000), letters(450_000, 540_000)]);
        // Two seconds into the second: the same object 100 pixels further left, in a display set of a normal case.
        let mut moved = all
            .iter()
            .rfind(|one| one.data[0] == super::PCS && one.data[13] > 0)
            .unwrap()
            .clone();
        moved.pts = 500_000;
        moved.data[10] = 0;
        let x = u16::from_be_bytes([moved.data[18], moved.data[19]]) - 100;
        moved.data[18..20].copy_from_slice(&x.to_be_bytes());
        let end = PgSegment {
            pts: 500_000,
            dts: 500_000,
            data: vec![super::END, 0, 0],
        };
        // Before the display set that clears the screen (its PCS, its window and its END).
        let clears = all
            .iter()
            .rposition(|one| one.data[0] == super::PCS)
            .unwrap();
        drop(all.splice(clears..clears, [moved, end]));
        for frame in [(1920, 1080), (720, 480)] {
            let whole = pictures(&all, frame);
            let screens = super::screens(&all);
            assert_eq!((whole.len(), screens.len()), (3, 3));
            assert!(screens[1].segments.start > 0, "only its own epoch is read");
            assert!(whole[2].x < whole[1].x);
            for (picture, screen) in whole.iter().zip(&screens) {
                assert_eq!(screen.from, picture.pts);
                assert_eq!(screen.to, picture.pts + picture.duration);
                let one = super::screen(&all[screen.segments.clone()], frame).unwrap();
                assert_eq!(
                    (one.x, one.y, one.width, one.height),
                    (picture.x, picture.y, picture.width, picture.height)
                );
                assert_eq!(one.rgba, picture.rgba);
            }
        }
    }

    /// M6.830: a track from outside is hostile: its pictures are found and drawn one by one without a panic, and a
    /// composition that says its video is 65535 pixels square takes no memory for it (16 GiB before).
    #[test]
    fn hostile_tracks_are_drawn_without_a_panic() {
        let all = segments(&[letters(90_000, 270_000), letters(450_000, 540_000)]);
        let bytes: Vec<u8> = all.iter().flat_map(|one| one.data.clone()).collect();
        disccraft_test_support::hostile::for_each_variant_at(&bytes, 150, 150, |_, variant| {
            let mut rest = variant;
            let mut segments = Vec::new();
            while let Some(head) = rest.get(1..3) {
                let length = 3 + usize::from(u16::from_be_bytes([head[0], head[1]]));
                let data = rest.get(..length).unwrap_or(rest);
                rest = rest.get(length..).unwrap_or_default();
                segments.push(PgSegment {
                    pts: 90_000 * segments.len() as i64,
                    dts: 0,
                    data: data.to_vec(),
                });
            }
            for found in super::screens(&segments) {
                let _ = super::screen(&segments[found.segments], (720, 480));
            }
        });
        let shown = |x: u16| Shown {
            object: 1,
            x,
            y: x,
            crop: None,
            forced: false,
        };
        let composition = Composition {
            pts: 0,
            video: (65_535, 65_535),
            palette: 0,
            objects: vec![shown(0), shown(65_000)],
        };
        let objects = BTreeMap::from([(1, (4, 4, vec![1; 16]))]);
        let colours = BTreeMap::from([(1, [235, 128, 128, 255])]);
        assert!(draw(&composition, &objects, &colours, true, (720, 480)).is_none());
    }

    /// M6.809: more colours than a palette holds are put together, close ones first, and a colour comes back as it
    /// was through either matrix.
    #[test]
    fn many_colours_fit_a_palette() {
        let mut picture = pictures(&segments(&[letters(90_000, 270_000)]), (1280, 720)).remove(0);
        let mut rgba_of = super::Pixels::default();
        for at in 0..picture.rgba.iter().count() {
            let at = at as u8;
            rgba_of.push([at, at.wrapping_mul(3), at.wrapping_mul(7), 255 - at / 2]);
        }
        picture.rgba = rgba_of;
        // 256 colours, of which none share their high bits before the low three are put together: a pixel is at most
        // 7 from its group's mean, and the matrix rounds by up to 2.
        let subtitle = indexed(&picture, 1080).unwrap();
        assert!(subtitle.palette.len() <= 256);
        assert_eq!(subtitle.pixels.len(), picture.rgba.iter().count());
        for (pixel, index) in picture.rgba.iter().zip(&subtitle.pixels) {
            let entry = &subtitle.palette[usize::from(*index)];
            let back = rgba([entry.y, entry.cr, entry.cb, entry.alpha], true);
            assert!(
                pixel.iter().zip(&back).all(|(a, b)| a.abs_diff(*b) <= 9),
                "{pixel:?} {back:?}"
            );
        }
        for (hd, lines) in [(true, 1080), (false, 480)] {
            for colour in [[255, 255, 0, 255], [0, 0, 0, 128], [40, 200, 90, 17]] {
                let entry = disccraft_pgs::rgba_to_entry(1, colour, lines);
                let back = rgba([entry.y, entry.cr, entry.cb, entry.alpha], hd);
                assert!(
                    colour.iter().zip(&back).all(|(a, b)| a.abs_diff(*b) <= 2),
                    "{colour:?} {back:?}"
                );
            }
        }
    }

    /// M6.705: a translucent object drawn over another lets it show through (source-over), where before it replaced
    /// it: a half-transparent blue over a solid red is purple and solid, not a half-transparent blue.
    #[test]
    fn overlapping_objects_are_blended() {
        assert_eq!(over([0, 0, 255, 128], [255, 0, 0, 255]), [127, 0, 128, 255]);
        assert_eq!(over([1, 2, 3, 0], [9, 9, 9, 200]), [9, 9, 9, 200]);
        assert_eq!(over([1, 2, 3, 255], [9, 9, 9, 200]), [1, 2, 3, 255]);
        assert_eq!(over([1, 2, 3, 40], [0, 0, 0, 0]), [1, 2, 3, 40]);
        let shown = |object: u16| Shown {
            object,
            x: 10,
            y: 10,
            crop: None,
            forced: false,
        };
        let composition = Composition {
            pts: 0,
            video: (720, 480),
            palette: 0,
            objects: vec![shown(1), shown(2)],
        };
        let objects = BTreeMap::from([(1, (4, 4, vec![1; 16])), (2, (4, 4, vec![2; 16]))]);
        // Red, solid; blue, half transparent (BT.601, video range).
        let (red, blue) = ([81, 240, 90, 255], [41, 110, 240, 128]);
        let colours = BTreeMap::from([(1, red), (2, blue)]);
        let picture = draw(&composition, &objects, &colours, false, (720, 480)).unwrap();
        assert_eq!((picture.width, picture.height), (4, 4));
        let expected = over(rgba(blue, false), rgba(red, false));
        assert_eq!(expected[3], 255);
        assert!(
            picture.rgba.iter().all(|pixel| pixel == expected),
            "{:?}",
            picture.rgba
        );
    }

    /// M6.705: an epoch's objects hold at most so many pixels together; an object past that is left out, and one that
    /// replaces an object of the same id counts only once.
    #[test]
    fn an_epochs_objects_are_bounded_together() {
        let ods = |id: u16| {
            let rle = disccraft_pgs::rle_encode(100, 100, &[1; 100 * 100]).unwrap();
            let mut body = id.to_be_bytes().to_vec();
            body.extend_from_slice(&[0, 0xC0]);
            body.extend_from_slice(&u32::try_from(rle.len() + 4).unwrap().to_be_bytes()[1..]);
            body.extend_from_slice(&[0, 100, 0, 100]);
            body.extend_from_slice(&rle);
            body
        };
        let mut objects = BTreeMap::new();
        let mut partial = BTreeMap::new();
        for id in 0..5 {
            parse_ods(&ods(id), &mut objects, &mut partial, 35_000);
        }
        assert_eq!(objects.keys().copied().collect::<Vec<u16>>(), [0, 1, 2]);
        parse_ods(&ods(2), &mut objects, &mut partial, 35_000);
        assert_eq!(objects.len(), 3);
    }

    /// A track that shows nothing gives no units; segments cut off are read past.
    #[test]
    fn nothing_shown_is_no_unit() {
        let mut segments = segments(&[letters(90_000, 180_000)]);
        for segment in &mut segments {
            segment.data.truncate(3);
        }
        assert!(pictures(&segments, (720, 480)).is_empty());
        assert!(units(&[]).unwrap().units.is_empty());
    }
}
