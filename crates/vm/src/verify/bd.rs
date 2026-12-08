//! The HDMV half of the structural check (M6.710): `BDMV`, as `docs/formats/bdmv.md` lays it out.
//!
//! `index.bdmv`, `MovieObject.bdmv`, each playlist and clip information file: there, its blocks inside the file,
//! parsed, and the same as its copy under `BACKUP`. The index's First Playback, Top Menu and titles to movie
//! objects there; each command's immediate targets (lines, movie objects, titles, playlists, marks); each play item
//! to its clip information and stream file, its IN and OUT inside the clip's presentation; each mark to a play item
//! and inside that item's IN and OUT; each clip's stream file as long as its source packets; each playlist's
//! interactive graphics (the menu the preview shows): its pages' default buttons, each button's neighbours,
//! pictures and commands.

use std::collections::{BTreeMap, BTreeSet};

use disccraft_bdmv::BdmvError;
use disccraft_bdmv::clpi::read_clpi;
use disccraft_bdmv::index::{IndexTable, read_index};
use disccraft_bdmv::mobj::{MovieObject, NavCommand, read_movie_objects};
use disccraft_bdmv::outline::{Outline, clip_presentation, read_outline};

use super::{Out, blocks_past_end};
use crate::bd::{BdMenu, clip_menu};
use crate::files::DiscFiles;

/// The largest navigation file read (index, movie objects, a playlist, clip information).
const NAV_LIMIT: u64 = 16 * 1024 * 1024;
/// A source packet of a stream file.
const SOURCE_PACKET: u64 = 192;
/// An aligned unit: 32 source packets.
const ALIGNED_UNIT: u64 = 6144;
/// No object, no button.
const NONE_ID: u16 = 0xFFFF;
/// Set_ButtonPage's flag that a button or page is given.
const GIVEN: u32 = 0x8000_0000;
/// The most playlists and clips read.
const MOST_FILES: usize = 4000;

const INDEX_BLOCKS: &[(&str, usize)] = &[("Indexes", 8), ("ExtensionData", 12)];
const OBJECT_BLOCKS: &[(&str, usize)] = &[("ExtensionData", 8)];
const PLAYLIST_BLOCKS: &[(&str, usize)] =
    &[("PlayList", 8), ("PlayListMark", 12), ("ExtensionData", 16)];
const CLIP_BLOCKS: &[(&str, usize)] = &[
    ("SequenceInfo", 8),
    ("ProgramInfo", 12),
    ("CPI", 16),
    ("ClipMark", 20),
    ("ExtensionData", 24),
];

/// The name of `name` in the report.
fn shown(name: &str) -> String {
    format!("BDMV/{name}")
}

/// One playlist as read.
struct Playlist {
    /// Its file (`PLAYLIST/00001.mpls`).
    name: String,
    outline: Outline,
}

/// A clip's presentation (45 kHz) as its clip information gives it.
type Presentation = Option<(u32, u32)>;

pub(super) fn check(files: &DiscFiles, out: &mut Out) {
    let index = load(
        files,
        out,
        "index.bdmv",
        INDEX_BLOCKS,
        read_index,
        "the disc's index table",
    );
    let objects = load(
        files,
        out,
        "MovieObject.bdmv",
        OBJECT_BLOCKS,
        read_movie_objects,
        "the disc's movie objects",
    );
    let playlists = load_playlists(files, out);
    let clips = check_clips(files, out, &playlists);
    for playlist in playlists.values() {
        check_playlist(out, playlist, &clips);
    }
    if let (Some(index), Some(objects)) = (&index, &objects) {
        check_index(out, index, objects.len());
    }
    let titles = index.as_ref().map(|index| index.titles.len());
    let objects_count = objects.as_ref().map(Vec::len);
    let targets = Targets {
        titles,
        objects: objects_count,
        playlists: &playlists,
        playlist_files: playlist_numbers(files),
    };
    if let Some(objects) = &objects {
        check_objects(out, objects, &targets);
    }
    check_menus(files, out, &playlists, &targets);
}

/// The file `name` when it is there and can be read; an unreadable one is reported.
fn read_present(files: &DiscFiles, out: &mut Out, name: &str) -> Option<Vec<u8>> {
    if !files.has(name) {
        return None;
    }
    match files.read(name, NAV_LIMIT) {
        Ok(data) => Some(data),
        Err(error) => {
            out.error(
                "unreadable",
                &shown(name),
                "",
                format!("cannot be read: {error}"),
            );
            None
        }
    }
}

