//! Pictures whose colours are not sRGB's, converted to it, and the kinds of picture the media reader does not
//! open, HEIC and AVIF (M6.797): what [`disccraft_photo::own_still`] finds in a file's headers and reads, as a media
//! source. The menus take the same pictures through [`disccraft_photo`], so that a photo has the same colours as a
//! title's slide and as a menu's background.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use disccraft_photo::{Image8, OwnStill, own_still};
use filmcraft_color::ColorInfo;
use filmcraft_frame::{AudioBuffer, PixelData, VideoFrame};
use filmcraft_media::{
    FrameRequest, MediaError, MediaInfo, MediaKind, MediaSource, VideoStreamInfo,
};
use filmcraft_time::{FrameRate, TICKS_PER_SECOND, Tick};

use crate::TranscodeError;

/// The seconds a still is said to last, as the media reader says of one (nothing asks for a picture of another time).
const STILL_SECONDS: i64 = 5;

/// The large picture read last to open its file, until it is asked for: what is opened is mostly shown next.
static OPENED: Mutex<Option<Arc<VideoFrame>>> = Mutex::new(None);

/// A picture read by [`disccraft_photo::own_still`].
struct Still {
    path: PathBuf,
    what: OwnStill,
    /// What it is.
    info: MediaInfo,
    /// The media reader's picture, shown when the file cannot be decoded here.
    general: Option<Arc<dyn MediaSource>>,
    /// The picture, made the first time it is asked for; `None` when it cannot be.
    made: OnceLock<Option<Arc<VideoFrame>>>,
    /// Whether `made` keeps it. Not a large one (M6.1079: one of 48 megapixels takes 200 megabytes, and the sources opened
    /// last are kept): it is read again when it is asked for and nobody has it any more.
    keeps: bool,
    /// The picture that is not kept, while somebody has it.
    used: Mutex<Weak<VideoFrame>>,
}

/// Whether the picture at `path` is shown in other colours than its numbers as sRGB (M6.797: what is made of it, kept
/// from before, is in the wrong colours).
#[must_use]
pub fn has_own_colours(path: &Path) -> bool {
    matches!(
        own_still(path),
        Some(
            OwnStill::Profiled
                | OwnStill::Noted
                | OwnStill::AdobeRgb
                | OwnStill::Cmyk
                | OwnStill::Layered
        )
    )
}

/// `general`, the media reader's picture of the file at `path`, with its colours converted to sRGB when the file says
/// they are others; any other file as it is.
pub(crate) fn in_srgb(path: &Path, general: Arc<dyn MediaSource>) -> Arc<dyn MediaSource> {
    if general.info().kind != MediaKind::Still || general.info().video.is_none() {
        return general;
    }
    let Some(what) = own_still(path) else {
        return general;
    };
    let video = general.info().video.as_ref();
    Arc::new(Still {
        path: path.to_path_buf(),
        what,
        keeps: !video.is_some_and(|video| is_large((video.width, video.height))),
        info: general.info().clone(),
        general: Some(general),
        made: OnceLock::new(),
        used: Mutex::default(),
    })
}

/// The HEIC or AVIF picture `name` at `path` beginning with `head` (M6.797); `None` for any other file.
pub(crate) fn open(
    name: &str,
    path: &Path,
    head: &[u8],
) -> Result<Option<Arc<dyn MediaSource>>, TranscodeError> {
    // Both are ISO base media files: a `ftyp` box first.
    if head.get(4..8) != Some(b"ftyp") {
        return Ok(None);
    }
    let (what, codec) = match own_still(path) {
        Some(what @ OwnStill::Heic) => (what, "HEIC"),
        Some(what @ OwnStill::Avif) => (what, "AVIF"),
        _ => return Ok(None),
    };
    let image = what
        .read(path)
        .map_err(|error| TranscodeError::Decode(error.to_string()))?;
    let keeps = !is_large((image.width, image.height));
    Ok(Some(Arc::new(Still::of(
        name,
        path,
        (what, codec),
        image,
        keeps,
    ))))
}

/// The picture `name` at `path`, which the media reader refuses, as a menu takes it (M6.1046): a photo of more than
/// 512 MB decoded (200 megapixels, made smaller while it is read), a TIFF with a palette or in Lab. `None` when a menu
/// does not take it either.
pub(crate) fn as_in_a_menu(name: &str, path: &Path) -> Option<Arc<dyn MediaSource>> {
    if !disccraft_photo::is_flat_picture(path) {
        return None;
    }
    let image = disccraft_photo::load_image(path).ok()?;
    let what = (OwnStill::Profiled, "Image");
    // (Kept, smaller than the file says: it could not be read again as it is.)
    Some(Arc::new(Still::of(name, path, what, image, true)))
}

