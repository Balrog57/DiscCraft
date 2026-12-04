//! The temporary folder the test binaries get (M6.629). `cargo xtask test` and `cargo xtask coverage` point
//! `TMP`, `TEMP` and `TMPDIR` of each test binary at a folder of their own under `target/`, emptied before a run and
//! removed after it, so nothing a test makes there piles up in the user's temporary folder (3,400 folders had,
//! 2026-12-04). What a passing `cargo xtask test` leaves there under DiscCraft's names is a test that did not clean
//! up, and fails the run: such a test leaves the same in the temporary folder of a plain `cargo test`.

use std::fs;
use std::path::Path;
use std::process::Command;

use crate::Result;

/// What a test may leave: the program's own places in the temporary folder, which a test of the feature fills as the
/// program does (the mixdowns and renders of Craft documents, the sound taken out of transport streams and the cut
/// point indexes when no media cache is named, which the program prunes itself; `DiscCraft`, the subtitles and
/// menus of a project not saved yet), and the settings folder of a test process of `disccraft-ui-egui` (one per
/// process). A name ending with `-` is the start of names, the others are whole names.
const KEPT: [&str; 5] = [
    "disccraft-sessions",
    "disccraft-ts-audio",
    "disccraft-cut-index",
    "DiscCraft",
    "disccraft-test-settings-",
];

/// Whether `name` is one of [`KEPT`].
fn kept(name: &str) -> bool {
    KEPT.iter().any(|kept| {
        if kept.ends_with('-') {
            name.starts_with(kept)
        } else {
            name == *kept
        }
    })
}

/// Empties `dir` (what an earlier run left) and makes it again.
pub fn prepare(dir: &Path) -> Result<()> {
    if dir.exists() {
        fs::remove_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    }
    fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))
}

/// Points the temporary folder of `command` at `dir`.
pub fn apply<'a>(command: &'a mut Command, dir: &Path) -> &'a mut Command {
    command.env("TMP", dir).env("TEMP", dir).env("TMPDIR", dir)
}

/// What the tests left in `dir` under DiscCraft's names (`disccraft-*`) that they should have removed, and how
/// many other things are there (made by libraries and tools, not by the tests' own code).
pub fn leftovers(dir: &Path) -> (Vec<String>, usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return (Vec::new(), 0);
    };
    let mut ours = Vec::new();
    let mut others = 0;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.to_ascii_lowercase().starts_with("disccraft") {
            others += 1;
        } else if !kept(&name) {
            ours.push(name);
        }
    }
    ours.sort();
    (ours, others)
}

/// Removes `dir` after a run (best effort: a file still open is left for the next run to remove).
pub fn remove(dir: &Path) {
    let _ = fs::remove_dir_all(dir);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leftovers_are_disccrafts_own_names_but_its_caches() -> std::result::Result<(), String> {
        let dir = std::env::temp_dir().join(format!("xtask-test-temp-{}", std::process::id()));
        prepare(&dir)?;
        for name in [
            "disccraft-engine-1-rename",
            "disccraft-sessions",
            "disccraft-sessions-old",
            "disccraft-test-settings-42",
            "DiscCraft",
            "wgpu-cache",
        ] {
            fs::create_dir_all(dir.join(name)).map_err(|error| error.to_string())?;
        }
        fs::write(dir.join("DiscCraft-crash.log"), b"x").map_err(|error| error.to_string())?;
        let found = leftovers(&dir);
        remove(&dir);
        assert_eq!(
            found,
            (
                vec![
                    "DiscCraft-crash.log".to_string(),
                    "disccraft-engine-1-rename".to_string(),
                    "disccraft-sessions-old".to_string()
                ],
                1
            )
        );
        assert!(!dir.exists());
        Ok(())
    }
}
