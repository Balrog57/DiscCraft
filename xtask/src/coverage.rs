//! `cargo xtask coverage [--deep] [--all]` (M6.606): how much of the window's code (`crates/ui-egui`) and of the
//! engine's commands (`crates/engine`) the sweeps reach. The UI sweep (M6.603) and the command sweep (M6.604) run
//! built with `-C instrument-coverage` (in `target/coverage`, apart from the usual build); LLVM's tools from the
//! `llvm-tools-preview` component merge what they ran and report it, a line per file and the total of each crate.
//!
//! `--deep` runs the sweeps as `DISCCRAFT_SWEEP=deep`; `--all` runs every test of the two crates, not only the
//! sweeps. The report is in `target/coverage/report.txt`, the lines no test reached in `target/coverage/html/`
//! (open `index.html`).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::Result;

/// The files measured: the window's code and the engine's (the sweeps' own code left out).
const SOURCES: [&str; 2] = ["crates/ui-egui/src", "crates/engine/src"];

pub fn run(root: &Path, args: &[String]) -> Result<()> {
    let deep = args.iter().any(|arg| arg == "--deep");
    let all = args.iter().any(|arg| arg == "--all");
    let tools = llvm_tools()?;
    let target = root.join("target").join("coverage");
    let profiles = target.join("profiles");
    let _ = std::fs::remove_dir_all(&profiles);
    std::fs::create_dir_all(&profiles)
        .map_err(|error| format!("cannot create {}: {error}", profiles.display()))?;

    // The build scripts and procedural macros are instrumented too: what they write when they run goes with the
    // rest (else into the folder cargo runs them in, the repository among them).
    let build_profiles = target.join("build-profiles").join("%p-%m.profraw");
    // Without incremental compilation: code kept from an earlier build has its coverage data under the folder that
    // build ran in (a drive letter in the other case is another file to llvm-cov).
    let envs: [(&str, &OsStr); 4] = [
        ("RUSTFLAGS", OsStr::new("-C instrument-coverage")),
        ("CARGO_TARGET_DIR", target.as_os_str()),
        ("LLVM_PROFILE_FILE", build_profiles.as_os_str()),
        ("CARGO_INCREMENTAL", OsStr::new("0")),
    ];
    // Each test with its arguments and its package's folder (where cargo runs it: tests read files from there).
    let mut runs: Vec<(PathBuf, Vec<String>, PathBuf)> = Vec::new();
    let ui = crate::cargo_json::build_with_env(
        root,
        &["test", "-p", "disccraft-ui-egui", "--lib", "--no-run"],
        &envs,
    )?;
    let engine_targets: &[&str] = if all {
        &[
            "test",
            "-p",
            "disccraft-engine",
            "--lib",
            "--tests",
            "--no-run",
        ]
    } else {
        &[
            "test",
            "-p",
            "disccraft-engine",
            "--test",
            "command_sweep",
            "--no-run",
        ]
    };
    let engine = crate::cargo_json::build_with_env(root, engine_targets, &envs)?;
    let threads = std::thread::available_parallelism()
        .map_or(4, |count| count.get().clamp(2, 24))
        .to_string();
    for artifact in ui.artifacts.iter().chain(&engine.artifacts) {
        let Some(executable) = &artifact.executable else {
            continue;
        };
        if !artifact.test {
            continue;
        }
        let mut filter = vec!["--test-threads".to_string(), threads.clone()];
        if !all && artifact.target == "disccraft_ui_egui" {
            filter.insert(0, "ui_sweep".to_string());
        }
        runs.push((executable.clone(), filter, artifact.package_dir.clone()));
    }
    if runs.is_empty() {
        return Err("cargo built no test to run".to_string());
    }

    let logs = target.join("logs");
    let _ = std::fs::remove_dir_all(&logs);
    std::fs::create_dir_all(&logs)
        .map_err(|error| format!("cannot create {}: {error}", logs.display()))?;
    // M6.629: the tests' temporary files go to a folder of the run's, removed afterwards.
    let temp = target.join("xtask-test-tmp");
    crate::test_temp::prepare(&temp)?;
    let mut failed = Vec::new();
    for (executable, filter, package_dir) in &runs {
        let name = executable
            .file_stem()
            .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
        println!("coverage: running {name} {}", filter.join(" "));
        let mut command = Command::new(executable);
        let _ = crate::test_temp::apply(crate::without_xtask_env(&mut command), &temp)
            .args(filter)
            .env(
                "LLVM_PROFILE_FILE",
                profiles.join(format!("{name}-%p-%m.profraw")),
            )
            .current_dir(package_dir);
        let log = logs.join(format!("{name}.log"));
        let file = std::fs::File::create(&log)
            .map_err(|error| format!("cannot create {}: {error}", log.display()))?;
        let file_too = file
            .try_clone()
            .map_err(|error| format!("cannot write {}: {error}", log.display()))?;
        let _ = command.stdout(file).stderr(file_too);
        // The instrumented build is slower: a pass may take longer before it is a problem.
        let _ = command.env("DISCCRAFT_SWEEP_SLOW_SECS", "60").env(
            "DISCCRAFT_SWEEP_LIMIT_SECS",
            if deep { "36000" } else { "1800" },
        );
        if deep {
            let _ = command.env("DISCCRAFT_SWEEP", "deep");
        }
        let status = command
            .status()
            .map_err(|error| format!("cannot run {}: {error}", executable.display()))?;
        if !status.success() {
            // The end of its output: the failures and the summary.
            let text = std::fs::read_to_string(&log).unwrap_or_default();
            let tail: Vec<&str> = text.lines().rev().take(30).collect();
            for line in tail.into_iter().rev() {
                eprintln!("  {line}");
            }
            failed.push(format!("{name} (output in {})", log.display()));
        }
    }
    crate::test_temp::remove(&temp);

    let merged = target.join("sweeps.profdata");
    let raw: Vec<PathBuf> = std::fs::read_dir(&profiles)
        .map_err(|error| format!("cannot read {}: {error}", profiles.display()))?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "profraw"))
        .collect();
    let status = Command::new(&tools.profdata)
        .arg("merge")
        .arg("-sparse")
        .args(&raw)
        .arg("-o")
        .arg(&merged)
        .status()
        .map_err(|error| format!("cannot run llvm-profdata: {error}"))?;
    if !status.success() {
        return Err("llvm-profdata merge failed".to_string());
    }

    let objects = |command: &mut Command| {
        for (index, (executable, _, _)) in runs.iter().enumerate() {
            if index > 0 {
                let _ = command.arg("-object");
            }
            let _ = command.arg(executable);
        }
    };
    // The whole report (a filter by folder misses when the build wrote the drive letter in the other case), the
    // measured files picked from it.
    let mut report = Command::new(&tools.cov);
    let _ = report.arg("report");
    objects(&mut report);
    let output = report
        .arg(format!("-instr-profile={}", merged.display()))
        .output()
        .map_err(|error| format!("cannot run llvm-cov: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "llvm-cov report failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let whole = String::from_utf8_lossy(&output.stdout).into_owned();
    let rows = measured(&whole, root, &SOURCES);
    let totals = totals(&rows, &SOURCES);
    let mut text = String::new();
    for (crate_dir, total) in &totals {
        text.push_str(&format!("{crate_dir}: {total}\n"));
    }
    text.push_str(&by_file(&rows, root));
    let report_path = target.join("report.txt");
    std::fs::write(&report_path, &text)
        .map_err(|error| format!("cannot write {}: {error}", report_path.display()))?;

    let mut show = Command::new(&tools.cov);
    let _ = show.arg("show");
    objects(&mut show);
    let html = target.join("html");
    let _ = std::fs::remove_dir_all(&html);
    let status = show
        .arg(format!("-instr-profile={}", merged.display()))
        .arg("-format=html")
        .arg("-show-line-counts-or-regions")
        .arg(format!("-output-dir={}", html.display()))
        .args(
            rows.iter()
                .filter_map(|(_, row)| row.split_whitespace().next())
                .map(|file| whole_path(file, root)),
        )
        .status()
        .map_err(|error| format!("cannot run llvm-cov: {error}"))?;
    if !status.success() {
        return Err("llvm-cov show failed".to_string());
    }

    for (crate_dir, total) in &totals {
        println!("coverage: {crate_dir}: {total}");
    }
    println!(
        "coverage: per file in {}, the lines not reached in {}",
        report_path.display(),
        html.join("index.html").display()
    );
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "tests failed while measuring: {}",
            failed.join(", ")
        ))
    }
}

