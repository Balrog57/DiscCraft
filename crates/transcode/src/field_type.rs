//! How a video file's frames are scanned (Encore's フィールドタイプ of an asset: no fields, odd / upper field first,
//! even / lower field first), read from its headers without decoding it: an MPEG-2 stream's sequence extension and
//! first picture coding extension (ISO/IEC 13818-2 6.2.2.3, 6.2.3.1), or an H.264 sequence parameter set's
//! frame_mbs_only_flag (ITU-T H.264 7.3.2.1.1), found as Annex B or in an `avcC` record (an MP4's or a Matroska
//! file's decoder configuration, ISO/IEC 14496-15 5.2.4.1), and which field comes first from the first picture's slice
//! header (M12.42 for Annex B; M6.645 for an `avcC` stream, its first sample). DV (M6.410) by its first frame's VAUX
//! source control pack (ITU-R BT.1618-1 Table 14: interlaced or not, which field first); the lower field first when no
//! frame is found.
//!
//! M6.794: in a file with a list of its tracks (MP4, QuickTime, Matroska, MXF, AVI) the coding of its first video track
//! says which of these is read, or another coding's own ([`crate::container_fields`]). They were looked for in the first
//! and last bytes of every file, where the compressed pictures of another coding can hold any bytes, start codes too: an
//! FFV1 or HEVC file of whole frames was now and then interlaced. Only files without such a list (elementary, program
//! and transport streams, raw DV) are searched so now.
//!
//! M6.799: an H.264 stream whose order counts and `pic_struct` contradict each other has the order its pictures have
//! ([`crate::shown_order`]).

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::container_fields;

/// How a video's frames are scanned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldType {
    /// Whole frames (progressive scan).
    Progressive,
    /// Two fields a frame, the upper (odd) one first.
    UpperFirst,
    /// Two fields a frame, the lower (even) one first.
    LowerFirst,
}

impl FieldType {
    /// The name in command results.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            FieldType::Progressive => "progressive",
            FieldType::UpperFirst => "upperFirst",
            FieldType::LowerFirst => "lowerFirst",
        }
    }
}

/// How much of the start and of the end of a file is read: an MP4's `moov` (with its `avcC`) is often at the end.
const PART: u64 = 4 << 20;

/// The names the answers are remembered by (M6.794's `field type` had no disputes settled).
const FACT: &str = "field order";
const MISREAD: &str = "fields misread";
const SETTLED: &str = "field order settled";

/// What a file's headers say of its fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) scan: FieldType,
    /// M6.799: they also say the other order of the two fields (an H.264 stream's counts against its hint:
    /// [`crate::h264_sps::FieldOrder`]).
    pub(crate) disputed: bool,
}

impl From<FieldType> for Found {
    fn from(scan: FieldType) -> Self {
        Self {
            scan,
            disputed: false,
        }
    }
}

impl Found {
    /// The scan of the video at `path`: M6.799, where its headers are in dispute, as its pictures tell
    /// ([`crate::shown_order`]); as the hint says where they do not.
    fn settled(self, path: &Path) -> FieldType {
        let told = self
            .disputed
            .then(|| crate::shown_order::top_first(path))
            .flatten();
        match told {
            Some(true) => FieldType::UpperFirst,
            Some(false) => FieldType::LowerFirst,
            None => self.scan,
        }
    }
}

/// What the headers of the video at `path` say.
fn found(path: &Path) -> Option<Found> {
    container_fields::scan(path).unwrap_or_else(|| anywhere_at_the_ends(path))
}

/// How the frames of the video at `path` are scanned, when its headers or its container's say; `None` otherwise. The
/// answer is remembered.
#[must_use]
pub fn field_type(path: &Path) -> Option<FieldType> {
    if let Some(known) = crate::media_cache::fact(FACT, path) {
        return [
            FieldType::Progressive,
            FieldType::UpperFirst,
            FieldType::LowerFirst,
        ]
        .into_iter()
        .find(|found| found.as_str() == known);
    }
    let found = found(path);
    let settled = found.map(|found| found.settled(path));
    crate::media_cache::remember(FACT, path, settled.map_or("none", FieldType::as_str));
    let changed = settled != found.map(|found| found.scan);
    crate::media_cache::remember(SETTLED, path, if changed { "1" } else { "0" });
    settled
}

