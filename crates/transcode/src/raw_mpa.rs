//! Whether MPEG audio (ISO/IEC 11172-3 and 13818-3, layers I to III) goes from mono to stereo or back on the way, as a
//! broadcast's sound does (M6.991). Its decoder gives each frame the channels it has; a file is one or the other by its
//! first frame, so the parts that were not were heard wrong: stereo after mono from its left channel alone, and mono after
//! stereo on the left only. Here frames over the whole of a file are looked at.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// How many places of a file are looked at.
const LOOKS: u64 = 256;
/// What is read at each: two frames of the longest (1,728 bytes: layer II, 384 kbit/s at 32 kHz) and the next one's header.
const READ: usize = 4096;

/// What a frame's header says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    /// The version, the layer and the sampling frequency, which are one file's: the header's bits of them.
    kind: [u8; 2],
    bytes: usize,
    pub(crate) mono: bool,
}

/// The frame header at the start of `bytes` (11172-3 2.4.1.3); `None` when there is none, or of a free format.
pub(crate) fn header(bytes: &[u8]) -> Option<Header> {
    const FIRST: [u32; 15] = [
        0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448,
    ];
    const SECOND: [u32; 15] = [
        0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384,
    ];
    const THIRD: [u32; 15] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ];
    // Of the lower sampling frequencies (13818-3 2.4.2.3).
    const LOW_FIRST: [u32; 15] = [
        0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256,
    ];
    const LOW: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let [sync, second, third, fourth] = *bytes.first_chunk::<4>()?;
    if sync != 0xFF || second & 0xE0 != 0xE0 {
        return None;
    }
    // 3: MPEG-1, 2: MPEG-2, 0: the extension to lower rates still.
    let version = (second >> 3) & 3;
    let layer = match (second >> 1) & 3 {
        3 => 1,
        2 => 2,
        1 => 3,
        _ => return None,
    };
    let (halves, rates) = match (version, layer) {
        (1, _) => return None,
        (3, 1) => (1, FIRST),
        (3, 2) => (1, SECOND),
        (3, _) => (1, THIRD),
        (_, 1) => (if version == 2 { 2 } else { 4 }, LOW_FIRST),
        _ => (if version == 2 { 2 } else { 4 }, LOW),
    };
    let bits = rates
        .get(usize::from(third >> 4))
        .filter(|rate| **rate > 0)?
        * 1000;
    let rate = [44_100, 48_000, 32_000].get(usize::from((third >> 2) & 3))? / halves;
    let padding = u32::from((third >> 1) & 1);
    let bytes = match layer {
        1 => (12 * bits / rate + padding) * 4,
        3 if version != 3 => 72 * bits / rate + padding,
        _ => 144 * bits / rate + padding,
    };
    Some(Header {
        kind: [second & 0xFE, third & 0x0C],
        bytes: usize::try_from(bytes).ok().filter(|bytes| *bytes > 4)?,
        mono: fourth >> 6 == 3,
    })
}

/// The first frame in `bytes` that another one like it follows (`like`: of the file's kind).
fn frame_in(bytes: &[u8], like: Option<[u8; 2]>) -> Option<Header> {
    (0..bytes.len()).find_map(|at| {
        let found = header(bytes.get(at..)?)?;
        let next = header(bytes.get(at.checked_add(found.bytes)?..)?)?;
        (next.kind == found.kind && like.is_none_or(|like| like == found.kind)).then_some(found)
    })
}

/// Whether the MPEG audio in `file`, `length` bytes long, has both frames of one channel and frames of two.
pub(crate) fn has_both(mut file: impl Read + Seek, length: u64) -> bool {
    let mut read = |at: u64| {
        let mut bytes = Vec::with_capacity(READ);
        file.seek(SeekFrom::Start(at)).ok()?;
        let _ = (&mut file).take(READ as u64).read_to_end(&mut bytes).ok()?;
        Some(bytes)
    };
    // An ID3v2 tag in front of it: its length is in seven bits of each of four bytes.
    let start = read(0)
        .and_then(|head| {
            let tag = head
                .first_chunk::<10>()
                .filter(|tag| tag.starts_with(b"ID3"))?;
            let size = tag
                .iter()
                .skip(6)
                .fold(0_u64, |size, byte| size << 7 | u64::from(byte & 0x7F));
            size.checked_add(10)
        })
        .unwrap_or(0);
    let Some(first) = read(start).and_then(|bytes| frame_in(&bytes, None)) else {
        return false;
    };
    let last = length.saturating_sub(start).saturating_sub(READ as u64);
    (1..=LOOKS).any(|look| {
        let at = u128::from(last) * u128::from(look) / u128::from(LOOKS);
        let at = start.saturating_add(u64::try_from(at).unwrap_or(u64::MAX));
        read(at)
            .and_then(|bytes| frame_in(&bytes, Some(first.kind)))
            .is_some_and(|frame| frame.mono != first.mono)
    })
}