/// LLVM's coverage tools in the toolchain (the `llvm-tools-preview` component).
struct Tools {
    profdata: PathBuf,
    cov: PathBuf,
}

fn llvm_tools() -> Result<Tools> {
    let rustc = |args: &[&str]| -> Result<String> {
        let output = Command::new("rustc")
            .args(args)
            .output()
            .map_err(|error| format!("cannot run rustc: {error}"))?;
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    };
    let sysroot = rustc(&["--print", "sysroot"])?;
    let host = rustc(&["-vV"])?
        .lines()
        .find_map(|line| line.strip_prefix("host: ").map(str::to_string))
        .ok_or("rustc -vV names no host")?;
    let bin = Path::new(&sysroot)
        .join("lib")
        .join("rustlib")
        .join(host)
        .join("bin");
    let tool = |name: &str| bin.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    let tools = Tools {
        profdata: tool("llvm-profdata"),
        cov: tool("llvm-cov"),
    };
    if tools.profdata.is_file() && tools.cov.is_file() {
        Ok(tools)
    } else {
        Err(
            "LLVM's coverage tools are missing: rustup component add llvm-tools-preview"
                .to_string(),
        )
    }
}

/// A path compared: lower case, `/` between the parts.
fn plain(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}

/// `root` as an `llvm-cov report` may print it (`plain`, no `/` at the end): whole, and without its drive (M6.640:
/// llvm-cov leaves out the part all its files share, the drive when every one is on it).
fn root_forms(root: &Path) -> Vec<String> {
    let whole = plain(&root.to_string_lossy())
        .trim_end_matches('/')
        .to_string();
    let mut forms = vec![whole.clone()];
    if let Some((_, rest)) = whole.split_once(":/") {
        forms.push(rest.to_string());
    }
    forms
}

