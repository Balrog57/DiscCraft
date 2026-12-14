//! M6.877: a group of pictures on every chapter of a clip that is encoded for an HD title.
//!
//! A player can only start at an I picture. The encoders start a group each second at most, wherever that is, so "next
//! chapter" started up to a second before the chapter, with the end of the scene before it. An encode with a group on each
//! chapter would have to be made again whenever one of them is moved: hours, for a film. So the clip's encode stays as it
//! is (and in the cache), and only the groups a chapter is in are encoded again, up to the chapter and from it on: a second
//! or two for each, in two passes and of the size they had, so they look as they did. Their pictures take the places of the same ones of the long encode.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use disccraft_project::Tick;
use disccraft_transcode::RateMode;
use disccraft_transcode::hd::{AccessUnit, HdCodec, HdOptions, HdPart, mpeg2_gop};

use super::hd::{
    ClipCoding, HdSource, Stretch, black_part, cached_paths, encoded, frame_of_90k, frame_to_90k,
    join_hd_clips, trim_tick,
};
use super::{BdError, invalid};

/// The fewest pictures between two starts of an encoder: two IDR pictures next to each other must tell themselves apart
/// (`idr_pic_id`), which two encodes' do not.
pub(crate) const NEAREST: u64 = 2;
/// The steps (kbit/s) of the rate a group is encoded again at, and the least of them.
pub(crate) const RATE_STEP: u32 = 500;
/// The hundredths of the size the pictures had that they are encoded again in: less only when a player's buffer would not
/// hold them with the I picture there is more.
const SHARES: [u32; 3] = [100, 85, 70];

/// A part of a title's video: where it is read from, and its access units, timed from 0.
pub(crate) type Part = (HdSource, Vec<AccessUnit>);

/// A part of a title, and where it comes from.
#[derive(Clone)]
pub(crate) struct Piece<'a> {
    pub(crate) part: Part,
    /// How its clip was encoded (`None`: the black of a gap, and what goes on the disc as it is).
    pub(crate) encode: Option<&'a Encode>,
    /// The number of its first picture in the clip.
    pub(crate) first: u64,
}

impl<'a> Piece<'a> {
    /// The parts a clip is made of, one after the other.
    fn of(parts: Vec<Part>, encode: Option<&'a Encode>) -> impl Iterator<Item = Self> {
        let mut next = 0_u64;
        parts.into_iter().map(move |part| {
            let first = next;
            // (Each of an encoded clip's units is a picture.)
            next = next.saturating_add(u64::try_from(part.1.len()).unwrap_or(u64::MAX));
            Self {
                part,
                encode,
                first,
            }
        })
    }
}

/// How a clip of a title was encoded: what it takes to encode some of its pictures again.
pub(crate) struct Encode {
    /// The clip's file.
    pub(crate) source: PathBuf,
    /// The time in it of the clip's first picture.
    pub(crate) from: Tick,
    /// The encoder's options, at the clip's own rates.
    pub(crate) options: HdOptions,
    /// What the cache's name says of the clip's quality.
    pub(crate) coding: ClipCoding,
    /// What the progress says is being made.
    pub(crate) label: String,
}

/// The title the clips are of.
pub(crate) struct Title<'a> {
    /// Where its encodes are kept.
    pub(crate) cache_dir: &'a Path,
    /// The cache's name for its format.
    pub(crate) format: &'a str,
    /// Its frames a second (numerator, denominator), and whether it is interlaced.
    pub(crate) rate: ((u32, u32), bool),
    /// The encoder's options for its gaps.
    pub(crate) options: &'a HdOptions,
}

/// Pictures of a clip that are encoded again, from the start of one of its groups to the start of a later one.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Again {
    /// The numbers of the pictures an encode starts with, the first one's first.
    starts: Vec<u64>,
    /// The picture after the last one.
    end: u64,
    /// Their access units among the clip's.
    units: Range<usize>,
}

