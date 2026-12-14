//! M6.886: the files DiscCraft makes for a project (the subtitles and sound taken out of videos and discs, the menu
//! files and pictures for the other apps). They are kept beside the project file; before the project has one, in the
//! computer's temporary folder, which the system empties as it likes. When the project is saved, they come along.
//!
//! M6.968: in the temporary folder each session has a folder of its own, `DiscCraft/unsaved-…`, which goes when the
//! project is closed or DiscCraft quits: what is beside the project by then, and what a project let go unsaved no
//! longer needs. What another app saved there and the project does not have stays (M6.1015: the subtitles and sound
//! too). The folder's list is locked while its DiscCraft runs, so no other one takes it for a left-over; one left
//! behind by a crash goes at a later start ([`clean_up`]), unless an autosaved copy still names it.

use disccraft_project::Project;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The folders of such files beside a project file end in these, and are named so in the temporary folder.
const SUBTITLES: &str = "subtitles";
const MENUS: &str = "menus";

/// What the name of a session's folder starts with.
const RUN: &str = "unsaved-";
/// The list in it: what DiscCraft made there (`made`, with the file's time and size then), what it is still taking out
/// of a disc (`making`), and what a saved project still uses there (`kept`).
const LIST: &str = "files.txt";
const MADE: &str = "made";
const MAKING: &str = "making";
const KEPT: &str = "kept";
/// What the name of a file that is being written ends in.
const PART: &str = ".part";
/// The most of a list that is read.
const MOST_LIST: u64 = 4 << 20;
/// How long a left-over folder is left alone (another app may still have a file of it open).
const LEFT_ALONE: Duration = Duration::from_secs(24 * 60 * 60);
/// The largest EffectCraft project whose paths are changed.
const MOST_COMPOSITION: u64 = 256 << 20;

/// The most files of one name a folder is searched for a free name.
const MOST_SAME_NAMES: u32 = 10_000;

/// Where the files of projects that were not saved yet are, under the system's temporary folder.
fn temporary_root() -> PathBuf {
    disccraft_project::temporary_folder().join("DiscCraft")
}

fn folder_of(project: &Path, kind: &str) -> PathBuf {
    let stem = project
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("project");
    project
        .parent()
        .unwrap_or(Path::new("."))
        .join(format!("{stem}.{kind}"))
}

/// Where the subtitles and the sound taken out of video files and discs are kept (M6.422) for the project file
/// `project`: `<project>.subtitles` beside it. (`disccraft-cli mcp` checks it against its write roots before a
/// command that may write there, M9.79.)
pub fn subtitle_folder_of(project: &Path) -> PathBuf {
    folder_of(project, SUBTITLES)
}

/// Where the files made for the other apps are kept (a menu's PSD, an EffectCraft project, a picture of the Library):
/// `<project>.menus` beside the project file.
fn menu_folder_of(project: &Path) -> PathBuf {
    folder_of(project, MENUS)
}

/// The same path, however it is written (Windows' short names).
fn real(path: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(path).ok()
}

/// The kind of the temporary folder `file` is in, and the session's folder that one is in (`None`: the folder all
/// sessions shared before M6.968); `None` when it is in none.
fn temporary(file: &Path) -> Option<(&'static str, Option<PathBuf>)> {
    let folder = file.parent()?;
    let kind = [SUBTITLES, MENUS]
        .into_iter()
        .find(|kind| folder.file_name().is_some_and(|name| name == *kind))?;
    let parent = folder.parent()?;
    let (found, root) = (real(parent)?, real(&temporary_root())?);
    if found == root {
        return Some((kind, None));
    }
    let name = parent.file_name()?.to_str()?;
    (found.parent()? == root && name.starts_with(RUN)).then(|| (kind, Some(parent.to_path_buf())))
}

/// A file's time and size: another one when it was written again.
type Stamp = (u128, u64);

fn stamp(path: &Path) -> Option<Stamp> {
    let metadata = std::fs::metadata(path).ok()?;
    let time = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((time.as_nanos(), metadata.len()))
}

/// Whether two files hold the same.
fn same_contents(one: &Path, other: &Path) -> bool {
    let compare = || -> std::io::Result<bool> {
        let (mut one, mut other) = (File::open(one)?, File::open(other)?);
        if one.metadata()?.len() != other.metadata()?.len() {
            return Ok(false);
        }
        let (mut a, mut b) = (vec![0_u8; 1 << 20], vec![0_u8; 1 << 20]);
        loop {
            let read = one.read(&mut a)?;
            let (Some(a), Some(b)) = (a.get(..read), b.get_mut(..read)) else {
                return Ok(false);
            };
            if read == 0 {
                return Ok(true);
            }
            other.read_exact(b)?;
            if a != b {
                return Ok(false);
            }
        }
    };
    compare().unwrap_or(false)
}

