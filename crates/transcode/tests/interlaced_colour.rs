//! M6.790: an interlaced recording with a colour sample on every line (NTSC DV's 4:1:1) keeps the colours of its
//! two fields apart. The footage is red, blue and green in turn, a colour a field, 59.94 fields a second, the bottom
//! field first as DV's; each field of an interlaced stream of the same height (a Blu-ray's 480i) and of an enlarged one
//! (1080i) has the one colour of its moment, and so has each picture of a progressive one (720p59.94).
//! M6.794: the same footage in ProRes, whose frames say which field comes first, either one. Made and checked with ffmpeg
//! as the oracle (skipped without it).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use disccraft_test_support::{TempDir, ffmpeg};
use disccraft_transcode::hd::{HdCodec, HdOptions, transcode_h264};
use disccraft_transcode::{
    RateMode, Rendering, fields_were_misread, is_interlaced_with_full_chroma, kept_fields,
};
use std::path::Path;
use std::process::Command;

/// Red, blue and green pictures of `size` in turn, two a frame, the first one's lines at the `first` (`top` or
/// `bottom`), coded with `args` in `video`: three colours, for with two, each frame would be like the one before it, and
/// rightly taken for a still picture.
fn footage(ffmpeg: &Path, video: &Path, size: &str, first: &str, args: &[&str]) {
    let order = if first == "top" { "tff" } else { "bff" };
    let source = |colour: &str| format!("color={colour}:size={size}:rate=60000/1001");
    let graph = format!(
        "{}[r];{}[b];{}[g];\
         [r][b]overlay=enable='eq(mod(n,3),1)':shortest=1[rb];\
         [rb][g]overlay=enable='eq(mod(n,3),2)':shortest=1,format=yuv444p,\
         tinterlace=mode=interleave_{first},setfield={order}",
        source("red"),
        source("blue"),
        source("lime"),
    );
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", &graph])
        .args(["-t", "0.5", "-r", "30000/1001"])
        .args(args)
        .arg(video)
        .status()
        .unwrap();
    assert!(made.success());
}

/// The options of a stream of `size`, `rate` frames a second.
fn hd((width, height): (u32, u32), rate: (u32, u32), interlaced: bool) -> HdOptions {
    HdOptions {
        width,
        height,
        fps_num: rate.0,
        fps_den: rate.1,
        target_kbps: 12_000,
        max_kbps: 20_000,
        codec: HdCodec::H264,
        quality: 5,
        rendering: Rendering {
            max_quality: true,
            frame_blend: false,
        },
        mode: RateMode::Vbr,
        interlaced,
        wide: false,
    }
}

/// The mean Cb and Cr of the lines `first`, `first + step`, … of picture `index` of the stream `es`, their ends and
/// the bars around the picture left out.
fn colours(
    ffmpeg: &Path,
    es: &Path,
    index: usize,
    (width, height): (usize, usize),
    (first, step): (usize, usize),
) -> [f64; 2] {
    let decoded = Command::new(ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(es)
        .args(["-vf", &format!(r"select=eq(n\,{index})"), "-frames:v", "1"])
        .args(["-f", "rawvideo", "-pix_fmt", "yuv420p", "-"])
        .output()
        .unwrap();
    assert_eq!(
        decoded.stdout.len(),
        width * height * 3 / 2,
        "{}",
        String::from_utf8_lossy(&decoded.stderr)
    );
    let (across, down) = (width / 2, height / 2);
    [0, 1].map(|plane| {
        let start = width * height + plane * across * down;
        let samples: Vec<f64> = (8 + first..down - 8)
            .step_by(step)
            .flat_map(|row| {
                let at = start + row * across;
                decoded.stdout[at + across / 4..at + across * 3 / 4].to_vec()
            })
            .map(f64::from)
            .collect();
        samples.iter().sum::<f64>() / samples.len() as f64
    })
}

/// The one colour of the footage that Cb and Cr are, in BT.601 and BT.709 both.
fn colour([cb, cr]: [f64; 2]) -> &'static str {
    match (cb, cr) {
        (..120.0, 220.0..) => "red",
        (220.0.., ..130.0) => "blue",
        (..80.0, ..60.0) => "green",
        _ => "mixed",
    }
}

