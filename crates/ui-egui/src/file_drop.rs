//! Files dragged in from the system (Explorer, Finder) and dropped on the window: imported into the project as
//! assets, as Encore imports files dropped on its Project panel. A dropped folder brings its media files (not its
//! subfolders). A project dropped by itself is opened (M6.966). While files are dragged over the window, it says where
//! they go.

use crate::app::{DiscCraftApp, Selection};
use crate::i18n::{tl, tlf};
use crate::workspace::Panel;
use disccraft_project::AssetId;
use std::path::{Path, PathBuf};

/// The rounding of the drop's frame over the window.
const DROP_RADIUS: f32 = 8.0;
/// The size of its words.
const DROP_TEXT: f32 = 22.0;

/// The file types DiscCraft imports as assets (the File ▸ Import ▸ Asset dialog's list).
pub(crate) const MEDIA_EXTENSIONS: [&str; 88] = [
    "mp4", "mov", "qt", "m4v", "f4v", "flv", "avi", "mkv", "webm", "mxf", "m2v", "mpv", "m1v",
    "mpg", "mpeg", "mpe", "m2p", "vob", "vro", "mod", "m2ts", "mts", "m2t", "ts", "tod", "dv",
    "dif", "ogv", "3gp", "3g2", "wav", "ac3", "eac3", "ec3", "dts", "dtshd", "dtsma", "mp3", "aac",
    "m4a", "m4b", "mka", "mp2", "mpa", "ogg", "oga", "opus", "flac", "aif", "aiff", "aifc", "caf",
    "w64", "au", "snd", "png", "jpg", "jpeg", "jpe", "bmp", "tif", "tiff", "psd", "psb", "pcraft",
    "svg", "heic", "heif", "hif", "avif", "webp", "gif", "tga", "srt", "vtt", "ass", "ssa", "scc",
    "mcc", "stl", "ttml", "dfxp", "smi", "sami", "idx", "sup", "ecproj", "scraft",
];

/// The video files among [`MEDIA_EXTENSIONS`]: what File ▸ Import ▸ Timeline… lists (M6.1044: it had a list of its own,
/// without a camcorder's `.mts` and `.m2t`, `.webm`, `.ogv`, `.3gp` and `.3g2`).
pub(crate) fn video_extensions() -> Vec<&'static str> {
    let is_video = |extension: &&str| {
        let file = format!("file.{extension}");
        disccraft_project::AssetKind::guess_from_path(Path::new(&file))
            == disccraft_project::AssetKind::Video
    };
    MEDIA_EXTENSIONS.into_iter().filter(is_video).collect()
}

/// The most files one drop imports (a folder of thousands of pictures would otherwise stall the window).
const MAX_DROPPED_FILES: usize = 500;

/// Whether a dropped file is one DiscCraft imports: its name says so, or (M6.568) its first bytes name a format
/// DiscCraft reads (a movie with no extension or a wrong one). The files inside a dropped folder go by their names.
fn is_dropped_media(path: &Path) -> bool {
    is_media(path)
        || (path.is_file()
            && disccraft_project::AssetKind::of_file(path) != disccraft_project::AssetKind::Other)
}

/// Whether `path` names a file type DiscCraft imports.
pub(crate) fn is_media(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            MEDIA_EXTENSIONS
                .iter()
                .any(|known| known.eq_ignore_ascii_case(extension))
        })
}

/// What a drop brings.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Dropped {
    /// The files to import.
    pub(crate) files: Vec<PathBuf>,
    /// What was dropped and is not imported: files of other kinds, folders that cannot be read, and the files beyond
    /// [`MAX_DROPPED_FILES`].
    pub(crate) left_out: Vec<PathBuf>,
}

/// The media files of a drop: the dropped files themselves, and the media files directly inside dropped folders
/// (in name order; what else a folder holds is not meant). At most [`MAX_DROPPED_FILES`].
pub(crate) fn media_files(dropped: &[PathBuf]) -> Dropped {
    let mut drop = Dropped::default();
    for path in dropped {
        if path.is_dir() {
            let Ok(entries) = std::fs::read_dir(path) else {
                drop.left_out.push(path.clone());
                continue;
            };
            let mut inside: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|entry| entry.is_file() && is_media(entry))
                .collect();
            inside.sort();
            drop.files.extend(inside);
        } else if is_dropped_media(path) {
            drop.files.push(path.clone());
        } else {
            drop.left_out.push(path.clone());
        }
    }
    if drop.files.len() > MAX_DROPPED_FILES {
        let beyond = drop.files.split_off(MAX_DROPPED_FILES);
        drop.left_out.extend(beyond);
    }
    drop
}

/// Whether `path` names a DiscCraft project.
fn is_project(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("dcproj"))
}

