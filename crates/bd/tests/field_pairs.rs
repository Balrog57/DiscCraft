//! M6.772 (GitHub #68): 1080i H.264 whose frames are coded as two field pictures, as camcorders' AVCHD, Encore's and
//! DiscCraft's own (M12.62) 1080i Blu-rays have it, is read in frames: at its own length and speed, each frame's
//! picture at its time, and goes on a 1080i disc as it is. Both ways a transport stream holds the fields are tried:
//! the two of a frame in one PES packet (a Blu-ray's clip) and each in one of its own (ffmpeg's muxer, copying it).
//! M6.778: so are copies of it in MP4 and Matroska files, each field in a sample of its own. Needs ffmpeg; skipped
//! without.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_bd::build_bdmv;
use disccraft_project::{
    BdCodec, BdVideo, BlurayTranscode, DiscKind, Link, Project, TranscodeMode,
};
use disccraft_test_support::{TempDir, ffmpeg};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The frames of the source.
const FRAMES: usize = 45;
/// Seconds a frame.
const FRAME: f64 = 1001.0 / 30_000.0;

/// 1.5 seconds of 1080i: a picture that moves across 59.94 times a second, its fields taken one after the other (so
/// every frame's fields are apart), as MPEG-2 in a transport stream with AC-3.
fn source(ffmpeg: &Path, dir: &TempDir) -> PathBuf {
    let video = dir.join("source.ts");
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=1920x1080:rate=60000/1001,scroll=horizontal=0.01,tinterlace=mode=interleave_top,format=yuv420p")
        .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"])
        .args(["-t", "1.5", "-c:v", "mpeg2video", "-b:v", "35M", "-maxrate", "38M"])
        .args(["-bufsize", "9M", "-g", "15", "-bf", "2", "-flags", "+ildct+ilme"])
        .args(["-aspect", "16:9", "-c:a", "ac3", "-b:a", "192k", "-f", "mpegts"])
        .arg(&video)
        .status();
    assert!(made.is_ok_and(|status| status.success()));
    video
}

/// A 1080i 59.94 disc of `video` alone, as it is, or (`encoded`) made H.264 anew.
fn disc(video: &Path, encoded: bool) -> Project {
    let mut p = Project::default();
    p.settings.kind = DiscKind::BluRay;
    p.settings.bd_video = BdVideo::Hd1080i59;
    let v = p.add_asset(video).unwrap();
    if encoded {
        let asset = p.assets.get_mut(&v).unwrap();
        asset.bluray_codec = Some(BdCodec::H264);
        asset.bluray_transcode = Some(BlurayTranscode {
            kbps: 20_000,
            max_kbps: 30_000,
            preset: String::new(),
            quality: 5,
            mode: TranscodeMode::Vbr,
        });
    }
    let t = p.add_timeline(v, Some("Main".to_string())).unwrap();
    p.settings.first_play = Link::Timeline { id: t, chapter: 0 };
    p
}

