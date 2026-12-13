//! M6.754 check: a disc made before as the build's source (Encore's 使用するソース): a disc folder becomes an image or
//! a DDP image, an image a disc folder or a DDP image, with the same files, the project not built. The discs are
//! files of known bytes (nothing reads them as video), so no fixture or ffmpeg is needed.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_build::{BuildOptions, OutputKind, Source, build_from_source};
use disccraft_project::{DiscKind, Project};
use disccraft_test_support::TempDir;
use disccraft_udf::tree::{TreeFile, write_udf250_iso_with_dirs};
use std::error::Error;
use std::path::{Path, PathBuf};

/// The files of a DVD folder: name and bytes.
const DVD: [(&str, usize); 6] = [
    ("VIDEO_TS.IFO", 6144),
    ("VIDEO_TS.BUP", 6144),
    ("VTS_01_0.IFO", 4096),
    ("VTS_01_1.VOB", 300_000),
    ("VTS_01_2.VOB", 5000),
    ("VTS_01_0.BUP", 4096),
];

/// The files of a Blu-ray folder: path and bytes.
const BD: [(&str, usize); 6] = [
    ("BDMV/index.bdmv", 120),
    ("BDMV/MovieObject.bdmv", 300),
    ("BDMV/PLAYLIST/00000.mpls", 200),
    ("BDMV/STREAM/00000.m2ts", 192 * 1000),
    ("BDMV/BACKUP/index.bdmv", 120),
    ("CERTIFICATE/id.bdmv", 104),
];

/// The bytes of the test file `index` of `len` bytes: none like another's.
fn bytes(index: usize, len: usize) -> Vec<u8> {
    (0..len)
        .map(|at| u8::try_from((at * 7 + index * 31) % 251).unwrap())
        .collect()
}

/// Writes `files` under `root`.
fn write_files(root: &Path, files: &[(&str, usize)]) {
    for (index, (path, len)) in files.iter().enumerate() {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, bytes(index, *len)).unwrap();
    }
}

/// Whether `root` holds `files` as [`write_files`] wrote them.
fn assert_files(root: &Path, files: &[(&str, usize)]) {
    for (index, (path, len)) in files.iter().enumerate() {
        let found = std::fs::read(root.join(path)).unwrap_or_default();
        assert!(
            found == bytes(index, *len),
            "{path} differs in {}",
            root.display()
        );
    }
}

fn project(kind: DiscKind) -> Project {
    let mut project = Project::default();
    project.settings.kind = kind;
    project.settings.name = "Copy".to_owned();
    project
}

fn options(output: OutputKind, path: &Path) -> BuildOptions {
    BuildOptions {
        output,
        path: path.to_path_buf(),
        cache: None,
        audio_language: None,
        project_cache: None,
    }
}

fn from(
    kind: DiscKind,
    source: Source,
    output: OutputKind,
    path: &Path,
) -> Result<disccraft_build::BuildReport, String> {
    let mut steps = Vec::new();
    let built = build_from_source(
        &project(kind),
        &source,
        &options(output, path),
        &mut |step, _| {
            if !steps.iter().any(|seen| seen == step) {
                steps.push(step.to_owned());
            }
        },
    );
    assert!(!steps.is_empty() || built.is_err(), "no progress was said");
    built
}

