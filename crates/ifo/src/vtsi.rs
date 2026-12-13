use crate::IfoError;
use crate::attr::{AudioAttr, VideoAttr};
use crate::bytes::{Reader, SECTOR, Writer, u32_from_usize};
use crate::menu;
use crate::pgc::{self, Cell, Pgc};
use crate::vtsm::{VtsMenus, read_vtsm_pgci_ut, write_vtsm_pgci_ut};

/// Where the VTSI_MAT DiscCraft writes ends (its end address 0x3FF): after its last field.
const VTSI_MAT_END: usize = 0x400;
/// The largest end address of a VTSI_MAT: the end of its sector (Encore's, 0x7FF), where the first table may start.
const VTSI_MAT_MAX_END: u32 = 0x7FF;
/// The most titles (entry PGCs) in one title set.
const MAX_VTS_TITLES: usize = 99;

/// VTS information for one title set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vtsi {
    /// Title video attributes.
    pub video: VideoAttr,
    /// Title audio attributes.
    pub audio: Vec<AudioAttr>,
    /// The title PGCs: PGC `n` is the entry PGC of VTS title `n` (VTS_TTN). The first is the master timeline; the
    /// others are chapter playlists that list the same cells in another order. With `categories`, a title can have
    /// several, a parental block.
    pub pgcs: Vec<Pgc>,
    /// M13.16: each PGC's category (its VTS title, its place in a parental block and its parental ID field), in
    /// PGC order; empty: PGC `n` is the only PGC of VTS title `n`, in no block.
    pub categories: Vec<PgcCategory>,
    /// Sector count of the title VOBS.
    pub title_vobs_sectors: u32,
    /// One VTS_TMAP per PGC, in PGC order.
    pub tmaps: Vec<TimeMap>,
    /// Relative start sector of every VOBU in the title VOBS.
    pub vobu_starts: Vec<u32>,
    /// Subpicture (subtitle) streams: optional ISO 639-1 language each (max 32).
    pub subpictures: Vec<Option<[u8; 2]>>,
    /// The title set's menus (VTSM): DiscCraft's one command-only root menu, which the remote's MENU key calls during
    /// the title ([`VtsMenus::command_root`]), or another tool's menus with their menu VOBS (M6.714).
    pub menus: Option<VtsMenus>,
}

/// One VTS_TMAP: the VOBU that contains every multiple of `unit` seconds of a PGC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeMap {
    /// Time unit in seconds (at least 1; 0 only in a map without entries, as another tool may write one).
    pub unit: u8,
    /// Relative start sector of the VOBU at `(i + 1) * unit` seconds.
    pub entries: Vec<u32>,
}

/// Where a PGC is in a parental block (block mode, M13.16).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockPlace {
    /// The block's first PGC (block mode 01b).
    First,
    /// Between the first and the last (10b).
    Middle,
    /// The block's last PGC (11b).
    Last,
}

/// A title PGC's category in the VTS_PGCITI (M13.16): from the top bit, 1 (an entry PGC), the VTS title number (7
/// bits), the block mode (2 bits: 00b in no block, 01b first, 10b middle, 11b last), the block type (2 bits: 01b a
/// parental block), 4 reserved bits, and the parental ID field (16 bits). Public sources: MPUCoder's ifo_vts page
/// (the entry bit, the title number and the mask in the last two bytes), JP2001312880A (the block mode, the block
/// type and the parental ID field's bits).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PgcCategory {
    /// The VTS title (VTS_TTN) the PGC plays.
    pub title: u8,
    /// Its place in a parental block; `None` in no block.
    pub block: Option<BlockPlace>,
    /// The parental IDs it is played for: a player plays the first PGC of the block whose field shares a bit with
    /// the mask its parental level has in the VMG_PTL_MAIT (US7451453B1). 0 outside a block.
    pub parental_id: u16,
}

impl PgcCategory {
    /// The category of a title's only PGC.
    #[must_use]
    pub fn single(title: u8) -> Self {
        Self {
            title,
            block: None,
            parental_id: 0,
        }
    }

    fn word(self) -> u32 {
        let mode = match self.block {
            None => 0,
            Some(BlockPlace::First) => 1,
            Some(BlockPlace::Middle) => 2,
            Some(BlockPlace::Last) => 3,
        };
        0x8000_0000
            | (u32::from(self.title & 0x7F) << 24)
            | (mode << 22)
            | (u32::from(self.block.is_some()) << 20)
            | u32::from(self.parental_id)
    }

    fn from_word(word: u32) -> Result<Self, IfoError> {
        if word & 0x8000_0000 == 0 || word & 0x000F_0000 != 0 {
            return Err(IfoError("bad PGC category".to_string()));
        }
        let title = u8::try_from((word >> 24) & 0x7F).unwrap_or(0);
        let block = match ((word >> 22) & 3, (word >> 20) & 3) {
            (0, 0) => None,
            (1, 1) => Some(BlockPlace::First),
            (2, 1) => Some(BlockPlace::Middle),
            (3, 1) => Some(BlockPlace::Last),
            _ => return Err(IfoError("bad PGC block".to_string())),
        };
        let parental_id = u16::try_from(word & 0xFFFF).unwrap_or(0);
        if block.is_none() && parental_id != 0 {
            return Err(IfoError(
                "a parental ID outside a parental block".to_string(),
            ));
        }
        Ok(Self {
            title,
            block,
            parental_id,
        })
    }
}

impl Vtsi {
    /// The category of PGC `index` (zero-based).
    #[must_use]
    pub fn category(&self, index: usize) -> PgcCategory {
        self.categories.get(index).copied().unwrap_or_else(|| {
            PgcCategory::single(u8::try_from(index.saturating_add(1)).unwrap_or(u8::MAX))
        })
    }

    /// The PGCs of VTS title `ttn` (one-based), each with its index: its only one, or its parental block's.
    pub fn title_pgcs(&self, ttn: u8) -> impl Iterator<Item = (usize, &Pgc, PgcCategory)> {
        self.pgcs
            .iter()
            .enumerate()
            .map(|(index, pgc)| (index, pgc, self.category(index)))
            .filter(move |(_, _, category)| category.title == ttn)
    }

    /// The entry PGC of VTS title `ttn` (one-based): the first of a parental block.
    pub fn title_pgc(&self, ttn: u8) -> Option<&Pgc> {
        self.title_pgcs(ttn).next().map(|(_, pgc, _)| pgc)
    }

    /// Each VTS title's first PGC number (PGCN) and chapter count, in title order (what the VTS_PTT_SRPT lists).
    fn ptt_titles(&self) -> Result<Vec<(u16, usize)>, IfoError> {
        check_categories(self)?;
        let titles = (0..self.pgcs.len())
            .map(|index| self.category(index).title)
            .max()
            .unwrap_or(0);
        (1..=titles)
            .map(|title| {
                let (index, pgc, _) = self
                    .title_pgcs(title)
                    .next()
                    .ok_or_else(|| IfoError("a VTS title without a PGC".to_string()))?;
                let pgcn = u16::try_from(index.saturating_add(1))
                    .map_err(|_| IfoError("too many PGCs".to_string()))?;
                Ok((pgcn, pgc.program_entry_cells.len()))
            })
            .collect()
    }

    /// Every distinct cell of the title VOBS (the VTS_C_ADT list), sorted by VOB id and cell id.
    pub fn address_cells(&self) -> Vec<Cell> {
        address_cells(&self.pgcs)
    }
}

/// The distinct cells of `pgcs`, sorted by VOB id and cell id (a cell shared by several PGCs is listed once).
fn address_cells(pgcs: &[Pgc]) -> Vec<Cell> {
    let mut cells: Vec<Cell> = pgcs
        .iter()
        .flat_map(|pgc| pgc.cells.iter().copied())
        .collect();
    cells.sort_by_key(|c| (c.vob_id, c.cell_id));
    cells.dedup_by_key(|c| (c.vob_id, c.cell_id));
    cells
}

/// Whether `v`'s categories make sense: one per PGC (or none); the titles numbered from 1 in PGC order, each one PGC
/// in no block or a parental block (first, middle ones, last) whose PGCs have the same chapters and each a parental
/// ID.
fn check_categories(v: &Vtsi) -> Result<(), IfoError> {
    if v.categories.is_empty() {
        return Ok(());
    }
    if v.categories.len() != v.pgcs.len() {
        return Err(IfoError("one category per PGC is required".to_string()));
    }
    let mut expected_title = 1u8;
    let mut open_block: Option<(u8, usize)> = None;
    for (index, category) in v.categories.iter().enumerate() {
        let chapters = v
            .pgcs
            .get(index)
            .map_or(0, |pgc| pgc.program_entry_cells.len());
        match (open_block, category.block) {
            (None, None | Some(BlockPlace::First)) => {
                if category.title != expected_title {
                    return Err(IfoError("VTS titles out of order".to_string()));
                }
                expected_title = expected_title.saturating_add(1);
                if category.block.is_some() {
                    open_block = Some((category.title, chapters));
                }
            }
            (Some((title, block_chapters)), Some(BlockPlace::Middle | BlockPlace::Last)) => {
                if category.title != title || chapters != block_chapters {
                    return Err(IfoError("a parental block's PGCs differ".to_string()));
                }
                if category.block == Some(BlockPlace::Last) {
                    open_block = None;
                }
            }
            _ => return Err(IfoError("a parental block out of order".to_string())),
        }
        if category.block.is_some() != (category.parental_id != 0) {
            return Err(IfoError(
                "a parental ID is for the PGCs of a parental block, each of which has one"
                    .to_string(),
            ));
        }
    }
    if open_block.is_some() {
        return Err(IfoError(
            "a parental block without its last PGC".to_string(),
        ));
    }
    Ok(())
}

