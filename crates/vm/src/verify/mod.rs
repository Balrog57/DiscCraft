//! M6.710 (GitHub issue #47): a read-only structural check of a built disc, a DVD-Video `VIDEO_TS` or an HDMV
//! (Blu-ray) `BDMV`, from its folder or from inside its image (an ISO, a DDP image), without the project it was made
//! from. It reads the disc through the readers the preview uses ([`DiscFiles`], `disccraft_ifo`,
//! `disccraft_bdmv`), follows every reference it knows from one table to another and to the files, and lists every
//! problem it finds (it does not stop at the first): how bad it is, the file and the object in it (PGC 2, cell 3,
//! play item 1, mark 4, …), and the reference or bound that failed, with the numbers.
//!
//! What it checks is in `docs/formats/dvd-video.md` and `docs/formats/bdmv.md` (the structures DiscCraft writes); a
//! disc that passes has those structures right. Whether a player plays it, and whether a written disc reads back as
//! its image, are separate checks (the preview and a player; `disccraft-cli verify`).

use std::path::Path;

use crate::files::DiscFiles;

mod bd;
mod dvd;

/// How bad a problem is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// The disc's structure is broken there: a player may stop, skip or show the wrong thing.
    Error,
    /// Something a player is likely to get past, or that only matters to some.
    Warning,
}

impl Severity {
    /// `error` or `warning`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

/// What kind of disc was checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscFormat {
    /// A `VIDEO_TS` folder.
    DvdVideo,
    /// A `BDMV` folder (HDMV navigation).
    Hdmv,
}

impl DiscFormat {
    /// The format's name in a report.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::DvdVideo => "DVD-Video",
            Self::Hdmv => "HDMV (Blu-ray)",
        }
    }
}

/// One problem the check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// How bad it is.
    pub severity: Severity,
    /// What kind of problem it is, for a program reading the report: `missing-file`, `unreadable`, `parse`,
    /// `truncated`, `size`, `backup`, `reference`, `range`, `layout`, `not-a-disc`.
    pub kind: &'static str,
    /// The file it is in or about, from the disc's root (`VIDEO_TS/VTS_01_0.IFO`, `BDMV/PLAYLIST/00001.mpls`);
    /// empty for the disc as a whole.
    pub file: String,
    /// The object in that file (`title PGC 1, cell 2`, `play item 1`, `First Playback`); empty for the whole file.
    pub object: String,
    /// What failed: the reference or the bound, with the numbers.
    pub message: String,
}

/// What [`verify_disc`] found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VerifyReport {
    /// The disc's format, when it was told.
    pub format: Option<DiscFormat>,
    /// What was checked and how many of each (`title sets`, `cells`, `play items`, …), in the order checked.
    pub checked: Vec<(&'static str, usize)>,
    /// The problems, in the order found.
    pub problems: Vec<Problem>,
}

impl VerifyReport {
    /// How many errors.
    #[must_use]
    pub fn errors(&self) -> usize {
        self.count(Severity::Error)
    }

    /// How many warnings.
    #[must_use]
    pub fn warnings(&self) -> usize {
        self.count(Severity::Warning)
    }

    /// Whether the structures checked have no error (warnings may remain).
    #[must_use]
    pub fn passed(&self) -> bool {
        self.errors() == 0
    }

    fn count(&self, severity: Severity) -> usize {
        self.problems
            .iter()
            .filter(|problem| problem.severity == severity)
            .count()
    }

    /// The report as text, line by line, as `disccraft-cli check-disc` prints it and the window copies it (M6.716):
    /// the disc, its format, what was checked, each problem (`error   [kind] file, object: message`) and the verdict.
    /// In English, as the command line's output.
    #[must_use]
    pub fn lines(&self, path: &Path) -> Vec<String> {
        let mut lines = vec![
            path.display().to_string(),
            format!(
                "Format: {}",
                self.format.map_or("not a disc", |format| format.name())
            ),
        ];
        if !self.checked.is_empty() {
            let checked: Vec<String> = self
                .checked
                .iter()
                .map(|(what, count)| format!("{count} {what}"))
                .collect();
            lines.push(format!("Checked: {}", checked.join(", ")));
        }
        for problem in &self.problems {
            let place = match (problem.file.is_empty(), problem.object.is_empty()) {
                (true, _) => String::new(),
                (false, true) => format!("{}: ", problem.file),
                (false, false) => format!("{}, {}: ", problem.file, problem.object),
            };
            lines.push(format!(
                "  {:<7} [{}] {place}{}",
                problem.severity.name(),
                problem.kind,
                problem.message
            ));
        }
        let (errors, warnings) = (self.errors(), self.warnings());
        lines.push(if errors == 0 {
            format!(
                "Passed: no structural error ({}). Playing the disc and reading a written disc back are separate checks.",
                counted(warnings, "warning")
            )
        } else {
            format!(
                "Failed: {}, {}.",
                counted(errors, "error"),
                counted(warnings, "warning")
            )
        });
        lines
    }
}

/// `1 error`, `2 errors`.
#[must_use]
pub fn counted(count: usize, what: &str) -> String {
    if count == 1 {
        format!("1 {what}")
    } else {
        format!("{count} {what}s")
    }
}

/// Checks the built disc at `path`: a disc image (an ISO), a DDP image's folder, the folder that holds `VIDEO_TS` or
/// `BDMV`, or that `VIDEO_TS` or `BDMV` folder itself. Never fails: what cannot be read is a problem of the report.
#[must_use]
pub fn verify_disc(path: &Path) -> VerifyReport {
    match DiscFiles::open(path) {
        Ok(files) => verify_files(&files),
        Err(error) => {
            let mut out = Out::default();
            out.error(
                "unreadable",
                &path.display().to_string(),
                "",
                format!("the image cannot be read: {error}"),
            );
            out.into_report(None)
        }
    }
}

