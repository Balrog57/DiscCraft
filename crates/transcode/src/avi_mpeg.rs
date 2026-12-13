//! MPEG-1 / MPEG-2 video in an AVI (M6.417): what some capture cards and converters wrote (`mpg2`, `MMES`, …). The
//! media reader lists such a stream but has no decoder for it in an AVI. Its chunks are the elementary stream cut into
//! pictures, so they are read one after another as one elementary stream ([`Chunks`], nothing copied) by the media
//! reader's MPEG reader, and the sound comes from the media reader's AVI reader.

use std::sync::Arc;

use filmcraft_frame::{AudioBuffer, VideoFrame};
use filmcraft_media::reader::SharedReader;
use filmcraft_media::{FrameRequest, MediaError, MediaInfo, MediaSource};

use crate::TranscodeError;
use crate::avi::{Stream, upper};
use crate::own_sound::Chunks;

/// Whether an AVI stream is MPEG-1 or MPEG-2 video by its handler or compression code.
fn is_mpeg_stream(stream: &Stream) -> bool {
    let mpeg = |code: &[u8; 4]| {
        matches!(
            &upper(code),
            b"MPG2" | b"MPG1" | b"MPEG" | b"MMES" | b"MP2V" | b"M2V1"
        )
    };
    &stream.kind == b"vids" && (mpeg(&stream.handler) || mpeg(&stream.compression))
}

/// Whether `head` (the start of a file) is an AVI with an MPEG video stream among the stream headers it holds.
pub(crate) fn is_mpeg_avi(head: &[u8]) -> bool {
    crate::avi::head_has_stream(head, is_mpeg_stream)
}

/// The MPEG video of an AVI and its sound.
struct AviMpeg {
    info: MediaInfo,
    video: Arc<dyn MediaSource>,
    sound: Option<Arc<dyn MediaSource>>,
}

/// Opens the AVI `reader` (whose first bytes are `head`) when its video is MPEG: `None` otherwise.
///
/// # Errors
/// When it is, but its video cannot be read as MPEG.
pub(crate) fn open(
    name: &str,
    reader: &SharedReader,
    head: &[u8],
) -> Result<Option<Arc<dyn MediaSource>>, TranscodeError> {
    if !is_mpeg_avi(head) {
        return Ok(None);
    }
    let Some(avi) = crate::avi::read_avi(reader) else {
        return Ok(None);
    };
    let Some(number) = avi.streams.iter().position(is_mpeg_stream) else {
        return Ok(None);
    };
    let chunks: SharedReader = Arc::new(Chunks::new(reader.clone(), avi.chunks(reader, number)));
    let video: Arc<dyn MediaSource> = Arc::new(
        filmcraft_codecs::MpegSource::open_reader(name, chunks)
            .map_err(|error| TranscodeError::Decode(format!("{name}: {error}")))?,
    );
    let sound: Option<Arc<dyn MediaSource>> = if avi.has(b"auds") {
        filmcraft_codecs::AviSource::open_reader(name, reader.clone())
            .ok()
            .filter(|source| !source.info().audio_streams.is_empty())
            .map(|source| Arc::new(source) as Arc<dyn MediaSource>)
    } else {
        None
    };
    let mut info = video.info().clone();
    info.name = name.to_owned();
    info.container = "AVI".to_owned();
    info.audio_streams = sound
        .as_ref()
        .map(|sound| sound.info().audio_streams.clone())
        .unwrap_or_default();
    info.file_size = Some(reader.len());
    Ok(Some(Arc::new(AviMpeg { info, video, sound })))
}

impl MediaSource for AviMpeg {
    fn info(&self) -> &MediaInfo {
        &self.info
    }

    fn video_frame(&self, req: FrameRequest) -> Result<Arc<VideoFrame>, MediaError> {
        self.video.video_frame(req)
    }

    fn audio(
        &self,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, MediaError> {
        match &self.sound {
            Some(sound) => sound.audio(start, frames, sample_rate),
            None => Err(MediaError::NoStream("audio")),
        }
    }

    fn audio_stream(
        &self,
        stream: usize,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, MediaError> {
        match &self.sound {
            Some(sound) => sound.audio_stream(stream, start, frames, sample_rate),
            None => Err(MediaError::NoStream("audio")),
        }
    }
}
