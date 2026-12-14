//! M6.966: a project that could not be opened or saved says so in a dialog, with the file and why, until OK, and in the
//! status bar. From File ▸ Open and the command line nothing said it at all, and the status bar's line, which the recent
//! projects and a failed save had, is out of sight under the start screen or replaced by the next thing done.

use crate::app::DiscCraftApp;
use crate::i18n::{tl, tlf};

use craft_ui::sections::DialogRole;
use disccraft_project::ProjectError;
use std::path::{Path, PathBuf};

/// The dialog's width.
const WIDTH: f32 = 480.0;
/// The most of it an error takes before it scrolls.
const REASON_HEIGHT: f32 = 160.0;

/// What the dialog says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectFailure {
    title: String,
    path: PathBuf,
    reason: String,
    /// What the user can do now.
    advice: Option<String>,
}

/// Why the project at `path` could not be opened, for the user; `error` is the engine's word for it.
fn why_not_opened(path: &Path, error: &str) -> String {
    match disccraft_project::load(path) {
        Err(ProjectError::Io { .. }) if !path.exists() => tl!(
            "The file is not there. It was moved, renamed or deleted, or its drive is not connected."
        )
        .to_owned(),
        Err(ProjectError::UnsupportedVersion(_)) => {
            tl!("The project was saved by a newer DiscCraft. Update DiscCraft to open it.")
                .to_owned()
        }
        Err(ProjectError::WrongFormat(_) | ProjectError::Json(_)) => tlf!(
            "The file is not a DiscCraft project, or it is damaged ({error}).",
            error = error
        ),
        _ => error.to_owned(),
    }
}

impl DiscCraftApp {
    /// Opens the project at `path` (File ▸ Open, a recent or dropped one, the command line's, a later launch's); when
    /// it cannot be opened, the open project stays and a dialog says why.
    pub fn open_or_tell(&mut self, path: &Path) {
        let Err(error) = self.open_path(path) else {
            return;
        };
        let reason = why_not_opened(path, &error);
        self.status = tlf!(
            "Could not open {path}: {reason}",
            path = path.display(),
            reason = reason
        );
        self.project_failure = Some(ProjectFailure {
            title: tl!("Project Not Opened").to_owned(),
            path: path.to_path_buf(),
            reason,
            advice: None,
        });
    }

    /// Says that the project could not be saved to `path`.
    pub(crate) fn tell_not_saved(&mut self, path: &Path, error: &str) {
        self.status = tlf!(
            "Could not save {path}: {reason}",
            path = path.display(),
            reason = error
        );
        self.project_failure = Some(ProjectFailure {
            title: tl!("Project Not Saved").to_owned(),
            path: path.to_path_buf(),
            reason: error.to_owned(),
            advice: Some(
                tl!("The changes are still in the window. File ▸ Save As… saves them under another name or in another folder.")
                    .to_owned(),
            ),
        });
    }

