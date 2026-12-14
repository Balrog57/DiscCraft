//! M6.1034: the Project Check tells of H.264 and MPEG-2 that goes on a Blu-ray as it is with GOPs longer than a Blu-ray's
//! (a second; two up to 15 Mbit/s), as x264 and other encoders make them when they are not told of a disc. ffmpeg makes the
//! files; skipped without it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

use disccraft_project::{
    AssetId, BdVideo, BlurayTranscode, ClipTrim, DiscKind, Project, TimelineId, TranscodeMode,
    VideoStandard,
};
use disccraft_test_support::{TempDir, ffmpeg};

const FILM: &str = "24000/1001";
const FAST_FILM: &str = "60000/1001";
const SD: &str = "30000/1001";

/// Seven seconds of 1280 x 720 pictures (720 x 480 at `SD`'s rate), `rate` a second, in the file `name`, coded as `coding` says; `None` when this ffmpeg
/// cannot.
fn made(ffmpeg: &Path, dir: &TempDir, name: &str, rate: &str, coding: &str) -> Option<PathBuf> {
    let out = dir.join(name);
    let (size, shape) = if rate == SD {
        ("720x480", "4:3")
    } else {
        ("1280x720", "16:9")
    };
    let args = format!(
        "-v error -y -f lavfi -i testsrc2=size={size}:rate={rate}:duration=7 -aspect {shape} -pix_fmt yuv420p -threads 2 {coding}"
    );
    let made = Command::new(ffmpeg)
        .args(args.split_whitespace())
        .arg(&out)
        .status()
        .is_ok_and(|status| status.success());
    made.then_some(out)
}

/// Takes the marks of the pictures to start at (the random access indicators, H.222.0 2.4.3.5) but the first out of the
/// transport stream at `path`, as streams have them whose sender marks but few.
fn without_marks(path: &Path) {
    let mut stream = std::fs::read(path).unwrap();
    let packets = stream.as_chunks_mut::<188>().0.iter_mut();
    let marked =
        packets.filter(|packet| packet[3] & 0x20 != 0 && packet[4] > 0 && packet[5] & 0x40 != 0);
    let mut taken = 0;
    for packet in marked.skip(1) {
        packet[5] &= !0x40;
        taken += 1;
    }
    assert!(taken > 0);
    std::fs::write(path, stream).unwrap();
}

/// A Blu-ray of film (or of `FAST_FILM`, or an `SD` one) with a title of the file at `path`, which goes there as it is.
fn title(path: &Path, rate: &str) -> (Project, AssetId, TimelineId) {
    let mut project = Project::default();
    project.settings.standard = VideoStandard::Ntsc;
    project.settings.kind = DiscKind::BluRay;
    project.settings.bd_video = match rate {
        FILM => BdVideo::Hd720p23,
        FAST_FILM => BdVideo::Hd720p59,
        _ => BdVideo::Sd,
    };
    let asset = project.add_asset(path).unwrap();
    let timeline = project.add_timeline(asset, None).unwrap();
    assert!(
        disccraft_dvd::asset_goes_as_is(&project, asset),
        "{}",
        path.display()
    );
    (project, asset, timeline)
}

/// The GOP that the Project Check tells of, and the most it says there can be.
fn told(project: &Project) -> Option<String> {
    let problems = disccraft_check::check_project(project);
    let mut long = problems
        .into_iter()
        .filter(|problem| problem.code == "bdLongGop");
    let found = long.next()?;
    assert_eq!(long.next(), None);
    let (_, gop) = found.message.split_once(" a GOP of ").unwrap();
    let (gop, most) = gop.split_once(" of the file, more than the ").unwrap();
    Some(format!("{gop}, {}", most.split_once(' ').unwrap().0))
}

