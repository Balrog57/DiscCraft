//! Reading one stream's PES payloads back out of a BDAV m2ts clip: ISO/IEC 13818-1 transport packets, each after a
//! 4-byte `TP_extra_header` (192-byte source packets). The Blu-ray preview reads the menus' interactive graphics
//! (one segment per PES packet, as [`crate::mux_m2ts`] writes them) from the built clips with it.

use crate::{M2tsError, SOURCE_PACKET_SIZE};

/// Transport packet sync byte.
const SYNC: u8 = 0x47;
/// `TP_extra_header` length before each transport packet.
const EXTRA_HEADER: usize = 4;
/// PES start code prefix and the `PES_packet_length` field: the fixed part before the optional header.
const PES_FIXED: usize = 6;

/// The payload of every PES packet of `pid`, in order: the transport packets' payloads joined from one
/// `payload_unit_start_indicator` to the next, without the PES headers. A trailing partial source packet is ignored;
/// a PES packet that the clip cuts off is left out.
///
/// # Errors
///
/// A packet without the sync byte, an adaptation field longer than its packet, or a PES packet without its start
/// code or with a header longer than the packet.
pub fn pes_payloads(data: &[u8], pid: u16) -> Result<Vec<Vec<u8>>, M2tsError> {
    let mut packets: Vec<Vec<u8>> = Vec::new();
    let mut current: Option<Vec<u8>> = None;
    let (source_packets, _) = data.as_chunks::<SOURCE_PACKET_SIZE>();
    for source in source_packets {
        let Some(ts) = source.get(EXTRA_HEADER..) else {
            continue;
        };
        let &[sync, b1, b2, b3] = ts
            .first_chunk::<4>()
            .ok_or_else(|| err("short transport packet"))?;
        if sync != SYNC {
            return Err(err("transport packet without its sync byte"));
        }
        let packet_pid = (u16::from(b1 & 0x1F) << 8) | u16::from(b2);
        if packet_pid != pid {
            continue;
        }
        let unit_start = b1 & 0x40 != 0;
        let control = (b3 >> 4) & 0b11;
        let mut start = 4_usize;
        if control & 0b10 != 0 {
            let length = ts
                .get(4)
                .copied()
                .ok_or_else(|| err("short adaptation field"))?;
            start = start
                .checked_add(1 + usize::from(length))
                .ok_or_else(|| err("adaptation field overflow"))?;
        }
        if control & 0b01 == 0 {
            continue;
        }
        let payload = ts
            .get(start..)
            .ok_or_else(|| err("adaptation field longer than its packet"))?;
        if unit_start {
            packets.extend(current.take());
            current = Some(payload.to_vec());
        } else if let Some(open) = current.as_mut() {
            open.extend_from_slice(payload);
        }
    }
    packets.extend(current);

    let mut out = Vec::with_capacity(packets.len());
    for packet in &packets {
        if let Some(payload) = pes_payload(packet)? {
            out.push(payload.to_vec());
        }
    }
    Ok(out)
}

/// The payload of one PES packet; `None` when the packet is cut off before its stated length.
fn pes_payload(pes: &[u8]) -> Result<Option<&[u8]>, M2tsError> {
    let fixed = pes
        .get(..PES_FIXED)
        .ok_or_else(|| err("short PES packet"))?;
    if fixed.get(..3) != Some(&[0x00, 0x00, 0x01][..]) {
        return Err(err("PES packet without its start code"));
    }
    let stream_id = fixed.get(3).copied().unwrap_or(0);
    let length = usize::from(u16::from_be_bytes([
        fixed.get(4).copied().unwrap_or(0),
        fixed.get(5).copied().unwrap_or(0),
    ]));
    // Padding and the private stream 2 / ECM / EMM / directory streams carry no optional header.
    let start = if matches!(
        stream_id,
        0xBC | 0xBE | 0xBF | 0xF0 | 0xF1 | 0xF2 | 0xF8 | 0xFF
    ) {
        PES_FIXED
    } else {
        let header_length = pes.get(8).copied().ok_or_else(|| err("short PES header"))?;
        PES_FIXED + 3 + usize::from(header_length)
    };
    let end = if length == 0 {
        pes.len()
    } else {
        PES_FIXED.saturating_add(length)
    };
    if end > pes.len() {
        return Ok(None);
    }
    pes.get(start..end)
        .map(Some)
        .ok_or_else(|| err("PES header longer than its packet"))
}