/// Reads the navigation file `name` and its copy under `BACKUP`: each there, its blocks inside it, the two the
/// same, parsed by `parse`; the model from the file, else from its copy.
fn load<T>(
    files: &DiscFiles,
    out: &mut Out,
    name: &str,
    blocks: &[(&str, usize)],
    parse: fn(&[u8]) -> Result<T, BdmvError>,
    role: &str,
) -> Option<T> {
    let backup = format!("BACKUP/{name}");
    let main = read_present(files, out, name);
    let copy = read_present(files, out, &backup);
    let backup_role = format!("the copy of {name}");
    for (file, data, role) in [(name, &main, role), (backup.as_str(), &copy, &backup_role)] {
        match data {
            None if !files.has(file) => {
                out.error("missing-file", &shown(file), "", format!("missing: {role}"));
            }
            None => {}
            Some(data) => {
                for problem in blocks_past_end(data, blocks) {
                    out.error("truncated", &shown(file), "", problem);
                }
            }
        }
    }
    if let (Some(main), Some(copy)) = (&main, &copy)
        && main != copy
    {
        let at = main.iter().zip(copy).position(|(a, b)| a != b).map_or_else(
            || format!("{} bytes against {}", copy.len(), main.len()),
            |at| format!("first at byte {at}"),
        );
        out.error(
            "backup",
            &shown(&backup),
            "",
            format!("differs from {name}: {at}"),
        );
    }
    let mut parsed = |data: &[u8], file: &str| match parse(data) {
        Ok(model) => Some(model),
        Err(error) => {
            out.error(
                "parse",
                &shown(file),
                "",
                format!("cannot be read: {error}"),
            );
            None
        }
    };
    if let Some(model) = main.as_deref().and_then(|data| parsed(data, name)) {
        return Some(model);
    }
    // A player reads the copy when the file cannot be read; so do the checks after this.
    let model = match (&main, &copy) {
        (Some(main), Some(copy)) if main == copy => None,
        (_, Some(copy)) => parsed(copy, &backup),
        (_, None) => None,
    }?;
    out.warning(
        "backup",
        &shown(&backup),
        "",
        format!("the checks below read it in place of {name}"),
    );
    Some(model)
}

/// The number of a playlist or clip file name `nnnnn.<extension>`.
fn numbered(name: &str, extension: &str) -> Option<u32> {
    let (stem, ext) = name.rsplit_once('.')?;
    (ext.eq_ignore_ascii_case(extension)
        && stem.len() == 5
        && stem.bytes().all(|b| b.is_ascii_digit()))
    .then(|| stem.parse().ok())
    .flatten()
}

/// The numbers of the playlist files there (or of their copies).
fn playlist_numbers(files: &DiscFiles) -> BTreeSet<u32> {
    files
        .names("PLAYLIST")
        .iter()
        .chain(files.names("BACKUP/PLAYLIST").iter())
        .filter_map(|name| numbered(name, "mpls"))
        .take(MOST_FILES)
        .collect()
}

fn load_playlists(files: &DiscFiles, out: &mut Out) -> BTreeMap<u32, Playlist> {
    let mut playlists = BTreeMap::new();
    for number in playlist_numbers(files) {
        let name = format!("PLAYLIST/{number:05}.mpls");
        if let Some(outline) = load(
            files,
            out,
            &name,
            PLAYLIST_BLOCKS,
            read_outline,
            "a playlist",
        ) {
            let _ = playlists.insert(number, Playlist { name, outline });
        }
    }
    out.count("playlists", playlists.len());
    playlists
}

/// Each clip a playlist names, and each clip information file there: its file and copy, its stream file as long
/// as its source packets, its entry points inside them. Returns each clip's presentation.
fn check_clips(
    files: &DiscFiles,
    out: &mut Out,
    playlists: &BTreeMap<u32, Playlist>,
) -> BTreeMap<String, Presentation> {
    // Each clip and the first place that names it.
    let mut named: BTreeMap<String, String> = BTreeMap::new();
    for playlist in playlists.values() {
        for (index, item) in playlist.outline.items.iter().enumerate() {
            let _ = named.entry(item.clip.clone()).or_insert_with(|| {
                format!("{} play item {}", playlist.name, index.saturating_add(1))
            });
        }
        for (index, sub_path) in playlist.outline.sub_paths.iter().enumerate() {
            if !sub_path.clip.is_empty() {
                let _ = named.entry(sub_path.clip.clone()).or_insert_with(|| {
                    format!("{} sub-path {}", playlist.name, index.saturating_add(1))
                });
            }
        }
    }
    for name in files
        .names("CLIPINF")
        .iter()
        .chain(files.names("BACKUP/CLIPINF").iter())
        .filter_map(|name| numbered(name, "clpi"))
        .take(MOST_FILES)
    {
        let _ = named
            .entry(format!("{name:05}"))
            .or_insert_with(|| "no playlist".to_string());
    }
    out.count("clips", named.len());
    named
        .into_iter()
        .map(|(clip, by)| {
            let presentation = check_clip(files, out, &clip, &by);
            (clip, presentation)
        })
        .collect()
}

