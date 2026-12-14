//! M6.950: pictures that do not fit the bits there are at the coarsest quantiser (white noise, strong grain at a low
//! rate) lose the coefficients that matter least, down to none, instead of stopping the encode: the stream keeps to its
//! VBV buffer and its rate, and decodes.

use craft_video::mpeg2::Decoder;
use disccraft_mpeg2venc::encoder::{
    CodedPicture, Encoder, EncoderConfig, Format, FrameRate, Scan, SceneCuts, pulldown_flags,
};
use disccraft_mpeg2venc::encoder::{GopStart, PictureStats};
use disccraft_mpeg2venc::{Frame420, Standard};

/// White noise over the whole range, new in every picture `t`.
fn noise((width, height): (u16, u16), t: usize) -> Frame420 {
    let mut seed = 0x1357_9bdfu32 ^ (t as u32 + 1).wrapping_mul(0x9E37_79B9);
    let mut plane = |samples: usize| -> Vec<u8> {
        (0..samples)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                16 + (seed >> 8) as u8 % 220
            })
            .collect()
    };
    let luma = usize::from(width) * usize::from(height);
    Frame420 {
        width,
        height,
        y: plane(luma),
        cb: plane(luma / 4),
        cr: plane(luma / 4),
    }
}

/// How a case codes its pictures.
#[derive(Clone, Copy, PartialEq, Debug)]
enum How {
    Progressive,
    FieldTools,
    FieldPictures,
}

fn config(format: Format, bitrate: u32, max_bitrate: u32) -> EncoderConfig {
    EncoderConfig {
        standard: Standard::Ntsc,
        gop_size: if format == Format::Sd { 18 } else { 28 },
        bitrate,
        max_bitrate,
        wide: true,
        format,
        pulldown: false,
    }
}

/// `frames` coded as `how` says, in coding order.
fn encode(
    config: &EncoderConfig,
    how: How,
    frames: &[Frame420],
) -> Result<Vec<CodedPicture>, String> {
    let wrong = |error: disccraft_mpeg2venc::EncodeError| error.to_string();
    let mut encoder = Encoder::new(config.clone()).map_err(wrong)?;
    match how {
        How::Progressive if config.format != Format::Sd => encoder
            .set_progressive(FrameRate::Fps29_97)
            .map_err(wrong)?,
        How::Progressive => {}
        How::FieldTools => encoder.set_interlaced(true),
        How::FieldPictures => encoder.set_field_pictures(true),
    }
    encoder.set_b_frames(2);
    encoder.set_frame_count(frames.len() as u64);
    let mut scan = Scan::new();
    let mut cuts = SceneCuts::new();
    for frame in frames {
        scan.push_look(&cuts.look(frame), GopStart::Continue);
    }
    encoder.set_scan(scan);
    let mut coded = Vec::new();
    for frame in frames {
        coded.extend(encoder.push(frame, GopStart::Continue).map_err(wrong)?);
    }
    coded.extend(encoder.flush().map_err(wrong)?);
    Ok(coded)
}

/// The least the VBV buffer holds after a picture is taken out of it, in bits (below zero: an underflow).
fn least_fullness(config: &EncoderConfig, stats: &[PictureStats]) -> f64 {
    let size = config.format.vbv_bits() as f64;
    let fill = f64::from(config.max_bitrate) * 1001.0 / 30000.0;
    let mut fullness = size;
    stats.iter().fold(f64::INFINITY, |least, picture| {
        fullness = (fullness + fill).min(size) - picture.bits as f64;
        least.min(fullness)
    })
}

/// White noise at the lowest rates DiscCraft takes, constant and variable, in all the ways a picture is coded: every
/// picture fits the buffer, the stream ends near its rate, and decodes without an error to as many pictures. The encode
/// had stopped with "VBV underflow".
#[test]
fn white_noise_at_the_lowest_rates_fits_the_buffer() -> Result<(), String> {
    let sd: Vec<Frame420> = (0..60).map(|t| noise((720, 480), t)).collect();
    let cases = [
        (1_000_000, 1_000_000, How::Progressive),
        (1_000_000, 2_000_000, How::Progressive),
        (1_500_000, 1_500_000, How::FieldTools),
        (1_000_000, 1_500_000, How::FieldPictures),
        (4_000_000, 4_000_000, How::FieldTools),
    ];
    for (bitrate, max_bitrate, how) in cases {
        let config = config(Format::Sd, bitrate, max_bitrate);
        let coded =
            encode(&config, how, &sd).map_err(|error| format!("{how:?} {bitrate}: {error}"))?;
        check(&config, how, &coded)?;
    }
    Ok(())
}

