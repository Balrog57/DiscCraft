//! M6.1034: the groups of pictures (GOPs) of a video that are longer than a second, which a Blu-ray player is not promised to
//! take: what goes on a disc as it is keeps its own.
//!
//! They are found in the index of the file, where [`crate::other_kinds`] looks too (one reading answers both), and
//! remembered. The index of H.264 tells of the IDR pictures and of those marked as places to start at: a camcorder's or a
//! broadcast's I pictures between them, which say no more than that, start GOPs too. So it is looked whether a file has such
//! pictures, at a few places (all of them would be the whole of a long recording). Where it has them, only the GOPs at those
//! places are known.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::media_cache::FileKey;
use crate::mpeg2_groups::Groups;

/// The GOPs of a video longer than a second.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LongGroups {
    /// From when on each is shown, and for how long (seconds; the first picture shown is at 0), in order.
    pub groups: Vec<(f64, f64)>,
    /// The most bits a second the video has: what its stream says it keeps to, else those of its fastest second.
    pub rate: f64,
}

/// How much longer than a second one is: more than 30 frames of 29.97 a second are (and what a file's times are rounded by),
/// less than one more picture of 60 makes.
const SECOND: f64 = 1.01;
/// At how many places a file is looked into for I pictures that its index does not tell of.
const PLACES: usize = 8;
/// How many pictures are looked at from each place on.
const LOOKS: usize = 1000;

/// A coded picture of a file, as its index has it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Picture {
    /// When it is shown (seconds).
    pub(crate) time: f64,
    /// Its bytes.
    pub(crate) size: u32,
    /// Whether a GOP starts with it.
    pub(crate) key: bool,
}

/// When `pictures` end, and how long one is shown.
fn end_of(pictures: &[Picture]) -> Option<(f64, f64)> {
    let times = || pictures.iter().map(|picture| picture.time);
    let (first, last) = (
        times().min_by(f64::total_cmp)?,
        times().max_by(f64::total_cmp)?,
    );
    let each = (last - first) / pictures.len().saturating_sub(1).max(1) as f64;
    Some((last + each, each))
}

/// The bits of the fastest second of `pictures`, each shown for `each` seconds.
fn fastest(pictures: &[Picture], each: f64) -> f64 {
    if each <= 0.0 {
        return 0.0;
    }
    // (As many as make a second, or all of a shorter video.)
    let count = ((1.0 / each).round() as usize).clamp(1, pictures.len().max(1));
    let mut bytes = 0_u64;
    let mut most = 0_u64;
    for (at, picture) in pictures.iter().enumerate() {
        bytes = bytes.saturating_add(u64::from(picture.size));
        let gone = at.checked_sub(count).and_then(|gone| pictures.get(gone));
        bytes = bytes.saturating_sub(gone.map_or(0, |gone| u64::from(gone.size)));
        most = most.max(bytes);
    }
    most as f64 * 8.0 / (count as f64 * each)
}

/// The GOPs longer than a second of a video of `pictures` (in decoding order), which says it has at most `stated` bits a
/// second. `opens` tells of a picture that is not marked as a key picture whether it starts a GOP; `None` when the marks
/// tell it all.
pub(crate) fn of_pictures(
    pictures: &[Picture],
    stated: Option<u64>,
    opens: Option<&dyn Fn(usize) -> bool>,
) -> LongGroups {
    let Some((end, each)) = end_of(pictures) else {
        return LongGroups::default();
    };
    let stated = stated.filter(|rate| *rate > 0).map(|rate| rate as f64);
    let rate = stated.unwrap_or_else(|| fastest(pictures, each));
    let time = |picture: usize| pictures.get(picture).map_or(end, |picture| picture.time);
    // (Where a recording has a hole, there are fewer pictures than its times tell of.)
    let length = |(from, to): (usize, usize)| {
        let pictures = to.saturating_sub(from) as f64 * each;
        pictures.min(time(to) - time(from))
    };
    let keys = pictures.iter().enumerate().filter(|(_, own)| own.key);
    let mut keys: Vec<usize> = keys.map(|(number, _)| number).collect();
    keys.push(pictures.len());
    let mut long: Vec<(usize, usize)> =
        keys.array_windows().map(|&[from, to]| (from, to)).collect();
    long.retain(|group| length(*group) > SECOND);
    if let Some(opens) = opens
        && let Some(known) = between(&long, opens)
    {
        long = known;
        long.retain(|group| length(*group) > SECOND);
    }
    LongGroups {
        groups: long
            .into_iter()
            .map(|group| (time(group.0), length(group)))
            .collect(),
        rate,
    }
}

