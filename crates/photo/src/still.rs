//! Pictures (photos, drawings) whose colours are not sRGB's, and the kinds of picture neither PhotoCraft's
//! reader (as DiscCraft builds it) nor the media reader opens: HEIC and AVIF (M6.797).
//!
//! Both readers give a picture's numbers as they are in the file, and everything after them takes them as sRGB. A photo
//! often says they are something else: iPhones store Display P3, cameras and Photoshop often Adobe RGB (1998), files
//! for print a press's CMYK. Such a picture came out duller than any picture viewer shows it, and a CMYK photo
//! without a profile in other colours as a title's slide than as a menu's background. Here what a PNG, JPEG, TIFF or
//! WebP file says of its colours is looked for in its headers (nothing else is read), and only when they are not sRGB's
//! is the picture decoded by craft-image-codecs and converted to sRGB by craft-cms (relative colorimetric with black
//! point compensation, Photoshop's default). A JPEG without a profile whose Exif data names the DCF optional colour
//! space (interoperability index `R03`: a camera set to Adobe RGB that appends no profile, as Canon's) is taken as Adobe
//! RGB, and a CMYK picture without a profile as coated paper's, as PhotoCraft does. Every other picture is read as
//! before. A layered RGB document (a PSD) with such a profile is composited in its own colours, as Photoshop does, and the
//! pictures made of it are converted ([`DocumentColours`]).
//!
//! From: PNG (W3C, third edition, 11.3.2.3 iCCP), JPEG (ITU-T T.81 B.1.1 the marker segments, B.2.2 the frame header),
//! ICC.1:2022 annex B (the profile in a JPEG's APP2 segments and TIFF's tag 34675), Adobe's Photoshop File Formats
//! Specification (image resource 1039), TIFF 6.0 sections 2 and 16, the WebP
//! container (RFC 9649 2.7, `ICCP`) and Exif 2.32 (CIPA DC-008: 4.6.3 the Exif and interoperability IFDs, 4.6.5
//! ColorSpace, 4.6.7 the interoperability index).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use craft_cms::{Builtin, ColorSpace, Intent, Profile, Transform, TransformOptions};
use craft_image_codecs::{DecodeOptions, Format, Limits};
use photocraft_doc::{ColorMode, Document};

use crate::{Image8, PhotoError};

/// The largest picture file decoded here, in bytes.
const MAX_FILE: u64 = 1 << 30;
/// The largest ICC profile taken (a press's CMYK profile is 0.5 to 3 MB).
const MAX_PROFILE: usize = 32 << 20;
/// The most marker segments, chunks or directory entries looked through for a profile.
const MAX_STEPS: u32 = 4096;

/// A picture file that is read here ([`OwnStill::read`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnStill {
    /// A PNG, JPEG, TIFF or WebP picture with an ICC profile of other colours than sRGB's.
    Profiled,
    /// A JPEG in the DCF optional colour space, Adobe RGB (1998), without a profile.
    AdobeRgb,
    /// A CMYK picture without a profile.
    Cmyk,
    /// A Photoshop document in RGB with an ICC profile of other colours than sRGB's.
    Layered,
    /// A HEIC picture (HEVC in HEIF).
    Heic,
    /// An AVIF picture (AV1 in HEIF).
    Avif,
}

/// What the headers of a picture file say of its colours.
#[derive(Debug, PartialEq, Eq)]
enum Colours {
    /// An ICC profile.
    Profile(Vec<u8>),
    /// The DCF optional colour space: Adobe RGB (1998).
    AdobeRgb,
    /// Four inks, whose profile is not given.
    Cmyk,
}

/// How the picture file at `path` is read here, by its headers; `None` for every other file (a picture in sRGB, or
/// of which nothing is said, among them).
#[must_use]
pub fn own_still(path: &Path) -> Option<OwnStill> {
    let file = Bytes::open(path)?;
    let head = file.read(0, usize::try_from(file.length.min(4096)).ok()?)?;
    match colours(&file, &head) {
        Some(Colours::AdobeRgb) => Some(OwnStill::AdobeRgb),
        Some(Colours::Cmyk) => Some(OwnStill::Cmyk),
        // A profile that cannot be read says nothing.
        Some(Colours::Profile(profile)) => Profile::parse(&profile)
            .is_ok_and(|profile| !profile.same_colors(Builtin::Srgb.profile()))
            .then_some(if head.starts_with(b"8BPS") {
                OwnStill::Layered
            } else {
                OwnStill::Profiled
            }),
        None if head.get(4..8) == Some(b"ftyp") => match craft_image_codecs::detect(&head) {
            Some(Format::Heif) => Some(OwnStill::Heic),
            Some(Format::Avif) => Some(OwnStill::Avif),
            _ => None,
        },
        None => None,
    }
}

