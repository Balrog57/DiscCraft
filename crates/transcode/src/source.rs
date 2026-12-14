use std::path::Path;
use std::sync::Arc;

use filmcraft_codecs::MpegSource;
use filmcraft_codecs::{openers, reader_openers};
use filmcraft_frame::{AudioBuffer, VideoFrame};
use filmcraft_media::reader::{FileReader, open_reader};
use filmcraft_media::{FrameRequest, MediaInfo, MediaSource, SharedReader};
use filmcraft_time::{FrameRate, Tick};

use crate::file_start::CutStart;
use crate::frame_grid::Shown;
use crate::pulldown::{self, Timeline};
use crate::same_times::SameTimes;
use crate::{TICKS_PER_SECOND, TranscodeError, io_error};

/// Opened FilmCraft media source with DVD-oriented validation. Cheap to clone: one opened file is shared by
/// everything that asks for it (`crate::media_cache`).
#[derive(Clone)]
pub(crate) struct Source {
    media: Arc<dyn MediaSource>,
    /// The real display times of MPEG video that FilmCraft times otherwise, with the media info corrected to its real
    /// length; `None` for everything else.
    timing: Option<Arc<Timing>>,
    /// The file, to find the pixel aspect ratio the project chose for it (`crate::pixel_aspect`).
    path: Arc<std::path::PathBuf>,
    /// The sound stream [`Source::audio`] reads (M6.418): 0 the file's first.
    stream: usize,
    /// M6.813: when the pictures are really shown, for a file whose times choose the wrong ones on the disc it is
    /// converted for ([`Source::on_a_disc_of`]).
    shown: Option<Shown>,
    /// M6.838: where the pictures start, for a file cut just before one of them.
    cut: Option<CutStart>,
    /// M6.859: the length of the file with the sound after its picture's end, for one whose length was cut to that
    /// ([`to_its_picture_end`]).
    with_the_sound: Option<Tick>,
    /// M6.1071: where two pictures are shown at the same time, for a conversion ([`Source::with_same_times`]).
    same_times: Option<Arc<SameTimes>>,
}

/// How an MPEG source's video is really timed where FilmCraft times it otherwise.
struct Timing {
    /// Each presented frame's real start, for MPEG-2 video whose frames FilmCraft spaces evenly but the stream does
    /// not (soft pulldown); `None` when they are evenly spaced.
    timeline: Option<Timeline>,
    /// The media info with the real length.
    info: MediaInfo,
    /// M6.769: how much later than the video's start ([`crate::leading`]) its first shown frame is, when the leading
    /// pictures of an open GOP at the head are left out. FilmCraft counts both the pictures and the sound from
    /// that first shown frame, everything else here (the sound taken from the file as it is, the video that goes on
    /// the disc as it is, the graphics card's reader) from the earliest time: so both are given that much later here,
    /// the first frame shown from the start and the sound silent up to it.
    lead: Tick,
    /// M6.814: the stream does not say the times of all of its film's pictures ([`pulldown::film_between_times`]).
    film_between: bool,
    /// M6.1019: the timeline is that of clips joined by copying ([`Timeline::of_joined`]), or M6.1086 of pictures that are
    /// out of order ([`crate::lost_pictures::in_order`]).
    joined_apart: bool,
}

/// A time this near (in 256ths of a frame) to a frame shows that frame alone when frames are blended.
const BLEND_EDGE: u32 = 32;

/// Where `time` falls between two pictures of `rate` a second: the time of the one after it and how near it is to that
/// one, in 256ths; `None` within [`BLEND_EDGE`] of one.
pub(crate) fn nearness(rate: FrameRate, time: Tick) -> Option<(Tick, u32)> {
    let index = rate.frame_at(time);
    let (before, after) = (rate.tick_of(index), rate.tick_of(index.checked_add(1)?));
    let span = after.0.checked_sub(before.0).filter(|span| *span > 0)?;
    let into = time.0.checked_sub(before.0)?;
    let weight = u32::try_from(i128::from(into) * 256 / i128::from(span)).ok()?;
    (BLEND_EDGE..=256 - BLEND_EDGE)
        .contains(&weight)
        .then_some((after, weight))
}

impl Source {
    /// Open a media file and require a bounded-duration video stream.
    pub(crate) fn open(path: &Path) -> Result<Self, TranscodeError> {
        let source = Self::open_media(path)?;

        if source.media.info().video.is_none() {
            return Err(TranscodeError::Unsupported(format!(
                "{}: the file has no video",
                path.display()
            )));
        }

        Ok(source)
    }

    /// [`Source::open`] with a reader of its own instead of the one shared by everything that asks for the file
    /// (`crate::media_cache`): for pictures taken here and there in a file while the shared one plays (M6.486: the
    /// Timeline viewer's pictures moved the monitor's decoder away from where it was playing). The file's index is
    /// remembered on disk, so the second opening does not read the file through again.
    pub(crate) fn open_own(path: &Path) -> Result<Self, TranscodeError> {
        let resolved = crate::session::resolved(path)?;
        let path = resolved.as_ref();
        if let Some(key) = crate::media_cache::FileKey::of(path)
            && crate::media_cache::refused_file(&key)
        {
            return Err(TranscodeError::Decode(format!(
                "{}: cannot be read as media",
                path.display()
            )));
        }
        let source = Self::open_file(path)?;
        if source.media.info().video.is_none() {
            return Err(TranscodeError::Unsupported(format!(
                "{}: the file has no video",
                path.display()
            )));
        }
        Ok(source)
    }

    /// M6.1050: this source with a reader of its own ([`Source::open_own`]): the same pictures at the same times, read by
    /// another thread somewhere else in the file.
    pub(crate) fn again(&self) -> Result<Self, TranscodeError> {
        Ok(Self {
            media: Self::open_own(&self.path)?.media,
            ..self.clone()
        })
    }

    /// Open a media file and require a bounded-duration audio stream.
    pub(crate) fn open_audio(path: &Path) -> Result<Self, TranscodeError> {
        let source = Self::open_media(path)?;

        if source.media.info().audio_streams.is_empty() {
            return Err(TranscodeError::Unsupported(format!(
                "{}: the file has no sound",
                path.display()
            )));
        }

        Ok(source)
    }

    /// [`Source::open_audio`], or when the media reader cannot open a transport stream (interlaced H.264), the
    /// sound taken out of it (M6.366). Not for opening a file ahead (`crate::media_cache::warm`): that its
    /// pictures cannot be read must stay known.
    pub(crate) fn open_audio_or_extracted(path: &Path) -> Result<Self, TranscodeError> {
        match Self::open_audio(path) {
            Ok(source) => Ok(source),
            Err(error) => match crate::ts_audio::placed(path) {
                Some(sound) => Ok(Self {
                    media: Arc::new(sound),
                    timing: None,
                    path: Arc::new(path.to_path_buf()),
                    stream: 0,
                    shown: None,
                    cut: None,
                    with_the_sound: None,
                    same_times: None,
                }),
                None => Err(error),
            },
        }
    }

    /// The file it was opened from.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Borrow source metadata.
    pub(crate) fn info(&self) -> &MediaInfo {
        match &self.timing {
            Some(timing) => &timing.info,
            None => self.media.info(),
        }
    }

    /// The source has a known uneven video timeline (for example, MPEG soft pulldown).
    pub(crate) fn has_uneven_video_timing(&self) -> bool {
        self.timing
            .as_ref()
            .is_some_and(|timing| timing.timeline.is_some())
    }

    /// M6.1019: whether its pictures are those of clips joined by copying, up to a frame apart or over one another
    /// ([`Timeline::of_joined`]), or M6.1056 interlaced ones that are not evenly spaced (and no film).
    pub(crate) fn is_joined_apart(&self) -> bool {
        self.timing.as_ref().is_some_and(|timing| {
            let mut timeline = timing.timeline.iter();
            timing.joined_apart
                || timeline.any(|timeline| timeline.as_film().is_none())
                    && crate::deinterlace::field_order(self).is_some()
        })
    }