/// Whether `path` is named as an MPEG audio file and [`has_both`]. The answer is remembered.
pub(crate) fn file_has_both(path: &Path) -> bool {
    const FACT: &str = "mono and stereo";
    let is_mpeg = path.extension().is_some_and(|extension| {
        ["mp2", "mpa", "mp3", "m2a", "mp1"]
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    });
    if !is_mpeg {
        return false;
    }
    if let Some(known) = crate::media_cache::fact(FACT, path) {
        return known == "1";
    }
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let length = file.metadata().map_or(0, |metadata| metadata.len());
    let answer = has_both(file, length);
    crate::media_cache::remember(FACT, path, if answer { "1" } else { "0" });
    answer
}

#[cfg(test)]
mod tests {
    use super::{has_both, header};
    use std::io::Cursor;

    /// A frame of nothing after its header.
    fn frame(of: [u8; 4], bytes: usize) -> Vec<u8> {
        let mut frame = of.to_vec();
        frame.resize(bytes, 0);
        frame
    }

    #[test]
    fn headers_tell_how_long_a_frame_is() {
        let bytes = |of: [u8; 4]| header(&of).map(|header| (header.bytes, header.mono));
        // Layer II at 48 kHz, 192 kbit/s stereo and 96 kbit/s mono; at 24 kHz, 64 kbit/s.
        assert_eq!(bytes([0xFF, 0xFD, 0xA4, 0x00]), Some((576, false)));
        assert_eq!(bytes([0xFF, 0xFD, 0x64, 0xC0]), Some((288, true)));
        assert_eq!(bytes([0xFF, 0xF5, 0x84, 0x00]), Some((384, false)));
        // Layer III at 44.1 kHz, 128 kbit/s, padded; layer I at 48 kHz, 384 kbit/s.
        assert_eq!(bytes([0xFF, 0xFB, 0x92, 0x00]), Some((418, false)));
        assert_eq!(bytes([0xFF, 0xFF, 0xC4, 0x00]), Some((384, false)));
        // No sync, a layer and a rate that are not there, the free format.
        for none in [
            [0xFE, 0xFD, 0xA4, 0],
            [0xFF, 0xF9, 0xA4, 0],
            [0xFF, 0xFD, 0xAC, 0],
            [0xFF, 0xFD, 0x04, 0],
        ] {
            assert_eq!(bytes(none), None, "{none:?}");
        }
    }

    #[test]
    fn a_change_is_found_wherever_it_is() {
        let stereo = frame([0xFF, 0xFD, 0xA4, 0x00], 576);
        let mono = frame([0xFF, 0xFD, 0x64, 0xC0], 288);
        let both = |parts: &[(&[u8], usize)]| {
            let bytes: Vec<u8> = parts
                .iter()
                .flat_map(|(frame, count)| frame.repeat(*count))
                .collect();
            let length = bytes.len() as u64;
            has_both(Cursor::new(bytes), length)
        };
        assert!(!both(&[(&stereo, 2000)]) && !both(&[(&mono, 2000)]));
        assert!(both(&[(&stereo, 500), (&mono, 40), (&stereo, 1500)]));
        assert!(both(&[(&mono, 1000), (&stereo, 20)]));
        let tag = [&b"ID3\x04\x00\x00\x00\x00\x07\x76"[..], &[0xFF; 1014]].concat();
        assert!(both(&[(&tag, 1), (&mono, 300), (&stereo, 300)]));
        assert!(!both(&[(b"nothing at all", 1000)]) && !both(&[]));
    }
}
