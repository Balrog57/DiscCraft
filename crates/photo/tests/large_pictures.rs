//! Pictures longer than a document may be (M6.1045): panoramas and large scans, made smaller while they are read.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::{Path, PathBuf};

use craft_cms::Builtin;
use craft_image_codecs::{ChannelLayout, EncodeOptions, Format, Image, encode};
use disccraft_photo::{
    Image8, is_read, load_image, load_menu_background, picture_size, reduced_picture, small_picture,
};
use disccraft_test_support::TempDir;

/// The longest side of a picture as a document (a menu's picture).
const LONGEST: u32 = 8192;
const WIDTH: u32 = 10_000;
const HEIGHT: u32 = 240;
/// The four quarters of a test picture: the top left, the top right, the bottom left, the bottom right.
const QUARTERS: [[u8; 3]; 4] = [[200, 40, 40], [40, 180, 60], [40, 60, 200], [128, 128, 128]];

/// A picture of [`QUARTERS`], with `rest` after each colour (an alpha).
fn quarters(rest: &[u8]) -> Vec<u8> {
    let mut pixels = Vec::new();
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let quarter = usize::from(y >= HEIGHT / 2) * 2 + usize::from(x >= WIDTH / 2);
            pixels.extend_from_slice(&QUARTERS[quarter]);
            pixels.extend_from_slice(rest);
        }
    }
    pixels
}

/// The middles of the four quarters of `image`.
fn middles(image: &Image8) -> [[u8; 4]; 4] {
    let at = |x: u32, y: u32| {
        let at = (((y * image.height / 4) * image.width + x * image.width / 4) * 4) as usize;
        image.rgba[at..at + 4].try_into().unwrap()
    };
    [at(1, 1), at(3, 1), at(1, 3), at(3, 3)]
}

fn assert_quarters(image: &Image8, expected: [[u8; 4]; 4], within: u8, what: &str) {
    for (got, expected) in middles(image).into_iter().zip(expected) {
        let near = got
            .iter()
            .zip(expected)
            .all(|(got, expected)| got.abs_diff(expected) <= within);
        assert!(near, "{what}: {got:?} for {expected:?}");
    }
}

fn opaque([r, g, b]: [u8; 3]) -> [u8; 4] {
    [r, g, b, 255]
}

