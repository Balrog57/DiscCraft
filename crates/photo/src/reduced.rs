//! Large pictures made smaller while they are read (M6.1045).
//!
//! The readers give a picture whole: a photo of 200 megapixels takes one to two gigabytes of memory, though a disc shows at
//! most 1920 x 1080 of them. Here a JPEG is read at a half, a quarter or an eighth of its size ([`crate::jpeg`]) and a PNG
//! a row at a time, each pixel of the smaller picture the average of those it covers, and a TIFF some rows at a time
//! (M6.1079); any other kind is read whole by craft-image-codecs and made smaller at once. The result is still at least as large as asked for (twice what is drawn
//! of it), so the scaler that makes it the size it is shown at has the detail it works from. It is upright (Exif's
//! orientation) and in sRGB, as the other readers give it.
//!
//! From the PNG specification (W3C, third edition: 4.6 and 8.1 the order of an interlaced picture's pixels, 11.3.5.4
//! eXIf), DEFLATE (RFC 1951 3.2.5) and Exif 2.32 (CIPA DC-008 4.6.4 A, Orientation).

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use craft_image_codecs::{CodecError, DecodeOptions, Image, Limits, TiffBands};
use photocraft_compose::flatten;

use crate::still::{Header, Kind, OwnStill, limits, own_still, srgb_pixels};
use crate::{Image8, MAX_DIMENSION, PhotoError, file_name, image_from_rgba8, read_bytes};

/// The longest side of a picture read here.
const MOST_SIDE: u32 = 65_535;
/// The most pixels of a picture read a part at a time (JPEG, PNG, TIFF): 2.6 gigabytes of memory if it were read whole.
const MOST_PIXELS: u64 = 640_000_000;
/// The most pixels of a picture read whole ([`limits`]).
pub(crate) const MOST_WHOLE: u64 = 200_000_000;
/// The most a JPEG is made smaller while it is read.
const MOST_JPEG_STEP: u32 = 8;

/// A picture read smaller than it is.
#[derive(Debug)]
pub struct ReducedPicture {
    /// The picture: upright, in sRGB, its alpha straight.
    pub image: Image8,
    /// The size the file has, upright.
    pub size: (u32, u32),
}

/// The fewest pixels of a photo that is read smaller though it could be read whole: what a disc shows of it is the same,
/// and the memory and the time are a tenth.
pub const LARGE_PICTURE: u64 = 24_000_000;

/// The photo at `path` of `fewest` pixels or more, read at least as large as `least` says for its size (both upright). One
/// that has to be read whole all the same (HEIC, AVIF, WebP) is when it is large: the smaller picture is all that is kept
/// then. `None` for any other file, and a damaged one: it is to be read as any picture.
#[must_use]
pub fn reduced_picture(
    path: &Path,
    fewest: u64,
    least: impl FnOnce((u32, u32)) -> Option<(u32, u32)>,
) -> Option<ReducedPicture> {
    let header = Header::of(path);
    let (width, height) = header.size?;
    let pixels = u64::from(width) * u64::from(height);
    if header.kind == Kind::Document
        || pixels < fewest
        || pixels > MOST_PIXELS
        || width.max(height) > MOST_SIDE
    {
        return None;
    }
    if header.kind == Kind::Heif {
        // Which way it is turned is known once it is read.
        return large_whole(path, pixels, |size| Some(step(size, least(size)?)));
    }
    let size = header.upright((width, height));
    let step = step(size, least(size)?);
    if step < 2 {
        return None;
    }
    crate::guarded(path, || Ok(in_parts(path, &header, step)))
        .ok()
        .flatten()
        .or_else(|| large_whole(path, pixels, |read| (read == size).then_some(step)))
}

/// The picture at `path`, which has `pixels` of them, read whole and made as many times smaller as `step` says for its size
/// (upright; M6.1079: kept whole until it was drawn, each of 48 megapixels took 200 megabytes more). `None` for one that is
/// not large.
fn large_whole(
    path: &Path,
    pixels: u64,
    step: impl FnOnce((u32, u32)) -> Option<u32>,
) -> Option<ReducedPicture> {
    if !(LARGE_PICTURE..=MOST_WHOLE).contains(&pixels) {
        return None;
    }
    let image = crate::guarded(path, || whole(path)).ok()?;
    let size = (image.width, image.height);
    let image = averaged(image, step(size)?)?;
    Some(ReducedPicture { image, size })
}