/// The GOPs at the places that are looked at in `spans` (each from one key picture up to the next), when there are pictures
/// among theirs that `opens` says start GOPs; `None` when there are none: each is one GOP then, as far as is known.
fn between(spans: &[(usize, usize)], opens: &dyn Fn(usize) -> bool) -> Option<Vec<(usize, usize)>> {
    let mut places: Vec<(usize, usize, usize)> = Vec::new();
    if spans.len() > PLACES {
        // The longest is the one that is told of.
        let longest = spans
            .iter()
            .max_by_key(|(from, to)| to.saturating_sub(*from));
        let spread = (0..PLACES).filter_map(|place| spans.get(place * spans.len() / PLACES));
        places.extend(spread.chain(longest).map(|&(from, to)| (from, from, to)));
    } else {
        let each = PLACES / spans.len().max(1);
        for &(from, to) in spans {
            let step = to.saturating_sub(from) / each.max(1);
            places.extend((0..each).map(|place| (from, from + place * step, to)));
        }
    }
    let mut found = false;
    let mut groups = Vec::new();
    for (key, place, to) in places {
        let next =
            |after: usize| (after..to.min(after.saturating_add(LOOKS))).find(|at| opens(*at));
        let start = if place == key { Some(key) } else { next(place) };
        let Some(start) = start else {
            continue;
        };
        let after = next(start.saturating_add(1));
        found |= start != key || after.is_some();
        // (One with no end among the pictures looked at is not known.)
        let is_seen = to.saturating_sub(start) <= LOOKS;
        groups.extend(after.or(is_seen.then_some(to)).map(|end| (start, end)));
    }
    groups.sort_unstable();
    groups.dedup();
    found.then_some(groups)
}

/// The bit rate that the first MPEG-2 sequence header in `bytes` says (ISO/IEC 13818-2 6.3.3: 18 bits of 400 bit/s, all of
/// them set for one that is not said).
pub(crate) fn mpeg2_rate(bytes: &[u8]) -> Option<u64> {
    let at = bytes.windows(4).position(|code| code == [0, 0, 1, 0xB3])?;
    let [high, middle, low] = *bytes.get(at.checked_add(8)?..)?.first_chunk::<3>()?;
    let value = u64::from(high) << 10 | u64::from(middle) << 2 | u64::from(low) >> 6;
    (value != 0x3_FFFF).then_some(value * 400)
}

/// The GOPs longer than a second of an MPEG-2 elementary stream with `groups`, whose first bytes are `head`.
fn of_groups(groups: &Groups, head: &[u8]) -> LongGroups {
    let field = groups.gops.frame as f64 / 27e6 / 2.0;
    let length = |fields: i64| fields as f64 * field;
    let all = groups.before.iter().zip(groups.lengths());
    let stated = mpeg2_rate(head).filter(|rate| *rate > 0);
    let rate = stated.map_or_else(
        || {
            let sizes = groups.offsets.array_windows();
            let sizes = sizes.map(|[from, to]| to.saturating_sub(*from) as f64 * 8.0);
            let rates = sizes.zip(groups.lengths().map(length));
            let rates = rates.filter(|(_, seconds)| *seconds > 0.0);
            rates.fold(0.0, |most, (bits, seconds)| f64::max(most, bits / seconds))
        },
        |rate| rate as f64,
    );
    LongGroups {
        groups: all
            .map(|(before, fields)| (length(*before), length(fields)))
            .filter(|(_, seconds)| *seconds > SECOND)
            .collect(),
        rate,
    }
}

