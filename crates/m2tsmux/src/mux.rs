//! BDAV m2ts multiplexer.

use crate::packet::{Packetizer, TS_SIZE, null_packet, pcr_packet, pes_packet, source_packet};
use crate::psi::{PmtStream, pat_section, pmt_section};
use crate::{
    ALIGNED_UNIT_PACKETS, EpEntry, EsInput, M2tsError, M2tsLayout, MuxConfig, PCR_PID, PMT_PID,
    StreamKind, UnitData,
};

use std::collections::VecDeque;
use std::io::Write;

const PSI_INTERVAL: u64 = 2_700_000;
const PCR_INTERVAL: u64 = 1_080_000;
const VIDEO_WINDOW: u64 = 13_500_000;
const AUDIO_WINDOW: u64 = 6_750_000;
const GRAPHICS_WINDOW: u64 = 27_000_000;
const TICKS_PER_90KHZ: u64 = 300;
const PACKET_TIME_NUMERATOR: u64 = 192 * 8 * 27_000_000;

/// One scheduled PES packet: built from its unit when it is written, so a clip's units need not all be in memory.
struct PesItem {
    /// Its unit in the stream.
    unit: usize,
    /// The PES packet's size in bytes.
    pes_len: usize,
    pts: u64,
    /// Its decoding time (27 MHz): a packet sent later is late.
    deadline: u64,
    /// When it must start to be sent (27 MHz), the order the streams are served in: its decoding time, or earlier
    /// for video that a burst ahead of it needs sent early.
    send_by: u64,
    earliest: u64,
    random_access: bool,
}

/// The most of the mux rate video is planned at when it is sent ahead of a burst (the rest is left to audio, graphics
/// and PSI). At 48 Mbit/s, 36: above what a Blu-ray's video mostly takes, so the decoder's buffer holds no more than
/// the encoder's VBV model let it. With much sound it is what that leaves (M6.857, [`video_packet_times`]), and so it is
/// for video that takes more than this for long ([`LONGEST_LEAD`]).
const VIDEO_SHARE_NUMERATOR: u64 = 3;
const VIDEO_SHARE_DENOMINATOR: u64 = 4;
/// The part of the mux rate that the tables and the clock take at most: one in this many.
const CONTROL_SHARE: u64 = 200;
/// The least of the mux rate video is planned at: one part in this many.
const LEAST_VIDEO_SHARE: u64 = 8;

/// The longest (27 MHz; 1.5 s) that video planned at the usual share is sent before its time (M6.908). An encoder's
/// buffer (48 Mbit) takes 1.3 s at 36 Mbit/s; what is longer is video that goes on above that rate, each second of which
/// made it earlier still: 20 s before its time in two minutes of 40 Mbit/s, which no player has room for.
const LONGEST_LEAD: u64 = 40_500_000;

/// Transport stream payload bytes per packet.
const TS_PAYLOAD: u64 = 184;

/// How long before its decoding time (27 MHz) a PES packet is to be in when a picture is interrupted for it: 10 ms.
const IN_TIME: u64 = 270_000;

/// Clock and packetizer state for one multiplexing run.
struct Scheduler<'a> {
    t: u64,
    spn: u32,
    packet_time: u64,
    late: u32,
    next_psi_time: u64,
    next_pcr_time: u64,
    pat: Packetizer,
    pmt: Packetizer,
    pmt_section: Vec<u8>,
    streams: Vec<Packetizer>,
    out: &'a mut dyn Write,
}

impl<'a> Scheduler<'a> {
    /// Write one source packet at the current clock and advance the clock.
    fn write_source(&mut self, ts: &[u8; TS_SIZE]) -> Result<(), M2tsError> {
        let source = source_packet(self.t, ts);

        self.out
            .write_all(&source)
            .map_err(|error| M2tsError(format!("write failed: {error}")))?;

        self.t = self
            .t
            .checked_add(self.packet_time)
            .ok_or_else(|| M2tsError("clock overflow".to_string()))?;

        self.spn = self
            .spn
            .checked_add(1)
            .ok_or_else(|| M2tsError("source packet count overflow".to_string()))?;

        Ok(())
    }

    /// Write PAT packets.
    fn write_pat(&mut self) -> Result<(), M2tsError> {
        let section = pat_section(1, PMT_PID);
        let packets = self.pat.section_packets(&section);

        for packet in packets {
            self.write_source(&packet)?;
        }

        Ok(())
    }

    /// Write PMT packets.
    fn write_pmt(&mut self) -> Result<(), M2tsError> {
        let packets = self.pmt.section_packets(&self.pmt_section);

        for packet in packets {
            self.write_source(&packet)?;
        }

        Ok(())
    }

    /// Write one PAT/PMT pair and schedule the next pair.
    fn write_pat_pmt(&mut self) -> Result<(), M2tsError> {
        self.write_pat()?;
        self.write_pmt()?;

        self.next_psi_time = self
            .t
            .checked_add(PSI_INTERVAL)
            .ok_or_else(|| M2tsError("PSI schedule overflow".to_string()))?;

        Ok(())
    }