/// M6.799: whether the pictures of the video at `input` gave its fields the other order than the hint of its H.264
/// stream does, which had been believed: each frame's two fields were converted, and shown, the wrong way round in
/// time. The conversions' caches make those again. The answer is remembered.
#[must_use]
pub fn fields_were_swapped(input: &Path) -> bool {
    if let Some(known) = crate::media_cache::fact(SETTLED, input) {
        return known == "1";
    }
    found(input).is_some_and(|found| found.disputed && found.settled(input) != found.scan)
}

/// M6.794: whether the fields of the video at `input` had been misread: interlaced video by what had not been read (its
/// first frame's header or its container's, or H.264's in a `moov` larger than the part of the file that was read),
/// which was converted as progressive video, its two fields mixed; and progressive video some of whose compressed bytes
/// passed for an interlaced stream's. The conversions' caches make both again. The answer is remembered.
#[must_use]
pub fn fields_were_misread(input: &Path) -> bool {
    if let Some(known) = crate::media_cache::fact(MISREAD, input) {
        return known == "1";
    }
    let order = |found: Option<Found>| {
        found
            .map(|found| found.scan)
            .filter(|scan| *scan != FieldType::Progressive)
    };
    let misread = order(found(input)) != order(anywhere_at_the_ends(input));
    crate::media_cache::remember(MISREAD, input, if misread { "1" } else { "0" });
    misread
}

/// The first [`PART`] of the file `path`.
pub(crate) fn head_of(path: &Path) -> Option<Vec<u8>> {
    let mut head = Vec::new();
    let _ = std::fs::File::open(path)
        .ok()?
        .take(PART)
        .read_to_end(&mut head)
        .ok()?;
    Some(head)
}

/// How the frames of the video at `path` are scanned by the MPEG-2, H.264 or DV headers found anywhere in the first and
/// the last [`PART`] of the file: for a file without a list of its tracks, and how every file was read before M6.794
/// ([`fields_were_misread`]).
fn anywhere_at_the_ends(path: &Path) -> Option<Found> {
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let mut head = Vec::new();
    let _ = (&mut file).take(PART).read_to_end(&mut head).ok()?;
    // DV before the others: its compressed bytes can hold anything, start codes too. In a MOV the sample
    // description may be at the end (M6.413).
    if crate::dv_source::is_dv(&head) || crate::dv_source::names_dv(&head) {
        // In MXF the first frame is where its table says (M6.570): the header metadata before it is no DV.
        let scan = crate::dv_source::first_mxf_frame(path, &head)
            .and_then(|frame| dv_scan(&frame))
            .or_else(|| dv_scan(&head));
        return Some(scan.unwrap_or(FieldType::LowerFirst).into());
    }
    // MPEG first: its slice start codes (00 00 01 07, …) would pass for H.264 parameter sets.
    if let Some(found) = mpeg2(&head)
        .map(Found::from)
        .or_else(|| h264_annex_b(&head))
    {
        return Some(found);
    }
    if let Some(found) = h264_avcc(&head) {
        return Some(first_sample_order(path, found));
    }
    if length <= PART {
        return None;
    }
    let _ = file.seek(SeekFrom::Start(length - PART)).ok()?;
    let mut tail = Vec::new();
    let _ = file.take(PART).read_to_end(&mut tail).ok()?;
    if crate::dv_source::names_dv(&tail) {
        return Some(dv_scan(&head).unwrap_or(FieldType::LowerFirst).into());
    }
    h264_avcc(&tail).map(|found| first_sample_order(path, found))
}

/// M6.645: an interlaced `avcC` stream's field order (an MP4's, a QuickTime file's, a Matroska file's) from its first
/// picture, as an Annex B stream's ([`crate::h264_sps::field_order_in_annex_b`]): its first sample, read as an
/// Annex B access unit with the parameter sets before it ([`crate::coded_video::CodedVideo`]). Such a stream whose
/// bottom field comes first (720 x 480 H.264 made from DV, say) had been taken for one whose top field does: its DVD
/// or Blu-ray showed each frame's fields in the wrong order. `found` (from the parameter sets alone) when the picture
/// cannot be read or does not say.
pub(crate) fn first_sample_order(path: &Path, found: FieldType) -> Found {
    if found != FieldType::UpperFirst {
        return found.into();
    }
    let order = || {
        let mut video = crate::coded_video::CodedVideo::open(path)?;
        if video.codec != crate::coded_video::CodedCodec::H264 {
            return None;
        }
        let (picture, _) = video.next().ok()??;
        let sps = crate::h264_sps::first_in_annex_b(&picture)?;
        (!sps.frame_mbs_only).then(|| of_sps(sps, Some(&picture)))
    };
    order().unwrap_or_else(|| found.into())
}

