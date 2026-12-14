//! What a decoder's buffers take of a stream, so that it is not sent more than they have room for (M6.917, M6.918).

use crate::StreamKind;
use std::collections::VecDeque;

/// The bytes of the stream in one transport packet, at the most.
const TS_PAYLOAD: u64 = 184;
/// The buffer of H.264 video: 30 Mbit, what DiscCraft's encoder keeps to (and Encore CS6's says for 1080p). The decoder
/// of ITU-T H.222.0 2.14.3.1 has more at level 4.1.
const H264_BUFFER: u64 = 30_000_000 / 8;
/// The longest MPEG-2 video waits in the buffer (27 MHz): ITU-T H.222.0 2.4.2.7 allows a second (but for still
/// pictures); Encore CS6 sends every stream 0.9 s ahead.
const MPEG2_LONGEST_WAIT: u64 = 24_300_000;
/// The buffer of MPEG-2 video whose sequence header cannot be read: main level's, the smaller one.
const MAIN_LEVEL_BUFFER: u64 = 229_376;

/// What a transport buffer holds (ITU-T H.222.0 2.4.2.4, for every stream), and a transport packet, in bytes.
const TRANSPORT_BUFFER: u64 = 512;
const TRANSPORT_PACKET: u64 = 188;
/// How long a packet takes to leave the transport buffer (27 MHz): of main-level MPEG-2 video at 18 Mbit/s (ITU-T
/// H.222.0 2.4.2.4: 1.2 times the level's highest rate), of AC-3 sound at 2 Mbit/s (ATSC A/52 Annex A). High-level
/// MPEG-2's leaves faster than a clip brings it, and H.264's at level 4.1; what players do with LPCM and DTS is not
/// in a public document.
pub(crate) const MAIN_LEVEL_LEAK: u64 = TRANSPORT_PACKET * 8 * 27_000_000 / 18_000_000;
const AC3_LEAK: u64 = TRANSPORT_PACKET * 8 * 27_000_000 / 2_000_000;

/// What the decoder holds of a stream.
pub(crate) struct Decoder {
    /// How long a packet takes to leave the transport buffer (27 MHz; 0: it is gone before the next one comes), and when
    /// the buffer is empty if nothing more comes.
    leak: u64,
    empty_at: u64,
    video: Option<VideoBuffer>,
}

impl Decoder {
    /// The decoder of a stream of `kind` that starts with `first` (a video stream's first picture and the headers before
    /// it).
    pub(crate) fn new(kind: StreamKind, first: &[u8]) -> Self {
        let leak = match kind {
            StreamKind::Ac3 => AC3_LEAK,
            StreamKind::Mpeg2Video if main_level(first) => MAIN_LEVEL_LEAK,
            _ => 0,
        };
        Self {
            leak,
            empty_at: 0,
            video: VideoBuffer::new(kind, first),
        }
    }

    /// The least time between its packets when many come one after another (27 MHz).
    pub(crate) fn leak(&self) -> u64 {
        self.leak
    }

    /// From when (27 MHz) one more packet of a unit decoded at `deadline` may come.
    pub(crate) fn room_at(&self, deadline: u64) -> u64 {
        let ahead = self.leak * (TRANSPORT_BUFFER - TRANSPORT_PACKET) / TRANSPORT_PACKET;
        let video = self.video.as_ref();
        video
            .map_or(0, |buffer| buffer.room_at(deadline))
            .max(self.empty_at.saturating_sub(ahead))
    }

    /// Takes a packet, sent at `now`, of the unit decoded at `deadline`.
    pub(crate) fn push(&mut self, now: u64, deadline: u64) {
        self.empty_at = self.empty_at.max(now).saturating_add(self.leak);
        if let Some(buffer) = self.video.as_mut() {
            buffer.push(now, deadline);
        }
    }
}

/// The data of one video stream that are in the decoder and not decoded yet.
struct VideoBuffer {
    /// Its size in bytes.
    size: u64,
    /// The longest anything waits in it (27 MHz), if there is a limit.
    longest_wait: Option<u64>,
    /// The bytes in it.
    held: u64,
    /// When each picture's are taken out (27 MHz), and how many, in decoding order.
    pictures: VecDeque<(u64, u64)>,
}

impl VideoBuffer {
    /// The buffer of a stream of `kind` that starts with `first` (its first picture and the headers before it).
    fn new(kind: StreamKind, first: &[u8]) -> Option<Self> {
        let (size, longest_wait) = match kind {
            StreamKind::H264Video => (H264_BUFFER, None),
            StreamKind::Mpeg2Video => (
                vbv_buffer_size(first).unwrap_or(MAIN_LEVEL_BUFFER),
                Some(MPEG2_LONGEST_WAIT),
            ),
            _ => return None,
        };
        Some(Self {
            size,
            longest_wait,
            held: 0,
            pictures: VecDeque::new(),
        })
    }

    /// From when (27 MHz) one more packet of a picture decoded at `deadline` may come: there is room for it, and it does
    /// not wait too long.
    fn room_at(&self, deadline: u64) -> u64 {
        let waits = self
            .longest_wait
            .map_or(0, |longest| deadline.saturating_sub(longest));
        let mut held = self.held;
        let mut room = 0;
        for (decoded, bytes) in &self.pictures {
            if held.saturating_add(TS_PAYLOAD) <= self.size {
                break;
            }
            held = held.saturating_sub(*bytes);
            room = *decoded;
        }
        room.max(waits)
    }

