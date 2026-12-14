//! Open GOPs (M6.658): with [`Encoder::set_open_gops`], a regular GOP start ([`GopStart::Open`]) codes the frames
//! that wait for it as the GOP's leading B pictures, after its I picture and predicted from the GOP before's last
//! reference picture and it. The stream decodes in display order in craft-video's decoder, the GOP header says the
//! GOP is open and its time code is of the first leading B picture, a forced start ([`GopStart::Closed`]) stays
//! closed, and at the same rate the pictures are closer to the source than with closed GOPs.

use craft_video::mpeg2::{Decoder, Picture};
use disccraft_mpeg2venc::encoder::{
    CodedPicture, Encoder, EncoderConfig, Format, GopStart, pulldown_flags,
};
use disccraft_mpeg2venc::{
    Frame420, Standard, close_start, hold_end, hold_start, hold_still, without_last,
    without_leading,
};

/// A textured scene panning by (2.5, 1.25) px a frame, its grain moving with it.
fn panning(w: usize, h: usize, t: usize) -> Frame420 {
    let grain = |x: i64, y: i64| {
        let mut seed = (x as u32).wrapping_mul(0x9E37_79B9) ^ (y as u32).wrapping_mul(0x85EB_CA6B);
        seed ^= seed >> 15;
        seed = seed.wrapping_mul(0x2C1B_3C6D);
        f64::from((seed >> 28) as u8) - 7.5
    };
    let mut y = vec![0u8; w * h];
    for row in 0..h {
        for col in 0..w {
            let fx = col as f64 + 2.5 * t as f64;
            let fy = row as f64 + 1.25 * t as f64;
            let v = 128.0
                + 50.0 * (fx / 13.0).sin() * (fy / 17.0).cos()
                + 30.0 * ((fx + fy) / 7.0).sin()
                + grain(fx.floor() as i64, fy.floor() as i64);
            y[row * w + col] = v.round().clamp(16.0, 235.0) as u8;
        }
    }
    let (cw, ch) = (w / 2, h / 2);
    let cb = (0..cw * ch)
        .map(|i| (110 + ((i % cw + t) * 40 / cw) % 40) as u8)
        .collect();
    let cr = (0..cw * ch)
        .map(|i| (140 - ((i / cw + t) * 30 / ch) % 30) as u8)
        .collect();
    Frame420 {
        width: w as u16,
        height: h as u16,
        y,
        cb,
        cr,
    }
}

fn psnr(a: &[u8], b: &[u8]) -> f64 {
    let mse: f64 = a
        .iter()
        .zip(b)
        .map(|(&x, &y)| (f64::from(x) - f64::from(y)).powi(2))
        .sum::<f64>()
        / a.len() as f64;
    if mse == 0.0 {
        99.0
    } else {
        10.0 * (255.0 * 255.0 / mse).log10()
    }
}

/// Codes `sources` with two B pictures, a regular GOP every 15 frames (open when `open`) and a forced (closed) one
/// at each of `forced`, at `bitrate`, with 3:2 pulldown when `film`: the elementary stream and the pictures in
/// decoding order.
fn encode(
    sources: &[Frame420],
    (open, film): (bool, bool),
    forced: &[usize],
    bitrate: u32,
) -> (Vec<u8>, Vec<CodedPicture>) {
    let mut encoder = Encoder::new(EncoderConfig {
        standard: Standard::Ntsc,
        gop_size: 15,
        bitrate,
        max_bitrate: 9_800_000,
        wide: false,
        format: Format::Sd,
        pulldown: film,
    })
    .unwrap();
    encoder.set_b_frames(2);
    encoder.set_open_gops(open);
    let mut pictures = Vec::new();
    let mut since = 0;
    for (index, frame) in sources.iter().enumerate() {
        let start = if index == 0 || forced.contains(&index) {
            since = 0;
            GopStart::Closed
        } else if since >= 15 {
            since = 0;
            GopStart::Open
        } else {
            GopStart::Continue
        };
        since += 1;
        pictures.extend(encoder.push(frame, start).unwrap());
    }
    pictures.extend(encoder.flush().unwrap());
    let mut es: Vec<u8> = pictures
        .iter()
        .flat_map(|picture| picture.data.clone())
        .collect();
    es.extend_from_slice(&encoder.finish());
    (es, pictures)
}

