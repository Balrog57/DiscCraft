//! Loading a VIDEO_TS folder into a compact navigation model.

use std::convert::TryFrom;
use std::path::Path;

use disccraft_ifo::MenuPgc;
use disccraft_ifo::Pgc;
use disccraft_ifo::ROOT_MENU;
use disccraft_ifo::TitleEntry;
use disccraft_ifo::VmCommand;
use disccraft_ifo::Vmgi;
use disccraft_ifo::VtsMenus;
use disccraft_ifo::Vtsi;
use disccraft_ifo::read_vmgi;
use disccraft_ifo::read_vtsi;
use disccraft_psmux::mux::hli::read_hli;

use crate::VmError;
use crate::files::DiscFiles;
use crate::invalid;

/// Eight-byte DVD VM command.
pub type Cmd = [u8; 8];

const SECTOR_SIZE: usize = 2048;
const MAX_FILE_BYTES: u64 = 1_073_741_824;
const PCI_DATA_OFFSET: usize = 45;
const PCI_DATA_LEN: usize = 979;

/// One menu button as needed by the VM simulator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonModel {
    /// Command executed when the button is selected.
    pub command: Cmd,
    /// Up adjacent button, 1-based.
    pub up: u8,
    /// Down adjacent button, 1-based.
    pub down: u8,
    /// Left adjacent button, 1-based.
    pub left: u8,
    /// Right adjacent button, 1-based.
    pub right: u8,
    /// Whether highlighting the button already activates it.
    pub auto_action: bool,
}

/// M6.718: a cell command of a PGC (another tool's disc: DiscCraft writes none), which runs when its cell has played.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellCommand {
    /// The program (chapter) the cell belongs to, from 1.
    pub chapter: u16,
    /// The command.
    pub command: Cmd,
}

/// One menu PGC (of the VMGM, or of a title set's menus) as needed by the VM simulator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuPgcModel {
    /// Pre commands.
    pub pre: Vec<Cmd>,
    /// Post commands.
    pub post: Vec<Cmd>,
    /// Whether this PGC has at least one cell.
    pub has_cells: bool,
    /// Highlight buttons, in button-number order.
    pub buttons: Vec<ButtonModel>,
    /// Default button, 1-based; `0` means none.
    pub default_button: u8,
    /// Prohibited user operations while the menu is shown (UOP0 is bit 0).
    pub prohibited_ops: u32,
    /// M6.718: the cell commands, in cell order: they run when the menu's cells have played, before its post commands.
    pub cell_commands: Vec<CellCommand>,
}

/// One title as needed by the VM simulator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleModel {
    /// Title pre commands.
    pub pre: Vec<Cmd>,
    /// Title post commands.
    pub post: Vec<Cmd>,
    /// Number of chapters / programs.
    pub chapters: u16,
    /// Pre commands of the title set's root menu's entry PGC (what the MENU key runs); empty when there is none. A disc
    /// whose title sets have menus of their own ([`DiscModel::title_sets`]) runs that menu instead.
    pub menu_remote: Vec<Cmd>,
    /// Prohibited user operations while the title plays (UOP0 is bit 0).
    pub prohibited_ops: u32,
    /// M6.718: the cell commands of the title's PGC, in cell order: when the title plays to its end, those of the cells
    /// from the current chapter on run, each as its cell ends, then the post commands.
    pub cell_commands: Vec<CellCommand>,
}

/// Navigation model for one VIDEO_TS folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscModel {
    /// VMGM PGCN of the title menu (the remote's Title key), if the disc has one.
    pub title_menu: Option<u16>,
    /// First play pre commands.
    pub first_play: Vec<Cmd>,
    /// VMGM menu PGCs, indexed by `PGCN - 1`.
    pub vmgm: Vec<MenuPgcModel>,
    /// Titles, indexed by `title - 1`.
    pub titles: Vec<TitleModel>,
    /// M13.16: the parental blocks and the masks that choose in them; `None` on a disc without one.
    pub parental: Option<ParentalModel>,
    /// Each title set's titles, indexed by `VTS - 1` (M6.842), and (M6.715) its menus (VTSM) on a disc whose title sets
    /// have menus of their own (another tool's: Encore puts its menus there, with their cells in `VTS_xx_0.VOB`). No
    /// set has menus here on a disc whose title sets have only a command-only root menu (DiscCraft's, which keeps every
    /// menu in the VMGM): there the MENU key runs [`TitleModel::menu_remote`].
    pub title_sets: Vec<TitleSetModel>,
}

