//! M6.655: an interlaced frame made one picture of one moment, for a stream that does not keep its fields apart (a
//! progressive format, or another frame rate): the lines of the field shown at that moment are kept, and each line of
//! the other field is kept where nothing moves and interpolated from the kept lines where something does (woven
//! there, the two moments of a frame combed). Each missing line is estimated in time from the other field's two
//! moments on either side of the kept field (this frame's and the neighbouring frame's: their average is that field
//! at the kept field's moment where nothing moves), and in space and time from the kept field's two lines above and
//! two below with the fine vertical detail of the other field's two moments added (M6.661, a vertical-temporal filter;
//! M6.657 took three kept lines on each side, M6.655 the two nearest along their edge); that estimate is kept within
//! how much the place changes in time (seen in the other field's two moments and in the kept lines against the frames
//! before and after), so a still place takes the time estimate and a moving one the vertical-temporal. A single frame
//! cannot tell motion from fine horizontal detail (an earlier try interpolated the detail too and lost 1.1 dB).

use std::borrow::Cow;
use std::sync::Arc;

use filmcraft_frame::{Chroma, PixelData, VideoFrame};
use filmcraft_time::{FrameRate, Tick};

use crate::TranscodeError;
use crate::plane_colour::{PlanePicture, full_chroma};
use crate::source::Source;
use crate::stream_fields::SLACK;

/// Without the frame before or after (the source's ends, a one-frame source): a sample of the other field further
/// than this outside the range of the kept lines above and below it is taken for a comb.
const COMB: i32 = 10;

/// `picture` (8-bit 4:2:0, or 4:2:2: M6.790) as the moment of the field `keep_top` says (the top: lines 0, 2, 4, …),
/// the other field's lines kept where `around`'s frames (the source's frames before and after it, as planes of the same
/// size) show no motion there and interpolated where they do; the chroma planes, whose lines alternate between the
/// fields as the luma's do, likewise.
pub(crate) fn one_field(
    picture: &PlanePicture<'_>,
    (keep_top, keep_first): (bool, bool),
    around: [Option<&PlanePicture<'_>>; 2],
) -> PlanePicture<'static> {
    let (width, height) = (picture.width, picture.height);
    let fits = |other: &&PlanePicture<'_>| {
        other.width == width
            && other.height == height
            && other.chroma_lines() == picture.chroma_lines()
    };
    let [before, after] = around.map(|other| other.filter(fits));
    let chroma = (width / 2, picture.chroma_lines());
    let luma = fill_plane(
        &picture.y,
        [before.map(|p| &*p.y), after.map(|p| &*p.y)],
        (width, height),
        (keep_top, keep_first),
    );
    let u = fill_plane(
        &picture.u,
        [before.map(|p| &*p.u), after.map(|p| &*p.u)],
        chroma,
        (keep_top, keep_first),
    );
    let v = fill_plane(
        &picture.v,
        [before.map(|p| &*p.v), after.map(|p| &*p.v)],
        chroma,
        (keep_top, keep_first),
    );
    PlanePicture {
        y: Cow::Owned(luma),
        u: Cow::Owned(u),
        v: Cow::Owned(v),
        width,
        height,
    }
}

/// One plane: the kept field's lines as they are; each other line's samples the vertical-temporal estimate
/// ([`vertical_temporal`]) kept within the time estimate plus or minus how much the place changes in time. The other
/// field's two moments around the kept field's: this frame's and, when the kept field is the first, the frame
/// before's, else the frame after's (`around`: before, after). How much the place changes: the larger of half the
/// difference of those two moments and of how far the kept lines beside it differ from the same lines in the frame
/// before and in the frame after (M6.657: both, where M6.655 looked at one). Without the neighbouring frame that holds
/// the other field's moment, a comb test.
fn fill_plane(
    plane: &[u8],
    around: [Option<&[u8]>; 2],
    (width, height): (usize, usize),
    (keep_top, keep_first): (bool, bool),
) -> Vec<u8> {
    let mut out = plane.to_vec();
    let size = width.saturating_mul(height);
    if width == 0 || height < 2 || plane.len() < size {
        return out;
    }
    let [before, after] = around.map(|other| other.filter(|other| other.len() >= size));
    let (other, far) = if keep_first {
        (before, after)
    } else {
        (after, before)
    };
    let kept = usize::from(!keep_top);
    // M6.662: the lines shared out between the CPU's cores (each line on its own; the kept field's as they are).
    let plane = plane.get(..size).unwrap_or(plane);
    crate::resample::in_rows(
        out.get_mut(..size).unwrap_or_default(),
        width,
        |row, slot| {
            if row % 2 == kept {
                return;
            }
            let (Some(lines), Some(own)) = (
                kept_lines(plane, (width, height), row),
                line_of(plane, width, row),
            ) else {
                return;
            };
            // The neighbouring frame's lines: the other field's (its two moments around the kept field's are this frame's
            // and that one's), the kept field's beside it; and the kept field's beside it in the frame on the other side.
            let then = other.and_then(|other| {
                Some(Around {
                    lines,
                    moments: [
                        other_lines(plane, (width, height), row)?,
                        other_lines(other, (width, height), row)?,
                    ],
                    kept: beside(other, (width, height), row)?,
                    further: far.and_then(|far| beside(far, (width, height), row)),
                })
            });
            let Some(around) = then else {
                uncombed_line(lines, own, slot);
                return;
            };
            #[cfg(target_arch = "x86_64")]
            let done = crate::wide_sums::wide().map_or(0, |wide| {
                crate::wide_sums::missing_line(wide, &around, slot)
            });
            #[cfg(not(target_arch = "x86_64"))]
            let done = 0;
            missing_line(&around, done, slot);
        },
    );
    out
}