impl Still {
    /// The picture `image` read of the file `name` at `path`, as a source of `codec` that `keeps` it or not.
    fn of(
        name: &str,
        path: &Path,
        (what, codec): (OwnStill, &str),
        image: Image8,
        keeps: bool,
    ) -> Self {
        let info = MediaInfo {
            name: name.to_owned(),
            kind: MediaKind::Still,
            duration: Tick(STILL_SECONDS.saturating_mul(TICKS_PER_SECOND)),
            video: Some(VideoStreamInfo {
                width: image.width,
                height: image.height,
                frame_rate: FrameRate {
                    num: 30_000,
                    den: 1001,
                },
                par: (1, 1),
                codec: codec.to_owned(),
                pixel_format: "RGB 8-bit".to_owned(),
                color: ColorInfo::SRGB_FULL,
                has_alpha: image.rgba.as_chunks::<4>().0.iter().any(|p| p[3] != 255),
                bitrate: None,
                hdr: None,
                color_assumed: None,
            }),
            audio_streams: Vec::new(),
            container: "Image".to_owned(),
            start_timecode: None,
            file_size: std::fs::metadata(path).ok().map(|file| file.len()),
        };
        let picture = Arc::new(frame(image));
        let used = Mutex::new(Arc::downgrade(&picture));
        let made = OnceLock::new();
        if keeps {
            let _ = made.set(Some(picture));
        } else {
            *OPENED.lock().unwrap_or_else(PoisonError::into_inner) = Some(picture);
        }
        Self {
            path: path.to_path_buf(),
            what,
            info,
            general: None,
            made,
            keeps,
            used,
        }
    }

    /// The picture, read when it is not there.
    fn picture(&self) -> Option<Arc<VideoFrame>> {
        if self.keeps {
            return self.made.get_or_init(|| self.make()).clone();
        }
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        let picture = used.upgrade().or_else(|| self.make())?;
        *used = Arc::downgrade(&picture);
        let mut opened = OPENED.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = opened.take_if(|opened| Arc::ptr_eq(opened, &picture));
        Some(picture)
    }

    /// The picture in sRGB, when the file can be decoded here and is as large as the media reader says.
    fn make(&self) -> Option<Arc<VideoFrame>> {
        let image = self.what.read(&self.path).ok()?;
        self.info
            .video
            .as_ref()
            .is_some_and(|video| (video.width, video.height) == (image.width, image.height))
            .then(|| Arc::new(frame(image)))
    }
}

/// Whether a picture of `size` is too large to be kept.
fn is_large((width, height): (u32, u32)) -> bool {
    u64::from(width) * u64::from(height) >= disccraft_photo::LARGE_PICTURE
}

/// `image` as a frame in sRGB.
fn frame(image: Image8) -> VideoFrame {
    VideoFrame {
        width: image.width,
        height: image.height,
        data: PixelData::Rgba8(Arc::new(image.rgba)),
        color: ColorInfo::SRGB_FULL,
        par: (1, 1),
        pts: Tick(0),
    }
}

impl MediaSource for Still {
    fn info(&self) -> &MediaInfo {
        &self.info
    }

    fn video_frame(&self, req: FrameRequest) -> Result<Arc<VideoFrame>, MediaError> {
        match (self.picture(), &self.general) {
            (Some(frame), _) => Ok(frame),
            (None, Some(general)) => general.video_frame(req),
            (None, None) => Err(MediaError::Decode(format!(
                "{}: cannot be decoded",
                self.info.name
            ))),
        }
    }

    fn audio(
        &self,
        _start: i64,
        _frames: usize,
        _sample_rate: u32,
    ) -> Result<AudioBuffer, MediaError> {
        Err(MediaError::NoStream("audio"))
    }

