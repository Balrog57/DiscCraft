//! M6.884: when a player decodes the display sets of a presentation graphics stream (a Blu-ray's subtitles). It starts
//! with a set some time before it is shown: the graphics plane (or the windows of it) is cleared, the set's objects are
//! decoded one after another, and drawn into their windows. The stream says when each of it begins (its decoding time
//! stamps), and a player that keeps to them shows a subtitle late whose decoding starts when it is to be shown already.
//!
//! The rules are those of the decoder model in the patents on these streams (US 7,620,297 B2: `DECODEDURATION`,
//! `PLANEINITIALIZATIONTIME` and the time stamps of each segment).

use crate::TimedSegment;
use crate::segment::{ODS_TYPE, PCS_TYPE, WDS_TYPE};

/// The bytes (pixels) of objects decoded a second: 128 Mbit/s.
const DECODE_RATE: u64 = 16_000_000;
/// The bytes of the graphics plane cleared or drawn a second: 256 Mbit/s.
const DRAW_RATE: u64 = 32_000_000;

/// The composition state bits of a set that starts an epoch.
const EPOCH_START: u8 = 0x80;
/// The flag of a set that changes the palette alone.
const PALETTE_UPDATE: u8 = 0x80;
/// M6.943: how long before it is shown such a set is decoded: nothing is cleared, decoded or drawn for it, but the player
/// has to have its palette by the picture from which it is used (a picture's time at 59.94 a second).
const PALETTE_LEAD: u64 = 1502;
/// The flag of an object's first fragment.
const FIRST: u8 = 0x80;
/// The flag of a composition object with a cropping rectangle (8 bytes more).
const CROPPED: u8 = 0x80;

/// The 90 kHz ticks it takes to handle `bytes` at `rate` bytes a second.
fn ticks(bytes: u64, rate: u64) -> u64 {
    bytes.saturating_mul(90_000).div_ceil(rate)
}

/// Two big-endian bytes of `body` at `at`.
fn number(body: &[u8], at: usize) -> Option<u64> {
    let bytes = body.get(at..)?.first_chunk::<2>()?;
    Some(u64::from(u16::from_be_bytes(*bytes)))
}

/// What a display set has its player do.
#[derive(Debug, Default)]
struct Set {
    /// Its segments: from here to the next set's.
    from: usize,
    /// When it is shown.
    shown: u64,
    /// Whether it says itself when its decoding starts.
    timed: bool,
    /// Whether it is left out: what it takes off the screen stays there until the next one is shown.
    gone: bool,
    epoch: bool,
    /// Whether it changes the palette alone.
    palette: bool,
    /// The pixels of the whole frame.
    frame: u64,
    /// The object and the window of each composition object.
    objects: Vec<(u64, u8)>,
    /// The windows and their pixels.
    windows: Vec<(u8, u64)>,
    /// The objects it brings, with their pixels, in the order they are decoded.
    brought: Vec<(u64, u64)>,
    /// When its decoding starts, and when the last of its objects is decoded.
    start: u64,
    ready: u64,
}

impl Set {
    /// The set whose composition segment is `body`.
    fn of(body: &[u8]) -> Option<Self> {
        let mut objects = Vec::new();
        let mut at = 11_usize;
        for _ in 0..*body.get(10)? {
            let object = body.get(at..at.checked_add(8)?)?;
            objects.push((number(object, 0)?, *object.get(2)?));
            let cropped = object.get(3)? & CROPPED != 0;
            at = at.checked_add(if cropped { 16 } else { 8 })?;
        }
        Some(Self {
            epoch: body.get(7)? & EPOCH_START != 0,
            palette: body.get(8)? & PALETTE_UPDATE != 0,
            frame: number(body, 0)?.saturating_mul(number(body, 2)?),
            objects,
            ..Self::default()
        })
    }