fn file(dir: &TempDir, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn encoded(image: &Image, format: Format) -> Vec<u8> {
    encode(image, format, &EncodeOptions::default()).unwrap()
}

fn panorama() -> Image {
    Image::from_u8(WIDTH, HEIGHT, ChannelLayout::Rgb, quarters(&[])).unwrap()
}

/// A panorama is a menu's picture, as long as one may be, whatever kind its file is; its size is the file's. It was
/// refused ("too large").
#[test]
fn a_panorama_is_a_picture_of_a_menu() {
    let dir = TempDir::new("photo-panorama").unwrap();
    let panorama = panorama();
    for (name, format) in [
        ("wide.png", Format::Png),
        ("wide.jpg", Format::Jpeg),
        ("wide.tif", Format::Tiff),
    ] {
        let path = file(&dir, name, &encoded(&panorama, format));
        assert_eq!(picture_size(&path).unwrap(), (WIDTH, HEIGHT), "{name}");
        for image in [load_image(&path), load_menu_background(&path)] {
            let image = image.unwrap();
            let height = (HEIGHT * LONGEST + WIDTH / 2) / WIDTH;
            assert_eq!((image.width, image.height), (LONGEST, height), "{name}");
            assert_quarters(&image, QUARTERS.map(opaque), 2, name);
        }
    }
}

/// Its colours are those its profile says, as a smaller picture's are.
#[test]
fn a_panorama_keeps_the_colours_of_its_profile() {
    let dir = TempDir::new("photo-panorama-profile").unwrap();
    let profile = Builtin::AdobeRgbCompat.profile().to_bytes().to_vec();
    let small = quarters(&[])
        .as_chunks::<{ (WIDTH * 3) as usize }>()
        .0
        .iter()
        .flat_map(|row| row[(WIDTH * 3 / 2 - 60) as usize..][..120].to_vec())
        .collect();
    let small = Image::from_u8(40, HEIGHT, ChannelLayout::Rgb, small).unwrap();
    for (name, format) in [("wide.png", Format::Png), ("wide.jpg", Format::Jpeg)] {
        let with = |image: Image| encoded(&image.with_icc(Some(profile.clone())), format);
        let wide = load_image(&file(&dir, name, &with(panorama()))).unwrap();
        let small =
            load_image(&file(&dir, &format!("small-{name}"), &with(small.clone()))).unwrap();
        assert_eq!(wide.width, LONGEST);
        // (The red's and the green's numbers are far from sRGB's.)
        assert!(middles(&small)[0][0] > QUARTERS[0][0] + 20);
        // (The JPEG's own rounding, stretched by the profile.)
        assert_quarters(&wide, middles(&small), 4, name);
    }
}

/// A picture with transparent parts keeps them, and their colours do not run into the others.
#[test]
fn a_panorama_keeps_its_transparent_parts() {
    let dir = TempDir::new("photo-panorama-alpha").unwrap();
    let mut pixels = quarters(&[255]);
    // Every other column transparent, and green: half there, of the colour of the others.
    for pixel in pixels.as_chunks_mut::<8>().0 {
        pixel[4..8].copy_from_slice(&[0, 255, 0, 0]);
    }
    let image = Image::from_u8(WIDTH, HEIGHT, ChannelLayout::Rgba, pixels).unwrap();
    let path = file(&dir, "stripes.png", &encoded(&image, Format::Png));
    let image = load_image(&path).unwrap();
    assert_eq!(image.width, LONGEST);
    // (8,192 pixels of 10,000: each is of one or two columns.)
    for quarter in 0..4 {
        let (x, y) = (quarter % 2 * 2 + 1, quarter / 2 * 2 + 1);
        let row = y * image.height / 4 * image.width;
        let from = ((row + x * image.width / 4) * 4) as usize;
        let mut alphas = 0u32;
        for pixel in image.rgba[from..from + 400].as_chunks::<4>().0 {
            alphas += u32::from(pixel[3]);
            let colour = QUARTERS[quarter as usize];
            let near = pixel.iter().zip(colour).all(|(a, b)| a.abs_diff(b) <= 3);
            assert!(near || pixel[3] < 3, "{pixel:?} for {colour:?}");
        }
        assert!((120..136).contains(&(alphas / 100)), "{alphas}");
    }
}

/// A panorama stored on its side (Exif's orientation) is upright, and its size is the upright one.
#[test]
fn a_panorama_stored_on_its_side_is_upright() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/jpeg/long_turned.jpg");
    assert_eq!(picture_size(&path).unwrap(), (48, 9000));
    let image = load_image(&path).unwrap();
    assert_eq!((image.width, image.height), (44, LONGEST));
    // Stored: more red to the right, more blue to the bottom. Turned a quarter clockwise: down and to the left.
    let at = |x: u32, y: u32| &image.rgba[((y * image.width + x) * 4) as usize..][..4];
    assert!(at(22, 100)[0] < 10 && at(22, 8000)[0] > 240);
    assert!(at(2, 4000)[2] > 220 && at(41, 4000)[2] < 35);
}

/// A layered document of that size is still too large: its layers would have to be made smaller.
#[test]
fn a_layered_document_that_long_is_too_large() {
    let dir = TempDir::new("photo-long-document").unwrap();
    let header: [&[u8]; 4] = [
        b"8BPS\0\x01\0\0\0\0\0\0\0\x03",
        &HEIGHT.to_be_bytes(),
        &WIDTH.to_be_bytes(),
        &[0, 8, 0, 3],
    ];
    let path = file(&dir, "long.psd", &header.concat());
    let error = load_image(&path).unwrap_err().to_string();
    assert!(error.contains("10000 x 240"), "{error}");
}

