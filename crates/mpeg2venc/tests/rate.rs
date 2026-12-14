//! One-pass VBR's rate (M6.643): an easy sequence at a high rate takes the bits it is given (the quantiser can go fine
//! enough), and the first I picture takes about its share of the first GOP, not most of it. M6.740: the bits are
//! shared as a second pass shares them, a hard scene taking more than an easy one, and a sequence whose length the
//! encoder knows ends on its target. M6.744: a scene whose pictures the look-ahead makes mostly P pictures is spent on
//! evenly, not most at first.

use disccraft_mpeg2venc::encoder::{
    Encoder, EncoderConfig, GopStart, PictureStats, Scan, SceneCuts,
};
use disccraft_mpeg2venc::{Frame420, Standard};

const WIDTH: usize = 720;
const HEIGHT: usize = 480;

/// A gradient under fresh noise of ±`amplitude` every picture.
fn picture(t: usize, amplitude: i32) -> Frame420 {
    let mut y = vec![0u8; WIDTH * HEIGHT];
    let mut seed = 0x1357_9bdfu32 ^ (t as u32).wrapping_mul(0x9E37_79B9);
    for row in 0..HEIGHT {
        for col in 0..WIDTH {
            let base = 60 + (col * 100 / WIDTH) as i32 + (row * 40 / HEIGHT) as i32;
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = if amplitude == 0 {
                0
            } else {
                (seed >> 24) as i32 % (2 * amplitude + 1) - amplitude
            };
            if let Some(pixel) = y.get_mut(row * WIDTH + col) {
                *pixel = (base + noise).clamp(16, 235) as u8;
            }
        }
    }
    let chroma = (WIDTH / 2) * (HEIGHT / 2);
    Frame420 {
        width: WIDTH as u16,
        height: HEIGHT as u16,
        y,
        cb: vec![120; chroma],
        cr: vec![136; chroma],
    }
}

fn config(bitrate: u32) -> EncoderConfig {
    EncoderConfig {
        standard: Standard::Ntsc,
        gop_size: 12,
        bitrate,
        max_bitrate: 9_800_000,
        wide: false,
        format: Default::default(),
        pulldown: false,
    }
}

/// Encodes `frames` with two B pictures between references; each coded picture's stats, in coding order.
fn encode(bitrate: u32, frames: &[Frame420]) -> Result<Vec<PictureStats>, String> {
    let mut encoder = Encoder::new(config(bitrate)).map_err(|error| error.to_string())?;
    encoder.set_b_frames(2);
    let mut stats = Vec::new();
    for frame in frames {
        let coded = encoder
            .push_frame(frame, false)
            .map_err(|error| error.to_string())?;
        stats.extend(coded.iter().map(|picture| picture.stats));
    }
    let rest = encoder.flush().map_err(|error| error.to_string())?;
    stats.extend(rest.iter().map(|picture| picture.stats));
    Ok(stats)
}

/// The bits a picture of `bitrate` has on average (29.97 pictures a second).
fn frame_bits(bitrate: u32) -> f64 {
    f64::from(bitrate) * 1001.0 / 30000.0
}

/// M6.643: an easy sequence (a gradient under faint noise) at 8 Mbit/s takes most of its bits: the finest quantiser
/// (linear code 2, scale 4) had been reached long before, and the P and B pictures could go no finer than the I
/// picture's steps, so the sequence took a fraction of the rate it was given.
#[test]
fn an_easy_sequence_at_a_high_rate_takes_its_bits() -> Result<(), String> {
    let frames: Vec<Frame420> = (0..48).map(|t| picture(t, 3)).collect();
    let bitrate = 8_000_000;
    let stats = encode(bitrate, &frames)?;
    let bits: u64 = stats.iter().map(|picture| picture.bits).sum();
    let ratio = bits as f64 / (frame_bits(bitrate) * frames.len() as f64);
    eprintln!("easy sequence: {ratio:.2} of the target");
    assert!(ratio > 0.8, "{ratio}");
    Ok(())
}

/// M6.643: the first I picture of a hard sequence takes about its share of the first GOP: it had been coded at a fixed
/// fine quantiser before anything was known and took most of the GOP's bits, which the pictures after it paid back.
#[test]
fn the_first_picture_takes_about_its_share() -> Result<(), String> {
    let frames: Vec<Frame420> = (0..24).map(|t| picture(t, 30)).collect();
    let bitrate = 1_500_000;
    let stats = encode(bitrate, &frames)?;
    let first = stats.first().ok_or("no picture")?;
    assert!(first.intra);
    let gop = frame_bits(bitrate) * 12.0;
    let share = first.bits as f64 / gop;
    eprintln!("first I picture: {share:.2} of the first GOP's bits");
    assert!(share < 0.45, "{share}");
    Ok(())
}