/// Read an already-authored HD audio elementary stream from 192-byte M2TS packets.
/// The PES extension, rather than a payload sync word, distinguishes TrueHD from its AC-3 companion.
pub fn hd_audio_units(
    mut input: impl std::io::Read,
    pid: u16,
    kind: crate::StreamKind,
) -> Result<Vec<crate::EsUnit>, M2tsError> {
    if !matches!(kind, crate::StreamKind::TrueHd | crate::StreamKind::DtsHdMa) {
        return Err(err("expected an HD audio coding type"));
    }
    let mut packet = [0; SOURCE_PACKET_SIZE];
    let mut current = Vec::new();
    let mut units = Vec::new();
    let mut last_payload = None::<[u8; SOURCE_PACKET_SIZE - EXTRA_HEADER]>;
    let mut discontinuity = false;
    loop {
        match input.read(&mut packet[..1]) {
            Ok(0) => break,
            Ok(_) => input
                .read_exact(&mut packet[1..])
                .map_err(|e| M2tsError(e.to_string()))?,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(M2tsError(e.to_string())),
        }
        let ts = packet
            .get(EXTRA_HEADER..)
            .and_then(|bytes| <&[u8; SOURCE_PACKET_SIZE - EXTRA_HEADER]>::try_from(bytes).ok())
            .ok_or_else(|| err("short transport packet"))?;
        let &[sync, b1, b2, b3] = ts
            .first_chunk::<4>()
            .ok_or_else(|| err("short transport packet"))?;
        if sync != SYNC {
            return Err(err("transport packet without its sync byte"));
        }
        if (u16::from(b1 & 0x1F) << 8) | u16::from(b2) != pid {
            continue;
        }
        if b1 & 0x80 != 0 || b3 & 0xC0 != 0 {
            return Err(err("HD audio transport packet is corrupt or scrambled"));
        }
        let starts_pes = b1 & 0x40 != 0;
        let offset = if b3 & 0x20 == 0 {
            4
        } else {
            5 + usize::from(*ts.get(4).ok_or_else(|| err("short adaptation field"))?)
        };
        let payload = ts
            .get(offset..)
            .ok_or_else(|| err("adaptation field exceeds packet"))?;
        let signals_discontinuity = offset > 5 && ts[5] & 0x80 != 0;
        if b3 & 0x10 == 0 {
            discontinuity |= signals_discontinuity;
            continue;
        }
        if payload.is_empty() {
            return Err(err("HD audio transport packet has no payload"));
        }
        if last_payload.as_ref() == Some(ts) {
            continue;
        }
        // H.222.0 increments the continuity counter only on packets carrying payload.
        // A signalled discontinuity can start a new PES but cannot repair a partial one.
        if let Some(previous) = last_payload {
            if discontinuity || signals_discontinuity {
                if !starts_pes {
                    return Err(err("HD audio transport discontinuity inside a PES"));
                }
            } else if b3 & 0x0F != (previous[3] + 1) & 0x0F {
                return Err(err("broken HD audio transport continuity counter"));
            }
        }
        last_payload = Some(*ts);
        discontinuity = false;
        if starts_pes {
            if !current.is_empty() {
                units.push(hd_audio_unit(&current, kind)?);
                current.clear();
            }
        } else if current.is_empty() {
            continue;
        }
        current.extend_from_slice(payload);
        if current.len() > usize::from(u16::MAX) + PES_FIXED + SOURCE_PACKET_SIZE {
            return Err(err("HD audio PES is too large"));
        }
    }
    if !current.is_empty() {
        units.push(hd_audio_unit(&current, kind)?);
    }
    if units.is_empty()
        || (kind == crate::StreamKind::TrueHd
            && (!units
                .iter()
                .any(|unit| unit.stream_id_extension == Some(0x76))
                || !units
                    .iter()
                    .any(|unit| unit.stream_id_extension == Some(0x72))))
    {
        return Err(err("HD audio stream is empty or lacks its AC-3 companion"));
    }
    Ok(units)
}