impl OwnStill {
    /// The picture at `path` in sRGB, upright, its alpha straight (opaque without one).
    ///
    /// # Errors
    ///
    /// When the file cannot be read or decoded, or is too large.
    pub fn read(self, path: &Path) -> Result<Image8, PhotoError> {
        if self == Self::Layered {
            return crate::load_image(path);
        }
        let error = |message: String| PhotoError::Io {
            path: path.display().to_string(),
            message,
        };
        let file = File::open(path).map_err(|e| error(e.to_string()))?;
        let bytes =
            craft_image_codecs::read_bounded(file, MAX_FILE).map_err(|e| error(e.to_string()))?;
        let options = DecodeOptions {
            limits: limits(),
            ..DecodeOptions::default()
        };
        let mut image =
            craft_image_codecs::decode_with(&bytes, &options).map_err(|e| error(e.to_string()))?;
        drop(bytes);
        let profile = match self {
            Self::AdobeRgb => Some(Builtin::AdobeRgbCompat),
            Self::Cmyk => Some(Builtin::CoatedCmyk),
            Self::Profiled | Self::Layered | Self::Heic | Self::Avif => None,
        };
        if let Some(profile) = profile {
            image = image.with_icc(Some(profile.profile().to_bytes().to_vec()));
        }
        let rgba = image
            .to_display_rgba8(Builtin::Srgb.profile(), to_srgb(), &limits())
            // A profile that does not fit the picture (an RGB one in a grey picture): the numbers as they are.
            .or_else(|_| image.try_to_rgba8(&limits()))
            .map_err(|e| error(e.to_string()))?;
        Ok(Image8 {
            width: image.width(),
            height: image.height(),
            rgba,
        })
    }
}

/// How colours are converted to sRGB: relative colorimetric with black point compensation.
fn to_srgb() -> TransformOptions {
    TransformOptions {
        intent: Intent::RelativeColorimetric,
        bpc: true,
        ..TransformOptions::default()
    }
}

/// The colours of an RGB document (M6.797): how a picture of it, made in the document's own colours, becomes sRGB.
pub(crate) struct DocumentColours(Option<Arc<Transform>>);

impl DocumentColours {
    /// Those of `doc`: nothing to convert for a document without a profile, with sRGB's, or of another mode than RGB
    /// (PhotoCraft's compositor gives a CMYK or Lab document in sRGB).
    pub(crate) fn of(doc: &Document) -> Self {
        /// The transforms of the last few profiles asked for: a menu's pictures are made again and again.
        static KNOWN: Mutex<Vec<(Arc<Vec<u8>>, Option<Arc<Transform>>)>> = Mutex::new(Vec::new());
        const MOST_KNOWN: usize = 8;
        let Some(profile) = doc
            .icc_profile
            .as_ref()
            .filter(|profile| doc.mode == ColorMode::Rgb && profile.len() <= MAX_PROFILE)
        else {
            return Self(None);
        };
        let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, transform)) = known.iter().find(|(bytes, _)| bytes == profile) {
            return Self(transform.clone());
        }
        let srgb = Builtin::Srgb.profile();
        let transform = Profile::parse(profile)
            .ok()
            .filter(|profile| profile.color_space == ColorSpace::Rgb && !profile.same_colors(srgb))
            .and_then(|profile| Transform::with_options(&profile, srgb, to_srgb()).ok())
            .map(Arc::new);
        if known.len() >= MOST_KNOWN {
            known.remove(0);
        }
        known.push((profile.clone(), transform.clone()));
        Self(transform)
    }

    /// `image`, a picture of the document, in sRGB.
    pub(crate) fn shown(&self, mut image: Image8) -> Image8 {
        if let Some(transform) = &self.0 {
            let mut rgba = vec![0; image.rgba.len()];
            if transform
                .convert_u8(&image.rgba, 4, &mut rgba, 4, true)
                .is_ok()
            {
                image.rgba = rgba;
            }
        }
        image
    }
}