/// The pictures of a clip of `units` that have to be encoded again (`rate`: the clip's frames a second) for a group to start
/// with each of its pictures `chapters` (in order), none longer than `longest` pictures and none shorter than a quarter of a
/// `second` of them, where the clip has room (so few share no bits with the I picture they start with). A chapter on the
/// clip's second picture, or on its last, has no room at all.
fn again(
    units: &[AccessUnit],
    rate: (u32, u32),
    chapters: &[u64],
    (longest, second): (u64, u64),
) -> Vec<Again> {
    let apart = (second / 4).max(NEAREST);
    let count = u64::try_from(units.len()).unwrap_or(u64::MAX);
    // The pictures a group starts with that nothing before them is shown after (a closed group): the clip can be cut there.
    let mut keys: Vec<u64> = Vec::new();
    let mut shown = -1_i64;
    for (at, unit) in units.iter().enumerate() {
        let Some(frame) = frame_of_90k(unit.pts, rate) else {
            return Vec::new();
        };
        if unit.keyframe && shown < frame && i64::try_from(at).is_ok_and(|at| at == frame) {
            keys.push(at as u64);
        }
        shown = shown.max(frame);
    }
    // (One with pictures missing is not for this: its units are not its pictures' numbers.)
    if i64::try_from(count).map(|count| count - 1) != Ok(shown) {
        return Vec::new();
    }
    let mut found: Vec<Again> = Vec::new();
    for &chapter in chapters {
        if keys.binary_search(&chapter).is_ok() || chapter.saturating_add(NEAREST) > count {
            continue;
        }
        let before = keys.partition_point(|key| key.saturating_add(apart) <= chapter);
        let Some(&first) = keys
            .get(before.saturating_sub(1))
            .filter(|key| key.saturating_add(NEAREST) <= chapter)
        else {
            continue;
        };
        let after = keys.partition_point(|key| *key < chapter.saturating_add(apart));
        let end = keys.get(after).copied().unwrap_or(count);
        match found.last_mut() {
            Some(last) if first < last.end => {
                if last
                    .starts
                    .last()
                    .is_some_and(|start| start.saturating_add(NEAREST) <= chapter)
                {
                    last.starts.push(chapter);
                    last.end = last.end.max(end);
                }
            }
            _ => found.push(Again {
                starts: vec![first, chapter],
                end,
                units: 0..0,
            }),
        }
    }
    for again in &mut found {
        // Two groups (one that starts right before the chapter, and the one before that) are cut in the middle instead of
        // a picture before the end.
        let mut starts = Vec::with_capacity(again.starts.len());
        let ends = again.starts.iter().skip(1).chain([&again.end]);
        for (&start, &end) in again.starts.iter().zip(ends) {
            let pictures = end.saturating_sub(start);
            let groups = pictures.div_ceil(longest.max(NEAREST)).max(1);
            starts.extend((0..groups).map(|group| start + pictures * group / groups));
        }
        again.starts = starts;
        // (Every unit is at its picture's number where a closed group starts.)
        let unit = |picture: Option<&u64>| {
            usize::try_from(picture.copied().unwrap_or_default()).unwrap_or(usize::MAX)
        };
        again.units = unit(again.starts.first())..unit(Some(&again.end));
    }
    found
}

/// The lengths a gap of `pictures` black ones is made in, for a group to start with each of `chapters` (in order) that has
/// room (M6.878).
fn black(pictures: u64, chapters: &[u64]) -> Vec<u64> {
    let mut lengths = Vec::new();
    let mut from = 0_u64;
    for &chapter in chapters {
        if chapter >= from.saturating_add(NEAREST) && chapter.saturating_add(NEAREST) <= pictures {
            lengths.push(chapter.saturating_sub(from));
            from = chapter;
        }
    }
    lengths.push(pictures.saturating_sub(from));
    lengths
}

/// The picture (of `rate` a second) nearest the time `time` (27 MHz) of a title.
fn picture_at(time: i64, rate: (u32, u32)) -> Option<u64> {
    let per = i128::from(rate.1) * 27_000_000;
    if per == 0 {
        return None;
    }
    u64::try_from((i128::from(time) * i128::from(rate.0) + per / 2).div_euclid(per)).ok()
}

