//! M6.959: pictures a file says are shown mirrored (an MP4 or QuickTime file by its track's matrix, as a phone's front
//! camera may write it, a Matroska file by its track's projection): the media reader turns pictures but shows mirrored
//! ones as they are coded, and so writing was backwards in the monitor and on the disc. They are mirrored here, behind
//! the reader, for everything that asks for a picture.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use filmcraft_frame::{AudioBuffer, Chroma, PixelData, VideoFrame};
use filmcraft_media::{FrameRequest, MediaError, MediaInfo, MediaSource};

use crate::resample::in_rows;
use crate::turned::{Mirror, mirror_of};

/// `media`, the file at `path` opened, with its pictures as the file says they are shown.
pub(crate) fn as_shown(path: &Path, media: Arc<dyn MediaSource>) -> Arc<dyn MediaSource> {
    if media.info().video.is_none() {
        return media;
    }
    let Some(mirror) = mirror_of(path) else {
        return media;
    };
    let mut info = media.info().clone();
    if let Some(video) = info.video.as_mut().filter(|_| mirror.swaps_sides()) {
        std::mem::swap(&mut video.width, &mut video.height);
        video.par = (video.par.1, video.par.0);
    }
    Arc::new(Mirrored {
        media,
        info,
        mirror,
        made: Mutex::default(),
    })
}

/// A reader's picture and the same one mirrored.
type Made = (Arc<VideoFrame>, Arc<VideoFrame>);

/// A source whose pictures are shown mirrored.
struct Mirrored {
    media: Arc<dyn MediaSource>,
    info: MediaInfo,
    mirror: Mirror,
    /// The last two pictures: one that is asked for again (shown for several of a disc's frames) is the same one.
    made: Mutex<[Option<Made>; 2]>,
}

impl MediaSource for Mirrored {
    fn info(&self) -> &MediaInfo {
        &self.info
    }

    fn video_frame(&self, request: FrameRequest) -> Result<Arc<VideoFrame>, MediaError> {
        let frame = self.media.video_frame(request)?;
        let made = || self.made.lock().unwrap_or_else(PoisonError::into_inner);
        let known = |made: &[Option<Made>; 2]| {
            let mut made = made.iter().flatten();
            let known = made.find(|(coded, _)| Arc::ptr_eq(coded, &frame));
            known.map(|(_, mirrored)| Arc::clone(mirrored))
        };
        if let Some(mirrored) = known(&made()) {
            return Ok(mirrored);
        }
        // Nothing is held meanwhile: the rows are shared out on the pool of threads, and one that waits for the others' may
        // take up another conversion's picture of this video. It waited for itself (M6.1106).
        let mirrored = Arc::new(mirrored(&frame, self.mirror));
        let mut made = made();
        made.swap(0, 1);
        if let Some(slot) = made.first_mut() {
            *slot = Some((frame, Arc::clone(&mirrored)));
        }
        Ok(mirrored)
    }

