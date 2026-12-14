//! M6.794: how the frames of a video are scanned in a file with a list of its tracks (MP4, QuickTime, Matroska, MXF,
//! AVI): what the coding of the first video track says of its fields, read from its first frame or its setup data, and
//! what the container says, for the codings that say nothing or whose headers DiscCraft does not read.
//!
//! - MPEG-2, H.264 and DV as [`crate::field_type`] reads them in a stream.
//! - Apple ProRes (SMPTE RDD 36, the frame header): `interlace_mode` 0 is a progressive frame, 1 an interlaced one whose
//!   top field comes first, 2 one whose bottom field does.
//! - FFV1 (RFC 9043, a slice header's `picture_structure`): 1 the top field first, 2 the bottom one, 3 progressive, 0 not
//!   said.
//! - HEVC (ITU-T H.265 7.4.4): `general_progressive_source_flag` alone is progressive,
//!   `general_interlaced_source_flag` alone is interlaced; both or neither say nothing.
//! - QuickTime's `fiel` in the sample description: the number of fields (1 progressive, 2 interlaced) and how they are
//!   stored: 1 and 6 one field after the other, the top or the bottom one first; 9 and 14 line by line, the top or the
//!   bottom field shown first (the codes Matroska took over).
//! - Matroska (RFC 9559, `FlagInterlaced`, and `FieldOrder` when that is 1).
//! - MXF (SMPTE ST 377-1, the picture descriptor's `FrameLayout` and `FieldDominance`).
//! - AVI (OpenDML's video properties header, `vprp`).
//!
//! The coded video's own word is taken before its container's. Neither is believed for pictures that are never
//! interlaced ([`can_have_fields`]): 720p footage, 24p.
//!
//! What each value means was checked with files of known order that ffmpeg (a black box) made: ProRes in MOV, Matroska
//! and MXF, and the others in what holds them (`tests/field_type.rs`). Not read: DNxHD's own frame header (a MOV of it
//! may have no `fiel`, and an MXF no `FieldDominance`), and HEVC whose fields are coded as pictures of their own.

use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use craft_media::isobmff::{self, CodecConfig};
use craft_media::matroska::{self, Codec, Demuxer, OpenOptions};
use craft_media::{ByteSource, ReadSeekSource, mxf};
use filmcraft_media::reader::{FileReader, SharedReader};

use crate::field_type::{self, FieldType, Found};

/// What a header says of a video's fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Says {
    Nothing,
    Progressive,
    /// Two fields a frame; the top one first, or not, when that is said.
    Fields(Option<bool>),
}

/// How the first video track of a file is coded, for the codings whose own headers are read.
enum Coding {
    Dv,
    /// MPEG-1 or MPEG-2 video.
    Mpeg,
    /// H.264 without a configuration record: with start codes, as a stream has it.
    AnnexB,
    /// H.264: the payload of the sequence parameter set in its configuration record.
    Avc(Vec<u8>),
    ProRes,
    /// Its picture size in the container, and its configuration record (none before version 3).
    Ffv1((u32, u32), Vec<u8>),
    /// What its configuration record says (the flags are in its profile).
    Hevc(Says),
    Other,
}

/// The first video track of a file.
struct Track {
    coding: Coding,
    /// The lines of its pictures.
    height: u32,
    /// Its frames a second, where the container says.
    rate: Option<f64>,
    /// What the container says of its fields.
    container: Says,
    /// The start of its first frame, [`Coding::bytes_wanted`] of it (empty: not read).
    first: Vec<u8>,
}

impl Coding {
    /// How much of the first frame is read: a ProRes frame's header, a whole FFV1 frame (its header is in the arithmetic
    /// code of its first slice), and for the rest what holds an MPEG-2 stream's first headers.
    fn bytes_wanted(&self) -> u64 {
        match self {
            Self::ProRes => 256,
            Self::Ffv1(..) => 64 << 20,
            Self::Hevc(_) | Self::Avc(_) | Self::AnnexB => 0,
            Self::Dv => disccraft_dv::LONGEST_FRAME as u64,
            Self::Mpeg | Self::Other => 64 << 10,
        }
    }

    /// By the four-character code of an AVI's stream, or of a Matroska track named as one; `format` is its
    /// BITMAPINFOHEADER, with the codec's own data after its 40 bytes.
    fn of_code(code: [u8; 4], size: (u32, u32), format: &[u8]) -> Self {
        match &crate::avi::upper(&code) {
            _ if crate::dv_source::dv_handler(&code) => Self::Dv,
            b"H264" | b"X264" | b"AVC1" | b"DAVC" | b"VSSH" => Self::AnnexB,
            b"FFV1" => Self::Ffv1(
                size,
                format.get(40..).map(<[u8]>::to_vec).unwrap_or_default(),
            ),
            _ => Self::Other,
        }
    }
}