    /// Write one PCR packet and schedule the next PCR.
    fn write_pcr(&mut self) -> Result<(), M2tsError> {
        let pcr_time = self.t;
        let packet = pcr_packet(PCR_PID, pcr_time);

        self.write_source(&packet)?;

        self.next_pcr_time = pcr_time
            .checked_add(PCR_INTERVAL)
            .ok_or_else(|| M2tsError("PCR schedule overflow".to_string()))?;

        Ok(())
    }

    /// Write PSI and PCR packets if their intervals have elapsed.
    fn write_due_control(&mut self) -> Result<(), M2tsError> {
        if self.t >= self.next_psi_time {
            self.write_pat_pmt()?;
        }

        if self.t >= self.next_pcr_time {
            self.write_pcr()?;
        }

        Ok(())
    }
}

/// Multiplex elementary streams into a BDAV m2ts clip.
pub fn mux_m2ts(
    streams: &[EsInput],
    config: &MuxConfig,
    out: &mut dyn std::io::Write,
) -> Result<M2tsLayout, M2tsError> {
    mux_m2ts_with(streams, &[], config, out)
}

/// [`mux_m2ts`], the units of a stream with a reader in `readers` (one entry per stream, `None` or missing for one
/// whose units hold their data) read from it as they are written: a long HD title's video is then never in memory
/// at once.
pub fn mux_m2ts_with(
    streams: &[EsInput],
    readers: &[Option<&dyn UnitData>],
    config: &MuxConfig,
    out: &mut dyn std::io::Write,
) -> Result<M2tsLayout, M2tsError> {
    mux_m2ts_stoppable(streams, readers, config, || false, out)
}

/// The message of the error [`mux_m2ts_stoppable`] ends with when `stop` asks it to.
pub const STOPPED: &str = "multiplexing stopped";

/// [`mux_m2ts_with`] that asks `stop` before each unit it writes (a build's Stop): `true` ends the multiplexing
/// with [`STOPPED`] (M6.340).
pub fn mux_m2ts_stoppable(
    streams: &[EsInput],
    readers: &[Option<&dyn UnitData>],
    config: &MuxConfig,
    stop: fn() -> bool,
    out: &mut dyn std::io::Write,
) -> Result<M2tsLayout, M2tsError> {
    validate(streams, config)?;
    let reader = |stream: usize| readers.get(stream).copied().flatten();

    let packet_time = packet_time(config.mux_rate)?;
    let pmt_section = build_pmt_section(streams)?;
    let (queues, start) = build_queues(streams, readers, packet_time)?;
    let start = start.unwrap_or(0);

    let (first_video_index, first_video_pid) = first_video(streams);
    let stream_packetizers = streams
        .iter()
        .map(|stream| Packetizer::new(stream.pid))
        .collect();

    let mut scheduler = Scheduler {
        t: start,
        spn: 0,
        packet_time,
        late: 0,
        next_psi_time: start,
        next_pcr_time: start,
        pat: Packetizer::new(0),
        pmt: Packetizer::new(PMT_PID),
        pmt_section,
        streams: stream_packetizers,
        out,
    };

    // PAT / PMT / PCR are written when due, and always right before a random access video unit, so the clip starts with
    // a PAT and every EP-map entry points at a PAT that is followed by everything a decoder needs.
    let mut queues = queues;
    let mut ep_map = Vec::new();
    // M10.28, as Encore multiplexes a menu: no graphics before the first video picture, so the clip's first EP-map
    // entry (where a player starts) comes before its interactive graphics; those due before the picture is in
    // follow its first packet.
    let graphics: Vec<bool> = streams
        .iter()
        .map(|stream| matches!(stream.kind, StreamKind::Pgs | StreamKind::Igs))
        .collect();
    // (A video stream without units has nothing to wait for.)
    let mut video_begun = first_video_index
        .and_then(|index| queues.get(index))
        .is_none_or(VecDeque::is_empty);

    while let Some(stream_index) = next_stream(&queues, &graphics, video_begun) {
        if stop() {
            return Err(M2tsError(STOPPED.to_string()));
        }
        let queue = queues
            .get_mut(stream_index)
            .ok_or_else(|| M2tsError("missing stream queue".to_string()))?;

        let item = queue
            .pop_front()
            .ok_or_else(|| M2tsError("missing scheduled PES packet".to_string()))?;

        let record_ep = first_video_index == Some(stream_index) && item.random_access;

        let pes = build_pes(streams, stream_index, item.unit, reader(stream_index))?;
        let packets = scheduler
            .streams
            .get_mut(stream_index)
            .ok_or_else(|| M2tsError("missing stream packetizer".to_string()))?
            .pes_packets(&pes);

        if !video_begun && first_video_index == Some(stream_index) {
            video_begun = true;
            let mut packets = packets.into_iter();
            let head: Vec<_> = packets.next().into_iter().collect();
            write_pes_item(&mut scheduler, &item, head, record_ep, &mut ep_map)?;
            // The graphics due before this picture is in.
            while let Some(index) = next_stream(&queues, &graphics, true)
                .filter(|index| graphics.get(*index).copied().unwrap_or(false))
                .filter(|index| {
                    queues
                        .get(*index)
                        .and_then(VecDeque::front)
                        .is_some_and(|due| due.send_by <= item.deadline)
                })
            {
                let due = queues
                    .get_mut(index)
                    .and_then(VecDeque::pop_front)
                    .ok_or_else(|| M2tsError("missing scheduled PES packet".to_string()))?;
                let pes = build_pes(streams, index, due.unit, reader(index))?;
                let due_packets = scheduler
                    .streams
                    .get_mut(index)
                    .ok_or_else(|| M2tsError("missing stream packetizer".to_string()))?
                    .pes_packets(&pes);
                write_pes_item(&mut scheduler, &due, due_packets, false, &mut ep_map)?;
            }
            write_pes_item(&mut scheduler, &item, packets.collect(), false, &mut ep_map)?;
            continue;
        }

        // M6.876: a picture of a megabyte or more (a still's, after a second of nothing to code) takes longer than sound
        // can be sent ahead, so what would be late behind it goes between its packets.
        if streams
            .get(stream_index)
            .is_some_and(|stream| stream.kind.is_video())
        {
            let mut rest = VecDeque::from(packets);
            let mut record = record_ep;
            while !rest.is_empty() {
                let from = scheduler.t.max(item.earliest);
                let end = from.saturating_add(sending(rest.len(), packet_time));
                let Some((index, at)) = next_late(&queues, stream_index, end, packet_time) else {
                    break;
                };
                // The picture's packets until then.
                while scheduler.t < at {
                    let Some(packet) = rest.pop_front() else {
                        break;
                    };
                    write_pes_item(&mut scheduler, &item, vec![packet], record, &mut ep_map)?;
                    record = false;
                }
                if rest.is_empty() {
                    break;
                }
                let due = queues
                    .get_mut(index)
                    .and_then(VecDeque::pop_front)
                    .ok_or_else(|| M2tsError("missing scheduled PES packet".to_string()))?;
                let pes = build_pes(streams, index, due.unit, reader(index))?;
                let packets = scheduler
                    .streams
                    .get_mut(index)
                    .ok_or_else(|| M2tsError("missing stream packetizer".to_string()))?
                    .pes_packets(&pes);
                write_pes_item(&mut scheduler, &due, packets, false, &mut ep_map)?;
            }
            write_pes_item(&mut scheduler, &item, rest.into(), record, &mut ep_map)?;
            continue;
        }

        write_pes_item(&mut scheduler, &item, packets, record_ep, &mut ep_map)?;
    }

    while !scheduler.spn.is_multiple_of(ALIGNED_UNIT_PACKETS) {
        let packet = null_packet();
        scheduler.write_source(&packet)?;
    }

    Ok(M2tsLayout {
        source_packets: scheduler.spn,
        ep_map,
        ep_pid: first_video_pid,
        late_packets: scheduler.late,
    })
}