    /// M6.1071: the same file for a conversion, which has to come out the same each time: of two pictures that the file
    /// shows at the same time always the same one ([`SameTimes`]). The whole of a Matroska file is gone through for it once.
    pub(crate) fn with_same_times(mut self) -> Self {
        if self.timing.is_none() {
            self.same_times = SameTimes::of(&self.path).map(Arc::new);
        }
        self
    }

    /// How much later than the source's start FilmCraft's is (M6.769, [`Timing::lead`]), 0 for most sources.
    fn lead(&self) -> Tick {
        self.timing.as_ref().map_or(Tick(0), |timing| timing.lead)
    }

    /// Return whether the source has the audio stream it reads.
    pub(crate) fn has_audio(&self) -> bool {
        self.media.info().audio_streams.len() > self.stream
    }

    /// The channels of the sound stream it reads, as the file says (0 without one).
    pub(crate) fn audio_channels(&self) -> usize {
        self.media
            .info()
            .audio_streams
            .get(self.stream)
            .map_or(0, |stream| usize::try_from(stream.channels).unwrap_or(0))
    }

    /// The speakers its channels are for (M6.850).
    pub(crate) fn speakers(&self) -> crate::speakers::Speakers {
        crate::speakers::of(&self.path, self.stream, self.audio_channels())
    }

    /// This source reading sound stream `stream` (0: the first) instead; a file with fewer streams plays its first
    /// (M6.1043: a logo in front of a film in two languages, on the track of the second).
    pub(crate) fn with_stream(mut self, stream: usize) -> Self {
        let has_it = stream < self.audio_streams();
        self.stream = if has_it { stream } else { 0 };
        self
    }

    /// M6.813: this source for a disc of `rate` (numerator, denominator) frames a second: the picture shown at each of
    /// its times is the right one also when the file's times are rounded ([`crate::frame_grid`]), and (M6.814) each of a
    /// film's is shown once on a disc of film's rate when they have 3:2 pulldown ([`pulldown::film_times`]).
    pub(crate) fn on_a_disc_of(mut self, rate: (u32, u32)) -> Self {
        match &self.timing {
            Some(timing) => {
                let film = timing
                    .timeline
                    .as_ref()
                    .filter(|_| pulldown::is_film_rate(rate))
                    .and_then(Timeline::as_film);
                if film.is_some() {
                    self.timing = Some(Arc::new(Timing {
                        timeline: film,
                        info: timing.info.clone(),
                        lead: timing.lead,
                        film_between: timing.film_between,
                        joined_apart: timing.joined_apart,
                    }));
                }
            }
            None => self.shown = Shown::of(&self.path, rate),
        }
        self
    }

    /// M6.814: whether an MPEG stream is film with 3:2 pulldown ([`pulldown::film_times`]), and whether it does not say
    /// when each of its pictures is shown ([`pulldown::film_between_times`]).
    pub(crate) fn pulldown(&self) -> (bool, bool) {
        self.timing.as_ref().map_or((false, false), |timing| {
            let film = timing.timeline.as_ref().and_then(Timeline::as_film);
            (film.is_some(), timing.film_between)
        })
    }

    /// The time (100 ns units) the picture the file shows at `time` really has ([`Source::on_a_disc_of`]).
    pub(crate) fn own_time(&self, time: i64) -> i64 {
        let time = self.cut.map_or(time, |cut| cut.shown_at(time));
        self.shown
            .as_ref()
            .map_or(time, |shown| shown.own_time(time))
    }

    /// How many sound streams the file has.
    pub(crate) fn audio_streams(&self) -> usize {
        self.media.info().audio_streams.len()
    }

    /// M6.955: how much later than its time the picture of a field is asked for: [`crate::stream_fields::SLACK`], but none
    /// of a source that looks that little later by itself, its file's times being rounded ([`Shown::asked`],
    /// [`CutStart::asked`]): a picture was shown for a field up to 2.3 ms before its time.
    pub(crate) fn field_slack(&self) -> i64 {
        let of_its_own = self.shown.is_some() || self.cut.is_some_and(|cut| cut.looks_later());
        if of_its_own {
            0
        } else {
            crate::stream_fields::SLACK
        }
    }

    /// The number of the frame shown at `time`, when it starts and when the next one does, in a source whose frames are
    /// not evenly spaced ([`Timeline::shown_at`]); `None` for others.
    pub(crate) fn shown_at(&self, time: Tick) -> Option<(usize, Tick, Tick)> {
        self.timing.as_ref()?.timeline.as_ref()?.shown_at(time)
    }

    /// Request one decoded video frame at `time`.
    pub(crate) fn video_frame(&self, time: Tick) -> Result<Arc<VideoFrame>, TranscodeError> {
        let time = self.shown.as_ref().map_or(time, |shown| shown.asked(time));
        let time = self.cut.map_or(time, |cut| cut.asked(time));
        // With a timeline: the frame showing at `time`, asked for where FilmCraft's even spacing puts it. M6.769: with
        // leading pictures left out, the frames are that much later than FilmCraft spaces them (the first one shown
        // from the start).
        let time = match (&self.timing, self.media.info().video.as_ref()) {
            (Some(timing), Some(video)) => match &timing.timeline {
                Some(timeline) => {
                    let frame = i64::try_from(timeline.frame_at(time)).unwrap_or(i64::MAX);
                    video.frame_rate.tick_of(frame)
                }
                None => Tick(time.0.saturating_sub(timing.lead.0).max(0)),
            },
            _ => time,
        };
        let read = |media: &dyn MediaSource, time| {
            media
                .video_frame(FrameRequest::full(time))
                .map_err(|error| TranscodeError::Decode(error.to_string()))
        };
        let twice = self.same_times.as_ref().and_then(|same| {
            same.picture(time, |time| {
                read(&*Self::open_file(&self.path)?.media, time)
            })
        });
        let frame = twice.unwrap_or_else(|| read(&*self.media, time))?;
        // Interpret Footage: the pixels are as wide as the project says, not as the file does. M6.729: else as the file
        // says when the picture itself says nothing: a codec with no shape of its own in its pictures (VP8, VP9, AV1,
        // ProRes, DNxHD, Motion JPEG, PNG, FFV1, uncompressed) is decoded with square pixels, though a MOV's `pasp` or
        // a Matroska track's display size gives another (as ffmpeg takes it). The thumbnails, the monitor and the
        // conversion drew a 4:3 SD picture of such a file as if it were 3:2, with black bars above and below.
        let aspect = crate::pixel_aspect::chosen_pixel_aspect(&self.path)
            .unwrap_or_else(|| self.own_aspect(&frame));
        if aspect == frame.par {
            return Ok(frame);
        }
        let mut frame = (*frame).clone();
        frame.par = aspect;
        Ok(Arc::new(frame))
    }

    /// The pixel aspect ratio of the video's picture `frame`, whatever the project chose: its own, else the file's.
    fn own_aspect(&self, frame: &VideoFrame) -> (u32, u32) {
        let file = self.media.info().video.as_ref().map(|video| video.par);
        file.filter(|file| is_square(frame.par) && !is_square(*file))
            .unwrap_or(frame.par)
    }

    /// M6.836: the size and the pixel aspect ratio of the video's pictures, by its first one, whatever the project
    /// chose for the file.
    pub(crate) fn own_shape(&self) -> Option<((u32, u32), (u32, u32))> {
        let frame = self.media.video_frame(FrameRequest::full(Tick(0))).ok()?;
        Some(((frame.width, frame.height), self.own_aspect(&frame)))
    }

