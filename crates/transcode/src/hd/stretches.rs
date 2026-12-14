//! M6.1050: H.264 on the processor, several stretches of a video at a time.
//!
//! The encoder (craft-video's) keeps four or five threads busy, however many the processor has. So a video is cut into
//! stretches ([`of`]), each with an encoder of its own, and what they make is written one after the other. How the video is
//! cut, its number of pictures and its pictures say alone; how many are encoded at a time, the computer ([`Place`]): so the
//! stream is the same on every one.
//!
//! The stream is as good as one encoder's, and of the same size:
//!
//! - One encoder spreads the bits of one pass over the whole video by what its scan found. Here every stretch is scanned, the
//!   bits are shared out by what their pictures cost ([`Costs`], [`rates`]), and each encoder spreads its share by the scan
//!   of its stretch.
//! - An encoder that starts in the middle of a video gives its first pictures too many bits, and those after them too few. So
//!   each starts a group of pictures early, and what it makes is written from the next IDR picture on ([`Video::join`]).
//! - What a player's buffer does not hold where two stretches meet is encoded again with the rest of what it does not
//!   ([`super::keep_to_the_buffer`]).
//!
//! Two passes are one encoder's, as before: the second gives the bits to the hard pictures of the whole video much more freely
//! than a share told beforehand does, and by little things the first one measured. Both passes in stretches, and the first one
//! alone, looked worse at the same size (0.5 and 0.2 of VMAF).

use std::collections::BTreeMap;
use std::io::Write;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError, mpsc};

use craft_video::h264::{Encoder, EncoderConfig, FrameScan, Pass, Preset, RateControl};
use filmcraft_time::Tick;

use super::{AccessUnit, HdCodec, HdOptions, PacketWriter, YuvPlanes};
use crate::decoded_room::installed_memory;
use crate::source::Source;
use crate::stream_fields::FieldsFrom;
use crate::{RateMode, TranscodeError};

/// The groups of pictures of a stretch (a second each, as a Blu-ray's are): so many at least, and up to so many in a video
/// that has more than [`MANY`] such stretches.
const LEAST_GROUPS: u64 = 10;
const MOST_GROUPS: u64 = 20;
const MANY: u64 = 16;
/// The threads of one encoder: as many as the slices of a picture at least, as it makes no more slices than that.
const THREADS: usize = 4;
/// How many of the processor's threads there is another stretch encoded at a time for, and the most stretches.
const THREADS_EACH: usize = 4;
const MOST_AT_A_TIME: usize = 8;
/// Stretches encoded ahead of the one that is written next, beyond those being encoded: their streams wait in memory.
const AHEAD: usize = 2;
/// The least of the average bit rate that a stretch gets.
const LEAST: f64 = 0.02;

/// The most stretches encoded at a time ([`set_encodes_at_a_time`]); 0: as many as the processor takes.
static MOST: AtomicUsize = AtomicUsize::new(0);

/// The stretches being encoded, of all the videos together: how many, and their memory.
static BUSY: Mutex<(usize, u64)> = Mutex::new((0, 0));
static LESS_BUSY: Condvar = Condvar::new();

/// M6.1050: the most H.264 encoders that work at a time on the stretches of the videos being encoded (Preferences ▸ Memory:
/// each takes memory of its own); 0: as many as the processor takes.
pub fn set_encodes_at_a_time(most: usize) {
    MOST.store(most, Ordering::Relaxed);
}

/// How many stretches are encoded at a time.
fn at_a_time() -> usize {
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let own = (threads / THREADS_EACH).clamp(1, MOST_AT_A_TIME);
    match MOST.load(Ordering::Relaxed) {
        0 => own,
        most => most.min(own),
    }
}

/// Whether another stretch, of so much `memory`, may be encoded beside those that `busy` tells of, `most` at a time and in no
/// more than `all` bytes (0: not known). One always may.
fn may(busy: (usize, u64), memory: u64, (most, all): (usize, u64)) -> bool {
    let (count, taken) = busy;
    count == 0 || count < most && (all == 0 || taken.saturating_add(memory) <= all)
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The place of one of the stretches being encoded, and the memory it takes.
struct Place(u64);

impl Place {
    /// Waits for one to be free.
    fn take(memory: u64) -> Self {
        let mut busy = locked(&BUSY);
        while !may(*busy, memory, (at_a_time(), installed_memory() / 2)) {
            busy = LESS_BUSY.wait(busy).unwrap_or_else(PoisonError::into_inner);
        }
        *busy = (busy.0.saturating_add(1), busy.1.saturating_add(memory));
        Self(memory)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut busy = locked(&BUSY);
        *busy = (busy.0.saturating_sub(1), busy.1.saturating_sub(self.0));
        LESS_BUSY.notify_all();
    }
}

/// The readers of one video: each stretch is read by one of its own, which the next one takes over.
struct Readers<'a> {
    video: &'a Source,
    spare: Mutex<Vec<Source>>,
}

impl<'a> Readers<'a> {
    fn of(video: &'a Source) -> Self {
        Self {
            video,
            spare: Mutex::default(),
        }
    }

