//! M6.1075: the mono tracks of a QuickTime file, two by two. Cameras and editing programs often write each channel of their
//! sound as a track of its own: the first is the left one of a stereo pair, the second the right one, and so on. Each was a
//! sound of its own, so that a disc's audio track had one side only. The first of a pair is read as both of them in stereo
//! (as the first pair of an MXF file is); the second one stays what it was, so that the streams of projects made before
//! keep their numbers, and new timelines pass over it.
//!
//! Only plain samples count, and only where all of the file's sound is mono tracks of them and the two of a pair are alike
//! (in their rate, length, start and language): programs that record several sources into one file compress them.

use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use craft_media::ReadSeekSource;
use craft_media::isobmff::{self, CodecConfig, Track, TrackKind};
use filmcraft_frame::{AudioBuffer, VideoFrame};
use filmcraft_media::{FrameRequest, MediaError, MediaInfo, MediaSource};

use crate::dts::Container;
use crate::file_start::{mp4_ns, track_start};

/// How far apart (nanoseconds) the two of a pair may end: a tenth of a second.
const APART: u64 = 100_000_000;

/// The sound streams of the file at `path` that are the first of two mono tracks that belong together. The answer is
/// remembered.
pub(crate) fn pairs(path: &Path) -> Vec<usize> {
    const FACT: &str = "mono pairs";
    if Container::of(path) != Some(Container::Mp4) {
        return Vec::new();
    }
    if let Some(told) = crate::media_cache::fact(FACT, path) {
        return told.split(',').filter_map(|n| n.parse().ok()).collect();
    }
    let Some(found) = look(path) else {
        return Vec::new();
    };
    let told: Vec<String> = found.iter().map(usize::to_string).collect();
    crate::media_cache::remember(FACT, path, &told.join(","));
    found
}

/// Whether the sound stream `stream` of the file at `path` is the second of two mono tracks that belong together: the one
/// before it has its sound too.
#[must_use]
pub fn is_second_of_pair(path: &Path, stream: usize) -> bool {
    let first = stream.checked_sub(1);
    first.is_some_and(|first| pairs(path).contains(&first))
}

/// Whether the file at `path` has such tracks: of the sound that was made of it before, one side was missing.
#[must_use]
pub fn has_mono_pairs(path: &Path) -> bool {
    !pairs(path).is_empty()
}

/// [`pairs`], from the file. `None` when it cannot be read.
fn look(path: &Path) -> Option<Vec<usize>> {
    let source = ReadSeekSource::new(File::open(path).ok()?).ok()?;
    let file = isobmff::open(&source).ok()?;
    let sounds = file.tracks.iter();
    let sounds = sounds.filter(|track| track.kind == TrackKind::Audio);
    let sounds: Vec<&Track> = sounds.collect();
    let is_mono = |track: &&Track| {
        let mut entries = track.entries.iter();
        let is_one = |entry: &isobmff::SampleEntry| match &entry.codec {
            CodecConfig::Pcm(pcm) => pcm.channels == 1,
            _ => false,
        };
        !track.entries.is_empty() && entries.all(is_one)
    };
    if !file.is_quicktime || !sounds.iter().all(is_mono) {
        return Some(Vec::new());
    }
    let pairs = (0..).step_by(2).zip(sounds.as_chunks::<2>().0);
    let alike = pairs.filter(|(_, [left, right])| about(left).is_some() && are_alike(left, right));
    Some(alike.map(|(first, _)| first).collect())
}

/// The rate of a track of samples, when it starts, and how long it is (nanoseconds).
fn about(track: &Track) -> Option<(u32, i64, u64)> {
    let rate = track.entries.first()?.audio.as_ref()?.sample_rate;
    let start = mp4_ns(track_start(track)?, track.timescale)?;
    let length = mp4_ns(i64::try_from(track.duration).ok()?, track.timescale)?;
    Some((rate.round() as u32, start, u64::try_from(length).ok()?))
}

/// Whether two tracks are the two sides of one sound, by what the file says.
fn are_alike(left: &Track, right: &Track) -> bool {
    let (Some((rate, start, length)), Some(other)) = (about(left), about(right)) else {
        return false;
    };
    rate == other.0
        && start.abs_diff(other.1) < APART / 10
        && length.abs_diff(other.2) < APART
        && left.language == right.language
}

/// `media`, the file at `path` as the media reader reads it, with the first of each pair of mono tracks in stereo; `media`
/// itself when there is none.
pub(crate) fn joined(path: &Path, media: Arc<dyn MediaSource>) -> Arc<dyn MediaSource> {
    let mut info = media.info().clone();
    let streams = &mut info.audio_streams;
    if streams.len() < 2 || streams.iter().any(|stream| stream.channels != 1) {
        return media;
    }
    let mut pairs = pairs(path);
    pairs.retain(|first| first.saturating_add(1) < streams.len());
    if pairs.is_empty() {
        return media;
    }
    for first in &pairs {
        if let Some(stream) = streams.get_mut(*first) {
            stream.channels = 2;
        }
    }
    Arc::new(Joined { media, info, pairs })
}

/// A media source with pairs of mono streams.
struct Joined {
    media: Arc<dyn MediaSource>,
    info: MediaInfo,
    /// The first of each pair.
    pairs: Vec<usize>,
}

impl MediaSource for Joined {
    fn info(&self) -> &MediaInfo {
        &self.info
    }

    fn video_frame(&self, request: FrameRequest) -> Result<Arc<VideoFrame>, MediaError> {
        self.media.video_frame(request)
    }

