//! Import from a Blu-ray (M6.429): a timeline made of a playlist of a Blu-ray disc, folder or mounted image, to
//! author it again (a DVD of a Blu-ray, a Blu-ray with new menus).
//!
//! The playlist's play items become the timeline's video clips, in order, each its clip file
//! (`BDMV/STREAM/*.m2ts`) trimmed to the play item's IN and OUT times (on the clip's time line, which starts at the
//! presentation start of its clip information file). Each primary audio stream DiscCraft decodes (LPCM, AC-3)
//! becomes an audio track of the clips' sound in that stream, in the language the playlist gives it. A DTS stream
//! (and the core of a DTS-HD one) is taken out as a `.dts` of its core frames and becomes an audio track of that file
//! (M6.591; a disc carries the frames as they are); a Dolby TrueHD stream, as a `.ac3` of the Dolby Digital frames it
//! carries beside its own (M6.736; left out when it has none). The others (DTS-HD LBR, E-AC-3) are listed as left
//! out. Each presentation graphics subtitle stream becomes a subtitle track
//! (M6.491: a `.sup` taken out of the clips, at once or by the caller later; M6.590: in a DVD project too, whose build
//! draws it as a DVD's subpictures, M6.541). What the
//! playlist and the clip information say of each clip (its
//! length, picture and sound) is remembered as its probe, so the new timeline shows at once instead of after every
//! clip file has been read through. The entry marks become the chapter points, each
//! placed by its play item and its time in it, so the frames of the clips do not add up rounding. Encrypted discs
//! are not read: their clip files cannot be decoded, and nothing here works around that. The playlists are read by
//! [`disccraft_bdmv::outline`] (the public field tables, docs/formats/bdmv.md).

use std::path::{Path, PathBuf};

use crate::params::{opt_bool, opt_str, opt_u64, req_str};
use crate::{CommandResult, CommandSpec, Session};
use disccraft_bdmv::outline::{
    Outline, OutlineItem, OutlineMark, OutlineStream, clip_presentation, read_outline, video_format,
};
use disccraft_bdmv::whole::{NavFile, clip_source_packets};
use disccraft_project::{
    AssetId, AudioClip, AudioTrack, ClipTrim, FrameRate, MAX_AUDIO_TRACKS, MAX_TIMELINE_CLIPS,
    Tick, TimelineId,
};
use serde_json::Value;

use super::bluray_streams::{self, Came, Kind, Languages};
use super::{always_enabled, object};

/// The most playlist files read from one disc (a disc has at most 2000).
const MAX_PLAYLISTS: usize = 2_000;
/// The largest playlist or clip information file read.
const MAX_SIZE: u64 = 4 * 1024 * 1024;
/// The largest disc metadata file read for the disc's title.
const MAX_META: u64 = 256 * 1024;
/// A source packet of a clip's stream file.
const SOURCE_PACKET_BYTES: u64 = 192;
/// Ticks in one 45 kHz unit (254 016 000 000 / 45 000).
const TICKS_PER_45K: i64 = 5_644_800;

pub(crate) const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: "bluray.playlists",
        label: "Blu-ray Playlists",
        menu: &["File", "Import"],
        shortcut: None,
        params: r#"{"path": string (a drive, a disc folder, BDMV, .mpls)} → {"folder", "title", "main", "playlists": [{"playlist", "seconds", "chapters", "clips", "audio", "subtitles", "missing"?, "hevc"?, "error"?}]}"#,
        enabled: always_enabled,
        run: run_playlists,
        journal: false,
    },
    CommandSpec {
        id: "timeline.importBluray",
        label: "Import from Blu-ray",
        menu: &["File", "Import"],
        shortcut: None,
        params: r#"{"path": string, "playlist"?: number (default: the longest), "name"?: string, "subtitlesLater"?: bool (true: the subtitles, the DTS sound and the Dolby Digital of Dolby TrueHD sound are not taken out but returned as subtitleJobs)} → {"timeline", "playlist", "clips", "chapters", "audioTracks", "audioLeftOut": [string], "subtitleTracks", "subtitlesLeftOut": [string], "subtitleJobs": [job], "assets": [id], "existing": bool (a timeline of the same clips was there already)}"#,
        enabled: always_enabled,
        run: run_import,
        journal: true,
    },
    CommandSpec {
        id: "timeline.addBluraySubtitle",
        label: "Blu-ray Subtitles to Subtitle Tracks",
        menu: &["Timeline"],
        shortcut: None,
        params: r#"{"job": job (one of subtitleJobs, after it is taken out)} → {"asset", "track", "kind": "subtitle" | "audio"}"#,
        enabled: always_enabled,
        run: run_add_subtitle,
        journal: true,
    },
];

/// A disc's `BDMV` folder and its playlists, read or why not.
pub(crate) struct Disc {
    pub(crate) bdmv: PathBuf,
    pub(crate) playlists: Vec<(u32, Result<Outline, String>)>,
}

/// The disc at `path`: a drive (`F:`), a folder holding `BDMV`, the `BDMV` or `PLAYLIST` folder, or one `.mpls`
/// file (then only that playlist).
pub(crate) fn open_disc(path: &str) -> Result<Disc, String> {
    let trimmed = path.trim();
    let mut root = PathBuf::from(trimmed);
    // `F:` alone is the current folder on drive F; the disc is its root.
    if trimmed.len() == 2 && trimmed.ends_with(':') {
        root = PathBuf::from(format!("{trimmed}\\"));
    }
    if root
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("iso"))
    {
        return Err(format!(
            "{}: a disc image is read once it is mounted (on Windows, open it in Explorer): choose its drive",
            root.display()
        ));
    }
    let only = root.is_file().then(|| root.clone());
    let bdmv = match &only {
        // BDMV/PLAYLIST/x.mpls
        Some(file) => file
            .parent()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .ok_or_else(|| format!("{}: not in a BDMV folder", file.display()))?,
        None => [root.join("BDMV"), root.clone(), root.join("..")]
            .into_iter()
            .find(|folder| folder.join("PLAYLIST").is_dir() && folder.join("STREAM").is_dir())
            .ok_or_else(|| {
                format!(
                    "no Blu-ray (BDMV with PLAYLIST and STREAM) in {}",
                    root.display()
                )
            })?,
    };
    let files: Vec<PathBuf> = match only {
        Some(file) => vec![file],
        None => {
            let folder = bdmv.join("PLAYLIST");
            let mut files: Vec<PathBuf> = std::fs::read_dir(&folder)
                .map_err(|error| format!("{}: {error}", bdmv.display()))?
                .flatten()
                // One that only its copy is left of is read from that (M6.904).
                .chain(
                    std::fs::read_dir(bdmv.join("BACKUP").join("PLAYLIST"))
                        .into_iter()
                        .flatten()
                        .flatten(),
                )
                .map(|entry| entry.path())
                .filter(|path| {
                    path.is_file()
                        && path
                            .extension()
                            .is_some_and(|extension| extension.eq_ignore_ascii_case("mpls"))
                })
                .filter_map(|path| Some(folder.join(path.file_name()?)))
                .take(2 * MAX_PLAYLISTS)
                .collect();
            files.sort();
            files.dedup();
            files.truncate(MAX_PLAYLISTS);
            files
        }
    };
    let playlists = files
        .iter()
        .filter_map(|file| {
            let number = file
                .file_stem()
                .and_then(|stem| stem.to_str())
                .and_then(|stem| stem.parse::<u32>().ok())?;
            Some((
                number,
                read_whole(&bdmv, "PLAYLIST", file, NavFile::PlayList)
                    .and_then(|data| read_outline(&data).map_err(|error| error.to_string())),
            ))
        })
        .collect();
    Ok(Disc { bdmv, playlists })
}