fn hd_audio_unit(pes: &[u8], kind: crate::StreamKind) -> Result<crate::EsUnit, M2tsError> {
    if pes.get(3) != Some(&0xFD) {
        return Err(err("HD audio does not use an extended PES stream ID"));
    }
    let payload = pes_payload(pes)?.ok_or_else(|| err("truncated HD audio PES"))?;
    if payload.is_empty() {
        return Err(err("empty HD audio PES"));
    }
    let flags = pes
        .get(7)
        .copied()
        .ok_or_else(|| err("short HD audio PES"))?;
    // HDMV audio PES uses PTS, an optional DTS, and PES_extension_flag_2 with one stream ID byte.
    let timestamps = match flags {
        0x81 => 5,
        0xC1 => 10,
        _ => return Err(err("unsupported HD audio PES flags")),
    };
    let header = pes
        .get(9..9 + usize::from(pes.get(8).copied().unwrap_or(0)))
        .ok_or_else(|| err("truncated HD audio PES header"))?;
    let extension = header
        .get(timestamps..timestamps + 3)
        .and_then(|bytes| <[u8; 3]>::try_from(bytes).ok());
    let id = match (kind, extension) {
        (crate::StreamKind::TrueHd, Some([0x01, 0x81, id @ (0x72 | 0x76)]))
        | (crate::StreamKind::DtsHdMa, Some([0x01, 0x81, id @ (0x71 | 0x72)])) => id,
        _ => return Err(err("unexpected HDMV audio stream ID extension")),
    };
    let pts = read_timestamp(header)?;
    let dts = if timestamps == 10 {
        read_timestamp(header.get(5..).unwrap_or_default())?
    } else {
        pts
    };
    Ok(crate::EsUnit {
        pts,
        dts,
        data: payload.to_vec(),
        stream_id_extension: Some(id),
        random_access: false,
    })
}

fn read_timestamp(bytes: &[u8]) -> Result<u64, M2tsError> {
    let &[a, b, c, d, e] = bytes
        .first_chunk::<5>()
        .ok_or_else(|| err("short HD audio timestamp"))?;
    if a & c & e & 1 == 0 {
        return Err(err("invalid HD audio timestamp marker"));
    }
    Ok((u64::from(a & 14) << 29)
        | (u64::from(b) << 22)
        | (u64::from(c & 254) << 14)
        | (u64::from(d) << 7)
        | u64::from(e >> 1))
}

fn err(message: &str) -> M2tsError {
    M2tsError(message.to_string())
}

#[cfg(test)]
mod tests {
    use super::pes_payloads;
    use crate::{EsInput, EsUnit, IG_PID, MuxConfig, StreamKind, VIDEO_PID, mux_m2ts};

    #[test]
    fn hd_audio_never_appends_duplicate_or_damaged_transport_payloads()
    -> Result<(), Box<dyn std::error::Error>> {
        const PID: u16 = 0x1100;
        const PACKET: usize = 192;
        let units = vec![EsUnit {
            pts: 90_000,
            dts: 90_000,
            data: (0..640).map(|i| (i % 251) as u8).collect(),
            stream_id_extension: Some(0x71),
            random_access: false,
        }];
        let mut clip = Vec::new();
        mux_m2ts(
            &[EsInput {
                pid: PID,
                kind: StreamKind::DtsHdMa,
                units: units.clone(),
            }],
            &MuxConfig::default(),
            &mut clip,
        )?;
        let continuation = clip
            .chunks_exact(PACKET)
            .position(|packet| {
                (u16::from(packet[5] & 0x1f) << 8) | u16::from(packet[6]) == PID
                    && packet[5] & 0x40 == 0
                    && packet[7] & 0x10 != 0
            })
            .ok_or("missing audio continuation packet")?
            * PACKET;
        let next = continuation + PACKET;
        let mut duplicate = clip[continuation..next].to_vec();
        // The extra M2TS arrival-time header is outside the repeated TS packet.
        duplicate[3] ^= 1;
        let mut repeated = clip.clone();
        repeated.splice(next..next, duplicate);
        assert_eq!(
            super::hd_audio_units(&repeated[..], PID, StreamKind::DtsHdMa)?,
            units
        );

        repeated[next + PACKET - 1] ^= 1;
        assert!(super::hd_audio_units(&repeated[..], PID, StreamKind::DtsHdMa).is_err());
        clip.drain(continuation..next);
        assert!(super::hd_audio_units(&clip[..], PID, StreamKind::DtsHdMa).is_err());
        Ok(())
    }

