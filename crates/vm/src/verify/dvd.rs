//! The DVD-Video half of the structural check (M6.710): `VIDEO_TS`, as `docs/formats/dvd-video.md` lays it out.
//!
//! Each IFO and its BUP (present, the same bytes, their own size fields against the file, parsed by the readers
//! the preview uses, which check each table's own bounds); the title sets `VIDEO_TS.IFO` lists against the files;
//! each title's title set, VTS title and chapter count; each cell's sectors inside its VOBS as the IFO gives it and
//! as the VOB files have it, on a VOBU start, and a NAV pack of that VOB and cell there; the VOBU and time maps; each
//! command's immediate targets (titles, menu PGCs, PGCs, programs, lines, buttons) and each menu button's
//! neighbours; in an image, where the title sets and VOBs lie against what `VIDEO_TS.IFO` says. M6.714: a title
//! set's own menus (another tool's: the VTSM PGCs, their cells in the menu VOBS `VTS_xx_0.VOB`, its VOBU map, buttons
//! and commands) the same way as the VMGM's; where a JumpSS to a title set's menu goes is not checked.

use std::collections::BTreeSet;

use disccraft_ifo::{
    IfoError, MAX_PGC_COMMANDS, Pgc, VmCommand, Vmgi, Vtsi, read_vmgi, read_vtsi, vts_attr_block,
};
use disccraft_psmux::mux::hli::read_hli;

use super::{Out, be_u16, be_u32};
use crate::files::DiscFiles;

/// The largest IFO read.
const IFO_LIMIT: u64 = 64 * 1024 * 1024;
/// A sector.
const SECTOR: u64 = 2048;
/// The largest VOB file a title set may have.
const VOB_PART_LIMIT: u64 = 1 << 30;
/// The most VOB files of a title set's title VOBS.
const MAX_VOB_PARTS: u8 = 9;
/// The most title sets.
const MAX_TITLE_SETS: u8 = 99;
/// Where a NAV pack's PCI data starts, and its length.
const PCI_DATA: usize = 45;
const PCI_LEN: usize = 979;
/// Where a NAV pack's DSI data starts.
const DSI_DATA: usize = 1031;

/// The name of `name` in the report.
fn shown(name: &str) -> String {
    format!("VIDEO_TS/{name}")
}

/// An IFO as read: from its IFO, or its BUP when the IFO cannot be used.
struct Ifo<T> {
    model: T,
    /// Its bytes.
    data: Vec<u8>,
    /// Its size in sectors.
    sectors: u64,
    /// Whether the IFO itself is there and was used (a disc's place is known only for that one).
    own: bool,
}

impl<T> Ifo<T> {
    /// The sectors of the whole set, from its IFO to its BUP (byte 0x00C: its last sector).
    fn set_sectors(&self) -> u64 {
        u64::from(be_u32(&self.data, 0x00C).unwrap_or(0)).saturating_add(1)
    }

    /// The sectors between `start` (counted from the IFO's first) and the BUP: a VOBS and the gap after it.
    fn sectors_before_bup(&self, start: u64) -> u64 {
        self.set_sectors()
            .saturating_sub(self.sectors)
            .saturating_sub(start)
    }
}

/// The sectors of a VOBS that starts `with_gap` sectors before its set's BUP, whose cells end at `cells_end` and whose
/// files have `have` (M6.900). An IFO gives a VOBS and the gap after it only together, and the gap is the tool's
/// choice: the files' sectors are right when they leave DiscCraft's gap, or when the cells end where the files do.
fn vobs_sectors(in_ifo: u32, with_gap: u64, cells_end: u64, have: u64) -> u32 {
    let usual = with_gap.saturating_sub(u64::from(disccraft_ifo::BUP_GAP_SECTORS));
    if have == usual || (have == cells_end && have <= with_gap) {
        u32::try_from(have).unwrap_or(in_ifo)
    } else {
        in_ifo
    }
}

/// The VOB files of a VOBS, in order: each one's name and whole sectors.
#[derive(Default)]
struct Vobs {
    parts: Vec<(String, u64)>,
}

impl Vobs {
    fn sectors(&self) -> u64 {
        self.parts
            .iter()
            .fold(0u64, |sum, (_, sectors)| sum.saturating_add(*sectors))
    }

    /// The file and byte offset of VOBS sector `sector`.
    fn locate(&self, sector: u64) -> Option<(&str, u64)> {
        let mut rest = sector;
        for (name, sectors) in &self.parts {
            if rest < *sectors {
                return Some((name, rest.checked_mul(SECTOR)?));
            }
            rest -= sectors;
        }
        None
    }

    fn names(&self) -> String {
        match self.parts.as_slice() {
            [] => "no file".to_string(),
            [(name, _)] => name.clone(),
            [(first, _), .., (last, _)] => format!("{first} to {last}"),
        }
    }
}

/// A title set as read.
struct TitleSet {
    ifo: Ifo<Vtsi>,
    vobs: Vobs,
}

impl TitleSet {
    /// Its menu VOBS's sectors (`VTS_xx_0.VOB`) as the IFO gives them: 0 for DiscCraft's sets, whose menus are in
    /// the VMGM.
    fn menu_vobs_sectors(&self) -> u64 {
        self.ifo
            .model
            .menus
            .as_ref()
            .map_or(0, |menus| u64::from(menus.vobs_sectors))
    }

    /// What a jump into it needs: its titles and its menus.
    fn jumps(&self) -> SetJumps {
        SetJumps {
            titles: self.titles(),
            menus: self.ifo.model.menus.as_ref().map_or(0, |menus| {
                menus
                    .pgcs
                    .iter()
                    .filter_map(|menu| menu.entry)
                    .fold(0, |flags, menu| {
                        flags | 1u8.checked_shl(u32::from(menu)).unwrap_or(0)
                    })
            }),
        }
    }

    /// Its VTS titles (VTS_TTN 1 to this).
    fn titles(&self) -> usize {
        (0..self.ifo.model.pgcs.len())
            .map(|index| usize::from(self.ifo.model.category(index).title))
            .max()
            .unwrap_or(0)
    }
}

/// What the disc as a whole has, for the commands' targets.
#[derive(Clone, Copy, Default)]
struct Disc {
    /// The titles (TT_SRPT), when `VIDEO_TS.IFO` was read.
    titles: Option<usize>,
    /// The VMGM menu PGCs, when `VIDEO_TS.IFO` was read.
    vmgm_pgcs: Option<usize>,
    /// Whether the VMGM has a title menu, when `VIDEO_TS.IFO` was read.
    title_menu: Option<bool>,
}

/// What a jump into a title set needs to know of it (M6.715).
#[derive(Clone, Copy, Debug, Default)]
struct SetJumps {
    /// Its VTS titles (VTS_TTN 1 to this).
    titles: usize,
    /// Its menus: bit `n` for menu `n` (3 root, 4 subpicture, 5 audio, 6 angle, 7 PTT).
    menus: u8,
}

impl SetJumps {
    fn has_menu(self, menu: u8) -> bool {
        1u8.checked_shl(u32::from(menu))
            .is_some_and(|bit| self.menus & bit != 0)
    }
}

/// The domain a command runs in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Domain {
    FirstPlay,
    Vmgm,
    Vtsm,
    Title,
}

/// Where a command is, for its targets.
#[derive(Clone, Copy)]
struct Ctx<'a> {
    domain: Domain,
    disc: Disc,
    /// The PGCs a LinkPGCN chooses from in this domain.
    link_pgcs: Option<usize>,
    /// The PGC the command is in (its programs for LinkPGN).
    pgc: Option<&'a Pgc>,
    /// The menu's buttons, in a menu PGC.
    buttons: usize,
    /// The title set the command is in (its menus or titles).
    set: Option<SetJumps>,
    /// Every title set's (`None`: not read), for a jump from the VMG; empty elsewhere.
    sets: &'a [Option<SetJumps>],
}