/// The picture at `path` at most `edge` pixels each way (M6.1046: for a thumbnail): read smaller where it can be, and not
/// kept as a document is. A layered document is composited, a drawing rendered.
///
/// # Errors
///
/// When the file cannot be read.
pub fn small_picture(path: &Path, edge: u32) -> Result<Image8, PhotoError> {
    let edge = edge.max(1);
    if crate::is_svg(path) {
        return crate::render_svg_fit(path, edge, edge);
    }
    // Twice the size it gets, in proportion.
    let least = |(width, height): (u32, u32)| {
        let long = u64::from(width.max(height)).max(1);
        let side = |side: u32| {
            u32::try_from((u64::from(side) * 2 * u64::from(edge)).div_ceil(long)).unwrap_or(side)
        };
        Some((side(width), side(height)))
    };
    let image = match reduced_picture(path, 0, least) {
        Some(picture) => picture.image,
        None if crate::is_document(path) || Header::of(path).kind == Kind::Document => {
            crate::load_image(path)?
        }
        None => crate::guarded(path, || Ok(read(path, 1)?.image))?,
    };
    no_longer_than(image, edge).ok_or_else(|| PhotoError::Invalid("invalid image size".to_owned()))
}

/// How many times smaller a picture of `size` may be read for it to stay at least `least` (both in the same direction): a
/// power of two, which a JPEG can be read at, and by which a photo's sides are divided without a rest (a part of a pixel
/// left over at the end puts all the others a little beside their place).
pub(crate) fn step(size: (u32, u32), least: (u32, u32)) -> u32 {
    let most = (size.0 / least.0.max(1)).min(size.1 / least.1.max(1));
    1 << most.max(1).ilog2()
}

/// The least a picture of the menus keeps when it is made smaller: one and a half times the largest frame.
pub(crate) const MENU_DETAIL: (u32, u32) = (2880, 1620);

/// How many times smaller a picture of `size`, larger than a document may be, is read for the menus.
pub(crate) fn step_for_menus(size: (u32, u32)) -> u32 {
    let longest = (MAX_DIMENSION, MAX_DIMENSION);
    let long = size.0.max(size.1);
    step(size, MENU_DETAIL).max(step((long, long), longest))
}

/// `image`, read whole, as a document of the menus: as it is, or made smaller when it has many pixels (a document has four
/// numbers for each) or is larger than a document may be.
pub(crate) fn for_menus(image: Image8) -> Option<Image8> {
    let size = (image.width, image.height);
    let large = u64::from(size.0) * u64::from(size.1) >= LARGE_PICTURE;
    if !large && size.0.max(size.1) <= MAX_DIMENSION {
        return Some(image);
    }
    no_longer_than(averaged(image, step_for_menus(size))?, MAX_DIMENSION)
}

/// The picture at `path` made `step` times smaller while it is read (a JPEG at most: 2, 4 or 8 times).
///
/// # Errors
///
/// When the picture is too large, or cannot be read.
pub(crate) fn read(path: &Path, step: u32) -> Result<ReducedPicture, PhotoError> {
    let error = |message: String| PhotoError::Io {
        path: path.display().to_string(),
        message,
    };
    let header = Header::of(path);
    let too_large = |most: u64| {
        let (width, height) = header.size?;
        let large = width.max(height) > MOST_SIDE || u64::from(width) * u64::from(height) > most;
        large.then(|| {
            error(format!(
                "a picture of {width} x {height} pixels is too large (at most {MOST_SIDE} each way and {} megapixels)",
                most / 1_000_000
            ))
        })
    };
    if let Some(error) = too_large(MOST_PIXELS) {
        return Err(error);
    }
    // What is left of it is kept whole (M6.1078: a damaged picture of 625 megapixels, which could not be read smaller, was
    // begun once more in its full size).
    let made_smaller = u64::from(step.max(1)).pow(2);
    if let Some(error) = too_large(MOST_WHOLE.saturating_mul(made_smaller)) {
        return Err(error);
    }
    if let Some(picture) = in_parts(path, &header, step) {
        return Ok(picture);
    }
    // Another kind, or a file that is damaged: what its header says is all that is known of the memory it takes.
    if let Some(error) = too_large(MOST_WHOLE) {
        return Err(error);
    }
    let image = whole(path)?;
    let size = (image.width, image.height);
    let image = averaged(image, step).ok_or_else(|| error("invalid image size".to_owned()))?;
    Ok(ReducedPicture { image, size })
}