    /// Adds another of its segments.
    fn add(&mut self, kind: u8, body: &[u8]) {
        if kind == WDS_TYPE {
            let (windows, _) = body.get(1..).unwrap_or_default().as_chunks::<9>();
            self.windows.extend(windows.iter().filter_map(|window| {
                let pixels = number(window, 5)?.saturating_mul(number(window, 7)?);
                Some((*window.first()?, pixels))
            }));
        } else if kind == ODS_TYPE
            && body.get(3).is_some_and(|flags| flags & FIRST != 0)
            && let (Some(id), Some(width), Some(height)) =
                (number(body, 0), number(body, 7), number(body, 9))
        {
            self.brought.push((id, width.saturating_mul(height)));
        }
    }

    /// The time the drawing of window `id` takes.
    fn draw(&self, id: u8) -> u64 {
        let window = self.windows.iter().find(|(window, _)| *window == id);
        ticks(window.map_or(0, |(_, pixels)| *pixels), DRAW_RATE)
    }

    /// The time the drawing of all of its windows takes.
    fn draw_all(&self) -> u64 {
        ticks(
            self.windows.iter().map(|(_, pixels)| *pixels).sum(),
            DRAW_RATE,
        )
    }

    /// How long after the start of its decoding the objects it brings are decoded.
    fn decoded(&self) -> Vec<(u64, u64)> {
        let mut at = 0_u64;
        self.brought
            .iter()
            .map(|(id, pixels)| {
                at = at.saturating_add(ticks(*pixels, DECODE_RATE));
                (*id, at)
            })
            .collect()
    }

    /// How long before it is shown its decoding starts.
    fn lead(&self) -> u64 {
        if self.palette && !self.epoch {
            return PALETTE_LEAD;
        }
        let decoded = self.decoded();
        let ready = |object: u64| {
            let found = decoded.iter().find(|(id, _)| *id == object);
            found.map_or(0, |(_, at)| *at)
        };
        let mut lead = if self.epoch {
            ticks(self.frame, DRAW_RATE)
        } else {
            self.draw_all()
        };
        match *self.objects.as_slice() {
            [(one, window), (other, same)] if window == same => {
                lead = lead.max(ready(one)).max(ready(other));
                lead = lead.saturating_add(self.draw(window));
            }
            ref objects => {
                for (object, window) in objects {
                    lead = lead.max(ready(*object));
                    lead = lead.saturating_add(self.draw(*window));
                }
            }
        }
        lead
    }
}

/// `segments` (in their order) with the decoding and presentation times a player decodes them by. What is shown keeps its
/// time, and a display set that says when its decoding starts (a disc's own) is left as it is; one that says it starts when
/// it is shown gets the time it takes. Nothing is decoded before `earliest`, the start of the video.
///
/// A set that starts an epoch clears the whole plane when its decoding starts, so the one before it has to be off the
/// screen by then: a subtitle that ends less than that (about a tenth of a second on 1920 x 1080) before the next one
/// starts ends a little sooner. One that the next one follows at once stays until then, and so does (M6.1088) one that ends
/// so little before it that it would be off the screen for longer too soon than it is shown too long: a gap of a few
/// milliseconds between two subtitles (a cut of the timeline leaves such) had the first end two pictures before its time.
#[must_use]
pub fn time_display_sets(mut segments: Vec<TimedSegment>, earliest: u64) -> Vec<TimedSegment> {
    let Some(mut sets) = sets_of(&segments) else {
        return segments;
    };
    // The sets that take a subtitle off the screen too late for the next one; those that are not needed go.
    let mut gone = false;
    for at in 2..sets.len() {
        if let Some([shown, clear, next]) = sets.get_mut(at - 2..=at)
            && next.epoch
            && !next.timed
            && !clear.timed
            && clear.objects.is_empty()
            && !shown.objects.is_empty()
        {
            let start = next.shown.saturating_sub(next.lead());
            let soonest = shown.shown.saturating_add(clear.lead());
            let (sooner, longer) = (
                clear.shown.saturating_sub(start),
                next.shown.saturating_sub(clear.shown),
            );
            if longer < sooner {
                clear.gone = true;
                gone = true;
            } else if sooner > 0 && start >= soonest {
                clear.shown = start;
            }
        }
    }
    if gone {
        segments = without_the_gone(&mut sets, segments);
    }
    // When the set before was shown, and when all of it was decoded.
    let mut before = (earliest, earliest);
    for set in &mut sets {
        if !set.timed {
            let free = if set.epoch { before.0 } else { before.1 };
            let start = set.shown.saturating_sub(set.lead());
            set.start = start.max(free).max(earliest).min(set.shown);
            let decoding = set.decoded().last().map_or(0, |(_, at)| *at);
            set.ready = set.start.saturating_add(decoding).min(set.shown);
        }
        before = (set.shown, set.ready);
    }
    let mut ends = sets.iter().skip(1).map(|set| set.from).collect::<Vec<_>>();
    ends.push(segments.len());
    for (set, end) in sets.iter().zip(ends) {
        if !set.timed
            && let Some(own) = segments.get_mut(set.from..end)
        {
            set.time(own);
        }
    }
    segments
}