    fn with<R>(
        &self,
        work: impl FnOnce(&Source) -> Result<R, TranscodeError>,
    ) -> Result<R, TranscodeError> {
        let spare = locked(&self.spare).pop();
        let reader = spare.map_or_else(|| self.video.again(), Ok)?;
        let made = work(&reader)?;
        locked(&self.spare).push(reader);
        Ok(made)
    }
}

/// Which stretch is next, and how far they are written.
#[derive(Default)]
struct Line {
    turns: Mutex<Turns>,
    changed: Condvar,
}

#[derive(Default)]
struct Turns {
    next: usize,
    written: usize,
    stopped: bool,
}

impl Line {
    /// The number of the next of `count` stretches, once the one written next is no more than `ahead` before it.
    fn next(&self, count: usize, ahead: usize) -> Option<usize> {
        let mut turns = locked(&self.turns);
        while !turns.stopped
            && turns.next < count
            && turns.next >= turns.written.saturating_add(ahead)
        {
            turns = self
                .changed
                .wait(turns)
                .unwrap_or_else(PoisonError::into_inner);
        }
        let next = turns.next;
        turns.next = next.saturating_add(1);
        (!turns.stopped && next < count).then_some(next)
    }

    fn change(&self, how: impl FnOnce(&mut Turns)) {
        how(&mut locked(&self.turns));
        self.changed.notify_all();
    }

    fn stopped(&self) -> bool {
        locked(&self.turns).stopped
    }
}

/// What a stretch's thread says to the one that writes.
enum Message<R> {
    /// How far stretch number `.0` is (0 to 1).
    Progress(usize, f32),
    Done(usize, Result<R, TranscodeError>),
}

/// The bytes of a stretch, and its access units in them, at their times in the video.
struct Made {
    data: Vec<u8>,
    units: Vec<AccessUnit>,
}

impl Made {
    /// What comes from access unit number `first` on, if decoding can start there.
    fn from(mut self, first: usize) -> Option<Self> {
        if first == 0 {
            return Some(self);
        }
        let start = self.units.get(first).filter(|unit| unit.keyframe)?.offset;
        let bytes = usize::try_from(start).ok()?.min(self.data.len());
        drop(self.data.drain(..bytes));
        drop(self.units.drain(..first));
        for unit in &mut self.units {
            unit.offset = unit.offset.checked_sub(start)?;
        }
        Some(self)
    }
}

/// A stretch as its encoder gets it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Part {
    /// The pictures its encoder gets.
    pictures: Range<u64>,
    /// The first of them that is written: those before it bring the encoder to where it would be, had it encoded all of the
    /// video so far.
    first: u64,
}

impl Part {
    /// How many of its pictures are not written.
    fn lead(&self) -> usize {
        usize::try_from(self.first.saturating_sub(self.pictures.start)).unwrap_or(usize::MAX)
    }
}

/// The number of `pictures`.
fn count(pictures: &Range<u64>) -> u64 {
    pictures.end.saturating_sub(pictures.start)
}

/// The scan of a part's pictures for its encoder, and what each of them costs.
type Scan = (Box<FrameScan>, Vec<f64>);

/// The stretches a video of `frames` pictures is encoded in, whole groups of pictures but for the end of the last one; none
/// when it is one encoder's: H.264 in one pass, and long enough for two, is encoded in stretches.
pub(super) fn of(frames: u64, options: &HdOptions) -> Vec<Range<u64>> {
    if options.codec != HdCodec::H264 || options.mode == RateMode::Vbr2Pass {
        return Vec::new();
    }
    let group = u64::from(super::keyint(options)).max(1);
    let groups = frames / group;
    let each = (groups / MANY).clamp(LEAST_GROUPS, MOST_GROUPS);
    let count = groups / each;
    if count < 2 {
        return Vec::new();
    }
    let start = |number: u64| groups.saturating_mul(number) / count * group;
    (0..count)
        .map(|number| {
            let end = number.saturating_add(1);
            start(number)..if end == count { frames } else { start(end) }
        })
        .collect()
}

/// The average bit rate (kbit/s) of each of the stretches `parts`, as many pictures (`.0`) that cost so much together (`.1`):
/// as much for each as it costs, `target` in all, and none more than `most` (which the others get then).
fn shares(parts: &[(u64, f64)], target: u32, most: u32) -> Vec<u32> {
    let most = f64::from(most);
    // `as` is exact enough for numbers of pictures.
    let frames = |part: &(u64, f64)| part.0 as f64;
    let mut bits: f64 = parts.iter().map(frames).sum::<f64>() * f64::from(target);
    let mut full = vec![false; parts.len()];
    loop {
        let rest = || parts.iter().zip(&full).filter(|(_, full)| !**full);
        let cost: f64 = rest().map(|(part, _)| part.1).sum();
        let pictures: f64 = rest().map(|(part, _)| frames(part)).sum();
        let rate = |part: &(u64, f64)| {
            if cost > 0.0 && cost.is_finite() && part.0 > 0 {
                bits * part.1 / cost / frames(part)
            } else {
                bits / pictures.max(1.0)
            }
        };
        let rates: Vec<f64> = parts.iter().map(rate).collect();
        let over: Vec<bool> = rates
            .iter()
            .zip(&full)
            .map(|(rate, full)| !full && *rate > most)
            .collect();
        if !over.contains(&true) {
            let least = (f64::from(target) * LEAST).min(most);
            let kbps = |(rate, full): (&f64, &bool)| if *full { most } else { rate.max(least) };
            // `as` saturates.
            return rates
                .iter()
                .zip(&full)
                .map(|one| (kbps(one).round() as u32).max(1))
                .collect();
        }
        for ((part, full), over) in parts.iter().zip(&mut full).zip(over) {
            if over {
                *full = true;
                bits -= frames(part) * most;
            }
        }
    }
}

