//! Sound taken out of a transport stream ([`crate::ts_audio`]), played where the stream has it (M6.776).
//!
//! The frames taken out stand one after the other in their file. In the stream they do not always: recordings joined
//! end to end have a little too much or too little sound at each joint (a sound frame does not end where a picture
//! does), and packets lost on the way take sound with them. Played as it stands in the file, the sound would move away
//! from the picture with every joint and every loss. A [`Run`] is a stretch of frames that do follow each other;
//! between two runs there is silence, and one that starts before the one before it ends cuts that one short.

use std::sync::Arc;

use filmcraft_frame::AudioBuffer;
use filmcraft_media::{FrameRequest, MediaError, MediaInfo, MediaSource};
use filmcraft_time::Tick;

use crate::TICKS_PER_SECOND;

/// A stretch of sound frames that follow each other in the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Run {
    /// When its first frame is heard (90 kHz, the stream's clock).
    pub(crate) at: i64,
    /// That frame's number in the file the sound was taken out into.
    pub(crate) frame: u64,
}

/// How long the sound frames of a stream are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FrameLength {
    /// The samples of one, and how many there are a second (M6.854: at 44.1 kHz a frame is no whole number of the
    /// clock's ticks, so frames counted in those move away from their times).
    pub(crate) samples: i64,
    pub(crate) rate: i64,
}

impl FrameLength {
    /// Frames of `ticks` of the clock (90 kHz; 0: not known).
    pub(crate) fn of_ticks(ticks: i64) -> Self {
        Self {
            samples: ticks.max(0),
            rate: 90_000,
        }
    }

    /// How long `frames` of them last (90 kHz).
    pub(crate) fn ticks(self, frames: i64) -> i64 {
        let rate = i128::from(self.rate.max(1));
        let ticks = i128::from(self.samples) * i128::from(frames) * 90_000;
        i64::try_from((ticks + rate / 2).div_euclid(rate)).unwrap_or(i64::MAX)
    }
}

/// The runs of the sound frames that are heard at `times` (90 kHz, in the file's order; `None`: after the one before):
/// a new one where a frame is off from where the ones before it put it by more than half a frame (and a hundredth of a
/// second, as a clock may be a little uneven).
///
/// M6.854: only when none of the frames of a second from there on is where those before put it. Some programs write
/// times that are up to 60 ms off in turn, of sound that has no gap (an MPEG-1 program stream of ffmpeg's, for one): a tenth of it and
/// more was cut or silent. Near the end, where too few are left to tell, such times are left as they are. (A disc that
/// gets the sound as it is goes by the same rule: M6.826, `in_time` in disccraft-dvd's `demux`.)
pub(crate) fn runs(times: &[Option<i64>], length: FrameLength) -> Vec<Run> {
    let ticks = length.ticks(1).max(1);
    let second = usize::try_from((90_000 + ticks - 1) / ticks).unwrap_or(usize::MAX);
    agreed_runs(times, length, second)
}

/// The runs a new one of which starts wherever a frame is off: [`runs`] before M6.854, and how the media reader plays a
/// stream.
pub(crate) fn strict_runs(times: &[Option<i64>], length: FrameLength) -> Vec<Run> {
    agreed_runs(times, length, 1)
}

/// The runs that start where none of the `agreeing` frames from there on is where the ones before put it.
fn agreed_runs(times: &[Option<i64>], length: FrameLength, agreeing: usize) -> Vec<Run> {
    // Frames of no known length follow each other.
    let allowed = if length.samples > 0 {
        (length.ticks(1) / 2).max(900)
    } else {
        i64::MAX
    };
    let mut runs: Vec<Run> = Vec::new();
    let mut wavers = false;
    for (frame, time) in times.iter().enumerate() {
        let Some(mut at) = *time else {
            continue;
        };
        if let Some(run) = runs.last() {
            // How much later than where its run puts it the frame `number` is heard.
            let off = |number: usize, time: i64| {
                let frames = u64::try_from(number).unwrap_or(u64::MAX);
                let frames = i64::try_from(frames.saturating_sub(run.frame)).unwrap_or(i64::MAX);
                time.saturating_sub(run.at.saturating_add(length.ticks(frames)))
            };
            let first = off(frame, at);
            if first.saturating_abs() <= allowed {
                continue;
            }
            let ahead = times.get(frame..).unwrap_or_default();
            // How much of it each of those is off too (negative: the other way).
            let (mut least, mut returns) = (i64::MAX, false);
            for (number, time) in (frame..).zip(ahead).take(agreeing) {
                if let Some(time) = *time {
                    let off = off(number, time);
                    returns |= off.saturating_abs() <= allowed;
                    least = least.min(off.saturating_mul(first.signum()));
                }
            }
            // Where it was a second ago; frames off both ways by more are two gaps, unless the times waver anyway.
            if returns || (wavers && least <= allowed) {
                wavers = true;
                continue;
            }
            if wavers {
                if ahead.len() < agreeing {
                    continue;
                }
                at = at.saturating_sub(first.saturating_sub(least.saturating_mul(first.signum())));
            }
        }
        runs.push(Run {
            at,
            frame: u64::try_from(frame).unwrap_or(u64::MAX),
        });
    }
    runs
}