/// The folder a session keeps the files of its project in until that has a file.
#[derive(Debug)]
struct RunFolder {
    folder: PathBuf,
    /// Its list, locked as long as the session has the folder; `None` when it could not be made (the folder is then
    /// left as it is).
    list: Option<File>,
}

impl RunFolder {
    /// A new one. Where none can be made, writing the first file into it says why.
    fn make() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = temporary_root();
        let _ = std::fs::create_dir_all(&root);
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        loop {
            let number = NEXT.fetch_add(1, Ordering::Relaxed);
            let folder = root.join(format!("{RUN}{:x}-{time:x}-{number}", std::process::id()));
            match std::fs::create_dir(&folder) {
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => return Self { folder, list: None },
                Ok(()) => {}
            }
            let list = File::options()
                .read(true)
                .append(true)
                .create_new(true)
                .open(folder.join(LIST))
                .ok()
                .filter(|list| list.try_lock().is_ok());
            return Self { folder, list };
        }
    }

    /// A left-over one; `None` when it has no list (it is kept for a project) or its DiscCraft still runs.
    fn take(folder: &Path) -> Option<Self> {
        let list = File::options()
            .read(true)
            .append(true)
            .open(folder.join(LIST))
            .ok()?;
        list.try_lock().ok()?;
        Some(Self {
            folder: folder.to_path_buf(),
            list: Some(list),
        })
    }

    /// `kind/name` of a file of this folder.
    fn name_of(&self, file: &Path) -> Option<String> {
        let mut parts = file.strip_prefix(&self.folder).ok()?.components();
        let (kind, name) = (parts.next()?, parts.next()?);
        let name = format!(
            "{}/{}",
            kind.as_os_str().to_string_lossy(),
            name.as_os_str().to_string_lossy()
        );
        (parts.next().is_none() && !name.contains(['\n', '\r'])).then_some(name)
    }

    fn write(&self, line: &str) {
        if let Some(mut list) = self.list.as_ref() {
            // A line that cannot be written leaves a file behind, no more.
            let _ = list.write_all(format!("{line}\n").as_bytes());
        }
    }

    /// DiscCraft made `file` as it is now, and what goes with it.
    fn made(&self, file: &Path) {
        for file in together(file) {
            if let (Some(name), Some((time, size))) = (self.name_of(&file), stamp(&file)) {
                self.write(&format!("{MADE}\t{time}\t{size}\t{name}"));
            }
        }
    }

    /// DiscCraft will make `file`.
    fn making(&self, file: &Path) {
        if let Some(name) = self.name_of(file) {
            self.write(&format!("{MAKING}\t{name}"));
        }
    }

    /// A saved project uses `file` where it is.
    fn kept(&self, file: &Path) {
        if let Some(name) = self.name_of(file) {
            self.write(&format!("{KEPT}\t{name}"));
        }
    }

    fn read_list(&self) -> Option<String> {
        let mut list = self.list.as_ref()?;
        let _ = list.seek(SeekFrom::Start(0)).ok()?;
        let mut bytes = Vec::new();
        let _ = list.take(MOST_LIST).read_to_end(&mut bytes).ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Removes what is in the folder, and the folder when nothing stays: the files that are as DiscCraft made them, and
    /// those it did not finish. A file in `brought` goes when it is still as it was then, or the project's own holds
    /// the same. What a project uses and what another app saved stay.
    fn clear(mut self, brought: &[Brought]) {
        let Some(text) = self.read_list() else {
            return;
        };
        let Listed { made, making, kept } = listed(&text);
        let mut in_use = false;
        for kind in [SUBTITLES, MENUS] {
            let folder = self.folder.join(kind);
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries.flatten() {
                let file = entry.path();
                let Some(name) = self.name_of(&file) else {
                    continue;
                };
                let is_file = entry.file_type().is_ok_and(|kind| kind.is_file());
                if kept.contains(name.as_str()) || !is_file {
                    continue;
                }
                let now = stamp(&file);
                let goes = match brought.iter().find(|one| one.has(&file)) {
                    Some(one) => one.unchanged(&file, now),
                    None => match made.get(name.as_str()) {
                        Some(made) => now == Some(*made),
                        // Never finished, or never used.
                        None => {
                            making.contains(name.as_str())
                                || name
                                    .strip_suffix(PART)
                                    .is_some_and(|name| making.contains(name))
                        }
                    },
                };
                if goes {
                    in_use |= std::fs::remove_file(&file).is_err();
                }
            }
            // Only an empty folder goes.
            let _ = std::fs::remove_dir(&folder);
        }
        // What another program has open goes at a later start.
        if !in_use {
            self.list = None;
            let _ = std::fs::remove_file(self.folder.join(LIST));
            let _ = std::fs::remove_dir(&self.folder);
        }
    }
}