/// The name they are remembered under on disk ([`crate::store_blob`]), and as what.
const BLOB: &str = "longgroups1";

fn encode(long: &LongGroups) -> String {
    format!(
        "{}\n{}",
        long.rate,
        crate::picture_kinds::text(&long.groups)
    )
}

fn decode(bytes: &[u8]) -> Option<LongGroups> {
    let (rate, groups) = std::str::from_utf8(bytes).ok()?.split_once('\n')?;
    Some(LongGroups {
        groups: crate::picture_kinds::parts_in(groups)?,
        rate: rate.parse().ok()?,
    })
}

type Known = HashMap<FileKey, Arc<LongGroups>>;
static KNOWN: Mutex<Option<Known>> = Mutex::new(None);

/// Remembers that the file `path` has the GOPs `long`.
pub(crate) fn remember(path: &Path, long: LongGroups) -> Arc<LongGroups> {
    crate::store_blob(BLOB, path, encode(&long).as_bytes());
    know(path, long)
}

fn know(path: &Path, long: LongGroups) -> Arc<LongGroups> {
    let long = Arc::new(long);
    if let Some(key) = FileKey::of(path)
        && let Ok(mut known) = KNOWN.lock()
    {
        let _ = known.get_or_insert_default().insert(key, Arc::clone(&long));
    }
    long
}

/// The GOPs of the MPEG-2 or H.264 video of `path` that are longer than a second; none for a file that cannot be looked into.
/// The answer is remembered.
#[must_use]
pub fn long_groups(path: &Path) -> Arc<LongGroups> {
    let known = FileKey::of(path).and_then(|key| {
        let known = KNOWN.lock().ok()?;
        known.as_ref()?.get(&key).cloned()
    });
    if let Some(known) = known {
        return known;
    }
    if crate::mpeg2_groups::is_elementary(path)
        && let Some(groups) = crate::mpeg2_groups::groups(path)
    {
        /// More than the sequence header at its start.
        const HEAD: u64 = 64 << 10;
        let mut head = Vec::new();
        if let Ok(file) = std::fs::File::open(path) {
            let _ = std::io::Read::read_to_end(&mut std::io::Read::take(file, HEAD), &mut head);
        }
        return know(path, of_groups(&groups, &head));
    }
    let remembered = crate::cached_blob(BLOB, path).and_then(|blob| decode(&blob));
    match remembered {
        Some(remembered) => know(path, remembered),
        None => crate::picture_kinds::look_and_remember(path).1,
    }
}

#[cfg(test)]
mod tests {
    use super::{LOOKS, LongGroups, Picture, decode, encode, mpeg2_rate, of_pictures};

    /// 23.976 pictures a second.
    const FRAME: f64 = 1001.0 / 24_000.0;

    /// `count` pictures of 50 000 bytes, in decoding order, those that `is_key` tells of being key pictures.
    fn pictures(count: usize, is_key: impl Fn(usize) -> bool) -> Vec<Picture> {
        (0..count)
            .map(|number| Picture {
                time: number as f64 * FRAME,
                size: 50_000,
                key: is_key(number),
            })
            .collect()
    }

    /// The first pictures and the lengths of the GOPs `long` has, in pictures.
    fn found(long: &LongGroups) -> Vec<(i64, i64)> {
        let pictures = |seconds: f64| (seconds / FRAME).round() as i64;
        let groups = long.groups.iter();
        groups
            .map(|(start, length)| (pictures(*start), pictures(*length)))
            .collect()
    }