/// A run in the media reader's time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    /// When it starts, counted from the first picture (before it: negative).
    at: Tick,
    /// Where it starts and ends in the file.
    from: Tick,
    to: Tick,
}

/// The sound of the file `media` (its first stream), each run of it at its time.
pub(crate) struct PlacedSound {
    media: Arc<dyn MediaSource>,
    info: MediaInfo,
    channels: usize,
    places: Vec<Place>,
}

impl PlacedSound {
    /// `media`'s sound, `frames` frames of it in `runs`, counted from the time `first` (90 kHz); `None` without sound.
    pub(crate) fn new(
        media: Arc<dyn MediaSource>,
        runs: &[Run],
        frames: u64,
        first: i64,
    ) -> Option<Self> {
        let mut info = media.info().clone();
        info.video = None;
        info.audio_streams.truncate(1);
        let channels = usize::try_from(info.audio_streams.first()?.channels).ok()?;
        let length = i128::from(info.duration.0.max(0));
        let frames = i128::from(frames.max(1));
        let place = |frame: u64| {
            Tick(i64::try_from(length * i128::from(frame).min(frames) / frames).unwrap_or(i64::MAX))
        };
        let per_90k = TICKS_PER_SECOND / 90_000;
        let places: Vec<Place> = runs
            .iter()
            .enumerate()
            .map(|(number, run)| Place {
                at: Tick(run.at.saturating_sub(first).saturating_mul(per_90k)),
                from: place(run.frame),
                to: runs
                    .get(number.saturating_add(1))
                    .map_or(info.duration, |next| place(next.frame)),
            })
            .collect();
        // It ends where its last run does.
        info.duration = places.last().map_or(Tick(0), |last| {
            let length = last.to.0.saturating_sub(last.from.0);
            Tick(last.at.0.saturating_add(length).max(0))
        });
        Some(Self {
            media,
            info,
            channels,
            places,
        })
    }
}

/// A file some of whose sound streams are played where they are placed, and all else as the media reader reads it
/// (M6.854).
struct Steadied {
    media: Arc<dyn MediaSource>,
    info: MediaInfo,
    sounds: Vec<Option<PlacedSound>>,
}

/// `media` with those of its sound streams that `sounds` holds played from there; `media` itself when it holds none.
pub(crate) fn steadied(
    media: Arc<dyn MediaSource>,
    sounds: Vec<Option<PlacedSound>>,
) -> Arc<dyn MediaSource> {
    if sounds.iter().all(Option::is_none) {
        return media;
    }
    let mut info = media.info().clone();
    for (stream, sound) in info.audio_streams.iter_mut().zip(&sounds) {
        if let Some(own) = sound
            .as_ref()
            .and_then(|sound| sound.info.audio_streams.first())
        {
            stream.channels = own.channels;
        }
    }
    Arc::new(Steadied {
        media,
        info,
        sounds,
    })
}

impl MediaSource for Steadied {
    fn info(&self) -> &MediaInfo {
        &self.info
    }

    fn video_frame(
        &self,
        req: FrameRequest,
    ) -> Result<Arc<filmcraft_frame::VideoFrame>, MediaError> {
        self.media.video_frame(req)
    }