/// Decodes `es` with craft-video's decoder: the pictures in display order (no decoder errors).
fn decode(es: &[u8]) -> Vec<Picture> {
    let mut decoder = Decoder::new();
    let mut pictures = Vec::new();
    for (index, range) in craft_video::mpeg2::access_units(es).into_iter().enumerate() {
        pictures.extend(decoder.decode(&es[range], index as i64).unwrap());
    }
    pictures.extend(decoder.flush());
    assert_eq!(
        decoder.errors(),
        0,
        "decoder errors: {:?}",
        decoder.last_error()
    );
    pictures
}

/// The GOP header of an access unit: (time code's pictures counted at 30 a second, closed_gop, broken_link).
fn gop_header(data: &[u8]) -> Option<(u32, bool, bool)> {
    let at = data.windows(4).position(|w| w == [0, 0, 1, 0xB8])? + 4;
    let bits = u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?);
    // drop_frame(1) hours(5) minutes(6) marker(1) seconds(6) pictures(6) closed(1) broken(1).
    let hours = (bits >> 26) & 0x1F;
    let minutes = (bits >> 20) & 0x3F;
    let seconds = (bits >> 13) & 0x3F;
    let pictures = (bits >> 7) & 0x3F;
    let frames = ((hours * 60 + minutes) * 60 + seconds) * 30 + pictures;
    Some((frames, bits & 0x40 != 0, bits & 0x20 != 0))
}

/// The temporal_reference of an access unit's picture.
fn temporal_reference(data: &[u8]) -> Option<u32> {
    let at = data.windows(4).position(|w| w == [0, 0, 1, 0])? + 4;
    let (high, low) = (*data.get(at)?, *data.get(at + 1)?);
    Some((u32::from(high) << 2) | u32::from(low >> 6))
}

/// M6.889: regular starts as far apart as the longest GOP a DVD allows (18 pictures of NTSC video, 15 of PAL) make GOPs
/// of at most that many pictures, the leading B pictures counted, however many B pictures the look-ahead puts between the
/// others, at the sequence's end too; and no start is put in between.
#[test]
fn regular_starts_as_far_apart_as_the_longest_gop_make_gops_of_it() {
    for (standard, height, most) in [(Standard::Ntsc, 480, 18), (Standard::Pal, 576, 15)] {
        // Pans that stop and start: the look-ahead codes two, one or no B pictures there.
        let speed = |t: usize| [0, 1, 5, 9, 2, 14, 0, 3][t / 7 % 8];
        let mut at = 0;
        let sources: Vec<Frame420> = (0..5 * most + 17)
            .map(|t| {
                at += speed(t);
                panning(720, height, at)
            })
            .collect();
        for frames in 4 * most..=sources.len() {
            // Every length of the last GOP for one standard is enough; the encodes take a while.
            if standard == Standard::Pal && frames % 5 != 0 {
                continue;
            }
            let mut encoder = Encoder::new(EncoderConfig {
                standard,
                gop_size: most as u16,
                bitrate: 5_000_000,
                max_bitrate: 9_000_000,
                wide: false,
                format: Format::Sd,
                pulldown: false,
            })
            .unwrap();
            encoder.set_b_frames(2);
            encoder.set_open_gops(true);
            encoder.set_quality(1);
            let mut pictures = Vec::new();
            for (index, frame) in sources.iter().take(frames).enumerate() {
                let start = match index {
                    0 => GopStart::Closed,
                    _ if index % most == 0 => GopStart::Open,
                    _ => GopStart::Continue,
                };
                pictures.extend(encoder.push(frame, start).unwrap());
            }
            pictures.extend(encoder.flush().unwrap());
            assert_eq!(pictures.len(), frames);
            let starts: Vec<usize> = (0..frames).filter(|&at| pictures[at].gop_start).collect();
            for (index, start) in starts.iter().enumerate() {
                let end = starts.get(index + 1).copied().unwrap_or(frames);
                assert!(end - start <= most, "{frames} frames: {starts:?}");
                // Where it was asked for, but for one the frames left at the end take.
                let shown = pictures[*start].display as usize;
                assert!(
                    shown.is_multiple_of(most) || shown + 1 == frames,
                    "{frames} frames: {shown}"
                );
            }
            // The pictures of a GOP count from its first shown.
            for (index, start) in starts.iter().enumerate() {
                let end = starts.get(index + 1).copied().unwrap_or(frames);
                let mut places: Vec<u32> = pictures[*start..end]
                    .iter()
                    .map(|picture| temporal_reference(&picture.data).unwrap())
                    .collect();
                places.sort_unstable();
                assert!(places.iter().copied().eq(0..(end - start) as u32));
            }
        }
    }
}