/// Write a VTSI file according to the M2 layout.
pub fn write_vtsi(v: &Vtsi) -> Result<Vec<u8>, IfoError> {
    validate_vtsi(v)?;

    let mut w = Writer::new();
    w.put_slice(0x000, b"DVDVIDEO-VTS");
    w.put_u16(0x020, 0x0011);
    w.put_u32(0x022, 0);
    w.put_u32(0x080, 0x3FF);
    w.put_u32(0x0C0, 0);
    w.put_u32(0x0D0, 0);
    w.put_u32(0x0D8, 0);
    w.put_u32(0x0DC, 0);

    // The menus of the title set are made by DiscCraft at full size, whatever the title's own picture size is.
    // (MPEG-2 also when the title is MPEG-1.)
    let menu_video = VideoAttr {
        resolution: crate::Resolution::Full,
        mpeg1: false,
        ..v.video
    };
    w.put_slice(0x100, &menu_video.to_bytes());
    w.put_slice(0x200, &v.video.to_bytes());

    w.put_u16(
        0x202,
        u16::try_from(v.audio.len()).map_err(|_| IfoError("too many audio streams".to_string()))?,
    );
    for (i, a) in v.audio.iter().enumerate() {
        let attr_off = 0x204 + i * 8;
        w.put_slice(attr_off, &a.to_bytes());
    }
    w.put_u16(
        0x254,
        u16::try_from(v.subpictures.len())
            .map_err(|_| IfoError("too many subpicture streams".to_string()))?,
    );
    for (i, lang) in v.subpictures.iter().enumerate() {
        let attr_off = 0x256 + i * 6;
        if let Some(code) = lang {
            w.put_u8(attr_off, 0x01); // coding 0 (2-bit RLE), language type 1 (present)
            w.put_slice(attr_off + 2, code);
        }
    }

    w.pad_to_sector();

    let ptt_ptr = w.len() / SECTOR;
    write_ptt_srpt(&mut w, v)?;
    w.pad_to_sector();

    let pgciti_ptr = w.len() / SECTOR;
    write_pgciti(&mut w, v)?;
    w.pad_to_sector();

    if let Some(menus) = &v.menus {
        let pgci_ut_ptr = w.len() / SECTOR;
        write_vtsm_pgci_ut(&mut w, menus)?;
        w.pad_to_sector();
        w.put_u32(0x0D0, u32_from_usize(pgci_ut_ptr)?);
    }

    let tmapti_ptr = w.len() / SECTOR;
    write_tmapti(&mut w, v)?;
    w.pad_to_sector();

    // A menu VOBS's cell addresses and VOBU map (another tool's menus; DiscCraft's root menu has none), where Encore
    // puts them: after the time maps.
    let menu_vobs = match &v.menus {
        Some(menus) if menus.vobs_sectors > 0 => {
            let c_adt_ptr = w.len() / SECTOR;
            menu::write_c_adt(&mut w, &menus.cells)?;
            w.pad_to_sector();
            let vobu_ptr = w.len() / SECTOR;
            menu::write_vobu_admap(&mut w, &menus.vobu_starts)?;
            w.pad_to_sector();
            w.put_u32(0x0D8, u32_from_usize(c_adt_ptr)?);
            w.put_u32(0x0DC, u32_from_usize(vobu_ptr)?);
            menus.vobs_sectors
        }
        _ => 0,
    };

    let cadt_ptr = w.len() / SECTOR;
    write_c_adt(&mut w, v)?;
    w.pad_to_sector();

    let vobu_ptr = w.len() / SECTOR;
    write_vobu_admap(&mut w, v)?;
    w.pad_to_sector();

    let ifo_sectors = w.len() / SECTOR;
    let title_vobs = usize::try_from(v.title_vobs_sectors)
        .map_err(|_| IfoError("title VOBS sector count too large".to_string()))?;
    let menu_vobs = usize::try_from(menu_vobs)
        .map_err(|_| IfoError("menu VOBS sector count too large".to_string()))?;
    // The title VOBS starts after the IFO and the menu VOBS; the set ends with the BUP after the gap.
    let title_start = ifo_sectors
        .checked_add(menu_vobs)
        .ok_or_else(|| IfoError("title set size overflow".to_string()))?;
    let last_title_set = title_start
        .checked_add(title_vobs)
        .and_then(|x| x.checked_add(ifo_sectors))
        .and_then(|x| x.checked_add(crate::BUP_GAP_SECTORS as usize))
        .and_then(|x| x.checked_sub(1))
        .ok_or_else(|| IfoError("title set size overflow".to_string()))?;

    if menu_vobs > 0 {
        w.put_u32(0x0C0, u32_from_usize(ifo_sectors)?);
    }
    w.put_u32(0x00C, u32_from_usize(last_title_set)?);
    w.put_u32(
        0x01C,
        u32_from_usize(
            ifo_sectors
                .checked_sub(1)
                .ok_or_else(|| IfoError("empty IFO".to_string()))?,
        )?,
    );
    w.put_u32(0x0C4, u32_from_usize(title_start)?);
    w.put_u32(0x0C8, u32_from_usize(ptt_ptr)?);
    w.put_u32(0x0CC, u32_from_usize(pgciti_ptr)?);
    w.put_u32(0x0D4, u32_from_usize(tmapti_ptr)?);
    w.put_u32(0x0E0, u32_from_usize(cadt_ptr)?);
    w.put_u32(0x0E4, u32_from_usize(vobu_ptr)?);

    Ok(w.into_bytes())
}

/// Read a VTSI file and reconstruct the M2 model.
pub fn read_vtsi(data: &[u8]) -> Result<Vtsi, IfoError> {
    let r = Reader::new(data);
    if data.len() < SECTOR || !data.len().is_multiple_of(SECTOR) {
        return Err(IfoError("VTSI length must be whole sectors".to_string()));
    }
    if r.slice(0, 12)? != b"DVDVIDEO-VTS" {
        return Err(IfoError("bad VTSI magic".to_string()));
    }
    if r.u16(0x020)? != 0x0011 {
        return Err(IfoError("bad VTSI version".to_string()));
    }
    // The VTSI_MAT's end address: after its last field (0x3FF, as DiscCraft writes it) up to the end of its sector
    // (Encore: 0x7FF), where the first table may start.
    let mat_end = r.u32(0x080)?;
    if !(u32_from_usize(VTSI_MAT_END - 1)?..=VTSI_MAT_MAX_END).contains(&mat_end) {
        return Err(IfoError("bad VTSI_MAT end address".to_string()));
    }
    // The VTS category: 0 unspecified, 1 karaoke (M6.719: another tool's karaoke title set reads).
    if r.u32(0x022)? > 1 {
        return Err(IfoError("bad VTS category".to_string()));
    }

    let ifo_sectors = data.len() / SECTOR;
    let expected_last_vtsi = u32_from_usize(
        ifo_sectors
            .checked_sub(1)
            .ok_or_else(|| IfoError("empty IFO".to_string()))?,
    )?;
    if r.u32(0x01C)? != expected_last_vtsi {
        return Err(IfoError("bad VTSI last sector".to_string()));
    }

    let (menu_vobs, title_start) = read_vobs_starts(&r, ifo_sectors)?;

    let video = read_video(&r)?;
    let audio = read_audio(&r)?;
    let subpictures = read_subpicture_attrs(&r)?;

    let ptt_ptr = r.u32(0x0C8)?;
    let pgciti_ptr = r.u32(0x0CC)?;
    let tmapti_ptr = r.u32(0x0D4)?;
    let cadt_ptr = r.u32(0x0E0)?;
    let vobu_ptr = r.u32(0x0E4)?;

    let (pgcs, categories) = read_pgciti(&r, pgciti_ptr, ifo_sectors)?;
    let menus = read_menus(&r, ifo_sectors, menu_vobs)?;
    let title_vobs_sectors = derive_title_vobs(
        r.u32(0x00C)?,
        ifo_sectors,
        title_start,
        menu::cells_end(address_cells(&pgcs).iter().map(|cell| cell.last_sector)),
    )?;
    for pgc in &pgcs {
        if pgc.cells.is_empty() {
            return Err(IfoError("no cells".to_string()));
        }
        if pgc.program_entry_cells.len() > 99 {
            return Err(IfoError("too many programs".to_string()));
        }
    }
    let probe = Vtsi {
        video,
        audio,
        pgcs,
        categories,
        title_vobs_sectors,
        tmaps: Vec::new(),
        vobu_starts: Vec::new(),
        subpictures,
        menus,
    };
    read_ptt_srpt(&r, ptt_ptr, ifo_sectors, &probe.ptt_titles()?)?;
    let Vtsi {
        video,
        audio,
        pgcs,
        categories,
        subpictures,
        menus,
        ..
    } = probe;
    let tmaps = read_tmapti(&r, tmapti_ptr, ifo_sectors)?;
    if tmaps.len() != pgcs.len() {
        return Err(IfoError(
            "VTS_TMAPTI count does not match the PGCs".to_string(),
        ));
    }
    read_c_adt(&r, cadt_ptr, ifo_sectors, &address_cells(&pgcs))?;
    let vobu_starts = read_vobu_admap(&r, vobu_ptr, ifo_sectors)?;

    Ok(Vtsi {
        video,
        audio,
        pgcs,
        categories,
        title_vobs_sectors,
        tmaps,
        vobu_starts,
        subpictures,
        menus,
    })
}

