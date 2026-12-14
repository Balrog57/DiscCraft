//! Sound files in plain containers that neither the media reader nor craft-audio opens (M6.961), as [`crate::own_sound`]
//! reads their samples:
//!
//! - Wave64 (`.w64`), Sonic Foundry's and Sony's WAV with chunks named by GUIDs and 64-bit sizes: from the description
//!   and the GUIDs on the MultimediaWiki's page "Sony Wave64" (`https://wiki.multimedia.cx/index.php/Sony_Wave64`), its
//!   alignment to eight bytes from files ffmpeg writes;
//! - the RF64 and BW64 form of a WAV file (EBU Tech 3306; Recommendation ITU-R BS.2088), whose `ds64` chunk has the sizes
//!   that do not fit in 32 bits: for what [`crate::own_sound`] reads in WAV files (the media reader plays RF64's PCM);
//! - NeXT's and Sun's `.au` / `.snd` (the `audio(5)` manual page's header and encodings);
//! - AIFF-C (Apple, "Audio Interchange File Format AIFF-C", draft of 26 August 1991) with QuickTime's `ima4`, whose sample
//!   frames are its packets.
//!
//! Any size comes from the file: one that says more than there is ends at the end of the file.

use craft_audio::Speaker;
use filmcraft_media::reader::SharedReader;

use crate::avi::{code_at, le32, read};
use crate::own_sound::{Chunks, Coded};
use crate::sound_codes::{Coding, Format, Pcm};
use crate::speakers::Speakers;

/// The most chunks of a file looked through for its sound.
const MOST_PARTS: usize = 1_024;
/// The largest format description read.
const MOST_FORMAT: u64 = 1 << 16;
/// The GUIDs that start a Wave64 file: `riff` and, behind the file's size, `wave`.
const W64_RIFF: [u8; 16] = [
    0x72, 0x69, 0x66, 0x66, 0x2E, 0x91, 0xCF, 0x11, 0xA5, 0xD6, 0x28, 0xDB, 0x04, 0xC1, 0x00, 0x00,
];
const W64_WAVE: [u8; 16] = w64(*b"wave");
/// A Wave64 chunk's header: its GUID, and its size with this header.
const W64_HEAD: u64 = 24;

/// The GUID of the Wave64 chunk that is called `name` in a WAV file.
const fn w64(name: [u8; 4]) -> [u8; 16] {
    let [a, b, c, d] = name;
    [
        a, b, c, d, 0xF3, 0xAC, 0xD3, 0x11, 0x8C, 0xD1, 0x00, 0xC0, 0x4F, 0x8E, 0xDB, 0x8A,
    ]
}

/// What a WAV file's chunks say: its format (a WAVEFORMATEX), how many samples it has (when it says), and where its
/// sound is (its place and its length).
pub(crate) struct Wave {
    pub(crate) format: Vec<u8>,
    pub(crate) frames: Option<u64>,
    pub(crate) sound: (u64, u64),
}

/// The sound of a file of one of the containers here, and the container's name. `None` for any other file, and for a
/// coding that is not read.
pub(crate) fn open(reader: &SharedReader, head: &[u8]) -> Option<(&'static str, Coded)> {
    if head.starts_with(&W64_RIFF) {
        let wave = wave64(reader)?;
        let format = Format::of_wave(&wave.format).or_else(|| Format::of_wave_pcm(&wave.format))?;
        let bytes = Chunks::within(reader.clone(), wave.sound.0, wave.sound.1);
        Some(("Wave64", Coded::new(format, bytes, wave.frames)?))
    } else if head.starts_with(b".snd") {
        Some(("AU", au(reader, head)?))
    } else if head.starts_with(b"FORM") && head.get(8..12) == Some(b"AIFC") {
        Some(("AIFF", aifc_ima(reader)?))
    } else {
        None
    }
}

