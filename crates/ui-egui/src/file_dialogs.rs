//! Native file dialogs that never hold up a frame (M9.64), on craft-libs' craft-dialogs: a dialog is asked for with
//! what comes after it ([`Then`]); it shows at the end of the frame, over the window ([`DiscCraftApp::show_dialogs`]),
//! and its answer comes back on a later frame to [`DiscCraftApp::dialog_answered`], which goes on from there.
//!
//! The UI's parts ask with [`ask`] wherever they are (a dialog's field, a panel's button): the request waits in a
//! queue of the UI thread until the app hands it to craft-dialogs. Tests answer the dialogs themselves
//! (`craft_dialogs::Dialogs::set_override`).

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use craft_dialogs::{Answer, FileDialog, Filter};
use disccraft_project::{AssetId, MenuId, TimelineId};

use crate::app::DiscCraftApp;
use crate::i18n::{tl, tlf};

/// What the app does with a file dialog's answer.
#[derive(Debug, Clone)]
pub(crate) enum Then {
    /// File ▸ Open Project…
    OpenProject,
    /// File ▸ Save (a project with no file yet) and Save As…; `after` runs once it is saved (the close or exit the
    /// save was asked for).
    SaveProject {
        save_as: bool,
        after: Option<crate::confirm::PendingAction>,
    },
    /// File ▸ Import ▸ Asset…
    ImportAssets,
    /// File ▸ Import ▸ Timeline…
    ImportTimelines,
    /// File ▸ Import ▸ Slideshow…
    ImportSlideshow,
    /// Locate Asset… for this asset.
    RelinkAsset(AssetId),
    /// File ▸ Import ▸ Blu-ray…
    ImportBluray,
    /// The Build panel's output Browse…
    BuildPath,
    /// The disc's ROM content Browse…
    RomContent,
    /// Locate Transcoded File: the video, then [`Then::LocateSound`].
    LocateVideo { asset: AssetId, disc: &'static str },
    /// Locate Transcoded File: its sound (Cancel: none), after the video.
    LocateSound {
        asset: AssetId,
        disc: &'static str,
        video: PathBuf,
    },
    /// The menu colour set dialog's Import…
    MenuColorsImport,
    /// The menu colour set dialog's Export… of this set (as the command takes it).
    MenuColorsExport(Box<serde_json::Value>),
    /// The disc label row's Choose…
    LinkDiscLabel,
    /// The Build panel's source image Browse…
    SourceImage,
    /// The Build panel's source folder Browse… (M6.754).
    SourceFolder,
    /// Timeline ▸ Import FilmCraft Markers… for this timeline.
    FilmcraftMarkers(TimelineId),
    /// Timeline ▸ New Timeline from a FilmCraft Sequence…
    FilmcraftTimeline,
    /// Timeline ▸ Import Subtitles ▸ (FAB) Image Script… for this timeline; a FAB script then asks for its pictures'
    /// folder ([`Then::ImageScriptFolder`]).
    ImageScript { timeline: TimelineId, fab: bool },
    /// The folder of a FAB image script's pictures.
    ImageScriptFolder {
        timeline: TimelineId,
        script: PathBuf,
    },
    /// The Library's Add Items from Files…
    LibraryFiles,
    /// The Library's Import Folder…
    LibraryFolder,
    /// Menu ▸ Save Menu as File… of this menu.
    SaveMenuPsd(MenuId),
    /// File ▸ Import ▸ Menu… / Pop-up Menu… / Menu Page…
    ImportMenu(crate::menu_commands::MenuImport),
    /// Menu ▸ Replace Menu… of this menu.
    ReplaceMenu(MenuId),
    /// The New Project dialog's location Browse…
    NewProjectLocation,
    /// Timeline ▸ Save Frame as File…: this asset's frame at this time (seconds).
    SaveFrame { asset: AssetId, seconds: f64 },
    /// Preferences ▸ Media: the library content's folder.
    LibraryContentFolder,
    /// Preferences ▸ Media: the media cache's folder.
    MediaCacheFolder,
    /// A subtitle colour set's Export… (`export`) or Import… for the owner `owner` (`id`).
    SubtitleColors {
        owner: &'static str,
        id: u64,
        export: bool,
    },
    /// Timeline ▸ Import Subtitles ▸ Text Script… for this timeline.
    ImportSubtitles(TimelineId),
    /// Timeline ▸ Export Subtitles of this asset.
    ExportSubtitles(TimelineId, usize),
}

thread_local! {
    /// The dialogs asked for on the UI thread and not yet handed to the app's queue.
    static ASKED: RefCell<Vec<(FileDialog, Then)>> = const { RefCell::new(Vec::new()) };
}

/// Asks for `dialog`; its answer goes to `then` on a later frame.
pub(crate) fn ask(dialog: FileDialog, then: Then) {
    ASKED.with(|asked| asked.borrow_mut().push((dialog, then)));
}

/// The dialogs asked for since the last call.
fn take_asked() -> Vec<(FileDialog, Then)> {
    ASKED.with(|asked| std::mem::take(&mut *asked.borrow_mut()))
}

/// The paths an answer gives: the files or folder chosen, or the name a Save dialog was given. `None` for Cancel; a
/// dialog that could not be shown says so in `status`.
fn chosen(answer: Answer, status: &mut String) -> Option<Vec<PathBuf>> {
    match answer {
        Answer::Paths(paths) if !paths.is_empty() => Some(paths),
        Answer::Saved { path, .. } => Some(vec![path]),
        Answer::Unavailable(why) => {
            *status = tlf!("The file dialog could not be shown: {why}", why = why);
            None
        }
        _ => None,
    }
}

/// `answer`, or why there was no dialog when `missing` (asked only when no file was chosen) says that nothing here shows
/// one (M6.1067): on such a Linux each dialog is answered at once as cancelled, or as one that "closed at once", which
/// says nothing about what to do.
fn told(answer: Answer, missing: impl FnOnce() -> bool) -> Answer {
    if matches!(answer, Answer::Cancelled | Answer::Unavailable(_)) && missing() {
        Answer::Unavailable(
            tl!("this desktop has none to offer; install zenity or xdg-desktop-portal").to_owned(),
        )
    } else {
        answer
    }
}

/// Whether the system's Save panel gives a name the extension of the file type chosen in it, as Windows' and macOS' do.
/// The one of a Linux desktop answers the name as it was typed.
const PANEL_ADDS_EXTENSION: bool = cfg!(any(windows, target_os = "macos"));

/// The file a Save dialog's answer `path` stands for where the panel answers the name as typed (M6.1067): with the
/// extension of the file type `picked` (else the dialog's first) when it has none of the dialog's types, or when only
/// the type was changed beside the name the dialog suggested. "Summer" became a project that no Open dialog listed, and
/// a text script chosen beside "Track.srt" an SRT file.
fn saved_path(dialog: &FileDialog, path: &Path, picked: Option<usize>) -> PathBuf {
    let typed = path.extension().and_then(|extension| extension.to_str());
    let is_of = |filter: &Filter| {
        filter
            .extensions
            .iter()
            .any(|known| typed.is_some_and(|typed| known.eq_ignore_ascii_case(typed)))
    };
    let picked = picked.and_then(|index| dialog.filters.get(index));
    let wanted = picked
        .or(dialog.filters.first())
        .and_then(|filter| filter.extensions.first());
    let (Some(wanted), Some(name)) = (wanted, path.file_name()) else {
        return path.to_path_buf();
    };
    let suggested = dialog.file_name.as_deref().is_some_and(|own| name == own);
    if !dialog.filters.iter().any(is_of) {
        let mut name = name.to_os_string();
        name.push(".");
        name.push(wanted);
        path.with_file_name(name)
    } else if suggested && picked.is_some_and(|filter| !is_of(filter)) {
        path.with_extension(wanted)
    } else {
        path.to_path_buf()
    }
}

/// Whether `path` is in the folder a sandboxed program (a Flatpak) gets its files through: only the very name chosen in
/// the panel can be written there.
fn in_document_portal(path: &Path) -> bool {
    let mut parts = path.components().skip(1).map(|part| part.as_os_str());
    let parts = [parts.next(), parts.next(), parts.next(), parts.next()];
    matches!(
        parts.map(|part| part.and_then(|part| part.to_str())),
        [Some("run"), Some("user"), Some(_), Some("doc")]
            | [Some("run"), Some("flatpak"), Some("doc"), _]
    )
}

/// A Save dialog's answer with its name settled ([`saved_path`]); or the dialog to show again with that name, for the
/// panel to ask about replacing a file it has not asked about.
fn settled(dialog: &FileDialog, answer: Answer) -> Result<Answer, Box<FileDialog>> {
    let Answer::Saved { path, filter } = answer else {
        return Ok(answer);
    };
    if PANEL_ADDS_EXTENSION {
        return Ok(Answer::Saved { path, filter });
    }
    let wanted = saved_path(dialog, &path, filter);
    let portal = in_document_portal(&path);
    if wanted != path && (portal || wanted.exists()) {
        let mut again = dialog.clone();
        again.file_name = wanted
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        if !portal {
            again.directory = wanted.parent().map(Path::to_path_buf);
        }
        return Err(Box::new(again));
    }
    Ok(Answer::Saved {
        path: wanted,
        filter,
    })
}

impl DiscCraftApp {
    /// Hands the dialogs asked for to craft-dialogs and the answers that came in to what comes after them. Called at
    /// the start of each frame.
    pub(crate) fn pump_dialogs(&mut self, ctx: &egui::Context) {
        for (dialog, then) in take_asked() {
            self.dialogs.ask(dialog.clone(), (dialog, then));
        }
        for ((dialog, then), answer) in self.dialogs.take_answers() {
            // (A test answers its dialogs itself.)
            let missing = || !cfg!(test) && disccraft_platform::no_file_panel();
            let answer = match settled(&dialog, told(answer, missing)) {
                Ok(answer) => answer,
                Err(again) => {
                    self.dialogs.ask((*again).clone(), (*again, then));
                    continue;
                }
            };
            // M6.697: what a dialog's answer does is one Edit ▸ Undo (each file of an import was a step).
            self.session.begin_undo_group();
            self.dialog_answered(ctx, then, answer);
            self.session.end_undo_group();
        }
    }