pub(super) fn check(files: &DiscFiles, out: &mut Out) {
    let vmg = load_ifo(
        files,
        out,
        "VIDEO_TS",
        read_vmgi,
        "the disc's VMG information",
    );
    let disc = Disc {
        titles: vmg.as_ref().map(|vmg| vmg.model.titles.len()),
        vmgm_pgcs: vmg
            .as_ref()
            .map(|vmg| vmg.model.menus.as_ref().map_or(0, |menus| menus.pgcs.len())),
        title_menu: vmg.as_ref().map(|vmg| {
            vmg.model
                .menus
                .as_ref()
                .is_some_and(|menus| menus.pgcs.iter().any(|menu| menu.title_menu))
        }),
    };
    let count = vmg
        .as_ref()
        .map_or_else(|| title_set_files(files), |vmg| vmg.model.vts_count);
    out.count("title sets", usize::from(count));
    let sets: Vec<Option<TitleSet>> = (1..=count)
        .map(|number| check_title_set(files, out, number, count, disc))
        .collect();
    extra_title_sets(files, out, count);
    if let Some(vmg) = &vmg {
        check_vmg(files, out, vmg, &sets, disc);
    }
}

/// The highest title set number among the files (when `VIDEO_TS.IFO` cannot tell).
fn title_set_files(files: &DiscFiles) -> u8 {
    files
        .names("")
        .iter()
        .filter_map(|name| title_set_number(name))
        .max()
        .unwrap_or(0)
}

/// `n` of `VTS_nn_0.IFO` / `.BUP`.
fn title_set_number(name: &str) -> Option<u8> {
    let upper = name.to_ascii_uppercase();
    let rest = upper.strip_prefix("VTS_")?;
    let (number, tail) = rest.split_at_checked(2)?;
    (tail == "_0.IFO" || tail == "_0.BUP")
        .then(|| number.parse::<u8>().ok())
        .flatten()
        .filter(|number| (1..=MAX_TITLE_SETS).contains(number))
}

fn extra_title_sets(files: &DiscFiles, out: &mut Out, count: u8) {
    let mut extra: Vec<String> = files
        .names("")
        .into_iter()
        .filter(|name| title_set_number(name).is_some_and(|number| number > count))
        .collect();
    extra.sort();
    for name in extra {
        out.warning(
            "reference",
            &shown(&name),
            "",
            format!("not one of the disc's title sets: VIDEO_TS.IFO lists {count}"),
        );
    }
}

