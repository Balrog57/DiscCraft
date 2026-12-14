//! M6.813: H.264 in a Matroska file, and in an MP4 that counts in milliseconds, made for a DVD: where 30 frames a second
//! drift past the disc's 29.97 one picture is left out (a stutter of half a second there before), and a file whose
//! pictures start a frame and a bit after its sound has every picture once (two of three were left out or shown twice).
//! M6.955: and where each field has the picture at its own time, it is at most the millisecond early that all of them may
//! be. ffmpeg makes the files; skipped without it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::path::Path;
use std::process::Command;

use disccraft_test_support::{TempDir, ffmpeg, ffprobe};
use disccraft_transcode::{
    FrameReader, RateMode, Standard, TranscodeOptions, is_paced_by_fields, times_are_rounded,
    transcode,
};

const NTSC: (u32, u32) = (30_000, 1001);
const PAL: (u32, u32) = (25, 1);

/// How bright picture `index` is.
fn level(index: usize) -> u8 {
    u8::try_from(40 + index % 8 * 25).unwrap()
}

/// `out`: four seconds of pictures, each of one [`level`], `rate` a second, `late` seconds after the start of the sound.
fn make(ffmpeg: &Path, out: &Path, rate: &str, late: &str) {
    make_long(ffmpeg, out, (rate, 4), late);
}

/// [`make`], of `seconds`.
fn make_long(ffmpeg: &Path, out: &Path, (rate, seconds): (&str, u32), late: &str) {
    let pictures = out.with_extension("pictures.mkv");
    let sound = out.with_extension("sound.wav");
    for (file, args) in [
        (
            &pictures,
            format!(
                "-f lavfi -i nullsrc=s=320x180:r={rate}:d={seconds},format=yuv420p,geq=lum='40+25*mod(N\\,8)':cb=128:cr=128 \
                 -c:v libx264 -preset ultrafast -qp 10 -bf 2"
            ),
        ),
        (
            &sound,
            format!("-f lavfi -i sine=frequency=440:sample_rate=48000:duration={seconds}"),
        ),
    ] {
        let made = Command::new(ffmpeg)
            .args(["-v", "error", "-y"])
            .args(args.split_whitespace())
            .arg(file)
            .status()
            .unwrap();
        assert!(made.success(), "{}", file.display());
    }
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-itsoffset", late, "-i"])
        .arg(&pictures)
        .arg("-i")
        .arg(&sound)
        .args("-map 0:v -map 1:a -c:v copy -c:a ac3 -video_track_timescale 1000".split(' '))
        .arg(out)
        .status()
        .unwrap();
    assert!(made.success(), "{}", out.display());
}

/// Which picture (modulo eight) is as bright as `found`.
fn shown(found: u8) -> usize {
    // Studio levels made 0 to 255.
    let full = |index: usize| (f64::from(level(index)) - 16.0) * 255.0 / 219.0;
    (0..8)
        .min_by(|one, other| {
            let off = |index: usize| (full(index) - f64::from(found)).abs();
            off(*one).total_cmp(&off(*other))
        })
        .unwrap()
}

/// When `input`'s pictures are shown, in seconds from the file's start, as ffprobe (an outside oracle) reads them.
fn times(ffprobe: &Path, input: &Path) -> Vec<f64> {
    let read = Command::new(ffprobe)
        .args("-v error -select_streams v:0 -show_entries frame=pts_time -of csv=p=0".split(' '))
        .arg(input)
        .output()
        .unwrap();
    String::from_utf8(read.stdout)
        .unwrap()
        .lines()
        .filter_map(|line| line.trim_end_matches(',').parse().ok())
        .collect()
}

