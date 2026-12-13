//! M6.886: the files DiscCraft makes for a project (the subtitles and sound taken out of videos and discs, the menu
//! files and pictures for the other apps). They are kept beside the project file; before the project has one, in the
//! computer's temporary folder, which the system empties as it likes. When the project is saved, they come along.

use disccraft_project::Project;
use std::path::{Path, PathBuf};

/// The folders of such files beside a project file end in these, and are named so in the temporary folder.
const SUBTITLES: &str = "subtitles";
const MENUS: &str = "menus";

/// The most files of one name a folder is searched for a free name.
const MOST_SAME_NAMES: u32 = 10_000;

fn folder_of(project: Option<&Path>, kind: &str) -> PathBuf {
    match project {
        Some(project) => {
            let stem = project
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("project");
            project
                .parent()
                .unwrap_or(Path::new("."))
                .join(format!("{stem}.{kind}"))
        }
        None => std::env::temp_dir().join("DiscCraft").join(kind),
    }
}

/// Where the subtitles and the sound taken out of video files and discs are kept (M6.422) for a session whose project
/// file is `project`: `<project>.subtitles` beside it, or a temporary folder before the project is saved.
/// (`disccraft-cli mcp` checks it against its write roots before a command that may write there, M9.79.)
pub fn subtitle_folder_of(project: Option<&Path>) -> PathBuf {
    folder_of(project, SUBTITLES)
}

/// Where the files made for the other apps are kept (a menu's PSD, an EffectCraft project, a picture of the Library):
/// `<project>.menus` beside the project file, or a temporary folder before the project is saved.
pub fn menu_folder_of(project: Option<&Path>) -> PathBuf {
    folder_of(project, MENUS)
}

/// The kind of the temporary folder `file` is in; `None` when it is in none.
fn temporary(file: &Path) -> Option<&'static str> {
    let folder = file.parent()?;
    let kind = [SUBTITLES, MENUS]
        .into_iter()
        .find(|kind| folder.file_name().is_some_and(|name| name == *kind))?;
    // The same folder may be written in two ways (Windows' short names).
    let real = |path: &Path| std::fs::canonicalize(path).ok();
    (real(folder)? == real(&folder_of(None, kind))?).then_some(kind)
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
            std::fs::hard_link(file, target).is_ok() || std::fs::copy(file, target).is_ok()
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

