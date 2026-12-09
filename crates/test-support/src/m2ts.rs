//! A transport stream written by hand from ITU-T H.222.0 (v9, 08/2023), as a Blu-ray's clip file is (`.m2ts`: each
//! 188-byte transport packet behind a 4-byte header of its arrival time, as DiscCraft's own m2tsmux writes them), for
//! the tests that read such a file (M6.736): a program association section (2.4.4.4, Table 2-30), a program map section
//! (2.4.4.9, Table 2-33) and PES packets (2.4.3.6, Table 2-21) cut into transport packets (2.4.3.2, Table 2-2), the
//! last of each filled by its adaptation field's stuffing bytes (2.4.3.4, Table 2-6). The sections end with the CRC_32
//! of Annex A.

/// One PES packet of the stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pes {
    /// The PID of the transport packets that carry it.
    pub pid: u16,
    /// Its stream_id (Table 2-22): 0xFD is extended_stream_id.
    pub stream_id: u8,
    /// The stream_id_extension (Table 2-27) in its PES extension (PES_extension_flag_2, Table 2-21), with stream_id
    /// 0xFD.
    pub extension: Option<u8>,
    /// Its PTS (90 kHz).
    pub pts: Option<u64>,
    /// Its PES_packet_data_bytes.
    pub payload: Vec<u8>,
}

/// The CRC_32 of a section (Annex A: x^32 + x^26 + x^23 + x^22 + x^16 + x^12 + x^11 + x^10 + x^8 + x^7 + x^5 + x^4 +
/// x^2 + x + 1, the register starting at all ones).
fn crc32(data: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in data {
        crc ^= u32::from(*byte) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 == 0 {
                crc << 1
            } else {
                (crc << 1) ^ 0x04C1_1DB7
            };
        }
    }
    crc
}

/// A section of `table_id` with `body` (what follows section_length's last_section_number, before the CRC): the
/// section_syntax_indicator set, version 0, current, one section.
fn section(table_id: u8, extension: u16, body: &[u8]) -> Vec<u8> {
    // From transport_stream_id / program_number to the CRC.
    let length = 5 + body.len() + 4;
    let mut section = vec![
        table_id,
        0xB0 | ((length >> 8) & 0x0F) as u8,
        (length & 0xFF) as u8,
    ];
    section.extend_from_slice(&extension.to_be_bytes());
    // Reserved, version 0, current_next_indicator; section_number and last_section_number 0.
    section.extend_from_slice(&[0xC1, 0x00, 0x00]);
    section.extend_from_slice(body);
    let crc = crc32(&section);
    section.extend_from_slice(&crc.to_be_bytes());
    section
}

/// The bytes of a PES packet (Table 2-21): the optional header with the PTS (PTS_DTS_flags '10') and, with an
/// extension, the PES extension of PES_extension_flag_2 holding the stream_id_extension.
fn pes_bytes(pes: &Pes) -> Vec<u8> {
    let mut optional = Vec::new();
    if let Some(pts) = pes.pts {
        let pts = pts & 0x1_FFFF_FFFF;
        optional.extend_from_slice(&[
            0x21 | ((pts >> 29) & 0x0E) as u8,
            ((pts >> 22) & 0xFF) as u8,
            0x01 | ((pts >> 14) & 0xFE) as u8,
            ((pts >> 7) & 0xFF) as u8,
            0x01 | ((pts << 1) & 0xFE) as u8,
        ]);
    }
    if let Some(extension) = pes.extension {
        // PES_private_data_flag, pack_header_field_flag, program_packet_sequence_counter_flag and P-STD_buffer_flag
        // 0, reserved '111', PES_extension_flag_2 1; then marker_bit and PES_extension_field_length 1; then
        // stream_id_extension_flag 0 and the stream_id_extension.
        optional.extend_from_slice(&[0x0F, 0x81, extension & 0x7F]);
    }
    let flags = u8::from(pes.pts.is_some()) << 7 | u8::from(pes.extension.is_some());
    // '10', not scrambled, data_alignment_indicator set.
    let mut header = vec![0x84, flags, optional.len() as u8];
    header.extend_from_slice(&optional);
    let length = header.len() + pes.payload.len();
    let mut bytes = vec![0x00, 0x00, 0x01, pes.stream_id];
    bytes.extend_from_slice(&u16::try_from(length).unwrap_or(0).to_be_bytes());
    bytes.extend_from_slice(&header);
    bytes.extend_from_slice(&pes.payload);
    bytes
}