/// What the encoder of each part is asked for, kbit/s: the parts, with what each of their pictures costs, share the bits of
/// `target` on average by what their written pictures cost ([`shares`]).
fn rates(parts: &[(&Part, &[f64])], target: u32, most: u32) -> Vec<u32> {
    let written: Vec<(u64, f64)> = parts
        .iter()
        .map(|(part, costs)| {
            let own = part.pictures.end.saturating_sub(part.first);
            (own, costs.iter().skip(part.lead()).sum())
        })
        .collect();
    shares(&written, target, most)
        .into_iter()
        .zip(parts.iter().zip(&written))
        .map(|(kbps, ((part, costs), (own, cost)))| {
            // Its encoder spreads its bits over the pictures that are not written, too.
            let all: f64 = costs.iter().sum();
            let more = all / count(&part.pictures).max(1) as f64 / (cost / (*own).max(1) as f64);
            if more.is_finite() && more > 0.0 {
                ((f64::from(kbps) * more).round() as u32).clamp(1, most.max(1))
            } else {
                kbps
            }
        })
        .collect()
}

/// A video to be encoded in stretches.
pub(super) struct Video<'a> {
    pub(super) source: &'a Source,
    /// Where its first picture is in the source.
    pub(super) start: Tick,
    pub(super) options: &'a HdOptions,
    pub(super) fields: Option<FieldsFrom>,
}

