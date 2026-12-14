//! M6.785: progressive footage of about twice a disc's frames (59.94p, 50p) gives each field of an interlaced disc a
//! frame of its own: made whole frames, every second one of them was left out. A white bar moves 24 pixels a frame
//! through 1280 x 720 at 59.94 frames a second (coded by DiscCraft's own MPEG-2 encoder, so the test needs no other
//! tool). On an NTSC DVD and on a 1080i Blu-ray, in MPEG-2 and in H.264, the top field of frame `n` shows the bar of
//! source frame `2 n` and the bottom one that of frame `2 n + 1`, each bar alone; on a PAL DVD the fields, 50 a second,
//! show the frames shown at their times. The fast footage made film goes on as whole frames, both fields of one.
//!
//! M6.955: footage of 23.976 frames a second gives each field the frame shown at its time too: on an NTSC disc each is
//! shown for three fields and two in turn, and on a PAL one for two, and once in half a second for three. Made whole
//! frames, one in four was shown twice as long as the others, or one a second.
//!
//! M6.956: interlaced footage of another rate (50i on an NTSC disc, 59.94i on a PAL one) gives each field the moment of
//! its field shown at that time: 50 or 60 moments a second had come down to 30 or 25.
//!
//! The Project Preview's pictures (`FrameReader::disc_field`) are the same frames. The H.264 is decoded with ffmpeg
//! (that part skipped without it).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::path::{Path, PathBuf};

use disccraft_test_support::{TempDir, ffmpeg};
use disccraft_transcode::hd::{H264Frames, HdCodec, HdOptions, transcode_h264};
use disccraft_transcode::{
    FrameReader, RateMode, Rendering, Standard, TranscodeOptions, has_a_frame_a_field,
    has_moments_of_another_rate, is_paced_by_fields, kept_fields, transcode,
};

const WIDTH: usize = 1280;
const HEIGHT: usize = 720;
const FRAMES: usize = 48;
const NTSC: (u32, u32) = (30_000, 1001);
const PAL: (u32, u32) = (25, 1);

/// Where the bar of source frame `index` starts.
fn bar(index: usize) -> usize {
    40 + index * 24
}

/// The footage at `rate` frames a second, in `dir`.
fn footage(dir: &Path, rate: (u32, u32)) -> PathBuf {
    let options = hd(HdCodec::Mpeg2, (1280, 720), rate, false);
    let mut stream = H264Frames::new(&options).unwrap();
    for index in 0..FRAMES {
        let mut rgb = vec![16_u8; WIDTH * HEIGHT * 3];
        for row in rgb.as_chunks_mut::<{ WIDTH * 3 }>().0 {
            row[bar(index) * 3..(bar(index) + 16) * 3].fill(235);
        }
        stream.push_rgb(&rgb).unwrap();
    }
    let path = dir.join(format!("footage-{}.m2v", rate.0));
    std::fs::write(&path, stream.finish().unwrap().0).unwrap();
    path
}

/// The same bar, `rate` frames of 1080i a second, each field a place further on than the one before it, the top field of
/// each frame first.
fn interlaced_footage(dir: &Path, rate: (u32, u32)) -> PathBuf {
    const STRIDE: usize = 1920 * 3;
    let options = hd(HdCodec::Mpeg2, (1920, 1080), rate, false);
    let mut stream = H264Frames::of_fields(&options, Some(true)).unwrap();
    for frame in 0..FRAMES / 2 {
        let mut rgb = vec![16_u8; STRIDE * 1080];
        for (line, row) in rgb.as_chunks_mut::<STRIDE>().0.iter_mut().enumerate() {
            let left = bar(2 * frame + line % 2) * 3 / 2;
            row[left * 3..(left + 24) * 3].fill(235);
        }
        stream.push_rgb(&rgb).unwrap();
    }
    let path = dir.join(format!("interlaced-{}.m2v", rate.0));
    std::fs::write(&path, stream.finish().unwrap().0).unwrap();
    path
}

fn hd(
    codec: HdCodec,
    (width, height): (u32, u32),
    (fps_num, fps_den): (u32, u32),
    interlaced: bool,
) -> HdOptions {
    HdOptions {
        width,
        height,
        fps_num,
        fps_den,
        target_kbps: 20_000,
        max_kbps: 25_000,
        codec,
        quality: 3,
        rendering: Rendering::default(),
        mode: RateMode::Vbr,
        interlaced,
        wide: false,
    }
}