#[test]
fn a_dvd_folder_becomes_an_image_and_the_image_the_folder_again() -> Result<(), Box<dyn Error>> {
    let dir = TempDir::new("source-dvd")?;
    let made = dir.path().join("made");
    write_files(&made.join("VIDEO_TS"), &DVD);
    // Not the disc's: a file beside VIDEO_TS in a folder (not a drive) and one in VIDEO_TS that is no video file.
    std::fs::write(made.join("notes.txt"), b"mine")?;
    std::fs::write(made.join("VIDEO_TS").join("Thumbs.db"), b"x")?;
    let image = dir.path().join("copy.iso");
    // The folder itself or the VIDEO_TS in it.
    for chosen in [made.clone(), made.join("VIDEO_TS")] {
        let report = from(
            DiscKind::Dvd,
            Source::Folder(chosen),
            OutputKind::Iso,
            &image,
        )?;
        assert_eq!(report.output, image);
        assert_eq!(report.total_bytes, std::fs::metadata(&image)?.len());
        assert_eq!(report.titles, 0);
        assert!(report.layer_break.is_none());
    }
    assert!(!dir.path().join("copy.iso.part").exists());
    let out = dir.path().join("again");
    let report = from(
        DiscKind::Dvd,
        Source::Image(image.clone()),
        OutputKind::Folder,
        &out,
    )?;
    assert_eq!(report.output, out);
    let total: usize = DVD.iter().map(|(_, len)| len).sum();
    assert_eq!(report.total_bytes, u64::try_from(total)?);
    assert_files(&out.join("VIDEO_TS"), &DVD);
    assert!(!out.join("notes.txt").exists());
    assert!(!out.join("VIDEO_TS").join("THUMBS.DB").exists());
    // An earlier folder's files go first: a file only the old one had is not left with the new.
    std::fs::write(out.join("VIDEO_TS").join("VTS_02_1.VOB"), b"old")?;
    from(
        DiscKind::Dvd,
        Source::Image(image),
        OutputKind::Folder,
        &out,
    )?;
    assert!(!out.join("VIDEO_TS").join("VTS_02_1.VOB").exists());
    assert_files(&out.join("VIDEO_TS"), &DVD);
    Ok(())
}

/// M6.791: an image's folders without files (its ROM content's, an empty `AUDIO_TS`) are in the folder made from it.
#[test]
fn an_images_empty_folders_are_in_the_folder_made_from_it() -> Result<(), Box<dyn Error>> {
    let dir = TempDir::new("source-empty")?;
    write_files(dir.path(), &BD);
    let files: Vec<TreeFile> = BD
        .iter()
        .map(|(path, _)| TreeFile {
            path: (*path).to_owned(),
            source: dir.path().join(path),
        })
        .collect();
    let folders = ["AUDIO_TS", "Extras/Nothing yet"].map(ToOwned::to_owned);
    let image = dir.path().join("disc.iso");
    write_udf250_iso_with_dirs(&files, &folders, "DISC", &image, 0)?;
    let out = dir.path().join("out");
    from(
        DiscKind::BluRay,
        Source::Image(image),
        OutputKind::Folder,
        &out,
    )?;
    assert_files(&out, &BD);
    for folder in folders {
        assert!(out.join(&folder).is_dir(), "{folder}");
    }
    Ok(())
}

#[test]
fn a_dvd_folder_and_its_image_become_the_same_ddp_image() -> Result<(), Box<dyn Error>> {
    let dir = TempDir::new("source-ddp")?;
    let made = dir.path().join("made");
    write_files(&made.join("VIDEO_TS"), &DVD);
    let image = dir.path().join("copy.iso");
    from(
        DiscKind::Dvd,
        Source::Folder(made.clone()),
        OutputKind::Iso,
        &image,
    )?;
    let sectors = std::fs::metadata(&image)?.len() / 2048;
    let from_image = dir.path().join("DDP 1");
    let report = from(
        DiscKind::Dvd,
        Source::Image(image.clone()),
        OutputKind::Ddp,
        &from_image,
    )?;
    let main = std::fs::read(from_image.join("MAIN.DAT"))?;
    // MAIN.DAT is the image, padded with zeros to a whole ECC block (16 sectors).
    assert_eq!(
        u64::try_from(main.len())? / 2048,
        sectors.next_multiple_of(16)
    );
    assert_eq!(report.total_bytes, u64::try_from(main.len())?);
    assert_eq!(
        main[..std::fs::read(&image)?.len()],
        std::fs::read(&image)?[..]
    );
    for file in ["CONTROL.DAT", "DDPID"] {
        assert!(from_image.join(file).is_file(), "{file}");
    }
    let from_folder = dir.path().join("DDP 2");
    from(
        DiscKind::Dvd,
        Source::Folder(made),
        OutputKind::Ddp,
        &from_folder,
    )?;
    assert_eq!(
        std::fs::read(from_folder.join("MAIN.DAT"))?.len(),
        main.len()
    );
    assert_eq!(
        std::fs::read(from_folder.join("CONTROL.DAT"))?,
        std::fs::read(from_image.join("CONTROL.DAT"))?
    );
    Ok(())
}

