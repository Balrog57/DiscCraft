//! Builds from a disc made before instead of the project (M6.754, Encore's 使用するソース): a disc folder made into a
//! disc image or a DDP image, and a disc image made into a disc folder or a DDP image. The project is not built; it
//! gives only the image's volume name (and the kind of disc taken from a folder that holds both).
//!
//! A disc folder is the folder holding `VIDEO_TS` (DVD) or `BDMV` (Blu-ray), or that folder itself. A drive's root
//! (Encore's DVD ボリューム, a disc in a drive or a mounted image) is one too, and the files beside the disc's own
//! folders go on the disc with them, as they were on it.

use crate::layer::{self, LayerBreak};
use crate::placing::{Placing, place_files};
use crate::{
    BD_ROOT_NAMES, BuildOptions, BuildReport, ECC_BLOCK_SECTORS, OutputKind, SINGLE_LAYER_SECTORS,
    STEP_IMAGE, check_output_path, check_rom_names, choose_layer_break, clear_ddp, collect_dirs,
    collect_tree, ddp_name, disc_label, from_root, image_part, image_stem, layer_break_note,
    publish_image, stop_before_step, unfinish_folder, write_dvd_files,
};
use disccraft_project::{DiscKind, Project, VideoStandard};
use disccraft_udf::browse::{DiscFile, ImageSource, Listing, list_all, list_files};
use disccraft_udf::image::{DVD_ROOT_NAMES, ImageFile, dvd_file_order};
use disccraft_udf::tree::{TreeContent, TreeFile, write_udf250_iso_with_dirs};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// What a build makes its output from instead of the project (M6.754).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A disc image made before (`.iso`): made into a disc folder or a DDP image.
    Image(PathBuf),
    /// A disc folder made before (see the module): made into a disc image or a DDP image.
    Folder(PathBuf),
}

/// The step of taking a disc image's files out into a folder (as [`STEP_IMAGE`] is the image's writing).
pub const STEP_FILES: &str = "disc files";

/// The names in a drive's root that are the drive's, not the disc's (and DiscCraft's own transcode cache).
const NOT_THE_DISCS: [&str; 3] = [
    "System Volume Information",
    "$RECYCLE.BIN",
    "disccraft-cache",
];

/// The bytes copied at a time.
const CHUNK: usize = 4 * 1024 * 1024;

/// The empty folders a Blu-ray's `BDMV` has (as DiscCraft builds it), which another program's image may not have.
const BD_FOLDERS: [&str; 11] = [
    "BDMV/PLAYLIST",
    "BDMV/CLIPINF",
    "BDMV/STREAM",
    "BDMV/AUXDATA",
    "BDMV/BDJO",
    "BDMV/JAR",
    "BDMV/META",
    "BDMV/BACKUP/PLAYLIST",
    "BDMV/BACKUP/CLIPINF",
    "BDMV/BACKUP/BDJO",
    "CERTIFICATE/BACKUP",
];

