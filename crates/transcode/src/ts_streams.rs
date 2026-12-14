//! The stream types a transport stream's programme lists, from its first few megabytes (M6.429).
//!
//! Whether a `.m2ts` / `.ts` could go on a DVD as it is (MPEG-2 video) was asked of its index, and the index reads
//! the whole file: minutes for a Blu-ray's clips of ten gigabytes, before a timeline of them could even be shown.
//! The programme map table near the start says which streams the file has, so a file without MPEG-2 video is
//! answered at once. ISO/IEC 13818-1 2.4.3 (transport packets), 2.4.4.3 (the programme association table) and
//! 2.4.4.8 (the programme map table): the same tables DiscCraft's own multiplexers write.

use std::io::Read;
use std::path::Path;

use crate::Answers;

/// How much of the file is looked through for the tables.
pub(crate) const HEAD_BYTES: u64 = 4 * 1024 * 1024;
/// What of it shows whether it has transport packets at all ([`packet_layout`]).
const PACKETS_SEEN: u64 = 4096;
/// A transport packet's sync byte.
const SYNC: u8 = 0x47;
/// The most bytes one table section holds (a 12-bit length).
const MAX_SECTION: usize = 4096;

/// The stream types of the first programme of the transport stream at `path` (0x01 / 0x02 MPEG video, 0x1B H.264,
/// 0x80 LPCM, 0x81 AC-3, ...), in the order the table lists them; `None` for a file that is not a transport stream
/// or whose tables are not in its first megabytes.
#[must_use]
pub fn ts_stream_types(path: &Path) -> Option<Vec<u8>> {
    static KNOWN: Answers<(), Option<Vec<u8>>> = Answers::new();
    KNOWN
        .of(path, (), || Some(stream_types(&head_of(path)?)))
        .flatten()
}

/// The bytes of the file `path` that are looked through for the tables; `None` when it cannot be read.
pub(crate) fn head_of(path: &Path) -> Option<Vec<u8>> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut head = Vec::new();
    let _ = file
        .by_ref()
        .take(PACKETS_SEEN)
        .read_to_end(&mut head)
        .ok()?;
    // (Most files asked about are something else: the rest of the head is read of a transport stream only.)
    if packet_layout(&head).is_some() {
        let _ = file
            .take(HEAD_BYTES - PACKETS_SEEN)
            .read_to_end(&mut head)
            .ok()?;
    }
    Some(head)
}

/// [`ts_stream_types`] of the bytes of a file's head.
fn stream_types(head: &[u8]) -> Option<Vec<u8>> {
    Some(
        programme(head)?
            .1
            .into_iter()
            .map(|(kind, _)| kind)
            .collect(),
    )
}

/// The PIDs of the sound streams of the transport stream at `path` that the media reader reads, in the order it
/// numbers them (M6.901): the programme map table's, whatever their PIDs. It reads MPEG audio (0x03, 0x04), AAC (0x0F),
/// a Blu-ray's LPCM (0x80), Dolby Digital (0x81) and Dolby Digital Plus (0x84, 0x87, 0xA1), and passes over DTS and
/// Dolby TrueHD. `None` as for [`ts_stream_types`].
#[must_use]
pub fn ts_sound_pids(path: &Path) -> Option<Vec<u16>> {
    static KNOWN: Answers<(), Option<Vec<u16>>> = Answers::new();
    KNOWN
        .of(path, (), || Some(sound_pids(&head_of(path)?)))
        .flatten()
}

/// [`ts_sound_pids`] of the bytes of a file's head.
fn sound_pids(head: &[u8]) -> Option<Vec<u16>> {
    Some(
        programme(head)?
            .1
            .into_iter()
            .filter(|(kind, _)| {
                matches!(kind, 0x03 | 0x04 | 0x0F | 0x80 | 0x81 | 0x84 | 0x87 | 0xA1)
            })
            .map(|(_, pid)| pid)
            .collect(),
    )
}

/// Where a file's head of transport packets starts and how long each is: 188 bytes, or a Blu-ray's 192 (four
/// bytes in front of each); `None` when it is not one.
pub(crate) fn packet_layout(head: &[u8]) -> Option<(usize, usize)> {
    let synced = |first: usize, size: usize| {
        (0..3).all(|n| head.get(first + n * size).copied() == Some(SYNC))
    };
    if synced(0, 188) {
        Some((0, 188))
    } else if synced(4, 192) {
        Some((4, 192))
    } else {
        None
    }
}

