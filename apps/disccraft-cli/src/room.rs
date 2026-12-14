//! `build` says before it starts when a drive it writes to has too little room (M6.1066), as the window asks.

use disccraft_build::room::{build_writes, short_of_room};
use disccraft_build::{BuildOptions, OutputKind, project_cache_dir};
use disccraft_engine::Session;
use disccraft_platform::disk_room;
use std::path::Path;

/// The line for standard error when the build of the session's project will not fit where it writes: to `path`, and what
/// it converts to `cache`, or to the project's own. The estimate may be above what the disc takes, so the build goes on.
/// `free` tells a folder's room.
pub(crate) fn warning(
    session: &Session,
    (output, path): (&str, &Path),
    cache: Option<&Path>,
    free: impl Fn(&Path) -> Option<u64>,
) -> Option<String> {
    let kind = session.project.settings.kind;
    let options = BuildOptions {
        output: match output {
            "iso" => OutputKind::Iso,
            "ddp" => OutputKind::Ddp,
            _ => OutputKind::Folder,
        },
        path: path.to_path_buf(),
        cache: cache.map(Path::to_path_buf),
        audio_language: None,
        project_cache: session
            .path
            .as_deref()
            .map(|file| project_cache_dir(file, kind)),
    };
    let writes = build_writes(&session.project, &options);
    let short = short_of_room(&writes, disk_room::same_drive, free)?;
    // In MiB, as the build's summary; what there is, rounded down.
    Some(format!(
        "warning: the build needs about {} MiB, and there are {} MiB free where it writes ({}); it would stop when the drive is full",
        short.needed.div_ceil(1 << 20),
        short.free >> 20,
        short.folder.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::warning;
    use disccraft_engine::Session;

    /// M6.1066: a build larger than the room there is says so, with both sizes and the place; one that fits says nothing.
    #[test]
    fn a_build_without_room_says_so() -> Result<(), Box<dyn std::error::Error>> {
        let dir = disccraft_test_support::TempDir::new("cli-room")?;
        let rom = dir.join("rom");
        std::fs::create_dir_all(&rom)?;
        std::fs::write(rom.join("notes.bin"), vec![1_u8; 5 << 20])?;
        let mut session = Session::new();
        session.project.settings.rom_content = Some(rom.to_string_lossy().into_owned());
        let out = dir.join("disc");
        let said = |free: Option<u64>| warning(&session, ("folder", &out), None, |_| free);
        let text = said(Some(3 << 20)).ok_or("no warning")?;
        assert!(
            text.starts_with("warning: the build needs about 6 MiB, and there are 3 MiB free"),
            "{text}"
        );
        assert!(text.contains(&out.display().to_string()), "{text}");
        assert_eq!(said(Some(1 << 30)), None);
        assert_eq!(said(None), None, "a drive that does not tell");
        Ok(())
    }
}