impl Set {
    /// Gives its segments `own` their times.
    fn time(&self, own: &mut [TimedSegment]) {
        let decoded = self.decoded();
        // The object being decoded: when it starts and when it is done.
        let mut object = (self.start, self.start);
        let mut objects = decoded
            .iter()
            .map(|(_, at)| self.start.saturating_add(*at).min(self.shown));
        for segment in own {
            let kind = segment.data.first().copied().unwrap_or(0);
            (segment.dts, segment.pts) = match kind {
                PCS_TYPE => (self.start, self.shown),
                WDS_TYPE => {
                    let drawn = self.shown.saturating_sub(self.draw_all());
                    (self.start, drawn.max(self.start))
                }
                ODS_TYPE => {
                    if segment.data.get(6).is_some_and(|flags| flags & FIRST != 0)
                        && let Some(done) = objects.next()
                    {
                        object = (object.1, done);
                    }
                    object
                }
                _ if kind == crate::segment::END_TYPE => (self.ready, self.ready),
                _ => (self.start, self.start),
            };
        }
    }
}

/// `segments` without those of the sets of `sets` that are [`Set::gone`], which go from it too.
fn without_the_gone(sets: &mut Vec<Set>, segments: Vec<TimedSegment>) -> Vec<TimedSegment> {
    let mut ends: Vec<usize> = sets.iter().skip(1).map(|set| set.from).collect();
    ends.push(segments.len());
    let mut kept = Vec::with_capacity(segments.len());
    let mut segments = segments.into_iter();
    for (set, end) in sets.iter_mut().zip(ends) {
        let own = segments.by_ref().take(end.saturating_sub(set.from));
        set.from = kept.len();
        if set.gone {
            own.for_each(drop);
        } else {
            kept.extend(own);
        }
    }
    sets.retain(|set| !set.gone);
    kept
}