/// The picture at `path` read whole, upright and in sRGB: by craft-image-codecs, else by PhotoCraft's reader.
fn whole(path: &Path) -> Result<Image8, PhotoError> {
    if let Some(still) = own_still(path)
        && still != OwnStill::Layered
        && let Ok(image) = still.read(path)
    {
        return Ok(image);
    }
    let bytes = read_bytes(path)?;
    let options = DecodeOptions {
        limits: limits(),
        ..DecodeOptions::default()
    };
    if let Ok(image) = craft_image_codecs::decode_with(&bytes, &options) {
        let (width, height) = image.dimensions();
        if let Ok(rgba) = image.into_rgba8(&limits()) {
            return Ok(Image8 {
                width,
                height,
                rgba,
            });
        }
    }
    crate::refuse_a_lying_jpeg(path, &bytes)?;
    let imported =
        photocraft_io::import(file_name(path), &bytes).map_err(|error| PhotoError::Io {
            path: path.display().to_string(),
            message: error.to_string(),
        })?;
    image_from_rgba8(flatten(&imported.document).to_rgba8())
}

/// The JPEG, PNG or TIFF at `path`, whose headers say `header`, read a part at a time; `None` for another file, or one that
/// is not read so.
pub(crate) fn in_parts(path: &Path, header: &Header, step: u32) -> Option<ReducedPicture> {
    let (width, height) = header.size?;
    let image = match header.kind {
        Kind::Jpeg if step >= 2 => {
            let step = (1u32 << step.ilog2()).min(MOST_JPEG_STEP);
            let bytes = read_bytes(path).ok()?;
            let read = crate::jpeg::read(&bytes, usize::try_from(step).ok()?)?;
            let pixels = read.pixels;
            let rgba = match read.channels {
                1 => pixels
                    .iter()
                    .flat_map(|&grey| [grey, grey, grey, 255])
                    .collect(),
                _ => {
                    let pixels = pixels.as_chunks::<3>().0.iter();
                    pixels.flat_map(|&[r, g, b]| [r, g, b, 255]).collect()
                }
            };
            Image8 {
                width: u32::try_from(read.width).ok()?,
                height: u32::try_from(read.height).ok()?,
                rgba,
            }
        }
        Kind::Png => png(path, step)?,
        // (Its colours are converted as it is read: those of four inks cannot be averaged first.)
        Kind::Tiff => {
            return Some(ReducedPicture {
                image: upright(tiff(path, (width, height), step)?, header.orientation)?,
                size: header.upright((width, height)),
            });
        }
        _ => return None,
    };
    let image = header.in_srgb(image)?;
    Some(ReducedPicture {
        image: upright(image, header.orientation)?,
        size: header.upright((width, height)),
    })
}

/// Where the seven passes of an interlaced PNG begin and how far apart their pixels are: across, down (PNG 8.1).
const ADAM7: [[usize; 4]; 7] = [
    [0, 0, 8, 8],
    [4, 0, 8, 8],
    [0, 4, 4, 8],
    [2, 0, 4, 4],
    [0, 2, 2, 4],
    [1, 0, 2, 2],
    [0, 1, 1, 2],
];

/// Whether a PNG file of `length` bytes is long enough for a picture of `size` with `bits` a pixel (M6.1078: room was made
/// for one of 25,000 x 25,000 pixels that was to come from some hundred bytes). RFC 1951 3.2.5: two bits give 258 bytes at
/// most.
fn can_hold(length: u64, (width, height): (u32, u32), bits: u64) -> bool {
    const MOST_DEFLATED: u64 = 258 * 8 / 2;
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    pixels.saturating_mul(bits) / 8 / MOST_DEFLATED <= length
}

