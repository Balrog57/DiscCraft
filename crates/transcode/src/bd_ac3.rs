//! The Dolby Digital (AC-3) frames a Blu-ray's Dolby TrueHD stream carries, taken out as a `.ac3` (M6.736), so that
//! importing a Blu-ray brings its TrueHD soundtracks in as audio tracks of their Dolby Digital: a DVD and a Blu-ray
//! both carry AC-3 as it is.
//!
//! On a Blu-ray a TrueHD stream (stream coding type 0x83) carries AC-3 syncframes on its PID too, in PES packets of
//! their own beside those of the TrueHD access units. Both are PES packets of stream_id 0xFD (extended_stream_id) with
//! a stream_id_extension (ITU-T H.222.0 v9 (08/2023), 2.4.3.7, Tables 2-21, 2-22 and 2-27); the values that tell the
//! two kinds apart are Blu-ray's and not public, so they are not read here (the transport stream reader gives each
//! packet's payload as a unit of the PID, whatever its stream_id_extension). A unit is taken as AC-3 by its content
//! alone: it starts with the syncword and holds whole AC-3 syncframes back to back to its end, each read from ETSI TS
//! 102 366 V1.4.1: the syncinfo (4.3.1, 4.4.1: the syncword 0x0B77, crc1, fscod and frmsizecod) gives its size (Table
//! 4.13), its bsid is 8 or less (4.4.2.1: an E-AC-3 frame's is 16, Annex E.1.3.1.6), and both its CRCs check (6.10.1:
//! the register is zero after the first 5/8 of the syncframe and after the whole of it, the syncword left out). Every
//! other unit (TrueHD's) is skipped. The frames are laid on the timeline as [`crate::bd_audio`] lays them (the DTS of
//! M6.591 shares it).

use std::ops::Range;
use std::path::Path;
use std::sync::LazyLock;

use crate::bd_audio::Frames;
use crate::{BdSubtitlePart, TranscodeError};

/// The syncword (4.4.1.1).
const SYNC: [u8; 2] = [0x0B, 0x77];
/// The bytes of the syncinfo and of the bsi up to bsid read here.
const HEADER_BYTES: usize = 6;
/// The highest bsid of AC-3 (4.4.2.1: a decoder of this version mutes for more).
const MAX_BSID: u8 = 8;
/// Audio samples a syncframe holds (4.1: six blocks of 256).
const SAMPLES: i64 = 1536;

/// Table 4.13: the 16-bit words of a syncframe by its nominal bit rate (frmsizecod / 2) at 32 kHz, at 44.1 kHz (one
/// more for an odd frmsizecod) and at 48 kHz.
const WORDS: [(u16, u16, u16); 19] = [
    (96, 69, 64),
    (120, 87, 80),
    (144, 104, 96),
    (168, 121, 112),
    (192, 139, 128),
    (240, 174, 160),
    (288, 208, 192),
    (336, 243, 224),
    (384, 278, 256),
    (480, 348, 320),
    (576, 417, 384),
    (672, 487, 448),
    (768, 557, 512),
    (960, 696, 640),
    (1152, 835, 768),
    (1344, 975, 896),
    (1536, 1114, 1024),
    (1728, 1253, 1152),
    (1920, 1393, 1280),
];

/// A TrueHD stream's Dolby Digital frames, as [`crate::bd_audio`] takes them out.
const AC3: Frames = Frames {
    name: "Dolby Digital (AC-3)",
    extension: "ac3",
    of_unit: unit_frames,
    form: stream_form,
    // Three hours at 640 kbit/s, the most of Table 4.13, are about 0.9 GB.
    max_bytes: 4 << 30,
};

/// The 16-bit words of a syncframe of `fscod` and `frmsizecod` (Table 4.13); `None` for a reserved code.
fn frame_words(fscod: u8, frmsizecod: u8) -> Option<usize> {
    let (at_32, at_44, at_48) = *WORDS.get(usize::from(frmsizecod >> 1))?;
    let words = match fscod {
        0 => at_48,
        1 => at_44 + u16::from(frmsizecod & 1),
        2 => at_32,
        _ => return None,
    };
    Some(usize::from(words))
}