/// The kilobits a second a group is encoded again at for the pictures `start..end` of a clip of `units` to look as they did:
/// what they took, with an I picture as large as `key` bytes in front (`share` hundredths of that); no more than `peak`.
fn kbps(
    (start, end): (u64, u64),
    units: &[AccessUnit],
    rate: (u32, u32),
    (key, share, peak): (u32, u32, u32),
) -> u32 {
    let bytes = units
        .iter()
        .filter(|unit| {
            !unit.keyframe
                && frame_of_90k(unit.pts, rate)
                    .and_then(|frame| u64::try_from(frame).ok())
                    .is_some_and(|frame| (start.saturating_add(1)..end).contains(&frame))
        })
        .map(|unit| u64::from(unit.len))
        .sum::<u64>();
    let bits = bytes.saturating_add(u64::from(key)) as f64 * 8.0 * f64::from(share) / 100.0;
    let pictures = end.saturating_sub(start).max(1) as f64;
    // `as` saturates.
    let kbps = (bits * f64::from(rate.0) / f64::from(rate.1.max(1)) / pictures / 1000.0) as u32;
    kbps.max(1)
        .checked_next_multiple_of(RATE_STEP)
        .unwrap_or(u32::MAX)
        .min(peak)
}

/// The pictures `again` of the clip that was made by `encode`, encoded again in `share` hundredths of the size they had: a
/// part for each group. `None` when they did not come out as they have to be.
fn made(
    (encode, units): (&Encode, &[AccessUnit]),
    (again, share): (&Again, u32),
    title: &Title<'_>,
    progress: &mut dyn FnMut(f32),
) -> Result<Option<Vec<Part>>, BdError> {
    let (rate, _) = title.rate;
    let replaced = units.get(again.units.clone()).unwrap_or_default();
    let key = replaced.first().map_or(0, |unit| unit.len);
    let mut parts = Vec::with_capacity(again.starts.len());
    let ends = again.starts.iter().skip(1).chain([&again.end]);
    for (number, (&start, &end)) in again.starts.iter().zip(ends).enumerate() {
        let options = match encode.options.mode {
            RateMode::Cbr => encode.options.clone(),
            RateMode::Vbr | RateMode::Vbr2Pass => HdOptions {
                target_kbps: kbps(
                    (start, end),
                    replaced,
                    rate,
                    (key, share, encode.options.max_kbps),
                ),
                mode: RateMode::Vbr2Pass,
                ..encode.options.clone()
            },
        };
        let of = again.starts.len().max(1) as f32;
        let part = pictures_again((encode, start..end), &options, title, &mut |fraction| {
            progress((number as f32 + fraction) / of);
        })?;
        let Some(part) = part else { return Ok(None) };
        parts.push(part);
    }
    Ok(Some(parts))
}

/// The pictures `range` of the clip that was made by `encode`, encoded again with `options` (and kept in the cache). `None`
/// when they did not come out as they have to be.
pub(crate) fn pictures_again(
    (encode, range): (&Encode, Range<u64>),
    options: &HdOptions,
    title: &Title<'_>,
    progress: &mut dyn FnMut(f32),
) -> Result<Option<Part>, BdError> {
    let out_of_range = || invalid("trim point out of range");
    let (quality, rendering, _) = encode.coding;
    let start = u32::try_from(range.start).map_err(|_| out_of_range())?;
    let from = trim_tick(start, title.rate.0)?;
    let pictures = disccraft_dvd::Encoded {
        from: Tick(encode.from.0.checked_add(from.0).ok_or_else(out_of_range)?),
        frames: u32::try_from(range.end.saturating_sub(range.start)).map_err(|_| out_of_range())?,
    };
    let (es, index, scan) = cached_paths(
        title.cache_dir,
        &encode.source,
        (
            (title.format, title.rate),
            (options.target_kbps, options.max_kbps),
            (quality, rendering, options.mode),
        ),
        Stretch::Pictures(pictures),
    )?;
    let units = encoded(
        &encode.source,
        (&es, &index, scan.as_deref()),
        (
            options,
            &HdPart {
                range: (pictures.from, None),
                pictures: Some(u64::from(pictures.frames)),
                between: true,
            },
        ),
        progress,
    )?;
    // (A scene that starts with its last picture gives two IDR pictures in a row.)
    let twice = options.codec == HdCodec::H264
        && units.len() > 1
        && units.last().is_some_and(|unit| unit.keyframe);
    let whole = units.len() == pictures.frames as usize && !twice;
    Ok(whole.then_some((HdSource::Encoded(es), units)))
}