fn dvd(standard: Standard, film: bool, rendering: Rendering) -> TranscodeOptions {
    TranscodeOptions {
        standard,
        video_bitrate: 7_000_000,
        max_bitrate: 8_000_000,
        wide: true,
        gop_starts: Vec::new(),
        mode: RateMode::Vbr,
        film,
        quality: 3,
        rendering,
        scan_file: None,
    }
}

/// The left edge of the bright columns in the middle of a 1280 x 720 RGB24 picture and how many there are.
fn bright(rgb: &[u8]) -> (usize, usize) {
    let columns: Vec<usize> = (0..WIDTH)
        .filter(|x| (340..380).all(|y| rgb[(y * WIDTH + x) * 3] > 125))
        .collect();
    (
        columns.first().copied().unwrap_or(usize::MAX),
        columns.len(),
    )
}

/// The bars of the fields of `video`'s frames 2, 7, 12 and 17, `rate` a second: the top one's and the bottom one's.
fn fields(video: &Path, rate: (u32, u32)) -> Vec<(usize, [(usize, usize); 2])> {
    fields_of(video, rate, &[2, 7, 12, 17])
}

/// [`fields`] of `video`'s `frames`.
fn fields_of(
    video: &Path,
    rate: (u32, u32),
    frames: &[usize],
) -> Vec<(usize, [(usize, usize); 2])> {
    let reader = FrameReader::open(video).unwrap();
    frames
        .iter()
        .map(|&frame| {
            let seconds = (frame as f64 + 0.5) * f64::from(rate.1) / f64::from(rate.0);
            let bars = [true, false].map(|top| {
                let (_, _, rgb) = reader.field_sized(seconds, 1280, 720, top).unwrap();
                bright(&rgb)
            });
            (frame, bars)
        })
        .collect()
}

/// Every field of `found` shows one bar, that of the source frame `shown` gives for (frame, bottom field).
fn each_shows(
    name: &str,
    found: &[(usize, [(usize, usize); 2])],
    shown: impl Fn(usize, bool) -> usize,
) {
    for (frame, bars) in found {
        for (bottom, (left, width)) in [false, true].into_iter().zip(bars) {
            let source = shown(*frame, bottom);
            assert!(
                left.abs_diff(bar(source)) <= 3 && (12..=20).contains(width),
                "{name}, frame {frame}, bottom field {bottom}: a bar at {left}, {width} wide; source frame \
                 {source}'s is at {}",
                bar(source)
            );
        }
    }
}

#[test]
fn each_field_of_a_dvd_shows_a_frame_of_its_own() {
    let dir = TempDir::new("frame-a-field-dvd").unwrap();
    let fast = footage(dir.path(), (60_000, 1001));
    assert!(has_a_frame_a_field(&fast, NTSC) && has_a_frame_a_field(&fast, PAL));
    assert_eq!(kept_fields(&fast, NTSC), Some(true));
    let make = |name: &str, input: &Path, options: &TranscodeOptions| {
        let video = dir.path().join(format!("{name}.m2v"));
        let sound = dir.path().join(format!("{name}.wav"));
        transcode(input, &video, &sound, options, &mut |_| {}).unwrap();
        video
    };
    // Plain, and with both of Encore's rendering checkboxes (two frames mixed only where a field falls between two).
    let every = Rendering {
        max_quality: true,
        frame_blend: true,
    };
    for (name, rendering) in [("plain", Rendering::default()), ("every", every)] {
        let video = make(name, &fast, &dvd(Standard::Ntsc, false, rendering));
        each_shows(name, &fields(&video, NTSC), |frame, bottom| {
            2 * frame + usize::from(bottom)
        });
    }
    // PAL: field k is at k/50 s, and the source's frame there (a millisecond later) is k * 59.94 / 50, rounded down.
    let pal = make(
        "pal",
        &fast,
        &dvd(Standard::Pal, false, Rendering::default()),
    );
    each_shows("pal", &fields(&pal, PAL), |frame, bottom| {
        ((2 * frame + usize::from(bottom)) * 20 + 1) * 60 / 1001
    });

    // Film: whole frames, 23.976 a second, every fifth of the footage's two fifths.
    let film = make(
        "film",
        &fast,
        &dvd(Standard::Ntsc, true, Rendering::default()),
    );
    let reader = FrameReader::open(&film).unwrap();
    for picture in [2_usize, 7, 12] {
        let seconds = (picture as f64 + 0.5) * 1001.0 / 24_000.0;
        let bars = [true, false].map(|top| {
            let (_, _, rgb) = reader.field_sized(seconds, 1280, 720, top).unwrap();
            bright(&rgb)
        });
        each_shows("film", &[(picture, bars)], |picture, _| picture * 5 / 2);
    }
}

