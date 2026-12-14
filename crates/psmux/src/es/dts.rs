//! DTS Coherent Acoustics core frames (ETSI TS 102 114 V1.2.1, clause 5.3: the frame header).
//!
//! Only what repackaging needs is read: where each frame starts and ends, how long it plays, and what the stream
//! says of itself (sampling frequency, channels, bit rate). The audio data is not decoded.
//!
//! M6.1040: the core frames of DTS as files have it ([`Cores`]: with DTS-HD's extension substreams behind them, V1.4.1
//! clause 7.4, and whatever else stands between), and a frame of silence of the same form ([`silent_frame`], V1.2.1
//! clauses 5.3 to 5.5 and annex D).

use super::{Ac3Frame, EsError};
use std::ops::Range;

/// The sync word of a core frame in its 16-bit big-endian form (the form a DVD carries).
const SYNC: [u8; 4] = [0x7F, 0xFE, 0x80, 0x01];
/// The bytes of a frame that hold the sync word and the header fields read here (55 bits after the sync word).
const HEADER_BYTES: usize = 11;
/// The most frames taken from one stream.
const MAX_FRAMES: usize = 20_000_000;
/// The 27 MHz clock.
const CLOCK: i64 = 27_000_000;

/// Table 5.7: the targeted bit rate in kbit/s by `RATE` (0 for open, variable and loss-less).
const RATES: [u32; 32] = [
    32, 56, 64, 96, 112, 128, 192, 224, 256, 320, 384, 448, 512, 576, 640, 768, 960, 1024, 1152,
    1280, 1344, 1408, 1411, 1472, 1536, 1920, 2048, 3072, 3840, 0, 0, 0,
];

/// Table 5.4: the number of channels by `AMODE` (the standard arrangements).
const CHANNELS: [u8; 16] = [1, 2, 2, 2, 2, 3, 3, 4, 4, 5, 6, 6, 6, 7, 8, 8];

/// A parsed DTS elementary stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DtsStream {
    /// Sampling frequency in Hz.
    pub sample_rate: u32,
    /// The targeted bit rate in kbit/s (0 when the stream does not name one).
    pub bit_rate_kbps: u32,
    /// Channel count including the low frequency effects channel.
    pub channels: u8,
    /// Whether there is a low frequency effects channel.
    pub lfe: bool,
    /// Samples a frame plays, per channel.
    pub frame_samples: u32,
    /// Frames in stream order (27 MHz time stamps).
    pub frames: Vec<Ac3Frame>,
}

/// The header fields of one frame.
struct Header {
    len: usize,
    samples: u32,
    sample_rate: u32,
    bit_rate_kbps: u32,
    channels: u8,
    /// `AMODE`.
    arrangement: u8,
    lfe: bool,
}

fn es_err(message: &str) -> EsError {
    EsError(message.to_string())
}

