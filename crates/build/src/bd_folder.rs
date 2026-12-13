//! Whether a Blu-ray folder is all there before an image is made of it (M6.904). Each navigation file is on the disc
//! twice, the second under `BDMV/BACKUP`, for the day one of them cannot be read; a folder with one of the two missing
//! or damaged gets an image with both, as a `VIDEO_TS` folder does with its IFOs and BUPs ([`crate::placing`]). A
//! stream file cut short, or missing though the disc plays it, cannot be made good, so the folder is refused: until
//! M6.904 an image was made of it, and the disc stopped there.

use disccraft_bdmv::mobj::read_movie_objects;
use disccraft_bdmv::outline::read_outline;
use disccraft_bdmv::whole::{NavFile, clip_source_packets};
use disccraft_udf::tree::TreeFile;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The largest navigation file read.
const MAX_NAV_BYTES: u64 = 16 * 1024 * 1024;
/// A source packet of a stream file.
const SOURCE_PACKET_BYTES: u64 = 192;

/// The file of `files` named `path` whatever its case.
fn find<'a>(files: &'a [TreeFile], path: &str) -> Option<&'a TreeFile> {
    files
        .iter()
        .find(|file| file.path.eq_ignore_ascii_case(path))
}

/// The navigation file `file` when it is whole, else what is wrong with it.
fn load(file: &TreeFile, kind: NavFile) -> Result<Vec<u8>, String> {
    let shown = file.source.display();
    let size = std::fs::metadata(&file.source)
        .map_err(|e| format!("{shown}: {e}"))?
        .len();
    if size > MAX_NAV_BYTES {
        return Err(format!("{shown}: too large for a navigation file"));
    }
    let data = std::fs::read(&file.source).map_err(|e| format!("{shown}: {e}"))?;
    if kind.is_whole(&data) {
        Ok(data)
    } else {
        Err(format!("{shown}: cut short or damaged"))
    }
}

/// The navigation file `name` (its path in `BDMV`) and its copy under `BACKUP`, both in `files` afterwards: each
/// stands in for the other when that one is missing or damaged. What the two say.
fn file_and_copy(files: &mut Vec<TreeFile>, name: &str, kind: NavFile) -> Result<Vec<u8>, String> {
    let paths = [format!("BDMV/{name}"), format!("BDMV/BACKUP/{name}")];
    let [main, copy] = paths
        .each_ref()
        .map(|path| find(files, path).map(|file| (file.clone(), load(file, kind))));
    let (good, bad_path, data) = match (main, copy) {
        (Some((_, Ok(data))), Some((_, Ok(_)))) => return Ok(data),
        (Some((good, Ok(data))), _) => (good, &paths[1], data),
        (_, Some((good, Ok(data)))) => (good, &paths[0], data),
        (Some((_, Err(error))), copy) => {
            return Err(format!(
                "{error}, and its copy in BDMV/BACKUP is {}; copy the disc again",
                if copy.is_some() { "too" } else { "missing" }
            ));
        }
        (None, Some((_, Err(error)))) => {
            return Err(format!(
                "{error}, and BDMV/{name} itself is missing; copy the disc again"
            ));
        }
        (None, None) => return Err(format!("there is no BDMV/{name}; copy the disc again")),
    };
    if let Some(bad) = files
        .iter_mut()
        .find(|file| file.path.eq_ignore_ascii_case(bad_path))
    {
        bad.source = good.source;
    } else {
        files.push(TreeFile {
            path: bad_path.clone(),
            source: good.source,
        });
    }
    Ok(data)
}

/// The names of the navigation files in `BDMV/<folder>` and its copy, in the order of their names.
fn names_in(files: &[TreeFile], folder: &str, extension: &str) -> BTreeSet<String> {
    let prefixes = [format!("BDMV/{folder}/"), format!("BDMV/BACKUP/{folder}/")];
    files
        .iter()
        .filter_map(|file| {
            let name = prefixes.iter().find_map(|prefix| {
                file.path
                    .get(..prefix.len())
                    .filter(|start| start.eq_ignore_ascii_case(prefix))
                    .and_then(|_| file.path.get(prefix.len()..))
            })?;
            let (stem, found) = name.rsplit_once('.')?;
            (!stem.contains('/') && found.eq_ignore_ascii_case(extension))
                .then(|| format!("{}.{extension}", stem.to_ascii_lowercase()))
        })
        .collect()
}

/// Makes `files`, those of the Blu-ray folder `bdmv` by their paths on the disc, whole (see the module).
///
/// # Errors
///
/// When a navigation file and its copy are both missing or damaged, or a stream file is missing or cut short that a
/// playlist the disc's movie objects play needs.
pub(crate) fn complete(bdmv: &Path, files: &mut Vec<TreeFile>) -> Result<(), String> {
    file_and_copy(files, "index.bdmv", NavFile::Index)?;
    let objects = file_and_copy(files, "MovieObject.bdmv", NavFile::MovieObject)?;
    let mut playlists = BTreeMap::new();
    for name in names_in(files, "PLAYLIST", "mpls") {
        let data = file_and_copy(files, &format!("PLAYLIST/{name}"), NavFile::PlayList)?;
        playlists.insert(name, data);
    }
    let mut clips = BTreeMap::new();
    for name in names_in(files, "CLIPINF", "clpi") {
        let data = file_and_copy(files, &format!("CLIPINF/{name}"), NavFile::ClipInfo)?;
        clips.insert(name, clip_source_packets(&data));
    }
    // Only what the movie objects play by its number: another tool may leave playlists of clips it took away.
    let played: BTreeSet<u32> = read_movie_objects(&objects)
        .unwrap_or_default()
        .iter()
        .flat_map(|object| object.commands.iter())
        .filter_map(|command| command.playlist())
        .collect();
    let mut checked = BTreeSet::new();
    for number in played {
        let name = format!("{number:05}.mpls");
        let Some(outline) = playlists
            .get(&name)
            .and_then(|data| read_outline(data).ok())
        else {
            continue;
        };
        for clip in outline
            .items
            .iter()
            .map(|item| &item.clip)
            .chain(outline.sub_paths.iter().map(|path| &path.clip))
            .filter(|clip| !clip.is_empty())
        {
            if checked.insert(clip.clone()) {
                check_clip(bdmv, files, &clips, clip).map_err(|error| {
                    format!("{error}, and the playlist {name} plays it; copy the disc again")
                })?;
            }
        }
    }
    Ok(())
}

/// The stream file and the clip information of `clip` there, and the stream as long as its clip information says.
fn check_clip(
    bdmv: &Path,
    files: &[TreeFile],
    clips: &BTreeMap<String, Option<u32>>,
    clip: &str,
) -> Result<(), String> {
    let missing =
        |folder: &str, name: &str| format!("{}: missing", bdmv.join(folder).join(name).display());
    let stream = format!("{clip}.m2ts");
    let file =
        find(files, &format!("BDMV/STREAM/{stream}")).ok_or_else(|| missing("STREAM", &stream))?;
    let info = format!("{clip}.clpi");
    let packets = clips
        .get(&info.to_ascii_lowercase())
        .ok_or_else(|| missing("CLIPINF", &info))?
        .unwrap_or(0);
    let size = std::fs::metadata(&file.source)
        .map_err(|e| format!("{}: {e}", file.source.display()))?
        .len();
    let wanted = u64::from(packets) * SOURCE_PACKET_BYTES;
    if size < wanted.max(1) {
        return Err(format!(
            "{}: cut short ({size} of {wanted} bytes)",
            file.source.display()
        ));
    }
    Ok(())
}