/// The PNG at `path`, each pixel of the result the average of `step` x `step` of its pixels.
fn png(path: &Path, step: u32) -> Option<Image8> {
    let file = File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let file = BufReader::with_capacity(1 << 20, file);
    let mut decoder = png::Decoder::new(file);
    // A palette's colours, and transparent ones as an alpha channel.
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().ok()?;
    let (colour, depth) = reader.output_color_type();
    let (width, height) = (reader.info().width, reader.info().height);
    let interlaced = reader.info().interlaced;
    let bits = u64::try_from(reader.info().bits_per_pixel()).ok()?;
    if !can_hold(length, (width, height), bits) {
        return None;
    }
    // Its passes are added up in a picture of its own, of sixteen bytes a pixel.
    let pixels = u64::from(width.div_ceil(step)) * u64::from(height.div_ceil(step));
    if interlaced && pixels > LARGE_PICTURE {
        return None;
    }
    let wide = match depth {
        png::BitDepth::Eight => false,
        png::BitDepth::Sixteen => true,
        _ => return None,
    };
    let channels = colour.samples();
    let mut sums = Sums::new((width, height), step, interlaced)?;
    let row_pixels = |sums: &mut Sums, line: &[u8], (x, y): (usize, usize), across: usize| {
        if wide {
            let samples = line.as_chunks::<2>().0.iter();
            let samples = samples.map(|sample| f32::from(u16::from_be_bytes(*sample)) / 257.0);
            sums.add(samples, channels, (x, y), across);
        } else {
            sums.add(
                line.iter().map(|sample| f32::from(*sample)),
                channels,
                (x, y),
                across,
            );
        }
    };
    let (columns, rows) = (usize::try_from(width).ok()?, usize::try_from(height).ok()?);
    if interlaced {
        for [x, y, across, down] in ADAM7 {
            // A pass without pixels has no rows.
            if x >= columns {
                continue;
            }
            for y in (y..rows).step_by(down) {
                row_pixels(&mut sums, reader.next_row().ok()??.data(), (x, y), across);
            }
        }
    } else {
        for y in 0..rows {
            let row = reader.next_row().ok()??;
            match (channels, wide) {
                (1, false) => sums.add_opaque::<1>(row.data(), y),
                (3, false) => sums.add_opaque::<3>(row.data(), y),
                _ => row_pixels(&mut sums, row.data(), (0, y), 1),
            }
        }
    }
    sums.finish()
}

/// The most bytes of a strip of a TIFF: some have the whole picture in one.
const MOST_STRIP: u64 = 1 << 30;
/// How many pixels of a TIFF are converted at once, about.
const PIXELS_AT_ONCE: usize = 1 << 22;

/// The TIFF at `path`, of `size` pixels as it is stored, each pixel of the result the average of `step` x `step` of its
/// pixels, in sRGB. Whatever it holds (inks, a palette, numbers of 16 or 32 bits) is read by craft-image-codecs as a whole
/// one is, some strips or rows of tiles at a time.
fn tiff(path: &Path, size: (u32, u32), step: u32) -> Option<Image8> {
    /// The reading is given up.
    struct Stop;
    impl From<CodecError> for Stop {
        fn from(_: CodecError) -> Self {
            Self
        }
    }
    let bytes = read_bytes(path).ok()?;
    let own = own_still(path);
    let most = Limits::new(MOST_SIDE, MOST_SIDE, MOST_PIXELS, MOST_STRIP);
    let mut bands = TiffBands::open(&bytes, None, &most).ok()?;
    // (A file whose first picture is a thumbnail of the one that is shown.)
    if bands.dimensions() != size {
        return None;
    }
    let profile = bands.icc.clone();
    let width = usize::try_from(size.0).ok()?;
    let mut sums = Sums::new(size, step, false)?;
    let mut next = 0u32;
    let mut add = |left: u32, top: u32, band: &Image| {
        // Whole rows, one after another.
        if (left, top, band.width()) != (0, next, size.0) {
            return None;
        }
        next = top.checked_add(band.height())?;
        let row = band.data().len().checked_div(band.height() as usize)?;
        let rows = (PIXELS_AT_ONCE / width.max(1)).max(1);
        let tops = (usize::try_from(top).ok()?..).step_by(rows);
        for (top, part) in tops.zip(band.data().chunks(row.checked_mul(rows)?)) {
            let height = u32::try_from(part.len().checked_div(row)?).ok()?;
            let part = Image::from_raw(
                size.0,
                height,
                band.layout(),
                band.sample_type(),
                part.to_vec(),
            );
            let rgba = srgb_pixels(own, part.ok()?.with_icc(profile.clone())).ok()?;
            for (y, line) in (top..).zip(rgba.chunks_exact(width.checked_mul(4)?)) {
                sums.add(line.iter().map(|sample| f32::from(*sample)), 4, (0, y), 1);
            }
        }
        Some(())
    };
    bands
        .decode(|left, top, band| add(left, top, band).ok_or(Stop))
        .ok()?;
    (next == size.1).then(|| sums.finish())?
}