/// M6.955: field `k` of a disc shows the film frame at its time: two fifths of `k` on an NTSC disc, `k` * 23.976 / 50 (a
/// millisecond later) on a PAL one.
#[test]
fn film_is_shown_for_three_fields_and_two() {
    let dir = TempDir::new("frame-a-field-film").unwrap();
    let film = footage(dir.path(), (24_000, 1001));
    let ntsc = |frame: usize, bottom: bool| (2 * frame + usize::from(bottom)) * 2 / 5;
    let pal = |frame: usize, bottom: bool| ((2 * frame + usize::from(bottom)) * 20 + 1) * 24 / 1001;
    // The pattern comes again after 5 frames, and after 25 or so.
    let frames: Vec<usize> = (0..32).collect();
    for rate in [NTSC, PAL] {
        assert!(!has_a_frame_a_field(&film, rate) && is_paced_by_fields(&film, rate));
        assert_eq!(kept_fields(&film, rate), Some(true));
    }
    for (name, standard, rate) in [("ntsc", Standard::Ntsc, NTSC), ("pal", Standard::Pal, PAL)] {
        let video = dir.path().join(format!("{name}.m2v"));
        let sound = dir.path().join(format!("{name}.wav"));
        let options = dvd(standard, false, Rendering::default());
        transcode(&film, &video, &sound, &options, &mut |_| {}).unwrap();
        each_shows(name, &fields_of(&video, rate, &frames), |frame, bottom| {
            if rate == NTSC {
                ntsc(frame, bottom)
            } else {
                pal(frame, bottom)
            }
        });
    }
    for (name, rate) in [("1080i59", NTSC), ("1080i50", PAL)] {
        let video = dir.path().join(format!("{name}.m2v"));
        let index = dir.path().join(format!("{name}.idx"));
        let options = hd(HdCodec::Mpeg2, (1920, 1080), rate, false);
        transcode_h264(&film, &video, &index, &options, &mut |_| {}).unwrap();
        each_shows(name, &fields_of(&video, rate, &frames), |frame, bottom| {
            if rate == NTSC {
                ntsc(frame, bottom)
            } else {
                pal(frame, bottom)
            }
        });
    }
    // The Project Preview's pictures of a disc's fields.
    let reader = FrameReader::open(&film).unwrap();
    for index in [0_usize, 2, 3, 4, 5, 12, 13, 14, 15, 40] {
        let fps = f64::from(NTSC.0) / f64::from(NTSC.1);
        let at = i64::try_from(index).unwrap();
        let (_, _, rgb) = reader.disc_field(at, (fps, true), (1280, 720)).unwrap();
        let (left, _) = bright(&rgb);
        let expected = bar(index * 2 / 5);
        assert!(
            left.abs_diff(expected) <= 2,
            "picture {index}: a bar at {left}, not at {expected}"
        );
    }
}

/// How bright picture `index` of [`odd_shape`] is.
fn level(index: usize) -> u8 {
    u8::try_from(40 + index % 8 * 25).unwrap()
}

/// `out`: a second and a half of film in H.264 of `size`, each picture of one [`level`], shown turned by `turn` degrees.
fn odd_shape(ffmpeg: &Path, out: &Path, size: &str, turn: Option<&str>) {
    let run = |arguments: &[&str], out: &Path| {
        let made = std::process::Command::new(ffmpeg)
            .args(["-v", "error", "-y"])
            .args(arguments)
            .arg(out)
            .status();
        assert!(made.unwrap().success(), "{}", out.display());
    };
    let source = format!(
        "nullsrc=s={size}:r=24000/1001:d=1.5,format=yuv420p,geq=lum='40+25*mod(N\\,8)':cb=128:cr=128"
    );
    let coded = out.with_extension("coded.mp4");
    let encode = "-c:v libx264 -preset ultrafast -qp 10".split(' ');
    let mut arguments = vec!["-f", "lavfi", "-i", &source];
    arguments.extend(encode);
    run(&arguments, &coded);
    let from = coded.to_string_lossy();
    let mut arguments = turn.map_or_else(Vec::new, |turn| vec!["-display_rotation:v", turn]);
    arguments.extend(["-i", &from, "-c", "copy"]);
    run(&arguments, out);
}

