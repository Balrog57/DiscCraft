//! Soft pulldown: 24 progressive frames, each shown for 2 or 3 fields by repeat_first_field (2:3), last one second at
//! 29.97, not 24 / 29.97 s, and the frame shown at a time is the one the fields put there. Most film and anime NTSC
//! DVDs are coded so.

use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig};
use disccraft_mpeg2venc::{Frame420, Standard};
use std::path::PathBuf;

const FRAMES: usize = 24;

/// Frame `index` is a flat grey of its own: luma 40 + 6·index.
fn luma(index: usize) -> u8 {
    u8::try_from(40 + 6 * index).unwrap()
}

/// An NTSC elementary stream of [`FRAMES`] flat frames with repeat_first_field set on every other picture, the first one
/// (`long` 0) or the second one (1).
fn soft_pulldown_stream(long: usize) -> Vec<u8> {
    let mut encoder = Encoder::new(EncoderConfig {
        standard: Standard::Ntsc,
        gop_size: 12,
        bitrate: 6_000_000,
        max_bitrate: 9_000_000,
        wide: false,
        format: disccraft_mpeg2venc::encoder::Format::Sd,
        pulldown: false,
    })
    .unwrap();
    let mut stream = Vec::new();
    for index in 0..FRAMES {
        let frame = Frame420 {
            width: 720,
            height: 480,
            y: vec![luma(index); 720 * 480],
            cb: vec![128; 360 * 240],
            cr: vec![128; 360 * 240],
        };
        stream.extend(encoder.encode_frame(&frame).unwrap());
    }
    stream.extend(encoder.finish());

    // The picture coding extensions (00 00 01 B5, identifier 8), one per picture in order: repeat_first_field is bit 1
    // of their fourth byte. Every other picture gets it: 2, 3, 2, 3, … or 3, 2, 3, 2, … fields.
    let mut picture = 0;
    let mut position = 0;
    while position + 8 <= stream.len() {
        if stream[position..position + 4] == [0, 0, 1, 0xB5] && stream[position + 4] >> 4 == 8 {
            if picture % 2 == long {
                stream[position + 7] |= 0x02;
            }
            picture += 1;
        }
        position += 1;
    }
    assert_eq!(picture, FRAMES);
    stream
}

fn fixture() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("disccraft-soft-pulldown-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("pulldown.m2v");
    std::fs::write(&path, soft_pulldown_stream(1)).unwrap();
    path
}

/// Which frame a picture is, from the grey in its middle.
fn frame_index(rgb: &[u8]) -> usize {
    let centre = (240 * 720 + 360) * 3;
    let grey = f64::from(rgb[centre]);
    (0..FRAMES)
        .min_by(|&a, &b| {
            let level = |index: usize| (f64::from(luma(index)) - 16.0) * 255.0 / 219.0;
            (level(a) - grey).abs().total_cmp(&(level(b) - grey).abs())
        })
        .unwrap()
}

