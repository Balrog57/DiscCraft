//! One-pass VBR's rate (M6.643): an easy sequence at a high rate takes the bits it is given (the quantiser can go fine
//! enough), and the first I picture takes about its share of the first GOP, not most of it.

use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, PictureStats};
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
