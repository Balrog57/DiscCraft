//! Files dragged in from the system (Explorer, Finder) and dropped on the window: imported into the project as
//! assets, as Encore imports files dropped on its Project panel. A dropped folder brings its media files (not its
//! subfolders). While files are dragged over the window, it says where they go.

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
pub(crate) const MEDIA_EXTENSIONS: [&str; 71] = [
    "mp4", "mov", "m4v", "avi", "mkv", "webm", "mxf", "m2v", "m1v", "mpg", "mpeg", "vob", "m2ts",
    "mts", "m2t", "ts", "dv", "dif", "ogv", "3gp", "3g2", "wav", "ac3", "eac3", "ec3", "dts",
    "mp3", "aac", "m4a", "mka", "mp2", "ogg", "oga", "opus", "flac", "aif", "aiff", "caf", "png",
    "jpg", "jpeg", "jpe", "bmp", "tif", "tiff", "psd", "psb", "pcraft", "svg", "heic", "heif",
    "hif", "avif", "webp", "gif", "tga", "srt", "vtt", "ass", "ssa", "scc", "mcc", "stl", "ttml",
    "dfxp", "smi", "sami", "idx", "sup", "ecproj", "scraft",
];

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

/// The media files of a drop: the dropped files themselves, and the media files directly inside dropped folders
/// (in name order); other files are left out. At most [`MAX_DROPPED_FILES`].
pub(crate) fn media_files(dropped: &[PathBuf]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for path in dropped {
        if path.is_dir() {
            let mut inside: Vec<PathBuf> = std::fs::read_dir(path)
                .map(|entries| {
                    entries
                        .filter_map(Result::ok)
                        .map(|entry| entry.path())
                        .filter(|entry| entry.is_file() && is_media(entry))
                        .collect()
                })
                .unwrap_or_default();
            inside.sort();
            files.extend(inside);
        } else if is_dropped_media(path) {
            files.push(path.clone());
        }
    }
    files.truncate(MAX_DROPPED_FILES);
    files
}

impl DiscCraftApp {
    /// Imports files dropped on the window (and while they are dragged over it, says that a drop imports them).
    pub(crate) fn accept_dropped_files(&mut self, ctx: &egui::Context) {
        let hovering = ctx.input(|i| i.raw.hovered_files.len());
        if hovering > 0 {
            paint_drop_hint(ctx, hovering);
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
        let files = media_files(&dropped);
        if files.is_empty() {
            self.status = tl!("No files DiscCraft can import were dropped").to_string();
            return;
        }
        self.show_panel(Panel::Project);
        // M6.694: the PSDs and pictures among them read first, on threads of their own.
        self.after_reading(files.clone(), move |app| app.import_dropped(&files));
    }

    /// The dropped `files` imported, the last one selected.
    fn import_dropped(&mut self, files: &[std::path::PathBuf]) {
        let mut imported = 0usize;
        let mut last = None;
        for path in files {
            if let Some(id) = self.import_asset_id(path) {
                imported += 1;
                last = Some(id);
            }
        }
        if let Some(id) = last {
            self.select(Selection::Asset(AssetId(id)));
            self.active_panel = Some(Panel::Project);
        }
        if imported > 0 {
            self.status = tlf!("Imported {count} files", count = imported);
        }
    }
}

/// A veil over the window while files are dragged over it, with what a drop does.
fn paint_drop_hint(ctx: &egui::Context, count: usize) {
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
        tlf!(
            "Drop to import {count} items into the project",
            count = count
        ),
        egui::FontId::proportional(DROP_TEXT),
        crate::theme::ON_CONTENT,
    );
}

#[cfg(test)]
mod tests {
    use super::{MEDIA_EXTENSIONS, is_media, media_files};
    use std::path::{Path, PathBuf};

    /// M6.797: every kind of picture the project takes can be chosen and dropped.
    #[test]
    fn every_kind_of_picture_is_taken() {
        for extension in disccraft_project::IMAGE_EXTENSIONS {
            assert!(MEDIA_EXTENSIONS.contains(&extension), "{extension}");
        }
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
        assert!(window.app.session.project.assets.is_empty());

        let _ = window.drop_files(&[loose, notes, folder]);
        assert_eq!(window.app.status, tlf!("Imported {count} files", count = 3));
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
            files,
            vec![
                dir.join("a.wav"),
                dir.join("b.png"),
                PathBuf::from("clip.mov")
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
