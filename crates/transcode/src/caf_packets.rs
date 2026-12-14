//! AAC and MP3 in a CAF file (M6.964), as Macs and iPhones write them. craft-audio decodes the stereo and mono of it, but
//! gives out the encoder's priming in front (1024 or 2112 samples of AAC, 1105 of MP3, that no source had: the sound came
//! 21 to 48 ms late and lost as much at its end), and no AAC of 5.1. Here the file's packets are read as the AAC (ADTS) or
//! MP3 file they would be, which [`crate::sound_file`] decodes, and the packet table says where the sound starts and how
//! long it is.
//!
//! From Apple's "Core Audio Format Specification" (the chunks, and the packet table's priming and remainder frames),
//! ISO/IEC 14496-1 7.2.6 (the descriptors in the magic cookie) and ISO/IEC 14496-3 1.6.2 and 1.A.2 (the configuration, and
//! the ADTS header).

use std::io;
use std::path::Path;
use std::sync::Arc;

use craft_audio::aac::{AudioSpecificConfig, SAMPLE_RATES};
use filmcraft_media::reader::{ByteReader, FileReader, SharedReader};

use crate::avi::{code_at, read};
use crate::own_sound::{Chunks, caf_chunk};

/// The bytes of an ADTS header without a checksum, and the most a frame has with it (its length is 13 bits).
const HEADER: usize = 7;
const MOST_FRAME: u64 = (1 << 13) - 1;
/// The samples a channel has in a packet of AAC LC.
const AAC_SAMPLES: u32 = 1_024;
/// The largest packet table read: 24 hours of packets with two bytes of size each have a third of it.
const MOST_TABLE: u64 = 1 << 25;
/// The most packets a file has: 24 hours at 96 kHz have half of them.
const MOST_PACKETS: u64 = 1 << 24;
/// The largest magic cookie read.
const MOST_COOKIE: u64 = 1 << 12;
/// The object type of AAC LC.
const LOW_COMPLEXITY: u8 = 2;

/// The packets of a CAF file.
pub(crate) struct CafPackets {
    /// The file they would be, and the extension of such files.
    pub(crate) file: SharedReader,
    pub(crate) extension: &'static str,
    /// The samples in front that are the encoder's, and how many there are behind them.
    pub(crate) priming: u64,
    pub(crate) samples: u64,
}

/// Packets of AAC in a file, read as the ADTS file they would be.
struct AdtsFrames {
    reader: SharedReader,
    /// The header of a frame but for its length.
    header: [u8; HEADER],
    /// Where each packet is in the file, and (in `starts`) its frame in the ADTS file.
    places: Vec<u64>,
    starts: Vec<u64>,
    length: u64,
}

impl AdtsFrames {
    /// The header of the frame `length` bytes long.
    fn header_of(&self, length: u64) -> [u8; HEADER] {
        let mut header = self.header;
        let length = length.min(MOST_FRAME);
        let parts = [length >> 11, (length >> 3) & 0xFF, (length & 7) << 5];
        for (byte, part) in header.iter_mut().skip(3).zip(parts) {
            *byte |= u8::try_from(part).unwrap_or(0);
        }
        header
    }
}

