//! Pictures whose colours are not sRGB's, and HEIC and AVIF pictures (M6.797): what is read of their headers, and
//! that they come out in sRGB, the same alone and through PhotoCraft's documents.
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
    Image8, OwnStill, load_image, load_menu_background, own_still, picture_size, small_picture,
};
use disccraft_test_support::TempDir;

const WIDTH: u32 = 64;
const HEIGHT: u32 = 48;
/// The four quarters of the test picture: the top left, the top right, the bottom left, the bottom right.
const QUARTERS: [[u8; 3]; 4] = [[200, 40, 40], [40, 180, 60], [40, 60, 200], [128, 128, 128]];
/// [`QUARTERS`] as Adobe RGB (1998) numbers, in sRGB. By hand from its definition (gamma 563/256, its primaries to XYZ
/// at D50 to sRGB's); the green is out of sRGB's gamut (its red under 0).
const FROM_ADOBE_RGB: [[u8; 3]; 4] = [[233, 35, 35], [0, 181, 42], [20, 57, 205], [129, 129, 129]];

/// The quarters of a picture, interleaved.
fn quarters<const N: usize>(colours: [[u8; N]; 4]) -> Vec<u8> {
    (0..HEIGHT)
        .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
        .flat_map(|(x, y)| colours[usize::from(y >= HEIGHT / 2) * 2 + usize::from(x >= WIDTH / 2)])
        .collect()
}

/// The middles of the four quarters of `image`.
fn middles(image: &Image8) -> [[u8; 4]; 4] {
    let at = |x: u32, y: u32| {
        let at = (((y * image.height / 4) * image.width + x * image.width / 4) * 4) as usize;
        image.rgba[at..at + 4].try_into().unwrap()
    };
    [at(1, 1), at(3, 1), at(1, 3), at(3, 3)]
}

/// Whether `image`'s quarters are `expected`, opaque, within `within` of each number.
fn assert_quarters(image: &Image8, expected: [[u8; 3]; 4], within: u8, what: &str) {
    for (got, expected) in middles(image).into_iter().zip(expected) {
        let near = got[..3]
            .iter()
            .zip(expected)
            .all(|(got, expected)| got.abs_diff(expected) <= within);
        assert!(near && got[3] == 255, "{what}: {got:?} for {expected:?}");
    }
}

fn rgb() -> Image {
    Image::from_u8(WIDTH, HEIGHT, ChannelLayout::Rgb, quarters(QUARTERS)).unwrap()
}

