//! What DiscCraft's tests that compare with ffmpeg share (AGENTS.md rule 9, M9.67): where ffmpeg and ffprobe are, and
//! where the fixtures they make are kept; and a folder of the temporary folder that goes when the test ends
//! ([`TempDir`], M6.629); and a Blu-ray clip's transport stream written by hand ([`m2ts`], M6.736); and the
//! files of a small `VIDEO_TS` folder ([`dvd_files`], M6.900). A dev-dependency only; nothing in the product uses it.
//!
//! A tool is looked for as the tests always have, `DISCCRAFT_FFMPEG` / `DISCCRAFT_FFPROBE` first; without one, through
//! craft-libs' oracle-test search ([`craft_media_testkit::tool`]: `CRAFT_MEDIA_FFMPEG` / `CRAFT_MEDIA_FFPROBE`, the
//! `PATH`, then the usual install folders). It counts only when it answers `-version`; without it, a test skips only
//! the part that compares.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

/// ffmpeg, when there is one that runs (found once for the test program).
pub fn ffmpeg() -> Option<PathBuf> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND
        .get_or_init(|| find(std::env::var_os("DISCCRAFT_FFMPEG"), "ffmpeg"))
        .clone()
}

/// ffprobe, when there is one that runs (found once for the test program).
pub fn ffprobe() -> Option<PathBuf> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND
        .get_or_init(|| find(std::env::var_os("DISCCRAFT_FFPROBE"), "ffprobe"))
        .clone()
}

/// The workspace's `target/fixtures`, where the tests keep the material they make with ffmpeg and look for the
/// material other tests made. Not created here.
pub fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/fixtures")
}

/// A name beside the fixture `out` that no other test thread or process uses, with `out`'s extension (ffmpeg picks
/// its muxer from it): a fixture is made there and then moved to `out`, so a test never reads one another test is
/// still writing (craft-media-testkit's).
pub use craft_media_testkit::temp_path;

/// M9.160: moves `part`, just made, to `path`. When another test has made `path` meanwhile (and may be reading it: Windows
/// moves no file over one that is open), that one stands and `part` is removed.
///
/// # Errors
///
/// When `part` cannot be moved and there is no file at `path`.
pub fn into_place(part: &Path, path: &Path) -> std::io::Result<()> {
    let Err(error) = std::fs::rename(part, path) else {
        return Ok(());
    };
    if !path.is_file() {
        return Err(error);
    }
    let _ = std::fs::remove_file(part);
    Ok(())
}

mod dvd;
pub use dvd::dvd_files;
pub mod hostile;
pub mod m2ts;

/// A new, empty folder of the temporary folder for a test (`disccraft-<name>-<process>-<n>`), removed with what is in
/// it when the value is dropped: at the end of the test, and when it fails as well (M6.629: the tests used to leave
/// thousands of folders behind). It reads as the folder's path (`dir.join("a.mp4")`, `&dir` where a `&Path` is
/// asked for).
#[derive(Debug)]
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    /// Makes the folder (what an earlier run of the same process number left there goes first).
    ///
    /// # Errors
    ///
    /// When the folder cannot be made.
    pub fn new(name: &str) -> std::io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("disccraft-{name}-{}-{number}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path)?;
        Ok(Self { path })
    }

    /// The folder.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl std::ops::Deref for TempDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// `explicit` (the DISCCRAFT_ variable) when it is set, else the tool craft-libs' search finds, else `name` for the
/// system to look up; `None` when that does not answer `-version`.
fn find(explicit: Option<OsString>, name: &str) -> Option<PathBuf> {
    let path = match explicit.filter(|path| !path.is_empty()) {
        Some(path) => PathBuf::from(path),
        None => craft_media_testkit::tool(name).unwrap_or_else(|| PathBuf::from(name)),
    };
    answers(&path).then_some(path)
}

fn answers(program: &Path) -> bool {
    Command::new(program)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn a_tool_that_does_not_run_is_none() {
        let missing = std::env::temp_dir()
            .join("disccraft-no-such-tool")
            .join("ffmpeg.exe");
        assert_eq!(find(Some(missing.into_os_string()), "ffmpeg"), None);
        assert_eq!(find(None, "disccraft-no-such-tool"), None);
    }

    #[test]
    fn the_variable_wins_over_the_search() {
        let Some(ffmpeg) = ffmpeg() else {
            eprintln!("ffmpeg not found; skipping");
            return;
        };
        // A name the search finds nothing for: the variable's tool is still used.
        assert_eq!(
            find(
                Some(ffmpeg.clone().into_os_string()),
                "disccraft-no-such-tool"
            ),
            Some(ffmpeg)
        );
        // An empty variable counts as not set.
        assert!(find(Some(OsString::new()), "ffmpeg").is_some());
    }

    #[test]
    fn a_temp_dir_goes_when_dropped_even_after_a_panic() {
        let dir = TempDir::new("temp-dir").unwrap();
        let other = TempDir::new("temp-dir").unwrap();
        assert_ne!(dir.path(), other.path());
        std::fs::write(dir.join("a.txt"), b"a").unwrap();
        let path = dir.path().to_path_buf();
        assert!(path.join("a.txt").is_file());
        drop(dir);
        assert!(!path.exists());
        // A test that fails unwinds through its values.
        let failed = other.path().to_path_buf();
        let result = std::panic::catch_unwind(move || {
            let _kept = other;
            panic!("the test fails");
        });
        assert!(result.is_err());
        assert!(!failed.exists());
    }

    /// M9.160: a part becomes the file; a second one finds it there, open or not, and goes; with nowhere to go it stays.
    #[test]
    fn a_part_is_moved_into_place() {
        let dir = TempDir::new("into-place").unwrap();
        let (part, path) = (dir.path().join("a.part"), dir.path().join("a"));
        std::fs::write(&part, b"one").unwrap();
        into_place(&part, &path).unwrap();
        let open = std::fs::File::open(&path).unwrap();
        std::fs::write(&part, b"one").unwrap();
        into_place(&part, &path).unwrap();
        drop(open);
        assert!(!part.exists());
        assert_eq!(std::fs::read(&path).unwrap(), b"one");
        std::fs::write(&part, b"two").unwrap();
        assert!(into_place(&part, &dir.path().join("none/b")).is_err());
        assert!(part.exists());
    }

    #[test]
    fn the_fixtures_are_the_workspaces() {
        let fixtures = fixtures();
        assert!(fixtures.ends_with("target/fixtures"));
        let manifest = std::fs::read_to_string(fixtures.join("../../Cargo.toml")).unwrap();
        assert!(manifest.contains("[workspace]"));
    }
}