/// The scan of the first DV frame in `bytes` (a DV file, or a container's samples): where its header, subcode and VAUX
/// DIF blocks start a DIF sequence (M6.569), followed by the rest of its VAUX blocks, its first audio block and its first
/// video block (M6.570: other data can pass for the first four blocks). `None` when no whole DIF sequence of one is
/// there.
pub(crate) fn dv_scan(bytes: &[u8]) -> Option<FieldType> {
    // The section type of each DIF block (BT.1618-1 Fig. 4): header 0, subcode 1, VAUX 2, audio 3, video 4.
    let section = |at: usize, block: usize| {
        bytes
            .get(at + block * disccraft_dv::DIF_BLOCK)
            .map(|&id| id >> 5)
    };
    let at = bytes
        .array_windows::<3>()
        .enumerate()
        .filter(|(_, id)| id[0] >> 5 == 0 && id[1] >> 4 == 0 && id[2] == 0)
        .map(|(at, _)| at)
        .find(|&at| {
            bytes.get(at..).is_some_and(disccraft_dv::sniff)
                && [(4, 2), (5, 2), (6, 3), (7, 4)]
                    .iter()
                    .all(|&(block, kind)| section(at, block) == Some(kind))
        })?;
    let header = disccraft_dv::header(bytes.get(at..)?).ok()?;
    Some(match header.scan {
        disccraft_dv::Scan::LowerFieldFirst => FieldType::LowerFirst,
        disccraft_dv::Scan::UpperFieldFirst => FieldType::UpperFirst,
        disccraft_dv::Scan::Progressive => FieldType::Progressive,
    })
}

/// The positions of the start codes (00 00 01) in `data`.
fn start_codes(data: &[u8]) -> impl Iterator<Item = usize> + '_ {
    data.array_windows()
        .enumerate()
        .filter(|(_, window)| **window == [0, 0, 1])
        .map(|(at, _)| at)
}

/// An MPEG-1 or MPEG-2 video stream's scan, from its first sequence header (one followed by what follows a sequence
/// header, so other bytes are not taken for one): MPEG-1 (a GOP or a picture right after it) is progressive; MPEG-2
/// (its sequence extension right after it) by progressive_sequence, else by its first picture's progressive_frame
/// and top_field_first.
pub(crate) fn mpeg2(data: &[u8]) -> Option<FieldType> {
    let byte = |at: usize| data.get(at).copied();
    // The start code after a sequence header and its quantiser matrices (at most 140 bytes).
    let after = |header: usize| {
        start_codes(data.get(header + 4..(header + 160).min(data.len()))?)
            .map(|at| header + 4 + at)
            .next()
    };
    let (extension, code) = start_codes(data)
        .filter(|&at| byte(at + 3) == Some(0xB3))
        .find_map(|header| {
            let next = after(header)?;
            let code = byte(next + 3)?;
            let extension = code == 0xB5 && byte(next + 4).is_some_and(|b| b >> 4 == 1);
            (extension || code == 0xB8 || code == 0x00).then_some((next, code))
        })?;
    if code != 0xB5 {
        return Some(FieldType::Progressive);
    }
    if byte(extension + 5)? & 0x08 != 0 {
        return Some(FieldType::Progressive);
    }
    // The first picture's coding extension (identifier 8): top_field_first is the top bit of its fourth byte,
    // progressive_frame of its fifth.
    let coding = start_codes(data.get(extension..)?)
        .map(|at| extension + at)
        .find(|&at| byte(at + 3) == Some(0xB5) && byte(at + 4).is_some_and(|b| b >> 4 == 8))?;
    let (flags, progressive) = (byte(coding + 7)?, byte(coding + 8)?);
    Some(if progressive & 0x80 != 0 {
        FieldType::Progressive
    } else if flags & 0x80 != 0 {
        FieldType::UpperFirst
    } else {
        FieldType::LowerFirst
    })
}

