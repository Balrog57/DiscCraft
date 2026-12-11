//! MP4 and QuickTime files cut short (M6.732): a copy or a download that stopped, or a recording whose writer
//! stopped (a fragmented MP4, which a recorder writes so that what it recorded survives a crash). Their header (the
//! `moov`, or the `moof` of each fragment) lists samples past the end of the file: the media reader gave the length
//! it says, and failed with "truncated data" when its decoders reached the cut, so the whole conversion of such a
//! file failed. It is opened as long as the samples it holds, and a picture or a sound that runs into the cut ends
//! there.
//!
//! Written from ISO/IEC 14496-12 (a box is a 32-bit size and a 4-byte type, a 64-bit size after them when the size
//! is 1, the rest of the file when it is 0); the samples' places and times are craft-media's reading of the file.

use std::path::Path;
use std::sync::Arc;

use craft_media::ReadSeekSource;
use craft_media::isobmff::{self, TrackKind};
use filmcraft_frame::{AudioBuffer, VideoFrame};
use filmcraft_media::{FrameRequest, MediaError, MediaInfo, MediaSource};
use filmcraft_time::Tick;

use crate::TICKS_PER_SECOND;

/// The most top-level boxes walked to find whether a file is cut short: a fragmented recording has two a fragment,
/// a fragment every second or two (100 000 is more than a day of it).
const MOST_BOXES: usize = 100_000;

/// The types of the boxes an MP4 or QuickTime file starts with.
const FIRST_BOXES: [&[u8; 4]; 7] = [
    b"ftyp", b"moov", b"mdat", b"wide", b"free", b"skip", b"pnot",
];

/// How long before the cut a read that fails is taken for one that ran into it: the decoders read ahead of what
/// they give (the pictures coded after the one asked for, an audio packet).
const NEAR_CUT: i64 = 2 * TICKS_PER_SECOND;

/// How many frames back from the cut a picture that decodes when asked for alone is looked for, in steps of
/// [`STEP_BACK`]: the media reader reads further ahead when it starts at a picture than when it goes on to the next
/// (16 frames of a four-second H.264 clip with B pictures did not decode alone, 7 did not one after another).
const MOST_FRAMES_BACK: i64 = 120;

/// The step of [`MOST_FRAMES_BACK`].
const STEP_BACK: i64 = 15;

/// Where an MP4 / QuickTime file cut short ends: the media times where the samples it holds of its video tracks and of
/// its sound tracks stop being shown (M9.149: the latest end of a held sample, as the media reader and ffmpeg end it;
/// a picture coded before the cut can be shown after pictures the cut lost, B pictures, whose gaps the picture before
/// them fills; it had been the first time the file does not hold, which left out those last pictures); `None` for a
/// kind the file holds whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) video: Option<Tick>,
    pub(crate) audio: Option<Tick>,
}

/// [`Held`] of the file `path`; `None` for a file that is not an MP4, QuickTime or AVI file, or holds every sample
/// its header lists.
pub(crate) fn held(path: &Path) -> Option<Held> {
    mp4_held(path).or_else(|| avi_held(path))
}

/// [`Held`] of an MP4 / QuickTime file.
fn mp4_held(path: &Path) -> Option<Held> {
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    if !runs_past_its_end(&mut file, length)? {
        return None;
    }
    let mp4 = isobmff::open(&ReadSeekSource::new(file).ok()?).ok()?;
    let end_of = |video: bool| {
        mp4.tracks
            .iter()
            .filter(|track| match track.kind {
                TrackKind::Video => video,
                TrackKind::Audio => !video,
                _ => false,
            })
            .filter_map(|track| {
                let held = |sample: &&isobmff::Sample| {
                    sample
                        .offset
                        .checked_add(u64::from(sample.size))
                        .is_some_and(|end| end <= length)
                };
                if track.samples.iter().all(|sample| held(&sample)) {
                    return None;
                }
                let last = track
                    .samples
                    .iter()
                    .filter(held)
                    .map(|sample| i128::from(sample.pts) + i128::from(sample.duration))
                    .max()
                    .unwrap_or(0);
                let time = last.checked_add(i128::from(track.edit_offset))?;
                let ticks = time.checked_mul(i128::from(TICKS_PER_SECOND))?
                    / i128::from(track.timescale).max(1);
                Some(Tick(i64::try_from(ticks.max(0)).ok()?))
            })
            .min()
    };
    let held = Held {
        video: end_of(true),
        audio: end_of(false),
    };
    (held.video.is_some() || held.audio.is_some()).then_some(held)
}

