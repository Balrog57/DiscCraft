//! What the sounds of a clip leave its video of the stream, as [`crate::mux_m2ts`] plans it, and whether a player's buffer
//! can make up for pictures that take more (M6.1031). The same for the multiplexer and for whoever asks before there is
//! anything to multiplex: what is said to fit is sent so that it fits.

use std::ops::RangeInclusive;

use crate::buffer::MAIN_LEVEL_LEAK;
use crate::mux::{packet_time, packets_of};
use crate::packet::pes_packet;
use crate::{EsInput, MuxConfig, StreamKind, UnitData};

/// The most of the mux rate video is planned at when it is sent ahead of a burst (the rest is left to audio, graphics
/// and PSI). At 48 Mbit/s, 36: above what a Blu-ray's video mostly takes. With much sound it is what that leaves
/// (M6.857), and so it is for video that takes more than this for long ([`crate::mux`]'s longest lead).
const VIDEO_SHARE_NUMERATOR: u64 = 3;
const VIDEO_SHARE_DENOMINATOR: u64 = 4;
/// The part of the mux rate that the tables and the clock take at most: one in this many.
const CONTROL_SHARE: u64 = 200;
/// The least of the mux rate video is planned at: one part in this many.
const LEAST_VIDEO_SHARE: u64 = 8;
/// The payload of a transport packet, in bytes.
const TS_PAYLOAD: u64 = 184;
/// 27 MHz ticks in one of 90 kHz.
const TICKS: u64 = 300;

/// One sound beside a video, as the multiplexer counts it: from the start of the clip (the silence before a later one is
/// on the disc too) until its last unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sound {
    /// When its first unit is decoded, and its last one (90 kHz).
    pub first: u64,
    pub last: u64,
    /// The transport packets of its units but the first one.
    pub packets: u64,
}

impl Sound {
    /// A sound of `kind` from `first` to `until` (90 kHz), each of its units `bytes` long and `ticks` after the one before.
    #[must_use]
    pub fn steady(kind: StreamKind, (first, until): (u64, u64), bytes: usize, ticks: u64) -> Self {
        let after = until.saturating_sub(first).saturating_sub(1) / ticks.max(1);
        Self {
            first,
            last: first.saturating_add(after.saturating_mul(ticks)),
            packets: after.saturating_mul(unit_packets(kind, bytes)),
        }
    }

    /// One part in so many (`part` of `whole`) of the stream of `config` from `first` to `last` (90 kHz).
    #[must_use]
    pub fn share(part: u64, whole: u64, (first, last): (u64, u64), config: &MuxConfig) -> Self {
        let packet = packet_time(config.mux_rate).unwrap_or(1).max(1);
        let all = last.saturating_sub(first).saturating_mul(TICKS) / packet;
        Self {
            first,
            last,
            packets: (all / whole.max(1)).saturating_mul(part),
        }
    }

    /// Of units decoded at such times (90 kHz), with the bytes of each, in order; `None` when there are none.
    #[must_use]
    pub fn of_units(
        kind: StreamKind,
        units: impl IntoIterator<Item = (u64, usize)>,
    ) -> Option<Self> {
        let mut units = units.into_iter();
        let (first, _) = units.next()?;
        let (last, packets) = units.fold((first, 0_u64), |(_, packets), (time, bytes)| {
            (time, packets.saturating_add(unit_packets(kind, bytes)))
        });
        Some(Self {
            first,
            last,
            packets,
        })
    }
}

/// The transport packets that a unit of `bytes` of a stream of `kind` takes when it is decoded as it is shown.
#[must_use]
pub fn unit_packets(kind: StreamKind, bytes: usize) -> u64 {
    let header = pes_packet(kind.stream_id(), 0, None, &[], false).map_or(0, |header| header.len());
    packets_of(header.saturating_add(bytes))
}

/// A picture of a video: when it is decoded (90 kHz), and its bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Picture {
    pub decoded: u64,
    pub bytes: u64,
}

/// What a player's decoder holds of a video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Buffer {
    /// Of H.264: 30 Mbit, as Encore's discs say and DiscCraft's encoder keeps to.
    H264,
    /// Of HD MPEG-2 (the largest of the high levels: ITU-T H.262 table 8-14, 9,781,248 bits).
    HighLevel,
    /// Of SD MPEG-2 (main level's, 1,835,008 bits).
    MainLevel,
}

