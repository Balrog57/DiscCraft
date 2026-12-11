use std::path::Path;
use std::sync::Arc;

use filmcraft_codecs::MpegSource;
use filmcraft_codecs::{openers, reader_openers};
use filmcraft_frame::{AudioBuffer, VideoFrame};
use filmcraft_media::reader::{FileReader, open_reader};
use filmcraft_media::{FrameRequest, MediaInfo, MediaSource, SharedReader};
use filmcraft_time::Tick;

use crate::pulldown::{self, Timeline};
use crate::{TICKS_PER_SECOND, TranscodeError, io_error};

/// Opened FilmCraft media source with DVD-oriented validation. Cheap to clone: one opened file is shared by
/// everything that asks for it (`crate::media_cache`).
#[derive(Clone)]
pub(crate) struct Source {
    media: Arc<dyn MediaSource>,
    /// The real display times of MPEG-2 video whose frames FilmCraft spaces evenly but the stream does not (soft
    /// pulldown), with the media info corrected to its real length; `None` for everything else.
    timing: Option<Arc<(Timeline, MediaInfo)>>,
    /// The file, to find the pixel aspect ratio the project chose for it (`crate::pixel_aspect`).
    path: Arc<std::path::PathBuf>,
    /// The sound stream [`Source::audio`] reads (M6.418): 0 the file's first.
    stream: usize,
}

/// A time this near (in 256ths of a frame) to a frame shows that frame alone when frames are blended.
const BLEND_EDGE: u32 = 32;

impl Source {
    /// Open a media file and require a bounded-duration video stream.
    pub(crate) fn open(path: &Path) -> Result<Self, TranscodeError> {
        let source = Self::open_media(path)?;

        if source.media.info().video.is_none() {
            return Err(TranscodeError::Unsupported(
                "input has no video stream".to_string(),
            ));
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
            return Err(TranscodeError::Unsupported(
                "input has no video stream".to_string(),
            ));
        }
        Ok(source)
    }

    /// Open a media file and require a bounded-duration audio stream.
    pub(crate) fn open_audio(path: &Path) -> Result<Self, TranscodeError> {
        let source = Self::open_media(path)?;

        if source.media.info().audio_streams.is_empty() {
            return Err(TranscodeError::Unsupported(
                "input has no audio stream".to_string(),
            ));
        }

        Ok(source)
    }

