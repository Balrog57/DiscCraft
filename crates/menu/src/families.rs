//! M6.888: the font families of this computer, listed once. Making the list takes a fifth of a millisecond with a few
//! hundred fonts, which every subtitle of a film and every text of a menu paid several times each time it was drawn or
//! checked: a check of two hours with four subtitle tracks took two and a half seconds after every edit.

use std::sync::OnceLock;

/// The families a menu's text and a subtitle are drawn in without one of their own: the first this computer has.
const FONT_FAMILIES: [&str; 7] = [
    "Yu Gothic UI",
    "Yu Gothic",
    "Meiryo",
    "Noto Sans CJK JP",
    "Noto Sans JP",
    "Hiragino Sans",
    "Inter",
];

/// The families with their styles, the computer's own and the ones DiscCraft brings.
pub(crate) fn all() -> &'static [(String, Vec<String>)] {
    static FAMILIES: OnceLock<Vec<(String, Vec<String>)>> = OnceLock::new();
    FAMILIES.get_or_init(|| {
        // The computer's folders of fonts (Windows Fonts, macOS Library/Fonts, Linux fontconfig folders).
        filmcraft_text::fonts::add_source(&filmcraft_text::fonts::DirectorySource::system());
        filmcraft_text::families()
    })
}

/// Whether the computer has `family`.
pub(crate) fn has(family: &str) -> bool {
    all().iter().any(|(name, _)| name == family)
}

/// The family texts are drawn in without one of their own.
pub(crate) fn own() -> &'static str {
    let found = FONT_FAMILIES.into_iter().find(|family| has(family));
    found.unwrap_or("Inter")
}