/// Encodes `frames` with two B pictures between references, telling the encoder how many there are (M6.740): each
/// coded picture's place in display order and stats.
fn encode_counted(bitrate: u32, frames: &[Frame420]) -> Result<Vec<(u64, PictureStats)>, String> {
    let mut encoder = Encoder::new(config(bitrate)).map_err(|error| error.to_string())?;
    encoder.set_b_frames(2);
    encoder.set_frame_count(frames.len() as u64);
    let mut stats = Vec::new();
    for frame in frames {
        let coded = encoder
            .push_frame(frame, false)
            .map_err(|error| error.to_string())?;
        stats.extend(coded.iter().map(|picture| (picture.display, picture.stats)));
    }
    let rest = encoder.flush().map_err(|error| error.to_string())?;
    stats.extend(rest.iter().map(|picture| (picture.display, picture.stats)));
    Ok(stats)
}

/// M6.740: an easy scene (a still gradient) and then a hard one (fresh noise every picture), in one pass that knows the
/// sequence's length: the hard scene takes the bits the easy one leaves, and the sequence ends on its target (1.01 of
/// it, the hard scene 0.87). One pass had aimed every GOP at its nominal bits (Test Model 5), keeping savings for two
/// GOPs only: the easy scene could not spend its bits and the hard one did not get them (0.66 of the target, the hard
/// scene 0.56).
#[test]
fn one_pass_gives_a_hard_scene_the_bits_an_easy_one_leaves() -> Result<(), String> {
    let (easy, total) = (36_u64, 72_u64);
    let frames: Vec<Frame420> = (0..total)
        .map(|t| picture(t as usize, if t < easy { 0 } else { 12 }))
        .collect();
    let bitrate = 2_500_000;
    let stats = encode_counted(bitrate, &frames)?;
    let bits = |hard: bool| -> f64 {
        stats
            .iter()
            .filter(|(display, _)| (*display >= easy) == hard)
            .map(|(_, picture)| picture.bits as f64)
            .sum()
    };
    let target = frame_bits(bitrate) * total as f64;
    let ratio = (bits(false) + bits(true)) / target;
    let hard_share = bits(true) / target;
    eprintln!("easy then hard: {ratio:.3} of the target, the hard scene {hard_share:.3} of it");
    assert!((0.97..=1.03).contains(&ratio), "{ratio}");
    assert!(hard_share > 0.75, "{hard_share}");
    Ok(())
}

/// Encodes `frames` as [`encode_counted`] at `config`, after a scan of them (M6.741) when `scanned`: each coded
/// picture's place in display order, stats and bytes.
fn encode_scanned(
    config: EncoderConfig,
    frames: &[Frame420],
    scanned: bool,
) -> Result<Vec<(u64, PictureStats, Vec<u8>)>, String> {
    let mut encoder = Encoder::new(config).map_err(|error| error.to_string())?;
    encoder.set_b_frames(2);
    encoder.set_frame_count(frames.len() as u64);
    if scanned {
        let mut scan = Scan::new();
        for frame in frames {
            scan.push(frame, GopStart::Continue);
        }
        assert_eq!(scan.frames(), frames.len());
        encoder.set_scan(scan);
    }
    let mut pictures = Vec::new();
    for frame in frames {
        let coded = encoder
            .push_frame(frame, false)
            .map_err(|error| error.to_string())?;
        pictures.extend(coded.into_iter().map(|p| (p.display, p.stats, p.data)));
    }
    let rest = encoder.flush().map_err(|error| error.to_string())?;
    pictures.extend(rest.into_iter().map(|p| (p.display, p.stats, p.data)));
    Ok(pictures)
}

/// The bits of `pictures` shown before frame `split` and from it on.
fn split_bits(pictures: &[(u64, PictureStats, Vec<u8>)], split: u64) -> (f64, f64) {
    pictures
        .iter()
        .fold((0.0, 0.0), |(before, after), (display, stats, _)| {
            if *display < split {
                (before + stats.bits as f64, after)
            } else {
                (before, after + stats.bits as f64)
            }
        })
}

