//! Whether a program stream stops in the middle of its video (M6.787, GitHub #68).
//!
//! A `.mpg` or `.vob` split by its size, or whose recording stopped, ends anywhere. Most of the time the last picture has
//! too few rows of slices then ([`crate::cut_ends`]), but one that stops in its last row looks whole. Its packs tell: they
//! are all as large as each other, and the one a video ends in is filled up, with a padding stream's packet, with
//! more stuffing bytes in a packet's header than usual (ISO/IEC 13818-1 2.4.3.7; 11172-1 2.4.3.3; some writers put one
//! into every header), or it is shorter. A last pack full of video to its end has more to come, or (one in two thousand)
//! the video just fits.

use std::io::{Read, Seek, SeekFrom};

/// How much of the end of a file is looked at.
const TAIL: u64 = 1 << 20;
/// How many packs of video before the last one tell how large one is, and the fewest that do.
const COMPARED: usize = 16;
const FEWEST: usize = 4;

const PACK: u8 = 0xBA;
const END: u8 = 0xB9;
const PADDING: u8 = 0xBE;

/// A pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pack {
    start: usize,
    /// How long it is, to the end of its last packet (a few bytes of the next pack may follow at the file's end).
    size: usize,
    has_video: bool,
    /// Whether it has padding, or a packet of another stream after the video.
    is_filled_up: bool,
    /// How many stuffing bytes the headers of its packets of video have.
    stuffing: usize,
    /// Whether the file ends in its packet of video.
    is_cut: bool,
}

/// Whether the program stream `input` stops in its video stream `id` (0xE0 to 0xEF).
pub(crate) fn stops_in_video(input: &mut (impl Read + Seek), id: u8) -> bool {
    let mut tail = Vec::new();
    let read = input.seek(SeekFrom::End(0)).and_then(|length| {
        let _ = input.seek(SeekFrom::Start(length.saturating_sub(TAIL)))?;
        input.take(TAIL).read_to_end(&mut tail)
    });
    read.is_ok() && stops(&tail, id)
}

/// [`stops_in_video`] for the last bytes of a file.
fn stops(tail: &[u8], id: u8) -> bool {
    let (packs, has_end_code) = packs(tail, id);
    let mut videos = packs.iter().rev().filter(|pack| pack.has_video);
    let Some(last) = videos.next() else {
        return false;
    };
    let before: Vec<&Pack> = videos.take(COMPARED).collect();
    let mut stuffing: Vec<usize> = before.iter().map(|pack| pack.stuffing).collect();
    stuffing.sort_unstable();
    let usual = stuffing.get(stuffing.len() / 2).copied().unwrap_or(0);
    let is_full = !last.is_filled_up
        && last.stuffing <= usual
        && before.len() >= FEWEST
        && before.iter().all(|pack| pack.size == last.size);
    last.is_cut || (is_full && !has_end_code)
}

/// The packs of `bytes`, from the first one that starts in them on, with what they have of video stream `id`; and
/// whether the program stream's end code came after them.
fn packs(bytes: &[u8], id: u8) -> (Vec<Pack>, bool) {
    let mut packs: Vec<Pack> = Vec::new();
    let mut has_end_code = false;
    let mut next = next_pack(bytes, 0);
    while let Some(at) = next {
        let rest = bytes.get(at..).unwrap_or_default();
        let Some(&[0, 0, 1, code]) = rest.first_chunk() else {
            break;
        };
        // (0 where the file ends before it.)
        let byte = |at: usize| rest.get(at).copied().unwrap_or(0);
        let length = match code {
            PACK => {
                has_end_code = false;
                packs.push(Pack {
                    start: at,
                    size: 0,
                    has_video: false,
                    is_filled_up: false,
                    stuffing: 0,
                    is_cut: false,
                });
                // ISO/IEC 13818-1 2.5.3.4, or 11172-1 2.4.3.2.
                match rest.get(13) {
                    Some(stuffing) if byte(4) >> 6 == 1 => 14 + usize::from(stuffing & 7),
                    _ => 12,
                }
            }
            END => {
                has_end_code = true;
                4
            }
            0xBB..=0xFF => 6 + usize::from(u16::from_be_bytes([byte(4), byte(5)])),
            // Not a packet: out of step.
            _ => {
                next = next_pack(bytes, at + 4);
                continue;
            }
        };
        if let Some(pack) = packs.last_mut().filter(|_| code > PACK) {
            pack.size = at.saturating_add(length).saturating_sub(pack.start);
            if code == id {
                pack.has_video = true;
                pack.is_cut = length > rest.len();
                pack.stuffing += stuffing_in(rest);
            } else {
                // (A system header, and navigation packets, come first and fill nothing.)
                pack.is_filled_up |= code == PADDING || pack.has_video;
            }
        }
        next = Some(at.saturating_add(length)).filter(|at| *at < bytes.len());
        if let Some(at) = next
            && !bytes
                .get(at..)
                .is_some_and(|rest| rest.starts_with(&[0, 0, 1]))
        {
            next = next_pack(bytes, at);
        }
    }
    (packs, has_end_code)
}