/// The file `name` when it is there and can be read; an unreadable one is reported.
fn read_present(files: &DiscFiles, out: &mut Out, name: &str) -> Option<Vec<u8>> {
    if !files.has(name) {
        return None;
    }
    match files.read(name, IFO_LIMIT) {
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

/// What an IFO's size field (byte 0x01C: its last sector) and its length say against each other.
fn size_problem(data: &[u8]) -> Option<(&'static str, String)> {
    let len = data.len();
    let Some(last) = be_u32(data, 0x1C) else {
        return Some((
            "truncated",
            format!("{len} bytes: too short for its header"),
        ));
    };
    let expected = u64::from(last).saturating_add(1).saturating_mul(SECTOR);
    let len64 = u64::try_from(len).unwrap_or(u64::MAX);
    if len64 < expected {
        return Some((
            "truncated",
            format!(
                "its header (byte 0x01C) says it has {} sectors ({expected} bytes); the file has {len} bytes",
                u64::from(last).saturating_add(1)
            ),
        ));
    }
    if len64 > expected || len64 % SECTOR != 0 {
        return Some((
            "size",
            format!(
                "its header (byte 0x01C) says it has {} sectors ({expected} bytes); the file has {len} bytes",
                u64::from(last).saturating_add(1)
            ),
        ));
    }
    None
}

/// Reads `stem.IFO` and `stem.BUP`: each there, its size field, the two the same, parsed by `parse`; the model from
/// the IFO, else from the BUP.
fn load_ifo<T>(
    files: &DiscFiles,
    out: &mut Out,
    stem: &str,
    parse: fn(&[u8]) -> Result<T, IfoError>,
    what: &str,
) -> Option<Ifo<T>> {
    let (ifo, bup) = (format!("{stem}.IFO"), format!("{stem}.BUP"));
    let main = read_present(files, out, &ifo);
    let backup = read_present(files, out, &bup);
    for (name, data, role) in [(&ifo, &main, what), (&bup, &backup, "its backup")] {
        match data {
            None if !files.has(name) => {
                out.error("missing-file", &shown(name), "", format!("missing: {role}"));
            }
            None => {}
            Some(data) => {
                if let Some((kind, message)) = size_problem(data) {
                    out.error(kind, &shown(name), "", message);
                }
            }
        }
    }
    if let (Some(main), Some(backup)) = (&main, &backup)
        && main != backup
    {
        out.error(
            "backup",
            &shown(&bup),
            "",
            format!("differs from {ifo}: {}", first_difference(main, backup)),
        );
    }
    let mut parsed = |data: &[u8], name: &str, own: bool| match parse(data) {
        Ok(model) => Some(Ifo {
            model,
            data: data.to_vec(),
            sectors: u64::try_from(data.len()).unwrap_or(u64::MAX) / SECTOR,
            own,
        }),
        Err(error) => {
            out.error(
                "parse",
                &shown(name),
                "",
                format!("cannot be read: {}", error.0),
            );
            None
        }
    };
    if let Some(found) = main.as_deref().and_then(|data| parsed(data, &ifo, true)) {
        return Some(found);
    }
    // A player reads the backup when the IFO cannot be read; so do the checks after this.
    let found = match (&main, &backup) {
        (Some(main), Some(backup)) if main == backup => None,
        (_, Some(backup)) => parsed(backup, &bup, false),
        (_, None) => None,
    }?;
    out.warning(
        "backup",
        &shown(&bup),
        "",
        format!("the checks below read it in place of {ifo}"),
    );
    Some(found)
}

/// Where two files first differ, for a message.
fn first_difference(a: &[u8], b: &[u8]) -> String {
    match a.iter().zip(b).position(|(x, y)| x != y) {
        Some(at) => format!("first at byte {at}"),
        None => format!("{} bytes against {}", b.len(), a.len()),
    }
}

/// The title VOB files of title set `number`, in order, each whole sectors and at most 1 GiB, numbered without a
/// gap.
fn vob_parts(files: &DiscFiles, out: &mut Out, number: u8) -> Vobs {
    let mut vobs = Vobs::default();
    let mut gap: Option<String> = None;
    for part in 1..=MAX_VOB_PARTS {
        let name = format!("VTS_{number:02}_{part}.VOB");
        let Some(size) = files.size(&name) else {
            if gap.is_none() {
                gap = Some(name);
            }
            continue;
        };
        if let Some(missing) = &gap {
            out.error(
                "missing-file",
                &shown(missing),
                "",
                format!("missing: {name} follows it"),
            );
            // The parts after a gap are not where the IFO's sectors say: the VOBS ends at the gap.
            vobs.parts.clear();
            break;
        }
        if size % SECTOR != 0 {
            out.error(
                "size",
                &shown(&name),
                "",
                format!("{size} bytes: not whole sectors of 2048 bytes"),
            );
        }
        if size > VOB_PART_LIMIT {
            out.error(
                "size",
                &shown(&name),
                "",
                format!("{size} bytes: larger than a VOB file may be (1 GiB)"),
            );
        }
        vobs.parts.push((name, size / SECTOR));
    }
    vobs
}

fn check_title_set(
    files: &DiscFiles,
    out: &mut Out,
    number: u8,
    count: u8,
    disc: Disc,
) -> Option<TitleSet> {
    let stem = format!("VTS_{number:02}_0");
    let ifo = load_ifo(
        files,
        out,
        &stem,
        read_vtsi,
        &format!("title set {number} of the {count} VIDEO_TS.IFO lists"),
    );
    let vobs = vob_parts(files, out, number);
    let mut ifo = ifo?;
    let title_start = u64::from(be_u32(&ifo.data, 0x0C4).unwrap_or(0));
    let cells_end = ifo
        .model
        .address_cells()
        .iter()
        .map(|cell| u64::from(cell.last_sector).saturating_add(1))
        .max()
        .unwrap_or(0);
    ifo.model.title_vobs_sectors = vobs_sectors(
        ifo.model.title_vobs_sectors,
        ifo.sectors_before_bup(title_start),
        cells_end,
        vobs.sectors(),
    );
    let set = TitleSet { ifo, vobs };
    let file = shown(&format!("{stem}.IFO"));
    check_title_vobs(out, &file, &set, number);
    check_title_set_maps(out, &file, &set.ifo.model);
    check_title_pgcs(files, out, &file, &set, disc);
    check_title_set_menus(files, out, &file, &set, number, disc);
    check_vob_layout(files, out, &set, number);
    let menu_vobs = files
        .size(&format!("{stem}.VOB"))
        .filter(|_| set.menu_vobs_sectors() > 0)
        .map_or(0, |size| size / SECTOR);
    let whole = menu_vobs == set.menu_vobs_sectors()
        && set.vobs.sectors() == u64::from(set.ifo.model.title_vobs_sectors);
    if whole {
        check_bup_place(files, out, &set.ifo, &stem);
    }
    Some(set)
}

/// The title VOBS the IFO gives against the VOB files.
fn check_title_vobs(out: &mut Out, file: &str, set: &TitleSet, number: u8) {
    let wanted = u64::from(set.ifo.model.title_vobs_sectors);
    let have = set.vobs.sectors();
    if wanted == have {
        return;
    }
    if set.vobs.parts.is_empty() {
        out.error(
            "missing-file",
            &shown(&format!("VTS_{number:02}_1.VOB")),
            "",
            format!("missing: the title VOBS of VTS_{number:02}_0.IFO, {wanted} sectors"),
        );
    } else {
        out.error(
            "size",
            file,
            "title VOBS",
            format!(
                "{wanted} sectors in the IFO (byte 0x00C), {have} in {}",
                set.vobs.names()
            ),
        );
    }
}

/// The VOBU and time maps of a title set: in order, inside the title VOBS, the times on VOBU starts.
fn check_title_set_maps(out: &mut Out, file: &str, vtsi: &Vtsi) {
    let bound = u64::from(vtsi.title_vobs_sectors);
    check_vobu_map(out, file, "VTS_VOBU_ADMAP", &vtsi.vobu_starts, bound);
    let starts: BTreeSet<u32> = vtsi.vobu_starts.iter().copied().collect();
    for (index, tmap) in vtsi.tmaps.iter().enumerate() {
        let object = format!("VTS_TMAP {}", index.saturating_add(1));
        for (entry, raw) in tmap.entries.iter().enumerate() {
            let sector = raw & 0x7FFF_FFFF;
            let at = entry.saturating_add(1);
            if u64::from(sector) >= bound {
                out.error(
                    "range",
                    file,
                    &object,
                    format!(
                        "entry {at} points at sector {sector}, past the end of the title VOBS ({bound} sectors)"
                    ),
                );
            } else if !starts.contains(&sector) {
                out.error(
                    "reference",
                    file,
                    &object,
                    format!("entry {at} points at sector {sector}, not a VOBU start in the VTS_VOBU_ADMAP"),
                );
            }
        }
    }
}

/// A VOBU address map: ascending, inside its VOBS.
fn check_vobu_map(out: &mut Out, file: &str, name: &str, starts: &[u32], bound: u64) {
    out.count("VOBUs", starts.len());
    for (index, pair) in starts.windows(2).enumerate() {
        if let [before, after] = pair
            && after <= before
        {
            out.error(
                "range",
                file,
                name,
                format!(
                    "entry {} (sector {after}) does not come after entry {} (sector {before})",
                    index.saturating_add(2),
                    index.saturating_add(1)
                ),
            );
        }
    }
    if let Some((index, sector)) = starts
        .iter()
        .enumerate()
        .find(|(_, sector)| u64::from(**sector) >= bound)
    {
        out.error(
            "range",
            file,
            name,
            format!(
                "entry {} points at sector {sector}, past the end of its VOBS ({bound} sectors)",
                index.saturating_add(1)
            ),
        );
    }
}

fn check_title_pgcs(files: &DiscFiles, out: &mut Out, file: &str, set: &TitleSet, disc: Disc) {
    let vtsi = &set.ifo.model;
    out.count("PGCs", vtsi.pgcs.len());
    let starts: BTreeSet<u32> = vtsi.vobu_starts.iter().copied().collect();
    let cells = Cells {
        vobs: &set.vobs,
        bound: u64::from(vtsi.title_vobs_sectors),
        what: "title VOBS",
        starts: &starts,
        admap: "VTS_VOBU_ADMAP",
    };
    for (index, pgc) in vtsi.pgcs.iter().enumerate() {
        let object = format!("title PGC {}", index.saturating_add(1));
        check_programs(out, file, &object, pgc);
        check_cells(files, out, file, &object, pgc, &cells);
        let ctx = Ctx {
            domain: Domain::Title,
            disc,
            link_pgcs: Some(vtsi.pgcs.len()),
            pgc: Some(pgc),
            buttons: 0,
            set: Some(set.jumps()),
            sets: &[],
        };
        check_pgc_commands(out, file, &object, pgc, &ctx);
    }
}

/// A title set's menus: DiscCraft's command-only root menu (its commands), or another tool's menus with their menu
/// VOBS: `VTS_xx_0.VOB` against the menu VOBS the IFO gives, the VTSM cell addresses and VOBU map, each menu PGC's
/// cells, buttons and commands.
fn check_title_set_menus(
    files: &DiscFiles,
    out: &mut Out,
    file: &str,
    set: &TitleSet,
    number: u8,
    disc: Disc,
) {
    let name = format!("VTS_{number:02}_0.VOB");
    let Some(menus) = &set.ifo.model.menus else {
        if files.has(&name) {
            out.warning(
                "reference",
                &shown(&name),
                "",
                format!("VTS_{number:02}_0.IFO has no menus to play from it"),
            );
        }
        return;
    };
    let wanted = u64::from(menus.vobs_sectors);
    let vobs = if wanted == 0 {
        if files.has(&name) {
            out.warning(
                "reference",
                &shown(&name),
                "",
                format!("VTS_{number:02}_0.IFO has no menu VOBS to play from it"),
            );
        }
        Vobs::default()
    } else {
        menu_vobs(files, out, file, &name, wanted)
    };
    if wanted > 0 {
        check_vobu_map(out, file, "VTSM_VOBU_ADMAP", &menus.vobu_starts, wanted);
        check_menu_cell_range(out, file, ("VTSM_C_ADT", "VTSM VOBS"), &menus.cells, wanted);
    }
    let starts: BTreeSet<u32> = menus.vobu_starts.iter().copied().collect();
    let cells = Cells {
        vobs: &vobs,
        bound: wanted,
        what: "VTSM VOBS",
        starts: &starts,
        admap: "VTSM_VOBU_ADMAP",
    };
    out.count("PGCs", menus.pgcs.len());
    let link_pgcs = Some(menus.pgcs.len());
    for (index, menu) in menus.pgcs.iter().enumerate() {
        let object = format!("VTSM PGC {}", index.saturating_add(1));
        let pgc = &menu.pgc;
        check_programs(out, file, &object, pgc);
        check_cells(files, out, file, &object, pgc, &cells);
        check_menu_addresses(out, file, &object, pgc, &menus.cells, "VTSM_C_ADT");
        let mut ctx = Ctx {
            domain: Domain::Vtsm,
            disc,
            link_pgcs,
            pgc: Some(pgc),
            buttons: 0,
            set: Some(set.jumps()),
            sets: &[],
        };
        ctx.buttons = check_buttons(files, out, file, &object, &vobs, &ctx);
        check_pgc_commands(out, file, &object, pgc, &ctx);
    }
}

/// A title set's menu VOBS, `name` (`VTS_xx_0.VOB`), which its IFO `file` gives `wanted` sectors (from its start
/// at byte 0x0C0 to the title VOBS's at 0x0C4): there, and that size.
fn menu_vobs(files: &DiscFiles, out: &mut Out, file: &str, name: &str, wanted: u64) -> Vobs {
    match files.size(name) {
        None => {
            out.error(
                "missing-file",
                &shown(name),
                "",
                format!(
                    "missing: the VTSM VOBS of {}, {wanted} sectors",
                    file.rsplit('/').next().unwrap_or(file)
                ),
            );
            Vobs::default()
        }
        Some(size) => {
            if size % SECTOR != 0 || size / SECTOR != wanted {
                out.error(
                    "size",
                    file,
                    "VTSM VOBS",
                    format!(
                        "{wanted} sectors in the IFO (bytes 0x0C0 and 0x0C4), {name} has {size} bytes"
                    ),
                );
            }
            Vobs {
                parts: vec![(name.to_string(), size / SECTOR)],
            }
        }
    }
}

/// Each cell address of a menu's C_ADT inside its VOBS of `wanted` sectors (`names`: the table's and the VOBS's).
fn check_menu_cell_range(
    out: &mut Out,
    file: &str,
    (table, vobs): (&str, &str),
    cells: &[disccraft_ifo::CellAddress],
    wanted: u64,
) {
    for cell in cells {
        if !(cell.first_sector <= cell.last_sector && u64::from(cell.last_sector) < wanted) {
            out.error(
                "range",
                file,
                &format!("{table}, VOB {} cell {}", cell.vob_id, cell.cell_id),
                format!(
                    "sectors {} to {}, outside the {vobs} ({wanted} sectors)",
                    cell.first_sector, cell.last_sector
                ),
            );
        }
    }
}

/// The program map: each program starts after the one before, the first at cell 1 (the reader keeps each in the
/// PGC's cells).
fn check_programs(out: &mut Out, file: &str, object: &str, pgc: &Pgc) {
    if let Some(first) = pgc.program_entry_cells.first()
        && *first != 1
    {
        out.error(
            "range",
            file,
            object,
            format!("program 1 starts at cell {first}, not cell 1"),
        );
    }
    for (index, pair) in pgc.program_entry_cells.windows(2).enumerate() {
        if let [before, after] = pair
            && after <= before
        {
            out.error(
                "range",
                file,
                object,
                format!(
                    "program {} starts at cell {after}, not after program {}'s cell {before}",
                    index.saturating_add(2),
                    index.saturating_add(1)
                ),
            );
        }
    }
}

/// Where a PGC's cells must lie.
struct Cells<'a> {
    /// The VOB files.
    vobs: &'a Vobs,
    /// The VOBS's sectors as the IFO gives them.
    bound: u64,
    /// The VOBS's name in a message.
    what: &'a str,
    /// The VOBU starts.
    starts: &'a BTreeSet<u32>,
    /// The VOBU map's name in a message.
    admap: &'a str,
}

fn check_cells(
    files: &DiscFiles,
    out: &mut Out,
    file: &str,
    object: &str,
    pgc: &Pgc,
    cells: &Cells<'_>,
) {
    out.count("cells", pgc.cells.len());
    for (index, cell) in pgc.cells.iter().enumerate() {
        let object = format!("{object}, cell {}", index.saturating_add(1));
        let (first, middle, last) = (cell.first_sector, cell.last_vobu_start, cell.last_sector);
        if !(first <= middle && middle <= last) {
            out.error(
                "range",
                file,
                &object,
                format!("its sectors are out of order: first {first}, last VOBU start {middle}, last {last}"),
            );
            continue;
        }
        if u64::from(last) >= cells.bound {
            out.error(
                "range",
                file,
                &object,
                format!(
                    "sectors {first} to {last}, past the end of the {} ({} sectors)",
                    cells.what, cells.bound
                ),
            );
            continue;
        }
        for (what, sector) in [("first sector", first), ("last VOBU start", middle)] {
            if !cells.starts.contains(&sector) {
                out.error(
                    "reference",
                    file,
                    &object,
                    format!(
                        "its {what} {sector} is not a VOBU start in the {}",
                        cells.admap
                    ),
                );
            } else if let Some(problem) =
                nav_problem(files, cells.vobs, sector, cell.vob_id, cell.cell_id)
            {
                out.error("reference", file, &object, problem);
            }
        }
    }
}

/// What is wrong with the NAV pack a cell of VOB `vob_id`, cell `cell_id` should have at VOBS sector `sector`;
/// `None` when it is right or the VOB files do not reach it (said elsewhere).
fn nav_problem(
    files: &DiscFiles,
    vobs: &Vobs,
    sector: u32,
    vob_id: u16,
    cell_id: u8,
) -> Option<String> {
    let (name, offset) = vobs.locate(u64::from(sector))?;
    let data = match files.read_at(name, offset, 2048) {
        Ok(data) => data,
        Err(error) => return Some(format!("sector {sector} ({name}) cannot be read: {error}")),
    };
    let at = |start: usize, bytes: &[u8]| {
        data.get(start..start.saturating_add(bytes.len())) == Some(bytes)
    };
    let nav = at(0, &[0, 0, 1, 0xBA])
        && at(14, &[0, 0, 1, 0xBB])
        && at(38, &[0, 0, 1, 0xBF])
        && data.get(44) == Some(&0)
        && at(1024, &[0, 0, 1, 0xBF])
        && data.get(1030) == Some(&1);
    if !nav {
        return Some(format!(
            "sector {sector} ({name}, byte {offset}) is not a NAV pack"
        ));
    }
    let found = (
        be_u16(&data, DSI_DATA + 0x18),
        data.get(DSI_DATA + 0x1B).copied(),
    );
    (found != (Some(vob_id), Some(cell_id))).then(|| {
        format!(
            "the NAV pack at sector {sector} ({name}) is of VOB {} cell {}, not VOB {vob_id} cell {cell_id}",
            found.0.unwrap_or(0),
            found.1.unwrap_or(0)
        )
    })
}

/// In an image: the menu VOBS (when there is one) right after its IFO, the title VOBS after them, each VOB file right
/// after the one before.
fn check_vob_layout(files: &DiscFiles, out: &mut Out, set: &TitleSet, number: u8) {
    if !set.ifo.own {
        return;
    }
    let ifo = format!("VTS_{number:02}_0.IFO");
    let Some(after_ifo) = files
        .first_sector(&ifo)
        .map(|start| start.saturating_add(set.ifo.sectors))
    else {
        return;
    };
    let menus = format!("VTS_{number:02}_0.VOB");
    if set.menu_vobs_sectors() > 0
        && let Some(found) = files.first_sector(&menus)
        && found != after_ifo
    {
        out.error(
            "layout",
            &shown(&menus),
            "",
            format!("starts at image sector {found}; the menu VOBS is at sector {after_ifo}, after {ifo}"),
        );
    }
    let mut expected = after_ifo.saturating_add(set.menu_vobs_sectors());
    for (name, sectors) in &set.vobs.parts {
        let Some(found) = files.first_sector(name) else {
            return;
        };
        if found != expected {
            out.error(
                "layout",
                &shown(name),
                "",
                format!(
                    "starts at image sector {found}; the title VOBS goes on at sector {expected}"
                ),
            );
            return;
        }
        expected = expected.saturating_add(*sectors);
    }
}

fn check_vmg(
    files: &DiscFiles,
    out: &mut Out,
    vmg: &Ifo<Vmgi>,
    sets: &[Option<TitleSet>],
    disc: Disc,
) {
    let file = shown("VIDEO_TS.IFO");
    let model = &vmg.model;
    out.count("titles", model.titles.len());
    let jumps: Vec<Option<SetJumps>> = sets
        .iter()
        .map(|set| set.as_ref().map(TitleSet::jumps))
        .collect();
    let ctx = Ctx {
        domain: Domain::FirstPlay,
        disc,
        link_pgcs: disc.vmgm_pgcs,
        pgc: Some(&model.first_play),
        buttons: 0,
        set: None,
        sets: &jumps,
    };
    check_pgc_commands(out, &file, "first play PGC", &model.first_play, &ctx);
    check_vmgm(files, out, vmg, disc, &jumps);
    check_titles(files, out, vmg, sets);
    for (index, set) in sets.iter().enumerate() {
        let (Some(set), Some(attrs)) = (set, model.vts_attrs.get(index)) else {
            continue;
        };
        if vts_attr_block(&set.ifo.data).is_ok_and(|own| own != *attrs) {
            out.warning(
                "reference",
                &file,
                &format!("VTS_ATRT, title set {}", index.saturating_add(1)),
                format!(
                    "its attributes differ from those in VTS_{:02}_0.IFO",
                    index.saturating_add(1)
                ),
            );
        }
    }
}

/// The VMGM: `VIDEO_TS.VOB` against the VMGM VOBS the IFO gives, its cell addresses and VOBU map, each menu PGC's
/// cells, buttons and commands.
fn check_vmgm(
    files: &DiscFiles,
    out: &mut Out,
    vmg: &Ifo<Vmgi>,
    disc: Disc,
    sets: &[Option<SetJumps>],
) {
    let file = shown("VIDEO_TS.IFO");
    let Some(menus) = &vmg.model.menus else {
        check_bup_place(files, out, vmg, "VIDEO_TS");
        if files.has("VIDEO_TS.VOB") {
            out.warning(
                "reference",
                &shown("VIDEO_TS.VOB"),
                "",
                "VIDEO_TS.IFO has no menus to play from it".to_string(),
            );
        }
        return;
    };
    let cells_end = menus
        .cells
        .iter()
        .map(|cell| u64::from(cell.last_sector).saturating_add(1))
        .max()
        .unwrap_or(0);
    let wanted = match files.size("VIDEO_TS.VOB") {
        Some(size) if menus.vobs_sectors > 0 => u64::from(vobs_sectors(
            menus.vobs_sectors,
            vmg.sectors_before_bup(vmg.sectors),
            cells_end,
            size / SECTOR,
        )),
        _ => u64::from(menus.vobs_sectors),
    };
    let vobs = match files.size("VIDEO_TS.VOB") {
        // M6.717: menus of commands only (another tool's title menu that jumps on to a title set's) have no VOBS.
        None if wanted == 0 => Vobs::default(),
        Some(_) if wanted == 0 => {
            out.warning(
                "reference",
                &shown("VIDEO_TS.VOB"),
                "",
                "VIDEO_TS.IFO has no menu VOBS to play from it".to_string(),
            );
            Vobs::default()
        }
        None => {
            out.error(
                "missing-file",
                &shown("VIDEO_TS.VOB"),
                "",
                format!("missing: the VMGM VOBS of VIDEO_TS.IFO, {wanted} sectors"),
            );
            Vobs::default()
        }
        Some(size) => {
            if size % SECTOR != 0 || size / SECTOR != wanted {
                out.error(
                    "size",
                    &file,
                    "VMGM VOBS",
                    format!(
                        "{wanted} sectors in the IFO (byte 0x00C), VIDEO_TS.VOB has {size} bytes"
                    ),
                );
            }
            Vobs {
                parts: vec![("VIDEO_TS.VOB".to_string(), size / SECTOR)],
            }
        }
    };
    if vobs.sectors() == wanted {
        check_bup_place(files, out, vmg, "VIDEO_TS");
    }
    if wanted > 0 {
        check_vobu_map(out, &file, "VMGM_VOBU_ADMAP", &menus.vobu_starts, wanted);
        check_menu_cell_range(
            out,
            &file,
            ("VMGM_C_ADT", "VMGM VOBS"),
            &menus.cells,
            wanted,
        );
    }
    vmg_image_layout(files, out, vmg);
    let starts: BTreeSet<u32> = menus.vobu_starts.iter().copied().collect();
    let cells = Cells {
        vobs: &vobs,
        bound: wanted,
        what: "VMGM VOBS",
        starts: &starts,
        admap: "VMGM_VOBU_ADMAP",
    };
    out.count("PGCs", menus.pgcs.len());
    for (index, menu) in menus.pgcs.iter().enumerate() {
        let object = format!("VMGM PGC {}", index.saturating_add(1));
        let pgc = &menu.pgc;
        check_programs(out, &file, &object, pgc);
        check_cells(files, out, &file, &object, pgc, &cells);
        check_menu_addresses(out, &file, &object, pgc, &menus.cells, "VMGM_C_ADT");
        let mut ctx = Ctx {
            domain: Domain::Vmgm,
            disc,
            link_pgcs: disc.vmgm_pgcs,
            pgc: Some(pgc),
            buttons: 0,
            set: None,
            sets,
        };
        ctx.buttons = check_buttons(files, out, &file, &object, &vobs, &ctx);
        check_pgc_commands(out, &file, &object, pgc, &ctx);
    }
}

/// In an image: the BUP of the set of the IFO `stem` where the IFO says (its last sector, byte 0x00C). Only for a set
/// whose VOB files are whole: after one that is missing or cut short, what follows is somewhere else for that reason.
fn check_bup_place<T>(files: &DiscFiles, out: &mut Out, ifo: &Ifo<T>, stem: &str) {
    if !ifo.own {
        return;
    }
    let bup = format!("{stem}.BUP");
    if let (Some(start), Some(found)) = (
        files.first_sector(&format!("{stem}.IFO")),
        files.first_sector(&bup),
    ) {
        let expected = start.saturating_add(ifo.sectors_before_bup(0));
        if found != expected {
            out.error(
                "layout",
                &shown(&bup),
                "",
                format!("starts at image sector {found}; {stem}.IFO has it at sector {expected}"),
            );
        }
    }
}

/// In an image: `VIDEO_TS.VOB` right after `VIDEO_TS.IFO`.
fn vmg_image_layout(files: &DiscFiles, out: &mut Out, vmg: &Ifo<Vmgi>) {
    if !vmg.own {
        return;
    }
    if let (Some(ifo), Some(vob)) = (
        files.first_sector("VIDEO_TS.IFO"),
        files.first_sector("VIDEO_TS.VOB"),
    ) {
        let expected = ifo.saturating_add(vmg.sectors);
        if vob != expected {
            out.error(
                "layout",
                &shown("VIDEO_TS.VOB"),
                "",
                format!("starts at image sector {vob}; the VMGM VOBS is at sector {expected}, after VIDEO_TS.IFO"),
            );
        }
    }
}

/// Each menu cell is in its menu's C_ADT, `table`, with the same sectors.
fn check_menu_addresses(
    out: &mut Out,
    file: &str,
    object: &str,
    pgc: &Pgc,
    addresses: &[disccraft_ifo::CellAddress],
    table: &str,
) {
    for (index, cell) in pgc.cells.iter().enumerate() {
        let listed = addresses.iter().any(|address| {
            address.vob_id == cell.vob_id
                && address.cell_id == cell.cell_id
                && address.first_sector == cell.first_sector
                && address.last_sector == cell.last_sector
        });
        if !listed {
            out.error(
                "reference",
                file,
                &format!("{object}, cell {}", index.saturating_add(1)),
                format!(
                    "VOB {} cell {} (sectors {} to {}) is not in the {table}",
                    cell.vob_id, cell.cell_id, cell.first_sector, cell.last_sector
                ),
            );
        }
    }
}

/// A menu's buttons (the highlight of its first cell's NAV pack): their neighbours and the default among them, and
/// their commands, where `ctx` says (its PGC, domain and PGCs). Returns how many there are.
fn check_buttons(
    files: &DiscFiles,
    out: &mut Out,
    file: &str,
    object: &str,
    vobs: &Vobs,
    ctx: &Ctx<'_>,
) -> usize {
    let Some(cell) = ctx.pgc.and_then(|pgc| pgc.cells.first()) else {
        return 0;
    };
    let Some((name, offset)) = vobs.locate(u64::from(cell.first_sector)) else {
        return 0;
    };
    let Some(pci) = files
        .read_at(name, offset, 2048)
        .ok()
        .and_then(|data| data.get(PCI_DATA..PCI_DATA + PCI_LEN).map(<[u8]>::to_vec))
    else {
        return 0;
    };
    let hli = match read_hli(&pci) {
        Ok(Some(hli)) => hli,
        Ok(None) => return 0,
        Err(error) => {
            out.error(
                "parse",
                &shown(name),
                &format!("{object}'s highlight"),
                format!("cannot be read: {error:?}"),
            );
            return 0;
        }
    };
    let count = hli.buttons.len();
    out.count("buttons", count);
    let default = usize::from(hli.default_button);
    if default > count {
        out.error(
            "reference",
            file,
            object,
            format!("default button {default}; the menu has {count}"),
        );
    }
    let ctx = Ctx {
        buttons: count,
        ..*ctx
    };
    for (index, button) in hli.buttons.iter().enumerate() {
        let object = format!("{object}, button {}", index.saturating_add(1));
        for (way, to) in [
            ("up", button.up),
            ("down", button.down),
            ("left", button.left),
            ("right", button.right),
        ] {
            if usize::from(to) > count {
                out.error(
                    "reference",
                    file,
                    &object,
                    format!("its {way} neighbour is button {to}; the menu has {count}"),
                );
            }
        }
        out.count("commands", 1);
        for problem in command_problems(&button.command, &ctx, None) {
            out.error("reference", file, &object, problem);
        }
    }
    count
}

/// Each title of the TT_SRPT: its title set read, its VTS title and chapters there, and where the title set starts.
fn check_titles(files: &DiscFiles, out: &mut Out, vmg: &Ifo<Vmgi>, sets: &[Option<TitleSet>]) {
    let file = shown("VIDEO_TS.IFO");
    let starts = title_set_starts(files, vmg, sets);
    for (index, title) in vmg.model.titles.iter().enumerate() {
        let object = format!("title {}", index.saturating_add(1));
        let number = usize::from(title.vts);
        let Some(Some(set)) = number.checked_sub(1).and_then(|at| sets.get(at)) else {
            continue;
        };
        let ttn = usize::from(title.vts_ttn);
        if ttn > set.titles() {
            out.error(
                "reference",
                &file,
                &object,
                format!(
                    "VTS title {ttn} of title set {number}, which has {}",
                    set.titles()
                ),
            );
            continue;
        }
        if let Some(pgc) = set.ifo.model.title_pgc(title.vts_ttn) {
            let chapters = pgc.program_entry_cells.len();
            if usize::from(title.chapters) != chapters {
                out.error(
                    "reference",
                    &file,
                    &object,
                    format!(
                        "{} chapters in the TT_SRPT, {chapters} in VTS title {ttn} of title set {number}",
                        title.chapters
                    ),
                );
            }
        }
        if let Some(Some((expected, from, exact))) =
            number.checked_sub(1).and_then(|at| starts.get(at))
            && (u64::from(title.vts_start_sector) < *expected
                || (*exact && u64::from(title.vts_start_sector) != *expected))
        {
            out.error(
                "layout",
                &file,
                &object,
                format!(
                    "its title set starts at sector {} (TT_SRPT); {from} it at sector {expected}",
                    title.vts_start_sector
                ),
            );
        }
    }
}

/// Where each title set starts, counted from `VIDEO_TS.IFO`'s first sector, what says so, and whether exactly there: in
/// an image, where its IFO is; in a folder, after the sets before it (the disc lays them out one after another; another
/// tool may leave sectors between them, M6.900).
fn title_set_starts(
    files: &DiscFiles,
    vmg: &Ifo<Vmgi>,
    sets: &[Option<TitleSet>],
) -> Vec<Option<(u64, &'static str, bool)>> {
    let image_vmg = files.first_sector("VIDEO_TS.IFO").filter(|_| vmg.own);
    if let Some(vmg_start) = image_vmg {
        return sets
            .iter()
            .enumerate()
            .map(|(index, set)| {
                if !set.as_ref().is_some_and(|set| set.ifo.own) {
                    return None;
                }
                let name = format!("VTS_{:02}_0.IFO", index.saturating_add(1));
                let start = files.first_sector(&name)?.checked_sub(vmg_start)?;
                Some((start, "the image has", true))
            })
            .collect();
    }
    let mut next = Some(vmg.set_sectors());
    sets.iter()
        .map(|set| {
            let start = next?;
            next = set
                .as_ref()
                .map(|set| start.saturating_add(set.ifo.set_sectors()));
            set.as_ref()
                .map(|_| (start, "the sets before it put", false))
        })
        .collect()
}

/// A PGC's pre, post and cell commands.
fn check_pgc_commands(out: &mut Out, file: &str, object: &str, pgc: &Pgc, ctx: &Ctx<'_>) {
    // M6.945: a player keeps room for 128 of them.
    let total = [&pgc.pre, &pgc.post, &pgc.cell_commands]
        .iter()
        .fold(0usize, |total, list| total.saturating_add(list.len()));
    if total > MAX_PGC_COMMANDS {
        out.error(
            "range",
            file,
            object,
            format!("{total} commands (pre, post and cell), more than {MAX_PGC_COMMANDS}"),
        );
    }
    for (which, list) in [
        ("pre command", &pgc.pre),
        ("post command", &pgc.post),
        ("cell command", &pgc.cell_commands),
    ] {
        check_list(out, file, object, which, list, ctx);
    }
    // M6.718: each cell's command number (its playback information's byte 3) names one of the PGC's cell commands.
    for (index, cell) in pgc.cells.iter().enumerate() {
        if usize::from(cell.command) > pgc.cell_commands.len() {
            out.error(
                "reference",
                file,
                &format!("{object}, cell {}", index.saturating_add(1)),
                format!(
                    "cell command {} (byte 3), but the PGC has {}",
                    cell.command,
                    super::counted(pgc.cell_commands.len(), "cell command")
                ),
            );
        }
    }
}

fn check_list(
    out: &mut Out,
    file: &str,
    object: &str,
    which: &str,
    list: &[VmCommand],
    ctx: &Ctx<'_>,
) {
    out.count("commands", list.len());
    for (index, command) in list.iter().enumerate() {
        for problem in command_problems(&command.0, ctx, Some(list.len())) {
            out.error(
                "reference",
                file,
                &format!("{object}, {which} {}", index.saturating_add(1)),
                problem,
            );
        }
    }
}

/// A target a command names with an immediate number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    /// JumpTT: a title of the disc.
    Title(u16),
    /// JumpSS / CallSS to a VMGM PGC.
    VmgmPgc(u16),
    /// JumpSS / CallSS to a VMGM menu (the title menu, 2).
    VmgmMenu(u8),
    /// JumpSS to a title set's menu, or (no set) CallSS to the menu of the title's own set: 3 root … 7 PTT.
    VtsMenu(Option<u8>, u8),
    /// A title of a title set (JumpSS VTSM's title; no set: JumpVTS_TT / JumpVTS_PTT in the set of the command).
    VtsTitle(Option<u8>, u16),
    /// LinkPGCN: a PGC of the domain.
    Pgc(u16),
    /// LinkPGN: a program of the PGC.
    Program(u16),
    /// Goto / SetTmpPML: a line of the command list.
    Line(u16),
    /// LinkPGN's button to highlight: one of the menu's.
    Button(u16),
}