/// M6.741: an easy scene (faint noise) and then a hard one, and the other way round: with a scan of the whole
/// sequence, one pass gives the hard scene more of the bits from the start, as a second pass does (easy then hard: the
/// hard scene 0.52 of the target without it, 0.68 with it; hard then easy: 0.48 and 0.65), and still ends on its
/// target (0.99 to 1.00).
#[test]
fn a_scan_gives_the_hard_scene_its_bits_wherever_it_is() -> Result<(), String> {
    let (half, total) = (36_u64, 72_u64);
    let bitrate = 2_500_000;
    let target = frame_bits(bitrate) * total as f64;
    for hard_first in [false, true] {
        let frames: Vec<Frame420> = (0..total)
            .map(|t| picture(t as usize, if (t < half) == hard_first { 12 } else { 3 }))
            .collect();
        let share = |scanned: bool| -> Result<(f64, f64), String> {
            let pictures = encode_scanned(config(bitrate), &frames, scanned)?;
            let (before, after) = split_bits(&pictures, half);
            let hard = if hard_first { before } else { after };
            Ok(((before + after) / target, hard / target))
        };
        let (without, with) = (share(false)?, share(true)?);
        eprintln!(
            "hard first {hard_first}: without a scan {:.3} of the target, the hard scene {:.3}; with one {:.3}, {:.3}",
            without.0, without.1, with.0, with.1
        );
        assert!((0.97..=1.03).contains(&with.0), "{with:?}");
        assert!(with.1 > without.1 + 0.1, "{with:?} {without:?}");
    }
    Ok(())
}

/// M6.741: a still scene and a hard one, either way round. The still scene's P and B pictures are all overhead, which
/// its scan (nothing to code) does not show; the forecast by the scan stays within three times the one without it, and
/// still then hard ends on its target (0.99). Hard then still: without a scan the hard scene takes its average bits
/// and the still one cannot spend what is left (0.55 of the target); with one the hard scene takes most of them (0.87;
/// 0.98 with the forecast unbounded, 0.77 within two times).
#[test]
fn a_scan_that_misjudges_keeps_the_sequence_near_its_target() -> Result<(), String> {
    let (half, total) = (36_u64, 72_u64);
    let bitrate = 2_500_000;
    let target = frame_bits(bitrate) * total as f64;
    for hard_first in [false, true] {
        let frames: Vec<Frame420> = (0..total)
            .map(|t| picture(t as usize, if (t < half) == hard_first { 12 } else { 0 }))
            .collect();
        let ratio = |scanned: bool| -> Result<f64, String> {
            let (before, after) =
                split_bits(&encode_scanned(config(bitrate), &frames, scanned)?, half);
            Ok((before + after) / target)
        };
        let (without, with) = (ratio(false)?, ratio(true)?);
        eprintln!(
            "still and hard, hard first {hard_first}: {with:.3} of the target ({without:.3} without a scan)"
        );
        if hard_first {
            assert!(with > without + 0.2, "{with} {without}");
        } else {
            assert!((0.97..=1.03).contains(&with), "{with}");
        }
    }
    Ok(())
}