/// A title set's titles and menus (M6.715, [`DiscModel::title_sets`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TitleSetModel {
    /// The disc's title number of each of the set's titles, by VTS title number (`titles[vts_ttn - 1]`).
    pub titles: Vec<u8>,
    /// The set's menu PGCs (VTSM), indexed by `PGCN - 1`; empty when it has no menus.
    pub menus: Vec<MenuPgcModel>,
    /// The entry PGC of each menu the set has: `(menu, PGCN)`, menu 3 the root menu, 4 subpicture, 5 audio, 6 angle,
    /// 7 PTT (chapter) menu.
    pub entries: Vec<(u8, u16)>,
}

impl TitleSetModel {
    /// The entry PGCN of menu `menu` (3 root … 7 PTT), when the set has that menu.
    #[must_use]
    pub fn entry(&self, menu: u8) -> Option<u16> {
        self.entries
            .iter()
            .find(|(id, _)| *id == menu)
            .map(|(_, pgcn)| *pgcn)
    }

    /// The set's root menu's entry PGCN (what the MENU key calls during its titles).
    #[must_use]
    pub fn root(&self) -> Option<u16> {
        self.entry(ROOT_MENU)
    }
}

/// A disc's parental management (M13.16): the VMG_PTL_MAIT's masks and each title's parental block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParentalModel {
    /// The countries the masks are for (ISO 3166 alpha-2, as SPRM12 holds a player's).
    pub countries: Vec<[u8; 2]>,
    /// `levels[l - 1]`: parental level `l`'s mask for the VMG, then title set 1, 2, ….
    pub levels: [Vec<u16>; 8],
    /// Each title's (indexed by `title - 1`) title set and the parental IDs of its parental block's PGCs, in block
    /// order (empty: a title of one PGC).
    pub titles: Vec<(u8, Vec<u16>)>,
}

impl DiscModel {
    /// Which of title `title`'s PGCs (0 = the first) a player plays at parental level `level` (SPRM13: 1 to 8, 15
    /// none set) in country `country` (SPRM12: two ASCII letters): its only one; in a parental block the first whose
    /// parental ID shares a bit with the mask the disc gives that level and the title's set (US7451453B1; a player
    /// that cannot look a mask up, with no level or a country the disc does not list, the first). `None` when none
    /// does: the player stops.
    #[must_use]
    pub fn title_variant(&self, title: u8, level: u16, country: u16) -> Option<usize> {
        let Some(parental) = &self.parental else {
            return Some(0);
        };
        let Some((vts, ids)) = parental.titles.get(usize::from(title).checked_sub(1)?) else {
            return Some(0);
        };
        if ids.is_empty() {
            return Some(0);
        }
        let code = country.to_be_bytes();
        let mask = usize::from(level)
            .checked_sub(1)
            .and_then(|index| parental.levels.get(index))
            .filter(|_| parental.countries.contains(&code))
            .and_then(|masks| masks.get(usize::from(*vts)).copied());
        match mask {
            None => Some(0),
            Some(mask) => ids.iter().position(|id| id & mask != 0),
        }
    }
}

/// Load a VIDEO_TS folder into a [`DiscModel`].
pub fn load_video_ts(dir: &Path) -> Result<DiscModel, VmError> {
    load_video_ts_from(&DiscFiles::folder(dir))
}

/// [`load_video_ts`] from `files`, the `VIDEO_TS` folder's files (of a folder or of a disc image, M6.631).
///
/// # Errors
///
/// As [`load_video_ts`].
pub fn load_video_ts_from(files: &DiscFiles) -> Result<DiscModel, VmError> {
    let dir = files;
    let vmgi = read_vmgi_file(dir)?;
    let first_play = commands_from(&vmgi.first_play.pre);
    let vmgm = load_vmgm(dir, &vmgi)?;
    let titles = load_titles(dir, &vmgi)?;
    let parental = match &vmgi.parental {
        Some(table) => Some(ParentalModel {
            countries: table.countries.clone(),
            levels: table.levels.clone(),
            titles: vmgi
                .titles
                .iter()
                .map(|entry| Ok((entry.vts, title_parental_ids(dir, entry)?)))
                .collect::<Result<Vec<_>, VmError>>()?,
        }),
        None => None,
    };

    let title_menu = vmgi.menus.as_ref().and_then(|menus| {
        let index = menus.pgcs.iter().position(|menu| menu.title_menu)?;
        u16::try_from(index.checked_add(1)?).ok()
    });
    let title_sets = load_title_sets(dir, &vmgi)?;

    Ok(DiscModel {
        title_menu,
        first_play,
        vmgm,
        titles,
        parental,
        title_sets,
    })
}