/// Validate multiplexer inputs.
fn validate(streams: &[EsInput], config: &MuxConfig) -> Result<(), M2tsError> {
    if streams.is_empty() {
        return Err(M2tsError("at least one stream is required".to_string()));
    }

    if config.mux_rate < 1_000_000 {
        return Err(M2tsError("mux_rate must be at least 1_000_000".to_string()));
    }

    let mut seen = Vec::new();

    for stream in streams {
        if stream.pid == 0
            || stream.pid == PMT_PID
            || stream.pid == PCR_PID
            || stream.pid == 0x1FFF
            || stream.pid > 0x1FFF
        {
            return Err(M2tsError(format!("invalid PID: {:#05x}", stream.pid)));
        }

        if seen.contains(&stream.pid) {
            return Err(M2tsError(format!("duplicate PID: {:#05x}", stream.pid)));
        }

        seen.push(stream.pid);
    }

    Ok(())
}

/// Compute the source packet duration in 27 MHz ticks.
fn packet_time(mux_rate: u32) -> Result<u64, M2tsError> {
    let rate = u64::from(mux_rate);

    PACKET_TIME_NUMERATOR
        .checked_add(rate - 1)
        .ok_or_else(|| M2tsError("mux rate overflow".to_string()))?
        .checked_div(rate)
        .ok_or_else(|| M2tsError("mux rate must be non-zero".to_string()))
}

/// Build the PMT section bytes.
fn build_pmt_section(streams: &[EsInput]) -> Result<Vec<u8>, M2tsError> {
    let pmt_streams: Vec<PmtStream> = streams
        .iter()
        .map(|stream| PmtStream {
            stream_type: stream.kind.stream_type(),
            pid: stream.pid,
        })
        .collect();

    pmt_section(1, PCR_PID, &pmt_streams)
}

/// One unit's PES packet, its data from `reader` when the stream has one.
fn build_pes(
    streams: &[EsInput],
    stream: usize,
    unit: usize,
    reader: Option<&dyn UnitData>,
) -> Result<Vec<u8>, M2tsError> {
    let input = streams
        .get(stream)
        .ok_or_else(|| M2tsError("missing stream".to_string()))?;
    let es = input
        .units
        .get(unit)
        .ok_or_else(|| M2tsError("missing unit".to_string()))?;
    let read;
    let payload: &[u8] = match reader {
        Some(reader) => {
            read = reader
                .read(unit)
                .map_err(|error| M2tsError(format!("reading unit {unit}: {error}")))?;
            &read
        }
        None => &es.data,
    };
    pes_packet(
        input.kind.stream_id(),
        es.pts,
        Some(es.dts),
        payload,
        !input.kind.is_video(),
    )
}