/// The sizes of picture taken: 65,500 pixels a side, 200 megapixels, 2 GB decoded.
fn limits() -> Limits {
    Limits::new(65_500, 65_500, 200_000_000, 2 << 30)
}

/// A file's bytes, read here and there.
struct Bytes {
    file: std::cell::RefCell<File>,
    length: u64,
}

impl Bytes {
    fn open(path: &Path) -> Option<Self> {
        let file = File::open(path).ok()?;
        let metadata = file.metadata().ok()?;
        metadata.is_file().then(|| Self {
            file: std::cell::RefCell::new(file),
            length: metadata.len(),
        })
    }

    /// `length` bytes at `at`, when the file has them all.
    fn read(&self, at: u64, length: usize) -> Option<Vec<u8>> {
        if at.checked_add(u64::try_from(length).ok()?)? > self.length {
            return None;
        }
        let mut file = self.file.try_borrow_mut().ok()?;
        file.seek(SeekFrom::Start(at)).ok()?;
        let mut bytes = vec![0; length];
        file.read_exact(&mut bytes).ok()?;
        Some(bytes)
    }
}

/// What the headers of the PNG, JPEG, TIFF, WebP or Photoshop file beginning with `head` say of its colours; `None` when nothing,
/// or for another file.
fn colours(file: &Bytes, head: &[u8]) -> Option<Colours> {
    if head.starts_with(&[0xff, 0xd8, 0xff]) {
        jpeg_colours(file)
    } else if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        png_profile(file).map(Colours::Profile)
    } else if head.starts_with(b"II*\0") || head.starts_with(b"MM\0*") {
        let bytes = |at: u64, length: usize| file.read(at, length);
        let tiff = Directories::of(&bytes)?;
        let cmyk = || {
            // PhotometricInterpretation 5: separated, the inks of CMYK unless InkSet says otherwise.
            let photometric = tiff.entry(tiff.first, 262)?.number(&tiff);
            (photometric == 5).then_some(Colours::Cmyk)
        };
        tiff.profile().map(Colours::Profile).or_else(cmyk)
    } else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP") {
        webp_profile(file).map(Colours::Profile)
    } else if head.starts_with(b"8BPS") {
        document_profile(file).map(Colours::Profile)
    } else {
        None
    }
}

/// A JPEG's profile, put together from its numbered APP2 segments (ICC.1 B.4), or the colours its Exif data or its
/// number of components names.
fn jpeg_colours(file: &Bytes) -> Option<Colours> {
    const PROFILE: &[u8] = b"ICC_PROFILE\0";
    const EXIF: &[u8] = b"Exif\0\0";
    let mut parts: Vec<(u8, Vec<u8>)> = Vec::new();
    let mut size = 0usize;
    let mut adobe_rgb = false;
    let mut cmyk = false;
    let mut at = 2u64;
    for _ in 0..MAX_STEPS {
        let Some(&[0xff, marker, high, low]) = file.read(at, 4).as_deref() else {
            break;
        };
        match marker {
            // A fill byte before the marker.
            0xff => {
                at = at.checked_add(1)?;
                continue;
            }
            // Markers without a segment.
            0x01 | 0xd0..=0xd8 => {
                at = at.checked_add(2)?;
                continue;
            }
            // The pictures' data, or the end.
            0xd9 | 0xda => break,
            _ => {}
        }
        let length = u16::from_be_bytes([high, low]);
        let Some(length) = length.checked_sub(2) else {
            break;
        };
        let body = at.checked_add(4)?;
        // A frame header (SOF: not the tables of 0xC4, 0xC8 and 0xCC): its sixth byte the number of components.
        if matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            cmyk = file.read(body.checked_add(5)?, 1).as_deref() == Some(&[4]);
        }
        if marker == 0xe1 || marker == 0xe2 {
            let Some(data) = file.read(body, usize::from(length)) else {
                break;
            };
            if marker == 0xe1
                && let Some(exif) = data.strip_prefix(EXIF)
            {
                adobe_rgb |= is_adobe_rgb(exif);
            } else if marker == 0xe2
                && let Some([number, _of, part @ ..]) = data.strip_prefix(PROFILE)
            {
                size = size.saturating_add(part.len());
                if size > MAX_PROFILE {
                    return None;
                }
                parts.push((*number, part.to_vec()));
            }
        }
        at = body.checked_add(u64::from(length))?;
    }
    if parts.is_empty() {
        return match (cmyk, adobe_rgb) {
            (true, _) => Some(Colours::Cmyk),
            (false, true) => Some(Colours::AdobeRgb),
            (false, false) => None,
        };
    }
    parts.sort_by_key(|(number, _)| *number);
    let profile = parts.into_iter().flat_map(|(_, part)| part).collect();
    Some(Colours::Profile(profile))
}