    /// Where `time` falls between two of the video's frames (Encore's frame blending, M6.327): the time of the
    /// frame after it and how near it is to that one, in 256ths. `None` when it is (within an eighth of a frame)
    /// on a frame, past the last, or the frames are not evenly spaced (soft pulldown).
    pub(crate) fn between(&self, time: Tick) -> Option<(Tick, u32)> {
        if self.has_uneven_video_timing() {
            return None;
        }
        // M6.769: the frames are `lead` later than FilmCraft spaces them; before the first, it alone is shown.
        let lead = self.lead();
        let time = Tick(time.0.checked_sub(lead.0).filter(|time| *time >= 0)?);
        let rate = self.media.info().video.as_ref()?.frame_rate;
        let (after, weight) = nearness(rate, time)?;
        let after = Tick(after.0.checked_add(lead.0)?);
        (after.0 < self.info().duration.0).then_some((after, weight))
    }

    /// Request decoded audio starting at `start` sample frames.
    pub(crate) fn audio(
        &self,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, TranscodeError> {
        // M6.769: FilmCraft's sound starts `lead` later than the source (silent up to there).
        later(
            self.lead(),
            (start, frames, sample_rate),
            self.audio_channels(),
            |start, frames| self.counted_audio(start, frames, sample_rate),
        )
    }

    /// M6.851: [`Source::audio`] of a source that is played to its end: fewer frames at the end, none after it. The
    /// readers give silence there, as much as they are asked for.
    pub(crate) fn audio_to_the_end(
        &self,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, TranscodeError> {
        let ticks = i128::from(TICKS_PER_SECOND);
        let length = i128::from(self.info().duration.0.max(0)) * i128::from(sample_rate);
        let length = (length + ticks - 1) / ticks;
        let left = usize::try_from((length - i128::from(start)).max(0)).unwrap_or(usize::MAX);
        if left == 0 {
            return Ok(AudioBuffer::silence(sample_rate, self.audio_channels(), 0));
        }
        self.audio(start, frames.min(left), sample_rate)
    }

    /// The media it reads.
    pub(crate) fn media(&self) -> Arc<dyn MediaSource> {
        self.media.clone()
    }

    /// [`Source::audio`] counted from FilmCraft's start.
    fn counted_audio(
        &self,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, TranscodeError> {
        // M6.722: sound at another rate is read at its own and converted here (`crate::rate`), not by the reader's
        // linear interpolation.
        let (own, channels) =
            self.media
                .info()
                .audio_streams
                .get(self.stream)
                .map_or((0, 0), |stream| {
                    (
                        stream.sample_rate,
                        usize::try_from(stream.channels).unwrap_or(0),
                    )
                });
        let Some(conversion) = crate::rate::conversion(own, sample_rate).filter(|_| frames > 0)
        else {
            return self.native_audio(start, frames, sample_rate);
        };
        let (first, count) = conversion.input_span(start, frames).ok_or_else(|| {
            TranscodeError::Unsupported("audio position out of range".to_string())
        })?;
        // Nothing before the file's start is asked for.
        let from = first.max(0);
        let skip = usize::try_from(from.saturating_sub(first))
            .unwrap_or(usize::MAX)
            .min(count);
        let wanted = count - skip;
        let native = if wanted == 0 {
            AudioBuffer::silence(own, channels, 0)
        } else {
            self.native_audio(from, wanted, own)?
        };
        let got = native.frames();
        let input: Vec<Vec<f32>> = native
            .channels
            .into_iter()
            .map(|samples| {
                let mut padded = vec![0.0f32; skip];
                padded.extend(samples);
                padded
            })
            .collect();
        // A read that comes back short ends the sound there.
        let end =
            (got < wanted).then(|| u64::try_from(from).unwrap_or(0).saturating_add(got as u64));
        let mut made = conversion.convert(start, frames, first, &input, end);
        if let Some(end) = end {
            let kept = usize::try_from(conversion.frames_before(start, end))
                .unwrap_or(usize::MAX)
                .min(frames);
            for samples in &mut made {
                samples.truncate(kept);
            }
        }
        Ok(AudioBuffer {
            sample_rate,
            channels: made,
        })
    }

    /// The sound from frame `start` as the reader gives it at `sample_rate`.
    fn native_audio(
        &self,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, TranscodeError> {
        if self.stream == 0 {
            self.media.audio(start, frames, sample_rate)
        } else {
            self.media
                .audio_stream(self.stream, start, frames, sample_rate)
        }
        .map_err(|error| TranscodeError::Decode(error.to_string()))
    }

    /// Opens `path`, or gives the source it was opened as before (the same file: path, size and time). A long
    /// file's index is read once, however many times the file is asked about.
    fn open_media(path: &Path) -> Result<Self, TranscodeError> {
        // A SoundCraft session is opened as its mixdown.
        let resolved = crate::session::resolved(path)?;
        let path = resolved.as_ref();
        let Some(key) = crate::media_cache::FileKey::of(path) else {
            return Self::open_file(path);
        };
        // Found unreadable when it was opened ahead: not read through again each time it is asked for.
        if crate::media_cache::refused_file(&key) {
            return Err(TranscodeError::Decode(format!(
                "{}: cannot be read as media",
                path.display()
            )));
        }
        let slot = crate::media_cache::slot(&key);
        // Held while the file is opened: a second caller waits for this one's source.
        let mut held = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(source) = held.as_ref() {
            return Ok(source.clone());
        }
        let source = Self::open_file(path)?;
        *held = Some(source.clone());
        Ok(source)
    }

    /// M6.999: a damaged file that a reader panics on (an AIFF file of 0 samples a second, in the media reader's own
    /// reader) is one that cannot be read, told with its name like the others.
    fn open_file(path: &Path) -> Result<Self, TranscodeError> {
        std::panic::catch_unwind(|| {
            let mut source = Self::open_as_read(path)?;
            source.media = crate::mirrored::as_shown(path, to_the_last_picture(path, source.media));
            source.media = crate::listed::listed(path, source.media);
            source.media = crate::mono_pairs::joined(path, source.media);
            Ok(source)
        })
        .map(|opened| opened.map_err(|error| with_the_name(path, error)))
        .unwrap_or_else(|_| {
            Err(TranscodeError::Decode(format!(
                "{}: cannot be read as media, the file is damaged",
                path.display()
            )))
        })
    }

    /// [`Source::open_file`] as long as the media reader gives it (M6.827).
    fn open_as_read(path: &Path) -> Result<Self, TranscodeError> {
        // DV in a MOV or a Matroska file is decoded by the media reader with this decoder (M6.413), and so are the
        // formats DiscCraft decodes itself in a MOV / MP4 / 3GP file (M6.561).
        crate::dv_decoder::register();
        crate::own_video::register();
        let reader = FileReader::open(path).map_err(|error| io_error(path, error))?;
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("input");

        let reader: SharedReader = Arc::new(reader);
        let head = filmcraft_media::reader::read_range(&*reader, 0, 4096)
            .map_err(|error| io_error(path, error))?;
        // M6.1074: an FLV file is read as the MP4 file of its samples.
        let (name, reader, head) = if head.starts_with(crate::flv::SIGNATURE) {
            let refuse =
                |problem| TranscodeError::Unsupported(format!("{}: {problem}", path.display()));
            let reader = crate::flv::as_mp4(&reader).map_err(refuse)?;
            let head = filmcraft_media::reader::read_range(&*reader, 0, 4096)
                .map_err(|error| io_error(path, error))?;
            ("input.mp4", reader, head)
        } else {
            (name, reader, head)
        };

        // MPEG program, transport and video elementary streams: opened as FilmCraft's reader opener does, keeping
        // the source's own type for its timestamps. DV (a raw DV file, or an AVI of DV) is decoded here (M6.410).
        let mut with_the_sound = None;
        let (media, timing): (Arc<dyn MediaSource>, _) =
            if let Some(dv) = crate::dv_source::open(name, path, &reader, &head)? {
                (Arc::new(dv), None)
            } else if let Some(mpeg) = crate::avi_mpeg::open(name, &reader, &head)? {
                // MPEG video in an AVI (M6.417).
                (crate::own_sound::with_own_sound(&reader, &head, mpeg), None)
            } else if let Some(es) = crate::es_source::open(name, path, &reader, &head)? {
                // An HD Blu-ray clip's encode in the build's cache, with its index beside it (M6.573); an MPEG-2
                // video elementary stream, read a picture at a time (M6.580) and timed by its pulldown as before.
                let timing = es_timing(&*es, path);
                (es, timing)
            } else if let Some(sound) = crate::coded_words::open(name, path, &reader)? {
                // Dolby Digital in a WAV that says it is PCM (M6.1073).
                (sound, None)
            } else if let Some(sound) = crate::own_sound::alone(&reader, &head, name) {
                // G.711 or ADPCM in a WAV file, and CAF files (M6.825).
                (sound, None)
            } else if let Some(sound) = crate::sound_file::open(name, path, &reader, &head) {
                // AIFF, AAC, MPEG audio, AC-3, FLAC and Ogg sound, read a block at a time instead of decoded whole
                // (M6.583).
                (sound, None)
            } else if let Some(picture) = crate::still::open(name, path, &head)? {
                // A HEIC or AVIF picture (M6.797).
                (picture, None)
            } else if filmcraft_codecs::mpeg::sniff(&head) {
                opened_mpeg(name, path, reader)?
            } else {
                let reader_openers = reader_openers();
                let extra = openers();
                let media = match open_reader(name, reader.clone(), &reader_openers, &extra) {
                    // An AVI, a Matroska or an Ogg file whose video DiscCraft decodes itself (M6.561, M6.567).
                    // M6.797: a photo whose colours are not sRGB's, converted to it.
                    Ok(media) => {
                        let media = crate::own_source::with_own_video(&reader, &head, media)?;
                        // M6.825: sound the media reader has no decoder for, or reads at a wrong rate.
                        let media = crate::own_sound::with_own_sound(&reader, &head, media);
                        // M6.991: sound whose channels change.
                        let media =
                            crate::changing_sound::with_changing_sound(path, &reader, &head, media);
                        crate::still::in_srgb(path, media)
                    }
                    // An Ogg file of Theora video and no sound, which the media reader does not open (M6.567).
                    // M6.1046: a picture that only the menus' reader takes.
                    Err(error) => crate::own_source::alone(&reader, &head, name)?
                        .or_else(|| crate::still::as_in_a_menu(name, path))
                        .ok_or_else(|| TranscodeError::Decode(error.to_string()))?,
                };
                // M6.732: an MP4 / QuickTime file cut short, as long as the samples it holds.
                let media = if crate::cut_short::is_cut_short(path) {
                    crate::cut_short::as_held(path, media)
                } else {
                    // M6.778: H.264 with a field in each sample is counted in frames.
                    crate::sample_fields::read_as_frames(name, path, media)
                };
                let media = picture_length(path, dv_pixel_aspect(path, media));
                let whole = media.info().duration;
                let media = to_its_picture_end(path, media);
                with_the_sound = (media.info().duration < whole).then_some(whole);
                (media, None)
            };

        let source = Self {
            media,
            timing: timing.map(Arc::new),
            path: Arc::new(std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())),
            stream: 0,
            shown: None,
            cut: CutStart::of(path),
            with_the_sound,
            same_times: None,
        };
        validate_duration(source.info().duration)?;
        let bytes = std::fs::metadata(path).map_or(0, |file| file.len());
        validate_sound(path, bytes, source.info())?;
        Ok(source)
    }
}

/// An MPEG program, transport or elementary stream: what it is read as, and how its video is really timed.
fn opened_mpeg(
    name: &str,
    path: &Path,
    reader: SharedReader,
) -> Result<(Arc<dyn MediaSource>, Option<Timing>), TranscodeError> {
    let mpeg = match MpegSource::open_reader(name, reader) {
        Ok(mpeg) => Arc::new(mpeg),
        // M6.774: H.264 without an IDR picture (a recording cut out of a broadcast), read from its I pictures.
        Err(error) => {
            let ((media, presented), file) = crate::open_gops::open(name, path)
                .ok_or_else(|| TranscodeError::Decode(error.to_string()))?;
            let timing = container_timing(media.info(), &file, &presented, true);
            return Ok((media, timing));
        }
    };
    let media: Arc<dyn MediaSource> = mpeg.clone();
    let Some(file) = mpeg.file() else {
        let timing = es_timing(&*media, path);
        return Ok((media, timing));
    };
    // M6.776: a transport stream of recordings joined end to end, whose clock is set anew in the middle, is read with
    // one that runs on (M6.783: and a program stream whose sound can be taken out of it).
    if (matches!(file.format, craft_media::mpegts::Format::Ts { .. })
        || crate::ts_audio::are_all_taken_out(file))
        && crate::ts_clock::is_set_anew(file)
        && let Some(((media, presented), file)) = crate::open_gops::open(name, path)
    {
        let timing = container_timing(media.info(), &file, &presented, true);
        return Ok((media, timing));
    }
    // M6.783: H.264 and HEVC cut in the middle of a picture end with the last whole one.
    if crate::cut_ends::is_cut_for_readers(path, file)
        && let Some(((media, presented), file)) = crate::open_gops::open(name, path)
    {
        let timing = container_timing(media.info(), &file, &presented, true);
        return Ok((media, timing));
    }
    let presented = mpeg.video_pts();
    // M6.774: H.264 with IDR pictures far apart is read from the I pictures between them; M6.772: H.264 coded as
    // fields is counted in frames.
    let placed = crate::open_gops::with_open_gops(name, &mpeg, path);
    let is_placed = placed.is_some();
    let (media, presented) = placed
        .or_else(|| crate::field_pairs::read_as_frames(&media, file, &presented, path))
        .unwrap_or((media, presented));
    let sounds = crate::ts_audio::misplayed(path, file, presented.first().copied().flatten());
    let media = crate::placed_sound::steadied(media, sounds);
    let timing = container_timing(media.info(), file, &presented, is_placed);
    Ok((media, timing))
}

/// `frames` sample frames at `sample_rate` from `start` on, of sound that starts `by` later than `start` counts from
/// (silent up to there; M6.774: earlier when it is negative): `read` gives those from one of its own frames on,
/// `channels` how many it has.
pub(crate) fn later<E>(
    by: Tick,
    (start, frames, sample_rate): (i64, usize, u32),
    channels: usize,
    read: impl Fn(i64, usize) -> Result<AudioBuffer, E>,
) -> Result<AudioBuffer, E> {
    let by = i128::from(by.0) * i128::from(sample_rate);
    let by = (by + i128::from(TICKS_PER_SECOND / 2)).div_euclid(i128::from(TICKS_PER_SECOND));
    let by = i64::try_from(by).unwrap_or(i64::MAX);
    if by == 0 || start < 0 {
        return read(start, frames);
    }
    let from = start.saturating_sub(by);
    let silent = usize::try_from(from.saturating_neg())
        .unwrap_or(0)
        .min(frames);
    if silent == 0 {
        return read(from, frames);
    }
    let mut sound = if silent == frames {
        AudioBuffer::silence(sample_rate, channels, 0)
    } else {
        read(0, frames - silent)?
    };
    for samples in &mut sound.channels {
        let _ = samples.splice(0..0, std::iter::repeat_n(0.0, silent));
    }
    Ok(sound)
}

/// Whether a pixel aspect says square pixels, or says nothing (a zero side) (M6.729).
fn is_square((width, height): (u32, u32)) -> bool {
    width == 0 || height == 0 || width == height
}

/// A Matroska file's media as long as its picture (M6.666): the media reader takes the segment's Duration, which
/// covers every track, so a file whose sound runs on after its picture (or whose header says more) made its clip
/// that much longer: a tester's two clips joined came out about five seconds longer, the picture held to the end. The
/// picture's length is read from the file's head and tail ([`crate::mkv_probe::picture_length_ns`]); it only
/// shortens, to what an MP4's or a transport stream's video gives. Anything else is left as it is.
fn picture_length(path: &Path, media: Arc<dyn MediaSource>) -> Arc<dyn MediaSource> {
    // M6.734: a file of sound alone only when it is cut short (its Duration is then the whole recording's, the
    // sound silent from the cut to there); its sound's own end is the Duration otherwise.
    if media.info().video.is_none() && !crate::mkv_probe::is_cut_short(path) {
        return media;
    }
    let Some(length_ns) = crate::mkv_probe::picture_length_ns(path) else {
        return media;
    };
    let ticks = u128::from(length_ns).saturating_mul(TICKS_PER_SECOND.unsigned_abs().into())
        / 1_000_000_000;
    let end = Tick(i64::try_from(ticks).unwrap_or(i64::MAX));
    if end.0 <= 0 || end >= media.info().duration {
        return media;
    }
    let mut info = media.info().clone();
    info.duration = end;
    Arc::new(PictureLength { media, info })
}

/// `media`, opened from the MP4 / QuickTime file `path`, as long as its picture when that ends later than the media reader
/// gives it ([`crate::file_start::pictures_end`], M6.827): the last one to three pictures were left out.
fn to_the_last_picture(path: &Path, media: Arc<dyn MediaSource>) -> Arc<dyn MediaSource> {
    if media.info().video.is_none() {
        return media;
    }
    let Some(end) = last_picture_end(path).filter(|end| *end > media.info().duration) else {
        return media;
    };
    let mut info = media.info().clone();
    info.duration = end;
    Arc::new(PictureLength { media, info })
}

/// `media`, opened from the AVI or Ogg file `path`, as long as its picture when its sound runs on after that
/// ([`crate::picture_end`], M6.859).
fn to_its_picture_end(path: &Path, media: Arc<dyn MediaSource>) -> Arc<dyn MediaSource> {
    let Some(rate) = media.info().video.as_ref().map(|video| video.frame_rate) else {
        return media;
    };
    let Some(end) = crate::picture_end::of(path, rate).filter(|end| *end < media.info().duration)
    else {
        return media;
    };
    let mut info = media.info().clone();
    info.duration = end;
    Arc::new(PictureLength { media, info })
}

/// How long the AVI or Ogg video file `path` was taken to be before M6.859, in seconds, when its sound runs on after its
/// picture: as long as the sound. `None` for a file that is as long as it was.
#[must_use]
pub fn seconds_with_the_sound_after(path: &Path) -> Option<f64> {
    const FACT: &str = "length with its sound";
    if !crate::picture_end::is_avi_or_ogg(path) {
        return None;
    }
    if let Some(Ok(known)) = crate::media_cache::fact(FACT, path).map(|known| known.parse::<f64>())
    {
        return (known > 0.0 && known.is_finite()).then_some(known);
    }
    let before = Source::open(path)
        .ok()
        .and_then(|source| source.with_the_sound)
        .map(|before| before.0 as f64 / TICKS_PER_SECOND as f64);
    crate::media_cache::remember(FACT, path, &before.unwrap_or(0.0).to_string());
    before
}

/// [`crate::file_start::pictures_end`], remembered.
fn last_picture_end(path: &Path) -> Option<Tick> {
    const FACT: &str = "pictures end";
    let end = match crate::media_cache::fact(FACT, path).map(|known| known.parse::<i64>()) {
        Some(Ok(end)) => end,
        _ => {
            // A file cut short is as long as what it holds.
            let end = crate::file_start::pictures_end(path)
                .filter(|_| !crate::cut_short::is_cut_short(path))
                .unwrap_or(0);
            crate::media_cache::remember(FACT, path, &end.to_string());
            end
        }
    };
    let ticks = i128::from(end) * i128::from(TICKS_PER_SECOND) / 1_000_000_000;
    i64::try_from(ticks).ok().filter(|end| *end > 0).map(Tick)
}

/// How long the video file `path` was taken to be before M6.827, in seconds, when that left out its last pictures
/// ([`to_the_last_picture`]); `None` for a file that is as long as it was.
#[must_use]
pub fn seconds_without_the_last_pictures(path: &Path) -> Option<f64> {
    const FACT: &str = "length before";
    let end = last_picture_end(path)?;
    if let Some(Ok(known)) = crate::media_cache::fact(FACT, path).map(|known| known.parse::<f64>())
    {
        return (known > 0.0 && known.is_finite()).then_some(known);
    }
    let before = Source::open_as_read(path)
        .ok()
        .filter(|source| source.info().video.is_some())
        .map(|source| source.info().duration)
        .filter(|before| *before < end)
        .map(|before| before.0 as f64 / TICKS_PER_SECOND as f64);
    crate::media_cache::remember(FACT, path, &before.unwrap_or(0.0).to_string());
    before
}

/// DV in a QuickTime movie that gives no shape for its pixels but square (M6.712): the media reader takes them for
/// square, which made DVCPRO HD's 16:9 picture (1 280 or 960 pixels a line) a narrow one; the DV frames' own pixel
/// aspect ratio instead ([`crate::dv_source::quicktime_pixel_aspect`]). Only a video track whose codec the media
/// reader does not know is looked at (DV is not one it knows). Anything else is left as it is.
fn dv_pixel_aspect(path: &Path, media: Arc<dyn MediaSource>) -> Arc<dyn MediaSource> {
    let Some(video) = media.info().video.as_ref() else {
        return media;
    };
    if video.par != (1, 1) || video.codec != "unknown" {
        return media;
    }
    let Some(par) = crate::dv_source::quicktime_pixel_aspect(path) else {
        return media;
    };
    let mut info = media.info().clone();
    if let Some(video) = info.video.as_mut() {
        video.par = par;
        "DV".clone_into(&mut video.codec);
    }
    Arc::new(PictureLength { media, info })
}

/// A media source with its media info changed: its length cut to its picture's ([`picture_length`],
/// [`to_its_picture_end`]), or DV's pixel aspect ratio ([`dv_pixel_aspect`]); everything else is the source's own.
struct PictureLength {
    media: Arc<dyn MediaSource>,
    info: MediaInfo,
}

impl MediaSource for PictureLength {
    fn info(&self) -> &MediaInfo {
        &self.info
    }

    fn video_frame(
        &self,
        req: FrameRequest,
    ) -> Result<Arc<VideoFrame>, filmcraft_media::MediaError> {
        self.media.video_frame(req)
    }

    fn video_frame_unturned(
        &self,
        req: FrameRequest,
    ) -> Result<(Arc<VideoFrame>, u8), filmcraft_media::MediaError> {
        self.media.video_frame_unturned(req)
    }

    fn audio(
        &self,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, filmcraft_media::MediaError> {
        self.media.audio(start, frames, sample_rate)
    }

    fn audio_stream(
        &self,
        stream: usize,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, filmcraft_media::MediaError> {
        self.media.audio_stream(stream, start, frames, sample_rate)
    }
}

/// The real timeline of an MPEG-2 video elementary stream and its media info with the real length, when its frames are
/// spaced unevenly (soft pulldown): its pictures are shown one frame apart (M6.580), and timed by the fields they
/// present (their repeat_first_field flags).
fn es_timing(media: &dyn MediaSource, path: &Path) -> Option<Timing> {
    let info = media.info();
    let video = info.video.as_ref()?;
    if !video.codec.contains("MPEG") {
        return None;
    }
    let rate = video.frame_rate;
    let pictures = pulldown::scan_elementary_stream(path).ok()??;
    let timeline = Timeline::from_fields(&pulldown::presented_fields(&pictures), rate)?;
    if !timeline.is_uneven(rate) {
        return None;
    }
    let mut info = info.clone();
    info.duration = info.duration.max(timeline.duration());
    Some(Timing {
        timeline: Some(timeline),
        info,
        lead: Tick(0),
        film_between: false,
        joined_apart: false,
    })
}

/// The real timeline of the video of a program or transport stream, and its media info (`info`) with the real length:
/// from the presentation timestamps of the frames shown (`presented`; `file` is the stream's index), when pictures at
/// its head are not shown (M6.769), or its frames are spaced unevenly (MPEG-2's soft pulldown; M6.1019: clips joined by
/// copying, unless each frame of H.264 or HEVC `is_placed` at its time already, [`crate::open_gops`]).
fn container_timing(
    info: &MediaInfo,
    file: &craft_media::mpegts::File,
    presented: &[Option<i64>],
    is_placed: bool,
) -> Option<Timing> {
    let video = info.video.as_ref()?;
    // M6.814: and film whose pictures' times the stream does not all say.
    let film = video.codec.contains("MPEG").then(|| {
        let stream = file
            .streams
            .get(file.find(craft_media::mpegts::Kind::Video, |_| true)?)?;
        let mut stamped: Vec<i64> = stream.units.iter().filter_map(|unit| unit.pts).collect();
        stamped.sort_unstable();
        pulldown::film_between_times(presented, &stamped, video.frame_rate)
    });
    let film = film.flatten();
    let film_between = film.is_some();
    let presented = film.as_deref().unwrap_or(presented);
    // M6.1086: (in a file with a gap, each was put a frame after the one before it, so all the rest were late.)
    let is_mpeg2 = video.codec.contains("MPEG");
    let ordered = crate::lost_pictures::in_order(presented).filter(|_| is_mpeg2);
    let presented = ordered.as_deref().unwrap_or(presented);
    // M6.777: the media reader counts the pictures over the time missing ones leave too. Those after a gap that is no
    // whole number of frames long are put at the nearest frame, as H.264's are.
    let mut rate = video.frame_rate;
    let mut on_frames = None;
    if let Some(times) = presented.iter().copied().collect::<Option<Vec<i64>>>()
        && let Some((own, even)) = crate::lost_pictures::rate_beside_gaps(&times)
    {
        rate = own;
        on_frames = times.first().filter(|_| even).map(|first| {
            crate::open_gops::placed(&times, own)
                .into_iter()
                .map(|frame| Some(first + crate::es_source::frame_90k(frame, (own.num, own.den))))
                .collect::<Vec<_>>()
        });
    }
    let presented = on_frames.as_deref().unwrap_or(presented);
    let first = presented.first().copied().flatten();
    // M6.769: pictures that are not shown at the head of a program or transport stream (any video codec).
    let lead = match (first, crate::leading::video_start_90k(file)) {
        (Some(first), Some(start)) => lead_of(first, start, rate),
        _ => 0,
    };
    // Soft pulldown (MPEG-2): whether the frames shown are spaced unevenly, then timed from FilmCraft's start. M6.1019:
    // and clips joined by copying: where one's sound ends a little after its picture, the next one's first frame is up to
    // a frame late, which is no picture missing ([`crate::lost_pictures`]); where it ends before it, that frame has the
    // time of the last one. FilmCraft spreads all frames of H.264 and HEVC evenly over the file, and those of MPEG-2 too
    // when two have one time: they were up to seconds beside their sound after many short clips.
    let timed = |origin: i64| {
        let apart = is_mpeg2.then(|| Timeline::from_pts_since(presented, origin));
        let joined = || Timeline::of_joined(presented, origin).filter(|_| !is_placed || is_mpeg2);
        let apart = apart.flatten().map(|timeline| (timeline, false));
        apart.or_else(|| Some((joined()?, true)))
    };
    let (timeline, joined_apart) = first
        .and_then(timed)
        .filter(|(timeline, _)| timeline.is_uneven(rate))
        .and_then(|_| timed(first? - lead))
        .unzip();
    if timeline.is_none() && lead == 0 {
        return None;
    }
    let lead = Tick(lead.saturating_mul(TICKS_PER_SECOND / 90_000));
    let mut info = info.clone();
    if let Some(video) = info.video.as_mut() {
        video.frame_rate = rate;
    }
    info.duration = match &timeline {
        Some(timeline) => info.duration.max(timeline.duration()),
        None => Tick(info.duration.0.saturating_add(lead.0)),
    };
    Some(Timing {
        timeline,
        info,
        lead,
        film_between,
        joined_apart: joined_apart.is_some_and(|apart| apart || ordered.is_some()),
    })
}

/// The most a file's first shown picture is waited for, 90 kHz: more is a broken clock.
const MAX_LEAD_90K: i64 = 10 * 90_000;

/// How much later (90 kHz) than the start of an MPEG program or transport stream's video ([`crate::leading`]) its
/// first shown frame is (M6.769, [`Timing::lead`]), when it is at least half a frame at `rate` and at most
/// [`MAX_LEAD_90K`]; otherwise 0.
fn lead_of(first: i64, start: i64, rate: filmcraft_time::FrameRate) -> i64 {
    let lead = first.saturating_sub(start);
    let frame = i128::from(rate.den) * 90_000 / i128::from(rate.num.max(1));
    if i128::from(lead) * 2 >= frame && lead <= MAX_LEAD_90K {
        lead
    } else {
        0
    }
}

fn validate_duration(duration: Tick) -> Result<(), TranscodeError> {
    if duration.0 < 0 {
        return Err(TranscodeError::Unsupported(
            "input duration is negative".to_string(),
        ));
    }

    let max_ticks = TICKS_PER_SECOND
        .checked_mul(36_000)
        .ok_or_else(|| TranscodeError::Unsupported("duration limit overflow".to_string()))?;

    if duration.0 > max_ticks {
        return Err(TranscodeError::Unsupported(
            "input duration exceeds 10 hours".to_string(),
        ));
    }

    Ok(())
}

/// `error` with the name of the file it is about, unless it has it: the media reader's own errors have none, and the
/// user was told "no suitable format reader found" of any file of the project (M6.999).
pub(crate) fn with_the_name(path: &Path, error: TranscodeError) -> TranscodeError {
    let path = path.display().to_string();
    let named = |text: String| {
        if text.contains(&path) {
            text
        } else {
            format!("{path}: {text}")
        }
    };
    match error {
        TranscodeError::Decode(text) => TranscodeError::Decode(named(text)),
        TranscodeError::Unsupported(text) => TranscodeError::Unsupported(named(text)),
        other => other,
    }
}

/// The lowest sample rate sound is taken at: no file of sound has fewer than some 4,000 samples a second.
const LOWEST_RATE: u32 = 1_000;

/// The fewest bytes a second of sound is taken with: silence takes some 20 even in FLAC, Ogg and AAC files of the
/// lowest rates.
const FEWEST_BYTES: f64 = 4.0;

/// M6.999: a sound file of `bytes` bytes whose header says next to no samples a second, or hours of sound in some
/// kilobytes, is damaged. With 1 sample a second, 96 KB of it were taken for 7 hours of sound, 5 GB as the disc's.
fn validate_sound(path: &Path, bytes: u64, info: &MediaInfo) -> Result<(), TranscodeError> {
    let Some(sound) = info.audio_streams.first() else {
        return Ok(());
    };
    if info.video.is_some() {
        return Ok(());
    }
    let says = if sound.sample_rate < LOWEST_RATE {
        format!("{} samples a second", sound.sample_rate)
    } else if info.duration.seconds() * FEWEST_BYTES > bytes as f64 && bytes > 0 {
        format!(
            "a length of {} minutes in {bytes} bytes",
            (info.duration.seconds() / 60.0).round()
        )
    } else {
        return Ok(());
    };
    Err(TranscodeError::Unsupported(format!(
        "{}: the file says its sound has {says}, so it is damaged",
        path.display()
    )))
}

#[cfg(test)]
mod tests {
    use super::{LOWEST_RATE, Source, later, lead_of, validate_sound};
    use crate::test_mkv;
    use disccraft_test_support::hostile::{for_each_damage, riff_cuts};
    use filmcraft_frame::{AudioBuffer, VideoFrame};
    use filmcraft_media::{FrameRequest, MediaError, MediaInfo, MediaSource};
    use filmcraft_time::{FrameRate, TICKS_PER_SECOND, Tick};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A reader that gives, every second time it is asked for what is shown from second 0.8 to 0.84, the next picture.
    struct TakingTurns(Arc<dyn MediaSource>, AtomicUsize);

    impl MediaSource for TakingTurns {
        fn info(&self) -> &MediaInfo {
            self.0.info()
        }

        fn video_frame(&self, mut asked: FrameRequest) -> Result<Arc<VideoFrame>, MediaError> {
            let from = TICKS_PER_SECOND / 5 * 4;
            if (from..from + TICKS_PER_SECOND / 25).contains(&asked.time.0)
                && self.1.fetch_add(1, Ordering::Relaxed) % 2 == 1
            {
                asked.time.0 += TICKS_PER_SECOND / 25;
            }
            self.0.video_frame(asked)
        }

        fn audio(&self, start: i64, frames: usize, rate: u32) -> Result<AudioBuffer, MediaError> {
            self.0.audio(start, frames, rate)
        }
    }

    /// M6.1071: the media reader keeps the pictures of a Matroska file by their times and decodes ahead: of two that have
    /// the same time it gave now the one, now the other, so that a title converted again was not the same video.
    #[test]
    fn two_pictures_of_one_time_do_not_take_turns() {
        let dir = disccraft_test_support::TempDir::new("taking-turns").unwrap();
        let path = dir.join("joined.mkv");
        let frames = (0..50u8).map(|at| test_mkv::png(&[at * 5; 6])).collect();
        let bytes = test_mkv::file(&test_mkv::Spec {
            frames,
            // (The second clip starts on the last picture of the first.)
            shown: |at| test_mkv::every_40_ms(if at > 20 { at - 1 } else { at }),
            sound_ms: 2000,
            cluster_ms: 0,
            duration_ms: 1960.0,
            tail: Vec::new(),
        });
        std::fs::write(&path, bytes).unwrap();
        let mut source = Source::open(&path).unwrap().with_same_times();
        source.media = Arc::new(TakingTurns(source.media, AtomicUsize::new(0)));
        let shown = |at: i64| {
            let time = Tick(TICKS_PER_SECOND / 50 * (2 * at + 1));
            crate::picture::rgb_frame_at(&source, time).unwrap()
        };
        let first = shown(20);
        for _ in 0..5 {
            assert!(shown(20) == first);
        }
        assert!(shown(19) != first && shown(21) != first);

        // So it is with a moving thumbnail of a menu.
        let reader = crate::FrameReader::open(&path).unwrap();
        let mut reader = reader.on_a_disc_of((25, 1)).with_same_times();
        reader.source.media = Arc::new(TakingTurns(reader.source.media, AtomicUsize::new(0)));
        let shown = |at: i64| {
            let time = (2 * at + 1) as f64 / 50.0;
            reader.pictures(&[time], (2, 1)).remove(0).unwrap()
        };
        let first = shown(20);
        for _ in 0..5 {
            assert!(shown(20) == first);
        }
        assert!(shown(19) != first && shown(21) != first);
    }

    /// A WAV file of 800 mono 16-bit samples, `rate` a second.
    fn wav(rate: u32) -> Vec<u8> {
        let sound: Vec<u8> = (0..800i16).flat_map(|at| (at * 40).to_le_bytes()).collect();
        let mut file = b"RIFF".to_vec();
        file.extend(1_636u32.to_le_bytes());
        file.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        file.extend(rate.to_le_bytes());
        file.extend((rate * 2).to_le_bytes());
        file.extend(b"\x02\0\x10\0data");
        file.extend(1_600u32.to_le_bytes());
        file.extend(sound);
        file
    }

    /// The same sound in an AIFF file, 8,000 a second (its rate an 80-bit floating-point number).
    fn aiff() -> Vec<u8> {
        let sound: Vec<u8> = (0..800i16).flat_map(|at| (at * 40).to_be_bytes()).collect();
        let mut file = b"FORM\0\0\x06\x6EAIFFCOMM\0\0\0\x12\0\x01\0\0\x03\x20\0\x10".to_vec();
        file.extend([0x40, 0x0B, 0xFA, 0, 0, 0, 0, 0, 0, 0]);
        file.extend(b"SSND\0\0\x06\x48\0\0\0\0\0\0\0\0");
        file.extend(sound);
        file
    }

    /// A file put together of `parts`, and where each starts.
    fn of_parts(parts: &[&[u8]]) -> (Vec<u8>, Vec<usize>) {
        let mut file = Vec::new();
        let mut starts = Vec::new();
        for part in parts {
            starts.push(file.len());
            file.extend_from_slice(part);
        }
        (file, starts)
    }

    /// The same sound (but for the coarser IMA ADPCM) in the other containers of sound: the file, its name and where its
    /// parts start.
    fn other_sounds() -> Vec<(&'static str, (Vec<u8>, Vec<usize>))> {
        let samples = || (0..800i16).map(|at| at * 40);
        let little: Vec<u8> = samples().flat_map(i16::to_le_bytes).collect();
        let big: Vec<u8> = samples().flat_map(i16::to_be_bytes).collect();
        let format = b"\x01\0\x01\0\x40\x1F\0\0\x80\x3E\0\0\x02\0\x10\0";
        let long = |size: u64| size.to_le_bytes();
        // Wave64: every chunk a GUID, and its size with its head.
        let end = [
            0xF3, 0xAC, 0xD3, 0x11, 0x8C, 0xD1, 0, 0xC0, 0x4F, 0x8E, 0xDB, 0x8A,
        ];
        let riff = [
            0x2E, 0x91, 0xCF, 0x11, 0xA5, 0xD6, 0x28, 0xDB, 0x04, 0xC1, 0, 0,
        ];
        let riff = [&b"riff"[..], &riff, &long(1_704), b"wave", &end].concat();
        let chunk = |name: &[u8; 4], body: &[u8]| {
            let size = long(24 + body.len() as u64);
            [&name[..], &end, &size, body].concat()
        };
        let wave64 = of_parts(&[&riff, &chunk(b"fmt ", format), &chunk(b"data", &little)]);
        // BW64: the sizes are in its first chunk.
        let sizes = [long(1_672), long(1_600), long(800)].concat();
        let bw64 = of_parts(&[
            b"BW64\xFF\xFF\xFF\xFFWAVE",
            &[&b"ds64\x1C\0\0\0"[..], &sizes, &[0; 4]].concat(),
            &[&b"fmt \x10\0\0\0"[..], format].concat(),
            &[&b"data\xFF\xFF\xFF\xFF"[..], &little].concat(),
        ]);
        let au = of_parts(&[
            b".snd\0\0\0\x18\0\0\x06\x40\0\0\0\x03\0\0\x1F\x40\0\0\0\x01",
            &big,
        ]);
        let rate = [0x40, 0x0B, 0xFA, 0, 0, 0, 0, 0, 0, 0];
        let aiff_c = |frames: u32, coding: &[u8; 4], sound: &[u8]| {
            let common = [
                &b"COMM\0\0\0\x18\0\x01"[..],
                &frames.to_be_bytes(),
                b"\0\x10",
                &rate,
                coding,
                b"\0\0",
            ]
            .concat();
            let size = (sound.len() as u32 + 8).to_be_bytes();
            let sound = [&b"SSND"[..], &size, &[0; 8], sound].concat();
            let length = (4 + 12 + common.len() + sound.len()) as u32;
            of_parts(&[
                &[&b"FORM"[..], &length.to_be_bytes(), b"AIFC"].concat(),
                b"FVER\0\0\0\x04\xA2\x80\x51\x40",
                &common,
                &sound,
            ])
        };
        // Packets of 64 samples: silence but for how each starts.
        let packets: Vec<u8> = (0..13u8)
            .flat_map(|at| [&[at, 0x80][..], &[0; 32]].concat())
            .collect();
        let description = [
            &8_000f64.to_be_bytes()[..],
            b"lpcm\0\0\0\0\0\0\0\x02\0\0\0\x01\0\0\0\x01\0\0\0\x10",
        ]
        .concat();
        let caf = of_parts(&[
            b"caff\0\x01\0\0",
            &[&b"desc\0\0\0\0\0\0\0\x20"[..], &description].concat(),
            &[&b"data\0\0\0\0\0\0\x06\x44\0\0\0\0"[..], &big].concat(),
        ]);
        vec![
            ("a.w64", wave64),
            ("b.wav", bw64),
            ("a.au", au),
            ("a.aifc", aiff_c(800, b"NONE", &big)),
            ("b.aifc", aiff_c(13, b"ima4", &packets)),
            ("a.caf", caf),
        ]
    }

    /// M6.999: a sound file whose header is damaged to 1 sample a second is refused, with its name and what is
    /// wrong: its 800 samples were 13 minutes of sound (96 KB of them 7 hours, 5 GB on the disc). The lowest real
    /// rates are taken.
    #[test]
    fn sound_of_next_to_no_samples_a_second_is_refused() -> Result<(), Box<dyn std::error::Error>> {
        let folder = disccraft_test_support::TempDir::new("sound-rate")?;
        let opened = |rate: u32| {
            let path = folder.path().join(format!("at {rate}.wav"));
            std::fs::write(&path, wav(rate)).unwrap();
            Source::open_audio(&path).map(|source| source.info().duration.seconds())
        };
        for rate in [1, 256, LOWEST_RATE - 1] {
            let error = opened(rate).unwrap_err().to_string();
            assert!(
                error.contains(&format!("at {rate}.wav"))
                    && error.contains(&format!("{rate} samples a second")),
                "{error}"
            );
        }
        for rate in [4_000, 8_000, 48_000] {
            let seconds = opened(rate)?;
            assert!(
                (seconds - 800.0 / f64::from(rate)).abs() < 0.001,
                "{seconds}"
            );
        }

        // An M4A file of 9 KB whose movie clock is damaged to 1 tick a second: 400 minutes. Silence is many bytes
        // more, also in the formats that pack it best.
        let path = folder.path().join("at 8000.wav");
        let mut info = Source::open_audio(&path)?.info().clone();
        info.duration = Tick(24_000 * crate::TICKS_PER_SECOND);
        let error = validate_sound(&path, 9_312, &info).unwrap_err().to_string();
        assert!(
            error.contains("at 8000.wav") && error.contains("400 minutes in 9312 bytes"),
            "{error}"
        );
        assert!(validate_sound(&path, 24_000 * 20, &info).is_ok());
        Ok(())
    }

    /// M6.999: a damaged WAV or AIFF file opens or is refused with its name, and is never longer than its bytes can
    /// be at the lowest rate. (An AIFF file of 0 samples a second was a panic.) M6.1042: so are the other containers of
    /// sound, and what opens is read without a panic.
    #[test]
    fn damaged_sound_files_are_refused_or_as_long_as_their_bytes()
    -> Result<(), Box<dyn std::error::Error>> {
        let folder = disccraft_test_support::TempDir::new("damaged-sound")?;
        let plain = [("a.wav", wav(8_000)), ("a.aiff", aiff())];
        let plain = plain.map(|(name, file)| {
            let cuts = riff_cuts(&file);
            (name, (file, cuts))
        });
        for (name, (file, cuts)) in plain.into_iter().chain(other_sounds()) {
            let path = folder.path().join(name);
            std::fs::write(&path, &file)?;
            let whole = Source::open_file(&path)?;
            let seconds = whole.info().duration.seconds();
            assert!((seconds - 0.1).abs() < 0.005, "{name}: {seconds} s");
            // Each fifth of some 1,000 cases.
            let mut seen = 0usize;
            for_each_damage(&file, &cuts, 24, |what, damaged| {
                seen += 1;
                if !seen.is_multiple_of(5) {
                    return;
                }
                std::fs::write(&path, damaged).unwrap();
                match Source::open_file(&path) {
                    Ok(source) => {
                        let seconds = source.info().duration.seconds();
                        let most = damaged.len() as f64 * 8.0 / f64::from(LOWEST_RATE);
                        assert!(seconds <= most, "{name}, {what}: {seconds} s");
                        for start in [0, 700] {
                            let _ = source.media().audio(start, 200, 48_000);
                        }
                    }
                    Err(error) => {
                        let error = error.to_string();
                        assert!(error.contains(name), "{name}, {what}: {error}");
                    }
                }
            });
        }
        Ok(())
    }

    /// M6.1043: the track of a file's second sound plays the first of a file that has one only, which was refused.
    #[test]
    fn a_file_with_fewer_sounds_plays_its_first() -> Result<(), Box<dyn std::error::Error>> {
        let folder = disccraft_test_support::TempDir::new("fewer-sounds")?;
        let path = folder.path().join("a.wav");
        std::fs::write(&path, wav(8_000))?;
        let made = |stream: usize| -> Result<Vec<u8>, Box<dyn std::error::Error>> {
            let out = folder.path().join(format!("{stream}.wav"));
            let fold = crate::Fold::Stereo;
            let _ = crate::transcode_audio_stream(&path, stream, &out, None, fold)?;
            Ok(std::fs::read(&out)?)
        };
        assert_eq!(made(1)?, made(0)?);
        assert!(crate::AudioReader::open_stream(&path, 2).is_ok());
        Ok(())
    }

    /// M6.774: ten samples (1 to 10, at ten a second) heard half a second later, half a second earlier, and as they
    /// are.
    #[test]
    fn sound_is_moved_later_and_earlier() {
        let read = |start: i64, frames: usize| -> Result<AudioBuffer, ()> {
            let mut sound = AudioBuffer::silence(10, 2, frames);
            for samples in &mut sound.channels {
                for (at, sample) in (start..).zip(samples.iter_mut()) {
                    if (0..10).contains(&at) {
                        *sample = (at + 1) as f32;
                    }
                }
            }
            Ok(sound)
        };
        let half = crate::TICKS_PER_SECOND / 2;
        let heard = |by: i64, start: i64, frames: usize| {
            let sound = later(Tick(by), (start, frames, 10), 2, read).unwrap();
            let [left, right]: [Vec<f32>; 2] = sound.channels.try_into().unwrap();
            assert_eq!(left, right);
            left
        };
        assert_eq!(heard(half, 0, 3), [0.0; 3]);
        assert_eq!(heard(half, 3, 4), [0.0, 0.0, 1.0, 2.0]);
        assert_eq!(heard(half, 13, 3), [9.0, 10.0, 0.0]);
        assert_eq!(heard(-half, 0, 3), [6.0, 7.0, 8.0]);
        assert_eq!(heard(-half, 3, 4), [9.0, 10.0, 0.0, 0.0]);
        assert_eq!(heard(0, 0, 2), [1.0, 2.0]);
    }

    /// M6.769: the two B pictures before an open GOP's I picture, half a GOP of seconds, and what is not that: less
    /// than half a frame, a time before the start, more than ten seconds (a broken clock).
    #[test]
    fn leading_pictures_give_the_lead() {
        let rate = FrameRate {
            num: 30_000,
            den: 1001,
        };
        assert_eq!(lead_of(106_006, 100_000, rate), 6006);
        assert_eq!(lead_of(101_502, 100_000, rate), 1502);
        assert_eq!(lead_of(101_500, 100_000, rate), 0);
        assert_eq!(lead_of(100_000, 100_000, rate), 0);
        assert_eq!(lead_of(99_000, 100_000, rate), 0);
        assert_eq!(lead_of(1_000_000, 100_000, rate), 900_000);
        assert_eq!(lead_of(1_000_001, 100_000, rate), 0);
        assert_eq!(lead_of(i64::MAX, i64::MIN, rate), 0);
    }
}