/// M6.955: pictures that do not fill the frame go to the fields as the others do: an upright one (a phone's, turned by
/// its file, 4:3 high), one that is an odd number of pixels wide on a 1080-line Blu-ray (854 x 720: 1281), and a
/// widescreen one between bars above and below (1280 x 536). Each field, read by itself, is all of the brightness of the
/// film's picture at its time: two moments scaled together would be of one between theirs.
#[test]
fn pictures_of_other_shapes_keep_their_fields_apart() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("frame-a-field-shapes").unwrap();
    for (name, size, turn) in [
        ("turned.mp4", "640x480", Some("90")),
        ("odd.mp4", "854x720", None),
        ("wide.mp4", "1280x536", None),
    ] {
        let footage = dir.path().join(name);
        odd_shape(&ffmpeg, &footage, size, turn);
        for (disc, rate, standard) in [
            ("DVD", NTSC, Standard::Ntsc),
            ("DVD", PAL, Standard::Pal),
            ("Blu-ray", NTSC, Standard::Ntsc),
        ] {
            let video = footage.with_extension(format!("{disc}{}.m2v", rate.0));
            let beside = video.with_extension("beside");
            if disc == "DVD" {
                let options = dvd(standard, false, Rendering::default());
                transcode(&footage, &video, &beside, &options, &mut |_| {}).unwrap();
            } else {
                let options = hd(HdCodec::Mpeg2, (1920, 1080), rate, false);
                transcode_h264(&footage, &video, &beside, &options, &mut |_| {}).unwrap();
            }
            let reader = FrameReader::open(&video).unwrap();
            for field in 0..60_usize {
                let seconds = ((field / 2) as f64 + 0.5) * f64::from(rate.1) / f64::from(rate.0);
                let top = field % 2 == 0;
                let (_, _, rgb) = reader.field_sized(seconds, 1280, 720, top).unwrap();
                let picture = if rate == NTSC {
                    field * 2 / 5
                } else {
                    (field * 20 + 1) * 24 / 1001
                };
                // Studio levels made 0 to 255. The middle of every line of the picture's.
                let shown = (f64::from(level(picture)) - 16.0) * 255.0 / 219.0;
                for line in 150..570 {
                    for column in [560, 640, 720] {
                        let found = rgb[(line * WIDTH + column) * 3];
                        assert!(
                            (f64::from(found) - shown).abs() <= 6.0,
                            "{name} on a {disc} of {rate:?}, field {field}, line {line}: {found}, \
                             picture {picture} is {shown:.0}"
                        );
                    }
                }
            }
        }
    }
}

/// M6.956: field `k` of a disc shows the moment of the source's field at its time (a millisecond later): `k` * 50 /
/// 59.94 of 50i on an NTSC disc, `k` * 59.94 / 50 of 59.94i on a PAL one.
#[test]
fn interlaced_footage_of_another_rate_keeps_its_moments() {
    let dir = TempDir::new("frame-a-field-moments").unwrap();
    // The source's first and last moments have no field on one side.
    let frames: Vec<usize> = (1..18).collect();
    for (source, rate, standard) in [(PAL, NTSC, Standard::Ntsc), (NTSC, PAL, Standard::Pal)] {
        let footage = interlaced_footage(dir.path(), source);
        assert!(has_moments_of_another_rate(&footage, rate));
        assert!(!has_moments_of_another_rate(&footage, source));
        assert_eq!(kept_fields(&footage, rate), Some(true));
        let moment = |frame: usize, bottom: bool| {
            let field = 2 * frame + usize::from(bottom);
            if rate == NTSC {
                (field * 1001 + 60) / 1200
            } else {
                (field * 20 + 1) * 60 / 1001
            }
        };
        let dvd_file = dir.path().join(format!("{}.dvd.m2v", rate.0));
        let sound = dir.path().join(format!("{}.wav", rate.0));
        let options = dvd(standard, false, Rendering::default());
        transcode(&footage, &dvd_file, &sound, &options, &mut |_| {}).unwrap();
        let bd_file = dir.path().join(format!("{}.bd.m2v", rate.0));
        let index = dir.path().join(format!("{}.idx", rate.0));
        let options = hd(HdCodec::Mpeg2, (1920, 1080), rate, false);
        transcode_h264(&footage, &bd_file, &index, &options, &mut |_| {}).unwrap();
        for (name, file) in [("DVD", dvd_file), ("Blu-ray", bd_file)] {
            let name = format!("{name} of {rate:?}");
            each_shows(&name, &fields_of(&file, rate, &frames), moment);
        }
        // The Project Preview's pictures of the disc's fields.
        let reader = FrameReader::open(&footage).unwrap();
        for frame in [2_usize, 7, 12] {
            for bottom in [false, true] {
                let fps = f64::from(rate.0) / f64::from(rate.1);
                let at = i64::try_from(2 * frame + usize::from(bottom)).unwrap();
                let (_, _, rgb) = reader.disc_field(at, (fps, true), (1280, 720)).unwrap();
                let (left, _) = bright(&rgb);
                let expected = bar(moment(frame, bottom));
                assert!(
                    left.abs_diff(expected) <= 3,
                    "preview of {rate:?}, field {at}: a bar at {left}, not at {expected}"
                );
            }
        }
    }
}

