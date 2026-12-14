//! M6.781 (GitHub #68): H.264 recordings that start in the middle of a group of pictures (a tuner's recording, a file
//! split by its size) go on a Blu-ray as they are. Their first whole picture is shown until its time comes, and every
//! picture from there on is the uncut recording's, decoded without an error. So are copies of them in Matroska and MP4
//! files, whose pictures start later than their sound. M6.782: a clip of any of them that starts on one of their I
//! pictures plays the recording's own pictures from there on. M6.783: one that stops in the middle of a picture ends
//! with the last one before which none is missing, and so does each of several that are joined end to end. Needs ffmpeg
//! with libx264; skipped without.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_bd::build_bdmv;
use disccraft_project::{BdVideo, ClipTrim, DiscKind, Link, Project};
use disccraft_test_support::{TempDir, ffmpeg};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The pictures of an uncut recording.
const PICTURES: usize = 72;

/// How a recording is coded: its name, the disc's format and rate, the encoder's parameters.
struct Coding {
    name: &'static str,
    video: BdVideo,
    rate: &'static str,
    fps: f64,
    params: &'static str,
    interlaced: bool,
}

const CODINGS: [Coding; 2] = [
    // As broadcasts are: groups of half a second that start with an I picture, no IDR one, and B pictures shown before it,
    // of which others refer to one.
    Coding {
        name: "open",
        video: BdVideo::Hd1080p24,
        rate: "24",
        fps: 24.0,
        params: "open-gop=1:keyint=12:min-keyint=12:bframes=3:b-adapt=0:b-pyramid=normal:ref=4",
        interlaced: false,
    },
    // Interlaced, in macroblock pairs that are of a frame or of fields, with the other kind of entropy coding.
    Coding {
        name: "interlaced",
        video: BdVideo::Hd1080i50,
        rate: "25",
        fps: 25.0,
        params: "tff=1:open-gop=1:keyint=15:min-keyint=15:bframes=2:b-adapt=0:ref=3:cabac=0",
        interlaced: true,
    },
];

/// A recording coded as `coding` says, with AC-3; `None` when ffmpeg cannot make it.
fn recording(ffmpeg: &Path, dir: &TempDir, coding: &Coding) -> Option<PathBuf> {
    let video = dir.join(format!("{}.ts", coding.name));
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size=1920x1080:rate={}", coding.rate))
        .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"])
        .args(["-t", &(PICTURES as f64 / coding.fps).to_string()])
        .args([
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-profile:v",
            "high",
        ])
        .args(["-level", "4.1", "-pix_fmt", "yuv420p", "-crf", "24"])
        .args([
            "-flags",
            if coding.interlaced {
                "+ildct+ilme"
            } else {
                "-ildct"
            },
        ])
        .args([
            "-x264-params",
            &format!("{}:scenecut=0:aud=1", coding.params),
        ])
        .args([
            "-aspect", "16:9", "-c:a", "ac3", "-b:a", "192k", "-f", "mpegts",
        ])
        .arg(&video)
        .status();
    made.is_ok_and(|status| status.success()).then_some(video)
}

/// A disc in `format` of `video` alone.
fn disc(video: &Path, format: BdVideo) -> Project {
    let mut p = Project::default();
    p.settings.kind = DiscKind::BluRay;
    p.settings.bd_video = format;
    let v = p.add_asset(video).unwrap();
    let t = p.add_timeline(v, Some("Main".to_string())).unwrap();
    p.settings.first_play = Link::Timeline { id: t, chapter: 0 };
    p
}

