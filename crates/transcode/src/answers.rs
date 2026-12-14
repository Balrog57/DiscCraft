//! What was found out about media files, kept while the program runs (M6.1011).
//!
//! The estimate of the disc, the project check and the transcode status ask the same questions of the same files over
//! and over: whether a file is a program stream, whether its video goes on the disc as it is, which streams a transport
//! stream lists. Each is answered from the first kilobytes or megabytes of the file, which were read anew each time: 230
//! thousand readings, four gigabytes, after every edit of a project of 300 files and 40 timelines. [`Answers`] keeps the
//! answers as long as a file stays as it is (its path, size and modification time).

use std::collections::HashMap;
use std::hash::Hash;
use std::path::Path;
use std::sync::{LazyLock, Mutex};

use crate::media_cache::FileKey;

/// The most answers kept for one question; past that, all are forgotten.
const KEPT: usize = 10_000;

/// The answers to one question about media files; `A` is what else it depends on (the disc's standard), `V` the answer.
/// Made for a `static`.
#[derive(Debug)]
pub struct Answers<A, V> {
    kept: LazyLock<Mutex<HashMap<(FileKey, A), V>>>,
}

impl<A: Eq + Hash, V: Clone> Answers<A, V> {
    /// None known yet.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            kept: LazyLock::new(Mutex::default),
        }
    }

    /// The answer for the file `path` and `about`: as it was when the file is as it was, else what `ask` says. `None`
    /// (the file cannot be read: another program may hold it for now) is asked again each time.
    pub fn of(&self, path: &Path, about: A, ask: impl FnOnce() -> Option<V>) -> Option<V> {
        let Some(key) = FileKey::of(path).map(|file| (file, about)) else {
            return ask();
        };
        if let Some(known) = self
            .kept
            .lock()
            .ok()
            .and_then(|kept| kept.get(&key).cloned())
        {
            return Some(known);
        }
        // (Not asked under the lock: a question may take a while, and may lead to another file's.)
        let answer = ask()?;
        if let Ok(mut kept) = self.kept.lock() {
            if kept.len() >= KEPT {
                kept.clear();
            }
            let _ = kept.insert(key, answer.clone());
        }
        Some(answer)
    }
}

impl<A: Eq + Hash, V: Clone> Default for Answers<A, V> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::Answers;

    #[test]
    fn a_file_is_asked_once_until_it_changes() {
        static LENGTHS: Answers<u8, u64> = Answers::new();
        let dir = disccraft_test_support::TempDir::new("answers").unwrap();
        let file = dir.join("film.mpg");
        let mut asked = 0;
        let mut length = |about: u8| {
            LENGTHS.of(&file, about, || {
                asked += 1;
                std::fs::metadata(&file).ok().map(|data| data.len())
            })
        };
        // What cannot be read is no answer, and is asked again.
        assert_eq!((length(1), length(1)), (None, None));
        std::fs::write(&file, b"seven b").unwrap();
        assert_eq!(
            (length(1), length(1), length(2)),
            (Some(7), Some(7), Some(7))
        );
        std::fs::write(&file, b"eight by").unwrap();
        assert_eq!((length(1), length(1)), (Some(8), Some(8)));
        std::fs::remove_file(&file).unwrap();
        assert_eq!(length(1), None);
        // Twice for the missing file, once for each `about`, once for the changed file, once for the one that is gone.
        assert_eq!(asked, 6);
    }

    /// During one question about a project a file is looked at once; the next question sees what it has become.
    #[test]
    fn one_look_takes_the_files_as_they_are() {
        static LENGTHS: Answers<(), u64> = Answers::new();
        let dir = disccraft_test_support::TempDir::new("one-look").unwrap();
        let (file, gone) = (dir.join("film.mpg"), dir.join("gone.mpg"));
        let length = |file: &std::path::Path| {
            LENGTHS.of(file, (), || {
                std::fs::metadata(file).ok().map(|data| data.len())
            })
        };
        std::fs::write(&file, b"seven b").unwrap();
        {
            let _question = crate::OneLook::new();
            assert_eq!((length(&file), length(&gone)), (Some(7), None));
            std::fs::write(&file, b"eight by").unwrap();
            // A question inside another is part of its look.
            drop(crate::OneLook::new());
            assert_eq!((length(&file), length(&gone)), (Some(7), None));
        }
        assert_eq!(length(&file), Some(8));
    }
}
