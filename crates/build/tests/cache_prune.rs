//! M6.630 check: a build keeps in its transcode cache only what it uses. Files no build names and the transcodes of
//! a timeline taken out of the project go after the next build; what the build uses stays and is not made again (a
//! build that changes nothing leaves the cache as it was); a cache named for builds to share is left as it is.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_build::{BuildOptions, OutputKind, build, cache_dir, project_cache_dir};
use disccraft_project::{BdVideo, DiscKind, Link, Project};
use disccraft_test_support::{TempDir, ffmpeg, fixtures};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

/// Two seconds of a small H.264 picture with AAC sound in an MP4 (a build transcodes it).
fn video(ffmpeg: &Path) -> PathBuf {
    let fixtures = fixtures();
    let video = fixtures.join("sound_track.mp4");
    if video.is_file() {
        return video;
    }
    std::fs::create_dir_all(&fixtures).unwrap();
    let ok = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=320x240:rate=30000/1001")
        .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"])
        .args(["-t", "2", "-c:v", "libx264", "-pix_fmt", "yuv420p"])
        .args(["-c:a", "aac", "-shortest"])
        .arg(&video)
        .status()
        .unwrap()
        .success();
    assert!(ok, "ffmpeg could not create the fixture");
    video
}

/// The files of `dir` and when each was last changed.
fn files(dir: &Path) -> BTreeMap<String, SystemTime> {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.path().is_file())
        .map(|entry| {
            (
                entry.file_name().to_string_lossy().into_owned(),
                entry.metadata().unwrap().modified().unwrap(),
            )
        })
        .collect()
}

/// A file no build names, last changed a week ago.
fn stale(dir: &Path, name: &str) {
    std::fs::create_dir_all(dir).unwrap();
    let file = std::fs::File::create(dir.join(name)).unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(7 * 24 * 60 * 60))
        .unwrap();
}

/// Builds `project` twice into `options`: the second build changes nothing in the cache. Returns its files.
fn built_twice(project: &Project, options: &BuildOptions) -> BTreeMap<String, SystemTime> {
    build(project, options).unwrap();
    let first = files(&cache_dir(options));
    assert!(!first.is_empty());
    build(project, options).unwrap();
    assert_eq!(files(&cache_dir(options)), first);
    first
}

#[test]
fn a_build_keeps_only_what_it_uses() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let source = video(&ffmpeg);
    let dir = TempDir::new("cache-prune").unwrap();
    let (first, second) = (dir.join("first.mp4"), dir.join("second.mp4"));
    std::fs::copy(&source, &first).unwrap();
    std::fs::copy(&source, &second).unwrap();
    let mut project = Project::default();
    let a = project.add_asset(&first).unwrap();
    let b = project.add_asset(&second).unwrap();
    let t = project.add_timeline(a, Some("A".to_string())).unwrap();
    let u = project.add_timeline(b, Some("B".to_string())).unwrap();
    project.settings.first_play = Link::Timeline { id: t, chapter: 0 };

    // A DVD: what no build names goes (a transcode and its marker of settings since changed, a part file left by a
    // build that was stopped long ago).
    let dvd = BuildOptions {
        output: OutputKind::Folder,
        path: dir.join("dvd"),
        cache: None,
        audio_language: None,
        project_cache: None,
    };
    let cache = cache_dir(&dvd);
    for name in [
        "0123456789abcdef.m2v",
        "0123456789abcdef.ok",
        "0123456789abcdef.7.m2v.part",
    ] {
        stale(&cache, name);
    }
    let both = built_twice(&project, &dvd);
    assert!(!both.keys().any(|name| name.starts_with("0123456789abcdef")));

    // Timeline B out: its transcodes go after the next build, A's stay as they were (not made again).
    project.remove_timeline(u).unwrap();
    project.remove_asset(b).unwrap();
    build(&project, &dvd).unwrap();
    let only_a = files(&cache);
    assert!(only_a.len() < both.len(), "{only_a:?} {both:?}");
    for (name, changed) in &only_a {
        assert_eq!(both.get(name), Some(changed), "{name} was made again");
    }

    // An HD Blu-ray: its H.264 encodes are kept in the same way.
    project.settings.kind = DiscKind::BluRay;
    project.settings.bd_video = BdVideo::Hd720p59;
    let hd = BuildOptions {
        path: dir.join("bd"),
        ..dvd.clone()
    };
    let encodes = built_twice(&project, &hd);
    assert!(encodes.keys().any(|name| name.ends_with(".h264")));

    // A cache named for builds to share is left as it is.
    let shared = BuildOptions {
        cache: Some(dir.join("shared")),
        ..dvd
    };
    project.settings.kind = DiscKind::Dvd;
    stale(&dir.join("shared"), "fedcba9876543210.m2v");
    build(&project, &shared).unwrap();
    assert!(dir.join("shared").join("fedcba9876543210.m2v").is_file());
}

/// M6.633: a saved project's build keeps its transcodes beside the project file: the output gets only the disc (an
/// image alone, no `<name>.files`), the cache an earlier build left beside the output goes, and a second build makes
/// nothing again.
#[test]
fn a_saved_projects_transcodes_stay_beside_it() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let source = video(&ffmpeg);
    let dir = TempDir::new("project-cache").unwrap();
    let movie = dir.join("movie.mp4");
    std::fs::copy(&source, &movie).unwrap();
    let mut project = Project::default();
    let a = project.add_asset(&movie).unwrap();
    let t = project.add_timeline(a, Some("A".to_string())).unwrap();
    project.settings.first_play = Link::Timeline { id: t, chapter: 0 };
    let own = project_cache_dir(&dir.join("work").join("Trip.dcproj"), DiscKind::Dvd);
    assert_eq!(own, dir.join("work").join("Trip.cache").join("DVD"));

    // What an earlier build kept beside the image.
    let out = dir.join("out");
    let old = out.join("disc.files").join("disccraft-cache");
    stale(&old, "0123456789abcdef.m2v");
    let iso = BuildOptions {
        output: OutputKind::Iso,
        path: out.join("disc.iso"),
        cache: None,
        audio_language: None,
        project_cache: Some(own.clone()),
    };
    assert_eq!(cache_dir(&iso), own);
    let kept = built_twice(&project, &iso);
    assert!(kept.keys().any(|name| name.ends_with(".m2v")), "{kept:?}");
    let beside: Vec<String> = std::fs::read_dir(&out)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(beside, ["disc.iso"], "the image alone");

    // A folder: no cache inside the disc folder, an old one goes; the project's transcodes are used as they are.
    let folder = BuildOptions {
        output: OutputKind::Folder,
        path: dir.join("folder"),
        ..iso
    };
    stale(
        &dir.join("folder").join("disccraft-cache"),
        "fedcba9876543210.m2v",
    );
    build(&project, &folder).unwrap();
    assert!(!dir.join("folder").join("disccraft-cache").exists());
    assert!(dir.join("folder").join("VIDEO_TS").is_dir());
    assert_eq!(files(&own), kept, "nothing made again");
}