    #[test]
    fn copies_hd_audio_and_the_companion_without_changing_payloads()
    -> Result<(), Box<dyn std::error::Error>> {
        let unit = |data: Vec<u8>, pts, id| EsUnit {
            data,
            pts,
            dts: pts,
            stream_id_extension: Some(id),
            random_access: false,
        };
        let truehd = vec![
            unit(vec![0x0B, 0x77, 1, 2], 90_000, 0x76),
            // A TrueHD access unit may also begin 0B77. The PES extension distinguishes it.
            unit(vec![0x0B, 0x77, 3, 4], 90_000, 0x72),
            unit(vec![0x12; 300], 90_075, 0x72),
        ];
        let dts_hd = vec![
            unit(vec![0x7F; 402], 90_000, 0x71),
            unit(vec![0x64; 600], 90_000, 0x72),
        ];
        let mut clip = Vec::new();
        mux_m2ts(
            &[
                EsInput {
                    pid: 0x1100,
                    kind: StreamKind::TrueHd,
                    units: truehd.clone(),
                },
                EsInput {
                    pid: 0x1101,
                    kind: StreamKind::DtsHdMa,
                    units: dts_hd.clone(),
                },
            ],
            &MuxConfig::default(),
            &mut clip,
        )?;
        assert_eq!(
            super::hd_audio_units(&clip[..], 0x1100, StreamKind::TrueHd)?,
            truehd
        );
        assert_eq!(
            super::hd_audio_units(&clip[..], 0x1101, StreamKind::DtsHdMa)?,
            dts_hd
        );
        assert!(super::hd_audio_units(&clip[..], 0x1101, StreamKind::TrueHd).is_err());
        Ok(())
    }

    /// What the multiplexer wrote for the graphics stream comes back, one segment per PES packet, among the video.
    #[test]
    fn the_graphics_segments_come_back_out_of_the_clip() -> Result<(), Box<dyn std::error::Error>> {
        let segments: Vec<Vec<u8>> = vec![
            vec![0x18, 0, 3, 1, 2, 3],
            vec![0x80, 0, 0],
            (0..400_u16).map(|n| (n % 251) as u8).collect(),
        ];
        let video = EsInput {
            pid: VIDEO_PID,
            kind: StreamKind::Mpeg2Video,
            units: vec![EsUnit {
                stream_id_extension: None,
                pts: 90_000,
                dts: 90_000,
                data: vec![0, 0, 1, 0xB3, 1, 2, 3, 4],
                random_access: true,
            }],
        };
        let graphics = EsInput {
            pid: IG_PID,
            kind: StreamKind::Igs,
            units: segments
                .iter()
                .map(|data| EsUnit {
                    stream_id_extension: None,
                    pts: 80_000,
                    dts: 80_000,
                    data: data.clone(),
                    random_access: false,
                })
                .collect(),
        };
        let mut clip = Vec::new();
        let _ = mux_m2ts(&[video, graphics], &MuxConfig::default(), &mut clip)?;
        assert_eq!(pes_payloads(&clip, IG_PID)?, segments);
        assert!(pes_payloads(&clip, 0x1FFE)?.is_empty());
        // Broken input does not panic.
        assert!(pes_payloads(&[0_u8; 192], IG_PID).is_err());
        assert!(pes_payloads(&clip[..100], IG_PID)?.is_empty());
        Ok(())
    }
}