/// The source packets of a clip: its program association and program map sections, then each of `packets`, cut
/// into transport packets. `streams` are the program's elementary streams (PID, stream_type).
pub fn m2ts(streams: &[(u16, u8)], packets: &[Pes]) -> Vec<u8> {
    const PMT_PID: u16 = 0x0100;
    let mut out = Out::default();
    // Program 1 on the PMT's PID.
    let pat = section(
        0x00,
        1,
        &[0x00, 0x01, 0xE0 | (PMT_PID >> 8) as u8, PMT_PID as u8],
    );
    out.unit(0x0000, &[&[0x00][..], &pat].concat());
    // The PCR_PID 0x1FFF (no PCR), no program descriptors.
    let mut body = vec![0xFF, 0xFF, 0xF0, 0x00];
    for (pid, stream_type) in streams {
        body.extend_from_slice(&[
            *stream_type,
            0xE0 | (pid >> 8) as u8,
            *pid as u8,
            0xF0,
            0x00,
        ]);
    }
    let pmt = section(0x02, 1, &body);
    out.unit(PMT_PID, &[&[0x00][..], &pmt].concat());
    for pes in packets {
        out.unit(pes.pid, &pes_bytes(pes));
    }
    out.bytes
}

/// The source packets written so far and each PID's continuity counter.
#[derive(Default)]
struct Out {
    bytes: Vec<u8>,
    counters: std::collections::HashMap<u16, u8>,
}

impl Out {
    /// `data` (a PES packet, or a section behind its pointer_field) in transport packets of `pid`, the first with
    /// payload_unit_start_indicator set.
    fn unit(&mut self, pid: u16, data: &[u8]) {
        let mut rest = data;
        let mut first = true;
        while first || !rest.is_empty() {
            let counter = self.counters.entry(pid).or_insert(0);
            let take = rest.len().min(184);
            let (now, later) = rest.split_at(take);
            // TP_extra_header: copy_permission_indicator 0 and an arrival_time_stamp that grows.
            let arrival = (self.bytes.len() / 192) as u32 * 600;
            self.bytes
                .extend_from_slice(&(arrival & 0x3FFF_FFFF).to_be_bytes());
            let start = if first { 0x40 } else { 0x00 };
            self.bytes
                .extend_from_slice(&[0x47, start | ((pid >> 8) & 0x1F) as u8, pid as u8]);
            if take == 184 {
                self.bytes.push(0x10 | *counter);
            } else {
                // An adaptation field of stuffing bytes before the payload.
                let field = 183 - take;
                self.bytes.push(0x30 | *counter);
                self.bytes.push(field as u8);
                if field > 0 {
                    self.bytes.push(0x00);
                    self.bytes
                        .extend(std::iter::repeat_n(0xFF, field.saturating_sub(1)));
                }
            }
            self.bytes.extend_from_slice(now);
            *counter = (*counter + 1) & 0x0F;
            rest = later;
            first = false;
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::{Pes, crc32, m2ts, pes_bytes};

    #[test]
    fn the_crc_is_annex_as() {
        // The check value of this CRC (the CRC of the ASCII digits 1 to 9).
        assert_eq!(crc32(b"123456789"), 0x0376_E6E7);
    }

    #[test]
    fn a_pes_packet_with_an_extension_reads_back() {
        let pes = Pes {
            pid: 0x1100,
            stream_id: 0xFD,
            extension: Some(0x41),
            pts: Some(0x1_2345_6789),
            payload: vec![0xAB; 10],
        };
        let bytes = pes_bytes(&pes);
        assert_eq!(&bytes[..4], &[0, 0, 1, 0xFD]);
        assert_eq!(
            usize::from(u16::from_be_bytes([bytes[4], bytes[5]])),
            bytes.len() - 6
        );
        // PTS and PES extension; eight bytes of header data.
        assert_eq!(&bytes[6..9], &[0x84, 0x81, 8]);
        let pts = (u64::from(bytes[9] >> 1) & 0x07) << 30
            | u64::from(bytes[10]) << 22
            | u64::from(bytes[11] >> 1) << 15
            | u64::from(bytes[12]) << 7
            | u64::from(bytes[13] >> 1);
        assert_eq!(pts, 0x1_2345_6789);
        assert_eq!(&bytes[14..17], &[0x0F, 0x81, 0x41]);
        assert_eq!(&bytes[17..], &[0xAB; 10]);
    }

    #[test]
    fn every_source_packet_is_whole() {
        let packets: Vec<Pes> = [1usize, 170, 171, 172, 184, 500]
            .iter()
            .map(|size| Pes {
                pid: 0x1100,
                stream_id: 0xFD,
                extension: Some(0x41),
                pts: Some(900),
                payload: vec![0x55; *size],
            })
            .collect();
        let stream = m2ts(&[(0x1100, 0x83)], &packets);
        assert_eq!(stream.len() % 192, 0);
        for packet in stream.chunks(192) {
            assert_eq!(packet[4], 0x47);
        }
    }
}
