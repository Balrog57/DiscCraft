//! M6.952: the encoder looks at the frames after each before it codes it ([`Encoder::set_look_ahead`]): the parts of an I
//! or P picture that the pictures after it are predicted from are quantised finer than those that are soon gone.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use craft_video::mpeg2::{Decoder, Picture};
use disccraft_mpeg2venc::encoder::{
    CodedPicture, Encoder, EncoderConfig, Format, GopStart, Scan, SceneCuts,
};
use disccraft_mpeg2venc::{Frame420, Standard};

const WIDTH: usize = 720;
const HEIGHT: usize = 480;
/// The columns from here on are new in every frame; those before it stand still.
const NEW_FROM: usize = 480;

/// Frame `t` of a detailed wall that stands still beside water that runs: noise drawn over the wall's brightness, new in
/// every frame.
fn frame(t: usize) -> Frame420 {
    let hash = |x: usize, y: usize, t: usize| -> f64 {
        let mut n = (x as u32).wrapping_mul(0x9E37_79B1)
            ^ (y as u32).wrapping_mul(0x85EB_CA77)
            ^ (t as u32).wrapping_mul(0xC2B2_AE3D);
        n = (n ^ (n >> 15)).wrapping_mul(0x2C1B_3C6D);
        f64::from((n ^ (n >> 13)) % 1000) / 1000.0 - 0.5
    };
    let y = (0..WIDTH * HEIGHT)
        .map(|at| {
            let (x, y) = (at % WIDTH, at / WIDTH);
            let (fx, fy) = (x as f64, y as f64);
            let wall = 120.0 + 40.0 * (fx / 9.0).sin() * (fy / 11.0).cos();
            let grain = if x < NEW_FROM {
                24.0 * hash(x / 2, y / 2, 0)
            } else {
                40.0 * hash(x / 3, y / 3, t + 1)
            };
            (wall + grain).round().clamp(16.0, 235.0) as u8
        })
        .collect();
    Frame420 {
        width: WIDTH as u16,
        height: HEIGHT as u16,
        y,
        cb: vec![120; WIDTH * HEIGHT / 4],
        cr: vec![134; WIDTH * HEIGHT / 4],
    }
}

/// The mean over the pictures of the luma's PSNR within `columns`.
fn psnr(decoded: &[Picture], sources: &[Frame420], columns: std::ops::Range<usize>) -> f64 {
    let mut sum = 0.0;
    for (picture, source) in decoded.iter().zip(sources) {
        let mut error = 0.0;
        for (made, meant) in picture.y.chunks(WIDTH).zip(source.y.chunks(WIDTH)) {
            error += made[columns.clone()]
                .iter()
                .zip(&meant[columns.clone()])
                .map(|(&a, &b)| (f64::from(a) - f64::from(b)).powi(2))
                .sum::<f64>();
        }
        sum += 10.0 * (255.0 * 255.0 * (columns.len() * HEIGHT) as f64 / error.max(1.0)).log10();
    }
    sum / sources.len() as f64
}

fn gop_start(at: usize) -> GopStart {
    match at {
        0 => GopStart::Closed,
        _ if at.is_multiple_of(15) => GopStart::Open,
        _ => GopStart::Continue,
    }
}

/// `sources` coded with two B pictures and a GOP every 15 frames: the pictures in coding order, and the encoder's own
/// decoded ones by their place in display order (those it still had after each call).
fn encode(
    sources: &[Frame420],
    (bitrate, interlaced, look_ahead, looks): (u32, bool, bool, bool),
) -> (Vec<CodedPicture>, Vec<(u64, Frame420)>) {
    let mut encoder = Encoder::new(EncoderConfig {
        standard: Standard::Ntsc,
        gop_size: 15,
        bitrate,
        max_bitrate: 9_000_000,
        wide: false,
        format: Format::Sd,
        pulldown: false,
    })
    .unwrap();
    encoder.set_b_frames(2);
    encoder.set_open_gops(true);
    encoder.set_reconstruct_all(true);
    encoder.set_look_ahead(look_ahead);
    if interlaced {
        encoder.set_interlaced(true);
    }
    // As a DVD's one pass: what every frame costs is known before.
    let mut scan = Scan::new();
    scan.set_open_gops(true);
    let mut cuts = SceneCuts::new();
    for (at, frame) in sources.iter().enumerate() {
        scan.push_look(&cuts.look(frame), gop_start(at));
    }
    encoder.set_scan(scan);
    encoder.set_frame_count(sources.len() as u64);
    let mut cuts = SceneCuts::new();
    let mut coded: Vec<CodedPicture> = Vec::new();
    let mut own = Vec::new();
    for at in 0..=sources.len() {
        let made = match sources.get(at) {
            Some(frame) => {
                let start = gop_start(at);
                if looks {
                    encoder.push_look(frame, &cuts.look(frame), start)
                } else {
                    encoder.push(frame, start)
                }
            }
            None => encoder.flush(),
        }
        .unwrap();
        if let Some(last) = made.last() {
            own.push((last.display, encoder.reconstruction().unwrap().clone()));
        }
        coded.extend(made);
    }
    (coded, own)
}

