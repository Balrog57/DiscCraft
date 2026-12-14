//! What a build writes, and whether the drives it writes to have room for it: asked by the window (M6.1064) and the
//! command line (M6.1066) before a build begins. A Blu-ray takes hours, and one that ran out of room told so at the end.

use crate::{BD_ROOT_NAMES, DVD_ROOT_NAMES, image_folder, image_part, work_folder};
use crate::{BuildOptions, OutputKind, TranscodeStatus, ready_cache, transcode_status};
use disccraft_project::{AssetId, DiscKind, Project, TimelineId};
use std::path::{Path, PathBuf};

/// A drive that has too little room for a build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomShort {
    /// The folder written to.
    pub folder: PathBuf,
    /// What is written there, about, in bytes.
    pub needed: u64,
    /// What can be written there, in bytes.
    pub free: u64,
}

/// The first of `writes` (a folder and the bytes written there) whose drive has too little room. What goes to one drive is
/// counted together; `free` tells a folder's room.
pub fn short_of_room(
    writes: &[(PathBuf, u64)],
    same_drive: impl Fn(&Path, &Path) -> bool,
    free: impl Fn(&Path) -> Option<u64>,
) -> Option<RoomShort> {
    writes.iter().find_map(|(folder, _)| {
        let needed = writes
            .iter()
            .filter(|(other, _)| other == folder || same_drive(other, folder))
            .fold(0_u64, |sum, (_, bytes)| sum.saturating_add(*bytes));
        let free = free(folder)?;
        (free < needed).then(|| RoomShort {
            folder: folder.clone(),
            needed,
            free,
        })
    })
}

/// How large a build's parts come out.
pub struct Sizes<'a> {
    /// The disc.
    pub disc: u64,
    /// Each timeline's titles, about.
    pub timeline: &'a dyn Fn(TimelineId) -> u64,
    /// Whether a video is converted by the build (its conversion is not in the cache yet).
    pub made_anew: &'a dyn Fn(AssetId) -> bool,
}

/// What a build with `options` writes, with the places: the disc ([`room_needed`]), and the conversions it has yet to make
/// to `cache`.
#[must_use]
pub fn writes_of(
    project: &Project,
    options: &BuildOptions,
    cache: &Path,
    sizes: &Sizes<'_>,
) -> Vec<(PathBuf, u64)> {
    let transcodes = project
        .timelines
        .iter()
        .filter(|(_, timeline)| {
            std::iter::once(&timeline.video)
                .chain(&timeline.more_video)
                .any(|asset| (sizes.made_anew)(*asset))
        })
        .fold(0_u64, |sum, (id, _)| {
            sum.saturating_add((sizes.timeline)(*id))
        });
    vec![
        (
            options.path.clone(),
            room_needed(project.settings.kind, options, sizes.disc),
        ),
        (cache.to_path_buf(), transcodes),
    ]
}

/// [`writes_of`] the build of `project` with `options` that begins now, its sizes worked out here; nothing when they
/// cannot be told (the build says what is wrong with the project).
#[must_use]
pub fn build_writes(project: &Project, options: &BuildOptions) -> Vec<(PathBuf, u64)> {
    let Ok(estimate) = disccraft_dvd::estimate(project) else {
        return Vec::new();
    };
    let cache = ready_cache(options);
    let status = transcode_status(project, Some(&cache));
    let sizes = Sizes {
        disc: estimate.estimated_bytes,
        timeline: &|id| {
            let mut found = estimate.timelines.iter().filter(|(of, _)| *of == id);
            found.next().map_or(0, |(_, bytes)| *bytes)
        },
        made_anew: &|asset| status.get(&asset) == Some(&TranscodeStatus::Untranscoded),
    };
    writes_of(project, options, &cache, &sizes)
}

/// The largest file of a disc folder that is in its image too for a moment (M6.1052): a DVD's VOB file, and a Blu-ray's clip
/// that is not written straight into the image.
const fn largest_twice(kind: DiscKind) -> u64 {
    match kind {
        DiscKind::Dvd => 1 << 30,
        DiscKind::BluRay => crate::LEAST_APART,
    }
}

