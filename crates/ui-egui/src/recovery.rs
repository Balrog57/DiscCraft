//! Autosave and recovering unsaved work (M9.71), on craft-libs' craft-platform (the autosave timer and the recovery
//! folder) and craft-ui's Recover Unsaved Work dialog, as the other Craft apps have them.
//!
//! While the project has unsaved changes, a copy of it is written every few minutes (Preferences ▸ General; 10 by
//! default, or off) into `Recovery` beside the settings. Saving, closing or replacing the project removes its copy,
//! and so does quitting DiscCraft (whatever was answered about the unsaved changes then). A copy is left behind only
//! when DiscCraft ends without quitting (a crash, a power cut); the next start offers it, and Recover opens it as an
//! unsaved project that saves to the file it came from.

use crate::app::DiscCraftApp;
use crate::i18n::{tl, tlf};
use craft_platform::autosave::{
    Autosave, AutosaveDoc, DEFAULT_INTERVAL, INTERVAL_CHOICES_MINUTES, RecoveryEntry, RecoveryMeta,
    RecoveryStore, interval_for_minutes,
};
use craft_ui::dialog::{
    DialogHost, RecoveredDocument, RecoveryAnswer, RecoveryDialog, StartupStage,
};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

/// The extension of a recovery copy: a DiscCraft project.
const EXTENSION: &str = "dcproj";

/// The autosave interval for the stored choice: `None` is the default (10 minutes), 0 is off, else one of the
/// minutes craft-platform offers (another number is the default).
pub(crate) fn interval(minutes: Option<u32>) -> Option<Duration> {
    match minutes {
        Some(0) => None,
        Some(minutes) => Some(interval_for_minutes(minutes).unwrap_or(DEFAULT_INTERVAL)),
        None => Some(DEFAULT_INTERVAL),
    }
}

/// The choices of Preferences ▸ General ▸ Autosave: off, then craft-platform's minutes.
pub(crate) fn interval_choices() -> impl Iterator<Item = u32> {
    std::iter::once(0).chain(INTERVAL_CHOICES_MINUTES)
}

/// The folder of the recovery copies: `Recovery` beside DiscCraft's settings, so a run with a settings folder of its
/// own (the manual's captures, a test) keeps its copies there too.
fn recovery_dir() -> Option<PathBuf> {
    let dir = crate::workspace::settings_dir()?.join(craft_platform::autosave::RECOVERY_DIR);
    // M6.727: the windows of the tests of a process share its settings folder. A window that ends a test with unsaved
    // changes leaves its copy (as a crash does), and a sweep's window recovered the undo test's (autosaved every
    // millisecond) and went on in that project, in that test's folder: it made `Saved.menus` there after the test
    // had removed the folder. Each window of a test has a folder of its own.
    #[cfg(test)]
    let dir = {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        dir.join(
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                .to_string(),
        )
    };
    Some(dir)
}

/// The autosave, its copies and the questions about the copies an earlier run left.
pub(crate) struct Recovery {
    /// The recovery folder of this run; `None` when it cannot be opened (no autosave then).
    store: Option<RecoveryStore>,
    timer: Autosave,
    /// The document the timer last saw ([`disccraft_engine::Session::document`]).
    document: Option<u64>,
    /// The Recover Unsaved Work dialog.
    dialogs: DialogHost,
    /// The copies an earlier run left that have not been asked about yet; the first is the one asked now.
    waiting: Vec<RecoveryEntry>,
    /// The documents this run has a copy of (written, or taken over from an earlier run): only those are removed
    /// from the folder, so a project with no copy costs no look at the folder (each pass looked before, and playback
    /// stuttered).
    copies: std::collections::BTreeSet<u64>,
}

impl Recovery {
    /// The autosave every `interval` (`None`: off), and the copies an earlier run left, asked about from the first
    /// frame on (`ask`: not while the manual's screenshots are taken).
    pub(crate) fn new(interval: Option<Duration>, ask: bool) -> Self {
        Self::in_dir(recovery_dir(), interval, ask)
    }