impl DiscCraftApp {
    /// Imports files dropped on the window, or opens the project dropped (and while they are dragged over it, says what
    /// a drop does).
    pub(crate) fn accept_dropped_files(&mut self, ctx: &egui::Context) {
        let (hovering, project) = ctx.input(|i| {
            let hovered = &i.raw.hovered_files;
            let first = hovered.first().and_then(|file| file.path.as_deref());
            (
                hovered.len(),
                hovered.len() == 1 && first.is_some_and(is_project),
            )
        });
        if project {
            paint_drop_hint(ctx, tl!("Drop to open this project").to_owned());
        } else if hovering > 0 {
            let hint = tlf!(
                "Drop to import {count} items into the project",
                count = hovering
            );
            paint_drop_hint(ctx, hint);
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .collect()
        });
        if dropped.is_empty() {
            return;
        }
        if let [project] = dropped.as_slice()
            && is_project(project)
        {
            self.confirm_or_run(
                ctx,
                crate::confirm::PendingAction::OpenRecent(project.clone()),
            );
            return;
        }
        let Dropped { files, left_out } = media_files(&dropped);
        if files.is_empty() {
            // M6.962: a Dolby TrueHD or an MLP file is told what it is.
            let undecoded = dropped
                .iter()
                .find_map(|path| disccraft_engine::undecoded_file_message(path));
            self.status = undecoded.map_or_else(
                || tl!("No files DiscCraft can import were dropped").to_string(),
                |message| crate::undecoded::words(&message),
            );
            return;
        }
        self.show_panel(Panel::Project);
        // M6.694: the PSDs among them read first, on threads of their own. (M6.1046: not the photos, which an import does
        // not read.)
        let documents = files
            .iter()
            .filter(|path| disccraft_photo::is_document(path));
        self.after_reading(documents.cloned().collect(), move |app| {
            app.import_dropped(&files, left_out)
        });
    }

    /// The `files` dropped or chosen imported, the last one selected. Those that could not be, and what else was dropped
    /// (`left_out`), are told (M6.1062: the count alone looked as if all had come).
    pub(crate) fn import_dropped(&mut self, files: &[PathBuf], mut left_out: Vec<PathBuf>) {
        let mut imported = 0usize;
        let mut last = None;
        for path in files {
            if let Some(id) = self.import_asset_id(path) {
                imported += 1;
                last = Some(id);
            } else {
                left_out.push(path.clone());
            }
        }
        if let Some(id) = last {
            self.select(Selection::Asset(AssetId(id)));
            self.active_panel = Some(Panel::Project);
        }
        if imported == 0 {
            // (Why the last one could not be.)
            return;
        }
        self.status = match left_out.first() {
            None => tlf!("Imported {count} files", count = imported),
            Some(first) => tlf!(
                "Imported {count} files. Not imported: {left} ({name} first).",
                count = imported,
                left = left_out.len(),
                name = first
                    .file_name()
                    .unwrap_or(first.as_os_str())
                    .to_string_lossy()
            ),
        };
    }
}

/// A veil over the window while files are dragged over it, with what a drop does.
fn paint_drop_hint(ctx: &egui::Context, hint: String) {
    let screen = ctx.content_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("file_drop_hint"),
    ));
    painter.rect_filled(screen, 0.0, crate::theme::black_alpha(140));
    let frame = screen.shrink(24.0);
    let _ = painter.rect_stroke(
        frame,
        DROP_RADIUS,
        egui::Stroke::new(crate::theme::THICK_LINE, crate::theme::DROP_ACCENT.get()),
        egui::StrokeKind::Inside,
    );
    painter.text(
        screen.center(),
        egui::Align2::CENTER_CENTER,
        hint,
        egui::FontId::proportional(DROP_TEXT),
        crate::theme::ON_CONTENT,
    );
}

#[cfg(test)]
mod tests {
    use super::{MAX_DROPPED_FILES, MEDIA_EXTENSIONS, is_media, media_files};
    use std::path::{Path, PathBuf};

    /// M6.797: every kind of picture the project takes can be chosen and dropped.
    #[test]
    fn every_kind_of_picture_is_taken() {
        for extension in disccraft_project::IMAGE_EXTENSIONS {
            assert!(MEDIA_EXTENSIONS.contains(&extension), "{extension}");
        }
    }

    /// M6.1044: what a camcorder or a recorder names its files can be chosen in both import dialogs; every name in them is
    /// one the project knows.
    #[test]
    fn camcorders_files_can_be_chosen() {
        let videos = super::video_extensions();
        for extension in [
            "mts", "m2t", "mod", "tod", "vro", "webm", "3gp", "mpe", "ecproj",
        ] {
            assert!(videos.contains(&extension), "{extension}");
        }
        for extension in ["wav", "m4b", "mpa", "png", "srt", "scraft"] {
            assert!(!videos.contains(&extension), "{extension}");
            assert!(MEDIA_EXTENSIONS.contains(&extension), "{extension}");
        }
        for extension in MEDIA_EXTENSIONS {
            let file = format!("file.{extension}");
            let kind = disccraft_project::AssetKind::guess_from_path(Path::new(&file));
            assert_ne!(kind, disccraft_project::AssetKind::Other, "{extension}");
        }
    }

