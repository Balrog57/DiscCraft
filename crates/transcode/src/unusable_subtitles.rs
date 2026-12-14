//! M6.1041: the subtitle tracks inside a video file that cannot be taken out ([`crate::embedded_subtitles`] gives those
//! that can), so that the one who puts the file on a timeline hears of them: they were left out and nothing was said.
//!
//! - Matroska: the codec names of the Matroska specifications, and tracks stored encrypted or compressed in a way that is
//!   not read.
//! - MP4 / MOV: tracks of the handlers for subtitles by their sample entries (ISO/IEC 14496-30: `wvtt`, `stpp`; QuickTime's
//!   closed captions `c608`, `c708`).
//! - Transport streams: what the programme's table says of them. A Blu-ray's PGS and text have stream types of their own;
//!   DVB's subtitles and teletext are named by descriptors (ETSI EN 300 468 V1.16.1, 6.2.41 and 6.2.43, Tables 99, 101 and
//!   102; of teletext only the pages that are subtitles), and so are the captions of Japanese broadcasts. ARIB STD-B10 V4.6-E1 (Table 6-32: the data component descriptor, 0xFD) and ARIB STD-B24 V6.2-E1
//!   (volume 1 part 3: 9.6.1, the component 0x0008; 9.2, Tables 9-1 and 9-2: the data groups. Volume 3: 5.1, Table 5-1:
//!   what is before them in a packet), both free on ARIB's site. Broadcasts name the stream whether or not the programme has
//!   captions, so it counts only when it holds a caption statement, not just the management data that is sent all the time.

use std::path::Path;

use craft_media::isobmff;
use craft_media::matroska::TrackKind;
use craft_media::mpegts::{self, StreamId};

use crate::embedded_subtitles::{language, mp4_language, mp4_subtitle_tracks, open, open_mp4};
use crate::near_units::NearUnits;
use crate::ts_streams;

/// The stream type of private data in packets with times.
const PRIVATE_PES: u8 = 0x06;
/// A Blu-ray's stream types for subtitles: pictures (PGS) and text.
const BLURAY_PGS: u8 = 0x90;
const BLURAY_TEXT: u8 = 0x92;
/// The tags of DVB's teletext and subtitling descriptors.
const TELETEXT: u8 = 0x56;
const DVB_SUBTITLES: u8 = 0x59;
/// The types of teletext pages that are subtitles: for all, and for the hard of hearing.
const SUBTITLE_PAGES: [u8; 2] = [0x02, 0x05];
/// What ARIB's captions are called.
const ARIB: &str = "ARIB";
/// The tag of ARIB's data component descriptor.
const DATA_COMPONENT: u8 = 0xFD;
/// The data component of captions.
const CAPTIONS: [u8; 2] = [0x00, 0x08];
/// The most packets of a caption stream that are looked at for a caption (the management data comes every few seconds).
const MOST_CAPTIONS: usize = 2_000;

/// A subtitle track inside a video file that cannot be taken out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnusableSubtitle {
    /// What it is: `DVB`, `teletext`, `ARIB`, `WebVTT`, ..., or what the file calls it.
    pub format: String,
    /// The language the file names for it, as written; `None` for none, or `und`.
    pub language: Option<String>,
}

/// The subtitle tracks of the video file at `path` that cannot be taken out, in its order. Those of a DVD's program stream
/// are not listed there.
#[must_use]
pub fn unusable_subtitles(path: &Path) -> Vec<UnusableSubtitle> {
    let found = in_matroska(path)
        .or_else(|| in_mp4(path))
        .or_else(|| in_transport_stream(path));
    found.unwrap_or_default()
}

fn in_matroska(path: &Path) -> Option<Vec<UnusableSubtitle>> {
    let file = open(path, false)?;
    let tracks = file.tracks().iter();
    let left = tracks.filter(|track| {
        track.kind == TrackKind::Subtitle && crate::embedded_subtitles::format(track).is_none()
    });
    Some(
        left.map(|track| UnusableSubtitle {
            format: match track.codec_id.as_str() {
                "S_DVBSUB" => "DVB".to_owned(),
                "S_ARIBSUB" => "ARIB".to_owned(),
                "S_HDMV/TEXTST" => "TextST".to_owned(),
                "S_HDMV/PGS" => "PGS".to_owned(),
                "S_VOBSUB" => "VobSub".to_owned(),
                id => {
                    let id = id.strip_prefix("S_").unwrap_or(id);
                    printable(id.strip_prefix("TEXT/").unwrap_or(id))
                }
            },
            language: language(track),
        })
        .collect(),
    )
}