/// Table 5.5: the sampling frequency by `SFREQ`.
fn sample_rate(code: u64) -> Option<u32> {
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

fn parse_header(data: &[u8], offset: usize) -> Result<Header, EsError> {
    let end = offset
        .checked_add(HEADER_BYTES)
        .ok_or_else(|| es_err("DTS offset overflow"))?;
    let bytes = data
        .get(offset..end)
        .ok_or_else(|| es_err("truncated DTS frame header"))?;
    if !bytes.starts_with(&SYNC) {
        return Err(es_err("DTS sync word not found"));
    }
    // The 56 bits after the sync word, most significant first.
    let bits = bytes
        .iter()
        .skip(SYNC.len())
        .fold(0u64, |bits, byte| (bits << 8) | u64::from(*byte));
    let mut left = 56u32;
    let mut take = |count: u32| {
        left = left.saturating_sub(count);
        (bits >> left) & ((1u64 << count) - 1)
    };
    let normal = take(1) == 1; // FTYPE
    let short = take(5); // SHORT
    let _crc = take(1); // CPF
    let blocks = take(7); // NBLKS
    let size = take(14); // FSIZE
    let arrangement = take(6); // AMODE
    let frequency = take(4); // SFREQ
    let rate = take(5); // RATE
    let _flags = take(5); // MIX, DYNF, TIMEF, AUXF, HDCD
    let _extension = take(5); // EXT_AUDIO_ID, EXT_AUDIO, ASPF
    let lfe = take(2); // LFF

    if !normal || short != 31 {
        return Err(es_err("DTS termination frames are not supported"));
    }
    if blocks < 5 {
        return Err(es_err("invalid DTS block count"));
    }
    if size < 95 {
        return Err(es_err("invalid DTS frame size"));
    }
    let sample_rate =
        sample_rate(frequency).ok_or_else(|| es_err("invalid DTS sampling frequency"))?;
    let channels = usize::try_from(arrangement)
        .ok()
        .and_then(|index| CHANNELS.get(index).copied())
        .ok_or_else(|| es_err("unsupported DTS channel arrangement"))?;
    let has_lfe = lfe == 1 || lfe == 2;
    Ok(Header {
        len: usize::try_from(size + 1).map_err(|_| es_err("invalid DTS frame size"))?,
        samples: u32::try_from((blocks + 1) * 32).map_err(|_| es_err("invalid DTS block count"))?,
        sample_rate,
        bit_rate_kbps: usize::try_from(rate)
            .ok()
            .and_then(|index| RATES.get(index).copied())
            .unwrap_or(0),
        channels: channels.saturating_add(u8::from(has_lfe)),
        arrangement: u8::try_from(arrangement).unwrap_or(u8::MAX),
        lfe: has_lfe,
    })
}

/// What the frames of a DTS stream have in common: frames of another form are another stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DtsForm {
    /// Sampling frequency in Hz.
    pub sample_rate: u32,
    /// Samples a frame plays, per channel.
    pub frame_samples: u32,
    /// Channel count including the low frequency effects channel.
    pub channels: u8,
    /// Where its channels sound (`AMODE`).
    pub arrangement: u8,
    /// Whether there is a low frequency effects channel.
    pub lfe: bool,
}

/// The form of the core frame at the start of `data` and its bytes.
#[must_use]
pub fn frame_form(data: &[u8]) -> Option<(DtsForm, usize)> {
    let header = parse_header(data, 0).ok()?;
    let form = DtsForm {
        sample_rate: header.sample_rate,
        frame_samples: header.samples,
        channels: header.channels,
        arrangement: header.arrangement,
        lfe: header.lfe,
    };
    Some((form, header.len))
}

/// The sync word of an extension substream (DTS-HD).
const EXTENSION_SYNC: [u8; 4] = [0x64, 0x58, 0x20, 0x25];

/// The bytes of the extension substream at the start of `data` (V1.4.1, 7.4.1: `UserDefinedBits` 8, `nExtSSIndex` 2,
/// `bHeaderSizeType` 1, `nuExtSSHeaderSize` 8 or 12, `nuExtSSFsize` 16 or 20 bits).
fn extension_len(data: &[u8]) -> Option<usize> {
    if !data.starts_with(&EXTENSION_SYNC) {
        return None;
    }
    let bits = data.get(4..10)?.iter();
    let bits = bits.fold(0u64, |bits, byte| bits << 8 | u64::from(*byte));
    // (48 bits; 11 of them before the sizes.)
    let size = if bits >> 37 & 1 == 1 {
        bits >> 5 & 0xF_FFFF
    } else {
        bits >> 13 & 0xFFFF
    };
    usize::try_from(size).ok()?.checked_add(1)
}

/// The core frames of a DTS stream that comes in pieces (a container's samples or packets), each with the time its piece
/// names: extension substreams are passed over by their size, and anything else up to the next sync word.
#[derive(Debug, Default)]
pub struct Cores {
    bytes: Vec<u8>,
    /// Where each of the pieces in `bytes` starts, and its time until a frame has it.
    pieces: Vec<(usize, Option<i64>)>,
}

/// The most bytes waited with for the rest of a frame (an extension substream has at most 1 MiB).
const MOST_HELD: usize = 4 << 20;