/// The menu VOBS's sectors and where the title VOBS starts (VTSI_MAT 0x0C0 and 0x0C4, sectors from the IFO's first):
/// without a menu VOBS (0x0C0 0, as DiscCraft writes it) the title VOBS right after the IFO; with one, the menu VOBS
/// there and the title VOBS after it (another tool's menus, `VTS_xx_0.VOB`).
fn read_vobs_starts(r: &Reader<'_>, ifo_sectors: usize) -> Result<(u32, u32), IfoError> {
    let ifo = u32_from_usize(ifo_sectors)?;
    let title_start = r.u32(0x0C4)?;
    match r.u32(0x0C0)? {
        0 => {
            // No menu VOBS: the cell address and VOBU tables are not read (M6.719: another tool may still point at
            // them, inside the IFO).
            for at in [0x0D8, 0x0DC] {
                let ptr = r.u32(at)?;
                if ptr != 0 && ptr >= ifo {
                    return Err(IfoError("unexpected VTSM table pointer".to_string()));
                }
            }
            if title_start != ifo {
                return Err(IfoError("bad VTST_VOBS start sector".to_string()));
            }
            Ok((0, title_start))
        }
        menu_start if menu_start == ifo => {
            if r.u32(0x0D0)? == 0 || r.u32(0x0D8)? == 0 || r.u32(0x0DC)? == 0 {
                return Err(IfoError("incomplete VTSM menu pointers".to_string()));
            }
            let menu_vobs = title_start
                .checked_sub(menu_start)
                .filter(|sectors| *sectors > 0)
                .ok_or_else(|| IfoError("bad VTST_VOBS start sector".to_string()))?;
            Ok((menu_vobs, title_start))
        }
        _ => Err(IfoError("bad VTSM_VOBS start sector".to_string())),
    }
}

/// The title set's menus: the VTSM_PGCI_UT, and with a menu VOBS of `menu_vobs` sectors its VTSM_C_ADT and
/// VTSM_VOBU_ADMAP. Without a menu VOBS no menu PGC may have cells.
fn read_menus(
    r: &Reader<'_>,
    ifo_sectors: usize,
    menu_vobs: u32,
) -> Result<Option<VtsMenus>, IfoError> {
    let ptr = r.u32(0x0D0)?;
    if ptr == 0 {
        return Ok(None);
    }
    let (mut menus, _) = read_vtsm_pgci_ut(r, table_start(r, ptr, ifo_sectors)?)?;
    if menu_vobs == 0 {
        if menus.pgcs.iter().any(|menu| !menu.pgc.cells.is_empty()) {
            return Err(IfoError(
                "a title set menu PGC has cells but the set has no menu VOBS".to_string(),
            ));
        }
        return Ok(Some(menus));
    }
    let c_adt = table_start(r, r.u32(0x0D8)?, ifo_sectors)?;
    menus.cells = menu::read_c_adt(r, c_adt, "VTSM_C_ADT")?.0;
    let vobu = table_start(r, r.u32(0x0DC)?, ifo_sectors)?;
    menus.vobu_starts = menu::read_vobu_admap(r, vobu, "VTSM_VOBU_ADMAP")?.0;
    menus.vobs_sectors = menu_vobs;
    Ok(Some(menus))
}

/// Return the 0x300-byte VTSI_MAT attribute block used by VMG VTS_ATRT.
pub fn vts_attr_block(vtsi: &[u8]) -> Result<Vec<u8>, IfoError> {
    let r = Reader::new(vtsi);
    let block = r.slice(0x100, VTSI_MAT_END - 0x100)?;
    Ok(block.to_vec())
}

fn validate_vtsi(v: &Vtsi) -> Result<(), IfoError> {
    if v.audio.len() > 8 {
        return Err(IfoError("too many audio streams".to_string()));
    }
    if v.pgcs.is_empty() || v.pgcs.len() > MAX_VTS_TITLES {
        return Err(IfoError("a VTS needs 1 to 99 title PGCs".to_string()));
    }
    for pgc in &v.pgcs {
        if pgc.cells.is_empty() {
            return Err(IfoError("no cells".to_string()));
        }
        if pgc.cells.len() > 255 {
            return Err(IfoError("too many cells".to_string()));
        }
        if pgc.program_entry_cells.len() > 99 {
            return Err(IfoError("too many programs".to_string()));
        }

        let max_cell =
            u8::try_from(pgc.cells.len()).map_err(|_| IfoError("too many cells".to_string()))?;
        for &entry in &pgc.program_entry_cells {
            if entry == 0 || entry > max_cell {
                return Err(IfoError("program entry cell out of range".to_string()));
            }
        }
    }

    if v.tmaps.len() != v.pgcs.len() {
        return Err(IfoError("one VTS_TMAP per PGC is required".to_string()));
    }
    for tmap in &v.tmaps {
        if tmap.unit == 0 {
            return Err(IfoError("TMAP unit must be at least 1".to_string()));
        }
        if tmap.entries.len() > usize::from(u16::MAX) {
            return Err(IfoError("too many TMAP entries".to_string()));
        }
    }

    Ok(())
}

fn write_ptt_srpt(w: &mut Writer, v: &Vtsi) -> Result<(), IfoError> {
    let base = w.len();
    // Each title's chapters are the programs of its first PGC (a parental block's PGCs have the same ones).
    let ptt_titles = v.ptt_titles()?;
    let titles = ptt_titles.len();
    let titles_u16 = u16::try_from(titles).map_err(|_| IfoError("too many titles".to_string()))?;
    let mut total_programs = 0usize;
    for (_, chapters) in &ptt_titles {
        total_programs = total_programs
            .checked_add(*chapters)
            .ok_or_else(|| IfoError("PTT overflow".to_string()))?;
    }
    let lists_start = titles
        .checked_mul(4)
        .and_then(|x| x.checked_add(8))
        .ok_or_else(|| IfoError("PTT overflow".to_string()))?;
    let end = total_programs
        .checked_mul(4)
        .and_then(|x| x.checked_add(lists_start))
        .and_then(|x| x.checked_sub(1))
        .ok_or_else(|| IfoError("PTT overflow".to_string()))?;

    w.put_u16(base, titles_u16);
    w.put_u16(off(base, 2)?, 0);
    w.put_u32(off(base, 4)?, u32_from_usize(end)?);

    let mut list_pos = lists_start;
    for (index, &(pgcn, chapters)) in ptt_titles.iter().enumerate() {
        let chapters =
            u16::try_from(chapters).map_err(|_| IfoError("too many chapters".to_string()))?;
        w.put_u32(
            off(
                base,
                off(
                    8,
                    index
                        .checked_mul(4)
                        .ok_or_else(|| IfoError("PTT overflow".to_string()))?,
                )?,
            )?,
            u32_from_usize(list_pos)?,
        );
        for k in 1..=chapters {
            let pos = off(base, list_pos)?;
            w.put_u16(pos, pgcn);
            w.put_u16(off(pos, 2)?, k);
            list_pos = off(list_pos, 4)?;
        }
    }
    Ok(())
}

fn write_pgciti(w: &mut Writer, v: &Vtsi) -> Result<(), IfoError> {
    let base = w.len();
    let count = v.pgcs.len();
    let count_u16 = u16::try_from(count).map_err(|_| IfoError("too many PGCs".to_string()))?;
    let header = count
        .checked_mul(8)
        .and_then(|x| x.checked_add(8))
        .ok_or_else(|| IfoError("PGCITI overflow".to_string()))?;

    let mut datas = Vec::with_capacity(count);
    let mut offset = header;
    let mut offsets = Vec::with_capacity(count);
    for pgc in &v.pgcs {
        let data = pgc::write_pgc(pgc)?;
        offsets.push(offset);
        offset = offset
            .checked_add(data.len())
            .ok_or_else(|| IfoError("PGCITI overflow".to_string()))?;
        datas.push(data);
    }
    let end = offset
        .checked_sub(1)
        .ok_or_else(|| IfoError("PGCITI overflow".to_string()))?;

    w.put_u16(base, count_u16);
    w.put_u16(off(base, 2)?, 0);
    w.put_u32(off(base, 4)?, u32_from_usize(end)?);
    for (index, (data, pgc_offset)) in datas.iter().zip(&offsets).enumerate() {
        // Every PGC is an entry PGC: of VTS title index + 1, or as its category says.
        let category = v.category(index).word();
        let entry = off(
            base,
            off(
                8,
                index
                    .checked_mul(8)
                    .ok_or_else(|| IfoError("PGCITI overflow".to_string()))?,
            )?,
        )?;
        w.put_u32(entry, category);
        w.put_u32(off(entry, 4)?, u32_from_usize(*pgc_offset)?);
        w.put_slice(off(base, *pgc_offset)?, data);
    }
    Ok(())
}