/// The immediate targets of a DVD VM command (the instructions of `docs/formats/dvd-video.md` §8.1; others name
/// none this checks).
fn targets(command: &[u8; 8]) -> Vec<Target> {
    let [b0, b1, b2, b3, b4, b5, b6, b7] = *command;
    let wide = |high: u8, low: u8| u16::from_be_bytes([high, low]);
    let menu = b5 & 0x0F;
    match (b0, b1 & 0x0F) {
        (0x30, 0x02) => vec![Target::Title(u16::from(b5 & 0x7F))],
        (0x30, 0x03 | 0x05) => vec![Target::VtsTitle(None, u16::from(b5))],
        (0x30, 0x06 | 0x08) => match (b5 >> 6, b1 & 0x0F) {
            (1, _) => vec![Target::VmgmMenu(menu)],
            (2, 0x06) => {
                let mut found = vec![Target::VtsMenu(Some(b4), menu)];
                if b3 != 0 {
                    found.push(Target::VtsTitle(Some(b4), u16::from(b3)));
                }
                found
            }
            (2, _) => vec![Target::VtsMenu(None, menu)],
            (3, _) => vec![Target::VmgmPgc(wide(b2, b3) & 0x7FFF)],
            _ => Vec::new(),
        },
        (0x20, link) => link_targets(link, b6, b7),
        // M6.715: a SetSystem or Set without a compare may link after it (Encore's buttons: SetHL_BTNN, LinkPGCN).
        (0x40..=0x7F, link) if b1 & 0x70 == 0 => link_targets(link, b6, b7),
        (0x00, 0x01 | 0x03) => vec![Target::Line(u16::from(b7))],
        _ => Vec::new(),
    }
}