/// Build per-stream PES queues and the initial clock (`packet_time`: one source packet at the mux rate, 27 MHz).
fn build_queues(
    streams: &[EsInput],
    readers: &[Option<&dyn UnitData>],
    packet_time: u64,
) -> Result<(Vec<VecDeque<PesItem>>, Option<u64>), M2tsError> {
    let mut queues = Vec::with_capacity(streams.len());

    for (index, stream) in streams.iter().enumerate() {
        let mut queue = VecDeque::new();
        let reader = readers.get(index).copied().flatten();

        for (number, unit) in stream.units.iter().enumerate() {
            let bounded = !stream.kind.is_video();
            // The PES header (made with no payload) and the payload, which is read only when it is written.
            let header = pes_packet(
                stream.kind.stream_id(),
                unit.pts,
                Some(unit.dts),
                &[],
                bounded,
            )?;
            let payload = match reader {
                Some(reader) => reader.len(number),
                None => unit.data.len(),
            };
            if bounded && header.len() + payload > usize::from(u16::MAX) + 6 {
                return Err(M2tsError(format!(
                    "PES packet too large: {}",
                    header.len() + payload
                )));
            }

            let deadline = unit
                .dts
                .checked_mul(TICKS_PER_90KHZ)
                .ok_or_else(|| M2tsError("deadline overflow".to_string()))?;

            queue.push_back(PesItem {
                unit: number,
                pes_len: header.len() + payload,
                pts: unit.pts,
                deadline,
                send_by: deadline,
                earliest: 0,
                random_access: unit.random_access,
            });
        }

        queues.push(queue);
    }

    let (usual, fastest) = video_packet_times(streams, &queues, packet_time);
    for (stream, queue) in streams.iter().zip(&mut queues) {
        if stream.kind.is_video() {
            plan_video_ahead(queue, usual);
            let lead = |item: &PesItem| item.deadline.saturating_sub(item.send_by);
            if queue.iter().map(lead).max() > Some(LONGEST_LEAD) {
                plan_video_ahead(queue, fastest);
            }
        }
        for item in queue.iter_mut() {
            item.earliest = item.send_by.saturating_sub(window_ticks(stream.kind));
        }
    }

    let start = queues
        .iter()
        .filter_map(|queue| queue.iter().map(|item| item.earliest).min())
        .min();
    Ok((queues, start))
}

/// How long a video packet takes when video is planned ahead (27 MHz; `packet_time`: one at the mux rate): at
/// [`VIDEO_SHARE_NUMERATOR`] of the mux rate, or at what the sound of `streams` leaves when that is less (M6.857: six
/// channels of 24-bit 96 kHz LPCM leave 32 Mbit/s of 48); and at what the sound leaves, whatever it is (M6.908).
fn video_packet_times(
    streams: &[EsInput],
    queues: &[VecDeque<PesItem>],
    packet_time: u64,
) -> (u64, u64) {
    let usual = packet_time.saturating_mul(VIDEO_SHARE_DENOMINATOR) / VIDEO_SHARE_NUMERATOR.max(1);
    let is_sound =
        |kind: StreamKind| matches!(kind, StreamKind::Lpcm | StreamKind::Ac3 | StreamKind::Dts);
    // The packets a tick of each sound, over the time from its first unit to its last, as parts in a thousand of the
    // mux rate.
    let mut sound = 0_u64;
    for (_, queue) in streams
        .iter()
        .zip(queues)
        .filter(|(stream, _)| is_sound(stream.kind))
    {
        let (Some(first), Some(last)) = (queue.front(), queue.back()) else {
            continue;
        };
        let span = last.deadline.saturating_sub(first.deadline);
        if span == 0 {
            continue;
        }
        let packets: u64 = queue
            .iter()
            .skip(1)
            .map(|item| packets_of(item.pes_len))
            .sum();
        let busy = u128::from(packets) * u128::from(packet_time) * 1_000;
        let share = busy.div_ceil(u128::from(span));
        sound = sound.saturating_add(u64::try_from(share).unwrap_or(u64::MAX));
    }
    let left = 1_000_u64
        .saturating_sub(1_000 / CONTROL_SHARE)
        .saturating_sub(sound)
        .max(1_000 / LEAST_VIDEO_SHARE);
    let fastest = packet_time.saturating_mul(1_000) / left;
    (usual.max(fastest), fastest)
}

/// The transport packets a PES packet of `length` bytes takes.
fn packets_of(length: usize) -> u64 {
    u64::try_from(length)
        .unwrap_or(u64::MAX)
        .div_ceil(TS_PAYLOAD)
}

