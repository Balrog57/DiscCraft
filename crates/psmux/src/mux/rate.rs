//! Whether a title's video can be sent in time beside its sound, found from the sizes of its pictures without
//! multiplexing it (M6.868).

use super::schedule::{
    LPCM_DATA_CAPACITY, MPEG_AUDIO_DATA_CAPACITY, VIDEO_NO_HDR_CAPACITY, VIDEO_PTS_CAPACITY,
    VideoBuffer,
};
use super::{GopSpan, MuxError, gops_per_vobu, pack};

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

/// The packs (of 2,048 bytes) that a DVD's drive reads, in tenths of a pack a second.
const PACKS: u64 = 10_080_000 * 10 / (2048 * 8);
/// The most sound one pack carries (AC-3, whose frames go on in the next one, and DTS).
const AUDIO_CAPACITY: u64 = 2016;

/// What LPCM of `rate` bits a second takes of the mux rate with its packs (M6.1037), as the rate of sound that fills
/// them. They hold whole frames, of a 600th of a second: of 16 bits at 48 kHz six stereo ones (1,920 bytes), but two of
/// five channels (1,600) and only one of eight (1,280).
#[must_use]
pub fn packed_lpcm_rate(rate: u32) -> u32 {
    in_packs(rate, u64::from(rate / (8 * 600)), LPCM_DATA_CAPACITY)
}

/// What 48 kHz MPEG audio of `rate` bits a second takes of the mux rate with its packs (M6.1037), as
/// [`packed_lpcm_rate`]: whole frames, of 24 milliseconds, one of 384 kbit/s (1,152 bytes) in each.
#[must_use]
pub fn packed_mpeg_rate(rate: u32) -> u32 {
    in_packs(rate, u64::from(rate / 1000 * 3), MPEG_AUDIO_DATA_CAPACITY)
}

/// The rate of sound that takes as many packs, filled, as that of `rate` whose packs hold as many frames of `frame` bytes
/// as go into `capacity`.
fn in_packs(rate: u32, frame: u64, capacity: usize) -> u32 {
    let capacity = u64::try_from(capacity).unwrap_or(AUDIO_CAPACITY);
    let filled = capacity.saturating_sub(capacity % frame.max(1));
    if filled == 0 {
        return rate;
    }
    let packed = u64::from(rate).saturating_mul(AUDIO_CAPACITY) / filled;
    u32::try_from(packed).unwrap_or(u32::MAX)
}

/// The highest bit rate a video can have all along beside sound that takes `packed` bits a second in its packs
/// ([`packed_lpcm_rate`] and the others): what the mux rate of 10.08 Mbit/s leaves, with a NAV pack every 0.4 s and what
/// the video's own packs take (M6.1037).
#[must_use]
pub fn video_room(packed: u32) -> u32 {
    const NAV: u64 = 25;
    // The times of 30 pictures a second.
    const TIMES: u64 = 30 * 8 * (VIDEO_NO_HDR_CAPACITY - VIDEO_PTS_CAPACITY) as u64;
    let sound = u64::from(packed)
        .saturating_mul(10)
        .div_ceil(AUDIO_CAPACITY * 8);
    let packs = PACKS.saturating_sub(NAV).saturating_sub(sound);
    let bits = packs.saturating_mul(VIDEO_NO_HDR_CAPACITY as u64 * 8) / 10;
    u32::try_from(bits.saturating_sub(TIMES)).unwrap_or(u32::MAX)
}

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

