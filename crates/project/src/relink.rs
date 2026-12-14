//! M6.885: the files of a project that moved together. When one of them is found again (Replace Asset), the others that
//! are gone are looked for where they stood beside it.

use std::path::{Component, Path, PathBuf};

use crate::{AssetId, Project};

/// Whether two parts of a path are the same one (Windows paths do not care about case).
fn same(one: Component<'_>, other: Component<'_>) -> bool {
    if cfg!(windows) {
        let text = |part: Component<'_>| part.as_os_str().to_string_lossy().to_lowercase();
        text(one) == text(other)
    } else {
        one == other
    }
}

/// The folder a file at `old`, now at `new`, and all that stood beside it moved from, and the one it moved to: the
/// highest ones with the same folders in them. `None` when they are the same (the file was renamed).
fn moved_folder(old: &Path, new: &Path) -> Option<(PathBuf, PathBuf)> {
    let mut from: Vec<Component<'_>> = old.parent()?.components().collect();
    let mut to: Vec<Component<'_>> = new.parent()?.components().collect();
    while let (Some(one @ Component::Normal(_)), Some(other @ Component::Normal(_))) =
        (from.last(), to.last())
        && same(*one, *other)
    {
        let _ = (from.pop(), to.pop());
    }
    let unmoved = from.len() == to.len() && from.iter().zip(&to).all(|(a, b)| same(*a, *b));
    (!unmoved).then(|| (from.iter().collect(), to.iter().collect()))
}

/// Where `path` is when the folder `from` moved to `to`; `None` when it was not in it.
fn moved(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let mut parts = path.components();
    for folder in from.components() {
        if !same(folder, parts.next()?) {
            return None;
        }
    }
    Some(to.join(parts.as_path()))
}