impl Cores {
    /// Takes `piece`, which is heard at `time` when it names one, and gives the whole frames there are so far: each with
    /// the time of its piece when it is the first one that starts in it.
    pub fn take(&mut self, piece: &[u8], time: Option<i64>) -> Vec<(Option<i64>, Vec<u8>)> {
        // A frame of which only the start came, before a piece that starts with one, has lost its rest.
        let starts = piece.starts_with(&SYNC) || piece.starts_with(&EXTENSION_SYNC);
        if starts || self.bytes.len() > MOST_HELD {
            self.bytes.clear();
            self.pieces.clear();
        }
        self.pieces.push((self.bytes.len(), time));
        self.bytes.extend_from_slice(piece);
        let (frames, used) = whole_cores(&self.bytes);
        let mut out = Vec::with_capacity(frames.len());
        for range in frames {
            let before = self
                .pieces
                .partition_point(|(start, _)| *start <= range.start);
            let its = before.checked_sub(1);
            let its = its.and_then(|piece| self.pieces.get_mut(piece));
            let time = its.and_then(|(_, time)| time.take());
            out.push((time, self.bytes.get(range).unwrap_or_default().to_vec()));
        }
        // The pieces that go on behind what is done with.
        let gone = self.pieces.partition_point(|(start, _)| *start <= used);
        let _ = self.pieces.drain(..gone.saturating_sub(1));
        for (start, _) in &mut self.pieces {
            *start = start.saturating_sub(used);
        }
        let _ = self.bytes.drain(..used.min(self.bytes.len()));
        out
    }
}

/// Where the whole core frames in `data` are, and how much of it needs not be looked at again when more comes.
fn whole_cores(data: &[u8]) -> (Vec<Range<usize>>, usize) {
    let mut frames = Vec::new();
    let mut at = 0usize;
    while let Some(rest) = data.get(at..).filter(|rest| !rest.is_empty()) {
        let len = match parse_header(rest, 0) {
            Ok(header) => {
                if header.len <= rest.len() {
                    frames.push(at..at.saturating_add(header.len));
                }
                Some(header.len)
            }
            Err(_) => extension_len(rest),
        };
        // What starts here and goes on behind the end waits; a sync word the end cuts may be one.
        let cut = [SYNC, EXTENSION_SYNC].iter().any(|sync| {
            sync.starts_with(rest.get(..4).unwrap_or(rest)) && rest.len() < HEADER_BYTES
        });
        match len {
            Some(len) if len <= rest.len() => at = at.saturating_add(len),
            Some(_) => break,
            None if cut => break,
            None => {
                let next = rest.windows(4).skip(1).position(|word| {
                    let word = <[u8; 4]>::try_from(word);
                    word.is_ok_and(|word| word == SYNC || word == EXTENSION_SYNC)
                });
                // (The last three bytes may be the start of one.)
                let behind = rest.len().saturating_sub(3).max(1);
                at = at.saturating_add(next.map_or(behind, |next| next.saturating_add(1)));
                if next.is_none() {
                    break;
                }
            }
        }
    }
    (frames, at.min(data.len()))
}

/// Bits put one after another, most significant first.
#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    count: usize,
}

impl Bits {
    fn put(&mut self, value: u64, width: u32) {
        for bit in (0..width).rev() {
            if self.count.is_multiple_of(8) {
                self.bytes.push(0);
            }
            if let Some(byte) = self.bytes.last_mut() {
                *byte |= u8::from(value >> bit & 1 == 1) << (7 - self.count % 8);
            }
            self.count = self.count.saturating_add(1);
        }
    }
}