/// How long `packs` packs take at the mux rate (27 MHz).
#[must_use]
pub fn time_of_packs(packs: u32) -> i64 {
    i64::from(packs).saturating_mul(2048 * 8 * 27_000_000 / 10_080_000)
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

/// The rate of a stream with `packs` full packs a second.
#[must_use]
pub fn rate_of_packs(packs: u32) -> u32 {
    packs.saturating_mul(AUDIO_CAPACITY as u32 * 8)
}

/// How `pictures` can be sent beside sound that takes `audio_rate` bits a second in its packs ([`packed_lpcm_rate`] and the
/// others; Dolby Digital its own rate), and up to `subtitles` packs of subtitles at one time, once a second, wherever
/// they are: in time is what has the room for those too.
#[must_use]
pub fn sent(pictures: &[CodedPicture], audio_rate: u32, subtitles: u32) -> Sent {
    let spare = SLACK.saturating_add(time_of_packs(subtitles));
    let beside = audio_rate.saturating_add(rate_of_packs(subtitles));
    // The sound starts with the picture shown first: up to a frame after the one decoded first is (whether they are the
    // same is not said here).
    let frame = pictures
        .first()
        .zip(pictures.get(1))
        .map_or(0, |(one, next)| next.dts.saturating_sub(one.dts));
    if send(pictures, (beside, 0), -spare, &mut |_, _| ()).is_ok() {
        Sent::InTime
    } else if send(pictures, (audio_rate, frame), 2 * SLACK, &mut |_, _| ()).is_ok() {
        Sent::Barely
    } else {
        Sent::Late
    }
}

/// How long before it is decoded the last of each of `pictures` can be sent beside sound of `audio_rate` bits a second
/// (27 MHz; less than nothing: it is late; M6.1036). As short as `pictures` where the clock has no room for them.
#[must_use]
pub fn spare_times(pictures: &[CodedPicture], audio_rate: u32) -> Vec<i64> {
    /// Later than anything is.
    const NEVER_LATE: i64 = 1 << 50;
    let mut spare = Vec::with_capacity(pictures.len());
    let _ = send(pictures, (audio_rate, 0), NEVER_LATE, &mut |index, scr| {
        let dts = pictures.get(index).map_or(0, |picture| picture.dts);
        let left = i64::try_from(i128::from(dts) - scr).unwrap_or(i64::MIN);
        // (A picture that went with the pack before it whole came with that.)
        let before = spare.last().zip(index.checked_sub(1));
        let before = before.and_then(|(left, before): (&i64, usize)| {
            let step = dts.checked_sub(pictures.get(before)?.dts)?;
            left.checked_add(step)
        });
        spare.resize(index, before.unwrap_or(left));
        spare.push(left);
    });
    let last = spare.last().copied().unwrap_or(0);
    spare.resize(pictures.len(), last);
    spare
}

/// Which of `pictures` the VOBUs start with: those that start a GOP, but for what short ones share with the one beside them
/// (M6.1037: each counted with a NAV pack and the rest of a pack, and a video of scene cuts was called late).
fn vobu_starts(pictures: &[CodedPicture]) -> Vec<usize> {
    let gops = pictures.iter().enumerate();
    let gops: Vec<(usize, i64)> = gops
        .filter(|(_, picture)| picture.gop_start)
        .map(|(index, picture)| (index, picture.dts))
        .collect();
    let end = pictures.last().map_or(0, |picture| picture.dts);
    let ends = gops.iter().skip(1).map(|(_, dts)| *dts).chain([end]);
    let spans: Vec<GopSpan> = gops
        .iter()
        .zip(ends)
        .map(|((_, start), end)| GopSpan {
            start: *start,
            end,
            follows: true,
        })
        .collect();
    let mut first = 0_usize;
    let starts = gops_per_vobu(&spans).into_iter().filter_map(|count| {
        let start = gops.get(first).map(|(index, _)| *index);
        first = first.saturating_add(count);
        start
    });
    starts.collect()
}

/// Sends `pictures` beside sound of `audio_rate` bits a second that starts `delay` after the first is decoded, as the multiplexer does (a pack of the stream that is
/// due first, at the mux rate, the video as far ahead as the decoder's buffer has room), without the bytes: an error
/// where data come more than `slack` after they are decoded. `last` is told when each picture's last pack of its own goes.
fn send(
    pictures: &[CodedPicture],
    (audio_rate, delay): (u32, i64),
    slack: i64,
    last: &mut dyn FnMut(usize, i128),
) -> Result<(), MuxError> {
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
    let mut vobus = vobu_starts(pictures).into_iter().peekable();
    let mut buffer = VideoBuffer::default();
    let (mut scr, mut rem) = (0_i128, 0_i128);
    let mut sound_due = first.dts.saturating_add(delay);
    // The bytes of the picture that went with the pack before.
    let mut sent_ahead = 0_u64;
    for (index, picture) in pictures.iter().enumerate() {
        if vobus.next_if_eq(&index).is_some() {
            // The NAV pack; a VOBU's video starts in a pack of its own.
            (scr, rem) = pack::next_scr(scr, rem, None)?;
            sent_ahead = 0;
        }
        let due = picture.dts.saturating_add(slack);
        let mut starts = sent_ahead == 0;
        let mut left = picture.bytes.saturating_sub(sent_ahead);
        sent_ahead = sent_ahead.saturating_sub(picture.bytes);
        while left > 0 {
            while let Some(lasts) = sound.filter(|_| sound_due < picture.dts) {
                let ready = i128::from(sound_due.saturating_add(SLACK)) - pack::LEAD;
                let due = sound_due.saturating_add(SLACK.max(slack));
                (scr, rem) = pack::timed_scr("sound", scr, rem, due, ready)?;
                sound_due = sound_due.saturating_add(lasts);
            }
            let (earliest, _) = pack::next_scr(scr, rem, None)?;
            let room = buffer.room_at(earliest);
            (scr, rem) = pack::timed_scr("video", scr, rem, due, room)?;
            buffer.push(picture.dts);
            let next = index.saturating_add(1);
            let next_joins = next < pictures.len() && vobus.peek() != Some(&next);
            let carries = capacity(starts || (next_joins && left < capacity(false)));
            starts = false;
            if next_joins && left < carries {
                sent_ahead = carries - left;
            }
            left = left.saturating_sub(carries);
        }
        last(index, scr);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{CodedPicture, Sent, sent, spare_times};
    use crate::es::ac3::Ac3Frame;
    use crate::es::mpeg2v::{Picture, SequenceInfo};
    use crate::es::{Ac3Stream, LpcmStream, MpaStream, PictureType, VideoStream};
    use crate::mux::{AudioSource, MuxInput, SubpictureUnit, mux_vobs};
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

    /// The packs the multiplexer makes of `video` beside Dolby Digital frames of `audio` bits a second; `None` when they
    /// cannot be sent in time.
    fn muxed(video: &VideoStream, audio: u32) -> Option<MemorySink> {
        muxed_with(video, audio, Vec::new())
    }

    /// The same with `subpictures`.
    fn muxed_with(
        video: &VideoStream,
        audio: u32,
        subpictures: Vec<Vec<SubpictureUnit>>,
    ) -> Option<MemorySink> {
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
        let data = vec![0_u8; count * len];
        muxed_beside(
            video,
            AudioSource::Ac3 {
                stream: &stream,
                data: &data,
            },
            subpictures,
        )
    }

    /// The same beside `sound`.
    fn muxed_beside(
        video: &VideoStream,
        sound: AudioSource<'_>,
        subpictures: Vec<Vec<SubpictureUnit>>,
    ) -> Option<MemorySink> {
        let bytes = video.pictures.iter().map(|picture| picture.len).sum();
        let bytes = vec![0_u8; bytes];
        let input = MuxInput {
            video,
            video_data: &bytes,
            audio: vec![sound],
            audio_start_pts: 8_100_000 + FRAME,
            subpictures,
            cell_starts: vec![0],
            vob_id: 1,
            ntsc: true,
        };
        let mut sink = MemorySink::default();
        let result = mux_vobs(&input, &mut sink);
        let told = |error: &crate::mux::MuxError| matches!(error, crate::mux::MuxError::Late(_));
        assert!(result.as_ref().err().is_none_or(told), "{result:?}");
        result.is_ok().then_some(sink)
    }

    fn muxes(video: &VideoStream, audio: u32) -> bool {
        muxed(video, audio).is_some()
    }

    fn coded(video: &VideoStream) -> Vec<CodedPicture> {
        let pictures = video.pictures.iter();
        let coded = pictures.map(|picture| CodedPicture {
            bytes: picture.len as u64,
            dts: picture.dts,
            gop_start: picture.gop_start,
        });
        coded.collect()
    }

    /// M6.1036: how long before it is decoded each picture's last pack is sent, as the multiplexer's packs say, where that
    /// is not long; less than nothing where it refuses the video.
    #[test]
    fn the_time_left_before_each_picture_is_the_packs() {
        let video = video(20, 9_200_000, 3);
        let mut close = 0;
        for audio in [192_000_u32, 384_000, 448_000] {
            let packs = muxed(&video, audio).expect("it fits").sectors;
            // When the packs go, and the video's bytes sent with each and before it.
            let mut sent: Vec<(usize, i64)> = Vec::new();
            let mut bytes = 0;
            for pack in &packs {
                let byte = |at: usize| i64::from(pack[at]);
                // (13818-1 2.5.3.3: the base's bits 32..30, 29..15 and 14..0, and the extension.)
                let base = (byte(4) >> 3 & 7) << 30
                    | (byte(4) & 3) << 28
                    | byte(5) << 20
                    | (byte(6) >> 3) << 15
                    | (byte(6) & 3) << 13
                    | byte(7) << 5
                    | byte(8) >> 3;
                let scr = base * 300 + ((byte(8) & 3) << 7 | byte(9) >> 1);
                if pack.get(14..18) == Some(&[0, 0, 1, 0xE0]) {
                    let length = usize::from(pack[18]) << 8 | usize::from(pack[19]);
                    bytes += length - 3 - usize::from(pack[22]);
                    sent.push((bytes, scr));
                }
            }
            let spare = spare_times(&coded(&video), audio);
            assert_eq!(spare.len(), video.pictures.len());
            for (picture, spare) in video.pictures.iter().zip(spare) {
                let end = picture.offset + picture.len;
                let (_, scr) = sent[sent.partition_point(|(bytes, _)| *bytes < end)];
                let left = picture.dts - scr;
                if left < 2_700_000 {
                    close += 1;
                    assert!(
                        left.abs_diff(spare) <= super::SLACK as u64,
                        "{left} at {end}, said {spare}"
                    );
                }
            }
        }
        assert!(close > 50, "{close}");
        assert!(!muxes(&video, 2_000_000));
        let spare = spare_times(&coded(&video), 2_000_000);
        assert_eq!(spare.len(), video.pictures.len());
        assert!(spare.iter().any(|spare| *spare < 0));
        assert_eq!(spare_times(&[], 192_000), Vec::new());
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
            let coded = coded(&video);
            let first = |takes: &dyn Fn(u32) -> bool| {
                (1..60_u32)
                    .map(|step| step * 50_000)
                    .find(|audio| !takes(*audio))
                    .unwrap_or(u32::MAX)
            };
            let refused = first(&|audio| muxes(&video, audio));
            let barely = first(&|audio| sent(&coded, audio, 0) == Sent::InTime);
            let late = first(&|audio| sent(&coded, audio, 0) != Sent::Late);
            assert!(
                refused < u32::MAX
                    && (refused..=refused + 100_000).contains(&late)
                    && (refused - 150_000..=refused).contains(&barely),
                "{rate}: the multiplexer refuses {refused}, told {barely} to {late}"
            );
        }
    }

    /// `gops` GOPs whose pictures of one kind are all as large, at `rate` bits a second.
    fn steady(gops: usize, rate: u64) -> VideoStream {
        let mut video = video(gops, rate, 1);
        let mut offset = 0;
        for picture in &mut video.pictures {
            let share = match picture.kind {
                PictureType::I => 40,
                PictureType::P => 20,
                _ => 8,
            };
            // (An I, five P and nine B.)
            picture.len = (rate * 1001 / 30_000 * 15 / 8 * share / 212) as usize;
            picture.offset = offset;
            offset += picture.len;
        }
        video
    }

    /// A DVD's sound whose frames its packs hold whole.
    #[derive(Debug, Clone, Copy)]
    enum Whole {
        /// Bits, kHz, channels.
        Lpcm(u8, u32, u8),
        /// The bits a second.
        Mpeg(u32),
    }

    impl Whole {
        /// All that DVD-Video allows of PCM and of MPEG-1 Layer II.
        fn all() -> Vec<Self> {
            let mut all = Vec::new();
            for (bits, khz, most) in [(16, 48, 8), (24, 48, 5), (16, 96, 4), (24, 96, 2)] {
                all.extend((1..=most).map(|channels| Self::Lpcm(bits, khz, channels)));
            }
            let rates = [64, 96, 112, 128, 160, 192, 224, 256, 320, 384];
            all.extend(rates.map(|rate| Self::Mpeg(rate * 1000)));
            all
        }

        fn rate(self) -> u32 {
            match self {
                Self::Lpcm(bits, khz, channels) => {
                    u32::from(bits) * khz * 1000 * u32::from(channels)
                }
                Self::Mpeg(rate) => rate,
            }
        }

        fn packed(self) -> u32 {
            match self {
                Self::Lpcm(..) => super::packed_lpcm_rate(self.rate()),
                Self::Mpeg(_) => super::packed_mpeg_rate(self.rate()),
            }
        }

        /// The multiplexer's packs of `video` beside as long a one.
        fn muxed(self, video: &VideoStream) -> Option<MemorySink> {
            let ticks = video.pictures.len() as i64 * FRAME;
            match self {
                Self::Lpcm(bits, khz, channels) => {
                    let frame_bytes = (self.rate() / 4800) as usize;
                    let count = (ticks / 45_000) as usize;
                    let stream = LpcmStream {
                        sample_rate: khz * 1000,
                        channels,
                        bits,
                        data: vec![0; frame_bytes * count],
                        frame_bytes,
                        channel_mask: 0,
                    };
                    muxed_beside(video, AudioSource::Lpcm(&stream), Vec::new())
                }
                Self::Mpeg(rate) => {
                    let frame = 648_000;
                    let len = (rate / 1000 * 3) as usize;
                    let count = (ticks / frame) as usize;
                    let frames = (0..count)
                        .map(|index| Ac3Frame {
                            offset: index * len,
                            len,
                            pts: 8_100_000 + FRAME + index as i64 * frame,
                        })
                        .collect();
                    let stream = MpaStream {
                        sample_rate: 48_000,
                        bit_rate_kbps: rate / 1000,
                        channels: 2,
                        frames,
                    };
                    let data = &vec![0_u8; len * count];
                    let stream = &stream;
                    muxed_beside(video, AudioSource::Mpeg { stream, data }, Vec::new())
                }
            }
        }
    }

    /// M6.1037: PCM and MPEG audio, whose frames the packs hold whole, are counted for the packs they take (PCM a
    /// twentieth more than its own rate, that of eight channels three fifths), and the room they leave a video is what the
    /// multiplexer takes of one.
    #[test]
    fn sound_in_whole_frames_is_counted_for_the_packs_it_takes() {
        for sound in Whole::all() {
            let packed = sound.packed();
            let room = super::video_room(packed);
            let video = steady(60, u64::from(room) * 99 / 100);
            let sink = sound.muxed(&video);
            let sink = sink.unwrap_or_else(|| panic!("{sound:?}: no room for {room}"));
            let mpeg = matches!(sound, Whole::Mpeg(_));
            let start = if mpeg {
                [0, 0, 1, 0xC0]
            } else {
                [0, 0, 1, 0xBD]
            };
            let packs = sink.sectors.iter();
            let packs = packs
                .filter(|pack| pack.get(14..18) == Some(&start))
                .count();
            let seconds = video.pictures.len() as f64 * FRAME as f64 / 27_000_000.0;
            let said = f64::from(packed) / 8.0 / 2016.0 * seconds;
            assert!(
                (packs as f64 - said).abs() <= 2.0,
                "{sound:?}: {packs} packs, said {said}"
            );
            let over = steady(60, u64::from(room) * 103 / 100 + 50_000);
            assert!(sound.muxed(&over).is_none(), "{sound:?}: more than {room}");
        }
    }

    /// M6.1037: what the multiplexer will refuse of a video is told also beside sound whose packs are not full: what is
    /// said to be in time is taken, and what is late is refused.
    #[test]
    fn a_video_beside_sound_in_whole_frames_is_told_from_its_pictures() {
        for (seed, sound) in (1..).zip(Whole::all()) {
            let room = u64::from(super::video_room(sound.packed()));
            // The highest rate that is taken.
            let last = |takes: &dyn Fn(&VideoStream) -> bool| {
                let (mut taken, mut refused) = (room / 2, room + 1_500_000);
                while refused - taken > 1_000 {
                    let rate = taken.midpoint(refused);
                    match takes(&video(12, rate, seed)) {
                        true => taken = rate,
                        false => refused = rate,
                    }
                }
                taken
            };
            let said = |video: &VideoStream| sent(&coded(video), sound.packed(), 0);
            let taken = last(&|video| sound.muxed(video).is_some());
            let in_time = last(&|video| said(video) == Sent::InTime);
            let barely = last(&|video| said(video) != Sent::Late);
            assert!(
                (in_time..in_time + 60_000).contains(&taken)
                    && (taken..taken + 60_000).contains(&barely),
                "{sound:?}: the multiplexer takes {taken}, told {in_time} to {barely}"
            );
        }
    }

    /// M6.1037: GOPs of a few pictures, which share their VOBUs, are counted as they are sent. A video full of scene cuts
    /// was called late where the multiplexer took it.
    #[test]
    fn short_gops_are_counted_in_the_vobus_they_share() {
        let cut_up = |rate: u64| {
            let mut video = video(12, rate, 5);
            for (index, picture) in video.pictures.iter_mut().enumerate() {
                if index % 3 == 0 {
                    picture.kind = PictureType::I;
                    picture.temporal_reference = 0;
                    picture.gop_start = true;
                    picture.has_sequence_header = true;
                }
            }
            video
        };
        let last = |takes: &dyn Fn(&VideoStream) -> bool| {
            let (mut taken, mut refused) = (4_000_000, 10_500_000);
            while refused - taken > 1_000 {
                let rate = u64::midpoint(taken, refused);
                match takes(&cut_up(rate)) {
                    true => taken = rate,
                    false => refused = rate,
                }
            }
            taken
        };
        let said = |video: &VideoStream| sent(&coded(video), 448_000, 0);
        let taken = last(&|video| muxes(video, 448_000));
        let in_time = last(&|video| said(video) == Sent::InTime);
        let barely = last(&|video| said(video) != Sent::Late);
        assert!(
            (in_time..in_time + 60_000).contains(&taken)
                && (taken..taken + 60_000).contains(&barely),
            "the multiplexer takes {taken}, told {in_time} to {barely}"
        );
    }

    /// M6.1037: a video is said to be in time beside four tracks of subtitles only where the multiplexer takes it with
    /// them, all at one time; it was also where they made it late.
    #[test]
    fn subtitles_at_one_time_are_counted_wherever_they_are() {
        let video = video(20, 9_200_000, 3);
        let coded = coded(&video);
        // Three packs each, every second.
        let units = |_| -> Vec<SubpictureUnit> {
            let unit = |second: i64| SubpictureUnit {
                pts: 8_100_000 + FRAME * (second * 30 + 7),
                data: vec![1; 6_000],
            };
            (0..9).map(unit).collect()
        };
        let units: Vec<_> = (0..4).map(units).collect();
        let first = |takes: &dyn Fn(u32) -> bool| {
            (1..60_u32)
                .map(|step| step * 32_000)
                .find(|audio| !takes(*audio))
                .unwrap_or(u32::MAX)
        };
        let refused = first(&|audio| muxed_with(&video, audio, units.clone()).is_some());
        let without = first(&|audio| sent(&coded, audio, 0) == Sent::InTime);
        let barely = first(&|audio| sent(&coded, audio, 12) == Sent::InTime);
        let late = first(&|audio| sent(&coded, audio, 12) != Sent::Late);
        assert!(
            barely <= refused && refused < without && without <= late,
            "refused {refused}, told {barely} (without them {without}) to {late}"
        );
    }
}