/// How many bytes the output of a build of a disc of `kind` with `options` needs where it is written, for one of `disc`
/// bytes (its transcodes not counted). M6.1083: the image that is there stays until the new one is whole (a DDP image goes
/// once the folder of the new one is made), so it makes no room; only what a build that ended with the program left beside
/// it does. A disc folder takes the place of the one before, not of the transcodes that are kept in it.
fn room_needed(kind: DiscKind, options: &BuildOptions, disc: u64) -> u64 {
    let image = disc.saturating_add(largest_twice(kind).min(disc));
    let of_disc = |folder: &Path| {
        let names = DVD_ROOT_NAMES.iter().chain(&BD_ROOT_NAMES);
        names.fold(0_u64, |sum, name| {
            sum.saturating_add(bytes_at(&folder.join(name)))
        })
    };
    let path = &options.path;
    match options.output {
        OutputKind::Folder => disc.saturating_sub(of_disc(path)),
        OutputKind::Iso => {
            let left = of_disc(&image_folder(path)).saturating_add(bytes_at(&image_part(path)));
            image.saturating_sub(left)
        }
        OutputKind::Ddp => {
            let there = image.saturating_sub(bytes_at(path)).max(disc);
            there.saturating_sub(of_disc(&work_folder(path)))
        }
    }
}

