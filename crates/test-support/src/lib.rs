//! What DiscCraft's tests that compare with ffmpeg share (AGENTS.md rule 9, M9.67): where ffmpeg and ffprobe are, and
//! where the fixtures they make are kept; and a folder of the temporary folder that goes when the test ends
//! ([`TempDir`], M6.629); and a Blu-ray clip's transport stream written by hand ([`m2ts`], M6.736); and the
//! files of a small `VIDEO_TS` folder ([`dvd_files`], M6.900); and what a reader costs of the processor ([`Effort`],
//! M6.1101). A dev-dependency only; nothing in the product uses it.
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

/// M6.972: [`ffmpeg`], when it also plays a DVD's titles through the disc's navigation: its `dvdvideo` demuxer and that
/// one's `-title`, which ffmpeg has from 7.0 on, built with libdvdread and libdvdnav (Ubuntu 24.04's 6.1 has not). When
/// it does not, that is printed and a test skips the comparison, as it does without ffmpeg.
pub fn ffmpeg_dvd() -> Option<PathBuf> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND
        .get_or_init(|| ffmpeg().filter(|tool| plays_dvds(tool)))
        .clone()
}

/// [`ffprobe`], when it also reads a DVD's titles, as [`ffmpeg_dvd`].
pub fn ffprobe_dvd() -> Option<PathBuf> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND
        .get_or_init(|| ffprobe().filter(|tool| plays_dvds(tool)))
        .clone()
}

/// M6.972: [`ffmpeg`], when it is of the release `least` (major, minor) or later, for a comparison with something older
/// ones do otherwise. When it is older, that is printed and a test skips the comparison, as it does without ffmpeg.
pub fn ffmpeg_from(least: (u32, u32)) -> Option<PathBuf> {
    static RELEASE: OnceLock<Option<(u32, u32)>> = OnceLock::new();
    let tool = ffmpeg()?;
    let release = *RELEASE.get_or_init(|| {
        let told = Command::new(&tool)
            .arg("-version")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        release(&String::from_utf8_lossy(&told.stdout))
    });
    if release.is_some_and(|release| release >= least) {
        return Some(tool);
    }
    let told = release.map_or_else(
        || "an unknown version".to_owned(),
        |(major, minor)| format!("ffmpeg {major}.{minor}"),
    );
    eprintln!(
        "{} is {told}, and the comparison needs {}.{} or later; skipping it",
        tool.display(),
        least.0,
        least.1
    );
    None
}

/// The release (major, minor) `ffmpeg -version` tells: `ffmpeg version 8.1.2-full_build…`, `n7.1`, `6.1.1-3ubuntu5`. A
/// build from between two releases (`N-118000-g…`, a date) counts as the one before it, by its libavformat, whose major
/// number is 54 more than ffmpeg's.
fn release(version: &str) -> Option<(u32, u32)> {
    let word = version.strip_prefix("ffmpeg version ")?.split(' ').next()?;
    let mut numbers = word
        .strip_prefix('n')
        .unwrap_or(word)
        .split(|c: char| !c.is_ascii_digit())
        .map(|digits| digits.parse().ok());
    if let (Some(Some(major @ 0..1000)), Some(Some(minor))) = (numbers.next(), numbers.next()) {
        return Some((major, minor));
    }
    let library = version
        .lines()
        .find_map(|line| line.strip_prefix("libavformat"))?;
    let major: u32 = library.trim_start().split('.').next()?.parse().ok()?;
    Some((major.checked_sub(54)?, 0))
}

/// The workspace's `target/fixtures`, where the tests keep the material they make with ffmpeg and look for the
/// material other tests made. Not created here.
pub fn fixtures() -> PathBuf {
    workspace().join("target/fixtures")
}

/// The workspace's folder, two above this crate's: without `..`, which Linux does not follow out of a folder that is
/// not there (M6.970).
fn workspace() -> &'static Path {
    let own = Path::new(env!("CARGO_MANIFEST_DIR"));
    own.ancestors().nth(2).unwrap_or(own)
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
mod effort;
pub use dvd::dvd_files;
pub use effort::{Effort, LONGEST_WAIT};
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

/// Whether `tool` (an ffmpeg or ffprobe that runs) has the `dvdvideo` demuxer and its `-title`, as its help says.
fn plays_dvds(tool: &Path) -> bool {
    let plays = Command::new(tool)
        .args(["-v", "error", "-h", "demuxer=dvdvideo"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|help| lists_option(&String::from_utf8_lossy(&help.stdout), "-title"));
    if !plays {
        eprintln!(
            "{} does not play DVDs (its dvdvideo demuxer, ffmpeg 7.0 and later, is missing); skipping what is \
             compared through it",
            tool.display()
        );
    }
    plays
}

/// Whether ffmpeg's help `text` of a demuxer lists the option `name`.
fn lists_option(text: &str, name: &str) -> bool {
    text.lines()
        .any(|line| line.split_whitespace().next() == Some(name))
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

    /// M6.972: what ffmpeg 9.0 and ffmpeg 6.1 answer when asked for the DVD demuxer's options; a program that says
    /// nothing plays no DVDs.
    #[test]
    fn the_dvd_demuxer_is_known_by_its_title_option() {
        let with = "Demuxer dvdvideo [DVD-Video]:\nDVD-Video demuxer AVOptions:\n  \
                    -region            <int>        .D......... playback region number (0=free)\n  \
                    -title             <int>        .D......... title number (0=auto) (from 0 to 99) (default 0)\n";
        assert!(lists_option(with, "-title"));
        assert!(!lists_option(with, "-chapter"));
        assert!(!lists_option("Unknown format 'dvdvideo'.\n", "-title"));
        assert!(!plays_dvds(Path::new("disccraft-no-such-tool")));
    }

    /// M6.972: the release in the first line of `ffmpeg -version`; a build from between releases is told by its
    /// libavformat.
    #[test]
    fn the_release_is_read_from_the_version() {
        for (word, told) in [
            ("9.0.2-full_build-www.gyan.dev", (9, 0)),
            ("6.1.1-3ubuntu5", (6, 1)),
            ("n8.1", (8, 1)),
            ("7.1.1", (7, 1)),
            ("N-121000-g1234abcdef", (8, 0)),
            ("2026-03-01-git-1234abcdef-full_build", (8, 0)),
        ] {
            let version = format!(
                "ffmpeg version {word} Copyright (c) 2000-2026 the FFmpeg developers\n\
                 libavcodec     62. 11.100 / 62. 11.100\nlibavformat    62.  3.100 / 62.  3.100\n"
            );
            assert_eq!(release(&version), Some(told), "{word}");
        }
        assert_eq!(release("something else"), None);
        assert!(ffmpeg_from((u32::MAX, 0)).is_none());
        assert_eq!(ffmpeg_from((0, 0)), ffmpeg());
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
        assert!(!fixtures.components().any(|part| part.as_os_str() == ".."));
        // The fixtures' folder is there only once a test has made something in it.
        let manifest = std::fs::read_to_string(workspace().join("Cargo.toml")).unwrap();
        assert!(manifest.contains("[workspace]"));
    }
}