/// M6.1046: a thumbnail of any of them has the picture's shape and colours, and the picture is not kept for it.
#[test]
fn a_small_picture_has_the_shape_and_the_colours() {
    let dir = TempDir::new("photo-small").unwrap();
    let panorama = panorama();
    for (name, format) in [
        ("wide.png", Format::Png),
        ("wide.jpg", Format::Jpeg),
        ("wide.tif", Format::Tiff),
        ("wide.bmp", Format::Bmp),
    ] {
        let path = file(&dir, name, &encoded(&panorama, format));
        let image = small_picture(&path, 1000).unwrap();
        assert_eq!((image.width, image.height), (1000, 24), "{name}");
        assert_quarters(&image, QUARTERS.map(opaque), 2, name);
        assert!(!is_read(&path), "{name}");
        // One smaller than asked for stays as it is.
        let image = small_picture(&path, 20_000).unwrap();
        assert_eq!((image.width, image.height), (WIDTH, HEIGHT), "{name}");
    }
}

/// M6.1046: a photo is read no smaller than it is asked for, and its own size is told; one that would have to be read whole
/// for that is left to the other readers.
#[test]
fn a_photo_is_read_as_large_as_it_is_needed() {
    let dir = TempDir::new("photo-as-needed").unwrap();
    let panorama = panorama();
    for (name, format) in [
        ("wide.png", Format::Png),
        ("wide.jpg", Format::Jpeg),
        ("wide.tif", Format::Tiff),
    ] {
        let path = file(&dir, name, &encoded(&panorama, format));
        let read = |least| reduced_picture(&path, 0, |_| Some(least));
        for (least, size) in [
            ((5000, 120), (5000, 120)),
            ((2400, 50), (2500, 60)),
            ((4000, 60), (5000, 120)),
        ] {
            let picture = read(least).unwrap();
            assert_eq!(picture.size, (WIDTH, HEIGHT), "{name}");
            let image = &picture.image;
            assert_eq!((image.width, image.height), size, "{name} {least:?}");
            assert_quarters(image, QUARTERS.map(opaque), 2, name);
        }
        assert!(read((5001, 10)).is_none(), "{name}");
        let few = u64::from(WIDTH * HEIGHT) + 1;
        assert!(reduced_picture(&path, few, |_| Some((100, 100))).is_none());
    }
    let path = file(&dir, "wide.bmp", &encoded(&panorama, Format::Bmp));
    assert!(reduced_picture(&path, 0, |_| Some((100, 100))).is_none());
}

/// How the pixels of a TIFF are parted.
#[derive(Clone, Copy)]
enum Parts {
    /// Strips of so many rows.
    Strips(u32),
    /// Tiles of so many pixels across and down.
    Tiles(u32, u32),
    /// A strip for each of a pixel's samples.
    Planes,
}