impl ByteReader for AdtsFrames {
    fn len(&self) -> u64 {
        self.length
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let past_end = || io::Error::new(io::ErrorKind::UnexpectedEof, "past the last packet");
        let mut index = self
            .starts
            .partition_point(|&start| start <= offset)
            .saturating_sub(1);
        let (mut at, mut left) = (offset, buf);
        while !left.is_empty() {
            let (Some(&start), Some(&place)) = (self.starts.get(index), self.places.get(index))
            else {
                return Err(past_end());
            };
            let end = self.starts.get(index + 1).copied().unwrap_or(self.length);
            let within = at.checked_sub(start).ok_or_else(past_end)?;
            let header = self.header_of(end.saturating_sub(start));
            let from_header = usize::try_from(within)
                .ok()
                .and_then(|within| header.get(within..))
                .unwrap_or_default();
            let count = if from_header.is_empty() {
                usize::try_from(end.saturating_sub(at)).unwrap_or(usize::MAX)
            } else {
                from_header.len()
            }
            .min(left.len());
            if count == 0 {
                return Err(past_end());
            }
            let (now, later) = left.split_at_mut(count);
            if from_header.is_empty() {
                let inside = within.saturating_sub(HEADER as u64);
                self.reader.read_at(place.saturating_add(inside), now)?;
            } else {
                for (byte, header) in now.iter_mut().zip(from_header) {
                    *byte = *header;
                }
            }
            left = later;
            at = at.saturating_add(count as u64);
            if at >= end {
                index += 1;
            }
        }
        Ok(())
    }
}

/// What the packet table of a CAF file says.
struct Table {
    packets: u64,
    /// The samples of the sound, and those of the encoder in front of them.
    valid: u64,
    priming: u64,
    /// The packets' sizes, as they are written.
    sizes: Vec<u8>,
}

impl Table {
    fn read(reader: &SharedReader) -> Option<Self> {
        let (table, size) = caf_chunk(reader, b"pakt")?;
        let size = usize::try_from(size.min(MOST_TABLE)).ok()?;
        let table = read(reader, table, size)?;
        let long = |at: usize| {
            let value = i64::from_be_bytes(*table.get(at..)?.first_chunk()?);
            u64::try_from(value).ok()
        };
        let priming = i32::from_be_bytes(*table.get(16..)?.first_chunk()?);
        Some(Self {
            packets: long(0)?.min(MOST_PACKETS),
            valid: long(8)?,
            priming: u64::try_from(priming).ok()?,
            sizes: table.get(24..)?.to_vec(),
        })
    }

    /// The samples of the sound when there are `packets` of `samples` each.
    fn samples(&self, packets: u64, samples: u32) -> Option<u64> {
        let decoded = packets.checked_mul(u64::from(samples))?;
        let after = decoded.checked_sub(self.priming)?;
        Some(after.min(self.valid)).filter(|samples| *samples > 0)
    }
}

/// The AAC LC or the MP3 of the CAF file `reader`; `None` when it has another kind of sound, or is damaged.
pub(crate) fn open(reader: &SharedReader) -> Option<CafPackets> {
    let desc = read(reader, caf_chunk(reader, b"desc")?.0, 32)?;
    let [packet_bytes, samples, channels] =
        [16, 20, 24].map(|at| u32::from_be_bytes(code_at(&desc, at)));
    let (sound, held) = caf_chunk(reader, b"data")?;
    // (An edit count is in front of the packets.)
    let (sound, held) = (sound.checked_add(4)?, held.checked_sub(4)?);
    match &code_at(&desc, 8) {
        b"aac " if samples == AAC_SAMPLES => {}
        b".mp3" => {
            let table = Table::read(reader)?;
            return Some(CafPackets {
                file: Arc::new(Chunks::within(reader.clone(), sound, held)),
                extension: "mp3",
                priming: table.priming,
                samples: table.samples(table.packets, samples)?,
            });
        }
        _ => return None,
    }
    let rate = f64::from_be_bytes(*desc.first_chunk::<8>()?).round() as u32;
    let (index, channels) = match configuration(reader) {
        Some(told) => told?,
        None => {
            let index = SAMPLE_RATES.iter().position(|known| *known == rate)?;
            (u8::try_from(index).ok()?, u8::try_from(channels).ok()?)
        }
    };
    // (Seven is 7.1, of which more than one layout is in use: left to craft-audio.)
    if !(1..=6).contains(&channels) {
        return None;
    }

    let table = Table::read(reader)?;
    let mut sizes = table.sizes.iter();
    let (mut place, end) = (sound, sound.checked_add(held)?);
    let (mut places, mut starts, mut length) = (Vec::new(), Vec::new(), 0u64);
    for _ in 0..table.packets {
        let size = match packet_bytes {
            0 => next_size(&mut sizes),
            bytes => Some(u64::from(bytes)),
        };
        let next = size.and_then(|size| place.checked_add(size));
        let (Some(size), Some(next)) = (size, next.filter(|next| *next <= end)) else {
            // Cut short: what is there plays.
            break;
        };
        let frame = size.checked_add(HEADER as u64)?;
        if frame > MOST_FRAME {
            return None;
        }
        places.push(place);
        starts.push(length);
        length = length.checked_add(frame)?;
        place = next;
    }
    let samples = table.samples(u64::try_from(places.len()).ok()?, samples)?;
    // ISO/IEC 14496-3 1.A.2.2: the syncword, MPEG-4, no checksum; the profile (AAC LC), the rate's index, the channel
    // configuration; a frame's length; a buffer fullness of all ones (a variable rate); one block of sound.
    let header = [
        0xFF,
        0xF1,
        (1 << 6) | (index << 2) | (channels >> 2),
        (channels & 3) << 6,
        0,
        0x1F,
        0xFC,
    ];
    Some(CafPackets {
        file: Arc::new(AdtsFrames {
            reader: reader.clone(),
            header,
            places,
            starts,
            length,
        }),
        extension: "aac",
        priming: table.priming,
        samples,
    })
}

