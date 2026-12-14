//! Files of sound alone in a container made for video (M6.1044): what video sites give for "sound only" (`.webm`, `.mp4`),
//! voice recorders and telephones (`.3gp`, `.mov`), screen recorders with the picture left out (`.mkv`), and radio
//! recorded by a television set (`.ts`). Neither their names nor their first bytes say that they have no picture: their
//! lists of tracks do.

use std::path::Path;
use std::sync::Arc;

use craft_media::ReadSeekSource;
use craft_media::isobmff;
use craft_media::matroska::{Demuxer, OpenOptions, TrackKind};
use filmcraft_media::reader::{FileReader, SharedReader};

/// Whether the file at `path` is in a container made for video (Matroska, WebM, MP4, QuickTime, 3GP, AVI, FLV, an
/// MPEG transport stream) and has sound and no video: no disc title can be made of it, and its sound is as good as any sound
/// file's. `false` for every other file (a sound file's own formats too), and for one that cannot be read. Only its
/// headers are read. (A cover picture is not a video: these containers hold it beside their tracks.)
#[must_use]
pub fn holds_sound_alone(path: &Path) -> bool {
    let mut head = [0u8; 12];
    let is_read = std::fs::File::open(path)
        .and_then(|mut file| std::io::Read::read_exact(&mut file, &mut head))
        .is_ok();
    if !is_read {
        return false;
    }
    let found = if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        matroska(path)
    } else if matches!(
        head.get(4..8),
        Some(b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip")
    ) {
        mp4(path)
    } else if head.starts_with(b"RIFF") && head.ends_with(b"AVI ") {
        avi(path)
    } else if head.starts_with(crate::flv::SIGNATURE) {
        crate::flv::has(path).map(|(sound, video)| Tracks { sound, video })
    } else {
        crate::ts_stream_types(path).map(|types| Tracks {
            sound: types.iter().any(|kind| is_sound(*kind)),
            video: types.iter().any(|kind| is_video(*kind)),
        })
    };
    found.is_some_and(|tracks| tracks.sound && !tracks.video)
}

/// What a file has.
struct Tracks {
    sound: bool,
    video: bool,
}

impl Tracks {
    /// Of tracks of these kinds: `Some(true)` is sound, `Some(false)` video, `None` something else.
    fn of(kinds: impl Iterator<Item = Option<bool>>) -> Self {
        let mut tracks = Self {
            sound: false,
            video: false,
        };
        for is_sound in kinds.flatten() {
            tracks.sound |= is_sound;
            tracks.video |= !is_sound;
        }
        tracks
    }
}

fn matroska(path: &Path) -> Option<Tracks> {
    let source = ReadSeekSource::new(std::fs::File::open(path).ok()?).ok()?;
    let options = OpenOptions {
        index: false,
        verify_crc: false,
        index_limit: None,
    };
    let demuxer = Demuxer::with_options(source, options).ok()?;
    Some(Tracks::of(demuxer.tracks().iter().map(
        |track| match track.kind {
            TrackKind::Audio => Some(true),
            TrackKind::Video => Some(false),
            _ => None,
        },
    )))
}

fn mp4(path: &Path) -> Option<Tracks> {
    let source = ReadSeekSource::new(std::fs::File::open(path).ok()?).ok()?;
    let file = isobmff::open(&source).ok()?;
    Some(Tracks::of(file.tracks.iter().map(
        |track| match track.kind {
            isobmff::TrackKind::Audio => Some(true),
            isobmff::TrackKind::Video => Some(false),
            _ => None,
        },
    )))
}

fn avi(path: &Path) -> Option<Tracks> {
    let reader: SharedReader = Arc::new(FileReader::open(path).ok()?);
    let avi = crate::avi::read_avi(&reader)?;
    // (`iavs`: DV, its sound and its picture in one stream.)
    Some(Tracks::of(avi.streams.iter().map(
        |stream| match &stream.kind {
            b"auds" => Some(true),
            b"vids" | b"iavs" => Some(false),
            _ => None,
        },
    )))
}

/// Whether a transport stream's stream type is a sound's (ISO/IEC 13818-1, table 2-34; Blu-ray's and ATSC's own from
/// 0x80 on). DVB's Dolby Digital is private data (0x06), as its teletext and subtitles are: that says nothing.
fn is_sound(kind: u8) -> bool {
    matches!(
        kind,
        0x03 | 0x04 | 0x0F | 0x11 | 0x1C | 0x80..=0x87 | 0xA1 | 0xA2
    )
}

/// Whether a transport stream's stream type is a video's (the same table).
fn is_video(kind: u8) -> bool {
    matches!(
        kind,
        0x01 | 0x02 | 0x10 | 0x1B | 0x1E..=0x21 | 0x24 | 0x25 | 0x33 | 0x42 | 0xD1 | 0xEA
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use std::process::Command;

    /// M6.1044: a file of sound alone is told from a video in each container that holds either.
    #[test]
    fn sound_alone_is_told_from_a_video() {
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("skipped: no ffmpeg");
            return;
        };
        let dir = disccraft_test_support::TempDir::new("sound-alone").unwrap();
        let made = |name: &str, codec: &str, video: Option<&str>| {
            let file = dir.join(name);
            let mut command = Command::new(&ffmpeg);
            command.args(["-v", "error", "-nostdin", "-y"]);
            command.args(["-f", "lavfi", "-i", "sine=440:r=48000:d=1"]);
            if let Some(video) = video {
                command.args(["-f", "lavfi", "-i", "testsrc2=s=320x240:r=25:d=1"]);
                command.args(["-map", "1:v", "-c:v", video, "-map", "0:a"]);
            }
            let made = command.args(["-c:a", codec]).arg(&file).status().unwrap();
            assert!(made.success(), "{name}");
            file
        };
        for (container, codec) in [
            ("mkv", "aac"),
            ("webm", "libopus"),
            ("mp4", "aac"),
            ("mov", "pcm_s16le"),
            ("3gp", "aac"),
            ("avi", "pcm_s16le"),
            ("ts", "mp2"),
        ] {
            let sound = made(&format!("sound.{container}"), codec, None);
            assert!(holds_sound_alone(&sound), "sound.{container}");
            // (WebM takes no MPEG video.)
            if container != "webm" {
                let video = made(&format!("video.{container}"), codec, Some("mpeg4"));
                assert!(!holds_sound_alone(&video), "video.{container}");
            }
        }
        for (name, codec) in [("sound.wav", "pcm_s16le"), ("sound.mp2", "mp2")] {
            assert!(!holds_sound_alone(&made(name, codec, None)), "{name}");
        }
        assert!(!holds_sound_alone(&dir.join("gone.mp4")));
    }
}