/// A TIFF, uncompressed, of `size` pixels whose samples of `bits` bits `pixel` gives, with the tags `more` (a tag, its
/// values as SHORTs) beside the ones every picture has.
fn tiff(
    size: (u32, u32),
    (photometric, bits, samples): (u32, u32, u32),
    parts: Parts,
    more: &[(u16, Vec<u32>)],
    pixel: impl Fn(u32, u32) -> Vec<u16>,
) -> Vec<u8> {
    // The samples `of` a pixel in the rectangle, rows of whole bytes; nothing but zeros outside the picture.
    let part = |left: u32, top: u32, across: u32, down: u32, of: std::ops::Range<u32>| {
        let mut bytes = Vec::new();
        for y in top..top + down {
            let mut row = Vec::new();
            for x in left..left + across {
                let inside = x < size.0 && y < size.1;
                let pixel = if inside {
                    pixel(x, y)
                } else {
                    vec![0; samples as usize]
                };
                row.extend(of.clone().map(|sample| pixel[sample as usize]));
            }
            match bits {
                1 => bytes.extend(row.chunks(8).map(|bits| {
                    bits.iter()
                        .enumerate()
                        .fold(0, |byte, (at, bit)| byte | (*bit as u8) << (7 - at))
                })),
                8 => bytes.extend(row.iter().map(|sample| *sample as u8)),
                _ => bytes.extend(row.iter().flat_map(|sample| sample.to_le_bytes())),
            }
        }
        bytes
    };
    let mut tags: Vec<(u16, Vec<u32>)> = more.to_vec();
    let (chunks, places, lengths): (Vec<Vec<u8>>, u16, u16) = match parts {
        Parts::Strips(rows) => {
            tags.push((278, vec![rows]));
            let tops = (0..size.1).step_by(rows as usize);
            let strip = |top: u32| part(0, top, size.0, rows.min(size.1 - top), 0..samples);
            (tops.map(strip).collect(), 273, 279)
        }
        Parts::Planes => {
            tags.extend([(278, vec![size.1]), (284, vec![2])]);
            let plane = |sample: u32| part(0, 0, size.0, size.1, sample..sample + 1);
            ((0..samples).map(plane).collect(), 273, 279)
        }
        Parts::Tiles(across, down) => {
            tags.extend([(322, vec![across]), (323, vec![down])]);
            let tops = (0..size.1).step_by(down as usize);
            let tiles = tops.flat_map(|top| {
                let lefts = (0..size.0).step_by(across as usize);
                lefts.map(move |left| (left, top))
            });
            let tile = |(left, top)| part(left, top, across, down, 0..samples);
            (tiles.map(tile).collect(), 324, 325)
        }
    };
    tags.extend([
        (256, vec![size.0]),
        (257, vec![size.1]),
        (258, vec![bits; samples as usize]),
        (259, vec![1]),
        (262, vec![photometric]),
        (277, vec![samples]),
        (
            lengths,
            chunks.iter().map(|chunk| chunk.len() as u32).collect(),
        ),
    ]);
    let mut file = b"II*\0\0\0\0\0".to_vec();
    let mut at = Vec::new();
    for chunk in &chunks {
        at.push(file.len() as u32);
        file.extend(chunk);
    }
    tags.push((places, at));
    tags.sort();
    // The places and the lengths are LONGs; values of more than four bytes are beside the directory.
    let mut directory = (tags.len() as u16).to_le_bytes().to_vec();
    for (tag, values) in tags {
        let long = tag == places || tag == lengths;
        let mut bytes: Vec<u8> = values
            .iter()
            .flat_map(|value| value.to_le_bytes()[..if long { 4 } else { 2 }].to_vec())
            .collect();
        if bytes.len() > 4 {
            file.resize(file.len().next_multiple_of(2), 0);
            let place = file.len() as u32;
            file.extend(&bytes);
            bytes = place.to_le_bytes().to_vec();
        }
        bytes.resize(4, 0);
        directory.extend(tag.to_le_bytes());
        directory.extend(if long { 4u16 } else { 3 }.to_le_bytes());
        directory.extend((values.len() as u32).to_le_bytes());
        directory.extend(bytes);
    }
    directory.extend([0; 4]);
    file.resize(file.len().next_multiple_of(2), 0);
    let place = file.len() as u32;
    file[4..8].copy_from_slice(&place.to_le_bytes());
    file.extend(directory);
    file
}