    fn audio_stream(
        &self,
        _stream: usize,
        _start: i64,
        _frames: usize,
        _sample_rate: u32,
    ) -> Result<AudioBuffer, MediaError> {
        Err(MediaError::NoStream("audio"))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use std::path::Path;

    use disccraft_photo::{Image8, OwnStill};
    use filmcraft_frame::PixelData;
    use filmcraft_media::MediaKind;
    use filmcraft_time::Tick;

    use crate::source::Source;

    /// The picture a title shows of the file at `path`, and whether it is said to be a still of that size.
    fn shown(path: &Path) -> (Image8, bool) {
        let source = Source::open(path).unwrap();
        let frame = source.video_frame(Tick(0)).unwrap();
        let PixelData::Rgba8(rgba) = &frame.data else {
            return (
                Image8 {
                    width: 0,
                    height: 0,
                    rgba: Vec::new(),
                },
                false,
            );
        };
        let info = source.info();
        let still = info.kind == MediaKind::Still
            && info
                .video
                .as_ref()
                .is_some_and(|video| (video.width, video.height) == (frame.width, frame.height));
        let image = Image8 {
            width: frame.width,
            height: frame.height,
            rgba: rgba.to_vec(),
        };
        (image, still)
    }

    /// A TIFF file of 8 x 8 pixels of the inks `inks`, uncompressed, with no profile.
    fn cmyk_tiff(inks: [u8; 4]) -> Vec<u8> {
        let mut bytes = b"II*\0\x08\0\0\0\x09\0".to_vec();
        // After the directory: 10 + 9 entries of 12 bytes + 4, the four bit depths, then the picture.
        let depths = 10 + 9 * 12 + 4;
        for (tag, kind, count, value) in [
            (256u16, 3u16, 1u32, 8u32),
            (257, 3, 1, 8),
            (258, 3, 4, depths),
            (259, 3, 1, 1),
            (262, 3, 1, 5),
            (273, 4, 1, depths + 8),
            (277, 3, 1, 4),
            (278, 3, 1, 8),
            (279, 4, 1, 256),
        ] {
            bytes.extend_from_slice(&tag.to_le_bytes());
            bytes.extend_from_slice(&kind.to_le_bytes());
            bytes.extend_from_slice(&count.to_le_bytes());
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&[0, 0, 0, 0, 8, 0, 8, 0, 8, 0, 8, 0]);
        bytes.extend(inks.repeat(64));
        bytes
    }

    /// M6.797: a picture whose colours are not sRGB's has the same colours as a title's slide as in a menu, where it
    /// had been taken for other ones (a CMYK photo ink by ink: 235, 51, 51 here).
    #[test]
    fn a_title_s_picture_has_the_menu_s_colours() {
        let dir = disccraft_test_support::TempDir::new("transcode-still").unwrap();
        let path = dir.path().join("red.tif");
        std::fs::write(&path, cmyk_tiff([0, 200, 200, 20])).unwrap();
        assert!(super::has_own_colours(&path));
        let (image, still) = shown(&path);
        assert!(still);
        assert_eq!(image, OwnStill::Cmyk.read(&path).unwrap());
        assert_eq!(image, disccraft_photo::load_menu_background(&path).unwrap());
        assert!(
            (195..225).contains(&image.rgba[0]),
            "{:?}",
            &image.rgba[..4]
        );
    }

    /// M6.1081: a PNG whose gamma is 1.8 (an old Mac's) has the same colours as a title's slide as in a menu, where its
    /// numbers had been taken for sRGB's, and what was made of it before is made again.
    #[test]
    fn a_title_s_png_has_the_colours_it_notes() {
        let dir = disccraft_test_support::TempDir::new("transcode-still-noted").unwrap();
        let write = |name: &str, gamma: f32| {
            let path = dir.path().join(name);
            let mut encoder = png::Encoder::new(std::fs::File::create(&path).unwrap(), 8, 8);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_source_gamma(png::ScaledFloat::new(gamma));
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[200, 40, 40].repeat(64)).unwrap();
            writer.finish().unwrap();
            path
        };
        for (path, noted, expected) in [
            (write("mac.png", 1.0 / 1.8), true, [210, 53, 53]),
            (write("plain.png", 1.0 / 2.2), false, [200, 40, 40]),
        ] {
            assert_eq!(super::has_own_colours(&path), noted);
            let image = disccraft_photo::load_image(&path).unwrap();
            let off = |(got, expected): (&u8, u8)| got.abs_diff(expected);
            assert!(image.rgba.iter().zip(expected).map(off).all(|off| off <= 2));
            if noted {
                assert_eq!(shown(&path).0, image);
            }
        }
    }

