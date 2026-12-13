//! The Build panel's Source (Encore's 使用するソース): the current project, or a disc made before. A disc image is
//! written to a disc as it is (M6.504) or taken out into a disc folder or a DDP image; a disc folder (or a drive's
//! root, Encore's DVD ボリューム) is made into a disc image, a DDP image or a disc (M6.754). Building from a disc made
//! before neither checks nor builds the project.

use crate::DiscCraftApp;
use crate::i18n::tl;
use disccraft_build::{BuildOptions, OutputKind, Source};
use std::path::PathBuf;

/// What Build makes its output from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SourceKind {
    /// The project (built, then written or saved).
    #[default]
    Project,
    /// A disc image made before.
    Image,
    /// A disc folder made before, or a drive's root.
    Folder,
}

/// The Source the panel has chosen, and the image and the folder it names (each kept while the other is chosen).
#[derive(Clone, Debug, Default)]
pub(crate) struct BuildSource {
    /// The Source list's choice (the project when the output has no such source: [`DiscCraftApp::source_kind`]).
    pub(crate) kind: SourceKind,
    /// The disc image the Source names (its path as typed or browsed to).
    pub(crate) image: String,
    /// The disc folder the Source names.
    pub(crate) folder: String,
}

/// The sources an output can be made from: a disc from either kind of disc made before, a disc folder from an image,
/// an image from a folder, a DDP image from either.
pub(crate) fn offered(disc: bool, output: OutputKind) -> &'static [SourceKind] {
    use SourceKind::{Folder, Image, Project};
    if disc {
        return &[Project, Image, Folder];
    }
    match output {
        OutputKind::Folder => &[Project, Image],
        OutputKind::Iso => &[Project, Folder],
        OutputKind::Ddp => &[Project, Image, Folder],
    }
}

/// The Source list's name of `kind`.
pub(crate) fn source_text(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Project => tl!("Current project"),
        SourceKind::Image => tl!("Disc image"),
        SourceKind::Folder => tl!("Disc folder"),
    }
}

impl DiscCraftApp {
    /// What Build makes the output from now: the Source chosen, when the output can be made from it, else the
    /// project.
    pub(crate) fn source_kind(&self) -> SourceKind {
        let kind = self.build_source.kind;
        if offered(self.disc.chosen, self.build_output).contains(&kind) {
            kind
        } else {
            SourceKind::Project
        }
    }

    /// Builds the output from the disc made before that the Source names (M6.754), on the build's thread: a disc
    /// image of a folder for the disc writer, or the output the panel names. Says why when it cannot start.
    pub(crate) fn start_source_build(&mut self) {
        // Not held by Transcode Now or Render (M6.686): nothing is transcoded, and their cache is not read.
        if self.build_job.is_running() {
            self.status = tl!("A build or a transcode is already running").to_string();
            return;
        }
        let (typed, source): (&str, fn(PathBuf) -> Source) = match self.source_kind() {
            SourceKind::Project => return self.start_build(),
            SourceKind::Image => (self.build_source.image.trim(), Source::Image),
            SourceKind::Folder => (self.build_source.folder.trim(), Source::Folder),
        };
        if typed.is_empty() {
            self.status =
                tl!("Choose the disc image or the disc folder to build from.").to_string();
            return;
        }
        let source = source(PathBuf::from(typed));
        let Some(target) = self.build_target_now() else {
            return;
        };
        let options = BuildOptions {
            output: self.build_output,
            path: target,
            cache: None,
            audio_language: None,
            project_cache: None,
        };
        self.build_job.start(
            self.session.project.clone(),
            options,
            move |project, options, progress| {
                disccraft_build::build_from_source(project, &source, options, progress)
            },
            true,
        );
        self.status = tl!("Build started").to_string();
        self.simulate = None;
        self.disc_check = None;
    }

    /// Chooses the Source's disc folder (Encore's 使用するソース ▸ 参照…).
    pub(crate) fn pick_source_folder(&mut self) {
        crate::file_dialogs::ask(
            craft_dialogs::FileDialog::folder().title(tl!("Disc folder")),
            crate::file_dialogs::Then::SourceFolder,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{SourceKind, offered};
    use crate::DiscCraftApp;
    use crate::i18n::tl;
    use disccraft_build::OutputKind;
    use disccraft_project::Project;
    use disccraft_test_support::TempDir;
    use std::error::Error;
    use std::time::{Duration, Instant};

    /// Each output lists the sources it can be made from; a source it cannot is taken as the project.
    #[test]
    fn each_output_offers_the_sources_it_is_made_from() {
        use SourceKind::{Folder, Image, Project};
        assert_eq!(offered(true, OutputKind::Iso), [Project, Image, Folder]);
        assert_eq!(offered(false, OutputKind::Folder), [Project, Image]);
        assert_eq!(offered(false, OutputKind::Iso), [Project, Folder]);
        assert_eq!(offered(false, OutputKind::Ddp), [Project, Image, Folder]);
        let mut app = DiscCraftApp::new(&egui::Context::default());
        app.build_source.kind = Image;
        app.build_output = OutputKind::Iso;
        assert_eq!(app.source_kind(), Project);
        app.build_output = OutputKind::Folder;
        assert_eq!(app.source_kind(), Image);
    }

    fn wait_for_build(app: &mut DiscCraftApp) {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(120) {
            if let Some(result) = app.build_job.poll() {
                app.handle_build_result(result);
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// M6.754: a disc folder made before becomes an image, and the image a disc folder again, the project not built
    /// (it has no title: a build of it would fail).
    #[test]
    fn a_folder_becomes_an_image_and_the_image_a_folder() -> Result<(), Box<dyn Error>> {
        let dir = TempDir::new("build-source")?;
        let video_ts = dir.path().join("made").join("VIDEO_TS");
        std::fs::create_dir_all(&video_ts)?;
        let files = disccraft_test_support::dvd_files();
        for (name, bytes) in &files {
            std::fs::write(video_ts.join(name), bytes)?;
        }
        let mut app = DiscCraftApp::new(&egui::Context::default());
        app.session.project = Project::default();
        app.build_source.kind = SourceKind::Folder;
        app.build_output = OutputKind::Iso;
        app.start_source_build();
        assert_eq!(
            app.status,
            tl!("Choose the disc image or the disc folder to build from.")
        );
        app.build_source.folder = video_ts.display().to_string();
        let image = dir.path().join("copy.iso");
        app.build_path = image.display().to_string();
        app.request_build();
        assert!(!app.build_prompt, "the project is not checked");
        wait_for_build(&mut app);
        let report = app.last_build.clone().ok_or_else(|| app.status.clone())?;
        assert_eq!(report.output, image);
        assert!(image.is_file());

        app.build_source.kind = SourceKind::Image;
        app.build_source.image = image.display().to_string();
        app.build_output = OutputKind::Folder;
        let out = dir.path().join("again");
        app.build_path = out.display().to_string();
        app.request_build();
        wait_for_build(&mut app);
        let report = app.last_build.clone().ok_or_else(|| app.status.clone())?;
        assert_eq!(report.output, out);
        for (name, bytes) in &files {
            assert_eq!(
                &std::fs::read(out.join("VIDEO_TS").join(name))?,
                bytes,
                "{name}"
            );
        }
        Ok(())
    }
}