fn decode(coded: &[CodedPicture]) -> Vec<Picture> {
    let mut es: Vec<u8> = coded
        .iter()
        .flat_map(|picture| picture.data.clone())
        .collect();
    es.extend_from_slice(&[0, 0, 1, 0xB7]);
    let mut decoder = Decoder::new();
    let mut pictures = Vec::new();
    for (index, range) in craft_video::mpeg2::access_units(&es)
        .into_iter()
        .enumerate()
    {
        pictures.extend(decoder.decode(&es[range], index as i64).unwrap());
    }
    pictures.extend(decoder.flush());
    assert_eq!(decoder.errors(), 0, "{:?}", decoder.last_error());
    pictures
}

/// A wall that stands still beside running water, at the same rate: the wall, seen again in every picture, comes out
/// nearer the source, and so does the whole, though the water gives some of its bits up.
#[test]
fn what_stays_in_the_picture_is_coded_finer() {
    let sources: Vec<Frame420> = (0..45).map(frame).collect();
    let measure = |look_ahead: bool| {
        let (coded, _) = encode(&sources, (3_500_000, false, look_ahead, true));
        let bytes: usize = coded.iter().map(|picture| picture.data.len()).sum();
        let decoded = decode(&coded);
        assert_eq!(decoded.len(), sources.len());
        (
            bytes as f64,
            psnr(&decoded, &sources, 0..NEW_FROM),
            psnr(&decoded, &sources, NEW_FROM..WIDTH),
            psnr(&decoded, &sources, 0..WIDTH),
        )
    };
    let (before, after) = (measure(false), measure(true));
    eprintln!("bytes, wall, water, whole: {before:.2?} -> {after:.2?}");
    assert!((after.0 / before.0 - 1.0).abs() < 0.03);
    assert!(after.1 > before.1 + 0.5, "the wall");
    assert!(after.3 > before.3 - 0.1, "the whole");
}

/// The macroblocks' own quantisers are read as they were written: a decoder makes the pictures the encoder had, of
/// progressive frames and of frames with the field tools, at a fine quantiser and at the coarsest.
#[test]
fn the_pictures_decode_as_the_encoder_had_them() {
    let sources: Vec<Frame420> = (0..32).map(frame).collect();
    for (bitrate, interlaced) in [
        (3_500_000, false),
        (8_500_000, false),
        (1_000_000, false),
        (4_000_000, true),
        (1_000_000, true),
    ] {
        let (coded, own) = encode(&sources, (bitrate, interlaced, true, true));
        let decoded = decode(&coded);
        assert_eq!(decoded.len(), sources.len(), "{bitrate} {interlaced}");
        assert!(own.len() > 4);
        for (display, picture) in own {
            let made = &decoded[display as usize];
            let worst = made
                .y
                .iter()
                .zip(&picture.y)
                .map(|(a, b)| a.abs_diff(*b))
                .max();
            // (Two inverse DCTs may round apart, and that builds up over a GOP.)
            assert!(
                worst <= Some(3),
                "{bitrate} {interlaced}: picture {display} is {worst:?} off"
            );
        }
    }
}

/// The frames wait for those after them, and all come back: the same pictures, of the same types, in the same order as
/// without the look-ahead, also when the encoder looks at the frames itself.
#[test]
fn the_pictures_come_back_in_the_same_order() {
    let sources: Vec<Frame420> = (0..40).map(frame).collect();
    let order = |look_ahead: bool, looks: bool| {
        encode(&sources, (4_000_000, false, look_ahead, looks))
            .0
            .iter()
            .map(|picture| {
                let stats = picture.stats;
                (
                    picture.display,
                    picture.gop_start,
                    stats.intra,
                    stats.bidirectional,
                )
            })
            .collect::<Vec<_>>()
    };
    let plain = order(false, true);
    assert_eq!(plain.len(), sources.len());
    assert_eq!(order(true, true), plain);
    let (with_looks, _) = encode(&sources, (4_000_000, false, true, true));
    let (without, _) = encode(&sources, (4_000_000, false, true, false));
    assert!(with_looks == without, "looked at by the encoder itself");
}