/// Every one of `fields` (its number, the picture it shows modulo eight) of a disc of `rate` frames a second shows the
/// picture of `times` at its time, picture 0 being `first`: at most 1.5 ms before it starts (a millisecond, and half of
/// one that the file's times are rounded by), and never after it is over.
fn none_is_early(
    name: &str,
    fields: &[(usize, usize)],
    rate: (u32, u32),
    (times, first): (&[f64], usize),
) {
    for (field, found) in fields {
        let time = *field as f64 * f64::from(rate.1) / (2.0 * f64::from(rate.0));
        let around = times.partition_point(|start| *start <= time);
        // The one shown then, the one before or the one after.
        let picture = (around.saturating_sub(2)..around + 1)
            .find(|picture| (picture + first) % 8 == *found)
            .unwrap_or_else(|| panic!("{name}, field {field}: another picture, {found}"));
        let early = times[picture] - time;
        let over = time - times[picture + 1];
        assert!(
            early <= 0.0015 && over <= 0.0005,
            "{name}, field {field} at {time:.4} s: picture {picture}, {:.2} ms early",
            early * 1000.0
        );
    }
}

/// The steps between the pictures 3 to 100 of the DVD made of `input` (modulo eight).
fn steps(input: &Path) -> Vec<usize> {
    let (video, sound) = (input.with_extension("m2v"), input.with_extension("wav"));
    let options = TranscodeOptions {
        quality: 1,
        mode: RateMode::Vbr,
        ..TranscodeOptions::default()
    };
    let _ = transcode(input, &video, &sound, &options, &mut |_| {}).unwrap();
    let reader = FrameReader::open(&video).unwrap();
    let pictures: Vec<usize> = (3..100)
        .map(|frame| {
            let seconds = (f64::from(frame) + 0.5) * 1001.0 / 30_000.0;
            let (_, _, rgb) = reader.frame(seconds).unwrap();
            shown(rgb[(240 * 720 + 360) * 3])
        })
        .collect();
    pictures
        .windows(2)
        .map(|pair| (pair[1] + 8 - pair[0]) % 8)
        .collect()
}

#[test]
fn pictures_with_rounded_times_go_on_a_disc_one_after_the_other() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("rounded-times").unwrap();
    for extension in ["mkv", "mp4"] {
        let drift = dir.path().join(format!("drift.{extension}"));
        make(&ffmpeg, &drift, "30", "0.036");
        assert!(times_are_rounded(&drift, NTSC), "{extension}");
        let found = steps(&drift);
        let other: Vec<usize> = found.iter().copied().filter(|step| *step != 1).collect();
        assert_eq!(other, [2], "{extension}: {found:?}");

        let edge = dir.path().join(format!("edge.{extension}"));
        make(&ffmpeg, &edge, "30000/1001", "0.034");
        assert!(times_are_rounded(&edge, NTSC), "{extension}");
        assert_eq!(steps(&edge), [1; 96], "{extension}");

        let usual = dir.path().join(format!("usual.{extension}"));
        make(&ffmpeg, &usual, "30000/1001", "0");
        assert!(!times_are_rounded(&usual, NTSC), "{extension}");
    }
}