    fn audio(
        &self,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, MediaError> {
        match self.sounds.first() {
            Some(Some(sound)) => sound.audio(start, frames, sample_rate),
            _ => self.media.audio(start, frames, sample_rate),
        }
    }

    fn audio_stream(
        &self,
        stream: usize,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, MediaError> {
        match self.sounds.get(stream) {
            Some(Some(sound)) => sound.audio(start, frames, sample_rate),
            _ => self.media.audio_stream(stream, start, frames, sample_rate),
        }
    }
}

/// The sample frame at `time`, `rate` of them a second.
fn sample(time: Tick, rate: u32) -> i64 {
    let ticks = i128::from(TICKS_PER_SECOND);
    i64::try_from((i128::from(time.0) * i128::from(rate) + ticks / 2).div_euclid(ticks))
        .unwrap_or(i64::MAX)
}

/// The parts of the sample frames `start..end` that the runs `places` (in order) fill: for each the first one, the
/// first after it, and where in the file the first one is.
fn parts(
    places: &[Place],
    (start, end): (i64, i64),
    rate: u32,
) -> impl Iterator<Item = (i64, i64, i64)> {
    let before = places
        .partition_point(|place| sample(place.at, rate) <= start)
        .saturating_sub(1);
    places
        .iter()
        .enumerate()
        .skip(before)
        .map_while(move |(number, place)| {
            let at = sample(place.at, rate);
            (at < end).then(|| {
                let next = places
                    .get(number.saturating_add(1))
                    .map_or(i64::MAX, |next| sample(next.at, rate));
                let from = sample(place.from, rate);
                let length = sample(place.to, rate).saturating_sub(from);
                let first = at.max(start);
                let last = at.saturating_add(length).min(next).min(end);
                (first, last, from.saturating_add(first.saturating_sub(at)))
            })
        })
        .filter(|(first, last, _)| first < last)
}

impl MediaSource for PlacedSound {
    fn info(&self) -> &MediaInfo {
        &self.info
    }

    fn video_frame(
        &self,
        _req: FrameRequest,
    ) -> Result<Arc<filmcraft_frame::VideoFrame>, MediaError> {
        Err(MediaError::NoStream("video"))
    }

    fn audio(
        &self,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, MediaError> {
        let mut sound = AudioBuffer::silence(sample_rate, self.channels, frames);
        let end = start.saturating_add(i64::try_from(frames).unwrap_or(i64::MAX));
        for (first, last, from) in parts(&self.places, (start, end), sample_rate) {
            let length = usize::try_from(last.saturating_sub(first)).unwrap_or(0);
            let read = self.media.audio_stream(0, from, length, sample_rate)?;
            let at = usize::try_from(first.saturating_sub(start)).unwrap_or(0);
            for (out, samples) in sound.channels.iter_mut().zip(&read.channels) {
                for (out, sample) in out.iter_mut().skip(at).zip(samples.iter().take(length)) {
                    *out = *sample;
                }
            }
        }
        Ok(sound)
    }
}

#[cfg(test)]
mod tests {
    use super::{FrameLength, Place, Run, parts, runs, strict_runs};
    use crate::TICKS_PER_SECOND;
    use filmcraft_time::Tick;

    fn times(of: &[i64]) -> Vec<Option<i64>> {
        of.iter().copied().map(Some).collect()
    }

    /// Ten minutes of AAC at 44.1 kHz (a frame is 2 089.8 ticks of the clock) are one run; with frames a whole number of
    /// ticks long, a new one starts every half a minute.
    #[test]
    fn frames_of_a_broken_number_of_ticks_follow_each_other() {
        let exact = FrameLength {
            samples: 1_024,
            rate: 44_100,
        };
        let even: Vec<i64> = (0..26_000).map(|frame| 500 + exact.ticks(frame)).collect();
        assert_eq!(runs(&times(&even), exact), [Run { at: 500, frame: 0 }]);
        assert!(runs(&times(&even), FrameLength::of_ticks(2_089)).len() > 15);
    }

    /// Sound frames of 32 ms.
    #[test]
    fn runs_start_where_frames_do_not_follow() {
        let length = FrameLength::of_ticks(2880);
        let even: Vec<i64> = (0..10).map(|frame| 500 + frame * 2880).collect();
        assert_eq!(runs(&times(&even), length), [Run { at: 500, frame: 0 }]);
        // A clock a little uneven, a frame without a time, and nothing.
        let uneven: Vec<Option<i64>> = (0..10)
            .map(|frame| (frame != 4).then_some(500 + frame * 2880 + frame % 3 * 400))
            .collect();
        assert_eq!(runs(&uneven, length), [Run { at: 500, frame: 0 }]);
        assert_eq!(runs(&[], length), []);
        assert_eq!(
            runs(&times(&[0, 90_000]), FrameLength::of_ticks(0)),
            [Run { at: 0, frame: 0 }]
        );
        // Two frames lost, then one that starts 20 ms before the one before it ends.
        let broken: Vec<i64> = (0..3)
            .map(|frame| frame * 2880)
            .chain((5..8).map(|frame| frame * 2880))
            .chain((0..2).map(|frame| 8 * 2880 - 1800 + frame * 2880))
            .collect();
        assert_eq!(
            runs(&times(&broken), length),
            [
                Run { at: 0, frame: 0 },
                Run {
                    at: 5 * 2880,
                    frame: 3
                },
                Run {
                    at: 8 * 2880 - 1800,
                    frame: 6
                },
            ]
        );
    }

    /// M6.854: times that waver by up to 60 ms (an MPEG-1 program stream of ffmpeg's) leave sound without a gap alone; one
    /// where three frames are missing is where they are, though the times waver on.
    #[test]
    fn times_that_waver_are_no_gaps() {
        let length = FrameLength::of_ticks(2880);
        let waver = [0, -1200, 2100, -3600, 900, 1800, -2400];
        let off = |frame: i64| {
            let number = usize::try_from(frame).unwrap() % waver.len();
            waver.get(number).copied().unwrap()
        };
        let even: Vec<i64> = (0..300)
            .map(|frame| 9000 + frame * 2880 + off(frame))
            .collect();
        assert_eq!(runs(&times(&even), length), [Run { at: 9000, frame: 0 }]);
        assert!(strict_runs(&times(&even), length).len() > 100);
        let lossy: Vec<i64> = (0..100)
            .chain(103..300)
            .map(|frame| 9000 + frame * 2880 + off(frame))
            .collect();
        let found = runs(&times(&lossy), length);
        let [_, after] = found.as_slice() else {
            panic!("{found:?}");
        };
        assert!((99..=101).contains(&after.frame), "{found:?}");
        // Within half a frame and the waver of where they are.
        let due = 9000 + (i64::try_from(after.frame).unwrap() + 3) * 2880;
        assert!((after.at - due).abs() <= 3600, "{found:?}");
        // Steady times again, whose last frames are too few to tell.
        let end: Vec<i64> = (0..40)
            .map(|frame| frame * 2880)
            .chain([41 * 2880 + 1800])
            .collect();
        assert_eq!(runs(&times(&end), length).len(), 2);
    }

    #[test]
    fn runs_are_read_at_their_times() {
        let second = |seconds: i64| Tick(seconds * TICKS_PER_SECOND);
        // Ten samples a second: the file's seconds 0 to 2 at 1, 2 to 5 at 4 (a second of silence before it) and 5 to 6
        // at 6 (the one before it is cut by a second).
        let places = [(1, 0, 2), (4, 2, 5), (6, 5, 6)].map(|(at, from, to)| Place {
            at: second(at),
            from: second(from),
            to: second(to),
        });
        let read = |start, end| parts(&places, (start, end), 10).collect::<Vec<_>>();
        assert_eq!(read(0, 100), [(10, 30, 0), (40, 60, 20), (60, 70, 50)]);
        assert_eq!(read(0, 10), []);
        assert_eq!(read(15, 18), [(15, 18, 5)]);
        assert_eq!(read(25, 45), [(25, 30, 15), (40, 45, 20)]);
        assert_eq!(read(30, 40), []);
        assert_eq!(read(58, 62), [(58, 60, 38), (60, 62, 50)]);
        assert_eq!(read(70, 80), []);
        // Sound that starts before the first picture.
        let early = [Place {
            at: Tick(-TICKS_PER_SECOND / 2),
            from: second(0),
            to: second(2),
        }];
        assert_eq!(parts(&early, (0, 20), 10).collect::<Vec<_>>(), [(0, 15, 5)]);
    }
}