/// The access units `range` of `units`, one a picture, timed from 0.
pub(crate) fn from_to(
    units: &[AccessUnit],
    range: Range<usize>,
    rate: (u32, u32),
) -> Result<Vec<AccessUnit>, BdError> {
    let first = i64::try_from(range.start).unwrap_or(i64::MAX);
    let moved = |time: i64| {
        frame_of_90k(time, rate)
            .and_then(|frame| frame.checked_sub(first))
            .and_then(|frame| frame_to_90k(frame, rate))
            .ok_or_else(|| invalid("HD time stamp out of range"))
    };
    let units = units.get(range).unwrap_or_default();
    units
        .iter()
        .map(|unit| {
            Ok(AccessUnit {
                pts: moved(unit.pts)?,
                dts: moved(unit.dts)?,
                ..unit.clone()
            })
        })
        .collect()
}

/// The clip `part` with the pictures of each of `again` from the parts beside them.
fn with_those(
    (source, units): &Part,
    again: &[(Again, Vec<Part>)],
    rate: (u32, u32),
) -> Result<Vec<Part>, BdError> {
    let mut parts = Vec::new();
    let own = |parts: &mut Vec<Part>, range: Range<usize>| -> Result<(), BdError> {
        let units = from_to(units, range, rate)?;
        if !units.is_empty() {
            parts.push((source.clone(), units));
        }
        Ok(())
    };
    let mut at = 0;
    for (again, made) in again {
        own(&mut parts, at..again.units.start)?;
        parts.extend(made.iter().cloned());
        at = again.units.end;
    }
    own(&mut parts, at..units.len())?;
    Ok(parts)
}

