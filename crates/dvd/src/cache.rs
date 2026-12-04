//! The build's transcode cache (`disccraft-cache`), and taking out of it what a build no longer uses (M6.630).
//!
//! Every file of the cache is named through [`file`], which notes the name while a build of that cache is tracked
//! ([`track`]). A name starts with a key (a hash of the source and the settings, or a fixed word), up to its first
//! `.`, and the files of one key belong together (the data, its marker, its index, a file named from another with
//! another extension): a key the build named keeps all of its files. Once the build has gone through,
//! [`Tracking::prune`] removes the files of the other keys: transcodes made with settings that have changed since,
//! or of media the project no longer plays, which used to stay until the folder was deleted by hand.
//!
//! Kept whatever their name: files made or changed while the build ran (a name not seen still belongs to the
//! build; the build's start is the time the cache's own file system gives a file made then, so a coarse clock does
//! not matter), and part files younger than a day (a transcode another program may still be making). Folders in the
//! cache are left as they are.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

/// A part file younger than this may be another program's transcode in progress.
const PART_KEPT: Duration = Duration::from_secs(24 * 60 * 60);
/// The file made in the cache when a build starts, for its time (removed at once).
const STAMP: &str = "build-started.stamp";
/// The most entries of the cache folder looked at.
const MAX_ENTRIES: usize = 1_000_000;

/// One build's tracking of a cache.
struct Tracked {
    id: u64,
    dir: PathBuf,
    keys: HashSet<String>,
}

static TRACKED: Mutex<Vec<Tracked>> = Mutex::new(Vec::new());
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// The path of the cache file `name` in `cache_dir`, noting its key for the builds that track that cache.
#[must_use]
pub fn file(cache_dir: &Path, name: &str) -> PathBuf {
    let mut tracked = TRACKED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !tracked.is_empty() {
        let dir = comparable(cache_dir);
        for entry in tracked.iter_mut().filter(|entry| entry.dir == dir) {
            entry.keys.insert(key(name).to_string());
        }
    }
    cache_dir.join(name)
}

/// The key of a cache file's name: up to its first `.`.
fn key(name: &str) -> &str {
    name.split('.').next().unwrap_or(name)
}

/// The same folder, however it was given (relative or not).
fn comparable(dir: &Path) -> PathBuf {
    std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf())
}

/// A build's tracking of the cache folder: the keys it names, from [`track`] until [`Tracking::prune`] (or its
/// drop, which prunes nothing: a build that failed or stopped has not named all it uses).
pub struct Tracking {
    id: u64,
    dir: PathBuf,
    started: SystemTime,
}

/// What [`Tracking::prune`] removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    /// Files removed.
    pub files: usize,
    /// Their bytes.
    pub bytes: u64,
}

/// Starts noting which files of `cache_dir` a build names.
#[must_use]
pub fn track(cache_dir: &Path) -> Tracking {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = comparable(cache_dir);
    TRACKED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(Tracked {
            id,
            dir: dir.clone(),
            keys: HashSet::new(),
        });
    let started = stamp(&dir).unwrap_or_else(SystemTime::now);
    Tracking { id, dir, started }
}

/// The time the file system of `dir` gives a file made now. A cache not made yet is not made here (a build refused
/// before it starts leaves nothing): whatever is in it afterwards was made by the build.
fn stamp(dir: &Path) -> Option<SystemTime> {
    if !dir.is_dir() {
        return Some(SystemTime::UNIX_EPOCH);
    }
    let file = dir.join(STAMP);
    std::fs::write(&file, b"").ok()?;
    let time = std::fs::metadata(&file).and_then(|metadata| metadata.modified());
    let _ = std::fs::remove_file(&file);
    time.ok()
}

impl Tracking {
    /// The keys named so far, the tracking ended.
    fn take_keys(&self) -> HashSet<String> {
        let mut tracked = TRACKED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        tracked
            .iter()
            .position(|entry| entry.id == self.id)
            .map(|at| tracked.swap_remove(at).keys)
            .unwrap_or_default()
    }

    /// After a build that went through: removes the cache files of the keys it did not name (see the module).
    pub fn prune(self) -> Pruned {
        let keys = self.take_keys();
        prune_dir(&self.dir, &keys, self.started, SystemTime::now())
    }
}