    /// Takes a packet, sent at `now`, of the picture decoded at `deadline`.
    fn push(&mut self, now: u64, deadline: u64) {
        while let Some((_, bytes)) = self.pictures.pop_front_if(|(decoded, _)| *decoded <= now) {
            self.held = self.held.saturating_sub(bytes);
        }
        self.held = self.held.saturating_add(TS_PAYLOAD);
        match self.pictures.back_mut() {
            Some((decoded, bytes)) if *decoded == deadline => {
                *bytes = bytes.saturating_add(TS_PAYLOAD);
            }
            _ => self.pictures.push_back((deadline, TS_PAYLOAD)),
        }
    }
}

/// Whether an MPEG-2 sequence extension says main level or low level (ITU-T H.262 6.2.2.3 and 8.2: 4 bits of identifier,
/// then profile_and_level_indication, its last 4 bits the level: 8 and 10).
fn main_level(data: &[u8]) -> bool {
    after_start_code(data, 0xB5)
        .filter(|extension| extension.first().is_some_and(|byte| byte >> 4 == 1))
        .and_then(|extension| extension.get(1))
        .is_some_and(|byte| matches!(byte >> 4, 8 | 10))
}

/// The VBV buffer (bytes) an MPEG-2 sequence header and its extension ask for (ITU-T H.262 6.2.2.1 and 6.2.2.3:
/// vbv_buffer_size, 10 bits and 8 more, in units of 16 kbit).
fn vbv_buffer_size(data: &[u8]) -> Option<u64> {
    let header = after_start_code(data, 0xB3)?;
    // 12 + 12 bits of size, 4 + 4 of shape and rate, 18 of bit rate, a marker, then the buffer.
    let low = (u64::from(*header.get(6)?) & 0x1F) << 5 | u64::from(*header.get(7)?) >> 3;
    // The sequence extension (its identifier is 1): 4 + 8 + 1 + 2 + 2 + 2 bits, 12 of bit rate, a marker, the buffer.
    let high = after_start_code(header, 0xB5)
        .filter(|extension| extension.first().is_some_and(|byte| byte >> 4 == 1))
        .and_then(|extension| extension.get(4))
        .map_or(0, |byte| u64::from(*byte));
    let units = high << 10 | low;
    (units > 0).then(|| units.saturating_mul(2048))
}

/// What follows the first start code `code` in `data`.
fn after_start_code(data: &[u8], code: u8) -> Option<&[u8]> {
    let at = data
        .windows(4)
        .position(|window| window == [0, 0, 1, code])?;
    data.get(at.checked_add(4)?..)
}

#[cfg(test)]
mod tests {
    use super::{Decoder, VideoBuffer, main_level, vbv_buffer_size};
    use crate::StreamKind;

    /// A sequence header with a VBV buffer of `units` (16 kbit each), with its extension.
    fn sequence(units: u32) -> Vec<u8> {
        let low = units & 0x3FF;
        let mut data = vec![0, 0, 1, 0xB3, 0x2D, 0x01, 0xE0, 0x34, 0x27, 0x10];
        data.push(0x20 | (low >> 5) as u8);
        data.push((low << 3) as u8);
        data.extend_from_slice(&[
            0,
            0,
            1,
            0xB5,
            0x14,
            0x8A,
            0x00,
            0x01,
            (units >> 10) as u8,
            0,
        ]);
        data
    }

    #[test]
    fn the_vbv_buffer_is_read_from_the_sequence_header() {
        assert_eq!(vbv_buffer_size(&sequence(112)), Some(229_376));
        assert_eq!(vbv_buffer_size(&sequence(597)), Some(1_222_656));
        assert_eq!(vbv_buffer_size(&sequence(1120)), Some(2_293_760));
        assert_eq!(vbv_buffer_size(&sequence(0)), None);
        for len in 0..12 {
            assert_eq!(vbv_buffer_size(&sequence(112)[..len]), None);
        }
    }

    #[test]
    fn main_level_is_read_from_the_sequence_extension() {
        let mut data = sequence(112);
        assert!(main_level(&data));
        // High level: 0x14, 0x4A.
        data[17] = 0x4A;
        assert!(!main_level(&data));
        assert!(!main_level(&data[..17]));
        assert!(!main_level(&[]));
    }

    /// M6.918: after two packets in a row there is room again when 52 bytes have left the 512 bytes.
    #[test]
    fn a_packet_waits_for_the_transport_buffer() {
        let mut sound = Decoder::new(StreamKind::Ac3, &[]);
        assert_eq!(sound.leak(), 20_304);
        for _ in 0..2 {
            assert!(sound.room_at(u64::MAX) <= 1_000_000);
            sound.push(1_000_000, u64::MAX);
        }
        assert_eq!(sound.room_at(u64::MAX), 1_000_000 + 52 * 108);
        sound.push(2_000_000, u64::MAX);
        assert!(sound.room_at(u64::MAX) < 2_000_000);
        assert_eq!(Decoder::new(StreamKind::H264Video, &[]).leak(), 0);
        assert_eq!(
            Decoder::new(StreamKind::Mpeg2Video, &sequence(112)).leak(),
            2_256
        );
    }

    #[test]
    fn there_is_room_when_pictures_are_decoded() {
        let mut buffer = VideoBuffer::new(StreamKind::Mpeg2Video, &sequence(1)).unwrap();
        // 2,048 bytes: eleven packets.
        for index in 0..11 {
            assert_eq!(buffer.room_at(1_000_000), 0);
            buffer.push(index, if index < 5 { 1_000_000 } else { 2_000_000 });
        }
        assert_eq!(buffer.room_at(3_000_000), 1_000_000);
        buffer.push(1_000_000, 3_000_000);
        assert_eq!(buffer.held, 7 * 184);
        // Not more than 0.9 s before it is decoded.
        assert_eq!(buffer.room_at(30_000_000), 5_700_000);
        assert!(VideoBuffer::new(StreamKind::Ac3, &[]).is_none());
    }
}