/// A name in a file, as far as it can be shown.
fn printable(name: &str) -> String {
    let shown = name.chars().filter(|c| c.is_ascii_graphic() || *c == ' ');
    let shown: String = shown.take(32).collect();
    if shown.trim().is_empty() {
        "?".to_owned()
    } else {
        shown.trim().to_owned()
    }
}

fn in_mp4(path: &Path) -> Option<Vec<UnusableSubtitle>> {
    let (_, file) = open_mp4(path)?;
    let usable: Vec<usize> = mp4_subtitle_tracks(&file)
        .into_iter()
        .map(|(index, _)| index)
        .collect();
    // (A track that others name as their chapters is none.)
    let references = file.tracks.iter().flat_map(|track| track.references.iter());
    let chapters: Vec<u32> = references
        .filter(|(kind, _)| kind.0 == *b"chap")
        .flat_map(|(_, ids)| ids.iter().copied())
        .collect();
    let left = file.tracks.iter().enumerate().filter(|(index, track)| {
        let is_subtitle = track.kind == isobmff::TrackKind::Subtitle || track.handler.0 == *b"clcp";
        is_subtitle
            && !usable.contains(index)
            && !chapters.contains(&track.id)
            && !track.samples.is_empty()
    });
    Some(
        left.map(|(_, track)| UnusableSubtitle {
            format: match track.entries.first().map(|entry| entry.format.0) {
                Some([b'w', b'v', b't', b't']) => "WebVTT".to_owned(),
                Some([b's', b't', b'p', b'p']) => "TTML".to_owned(),
                Some([b'c', b'6', b'0', b'8']) => "CEA-608".to_owned(),
                Some([b'c', b'7', b'0', b'8']) => "CEA-708".to_owned(),
                Some([b'm', b'p', b'4', b's']) => "VobSub".to_owned(),
                name => printable(&String::from_utf8_lossy(&name.unwrap_or_default())),
            },
            language: mp4_language(track),
        })
        .collect(),
    )
}

fn in_transport_stream(path: &Path) -> Option<Vec<UnusableSubtitle>> {
    let head = ts_streams::head_of(path)?;
    let (_, streams) = ts_streams::programme_map(&head)?;
    let named: Vec<(u16, UnusableSubtitle)> = streams
        .into_iter()
        .flat_map(|(kind, pid, info)| {
            let found = subtitles_of(kind, &info).into_iter();
            found.map(move |subtitle| (pid, subtitle))
        })
        .collect();
    if named.is_empty() {
        return Some(Vec::new());
    }
    let (source, file) = crate::ts_index::open(path)?;
    let is_there = |pid: u16, subtitle: &UnusableSubtitle| {
        let mut streams = file.streams.iter();
        let found =
            streams.position(|stream| matches!(stream.id, StreamId::Pid(found) if found == pid));
        found.is_some_and(|number| {
            let stream = file.streams.get(number);
            stream.is_some_and(|stream| !stream.units.is_empty())
                && (subtitle.format != ARIB || has_statement(&source, &file, number))
        })
    };
    let named = named.into_iter();
    Some(
        named
            .filter(|(pid, subtitle)| is_there(*pid, subtitle))
            .map(|(_, subtitle)| subtitle)
            .collect(),
    )
}

/// The subtitles a programme map table says are in a stream of the type `kind` with the descriptors `info`: one for each
/// language.
fn subtitles_of(kind: u8, mut info: &[u8]) -> Vec<UnusableSubtitle> {
    let of = |format: &str, language: Option<&[u8]>| UnusableSubtitle {
        format: format.to_owned(),
        language: language
            .map(|code| printable(&String::from_utf8_lossy(code)))
            .filter(|code| code != "und" && code != "?"),
    };
    match kind {
        PRIVATE_PES => {}
        BLURAY_PGS => return vec![of("PGS", None)],
        BLURAY_TEXT => return vec![of("TextST", None)],
        _ => return Vec::new(),
    }
    let mut found = Vec::new();
    while let Some((&[tag, length], rest)) = info.split_first_chunk::<2>() {
        let Some((body, behind)) = rest.split_at_checked(usize::from(length)) else {
            break;
        };
        info = behind;
        match tag {
            // Each entry: the language, what kind it is, two numbers of pages.
            DVB_SUBTITLES => {
                let (entries, _) = body.as_chunks::<8>();
                found.extend(
                    entries
                        .iter()
                        .map(|[a, b, c, ..]| of("DVB", Some(&[*a, *b, *c]))),
                );
            }
            // Each entry: the language, five bits of the page's type, and its number. (The other pages are no subtitles:
            // nearly every European programme has some.)
            TELETEXT => {
                let (entries, _) = body.as_chunks::<5>();
                let pages = entries
                    .iter()
                    .filter(|[_, _, _, kind, _]| SUBTITLE_PAGES.contains(&(kind >> 3)));
                found.extend(pages.map(|[a, b, c, ..]| of("teletext", Some(&[*a, *b, *c]))));
            }
            DATA_COMPONENT if body.starts_with(&CAPTIONS) => found.push(of(ARIB, None)),
            _ => {}
        }
    }
    found
}

