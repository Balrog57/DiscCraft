//! BDAV m2ts multiplexer.

use crate::buffer::Decoder;
use crate::packet::{Packetizer, TS_SIZE, null_packet, pcr_packet, pes_packet, source_packet};
use crate::psi::{PmtStream, pat_section, pmt_section};
use crate::room::Room;
use crate::{
    ALIGNED_UNIT_PACKETS, EpEntry, EsInput, M2tsError, M2tsLayout, MuxConfig, PCR_PID, PMT_PID,
    StreamKind, UnitData,
};

use std::borrow::Cow;
use std::collections::VecDeque;
use std::io::Write;

const PSI_INTERVAL: u64 = 2_700_000;
const PCR_INTERVAL: u64 = 1_080_000;
const VIDEO_WINDOW: u64 = 13_500_000;
const AUDIO_WINDOW: u64 = 6_750_000;
const GRAPHICS_WINDOW: u64 = 27_000_000;
const TICKS_PER_90KHZ: u64 = 300;
const PACKET_TIME_NUMERATOR: u64 = 192 * 8 * 27_000_000;
/// The packets of the tables in front of an entry point: the PAT, the PMT and the PCR.
const ENTRY_TABLES: u32 = 3;

/// One scheduled PES packet: built from its unit when it is written, so a clip's units need not all be in memory.
struct PesItem {
    /// Its unit in the stream.
    unit: usize,
    /// The PES packet's size in bytes.
    pes_len: usize,
    pts: u64,
    /// Its decoding time (27 MHz): a packet sent later is late.
    deadline: u64,
    /// When it must start to be sent (27 MHz), at `packet_time` a packet, to be in by its decoding time, or earlier
    /// for what comes after it. The streams are served in this order, packet by packet.
    send_by: u64,
    /// How long each of its packets takes when it is planned (27 MHz).
    packet_time: u64,
    earliest: u64,
    random_access: bool,
}

/// The longest (27 MHz; 1.5 s) that video planned at the usual share is sent before its time (M6.908). An encoder's
/// buffer (48 Mbit) takes 1.3 s at 36 Mbit/s; what is longer is video that goes on above that rate, each second of which
/// made it earlier still: 20 s before its time in two minutes of 40 Mbit/s, which no player has room for.
const LONGEST_LEAD: u64 = 40_500_000;

/// Transport stream payload bytes per packet.
const TS_PAYLOAD: u64 = 184;

/// How long before its decoding time (27 MHz) a PES packet of sound or graphics is to be in: 10 ms.
const IN_TIME: u64 = 270_000;

/// The packets that are left of a PES packet.
enum Packets {
    Made(std::vec::IntoIter<[u8; TS_SIZE]>),
    /// Only so many, of a clip that is not written ([`plan_m2ts`]).
    Counted(u64),
}

impl Packets {
    /// The next one is sent: its bytes, or (of a clip that is not written) any.
    fn next(&mut self) -> Option<[u8; TS_SIZE]> {
        match self {
            Self::Made(packets) => packets.next(),
            Self::Counted(left) => {
                *left = left.checked_sub(1)?;
                Some([0; TS_SIZE])
            }
        }
    }

    fn is_empty(&self) -> bool {
        match self {
            Self::Made(packets) => packets.len() == 0,
            Self::Counted(left) => *left == 0,
        }
    }
}

/// One stream on its way into the clip.
struct Lane {
    graphics: bool,
    queue: VecDeque<PesItem>,
    /// The packets that are left of the first PES packet in `queue`, once it has begun.
    packets: Packets,
    /// How many of them have been sent.
    sent: u64,
    /// What the decoder holds of it.
    decoder: Decoder,
}

impl Lane {
    /// From when the next packet may be sent (27 MHz), and when it must be at the latest. It comes no earlier than the
    /// decoder has room for it (M6.917, M6.918), unless it would be late then.
    fn next(&self) -> Option<(u64, u64)> {
        let item = self.queue.front()?;
        let sent = self.sent.saturating_mul(item.packet_time);
        let latest = item.send_by.saturating_add(sent);
        let room = self.decoder.room_at(item.deadline);
        Some((item.earliest.max(room).min(latest), latest))
    }
}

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
    /// `None`: the packets are only counted ([`plan_m2ts`]).
    out: Option<&'a mut dyn Write>,
}