/// Makes `options`' output from `source` instead of the project (M6.754): a disc folder into a disc image or a DDP
/// image, a disc image into a disc folder or a DDP image. The source is a DVD or a Blu-ray as it is (the project's
/// kind when it holds both); `project` gives the volume name of an image made from a folder.
///
/// # Errors
///
/// When the source is not a disc of the project's kind, the output is not one the source makes, it would be inside
/// the source, or the files cannot be read or written. An image or a DDP image that fails is not left; a disc folder
/// that fails is left without the file a player starts from.
pub fn build_from_source(
    project: &Project,
    source: &Source,
    options: &BuildOptions,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<BuildReport, String> {
    catch_unwind(AssertUnwindSafe(|| {
        build_now(project, source, options, progress)
    }))
    .unwrap_or_else(|_| Err("internal error during build".to_string()))
}

/// [`build_from_source`], not guarded.
fn build_now(
    project: &Project,
    source: &Source,
    options: &BuildOptions,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<BuildReport, String> {
    let started = Instant::now();
    disccraft_dvd::clear_stop();
    disccraft_udf::clear_cancel();
    check_output_path(options)?;
    let kind = disc_kind(source, project.settings.kind)?;
    let target = options.path.as_path();
    let mut report = match (source, options.output) {
        (_, OutputKind::Ddp) if kind == DiscKind::BluRay => {
            return Err(
                "a DDP image is made for a DVD only (as in Encore): build a Blu-ray folder or image"
                    .to_string(),
            );
        }
        (Source::Folder(chosen), OutputKind::Iso) => {
            image_from_folder(project, &disc_folder(kind, chosen)?, target, progress)?
        }
        (Source::Folder(chosen), OutputKind::Ddp) => {
            ddp_from_folder(project, &disc_folder(kind, chosen)?, target, progress)?
        }
        (Source::Image(image), OutputKind::Folder) => {
            folder_from_image(kind, image, target, progress)?
        }
        (Source::Image(image), OutputKind::Ddp) => {
            ddp_from_image(project, image, target, progress)?
        }
        (Source::Image(_), OutputKind::Iso) => {
            return Err(
                "the source is a disc image already: choose a disc folder as the source, or another output"
                    .to_string(),
            );
        }
        (Source::Folder(_), OutputKind::Folder) => {
            return Err(
                "the source is a disc folder already: choose a disc image as the source, or another output"
                    .to_string(),
            );
        }
    };
    report.seconds = started.elapsed().as_secs_f64();
    Ok(report)
}

/// The file a disc of `kind` starts from, as an image names it.
fn start_file(kind: DiscKind) -> &'static str {
    match kind {
        DiscKind::Dvd => "VIDEO_TS/VIDEO_TS.IFO",
        DiscKind::BluRay => "BDMV/index.bdmv",
    }
}

/// The kind of disc `source` is: `preferred` (the project's) when it is one of those (a folder may hold both), else
/// the other.
fn disc_kind(source: &Source, preferred: DiscKind) -> Result<DiscKind, String> {
    let other = match preferred {
        DiscKind::Dvd => DiscKind::BluRay,
        DiscKind::BluRay => DiscKind::Dvd,
    };
    match source {
        Source::Folder(chosen) => [preferred, other]
            .into_iter()
            .find(|kind| disc_folder(*kind, chosen).is_ok())
            .ok_or_else(|| {
                format!(
                    "{}: there is no VIDEO_TS or BDMV folder there; choose the folder that holds one",
                    chosen.display()
                )
            }),
        Source::Image(image) => {
            let read = ImageSource::open(std::slice::from_ref(image))
                .and_then(|opened| list_files(&opened))
                .map_err(|e| format!("{}: {e}", image.display()))?;
            [preferred, other]
                .into_iter()
                .find(|kind| {
                    read.iter()
                        .any(|file| file.path.eq_ignore_ascii_case(start_file(*kind)))
                })
                .ok_or_else(|| {
                    format!(
                        "{}: there is no VIDEO_TS/VIDEO_TS.IFO or BDMV/index.bdmv in it, so it is no disc image",
                        image.display()
                    )
                })
        }
    }
}

/// A disc folder: the folder its disc's own folders are in, its `VIDEO_TS` / `BDMV`, and whether it is a drive's
/// root.
struct DiscFolder {
    kind: DiscKind,
    root: PathBuf,
    main: PathBuf,
    volume: bool,
}

/// The disc's own folder of a disc of `kind`: `VIDEO_TS` or `BDMV`.
fn main_name(kind: DiscKind) -> &'static str {
    match kind {
        DiscKind::Dvd => "VIDEO_TS",
        DiscKind::BluRay => "BDMV",
    }
}

/// The names in the root of a disc of `kind` that are the disc's own.
fn own_names(kind: DiscKind) -> &'static [&'static str] {
    match kind {
        DiscKind::Dvd => &DVD_ROOT_NAMES,
        DiscKind::BluRay => &BD_ROOT_NAMES,
    }
}

/// The folder in `dir` named `name` whatever its case.
fn child(dir: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .find(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|found| found.eq_ignore_ascii_case(name))
                && entry.path().is_dir()
        })
        .map(|entry| entry.path())
}

/// The disc folder `chosen` names: the folder holding `VIDEO_TS` / `BDMV`, or that folder itself.
fn disc_folder(kind: DiscKind, chosen: &Path) -> Result<DiscFolder, String> {
    let main = main_name(kind);
    let named_main = chosen
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(main));
    let root = match chosen.parent() {
        Some(parent) if named_main && chosen.is_dir() => parent.to_path_buf(),
        _ => chosen.to_path_buf(),
    };
    let found = child(&root, main).ok_or_else(|| {
        format!(
            "{}: there is no {main} folder there; choose the folder that holds it",
            chosen.display()
        )
    })?;
    Ok(DiscFolder {
        kind,
        volume: root.parent().is_none(),
        root,
        main: found,
    })
}

