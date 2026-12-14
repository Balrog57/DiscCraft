//! M6.782: a part of an H.264 stream that starts at any of its I pictures, its pictures as they are.
//!
//! A disc's stream starts with an IDR picture, and most groups of a camcorder's or a broadcast's recording start with a
//! plain I picture. [`in_point`] makes that one an IDR picture. The B pictures after it that are shown before it go: they
//! are not of the part. Where others refer to one of those, the frames after it are counted one fewer (`frame_num`,
//! 7.4.3), and an index in a reference list would mean another picture without it: such a slice's header names all of its
//! lists until the stream has no reference left from before.

use crate::h264_refs::{Order, References};
use crate::h264_slice::{Header, Marking};
use crate::h264_sps;
use crate::h264_start::{self, Coded, Maker, Sets, Shift, low_bits};

/// How many groups of pictures before the part are read to know which reference pictures there are at its start.
const GROUPS_BEFORE: usize = 3;

/// A part of a stream from one of its I pictures on ([`in_point`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InPoint {
    /// The first units of the part as it has them (the I picture's first), each with its number in the stream.
    pub changed: Vec<(usize, Vec<u8>)>,
    /// The first unit after those. The units before it that are not among them are not of the part.
    pub next: usize,
    /// What changes in the units from `next` on, up to the one [`Shift::apply`] says is the last.
    pub shift: Option<Shift>,
}

/// The part from unit `first` on, which opens a group of pictures, of a stream whose units, in decoding order, are shown
/// at the times `shown` and read by `read` (Annex B). `None` when a title cannot start there: what the headers say
/// cannot be said without what was before it.
#[must_use]
pub fn in_point(
    first: usize,
    shown: &[i64],
    read: &dyn Fn(usize) -> Option<Vec<u8>>,
) -> Option<InPoint> {
    let bytes = read(first)?;
    let idr = h264_start::is_idr(&bytes);
    let leading = h264_start::leading(first, shown);
    if idr && leading.is_empty() {
        // All that follows is its own.
        return Some(InPoint {
            changed: Vec::new(),
            next: first,
            shift: None,
        });
    }
    if !h264_sps::opens_a_gop(&bytes) {
        return None;
    }
    let mut sets = Sets::new(&bytes)?;
    let coded = Coded::parse(&bytes, &mut sets, false)?;
    if coded.resets() {
        return None;
    }
    let (mut references, mut order) = if idr {
        (References::cut_off(&sets.sps)?, Order::new(&sets.sps))
    } else {
        before(first, &sets, read)?
    };
    let mut start = None;
    for picture in 0..coded.pictures.len() {
        let header = coded.header(picture)?;
        let at = order.of(header);
        let _ = start.get_or_insert(at);
        references.decoded(header, at, Some(0));
    }
    let mut part = Part {
        changed: Vec::new(),
        order: if idr {
            0
        } else {
            u32::try_from(start?.rem_euclid(order.size.max(1))).ok()?
        },
        counted: (coded.header(0)?.frame_num, 0),
        references,
        at: order,
    };
    let opened = if idr {
        bytes.clone()
    } else {
        Maker::new(&coded, &sets, first, *shown.get(first)?)?.first(None)?
    };
    part.changed.push((first, opened));
    let mut opened = 0;
    for unit in first + 1..shown.len() {
        let shift = part.shift(&sets);
        if leading.last().is_none_or(|last| unit > *last)
            && part.references.only_shifted(shift.frame_num)
        {
            return Some(InPoint {
                changed: part.changed,
                next: unit,
                shift: (!idr || shift.frame_num > 0).then_some(shift),
            });
        }
        if unit - first > h264_start::MOST_MADE {
            return None;
        }
        let bytes = read(unit)?;
        if sets.end_at(&bytes)? {
            return Some(InPoint {
                changed: part.changed,
                next: unit,
                shift: None,
            });
        }
        let known = sets.pps.clone();
        let coded = Coded::parse(&bytes, &mut sets, false)?;
        if coded.resets() {
            return None;
        }
        if h264_sps::opens_a_gop(&bytes) {
            // Once another group has started, the next one has nothing of what was before this one.
            opened += 1;
            part.references.others &= opened < 2;
        }
        if !leading.contains(&unit) {
            let bytes = part.take(&coded, &sets)?;
            part.changed.push((unit, bytes));
        } else if sets.pps == known {
            part.leave_out(&coded)?;
        } else {
            // A parameter set that would go with the picture.
            return None;
        }
    }
    Some(InPoint {
        changed: part.changed,
        next: shown.len(),
        shift: None,
    })
}