/// A frame of silence in the form of the core frame at the start of `frame`, with its size, its rate and its dialogue
/// level: no subband of any channel has a sample (every `ABITS` is 0, 5.4.1), and no extension is in it. `None` when
/// there is no frame there, or (more than five channels beside the low frequency effects one) it has another layout.
#[must_use]
pub fn silent_frame(frame: &[u8]) -> Option<Vec<u8>> {
    let header = parse_header(frame, 0).ok()?;
    let primary = u32::from(header.channels.checked_sub(u8::from(header.lfe))?);
    if header.arrangement > 9 || !(1..=5).contains(&primary) {
        return None;
    }
    let mut at = 32u32;
    let mut take = |width: u32| -> Option<u64> {
        let mut value = 0u64;
        for bit in at..at.checked_add(width)? {
            let byte = frame.get(usize::try_from(bit / 8).ok()?)?;
            value = value << 1 | u64::from(byte >> (7 - bit % 8) & 1);
        }
        at = at.checked_add(width)?;
        Some(value)
    };
    let mut out = Bits::default();
    out.put(0x7FFE_8001, 32);
    out.put(0b11_1111, 6); // FTYPE, SHORT
    let _ = take(6)?;
    let has_crc = take(1)? == 1;
    out.put(0, 1); // CPF
    let blocks = take(7)?;
    out.put(blocks, 7);
    for width in [14, 6, 4, 5] {
        out.put(take(width)?, width); // FSIZE, AMODE, SFREQ, RATE
    }
    let _ = take(4)?;
    out.put(0, 4); // MIX, DYNF, TIMEF, AUXF
    out.put(take(1)?, 1); // HDCD
    let _ = take(5)?;
    out.put(0, 5); // EXT_AUDIO_ID, EXT_AUDIO, ASPF
    let effects = take(2)?;
    out.put(effects, 2); // LFF
    out.put(take(1)?, 1); // HFLAG
    if has_crc {
        let _ = take(16)?; // HCRC
    }
    for width in [1, 4, 2, 3] {
        out.put(take(width)?, width); // FILTS, VERNUM, CHIST, PCMR
    }
    let _ = take(2)?;
    out.put(0, 2); // SUMF, SUMS
    out.put(take(4)?, 4); // DIALNORM

    // 5.4: blocks of 32 samples, eight to a subsubframe, up to four of those to a subframe.
    let parts = (blocks + 1) / 8;
    let subsubframes = parts.min(4);
    let subframes = parts.checked_div(subsubframes)?;
    if !(blocks + 1).is_multiple_of(8) || subframes * subsubframes != parts || subframes > 16 {
        return None;
    }
    out.put(subframes - 1, 4);
    out.put(u64::from(primary) - 1, 3);
    let mut of_each = |value: u64, width: u32| {
        for _ in 0..primary {
            out.put(value, width);
        }
    };
    of_each(0, 5); // SUBS: two subbands
    of_each(1, 5); // VQSUB: neither from a vector codebook
    of_each(0, 3); // JOINX
    of_each(0, 2); // THUFF
    of_each(5, 3); // SHUFF
    of_each(5, 3); // BHUFF: ABITS of four bits
    for book in 0..10u32 {
        // SEL: the last codebook of each, for which no ADJ follows.
        let width = match book {
            0 => 1,
            1..=4 => 2,
            _ => 3,
        };
        of_each((1 << width) - 1, width);
    }
    for _ in 0..subframes {
        out.put(subsubframes - 1, 2);
        out.put(0, 3); // PSC
        for _ in 0..primary {
            out.put(0, 2); // PMODE of two subbands
        }
        for _ in 0..primary {
            out.put(0, 8); // ABITS of two subbands
        }
        if header.lfe {
            for _ in 0..2 * effects * subsubframes {
                out.put(0, 8);
            }
            out.put(0, 8); // the scale factor of those
        }
        out.put(0xFFFF, 16); // DSYNC
    }
    let mut bytes = out.bytes;
    if bytes.len() > header.len {
        return None;
    }
    bytes.resize(header.len, 0);
    Some(bytes)
}

/// What the first frame of a DTS stream states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DtsFrame {
    /// Its bytes.
    pub len: usize,
    /// Sampling frequency in Hz.
    pub sample_rate: u32,
    /// Channel count including the low frequency effects channel.
    pub channels: u8,
}

/// What the first frame of a DTS stream states, from the stream's first bytes alone.
#[must_use]
pub fn first_frame(data: &[u8]) -> Option<DtsFrame> {
    parse_header(data, 0).ok().map(|header| DtsFrame {
        len: header.len,
        sample_rate: header.sample_rate,
        channels: header.channels,
    })
}

/// Why DTS of such frames cannot go on a disc, which carries it as it is: at 48 kHz, up to 8 channels, every frame small
/// enough for one pack (a DVD does not split DTS frames over packs; 2 013 bytes at 1 509.75 kbit/s is the largest in
/// use, on a Blu-ray too).
#[must_use]
pub fn disc_problem(frame: DtsFrame) -> Option<String> {
    /// The frame bytes one pack holds behind its headers.
    const PACK_ROOM: usize = 2016;
    if frame.sample_rate != 48_000 {
        return Some(format!(
            "its DTS is at {} Hz, and a disc carries it at 48 kHz",
            frame.sample_rate
        ));
    }
    if frame.channels == 0 || frame.channels > 8 {
        return Some("DTS channel count must be 1..=8".to_string());
    }
    (frame.len > PACK_ROOM).then(|| {
        "its DTS is over 1 509.75 kbit/s, the most a disc carries (the frames are too large)"
            .to_string()
    })
}