    /// [`Self::new`] with the copies in `dir`.
    fn in_dir(dir: Option<PathBuf>, interval: Option<Duration>, ask: bool) -> Self {
        let store = dir.and_then(|dir| RecoveryStore::open(dir).ok());
        let mut waiting = if ask {
            store
                .as_ref()
                .map(RecoveryStore::leftovers)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        // The newest first.
        waiting.sort_by_key(|entry| std::cmp::Reverse(entry.saved));
        let mut recovery = Self {
            store,
            timer: Autosave::new(interval),
            document: None,
            dialogs: DialogHost::new(),
            waiting,
            copies: std::collections::BTreeSet::new(),
        };
        recovery.ask_next();
        recovery
    }

    /// Turns the autosave on or off, or changes its interval (Preferences ▸ General).
    pub(crate) fn set_interval(&mut self, interval: Option<Duration>) {
        self.timer.set_interval(interval);
    }

    /// Puts the question about the first waiting copy on the dialog host.
    fn ask_next(&mut self) {
        let Some(entry) = self.waiting.first() else {
            return;
        };
        let age = SystemTime::now()
            .duration_since(entry.saved)
            .unwrap_or_default();
        let document = RecoveredDocument::new(entry.key.clone(), entry.meta.name.clone(), age);
        let dialog = RecoveryDialog::new(document).remaining(self.waiting.len().saturating_sub(1));
        self.dialogs.enqueue(StartupStage::Recovery, dialog);
    }

    /// The copy of `document`, if any, is no longer needed (saved, closed, replaced, or DiscCraft quits).
    fn discard(&mut self, document: u64) {
        self.timer.forget(document);
        if self.copies.remove(&document)
            && let Some(store) = &self.store
        {
            let _ = store.discard(document);
        }
    }
}

impl DiscCraftApp {
    /// Every pass: follows the project the session holds, writes its copy when one is due, and asks about the copies
    /// an earlier run left.
    pub(crate) fn recovery_ui(&mut self, ui: &mut egui::Ui) {
        let document = self.session.document();
        if self.recovery.document != Some(document) {
            // Another project now: the copy of the one before goes (it was saved, or its changes were let go).
            if let Some(before) = self.recovery.document.replace(document) {
                self.recovery.discard(before);
            }
        }
        if !self.session.dirty {
            // Saved (or opened, or undone back to the saved state): no copy is needed.
            self.recovery.discard(document);
        }
        let due = self.recovery.timer.due(
            Instant::now(),
            [AutosaveDoc {
                id: document,
                revision: self.session.revision,
                dirty: self.session.dirty,
            }],
        );
        for gone in due.discard {
            self.recovery.discard(gone);
        }
        for id in due.save {
            let result = self.write_recovery_copy(id);
            if result.is_ok() {
                let _ = self.recovery.copies.insert(id);
            }
            let error = result.as_ref().err().cloned();
            if self
                .recovery
                .timer
                .finished(id, self.session.revision, result)
                .is_some()
                && let Some(error) = error
            {
                self.status = tlf!("Autosave failed: {error}", error = error);
            }
        }
        if let Some(deadline) = self.recovery.timer.deadline() {
            ui.ctx()
                .request_repaint_after(deadline.saturating_duration_since(Instant::now()));
        }
        self.recovery.dialogs.run(ui);
        if let Some(result) = self.recovery.dialogs.take::<RecoveryDialog>() {
            self.recovery_answered(
                result
                    .ok()
                    .map(|choice| (choice.answer, choice.apply_to_all)),
            );
        }
    }

    /// Writes the copy of the project as document `id`.
    fn write_recovery_copy(&self, id: u64) -> Result<(), String> {
        let Some(store) = &self.recovery.store else {
            return Err("no recovery folder".to_owned());
        };
        let json = disccraft_project::to_json(&self.session.project).map_err(|e| e.to_string())?;
        let name = self
            .session
            .path
            .as_ref()
            .and_then(|path| path.file_name())
            .map_or_else(
                || tl!("Untitled project").to_owned(),
                |name| name.to_string_lossy().into_owned(),
            );
        let meta = RecoveryMeta {
            name,
            original: self.session.path.clone(),
            extension: EXTENSION.to_owned(),
            revision: self.session.revision,
            protected: false,
        };
        store
            .write(id, &meta, json.as_bytes())
            .map_err(|error| error.to_string())
    }

    /// The answer about the first waiting copy (`None`: the dialog was closed, so the copies stay for the next start).
    fn recovery_answered(&mut self, choice: Option<(RecoveryAnswer, bool)>) {
        let Some((answer, apply_to_all)) = choice else {
            self.recovery.waiting.clear();
            return;
        };
        let asked = if apply_to_all {
            std::mem::take(&mut self.recovery.waiting)
        } else if self.recovery.waiting.is_empty() {
            Vec::new()
        } else {
            vec![self.recovery.waiting.remove(0)]
        };
        match answer {
            RecoveryAnswer::Discard => {
                if let Some(store) = &self.recovery.store {
                    for entry in &asked {
                        let _ = store.remove(entry);
                    }
                }
            }
            RecoveryAnswer::Recover => {
                // DiscCraft holds one project: the first copy opens, any other stays for the next start.
                if let Some(entry) = asked.first() {
                    self.recover(entry);
                }
                self.recovery.waiting.clear();
            }
            _ => {}
        }
        if !self.recovery.waiting.is_empty() {
            self.recovery.ask_next();
        }
    }