/// M6.920: a frame looked at once ([`SceneCuts::look`]) for the scenes, the scan and the encoder comes out as one each
/// of them looks at: the same scan, the same pictures, over a new scene and open GOPs.
#[test]
fn a_frame_looked_at_once_is_coded_the_same() -> Result<(), String> {
    // A texture on the move, then another one the other way.
    let moving = |t: usize| -> Frame420 {
        let (wide, high, step) = if t < 17 {
            (13.0, 17.0, 2.0)
        } else {
            (7.0, 9.0, -3.0)
        };
        let texture = |row: usize, col: usize| {
            let x = col as f64 - step * t as f64;
            (128.0 + 60.0 * (x / wide).sin() * (row as f64 / high).cos()) as u8
        };
        Frame420 {
            y: (0..WIDTH * HEIGHT)
                .map(|at| texture(at / WIDTH, at % WIDTH))
                .collect(),
            ..picture(0, 0)
        }
    };
    let frames: Vec<Frame420> = (0..40).map(moving).collect();
    let encode = |once: bool| -> Result<(Option<Vec<u8>>, Vec<u8>), String> {
        let start = |index: usize, new_scene: bool| match index {
            _ if new_scene => GopStart::Closed,
            12 | 24 | 36 => GopStart::Open,
            _ => GopStart::Continue,
        };
        let mut encoder = Encoder::new(config(2_500_000)).map_err(|error| error.to_string())?;
        encoder.set_b_frames(2);
        encoder.set_open_gops(true);
        encoder.set_frame_count(frames.len() as u64);
        let (mut scan, mut cuts) = (Scan::new(), SceneCuts::new());
        scan.set_open_gops(true);
        let mut scenes = 0;
        for (index, frame) in frames.iter().enumerate() {
            let look = cuts.look(frame);
            scenes += usize::from(look.new_scene);
            let start = start(index, look.new_scene);
            if once {
                scan.push_look(&look, start);
            } else {
                scan.push(frame, start);
            }
        }
        assert_eq!(scenes, 1);
        let kept = scan.to_bytes();
        encoder.set_scan(scan);
        let mut data = Vec::new();
        let mut cuts = SceneCuts::new();
        for (index, frame) in frames.iter().enumerate() {
            let look = cuts.look(frame);
            let start = start(index, look.new_scene);
            let coded = if once {
                encoder.push_look(frame, &look, start)
            } else {
                encoder.push(frame, start)
            };
            data.extend(coded.map_err(|error| error.to_string())?);
        }
        data.extend(encoder.flush().map_err(|error| error.to_string())?);
        Ok((
            kept,
            data.into_iter().flat_map(|picture| picture.data).collect(),
        ))
    };
    let (once, each) = (encode(true)?, encode(false)?);
    assert!(once.0.is_some() && once == each);
    Ok(())
}

/// M6.741: a scan changes nothing where one-pass VBR's forecast is not used: at a constant bit rate, in a first pass
/// of two, or with a scan of no frames.
#[test]
fn a_scan_changes_nothing_where_it_is_not_used() -> Result<(), String> {
    let frames: Vec<Frame420> = (0..30)
        .map(|t| picture(t, if t < 15 { 0 } else { 12 }))
        .collect();
    let bytes = |pictures: Vec<(u64, PictureStats, Vec<u8>)>| -> Vec<u8> {
        pictures.into_iter().flat_map(|(_, _, data)| data).collect()
    };
    let cbr = EncoderConfig {
        max_bitrate: 2_500_000,
        ..config(2_500_000)
    };
    assert_eq!(
        bytes(encode_scanned(cbr.clone(), &frames, false)?),
        bytes(encode_scanned(cbr, &frames, true)?)
    );
    let first_pass = |scanned: bool| -> Result<Vec<u8>, String> {
        let mut encoder = Encoder::new(config(2_500_000)).map_err(|error| error.to_string())?;
        encoder.set_b_frames(2);
        encoder.set_first_pass();
        if scanned {
            let mut scan = Scan::new();
            frames
                .iter()
                .for_each(|frame| scan.push(frame, GopStart::Continue));
            encoder.set_scan(scan);
        }
        let mut data = Vec::new();
        for frame in &frames {
            for picture in encoder
                .push_frame(frame, false)
                .map_err(|error| error.to_string())?
            {
                data.extend(picture.data);
            }
        }
        for picture in encoder.flush().map_err(|error| error.to_string())? {
            data.extend(picture.data);
        }
        Ok(data)
    };
    assert_eq!(first_pass(false)?, first_pass(true)?);
    let empty = {
        let mut encoder = Encoder::new(config(2_500_000)).map_err(|error| error.to_string())?;
        encoder.set_b_frames(2);
        encoder.set_frame_count(frames.len() as u64);
        encoder.set_scan(Scan::new());
        let mut data = Vec::new();
        for frame in &frames {
            for picture in encoder
                .push_frame(frame, false)
                .map_err(|error| error.to_string())?
            {
                data.extend(picture.data);
            }
        }
        for picture in encoder.flush().map_err(|error| error.to_string())? {
            data.extend(picture.data);
        }
        data
    };
    assert_eq!(
        empty,
        bytes(encode_scanned(config(2_500_000), &frames, false)?)
    );
    Ok(())
}

/// M6.740: a sequence that is hard all through ends on its target in one pass when the encoder knows its length (0.99 to
/// 1.00 of it; one pass had ended 5 % under it at 1.5 Mbit/s here, 2 to 6 % under it on six-second clips).
#[test]
fn one_pass_ends_on_its_target() -> Result<(), String> {
    let total = 72_u64;
    let frames: Vec<Frame420> = (0..total).map(|t| picture(t as usize, 12)).collect();
    for bitrate in [1_500_000, 4_000_000] {
        let stats = encode_counted(bitrate, &frames)?;
        let bits: f64 = stats.iter().map(|(_, picture)| picture.bits as f64).sum();
        let ratio = bits / (frame_bits(bitrate) * total as f64);
        eprintln!("{bitrate} bit/s: {ratio:.3} of the target");
        assert!((0.97..=1.03).contains(&ratio), "{bitrate}: {ratio}");
    }
    Ok(())
}