/// A file of an `llvm-cov report` as a whole path: with `root`'s drive when the report left it out.
fn whole_path(file: &str, root: &Path) -> String {
    let root = root.to_string_lossy();
    match root.split_once(':').map(|(drive, _)| drive) {
        Some(drive) if !file.contains(':') => format!("{drive}:/{}", file.replace('\\', "/")),
        _ => file.to_string(),
    }
}

/// The lines of an `llvm-cov report` for the files in `root`'s `dirs` (the sweeps' and the tests' own files left
/// out), each with its folder.
fn measured<'a>(report: &'a str, root: &Path, dirs: &[&'a str]) -> Vec<(&'a str, &'a str)> {
    let forms = root_forms(root);
    let mut out = Vec::new();
    for line in report.lines() {
        let Some(file) = line.split_whitespace().next() else {
            continue;
        };
        let file = plain(file);
        if file.ends_with("/sweep_tests.rs") || file.contains("/tests/") {
            continue;
        }
        if let Some(dir) = dirs.iter().find(|dir| {
            forms
                .iter()
                .any(|root| file.starts_with(&format!("{root}/{}/", plain(dir))))
        }) {
            out.push((*dir, line));
        }
    }
    out
}

/// The numbers of a line of an `llvm-cov report`: functions, functions missed, lines, lines missed.
fn numbers(line: &str) -> Option<[u64; 4]> {
    // Filename, regions, missed regions, cover, functions, missed functions, executed, lines, missed lines, ...
    let numbers: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter(|column| !column.ends_with('%') && *column != "-")
        .filter_map(|column| column.parse().ok())
        .collect();
    match numbers.as_slice() {
        [_, _, f, mf, l, ml, ..] => Some([*f, *mf, *l, *ml]),
        _ => None,
    }
}

/// A line per file (a file the coverage data names twice, its drive letter in either case, added up), the most
/// lines not reached first: lines not reached, lines, the share reached, the file under `root`.
fn by_file(rows: &[(&str, &str)], root: &Path) -> String {
    let prefixes: Vec<String> = root_forms(root)
        .into_iter()
        .map(|form| format!("{form}/"))
        .collect();
    let mut files: std::collections::BTreeMap<String, [u64; 4]> = std::collections::BTreeMap::new();
    for (_, line) in rows {
        let (Some(file), Some(counts)) = (line.split_whitespace().next(), numbers(line)) else {
            continue;
        };
        let file = plain(file);
        let file = prefixes
            .iter()
            .find_map(|prefix| file.strip_prefix(prefix.as_str()))
            .unwrap_or(&file)
            .to_string();
        let sum = files.entry(file).or_default();
        for (total, count) in sum.iter_mut().zip(counts) {
            *total += count;
        }
    }
    let mut sorted: Vec<(String, [u64; 4])> = files.into_iter().collect();
    sorted.sort_by_key(|(_, [_, _, _, missed])| std::cmp::Reverse(*missed));
    let mut text = String::from("\nlines not reached, lines, reached, file\n");
    for (file, [_, _, lines, missed]) in sorted {
        let reached = lines.saturating_sub(missed) as f64 * 100.0 / lines.max(1) as f64;
        text.push_str(&format!(
            "{missed:>6} {lines:>6} {reached:>6.1} %  {file}\n"
        ));
    }
    text
}