/// Whether a packet of the stream `stream` of `file` has a caption to show.
fn has_statement(
    source: &impl craft_media::source::ByteSource,
    file: &mpegts::File,
    stream: usize,
) -> bool {
    let count = file
        .streams
        .get(stream)
        .map_or(0, |found| found.units.len());
    let mut units = NearUnits::new(source, file, stream);
    let mut tried = 0..count.min(MOST_CAPTIONS);
    tried.any(|unit| units.read(unit).is_ok_and(|data| is_statement(&data)))
}

/// Whether `data`, the payload of a caption packet, is a caption statement: synchronized data (0x80, 0xFF, and the length
/// of what else is in its header in the low 4 bits of a byte), whose data group's number is 1 to 8, or 0x20 more.
fn is_statement(data: &[u8]) -> bool {
    let Some((&[0x80, 0xFF, length], rest)) = data.split_first_chunk::<3>() else {
        return false;
    };
    let group = rest.get(usize::from(length & 0x0F)).map(|byte| byte >> 2);
    group.is_some_and(|group| matches!(group & !0x20, 1..=8))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use disccraft_test_support::TempDir;

    fn left(format: &str, language: Option<&str>) -> UnusableSubtitle {
        UnusableSubtitle {
            format: format.to_owned(),
            language: language.map(str::to_owned),
        }
    }

    /// A transport packet of `pid` with the start of a section or a PES packet.
    fn packet(pid: u16, payload: &[u8]) -> Vec<u8> {
        let [high, low] = pid.to_be_bytes();
        let mut packet = vec![0x47, 0x40 | high, low, 0x30];
        let stuffing = 188 - 5 - payload.len();
        packet.push(u8::try_from(stuffing).unwrap());
        if stuffing > 0 {
            packet.push(0);
            packet.resize(188 - payload.len(), 0xFF);
        }
        packet.extend_from_slice(payload);
        packet
    }

    /// A table section behind its pointer field, with its CRC (ISO/IEC 13818-1, annex A).
    fn section(id: u8, body: &[u8]) -> Vec<u8> {
        let length = u8::try_from(body.len() + 4).unwrap();
        let mut section = [&[id, 0xB0, length], body].concat();
        let mut crc = u32::MAX;
        for byte in &section {
            crc ^= u32::from(*byte) << 24;
            for _ in 0..8 {
                crc = crc << 1 ^ if crc >> 31 == 1 { 0x04C1_1DB7 } else { 0 };
            }
        }
        section.extend_from_slice(&crc.to_be_bytes());
        section.insert(0, 0);
        section
    }

    /// A packet of private stream 1 at second 1, with `data`.
    fn pes(data: &[u8]) -> Vec<u8> {
        let length = u8::try_from(data.len() + 8).unwrap();
        let header = [
            0, 0, 1, 0xBD, 0, length, 0x84, 0x80, 5, 0x21, 0, 5, 0xBF, 0x21,
        ];
        [&header[..], data].concat()
    }

    /// A Japanese recording (by the tables of ARIB STD-B10 and STD-B24): its caption stream, and what is in it.
    fn recording(dir: &TempDir, name: &str, caption: &[u8]) -> std::path::PathBuf {
        // (The teletext has a page of news and one of subtitles; the last stream has no packets.)
        let teletext = [
            &[0x56, 10][..],
            b"deu",
            &[1 << 3 | 1, 0],
            b"deu",
            &[5 << 3 | 1, 0x50],
        ];
        let streams: [(u8, u16, &[u8]); 4] = [
            (0x06, 0x130, &[0x52, 1, 0x30, 0xFD, 3, 0x00, 0x08, 0x3D]),
            (0x06, 0x140, b"\x59\x08fra\x10\0\x01\0\x01"),
            (0x06, 0x150, &teletext.concat()),
            (0x90, 0x160, &[]),
        ];
        let mut map = vec![0, 1, 0xC1, 0, 0, 0xE1, 0x30, 0xF0, 0];
        for (kind, pid, descriptors) in streams {
            let [high, low] = pid.to_be_bytes();
            let length = u8::try_from(descriptors.len()).unwrap();
            map.extend_from_slice(&[kind, 0xE0 | high, low, 0xF0, length]);
            map.extend_from_slice(descriptors);
        }
        // (A stream is known by a few more packets than these four: the null ones.)
        let nothing = [&[0x47, 0x1F, 0xFF, 0x10][..], &[0xFF; 184]].concat();
        let file = [
            packet(0, &section(0, &[0, 1, 0xC1, 0, 0, 0, 1, 0xE1, 0])),
            packet(0x100, &section(2, &map)),
            packet(0x130, &pes(caption)),
            packet(0x140, &pes(&[0x20, 0, 0x0F, 0x10, 0, 1, 0, 2, 0, 0, 0xFF])),
            packet(
                0x150,
                &pes(&[&[0x10, 0x03, 0x2C][..], &[0xFF; 44]].concat()),
            ),
            nothing.repeat(20),
        ];
        let path = dir.join(name);
        std::fs::write(&path, file.concat()).unwrap();
        path
    }

    /// M6.1041: the captions of a Japanese recording are named when there are any, the DVB subtitles and the subtitle pages of
    /// teletext of a European one when they have packets.
    #[test]
    fn captions_of_a_recording_are_named() {
        let dir = TempDir::new("unusable-ts").unwrap();
        let (dvb, page) = (left("DVB", Some("fra")), left("teletext", Some("deu")));
        // A data group behind a header of three bytes: management data (0), then the first language's statement (1).
        let management = [0x80, 0xFF, 0xF0, 0x00, 0, 0, 0, 2, 0x3F, 0, 0, 0];
        let statement = [0x80, 0xFF, 0xF0, 0x04, 0, 0, 0, 2, 0x3F, 0, 0, 0];
        let path = recording(&dir, "a.ts", &management);
        assert_eq!(unusable_subtitles(&path), [dvb.clone(), page.clone()]);
        let path = recording(&dir, "b.ts", &statement);
        assert_eq!(unusable_subtitles(&path), [left(ARIB, None), dvb, page]);
        assert!(!is_statement(&[]) && !is_statement(&statement[..3]));
    }

    /// M6.1041: the subtitle tracks of an MKV and an MP4 of formats that are not read are named, those that are read are
    /// not.
    #[test]
    fn tracks_of_unread_formats_are_named() {
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("skipped: no ffmpeg");
            return;
        };
        let dir = TempDir::new("unusable-tracks").unwrap();
        let text = "1\n00:00:00,100 --> 00:00:00,900\nText\n";
        std::fs::write(dir.join("a.srt"), text).unwrap();
        let video = "-f lavfi -i testsrc2=s=160x120:r=25:d=1 -i a.srt -i a.srt -map 0 -map 1 -map 2 -c:v mpeg4";
        let languages = "-metadata:s:s:0 language=fra -metadata:s:s:1 language=deu";
        // (The name of the first one's format is written over: ffmpeg writes none of these itself.)
        for (file, codec, own, other, name) in [
            ("a.mkv", "srt", "S_TEXT/UTF8", "S_DVBSUB\0\0\0", "DVB"),
            ("b.mkv", "srt", "S_TEXT/UTF8", "S_TEXT/USF\0", "USF"),
            ("a.mp4", "mov_text", "tx3g", "wvtt", "WebVTT"),
            ("b.mp4", "mov_text", "tx3g", "stpp", "TTML"),
        ] {
            let coding = format!("-v error -nostdin -y {video} -c:s {codec} {languages} {file}");
            let done = std::process::Command::new(&ffmpeg)
                .args(coding.split(' '))
                .current_dir(dir.path())
                .status()
                .unwrap();
            assert!(done.success(), "{file}");
            let path = dir.join(file);
            assert_eq!(unusable_subtitles(&path), [], "{file}");
            let mut bytes = std::fs::read(&path).unwrap();
            let at = bytes
                .windows(own.len())
                .position(|window| window == own.as_bytes())
                .unwrap();
            bytes.splice(at..at + own.len(), other.bytes());
            let path = dir.join(format!("other-{file}"));
            std::fs::write(&path, bytes).unwrap();
            assert_eq!(
                unusable_subtitles(&path),
                [left(name, Some("fra"))],
                "{file}"
            );
            assert_eq!(crate::embedded_subtitles(&path).len(), 1, "{file}");
        }
    }
}