/// The targets of link `link` (byte 1's bits 3–0) with its operand in bytes 6 and 7.
fn link_targets(link: u8, b6: u8, b7: u8) -> Vec<Target> {
    match link {
        0x04 => vec![Target::Pgc(u16::from_be_bytes([b6, b7]) & 0x7FFF)],
        0x06 => {
            let mut found = vec![Target::Program(u16::from(b7 & 0x7F))];
            if b6 >> 2 != 0 {
                found.push(Target::Button(u16::from(b6 >> 2)));
            }
            found
        }
        _ => Vec::new(),
    }
}

/// A title set menu's name (3 root … 7 PTT).
fn menu_name(menu: u8) -> String {
    match menu {
        3 => "root".to_string(),
        4 => "subpicture".to_string(),
        5 => "audio".to_string(),
        6 => "angle".to_string(),
        7 => "PTT".to_string(),
        other => format!("number {other}"),
    }
}

/// What is wrong with `command`'s targets where it is; `lines`, the length of its command list (a button's one
/// command has none).
fn command_problems(command: &[u8; 8], ctx: &Ctx<'_>, lines: Option<usize>) -> Vec<String> {
    let mut problems = Vec::new();
    let within = |value: u16, most: usize| value >= 1 && usize::from(value) <= most;
    for target in targets(command) {
        let problem = match target {
            Target::Title(title) => ctx
                .disc
                .titles
                .filter(|titles| !within(title, *titles))
                .map(|titles| format!("JumpTT {title}: the disc has {titles} titles")),
            Target::VmgmPgc(pgcn) => ctx
                .disc
                .vmgm_pgcs
                .filter(|pgcs| !within(pgcn, *pgcs))
                .map(|pgcs| format!("a jump to VMGM PGC {pgcn}: the VMGM has {pgcs} PGCs")),
            Target::Pgc(pgcn) => ctx
                .link_pgcs
                .filter(|pgcs| !within(pgcn, *pgcs))
                .map(|pgcs| {
                    format!(
                        "LinkPGCN {pgcn}: the {} has {pgcs} PGCs",
                        domain_name(ctx.domain)
                    )
                }),
            Target::Program(program) => ctx.pgc.and_then(|pgc| {
                let programs = pgc.program_entry_cells.len();
                (!within(program, programs))
                    .then(|| format!("LinkPGN {program}: the PGC has {programs} programs"))
            }),
            Target::Line(line) => lines
                .filter(|lines| !within(line, *lines))
                .map(|lines| format!("Goto line {line}: the list has {lines} commands")),
            Target::Button(button) => (ctx.buttons > 0 && !within(button, ctx.buttons))
                .then(|| format!("button {button} to highlight: the menu has {}", ctx.buttons)),
            Target::VmgmMenu(menu) => vmgm_menu_problem(menu, ctx),
            Target::VtsMenu(vts, menu) => vts_menu_problem(vts, menu, ctx),
            Target::VtsTitle(vts, ttn) => vts_title_problem(vts, ttn, ctx),
        };
        problems.extend(problem);
    }
    problems
}

