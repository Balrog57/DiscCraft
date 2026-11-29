//! The files a project refers to (M9.79): what `disccraft-cli mcp` checks against its read roots when it opens a
//! project, so a project inside the roots cannot make DiscCraft read files outside them.

use crate::Project;

impl Project {
    /// Every file and folder path the project holds, as stored: the assets' files (menus' PSDs and motion movies
    /// are assets too), the transcoded files located for them, the pictures of picture subtitles, the ROM content
    /// folder, the disc label, and the dual-layer image last built. A new field that holds a path belongs here.
    #[must_use]
    pub fn file_references(&self) -> Vec<&str> {
        let mut paths: Vec<&str> = Vec::new();
        let settings = &self.settings;
        paths.extend(settings.rom_content.as_deref());
        paths.extend(settings.disc_label.as_deref());
        paths.extend(
            settings
                .image_layer_break
                .as_ref()
                .map(|built| built.image.as_str()),
        );
        for asset in self.assets.values() {
            paths.push(asset.path.as_str());
            for located in [&asset.located_dvd, &asset.located_bluray]
                .into_iter()
                .flatten()
            {
                paths.push(located.video.as_str());
                paths.extend(located.audio.as_deref());
            }
            for cue in asset.cues.iter().flatten() {
                paths.extend(cue.image.as_ref().map(|image| image.path.as_str()));
            }
        }
        paths.retain(|path| !path.is_empty());
        paths
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use crate::Project;
    use serde_json::{Value, json};

    /// Every string in `value` whose key names a file, however deep: the fields [`Project::file_references`]
    /// must list.
    fn path_strings<'a>(value: &'a Value, key: Option<&str>, found: &mut Vec<&'a str>) {
        match value {
            Value::Object(fields) => {
                for (name, inner) in fields {
                    path_strings(inner, Some(name), found);
                }
            }
            Value::Array(items) => {
                for item in items {
                    path_strings(item, key, found);
                }
            }
            Value::String(text) if text.starts_with("/refs/") => {
                assert!(key.is_some(), "{text}");
                found.push(text);
            }
            _ => {}
        }
    }

    /// A project with every path field filled with a `/refs/…` name: the serialised project's `/refs/` strings
    /// (wherever they ended up, under whatever key) are exactly the references, so a new path field that is left
    /// out of `file_references` fails here once it is filled in below.
    #[test]
    fn every_stored_path_is_a_reference() {
        let mut project = Project::default();
        project.settings.rom_content = Some("/refs/rom".to_owned());
        project.settings.disc_label = Some("/refs/label.designcraft".to_owned());
        project.settings.image_layer_break = Some(crate::ImageLayerBreak {
            image: "/refs/disc.iso".to_owned(),
            bytes: 1,
            found: crate::LayerBreak {
                sector: 1,
                total_sectors: 2,
                manual: false,
                place: None,
                requested_90k: None,
            },
        });
        let id = project
            .add_asset(std::path::Path::new("video.mpg"))
            .unwrap();
        let asset = project.assets.get_mut(&id).unwrap();
        asset.path = "/refs/video.mpg".to_owned();
        asset.located_dvd = Some(crate::LocatedTranscode {
            video: "/refs/dvd.m2v".to_owned(),
            audio: Some("/refs/dvd.ac3".to_owned()),
        });
        asset.located_bluray = Some(crate::LocatedTranscode {
            video: "/refs/bd.264".to_owned(),
            audio: None,
        });
        let mut cue: crate::SubtitleCue =
            serde_json::from_value(json!({ "start": 0, "end": 90000, "text": "" })).unwrap();
        cue.image = Some(crate::CueImage {
            path: "/refs/cue.png".to_owned(),
            area: [0, 0, 10, 10],
            colors: crate::ImageCueColors {
                background: [0, 0, 0],
                fill: [255, 255, 255],
                outline: [128, 128, 128],
            },
        });
        asset.cues = Some(vec![cue]);
        let value = serde_json::to_value(&project).unwrap();
        let mut stored = Vec::new();
        path_strings(&value, None, &mut stored);
        let mut listed = project.file_references();
        stored.sort_unstable();
        listed.sort_unstable();
        assert_eq!(listed, stored);
        assert_eq!(listed.len(), 8);
    }
}
