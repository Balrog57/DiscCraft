//! M6.666: a Matroska file is as long as its picture. The segment's Duration covers every track, and the media
//! reader took it as the file's length, so a file whose sound runs on after its picture (or whose header says more)
//! made its clip that much longer: a tester's two clips joined came out about five seconds longer, the last picture
//! held to the end. An MP4 or a transport stream already gave its picture's length. M6.859: the same for AVI and Ogg
//! files, which the media reader takes to be as long as the longest of their streams.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::path::Path;
use std::process::Command;

use disccraft_test_support::{TempDir, ffmpeg};

/// Six seconds of 29.97 video (180 frames: 6.006 s).
const PICTURE: f64 = 180.0 * 1001.0 / 30000.0;

/// Makes `out` with ffmpeg: six seconds of video coded with `video`, and `sound` seconds of sound coded with `audio`.
fn make(ffmpeg: &Path, out: &Path, video: &[&str], sound: u32, audio: &[&str]) {
    let status = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=320x180:rate=30000/1001:duration=6")
        .args(["-f", "lavfi", "-i"])
        .arg(format!(
            "sine=frequency=440:sample_rate=48000:duration={sound}"
        ))
        .args(video)
        .args(audio)
        .arg(out)
        .status()
        .expect("ffmpeg runs");
    assert!(status.success(), "ffmpeg made {}", out.display());
}