/// A jump or call to VMGM menu `menu`: the title menu (2) of a VMGM that has one.
fn vmgm_menu_problem(menu: u8, ctx: &Ctx<'_>) -> Option<String> {
    if menu != 2 {
        return Some(format!(
            "a jump to VMGM menu {menu}: the VMGM has only the title menu (2)"
        ));
    }
    (ctx.disc.title_menu == Some(false))
        .then(|| "a jump to the title menu: the VMGM has none".to_string())
}

/// The title set a jump into a title set goes to: `vts` (a JumpSS from the VMG), or the command's own (`None`).
fn jump_set(vts: Option<u8>, ctx: &Ctx<'_>) -> Result<Option<(String, SetJumps)>, String> {
    match vts {
        Some(vts) => {
            if ctx.sets.is_empty() {
                return Ok(None);
            }
            let set = usize::from(vts)
                .checked_sub(1)
                .and_then(|index| ctx.sets.get(index))
                .ok_or_else(|| {
                    format!(
                        "a jump to title set {vts}: the disc has {} title sets",
                        ctx.sets.len()
                    )
                })?;
            Ok(set.map(|set| (format!("title set {vts}"), set)))
        }
        None => match (ctx.set, ctx.domain) {
            (Some(set), _) => Ok(Some(("the title set".to_string(), set))),
            (None, Domain::FirstPlay | Domain::Vmgm) => {
                Err("a jump within a title set, from the VMG (no title set)".to_string())
            }
            (None, _) => Ok(None),
        },
    }
}