/// The pixels of a smaller picture being added up: each colour times its alpha, and the alphas.
struct Sums {
    /// The whole picture's size.
    size: (usize, usize),
    step: usize,
    width: usize,
    height: usize,
    /// The rows being added up: all of them (`whole`), or the one at `row`.
    cells: Vec<[f32; 4]>,
    whole: bool,
    row: usize,
    rgba: Vec<u8>,
}

impl Sums {
    /// For a picture of `size`; `whole`: its pixels come in any order, not row by row.
    fn new(size: (u32, u32), step: u32, whole: bool) -> Option<Self> {
        let side =
            |length: u32| usize::try_from((length + step / 2).checked_div(step)?.max(1)).ok();
        let (width, height) = (side(size.0)?, side(size.1)?);
        let count = width.checked_mul(height)?;
        Some(Self {
            size: (usize::try_from(size.0).ok()?, usize::try_from(size.1).ok()?),
            step: usize::try_from(step).ok()?,
            width,
            height,
            cells: vec![[0.0; 4]; if whole { count } else { width }],
            whole,
            row: 0,
            rgba: Vec::with_capacity(count.checked_mul(4)?),
        })
    }

    /// The cells the picture's row `y` is added to; `None` for one that is cut.
    fn cells_of(&mut self, y: usize) -> Option<&mut [[f32; 4]]> {
        let row = y / self.step;
        if row >= self.height {
            return None;
        }
        if !self.whole && row != self.row {
            self.finish_row();
            self.row = row;
        }
        let first = if self.whole { row * self.width } else { 0 };
        self.cells.get_mut(first..first + self.width)
    }

    /// Adds the row `y` of a picture without transparent parts, of `N` bytes a pixel (1: grey, 3): [`Sums::add`], at a
    /// third of its time.
    fn add_opaque<const N: usize>(&mut self, line: &[u8], y: usize) {
        let step = self.step;
        let Some(cells) = self.cells_of(y) else {
            return;
        };
        // The last pixels are cut when they are fewer than half a step.
        for (cell, pixels) in cells
            .iter_mut()
            .zip(line.as_chunks::<N>().0.chunks(step.max(1)))
        {
            let mut sums = [0u32; N];
            for pixel in pixels {
                for (sum, value) in sums.iter_mut().zip(pixel) {
                    *sum += u32::from(*value);
                }
            }
            for (cell, sum) in cell.iter_mut().zip(sums.iter().cycle()).take(3) {
                *cell += *sum as f32;
            }
            cell[3] += pixels.len() as f32;
        }
    }

    /// Adds a row's pixels, of `channels` samples each (0 to 255; the second of two and the fourth an alpha), the first
    /// at (`x`, `y`) and the others `across` pixels apart.
    fn add(
        &mut self,
        samples: impl Iterator<Item = f32>,
        channels: usize,
        (x, y): (usize, usize),
        across: usize,
    ) {
        let step = self.step;
        let Some(cells) = self.cells_of(y) else {
            return;
        };
        let mut samples = samples;
        let mut next = || samples.next();
        let mut at = x;
        while let Some(value) = next() {
            let pixel = match channels {
                1 => [value, value, value, 255.0],
                2 => [value, value, value, next().unwrap_or(0.0)],
                _ => [
                    value,
                    next().unwrap_or(0.0),
                    next().unwrap_or(0.0),
                    if channels == 4 {
                        next().unwrap_or(0.0)
                    } else {
                        255.0
                    },
                ],
            };
            let [red, green, blue, alpha] = pixel;
            // The last pixels are cut when they are fewer than half a step.
            if let Some(cell) = cells.get_mut(at / step) {
                let part = alpha / 255.0;
                for (sum, value) in
                    cell.iter_mut()
                        .zip([red * part, green * part, blue * part, part])
                {
                    *sum += value;
                }
            }
            at += across;
        }
    }