fn write_tmapti(w: &mut Writer, v: &Vtsi) -> Result<(), IfoError> {
    let base = w.len();
    let count = v.tmaps.len();
    let count_u16 = u16::try_from(count).map_err(|_| IfoError("too many TMAPs".to_string()))?;
    let header = count
        .checked_mul(4)
        .and_then(|x| x.checked_add(8))
        .ok_or_else(|| IfoError("TMAP overflow".to_string()))?;

    let mut offset = header;
    let mut offsets = Vec::with_capacity(count);
    for tmap in &v.tmaps {
        offsets.push(offset);
        let len = tmap
            .entries
            .len()
            .checked_mul(4)
            .and_then(|x| x.checked_add(4))
            .ok_or_else(|| IfoError("TMAP overflow".to_string()))?;
        offset = offset
            .checked_add(len)
            .ok_or_else(|| IfoError("TMAP overflow".to_string()))?;
    }
    let end = offset
        .checked_sub(1)
        .ok_or_else(|| IfoError("TMAP overflow".to_string()))?;

    w.put_u16(base, count_u16);
    w.put_u16(off(base, 2)?, 0);
    w.put_u32(off(base, 4)?, u32_from_usize(end)?);
    for (index, (tmap, tmap_offset)) in v.tmaps.iter().zip(&offsets).enumerate() {
        let entries_u16 = u16::try_from(tmap.entries.len())
            .map_err(|_| IfoError("too many TMAP entries".to_string()))?;
        w.put_u32(
            off(
                base,
                off(
                    8,
                    index
                        .checked_mul(4)
                        .ok_or_else(|| IfoError("TMAP overflow".to_string()))?,
                )?,
            )?,
            u32_from_usize(*tmap_offset)?,
        );
        let tpos = off(base, *tmap_offset)?;
        w.put_u8(tpos, tmap.unit);
        w.put_u8(off(tpos, 1)?, 0);
        w.put_u16(off(tpos, 2)?, entries_u16);
        let mut pos = off(tpos, 4)?;
        for &s in &tmap.entries {
            w.put_u32(pos, s);
            pos = off(pos, 4)?;
        }
    }
    Ok(())
}

fn write_c_adt(w: &mut Writer, v: &Vtsi) -> Result<(), IfoError> {
    let sorted = address_cells(&v.pgcs);

    let base = w.len();
    let cells = sorted.len();
    let end = 8usize
        .checked_add(
            cells
                .checked_mul(12)
                .ok_or_else(|| IfoError("C_ADT overflow".to_string()))?,
        )
        .and_then(|x| x.checked_sub(1))
        .ok_or_else(|| IfoError("C_ADT overflow".to_string()))?;

    let mut distinct = 0usize;
    let mut prev: Option<u16> = None;
    for c in &sorted {
        if prev != Some(c.vob_id) {
            distinct = distinct
                .checked_add(1)
                .ok_or_else(|| IfoError("C_ADT overflow".to_string()))?;
            prev = Some(c.vob_id);
        }
    }

    w.put_u16(
        base,
        u16::try_from(distinct).map_err(|_| IfoError("too many VOB ids".to_string()))?,
    );
    w.put_u16(
        base.checked_add(2)
            .ok_or_else(|| IfoError("offset overflow".to_string()))?,
        0,
    );
    w.put_u32(
        base.checked_add(4)
            .ok_or_else(|| IfoError("offset overflow".to_string()))?,
        u32_from_usize(end)?,
    );

    let mut pos = base
        .checked_add(8)
        .ok_or_else(|| IfoError("offset overflow".to_string()))?;
    for c in &sorted {
        w.put_u16(pos, c.vob_id);
        w.put_u8(
            pos.checked_add(2)
                .ok_or_else(|| IfoError("offset overflow".to_string()))?,
            c.cell_id,
        );
        w.put_u8(
            pos.checked_add(3)
                .ok_or_else(|| IfoError("offset overflow".to_string()))?,
            0,
        );
        w.put_u32(
            pos.checked_add(4)
                .ok_or_else(|| IfoError("offset overflow".to_string()))?,
            c.first_sector,
        );
        w.put_u32(
            pos.checked_add(8)
                .ok_or_else(|| IfoError("offset overflow".to_string()))?,
            c.last_sector,
        );
        pos = pos
            .checked_add(12)
            .ok_or_else(|| IfoError("offset overflow".to_string()))?;
    }
    Ok(())
}

fn write_vobu_admap(w: &mut Writer, v: &Vtsi) -> Result<(), IfoError> {
    let base = w.len();
    let n = v.vobu_starts.len();
    let end = 4usize
        .checked_add(
            n.checked_mul(4)
                .ok_or_else(|| IfoError("VOBU_ADMAP overflow".to_string()))?,
        )
        .and_then(|x| x.checked_sub(1))
        .ok_or_else(|| IfoError("VOBU_ADMAP overflow".to_string()))?;

    w.put_u32(base, u32_from_usize(end)?);
    let mut pos = base
        .checked_add(4)
        .ok_or_else(|| IfoError("offset overflow".to_string()))?;
    for &s in &v.vobu_starts {
        w.put_u32(pos, s);
        pos = pos
            .checked_add(4)
            .ok_or_else(|| IfoError("offset overflow".to_string()))?;
    }
    Ok(())
}

/// The title VOBS's sectors from the title set's last sector (VTSI_MAT 0x00C): the set is the IFO, the menu VOBS
/// (when there is one) and the title VOBS (from `title_start`), a gap and the BUP. The gap is
/// [`crate::BUP_GAP_SECTORS`], or what another tool left (M6.900, [`menu::vobs_before_gap`]).
fn derive_title_vobs(
    last_title_set: u32,
    ifo_sectors: usize,
    title_start: u32,
    cells_end: u32,
) -> Result<u32, IfoError> {
    let after_vobs = u64::try_from(ifo_sectors)
        .map_err(|_| IfoError("IFO too large".to_string()))?
        .checked_add(u64::from(title_start))
        .ok_or_else(|| IfoError("VTS size overflow".to_string()))?;
    let total = u64::from(last_title_set)
        .checked_add(1)
        .ok_or_else(|| IfoError("VTS size overflow".to_string()))?;
    let with_gap = total
        .checked_sub(after_vobs)
        .ok_or_else(|| IfoError("bad title set last sector".to_string()))?;
    let with_gap =
        u32::try_from(with_gap).map_err(|_| IfoError("title VOBS too large".to_string()))?;
    Ok(menu::vobs_before_gap(with_gap, cells_end))
}

/// The title's video attributes (VTSI_MAT 0x200). The menus' (0x100) must be valid too, but they are the menus' own:
/// DiscCraft writes the title's (at full size, MPEG-2), another tool what its menus are (Encore: 16:9 menus for a
/// 4:3 title).
fn read_video(r: &Reader<'_>) -> Result<VideoAttr, IfoError> {
    VideoAttr::from_bytes(read_array2(r, 0x100)?)?;
    VideoAttr::from_bytes(read_array2(r, 0x200)?)
}

fn read_subpicture_attrs(r: &Reader<'_>) -> Result<Vec<Option<[u8; 2]>>, IfoError> {
    let count = usize::from(r.u16(0x254)?);
    if count > 32 {
        return Err(IfoError("bad VTS subpicture count".to_string()));
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let base = 0x256 + i * 6;
        let lang = if r.u8(base)? & 0x03 == 1 {
            Some([r.u8(base + 2)?, r.u8(base + 3)?])
        } else {
            None
        };
        out.push(lang);
    }
    Ok(out)
}

fn read_audio(r: &Reader<'_>) -> Result<Vec<AudioAttr>, IfoError> {
    let count = r.u16(0x202)?;
    if count > 8 {
        return Err(IfoError("too many audio streams".to_string()));
    }

    let mut out = Vec::with_capacity(usize::from(count));
    for i in 0..count {
        let attr_off = 0x204 + usize::from(i) * 8;
        out.push(AudioAttr::from_bytes(read_array8(r, attr_off)?)?);
    }
    Ok(out)
}