fn check_clip(files: &DiscFiles, out: &mut Out, clip: &str, by: &str) -> Presentation {
    let info = format!("CLIPINF/{clip}.clpi");
    let stream = format!("STREAM/{clip}.m2ts");
    let size = files.size(&stream);
    match size {
        None => out.error(
            "missing-file",
            &shown(&stream),
            "",
            format!("missing: the stream of clip {clip} ({by})"),
        ),
        Some(size) if size % SOURCE_PACKET != 0 => out.error(
            "size",
            &shown(&stream),
            "",
            format!("{size} bytes: not whole source packets of 192 bytes"),
        ),
        Some(size) if size % ALIGNED_UNIT != 0 => out.warning(
            "size",
            &shown(&stream),
            "",
            format!("{size} bytes: not whole aligned units of 6144 bytes"),
        ),
        Some(_) => {}
    }
    let role = format!("the clip information of clip {clip} ({by})");
    let parsed = load(files, out, &info, CLIP_BLOCKS, read_clip, &role)?;
    let (start, end) = (parsed.presentation_start, parsed.presentation_end);
    if start > end {
        out.error(
            "range",
            &shown(&info),
            "SequenceInfo",
            format!("its presentation starts at {start} after it ends at {end} (45 kHz)"),
        );
    }
    if let Some(packets) = parsed.source_packets {
        check_packets(out, &info, &parsed.entry_packets, packets, size);
    }
    Some((start, end))
}

/// What the checks use of a clip information file.
struct Clip {
    presentation_start: u32,
    presentation_end: u32,
    /// Its source packets, when the file is one DiscCraft's reader reads whole.
    source_packets: Option<u32>,
    /// Its entry points' source packet numbers.
    entry_packets: Vec<u32>,
}

/// A clip information file: whole by DiscCraft's reader; else (another tool's, with more sequences than DiscCraft
/// writes) its presentation only.
fn read_clip(data: &[u8]) -> Result<Clip, BdmvError> {
    match read_clpi(data) {
        Ok(info) => Ok(Clip {
            presentation_start: info.presentation_start,
            presentation_end: info.presentation_end,
            source_packets: Some(info.source_packets),
            entry_packets: info.ep_map.iter().map(|entry| entry.spn).collect(),
        }),
        Err(whole) => {
            let (presentation_start, presentation_end) =
                clip_presentation(data).map_err(|error| BdmvError(format!("{whole}; {error}")))?;
            Ok(Clip {
                presentation_start,
                presentation_end,
                source_packets: None,
                entry_packets: Vec::new(),
            })
        }
    }
}

/// The stream file as long as the clip's source packets, its entry points inside them.
fn check_packets(out: &mut Out, info: &str, entries: &[u32], packets: u32, size: Option<u64>) {
    let wanted = u64::from(packets).saturating_mul(SOURCE_PACKET);
    if let Some(size) = size
        && size < wanted
    {
        out.error(
            "size",
            &shown(info),
            "ClipInfo",
            format!("{packets} source packets ({wanted} bytes); the stream file has {size} bytes"),
        );
    }
    if let Some((index, spn)) = entries.iter().enumerate().find(|(_, spn)| **spn >= packets) {
        out.error(
            "range",
            &shown(info),
            &format!("EP map entry {}", index.saturating_add(1)),
            format!("source packet {spn}, past the clip's {packets}"),
        );
    }
}