/// The MD5 of each decoded picture of `file`'s video; a decoding error fails the test.
fn pictures(ffmpeg: &Path, file: &Path) -> Vec<String> {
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

/// Builds the disc `p` in `out`, which encodes nothing, and gives the pictures of its one title.
fn title(ffmpeg: &Path, p: &Project, out: &Path, name: &str) -> Vec<String> {
    let _ = build_bdmv(p, out).unwrap();
    let encodes: Vec<String> = std::fs::read_dir(out.join("disccraft-cache"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("hd-"))
        .collect();
    assert!(encodes.is_empty(), "{name}: {encodes:?}");
    pictures(ffmpeg, &out.join("BDMV/STREAM/00001.m2ts"))
}

/// Builds discs of clips of `video` (the recording with the pictures `whole`, or its end) that start on an I picture near
/// each of `asked` (frames of the disc's standard rate), and checks that each has the recording's pictures from there on.
fn check_clips(
    ffmpeg: &Path,
    dir: &TempDir,
    coding: &Coding,
    video: &Path,
    whole: &[String],
    asked: &[i64],
) {
    let name = video.file_name().unwrap().to_string_lossy().into_owned();
    let mut p = disc(video, coding.video);
    let timeline = *p.timelines.keys().next().unwrap();
    let cut = disccraft_dvd::bd_cut_points(&p, video, dir.path())
        .unwrap()
        .expect("no cut points");
    let seconds = disccraft_transcode::probe_video(video).unwrap().seconds;
    for &asked in asked {
        let start = cut.nearest(asked, true, &|frame| frame > 0).unwrap();
        let name = format!("{name} from {start}");
        // Groups of half a second or a little more.
        assert!(start.abs_diff(asked) <= 12, "{name}, asked {asked}");
        p.timeline_mut(timeline).unwrap().video_trims = vec![ClipTrim {
            start: u32::try_from(start).unwrap(),
            end: None,
        }];
        let made = title(ffmpeg, &p, &dir.join("clip-disc"), &name);
        let left = seconds - start as f64 * 1001.0 / 30_000.0;
        assert_eq!(made.len(), (left * coding.fps).round() as usize, "{name}");
        assert!(whole.ends_with(&made), "{name}");
    }
}

/// Builds a disc of `video` (a part of the recording with the pictures `whole`) and checks its pictures: one for each
/// frame of the time `video` has, the last ones the recording's, and the ones before them all alike.
fn check(ffmpeg: &Path, dir: &TempDir, coding: &Coding, video: &Path, whole: &[String]) {
    let name = video.file_name().unwrap().to_string_lossy().into_owned();
    let format = disccraft_dvd::BdVideoFormat::of_video(coding.video).unwrap();
    assert!(disccraft_dvd::h264_fits_bd(video, format), "{name}");
    assert_eq!(disccraft_dvd::bd_mismatch(video, format), None, "{name}");
    let out = dir.join(format!("{name}-disc"));
    let made = title(ffmpeg, &disc(video, coding.video), &out, &name);

    let probe = disccraft_transcode::probe_video(video).unwrap();
    assert_eq!(
        made.len(),
        (probe.seconds * coding.fps).round() as usize,
        "{name}"
    );
    let own = made
        .iter()
        .rev()
        .zip(whole.iter().rev())
        .take_while(|(made, whole)| made == whole)
        .count();
    let held = made.len() - own;
    assert!(held as f64 <= coding.fps * 1.2, "{name}: {held} held");
    let first = made.get(held).unwrap();
    assert!(
        made.iter().take(held).all(|picture| picture == first),
        "{name}: {held} held"
    );
}

#[test]
fn h264_cut_in_a_group_of_pictures_goes_on_the_disc_as_it_is() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("bd-cut-recordings").unwrap();
    for coding in &CODINGS {
        let Some(recording) = recording(&ffmpeg, &dir, coding) else {
            eprintln!("ffmpeg cannot make H.264 (no libx264?); skipping");
            return;
        };
        let whole = pictures(&ffmpeg, &recording);
        assert_eq!(whole.len(), PICTURES, "{}", coding.name);
        check_clips(&ffmpeg, &dir, coding, &recording, &whole, &[16, 35, 70]);
        let bytes = std::fs::read(&recording).unwrap();
        // At packets in three groups of pictures, wherever in them that is.
        for part in [20, 37, 55] {
            let cut = dir.join(format!("{}-{part}.ts", coding.name));
            let at = bytes.len() / 188 * part / 100 * 188;
            std::fs::write(&cut, bytes.get(at..).unwrap()).unwrap();
            check(&ffmpeg, &dir, coding, &cut, &whole);
            if part != 37 {
                continue;
            }
            check_clips(&ffmpeg, &dir, coding, &cut, &whole, &[20, 40]);
            // ffmpeg's copies start with the first picture it can decode, some time after the sound.
            for extension in ["mkv", "mp4"] {
                let copy = cut.with_extension(extension);
                let copied = Command::new(&ffmpeg)
                    .args(["-v", "fatal", "-y", "-i"])
                    .arg(&cut)
                    .args(["-map", "0:v:0", "-map", "0:a:0", "-c", "copy"])
                    .arg(&copy)
                    .status();
                assert!(copied.is_ok_and(|status| status.success()), "{copy:?}");
                check(&ffmpeg, &dir, coding, &copy, &whole);
                check_clips(&ffmpeg, &dir, coding, &copy, &whole, &[20, 40]);
            }
        }
    }
}

/// The packets of `recording` from `from` to `until`, hundredths of them.
fn part(recording: &[u8], (from, until): (usize, usize)) -> &[u8] {
    let at = |part: usize| recording.len() / 188 * part / 100 * 188;
    recording.get(at(from)..at(until)).unwrap()
}

/// M6.783: recordings cut at packets anywhere, at their start, at their end or both, alone and joined end to end, the
/// clock starting again at each joint. Each plays its own pictures one after the other, its first one held for those
/// whose reference pictures were cut off. Before, the build stopped at the picture the end was cut in, and what was
/// joined so was converted.
#[test]
fn h264_cut_at_its_end_and_joined_goes_on_the_disc_as_it_is() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("bd-cut-ends").unwrap();
    for coding in &CODINGS {
        let Some(recording) = recording(&ffmpeg, &dir, coding) else {
            eprintln!("ffmpeg cannot make H.264 (no libx264?); skipping");
            return;
        };
        let whole = pictures(&ffmpeg, &recording);
        let bytes = std::fs::read(&recording).unwrap();
        let cases: [&[(usize, usize)]; 4] = [
            &[(0, 58)],
            &[(0, 71)],
            &[(30, 83)],
            &[(0, 66), (20, 83), (41, 100)],
        ];
        for parts in cases {
            let name = format!("{} {parts:?}", coding.name);
            let joined: Vec<u8> = parts
                .iter()
                .flat_map(|range| part(&bytes, *range).iter().copied())
                .collect();
            let video = dir.join("joined.ts");
            std::fs::write(&video, joined).unwrap();
            let format = disccraft_dvd::BdVideoFormat::of_video(coding.video).unwrap();
            assert_eq!(disccraft_dvd::bd_mismatch(&video, format), None, "{name}");
            let out = dir.join("joined-disc");
            let made = title(&ffmpeg, &disc(&video, coding.video), &out, &name);
            let probe = disccraft_transcode::probe_video(&video).unwrap();
            assert_eq!(
                made.len(),
                (probe.seconds * coding.fps).round() as usize,
                "{name}"
            );
            let mut numbers = made
                .iter()
                .map(|made| whole.iter().position(|whole| whole == made).unwrap())
                .peekable();
            for &(from, until) in parts {
                // Held from the start of the part's time on.
                let first = numbers.next().unwrap();
                let mut held = 0;
                while numbers.next_if_eq(&first).is_some() {
                    held += 1;
                }
                let mut last = first;
                while numbers.next_if_eq(&(last + 1)).is_some() {
                    last += 1;
                }
                // (The packets are not spread evenly over the pictures.)
                let near = |picture: usize, part: usize| {
                    picture.abs_diff(PICTURES * part / 100) <= PICTURES / 6
                };
                assert!(
                    if from == 0 {
                        (first, held) == (0, 0)
                    } else {
                        near(first - held, from) && held as f64 <= coding.fps
                    },
                    "{name}: from {first}, held {held}"
                );
                assert!(
                    if until == 100 {
                        last == PICTURES - 1
                    } else {
                        near(last, until)
                    },
                    "{name}: to {last}"
                );
            }
            assert_eq!(numbers.next(), None, "{name}");
            std::fs::remove_dir_all(&out).unwrap();
            // Clips that start in the first, the second and the third one.
            if parts.len() > 1 {
                check_clips(&ffmpeg, &dir, coding, &video, &made, &[30, 90, 150]);
            }
        }
    }
}

