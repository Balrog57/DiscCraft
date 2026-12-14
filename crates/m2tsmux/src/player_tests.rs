//! What a hardware player's decoder needs of a clip, read from its bytes (M6.916 and on).

use crate::{
    AUDIO_PID, Buffer, EsInput, EsUnit, IG_PID, M2tsError, MuxConfig, PCR_PID, Picture, Room,
    SOURCE_PACKET_SIZE, Sound, StreamKind, UnitData, VIDEO_PID, mux_m2ts, mux_m2ts_with, plan_m2ts,
};

/// The 27 MHz ticks of a millisecond.
const MS: u64 = 27_000;

fn unit(dts: u64, pts: u64, size: usize, random_access: bool) -> EsUnit {
    EsUnit {
        pts,
        dts,
        data: vec![0_u8; size],
        random_access,
    }
}

/// `count` pictures at 25 a second from 600 s on, every 25th a key picture, of the sizes `size` gives.
fn pictures(count: u64, mut size: impl FnMut(u64) -> usize) -> Vec<EsUnit> {
    (0..count)
        .map(|index| {
            let dts = 54_000_000 + 3_600 * index;
            unit(dts, dts + 3_600, size(index), index % 25 == 0)
        })
        .collect()
}

/// `count` Dolby Digital frames of `size` bytes from the first picture on.
fn dolby(count: u64, size: usize) -> Vec<EsUnit> {
    (0..count)
        .map(|index| 54_003_600 + 2_880 * index)
        .map(|pts| unit(pts, pts, size, true))
        .collect()
}

/// A source packet: when it arrives (27 MHz) and what it is.
struct Packet {
    at: u64,
    pid: u16,
    /// The bytes it carries of its stream.
    size: usize,
    /// A PES packet begins in it.
    begins: bool,
    /// The clock it carries (27 MHz).
    pcr: Option<u64>,
}

fn packets(out: &[u8]) -> Vec<Packet> {
    // Arrival times are cut to 30 bits: each packet comes after the one before, by less than 39 s.
    let (mut at, mut before) = (0_u64, None);
    out.as_chunks::<SOURCE_PACKET_SIZE>()
        .0
        .iter()
        .map(|packet| {
            let stamp = u32::from_be_bytes([packet[0], packet[1], packet[2], packet[3]]);
            let stamp = u64::from(stamp & 0x3FFF_FFFF);
            at += match before {
                Some(before) => (stamp + (1 << 30) - before) & 0x3FFF_FFFF,
                None => stamp,
            };
            before = Some(stamp);
            let clock = packet[7] & 0x20 != 0 && packet[8] >= 7 && packet[9] & 0x10 != 0;
            let head = if packet[7] & 0x20 == 0 {
                4
            } else {
                5 + usize::from(packet[8])
            };
            Packet {
                size: 188 - head,
                begins: packet[5] & 0x40 != 0,
                at,
                pid: u16::from_be_bytes([packet[5] & 0x1F, packet[6]]),
                pcr: clock.then(|| {
                    let bits = packet[10..16]
                        .iter()
                        .fold(0_u64, |bits, byte| (bits << 8) | u64::from(*byte));
                    (bits >> 15) * 300 + (bits & 0x1FF)
                }),
            }
        })
        .collect()
}

fn mux(streams: &[EsInput]) -> Result<Vec<Packet>, M2tsError> {
    let mut out = Vec::new();
    let layout = mux_m2ts(streams, &MuxConfig::default(), &mut out)?;
    assert_eq!(layout.late_packets, 0);
    // Behind the PAT, the PMT and the PCR (M6.940).
    assert_eq!(layout.ep_map.first().map(|entry| entry.spn), Some(3));
    Ok(packets(&out))
}

/// Units read one at a time: how long each is it knows or not, and it counts those that are read.
struct Read {
    units: Vec<Vec<u8>>,
    known: bool,
    read: std::cell::Cell<usize>,
}

impl UnitData for Read {
    fn read(&self, unit: usize) -> std::io::Result<Vec<u8>> {
        self.read.set(self.read.get() + 1);
        Ok(self.units[unit].clone())
    }

    /// (No less than it is.)
    fn len(&self, unit: usize) -> usize {
        self.units[unit].len() + if self.known { 0 } else { 40 }
    }

