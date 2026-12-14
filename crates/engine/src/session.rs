use crate::commands::Preview;
use crate::commands::find_command;
use crate::{CommandResult, CommandSpec};
use disccraft_project::{Project, ProjectError, Severity, has_errors, load, save as project_save};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Project check errors an edit may bring in, as Encore lets them be made in its editors: overlapping buttons (a
/// button moved, grown or turned onto another). The project check reports them and a DVD build refuses them.
/// M6.579: an empty timeline too (Encore's New Timeline with nothing selected), until a video is put on it.
const EDITS_MAY_MAKE: &[&str] = &["buttonsOverlap", "emptyTimeline"];

/// Maximum number of undo snapshots retained.
pub const UNDO_LIMIT: usize = 100;

/// Interactive editing session.
#[derive(Default)]
pub struct Session {
    /// Current project document.
    pub project: Project,
    /// Path of the loaded or saved project file.
    pub path: Option<PathBuf>,
    /// Whether the project has unsaved changes.
    pub dirty: bool,
    /// Moves on with every change ([`Session::changed`]), so the autosave (M9.71) knows a state it has not written.
    pub revision: u64,
    /// Which document the session holds: a new number for each new, opened or reset project (M9.71), so the
    /// autosave copy of one is not taken for another's.
    document: u64,
    /// VM preview of a built disc (not part of the document, not undoable).
    pub(crate) preview: Preview,
    /// GOP starts of the video files chapters were placed on (not part of the document).
    pub(crate) gops: crate::gop::GopCache,
    undo: Vec<Project>,
    redo: Vec<Project>,
    /// The label of the command behind each undo snapshot (same order as `undo`).
    undo_labels: Vec<&'static str>,
    /// The label of the command behind each redo snapshot (same order as `redo`).
    redo_labels: Vec<&'static str>,
    /// What each undo step did, when the caller named it ([`Session::note_last_step`], M6.530: the place a link
    /// goes to); same order as `undo`.
    undo_details: Vec<Option<String>>,
    /// The same for each redo step (same order as `redo`).
    redo_details: Vec<Option<String>>,
    /// The language of the words DiscCraft makes up for the project (M6.433), kept on every project the session
    /// holds (an undo brings back a snapshot taken before the language changed).
    words: disccraft_project::Words,
    /// The files made for the project before it had a file (M6.886, M6.968).
    own_files: crate::own_files::OwnFiles,
    /// What became of the streams of the Blu-ray playlists brought in as timelines (M6.1103; not part of the document).
    pub(crate) bluray_streams:
        BTreeMap<disccraft_project::TimelineId, crate::commands::BlurayStreams>,
    /// An undo group open ([`Session::begin_undo_group`], M6.697): what changes while it is open is one step.
    group: Option<UndoGroup>,
}

/// An open undo group: how deep it is nested, and whether a change in it has made its step yet.
#[derive(Debug, Clone, Copy, Default)]
struct UndoGroup {
    depth: u32,
    stepped: bool,
}

impl Session {
    /// Creates a new empty session.
    pub fn new() -> Self {
        Self {
            document: next_document(),
            ..Self::default()
        }
    }

    /// The document the session holds (see the field).
    pub fn document(&self) -> u64 {
        self.document
    }

    /// The project has changed: it has unsaved changes, and a new revision.
    pub fn changed(&mut self) {
        self.dirty = true;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Opens a project file.
    ///
    /// # Errors
    ///
    /// When it cannot be read or is no project this version reads: which file, and what is wrong with it (M6.995; the
    /// JSON reader's error alone named neither).
    pub fn open(path: &Path) -> Result<Self, String> {
        let project = load(path).map_err(|error| {
            let file = path.display();
            match error {
                ProjectError::Json(_) | ProjectError::WrongFormat(_) => {
                    format!("{file}: not a DiscCraft project, or a damaged one ({error})")
                }
                ProjectError::UnsupportedVersion(_) => {
                    format!("{file}: saved by a newer version of DiscCraft ({error})")
                }
                // It names the file itself.
                ProjectError::Io { .. } => error.to_string(),
                _ => format!("{file}: {error}"),
            }
        })?;
        Ok(Self::of(project, Some(path.to_path_buf())))
    }

    /// A session of `project`, read from a project file (that at `path`, or a copy of it).
    pub fn of(mut project: Project, path: Option<PathBuf>) -> Self {
        crate::old_lengths::keep(&mut project);
        let mut session = Self {
            project,
            path,
            dirty: false,
            revision: 0,
            document: next_document(),
            preview: Preview::default(),
            gops: crate::gop::GopCache,
            undo: Vec::new(),
            redo: Vec::new(),
            undo_labels: Vec::new(),
            redo_labels: Vec::new(),
            undo_details: Vec::new(),
            redo_details: Vec::new(),
            own_files: crate::own_files::OwnFiles::default(),
            words: disccraft_project::Words::default(),
            bluray_streams: BTreeMap::new(),
            group: None,
        };
        crate::old_lengths::end_with_pictures(&mut session);
        session
    }

    /// Makes up the project's words (default names, a menu's PSD layers) in `words`: the display language.
    pub fn set_words(&mut self, words: disccraft_project::Words) {
        self.words = words;
        self.project.words = words;
    }

    /// Saves the project to the given path, or to the current path.
    pub fn save(&mut self, path: Option<&Path>) -> Result<PathBuf, String> {
        let target = match path {
            Some(path) => path.to_path_buf(),
            None => self
                .path
                .clone()
                .ok_or_else(|| "no path known".to_string())?,
        };

        // M6.886: what was made for the project before it had a file (in the temporary folder) is kept beside it now.
        let brought = self.own_files.bring(&self.project, &target);
        let states = self.undo.iter_mut().chain(&mut self.redo);
        for project in states.chain(std::iter::once(&mut self.project)) {
            crate::own_files::point(project, &brought);
        }
        project_save(&self.project, &target).map_err(|error| error.to_string())?;
        // M6.636: saved elsewhere, the project takes its transcodes along.
        if let Some(old) = self.path.as_deref().filter(|old| *old != target) {
            let _ = disccraft_build::move_project_cache(old, &target);
        }
        self.path = Some(target.clone());
        self.dirty = false;
        Ok(target)
    }

    /// The file to take in when the one at `path` was saved in another app: the project's own, when the app still has
    /// the one open that was made before the project had a file (M6.886), with what was saved in it.
    pub fn edited_outside(&self, path: &Path) -> PathBuf {
        self.own_files.edited_outside(path)
    }

    /// Where the subtitles and the sound taken out of video files and discs go: `<project>.subtitles` beside the
    /// project file; before it has one, a temporary folder of this session (M6.968).
    pub fn subtitle_folder(&self) -> PathBuf {
        self.own_files.subtitle_folder(self.path.as_deref())
    }

    /// Where the files made for the other apps go (a menu's PSD, an EffectCraft project, a picture of the Library):
    /// `<project>.menus` beside the project file; before it has one, a temporary folder of this session (M6.968).
    pub fn menu_folder(&self) -> PathBuf {
        self.own_files.menu_folder(self.path.as_deref())
    }

    /// `file` in [`Session::menu_folder`] or [`Session::subtitle_folder`] is as DiscCraft made it: it goes with the
    /// session's temporary folder. One another app saves there later stays.
    pub fn made_file(&self, file: &Path) {
        self.own_files.made(file);
    }

    /// `file` in [`Session::subtitle_folder`] is yet to be made: what there is of it goes with the session's temporary
    /// folder, unless it is finished ([`Session::made_file`]) and another app saves it later.
    pub(crate) fn making_file(&mut self, file: &Path) {
        self.own_files.making(file);
    }

    /// Whether a file DiscCraft makes has the name of `file`, or will have it (M6.1018: [`Session::making_file`]).
    pub(crate) fn has_file(&self, file: &Path) -> bool {
        self.own_files.has(file)
    }

    /// Where the file made at `file` is for the project now (M6.1016): a save may have brought it beside the project.
    pub(crate) fn place_of(&self, file: &Path) -> PathBuf {
        let file = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
        self.own_files.place_of(&file).to_path_buf()
    }

    /// The files the project saved last uses that could not be put beside it: they are in the temporary folder.
    pub fn left_behind(&self) -> &[PathBuf] {
        self.own_files.left_behind()
    }

    /// The project is the autosaved copy of a DiscCraft that did not end as it should: the temporary files made for
    /// it are this session's now (M6.968).
    pub fn adopt_files(&mut self) {
        self.own_files.adopt(&self.project);
    }

    /// The temporary files made for the project go: DiscCraft quits, or another project takes its place.
    pub fn release_files(&mut self) {
        self.own_files = crate::own_files::OwnFiles::default();
    }

    /// Tells the media reader which composition each EffectCraft project asset shows, so that every use of the
    /// asset (length, pictures, the build) renders the chosen one.
    pub(crate) fn sync_compositions(&self) {
        let chosen = self
            .project
            .assets
            .values()
            .filter_map(|asset| {
                let name = asset.composition.clone()?;
                Some((PathBuf::from(&asset.path), name))
            })
            .collect();
        disccraft_transcode::set_compositions(chosen);
        // And which files' pixels are as wide as the project says (Interpret Footage).
        disccraft_transcode::set_pixel_aspects(self.project.pixel_aspects());
    }

    /// Executes a command by id.
    pub fn execute(&mut self, id: &str, params: &Value) -> CommandResult {
        match find_command(id) {
            Some(spec) => self.execute_spec(spec, params),
            None => Err(format!("unknown command: {id}")),
        }
    }

    /// [`Session::execute`] of the command `spec`.
    fn execute_spec(&mut self, spec: &CommandSpec, params: &Value) -> CommandResult {
        self.sync_compositions();
        self.project.words = self.words;

        if let Err(reason) = (spec.enabled)(self) {
            return Err(format!("{}: {}", spec.id, reason));
        }

        let empty = Value::Object(Map::new());
        let params = if params.is_null() { &empty } else { params };

        if spec.journal {
            let snapshot = self.project.clone();
            let result = self.run_guarded(spec, params);

            match result {
                Ok(value) => {
                    // M6.766: threaded texts flow through their frames again after every change.
                    for menu in self.project.menus.values_mut() {
                        if menu.texts.iter().any(|text| text.thread.is_some()) {
                            disccraft_menu::flow_threads(menu);
                        }
                    }
                    // Reject only errors this command introduced, so a project loaded with
                    // existing errors can still be edited (and repaired). Errors Encore lets an
                    // edit make (overlapping buttons) are left to the project check and the build.
                    let before = snapshot.check();
                    let new_errors: Vec<_> = self
                        .project
                        .check()
                        .into_iter()
                        .filter(|p| {
                            p.severity == Severity::Error
                                && !before.contains(p)
                                && !EDITS_MAY_MAKE.contains(&p.code.as_str())
                        })
                        .collect();
                    if has_errors(&new_errors) {
                        self.project = snapshot;
                        let details: Vec<String> = new_errors
                            .iter()
                            .map(|problem| format!("{}: {}", problem.code, problem.message))
                            .collect();
                        return Err(format!(
                            "{}: validation failed: {}",
                            spec.id,
                            details.join("; ")
                        ));
                    }

                    // M6.697: in an undo group, the group's first change makes its step; the later ones go into it.
                    let in_step = self.group.is_some_and(|group| group.stepped);
                    if self.project != snapshot && in_step {
                        self.redo.clear();
                        self.redo_labels.clear();
                        self.redo_details.clear();
                        self.changed();
                    } else if self.project != snapshot {
                        if let Some(group) = self.group.as_mut() {
                            group.stepped = true;
                        }
                        self.undo.push(snapshot);
                        self.undo_labels.push(spec.label);
                        self.undo_details.push(None);
                        if self.undo.len() > UNDO_LIMIT {
                            self.undo.remove(0);
                            if !self.undo_labels.is_empty() {
                                let _ = self.undo_labels.remove(0);
                            }
                            if !self.undo_details.is_empty() {
                                let _ = self.undo_details.remove(0);
                            }
                        }
                        self.redo.clear();
                        self.redo_labels.clear();
                        self.redo_details.clear();
                        self.changed();
                    }

                    Ok(value)
                }
                Err(message) => {
                    self.project = snapshot;
                    Err(message)
                }
            }
        } else {
            self.run_guarded(spec, params)
        }
    }

    /// Runs `spec`. M6.998: a fault in it (a reader of other programs' files that a damaged file leads astray) is its
    /// error. Commands run in the window's own thread, so DiscCraft ended there, with the project as it was last saved.
    fn run_guarded(&mut self, spec: &CommandSpec, params: &Value) -> CommandResult {
        let run = std::panic::AssertUnwindSafe(|| (spec.run)(self, params));
        std::panic::catch_unwind(run).unwrap_or_else(|fault| {
            let what = fault
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| fault.downcast_ref::<&str>().copied())
                .unwrap_or("no message");
            Err(format!(
                "{}: stopped by an internal error, the project is as it was before ({what})",
                spec.id
            ))
        })
    }

    /// Opens an undo group (M6.697): the commands run until [`Session::end_undo_group`] that change the project make
    /// one step, named after the first of them: one Edit ▸ Undo takes back all that one thing the user did changed (an
    /// import of several files, a menu imported with the Title button and First Play set to it), one Redo does it all
    /// again. Groups nest: the outermost one is the step. An undo or redo in a group ends its step (what changes after
    /// it is a new step).
    pub fn begin_undo_group(&mut self) {
        match self.group.as_mut() {
            Some(group) => group.depth = group.depth.saturating_add(1),
            None => {
                self.group = Some(UndoGroup {
                    depth: 1,
                    stepped: false,
                })
            }
        }
    }

    /// Closes the undo group [`Session::begin_undo_group`] opened (the outermost one closes the step).
    pub fn end_undo_group(&mut self) {
        if let Some(group) = self.group.as_mut() {
            group.depth = group.depth.saturating_sub(1);
            if group.depth == 0 {
                self.group = None;
            }
        }
    }

    /// The step an open undo group made is over: what changes next makes a new one.
    fn end_group_step(&mut self) {
        if let Some(group) = self.group.as_mut() {
            group.stepped = false;
        }
    }

    /// Returns true when an undo snapshot is available.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Returns true when a redo snapshot is available.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The label of the command the next undo takes back ("ボタンを追加"), like Encore's "〜の取り消し".
    pub fn undo_label(&self) -> Option<&'static str> {
        self.undo_labels.last().copied()
    }

    /// The label of the command the next redo applies again.
    pub fn redo_label(&self) -> Option<&'static str> {
        self.redo_labels.last().copied()
    }

    /// The labels of the steps that can be undone, oldest first (the last is the next undo).
    pub fn undo_labels(&self) -> &[&'static str] {
        &self.undo_labels
    }

    /// Names what the step just done did, after its label (M6.530: "Set Link" with the place the link goes to). A
    /// caller calls it right after a command that added a step; it names the newest step.
    pub fn note_last_step(&mut self, detail: String) {
        if let Some(slot) = self.undo_details.last_mut() {
            *slot = Some(detail);
        }
    }

    /// What the next undo takes back, when its step was named ([`Session::note_last_step`]).
    pub fn undo_detail(&self) -> Option<&str> {
        self.undo_details.last().and_then(Option::as_deref)
    }

    /// What the next redo applies again, when its step was named.
    pub fn redo_detail(&self) -> Option<&str> {
        self.redo_details.last().and_then(Option::as_deref)
    }

    /// What each step that can be undone did, when named (same order as [`Session::undo_labels`]).
    pub fn undo_details(&self) -> &[Option<String>] {
        &self.undo_details
    }

    /// What each step that can be redone did, when named (same order as [`Session::redo_labels`]).
    pub fn redo_details(&self) -> &[Option<String>] {
        &self.redo_details
    }

    /// The labels of the steps that can be redone, farthest first (the last is the next redo).
    pub fn redo_labels(&self) -> &[&'static str] {
        &self.redo_labels
    }

    /// How many steps can be undone.
    pub fn undo_depth(&self) -> usize {
        self.undo.len()
    }

    /// How many steps can be redone.
    pub fn redo_depth(&self) -> usize {
        self.redo.len()
    }

    /// Restores the previous project snapshot.
    pub fn undo(&mut self) -> Result<(), String> {
        let Some(previous) = self.undo.pop() else {
            return Err("nothing to undo".to_string());
        };

        self.redo.push(self.project.clone());
        if let Some(label) = self.undo_labels.pop() {
            self.redo_labels.push(label);
        }
        if let Some(detail) = self.undo_details.pop() {
            self.redo_details.push(detail);
        }
        self.project = previous;
        self.project.words = self.words;
        self.changed();
        self.end_group_step();
        Ok(())
    }

    /// Re-applies the next project snapshot.
    pub fn redo(&mut self) -> Result<(), String> {
        let Some(next) = self.redo.pop() else {
            return Err("nothing to redo".to_string());
        };

        self.undo.push(self.project.clone());
        if let Some(label) = self.redo_labels.pop() {
            self.undo_labels.push(label);
        }
        if let Some(detail) = self.redo_details.pop() {
            self.undo_details.push(detail);
        }
        self.project = next;
        self.project.words = self.words;
        self.changed();
        self.end_group_step();
        Ok(())
    }

    /// Notes the DVD image just built from the project and its layer break ([`Project::note_built_image`]), in the
    /// project and in every state undo and redo go to (M6.906): the image is a file on the disk, not a step of the
    /// work, so taking a step back does not take it away. Until then undo after a build brought back the record of the
    /// image before it, or none.
    pub fn note_built_image(
        &mut self,
        image: &std::path::Path,
        bytes: u64,
        found: Option<&disccraft_project::LayerBreak>,
    ) {
        for state in self.undo.iter_mut().chain(&mut self.redo) {
            state.note_built_image(image, bytes, found.cloned());
        }
        if self.project.note_built_image(image, bytes, found.cloned()) {
            self.changed();
        }
    }

    /// Replaces the project and clears undo/redo history.
    pub(crate) fn reset(&mut self, project: Project) {
        self.project = project;
        self.project.words = self.words;
        self.undo.clear();
        self.redo.clear();
        self.undo_labels.clear();
        self.redo_labels.clear();
        self.undo_details.clear();
        self.redo_details.clear();
        self.end_group_step();
        self.document = next_document();
        self.release_files();
    }
}