/// The bit rate (kbit/s) a DTS stream uses, from its first frame alone: the frame's bytes over the time it plays.
#[must_use]
pub fn first_frame_bit_rate_kbps(data: &[u8]) -> Option<u32> {
    let header = parse_header(data, 0).ok()?;
    let bits = u64::try_from(header.len).ok()?.checked_mul(8)?;
    let rate = bits
        .checked_mul(u64::from(header.sample_rate))?
        .checked_div(u64::from(header.samples))?;
    u32::try_from(rate / 1000).ok()
}

/// How long a DTS stream of `total_bytes` plays, in seconds, from its first frame alone (every frame of a stream
/// has the same size and length).
#[must_use]
pub fn seconds_of(head: &[u8], total_bytes: u64) -> Option<f64> {
    let header = parse_header(head, 0).ok()?;
    let frames = total_bytes.checked_div(u64::try_from(header.len).ok()?)?;
    // Frame counts and sample counts are far inside what a float holds exactly.
    Some(frames as f64 * f64::from(header.samples) / f64::from(header.sample_rate))
}

/// Parses a DTS elementary stream (core frames in the 16-bit big-endian form, one after another).
///
/// # Errors
///
/// When a frame header is missing or invalid, a frame is cut short, or the frames differ in their format.
pub fn parse_dts(data: &[u8], start_pts: i64) -> Result<DtsStream, EsError> {
    parse_frames(&super::in_memory(data), data.len(), start_pts)
}

/// M6.1051: [`parse_dts`] of a stream that is not in memory, of which only the frames' headers are read.
///
/// # Errors
///
/// When it cannot be read, or is no such stream.
pub fn parse_dts_from(
    data: &dyn crate::mux::VideoBytes,
    start_pts: i64,
) -> Result<DtsStream, EsError> {
    parse_frames(&super::read_from(data), data.len(), start_pts)
}

