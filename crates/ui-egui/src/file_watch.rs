//! The project's files while it is open (M6.1062): a USB stick pulled out or a network drive gone, a folder moved in
//! Explorer, a file another program still holds, and all of that put right again. The files used to be looked for once,
//! when the project was opened: one gone since looked as if it were there until a build failed on it, and one that came
//! back stayed "offline" until the project was opened again.
//!
//! They are looked for when the window gets the focus (one who moves files or connects a drive comes back from somewhere
//! else), when files are new to the project, and every few seconds while one cannot be had. On a thread of its own: a
//! network drive that does not answer takes its time to say so.
//!
//! M6.1080: a file that another app has saved meanwhile (a photo made brighter, a menu's PSD) is read again: the menus,
//! slides and thumbnails went on showing the one there was. Only a file opened with Edit Original was followed.

use crate::app::DiscCraftApp;
use crate::i18n::tlf;
use disccraft_project::AssetId;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, SystemTime};

/// How long until files that cannot be had are looked for again, seconds.
const AGAIN: f64 = 5.0;
/// How long until a file being saved is looked at again, seconds.
const SETTLING: f64 = 1.0;
/// A file changed less than this ago may be one that is still being written: it is read once nothing has come for so long.
const SETTLED: Duration = Duration::from_secs(2);

/// How a look finds a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Found {
    There,
    Gone,
    /// There, but another program has it for itself, or it may not be read.
    Held,
}

impl Found {
    fn of(path: &Path) -> Self {
        if !path.exists() {
            Self::Gone
        } else if path.is_dir() || std::fs::File::open(path).is_ok() {
            Self::There
        } else {
            Self::Held
        }
    }
}

/// What a look says of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seen {
    found: Found,
    /// Its length and when it was changed: others once another app has saved it.
    stamp: Option<(u64, SystemTime)>,
}

impl Seen {
    fn of(path: &Path) -> Self {
        let file = std::fs::metadata(path).ok();
        let file = file.filter(std::fs::Metadata::is_file);
        Self {
            found: Found::of(path),
            stamp: file.and_then(|file| Some((file.len(), file.modified().ok()?))),
        }
    }

    /// Whether the file is there in this look and in the one before it, and not the same.
    fn saved_since(&self, before: Option<&Self>) -> bool {
        let there = |seen: &Self| seen.stamp.filter(|_| seen.found == Found::There);
        let now = there(self);
        now.is_some() && before.and_then(there).is_some_and(|then| now != Some(then))
    }

    /// Whether the file has just been written to. (A time to come, of another computer's clock, says nothing.)
    fn is_fresh(&self) -> bool {
        let age = self.stamp.and_then(|(_, at)| at.elapsed().ok());
        age.is_some_and(|age| age < SETTLED)
    }
}

/// What is known of the files of the project's assets.
#[derive(Default)]
pub(crate) struct FileWatch {
    /// The answers of the look going on.
    looking: Option<Receiver<BTreeMap<String, Seen>>>,
    /// How the last look found each file.
    seen: BTreeMap<String, Seen>,
    /// When the last look began (the window's clock).
    at: f64,
    /// Whether the window had the focus on the last pass.
    focused: bool,
    /// The last look found a file that another app has just saved, or is saving.
    settling: bool,
}

impl FileWatch {
    /// How the last look found the file at `path`.
    fn found(&self, path: &str) -> Option<Found> {
        self.seen.get(path).map(|seen| seen.found)
    }

    /// The files found by a look that is over.
    fn answer(&mut self) -> Option<BTreeMap<String, Seen>> {
        match self.looking.as_ref()?.try_recv() {
            Ok(found) => {
                self.looking = None;
                Some(found)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.looking = None;
                None
            }
        }
    }
}

impl DiscCraftApp {
    /// Whether a file of the project is gone, or held by another program.
    pub(crate) fn files_amiss(&self) -> bool {
        let files = &self.file_watch;
        let mut assets = self.session.project.assets.values();
        assets.any(|asset| asset.offline || files.found(&asset.path) == Some(Found::Held))
    }

    /// Looks for the project's files when it is time to, and takes in what was found.
    pub(crate) fn watch_files(&mut self, ctx: &egui::Context) {
        let (now, focused) = ctx.input(|input| (input.time, input.focused));
        let came_back = focused && !self.file_watch.focused;
        self.file_watch.focused = focused;
        let (mut amiss, mut unlike) = (false, false);
        for asset in self.session.project.assets.values() {
            let of = self.file_watch.found(&asset.path);
            amiss |= asset.offline || of == Some(Found::Held);
            // New to the project, or brought back by an undo as it was noted before.
            unlike |= of.is_none_or(|of| (of == Found::Gone) != asset.offline);
        }
        let again = match (self.file_watch.settling, amiss) {
            (true, _) => Some(SETTLING),
            (false, true) => Some(AGAIN),
            (false, false) => None,
        };
        let again = again.filter(|_| focused);
        let due =
            came_back || unlike || again.is_some_and(|again| now - self.file_watch.at >= again);
        if due && self.file_watch.looking.is_none() {
            self.file_watch.at = now;
            self.look_for_files(ctx);
        }
        if let Some(again) = again {
            ctx.request_repaint_after(Duration::from_secs_f64(again));
        }
        if let Some(seen) = self.file_watch.answer() {
            let before = std::mem::replace(&mut self.file_watch.seen, seen);
            self.note_files(&before);
            self.note_saved(&before);
        }
    }