/// The scan an H.264 sequence parameter set says: frames, or fields; then (M12.42) the bottom field first when the
/// stream's first picture says so ([`crate::h264_sps::field_order_in_annex_b`], `stream` the Annex B bytes
/// around it), else the top field first (what interlaced HD video mostly has, and what a stream without its pictures
/// at hand, an `avcC` record's, is taken for until its first sample is read: [`first_sample_order`]).
pub(crate) fn of_sps(sps: crate::h264_sps::Sps, stream: Option<&[u8]>) -> Found {
    if sps.frame_mbs_only {
        return FieldType::Progressive.into();
    }
    let order = stream.map_or_else(Default::default, |data| {
        crate::h264_sps::field_order_in_annex_b(data, &sps)
    });
    Found {
        scan: if order.top_first() == Some(false) {
            FieldType::LowerFirst
        } else {
            FieldType::UpperFirst
        },
        disputed: order.is_disputed(),
    }
}

/// The first Annex B sequence parameter set's scan (an elementary stream, or a transport stream's video, whose
/// packets' headers are taken out first so they do not cut through the parameter sets and slice headers).
pub(crate) fn h264_annex_b(data: &[u8]) -> Option<Found> {
    let video = ts_video(data);
    let stream = video.as_deref().unwrap_or(data);
    let sps = crate::h264_sps::first_in_annex_b(stream)?;
    Some(of_sps(sps, Some(stream)))
}

/// The payload of the packets of the PID that carries video in a transport stream (`data` from its start: 188-byte
/// packets, or 192 with a four-byte time code first, as a Blu-ray's .m2ts), in order: the PID whose payload holds the
/// first H.264 sequence parameter set (a start code before NAL type 7). `None` when `data` is no transport stream.
fn ts_video(data: &[u8]) -> Option<Vec<u8>> {
    let (size, offset) = [(188usize, 0usize), (192, 4)]
        .into_iter()
        .find(|&(size, offset)| {
            (0..3).all(|packet| data.get(offset + packet * size) == Some(&0x47))
        })?;
    let mut payloads: Vec<(u16, Vec<u8>)> = Vec::new();
    for packet in data.get(offset..)?.chunks_exact(size) {
        let [sync, high, low, flags, ..] = *packet else {
            continue;
        };
        if sync != 0x47 {
            break;
        }
        let pid = u16::from(high & 0x1F) << 8 | u16::from(low);
        let control = (flags >> 4) & 3;
        if control & 1 == 0 {
            continue;
        }
        let start = if control & 2 != 0 {
            5usize.saturating_add(usize::from(*packet.get(4)?))
        } else {
            4
        };
        let Some(payload) = packet.get(start..) else {
            continue;
        };
        match payloads.iter_mut().find(|(id, _)| *id == pid) {
            Some((_, bytes)) => bytes.extend_from_slice(payload),
            None => payloads.push((pid, payload.to_vec())),
        }
    }
    payloads.into_iter().map(|(_, bytes)| bytes).find(|bytes| {
        bytes
            .array_windows()
            .any(|&[a, b, c, nal]| [a, b, c] == [0, 0, 1] && nal & 0x1F == 7 && nal & 0x80 == 0)
    })
}

