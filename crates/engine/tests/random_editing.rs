//! Long random editing sessions: projects of several kinds are edited with every command that changes a project, with
//! parameters a careful user sends (ids that exist, times inside the clips, names and colours; now and then a value at
//! the edge or past it), and what must hold of any project is checked as they go:
//!
//! - nothing in the project points at something that is not there (`audit`);
//! - a command that fails leaves the project and the undo steps as they were, one that changes nothing makes no step;
//! - undo gives back each state there was, redo each state there was after it;
//! - a project saved and opened is the same project, and saved again the same file;
//! - a copy of an item is the item, but for its name, its number and its links to itself.
//!
//! `DISCCRAFT_EDIT_SEEDS` sets how many sessions are run, `DISCCRAFT_EDIT_FIRST` the first one's number,
//! `DISCCRAFT_EDIT_STEPS` how many commands each has; `DISCCRAFT_EDIT_TRACE=1` prints every command.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use disccraft_engine::{CommandSpec, Session, commands};
use disccraft_project::Project;
use disccraft_test_support::TempDir;
use serde_json::{Value, json};

mod editing;
use editing::audit::audit;
use editing::params::{Dice, parameters};

/// Commands not run here: those that change no project or leave the one being edited are not edits; a disc to import
/// from, a FilmCraft project, an image script and an EffectCraft project are not among the files.
const LEFT_OUT: [&str; 9] = [
    // The window fixes it once the project is made, as Encore does.
    "disc.setStandard",
    "timeline.importBluray",
    "timeline.addBluraySubtitle",
    "menu.importBluray",
    "timeline.importFilmCraftMarkers",
    "subtitle.importImageScript",
    "asset.setComposition",
    "flowchart.link",
    "asset.setPath",
];

fn number(variable: &str, usual: u64) -> u64 {
    std::env::var(variable)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(usual)
}

/// What an editing session has done.
struct Editing<'a> {
    session: Session,
    dice: Dice,
    files: &'a [PathBuf],
    /// The states the undo steps go back to, oldest first.
    past: Vec<Project>,
    /// The states the redo steps bring, farthest first.
    future: Vec<Project>,
    log: Vec<String>,
    /// How often each command worked, and how often it was refused, with the last reason.
    counts: &'a mut BTreeMap<&'static str, (u32, u32, String)>,
}