/// A new document number (see [`Session::document`]); never 0, which a default session holds.
fn next_document() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::Session;
    use disccraft_project::{FrameRate, Link};
    use serde_json::{Map, Value};

    /// M6.998: a command that panics reports it, the project and its history stay, and the next command runs.
    #[test]
    fn a_command_that_panics_is_an_error_and_changes_nothing() -> Result<(), String> {
        fn change_and_panic(session: &mut Session, _: &Value) -> crate::CommandResult {
            session.project.menus.clear();
            panic!("a damaged file");
        }
        let mut session = Session::new();
        let _ = session.execute("menu.create", &serde_json::json!({ "name": "Main" }))?;
        let project = session.project.clone();
        for journal in [true, false] {
            let spec = crate::CommandSpec {
                id: "test.panic",
                label: "Panic",
                menu: &[],
                shortcut: None,
                params: "",
                enabled: |_| Ok(()),
                run: if journal {
                    change_and_panic
                } else {
                    |_, _| panic!("a damaged file")
                },
                journal,
            };
            let error = session.execute_spec(&spec, &Value::Null).err();
            assert!(
                error.is_some_and(|e| e.contains("test.panic") && e.contains("a damaged file")),
                "{journal}"
            );
            assert!(session.project == project, "{journal}");
            assert_eq!(session.undo_labels().len(), 1);
        }
        session.undo()?;
        assert!(session.project.menus.is_empty());
        Ok(())
    }

    /// M6.530: a step can be named after it is done; the name goes with the step through undo and redo, and a new
    /// step starts without one.
    #[test]
    fn a_named_step_keeps_its_name_through_undo_and_redo() -> Result<(), String> {
        let mut session = Session::new();
        let _ = session.execute("menu.create", &serde_json::json!({ "name": "Main" }))?;
        session.note_last_step("Main".to_string());
        assert_eq!(session.undo_detail(), Some("Main"));
        session.undo()?;
        assert_eq!(
            (session.undo_detail(), session.redo_detail()),
            (None, Some("Main"))
        );
        session.redo()?;
        assert_eq!(session.undo_detail(), Some("Main"));
        let _ = session.execute("menu.create", &serde_json::json!({ "name": "Extras" }))?;
        assert_eq!(session.undo_detail(), None);
        assert_eq!(session.undo_details().len(), session.undo_labels().len());
        Ok(())
    }
    use std::error::Error;
    use std::fs;
    use std::path::Path;

    /// M6.906: the record of the image built last is no step of the work: undo and redo keep it. (Undo after a build
    /// brought back the record of the image before, or none, so the Build panel forgot the disc's layer break and a
    /// dual-layer disc was written without it when the note beside the image was gone.)
    #[test]
    fn the_image_built_last_stays_through_undo_and_redo() -> Result<(), String> {
        let found = |sector: u32| disccraft_project::LayerBreak {
            sector,
            total_sectors: 2 * sector,
            manual: false,
            place: None,
            requested_90k: None,
        };
        let sector = |session: &Session| {
            let kept = session.project.settings.image_layer_break.as_ref();
            kept.map(|kept| kept.found.sector)
        };
        let mut session = Session::new();
        let first = Path::new("first.iso");
        session.note_built_image(first, 4096, Some(&found(16)));
        for name in ["Main", "Extras"] {
            session.execute("menu.create", &serde_json::json!({ "name": name }))?;
        }
        session.undo()?;
        session.dirty = false;
        let steps = (session.undo_depth(), session.redo_depth());
        session.note_built_image(first, 8192, Some(&found(32)));
        assert!(session.dirty);
        assert_eq!((session.undo_depth(), session.redo_depth()), steps);
        session.undo()?;
        assert_eq!(sector(&session), Some(32));
        assert!(session.project.menus.is_empty());
        session.redo()?;
        session.redo()?;
        assert_eq!(
            (sector(&session), session.project.menus.len()),
            (Some(32), 2)
        );
        // A single-layer image built in its place takes the record away everywhere, too.
        session.note_built_image(first, 2048, None);
        session.undo()?;
        assert_eq!(sector(&session), None);
        Ok(())
    }

    /// A folder of the test's own, removed with the value (M6.629).
    fn temp_dir(name: &str) -> Result<disccraft_test_support::TempDir, Box<dyn Error>> {
        Ok(disccraft_test_support::TempDir::new(&format!(
            "engine-{name}"
        ))?)
    }

    fn string_value(path: &Path) -> Value {
        Value::String(path.to_string_lossy().into_owned())
    }

    fn obj(entries: &[(&str, Value)]) -> Value {
        let mut map = Map::new();
        for (key, value) in entries {
            map.insert((*key).to_string(), (*value).clone());
        }
        Value::Object(map)
    }

    #[test]
    fn remove_clears_links_and_undo_restores() -> Result<(), Box<dyn Error>> {
        let dir = temp_dir("remove_flow")?;
        let movie = dir.join("movie.mp4");
        fs::write(&movie, b"fake")?;

        let mut session = Session::new();
        session.execute("asset.import", &obj(&[("path", string_value(&movie))]))?;
        session.execute("timeline.create", &obj(&[("asset", Value::from(1_u64))]))?;
        session.execute(
            "nav.setFirstPlay",
            &obj(&[("target", serde_json::json!({ "timeline": 2 }))]),
        )?;

        // The asset is in use by the timeline and cannot be removed.
        let in_use = session.execute(
            "project.remove",
            &obj(&[("kind", Value::from("asset")), ("id", Value::from(1_u64))]),
        );
        assert!(in_use.is_err());

        session.execute(
            "project.remove",
            &obj(&[
                ("kind", Value::from("timeline")),
                ("id", Value::from(2_u64)),
            ]),
        )?;
        assert!(session.project.timelines.is_empty());
        assert_eq!(session.project.settings.first_play, Link::NotSet);

        session.execute("edit.undo", &Value::Null)?;
        assert_eq!(session.project.timelines.len(), 1);
        assert_ne!(session.project.settings.first_play, Link::NotSet);
        Ok(())
    }

    #[test]
    fn full_flow() -> Result<(), Box<dyn Error>> {
        let dir = temp_dir("full_flow")?;
        let movie = dir.join("movie.mp4");
        fs::write(&movie, b"fake")?;

        let mut session = Session::new();

        let import = session.execute("asset.import", &obj(&[("path", string_value(&movie))]))?;
        assert_eq!(import.get("asset").and_then(Value::as_u64), Some(1));

        let create = session.execute("timeline.create", &obj(&[("asset", Value::from(1_u64))]))?;
        assert_eq!(create.get("timeline").and_then(Value::as_u64), Some(2));

        let add = session.execute(
            "timeline.addChapter",
            &obj(&[
                ("timeline", Value::from(2_u64)),
                ("timecode", Value::String("00:10:00;00".to_string())),
                ("name", Value::String("第2章".to_string())),
            ]),
        )?;
        assert_eq!(add.get("chapter").and_then(Value::as_u64), Some(1));
        assert_eq!(
            add.get("time").and_then(Value::as_i64),
            Some(FrameRate::FPS_29_97.tick_of(17982).0)
        );

        let save_path = dir.join("movie.dcproj");
        let saved = session.execute("file.save", &obj(&[("path", string_value(&save_path))]))?;
        assert_eq!(
            saved.get("path").and_then(Value::as_str),
            Some(save_path.to_string_lossy().as_ref())
        );

        let mut reopened = Session::open(&save_path)?;
        let list_reopened = reopened.execute("timeline.list", &Value::Null)?;
        let list_session = session.execute("timeline.list", &Value::Null)?;
        assert_eq!(list_reopened, list_session);

        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn undo_and_redo_know_their_command() -> Result<(), Box<dyn Error>> {
        let mut session = Session::new();
        assert_eq!(session.undo_label(), None);
        session.execute("menu.create", &obj(&[]))?;
        session.execute("disc.setName", &serde_json::json!({"name": "Trip"}))?;
        assert_eq!(session.undo_label(), Some("Set Disc Name"));
        session.undo()?;
        assert_eq!(session.undo_label(), Some("Create Menu"));
        assert_eq!(session.redo_label(), Some("Set Disc Name"));
        session.redo()?;
        assert_eq!(session.undo_label(), Some("Set Disc Name"));
        assert_eq!(session.redo_label(), None);
        Ok(())
    }

    #[test]
    fn undo_redo_and_new_edit_clears_redo() -> Result<(), Box<dyn Error>> {
        let dir = temp_dir("undo_redo")?;
        let movie = dir.join("movie.mp4");
        fs::write(&movie, b"fake")?;

        let mut session = Session::new();
        session.execute("asset.import", &obj(&[("path", string_value(&movie))]))?;
        session.execute("timeline.create", &obj(&[("asset", Value::from(1_u64))]))?;

        assert_eq!(session.project.assets.len(), 1);
        assert_eq!(session.project.timelines.len(), 1);

        session.undo()?;
        session.undo()?;
        assert!(session.project.assets.is_empty());
        assert!(session.project.timelines.is_empty());

        session.redo()?;
        session.redo()?;
        assert_eq!(session.project.assets.len(), 1);
        assert_eq!(session.project.timelines.len(), 1);

        session.undo()?;
        assert!(session.can_redo());

        let movie2 = dir.join("movie2.mp4");
        fs::write(&movie2, b"fake")?;
        session.execute("asset.import", &obj(&[("path", string_value(&movie2))]))?;
        assert!(!session.can_redo());

        fs::remove_dir_all(dir)?;
        Ok(())
    }

    /// M6.697: what changes while an undo group is open is one step, named after its first command: one undo takes
    /// it all back to the project before it, one redo brings it all again; groups nest, a group that changes nothing
    /// makes no step, and an undo inside a group ends its step.
    #[test]
    fn an_undo_group_is_one_step() -> Result<(), Box<dyn Error>> {
        let dir = temp_dir("undo_group")?;
        let movies: Vec<_> = (0..3).map(|n| dir.join(format!("movie{n}.mp4"))).collect();
        for movie in &movies {
            fs::write(movie, b"fake")?;
        }
        let import = |session: &mut Session, movie: &std::path::Path| {
            session.execute("asset.import", &obj(&[("path", string_value(movie))]))
        };
        let mut session = Session::new();
        let empty = session.project.clone();

        session.begin_undo_group();
        import(&mut session, &movies[0])?;
        session.begin_undo_group();
        import(&mut session, &movies[1])?;
        session.end_undo_group();
        session.execute("timeline.create", &obj(&[("asset", Value::from(1_u64))]))?;
        session.end_undo_group();
        let after = session.project.clone();
        assert_eq!(after.assets.len(), 2);
        assert_eq!(after.timelines.len(), 1);
        assert_eq!(session.undo_depth(), 1);
        assert_eq!(session.undo_labels(), ["Import Asset"]);

        session.undo()?;
        assert_eq!(session.project, empty);
        assert!(!session.can_undo());
        session.redo()?;
        assert_eq!(session.project, after);
        assert_eq!(session.undo_depth(), 1);

        // A group with nothing changed in it makes no step; after the group, each command is its own step again.
        session.begin_undo_group();
        session.end_undo_group();
        assert_eq!(session.undo_depth(), 1);
        import(&mut session, &movies[2])?;
        assert_eq!(session.undo_depth(), 2);

        // An undo inside a group ends its step: what changes after it is a step of its own.
        session.begin_undo_group();
        session.undo()?;
        assert_eq!(session.project, after);
        import(&mut session, &movies[2])?;
        session.end_undo_group();
        assert_eq!(session.undo_depth(), 2);
        session.undo()?;
        assert_eq!(session.project, after);

        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn failed_command_leaves_state_unchanged() -> Result<(), Box<dyn Error>> {
        let dir = temp_dir("failed_command")?;
        let movie = dir.join("movie.mp4");
        fs::write(&movie, b"fake")?;

        let mut session = Session::new();
        session.execute("asset.import", &obj(&[("path", string_value(&movie))]))?;
        session.execute("timeline.create", &obj(&[("asset", Value::from(1_u64))]))?;

        let before = session.project.clone();
        let undo_len = session.undo.len();
        let redo_len = session.redo.len();
        let dirty = session.dirty;

        let result = session.execute(
            "timeline.addChapter",
            &obj(&[
                ("timeline", Value::from(99_u64)),
                ("time", Value::from(254_016_000_000_i64)),
            ]),
        );
        assert!(result.is_err());
        assert_eq!(session.project, before);
        assert_eq!(session.undo.len(), undo_len);
        assert_eq!(session.redo.len(), redo_len);
        assert_eq!(session.dirty, dirty);

        session.execute(
            "timeline.addChapter",
            &obj(&[
                ("timeline", Value::from(2_u64)),
                ("time", Value::from(254_016_000_000_i64)),
            ]),
        )?;

        let before_duplicate = session.project.clone();
        let result = session.execute(
            "timeline.addChapter",
            &obj(&[
                ("timeline", Value::from(2_u64)),
                ("time", Value::from(254_016_000_000_i64)),
            ]),
        );
        assert!(result.is_err());
        assert_eq!(session.project, before_duplicate);

        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn validation_rollback() -> Result<(), Box<dyn Error>> {
        let dir = temp_dir("validation_rollback")?;
        let movie = dir.join("movie.mp4");
        fs::write(&movie, b"fake")?;

        let mut session = Session::new();
        session.execute("asset.import", &obj(&[("path", string_value(&movie))]))?;
        session.execute("timeline.create", &obj(&[("asset", Value::from(1_u64))]))?;

        let before = session.project.clone();
        let target = obj(&[("timeline", Value::from(99_u64))]);
        let result = session.execute(
            "timeline.setEndAction",
            &obj(&[("timeline", Value::from(2_u64)), ("target", target)]),
        );

        assert!(result.is_err());
        assert_eq!(session.project, before);

        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn unknown_command_is_error() -> Result<(), Box<dyn Error>> {
        let mut session = Session::new();
        match session.execute("bogus", &Value::Null) {
            Err(message) => assert_eq!(message, "unknown command: bogus"),
            Ok(_) => return Err("expected unknown command error".to_string().into()),
        }
        Ok(())
    }

    #[test]
    fn undo_on_fresh_session_is_error() -> Result<(), Box<dyn Error>> {
        let mut session = Session::new();
        match session.execute("edit.undo", &Value::Null) {
            Err(message) => assert_eq!(message, "edit.undo: nothing to undo"),
            Ok(_) => return Err("expected undo error".to_string().into()),
        }
        Ok(())
    }

    #[test]
    fn null_params_work_for_project_check() -> Result<(), Box<dyn Error>> {
        let mut session = Session::new();
        let result = session.execute("project.check", &Value::Null)?;
        // (There is nothing to put on a disc.)
        assert_eq!(result.get("errors").and_then(Value::as_u64), Some(1));
        Ok(())
    }
}