/// The sampling frequency of `fscod` (Table 4.1).
fn sample_rate(fscod: u8) -> Option<i64> {
    match fscod {
        0 => Some(48_000),
        1 => Some(44_100),
        2 => Some(32_000),
        _ => None,
    }
}

/// The CRC register's step for each byte (6.10.1: the generator polynomial x^16 + x^15 + x^2 + 1, the bits shifted in
/// as they come, the most significant first), made the first time it is asked for.
static CRC_TABLE: LazyLock<[u16; 256]> = LazyLock::new(|| std::array::from_fn(crc_step));

/// The step of [`CRC_TABLE`] for the byte `byte` (below 256): the register after its eight bits from zero.
fn crc_step(byte: usize) -> u16 {
    let mut register = u16::try_from(byte).unwrap_or_default() << 8;
    for _ in 0..8 {
        register = if register & 0x8000 == 0 {
            register << 1
        } else {
            (register << 1) ^ 0x8005
        };
    }
    register
}

/// The CRC register after `data` is shifted in from `register`.
fn crc(register: u16, data: &[u8]) -> u16 {
    data.iter().fold(register, |register, byte| {
        let step = CRC_TABLE
            .get(usize::from((register >> 8) as u8 ^ byte))
            .copied()
            .unwrap_or_default();
        (register << 8) ^ step
    })
}

/// The AC-3 syncframe `data` starts with: its bytes and how long it plays (90 kHz). `None` when `data` does not
/// start with a whole syncframe of AC-3 (bsid 8 or less) whose crc1 and crc2 both check.
fn syncframe(data: &[u8]) -> Option<(usize, i64)> {
    let [s0, s1, _, _, code, bsi] =
        <[u8; HEADER_BYTES]>::try_from(data.get(..HEADER_BYTES)?).ok()?;
    if [s0, s1] != SYNC || bsi >> 3 > MAX_BSID {
        return None;
    }
    let (fscod, frmsizecod) = (code >> 6, code & 0x3F);
    let words = frame_words(fscod, frmsizecod)?;
    let frame = data.get(..words.checked_mul(2)?)?;
    // 6.10.1: crc1 covers the first 5/8 of the syncframe, crc2 the rest after it; the syncword neither.
    let five_eighths = ((words >> 1) + (words >> 3)).checked_mul(2)?;
    if crc(0, frame.get(SYNC.len()..five_eighths)?) != 0 || crc(0, frame.get(five_eighths..)?) != 0
    {
        return None;
    }
    Some((frame.len(), SAMPLES * 90_000 / sample_rate(fscod)?))
}

/// The AC-3 syncframes of a unit (one PES packet's payload): all of them when it is AC-3 syncframes back to back to
/// its end, else none (a TrueHD access unit, or something cut short or damaged).
pub(crate) fn unit_frames(payload: &[u8]) -> Vec<(Range<usize>, i64)> {
    let mut frames = Vec::new();
    let mut at = 0usize;
    while at < payload.len() {
        let Some((len, ticks)) = payload.get(at..).and_then(syncframe) else {
            return Vec::new();
        };
        let end = at.saturating_add(len);
        frames.push((at..end, ticks));
        at = end;
    }
    frames
}

/// What makes syncframes one stream: their sampling frequency and nominal bit rate (fscod and frmsizecod / 2), so
/// that every frame has the size of the first (as a `.ac3` is read).
pub(crate) fn stream_form(frame: &[u8]) -> Option<u32> {
    let code = *frame.get(4)?;
    Some(u32::from(code >> 6) << 8 | u32::from((code & 0x3F) >> 1))
}

