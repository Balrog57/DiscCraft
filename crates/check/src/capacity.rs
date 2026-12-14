//! Capacity and media support checks.

use crate::{error, warning};
use disccraft_dvd::{DvdError, Estimate};
use disccraft_project::{DiscKind, Problem, Project};

/// Minimum acceptable video bitrate in bits per second.
const LOW_BITRATE_THRESHOLD: u32 = 3_000_000;

/// Appends capacity and media problems.
pub(crate) fn check(project: &Project, problems: &mut Vec<Problem>) {
    if project.settings.kind != DiscKind::Dvd {
        // M6.867: a Blu-ray whose video is encoded at a rate that fits the disc, when none does.
        if let Err(err) = disccraft_dvd::hd_budget(project) {
            problems.push(capacity_error(&err));
            return;
        }
        // M6.930: and one that is larger than its disc whatever the rates are (video kept as it is, many menus).
        match disccraft_dvd::estimate(project) {
            Ok(estimate) => check_size(&estimate, problems),
            Err(err) if is_over_capacity(&err) => problems.push(capacity_error(&err)),
            Err(_) => {}
        }
        return;
    }

    match disccraft_dvd::estimate(project) {
        Ok(estimate) => check_estimate(&estimate, problems),
        Err(err) => problems.push(capacity_error(&err)),
    }
}

/// Appends a problem when the disc is larger than its capacity.
fn check_size(estimate: &Estimate, problems: &mut Vec<Problem>) {
    if estimate.estimated_bytes > estimate.capacity_bytes {
        problems.push(error(
            "capacityExceeded",
            format!(
                "estimated {} bytes exceeds capacity {} bytes",
                estimate.estimated_bytes, estimate.capacity_bytes
            ),
        ));
    }
}

/// Appends problems from a successful estimate of a DVD.
fn check_estimate(estimate: &Estimate, problems: &mut Vec<Problem>) {
    check_size(estimate, problems);

    // M6.498: a DVD9 with a manual layer break: layer 0 holds what comes before the break, at most 2,086,912
    // sectors, and layer 1 no more than layer 0 (the build stops otherwise, after its transcodes).
    if let Some(layers) = estimate.layers {
        if layers.layer0_bytes > layers.layer0_max {
            problems.push(warning(
                "layer0TooLarge",
                format!(
                    "about {} bytes come before the layer break, more than layer 0 holds ({} bytes)",
                    layers.layer0_bytes, layers.layer0_max
                ),
            ));
        }
        if layers.layer1_bytes > layers.layer0_bytes {
            problems.push(warning(
                "layer1LargerThanLayer0",
                format!(
                    "about {} bytes come after the layer break, more than the {} before it (layer 1 holds no more than layer 0)",
                    layers.layer1_bytes, layers.layer0_bytes
                ),
            ));
        }
    }

    if estimate.video_bitrate > 0 && estimate.video_bitrate < LOW_BITRATE_THRESHOLD {
        problems.push(warning(
            "lowBitrate",
            format!(
                "video bitrate {} is below {} bits per second",
                estimate.video_bitrate, LOW_BITRATE_THRESHOLD
            ),
        ));
    }
}

/// Builds a capacity or media error from an estimate failure.
fn capacity_error(err: &DvdError) -> Problem {
    let code = if is_over_capacity(err) {
        "capacityExceeded"
    } else {
        "unsupportedMedia"
    };
    error(code, err.to_string())
}

/// Whether an estimate failed as the titles do not fit the disc. (M6.930: not one at a file whose path has the word in it,
/// which was said to be too large.)
fn is_over_capacity(err: &DvdError) -> bool {
    let DvdError::Invalid(message) = err else {
        return false;
    };
    let lowered = message.to_ascii_lowercase();
    lowered.contains("capacity") || lowered.contains("too long")
}

#[cfg(test)]
mod tests {
    use super::check;
    use disccraft_project::{Capacity, DiscKind, Link, Problem, Project};
    use std::error::Error;
    use std::path::{Path, PathBuf};

    fn has_code(problems: &[Problem], code: &str) -> bool {
        problems.iter().any(|problem| problem.code == code)
    }

    fn temp_path(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "disccraft-check-{label}-{}.m2v",
            std::process::id()
        ))
    }

    /// Writes one gray picture as a disc's MPEG-2 video (a few thousand bytes).
    fn write_m2v(path: &Path) -> Result<(), Box<dyn Error>> {
        let frame = disccraft_mpeg2venc::rgb_to_frame420(720, 480, &vec![128; 720 * 480 * 3])?;
        let options = disccraft_mpeg2venc::StillOptions {
            standard: disccraft_mpeg2venc::Standard::Ntsc,
            max_bytes: 200_000,
            wide: false,
        };
        std::fs::write(path, disccraft_mpeg2venc::encode_still(&frame, &options)?)?;
        Ok(())
    }

    #[test]
    fn missing_asset_is_unsupported_media() -> Result<(), Box<dyn Error>> {
        // (A word of the messages about the capacity in its path.)
        let path = temp_path("capacity-missing");
        let _ = std::fs::remove_file(&path);

        let mut project = Project::default();
        project.settings.kind = DiscKind::Dvd;
        let asset = project.add_asset(&path)?;
        let timeline = project.add_timeline(asset, None)?;
        project.settings.first_play = Link::Timeline {
            id: timeline,
            chapter: 0,
        };

        let mut problems = Vec::new();
        check(&project, &mut problems);

        assert!(has_code(&problems, "unsupportedMedia"), "{problems:?}");
        assert!(!has_code(&problems, "capacityExceeded"), "{problems:?}");
        Ok(())
    }

    #[test]
    fn capacity_exceeded_for_large_passthrough() -> Result<(), Box<dyn Error>> {
        let path = temp_path("capacity");
        write_m2v(&path)?;

        let mut project = Project::default();
        project.settings.kind = DiscKind::Dvd;
        project.settings.capacity = Capacity::Custom { bytes: 1000 };
        let asset = project.add_asset(&path)?;
        let timeline = project.add_timeline(asset, None)?;
        project.settings.first_play = Link::Timeline {
            id: timeline,
            chapter: 0,
        };

        let mut problems = Vec::new();
        check(&project, &mut problems);
        let _ = std::fs::remove_file(&path);

        assert!(has_code(&problems, "capacityExceeded"), "{problems:?}");
        assert!(!has_code(&problems, "unsupportedMedia"), "{problems:?}");
        Ok(())
    }

    /// M6.930: a Blu-ray whose video goes on it as it is has no rate to lower: it is told when it does not fit, as a DVD
    /// is (nothing was said before the build).
    #[test]
    fn a_blu_ray_larger_than_its_disc_is_told() -> Result<(), Box<dyn Error>> {
        let path = temp_path("bd-capacity");
        write_m2v(&path)?;
        let mut project = Project::default();
        project.settings.kind = DiscKind::BluRay;
        project.settings.bd_video = disccraft_project::BdVideo::Sd;
        let asset = project.add_asset(&path)?;
        let _ = project.add_timeline(asset, None)?;
        let problems_at = |project: &mut Project, bytes: u64| {
            project.settings.capacity = Capacity::Custom { bytes };
            let mut problems = Vec::new();
            check(project, &mut problems);
            problems
        };
        let small = problems_at(&mut project, 1000);
        let large = problems_at(&mut project, 1_000_000);
        let _ = std::fs::remove_file(&path);
        assert!(has_code(&small, "capacityExceeded"), "{small:?}");
        assert!(large.is_empty(), "{large:?}");
        Ok(())
    }
}
