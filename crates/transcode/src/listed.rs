//! The sound streams of a transport stream that the media reader passes over and DiscCraft uses, listed behind those it
//! reads (M6.1040), so that the streams of projects made before keep their numbers: DTS, which goes on a disc as it is and
//! is not decoded ([`crate::dts`]), and the Dolby Digital beside Dolby TrueHD, which is ([`crate::true_hd_ac3`], M6.1072).

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use filmcraft_frame::{AudioBuffer, VideoFrame};
use filmcraft_media::{AudioStreamInfo, FrameRequest, MediaError, MediaInfo, MediaSource};

use crate::dts::Container;
use crate::placed_sound::PlacedSound;
use crate::undecoded::{Carried, listed_sound};

/// `media`, the file at `path` as the media reader reads it, with the sound streams of a transport stream that only
/// DiscCraft uses listed behind its own; `media` itself when there are none.
pub(crate) fn listed(path: &Path, media: Arc<dyn MediaSource>) -> Arc<dyn MediaSource> {
    if Container::of(path) != Some(Container::Transport) {
        return media;
    }
    let own = listed_sound(path);
    if own.is_empty() {
        return media;
    }
    let mut info = media.info().clone();
    // (Of a Blu-ray's clip without other sound the reader lists its DTS, which it does not decode.)
    let is_undecoded = |stream: &AudioStreamInfo| {
        let codec = stream.codec.to_ascii_lowercase();
        codec.contains("dts") || codec.contains("truehd")
    };
    if info.audio_streams.iter().all(is_undecoded) {
        info.audio_streams.clear();
    }
    let read = info.audio_streams.len();
    let streams = own.iter().map(|(_, sound)| {
        let (sample_rate, channels, codec) = match sound {
            Carried::Dts(sound) => (sound.form.sample_rate, sound.form.channels, "DTS"),
            Carried::Ac3(sound) => (sound.sample_rate, sound.channels, "AC-3"),
        };
        AudioStreamInfo {
            sample_rate,
            channels: u32::from(channels),
            codec: codec.into(),
            bits_per_sample: None,
        }
    });
    info.audio_streams.extend(streams);
    Arc::new(Listed {
        path: path.to_path_buf(),
        media,
        info,
        read,
        own: own
            .into_iter()
            .map(|(pid, sound)| Own {
                pid,
                sound,
                placed: OnceLock::new(),
            })
            .collect(),
    })
}

/// A media source with sound streams listed behind those it reads.
struct Listed {
    path: PathBuf,
    media: Arc<dyn MediaSource>,
    info: MediaInfo,
    /// How many it reads.
    read: usize,
    own: Vec<Own>,
}

/// A stream that the media source does not read.
struct Own {
    pid: u16,
    sound: Carried,
    /// Its sound, once it was asked for.
    placed: OnceLock<Option<PlacedSound>>,
}

impl Listed {
    /// The stream `stream`, when it is not one the media source reads.
    fn own(&self, stream: usize) -> Result<Option<&PlacedSound>, MediaError> {
        let Some(number) = stream.checked_sub(self.read) else {
            return Ok(None);
        };
        let own = self.own.get(number).ok_or(MediaError::NoStream("audio"))?;
        if matches!(own.sound, Carried::Dts(_)) {
            let message = "DTS sound is not decoded".to_owned();
            return Err(MediaError::Unsupported(message));
        }
        let placed = own
            .placed
            .get_or_init(|| crate::true_hd_ac3::placed(&self.path, own.pid));
        let message = || "its Dolby Digital cannot be taken out".to_owned();
        placed
            .as_ref()
            .ok_or_else(|| MediaError::Unsupported(message()))
            .map(Some)
    }
}

impl MediaSource for Listed {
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
        match self.own(0)? {
            Some(sound) => sound.audio(start, frames, sample_rate),
            None => self.media.audio(start, frames, sample_rate),
        }
    }

    fn audio_stream(
        &self,
        stream: usize,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, MediaError> {
        match self.own(stream)? {
            Some(sound) => sound.audio(start, frames, sample_rate),
            None => self.media.audio_stream(stream, start, frames, sample_rate),
        }
    }
}