/// What a list ([`LIST`]) says.
#[derive(Default)]
struct Listed<'a> {
    /// The files DiscCraft made, with their stamps then.
    made: BTreeMap<&'a str, Stamp>,
    /// Those it began to make.
    making: BTreeSet<&'a str>,
    /// Those a project uses.
    kept: BTreeSet<&'a str>,
}

fn listed(text: &str) -> Listed<'_> {
    let mut found = Listed::default();
    for line in text.lines() {
        let mut fields = line.splitn(4, '\t');
        match (fields.next(), fields.next(), fields.next(), fields.next()) {
            (Some(MADE), Some(time), Some(size), Some(name)) => {
                if let (Ok(time), Ok(size)) = (time.parse(), size.parse()) {
                    let _ = found.made.insert(name, (time, size));
                }
            }
            (Some(MAKING), Some(name), ..) => {
                let _ = found.making.insert(name);
            }
            (Some(KEPT), Some(name), ..) => {
                let _ = found.kept.insert(name);
            }
            _ => {}
        }
    }
    found
}

/// The file itself, and the one that goes with it (the pictures of a VobSub's `.idx` are in the `.sub`).
fn together(file: &Path) -> Vec<PathBuf> {
    let mut files = vec![file.to_path_buf()];
    if file
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("idx"))
    {
        files.push(file.with_extension("sub"));
    }
    files
}

/// Puts `file` (and what goes with it) into `folder` too, under its own name or, when that is taken, one with a
/// number: the same file under another name where the file system can (no copy of hours of sound), else a copy.
/// Nothing is left behind when one of them cannot be put there.
fn put(file: &Path, folder: &Path) -> Option<PathBuf> {
    let files = together(file);
    let stem = file.file_stem()?.to_string_lossy().into_owned();
    std::fs::create_dir_all(folder).ok()?;
    for number in 1..MOST_SAME_NAMES {
        let name = if number == 1 {
            stem.clone()
        } else {
            format!("{stem}-{number}")
        };
        let target = |file: &Path| {
            let extension = file.extension().unwrap_or_default().to_string_lossy();
            folder.join(format!("{name}.{extension}"))
        };
        let targets: Vec<PathBuf> = files.iter().map(|file| target(file)).collect();
        if targets.iter().any(|target| target.exists()) {
            continue;
        }
        let all = files.iter().zip(&targets).all(|(file, target)| {
            std::fs::hard_link(file, target).is_ok()
                || (std::fs::copy(file, target).is_ok() && same_contents(file, target))
        });
        if all {
            return targets.into_iter().next();
        }
        for target in targets {
            let _ = std::fs::remove_file(target);
        }
        return None;
    }
    None
}

/// A file that came beside the project file when that was saved.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Brought {
    /// Where it was (another app may still have it open there), and where the project's own is.
    old: PathBuf,
    new: PathBuf,
    /// The old one's stamp when it was last carried over.
    stamp: Option<Stamp>,
    /// An EffectCraft project: the new one's stamp as it was written, with the paths of where its files are now.
    composition: Option<Stamp>,
}

impl Brought {
    fn new(old: &Path, new: PathBuf) -> Self {
        Self {
            old: old.to_path_buf(),
            new,
            stamp: stamp(old),
            composition: None,
        }
    }

    /// Whether `file` is the one that was brought, or went with it.
    fn has(&self, file: &Path) -> bool {
        together(&self.old).iter().any(|one| one == file)
    }

    /// Whether the project has what is in `file` ([`Self::has`]), whose stamp is `now`.
    fn unchanged(&self, file: &Path, now: Option<Stamp>) -> bool {
        if self.old == file {
            return self.stamp == now || same_contents(file, &self.new);
        }
        let extension = file.extension().unwrap_or_default();
        same_contents(file, &self.new.with_extension(extension))
    }
}