/// The references and the order of the pictures just before unit `first`, read from some groups before it. Those of a
/// stream with other parameter sets than `sets` there are `None`.
fn before(
    first: usize,
    sets: &Sets,
    read: &dyn Fn(usize) -> Option<Vec<u8>>,
) -> Option<(References, Order)> {
    let mut references = References::cut_off(&sets.sps)?;
    let mut order = Order::new(&sets.sps);
    let (mut from, mut groups) = (first, 0);
    for unit in (first.saturating_sub(h264_start::MOST_MADE)..first).rev() {
        let bytes = read(unit)?;
        if h264_sps::opens_a_gop(&bytes) {
            (from, groups) = (unit, groups + 1);
            if groups == GROUPS_BEFORE || h264_start::is_idr(&bytes) {
                break;
            }
        }
    }
    if from == first {
        return Some((references, order));
    }
    let mut own = Sets::new(&read(from)?)?;
    if own.sps != sets.sps {
        return None;
    }
    let mut opened = 0;
    for unit in from..first {
        let bytes = read(unit)?;
        let coded = Coded::parse(&bytes, &mut own, false)?;
        if coded.resets() {
            return None;
        }
        if h264_sps::opens_a_gop(&bytes) {
            // Once another group has started, the next one has nothing of what was before this one.
            opened += 1;
            references.others &= opened < GROUPS_BEFORE;
        }
        for picture in 0..coded.pictures.len() {
            let header = coded.header(picture)?;
            if unit == from && picture == 0 {
                order.start_at(header);
            }
            let at = order.of(header);
            references.decoded(header, at, None);
        }
    }
    Some((references, order))
}

/// The pictures of a part as they are taken in.
struct Part {
    changed: Vec<(usize, Vec<u8>)>,
    /// What is taken from `pic_order_cnt_lsb`.
    order: u32,
    /// The `frame_num` of the last reference picture, in the stream and in the part.
    counted: (u32, u32),
    references: References,
    at: Order,
}

impl Part {
    /// What changes in the pictures that follow, once only the counts do.
    fn shift(&self, sets: &Sets) -> Shift {
        let frame_num = self.counted.0.wrapping_sub(self.counted.1);
        Shift::new(
            low_bits(frame_num, sets.sps.slice.log2_max_frame_num),
            self.order,
            sets.clone(),
        )
    }

    /// The unit `coded`, shown after the I picture, as the part has it.
    fn take(&mut self, coded: &Coded<'_>, sets: &Sets) -> Option<Vec<u8>> {
        let syntax = sets.sps.slice;
        let own = low_bits(self.counted.1 + 1, syntax.log2_max_frame_num);
        let mut changed = Vec::new();
        for picture in &coded.pictures {
            let first = &picture.first()?.1.header;
            let at = self.at.of(first);
            let before = self.references.clone();
            self.references.decoded(first, at, Some(own));
            for (nal, slice) in picture {
                let mut header = Header {
                    frame_num: own,
                    order_lsb: low_bits(
                        slice.header.order_lsb.wrapping_sub(self.order),
                        syntax.log2_max_poc_lsb,
                    ),
                    ..slice.header.clone()
                };
                header.lists = before.lists(&slice.header, at, sets.of(&header)?, &header)?;
                header.marking = if header.ref_idc == 0 {
                    Marking::None
                } else {
                    before.marking_to(&self.references, &header)?
                };
                changed.push((*nal, coded.slice_with(*nal, slice, &header, sets)?));
            }
            if first.ref_idc > 0 {
                self.counted = (first.frame_num, own);
            }
        }
        Some(coded.with(&changed))
    }