#[test]
fn a_blu_ray_folder_becomes_an_image_and_the_image_the_folder_again() -> Result<(), Box<dyn Error>>
{
    let dir = TempDir::new("source-bd")?;
    let made = dir.path().join("made");
    write_files(&made, &BD);
    std::fs::create_dir_all(made.join("BDMV").join("AUXDATA"))?;
    let image = dir.path().join("copy.iso");
    from(
        DiscKind::BluRay,
        Source::Folder(made.join("BDMV")),
        OutputKind::Iso,
        &image,
    )?;
    let out = dir.path().join("again");
    from(
        DiscKind::BluRay,
        Source::Image(image),
        OutputKind::Folder,
        &out,
    )?;
    assert_files(&out, &BD);
    // The folders the image keeps empty are made as a build makes them.
    for empty in [
        "BDMV/AUXDATA",
        "BDMV/JAR",
        "BDMV/BACKUP/CLIPINF",
        "CERTIFICATE/BACKUP",
    ] {
        assert!(out.join(empty).is_dir(), "{empty}");
    }
    Ok(())
}

#[test]
fn a_source_that_cannot_make_the_output_says_why() -> Result<(), Box<dyn Error>> {
    let dir = TempDir::new("source-refused")?;
    let made = dir.path().join("made");
    write_files(&made.join("VIDEO_TS"), &DVD);
    let image = dir.path().join("copy.iso");
    from(
        DiscKind::Dvd,
        Source::Folder(made.clone()),
        OutputKind::Iso,
        &image,
    )?;
    let refused = |kind, source: Source, output, path: PathBuf| {
        from(kind, source, output, &path).err().unwrap_or_default()
    };
    let error = refused(
        DiscKind::Dvd,
        Source::Image(image.clone()),
        OutputKind::Iso,
        dir.path().join("other.iso"),
    );
    assert!(error.contains("a disc image already"), "{error}");
    let error = refused(
        DiscKind::Dvd,
        Source::Folder(made.clone()),
        OutputKind::Folder,
        dir.path().join("other"),
    );
    assert!(error.contains("a disc folder already"), "{error}");
    // The source's own kind, whatever the project's.
    from(
        DiscKind::BluRay,
        Source::Image(image.clone()),
        OutputKind::Folder,
        &dir.path().join("as-dvd"),
    )?;
    assert_files(&dir.path().join("as-dvd").join("VIDEO_TS"), &DVD);
    let junk = dir.path().join("junk.iso");
    std::fs::write(&junk, vec![0_u8; 600 * 2048])?;
    let error = refused(
        DiscKind::Dvd,
        Source::Image(junk),
        OutputKind::Folder,
        dir.path().join("junk"),
    );
    assert!(!error.is_empty());
    assert!(!dir.path().join("junk").exists());
    let error = refused(
        DiscKind::Dvd,
        Source::Folder(dir.path().join("nothing")),
        OutputKind::Iso,
        dir.path().join("none.iso"),
    );
    assert!(error.contains("no VIDEO_TS or BDMV folder"), "{error}");
    let error = refused(
        DiscKind::Dvd,
        Source::Folder(made.clone()),
        OutputKind::Iso,
        made.join("VIDEO_TS").join("inside.iso"),
    );
    assert!(error.contains("inside the disc folder"), "{error}");
    let bd = dir.path().join("bd");
    write_files(&bd, &BD);
    let error = refused(
        DiscKind::Dvd,
        Source::Folder(bd),
        OutputKind::Ddp,
        dir.path().join("ddp"),
    );
    assert!(error.contains("DVD only"), "{error}");
    // A folder without the file a DVD starts from is no DVD folder.
    std::fs::remove_file(made.join("VIDEO_TS").join("VIDEO_TS.IFO"))?;
    let error = refused(
        DiscKind::Dvd,
        Source::Folder(made),
        OutputKind::Iso,
        dir.path().join("broken.iso"),
    );
    assert!(error.contains("no VIDEO_TS.IFO"), "{error}");
    assert!(!dir.path().join("broken.iso").exists());
    assert!(!dir.path().join("broken.iso.part").exists());
    Ok(())
}