/// Each title set's titles, and its menus when one of the sets has menus of its own ([`DiscModel::title_sets`]).
fn load_title_sets(dir: &DiscFiles, vmgi: &Vmgi) -> Result<Vec<TitleSetModel>, VmError> {
    let mut sets = Vec::with_capacity(usize::from(vmgi.vts_count));
    let mut own = false;
    for vts in 1..=vmgi.vts_count {
        let data = dir.read(&format!("VTS_{vts:02}_0.IFO"), MAX_FILE_BYTES)?;
        let vtsi = read_vtsi(&data).map_err(|e| VmError::Ifo(e.0))?;
        own |= vtsi.menus.as_ref().is_some_and(has_own_menus);
        sets.push((vts, vtsi.menus));
    }
    let mut out = Vec::with_capacity(sets.len());
    for (vts, menus) in sets {
        let mut titles: Vec<(u8, u8)> = vmgi
            .titles
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.vts == vts)
            .filter_map(|(index, entry)| {
                Some((entry.vts_ttn, u8::try_from(index.checked_add(1)?).ok()?))
            })
            .collect();
        titles.sort_unstable();
        let mut set = TitleSetModel {
            titles: titles.into_iter().map(|(_, title)| title).collect(),
            ..TitleSetModel::default()
        };
        if !own {
            out.push(set);
            continue;
        }
        let vob = format!("VTS_{vts:02}_0.VOB");
        for (index, menu) in menus.iter().flat_map(|menus| &menus.pgcs).enumerate() {
            set.menus.push(load_menu_pgc(dir, &menu.pgc, &vob)?);
            let pgcn = index
                .checked_add(1)
                .and_then(|pgcn| u16::try_from(pgcn).ok())
                .ok_or_else(|| invalid("too many title set menu PGCs"))?;
            if let Some(id) = menu.entry
                && set.entry(id).is_none()
            {
                set.entries.push((id, pgcn));
            }
        }
        out.push(set);
    }
    Ok(out)
}

/// Whether a title set's menus are more than DiscCraft's one command-only root menu: a menu VOBS, more PGCs, or no
/// root menu.
fn has_own_menus(menus: &VtsMenus) -> bool {
    menus.vobs_sectors > 0 || menus.pgcs.len() > 1 || menus.root().is_none()
}

fn read_vmgi_file(dir: &DiscFiles) -> Result<Vmgi, VmError> {
    let data = dir.read("VIDEO_TS.IFO", MAX_FILE_BYTES)?;
    read_vmgi(&data).map_err(|e| VmError::Ifo(e.0))
}

fn load_vmgm(dir: &DiscFiles, vmgi: &Vmgi) -> Result<Vec<MenuPgcModel>, VmError> {
    let Some(menus) = vmgi.menus.as_ref() else {
        return Ok(Vec::new());
    };

    let mut out = Vec::new();
    for menu in &menus.pgcs {
        out.push(load_vmgm_pgc(dir, menu)?);
    }
    Ok(out)
}

fn load_vmgm_pgc(dir: &DiscFiles, menu: &MenuPgc) -> Result<MenuPgcModel, VmError> {
    load_menu_pgc(dir, &menu.pgc, "VIDEO_TS.VOB")
}

/// A menu PGC whose cells are in the menu VOBS `vob` (`VIDEO_TS.VOB`, or a title set's `VTS_xx_0.VOB`).
fn load_menu_pgc(dir: &DiscFiles, pgc: &Pgc, vob: &str) -> Result<MenuPgcModel, VmError> {
    let has_cells = !pgc.cells.is_empty();

    let (buttons, default_button) = if has_cells {
        load_buttons(dir, pgc, vob)?
    } else {
        (Vec::new(), 0)
    };

    Ok(MenuPgcModel {
        pre: commands_from(&pgc.pre),
        post: commands_from(&pgc.post),
        has_cells,
        buttons,
        default_button,
        prohibited_ops: pgc.prohibited_ops,
        cell_commands: cell_commands(pgc),
    })
}

fn load_buttons(dir: &DiscFiles, pgc: &Pgc, vob: &str) -> Result<(Vec<ButtonModel>, u8), VmError> {
    let cell = pgc
        .cells
        .first()
        .ok_or_else(|| invalid("menu PGC has no cells"))?;

    let sector = read_sector(dir, vob, cell.first_sector)?;
    validate_nav(&sector)?;

    let pci = sector
        .get(PCI_DATA_OFFSET..PCI_DATA_OFFSET + PCI_DATA_LEN)
        .ok_or_else(|| invalid("PCI data out of range"))?;

    let hli = read_hli(pci).map_err(|_| invalid("HLI error"))?;
    let Some(hli) = hli else {
        return Ok((Vec::new(), 0));
    };

    let mut buttons = Vec::new();
    for button in &hli.buttons {
        buttons.push(ButtonModel {
            command: button.command,
            up: button.up,
            down: button.down,
            left: button.left,
            right: button.right,
            auto_action: button.auto_action,
        });
    }

    let default_button = hli.default_button;
    if default_button != 0 && usize::from(default_button) > buttons.len() {
        return Err(invalid("default button out of range"));
    }

    Ok((buttons, default_button))
}