fn table_start(r: &Reader<'_>, ptr: u32, ifo_sectors: usize) -> Result<usize, IfoError> {
    let ptr_usize =
        usize::try_from(ptr).map_err(|_| IfoError("sector pointer too large".to_string()))?;
    if ptr_usize == 0 || ptr_usize >= ifo_sectors {
        return Err(IfoError("sector pointer outside IFO".to_string()));
    }
    let start = ptr_usize
        .checked_mul(SECTOR)
        .ok_or_else(|| IfoError("sector offset overflow".to_string()))?;
    if start >= r.len() {
        return Err(IfoError("sector pointer outside file".to_string()));
    }
    Ok(start)
}

fn table_end(r: &Reader<'_>, base: usize, end_address: u32) -> Result<usize, IfoError> {
    let len = u64::from(end_address)
        .checked_add(1)
        .and_then(|x| usize::try_from(x).ok())
        .ok_or_else(|| IfoError("table length too large".to_string()))?;
    let end = base
        .checked_add(len)
        .ok_or_else(|| IfoError("table offset overflow".to_string()))?;
    if end > r.len() {
        return Err(IfoError("table out of bounds".to_string()));
    }
    Ok(end)
}

fn read_pgciti(
    r: &Reader<'_>,
    ptr: u32,
    ifo_sectors: usize,
) -> Result<(Vec<Pgc>, Vec<PgcCategory>), IfoError> {
    let base = table_start(r, ptr, ifo_sectors)?;
    let count = usize::from(r.u16(base)?);
    if count == 0 || count > MAX_VTS_TITLES {
        return Err(IfoError("VTS_PGCITI must contain 1 to 99 PGCs".to_string()));
    }
    if r.u16(off(base, 2)?)? != 0 {
        return Err(IfoError("bad VTS_PGCITI reserved field".to_string()));
    }

    let end = r.u32(off(base, 4)?)?;
    let end_pos = table_end(r, base, end)?;
    let header = count
        .checked_mul(8)
        .and_then(|x| x.checked_add(8))
        .ok_or_else(|| IfoError("PGCITI overflow".to_string()))?;

    let mut starts = Vec::with_capacity(count);
    let mut categories = Vec::with_capacity(count);
    for index in 0..count {
        let entry = off(
            base,
            off(
                8,
                index
                    .checked_mul(8)
                    .ok_or_else(|| IfoError("PGCITI overflow".to_string()))?,
            )?,
        )?;
        categories.push(PgcCategory::from_word(r.u32(entry)?)?);
        let offset = usize::try_from(r.u32(off(entry, 4)?)?)
            .map_err(|_| IfoError("PGC offset too large".to_string()))?;
        if offset < header {
            return Err(IfoError("bad PGC offset".to_string()));
        }
        let start = off(base, offset)?;
        if start >= end_pos {
            return Err(IfoError("PGC offset outside table".to_string()));
        }
        if starts.last().is_some_and(|&previous| start <= previous) {
            return Err(IfoError("PGC offsets out of order".to_string()));
        }
        starts.push(start);
    }

    let mut pgcs = Vec::with_capacity(count);
    for (index, &start) in starts.iter().enumerate() {
        let stop = starts
            .get(index.saturating_add(1))
            .copied()
            .unwrap_or(end_pos);
        let pgc_len = stop
            .checked_sub(start)
            .ok_or_else(|| IfoError("PGC length overflow".to_string()))?;
        pgcs.push(pgc::read_pgc(r.slice(start, pgc_len)?)?);
    }
    // The categories of titles of one PGC each, in order, are what no categories say.
    let plain = categories.iter().enumerate().all(|(index, category)| {
        *category == PgcCategory::single(u8::try_from(index.saturating_add(1)).unwrap_or(0))
    });
    if plain {
        categories.clear();
    }
    Ok((pgcs, categories))
}

fn read_ptt_srpt(
    r: &Reader<'_>,
    ptr: u32,
    ifo_sectors: usize,
    programs: &[(u16, usize)],
) -> Result<(), IfoError> {
    let base = table_start(r, ptr, ifo_sectors)?;
    let titles = usize::from(r.u16(base)?);
    if titles != programs.len() {
        return Err(IfoError(
            "VTS_PTT_SRPT title count does not match the PGCs".to_string(),
        ));
    }
    if r.u16(off(base, 2)?)? != 0 {
        return Err(IfoError("bad VTS_PTT_SRPT reserved field".to_string()));
    }

    let end = r.u32(off(base, 4)?)?;
    let lists_start = titles
        .checked_mul(4)
        .and_then(|x| x.checked_add(8))
        .ok_or_else(|| IfoError("PTT overflow".to_string()))?;
    let mut total_programs = 0usize;
    for &(_, count) in programs {
        total_programs = total_programs
            .checked_add(count)
            .ok_or_else(|| IfoError("PTT overflow".to_string()))?;
    }
    let expected_end = total_programs
        .checked_mul(4)
        .and_then(|x| x.checked_add(lists_start))
        .and_then(|x| x.checked_sub(1))
        .ok_or_else(|| IfoError("PTT overflow".to_string()))?;
    if end != u32_from_usize(expected_end)? {
        return Err(IfoError("bad VTS_PTT_SRPT end address".to_string()));
    }

    let end_pos = table_end(r, base, end)?;
    let mut list_pos = lists_start;
    for (index, &(pgcn, count)) in programs.iter().enumerate() {
        let offset = usize::try_from(
            r.u32(off(
                base,
                off(
                    8,
                    index
                        .checked_mul(4)
                        .ok_or_else(|| IfoError("PTT overflow".to_string()))?,
                )?,
            )?)?,
        )
        .map_err(|_| IfoError("PTT offset too large".to_string()))?;
        if offset != list_pos {
            return Err(IfoError("bad PTT offset".to_string()));
        }
        for k in 0..count {
            let pos = off(base, list_pos)?;
            if off(pos, 4)? > end_pos {
                return Err(IfoError("PTT list out of bounds".to_string()));
            }
            if r.u16(pos)? != pgcn {
                return Err(IfoError("bad PTT PGC number".to_string()));
            }
            let expected = u16::try_from(
                k.checked_add(1)
                    .ok_or_else(|| IfoError("PTT overflow".to_string()))?,
            )
            .map_err(|_| IfoError("too many programs".to_string()))?;
            if r.u16(off(pos, 2)?)? != expected {
                return Err(IfoError("bad PTT program number".to_string()));
            }
            list_pos = off(list_pos, 4)?;
        }
    }
    if off(base, list_pos)? != end_pos {
        return Err(IfoError("bad VTS_PTT_SRPT length".to_string()));
    }

    Ok(())
}

fn read_tmapti(r: &Reader<'_>, ptr: u32, ifo_sectors: usize) -> Result<Vec<TimeMap>, IfoError> {
    let base = table_start(r, ptr, ifo_sectors)?;
    let count = usize::from(r.u16(base)?);
    if count == 0 || count > MAX_VTS_TITLES {
        return Err(IfoError(
            "VTS_TMAPTI must contain 1 to 99 TMAPs".to_string(),
        ));
    }
    if r.u16(off(base, 2)?)? != 0 {
        return Err(IfoError("bad VTS_TMAPTI reserved field".to_string()));
    }

    let end = r.u32(off(base, 4)?)?;
    let end_pos = table_end(r, base, end)?;
    let mut pos = count
        .checked_mul(4)
        .and_then(|x| x.checked_add(8))
        .ok_or_else(|| IfoError("TMAP overflow".to_string()))?;

    let mut tmaps = Vec::with_capacity(count);
    for index in 0..count {
        let offset = usize::try_from(
            r.u32(off(
                base,
                off(
                    8,
                    index
                        .checked_mul(4)
                        .ok_or_else(|| IfoError("TMAP overflow".to_string()))?,
                )?,
            )?)?,
        )
        .map_err(|_| IfoError("TMAP offset too large".to_string()))?;
        if offset != pos {
            return Err(IfoError("bad TMAP offset".to_string()));
        }
        let tpos = off(base, pos)?;
        if off(tpos, 4)? > end_pos {
            return Err(IfoError("TMAP header out of bounds".to_string()));
        }

        // The time unit is at least a second; a map without entries (a PGC shorter than its unit) has no use for it,
        // and another tool may leave it 0 (Encore, for a title of a few frames).
        let unit = r.u8(tpos)?;
        if r.u8(off(tpos, 1)?)? != 0 {
            return Err(IfoError("bad TMAP reserved byte".to_string()));
        }
        let entries = usize::from(r.u16(off(tpos, 2)?)?);
        if unit == 0 && entries > 0 {
            return Err(IfoError("TMAP unit must be at least 1".to_string()));
        }
        let mut map = Vec::with_capacity(entries.min(4096));
        let mut epos = off(tpos, 4)?;
        for _ in 0..entries {
            if off(epos, 4)? > end_pos {
                return Err(IfoError("TMAP entry out of bounds".to_string()));
            }
            map.push(r.u32(epos)?);
            epos = off(epos, 4)?;
        }
        pos = epos
            .checked_sub(base)
            .ok_or_else(|| IfoError("TMAP overflow".to_string()))?;
        tmaps.push(TimeMap { unit, entries: map });
    }
    if off(base, pos)? != end_pos {
        return Err(IfoError("bad VTS_TMAP length".to_string()));
    }

    Ok(tmaps)
}