/// M6.744: a noise texture that flows two pixels a frame under faint fresh noise, each 32 x 32 square of the picture
/// in its own direction (left, right, up or down): the look-ahead (M6.647) codes most of its pictures as P pictures.
fn flowing(t: usize) -> Frame420 {
    let hash = |a: i64, b: i64, c: i64| -> i32 {
        let mut h = (a as u32).wrapping_mul(0x9E37_79B1)
            ^ (b as u32).wrapping_mul(0x85EB_CA77)
            ^ (c as u32).wrapping_mul(0xC2B2_AE3D);
        h ^= h >> 15;
        h = h.wrapping_mul(0x2C1B_3C6D);
        h ^= h >> 12;
        (h >> 8) as i32
    };
    let t = t as i64;
    let mut y = vec![0u8; WIDTH * HEIGHT];
    for row in 0..HEIGHT {
        for col in 0..WIDTH {
            let (x, z) = (col as i64, row as i64);
            let (dx, dz) = match hash(x / 32, z / 32, -1) % 4 {
                0 => (2, 0),
                1 => (-2, 0),
                2 => (0, 2),
                _ => (0, -2),
            };
            let texture = hash(x - dx * t, z - dz * t, 0) % 41 - 20;
            let fresh = hash(x, z, t + 1) % 13 - 6;
            if let Some(pixel) = y.get_mut(row * WIDTH + col) {
                *pixel = (128 + texture + fresh).clamp(16, 235) as u8;
            }
        }
    }
    let chroma = (WIDTH / 2) * (HEIGHT / 2);
    Frame420 {
        width: WIDTH as u16,
        height: HEIGHT as u16,
        y,
        cb: vec![120; chroma],
        cr: vec![136; chroma],
    }
}

/// M6.744: `frames` in one pass with a scan, as a DVD's are coded: two B pictures at most, an open GOP every 12
/// frames, the scan given the same GOPs. M6.756: `kept`: the scan as it is read back after it was kept.
fn encode_open_gops(
    bitrate: u32,
    frames: &[Frame420],
    kept: bool,
) -> Result<Vec<(u64, PictureStats, Vec<u8>)>, String> {
    let start = |index: usize| {
        if index.is_multiple_of(12) {
            GopStart::Open
        } else {
            GopStart::Continue
        }
    };
    let mut encoder = Encoder::new(config(bitrate)).map_err(|error| error.to_string())?;
    encoder.set_b_frames(2);
    encoder.set_frame_count(frames.len() as u64);
    let mut scan = Scan::new();
    scan.set_open_gops(true);
    for (index, frame) in frames.iter().enumerate() {
        scan.push(frame, start(index));
    }
    if kept {
        let bytes = scan.to_bytes().ok_or("a scan of frames is kept")?;
        scan = Scan::from_bytes(&bytes).ok_or("a kept scan reads back")?;
        assert_eq!(scan.frames(), frames.len());
    }
    encoder.set_scan(scan);
    encoder.set_open_gops(true);
    let mut pictures = Vec::new();
    for (index, frame) in frames.iter().enumerate() {
        let coded = encoder
            .push(frame, start(index))
            .map_err(|error| error.to_string())?;
        pictures.extend(coded.into_iter().map(|p| (p.display, p.stats, p.data)));
    }
    let rest = encoder.flush().map_err(|error| error.to_string())?;
    pictures.extend(rest.into_iter().map(|p| (p.display, p.stats, p.data)));
    Ok(pictures)
}

