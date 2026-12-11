//! One-pass VBR's rate (M6.643): an easy sequence at a high rate takes the bits it is given (the quantiser can go fine
//! enough), and the first I picture takes about its share of the first GOP, not most of it. M6.740: the bits are
//! shared as a second pass shares them, a hard scene taking more than an easy one, and a sequence whose length the
//! encoder knows ends on its target.

use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, PictureStats, Scan};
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
            scan.push(frame);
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
            frames.iter().for_each(|frame| scan.push(frame));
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