#[test]
fn an_open_gop_codes_its_leading_b_pictures_after_its_i_picture() {
    let sources: Vec<Frame420> = (0..48).map(|t| panning(720, 480, t)).collect();
    let (es, pictures) = encode(&sources, (true, false), &[], 5_000_000);

    // Every frame once.
    let mut shown: Vec<u64> = pictures.iter().map(|picture| picture.display).collect();
    shown.sort_unstable();
    assert_eq!(shown, (0..48).collect::<Vec<u64>>());

    // The GOPs: the first closed, the regular ones (15, 30, 45) open, each I picture followed in decoding order by
    // the B pictures shown before it, whose temporal references count from the first of them; the GOP's time code
    // is that first picture's.
    let starts: Vec<usize> = (0..pictures.len())
        .filter(|&index| pictures[index].gop_start)
        .collect();
    assert_eq!(starts.len(), 4);
    for (number, &index) in starts.iter().enumerate() {
        let picture = &pictures[index];
        let (time, closed, broken) = gop_header(&picture.data).unwrap();
        assert!(!broken);
        let leading: Vec<&CodedPicture> = pictures[index + 1..]
            .iter()
            .take_while(|next| next.display < picture.display)
            .collect();
        if number == 0 {
            assert!(closed && leading.is_empty());
            assert_eq!(time, 0);
            continue;
        }
        assert!(!closed, "GOP at {} is open", picture.display);
        assert!(!leading.is_empty(), "GOP at {}", picture.display);
        assert!(leading.iter().all(|next| next.stats.bidirectional));
        let first = picture.display - leading.len() as u64;
        assert_eq!(u64::from(time), first);
        assert_eq!(
            temporal_reference(&picture.data),
            Some(leading.len() as u32)
        );
        for (offset, next) in leading.iter().enumerate() {
            assert_eq!(next.display, first + offset as u64);
            assert_eq!(temporal_reference(&next.data), Some(offset as u32));
        }
    }

    let decoded = decode(&es);
    assert_eq!(decoded.len(), sources.len());
    for (index, (picture, source)) in decoded.iter().zip(&sources).enumerate() {
        let quality = psnr(&picture.y, &source.y);
        assert!(quality > 30.0, "frame {index}: PSNR {quality:.1} dB");
    }
}

#[test]
fn a_forced_start_stays_closed() {
    let sources: Vec<Frame420> = (0..40).map(|t| panning(720, 480, t)).collect();
    let (es, pictures) = encode(&sources, (true, false), &[22], 5_000_000);
    let start = pictures
        .iter()
        .position(|picture| picture.gop_start && picture.display == 22)
        .unwrap();
    let (_, closed, _) = gop_header(&pictures[start].data).unwrap();
    assert!(closed);
    // The frame before it ends its GOP as a reference picture, coded before the forced start.
    let before = pictures
        .iter()
        .position(|picture| picture.display == 21)
        .unwrap();
    assert!(before < start && pictures[before].reference);
    assert!(
        pictures[start + 1..]
            .iter()
            .all(|picture| picture.display > 22)
    );
    assert_eq!(decode(&es).len(), sources.len());
}

#[test]
fn open_gops_look_better_at_the_same_rate() {
    let sources: Vec<Frame420> = (0..60).map(|t| panning(720, 480, t)).collect();
    let measure = |open: bool| {
        let (es, _) = encode(&sources, (open, false), &[], 3_000_000);
        let decoded = decode(&es);
        let mean = decoded
            .iter()
            .zip(&sources)
            .map(|(picture, source)| psnr(&picture.y, &source.y))
            .sum::<f64>()
            / sources.len() as f64;
        (es.len(), mean)
    };
    let (bytes_closed, psnr_closed) = measure(false);
    let (bytes_open, psnr_open) = measure(true);
    eprintln!(
        "closed: {bytes_closed} bytes, {psnr_closed:.2} dB; open: {bytes_open} bytes, {psnr_open:.2} dB"
    );
    assert!(
        (bytes_open as f64) < bytes_closed as f64 * 1.05,
        "{bytes_open} vs {bytes_closed}"
    );
    assert!(
        psnr_open > psnr_closed,
        "{psnr_open:.2} vs {psnr_closed:.2} dB"
    );
}