impl Drop for Tracking {
    fn drop(&mut self) {
        let _ = self.take_keys();
    }
}

/// Removes the files of `dir` whose key is not one of `keys`, but those changed since `started` and the part files
/// younger than [`PART_KEPT`] at `now`.
fn prune_dir(dir: &Path, keys: &HashSet<String>, started: SystemTime, now: SystemTime) -> Pruned {
    let mut pruned = Pruned::default();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return pruned;
    };
    for entry in entries.filter_map(Result::ok).take(MAX_ENTRIES) {
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if keys.contains(key(&name)) {
            continue;
        }
        let Ok(modified) = metadata.modified() else {
            continue;
        };
        if modified >= started {
            continue;
        }
        let part = name.ends_with(".part");
        if part
            && now
                .duration_since(modified)
                .is_ok_and(|age| age < PART_KEPT)
        {
            continue;
        }
        if std::fs::remove_file(entry.path()).is_ok() {
            pruned.files = pruned.files.saturating_add(1);
            pruned.bytes = pruned.bytes.saturating_add(metadata.len());
        }
    }
    pruned
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::error::Error;

    fn dir(name: &str) -> Result<PathBuf, Box<dyn Error>> {
        let dir =
            std::env::temp_dir().join(format!("disccraft-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    /// Writes `name` in `dir`, last changed `age` ago.
    fn old_file(dir: &Path, name: &str, age: Duration) -> Result<(), Box<dyn Error>> {
        let file = std::fs::File::create(dir.join(name))?;
        file.set_modified(SystemTime::now() - age)?;
        Ok(())
    }

    #[test]
    fn a_files_key_is_its_name_up_to_the_first_dot() {
        assert_eq!(key("0123abcd.demux.m2v"), "0123abcd");
        assert_eq!(key("hd-0123abcd.idx"), "hd-0123abcd");
        assert_eq!(key("stand-in.3.ntsc.full.m2v"), "stand-in");
        assert_eq!(key("plain"), "plain");
    }

    /// A tracked build keeps every file of the keys it named, and what it made; the files of other keys go, but a
    /// part file of the last day. A build that is not tracked, or whose tracking was dropped, notes nothing.
    #[test]
    fn a_build_keeps_what_it_named_and_made() -> Result<(), Box<dyn Error>> {
        let cache = dir("prune")?;
        let week = Duration::from_secs(7 * 24 * 60 * 60);
        for name in [
            "aaaa.m2v",
            "aaaa.ok",
            "aaaa.m2v.idx",
            "bbbb.m2v",
            "bbbb.ok",
            "cccc.1.m2v.part",
        ] {
            old_file(&cache, name, week)?;
        }
        old_file(&cache, "dddd.2.m2v.part", Duration::from_secs(60))?;
        std::fs::create_dir_all(cache.join("folder"))?;
        // Named before any tracking: not noted.
        let _ = file(&cache, "bbbb.m2v");
        let dropped = track(&cache);
        let _ = file(&cache, "bbbb.ok");
        drop(dropped);

        let tracking = track(&cache);
        let named = file(&cache, "aaaa.m2v");
        assert_eq!(named, cache.join("aaaa.m2v"));
        // Made by the build under a name it did not give through `file`.
        std::fs::write(cache.join("eeee.wav"), b"new")?;
        let pruned = tracking.prune();

        let mut left: Vec<String> = std::fs::read_dir(&cache)?
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        std::fs::remove_dir_all(&cache)?;
        assert_eq!(
            left,
            [
                "aaaa.m2v",
                "aaaa.m2v.idx",
                "aaaa.ok",
                "dddd.2.m2v.part",
                "eeee.wav",
                "folder"
            ]
        );
        assert_eq!(pruned.files, 3);
        assert!(
            TRACKED
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .all(|entry| entry.dir != comparable(&cache))
        );
        Ok(())
    }

    /// The same folder given as a relative path is the same cache.
    #[test]
    fn a_relative_cache_is_the_same_folder() {
        let relative = Path::new("target").join("disccraft-cache-relative");
        let tracking = track(&relative);
        let _ = file(&comparable(&relative), "ffff.m2v");
        let keys = tracking.take_keys();
        assert!(keys.contains("ffff"));
    }
}