fn read_c_adt(
    r: &Reader<'_>,
    ptr: u32,
    ifo_sectors: usize,
    cells: &[Cell],
) -> Result<(), IfoError> {
    let base = table_start(r, ptr, ifo_sectors)?;
    let n_vob_ids = usize::from(r.u16(base)?);
    if r.u16(off(base, 2)?)? != 0 {
        return Err(IfoError("bad VTS_C_ADT reserved field".to_string()));
    }

    let end = r.u32(off(base, 4)?)?;
    let body = cells
        .len()
        .checked_mul(12)
        .ok_or_else(|| IfoError("C_ADT overflow".to_string()))?;
    let expected_end = 8usize
        .checked_add(body)
        .and_then(|x| x.checked_sub(1))
        .ok_or_else(|| IfoError("C_ADT overflow".to_string()))?;
    if end != u32_from_usize(expected_end)? {
        return Err(IfoError("bad VTS_C_ADT end address".to_string()));
    }

    let end_pos = table_end(r, base, end)?;
    let sorted: Vec<Cell> = cells.to_vec();

    if n_vob_ids != distinct_vob_ids(&sorted)? {
        return Err(IfoError("bad VTS_C_ADT VOB id count".to_string()));
    }

    let mut pos = off(base, 8)?;
    for c in &sorted {
        if pos
            .checked_add(12)
            .ok_or_else(|| IfoError("C_ADT overflow".to_string()))?
            > end_pos
        {
            return Err(IfoError("C_ADT entry out of bounds".to_string()));
        }
        if r.u16(pos)? != c.vob_id {
            return Err(IfoError("bad C_ADT VOB id".to_string()));
        }
        if r.u8(off(pos, 2)?)? != c.cell_id {
            return Err(IfoError("bad C_ADT cell id".to_string()));
        }
        if r.u8(off(pos, 3)?)? != 0 {
            return Err(IfoError("bad C_ADT reserved byte".to_string()));
        }
        if r.u32(off(pos, 4)?)? != c.first_sector {
            return Err(IfoError("bad C_ADT first sector".to_string()));
        }
        if r.u32(off(pos, 8)?)? != c.last_sector {
            return Err(IfoError("bad C_ADT last sector".to_string()));
        }
        pos = off(pos, 12)?;
    }
    if pos != end_pos {
        return Err(IfoError("bad VTS_C_ADT length".to_string()));
    }

    Ok(())
}

fn distinct_vob_ids(cells: &[Cell]) -> Result<usize, IfoError> {
    let mut count = 0usize;
    let mut prev: Option<u16> = None;
    for c in cells {
        if prev != Some(c.vob_id) {
            count = count
                .checked_add(1)
                .ok_or_else(|| IfoError("C_ADT overflow".to_string()))?;
            prev = Some(c.vob_id);
        }
    }
    Ok(count)
}

fn read_vobu_admap(r: &Reader<'_>, ptr: u32, ifo_sectors: usize) -> Result<Vec<u32>, IfoError> {
    let base = table_start(r, ptr, ifo_sectors)?;
    let end = r.u32(base)?;
    let end_pos = table_end(r, base, end)?;

    let body = end_pos
        .checked_sub(base)
        .ok_or_else(|| IfoError("VOBU_ADMAP overflow".to_string()))?;
    if body < 4 {
        return Err(IfoError("VOBU_ADMAP too short".to_string()));
    }
    let entries_len = body
        .checked_sub(4)
        .ok_or_else(|| IfoError("VOBU_ADMAP overflow".to_string()))?;
    if entries_len % 4 != 0 {
        return Err(IfoError("bad VOBU_ADMAP length".to_string()));
    }

    let entries = entries_len / 4;
    let expected_body = 4usize
        .checked_add(
            entries
                .checked_mul(4)
                .ok_or_else(|| IfoError("VOBU_ADMAP overflow".to_string()))?,
        )
        .ok_or_else(|| IfoError("VOBU_ADMAP overflow".to_string()))?;
    if body != expected_body {
        return Err(IfoError("bad VOBU_ADMAP length".to_string()));
    }
    let expected_end = expected_body
        .checked_sub(1)
        .ok_or_else(|| IfoError("VOBU_ADMAP overflow".to_string()))?;
    if end != u32_from_usize(expected_end)? {
        return Err(IfoError("bad VTS_VOBU_ADMAP end address".to_string()));
    }

    let mut out = Vec::new();
    let mut pos = off(base, 4)?;
    for _ in 0..entries {
        if pos
            .checked_add(4)
            .ok_or_else(|| IfoError("VOBU_ADMAP overflow".to_string()))?
            > end_pos
        {
            return Err(IfoError("VOBU_ADMAP entry out of bounds".to_string()));
        }
        out.push(r.u32(pos)?);
        pos = off(pos, 4)?;
    }
    if pos != end_pos {
        return Err(IfoError("bad VTS_VOBU_ADMAP length".to_string()));
    }

    Ok(out)
}

fn read_array2(r: &Reader<'_>, offset: usize) -> Result<[u8; 2], IfoError> {
    let s = r.slice(offset, 2)?;
    let mut a = [0u8; 2];
    for (i, slot) in a.iter_mut().enumerate() {
        if let Some(b) = s.get(i) {
            *slot = *b;
        }
    }
    Ok(a)
}

fn read_array8(r: &Reader<'_>, offset: usize) -> Result<[u8; 8], IfoError> {
    let s = r.slice(offset, 8)?;
    let mut a = [0u8; 8];
    for (i, slot) in a.iter_mut().enumerate() {
        if let Some(b) = s.get(i) {
            *slot = *b;
        }
    }
    Ok(a)
}

fn off(base: usize, delta: usize) -> Result<usize, IfoError> {
    base.checked_add(delta)
        .ok_or_else(|| IfoError("offset overflow".to_string()))
}

#[cfg(test)]
mod tests {
    use super::{
        BlockPlace, PgcCategory, TimeMap, VTSI_MAT_END, Vtsi, read_vtsi, vts_attr_block, write_vtsi,
    };
    use crate::IfoError;
    use crate::attr::{AudioAttr, AudioCoding, BcdTime, Standard, VideoAttr, VmCommand};
    use crate::bytes::{Reader, SECTOR};
    use crate::menu::CellAddress;
    use crate::pgc::{Cell, Pgc};
    use crate::vtsm::{VtsMenuPgc, VtsMenus};

    fn sample_vtsi() -> Vtsi {
        Vtsi {
            video: VideoAttr {
                standard: Standard::Ntsc,
                wide: false,
                resolution: crate::Resolution::Full,
                mpeg1: false,
            },
            audio: vec![AudioAttr {
                coding: AudioCoding::Ac3,
                channels: 2,
                language: Some(*b"ja"),
                bits: 16,
                sample_rate: 48_000,
            }],
            categories: Vec::new(),
            pgcs: vec![Pgc {
                prohibited_ops: 0,
                playback_time: BcdTime([0, 0, 0, 0]),
                audio_streams: 1,
                program_entry_cells: vec![1, 2],
                cells: vec![
                    Cell {
                        vob_id: 1,
                        cell_id: 1,
                        stc_discontinuity: true,
                        seamless: false,
                        still_time: 0,
                        playback_time: BcdTime([0, 0, 0, 0]),
                        first_sector: 0,
                        last_vobu_start: 0,
                        last_sector: 9,
                        command: 0,
                    },
                    Cell {
                        vob_id: 1,
                        cell_id: 2,
                        stc_discontinuity: false,
                        seamless: true,
                        still_time: 0,
                        playback_time: BcdTime([0, 0, 0, 0]),
                        first_sector: 10,
                        last_vobu_start: 10,
                        last_sector: 19,
                        command: 0,
                    },
                ],
                pre: Vec::new(),
                post: vec![VmCommand::exit()],
                cell_commands: Vec::new(),
                still_time: 0,
                playback_mode: 0,
                subpicture_streams: 0,
                letterbox_subpictures: false,
                palette: Pgc::default_palette(),
            }],
            title_vobs_sectors: 20,
            tmaps: vec![TimeMap {
                unit: 1,
                entries: vec![0, 10],
            }],
            vobu_starts: vec![0, 10],
            subpictures: Vec::new(),
            menus: None,
        }
    }

    /// M6.900: another tool leaves another gap before the BUP than DiscCraft's 16 sectors, or none.
    #[test]
    fn another_gap_before_the_bup_reads() -> Result<(), IfoError> {
        let v = sample_vtsi();
        let data = write_vtsi(&v)?;
        let last = Reader::new(&data).u32(0x00C)?;
        let ifo = u32::try_from(data.len() / SECTOR)
            .map_err(|_| IfoError("test overflow".to_string()))?;
        for gap in [0, 3, 16] {
            let mut other = data.clone();
            if let Some(bytes) = other.get_mut(0x00C..0x010) {
                bytes.copy_from_slice(&(last - crate::BUP_GAP_SECTORS + gap).to_be_bytes());
            }
            assert_eq!(read_vtsi(&other)?, v, "gap {gap}");
            let places = crate::read_title_set_places(&other)?;
            assert_eq!(places.ifo_sectors, ifo);
            assert_eq!((places.menu_vobs, places.menu_sectors), (None, 0));
            assert_eq!((places.title_vobs, places.title_sectors), (Some(ifo), 20));
            assert_eq!(places.bup, ifo + 20 + gap);
            assert!(crate::read_manager_places(&other).is_err());
        }
        Ok(())
    }