/// [`Held`] of an AVI file whose recording stopped (its writer did not come back to put in the sizes: the RIFF and
/// `movi` sizes are left as 0xFFFFFFFF) or that is cut short (its RIFF size runs past the end of the file): its
/// video stream's frames whose chunk the file holds whole (Microsoft's AVI RIFF reference: a chunk is a 4-byte ID
/// and a 32-bit size before its data; a video chunk lasts `dwScale / dwRate` seconds). The media reader counted the
/// last, cut chunk as a frame, and an uncompressed frame cut short failed the conversion. The chunks are walked only
/// for a file whose RIFF size runs past its end.
fn avi_held(path: &Path) -> Option<Held> {
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let mut head = [0_u8; 12];
    if crate::mkv_probe::read_at(&mut file, 0, &mut head)? < head.len()
        || head.get(..4)? != b"RIFF"
        || head.get(8..)? != b"AVI "
    {
        return None;
    }
    let declared = u64::from(crate::avi::le32(&head, 4)).saturating_add(8);
    if declared <= length {
        return None;
    }
    let reader: filmcraft_media::SharedReader =
        Arc::new(filmcraft_media::reader::FileReader::open(path).ok()?);
    let avi = crate::avi::read_avi(&reader)?;
    let number = avi
        .streams
        .iter()
        .position(|stream| &stream.kind == b"vids")?;
    let stream = avi.streams.get(number)?;
    if stream.scale == 0 || stream.rate == 0 {
        return None;
    }
    let chunks = avi.chunks(&reader, number);
    let held = chunks
        .iter()
        .take_while(|(at, size)| {
            at.checked_add(u64::from(*size))
                .is_some_and(|end| end <= length)
        })
        .count();
    if held == chunks.len() {
        return None;
    }
    let ticks =
        i128::try_from(held).ok()? * i128::from(stream.scale) * i128::from(TICKS_PER_SECOND)
            / i128::from(stream.rate);
    Some(Held {
        video: Some(Tick(i64::try_from(ticks).ok()?)),
        audio: None,
    })
}

/// Whether the top-level boxes of the file run past its end (`length` bytes); `None` when the file does not start
/// as an MP4 or QuickTime file does, a box is malformed, or there are more than [`MOST_BOXES`].
fn runs_past_its_end(file: &mut std::fs::File, length: u64) -> Option<bool> {
    let mut at = 0_u64;
    let mut boxes = 0_usize;
    while at < length {
        boxes += 1;
        if boxes > MOST_BOXES {
            return None;
        }
        let mut head = [0_u8; 16];
        let read = crate::mkv_probe::read_at(file, at, &mut head)?;
        let kind: &[u8; 4] = head.get(4..8)?.try_into().ok()?;
        if boxes == 1 && !FIRST_BOXES.contains(&kind) {
            return None;
        }
        if read < 8 {
            return Some(true);
        }
        let size = match u32::from_be_bytes(head.get(..4)?.try_into().ok()?) {
            // The rest of the file.
            0 => return Some(false),
            1 if read < 16 => return Some(true),
            1 => u64::from_be_bytes(head.get(8..16)?.try_into().ok()?),
            size => u64::from(size),
        };
        if size < 8 {
            return None;
        }
        at = at.checked_add(size)?;
        if at > length {
            return Some(true);
        }
    }
    Some(false)
}