impl Editing<'_> {
    /// Runs a command and checks what holds after any command.
    fn run(&mut self, spec: &CommandSpec, params: &Value) -> Result<Option<Value>, String> {
        let before = self.session.project.clone();
        let steps = (self.session.undo_depth(), self.session.redo_depth());
        if std::env::var_os("DISCCRAFT_EDIT_TRACE").is_some() {
            eprintln!("{} {params}", spec.id);
        }
        let result = self.session.execute(spec.id, params);
        self.log.push(format!(
            "{} {params}{}",
            spec.id,
            result
                .as_ref()
                .err()
                .map_or(String::new(), |error| format!("   ! {error}"))
        ));
        let count = self.counts.entry(spec.id).or_default();
        let now = (self.session.undo_depth(), self.session.redo_depth());
        let changed = self.session.project != before;
        match &result {
            Ok(_) => count.0 += 1,
            Err(error) => {
                count.1 += 1;
                count.2.clone_from(error);
                if changed || now != steps {
                    return Err(format!(
                        "{} failed and left something changed: {error}",
                        spec.id
                    ));
                }
            }
        }
        if changed {
            self.past.push(before);
            self.future.clear();
            if self.past.len() > disccraft_engine::UNDO_LIMIT {
                let _ = self.past.remove(0);
            }
        }
        let expected = (self.past.len(), self.future.len());
        if now != expected {
            return Err(format!(
                "{}: {now:?} undo and redo steps, not {expected:?}",
                spec.id
            ));
        }
        if changed {
            let wrong = audit(&mut self.session);
            if !wrong.is_empty() {
                return Err(wrong.join("\n"));
            }
        }
        Ok(result.ok())
    }

    /// Puts something of everything into the items there are.
    fn fill(&mut self) -> Result<(), String> {
        for id in [
            "timeline.addAudioTrack",
            "timeline.addAudioClip",
            "timeline.addSubtitleTrack",
            "timeline.addChapter",
            "timeline.addChapter",
            "timeline.appendVideo",
            "timeline.addChapter",
            "chapterplaylist.create",
            "chapterplaylist.addChapter",
            "playlist.addItem",
            "menu.addButton",
            "menu.addButton",
            "menu.addButton",
            "menu.addText",
            "menu.addImage",
            "menu.addShape",
            "slideshow.addSlide",
            "slideshow.addSlide",
            "slideshow.addAudioClip",
            "project.createFolder",
            "menu.import",
            "library.newMenu",
        ] {
            let spec = commands().iter().find(|spec| spec.id == id).unwrap();
            if let Some(params) = parameters(spec, &mut self.session, self.files, &mut self.dice) {
                let _ = self.run(spec, &params)?;
            }
        }
        Ok(())
    }

    fn undo(&mut self) -> Result<(), String> {
        let Some(state) = self.past.pop() else {
            return Ok(());
        };
        self.log.push("undo".to_owned());
        self.future.push(self.session.project.clone());
        self.session.undo()?;
        same(&self.session.project, &state).map_err(|error| format!("undo: {error}"))
    }

    fn redo(&mut self) -> Result<(), String> {
        let Some(state) = self.future.pop() else {
            return Ok(());
        };
        self.log.push("redo".to_owned());
        self.past.push(self.session.project.clone());
        self.session.redo()?;
        same(&self.session.project, &state).map_err(|error| format!("redo: {error}"))
    }

    /// A random command, or a step back or forward.
    fn step(&mut self, all: &[&'static CommandSpec]) -> Result<(), String> {
        match self.dice.below(24) {
            0 => {
                for _ in 0..=self.dice.below(4) {
                    self.undo()?;
                }
                return Ok(());
            }
            1 => {
                for _ in 0..=self.dice.below(4) {
                    self.redo()?;
                }
                return Ok(());
            }
            _ => {}
        }
        let found = (0..8).find_map(|_| {
            let spec = all[self.dice.below(all.len())];
            parameters(spec, &mut self.session, self.files, &mut self.dice)
                .map(|params| (spec, params))
        });
        let Some((spec, params)) = found else {
            return Ok(());
        };
        // What removes or replaces whole items comes less often, so that the project grows.
        if matches!(
            spec.id,
            "project.remove" | "menu.replace" | "menu.removeButtons" | "timeline.removeVideo"
        ) && self.dice.below(3) > 0
        {
            return Ok(());
        }
        let before = self.session.project.clone();
        let answer = self.run(spec, &params)?;
        if let Some(answer) = answer
            && spec.id == "project.duplicate"
        {
            copied(&before, &self.session.project, &params, &answer)?;
        }
        Ok(())
    }
}

/// Whether two projects are the same, as values and as they are saved.
fn same(found: &Project, expected: &Project) -> Result<(), String> {
    let text = |project: &Project| disccraft_project::to_json(project).unwrap();
    let (found_text, expected_text) = (text(found), text(expected));
    if let Some((line, (found, expected))) = found_text
        .lines()
        .zip(expected_text.lines())
        .enumerate()
        .find(|(_, (found, expected))| found != expected)
    {
        return Err(format!(
            "line {}: {} instead of {}",
            line + 1,
            found.trim(),
            expected.trim()
        ));
    }
    if found_text.len() != expected_text.len() || found != expected {
        return Err("another project".to_owned());
    }
    Ok(())
}

