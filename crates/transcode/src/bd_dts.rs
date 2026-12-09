//! A Blu-ray playlist's DTS sound taken out as a `.dts` of its core frames (M6.591), so that importing a Blu-ray brings
//! its DTS soundtracks in as audio tracks: a DVD and a Blu-ray both carry DTS core frames as they are (M13.9, M6.348).
//!
//! On a Blu-ray a DTS stream (stream_type 0x82) is core frames, and a DTS-HD one (0x85 High Resolution, 0x86 Master
//! Audio) is access units of a core frame and its extension substream behind it; each PES packet holds one access
//! unit, its core first. The core frame is what every DTS decoder plays (a DVD player's, and a Blu-ray player's when it
//! leaves the extension): its header (ETSI TS 102 114 V1.2.1, clause 5.3: the sync word 7FFE8001, then FTYPE, SHORT,
//! CPF, NBLKS and FSIZE, the frame's bytes less one) tells where it ends, and the rest of the packet (the extension
//! substream, clause 7) is left out.
//!
//! The frames are laid on the timeline as [`crate::bd_audio`] lays them (M6.736 shares it with the Dolby Digital of
//! a Dolby TrueHD stream).

use std::ops::Range;
use std::path::Path;

use crate::bd_audio::Frames;
use crate::{BdSubtitlePart, TranscodeError};

/// The sync word of a core frame (16-bit big-endian form).
const CORE_SYNC: [u8; 4] = [0x7F, 0xFE, 0x80, 0x01];
/// The bytes of a core frame header read here (the sync word and FTYPE to SFREQ).
const HEADER_BYTES: usize = 9;
/// The smallest core frame (FSIZE is at least 95).
const MIN_FRAME: usize = 96;

/// A DTS stream's core frames, as [`crate::bd_audio`] takes them out.
const DTS: Frames = Frames {
    name: "DTS core",
    extension: "dts",
    of_unit: unit_frames,
    form: stream_form,
    // A three-hour core at 1,509.75 kbit/s is about 2 GB.
    max_bytes: 8 << 30,
};

/// What one core frame header says: its bytes and how long it plays (90 kHz).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Core {
    len: usize,
    ticks: i64,
}

/// Table 5.5 of ETSI TS 102 114: the sampling frequency by `SFREQ`.
fn sample_rate(code: u8) -> Option<u32> {
    match code {
        1 => Some(8_000),
        2 => Some(16_000),
        3 => Some(32_000),
        6 => Some(11_025),
        7 => Some(22_050),
        8 => Some(44_100),
        11 => Some(12_000),
        12 => Some(24_000),
        13 => Some(48_000),
        _ => None,
    }
}

/// The core frame header at the start of `data`: FSIZE (bits 46 to 59 after the sync word's start) gives its bytes,
/// NBLKS (bits 39 to 45) its blocks of 32 samples, SFREQ (bits 66 to 69) its sampling frequency.
fn core_header(data: &[u8]) -> Option<Core> {
    let [s0, s1, s2, s3, b4, b5, b6, b7, b8] =
        <[u8; HEADER_BYTES]>::try_from(data.get(..HEADER_BYTES)?).ok()?;
    if [s0, s1, s2, s3] != CORE_SYNC {
        return None;
    }
    let blocks = ((u32::from(b4) & 0x01) << 6 | u32::from(b5) >> 2) + 1;
    let len = ((usize::from(b5) & 0x03) << 12 | usize::from(b6) << 4 | usize::from(b7) >> 4) + 1;
    let rate = sample_rate((b8 >> 2) & 0x0F)?;
    if len < MIN_FRAME || blocks < 5 {
        return None;
    }
    let ticks = i64::from(blocks * 32) * 90_000 / i64::from(rate);
    Some(Core { len, ticks })
}

/// What makes two core frames one stream: their blocks (NBLKS) and sampling frequency (SFREQ).
fn stream_form(frame: &[u8]) -> Option<u32> {
    let [_, _, _, _, b4, b5, _, _, b8] =
        <[u8; HEADER_BYTES]>::try_from(frame.get(..HEADER_BYTES)?).ok()?;
    Some(u32::from((b4 & 0x01) << 6 | b5 >> 2) << 8 | u32::from((b8 >> 2) & 0x0F))
}