/// Whether the file `path` is an MP4, QuickTime, AVI or Matroska file cut short ([`held`], [`mp4_runs_past_its_end`],
/// [`crate::mkv_probe::is_cut_short`]): its coded pictures are not taken as they are (to a Blu-ray, or to the graphics
/// card's decoder), read one after another to the cut where the reading fails; it is converted as long as it holds.
pub(crate) fn is_cut_short(path: &Path) -> bool {
    held(path).is_some() || mp4_runs_past_its_end(path) || crate::mkv_probe::is_cut_short(path)
}

/// Whether `path` is an MP4 or QuickTime file whose top-level boxes run past its end. M9.145: craft-media leaves out
/// the samples a fragmented file cut short no longer holds (its last `moof`, and its runs past the cut), so [`held`]
/// finds none past the end and the media reader gives the file as long as it holds; the file is still cut short.
fn mp4_runs_past_its_end(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let Ok(metadata) = file.metadata() else {
        return false;
    };
    runs_past_its_end(&mut file, metadata.len()) == Some(true)
}

/// `media`, opened from `path`, as long as the samples it holds when it is an MP4 / QuickTime / AVI file cut short (the
/// picture's when it has one, else the sound's: [`Held`]); anything else as it is. The length is what the file
/// holds, the same each time it is opened, though the last pictures may not decode ([`CutShort::picture`]).
pub(crate) fn as_held(path: &Path, media: Arc<dyn MediaSource>) -> Arc<dyn MediaSource> {
    let Some(held) = held(path) else {
        return media;
    };
    let mut info = media.info().clone();
    let end = if info.video.is_some() {
        held.video
    } else {
        held.audio
    };
    if let Some(end) = end.filter(|end| end.0 > 0 && *end < info.duration) {
        info.duration = end;
    }
    Arc::new(CutShort { media, info, held })
}

/// The latest frame up to `frame` that `decode` gives near the cut, and what it gives: from a frame before it that
/// decodes when asked for alone ([`MOST_FRAMES_BACK`], in steps of [`STEP_BACK`]), then the frames after it one
/// after another, as long as they decode. `None` when no frame decodes.
fn reach<T, E>(frame: i64, decode: impl Fn(i64) -> Result<T, E>) -> Option<(i64, T)> {
    let mut from = frame;
    let mut got = loop {
        if let Ok(got) = decode(from) {
            break got;
        }
        if from <= 0 || frame - from >= MOST_FRAMES_BACK {
            return None;
        }
        from = from.saturating_sub(STEP_BACK).max(0);
    };
    while from < frame {
        match decode(from + 1) {
            Ok(next) => {
                got = next;
                from += 1;
            }
            Err(_) => break,
        }
    }
    Some((from, got))
}

/// A media source of a file cut short ([`as_held`]): its length the held picture's or sound's; a picture that runs
/// into the cut is the latest one up to it that decodes, and a sound read that runs into it comes back as far as it
/// reads (a short read ends the sound there).
struct CutShort {
    media: Arc<dyn MediaSource>,
    info: MediaInfo,
    held: Held,
}

/// Whether `time` is within [`NEAR_CUT`] of the cut at `end`.
fn near(end: Option<Tick>, time: Tick) -> bool {
    end.is_some_and(|end| time.0 >= end.0.saturating_sub(NEAR_CUT))
}

