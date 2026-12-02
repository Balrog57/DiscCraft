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
//! Each part (a play item) gives the frames whose time falls in its span, laid one after another from the timeline's
//! start: at a join a frame is left out where the frames before already cover its time, and the first frame is the one
//! that plays at the part's start. A DTS track is not moved or padded (DiscCraft does not make DTS frames), so sound
//! that starts after its picture starts with it.

use std::io::Write;
use std::path::Path;

use craft_media::ReadSeekSource;
use craft_media::mpegts::{File, StreamId};

use crate::{BdSubtitlePart, TranscodeError};

/// The sync word of a core frame (16-bit big-endian form).
const CORE_SYNC: [u8; 4] = [0x7F, 0xFE, 0x80, 0x01];
/// The bytes of a core frame header read here (the sync word and FTYPE to SFREQ).
const HEADER_BYTES: usize = 9;
/// The smallest core frame (FSIZE is at least 95).
const MIN_FRAME: usize = 96;
/// The most units read from one clip's stream.
const MAX_UNITS: usize = 20_000_000;
/// The largest `.dts` written (a three-hour core at 1,509.75 kbit/s is about 2 GB).
const MAX_BYTES: u64 = 8 << 30;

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
fn stream_form(frame: &[u8]) -> Option<(u8, u8)> {
    let [_, _, _, _, b4, b5, _, _, b8] =
        <[u8; HEADER_BYTES]>::try_from(frame.get(..HEADER_BYTES)?).ok()?;
    Some(((b4 & 0x01) << 6 | b5 >> 2, (b8 >> 2) & 0x0F))
}

/// The core frame an access unit (one PES packet's payload) starts with, and how long it plays; `None` when it has
/// none. A unit that does not start with one is searched for the first sync word whose header reads.
fn unit_core(payload: &[u8]) -> Option<(&[u8], i64)> {
    let mut at = 0usize;
    while at.checked_add(HEADER_BYTES)? <= payload.len() {
        let rest = payload.get(at..)?;
        let found = rest.windows(4).position(|window| window == CORE_SYNC)?;
        let start = at.checked_add(found)?;
        if let Some(core) = core_header(payload.get(start..)?) {
            let frame = payload.get(start..start.checked_add(core.len)?)?;
            return Some((frame, core.ticks));
        }
        at = start.checked_add(1)?;
    }
    None
}

/// Which of a part's frames go on (by their place in `frames`: their time on the clip and how long they play), laid
/// from `out` (90 kHz on the timeline, where the frames before end): those from the one playing at the part's start
/// (or at `out`, past it) to the last that starts before the part's end. Gives them and where they end.
fn kept_frames(
    frames: &[(i64, i64)],
    part: (i64, i64, i64),
    out: Option<i64>,
) -> (Vec<usize>, Option<i64>) {
    let (from, to, at) = part;
    let mut kept = Vec::new();
    let mut end = out;
    for (index, (pts, ticks)) in frames.iter().enumerate() {
        let half = ticks / 2;
        // Where this frame plays on the timeline.
        let place = pts.saturating_sub(from).saturating_add(at);
        let starts_in = *pts > from.saturating_sub(half) && *pts < to.saturating_sub(half);
        let after = end.is_none_or(|end| place > end.saturating_sub(half));
        if starts_in && after {
            kept.push(index);
            let laid = end.unwrap_or(place.max(0));
            end = Some(laid.saturating_add(*ticks));
        }
    }
    (kept, end)
}

/// Reads the core frames of stream `stream` of a clip (its units' payloads), with their times.
fn clip_cores(
    file: &File,
    source: &ReadSeekSource<std::fs::File>,
    stream: usize,
    (from, to): (i64, i64),
    go_on: &dyn Fn() -> bool,
) -> Result<Option<Vec<(Vec<u8>, i64, i64)>>, String> {
    let Some(units) = file.streams.get(stream).map(|stream| &stream.units) else {
        return Ok(Some(Vec::new()));
    };
    let mut cores = Vec::new();
    let mut last = None::<(i64, i64)>;
    for (index, unit) in units.iter().enumerate().take(MAX_UNITS) {
        if index % 4096 == 0 && !go_on() {
            return Ok(None);
        }
        // A unit without a time follows the one before it.
        let pts = match (unit.pts, last) {
            (Some(pts), _) => pts,
            (None, Some((pts, ticks))) => pts.saturating_add(ticks),
            (None, None) => continue,
        };
        // Past the part's span (a frame's length after its end): nothing more.
        if pts >= to.saturating_add(90_000) {
            break;
        }
        if pts < from.saturating_sub(90_000) {
            last = Some((pts, 0));
            continue;
        }
        let payload = file
            .read_unit(source, stream, index)
            .map_err(|error| error.to_string())?;
        if let Some((frame, ticks)) = unit_core(&payload) {
            cores.push((frame.to_vec(), pts, ticks));
            last = Some((pts, ticks));
        }
    }
    Ok(Some(cores))
}