/// How the frames of the video at `path` are scanned by its first video track ([`Track::fields`]); `Some(None)` when that
/// says nothing that can be believed. `None` when the file has no list of its tracks (it is a stream), or none with a
/// video track that can be read.
#[allow(clippy::option_option)]
pub(crate) fn scan(path: &Path) -> Option<Option<Found>> {
    let mut head = [0u8; 8];
    std::io::Read::read_exact(&mut File::open(path).ok()?, &mut head).ok()?;
    let track = if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        of_matroska(path)
    } else if head.starts_with(&[0x06, 0x0E, 0x2B, 0x34]) {
        of_mxf(path)
    } else if head.starts_with(b"RIFF") {
        of_avi(path)
    } else if matches!(
        head.get(4..),
        Some(b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip" | b"pnot")
    ) {
        of_mp4(path)
    } else {
        None
    }?;
    Some(track.fields(path))
}

/// Whether the frame `first` starts as one of MPEG-1 or MPEG-2 video: with the start code of a sequence, a GOP or a
/// picture (or of a pack, in a QuickTime movie of a program stream), zeros before it or not.
fn is_mpeg(first: &[u8]) -> bool {
    let zeros = first.iter().take_while(|&&byte| byte == 0).count();
    zeros >= 2
        && first.get(zeros) == Some(&1)
        && matches!(first.get(zeros + 1), Some(0xB3 | 0xB8 | 0x00 | 0xBA))
}

impl Track {
    /// How the frames of this track of the file `path` are scanned: by its own headers, else by [`Track::answer`].
    fn fields(&self, path: &Path) -> Option<Found> {
        let head = || field_type::head_of(path).unwrap_or_default();
        let mpeg = || field_type::mpeg2(&self.first).or_else(|| field_type::mpeg2(&head()));
        let own = match &self.coding {
            Coding::Dv => Some(Found::from(
                field_type::dv_scan(&self.first)
                    .or_else(|| field_type::dv_scan(&head()))
                    .unwrap_or(FieldType::LowerFirst),
            )),
            Coding::Avc(sps) => crate::h264_sps::parse(sps).map(|sps| {
                field_type::first_sample_order(path, field_type::of_sps(sps, None).scan)
            }),
            Coding::AnnexB => {
                let head = head();
                field_type::h264_annex_b(&head).or_else(|| {
                    field_type::h264_avcc(&head)
                        .map(|found| field_type::first_sample_order(path, found))
                })
            }
            Coding::Mpeg => mpeg().map(Found::from),
            // MPEG video has many names in a movie and in an AVI, and looks like no other.
            Coding::Other if is_mpeg(&self.first) => mpeg().map(Found::from),
            Coding::ProRes | Coding::Ffv1(..) | Coding::Hevc(_) | Coding::Other => None,
        };
        own.or_else(|| self.answer().map(Found::from))
    }

    /// By the ProRes, FFV1 or HEVC frame's own word, and the container's.
    fn answer(&self) -> Option<FieldType> {
        let (says, height) = match &self.coding {
            Coding::ProRes => prores(&self.first).unwrap_or((Says::Nothing, self.height)),
            Coding::Ffv1(size, record) => (ffv1(&self.first, *size, record), self.height),
            Coding::Hevc(says) => (*says, self.height),
            _ => (Says::Nothing, self.height),
        };
        let order = match (says, self.container) {
            (Says::Progressive, _) | (Says::Nothing, Says::Progressive) => {
                return Some(FieldType::Progressive);
            }
            (Says::Nothing, Says::Nothing) => return None,
            (Says::Fields(Some(top)), _) => Some(top),
            (Says::Fields(None), Says::Fields(order)) | (Says::Nothing, Says::Fields(order)) => {
                order
            }
            (Says::Fields(None), _) => None,
        };
        if !can_have_fields(height, self.rate) {
            return None;
        }
        Some(if order.unwrap_or_else(|| usual_order(height)) {
            FieldType::UpperFirst
        } else {
            FieldType::LowerFirst
        })
    }
}

/// Whether pictures of `height` lines, `rate` a second, can be interlaced ones: those of SD television (480, 486 and 576
/// lines, and the 512 and 608 of recorders that keep lines of the blanking) and of 1080i (with 1035 and 1088), 25, 29.97
/// or 30 a second. Nothing is interlaced at 720 lines, smaller pictures have had their fields mixed, those of 540 are
/// 1080i's fields coded apart (HEVC's `field_seq_flag`), and 23.976 or 24 frames in an interlaced stream are whole ones.
fn can_have_fields(height: u32, rate: Option<f64>) -> bool {
    matches!(height, 480..=512 | 576..=608 | 1035..=1088)
        && rate.is_none_or(|rate| (24.5..=30.5).contains(&rate))
}

/// Whether the top field comes first where nothing says: it does in 1080i (SMPTE ST 274) and in 576i, the bottom one
/// does in 480i (ITU-R BT.601: the first field of the 525-line system has the lower lines).
fn usual_order(height: u32) -> bool {
    !(480..576).contains(&height)
}

