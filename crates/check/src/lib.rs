//! DiscCraft whole-project checks (L2).
//!
//! This crate combines document validation with reachability, navigation,
//! capacity, and platform-support checks before a build starts.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable,
    clippy::cognitive_complexity,
    clippy::indexing_slicing
)]

mod capacity;
mod menu_exits;
mod reach;
mod routing;
mod streams;

pub use disccraft_dvd::Estimate;
pub use disccraft_project::{Problem, Severity, has_errors};

use disccraft_dvd::StopItem;
use disccraft_project::{DiscKind, Project};

/// Checks the whole project before building.
pub fn check_project(project: &Project) -> Vec<Problem> {
    // Its questions are all of the files as they are now.
    let _look = disccraft_dvd::OneLook::new();
    // Transcoded files located for the disc's kind are what the build takes (a source that is gone with them is
    // fine, as in Encore after Locate Transcoded File).
    let located;
    let project = if project.has_located_transcodes() {
        located = project
            .with_located_transcodes()
            .unwrap_or_else(|_| project.clone());
        &located
    } else {
        project
    };
    let mut problems = project.check();
    let base_errors = has_errors(&problems);

    reach::check(project, &mut problems);
    // What would stop the build at its files, clips and chapters (M6.867): an error, also where the project's own check
    // only warns of it (a menu without buttons, a slideshow without slides, a file that is offline).
    let stops = disccraft_dvd::build_stops(project);
    let stopped = |asset| stops.iter().any(|stop| stop.item == StopItem::Asset(asset));
    // A video the build would have to convert but whose picture does not decode: the build would stop at it.
    problems.extend(
        disccraft_dvd::undecodable_videos(project)
            .into_iter()
            .filter(|(asset, _)| !stopped(*asset))
            .map(|(asset, name)| {
                error(
                    "undecodableVideo",
                    format!(
                        "asset {} \"{name}\": the picture cannot be decoded, so the video cannot be converted for this disc",
                        asset.0
                    ),
                )
            }),
    );

    if !base_errors {
        // (A DVD's commands; a Blu-ray has no limit on its titles.)
        if project.settings.kind == DiscKind::Dvd {
            check_navigation(project, &mut problems);
        }
        // M6.698: buttons the arrow keys never reach.
        routing::check(project, &mut problems);
        capacity::check(project, &mut problems);
        streams::check(project, &mut problems);
        // The estimate failed at what is said above.
        let of_the_same = |code: &str| {
            [
                "assetOffline",
                "unreadableFile",
                "undecodedSound",
                "emptySlideshow",
            ]
            .contains(&code)
        };
        if stops.iter().any(|stop| of_the_same(stop.code)) {
            problems.retain(|problem| problem.code != "unsupportedMedia");
        }
    }
    // M6.962: a title that plays without sound its video has.
    for (timeline, kinds) in disccraft_dvd::sound_left_out(project) {
        problems.push(warning(
            "soundLeftOut",
            format!(
                "timeline {} plays without the {} sound of its video, which DiscCraft cannot decode",
                timeline.0,
                kinds.join(" / ")
            ),
        ));
    }
    for stop in &stops {
        let message = stop.message();
        let known = problems
            .iter_mut()
            .find(|problem| problem.code == stop.code && problem.message == message);
        match known {
            Some(problem) => problem.severity = Severity::Error,
            None => problems.push(error(stop.code, message)),
        }
    }

    problems
}

/// Returns the estimated disc usage for a project.
pub fn usage(project: &Project) -> Result<Estimate, String> {
    // Button transitions are titles on the disc too.
    let expanded = project
        .with_transitions_expanded()
        .and_then(|expanded| expanded.with_located_transcodes())
        .map_err(|err| err.to_string())?;
    disccraft_dvd::estimate(&expanded).map_err(|err| err.to_string())
}