/// The files and folders beside a drive's disc folders (its DVD-ROM / BD-ROM content), as ones of the disc's root.
fn volume_content(folder: &DiscFolder) -> Result<TreeContent, String> {
    let mut content = TreeContent::default();
    if !folder.volume {
        return Ok(content);
    }
    let reserved = own_names(folder.kind);
    let entries =
        std::fs::read_dir(&folder.root).map_err(|e| format!("{}: {e}", folder.root.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", folder.root.display()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if reserved
            .iter()
            .chain(NOT_THE_DISCS.iter())
            .any(|own| own.eq_ignore_ascii_case(&name))
        {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            content.folders.push(name);
            collect_dirs(&folder.root, &path, &mut content.folders)?;
            collect_tree(&folder.root, &path, &mut content.files)?;
        } else {
            content.files.push(TreeFile {
                path: name,
                source: path,
            });
        }
    }
    check_rom_names(&content)?;
    Ok(content)
}

/// An output inside the folder it is made from would be read while it is written (or be part of the disc).
fn check_outside(output: &Path, folder: &DiscFolder) -> Result<(), String> {
    let output = from_root(output);
    if output.starts_with(from_root(&folder.main))
        || (folder.volume && output.starts_with(from_root(&folder.root)))
    {
        return Err(format!(
            "{}: the output is inside the disc folder it is made from; choose another place",
            output.display()
        ));
    }
    Ok(())
}

/// A disc image of `folder` at `image` (written beside it and put in its place once whole). A dual-layer DVD's layer
/// break is chosen as a build chooses it and written beside the image (`<name>.layerbreak.txt`).
fn image_from_folder(
    project: &Project,
    folder: &DiscFolder,
    image: &Path,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<BuildReport, String> {
    check_outside(image, folder)?;
    let content = volume_content(folder)?;
    let stem = image_stem(image);
    let label = disc_label(project, stem);
    progress(STEP_IMAGE, 0.0);
    stop_before_step()?;
    let part = image_part(image);
    let written = match folder.kind {
        DiscKind::Dvd => dvd_image(
            folder,
            (&content, &label),
            &part,
            &layer_break_note(image, stem),
        ),
        DiscKind::BluRay => {
            bd_image(folder, (&content, &label), &part).map(|sectors| (sectors, None))
        }
    };
    let (sectors, layer_break) = written.inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })?;
    publish_image(&part, image)?;
    progress(STEP_IMAGE, 1.0);
    Ok(report(image, u64::from(sectors) * 2048, layer_break))
}

/// What a build from a source says: no titles or chapters counted (the project's are not the disc's).
fn report(output: &Path, total_bytes: u64, layer_break: Option<LayerBreak>) -> BuildReport {
    BuildReport {
        output: output.to_path_buf(),
        titles: 0,
        chapters: 0,
        total_bytes,
        seconds: 0.0,
        layer_break,
    }
}

/// The video files of a DVD's `VIDEO_TS` folder, named in capitals as on the disc, in the disc's order.
fn dvd_files(video_ts: &Path) -> Result<Vec<ImageFile>, String> {
    let entries =
        std::fs::read_dir(video_ts).map_err(|e| format!("{}: {e}", video_ts.display()))?;
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries {
        let path = entry
            .map_err(|e| format!("{}: {e}", video_ts.display()))?
            .path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let name = name.to_ascii_uppercase();
        if !path.is_file()
            || ![".IFO", ".BUP", ".VOB"]
                .iter()
                .any(|ext| name.ends_with(ext))
        {
            continue;
        }
        if found.iter().any(|(other, _)| *other == name) {
            return Err(format!(
                "{}: two files are named {name}",
                video_ts.display()
            ));
        }
        found.push((name, path));
    }
    if !found.iter().any(|(name, _)| name == "VIDEO_TS.IFO") {
        return Err(format!(
            "{}: there is no VIDEO_TS.IFO, so it is no DVD-Video folder",
            video_ts.display()
        ));
    }
    let names: Vec<String> = found.iter().map(|(name, _)| name.clone()).collect();
    Ok(dvd_file_order(&names)
        .into_iter()
        .filter_map(|name| {
            let source = found.iter().find(|(other, _)| *other == name)?.1.clone();
            Some(ImageFile { name, source })
        })
        .collect())
}