/// A playlist's play items inside their clips' presentations, its marks inside their play items.
fn check_playlist(out: &mut Out, playlist: &Playlist, clips: &BTreeMap<String, Presentation>) {
    let file = shown(&playlist.name);
    let items = &playlist.outline.items;
    out.count("play items", items.len());
    out.count("marks", playlist.outline.marks.len());
    for (index, item) in items.iter().enumerate() {
        let object = format!("play item {}", index.saturating_add(1));
        let (from, to) = (item.in_time, item.out_time);
        if from >= to {
            out.error(
                "range",
                &file,
                &object,
                format!("IN {from} is not before OUT {to} (45 kHz)"),
            );
        }
        if let Some(Some((start, end))) = clips.get(&item.clip)
            && (from < *start || to > *end)
        {
            out.error(
                "range",
                &file,
                &object,
                format!(
                    "IN {from} to OUT {to} (45 kHz), outside clip {}'s presentation, {start} to {end}",
                    item.clip
                ),
            );
        }
    }
    for (index, mark) in playlist.outline.marks.iter().enumerate() {
        let object = format!("mark {}", index.saturating_add(1));
        let at = mark.time;
        let Some(item) = items.get(usize::from(mark.play_item)) else {
            out.error(
                "reference",
                &file,
                &object,
                format!(
                    "play item {} (id {}); the playlist has {}",
                    u32::from(mark.play_item).saturating_add(1),
                    mark.play_item,
                    items.len()
                ),
            );
            continue;
        };
        if at < item.in_time || at > item.out_time {
            out.error(
                "range",
                &file,
                &object,
                format!(
                    "at {at} (45 kHz), outside play item {}'s IN {} to OUT {}",
                    u32::from(mark.play_item).saturating_add(1),
                    item.in_time,
                    item.out_time
                ),
            );
        }
    }
}

/// First Playback, Top Menu and each title to a movie object there.
fn check_index(out: &mut Out, index: &IndexTable, objects: usize) {
    let file = shown("index.bdmv");
    out.count("titles", index.titles.len());
    let entries = [
        ("First Playback".to_string(), index.first_playback),
        ("Top Menu".to_string(), index.top_menu),
    ]
    .into_iter()
    .chain(index.titles.iter().enumerate().map(|(number, title)| {
        (
            format!("title {}", number.saturating_add(1)),
            title.movie_object,
        )
    }));
    for (object, movie_object) in entries {
        if usize::from(movie_object) >= objects {
            out.error(
                "reference",
                &file,
                &object,
                format!(
                    "movie object {movie_object}; MovieObject.bdmv has {objects} (0 to {})",
                    objects.saturating_sub(1)
                ),
            );
        }
    }
}

/// What commands may name.
struct Targets<'a> {
    /// The index's titles, when it was read.
    titles: Option<usize>,
    /// The movie objects, when they were read.
    objects: Option<usize>,
    /// The playlists read.
    playlists: &'a BTreeMap<u32, Playlist>,
    /// The playlist files there (read or not).
    playlist_files: BTreeSet<u32>,
}

/// A target an HDMV command names with an immediate number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    /// GoTo: a command of the same list.
    Line(u32),
    /// JumpObject: a movie object.
    Object(u32),
    /// JumpTitle / CallTitle: a title (0 the Top Menu, 0xFFFF First Playback).
    Title(u32),
    /// PlayPL: a playlist.
    Playlist(u32),
    /// PlayPL at a mark: the playlist and the mark (from 0).
    Mark(u32, u32),
    /// Set_ButtonPage: the page and the button.
    ButtonPage(Option<u32>, Option<u32>),
}

/// The immediate targets of an HDMV navigation command (the commands of `docs/formats/bdmv.md` and
/// `disccraft_bdmv::mobj`; a register operand names none this can check).
fn targets(command: &NavCommand) -> Vec<Target> {
    let op = command.opcode();
    let (dst, src) = (command.dst(), command.src());
    let group = (op >> 27) & 0b11;
    let subgroup = (op >> 24) & 0b111;
    let (immediate_dst, immediate_src) = (op & (1 << 23) != 0, op & (1 << 22) != 0);
    let branch = (op >> 16) & 0xF;
    let found = match (group, subgroup) {
        (0, 0) if branch == 1 && immediate_dst => Some(Target::Line(dst)),
        (0, 1) if immediate_dst => match branch {
            0 => Some(Target::Object(dst)),
            1 | 3 => Some(Target::Title(dst)),
            _ => None,
        },
        (0, 2) if immediate_dst => match branch {
            0 => Some(Target::Playlist(dst)),
            2 if immediate_src => Some(Target::Mark(dst, src)),
            2 => Some(Target::Playlist(dst)),
            _ => None,
        },
        (2, 1) if op & 0x1F == 3 => {
            let given = |value: u32, immediate: bool| {
                (immediate && value & GIVEN != 0).then_some(value & 0xFFFF)
            };
            Some(Target::ButtonPage(
                given(src, immediate_src),
                given(dst, immediate_dst),
            ))
        }
        _ => None,
    };
    found.into_iter().collect()
}