    /// Shows the next dialog asked for, over the window (`parent`). Called at the end of each frame.
    pub fn show_dialogs(&mut self, parent: &eframe::Frame) {
        for (dialog, then) in take_asked() {
            self.dialogs.ask(dialog.clone(), (dialog, then));
        }
        self.dialogs.show_pending(Some(parent));
    }

    /// Goes on from a dialog's answer.
    pub(crate) fn dialog_answered(&mut self, ctx: &egui::Context, then: Then, answer: Answer) {
        let canceled = !matches!(answer, Answer::Unavailable(_));
        let Some(paths) = chosen(answer, &mut self.status) else {
            match then {
                // (Why there was no dialog stays said: M6.1067.)
                Then::ImportAssets | Then::SaveProject { .. } if !canceled => {}
                Then::ImportAssets => self.status = tl!("Import canceled").to_string(),
                Then::SaveProject { .. } => self.status = tl!("Save canceled").to_string(),
                // The sound is optional: Cancel locates the video alone.
                Then::LocateSound { asset, disc, video } => {
                    self.locate_transcoded_files(asset, disc, &video, None);
                }
                _ => {}
            }
            return;
        };
        let Some(first) = paths.first().cloned() else {
            return;
        };
        match then {
            Then::OpenProject => self.open_or_tell(&first),
            Then::SaveProject { save_as, after } => {
                self.save_project_to(ctx, &first, save_as, after);
            }
            Then::ImportAssets => {
                // M6.694: the layered documents among them read first, on threads of their own. (M6.1046: not the
                // photos, which an import does not read.)
                let documents = paths
                    .iter()
                    .filter(|path| disccraft_photo::is_document(path));
                self.after_reading(documents.cloned().collect(), move |app| {
                    app.import_dropped(&paths, Vec::new());
                });
            }
            Then::ImportTimelines => self.import_timeline_paths(&paths),
            Then::ImportSlideshow => self.import_slideshow_paths(&paths),
            Then::RelinkAsset(id) => self.relink_asset_to(id, &first),
            Then::ImportBluray => self.import_bluray_from(&first),
            Then::BuildPath => self.build_path = first.to_string_lossy().to_string(),
            Then::RomContent => self.rom_content_chosen(&first),
            Then::LocateVideo { asset, disc } => self.locate_transcoded_sound(asset, disc, first),
            Then::LocateSound { asset, disc, video } => {
                self.locate_transcoded_files(asset, disc, &video, Some(&first));
            }
            Then::MenuColorsImport => self.menu_colors_import(&first),
            Then::MenuColorsExport(set) => self.menu_colors_export(&set, &first),
            Then::LinkDiscLabel => {
                let _ = self.link_disc_label(&first);
            }
            Then::SourceImage => self.build_source.image = first.to_string_lossy().into_owned(),
            Then::SourceFolder => self.build_source.folder = first.to_string_lossy().into_owned(),
            Then::FilmcraftMarkers(timeline) => self.filmcraft_markers_from(timeline, &first),
            Then::FilmcraftTimeline => self.filmcraft_timeline_from(&first),
            Then::ImageScript { timeline, fab } => {
                self.image_script_chosen(ctx, timeline, fab, first)
            }
            Then::ImageScriptFolder { timeline, script } => {
                self.read_image_script(ctx, timeline, script, Some(first));
            }
            Then::LibraryFiles => self.library_add_paths(paths),
            Then::LibraryFolder => self.library_import_from(&first),
            Then::SaveMenuPsd(menu) => self.save_menu_psd_to(menu, &first),
            Then::ImportMenu(kind) => self.import_menu_path_after_read(kind, &first),
            Then::ReplaceMenu(menu) => {
                // M6.694: the PSD read first, on a thread of its own.
                self.after_reading(vec![first.clone()], move |app| {
                    app.replace_menu_with(menu, &first);
                });
            }
            Then::NewProjectLocation => self.welcome.set_location(first.display().to_string()),
            Then::SaveFrame { asset, seconds } => self.save_frame_to(asset, seconds, &first),
            Then::LibraryContentFolder => self.move_library(Some(&first)),
            Then::MediaCacheFolder => self.set_media_cache_dir(Some(&first)),
            Then::SubtitleColors { owner, id, export } => {
                self.subtitle_colors_file(owner, id, export, &first);
            }
            Then::ImportSubtitles(timeline) => self.import_subtitles_from(timeline, &first),
            Then::ExportSubtitles(timeline, track) => {
                self.export_subtitles_to(timeline, track, &first);
            }
        }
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

    /// Answers every dialog asked for with `answer`, as the frames would: the request handed to craft-dialogs, shown
    /// (here: answered by the override) and its answer taken, until none is left.
    fn answer_all(app: &mut DiscCraftApp, ctx: &egui::Context, answer: Answer) {
        app.dialogs
            .set_override(Some(Box::new(move |_request| answer.clone())));
        for _ in 0..4 {
            app.pump_dialogs(ctx);
            app.dialogs.show_pending(None::<&eframe::Frame>);
        }
        app.pump_dialogs(ctx);
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "disccraft-file-dialogs-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// File ▸ Open Project…: the project chosen opens on the frame its answer comes back on.
    #[test]
    fn the_project_chosen_opens() {
        let dir = scratch("open");
        let path = dir.join("chosen.dcproj");
        let mut session = disccraft_engine::Session::new();
        let _ = session.save(Some(&path)).unwrap();
        let ctx = egui::Context::default();
        let mut app = DiscCraftApp::new(&ctx);
        app.open_project();
        // Nothing happens before the dialog has answered.
        assert!(app.session.path.is_none());
        answer_all(&mut app, &ctx, Answer::Paths(vec![path.clone()]));
        assert_eq!(app.session.path.as_deref(), Some(path.as_path()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// M6.995: a file that is no project says so, with its name (the dialog closed and nothing was said), and the
    /// project that was open stays.
    #[test]
    fn a_damaged_project_chosen_says_what_is_wrong() {
        let dir = scratch("damaged");
        let path = dir.join("chosen.dcproj");
        let mut session = disccraft_engine::Session::new();
        let _ = session.save(Some(&path)).unwrap();
        let whole = std::fs::read(&path).unwrap();
        std::fs::write(&path, &whole[..whole.len() / 2]).unwrap();
        let ctx = egui::Context::default();
        let mut app = DiscCraftApp::new(&ctx);
        let document = app.session.document();
        app.open_project();
        answer_all(&mut app, &ctx, Answer::Paths(vec![path.clone()]));
        assert!(
            app.status.contains("chosen.dcproj") && app.status.contains("damaged"),
            "{}",
            app.status
        );
        assert_eq!(app.session.document(), document);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Save on a project with no file, asked for by closing it: it is written where the Save dialog says, and the
    /// close it waited for happens then (before M9.64, a dialog answered later would have cancelled the close).
    #[test]
    fn a_save_that_a_close_waits_for_saves_then_closes() {
        let dir = scratch("save");
        let path = dir.join("saved.dcproj");
        let ctx = egui::Context::default();
        let mut app = DiscCraftApp::new(&ctx);
        let _ = app
            .session
            .execute("disc.setBlurayCodec", &json!({"codec": "h264"}))
            .unwrap();
        assert!(app.session.dirty);
        app.save_project_then(false, Some(crate::confirm::PendingAction::CloseProject));
        answer_all(
            &mut app,
            &ctx,
            Answer::Saved {
                path: path.clone(),
                filter: None,
            },
        );
        assert!(path.is_file(), "{}", app.status);
        // Closed: a new, empty project with no file.
        assert!(app.session.path.is_none() && !app.session.dirty);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// M6.1067: where the panel answers the name as typed, the file gets the extension of the type picked; a name with
    /// one of the dialog's, in any letter case, stays.
    #[test]
    fn a_name_without_the_extension_gets_it() {
        let subtitles = FileDialog::save()
            .filter("SRT", &["srt"])
            .filter("Text Script", &["txt"])
            .file_name("Track 1.srt");
        let named = |name: &str, picked: Option<usize>| {
            let path = saved_path(&subtitles, &Path::new("folder").join(name), picked);
            assert_eq!(path.parent(), Some(Path::new("folder")));
            path.file_name().unwrap().to_string_lossy().into_owned()
        };
        assert_eq!(named("Summer", None), "Summer.srt");
        assert_eq!(named("Summer", Some(1)), "Summer.txt");
        assert_eq!(named("Vol. 1.2", Some(0)), "Vol. 1.2.srt");
        assert_eq!(named("Summer.SRT", Some(0)), "Summer.SRT");
        // Only the type was changed; a name typed with an extension is what was wanted.
        assert_eq!(named("Track 1.srt", Some(1)), "Track 1.txt");
        assert_eq!(named("Track 1.srt", Some(0)), "Track 1.srt");
        assert_eq!(named("Other.txt", Some(0)), "Other.txt");
        let any = FileDialog::save();
        assert_eq!(saved_path(&any, Path::new("a"), None), Path::new("a"));

        for (path, portal) in [
            ("/run/user/1000/doc/1a2b/Summer", true),
            ("/run/flatpak/doc/1a2b/Summer", true),
            ("/home/me/doc/Summer", false),
            ("/run/media/me/doc/Summer", false),
        ] {
            assert_eq!(in_document_portal(Path::new(path)), portal, "{path}");
        }
    }

    /// M6.1067: on a Linux desktop, a project saved as "Summer" is `Summer.dcproj`; when that is there already, the
    /// panel is shown again with the whole name (it asks about replacing the file), and nothing is written before.
    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn a_project_saved_by_a_bare_name_is_a_project_file() {
        let dir = scratch("bare-name");
        let ctx = egui::Context::default();
        let mut app = DiscCraftApp::new(&ctx);
        let _ = app
            .session
            .execute("disc.setBlurayCodec", &json!({"codec": "h264"}))
            .unwrap();
        let bare = Answer::Saved {
            path: dir.join("Summer"),
            filter: Some(0),
        };
        app.save_project_then(true, None);
        answer_all(&mut app, &ctx, bare.clone());
        let file = dir.join("Summer.dcproj");
        assert!(file.is_file(), "{}", app.status);
        assert!(!dir.join("Summer").exists());
        assert_eq!(app.session.path.as_deref(), Some(file.as_path()));

        std::fs::write(&file, b"another's").unwrap();
        let asked = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = asked.clone();
        app.dialogs.set_override(Some(Box::new(move |request| {
            let craft_dialogs::Request::File(dialog) = request else {
                panic!("{request:?}");
            };
            seen.borrow_mut()
                .push((dialog.file_name.clone(), dialog.directory.clone()));
            if seen.borrow().len() == 1 {
                bare.clone()
            } else {
                Answer::Cancelled
            }
        })));
        app.save_project_then(true, None);
        for _ in 0..4 {
            app.pump_dialogs(&ctx);
            app.dialogs.show_pending(None::<&eframe::Frame>);
        }
        app.pump_dialogs(&ctx);
        assert_eq!(asked.borrow().len(), 2);
        assert_eq!(
            asked.borrow()[1],
            (Some("Summer.dcproj".to_owned()), Some(dir.clone()))
        );
        assert_eq!(std::fs::read(&file).unwrap(), b"another's");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Cancel says so where the old dialogs did; a dialog that could not be shown says why, never taken for Cancel.
    #[test]
    fn cancel_and_a_missing_dialog_are_reported() {
        let ctx = egui::Context::default();
        let mut app = DiscCraftApp::new(&ctx);
        app.import_assets();
        answer_all(&mut app, &ctx, Answer::Cancelled);
        assert_eq!(app.status, tl!("Import canceled"));
        app.open_project();
        answer_all(
            &mut app,
            &ctx,
            Answer::Unavailable("no file chooser".to_owned()),
        );
        assert!(app.status.contains("no file chooser"), "{}", app.status);
        assert!(app.session.path.is_none());
    }

    /// M6.1067: a Cancel, or a dialog that "closed at once", where no dialog can be shown is told as that, with what to
    /// do; any other answer stands.
    #[test]
    fn a_desktop_without_file_dialogs_is_told() {
        assert_eq!(told(Answer::Cancelled, || false), Answer::Cancelled);
        let closed = Answer::Unavailable("closed at once".to_owned());
        assert_eq!(told(closed.clone(), || false), closed);
        let missing = told(closed, || true);
        assert_eq!(told(Answer::Cancelled, || true), missing);
        let Answer::Unavailable(why) = &missing else {
            panic!("taken for Cancel");
        };
        assert!(why.contains("zenity"), "{why}");
        let ctx = egui::Context::default();
        let mut app = DiscCraftApp::new(&ctx);
        app.import_assets();
        answer_all(&mut app, &ctx, missing.clone());
        assert!(app.status.contains("zenity"), "{}", app.status);
        app.status.clear();
        app.save_project_then(true, None);
        answer_all(&mut app, &ctx, missing);
        assert!(app.status.contains("zenity"), "{}", app.status);
        let chosen = Answer::Paths(vec![PathBuf::from("a.mpg")]);
        assert_eq!(told(chosen.clone(), || true), chosen);
    }
}