    fn audio(
        &self,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, MediaError> {
        self.media.audio(start, frames, sample_rate)
    }

    fn audio_stream(
        &self,
        stream: usize,
        start: i64,
        frames: usize,
        sample_rate: u32,
    ) -> Result<AudioBuffer, MediaError> {
        self.media.audio_stream(stream, start, frames, sample_rate)
    }
}

/// `frame` mirrored.
fn mirrored(frame: &VideoFrame, mirror: Mirror) -> VideoFrame {
    let size = (frame.width as usize, frame.height as usize);
    let sides = mirror.swaps_sides();
    // Chroma of half the luma's width and its whole height has no name on its side: it is made as large as the luma.
    let planar = |chroma: Chroma| {
        let (across, down) = chroma.shifts();
        let small = (size.0.div_ceil(1 << across), size.1.div_ceil(1 << down));
        if sides && across != down {
            (Chroma::C444, small, (across, down))
        } else {
            (chroma, small, (0, 0))
        }
    };
    let data = match &frame.data {
        PixelData::Yuv8 {
            planes: [y, u, v],
            chroma,
            alpha,
        } => {
            let (chroma, small, larger) = planar(*chroma);
            let of = |plane: &[u8], size, larger| {
                Arc::new(mirrored_plane::<u8, 1>(plane, size, mirror, larger))
            };
            PixelData::Yuv8 {
                planes: [
                    of(y, size, (0, 0)),
                    of(u, small, larger),
                    of(v, small, larger),
                ],
                chroma,
                alpha: alpha.as_ref().map(|alpha| of(alpha, size, (0, 0))),
            }
        }
        PixelData::Yuv16 {
            planes: [y, u, v],
            chroma,
            bits,
            alpha,
        } => {
            let (chroma, small, larger) = planar(*chroma);
            let of = |plane: &[u16], size, larger| {
                Arc::new(mirrored_plane::<u16, 1>(plane, size, mirror, larger))
            };
            PixelData::Yuv16 {
                planes: [
                    of(y, size, (0, 0)),
                    of(u, small, larger),
                    of(v, small, larger),
                ],
                chroma,
                bits: *bits,
                alpha: alpha.as_ref().map(|alpha| of(alpha, size, (0, 0))),
            }
        }
        PixelData::Rgba8(pixels) => PixelData::Rgba8(Arc::new(mirrored_plane::<u8, 4>(
            pixels,
            size,
            mirror,
            (0, 0),
        ))),
        PixelData::RgbaF32(pixels) => PixelData::RgbaF32(Arc::new(mirrored_plane::<f32, 4>(
            pixels,
            size,
            mirror,
            (0, 0),
        ))),
    };
    let (width, height, par) = if sides {
        (frame.height, frame.width, (frame.par.1, frame.par.0))
    } else {
        (frame.width, frame.height, frame.par)
    };
    VideoFrame {
        width,
        height,
        data,
        par,
        ..frame.clone()
    }
}

/// The plane `plane` of `width` by `height` samples of `N` values each, mirrored, each of its samples then repeated as
/// often across and down the plane as it was coded as `larger` says (powers of two). Samples the plane does not have are
/// 0.
fn mirrored_plane<T: Copy + Default + Send + Sync, const N: usize>(
    plane: &[T],
    (width, height): (usize, usize),
    mirror: Mirror,
    (across, down): (u32, u32),
) -> Vec<T> {
    let (out_width, out_height) = if mirror.swaps_sides() {
        (height << down, width << across)
    } else {
        (width, height)
    };
    let stride = out_width.saturating_mul(N);
    let mut out = vec![T::default(); stride.saturating_mul(out_height)];
    if stride == 0 || width == 0 || height == 0 {
        return out;
    }
    in_rows(&mut out, stride, |row, slot| {
        for (column, sample) in slot.as_chunks_mut::<N>().0.iter_mut().enumerate() {
            let (x, y) = match mirror {
                Mirror::Across => ((width - 1).checked_sub(column), Some(row)),
                Mirror::Down => (Some(column), (height - 1).checked_sub(row)),
                Mirror::Diagonal => (Some(row >> across), Some(column >> down)),
                Mirror::OtherDiagonal => (
                    (width - 1).checked_sub(row >> across),
                    (height - 1).checked_sub(column >> down),
                ),
            };
            let at = x
                .zip(y)
                .and_then(|(x, y)| y.checked_mul(width)?.checked_add(x)?.checked_mul(N));
            let found = at.and_then(|at| plane.get(at..)?.first_chunk::<N>());
            if let Some(found) = found {
                *sample = *found;
            }
        }
    });
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]

    use super::*;
    use filmcraft_color::{ColorInfo, Matrix, Primaries, Range, Transfer};
    use filmcraft_time::Tick;