/// M6.1079: a TIFF read some rows at a time is the averages of the whole one, whatever it holds and however it is
/// parted. It was read whole first, with four bytes a pixel and more beside the file.
#[test]
fn a_tiff_read_in_parts_is_the_averages_of_the_whole_one() {
    let dir = TempDir::new("photo-tiff-parts").unwrap();
    let size = (150u32, 110u32);
    let level = |x: u32, y: u32, of: u32| (40 + (x + 2 * y * (of + 1) / 3 + of * 30) % 200) as u16;
    let samples = |count: u32| move |x: u32, y: u32| (0..count).map(|of| level(x, y, of)).collect();
    let colours = (0..768).map(|at| at * 37 % 256 * 257).collect::<Vec<u32>>();
    let strips = Parts::Strips(7);
    let wide = |x: u32, y: u32| (0..3).map(|of| level(x, y, of) * 257 + 100).collect();
    let dots = |x: u32, y: u32| vec![u16::from((x / 3 + y / 5).is_multiple_of(2))];
    let turned = |way| [(274, vec![way])];
    let files = [
        ("strips", tiff(size, (2, 8, 3), strips, &[], samples(3))),
        (
            "one strip",
            tiff(size, (2, 8, 3), Parts::Strips(110), &[], samples(3)),
        ),
        (
            "tiles",
            tiff(size, (2, 8, 3), Parts::Tiles(64, 48), &[], samples(3)),
        ),
        (
            "planes",
            tiff(size, (2, 8, 3), Parts::Planes, &[], samples(3)),
        ),
        ("16 bits", tiff(size, (2, 16, 3), strips, &[], wide)),
        ("grey", tiff(size, (1, 8, 1), strips, &[], samples(1))),
        (
            "white is zero",
            tiff(size, (0, 8, 1), strips, &[], samples(1)),
        ),
        ("one bit", tiff(size, (0, 1, 1), strips, &[], dots)),
        (
            "palette",
            tiff(size, (3, 8, 1), strips, &[(320, colours)], samples(1)),
        ),
        ("inks", tiff(size, (5, 8, 4), strips, &[], samples(4))),
        (
            "alpha",
            tiff(size, (2, 8, 4), strips, &[(338, vec![2])], samples(4)),
        ),
        (
            "turned left",
            tiff(size, (2, 8, 3), strips, &turned(8), samples(3)),
        ),
        (
            "turned right",
            tiff(
                size,
                (2, 8, 3),
                Parts::Tiles(64, 48),
                &turned(6),
                samples(3),
            ),
        ),
    ];
    for (name, bytes) in files {
        let path = file(&dir, &format!("{name}.tif"), &bytes);
        let whole = load_image(&path).unwrap();
        let picture = reduced_picture(&path, 0, |(width, height)| Some((width / 2, height / 2)));
        let picture = picture.unwrap_or_else(|| panic!("{name}: not read in parts"));
        let sideways = name.starts_with("turned");
        let shown = if sideways { (size.1, size.0) } else { size };
        assert_eq!((whole.width, whole.height), shown, "{name}");
        assert_eq!(picture.size, shown, "{name}");
        let (width, height) = (shown.0 / 2, shown.1 / 2);
        assert_eq!((picture.image.width, picture.image.height), (width, height));
        let sample = |x: u32, y: u32, of: u32| {
            f64::from(whole.rgba[((y * whole.width + x) * 4 + of) as usize])
        };
        for (at, pixel) in picture.image.rgba.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = (at as u32 % width * 2, at as u32 / width * 2);
            let four = [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)];
            let alpha: f64 = four.iter().map(|(x, y)| sample(*x, *y, 3)).sum();
            for of in 0..3 {
                // (A colour counts as much as it is opaque.)
                let sum: f64 = four
                    .iter()
                    .map(|(x, y)| sample(*x, *y, of) * sample(*x, *y, 3))
                    .sum();
                let off = f64::from(pixel[of as usize]) - sum / alpha;
                assert!(off.abs() <= 1.5, "{name} at {x}, {y}: {off} off");
            }
            assert!((f64::from(pixel[3]) - alpha / 4.0).abs() <= 1.0, "{name}");
        }
    }
}

/// M6.1079: a large picture of a kind that is read whole is given smaller at once, and one that is not large is left to
/// be read as any picture.
#[test]
fn a_large_picture_of_another_kind_is_given_smaller() {
    let dir = TempDir::new("photo-large-others").unwrap();
    // A BMP of 256 greys, its rows from the top.
    let bmp = |width: u32, height: u32| {
        let mut bytes = b"BM\0\0\0\0\0\0\0\0\x36\x04\0\0\x28\0\0\0".to_vec();
        bytes.extend(width.to_le_bytes());
        bytes.extend((height as i32).wrapping_neg().to_le_bytes());
        bytes.extend([1, 0, 8, 0]);
        bytes.extend([0; 24]);
        bytes.extend((0..=255u8).flat_map(|grey| [grey, grey, grey, 0]));
        let row: Vec<u8> = (0..width)
            .map(|x| if x < width / 2 { 60 } else { 190 })
            .collect();
        bytes.extend(row.repeat(height as usize));
        bytes
    };
    let least = |(width, height): (u32, u32)| Some((width / 4, height / 4));
    let large = file(&dir, "large.bmp", &bmp(6_000, 4_000));
    let picture = reduced_picture(&large, 0, least).unwrap();
    assert_eq!(picture.size, (6_000, 4_000));
    assert_eq!((picture.image.width, picture.image.height), (1_500, 1_000));
    let pixels = picture.image.rgba.as_chunks::<4>().0;
    assert_eq!(
        [pixels[600_100], pixels[601_400]],
        [[60, 60, 60, 255], [190, 190, 190, 255]]
    );
    let small = file(&dir, "small.bmp", &bmp(600, 400));
    assert!(reduced_picture(&small, 0, least).is_none());
}
