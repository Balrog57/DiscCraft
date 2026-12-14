//! M6.754 check: a disc made before as the build's source (Encore's 使用するソース): a disc folder becomes an image or
//! a DDP image, an image a disc folder or a DDP image, with the same files, the project not built. The discs are
//! files of known bytes (nothing reads them as video) and IFOs with the addresses alone, so no fixture or ffmpeg is
//! needed. M6.900: an image has the files of another tool's `VIDEO_TS` folder where their IFOs say, and none is made
//! of a folder that is not whole; M6.904: nor of a `BDMV` folder that is not.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use disccraft_bdmv::clpi::{ClipInfo, write_clpi};
use disccraft_bdmv::index::{IndexTable, write_index};
use disccraft_bdmv::mobj::{MovieObject, NavCommand, write_movie_objects};
use disccraft_bdmv::mpls::{PlayItem, PlayList, write_mpls};
use disccraft_build::{BuildOptions, OutputKind, Source, build_from_source};
use disccraft_project::{DiscKind, Project};
use disccraft_test_support::TempDir;
use disccraft_udf::image::{ImageFile, write_dvd_iso_with_rom};
use disccraft_udf::tree::{TreeContent, TreeFile, write_udf250_iso_with_dirs};
use std::error::Error;
use std::path::{Path, PathBuf};

/// The files of a DVD folder: name and bytes.
const DVD: [(&str, usize); 6] = [
    ("VIDEO_TS.IFO", 6144),
    ("VIDEO_TS.BUP", 6144),
    ("VTS_01_0.IFO", 4096),
    ("VTS_01_1.VOB", 150 * 2048),
    ("VTS_01_2.VOB", 3 * 2048),
    ("VTS_01_0.BUP", 4096),
];
/// The sectors of its title set's video.
const DVD_VIDEO: u32 = 153;

/// The files of a Blu-ray folder: path and bytes.
const BD: [(&str, usize); 10] = [
    ("BDMV/index.bdmv", 120),
    ("BDMV/MovieObject.bdmv", 300),
    ("BDMV/PLAYLIST/00000.mpls", 200),
    ("BDMV/CLIPINF/00000.clpi", 500),
    ("BDMV/STREAM/00000.m2ts", 192 * 1000),
    ("BDMV/BACKUP/index.bdmv", 120),
    ("BDMV/BACKUP/MovieObject.bdmv", 300),
    ("BDMV/BACKUP/PLAYLIST/00000.mpls", 200),
    ("BDMV/BACKUP/CLIPINF/00000.clpi", 500),
    ("CERTIFICATE/id.bdmv", 104),
];

/// The bytes of the test file `index` of `len` bytes: none like another's.
fn bytes(index: usize, len: usize) -> Vec<u8> {
    (0..len)
        .map(|at| u8::try_from((at * 7 + index * 31) % 251).unwrap())
        .collect()
}

/// The bytes of [`DVD`]'s IFO or BUP `name`, the only addresses in it those of its files (M6.900): `gap` sectors before
/// each BUP and `between` before the title set.
fn ifo(name: &str, len: usize, (gap, between): (u32, u32)) -> Vec<u8> {
    let manager = name.starts_with("VIDEO_TS");
    let mut data = vec![0_u8; len];
    let mut put = |at: usize, value: &[u8]| data[at..at + value.len()].copy_from_slice(value);
    let sectors = u32::try_from(len / 2048).unwrap();
    put(
        0,
        if manager {
            b"DVDVIDEO-VMG"
        } else {
            b"DVDVIDEO-VTS"
        },
    );
    let set = 2 * sectors + gap + if manager { 0 } else { DVD_VIDEO };
    put(0x00C, &(set - 1).to_be_bytes());
    put(0x01C, &(sectors - 1).to_be_bytes());
    if manager {
        // One title set; one title, in it.
        put(0x03E, &[0, 1]);
        put(0x0C4, &1_u32.to_be_bytes());
        put(2048, &[0, 1, 0, 0, 0, 0, 0, 19]);
        put(2048 + 8 + 6, &[1, 1]);
        put(2048 + 8 + 8, &(set + between).to_be_bytes());
    } else {
        // The video, of one cell.
        put(0x0C4, &sectors.to_be_bytes());
        put(0x0E0, &1_u32.to_be_bytes());
        put(2048, &[0, 1, 0, 0, 0, 0, 0, 19]);
        put(2048 + 8 + 8, &(DVD_VIDEO - 1).to_be_bytes());
    }
    data
}