    /// Opens the copy `entry` as an unsaved project that saves to the file it came from; its autosaves replace that
    /// copy, which stays until the project is saved (a second crash before then loses nothing).
    fn recover(&mut self, entry: &RecoveryEntry) {
        let project = std::fs::read_to_string(&entry.path)
            .map_err(|error| error.to_string())
            .and_then(|json| disccraft_project::from_json(&json).map_err(|e| e.to_string()));
        match project {
            Ok(project) => {
                let mut session =
                    disccraft_engine::Session::of(project, entry.meta.original.clone());
                session.changed();
                // M6.968: what was made for it in the temporary folder is this window's now.
                session.adopt_files();
                self.session = session;
                let document = self.session.document();
                // Taken as this project's, so neither the change of project nor its first autosave loses the copy.
                self.recovery.document = Some(document);
                if let Some(store) = &self.recovery.store {
                    store.adopt(document, entry);
                    let _ = self.recovery.copies.insert(document);
                }
                self.reset_state();
                self.preload_viewers();
                self.welcome = crate::welcome::Welcome::default();
                self.status = tlf!("Recovered: {name}", name = entry.meta.name);
            }
            Err(error) => {
                self.status = tlf!(
                    "The autosaved copy could not be opened: {error}",
                    error = error
                );
            }
        }
    }

    /// DiscCraft quits: the copy of the project goes, whatever was answered about its unsaved changes, and with it the
    /// temporary files made for the project (M6.968).
    pub(crate) fn recovery_exiting(&mut self) {
        // M6.1000: closed at the question between two copies of a disc: the image (as large as the disc) goes too.
        self.writing_exiting();
        let document = self.session.document();
        self.recovery.discard(document);
        self.session.release_files();
    }