/// How large the file or folder `path` is (the files in the folders of it too, at most some thousands).
fn bytes_at(path: &Path) -> u64 {
    let mut total = 0_u64;
    let mut waiting = vec![path.to_path_buf()];
    let mut left = 5_000_u32;
    while let Some(path) = waiting.pop() {
        let Ok(found) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if found.is_dir() {
            let entries = std::fs::read_dir(&path).into_iter().flatten().flatten();
            waiting.extend(entries.map(|entry| entry.path()));
        } else {
            total = total.saturating_add(found.len());
        }
        left = left.saturating_sub(1);
        if left == 0 {
            break;
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::{RoomShort, build_writes, room_needed, short_of_room};
    use crate::{BuildOptions, OutputKind};
    use disccraft_project::{DiscKind, Project};
    use std::path::{Path, PathBuf};

    #[test]
    fn what_goes_to_one_drive_is_counted_together() {
        let same = |one: &Path, other: &Path| one.parent() == other.parent();
        let free = |folder: &Path| Some(if folder.starts_with("big") { 100 } else { 30 });
        let writes =
            |one: &str, other: &str| [(PathBuf::from(one), 20_u64), (PathBuf::from(other), 20)];
        assert_eq!(short_of_room(&writes("big/a", "big/b"), same, free), None);
        assert_eq!(short_of_room(&writes("big/a", "small/b"), same, free), None);
        let short = short_of_room(&writes("small/a", "small/b"), same, free);
        assert_eq!(
            short,
            Some(RoomShort {
                folder: PathBuf::from("small/a"),
                needed: 40,
                free: 30
            })
        );
        // A drive that does not tell holds nothing up.
        assert_eq!(
            short_of_room(&writes("small/a", "small/b"), same, |_| None),
            None
        );
    }

    /// M6.1066: the disc's size without what is in its place already, and the cache the build uses.
    #[test]
    fn what_a_build_writes_is_told_before_it() -> Result<(), Box<dyn std::error::Error>> {
        let dir = disccraft_test_support::TempDir::new("build-writes")?;
        let rom = dir.join("rom");
        std::fs::create_dir_all(&rom)?;
        std::fs::write(rom.join("notes.bin"), vec![1_u8; 300_000])?;
        let mut project = Project::default();
        project.settings.rom_content = Some(rom.to_string_lossy().into_owned());
        let options = BuildOptions {
            output: OutputKind::Folder,
            path: dir.join("disc"),
            cache: Some(dir.join("cache")),
            audio_language: None,
            project_cache: None,
        };
        let writes = build_writes(&project, &options);
        let disc = writes.first().map_or(0, |(_, bytes)| *bytes);
        assert!((300_000..1_000_000).contains(&disc), "{writes:?}");
        let [(target, _), (cache, transcodes)] = writes.as_slice() else {
            return Err(format!("{writes:?}").into());
        };
        assert_eq!((target, cache), (&dir.join("disc"), &dir.join("cache")));
        assert_eq!(*transcodes, 0, "nothing to convert");
        // Built there before: what it takes is given back first.
        std::fs::create_dir_all(dir.join("disc").join("VIDEO_TS"))?;
        std::fs::write(
            dir.join("disc").join("VIDEO_TS").join("A.VOB"),
            vec![0; 200_000],
        )?;
        let again = build_writes(&project, &options);
        assert_eq!(again.first().map(|(_, bytes)| *bytes), Some(disc - 200_000));
        Ok(())
    }

    /// M6.1083: the image that is there stays until the new one is whole, so a build in its place needs a disc's room (it was
    /// taken for room that the build gets back), and a DVD's needs one of its VOB files more. A disc folder takes the place
    /// of the one before, not of the transcodes kept in it.
    #[test]
    fn an_image_that_is_there_makes_no_room() -> Result<(), Box<dyn std::error::Error>> {
        const VOB: u64 = 1 << 30;
        let dir = disccraft_test_support::TempDir::new("room-needed")?;
        let write = |path: PathBuf, bytes: usize| -> std::io::Result<()> {
            std::fs::create_dir_all(path.parent().unwrap_or(&path))?;
            std::fs::write(path, vec![0; bytes])
        };
        let needs = |output: OutputKind, name: &str, disc: u64| {
            let options = BuildOptions {
                output,
                path: dir.join(name),
                cache: None,
                audio_language: None,
                project_cache: None,
            };
            room_needed(DiscKind::Dvd, &options, disc)
        };
        assert_eq!(needs(OutputKind::Folder, "new", 4 * VOB), 4 * VOB);
        assert_eq!(needs(OutputKind::Iso, "new.iso", 4 * VOB), 5 * VOB);
        assert_eq!(needs(OutputKind::Ddp, "new", 4 * VOB), 5 * VOB);
        assert_eq!(needs(OutputKind::Iso, "new.iso", 1_000), 2_000);

        let image = dir.join("disc.iso");
        write(image.clone(), 900)?;
        assert_eq!(needs(OutputKind::Iso, "disc.iso", 4 * VOB), 5 * VOB);
        // What a build left that ended with the program.
        write(
            crate::image_folder(&image).join("VIDEO_TS/VTS_01_1.VOB"),
            300,
        )?;
        write(crate::image_part(&image), 200)?;
        assert_eq!(needs(OutputKind::Iso, "disc.iso", 4 * VOB), 5 * VOB - 500);

        let folder = dir.join("disc");
        write(folder.join("VIDEO_TS/VTS_01_1.VOB"), 400)?;
        write(folder.join("BDMV/STREAM/00001.m2ts"), 100)?;
        write(folder.join("disc.cache/0123.m2v"), 5_000)?;
        assert_eq!(needs(OutputKind::Folder, "disc", 1_000), 500);
        write(folder.join("AUDIO_TS/large.AOB"), 800)?;
        assert_eq!(needs(OutputKind::Folder, "disc", 1_000), 0);

        // The old master goes before the new one is written, and after its folder is.
        let ddp = dir.join("master");
        write(crate::work_folder(&ddp).join("VIDEO_TS/VTS_01_1.VOB"), 300)?;
        write(ddp.join("DDPID"), 100)?;
        assert_eq!(needs(OutputKind::Ddp, "master", 1_000), 1_600);
        write(ddp.join("IMAGE.DAT"), 4_000)?;
        assert_eq!(needs(OutputKind::Ddp, "master", 1_000), 700);
        Ok(())
    }
}