/// The speakers a Wave64 file's format names for its channels.
pub(crate) fn speakers(reader: &SharedReader) -> Option<Speakers> {
    let head = read(reader, 0, 16)?;
    if !head.starts_with(&W64_RIFF) {
        return None;
    }
    let format = wave64(reader)?.format;
    // WAVEFORMATEXTENSIBLE's dwChannelMask.
    if format.get(..2) != Some(&[0xFE, 0xFF]) {
        return None;
    }
    let mask = u32::from_le_bytes(*format.get(20..24)?.first_chunk::<4>()?);
    let channels = usize::from(u16::from_le_bytes(*format.get(2..4)?.first_chunk::<2>()?));
    let speakers: Speakers = Speaker::ALL
        .iter()
        .copied()
        .filter(|speaker| mask & speaker.mask_bit() != 0)
        .map(Some)
        .collect();
    (speakers.len() == channels).then_some(speakers)
}

/// The chunks of a Wave64 file, whose first GUID is `riff`.
fn wave64(reader: &SharedReader) -> Option<Wave> {
    let held = reader.len();
    if read(reader, W64_HEAD, 16)? != W64_WAVE {
        return None;
    }
    let mut at = W64_HEAD + 16;
    let (mut format, mut frames) = (None, None);
    for _ in 0..MOST_PARTS {
        let chunk = read(reader, at, 24)?;
        let name = chunk.get(..16)?;
        let size = u64::from_le_bytes(*chunk.last_chunk::<8>()?);
        let body = at.checked_add(W64_HEAD)?;
        if name == w64(*b"data") {
            // A writer that was stopped leaves no size, or more than the file has.
            let rest = held.saturating_sub(body);
            let size = size
                .checked_sub(W64_HEAD)
                .filter(|&size| size > 0)
                .map_or(rest, |size| size.min(rest));
            return Some(Wave {
                format: format?,
                frames,
                sound: (body, size),
            });
        }
        let size = size.checked_sub(W64_HEAD)?;
        if name == w64(*b"fmt ") {
            format = Some(read(
                reader,
                body,
                usize::try_from(size.min(MOST_FORMAT)).ok()?,
            )?);
        } else if name == w64(*b"fact") && size >= 8 {
            frames = read(reader, body, 8)
                .and_then(|fact| fact.first_chunk::<8>().copied())
                .map(u64::from_le_bytes);
        }
        // Chunks start at multiples of eight bytes.
        at = body.checked_add(size)?.checked_next_multiple_of(8)?;
    }
    None
}

/// The chunks of the WAV file `reader`, whose first bytes are `head`: also of an RF64 or BW64 file. `None` when it is
/// not one.
pub(crate) fn wave(reader: &SharedReader, head: &[u8]) -> Option<Wave> {
    if !matches!(head.get(..4), Some(b"RIFF" | b"RF64" | b"BW64"))
        || head.get(8..12) != Some(b"WAVE")
    {
        return None;
    }
    let mut at = 12u64;
    let (mut format, mut frames, mut long) = (None, None, None);
    for _ in 0..MOST_PARTS {
        let head = read(reader, at, 8)?;
        let size = le32(&head, 4);
        let body = at.checked_add(8)?;
        match &code_at(&head, 0) {
            // The sizes of the file and of its sound, and how many samples it has.
            b"ds64" => {
                let sizes = read(reader, body, 24)?;
                let number = |at: usize| {
                    let bytes = sizes.get(at..at + 8)?.first_chunk::<8>()?;
                    Some(u64::from_le_bytes(*bytes))
                };
                (long, frames) = (number(8), number(16));
            }
            b"fmt " => {
                let size = u64::from(size).min(MOST_FORMAT);
                format = Some(read(reader, body, usize::try_from(size).ok()?)?);
            }
            b"fact" => {
                let stated = read(reader, body, 4).map(|fact| le32(&fact, 0));
                // (An RF64's is in its `ds64` when it does not fit here.)
                if let Some(stated) = stated.filter(|&stated| stated != u32::MAX) {
                    frames = Some(u64::from(stated));
                }
            }
            b"data" => {
                // A writer that was stopped leaves 0, or more than the file has.
                let held = reader.len().saturating_sub(body);
                let stated = match size {
                    u32::MAX => long.unwrap_or(u64::MAX),
                    size => u64::from(size),
                };
                let size = if stated == 0 { held } else { stated.min(held) };
                return Some(Wave {
                    format: format?,
                    frames,
                    sound: (body, size),
                });
            }
            _ => {}
        }
        at = body.checked_add(u64::from(size) + u64::from(size & 1))?;
    }
    None
}