    #[test]
    fn groups_longer_than_a_second_are_found() {
        let none = |_: usize| false;
        let of = |count: usize, every: usize| {
            let pictures = pictures(count, |number| number % every == 0);
            let long = of_pictures(&pictures, None, Some(&none));
            // All of them, when the index tells of them all.
            assert_eq!(long, of_pictures(&pictures, None, None));
            found(&long)
        };
        assert_eq!(of(240, 24), []);
        assert_eq!(of(50, 25), [(0, 25), (25, 25)]);
        assert_eq!(of(600, 250), [(0, 250), (250, 250), (500, 100)]);
        // The last one ends with the video.
        assert_eq!(of(264, 250), [(0, 250)]);
        assert_eq!(of(30_000, 250).len(), 120);
        // (One picture, and none.)
        assert_eq!(of(1, 1), []);
        assert_eq!(of(0, 1), []);
        // One GOP of the whole file, longer than is looked at.
        assert_eq!(of(3_000, 3_000), [(0, 3_000)]);
        // Pictures before the first key picture are of no GOP.
        let late = pictures(80, |number| number == 40);
        assert_eq!(found(&of_pictures(&late, None, Some(&none))), [(40, 40)]);
        // A recording that stopped for five seconds has no long GOP there.
        let mut stopped = pictures(6_000, |number| number % 12 == 0);
        for picture in stopped.iter_mut().skip(3_006) {
            picture.time += 5.0;
        }
        assert_eq!(found(&of_pictures(&stopped, None, Some(&none))), []);
    }

    /// A camcorder's or a broadcast's stream, whose index tells of few of the pictures that start GOPs, or but the first.
    #[test]
    fn groups_the_index_does_not_tell_of_are_looked_for() {
        for keys in [120_000, 9_600, 480] {
            let pictures = pictures(40_000, |number| number % keys == 0);
            let looked = std::cell::Cell::new(0_usize);
            let of = |every: usize| {
                looked.set(0);
                let opens = |number: usize| {
                    looked.set(looked.get() + 1);
                    number.is_multiple_of(every)
                };
                found(&of_pictures(&pictures, None, Some(&opens)))
            };
            assert_eq!(of(12), []);
            assert_eq!(of(24), []);
            let long = of(60);
            assert!(!long.is_empty(), "{keys}");
            assert!(
                long.iter()
                    .all(|(start, length)| start % 60 == 0 && *length == 60)
            );
            // (Not the whole of a long recording.)
            assert!(looked.get() < 20 * LOOKS, "{}", looked.get());
            // One whose end is not seen is not told of.
            assert_eq!(
                of(2 * LOOKS).iter().find(|(_, length)| *length > 2_000),
                None
            );
        }
    }

    #[test]
    fn the_rate_is_what_the_stream_says_or_its_fastest_second() {
        let mut pictures = pictures(240, |number| number % 48 == 0);
        let rate = |pictures: &[Picture], stated| of_pictures(pictures, stated, None).rate;
        let even = 50_000.0 * 8.0 / FRAME;
        assert!((rate(&pictures, None) - even).abs() < 1.0);
        for picture in pictures.iter_mut().skip(100).take(24) {
            picture.size *= 3;
        }
        assert!((rate(&pictures, None) - 3.0 * even).abs() < 1.0);
        assert!((rate(&pictures, Some(15_000_000)) - 15e6).abs() < 1.0);
        assert!((rate(&pictures, Some(0)) - 3.0 * even).abs() < 1.0);
        assert!(rate(&[], None).abs() < 1.0);
        // MPEG-2: 18 bits of 400 bit/s behind the size and the codes; all set when it is not said.
        let header = |rate: [u8; 3]| [&[7, 0, 0, 1, 0xB3, 0x78, 4, 0x38, 0x34], &rate[..]].concat();
        assert_eq!(mpeg2_rate(&header([0x18, 0x6A, 0x23])), Some(10_000_000));
        assert_eq!(mpeg2_rate(&header([0xFF, 0xFF, 0xE0])), None);
        assert_eq!(
            mpeg2_rate(&[0, 0, 1, 0xB3, 0x78, 4, 0x38, 0x34, 0x18, 0x6A]),
            None
        );
        assert_eq!(mpeg2_rate(&[]), None);
    }

    #[test]
    fn what_is_remembered_is_read_back() {
        for groups in [vec![], vec![(0.0, 10.427), (10.427, 2.5)]] {
            let long = LongGroups {
                groups,
                rate: 1234.5,
            };
            assert_eq!(decode(encode(&long).as_bytes()), Some(long));
        }
        for wrong in ["", "1", "x\n", "1\n2"] {
            assert_eq!(decode(wrong.as_bytes()), None);
        }
    }
}