fn validate_nav(sector: &[u8]) -> Result<(), VmError> {
    let pack = sector
        .get(0..4)
        .ok_or_else(|| invalid("NAV pack too short"))?;
    if pack != [0x00, 0x00, 0x01, 0xBA] {
        return Err(invalid("bad NAV pack header"));
    }

    let pci = sector
        .get(38..42)
        .ok_or_else(|| invalid("NAV pack too short"))?;
    if pci != [0x00, 0x00, 0x01, 0xBF] {
        return Err(invalid("bad PCI packet header"));
    }

    let sub = sector
        .get(44)
        .copied()
        .ok_or_else(|| invalid("NAV pack too short"))?;
    if sub != 0x00 {
        return Err(invalid("bad PCI sub stream"));
    }

    Ok(())
}

fn load_titles(dir: &DiscFiles, vmgi: &Vmgi) -> Result<Vec<TitleModel>, VmError> {
    let mut out = Vec::new();
    for entry in &vmgi.titles {
        out.push(load_title(dir, entry)?);
    }
    Ok(out)
}

fn load_title(dir: &DiscFiles, entry: &TitleEntry) -> Result<TitleModel, VmError> {
    let vts = entry.vts;
    if vts == 0 || vts > 99 {
        return Err(invalid("VTS number out of range"));
    }

    let name = format!("VTS_{vts:02}_0.IFO");
    let data = dir.read(&name, MAX_FILE_BYTES)?;
    let vtsi: Vtsi = read_vtsi(&data).map_err(|e| VmError::Ifo(e.0))?;
    // A title set holds one entry PGC per VTS title: the master timeline, then its chapter playlists.
    let pgc = vtsi
        .title_pgc(entry.vts_ttn)
        .ok_or_else(|| invalid("VTS title number out of range"))?;

    let chapters =
        u16::try_from(pgc.program_entry_cells.len()).map_err(|_| invalid("too many chapters"))?;

    Ok(TitleModel {
        pre: commands_from(&pgc.pre),
        post: commands_from(&pgc.post),
        chapters,
        menu_remote: vtsi
            .menus
            .as_ref()
            .and_then(|menus| menus.root())
            .map(|root| commands_from(&root.pre))
            .unwrap_or_default(),
        prohibited_ops: pgc.prohibited_ops,
        cell_commands: cell_commands(pgc),
    })
}

/// M6.718: the cell commands of `pgc`'s cells (C_PBI byte 3, a number from 1 into its cell commands), with the program
/// each cell belongs to. A number past the cell commands is left out (the disc check reports it).
pub(crate) fn cell_commands(pgc: &Pgc) -> Vec<CellCommand> {
    pgc.cells
        .iter()
        .enumerate()
        .filter_map(|(index, cell)| {
            let command = pgc
                .cell_commands
                .get(usize::from(cell.command).checked_sub(1)?)?;
            let number = index.saturating_add(1);
            let programs = pgc
                .program_entry_cells
                .iter()
                .filter(|&&entry| usize::from(entry) <= number)
                .count();
            Some(CellCommand {
                chapter: u16::try_from(programs.max(1)).unwrap_or(u16::MAX),
                command: command.0,
            })
        })
        .collect()
}

/// The parental IDs of title `entry`'s parental block's PGCs, in block order; empty when it has one PGC.
fn title_parental_ids(dir: &DiscFiles, entry: &TitleEntry) -> Result<Vec<u16>, VmError> {
    let data = dir.read(&format!("VTS_{:02}_0.IFO", entry.vts), MAX_FILE_BYTES)?;
    let vtsi: Vtsi = read_vtsi(&data).map_err(|e| VmError::Ifo(e.0))?;
    Ok(vtsi
        .title_pgcs(entry.vts_ttn)
        .filter(|(_, _, category)| category.block.is_some())
        .map(|(_, _, category)| category.parental_id)
        .collect())
}

fn commands_from(cmds: &[VmCommand]) -> Vec<Cmd> {
    cmds.iter().map(|cmd| cmd.0).collect()
}

fn read_sector(files: &DiscFiles, name: &str, sector: u32) -> Result<Vec<u8>, VmError> {
    let offset = u64::from(sector)
        .checked_mul(SECTOR_SIZE as u64)
        .ok_or_else(|| invalid("sector offset overflow"))?;
    let data = files.read_at(name, offset, SECTOR_SIZE)?;
    if data.len() < SECTOR_SIZE {
        return Err(invalid("sector beyond end of file"));
    }
    Ok(data)
}
