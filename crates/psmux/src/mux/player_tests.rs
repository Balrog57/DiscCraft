//! What a hardware player's decoder needs of the packs, read from their bytes (M6.910 and on).

use super::{AudioSource, MuxError, MuxInput, SubpictureUnit, VobsLayout, mux_vobs};
use crate::es::ac3::Ac3Frame;
use crate::es::mpeg2v::{Picture, SequenceInfo};
use crate::es::{Ac3Stream, DtsStream, LpcmStream, MpaStream, PictureType, VideoStream};
use crate::sink::{MemorySink, SECTOR};

const FRAME: i64 = 900_900;
const FIRST_DTS: i64 = 8_100_000;
const FIRST_PTS: i64 = FIRST_DTS + FRAME;

/// An NTSC video of GOPs of `gops` pictures (an I and P pictures), each of `len` bytes.
fn video(gops: &[usize], len: usize) -> VideoStream {
    let mut pictures = Vec::new();
    for &count in gops {
        for in_gop in 0..count {
            let index = pictures.len();
            let dts = FIRST_DTS + index as i64 * FRAME;
            pictures.push(Picture {
                offset: index * len,
                len,
                kind: if in_gop == 0 {
                    PictureType::I
                } else {
                    PictureType::P
                },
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
        }
    }
    VideoStream {
        sequence: SequenceInfo {
            width: 720,
            height: 480,
            aspect_code: 2,
            frame_rate_code: 4,
            bit_rate_400: 20_000,
            vbv_buffer_size: 112,
            progressive_sequence: false,
            profile_level: 0x48,
        },
        pictures,
        has_sequence_end: true,
    }
}

/// `count` Dolby Digital frames of `len` bytes.
fn ac3(count: usize, len: usize) -> Ac3Stream {
    Ac3Stream {
        sample_rate: 48_000,
        bit_rate_kbps: (len / 4) as u32,
        channels: 2,
        lfe: false,
        acmod: 2,
        frames: (0..count)
            .map(|index| Ac3Frame {
                offset: index * len,
                len,
                pts: FIRST_PTS + index as i64 * 864_000,
            })
            .collect(),
    }
}

fn lpcm(frames: usize) -> LpcmStream {
    LpcmStream {
        sample_rate: 48_000,
        channels: 2,
        bits: 16,
        data: vec![0; 320 * frames],
        frame_bytes: 320,
        channel_mask: 0,
    }
}

fn mux(
    video: &VideoStream,
    audio: Vec<AudioSource<'_>>,
    subpictures: Vec<Vec<SubpictureUnit>>,
    cell_starts: Vec<i64>,
) -> Result<(VobsLayout, MemorySink), MuxError> {
    let bytes = vec![0_u8; video.pictures.iter().map(|picture| picture.len).sum()];
    let mut sink = MemorySink::default();
    let layout = mux_vobs(
        &MuxInput {
            video,
            video_data: &bytes,
            audio,
            audio_start_pts: FIRST_PTS,
            subpictures,
            cell_starts,
            vob_id: 1,
            ntsc: true,
        },
        &mut sink,
    )?;
    Ok((layout, sink))
}

/// A pack's PES packet (not a NAV pack's).
struct Packet {
    /// When the pack is sent (27 MHz).
    scr: i64,
    /// The stream id, or for private stream 1 the substream's.
    stream: u8,
    /// Whether it has a PTS.
    timed: bool,
    /// The PES extension's flags and P-STD_buffer_size field.
    extension: Option<[u8; 3]>,
    payload: Vec<u8>,
}

fn packets(sink: &MemorySink) -> Vec<Packet> {
    sink.sectors
        .iter()
        .filter(|sector| sector[17] != 0xBB)
        .map(packet)
        .collect()
}

fn packet(sector: &[u8; SECTOR]) -> Packet {
    let end = 20 + usize::from(u16::from_be_bytes([sector[18], sector[19]]));
    let (flags, header) = (sector[21], usize::from(sector[22]));
    let payload = sector[23 + header..end].to_vec();
    let times = match flags >> 6 {
        0 => 0,
        2 => 5,
        _ => 10,
    };
    let clock = sector[4..10]
        .iter()
        .fold(0_i64, |bits, byte| (bits << 8) | i64::from(*byte));
    let base =
        ((clock >> 43) & 7) << 30 | ((clock >> 27) & 0x7FFF) << 15 | ((clock >> 11) & 0x7FFF);
    Packet {
        scr: base * 300 + ((clock >> 1) & 0x1FF),
        stream: if sector[17] == 0xBD {
            payload[0]
        } else {
            sector[17]
        },
        timed: times > 0,
        extension: (flags & 1 == 1).then(|| {
            let at = 23 + times;
            [sector[at], sector[at + 1], sector[at + 2]]
        }),
        payload,
    }
}

/// M6.910: ITU-T H.222.0 2.7.7: the size of the decoder's buffer is in the first PES packet of each elementary stream.
/// And 2.7.5: a packet in which no frame starts has no PTS.
#[test]
fn the_first_packet_of_each_stream_tells_its_buffer_size() -> Result<(), MuxError> {
    let video = video(&[15, 15], 6000);
    let (sound, pcm) = (ac3(32, 2560), lpcm(600));
    let bytes = vec![0_u8; 32 * 2560];
    let unit = |frame: i64, len: usize| SubpictureUnit {
        pts: FIRST_PTS + frame * FRAME,
        data: vec![1; len],
    };
    let (_, sink) = mux(
        &video,
        vec![
            AudioSource::Ac3 {
                stream: &sound,
                data: &bytes,
            },
            AudioSource::Lpcm(&pcm),
        ],
        vec![vec![unit(2, 5000), unit(20, 3000)], vec![unit(4, 100)]],
        vec![0],
    )?;
    let packets = packets(&sink);
    let of = |stream: u8| -> Vec<&Packet> {
        packets
            .iter()
            .filter(|packet| packet.stream == stream)
            .collect()
    };
    for (stream, size) in [
        (0xE0, [0x1E, 0x60, 0xE8]),
        (0x80, [0x1E, 0x60, 0x3A]),
        (0xA1, [0x1E, 0x60, 0x3A]),
        (0x20, [0x1E, 0x60, 0x3A]),
        (0x21, [0x1E, 0x60, 0x3A]),
    ] {
        let of = of(stream);
        assert_eq!(of[0].extension, Some(size), "stream {stream:#x}");
        assert!(of[0].timed, "stream {stream:#x}");
        assert!(
            of[1..].iter().all(|packet| packet.extension.is_none()),
            "stream {stream:#x}"
        );
    }
    // Nothing is lost of the streams.
    let sent = |stream: u8, header: usize| -> usize {
        of(stream)
            .iter()
            .map(|packet| packet.payload.len() - header)
            .sum()
    };
    assert_eq!(sent(0xE0, 0), 30 * 6000);
    assert_eq!(sent(0x80, 4), 32 * 2560);
    assert_eq!(sent(0xA1, 7), 600 * 320);
    assert_eq!(sent(0x20, 1), 8000);
    // Frames of 2,560 bytes: some packs hold only a frame's middle or end.
    let sound = of(0x80);
    assert!(sound.iter().any(|packet| packet.payload[1] == 0));
    for packet in sound {
        assert_eq!(packet.timed, packet.payload[1] > 0);
    }
    Ok(())
}

/// The 32-bit words of the DSI of the NAV pack at `sector` from its offset `from` on.
fn dsi_words(sink: &MemorySink, sector: u32, from: usize, count: usize) -> Vec<u32> {
    let dsi = &sink.sectors[sector as usize][1031..];
    (0..count)
        .map(|index| from + 4 * index)
        .map(|at| u32::from_be_bytes([dsi[at], dsi[at + 1], dsi[at + 2], dsi[at + 3]]))
        .collect()
}

/// M6.913: VOBU_SRI as dvd.sourceforge.net/dvdinfo (dsi_pkt.html) and US 6,282,320 B1 have it: bit 30 of a pointer tells
/// that there are VOBUs between the one it gives and the one the next nearer pointer gives, and the first and last
/// entries (the next and previous VOBU with video) are BFFFFFFF where there is none.
#[test]
fn search_pointers_tell_of_the_vobus_between_them() -> Result<(), MuxError> {
    const STEPS: [usize; 19] = [
        240, 120, 60, 20, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1,
    ];
    let video = video(&[15; 130], 300);
    let (layout, sink) = mux(&video, Vec::new(), Vec::new(), vec![0, 150 * FRAME])?;
    let sectors: Vec<u32> = layout.vobus.iter().map(|vobu| vobu.start_sector).collect();
    for (index, vobu) in layout.vobus.iter().enumerate() {
        let words = dsi_words(&sink, vobu.start_sector, 0xEA, 42);
        let (first, last) = if vobu.cell == 0 { (0, 9) } else { (10, 129) };
        // Each VOBU lasts 0.5005 s: n steps forward or back is the nth VOBU.
        let pointer = |target: usize, between: bool| {
            let distance = sectors[target].abs_diff(vobu.start_sector);
            0x8000_0000 | distance | if between { 0x4000_0000 } else { 0 }
        };
        let next = (index < last).then(|| pointer(index + 1, false));
        let previous = (index > first).then(|| pointer(index - 1, false));
        assert_eq!(words[0], next.unwrap_or(0xBFFF_FFFF));
        assert_eq!(words[20], next.unwrap_or(0x3FFF_FFFF));
        assert_eq!(words[21], previous.unwrap_or(0x3FFF_FFFF));
        assert_eq!(words[41], previous.unwrap_or(0xBFFF_FFFF));
        for (place, step) in STEPS.into_iter().enumerate() {
            let between = step > 15;
            let forward = (index + step <= last).then(|| pointer(index + step, between));
            assert_eq!(words[1 + place], forward.unwrap_or(0x3FFF_FFFF));
            let back = (index >= first + step).then(|| pointer(index - step, between));
            assert_eq!(words[40 - place], back.unwrap_or(0x3FFF_FFFF));
        }
    }
    Ok(())
}

/// M6.913: A_SYNCA and SP_SYNCA (the same page, and US 5,870,523 A on where a subpicture is): 0 for a stream there is
/// none of, 3FFF(FFFF) where there is nothing of it, 7FFFFFFF for a subpicture unit in the VOBU itself, and where one
/// that is on the screen at the VOBU's start came before, the way back to its VOBU.
#[test]
fn the_nav_pack_tells_where_sound_and_subpictures_are() -> Result<(), MuxError> {
    let video = video(&[15; 12], 3000);
    let sound = ac3(100, 768);
    let bytes = vec![0_u8; 100 * 768];
    // A unit (one control sequence that shows it, one that takes it away after `shown` steps of 1,024 ticks).
    let unit = |frame: i64, shown: u16| {
        let mut data = vec![0, 22, 0, 6, 0, 0, 0, 0, 0, 12, 0x01, 0xFF];
        data.extend_from_slice(&shown.to_be_bytes());
        data.extend_from_slice(&[0, 12, 0x02, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
        SubpictureUnit {
            pts: FIRST_PTS + frame * FRAME,
            data,
        }
    };
    // Shown for 2 s (176 steps) from frame 20, in the second VOBU, and for 0.3 s from frame 110, in the eighth; and for
    // 60 s from frame 35 on.
    let subpictures = vec![
        vec![unit(20, 176), unit(110, 26)],
        vec![unit(35, 5273)],
        Vec::new(),
    ];
    let ac3 = AudioSource::Ac3 {
        stream: &sound,
        data: &bytes,
    };
    let (layout, sink) = mux(&video, vec![ac3], subpictures, vec![0])?;
    const NONE: u32 = 0x3FFF_FFFF;
    const HERE: u32 = 0x7FFF_FFFF;
    let mut seen = Vec::new();
    for (index, vobu) in layout.vobus.iter().enumerate() {
        let words = dsi_words(&sink, vobu.start_sector, 0x192, 36);
        let first = words[0] >> 16;
        if index < 6 {
            let pack = packet(&sink.sectors[(vobu.start_sector + first) as usize]);
            assert_eq!(pack.stream, 0x80);
        } else if index > 7 {
            assert_eq!(first, 0x3FFF, "3.2 s of sound have ended");
        }
        assert_eq!(words[0] & 0xFFFF, 0);
        assert_eq!(words[1..4], [0; 3]);
        let back = |to: usize| 0x8000_0000 | (vobu.start_sector - layout.vobus[to].start_sector);
        let one = match index {
            1 | 7 => HERE,
            2..=5 => back(1),
            _ => NONE,
        };
        let other = match index {
            0 | 1 => NONE,
            2 => HERE,
            _ => back(2),
        };
        seen.push((words[4], one, words[5], other));
        assert_eq!(words[6], NONE);
        assert!(words[7..].iter().all(|word| *word == 0));
    }
    for (index, (one, want_one, other, want_other)) in seen.into_iter().enumerate() {
        assert_eq!(one, want_one, "VOBU {index}");
        assert_eq!(other, want_other, "VOBU {index}");
    }
    Ok(())
}

/// M6.914: every VOBU presents 0.4 to 1 s: a GOP that is shorter (before a chapter, at the end, in the middle of a cell)
/// shares the VOBU of the one beside it, in its own cell, and no data are lost or out of place.
#[test]
fn short_gops_share_a_vobu_with_the_one_beside_them() -> Result<(), MuxError> {
    // Two cells end with short GOPs, of 3 frames, and of 10 and 5 (which make one VOBU: the 10 could have gone with the
    // 15 before them, and left the 5). In the third, 2 frames go with the 15 beside them, 7 not with the 28 before them
    // but with the 15 behind, and the last 4 with those before.
    let gops = [15, 15, 3, 15, 10, 5, 2, 15, 28, 7, 15, 15, 4];
    let video = video(&gops, 3000);
    let cells = vec![0, 33 * FRAME, 63 * FRAME];
    let (layout, sink) = mux(&video, Vec::new(), Vec::new(), cells)?;
    let mut vobus = [Vec::new(), Vec::new(), Vec::new()];
    for vobu in &layout.vobus {
        vobus[vobu.cell].push((vobu.e_ptm - vobu.s_ptm) / 3003);
        // Its first pack starts with the first picture, which has its time.
        let first = packet(&sink.sectors[vobu.start_sector as usize + 1]);
        assert!(first.stream == 0xE0 && first.timed);
        // The NAV pack tells the sectors in which the first three reference pictures end, of 3,000 bytes each: where the
        // first GOP has only two, the third is the next GOP's.
        assert_eq!(dsi_words(&sink, vobu.start_sector, 0x0C, 3), [2, 3, 5]);
    }
    assert_eq!(vobus, [vec![15, 18], vec![15, 15], vec![17, 28, 22, 19]]);
    let sent: usize = packets(&sink)
        .iter()
        .map(|packet| packet.payload.len())
        .sum();
    assert_eq!(sent, 149 * 3000);
    Ok(())
}

/// A GOP that is short on its own, in a cell without another or between two that fill a second, stays a VOBU of its own.
#[test]
fn a_short_gop_without_room_beside_it_stays_alone() -> Result<(), MuxError> {
    let video = video(&[25, 8, 25, 5, 15], 3000);
    let (layout, _) = mux(
        &video,
        Vec::new(),
        Vec::new(),
        vec![0, 58 * FRAME, 63 * FRAME],
    )?;
    let frames = |vobu: &super::VobuInfo| (vobu.e_ptm - vobu.s_ptm) / 3003;
    assert!(layout.vobus.iter().map(frames).eq([25, 8, 25, 5, 15]));
    Ok(())
}

/// M6.948: where what is left at the end makes less than 0.4 s, in a timeline that is as short itself or behind a last
/// chapter, the last VOBU presents 0.4 s: its last picture is held, as a still menu's is. The PCI tells when that
/// picture's own time, and the sequence, ends.
#[test]
fn the_last_vobu_presents_four_tenths_of_a_second() -> Result<(), MuxError> {
    for (gops, cells, shown) in [
        (vec![5], vec![0], vec![12]),
        (vec![1], vec![0], vec![12]),
        (vec![15, 3], vec![0, 15 * FRAME], vec![15, 12]),
        // (A short one in the middle has the next one's start as its end, and stays.)
        (
            vec![15, 4, 12],
            vec![0, 15 * FRAME, 19 * FRAME],
            vec![15, 4, 12],
        ),
    ] {
        let video = video(&gops, 3000);
        let (layout, sink) = mux(&video, Vec::new(), Vec::new(), cells)?;
        let frames = |vobu: &super::VobuInfo| (vobu.e_ptm - vobu.s_ptm) / 3003;
        assert_eq!(layout.vobus.iter().map(frames).collect::<Vec<_>>(), shown);
        let last = layout.vobus.last().unwrap();
        assert_eq!(layout.video_end_ptm, last.e_ptm);
        assert_eq!(layout.cells.last().unwrap().end_ptm, last.e_ptm);
        let pci = &sink.sectors[last.start_sector as usize][45..];
        let word = |at: usize| u32::from_be_bytes([pci[at], pci[at + 1], pci[at + 2], pci[at + 3]]);
        let pictures = *gops.last().unwrap() as u32 * 3003;
        assert_eq!([word(0x0C), word(0x10)], [last.s_ptm, last.e_ptm]);
        assert_eq!(word(0x14), last.s_ptm + pictures, "{gops:?}");
        assert_eq!(
            dsi_words(&sink, last.start_sector, 0x30, 1),
            [last.e_ptm],
            "{gops:?}"
        );
    }
    assert_eq!(super::after_shortest_vobu(90_000, false)?, 126_000);
    Ok(())
}

/// M6.912: no video data stay in the decoder's buffer for more than a second (ITU-T H.222.0 2.5.2.3), however little
/// of it there is, with and without sound, and all of it is there when it is decoded.
#[test]
fn video_is_not_sent_more_than_a_second_ahead() -> Result<(), MuxError> {
    let bytes = vec![0_u8; 320 * 768];
    let sound = ac3(320, 768);
    for len in [40, 150, 1500, 15_000] {
        for audio in [false, true] {
            let video = video(&[15; 20], len);
            let audio = audio.then_some(AudioSource::Ac3 {
                stream: &sound,
                data: &bytes,
            });
            let (_, sink) = mux(&video, audio.into_iter().collect(), Vec::new(), vec![0])?;
            let mut at = 0;
            for packet in packets(&sink) {
                if packet.stream != 0xE0 {
                    continue;
                }
                for byte in [at, at + packet.payload.len() - 1] {
                    let wait = video.pictures[byte / len].dts - packet.scr;
                    assert!(
                        (0..=27_000_000).contains(&wait),
                        "{len}: picture {} waits {wait}",
                        byte / len
                    );
                }
                at += packet.payload.len();
            }
            assert_eq!(at, video.pictures.len() * len);
        }
    }
    Ok(())
}

/// M6.919: the decoder's buffer of a sound stream holds what was sent of it and is not heard yet: 58 KiB of LPCM
/// (0.2 s of it at 4.6 Mbit/s are twice that), 4 KiB of MPEG audio. It is not late either, with large pictures beside it.
#[test]
fn sound_is_sent_when_its_buffer_has_room() -> Result<(), MuxError> {
    // Two seconds and a half; the I pictures are 2.5 Mbit, the buffer's most.
    let mut video = video(&[15; 5], 12_000);
    let mut at = 0;
    for picture in &mut video.pictures {
        picture.len = if picture.gop_start { 100_000 } else { 8_000 };
        picture.offset = at;
        at += picture.len;
    }
    // 96 kHz, 24 bits, two channels.
    let lpcm = LpcmStream {
        sample_rate: 96_000,
        channels: 2,
        bits: 24,
        data: vec![0; 960 * 1_500],
        frame_bytes: 960,
        channel_mask: 0,
    };
    let mpeg = |len: usize| MpaStream {
        sample_rate: 48_000,
        bit_rate_kbps: (len / 3) as u32,
        channels: 2,
        frames: (0..104)
            .map(|index| Ac3Frame {
                offset: index * len,
                len,
                pts: FIRST_PTS + index as i64 * 648_000,
            })
            .collect(),
    };
    // 224 and 384 kbit/s.
    let (small, large) = (mpeg(672), mpeg(1_152));
    let bytes = vec![0; 1_152 * 104];
    let audio = vec![
        AudioSource::Lpcm(&lpcm),
        AudioSource::Mpeg {
            stream: &small,
            data: &bytes,
        },
        AudioSource::Mpeg {
            stream: &large,
            data: &bytes,
        },
    ];
    let (_, sink) = mux(&video, audio, Vec::new(), vec![0])?;
    let packets = packets(&sink);
    for (stream, head, frame, lasts, size) in [
        (0xA0, 7, 960, 45_000, 58 * 1024),
        (0xC1, 0, 672, 648_000, 4096),
        (0xC2, 0, 1_152, 648_000, 4096),
    ] {
        let (mut sent, mut most) = (0, 0);
        for packet in packets.iter().filter(|packet| packet.stream == stream) {
            let begins = FIRST_PTS + (sent / frame) as i64 * lasts;
            assert!(packet.scr <= begins, "{stream:X} is late");
            sent += packet.payload.len() - head;
            let heard = (packet.scr - FIRST_PTS).div_euclid(lasts) + 1;
            most = most.max(sent - usize::try_from(heard).unwrap_or(0) * frame);
        }
        assert!(sent > 0);
        assert!(most <= size, "{stream:X}: {most}");
    }
    Ok(())
}

/// M6.919: where the pictures take nearly all that the sound leaves of the mux rate, the sound goes as far ahead as it
/// did, over its buffer, instead of coming late.
#[test]
fn sound_comes_first_where_the_pictures_leave_no_time() -> Result<(), MuxError> {
    let lpcm = LpcmStream {
        sample_rate: 96_000,
        channels: 2,
        bits: 24,
        data: vec![0; 960 * 3_000],
        frame_bytes: 960,
        channel_mask: 0,
    };
    for others in [4_000, 5_000, 6_000, 6_400] {
        let mut video = video(&[15; 10], 1);
        let mut at = 0;
        for picture in &mut video.pictures {
            picture.len = if picture.gop_start { 215_000 } else { others };
            picture.offset = at;
            at += picture.len;
        }
        let (_, sink) = mux(&video, vec![AudioSource::Lpcm(&lpcm)], Vec::new(), vec![0])?;
        let sent: usize = packets(&sink)
            .iter()
            .filter(|packet| packet.stream == 0xA0)
            .map(|packet| packet.payload.len() - 7)
            .sum();
        assert_eq!(sent, lpcm.data.len());
    }
    Ok(())
}

/// M6.911: the pointer to the first frame of each audio packet, counted from its last byte, gives the place of the
/// frame: in LPCM after three more bytes of header (4, not AC-3's 1), in AC-3 wherever a frame starts.
#[test]
fn the_first_frame_is_where_the_audio_header_says() -> Result<(), MuxError> {
    let video = video(&[15, 15], 6000);
    let (sound, mut pcm) = (ac3(32, 768), lpcm(600));
    let mut bytes = vec![0_u8; 32 * 768];
    for frame in bytes.chunks_mut(768) {
        frame[..2].copy_from_slice(&[0x0B, 0x77]);
    }
    for (index, frame) in pcm.data.chunks_mut(320).enumerate() {
        frame[..2].copy_from_slice(&[0x77, (index % 20) as u8]);
    }
    let ac3 = AudioSource::Ac3 {
        stream: &sound,
        data: &bytes,
    };
    let (_, sink) = mux(
        &video,
        vec![ac3, AudioSource::Lpcm(&pcm)],
        Vec::new(),
        vec![0],
    )?;
    let (mut framed, mut linear) = (0, 0);
    for packet in packets(&sink) {
        let payload = &packet.payload;
        if !matches!(packet.stream, 0x80 | 0xA1) {
            continue;
        }
        let pointer = usize::from(u16::from_be_bytes([payload[2], payload[3]]));
        assert_eq!(pointer == 0, payload[1] == 0);
        if pointer == 0 {
            continue;
        }
        let frame = &payload[3 + pointer..];
        if packet.stream == 0x80 {
            assert_eq!(frame[..2], [0x0B, 0x77]);
            framed += 1;
        } else {
            assert_eq!(pointer, 4);
            assert_eq!(frame[..2], [0x77, payload[4] & 0x1F]);
            linear += 1;
        }
    }
    assert!(framed > 10 && linear > 90, "{framed} {linear}");
    Ok(())
}

/// M6.910: a DTS frame goes whole in its packet: where one leaves no room for the buffer's size, it goes without.
#[test]
fn a_dts_frame_that_fills_its_packet_goes_without_the_buffer_size() -> Result<(), MuxError> {
    let video = video(&[15], 6000);
    for (len, tells) in [(2012, true), (2013, true), (2016, false)] {
        let frames = ac3(15, len).frames;
        let stream = DtsStream {
            sample_rate: 48_000,
            bit_rate_kbps: 1509,
            channels: 6,
            lfe: true,
            frame_samples: 512,
            frames,
        };
        let data = vec![0_u8; 15 * len];
        let dts = AudioSource::Dts {
            stream: &stream,
            data: &data,
        };
        let (_, sink) = mux(&video, vec![dts], Vec::new(), vec![0])?;
        let sound: Vec<_> = packets(&sink)
            .into_iter()
            .filter(|packet| packet.stream == 0x88)
            .collect();
        assert_eq!(sound.len(), 15);
        for (index, packet) in sound.iter().enumerate() {
            assert_eq!(packet.payload.len(), 4 + len);
            assert_eq!(packet.extension.is_some(), index == 0 && tells, "{len}");
        }
    }
    Ok(())
}