/// The bytes of [`BD`]'s navigation file `name` (M6.904): an object that plays the playlist 0, which plays the clip
/// 00000 of 1000 source packets.
fn navigation(name: &str) -> Vec<u8> {
    match name {
        "index.bdmv" => write_index(&IndexTable {
            first_playback: 0,
            top_menu: 0xFFFF,
            titles: Vec::new(),
            video_format: 6,
            frame_rate: 1,
        }),
        "MovieObject.bdmv" => write_movie_objects(&[MovieObject {
            resume_intention: false,
            menu_call_mask: false,
            title_search_mask: false,
            commands: vec![NavCommand::play_pl(0)],
        }]),
        "00000.mpls" => write_mpls(&PlayList {
            items: vec![PlayItem {
                clip: *b"00000",
                in_time: 0,
                out_time: 45_000,
                ..PlayItem::default()
            }],
            ..PlayList::default()
        }),
        _ => write_clpi(&ClipInfo {
            source_packets: 1000,
            presentation_end: 45_000,
            ..ClipInfo::default()
        }),
    }
    .unwrap()
}

/// What the test file `index`, `path`, has.
fn content(index: usize, path: &str, len: usize) -> Vec<u8> {
    let name = path.rsplit('/').next().unwrap();
    if path.ends_with(".IFO") || path.ends_with(".BUP") {
        ifo(path, len, (16, 0))
    } else if path.starts_with("BDMV/") && !path.ends_with(".m2ts") {
        let mut data = navigation(name);
        assert!(data.len() <= len, "{path}: {} bytes", data.len());
        data.resize(len, 0);
        data
    } else {
        bytes(index, len)
    }
}

/// Writes `files` under `root`.
fn write_files(root: &Path, files: &[(&str, usize)]) {
    for (index, (path, len)) in files.iter().enumerate() {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, content(index, path, *len)).unwrap();
    }
}