    fn size(&self, unit: usize) -> std::io::Result<usize> {
        if self.known {
            return Ok(self.len(unit));
        }
        self.read(unit).map(|data| data.len())
    }
}

/// `streams` without their units' data, and readers of it, which know how long it is or not.
fn taken(streams: &mut [EsInput], known: bool) -> Vec<Read> {
    let data = |stream: &mut EsInput| {
        let units = stream.units.iter_mut();
        units.map(|unit| std::mem::take(&mut unit.data)).collect()
    };
    let streams = streams.iter_mut();
    streams
        .map(|stream| Read {
            units: data(stream),
            known,
            read: std::cell::Cell::new(0),
        })
        .collect()
}

/// M6.1051: a clip is the same, byte for byte, when the units of its video and its sound are read one at a time: what a large
/// sound leaves the video of the stream, its reader says.
#[test]
fn a_clip_whose_units_are_read_is_the_same() -> Result<(), M2tsError> {
    let config = MuxConfig::default();
    let pictures = pictures(200, |index| if index % 25 == 0 { 900_000 } else { 100_000 });
    let mut streams = [video(pictures), large_sound(8)];
    let (mut whole, mut out) = (Vec::new(), Vec::new());
    let layout = mux_m2ts(&streams, &config, &mut whole)?;
    let read = taken(&mut streams, true);
    let readers: Vec<Option<&dyn UnitData>> = read.iter().map(|read| Some(read as _)).collect();
    assert_eq!(
        mux_m2ts_with(&streams, &readers, &config, &mut out)?,
        layout
    );
    assert!(out == whole);
    Ok(())
}

/// M6.1052: a clip is planned as it is written, packet for packet, and only what nobody knows the length of is read for it
/// (and the first picture, for the player's buffer).
#[test]
fn a_clip_is_planned_as_it_is_written() -> Result<(), M2tsError> {
    let config = MuxConfig::default();
    // Pictures of all lengths, with more at once than goes out in time; sound that takes a good part of the stream; and the
    // graphics of a menu.
    let mut seed = 7_u64;
    let pictures = pictures(200, |index| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        let most = if index % 25 == 0 { 900_000 } else { 180_000 };
        1 + (seed >> 33) as usize % most
    });
    let graphics = EsInput {
        pid: IG_PID,
        kind: StreamKind::Igs,
        units: (0..4)
            .map(|index| unit(53_990_000 + index, 54_003_600, 20_000, true))
            .collect(),
    };
    let whole = [video(pictures), large_sound(8), graphics];
    let mut out = Vec::new();
    let layout = mux_m2ts(&whole, &config, &mut out)?;
    assert_eq!(
        out.len(),
        layout.source_packets as usize * SOURCE_PACKET_SIZE
    );
    assert_eq!(plan_m2ts(&whole, &[], &config, || false)?, layout);

    for known in [true, false] {
        // The first two are read from somewhere else.
        let mut streams = whole.clone();
        let read = taken(&mut streams[..2], known);
        let readers: Vec<Option<&dyn UnitData>> = read.iter().map(|read| Some(read as _)).collect();
        let planned = plan_m2ts(&streams, &readers, &config, || false)?;
        let counts: Vec<usize> = read.iter().map(|read| read.read.get()).collect();
        assert_eq!(counts, if known { [1, 0] } else { [201, 1_600] });
        let mut written = Vec::new();
        let layout = mux_m2ts_with(&streams, &readers, &config, &mut written)?;
        assert_eq!(planned, layout);
        assert_eq!(
            written.len(),
            layout.source_packets as usize * SOURCE_PACKET_SIZE
        );
        assert!(!known || written == out);
    }
    Ok(())
}

fn video(units: Vec<EsUnit>) -> EsInput {
    EsInput {
        pid: VIDEO_PID,
        kind: StreamKind::H264Video,
        units,
    }
}

fn sound(units: Vec<EsUnit>) -> EsInput {
    EsInput {
        pid: AUDIO_PID,
        kind: StreamKind::Ac3,
        units,
    }
}

/// A picture's data begin with what `head` is.
fn headed(mut units: Vec<EsUnit>, head: &[u8]) -> Vec<EsUnit> {
    for unit in &mut units {
        if let Some(start) = unit.data.get_mut(..head.len()) {
            start.copy_from_slice(head);
        }
    }
    units
}