#[test]
fn h264_with_long_gops_is_told_of() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("blu-ray-gops").unwrap();
    let slow = "-b:v 4M -maxrate 8M -bufsize 8M -x264-params nal-hrd=none";
    let fast = "-b:v 24M -minrate 24M -maxrate 24M -bufsize 4M -x264-params nal-hrd=cbr";
    for (name, coding, rate, told_of) in [
        // As an encoder makes it that is not told of a disc: 250 pictures at the most.
        (
            "a.mp4",
            slow,
            FILM,
            Some((250, "168 frames at 00;00;00;00, 48")),
        ),
        (
            "b.mkv",
            slow,
            FILM,
            Some((100, "100 frames at 00;00;00;00, 48")),
        ),
        (
            "c.ts",
            slow,
            FILM,
            Some((60, "60 frames at 00;00;00;00, 48")),
        ),
        // Two seconds, which a slow video may have and a fast one may not.
        ("d48.mp4", slow, FILM, None),
        ("e120.mkv", slow, FAST_FILM, None),
        (
            "f.mp4",
            fast,
            FILM,
            Some((48, "48 frames at 00;00;00;00, 24")),
        ),
        (
            "g.ts",
            fast,
            FAST_FILM,
            Some((61, "61 frames at 00;00;00;00, 60")),
        ),
        ("h24.mkv", fast, FILM, None),
        ("i60.ts", fast, FAST_FILM, None),
        // Open GOPs; those whose I pictures the file does not mark are looked for.
        ("j24.ts", "open", FILM, None),
        ("l24.ts", "unmarked", FILM, None),
        (
            "m.ts",
            "unmarked",
            FILM,
            Some((60, "60 frames at 00;00;02;15, 48")),
        ),
        (
            "k.ts",
            "open",
            FILM,
            Some((60, "60 frames at 00;00;02;15, 48")),
        ),
    ] {
        let digits = name.split('.').next().unwrap();
        let digits: String = digits.chars().filter(char::is_ascii_digit).collect();
        let gop = told_of.map_or_else(|| digits.parse().unwrap(), |(gop, _)| gop);
        let open = format!("{slow}:open-gop=1");
        // (Without the recovery points too: an I picture with its parameter sets, as camcorders write them.)
        let bare = format!("{open} -bsf:v filter_units=remove_types=6");
        let is_unmarked = coding == "unmarked";
        let coding = match coding {
            "open" => &open,
            "unmarked" => &bare,
            _ => coding,
        };
        let coding = format!(
            "-c:v libx264 -preset ultrafast -bf 2 -level 4.1 -g {gop} -sc_threshold 0 {coding}"
        );
        let Some(path) = made(&ffmpeg, &dir, name, rate, &coding) else {
            eprintln!("this ffmpeg makes no H.264; skipping");
            return;
        };
        if is_unmarked {
            without_marks(&path);
        }
        let (project, ..) = title(&path, rate);
        let told_of = told_of.map(|(_, words)| words);
        assert_eq!(told(&project).as_deref(), told_of, "{name}");
    }
}

#[test]
fn mpeg2_with_long_gops_is_told_of() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("blu-ray-mpeg2-gops").unwrap();
    for (name, rate, gop, most, told_of) in [
        ("a.ts", FILM, 30, 25, Some("30 frames at 00;00;00;00, 24")),
        ("b.m2v", FILM, 30, 25, Some("30 frames at 00;00;00;00, 24")),
        ("c.ts", FILM, 24, 25, None),
        ("d.m2v", FILM, 24, 25, None),
        ("e.ts", FILM, 30, 12, None),
        ("f.m2v", FILM, 30, 12, None),
        ("g.m2v", FILM, 50, 12, Some("50 frames at 00;00;00;00, 48")),
        ("h.m2v", SD, 90, 9, Some("90 frames at 00;00;00;00, 60")),
        ("i.mpg", SD, 90, 9, Some("90 frames at 00;00;00;00, 60")),
        ("j.m2v", SD, 45, 9, None),
    ] {
        let coding = format!(
            "-c:v mpeg2video -b:v 6M -maxrate {most}M -bufsize 1835k -g {gop} -bf 0 -sc_threshold 1000000000"
        );
        let path = made(&ffmpeg, &dir, name, rate, &coding).unwrap();
        let (project, ..) = title(&path, rate);
        assert_eq!(told(&project).as_deref(), told_of, "{name}");
    }
}

/// Only what plays counts, and only what goes on the disc as it is.
#[test]
fn a_long_gop_that_is_not_on_the_disc_is_not_told_of() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("blu-ray-gops-played").unwrap();
    // GOPs of a second, then one of five.
    let coding = "-c:v libx264 -preset ultrafast -bf 2 -level 4.1 -g 250 -sc_threshold 0 -b:v 4M -maxrate 8M -bufsize 8M \
                  -force_key_frames 0,1.001,2.002";
    let Some(path) = made(&ffmpeg, &dir, "a.mp4", FILM, coding) else {
        eprintln!("this ffmpeg makes no H.264; skipping");
        return;
    };
    let (mut project, asset, timeline) = title(&path, FILM);
    let long = Some("120 frames at 00;00;02;00, 48");
    assert_eq!(told(&project).as_deref(), long);
    for (start, end, told_of) in [(0, Some(60), None), (30, Some(60), None), (60, None, long)] {
        project.timeline_mut(timeline).unwrap().video_trims = vec![ClipTrim { start, end }];
        assert!(disccraft_dvd::asset_goes_as_is(&project, asset));
        assert_eq!(told(&project).as_deref(), told_of, "{start} to {end:?}");
    }
    // With a quality preset it is converted.
    project.assets.get_mut(&asset).unwrap().bluray_transcode = Some(BlurayTranscode {
        kbps: 20_000,
        max_kbps: 30_000,
        preset: String::new(),
        quality: disccraft_project::BEST_QUALITY,
        mode: TranscodeMode::Vbr,
    });
    assert_eq!(told(&project), None);
    project.assets.get_mut(&asset).unwrap().bluray_transcode = None;
    assert_eq!(told(&project).as_deref(), long);
    // No title plays it, or it is converted for a DVD.
    project.settings.kind = DiscKind::Dvd;
    assert_eq!(told(&project), None);
    project.settings.kind = DiscKind::BluRay;
    let _ = project.timelines.remove(&timeline);
    assert_eq!(told(&project), None);
}