/// Copies of a DVD folder's `VIDEO_TS.IFO` and `.BUP` in a folder of their own, for moving a title set in them; the
/// folder goes when they do.
struct ManagerCopies(PathBuf);

/// The folder of `copies` of the `VIDEO_TS.IFO` and `.BUP` of `files` as `placing` has them, made when there are none
/// yet, and put in the place of the two in `files`.
fn copies_of(
    copies: &mut Option<ManagerCopies>,
    files: &mut Vec<ImageFile>,
    placing: &Placing,
) -> Result<PathBuf, String> {
    if let Some(made) = copies {
        return Ok(made.0.clone());
    }
    let made = ManagerCopies::new()?;
    let dir = made.0.clone();
    for name in ["VIDEO_TS.IFO", "VIDEO_TS.BUP"] {
        let Some(file) = placing.files.iter().find(|file| file.name == name) else {
            continue;
        };
        let copy = dir.join(name);
        std::fs::copy(&file.source, &copy)
            .map_err(|e| format!("{}: {e}", file.source.display()))?;
        files.retain(|file| file.name != name);
        files.push(ImageFile {
            name: name.to_string(),
            source: copy,
        });
    }
    *copies = Some(made);
    Ok(dir)
}

impl ManagerCopies {
    fn new() -> Result<Self, String> {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "disccraft-layer-break-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Self(dir))
    }
}

