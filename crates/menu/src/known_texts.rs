//! What was found out about subtitles' texts, kept while the program runs (M6.1011). The project check asks of every
//! subtitle, after every edit, whether it fits its area and whether a font has its characters: laid out anew each time,
//! the subtitles of a film in ten languages took seconds. The fonts of the computer are read once, so the answer stays.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{LazyLock, Mutex};

/// The most texts kept; past that, all are forgotten.
const KEPT: usize = 50_000;

/// The answers to one question about texts; `A` is what else it depends on (the frame).
pub(crate) struct KnownTexts<A, V> {
    kept: LazyLock<Mutex<HashMap<A, HashMap<String, V>>>>,
}

impl<A: Eq + Hash, V: Clone> KnownTexts<A, V> {
    pub(crate) const fn new() -> Self {
        Self {
            kept: LazyLock::new(Mutex::default),
        }
    }

    /// The answer for `text` and `about`: the one known, else what `ask` says.
    pub(crate) fn of(&self, text: &str, about: A, ask: impl FnOnce() -> V) -> V {
        if let Some(known) = self
            .kept
            .lock()
            .ok()
            .and_then(|kept| kept.get(&about)?.get(text).cloned())
        {
            return known;
        }
        let answer = ask();
        if let Ok(mut kept) = self.kept.lock() {
            if kept.values().map(HashMap::len).sum::<usize>() >= KEPT {
                kept.clear();
            }
            let _ = kept
                .entry(about)
                .or_default()
                .insert(text.to_owned(), answer.clone());
        }
        answer
    }
}