    fn look_for_files(&mut self, ctx: &egui::Context) {
        let assets = &self.session.project.assets;
        let paths: Vec<String> = assets.values().map(|asset| asset.path.clone()).collect();
        if paths.is_empty() {
            return;
        }
        let (answer, answers) = channel();
        let ctx = ctx.clone();
        let look = move || {
            let seen = paths.into_iter().map(|path| {
                let seen = Seen::of(Path::new(&path));
                (path, seen)
            });
            // (Nobody waits any more when another project was opened meanwhile.)
            let _ = answer.send(seen.collect());
            ctx.request_repaint();
        };
        let thread = std::thread::Builder::new().name("files there".to_owned());
        if thread.spawn(look).is_ok() {
            self.file_watch.looking = Some(answers);
        }
    }

    /// Takes in how the last look found the files of the assets: those gone are offline, and what can be read now and
    /// could not be before is read. What changed since the look before it (`before`) is told.
    fn note_files(&mut self, before: &BTreeMap<String, Seen>) {
        let (mut gone, mut held, mut back) = (Vec::new(), Vec::new(), Vec::new());
        let (mut again, mut noted) = (Vec::new(), false);
        for asset in self.session.project.assets.values_mut() {
            let Some(found) = self.file_watch.found(&asset.path) else {
                continue;
            };
            let was = before.get(&asset.path).map(|seen| seen.found);
            let changed = asset.offline != (found == Found::Gone);
            asset.offline = found == Found::Gone;
            noted |= changed;
            let let_go = found == Found::There && was == Some(Found::Held);
            if let_go {
                disccraft_engine::open_media_again(Path::new(&asset.path));
            }
            if let_go || (changed && found != Found::Gone) {
                again.push(asset.id);
            }
            let list = match found {
                Found::Gone if changed => &mut gone,
                Found::Held => &mut held,
                Found::There if changed || let_go => &mut back,
                _ => continue,
            };
            if was != Some(found) {
                list.push(asset.name.clone());
            }
        }
        noted |= !again.is_empty();
        for id in again {
            // What could not be read of it can be now.
            self.forget_pictures(Some(id));
        }
        if noted {
            self.mark_dirty();
        }
        if let Some(name) = gone.first() {
            self.status = tlf!(
                "Files not found any more: {count} ({name} first). Connect their drive again, or choose Replace Asset… for one: the others that moved with it are found too.",
                count = gone.len(),
                name = name
            );
        } else if let Some(name) = held.first() {
            self.status = tlf!(
                "Files that cannot be opened now: {count} ({name} first). Another program has them open, or they may not be read. They are read as soon as they can be.",
                count = held.len(),
                name = name
            );
        } else if let Some(name) = back.first() {
            self.status = tlf!(
                "Files found again: {count} ({name} first).",
                count = back.len(),
                name = name
            );
        }
    }

    /// Reads the files again that another app has saved since the look before the last one (`before`).
    fn note_saved(&mut self, before: &BTreeMap<String, Seen>) {
        let mut saved = Vec::new();
        for asset in self.session.project.assets.values() {
            let path = Path::new(&asset.path);
            let seen = self.file_watch.seen.get(&asset.path);
            if seen.is_some_and(|seen| seen.saved_since(before.get(&asset.path)))
                // (One opened with Edit Original is looked at every second, and taken in there.)
                && !self.is_edited_outside(path)
            {
                saved.push((asset.id, path.to_path_buf(), asset.name.clone()));
            }
        }
        // One still being written is as it was for now: the next look finds it changed again.
        let seen = &mut self.file_watch.seen;
        let mut settling = false;
        saved.retain(|(_, path, _)| {
            let path = path.to_string_lossy();
            let (Some(now), Some(then)) = (seen.get_mut(path.as_ref()), before.get(path.as_ref()))
            else {
                return true;
            };
            // (An asset that has the same file as one before it.)
            let fresh = now == then || now.is_fresh();
            if fresh {
                *now = *then;
                settling = true;
            }
            !fresh
        });
        self.file_watch.settling = settling;
        match saved.as_slice() {
            [] => {}
            // What there is stays on the screen until the new file is read.
            [(id, path, _)] => {
                let id = *id;
                self.after_reading(vec![path.clone()], move |app| app.reload_asset(id));
            }
            [(_, _, name), ..] => {
                let status = tlf!(
                    "Files saved by another app, read again: {count} ({name} first).",
                    count = saved.len(),
                    name = name
                );
                for (id, _, _) in &saved {
                    self.reload_asset(*id);
                }
                self.status = status;
            }
        }
    }

    /// Says which of the files just read (`media_waiting`) are none that DiscCraft can read.
    pub(crate) fn tell_unreadable(&mut self) {
        let mut names = Vec::new();
        for id in std::mem::take(&mut self.media_waiting) {
            let Some(asset) = self.session.project.assets.get(&AssetId(id)) else {
                continue;
            };
            if asset.offline || self.file_watch.found(&asset.path) == Some(Found::Held) {
                continue;
            }
            let name = asset.name.clone();
            let asked = serde_json::json!({ "asset": id, "wait": false });
            let read = self.run_query_quiet("asset.probe", asked);
            let known = |name: &str| {
                let value = read.as_ref().and_then(|read| read.get(name));
                value.is_some_and(|value| !value.is_null())
            };
            if !known("pending") && !known("seconds") {
                names.push(name);
            }
        }
        if let Some(name) = names.first() {
            self.status = tlf!(
                "Files that cannot be read: {count} ({name} first). They are damaged, or of a kind DiscCraft does not know.",
                count = names.len(),
                name = name
            );
        }
    }
}