/// M6.955: the fields of 24 pictures a second from a Matroska file on an NTSC disc, and of a file cut out of one on a PAL
/// disc, are not more than a millisecond early (and half of one of rounding). What such a file's own times are allowed was
/// added to what each field is, and pictures were shown up to 2.3 ms before their time.
#[test]
fn a_fields_picture_is_allowed_one_millisecond() {
    let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg(), ffprobe()) else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("fields-of-rounded-times").unwrap();
    let film = dir.join("film.mkv");
    make_long(&ffmpeg, &film, ("24", 8), "0");
    assert!(times_are_rounded(&film, NTSC) && is_paced_by_fields(&film, NTSC));
    let whole = dir.join("whole.mkv");
    make(&ffmpeg, &whole, "30000/1001", "0");
    let cut = dir.join("cut.mp4");
    let made = Command::new(&ffmpeg)
        .args(["-v", "error", "-y", "-ss", "1.034", "-i"])
        .arg(&whole)
        .args(["-c", "copy"])
        .arg(&cut)
        .status()
        .unwrap();
    assert!(made.success() && is_paced_by_fields(&cut, PAL));
    for (input, standard, rate, first, fields) in [
        // A picture starts a millisecond or two after a field from field 380 on (6.3 s).
        (&film, Standard::Ntsc, NTSC, 0, 360..460),
        (&cut, Standard::Pal, PAL, 31, 4..130),
    ] {
        let name = input.file_name().unwrap().to_string_lossy();
        let times = times(&ffprobe, input);
        let at = (times.as_slice(), first);
        let fps = f64::from(rate.0) / f64::from(rate.1);
        // As the Project Preview shows them, and on the disc.
        let reader = FrameReader::open(input).unwrap().at_disc_fps(fps);
        let preview: Vec<(usize, usize)> = fields
            .clone()
            .map(|field| {
                let index = i64::try_from(field).unwrap();
                let (_, _, rgb) = reader.disc_field(index, (fps, true), (320, 180)).unwrap();
                (field, shown(rgb[(90 * 320 + 160) * 3]))
            })
            .collect();
        none_is_early(&format!("{name}, the preview"), &preview, rate, at);
        let (video, sound) = (input.with_extension("m2v"), input.with_extension("wav"));
        let options = TranscodeOptions {
            standard,
            quality: 1,
            mode: RateMode::Vbr,
            ..TranscodeOptions::default()
        };
        let _ = transcode(input, &video, &sound, &options, &mut |_| {}).unwrap();
        let disc = FrameReader::open(&video).unwrap();
        let disc: Vec<(usize, usize)> = fields
            .map(|field| {
                let seconds = (field / 2) as f64 / fps + 0.25 / fps;
                let top = field % 2 == 0;
                let (_, _, rgb) = disc.field_sized(seconds, 320, 180, top).unwrap();
                (field, shown(rgb[(90 * 320 + 160) * 3]))
            })
            .collect();
        none_is_early(&format!("{name}, the disc"), &disc, rate, at);
    }
}

/// M6.838: an MP4 cut without converting, its edit a little before a picture (a time asked for in milliseconds), starts
/// with that picture, in the app and on the disc, and one copied out of a Matroska file (its times rounded) does so when
/// it is cut on a picture. The last picture before the cut, of another scene, was there for a frame.
#[test]
fn a_file_cut_just_before_a_picture_starts_with_it() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("cut-start").unwrap();
    let copy = |input: &Path, from: &str, out: &Path| {
        let made = Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-ss", from, "-i"])
            .arg(input)
            .args(["-c", "copy"])
            .arg(out)
            .status()
            .unwrap();
        assert!(made.success(), "{}", out.display());
    };
    let whole = dir.join("whole.mkv");
    make(&ffmpeg, &whole, "30000/1001", "0");
    let exact = dir.join("exact.mp4");
    let made = Command::new(&ffmpeg)
        .args(["-v", "error", "-y", "-r", "30000/1001", "-i"])
        .arg(&whole)
        .args(
            "-map 0:v -c:v libx264 -preset ultrafast -qp 10 -bf 2 -video_track_timescale 30000"
                .split(' '),
        )
        .arg(&exact)
        .status()
        .unwrap();
    assert!(made.success());
    // Picture 31 starts at 1.034367 s, 1.034 s in the Matroska file.
    for (input, from, name) in [
        (&exact, "1.033", "early.mp4"),
        (&whole, "1.034", "rounded.mp4"),
    ] {
        let cut = dir.join(name);
        copy(input, from, &cut);
        let source = FrameReader::open(&cut).unwrap();
        let (width, height, rgb) = source.frame(0.0).unwrap();
        let middle = (height / 2 * width + width / 2) * 3;
        let found = rgb[usize::try_from(middle).unwrap()];
        let shown = (f64::from(level(31)) - 16.0) * 255.0 / 219.0;
        assert!(
            (shown - f64::from(found)).abs() < 8.0,
            "{name}: {shown} {found}"
        );
        assert!(disccraft_transcode::started_before_its_cut(&cut), "{name}");
        let steps = steps(&cut);
        // (It is 2.97 seconds long.)
        assert!(
            steps[..80].iter().all(|step| *step == 1),
            "{name}: {steps:?}"
        );
    }
    assert!(!disccraft_transcode::started_before_its_cut(&exact));
    assert!(!disccraft_transcode::started_before_its_cut(&whole));
}