/// The next packet's size in the packet table: seven bits a byte, the first ones first, the last byte without its top
/// bit.
fn next_size<'a>(bytes: &mut impl Iterator<Item = &'a u8>) -> Option<u64> {
    let mut size = 0u64;
    for _ in 0..5 {
        let byte = *bytes.next()?;
        size = (size << 7) | u64::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            return Some(size);
        }
    }
    None
}

/// The index of the sample rate and the channel configuration in the file's magic cookie (an ES descriptor with the
/// decoder's AudioSpecificConfig in it). `None` without such a cookie, `Some(None)` when it is not plain AAC LC.
fn configuration(reader: &SharedReader) -> Option<Option<(u8, u8)>> {
    let (cookie, size) = caf_chunk(reader, b"kuki")?;
    let cookie = read(reader, cookie, usize::try_from(size.min(MOST_COOKIE)).ok()?)?;
    let config = decoder_config(&cookie)?;
    let told = AudioSpecificConfig::parse(config).ok();
    Some(
        told.filter(|told| told.object_type == LOW_COMPLEXITY)
            .map(|told| (told.sf_index, told.channel_config)),
    )
}

/// The DecoderSpecificInfo in the descriptors `cookie`: an ES_Descriptor (3), with a DecoderConfigDescriptor (4) in it,
/// with that (5) in it.
fn decoder_config(cookie: &[u8]) -> Option<&[u8]> {
    let mut rest = cookie;
    // A descriptor is a tag, a length (seven bits a byte) and a body; of the outer two, what is in front of the next.
    for (tag, front) in [(3, 3), (4, 13), (5, 0)] {
        let (found, after) = rest.split_first()?;
        if *found != tag {
            return None;
        }
        let mut bytes = after.iter();
        let size = usize::try_from(next_size(&mut bytes)?).ok()?;
        let body = bytes.as_slice();
        rest = body.get(..size.min(body.len()))?.get(front..)?;
    }
    Some(rest)
}

/// Whether the sound of `path` was decoded with the encoder's priming in front before M6.964: AAC or MP3 in a CAF file.
/// It is made again.
#[must_use]
pub fn priming_was_heard(path: &Path) -> bool {
    let is_caf = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("caf"));
    let sound = || {
        let reader: SharedReader = Arc::new(FileReader::open(path).ok()?);
        open(&reader)
    };
    is_caf && sound().is_some_and(|sound| sound.priming > 0)
}
