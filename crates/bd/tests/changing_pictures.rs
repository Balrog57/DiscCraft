//! M6.994: video whose pictures change their size or shape on the way while its clock runs on (a broadcast that goes from 4:3
//! to 16:9, or from a program in HD to one in SD; recordings put together without converting them). It went on the disc by what
//! its first pictures are: the rest was shown in the wrong shape or could not be played, or the build stopped. It is converted,
//! each picture in its own shape; a clip that has the first kind only goes on as it is. ffmpeg makes the streams; skipped
//! without it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use disccraft_project::{BdCodec, BdVideo, ClipTrim, DiscKind, Link, Project, VideoStandard};
use disccraft_test_support::{TempDir, ffmpeg};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The pictures of each part.
const PICTURES: usize = 24;

/// Runs ffmpeg; `false` when it fails.
fn run(ffmpeg: &Path, args: &str, files: &[&Path]) -> bool {
    let mut files = files.iter();
    let args = args.split_whitespace().map(|arg| match arg {
        "@" => files.next().unwrap().as_os_str().to_owned(),
        arg => arg.into(),
    });
    Command::new(ffmpeg)
        .args(["-v", "error", "-y"])
        .args(args.collect::<Vec<_>>())
        .status()
        .is_ok_and(|status| status.success())
}

/// A part of white pictures of `size` in the shape `aspect`, coded as `coding` says.
fn part(
    ffmpeg: &Path,
    dir: &TempDir,
    (size, aspect): (&str, &str),
    coding: &str,
) -> Option<PathBuf> {
    let out = dir.join(format!("{size}-{}.ts", aspect.replace(':', "")));
    let args = format!(
        "-f lavfi -i color=white:size={size}:rate=25 -frames:v {PICTURES} -pix_fmt yuv420p {coding} -aspect {aspect} \
         -f mpegts @"
    );
    run(ffmpeg, &args, &[&out]).then_some(out)
}

/// `parts` one after the other in the file `name`, on one clock.
fn joined(ffmpeg: &Path, dir: &TempDir, parts: &[PathBuf], name: &str) -> PathBuf {
    let list = dir.join("list.txt");
    let lines = parts.iter().map(|part| {
        let name = part.file_name().unwrap().to_string_lossy();
        format!("file '{name}'\n")
    });
    std::fs::write(&list, lines.collect::<String>()).unwrap();
    let out = dir.join(name);
    assert!(
        run(ffmpeg, "-f concat -i @ -c copy @", &[&list, &out]),
        "{name}"
    );
    out
}

