//! The folders `disccraft-cli mcp` may read and write (M9.79), as the Craft apps' rule for agent entry points asks:
//! the server does not start without `--automation-read-root` and `--automation-write-root`, and a command that would
//! read or write a file outside them is refused before it runs.
//!
//! The roots are craft-libs' `craft_mcp::roots::Roots` (paths made absolute, `..` and links resolved, compared
//! folder by folder; Windows device names, streams and other shares refused). Each command parameter that names a
//! file is listed in [`RULES`] with the access it needs, and is handed on as the path the check resolved, so a path
//! relative to the server's folder means the same file to the window behind `--bridge`. Beyond the parameters:
//!
//! - `file.open` reads the project first and refuses it when a file it refers to lies outside the read roots;
//! - `file.save` without a path writes the open project's own file, which must lie inside the write roots;
//! - the commands that may take subtitles out of a video into `<project>.subtitles` ([`SUBTITLE_WRITERS`]) need
//!   that folder inside the write roots once the project is saved (before that they go to the temporary folder);
//! - `asset.setPath` is refused with `others`: the files it finds by itself are named by no parameter;
//! - `flowchart.link` runs another command with that command's parameters, which are checked the same way.
//!
//! What lies outside: the program's own files (settings, caches, the temporary folder), and the files a Craft
//! document refers to inside itself (an EffectCraft project's media), which that app opens.

use craft_mcp::roots::{Access, Roots, display_path};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The option that names a folder the tools may read from (given once or more).
pub const READ_ROOT_OPTION: &str = "--automation-read-root";
/// The option that names a folder the tools may write to (given once or more).
pub const WRITE_ROOT_OPTION: &str = "--automation-write-root";

/// How a parameter holds its paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    /// A string (`null` or left out: no file).
    One,
    /// An array of strings.
    Many,
    /// A Blu-ray subtitle job: its `.sup` (`file`) and the clips it is taken from (`parts[].file`).
    Job,
}

/// A command parameter that names a file or folder, and the access the command needs to it.
#[derive(Clone, Copy, Debug)]
struct Rule {
    command: &'static str,
    key: &'static str,
    access: Access,
    shape: Shape,
}

const fn read(command: &'static str, key: &'static str) -> Rule {
    Rule {
        command,
        key,
        access: Access::Read,
        shape: Shape::One,
    }
}

const fn write(command: &'static str, key: &'static str) -> Rule {
    Rule {
        command,
        key,
        access: Access::Write,
        shape: Shape::One,
    }
}

/// Every command parameter that names a file or folder. A test checks that each command's parameters that look
/// like paths are here or in [`NOT_PATHS`].
const RULES: &[Rule] = &[
    // Projects.
    read("file.open", "path"),
    write("file.save", "path"),
    write("file.saveAs", "path"),
    // Media.
    read("asset.import", "path"),
    read("asset.setPath", "path"),
    read("asset.locateTranscoded", "video"),
    read("asset.locateTranscoded", "audio"),
    write("asset.saveFrame", "path"),
    read("asset.transcodeStatus", "path"),
    Rule {
        command: "timeline.import",
        key: "paths",
        access: Access::Read,
        shape: Shape::Many,
    },
    Rule {
        command: "slideshow.import",
        key: "paths",
        access: Access::Read,
        shape: Shape::Many,
    },
    // Other programs' and discs' files.
    read("timeline.importFilmCraftMarkers", "path"),
    read("filmcraft.sequences", "path"),
    read("bluray.playlists", "path"),
    read("timeline.importBluray", "path"),
    read("menu.importBluray", "path"),
    Rule {
        command: "timeline.addBluraySubtitle",
        key: "job",
        access: Access::Read,
        shape: Shape::Job,
    },
    // Colour sets.
    read("colorset.import", "path"),
    write("colorset.export", "path"),
    read("menucolorset.read", "path"),
    write("menucolorset.export", "path"),
    // The disc.
    read("disc.setRomContent", "path"),
    read("disc.setLabel", "path"),
    // Menus.
    read("menu.replace", "path"),
    read("menu.import", "path"),
    read("menu.applyPsd", "path"),
    read("menu.applyMotion", "path"),
    read("menu.placePsdButton", "path"),
    read("button.setSubpicture", "path"),
    // Subtitles.
    read("subtitle.readImageScript", "path"),
    read("subtitle.readImageScript", "folder"),
    read("subtitle.importImageScript", "path"),
    read("subtitle.importImageScript", "folder"),
    write("subtitle.exportSrt", "path"),
    // Preview and building.
    read("preview.open", "path"),
    write("build.start", "path"),
    write("build.start", "cache"),
    write("build.transcode", "path"),
    write("build.transcode", "cache"),
    write("build.revert", "path"),
    write("build.revert", "cache"),
];