/// Puts the files of `project` that are in the temporary folder beside the project file `target`. Where each was and
/// where it is now; one that cannot be put there stays where it is.
pub(crate) fn bring(project: &Project, target: &Path) -> Vec<(PathBuf, PathBuf)> {
    let mut brought: Vec<(PathBuf, PathBuf)> = Vec::new();
    let files = project
        .assets
        .values()
        .map(|asset| asset.path.as_str())
        .chain(project.settings.disc_label.as_deref());
    for file in files.map(Path::new) {
        if brought.iter().any(|(old, _)| old == file) {
            continue;
        }
        if let Some(kind) = temporary(file)
            && file.is_file()
            && let Some(new) = put(file, &folder_of(Some(target), kind))
        {
            brought.push((file.to_path_buf(), new));
        }
    }
    brought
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

/// The project's own file for the one an app has open at `path`, the app's changes copied into it ([`bring`] made the
/// two one file where it could: an app that saves by putting a new file in its place parts them). `path` itself when
/// it was not brought.
pub(crate) fn edited_outside(brought: &[(PathBuf, PathBuf)], path: &Path) -> PathBuf {
    let Some((_, new)) = brought.iter().find(|(old, _)| old == path) else {
        return path.to_path_buf();
    };
    // Still one file: nothing to copy (and copying a file onto itself would empty it).
    let read = |path: &Path| std::fs::read(path).ok();
    if read(path) == read(new) || std::fs::copy(path, new).is_ok() {
        return new.clone();
    }
    path.to_path_buf()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::{edited_outside, menu_folder_of, subtitle_folder_of};
    use crate::Session;
    use disccraft_test_support::TempDir;
    use serde_json::json;
    use std::path::{Path, PathBuf};

    /// M6.886: what was made for a project before it was saved is beside it once it is, in every state to undo to
    /// too, and the project opened again finds it when the temporary folder was emptied.
    #[test]
    fn files_made_before_the_first_save_come_along() {
        let dir = TempDir::new("own-files").unwrap();
        let name = |file: &str| format!("own-files-{}{file}", std::process::id());
        let (subtitles, menus) = (subtitle_folder_of(None), menu_folder_of(None));
        std::fs::create_dir_all(&subtitles).unwrap();
        std::fs::create_dir_all(&menus).unwrap();
        let temporary = [
            subtitles.join(name(".srt")),
            subtitles.join(name(".idx")),
            subtitles.join(name(".sub")),
            menus.join(name(".png")),
        ];
        std::fs::write(&temporary[0], "1\n00:00:01,000 --> 00:00:02,000\nText\n").unwrap();
        std::fs::write(&temporary[1], "# VobSub index file, v7\n").unwrap();
        std::fs::write(&temporary[2], [0_u8; 4]).unwrap();
        std::fs::write(&temporary[3], b"\x89PNG\r\n\x1a\n").unwrap();
        let own = dir.join("own.png");
        std::fs::write(&own, b"\x89PNG\r\n\x1a\n").unwrap();
        // A file of the first one's name is there already.
        let project = dir.join("disc.dcproj");
        let beside = subtitle_folder_of(Some(&project));
        std::fs::create_dir_all(&beside).unwrap();
        std::fs::write(beside.join(name(".srt")), "another").unwrap();

        let mut session = Session::new();
        for file in [&temporary[0], &temporary[1], &temporary[3], &own] {
            session
                .execute("asset.import", &json!({ "path": file }))
                .unwrap();
        }
        session.save(Some(&project)).unwrap();
        for file in &temporary {
            std::fs::remove_file(file).unwrap();
        }
        let expected = [
            beside.join(name("-2.srt")),
            beside.join(name(".idx")),
            menu_folder_of(Some(&project)).join(name(".png")),
            own,
        ];
        let paths = |session: &Session| -> Vec<PathBuf> {
            let assets = session.project.assets.values();
            assets.map(|asset| PathBuf::from(&asset.path)).collect()
        };
        assert_eq!(paths(&session), expected);
        assert!(beside.join(name(".sub")).is_file());
        assert!(expected.iter().all(|file| file.is_file()));
        session.undo().unwrap();
        assert_eq!(paths(&session), expected[..3]);
        session.redo().unwrap();
        assert_eq!(paths(&session), expected);
        let reopened = Session::open(&project).unwrap();
        assert_eq!(paths(&reopened), expected);
        assert!(reopened.project.assets.values().all(|asset| !asset.offline));
        // Saved again, nothing is made twice.
        session.save(None).unwrap();
        assert_eq!(std::fs::read_dir(Path::new(&beside)).unwrap().count(), 4);
    }

    /// M6.886: what an app saves in the file it had open before the project was saved is taken into the project's own.
    #[test]
    fn a_file_an_app_still_has_open_is_taken_into_the_projects_own() {
        let dir = TempDir::new("own-files-edited").unwrap();
        let (old, new, other) = (dir.join("old.psd"), dir.join("new.psd"), dir.join("x.psd"));
        std::fs::write(&old, "first").unwrap();
        std::fs::hard_link(&old, &new).unwrap();
        let brought = [(old.clone(), new.clone())];
        // Still one file.
        assert_eq!(edited_outside(&brought, &old), new);
        assert_eq!(std::fs::read(&new).unwrap(), b"first");
        // The app put a new file in its place.
        std::fs::remove_file(&old).unwrap();
        std::fs::write(&old, "second").unwrap();
        assert_eq!(edited_outside(&brought, &old), new);
        assert_eq!(std::fs::read(&new).unwrap(), b"second");
        assert_eq!(edited_outside(&brought, &other), other);
    }
}