/// The playlist or clip information `file` of `bdmv`'s folder `folder`; its copy under `BACKUP` when `file` is missing
/// or damaged and the copy is whole, as a player reads it (M6.904).
fn read_whole(bdmv: &Path, folder: &str, file: &Path, kind: NavFile) -> Result<Vec<u8>, String> {
    let read = read_small(file);
    if read.as_ref().is_ok_and(|data| kind.is_whole(data)) {
        return read;
    }
    file.file_name()
        .and_then(|name| read_small(&bdmv.join("BACKUP").join(folder).join(name)).ok())
        .filter(|data| kind.is_whole(data))
        .map_or(read, Ok)
}

/// A small file whole (a playlist, a clip information file).
fn read_small(path: &Path) -> Result<Vec<u8>, String> {
    let size = std::fs::metadata(path)
        .map_err(|error| format!("{}: {error}", path.display()))?
        .len();
    if size > MAX_SIZE {
        return Err(format!("{}: larger than {MAX_SIZE} bytes", path.display()));
    }
    std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))
}

/// The clip file of `clip` (`BDMV/STREAM/<clip>.m2ts`).
pub(crate) fn clip_file(bdmv: &Path, clip: &str) -> PathBuf {
    bdmv.join("STREAM").join(format!("{clip}.m2ts"))
}

/// The disc's title from its metadata (`BDMV/META/DL/bdmt_*.xml`, the `di:name` of `di:title`), when it has one.
pub(crate) fn disc_title(bdmv: &Path) -> Option<String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(bdmv.join("META").join("DL"))
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    let name = name.to_ascii_lowercase();
                    name.starts_with("bdmt_") && name.ends_with(".xml")
                })
        })
        .collect();
    files.sort();
    files.into_iter().find_map(|file| {
        if std::fs::metadata(&file).ok()?.len() > MAX_META {
            return None;
        }
        let text = String::from_utf8_lossy(&std::fs::read(&file).ok()?).into_owned();
        let title = text.find("<di:title>")?;
        let rest = text.get(title..)?;
        let start = rest.find("<di:name>")? + "<di:name>".len();
        let end = rest.find("</di:name>")?;
        let name = rest.get(start..end)?;
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        (!name.is_empty()).then_some(name)
    })
}

/// The playlist a disc plays as its main title: the longest (the first of equally long ones).
pub(crate) fn main_playlist(disc: &Disc) -> Option<u32> {
    disc.playlists
        .iter()
        .filter_map(|(number, outline)| Some((*number, outline.as_ref().ok()?.length())))
        .fold(None::<(u32, u64)>, |best, (number, length)| match best {
            Some((_, longest)) if longest >= length => best,
            _ => Some((number, length)),
        })
        .map(|(number, _)| number)
}

/// Whether DiscCraft decodes an audio stream of this coding type (LPCM, AC-3).
fn readable(coding: u8) -> bool {
    matches!(coding, 0x80 | 0x81)
}

/// Whether an audio stream of this coding type has DTS core frames, taken out as they are (M6.591): DTS, and the
/// core of DTS-HD High Resolution and Master Audio (DTS-HD LBR has none).
fn dts_core(coding: u8) -> bool {
    matches!(coding, 0x82 | 0x85 | 0x86)
}

/// Whether an audio stream of this coding type carries Dolby Digital (AC-3) frames beside its own, taken out as they
/// are (M6.736): Dolby TrueHD. Whether a stream really has them is known only once its clips are read.
fn dolby_digital_in(coding: u8) -> bool {
    coding == 0x83
}

/// What a Dolby TrueHD stream's job fails with when the stream carries no Dolby Digital frames (M6.736): it is left
/// out for that reason, which the window names.
pub const NO_DOLBY_DIGITAL: &str = "no Dolby Digital in it";

/// M6.721 (GitHub PR #46): the stream coding type of HEVC video, the stream type ITU-T H.222.0 gives HEVC
/// (Table 2-34), as a playlist names MPEG-2 (0x02) and H.264 (0x1B) video by theirs. Only an Ultra HD Blu-ray carries
/// it, and its playlists are not read (their extensions have no public specification): such a playlist is refused
/// with that reason, not with whatever fails later.
const HEVC_VIDEO: u8 = 0x24;

/// Whether a play item of `outline` plays HEVC video (an Ultra HD Blu-ray's).
fn plays_hevc(outline: &Outline) -> bool {
    outline
        .items
        .iter()
        .any(|item| item.video.is_some_and(|(coding, _)| coding == HEVC_VIDEO))
}

/// The name of an audio coding type.
fn audio_format(coding: u8) -> &'static str {
    match coding {
        0x80 => "LPCM",
        0x81 => "AC-3",
        0x82 => "DTS",
        0x83 => "Dolby TrueHD",
        0x84 | 0xA1 => "E-AC-3",
        0x85 => "DTS-HD HR",
        0x86 => "DTS-HD MA",
        0xA2 => "DTS-HD LBR",
        _ => "audio",
    }
}

/// A play item's audio streams for the list: language, format, and whether it is read (M6.736: and the part of it
/// that is, when it is not all of it: a Dolby TrueHD stream's Dolby Digital).
fn audio_list(streams: &[OutlineStream]) -> Vec<Value> {
    streams
        .iter()
        .map(|stream| {
            let mut listed = serde_json::json!({
                "language": stream.language_code(),
                "format": audio_format(stream.coding),
                "readable": readable(stream.coding)
                    || dts_core(stream.coding)
                    || dolby_digital_in(stream.coding),
            });
            if dolby_digital_in(stream.coding)
                && let Some(listed) = listed.as_object_mut()
            {
                let _ = listed.insert("part".to_owned(), Value::from("Dolby Digital"));
            }
            listed
        })
        .collect()
}

/// Tells the probe what the playlist and the clip information say of clip file `file` (its presentation from
/// `start` to `end`, 45 kHz): its length, picture size and rate, and whether it has sound DiscCraft reads. Only for
/// an HD picture (always 16:9); an SD clip's shape is left to the probe.
fn tell_probe(file: &Path, item: &OutlineItem, (start, end): (u32, u32)) {
    let Some(((width, height), fps)) = item.video.and_then(|(_, format)| video_format(format))
    else {
        return;
    };
    if height < 720 || end <= start {
        return;
    }
    let seconds = f64::from(end - start) / 45_000.0;
    let has_audio = item.audio.iter().any(|stream| readable(stream.coding));
    disccraft_transcode::tell_video(
        file,
        &disccraft_transcode::VideoProbe {
            seconds,
            width,
            height,
            fps,
            wide: true,
            has_audio,
        },
    );
    if has_audio {
        disccraft_transcode::tell_audio_seconds(file, seconds);
    }
}

/// M6.901: the play item whose streams of a kind (`of`) a playlist's timeline gets: the longest that lists any (the
/// first of equally long ones). A playlist may start with a short clip (a logo, a warning) that has one sound and no
/// subtitles while the film after it has them all; until then the first play item's were taken.
fn item_of_streams(
    outline: &Outline,
    of: fn(&OutlineItem) -> &[OutlineStream],
) -> Option<&OutlineItem> {
    outline
        .items
        .iter()
        .filter(|item| !of(item).is_empty())
        .fold(None::<&OutlineItem>, |best, item| match best {
            Some(longest) if longest.length() >= item.length() => best,
            _ => Some(item),
        })
}

/// A play item's primary audio streams.
fn audio_of(item: &OutlineItem) -> &[OutlineStream] {
    &item.audio
}

/// A play item's subtitle streams.
fn subtitles_of(item: &OutlineItem) -> &[OutlineStream] {
    &item.subtitles
}

/// Whether a timeline made of a playlist gets this audio stream: one DiscCraft reads, or takes out of the clips.
fn comes_in(stream: &OutlineStream) -> bool {
    readable(stream.coding)
        || ((dts_core(stream.coding) || dolby_digital_in(stream.coding)) && stream.pid.is_some())
}