/// The sound of an `.au` file: six 32-bit numbers, the most significant byte first (the magic, where the sound starts,
/// its size, its encoding, its rate and its channels).
fn au(reader: &SharedReader, head: &[u8]) -> Option<Coded> {
    let number = |at: usize| Some(u32::from_be_bytes(*head.get(at..at + 4)?.first_chunk()?));
    let start = u64::from(number(4)?);
    let held = reader.len().checked_sub(start)?;
    // (All ones: not known when the header was written.)
    let size = match number(8)? {
        u32::MAX => held,
        size => u64::from(size).min(held),
    };
    let pcm = |bytes, is_float| {
        Coding::Pcm(Pcm {
            bytes,
            is_big_endian: true,
            is_float,
            is_unsigned: false,
        })
    };
    let coding = match number(12)? {
        1 => Coding::MuLaw,
        bytes @ 2..=5 => pcm(usize::try_from(bytes - 1).ok()?, false),
        6 => pcm(4, true),
        7 => pcm(8, true),
        27 => Coding::ALaw,
        _ => return None,
    };
    let channels = usize::try_from(number(20)?).ok()?;
    let format = Format::plain(coding, channels, number(16)?)?;
    Coded::new(format, Chunks::within(reader.clone(), start, size), None)
}

/// The sound of an AIFF-C file of QuickTime's `ima4`.
fn aifc_ima(reader: &SharedReader) -> Option<Coded> {
    let mut at = 12u64;
    let (mut format, mut sound) = (None, None);
    for _ in 0..MOST_PARTS {
        let Some(head) = read(reader, at, 8) else {
            break;
        };
        let size = u64::from(u32::from_be_bytes(code_at(&head, 4)));
        let body = at.checked_add(8)?;
        match &code_at(&head, 0) {
            b"COMM" => {
                // Channels, sample frames, the bits a sample, the rate (an 80-bit number), and how it is compressed.
                let common = read(reader, body, 22)?;
                if common.get(18..22) != Some(b"ima4") {
                    return None;
                }
                let channels = u16::from_be_bytes(*common.first_chunk::<2>()?);
                let frames = u64::from(u32::from_be_bytes(code_at(&common, 2)));
                let rate = extended(common.get(8..18)?.first_chunk()?)?;
                format = Some((Format::quicktime_ima(usize::from(channels), rate)?, frames));
            }
            b"SSND" => {
                // How far the sound is behind these two numbers, and the size of the blocks it is aligned to.
                let offset = u64::from(u32::from_be_bytes(code_at(&read(reader, body, 8)?, 0)));
                let start = body.checked_add(8)?.checked_add(offset)?;
                let stated = size.saturating_sub(8).saturating_sub(offset);
                let held = reader.len().saturating_sub(start);
                sound = Some((start, stated.min(held)));
            }
            _ => {}
        }
        if format.is_some() && sound.is_some() {
            break;
        }
        at = body.checked_add(size)?.checked_next_multiple_of(2)?;
    }
    let ((format, stated), (start, size)) = (format?, sound?);
    // The count is of packets (QuickTime's and every writer's since), or of the samples in them.
    let packets = size / format.block.max(1) as u64;
    let frames = (stated > packets).then_some(stated);
    Coded::new(format, Chunks::within(reader.clone(), start, size), frames)
}

/// An 80-bit floating-point number as a rate in Hz (the nearest one): a sign, an exponent of 15 bits, and 64 bits with
/// the leading one written out.
fn extended(bytes: &[u8; 10]) -> Option<u32> {
    let exponent = u16::from_be_bytes(*bytes.first_chunk::<2>()?);
    let mantissa = u64::from_be_bytes(*bytes.last_chunk::<8>()?);
    // 2^0 is 16383 and the leading one is bit 63.
    let down = 16_383u16.checked_add(63)?.checked_sub(exponent)?;
    let halves = mantissa.checked_shr(u32::from(down).checked_sub(1)?)?;
    let value = halves.checked_add(1)? >> 1;
    u32::try_from(value).ok().filter(|&rate| rate > 0)
}