/// The files DiscCraft made for a session's project before that had a file.
#[derive(Debug, Default)]
pub(crate) struct OwnFiles {
    /// The session's folder, made when it is first needed.
    run: OnceLock<RunFolder>,
    /// The folders of the DiscCraft that crashed whose autosaved project this one is.
    adopted: Vec<RunFolder>,
    /// What came beside the project file.
    brought: Vec<Brought>,
    /// What the project saved last uses in the temporary folder, as it could not be put beside it.
    left_behind: Vec<PathBuf>,
    /// The files that are taken out of discs one after another (M6.1018): their names are given, whether they are there
    /// yet or not.
    making: BTreeSet<PathBuf>,
}

impl OwnFiles {
    /// Where the subtitles and sound taken out of videos and discs go.
    pub(crate) fn subtitle_folder(&self, project: Option<&Path>) -> PathBuf {
        match project {
            Some(project) => subtitle_folder_of(project),
            None => self.run.get_or_init(RunFolder::make).folder.join(SUBTITLES),
        }
    }

    /// Where the files made for the other apps go.
    pub(crate) fn menu_folder(&self, project: Option<&Path>) -> PathBuf {
        match project {
            Some(project) => menu_folder_of(project),
            None => self.run.get_or_init(RunFolder::make).folder.join(MENUS),
        }
    }

    fn folders(&self) -> impl Iterator<Item = &RunFolder> {
        self.run.get().into_iter().chain(&self.adopted)
    }

    /// DiscCraft made `file` (as it is now), so it may take it away again; nothing for a file beside the project.
    pub(crate) fn made(&self, file: &Path) {
        for folder in self.folders() {
            folder.made(file);
        }
    }

    /// DiscCraft will make `file`, which it may take away as long as it is not [`Self::made`].
    pub(crate) fn making(&mut self, file: &Path) {
        for folder in self.folders() {
            folder.making(file);
        }
        let _ = self.making.insert(file.to_path_buf());
    }

    /// Whether `file` is there or will be ([`Self::making`]).
    pub(crate) fn has(&self, file: &Path) -> bool {
        self.making.contains(file) || file.exists()
    }

    /// Takes over the folders of the files `project` uses: it is the autosaved copy of a DiscCraft that crashed.
    pub(crate) fn adopt(&mut self, project: &Project) {
        for file in files_of(project) {
            let Some((_, Some(folder))) = temporary(Path::new(file)) else {
                continue;
            };
            if !self.folders().any(|one| one.folder == folder)
                && let Some(taken) = RunFolder::take(&folder)
            {
                self.adopted.push(taken);
            }
        }
    }

    /// Puts the files of `project` that are in the temporary folder beside the project file `target`, and the
    /// EffectCraft projects made for its menus. Where each of the project's was and where it is now; one that cannot
    /// be put there stays where it is ([`Self::left_behind`]).
    pub(crate) fn bring(&mut self, project: &Project, target: &Path) -> Vec<(PathBuf, PathBuf)> {
        let mut brought: Vec<(PathBuf, PathBuf)> = Vec::new();
        self.left_behind.clear();
        for file in files_of(project).map(Path::new) {
            if brought.iter().any(|(old, _)| old == file) {
                continue;
            }
            let Some((kind, _)) = temporary(file).filter(|_| file.is_file()) else {
                continue;
            };
            match put(file, &folder_of(target, kind)) {
                Some(new) => {
                    disccraft_transcode::taken_out_too(file, &new);
                    self.brought.retain(|one| one.old != file);
                    self.brought.push(Brought::new(file, new.clone()));
                    brought.push((file.to_path_buf(), new));
                }
                None => {
                    self.left_behind.push(file.to_path_buf());
                    for folder in self.folders() {
                        folder.kept(file);
                    }
                }
            }
        }
        self.bring_compositions(target);
        brought
    }

    /// Where the file made at `path` (absolute) is for the project now: beside it, when a save brought it there.
    pub(crate) fn place_of<'a>(&'a self, path: &'a Path) -> &'a Path {
        let brought = self.brought.iter().find(|one| one.old == path);
        brought.map_or(path, |one| &one.new)
    }

    /// What the project uses in the temporary folder though it is saved.
    pub(crate) fn left_behind(&self) -> &[PathBuf] {
        &self.left_behind
    }

