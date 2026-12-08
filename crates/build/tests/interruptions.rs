//! M6.684: a build interrupted part way. An image is written beside its name and put in place once whole, so one
//! that fails (or is stopped, or ends with the program) never leaves a half image under the image's name and keeps
//! the one an earlier build made; a disc folder whose writing fails is no disc. M6.685: a project saved elsewhere
//! while a build works in its transcode cache does not move that folder from under the build (the move is made once
//! the build ends).
//! (The stop request is the process's: the tests here run one after another in one test.)

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

use disccraft_build::{
    BuildOptions, OutputKind, STEP_IMAGE, build, build_with_progress, move_project_cache,
    project_cache_dir,
};
use disccraft_project::{DiscKind, Link, Project};
use disccraft_test_support::{TempDir, ffmpeg};

/// A short NTSC-sized clip with sound, made with ffmpeg in `dir` (`None` without ffmpeg).
fn clip(dir: &Path, seconds: u32) -> Option<PathBuf> {
    let ffmpeg = ffmpeg()?;
    let path = dir.join("clip.mp4");
    let status = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!(
            "testsrc2=size=720x480:rate=30000/1001:duration={seconds}"
        ))
        .args(["-f", "lavfi", "-i"])
        .arg(format!(
            "sine=frequency=440:sample_rate=48000:duration={seconds}"
        ))
        .args([
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .arg(&path)
        .status()
        .ok()?;
    status.success().then_some(path)
}

/// A one-title project of `video` for a disc of `kind`, with the ROM content folder `rom`.
fn project(video: &Path, kind: DiscKind, rom: &Path) -> Project {
    let mut project = Project::default();
    project.settings.kind = kind;
    let asset = project.add_asset(video).unwrap();
    let timeline = project
        .add_timeline(asset, Some("Main".to_string()))
        .unwrap();
    project.settings.first_play = Link::Timeline {
        id: timeline,
        chapter: 0,
    };
    project.settings.rom_content = Some(rom.display().to_string());
    project
}

#[test]
fn an_interrupted_build_leaves_nothing_half_made() {
    let dir = TempDir::new("interruptions").unwrap();
    let Some(video) = clip(dir.path(), 2) else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    a_failed_image_keeps_the_one_made_before(dir.path(), &video, DiscKind::Dvd);
    a_failed_image_keeps_the_one_made_before(dir.path(), &video, DiscKind::BluRay);
    saving_elsewhere_waits_for_the_build(dir.path(), &video);
    a_folder_that_cannot_be_written_is_no_disc(dir.path(), &video);
    a_folder_whose_rom_content_is_cut_short_is_no_disc(dir.path(), &video, DiscKind::Dvd);
    a_folder_whose_rom_content_is_cut_short_is_no_disc(dir.path(), &video, DiscKind::BluRay);
}

/// M6.689: a disc folder whose ROM content is cut short (here its second file cannot be copied: a folder stands
/// where it goes; a build stopped between the files ends the same way) has no file a player starts from: no
/// `VIDEO_TS.IFO` or `.BUP`, no `index.bdmv` or its backup. Before, the disc was whole beside half its ROM content.
fn a_folder_whose_rom_content_is_cut_short_is_no_disc(dir: &Path, video: &Path, kind: DiscKind) {
    let name = format!("{kind:?}").to_lowercase();
    let rom = dir.join(format!("short-rom-{name}"));
    std::fs::create_dir_all(&rom).unwrap();
    std::fs::write(rom.join("a.txt"), b"first").unwrap();
    std::fs::write(rom.join("b.txt"), b"second").unwrap();
    let project = project(video, kind, &rom);
    let disc = dir.join(format!("short-disc-{name}"));
    std::fs::create_dir_all(disc.join("b.txt")).unwrap();
    let options = BuildOptions {
        output: OutputKind::Folder,
        path: disc.clone(),
        cache: Some(dir.join(format!("short-cache-{name}"))),
        audio_language: None,
        project_cache: None,
    };
    let error = build(&project, &options).unwrap_err();
    assert!(error.contains("ROM content"), "{error}");
    assert!(disc.join("a.txt").is_file(), "the first file was copied");
    let starts: &[&[&str]] = match kind {
        DiscKind::Dvd => &[&["VIDEO_TS", "VIDEO_TS.IFO"], &["VIDEO_TS", "VIDEO_TS.BUP"]],
        DiscKind::BluRay => &[&["BDMV", "index.bdmv"], &["BDMV", "BACKUP", "index.bdmv"]],
    };
    for parts in starts {
        let mut path = disc.clone();
        path.extend(parts.iter());
        assert!(!path.exists(), "{} is left", path.display());
    }
    // The streams stay for the next build, which writes the whole disc.
    std::fs::remove_dir(disc.join("b.txt")).unwrap();
    let _ = build(&project, &options).unwrap();
    assert!(disc.join("b.txt").is_file());
    for parts in starts {
        let mut path = disc.clone();
        path.extend(parts.iter());
        assert!(path.is_file(), "{} is missing", path.display());
    }
}

/// A DVD folder whose last file cannot be written (here a folder stands where `VIDEO_TS.IFO` goes): the build says
/// which file, the folder has no `VIDEO_TS.IFO` (a player sees no disc there), and the transcode it made is kept
/// for the next build, which then writes the disc without transcoding again.
fn a_folder_that_cannot_be_written_is_no_disc(dir: &Path, video: &Path) {
    let rom = dir.join("write-rom");
    std::fs::create_dir_all(&rom).unwrap();
    let project = project(video, DiscKind::Dvd, &rom);
    let disc = dir.join("write-disc");
    let blocker = disc.join("VIDEO_TS").join("VIDEO_TS.IFO");
    std::fs::create_dir_all(&blocker).unwrap();
    let options = BuildOptions {
        output: OutputKind::Folder,
        path: disc.clone(),
        cache: Some(dir.join("write-cache")),
        audio_language: None,
        project_cache: None,
    };
    let error = build(&project, &options).unwrap_err();
    assert!(error.contains("VIDEO_TS.IFO"), "{error}");
    assert!(!blocker.is_file());
    std::fs::remove_dir(&blocker).unwrap();
    let mut transcoded = false;
    let _ = build_with_progress(&project, &options, &mut |step, fraction| {
        if step != STEP_IMAGE && fraction > 0.0 && fraction < 1.0 {
            transcoded = true;
        }
    })
    .unwrap();
    assert!(!transcoded, "the clip was transcoded again");
    assert!(blocker.is_file());
}

/// M6.684: an image whose writing fails part way (here a ROM content file gone once the image is begun) leaves the
/// image of the build before as it was and no part file; the next build replaces it.
fn a_failed_image_keeps_the_one_made_before(dir: &Path, video: &Path, kind: DiscKind) {
    let name = match kind {
        DiscKind::Dvd => "dvd",
        DiscKind::BluRay => "bd",
    };
    let rom = dir.join(format!("{name}-rom"));
    std::fs::create_dir_all(&rom).unwrap();
    let readme = rom.join("readme.txt");
    std::fs::write(&readme, b"read me").unwrap();
    let project = project(video, kind, &rom);
    let image = dir.join(format!("{name}.iso"));
    let part = dir.join(format!("{name}.iso.part"));
    let options = BuildOptions {
        output: OutputKind::Iso,
        path: image.clone(),
        cache: Some(dir.join(format!("{name}-cache"))),
        audio_language: None,
        project_cache: None,
    };
    let first = build(&project, &options).unwrap();
    let made = std::fs::read(&image).unwrap();
    assert_eq!(made.len() as u64, first.total_bytes);
    assert!(!part.exists());

    // The ROM content goes once the image is begun: its writing fails.
    let failed = build_with_progress(&project, &options, &mut |step, fraction| {
        if step == STEP_IMAGE && fraction == 0.0 {
            let _ = std::fs::remove_file(&readme);
        }
    });
    assert!(
        failed.is_err(),
        "the image was written without its ROM content"
    );
    let kept = std::fs::read(&image).ok();
    assert!(
        kept.as_deref() == Some(made.as_slice()),
        "the earlier image was not kept as it was ({:?} bytes left of {})",
        kept.as_ref().map(Vec::len),
        made.len()
    );
    assert!(!part.exists(), "a part of the image was left");

    // The next build writes a whole image in its place.
    std::fs::write(&readme, b"read me again").unwrap();
    let again = build(&project, &options).unwrap();
    assert_eq!(std::fs::metadata(&image).unwrap().len(), again.total_bytes);
    assert_ne!(std::fs::read(&image).unwrap(), made);
    assert!(!part.exists());
}

/// M6.685: Save As to another name while the build works in the project's cache: the cache stays where the build
/// reads and writes it, the build goes through, and the cache takes the new name once it has ended.
fn saving_elsewhere_waits_for_the_build(dir: &Path, video: &Path) {
    let rom = dir.join("save-rom");
    std::fs::create_dir_all(&rom).unwrap();
    let project = project(video, DiscKind::Dvd, &rom);
    let old_file = dir.join("old.dcproj");
    let new_file = dir.join("new.dcproj");
    let options = BuildOptions {
        output: OutputKind::Folder,
        path: dir.join("save-disc"),
        cache: None,
        audio_language: None,
        project_cache: Some(project_cache_dir(&old_file, DiscKind::Dvd)),
    };
    let old_cache = dir.join("old.cache");
    let new_cache = dir.join("new.cache");
    let mut moved_during = None;
    let built = build_with_progress(&project, &options, &mut |_, fraction| {
        // Saved elsewhere while the clip is being transcoded into the cache.
        if moved_during.is_none() && fraction > 0.0 && fraction < 1.0 {
            moved_during = Some(move_project_cache(&old_file, &new_file));
        }
    });
    assert_eq!(
        moved_during,
        Some(false),
        "the cache moved during the build"
    );
    let report = built.unwrap();
    assert_eq!(report.titles, 1);
    assert!(
        new_cache.join("DVD").is_dir() && !old_cache.exists(),
        "the cache did not take the new name once the build ended"
    );
    // The next build of the project saved under the new name finds its transcodes there.
    let options = BuildOptions {
        project_cache: Some(project_cache_dir(&new_file, DiscKind::Dvd)),
        ..options
    };
    let mut transcoded = false;
    let _ = build_with_progress(&project, &options, &mut |step, fraction| {
        if step != STEP_IMAGE && fraction > 0.0 && fraction < 1.0 {
            transcoded = true;
        }
    })
    .unwrap();
    assert!(!transcoded, "the clip was transcoded again");
}