/// The encodes a build left in its cache.
fn encodes(out: &Path) -> Vec<String> {
    std::fs::read_dir(out.join("disccraft-cache"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("hd-"))
        .collect()
}

/// The MD5 of each decoded picture of `file`'s video.
fn frame_md5s(ffmpeg: &Path, file: &Path) -> Vec<String> {
    let output = Command::new(ffmpeg)
        .args(["-v", "error", "-err_detect", "explode", "-i"])
        .arg(file)
        .args(["-map", "0:v:0", "-fps_mode", "passthrough"])
        .args(["-f", "framemd5", "-"])
        .output()
        .unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{file:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.rsplit(',').next().map(|hash| hash.trim().to_string()))
        .collect()
}

/// The frames of the stream of `file` that has some coded as two fields.
fn field_coded(file: &Path) -> Vec<disccraft_transcode::CodedFrame> {
    let (reader, index) = disccraft_transcode::ts_index::open(file).unwrap();
    (0..index.streams.len())
        .map(|stream| disccraft_transcode::coded_frames(&reader, &index, stream))
        .find(|frames| frames.iter().any(|frame| frame.units == 2))
        .unwrap()
}

/// The mean difference of two pictures' samples.
fn difference(one: &[u8], other: &[u8]) -> f64 {
    assert_eq!(one.len(), other.len());
    let sum: u64 = one
        .iter()
        .zip(other)
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    sum as f64 / one.len() as f64
}

/// `video` (whose pictures are coded as fields) is read as the source's frames at their times, and goes on a disc as
/// it is.
fn check(ffmpeg: &Path, dir: &TempDir, video: &Path, source: &Path) {
    let name = video.file_name().unwrap().to_string_lossy().into_owned();
    let probe = disccraft_transcode::probe_video(video).unwrap();
    assert!((probe.fps - 1.0 / FRAME).abs() < 1e-6, "{name}: {probe:?}");
    assert!(
        (probe.seconds - FRAMES as f64 * FRAME).abs() < 0.01,
        "{name}: {probe:?}"
    );
    assert!(disccraft_transcode::codes_fields_apart(video), "{name}");
    for frame in [0, 7, 20, 33, 44] {
        let at = |path: &Path, frame: usize| {
            disccraft_transcode::frame_at(path, (frame as f64 + 0.4) * FRAME)
                .unwrap()
                .2
        };
        let picture = at(video, frame);
        let own = difference(&picture, &at(source, frame));
        let next = difference(&picture, &at(source, (frame + 1) % FRAMES));
        assert!(
            own * 4.0 < next,
            "{name}: frame {frame}: {own:.2} from its own, {next:.2} from the next"
        );
    }

    let format = disccraft_dvd::BdVideoFormat::of_video(BdVideo::Hd1080i59).unwrap();
    assert!(disccraft_dvd::h264_fits_bd(video, format), "{name}");
    let out = dir.join(format!("{name}-disc"));
    let _ = build_bdmv(&disc(video, false), &out).unwrap();
    assert!(encodes(&out).is_empty(), "{name}: {:?}", encodes(&out));
    let clip = out.join("BDMV/STREAM/00001.m2ts");
    let made = frame_md5s(ffmpeg, &clip);
    assert_eq!(made.len(), FRAMES, "{name}");
    assert_eq!(made, frame_md5s(ffmpeg, video), "{name}");
    // Both fields of a frame in one packet, as the disc had them before.
    let frames = field_coded(&clip);
    assert_eq!(frames.len(), FRAMES, "{name}");
    assert!(frames.iter().all(|frame| frame.pts.is_some()), "{name}");
}

/// Builds a disc of `video`, a part of the recording with the pictures `whole` that cannot be shown from its start on,
/// and gives how many of them it ends with; those before are the first of them.
fn as_it_is(ffmpeg: &Path, dir: &TempDir, video: &Path, whole: &[String]) -> usize {
    let name = video.file_name().unwrap().to_string_lossy().into_owned();
    let format = disccraft_dvd::BdVideoFormat::of_video(BdVideo::Hd1080i59).unwrap();
    assert_eq!(disccraft_dvd::bd_mismatch(video, format), None, "{name}");
    let out = dir.join(format!("{name}-disc"));
    let _ = build_bdmv(&disc(video, false), &out).unwrap();
    assert!(encodes(&out).is_empty(), "{name}: {:?}", encodes(&out));
    let made = frame_md5s(ffmpeg, &out.join("BDMV/STREAM/00001.m2ts"));
    let length = disccraft_transcode::probe_video(video).unwrap().seconds;
    // (A file's sound need not start with a frame.)
    let frames = made.len() as f64;
    assert!((frames - length / FRAME).abs() < 1.0, "{name}: {frames}");
    let own = made
        .iter()
        .rev()
        .zip(whole.iter().rev())
        .take_while(|(made, whole)| made == whole)
        .count();
    let first = made.len() - own;
    assert!(first > 0, "{name}");
    for picture in made.iter().take(first) {
        assert_eq!(Some(picture), made.get(first), "{name}: {first} held");
    }
    own
}

#[test]
fn h264_coded_as_fields_is_read_in_frames_and_goes_on_the_disc_as_it_is() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("bd-field-pairs").unwrap();
    let source = source(&ffmpeg, &dir);
    // DiscCraft's own encoder codes the frames of moving interlaced video as fields.
    let first = dir.join("first");
    let _ = build_bdmv(&disc(&source, true), &first).unwrap();
    assert!(!encodes(&first).is_empty());
    let pairs = dir.join("pairs.m2ts");
    std::fs::copy(first.join("BDMV/STREAM/00001.m2ts"), &pairs).unwrap();
    let frames = field_coded(&pairs);
    let coded_apart = frames.iter().filter(|frame| frame.units == 2).count();
    assert_eq!(frames.len(), FRAMES);
    assert!(coded_apart > FRAMES / 2, "{coded_apart}");
    check(&ffmpeg, &dir, &pairs, &source);

    let apart = dir.join("apart.ts");
    let copied = Command::new(&ffmpeg)
        .args(["-v", "error", "-y", "-i"])
        .arg(&pairs)
        .args([
            "-map", "0:v:0", "-map", "0:a:0", "-c", "copy", "-f", "mpegts",
        ])
        .arg(&apart)
        .status();
    assert!(copied.is_ok_and(|status| status.success()));
    check(&ffmpeg, &dir, &apart, &source);

    // ffmpeg gives the second fields, which have no time in the transport stream, the time they are decoded at in an
    // MP4 and refuses to write them in a Matroska file: there they get one half a frame after the first.
    for (name, times) in [
        ("apart.mp4", None),
        (
            "apart.mkv",
            Some("setts=pts='if(eq(PTS,NOPTS),PREV_OUTPTS+1501,PTS)'"),
        ),
    ] {
        let copy = dir.join(name);
        let mut command = Command::new(&ffmpeg);
        command
            .args(["-v", "error", "-y", "-i"])
            .arg(&apart)
            .args(["-map", "0:v:0", "-map", "0:a:0", "-c", "copy"]);
        if let Some(times) = times {
            command.args(["-bsf:v", times]);
        }
        let copied = command.arg(&copy).status();
        assert!(copied.is_ok_and(|status| status.success()), "{name}");
        check(&ffmpeg, &dir, &copy, &source);
    }

    // M6.781: cut before its second group of pictures, it goes on the disc with the first picture of that one held.
    let whole = frame_md5s(&ffmpeg, &pairs);
    let bytes = std::fs::read(&pairs).unwrap();
    let cut = dir.join("cut.m2ts");
    std::fs::write(&cut, bytes.get(bytes.len() / 192 / 5 * 192..).unwrap()).unwrap();
    let own = as_it_is(&ffmpeg, &dir, &cut, &whole);
    assert!((10..FRAMES).contains(&own), "{own}");

    // Pictures that start a second after the sound keep that distance (the first one is held until then), and ones
    // cut off by the file's edit stay off.
    let later = |name: &str, seconds: f64, args: &[&str]| {
        let copy = dir.join(name);
        let copied = Command::new(&ffmpeg)
            .args(["-v", "error", "-y"])
            .args(args)
            .arg("-i")
            .arg(dir.join("apart.mp4"))
            .arg("-i")
            .arg(dir.join("apart.mp4"))
            .args(["-map", "0:v:0", "-map", "1:a:0", "-c", "copy"])
            .arg(&copy)
            .status();
        assert!(copied.is_ok_and(|status| status.success()), "{name}");
        let probe = disccraft_transcode::probe_video(&copy).unwrap();
        assert!((probe.fps - 1.0 / FRAME).abs() < 1e-6, "{name}: {probe:?}");
        if seconds > 0.0 {
            // M6.781: on a disc too.
            assert_eq!(as_it_is(&ffmpeg, &dir, &copy, &whole), FRAMES, "{name}");
        } else {
            // M6.788: those before the next group of pictures are encoded, the others go on the disc as they are.
            let format = disccraft_dvd::BdVideoFormat::of_video(BdVideo::Hd1080i59).unwrap();
            assert_eq!(disccraft_dvd::bd_mismatch(&copy, format), None, "{name}");
            let out = dir.join(format!("{name}-disc"));
            let _ = build_bdmv(&disc(&copy, false), &out).unwrap();
            assert!(!encodes(&out).is_empty(), "{name}");
            let made = frame_md5s(&ffmpeg, &out.join("BDMV/STREAM/00001.m2ts"));
            assert_eq!(made.len(), FRAMES - 10, "{name}");
            let own = made
                .iter()
                .rev()
                .zip(whole.iter().rev())
                .take_while(|(made, whole)| made == whole)
                .count();
            assert!((FRAMES / 2..FRAMES - 10).contains(&own), "{name}: {own}");
        }
        let at = |path: &Path, time: f64| disccraft_transcode::frame_at(path, time).unwrap().2;
        for frame in [12, 20, 33, 44] {
            let time = (f64::from(frame) + 0.4) * FRAME;
            let picture = at(&copy, time + seconds);
            let own = difference(&picture, &at(&source, time));
            let next = difference(&picture, &at(&source, time - FRAME));
            assert!(
                own * 4.0 < next,
                "{name}: frame {frame}: {own:.2} from its own, {next:.2} from the one before"
            );
        }
    };
    later("late.mp4", 1.0, &["-itsoffset", "1"]);
    later("late.mkv", 1.0, &["-itsoffset", "1"]);
    later("cut.mp4", -10.0 * FRAME, &["-ss", "0.333667"]);
}