/// M6.993: two recordings made in different ways (by two cameras, or after a setting was changed) and joined end to end, each
/// cut at the joint: both go on the disc as they are, and so does a clip that starts in the first. Before, all of it was
/// converted. One of another picture size still is.
#[test]
fn h264_of_different_encoders_joined_goes_on_the_disc_as_it_is() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("bd-joined-kinds").unwrap();
    let others = [
        "keyint=24:min-keyint=24:bframes=2:b-adapt=0:ref=2:cabac=0:8x8dct=0",
        "tff=1:open-gop=1:keyint=10:min-keyint=10:bframes=1:ref=2:8x8dct=0",
    ];
    for (coding, params) in CODINGS.iter().zip(others) {
        let other = Coding {
            name: "other",
            params,
            ..*coding
        };
        let made = |coding: &Coding| recording(&ffmpeg, &dir, coding);
        let (Some(first), Some(second)) = (made(coding), made(&other)) else {
            eprintln!("ffmpeg cannot make H.264 (no libx264?); skipping");
            return;
        };
        let whole = [&first, &second].map(|file| pictures(&ffmpeg, file));
        let [first, second] = [&first, &second].map(|file| std::fs::read(file).unwrap());
        let video = dir.join("kinds.ts");
        let joined = [part(&first, (0, 66)), part(&second, (30, 100))].concat();
        std::fs::write(&video, joined).unwrap();
        let name = coding.name;
        let format = disccraft_dvd::BdVideoFormat::of_video(coding.video).unwrap();
        assert_eq!(disccraft_dvd::bd_mismatch(&video, format), None, "{name}");
        assert!(disccraft_dvd::h264_fits_bd(&video, format), "{name}");
        let out = dir.join("kinds-disc");
        let made = title(&ffmpeg, &disc(&video, coding.video), &out, name);
        let probe = disccraft_transcode::probe_video(&video).unwrap();
        assert_eq!(
            made.len(),
            (probe.seconds * coding.fps).round() as usize,
            "{name}"
        );
        // The first one's pictures up to where it was cut, the second one's first whole picture, held, and the rest of it.
        let [whole, other] = whole;
        let own = made.iter().zip(&whole).take_while(|(a, b)| a == b).count();
        assert!(
            own.abs_diff(PICTURES * 66 / 100) <= PICTURES / 6,
            "{name}: {own}"
        );
        let after = made.get(own..).unwrap();
        let held = after
            .iter()
            .take_while(|made| Some(*made) == after.first())
            .count();
        let rest = after.get(held - 1..).unwrap();
        assert!(held as f64 <= coding.fps * 1.2, "{name}: {held} held");
        assert!(rest.len() > PICTURES / 3 && other.ends_with(rest), "{name}");
        std::fs::remove_dir_all(&out).unwrap();
        // A clip from the first one on, and one of the second one only.
        let cuts = disccraft_dvd::bd_cut_points(&disc(&video, coding.video), &video, dir.path());
        let second = cuts.unwrap().unwrap().nearest(75, true, &|_| true);
        check_clips(&ffmpeg, &dir, coding, &video, &made, &[16, second.unwrap()]);
    }
    // Another size.
    let coding = CODINGS.first().unwrap();
    let Some(recording) = recording(&ffmpeg, &dir, coding) else {
        return;
    };
    let small = dir.join("small.ts");
    let status = Command::new(&ffmpeg)
        .args(["-v", "error", "-y", "-i"])
        .arg(&recording)
        .args(["-vf", "scale=1440:1080,setdar=16/9", "-c:v", "libx264"])
        .args(["-preset", "veryfast", "-level", "4.1", "-c:a", "copy"])
        .arg(&small)
        .status();
    assert!(status.is_ok_and(|status| status.success()));
    let format = disccraft_dvd::BdVideoFormat::of_video(coding.video).unwrap();
    let joined = [&recording, &small].map(|file| std::fs::read(file).unwrap());
    let video = dir.join("sizes.ts");
    std::fs::write(&video, joined.concat()).unwrap();
    assert!(disccraft_dvd::h264_fits_bd(&small, format));
    assert!(!disccraft_dvd::h264_fits_bd(&video, format));
}