    /// Puts the EffectCraft projects made for the menus of a project without a file beside the project file `target`
    /// too, with the files they use and with their paths changed to where those are now; one saved in EffectCraft
    /// since is carried over again.
    fn bring_compositions(&mut self, target: &Path) {
        self.carry_compositions();
        let into = menu_folder_of(target);
        let menus: Vec<PathBuf> = self
            .folders()
            .map(|folder| folder.folder.join(MENUS))
            .collect();
        for folder in menus {
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            let mut files: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
            files.sort();
            for file in &files {
                let composition = file
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("ecproj"));
                if !composition || self.brought.iter().any(|one| one.old == *file) {
                    continue;
                }
                let Some(text) = read_composition(file) else {
                    continue;
                };
                for used in &files {
                    if used != file
                        && text.contains(&in_json(used))
                        && !self.brought.iter().any(|one| one.old == *used)
                        && let Some(new) = put(used, &into)
                    {
                        self.brought.push(Brought::new(used, new));
                    }
                }
                // Put there for its name; then a file of its own, with other paths.
                let Some(new) = put(file, &into) else {
                    continue;
                };
                let mut one = Brought::new(file, new);
                if std::fs::remove_file(&one.new).is_ok() && self.write_composition(&one, &text) {
                    one.composition = stamp(&one.new);
                    self.brought.push(one);
                }
            }
        }
    }

    /// Writes the EffectCraft project `one` beside the project: `text` with the paths of where its files are now.
    fn write_composition(&self, one: &Brought, text: &str) -> bool {
        let (Some(from), Some(to)) = (one.old.parent(), one.new.parent()) else {
            return false;
        };
        let mut text = text.to_owned();
        for file in &self.brought {
            text = text.replace(
                &format!("\"{}\"", in_json(&file.old)),
                &format!("\"{}\"", in_json(&file.new)),
            );
        }
        // What is not there yet: the movie it will render.
        let inside = |folder: &Path| {
            let path = in_json(&folder.join("x"));
            path.strip_suffix('x').map(str::to_owned).unwrap_or(path)
        };
        let text = text.replace(&inside(from), &inside(to));
        std::fs::write(&one.new, text).is_ok()
    }

    /// Carries over the EffectCraft projects that were saved where EffectCraft has them open since they were brought,
    /// unless the project's own was changed too.
    fn carry_compositions(&mut self) {
        for index in 0..self.brought.len() {
            let Some(one) = self.brought.get(index) else {
                continue;
            };
            let now = stamp(&one.old);
            if one.composition.is_none()
                || now.is_none()
                || now == one.stamp
                || stamp(&one.new) != one.composition
            {
                continue;
            }
            let carried =
                read_composition(&one.old).is_some_and(|text| self.write_composition(one, &text));
            let written = stamp(&one.new);
            if carried && let Some(one) = self.brought.get_mut(index) {
                one.stamp = now;
                one.composition = written;
            }
        }
    }

    /// The project's own file for the one an app has open at `path`, the app's changes copied into it
    /// ([`Self::bring`] made the two one file where it could: an app that saves by putting a new file in its place
    /// parts them). `path` itself when it was not brought.
    pub(crate) fn edited_outside(&self, path: &Path) -> PathBuf {
        let Some(one) = self.brought.iter().find(|one| one.old == path) else {
            return path.to_path_buf();
        };
        // Still one file, or the same: nothing to copy (and copying a file onto itself would empty it).
        if same_contents(path, &one.new) || std::fs::copy(path, &one.new).is_ok() {
            return one.new.clone();
        }
        path.to_path_buf()
    }
}

/// The session's folders go with the project: when it is closed or replaced, and when DiscCraft quits.
impl Drop for OwnFiles {
    fn drop(&mut self) {
        // A crash: the autosaved copy of the project still needs the files.
        if std::thread::panicking() {
            return;
        }
        self.carry_compositions();
        for folder in self.run.take().into_iter().chain(self.adopted.drain(..)) {
            folder.clear(&self.brought);
        }
    }
}

/// An EffectCraft project's text (JSON).
fn read_composition(file: &Path) -> Option<String> {
    let size = std::fs::metadata(file).ok()?.len();
    (size <= MOST_COMPOSITION)
        .then(|| std::fs::read_to_string(file).ok())
        .flatten()
}

/// A path as it stands between the quotes of a JSON string.
fn in_json(path: &Path) -> String {
    let quoted = serde_json::Value::from(path.to_string_lossy().into_owned()).to_string();
    let inner = quoted
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'));
    inner.map(str::to_owned).unwrap_or_default()
}

/// The paths of the files a project uses that may be DiscCraft's own.
fn files_of(project: &Project) -> impl Iterator<Item = &str> {
    project
        .assets
        .values()
        .map(|asset| asset.path.as_str())
        .chain(project.settings.disc_label.as_deref())
}