fn parse_frames(
    bytes: &super::Bytes<'_>,
    len: usize,
    start_pts: i64,
) -> Result<DtsStream, EsError> {
    let mut frames = Vec::new();
    let mut first: Option<Header> = None;
    let mut offset = 0usize;
    while offset < len {
        if frames.len() >= MAX_FRAMES {
            return Err(es_err("too many DTS frames"));
        }
        let header = parse_header(&super::head(bytes, len, offset, HEADER_BYTES)?, 0)?;
        if let Some(first) = &first
            && (first.samples != header.samples
                || first.sample_rate != header.sample_rate
                || first.channels != header.channels
                || first.lfe != header.lfe)
        {
            return Err(es_err("inconsistent DTS stream"));
        }
        let end = offset
            .checked_add(header.len)
            .ok_or_else(|| es_err("DTS frame length overflow"))?;
        if end > len {
            return Err(es_err("truncated DTS frame"));
        }
        // Frame n starts n frames of samples after the first.
        let index = i64::try_from(frames.len()).map_err(|_| es_err("too many DTS frames"))?;
        let pts = index
            .checked_mul(i64::from(header.samples))
            .and_then(|samples| samples.checked_mul(CLOCK))
            .and_then(|ticks| ticks.checked_div(i64::from(header.sample_rate)))
            .and_then(|ticks| ticks.checked_add(start_pts))
            .ok_or_else(|| es_err("DTS PTS overflow"))?;
        frames.push(Ac3Frame {
            offset,
            len: header.len,
            pts,
        });
        let _ = first.get_or_insert(header);
        offset = end;
    }
    let first = first.ok_or_else(|| es_err("no DTS frames"))?;
    Ok(DtsStream {
        sample_rate: first.sample_rate,
        bit_rate_kbps: first.bit_rate_kbps,
        channels: first.channels,
        lfe: first.lfe,
        frame_samples: first.samples,
        frames,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::{first_frame_bit_rate_kbps, parse_dts};

    /// A frame of `len` bytes: 48 kHz, 512 samples, `amode`, `rate`, with or without LFE.
    fn frame(len: usize, amode: u64, rate: u64, lfe: u64) -> Vec<u8> {
        let size = u64::try_from(len).unwrap_or(0) - 1;
        // FTYPE 1, SHORT 31, CPF 0, NBLKS 15, FSIZE, AMODE, SFREQ 13, RATE, 5 flags 0, 5 extension bits 0, LFF.
        let mut bits = 1u64;
        for (value, width) in [
            (31, 5),
            (0, 1),
            (15, 7),
            (size, 14),
            (amode, 6),
            (13, 4),
            (rate, 5),
            (0, 5),
            (0, 5),
            (lfe, 2),
        ] {
            bits = (bits << width) | value;
        }
        // 55 bits; the 56th is the first bit after the header.
        bits <<= 1;
        let mut out = vec![0x7F, 0xFE, 0x80, 0x01];
        out.extend_from_slice(bits.to_be_bytes().get(1..).unwrap_or(&[]));
        out.resize(len, 0);
        out
    }

    #[test]
    fn frames_are_found_with_their_times() {
        // 5.1 at 1 536 kbit/s (on a DVD: 2 013 bytes a frame, 1 509.75 kbit/s).
        let mut data = frame(2013, 9, 24, 2);
        data.extend(frame(2013, 9, 24, 2));
        data.extend(frame(2013, 9, 24, 2));
        let stream = parse_dts(&data, 1000).unwrap();
        assert_eq!(stream.sample_rate, 48_000);
        assert_eq!(stream.bit_rate_kbps, 1536);
        assert_eq!((stream.channels, stream.lfe), (6, true));
        assert_eq!(stream.frame_samples, 512);
        let frames: Vec<(usize, usize, i64)> = stream
            .frames
            .iter()
            .map(|frame| (frame.offset, frame.len, frame.pts))
            .collect();
        assert_eq!(super::parse_dts_from(&data, 1000).unwrap(), stream);
        // 512 samples at 48 kHz are 288 000 ticks of 27 MHz (960 of 90 kHz).
        assert_eq!(
            frames,
            [
                (0, 2013, 1000),
                (2013, 2013, 289_000),
                (4026, 2013, 577_000)
            ]
        );
        assert_eq!(first_frame_bit_rate_kbps(&data), Some(1509));
        // 3 frames of 512 samples at 48 kHz.
        assert_eq!(super::seconds_of(&data, 6039), Some(0.032));
    }

    #[test]
    fn bad_streams_are_refused() {
        let good = frame(1006, 2, 15, 0);
        assert_eq!(parse_dts(&good, 0).map(|stream| stream.channels), Ok(2));
        // Cut short, no sync word, another format in the second frame, nothing at all.
        assert!(parse_dts(good.get(..500).unwrap_or(&[]), 0).is_err());
        assert!(parse_dts(&[0u8; 2000], 0).is_err());
        let mut mixed = good.clone();
        mixed.extend(frame(1006, 9, 15, 0));
        assert!(parse_dts(&mixed, 0).is_err());
        assert!(parse_dts(&[], 0).is_err());
        assert_eq!(first_frame_bit_rate_kbps(&[1, 2, 3]), None);
    }

    /// A frame with the header of [`frame`], filled with what looks like nothing.
    fn filled(len: usize, fill: u8) -> Vec<u8> {
        let mut data = frame(len, 9, 24, 2);
        for byte in data.iter_mut().skip(16) {
            *byte = fill;
        }
        data
    }

    /// An extension substream of `len` bytes that holds a core's sync word.
    fn extension(len: usize, is_long: bool) -> Vec<u8> {
        let size = u64::try_from(len).unwrap() - 1;
        let bits = if is_long {
            1 << 37 | size << 5
        } else {
            size << 13
        };
        let mut data = vec![0x64, 0x58, 0x20, 0x25];
        data.extend_from_slice(u64::to_be_bytes(bits).get(2..).unwrap());
        data.resize(40, 0);
        data.extend(frame(96, 9, 24, 2).get(..20).unwrap());
        data.resize(len, 0x55);
        data
    }

    /// M6.1040: the core frames of DTS as containers hold it: with extension substreams, cut anywhere, with something else
    /// in between; each piece's time goes to the first frame that starts in it.
    #[test]
    fn core_frames_are_taken_out_of_pieces() {
        let (one, two) = (filled(1000, 1), filled(1000, 2));
        // A core with its extension in each piece.
        let mut cores = super::Cores::default();
        for (core, is_long) in [(&one, false), (&two, true)] {
            let piece = [core.clone(), extension(700, is_long)].concat();
            assert_eq!(cores.take(&piece, Some(5)), [(Some(5), core.clone())]);
        }
        // Two frames in a piece, then one cut in three pieces, whose second starts no frame.
        let mut cores = super::Cores::default();
        let piece = [one.clone(), two.clone()].concat();
        assert_eq!(
            cores.take(&piece, Some(7)),
            [(Some(7), one.clone()), (None, two.clone())]
        );
        assert_eq!(cores.take(&one[..300], Some(8)), []);
        assert_eq!(cores.take(&one[300..600], Some(9)), []);
        let rest = [&one[600..], &two[..]].concat();
        assert_eq!(
            cores.take(&rest, Some(10)),
            [(Some(8), one.clone()), (Some(10), two.clone())]
        );
        // Something else in front, a frame without its end, and the same stream cut at every place.
        let mut cores = super::Cores::default();
        let noise = [&[0xAA; 50][..], &one, &two[..200]].concat();
        assert_eq!(cores.take(&noise, None), [(None, one.clone())]);
        assert_eq!(cores.take(&two, Some(3)), [(Some(3), two.clone())]);
        let stream = [
            one.clone(),
            extension(90, false),
            vec![0xBB; 9],
            two.clone(),
        ]
        .concat();
        // (A piece that starts with a sync word starts a frame: not cut at the one in the extension.)
        for cut in (1..stream.len()).filter(|cut| *cut != 1040) {
            let mut cores = super::Cores::default();
            let mut found = cores.take(&stream[..cut], None);
            found.extend(cores.take(&stream[cut..], None));
            let found: Vec<_> = found.into_iter().map(|(_, frame)| frame).collect();
            assert!(found == [one.clone(), two.clone()], "cut at {cut}");
        }
    }

    /// Noise, sync words all over it, has no frames that are not there, and never panics.
    #[test]
    fn noise_is_no_dts() {
        let mut noise = 5u32;
        let mut cores = super::Cores::default();
        for length in 0..800usize {
            let mut piece: Vec<u8> = (0..length)
                .map(|_| {
                    noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (noise >> 24) as u8
                })
                .collect();
            for (place, sync) in [(3, super::SYNC), (90, super::EXTENSION_SYNC)] {
                if let Some(target) = piece.get_mut(length / 2 + place..length / 2 + place + 4) {
                    target.copy_from_slice(&sync);
                }
            }
            for (_, frame) in cores.take(&piece, Some(1)) {
                assert!(super::frame_form(&frame).is_some_and(|(_, len)| len == frame.len()));
            }
            let _ = super::silent_frame(&piece);
        }
    }

    /// M6.1040: a silent frame has the form, the size and the rate of the one it stands in for.
    #[test]
    fn a_silent_frame_has_the_same_form() {
        for (arrangement, lfe, channels) in [(9, 2, 6), (2, 0, 2), (0, 0, 1), (7, 1, 5)] {
            let source = frame(1006, arrangement, 15, lfe);
            let silent = super::silent_frame(&source).unwrap();
            assert_eq!(super::frame_form(&silent), super::frame_form(&source));
            let joined = [source, silent.clone()].concat();
            let stream = parse_dts(&joined, 0).unwrap();
            assert_eq!((stream.channels, stream.bit_rate_kbps), (channels, 768));
            // The same of itself.
            assert_eq!(super::silent_frame(&silent), Some(silent));
        }
        // A core of more channels than five and an LFE has another layout.
        assert_eq!(super::silent_frame(&frame(1006, 13, 15, 1)), None);
        assert_eq!(super::silent_frame(&[0x7F, 0xFE, 0x80, 0x01]), None);
    }
}