    /// The unit `coded`, shown before the I picture, is not of the part.
    fn leave_out(&mut self, coded: &Coded<'_>) -> Option<()> {
        for picture in 0..coded.pictures.len() {
            let header = coded.header(picture)?;
            let at = self.at.of(header);
            self.references.decoded(header, at, None);
            if header.ref_idc > 0 {
                self.counted.0 = header.frame_num;
            }
        }
        Some(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::h264_start::Shifted;
    use crate::h264_start::tests::{Coding, GROUP, Unit, check, stream};

    /// The part of the stream `units`, shown at `shown`, from unit `first` on.
    fn part(units: &[Vec<u8>], shown: &[i64], first: usize) -> Option<(InPoint, Vec<Unit>)> {
        let start = in_point(first, shown, &|unit| units.get(unit).cloned())?;
        let unit = |unit: usize, bytes: Vec<u8>| Unit {
            bytes,
            shown: shown[unit] - shown[first],
            own: Some(unit),
        };
        let mut found: Vec<Unit> = start
            .changed
            .iter()
            .map(|(number, bytes)| unit(*number, bytes.clone()))
            .collect();
        let mut shift = start.shift.clone();
        for (number, bytes) in units.iter().enumerate().skip(start.next) {
            let bytes = match shift.as_ref().map(|shift| shift.apply(bytes).unwrap()) {
                Some(Shifted::Unit(bytes)) => bytes,
                Some(Shifted::Last(_)) => panic!("no unit says it is the last"),
                Some(Shifted::Ended) | None => {
                    shift = None;
                    bytes.clone()
                }
            };
            found.push(unit(number, bytes));
        }
        Some((start, found))
    }

    /// Each kind of stream from each of its groups on: every frame from the I picture on is there, and refers to what it
    /// did.
    #[test]
    fn a_part_starts_at_any_group() {
        for coding in Coding::each() {
            for (two, idr) in [false, true]
                .into_iter()
                .flat_map(|two| [(9, 9), (9, 2), (1, 0)].map(|idr| (two, idr)))
            {
                let coding = Coding { two, idr, ..coding };
                let (units, shown) = stream(coding);
                let keys: Vec<usize> = (0..units.len())
                    .filter(|unit| h264_sps::opens_a_gop(&units[*unit]))
                    .collect();
                assert_eq!(keys.len(), 4);
                // (What the first group's lists hold after its own pictures is not known: no part starts there.)
                for &first in keys.iter().skip(usize::from(two)) {
                    let name = format!("{coding:?} from {first}");
                    let (start, found) =
                        part(&units, &shown, first).unwrap_or_else(|| panic!("{name}: no part"));
                    let mut frames: Vec<i64> = found.iter().map(|unit| unit.shown).collect();
                    frames.sort_unstable();
                    let last = GROUP * 4 - 1 - shown[first];
                    assert_eq!(frames, (0..=last).collect::<Vec<_>>(), "{name}");
                    check(&found, &units, &name);
                    // Only the counts change before long.
                    assert!(start.next - first <= 13, "{name}: {}", start.next);
                }
            }
        }
    }

    #[test]
    fn a_part_starts_only_where_a_group_does() {
        let coding = Coding::each().nth(2).unwrap();
        let (units, shown) = stream(coding);
        let read = |unit: usize| units.get(unit).cloned();
        assert_eq!(in_point(1, &shown, &read), None);
        assert_eq!(in_point(units.len(), &shown, &read), None);
        // Another parameter set comes with a picture that goes.
        let key = (1..units.len())
            .find(|unit| h264_sps::opens_a_gop(&units[*unit]))
            .unwrap();
        assert!(in_point(key, &shown, &read).is_some());
        let with = |unit: usize| {
            let mut bytes = read(unit)?;
            if unit == key + 1 {
                bytes.extend_from_slice(&[0, 0, 1]);
                bytes.extend(crate::h264_slice::made::pps(true, 20));
            }
            Some(bytes)
        };
        assert_eq!(in_point(key, &shown, &with), None);
    }

    #[test]
    fn hostile_streams_never_panic() {
        let coding = Coding {
            two: true,
            ..Coding::each().nth(11).unwrap()
        };
        let (units, shown) = stream(coding);
        let key = (1..units.len())
            .find(|unit| h264_sps::opens_a_gop(&units[*unit]))
            .unwrap();
        for unit in 0..key + 8 {
            for at in 0..units[unit].len() {
                for change in [0x01, 0x80, 0xFF] {
                    let read = |number: usize| {
                        let mut bytes = units.get(number)?.clone();
                        if number == unit {
                            bytes[at] ^= change;
                        }
                        Some(bytes)
                    };
                    if let Some(InPoint {
                        next,
                        shift: Some(shift),
                        ..
                    }) = in_point(key, &shown, &read)
                    {
                        let _ = read(next.max(unit)).map(|bytes| shift.apply(&bytes));
                    }
                }
            }
        }
    }
}
