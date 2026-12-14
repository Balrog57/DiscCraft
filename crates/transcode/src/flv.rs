//! M6.1074: Flash Video (`.flv`), as recorders wrote it for years and old downloads have it: H.264 with AAC or MP3. The
//! container is read here and shown to the media reader as an MP4 file ([`crate::flv_mp4`]), whose samples stay where they
//! are in the FLV.
//!
//! From "Adobe Flash Video File Format Specification", version 10.1 (August 2010), Annex E (its text may be copied for
//! noncommercial purposes; nothing of it is copied here, and it asks nothing of programs that read the format), and for
//! what is not read, "Enhanced RTMP" v2 (Veovera Software Organization, Apache License 2.0), which names the codings since.
//!
//! Not read: the older videos (Sorenson H.263, Screen video, On2 VP6) and HEVC, VP9 and AV1; a file of them is refused by
//! name. Of the sounds, Nellymoser, Speex, ADPCM, G.711 and plain samples: the video plays without them, and they are
//! named.
//!
//! The file may stop anywhere (a recording that was cut off): what is whole is played. Every size comes from the file and
//! is held against its length.

use std::path::Path;
use std::sync::Arc;

use craft_media::isobmff::parse_asc;
use filmcraft_media::reader::{FileReader, SharedReader};

use crate::Answers;
use crate::avi::read;
use crate::flv_mp4::{Sample, Track};
use crate::h264_sps;

/// What starts a file.
pub(crate) const SIGNATURE: &[u8; 3] = b"FLV";
/// The bytes of a tag's header, and of what stands behind each tag.
const TAG_HEAD: usize = 11;
const TAG_FOOT: u64 = 4;
/// What of a tag's contents says what they are.
const ABOUT: usize = 5;
/// The bytes read at a time to go from tag to tag.
const READ: usize = 4096;
/// How far into a file is looked for a first picture.
const LOOKED: u64 = 8 << 20;
/// The most samples of a stream: more than a day at 60 a second.
const MOST_SAMPLES: usize = 6_000_000;
/// The largest parameter sets taken.
const MOST_CONFIG: u64 = 1 << 16;

/// The coding of a file's sound that is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Sound {
    /// Its AudioSpecificConfig.
    Aac(Vec<u8>),
    Mp3,
}

/// What a file has.
#[derive(Debug, Default)]
struct Flv {
    /// The AVCDecoderConfigurationRecord.
    avcc: Vec<u8>,
    pictures: Vec<Sample>,
    sound: Option<Sound>,
    sounds: Vec<Sample>,
    /// The video and the sound that are there and not read.
    other_video: Option<&'static str>,
    other_sound: Option<&'static str>,
}

/// Goes through a file reading a little at a time.
struct Walk<'a> {
    reader: &'a SharedReader,
    held: Vec<u8>,
    at: u64,
}

impl Walk<'_> {
    /// The `length` bytes (at most [`READ`]) at `at`; fewer at the end of the file.
    fn bytes(&mut self, at: u64, length: usize) -> &[u8] {
        let is_held = at
            .checked_sub(self.at)
            .and_then(|from| usize::try_from(from).ok())
            .and_then(|from| from.checked_add(length))
            .is_some_and(|end| end <= self.held.len());
        if !is_held {
            let left = self.reader.len().saturating_sub(at).min(READ as u64);
            let left = usize::try_from(left).unwrap_or(0);
            self.held = read(self.reader, at, left).unwrap_or_default();
            self.at = at;
        }
        let from = usize::try_from(at.saturating_sub(self.at)).unwrap_or(usize::MAX);
        let held = self.held.get(from..).unwrap_or_default();
        held.get(..length).unwrap_or(held)
    }
}

/// The contents of a tag: where they are, how many bytes, the first few of them, and when they are heard or decoded
/// (milliseconds).
struct Tag<'a> {
    reader: &'a SharedReader,
    body: u64,
    size: u64,
    about: &'a [u8],
    time: i64,
}