/// Whether Exif data (a TIFF structure) names the DCF optional colour space, Adobe RGB: an uncalibrated ColorSpace and
/// the interoperability index `R03`.
fn is_adobe_rgb(exif: &[u8]) -> bool {
    let bytes = |at: u64, length: usize| {
        let at = usize::try_from(at).ok()?;
        exif.get(at..at.checked_add(length)?).map(<[u8]>::to_vec)
    };
    (|| {
        let tiff = Directories::of(&bytes)?;
        let exif = tiff.entry(tiff.first, 0x8769)?.number(&tiff);
        let interoperability = tiff.entry(exif, 0xa005)?.number(&tiff);
        let uncalibrated = tiff.entry(exif, 0xa001)?.number(&tiff) == 0xffff;
        let index = tiff.entry(interoperability, 0x0001)?.value;
        Some(uncalibrated && &index == b"R03\0")
    })()
    .unwrap_or(false)
}

/// The directories (IFDs) of a TIFF file or of Exif data (TIFF 6.0 section 2).
struct Directories<'a> {
    bytes: &'a dyn Fn(u64, usize) -> Option<Vec<u8>>,
    little: bool,
    /// Where the first directory is.
    first: u64,
}

/// One entry of a TIFF directory.
struct Entry {
    kind: u16,
    count: u32,
    /// The value, or where it is when it takes more than four bytes.
    value: [u8; 4],
}

impl<'a> Directories<'a> {
    fn of(bytes: &'a dyn Fn(u64, usize) -> Option<Vec<u8>>) -> Option<Self> {
        let head = bytes(0, 8)?;
        let little = match head.get(..4)? {
            b"II*\0" => true,
            b"MM\0*" => false,
            _ => return None,
        };
        let mut tiff = Self {
            bytes,
            little,
            first: 0,
        };
        tiff.first = u64::from(tiff.u32(head.get(4..8)?.try_into().ok()?));
        Some(tiff)
    }

    fn u16(&self, bytes: [u8; 2]) -> u16 {
        if self.little {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        }
    }

    fn u32(&self, bytes: [u8; 4]) -> u32 {
        if self.little {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        }
    }

    /// The entry `tag` of the directory at `directory`.
    fn entry(&self, directory: u64, tag: u16) -> Option<Entry> {
        let count = self.u16((self.bytes)(directory, 2)?.try_into().ok()?);
        let count = usize::from(count).min(usize::try_from(MAX_STEPS).ok()?);
        let entries = (self.bytes)(directory.checked_add(2)?, count.checked_mul(12)?)?;
        entries.as_chunks::<12>().0.iter().find_map(|entry| {
            let &[t0, t1, k0, k1, c0, c1, c2, c3, v0, v1, v2, v3] = entry;
            (self.u16([t0, t1]) == tag).then(|| Entry {
                kind: self.u16([k0, k1]),
                count: self.u32([c0, c1, c2, c3]),
                value: [v0, v1, v2, v3],
            })
        })
    }

    /// The ICC profile of a TIFF file's first picture (ICC.1 B.3: bytes, tag 34675).
    fn profile(&self) -> Option<Vec<u8>> {
        let entry = self.entry(self.first, 34_675)?;
        let length = usize::try_from(entry.count).ok()?;
        if !matches!(entry.kind, 1 | 7) || length <= 4 || length > MAX_PROFILE {
            return None;
        }
        (self.bytes)(u64::from(self.u32(entry.value)), length)
    }
}