/// Takes the DTS stream on PID `pid` of a playlist's `parts` (in play order) out of their clips into `out` as a
/// `.dts` of its core frames, the first playing at the timeline's start (M6.591). Gives the frames written.
///
/// # Errors
///
/// When a clip cannot be read, the stream holds no core frames (a DTS-HD stream without a core), the frames are not
/// one DTS stream, `go_on` stopped it, or the file cannot be written.
pub fn extract_bd_dts(
    parts: &[BdSubtitlePart],
    pid: u16,
    out: &Path,
    go_on: &dyn Fn() -> bool,
) -> Result<usize, TranscodeError> {
    let fail = |message: String| TranscodeError::Decode(format!("{}: {message}", out.display()));
    let stopped = || fail("stopped".to_owned());
    let partial = out.with_extension("dts.part");
    let created = std::fs::File::create(&partial).map_err(|error| fail(error.to_string()))?;
    let mut writer = std::io::BufWriter::with_capacity(1 << 20, created);
    let mut written = 0usize;
    let mut bytes = 0u64;
    let mut form: Option<(u8, u8)> = None;
    let mut end: Option<i64> = None;
    let result = (|| -> Result<(), TranscodeError> {
        for part in parts {
            if !go_on() {
                return Err(stopped());
            }
            let (source, file) = crate::ts_index::open(&part.file).ok_or_else(|| {
                fail(format!("{} is not a transport stream", part.file.display()))
            })?;
            // A clip without the stream (a play item that lists none) adds nothing.
            let Some(stream) = file
                .streams
                .iter()
                .position(|stream| matches!(stream.id, StreamId::Pid(found) if found == pid))
            else {
                continue;
            };
            let Some(cores) =
                clip_cores(&file, &source, stream, (part.from, part.to), go_on).map_err(fail)?
            else {
                return Err(stopped());
            };
            let times: Vec<(i64, i64)> =
                cores.iter().map(|(_, pts, ticks)| (*pts, *ticks)).collect();
            let (kept, laid_end) = kept_frames(&times, (part.from, part.to, part.at), end);
            end = laid_end;
            for index in kept {
                let Some((frame, _, _)) = cores.get(index) else {
                    continue;
                };
                // Every frame is of the same stream as the first (its blocks and sampling frequency).
                let this = stream_form(frame);
                if *form.get_or_insert(this.unwrap_or_default()) != this.unwrap_or_default() {
                    return Err(fail("the DTS frames change their format".to_owned()));
                }
                bytes = bytes.saturating_add(u64::try_from(frame.len()).unwrap_or(u64::MAX));
                if bytes > MAX_BYTES {
                    return Err(fail("the DTS stream is too large".to_owned()));
                }
                writer
                    .write_all(frame)
                    .map_err(|error| fail(error.to_string()))?;
                written += 1;
            }
        }
        if written == 0 {
            return Err(fail(format!(
                "the stream {pid:#06x} holds no DTS core frames"
            )));
        }
        writer.flush().map_err(|error| fail(error.to_string()))
    })();
    drop(writer);
    if let Err(error) = result {
        let _ = std::fs::remove_file(&partial);
        return Err(error);
    }
    std::fs::rename(&partial, out).map_err(|error| fail(error.to_string()))?;
    Ok(written)
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::{core_header, kept_frames, unit_core};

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
        let (frame, ticks) = unit_core(&unit).unwrap();
        assert_eq!(frame, &core(1000, 0x22)[..]);
        assert_eq!(ticks, 960);
        // A unit that starts with something else: its first core is found.
        let mut late = vec![0xAA; 7];
        late.extend_from_slice(&core(500, 0x44));
        assert_eq!(unit_core(&late).unwrap().0, &core(500, 0x44)[..]);
        assert!(unit_core(&[0x7F, 0xFE, 0x80, 0x01, 0, 0]).is_none());
    }

    #[test]
    fn the_frames_of_joined_parts_keep_their_time() {
        // Frames of 960 ticks from 0 on a clip; the part plays 4,000 to 10,000 and lies at 0 on the timeline.
        let frames: Vec<(i64, i64)> = (0..20).map(|n| (n * 960, 960)).collect();
        let (kept, end) = kept_frames(&frames, (4_000, 10_000, 0), None);
        // The frame playing at 4,000 (3,840) to the last starting before the end (9,600 is not: 9,600 > 9,520).
        assert_eq!(kept, [4, 5, 6, 7, 8, 9]);
        assert_eq!(end, Some(6 * 960));
        // The next part, from 2,000 on another clip, laid where the first ends (6,000 on the timeline): its
        // frames from the one that plays at its own start, none twice.
        let (kept, end) = kept_frames(&frames, (2_000, 5_000, 6_000), end);
        assert_eq!(kept, [2, 3, 4]);
        assert_eq!(end, Some(9 * 960));
    }
}
