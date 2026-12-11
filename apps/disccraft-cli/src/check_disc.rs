//! `disccraft-cli check-disc`: the structural check of a built disc (M6.710, GitHub issue #47).
//!
//! Reads a DVD-Video or Blu-ray (HDMV) disc as it was built, from its folder or from inside its image, without the
//! project (`disccraft_vm::verify_disc`), prints what it checked and every problem it found with its file and object,
//! and fails (exit code 1) when one of them is an error. Nothing is written.

use std::path::Path;

use disccraft_vm::{VerifyReport, counted, verify_disc};
use serde_json::json;

/// Checks the disc at `path`; prints the report as text, or as JSON with `json`.
///
/// # Errors
///
/// When the disc has a structural error (after the report is printed), or the output cannot be written.
pub(crate) fn run(path: &Path, json: bool) -> Result<(), String> {
    let report = std::panic::catch_unwind(|| verify_disc(path))
        .map_err(|_| format!("{}: internal error while checking the disc", path.display()))?;
    if json {
        crate::print_json_pretty(&as_json(path, &report))?;
    } else {
        print_text(path, &report)?;
    }
    match report.errors() {
        0 => Ok(()),
        errors => Err(format!(
            "{} in {}",
            counted(errors, "structural error"),
            path.display()
        )),
    }
}

fn as_json(path: &Path, report: &VerifyReport) -> serde_json::Value {
    json!({
        "path": path.to_string_lossy(),
        "format": report.format.map(|format| format.name()),
        "passed": report.passed(),
        "errors": report.errors(),
        "warnings": report.warnings(),
        "checked": report.checked.iter().map(|(what, count)| json!({"what": what, "count": count})).collect::<Vec<_>>(),
        "problems": report.problems.iter().map(|problem| json!({
            "severity": problem.severity.name(),
            "kind": problem.kind,
            "file": problem.file,
            "object": problem.object,
            "message": problem.message,
        })).collect::<Vec<_>>(),
    })
}

fn print_text(path: &Path, report: &VerifyReport) -> Result<(), String> {
    for line in report.lines(path) {
        crate::say(&line)?;
    }
    Ok(())
}