impl Entry {
    /// The first number of the entry: a SHORT stands at the start of the value's four bytes, anything else here is a
    /// LONG.
    fn number(&self, tiff: &Directories<'_>) -> u64 {
        let [a, b, ..] = self.value;
        if self.kind == 3 {
            u64::from(tiff.u16([a, b]))
        } else {
            u64::from(tiff.u32(self.value))
        }
    }
}

/// A PNG's profile: its `iCCP` chunk, before the picture's data (a name, a compression method, the profile deflated).
fn png_profile(file: &Bytes) -> Option<Vec<u8>> {
    let mut at = 8u64;
    for _ in 0..MAX_STEPS {
        let &[a, b, c, d, k0, k1, k2, k3] = file.read(at, 8)?.as_chunks::<8>().0.first()?;
        let length = u32::from_be_bytes([a, b, c, d]);
        let body = at.checked_add(8)?;
        match &[k0, k1, k2, k3] {
            b"iCCP" => {
                let length = usize::try_from(length).ok().filter(|&l| l <= MAX_PROFILE)?;
                let data = file.read(body, length)?;
                let name = data.iter().take(80).position(|&byte| byte == 0)?;
                let deflated = data.get(name.checked_add(2)?..)?;
                return miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(
                    deflated,
                    MAX_PROFILE,
                )
                .ok();
            }
            b"IDAT" | b"IEND" => return None,
            _ => {}
        }
        // The data and its check sum.
        at = body.checked_add(u64::from(length))?.checked_add(4)?;
    }
    None
}

/// A WebP file's profile: its `ICCP` chunk, before the picture's data.
fn webp_profile(file: &Bytes) -> Option<Vec<u8>> {
    let mut at = 12u64;
    for _ in 0..MAX_STEPS {
        let &[k0, k1, k2, k3, a, b, c, d] = file.read(at, 8)?.as_chunks::<8>().0.first()?;
        let length = u32::from_le_bytes([a, b, c, d]);
        let body = at.checked_add(8)?;
        match &[k0, k1, k2, k3] {
            b"ICCP" => {
                let length = usize::try_from(length).ok().filter(|&l| l <= MAX_PROFILE)?;
                return file.read(body, length);
            }
            b"VP8 " | b"VP8L" | b"ANIM" | b"ANMF" => return None,
            _ => {}
        }
        // A chunk of odd length has a byte of padding.
        at = body
            .checked_add(u64::from(length))?
            .checked_add(u64::from(length % 2))?;
    }
    None
}

/// The profile of an RGB Photoshop document: image resource 1039, in the section after the header and the colour mode
/// data.
fn document_profile(file: &Bytes) -> Option<Vec<u8>> {
    let number = |at: u64| -> Option<u64> {
        let bytes: [u8; 4] = file.read(at, 4)?.try_into().ok()?;
        Some(u64::from(u32::from_be_bytes(bytes)))
    };
    // The colour mode, the header's last field: 3 is RGB.
    if file.read(24, 2)? != [0, 3] {
        return None;
    }
    let section = number(26)?.checked_add(30)?;
    let end = number(section)?.checked_add(section)?.checked_add(4)?;
    let mut at = section.checked_add(4)?;
    for _ in 0..MAX_STEPS {
        if at >= end {
            return None;
        }
        // `8BIM`, the resource's number, its name (a length byte and that many, an even number in all), its size.
        let &[b'8', b'B', b'I', b'M', high, low, name] = file.read(at, 7)?.as_array::<7>()? else {
            return None;
        };
        let name = (u64::from(name) + 2) & !1;
        let size_at = at.checked_add(6)?.checked_add(name)?;
        let size = number(size_at)?;
        let data = size_at.checked_add(4)?;
        if u16::from_be_bytes([high, low]) == 1039 {
            let size = usize::try_from(size).ok().filter(|&l| l <= MAX_PROFILE)?;
            return file.read(data, size);
        }
        at = data.checked_add(size)?.checked_add(size % 2)?;
    }
    None
}