/// Moves each video PES's `send_by` early enough that, sent one after another with `video_packet_time` a packet, every
/// one is in by its decoding time: walking back from the last, a PES must start a send time before the earlier of its
/// own deadline and the start of the next. A burst of large pictures (which an H.264 encoder's VBV buffer allows) is so
/// sent ahead of time instead of arriving late.
fn plan_video_ahead(queue: &mut VecDeque<PesItem>, video_packet_time: u64) {
    let mut next_start = u64::MAX;
    for item in queue.iter_mut().rev() {
        let send_time = packets_of(item.pes_len).saturating_mul(video_packet_time);
        let finish_by = item.deadline.min(next_start);
        item.send_by = finish_by.saturating_sub(send_time);
        next_start = item.send_by;
    }
}

/// Return the scheduling window for one stream kind.
fn window_ticks(kind: StreamKind) -> u64 {
    match kind {
        StreamKind::Mpeg2Video | StreamKind::H264Video => VIDEO_WINDOW,
        StreamKind::Lpcm | StreamKind::Ac3 | StreamKind::Dts => AUDIO_WINDOW,
        StreamKind::Pgs | StreamKind::Igs => GRAPHICS_WINDOW,
    }
}

/// Return the first video stream index and PID.
fn first_video(streams: &[EsInput]) -> (Option<usize>, u16) {
    for (index, stream) in streams.iter().enumerate() {
        if stream.kind.is_video() {
            return (Some(index), stream.pid);
        }
    }

    (None, 0)
}

/// Return the stream index whose next PES must be sent first; a graphics stream's (`graphics` by stream) only once
/// `video_begun`.
fn next_stream(
    queues: &[VecDeque<PesItem>],
    graphics: &[bool],
    video_begun: bool,
) -> Option<usize> {
    let mut best: Option<(usize, u64)> = None;

    for (index, queue) in queues.iter().enumerate() {
        if !video_begun && graphics.get(index).copied().unwrap_or(false) {
            continue;
        }
        if let Some(item) = queue.front() {
            match best {
                None => best = Some((index, item.send_by)),
                Some((_, best_send_by)) => {
                    if item.send_by < best_send_by {
                        best = Some((index, item.send_by));
                    }
                }
            }
        }
    }

    best.map(|(index, _)| index)
}

/// How long `packets` transport packets take.
fn sending(packets: usize, packet_time: u64) -> u64 {
    u64::try_from(packets)
        .unwrap_or(u64::MAX)
        .saturating_mul(packet_time)
}

/// The stream other than `video` whose next PES packet would be late if it waited until `end`, where the picture being
/// sent ends, and from when it may be sent (the first of them, when there are several).
fn next_late(
    queues: &[VecDeque<PesItem>],
    video: usize,
    end: u64,
    packet_time: u64,
) -> Option<(usize, u64)> {
    queues
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != video)
        .filter_map(|(index, queue)| Some((index, queue.front()?)))
        .filter(|(_, item)| {
            let packets = item.pes_len.div_ceil(184);
            end.saturating_add(sending(packets, packet_time))
                .saturating_add(IN_TIME)
                > item.deadline
        })
        .min_by_key(|(_, item)| item.earliest)
        .map(|(index, item)| (index, item.earliest))
}