    #[test]
    fn root_menu_round_trips_and_sets_the_vtsm_pointer() -> Result<(), IfoError> {
        let mut v = sample_vtsi();
        v.menus = Some(crate::vtsm::VtsMenus::command_root(
            *b"en",
            Pgc {
                prohibited_ops: 0,
                pre: vec![VmCommand([0x30, 0x06, 0x00, 0x03, 0x00, 0xC0, 0x00, 0x00])],
                ..Pgc::default()
            },
        ));
        let data = write_vtsi(&v)?;
        let r = Reader::new(&data);
        assert_ne!(r.u32(0x0D0)?, 0);
        assert_eq!(r.u32(0x0C0)?, 0);
        assert_eq!(read_vtsi(&data)?, v);

        // M6.719: another tool's title set may still point at cell address and VOBU tables without a menu VOBS (they
        // are not read), and may be a karaoke title set (category 1); a pointer outside the IFO or another category is
        // refused.
        let tables = r.u32(0x0D0)?;
        let mut other = data.clone();
        patch_u32(&mut other, 0x0D8, tables);
        patch_u32(&mut other, 0x0DC, tables);
        patch_u32(&mut other, 0x022, 1);
        assert_eq!(read_vtsi(&other)?, v);
        let mut outside = data.clone();
        patch_u32(&mut outside, 0x0DC, sectors(&data)?);
        assert!(read_vtsi(&outside).is_err());
        let mut category = data.clone();
        patch_u32(&mut category, 0x022, 2);
        assert!(read_vtsi(&category).is_err());
        Ok(())
    }

    /// A title set with menus in a menu VOBS (`VTS_xx_0.VOB`), as another tool writes it: a root menu with a cell
    /// and a PGC that is no menu's entry.
    fn vtsi_with_menu_vobs() -> Vtsi {
        let mut v = sample_vtsi();
        let menu_cell = Cell {
            vob_id: 1,
            cell_id: 1,
            stc_discontinuity: true,
            seamless: false,
            still_time: 0xFF,
            playback_time: BcdTime([0, 0, 0, 0xC1]),
            first_sector: 0,
            last_vobu_start: 0,
            last_sector: 29,
            command: 0,
        };
        v.menus = Some(VtsMenus {
            language: *b"en",
            pgcs: vec![
                VtsMenuPgc {
                    entry: Some(crate::ROOT_MENU),
                    pgc: Pgc {
                        program_entry_cells: vec![1],
                        cells: vec![menu_cell],
                        ..Pgc::default()
                    },
                },
                VtsMenuPgc {
                    entry: None,
                    pgc: Pgc {
                        pre: vec![VmCommand([0x30, 0x06, 0x00, 0x01, 0x01, 0x83, 0x00, 0x00])],
                        ..Pgc::default()
                    },
                },
            ],
            cells: vec![CellAddress {
                vob_id: 1,
                cell_id: 1,
                first_sector: 0,
                last_sector: 29,
            }],
            vobu_starts: vec![0],
            vobs_sectors: 30,
        });
        v
    }

    fn sectors(data: &[u8]) -> Result<u32, IfoError> {
        u32::try_from(data.len() / SECTOR).map_err(|_| IfoError("test overflow".to_string()))
    }

    fn patch_u32(data: &mut [u8], at: usize, value: u32) {
        data[at..at + 4].copy_from_slice(&value.to_be_bytes());
    }