impl Video<'_> {
    /// Encodes the `stretches` ([`of`]) to `packets`, in one pass.
    pub(super) fn encode<W: Write>(
        &self,
        stretches: &[Range<u64>],
        packets: &mut PacketWriter<'_, W>,
        progress: &mut dyn FnMut(f32),
    ) -> Result<(), TranscodeError> {
        let options = self.options;
        let readers = Readers::of(self.source);
        // M6.751: the pictures are scanned first, unless the rate is constant (as with a target at the peak).
        let scanned = options.mode == RateMode::Vbr && options.target_kbps < options.max_kbps;
        let share = if scanned {
            crate::picture::SCAN_SHARE
        } else {
            0.0
        };
        let parts: Vec<(Part, Option<Scan>)> = self.look(
            (&readers, stretches),
            &|pictures, read, progress| {
                let scan = || self.scan(pictures, read, progress);
                scanned.then(scan).transpose()
            },
            &mut |fraction| progress(fraction * share),
        )?;
        let costs: Vec<(&Part, &[f64])> = parts
            .iter()
            .map(|(part, scan)| {
                let costs = scan.as_ref().map_or(&[][..], |(_, costs)| costs);
                (part, costs)
            })
            .collect();
        let rates = rates(&costs, options.target_kbps, options.max_kbps);
        let plans: Vec<(&Part, Option<&FrameScan>, u32)> = parts
            .iter()
            .zip(rates)
            .map(|((part, scan), kbps)| (part, scan.as_ref().map(|(scan, _)| &**scan), kbps))
            .collect();
        in_order(
            (&plans, |(part, ..)| count(&part.pictures)),
            self.memory(),
            &|(part, scan, kbps), line, progress| {
                readers.with(|reader| self.part(part, (*scan, *kbps), (reader, line), progress))
            },
            &mut |_, made| packets.append(&made.data, made.units),
            &mut |fraction| progress(share + fraction * (1.0 - share)),
        )
    }

    /// Where each of the `stretches` starts to be written ([`Video::join`]), and what `work` finds out about its pictures.
    fn look<R: Send>(
        &self,
        (readers, stretches): (&Readers<'_>, &[Range<u64>]),
        work: &Work<'_, R>,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Vec<(Part, R)>, TranscodeError> {
        let end = stretches.last().map_or(0, |last| last.end);
        let mut parts: Vec<(Part, R)> = Vec::with_capacity(stretches.len());
        let mut first = 0;
        in_order(
            (stretches, count),
            self.memory(),
            &|stretch, line, progress| {
                readers.with(|reader| {
                    // As far as the next one's first picture that is written.
                    let end = if stretch.end == end {
                        end
                    } else {
                        self.join(stretch.end, (reader, line))?
                    };
                    let pictures = stretch.start..end;
                    let found = work(&pictures, (reader, line), progress)?;
                    Ok((pictures, found))
                })
            },
            &mut |_, (pictures, found)| {
                let next = pictures.end;
                parts.push((Part { pictures, first }, found));
                first = next;
                Ok(())
            },
            progress,
        )?;
        Ok(parts)
    }

    /// The memory a stretch takes while it is encoded, about: as that of 100 of its pictures for its encoder and what it made,
    /// and of 125 of the source's for its reader (measured: 700 MB from 1080p to 1080p, 1.6 GB from 4K to 720p).
    fn memory(&self) -> u64 {
        let bytes = |width: u32, height: u32| u64::from(width) * u64::from(height) * 3 / 2;
        let video = self.source.info().video.as_ref();
        let read = video.map_or(0, |video| bytes(video.width, video.height));
        let made = bytes(self.options.width, self.options.height);
        made.saturating_mul(100)
            .saturating_add(read.saturating_mul(125))
    }

    /// The encoder's settings for a stretch at `kbps` on average.
    fn config(&self, kbps: u32) -> EncoderConfig {
        let mut config = super::h264_config(self.options, self.fields.map(FieldsFrom::top_first));
        if let RateControl::Vbr { target_kbps, .. } = &mut config.rate {
            *target_kbps = kbps;
        }
        config.threads = THREADS;
        config
    }

    /// The `pictures`, read by the reader of `read`, to `picture`, with their numbers in them. It ends when another stretch
    /// failed (the line of `read`), too.
    fn pictures(
        &self,
        pictures: &Range<u64>,
        (reader, line): Read<'_>,
        picture: &mut dyn FnMut(u64, &YuvPlanes) -> Result<(), TranscodeError>,
        progress: &mut dyn FnMut(f32),
    ) -> Result<(), TranscodeError> {
        let first = super::frame_tick(pictures.start, self.options)?;
        let start = Tick(self.start.0.saturating_add(first.0));
        super::each_planes(
            (reader, start, count(pictures)),
            (self.options, self.fields),
            None,
            &mut |index, planes, _| {
                picture(index, planes)?;
                super::report_progress(progress, index, count(pictures));
                if line.stopped() {
                    return Err(TranscodeError::Stopped);
                }
                crate::check_stop()
            },
        )
    }

    /// Where the stretch whose encoder starts at picture `from` starts to be written: at an IDR picture that encoder makes,
    /// half a group of pictures later or more. Where that is, the pictures say and not how they are encoded, so an encoder at
    /// its fastest is asked.
    fn join(&self, from: u64, read: Read<'_>) -> Result<u64, TranscodeError> {
        let group = u64::from(super::keyint(self.options)).max(1);
        let mut config = self.config(self.options.target_kbps);
        config.preset = Preset::Speed;
        config.rate = RateControl::Qp(51);
        // It is no later than one and a half groups; some more pictures for the encoder to look ahead at.
        let to = from.saturating_add(group.saturating_mul(3) / 2 + 8);
        let made = self.coded(&mut encoder(config)?, &(from..to), read, &mut |_| {})?;
        // (The pictures shown before an IDR picture are decoded before it, too: it is the picture of its number.)
        let idr = (from..)
            .zip(&made.units)
            .skip(usize::try_from(group / 2).unwrap_or(0))
            .find_map(|(picture, unit)| unit.keyframe.then_some(picture));
        Ok(idr.unwrap_or_else(|| from.saturating_add(group)))
    }

    /// What one pass knows of `pictures` before it.
    fn scan(
        &self,
        pictures: &Range<u64>,
        read: Read<'_>,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Scan, TranscodeError> {
        let config = self.config(self.options.target_kbps);
        let mut scan = FrameScan::new(&config).map_err(wrong)?;
        let mut costs = Costs::of(config)?;
        self.pictures(
            pictures,
            read,
            &mut |_, planes| {
                scan.push(&planes.frame()).map_err(wrong)?;
                costs.push(planes)
            },
            progress,
        )?;
        Ok((Box::new(scan), costs.finish()?))
    }

    /// `part` encoded by its `scan`, at so many kilobits a second.
    fn part(
        &self,
        part: &Part,
        (scan, kbps): (Option<&FrameScan>, u32),
        read: Read<'_>,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Made, TranscodeError> {
        let mut own = encoder(self.config(kbps))?;
        if let Some(scan) = scan {
            own.set_scan(scan).map_err(wrong)?;
        }
        let made = self.coded(&mut own, &part.pictures, read, progress)?;
        // What is written starts at the IDR picture found before ([`Video::join`]).
        if let Some(made) = made.from(part.lead()) {
            return Ok(made);
        }
        // (Not there: the stretch by itself, whose first picture is one.)
        let written = part.first..part.pictures.end;
        self.coded(&mut encoder(self.config(kbps))?, &written, read, progress)
    }

    /// The `pictures` encoded by `encoder`.
    fn coded(
        &self,
        encoder: &mut Encoder,
        pictures: &Range<u64>,
        read: Read<'_>,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Made, TranscodeError> {
        let mut data = Vec::new();
        let mut packets = PacketWriter::new(&mut data, Path::new(""));
        packets.before = i64::try_from(pictures.start).unwrap_or(i64::MAX);
        let mut write = |made: Vec<craft_video::h264::Packet>| {
            made.into_iter()
                .try_for_each(|packet| packets.write_packet(&packet.into(), self.options))
        };
        self.pictures(
            pictures,
            read,
            &mut |index, planes| {
                let index = i64::try_from(index).unwrap_or(i64::MAX);
                let made = encoder.encode(&planes.frame(), index);
                write(made.map_err(wrong)?)
            },
            progress,
        )?;
        write(encoder.flush())?;
        let units = packets.units;
        Ok(Made { data, units })
    }
}