/// The languages of the streams that a playlist's timeline gets, for [`bluray_streams::find_again`], and which of them it
/// gets.
fn streams_of(outline: &Outline) -> (Languages, (Vec<bool>, Vec<bool>)) {
    let sounds = item_of_streams(outline, audio_of).map_or(&[][..], audio_of);
    let subtitles = item_of_streams(outline, subtitles_of).map_or(&[][..], subtitles_of);
    let languages = |streams: &[OutlineStream]| streams.iter().map(language_of).collect();
    let come = |streams: &[OutlineStream], comes: fn(&OutlineStream) -> bool| {
        streams.iter().map(comes).collect()
    };
    (
        Languages {
            sounds: languages(sounds),
            subtitles: languages(subtitles),
        },
        (come(sounds, comes_in), come(subtitles, is_pg)),
    )
}

/// A stream's language as a track has it (ISO 639-1; empty when the disc's code has none).
fn language_of(stream: &OutlineStream) -> String {
    disccraft_bdmv::iso639_1(&stream.language_code())
        .unwrap_or_default()
        .to_owned()
}

/// Whether a subtitle stream is one the import takes out of the clips.
fn is_pg(stream: &OutlineStream) -> bool {
    stream.coding == 0x90 && stream.pid.is_some()
}

/// `bluray.playlists`: the playlists of the disc at `path`, with their lengths, chapters, clips and languages.
fn run_playlists(_session: &mut Session, params: &Value) -> CommandResult {
    let path = req_str(params, "path")?;
    let disc = open_disc(&path)?;
    let playlists: Vec<Value> = disc
        .playlists
        .iter()
        .map(|(number, outline)| match outline {
            Ok(outline) => {
                let clips: Vec<String> = outline.items.iter().map(|item| item.clip.clone()).collect();
                let missing = clips
                    .iter()
                    .any(|clip| !clip_file(&disc.bdmv, clip).is_file());
                serde_json::json!({
                    "playlist": number,
                    "seconds": outline.length() as f64 / 45_000.0,
                    "chapters": outline.chapters().len(),
                    "clips": clips,
                    "audio": item_of_streams(outline, audio_of)
                        .map(|item| audio_list(&item.audio))
                        .unwrap_or_default(),
                    "subtitles": item_of_streams(outline, subtitles_of)
                        .map(|item| item.subtitles.iter().map(OutlineStream::language_code).collect::<Vec<_>>())
                        .unwrap_or_default(),
                    "missing": missing,
                    "hevc": plays_hevc(outline),
                })
            }
            Err(error) => serde_json::json!({"playlist": number, "error": error}),
        })
        .collect();
    Ok(object(&[
        (
            "folder",
            Value::from(disc.bdmv.to_string_lossy().into_owned()),
        ),
        (
            "title",
            disc_title(&disc.bdmv).map_or(Value::Null, Value::from),
        ),
        (
            "main",
            main_playlist(&disc).map_or(Value::Null, Value::from),
        ),
        ("playlists", Value::from(playlists)),
    ]))
}

/// 45 kHz units as frames of the disc's standard rate, to the nearest frame.
pub(crate) fn frames_of(rate: FrameRate, units: u64) -> u32 {
    let ticks = i64::try_from(units)
        .unwrap_or(i64::MAX / TICKS_PER_45K)
        .saturating_mul(TICKS_PER_45K);
    u32::try_from(rate.frame_at(rate.snap_nearest(Tick(ticks))).max(0)).unwrap_or(u32::MAX)
}

/// A playlist laid out on a timeline: each play item's clip file and how it is trimmed, where each starts and where
/// the last ends (frames of the disc's rate).
pub(crate) struct Layout {
    pub(crate) clips: Vec<(PathBuf, ClipTrim)>,
    pub(crate) starts: Vec<u32>,
    pub(crate) end: u32,
}

/// The playlist `number` of `disc`, read.
pub(crate) fn outline_of(disc: &Disc, number: u32) -> Result<Outline, String> {
    let outline = disc
        .playlists
        .iter()
        .find(|(found, _)| *found == number)
        .ok_or_else(|| format!("no playlist {number:05}"))?
        .1
        .clone()
        .map_err(|error| format!("playlist {number:05}: {error}"))?;
    if outline.items.is_empty() {
        return Err(format!("playlist {number:05} plays nothing"));
    }
    if plays_hevc(&outline) {
        return Err(format!(
            "playlist {number:05} plays HEVC video (an Ultra HD Blu-ray), which DiscCraft does not import"
        ));
    }
    if outline.items.len() > MAX_TIMELINE_CLIPS {
        return Err(format!(
            "playlist {number:05} has {} clips; a timeline takes {MAX_TIMELINE_CLIPS}",
            outline.items.len()
        ));
    }
    Ok(outline)
}

/// How `outline` lies on a timeline at `rate`: each play item's clip file trimmed from its IN time (on the clip's
/// own time line, from the presentation start of its clip information file; a clip without one starts at the IN
/// time) for its length. A clip file shorter than its clip information says is refused (M6.904). When `tell`, what
/// the playlist and the clip information say of each clip is told to the probe.
pub(crate) fn layout(
    rate: FrameRate,
    disc: &Disc,
    outline: &Outline,
    tell: bool,
) -> Result<Layout, String> {
    let mut clips = Vec::with_capacity(outline.items.len());
    for item in &outline.items {
        let file = clip_file(&disc.bdmv, &item.clip);
        if !file.is_file() {
            return Err(format!("the clip file {} is missing", file.display()));
        }
        let information = disc
            .bdmv
            .join("CLIPINF")
            .join(format!("{}.clpi", item.clip));
        let information = read_whole(&disc.bdmv, "CLIPINF", &information, NavFile::ClipInfo).ok();
        let packets = information.as_deref().and_then(clip_source_packets);
        let wanted = u64::from(packets.unwrap_or(0)) * SOURCE_PACKET_BYTES;
        let size = std::fs::metadata(&file)
            .map_err(|error| format!("{}: {error}", file.display()))?
            .len();
        // M6.904: the film would stop there, and nothing said so before the build.
        if size < wanted {
            return Err(format!(
                "the clip file {} is cut short ({size} of {wanted} bytes): copy the disc again",
                file.display()
            ));
        }
        let presentation = information
            .and_then(|data| clip_presentation(&data).ok())
            .filter(|(start, _)| *start <= item.in_time);
        if tell && let Some(presentation) = presentation {
            tell_probe(&file, item, presentation);
        }
        let start = presentation.map_or(item.in_time, |(start, _)| start);
        let trim_start = frames_of(rate, u64::from(item.in_time - start));
        let length = frames_of(rate, u64::from(item.length())).max(1);
        clips.push((
            file,
            ClipTrim {
                start: trim_start,
                end: Some(trim_start.saturating_add(length)),
            },
        ));
    }
    let mut starts = Vec::with_capacity(clips.len());
    let mut end = 0u32;
    for (_, trim) in &clips {
        starts.push(end);
        end = end.saturating_add(trim.end.unwrap_or(trim.start).saturating_sub(trim.start));
    }
    Ok(Layout { clips, starts, end })
}

/// The frame of the timeline `layout` lays out where `mark` is: its play item's place plus its time into it; `None`
/// for a mark outside its play item or the playlist.
pub(crate) fn mark_frame(
    rate: FrameRate,
    outline: &Outline,
    layout: &Layout,
    mark: &OutlineMark,
) -> Option<u32> {
    let index = usize::from(mark.play_item);
    let item = outline.items.get(index)?;
    let start = layout.starts.get(index)?;
    if !(item.in_time..item.out_time).contains(&mark.time) {
        return None;
    }
    let frame = start.saturating_add(frames_of(rate, u64::from(mark.time - item.in_time)));
    (frame < layout.end).then_some(frame)
}

/// Two paths of the same file, however they are written.
fn same_file(a: &Path, b: &Path) -> bool {
    let text = |path: &Path| {
        std::path::absolute(path)
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .to_lowercase()
    };
    text(a) == text(b)
}