impl Tag<'_> {
    /// All of it but the first `skipped` bytes, when it is a decoder's configuration.
    fn config(&self, skipped: u64) -> Option<Vec<u8>> {
        let length = self.size.checked_sub(skipped);
        let length = length.filter(|length| *length <= MOST_CONFIG)?;
        let at = self.body.checked_add(skipped)?;
        read(self.reader, at, usize::try_from(length).ok()?)
    }

    /// It as a sample behind its first `skipped` bytes, shown `later` than it is decoded.
    fn sample(&self, skipped: u64, later: i64, is_key: bool) -> Option<Sample> {
        let size = self.size.checked_sub(skipped).filter(|size| *size > 0)?;
        Some(Sample {
            place: self.body.checked_add(skipped)?,
            size: u32::try_from(size).ok()?,
            decoded: self.time,
            shown: self.time.checked_add(later)?,
            is_key,
        })
    }
}

/// Gives `take` each tag of the file `reader` with its kind (8: sound, 9: video) until it says `false` or no whole one
/// follows; `None` when the file is not FLV.
fn each_tag(reader: &SharedReader, take: &mut dyn FnMut(u8, &Tag<'_>) -> bool) -> Option<()> {
    let mut walk = Walk {
        reader,
        held: Vec::new(),
        at: 0,
    };
    // The signature, the version, what there is, and how long this header is.
    let &[f, l, v, _, _, a, b, c, d] = walk.bytes(0, 9).first_chunk::<9>()?;
    if [f, l, v] != *SIGNATURE {
        return None;
    }
    let first = u64::from(u32::from_be_bytes([a, b, c, d]).max(9));
    let mut at = first.checked_add(TAG_FOOT)?;
    loop {
        let bytes = walk.bytes(at, TAG_HEAD + ABOUT);
        let Some((head, about)) = bytes.split_first_chunk::<TAG_HEAD>() else {
            break;
        };
        // (Behind the time there is a stream number, always 0.)
        let &[kind, s0, s1, s2, t0, t1, t2, high, ..] = head;
        let size = u64::from(u32::from_be_bytes([0, s0, s1, s2]));
        let body = at.checked_add(TAG_HEAD as u64)?;
        let end = body.checked_add(size)?;
        // (The two bits in front are 0: anything else is no tag, as behind a recording that was cut off.)
        if end > reader.len() || kind & 0xC0 != 0 || !matches!(kind & 0x1F, 8 | 9 | 18) {
            break;
        }
        let about = about.get(..about.len().min(usize::try_from(size).ok()?));
        let tag = Tag {
            reader,
            body,
            size,
            // (An encrypted one says nothing.)
            about: about.filter(|_| kind & 0x20 == 0).unwrap_or_default(),
            time: i64::from(i32::from_be_bytes([high, t0, t1, t2])),
        };
        if !take(kind & 0x1F, &tag) {
            break;
        }
        at = end.checked_add(TAG_FOOT)?;
    }
    Some(())
}

/// What the file `reader` has; `None` when it is not FLV.
fn contents(reader: &SharedReader) -> Option<Flv> {
    let mut flv = Flv::default();
    each_tag(reader, &mut |kind, tag| {
        let goes_on = match kind {
            8 => flv.take_sound(tag),
            9 => flv.take_video(tag),
            _ => true,
        };
        goes_on && flv.pictures.len().max(flv.sounds.len()) < MOST_SAMPLES
    })?;
    Some(flv)
}

/// Whether the FLV file at `path` has sound, and whether it has video, whatever they are: by its first tags, as what its
/// header says of it is often wrong. `None` for any other file.
pub(crate) fn has(path: &Path) -> Option<(bool, bool)> {
    let reader: SharedReader = Arc::new(FileReader::open(path).ok()?);
    let (mut sound, mut video) = (false, false);
    each_tag(&reader, &mut |kind, tag| {
        sound |= kind == 8;
        video |= kind == 9;
        tag.body < LOOKED && !(sound && video)
    })?;
    Some((sound, video))
}

impl Flv {
    /// Takes the sound `tag`. `false`: another recording starts here, which is not played on.
    fn take_sound(&mut self, tag: &Tag<'_>) -> bool {
        let Some(format) = tag.about.first().map(|first| first >> 4) else {
            return true;
        };
        let skipped = match (format, &self.sound) {
            // AAC: its configuration, or a frame of it.
            (10, sound) => match (tag.about.get(1), sound) {
                (Some(0), None) => {
                    let config = tag.config(2).filter(|config| parse_asc(config).is_some());
                    self.sound = config.map(Sound::Aac);
                    return true;
                }
                (Some(0), Some(Sound::Aac(known))) => return tag.config(2).as_ref() == Some(known),
                (Some(1), Some(Sound::Aac(_))) => 2,
                _ => return true,
            },
            (2 | 14, None | Some(Sound::Mp3)) => {
                self.sound = Some(Sound::Mp3);
                1
            }
            _ => {
                let name = match format {
                    0 | 3 => "PCM",
                    1 => "ADPCM",
                    4..=6 => "Nellymoser",
                    7 | 8 => "G.711",
                    11 => "Speex",
                    _ => "FLV",
                };
                let _ = self.other_sound.get_or_insert(name);
                return true;
            }
        };
        self.sounds.extend(tag.sample(skipped, 0, true));
        true
    }

    /// Takes the video `tag`. `false` as for [`take_sound`](Self::take_sound).
    fn take_video(&mut self, tag: &Tag<'_>) -> bool {
        let Some(first) = tag.about.first().copied() else {
            return true;
        };
        let other = match first & 0x0F {
            // (The first bit: the codings since 2023, each named by four letters.)
            _ if first & 0x80 != 0 => Some(match tag.about.get(1..5) {
                Some(b"hvc1") => "HEVC",
                Some(b"av01") => "AV1",
                Some(b"vp09") => "VP9",
                _ => "FLV",
            }),
            7 => None,
            2 => Some("Sorenson H.263"),
            3 | 6 => Some("Screen video"),
            4 | 5 => Some("On2 VP6"),
            _ => Some("FLV"),
        };
        if let Some(other) = other {
            let _ = self.other_video.get_or_insert(other);
            return true;
        }
        // What kind of picture it is (5: none), what the tag is, and how much later than decoded it is shown.
        let (kind, &[_, packet, c0, c1, c2]) = (first >> 4, {
            let Some(about) = tag.about.first_chunk::<ABOUT>() else {
                return true;
            };
            about
        });
        match packet {
            0 if self.avcc.is_empty() => self.avcc = tag.config(5).unwrap_or_default(),
            0 => return tag.config(5).as_ref() == Some(&self.avcc),
            1 if (1..=4).contains(&kind) && !self.avcc.is_empty() => {
                // (A signed number of 24 bits.)
                let later = i64::from(i32::from_be_bytes([c0, c1, c2, 0]) >> 8);
                self.pictures.extend(tag.sample(5, later, kind == 1));
            }
            _ => {}
        }
        true
    }

    /// Its pictures from the first one that stands alone on, as a track.
    fn video(&self) -> Option<Track> {
        let first = self.pictures.iter().position(|sample| sample.is_key)?;
        // The first sequence parameter set (14496-15 5.2.4.1.1).
        let count = *self.avcc.get(5)? & 0x1F;
        let length = u16::from_be_bytes(*self.avcc.get(6..)?.first_chunk()?);
        let sps = self.avcc.get(8..)?.get(..usize::from(length))?;
        let sps = (count > 0).then(|| h264_sps::parse(sps.get(1..)?))??;
        let samples = self.pictures.get(first..)?.to_vec();
        Track::of_video(samples, &self.avcc, (sps.width, sps.height))
    }

    /// Its sound.
    fn sound(&self, reader: &SharedReader) -> Option<Track> {
        match self.sound.as_ref()? {
            Sound::Aac(config) => {
                let (_, rate, channels) = parse_asc(config)?;
                let form = (1024, rate, channels);
                Track::of_sound(self.sounds.clone(), form, self.sound.as_ref()?)
            }
            Sound::Mp3 => {
                let (form, frames) = mp3_frames(&self.sounds, reader)?;
                Track::of_sound(frames, form, &Sound::Mp3)
            }
        }
    }
}

/// The frames of MP3 in `sounds`, each of which may have several, and what they have in common: the samples of one, the
/// rate and the channels. (One that goes on in the next tag, or is something else, is left out.)
fn mp3_frames(sounds: &[Sample], reader: &SharedReader) -> Option<((u32, u32, u8), Vec<Sample>)> {
    let mut form = None;
    let mut frames = Vec::with_capacity(sounds.len());
    for sound in sounds {
        let (mut from, mut time) = (0_u32, sound.decoded);
        while let Some(left) = sound.size.checked_sub(from).filter(|left| *left >= 4) {
            let place = sound.place.saturating_add(u64::from(from));
            let head = read(reader, place, 4)?;
            let Some(header) = craft_audio::mpa::parse_header(&head).ok() else {
                break;
            };
            let size = u32::try_from(header.frame_bytes).unwrap_or(0);
            let samples = u32::try_from(header.samples()).ok()?;
            let is_mono = crate::raw_mpa::header(&head).is_some_and(|header| header.mono);
            let own = (samples, header.sample_rate, if is_mono { 1 } else { 2 });
            if !(4..=left).contains(&size) || *form.get_or_insert(own) != own {
                break;
            }
            frames.push(Sample {
                place,
                size,
                decoded: time,
                shown: time,
                is_key: true,
            });
            from = from.saturating_add(size);
            time = time.saturating_add(i64::from(samples) * 1000 / i64::from(own.1.max(1)));
        }
    }
    Some((form?, frames))
}

/// What the file at `path` has that is not read: the name of its video's coding and that of its sound's. `None` for a file
/// that is not FLV.
fn unread(path: &Path) -> Option<(Option<&'static str>, Option<&'static str>)> {
    type Unread = Option<(Option<&'static str>, Option<&'static str>)>;
    static KNOWN: Answers<(), Unread> = Answers::new();
    let look = || {
        let reader: SharedReader = Arc::new(FileReader::open(path).ok()?);
        if read(&reader, 0, SIGNATURE.len()).is_none_or(|head| head != SIGNATURE) {
            return Some(None);
        }
        let flv = contents(&reader)?;
        let sound = flv.other_sound.filter(|_| flv.sounds.is_empty());
        Some(Some((flv.other_video, sound)))
    };
    KNOWN.of(path, (), look).flatten()
}

/// The sound of the FLV file at `path` that its video plays without. `None` for any other file.
pub(crate) fn unread_sound(path: &Path) -> Option<&'static str> {
    unread(path)?.1
}