fn wrong(error: craft_video::h264::Error) -> TranscodeError {
    TranscodeError::Encode(error.to_string())
}

fn encoder(config: EncoderConfig) -> Result<Encoder, TranscodeError> {
    Encoder::new(config).map_err(wrong)
}

/// What a picture twice as complex as another one gets of the bits, as an exponent of 2: so one encoder spreads them over a
/// whole video that it scanned (measured: the shares of seven stretches come within 3 % of those it gave them).
const POWER: f64 = 0.55;

/// The lines of a strip of a picture that its complexity is taken from, and how many there are: of a 1080-line picture they
/// tell as much as all of it does.
const STRIP: usize = 64;
const STRIPS: usize = 4;

/// What pictures cost: what the encoder finds in the first of two passes over strips of them, at its fastest and its coarsest
/// ([`FrameScan`] does not tell). Small copies of the pictures told less: fine detail that does not repeat, such as grain, is
/// lost in them.
struct Costs {
    encoder: Encoder,
    /// The first lines of the strips.
    strips: Vec<usize>,
    /// How many lines each has.
    strip: usize,
    pushed: i64,
}

impl Costs {
    fn of(mut config: EncoderConfig) -> Result<Self, TranscodeError> {
        let lines = usize::try_from(config.height).unwrap_or(0);
        // Each in the middle of its part of the picture, on an even pair of lines (a field's chroma line).
        let place = |strip: usize| ((strip * 2 + 1) * lines / (STRIPS * 2) - STRIP / 2) / 4 * 4;
        // (A picture too low for strips is taken whole.)
        let (strips, strip) = if lines < STRIP * STRIPS {
            (vec![0], lines)
        } else {
            ((0..STRIPS).map(place).collect(), STRIP)
        };
        config.height = u32::try_from(strips.len() * strip).unwrap_or(0);
        config.preset = Preset::Speed;
        config.rate = RateControl::Qp(51);
        config.pass = Pass::First;
        Ok(Self {
            encoder: Encoder::new(config).map_err(wrong)?,
            strips,
            strip,
            pushed: 0,
        })
    }

    fn push(&mut self, planes: &YuvPlanes) -> Result<(), TranscodeError> {
        let of = |plane: &[u8], stride: usize, part: usize| -> Vec<u8> {
            let strip = |first: &usize| {
                plane
                    .get(first / part * stride..)?
                    .get(..self.strip / part * stride)
            };
            let strips = self.strips.iter().filter_map(strip);
            strips.flatten().copied().collect()
        };
        let strips = YuvPlanes {
            y: of(&planes.y, planes.y_stride, 1),
            u: of(&planes.u, planes.uv_stride, 2),
            v: of(&planes.v, planes.uv_stride, 2),
            ..*planes
        };
        let frame = strips.frame();
        let _ = self.encoder.encode(&frame, self.pushed).map_err(wrong)?;
        self.pushed = self.pushed.saturating_add(1);
        Ok(())
    }

    /// What each picture costs.
    fn finish(mut self) -> Result<Vec<f64>, TranscodeError> {
        let _ = self.encoder.flush();
        let stats = self.encoder.pass_stats();
        let stats = stats
            .ok_or_else(|| TranscodeError::Encode("the pictures were not measured".to_string()))?;
        let cost = |cplx: f64| cplx.max(0.0).powf(POWER);
        Ok(stats.frames.iter().map(|frame| cost(frame.cplx)).collect())
    }
}

/// What a stretch is read with: its reader, and the line it is in.
type Read<'a> = (&'a Source, &'a Line);

