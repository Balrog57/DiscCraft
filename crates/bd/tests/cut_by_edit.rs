//! M6.788 (GitHub #68): an H.264 MP4 or MOV whose edit list starts it in the middle of a group of pictures (what
//! `ffmpeg -ss … -c copy` makes) goes on a Blu-ray as it is, from the first group on of which nothing is hidden. Only
//! the pictures before that one are encoded: they refer to hidden ones. Needs ffmpeg with libx264; skipped without.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_bd::build_bdmv;
use disccraft_project::{BdVideo, ClipTrim, DiscKind, Link, Project};
use disccraft_test_support::{TempDir, ffmpeg};
use disccraft_transcode::hd::{AccessUnit, read_h264_index};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The pictures of a recording that is not cut.
const PICTURES: usize = 72;

/// How a recording is coded: its name, the disc's format, the pictures' size and rate, the encoder's parameters.
struct Coding {
    name: &'static str,
    video: BdVideo,
    size: &'static str,
    fps: f64,
    params: &'static str,
    /// The first picture that is shown whole after the cut, how many pictures before it the cut is, and how many of those
    /// that are left are encoded. (None: the first one left opens a group of pictures.)
    cuts: &'static [(usize, f64, usize)],
}

const CODINGS: [Coding; 3] = [
    // Groups that start with an IDR picture every second, of which the next ones refer to nothing.
    Coding {
        name: "closed",
        video: BdVideo::Hd720p24,
        size: "1280x720",
        fps: 24.0,
        params: "keyint=24:min-keyint=24:bframes=3:b-adapt=0:b-pyramid=normal:ref=4",
        cuts: &[(13, 0.0, 11), (40, 0.0, 8), (24, 0.0, 0)],
    },
    // Groups that start with a plain I picture: B pictures are shown before it, which refer to the group before.
    Coding {
        name: "open",
        video: BdVideo::Hd720p24,
        size: "1280x720",
        fps: 24.0,
        params: "open-gop=1:keyint=24:min-keyint=24:bframes=3:b-adapt=0:b-pyramid=normal:ref=4",
        cuts: &[(5, 0.3, 19), (36, 0.0, 12), (24, 0.0, 0)],
    },
    // Interlaced, in macroblock pairs that are of a frame or of fields, with the other kind of entropy coding.
    Coding {
        name: "interlaced",
        video: BdVideo::Hd1080i50,
        size: "1920x1080",
        fps: 25.0,
        params: "tff=1:keyint=20:min-keyint=20:bframes=2:b-adapt=0:ref=3:cabac=0",
        cuts: &[(33, 0.0, 7), (29, 0.5, 11), (36, 0.4, 4)],
    },
];

