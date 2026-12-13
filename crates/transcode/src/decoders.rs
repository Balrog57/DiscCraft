//! M6.869: the decoders of one opened file, each part of the way through it. A file opened once is read by everyone who
//! asks for it ([`crate::media_cache`]): two conversions of it side by side, a menu and the video behind it. One decoder
//! behind a lock was not enough for them. It went back to a key frame each time the other one asked, and a conversion
//! that decodes on the pictures' threads never ended: while the decoder waited for its own slices, the thread took up
//! the other conversion's picture and waited for the lock it held itself. So a decoder is taken out while it decodes,
//! and no lock is held meanwhile.

use std::sync::{Mutex, PoisonError};

/// The decoders of one file that nobody is using.
pub(crate) struct Decoders<D>(Mutex<Kept<D>>);

struct Kept<D> {
    /// The one put back last at the end.
    free: Vec<D>,
    in_use: usize,
    /// The most that were in use at once: as many are kept.
    most: usize,
}

impl<D> Decoders<D> {
    pub(crate) fn new() -> Self {
        Self(Mutex::new(Kept {
            free: Vec::new(),
            in_use: 0,
            most: 1,
        }))
    }

    fn kept(&self) -> std::sync::MutexGuard<'_, Kept<D>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes out the decoder of the highest `rank`, of those that have one (the others cannot go on to the picture
    /// asked for). Whoever asks puts a decoder back with [`Decoders::put`], a new one of its own when it got none.
    pub(crate) fn take(&self, rank: impl Fn(&D) -> Option<usize>) -> Option<D> {
        let mut kept = self.kept();
        kept.in_use = kept.in_use.saturating_add(1);
        kept.most = kept.most.max(kept.in_use);
        let best = kept
            .free
            .iter()
            .enumerate()
            .filter_map(|(at, decoder)| Some((rank(decoder)?, at)))
            .max()?;
        Some(kept.free.remove(best.1))
    }

    /// Puts a decoder back, for the next picture. The one that waited longest is dropped when there are more than were
    /// ever in use at once.
    pub(crate) fn put(&self, decoder: D) {
        let dropped = {
            let mut kept = self.kept();
            kept.in_use = kept.in_use.saturating_sub(1);
            kept.free.push(decoder);
            (kept.free.len() > kept.most).then(|| kept.free.remove(0))
        };
        drop(dropped);
    }

    /// No decoder to put back after [`Decoders::take`]: none could be made.
    pub(crate) fn none_made(&self) {
        let mut kept = self.kept();
        kept.in_use = kept.in_use.saturating_sub(1);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::Decoders;
    use crate::source::Source;
    use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, Format};
    use filmcraft_frame::{PixelData, VideoFrame};
    use filmcraft_time::FrameRate;
    use std::sync::Arc;
    use std::time::Duration;

    fn luma(picture: &VideoFrame) -> Arc<Vec<u8>> {
        match &picture.data {
            PixelData::Yuv8 { planes, .. } => planes[0].clone(),
            _ => Arc::default(),
        }
    }

    /// Two conversions of one file side by side, on the pictures' threads, come to an end and show what one alone does
    /// (the same DVD-ready video imported twice, for two bit rates: the build never ended).
    #[test]
    fn a_file_is_converted_twice_at_once() {
        const FRAMES: i64 = 45;
        let mut encoder = Encoder::new(EncoderConfig {
            standard: disccraft_mpeg2venc::Standard::Ntsc,
            gop_size: 15,
            bitrate: 6_000_000,
            max_bitrate: 8_000_000,
            wide: false,
            format: Format::Sd,
            pulldown: false,
        })
        .unwrap();
        let mut stream = Vec::new();
        for frame in 0..u32::try_from(FRAMES).unwrap() {
            let y = (0..720 * 480u32)
                .map(|at| u8::try_from(16 + (at * 7 + at / 720 * 13 + frame * 5) % 200).unwrap())
                .collect();
            let picture = disccraft_mpeg2venc::Frame420 {
                width: 720,
                height: 480,
                y,
                cb: vec![128; 360 * 240],
                cr: vec![128; 360 * 240],
            };
            stream.extend(encoder.encode_frame(&picture).unwrap());
        }
        stream.extend(encoder.finish());
        let dir = disccraft_test_support::TempDir::new("twice-at-once").unwrap();
        let path = dir.path().join("video.m2v");
        std::fs::write(&path, &stream).unwrap();

        let source = Arc::new(Source::open(&path).unwrap());
        let show = |frame: i64| {
            let time = FrameRate::FPS_29_97.tick_of(frame);
            let picture = source.video_frame(time).unwrap();
            luma(&picture)
        };
        let alone: Arc<Vec<Arc<Vec<u8>>>> = Arc::new((0..FRAMES).map(show).collect());
        let (done, ends) = std::sync::mpsc::channel();
        for _ in 0..3 {
            let (source, alone, done) = (source.clone(), alone.clone(), done.clone());
            let _ = std::thread::spawn(move || {
                let pool = crate::picture::picture_pool().unwrap();
                let same = (0..FRAMES).all(|frame| {
                    let time = FrameRate::FPS_29_97.tick_of(frame);
                    let picture = pool.install(|| source.video_frame(time).unwrap());
                    alone.get(usize::try_from(frame).unwrap()) == Some(&luma(&picture))
                });
                let _ = done.send(same);
            });
        }
        for _ in 0..3 {
            assert_eq!(ends.recv_timeout(Duration::from_secs(60)), Ok(true));
        }
    }

    /// One reader keeps one decoder, as it always did; two at once keep two, and each goes on with its own.
    #[test]
    fn as_many_are_kept_as_were_in_use_at_once() {
        let decoders = Decoders::new();
        // (A decoder is where it is in the file; it goes on to anything behind that.)
        let for_picture = |at: usize| move |next: &usize| (*next <= at).then_some(*next);
        assert_eq!(decoders.take(for_picture(5)), None);
        decoders.put(6);
        assert_eq!(decoders.take(for_picture(3)), None, "behind it");
        decoders.put(4);
        assert_eq!(decoders.take(for_picture(9)), Some(4), "the other is gone");

        assert_eq!(decoders.take(for_picture(100)), None, "in use");
        decoders.put(10);
        decoders.put(101);
        assert_eq!(decoders.take(for_picture(10)), Some(10));
        assert_eq!(decoders.take(for_picture(101)), Some(101));
        decoders.put(102);
        decoders.put(11);
        assert_eq!(decoders.take(for_picture(200)), Some(102), "the nearest");
        decoders.none_made();
        assert_eq!(decoders.take(for_picture(200)), Some(11));
    }
}