/// Whether `root` holds `files` as [`write_files`] wrote them.
fn assert_files(root: &Path, files: &[(&str, usize)]) {
    for (index, (path, len)) in files.iter().enumerate() {
        let found = std::fs::read(root.join(path)).unwrap_or_default();
        assert!(
            found == content(index, path, *len),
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

/// M6.902: the ROM content's files keep their dates on a disc, and an image's files have them in the folder made from it
/// (photos sort by them). They all had the time of the build, and then that of the copying.
#[test]
fn rom_content_keeps_its_dates() -> Result<(), Box<dyn Error>> {
    let dir = TempDir::new("source-dates")?;
    let epoch = std::time::UNIX_EPOCH;
    let dated = |seconds: u64| epoch + std::time::Duration::from_secs(seconds);
    // 2012-07-08 09:10:11 and 1969-07-20 20:17:40 UTC; the image's own time is 2026-12-13 00:00:00.
    let photos = [
        ("Photos/photo.jpg", dated(1_341_738_611)),
        (
            "old.txt",
            epoch - std::time::Duration::from_secs(14_182_940),
        ),
    ];
    let built = 1_797_120_000;
    let rom = dir.path().join("rom");
    write_files(&rom, &photos.map(|(path, _)| (path, 3000)));
    for (path, date) in photos {
        std::fs::File::options()
            .write(true)
            .open(rom.join(path))?
            .set_modified(date)?;
    }
    let content: Vec<TreeFile> = photos
        .iter()
        .map(|(path, _)| TreeFile {
            path: (*path).to_owned(),
            source: rom.join(path),
        })
        .collect();
    let modified = |path: PathBuf| std::fs::metadata(path).and_then(|data| data.modified());

    let dvd = dir.path().join("dvd");
    write_files(&dvd, &DVD);
    let video: Vec<ImageFile> = DVD
        .iter()
        .map(|(name, _)| ImageFile {
            name: (*name).to_owned(),
            source: dvd.join(name),
        })
        .collect();
    let image = dir.path().join("dvd.iso");
    let files = content.clone();
    let rom_tree = TreeContent {
        files,
        ..TreeContent::default()
    };
    write_dvd_iso_with_rom(&video, &rom_tree, "DVD", &image, built)?;
    // Its ISO 9660 directory record (ECMA-119 9.1: the date at 18, the name at 33) says it too.
    let data = std::fs::read(&image)?;
    let name = b"PHOTO.JPG;1";
    let at = data.windows(name.len()).position(|found| found == name);
    let record = at.ok_or("no directory record")? - 33;
    assert_eq!(data[record + 18..record + 25], [112, 7, 8, 9, 10, 11, 0]);
    let out = dir.path().join("dvd out");
    let source = Source::Image(image);
    from(DiscKind::Dvd, source, OutputKind::Folder, &out)?;
    for (path, date) in photos {
        assert_eq!(modified(out.join(path))?, date, "{path}");
    }
    // The disc's own files have the build's.
    let own = modified(out.join("VIDEO_TS").join("VIDEO_TS.IFO"))?;
    assert_eq!(own, dated(built.unsigned_abs()));

    let bd = dir.path().join("bd");
    write_files(&bd, &BD);
    let mut files: Vec<TreeFile> = BD
        .iter()
        .map(|(path, _)| TreeFile {
            path: (*path).to_owned(),
            source: bd.join(path),
        })
        .collect();
    files.extend(content);
    let image = dir.path().join("bd.iso");
    write_udf250_iso_with_dirs(&files, &[], "BD", &image, built)?;
    let out = dir.path().join("bd out");
    let source = Source::Image(image);
    from(DiscKind::BluRay, source, OutputKind::Folder, &out)?;
    for (path, date) in photos {
        assert_eq!(modified(out.join(path))?, date, "{path}");
    }
    let own = modified(out.join("BDMV").join("index.bdmv"))?;
    assert_eq!(own, dated(built.unsigned_abs()));
    Ok(())
}

/// M6.903: an image's files come out under their names, long Japanese ones too (a name of 120 characters was refused as
/// one a folder cannot hold). Where a folder holds only one of two names that differ in capital letters alone, or takes
/// a name for a device, it says so: the second file was written over the first without a word.
#[test]
fn an_images_names_come_out_or_are_named() -> Result<(), Box<dyn Error>> {
    let dir = TempDir::new("source-names")?;
    write_files(dir.path(), &BD);
    let image_of = |names: &[&str]| -> Result<PathBuf, Box<dyn Error>> {
        let mut files: Vec<TreeFile> = BD
            .iter()
            .map(|(path, _)| TreeFile {
                path: (*path).to_owned(),
                source: dir.path().join(path),
            })
            .collect();
        for (index, name) in names.iter().enumerate() {
            let source = dir.path().join(format!("rom{index}"));
            std::fs::write(&source, bytes(index + 50, 100 + index))?;
            files.push(TreeFile {
                path: (*name).to_owned(),
                source,
            });
        }
        let image = dir.path().join("names.iso");
        write_udf250_iso_with_dirs(&files, &[], "DISC", &image, 0)?;
        Ok(image)
    };
    let out = dir.path().join("out");
    let take = |image: PathBuf| {
        let source = Source::Image(image);
        from(DiscKind::BluRay, source, OutputKind::Folder, &out)
    };

    if cfg!(any(windows, target_os = "macos")) {
        let long = format!("Photos/{}.txt", "あ".repeat(120));
        take(image_of(&[&long])?)?;
        assert!(std::fs::read(out.join(&long))? == bytes(50, 100));
    }

    let made = take(image_of(&["Docs/Readme.txt", "Docs/README.TXT"])?);
    if out.join("BDMV").join("INDEX.BDMV").exists() {
        let error = made.err().unwrap_or_default();
        assert!(
            error.contains("\"Docs/Readme.txt\"")
                && error.contains("\"Docs/README.TXT\"")
                && error.contains("only in capital letters"),
            "{error}"
        );
        // Nothing was touched: what an earlier one left is still there.
        assert_files(&out, &BD);
        assert!(!out.join("Docs").exists());
        assert!(!out.join("disccraft-case.part").exists());
    } else {
        made?;
        assert!(std::fs::read(out.join("Docs/Readme.txt"))? == bytes(50, 100));
        assert!(std::fs::read(out.join("Docs/README.TXT"))? == bytes(51, 101));
    }

    let made = take(image_of(&["Docs/nul"])?);
    if cfg!(windows) {
        let error = made.err().unwrap_or_default();
        assert!(
            error.contains("\"Docs/nul\" is a name a folder cannot hold"),
            "{error}"
        );
    } else {
        made?;
    }
    Ok(())
}

/// Whether the image has the files of `folder` (a [`DVD`] whose IFOs have the gaps `layout`) where its IFOs say.
fn assert_places(image: &Path, folder: &Path, (gap, between): (u32, u32)) {
    let image = std::fs::read(image).unwrap();
    let manager = image
        .chunks(2048)
        .position(|sector| sector.starts_with(b"DVDVIDEO-VMG"))
        .unwrap();
    let [gap, between] = [gap, between].map(|sectors| usize::try_from(sectors).unwrap());
    let title_set = manager + 3 + gap + 3 + between;
    for (name, at) in [
        ("VIDEO_TS.IFO", manager),
        ("VIDEO_TS.BUP", manager + 3 + gap),
        ("VTS_01_0.IFO", title_set),
        ("VTS_01_1.VOB", title_set + 2),
        ("VTS_01_2.VOB", title_set + 2 + 150),
        ("VTS_01_0.BUP", title_set + 2 + 153 + gap),
    ] {
        let file = std::fs::read(folder.join(name)).unwrap();
        assert!(
            image[at * 2048..].starts_with(&file),
            "{name} is not at sector {at} (gap {gap}, {between} between)"
        );
    }
}

/// M6.900: a player finds the files by the sectors in the IFOs. Until then an image put them one after another with 16
/// sectors before each BUP, whatever the IFOs of another tool's folder said: its title set did not start.
#[test]
fn another_tools_dvd_folder_keeps_its_places() -> Result<(), Box<dyn Error>> {
    let dir = TempDir::new("source-places")?;
    let made = dir.path().join("made");
    let video_ts = made.join("VIDEO_TS");
    write_files(&video_ts, &DVD);
    let image = dir.path().join("copy.iso");
    for layout in [(16, 0), (0, 0), (3, 0), (16, 32), (40, 7)] {
        for (name, len) in DVD.iter().filter(|(name, _)| !name.ends_with(".VOB")) {
            std::fs::write(video_ts.join(name), ifo(name, *len, layout))?;
        }
        let folder = Source::Folder(made.clone());
        from(DiscKind::Dvd, folder, OutputKind::Iso, &image)?;
        assert_places(&image, &video_ts, layout);
    }
    // A start that cannot be right (the title set over the video manager, or gigabytes on): the set goes after the
    // others, and the image's VIDEO_TS.IFO and BUP say where.
    let start = 2048 + 8 + 8;
    let right = ifo("VIDEO_TS.IFO", 6144, (16, 0));
    for wrong in [5_u32, 50_000_000] {
        let mut data = right.clone();
        data[start..start + 4].copy_from_slice(&wrong.to_be_bytes());
        std::fs::write(video_ts.join("VIDEO_TS.IFO"), &data)?;
        std::fs::write(video_ts.join("VIDEO_TS.BUP"), &data)?;
        std::fs::write(
            video_ts.join("VTS_01_0.IFO"),
            ifo("VTS_01_0.IFO", 4096, (16, 0)),
        )?;
        std::fs::write(
            video_ts.join("VTS_01_0.BUP"),
            ifo("VTS_01_0.BUP", 4096, (16, 0)),
        )?;
        let folder = Source::Folder(made.clone());
        from(DiscKind::Dvd, folder, OutputKind::Iso, &image)?;
        // The folder itself is not changed.
        assert!(std::fs::read(video_ts.join("VIDEO_TS.IFO"))? == data);
        let expected = dir.path().join("expected");
        write_files(&expected, &DVD);
        assert_places(&image, &expected, (16, 0));
    }
    Ok(())
}

/// M6.900: until then an image was made of a folder with files missing or cut short, and the disc stopped there.
#[test]
fn a_dvd_folder_that_is_not_whole_says_what_is_missing() -> Result<(), Box<dyn Error>> {
    let dir = TempDir::new("source-broken")?;
    let image = dir.path().join("copy.iso");
    let made = |change: &dyn Fn(&Path)| {
        let made = dir.path().join("made");
        let _ = std::fs::remove_dir_all(&made);
        write_files(&made.join("VIDEO_TS"), &DVD);
        change(&made.join("VIDEO_TS"));
        from(DiscKind::Dvd, Source::Folder(made), OutputKind::Iso, &image)
    };
    let remove = |folder: &Path, names: &[&str]| {
        for name in names {
            std::fs::remove_file(folder.join(name)).unwrap();
        }
    };
    let cut = |folder: &Path, names: &[&str], len: usize| {
        for name in names {
            let data = std::fs::read(folder.join(name)).unwrap();
            std::fs::write(folder.join(name), &data[..len]).unwrap();
        }
    };
    let pair = ["VTS_01_0.IFO", "VTS_01_0.BUP"];
    let video = ["VTS_01_1.VOB", "VTS_01_2.VOB"];
    // M6.997: an address of terabytes: the image was filled up to it until the disk was full.
    let far = |folder: &Path, at: usize| {
        for name in pair {
            let mut data = std::fs::read(folder.join(name)).unwrap();
            data[at..at + 4].copy_from_slice(&0x7F00_0000_u32.to_be_bytes());
            std::fs::write(folder.join(name), &data).unwrap();
        }
    };
    let cases: [(&dyn Fn(&Path), &str); 8] = [
        (
            &|f| far(f, 0x0C4),
            "VTS_01_1.VOB does not fit where VTS_01_0.IFO has it",
        ),
        (
            &|f| remove(f, &video),
            "VTS_01_1.VOB is missing or empty, and VTS_01_0.IFO plays video from it",
        ),
        (&|f| cut(f, &video, 0), "VTS_01_1.VOB is missing or empty"),
        (
            &|f| remove(f, &video[1..]),
            "cut short: VTS_01_1.VOB and on has 150 of its 153 sectors",
        ),
        (
            &|f| cut(f, &video[..1], 100 * 2048 + 5),
            "cut short: VTS_01_1.VOB and on has 101 of its 153 sectors",
        ),
        (
            &|f| remove(f, &pair),
            "VTS_01_0.IFO is missing, and VIDEO_TS.IFO lists 1 title set",
        ),
        (
            &|f| cut(f, &pair, 2048),
            "VTS_01_0.IFO: it is cut short (1 of its 2 sectors)",
        ),
        (&|f| cut(f, &pair, 0), "VTS_01_0.IFO: it is not an IFO"),
    ];
    for (change, expected) in cases {
        let error = made(change).err().unwrap_or_default();
        assert!(error.contains(expected), "{expected}: {error}");
        assert!(!image.exists() && !dir.path().join("copy.iso.part").exists());
    }
    // An IFO and its BUP are the same bytes: one stands in for the other.
    let expected = dir.path().join("expected");
    write_files(&expected, &DVD);
    let whole: [&dyn Fn(&Path); 4] = [
        &|f| remove(f, &pair[..1]),
        &|f| cut(f, &pair[..1], 0),
        &|f| remove(f, &["VIDEO_TS.BUP", "VTS_01_0.BUP"]),
        &|f| cut(f, &["VIDEO_TS.IFO"], 2048),
    ];
    for change in whole {
        made(change)?;
        assert_places(&image, &expected, (16, 0));
    }
    // Where the set ends, which says where its BUP is: that comes after the video.
    made(&|f| far(f, 0x00C))?;
    assert_places(&image, &dir.path().join("made/VIDEO_TS"), (16, 0));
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

/// M6.904: until then an image was made of a Blu-ray folder with a stream file missing or cut short without a word, and
/// with one of the two copies of a navigation file missing or damaged as they were.
#[test]
fn a_blu_ray_folder_that_is_not_whole_says_what_is_missing() -> Result<(), Box<dyn Error>> {
    let dir = TempDir::new("source-broken-bd")?;
    let image = dir.path().join("copy.iso");
    let made = |change: &dyn Fn(&Path)| {
        let made = dir.path().join("made");
        let _ = std::fs::remove_dir_all(&made);
        write_files(&made, &BD);
        change(&made.join("BDMV"));
        let source = Source::Folder(made);
        from(DiscKind::BluRay, source, OutputKind::Iso, &image)
    };
    let remove = |folder: &Path, names: &[&str]| {
        for name in names {
            std::fs::remove_file(folder.join(name)).unwrap();
        }
    };
    let cut = |folder: &Path, names: &[&str], len: usize| {
        for name in names {
            let data = std::fs::read(folder.join(name)).unwrap();
            std::fs::write(folder.join(name), &data[..len]).unwrap();
        }
    };
    let stream = ["STREAM/00000.m2ts"];
    let navigation = [
        "index.bdmv",
        "MovieObject.bdmv",
        "PLAYLIST/00000.mpls",
        "CLIPINF/00000.clpi",
    ];
    let copies = navigation.map(|name| format!("BACKUP/{name}"));
    let copies = copies.each_ref().map(String::as_str);
    let cases: [(&dyn Fn(&Path), &str); 7] = [
        (
            &|f| remove(f, &stream),
            "00000.m2ts: missing, and the playlist 00000.mpls plays it",
        ),
        (
            &|f| cut(f, &stream, 192 * 999),
            "00000.m2ts: cut short (191808 of 192000 bytes)",
        ),
        (&|f| cut(f, &stream, 0), "00000.m2ts: cut short (0 of"),
        (
            &|f| {
                remove(f, &navigation[3..]);
                remove(f, &copies[3..]);
            },
            "00000.clpi: missing",
        ),
        (
            &|f| {
                cut(f, &navigation[2..3], 60);
                cut(f, &copies[2..3], 0);
            },
            "00000.mpls: cut short or damaged, and its copy in BDMV/BACKUP is too",
        ),
        (
            &|f| {
                cut(f, &navigation[1..2], 60);
                remove(f, &copies[1..2]);
            },
            "MovieObject.bdmv: cut short or damaged, and its copy in BDMV/BACKUP is missing",
        ),
        (
            &|f| {
                remove(f, &navigation[..1]);
                remove(f, &copies[..1]);
            },
            "there is no index.bdmv",
        ),
    ];
    for (change, expected) in cases {
        let error = made(change).err().unwrap_or_default();
        assert!(error.contains(expected), "{expected}: {error}");
        assert!(!image.exists() && !dir.path().join("copy.iso.part").exists());
    }
    // One of the two copies stands in for the other, whichever it is.
    let whole: [&dyn Fn(&Path); 4] = [
        &|f| remove(f, &navigation),
        &|f| cut(f, &navigation, 50),
        &|f| std::fs::remove_dir_all(f.join("BACKUP")).unwrap(),
        &|f| cut(f, &copies, 0),
    ];
    let out = dir.path().join("out");
    for change in whole {
        made(change)?;
        let source = Source::Image(image.clone());
        from(DiscKind::BluRay, source, OutputKind::Folder, &out)?;
        assert_files(&out, &BD);
    }
    // A playlist that nothing plays may be there without its clip.
    made(&|f| {
        let stray = PlayList {
            items: vec![PlayItem {
                clip: *b"00099",
                ..PlayItem::default()
            }],
            ..PlayList::default()
        };
        let data = write_mpls(&stray).unwrap();
        std::fs::write(f.join("PLAYLIST").join("00099.mpls"), data).unwrap();
    })?;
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
