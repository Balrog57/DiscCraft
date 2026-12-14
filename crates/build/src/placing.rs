//! Where the files of a `VIDEO_TS` folder go in an image of it (M6.900). A player finds the video by the sectors the
//! IFOs give, not by the files' names: each title set's start in `VIDEO_TS.IFO`, each VOBS's start and the BUP's place
//! in its set's IFO. DiscCraft's own folders are laid out one file after another with 16 sectors before each BUP, but
//! another tool's are not (it may leave no sectors there, or more, or some between the title sets), so the files are
//! put where their IFOs say. A folder that is not whole is refused: until M6.900 an image was made of it, and the disc
//! stopped or did not start.

use crate::ECC_BLOCK_SECTORS;
use disccraft_ifo::{ManagerPlaces, SetPlaces, read_manager_places, read_title_set_places};
use disccraft_udf::image::ImageFile;
use std::path::Path;

/// The largest IFO read.
const MAX_IFO_BYTES: u64 = 64 * 1024 * 1024;
/// The most VOB files of a title set's video.
const MAX_VOB_PARTS: u8 = 9;
/// The most unused sectors (1 GiB) the title sets' starts, or the places of a set's files, may leave: more is no
/// padding but wrong addresses.
const MAX_UNUSED_SECTORS: u64 = 524_288;

/// The files in the image's order, each with the unused sectors before it.
pub(crate) struct Placing {
    pub(crate) files: Vec<ImageFile>,
    pub(crate) before: Vec<u32>,
    /// The title sets whose starts in `VIDEO_TS.IFO` cannot be kept (they overlap, or are far from the others), and
    /// where they are instead: the image needs an IFO that says so ([`crate::layer::set_title_set_starts`]).
    pub(crate) moved: Vec<(u8, u32)>,
}

/// One set's files, each with its place counted from the set's IFO, and where the set ends.
struct SetFiles {
    files: Vec<(ImageFile, u64)>,
    end: u64,
}