/// The FLV file `reader` as an MP4 file.
///
/// # Errors
///
/// What it has when that is not read.
pub(crate) fn as_mp4(reader: &SharedReader) -> Result<SharedReader, String> {
    let flv = contents(reader).ok_or("the FLV file is damaged")?;
    let video = flv.video();
    if let (None, Some(other)) = (&video, flv.other_video) {
        return Err(format!(
            "its video is {other}; of FLV files, DiscCraft reads those of H.264"
        ));
    }
    let mut sound = flv.sound(reader);
    if let (Some(video), Some(sound)) = (&video, &mut sound) {
        sound.beside(video.starts());
    }
    let tracks: Vec<Track> = video.into_iter().chain(sound).collect();
    if tracks.is_empty() {
        return Err("the FLV file has no video and no sound that DiscCraft reads".to_owned());
    }
    Ok(crate::flv_mp4::file(&tracks, reader))
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use super::*;
    use crate::source::Source;
    use disccraft_test_support::TempDir;
    use filmcraft_frame::{PixelData, VideoFrame};
    use filmcraft_media::reader::MemReader;
    use std::path::PathBuf;
    use std::process::Command;

    /// Two seconds of pictures (each with its number) and of sound (a tone in the second half), coded as `coding` says,
    /// in the file `name`; `None` without ffmpeg.
    fn made(dir: &TempDir, name: &str, rate: &str, coding: &str) -> Option<PathBuf> {
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("skipped: no ffmpeg");
            return None;
        };
        let path = dir.join(name);
        let pictures = format!("testsrc2=s=320x240:r={rate}:d=2");
        let sound = "aevalsrc='0.5*sin(2*PI*1000*t)*gte(t,1)':s=44100:d=2";
        let made = Command::new(ffmpeg)
            .args([
                "-v", "error", "-nostdin", "-y", "-f", "lavfi", "-i", &pictures,
            ])
            .args(["-f", "lavfi", "-i", sound])
            .args(coding.split(' '))
            .arg(&path)
            .status()
            .unwrap();
        assert!(made.success(), "{name}");
        Some(path)
    }

    /// `path` as another kind of file, its streams as they are.
    fn copied(dir: &TempDir, path: &Path, name: &str) -> PathBuf {
        let copy = dir.join(name);
        let made = Command::new(disccraft_test_support::ffmpeg().unwrap())
            .args(["-v", "error", "-nostdin", "-y", "-i"])
            .arg(path)
            .args(["-c", "copy"])
            .arg(&copy)
            .status()
            .unwrap();
        assert!(made.success(), "{name}");
        copy
    }

    /// The samples of a picture.
    fn planes(picture: &VideoFrame) -> Vec<Vec<u8>> {
        let PixelData::Yuv8 { planes, .. } = &picture.data else {
            panic!("{:?}", picture.pts);
        };
        planes.iter().map(|plane| plane.to_vec()).collect()
    }

    /// When the tone starts (seconds from the first picture).
    fn tone(source: &Source) -> f64 {
        let sound = source.audio(0, 96_000, 48_000).unwrap();
        let loud = sound.channels[0].iter().position(|value| value.abs() > 0.1);
        loud.unwrap() as f64 / 48_000.0
    }

    /// M6.1074: an FLV of H.264 (with pictures out of order) and AAC or MP3 is what the MP4 of the same streams is: the
    /// same frame rate though its times are whole milliseconds, the same pictures, and the sound where it belongs.
    #[test]
    fn flash_video_is_read_as_its_mp4() {
        let dir = TempDir::new("flv").unwrap();
        for (rate, sound) in [
            ("30", "aac"),
            ("24000/1001", "libmp3lame"),
            ("60000/1001", "aac"),
        ] {
            let coding = format!(
                "-c:v libx264 -preset veryfast -bf 2 -g 15 -pix_fmt yuv420p -c:a {sound} -b:a 128k"
            );
            let Some(mp4) = made(&dir, "x.mp4", rate, &coding) else {
                return;
            };
            let flv = copied(&dir, &mp4, &format!("{sound}{}.flv", rate.len()));
            let (one, other) = (Source::open(&mp4).unwrap(), Source::open(&flv).unwrap());
            let video = one.info().video.clone().unwrap();
            let own = other.info().video.clone().unwrap();
            assert_eq!((own.width, own.height), (320, 240));
            assert_eq!(own.frame_rate, video.frame_rate, "{rate}");
            let length = one.info().duration.0 - other.info().duration.0;
            assert!(
                length.abs() < crate::TICKS_PER_SECOND / 20,
                "{rate}: {length}"
            );
            // Its pictures are counted in frames, not in the milliseconds of the FLV (the `mdhd` of the first track).
            let reader: SharedReader = Arc::new(FileReader::open(&flv).unwrap());
            let head = read(&as_mp4(&reader).unwrap(), 0, 1000).unwrap();
            let at = head.windows(4).position(|name| name == b"mdhd").unwrap();
            let clock = u32::from_be_bytes(*head[at + 24..].first_chunk().unwrap());
            assert_eq!(Some(clock.to_string().as_str()), rate.split('/').next());
            // (What the coder put in front of the sound is not heard: the pictures start with the file.)
            for number in [0, 1, 2, 17, 31, 47] {
                let time = video.frame_rate.tick_of(number);
                let (x, y) = (one.video_frame(time), other.video_frame(time));
                let (x, y) = (planes(&x.unwrap()), planes(&y.unwrap()));
                assert!(x == y, "{rate}: {number}");
            }
            let (one, other) = (tone(&one), tone(&other));
            assert!((one - 1.0).abs() < 0.03, "{rate}: {one}");
            assert!((other - one).abs() < 0.003, "{rate}: {other}, not {one}");
            assert_eq!(crate::unlisted_sound(&flv), None);
        }
    }

    /// M6.1074: what is in an FLV and is not read is named: the video when it is refused, the sound when the video plays
    /// without it.
    #[test]
    fn what_is_not_read_of_flash_video_is_named() {
        let dir = TempDir::new("flv-other").unwrap();
        let h264 = "-c:v libx264 -preset veryfast -pix_fmt yuv420p";
        let Some(old) = made(&dir, "old.flv", "25", "-c:v flv -c:a libmp3lame") else {
            return;
        };
        let refused = Source::open(&old).err().unwrap().to_string();
        assert!(refused.contains("its video is Sorenson H.263"), "{refused}");
        let path = made(&dir, "hevc.flv", "25", "-c:v libx265 -c:a aac").unwrap();
        let refused = Source::open(&path).err().unwrap().to_string();
        assert!(refused.contains("its video is HEVC"), "{refused}");

        let coding = format!("{h264} -ar 22050 -ac 1 -c:a nellymoser");
        let path = made(&dir, "silent.flv", "25", &coding).unwrap();
        let source = Source::open(&path).unwrap();
        assert!(source.info().has_video());
        assert!(!source.has_audio());
        assert_eq!(crate::unlisted_sound(&path), Some("Nellymoser"));
    }

    /// M6.1074: an FLV of sound alone (radio, "audio only" downloads) is a sound file.
    #[test]
    fn flash_video_without_a_picture_is_a_sound_file() {
        let dir = TempDir::new("flv-sound").unwrap();
        let Some(path) = made(&dir, "alone.flv", "25", "-vn -c:a aac") else {
            return;
        };
        assert_eq!(has(&path), Some((true, false)));
        assert!(crate::holds_sound_alone(&path));
        let sound = Source::open_audio(&path).unwrap();
        assert!((tone(&sound) - 1.0).abs() < 0.06);
        let coding = "-c:v libx264 -preset veryfast -pix_fmt yuv420p -c:a aac";
        let film = made(&dir, "film.flv", "25", coding).unwrap();
        assert!(!crate::holds_sound_alone(&film));
        assert_eq!(has(&dir.join("none.flv")), None);
    }

    /// M6.1074: a recording that was cut off plays up to there, and whatever the bytes of a file say, it is read or refused.
    #[test]
    fn damaged_flash_video_does_no_harm() {
        let dir = TempDir::new("flv-cut").unwrap();
        let coding = "-c:v libx264 -preset veryfast -g 10 -pix_fmt yuv420p -c:a aac";
        let Some(path) = made(&dir, "whole.flv", "25", coding) else {
            return;
        };
        let whole = std::fs::read(&path).unwrap();
        let half = dir.join("half.flv");
        std::fs::write(&half, &whole[..whole.len() / 2]).unwrap();
        let source = Source::open(&half).unwrap();
        let seconds = source.info().duration.0 as f64 / crate::TICKS_PER_SECOND as f64;
        assert!((0.6..1.8).contains(&seconds), "{seconds}");

        let read_of = |bytes: Vec<u8>| {
            let reader: SharedReader = Arc::new(MemReader(bytes.into()));
            as_mp4(&reader)
        };
        for length in (0..whole.len()).step_by(97) {
            let _ = read_of(whole[..length].to_vec());
        }
        // Each byte of the heads of the first tags as high as it goes, and as low.
        for at in 0..1500.min(whole.len()) {
            for value in [0xFF, 0x80, 0x00] {
                let mut bytes = whole.clone();
                bytes[at] = value;
                let _ = read_of(bytes);
            }
        }
        // A tag that says it is longer than the file, one of no length, and nothing but a header.
        let head = [b'F', b'L', b'V', 1, 5, 0, 0, 0, 9, 0, 0, 0, 0];
        for tag in [
            &[9, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0, 0, 0, 0][..],
            &[8; 11],
            &[9, 0, 0, 0],
            &[],
        ] {
            assert!(read_of([&head[..], tag].concat()).is_err());
        }
    }
}