/// Removes what a DiscCraft that did not end as it should left in the temporary folder a day ago or earlier, except
/// the folders whose name is `needed` (an autosaved copy of a project uses them).
pub fn clean_up(needed: &dyn Fn(&str) -> bool) {
    clean_up_before(SystemTime::now().checked_sub(LEFT_ALONE), needed);
}

fn clean_up_before(time: Option<SystemTime>, needed: &dyn Fn(&str) -> bool) {
    let (Some(time), Ok(entries)) = (time, std::fs::read_dir(temporary_root())) else {
        return;
    };
    for entry in entries.flatten() {
        let (folder, name) = (entry.path(), entry.file_name());
        let Some(name) = name.to_str().filter(|name| name.starts_with(RUN)) else {
            continue;
        };
        let old = std::fs::metadata(folder.join(LIST))
            .and_then(|list| list.modified())
            .is_ok_and(|modified| modified < time);
        if old
            && !needed(name)
            && let Some(left) = RunFolder::take(&folder)
        {
            left.clear(&[]);
        }
    }
}

/// Points `project` at the files where they are now.
pub(crate) fn point(project: &mut Project, brought: &[(PathBuf, PathBuf)]) {
    if brought.is_empty() {
        return;
    }
    let paths = project
        .assets
        .values_mut()
        .map(|asset| &mut asset.path)
        .chain(project.settings.disc_label.as_mut());
    for path in paths {
        if let Some((_, new)) = brought.iter().find(|(old, _)| old == Path::new(path)) {
            *path = new.to_string_lossy().into_owned();
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::{LIST, RunFolder, clean_up_before, in_json, menu_folder_of, subtitle_folder_of};
    use crate::Session;
    use disccraft_test_support::TempDir;
    use serde_json::json;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime};

    /// A file of a session's temporary folder, made by DiscCraft.
    fn made(session: &Session, folder: PathBuf, name: &str, text: &str) -> PathBuf {
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(name);
        std::fs::write(&file, text).unwrap();
        session.made_file(&file);
        file
    }

    fn import(session: &mut Session, file: &Path) {
        session
            .execute("asset.import", &json!({ "path": file }))
            .unwrap();
    }

    fn paths(session: &Session) -> Vec<PathBuf> {
        let assets = session.project.assets.values();
        assets.map(|asset| PathBuf::from(&asset.path)).collect()
    }

    /// The session's temporary folder.
    fn run_of(session: &Session) -> PathBuf {
        session.menu_folder().parent().unwrap().to_path_buf()
    }

    /// M6.886: what was made for a project before it was saved is beside it once it is, in every state to undo to
    /// too, and the project opened again finds it. M6.968: the temporary folder is gone once the project is closed.
    #[test]
    fn files_made_before_the_first_save_come_along() {
        let dir = TempDir::new("own-files").unwrap();
        let mut session = Session::new();
        let (subtitles, menus) = (session.subtitle_folder(), session.menu_folder());
        let run = run_of(&session);
        let temporary = [
            made(
                &session,
                subtitles.clone(),
                "film.srt",
                "1\n00:00:01,000 --> 00:00:02,000\nText\n",
            ),
            made(
                &session,
                subtitles.clone(),
                "film.idx",
                "# VobSub index file, v7\n",
            ),
            made(&session, subtitles, "film.sub", "pictures"),
            made(&session, menus, "film.png", "\u{89}PNG\r\n"),
        ];
        let own = dir.join("own.png");
        std::fs::write(&own, "\u{89}PNG\r\n").unwrap();
        // A file of the first one's name is there already.
        let project = dir.join("disc.dcproj");
        let beside = subtitle_folder_of(&project);
        std::fs::create_dir_all(&beside).unwrap();
        std::fs::write(beside.join("film.srt"), "another").unwrap();

        for file in [&temporary[0], &temporary[1], &temporary[3], &own] {
            import(&mut session, file);
        }
        session.save(Some(&project)).unwrap();
        assert!(session.left_behind().is_empty());
        let expected = [
            beside.join("film-2.srt"),
            beside.join("film.idx"),
            menu_folder_of(&project).join("film.png"),
            own,
        ];
        assert_eq!(paths(&session), expected);
        assert!(expected.iter().all(|file| file.is_file()));
        // Another app may have one open: they stay while the project is.
        assert!(temporary.iter().all(|file| file.is_file()));
        session.undo().unwrap();
        assert_eq!(paths(&session), expected[..3]);
        session.redo().unwrap();
        assert_eq!(paths(&session), expected);
        // Saved again, nothing is made twice.
        session.save(None).unwrap();
        assert_eq!(std::fs::read_dir(&beside).unwrap().count(), 4);

        drop(session);
        assert!(!run.exists(), "what came along is not left behind");
        assert_eq!(std::fs::read(beside.join("film.sub")).unwrap(), b"pictures");
        let reopened = Session::open(&project).unwrap();
        assert_eq!(paths(&reopened), expected);
        assert!(reopened.project.assets.values().all(|asset| !asset.offline));
    }

    /// M6.968: the temporary files of a project that is let go unsaved go with it, also when another project takes its
    /// place. What another app saved there that the project does not have stays.
    #[test]
    fn the_files_of_a_project_that_is_let_go_do_not_pile_up() {
        let mut session = Session::new();
        let run = run_of(&session);
        let sound = made(&session, session.subtitle_folder(), "film.dts", "sound");
        let _ = made(&session, session.menu_folder(), "Main.psd", "menu");
        import(&mut session, &sound);
        session.execute("file.new", &json!({})).unwrap();
        assert!(!run.exists());

        let run = run_of(&session);
        let _ = made(&session, session.menu_folder(), "Main.psd", "menu");
        let edited = made(&session, session.menu_folder(), "Scenes.psd", "menu");
        let copy = session.menu_folder().join("Scenes, red.psd");
        std::fs::write(&edited, "menu, edited in PhotoCraft").unwrap();
        std::fs::write(&copy, "saved there under another name").unwrap();
        session.release_files();
        let mut left: Vec<PathBuf> = std::fs::read_dir(run.join("menus"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        left.sort();
        assert_eq!(left, [copy, edited]);
        assert!(!run.join(LIST).exists(), "and is never looked at again");
        std::fs::remove_dir_all(&run).unwrap();
    }

    /// M6.968: what an app saves after the project was saved goes into the project's own file, and then the temporary
    /// one may go; a change the project has not taken in stays.
    #[test]
    fn a_file_an_app_still_has_open_is_taken_into_the_projects_own() {
        let dir = TempDir::new("own-files-edited").unwrap();
        let mut session = Session::new();
        let run = run_of(&session);
        let first = made(&session, session.menu_folder(), "Main.png", "first");
        let second = made(&session, session.menu_folder(), "Scenes.png", "first");
        import(&mut session, &first);
        import(&mut session, &second);
        session.save(Some(&dir.join("disc.dcproj"))).unwrap();
        let own = paths(&session);
        // Still one file.
        assert_eq!(session.edited_outside(&first), own[0]);
        assert_eq!(std::fs::read(&own[0]).unwrap(), b"first");
        // The app puts a new file in its place.
        for file in [&first, &second] {
            std::fs::remove_file(file).unwrap();
            std::fs::write(file, "edited").unwrap();
        }
        assert_eq!(session.edited_outside(&first), own[0]);
        assert_eq!(std::fs::read(&own[0]).unwrap(), b"edited");
        let other = dir.join("x.png");
        assert_eq!(session.edited_outside(&other), other);
        drop(session);
        assert!(!first.exists());
        assert_eq!(std::fs::read(&second).unwrap(), b"edited");
        assert_eq!(std::fs::read(&own[1]).unwrap(), b"first");
        std::fs::remove_dir_all(&run).unwrap();
    }

    /// M6.968: an EffectCraft project made for a menu before the first save comes along with the files it uses, and its
    /// paths lead to those; saved again in EffectCraft, it is carried over again.
    #[test]
    fn an_effectcraft_project_comes_along_with_its_paths() {
        let dir = TempDir::new("own-files-ecproj").unwrap();
        let mut session = Session::new();
        let run = run_of(&session);
        let menus = session.menu_folder();
        let psd = made(&session, menus.clone(), "Main.psd", "menu");
        let text = |folder: &Path, name: &str, more: &str| {
            format!(
                "{{\"footage\": \"{}\", \"output\": \"{}\", \"more\": \"{more}\"}}",
                in_json(&folder.join(name)),
                in_json(&folder.join("Main motion.mp4")),
            )
        };
        let composition = made(
            &session,
            menus.clone(),
            "Main.ecproj",
            &text(&menus, "Main.psd", ""),
        );
        // A file of the PSD's name is beside the project already.
        let project = dir.join("disc.dcproj");
        let beside = menu_folder_of(&project);
        std::fs::create_dir_all(&beside).unwrap();
        std::fs::write(beside.join("Main.psd"), "another").unwrap();
        session.save(Some(&project)).unwrap();
        let read = |name: &str| std::fs::read_to_string(beside.join(name)).unwrap();
        assert_eq!(read("Main.ecproj"), text(&beside, "Main-2.psd", ""));
        assert_eq!(read("Main-2.psd"), "menu");
        assert_eq!(
            std::fs::read_to_string(&composition).unwrap(),
            text(&menus, "Main.psd", ""),
            "the one EffectCraft has open is as it was"
        );
        // Saved in EffectCraft, then DiscCraft quits.
        std::fs::write(&composition, text(&menus, "Main.psd", "keyframes")).unwrap();
        drop(session);
        assert_eq!(
            read("Main.ecproj"),
            text(&beside, "Main-2.psd", "keyframes")
        );
        assert!(!psd.exists() && !run.exists());
    }

    /// M6.968: what a DiscCraft that crashed left goes at a later start, but not while a DiscCraft uses it, an
    /// autosaved copy names it, or a saved project uses a file that could not be put beside it. The autosaved
    /// project takes it over.
    #[test]
    fn what_a_crash_left_goes_later() {
        let later = SystemTime::now().checked_add(Duration::from_secs(60));
        let crashed = |name: &str| {
            let session = Session::new();
            let file = made(&session, session.subtitle_folder(), name, "sound");
            let run = run_of(&session);
            // As a crash leaves it: nothing is cleared, and the lock is gone.
            std::mem::forget(std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                move || {
                    let _session = session;
                    std::panic::resume_unwind(Box::new("crash"));
                },
            )));
            assert!(file.is_file());
            (file, run)
        };
        let ours = |run: &Path| {
            let name = run.file_name().unwrap().to_str().unwrap().to_owned();
            move |other: &str| other != name
        };
        // Not while its DiscCraft runs, nor today's.
        let running = Session::new();
        let run = run_of(&running);
        let file = made(&running, running.subtitle_folder(), "film.dts", "sound");
        clean_up_before(later, &ours(&run));
        assert!(file.is_file());
        drop(running);
        assert!(!run.exists());

        let (file, run) = crashed("film.dts");
        clean_up_before(
            SystemTime::now().checked_sub(Duration::from_secs(60)),
            &ours(&run),
        );
        assert!(file.is_file(), "another app may still have it open");
        clean_up_before(later, &|_| true);
        assert!(file.is_file(), "an autosaved copy needs it");

        // Recovered: it is this session's now, comes along at the save, and goes when DiscCraft quits.
        let dir = TempDir::new("own-files-recovered").unwrap();
        let mut project = disccraft_project::Project::default();
        let _ = project.add_asset(&file).unwrap();
        let mut recovered = Session::of(project, None);
        recovered.adopt_files();
        clean_up_before(later, &ours(&run));
        assert!(file.is_file());
        recovered.save(Some(&dir.join("disc.dcproj"))).unwrap();
        let own = paths(&recovered);
        assert!(own[0].starts_with(&dir) && own[0].is_file());
        drop(recovered);
        assert!(!run.exists());

        // One a saved project uses.
        let (file, run) = crashed("kept.dts");
        RunFolder::take(&run).unwrap().kept(&file);
        let (_, other) = crashed("left.dts");
        for run in [&run, &other] {
            clean_up_before(later, &ours(run));
        }
        assert!(file.is_file());
        assert!(!other.exists());
        std::fs::remove_dir_all(&run).unwrap();
    }

    /// M6.968: a file that cannot be put beside the project is told, and stays where the project uses it.
    #[test]
    fn a_file_that_cannot_come_along_stays() {
        let dir = TempDir::new("own-files-behind").unwrap();
        let mut session = Session::new();
        let run = run_of(&session);
        let file = made(&session, session.subtitle_folder(), "film.srt", "text");
        import(&mut session, &file);
        // A file stands where the folder would go.
        let project = dir.join("disc.dcproj");
        std::fs::write(subtitle_folder_of(&project), "in the way").unwrap();
        session.save(Some(&project)).unwrap();
        assert_eq!(session.left_behind(), std::slice::from_ref(&file));
        // M6.1059: and so does the command tell whoever saves with it.
        let saved = session.execute("file.save", &serde_json::json!({}));
        let behind = serde_json::json!([file]);
        assert_eq!(saved.unwrap().get("leftBehind"), Some(&behind));
        drop(session);
        assert!(file.is_file());
        assert_eq!(paths(&Session::open(&project).unwrap()), [file]);
        std::fs::remove_dir_all(&run).unwrap();
    }
}