/// Checks a copy of an item: the same but for its name, its number and the links it had to itself.
fn copied(before: &Project, after: &Project, params: &Value, answer: &Value) -> Result<(), String> {
    let (from, to) = (
        params["id"].as_u64().unwrap(),
        answer["id"].as_u64().unwrap(),
    );
    let kind = params["kind"].as_str().unwrap();
    let place = |project: &Project, id: u64| -> Value {
        let value = serde_json::to_value(project).unwrap();
        let list = match kind {
            "chapterPlaylist" => "chapterPlaylists",
            "timeline" => "timelines",
            "slideshow" => "slideshows",
            "playlist" => "playlists",
            _ => "menus",
        };
        value["project"]
            .get(list)
            .or_else(|| value.get(list))
            .and_then(|list| list.get(id.to_string()))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let pages = |project: &Project, id: u64| -> Vec<u64> {
        if kind == "menu" {
            project
                .menu_pages(disccraft_project::MenuId(id))
                .iter()
                .map(|page| page.0)
                .collect()
        } else {
            vec![id]
        }
    };
    let (originals, copies) = (pages(before, from), pages(after, to));
    if originals.len() != copies.len() {
        return Err(format!(
            "a copy of {} pages has {}",
            originals.len(),
            copies.len()
        ));
    }
    let twins: BTreeMap<u64, u64> = originals
        .iter()
        .copied()
        .zip(copies.iter().copied())
        .collect();
    for (original, copy) in &twins {
        let mut expected = place(before, *original);
        let found = place(after, *copy);
        expected["id"] = json!(copy);
        expected["name"] = found["name"].clone();
        renumber(&mut expected, kind, &twins);
        if let Some(page) = expected.get("pageOf").and_then(Value::as_u64)
            && let Some(twin) = twins.get(&page)
        {
            expected["pageOf"] = json!(twin);
        }
        if expected != found {
            return Err(format!(
                "the copy of {kind} {original} is another: {found}\nnot {expected}"
            ));
        }
        if place(before, *original) != place(after, *original) {
            return Err(format!("{kind} {original} changed with its copy"));
        }
    }
    Ok(())
}

/// Every `{ "<key>": id }` link in `value` whose id has a twin goes to the twin.
fn renumber(value: &mut Value, key: &str, twins: &BTreeMap<u64, u64>) {
    match value {
        Value::Object(fields) => {
            for (name, inner) in fields.iter_mut() {
                if name == key
                    && let Some(twin) = inner.as_u64().and_then(|id| twins.get(&id))
                {
                    *inner = json!(twin);
                } else {
                    renumber(inner, key, twins);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| renumber(item, key, twins)),
        _ => {}
    }
}

/// The project saved and opened, and opened again once its folder, with its files, is somewhere else.
fn saved_and_opened(session: &mut Session, dir: &Path) -> Result<(), String> {
    let path = dir.join("project.dcproj");
    let again = dir.join("again.dcproj");
    session.save(Some(&path))?;
    let mut opened = Session::open(&path)?;
    opened.project.words = session.project.words;
    same(&opened.project, &session.project).map_err(|error| format!("opened: {error}"))?;
    disccraft_project::save(&opened.project, &again).map_err(|error| error.to_string())?;
    if std::fs::read(&path).unwrap() != std::fs::read(&again).unwrap() {
        return Err("the opened project is saved as another file".to_owned());
    }
    // (A folder with open files cannot be renamed on Windows: the project is given a folder that is gone instead.)
    let there = |dir: &Path| {
        let text = serde_json::to_string(dir).unwrap();
        text.trim_matches('"').to_owned()
    };
    let text = std::fs::read_to_string(&path).unwrap();
    let away = dir.with_file_name("away");
    let path = away.join("project.dcproj");
    let gone = there(&dir.with_file_name("gone"));
    std::fs::write(&path, text.replace(&there(dir), &gone)).unwrap();
    let found = Session::open(&path)?;
    let found = disccraft_project::to_json(&found.project).unwrap();
    let expected = disccraft_project::to_json(&opened.project).unwrap();
    let expected = expected.replace(&there(dir), &there(&away));
    for (found, expected) in found.lines().zip(expected.lines()) {
        if found != expected {
            return Err(format!(
                "moved: {} instead of {}",
                found.trim(),
                expected.trim()
            ));
        }
    }
    Ok(())
}

/// A session: a new project with the files of folder `dir`, edited `steps` times.
fn edit(
    seed: u64,
    (dir, files): (&Path, &[PathBuf]),
    steps: u64,
    counts: &mut BTreeMap<&'static str, (u32, u32, String)>,
) -> Result<(), String> {
    let all: Vec<&'static CommandSpec> = commands()
        .iter()
        .filter(|spec| spec.journal && !LEFT_OUT.contains(&spec.id))
        .collect();
    let dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut editing = Editing {
        session: Session::new(),
        dice,
        files,
        past: Vec::new(),
        future: Vec::new(),
        log: Vec::new(),
        counts,
    };
    let kind = if seed.is_multiple_of(2) {
        "bluRay"
    } else {
        "dvd"
    };
    let _ = editing
        .session
        .execute("file.new", &json!({ "kind": kind, "standard": "ntsc" }))
        .unwrap();
    let find = |id: &str| commands().iter().find(|spec| spec.id == id).unwrap();
    let mut made = || -> Result<(), String> {
        for file in files {
            if file
                .extension()
                .is_some_and(|end| end != "psd" && end != "json")
            {
                let _ = editing.run(find("asset.import"), &json!({ "path": file }))?;
            }
        }
        // Something to edit from the start: a third of the sessions have it all, the others what comes.
        for round in 0..2 {
            let video = editing
                .session
                .project
                .assets
                .values()
                .find(|asset| asset.kind == disccraft_project::AssetKind::Video)
                .map(|asset| asset.id.0);
            let _ = editing.run(find("timeline.create"), &json!({ "asset": video }))?;
            let _ = editing.run(find("menu.create"), &json!({}))?;
            let _ = editing.run(find("slideshow.create"), &json!({}))?;
            let _ = editing.run(find("playlist.create"), &json!({}))?;
            if seed % 3 == round {
                editing.fill()?;
            }
        }
        for _ in 0..steps {
            editing.step(&all)?;
        }
        // All the way back, and all the way to the end again.
        while !editing.future.is_empty() {
            editing.redo()?;
        }
        let end = editing.session.project.clone();
        while !editing.past.is_empty() {
            editing.undo()?;
        }
        if editing.session.can_undo() {
            return Err("there is more to undo".to_owned());
        }
        while !editing.future.is_empty() {
            editing.redo()?;
        }
        same(&editing.session.project, &end)?;
        saved_and_opened(&mut editing.session, dir)
    };
    made().map_err(|error| {
        let log = &editing.log;
        format!(
            "{error}\nafter:\n  {}",
            log[log.len().saturating_sub(14)..].join("\n  ")
        )
    })
}

#[test]
fn projects_stay_whole_through_long_random_editing() {
    let dir = TempDir::new("random-editing").unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let files = editing::files::write(&home);
    let away = dir.path().join("away");
    std::fs::create_dir(&away).unwrap();
    for file in &files {
        let _ = std::fs::copy(file, away.join(file.file_name().unwrap())).unwrap();
    }
    let (first, count, steps) = (
        number("DISCCRAFT_EDIT_FIRST", 1),
        number("DISCCRAFT_EDIT_SEEDS", 12),
        number("DISCCRAFT_EDIT_STEPS", 120),
    );
    let mut counts = BTreeMap::new();
    let mut failed: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    for seed in first..first + count {
        if let Err(error) = edit(seed, (&home, &files), steps, &mut counts) {
            let key = error.lines().next().unwrap_or_default().to_owned();
            let seeds = failed.entry(key).or_default();
            if seeds.is_empty() {
                eprintln!("session {seed}: {error}\n");
            }
            seeds.push(seed);
        }
    }
    if std::env::var_os("DISCCRAFT_EDIT_COUNTS").is_some() {
        for (id, (worked, refused, reason)) in &counts {
            eprintln!("{id}: {worked} worked, {refused} refused ({reason})");
        }
    }
    for (error, seeds) in &failed {
        eprintln!(
            "{}x {error}  {:?}",
            seeds.len(),
            &seeds[..seeds.len().min(6)]
        );
    }
    assert!(failed.is_empty(), "{} kinds of failure", failed.len());
}