/// The project's asset of the file `file`, when it has one.
fn asset_of(session: &Session, file: &Path) -> Option<AssetId> {
    session
        .project
        .assets
        .values()
        .find(|asset| same_file(Path::new(&asset.path), file))
        .map(|asset| asset.id)
}

/// A timeline of the project made of `layout` (the same files, trimmed the same way), when it has one.
pub(crate) fn existing_timeline(session: &Session, layout: &Layout) -> Option<TimelineId> {
    session.project.timelines.values().find_map(|timeline| {
        let videos = timeline.videos();
        let same = videos.len() == layout.clips.len()
            && videos.iter().enumerate().zip(&layout.clips).all(
                |((index, asset), (file, trim))| {
                    session
                        .project
                        .assets
                        .get(asset)
                        .is_some_and(|asset| same_file(Path::new(&asset.path), file))
                        && timeline.video_trim(index) == *trim
                },
            );
        same.then_some(timeline.id)
    })
}

/// How an import names a stream (`jpn AC-3`).
fn stream_name(stream: &OutlineStream) -> String {
    format!("{} {}", stream.language_code(), audio_format(stream.coding))
}

/// What stands between a stream's name and a clip's in the import's lists of what was left out, when that clip has the
/// stream otherwise or not at all (M6.901: `jpn DTS (not in clip 00002)`). The window says it in its language.
pub const NOT_IN_CLIP: &str = " (not in clip ";

fn not_in_clip(name: &str, clip: &str) -> String {
    format!("{name}{NOT_IN_CLIP}{clip})")
}

/// The sound streams of each clip file, as the media reader numbers them (their PIDs), read once.
#[derive(Default)]
struct StreamNumbers(std::collections::HashMap<PathBuf, Option<Vec<u16>>>);

impl StreamNumbers {
    /// The number of the sound stream on `pid` of the clip file `file` of `item`; for a file that is no transport
    /// stream (or has no tables at its start), as many as the play item lists before it.
    fn of(&mut self, file: &Path, item: &OutlineItem, pid: u16) -> Option<u32> {
        let pids = self
            .0
            .entry(file.to_path_buf())
            .or_insert_with(|| disccraft_transcode::ts_sound_pids(file));
        let number = match pids {
            Some(pids) => pids.iter().position(|found| *found == pid),
            None => item
                .audio
                .iter()
                .filter(|stream| readable(stream.coding))
                .position(|stream| stream.pid == Some(pid)),
        };
        number.and_then(|number| u32::try_from(number).ok())
    }
}

/// An audio track of `clips` (each a clip file's part and where it starts) in the sound stream `stream`.
fn track_of<'a>(
    clips: impl Iterator<Item = (&'a (AssetId, ClipTrim), &'a u32)>,
    stream: u32,
    language: String,
) -> Option<AudioTrack> {
    let mut clips = clips.map(|((asset, trim), start)| AudioClip {
        asset: *asset,
        start: *start,
        trim_start: trim.start,
        trim_end: trim.end,
    });
    let first = clips.next()?;
    Some(AudioTrack {
        asset: first.asset,
        language,
        stream,
        start: first.start,
        trim_start: first.trim_start,
        trim_end: first.trim_end,
        more: clips.collect(),
    })
}

/// The audio track of the stream `stream`, the playlist's number `place` (M6.901): of each play item's clip, the
/// stream the item lists at that place, as a player plays it. A track plays one number of its files' streams, so a
/// clip that has it as another one is left out (the track is silent there), and so is one whose play item lists
/// none there. Gives the track (`None` when no clip has the stream) and the clips left out, named.
fn sound_track(
    outline: &Outline,
    (layout, clips): (&Layout, &[(AssetId, ClipTrim)]),
    (place, stream): (usize, &OutlineStream),
    numbers: &mut StreamNumbers,
) -> (Option<AudioTrack>, Vec<String>) {
    let name = stream_name(stream);
    let mut found: Vec<Option<u32>> = Vec::with_capacity(outline.items.len());
    let mut longest = None::<(u32, u32)>;
    for (item, (file, _)) in outline.items.iter().zip(&layout.clips) {
        let number = item
            .audio
            .get(place)
            .filter(|stream| readable(stream.coding))
            .and_then(|stream| numbers.of(file, item, stream.pid?));
        if let Some(number) = number
            && item.audio.get(place) == Some(stream)
            && longest.is_none_or(|(_, length)| item.length() > length)
        {
            longest = Some((number, item.length()));
        }
        found.push(number);
    }
    let Some((number, _)) = longest else {
        return (None, vec![name]);
    };
    let mut missing: Vec<String> = Vec::new();
    for (item, found) in outline.items.iter().zip(&found) {
        if found.is_some_and(|found| found != number) {
            let text = not_in_clip(&name, &item.clip);
            if !missing.contains(&text) {
                missing.push(text);
            }
        }
    }
    let language = language_of(stream);
    let has_it = clips
        .iter()
        .zip(&layout.starts)
        .zip(&found)
        .filter(|(_, found)| **found == Some(number))
        .map(|(clip, _)| clip);
    (track_of(has_it, number, language), missing)
}

/// What importing a playlist made.
pub(crate) struct Imported {
    pub(crate) timeline: TimelineId,
    pub(crate) clips: usize,
    pub(crate) chapters: usize,
    pub(crate) tracks: usize,
    pub(crate) left_out: Vec<String>,
    /// M6.491: the streams to take out of the disc (each a subtitle track then, M6.591: or a DTS audio track, M6.736:
    /// or a Dolby Digital one of a Dolby TrueHD stream), and the subtitles left out.
    pub(crate) subtitle_jobs: Vec<SubtitleJob>,
    pub(crate) subtitles_left_out: Vec<String>,
    pub(crate) assets: Vec<u64>,
    /// The project had a timeline of the playlist already: it is that one.
    pub(crate) existing: bool,
}