#[test]
fn open_gops_with_3_2_pulldown_decode_in_order() {
    let sources: Vec<Frame420> = (0..40).map(|t| panning(720, 480, t)).collect();
    let (es, pictures) = encode(&sources, (true, true), &[], 4_000_000);
    // The second GOP's time code counts the fields shown before its first leading picture (ten every four
    // pictures), as frames of 29.97.
    let at = pictures
        .iter()
        .enumerate()
        .filter(|(_, picture)| picture.gop_start)
        .nth(1)
        .unwrap()
        .0;
    let start = &pictures[at];
    // The first of its leading B pictures: coded after it, shown before it.
    let first = pictures[at + 1..]
        .iter()
        .take_while(|picture| picture.display < start.display)
        .map(|picture| picture.display)
        .min()
        .unwrap();
    let (time, closed, _) = gop_header(&start.data).unwrap();
    assert!(!closed);
    let fields: u64 = (0..first)
        .map(|index| 2 + u64::from(pulldown_flags(index).1))
        .sum();
    assert_eq!(u64::from(time), fields / 2);
    let decoded = decode(&es);
    assert_eq!(decoded.len(), sources.len());
    for (index, (picture, source)) in decoded.iter().zip(&sources).enumerate() {
        let quality = psnr(&picture.y, &source.y);
        assert!(quality > 30.0, "frame {index}: PSNR {quality:.1} dB");
    }
}

/// Where the GOP of the `number`th I picture that starts one begins in the stream, and that stream cut there.
fn cut_at_gop(pictures: &[CodedPicture], number: usize, es: &[u8]) -> Vec<u8> {
    let first = (0..pictures.len())
        .filter(|&index| pictures[index].gop_start)
        .nth(number)
        .unwrap();
    let offset: usize = pictures[..first]
        .iter()
        .map(|picture| picture.data.len())
        .sum();
    es[offset..].to_vec()
}

/// M6.771: a stream cut at an open GOP is made to start with a closed one ([`close_start`]): as many pictures and
/// bytes, the pictures before its I picture repeat it, and every later one is the same to the bit.
#[test]
fn a_stream_cut_at_an_open_gop_starts_with_a_closed_one() {
    for film in [false, true] {
        let sources: Vec<Frame420> = (0..48).map(|t| panning(720, 480, t)).collect();
        let (es, pictures) = encode(&sources, (true, film), &[], 5_000_000);
        let whole = decode(&es);
        let cut = cut_at_gop(&pictures, 1, &es);
        let start = close_start(&cut, false).unwrap();
        assert!(!start.is_empty() && start.len() < cut.len());
        let mut closed = cut.clone();
        closed[..start.len()].copy_from_slice(&start);

        // The same from a head cut off after the pictures it needs, and nothing to do the second time.
        assert_eq!(
            close_start(&cut[..start.len() + 4096], false).unwrap(),
            start
        );
        assert_eq!(close_start(&cut[..start.len()], false), None);
        // M6.867: nor needs it more when the stream ends there.
        assert_eq!(close_start(&cut[..start.len()], true).unwrap(), start);
        assert_eq!(close_start(&closed, false), Some(Vec::new()));
        assert_eq!(close_start(&es, false), Some(Vec::new()));

        let units = craft_video::mpeg2::access_units(&cut);
        let remade = craft_video::mpeg2::access_units(&closed);
        assert_eq!(units, remade, "the pictures are where they were");
        assert_eq!(
            gop_header(&closed).map(|gop| (gop.1, gop.2)),
            Some((true, false))
        );
        assert_eq!(temporal_reference(&closed), Some(0));

        // The pictures shown before the first I picture repeat it.
        let decoded = decode(&closed);
        let first = whole.len() - decoded.len();
        let lead = temporal_reference(&cut).unwrap() as usize;
        assert!((1..=2).contains(&lead), "{lead} (film: {film})");
        for (index, picture) in decoded.iter().enumerate() {
            let same = &whole[first + index.max(lead)];
            assert!(
                picture.y == same.y && picture.cb == same.cb && picture.cr == same.cr,
                "picture {index} (film: {film})"
            );
            // Pulldown goes on as it was.
            let before = &whole[first + index];
            assert_eq!(
                (picture.top_field_first, picture.repeat_first_field),
                (before.top_field_first, before.repeat_first_field),
                "picture {index} (film: {film})"
            );
        }
    }
}