#[test]
fn each_field_keeps_the_colours_of_its_moment() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("interlaced-colour").unwrap();
    let dv = dir.join("fields.dv");
    let coded = ["-aspect", "4:3", "-c:v", "dvvideo", "-pix_fmt", "yuv411p"];
    footage(&ffmpeg, &dv, "720x480", "bottom", &coded);
    assert!(is_interlaced_with_full_chroma(&dv));
    assert!(!fields_were_misread(&dv));
    // Frame 6 has fields 12 (the bottom one, first) and 13.
    for (name, size) in [("480i", (720, 480)), ("1080i", (1920, 1080))] {
        let es = dir.path().join(format!("{name}.h264"));
        let options = hd(size, (30_000, 1001), true);
        transcode_h264(&dv, &es, &es.with_extension("idx"), &options, &mut |_| {}).unwrap();
        let size = (size.0 as usize, size.1 as usize);
        let fields = [0, 1].map(|first| colours(&ffmpeg, &es, 6, size, (first, 2)));
        assert_eq!(fields.map(colour), ["blue", "red"], "{name}: {fields:?}");
    }
    let es = dir.path().join("720p.h264");
    let options = hd((1280, 720), (60_000, 1001), false);
    transcode_h264(&dv, &es, &es.with_extension("idx"), &options, &mut |_| {}).unwrap();
    let pictures = [8, 9].map(|index| colours(&ffmpeg, &es, index, (1280, 720), (0, 1)));
    assert_eq!(pictures.map(colour), ["green", "red"], "720p: {pictures:?}");
}

#[test]
fn prores_keeps_the_colours_of_its_fields_either_one_first() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("interlaced-prores").unwrap();
    let coded = [
        "-flags",
        "+ildct",
        "-c:v",
        "prores_ks",
        "-pix_fmt",
        "yuv422p10le",
    ];
    let (size, rate) = ((1920, 1080), (30_000, 1001));
    for (first, upper_first) in [("top", true), ("bottom", false)] {
        let video = dir.join(format!("{first}.mov"));
        footage(&ffmpeg, &video, "1920x1080", first, &coded);
        assert!(is_interlaced_with_full_chroma(&video), "{first}");
        assert!(fields_were_misread(&video), "{first}");
        assert_eq!(kept_fields(&video, rate), Some(upper_first));
        // Frame 6 has fields 12 (red, the first) and 13 (blue).
        let es = dir.join(format!("{first}.h264"));
        let options = hd(size, rate, true);
        transcode_h264(
            &video,
            &es,
            &es.with_extension("idx"),
            &options,
            &mut |_| {},
        )
        .unwrap();
        let fields = [0, 1].map(|first| colours(&ffmpeg, &es, 6, (1920, 1080), (first, 2)));
        let expected = if upper_first {
            ["red", "blue"]
        } else {
            ["blue", "red"]
        };
        assert_eq!(fields.map(colour), expected, "{first}: {fields:?}");
        // Each picture of a progressive stream of twice the rate is one field's moment: 8 is green, 9 red.
        let es = dir.join(format!("{first}-720p.h264"));
        let options = hd((1280, 720), (60_000, 1001), false);
        transcode_h264(
            &video,
            &es,
            &es.with_extension("idx"),
            &options,
            &mut |_| {},
        )
        .unwrap();
        let pictures = [8, 9].map(|index| colours(&ffmpeg, &es, index, (1280, 720), (0, 1)));
        assert_eq!(
            pictures.map(colour),
            ["green", "red"],
            "{first}: {pictures:?}"
        );
    }
}