impl<'a> Scheduler<'a> {
    /// Write one source packet at the current clock and advance the clock.
    fn write_source(&mut self, ts: &[u8; TS_SIZE]) -> Result<(), M2tsError> {
        if let Some(out) = &mut self.out {
            out.write_all(&source_packet(self.t, ts))
                .map_err(|error| M2tsError(format!("write failed: {error}")))?;
        }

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

    /// Goes on to `time`, when the next packet may be sent: the tables and the clock keep coming while nothing is
    /// (M6.916; ITU-T H.222.0 2.7.2: a clock reference at least every 100 ms).
    fn wait_until(&mut self, time: u64) -> Result<(), M2tsError> {
        loop {
            let due = self.next_psi_time.min(self.next_pcr_time);
            if due >= time {
                break;
            }
            self.t = self.t.max(due);
            self.write_due_control()?;
        }
        self.t = self.t.max(time);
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
    run(streams, readers, (config, stop), Some(out))
}

/// The layout that [`mux_m2ts_stoppable`] gives for the same clip, without writing it (M6.1052: what comes before a clip in
/// a disc image says where things are in it). Units are read only where their reader does not know how long they are
/// ([`UnitData::size`]).
pub fn plan_m2ts(
    streams: &[EsInput],
    readers: &[Option<&dyn UnitData>],
    config: &MuxConfig,
    stop: fn() -> bool,
) -> Result<M2tsLayout, M2tsError> {
    run(streams, readers, (config, stop), None)
}

/// Multiplexes `streams` to `out`, or (`None`) goes through it without.
fn run(
    streams: &[EsInput],
    readers: &[Option<&dyn UnitData>],
    (config, stop): (&MuxConfig, fn() -> bool),
    out: Option<&mut dyn Write>,
) -> Result<M2tsLayout, M2tsError> {
    validate(streams, config)?;
    let written = out.is_some();
    let reader = |stream: usize| readers.get(stream).copied().flatten();

    let packet_time = packet_time(config.mux_rate)?;
    let pmt_section = build_pmt_section(streams)?;
    let mut decoders = Vec::with_capacity(streams.len());
    for (index, stream) in streams.iter().enumerate() {
        let first = if stream.kind.is_video() && !stream.units.is_empty() {
            unit_data(streams, index, 0, reader(index))?
        } else {
            Cow::default()
        };
        decoders.push(Decoder::new(stream.kind, &first));
    }
    let leaks: Vec<u64> = decoders.iter().map(Decoder::leak).collect();
    let room = Room::of_streams(streams, readers, config);
    let (queues, start) = build_queues(streams, readers, &leaks, (packet_time, &room))?;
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

    // PAT / PMT / PCR are written when due, and always right before a random access video unit: the clip starts with a
    // PAT, and an EP-map entry names the first packet of its picture (M6.940) behind everything a demultiplexer needs.
    // They are in the aligned unit of that packet, which a player reads (and decrypts) as a whole.
    let mut lanes: Vec<Lane> = streams
        .iter()
        .zip(queues)
        .zip(decoders)
        .map(|((stream, queue), decoder)| Lane {
            graphics: stream.kind.is_graphics(),
            queue,
            packets: Packets::Counted(0),
            sent: 0,
            decoder,
        })
        .collect();
    let mut ep_map = Vec::new();
    let mut late_at = None;
    // M10.28, as Encore multiplexes a menu: no graphics before the first video picture, so the clip's first EP-map
    // entry (where a player starts) comes before its interactive graphics; those due before the picture is in
    // follow its first packet. (A video stream without units has nothing to wait for.)
    let mut video_begun = first_video_index
        .and_then(|index| lanes.get(index))
        .is_none_or(|lane| lane.queue.is_empty());

    // Packet by packet (M6.917), of the streams that may send now the one that must first: sound and graphics go
    // between the packets of a large picture (M6.876), and no stream more than its decoder has room for.
    while let Some(next) = next_lane(&lanes, video_begun, scheduler.t) {
        let index = match next {
            Next::Send(index) => index,
            Next::Wait(time) => {
                scheduler.wait_until(time)?;
                continue;
            }
        };
        let (Some(lane), Some(packetizer)) =
            (lanes.get_mut(index), scheduler.streams.get_mut(index))
        else {
            return Err(M2tsError("missing stream".to_string()));
        };
        let item = lane
            .queue
            .front()
            .ok_or_else(|| M2tsError("missing scheduled PES packet".to_string()))?;
        let begins = lane.sent == 0;
        if begins {
            if stop() {
                return Err(M2tsError(STOPPED.to_string()));
            }
            lane.packets = if written {
                let pes = build_pes(streams, index, item.unit, reader(index))?;
                Packets::Made(packetizer.pes_packets(&pes).into_iter())
            } else {
                let length = pes_length(streams, index, item.unit, reader(index))?;
                Packets::Counted(packets_of(length))
            };
        }
        let video = first_video_index == Some(index);
        if begins && video && item.random_access {
            while scheduler.spn % ALIGNED_UNIT_PACKETS >= ALIGNED_UNIT_PACKETS - ENTRY_TABLES {
                scheduler.write_source(&null_packet())?;
            }
            scheduler.write_pat_pmt()?;
            scheduler.write_pcr()?;
        }
        scheduler.write_due_control()?;
        if begins && video && item.random_access {
            ep_map.push(EpEntry {
                pts: item.pts,
                spn: scheduler.spn,
                picture_packets: 0,
            });
        }
        video_begun = video_begun || video;

        if let Some(packet) = lane.packets.next() {
            if scheduler.t > item.deadline {
                scheduler.late = scheduler
                    .late
                    .checked_add(1)
                    .ok_or_else(|| M2tsError("late packet count overflow".to_string()))?;
                let _ = late_at.get_or_insert(item.deadline);
            }
            lane.decoder.push(scheduler.t, item.deadline);
            scheduler.write_source(&packet)?;
            lane.sent = lane.sent.saturating_add(1);
        }
        if lane.packets.is_empty() {
            if video
                && item.random_access
                && let Some(entry) = ep_map.last_mut()
            {
                entry.picture_packets = scheduler.spn.saturating_sub(entry.spn);
            }
            lane.queue.pop_front();
            lane.sent = 0;
        }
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
        late_at: late_at.map(|time| time / TICKS_PER_90KHZ),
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
pub(crate) fn packet_time(mux_rate: u32) -> Result<u64, M2tsError> {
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

/// One unit's data, from `reader` when the stream has one.
fn unit_data<'a>(
    streams: &'a [EsInput],
    stream: usize,
    unit: usize,
    reader: Option<&dyn UnitData>,
) -> Result<Cow<'a, [u8]>, M2tsError> {
    if let Some(reader) = reader {
        return reader
            .read(unit)
            .map(Cow::Owned)
            .map_err(|error| M2tsError(format!("reading unit {unit}: {error}")));
    }
    streams
        .get(stream)
        .and_then(|input| input.units.get(unit))
        .map(|es| Cow::Borrowed(&es.data[..]))
        .ok_or_else(|| M2tsError("missing unit".to_string()))
}

/// One unit's PES packet.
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
    pes_packet(
        input.kind.stream_id(),
        es.pts,
        Some(es.dts),
        &unit_data(streams, stream, unit, reader)?,
        !input.kind.is_video(),
    )
}

/// The length of one unit's PES packet ([`build_pes`]).
fn pes_length(
    streams: &[EsInput],
    stream: usize,
    unit: usize,
    reader: Option<&dyn UnitData>,
) -> Result<usize, M2tsError> {
    let input = streams
        .get(stream)
        .ok_or_else(|| M2tsError("missing stream".to_string()))?;
    let es = input
        .units
        .get(unit)
        .ok_or_else(|| M2tsError("missing unit".to_string()))?;
    let payload = match reader {
        Some(reader) => reader
            .size(unit)
            .map_err(|error| M2tsError(format!("reading unit {unit}: {error}")))?,
        None => es.data.len(),
    };
    let bounded = !input.kind.is_video();
    let header = pes_packet(input.kind.stream_id(), es.pts, Some(es.dts), &[], bounded)?;
    Ok(header.len().saturating_add(payload))
}

/// Build per-stream PES queues and the initial clock (`packet_time`: one source packet at the mux rate, 27 MHz; `room`:
/// what the sounds leave the video; `leaks`: each stream's [`Decoder::leak`]).
fn build_queues(
    streams: &[EsInput],
    readers: &[Option<&dyn UnitData>],
    leaks: &[u64],
    (packet_time, room): (u64, &Room),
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
                packet_time,
                earliest: 0,
                random_access: unit.random_access,
            });
        }

        queues.push(queue);
    }

    for ((stream, queue), leak) in streams.iter().zip(&mut queues).zip(leaks) {
        let window = window_ticks(stream.kind);
        if stream.kind.is_video() {
            // At the usual share, or at what the sound leaves when that is less (M6.857: six channels of 24-bit 96 kHz
            // LPCM leave 32 Mbit/s of 48); and at what the sound leaves, whatever it is (M6.908). M6.1031: that of the
            // sounds which still play then.
            let usual = |end, packets| room.start(end, packets, *leak, true);
            let fastest = |end, packets| room.start(end, packets, *leak, false);
            plan_ahead(queue, usual, 0);
            let lead = |item: &PesItem| item.deadline.saturating_sub(item.send_by);
            if queue.iter().map(lead).max() > Some(LONGEST_LEAD) {
                plan_ahead(queue, fastest, 0);
            }
            for item in queue.iter_mut() {
                item.earliest = item.send_by.saturating_sub(window);
            }
            // It comes from then on, as the decoder has room for it, but must only when it would be late otherwise.
            plan_ahead(queue, fastest, 0);
        } else {
            let packet_time = packet_time.max(*leak);
            let plan = |end: u64, packets: u64| {
                (
                    end.saturating_sub(packets.saturating_mul(packet_time)),
                    packet_time,
                )
            };
            plan_ahead(queue, plan, IN_TIME);
            for item in queue.iter_mut() {
                item.earliest = item.deadline.saturating_sub(window).min(item.send_by);
            }
        }
    }

    // M6.916: graphics wait for the first picture, so the clock does not start for them: the clip begins with the tables
    // of its first entry point.
    let waits = streams
        .iter()
        .zip(&queues)
        .any(|(stream, queue)| stream.kind.is_video() && !queue.is_empty());
    let start = streams
        .iter()
        .zip(&queues)
        .filter(|(stream, _)| !waits || !stream.kind.is_graphics())
        .filter_map(|(_, queue)| queue.iter().map(|item| item.earliest).min())
        .min();
    Ok((queues, start))
}