/// M6.780: a stream cut in the middle of a GOP starts with its first whole GOP's I picture, shown as many pictures
/// longer as were cut off before it ([`hold_start`]): in that GOP while it is no longer than a disc allows, in GOPs of
/// their own before it when it would be. Every later picture is the same to the bit, and pulldown goes on as it was.
#[test]
fn a_stream_cut_in_a_gop_shows_its_first_whole_picture_until_it_starts() {
    /// A GOP is at most 36 fields long on a DVD.
    const LONGEST: usize = 18;
    for film in [false, true] {
        let sources: Vec<Frame420> = (0..48).map(|t| panning(720, 480, t)).collect();
        let (es, pictures) = encode(&sources, (true, film), &[], 5_000_000);
        let whole = decode(&es);
        let starts: Vec<usize> = (0..pictures.len())
            .filter(|&index| pictures[index].gop_start)
            .collect();
        let count = starts[2] - starts[1];
        // The second GOP and the picture after it, and the stream after the GOP.
        let gop: Vec<&[u8]> = pictures[starts[1]..=starts[2]]
            .iter()
            .map(|picture| picture.data.as_slice())
            .collect();
        let rest: usize = pictures[..starts[2]]
            .iter()
            .map(|picture| picture.data.len())
            .sum();
        let lead = temporal_reference(gop[0]).unwrap() as usize;
        assert!((1..=2).contains(&lead), "{lead}");
        for held in [0, 1, 2, 3, 4, 14, 18, 19, 40] {
            let at = format!("{held} pictures held (film: {film})");
            let made = hold_start(&gop, count, held, LONGEST)
                .unwrap_or_else(|| panic!("{at}: the I picture is {} bytes", gop[0].len()));
            assert_eq!(made.len(), held + count, "{at}");
            let mut stream: Vec<u8> = made.iter().flat_map(|made| made.data.clone()).collect();
            stream.extend_from_slice(&es[rest..]);
            let decoded = decode(&stream);
            let first = whole.len() - (decoded.len() - held);
            for (index, picture) in decoded.iter().enumerate() {
                let same = &whole[first + index.saturating_sub(held).max(lead)];
                assert!(
                    picture.y == same.y && picture.cb == same.cb && picture.cr == same.cr,
                    "picture {index}, {at}"
                );
                // What is held is shown for a frame each, from the field the recording starts with.
                let flags =
                    |picture: &Picture| (picture.top_field_first, picture.repeat_first_field);
                let wanted = match index.checked_sub(held) {
                    Some(own) => flags(&whole[first + own]),
                    None => (whole[first].top_field_first, false),
                };
                assert_eq!(flags(picture), wanted, "picture {index}, {at}");
            }
            // The GOPs are closed ones, and no longer than they may be.
            let mut lengths = Vec::new();
            for made in &made {
                if made.starts_gop {
                    assert_eq!(
                        gop_header(&made.data).map(|gop| (gop.1, gop.2)),
                        Some((true, false))
                    );
                    lengths.push(0);
                }
                *lengths.last_mut().unwrap() += 1;
            }
            // (M6.1033: in fields, which are more than two a picture of film.)
            let mut shown = decoded
                .iter()
                .map(|picture| 2 + usize::from(picture.repeat_first_field));
            let fields: Vec<usize> = lengths
                .iter()
                .map(|length| shown.by_ref().take(*length).sum())
                .collect();
            assert!(
                fields.iter().all(|fields| *fields <= 2 * LONGEST),
                "{fields:?}, {at}"
            );
            assert_eq!(
                fields.len() == 1,
                held == 0 || fields.iter().sum::<usize>() <= 2 * LONGEST,
                "{fields:?}, {at}"
            );
        }
        assert_eq!(hold_start(&gop, count, 200, LONGEST), None);
        assert_eq!(hold_start(&gop, 0, 3, LONGEST), None);
        assert_eq!(hold_start(&gop, gop.len() + 1, 3, LONGEST), None);
        assert_eq!(hold_start(&gop[1..], count, 3, LONGEST), None);
    }
    assert_eq!(hold_start(&[], 0, 0, LONGEST), None);
    assert_eq!(hold_start(&[&[]], 1, 1, LONGEST), None);
}