/// Parameters whose names look like paths but are not (for the test that keeps [`RULES`] complete).
#[cfg(test)]
const NOT_PATHS: &[(&str, &str)] = &[
    // A project folder's id.
    ("project.renameFolder", "folder"),
    ("project.removeFolder", "folder"),
    ("project.moveToFolder", "folder"),
    // A video format, an asset id or a sound format.
    ("asset.fitsBluray", "video"),
    ("asset.setBlurayTranscode", "video"),
    ("disc.setBlurayVideo", "video"),
    ("menu.setBackground", "video"),
    ("asset.setTranscode", "audio"),
    // A stream number.
    ("button.setStreams", "audio"),
    ("preview.streams", "audio"),
];

/// The commands that may take subtitles out of a video file into `<project>.subtitles` beside the project.
const SUBTITLE_WRITERS: &[&str] = &[
    "timeline.import",
    "timeline.create",
    "timeline.importSourceSubtitles",
    "timeline.importBluray",
    "menu.importBluray",
];

/// The read and write roots, and the checks of commands against them.
#[derive(Clone, Debug)]
pub struct PathGuard {
    roots: Roots,
}

impl PathGuard {
    /// Roots from the folders given, both kinds required (each folder must exist).
    ///
    /// # Errors
    /// No read root or no write root, or a folder that does not exist or may not be used.
    pub fn new(read: &[PathBuf], write: &[PathBuf]) -> Result<Self, String> {
        let missing = |option: &str| {
            format!(
                "{option} <FOLDER> is required (once or more): the folders the tools may read or write"
            )
        };
        if read.is_empty() {
            return Err(missing(READ_ROOT_OPTION));
        }
        if write.is_empty() {
            return Err(missing(WRITE_ROOT_OPTION));
        }
        Roots::required(read, write)
            .map(|roots| Self { roots })
            .map_err(|error| error.to_string())
    }

    /// One line naming the roots, for the server's instructions.
    #[must_use]
    pub fn describe(&self) -> String {
        self.roots.describe()
    }

    /// `params` of `command` with each path checked and replaced by the path the check resolved; `project` gives
    /// the open project's file when a check needs it (asked at most once).
    ///
    /// # Errors
    /// Why the command may not run: a path outside the roots, a project that refers to one, or the project's own
    /// file or subtitle folder outside the write roots.
    pub(crate) fn check(
        &self,
        command: &str,
        params: &Value,
        project: &mut dyn FnMut() -> Result<Option<PathBuf>, String>,
    ) -> Result<Value, String> {
        let mut project_path = Lazy::new(project);
        self.check_command(command, params, &mut project_path, true)
    }

    fn check_command(
        &self,
        command: &str,
        params: &Value,
        project: &mut Lazy<'_>,
        outer: bool,
    ) -> Result<Value, String> {
        let mut params = params.clone();
        if command == "flowchart.link" && outer {
            return self.check_link(params, project);
        }
        for rule in RULES.iter().filter(|rule| rule.command == command) {
            if let Some(value) = params.get_mut(rule.key) {
                self.check_value(rule, value)?;
            }
        }
        if command == "file.open"
            && let Some(path) = params.get("path").and_then(Value::as_str)
        {
            self.check_references(Path::new(path))?;
        }
        if command == "asset.setPath" && params.get("others").and_then(Value::as_bool) == Some(true)
        {
            return Err("asset.setPath looks for no other files here (\"others\"): they may lie outside the read roots. Set each asset's path".to_owned());
        }
        if command == "file.save"
            && params.get("path").is_none_or(Value::is_null)
            && let Some(own) = project.get()?
        {
            self.check_path(&own, Access::Write, "the project's file")?;
        }
        if SUBTITLE_WRITERS.contains(&command)
            && let Some(own) = project.get()?
        {
            let folder = disccraft_engine::subtitle_folder_of(Some(own.as_path()));
            self.check_path(&folder, Access::Write, "the folder subtitles taken out of videos go to")
                .map_err(|error| {
                    format!("{error}. {command} may take subtitles out into it; save the project inside a write root first (file.saveAs)")
                })?;
        }
        Ok(params)
    }