    /// M6.714: the menu VOBS starts right after the IFO (0x0C0) and the title VOBS after it (0x0C4); its tables come
    /// after the time maps (where Encore puts them), and the title set's last sector counts the menu VOBS.
    #[test]
    fn menus_with_a_menu_vobs_round_trip() -> Result<(), IfoError> {
        let v = vtsi_with_menu_vobs();
        let data = write_vtsi(&v)?;
        let r = Reader::new(&data);
        let ifo = sectors(&data)?;
        assert_eq!(r.u32(0x0C0)?, ifo);
        assert_eq!(r.u32(0x0C4)?, ifo + 30);
        assert_eq!(r.u32(0x00C)?, ifo + 30 + 20 + ifo + 16 - 1);
        let pointers = [0x0C8, 0x0CC, 0x0D0, 0x0D4, 0x0D8, 0x0DC, 0x0E0, 0x0E4]
            .map(|at| r.u32(at).unwrap_or(0));
        assert_eq!(pointers, [1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(read_vtsi(&data)?, v);
        Ok(())
    }

    /// The menu VOBS's pointers must agree: all of its tables with a menu VOBS, none without, the title VOBS after it.
    #[test]
    fn inconsistent_menu_vobs_pointers_are_refused() -> Result<(), IfoError> {
        let data = write_vtsi(&vtsi_with_menu_vobs())?;
        let ifo = sectors(&data)?;
        let changes: [&[(usize, u32)]; 6] = [
            &[(0x0D8, 0)],
            &[(0x0DC, 0)],
            &[(0x0C0, ifo + 1)],
            &[(0x0C4, ifo)],
            &[(0x0C0, 0)],
            // No menu VOBS, but a menu PGC with cells.
            &[(0x0C0, 0), (0x0D8, 0), (0x0DC, 0), (0x0C4, ifo)],
        ];
        for change in changes {
            let mut bad = data.clone();
            for &(at, value) in change {
                patch_u32(&mut bad, at, value);
            }
            assert!(read_vtsi(&bad).is_err(), "{change:x?}");
        }
        // Without a menu VOBS the title VOBS starts right after the IFO.
        let mut bad = write_vtsi(&sample_vtsi())?;
        let ifo = sectors(&bad)?;
        patch_u32(&mut bad, 0x0C4, ifo + 1);
        assert!(read_vtsi(&bad).is_err());
        Ok(())
    }

    /// M6.714: the VTSI_MAT's end address (0x080) is the last byte of the MAT: DiscCraft writes 0x3FF, after its
    /// last field; another tool the end of its sector (Encore: 0x7FF). Both are read, nothing outside them.
    #[test]
    fn the_mat_may_end_at_its_sector_s_end() -> Result<(), IfoError> {
        let v = sample_vtsi();
        let data = write_vtsi(&v)?;
        assert_eq!(Reader::new(&data).u32(0x080)?, 0x3FF);
        for (end, ok) in [
            (0x3FF, true),
            (0x5FF, true),
            (0x7FF, true),
            (0x3FE, false),
            (0x800, false),
        ] {
            let mut changed = data.clone();
            patch_u32(&mut changed, 0x080, end);
            assert_eq!(read_vtsi(&changed).ok(), ok.then(|| v.clone()), "{end:#x}");
        }
        Ok(())
    }

    /// M6.714: the menus' video attributes (0x100) are the menus' own: a 16:9 menu for a 4:3 title (Encore) reads, the
    /// title keeps its own; attributes that are not valid still are not.
    #[test]
    fn the_menus_may_have_their_own_video_attributes() -> Result<(), IfoError> {
        let v = sample_vtsi();
        let data = write_vtsi(&v)?;
        let wide = VideoAttr {
            wide: true,
            ..v.video
        }
        .to_bytes();
        let mut changed = data.clone();
        changed[0x100..0x102].copy_from_slice(&wide);
        assert_eq!(read_vtsi(&changed)?, v);
        changed[0x100..0x102].copy_from_slice(&[0xF0, 0x00]);
        assert!(read_vtsi(&changed).is_err());
        Ok(())
    }

    /// M6.714: a time map without entries (a title shorter than its time unit) may leave the unit 0 (Encore); a map
    /// with entries needs one. The writer writes a unit of at least 1.
    #[test]
    fn an_empty_time_map_may_have_no_unit() -> Result<(), IfoError> {
        let mut v = sample_vtsi();
        v.tmaps[0].entries.clear();
        let data = write_vtsi(&v)?;
        let unit_at = |data: &[u8]| -> Result<usize, IfoError> {
            let tmapti = usize::try_from(Reader::new(data).u32(0x0D4)?)
                .map_err(|_| IfoError("test overflow".to_string()))?;
            // The table header (8 bytes) and one search pointer, then the map: its unit first.
            Ok(tmapti * SECTOR + 8 + 4)
        };
        let at = unit_at(&data)?;
        assert_eq!(data[at], 1);
        let mut changed = data.clone();
        changed[at] = 0;
        let back = read_vtsi(&changed)?;
        assert_eq!(back.tmaps[0].unit, 0);
        assert!(back.tmaps[0].entries.is_empty());
        assert!(write_vtsi(&back).is_err());

        let mut with_entries = write_vtsi(&sample_vtsi())?;
        let at = unit_at(&with_entries)?;
        with_entries[at] = 0;
        assert!(read_vtsi(&with_entries).is_err());
        Ok(())
    }

    #[test]
    fn round_trip() -> Result<(), IfoError> {
        let v = sample_vtsi();
        let data = write_vtsi(&v)?;
        let back = read_vtsi(&data)?;
        assert_eq!(back, v);
        Ok(())
    }

    /// A second title PGC (a chapter playlist) lists the same cells in another order: both titles come back,
    /// the PTT and TMAP tables have one list each, and the cell address table still lists each cell once.
    /// M13.16: VTS title 1 is a parental block of two PGCs, title 2 the third PGC: the categories say so (entry,
    /// title, block mode and type, parental ID) and the chapters of title 2 are PGC 3's.
    #[test]
    fn a_parental_block_round_trips() -> Result<(), IfoError> {
        let mut v = sample_vtsi();
        let pgc = v
            .pgcs
            .first()
            .cloned()
            .ok_or_else(|| IfoError("no pgc".to_string()))?;
        let tmap = v
            .tmaps
            .first()
            .cloned()
            .ok_or_else(|| IfoError("no tmap".to_string()))?;
        v.pgcs = vec![pgc.clone(), pgc.clone(), pgc];
        v.tmaps = vec![tmap.clone(), tmap.clone(), tmap];
        v.categories = vec![
            PgcCategory {
                title: 1,
                block: Some(BlockPlace::First),
                parental_id: 0x00F0,
            },
            PgcCategory {
                title: 1,
                block: Some(BlockPlace::Last),
                parental_id: 0x000F,
            },
            PgcCategory::single(2),
        ];
        let data = write_vtsi(&v)?;
        let back = read_vtsi(&data)?;
        assert_eq!(back, v);
        assert_eq!(back.title_pgcs(1).count(), 2);
        assert_eq!(
            back.title_pgcs(2)
                .map(|(index, _, _)| index)
                .collect::<Vec<_>>(),
            [2]
        );

        let r = Reader::new(&data);
        let sector = |pointer: usize| -> Result<usize, IfoError> {
            usize::try_from(r.u32(pointer)?)
                .ok()
                .and_then(|value| value.checked_mul(SECTOR))
                .ok_or_else(|| IfoError("test overflow".to_string()))
        };
        let pgciti = sector(0x0CC)?;
        assert_eq!(r.u32(super::off(pgciti, 8)?)?, 0x8150_00F0);
        assert_eq!(r.u32(super::off(pgciti, 16)?)?, 0x81D0_000F);
        assert_eq!(r.u32(super::off(pgciti, 24)?)?, 0x8200_0000);
        let ptt = sector(0x0C8)?;
        assert_eq!(r.u16(ptt)?, 2);
        // Title 1's chapters are PGC 1's; title 2's list (after the two offsets and title 1's two entries) PGC 3's.
        assert_eq!(r.u16(super::off(ptt, 16)?)?, 1);
        assert_eq!(r.u16(super::off(ptt, 24)?)?, 3);

        // Blocks that do not hold together are refused.
        let refused = [
            vec![
                PgcCategory::single(1),
                PgcCategory::single(2),
                PgcCategory::single(2),
            ],
            vec![
                PgcCategory {
                    parental_id: 1,
                    ..PgcCategory::single(1)
                },
                PgcCategory::single(2),
                PgcCategory::single(3),
            ],
            vec![
                PgcCategory {
                    title: 1,
                    block: Some(BlockPlace::First),
                    parental_id: 1,
                },
                PgcCategory::single(2),
                PgcCategory::single(3),
            ],
            vec![
                PgcCategory {
                    title: 1,
                    block: Some(BlockPlace::Middle),
                    parental_id: 1,
                },
                PgcCategory::single(2),
                PgcCategory::single(3),
            ],
        ];
        for categories in refused {
            v.categories = categories;
            assert!(write_vtsi(&v).is_err(), "{:?}", v.categories);
        }
        Ok(())
    }

    #[test]
    fn two_titles_share_the_cells() -> Result<(), IfoError> {
        let mut v = sample_vtsi();
        let master = v
            .pgcs
            .first()
            .cloned()
            .ok_or_else(|| IfoError("no pgc".to_string()))?;
        let mut reversed = master.cells.clone();
        reversed.reverse();
        v.pgcs.push(Pgc {
            program_entry_cells: vec![1, 2],
            cells: reversed,
            playback_mode: 0xC1,
            ..master
        });
        v.tmaps.push(TimeMap {
            unit: 2,
            entries: vec![10],
        });

        let data = write_vtsi(&v)?;
        let back = read_vtsi(&data)?;
        assert_eq!(back, v);
        assert_eq!(back.address_cells().len(), 2);
        assert_eq!(
            back.title_pgc(2)
                .map(|pgc| pgc.cells.first().map(|c| c.cell_id)),
            Some(Some(2))
        );
        assert_eq!(back.title_pgc(3), None);

        let r = Reader::new(&data);
        let ptt = usize::try_from(r.u32(0x0C8)?)
            .map_err(|_| IfoError("test overflow".to_string()))?
            .checked_mul(SECTOR)
            .ok_or_else(|| IfoError("test overflow".to_string()))?;
        assert_eq!(r.u16(ptt)?, 2);
        // Title 2's list starts after the two offsets and title 1's two entries.
        assert_eq!(r.u32(super::off(ptt, 12)?)?, 16 + 8);
        assert_eq!(r.u16(super::off(ptt, 24)?)?, 2);

        // A TMAP count that disagrees with the PGCs is refused.
        let _ = v.tmaps.pop();
        assert!(write_vtsi(&v).is_err());
        Ok(())
    }

    #[test]
    fn magic_and_layout() -> Result<(), IfoError> {
        let v = sample_vtsi();
        let data = write_vtsi(&v)?;

        assert_eq!(data.get(0..12), Some(&b"DVDVIDEO-VTS"[..]));
        assert_eq!(data.len() % SECTOR, 0);

        let r = Reader::new(&data);
        assert_eq!(
            r.u32(0x0C4)?,
            u32::try_from(data.len() / SECTOR)
                .map_err(|_| IfoError("test overflow".to_string()))?
        );

        let cadt_ptr = r.u32(0x0E0)?;
        let base = usize::try_from(cadt_ptr)
            .map_err(|_| IfoError("test overflow".to_string()))?
            .checked_mul(SECTOR)
            .ok_or_else(|| IfoError("test overflow".to_string()))?;
        let end = r.u32(super::off(base, 4)?)?;
        let entries = u64::from(end)
            .checked_add(1)
            .and_then(|x| x.checked_sub(8))
            .ok_or_else(|| IfoError("test overflow".to_string()))?;
        let entries =
            usize::try_from(entries / 12).map_err(|_| IfoError("test overflow".to_string()))?;
        assert_eq!(entries, v.address_cells().len());

        let block = vts_attr_block(&data)?;
        assert_eq!(block.len(), VTSI_MAT_END - 0x100);
        // MPEG-2 NTSC 4:3, neither pan/scan nor letterbox (0x43).
        assert_eq!(block.first(), Some(&0x43));
        assert_eq!(block.get(0x100), Some(&0x43));
        assert_eq!(block.get(0x2FF), Some(&0x00));
        assert_eq!(block.get(0x300), None);

        Ok(())
    }

    #[test]
    fn hostile_prefixes_and_corruptions() -> Result<(), IfoError> {
        let v = sample_vtsi();
        let data = write_vtsi(&v)?;

        let mut len = 0usize;
        while len < data.len() {
            if let Some(prefix) = data.get(..len) {
                let _ = read_vtsi(prefix);
            }
            len = len.saturating_add(97);
        }
        if let Some(prefix) = data.get(..data.len()) {
            let _ = read_vtsi(prefix);
        }

        if !data.is_empty() {
            for i in 0..200usize {
                let mut corrupted = data.clone();
                if let Some(b) = corrupted.get_mut(i % data.len()) {
                    *b = b.wrapping_add(1);
                }
                let _ = read_vtsi(&corrupted);
            }
        }

        Ok(())
    }

    /// M6.678: the full hostile variants (prefixes, every byte, huge words, random changes) of a VTSI.
    #[test]
    fn every_hostile_variant_reads_without_a_panic() -> Result<(), IfoError> {
        let data = write_vtsi(&sample_vtsi())?;
        disccraft_test_support::hostile::for_each_variant(&data, 3000, |_, variant| {
            let _ = read_vtsi(variant);
        });
        Ok(())
    }

    /// M6.714: the same for a title set with menus in a menu VOBS.
    #[test]
    fn every_hostile_variant_with_menus_reads_without_a_panic() -> Result<(), IfoError> {
        let data = write_vtsi(&vtsi_with_menu_vobs())?;
        disccraft_test_support::hostile::for_each_variant(&data, 3000, |_, variant| {
            let _ = read_vtsi(variant);
        });
        Ok(())
    }
}