/// M6.744: a scene that is the same all through but whose pictures are mostly P pictures (the look-ahead's choice,
/// M6.647), in one pass with a scan: the bits are spent evenly. One pass had foretold the pictures ahead in a nominal
/// GOP's mix (a P picture in three), far smaller than these pictures are, and spent too much at first: the first half
/// took 1.32 times the second's bits.
#[test]
fn one_pass_foretells_the_pictures_as_the_look_ahead_codes_them() -> Result<(), String> {
    let total = 96_u64;
    let frames: Vec<Frame420> = (0..total as usize).map(flowing).collect();
    let bitrate = 6_000_000;
    let pictures = encode_open_gops(bitrate, &frames, false)?;
    let inter = pictures
        .iter()
        .filter(|(_, stats, _)| !stats.intra && !stats.bidirectional)
        .count();
    assert!(
        inter * 2 > pictures.len(),
        "{inter} of {} pictures are P pictures",
        pictures.len()
    );
    let (first, second) = split_bits(&pictures, total / 2);
    let target = frame_bits(bitrate) * total as f64;
    let spent = (first + second) / target;
    assert!((0.97..=1.03).contains(&spent), "{spent:.3} of the target");
    let ratio = first / second;
    assert!(
        (0.87..=1.15).contains(&ratio),
        "the first half took {ratio:.3} times the second's bits"
    );
    Ok(())
}

/// M6.756: a scan kept as bytes and read back gives the encoder what the scan itself did: the same stream, byte for
/// byte (also when frames wait for their reference picture at the end). What is not such a scan is not read.
#[test]
fn a_kept_scan_codes_the_same_stream() -> Result<(), String> {
    for total in [96_usize, 50] {
        let frames: Vec<Frame420> = (0..total).map(flowing).collect();
        let scanned = encode_open_gops(5_000_000, &frames, false)?;
        let kept = encode_open_gops(5_000_000, &frames, true)?;
        assert!(scanned == kept, "{total} frames: another stream");
    }

    let mut scan = Scan::new();
    assert!(scan.to_bytes().is_none(), "no frames");
    for t in 0..3 {
        scan.push(&picture(t, 8), GopStart::Continue);
    }
    let bytes = scan.to_bytes().ok_or("three frames")?;
    assert_eq!(bytes.len(), 40 + 3 * 8);
    assert!(Scan::from_bytes(&bytes).is_some());
    let refused = |bytes: &[u8]| Scan::from_bytes(bytes).is_none();
    assert!(refused(&[]));
    assert!(refused(bytes.get(..bytes.len() - 1).ok_or("shorter")?));
    assert!(refused(&[bytes.as_slice(), &[0]].concat()));
    let mut other = bytes.clone();
    other[7] = b'1';
    assert!(refused(&other), "another version");
    for count in [0_u64, 4, u64::MAX] {
        let mut other = bytes.clone();
        other[8..16].copy_from_slice(&count.to_le_bytes());
        assert!(refused(&other), "{count} frames");
    }
    for cost in [f32::NAN, f32::INFINITY, -1.0] {
        let mut other = bytes.clone();
        other[44..48].copy_from_slice(&cost.to_le_bytes());
        assert!(refused(&other), "a cost of {cost}");
    }
    Ok(())
}

/// M6.1036: a sequence that starts where only a part of the buffer can have come ([`Encoder::set_buffer_start`]) keeps to
/// it: no picture is larger than what has come by then at the highest rate.
#[test]
fn a_sequence_starts_with_the_buffer_that_is_left() -> Result<(), String> {
    let frames: Vec<Frame420> = (0..24).map(|t| picture(t, 30)).collect();
    let had = 300_000_u64;
    let coded = |start: Option<u64>| -> Result<Vec<u64>, String> {
        let mut encoder = Encoder::new(config(9_000_000)).map_err(|error| error.to_string())?;
        encoder.set_b_frames(2);
        if let Some(bits) = start {
            encoder.set_buffer_start(bits);
        }
        let mut pictures = Vec::new();
        for frame in &frames {
            pictures.extend(
                encoder
                    .push_frame(frame, false)
                    .map_err(|error| error.to_string())?,
            );
        }
        pictures.extend(encoder.flush().map_err(|error| error.to_string())?);
        Ok(pictures.iter().map(|picture| picture.stats.bits).collect())
    };
    // The picture that comes later than it is decoded, from `had` bits on.
    let late = |bits: &[u64]| {
        let period = frame_bits(config(9_000_000).max_bitrate) as u64;
        let mut left = had;
        bits.iter().position(|bits| {
            let fits = *bits <= left;
            left = left.saturating_sub(*bits) + period;
            !fits
        })
    };
    assert_eq!(late(&coded(None)?), Some(0));
    assert_eq!(late(&coded(Some(had))?), None);
    // A buffer holds no more than it is large.
    assert_eq!(coded(Some(u64::MAX))?, coded(None)?);
    Ok(())
}