    fn video_frame_unturned(
        &self,
        request: FrameRequest,
    ) -> Result<(Arc<VideoFrame>, u8), MediaError> {
        self.media.video_frame_unturned(request)
    }

    fn audio(
        &self,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, MediaError> {
        self.audio_stream(0, start, frames, sample_rate)
    }

    fn audio_stream(
        &self,
        stream: usize,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, MediaError> {
        let side = |stream: usize| self.media.audio_stream(stream, start, frames, sample_rate);
        let mut sound = side(stream)?;
        if self.pairs.contains(&stream) {
            let right = side(stream.saturating_add(1))?;
            sound.channels.truncate(1);
            sound.channels.extend(right.channels.into_iter().take(1));
            for samples in &mut sound.channels {
                samples.resize(frames, 0.0);
            }
        }
        Ok(sound)
    }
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
    use std::process::Command;

    /// Writes `name` with a picture and these sounds (each the frequency of a tone, or several for its channels) coded as
    /// `coding` says. `false` without ffmpeg.
    fn made(dir: &TempDir, name: &str, sounds: &[&[u32]], coding: &[&str]) -> bool {
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("skipped: no ffmpeg");
            return false;
        };
        let mut made = Command::new(ffmpeg);
        let _ = made
            .args(["-v", "error", "-nostdin", "-y", "-f", "lavfi", "-i"])
            .arg("testsrc2=s=320x240:r=25:d=2");
        for sound in sounds {
            let tones: Vec<String> = sound
                .iter()
                .map(|frequency| format!("0.4*sin(2*PI*{frequency}*t)"))
                .collect();
            let tones = format!("aevalsrc='{}':s=48000:d=2", tones.join("|"));
            let _ = made.args(["-f", "lavfi", "-i", &tones]);
        }
        for number in 0..=sounds.len() {
            let _ = made.args(["-map", &number.to_string()]);
        }
        let _ = made.args(["-c:v", "mpeg4", "-c:a", "pcm_s16le"]);
        let status = made.args(coding).arg(dir.join(name)).status().unwrap();
        assert!(status.success(), "{name}");
        true
    }

    /// The frequency heard in each channel of the sound stream `stream` of `path`, by how often it crosses zero in a second.
    fn heard(path: &Path, stream: usize) -> Vec<usize> {
        let source = Source::open(path).unwrap();
        let sound = source
            .media()
            .audio_stream(stream, 24_000, 48_000, 48_000)
            .unwrap();
        let crossings = |samples: &Vec<f32>| {
            let pairs = samples.windows(2);
            let up = pairs.filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0).count();
            (up + 5) / 10 * 10
        };
        sound.channels.iter().map(crossings).collect()
    }

    /// M6.1075: two mono tracks of samples in a MOV are the two sides of one sound: the first one is heard as both, the
    /// second one as before. Of four, the third and the fourth as well; of three, the third alone stays.
    #[test]
    fn mono_tracks_of_a_mov_are_heard_in_pairs() {
        let dir = TempDir::new("mono-pairs").unwrap();
        let four: [&[u32]; 4] = [&[300], &[500], &[700], &[900]];
        if !made(&dir, "four.mov", &four, &[]) {
            return;
        }
        let path = dir.join("four.mov");
        assert_eq!(pairs(&path), [0, 2]);
        assert_eq!(crate::audio_stream_count(&path), 4);
        assert_eq!(heard(&path, 0), [300, 500]);
        assert_eq!(heard(&path, 1), [500]);
        assert_eq!(heard(&path, 2), [700, 900]);
        assert_eq!(heard(&path, 3), [900]);
        assert_eq!(crate::converted_channels(&path, 0), 2);
        let second: Vec<bool> = (0..4).map(|n| is_second_of_pair(&path, n)).collect();
        assert_eq!(second, [false, true, false, true]);
        assert!(has_mono_pairs(&path));

        assert!(made(&dir, "three.mov", &four[..3], &[]));
        let path = dir.join("three.mov");
        assert_eq!(pairs(&path), [0]);
        assert_eq!(heard(&path, 0), [300, 500]);
        assert_eq!(heard(&path, 2), [700]);
    }

    /// M6.1075: sounds that do not belong together stay apart: in other languages, at another rate, compressed, of which one
    /// is stereo already, and one alone.
    #[test]
    fn other_tracks_stay_apart() {
        let dir = TempDir::new("mono-apart").unwrap();
        let two: [&[u32]; 2] = [&[300], &[500]];
        let languages = "-metadata:s:a:0 language=eng -metadata:s:a:1 language=jpn";
        let languages: Vec<&str> = languages.split(' ').collect();
        if !made(&dir, "languages.mov", &two, &languages) {
            return;
        }
        assert!(made(&dir, "rates.mov", &two, &["-ar:a:1", "44100"]));
        assert!(made(&dir, "aac.mov", &two, &["-c:a", "aac"]));
        assert!(made(&dir, "stereo.mov", &[&[300, 400], &[500]], &[]));
        assert!(made(&dir, "one.mov", &two[..1], &[]));
        for name in [
            "languages.mov",
            "rates.mov",
            "aac.mov",
            "stereo.mov",
            "one.mov",
        ] {
            let path = dir.join(name);
            assert!(pairs(&path).is_empty(), "{name}");
            let last = crate::audio_stream_count(&path) - 1;
            let expected = if last == 0 { 300 } else { 500 };
            assert_eq!(heard(&path, last), [expected], "{name}");
        }
    }
}