    /// Writes the rows added up.
    fn finish_row(&mut self) {
        let rows = if self.whole { 0 } else { self.row };
        // (The last cells may have fewer pixels than a step.)
        let covered = |at: usize, length: usize| {
            ((at + 1) * self.step)
                .min(length)
                .saturating_sub(at * self.step)
        };
        for (line, cells) in (rows..).zip(self.cells.chunks_exact_mut(self.width.max(1))) {
            let down = covered(line, self.size.1);
            for (column, cell) in cells.iter_mut().enumerate() {
                let count = (down * covered(column, self.size.0)) as f32;
                let [red, green, blue, alpha] = std::mem::take(cell);
                let byte = |value: f32| (value + 0.5) as u8;
                let colour = |sum: f32| if alpha > 0.0 { byte(sum / alpha) } else { 0 };
                let opacity = byte(alpha * 255.0 / count);
                self.rgba
                    .extend([colour(red), colour(green), colour(blue), opacity]);
            }
        }
    }

    fn finish(mut self) -> Option<Image8> {
        self.finish_row();
        Some(Image8 {
            width: u32::try_from(self.width).ok()?,
            height: u32::try_from(self.height).ok()?,
            rgba: self.rgba,
        })
        .filter(|image| image.rgba.len() == self.width * self.height * 4)
    }
}

/// `image`, each pixel of the result the average of `step` x `step` of its pixels.
fn averaged(image: Image8, step: u32) -> Option<Image8> {
    if step <= 1 {
        return Some(image);
    }
    let mut sums = Sums::new((image.width, image.height), step, false)?;
    let stride = usize::try_from(image.width).ok()?.checked_mul(4)?;
    for (y, line) in image.rgba.chunks_exact(stride).enumerate() {
        sums.add(line.iter().map(|sample| f32::from(*sample)), 4, (0, y), 1);
    }
    sums.finish()
}

/// `image` with its sides in proportion and the longer one `longest`, when it is longer: each pixel the average of what it
/// covers.
fn no_longer_than(image: Image8, longest: u32) -> Option<Image8> {
    let (width, height) = (image.width, image.height);
    let long = width.max(height);
    if long <= longest {
        return Some(image);
    }
    let side = |length: u32| {
        let side = (u64::from(length) * u64::from(longest) + u64::from(long) / 2) / u64::from(long);
        u32::try_from(side).ok().map(|side| side.max(1))
    };
    scaled(&image, (side(width)?, side(height)?))
}