fn vts_menu_problem(vts: Option<u8>, menu: u8, ctx: &Ctx<'_>) -> Option<String> {
    match jump_set(vts, ctx) {
        Err(problem) => Some(problem),
        Ok(Some((name, set))) => (!set.has_menu(menu))
            .then(|| format!("a jump to {name}'s {} menu: it has none", menu_name(menu))),
        Ok(None) => None,
    }
}

fn vts_title_problem(vts: Option<u8>, ttn: u16, ctx: &Ctx<'_>) -> Option<String> {
    match jump_set(vts, ctx) {
        // A JumpSS to a menu names its set already.
        Err(_) if vts.is_some() => None,
        Err(problem) => Some(problem),
        Ok(Some((name, set))) => (ttn == 0 || usize::from(ttn) > set.titles)
            .then(|| format!("a jump to title {ttn} of {name}: it has {}", set.titles)),
        Ok(None) => None,
    }
}

fn domain_name(domain: Domain) -> &'static str {
    match domain {
        Domain::FirstPlay | Domain::Vmgm => "VMGM",
        Domain::Vtsm => "title set menu",
        Domain::Title => "title set",
    }
}

#[cfg(test)]
mod tests {
    use super::{Ctx, Disc, Domain, SetJumps, Target, command_problems, size_problem, targets};