/// M6.954: film shown by 3:2 pulldown fits the buffer both ways its pictures are timed: at the pace they are coded in,
/// each taking its own two or three fields (the multiplexer's decoding times), and as a decoder takes them out
/// (13818-2 annex C: a reference picture goes when the one before it has been shown, so it counts that one's fields).
/// The encoder knew only the first, and the second was up to a field's bits short.
#[test]
fn film_fits_the_buffer_as_a_decoder_empties_it() -> Result<(), String> {
    // Still pictures fill the buffer, then `easy` pictures in, noise empties it.
    for (rate, easy) in [(4_000_000, 16), (9_000_000, 15), (9_000_000, 18)] {
        let frames: Vec<Frame420> = (0..36).map(|t| noise((720, 480), t.max(easy))).collect();
        let config = EncoderConfig {
            gop_size: 12,
            pulldown: true,
            ..config(Format::Sd, rate, rate)
        };
        let coded = encode(&config, How::Progressive, &frames)
            .map_err(|error| format!("film at {rate}: {error}"))?;
        let fields = |display: u64| if pulldown_flags(display).1 { 3.0 } else { 2.0 };
        let field = f64::from(rate) * 1001.0 / 60000.0;
        let size = config.format.vbv_bits() as f64;
        let (mut paced, mut emptied) = (size, size);
        let mut reference = 3.0;
        let mut least = (size, size);
        for picture in &coded {
            let bits = picture.stats.bits as f64;
            (paced, emptied) = (paced - bits, emptied - bits);
            least = (least.0.min(paced), least.1.min(emptied));
            let own = fields(picture.display);
            let shown = if picture.stats.bidirectional {
                own
            } else {
                std::mem::replace(&mut reference, own)
            };
            paced = (paced + own * field).min(size);
            emptied = (emptied + shown * field).min(size);
        }
        eprintln!("film at {rate}: the buffer never under {least:?} bits");
        if least.0 < 0.0 || least.1 < 0.0 {
            return Err(format!("film at {rate}: the buffer is short: {least:?}"));
        }
    }
    Ok(())
}

/// The same in HD, at the lowest rate a Blu-ray's MPEG-2 takes.
#[test]
fn white_noise_in_hd_at_the_lowest_rate_fits_the_buffer() -> Result<(), String> {
    let hd: Vec<Frame420> = (0..32).map(|t| noise((1920, 1088), t)).collect();
    for how in [How::Progressive, How::FieldTools] {
        let config = config(Format::Hd1080, 1_000_000, 1_000_000);
        let coded = encode(&config, how, &hd).map_err(|error| format!("{how:?}: {error}"))?;
        check(&config, how, &coded)?;
    }
    Ok(())
}

fn check(config: &EncoderConfig, how: How, coded: &[CodedPicture]) -> Result<(), String> {
    let stats: Vec<PictureStats> = coded.iter().map(|picture| picture.stats).collect();
    let bits: u64 = stats.iter().map(|picture| picture.bits).sum();
    let target = f64::from(config.bitrate) * 1001.0 / 30000.0 * stats.len() as f64;
    let ratio = bits as f64 / target;
    let least = least_fullness(config, &stats);
    eprintln!(
        "{how:?} {} of at most {}: {:.2} of the target, the buffer never under {least:.0} bits",
        config.bitrate, config.max_bitrate, ratio
    );
    if least < 0.0 {
        return Err(format!("the buffer is {least} bits short"));
    }
    // (Two seconds may take what the buffer held at the start beside their own.)
    if config.format == Format::Sd && how != How::FieldPictures && ratio > 1.3 {
        return Err(format!("{ratio:.2} of the target"));
    }
    let mut decoder = Decoder::new();
    let mut es: Vec<u8> = coded
        .iter()
        .flat_map(|picture| picture.data.clone())
        .collect();
    es.extend_from_slice(&[0, 0, 1, 0xB7]);
    let mut shown = 0;
    for (index, range) in craft_video::mpeg2::access_units(&es)
        .into_iter()
        .enumerate()
    {
        let unit = es.get(range).ok_or("an access unit outside the stream")?;
        shown += decoder
            .decode(unit, index as i64)
            .map_err(|error| format!("{error:?}"))?
            .len();
    }
    shown += decoder.flush().len();
    if decoder.errors() != 0 || shown != coded.len() {
        return Err(format!(
            "{} decoder errors, {shown} of {} pictures: {:?}",
            decoder.errors(),
            coded.len(),
            decoder.last_error()
        ));
    }
    Ok(())
}