/// The parts of a title (`starts`: the picture each starts with) with a group of pictures on each of its chapters (`chapters`:
/// 27 MHz from the title's start), in those of them that were encoded (`encodes`, by their number; `None`: the
/// black of a gap). A chapter stays where
/// it was, up to a second behind the start of its group, when a player's buffer would not hold the pictures otherwise.
pub(crate) fn on_chapters<'a>(
    parts: Vec<Part>,
    (encodes, starts): (&'a BTreeMap<usize, Option<Encode>>, &[u64]),
    chapters: &[i64],
    title: &Title<'_>,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<Vec<Piece<'a>>, BdError> {
    let (rate, _) = title.rate;
    let mut chapters: Vec<u64> = chapters
        .iter()
        .filter_map(|time| picture_at(*time, rate))
        .collect();
    chapters.sort_unstable();
    chapters.dedup();
    // A group is a second long at most (MPEG-2's a little shorter).
    let second = rate.0.div_ceil(rate.1.max(1));
    let mut pieces = Vec::with_capacity(parts.len());
    for (number, part) in parts.into_iter().enumerate() {
        let Some(encoded) = encodes.get(&number) else {
            pieces.extend(Piece::of(vec![part], None));
            continue;
        };
        let start = starts.get(number).copied().unwrap_or_default();
        let end = number
            .checked_add(1)
            .and_then(|next| starts.get(next))
            .copied()
            .unwrap_or(u64::MAX);
        let inside: Vec<u64> = chapters
            .iter()
            .filter(|chapter| (start..end).contains(chapter))
            .map(|chapter| chapter.saturating_sub(start))
            .collect();
        let Some(encode) = encoded else {
            let pictures = u64::try_from(part.1.len()).unwrap_or(u64::MAX);
            for pictures in black(pictures, &inside) {
                let part = black_part(title.cache_dir, pictures, title.format, title.options)?;
                pieces.extend(Piece::of(vec![part], None));
            }
            continue;
        };
        let mpeg2 = encode.options.codec == HdCodec::Mpeg2;
        let longest = if mpeg2 { mpeg2_gop(second) } else { second };
        let found = again(
            &part.1,
            rate,
            &inside,
            (u64::from(longest), u64::from(second)),
        );
        // (What a player's buffer does not hold of the long encode alone is not for this to tell.)
        let held = |parts: &[Part]| -> Result<bool, BdError> {
            let (_, units) = join_hd_clips(parts.to_vec(), rate)?;
            Ok(disccraft_dvd::fits_a_buffer(&units, mpeg2))
        };
        let alone = found.is_empty() || held(std::slice::from_ref(&part))?;
        let of = found.len().max(1) as f32;
        let mut groups: Vec<(Again, Vec<Part>)> = Vec::with_capacity(found.len());
        for (done, again) in found.into_iter().enumerate() {
            for share in SHARES {
                let made = made((encode, &part.1), (&again, share), title, &mut |fraction| {
                    progress(&encode.label, (done as f32 + fraction) / of);
                })?;
                let Some(made) = made else { break };
                groups.push((again.clone(), made));
                if !alone || held(&with_those(&part, &groups, rate)?)? {
                    break;
                }
                let _ = groups.pop();
            }
        }
        let made = if groups.is_empty() {
            vec![part]
        } else {
            with_those(&part, &groups, rate)?
        };
        pieces.extend(Piece::of(made, Some(encode)));
    }
    Ok(pieces)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::unreachable)]

    use disccraft_transcode::hd::AccessUnit;

    use super::{Again, again, black, kbps, picture_at, with_those};
    use crate::hd::HdSource;

    const RATE: (u32, u32) = (24_000, 1001);

    fn time(frame: i64) -> i64 {
        crate::hd::frame_to_90k(frame, RATE).unwrap()
    }

    /// A clip of as many pictures, in groups of 24 and each with a B picture behind every P picture.
    fn clip(pictures: i64) -> Vec<AccessUnit> {
        let mut units = Vec::new();
        for first in (0..pictures).step_by(24) {
            let end = (first + 24).min(pictures);
            let mut shown = vec![first];
            let mut at = first + 1;
            while at < end {
                let anchor = (at + 1).min(end - 1);
                shown.push(anchor);
                if anchor > at {
                    shown.push(at);
                }
                at = anchor + 1;
            }
            for frame in shown {
                let number = units.len() as i64;
                units.push(AccessUnit {
                    offset: number as u64 * 100,
                    len: if frame == first { 50_000 } else { 10_000 },
                    pts: time(frame),
                    dts: time(number - 1),
                    keyframe: frame == first,
                });
            }
        }
        units
    }

    /// Where the groups of a clip of as many pictures are cut for its chapters.
    fn cuts(pictures: i64, chapters: &[u64]) -> Vec<(Vec<u64>, u64)> {
        again(&clip(pictures), RATE, chapters, (24, 24))
            .into_iter()
            .map(|again| {
                assert_eq!(again.units, again.starts[0] as usize..again.end as usize);
                (again.starts, again.end)
            })
            .collect()
    }

    #[test]
    fn only_the_groups_with_a_chapter_are_encoded_again() {
        // On a group's start there is one already. (Picture 100 is too near to the start of its own.)
        assert!(cuts(240, &[0, 24, 72]).is_empty());
        assert_eq!(cuts(240, &[30]), [(vec![24, 30], 48)]);
        assert_eq!(
            cuts(240, &[30, 100, 110, 200]),
            [
                (vec![24, 30], 48),
                (vec![72, 86, 100, 110], 120),
                (vec![192, 200], 216)
            ]
        );
        // The last group ends with the clip.
        assert_eq!(cuts(230, &[228]), [(vec![216, 228], 230)]);
        // No room for a group: the clip's second picture, and its last one.
        assert!(cuts(230, &[1, 229]).is_empty());
    }

    /// A chapter beside the start of a group: no group of one picture, and none longer than a second.
    #[test]
    fn a_chapter_beside_a_group_is_cut_with_the_next_one() {
        assert_eq!(cuts(240, &[25]), [(vec![0, 12, 25], 48)]);
        assert_eq!(cuts(240, &[23]), [(vec![0, 23, 35], 48)]);
        // Two that are too near: the first one of them.
        assert_eq!(cuts(240, &[30, 31]), [(vec![24, 30], 48)]);
        // Four pictures before the next group: up to the one after that, in two halves.
        assert_eq!(cuts(240, &[44]), [(vec![24, 44, 58], 72)]);
        // Two in groups that meet.
        assert_eq!(cuts(240, &[47, 50]), [(vec![24, 47, 50], 72)]);
    }

    /// An open group (pictures before its I picture that are decoded after it) is no place to cut a clip at, and neither is
    /// any in a clip with a picture missing.
    #[test]
    fn clips_are_cut_at_closed_groups_only() {
        let mut units = clip(72);
        // The last picture of the first group is decoded after the second one's I picture.
        let (a, b) = (units[23].pts, units[24].pts);
        assert!(a < b);
        units.swap(23, 24);
        let found = again(&units, RATE, &[30], (24, 24));
        assert_eq!(found[0].starts.first(), Some(&0));
        assert_eq!(found[0].end, 48);
        let mut units = clip(72);
        let _ = units.remove(40);
        assert!(again(&units, RATE, &[30], (24, 24)).is_empty());
        assert!(again(&[], RATE, &[30], (24, 24)).is_empty());
    }

    /// M6.878: the black between two clips is cut at its chapters, when there are two pictures on both sides.
    #[test]
    fn a_gap_is_cut_at_its_chapters() {
        assert_eq!(black(50, &[]), [50]);
        assert_eq!(black(50, &[0]), [50]);
        assert_eq!(black(50, &[1, 20, 21, 30, 49]), [20, 10, 20]);
    }

    #[test]
    fn a_chapter_is_on_the_picture_nearest_to_it() {
        // Frame 101 of 29.97 a second is picture 80.8 of 23.976.
        let time = 101 * 1001 * 27_000_000 / 30_000;
        assert_eq!(picture_at(time, RATE), Some(81));
        assert_eq!(picture_at(0, RATE), Some(0));
        assert_eq!(picture_at(-27_000_000, RATE), None);
        assert_eq!(picture_at(27_000_000, (25, 0)), None);
    }

    /// The rate is what the pictures took, the first of them as an I picture.
    #[test]
    fn the_rate_is_the_one_the_pictures_had() {
        let units = clip(72);
        // 50 000 + 17 x 10 000 bytes in 0.75 s: 2 344 kbit/s.
        let peak = |peak| kbps((30, 48), &units, RATE, (50_000, 100, peak));
        assert_eq!(peak(38_000), 2_500);
        assert_eq!(peak(2_000), 2_000);
        assert_eq!(kbps((30, 48), &units, RATE, (50_000, 85, 38_000)), 2_000);
        // The I picture there was (48) is not among them: 50 000 + 18 x 10 000 bytes in 0.83 s.
        assert_eq!(kbps((40, 60), &units, RATE, (50_000, 100, 38_000)), 2_500);
        assert_eq!(kbps((0, 2), &[], RATE, (0, 100, 38_000)), 500);
    }

    #[test]
    fn the_new_groups_take_the_places_of_the_old_ones() {
        let own = (HdSource::File("own".into()), clip(96));
        let part = |name: &str, pictures| (HdSource::File(name.into()), clip(pictures));
        let group = |starts: Vec<u64>, end: u64| Again {
            units: starts[0] as usize..end as usize,
            starts,
            end,
        };
        let groups = [
            (group(vec![0, 10], 24), vec![part("a", 10), part("b", 14)]),
            (group(vec![48, 60], 72), vec![part("c", 12), part("d", 12)]),
        ];
        let parts = with_those(&own, &groups, RATE).unwrap();
        let names: Vec<(String, usize)> = parts
            .iter()
            .map(|(source, units)| match source {
                HdSource::File(path) => (path.display().to_string(), units.len()),
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(
            names,
            [
                ("a", 10),
                ("b", 14),
                ("own", 24),
                ("c", 12),
                ("d", 12),
                ("own", 24)
            ]
            .map(|(name, units)| (name.to_owned(), units))
        );
        // Its own units are where they were in its file, and timed from the first of them.
        assert_eq!(parts[2].1[0].offset, 2_400);
        assert_eq!((parts[2].1[0].pts, parts[2].1[0].dts), (0, time(-1)));
        assert_eq!(parts[5].1[0].offset, 7_200);
        assert_eq!(parts[5].1[0].pts, 0);
        // One picture after the other, as before.
        let (_, units) = crate::hd::join_hd_clips(parts, RATE).unwrap();
        let mut shown: Vec<i64> = units.iter().map(|unit| unit.pts).collect();
        shown.sort_unstable();
        assert_eq!(shown, (0..96).map(time).collect::<Vec<_>>());
        assert!(units.array_windows().all(|[a, b]| a.dts < b.dts));
    }
}