/// What the header of the ProRes frame `frame` says of its fields, and its height (SMPTE RDD 36): after the frame's size
/// and `icpf` (which Matroska leaves out), the header's size (20 bytes to 148 with its two matrices), a reserved byte,
/// the version, the encoder, the width, the height, and a byte with the chroma format, two reserved bits and
/// `interlace_mode`. `None` when it is no such header.
fn prores(frame: &[u8]) -> Option<(Says, u32)> {
    let header = match frame.get(4..8) {
        Some(b"icpf") => frame.get(8..)?,
        _ => frame,
    };
    let &[
        size_high,
        size_low,
        _,
        version,
        _,
        _,
        _,
        _,
        _,
        _,
        height_high,
        height_low,
        flags,
    ] = header.first_chunk::<13>()?;
    let size = u16::from_be_bytes([size_high, size_low]);
    let height = u32::from(u16::from_be_bytes([height_high, height_low]));
    if !(20..=148).contains(&size) || version > 1 || height == 0 {
        return None;
    }
    let says = match flags >> 2 & 3 {
        0 => Says::Progressive,
        1 => Says::Fields(Some(true)),
        2 => Says::Fields(Some(false)),
        _ => Says::Nothing,
    };
    Some((says, height))
}

/// What the first slice of the FFV1 frame `frame` says of its fields (RFC 9043, `picture_structure`).
fn ffv1(frame: &[u8], (width, height): (u32, u32), record: &[u8]) -> Says {
    let picture =
        disccraft_ffv1::Decoder::new(width, height, (!record.is_empty()).then_some(record))
            .and_then(|mut decoder| decoder.decode(frame));
    match picture.map(|picture| picture.picture_structure) {
        Ok(1) => Says::Fields(Some(true)),
        Ok(2) => Says::Fields(Some(false)),
        Ok(3) => Says::Progressive,
        _ => Says::Nothing,
    }
}

/// What the 48 constraint flags of an HEVC profile say (ITU-T H.265 7.3.3): `general_progressive_source_flag` is the
/// first, `general_interlaced_source_flag` the second.
fn hevc(flags: u64) -> Says {
    match (flags >> 47 & 1, flags >> 46 & 1) {
        (1, 0) => Says::Progressive,
        (0, 1) => Says::Fields(None),
        _ => Says::Nothing,
    }
}

/// The order of two interlaced fields by its code in QuickTime's `fiel` and in Matroska's `FieldOrder` (RFC 9559): 1 and
/// 9 show the top field first, 6 and 14 the bottom one; the others do not say.
fn order(code: u64) -> Option<bool> {
    match code {
        1 | 9 => Some(true),
        6 | 14 => Some(false),
        _ => None,
    }
}

/// `most` bytes of the `size` ones at `offset` of `source`, or all; empty when they run past its end.
fn start_of(source: &impl ByteSource, offset: u64, size: u64, most: u64) -> Vec<u8> {
    let length = size.min(most);
    if offset
        .checked_add(length)
        .is_none_or(|end| end > source.len())
    {
        return Vec::new();
    }
    let mut bytes = vec![0u8; usize::try_from(length).unwrap_or(0)];
    match source.read_at(offset, &mut bytes) {
        Ok(()) => bytes,
        Err(_) => Vec::new(),
    }
}

/// The first video track of the MP4 or QuickTime file `path`.
fn of_mp4(path: &Path) -> Option<Track> {
    let source = ReadSeekSource::new(File::open(path).ok()?).ok()?;
    let file = isobmff::open(&source).ok()?;
    let track = file
        .tracks
        .get(file.track_of_kind(isobmff::TrackKind::Video)?)?;
    let entry = track.entries.first()?;
    let video = entry.video.as_ref()?;
    let size = (u32::from(video.width), u32::from(video.height));
    let coding = match &entry.codec {
        _ if crate::dv_source::dv_handler(&entry.format.0) => Coding::Dv,
        CodecConfig::ProRes { .. } => Coding::ProRes,
        CodecConfig::Avc(avc) => of_record(avc),
        CodecConfig::Hevc(config) => Coding::Hevc(hevc(config.general_constraint_indicator_flags)),
        CodecConfig::Unknown { fourcc, raw } if fourcc.0 == *b"FFV1" => {
            Coding::Ffv1(size, crate::own_video::sample_entry_extra(raw))
        }
        _ => Coding::Other,
    };
    let first = track.samples.first().map_or_else(Vec::new, |sample| {
        start_of(
            &source,
            sample.offset,
            u64::from(sample.size),
            coding.bytes_wanted(),
        )
    });
    let ticks: u64 = track
        .samples
        .iter()
        .map(|sample| u64::from(sample.duration))
        .sum();
    Some(Track {
        coding,
        height: size.1,
        rate: (ticks > 0)
            .then(|| track.samples.len() as f64 * f64::from(track.timescale) / ticks as f64),
        container: video
            .field_info
            .map_or(Says::Nothing, |info| match info.fields {
                1 => Says::Progressive,
                2 => Says::Fields(order(u64::from(info.detail))),
                _ => Says::Nothing,
            }),
        first,
    })
}

/// H.264 by its configuration record.
fn of_record(record: &isobmff::AvcConfig) -> Coding {
    record
        .sps
        .first()
        .and_then(|sps| sps.get(1..))
        .map_or(Coding::Other, |sps| Coding::Avc(sps.to_vec()))
}