impl CutShort {
    /// The picture `decode` gives for `req`, or when that runs into the cut, the latest one up to it that decodes
    /// ([`reach`]: asked for alone, a picture before the cut can run into it where it does not in a conversion). The
    /// media reader takes the cut for an error, not for the end of the file, so the pictures its decoder reads ahead
    /// for (to put B pictures in order, and to keep its threads busy) are not given at the end (ffmpeg gives them):
    /// the picture stops there, 7 to 15 frames before the end of a four-second H.264 clip with B pictures (how far
    /// it gets varies with the decoder's threads).
    fn picture<T>(
        &self,
        req: FrameRequest,
        decode: impl Fn(FrameRequest) -> Result<T, MediaError>,
    ) -> Result<T, MediaError> {
        let error = match decode(req) {
            Ok(picture) => return Ok(picture),
            Err(error) => error,
        };
        let Some(rate) = self.info.video.as_ref().map(|video| video.frame_rate) else {
            return Err(error);
        };
        let step = rate.tick_of(1).0;
        if step <= 0 || !near(self.held.video, req.time) {
            return Err(error);
        }
        let at = |frame: i64| {
            let mut earlier = req;
            earlier.time = rate.tick_of(frame);
            earlier
        };
        match reach(req.time.0 / step, |frame| decode(at(frame))) {
            Some((_, picture)) => Ok(picture),
            None => Err(error),
        }
    }

    /// The sound `read` gives for `frames` frames from frame `start` at `sample_rate` (`channels` channels), or when
    /// that runs into the cut, the longest start of it that reads (to a hundredth of a second; none when it starts
    /// after the cut).
    fn sound(
        &self,
        (start, frames, sample_rate, channels): (i64, usize, u32, usize),
        read: impl Fn(i64, usize) -> Result<AudioBuffer, MediaError>,
    ) -> Result<AudioBuffer, MediaError> {
        let error = match read(start, frames) {
            Ok(sound) => return Ok(sound),
            Err(error) => error,
        };
        let rate = i128::from(sample_rate.max(1));
        let tick = |frame: i128| {
            Tick(i64::try_from(frame * i128::from(TICKS_PER_SECOND) / rate).unwrap_or(i64::MAX))
        };
        let reach = i128::from(start).saturating_add(i128::try_from(frames).unwrap_or(0));
        if !near(self.held.audio, tick(reach)) {
            return Err(error);
        }
        let none = || AudioBuffer::silence(sample_rate.max(1), channels, 0);
        if self
            .held
            .audio
            .is_some_and(|end| tick(i128::from(start)) >= end)
        {
            return Ok(none());
        }
        let grain = usize::try_from(sample_rate / 100).unwrap_or(1).max(1);
        let (mut good, mut bad, mut best) = (0_usize, frames, None);
        while bad - good > grain {
            let middle = good + (bad - good) / 2;
            match read(start, middle) {
                Ok(sound) => {
                    good = middle;
                    best = Some(sound);
                }
                Err(_) => bad = middle,
            }
        }
        Ok(best.unwrap_or_else(none))
    }

    /// How many channels sound stream `stream` has.
    fn channels(&self, stream: usize) -> usize {
        self.info
            .audio_streams
            .get(stream)
            .and_then(|stream| usize::try_from(stream.channels).ok())
            .unwrap_or(2)
    }
}

impl MediaSource for CutShort {
    fn info(&self) -> &MediaInfo {
        &self.info
    }

    fn video_frame(&self, req: FrameRequest) -> Result<Arc<VideoFrame>, MediaError> {
        self.picture(req, |req| self.media.video_frame(req))
    }

    fn video_frame_unturned(&self, req: FrameRequest) -> Result<(Arc<VideoFrame>, u8), MediaError> {
        self.picture(req, |req| self.media.video_frame_unturned(req))
    }