/// The frames of an access unit (one PES packet's payload): the core frame it starts with, and how long it plays;
/// none when it has none. A unit that does not start with one is searched for the first sync word whose header reads.
/// The rest of the unit (the extension substream) is left out.
fn unit_frames(payload: &[u8]) -> Vec<(Range<usize>, i64)> {
    let mut at = 0usize;
    while at.saturating_add(HEADER_BYTES) <= payload.len() {
        let Some(found) = payload
            .get(at..)
            .and_then(|rest| rest.windows(4).position(|window| window == CORE_SYNC))
        else {
            break;
        };
        let start = at.saturating_add(found);
        if let Some(core) = payload.get(start..).and_then(core_header) {
            let end = start.saturating_add(core.len);
            if end > payload.len() {
                break;
            }
            return vec![(start..end, core.ticks)];
        }
        at = start.saturating_add(1);
    }
    Vec::new()
}

/// Takes the DTS stream on PID `pid` of a playlist's `parts` (in play order) out of their clips into `out` as a
/// `.dts` of its core frames, the first playing at the timeline's start (M6.591). Gives the frames written.
///
/// # Errors
///
/// [`TranscodeError::Unsupported`] when the stream holds no core frames (a DTS-HD stream without a core); else when a
/// clip cannot be read, the frames are not one DTS stream, `go_on` stopped it, or the file cannot be written.
pub fn extract_bd_dts(
    parts: &[BdSubtitlePart],
    pid: u16,
    out: &Path,
    go_on: &dyn Fn() -> bool,
) -> Result<usize, TranscodeError> {
    crate::bd_audio::extract(parts, pid, out, go_on, &DTS)
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::{core_header, unit_frames};

    /// A core frame of `len` bytes: 48 kHz, 512 samples (NBLKS 15), stereo, 1,509.75 kbit/s.
    fn core(len: usize, fill: u8) -> Vec<u8> {
        let size = u64::try_from(len).unwrap() - 1;
        // FTYPE 1, SHORT 31, CPF 0, NBLKS 15, FSIZE, AMODE 2, SFREQ 13, RATE 24, then zeros.
        let mut bits = 1u64;
        for (value, width) in [
            (31, 5),
            (0, 1),
            (15, 7),
            (size, 14),
            (2, 6),
            (13, 4),
            (24, 5),
        ] {
            bits = (bits << width) | value;
        }
        // 43 bits after the sync word, padded to 48.
        bits <<= 5;
        let mut frame = vec![0x7F, 0xFE, 0x80, 0x01];
        frame.extend_from_slice(&bits.to_be_bytes()[2..]);
        frame.resize(len, fill);
        frame
    }

    #[test]
    fn a_core_frames_header_gives_its_size_and_length() {
        let frame = core(2012, 0x11);
        let header = core_header(&frame).unwrap();
        assert_eq!(header.len, 2012);
        // 512 samples at 48 kHz: 960 ticks of 90 kHz.
        assert_eq!(header.ticks, 960);
        assert!(core_header(&frame[1..]).is_none());
    }

    #[test]
    fn a_dts_hd_access_unit_gives_its_core_alone() {
        // A core, then an extension substream (its sync word 64582025) that happens to hold the core's sync word.
        let mut unit = core(1000, 0x22);
        unit.extend_from_slice(&[0x64, 0x58, 0x20, 0x25, 0x00, 0x7F, 0xFE, 0x80, 0x01, 0x00]);
        unit.extend_from_slice(&[0x33; 3000]);
        let frames = unit_frames(&unit);
        assert_eq!(frames.len(), 1);
        let (range, ticks) = frames[0].clone();
        assert_eq!(&unit[range], &core(1000, 0x22)[..]);
        assert_eq!(ticks, 960);
        // A unit that starts with something else: its first core is found.
        let mut late = vec![0xAA; 7];
        late.extend_from_slice(&core(500, 0x44));
        let frames = unit_frames(&late);
        assert_eq!(&late[frames[0].0.clone()], &core(500, 0x44)[..]);
        assert!(unit_frames(&[0x7F, 0xFE, 0x80, 0x01, 0, 0]).is_empty());
        // A core cut short by the end of the unit is none.
        let whole = core(1000, 0x22);
        assert!(unit_frames(&whole[..999]).is_empty());
    }
}