    /// M6.1046: photos dropped on the window are in the project at once: they were all read first, each on a thread of its
    /// own, though an import does not read them.
    #[test]
    fn dropped_photos_are_not_read_first() {
        #![allow(clippy::unwrap_used)]
        const MARK: &str = "dropped-photos";
        let dir = disccraft_test_support::TempDir::new(MARK).unwrap();
        let photos: Vec<PathBuf> = (0..4)
            .map(|index| {
                let path = dir.path().join(format!("{index}.png"));
                let file = std::fs::File::create(&path).unwrap();
                let mut encoder = png::Encoder::new(file, 32, 32);
                encoder.set_color(png::ColorType::Rgb);
                let mut writer = encoder.write_header().unwrap();
                writer.write_image_data(&[90; 32 * 32 * 3]).unwrap();
                path
            })
            .collect();
        let mut window = crate::ui_test::Window::new();
        window.app.wait_reads = false;
        disccraft_photo::slow_reads_for_tests(MARK, std::time::Duration::from_secs(5));
        let _ = window.drop_files(&photos);
        let imported = window.app.session.project.assets.len();
        let reading = photos.iter().any(|path| disccraft_photo::is_reading(path));
        disccraft_photo::slow_reads_for_tests(MARK, std::time::Duration::ZERO);
        assert_eq!((imported, reading), (4, false));
    }

    /// M6.621: files dragged over the window are told how many a drop imports; a drop imports the media files (a
    /// dropped folder's too), selects the last in the Project panel and says how many; a drop of nothing DiscCraft
    /// imports says so.
    #[test]
    fn dropped_files_are_imported_and_others_are_told_apart() {
        #![allow(clippy::unwrap_used)]
        use crate::app::Selection;
        use crate::i18n::{tl, tlf};
        let dir =
            std::env::temp_dir().join(format!("disccraft-drop-window-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = dir.join("Folder");
        std::fs::create_dir_all(&folder).unwrap();
        let subtitles = |path: &Path| {
            std::fs::write(
                path,
                "1
00:00:00,500 --> 00:00:01,500
Hello
",
            )
            .unwrap();
        };
        let loose = dir.join("Loose.srt");
        subtitles(&loose);
        subtitles(&folder.join("One.srt"));
        subtitles(&folder.join("Two.srt"));
        let notes = dir.join("Notes.xyz");
        std::fs::write(&notes, "not media").unwrap();

        let mut window = crate::ui_test::Window::new();
        let _ = window.hover_files(&[loose.clone(), notes.clone()]);
        let hint = tlf!("Drop to import {count} items into the project", count = 2);
        assert!(window.shows(&hint), "{hint}: {:?}", window.shown);

        let _ = window.drop_files(std::slice::from_ref(&notes));
        assert_eq!(
            window.app.status,
            tl!("No files DiscCraft can import were dropped")
        );
        // M6.962: an access unit of Dolby TrueHD, with a name that says nothing.
        let surround = dir.join("Surround.thd");
        std::fs::write(&surround, b"\xC1\x08\0\0\xF8\x72\x6F\xBA\0\0").unwrap();
        let _ = window.drop_files(&[notes.clone(), surround]);
        assert_eq!(
            window.app.status,
            tlf!(
                "{name}: DiscCraft cannot decode {kind} sound",
                name = "Surround.thd",
                kind = "Dolby TrueHD"
            )
        );
        assert!(window.app.session.project.assets.is_empty());

        let _ = window.drop_files(&[loose, notes, folder]);
        let told = tlf!(
            "Imported {count} files. Not imported: {left} ({name} first).",
            count = 3,
            left = 1,
            name = "Notes.xyz"
        );
        assert_eq!(window.app.status, told);
        assert_eq!(window.app.session.project.assets.len(), 3);
        assert!(matches!(window.app.selection, Selection::Asset(_)));
        assert_eq!(
            window.app.active_panel,
            Some(crate::workspace::Panel::Project)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Media files are known by their extension (any case); a dropped folder gives its media files in name order,
    /// not its other files or subfolders.
    #[test]
    fn a_drop_keeps_the_media_files() -> Result<(), Box<dyn std::error::Error>> {
        assert!(is_media(Path::new("movie.MP4")) && is_media(Path::new("a/b/menu.psd")));
        assert!(!is_media(Path::new("notes.txt")) && !is_media(Path::new("noextension")));
        let dir = std::env::temp_dir().join(format!("disccraft-drop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub"))?;
        for name in ["b.png", "a.wav", "readme.txt", "sub/c.mp4"] {
            std::fs::write(dir.join(name), b"x")?;
        }
        let files = media_files(&[
            dir.clone(),
            PathBuf::from("clip.mov"),
            PathBuf::from("x.doc"),
        ]);
        assert_eq!(
            files.files,
            vec![
                dir.join("a.wav"),
                dir.join("b.png"),
                PathBuf::from("clip.mov")
            ]
        );
        assert_eq!(files.left_out, vec![PathBuf::from("x.doc")]);
        // More than one drop takes: the rest is told.
        let many: Vec<PathBuf> = (0..MAX_DROPPED_FILES + 3)
            .map(|at| PathBuf::from(format!("{at}.mov")))
            .collect();
        let files = media_files(&many);
        assert_eq!(files.files.len(), MAX_DROPPED_FILES);
        assert_eq!(
            files.left_out,
            many.get(MAX_DROPPED_FILES..).unwrap_or_default()
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
