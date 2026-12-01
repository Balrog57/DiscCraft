//! `cargo xtask design` (M9.91): the Craft apps' design-system lint (craft-design-lint) over DiscCraft.
//!
//! - `clippy.toml` must carry the Craft apps' list of banned egui widgets and raw colour constructors (the template
//!   between its BEGIN and END lines; `craft-design-lint clippy --write` merges a newer one in). Clippy then refuses
//!   them in every crate.
//! - The syntax rules (`design-lint.toml`: literal sizes, named colour constants, style changes from app code) run over
//!   the screens' code. Their counts may fall, never rise, over `design-lint.baseline.toml`; `--write-baseline` records
//!   the counts after they fell.

use crate::Result;
use std::path::Path;

/// The configuration of the syntax rules, at the repository's root.
const CONFIG: &str = "design-lint.toml";
/// The counts the syntax rules may not rise over.
const BASELINE: &str = "design-lint.baseline.toml";

pub(crate) fn run(root: &Path, write_baseline: bool) -> Result<()> {
    craft_design_lint::check_clippy(root.join("clippy.toml")).map_err(|error| error.to_string())?;
    println!("design: clippy.toml carries the Craft apps' list");

    let config =
        craft_design_lint::Config::load(&root.join(CONFIG)).map_err(|error| error.to_string())?;
    let report = craft_design_lint::check(&config, root).map_err(|error| error.to_string())?;
    if report
        .findings
        .iter()
        .any(|finding| finding.rule == "parse")
    {
        print!("{}", report.render());
        return Err("design: a file does not parse".to_owned());
    }
    let baseline_path = root.join(BASELINE);
    if write_baseline {
        let baseline = craft_design_lint::Baseline::from_report(&report);
        std::fs::write(&baseline_path, baseline.to_toml())
            .map_err(|error| format!("{}: {error}", baseline_path.display()))?;
        println!(
            "design: wrote {BASELINE} with {} findings",
            baseline.total()
        );
        return Ok(());
    }
    let checked = craft_design_lint::Baseline::load(&baseline_path)
        .map_err(|error| error.to_string())?
        .check(&report);
    if checked.exit_code() != 0 {
        print!("{}", checked.render());
        return Err(format!(
            "design: findings rose over {BASELINE} (fix them, or mark a reasoned exception)"
        ));
    }
    println!("design: {}", report.summary_line());
    Ok(())
}