    /// [`Source::open_audio`], or when the media reader cannot open a transport stream (interlaced H.264), the
    /// sound taken out of it (M6.366). Not for opening a file ahead (`crate::media_cache::warm`): that its
    /// pictures cannot be read must stay known.
    pub(crate) fn open_audio_or_extracted(path: &Path) -> Result<Self, TranscodeError> {
        match Self::open_audio(path) {
            Ok(source) => Ok(source),
            Err(error) => match crate::ts_audio::extracted(path) {
                Some(audio) => Self::open_audio(&audio),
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
            Some(timing) => &timing.1,
            None => self.media.info(),
        }
    }

    /// The source has a known uneven video timeline (for example, MPEG soft pulldown).
    pub(crate) fn has_uneven_video_timing(&self) -> bool {
        self.timing.is_some()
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

    /// This source reading sound stream `stream` (0: the first) instead.
    pub(crate) fn with_stream(mut self, stream: usize) -> Self {
        self.stream = stream;
        self
    }

    /// How many sound streams the file has.
    pub(crate) fn audio_streams(&self) -> usize {
        self.media.info().audio_streams.len()
    }

    /// Request one decoded video frame at `time`.
    pub(crate) fn video_frame(&self, time: Tick) -> Result<Arc<VideoFrame>, TranscodeError> {
        // With a timeline: the frame showing at `time`, asked for where FilmCraft's even spacing puts it.
        let time = match (&self.timing, self.media.info().video.as_ref()) {
            (Some(timing), Some(video)) => {
                let frame = i64::try_from(timing.0.frame_at(time)).unwrap_or(i64::MAX);
                video.frame_rate.tick_of(frame)
            }
            _ => time,
        };
        let frame = self
            .media
            .video_frame(FrameRequest::full(time))
            .map_err(|error| TranscodeError::Decode(error.to_string()))?;
        // Interpret Footage: the pixels are as wide as the project says, not as the file does. M6.729: else as the file
        // says when the picture itself says nothing: a codec with no shape of its own in its pictures (VP8, VP9, AV1,
        // ProRes, DNxHD, Motion JPEG, PNG, FFV1, uncompressed) is decoded with square pixels, though a MOV's `pasp` or
        // a Matroska track's display size gives another (as ffmpeg takes it). The thumbnails, the monitor and the
        // conversion drew a 4:3 SD picture of such a file as if it were 3:2, with black bars above and below.
        let aspect = crate::pixel_aspect::chosen_pixel_aspect(&self.path).or_else(|| {
            let file = self.media.info().video.as_ref()?.par;
            (is_square(frame.par) && !is_square(file)).then_some(file)
        });
        Ok(match aspect {
            Some(aspect) if aspect != frame.par => {
                let mut frame = (*frame).clone();
                frame.par = aspect;
                Arc::new(frame)
            }
            _ => frame,
        })
    }

    /// Where `time` falls between two of the video's frames (Encore's frame blending, M6.327): the time of the
    /// frame after it and how near it is to that one, in 256ths. `None` when it is (within an eighth of a frame)
    /// on a frame, past the last, or the frames are not evenly spaced (soft pulldown).
    pub(crate) fn between(&self, time: Tick) -> Option<(Tick, u32)> {
        if self.timing.is_some() {
            return None;
        }
        let rate = self.media.info().video.as_ref()?.frame_rate;
        let index = rate.frame_at(time);
        let (before, after) = (rate.tick_of(index), rate.tick_of(index.checked_add(1)?));
        let span = after.0.checked_sub(before.0).filter(|span| *span > 0)?;
        if after.0 >= self.info().duration.0 {
            return None;
        }
        let into = time.0.checked_sub(before.0)?;
        let weight = u32::try_from(i128::from(into) * 256 / i128::from(span)).ok()?;
        (BLEND_EDGE..=256 - BLEND_EDGE)
            .contains(&weight)
            .then_some((after, weight))
    }

    /// Request decoded audio starting at `start` sample frames.
    pub(crate) fn audio(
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

    fn open_file(path: &Path) -> Result<Self, TranscodeError> {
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

        // MPEG program, transport and video elementary streams: opened as FilmCraft's reader opener does, keeping
        // the source's own type for its timestamps. DV (a raw DV file, or an AVI of DV) is decoded here (M6.410).
        let (media, timing): (Arc<dyn MediaSource>, _) =
            if let Some(dv) = crate::dv_source::open(name, path, &reader, &head)? {
                (Arc::new(dv), None)
            } else if let Some(mpeg) = crate::avi_mpeg::open(name, &reader, &head)? {
                // MPEG video in an AVI (M6.417).
                (mpeg, None)
            } else if let Some(es) = crate::es_source::open(name, path, &reader, &head)? {
                // An HD Blu-ray clip's encode in the build's cache, with its index beside it (M6.573); an MPEG-2
                // video elementary stream, read a picture at a time (M6.580) and timed by its pulldown as before.
                let timing = es_timing(&*es, path);
                (es, timing)
            } else if let Some(sound) = crate::sound_file::open(name, path, &head) {
                // AIFF, AAC, MPEG audio, AC-3, FLAC and Ogg sound, read a block at a time instead of decoded whole
                // (M6.583).
                (sound, None)
            } else if filmcraft_codecs::mpeg::sniff(&head) {
                let mpeg = MpegSource::open_reader(name, reader)
                    .map_err(|error| TranscodeError::Decode(error.to_string()))?;
                let timing = mpeg_timing(&mpeg, path);
                (Arc::new(mpeg), timing)
            } else {
                let reader_openers = reader_openers();
                let extra = openers();
                let media = match open_reader(name, reader.clone(), &reader_openers, &extra) {
                    // An AVI, a Matroska or an Ogg file whose video DiscCraft decodes itself (M6.561, M6.567).
                    Ok(media) => crate::own_source::with_own_video(&reader, &head, media)?,
                    // An Ogg file of Theora video and no sound, which the media reader does not open (M6.567).
                    Err(error) => crate::own_source::alone(&reader, &head, name)?
                        .ok_or_else(|| TranscodeError::Decode(error.to_string()))?,
                };
                // M6.732: an MP4 / QuickTime file cut short, as long as the samples it holds.
                let media = crate::cut_short::as_held(path, media);
                (picture_length(path, dv_pixel_aspect(path, media)), None)
            };

        let source = Self {
            media,
            timing: timing.map(Arc::new),
            path: Arc::new(std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())),
            stream: 0,
        };
        validate_duration(source.info().duration)?;
        Ok(source)
    }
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

/// A media source with its media info changed: its length cut to its picture's ([`picture_length`]), or DV's pixel
/// aspect ratio ([`dv_pixel_aspect`]); everything else is the source's own.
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

/// The real timeline of an MPEG source's MPEG-2 video and its media info with the real length, when its frames are
/// spaced unevenly (soft pulldown): from the presentation timestamps of a program or transport stream, or the
/// repeat_first_field flags of an elementary stream.
/// [`mpeg_timing`] of an MPEG-2 video elementary stream opened by [`crate::es_source`] (M6.580): its pictures shown one
/// frame apart, timed by the fields they present when that is uneven (pulldown).
fn es_timing(media: &dyn MediaSource, path: &Path) -> Option<(Timeline, MediaInfo)> {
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
    Some((timeline, info))
}

fn mpeg_timing(mpeg: &MpegSource, path: &Path) -> Option<(Timeline, MediaInfo)> {
    let info = mpeg.info();
    let video = info.video.as_ref()?;
    if !video.codec.contains("MPEG") {
        return None;
    }
    let rate = video.frame_rate;
    let timeline = if mpeg.file().is_some() {
        Timeline::from_pts(&mpeg.video_pts())?
    } else {
        let pictures = pulldown::scan_elementary_stream(path).ok()??;
        Timeline::from_fields(&pulldown::presented_fields(&pictures), rate)?
    };
    if !timeline.is_uneven(rate) {
        return None;
    }
    let mut info = info.clone();
    info.duration = info.duration.max(timeline.duration());
    Some((timeline, info))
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
