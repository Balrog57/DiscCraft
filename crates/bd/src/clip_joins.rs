//! M6.1030: the clips of an HD title in the player's buffer in time where one is joined to the next.
//!
//! Each clip is encoded by itself, and an encoder starts as if the player's buffer were full. Where a clip ends, though, it
//! may be as good as empty: MPEG-2's holds 9.8 Mbit, and the encoder uses all of it wherever the picture is hard. The next
//! clip's first pictures then were more than there was room for, up to twice what the buffer holds in all. So the groups of
//! pictures around such a join are encoded again a little smaller: as many of them as it takes for each to lose little. The
//! clips' own encodes stay as they are (and in the cache), and so do the joins that are in time.

use std::ops::Range;

use disccraft_transcode::RateMode;
use disccraft_transcode::hd::{AccessUnit, HdOptions, LateGroups, late_groups, share_in_time};

use super::BdError;
use super::chapter_gops::{NEAREST, Part, Piece, RATE_STEP, Title, from_to, pictures_again};
use super::hd::{frames_of, join_hd_clips};

/// What of the size that would do the groups are encoded again for: their bits do not fall where the old ones did.
const TRIALS: [f64; 4] = [0.97, 0.85, 0.7, 0.55];

/// The pieces of a title, and its access units.
struct Joined<'a> {
    pieces: Vec<Piece<'a>>,
    units: Vec<AccessUnit>,
    /// The number of each piece's first unit.
    starts: Vec<usize>,
}

impl<'a> Joined<'a> {
    fn new(pieces: Vec<Piece<'a>>, rate: (u32, u32)) -> Result<Self, BdError> {
        let parts = pieces.iter().map(|piece| piece.part.clone()).collect();
        let (_, units) = join_hd_clips(parts, rate)?;
        let mut next = 0_usize;
        let starts = pieces
            .iter()
            .map(|piece| {
                let start = next;
                next = next.saturating_add(piece.part.1.len());
                start
            })
            .collect();
        Ok(Self {
            pieces,
            units,
            starts,
        })
    }

    /// The piece the unit `unit` is in.
    fn piece_of(&self, unit: usize) -> usize {
        let after = self.starts.partition_point(|start| *start <= unit);
        after.saturating_sub(1)
    }

    /// The same title with the groups `groups` encoded again at `share` of their size, where they can be: the black of gaps and
    /// what goes on the disc as it is stay. `None` when they all do, or when one did not come out as it has to be.
    fn smaller(
        &self,
        (groups, share): (&Range<usize>, f64),
        title: &Title<'_>,
        progress: &mut dyn FnMut(&str, f32),
    ) -> Result<Option<Self>, BdError> {
        let mut pieces = Vec::with_capacity(self.pieces.len().saturating_add(groups.len()));
        let mut changed = false;
        for (piece, start) in self.pieces.iter().zip(&self.starts) {
            let units = &piece.part.1;
            let inside = |unit: usize| unit.saturating_sub(*start).min(units.len());
            let range = inside(groups.start)..inside(groups.end);
            // (One with pictures missing is not for this: its units are not its pictures' numbers.)
            let whole = u64::try_from(units.len()) == Ok(frames_of(units, title.rate.0));
            let Some(encode) = piece.encode.filter(|_| whole && !range.is_empty()) else {
                pieces.push(piece.clone());
                continue;
            };
            let own = |range: Range<usize>| -> Result<Option<Piece<'a>>, BdError> {
                let first = u64::try_from(range.start).unwrap_or(u64::MAX);
                let units = from_to(units, range, title.rate.0)?;
                Ok((!units.is_empty()).then(|| Piece {
                    part: (piece.part.0.clone(), units),
                    encode: Some(encode),
                    first: piece.first.saturating_add(first),
                }))
            };
            pieces.extend(own(0..range.start)?);
            let found = starts_in(units, &range);
            let ends = found.iter().copied().skip(1).chain([range.end]);
            for (number, (from, to)) in found.iter().copied().zip(ends).enumerate() {
                let picture = |unit: usize| {
                    let unit = u64::try_from(unit).unwrap_or(u64::MAX);
                    piece.first.saturating_add(unit)
                };
                let pictures = picture(from)..picture(to);
                let options = HdOptions {
                    target_kbps: kbps(units.get(from..to).unwrap_or_default(), title, share)
                        .min(encode.options.max_kbps),
                    mode: match encode.options.mode {
                        RateMode::Cbr => RateMode::Cbr,
                        RateMode::Vbr | RateMode::Vbr2Pass => RateMode::Vbr2Pass,
                    },
                    ..encode.options.clone()
                };
                let of = found.len().max(1) as f32;
                let made = pictures_again(
                    (encode, pictures.clone()),
                    &options,
                    title,
                    &mut |fraction| progress(&encode.label, (number as f32 + fraction) / of),
                )?;
                let Some(part) = made else {
                    return Ok(None);
                };
                pieces.push(Piece {
                    part,
                    encode: Some(encode),
                    first: pictures.start,
                });
                changed = true;
            }
            pieces.extend(own(range.end..units.len())?);
        }
        if changed {
            Self::new(pieces, title.rate.0).map(Some)
        } else {
            Ok(None)
        }
    }
}