    /// Four samples across and two down: 1 2 3 4 / 5 6 7 8.
    const PLANE: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];

    #[test]
    fn a_plane_is_mirrored_every_way() {
        let made = |mirror| mirrored_plane::<u8, 1>(&PLANE, (4, 2), mirror, (0, 0));
        assert_eq!(made(Mirror::Across), [4, 3, 2, 1, 8, 7, 6, 5]);
        assert_eq!(made(Mirror::Down), [5, 6, 7, 8, 1, 2, 3, 4]);
        assert_eq!(made(Mirror::Diagonal), [1, 5, 2, 6, 3, 7, 4, 8]);
        assert_eq!(made(Mirror::OtherDiagonal), [8, 4, 7, 3, 6, 2, 5, 1]);
        // Two values a sample stay together; a short plane is filled up.
        assert_eq!(
            mirrored_plane::<u8, 2>(&PLANE, (2, 2), Mirror::Across, (0, 0)),
            [3, 4, 1, 2, 7, 8, 5, 6]
        );
        assert_eq!(
            mirrored_plane::<u8, 1>(&PLANE[..5], (4, 2), Mirror::Down, (0, 0)),
            [5, 0, 0, 0, 1, 2, 3, 4]
        );
        assert!(mirrored_plane::<u8, 1>(&PLANE, (0, 2), Mirror::Diagonal, (0, 0)).is_empty());
    }

    /// A video of 1080p whose pictures are made in no time.
    struct Plain(MediaInfo);

    impl MediaSource for Plain {
        fn info(&self) -> &MediaInfo {
            &self.0
        }

        fn video_frame(&self, request: FrameRequest) -> Result<Arc<VideoFrame>, MediaError> {
            Ok(Arc::new(VideoFrame {
                width: 1920,
                height: 1080,
                data: PixelData::Rgba8(Arc::new(vec![7; 1920 * 1080 * 4])),
                color: ColorInfo::SRGB_FULL,
                par: (1, 1),
                pts: request.time,
            }))
        }

        fn audio(&self, _: i64, _: usize, _: u32) -> Result<AudioBuffer, MediaError> {
            Err(MediaError::NoStream("audio"))
        }

        fn audio_stream(
            &self,
            _: usize,
            _: i64,
            _: usize,
            _: u32,
        ) -> Result<AudioBuffer, MediaError> {
            Err(MediaError::NoStream("audio"))
        }
    }

    /// M6.1106: two conversions of one mirrored video (a clip cut in two on a DVD's timeline) read it on the threads of one
    /// pool, where the rows of a picture are mirrored, too: a thread that waited for the others' rows took up the other
    /// conversion's picture, and waited for itself.
    #[test]
    fn many_threads_of_a_pool_read_a_mirrored_video() {
        let info = MediaInfo {
            name: "front.mp4".to_owned(),
            kind: filmcraft_media::MediaKind::Movie,
            duration: Tick(1),
            video: None,
            audio_streams: Vec::new(),
            container: "MP4".to_owned(),
            start_timecode: None,
            file_size: None,
        };
        let source = Arc::new(Mirrored {
            info: info.clone(),
            media: Arc::new(Plain(info)),
            mirror: Mirror::Across,
            made: Mutex::default(),
        });
        let pool = rayon::ThreadPoolBuilder::new().num_threads(3).build();
        let pool = Arc::new(pool.unwrap());
        let (sender, done) = std::sync::mpsc::channel();
        for conversion in 0..6 {
            let (source, pool, sender) = (source.clone(), pool.clone(), sender.clone());
            let _ = std::thread::spawn(move || {
                for picture in 0..60 {
                    let request = FrameRequest::full(Tick(conversion * 100 + picture));
                    let _ = pool.install(|| source.video_frame(request)).unwrap();
                }
                let _ = sender.send(conversion);
            });
        }
        for _ in 0..6 {
            let ended = done.recv_timeout(disccraft_test_support::LONGEST_WAIT);
            assert!(ended.is_ok(), "a conversion waits for itself");
        }
    }

    /// 4:2:2 chroma, half as wide as the luma, is as large as the luma once the picture is on its side.
    #[test]
    fn a_picture_on_its_side_has_its_chroma_in_place() {
        let frame = VideoFrame {
            width: 4,
            height: 2,
            data: PixelData::Yuv8 {
                planes: [
                    Arc::new(PLANE.to_vec()),
                    Arc::new(vec![10, 20, 30, 40]),
                    Arc::new(vec![50, 60, 70, 80]),
                ],
                chroma: Chroma::C422,
                alpha: None,
            },
            color: ColorInfo {
                primaries: Primaries::Bt709,
                transfer: Transfer::Bt709,
                matrix: Matrix::Bt709,
                range: Range::Limited,
            },
            par: (4, 3),
            pts: Tick(5),
        };
        let made = mirrored(&frame, Mirror::Diagonal);
        assert_eq!(
            (made.width, made.height, made.par, made.pts),
            (2, 4, (3, 4), Tick(5))
        );
        let PixelData::Yuv8 {
            planes: [y, u, _],
            chroma,
            ..
        } = &made.data
        else {
            panic!("another kind of picture");
        };
        assert_eq!(*chroma, Chroma::C444);
        assert_eq!(**y, [1, 5, 2, 6, 3, 7, 4, 8]);
        assert_eq!(**u, [10, 30, 10, 30, 20, 40, 20, 40]);
        // Upright it stays 4:2:2.
        let made = mirrored(&frame, Mirror::Across);
        let PixelData::Yuv8 {
            planes: [_, u, _],
            chroma,
            ..
        } = &made.data
        else {
            panic!("another kind of picture");
        };
        assert_eq!((*chroma, &**u), (Chroma::C422, &vec![20, 10, 40, 30]));
    }
}