    /// `flowchart.link`: the link command it runs, with that command's parameters checked.
    fn check_link(&self, mut params: Value, project: &mut Lazy<'_>) -> Result<Value, String> {
        let Some(inner) = params
            .get("command")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            return Ok(params);
        };
        if let Some(inner_params) = params.get_mut("params") {
            *inner_params = self.check_command(&inner, inner_params, project, false)?;
        } else {
            let checked = self.check_command(
                &inner,
                &Value::Object(serde_json::Map::new()),
                project,
                false,
            )?;
            if let Some(fields) = params.as_object_mut()
                && checked.as_object().is_some_and(|fields| !fields.is_empty())
            {
                fields.insert("params".to_owned(), checked);
            }
        }
        Ok(params)
    }

    /// One parameter's paths, checked and replaced in place.
    fn check_value(&self, rule: &Rule, value: &mut Value) -> Result<(), String> {
        let what = format!("{}'s {}", rule.command, rule.key);
        match rule.shape {
            Shape::One => self.replace(value, rule.access, &what),
            Shape::Many => match value {
                Value::Array(items) => items
                    .iter_mut()
                    .try_for_each(|item| self.replace(item, rule.access, &what)),
                _ => Ok(()),
            },
            Shape::Job => {
                if let Some(file) = value.get_mut("file") {
                    self.replace(file, rule.access, &what)?;
                }
                if let Some(Value::Array(parts)) = value.get_mut("parts") {
                    for part in parts {
                        if let Some(file) = part.get_mut("file") {
                            self.replace(file, Access::Read, &what)?;
                        }
                    }
                }
                Ok(())
            }
        }
    }

    /// A string path checked and replaced by its resolved form; anything else is left for the command to refuse.
    fn replace(&self, value: &mut Value, access: Access, what: &str) -> Result<(), String> {
        if let Value::String(text) = value {
            let resolved = self.check_path(Path::new(text.as_str()), access, what)?;
            *text = resolved.to_string_lossy().into_owned();
        }
        Ok(())
    }

    /// `path` resolved (without Windows' `\\?\`), when it may be used for `access`.
    fn check_path(&self, path: &Path, access: Access, what: &str) -> Result<PathBuf, String> {
        self.roots
            .check(path, access)
            .map(|resolved| display_path(&resolved))
            .map_err(|error| format!("{what}: {error}"))
    }

    /// The files the project at `path` refers to must lie inside the read roots. A project that cannot be read is
    /// left for `file.open` to report.
    fn check_references(&self, path: &Path) -> Result<(), String> {
        let Ok(project) = disccraft_project::load(path) else {
            return Ok(());
        };
        for reference in project.file_references() {
            self.check_path(
                Path::new(reference),
                Access::Read,
                "a file the project refers to",
            )
            .map_err(|error| {
                format!(
                    "{error}. Give its folder as {READ_ROOT_OPTION} too, or open another project"
                )
            })?;
        }
        Ok(())
    }
}

/// The open project's file, asked for when first needed.
struct Lazy<'a> {
    ask: &'a mut dyn FnMut() -> Result<Option<PathBuf>, String>,
    known: Option<Option<PathBuf>>,
}

impl<'a> Lazy<'a> {
    fn new(ask: &'a mut dyn FnMut() -> Result<Option<PathBuf>, String>) -> Self {
        Self { ask, known: None }
    }