/// Write one PES item as transport packets.
fn write_pes_item(
    scheduler: &mut Scheduler<'_>,
    item: &PesItem,
    packets: Vec<[u8; TS_SIZE]>,
    record_ep: bool,
    ep_map: &mut Vec<EpEntry>,
) -> Result<(), M2tsError> {
    let mut first = true;

    for ts in packets {
        if first && scheduler.t < item.earliest {
            scheduler.t = item.earliest;
        }

        if first && record_ep {
            ep_map.push(EpEntry {
                pts: item.pts,
                spn: scheduler.spn,
            });
            scheduler.write_pat_pmt()?;
            scheduler.write_pcr()?;
        }

        scheduler.write_due_control()?;

        if scheduler.t > item.deadline {
            scheduler.late = scheduler
                .late
                .checked_add(1)
                .ok_or_else(|| M2tsError("late packet count overflow".to_string()))?;
        }

        scheduler.write_source(&ts)?;
        first = false;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{STOPPED, mux_m2ts, mux_m2ts_stoppable};
    use crate::{
        AUDIO_PID, EsInput, EsUnit, IG_PID, M2tsError, MuxConfig, PCR_PID, PMT_PID,
        SOURCE_PACKET_SIZE, StreamKind, VIDEO_PID,
    };

    use std::collections::{HashMap, HashSet};

    /// M6.340: a stop asked for ends the multiplexing before the next unit.
    #[test]
    fn a_stop_ends_the_multiplexing() {
        let units: Vec<EsUnit> = (0..10)
            .map(|index| EsUnit {
                pts: 45_000 + 3_003 * index,
                dts: 45_000 + 3_003 * index,
                data: vec![0_u8; 100],
                random_access: index == 0,
            })
            .collect();
        let streams = vec![EsInput {
            pid: VIDEO_PID,
            kind: StreamKind::Mpeg2Video,
            units,
        }];
        let mut out = Vec::new();
        let stopped = mux_m2ts_stoppable(&streams, &[], &MuxConfig::default(), || true, &mut out);
        assert_eq!(stopped, Err(M2tsError(STOPPED.to_string())));
        assert!(out.is_empty());
        let going = mux_m2ts_stoppable(
            &streams,
            &[],
            &MuxConfig::default(),
            || false,
            &mut Vec::new(),
        );
        assert!(going.is_ok());
    }

    /// M10.28, as Encore multiplexes a menu: a menu's interactive graphics, decoded before its still picture,
    /// come right after the picture's first packet (the clip's first EP-map entry is before them), and nothing is
    /// late. A video stream without units does not hold the graphics back.
    #[test]
    fn graphics_follow_the_first_pictures_first_packet() -> Result<(), M2tsError> {
        let video = EsInput {
            pid: VIDEO_PID,
            kind: StreamKind::Mpeg2Video,
            units: vec![EsUnit {
                pts: 27_000,
                dts: 27_000,
                data: vec![0_u8; 40_000],
                random_access: true,
            }],
        };
        let graphics = EsInput {
            pid: IG_PID,
            kind: StreamKind::Igs,
            units: (0..3)
                .map(|index| EsUnit {
                    pts: 27_000,
                    dts: 15_000 + index,
                    data: vec![0_u8; 3_000],
                    random_access: true,
                })
                .collect(),
        };
        let mut out = Vec::new();
        let layout = mux_m2ts(&[video, graphics.clone()], &MuxConfig::default(), &mut out)?;
        assert_eq!(layout.late_packets, 0);
        let pids: Vec<u16> = out
            .as_chunks::<SOURCE_PACKET_SIZE>()
            .0
            .iter()
            .map(|chunk| (u16::from(chunk[5] & 0x1F) << 8) | u16::from(chunk[6]))
            .collect();
        let first_video = pids.iter().position(|pid| *pid == VIDEO_PID);
        let first_graphics = pids.iter().position(|pid| *pid == IG_PID);
        assert!(first_video < first_graphics, "{pids:?}");
        let ep = layout.ep_map.first().map(|entry| entry.spn);
        assert!(ep.is_some_and(|spn| first_graphics.is_some_and(|at| (spn as usize) < at)));
        // The graphics before the rest of the picture.
        let last_graphics = pids.iter().rposition(|pid| *pid == IG_PID);
        let last_video = pids.iter().rposition(|pid| *pid == VIDEO_PID);
        assert!(last_graphics < last_video);
        // No video units: the graphics go all the same.
        let empty = EsInput {
            pid: VIDEO_PID,
            kind: StreamKind::Mpeg2Video,
            units: Vec::new(),
        };
        let mut out = Vec::new();
        let _ = mux_m2ts(&[empty, graphics], &MuxConfig::default(), &mut out)?;
        assert!(
            out.as_chunks::<SOURCE_PACKET_SIZE>()
                .0
                .iter()
                .any(|chunk| ((u16::from(chunk[5] & 0x1F) << 8) | u16::from(chunk[6])) == IG_PID)
        );
        Ok(())
    }

    #[test]
    fn mux_basic_clip() -> Result<(), M2tsError> {
        let video_units: Vec<EsUnit> = (0..30)
            .map(|index| {
                let dts = 45_000 + 3_003 * index;

                EsUnit {
                    pts: dts,
                    dts,
                    data: vec![0_u8; 1_000],
                    random_access: index % 15 == 0,
                }
            })
            .collect();

        let audio_units: Vec<EsUnit> = (0..30)
            .map(|index| {
                let pts = 45_000 + 450 * index;

                EsUnit {
                    pts,
                    dts: pts,
                    data: vec![0_u8; 964],
                    random_access: true,
                }
            })
            .collect();

        let streams = vec![
            EsInput {
                pid: VIDEO_PID,
                kind: StreamKind::Mpeg2Video,
                units: video_units,
            },
            EsInput {
                pid: AUDIO_PID,
                kind: StreamKind::Lpcm,
                units: audio_units,
            },
        ];

        let config = MuxConfig::default();
        let mut out = Vec::new();

        let layout = mux_m2ts(&streams, &config, &mut out)?;

        assert_eq!(out.len() % 6_144, 0);
        assert_eq!(
            usize::try_from(layout.source_packets).unwrap_or(0) * SOURCE_PACKET_SIZE,
            out.len()
        );
        assert_eq!(layout.late_packets, 0);
        assert_eq!(layout.ep_map.len(), 2);
        assert_eq!(layout.ep_pid, VIDEO_PID);

        let mut pids = HashSet::new();

        for (spn, chunk) in out.as_chunks::<SOURCE_PACKET_SIZE>().0.iter().enumerate() {
            assert_eq!(chunk[4], 0x47);

            let pid = (u16::from(chunk[5] & 0x1F) << 8) | u16::from(chunk[6]);
            pids.insert(pid);

            if spn == 0 {
                assert_eq!(pid, 0);
                assert_ne!(chunk[5] & 0x40, 0);
            }

            if spn == 1 {
                assert_eq!(pid, PMT_PID);
            }
        }

        assert!(pids.contains(&VIDEO_PID));
        assert!(pids.contains(&AUDIO_PID));
        assert!(pids.contains(&PCR_PID));

        for entry in &layout.ep_map {
            let spn = usize::try_from(entry.spn).unwrap_or(0);
            let offset = spn * SOURCE_PACKET_SIZE;
            let chunk = out
                .get(offset..offset + SOURCE_PACKET_SIZE)
                .ok_or_else(|| M2tsError("EP SPN out of range".to_string()))?;

            // Every entry point starts with a PAT (PID 0, PUSI) written right before the I picture.
            let pid = (u16::from(chunk[5] & 0x1F) << 8) | u16::from(chunk[6]);
            assert_eq!(pid, 0);
            assert_ne!(chunk[5] & 0x40, 0);
        }
        assert_eq!(layout.ep_map.first().map(|entry| entry.spn), Some(0));

        let mut last_cc: HashMap<u16, u8> = HashMap::new();

        for chunk in out.as_chunks::<SOURCE_PACKET_SIZE>().0 {
            let pid = (u16::from(chunk[5] & 0x1F) << 8) | u16::from(chunk[6]);

            if pid == 0x1FFF || pid == PCR_PID {
                continue;
            }

            let afc = (chunk[7] >> 4) & 0x03;

            if afc == 0b01 || afc == 0b11 {
                let cc = chunk[7] & 0x0F;

                if let Some(previous) = last_cc.get(&pid) {
                    assert_eq!(cc, (previous + 1) & 0x0F);
                }

                last_cc.insert(pid, cc);
            }
        }

        Ok(())
    }

    /// A burst of large pictures (an H.264 encoder's VBV buffer allows one: 48 Mbit drawn down at once) is sent ahead
    /// of time, so nothing is late although no half-second window could carry it at 48 Mbit/s.
    #[test]
    fn a_video_burst_is_sent_ahead_and_nothing_is_late() -> Result<(), M2tsError> {
        // One second at 23.976 with 24 Mbit/s on average, then twelve pictures of 500 kB (48 Mbit in half a second).
        let frame = 3_754_u64;
        let video_units: Vec<EsUnit> = (0..48_u64)
            .map(|index| {
                let dts = 90_000 + frame * index;
                let size = if (24..36).contains(&index) {
                    500_000
                } else {
                    125_000
                };
                EsUnit {
                    pts: dts + frame,
                    dts,
                    data: vec![0_u8; size],
                    random_access: index % 24 == 0,
                }
            })
            .collect();
        let audio_units: Vec<EsUnit> = (0..64_u64)
            .map(|index| {
                let pts = 90_000 + 2_880 * index;
                EsUnit {
                    pts,
                    dts: pts,
                    data: vec![0_u8; 640],
                    random_access: true,
                }
            })
            .collect();
        let streams = vec![
            EsInput {
                pid: VIDEO_PID,
                kind: StreamKind::H264Video,
                units: video_units,
            },
            EsInput {
                pid: AUDIO_PID,
                kind: StreamKind::Ac3,
                units: audio_units,
            },
        ];

        let mut out = Vec::new();
        let layout = mux_m2ts(&streams, &MuxConfig::default(), &mut out)?;
        assert_eq!(layout.late_packets, 0);
        assert_eq!(layout.ep_map.len(), 2);
        Ok(())
    }

    /// M6.908: two minutes at 40 Mbit/s, a Blu-ray's highest, beside stereo LPCM and a subtitle a second: video was
    /// planned at 36 Mbit/s whatever it took, so it began 19 seconds before its time, and earlier the longer the title
    /// was (a long film could not be multiplexed at all).
    #[test]
    fn video_at_the_highest_rate_is_not_sent_long_ahead() -> Result<(), M2tsError> {
        let unit = |pts: u64, size: usize, random_access: bool| EsUnit {
            pts,
            dts: pts,
            data: vec![0_u8; size],
            random_access,
        };
        let first = 54_000_000_u64;
        let streams = [
            EsInput {
                pid: VIDEO_PID,
                kind: StreamKind::H264Video,
                // 40 Mbit/s at 24 pictures a second, every 24th three times as large as the others.
                units: (0..2_880_u64)
                    .map(|index| {
                        let size = if index % 24 == 0 { 576_923 } else { 192_308 };
                        unit(first + 3_750 * index, size, index % 24 == 0)
                    })
                    .collect(),
            },
            EsInput {
                pid: AUDIO_PID,
                kind: StreamKind::Lpcm,
                units: (0..24_000_u64)
                    .map(|index| unit(first + 450 * index, 1_444, true))
                    .collect(),
            },
            EsInput {
                pid: crate::PG_PID,
                kind: StreamKind::Pgs,
                units: (0..120_u64)
                    .map(|index| unit(first + 90_000 * index, 20_000, true))
                    .collect(),
            },
        ];
        let mut out = Vec::new();
        let layout = mux_m2ts(&streams, &MuxConfig::default(), &mut out)?;
        assert_eq!(layout.late_packets, 0);
        // The first clock reference: how long before the first picture's time the clip begins.
        let packet = out
            .as_chunks::<SOURCE_PACKET_SIZE>()
            .0
            .iter()
            .find(|packet| u16::from_be_bytes([packet[5] & 0x1F, packet[6]]) == PCR_PID)
            .ok_or_else(|| M2tsError("no clock".to_string()))?;
        let clock = (u64::from(u32::from_be_bytes([
            packet[10], packet[11], packet[12], packet[13],
        ])) << 1)
            | u64::from(packet[14] >> 7);
        let lead = first - clock;
        assert!(lead < 2 * 90_000, "{} seconds", lead / 90_000);
        Ok(())
    }

    /// M6.876: a still's pictures of 1.7 MB a second (0.3 s at 48 Mbit/s, more than sound may be sent ahead) with two
    /// sounds and a subtitle: the sounds go between a picture's packets, so nothing is late, and every stream's bytes
    /// come out as they went in.
    #[test]
    fn sound_goes_between_the_packets_of_a_large_picture() -> Result<(), M2tsError> {
        let unit = |pts: u64, dts: u64, size: usize, fill: u8, key: bool| EsUnit {
            pts,
            dts,
            data: vec![fill; size],
            random_access: key,
        };
        let frame = 3_754_u64;
        let video = (0..72_u64)
            .map(|index| {
                let dts = 90_000 + frame * index;
                let size = if index % 24 == 0 { 1_730_000 } else { 200 };
                unit(dts + frame, dts, size, 1, index % 24 == 0)
            })
            .collect();
        let sound = |fill: u8| {
            (0..94_u64)
                .map(|index| 90_000 + 2_880 * index)
                .map(|pts| unit(pts, pts, 1_792, fill, true))
                .collect::<Vec<_>>()
        };
        let streams = vec![
            EsInput {
                pid: VIDEO_PID,
                kind: StreamKind::H264Video,
                units: video,
            },
            EsInput {
                pid: AUDIO_PID,
                kind: StreamKind::Ac3,
                units: sound(2),
            },
            EsInput {
                pid: AUDIO_PID + 1,
                kind: StreamKind::Ac3,
                units: sound(3),
            },
            EsInput {
                pid: 0x1200,
                kind: StreamKind::Pgs,
                units: vec![unit(180_000, 177_000, 30_000, 4, true)],
            },
        ];
        let mut out = Vec::new();
        let layout = mux_m2ts(&streams, &MuxConfig::default(), &mut out)?;
        assert_eq!(layout.late_packets, 0);
        assert_eq!(layout.ep_map.len(), 3);
        for stream in &streams {
            let mut sent = Vec::new();
            let mut counter = None;
            for packet in out.as_chunks::<SOURCE_PACKET_SIZE>().0 {
                let ts = &packet[4..];
                if u16::from(ts[1] & 0x1F) << 8 | u16::from(ts[2]) != stream.pid {
                    continue;
                }
                if let Some(before) = counter {
                    assert_eq!(ts[3] & 0x0F, (before + 1) & 0x0F, "continuity counter");
                }
                counter = Some(ts[3] & 0x0F);
                let head = if ts[3] & 0x20 == 0 {
                    4
                } else {
                    5 + usize::from(ts[4])
                };
                let payload = &ts[head..];
                // A PES header's own length is in its ninth byte.
                let skip = if ts[1] & 0x40 == 0 {
                    0
                } else {
                    9 + usize::from(payload[8])
                };
                sent.extend_from_slice(&payload[skip..]);
            }
            let given: Vec<u8> = stream
                .units
                .iter()
                .flat_map(|unit| unit.data.clone())
                .collect();
            assert!(sent == given, "stream {:#x}", stream.pid);
        }
        Ok(())
    }

    /// M6.857: beside much sound (six channels of 24-bit 96 kHz LPCM, 13.8 Mbit/s) video is sent ahead at the rate that
    /// leaves: ten seconds at 34 Mbit/s, more than goes through beside it, were planned as if 36 did and came late.
    #[test]
    fn video_is_sent_ahead_at_the_rate_the_sound_leaves() -> Result<(), M2tsError> {
        let unit = |dts: u64, pts: u64, size: usize, random_access: bool| EsUnit {
            pts,
            dts,
            data: vec![0_u8; size],
            random_access,
        };
        // Four seconds at 10 Mbit/s, then the ten, at 25 pictures a second.
        let video = (0..350_u64).map(|index| {
            let dts = 90_000 + 3_600 * index;
            let size = if index < 100 { 50_000 } else { 170_000 };
            unit(dts, dts + 3_600, size, index % 25 == 0)
        });
        // Units of 5 ms, with their header.
        let sound = (0..2_800_u64).map(|index| {
            let pts = 90_000 + 450 * index;
            unit(pts, pts, 8_644, true)
        });
        let streams = [
            EsInput {
                pid: VIDEO_PID,
                kind: StreamKind::H264Video,
                units: video.collect(),
            },
            EsInput {
                pid: AUDIO_PID,
                kind: StreamKind::Lpcm,
                units: sound.collect(),
            },
        ];
        let layout = mux_m2ts(&streams, &MuxConfig::default(), &mut std::io::sink())?;
        assert_eq!(layout.late_packets, 0);
        Ok(())
    }
}