/// The 188-byte transport packets of a file's head laid out as [`packet_layout`] says.
pub(crate) fn packets(head: &[u8], (first, size): (usize, usize)) -> impl Iterator<Item = &[u8]> {
    head.get(first..)
        .unwrap_or_default()
        .chunks(size)
        .filter_map(|chunk| chunk.get(..188))
}

/// A transport packet's PID and payload (2.4.3.2, after its adaptation field); `None` for one without a payload.
pub(crate) fn payload(packet: &[u8]) -> Option<(u16, &[u8])> {
    let (&[_, b1, b2, b3], rest) = packet.split_first_chunk::<4>()?;
    let control = (b3 >> 4) & 0b11;
    if control & 0b01 == 0 {
        return None;
    }
    let payload = if control & 0b10 != 0 {
        let length = usize::from(*rest.first()?);
        rest.get(1 + length..)?
    } else {
        rest
    };
    Some(((u16::from(b1 & 0x1F) << 8) | u16::from(b2), payload))
}

/// What the packetized elementary stream packet `pes` carries, as far as its bytes go: what follows its header (ISO/IEC
/// 13818-1, 2.4.3.6: the start code, the stream's id, the length, two bytes of flags, and the length of what else is in
/// the header). `None` when it does not start with one.
pub(crate) fn pes_payload(pes: &[u8]) -> Option<&[u8]> {
    let header = usize::from(*pes.get(8)?);
    pes.starts_with(&[0, 0, 1])
        .then(|| pes.get(9 + header..))
        .flatten()
}

/// The packet layout of a file's head and the streams of its first programme: each one's stream type and PID, in
/// the order the programme map table lists them.
pub(crate) fn programme(head: &[u8]) -> Option<((usize, usize), Vec<(u8, u16)>)> {
    let (layout, streams) = programme_map(head)?;
    let streams = streams.into_iter().map(|(kind, pid, _)| (kind, pid));
    Some((layout, streams.collect()))
}

/// A stream as a programme map table lists it: its type, its PID and its descriptors.
pub(crate) type MappedStream = (u8, u16, Vec<u8>);

/// [`programme`] with what the table says of each stream.
pub(crate) fn programme_map(head: &[u8]) -> Option<((usize, usize), Vec<MappedStream>)> {
    let layout = packet_layout(head)?;
    let pat = section(packets(head, layout), 0)?;
    // The PAT's programmes: number (2), PID (2); number 0 is the network PID.
    let entries = pat.get(8..pat.len().checked_sub(4)?)?;
    let pmt_pid = entries
        .as_chunks::<4>()
        .0
        .iter()
        .find_map(|&[a, b, c, d]| {
            let number = u16::from_be_bytes([a, b]);
            let pid = u16::from_be_bytes([c, d]) & 0x1FFF;
            (number != 0).then_some(pid)
        })?;
    let pmt = section(packets(head, layout), pmt_pid)?;
    if pmt.first() != Some(&0x02) {
        return None;
    }
    // After the fixed 12 bytes and the programme descriptors: stream type (1), PID (2), ES info length (2) and
    // its descriptors, up to the CRC.
    let info = usize::from(u16::from_be_bytes([*pmt.get(10)?, *pmt.get(11)?]) & 0x0FFF);
    let end = pmt.len().checked_sub(4)?;
    let mut at = 12usize.checked_add(info)?;
    let mut streams = Vec::new();
    while at.checked_add(5)? <= end {
        let pid = u16::from_be_bytes([*pmt.get(at + 1)?, *pmt.get(at + 2)?]) & 0x1FFF;
        let es_info =
            usize::from(u16::from_be_bytes([*pmt.get(at + 3)?, *pmt.get(at + 4)?]) & 0x0FFF);
        let descriptors = at + 5..at.checked_add(5)?.checked_add(es_info)?;
        let kind = *pmt.get(at)?;
        at = descriptors.end;
        // (One that says more than there is has none to read.)
        let descriptors = pmt.get(descriptors).unwrap_or_default().to_vec();
        streams.push((kind, pid, descriptors));
    }
    Some((layout, streams))
}