/// The most bytes of `pid` in the decoder at once, each from when it arrives until the picture it is of is decoded, and
/// the longest any waits (27 MHz).
fn held(packets: &[Packet], pid: u16, units: &[EsUnit]) -> (usize, u64) {
    let (mut picture, mut held, mut most, mut longest) = (None, 0, 0, 0);
    let mut inside: Vec<(u64, usize)> = Vec::new();
    for packet in packets.iter().filter(|packet| packet.pid == pid) {
        if packet.begins {
            picture = Some(picture.map_or(0, |before| before + 1));
        }
        let decoded = units[picture.unwrap()].dts * 300;
        // The arrival clock starts at the clip's first packet's, cut to 30 bits.
        let clock = packets
            .iter()
            .find_map(|first| first.pcr.map(|pcr| pcr - first.at))
            .unwrap();
        let now = clock + packet.at;
        inside.retain(|(until, bytes)| {
            let stays = *until > now;
            held -= if stays { 0 } else { *bytes };
            stays
        });
        match inside.last_mut() {
            Some((until, bytes)) if *until == decoded => *bytes += packet.size,
            _ => inside.push((decoded, packet.size)),
        }
        held += packet.size;
        most = most.max(held);
        longest = longest.max(decoded - now);
    }
    assert_eq!(picture, Some(units.len() - 1));
    (most, longest)
}

/// M6.917: video is not sent before the decoder has room for it, as its own headers say (an MPEG-2 sequence header's
/// vbv_buffer_size; 30 Mbit in H.264), nor (MPEG-2) more than a second before it is decoded (ITU-T H.222.0 2.4.2.7).
#[test]
fn video_is_sent_when_the_decoder_has_room_for_it() -> Result<(), M2tsError> {
    // Sequence headers with their extensions: 1080i with a buffer of 1,222,656 bytes, 480i with one of 229,376.
    let high = [
        0, 0, 1, 0xB3, 0x78, 0x04, 0x38, 0x34, 0xFF, 0xFF, 0xF2, 0xA8, 0, 0, 1, 0xB5, 0x14, 0x4A,
        0, 1, 0, 0,
    ];
    let main = [
        0, 0, 1, 0xB3, 0x2D, 0x01, 0xE0, 0x34, 0x27, 0x10, 0x23, 0x80, 0, 0, 1, 0xB5, 0x14, 0x8A,
        0, 1, 0, 0,
    ];
    // 20 Mbit/s, the key pictures four times as large as the others, and 36; 8 Mbit/s the same; and 30 Mbit/s for H.264.
    let sizes = |share: usize| {
        move |index: u64| {
            if index.is_multiple_of(25) {
                4 * share
            } else {
                share
            }
        }
    };
    let cases = [
        (StreamKind::Mpeg2Video, &high[..], 89_000, 1_222_656),
        (StreamKind::Mpeg2Video, &high[..], 160_000, 1_222_656),
        (StreamKind::Mpeg2Video, &main[..], 35_000, 229_376),
        (StreamKind::Mpeg2Video, &high[..], 300, 1_222_656),
        (StreamKind::H264Video, &[], 134_000, 3_750_000),
    ];
    for (kind, head, share, room) in cases {
        let units = headed(pictures(150, sizes(share)), head);
        for with_sound in [false, true] {
            let mut streams = vec![EsInput {
                pid: VIDEO_PID,
                kind,
                units: units.clone(),
            }];
            if with_sound {
                streams.push(sound(dolby(180, 768)));
            }
            let packets = mux(&streams)?;
            let (most, longest) = held(&packets, VIDEO_PID, &units);
            assert!(most <= room, "{kind:?} {share}: {most}");
            if kind == StreamKind::Mpeg2Video {
                assert!(longest <= 1000 * MS, "{share}: {longest}");
            }
        }
    }
    Ok(())
}

/// The most in the 512 bytes of the transport buffer of `pid`, which empties at `rate` bits a second.
fn in_transport_buffer(packets: &[Packet], pid: u16, rate: u64) -> u64 {
    let packet = 188 * 8 * 27_000_000 / rate;
    let (mut empty_at, mut most) = (0, 0);
    for packet_at in packets.iter().filter(|packet| packet.pid == pid) {
        empty_at = packet_at.at.max(empty_at) + packet;
        most = most.max(empty_at - packet_at.at);
    }
    most * rate / 8 / 27_000_000
}