impl Drop for ManagerCopies {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The DVD image of `folder` with the drive's other files `content`, labelled `label`, written to `image`, and its
/// layer break when it needs two layers (written to `note`; an earlier note goes when it needs one layer). The break
/// is at a cell's start as a build chooses it; when that is not the start of an ECC block, the title set holding it
/// is moved later in the image as a build moves it, in copies of `VIDEO_TS.IFO` / `.BUP` (the folder stays as it is).
/// The files are where the folder's IFOs say ([`place_files`], M6.900).
fn dvd_image(
    folder: &DiscFolder,
    (content, label): (&TreeContent, &str),
    image: &Path,
    note: &Path,
) -> Result<(u32, Option<LayerBreak>), String> {
    let mut files = dvd_files(&folder.main)?;
    let mut copies: Option<ManagerCopies> = None;
    // A move can make the automatic choice another cell; a few tries settle it.
    for _ in 0..4 {
        let mut placing = place_files(&folder.main, &files)?;
        if !placing.moved.is_empty() {
            let dir = copies_of(&mut copies, &mut files, &placing)?;
            layer::set_title_set_starts(&dir, &placing.moved)?;
            placing = place_files(&folder.main, &files)?;
        }
        // M6.1010: the break is settled before the image is written (it was written again for one that was moved).
        let placed = layer::Placed::new(&placing.files, &placing.before, content)?;
        // (The files are the user's, and stay.)
        let kept = |_: &Path| {};
        let before = (&placing.before[..], &kept as &dyn Fn(&Path));
        let write = || write_dvd_files(&placing.files, content, label, image, before);
        let sectors = placed.sectors();
        if sectors <= SINGLE_LAYER_SECTORS {
            let sectors = write()?;
            let _ = std::fs::remove_file(note);
            return Ok((sectors, None));
        }
        let starts = layer::cell_starts_by_vts(&placed, &folder.main)?;
        let sectors_only: Vec<u32> = starts.iter().map(|(_, sector)| *sector).collect();
        let sector = choose_layer_break(sectors, &sectors_only).ok_or_else(|| {
            "the disc needs two layers, but no cell boundary of its video fits the layer break"
                .to_string()
        })?;
        let off = sector % ECC_BLOCK_SECTORS;
        if off == 0 {
            let found = LayerBreak {
                sector,
                total_sectors: sectors,
                manual: false,
                place: None,
                requested_90k: None,
            };
            // The video standard only says the time of a break's place, which a folder's does not have.
            let sectors = write()?;
            layer::write_note(note, &found, VideoStandard::Ntsc)?;
            return Ok((sectors, Some(found)));
        }
        let vts = starts
            .iter()
            .find(|(_, start)| *start == sector)
            .map(|(vts, _)| *vts)
            .ok_or_else(|| "the layer break is at no title cell's start".to_string())?;
        let dir = copies_of(&mut copies, &mut files, &placing)?;
        layer::shift_title_sets(&dir, vts, ECC_BLOCK_SECTORS - off)?;
    }
    Err("the layer break could not be put at the start of an ECC block".to_string())
}

/// `files` (paths from `under`) as paths from the disc's root inside its folder `top` (named as the disc names it).
fn under_top(top: &str, files: Vec<TreeFile>) -> Vec<TreeFile> {
    files
        .into_iter()
        .map(|file| TreeFile {
            path: format!("{top}/{}", file.path),
            source: file.source,
        })
        .collect()
}

/// The Blu-ray image of `folder` (`BDMV` and `CERTIFICATE`, with their empty folders) with the drive's other files and
/// folders `content`, labelled `label`, written to `image`; its sectors. The folder must be whole
/// ([`crate::bd_folder`]).
fn bd_image(
    folder: &DiscFolder,
    (content, label): (&TreeContent, &str),
    image: &Path,
) -> Result<u32, String> {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    for top in BD_ROOT_NAMES {
        let Some(dir) = child(&folder.root, top) else {
            continue;
        };
        let mut found = Vec::new();
        collect_tree(&dir, &dir, &mut found)?;
        files.extend(under_top(top, found));
        let mut inside = Vec::new();
        collect_dirs(&dir, &dir, &mut inside)?;
        dirs.push(top.to_string());
        dirs.extend(inside.into_iter().map(|path| format!("{top}/{path}")));
    }
    if !["BDMV/index.bdmv", "BDMV/BACKUP/index.bdmv"]
        .iter()
        .any(|start| files.iter().any(|file| file.path == *start))
    {
        return Err(format!(
            "{}: there is no index.bdmv, so it is no Blu-ray folder",
            folder.main.display()
        ));
    }
    crate::bd_folder::complete(&folder.main, &mut files)?;
    files.extend(content.files.iter().cloned());
    dirs.extend(content.folders.iter().cloned());
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    catch_unwind(AssertUnwindSafe(|| {
        write_udf250_iso_with_dirs(&files, &dirs, label, image, now)
    }))
    .map_err(|_| "internal error while writing the ISO image".to_string())
    .and_then(|written| written.map_err(|e| format!("ISO: {e}")))
    .map(|written| written.sectors)
}

/// The files and folders of the disc image `image`, which must be a disc of `kind`.
fn image_files(kind: DiscKind, image: &Path) -> Result<(ImageSource, Listing), String> {
    let source = ImageSource::open(&[image.to_path_buf()])
        .map_err(|e| format!("{}: {e}", image.display()))?;
    let listing = list_all(&source).map_err(|e| format!("{}: {e}", image.display()))?;
    let start = start_file(kind);
    let what = match kind {
        DiscKind::Dvd => "DVD",
        DiscKind::BluRay => "Blu-ray",
    };
    if !listing
        .files
        .iter()
        .any(|file| file.path.eq_ignore_ascii_case(start))
    {
        return Err(format!(
            "{}: there is no {start} in it, so it is no {what} image",
            image.display()
        ));
    }
    Ok((source, listing))
}

/// Whether a name is longer than a folder takes: 255 UTF-16 units on Windows and macOS, 255 bytes elsewhere (M6.903: it
/// was bytes everywhere, so a Japanese name of 86 characters, which an image holds, was refused).
fn too_long(name: &str) -> bool {
    disccraft_project::name_units(name) > disccraft_project::MOST_NAME_UNITS
}

/// Whether Windows takes a name for a device (what is written to `NUL` is gone).
fn is_device(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    matches!(name.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || matches!(
            name.strip_prefix("COM").or_else(|| name.strip_prefix("LPT")),
            Some(number) if matches!(number.as_bytes(), [b'1'..=b'9'])
        )
}

/// Whether the folder `root` takes two names that differ only in capital letters for the same one (Windows and macOS,
/// but for folders set otherwise): asked of it with a file of its own.
fn ignores_case(root: &Path) -> bool {
    let [probe, other] = ["disccraft-case.part", "DISCCRAFT-CASE.part"].map(|name| root.join(name));
    let new = !root.exists();
    let made = std::fs::create_dir_all(root).and_then(|()| std::fs::write(&probe, b""));
    let same = made.is_ok() && other.exists();
    let _ = std::fs::remove_file(&probe);
    if new {
        let _ = std::fs::remove_dir(root);
    }
    same
}

/// Two of `files` whose paths differ only in capital letters.
fn same_but_case(files: &[DiscFile]) -> Option<(&str, &str)> {
    let mut seen: HashMap<String, &str> = HashMap::with_capacity(files.len());
    files.iter().find_map(|file| {
        seen.insert(file.path.to_lowercase(), &file.path)
            .map(|first| (first, file.path.as_str()))
    })
}

/// Where the image's file `path` goes in the folder `root`, when every name in it is one a folder can hold (an image
/// names its files as it likes: none takes a file out of the folder or writes over the drive's).
fn place_in(root: &Path, path: &str) -> Option<PathBuf> {
    let mut place = root.to_path_buf();
    for name in path.split('/') {
        let bad = name.is_empty()
            || name == "."
            || name == ".."
            || too_long(name)
            || (cfg!(windows) && is_device(name))
            || name.ends_with('.')
            || name.ends_with(' ')
            || name.chars().any(|c| {
                c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '\\' | '|' | '?' | '*')
            });
        if bad {
            return None;
        }
        place.push(name);
    }
    Some(place)
}

/// The time `seconds` after 1970 (before it, when negative).
fn system_time(seconds: i64) -> Option<std::time::SystemTime> {
    let apart = std::time::Duration::from_secs(seconds.unsigned_abs());
    if seconds < 0 {
        std::time::UNIX_EPOCH.checked_sub(apart)
    } else {
        std::time::UNIX_EPOCH.checked_add(apart)
    }
}

/// Writes the image's file `file` to `to`, telling `copied` the bytes as they go. A file that fails part way goes.
fn copy_out(
    source: &ImageSource,
    file: &DiscFile,
    to: &Path,
    copied: &mut dyn FnMut(u64),
) -> Result<(), String> {
    let mut write = || -> Result<(), String> {
        let mut out = std::io::BufWriter::new(
            std::fs::File::create(to).map_err(|e| format!("{}: {e}", to.display()))?,
        );
        let mut offset = 0_u64;
        while offset < file.size {
            stop_before_step()?;
            let data = file
                .read(source, offset, CHUNK)
                .map_err(|e| format!("{}: {e}", file.path))?;
            if data.is_empty() {
                return Err(format!("{}: the image ends inside it", file.path));
            }
            out.write_all(&data)
                .map_err(|e| format!("{}: {e}", to.display()))?;
            let len = u64::try_from(data.len()).unwrap_or(u64::MAX);
            offset = offset.saturating_add(len);
            copied(len);
        }
        out.flush().map_err(|e| format!("{}: {e}", to.display()))?;
        // M6.902: the date the image gives it; a file system that cannot hold it keeps today's.
        if let Some(modified) = file.modified.and_then(system_time) {
            let _ = out.get_ref().set_modified(modified);
        }
        Ok(())
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(to);
    })
}

