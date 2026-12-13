//! Whether a title's video can be sent in time beside its sound, found from the sizes of its pictures without
//! multiplexing it (M6.868).

use super::schedule::{VIDEO_NO_HDR_CAPACITY, VIDEO_PTS_CAPACITY, VideoBuffer};
use super::{MuxError, pack};

/// One coded picture of a video, in decoding order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodedPicture {
    /// Its bytes, with the headers in front of it.
    pub bytes: u64,
    /// When it is decoded (27 MHz; the first one's lead over the first pack is in it, as a parsed stream has it).
    pub dts: i64,
    /// A GOP starts with it.
    pub gop_start: bool,
}

/// The most sound one pack carries (AC-3 and DTS; LPCM a little less).
const AUDIO_CAPACITY: u64 = 2016;

/// What DTS of `rate` bits a second takes of the mux rate with its packs, which hold whole frames: only one `frame` of
/// 1,024 bytes (768 kbit/s) goes in each, which takes the room of two. (The usual ones, of 1,006 and 2,013 bytes, fill
/// them, and count as they are.)
#[must_use]
pub fn packed_dts_rate(rate: u32, frame: crate::es::DtsFrame) -> u32 {
    let length = u64::try_from(frame.len).unwrap_or(u64::MAX).max(1);
    let filled = AUDIO_CAPACITY.saturating_sub(AUDIO_CAPACITY % length);
    if filled == 0 || filled.saturating_mul(10) >= AUDIO_CAPACITY * 9 {
        return rate;
    }
    let packed = u64::from(rate).saturating_mul(AUDIO_CAPACITY) / filled;
    u32::try_from(packed).unwrap_or(u32::MAX)
}

/// How far a pack's time here may be from the multiplexer's (27 MHz: a few packs), whose packs are not counted to the
/// byte.
const SLACK: i64 = 135_000;

/// Whether a title's data are sent by the time they are decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sent {
    InTime,
    /// With so little to spare that the multiplexer may take it or not.
    Barely,
    Late,
}

/// How `pictures` can be sent beside sound of `audio_rate` bits a second.
#[must_use]
pub fn sent(pictures: &[CodedPicture], audio_rate: u32) -> Sent {
    if send(pictures, audio_rate, -SLACK).is_ok() {
        Sent::InTime
    } else if send(pictures, audio_rate, SLACK).is_ok() {
        Sent::Barely
    } else {
        Sent::Late
    }
}