/// M6.918: ITU-T H.222.0 2.4.2.4: a transport buffer (512 bytes) never overflows; main-level MPEG-2 video's empties at
/// 18 Mbit/s, AC-3 sound's at 2 Mbit/s (ATSC A/52 Annex A).
#[test]
fn the_transport_buffers_do_not_overflow() -> Result<(), M2tsError> {
    let main = [
        0, 0, 1, 0xB3, 0x2D, 0x01, 0xE0, 0x34, 0x27, 0x10, 0x23, 0x80, 0, 0, 1, 0xB5, 0x14, 0x8A,
        0, 1, 0, 0,
    ];
    let sizes = |index: u64| {
        if index.is_multiple_of(15) {
            120_000
        } else {
            25_000
        }
    };
    let video = headed(pictures(150, sizes), &main);
    // 192 and 640 kbit/s.
    let streams = [
        EsInput {
            pid: VIDEO_PID,
            kind: StreamKind::Mpeg2Video,
            units: video,
        },
        sound(dolby(180, 768)),
        EsInput {
            pid: AUDIO_PID + 1,
            ..sound(dolby(180, 2_560))
        },
    ];
    let packets = mux(&streams)?;
    let most = in_transport_buffer(&packets, VIDEO_PID, 18_000_000);
    assert!(most <= 512, "video: {most}");
    for pid in [AUDIO_PID, AUDIO_PID + 1] {
        let most = in_transport_buffer(&packets, pid, 2_000_000);
        assert!(most <= 512, "sound: {most}");
    }
    Ok(())
}

/// M6.916: ITU-T H.222.0 2.7.2: the clock comes at least every 100 ms, also where nothing else is sent: while the first
/// picture's data have come and the sound is not due yet, and between the pictures of a still. The tables go on too.
#[test]
fn the_clock_comes_every_100_ms() -> Result<(), M2tsError> {
    let still: Vec<EsUnit> = (0..3)
        .map(|index| 54_000_000 + 90_000 * index)
        .map(|dts| unit(dts, dts + 3_600, 40_000, true))
        .collect();
    // A menu's, which may come a second before they are decoded, earlier than the picture: the clip still begins with it.
    let graphics = EsInput {
        pid: IG_PID,
        kind: StreamKind::Igs,
        units: vec![unit(53_990_000, 54_003_600, 30_000, true)],
    };
    for streams in [
        vec![video(pictures(75, |_| 60_000)), sound(dolby(90, 768))],
        vec![video(pictures(75, |_| 300)), sound(dolby(90, 768))],
        vec![video(still.clone())],
        vec![video(still), graphics],
    ] {
        let packets = mux(&streams)?;
        let mut clocks = Vec::new();
        let mut tables = Vec::new();
        for packet in &packets {
            if packet.pid == PCR_PID {
                clocks.push(packet.at);
                let difference = packet
                    .pcr
                    .map(|pcr| pcr.wrapping_sub(packet.at) % (1 << 30));
                assert_eq!(difference, Some(0), "the clock is the arrival clock");
            } else if packet.pid == 0 {
                tables.push(packet.at);
            }
        }
        for times in [&clocks, &tables] {
            let last = packets.last().map_or(0, |packet| packet.at);
            let gaps = times.windows(2).map(|pair| pair[1] - pair[0]);
            let longest = gaps.chain(times.last().map(|at| last - at)).max();
            assert!(longest <= Some(101 * MS), "{longest:?}");
        }
        assert!(clocks.windows(2).all(|pair| pair[1] - pair[0] <= 100 * MS));
    }
    Ok(())
}

/// `seconds` of 5.1 LPCM at 96 kHz with 24 bits (14.7 Mbit/s of the stream) from the first picture on.
fn large_sound(seconds: u64) -> EsInput {
    EsInput {
        pid: AUDIO_PID,
        kind: StreamKind::Lpcm,
        units: (0..seconds * 200)
            .map(|index| 54_003_600 + 450 * index)
            .map(|pts| unit(pts, pts, 8_644, true))
            .collect(),
    }
}