/// `image` made `size` with the area filter, its colours by their alpha.
fn scaled(image: &Image8, size: (u32, u32)) -> Option<Image8> {
    use crate::taps::{Enlarge, ONE, axis_taps};
    let length = |side: u32| usize::try_from(side).ok().filter(|side| *side > 0);
    let (width, height) = (length(image.width)?, length(image.height)?);
    let (across, down) = (length(size.0)?, length(size.1)?);
    let part = |weight: &i32| *weight as f32 / ONE as f32;
    let columns = axis_taps(width, across, Enlarge::Linear);
    let rows = axis_taps(height, down, Enlarge::Linear);
    let mut rgba = Vec::with_capacity(across.checked_mul(down)?.checked_mul(4)?);
    // A source row made the new width; those a row of the result takes follow each other, so few are kept.
    let line = |y: usize| -> Option<Vec<[f32; 4]>> {
        let start = y.checked_mul(width)?.checked_mul(4)?;
        let pixels = image.rgba.get(start..start.checked_add(width * 4)?)?;
        let pixels = pixels.as_chunks::<4>().0;
        let made = columns.iter().map(|taps| {
            let mut sum = [0f32; 4];
            let covered = pixels.get(taps.first..).unwrap_or_default();
            for (pixel, weight) in covered.iter().zip(&taps.weights) {
                let alpha = f32::from(pixel[3]) / 255.0 * part(weight);
                for (sum, value) in sum.iter_mut().zip(pixel).take(3) {
                    *sum += f32::from(*value) * alpha;
                }
                sum[3] += alpha;
            }
            sum
        });
        Some(made.collect())
    };
    let mut kept: std::collections::VecDeque<(usize, Vec<[f32; 4]>)> =
        std::collections::VecDeque::new();
    for taps in &rows {
        let wanted = taps.first..taps.first + taps.weights.len();
        while kept.front().is_some_and(|(y, _)| *y < wanted.start) {
            kept.pop_front();
        }
        let next = kept.back().map_or(wanted.start, |(y, _)| y + 1);
        for y in next..wanted.end {
            kept.push_back((y, line(y)?));
        }
        let mut sums = vec![[0f32; 4]; across];
        for ((_, line), weight) in kept.iter().zip(&taps.weights) {
            let weight = part(weight);
            for (sum, value) in sums.as_flattened_mut().iter_mut().zip(line.as_flattened()) {
                *sum += value * weight;
            }
        }
        for [red, green, blue, alpha] in sums {
            let byte = |value: f32| (value + 0.5) as u8;
            let colour = |sum: f32| if alpha > 0.0 { byte(sum / alpha) } else { 0 };
            rgba.extend([
                colour(red),
                colour(green),
                colour(blue),
                byte(alpha * 255.0),
            ]);
        }
    }
    Some(Image8 {
        width: size.0,
        height: size.1,
        rgba,
    })
}

/// `image` turned and mirrored as Exif's orientation says (1: as it is).
fn upright(image: Image8, orientation: u16) -> Option<Image8> {
    if !(2..=8).contains(&orientation) {
        return Some(image);
    }
    let (width, height) = (
        usize::try_from(image.width).ok()?,
        usize::try_from(image.height).ok()?,
    );
    let pixels = image.rgba.as_chunks::<4>().0;
    let sideways = orientation >= 5;
    let (out_width, out_height) = if sideways {
        (height, width)
    } else {
        (width, height)
    };
    let mut rgba = Vec::with_capacity(image.rgba.len());
    for y in 0..out_height {
        for x in 0..out_width {
            let (right, bottom) = (out_width - 1 - x, out_height - 1 - y);
            // The stored pixel (column, row) that is shown at (x, y).
            let (column, row) = match orientation {
                2 => (right, y),
                3 => (right, bottom),
                4 => (x, bottom),
                5 => (y, x),
                6 => (y, right),
                7 => (bottom, right),
                _ => (bottom, x),
            };
            rgba.extend_from_slice(pixels.get(row * width + column)?);
        }
    }
    Some(Image8 {
        width: u32::try_from(out_width).ok()?,
        height: u32::try_from(out_height).ok()?,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::{can_hold, png};

    /// M6.1078: a PNG whose header says more than the file can hold is refused before room is made for it; a blank one,
    /// as small as a file of its size can be, is read.
    #[test]
    fn a_png_too_short_for_its_size_is_refused_at_once() {
        let dir = disccraft_test_support::TempDir::new("photo-blank").unwrap();
        let path = dir.path().join("blank.png");
        let (width, height) = (3_000u32, 2_000u32);
        let mut encoder = png::Encoder::new(std::fs::File::create(&path).unwrap(), width, height);
        encoder.set_compression(png::Compression::High);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&vec![0; 6_000_000]).unwrap();
        writer.finish().unwrap();
        let length = std::fs::metadata(&path).unwrap().len();
        assert!(length < 12_000, "{length}");
        assert!(can_hold(length, (width, height), 8));
        let image = png(&path, 8).unwrap();
        assert_eq!((image.width, image.height), (375, 250));
        // One of 25,000 x 25,000 of a bit each, as zlib writes it, and one that only says so.
        assert!(can_hold(76_139, (25_000, 25_000), 1));
        assert!(!can_hold(700, (25_000, 25_000), 1));
        assert!(!can_hold(700, (u32::MAX, u32::MAX), 64));
    }
}