impl Buffer {
    /// Its bytes, with those of the multiplexing buffer in front of it (ITU-T H.222.0 2.4.2.4 and 2.14.3.1: 4 ms and
    /// 1/750 s of the level's highest rate: 80 and 15 Mbit/s, and for H.264 at level 4.1 60).
    fn bytes(self) -> u64 {
        let (buffer, most) = match self {
            Self::H264 => (30_000_000_u64, 60_000_000_u64),
            Self::HighLevel => (9_781_248, 80_000_000),
            Self::MainLevel => (1_835_008, 15_000_000),
        };
        (buffer + most * 4 / 1000 + most / 750) / 8
    }

    /// The least time a packet of the video takes (27 MHz), however much room there is.
    fn leak(self) -> u64 {
        match self {
            Self::MainLevel => MAIN_LEVEL_LEAK,
            Self::H264 | Self::HighLevel => 0,
        }
    }
}

/// What the stream of a clip leaves its video, at each time.
#[derive(Debug, Clone)]
pub struct Room {
    /// How long one source packet takes (27 MHz).
    packet_time: u64,
    /// Until when each sound plays (27 MHz), and the share of the mux rate it takes, as parts in a thousand.
    sounds: Vec<(u64, u64)>,
}

impl Room {
    /// Beside `sounds`.
    #[must_use]
    pub fn beside(sounds: &[Sound], config: &MuxConfig) -> Self {
        // (A rate the multiplexer refuses leaves nothing to ask for.)
        let packet_time = packet_time(config.mux_rate).unwrap_or(1);
        // The packets a tick of each sound, over the time from its first unit to its last, as parts in a thousand of the
        // mux rate.
        let share = |sound: &Sound| {
            let span = sound.last.saturating_sub(sound.first).saturating_mul(TICKS);
            let busy = u128::from(sound.packets) * u128::from(packet_time) * 1_000;
            let share = (span > 0).then(|| busy.div_ceil(u128::from(span)))?;
            let until = sound.last.saturating_mul(TICKS);
            Some((until, u64::try_from(share).unwrap_or(u64::MAX)))
        };
        Self {
            packet_time,
            sounds: sounds.iter().filter_map(share).collect(),
        }
    }

    /// Beside the sounds among `streams`, whose units come from `readers` (as [`crate::mux_m2ts_with`]'s do).
    pub(crate) fn of_streams(
        streams: &[EsInput],
        readers: &[Option<&dyn UnitData>],
        config: &MuxConfig,
    ) -> Self {
        let sounds: Vec<Sound> = streams
            .iter()
            .enumerate()
            .filter(|(_, stream)| {
                matches!(
                    stream.kind,
                    StreamKind::Lpcm | StreamKind::Ac3 | StreamKind::Dts
                )
            })
            .filter_map(|(index, stream)| {
                let reader = readers.get(index).copied().flatten();
                let units = stream.units.iter().enumerate().map(|(number, unit)| {
                    let bytes = reader.map_or(unit.data.len(), |reader| reader.len(number));
                    (unit.dts, bytes)
                });
                Sound::of_units(stream.kind, units)
            })
            .collect();
        Self::beside(&sounds, config)
    }

    /// How long a video packet takes at `time` (27 MHz, as is what is answered) when it is sent as fast as the sounds that
    /// still play leave room for.
    fn fastest(&self, time: u64) -> u64 {
        let playing = self.sounds.iter().filter(|(until, _)| *until >= time);
        let sound = playing.fold(0_u64, |sum, (_, share)| sum.saturating_add(*share));
        let left = 1_000_u64
            .saturating_sub(1_000 / CONTROL_SHARE)
            .saturating_sub(sound)
            .max(1_000 / LEAST_VIDEO_SHARE);
        self.packet_time.saturating_mul(1_000) / left
    }

    /// When `packets` packets must start to be sent to be in by `end` (27 MHz), and how long each takes, no less than
    /// `least`: as [`Self::fastest`], or (`usual`) no faster than the usual share.
    pub(crate) fn start(&self, end: u64, packets: u64, least: u64, usual: bool) -> (u64, u64) {
        let usual = if usual {
            self.packet_time.saturating_mul(VIDEO_SHARE_DENOMINATOR) / VIDEO_SHARE_NUMERATOR
        } else {
            0
        };
        // (The sounds only end on the way: a packet sent earlier has no more room. Each turn counts one more of them.)
        let mut start = end;
        let mut time = 0;
        for _ in 0..=self.sounds.len() {
            let slower = self.fastest(start).max(usual).max(least);
            if slower == time {
                break;
            }
            time = slower;
            start = end.saturating_sub(packets.saturating_mul(time));
        }
        (start, time)
    }