    /// M6.968: removes, on a thread of its own, the temporary files that DiscCrafts which crashed left, except those of
    /// a project whose copy is still in the recovery folder.
    pub fn clean_up_left_files(&self) {
        // Where the copies are is not known: nothing is taken away.
        let Some(dir) = recovery_dir() else {
            return;
        };
        let _ = std::thread::Builder::new()
            .name("left-files".to_owned())
            .spawn(move || {
                disccraft_engine::clean_up_left_files(&|folder| names(&dir, folder, COPIES_DEEP));
            });
    }
}

/// How many folders deep the copies in the recovery folder are looked for.
const COPIES_DEEP: u32 = 4;

/// Whether a file in `dir` or its folders holds `text`, or one cannot be read.
fn names(dir: &std::path::Path, text: &str, deep: u32) -> bool {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => return error.kind() != std::io::ErrorKind::NotFound,
    };
    entries.into_iter().any(|entry| {
        let Ok(entry) = entry else { return true };
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => deep == 0 || names(&entry.path(), text, deep - 1),
            Ok(_) => std::fs::read(entry.path())
                .map_or(true, |bytes| String::from_utf8_lossy(&bytes).contains(text)),
            Err(_) => true,
        }
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::{COPIES_DEEP, Recovery, interval, interval_choices, names};
    use crate::app::DiscCraftApp;
    use serde_json::json;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    /// M6.968: a sound taken out of a disc for a project that was not saved is still there when the project is
    /// recovered after a crash, comes along when it is saved, and nothing is left in the temporary folder then.
    #[test]
    fn a_recovered_project_has_its_temporary_files() {
        let dir = disccraft_test_support::TempDir::new("recovery-files").unwrap();
        let ctx = egui::Context::default();
        let mut app = DiscCraftApp::new(&ctx);
        let folder = app.session.subtitle_folder();
        std::fs::create_dir_all(&folder).unwrap();
        let sound = folder.join("film.wav");
        std::fs::write(&sound, "sound").unwrap();
        let run = folder.parent().unwrap().to_path_buf();
        let name = run.file_name().unwrap().to_str().unwrap().to_owned();
        let _ = app
            .session
            .execute("asset.import", &json!({ "path": &sound }))
            .unwrap();
        let copy = disccraft_project::to_json(&app.session.project).unwrap();
        assert!(!names(&dir, &name, COPIES_DEEP));
        std::fs::create_dir_all(dir.join("run")).unwrap();
        std::fs::write(dir.join("run/copy.dcproj"), &copy).unwrap();
        assert!(names(&dir, &name, COPIES_DEEP), "the copy needs the folder");
        // A crash: nothing is cleared.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _app = app;
            std::panic::resume_unwind(Box::new("crash"));
        }));
        assert!(sound.is_file());

        let mut app = DiscCraftApp::new(&ctx);
        let project = disccraft_project::from_json(&copy).unwrap();
        app.session = disccraft_engine::Session::of(project, None);
        app.session.adopt_files();
        let _ = app.session.save(Some(&dir.join("disc.dcproj"))).unwrap();
        assert!(dir.join("disc.subtitles/film.wav").is_file());
        app.recovery_exiting();
        assert!(!run.exists());
    }

    #[test]
    fn the_interval_follows_the_stored_minutes() {
        assert_eq!(interval(None), Some(Duration::from_secs(600)));
        assert_eq!(interval(Some(0)), None);
        assert_eq!(interval(Some(5)), Some(Duration::from_secs(300)));
        assert_eq!(interval(Some(7)), Some(Duration::from_secs(600)));
        assert_eq!(
            interval_choices().collect::<Vec<_>>(),
            [0, 5, 10, 15, 30, 60]
        );
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("disccraft-recovery-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// One pass of the app's UI.
    fn frame(app: &mut DiscCraftApp, ctx: &egui::Context) {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| app.recovery_ui(ui));
        output.textures_delta.clear();
    }

    /// The copies (not the sidecars) in `dir`.
    fn copies(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| path.extension().is_some_and(|e| e == "dcproj"))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// An app whose autosave writes into `dir` at the next pass, and asks about what an earlier run left there.
    fn app_in(dir: &Path, ctx: &egui::Context) -> DiscCraftApp {
        let mut app = DiscCraftApp::new(ctx);
        app.recovery = Recovery::in_dir(
            Some(dir.to_path_buf()),
            Some(Duration::from_secs(600)),
            true,
        );
        app
    }

    /// M6.727: the windows of the tests of a process share its settings folder; one does not ask about the copy
    /// another left (the sweep took over the undo test's copy and went on in its project, in its folder).
    #[test]
    fn a_tests_window_is_not_asked_about_another_windows_copy() {
        let ctx = egui::Context::default();
        let mut first = DiscCraftApp::new(&ctx);
        frame(&mut first, &ctx);
        let _ = first
            .session
            .execute("disc.setBlurayCodec", &json!({"codec": "h264"}))
            .unwrap();
        first.recovery.timer.autosave_now();
        frame(&mut first, &ctx);
        assert_eq!(first.recovery.copies.len(), 1, "{}", first.status);
        // The test ends with unsaved changes: the window goes without quitting, and its copy stays.
        drop(first);
        let second = DiscCraftApp::new(&ctx);
        let waiting = second.recovery.waiting.len();
        if let Some(store) = &second.recovery.store {
            for entry in &second.recovery.waiting {
                let _ = store.remove(entry);
            }
        }
        assert_eq!(waiting, 0);
    }

    /// A project with unsaved changes gets a copy; saving it removes the copy, and so does quitting.
    #[test]
    fn unsaved_changes_are_copied_until_saved_or_quit() {
        let dir = scratch("copy");
        let ctx = egui::Context::default();
        let mut app = app_in(&dir.join("Recovery"), &ctx);
        frame(&mut app, &ctx);
        let _ = app
            .session
            .execute("disc.setBlurayCodec", &json!({"codec": "h264"}))
            .unwrap();
        app.recovery.timer.autosave_now();
        frame(&mut app, &ctx);
        assert_eq!(copies(&dir.join("Recovery")).len(), 1, "{}", app.status);
        // Saved: no copy.
        let _ = app.session.save(Some(&dir.join("saved.dcproj"))).unwrap();
        frame(&mut app, &ctx);
        assert!(copies(&dir.join("Recovery")).is_empty());
        // Changed again and copied, then DiscCraft quits: no copy.
        let _ = app
            .session
            .execute("disc.setBlurayCodec", &json!({"codec": "mpeg2"}))
            .unwrap();
        app.recovery.timer.autosave_now();
        frame(&mut app, &ctx);
        assert_eq!(copies(&dir.join("Recovery")).len(), 1);
        app.recovery_exiting();
        assert!(copies(&dir.join("Recovery")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A run that ended without quitting leaves its copy; the next start asks, and Recover opens it as an unsaved
    /// project that saves to the file it came from.
    #[test]
    fn a_copy_left_by_a_crash_is_recovered() {
        let dir = scratch("crash");
        let recovery = dir.join("Recovery");
        let original = dir.join("disc.dcproj");
        let expected;
        {
            let ctx = egui::Context::default();
            let mut app = app_in(&recovery, &ctx);
            let _ = app.session.save(Some(&original)).unwrap();
            let _ = app
                .session
                .execute("disc.setBlurayCodec", &json!({"codec": "h264"}))
                .unwrap();
            app.recovery.timer.autosave_now();
            frame(&mut app, &ctx);
            assert_eq!(copies(&recovery).len(), 1);
            expected = disccraft_project::to_json(&app.session.project).unwrap();
            // Dropped without quitting: a crash.
        }
        let ctx = egui::Context::default();
        let mut app = app_in(&recovery, &ctx);
        assert_eq!(app.recovery.waiting.len(), 1);
        assert_eq!(
            app.recovery
                .waiting
                .first()
                .and_then(|entry| entry.meta.original.as_deref()),
            Some(original.as_path())
        );
        app.recovery_answered(Some((craft_ui::dialog::RecoveryAnswer::Recover, false)));
        assert_eq!(app.session.path.as_deref(), Some(original.as_path()));
        assert!(app.session.dirty, "a recovered project has unsaved changes");
        assert_eq!(
            disccraft_project::to_json(&app.session.project).unwrap(),
            expected,
            "{}",
            app.status
        );
        // The copy stays until the project is saved.
        frame(&mut app, &ctx);
        assert_eq!(copies(&recovery).len(), 1);
        let _ = app.session.save(None).unwrap();
        frame(&mut app, &ctx);
        assert!(copies(&recovery).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Discard removes the copy; closing the dialog keeps it for the next start.
    #[test]
    fn discard_removes_the_copy_and_closing_keeps_it() {
        let dir = scratch("discard");
        let recovery = dir.join("Recovery");
        for keep in [true, false] {
            {
                let ctx = egui::Context::default();
                let mut app = app_in(&recovery, &ctx);
                let _ = app
                    .session
                    .execute("disc.setBlurayCodec", &json!({"codec": "h264"}))
                    .unwrap();
                app.recovery.timer.autosave_now();
                frame(&mut app, &ctx);
            }
            let ctx = egui::Context::default();
            let mut app = app_in(&recovery, &ctx);
            assert!(!app.recovery.waiting.is_empty());
            if keep {
                app.recovery_answered(None);
                assert!(!copies(&recovery).is_empty());
            } else {
                app.recovery_answered(Some((craft_ui::dialog::RecoveryAnswer::Discard, true)));
                assert!(copies(&recovery).is_empty());
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The texts the recovery question draws in `language`.
    fn question_texts(language: crate::i18n::Language) -> Vec<String> {
        fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
                egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut host = craft_ui::dialog::DialogHost::new();
        host.enqueue(
            craft_ui::dialog::StartupStage::Recovery,
            craft_ui::dialog::RecoveryDialog::new(craft_ui::dialog::RecoveredDocument::new(
                "doc-1",
                "disc.dcproj",
                Duration::from_secs(300),
            )),
        );
        let mut out = Vec::new();
        for _ in 0..3 {
            let _ = crate::framework::before_input(&ctx, language);
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000.0, 700.0),
                    )),
                    ..Default::default()
                },
                |ui| host.run(ui),
            );
            output.textures_delta.clear();
            out.clear();
            for shape in &output.shapes {
                texts(&shape.shape, &mut out);
            }
        }
        out
    }

    /// The question about a copy reads in the interface's language (its words come from DiscCraft's catalogs).
    #[test]
    fn the_recovery_question_reads_in_japanese() {
        let english = question_texts(crate::i18n::Language::En);
        assert!(
            english.iter().any(|text| text == "Recover Unsaved Work"),
            "{english:?}"
        );
        let japanese = question_texts(crate::i18n::Language::Ja);
        for expected in ["保存していない作業の復元", "復元", "破棄"] {
            assert!(
                japanese.iter().any(|text| text == expected),
                "{expected}: {japanese:?}"
            );
        }
        assert!(
            japanese
                .iter()
                .any(|text| text.starts_with("「disc.dcproj」には") && text.contains("5 分前")),
            "{japanese:?}"
        );
    }
}