/// The units of `range` that start a group of pictures nothing before is shown after: the first one, and the others that are
/// far enough from the ones beside them.
fn starts_in(units: &[AccessUnit], range: &Range<usize>) -> Vec<usize> {
    let apart = usize::try_from(NEAREST).unwrap_or(usize::MAX);
    let mut found = vec![range.start];
    let mut shown = i64::MIN;
    let own = units.iter().enumerate().take(range.end);
    for (number, unit) in own.skip(range.start) {
        let far = |start: &usize| number.saturating_sub(*start) >= apart;
        if unit.keyframe
            && shown < unit.pts
            && found.last().is_some_and(far)
            && range.end.saturating_sub(number) >= apart
        {
            found.push(number);
        }
        shown = shown.max(unit.pts);
    }
    found
}

/// The kilobits a second of `units`, one a picture, at `share` of their size.
fn kbps(units: &[AccessUnit], title: &Title<'_>, share: f64) -> u32 {
    let ((num, den), _) = title.rate;
    let bytes: u64 = units.iter().map(|unit| u64::from(unit.len)).sum();
    let pictures = units.len().max(1) as f64;
    let bits = bytes as f64 * 8.0 * share;
    // `as` saturates.
    let kbps = (bits * f64::from(num) / f64::from(den.max(1)) / pictures / 1000.0) as u32;
    (kbps / RATE_STEP).max(1).saturating_mul(RATE_STEP)
}

/// The parts of a title made of `pieces`, with the groups of pictures around a join encoded again where a player's buffer
/// would not hold them in time at the maximum bit rate of its clips. A join nothing helps stays as it is.
pub(crate) fn in_time(
    pieces: Vec<Piece<'_>>,
    title: &Title<'_>,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<Vec<Part>, BdError> {
    // What comes a second is what the fastest of them may have.
    let fastest = pieces
        .iter()
        .filter_map(|piece| piece.encode)
        .map(|encode| &encode.options)
        .max_by_key(|options| match options.mode {
            RateMode::Cbr => options.target_kbps,
            RateMode::Vbr | RateMode::Vbr2Pass => options.max_kbps,
        })
        .filter(|_| pieces.len() > 1);
    let Some(options) = fastest else {
        return Ok(pieces.into_iter().map(|piece| piece.part).collect());
    };
    let mut joined = Joined::new(pieces, title.rate.0)?;
    let mut from = 0;
    while let Some(late) = late_groups(&joined.units, options, from) {
        let piece = joined.piece_of(late.unit);
        if joined.piece_of(late.since) == piece {
            // Not for the join: what its encoder did by itself.
            let next = joined.starts.get(piece.saturating_add(1));
            from = next.copied().unwrap_or(joined.units.len());
            continue;
        }
        if let Some(better) = mended(&joined, (&late, options), title, progress)? {
            joined = better;
        }
        from = late.groups.end.max(late.unit.saturating_add(1));
    }
    Ok(joined.pieces.into_iter().map(|piece| piece.part).collect())
}

/// The title `joined` with the groups of `late` smaller, as little as it takes. `None` when that does not do.
fn mended<'a>(
    joined: &Joined<'a>,
    (late, options): (&LateGroups, &HdOptions),
    title: &Title<'_>,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<Option<Joined<'a>>, BdError> {
    let share = share_in_time(&joined.units, options, &late.groups);
    for trial in TRIALS {
        let made = joined.smaller((&late.groups, share * trial), title, progress)?;
        let Some(made) = made else { break };
        let next = late_groups(&made.units, options, late.groups.start);
        if next.is_none_or(|next| next.unit >= late.groups.end) {
            return Ok(Some(made));
        }
    }
    Ok(None)
}
