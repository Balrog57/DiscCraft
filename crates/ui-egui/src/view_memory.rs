//! Where egui's memory keeps what the window remembers of a project's items: the playhead and the zoom of a timeline,
//! how far down a list is scrolled (M6.1061).
//!
//! A project numbers its items from 1, as the one open before it did. Kept by the number alone, the first timeline of
//! the second project of an evening opened at the first one's playhead, zoom and chapter. The keys here are the open
//! project's own.

use egui::Id;
use std::cell::Cell;

thread_local! {
    /// The document in the window ([`disccraft_engine::Session::document`]). Per thread, as the language is
    /// ([`crate::i18n::current`]).
    static DOCUMENT: Cell<u64> = const { Cell::new(0) };
}

/// The window shows `document` from now on.
pub(crate) fn follow(document: u64) {
    DOCUMENT.with(|current| current.set(document));
}

/// The key of `name` for the project in the window.
pub(crate) fn key(name: &str) -> Id {
    Id::unique(name).with(DOCUMENT.with(Cell::get))
}