/// M6.1036: a GOP without the pictures shown before its I picture ([`without_leading`]) is a closed one whose others are the
/// same to the bit, with the pulldown they had; a closed one stays as it is.
#[test]
fn a_gop_starts_with_its_first_whole_picture() {
    for film in [false, true] {
        let sources: Vec<Frame420> = (0..48).map(|t| panning(720, 480, t)).collect();
        let (es, pictures) = encode(&sources, (true, film), &[], 5_000_000);
        let whole = decode(&es);
        let starts: Vec<usize> = (0..pictures.len())
            .filter(|&index| pictures[index].gop_start)
            .collect();
        let bytes = |pictures: &[CodedPicture]| -> Vec<u8> {
            let data = pictures.iter().flat_map(|picture| picture.data.clone());
            data.collect()
        };
        let first = bytes(&pictures[..starts[1]]);
        assert_eq!(without_leading(&first), Some(first));

        let gop = &pictures[starts[1]..starts[2]];
        let lead = temporal_reference(&gop[0].data).unwrap() as usize;
        assert!((1..=2).contains(&lead), "{lead} (film: {film})");
        let made = without_leading(&bytes(gop)).unwrap();
        let left_out: usize = gop[1..=lead].iter().map(|left| left.data.len()).sum();
        assert_eq!(made.len() + left_out, bytes(gop).len());
        assert_eq!(
            gop_header(&made).map(|gop| (gop.1, gop.2)),
            Some((true, false))
        );
        assert_eq!(temporal_reference(&made), Some(0));
        let mut stream = made;
        stream.extend(bytes(&pictures[starts[2]..]));
        let decoded = decode(&stream);
        assert_eq!(decoded.len(), 48 - starts[1] - lead);
        for (picture, same) in decoded.iter().zip(&whole[starts[1] + lead..]) {
            let flags = |picture: &Picture| (picture.top_field_first, picture.repeat_first_field);
            assert!(picture.y == same.y && picture.cb == same.cb && picture.cr == same.cr);
            assert_eq!(flags(picture), flags(same));
        }

        // Not one cut off in front, two, or nothing.
        assert_eq!(without_leading(&bytes(&gop[1..])), None);
        assert_eq!(without_leading(&bytes(&pictures[..starts[2]])), None);
        assert_eq!(without_leading(&[]), None);
    }
}