    fn get(&mut self) -> Result<Option<PathBuf>, String> {
        if let Some(known) = &self.known {
            return Ok(known.clone());
        }
        let found = (self.ask)()?;
        self.known = Some(found.clone());
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use super::*;
    use serde_json::json;

    /// The parameter names in a command's description (`{"path": string, "cache"?: string}` → path, cache).
    fn keys(params: &str) -> Vec<&str> {
        let mut found = Vec::new();
        let mut rest = params;
        while let Some(start) = rest.find('"') {
            let after = &rest[start + 1..];
            let Some(end) = after.find('"') else {
                break;
            };
            let name = &after[..end];
            let tail = after[end + 1..].trim_start_matches('?').trim_start();
            if tail.starts_with(':') && name.chars().all(|c| c.is_ascii_alphanumeric()) {
                found.push(name);
            }
            rest = &after[end + 1..];
        }
        found
    }

    /// Names that would name a file or folder.
    const PATH_LIKE: &[&str] = &[
        "path",
        "paths",
        "file",
        "files",
        "folder",
        "dir",
        "directory",
        "cache",
        "video",
        "audio",
        "image",
        "job",
        "source",
        "out",
    ];

    #[test]
    fn every_parameter_that_may_name_a_file_is_checked() {
        let mut unlisted = Vec::new();
        for spec in disccraft_engine::commands() {
            for key in keys(spec.params) {
                if !PATH_LIKE.contains(&key) {
                    continue;
                }
                let ruled = RULES
                    .iter()
                    .any(|rule| rule.command == spec.id && rule.key == key);
                let not = NOT_PATHS.contains(&(spec.id, key));
                if !ruled && !not {
                    unlisted.push(format!("{} {key}", spec.id));
                }
            }
        }
        assert!(
            unlisted.is_empty(),
            "add these to RULES or NOT_PATHS: {unlisted:?}"
        );
        for rule in RULES {
            let spec = disccraft_engine::find_command(rule.command)
                .unwrap_or_else(|| panic!("{} is not a command", rule.command));
            assert!(
                keys(spec.params).contains(&rule.key),
                "{} {}",
                rule.command,
                rule.key
            );
        }
        for command in SUBTITLE_WRITERS {
            assert!(
                disccraft_engine::find_command(command).is_some(),
                "{command}"
            );
        }
    }

    /// A scratch folder with `read` and `write` inside it, and a file outside both.
    struct Folders {
        top: PathBuf,
        read: PathBuf,
        write: PathBuf,
        outside: PathBuf,
    }

    impl Folders {
        fn new(name: &str) -> Self {
            let top =
                std::env::temp_dir().join(format!("disccraft-roots-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&top);
            let read = top.join("read");
            let write = top.join("write");
            let outside = top.join("outside");
            for folder in [&read, &write, &outside] {
                std::fs::create_dir_all(folder).unwrap();
            }
            Self {
                read: std::fs::canonicalize(&read)
                    .map(|p| display_path(&p))
                    .unwrap(),
                write: std::fs::canonicalize(&write)
                    .map(|p| display_path(&p))
                    .unwrap(),
                outside: std::fs::canonicalize(&outside)
                    .map(|p| display_path(&p))
                    .unwrap(),
                top,
            }
        }

        fn guard(&self) -> PathGuard {
            PathGuard::new(
                std::slice::from_ref(&self.read),
                std::slice::from_ref(&self.write),
            )
            .unwrap()
        }
    }

    impl Drop for Folders {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.top);
        }
    }

    fn no_project() -> Result<Option<PathBuf>, String> {
        Ok(None)
    }

    #[test]
    fn both_kinds_of_root_are_required() {
        let folders = Folders::new("required");
        let one = std::slice::from_ref(&folders.read);
        assert!(
            PathGuard::new(&[], one)
                .unwrap_err()
                .contains(READ_ROOT_OPTION)
        );
        assert!(
            PathGuard::new(one, &[])
                .unwrap_err()
                .contains(WRITE_ROOT_OPTION)
        );
        assert!(PathGuard::new(&[folders.top.join("missing")], one).is_err());
        assert!(PathGuard::new(one, one).is_ok());
    }

    #[test]
    fn reads_and_writes_stay_inside_their_roots() {
        let folders = Folders::new("access");
        let guard = folders.guard();
        let inside = folders.read.join("clip.mpg");
        std::fs::write(&inside, b"x").unwrap();
        let checked = guard
            .check("asset.import", &json!({ "path": inside }), &mut no_project)
            .unwrap();
        assert_eq!(checked["path"], json!(inside.to_string_lossy()));
        for (command, params) in [
            (
                "asset.import",
                json!({ "path": folders.outside.join("a.mpg") }),
            ),
            (
                "asset.import",
                json!({ "path": folders.write.join("a.mpg") }),
            ),
            (
                "asset.import",
                json!({ "path": folders.read.join("..").join("outside").join("a.mpg") }),
            ),
            (
                "timeline.import",
                json!({ "paths": [inside, folders.outside.join("b.mpg")] }),
            ),
            (
                "file.saveAs",
                json!({ "path": folders.read.join("p.dcproj") }),
            ),
            (
                "build.start",
                json!({ "output": "folder", "path": folders.write.join("disc"), "cache": folders.outside }),
            ),
            (
                "subtitle.importImageScript",
                json!({ "path": inside, "folder": folders.outside }),
            ),
            (
                "timeline.addBluraySubtitle",
                json!({ "job": { "file": inside, "parts": [{ "file": folders.outside.join("0.m2ts") }] } }),
            ),
            (
                "flowchart.link",
                json!({ "command": "asset.import", "params": { "path": folders.outside.join("c.mpg") }, "node": 1 }),
            ),
        ] {
            assert!(
                guard.check(command, &params, &mut no_project).is_err(),
                "{command} {params}"
            );
        }
        for (command, params) in [
            (
                "file.saveAs",
                json!({ "path": folders.write.join("p.dcproj") }),
            ),
            (
                "build.start",
                json!({ "output": "iso", "path": folders.write.join("disc.iso") }),
            ),
            ("disc.setLabel", json!({ "path": null })),
            ("menu.replace", json!({ "menu": 1, "preset": "x" })),
            (
                "timeline.addChapter",
                json!({ "timeline": 1, "path": "/not/a/path/parameter" }),
            ),
            (
                "flowchart.link",
                json!({ "command": "button.setLink", "params": { "menu": 1, "button": 0 }, "node": 1 }),
            ),
        ] {
            assert!(
                guard.check(command, &params, &mut no_project).is_ok(),
                "{command} {params}"
            );
        }
    }

    #[test]
    fn a_relative_path_is_handed_on_resolved() {
        let folders = Folders::new("relative");
        let guard = folders.guard();
        let relative = folders.read.join(".").join("x.png");
        let checked = guard
            .check(
                "button.setSubpicture",
                &json!({ "menu": 1, "button": 0, "path": relative }),
                &mut no_project,
            )
            .unwrap();
        assert_eq!(
            checked["path"],
            json!(folders.read.join("x.png").to_string_lossy())
        );
    }

    /// M6.885: the files found beside the one given are not checked one by one, so they are not looked for.
    #[test]
    fn a_replaced_file_brings_no_others() {
        let folders = Folders::new("others");
        let guard = folders.guard();
        let path = folders.read.join("x.png");
        let check = |others: bool| {
            let params = json!({ "asset": 1, "path": path, "others": others });
            guard.check("asset.setPath", &params, &mut no_project)
        };
        assert!(check(false).is_ok());
        assert!(check(true).unwrap_err().contains("others"));
    }

    #[test]
    fn saving_without_a_path_writes_the_projects_own_file() {
        let folders = Folders::new("save");
        let guard = folders.guard();
        let mut outside = || Ok(Some(folders.read.join("p.dcproj")));
        assert!(guard.check("file.save", &json!({}), &mut outside).is_err());
        let mut inside = || Ok(Some(folders.write.join("p.dcproj")));
        assert!(guard.check("file.save", &json!({}), &mut inside).is_ok());
        // Not asked when the command does not need it.
        let mut never = || -> Result<Option<PathBuf>, String> { panic!("asked") };
        assert!(
            guard
                .check("timeline.addChapter", &json!({}), &mut never)
                .is_ok()
        );
    }

    #[test]
    fn taking_subtitles_out_needs_the_subtitle_folder_writable() {
        let folders = Folders::new("subtitles");
        let guard = folders.guard();
        let mut read_only = || Ok(Some(folders.read.join("p.dcproj")));
        let refused = guard
            .check(
                "timeline.importSourceSubtitles",
                &json!({ "timeline": 1 }),
                &mut read_only,
            )
            .unwrap_err();
        assert!(refused.contains("file.saveAs"), "{refused}");
        let mut saved = || Ok(Some(folders.write.join("p.dcproj")));
        assert!(
            guard
                .check(
                    "timeline.importSourceSubtitles",
                    &json!({ "timeline": 1 }),
                    &mut saved
                )
                .is_ok()
        );
        assert!(
            guard
                .check(
                    "timeline.importSourceSubtitles",
                    &json!({ "timeline": 1 }),
                    &mut no_project
                )
                .is_ok()
        );
    }

    #[test]
    fn a_project_that_refers_outside_the_read_roots_is_not_opened() {
        let folders = Folders::new("project");
        let guard = folders.guard();
        let mut project = disccraft_project::Project::default();
        let _ = project
            .add_asset(&folders.outside.join("secret.mpg"))
            .unwrap();
        let file = folders.read.join("p.dcproj");
        disccraft_project::save(&project, &file).unwrap();
        let refused = guard
            .check("file.open", &json!({ "path": file }), &mut no_project)
            .unwrap_err();
        assert!(refused.contains("secret.mpg"), "{refused}");

        let mut project = disccraft_project::Project::default();
        let _ = project.add_asset(&folders.read.join("clip.mpg")).unwrap();
        disccraft_project::save(&project, &file).unwrap();
        assert!(
            guard
                .check("file.open", &json!({ "path": file }), &mut no_project)
                .is_ok()
        );
    }
}
