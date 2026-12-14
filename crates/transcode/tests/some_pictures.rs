//! M6.1036: some of the pictures of a conversion made on their own ([`transcode_pictures`]), as they are put in the place of
//! those of a conversion that cannot be sent in time.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use craft_video::mpeg2::{Decoder, access_units};
use disccraft_mpeg2venc::Frame420;
use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, Format};
use disccraft_test_support::TempDir;
use disccraft_transcode::{RateMode, Standard, TranscodeOptions, transcode_pictures};

const FRAMES: u64 = 60;

/// The luma of frame `index`: each is told by it.
fn luma(index: u64) -> u8 {
    40 + 3 * index as u8
}

/// Two seconds of grey, lighter from frame to frame, with grain.
fn video() -> Vec<u8> {
    let mut encoder = Encoder::new(EncoderConfig {
        standard: Standard::Ntsc,
        gop_size: 15,
        bitrate: 9_000_000,
        max_bitrate: 9_800_000,
        wide: false,
        format: Format::Sd,
        pulldown: false,
    })
    .unwrap();
    let mut stream = Vec::new();
    let mut seed = 1_u32;
    for index in 0..FRAMES {
        let mut grain = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as u8 % 24
        };
        let frame = Frame420 {
            width: 720,
            height: 480,
            y: (0..720 * 480).map(|_| luma(index) - 12 + grain()).collect(),
            cb: vec![128; 360 * 240],
            cr: vec![128; 360 * 240],
        };
        stream.extend(encoder.encode_frame(&frame).unwrap());
    }
    stream.extend(encoder.finish());
    stream
}

/// The pictures asked for come in the order they are shown, from a closed GOP on, with a GOP where one is to start, in about
/// the bits they are given; also in more than the highest rate makes of them, which the buffer holds, and where only a part
/// of the buffer can have come.
#[test]
fn some_pictures_of_a_video_are_converted() {
    let dir = TempDir::new("some-pictures").unwrap();
    let source = dir.join("a.m2v");
    std::fs::write(&source, video()).unwrap();
    let range = 20..50_u64;
    for (mode, rate, buffer) in [
        (RateMode::Vbr, 5_000_000, None),
        (RateMode::Cbr, 5_000_000, Some(400_000)),
        (RateMode::Vbr, 7_000_000, None),
    ] {
        let options = TranscodeOptions {
            standard: Standard::Ntsc,
            video_bitrate: rate,
            max_bitrate: 6_000_000,
            gop_starts: vec![7, 33, 55],
            mode,
            ..TranscodeOptions::default()
        };
        let data = transcode_pictures(&source, range.clone(), &options, buffer).unwrap();
        let units = access_units(&data);
        assert!(!data.ends_with(&[0, 0, 1, 0xB7]));
        let mut decoder = Decoder::new();
        let mut shown = Vec::new();
        for (at, unit) in units.iter().enumerate() {
            shown.extend(decoder.decode(&data[unit.clone()], at as i64).unwrap());
        }
        shown.extend(decoder.flush());
        assert_eq!((decoder.errors(), shown.len()), (0, 30));
        for (picture, index) in shown.iter().zip(range.clone()) {
            let sum: u64 = picture.y.iter().map(|sample| u64::from(*sample)).sum();
            let mean = sum as f64 / picture.y.len() as f64;
            assert!(
                (mean - f64::from(luma(index))).abs() < 1.5,
                "{index}: {mean}"
            );
        }
        // A GOP starts with the 13th, shown after those coded before it.
        let closed_gop = |data: &[u8]| {
            let at = data.windows(4).position(|code| code == [0, 0, 1, 0xB8])?;
            Some(data.get(at + 7)? & 0x40 != 0)
        };
        assert_eq!(closed_gop(&data[units[0].clone()]), Some(true));
        assert_eq!(closed_gop(&data[units[13].clone()]), Some(true));
        let bits = data.len() as f64 * 8.0;
        let wanted = f64::from(rate) * 30.0 * 1001.0 / 30_000.0;
        assert!((0.8..1.15).contains(&(bits / wanted)), "{bits} of {wanted}");
        if let Some(buffer) = buffer {
            assert!(units[0].len() as u64 * 8 <= buffer);
        }
    }

    let options = TranscodeOptions {
        video_bitrate: 5_000_000,
        ..TranscodeOptions::default()
    };
    for none in [5..5, 50..61, 60..70] {
        assert!(transcode_pictures(&source, none, &options, None).is_err());
    }
}