impl Project {
    /// Looks for the project's other files that are gone, now that one of them was found at `new` in place of `old`:
    /// in the place they had beside it. The assets that were found (they are no longer offline); the pictures of
    /// picture subtitles, located transcoded files, the ROM content folder, the disc label and the image last built
    /// are looked for too. Nothing is when `old` is still there.
    pub fn find_moved_with(&mut self, old: &Path, new: &Path) -> Vec<AssetId> {
        let Some((from, to)) = moved_folder(old, new).filter(|_| !old.exists()) else {
            return Vec::new();
        };
        let find = |path: &str| {
            let path = Path::new(path);
            (!path.as_os_str().is_empty() && !path.exists())
                .then(|| moved(path, &from, &to))
                .flatten()
                .filter(|found| found.exists())
        };
        let text = |found: PathBuf| found.to_string_lossy().into_owned();
        let mut assets = Vec::new();
        for asset in self.assets.values_mut() {
            if let Some(found) = find(&asset.path)
                && found.is_file()
                && asset.kind.may_be(&found)
            {
                asset.path = text(found);
                asset.offline = false;
                assets.push(asset.id);
            }
            for cue in asset.cues.iter_mut().flatten() {
                if let Some(image) = &mut cue.image
                    && let Some(found) = find(&image.path)
                {
                    image.path = text(found);
                }
            }
            for located in [&mut asset.located_dvd, &mut asset.located_bluray] {
                let Some(located) = located else { continue };
                if let Some(found) = find(&located.video) {
                    located.video = text(found);
                }
                if let Some(audio) = &mut located.audio
                    && let Some(found) = find(audio)
                {
                    *audio = text(found);
                }
            }
        }
        let settings = &mut self.settings;
        for path in [&mut settings.rom_content, &mut settings.disc_label] {
            if let Some(path) = path
                && let Some(found) = find(path)
            {
                *path = text(found);
            }
        }
        if let Some(built) = &mut settings.image_layer_break
            && let Some(found) = find(&built.image)
        {
            built.image = text(found);
        }
        assets
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::moved_folder;
    use crate::{CueImage, CueLook, ImageCueColors, Project, SubtitleCue};
    use disccraft_test_support::TempDir;
    use filmcraft_time::Tick;
    use std::path::{Path, PathBuf};

    #[test]
    fn the_folder_that_moved_is_the_highest_one() {
        let of = |old: &str, new: &str| {
            moved_folder(Path::new(old), Path::new(new))
                .map(|(from, to)| (from.to_path_buf(), to.to_path_buf()))
        };
        let folders = |from: &str, to: &str| Some((PathBuf::from(from), PathBuf::from(to)));
        assert_eq!(
            of("/disk/film/media/a.mp4", "/other/film/media/a.mp4"),
            folders("/disk", "/other")
        );
        assert_eq!(
            of("/disk/film/media/a.mp4", "/disk/film/clips/b.mp4"),
            folders("/disk/film/media", "/disk/film/clips")
        );
        assert_eq!(of("/disk/a.mp4", "/disk/b.mp4"), None);
    }

    /// M6.885: one file found again brings back the others that moved with it, those in folders beside it too, and only
    /// those that are gone; a file of another kind with the name is not taken.
    #[test]
    fn files_that_moved_together_are_found_together() {
        let dir = TempDir::new("relink").unwrap();
        let old = dir.join("media");
        std::fs::create_dir_all(old.join("sub")).unwrap();
        for file in ["a.png", "b.png", "sub/c.png", "d.png", "cue.png", "s.srt"] {
            std::fs::write(old.join(file), b"\x89PNG\r\n\x1a\n").unwrap();
        }
        std::fs::write(old.join("s.srt"), b"1\n").unwrap();
        let stays = dir.join("stays.png");
        std::fs::write(&stays, b"\x89PNG\r\n\x1a\n").unwrap();
        let mut project = Project::default();
        let [a, b, c, d] = ["a.png", "b.png", "sub/c.png", "d.png"]
            .map(|file| project.add_asset(&old.join(file)).unwrap());
        let other = project.add_asset(&stays).unwrap();
        let subtitle = project.add_asset(&old.join("s.srt")).unwrap();
        // M6.1044: sound alone in an MP4: its first bytes do not say that it is no video.
        let mp4 = b"\0\0\0\x10ftypisom\0\0\0\0";
        std::fs::write(old.join("sound.mp4"), mp4).unwrap();
        let sound = project.add_asset(&old.join("sound.mp4")).unwrap();
        project.assets.get_mut(&sound).unwrap().kind = crate::AssetKind::Audio;
        project.assets.get_mut(&subtitle).unwrap().cues = Some(vec![SubtitleCue {
            start: Tick::ZERO,
            end: Tick::ZERO,
            text: String::new(),
            look: CueLook::default(),
            image: Some(CueImage {
                path: old.join("cue.png").to_string_lossy().into_owned(),
                area: [0; 4],
                colors: ImageCueColors {
                    background: [0; 3],
                    fill: [1; 3],
                    outline: [2; 3],
                },
            }),
        }]);
        project.settings.rom_content = Some(old.join("sub").to_string_lossy().into_owned());

        let new = dir.join("clips");
        std::fs::rename(&old, &new).unwrap();
        // A sound with the picture's name.
        std::fs::write(new.join("d.png"), b"RIFF\x24\0\0\0WAVEfmt \x10\0\0\0").unwrap();
        for asset in project.assets.values_mut() {
            asset.offline = !Path::new(&asset.path).is_file();
        }
        project.relink_asset(a, &new.join("a.png")).unwrap();
        let found = project.find_moved_with(&old.join("a.png"), &new.join("a.png"));
        let path = |project: &Project, id| PathBuf::from(&project.assets[&id].path);
        assert_eq!(path(&project, b), new.join("b.png"));
        assert_eq!(path(&project, c), new.join("sub").join("c.png"));
        assert_eq!(path(&project, other), stays);
        assert!(found.contains(&b) && found.contains(&c) && found.contains(&subtitle));
        assert!(found.contains(&sound));
        assert!(!found.contains(&other) && !found.contains(&a));
        let cues = project.assets[&subtitle].cues.as_ref().unwrap();
        let picture = cues[0].image.as_ref().unwrap();
        assert_eq!(PathBuf::from(&picture.path), new.join("cue.png"));
        let rom = project.settings.rom_content.as_ref().unwrap();
        assert_eq!(PathBuf::from(rom), new.join("sub"));
        assert!(!project.assets[&b].offline);
        assert!(project.assets[&d].offline && !found.contains(&d));
    }
}