/// The page a command list runs on, for Set_ButtonPage: the menu's pages and the page.
type OnPage<'a> = Option<(&'a BdMenu, u8)>;

/// What is wrong with `command`'s targets; `lines`, the length of its list, `page` the menu page of a button's.
fn command_problems(
    command: &NavCommand,
    targets_of: &Targets<'_>,
    lines: usize,
    page: OnPage<'_>,
) -> Vec<String> {
    targets(command)
        .into_iter()
        .filter_map(|target| target_problem(target, targets_of, lines, page))
        .collect()
}

fn target_problem(
    target: Target,
    on: &Targets<'_>,
    lines: usize,
    page: OnPage<'_>,
) -> Option<String> {
    let count = |value: u32| usize::try_from(value).unwrap_or(usize::MAX);
    match target {
        Target::Line(line) => {
            (count(line) > lines).then(|| format!("GoTo {line}: the list has {lines} commands"))
        }
        Target::Object(object) => on
            .objects
            .filter(|objects| count(object) >= *objects)
            .map(|objects| format!("JumpObject {object}: MovieObject.bdmv has {objects}")),
        Target::Title(title) => on
            .titles
            .filter(|titles| title != 0 && title != 0xFFFF && count(title) > *titles)
            .map(|titles| format!("a jump to title {title}: the index has {titles}")),
        Target::Playlist(playlist) => (!on.playlist_files.contains(&playlist))
            .then(|| format!("PlayPL {playlist}: PLAYLIST/{playlist:05}.mpls is not there")),
        Target::Mark(playlist, mark) => {
            if !on.playlist_files.contains(&playlist) {
                return Some(format!(
                    "PlayPL {playlist} at mark {mark}: PLAYLIST/{playlist:05}.mpls is not there"
                ));
            }
            let marks = on.playlists.get(&playlist)?.outline.marks.len();
            (count(mark) >= marks).then(|| {
                format!("PlayPL {playlist} at mark {mark}: the playlist has {marks} marks")
            })
        }
        Target::ButtonPage(to_page, button) => {
            let (menu, current) = page?;
            button_page_problem(menu, current, to_page, button)
        }
    }
}

/// Set_ButtonPage in a menu: the page there, the button on it.
fn button_page_problem(
    menu: &BdMenu,
    current: u8,
    to_page: Option<u32>,
    button: Option<u32>,
) -> Option<String> {
    let page_id = match to_page {
        Some(page) => {
            let found = menu.pages.iter().any(|shown| u32::from(shown.id) == page);
            if !found {
                return Some(format!(
                    "Set_ButtonPage to page {page}: the menu has {} pages",
                    menu.pages.len()
                ));
            }
            page
        }
        None => u32::from(current),
    };
    let button = button?;
    let page = menu
        .pages
        .iter()
        .find(|shown| u32::from(shown.id) == page_id)?;
    (!page
        .buttons
        .iter()
        .any(|found| u32::from(found.id) == button))
    .then(|| format!("Set_ButtonPage to button {button}: page {page_id} has no such button"))
}

fn check_objects(out: &mut Out, objects: &[MovieObject], on: &Targets<'_>) {
    let file = shown("MovieObject.bdmv");
    out.count("movie objects", objects.len());
    for (number, object) in objects.iter().enumerate() {
        out.count("commands", object.commands.len());
        for (line, command) in object.commands.iter().enumerate() {
            for problem in command_problems(command, on, object.commands.len(), None) {
                out.error(
                    "reference",
                    &file,
                    &format!("movie object {number}, command {line}"),
                    problem,
                );
            }
        }
    }
}