/// The transport packets a PES packet of `length` bytes takes.
pub(crate) fn packets_of(length: usize) -> u64 {
    u64::try_from(length)
        .unwrap_or(u64::MAX)
        .div_ceil(TS_PAYLOAD)
}

/// Moves each PES packet's `send_by` early enough that, sent one after another, every one is in `in_time` before its
/// decoding time. `plan` says when that many transport packets must start to be sent to be in by a time, and how long
/// each takes: walking back from the last, a PES must be in by the earlier of its own time and the start of the next. A
/// burst of large pictures (which an H.264 encoder's VBV buffer allows) is so sent ahead of time instead of arriving
/// late.
fn plan_ahead(queue: &mut VecDeque<PesItem>, plan: impl Fn(u64, u64) -> (u64, u64), in_time: u64) {
    let mut next_start = u64::MAX;
    for item in queue.iter_mut().rev() {
        let finish_by = item.deadline.saturating_sub(in_time).min(next_start);
        (item.send_by, item.packet_time) = plan(finish_by, packets_of(item.pes_len));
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

/// What the multiplexer does next.
enum Next {
    /// Sends a packet of this stream.
    Send(usize),
    /// Nothing until this time (27 MHz), when the next packet may be sent.
    Wait(u64),
}

/// Of the streams whose next packet may be sent `now`, the one whose must be sent first; a graphics stream's only once
/// `video_begun`. `None` when everything has been sent.
fn next_lane(lanes: &[Lane], video_begun: bool, now: u64) -> Option<Next> {
    let mut ready: Option<(usize, u64)> = None;
    let mut soonest: Option<u64> = None;
    for (index, lane) in lanes.iter().enumerate() {
        if lane.graphics && !video_begun {
            continue;
        }
        let Some((from, latest)) = lane.next() else {
            continue;
        };
        if from > now {
            soonest = Some(soonest.map_or(from, |time| time.min(from)));
        } else if ready.is_none_or(|(_, first)| latest < first) {
            ready = Some((index, latest));
        }
    }
    ready
        .map(|(index, _)| Next::Send(index))
        .or(soonest.map(Next::Wait))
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

            // Every entry point is the first packet of its picture (PUSI).
            let pid = (u16::from(chunk[5] & 0x1F) << 8) | u16::from(chunk[6]);
            assert_eq!(pid, VIDEO_PID);
            assert_ne!(chunk[5] & 0x40, 0);
        }
        assert_eq!(layout.ep_map.first().map(|entry| entry.spn), Some(3));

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

    /// M6.940: an entry point tells how many packets there are from its first to the last of its picture, the sound's
    /// between them too: a player that reads no further has the whole picture. And wherever the pictures before it end,
    /// the tables in front of it are in its aligned unit.
    #[test]
    fn an_entry_point_tells_how_far_its_picture_goes() -> Result<(), M2tsError> {
        let sizes = [300_000_usize, 1_000, 60_000, 150, 184 * 1000];
        let video_units: Vec<EsUnit> = (0..60_u64)
            .map(|index| {
                let dts = 90_000 + 3_003 * index;
                let random_access = index % 12 == 0;
                let size = if random_access {
                    sizes[usize::try_from(index / 12).unwrap_or(0)]
                } else {
                    // Every place of an entry point in its aligned unit comes up.
                    4_000 + 211 * usize::try_from(index).unwrap_or(0)
                };
                EsUnit {
                    pts: dts,
                    dts,
                    data: vec![0xAA_u8; size],
                    random_access,
                }
            })
            .collect();
        let audio_units: Vec<EsUnit> = (0..62_u64)
            .map(|index| {
                let pts = 90_000 + 2_880 * index;
                EsUnit {
                    pts,
                    dts: pts,
                    data: vec![0_u8; 1_792],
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
        assert_eq!(layout.ep_map.len(), 5);
        // Where each picture begins, and where the video's last packet before the next one is.
        let packets: Vec<(u16, bool)> = out
            .as_chunks::<SOURCE_PACKET_SIZE>()
            .0
            .iter()
            .map(|packet| {
                let pid = (u16::from(packet[5] & 0x1F) << 8) | u16::from(packet[6]);
                (pid, packet[5] & 0x40 != 0)
            })
            .collect();
        for entry in &layout.ep_map {
            let first = usize::try_from(entry.spn).unwrap_or(0);
            assert_eq!(packets[first], (VIDEO_PID, true));
            let next = (first + 1..packets.len())
                .find(|at| packets[*at] == (VIDEO_PID, true))
                .unwrap_or(packets.len());
            let last = (first..next)
                .rfind(|at| packets[*at].0 == VIDEO_PID)
                .unwrap_or(first);
            assert_eq!(
                usize::try_from(entry.picture_packets).unwrap_or(0),
                last - first + 1
            );
            assert_eq!(packets[first - 3], (0, true));
            assert_eq!(first / 32, (first - 3) / 32);
        }
        // 300,000 bytes are 1,631 packets, and sound goes between them.
        assert!(layout.ep_map[0].picture_packets > 1_631);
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