/// M6.956: with Encore's frame blending, a frame of film made from 59.94i is one moment where it falls on one (every
/// second frame), and else two mixed. Whole frames were mixed, of two moments each.
#[test]
fn blended_film_of_interlaced_footage_mixes_moments() {
    let dir = TempDir::new("frame-a-field-blended").unwrap();
    let footage = interlaced_footage(dir.path(), NTSC);
    let film = dir.path().join("film.m2v");
    let sound = dir.path().join("film.wav");
    let rendering = Rendering {
        max_quality: false,
        frame_blend: true,
    };
    let options = dvd(Standard::Ntsc, true, rendering);
    transcode(&footage, &film, &sound, &options, &mut |_| {}).unwrap();
    let reader = FrameReader::open(&film).unwrap();
    for picture in [2_usize, 4, 10] {
        let seconds = (picture as f64 + 0.5) * 1001.0 / 24_000.0;
        let (_, _, rgb) = reader.frame_sized(seconds, 1280, 720).unwrap();
        each_shows("film", &[(picture, [bright(&rgb); 2])], |picture, _| {
            picture * 5 / 2
        });
    }
}

#[test]
fn each_field_of_a_blu_ray_shows_a_frame_of_its_own() {
    let dir = TempDir::new("frame-a-field-bd").unwrap();
    let fast = footage(dir.path(), (60_000, 1001));
    let make = |name: &str, codec: HdCodec| {
        let video = dir.path().join(name);
        let index = dir.path().join(format!("{name}.idx"));
        let options = hd(codec, (1920, 1080), NTSC, codec == HdCodec::H264);
        transcode_h264(&fast, &video, &index, &options, &mut |_| {}).unwrap();
        video
    };
    let own = |frame: usize, bottom: bool| 2 * frame + usize::from(bottom);
    let mpeg2 = make("bd.m2v", HdCodec::Mpeg2);
    each_shows("bd.m2v", &fields(&mpeg2, NTSC), own);

    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping the H.264");
        return;
    };
    let h264 = make("bd.h264", HdCodec::H264);
    let decoded = std::process::Command::new(ffmpeg)
        .args(["-v", "error", "-f", "h264", "-i"])
        .arg(&h264)
        .args(["-vf", r"select=eq(n\,7)+eq(n\,17)", "-frames:v", "2"])
        .args(["-fps_mode", "passthrough", "-f", "rawvideo"])
        .args(["-pix_fmt", "gray", "-"])
        .output()
        .unwrap();
    assert_eq!(
        decoded.stdout.len(),
        2 * 1920 * 1080,
        "{}",
        String::from_utf8_lossy(&decoded.stderr)
    );
    for (frame, luma) in [7, 17].into_iter().zip(decoded.stdout.chunks(1920 * 1080)) {
        // Rows 540 (the top field's) and 541, at 1280 wide.
        let bars = [540, 541].map(|row| {
            let line = &luma[row * 1920..(row + 1) * 1920];
            let columns: Vec<usize> = (0..1920).filter(|x| line[*x] > 125).collect();
            let first = columns.first().copied().unwrap_or(usize::MAX / 4);
            (first * 2 / 3, columns.len() * 2 / 3)
        });
        each_shows("bd.h264", &[(frame, bars)], own);
    }
}

#[test]
fn the_preview_shows_every_frame() {
    let dir = TempDir::new("frame-a-field-preview").unwrap();
    let fast = footage(dir.path(), (60_000, 1001));
    let reader = FrameReader::open(&fast).unwrap();
    let fps = f64::from(NTSC.0) / f64::from(NTSC.1);
    for index in [0_usize, 1, 2, 9, 20, 33] {
        let at = i64::try_from(index).unwrap();
        let (_, _, rgb) = reader.disc_field(at, (fps, true), (1280, 720)).unwrap();
        let (left, width) = bright(&rgb);
        assert!(
            left.abs_diff(bar(index)) <= 2 && (14..=18).contains(&width),
            "picture {index}: a bar at {left}, {width} wide, not at {}",
            bar(index)
        );
    }
}