/// The most packets read from a Matroska file for the first one of its video.
const MOST_PACKETS: usize = 4096;

/// The first video track of the Matroska file `path`.
fn of_matroska(path: &Path) -> Option<Track> {
    let source = ReadSeekSource::new(File::open(path).ok()?).ok()?;
    let options = OpenOptions {
        index: false,
        verify_crc: false,
        index_limit: None,
    };
    let mut demuxer = Demuxer::with_options(source, options).ok()?;
    let number = demuxer.file().track_of_kind(matroska::TrackKind::Video)?;
    let track = demuxer.file().tracks.get(number)?;
    let video = track.video.as_ref()?;
    let size = (video.pixel_width, video.pixel_height);
    let coding = match &track.codec {
        Codec::ProRes { .. } => Coding::ProRes,
        Codec::Avc { avcc } => {
            isobmff::AvcConfig::parse(avcc).map_or(Coding::Other, |record| of_record(&record))
        }
        Codec::Hevc { hvcc } => Coding::Hevc(
            isobmff::HevcConfig::parse(hvcc).map_or(Says::Nothing, |record| {
                hevc(record.general_constraint_indicator_flags)
            }),
        ),
        Codec::VfwFourcc {
            fourcc,
            bitmap_info_header,
        } => Coding::of_code(*fourcc, size, bitmap_info_header),
        _ if matches!(track.codec_id.as_str(), "V_MPEG1" | "V_MPEG2") => Coding::Mpeg,
        _ if track.codec_id == "V_FFV1" => Coding::Ffv1(size, track.codec_private.clone()),
        _ => Coding::Other,
    };
    let container = match video.flag_interlaced {
        1 => Says::Fields(video.field_order.and_then(order)),
        2 => Says::Progressive,
        _ => Says::Nothing,
    };
    let rate = track
        .default_duration_ns
        .filter(|duration| *duration > 0)
        .map(|duration| 1e9 / duration as f64);
    let mut first = Vec::new();
    if coding.bytes_wanted() > 0 {
        for _ in 0..MOST_PACKETS {
            match demuxer.next_packet() {
                Ok(Some(packet)) if packet.track == number => {
                    first = packet.data;
                    break;
                }
                Ok(Some(_)) => {}
                _ => break,
            }
        }
    }
    Some(Track {
        coding,
        height: size.1,
        rate,
        container,
        first,
    })
}

/// The first picture track of the MXF file `path`. `FrameLayout` 0 is whole frames, 1 a field after the other, 3 fields
/// line by line, 4 progressive frames cut into fields (2 is one field of each frame); `FieldDominance` 2 is the second
/// field first. The first field is the one 1080i, 576i and 480i usually show first ([`usual_order`]).
fn of_mxf(path: &Path) -> Option<Track> {
    let source = ReadSeekSource::new(File::open(path).ok()?).ok()?;
    let file = mxf::open(&source).ok()?;
    let track = file
        .tracks
        .get(file.track_of_kind(mxf::TrackKind::Picture)?)?;
    let picture = track.picture.as_ref()?;
    let height = picture.frame_height();
    let coding = match track.codec {
        mxf::Codec::ProRes { .. } => Coding::ProRes,
        mxf::Codec::Dv => Coding::Dv,
        mxf::Codec::Mpeg2 => Coding::Mpeg,
        mxf::Codec::Avc { .. } => Coding::AnnexB,
        _ => Coding::Other,
    };
    let first = track.samples.first().map_or_else(Vec::new, |sample| {
        start_of(
            &source,
            sample.offset,
            u64::from(sample.size),
            coding.bytes_wanted(),
        )
    });
    Some(Track {
        coding,
        height,
        rate: (track.edit_rate.den > 0)
            .then(|| track.edit_rate.num as f64 / track.edit_rate.den as f64),
        container: match picture.frame_layout {
            0 | 4 => Says::Progressive,
            1 | 3 => Says::Fields(match picture.field_dominance {
                1 => Some(usual_order(height)),
                2 => Some(!usual_order(height)),
                _ => None,
            }),
            _ => Says::Nothing,
        },
        first,
    })
}