    /// What is left for video at `time` (90 kHz), kilobits a second.
    #[must_use]
    pub fn kbps(&self, time: u64) -> u32 {
        let packet = self.fastest(time.saturating_mul(TICKS)).max(1);
        u32::try_from(TS_PAYLOAD * 8 * 27_000 / packet).unwrap_or(u32::MAX)
    }

    /// The bytes of video for `buffer` that come from `from` to `until` (27 MHz), at `least` kilobits a second or what
    /// there is room for when that is more.
    fn comes(&self, from: u64, until: u64, buffer: Buffer, least: u32) -> f64 {
        let mut bytes = 0.0;
        let mut at = from;
        while at < until {
            // Up to where a sound ends.
            let ends = self.sounds.iter().map(|(end, _)| end.saturating_add(1));
            let next = ends.filter(|end| *end > at).min().unwrap_or(until);
            let next = next.min(until);
            let packet = self.fastest(at).max(buffer.leak()).max(1);
            let room = TS_PAYLOAD as f64 / packet as f64;
            let least = f64::from(least) / 8.0 / 27_000.0;
            bytes += next.saturating_sub(at) as f64 * room.max(least);
            at = next;
        }
        bytes
    }

    /// The pictures of `pictures` (in the order they are decoded in) that cannot be in a player's `buffer` when they are
    /// decoded, however early the ones before are sent, if `least` kilobits a second come, or what there is room for when
    /// that is more: each as the stretch of pictures from the last one with the buffer full before it to the late one.
    /// After each the buffer is counted from full again.
    pub fn late<'a>(
        &'a self,
        pictures: impl IntoIterator<Item = Picture> + 'a,
        buffer: Buffer,
        least: u32,
    ) -> impl Iterator<Item = RangeInclusive<usize>> + 'a {
        let size = buffer.bytes() as f64;
        // (A clip begins with the buffer full: it starts as early as it has to.)
        let (mut held, mut full, mut before) = (size, 0, None::<u64>);
        pictures
            .into_iter()
            .enumerate()
            .filter_map(move |(index, picture)| {
                let time = picture.decoded.saturating_mul(TICKS);
                if let Some(before) = before {
                    held = (held + self.comes(before, time, buffer, least)).min(size);
                }
                before = Some(time.max(before.unwrap_or(0)));
                if held >= size {
                    full = index;
                }
                // (Nothing sent for a picture that is not there.)
                if picture.bytes > 0 {
                    let bytes = usize::try_from(picture.bytes).unwrap_or(usize::MAX);
                    held -= (unit_packets(StreamKind::H264Video, bytes) * TS_PAYLOAD) as f64;
                }
                if held >= 0.0 {
                    return None;
                }
                held = size;
                Some(full..=index)
            })
    }

    /// Which clip takes the most above what there is room for in the stretch `late` of `pictures` ([`Self::late`]), `clip`
    /// telling each picture's: its own late picture may only be the one that comes after too many of another's.
    #[must_use]
    pub fn most_over(
        &self,
        pictures: &[Picture],
        late: &RangeInclusive<usize>,
        clip: impl Fn(usize) -> Option<usize>,
    ) -> Option<usize> {
        let mut over: Vec<(usize, f64)> = Vec::new();
        let mut before = None;
        for at in late.clone() {
            let (picture, clip) = (pictures.get(at)?, clip(at)?);
            let time = picture.decoded.saturating_mul(TICKS);
            let comes = before.map_or(0.0, |before| self.comes(before, time, Buffer::H264, 0));
            before = Some(time);
            let more = picture.bytes as f64 - comes;
            match over.last_mut().filter(|(other, _)| *other == clip) {
                Some((_, over)) => *over += more,
                None => over.push((clip, more)),
            }
        }
        let most = over
            .iter()
            .max_by(|(_, one), (_, other)| one.total_cmp(other))?;
        Some(most.0)
    }

    /// The least rate (kilobits a second) at which none of `pictures` that `counts` is late any more ([`Self::late`]).
    pub fn needed(
        &self,
        pictures: &[Picture],
        buffer: Buffer,
        counts: impl Fn(usize) -> bool,
    ) -> u32 {
        let late = |kbps: u32| {
            self.late(pictures.iter().copied(), buffer, kbps)
                .any(|stretch| counts(*stretch.end()))
        };
        let (mut slow, mut fast) = (0, MOST_KBPS);
        while fast - slow > 1 {
            let kbps = slow + (fast - slow) / 2;
            if late(kbps) {
                slow = kbps;
            } else {
                fast = kbps;
            }
        }
        fast
    }
}

/// The fastest that [`Room::needed`] looks for, kilobits a second: more than twice what a Blu-ray's stream carries.
const MOST_KBPS: u32 = 100_000;