/// Writes `bytes` as `name` in `dir`.
fn file(dir: &TempDir, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn profile(builtin: Builtin) -> Option<Vec<u8>> {
    Some(builtin.profile().to_bytes().to_vec())
}

/// The segment `marker` holding `data`.
fn segment(marker: u8, data: &[u8]) -> Vec<u8> {
    let length = u16::try_from(data.len() + 2).unwrap();
    [&[0xff, marker], &length.to_be_bytes()[..], data].concat()
}

/// `jpeg` with `segments` right after its start marker.
fn with_segments(jpeg: &[u8], segments: &[Vec<u8>]) -> Vec<u8> {
    [&jpeg[..2], &segments.concat(), &jpeg[2..]].concat()
}

/// A Photoshop document of one flat RGB picture, with the image resources `resources`.
fn document(resources: &[(u16, &[u8], &[u8])]) -> Vec<u8> {
    let mut section = Vec::new();
    for (number, name, data) in resources {
        section.extend_from_slice(b"8BIM");
        section.extend_from_slice(&number.to_be_bytes());
        section.push(u8::try_from(name.len()).unwrap());
        section.extend_from_slice(name);
        if name.len() % 2 == 0 {
            section.push(0);
        }
        section.extend_from_slice(&u32::try_from(data.len()).unwrap().to_be_bytes());
        section.extend_from_slice(data);
        if data.len() % 2 == 1 {
            section.push(0);
        }
    }
    let mut bytes = b"8BPS\0\x01\0\0\0\0\0\0\0\x03".to_vec();
    bytes.extend_from_slice(&HEIGHT.to_be_bytes());
    bytes.extend_from_slice(&WIDTH.to_be_bytes());
    // 8 bits, RGB, no colour mode data.
    bytes.extend_from_slice(&[0, 8, 0, 3, 0, 0, 0, 0]);
    bytes.extend_from_slice(&u32::try_from(section.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(&section);
    // No layers; the picture, its planes as they are.
    bytes.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
    let picture = quarters(QUARTERS);
    for plane in 0..3 {
        bytes.extend(picture.iter().skip(plane).step_by(3));
    }
    bytes
}

/// A PNG, JPEG, TIFF or WebP picture with the profile of Adobe RGB or Display P3 comes out in sRGB, the same alone and
/// as a document; one with sRGB's, or none, is left to the other readers.
#[test]
fn a_picture_with_a_profile_is_shown_in_srgb() {
    let dir = TempDir::new("photo-still-profile").unwrap();
    for (format, extension, within) in [
        (Format::Png, "png", 1),
        (Format::Tiff, "tif", 1),
        (Format::WebP, "webp", 1),
        // Its own losses.
        (Format::Jpeg, "jpg", 5),
    ] {
        let options = EncodeOptions::default();
        let plain = encode(&rgb(), format, &options).unwrap();
        let path = file(&dir, &format!("plain.{extension}"), &plain);
        assert_eq!(own_still(&path), None, "{extension}");
        let srgb = encode(&rgb().with_icc(profile(Builtin::Srgb)), format, &options).unwrap();
        let path = file(&dir, &format!("srgb.{extension}"), &srgb);
        assert_eq!(own_still(&path), None, "{extension}");

        let adobe = rgb().with_icc(profile(Builtin::AdobeRgbCompat));
        let adobe = encode(&adobe, format, &options).unwrap();
        let path = file(&dir, &format!("adobe.{extension}"), &adobe);
        assert_eq!(own_still(&path), Some(OwnStill::Profiled), "{extension}");
        let image = OwnStill::Profiled.read(&path).unwrap();
        assert_eq!((image.width, image.height), (WIDTH, HEIGHT));
        assert_quarters(&image, FROM_ADOBE_RGB, within, extension);
        assert_eq!(load_menu_background(&path).unwrap(), image, "{extension}");
        assert_eq!(load_image(&path).unwrap(), image, "{extension}");

        let p3 = rgb().with_icc(profile(Builtin::DisplayP3));
        let path = file(
            &dir,
            &format!("p3.{extension}"),
            &encode(&p3, format, &options).unwrap(),
        );
        assert_eq!(own_still(&path), Some(OwnStill::Profiled), "{extension}");
        // A more saturated red than the same numbers in sRGB, the same grey.
        let [red, _, _, grey] = middles(&OwnStill::Profiled.read(&path).unwrap());
        assert!(red[0] > 210 && red[1] < 30, "{extension}: {red:?}");
        assert!(grey[0].abs_diff(128) <= 1, "{extension}: {grey:?}");
    }
}

/// A profile in two segments, in the wrong order, and fill bytes before a marker.
#[test]
fn a_jpeg_profile_is_put_together() {
    const PROFILE: &[u8] = b"ICC_PROFILE\0";
    let dir = TempDir::new("photo-still-segments").unwrap();
    let jpeg = encode(&rgb(), Format::Jpeg, &EncodeOptions::default()).unwrap();
    let adobe = profile(Builtin::AdobeRgbCompat).unwrap();
    let (first, second) = adobe.split_at(adobe.len() / 2);
    let part = |number: u8, data: &[u8]| segment(0xe2, &[PROFILE, &[number, 2], data].concat());
    let path = file(
        &dir,
        "parts.jpg",
        &with_segments(&jpeg, &[part(2, second), vec![0xff, 0xff], part(1, first)]),
    );
    assert_eq!(own_still(&path), Some(OwnStill::Profiled));
    assert_quarters(&load_image(&path).unwrap(), FROM_ADOBE_RGB, 5, "parts");
    // Half of it is no profile.
    let path = file(&dir, "half.jpg", &with_segments(&jpeg, &[part(1, first)]));
    assert_eq!(own_still(&path), None);
}

/// Exif data of a camera: an uncalibrated ColorSpace or sRGB's, and the interoperability index.
fn exif(little: bool, colour_space: u16, index: &[u8; 4]) -> Vec<u8> {
    let short = |value: u16| {
        if little {
            value.to_le_bytes()
        } else {
            value.to_be_bytes()
        }
    };
    let long = |value: u32| {
        if little {
            value.to_le_bytes()
        } else {
            value.to_be_bytes()
        }
    };
    let entry = |tag: u16, kind: u16, count: u32, value: [u8; 4]| {
        [&short(tag)[..], &short(kind), &long(count), &value].concat()
    };
    let [a, b] = short(colour_space);
    [
        b"Exif\0\0".to_vec(),
        if little {
            b"II*\0".to_vec()
        } else {
            b"MM\0*".to_vec()
        },
        long(8).to_vec(),
        // IFD0 at 8: the Exif IFD at 26.
        short(1).to_vec(),
        entry(0x8769, 4, 1, long(26)),
        long(0).to_vec(),
        // The Exif IFD: ColorSpace, the interoperability IFD at 56.
        short(2).to_vec(),
        entry(0xa001, 3, 1, [a, b, 0, 0]),
        entry(0xa005, 4, 1, long(56)),
        long(0).to_vec(),
        // The interoperability IFD: its index.
        short(1).to_vec(),
        entry(0x0001, 2, 4, *index),
        long(0).to_vec(),
    ]
    .concat()
}

/// A camera set to Adobe RGB that stores no profile (DCF's optional colour space) is told by its Exif data.
#[test]
fn a_camera_s_adobe_rgb_without_a_profile_is_known() {
    let dir = TempDir::new("photo-still-exif").unwrap();
    let jpeg = encode(&rgb(), Format::Jpeg, &EncodeOptions::default()).unwrap();
    for little in [false, true] {
        for (colour_space, index, expected) in [
            (0xffff, b"R03\0", Some(OwnStill::AdobeRgb)),
            (0xffff, b"R98\0", None),
            (1, b"R98\0", None),
            (1, b"R03\0", None),
        ] {
            let exif = segment(0xe1, &exif(little, colour_space, index));
            let path = file(&dir, "camera.jpg", &with_segments(&jpeg, &[exif]));
            assert_eq!(
                own_still(&path),
                expected,
                "{little} {colour_space} {index:?}"
            );
        }
    }
    let exif = segment(0xe1, &exif(true, 0xffff, b"R03\0"));
    let path = file(&dir, "adobe.jpg", &with_segments(&jpeg, &[exif]));
    let image = OwnStill::AdobeRgb.read(&path).unwrap();
    assert_quarters(&image, FROM_ADOBE_RGB, 5, "R03");
    assert_eq!(load_menu_background(&path).unwrap(), image);
}

/// A CMYK picture without a profile has coated paper's colours, not the inks taken for what they leave of the light.
#[test]
fn a_cmyk_picture_without_a_profile_has_a_press_s_colours() {
    let dir = TempDir::new("photo-still-cmyk").unwrap();
    let inks = [
        [0, 200, 200, 20],
        [200, 0, 200, 20],
        [200, 180, 0, 20],
        [0, 0, 0, 0],
    ];
    let image = Image::from_u8(WIDTH, HEIGHT, ChannelLayout::Cmyk, quarters(inks)).unwrap();
    for (format, extension) in [(Format::Jpeg, "jpg"), (Format::Tiff, "tif")] {
        let bytes = encode(&image, format, &EncodeOptions::default()).unwrap();
        let path = file(&dir, &format!("cmyk.{extension}"), &bytes);
        assert_eq!(own_still(&path), Some(OwnStill::Cmyk), "{extension}");
        let image = OwnStill::Cmyk.read(&path).unwrap();
        // Red, green, blue and the paper (ink by ink: 235,51,51 and 50,235,51 and 51,69,235).
        let [red, green, blue, paper] = middles(&image);
        assert!(red[0] > 195 && (50..90).contains(&red[1]), "{red:?}");
        assert!((130..170).contains(&green[1]), "{green:?}");
        assert!((115..155).contains(&blue[2]), "{blue:?}");
        assert!(paper[..3].iter().all(|v| *v >= 254), "{paper:?}");
        assert_eq!(load_menu_background(&path).unwrap(), image, "{extension}");
    }
}

/// A Photoshop document in Adobe RGB is composited in its own colours and shown in sRGB; one in sRGB, or with no
/// profile, as it was.
#[test]
fn a_document_with_a_profile_is_shown_in_srgb() {
    let dir = TempDir::new("photo-still-document").unwrap();
    let adobe = profile(Builtin::AdobeRgbCompat).unwrap();
    let srgb = profile(Builtin::Srgb).unwrap();
    let path = file(
        &dir,
        "adobe.psd",
        // After another resource, of an odd size and with a name.
        &document(&[
            (1060, b"two", &[1, 2, 3]),
            (1005, b"", &[0; 16]),
            (1039, b"", &adobe),
        ]),
    );
    assert_eq!(own_still(&path), Some(OwnStill::Layered));
    let image = load_menu_background(&path).unwrap();
    assert_quarters(&image, FROM_ADOBE_RGB, 1, "document");
    assert_eq!(load_image(&path).unwrap(), image);
    assert_eq!(OwnStill::Layered.read(&path).unwrap(), image);
    let pages = disccraft_photo::load_menu_pages(&path).unwrap();
    assert_quarters(&pages.shared, FROM_ADOBE_RGB, 1, "pages");
    for (name, resources) in [
        ("srgb.psd", vec![(1039, &b""[..], &srgb[..])]),
        ("no.psd", vec![]),
    ] {
        let path = file(&dir, name, &document(&resources));
        assert_eq!(own_still(&path), None, "{name}");
        assert_quarters(&load_image(&path).unwrap(), QUARTERS, 0, name);
    }
}

fn data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name)
}

/// A HEIC picture (written by Windows) and an AVIF one (by ffmpeg's libaom) are read.
#[test]
fn heic_and_avif_pictures_are_read() {
    // Windows codes the picture with BT.709's matrix and does not say so: BT.601's is H.265's reading of that, and
    // ffmpeg's.
    let as_601 = [[186, 22, 42], [51, 201, 63], [41, 52, 192], [128, 128, 128]];
    for (name, what, colours) in [
        ("four_colours.heic", OwnStill::Heic, as_601),
        ("four_colours.avif", OwnStill::Avif, QUARTERS),
    ] {
        let path = data(name);
        assert_eq!(own_still(&path), Some(what), "{name}");
        assert_eq!(picture_size(&path).unwrap(), (640, 480), "{name}");
        let image = load_image(&path).unwrap();
        assert_quarters(&image, colours, 2, name);
        assert_eq!(what.read(&path).unwrap(), image, "{name}");
    }
}

/// The HEIF file `bytes` with the property `kind` holding `data` given to its first item: at the end of the property
/// container, the item's associations one longer, and every item's place moved by what that takes.
fn with_property(bytes: &[u8], kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let find = |kind: &[u8; 4]| bytes.windows(4).position(|at| at == kind).unwrap() - 4;
    let number = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    let (ipco, ipma, iloc) = (find(b"ipco"), find(b"ipma"), find(b"iloc"));
    let property = [
        &u32::try_from(data.len() + 8).unwrap().to_be_bytes()[..],
        kind,
        data,
    ]
    .concat();
    let grown = u32::try_from(property.len() + 1).unwrap();
    let mut out = bytes.to_vec();
    let mut grow = |at: usize, by: u32| {
        out[at..at + 4].copy_from_slice(&(number(at) + by).to_be_bytes());
    };
    grow(find(b"meta"), grown);
    grow(find(b"iprp"), grown);
    grow(ipco, grown - 1);
    grow(ipma, 1);
    // Version 0, offsets and lengths of 4 bytes, no base offset: each item's number, data reference, one extent.
    assert_eq!(bytes[iloc + 8..iloc + 14], [0, 0, 0, 0, 0x44, 0]);
    for item in 0..usize::from(bytes[iloc + 15]) {
        grow(iloc + 16 + item * 14 + 6, grown);
    }
    // The properties there are: one after another in the container.
    let end = ipco + usize::try_from(number(ipco)).unwrap();
    let mut properties = 0u8;
    let mut at = ipco + 8;
    while at < end {
        at += usize::try_from(number(at)).unwrap();
        properties += 1;
    }
    // Version 0: the entries' number, the first item's, how many associations it has.
    let count = ipma + 18;
    out[count] += 1;
    let last = count + 1 + usize::from(bytes[count]);
    out.insert(last, properties + 1);
    out.splice(end..end, property);
    out
}

/// M6.797: a phone's HEIC picture in Display P3 (here: one in Adobe RGB) comes out in sRGB, and one turned in the hand
/// upright.
#[test]
fn heif_pictures_with_a_profile_and_turned_ones() {
    let dir = TempDir::new("photo-still-heif").unwrap();
    let icc = profile(Builtin::AdobeRgbCompat).unwrap();
    for (name, what) in [
        ("four_colours.heic", OwnStill::Heic),
        ("four_colours.avif", OwnStill::Avif),
    ] {
        let whole = std::fs::read(data(name)).unwrap();
        let plain = middles(&load_image(&data(name)).unwrap());
        let colour = with_property(&whole, b"colr", &[b"prof", &icc[..]].concat());
        let path = file(&dir, name, &colour);
        assert_eq!(own_still(&path), Some(what), "{name}");
        let image = load_image(&path).unwrap();
        let red = middles(&image)[0];
        // A more saturated red than the same numbers in sRGB; the grey stays.
        assert!(red[0] > plain[0][0] + 25, "{name}: {red:?}");
        assert!(middles(&image)[3][0].abs_diff(128) <= 2, "{name}");
        if what == OwnStill::Avif {
            assert_quarters(&image, FROM_ADOBE_RGB, 3, name);
        }
        assert_eq!(load_menu_background(&path).unwrap(), image, "{name}");

        // `irot`: one quarter turn against the clock. The top right comes to the top left.
        let turned = file(&dir, name, &with_property(&whole, b"irot", &[1]));
        let image = load_image(&turned).unwrap();
        assert_eq!((image.width, image.height), (480, 640), "{name}");
        assert_eq!(picture_size(&turned).unwrap(), (480, 640), "{name}");
        let [top_left, top_right, bottom_left, bottom_right] = plain;
        for (got, expected) in
            middles(&image)
                .into_iter()
                .zip([top_right, bottom_right, top_left, bottom_left])
        {
            assert!(
                got.iter()
                    .zip(expected)
                    .all(|(got, expected)| got.abs_diff(expected) <= 2),
                "{name}: {got:?} for {expected:?}"
            );
        }
    }
}

/// Files cut short and changed bytes: an answer or an error, never a panic.
#[test]
fn hostile_pictures_do_not_panic() {
    let dir = TempDir::new("photo-still-hostile").unwrap();
    let options = EncodeOptions::default();
    let adobe = rgb().with_icc(profile(Builtin::AdobeRgbCompat));
    let jpeg = encode(&adobe, Format::Jpeg, &options).unwrap();
    let camera = with_segments(
        &encode(&rgb(), Format::Jpeg, &options).unwrap(),
        &[segment(0xe1, &exif(false, 0xffff, b"R03\0"))],
    );
    let icc = profile(Builtin::AdobeRgbCompat).unwrap();
    let primaries = [
        31_270u32, 32_900, 64_000, 33_000, 21_000, 71_000, 15_000, 6_000,
    ];
    let primaries = primaries
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect();
    let files = [
        jpeg,
        camera,
        encode(&adobe, Format::Png, &options).unwrap(),
        encode(&adobe, Format::Tiff, &options).unwrap(),
        encode(&adobe, Format::WebP, &options).unwrap(),
        document(&[(1039, b"", &icc)]),
        std::fs::read(data("four_colours.heic")).unwrap(),
        std::fs::read(data("four_colours.avif")).unwrap(),
        png_with(
            &[[200, 40, 40]; 8],
            &[(b"gAMA", vec![0, 0, 217, 4]), (b"cHRM", primaries)],
        ),
        png_with(&[[200, 40, 40]; 8], &[(b"cICP", vec![9, 18, 0, 1])]),
    ];
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state % (1 << 20)).unwrap()
    };
    for (number, whole) in files.iter().enumerate() {
        let path = dir.path().join(format!("hostile-{number}"));
        for round in 0..60 {
            let mut bytes = whole.clone();
            if round % 3 == 0 {
                bytes.truncate(next() % whole.len());
            } else {
                // Mostly in the headers.
                for _ in 0..1 + round % 5 {
                    let at = next() % whole.len().min(if round % 2 == 0 { 64 } else { 2048 });
                    bytes[at] = [0, 0xff, 0x7f, 0x80, (next() % 256) as u8][next() % 5];
                }
            }
            std::fs::write(&path, &bytes).unwrap();
            if let Some(still) = own_still(&path) {
                let _ = still.read(&path);
            }
        }
    }
}