/// Appends a navigation problem if compilation fails.
fn check_navigation(project: &Project, problems: &mut Vec<Problem>) {
    if let Err(err) = disccraft_nav::compile(project) {
        problems.push(error("navigation", err.to_string()));
    }
}

/// Builds an error problem.
pub(crate) fn error(code: &str, message: String) -> Problem {
    Problem {
        severity: Severity::Error,
        code: code.to_string(),
        message,
    }
}

/// Builds a warning problem.
pub(crate) fn warning(code: &str, message: String) -> Problem {
    Problem {
        severity: Severity::Warning,
        code: code.to_string(),
        message,
    }
}

#[cfg(test)]
mod tests {
    use super::{check_project, usage};
    use disccraft_project::{DiscKind, Link, Problem, Project, Severity};
    use std::error::Error;
    use std::path::Path;

    fn has_warning_code(problems: &[Problem], code: &str) -> bool {
        problems
            .iter()
            .any(|problem| problem.code == code && problem.severity == Severity::Warning)
    }

    #[test]
    fn bluray_project_with_menu_has_no_bluray_warning() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        project.settings.kind = DiscKind::BluRay;
        let asset = project.add_asset(Path::new("movie.mp4"))?;
        let timeline = project.add_timeline(asset, None)?;
        project.settings.first_play = Link::Timeline {
            id: timeline,
            chapter: 0,
        };
        project.add_menu(None)?;

        let problems = check_project(&project);
        assert!(!has_warning_code(&problems, "blurayMenusIgnored"));
        assert!(!has_warning_code(&problems, "blurayNotSupported"));
        Ok(())
    }

    /// M6.579: an empty timeline (no video yet) adds nothing to the estimate instead of failing it; the check reports
    /// it.
    #[test]
    fn an_empty_timeline_is_left_out_of_the_estimate() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let _ = project.add_empty_timeline(None)?;
        let estimate = usage(&project)?;
        assert!(estimate.timelines.is_empty());
        assert!(
            check_project(&project)
                .iter()
                .any(|problem| problem.code == "emptyTimeline"
                    && problem.severity == Severity::Error)
        );
        Ok(())
    }

    /// M6.867: what the model only warns about, as a project on its way has it, is an error here when the build stops at
    /// it; and what stops a DVD alone is not said of a Blu-ray (its hundredth title).
    #[test]
    fn what_stops_the_build_is_an_error() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let _ = project.add_slideshow(None)?;
        let _ = project.add_menu(None)?;
        let gone = project.add_asset(Path::new("not-there.m2v"))?;
        let _ = project.add_timeline(gone, None)?;
        let errors = |project: &Project| -> Vec<String> {
            check_project(project)
                .into_iter()
                .filter(|problem| problem.severity == Severity::Error)
                .map(|problem| problem.code)
                .collect()
        };
        for kind in [DiscKind::Dvd, DiscKind::BluRay] {
            project.settings.kind = kind;
            let errors = errors(&project);
            for code in ["emptySlideshow", "menuWithoutButtons", "assetOffline"] {
                assert_eq!(
                    errors.iter().filter(|at| *at == code).count(),
                    1,
                    "{kind:?} {code}"
                );
            }
        }

        for _ in 0..99 {
            let _ = project.add_timeline(gone, None)?;
        }
        assert!(!errors(&project).iter().any(|code| code == "tooManyTitles"));
        project.settings.kind = DiscKind::Dvd;
        assert!(errors(&project).iter().any(|code| code == "tooManyTitles"));
        Ok(())
    }

    #[test]
    fn usage_reports_missing_asset() -> Result<(), Box<dyn Error>> {
        let path = std::env::temp_dir().join(format!(
            "disccraft-check-lib-missing-{}.m2v",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);

        let mut project = Project::default();
        let asset = project.add_asset(&path)?;
        let _timeline = project.add_timeline(asset, None)?;

        assert!(usage(&project).is_err());
        Ok(())
    }
}