/// The line and function coverage of each folder in `dirs`, from its lines of an `llvm-cov report`.
fn totals(rows: &[(&str, &str)], dirs: &[&str]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for dir in dirs {
        let crate_name = dir.trim_end_matches("/src");
        let (mut lines, mut missed, mut functions, mut missed_functions) =
            (0_u64, 0_u64, 0_u64, 0_u64);
        for (_, line) in rows.iter().filter(|(row_dir, _)| row_dir == dir) {
            if let Some([f, mf, l, ml]) = numbers(line) {
                functions += f;
                missed_functions += mf;
                lines += l;
                missed += ml;
            }
        }
        if lines == 0 {
            continue;
        }
        let percent = |covered: u64, all: u64| covered as f64 * 100.0 / all.max(1) as f64;
        out.push((
            crate_name.to_string(),
            format!(
                "lines {}/{} ({:.1} %), functions {}/{} ({:.1} %)",
                lines - missed,
                lines,
                percent(lines - missed, lines),
                functions - missed_functions,
                functions,
                percent(functions - missed_functions, functions),
            ),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{measured, totals, whole_path};
    use std::path::Path;

    #[test]
    fn totals_add_up_a_crates_files() {
        let report = "Filename Regions Missed Cover Functions Missed Executed Lines Missed Cover Branches Missed Cover\n\
            ---\n\
            c:\\r\\crates\\ui-egui\\src\\a.rs 10 5 50.00% 4 1 75.00% 100 40 60.00% 0 0 -\n\
            C:\\r\\crates\\ui-egui\\src\\b.rs 10 0 100.00% 2 0 100.00% 50 0 100.00% 0 0 -\n\
            C:\\r\\crates\\ui-egui\\src\\sweep_tests.rs 10 0 100.00% 2 0 100.00% 50 0 100.00% 0 0 -\n\
            C:\\r\\crates\\engine\\src\\c.rs 10 10 0.00% 1 1 0.00% 10 10 0.00% 0 0 -\n\
            C:\\other\\crates\\engine\\src\\d.rs 10 10 0.00% 1 1 0.00% 10 10 0.00% 0 0 -\n\
            TOTAL 30 15 50.00% 7 2 71.43% 160 50 68.75% 0 0 -\n";
        let dirs = ["crates/ui-egui/src", "crates/engine/src"];
        let rows = measured(report, Path::new("C:\\r"), &dirs);
        assert_eq!(rows.len(), 3);
        let totals = totals(&rows, &dirs);
        assert_eq!(totals.len(), 2);
        assert_eq!(totals[0].0, "crates/ui-egui");
        assert!(totals[0].1.starts_with("lines 110/150"), "{}", totals[0].1);
        assert!(totals[0].1.contains("functions 5/6"), "{}", totals[0].1);
        assert!(totals[1].1.starts_with("lines 0/10"), "{}", totals[1].1);
        let table = super::by_file(&rows, Path::new("C:\\r"));
        assert!(
            table.contains("    40    100   60.0 %  crates/ui-egui/src/a.rs"),
            "{table}"
        );
    }

    /// M6.640: llvm-cov leaves out the drive when every file is on it: those rows count too, and go back whole to
    /// `llvm-cov show`.
    #[test]
    fn rows_without_the_drive_are_measured() {
        let report = "Filename Regions Missed Cover Functions Missed Executed Lines Missed Cover Branches Missed Cover\n\
            ---\n\
            r\\crates\\ui-egui\\src\\a.rs 10 5 50.00% 4 1 75.00% 100 40 60.00% 0 0 -\n\
            Users\\x\\crates\\ui-egui\\src\\b.rs 10 0 100.00% 2 0 100.00% 50 0 100.00% 0 0 -\n";
        let dirs = ["crates/ui-egui/src"];
        let rows = measured(report, Path::new("C:\\r"), &dirs);
        assert_eq!(rows.len(), 1);
        let table = super::by_file(&rows, Path::new("C:\\r"));
        assert!(table.contains("crates/ui-egui/src/a.rs"), "{table}");
        assert_eq!(
            whole_path("r\\crates\\ui-egui\\src\\a.rs", Path::new("C:\\r")),
            "C:/r/crates/ui-egui/src/a.rs"
        );
        assert_eq!(whole_path("C:\\r\\a.rs", Path::new("C:\\r")), "C:\\r\\a.rs");
    }
}
