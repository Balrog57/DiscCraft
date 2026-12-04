//! The program's caches in the system's temporary folder (M6.630): the sound taken out of transport streams when no
//! media cache is named, and the indexes of files asked for their cut points. They are kept between runs; a file not
//! changed for a month goes, looked for once a run, the first time the folder is used. (The mixdowns and renders of
//! Craft documents are pruned in the same way by `session`.)

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

/// A file not changed for this long goes.
const KEEP: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// The most entries looked at.
const MAX_ENTRIES: usize = 100_000;

/// The folders tidied in this run.
static TIDIED: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

/// Removes the files of `dir` not changed for a month, the first time it is asked in this run.
pub fn tidy(dir: &Path) {
    let first = TIDIED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get_or_insert_with(HashSet::new)
        .insert(dir.to_path_buf());
    if first {
        let _ = remove_older(dir, SystemTime::now(), KEEP);
    }
}

/// Removes the files of `dir` last changed more than `keep` before `now`; returns how many went.
fn remove_older(dir: &Path, now: SystemTime, keep: Duration) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.filter_map(Result::ok).take(MAX_ENTRIES) {
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let old = metadata.is_file()
            && metadata
                .modified()
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|age| age > keep);
        if old && std::fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::{KEEP, remove_older, tidy};
    use std::error::Error;
    use std::time::{Duration, SystemTime};

    #[test]
    fn files_not_changed_for_a_month_go_once_a_run() -> Result<(), Box<dyn Error>> {
        let dir = std::env::temp_dir().join(format!("disccraft-temp-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("folder"))?;
        let now = SystemTime::now();
        let old = std::fs::File::create(dir.join("old.idx"))?;
        old.set_modified(now - KEEP - Duration::from_secs(60))?;
        drop(old);
        std::fs::write(dir.join("new.idx"), b"x")?;
        assert_eq!(remove_older(&dir, now, KEEP), 1);
        assert!(!dir.join("old.idx").exists() && dir.join("new.idx").is_file());
        assert!(dir.join("folder").is_dir());
        // Once a run: a second call looks at nothing.
        tidy(&dir);
        let late = std::fs::File::create(dir.join("late.idx"))?;
        late.set_modified(now - KEEP - Duration::from_secs(60))?;
        drop(late);
        tidy(&dir);
        assert!(dir.join("late.idx").is_file());
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