#[test]
fn soft_pulldown_lasts_its_fields_and_shows_each_frame_when_its_fields_do() {
    let path = fixture();

    // 24 frames of 2.5 fields on average: 60 fields, 30 frame periods.
    let seconds = disccraft_transcode::probe_seconds(&path).unwrap();
    assert!(
        (seconds - 30.0 * 1001.0 / 30000.0).abs() < 1e-6,
        "{seconds} s"
    );

    // Frame k (k even) starts after 5k/2 fields; sample the middle of each frame's showing.
    let field = 1001.0 / 60000.0;
    let mut start = 0.0;
    for index in 0..FRAMES {
        let fields = if index % 2 == 1 { 3.0 } else { 2.0 };
        let middle = start + fields * field / 2.0;
        let (_, _, rgb) = disccraft_transcode::frame_at(&path, middle).unwrap();
        assert_eq!(frame_index(&rgb), index, "at {middle:.4} s");
        start += fields * field;
    }

    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// M6.814: made film again, for a disc of 23.976 pictures a second and for a DVD with the film preset, each picture is
/// there once. (Every second one was left out and the one before it was there twice: with the first one shown for three fields, the
/// disc's times are half a field before those of every second one.)
#[test]
fn film_made_film_again_has_each_picture_once() {
    use disccraft_transcode::hd::{HdCodec, HdOptions, transcode_h264};
    use disccraft_transcode::{FrameReader, RateMode, Rendering, TranscodeOptions, transcode};

    let dir = disccraft_test_support::TempDir::new("soft-pulldown-film").unwrap();
    let path = dir.path().join("pulldown.m2v");
    std::fs::write(&path, soft_pulldown_stream(0)).unwrap();
    assert!(disccraft_transcode::film_is_pulled_down(
        &path,
        (24_000, 1001)
    ));
    assert!(!disccraft_transcode::film_is_pulled_down(
        &path,
        (30_000, 1001)
    ));

    let (hd, index) = (dir.path().join("hd.m2v"), dir.path().join("hd.idx"));
    let options = HdOptions {
        width: 1280,
        height: 720,
        fps_num: 24_000,
        fps_den: 1001,
        target_kbps: 15_000,
        max_kbps: 20_000,
        codec: HdCodec::Mpeg2,
        quality: 1,
        rendering: Rendering::default(),
        mode: RateMode::Vbr,
        interlaced: false,
        wide: false,
    };
    let frames = transcode_h264(&path, &hd, &index, &options, &mut |_| {}).unwrap();
    assert_eq!(frames, 24);
    let all: Vec<usize> = (0..FRAMES).collect();
    let reader = FrameReader::open(&hd).unwrap();
    let shown: Vec<usize> = (0..FRAMES)
        .map(|picture| {
            let seconds = (picture as f64 + 0.5) * 1001.0 / 24_000.0;
            frame_index(&reader.frame(seconds).unwrap().2)
        })
        .collect();
    assert_eq!(shown, all);

    let (dvd, sound) = (dir.path().join("dvd.m2v"), dir.path().join("dvd.wav"));
    let options = TranscodeOptions {
        film: true,
        quality: 1,
        ..TranscodeOptions::default()
    };
    let made = transcode(&path, &dvd, &sound, &options, &mut |_| {}).unwrap();
    assert_eq!(made.frames, 24);
    // The 60 fields: each picture two or three of them.
    let reader = FrameReader::open(&dvd).unwrap();
    let mut shown: Vec<usize> = (0..60)
        .map(|field| {
            let seconds = (f64::from(field) + 0.5) * 1001.0 / 60_000.0;
            frame_index(&reader.frame(seconds).unwrap().2)
        })
        .collect();
    shown.dedup();
    assert_eq!(shown, all);
}

/// The pictures of an elementary stream, each with the headers before it.
fn pictures(stream: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut header = None;
    for at in 0..stream.len() - 3 {
        match stream[at..at + 4] {
            [0, 0, 1, 0xB3 | 0xB8] => header = header.or(Some(at)),
            [0, 0, 1, 0] => starts.push(header.take().unwrap_or(at)),
            _ => {}
        }
    }
    let ends = starts.iter().copied().skip(1).chain([stream.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|(start, end)| &stream[*start..end])
        .collect()
}

/// M6.814: a film stream that says when its I pictures are shown, and nothing of the others, shows
/// each at its fields too. (The others were counted two fields each: the last one of a group stood for a third of a second,
/// and those before it came up to a tenth of a second early.)
#[test]
fn film_that_says_the_times_of_its_i_pictures_only_is_shown_at_its_fields() {
    use disccraft_test_support::m2ts::{Pes, m2ts};

    let dir = disccraft_test_support::TempDir::new("soft-pulldown-stamps").unwrap();
    let stream = soft_pulldown_stream(1);
    let pictures = pictures(&stream);
    assert_eq!(pictures.len(), FRAMES);
    let field = 1001.0 / 60_000.0;
    let file = |name: &str, stamped: &dyn Fn(usize) -> bool| {
        let packets: Vec<Pes> = pictures
            .iter()
            .enumerate()
            .map(|(index, picture)| Pes {
                pid: 0x1011,
                stream_id: 0xE0,
                extension: None,
                pts: stamped(index).then(|| 90_000 + (index * 5 / 2) as u64 * 3003 / 2),
                payload: picture.to_vec(),
            })
            .collect();
        let path = dir.path().join(name);
        std::fs::write(&path, m2ts(&[(0x1011, 0x02)], &packets)).unwrap();
        path
    };
    let few = file("few.m2ts", &|index| index % 12 == 0);
    let all = file("all.m2ts", &|_| true);
    for path in [&few, &all] {
        let seconds = disccraft_transcode::probe_seconds(path).unwrap();
        assert!((seconds - 60.0 * field).abs() < 1.5 * field, "{seconds} s");
        let mut start = 0.0;
        for index in 0..FRAMES {
            let fields = if index % 2 == 1 { 3.0 } else { 2.0 };
            let middle = start + fields * field / 2.0;
            let (_, _, rgb) = disccraft_transcode::frame_at(path, middle).unwrap();
            assert_eq!(
                frame_index(&rgb),
                index,
                "{} at {middle:.4} s",
                path.display()
            );
            start += fields * field;
        }
    }
    let (ntsc, film) = ((30_000, 1001), (24_000, 1001));
    let is_wrong = disccraft_transcode::film_is_pulled_down;
    assert!(is_wrong(&few, ntsc) && is_wrong(&few, film));
    assert!(!is_wrong(&all, ntsc));
}