/// Takes the Dolby Digital frames of the Dolby TrueHD stream on PID `pid` of a playlist's `parts` (in play order) out
/// of their clips into `out` as a `.ac3`, the first playing at the timeline's start (M6.736). Gives the frames
/// written.
///
/// # Errors
///
/// [`TranscodeError::Unsupported`] when the stream holds no Dolby Digital frames (a TrueHD stream without them); else
/// when a clip cannot be read, the frames are not one AC-3 stream, `go_on` stopped it, or the file cannot be written.
pub fn extract_bd_ac3(
    parts: &[BdSubtitlePart],
    pid: u16,
    out: &Path,
    go_on: &dyn Fn() -> bool,
) -> Result<usize, TranscodeError> {
    crate::bd_audio::extract(parts, pid, out, go_on, &AC3)
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::{SYNC, crc, frame_words, stream_form, syncframe, unit_frames};

    /// The frames of a second of a 440 Hz tone, stereo at 192 kbit/s (768 bytes each), from DiscCraft's own AC-3
    /// encoder.
    fn tone_frames() -> Vec<Vec<u8>> {
        let dir = disccraft_test_support::TempDir::new("bd-ac3-tone").unwrap();
        let wav = dir.join("tone.wav");
        let samples: Vec<i16> = (0..48_000)
            .flat_map(|n| {
                let value = (f64::from(n) * 440.0 * std::f64::consts::TAU / 48_000.0).sin();
                let value = (value * 8_000.0) as i16;
                [value, value]
            })
            .collect();
        let data: Vec<u8> = samples
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        // PCM, two channels, 48 kHz, 192,000 bytes a second, 4-byte blocks, 16 bits.
        for (value, width) in [
            (1u32, 2),
            (2, 2),
            (48_000, 4),
            (192_000, 4),
            (4, 2),
            (16, 2),
        ] {
            bytes.extend_from_slice(&value.to_le_bytes()[..width]);
        }
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&data);
        std::fs::write(&wav, bytes).unwrap();
        let ac3 = dir.join("tone.ac3");
        let encoded = disccraft_ac3enc::encode_wav(&wav, &ac3).unwrap();
        assert_eq!(encoded.kbps, 192);
        let stream = std::fs::read(&ac3).unwrap();
        assert_eq!(stream.len() % 768, 0);
        stream.chunks(768).map(<[u8]>::to_vec).collect()
    }

    /// `frame` with bsid set to `bsid` and both CRCs made to check again (a frame whose only fault is its bsid).
    fn with_bsid(frame: &[u8], bsid: u8) -> Vec<u8> {
        let mut frame = frame.to_vec();
        frame[5] = (frame[5] & 0x07) | bsid << 3;
        let words = frame.len() / 2;
        let five_eighths = ((words >> 1) + (words >> 3)) * 2;
        // crc1: the register at the 5/8 point is affine in it; find the value that makes it zero.
        let register = |frame: &mut Vec<u8>, value: u16| {
            frame[2..4].copy_from_slice(&value.to_be_bytes());
            crc(0, &frame[2..five_eighths])
        };
        let base = register(&mut frame, 0);
        let columns: Vec<u16> = (0..16)
            .map(|bit| register(&mut frame, 1u16 << bit) ^ base)
            .collect();
        let crc1 = (0..=u16::MAX)
            .find(|value| {
                (0..16usize)
                    .filter(|bit| value >> bit & 1 == 1)
                    .fold(0, |sum, bit| sum ^ columns[bit])
                    == base
            })
            .unwrap();
        frame[2..4].copy_from_slice(&crc1.to_be_bytes());
        // crc2: the register over the rest, appended, brings it to zero.
        let end = frame.len() - 2;
        let crc2 = crc(0, &frame[five_eighths..end]);
        frame[end..].copy_from_slice(&crc2.to_be_bytes());
        frame
    }

    #[test]
    fn the_frame_sizes_are_table_4_13s() {
        // 32 kbit/s and 640 kbit/s at each sampling frequency; 44.1 kHz has a word more for an odd code.
        assert_eq!(frame_words(0, 0), Some(64));
        assert_eq!(frame_words(0, 1), Some(64));
        assert_eq!(frame_words(1, 0), Some(69));
        assert_eq!(frame_words(1, 1), Some(70));
        assert_eq!(frame_words(2, 0), Some(96));
        assert_eq!(frame_words(0, 37), Some(1280));
        assert_eq!(frame_words(1, 37), Some(1394));
        assert_eq!(frame_words(2, 37), Some(1920));
        // 192 kbit/s at 48 kHz: 384 words.
        assert_eq!(frame_words(0, 20), Some(384));
        // The reserved codes.
        assert_eq!(frame_words(3, 0), None);
        assert_eq!(frame_words(0, 38), None);
        assert_eq!(frame_words(0, 63), None);
    }

    #[test]
    fn the_encoders_frames_are_found_back_to_back() {
        let frames = tone_frames();
        assert!(frames.len() >= 31, "{}", frames.len());
        // Each frame alone: 768 bytes of 1,536 samples at 48 kHz (2,880 ticks of 90 kHz).
        for frame in &frames {
            assert_eq!(syncframe(frame), Some((768, 2_880)));
            assert_eq!(unit_frames(frame), [(0..768, 2_880)]);
        }
        // Three in one unit.
        let unit: Vec<u8> = frames[3..6].concat();
        assert_eq!(
            unit_frames(&unit),
            [(0..768, 2_880), (768..1_536, 2_880), (1_536..2_304, 2_880)]
        );
        // A 5.1 frame (3/2 and the LFE at 448 kbit/s: 1,792 bytes).
        let five_one = disccraft_ac3enc::silent_frame(7, true, 448).unwrap();
        assert_eq!(unit_frames(&five_one), [(0..1_792, 2_880)]);
        // One stream: the same sampling frequency and rate; another rate is another.
        assert_eq!(stream_form(&frames[0]), stream_form(&frames[9]));
        assert_ne!(stream_form(&frames[0]), stream_form(&five_one));
        assert!(unit_frames(&[]).is_empty());
    }

    #[test]
    fn what_is_not_ac3_gives_nothing() {
        let frames = tone_frames();
        let frame = &frames[10];
        // Bytes that are not AC-3 (a TrueHD unit), with and without the syncword in front.
        let mut seed = 0x2545_F491_u32;
        let noise: Vec<u8> = (0..4_000)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                (seed >> 24) as u8
            })
            .collect();
        assert!(unit_frames(&noise).is_empty());
        let mut synced = noise.clone();
        synced[..2].copy_from_slice(&SYNC);
        for code in [0x00, 0x14, 0x1E, 0x25, 0x40, 0x9F] {
            synced[4] = code;
            assert!(unit_frames(&synced).is_empty(), "{code:#04x}");
        }
        // A bit wrong in the first 5/8 (crc1 fails), and in the last 3/8 (crc2 fails, crc1 checks).
        for at in [7, 200, 500, 700, 766] {
            let mut broken = frame.clone();
            broken[at] ^= 0x10;
            assert!(syncframe(&broken).is_none(), "{at}");
            assert!(unit_frames(&broken).is_empty(), "{at}");
        }
        // The last frame of a unit cut short: none of its frames.
        let mut cut: Vec<u8> = frames[1..3].concat();
        let _ = cut.pop();
        assert!(unit_frames(&cut).is_empty());
        // Frames and then something else: none.
        let mut tailed = frames[1..3].concat();
        tailed.extend_from_slice(&noise[..300]);
        assert!(unit_frames(&tailed).is_empty());
        // A frame whose only fault is its bsid: 16 (E-AC-3) and 9 are not AC-3, 8 and 6 are.
        assert!(unit_frames(&with_bsid(frame, 16)).is_empty());
        assert!(unit_frames(&with_bsid(frame, 9)).is_empty());
        assert_eq!(unit_frames(&with_bsid(frame, 6)), [(0..768, 2_880)]);
        assert_eq!(with_bsid(frame, frame[5] >> 3), *frame);
        // A reserved sampling frequency, with CRCs that check.
        let mut reserved = with_bsid(frame, 8);
        reserved[4] |= 0xC0;
        assert!(syncframe(&reserved).is_none());
    }

    #[test]
    fn a_hostile_unit_is_read_without_harm() {
        let frames = tone_frames();
        let unit = frames[4..7].concat();
        disccraft_test_support::hostile::for_each_variant(&unit, 400, |what, variant| {
            let found = unit_frames(variant);
            // What comes out is whole frames that run back to back to the variant's end.
            let mut at = 0;
            for (range, ticks) in &found {
                assert_eq!(range.start, at, "{what}");
                assert!(range.end <= variant.len() && *ticks > 0, "{what}");
                at = range.end;
            }
            assert!(found.is_empty() || at == variant.len(), "{what}");
        });
    }
}