/// The first video stream of the AVI `path` (a type 1 DV file has none: its `iavs` stream is both): what its video properties header (OpenDML, `vprp`) says of its fields, the
/// first one shown described first, each with the line of the picture it starts at.
fn of_avi(path: &Path) -> Option<Track> {
    let reader: SharedReader = Arc::new(FileReader::open(path).ok()?);
    let avi = crate::avi::read_avi(&reader)?;
    let (number, stream) = avi
        .streams
        .iter()
        .enumerate()
        .find(|(_, stream)| &stream.kind == b"vids")?;
    // BITMAPINFOHEADER: its size, the width, the height (negative: the top line first).
    let (at, length) = stream.format;
    let format = crate::avi::read(&reader, at, length as usize).filter(|_| length >= 12)?;
    let width = crate::avi::le32(&format, 4);
    let height = crate::avi::le32(&format, 8).cast_signed().unsigned_abs();
    let coding = if crate::dv_source::dv_handler(&stream.handler) {
        Coding::Dv
    } else {
        Coding::of_code(stream.compression, (width, height), &format)
    };
    let first = avi
        .first_chunk(&reader, number)
        .filter(|_| coding.bytes_wanted() > 0)
        .and_then(|(at, size)| {
            let wanted = u64::from(size).min(coding.bytes_wanted());
            let there = at.checked_add(wanted)? <= reader.len();
            there.then(|| crate::avi::read(&reader, at, usize::try_from(wanted).ok()?))?
        })
        .unwrap_or_default();
    let [fields, one, other] = stream.fields;
    Some(Track {
        coding,
        height,
        rate: (stream.scale > 0 && stream.rate > 0)
            .then(|| f64::from(stream.rate) / f64::from(stream.scale)),
        container: match fields {
            1 => Says::Progressive,
            // Lines counted from the top of the picture; a television standard's line numbers do not tell.
            2 => Says::Fields((one.abs_diff(other) == 1).then_some(one < other)),
            _ => Says::Nothing,
        },
        first,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
    use super::{Coding, Says, Track, hevc, prores, scan};
    use crate::field_type::FieldType;
    use crate::field_type::tests::{INTERLACED_SPS, mpeg2_head};
    use disccraft_test_support::TempDir;

    /// The start of a ProRes frame (RDD 36): its size and `icpf`, a header of 148 bytes, 1920 x `height`, 4:2:2, of the
    /// given `interlace_mode`.
    fn frame(height: u16, mode: u8) -> Vec<u8> {
        let mut frame = vec![0, 0, 0x40, 0, b'i', b'c', b'p', b'f', 0, 148, 0, 0];
        frame.extend(b"test");
        frame.extend(1920u16.to_be_bytes());
        frame.extend(height.to_be_bytes());
        frame.extend([0x80 | mode << 2, 0, 2, 2, 2, 0, 0, 3]);
        frame.resize(8 + 148, 4);
        frame
    }

    /// A ProRes frame header says which field comes first, with and without (Matroska) the frame's size and `icpf`.
    #[test]
    fn a_prores_frame_says_how_it_is_scanned() {
        for (mode, says) in [
            (0, Says::Progressive),
            (1, Says::Fields(Some(true))),
            (2, Says::Fields(Some(false))),
            (3, Says::Nothing),
        ] {
            assert_eq!(prores(&frame(1080, mode)), Some((says, 1080)), "{mode}");
            assert_eq!(prores(&frame(486, mode)[8..]), Some((says, 486)), "{mode}");
        }
    }

    /// A header cut short, of an impossible size, of a version that does not exist or of no lines is none.
    #[test]
    fn what_is_no_prores_header_says_nothing() {
        let whole = frame(1080, 1);
        for length in 0..8 + 13 {
            assert_eq!(prores(&whole[..length]), None, "{length}");
        }
        for (at, bytes) in [(8, [0xFF, 0xFF]), (8, [0, 19]), (10, [0, 2]), (18, [0, 0])] {
            let mut odd = whole.clone();
            odd[at..at + 2].copy_from_slice(&bytes);
            assert_eq!(prores(&odd), None, "{at}: {bytes:?}");
        }
        assert_eq!(prores(&[0xFF; 64]), None);
    }

    fn answer(
        coding: Coding,
        height: u32,
        rate: Option<f64>,
        container: Says,
    ) -> Option<FieldType> {
        let first = match coding {
            Coding::ProRes => frame(u16::try_from(height).unwrap(), 1),
            _ => Vec::new(),
        };
        Track {
            coding,
            height,
            rate,
            container,
            first,
        }
        .answer()
    }

    /// The coded video's word is taken before its container's, and what can have no fields has none.
    #[test]
    fn the_stream_is_believed_before_its_container() {
        let ntsc = Some(30_000.0 / 1001.0);
        let (top, bottom) = (Says::Fields(Some(true)), Says::Fields(Some(false)));
        let (upper, lower) = (Some(FieldType::UpperFirst), Some(FieldType::LowerFirst));
        let progressive = Some(FieldType::Progressive);
        for (coding, height, rate, container, expected) in [
            (Coding::ProRes, 1080, ntsc, Says::Nothing, upper),
            (Coding::ProRes, 1080, ntsc, Says::Progressive, upper),
            (Coding::ProRes, 1080, ntsc, bottom, upper),
            (Coding::ProRes, 1080, Some(24_000.0 / 1001.0), top, None),
            (Coding::ProRes, 720, ntsc, top, None),
            (Coding::Other, 1080, ntsc, top, upper),
            (Coding::Other, 1080, Some(25.0), bottom, lower),
            (Coding::Other, 1080, None, bottom, lower),
            (Coding::Other, 1080, Some(60_000.0 / 1001.0), top, None),
            (Coding::Other, 1080, Some(f64::NAN), top, None),
            (Coding::Other, 720, ntsc, top, None),
            (Coding::Other, 240, ntsc, top, None),
            (Coding::Other, 2160, ntsc, top, None),
            (Coding::Other, 1080, ntsc, Says::Progressive, progressive),
            (Coding::Other, 1080, ntsc, Says::Nothing, None),
            // The order each television system has where nothing says.
            (Coding::Other, 486, ntsc, Says::Fields(None), lower),
            (Coding::Other, 576, Some(25.0), Says::Fields(None), upper),
            (Coding::Other, 1080, ntsc, Says::Fields(None), upper),
            // HEVC: its profile's flags; the order is its container's.
            (Coding::Hevc(hevc(1 << 47)), 1080, ntsc, top, progressive),
            (Coding::Hevc(hevc(1 << 46)), 1080, ntsc, bottom, lower),
            (Coding::Hevc(hevc(3 << 46)), 1080, ntsc, Says::Nothing, None),
            // Its fields coded as pictures of their own are no frames of two fields.
            (Coding::Hevc(hevc(1 << 46)), 540, None, top, None),
        ] {
            assert_eq!(
                answer(coding, height, rate, container),
                expected,
                "{height} lines, {rate:?} a second, {container:?}"
            );
        }
    }

    /// A QuickTime box.
    fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let size = u32::try_from(body.len() + 8).unwrap();
        [&size.to_be_bytes()[..], kind, body].concat()
    }

    fn words(values: &[u32]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_be_bytes())
            .collect()
    }

    /// A QuickTime movie of one frame `media` of the coding `codec`, 29.97 frames a second, 1920 x `height`, with a
    /// `fiel` in its sample description when one is given, whose sample table says that the frame is `size` bytes at
    /// `at` bytes into its media data.
    fn movie(
        codec: &[u8; 4],
        height: u16,
        fiel: Option<[u8; 2]>,
        media: &[u8],
        (at, size): (u32, u32),
    ) -> Vec<u8> {
        let head = [atom(b"ftyp", b"qt  \0\0\0\0qt  "), atom(b"mdat", media)].concat();
        let start = u32::try_from(head.len() - media.len()).unwrap();
        let mut entry = vec![0u8; 6];
        entry.extend([0, 1]);
        entry.extend([0; 16]);
        entry.extend(1920u16.to_be_bytes());
        entry.extend(height.to_be_bytes());
        entry.extend(words(&[72 << 16, 72 << 16, 0]));
        entry.extend([0, 1]);
        entry.extend([0; 32]);
        entry.extend([0, 24, 0xFF, 0xFF]);
        if let Some(fiel) = fiel {
            entry.extend(atom(b"fiel", &fiel));
        }
        let sample_table = [
            atom(b"stsd", &[words(&[0, 1]), atom(codec, &entry)].concat()),
            atom(b"stts", &words(&[0, 1, 1, 1001])),
            atom(b"stsc", &words(&[0, 1, 1, 1, 1])),
            atom(b"stsz", &words(&[0, size, 1])),
            atom(b"stco", &words(&[0, 1, start.wrapping_add(at)])),
        ]
        .concat();
        let mut handler = words(&[0]);
        handler.extend(b"mhlrvide");
        handler.extend([0; 13]);
        let data = atom(
            b"dinf",
            &atom(
                b"dref",
                &[words(&[0, 1]), atom(b"url ", &words(&[1]))].concat(),
            ),
        );
        let media_info = [
            atom(b"vmhd", &words(&[1, 0, 0])),
            data,
            atom(b"stbl", &sample_table),
        ]
        .concat();
        let mut track_header = words(&[7, 0, 0, 1, 0, 1001, 0, 0, 0, 0]);
        track_header.extend(words(&[1 << 16, 0, 0, 0, 1 << 16, 0, 0, 0, 1 << 30]));
        track_header.extend(words(&[1920 << 16, u32::from(height) << 16]));
        let track = [
            atom(b"tkhd", &track_header),
            atom(
                b"mdia",
                &[
                    atom(b"mdhd", &words(&[0, 0, 0, 30_000, 1001, 0])),
                    atom(b"hdlr", &handler),
                    atom(b"minf", &media_info),
                ]
                .concat(),
            ),
        ]
        .concat();
        let mut movie_header = words(&[0, 0, 0, 30_000, 1001, 1 << 16, 1 << 24, 0, 0]);
        movie_header.extend(words(&[1 << 16, 0, 0, 0, 1 << 16, 0, 0, 0, 1 << 30]));
        movie_header.extend(words(&[0, 0, 0, 0, 0, 0, 2]));
        [
            head,
            atom(
                b"moov",
                &[atom(b"mvhd", &movie_header), atom(b"trak", &track)].concat(),
            ),
        ]
        .concat()
    }

    /// M6.999: what DiscCraft reads itself of a QuickTime file, of one damaged in its boxes: an answer, and at once.
    #[test]
    fn damaged_movies_are_answered() {
        use disccraft_test_support::hostile::{box_cuts, for_each_damage};
        let dir = TempDir::new("damaged-movie").unwrap();
        let file = dir.join("movie.mov");
        let media = frame(1080, 1);
        let whole = movie(b"apch", 1080, Some([2, 9]), &media, (0, media.len() as u32));
        // Each fifteenth of some 3,000 cases.
        let mut seen = 0usize;
        for_each_damage(&whole, &box_cuts(&whole), 90, |_, damaged| {
            seen += 1;
            if !seen.is_multiple_of(15) {
                return;
            }
            std::fs::write(&file, damaged).unwrap();
            let _ = scan(&file);
            let _ = crate::cut_short::held(&file);
            let _ = crate::cut_short::is_cut_short(&file);
            let _ = crate::file_chapters(&file);
            let _ = crate::audio_stream_languages(&file);
            let _ = crate::first_picture_seconds(&file);
            let _ = crate::sample_fields::are_in(&file);
        });
        assert!(seen > 1_000, "{seen} cases");
    }

    /// A movie's fields: a ProRes frame's header before `fiel`, `fiel` where there is no header that is read, and where
    /// the frame lies past the end of the file, or says that it is longer than the file.
    #[test]
    fn a_movies_fields_are_its_frames_or_its_sample_descriptions() {
        let dir = TempDir::new("container-fields").unwrap();
        let file = dir.join("movie.mov");
        let scanned = |movie: &[u8]| {
            std::fs::write(&file, movie).unwrap();
            let found = scan(&file);
            let found = found.expect("no track").map(|found| found.scan);
            assert_eq!(crate::field_type(&file), found);
            assert_eq!(
                crate::fields_were_misread(&file),
                matches!(found, Some(FieldType::UpperFirst | FieldType::LowerFirst))
            );
            found
        };
        let (upper, lower) = (Some(FieldType::UpperFirst), Some(FieldType::LowerFirst));
        let progressive = Some(FieldType::Progressive);
        for (mode, fiel, expected) in [
            (1, Some([2, 9]), upper),
            (2, Some([2, 14]), lower),
            (0, Some([1, 0]), progressive),
            // The header before a `fiel` that is wrong, or not there.
            (2, None, lower),
            (1, Some([1, 0]), upper),
            (0, Some([2, 9]), progressive),
            // A mode that does not exist: what the container says.
            (3, Some([2, 14]), lower),
            (3, None, None),
        ] {
            let media = frame(1080, mode);
            let movie = movie(b"apch", 1080, fiel, &media, (0, media.len() as u32));
            assert_eq!(scanned(&movie), expected, "{mode} {fiel:?}");
        }
        // Frames that are not there.
        let media = frame(1080, 1);
        for at in [
            (1 << 20, 4096),
            (u32::MAX - 4096, 4096),
            (0, u32::MAX),
            (0, 12),
        ] {
            let movie = movie(b"apch", 1080, Some([2, 14]), &media, at);
            assert_eq!(scanned(&movie), lower, "{at:?}");
        }
        // Codings whose own headers are not read, and codes that say nothing.
        for (height, fiel, expected) in [
            (1080, Some([2, 1]), upper),
            (1080, Some([2, 6]), lower),
            (1080, Some([2, 77]), upper),
            (486, Some([2, 0]), lower),
            (1080, Some([0, 9]), None),
            (1080, Some([1, 9]), progressive),
            (720, Some([2, 9]), None),
            (1080, None, None),
        ] {
            let movie = movie(b"2vuy", height, fiel, &[0x80; 64], (0, 64));
            assert_eq!(scanned(&movie), expected, "{height} {fiel:?}");
        }
    }

    /// Bytes that are the headers of an interlaced stream of another coding: MPEG-2's sequence header, its extension and
    /// its first picture's; an H.264 sequence parameter set, after the length 00 00 01 67 that a NAL unit of 359 bytes
    /// has before it in an MP4; and a QuickTime sample description of DV.
    fn other_streams() -> [Vec<u8>; 3] {
        let mut unit = vec![0, 0, 1, 0x67];
        unit.extend(INTERLACED_SPS);
        let description = atom(b"stsd", &[words(&[0, 1]), atom(b"dvc ", &[0; 78])].concat());
        [mpeg2_head(false, true, false), unit, description]
    }

    /// The compressed bytes of a frame may hold any header. Those of a movie and of an AVI of another coding say nothing
    /// of its fields (they had made interlaced video of it); in a stream, they are its headers.
    #[test]
    fn a_frames_bytes_are_no_other_streams_headers() {
        let dir = TempDir::new("container-fields-bytes").unwrap();
        for (number, bytes) in other_streams().into_iter().enumerate() {
            let stream = dir.join(format!("{number}.stream"));
            std::fs::write(&stream, &bytes).unwrap();
            let found = crate::field_type(&stream);
            assert!(
                matches!(found, Some(FieldType::UpperFirst | FieldType::LowerFirst)),
                "{number}: {found:?}"
            );
            assert!(!crate::fields_were_misread(&stream), "{number}");
            let mut media = vec![0x55; 64];
            media.extend(bytes);
            media.resize(media.len() + 400, 0x55);
            let size = media.len() as u32;
            let file = dir.join(format!("{number}.mov"));
            for (codec, fiel, expected) in [
                (b"2vuy", None, None),
                (b"2vuy", Some([1, 0]), Some(FieldType::Progressive)),
                (b"hvc1", None, None),
            ] {
                let movie = movie(codec, 1080, fiel, &media, (0, size));
                std::fs::write(&file, movie).unwrap();
                assert_eq!(crate::field_type(&file), expected, "{number} {codec:?}");
                assert!(crate::fields_were_misread(&file), "{number} {codec:?}");
            }
            let file = dir.join(format!("{number}.avi"));
            std::fs::write(&file, avi(1080, 30_000, &[], &media)).unwrap();
            assert_eq!(crate::field_type(&file), None, "{number}");
            assert!(crate::fields_were_misread(&file), "{number}");
        }
    }

    /// MPEG-2 is MPEG-2 by its first frame, whatever a movie or an AVI calls it, and is read past that when it has no
    /// headers there.
    #[test]
    fn mpeg_video_is_known_by_its_first_frame() {
        let dir = TempDir::new("container-fields-mpeg").unwrap();
        let file = dir.join("movie");
        let head = mpeg2_head(false, false, false);
        // A GOP and a picture before the first sequence header.
        let late = [
            vec![
                0, 0, 1, 0xB8, 0, 8, 0, 0x40, 0, 0, 1, 0, 0, 0x0F, 0xFF, 0xF8,
            ],
            head.clone(),
        ]
        .concat();
        for media in [head, late] {
            let first = media.len().min(16) as u32;
            std::fs::write(&file, movie(b"mx5n", 1080, None, &media, (0, first))).unwrap();
            assert_eq!(crate::field_type(&file), Some(FieldType::LowerFirst));
            assert!(!crate::fields_were_misread(&file));
            std::fs::write(&file, avi(1080, 30_000, &[], &media)).unwrap();
            assert_eq!(crate::field_type(&file), Some(FieldType::LowerFirst));
            assert!(!crate::fields_were_misread(&file));
        }
    }

    /// An AVI of the one frame `frame` (none when it is empty), 1920 x `height`, whose video stream's list has the video
    /// properties header `properties`.
    fn avi(height: i32, rate: u32, properties: &[u32], frame: &[u8]) -> Vec<u8> {
        let chunk = |kind: &[u8; 4], body: &[u8]| {
            let size = u32::try_from(body.len()).unwrap();
            [&kind[..], &size.to_le_bytes(), body].concat()
        };
        let little = |values: &[u32]| -> Vec<u8> {
            values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect()
        };
        let mut header = b"vidsULY2".to_vec();
        header.extend(little(&[0, 0, 0, 1001, rate, 0, 1, 0, 0, 0, 0, 0]));
        let mut format = little(&[40, 1920, height.cast_unsigned(), 1 | 24 << 16]);
        format.extend(b"ULY2");
        format.extend(little(&[0, 0, 0, 0, 0]));
        let stream = [
            b"strl".to_vec(),
            chunk(b"strh", &header),
            chunk(b"strf", &format),
            chunk(b"vprp", &little(properties)),
        ]
        .concat();
        let headers = [
            b"hdrl".to_vec(),
            chunk(b"avih", &[0; 56]),
            chunk(b"LIST", &stream),
        ]
        .concat();
        let file = [
            b"AVI ".to_vec(),
            chunk(b"LIST", &headers),
            chunk(b"LIST", &[b"movi".to_vec(), chunk(b"00dc", frame)].concat()),
        ]
        .concat();
        chunk(b"RIFF", &file)
    }

    /// An AVI's fields are what its video properties header says; one cut short, or of another standard's line numbers,
    /// says no more than it has.
    #[test]
    fn an_avis_fields_are_in_its_video_properties() {
        let dir = TempDir::new("container-fields-avi").unwrap();
        let file = dir.join("movie.avi");
        let fields = |first: u32, second: u32| {
            let mut properties = vec![0, 0, 30, 1920, 1080, 16 << 16 | 9, 1920, 1080, 2];
            properties.extend([540, 1920, 540, 1920, 0, 0, 0, first]);
            properties.extend([540, 1920, 540, 1920, 0, 0, 0, second]);
            properties
        };
        let (upper, lower) = (Some(FieldType::UpperFirst), Some(FieldType::LowerFirst));
        let progressive = Some(FieldType::Progressive);
        for (height, rate, properties, expected) in [
            (1080, 30_000, fields(0, 1), upper),
            (-1080, 30_000, fields(1, 0), lower),
            (480, 30_000, fields(23, 285), lower),
            (576, 25_025, fields(23, 335), upper),
            (1080, 30_000, fields(0, 1)[..9].to_vec(), upper),
            (1080, 30_000, fields(0, 1)[..8].to_vec(), None),
            (1080, 30_000, vec![0, 0, 30, 0, 0, 0, 0, 0, 1], progressive),
            (1080, 30_000, vec![0, 0, 30, 0, 0, 0, 0, 0, u32::MAX], None),
            (1080, 60_000, fields(0, 1), None),
            (720, 30_000, fields(0, 1), None),
            (i32::MIN, 30_000, fields(0, 1), None),
            (1080, 30_000, Vec::new(), None),
        ] {
            std::fs::write(&file, avi(height, rate, &properties, &[])).unwrap();
            assert_eq!(
                scan(&file).map(|found| found.map(|found| found.scan)),
                Some(expected),
                "{height} {rate} {properties:?}"
            );
        }
    }
}
