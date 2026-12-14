use crate::params::{opt_str, opt_value, req_str};
use crate::{CommandResult, CommandSpec, Session};
use disccraft_project::{Capacity, DiscKind, Project, VideoStandard};
use serde_json::Value;
use std::path::{Path, PathBuf};

use super::{always_enabled, empty_object, object};

pub(crate) const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: "file.new",
        label: "New Project",
        menu: &["File"],
        shortcut: Some("Ctrl+N"),
        params: r#"{"kind"?: "dvd"|"bluRay", "standard"?: "ntsc"|"pal", "discardChanges"?: bool (in the open window: lose its unsaved changes)}"#,
        enabled: always_enabled,
        run: run_new,
        journal: false,
    },
    CommandSpec {
        id: "file.open",
        label: "Open Project",
        menu: &["File"],
        shortcut: Some("Ctrl+O"),
        params: r#"{"path": string, "discardChanges"?: bool (in the open window: lose its unsaved changes)}"#,
        enabled: always_enabled,
        run: run_open,
        journal: false,
    },
    CommandSpec {
        id: "file.save",
        label: "Save",
        menu: &["File"],
        shortcut: Some("Ctrl+S"),
        params: r#"{"path"?: string} → {"path", "leftBehind"?: [string] (files of the project that could not be put beside it and are still in the temporary folder)}"#,
        enabled: always_enabled,
        run: run_save,
        journal: false,
    },
    CommandSpec {
        id: "file.saveAs",
        label: "Save As",
        menu: &["File"],
        shortcut: Some("Ctrl+Shift+S"),
        params: r#"{"path": string} → {"path", "leftBehind"?: [string] (files of the project that could not be put beside it and are still in the temporary folder)}"#,
        enabled: always_enabled,
        run: run_save_as,
        journal: false,
    },
];

fn parse_kind(value: &Value) -> Result<DiscKind, String> {
    serde_json::from_value(value.clone())
        .map_err(|error| format!("parameter \"kind\" must be \"dvd\" or \"bluRay\": {error}"))
}

fn parse_standard(value: &Value) -> Result<VideoStandard, String> {
    serde_json::from_value(value.clone())
        .map_err(|error| format!("parameter \"standard\" must be \"ntsc\" or \"pal\": {error}"))
}

fn run_new(session: &mut Session, params: &Value) -> CommandResult {
    let mut project = Project::default();

    if let Some(value) = opt_value(params, "kind") {
        let kind = parse_kind(value)?;
        project.settings.kind = kind;
        project.settings.capacity = match kind {
            DiscKind::Dvd => Capacity::Dvd5,
            DiscKind::BluRay => Capacity::Bd25,
        };
    }

    if let Some(value) = opt_value(params, "standard") {
        project.settings.standard = parse_standard(value)?;
    }

    session.reset(project);
    session.path = None;
    session.changed();
    Ok(empty_object())
}

fn run_open(session: &mut Session, params: &Value) -> CommandResult {
    let path = req_str(params, "path")?;
    let opened = Session::open(Path::new(&path)).map_err(|error| format!("file.open: {error}"))?;

    session.reset(opened.project);
    session.path = Some(PathBuf::from(&path));
    session.dirty = opened.dirty;

    Ok(object(&[("path", Value::String(path))]))
}

fn run_save(session: &mut Session, params: &Value) -> CommandResult {
    let given = opt_str(params, "path")?;
    let target = match given {
        Some(path) => PathBuf::from(path),
        None => session
            .path
            .clone()
            .ok_or_else(|| "file.save: no path known".to_string())?,
    };

    let saved = session
        .save(Some(&target))
        .map_err(|error| format!("file.save: {error}"))?;
    Ok(saved_at(session, &saved))
}

/// What saving answers: where the project is and, when there are such (M6.1059: the window says it too), the files it
/// uses that could not be put beside it and are still in the temporary folder.
fn saved_at(session: &Session, saved: &Path) -> Value {
    let text = |path: &Path| Value::String(path.to_string_lossy().into_owned());
    let left = session.left_behind();
    let mut answer = vec![("path", text(saved))];
    if !left.is_empty() {
        let left = left.iter().map(|file| text(file)).collect();
        answer.push(("leftBehind", Value::Array(left)));
    }
    object(&answer)
}

fn run_save_as(session: &mut Session, params: &Value) -> CommandResult {
    let path = req_str(params, "path")?;
    let saved = session
        .save(Some(Path::new(&path)))
        .map_err(|error| format!("file.saveAs: {error}"))?;
    Ok(saved_at(session, &saved))
}