/// The whole sectors of a file, and whether it has only whole ones.
fn sectors_of(path: &Path) -> Result<(u64, bool), String> {
    let bytes = std::fs::metadata(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .len();
    Ok((bytes.div_ceil(2048), bytes.is_multiple_of(2048)))
}

fn find(files: &[ImageFile], name: &str) -> Option<ImageFile> {
    files.iter().find(|file| file.name == name).cloned()
}

/// The IFO `stem`.IFO of `files` and its BUP, with the places it gives: each stands in for the other when that one is
/// missing or damaged (they are the same bytes, kept twice for this).
fn ifo_and_bup<T>(
    folder: &Path,
    files: &[ImageFile],
    (stem, missing): (&str, &str),
    read: fn(&[u8]) -> Result<T, disccraft_ifo::IfoError>,
) -> Result<(ImageFile, ImageFile, T), String> {
    let [ifo_name, bup_name] = [format!("{stem}.IFO"), format!("{stem}.BUP")];
    let load = |name: &str| -> Option<Result<(ImageFile, T), String>> {
        let file = find(files, name)?;
        let shown = file.source.display().to_string();
        let data = std::fs::metadata(&file.source)
            .map_err(|e| format!("{shown}: {e}"))
            .and_then(|found| {
                if found.len() > MAX_IFO_BYTES {
                    return Err(format!("{shown}: too large for an IFO"));
                }
                std::fs::read(&file.source).map_err(|e| format!("{shown}: {e}"))
            });
        Some(data.and_then(|data| {
            let places = read(&data).map_err(|e| format!("{shown}: {e}"))?;
            Ok((file, places))
        }))
    };
    let named = |file: &ImageFile, name: &str| ImageFile {
        name: name.to_string(),
        source: file.source.clone(),
    };
    match (load(&ifo_name), load(&bup_name)) {
        (Some(Ok((ifo, places))), bup) => {
            let bup = match bup {
                Some(Ok((bup, _))) => bup,
                _ => named(&ifo, &bup_name),
            };
            Ok((ifo, bup, places))
        }
        (_, Some(Ok((bup, places)))) => Ok((named(&bup, &ifo_name), bup, places)),
        (Some(Err(error)), _) | (None, Some(Err(error))) => Err(error),
        (None, None) => Err(format!(
            "{}: {ifo_name} is missing{missing}",
            folder.display()
        )),
    }
}

/// Whether `place` leaves more than any padding behind `end`: the address of a damaged IFO. (M6.997: the image was
/// filled up to it with zeros, to 8 TB at most, until the disk was full.)
fn far_behind(end: u64, place: u32) -> bool {
    u64::from(place).saturating_sub(end) > MAX_UNUSED_SECTORS
}

/// The VOB files `names` (in order) of a VOBS that starts at `start` of its set and has `needed` sectors by its IFO.
fn vobs(
    folder: &Path,
    files: &[ImageFile],
    names: &[String],
    (ifo, start, needed): (&str, u32, u32),
    set: &mut SetFiles,
) -> Result<(), String> {
    let Some(first) = names.first() else {
        return Ok(());
    };
    if set.end > u64::from(start) || far_behind(set.end, start) {
        return Err(format!(
            "{}: {first} does not fit where {ifo} has it: the files are not those the IFO was made for",
            folder.display()
        ));
    }
    let mut end = u64::from(start);
    for name in names {
        let Some(file) = find(files, name) else {
            break;
        };
        let (sectors, whole) = sectors_of(&file.source)?;
        set.files.push((file, end));
        end = end.saturating_add(sectors);
        // What follows a part that ends inside a sector is not where the IFO has it.
        if !whole {
            break;
        }
    }
    let have = end.saturating_sub(u64::from(start));
    if have == 0 && needed > 0 {
        return Err(format!(
            "{}: {first} is missing or empty, and {ifo} plays video from it",
            folder.display()
        ));
    }
    if have < u64::from(needed) {
        return Err(format!(
            "{}: the video of {ifo} is cut short: {first}{} has {have} of its {needed} sectors",
            folder.display(),
            if names.len() > 1 { " and on" } else { "" }
        ));
    }
    set.end = end;
    Ok(())
}

/// The set of the IFO `stem`, whose files are `places` apart.
fn set_files(
    folder: &Path,
    files: &[ImageFile],
    (stem, places): (&str, &SetPlaces),
    (ifo, bup): (ImageFile, ImageFile),
) -> Result<SetFiles, String> {
    let ifo_name = ifo.name.clone();
    let mut set = SetFiles {
        end: sectors_of(&ifo.source)?.0,
        files: vec![(ifo, 0)],
    };
    if let Some(start) = places.menu_vobs {
        vobs(
            folder,
            files,
            &[format!("{stem}.VOB")],
            (&ifo_name, start, places.menu_sectors),
            &mut set,
        )?;
    }
    if let Some(start) = places.title_vobs {
        let title = stem.strip_suffix("_0").unwrap_or(stem);
        let names: Vec<String> = (1..=MAX_VOB_PARTS)
            .map(|part| format!("{title}_{part}.VOB"))
            .collect();
        vobs(
            folder,
            files,
            &names,
            (&ifo_name, start, places.title_sectors),
            &mut set,
        )?;
    }
    // A BUP whose place is taken (a VOB file with more than the IFO knows of) goes after it, in an ECC block of its own;
    // so does one whose place is gigabytes on.
    let at = if u64::from(places.bup) < set.end || far_behind(set.end, places.bup) {
        set.end.saturating_add(u64::from(ECC_BLOCK_SECTORS))
    } else {
        u64::from(places.bup)
    };
    set.end = at.saturating_add(sectors_of(&bup.source)?.0);
    set.files.push((bup, at));
    Ok(set)
}

/// Where the sets start: where `VIDEO_TS.IFO` says (a title set no title is in, after the one before), or one after
/// another when those starts cannot be right, with the title sets that moves.
fn set_starts(manager: &ManagerPlaces, ends: &[u64]) -> Result<(Vec<u64>, Vec<(u8, u32)>), String> {
    let mut kept = Vec::with_capacity(ends.len());
    let mut next = 0_u64;
    let mut unused = 0_u64;
    let mut right = true;
    for (number, length) in ends.iter().enumerate() {
        let start = manager
            .starts
            .iter()
            .find(|(set, _)| usize::from(*set) == number)
            .map_or(next, |(_, start)| u64::from(*start));
        right &= start >= next;
        unused = unused.saturating_add(start.saturating_sub(next));
        kept.push(start);
        next = start.saturating_add(*length);
    }
    if right && unused <= MAX_UNUSED_SECTORS {
        return Ok((kept, Vec::new()));
    }
    let mut starts = Vec::with_capacity(ends.len());
    let mut moved = Vec::new();
    let mut next = 0_u64;
    for (number, length) in ends.iter().enumerate() {
        starts.push(next);
        if let Some(set) = u8::try_from(number).ok().filter(|set| *set > 0) {
            let start = u32::try_from(next).map_err(|_| "the title sets are too large")?;
            moved.push((set, start));
        }
        next = next.saturating_add(*length);
    }
    Ok((starts, moved))
}

/// Places the files of the `VIDEO_TS` folder `folder`. Files its IFOs do not know (another title set than
/// `VIDEO_TS.IFO` lists, a menu VOB of a set without menus) come after the others.
///
/// # Errors
///
/// When an IFO is missing or damaged and so is its BUP, or a VOB file is missing, cut short or not the IFO's.
pub(crate) fn place_files(folder: &Path, files: &[ImageFile]) -> Result<Placing, String> {
    let (ifo, bup, manager) = ifo_and_bup(folder, files, ("VIDEO_TS", ""), read_manager_places)?;
    let mut sets = vec![set_files(
        folder,
        files,
        ("VIDEO_TS", &manager.set),
        (ifo, bup),
    )?];
    for number in 1..=manager.title_sets.min(99) {
        let stem = format!("VTS_{number:02}_0");
        let missing = format!(
            ", and VIDEO_TS.IFO lists {} title set{}",
            manager.title_sets,
            if manager.title_sets == 1 { "" } else { "s" }
        );
        let (ifo, bup, places) =
            ifo_and_bup(folder, files, (&stem, &missing), read_title_set_places)?;
        sets.push(set_files(folder, files, (&stem, &places), (ifo, bup))?);
    }
    let ends: Vec<u64> = sets.iter().map(|set| set.end).collect();
    let (starts, moved) = set_starts(&manager, &ends)?;
    let mut placing = Placing {
        files: Vec::with_capacity(files.len()),
        before: Vec::with_capacity(files.len()),
        moved,
    };
    let mut next = 0_u64;
    let mut unused = 0_u64;
    for (set, start) in sets.into_iter().zip(starts) {
        for (file, place) in set.files {
            let at = start.saturating_add(place);
            unused = unused.saturating_add(at.saturating_sub(next));
            placing.before.push(
                u32::try_from(at.saturating_sub(next))
                    .map_err(|_| "the title sets are too large")?,
            );
            next = at.saturating_add(sectors_of(&file.source)?.0);
            placing.files.push(file);
        }
    }
    // Each set within the limit, but all of them together not.
    if unused > MAX_UNUSED_SECTORS.saturating_mul(2) {
        return Err(format!(
            "{}: the IFOs leave {} GB unused between the files: they are damaged",
            folder.display(),
            unused.saturating_mul(2048) / 1_000_000_000
        ));
    }
    for file in files {
        if !placing.files.iter().any(|placed| placed.name == file.name) {
            placing.files.push(file.clone());
            placing.before.push(0);
        }
    }
    Ok(placing)
}