/// A timeline of playlist `number` of `disc` (named `name`, else after the disc): its clips, chapters and sound.
/// A timeline of the project made of the same clips is taken instead of making another.
pub(crate) fn import_playlist(
    session: &mut Session,
    disc: &Disc,
    number: u32,
    name: Option<String>,
) -> Result<Imported, String> {
    let outline = outline_of(disc, number)?;
    let rate = session.project.settings.frame_rate();
    let layout = layout(rate, disc, &outline, true)?;
    let mut assets: Vec<u64> = Vec::new();
    if let Some(timeline) = existing_timeline(session, &layout) {
        let (languages, come) = streams_of(&outline);
        bluray_streams::find_again(session, timeline, &languages, come);
        let found = session.project.timeline(timeline);
        return Ok(Imported {
            timeline,
            clips: layout.clips.len(),
            chapters: found.map_or(0, |timeline| timeline.chapters.len()),
            tracks: found.map_or(0, |timeline| timeline.audio.len()),
            left_out: Vec::new(),
            subtitle_jobs: Vec::new(),
            subtitles_left_out: Vec::new(),
            assets,
            existing: true,
        });
    }

    // Each clip file once, as an asset (one the project has is used again); each play item a trimmed clip of it.
    let mut clips: Vec<(AssetId, ClipTrim)> = Vec::with_capacity(layout.clips.len());
    for (file, trim) in &layout.clips {
        let asset = match asset_of(session, file) {
            Some(asset) => asset,
            None => session
                .project
                .add_asset(file)
                .map_err(|error| error.to_string())?,
        };
        if !assets.contains(&asset.0) {
            assets.push(asset.0);
        }
        clips.push((asset, *trim));
    }

    let title = disc_title(&disc.bdmv);
    let name = name.unwrap_or_else(|| match &title {
        Some(title) if Some(number) == main_playlist(disc) => title.clone(),
        Some(title) => format!("{title} {number:05}"),
        None => format!("Blu-ray {number:05}"),
    });
    let Some(&(first, _)) = clips.first() else {
        return Err(format!("playlist {number:05} plays nothing"));
    };
    let timeline = session
        .project
        .add_timeline(first, Some(name))
        .map_err(|error| error.to_string())?;

    // The sound: each primary audio stream DiscCraft reads a track of the clips' sound in it. M6.901: the stream is
    // found by its PID among the ones it reads in the clip file: a playlist lists them in an order of its own, and not
    // always all of them (counted as the playlist lists them, a track had another language's sound).
    let listed: Vec<OutlineStream> = item_of_streams(&outline, audio_of)
        .map(|item| item.audio.clone())
        .unwrap_or_default();
    let mut numbers = StreamNumbers::default();
    let mut tracks: Vec<AudioTrack> = Vec::new();
    let mut left_out: Vec<String> = Vec::new();
    // M6.591: DTS streams are taken out of the clips (each a job); M6.736: the Dolby Digital of TrueHD ones too.
    // Each with how many of the sounds read here come before it (M6.1022).
    let mut taken_out: Vec<(usize, OutlineStream)> = Vec::new();
    // M6.1103: what becomes of each, for the buttons that choose one.
    let mut sounds: Vec<Came> = Vec::new();
    for (place, stream) in listed.iter().enumerate() {
        let before = tracks.len();
        if (dts_core(stream.coding) || dolby_digital_in(stream.coding)) && stream.pid.is_some() {
            taken_out.push((tracks.len(), *stream));
        } else if readable(stream.coding) && tracks.len() < MAX_AUDIO_TRACKS {
            let (track, missing) =
                sound_track(&outline, (&layout, &clips), (place, stream), &mut numbers);
            left_out.extend(missing);
            tracks.extend(track);
        } else {
            left_out.push(stream_name(stream));
        }
        sounds.push(match u8::try_from(tracks.len()) {
            Ok(number) if tracks.len() > before => Came::Track(number),
            _ => Came::Left,
        });
    }
    let first_file = layout
        .clips
        .first()
        .map(|(file, _)| file.clone())
        .unwrap_or_default();
    if listed.is_empty() {
        // A playlist that lists no streams: as many as the first clip file has.
        let count = disccraft_transcode::audio_stream_count(&first_file);
        tracks = (0..count.min(MAX_AUDIO_TRACKS))
            .filter_map(|stream| {
                let all = clips.iter().zip(&layout.starts);
                track_of(all, u32::try_from(stream).ok()?, String::new())
            })
            .collect();
    }
    let track_count = tracks.len();
    let wide = disccraft_transcode::probe_video(&first_file)
        .ok()
        .map(|probe| probe.wide);
    if let Some(found) = session.project.timeline_mut(timeline) {
        found.more_video = clips.iter().skip(1).map(|(asset, _)| *asset).collect();
        found.video_trims = clips.iter().map(|(_, trim)| *trim).collect();
        if wide.is_some() {
            found.widescreen = wide;
        }
        found.audio.extend(tracks);
    }

    // The chapters: each entry mark at its play item's place plus its time into it.
    let mut chapters = 0usize;
    for mark in outline.marks.iter().filter(|mark| mark.kind == 1) {
        let Some(frame) = mark_frame(rate, &outline, &layout, mark) else {
            continue;
        };
        if frame == 0 {
            // The timeline's first chapter is there already.
            chapters += 1;
            continue;
        }
        if session
            .project
            .add_chapter(timeline, rate.tick_of(i64::from(frame)), None)
            .is_ok()
        {
            chapters += 1;
        }
    }
    session.project.adopt_first_play(timeline);
    let (mut jobs, subtitles_left_out) =
        subtitle_jobs(session, timeline, disc, &outline, (&layout, rate));
    let (sound_jobs, sound_left_out) = sound_jobs(
        session,
        timeline,
        (disc, &outline),
        (&layout, rate),
        &taken_out,
    );
    left_out.extend(sound_left_out);
    jobs.splice(0..0, sound_jobs);
    let job_of = |stream: &OutlineStream| {
        let mut jobs = jobs.iter();
        let is_its =
            |job: &&SubtitleJob| Some(job.pid) == stream.pid && (job.kind.streams())(stream.coding);
        jobs.find(is_its).map(|job| Came::Later(job.file.clone()))
    };
    let mut streams = super::BlurayStreams::default();
    let sounds = sounds.into_iter().zip(&listed);
    streams.sounds = sounds
        .map(|(came, stream)| job_of(stream).unwrap_or(came))
        .collect();
    let subtitles = item_of_streams(&outline, subtitles_of).map_or(&[][..], subtitles_of);
    let subtitles = subtitles
        .iter()
        .map(|stream| job_of(stream).unwrap_or(Came::Left));
    streams.subtitles = subtitles.collect();
    bluray_streams::keep(session, timeline, streams);
    for job in &jobs {
        session.making_file(&job.file);
    }
    Ok(Imported {
        timeline,
        clips: clips.len(),
        chapters,
        tracks: track_count,
        left_out,
        subtitle_jobs: jobs,
        subtitles_left_out,
        assets,
        existing: false,
    })
}

/// Ticks (254 016 000 000 a second) in a 90 kHz tick.
const TICKS_PER_90K: i64 = 2_822_400;

/// M6.491: a presentation graphics subtitle stream of an imported playlist, to be taken out of the disc's clips into
/// a `.sup` and laid as a subtitle track of the playlist's timeline. Taking it out reads the clips' transport stream
/// indexes, which the first time means reading the clips through (minutes from a disc drive), so the window takes it
/// out on a thread of its own ([`take_bluray_subtitle`]) and adds it then (`timeline.addBluraySubtitle`); the
/// command line takes it out during the import.
/// What a job takes out of the disc.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JobKind {
    /// A presentation graphics subtitle stream, into a `.sup` laid as a subtitle track (M6.491).
    Subtitle,
    /// A DTS stream's core frames, into a `.dts` laid as an audio track (M6.591).
    Dts,
    /// The Dolby Digital frames a Dolby TrueHD stream carries, into a `.ac3` laid as an audio track (M6.736).
    Ac3,
}