/// The lit part of each picture of `file`'s video: the share of its lines and of its columns.
fn lit(ffmpeg: &Path, file: &Path) -> Vec<(f64, f64)> {
    let shown = Command::new(ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(file)
        .args(["-map", "0:v:0", "-fps_mode", "passthrough"])
        .args(["-vf", "scale=64:64,format=gray", "-f", "rawvideo", "-"])
        .output()
        .unwrap();
    assert!(shown.status.success());
    let share = |lit: usize| lit as f64 / 64.0;
    shown
        .stdout
        .as_chunks::<4096>()
        .0
        .iter()
        .map(|picture| {
            let lines = (0..64).filter(|line| picture[line * 64 + 32] > 120);
            let columns = (0..64).filter(|column| picture[32 * 64 + column] > 120);
            (share(lines.count()), share(columns.count()))
        })
        .collect()
}

/// What goes on a disc of `video` in `out`: whether it is as it is, and the lit part of its pictures.
fn built(
    ffmpeg: &Path,
    video: &Path,
    out: &Path,
    format: Option<BdCodec>,
    trim: ClipTrim,
) -> (bool, Vec<(f64, f64)>) {
    let mut p = Project::default();
    p.settings.standard = VideoStandard::Pal;
    p.settings.kind = DiscKind::Dvd;
    if let Some(codec) = format {
        p.settings.kind = DiscKind::BluRay;
        p.settings.bd_video = BdVideo::Hd1080i50;
        p.settings.bd_codec = codec;
    }
    let v = p.add_asset(video).unwrap();
    let t = p.add_timeline(v, Some("Main".to_string())).unwrap();
    p.settings.first_play = Link::Timeline { id: t, chapter: 0 };
    p.timeline_mut(t).unwrap().video_trims = vec![trim];
    let as_it_is = disccraft_dvd::asset_goes_as_is(&p, v);
    assert_eq!(disccraft_dvd::video_fits_as_is(&p, v), as_it_is);
    let seconds = disccraft_dvd::estimate(&p).unwrap().transcode_seconds;
    assert_eq!(seconds.abs() < 1e-9, as_it_is, "{video:?}: {seconds}");
    let stream = if format.is_some() {
        let _ = disccraft_bd::build_bdmv(&p, out).unwrap();
        out.join("BDMV/STREAM/00001.m2ts")
    } else {
        let _ = disccraft_dvd::build_video_ts(&p, out).unwrap();
        out.join("VIDEO_TS/VTS_01_1.VOB")
    };
    let pictures = lit(ffmpeg, &stream);
    std::fs::remove_dir_all(out).unwrap();
    (as_it_is, pictures)
}

/// Checks that all of `pictures` are lit as `lines` and `columns` (shares) say, but for those next to the change.
fn assert_lit(name: &str, pictures: &[(f64, f64)], (lines, columns): (f64, f64)) {
    for (number, found) in pictures.iter().enumerate() {
        let off = (found.0 - lines).abs().max((found.1 - columns).abs());
        assert!(off < 0.05, "{name}, picture {number}: {found:?}");
    }
}

/// Builds `video`, of two parts of [`PICTURES`], whole and trimmed to its first part. `second`: the lit part of the second
/// one's pictures, the first one's fill the picture.
fn check(ffmpeg: &Path, dir: &TempDir, video: &Path, format: Option<BdCodec>, second: (f64, f64)) {
    let name = video.file_name().unwrap().to_string_lossy().into_owned();
    let others = disccraft_transcode::other_kinds(video);
    let change = PICTURES as f64 / 25.0;
    assert!(
        matches!(others[..], [(from, to)] if (from - change).abs() < 0.05 && to.is_infinite()),
        "{name}: {others:?}"
    );
    let out = dir.join("disc");
    let (as_it_is, pictures) = built(ffmpeg, video, &out, format, ClipTrim::default());
    assert!(!as_it_is, "{name}");
    assert_eq!(pictures.len(), 2 * PICTURES, "{name}");
    assert_lit(&name, &pictures[..PICTURES], (1.0, 1.0));
    assert_lit(&name, &pictures[PICTURES..], second);
    let trim = ClipTrim {
        start: 0,
        end: Some(PICTURES as u32),
    };
    let (as_it_is, pictures) = built(ffmpeg, video, &out, format, trim);
    assert!(as_it_is, "{name}, its first part");
    assert_eq!(pictures.len(), PICTURES, "{name}, its first part");
    assert_lit(&name, &pictures, (1.0, 1.0));
}

#[test]
fn a_dvds_video_that_changes_its_shape_is_converted() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("changing-shapes").unwrap();
    let coding =
        "-c:v mpeg2video -b:v 4M -maxrate 8M -bufsize 1835k -g 12 -bf 2 -sc_threshold 1000000000";
    let of = |kind: (&str, &str)| part(&ffmpeg, &dir, kind, coding).unwrap();
    let (narrow, wide) = (of(("720x576", "4:3")), of(("720x576", "16:9")));
    // 16:9 in 4:3: three quarters of its lines. (Of the name `.mpg` ffmpeg makes an MPEG-1 system stream.)
    for name in ["shapes.ts", "shapes.m2v", "shapes.vob", "shapes.mpg"] {
        let video = joined(&ffmpeg, &dir, &[narrow.clone(), wide.clone()], name);
        check(&ffmpeg, &dir, &video, None, (0.75, 1.0));
    }
    // One of one kind goes on as it is.
    let video = joined(&ffmpeg, &dir, &[narrow.clone(), narrow.clone()], "same.ts");
    assert!(disccraft_transcode::other_kinds(&video).is_empty());
    let (as_it_is, pictures) = built(
        &ffmpeg,
        &video,
        &dir.join("disc"),
        None,
        ClipTrim::default(),
    );
    assert!(as_it_is && pictures.len() == 2 * PICTURES);
    // An HD part after it stopped the build.
    let hd = of(("1280x720", "16:9"));
    let video = joined(&ffmpeg, &dir, &[narrow, hd], "sizes.ts");
    let (as_it_is, pictures) = built(
        &ffmpeg,
        &video,
        &dir.join("disc"),
        None,
        ClipTrim::default(),
    );
    assert!(!as_it_is);
    assert_eq!(pictures.len(), 2 * PICTURES);
}

#[test]
fn a_blu_rays_video_that_changes_its_size_is_converted() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("changing-sizes").unwrap();
    let mpeg2 = "-c:v mpeg2video -profile:v 4 -level:v 4 -b:v 15M -maxrate 25M -bufsize 9M -g 12 -bf 2 -flags +ildct+ilme \
                 -sc_threshold 1000000000";
    let of = |kind: (&str, &str)| part(&ffmpeg, &dir, kind, mpeg2).unwrap();
    let (hd, sd) = (of(("1920x1080", "16:9")), of(("720x576", "4:3")));
    let video = joined(&ffmpeg, &dir, &[hd, sd], "mpeg2.m2ts");
    // 4:3 in 16:9: three quarters of its columns.
    check(&ffmpeg, &dir, &video, Some(BdCodec::Mpeg2), (1.0, 0.75));

    let h264 = "-c:v libx264 -preset veryfast -level 4.1 -crf 24 -flags +ildct+ilme -x264-params \
                tff=1:keyint=12:min-keyint=12:scenecut=0:aud=1:ref=2";
    let of = |kind: (&str, &str)| part(&ffmpeg, &dir, kind, h264);
    let (Some(hd), Some(sd)) = (of(("1920x1080", "16:9")), of(("1440x1080", "4:3"))) else {
        eprintln!("ffmpeg cannot make H.264 (no libx264?); skipping");
        return;
    };
    for name in ["h264.m2ts", "h264.mkv", "h264.mp4"] {
        let video = joined(&ffmpeg, &dir, &[hd.clone(), sd.clone()], name);
        check(&ffmpeg, &dir, &video, Some(BdCodec::H264), (1.0, 0.75));
    }
}