/// M6.1082: the last picture of a GOP is shown for longer: by P pictures behind it ([`hold_end`]), and by GOPs of a still
/// ([`hold_still`]). Every picture of the stream is the same to the bit, those behind the still too, whose quantiser
/// matrices are others; each is shown from the field after the one before.
#[test]
fn the_last_picture_of_a_gop_is_shown_for_longer() {
    /// A GOP is at most 36 fields long on a DVD.
    const LONGEST: usize = 18;
    const MOST: usize = 56 * 1024;
    for film in [false, true] {
        let sources: Vec<Frame420> = (0..33).map(|t| panning(720, 480, t)).collect();
        let (es, pictures) = encode(&sources, (false, film), &[], 5_000_000);
        let whole = decode(&es);
        let shown = 1 + pictures[1..].iter().position(|one| one.gop_start).unwrap();
        let gop: Vec<&[u8]> = pictures[..shown]
            .iter()
            .map(|one| one.data.as_slice())
            .collect();
        let next = pictures[shown].data.as_slice();
        let length: usize = gop.iter().map(|data| data.len()).sum();
        let still = panning(720, 480, 90);
        for (count, alone) in [0, 1, 2, 3]
            .into_iter()
            .flat_map(|count| [0, 1, 6, 18, 19, 40, 100].map(move |alone| (count, alone)))
        {
            let at = format!("{count} and {alone} pictures (film: {film})");
            let mut held = hold_end(&gop, next, count).unwrap();
            assert!(
                held.iter()
                    .all(|one| !one.starts_gop && one.data.len() < 1000)
            );
            held.extend(hold_still(&gop, next, &still, (alone, LONGEST), MOST).unwrap());
            assert_eq!(held.len(), count + alone, "{at}");
            assert!(held.iter().all(|one| one.data.len() <= MOST), "{at}");
            let groups: Vec<usize> = held[count..]
                .chunk_by(|_, next| !next.starts_gop)
                .map(<[_]>::len)
                .collect();
            assert_eq!(groups.len(), alone.div_ceil(LONGEST), "{at}");
            assert!(groups.iter().all(|group| *group <= LONGEST), "{at}");

            let mut stream = es[..length].to_vec();
            stream.extend(held.iter().flat_map(|one| one.data.iter().copied()));
            stream.extend_from_slice(&es[length..]);
            let decoded = decode(&stream);
            assert_eq!(decoded.len(), whole.len() + held.len(), "{at}");
            let mut top = decoded[0].top_field_first;
            for (index, picture) in decoded.iter().enumerate() {
                let own = match index.checked_sub(shown) {
                    None => Some(index),
                    Some(after) if after < count => Some(shown - 1),
                    Some(after) if after < held.len() => None,
                    Some(_) => Some(index - held.len()),
                };
                match own.map(|own| &whole[own]) {
                    Some(same) => assert!(
                        picture.y == same.y && picture.cb == same.cb && picture.cr == same.cr,
                        "picture {index}, {at}"
                    ),
                    None => assert!(psnr(&picture.y, &still.y) > 28.0, "picture {index}, {at}"),
                }
                assert_eq!(picture.top_field_first, top, "picture {index}, {at}");
                top ^= picture.repeat_first_field;
            }
        }
        // Not a still of another size, nor behind a GOP whose last picture is not one that others refer to.
        let small = panning(352, 480, 0);
        assert!(hold_still(&gop, next, &small, (6, LONGEST), MOST).is_none());
        assert!(hold_still(&gop, next, &still, (6, LONGEST), 1000).is_none());
        assert!(hold_end(&gop[..2], next, 1).is_some());
        assert!(hold_end(&gop, &next[40..], 1).is_none());
    }
    assert!(hold_end(&[], &[], 1).is_none());
    assert!(hold_still(&[], &[], &panning(720, 480, 0), (1, LONGEST), MOST).is_none());
}

/// M6.1082: a GOP without the picture decoded last ([`without_last`]): the others are the same to the bit.
#[test]
fn a_gop_is_shown_without_its_last_picture() {
    let sources: Vec<Frame420> = (0..33).map(|t| panning(720, 480, t)).collect();
    let (es, pictures) = encode(&sources, (false, false), &[], 5_000_000);
    let whole = decode(&es);
    let starts: Vec<usize> = (0..pictures.len())
        .filter(|&index| pictures[index].gop_start)
        .collect();
    let gop: Vec<&[u8]> = pictures[..starts[1]]
        .iter()
        .map(|one| one.data.as_slice())
        .collect();
    let left_out = temporal_reference(gop[gop.len() - 1]).unwrap() as usize;
    let mut data: Vec<Vec<u8>> = pictures.iter().map(|one| one.data.clone()).collect();
    for (number, unit) in without_last(&gop, true).unwrap() {
        assert_eq!(unit.len(), data[number].len());
        data[number] = unit;
    }
    let _ = data.remove(gop.len() - 1);
    let numbers = data[..gop.len() - 1]
        .iter()
        .map(|unit| temporal_reference(unit).unwrap());
    let mut numbers: Vec<u32> = numbers.collect();
    numbers.sort_unstable();
    assert_eq!(numbers, (0..gop.len() as u32 - 1).collect::<Vec<_>>());
    let decoded = decode(&data.concat());
    let expected = whole.iter().enumerate().filter(|(at, _)| *at != left_out);
    assert_eq!(decoded.len(), whole.len() - 1);
    for (picture, (at, same)) in decoded.iter().zip(expected) {
        assert!(
            picture.y == same.y && picture.cb == same.cb && picture.cr == same.cr,
            "picture {at}"
        );
    }
    // A P picture at the end is one the next GOP may refer to; the I picture all others do.
    assert!(without_last(&gop[..2], false).is_none());
    assert!(without_last(&gop[..2], true).is_some());
    assert!(without_last(&gop[..1], true).is_none());
    assert!(without_last(&[], true).is_none());
}