    /// M6.968: says which of the files made for the project before it had a file could not be put beside it at the save
    /// to `path`.
    pub(crate) fn tell_left_behind(&mut self, path: &Path) {
        let names: Vec<String> = self
            .session
            .left_behind()
            .iter()
            .filter_map(|file| file.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        if names.is_empty() {
            return;
        }
        self.project_failure = Some(ProjectFailure {
            title: tl!("Files Not Beside the Project").to_owned(),
            path: path.to_path_buf(),
            reason: tlf!(
                "The project is saved, but files made for it could not be put beside it. They are still in the temporary folder, which the system may empty: {names}",
                names = names.join(", ")
            ),
            advice: Some(
                tl!("Make room on the drive, or allow writing in the project's folder, and save again.")
                    .to_owned(),
            ),
        });
    }

    /// The dialog, until OK; after the build or the disc writing that may run meanwhile, and after what that says when it
    /// failed (its own dialogs are over the window).
    pub(crate) fn show_project_failure(&mut self, ui: &mut egui::Ui) {
        if self.job_running() || self.build_failure.is_some() {
            return;
        }
        let Some(failure) = self.project_failure.clone() else {
            return;
        };
        let answer = crate::widgets::dialog("project_failure", failure.title.as_str())
            .button(tl!("OK"), DialogRole::Accept)
            .show(ui, |ui| {
                ui.set_width(WIDTH);
                ui.label(failure.path.display().to_string());
                ui.add_space(crate::theme::GAP);
                egui::ScrollArea::vertical()
                    .max_height(REASON_HEIGHT)
                    .show(ui, |ui| {
                        crate::theme::status_label(
                            ui,
                            crate::theme::Status::Error,
                            failure.reason.as_str(),
                        );
                    });
                if let Some(advice) = &failure.advice {
                    ui.add_space(crate::theme::GAP);
                    ui.label(advice.as_str());
                }
            });
        if answer.accepted().is_some() {
            self.project_failure = None;
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use crate::i18n::{tl, tlf};
    use crate::ui_test::Window;
    use craft_dialogs::{Answer, Request};
    use disccraft_test_support::TempDir;
    use serde_json::json;
    use std::path::Path;
    use std::sync::Arc;

    /// Whether the window says that `path` was not opened, and `reason`; then OK, and it is gone.
    fn told(window: &mut Window, path: &Path, reason: &str) {
        let _ = window.settle();
        for text in [tl!("Project Not Opened"), reason] {
            assert!(window.shows(text), "{text}: {:?}", window.shown);
        }
        assert_eq!(
            window.app.status,
            tlf!(
                "Could not open {path}: {reason}",
                path = path.display(),
                reason = reason
            )
        );
        let _ = window.click(tl!("OK"));
        assert!(!window.shows(tl!("Project Not Opened")));
        // The project that was open is still there.
        assert_eq!(window.app.session.project.timelines.len(), 1);
    }

    /// M6.968: a file taken out of a disc for a project not saved yet that cannot be put beside it is told at the save.
    #[test]
    fn a_file_left_in_the_temporary_folder_is_told() {
        let dir = TempDir::new("failures-left").unwrap();
        let mut window = Window::new();
        let folder = window.app.session.subtitle_folder();
        std::fs::create_dir_all(&folder).unwrap();
        let sound = folder.join("film.wav");
        std::fs::write(&sound, "sound").unwrap();
        window.run("asset.import", json!({ "path": &sound }));
        // A file stands where the folder would go.
        std::fs::write(dir.join("disc.subtitles"), "in the way").unwrap();
        let project = dir.join("disc.dcproj");
        let ctx = window.ctx.clone();
        window.app.save_project_to(&ctx, &project, false, None);
        let _ = window.settle();
        assert!(window.shows(tl!("Files Not Beside the Project")));
        assert!(
            window
                .shown
                .iter()
                .any(|(text, _)| text.contains("film.wav")),
            "{:?}",
            window.shown
        );
        let _ = window.click(tl!("OK"));
        std::fs::remove_file(dir.join("disc.subtitles")).unwrap();
        window.app.save_project_to(&ctx, &project, false, None);
        let _ = window.settle();
        assert!(!window.shows(tl!("Files Not Beside the Project")));
        assert!(dir.join("disc.subtitles/film.wav").is_file());
        let run = folder.parent().unwrap().to_path_buf();
        drop(window);
        // It was needed there for a while, so it was left: the test takes it away.
        std::fs::remove_dir_all(run).unwrap();
    }

    /// M6.966: a project that cannot be opened says why, whichever way it was opened, and the open project stays.
    #[test]
    fn a_project_that_cannot_be_opened_says_why() {
        let dir = TempDir::new("failures-open").unwrap();
        let newer = dir.join("Newer.dcproj");
        std::fs::write(
            &newer,
            json!({ "format": "disccraft-project", "version": 999, "project": {} }).to_string(),
        )
        .unwrap();
        let gone = dir.join("Gone.dcproj");
        let mut window = Window::new();
        let _ = window.run("timeline.create", json!({ "name": "Kept" }));
        window.app.session.dirty = false;

        // File ▸ Open Project….
        let chosen = newer.clone();
        window.answer_dialogs(move |_request: &Request| Answer::Paths(vec![chosen.clone()]));
        window.app.open_project();
        let _ = window.settle();
        told(
            &mut window,
            &newer,
            tl!("The project was saved by a newer DiscCraft. Update DiscCraft to open it."),
        );
        // A recent one, as a later launch opens its too; over the start screen.
        let missing = tl!(
            "The file is not there. It was moved, renamed or deleted, or its drive is not connected."
        );
        for welcome in [false, true] {
            window.app.welcome.open = welcome;
            let ctx = window.ctx.clone();
            window.app.confirm_or_run(
                &ctx,
                crate::confirm::PendingAction::OpenRecent(gone.clone()),
            );
            told(&mut window, &gone, missing);
        }
        window.app.welcome.open = false;

        // Dropped on the window: opened as a project, not left out as no media.
        let _ = window.hover_files(std::slice::from_ref(&newer));
        assert!(
            window.shows(tl!("Drop to open this project")),
            "{:?}",
            window.shown
        );
        let _ = window.drop_files(std::slice::from_ref(&newer));
        told(
            &mut window,
            &newer,
            tl!("The project was saved by a newer DiscCraft. Update DiscCraft to open it."),
        );
        let good = dir.join("Good.dcproj");
        let _ = disccraft_engine::Session::new().save(Some(&good)).unwrap();
        let _ = window.drop_files(std::slice::from_ref(&good));
        assert_eq!(window.app.session.path.as_deref(), Some(good.as_path()));
    }

    /// M6.966: a save that fails says so in a dialog, also the one a build begins with (the status bar went on to
    /// "Build started"). M6.1000: no build begins then, for a folder or for a disc in the recorder.
    #[test]
    fn a_project_that_cannot_be_saved_says_so() {
        let dir = TempDir::new("failures-save").unwrap();
        let path = dir.join("Project.dcproj");
        let mut window = Window::new();
        let _ = window.run("file.saveAs", json!({ "path": &path }));
        let _ = window.run("timeline.create", json!({ "name": "New" }));
        // A folder in the file's place: nothing can be written there.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir_all(path.join("inside")).unwrap();
        let title = tl!("Project Not Saved");

        window.app.save_project(false);
        let _ = window.settle();
        assert!(window.shows(title), "{:?}", window.shown);
        assert!(window.app.session.dirty);
        let _ = window.click(tl!("OK"));
        assert!(!window.shows(title));

        window.app.disc.drives = Arc::new(crate::disc_writer_tests::MadeUp::default());
        window.app.refresh_recorders();
        window.app.build_path = dir.join("Out").to_string_lossy().into_owned();
        for disc in [false, true] {
            window.app.disc.chosen = disc;
            window.app.build_output = disccraft_build::OutputKind::Folder;
            window.app.start_build();
            assert!(!window.app.build_job.is_running());
            assert!(!window.app.disc.building && window.app.disc.image.is_none());
            let _ = window.settle();
            assert!(window.shows(title), "{:?}", window.shown);
            assert!(!window.shows(tl!("Build Failed")));
            assert!(
                window.app.status.contains("Project.dcproj"),
                "{}",
                window.app.status
            );
            let _ = window.click(tl!("OK"));
            assert!(!window.shows(title));
        }
        assert!(!dir.join("Out").exists());

        // One dialog after another: what a build that failed meanwhile says comes first.
        window.app.tell_not_saved(&path, "no room");
        window.app.build_failure = Some("no video".to_owned());
        let _ = window.settle();
        assert!(window.shows(tl!("Build Failed")) && !window.shows(title));
        let _ = window.click(tl!("OK"));
        assert!(window.shows(title) && !window.shows(tl!("Build Failed")));
    }
}