/// What a line of the other field is made from ([`missing_line`]).
pub(crate) struct Around<'a> {
    /// The kept field's lines ([`kept_lines`]).
    pub(crate) lines: [&'a [u8]; 4],
    /// The other field's lines two above, here and two below, in this frame and in the neighbouring one that holds its
    /// moment on the other side of the kept field's.
    pub(crate) moments: [[&'a [u8]; 3]; 2],
    /// The kept field's lines above and below in that frame, and in the frame on the other side.
    pub(crate) kept: [&'a [u8]; 2],
    pub(crate) further: Option<[&'a [u8]; 2]>,
}

/// The samples [`missing_line`] makes at a time.
const TILE: usize = 16;

/// M6.924: a line of the other field from sample `from` on, as [`fill_plane`] says: [`vertical_temporal`] kept within the
/// time estimate plus or minus the change, in numbers of 16 bits and without branches, so that the compiler makes many
/// samples at once. (In 64ths: every weight is even, and the sum of the halves fits 16 bits.)
fn missing_line(around: &Around<'_>, from: usize, out: &mut [u8]) {
    let [far_above, above, below, far_below] = around.lines;
    let [[own_above, own, own_below], [then_above, then, then_below]] = around.moments;
    let further = around.further.unwrap_or(around.kept);
    let rest = out.get_mut(from..).unwrap_or_default();
    for (tile, slots) in rest.chunks_mut(TILE).enumerate() {
        let of = |line: [&[u8]; 2]| line.map(|line| samples(line, from + tile * TILE));
        let ([above, below], [own, then]) = (of([above, below]), of([own, then]));
        // Half the kept field's part and the other field's.
        let mut sums = [32_i16; TILE];
        add(&mut sums, 34, &[above, below]);
        add(&mut sums, -2, &of([far_above, far_below]));
        add(&mut sums, 10, &[own, then]);
        add(&mut sums, -5, &of([own_above, own_below]));
        add(&mut sums, -5, &of([then_above, then_below]));
        // How much the place changes.
        let mut change = [0_i16; TILE];
        for ((change, own), then) in change.iter_mut().zip(&own).zip(&then) {
            *change = (then - own).abs() >> 1;
        }
        for lines in [around.kept, further] {
            let [line_above, line_below] = of(lines);
            let now = above.iter().zip(&below);
            let there = line_above.iter().zip(&line_below);
            for ((change, (above, below)), (above_then, below_then)) in
                change.iter_mut().zip(now).zip(there)
            {
                let moved = ((above - above_then).abs() + (below - below_then).abs() + 1) >> 1;
                *change = moved.max(*change);
            }
        }
        let parts = sums.iter().zip(&change).zip(own.iter().zip(&then));
        for (slot, ((sum, change), (own, then))) in slots.iter_mut().zip(parts) {
            let estimate = (own + then + 1) >> 1;
            let value = (sum >> 6).max(estimate - change).min(estimate + change);
            *slot = value.clamp(0, 255) as u8;
        }
    }
}

/// The samples of `line` from `at` on (0 past its end).
#[inline(always)]
fn samples(line: &[u8], at: usize) -> [i16; TILE] {
    let line = line.get(at..).unwrap_or_default();
    if let Some(line) = line.first_chunk::<TILE>() {
        return line.map(i16::from);
    }
    let mut samples = [0; TILE];
    for (sample, value) in samples.iter_mut().zip(line) {
        *sample = i16::from(*value);
    }
    samples
}

/// Adds `weight` times the two lines' samples to `sums`.
#[inline(always)]
fn add(sums: &mut [i16; TILE], weight: i16, [one, other]: &[[i16; TILE]; 2]) {
    for ((sum, one), other) in sums.iter_mut().zip(one).zip(other) {
        *sum += weight * (one + other);
    }
}

/// A line of the other field without the neighbouring frame that holds its other moment: a comb test.
fn uncombed_line(lines: [&[u8]; 4], own: &[u8], out: &mut [u8]) {
    let [_, above, below, _] = lines;
    for (x, slot) in out.iter_mut().enumerate() {
        let sample = |line: &[u8]| i32::from(line.get(x).copied().unwrap_or(0));
        let (own, a, b) = (sample(own), sample(above), sample(below));
        let outside = (a.min(b) - own).max(own - a.max(b));
        let value = if outside > COMB {
            vertical_temporal(lines, None, x)
        } else {
            own
        };
        *slot = u8::try_from(value.clamp(0, 255)).unwrap_or(u8::MAX);
    }
}

/// Line `index` of a plane `width` samples wide.
fn line_of(data: &[u8], width: usize, index: usize) -> Option<&[u8]> {
    data.get(index * width..(index + 1) * width)
}

/// The lines above and below line `row` of a plane, either standing in for the other at the picture's ends.
fn beside(plane: &[u8], (width, height): (usize, usize), row: usize) -> Option<[&[u8]; 2]> {
    let above = row.checked_sub(1).and_then(|r| line_of(plane, width, r));
    let below = (row + 1 < height)
        .then(|| line_of(plane, width, row + 1))
        .flatten();
    match (above, below) {
        (Some(above), Some(below)) => Some([above, below]),
        (Some(only), None) | (None, Some(only)) => Some([only, only]),
        (None, None) => None,
    }
}

/// The kept field's two lines above line `row` and two below, from the farther above down (lines 3 and 1 away);
/// past the picture's ends the nearer line stands in.
fn kept_lines(plane: &[u8], (width, height): (usize, usize), row: usize) -> Option<[&[u8]; 4]> {
    let [above, below] = beside(plane, (width, height), row)?;
    let line = move |index: Option<usize>| {
        index
            .filter(|index| *index < height)
            .and_then(|index| line_of(plane, width, index))
    };
    let far_above = line(row.checked_sub(3)).unwrap_or(above);
    let far_below = line(row.checked_add(3)).unwrap_or(below);
    Some([far_above, above, below, far_below])
}

/// Line `row` of a plane and the lines of its own field two above and two below it (past the picture's ends the
/// line itself stands in).
fn other_lines(plane: &[u8], (width, height): (usize, usize), row: usize) -> Option<[&[u8]; 3]> {
    let line = |index: Option<usize>| {
        index
            .filter(|index| *index < height)
            .and_then(|index| line_of(plane, width, index))
    };
    let here = line(Some(row))?;
    Some([
        line(row.checked_sub(2)).unwrap_or(here),
        here,
        line(row.checked_add(2)).unwrap_or(here),
    ])
}

/// The missing line's sample at `x` for a place that moves: a vertical-temporal filter (G. de Haan and E. B. Bellers,
/// "Deinterlacing - An overview", Proc. IEEE 86(9), 1998, section on vertical-temporal filtering; the same split as
/// the BBC's three-field deinterlacer). The low vertical frequencies come from the kept field, its two lines above and
/// two below (-1, 17, 17, -1 thirty-seconds: a gentle cubic); the high ones, which the kept field cannot carry, from
/// the other field's two moments on either side of the kept one (`moments`: the line itself and the lines two above
/// and below, in each), through a high-pass of 5/16 x (the line - the average of the lines two away) that adds nothing
/// where the other field is flat vertically. In a moving place those moments are not the kept one's, but their fine
/// vertical detail mostly is (a moving texture, an edge's sharpness); the caller keeps the result within the time
/// estimate plus or minus how much the place changes, so a combed estimate cannot pass. M6.661, measured on
/// 1080i made from 1080p50 against the true frames (no encoding): VMAF 85.94 -> 87.70, 31.91 -> 32.22 dB, SSIM 0.8932
/// -> 0.8980 (ffmpeg's bwdif, as a black box, 87.21, 32.14 dB, 0.8976). Without `moments` (no neighbouring frame),
/// the kept field's part alone. ([`missing_line`] has the same sum of both parts for a whole line.)
fn vertical_temporal(
    [far_above, above, below, far_below]: [&[u8]; 4],
    moments: Option<[[&[u8]; 3]; 2]>,
    x: usize,
) -> i32 {
    let sample = |line: &[u8]| i32::from(line.get(x).copied().unwrap_or(0));
    // In 128ths: the kept field's part (-1, 17, 17, -1) / 32, the other field's (20 x the line - 10 x each line two
    // away) / 128 over the sum of its two moments.
    let low = 68 * (sample(above) + sample(below)) - 4 * (sample(far_above) + sample(far_below));
    let high = moments.map_or(0, |[first, second]| {
        let at = |index: usize| {
            first.get(index).map_or(0, |line| sample(line))
                + second.get(index).map_or(0, |line| sample(line))
        };
        20 * at(1) - 10 * (at(0) + at(2))
    });
    (low + high + 64).div_euclid(128)
}

/// The field order of an interlaced `source` (`Some(true)`: the top field first), `None` for a progressive one.
pub(crate) fn field_order(source: &Source) -> Option<bool> {
    match crate::field_type::field_type(source.path())? {
        crate::FieldType::UpperFirst => Some(true),
        crate::FieldType::LowerFirst => Some(false),
        crate::FieldType::Progressive => None,
    }
}

/// The frames of an interlaced source whose fields do not stay apart, each picture made the moment of one field
/// ([`one_field`]) from the frame at its time and the ones before and after it, each decoded once as the pictures go
/// forward. Frames are told apart by their number at the source's rate (a decoded frame's own time is not always
/// filled in), or M6.1056 on its own timeline when they are not evenly spaced: clips joined by copying start up to a
/// frame beside the places that even spacing has, and the field shown was up to half a frame from its time.
pub(crate) struct Woven {
    top_first: bool,
    rate: filmcraft_time::FrameRate,
    frames: Vec<(i64, Arc<VideoFrame>)>,
}

/// The decoded frames [`Woven`] keeps.
const WOVEN_FRAMES: usize = 4;

/// A frame of the source: its number, when it starts, how long its two fields are shown (the last one goes on where
/// pictures are missing after it), and when the next one starts.
#[derive(Clone, Copy)]
struct Place {
    index: i64,
    start: Tick,
    length: i64,
    end: Tick,
}

impl Woven {
    /// For an interlaced `source`; none for a progressive one.
    pub(crate) fn of(source: &Source) -> Option<Self> {
        let top_first = field_order(source)?;
        let rate = source.info().video.as_ref()?.frame_rate;
        (rate.num > 0 && rate.den > 0).then(|| Self {
            top_first,
            rate,
            frames: Vec::new(),
        })
    }

    /// The picture at `time` ([`Moment::frame`]).
    pub(crate) fn picture(
        &mut self,
        source: &Source,
        time: Tick,
    ) -> Result<Arc<VideoFrame>, TranscodeError> {
        self.moment(source, time).map(|moment| moment.frame())
    }

    /// What the picture at `time` is made of.
    pub(crate) fn moment(&mut self, source: &Source, time: Tick) -> Result<Moment, TranscodeError> {
        let place = self.place_at(source, time);
        let (frame, around) = self.around(source, time)?;
        let keep_top = top_at(time.0, place.start.0, place.length, self.top_first);
        Ok(Moment {
            frame,
            field: Some((around, (keep_top, keep_top == self.top_first))),
        })
    }

    /// M6.956: the moment at `time` mixed, under Encore's frame blending, with the one after it where `time` falls
    /// between the two (as whole frames are, [`crate::blend::picture_at`]): each rendered (RGB24) by `render`.
    pub(crate) fn mixed(
        &mut self,
        source: &Source,
        time: Tick,
        render: &dyn Fn(&VideoFrame) -> Result<Vec<u8>, TranscodeError>,
    ) -> Result<Vec<u8>, TranscodeError> {
        let picture = render(&self.moment(source, time)?.frame())?;
        let fields = FrameRate {
            num: self.rate.num.saturating_mul(2),
            den: self.rate.den,
        };
        let after = crate::source::nearness(fields, time)
            .filter(|(after, _)| after.0 < source.info().duration.0);
        // Past what can be decoded: the moment alone.
        let next = after.and_then(|(after, weight)| {
            let moment = self.moment(source, Tick(after.0.saturating_add(SLACK)));
            Some((moment.ok()?, weight))
        });
        let Some((next, weight)) = next else {
            return Ok(picture);
        };
        Ok(crate::blend::mix(&picture, &render(&next.frame())?, weight))
    }

    /// The source's frame at `time` and the frames before and after it (none past the source's ends).
    pub(crate) fn around(
        &mut self,
        source: &Source,
        time: Tick,
    ) -> Result<(Arc<VideoFrame>, [Option<Arc<VideoFrame>>; 2]), TranscodeError> {
        let place = self.place_at(source, time);
        let now = self.frame(source, place)?;
        // (On a timeline of its own, the one shown up to this one's start, and from its end on.)
        let before = match self.on_its_timeline(source, Tick(place.start.0.saturating_sub(1))) {
            Some(before) => before,
            None => self.evenly(place.index.saturating_sub(1)),
        };
        let before = (place.index > 0 && before.index < place.index)
            .then(|| self.frame(source, before).ok())
            .flatten();
        let after = self
            .on_its_timeline(source, place.end)
            .unwrap_or_else(|| self.evenly(place.index.saturating_add(1)));
        let after = (place.end.0 < source.info().duration.0)
            .then(|| self.frame(source, after).ok())
            .flatten();
        Ok((now, [before, after]))
    }

    /// The source's frame shown at `time`.
    fn place_at(&self, source: &Source, time: Tick) -> Place {
        self.on_its_timeline(source, time)
            .unwrap_or_else(|| self.evenly(self.rate.frame_at(time)))
    }

    /// The frame shown at `time` of a source whose frames are not evenly spaced.
    fn on_its_timeline(&self, source: &Source, time: Tick) -> Option<Place> {
        let (index, start, end) = source.shown_at(time)?;
        let shown = end.0.saturating_sub(start.0);
        Some(Place {
            index: i64::try_from(index).unwrap_or(i64::MAX),
            start,
            length: shown.min(self.rate.tick_of(1).0),
            end,
        })
    }

    /// Frame `index` of a source whose frames are.
    fn evenly(&self, index: i64) -> Place {
        let start = self.rate.tick_of(index);
        let end = self.rate.tick_of(index.saturating_add(1));
        Place {
            index,
            start,
            length: end.0.saturating_sub(start.0),
            end,
        }
    }

    /// Whether the source's top field comes first in time.
    pub(crate) fn top_first(&self) -> bool {
        self.top_first
    }

    /// The source's frame at `place` (asked for at the middle of its time; one kept from before when it is).
    fn frame(&mut self, source: &Source, place: Place) -> Result<Arc<VideoFrame>, TranscodeError> {
        let Place {
            index, start, end, ..
        } = place;
        if let Some((_, frame)) = self.frames.iter().find(|(kept, _)| *kept == index) {
            return Ok(Arc::clone(frame));
        }
        let middle = Tick(start.0.saturating_add(end.0.saturating_sub(start.0) / 2));
        let frame = source.video_frame(middle)?;
        if self.frames.len() >= WOVEN_FRAMES {
            self.frames.remove(0);
        }
        self.frames.push((index, Arc::clone(&frame)));
        Ok(frame)
    }
}

/// What a picture of one moment is made of, decoded: a frame, and for an interlaced source's the frames before and after
/// it and which of its fields is kept (the top one, the first one).
pub(crate) struct Moment {
    frame: Arc<VideoFrame>,
    field: Option<([Option<Arc<VideoFrame>>; 2], (bool, bool))>,
}

impl Moment {
    /// A progressive source's frame.
    pub(crate) fn whole(frame: Arc<VideoFrame>) -> Self {
        Self { frame, field: None }
    }

    /// The picture: the source's frame made the moment of its kept field, or the frame as it is when its planes are
    /// not taken (RGB, an odd size).
    pub(crate) fn frame(&self) -> Arc<VideoFrame> {
        self.field
            .as_ref()
            .and_then(|([before, after], keep)| {
                one_field_frame(&self.frame, *keep, [before.as_deref(), after.as_deref()])
            })
            .map_or_else(|| Arc::clone(&self.frame), Arc::new)
    }
}

/// [`one_field`] of a decoded frame, as a frame of its own (8-bit 4:2:0, or M6.790 4:2:2 where the frame is; its
/// colours, shape and time); none when its planes are not taken ([`full_chroma`]).
pub(crate) fn one_field_frame(
    frame: &VideoFrame,
    keep: (bool, bool),
    around: [Option<&VideoFrame>; 2],
) -> Option<VideoFrame> {
    let picture = full_chroma(frame)?;
    let [before, after] = around.map(|other| other.and_then(full_chroma));
    let out = one_field(&picture, keep, [before.as_ref(), after.as_ref()]);
    Some(moment_frame(out, frame))
}

/// A field's moment `out` as a frame like `frame` it was made from.
fn moment_frame(out: PlanePicture<'_>, frame: &VideoFrame) -> VideoFrame {
    let chroma = if out.chroma_lines() == out.height {
        Chroma::C422
    } else {
        Chroma::C420
    };
    VideoFrame {
        width: frame.width,
        height: frame.height,
        data: PixelData::Yuv8 {
            planes: [
                Arc::new(out.y.into_owned()),
                Arc::new(out.u.into_owned()),
                Arc::new(out.v.into_owned()),
            ],
            chroma,
            alpha: None,
        },
        color: frame.color,
        par: frame.par,
        pts: frame.pts,
    }
}

/// M6.662: an interlaced frame whose fields stay apart in a picture of another height (1080i made a DVD, 480i made a
/// 1080i Blu-ray) as the two moments of its fields, each a whole picture ([`one_field`]: the field's lines kept, the
/// other field's lines where nothing moves and the vertical-temporal estimate where something does), to be scaled as
/// progressive pictures and woven back ([`weave_lines`]: the output's top field from the top field's moment). Scaled a
/// field at a time (M6.651), each field had only its own lines, half the picture's, even where nothing moves. The
/// pictures are 8-bit 4:2:0, whose chroma lines, the two fields' in turn, sit where a progressive picture's do
/// (13818-2 6.1.1.8), so the chroma is scaled and woven as the luma is; or M6.790 4:2:2, each moment's chroma made of
/// all its field's lines ([`full_chroma`]) before it is 4:2:0. M6.790: frames of more than 8 bits are taken too (they
/// had been scaled a field at a time). `[top, bottom]`; none when the frame's planes are not taken, or its colours are
/// not the planes' (HDR, BT.2020): rounded to 8 bits before their conversion, they would band.
pub(crate) fn both_moments(
    now: &VideoFrame,
    around: [Option<&VideoFrame>; 2],
    top_first: bool,
) -> Option<[VideoFrame; 2]> {
    crate::plane_colour::colour_map(now.color)?;
    let picture = full_chroma(now)?;
    let [before, after] = around.map(|frame| frame.and_then(full_chroma));
    let moment = |keep_top: bool| {
        let out = one_field(
            &picture,
            (keep_top, keep_top == top_first),
            [before.as_ref(), after.as_ref()],
        );
        moment_frame(out, now)
    };
    let (top, bottom) = rayon::join(|| moment(true), || moment(false));
    Some([top, bottom])
}

/// M6.662: a plane of `lines` lines of `stride` samples woven from two of the same size: line `j` from `top` when `j`
/// is even, from `bottom` when it is odd (a 4:2:0 chroma plane's lines alternate between the fields as the luma's do).
pub(crate) fn weave_lines(
    top: &[u8],
    bottom: &[u8],
    stride: usize,
    lines: usize,
) -> Option<Vec<u8>> {
    let size = stride.checked_mul(lines)?;
    if stride == 0 || top.len() < size || bottom.len() < size {
        return None;
    }
    let mut out = vec![0_u8; size];
    for (index, line) in out.chunks_exact_mut(stride).enumerate() {
        let from = if index % 2 == 0 { top } else { bottom };
        line.copy_from_slice(from.get(index * stride..(index + 1) * stride)?);
    }
    Some(out)
}

/// Which field of an interlaced frame shows the moment `time` (ticks): the first (`top_first`'s) for the first
/// half of the frame's time from `start`, the second after it; `duration` is the frame's time.
pub(crate) fn top_at(time: i64, start: i64, duration: i64, top_first: bool) -> bool {
    let second = duration > 0 && time.saturating_sub(start).saturating_mul(2) >= duration;
    top_first != second
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing)]
    use super::{
        Arc, Chroma, PixelData, Tick, VideoFrame, both_moments, fill_plane, one_field,
        one_field_frame, top_at, weave_lines,
    };
    use crate::plane_colour::PlanePicture;
    use std::borrow::Cow;

    /// A 6 x 8 plane: lines of the top field from `top(x, row)`, the bottom field's from `bottom(x, row)`.
    fn woven(top: impl Fn(usize, usize) -> u8, bottom: impl Fn(usize, usize) -> u8) -> Vec<u8> {
        (0..8)
            .flat_map(|row| {
                (0..6)
                    .map(|x| {
                        if row % 2 == 0 {
                            top(x, row)
                        } else {
                            bottom(x, row)
                        }
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    #[test]
    fn still_detail_stays_and_a_moving_edge_loses_its_comb() {
        // Fine horizontal stripes (top 40, bottom 200), the same in the frames before and after: still, kept.
        let stripes = woven(|_, _| 40, |_, _| 200);
        assert_eq!(
            fill_plane(
                &stripes,
                [Some(&stripes), Some(&stripes)],
                (6, 8),
                (true, true)
            ),
            stripes
        );
        // An edge moving right: the top field dark left of x 3, the bottom field (a moment later) left of x 4; the
        // frame before has it at 2 / 3, the one after at 4 / 5. Moving: the bottom field's lines are interpolated
        // from the top field's, so every line shows the top field's edge.
        let at = |edge_top: usize, edge_bottom: usize| {
            woven(
                move |x, _| if x < edge_top { 20 } else { 220 },
                move |x, _| if x < edge_bottom { 20 } else { 220 },
            )
        };
        let (before, now, after) = (at(2, 3), at(3, 4), at(4, 5));
        let out = fill_plane(&now, [Some(&before), Some(&after)], (6, 8), (true, true));
        for row in 0..8 {
            assert_eq!(
                &out[row * 6..row * 6 + 6],
                &[20, 20, 20, 220, 220, 220],
                "line {row}"
            );
        }
        // Keeping the bottom field (the second, its moment between this frame's top field and the next frame's): the top
        // field's lines follow it.
        let out = fill_plane(&now, [Some(&before), Some(&after)], (6, 8), (false, false));
        for row in 0..8 {
            assert_eq!(
                &out[row * 6..row * 6 + 6],
                &[20, 20, 20, 20, 220, 220],
                "line {row}"
            );
        }
    }

    /// M6.924: the lines made many samples at a time are those made a sample at a time, whatever the width, the kept
    /// field and the frames there are.
    #[test]
    fn lines_made_at_once_are_their_samples() {
        let mut seed = 0x2545_F491_u32;
        let mut plane = |size: usize| -> Vec<u8> {
            (0..size)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    // Far apart (0, 255), or near one another.
                    match seed >> 30 {
                        0 => 0,
                        1 => 255,
                        _ => 100 + (seed >> 8) as u8 % 24,
                    }
                })
                .collect()
        };
        let height = 11;
        for width in [1, 7, 32, 45, 100] {
            let size = width * height;
            let (now, before, after) = (plane(size), plane(size), plane(size));
            for (keep_top, keep_first) in
                [(true, true), (true, false), (false, true), (false, false)]
            {
                for around in [
                    [Some(&before[..]), Some(&after[..])],
                    [Some(&before[..]), None],
                    [None, Some(&after[..])],
                ] {
                    let made = fill_plane(&now, around, (width, height), (keep_top, keep_first));
                    let [other, far] = if keep_first {
                        around
                    } else {
                        [around[1], around[0]]
                    };
                    for row in 0..height {
                        let of =
                            |plane: &[u8], row: usize, x: usize| i32::from(plane[row * width + x]);
                        let missing = row % 2 == usize::from(keep_top);
                        // (Without the other field's other moment: the test below.)
                        let Some(other) = other.filter(|_| missing) else {
                            if !missing {
                                let line = row * width..(row + 1) * width;
                                assert_eq!(made[line.clone()], now[line]);
                            }
                            continue;
                        };
                        let size = (width, height);
                        let lines = super::kept_lines(&now, size, row).expect("lines");
                        let moments = [&now[..], other]
                            .map(|plane| super::other_lines(plane, size, row).expect("lines"));
                        let above = row.checked_sub(1).unwrap_or(row + 1);
                        let below = if row + 1 < height { row + 1 } else { row - 1 };
                        for x in 0..width {
                            let (then, own) = (of(other, row, x), of(&now, row, x));
                            let moved = |frame: &[u8]| {
                                ((of(&now, above, x) - of(frame, above, x)).abs()
                                    + (of(&now, below, x) - of(frame, below, x)).abs()
                                    + 1)
                                    / 2
                            };
                            let change = ((then - own).abs() / 2)
                                .max(moved(other))
                                .max(far.map_or(0, moved));
                            let estimate = (then + own + 1) / 2;
                            let value = super::vertical_temporal(lines, Some(moments), x)
                                .clamp(estimate - change, estimate + change)
                                .clamp(0, 255);
                            let name = format!("{width}: line {row}, sample {x}");
                            assert_eq!(i32::from(made[row * width + x]), value, "{name}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn without_neighbours_only_combs_are_interpolated() {
        let stripes = woven(|_, _| 100, |_, _| 108);
        assert_eq!(
            fill_plane(&stripes, [None, None], (6, 8), (true, true)),
            stripes
        );
        let comb = woven(|_, _| 20, |_, _| 220);
        assert!(
            fill_plane(&comb, [None, None], (6, 8), (true, true))
                .iter()
                .all(|v| *v == 20)
        );
    }

    #[test]
    fn the_other_fields_fine_detail_is_added_to_the_kept_fields_slope() {
        let line = |value: u8| vec![value; 4];
        // Kept lines 3 and 1 away above and below on a curve (56, 24 | 24, 56): the kept field's part alone gives
        // (17 x 48 - 112) / 32 = 22, nearer the curve's 20 than the two nearest lines' 24.
        let (far, near) = (line(56), line(24));
        let kept = [
            far.as_slice(),
            near.as_slice(),
            near.as_slice(),
            far.as_slice(),
        ];
        assert_eq!(super::vertical_temporal(kept, None, 0), 22);
        // The other field's moments flat vertically: nothing added.
        let flat = line(90);
        let flat_moment = [flat.as_slice(); 3];
        assert_eq!(
            super::vertical_temporal(kept, Some([flat_moment, flat_moment]), 0),
            22
        );
        // A thin bright line in the other field (100 here, 40 two lines away, in both moments): 5/16 of its rise of
        // 60 is added.
        let (peak, around) = (line(100), line(40));
        let thin = [around.as_slice(), peak.as_slice(), around.as_slice()];
        assert_eq!(
            super::vertical_temporal(kept, Some([thin, thin]), 0),
            22 + 19
        );
        // A flat area stays flat, and samples past a line's end read as 0 rather than failing.
        let flat_kept = [flat.as_slice(); 4];
        assert_eq!(
            super::vertical_temporal(flat_kept, Some([flat_moment, flat_moment]), 3),
            90
        );
        assert_eq!(super::vertical_temporal(flat_kept, None, 9), 0);
    }

    /// A sharp bright block (lines 4 to 11 of 16) moving right 4 samples a field: keeping either field, the other
    /// field's lines inside the block follow the kept field's edges, with no comb (the other moment's edge) left.
    #[test]
    fn a_moving_sharp_block_leaves_no_comb() {
        let (w, h) = (40usize, 16usize);
        // The block's left edge in each field: the top field at `left`, the bottom field (a moment later) 4 further.
        let frame = |left: usize| -> Vec<u8> {
            (0..h)
                .flat_map(|row| {
                    let edge = if row % 2 == 0 { left } else { left + 4 };
                    (0..w).map(move |x| {
                        if (4..12).contains(&row) && (edge..edge + 12).contains(&x) {
                            235
                        } else {
                            16
                        }
                    })
                })
                .collect()
        };
        let (before, now, after) = (frame(4), frame(12), frame(20));
        for (keep_top, left) in [(true, 12), (false, 16)] {
            let out = fill_plane(
                &now,
                [Some(&before), Some(&after)],
                (w, h),
                (keep_top, keep_top),
            );
            for row in 6..10 {
                let line = &out[row * w..(row + 1) * w];
                for x in 0..w {
                    let inside = (left..left + 12).contains(&x);
                    let value = line[x];
                    assert!(
                        if inside { value > 200 } else { value < 50 },
                        "keep top {keep_top}, line {row}, x {x}: {value}"
                    );
                }
            }
        }
    }

    #[test]
    fn motion_after_the_kept_field_counts_too() {
        // Stripes (top 40, bottom 200) still from the frame before, but the frame after's top field is brighter: the
        // place is changing, so the missing (bottom) lines move toward the kept field's lines by that much, where
        // looking at the frame before alone kept them as they are.
        let now = woven(|_, _| 40, |_, _| 200);
        let after = woven(|_, _| 120, |_, _| 200);
        let out = fill_plane(&now, [Some(&now), Some(&after)], (6, 8), (true, true));
        for row in (1..8).step_by(2) {
            assert!(
                out[row * 6..row * 6 + 6].iter().all(|v| *v == 120),
                "line {row}"
            );
        }
        assert_eq!(
            fill_plane(&now, [Some(&now), None], (6, 8), (true, true)),
            now
        );
        // The kept lines stay.
        for row in (0..8).step_by(2) {
            assert!(
                out[row * 6..row * 6 + 6].iter().all(|v| *v == 40),
                "line {row}"
            );
        }
    }

    #[test]
    fn the_chroma_follows_the_same_fields() {
        let (w, h) = (4usize, 4usize);
        let y: Vec<u8> = (0..w * h)
            .map(|i| if (i / w) % 2 == 0 { 50 } else { 250 })
            .collect();
        let chroma: Vec<u8> = (0..4)
            .map(|i| if (i / 2) % 2 == 0 { 60 } else { 200 })
            .collect();
        let picture = PlanePicture {
            y: Cow::Owned(y),
            u: Cow::Owned(chroma.clone()),
            v: Cow::Owned(chroma),
            width: w,
            height: h,
        };
        let out = one_field(&picture, (true, true), [None, None]);
        assert!(out.y.iter().all(|v| *v == 50));
        assert!(out.u.iter().all(|v| *v == 60) && out.v.iter().all(|v| *v == 60));
    }

    /// M6.790: a 4:2:2 picture's chroma (NTSC DV's too), a line for each of the luma's, is made the field's moment line by
    /// line: the other moment's colour had been averaged into each line before. Pictures of more than 8 bits, 4:2:0 too,
    /// have moments like any other (they had none, and were scaled a field at a time).
    #[test]
    fn a_full_chromas_fields_are_not_mixed() {
        let (w, h) = (8usize, 16usize);
        // Cb and Cr of a frame whose even lines are `even` and whose odd lines are `odd`.
        let frame = |(even, odd): (u8, u8), deep: bool, sampling: Chroma| -> VideoFrame {
            let plane = |width: usize, lines: usize| -> Vec<u8> {
                (0..width * lines)
                    .map(|i| [even, odd][i / width % 2])
                    .collect()
            };
            let lines = if sampling == Chroma::C422 { h } else { h / 2 };
            let planes = [plane(w, h), plane(w / 2, lines), plane(w / 2, lines)];
            VideoFrame {
                width: w as u32,
                height: h as u32,
                data: if deep {
                    PixelData::Yuv16 {
                        planes: planes
                            .map(|p| Arc::new(p.iter().map(|v| u16::from(*v) << 2).collect())),
                        chroma: sampling,
                        bits: 10,
                        alpha: None,
                    }
                } else {
                    PixelData::Yuv8 {
                        planes: planes.map(Arc::new),
                        chroma: sampling,
                        alpha: None,
                    }
                },
                color: filmcraft_color::ColorInfo::default(),
                par: (1, 1),
                pts: Tick(0),
            }
        };
        for (deep, sampling) in [
            (false, Chroma::C422),
            (true, Chroma::C422),
            (true, Chroma::C420),
        ] {
            let now = frame((60, 200), deep, sampling);
            let chroma = |picture: &VideoFrame| match &picture.data {
                PixelData::Yuv8 {
                    planes: [_, u, v],
                    chroma,
                    ..
                } if *chroma == sampling => [u.to_vec(), v.to_vec()],
                _ => panic!("not 8 bits of the same chroma"),
            };
            let top = one_field_frame(&now, (true, true), [None, None]).unwrap();
            assert!(
                chroma(&top).concat().iter().all(|v| *v == 60),
                "{deep} {sampling:?}"
            );
            let moments = both_moments(&now, [None, None], true).unwrap();
            for (moment, colour) in moments.iter().zip([60, 200]) {
                assert!(
                    chroma(moment).concat().iter().all(|v| *v == colour),
                    "{deep} {sampling:?}"
                );
            }
            // HDR's are not rounded to 8 bits before their colours are converted.
            let hdr = VideoFrame {
                color: filmcraft_color::ColorInfo {
                    transfer: filmcraft_color::Transfer::Hlg,
                    ..now.color
                },
                ..now
            };
            assert!(both_moments(&hdr, [None, None], true).is_none());
        }
    }

    /// M6.662: a woven plane's even lines are the top picture's, its odd lines the bottom one's; planes too short for
    /// the size are not woven.
    #[test]
    fn woven_lines_alternate_between_the_two_pictures() {
        let (top, bottom) = (vec![1_u8; 12], vec![2_u8; 12]);
        assert_eq!(
            weave_lines(&top, &bottom, 3, 4),
            Some(vec![1, 1, 1, 2, 2, 2, 1, 1, 1, 2, 2, 2])
        );
        assert_eq!(weave_lines(&top[..6], &bottom, 3, 4), None);
        assert_eq!(weave_lines(&top, &bottom, 0, 4), None);
    }

    #[test]
    fn the_field_shown_follows_the_time() {
        assert!(top_at(0, 0, 1000, true));
        assert!(top_at(499, 0, 1000, true));
        assert!(!top_at(500, 0, 1000, true));
        assert!(!top_at(0, 0, 1000, false));
        assert!(top_at(700, 0, 1000, false));
        assert!(top_at(700, 0, 0, true));
    }
}