/// The file's length as DiscCraft takes it, in seconds.
fn seconds(path: &Path) -> f64 {
    disccraft_transcode::probe_video(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .seconds
}

/// Adds `seconds` to the Duration in a Matroska file's segment info (an 8-byte or 4-byte float of timestamp units,
/// here milliseconds), as a file cut short by an editor that left the header as it was.
fn lengthen_header(path: &Path, seconds: f64) {
    let mut bytes = std::fs::read(path).unwrap();
    let at = bytes
        .windows(2)
        .position(|pair| pair == [0x44, 0x89])
        .expect("a Duration element");
    match bytes[at + 2] {
        0x88 => {
            let mut value = [0u8; 8];
            value.copy_from_slice(&bytes[at + 3..at + 11]);
            let longer = f64::from_be_bytes(value) + seconds * 1000.0;
            bytes[at + 3..at + 11].copy_from_slice(&longer.to_be_bytes());
        }
        0x84 => {
            let mut value = [0u8; 4];
            value.copy_from_slice(&bytes[at + 3..at + 7]);
            let longer = f32::from_be_bytes(value) + (seconds * 1000.0) as f32;
            bytes[at + 3..at + 7].copy_from_slice(&longer.to_be_bytes());
        }
        size => panic!("a Duration of size byte {size:#x}"),
    }
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn a_matroska_file_is_as_long_as_its_picture() {
    let Some(ffmpeg) = ffmpeg() else {
        println!("skipped: ffmpeg not found");
        return;
    };
    let dir = TempDir::new("picture-length").unwrap();
    let h264 = ["-c:v", "libx264", "-pix_fmt", "yuv420p", "-g", "30"];
    let mpeg2 = ["-c:v", "mpeg2video", "-q:v", "4", "-g", "15"];
    let ffv1 = ["-c:v", "ffv1"];
    let aac = ["-c:a", "aac"];
    let ac3 = ["-c:a", "ac3"];
    let pcm = ["-c:a", "pcm_s16le"];
    // Sound five seconds longer than the picture: H.264 (read from the header, M12.16), MPEG-2 (the media reader)
    // and FFV1 (DiscCraft's own decoder, M6.562).
    for (name, video, audio) in [
        ("h264.mkv", &h264[..], &aac[..]),
        ("mpeg2.mkv", &mpeg2[..], &ac3[..]),
        ("ffv1.mkv", &ffv1[..], &pcm[..]),
    ] {
        let path = dir.join(name);
        make(&ffmpeg, &path, video, 11, audio);
        let length = seconds(&path);
        assert!(
            (length - PICTURE).abs() < 0.02,
            "{name}: {length} s, the picture is {PICTURE} s (the sound 11 s)"
        );
    }
    // The same in an MP4 and a transport stream, which already gave the picture's length.
    for (name, extra) in [("h264.mp4", &[][..]), ("h264.mts", &["-f", "mpegts"][..])] {
        let path = dir.join(name);
        let mut video = h264.to_vec();
        video.extend_from_slice(extra);
        make(&ffmpeg, &path, &video, 11, &ac3);
        let length = seconds(&path);
        assert!((length - PICTURE).abs() < 0.02, "{name}: {length} s");
    }
    // A header that says five seconds more than its picture and sound.
    let path = dir.join("header.mkv");
    make(&ffmpeg, &path, &h264, 6, &aac);
    lengthen_header(&path, 5.0);
    let length = seconds(&path);
    assert!((length - PICTURE).abs() < 0.02, "header.mkv: {length} s");
    // Picture and sound of one length stay as they were.
    let path = dir.join("even.mkv");
    make(&ffmpeg, &path, &h264, 6, &aac);
    let length = seconds(&path);
    assert!((length - PICTURE).abs() < 0.03, "even.mkv: {length} s");
    // Times that do not start at 0 (a camera's second file, a recording cut out of a longer one): the segment's
    // Duration counts from 0, the picture starts six seconds (or an hour) in. H.264 (the header) and MPEG-2 (the
    // media reader), with sound as long as the picture and with sound five seconds longer.
    for (name, video, audio, sound, offset) in [
        ("late.mkv", &h264[..], &aac[..], 6, "6"),
        ("late_hour.mkv", &h264[..], &aac[..], 6, "3600"),
        ("late_long_sound.mkv", &h264[..], &aac[..], 11, "6"),
        ("late_mpeg2.mkv", &mpeg2[..], &ac3[..], 11, "6"),
    ] {
        let path = dir.join(name);
        let mut late = video.to_vec();
        late.extend_from_slice(&["-output_ts_offset", offset]);
        make(&ffmpeg, &path, &late, sound, audio);
        let length = seconds(&path);
        assert!(
            (length - PICTURE).abs() < 0.03,
            "{name}: {length} s, the picture is {PICTURE} s"
        );
    }
    // A picture that starts two seconds after the sound plays from the file's start, its first frame shown until
    // then, so it ends at eight seconds: the media reader plays a file from its first block of any track. H.264 (the
    // header), MPEG-2 (the media reader) and FFV1 (DiscCraft's own decoder).
    for (name, video, audio) in [
        ("late_picture.mkv", &h264[..], &aac[..]),
        ("late_picture_mpeg2.mkv", &mpeg2[..], &ac3[..]),
        ("late_picture_ffv1.mkv", &ffv1[..], &pcm[..]),
    ] {
        let path = dir.join(name);
        make_late_picture(&ffmpeg, &path, video, audio);
        let length = seconds(&path);
        assert!(
            (length - (2.002 + PICTURE)).abs() < 0.03,
            "{name}: {length} s, the picture plays to {} s",
            2.002 + PICTURE
        );
    }
}

/// Makes `out` with ffmpeg: eight seconds of sound, and six seconds of video coded with `video` starting two seconds
/// in.
fn make_late_picture(ffmpeg: &Path, out: &Path, video: &[&str], audio: &[&str]) {
    let status = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-itsoffset", "2", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=320x180:rate=30000/1001:duration=6")
        .args(["-f", "lavfi", "-i"])
        .arg("sine=frequency=440:sample_rate=48000:duration=8")
        .args(video)
        .args(audio)
        .arg(out)
        .status()
        .expect("ffmpeg runs");
    assert!(status.success(), "ffmpeg made {}", out.display());
}

/// The picture DiscCraft shows at `seconds` into `path`, as RGB.
fn picture_at(path: &Path, seconds: f64) -> Vec<u8> {
    let reader = disccraft_transcode::FrameReader::open(path).unwrap();
    reader.frame_sized(seconds, 320, 180).unwrap().2
}

/// How much two pictures differ: the mean absolute difference of their samples.
fn difference(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .map(|(x, y)| f64::from(x.abs_diff(*y)))
        .sum::<f64>()
        / a.len() as f64
}

/// DiscCraft's own decoders play a Matroska file from its first block too: an FFV1 file whose times start six
/// seconds in moves from its first second on (it showed its first picture until the sixth), and one whose picture
/// starts two seconds after its sound holds its first picture until then and moves after.
#[test]
fn own_decoded_matroska_plays_from_its_first_block() {
    let Some(ffmpeg) = ffmpeg() else {
        println!("skipped: ffmpeg not found");
        return;
    };
    let dir = TempDir::new("picture-length-own").unwrap();
    let late = dir.join("late.mkv");
    make(
        &ffmpeg,
        &late,
        &["-c:v", "ffv1", "-output_ts_offset", "6"],
        6,
        &["-c:a", "pcm_s16le"],
    );
    let first = picture_at(&late, 0.0);
    assert!(
        difference(&first, &picture_at(&late, 3.0)) > 1.0,
        "the picture three seconds in is not the first"
    );
    let held = dir.join("late_picture.mkv");
    make_late_picture(&ffmpeg, &held, &["-c:v", "ffv1"], &["-c:a", "pcm_s16le"]);
    let first = picture_at(&held, 0.0);
    assert!(
        difference(&first, &picture_at(&held, 1.0)) < 0.5,
        "the first picture is held until the picture starts"
    );
    assert!(
        difference(&first, &picture_at(&held, 5.0)) > 1.0,
        "the picture moves after it starts"
    );
}

/// Sound longer than the picture is not a longer clip either when the file is converted: the DVD's video has the
/// picture's frames, not a held last frame for the sound's five seconds more.
#[test]
fn a_matroska_file_converts_to_its_pictures_frames() {
    let Some(ffmpeg) = ffmpeg() else {
        println!("skipped: ffmpeg not found");
        return;
    };
    let dir = TempDir::new("picture-length-transcode").unwrap();
    let input = dir.join("long_sound.mkv");
    make(
        &ffmpeg,
        &input,
        &["-c:v", "mpeg2video", "-q:v", "4", "-g", "15"],
        11,
        &["-c:a", "ac3"],
    );
    let options = disccraft_transcode::TranscodeOptions {
        standard: disccraft_transcode::Standard::Ntsc,
        ..Default::default()
    };
    let out = disccraft_transcode::transcode(
        &input,
        &dir.join("video.m2v"),
        &dir.join("audio.wav"),
        &options,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(out.frames, 180, "the picture's 180 frames at 29.97");
}

/// M6.859: AVI and Ogg files are as long as their picture too: their sound, and the conversion of both.
#[test]
fn an_avi_and_an_ogg_file_are_as_long_as_their_picture() {
    let Some(ffmpeg) = ffmpeg() else {
        println!("skipped: ffmpeg not found");
        return;
    };
    let dir = TempDir::new("picture-length-avi").unwrap();
    let mjpeg = ["-c:v", "mjpeg", "-pix_fmt", "yuvj420p", "-q:v", "4"];
    let h264 = ["-c:v", "libx264", "-pix_fmt", "yuv420p", "-g", "30"];
    let ffv1 = ["-c:v", "ffv1"];
    let dv = [
        "-c:v", "dvvideo", "-s", "720x480", "-pix_fmt", "yuv411p", "-ar", "48000", "-ac", "2",
    ];
    let theora = ["-c:v", "libtheora", "-q:v", "6"];
    let pcm = ["-c:a", "pcm_s16le"];
    let ac3 = ["-c:a", "ac3"];
    let vorbis = ["-c:a", "libvorbis"];
    // The media reader's own (MJPEG, H.264), those DiscCraft decodes (FFV1, Theora) and DV, which was right; sound
    // longer and shorter than the picture.
    for (name, video, audio, sound, right) in [
        ("long.avi", &mjpeg[..], &pcm[..], 11, false),
        ("h264.avi", &h264[..], &ac3[..], 11, false),
        ("ffv1.avi", &ffv1[..], &pcm[..], 11, false),
        ("long.ogv", &theora[..], &vorbis[..], 11, false),
        ("dv.avi", &dv[..], &pcm[..], 11, true),
        ("short.avi", &mjpeg[..], &pcm[..], 3, true),
        ("short.ogv", &theora[..], &vorbis[..], 3, true),
    ] {
        let path = dir.join(name);
        make(&ffmpeg, &path, video, sound, audio);
        let sound = disccraft_transcode::probe_audio_seconds(&path).unwrap();
        for length in [seconds(&path), sound] {
            assert!(
                (length - PICTURE).abs() < 0.001,
                "{name}: {length} s, the picture is {PICTURE} s"
            );
        }
        // What was made of the others is made again.
        let before = disccraft_transcode::seconds_with_the_sound_after(&path);
        assert_eq!(before.is_none(), right, "{name}: {before:?}");
        assert!(before.is_none_or(|before| (before - 11.0).abs() < 0.1));
    }
    let options = disccraft_transcode::TranscodeOptions {
        standard: disccraft_transcode::Standard::Ntsc,
        ..Default::default()
    };
    let wav = dir.join("audio.wav");
    let out = disccraft_transcode::transcode(
        &dir.join("long.avi"),
        &dir.join("video.m2v"),
        &wav,
        &options,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(out.frames, 180, "the picture's 180 frames at 29.97");
    let length = disccraft_transcode::probe_audio_seconds(&wav).unwrap();
    assert!((length - PICTURE).abs() < 0.02, "{length} s of sound");
}
