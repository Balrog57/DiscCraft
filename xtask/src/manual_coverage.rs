//! Whether the user manual names everything the window offers (M15.28): `cargo xtask manual` and `ci` fail when a
//! menu command, a context menu item, a Preferences item, a named field (`…:`), an item that opens a dialog (`…`) or,
//! since M15.30, any other string of the window (a button, a toggle, a choice, a tip, a message, a problem of the
//! project check) is nowhere in a language's manual, by the words the window shows in that language.
//!
//! The names come from the interface's own source (`crates/ui-egui/src`): the labels of `Action` (the menu bar's
//! commands, `actions.rs`), the menu bar's submenus and the names it gives commands there (`menubar.rs`), every string
//! of the context menus (`context_menus.rs`) and of Preferences (`prefs.rs`), and every other string of the window
//! (`tl!` and `tlf!`, outside tests). Japanese names are the window's, from its catalogs (`i18n/locales/ja`). A string
//! filled in with values (`{…}`) is held when each piece of words between its values is (the manual writes the values
//! as ‹ ›). The chapter that holds most of the window's controls is 26 (Screen Reference), its messages 23.5 and the
//! project check's problems 12.1.

use crate::Result;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The strings of `tl!("…")` and `tlf!("…")` in `source`, in order, also when the string starts on the next line;
/// a line continued with `\` is joined as Rust joins it, and `\n` is a line break.
fn tl_strings(source: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = source;
    while let Some(at) = rest.find("tl") {
        let after = &rest[at + 2..];
        let after = after.strip_prefix('f').unwrap_or(after);
        let Some(after) = after.strip_prefix("!(") else {
            rest = &rest[at + 2..];
            continue;
        };
        // `tl` inside a longer name (`settle!(`) is not the macro.
        let named = rest[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_');
        let Some(after) = after.trim_start().strip_prefix('"').filter(|_| !named) else {
            rest = after;
            continue;
        };
        let mut text = String::new();
        let mut chars = after.char_indices().peekable();
        let mut end = after.len();
        while let Some((index, c)) = chars.next() {
            match c {
                '\\' => match chars.next() {
                    Some((_, 'n')) => text.push('\n'),
                    // A continued line: the break and the next line's indent are left out.
                    Some((_, '\n' | '\r')) => {
                        while chars.next_if(|(_, c)| c.is_whitespace()).is_some() {}
                    }
                    Some((_, other)) => text.push(other),
                    None => {}
                },
                '"' => {
                    end = index;
                    break;
                }
                _ => text.push(c),
            }
        }
        found.push(text);
        rest = &after[end.min(after.len())..];
    }
    found
}

/// The pieces of `name` the manual must hold: the name itself, or for a name filled in with values (`{…}`) each
/// piece of words between them (of four or more letters; the values are the manual's ‹ ›).
fn pieces(name: &str) -> Vec<String> {
    if !name.contains('{') {
        return vec![name.to_owned()];
    }
    let mut pieces = Vec::new();
    let mut rest = name;
    loop {
        let (piece, after) = match rest.find('{') {
            Some(open) => (
                &rest[..open],
                rest[open..]
                    .find('}')
                    .map(|close| &rest[open + close + 1..]),
            ),
            None => (rest, None),
        };
        let piece =
            piece.trim_matches(|c: char| c.is_whitespace() || " ,.:;()（）、。".contains(c));
        if piece.chars().count() >= 4 {
            pieces.push(piece.to_owned());
        }
        match after {
            Some(after) => rest = after,
            None => break,
        }
    }
    pieces
}

/// The label of each `Action` variant, from `Action::label`'s arms (`Self::A | Self::B => tl!("…")`).
fn action_labels(actions: &str) -> BTreeMap<String, String> {
    let mut labels = BTreeMap::new();
    let Some(start) = actions.find("fn label(self)") else {
        return labels;
    };
    let body = &actions[start..];
    let body = &body[..body.find("\n    }\n").unwrap_or(body.len())];
    let mut pending: Vec<String> = Vec::new();
    let mut rest = body;
    loop {
        let next_variant = rest.find("Self::");
        let next_label = rest.find("tl!(\"");
        match (next_variant, next_label) {
            (Some(variant), label) if label.is_none_or(|label| variant < label) => {
                let name: String = rest[variant + 6..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                rest = &rest[variant + 6 + name.len()..];
                pending.push(name);
            }
            (_, Some(label)) => {
                let text = tl_strings(&rest[label..])
                    .into_iter()
                    .next()
                    .unwrap_or_default();
                for name in pending.drain(..) {
                    labels.insert(name, text.clone());
                }
                rest = &rest[label + 5..];
            }
            _ => break,
        }
    }
    labels
}

/// The names to look for, each with what it is: the menu bar's, the context menus', Preferences', the named fields and
/// the items that open dialogs.
fn names(ui: &Path) -> Result<Vec<(String, &'static str)>> {
    let read = |name: &str| {
        std::fs::read_to_string(ui.join(name))
            .map_err(|error| format!("{}: {error}", ui.join(name).display()))
    };
    let mut names: Vec<(String, &'static str)> = Vec::new();
    // The menu bar: every command's label, except those the menu bar names otherwise (`action_as`), and its own names.
    let menubar = read("menubar.rs")?;
    for (variant, label) in action_labels(&read("actions.rs")?) {
        // The lines that put the command in a menu (not those that run it: `Action::X =>`, `== Action::X`,
        // `| Action::X`); one only ever given another name there (`action_as`) shows its label nowhere.
        let named = format!("Action::{variant}");
        let mentions = |line: &&str| {
            line.match_indices(&named).any(|(at, _)| {
                !line[at + named.len()..]
                    .starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            })
        };
        let listed: Vec<&str> = menubar
            .lines()
            .filter(mentions)
            .filter(|line| {
                !line.contains("=>")
                    && !line.contains("==")
                    && !line.trim_start().starts_with('|')
                    && !line.contains(&format!("{named} |"))
            })
            .collect();
        let renamed = !listed.is_empty() && listed.iter().all(|line| line.contains("action_as("));
        if !renamed {
            names.push((label, "menu command"));
        }
    }
    names.extend(
        tl_strings(&menubar)
            .into_iter()
            .map(|label| (label, "menu")),
    );
    names.extend(
        tl_strings(&read("context_menus.rs")?)
            .into_iter()
            .map(|label| (label, "context menu item")),
    );
    names.extend(
        tl_strings(&read("prefs.rs")?)
            .into_iter()
            .map(|label| (label, "Preferences item")),
    );
    let mut files: Vec<String> = std::fs::read_dir(ui)
        .map_err(|error| format!("{}: {error}", ui.display()))?
        .filter_map(std::result::Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        // The commands' labels are the menu bar's (above), shown as it names them.
        .filter(|name| name.ends_with(".rs") && name != "doc_capture.rs" && name != "actions.rs")
        .collect();
    files.sort();
    for file in &files {
        let source = read(file)?;
        // A module's tests name things the window never shows.
        let window = source
            .find("#[cfg(test)]")
            .map_or(source.as_str(), |at| &source[..at]);
        for label in tl_strings(window) {
            if label.ends_with(':') {
                names.push((label, "field"));
            } else if label.ends_with('…') {
                names.push((label, "item that opens a dialog"));
            } else {
                names.push((label, "label, tip or message"));
            }
        }
    }
    let mut seen = BTreeSet::new();
    names.retain(|(label, _)| seen.insert(label.clone()));
    Ok(names)
}

/// The window's translations into `lang`, by their English source (none for English).
fn translations(root: &Path, lang: &str) -> BTreeMap<String, String> {
    let mut table = BTreeMap::new();
    if lang == "en" {
        return table;
    }
    let folder = root
        .join("crates")
        .join("ui-egui")
        .join("i18n")
        .join("locales")
        .join(lang);
    // The shared catalog first, DiscCraft's own over it.
    for name in ["common.tsv", "disccraft.tsv"] {
        let Ok(text) = std::fs::read_to_string(folder.join(name)) else {
            continue;
        };
        for line in text.lines().filter(|line| !line.starts_with('#')) {
            let columns: Vec<&str> = line.split('\t').collect();
            if let [context, source, translation, ..] = columns.as_slice()
                && !context.starts_with('@')
                && !source.is_empty()
            {
                table.insert((*source).to_owned(), (*translation).to_owned());
            }
        }
    }
    table
}

/// A name as the manual writes it: without the `…` of an item that opens a dialog or the `:` of a field.
fn bare(name: &str) -> String {
    name.trim()
        .trim_end_matches(['…', ':', '：'])
        .trim()
        .to_owned()
}

/// The manual's text to look names up in: without bold and code marks, its lines joined (Japanese lines are broken
/// anywhere, so with nothing between them), and for English in lower case.
fn plain(texts: &[&str], lang: &str) -> String {
    let joined = texts.join("\n").replace("**", "").replace('`', "");
    if lang == "en" {
        joined
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    } else {
        joined.lines().map(str::trim).collect::<Vec<_>>().join("")
    }
}

/// The names the `lang` manual (its chapters' `texts`) does not hold, one problem each.
pub(crate) fn missing(root: &Path, lang: &str, texts: &[&str]) -> Result<Vec<String>> {
    let ui = root.join("crates").join("ui-egui").join("src");
    if !ui.is_dir() {
        return Ok(Vec::new());
    }
    let table = translations(root, lang);
    let text = plain(texts, lang);
    let mut problems = Vec::new();
    for (source, what) in names(&ui)? {
        let shown = table
            .get(&source)
            .cloned()
            .unwrap_or_else(|| source.clone());
        let wanted = bare(&shown);
        let held = pieces(&wanted).iter().all(|piece| {
            // As the manual's text is looked at: its lines joined, English in lower case.
            let piece = if lang == "en" {
                piece
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_lowercase()
            } else {
                piece.lines().map(str::trim).collect()
            };
            piece.chars().count() < 2 || text.contains(&piece)
        });
        if held {
            continue;
        }
        problems.push(format!(
            "docs/manual/{lang}: no 「{}」 ({what} \"{source}\")",
            bare(&shown)
        ));
    }
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::{action_labels, bare, pieces, plain, tl_strings};

    #[test]
    fn strings_labels_and_text() {
        assert_eq!(
            tl_strings(r#"a tl!("One") b tl!("Two \"x\"") c"#),
            ["One", "Two \"x\""]
        );
        // M15.30: tlf!, a string on the next line, a continued line; not a longer macro's name.
        assert_eq!(
            tl_strings(
                "tlf!(\"{n} items\", n = 1) tl!(\n    \"Long \\\n     line\"\n) settl!(\"no\") tl!(\"A\\nB\")"
            ),
            ["{n} items", "Long line", "A\nB"]
        );
        assert_eq!(pieces("Saved: {path}"), ["Saved"]);
        assert_eq!(
            pieces("Added {n} items to the library; {skipped} files could not be taken"),
            ["Added", "items to the library", "files could not be taken"]
        );
        assert_eq!(pieces("{n}%"), Vec::<String>::new());
        assert_eq!(pieces("Plain"), ["Plain"]);
        let labels = action_labels(
            "    pub(crate) fn label(self) -> &'static str {\n        match self {\n            Self::A | Self::B => tl!(\"Both\"),\n            Self::C => {\n                tl!(\"Long\")\n            }\n        }\n    }\n",
        );
        assert_eq!(labels.get("A").map(String::as_str), Some("Both"));
        assert_eq!(labels.get("B").map(String::as_str), Some("Both"));
        assert_eq!(labels.get("C").map(String::as_str), Some("Long"));
        assert_eq!(bare("Open Project…"), "Open Project");
        assert_eq!(bare("背景のフレーム:"), "背景のフレーム");
        assert_eq!(
            plain(&["**ファイル ▸ 開く**\n  の続き"], "ja"),
            "ファイル ▸ 開くの続き"
        );
        assert_eq!(plain(&["**Open**\n  Project"], "en"), "open project");
    }
}