    fn audio(
        &self,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, MediaError> {
        self.sound(
            (start, frames, sample_rate, self.channels(0)),
            |start, frames| self.media.audio(start, frames, sample_rate),
        )
    }

    fn audio_stream(
        &self,
        stream: usize,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, MediaError> {
        self.sound(
            (start, frames, sample_rate, self.channels(stream)),
            |start, frames| self.media.audio_stream(stream, start, frames, sample_rate),
        )
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing)]

    use disccraft_test_support::TempDir;

    use super::{MOST_FRAMES_BACK, reach, runs_past_its_end};

    /// A box of `kind` with `body`, its size in 32 bits.
    fn mp4_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = u32::try_from(8 + body.len())
            .unwrap()
            .to_be_bytes()
            .to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    /// Whether the boxes of `bytes` run past their end.
    fn runs_past(bytes: &[u8]) -> Option<bool> {
        let dir = TempDir::new("cut-short-boxes").unwrap();
        let path = dir.path().join("file.mp4");
        std::fs::write(&path, bytes).unwrap();
        let mut file = std::fs::File::open(&path).unwrap();
        runs_past_its_end(&mut file, bytes.len() as u64)
    }

    /// M6.732: a file whose last box (its `mdat`, or a fragment's) runs past its end is cut short; one whose boxes end
    /// with it, or whose last box is "to the end of the file", is not; another kind of file is not looked at.
    #[test]
    fn a_box_running_past_the_end_is_a_cut() {
        let whole = [
            mp4_box(b"ftyp", b"isom\0\0\0\0"),
            mp4_box(b"moov", &[0; 20]),
            mp4_box(b"mdat", &[1; 100]),
        ]
        .concat();
        assert_eq!(runs_past(&whole), Some(false));
        assert_eq!(runs_past(&whole[..whole.len() - 1]), Some(true));
        // A box head cut in two.
        assert_eq!(
            runs_past(&[whole.clone(), vec![0, 0, 0]].concat()),
            Some(true)
        );
        // A 64-bit size.
        let mut large = mp4_box(b"ftyp", b"isom\0\0\0\0");
        large.extend_from_slice(&1u32.to_be_bytes());
        large.extend_from_slice(b"mdat");
        large.extend_from_slice(&(16u64 + 50).to_be_bytes());
        large.extend_from_slice(&[2; 50]);
        assert_eq!(runs_past(&large), Some(false));
        assert_eq!(runs_past(&large[..large.len() - 10]), Some(true));
        // The last box runs to the end of the file, whatever its length.
        let mut open_ended = mp4_box(b"ftyp", b"isom\0\0\0\0");
        open_ended.extend_from_slice(&0u32.to_be_bytes());
        open_ended.extend_from_slice(b"mdat");
        open_ended.extend_from_slice(&[3; 30]);
        assert_eq!(runs_past(&open_ended), Some(false));
        // Not an MP4; a box smaller than its head.
        assert_eq!(runs_past(&[0x1A, 0x45, 0xDF, 0xA3, 0, 0, 0, 0]), None);
        let mut tiny = mp4_box(b"ftyp", b"isom");
        tiny.extend_from_slice(&[0, 0, 0, 4, b'f', b'r', b'e', b'e']);
        assert_eq!(runs_past(&tiny), None);
    }

    /// M6.732: the latest frame up to the one asked for that decodes: from one before it that decodes alone, then
    /// one after another while they do (a reader that reads further ahead when it starts at a frame).
    #[test]
    fn the_latest_frame_that_decodes_is_reached() {
        // Frames to 54 decode alone; one after another, to 63.
        let next = std::cell::Cell::new(None::<i64>);
        let decode = |frame: i64| {
            let following = next.get() == Some(frame);
            let fits = frame <= 54 || (following && frame <= 63);
            next.set(fits.then_some(frame + 1));
            if fits { Ok(frame * 10) } else { Err(()) }
        };
        assert_eq!(reach(40, decode), Some((40, 400)));
        assert_eq!(reach(70, decode), Some((63, 630)));
        assert_eq!(reach(60, decode), Some((60, 600)));
        // None decodes, or none within reach.
        assert_eq!(reach(10, |_| Err::<i64, ()>(())), None);
        let far = |frame: i64| if frame < 500 { Ok(frame) } else { Err(()) };
        assert_eq!(reach(500 + MOST_FRAMES_BACK + 1, far), None);
    }
}
