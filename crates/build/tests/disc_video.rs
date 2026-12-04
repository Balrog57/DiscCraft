//! M6.572: the Project Preview shows the disc's picture. A clip's video as the disc carries it is found in the build's
//! transcode cache once Transcode Now (or a build) has made it, and not before; its picture is the encode's (not the
//! footage's), and DiscCraft reads it as ffmpeg (an outside oracle) does.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_build::{BuildOptions, DiscVideoStart, OutputKind, disc_video, transcode_now};
use disccraft_project::{BdCodec, BdVideo, ClipTrim, DiscKind, Link, Project};
use disccraft_test_support::{ffmpeg, fixtures, temp_path};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Three seconds of a moving picture in H.264 at a size no DVD takes, `rate` frames a second: a DVD build
/// transcodes it.
fn footage(ffmpeg: &Path, name: &str, rate: &str) -> PathBuf {
    let path = fixtures().join(name);
    if path.is_file() {
        return path;
    }
    std::fs::create_dir_all(fixtures()).unwrap();
    let part = temp_path(&path);
    let ok = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size=640x480:rate={rate}"))
        .args(["-t", "3", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-an"])
        .arg(&part)
        .status()
        .unwrap()
        .success();
    assert!(ok, "ffmpeg could not make the footage");
    if std::fs::rename(&part, &path).is_err() {
        let _ = std::fs::remove_file(&part);
    }
    path
}

/// ffmpeg's decode of frame `number` of `file` as 720 x 480 RGB24.
fn ffmpeg_frame(ffmpeg: &Path, file: &Path, number: u32) -> Vec<u8> {
    let output = Command::new(ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(file)
        .args(["-vf", &format!("select=eq(n\\,{number})"), "-frames:v", "1"])
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "ffmpeg could not decode {}",
        file.display()
    );
    output.stdout
}

fn psnr(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let mse = a
        .iter()
        .zip(b)
        .map(|(x, y)| (f64::from(*x) - f64::from(*y)).powi(2))
        .sum::<f64>()
        / a.len() as f64;
    if mse == 0.0 {
        f64::INFINITY
    } else {
        10.0 * (255.0 * 255.0 / mse).log10()
    }
}

/// An NTSC DVD project of one timeline of `footage` (copied into `dir`), and its build options.
fn dvd_project(
    dir: &Path,
    footage: &Path,
) -> (
    Project,
    disccraft_project::TimelineId,
    BuildOptions,
    PathBuf,
) {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).unwrap();
    let source = dir.join("footage.mp4");
    std::fs::copy(footage, &source).unwrap();

    let mut project = Project::default();
    let asset = project.add_asset(&source).unwrap();
    let timeline = project
        .add_timeline(asset, Some("Main".to_owned()))
        .unwrap();
    project.settings.first_play = Link::Timeline {
        id: timeline,
        chapter: 0,
    };
    let options = BuildOptions {
        output: OutputKind::Folder,
        path: dir.join("disc"),
        cache: None,
        audio_language: None,
        project_cache: None,
    };
    (project, timeline, options, source)
}

#[test]
fn a_clips_disc_video_is_the_encode_once_it_is_made() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = std::env::temp_dir().join(format!("disccraft-disc-video-{}", std::process::id()));
    let footage = footage(&ffmpeg, "disc_video_source.mp4", "30000/1001");
    let (project, timeline, options, source) = dvd_project(&dir, &footage);
    let cache = disccraft_build::cache_dir(&options);

    // Not encoded yet: the preview plays the footage.
    assert_eq!(disc_video(&project, &cache, timeline, 0), None);
    transcode_now(&project, &options, None, &mut |_, _| {}).unwrap();
    let (encoded, start) = disc_video(&project, &cache, timeline, 0).expect("the clip's encode");
    assert_eq!(start, DiscVideoStart::File);
    assert_eq!(encoded.extension().and_then(|e| e.to_str()), Some("m2v"));
    assert!(encoded.starts_with(&cache), "{}", encoded.display());
    // A clip that is not there has none.
    assert_eq!(disc_video(&project, &cache, timeline, 1), None);

    // Frame 45 (1.5 s at 29.97): the encode's picture as DiscCraft reads it is ffmpeg's decode of the encode, and
    // not the footage's.
    let seconds = 45.5 * 1001.0 / 30000.0;
    let (width, height, ours) = disccraft_transcode::frame_at(&encoded, seconds).unwrap();
    assert_eq!((width, height), (720, 480));
    let theirs = ffmpeg_frame(&ffmpeg, &encoded, 45);
    let same = psnr(&ours, &theirs);
    assert!(same >= 40.0, "the encode as read: {same:.1} dB");
    let (_, _, footage) = disccraft_transcode::frame_at(&source, seconds).unwrap();
    let apart = psnr(&ours, &footage);
    assert!(
        apart < same,
        "the encode {same:.1} dB, the footage {apart:.1} dB"
    );
    eprintln!("encode vs ffmpeg {same:.1} dB, encode vs footage {apart:.1} dB");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Footage at another rate than the disc's: 23.976 goes on an NTSC DVD as 3:2 pulldown (flags in the stream) and
/// 25 is converted to 29.97. The encode, read at a time of the clip's file, shows that moment of it (the preview
/// plays the encode from the file's times): of the footage's frames around it, the one that looks most like the
/// encode's is the frame at that time or the one before (a repeated field or frame holds the earlier one a little
/// longer).
#[test]
fn the_encode_shows_the_same_moment_at_the_same_time() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    for (name, rate, fps) in [
        (
            "disc_video_source_23976.mp4",
            "24000/1001",
            24000.0 / 1001.0,
        ),
        ("disc_video_source_25.mp4", "25", 25.0),
    ] {
        let dir = std::env::temp_dir().join(format!(
            "disccraft-disc-video-{}-{}",
            std::process::id(),
            rate.replace('/', "-")
        ));
        let footage = footage(&ffmpeg, name, rate);
        let (project, timeline, options, source) = dvd_project(&dir, &footage);
        let cache = disccraft_build::cache_dir(&options);
        transcode_now(&project, &options, None, &mut |_, _| {}).unwrap();
        let (encoded, start) =
            disc_video(&project, &cache, timeline, 0).expect("the clip's encode");
        assert_eq!(start, DiscVideoStart::File);
        let footage_frame = |number: i32| {
            disccraft_transcode::frame_at(&source, (f64::from(number) + 0.5) / fps)
                .unwrap()
                .2
        };
        for seconds in [0.5_f64, 1.4, 2.6] {
            let (_, _, ours) = disccraft_transcode::frame_at(&encoded, seconds).unwrap();
            let expected = (seconds * fps).floor() as i32;
            let (best, score) = (expected - 6..=expected + 6)
                .map(|number| (number, psnr(&ours, &footage_frame(number))))
                .fold(
                    (0, f64::MIN),
                    |most, next| if next.1 > most.1 { next } else { most },
                );
            eprintln!("{rate} at {seconds} s: frame {expected}, looks like {best} ({score:.1} dB)");
            assert!(
                (expected - 1..=expected).contains(&best) && score >= 25.0,
                "{rate} at {seconds} s: frame {expected}, looks like {best} ({score:.1} dB)"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// ffmpeg's decode of frame `number` of the bare stream `file` (`h264` or `mpegvideo`), as RGB24 at its own size
/// (BT.709, video range).
fn ffmpeg_hd_frame(ffmpeg: &Path, file: &Path, format: &str, number: u32) -> Vec<u8> {
    let output = Command::new(ffmpeg)
        .args(["-v", "error", "-f", format, "-i"])
        .arg(file)
        .args([
            "-vf",
            &format!("select=eq(n\\,{number}),scale=in_color_matrix=bt709:in_range=tv"),
            "-frames:v",
            "1",
        ])
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "ffmpeg could not decode {}",
        file.display()
    );
    output.stdout
}

/// M6.573: an HD Blu-ray clip's encode (a bare stream of the clip's stretch, from its in point, with the build's index
/// beside it) is read as a video file: at its own size, each time showing the picture ffmpeg (an outside oracle)
/// decodes as that frame. H.264 at 720p and at 1080i (fields), and MPEG-2 at 1080i (the disc's codec for it unless
/// H.264 is chosen).
#[test]
fn an_hd_clips_encode_is_read_from_its_in_point() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    // The footage is 29.97 frames a second, so 720p at 59.94 shows each of its frames twice: the frame `apart` after
    // is the next one that differs.
    for (video, codec, format, size, fps, apart) in [
        (
            BdVideo::Hd720p59,
            BdCodec::Auto,
            "h264",
            (1280, 720),
            60000.0 / 1001.0,
            2,
        ),
        (
            BdVideo::Hd1080i59,
            BdCodec::H264,
            "h264",
            (1920, 1080),
            30000.0 / 1001.0,
            1,
        ),
        (
            BdVideo::Hd1080i59,
            BdCodec::Auto,
            "mpegvideo",
            (1920, 1080),
            30000.0 / 1001.0,
            1,
        ),
    ] {
        let dir = std::env::temp_dir().join(format!(
            "disccraft-disc-video-hd-{}-{}-{format}",
            std::process::id(),
            size.1
        ));
        let footage = footage(&ffmpeg, "disc_video_source.mp4", "30000/1001");
        let (mut project, timeline, options, _) = dvd_project(&dir, &footage);
        project.settings.kind = DiscKind::BluRay;
        project.settings.bd_video = video;
        project.settings.bd_codec = codec;
        // The clip from a second into its file.
        project.timeline_mut(timeline).unwrap().video_trims = vec![ClipTrim {
            start: 30,
            end: None,
        }];
        let cache = disccraft_build::cache_dir(&options);
        assert_eq!(disc_video(&project, &cache, timeline, 0), None);
        transcode_now(&project, &options, None, &mut |_, _| {}).unwrap();
        let (es, start) = disc_video(&project, &cache, timeline, 0).expect("the clip's encode");
        assert_eq!(start, DiscVideoStart::InPoint);

        // Two seconds of the clip: frames 0 and on, in order and back again, as the preview asks while it plays and
        // when it starts somewhere else.
        // One reader, as the preview's player keeps one; at the disc's size, as the player asks for it.
        let reader = disccraft_transcode::FrameReader::open(&es).unwrap();
        let frames = (2.0 * fps) as u32 - 2;
        for number in [0, 1, 2, frames / 2, frames / 2 + 1, frames, 3] {
            let seconds = (f64::from(number) + 0.5) / fps;
            let (_, _, ours) = reader.frame_sized(seconds, size.0, size.1).unwrap();
            assert_eq!(ours.len(), (size.0 * size.1 * 3) as usize);
            let theirs = ffmpeg_hd_frame(&ffmpeg, &es, format, number);
            let same = psnr(&ours, &theirs);
            // The next picture looks less alike: the time picks the frame.
            let next = psnr(
                &ours,
                &ffmpeg_hd_frame(&ffmpeg, &es, format, number + apart),
            );
            eprintln!("{video:?} {format} frame {number}: {same:.1} dB, the next {next:.1} dB");
            assert!(
                same >= 35.0 && same > next,
                "{video:?} {format} frame {number}: {same:.1} dB, the next {next:.1} dB"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