/// What is found out about pictures: how they are read, and how far it is (0 to 1).
type Work<'a, R> =
    dyn Fn(&Range<u64>, Read<'_>, &mut dyn FnMut(f32)) -> Result<R, TranscodeError> + Sync + 'a;

/// What is done with a stretch: the stretch, the line it is in, and how far it is (0 to 1).
type Each<'a, T, R> =
    dyn Fn(&T, &Line, &mut dyn FnMut(f32)) -> Result<R, TranscodeError> + Sync + 'a;

/// Does `work` on each of `stretches` (of as many pictures as `pictures` says), as many at a time as there are places for
/// ([`Place`], each with so much `memory`), and gives what it made to `take` in their order, with their numbers, on this
/// thread. After a failure, or when it is asked to stop, no further one is started, and the others stop at their next picture.
fn in_order<T: Sync, R: Send>(
    (stretches, pictures): (&[T], impl Fn(&T) -> u64),
    memory: u64,
    work: &Each<'_, T, R>,
    take: &mut dyn FnMut(usize, R) -> Result<(), TranscodeError>,
    progress: &mut dyn FnMut(f32),
) -> Result<(), TranscodeError> {
    let workers = at_a_time().min(stretches.len());
    let line = Line::default();
    let (sender, receiver) = mpsc::channel::<Message<R>>();
    let one = |number: usize, sender: &mpsc::Sender<Message<R>>| {
        let stretch = stretches
            .get(number)
            .ok_or_else(|| TranscodeError::Encode("no such stretch".to_string()))?;
        let _place = Place::take(memory);
        catch_unwind(AssertUnwindSafe(|| {
            work(stretch, &line, &mut |fraction| {
                let _ = sender.send(Message::Progress(number, fraction));
            })
        }))
        .unwrap_or_else(|_| {
            let what = "a part of the video could not be encoded";
            Err(TranscodeError::Encode(what.to_string()))
        })
    };
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let sender = sender.clone();
            let (line, one) = (&line, &one);
            let _ = scope.spawn(move || {
                while let Some(number) = line.next(stretches.len(), workers.saturating_add(AHEAD)) {
                    let made = one(number, &sender);
                    let failed = made.is_err();
                    // (Said before the others are stopped: the first failure is the one that is told.)
                    if sender.send(Message::Done(number, made)).is_err() || failed {
                        line.change(|turns| turns.stopped = true);
                        break;
                    }
                }
            });
        }
        drop(sender);
        // `as` is exact enough for numbers of pictures, and a fraction.
        let lengths: Vec<f64> = stretches.iter().map(|one| pictures(one) as f64).collect();
        let all = lengths.iter().sum::<f64>().max(1.0);
        let mut done = vec![0.0_f64; stretches.len()];
        let mut ready: BTreeMap<usize, R> = BTreeMap::new();
        let mut written = 0_usize;
        let mut failure = None;
        for message in receiver {
            let (number, fraction) = match message {
                Message::Progress(number, fraction) => (number, f64::from(fraction)),
                Message::Done(number, Ok(made)) => {
                    let _ = ready.insert(number, made);
                    while failure.is_none()
                        && let Some(made) = ready.remove(&written)
                    {
                        failure = take(written, made).err();
                        written = written.saturating_add(1);
                        let stopped = failure.is_some();
                        line.change(|turns| {
                            turns.written = written;
                            turns.stopped |= stopped;
                        });
                    }
                    (number, 1.0)
                }
                Message::Done(_, Err(error)) => {
                    failure = failure.or(Some(error));
                    continue;
                }
            };
            if let Some(slot) = done.get_mut(number) {
                *slot = slot.max(fraction);
            }
            let parts = done.iter().zip(&lengths);
            let sum: f64 = parts.map(|(part, length)| part * length).sum();
            progress((sum / all) as f32);
            // A stop is looked for here, too: those that encode look once a picture, and may all be past their last one.
            if failure.is_none()
                && let Err(stop) = crate::check_stop()
            {
                failure = Some(stop);
                line.change(|turns| turns.stopped = true);
            }
        }
        failure.map_or_else(crate::check_stop, Err)
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

    use super::*;
    use crate::hd::{HdPart, read_h264_index, transcode_h264_part};
    use std::sync::atomic::AtomicUsize;

    /// A disc's pictures, 12 a second and small: as many groups of pictures in fewer of them.
    fn options(mode: RateMode) -> HdOptions {
        HdOptions {
            width: 320,
            height: 256,
            fps_num: 12,
            fps_den: 1,
            target_kbps: 1200,
            max_kbps: 3000,
            codec: HdCodec::H264,
            quality: crate::BEST_QUALITY,
            rendering: crate::Rendering::default(),
            mode,
            interlaced: false,
            wide: true,
        }
    }

    /// A video is cut into ten groups of pictures or more, at whole groups, and a long one into as many as twenty; two passes
    /// and other codecs are not cut.
    #[test]
    fn a_video_is_cut_at_whole_groups_of_pictures() {
        let options = options(RateMode::Vbr);
        assert!(of(239, &options).is_empty());
        assert_eq!(of(240, &options), [0..120, 120..240]);
        assert_eq!(of(365, &options), [0..120, 120..240, 240..365]);
        for seconds in [160, 1000, 7200] {
            let frames = seconds * 12 + 5;
            let all = of(frames, &options);
            assert_eq!((all[0].start, all[all.len() - 1].end), (0, frames));
            assert!(all.windows(2).all(|two| two[0].end == two[1].start));
            assert!(all.iter().all(|one| one.start % 12 == 0));
            let least = if seconds == 160 { 120 } else { 240 };
            assert!(all.iter().all(|one| count(one) >= least), "{seconds}");
        }
        for other in [
            HdOptions {
                codec: HdCodec::Mpeg2,
                ..options.clone()
            },
            HdOptions {
                mode: RateMode::Vbr2Pass,
                ..options
            },
        ] {
            assert!(of(100_000, &other).is_empty());
        }
    }

    /// The bits go where the pictures cost more, as many as there are, and no stretch gets more than the peak.
    #[test]
    fn the_bits_are_shared_out_by_cost() {
        assert_eq!(
            shares(&[(100, 5.0), (100, 5.0)], 20_000, 40_000),
            [20_000; 2]
        );
        assert_eq!(
            shares(&[(100, 1.0), (100, 3.0)], 20_000, 40_000),
            [10_000, 30_000]
        );
        // Twice the pictures at the same cost: half the rate.
        assert_eq!(
            shares(&[(200, 1.0), (100, 1.0)], 20_000, 40_000),
            [15_000, 30_000]
        );
        // What one does not get, the others do; still 20 000 on average.
        let shared = shares(&[(100, 8.0), (100, 1.0), (100, 1.0)], 20_000, 40_000);
        assert_eq!(shared, [40_000, 10_000, 10_000]);
        // Nothing is known of them, or one costs nothing.
        assert_eq!(
            shares(&[(100, 0.0), (50, 0.0)], 20_000, 40_000),
            [20_000; 2]
        );
        assert_eq!(
            shares(&[(100, 0.0), (100, 1.0)], 20_000, 40_000),
            [400, 40_000]
        );
        assert_eq!(shares(&[(1, f64::NAN), (0, 1.0)], 20_000, 40_000).len(), 2);
    }

    /// An encoder that gets easy pictures in front of those that are written is asked for less on average: the written ones
    /// then get their share.
    #[test]
    fn what_is_not_written_is_counted_out() {
        let first = Part {
            pictures: 0..130,
            first: 0,
        };
        let second = Part {
            pictures: 120..240,
            first: 130,
        };
        let costs = [vec![1.0; 130], [vec![0.0; 10], vec![1.0; 110]].concat()];
        let parts = [(&first, costs[0].as_slice()), (&second, &costs[1])];
        assert_eq!(rates(&parts, 12_000, 40_000), [12_000, 11_000]);
        // Pictures that were not looked at.
        let parts = [(&first, &[][..]), (&second, &[])];
        assert_eq!(rates(&parts, 12_000, 40_000), [12_000; 2]);
    }

    /// As many at a time as the processor takes, and no more than the memory holds; one always.
    #[test]
    fn places_are_bounded_by_number_and_memory() {
        let limits = (4, 10_000);
        assert!(may((0, 0), 50_000, limits));
        assert!(may((3, 6_000), 4_000, limits));
        assert!(!may((3, 6_001), 4_000, limits));
        assert!(!may((4, 0), 1, limits));
        assert!(may((3, 60_000), 4_000, (4, 0)), "not known");
    }

    /// What is made is taken in order, whichever is done first, and the progress never goes back.
    #[test]
    fn stretches_are_taken_in_order() {
        let stretches: Vec<u64> = (0..12).collect();
        let mut taken = Vec::new();
        let mut shown = vec![0.0_f32];
        in_order(
            (&stretches, |_| 1),
            1,
            &|stretch, _, progress| {
                progress(0.5);
                // (The even ones take longer.)
                std::thread::sleep(std::time::Duration::from_millis(if stretch % 2 == 0 {
                    20
                } else {
                    1
                }));
                Ok(stretch * 10)
            },
            &mut |number, made| {
                taken.push((number, made));
                Ok(())
            },
            &mut |fraction| shown.push(fraction),
        )
        .unwrap();
        let wanted: Vec<(usize, u64)> =
            (0..12).map(|number| (number, number as u64 * 10)).collect();
        assert_eq!(taken, wanted);
        assert!(shown.windows(2).all(|two| two[0] <= two[1]), "{shown:?}");
        assert!((shown[shown.len() - 1] - 1.0).abs() < 1e-6);
    }

    /// The first failure is told, also a panic, and nothing after it is begun.
    #[test]
    fn a_failure_ends_the_rest() {
        let stretches: Vec<usize> = (0..100).collect();
        for panics in [false, true] {
            let begun = AtomicUsize::new(0);
            let mut taken = 0;
            let ended = in_order(
                (&stretches, |_| 1),
                1,
                &|stretch, line, _| {
                    let _ = begun.fetch_add(1, Ordering::Relaxed);
                    if *stretch == 1 {
                        assert!(!panics, "said by a test");
                        return Err(TranscodeError::Decode("the second one".to_string()));
                    }
                    // (The others go on until they are told.)
                    while *stretch > 1 && !line.stopped() {
                        std::thread::yield_now();
                    }
                    Ok(())
                },
                &mut |_, ()| {
                    taken += 1;
                    Ok(())
                },
                &mut |_| {},
            );
            let said = ended.unwrap_err().to_string();
            let wanted = if panics {
                "could not be encoded"
            } else {
                "the second one"
            };
            assert!(said.contains(wanted), "{said}");
            assert!(taken <= 1 && begun.load(Ordering::Relaxed) <= MOST_AT_A_TIME + 1);
        }
        // What is made cannot be written.
        let full = in_order(
            (&stretches, |_| 1),
            1,
            &|_, _, _| Ok(()),
            &mut |number, ()| match number {
                3 => Err(TranscodeError::Encode("disk full".to_string())),
                _ => Ok(()),
            },
            &mut |_| {},
        );
        assert!(full.unwrap_err().to_string().contains("disk full"));
    }

    /// A video of 600 pictures, 29.97 a second: a pattern that moves over a ground, which changes at picture 333 and from then
    /// on has much more in it.
    fn video() -> Vec<u8> {
        use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, Format};
        let mut encoder = Encoder::new(EncoderConfig {
            standard: disccraft_mpeg2venc::Standard::Ntsc,
            gop_size: 15,
            bitrate: 8_000_000,
            max_bitrate: 9_000_000,
            wide: false,
            format: Format::Sd,
            pulldown: false,
        })
        .unwrap();
        let mut stream = Vec::new();
        for picture in 0..600_usize {
            let busy = picture >= 333;
            let level = |at: usize| {
                let (x, y) = (at % 720 + picture * 3, at / 720);
                let wave = (x / 8 + y / 8) % 2 * 40;
                let fine = if busy { (x * 7 + y * 13) % 11 * 4 } else { 0 };
                (60 + wave + fine + usize::from(busy) * 30) as u8
            };
            let frame = disccraft_mpeg2venc::Frame420 {
                width: 720,
                height: 480,
                y: (0..720 * 480).map(level).collect(),
                cb: vec![if busy { 90 } else { 140 }; 360 * 240],
                cr: vec![128; 360 * 240],
            };
            stream.extend(encoder.encode_frame(&frame).unwrap());
        }
        stream.extend(encoder.finish());
        stream
    }

    /// A video encoded in stretches is the same stream whether one is encoded at a time or several; its pictures are all
    /// there, at their times and as they were, also where two stretches meet; and it has the size that was asked for.
    #[test]
    fn a_video_in_stretches_is_one_stream() {
        let dir = disccraft_test_support::TempDir::new("hd-stretches").unwrap();
        let source = dir.path().join("source.m2v");
        std::fs::write(&source, video()).unwrap();
        // What one encoder makes of it, in two passes.
        let mut whole = None;
        for mode in [RateMode::Vbr2Pass, RateMode::Vbr, RateMode::Cbr] {
            let options = options(mode);
            let encode = |name: &str, most: usize| {
                set_encodes_at_a_time(most);
                let es = dir.path().join(format!("{name}.h264"));
                let index = es.with_extension("idx");
                let mut shown = vec![0.0_f32];
                let frames = transcode_h264_part(
                    &source,
                    (&es, &index),
                    &options,
                    &HdPart::default(),
                    None,
                    &mut |fraction| shown.push(fraction),
                )
                .unwrap();
                assert_eq!(frames, 240);
                assert!(shown.windows(2).all(|two| two[0] <= two[1]), "{shown:?}");
                assert!((shown[shown.len() - 1] - 1.0).abs() < 1e-6);
                (es, index)
            };
            if mode == RateMode::Vbr2Pass {
                whole = Some(encode("whole", 0).0);
                continue;
            }
            let (one, one_index) = encode("one", 1);
            let (es, index) = encode("several", 0);
            assert!(std::fs::read(&one).unwrap() == std::fs::read(&es).unwrap());
            assert!(std::fs::read(one_index).unwrap() == std::fs::read(&index).unwrap());

            let units = read_h264_index(&index).unwrap();
            assert_eq!(units.len(), 240);
            let bytes: u64 = units.iter().map(|unit| u64::from(unit.len)).sum();
            assert_eq!(bytes, std::fs::metadata(&es).unwrap().len());
            let kbps = bytes as f64 * 8.0 / 20.0 / 1000.0;
            assert!((kbps / 1200.0 - 1.0).abs() < 0.1, "{mode:?}: {kbps}");
            assert!(crate::hd::fits_the_buffer(&units, &options));
            let mut times: Vec<i64> = units.iter().map(|unit| unit.pts).collect();
            times.sort_unstable();
            assert!(
                times
                    .into_iter()
                    .eq((0..240).map(|picture| picture * 7_500))
            );
            assert!(units.windows(2).all(|two| two[0].dts < two[1].dts));
            // The second stretch's encoder starts at picture 120, and its next IDR picture is the first that is written: 132,
            // or the one at the cut (333 of 29.97 a second is 133 of 12).
            let met = units
                .iter()
                .position(|unit| unit.keyframe && unit.pts >= 126 * 7_500);
            assert!(met.is_some_and(|met| (132..=134).contains(&met)), "{met:?}");

            let opened = [&es, whole.as_ref().unwrap()].map(|es| Source::open(es).unwrap());
            let mut most = 0.0_f64;
            for picture in (0..240).step_by(7).chain(128..140) {
                let time = crate::hd::frame_tick(picture, &options).unwrap();
                let pictures = [0, 1]
                    .map(|source| crate::picture::rgb_frame_at(&opened[source], time).unwrap());
                let both = pictures[0].iter().zip(&pictures[1]);
                let off: f64 = both
                    .map(|(one, other)| f64::from(one.abs_diff(*other)))
                    .sum();
                let off = off / pictures[0].len() as f64;
                most = most.max(off);
            }
            assert!(most < 6.0, "{mode:?}: {most}");
        }
        set_encodes_at_a_time(0);
    }
}