/// The disc folder of the image `image` at `root`: its files and folders taken out, the disc's own folders an earlier
/// build left there taken away first. The folders a Blu-ray's `BDMV` has are made as a build makes them, though the
/// image has none of them.
fn folder_from_image(
    kind: DiscKind,
    image: &Path,
    root: &Path,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<BuildReport, String> {
    let (source, Listing { files, folders }) = image_files(kind, image)?;
    let image_at = from_root(image);
    if own_names(kind)
        .iter()
        .any(|name| image_at.starts_with(from_root(&root.join(name))))
    {
        return Err(format!(
            "{}: the image is inside the disc folder it would be taken out to; choose another place",
            image.display()
        ));
    }
    let place = |path: &str| {
        place_in(root, path).ok_or_else(|| {
            format!(
                "{}: \"{path}\" is a name a folder cannot hold",
                image.display()
            )
        })
    };
    let mut plan = Vec::with_capacity(files.len());
    for file in &files {
        plan.push((place(&file.path)?, file));
    }
    // M6.903: one of them would be written over the other.
    if let Some((first, second)) = same_but_case(&files)
        && ignores_case(root)
    {
        return Err(format!(
            "{}: \"{first}\" and \"{second}\" differ only in capital letters, and a folder here can hold only one of \
             them",
            image.display()
        ));
    }
    // M6.791: the folders without files too (they were left out).
    let folders = folders
        .iter()
        .map(|folder| place(folder))
        .collect::<Result<Vec<PathBuf>, String>>()?;
    for name in own_names(kind) {
        let _ = std::fs::remove_dir_all(root.join(name));
    }
    for dir in std::iter::once(root).chain(folders.iter().map(PathBuf::as_path)) {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let total = files
        .iter()
        .fold(0_u64, |sum, file| sum.saturating_add(file.size));
    let mut done = 0_u64;
    progress(STEP_FILES, 0.0);
    let taken_out = plan.iter().try_for_each(|(place, file)| {
        if let Some(parent) = place.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        copy_out(&source, file, place, &mut |len| {
            done = done.saturating_add(len);
            // `as` is close enough for a bar.
            progress(STEP_FILES, (done as f64 / total.max(1) as f64) as f32);
        })
    });
    if let Err(error) = taken_out {
        unfinish_folder(root, kind);
        return Err(error);
    }
    if kind == DiscKind::BluRay {
        for dir in BD_FOLDERS {
            let _ = std::fs::create_dir_all(root.join(dir));
        }
    }
    progress(STEP_FILES, 1.0);
    Ok(report(root, total, None))
}

/// Copies `from` to `to` a chunk at a time (stopped as a build is), saying how far as [`STEP_IMAGE`].
fn copy_image(from: &Path, to: &Path, progress: &mut dyn FnMut(&str, f32)) -> Result<(), String> {
    let total = std::fs::metadata(from)
        .map_err(|e| format!("{}: {e}", from.display()))?
        .len();
    let mut input = std::fs::File::open(from).map_err(|e| format!("{}: {e}", from.display()))?;
    let mut output = std::fs::File::create(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut buffer = vec![0_u8; CHUNK];
    let mut done = 0_u64;
    loop {
        stop_before_step()?;
        let read = input
            .read(&mut buffer)
            .map_err(|e| format!("{}: {e}", from.display()))?;
        let Some(chunk) = buffer.get(..read).filter(|chunk| !chunk.is_empty()) else {
            break;
        };
        output
            .write_all(chunk)
            .map_err(|e| format!("{}: {e}", to.display()))?;
        done = done.saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
        // `as` is close enough for a bar.
        progress(STEP_IMAGE, (done as f64 / total.max(1) as f64) as f32);
    }
    output.flush().map_err(|e| format!("{}: {e}", to.display()))
}

/// Makes the folder `dir`, whose MAIN.DAT is a DVD image of `sectors` with `layer_break`, a DDP image; what fails
/// leaves nothing of one.
fn finish_ddp(
    dir: &Path,
    sectors: u32,
    layer_break: Option<LayerBreak>,
) -> Result<BuildReport, String> {
    let layout = disccraft_ddp::Layout {
        sectors,
        layer_break: layer_break.as_ref().map(|found| found.sector),
    };
    let main_sectors = layout
        .main_sectors()
        .and_then(|main_sectors| disccraft_ddp::finish(dir, &layout).map(|()| main_sectors))
        .map_err(|error| error.to_string())
        .inspect_err(|_| clear_ddp(dir))?;
    Ok(report(
        dir,
        u64::from(main_sectors) * disccraft_ddp::SECTOR_BYTES,
        layer_break,
    ))
}

/// The DDP image of the DVD folder `folder` in `dir` (its layer break noted beside it, as a build notes it).
fn ddp_from_folder(
    project: &Project,
    folder: &DiscFolder,
    dir: &Path,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<BuildReport, String> {
    check_outside(dir, folder)?;
    let content = volume_content(folder)?;
    let name = ddp_name(dir);
    progress(STEP_IMAGE, 0.0);
    stop_before_step()?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    clear_ddp(dir);
    let (sectors, layer_break) = dvd_image(
        folder,
        (&content, &disc_label(project, name)),
        &dir.join(disccraft_ddp::MAIN_FILE),
        &layer_break_note(dir, name),
    )
    .inspect_err(|_| clear_ddp(dir))?;
    let report = finish_ddp(dir, sectors, layer_break)?;
    progress(STEP_IMAGE, 1.0);
    Ok(report)
}

/// The DDP image of the DVD image `image` in `dir`. One past a layer needs its layer break: the one the project keeps
/// for the image it built, else the note beside it.
fn ddp_from_image(
    project: &Project,
    image: &Path,
    dir: &Path,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<BuildReport, String> {
    image_files(DiscKind::Dvd, image)?;
    if from_root(image).starts_with(from_root(dir)) {
        return Err(format!(
            "{}: the image is inside the DDP folder it would be made in; choose another place",
            image.display()
        ));
    }
    let bytes = std::fs::metadata(image)
        .map_err(|e| format!("{}: {e}", image.display()))?
        .len();
    let sectors = u32::try_from(bytes / 2048)
        .ok()
        .filter(|sectors| *sectors > 0 && bytes % 2048 == 0)
        .ok_or_else(|| {
            format!(
                "{}: not whole 2048-byte sectors, so it is no disc image",
                image.display()
            )
        })?;
    let layer_break = if sectors > SINGLE_LAYER_SECTORS {
        let sector = crate::layer_break_for(project, image).ok_or_else(|| {
            format!(
                "{}: the image is larger than one layer, but its layer break is not known (DiscCraft writes it beside the images it builds: name.layerbreak.txt)",
                image.display()
            )
        })?;
        Some(LayerBreak {
            sector,
            total_sectors: sectors,
            manual: false,
            place: None,
            requested_90k: None,
        })
    } else {
        None
    };
    progress(STEP_IMAGE, 0.0);
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    clear_ddp(dir);
    copy_image(image, &dir.join(disccraft_ddp::MAIN_FILE), progress)
        .inspect_err(|_| clear_ddp(dir))?;
    let report = finish_ddp(dir, sectors, layer_break)?;
    progress(STEP_IMAGE, 1.0);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::{DiscFolder, disc_folder, place_in, volume_content};
    use disccraft_project::DiscKind;
    use disccraft_test_support::TempDir;
    use std::error::Error;
    use std::path::Path;

    #[test]
    fn a_name_that_leaves_the_folder_is_not_taken_out() {
        let root = Path::new("out");
        assert_eq!(
            place_in(root, "VIDEO_TS/VTS_01_1.VOB"),
            Some(root.join("VIDEO_TS").join("VTS_01_1.VOB"))
        );
        for bad in [
            "../evil.txt",
            "VIDEO_TS/../../evil",
            "/root",
            "a//b",
            "C:x",
            "a\\..\\b",
            "name.",
            "name ",
            "tab\there",
        ] {
            assert_eq!(place_in(root, bad), None, "{bad}");
        }
    }

    #[test]
    fn a_disc_folder_is_found_from_it_or_its_own_folder() -> Result<(), Box<dyn Error>> {
        let dir = TempDir::new("source-folder")?;
        let disc = dir.path().join("disc");
        std::fs::create_dir_all(disc.join("video_ts"))?;
        for chosen in [disc.clone(), disc.join("video_ts")] {
            let found = disc_folder(DiscKind::Dvd, &chosen)?;
            assert_eq!(found.root, disc);
            assert!(!found.volume);
        }
        let error = disc_folder(DiscKind::BluRay, &disc)
            .err()
            .ok_or("no BDMV")?;
        assert!(error.contains("no BDMV folder"), "{error}");
        Ok(())
    }

    /// A drive's files beside its disc folders go on the disc made from it, not the drive's own; a folder's do not.
    #[test]
    fn a_drives_other_files_go_on_its_disc() -> Result<(), Box<dyn Error>> {
        let dir = TempDir::new("source-volume")?;
        let root = dir.path().to_path_buf();
        for folder in [
            "VIDEO_TS",
            "AUDIO_TS",
            "System Volume Information",
            "Extras/Nothing yet",
        ] {
            std::fs::create_dir_all(root.join(folder))?;
        }
        std::fs::write(root.join("System Volume Information").join("x"), b"x")?;
        std::fs::write(root.join("Extras").join("a.txt"), b"a")?;
        std::fs::write(root.join("Read me.txt"), b"r")?;
        let drive = DiscFolder {
            kind: DiscKind::Dvd,
            main: root.join("VIDEO_TS"),
            root: root.clone(),
            volume: true,
        };
        let content = volume_content(&drive)?;
        let mut paths: Vec<String> = content.files.into_iter().map(|file| file.path).collect();
        paths.sort();
        assert_eq!(paths, ["Extras/a.txt", "Read me.txt"]);
        // M6.791: with its folders, those without files too.
        assert_eq!(content.folders, ["Extras", "Extras/Nothing yet"]);
        let folder = DiscFolder {
            volume: false,
            ..drive
        };
        let content = volume_content(&folder)?;
        assert!(content.files.is_empty() && content.folders.is_empty());
        Ok(())
    }
}
