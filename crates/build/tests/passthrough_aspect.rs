//! M6.323: video that goes on a DVD as it is says the title's shape: a 4:3 MPEG-2 file that Interpret Footage says is
//! 16:9 goes on a 16:9 title with its sequence headers saying 16:9, the file itself untouched; on a 4:3 title it goes on
//! as it is. M6.839: one that is 4:3 goes on a 16:9 title between black bars, transcoded, not stretched over it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_build::{BuildOptions, OutputKind, build};
use disccraft_project::{Link, Project};
use disccraft_test_support::{ffmpeg, ffprobe};
use std::path::Path;
use std::process::Command;

/// The display aspect ratio of the first video stream of `file`, as ffprobe reads it.
fn display_aspect(ffprobe: &Path, file: &Path) -> String {
    let output = Command::new(ffprobe)
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries"])
        .args(["stream=display_aspect_ratio", "-of", "csv=p=0"])
        .arg(file)
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .trim_end_matches(',')
        .to_owned()
}

#[test]
fn passed_through_video_says_the_titles_shape() {
    let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg(), ffprobe()) else {
        eprintln!("ffmpeg / ffprobe not found; skipping");
        return;
    };
    let dir = std::env::temp_dir().join(format!("disccraft-aspect-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Two seconds of DVD-compliant 4:3 MPEG-2.
    let video = dir.join("square.m2v");
    let made = Command::new(&ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=720x480:rate=30000/1001")
        .args([
            "-t",
            "2",
            "-c:v",
            "mpeg2video",
            "-b:v",
            "6M",
            "-maxrate",
            "9M",
        ])
        .args([
            "-bufsize", "1835k", "-g", "15", "-pix_fmt", "yuv420p", "-aspect", "4:3",
        ])
        .args(["-f", "mpeg2video"])
        .arg(&video)
        .status();
    assert!(made.is_ok_and(|status| status.success()));
    let before = std::fs::read(&video).unwrap();
    assert_eq!(display_aspect(&ffprobe, &video), "4:3");

    let mut project = Project::default();
    let asset = project.add_asset(&video).unwrap();
    let timeline = project
        .add_timeline(asset, Some("Main".to_string()))
        .unwrap();
    project.settings.first_play = Link::Timeline {
        id: timeline,
        chapter: 0,
    };
    let built = |project: &Project, name: &str| {
        let out = dir.join(name);
        let _ = build(
            project,
            &BuildOptions {
                output: OutputKind::Folder,
                path: out.clone(),
                cache: Some(dir.join("cache")),
                audio_language: None,
                project_cache: None,
            },
        )
        .unwrap();
        out.join("VIDEO_TS/VTS_01_1.VOB")
    };
    let set_wide = |project: &mut Project, wide: bool| {
        if let Some(found) = project.timelines.get_mut(&timeline) {
            found.widescreen = Some(wide);
        }
    };

    set_wide(&mut project, false);
    assert_eq!(display_aspect(&ffprobe, &built(&project, "narrow")), "4:3");
    assert!(disccraft_dvd::asset_goes_as_is(&project, asset));
    set_wide(&mut project, true);
    assert!(!disccraft_dvd::asset_goes_as_is(&project, asset));
    let bars = built(&project, "bars");
    assert_eq!(display_aspect(&ffprobe, &bars), "16:9");
    // Three quarters of the frame's width, in its middle: the luma of the picture's columns, the brightest of each.
    let picture = Command::new(&ffmpeg)
        .args(["-v", "error", "-ss", "1", "-i"])
        .arg(&bars)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "-"])
        .output()
        .unwrap()
        .stdout;
    assert_eq!(picture.len(), 720 * 480);
    let brightest = |column: usize| picture.iter().skip(column).step_by(720).copied().max();
    for (column, shown) in [
        (0, false),
        (80, false),
        (100, true),
        (360, true),
        (620, true),
        (640, false),
    ] {
        let found = brightest(column).unwrap();
        assert_eq!(found > 60, shown, "column {column}: {found}");
    }

    // Interpret Footage: it is 16:9, whatever it says.
    project
        .set_asset_pixel_aspect(asset, Some((40, 33)))
        .unwrap();
    disccraft_dvd::sync_media_choices(&project);
    assert!(disccraft_dvd::asset_goes_as_is(&project, asset));
    let wide = built(&project, "wide");
    assert_eq!(display_aspect(&ffprobe, &wide), "16:9");
    // Only the shape changed: it decodes as before, and the file itself is as it was.
    let decoded = Command::new(&ffmpeg)
        .args(["-v", "error", "-xerror", "-i"])
        .arg(&wide)
        .args(["-f", "null", "-"])
        .output()
        .unwrap();
    assert!(
        decoded.status.success() && decoded.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&decoded.stderr)
    );
    assert_eq!(std::fs::read(&video).unwrap(), before);
    let _ = std::fs::remove_dir_all(&dir);
}