/// Where the first pack header from `from` on is.
fn next_pack(bytes: &[u8], from: usize) -> Option<usize> {
    let rest = bytes.get(from..)?;
    let on = rest.windows(4).position(|code| code == [0, 0, 1, PACK])?;
    Some(from.saturating_add(on))
}

/// How many stuffing bytes the header of the PES packet that `packet` starts with has.
fn stuffing_in(packet: &[u8]) -> usize {
    let byte = |at: usize| packet.get(at).copied().unwrap_or(0);
    let (first, flags) = (byte(6), byte(7));
    if first >> 6 != 2 {
        // MPEG-1: before everything else in the header.
        return packet
            .iter()
            .skip(6)
            .take_while(|byte| **byte == 0xFF)
            .count();
    }
    // ISO/IEC 13818-1 2.4.3.6: what the flags say is there, in order.
    let mut used = 0_usize;
    for (flag, bytes) in [
        (0x80, 5),
        (0x40, 5),
        (0x20, 6),
        (0x10, 3),
        (0x08, 1),
        (0x04, 1),
        (0x02, 2),
    ] {
        if flags & flag != 0 {
            used += bytes;
        }
    }
    if flags & 0x01 != 0 {
        let extension = byte(9 + used);
        used += 1;
        if extension & 0x80 != 0 {
            used += 16;
        }
        if extension & 0x40 != 0 {
            used += 1 + usize::from(byte(9 + used));
        }
        for flag in [0x20, 0x10] {
            if extension & flag != 0 {
                used += 2;
            }
        }
        if extension & 0x01 != 0 {
            used += 1 + usize::from(byte(9 + used) & 0x7F);
        }
    }
    usize::from(byte(8)).saturating_sub(used)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::{stops, stops_in_video, stuffing_in};

    const VIDEO: u8 = 0xE0;
    const AUDIO: u8 = 0xBD;
    const SIZE: usize = 2048;

    fn packet(id: u8, header: &[u8], length: usize) -> Vec<u8> {
        let length = u16::try_from(length).unwrap();
        let mut packet = vec![0, 0, 1, id];
        packet.extend(length.to_be_bytes());
        packet.extend(header);
        packet.resize(6 + usize::from(length), 0x55);
        packet
    }

    /// A pack of 2048 bytes with a packet of `id`, and padding from byte `to` on.
    fn pack(id: u8, to: usize) -> Vec<u8> {
        let mut pack = vec![0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xC3, 0xF8];
        pack.extend(packet(id, &[0x80, 0, 0], to - 14 - 6));
        if to < SIZE {
            pack.extend(packet(0xBE, &[], SIZE - to - 6));
        }
        assert_eq!(pack.len(), SIZE);
        pack
    }

    fn file(last: &[Vec<u8>]) -> Vec<u8> {
        let mut file = Vec::new();
        for _ in 0..6 {
            file.extend(pack(VIDEO, SIZE));
            file.extend(pack(AUDIO, SIZE));
        }
        file.extend(last.concat());
        file
    }

    #[test]
    fn a_last_pack_full_of_video_has_more_to_come() {
        let full = pack(VIDEO, SIZE);
        let sound = pack(AUDIO, SIZE);
        assert!(stops(&file(std::slice::from_ref(&full)), VIDEO));
        assert!(stops(&file(&[full.clone(), sound.clone()]), VIDEO));
        // Filled up with padding, or shorter than the ones before.
        assert!(!stops(&file(&[pack(VIDEO, 900)]), VIDEO));
        assert!(!stops(&file(&[pack(VIDEO, 900), sound.clone()]), VIDEO));
        let mut short = pack(VIDEO, 900);
        short.truncate(900);
        assert!(!stops(&file(std::slice::from_ref(&short)), VIDEO));
        assert!(!stops(&file(&[short, sound.clone()]), VIDEO));
        // The writer said that this is all.
        let end = vec![0, 0, 1, 0xB9];
        assert!(!stops(&file(&[full.clone(), end.clone()]), VIDEO));
        assert!(stops(&file(&[full.clone(), end, full.clone()]), VIDEO));
        // Cut by the byte: in the video, and in the sound after it.
        for (last, gone) in [(vec![full.clone()], 100), (vec![full.clone(), sound], 100)] {
            let file = file(&last);
            assert!(stops(&file[..file.len() - gone], VIDEO), "{}", last.len());
        }
        // Cut a few bytes into the pack after it.
        assert!(stops(&file(&[full.clone(), full[..3].to_vec()]), VIDEO));
        assert!(stops(&file(&[full.clone(), full[..9].to_vec()]), VIDEO));
        // Too few packs to say how large one is, another stream, and none at all.
        assert!(!stops(&[full.clone(), full.clone()].concat(), VIDEO));
        assert!(!stops(&file(&[full]), 0xE1));
        assert!(!stops(&[], VIDEO));
        assert!(!stops(&[0, 0, 1, 0xBA], VIDEO));
    }

    /// As ffmpeg's `vob` has them: one stuffing byte in every header, and more where the video ends.
    #[test]
    fn stuffing_bytes_that_every_pack_has_fill_nothing() {
        let stuffed = |stuffing: usize| {
            let mut pack = pack(VIDEO, SIZE);
            pack.truncate(14);
            let header = [
                &[0x80, 0, u8::try_from(stuffing).unwrap()],
                &vec![0xFF; stuffing][..],
            ];
            pack.extend(packet(VIDEO, &header.concat(), SIZE - 14 - 6));
            pack
        };
        let usual = [1; 9].map(stuffed).concat();
        assert!(stops(&usual, VIDEO));
        assert!(!stops(&[usual, stuffed(12)].concat(), VIDEO));
    }

    #[test]
    fn packs_of_different_sizes_say_nothing() {
        let mut file = Vec::new();
        for length in [1000, 1400, 900, 2000, 1100, 1500] {
            let mut pack = pack(VIDEO, SIZE);
            pack.truncate(14);
            pack.extend(packet(VIDEO, &[0x80, 0, 0], length));
            file.extend(pack);
        }
        assert!(!stops(&file, VIDEO));
    }

    #[test]
    fn only_the_end_of_a_large_file_is_read() {
        let mut file = file(&[]);
        while file.len() < 3 << 20 {
            file.extend(pack(VIDEO, SIZE));
        }
        let mut input = std::io::Cursor::new(&file);
        assert!(stops_in_video(&mut input, VIDEO));
        file.extend(pack(VIDEO, 500));
        assert!(!stops_in_video(&mut std::io::Cursor::new(&file), VIDEO));
    }

    #[test]
    fn stuffing_is_told_from_the_fields_of_a_packets_header() {
        let packet = |flags: u8, header: &[u8]| {
            let mut bytes = vec![0, 0, 1, VIDEO, 1, 0, 0x80, flags];
            bytes.push(u8::try_from(header.len()).unwrap());
            bytes.extend(header);
            bytes
        };
        assert_eq!(stuffing_in(&packet(0, &[])), 0);
        assert_eq!(stuffing_in(&packet(0, &[0xFF])), 1);
        // Both time stamps, and the buffer's size.
        let mut header = vec![0x31, 0, 1, 0, 0xFF, 0x11, 0, 1, 0, 0xFF, 0x1E, 0x60, 0xE8];
        assert_eq!(stuffing_in(&packet(0xC1, &header)), 0);
        header.extend([0xFF, 0xFF]);
        assert_eq!(stuffing_in(&packet(0xC1, &header)), 2);
        // MPEG-1: first of all.
        assert_eq!(stuffing_in(&[0, 0, 1, VIDEO, 1, 0, 0xFF, 0xFF, 0x0F]), 2);
        assert_eq!(stuffing_in(&[0, 0, 1, VIDEO, 1, 0, 0x0F, 0x55]), 0);
        assert_eq!(stuffing_in(&[]), 0);
    }
}