/// [`verify_disc`] on the files of a disc (its root, or its `VIDEO_TS` or `BDMV` folder).
#[must_use]
pub fn verify_files(files: &DiscFiles) -> VerifyReport {
    let mut out = Out::default();
    let dvd_names = ["VIDEO_TS.IFO", "VIDEO_TS.BUP"];
    let bd_names = [
        "index.bdmv",
        "MovieObject.bdmv",
        "BACKUP/index.bdmv",
        "BACKUP/MovieObject.bdmv",
    ];
    let has_any = |files: &DiscFiles, names: &[&str]| names.iter().any(|name| files.has(name));
    let format = if has_any(&files.sub("VIDEO_TS"), &dvd_names) {
        dvd::check(&files.sub("VIDEO_TS"), &mut out);
        Some(DiscFormat::DvdVideo)
    } else if has_any(files, &dvd_names) {
        dvd::check(files, &mut out);
        Some(DiscFormat::DvdVideo)
    } else if has_any(&files.sub("BDMV"), &bd_names) {
        bd::check(&files.sub("BDMV"), &mut out);
        Some(DiscFormat::Hdmv)
    } else if has_any(files, &bd_names) {
        bd::check(files, &mut out);
        Some(DiscFormat::Hdmv)
    } else {
        out.error(
            "not-a-disc",
            "",
            "",
            format!(
                "{} holds neither VIDEO_TS/VIDEO_TS.IFO nor BDMV/index.bdmv",
                files.describe("")
            ),
        );
        None
    };
    out.into_report(format)
}

/// What the checks collect.
#[derive(Debug, Default)]
pub(crate) struct Out {
    problems: Vec<Problem>,
    checked: Vec<(&'static str, usize)>,
}

impl Out {
    pub(crate) fn error(&mut self, kind: &'static str, file: &str, object: &str, message: String) {
        self.push(Severity::Error, kind, file, object, message);
    }

    pub(crate) fn warning(
        &mut self,
        kind: &'static str,
        file: &str,
        object: &str,
        message: String,
    ) {
        self.push(Severity::Warning, kind, file, object, message);
    }

    fn push(
        &mut self,
        severity: Severity,
        kind: &'static str,
        file: &str,
        object: &str,
        message: String,
    ) {
        self.problems.push(Problem {
            severity,
            kind,
            file: file.to_string(),
            object: object.to_string(),
            message,
        });
    }

    /// Counts `n` more of `what` checked.
    pub(crate) fn count(&mut self, what: &'static str, n: usize) {
        if let Some(entry) = self.checked.iter_mut().find(|(name, _)| *name == what) {
            entry.1 = entry.1.saturating_add(n);
        } else {
            self.checked.push((what, n));
        }
    }

    fn into_report(self, format: Option<DiscFormat>) -> VerifyReport {
        VerifyReport {
            format,
            checked: self.checked,
            problems: self.problems,
        }
    }
}

/// The big-endian `u32` at `at` of `data`.
pub(crate) fn be_u32(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes(bytes.try_into().ok()?))
}

/// The big-endian `u16` at `at` of `data`.
pub(crate) fn be_u16(data: &[u8], at: usize) -> Option<u16> {
    let bytes = data.get(at..at.checked_add(2)?)?;
    Some(u16::from_be_bytes(bytes.try_into().ok()?))
}

/// The length-prefixed blocks of a navigation file that run past its end: for each `(name, field)`, the block whose
/// start address is the `u32` at byte `field` (0: none), then its `u32` length and that many bytes. Each such block
/// as a message.
pub(crate) fn blocks_past_end(data: &[u8], blocks: &[(&str, usize)]) -> Vec<String> {
    let len = data.len();
    let mut out = Vec::new();
    for (name, field) in blocks {
        let Some(start) = be_u32(data, *field) else {
            out.push(format!(
                "the file ends ({len} bytes) before the start address of its {name} (byte {field})"
            ));
            continue;
        };
        if start == 0 {
            continue;
        }
        let start = usize::try_from(start).unwrap_or(usize::MAX);
        let end = be_u32(data, start).and_then(|length| {
            start
                .checked_add(4)?
                .checked_add(usize::try_from(length).ok()?)
        });
        match end {
            None => out.push(format!(
                "its {name} starts at byte {start}, past the end of the file ({len} bytes)"
            )),
            Some(end) if end > len => out.push(format!(
                "its {name} (bytes {start} to {end}) runs past the end of the file ({len} bytes)"
            )),
            Some(_) => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{blocks_past_end, verify_disc};

    #[test]
    fn a_block_past_the_end_is_named() {
        let mut data = vec![0u8; 40];
        data[8..12].copy_from_slice(&20u32.to_be_bytes());
        data[20..24].copy_from_slice(&10u32.to_be_bytes());
        assert!(blocks_past_end(&data, &[("PlayList", 8)]).is_empty());
        data[20..24].copy_from_slice(&100u32.to_be_bytes());
        let found = blocks_past_end(&data, &[("PlayList", 8), ("PlayListMark", 12)]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("PlayList (bytes 20 to 124)"), "{found:?}");
        assert_eq!(blocks_past_end(&data[..10], &[("PlayList", 8)]).len(), 1);
    }

    #[test]
    fn a_folder_without_a_disc_is_one_error() {
        let dir = std::env::temp_dir().join(format!("disccraft-vm-verify-{}", std::process::id()));
        let report = verify_disc(&dir.join("nothing-here"));
        assert_eq!(report.format, None);
        assert_eq!(report.errors(), 1, "{report:?}");
        assert_eq!(report.problems[0].kind, "not-a-disc");
    }
}