/// A PNG of one row of `colours`, with `chunks` before its data.
fn png_with(colours: &[[u8; 3]], chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let check = |parts: &[&[u8]]| {
        let mut sum = u32::MAX;
        for byte in parts.concat() {
            sum ^= u32::from(byte);
            for _ in 0..8 {
                sum = if sum & 1 == 1 {
                    0xedb8_8320 ^ sum >> 1
                } else {
                    sum >> 1
                };
            }
        }
        !sum
    };
    let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        file.extend((data.len() as u32).to_be_bytes());
        file.extend(kind);
        file.extend(data);
        file.extend(check(&[kind, data]).to_be_bytes());
    };
    let width = (colours.len() as u32).to_be_bytes();
    chunk(
        b"IHDR",
        &[&width[..], &[0, 0, 0, 1, 8, 2, 0, 0, 0]].concat(),
    );
    for (kind, data) in chunks {
        chunk(kind, data);
    }
    let row = [&[0], colours.as_flattened()].concat();
    chunk(
        b"IDAT",
        &miniz_oxide::deflate::compress_to_vec_zlib(&row, 6),
    );
    chunk(b"IEND", &[]);
    file
}

/// M6.1081: a PNG that says its colours in numbers is shown in them, as a browser shows it (the expected values are
/// Edge's); one that says sRGB, or no more than a video's curve, stays as it is.
#[test]
fn a_png_s_numbers_for_its_colours_count() {
    const COLOURS: [[u8; 3]; 5] = [
        [200, 40, 40],
        [40, 180, 60],
        [40, 60, 200],
        [128, 128, 128],
        [90, 150, 210],
    ];
    const SRGB: [u32; 8] = [
        31_270, 32_900, 64_000, 33_000, 30_000, 60_000, 15_000, 6_000,
    ];
    let adobe = [
        31_270, 32_900, 64_000, 33_000, 21_000, 71_000, 15_000, 6_000,
    ];
    let gamma = |value: u32| (b"gAMA", value.to_be_bytes().to_vec());
    let primaries = |values: [u32; 8]| {
        let bytes = values.iter().flat_map(|value| value.to_be_bytes());
        (b"cHRM", bytes.collect::<Vec<u8>>())
    };
    let video = |primaries: u8, transfer: u8| (b"cICP", vec![primaries, transfer, 0, 1]);
    let srgb = (b"sRGB", vec![0]);
    let adobe_shown = [
        [233, 35, 35],
        [0, 181, 42],
        [20, 57, 205],
        [129, 129, 129],
        [36, 151, 213],
    ];
    let mac_shown = [
        [210, 53, 53],
        [53, 193, 77],
        [53, 77, 210],
        [146, 146, 146],
        [109, 167, 219],
    ];
    let linear_shown = [
        [229, 110, 110],
        [110, 219, 133],
        [110, 133, 229],
        [188, 188, 188],
        [160, 202, 234],
    ];
    let p3_shown = [
        [218, 0, 26],
        [0, 183, 30],
        [34, 61, 208],
        [128, 128, 128],
        [67, 152, 215],
    ];
    let dir = TempDir::new("photo-noted").unwrap();
    for (name, chunks, expected) in [
        (
            "adobe",
            vec![gamma(45_455), primaries(adobe)],
            Some(adobe_shown),
        ),
        ("mac", vec![gamma(55_556), primaries(SRGB)], Some(mac_shown)),
        ("gamma alone", vec![gamma(55_556)], Some(mac_shown)),
        (
            "linear",
            vec![gamma(100_000), primaries(SRGB)],
            Some(linear_shown),
        ),
        (
            "display p3",
            vec![video(12, 13), gamma(100_000)],
            Some(p3_shown),
        ),
        ("srgb's", vec![gamma(45_455), primaries(SRGB)], None),
        ("primaries alone", vec![primaries(adobe)], None),
        (
            "srgb first",
            vec![srgb, gamma(55_556), primaries(adobe)],
            None,
        ),
        (
            "a video's frame",
            vec![video(1, 1), primaries(SRGB), gamma(45_455)],
            None,
        ),
        ("an sd video's frame", vec![video(6, 6)], None),
        ("no gamma at all", vec![gamma(0), primaries(adobe)], None),
        (
            "no primaries at all",
            vec![gamma(55_556), primaries([0; 8])],
            None,
        ),
    ] {
        let path = dir.path().join(format!("{name}.png"));
        std::fs::write(&path, png_with(&COLOURS, &chunks)).unwrap();
        let own = own_still(&path);
        assert_eq!(own, expected.map(|_| OwnStill::Noted), "{name}");
        let image = load_image(&path).unwrap();
        // (A thumbnail's is read a row at a time.)
        let small = small_picture(&path, 8).unwrap();
        assert!(
            image
                .rgba
                .iter()
                .zip(&small.rgba)
                .all(|(a, b)| a.abs_diff(*b) <= 1)
        );
        let expected = expected.unwrap_or(COLOURS.map(|colour| colour.map(i32::from)));
        for (pixel, expected) in image.rgba.as_chunks::<4>().0.iter().zip(expected) {
            for (value, expected) in pixel.iter().zip(expected) {
                let off = i32::from(*value) - expected;
                assert!(off.abs() <= 2, "{name}: {pixel:?} for {expected:?}");
            }
        }
    }
}