impl JobKind {
    /// The name of the kind in a job.
    fn name(self) -> &'static str {
        match self {
            Self::Subtitle => "subtitle",
            Self::Dts => "dts",
            Self::Ac3 => "ac3",
        }
    }

    /// The stream coding types it takes its frames out of.
    fn streams(self) -> fn(u8) -> bool {
        match self {
            Self::Subtitle => |coding| coding == 0x90,
            Self::Dts => dts_core,
            Self::Ac3 => dolby_digital_in,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SubtitleJob {
    kind: JobKind,
    timeline: TimelineId,
    pid: u16,
    /// The track's language (ISO 639-1; empty when the disc's code has none).
    language: String,
    /// The stream as a list of those left out names it (`jpn PG`).
    name: String,
    /// The `.sup` it goes into.
    file: PathBuf,
    parts: Vec<disccraft_transcode::BdSubtitlePart>,
    /// Where the track starts on the timeline, in frames (M6.901: a Dolby Digital stream the first play items lack).
    start: u32,
    /// Where a sound goes among the timeline's audio tracks (M6.1022): after so many of the tracks the import laid at
    /// once, and after those of the files of the jobs before it.
    place: usize,
    after: Vec<PathBuf>,
}

impl SubtitleJob {
    fn to_json(&self) -> Value {
        let parts: Vec<Value> = self
            .parts
            .iter()
            .map(|part| {
                object(&[
                    (
                        "file",
                        Value::from(part.file.to_string_lossy().into_owned()),
                    ),
                    ("from", Value::from(part.from)),
                    ("to", Value::from(part.to)),
                    ("at", Value::from(part.at)),
                ])
            })
            .collect();
        object(&[
            ("kind", Value::from(self.kind.name())),
            ("timeline", Value::from(self.timeline.0)),
            ("pid", Value::from(self.pid)),
            ("language", Value::from(self.language.clone())),
            ("name", Value::from(self.name.clone())),
            (
                "file",
                Value::from(self.file.to_string_lossy().into_owned()),
            ),
            ("parts", Value::from(parts)),
            ("start", Value::from(self.start)),
            ("place", Value::from(self.place)),
            (
                "after",
                Value::from(
                    self.after
                        .iter()
                        .map(|file| file.to_string_lossy().into_owned())
                        .collect::<Vec<_>>(),
                ),
            ),
        ])
    }

    fn from_json(job: &Value) -> Result<Self, String> {
        let text = |value: &Value, key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| format!("the subtitle job has no {key}"))
        };
        let number = |value: &Value, key: &str| {
            value
                .get(key)
                .and_then(Value::as_i64)
                .ok_or_else(|| format!("the subtitle job has no {key}"))
        };
        let parts = job
            .get("parts")
            .and_then(Value::as_array)
            .ok_or_else(|| "the subtitle job has no parts".to_string())?;
        if parts.len() > MAX_TIMELINE_CLIPS {
            return Err("the subtitle job has too many parts".to_string());
        }
        let parts = parts
            .iter()
            .map(|part| {
                Ok(disccraft_transcode::BdSubtitlePart {
                    file: PathBuf::from(text(part, "file")?),
                    from: number(part, "from")?,
                    to: number(part, "to")?,
                    at: number(part, "at")?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let timeline = job
            .get("timeline")
            .and_then(Value::as_u64)
            .ok_or_else(|| "the subtitle job has no timeline".to_string())?;
        let pid = u16::try_from(number(job, "pid")?)
            .map_err(|_| "the subtitle job's stream is not a PID".to_string())?;
        // A job from before M6.591 has no kind: a subtitle's.
        let kind = match job.get("kind").and_then(Value::as_str) {
            None => JobKind::Subtitle,
            Some(name) => [JobKind::Subtitle, JobKind::Dts, JobKind::Ac3]
                .into_iter()
                .find(|kind| kind.name() == name)
                .ok_or_else(|| format!("a job of an unknown kind: {name}"))?,
        };
        Ok(Self {
            kind,
            timeline: TimelineId(timeline),
            pid,
            language: text(job, "language")?,
            name: text(job, "name")?,
            file: PathBuf::from(text(job, "file")?),
            parts,
            // A job from before M6.901 has none: from the timeline's start.
            start: job
                .get("start")
                .and_then(Value::as_u64)
                .and_then(|start| u32::try_from(start).ok())
                .unwrap_or(0),
            // One from before M6.1022 has none: behind the timeline's tracks.
            place: job
                .get("place")
                .and_then(Value::as_u64)
                .and_then(|place| usize::try_from(place).ok())
                .unwrap_or(usize::MAX),
            after: job
                .get("after")
                .and_then(Value::as_array)
                .map(|files| {
                    files
                        .iter()
                        .filter_map(Value::as_str)
                        .take(MAX_AUDIO_TRACKS)
                        .map(PathBuf::from)
                        .collect()
                })
                .unwrap_or_default(),
        })
    }

    fn take(&self, go_on: &dyn Fn() -> bool) -> Result<(), String> {
        // The folder beside the project, the first time.
        if let Some(folder) = self.file.parent() {
            std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        }
        match self.kind {
            JobKind::Subtitle => {
                disccraft_transcode::extract_bd_subtitle(&self.parts, self.pid, &self.file, go_on)
                    .map(|_| ())
            }
            JobKind::Dts => {
                disccraft_transcode::extract_bd_dts(&self.parts, self.pid, &self.file, go_on)
                    .map(|_| ())
            }
            JobKind::Ac3 => {
                disccraft_transcode::extract_bd_ac3(&self.parts, self.pid, &self.file, go_on)
                    .map(|_| ())
            }
        }
        .map_err(|error| match (self.kind, error) {
            // M6.736: a TrueHD stream without Dolby Digital frames is left out for that reason.
            (JobKind::Ac3, disccraft_transcode::TranscodeError::Unsupported(_)) => {
                NO_DOLBY_DIGITAL.to_owned()
            }
            (_, error) => error.to_string(),
        })
    }
}

/// Takes the subtitle stream of `job` (one of the `subtitleJobs` that `timeline.importBluray` and `menu.importBluray`
/// give with `"subtitlesLater": true`) out of the disc into its `.sup`, for `timeline.addBluraySubtitle` to add then
/// (M6.491). Slow (the clips' indexes are made the first time), so the window runs it on a thread of its own; `go_on`
/// is asked as it goes, and stops it when it says no.
///
/// # Errors
///
/// When `job` is not such a job, a clip cannot be read, the stream holds nothing, or `go_on` stopped it.
pub fn take_bluray_subtitle(job: &Value, go_on: &dyn Fn() -> bool) -> Result<(), String> {
    SubtitleJob::from_json(job)?.take(go_on)
}

/// M6.491: the playlist's presentation graphics subtitle streams (those of the main clips, as its longest play item
/// with subtitles lists them, M6.901) as jobs to take each out of the play items' clips into a `.sup` beside the project, its display sets moved to
/// where each play item falls on the timeline, for a subtitle track in the disc's language. A DVD project's too
/// (M6.590): its build draws a PGS track as subpictures (M6.541); until then a DVD left them all out. Text subtitle
/// streams are left out. Gives the jobs and the streams left out (language and kind).
fn subtitle_jobs(
    session: &Session,
    timeline: TimelineId,
    disc: &Disc,
    outline: &Outline,
    (layout, rate): (&Layout, FrameRate),
) -> (Vec<SubtitleJob>, Vec<String>) {
    let streams: Vec<OutlineStream> = item_of_streams(outline, subtitles_of)
        .map(|item| item.subtitles.clone())
        .unwrap_or_default();
    let kind = |stream: &OutlineStream| if stream.coding == 0x92 { "text" } else { "PG" };
    let mut left_out = Vec::new();
    let folder = session.subtitle_folder();
    let stem = job_stem(session, timeline);
    let mut room = session.project.timeline(timeline).map_or(0, |found| {
        super::timeline::MAX_SUBTITLE_TRACKS.saturating_sub(found.subtitles.len())
    });
    let mut jobs: Vec<SubtitleJob> = Vec::new();
    for stream in &streams {
        let language = stream.language_code();
        let name = format!("{language} {}", kind(stream));
        let (0x90, Some(pid)) = (stream.coding, stream.pid) else {
            left_out.push(name);
            continue;
        };
        if room == 0 {
            left_out.push(name);
            continue;
        }
        room -= 1;
        let safe: String = language
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let file = job_file(
            session,
            &folder,
            &format!("{stem}.{pid:04x}.{safe}"),
            "sup",
            &jobs,
        );
        jobs.push(SubtitleJob {
            kind: JobKind::Subtitle,
            timeline,
            pid,
            language: disccraft_bdmv::iso639_1(&language)
                .unwrap_or_default()
                .to_owned(),
            name,
            file,
            parts: play_parts(disc, outline, (layout, rate), 0, |item| {
                lists(&item.subtitles, pid, JobKind::Subtitle.streams())
            }),
            start: 0,
            place: 0,
            after: Vec::new(),
        });
    }
    (jobs, left_out)
}

/// Whether `streams` has one on `pid` of a kind.
fn lists(streams: &[OutlineStream], pid: u16, kind: fn(u8) -> bool) -> bool {
    streams
        .iter()
        .any(|stream| stream.pid == Some(pid) && kind(stream.coding))
}

/// Where each play item of `outline` that `has` the stream plays, counted from the frame `from` of the timeline, as the
/// jobs take its streams out of its clip. M6.901: a play item that does not list it adds nothing (a player does not
/// show or play a stream its clip has and the play item does not name).
fn play_parts(
    disc: &Disc,
    outline: &Outline,
    (layout, rate): (&Layout, FrameRate),
    from: u32,
    has: impl Fn(&OutlineItem) -> bool,
) -> Vec<disccraft_transcode::BdSubtitlePart> {
    outline
        .items
        .iter()
        .zip(&layout.starts)
        .filter(|(item, _)| has(item))
        .map(|(item, start)| disccraft_transcode::BdSubtitlePart {
            file: clip_file(&disc.bdmv, &item.clip),
            from: i64::from(item.in_time) * 2,
            to: i64::from(item.out_time) * 2,
            at: rate.tick_of(i64::from(start.saturating_sub(from))).0 / TICKS_PER_90K,
        })
        .collect()
}

/// Where the sound `kind` takes out on `pid` plays (M6.901): the first play item that lists it, and the clip it cannot
/// be without: the frames taken out play one after another, so all the play items from there to the last that has the
/// stream must have it (else what follows would play too early), and a DTS track, which cannot start later on a disc,
/// must start with the first.
fn sound_span(outline: &Outline, pid: u16, kind: JobKind) -> Result<usize, Option<String>> {
    let has: Vec<bool> = outline
        .items
        .iter()
        .map(|item| lists(&item.audio, pid, kind.streams()))
        .collect();
    let first = has.iter().position(|has| *has).ok_or(None)?;
    let last = has.iter().rposition(|has| *has).ok_or(None)?;
    let from = if kind == JobKind::Ac3 { first } else { 0 };
    match (from..=last).find(|index| has.get(*index) == Some(&false)) {
        Some(lacking) => Err(outline.items.get(lacking).map(|item| item.clip.clone())),
        None => Ok(first),
    }
}

/// The start of the names of the files a timeline's jobs write: its name in letters, digits and `-`.
fn job_stem(session: &Session, timeline: TimelineId) -> String {
    file_stem(
        session
            .project
            .timeline(timeline)
            .map_or("", |found| found.name.as_str()),
    )
}

/// `name` in letters, digits and `-`, for a file's name.
pub(crate) fn file_stem(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect()
}

/// A file in `folder` named `base` and `extension` that no other file and no other job has (a project's earlier
/// import, also one whose files are not taken out yet, M6.1018).
pub(crate) fn job_file(
    session: &Session,
    folder: &Path,
    base: &str,
    extension: &str,
    jobs: &[SubtitleJob],
) -> PathBuf {
    (1..100u32)
        .map(|n| {
            folder.join(if n == 1 {
                format!("{base}.{extension}")
            } else {
                format!("{base}-{n}.{extension}")
            })
        })
        .find(|file| !session.has_file(file) && jobs.iter().all(|job| job.file != *file))
        .unwrap_or_else(|| folder.join(format!("{base}.{extension}")))
}

/// M6.591: the playlist's DTS streams (`streams`, as its longest play item lists them) as jobs to take each one's core
/// frames out of the play items' clips into a `.dts` beside the project (in the subtitles' folder), for an audio track
/// in the disc's language; M6.736: and its Dolby TrueHD streams, each one's Dolby Digital frames into a `.ac3`. Those
/// the timeline has no room for are left out. Each stream comes with how many of the timeline's tracks the disc lists
/// before it (M6.1022). Gives the jobs and the streams left out.
fn sound_jobs(
    session: &Session,
    timeline: TimelineId,
    (disc, outline): (&Disc, &Outline),
    (layout, rate): (&Layout, FrameRate),
    streams: &[(usize, OutlineStream)],
) -> (Vec<SubtitleJob>, Vec<String>) {
    let mut jobs: Vec<SubtitleJob> = Vec::new();
    let mut left_out = Vec::new();
    if streams.is_empty() {
        return (jobs, left_out);
    }
    let folder = session.subtitle_folder();
    let stem = job_stem(session, timeline);
    let mut room = session.project.timeline(timeline).map_or(0, |found| {
        MAX_AUDIO_TRACKS.saturating_sub(found.audio.len())
    });
    for (place, stream) in streams {
        let language = stream.language_code();
        let name = stream_name(stream);
        let Some(pid) = stream.pid else {
            left_out.push(name);
            continue;
        };
        if room == 0 {
            left_out.push(name);
            continue;
        }
        let kind = if dolby_digital_in(stream.coding) {
            JobKind::Ac3
        } else {
            JobKind::Dts
        };
        let start = match sound_span(outline, pid, kind) {
            Ok(first) => layout.starts.get(first).copied().unwrap_or(0),
            Err(clip) => {
                left_out.push(clip.map_or_else(|| name.clone(), |clip| not_in_clip(&name, &clip)));
                continue;
            }
        };
        room -= 1;
        let safe: String = language
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let file = job_file(
            session,
            &folder,
            &format!("{stem}.{pid:04x}.{safe}"),
            kind.name(),
            &jobs,
        );
        jobs.push(SubtitleJob {
            kind,
            timeline,
            pid,
            language: disccraft_bdmv::iso639_1(&language)
                .unwrap_or_default()
                .to_owned(),
            name,
            file,
            parts: play_parts(disc, outline, (layout, rate), start, |item| {
                lists(&item.audio, pid, kind.streams())
            }),
            start,
            place: *place,
            after: jobs.iter().map(|job| job.file.clone()).collect(),
        });
    }
    (jobs, left_out)
}

/// Lays the `.sup` that `job` took out as a subtitle track of its timeline: the asset made of it and the track.
fn add_taken(session: &mut Session, job: &SubtitleJob) -> Result<(AssetId, usize), String> {
    let missing = || format!("timeline {} does not exist", job.timeline.0);
    let found = session.project.timeline(job.timeline).ok_or_else(missing)?;
    // M6.591: a DTS stream's `.dts` (M6.736: a TrueHD stream's `.ac3`), as an audio track from the timeline's start.
    // M6.1022: in the disc's order, its first sound first (a player plays the first; behind the others, a film whose
    // main sound is DTS played its commentary).
    if job.kind != JobKind::Subtitle {
        if found.audio.len() >= MAX_AUDIO_TRACKS {
            return Err("the timeline has as many audio tracks as a disc takes".to_string());
        }
        // M6.1016: where they are now, when the project was saved since.
        let after: Vec<PathBuf> = job
            .after
            .iter()
            .map(|file| session.place_of(file))
            .collect();
        let before = found
            .audio
            .iter()
            .filter_map(|track| session.project.assets.get(&track.asset))
            .filter(|asset| {
                after
                    .iter()
                    .any(|file| same_file(Path::new(&asset.path), file))
            })
            .count();
        let place = job.place.saturating_add(before).min(found.audio.len());
        let asset = session
            .project
            .add_asset(&job.file)
            .map_err(|error| error.to_string())?;
        session.made_file(&job.file);
        let found = session
            .project
            .timeline_mut(job.timeline)
            .ok_or_else(missing)?;
        found.audio.insert(
            place.min(found.audio.len()),
            AudioTrack {
                language: job.language.clone(),
                start: job.start,
                ..AudioTrack::of(asset)
            },
        );
        bluray_streams::laid(session, job.timeline, Kind::Sound, (&job.file, place));
        return Ok((asset, place));
    }
    if found.subtitles.len() >= super::timeline::MAX_SUBTITLE_TRACKS {
        return Err("the timeline has as many subtitle tracks as a disc takes".to_string());
    }
    let asset = session
        .project
        .add_asset(&job.file)
        .map_err(|error| error.to_string())?;
    session.made_file(&job.file);
    let found = session
        .project
        .timeline_mut(job.timeline)
        .ok_or_else(missing)?;
    found.subtitles.push(disccraft_project::SubtitleTrack {
        stream: 0,
        asset,
        language: job.language.clone(),
        group: 0,
        spans: Vec::new(),
    });
    let place = found.subtitles.len().saturating_sub(1);
    bluray_streams::laid(session, job.timeline, Kind::Subtitles, (&job.file, place));
    Ok((asset, place))
}

/// What taking an import's jobs out gave: the subtitle tracks and the (DTS, Dolby Digital) audio tracks laid, and the
/// streams of each that could not be.
#[derive(Default)]
pub(crate) struct Taken {
    pub(crate) subtitles: usize,
    pub(crate) subtitles_failed: Vec<String>,
    pub(crate) audio: usize,
    pub(crate) audio_failed: Vec<String>,
}

/// Takes `jobs` out now, each laid as a subtitle track (or an audio track, M6.591).
fn take_now(session: &mut Session, jobs: &[SubtitleJob]) -> Taken {
    let mut taken = Taken::default();
    for job in jobs {
        let laid = job.take(&|| true).and_then(|()| add_taken(session, job));
        match (job.kind, laid) {
            (JobKind::Subtitle, Ok(_)) => taken.subtitles += 1,
            (JobKind::Subtitle, Err(_)) => taken.subtitles_failed.push(job.name.clone()),
            (_, Ok(_)) => taken.audio += 1,
            // M6.736: a TrueHD stream without Dolby Digital, named with that reason.
            (_, Err(reason)) if reason == NO_DOLBY_DIGITAL => taken
                .audio_failed
                .push(format!("{} ({NO_DOLBY_DIGITAL})", job.name)),
            (_, Err(_)) => taken.audio_failed.push(job.name.clone()),
        }
    }
    taken
}

/// The jobs of an import, as a command answers them: taken out now (subtitle tracks and, M6.591, DTS audio tracks
/// added; M6.736: Dolby Digital ones of TrueHD), or, with `"subtitlesLater": true`, as `subtitleJobs` for the caller
/// to take out. Gives (subtitle tracks, subtitles left out, jobs, what was taken now: its audio tracks and the audio
/// streams that could not be).
pub(crate) fn answer_subtitles(
    session: &mut Session,
    later: bool,
    jobs: &[SubtitleJob],
    mut left_out: Vec<String>,
) -> (Value, Value, Value, Taken) {
    if later {
        let jobs: Vec<Value> = jobs.iter().map(SubtitleJob::to_json).collect();
        return (
            Value::from(0),
            Value::from(left_out),
            Value::from(jobs),
            Taken::default(),
        );
    }
    let mut taken = take_now(session, jobs);
    left_out.append(&mut taken.subtitles_failed);
    (
        Value::from(taken.subtitles),
        Value::from(left_out),
        Value::from(Vec::<Value>::new()),
        taken,
    )
}

/// `timeline.addBluraySubtitle`: lays the `.sup` of a subtitle job, once taken out, as a subtitle track (M6.591: the
/// `.dts` of a DTS job as an audio track; M6.736: the `.ac3` of a Dolby TrueHD stream's job too).
fn run_add_subtitle(session: &mut Session, params: &Value) -> CommandResult {
    let job = SubtitleJob::from_json(
        params
            .get("job")
            .ok_or_else(|| "job is missing".to_string())?,
    )?;
    let (asset, track) = add_taken(session, &job)?;
    let kind = match job.kind {
        JobKind::Subtitle => "subtitle",
        JobKind::Dts | JobKind::Ac3 => "audio",
    };
    Ok(object(&[
        ("asset", Value::from(asset.0)),
        ("track", Value::from(track)),
        ("kind", Value::from(kind)),
    ]))
}

/// `timeline.importBluray`: a timeline of playlist `playlist` (the longest when not given) of the disc at `path`; a
/// timeline the project has of the same clips is given instead of a new one (`"existing": true`).
fn run_import(session: &mut Session, params: &Value) -> CommandResult {
    let path = req_str(params, "path")?;
    let wanted = opt_u64(params, "playlist")?;
    let name = opt_str(params, "name")?;
    let disc = open_disc(&path)?;
    let number = match wanted {
        Some(wanted) => u32::try_from(wanted).map_err(|_| format!("no playlist {wanted}"))?,
        None => {
            main_playlist(&disc).ok_or_else(|| "the disc has no readable playlist".to_string())?
        }
    };
    let later = opt_bool(params, "subtitlesLater")?.unwrap_or(false);
    let imported = import_playlist(session, &disc, number, name)?;
    let (subtitle_tracks, subtitles_left_out, subtitle_jobs, taken) = answer_subtitles(
        session,
        later,
        &imported.subtitle_jobs,
        imported.subtitles_left_out,
    );
    let mut audio_left_out = imported.left_out;
    audio_left_out.extend(taken.audio_failed);
    Ok(object(&[
        ("timeline", Value::from(imported.timeline.0)),
        ("playlist", Value::from(number)),
        ("clips", Value::from(imported.clips)),
        ("chapters", Value::from(imported.chapters)),
        ("audioTracks", Value::from(imported.tracks + taken.audio)),
        ("audioLeftOut", Value::from(audio_left_out)),
        ("subtitleTracks", subtitle_tracks),
        ("subtitlesLeftOut", subtitles_left_out),
        ("subtitleJobs", subtitle_jobs),
        ("assets", Value::from(imported.assets)),
        ("existing", Value::from(imported.existing)),
    ]))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

    use std::path::Path;

    use disccraft_bdmv::mpls::{PlayItem, PlayList, StnTable, write_mpls};
    use disccraft_bdmv::{Stream, StreamCoding};
    use serde_json::json;

    use crate::Session;

    /// A Blu-ray folder at `dir` with one playlist of a minute of one clip (an empty clip file: only the playlist is
    /// read), its video stream's coding type set to `coding`.
    fn disc_of_video(dir: &Path, coding: u8) {
        let bdmv = dir.join("BDMV");
        std::fs::create_dir_all(bdmv.join("PLAYLIST")).unwrap();
        std::fs::create_dir_all(bdmv.join("STREAM")).unwrap();
        std::fs::write(bdmv.join("STREAM").join("00001.m2ts"), b"").unwrap();
        let playlist = PlayList {
            items: vec![PlayItem {
                clip: *b"00001",
                in_time: 0,
                out_time: 45_000 * 60,
                streams: StnTable {
                    video: vec![Stream {
                        pid: 0x1011,
                        coding: StreamCoding::H264Video {
                            video_format: 6,
                            frame_rate: 1,
                            aspect: 3,
                        },
                    }],
                    ..StnTable::default()
                },
                ..PlayItem::default()
            }],
            ..PlayList::default()
        };
        let mut bytes = write_mpls(&playlist).unwrap();
        // The video stream's entry (the main clip's PID 0x1011) and its attributes: their length, then the coding type.
        let entry = [0x09, 0x01, 0x10, 0x11, 0, 0, 0, 0, 0, 0, 0x05, 0x1B];
        let at = bytes
            .windows(entry.len())
            .position(|window| window == entry)
            .unwrap();
        bytes[at + entry.len() - 1] = coding;
        std::fs::write(bdmv.join("PLAYLIST").join("00001.mpls"), bytes).unwrap();
    }

    /// M6.721 (GitHub PR #46): a playlist of HEVC video (an Ultra HD Blu-ray's) is listed as one, and importing it
    /// says why it is not imported; the same playlist of H.264 video is not.
    #[test]
    fn an_ultra_hd_playlist_is_refused_for_its_hevc_video() {
        let dir = disccraft_test_support::TempDir::new("bluray-hevc").unwrap();
        disc_of_video(&dir.join("uhd"), 0x24);
        disc_of_video(&dir.join("hd"), 0x1B);
        let mut session = Session::new();
        let path = |name: &str| json!({ "path": dir.join(name).to_string_lossy() });

        let listed = session.execute("bluray.playlists", &path("uhd")).unwrap();
        assert_eq!(listed["playlists"][0]["hevc"], true, "{listed}");
        assert_eq!(listed["playlists"][0]["seconds"], 60.0, "{listed}");
        let error = session
            .execute("timeline.importBluray", &path("uhd"))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("HEVC") && error.contains("Ultra HD"),
            "{error}"
        );
        assert!(session.project.timelines.is_empty());

        let listed = session.execute("bluray.playlists", &path("hd")).unwrap();
        assert_eq!(listed["playlists"][0]["hevc"], false, "{listed}");
        let error = session
            .execute("timeline.importBluray", &path("hd"))
            .map_or_else(|error| error.to_string(), |_| String::new());
        assert!(!error.contains("HEVC"), "{error}");
    }
}