/// A recording coded as `coding` says, with AC-3; `None` when ffmpeg cannot make it.
fn recording(ffmpeg: &Path, dir: &TempDir, coding: &Coding) -> Option<PathBuf> {
    let video = dir.join(format!("{}.mp4", coding.name));
    let mut command = Command::new(ffmpeg);
    let _ = command
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size={}:rate={}", coding.size, coding.fps))
        .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"])
        .args(["-t", &(PICTURES as f64 / coding.fps).to_string()])
        .args(["-c:v", "libx264", "-preset", "veryfast"])
        .args(["-profile:v", "high", "-level", "4.1"])
        .args(["-pix_fmt", "yuv420p", "-crf", "24", "-aspect", "16:9"]);
    if coding.video.interlaced() {
        let _ = command.args(["-flags", "+ildct+ilme"]);
    }
    let made = command
        .args(["-x264-params", &format!("{}:scenecut=0", coding.params)])
        .args(["-c:a", "ac3", "-b:a", "192k"])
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

/// What ffmpeg decodes of `file`'s video with the arguments `args`; a decoding error fails the test.
fn decoded(ffmpeg: &Path, file: &Path, args: &[&str]) -> Vec<u8> {
    let output = Command::new(ffmpeg)
        .args(["-v", "error", "-err_detect", "explode", "-i"])
        .arg(file)
        .args(["-map", "0:v:0", "-fps_mode", "passthrough"])
        .args(args)
        .arg("-")
        .output()
        .unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{file:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

/// The MD5 of each decoded picture of `file`'s video.
fn pictures(ffmpeg: &Path, file: &Path) -> Vec<String> {
    String::from_utf8_lossy(&decoded(ffmpeg, file, &["-f", "framemd5"]))
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.rsplit(',').next().map(|hash| hash.trim().to_string()))
        .collect()
}

/// The luma of each decoded picture of `file`'s video, 160 x 90. (Its chroma is left out here: ffmpeg gives gray pictures
/// another range when a stream states its colours.)
fn small(ffmpeg: &Path, file: &Path) -> Vec<Vec<u8>> {
    let filter = ["-vf", "scale=160:90,format=yuv420p", "-f", "rawvideo"];
    decoded(ffmpeg, file, &filter)
        .as_chunks::<{ 160 * 90 * 3 / 2 }>()
        .0
        .iter()
        .map(|picture| picture[..160 * 90].to_vec())
        .collect()
}

/// The mean difference of two pictures' samples.
fn difference(one: &[u8], other: &[u8]) -> f64 {
    let sum: u64 = one
        .iter()
        .zip(other)
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    sum as f64 / one.len() as f64
}

/// The pictures that the build in `out` encoded: of each encode, its access units.
fn encodes(out: &Path) -> Vec<Vec<AccessUnit>> {
    std::fs::read_dir(out.join("disccraft-cache"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            name.starts_with("hd-") && name.ends_with(".idx")
        })
        .map(|path| read_h264_index(&path).unwrap())
        .collect()
}

/// Builds the disc `p` in `out` and checks its title: the pictures of the recording `recorded` (with the MD5s `whole`)
/// from `first` on, of which the first `encoded` are encoded and look like them, and the others are its very pictures;
/// each is decoded after the one before it.
fn check(
    ffmpeg: &Path,
    p: &Project,
    out: &Path,
    (recorded, whole): (&[Vec<u8>], &[String]),
    (first, encoded): (usize, usize),
    name: &str,
) {
    let _ = build_bdmv(p, out).unwrap();
    let made: Vec<usize> = encodes(out).iter().map(Vec::len).collect();
    let wanted: &[usize] = if encoded > 0 { &[encoded] } else { &[] };
    assert_eq!(made, wanted, "{name}: the pictures encoded");

    let clip = out.join("BDMV/STREAM/00001.m2ts");
    let md5s = pictures(ffmpeg, &clip);
    assert_eq!(md5s.len(), whole.len() - first, "{name}");
    assert_eq!(md5s[encoded..], whole[first + encoded..], "{name}");
    let shown = small(ffmpeg, &clip);
    for (at, picture) in shown.iter().enumerate().take(encoded) {
        let own = difference(picture, &recorded[first + at]);
        let next = difference(picture, &recorded[first + at + 1]);
        assert!(
            own * 4.0 < next,
            "{name}: picture {at}: {own:.2} from its own, {next:.2} from the next"
        );
    }

    let (_, index) = disccraft_transcode::ts_index::open(&clip).unwrap();
    let video = index
        .streams
        .iter()
        .max_by_key(|stream| {
            stream
                .units
                .iter()
                .map(|unit| u64::from(unit.size))
                .sum::<u64>()
        })
        .unwrap();
    let times: Vec<i64> = video
        .units
        .iter()
        .filter_map(|unit| unit.dts.or(unit.pts))
        .collect();
    assert!(
        times.array_windows().all(|[before, after]| before < after),
        "{name}: {times:?}"
    );
}

#[test]
fn an_mp4_cut_by_its_edit_goes_on_the_disc_as_it_is_from_the_next_group_on() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("bd-cut-by-edit").unwrap();
    for coding in &CODINGS {
        let Some(recording) = recording(&ffmpeg, &dir, coding) else {
            eprintln!("ffmpeg cannot make H.264 (no libx264?); skipping");
            return;
        };
        let whole = (small(&ffmpeg, &recording), pictures(&ffmpeg, &recording));
        let whole = (whole.0.as_slice(), whole.1.as_slice());
        assert_eq!(whole.1.len(), PICTURES, "{}", coding.name);
        let format = disccraft_dvd::BdVideoFormat::of_video(coding.video).unwrap();
        for (number, &(first, before, encoded)) in coding.cuts.iter().enumerate() {
            // (A QuickTime file has the same edit list.)
            let extension = if number == 1 { "mov" } else { "mp4" };
            let cut = dir.join(format!("{}-{first}.{extension}", coding.name));
            let copied = Command::new(&ffmpeg)
                .args(["-v", "error", "-y", "-ss"])
                .arg(((first as f64 - before) / coding.fps).to_string())
                .arg("-i")
                .arg(&recording)
                .args(["-c", "copy"])
                .arg(&cut)
                .status();
            assert!(copied.is_ok_and(|status| status.success()));
            let name = cut.file_name().unwrap().to_string_lossy().into_owned();
            assert!(disccraft_dvd::h264_fits_bd(&cut, format), "{name}");
            assert_eq!(disccraft_dvd::bd_mismatch(&cut, format), None, "{name}");
            let mut p = disc(&cut, coding.video);
            let out = dir.join("disc");
            check(&ffmpeg, &p, &out, whole, (first, encoded), &name);
            // The index of its pictures that the first build kept.
            let _ = std::fs::remove_dir_all(out.join("BDMV"));
            check(&ffmpeg, &p, &out, whole, (first, encoded), &name);

            // A clip of it that starts where its own pictures do encodes nothing.
            let timeline = *p.timelines.keys().next().unwrap();
            let cuts = disccraft_dvd::bd_cut_points(&p, &cut, dir.path())
                .unwrap()
                .expect("no cut points");
            let asked = (encoded.max(1) as f64 * 30_000.0 / 1001.0 / coding.fps).round() as i64;
            let start = cuts
                .nearest(asked, true, &|frame| frame > 0)
                .unwrap_or_else(|| panic!("{name}: {cuts:?} near {asked}"));
            let pictures = (start as f64 * 1001.0 / 30_000.0 * coding.fps).round() as usize;
            assert!(encoded == 0 || pictures == encoded, "{name}: {pictures}");
            p.timeline_mut(timeline).unwrap().video_trims = vec![ClipTrim {
                start: u32::try_from(start).unwrap(),
                end: None,
            }];
            let _ = std::fs::remove_dir_all(&out);
            let name = format!("{name} from {start}");
            check(&ffmpeg, &p, &out, whole, (first + pictures, 0), &name);
            let _ = std::fs::remove_dir_all(&out);
        }
    }
}

/// A disc on which nothing is encoded refuses a file of which something has to be.
#[test]
fn a_disc_of_source_video_only_refuses_it() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("bd-cut-by-edit-only").unwrap();
    let coding = &CODINGS[0];
    let Some(recording) = recording(&ffmpeg, &dir, coding) else {
        eprintln!("ffmpeg cannot make H.264 (no libx264?); skipping");
        return;
    };
    let cut = dir.join("cut.mp4");
    let copied = Command::new(&ffmpeg)
        .args(["-v", "error", "-y", "-ss", "0.5", "-i"])
        .arg(&recording)
        .args(["-c", "copy"])
        .arg(&cut)
        .status();
    assert!(copied.is_ok_and(|status| status.success()));
    let mut p = disc(&cut, coding.video);
    p.settings.bd_source_video_only = true;
    let error = build_bdmv(&p, &dir.join("disc")).unwrap_err().to_string();
    assert!(error.contains("cannot be copied"), "{error}");
}
