//! The structural check of a built disc in the window (M6.716, GitHub issue #47): the check of
//! `disccraft-cli check-disc` (`disccraft_vm::verify_disc`), run on a thread of its own when the preview opens the
//! built disc and when **Simulate** plays it, so that a disc whose references or tables are broken does not pass for a
//! good one because the preview could open it. The Build panel's Result lists what it found; **Copy Report** puts the
//! report on the clipboard as the command line prints it.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use disccraft_vm::{Problem, Severity, VerifyReport, verify_disc};

use crate::app::DiscCraftApp;
use crate::i18n::{tl, tlf};
use crate::widgets::CraftTips as _;
use crate::widgets::CraftWidgets as _;

/// A check of one built disc: running, or done with its report.
pub(crate) struct DiscCheck {
    /// The disc checked (the build's output: its folder, image or DDP image).
    pub(crate) path: PathBuf,
    results: Option<Receiver<VerifyReport>>,
    /// The report, once the check is done.
    pub(crate) report: Option<VerifyReport>,
    /// The status bar says so when the check finds an error (the preview opened the disc: the panel may be out of
    /// sight).
    tell: bool,
}

impl DiscCheck {
    /// Starts checking `path` on a thread of its own. `tell`: say in the status bar when it finds an error.
    pub(crate) fn start(path: PathBuf, tell: bool) -> Self {
        let (send, results) = std::sync::mpsc::channel();
        let disc = path.clone();
        let spawned = std::thread::Builder::new()
            .name("disc-check".to_owned())
            .spawn(move || {
                let report =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| verify_disc(&disc)))
                        .unwrap_or_else(|_| stopped_report());
                let _ = send.send(report);
            });
        let (results, report) = match spawned {
            Ok(_) => (Some(results), None),
            Err(_) => (None, Some(stopped_report())),
        };
        Self {
            path,
            results,
            report,
            tell,
        }
    }

    /// Whether the check is still running.
    pub(crate) fn is_running(&self) -> bool {
        self.report.is_none()
    }

    /// Takes the report when it has come; `true` when it came just now.
    fn poll(&mut self) -> bool {
        let Some(results) = &self.results else {
            return false;
        };
        let report = match results.try_recv() {
            Ok(report) => report,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => stopped_report(),
        };
        self.report = Some(report);
        self.results = None;
        true
    }
}

/// The report of a check that stopped before its end (its thread could not start, or it broke off).
fn stopped_report() -> VerifyReport {
    VerifyReport {
        format: None,
        checked: Vec::new(),
        problems: vec![Problem {
            severity: Severity::Error,
            kind: "unreadable",
            file: String::new(),
            object: String::new(),
            message: "the check stopped before its end (internal error)".to_owned(),
        }],
    }
}

/// What a kind of problem of the check (`Problem::kind`) is called in the window.
pub(crate) fn kind_label(kind: &str) -> &'static str {
    match kind {
        "missing-file" => tl!("Missing file"),
        "unreadable" => tl!("Cannot be read"),
        "parse" => tl!("Not as the format lays it out"),
        "truncated" => tl!("Cut short"),
        "size" => tl!("Wrong size"),
        "backup" => tl!("Backup differs"),
        "reference" => tl!("Broken reference"),
        "range" => tl!("Out of range"),
        "layout" => tl!("Wrong place on the disc"),
        "not-a-disc" => tl!("Not a disc"),
        _ => tl!("Other problem"),
    }
}

impl DiscCraftApp {
    /// Checks the built disc at `path` on a thread of its own (the last check is dropped).
    pub(crate) fn check_built_disc(&mut self, path: &Path, tell: bool) {
        self.disc_check = Some(DiscCheck::start(path.to_path_buf(), tell));
    }

    /// Takes the check's report when it has come (every pass, as the other jobs).
    pub(crate) fn poll_disc_check(&mut self, ctx: &egui::Context) {
        let Some(check) = self.disc_check.as_mut() else {
            return;
        };
        if !check.poll() {
            if check.is_running() {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            return;
        }
        let tell = check.tell;
        let errors = check.report.as_ref().map_or(0, VerifyReport::errors);
        if tell && errors > 0 {
            self.status = tlf!(
                "The built disc has {n} structural errors: the Build panel's Result lists them",
                n = errors
            );
        }
        ctx.request_repaint();
    }

    /// The check's lines in the Build panel's Result: running, or what it found, with **Copy Report**.
    pub(crate) fn disc_check_result(&mut self, ui: &mut egui::Ui) {
        let Some(check) = self.disc_check.as_ref() else {
            return;
        };
        let Some(report) = check.report.as_ref() else {
            ui.label(tl!("Checking the disc's structure…"));
            return;
        };
        let (errors, warnings) = (report.errors(), report.warnings());
        let status = if errors > 0 {
            crate::theme::Status::Error
        } else if warnings > 0 {
            crate::theme::Status::Warning
        } else {
            crate::theme::Status::Good
        };
        let summary = if errors == 0 && warnings == 0 {
            tl!("Structure check: no problems").to_owned()
        } else {
            tlf!(
                "Structure check: {errors} errors, {warnings} warnings",
                errors = errors,
                warnings = warnings
            )
        };
        let lines = report.lines(&check.path).join("\n");
        let problems: Vec<(Severity, String)> = report
            .problems
            .iter()
            .map(|problem| {
                let place = if problem.file.is_empty() {
                    String::new()
                } else {
                    format!("{}: ", problem.file)
                };
                (
                    problem.severity,
                    format!("{place}{}", kind_label(problem.kind)),
                )
            })
            .collect();
        ui.horizontal(|ui| {
            crate::theme::status_label(ui, status, summary);
            if ui
                .push_button(tl!("Copy Report"))
                .tip(tl!(
                    "Copies the check's report (in English, as disccraft-cli check-disc prints it), with each problem's object and numbers."
                ))
                .clicked()
            {
                ui.ctx().copy_text(lines);
                self.status = tl!("Copied the structure check's report").to_owned();
            }
        });
        if problems.is_empty() {
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt("disc_check_problems")
            .max_height(120.0)
            .show(ui, |ui| {
                for (severity, text) in problems {
                    let status = match severity {
                        Severity::Error => crate::theme::Status::Error,
                        Severity::Warning => crate::theme::Status::Warning,
                    };
                    crate::theme::status_label(ui, status, text);
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::{DiscCheck, kind_label};
    use disccraft_test_support::TempDir;
    use std::time::{Duration, Instant};

    #[test]
    fn every_kind_of_problem_has_a_name() {
        for kind in [
            "missing-file",
            "unreadable",
            "parse",
            "truncated",
            "size",
            "backup",
            "reference",
            "range",
            "layout",
            "not-a-disc",
        ] {
            assert_ne!(kind_label(kind), kind_label("something new"), "{kind}");
        }
    }

    #[test]
    fn a_folder_that_is_no_disc_is_reported_on_its_thread() {
        let dir = TempDir::new("disc-check").unwrap();
        let mut check = DiscCheck::start(dir.path().to_path_buf(), true);
        let started = Instant::now();
        while !check.poll() {
            assert!(started.elapsed() < Duration::from_secs(120), "no report");
            std::thread::sleep(Duration::from_millis(10));
        }
        let report = check.report.as_ref().unwrap();
        assert!(!check.is_running());
        assert_eq!(report.errors(), 1);
        assert_eq!(report.problems.first().unwrap().kind, "not-a-disc");
    }
}