/// The display sets of `segments`; `None` when they do not start with one or one of them cannot be read.
fn sets_of(segments: &[TimedSegment]) -> Option<Vec<Set>> {
    let mut sets: Vec<Set> = Vec::new();
    for (from, segment) in segments.iter().enumerate() {
        let kind = *segment.data.first()?;
        let body = segment.data.get(3..)?;
        if kind == PCS_TYPE {
            sets.push(Set {
                from,
                shown: segment.pts,
                timed: segment.dts < segment.pts,
                start: segment.dts,
                ..Set::of(body)?
            });
        }
        let set = sets.last_mut()?;
        set.ready = set.ready.max(segment.dts);
        set.add(kind, body);
    }
    Some(sets)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::time_display_sets;
    use crate::{Subtitle, TimedSegment, encode_subtitles};

    fn subtitle(start: u64, end: u64) -> Subtitle {
        Subtitle {
            start,
            end,
            x: 100,
            y: 900,
            width: 1600,
            height: 100,
            pixels: vec![1; 160_000],
            palette: vec![crate::rgba_to_entry(1, [255; 4], 1080)],
            forced: false,
        }
    }

    /// Each segment's kind, decoding and presentation time.
    fn times(segments: &[TimedSegment]) -> Vec<(u8, u64, u64)> {
        segments
            .iter()
            .map(|segment| (segment.data[0], segment.dts, segment.pts))
            .collect()
    }

    fn timed(subtitles: &[Subtitle], earliest: u64) -> Vec<(u8, u64, u64)> {
        let segments = encode_subtitles(subtitles, 1920, 1080).unwrap();
        times(&time_display_sets(segments, earliest))
    }

    /// M6.884: the plane of 1920 x 1080 takes 5832 ticks to clear, 160,000 pixels 900 to decode and 450 to draw.
    #[test]
    fn a_subtitle_is_decoded_before_it_is_shown() {
        let found = timed(&[subtitle(900_000, 990_000)], 0);
        let start = 900_000 - 5832 - 450;
        assert_eq!(
            found,
            [
                (0x16, start, 900_000),
                (0x17, start, 900_000 - 450),
                (0x14, start, start),
                (0x15, start, start + 900),
                (0x80, start + 900, start + 900),
                // Off the screen: its window is cleared.
                (0x16, 990_000 - 450, 990_000),
                (0x17, 990_000 - 450, 990_000 - 450),
                (0x80, 990_000 - 450, 990_000 - 450),
            ]
        );
        // What says its times is not changed, and timing it again changes nothing.
        let segments = encode_subtitles(&[subtitle(900_000, 990_000)], 1920, 1080).unwrap();
        let once = time_display_sets(segments, 0);
        assert_eq!(time_display_sets(once.clone(), 0), once);
    }

    /// A subtitle that ends just before the next one ends when the next one's decoding clears the plane; one that the
    /// next one takes the place of stays, and (M6.1088) one that ends still nearer to it; and none is decoded before the video starts or before the set in front of it.
    #[test]
    fn subtitles_close_together_are_decoded_one_after_the_other() {
        let shown = |found: &[(u8, u64, u64)]| -> Vec<(u64, u64)> {
            let compositions = found.iter().filter(|(kind, ..)| *kind == 0x16);
            compositions.map(|(_, dts, pts)| (*dts, *pts)).collect()
        };
        let lead = 5832 + 450;
        let apart = timed(
            &[subtitle(900_000, 990_000), subtitle(993_600, 1_080_000)],
            0,
        );
        let next = 993_600 - lead;
        assert_eq!(shown(&apart)[1..3], [(next - 450, next), (next, 993_600)]);
        // Nine milliseconds, 5472 ticks less than the next one's decoding takes.
        let near = timed(
            &[
                subtitle(900_000, 990_000),
                subtitle(990_810, 1_080_000),
                subtitle(1_100_000, 1_110_000),
            ],
            0,
        );
        assert_eq!(
            shown(&near),
            [
                (900_000 - lead, 900_000),
                (990_810 - lead, 990_810),
                (1_080_000 - 450, 1_080_000),
                (1_100_000 - lead, 1_100_000),
                (1_110_000 - 450, 1_110_000),
            ]
        );
        let close = timed(
            &[subtitle(900_000, 990_000), subtitle(990_000, 1_080_000)],
            0,
        );
        assert_eq!(
            shown(&close)[..2],
            [(900_000 - lead, 900_000), (990_000 - lead, 990_000)]
        );
        // Shown for 2000 ticks only.
        let short = timed(
            &[subtitle(900_000, 902_000), subtitle(906_000, 990_000)],
            899_000,
        );
        assert_eq!(
            shown(&short)[..3],
            [(899_000, 900_000), (901_550, 902_000), (902_000, 906_000)]
        );
        for found in [apart, near, close, short] {
            assert!(found.iter().all(|(_, dts, pts)| dts <= pts), "{found:?}");
            assert!(found.windows(2).all(|pair| pair[0].1 <= pair[1].1));
        }
    }

    /// AGENTS.md rule 1: segments of a file from outside are read without a panic.
    #[test]
    fn segments_cut_short_stay_as_they_are() {
        let whole = encode_subtitles(&[subtitle(900_000, 990_000)], 1920, 1080).unwrap();
        for number in 0..whole.len() {
            for length in 0..whole[number].data.len().min(40) {
                let mut cut = whole.clone();
                cut[number].data.truncate(length);
                let timed = time_display_sets(cut.clone(), 0);
                assert_eq!(timed.len(), cut.len());
                assert!(timed.iter().all(|segment| segment.dts <= segment.pts));
            }
        }
    }
}
