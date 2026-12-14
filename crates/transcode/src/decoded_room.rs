//! M6.1053: room for the decoded pictures of the videos that are being converted.
//!
//! The media reader keeps the pictures that it decoded ahead, up to 384 MB a file and all its files' together in 1 GB, or in
//! 4 GB where it is told (`filmcraft_codecs::gop`). When they are more, or come from more than eight files, it drops those of a
//! file that nobody has read for a moment, with their decoder, and decodes them again from their key picture. One conversion
//! never comes near it. With more at a time, whose encoders take their pictures in turns, it happened nearly all the time: the
//! scan of twelve 1080p films for a DVD, side by side, took longer than all of their conversion one after another. So there is
//! more room for as long as there are conversions, in an eighth of the computer's memory; and of the videos whose key pictures
//! are far apart, no more than eight are gone over at a time. (Those of the others are near: MPEG-2, whose decoder keeps one
//! thread busy, is converted faster with more at a time.)

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use filmcraft_codecs::gop::{active_frame_budget, set_frame_budget};
use filmcraft_frame::VideoFrame;
use filmcraft_media::MediaKind;
use filmcraft_time::Tick;

use crate::TranscodeError;
use crate::source::Source;

/// The most decoded pictures that the media reader keeps for one file, bytes.
const OF_ONE: usize = 384 << 20;
/// The most files that the media reader reads at a time without dropping the decoder of one (measured: nothing is decoded twice
/// with eight, and with nine it is).
const MOST: usize = 8;
/// The codecs whose key pictures are often seconds apart, as the media reader names them.
const FAR_APART: [&str; 5] = ["H.264", "HEVC", "VP8", "VP9", "AV1"];
/// How often one that waits looks whether it is to stop.
const LOOK: Duration = Duration::from_millis(100);

/// The memory installed, bytes ([`set_installed_memory`]); 0: not known.
static INSTALLED: AtomicU64 = AtomicU64::new(0);
static HELD: Mutex<Held> = Mutex::new(Held {
    conversions: 0,
    far_apart: 0,
    own: 0,
});
static ONE_LESS: Condvar = Condvar::new();

/// The conversions that there is room for.
struct Held {
    conversions: usize,
    /// Those of them whose key pictures are far apart.
    far_apart: usize,
    /// The room there was without them, bytes.
    own: usize,
}

impl Held {
    fn set_room(&self) {
        set_frame_budget(room(self.own, self.conversions, installed_memory()));
    }
}

/// M6.1050: the memory installed, bytes: the stretches of H.264 encoded at a time take no more than half of it, if one alone
/// does not, and (M6.1053) the pictures decoded ahead for the conversions an eighth.
pub fn set_installed_memory(bytes: u64) {
    INSTALLED.store(bytes, Ordering::Relaxed);
}

/// The memory installed, bytes; 0: not known.
pub(crate) fn installed_memory() -> u64 {
    INSTALLED.load(Ordering::Relaxed)
}

/// The room for the decoded pictures of `conversions` at a time, bytes, where there is `own` without them.
fn room(own: usize, conversions: usize, installed: u64) -> usize {
    let most = match installed {
        0 => usize::MAX,
        bytes => usize::try_from(bytes / 8).unwrap_or(usize::MAX),
    };
    own.saturating_add(conversions.saturating_mul(OF_ONE).min(most))
}

fn held() -> MutexGuard<'static, Held> {
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Room for the decoded pictures of one conversion, as long as it is held: while it goes over the pictures of its video.
pub(crate) struct DecodedRoom {
    far_apart: bool,
    /// M6.1105: the one picture of a photo, which a large one's source does not keep (M6.1079): it was read again for every
    /// picture of the title.
    _photo: Option<Arc<VideoFrame>>,
}

impl DecodedRoom {
    /// The room for the pictures of `source`, once there is some.
    ///
    /// # Errors
    ///
    /// When the conversions are asked to stop meanwhile.
    pub(crate) fn of(source: &Source) -> Result<Self, TranscodeError> {
        let is_photo = source.info().kind == MediaKind::Still;
        let photo = is_photo.then(|| source.video_frame(Tick(0)).ok()).flatten();
        let video = source.info().video.as_ref();
        let far_apart =
            video.is_some_and(|video| FAR_APART.iter().any(|name| video.codec.contains(name)));
        let mut held = held();
        while far_apart && held.far_apart >= MOST {
            crate::check_stop()?;
            held = ONE_LESS
                .wait_timeout(held, LOOK)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        if held.conversions == 0 {
            held.own = active_frame_budget();
        }
        held.conversions = held.conversions.saturating_add(1);
        held.far_apart = held.far_apart.saturating_add(usize::from(far_apart));
        held.set_room();
        Ok(Self {
            far_apart,
            _photo: photo,
        })
    }
}

impl Drop for DecodedRoom {
    fn drop(&mut self) {
        let mut held = held();
        held.conversions = held.conversions.saturating_sub(1);
        held.far_apart = held.far_apart.saturating_sub(usize::from(self.far_apart));
        held.set_room();
        ONE_LESS.notify_one();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::Arc;

    use filmcraft_time::Tick;

    use super::{DecodedRoom, MOST, OF_ONE, room};
    use crate::source::Source;

    /// M6.1105: a photo of 24 megapixels whose colours are its own (a PNG that notes its gamma) is read once for a title.
    #[test]
    fn a_large_photo_stays_while_it_is_converted() {
        let dir = disccraft_test_support::TempDir::new("transcode-large-photo").unwrap();
        let path = dir.path().join("photo.png");
        let mut encoder = png::Encoder::new(std::fs::File::create(&path).unwrap(), 6_000, 4_000);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_source_gamma(png::ScaledFloat::new(1.0 / 1.8));
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&vec![99; 72_000_000]).unwrap();
        writer.finish().unwrap();
        assert!(crate::has_own_colours(&path));
        let source = Source::open(&path).unwrap();
        let room = DecodedRoom::of(&source).unwrap();
        let picture = Arc::downgrade(&source.video_frame(Tick(0)).unwrap());
        assert!(picture.upgrade().is_some(), "read again for the next one");
        drop(room);
        assert!(picture.upgrade().is_none(), "kept for good");
    }

    #[test]
    fn the_room_is_for_every_conversion_and_an_eighth_of_the_memory_at_most() {
        let own = 1 << 30;
        assert_eq!(room(own, 0, 0), own);
        assert_eq!(room(own, 3, 0), own + 3 * OF_ONE);
        assert_eq!(room(own, MOST, 128 << 30), own + MOST * OF_ONE);
        assert_eq!(room(own, MOST, 16 << 30), own + (2 << 30));
    }
}