/// The scan of the first sequence parameter set of an `avcC` record: configurationVersion 1, the profile, its
/// compatibility and level, the NAL length size (top six bits set), one SPS (top three bits set), its length and its
/// NAL unit (type 7).
pub(crate) fn h264_avcc(data: &[u8]) -> Option<FieldType> {
    data.array_windows::<9>()
        .enumerate()
        .filter(|&(_, &[version, _, _, _, size, count, _, _, nal])| {
            version == 1
                && size & 0xFC == 0xFC
                && count & 0xE0 == 0xE0
                && count & 0x1F >= 1
                && nal & 0x1F == 7
        })
        .find_map(|(at, &[_, profile, _, level, _, _, high, low, _])| {
            let length = usize::from(u16::from_be_bytes([high, low]));
            let nal = data.get(at + 9..at + 8 + length)?;
            // The record repeats the SPS's profile and level.
            let sps = crate::h264_sps::parse(nal)?;
            (sps.profile == profile && sps.level == level).then(|| of_sps(sps, None).scan)
        })
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
    use super::{FieldType, h264_annex_b, h264_avcc, mpeg2};

    /// A sequence header (720x480, 29.97) followed by a sequence extension (progressive_sequence as given), a GOP,
    /// a picture and its coding extension (top_field_first and progressive_frame as given).
    pub(crate) fn mpeg2_head(
        progressive_sequence: bool,
        top_first: bool,
        progressive_frame: bool,
    ) -> Vec<u8> {
        let mut data = vec![
            0, 0, 1, 0xB3, 0x2D, 0x01, 0xE0, 0x24, 0xFF, 0xFF, 0xE0, 0x18,
        ];
        data.extend([
            0,
            0,
            1,
            0xB5,
            0x14,
            if progressive_sequence { 0x8A } else { 0x82 },
            0,
            0x01,
            0,
            0,
        ]);
        data.extend([0, 0, 1, 0xB8, 0, 0x08, 0, 0x40]);
        data.extend([0, 0, 1, 0x00, 0, 0x0F, 0xFF, 0xF8]);
        data.extend([
            0,
            0,
            1,
            0xB5,
            0x8F,
            0xFF,
            0xF3,
            if top_first { 0x80 } else { 0x00 } | 0x41,
            if progressive_frame { 0x80 } else { 0x00 },
        ]);
        data
    }

    /// M6.318: an MPEG-2 stream's scan from its headers: interlaced upper / lower field first, a progressive frame
    /// or sequence; MPEG-1 (no extension) is progressive; no sequence header, nothing.
    #[test]
    fn an_mpeg2_streams_fields_are_read_from_its_headers() {
        assert_eq!(
            mpeg2(&mpeg2_head(false, true, false)),
            Some(FieldType::UpperFirst)
        );
        assert_eq!(
            mpeg2(&mpeg2_head(false, false, false)),
            Some(FieldType::LowerFirst)
        );
        assert_eq!(
            mpeg2(&mpeg2_head(false, true, true)),
            Some(FieldType::Progressive)
        );
        assert_eq!(
            mpeg2(&mpeg2_head(true, true, false)),
            Some(FieldType::Progressive)
        );
        let mpeg1 = vec![
            0, 0, 1, 0xB3, 0x2D, 0x01, 0xE0, 0x24, 0xFF, 0xFF, 0xE0, 0x18, 0, 0, 1, 0xB8, 0, 0,
        ];
        assert_eq!(mpeg2(&mpeg1), Some(FieldType::Progressive));
        assert_eq!(mpeg2(&[0, 0, 1, 0xB5, 0x8F, 0xFF, 0xF3, 0x80, 0]), None);
        assert_eq!(mpeg2(&[]), None);
        // Cut short: nothing to read is no answer, not a fault.
        let head = mpeg2_head(false, true, false);
        assert_eq!(mpeg2(&head[..head.len() - 2]), None);
    }

    /// The sequence parameter set of a 1080i High@4.1 stream (frame_mbs_only_flag 0), as `h264_sps` tests it.
    pub(crate) const INTERLACED_SPS: [u8; 41] = [
        0x64, 0x00, 0x29, 0xac, 0xd1, 0x40, 0x78, 0x04, 0x4f, 0xde, 0x02, 0x84, 0x04, 0x04, 0x05,
        0x00, 0x00, 0x03, 0x03, 0xe9, 0x00, 0x00, 0xea, 0x60, 0xe6, 0xa0, 0x00, 0x17, 0xa6, 0xb0,
        0x00, 0x0b, 0xd3, 0x5a, 0x4c, 0x30, 0x0f, 0x8b, 0x16, 0x00, 0x00,
    ];

    /// M6.318: an H.264 stream's scan from its sequence parameter set, found as Annex B or in an `avcC` record.
    #[test]
    fn an_h264_streams_fields_are_read_from_its_sequence_parameter_set() {
        let expected = FieldType::UpperFirst;
        let mut annex_b = vec![0xAA, 0, 0, 0, 1, 0x67];
        annex_b.extend(INTERLACED_SPS);
        annex_b.extend([0, 0, 1, 0x68, 0xEE]);
        assert_eq!(h264_annex_b(&annex_b), Some(expected.into()));
        let mut record = vec![
            0x11, b'a', b'v', b'c', b'C', 1, 0x64, 0x00, 0x29, 0xFF, 0xE1, 0x00,
        ];
        record.push(u8::try_from(INTERLACED_SPS.len() + 1).unwrap());
        record.push(0x67);
        record.extend(INTERLACED_SPS);
        record.extend([1, 0, 4, 0x68, 0xEE, 0x3C, 0x80]);
        assert_eq!(h264_avcc(&record), Some(expected));
        assert_eq!(h264_avcc(&record[..10]), None);
        assert_eq!(h264_annex_b(&[0, 0, 1, 0x65, 0x88]), None);
    }
}