    /// M6.1079: a large picture is read again when nobody has it any more, instead of being kept with its source.
    #[test]
    fn a_large_picture_is_not_kept() {
        let dir = disccraft_test_support::TempDir::new("transcode-still-large").unwrap();
        let path = dir.path().join("red.tif");
        std::fs::write(&path, cmyk_tiff([0, 200, 200, 20])).unwrap();
        for (keeps, size) in [(true, (5_999, 4_000)), (false, (6_000, 4_000))] {
            assert_eq!(super::is_large(size), !keeps);
            let what = (OwnStill::Cmyk, "Image");
            let image = OwnStill::Cmyk.read(&path).unwrap();
            let still = super::Still::of("red.tif", &path, what, image, keeps);
            let (one, other) = (still.picture().unwrap(), still.picture().unwrap());
            assert!(
                std::sync::Arc::ptr_eq(&one, &other),
                "shared while it is in use"
            );
            let gone = std::sync::Arc::downgrade(&one);
            drop((one, other));
            assert_eq!(gone.upgrade().is_some(), keeps);
            assert!(still.picture().is_some());
        }
    }

    /// M6.797: a HEIC and an AVIF picture are stills as any other.
    #[test]
    fn heic_and_avif_pictures_open() {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../photo/tests/data");
        for (name, codec) in [("four_colours.heic", "HEIC"), ("four_colours.avif", "AVIF")] {
            let path = data.join(name);
            assert!(!super::has_own_colours(&path), "{name}");
            let (image, still) = shown(&path);
            assert!(still, "{name}");
            assert_eq!(image, disccraft_photo::load_image(&path).unwrap(), "{name}");
            let source = Source::open(&path).unwrap();
            assert_eq!(source.info().video.as_ref().unwrap().codec, codec);
            assert!(source.info().audio_streams.is_empty());
        }
    }

    /// A HEIC file cut short is refused, not taken for a video.
    #[test]
    fn a_broken_heic_is_refused() {
        let dir = disccraft_test_support::TempDir::new("transcode-still-cut").unwrap();
        let whole = std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../photo/tests/data/four_colours.heic"),
        )
        .unwrap();
        let path = dir.path().join("cut.heic");
        for length in [40, 300, whole.len() - 100] {
            std::fs::write(&path, &whole[..length]).unwrap();
            assert!(Source::open(&path).is_err(), "{length} bytes");
        }
    }

    /// M6.1046: a TIFF of a palette's colours (a scan of a drawing), which the media reader refuses and a menu takes, is a
    /// title's still and a slide too.
    #[test]
    fn a_tiff_with_a_palette_is_a_still() {
        let dir = disccraft_test_support::TempDir::new("still-palette").unwrap();
        // 8 x 4 pixels of the colours 0 (the left half) and 1: (200, 40, 60) and (20, 160, 220).
        let mut file = b"II*\0\x08\0\0\0".to_vec();
        let tags: [(u16, u16, u32, u32); 10] = [
            (256, 3, 1, 8),
            (257, 3, 1, 4),
            (258, 3, 1, 8),
            (259, 3, 1, 1),
            (262, 3, 1, 3),
            (273, 4, 1, 134),
            (277, 3, 1, 1),
            (278, 3, 1, 4),
            (279, 4, 1, 32),
            (320, 3, 768, 166),
        ];
        file.extend((tags.len() as u16).to_le_bytes());
        for (tag, kind, count, value) in tags {
            file.extend(tag.to_le_bytes());
            file.extend(kind.to_le_bytes());
            file.extend(count.to_le_bytes());
            file.extend(value.to_le_bytes());
        }
        file.extend([0; 4]);
        assert_eq!(file.len(), 134);
        for _ in 0..4 {
            file.extend([0, 0, 0, 0, 1, 1, 1, 1]);
        }
        // All reds, then all greens, then all blues, 16 bits each.
        for [first, second] in [[200u16, 20], [40, 160], [60, 220]] {
            let mut levels = vec![0u16; 256];
            (levels[0], levels[1]) = (first * 257, second * 257);
            file.extend(levels.into_iter().flat_map(u16::to_le_bytes));
        }
        let path = dir.join("palette.tif");
        std::fs::write(&path, &file).unwrap();
        let (_, _, rgb) = crate::first_frame(&path).unwrap();
        let at = |x: usize| <[u8; 3]>::try_from(&rgb[(240 * 720 + x) * 3..][..3]).unwrap();
        assert_eq!((at(150), at(570)), ([200, 40, 60], [20, 160, 220]));
        // A file that is no picture is still refused.
        let path = dir.join("broken.tif");
        std::fs::write(&path, &file[..100]).unwrap();
        assert!(crate::first_frame(&path).is_err());
    }
}