/// M6.1031: what [`Room::late`] says before there is a clip is what the clip does: pictures that are said to come in time
/// never overfill the decoder, and those that are not do. Also where the sound ends on the way: the video after it has
/// the sound's part of the stream.
#[test]
fn what_is_said_to_fit_is_sent_so_that_it_fits() -> Result<(), M2tsError> {
    // Level 4.1's buffer and the high levels', each with the multiplexing buffer in front of it.
    let kinds = [
        (StreamKind::H264Video, Buffer::H264, 3_790_000),
        (StreamKind::Mpeg2Video, Buffer::HighLevel, 1_275_989),
    ];
    let head = [
        0, 0, 1, 0xB3, 0x78, 0x04, 0x38, 0x34, 0xFF, 0xFF, 0xF2, 0xA8, 0, 0, 1, 0xB5, 0x14, 0x4A,
        0, 1, 0, 0,
    ];
    let mut seed = 7_u64;
    let mut random = move |below: u64| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % below
    };
    let mut said = [0; 2];
    for round in 0..24 {
        let (kind, buffer, size) = kinds[round % 2];
        // Eight seconds of 24 Mbit/s and a stretch of more, from 2.5 s on.
        let (fast, long) = (160_000 + random(90_000), 15 + random(75));
        let units = headed(
            pictures(200, |index| {
                let picture = if (62..62 + long).contains(&index) {
                    fast
                } else {
                    120_000
                };
                (picture + random(9_000)) as usize
            }),
            &head,
        );
        let sound = large_sound([3, 8][round / 2 % 2]);
        let sounds = Sound::of_units(
            sound.kind,
            sound.units.iter().map(|unit| (unit.dts, unit.data.len())),
        );
        let room = Room::beside(sounds.as_slice(), &MuxConfig::default());
        assert_eq!(room.kbps(54_100_000), 31_618);
        let coded: Vec<Picture> = units
            .iter()
            .map(|unit| Picture {
                decoded: unit.dts,
                bytes: unit.data.len() as u64,
            })
            .collect();
        let late = room.late(coded.iter().copied(), buffer, 0).next();
        let streams = [
            EsInput {
                pid: VIDEO_PID,
                kind,
                units: units.clone(),
            },
            sound,
        ];
        let mut out = Vec::new();
        let layout = mux_m2ts(&streams, &MuxConfig::default(), &mut out)?;
        assert_eq!(layout.late_packets, 0);
        let (most, _) = held(&packets(&out), VIDEO_PID, &units);
        // (The bytes that fill up the last packet of a picture are counted as the picture's.)
        let about = size / 200;
        match &late {
            None => assert!(most <= size + about, "{round}: {most} of {size}"),
            Some(stretch) => {
                assert!(most > size - about, "{round}: {most} of {size}");
                let needed = room.needed(&coded, buffer, |_| true);
                let left = room.kbps(units[*stretch.start()].dts);
                assert!(needed > left, "{round}: {needed} of {left}");
                let enough = room.late(coded.iter().copied(), buffer, needed).next();
                assert_eq!(enough, None);
            }
        }
        said[usize::from(late.is_some())] += 1;
    }
    assert!(said.iter().all(|times| *times > 5), "{said:?}");
    Ok(())
}

/// M6.1031: video after the end of a sound has the sound's part of the stream too: 40 Mbit/s from 3.6 s on, which beside
/// large LPCM is more than a player has room for, goes when the LPCM is over after three seconds.
#[test]
fn video_has_the_part_of_a_sound_that_is_over() -> Result<(), M2tsError> {
    let units = pictures(200, |index| if index < 90 { 120_000 } else { 200_000 });
    for (seconds, fits) in [(8, false), (3, true)] {
        let streams = [video(units.clone()), large_sound(seconds)];
        let coded = units.iter().map(|unit| Picture {
            decoded: unit.dts,
            bytes: unit.data.len() as u64,
        });
        let room = Room::of_streams(&streams, &[], &MuxConfig::default());
        assert_eq!(room.late(coded, Buffer::H264, 0).next().is_none(), fits);
        let (most, _) = held(&mux(&streams)?, VIDEO_PID, &units);
        assert_eq!(most < 3_790_000, fits, "{seconds} s: {most}");
    }
    Ok(())
}