/// Sends `pictures` beside sound of `audio_rate` bits a second, as the multiplexer does (a pack of the stream that is
/// due first, at the mux rate, the video as far ahead as the decoder's buffer has room), without the bytes: an error
/// where data come more than `slack` after they are decoded.
fn send(pictures: &[CodedPicture], audio_rate: u32, slack: i64) -> Result<(), MuxError> {
    // A pack in which a picture starts has its times too.
    let capacity = |starts: bool| match starts {
        true => VIDEO_PTS_CAPACITY as u64,
        false => VIDEO_NO_HDR_CAPACITY as u64,
    };
    // A pack of sound lasts this long.
    let sound = (audio_rate > 0)
        .then(|| AUDIO_CAPACITY.saturating_mul(8 * 27_000_000) / u64::from(audio_rate))
        .and_then(|ticks| i64::try_from(ticks).ok());
    let Some(first) = pictures.first() else {
        return Ok(());
    };
    let mut buffer = VideoBuffer::default();
    let (mut scr, mut rem) = (0_i128, 0_i128);
    let mut sound_due = first.dts;
    // The bytes of the picture that went with the pack before.
    let mut sent_ahead = 0_u64;
    for (index, picture) in pictures.iter().enumerate() {
        if picture.gop_start {
            // The NAV pack; a GOP's video starts in a pack of its own.
            (scr, rem) = pack::next_scr(scr, rem, None)?;
            sent_ahead = 0;
        }
        let due = picture.dts.saturating_add(slack);
        let mut starts = sent_ahead == 0;
        let mut left = picture.bytes.saturating_sub(sent_ahead);
        sent_ahead = sent_ahead.saturating_sub(picture.bytes);
        while left > 0 {
            while let Some(lasts) = sound.filter(|_| sound_due < picture.dts) {
                (scr, rem) =
                    pack::next_scr(scr, rem, Some(sound_due.saturating_add(SLACK.max(slack))))?;
                sound_due = sound_due.saturating_add(lasts);
            }
            let (earliest, _) = pack::next_scr(scr, rem, None)?;
            let room = buffer.room_at(earliest);
            (scr, rem) = pack::next_video_scr(scr, rem, due, room)?;
            buffer.push(picture.dts);
            let next_joins = pictures
                .get(index.saturating_add(1))
                .is_some_and(|next| !next.gop_start);
            let carries = capacity(starts || (next_joins && left < capacity(false)));
            starts = false;
            if next_joins && left < carries {
                sent_ahead = carries - left;
            }
            left = left.saturating_sub(carries);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{CodedPicture, Sent, sent};
    use crate::es::ac3::Ac3Frame;
    use crate::es::mpeg2v::{Picture, SequenceInfo};
    use crate::es::{Ac3Stream, PictureType, VideoStream};
    use crate::mux::{AudioSource, MuxInput, mux_vobs};
    use crate::sink::MemorySink;

    const FRAME: i64 = 900_900;

    /// `gops` GOPs of 15 pictures (I B B P …, in decoding order I P B B …) at `rate` bits a second, their sizes uneven.
    fn video(gops: usize, rate: u64, seed: u64) -> VideoStream {
        let mut random = seed;
        let mut pictures = Vec::new();
        let mut offset = 0;
        for index in 0..gops * 15 {
            let in_gop = index % 15;
            let (kind, share) = match in_gop {
                0 => (PictureType::I, 40),
                _ if in_gop % 3 == 1 => (PictureType::P, 20),
                _ => (PictureType::B, 8),
            };
            // I and five P (the last GOP's B fewer): 15 pictures of 40 + 5 x 20 + 9 x 8 shares on the average.
            random = random
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            let noise = 85 + (random >> 40) % 31;
            let gop_bytes = rate * 1001 / 30_000 * 15 / 8;
            let len = (gop_bytes * share * noise / (212 * 100)) as usize;
            let dts = 8_100_000 + index as i64 * FRAME;
            pictures.push(Picture {
                offset,
                len,
                kind,
                temporal_reference: in_gop as u16,
                gop_start: in_gop == 0,
                closed_gop: true,
                broken_link: false,
                has_sequence_header: in_gop == 0,
                top_field_first: true,
                repeat_first_field: false,
                progressive_frame: false,
                duration: FRAME,
                pts: dts + FRAME,
                dts,
            });
            offset += len;
        }
        VideoStream {
            sequence: SequenceInfo {
                width: 720,
                height: 480,
                aspect_code: 2,
                frame_rate_code: 4,
                bit_rate_400: 24_500,
                vbv_buffer_size: 112,
                progressive_sequence: false,
                profile_level: 0x48,
            },
            pictures,
            has_sequence_end: true,
        }
    }

    /// Whether the multiplexer takes `video` beside Dolby Digital frames of `audio` bits a second.
    fn muxes(video: &VideoStream, audio: u32) -> bool {
        let len = (audio / 8 * 32 / 1000) as usize;
        let count = (video.pictures.len() as i64 * FRAME / 864_000) as usize;
        let frames = (0..count)
            .map(|index| Ac3Frame {
                offset: index * len,
                len,
                pts: 8_100_000 + FRAME + index as i64 * 864_000,
            })
            .collect();
        let stream = Ac3Stream {
            sample_rate: 48_000,
            bit_rate_kbps: audio / 1000,
            channels: 2,
            lfe: false,
            acmod: 2,
            frames,
        };
        let bytes = video.pictures.iter().map(|picture| picture.len).sum();
        let (bytes, sound) = (vec![0_u8; bytes], vec![0_u8; count * len]);
        let input = MuxInput {
            video,
            video_data: &bytes,
            audio: vec![AudioSource::Ac3 {
                stream: &stream,
                data: &sound,
            }],
            audio_start_pts: 8_100_000 + FRAME,
            subpictures: Vec::new(),
            cell_starts: vec![0],
            vob_id: 1,
            ntsc: true,
        };
        let result = mux_vobs(&input, &mut MemorySink::default());
        let told = |error: &crate::mux::MuxError| matches!(error, crate::mux::MuxError::Late(_));
        assert!(result.as_ref().err().is_none_or(told), "{result:?}");
        result.is_ok()
    }

    /// M6.868: DTS whose frames do not fill the packs takes the room of what does: in the multiplexer's packs, as counted.
    #[test]
    fn dts_frames_that_leave_packs_empty_count_for_the_room_they_take() {
        let packed = |len: usize, rate: u32| {
            let frame = crate::es::DtsFrame {
                len,
                sample_rate: 48_000,
                channels: 2,
            };
            super::packed_dts_rate(rate, frame)
        };
        assert_eq!(packed(1_006, 754_500), 754_500);
        assert_eq!(packed(2_013, 1_509_750), 1_509_750);
        assert_eq!(packed(1_024, 768_000), 1_512_000);
        assert_eq!(packed(4_096, 3_072_000), 3_072_000);

        // Five seconds of video beside 468 frames: a pack each.
        let video = video(10, 2_000_000, 1);
        let frames = (0..468)
            .map(|index| Ac3Frame {
                offset: index * 1_024,
                len: 1_024,
                pts: 8_100_000 + FRAME + index as i64 * 288_000,
            })
            .collect();
        let stream = crate::es::DtsStream {
            sample_rate: 48_000,
            bit_rate_kbps: 768,
            channels: 2,
            lfe: false,
            frame_samples: 512,
            frames,
        };
        let bytes = vec![0_u8; video.pictures.iter().map(|picture| picture.len).sum()];
        let sound = vec![0_u8; 468 * 1_024];
        let mut sink = MemorySink::default();
        let input = MuxInput {
            video: &video,
            video_data: &bytes,
            audio: vec![AudioSource::Dts {
                stream: &stream,
                data: &sound,
            }],
            audio_start_pts: 8_100_000 + FRAME,
            subpictures: Vec::new(),
            cell_starts: vec![0],
            vob_id: 1,
            ntsc: true,
        };
        let result = mux_vobs(&input, &mut sink);
        assert!(result.is_ok(), "{result:?}");
        let packs = sink.sectors.iter();
        // (Private stream 1, after the 14 bytes of the pack header.)
        let sounds = packs.filter(|pack| pack.get(14..18) == Some(&[0, 0, 1, 0xBD]));
        assert_eq!(sounds.count(), 468);
    }

    /// M6.868: what the multiplexer will refuse is told from the sizes of the pictures: what it takes is never called
    /// late, and what it refuses is never called in time.
    #[test]
    fn a_rate_the_multiplexer_takes_is_told_from_the_pictures() {
        for (seed, rate) in [
            (1, 8_000_000),
            (2, 8_600_000),
            (3, 9_200_000),
            (4, 9_700_000),
        ] {
            let video = video(20, rate, seed);
            let coded: Vec<CodedPicture> = video
                .pictures
                .iter()
                .map(|picture| CodedPicture {
                    bytes: picture.len as u64,
                    dts: picture.dts,
                    gop_start: picture.gop_start,
                })
                .collect();
            let first = |takes: &dyn Fn(u32) -> bool| {
                (1..60_u32)
                    .map(|step| step * 50_000)
                    .find(|audio| !takes(*audio))
                    .unwrap_or(u32::MAX)
            };
            let refused = first(&|audio| muxes(&video, audio));
            let barely = first(&|audio| sent(&coded, audio) == Sent::InTime);
            let late = first(&|audio| sent(&coded, audio) != Sent::Late);
            assert!(
                refused < u32::MAX
                    && (refused..=refused + 100_000).contains(&late)
                    && (refused - 150_000..=refused).contains(&barely),
                "{rate}: the multiplexer refuses {refused}, told {barely} to {late}"
            );
        }
    }
}