    /// The instructions of `docs/formats/dvd-video.md` §8.1 name their targets where the table says.
    #[test]
    fn commands_name_their_targets() {
        assert_eq!(targets(&[0x30, 0x02, 0, 0, 0, 3, 0, 0]), [Target::Title(3)]);
        assert_eq!(
            targets(&[0x30, 0x06, 0, 7, 0, 0xC0, 0, 0]),
            [Target::VmgmPgc(7)]
        );
        assert_eq!(
            targets(&[0x30, 0x28, 0, 9, 0, 0xC0, 1, 2]),
            [Target::VmgmPgc(9)],
            "CallSS with a register compare"
        );
        assert_eq!(targets(&[0x20, 0x04, 0, 0, 0, 0, 0, 12]), [Target::Pgc(12)]);
        assert_eq!(
            targets(&[0x20, 0xA4, 0, 1, 0, 5, 0, 4]),
            [Target::Pgc(4)],
            "if (GPRM1 == 5) LinkPGCN 4"
        );
        assert_eq!(
            targets(&[0x20, 0x06, 0, 0, 0, 0, 3 << 2, 2]),
            [Target::Program(2), Target::Button(3)]
        );
        assert_eq!(targets(&[0x00, 0xA1, 0, 1, 0, 2, 0, 5]), [Target::Line(5)]);
        assert_eq!(targets(&[0x00, 0x03, 0, 0, 0, 0, 4, 6]), [Target::Line(6)]);
        assert!(targets(&[0x71, 0, 0, 1, 0, 5, 0, 0]).is_empty());
        assert!(targets(&[0x30, 0x06, 0, 7, 0, 0x00, 0, 0]).is_empty());
        let ctx = Ctx {
            domain: Domain::Vmgm,
            disc: Disc {
                titles: Some(2),
                vmgm_pgcs: Some(4),
                title_menu: Some(true),
            },
            link_pgcs: Some(4),
            pgc: None,
            buttons: 2,
            set: None,
            sets: &[],
        };
        assert!(command_problems(&[0x30, 0x02, 0, 0, 0, 2, 0, 0], &ctx, Some(1)).is_empty());
        let found = command_problems(&[0x30, 0x02, 0, 0, 0, 3, 0, 0], &ctx, Some(1));
        assert_eq!(found, ["JumpTT 3: the disc has 2 titles"]);
        assert_eq!(
            command_problems(&[0x20, 0x04, 0, 0, 0, 0, 0, 5], &ctx, Some(1)).len(),
            1
        );
        assert_eq!(
            command_problems(&[0x00, 0xA1, 0, 1, 0, 2, 0, 3], &ctx, Some(2)).len(),
            1
        );
        assert!(command_problems(&[0x00, 0xA1, 0, 1, 0, 2, 0, 3], &ctx, None).is_empty());
    }

    /// M6.715: jumps into a title set (its menus and titles, from the VMG or within the set), to the VMGM's title
    /// menu, and the links after a set instruction name their targets, and a target the disc lacks is a problem.
    #[test]
    fn jumps_into_title_sets_name_their_targets() {
        // JumpSS VTSM vts 1, ttn 2, root menu; CallSS VTSM PTT menu; JumpVTS_PTT 3, 1; JumpSS VMGM title menu;
        // SetHL_BTNN 2 and LinkPGCN 3.
        let jump_ss = [0x30, 0x06, 0, 2, 1, 0x83, 0, 0];
        let call_ss = [0x30, 0x08, 0, 0, 0, 0x87, 0, 0];
        let jump_ptt = [0x30, 0x05, 0, 1, 0, 3, 0, 0];
        let title_menu = [0x30, 0x06, 0, 0, 0, 0x42, 0, 0];
        let set_link = [0x56, 0x04, 0, 0, 0x08, 0, 0, 3];
        assert_eq!(
            targets(&jump_ss),
            [Target::VtsMenu(Some(1), 3), Target::VtsTitle(Some(1), 2)]
        );
        assert_eq!(targets(&call_ss), [Target::VtsMenu(None, 7)]);
        assert_eq!(targets(&jump_ptt), [Target::VtsTitle(None, 3)]);
        assert_eq!(targets(&title_menu), [Target::VmgmMenu(2)]);
        assert_eq!(targets(&set_link), [Target::Pgc(3)]);
        // A comparing Set has no link.
        assert!(targets(&[0x71, 0x24, 0, 1, 0, 5, 0, 3]).is_empty());

        // Title set 1: two titles, a root menu; title set 2 not read.
        let one = SetJumps {
            titles: 2,
            menus: 1 << 3,
        };
        let sets = [Some(one), None];
        let vmg = Ctx {
            domain: Domain::Vmgm,
            disc: Disc {
                titles: Some(2),
                vmgm_pgcs: Some(1),
                title_menu: Some(false),
            },
            link_pgcs: Some(1),
            pgc: None,
            buttons: 0,
            set: None,
            sets: &sets,
        };
        assert!(command_problems(&jump_ss, &vmg, None).is_empty());
        assert_eq!(
            command_problems(&[0x30, 0x06, 0, 3, 1, 0x84, 0, 0], &vmg, None),
            [
                "a jump to title set 1's subpicture menu: it has none",
                "a jump to title 3 of title set 1: it has 2"
            ]
        );
        assert_eq!(
            command_problems(&[0x30, 0x06, 0, 1, 3, 0x83, 0, 0], &vmg, None),
            ["a jump to title set 3: the disc has 2 title sets"]
        );
        assert!(command_problems(&[0x30, 0x06, 0, 1, 2, 0x83, 0, 0], &vmg, None).is_empty());
        assert_eq!(
            command_problems(&title_menu, &vmg, None),
            ["a jump to the title menu: the VMGM has none"]
        );
        assert_eq!(command_problems(&jump_ptt, &vmg, None).len(), 1);
        let title = Ctx {
            domain: Domain::Title,
            set: Some(one),
            sets: &[],
            ..vmg
        };
        assert_eq!(
            command_problems(&call_ss, &title, None),
            ["a jump to the title set's PTT menu: it has none"]
        );
        assert_eq!(
            command_problems(&jump_ptt, &title, None),
            ["a jump to title 3 of the title set: it has 2"]
        );
        assert!(command_problems(&[0x30, 0x08, 0, 0, 0, 0x83, 0, 0], &title, None).is_empty());
    }

    #[test]
    fn an_ifo_shorter_than_its_header_says_is_truncated() {
        let mut data = vec![0u8; 2048 * 3];
        data[0x1C..0x20].copy_from_slice(&2u32.to_be_bytes());
        assert_eq!(size_problem(&data), None);
        assert_eq!(
            size_problem(&data[..4096]).map(|found| found.0),
            Some("truncated")
        );
        assert_eq!(
            size_problem(&data[..10]).map(|found| found.0),
            Some("truncated")
        );
        data.extend([0; 2048]);
        assert_eq!(size_problem(&data).map(|found| found.0), Some("size"));
    }
}