/// The first whole table section carried on `pid`: from the packet that starts it (after its pointer field), as long
/// as its section length says, across packets.
fn section<'a>(packets: impl Iterator<Item = &'a [u8]>, pid: u16) -> Option<Vec<u8>> {
    let mut collected: Option<Vec<u8>> = None;
    for packet in packets {
        let (&[sync, b1, b2, b3], rest) = packet.split_first_chunk::<4>()?;
        if sync != SYNC || ((u16::from(b1 & 0x1F) << 8) | u16::from(b2)) != pid {
            continue;
        }
        let control = (b3 >> 4) & 0b11;
        if control & 0b01 == 0 {
            continue;
        }
        let payload = if control & 0b10 != 0 {
            let length = usize::from(*rest.first()?);
            rest.get(1 + length..)?
        } else {
            rest
        };
        let start = b1 & 0x40 != 0;
        match (&mut collected, start) {
            (None, true) => {
                let pointer = usize::from(*payload.first()?);
                collected = Some(payload.get(1 + pointer..)?.to_vec());
            }
            (Some(bytes), false) => bytes.extend_from_slice(payload),
            (Some(_), true) | (None, false) => {}
        }
        if let Some(bytes) = &collected
            && bytes.len() >= 3
        {
            let length = usize::from(u16::from_be_bytes([*bytes.get(1)?, *bytes.get(2)?]) & 0x0FFF);
            if length > MAX_SECTION {
                return None;
            }
            if bytes.len() >= 3 + length {
                return bytes.get(..3 + length).map(<[u8]>::to_vec);
            }
        }
    }
    None
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::stream_types;

    /// One transport packet of `pid` carrying a table section that starts in it.
    fn packet(pid: u16, section: &[u8]) -> Vec<u8> {
        let mut packet = vec![
            0x47,
            0x40 | ((pid >> 8) as u8 & 0x1F),
            (pid & 0xFF) as u8,
            0x10,
            0x00,
        ];
        packet.extend_from_slice(section);
        packet.resize(188, 0xFF);
        packet
    }

    /// A section: table id, length, the body, and four bytes standing for the CRC.
    fn table(id: u8, body: &[u8]) -> Vec<u8> {
        let length = body.len() + 4;
        let mut section = vec![
            id,
            0xB0 | ((length >> 8) as u8 & 0x0F),
            (length & 0xFF) as u8,
        ];
        section.extend_from_slice(body);
        section.extend_from_slice(&[0, 0, 0, 0]);
        section
    }

    fn stream(types: &[(u8, u16)], extra: usize) -> Vec<u8> {
        let pat = table(0x00, &[0, 1, 0xC1, 0, 0, 0, 1, 0xE1, 0x00]);
        let mut body = vec![0, 1, 0xC1, 0, 0, 0xF0, 0x01, 0xF0, 0x00];
        for (kind, pid) in types {
            body.extend_from_slice(&[
                *kind,
                0xE0 | (pid >> 8) as u8,
                (pid & 0xFF) as u8,
                0xF0,
                0x00,
            ]);
        }
        let pmt = table(0x02, &body);
        let mut out = Vec::new();
        for raw in [packet(0, &pat), packet(0x100, &pmt), packet(0x1011, &[])] {
            // A Blu-ray's four bytes in front, when asked.
            out.extend(std::iter::repeat_n(0u8, extra));
            out.extend(raw);
        }
        out
    }

    #[test]
    fn the_programmes_stream_types_are_read_from_the_head() {
        let types = [
            (0x1B, 0x1011),
            (0x80, 0x1100),
            (0x86, 0x1101),
            (0x90, 0x1200),
        ];
        assert_eq!(
            stream_types(&stream(&types, 0)),
            Some(vec![0x1B, 0x80, 0x86, 0x90])
        );
        assert_eq!(
            stream_types(&stream(&types, 4)),
            Some(vec![0x1B, 0x80, 0x86, 0x90])
        );
        assert_eq!(
            stream_types(&stream(&[(0x02, 0x1011)], 0)),
            Some(vec![0x02])
        );
        // M6.901: the sound streams the reader numbers, in the table's order, not their PIDs'.
        let mixed = [
            (0x1B, 0x1011),
            (0x82, 0x1103),
            (0x81, 0x1102),
            (0x83, 0x1101),
            (0x84, 0x1104),
            (0x80, 0x1100),
            (0x90, 0x1200),
        ];
        assert_eq!(
            super::sound_pids(&stream(&mixed, 4)),
            Some(vec![0x1102, 0x1104, 0x1100])
        );
        assert_eq!(super::sound_pids(b"not a TS"), None);
        // Not a transport stream, or cut off before its tables: no answer.
        assert_eq!(stream_types(b"\x00\x00\x01\xBA not a TS"), None);
        let whole = stream(&types, 0);
        for cut in 0..whole.len() {
            let _ = stream_types(&whole[..cut]);
        }
    }
}