/// Each playlist's interactive graphics (its first play item's clip's, or a sub-path's clip of its own), each clip
/// read once.
fn check_menus(
    files: &DiscFiles,
    out: &mut Out,
    playlists: &BTreeMap<u32, Playlist>,
    on: &Targets<'_>,
) {
    let mut seen = BTreeSet::new();
    for playlist in playlists.values() {
        let sources = playlist
            .outline
            .sub_paths
            .iter()
            .filter(|sub_path| sub_path.kind == 3 && !sub_path.clip.is_empty())
            .map(|sub_path| sub_path.clip.clone())
            .chain(playlist.outline.items.first().map(|item| item.clip.clone()));
        for clip in sources {
            let stream = format!("STREAM/{clip}.m2ts");
            if !files.has(&stream) {
                continue;
            }
            if !seen.insert(clip.clone()) {
                break;
            }
            match clip_menu(files, &stream) {
                Ok(Some(menu)) => {
                    check_menu(out, &shown(&stream), &menu, on);
                    break;
                }
                Ok(None) => {}
                Err(error) => {
                    out.error(
                        "parse",
                        &shown(&stream),
                        "interactive graphics",
                        format!("cannot be read: {error}"),
                    );
                    break;
                }
            }
        }
    }
}

fn check_menu(out: &mut Out, file: &str, menu: &BdMenu, on: &Targets<'_>) {
    out.count("menus", 1);
    let objects: BTreeSet<u16> = menu.objects.iter().map(|object| object.id).collect();
    for page in &menu.pages {
        let ids: BTreeSet<u16> = page.buttons.iter().map(|button| button.id).collect();
        let page_object = format!("page {}", page.id);
        if page.default_selected != NONE_ID && !ids.contains(&page.default_selected) {
            out.error(
                "reference",
                file,
                &page_object,
                format!(
                    "default button {}: the page has no such button",
                    page.default_selected
                ),
            );
        }
        out.count("buttons", page.buttons.len());
        for button in &page.buttons {
            let object = format!("{page_object}, button {}", button.id);
            for (way, to) in [
                ("upper", button.upper),
                ("lower", button.lower),
                ("left", button.left),
                ("right", button.right),
            ] {
                if !ids.contains(&to) {
                    out.error(
                        "reference",
                        file,
                        &object,
                        format!("its {way} neighbour is button {to}: the page has no such button"),
                    );
                }
            }
            for (state, id) in [
                ("normal", button.normal_object),
                ("selected", button.selected_object),
                ("activated", button.activated_object),
            ] {
                if id != NONE_ID && !objects.contains(&id) {
                    out.error(
                        "reference",
                        file,
                        &object,
                        format!(
                            "its {state} picture is object {id}, which the stream does not have"
                        ),
                    );
                }
            }
            out.count("commands", button.commands.len());
            for (line, bytes) in button.commands.iter().enumerate() {
                let command = NavCommand(*bytes);
                for problem in
                    command_problems(&command, on, button.commands.len(), Some((menu, page.id)))
                {
                    out.error(
                        "reference",
                        file,
                        &format!("{object}, command {line}"),
                        problem,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Target, numbered, targets};
    use disccraft_bdmv::mobj::NavCommand;

    /// The commands DiscCraft writes name their targets where `disccraft_bdmv::mobj` puts them.
    #[test]
    fn commands_name_their_targets() {
        assert_eq!(targets(&NavCommand::jump_object(4)), [Target::Object(4)]);
        assert_eq!(targets(&NavCommand::jump_title(2)), [Target::Title(2)]);
        assert_eq!(targets(&NavCommand::call_title(3)), [Target::Title(3)]);
        assert_eq!(targets(&NavCommand::play_pl(7)), [Target::Playlist(7)]);
        assert_eq!(
            targets(&NavCommand::play_pl_mark(7, 2)),
            [Target::Mark(7, 2)]
        );
        assert_eq!(targets(&NavCommand::goto_line(9)), [Target::Line(9)]);
        assert_eq!(
            targets(&NavCommand::set_button_page(5, 1)),
            [Target::ButtonPage(Some(1), Some(5))]
        );
        assert_eq!(
            targets(&NavCommand::set_page(2)),
            [Target::ButtonPage(Some(2), None)]
        );
        for none in [
            NavCommand::nop(),
            NavCommand::resume(),
            NavCommand::popup_off(),
            NavCommand::set_reg(1, 5),
            NavCommand::if_eq(1, 5),
            NavCommand::set_stream(Some(1), None),
        ] {
            assert!(targets(&none).is_empty(), "{none:?}");
        }
        assert_eq!(numbered("00012.mpls", "mpls"), Some(12));
        assert_eq!(numbered("00012.MPLS", "mpls"), Some(12));
        assert_eq!(numbered("0012.mpls", "mpls"), None);
        assert_eq!(numbered("00012.clpi", "mpls"), None);
    }
}
