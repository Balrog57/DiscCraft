use crate::IfoError;
use crate::attr::{AudioAttr, VideoAttr};
use crate::bytes::{Reader, SECTOR, Writer, u32_from_usize};
use crate::menu::{
    CellAddress, cells_end, read_c_adt, read_pgci_ut, read_vobu_admap, vobs_before_gap,
    write_c_adt, write_pgci_ut, write_vobu_admap,
};
use crate::pgc::{Pgc, read_pgc, write_pgc};

const FP_PGC_OFFSET: usize = 0x400;
/// The title type DiscCraft writes (TT_SRPT byte 0): one sequential PGC, Jump/Link/Call commands anywhere (`1111`),
/// no user operation prohibited.
const TITLE_TYPE: u8 = 0x3C;
/// The title type of a title of more than one PGC (a parental block, M13.16): bit 6 "not one sequential PGC".
const TITLE_TYPE_PGCS: u8 = 0x7C;
const VTS_ATR_SIZE: usize = 0x308;
const VTS_ATTR_BLOCK: usize = 0x300;
const MAX_TITLES: usize = 99;
const MAX_VTS: usize = 99;
const MAX_MENU_PGC: usize = 999;
const MENU_EXISTENCE: u8 = 0x80;
const TITLE_MENU_CATEGORY: u32 = 0x8200_0000;

/// One title entry in the VMG title search pointer table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleEntry {
    /// Number of chapters (PTTs) in this title.
    pub chapters: u16,
    /// VTS number, 1-based.
    pub vts: u8,
    /// Title number within the VTS.
    pub vts_ttn: u8,
    /// Start sector of the VTS, counted from the first sector of VIDEO_TS.IFO.
    pub vts_start_sector: u32,
    /// M13.16: the parental IDs of the title's PGCs together (TT_SRPT +4, the "parental management mask"); 0 for a
    /// title without a parental block.
    pub parental_mask: u16,
}

/// The VMG_PTL_MAIT (M13.16, MPUCoder's ifo_vmg page): for each of `countries` (ISO 3166 alpha-2 codes, which a
/// player compares with its own, SPRM12) and each parental level, a 16-bit mask for the VMG and each title set
/// (US7451453B1: "the PTL_MAI table maps the current parental level into a 16-bit mask"). Every country here has the
/// same masks, written once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParentalTable {
    /// The countries, as ASCII.
    pub countries: Vec<[u8; 2]>,
    /// `levels[l - 1]`: the masks of parental level `l` (1 to 8), the VMG's then title set 1's, 2's, ….
    pub levels: [Vec<u16>; 8],
}

/// One menu PGC in the VMGM PGC information unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuPgc {
    /// Whether this is the title-menu entry PGC.
    pub title_menu: bool,
    /// The PGC itself.
    pub pgc: Pgc,
}

/// VMGM menu tables and VMGM VOBS size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmgMenus {
    /// ISO 639-1 language code for the menu language unit.
    pub language: [u8; 2],
    /// Menu PGCs in table order.
    pub pgcs: Vec<MenuPgc>,
    /// VMGM cell addresses.
    pub cells: Vec<CellAddress>,
    /// Relative start sectors of VMGM VOBUs.
    pub vobu_starts: Vec<u32>,
    /// Number of sectors occupied by VIDEO_TS.VOB.
    pub vobs_sectors: u32,
    /// The one VMGM audio stream (menus with sound), declared at VMGI_MAT 0x102 / 0x104.
    pub audio: Option<AudioAttr>,
}

/// VMGI model for M2/M3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vmgi {
    /// Titles in the title search pointer table.
    pub titles: Vec<TitleEntry>,
    /// Number of VTSs.
    pub vts_count: u8,
    /// Region mask: bit i set means region i+1 is prohibited.
    pub region_mask: u8,
    /// Provider id, written as ASCII and truncated to 32 bytes.
    pub provider: String,
    /// VMGM video attributes.
    pub video: VideoAttr,
    /// First play PGC.
    pub first_play: Pgc,
    /// One 0x300-byte VTS attribute block per VTS.
    pub vts_attrs: Vec<Vec<u8>>,
    /// Optional VMGM menu tables.
    pub menus: Option<VmgMenus>,
    /// M13.16: the parental management masks, when a title has a parental block.
    pub parental: Option<ParentalTable>,
}

/// Return the number of sectors that `write_vmgi` will produce.
pub fn vmgi_sectors(v: &Vmgi) -> Result<usize, IfoError> {
    let data = write_vmgi(v)?;
    data.len()
        .checked_div(SECTOR)
        .ok_or_else(|| IfoError("sector count overflow".to_string()))
}

/// Write a VMGI file according to the M2/M3 layout.
pub fn write_vmgi(v: &Vmgi) -> Result<Vec<u8>, IfoError> {
    validate_vmgi(v)?;

    let mut w = Writer::new();
    write_vmgi_mat(&mut w, v)?;
    w.pad_to_sector();

    let tt_ptr = w.len() / SECTOR;
    write_tt_srpt(&mut w, &v.titles)?;
    w.pad_to_sector();

    let ptl_ptr = match &v.parental {
        Some(table) => {
            let ptr = w.len() / SECTOR;
            write_ptl_mait(&mut w, table, v.vts_count)?;
            w.pad_to_sector();
            ptr
        }
        None => 0,
    };

    let vts_ptr = w.len() / SECTOR;
    write_vts_atrt(&mut w, &v.vts_attrs)?;
    w.pad_to_sector();

    let mut menu_ptrs = MenuPointers::default();
    if let Some(menus) = &v.menus {
        menu_ptrs.pgci = w.len() / SECTOR;
        write_vmgm_pgci_ut(&mut w, menus)?;
        w.pad_to_sector();
    }
    // Menus with a VOBS: its cell addresses and VOBU map (menus of commands only, as another tool's disc may have
    // them, M6.717, have neither).
    if let Some(menus) = v.menus.as_ref().filter(|menus| has_vobs(menus)) {
        menu_ptrs.c_adt = w.len() / SECTOR;
        write_c_adt(&mut w, &menus.cells)?;
        w.pad_to_sector();

        menu_ptrs.vobu = w.len() / SECTOR;
        write_vobu_admap(&mut w, &menus.vobu_starts)?;
        w.pad_to_sector();
    }

    let ifo_sectors = w.len() / SECTOR;
    finish_vmgi(
        &mut w,
        v,
        ifo_sectors,
        (tt_ptr, ptl_ptr, vts_ptr),
        menu_ptrs,
    )?;
    Ok(w.into_bytes())
}

/// Read a VMGI file and reconstruct the M2/M3 model.
pub fn read_vmgi(data: &[u8]) -> Result<Vmgi, IfoError> {
    let r = Reader::new(data);
    if data.len() < SECTOR || !data.len().is_multiple_of(SECTOR) {
        return Err(IfoError("VMGI length must be whole sectors".to_string()));
    }

    let ifo_sectors = data.len() / SECTOR;
    let header = read_vmgi_header(&r, ifo_sectors)?;
    let pointers = read_vmgi_pointers(&r, ifo_sectors, header.last_set)?;
    // Each table starts on the sector its pointer gives, inside the IFO after the VMGI_MAT, in any order (DiscCraft
    // writes TT_SRPT, VMG_PTL_MAIT, VTS_ATRT, then the menu tables; Encore puts the VMGM_PGCI_UT before the
    // VTS_ATRT); no two of them may overlap.
    let mut tables = Tables::default();

    let titles = read_tt_srpt(&r, pointers.tt, ifo_sectors, usize::from(header.vts_count))?;
    tables.add(
        "TT_SRPT",
        pointers.tt,
        checked_mul_add(titles.len(), 12, 8)?,
    )?;
    // M13.16: the parental management table, when there is one.
    let parental = match pointers.ptl {
        0 => None,
        ptr => {
            let table = read_ptl_mait(&r, ptr, ifo_sectors, header.vts_count)?;
            let masks = usize::from(header.vts_count).saturating_add(1);
            let len = checked_mul_add(table.countries.len(), 8, 8)?
                .checked_add(checked_mul_add(masks, 16, 0)?)
                .ok_or_else(|| IfoError("VMGI layout overflow".to_string()))?;
            tables.add("VMG_PTL_MAIT", ptr, len)?;
            Some(table)
        }
    };

    let vts_attrs = read_vts_atrt(&r, pointers.vts, ifo_sectors, usize::from(header.vts_count))?;
    tables.add(
        "VTS_ATRT",
        pointers.vts,
        checked_mul_add(usize::from(header.vts_count), VTS_ATR_SIZE + 4, 8)?,
    )?;
    let mut menus = read_optional_menus(&r, &pointers, ifo_sectors, &mut tables)?;
    match (&mut menus, header.menu_audio) {
        (Some(menus), audio) => menus.audio = audio,
        (None, Some(_)) => return Err(IfoError("VMGM audio without menus".to_string())),
        (None, None) => {}
    }
    let first_play = read_fp_pgc(&r)?;

    Ok(Vmgi {
        titles,
        vts_count: header.vts_count,
        region_mask: header.region_mask,
        provider: header.provider,
        video: header.video,
        first_play,
        vts_attrs,
        menus,
        parental,
    })
}

/// The tables of an IFO read so far: where each lies, so that no two overlap.
#[derive(Default)]
struct Tables {
    /// Each table's name, first byte and length.
    placed: Vec<(&'static str, usize, usize)>,
}

impl Tables {
    /// The table `name` of `len` bytes at sector `ptr`: an error when it overlaps one before.
    fn add(&mut self, name: &'static str, ptr: u32, len: usize) -> Result<(), IfoError> {
        let start = usize::try_from(ptr)
            .ok()
            .and_then(|sector| sector.checked_mul(SECTOR))
            .ok_or_else(|| IfoError("sector pointer too large".to_string()))?;
        let end = off(start, len)?;
        if let Some((other, _, _)) = self
            .placed
            .iter()
            .find(|(_, first, size)| start < first.saturating_add(*size) && *first < end)
        {
            return Err(IfoError(format!("the VMGI's {name} overlaps its {other}")));
        }
        self.placed.push((name, start, len));
        Ok(())
    }
}

#[derive(Default)]
struct MenuPointers {
    pgci: usize,
    c_adt: usize,
    vobu: usize,
}

struct VmgiHeader {
    vts_count: u8,
    region_mask: u8,
    provider: String,
    video: VideoAttr,
    last_set: u32,
    menu_audio: Option<AudioAttr>,
}

struct VmgiPointers {
    tt: u32,
    ptl: u32,
    vts: u32,
    pgci: u32,
    c_adt: u32,
    vobu: u32,
    has_menus: bool,
    /// Whether the VMGM has a VOBS (VIDEO_TS.VOB); menus of commands only have none (M6.717).
    has_vobs: bool,
    /// Its sectors and those of the gap before the BUP.
    vobs_with_gap: u32,
}

fn validate_vmgi(v: &Vmgi) -> Result<(), IfoError> {
    if v.titles.is_empty() || v.titles.len() > MAX_TITLES {
        return Err(IfoError("bad title count".to_string()));
    }
    if v.vts_count == 0 || usize::from(v.vts_count) > MAX_VTS {
        return Err(IfoError("bad VTS count".to_string()));
    }
    if v.vts_attrs.len() != usize::from(v.vts_count) {
        return Err(IfoError("VTS attribute count mismatch".to_string()));
    }
    for block in &v.vts_attrs {
        if block.len() != VTS_ATTR_BLOCK {
            return Err(IfoError("bad VTS attribute block size".to_string()));
        }
    }
    if let Some(table) = &v.parental {
        let masks = usize::from(v.vts_count).saturating_add(1);
        if table.countries.is_empty() || table.levels.iter().any(|level| level.len() != masks) {
            return Err(IfoError("bad parental management table".to_string()));
        }
    }
    for t in &v.titles {
        if t.vts == 0 || usize::from(t.vts) > usize::from(v.vts_count) {
            return Err(IfoError("title VTS out of range".to_string()));
        }
        if t.vts_ttn == 0 {
            return Err(IfoError("title number must be non-zero".to_string()));
        }
    }

    if let Some(menus) = &v.menus {
        if menus.pgcs.is_empty() || menus.pgcs.len() > MAX_MENU_PGC {
            return Err(IfoError("bad menu PGC count".to_string()));
        }
        let title_menus = menus.pgcs.iter().filter(|m| m.title_menu).count();
        if title_menus > 1 {
            return Err(IfoError("too many title menus".to_string()));
        }
        for cell in &menus.cells {
            if cell.vob_id == 0 {
                return Err(IfoError("menu cell VOB id must be non-zero".to_string()));
            }
        }
        if !has_vobs(menus) && menus.pgcs.iter().any(|menu| !menu.pgc.cells.is_empty()) {
            return Err(IfoError(
                "a VMGM PGC has cells but there is no VMGM VOBS".to_string(),
            ));
        }
    }

    Ok(())
}

fn write_vmgi_mat(w: &mut Writer, v: &Vmgi) -> Result<(), IfoError> {
    let pgc = write_pgc(&v.first_play)?;
    if pgc.len() > SECTOR - FP_PGC_OFFSET {
        return Err(IfoError("FP_PGC does not fit in sector 0".to_string()));
    }

    w.put_slice(0x000, b"DVDVIDEO-VMG");
    w.put_u16(0x020, 0x0011);
    w.put_u32(0x022, u32::from(v.region_mask) << 16);
    w.put_u16(0x026, 1);
    w.put_u16(0x028, 1);
    w.put_u8(0x02A, 1);
    w.put_u16(0x03E, u16::from(v.vts_count));
    write_provider(w, &v.provider);
    w.put_u32(0x084, 0x400);
    w.put_slice(0x100, &v.video.to_bytes());
    // VMGM audio: at most one stream, shared by every menu that has sound.
    match v.menus.as_ref().and_then(|menus| menus.audio.as_ref()) {
        Some(audio) => {
            w.put_u16(0x102, 1);
            w.put_slice(0x104, &audio.to_bytes());
        }
        None => w.put_u16(0x102, 0),
    }
    w.put_u16(0x154, 0);
    w.put_slice(FP_PGC_OFFSET, &pgc);

    let mat_end = FP_PGC_OFFSET
        .checked_add(pgc.len())
        .and_then(|e| e.checked_sub(1))
        .and_then(|e| u32::try_from(e).ok())
        .ok_or_else(|| IfoError("first play PGC too large".to_string()))?;
    w.put_u32(0x080, mat_end);
    Ok(())
}

fn finish_vmgi(
    w: &mut Writer,
    v: &Vmgi,
    ifo_sectors: usize,
    (tt_ptr, ptl_ptr, vts_ptr): (usize, usize, usize),
    menu_ptrs: MenuPointers,
) -> Result<(), IfoError> {
    let last_vtsi = ifo_sectors
        .checked_sub(1)
        .ok_or_else(|| IfoError("empty VMGI".to_string()))?;
    let vobs_sectors = match &v.menus {
        Some(menus) => usize::try_from(menus.vobs_sectors)
            .map_err(|_| IfoError("VMGM VOBS size too large".to_string()))?,
        None => 0,
    };
    let base_last_set = ifo_sectors
        .checked_mul(2)
        .and_then(|x| x.checked_sub(1))
        .ok_or_else(|| IfoError("VMG set size overflow".to_string()))?;
    let last_set = base_last_set
        .checked_add(vobs_sectors)
        .and_then(|x| x.checked_add(crate::BUP_GAP_SECTORS as usize))
        .ok_or_else(|| IfoError("VMG set size overflow".to_string()))?;

    w.put_u32(0x00C, u32_from_usize(last_set)?);
    w.put_u32(0x01C, u32_from_usize(last_vtsi)?);
    w.put_u32(0x0C4, u32_from_usize(tt_ptr)?);
    w.put_u32(0x0CC, u32_from_usize(ptl_ptr)?);
    w.put_u32(0x0D0, u32_from_usize(vts_ptr)?);

    w.put_u32(0x0C8, u32_from_usize(menu_ptrs.pgci)?);
    if v.menus.as_ref().is_some_and(has_vobs) {
        w.put_u32(0x0C0, u32_from_usize(ifo_sectors)?);
        w.put_u32(0x0D8, u32_from_usize(menu_ptrs.c_adt)?);
        w.put_u32(0x0DC, u32_from_usize(menu_ptrs.vobu)?);
        w.put_u16(0x154, 1);
    } else {
        w.put_u32(0x0C0, 0);
        w.put_u32(0x0D8, 0);
        w.put_u32(0x0DC, 0);
        w.put_u16(0x154, 0);
    }

    Ok(())
}

/// Whether the VMGM `menus` have a VOBS: menus of commands only (M6.717) have no sectors, cells or VOBUs.
fn has_vobs(menus: &VmgMenus) -> bool {
    menus.vobs_sectors > 0 || !menus.cells.is_empty() || !menus.vobu_starts.is_empty()
}

fn write_provider(w: &mut Writer, provider: &str) {
    let bytes = provider.as_bytes();
    let len = bytes.len().min(32);
    if let Some(slice) = bytes.get(..len) {
        w.put_slice(0x040, slice);
    }
}

fn write_tt_srpt(w: &mut Writer, titles: &[TitleEntry]) -> Result<(), IfoError> {
    let base = w.len();
    let n = titles.len();
    let body = checked_mul_add(n, 12, 0)?;
    let end = table_end_address(8, body)?;

    w.put_u16(
        base,
        u16::try_from(n).map_err(|_| IfoError("too many titles".to_string()))?,
    );
    w.put_u16(off(base, 2)?, 0);
    w.put_u32(off(base, 4)?, u32_from_usize(end)?);

    let mut pos = off(base, 8)?;
    for t in titles {
        w.put_u8(
            pos,
            if t.parental_mask == 0 {
                TITLE_TYPE
            } else {
                TITLE_TYPE_PGCS
            },
        );
        w.put_u8(off(pos, 1)?, 1);
        w.put_u16(off(pos, 2)?, t.chapters);
        w.put_u16(off(pos, 4)?, t.parental_mask);
        w.put_u8(off(pos, 6)?, t.vts);
        w.put_u8(off(pos, 7)?, t.vts_ttn);
        w.put_u32(off(pos, 8)?, t.vts_start_sector);
        pos = off(pos, 12)?;
    }
    Ok(())
}

/// The VMG_PTL_MAIT: the number of countries and of title sets and the end address, then for each country its code,
/// 2 reserved bytes, the offset of its table and 2 reserved bytes (8 bytes), then the one table every country points
/// at: the masks of level 8, 7, … 1, each the VMG's and every title set's.
fn write_ptl_mait(w: &mut Writer, table: &ParentalTable, vts_count: u8) -> Result<(), IfoError> {
    let base = w.len();
    let masks = usize::from(vts_count).saturating_add(1);
    let countries = table.countries.len();
    let table_offset = checked_mul_add(countries, 8, 8)?;
    let end = table_end_address(table_offset, checked_mul_add(masks, 16, 0)?)?;
    let table_offset_u16 =
        u16::try_from(table_offset).map_err(|_| IfoError("too many countries".to_string()))?;
    w.put_u16(
        base,
        u16::try_from(countries).map_err(|_| IfoError("too many countries".to_string()))?,
    );
    w.put_u16(off(base, 2)?, u16::from(vts_count));
    w.put_u32(off(base, 4)?, u32_from_usize(end)?);
    for (index, country) in table.countries.iter().enumerate() {
        let pos = off(base, checked_mul_add(index, 8, 8)?)?;
        w.put_slice(pos, country);
        w.put_u16(off(pos, 4)?, table_offset_u16);
    }
    let mut pos = off(base, table_offset)?;
    for level in table.levels.iter().rev() {
        for index in 0..masks {
            w.put_u16(pos, level.get(index).copied().unwrap_or(0));
            pos = off(pos, 2)?;
        }
    }
    Ok(())
}

fn write_vts_atrt(w: &mut Writer, attrs: &[Vec<u8>]) -> Result<(), IfoError> {
    let base = w.len();
    let n = attrs.len();
    let body = checked_mul_add(n, VTS_ATR_SIZE + 4, 0)?;
    let end = table_end_address(8, body)?;
    let atr_start = checked_mul_add(n, 4, 8)?;

    w.put_u16(
        base,
        u16::try_from(n).map_err(|_| IfoError("too many VTSs".to_string()))?,
    );
    w.put_u16(off(base, 2)?, 0);
    w.put_u32(off(base, 4)?, u32_from_usize(end)?);

    for (i, block) in attrs.iter().enumerate() {
        let offset = checked_mul_add(i, VTS_ATR_SIZE, atr_start)?;
        let offset_pos = off(base, checked_mul_add(i, 4, 8)?)?;
        w.put_u32(offset_pos, u32_from_usize(offset)?);

        let atr = off(base, offset)?;
        w.put_u32(atr, 0x307);
        w.put_u32(off(atr, 4)?, 0);
        w.put_slice(off(atr, 8)?, block);
    }
    Ok(())
}

/// The VMGM_PGCI_UT: one language unit, a title menu's entry PGC with the title menu category and the existence flag.
fn write_vmgm_pgci_ut(w: &mut Writer, menus: &VmgMenus) -> Result<(), IfoError> {
    let pgcs: Vec<(u32, &Pgc)> = menus
        .pgcs
        .iter()
        .map(|menu| {
            let category = if menu.title_menu {
                TITLE_MENU_CATEGORY
            } else {
                0
            };
            (category, &menu.pgc)
        })
        .collect();
    let existence = if menus.pgcs.iter().any(|m| m.title_menu) {
        MENU_EXISTENCE
    } else {
        0
    };
    write_pgci_ut(w, menus.language, existence, &pgcs)
}

fn read_vmgi_header(r: &Reader<'_>, ifo_sectors: usize) -> Result<VmgiHeader, IfoError> {
    if r.slice(0, 12)? != b"DVDVIDEO-VMG" {
        return Err(IfoError("bad VMGI magic".to_string()));
    }
    if r.u16(0x020)? != 0x0011 {
        return Err(IfoError("bad VMGI version".to_string()));
    }

    let expected_last_vtsi = u32_from_usize(
        ifo_sectors
            .checked_sub(1)
            .ok_or_else(|| IfoError("empty VMGI".to_string()))?,
    )?;
    if r.u32(0x01C)? != expected_last_vtsi {
        return Err(IfoError("bad VMGI last sector".to_string()));
    }

    let last_set = r.u32(0x00C)?;
    // The VMG category: its second byte (0x023) is the region mask, the others are reserved.
    let category = r.u32(0x022)?;
    if category & !0x00ff_0000u32 != 0 {
        return Err(IfoError("bad VMG category".to_string()));
    }
    let region_mask = u8::try_from((category >> 16) & 0xff)
        .map_err(|_| IfoError("bad region mask".to_string()))?;

    if r.u16(0x026)? != 1 || r.u16(0x028)? != 1 || r.u8(0x02A)? != 1 {
        return Err(IfoError("bad volume fields".to_string()));
    }

    let vts_count_u16 = r.u16(0x03E)?;
    if vts_count_u16 == 0 || usize::from(vts_count_u16) > MAX_VTS {
        return Err(IfoError("bad VTS count".to_string()));
    }
    let vts_count =
        u8::try_from(vts_count_u16).map_err(|_| IfoError("bad VTS count".to_string()))?;

    let provider = read_provider(r)?;
    if r.u32(0x080)? < 0x400 || r.u32(0x084)? != 0x400 {
        return Err(IfoError("bad VMGI_MAT addresses".to_string()));
    }

    let video = VideoAttr::from_bytes(read_array2(r, 0x100)?)?;
    let menu_audio = match r.u16(0x102)? {
        0 => None,
        1 => {
            let bytes = r.slice(0x104, 8)?;
            let bytes = <[u8; 8]>::try_from(bytes)
                .map_err(|_| IfoError("bad VMGM audio attributes".to_string()))?;
            Some(AudioAttr::from_bytes(bytes)?)
        }
        _ => return Err(IfoError("bad VMGM stream counts".to_string())),
    };

    Ok(VmgiHeader {
        vts_count,
        region_mask,
        provider,
        video,
        last_set,
        menu_audio,
    })
}

fn read_vmgi_pointers(
    r: &Reader<'_>,
    ifo_sectors: usize,
    last_set: u32,
) -> Result<VmgiPointers, IfoError> {
    let vobs = r.u32(0x0C0)?;
    let tt = r.u32(0x0C4)?;
    let pgci = r.u32(0x0C8)?;
    let vts = r.u32(0x0D0)?;
    let c_adt = r.u32(0x0D8)?;
    let vobu = r.u32(0x0DC)?;

    let ptl = r.u32(0x0CC)?;
    // The text data (VMG_TXTDT_MG, M6.717): another tool's disc may have it; DiscCraft does not read it.
    inside_ifo(r.u32(0x0D4)?, ifo_sectors, "VMG_TXTDT_MG")?;

    // The VMGM: its PGCI_UT, and with a menu VOBS (VIDEO_TS.VOB, right after the IFO) the cell addresses and the VOBU
    // map of it. M6.717: menus of commands only (another tool's title menu that jumps on to a title set's) have no
    // VOBS; the cell address and VOBU tables are then not read, whether they are there or not.
    let has_menus = pgci != 0;
    let has_vobs = match vobs {
        0 => false,
        start if start == u32_from_usize(ifo_sectors)? => true,
        _ => return Err(IfoError("bad VMGM VOBS start sector".to_string())),
    };
    if !has_menus && (has_vobs || c_adt != 0 || vobu != 0) {
        return Err(IfoError(
            "VMGM menu tables without a VMGM_PGCI_UT".to_string(),
        ));
    }
    if has_vobs && (c_adt == 0 || vobu == 0) {
        return Err(IfoError("incomplete VMGM menu pointers".to_string()));
    }
    if !has_vobs {
        inside_ifo(c_adt, ifo_sectors, "VMGM_C_ADT")?;
        inside_ifo(vobu, ifo_sectors, "VMGM_VOBU_ADMAP")?;
    }
    // The menus' subpicture stream: none or one (2-bit run-length coding, the only one there is).
    match r.u16(0x154)? {
        0 => {}
        1 if r.u8(0x156)? >> 5 == 0 => {}
        _ => return Err(IfoError("bad VMGM subpicture attributes".to_string())),
    }

    let expected_base = (ifo_sectors as u64)
        .checked_mul(2)
        .and_then(|x| x.checked_sub(1))
        .ok_or_else(|| IfoError("VMG set size overflow".to_string()))?;
    // What is between the IFO and the BUP: the menu VOBS, when there is one, and the gap (M6.900: DiscCraft's of
    // `BUP_GAP_SECTORS`, or whatever another tool left).
    let between = u64::from(last_set)
        .checked_sub(expected_base)
        .ok_or_else(|| IfoError("bad VMG set last sector".to_string()))?;
    let vobs_with_gap = if has_vobs {
        u32::try_from(between).map_err(|_| IfoError("VMGM VOBS size too large".to_string()))?
    } else {
        0
    };

    Ok(VmgiPointers {
        tt,
        ptl,
        vts,
        pgci,
        c_adt,
        vobu,
        has_menus,
        has_vobs,
        vobs_with_gap,
    })
}

/// A sector pointer to a table DiscCraft does not read, `name`: none (0) or inside the IFO.
fn inside_ifo(ptr: u32, ifo_sectors: usize, name: &str) -> Result<(), IfoError> {
    let inside = usize::try_from(ptr).is_ok_and(|sector| sector < ifo_sectors);
    if ptr != 0 && !inside {
        return Err(IfoError(format!("the {name} pointer is outside the IFO")));
    }
    Ok(())
}

fn read_optional_menus(
    r: &Reader<'_>,
    pointers: &VmgiPointers,
    ifo_sectors: usize,
    tables: &mut Tables,
) -> Result<Option<VmgMenus>, IfoError> {
    if !pointers.has_menus {
        return Ok(None);
    }

    let pgci_base = table_start(r, pointers.pgci, ifo_sectors, 1)?;
    let (unit, pgci_len) = read_pgci_ut(r, pgci_base, "VMGM_PGCI_UT")?;
    tables.add("VMGM_PGCI_UT", pointers.pgci, pgci_len)?;
    let pgcs = vmgm_pgcs(unit.pgcs, unit.existence)?;
    if !pointers.has_vobs {
        // M6.717: menus of commands only.
        if pgcs.iter().any(|menu| !menu.pgc.cells.is_empty()) {
            return Err(IfoError(
                "a VMGM PGC has cells but there is no VMGM VOBS".to_string(),
            ));
        }
        return Ok(Some(VmgMenus {
            audio: None,
            language: unit.language,
            pgcs,
            cells: Vec::new(),
            vobu_starts: Vec::new(),
            vobs_sectors: 0,
        }));
    }

    let c_adt_base = table_start(r, pointers.c_adt, ifo_sectors, 1)?;
    let (cells, c_adt_len) = read_c_adt(r, c_adt_base, "VMGM_C_ADT")?;
    tables.add("VMGM_C_ADT", pointers.c_adt, c_adt_len)?;

    let vobu_base = table_start(r, pointers.vobu, ifo_sectors, 1)?;
    let (vobu_starts, vobu_len) = read_vobu_admap(r, vobu_base, "VMGM_VOBU_ADMAP")?;
    tables.add("VMGM_VOBU_ADMAP", pointers.vobu, vobu_len)?;

    // The audio attributes live in the VMGI_MAT; `read_vmgi` fills them in.
    let vobs_sectors = vobs_before_gap(
        pointers.vobs_with_gap,
        cells_end(cells.iter().map(|cell| cell.last_sector)),
    );
    Ok(Some(VmgMenus {
        audio: None,
        language: unit.language,
        pgcs,
        cells,
        vobu_starts,
        vobs_sectors,
    }))
}

/// The VMGM's menu PGCs from their category words: an entry PGC (bit 31) is the title menu's (menu type 2, the
/// only menu of the VMGM), at most one; the low 16 bits (the parental management mask) and the reserved bits are
/// not read. The language unit's existence flag says whether there is a title menu.
fn vmgm_pgcs(pgcs: Vec<(u32, Pgc)>, existence: u8) -> Result<Vec<MenuPgc>, IfoError> {
    let mut out = Vec::with_capacity(pgcs.len());
    for (category, pgc) in pgcs {
        let title_menu = match category & 0x8F00_0000 {
            0x8200_0000 => true,
            0 => false,
            _ => return Err(IfoError("bad VMGM menu PGC category".to_string())),
        };
        out.push(MenuPgc { title_menu, pgc });
    }
    let title_menus = out.iter().filter(|menu| menu.title_menu).count();
    if title_menus > 1 {
        return Err(IfoError("too many title menus".to_string()));
    }
    let expected = if title_menus > 0 { MENU_EXISTENCE } else { 0 };
    if existence != expected {
        return Err(IfoError("bad VMGM_PGCI_UT menu existence".to_string()));
    }
    Ok(out)
}

/// The VMG_PTL_MAIT as [`write_ptl_mait`] writes it: every country pointing at one table.
fn read_ptl_mait(
    r: &Reader<'_>,
    ptr: u32,
    ifo_sectors: usize,
    vts_count: u8,
) -> Result<ParentalTable, IfoError> {
    let base = table_start(r, ptr, ifo_sectors, 1)?;
    let countries = usize::from(r.u16(base)?);
    if countries == 0 || r.u16(off(base, 2)?)? != u16::from(vts_count) {
        return Err(IfoError("bad VMG_PTL_MAIT header".to_string()));
    }
    let masks = usize::from(vts_count).saturating_add(1);
    let table_offset = checked_mul_add(countries, 8, 8)?;
    let end = table_end_address(table_offset, checked_mul_add(masks, 16, 0)?)?;
    if r.u32(off(base, 4)?)? != u32_from_usize(end)? || off(base, end)? >= r.len() {
        return Err(IfoError("bad VMG_PTL_MAIT end address".to_string()));
    }
    let mut codes = Vec::with_capacity(countries);
    for index in 0..countries {
        let pos = off(base, checked_mul_add(index, 8, 8)?)?;
        let code = r.slice(pos, 2)?;
        codes.push([
            code.first().copied().unwrap_or(0),
            code.get(1).copied().unwrap_or(0),
        ]);
        if usize::from(r.u16(off(pos, 4)?)?) != table_offset
            || r.u16(off(pos, 2)?)? != 0
            || r.u16(off(pos, 6)?)? != 0
        {
            return Err(IfoError("bad VMG_PTL_MAIT country entry".to_string()));
        }
    }
    let mut levels: [Vec<u16>; 8] = Default::default();
    let mut pos = off(base, table_offset)?;
    for level in levels.iter_mut().rev() {
        for _ in 0..masks {
            level.push(r.u16(pos)?);
            pos = off(pos, 2)?;
        }
    }
    Ok(ParentalTable {
        countries: codes,
        levels,
    })
}

fn read_tt_srpt(
    r: &Reader<'_>,
    ptr: u32,
    ifo_sectors: usize,
    vts_count: usize,
) -> Result<Vec<TitleEntry>, IfoError> {
    let base = table_start(r, ptr, ifo_sectors, 1)?;
    let n = usize::from(r.u16(base)?);
    if n == 0 || n > MAX_TITLES {
        return Err(IfoError("bad title count".to_string()));
    }
    if r.u16(off(base, 2)?)? != 0 {
        return Err(IfoError("bad TT_SRPT reserved field".to_string()));
    }

    let body = checked_mul_add(n, 12, 0)?;
    let expected_end = table_end_address(8, body)?;
    if r.u32(off(base, 4)?)? != u32_from_usize(expected_end)? {
        return Err(IfoError("bad TT_SRPT end address".to_string()));
    }

    let table_len = expected_end
        .checked_add(1)
        .ok_or_else(|| IfoError("TT_SRPT length overflow".to_string()))?;
    if off(base, table_len)? > r.len() {
        return Err(IfoError("TT_SRPT out of bounds".to_string()));
    }

    let mut titles = Vec::with_capacity(n);
    let mut pos = off(base, 8)?;
    for _ in 0..n {
        let title_type = r.u8(pos)?;
        if r.u8(off(pos, 1)?)? != 1 {
            return Err(IfoError("bad angle count".to_string()));
        }
        let chapters = r.u16(off(pos, 2)?)?;
        let parental_mask = r.u16(off(pos, 4)?)?;
        if !valid_title_type(title_type) {
            return Err(IfoError("bad title type".to_string()));
        }
        let vts = r.u8(off(pos, 6)?)?;
        let vts_ttn = r.u8(off(pos, 7)?)?;
        let vts_start_sector = r.u32(off(pos, 8)?)?;

        if vts == 0 || usize::from(vts) > vts_count || vts_ttn == 0 {
            return Err(IfoError("bad title identifiers".to_string()));
        }

        titles.push(TitleEntry {
            chapters,
            vts,
            vts_ttn,
            vts_start_sector,
            parental_mask,
        });
        pos = off(pos, 12)?;
    }
    Ok(titles)
}

/// Whether `title_type` (TT_SRPT byte 0) is one the DVD-Video format allows (MPUCoder's ifo_vmg page): bit 7
/// reserved (0); bit 6 the title is not one sequential PGC (random, shuffle, stills, loops or more than one PGC);
/// bits 5 to 2 where Jump/Link/Call commands are, `0000` none, `0101` only in pre/post commands, `1001` only in cell
/// commands, `1011` in button (and cell) commands, `1111` in all places, every other value invalid; bit 1 the user
/// operation PTT play or search (UOP1) prohibited, bit 0 time play or search (UOP0). DiscCraft writes `0x3C` (`0x7C`
/// for a parental block); Encore `0x3D`, its titles prohibiting time play and search.
fn valid_title_type(title_type: u8) -> bool {
    title_type & 0x80 == 0
        && matches!(
            (title_type >> 2) & 0x0F,
            0b0000 | 0b0101 | 0b1001 | 0b1011 | 0b1111
        )
}

fn read_vts_atrt(
    r: &Reader<'_>,
    ptr: u32,
    ifo_sectors: usize,
    expected_count: usize,
) -> Result<Vec<Vec<u8>>, IfoError> {
    let base = table_start(r, ptr, ifo_sectors, 1)?;
    let n = usize::from(r.u16(base)?);
    if n == 0 || n > MAX_VTS || n != expected_count {
        return Err(IfoError("bad VTS_ATRT count".to_string()));
    }
    if r.u16(off(base, 2)?)? != 0 {
        return Err(IfoError("bad VTS_ATRT reserved field".to_string()));
    }

    let body = checked_mul_add(n, VTS_ATR_SIZE + 4, 0)?;
    let expected_end = table_end_address(8, body)?;
    if r.u32(off(base, 4)?)? != u32_from_usize(expected_end)? {
        return Err(IfoError("bad VTS_ATRT end address".to_string()));
    }

    let table_len = expected_end
        .checked_add(1)
        .ok_or_else(|| IfoError("VTS_ATRT length overflow".to_string()))?;
    if off(base, table_len)? > r.len() {
        return Err(IfoError("VTS_ATRT out of bounds".to_string()));
    }

    let atr_start = checked_mul_add(n, 4, 8)?;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let offset = checked_mul_add(i, VTS_ATR_SIZE, atr_start)?;
        let offset_pos = off(base, checked_mul_add(i, 4, 8)?)?;
        let got = usize::try_from(r.u32(offset_pos)?)
            .map_err(|_| IfoError("VTS_ATRT offset too large".to_string()))?;
        if got != offset {
            return Err(IfoError("bad VTS_ATRT offset".to_string()));
        }

        let atr = off(base, offset)?;
        if r.u32(atr)? != 0x307 {
            return Err(IfoError("bad VTS_ATR end address".to_string()));
        }
        // The VTS category's copy: 0 unspecified, 1 karaoke (M6.719).
        if r.u32(off(atr, 4)?)? > 1 {
            return Err(IfoError("bad VTS category".to_string()));
        }

        let block = r.slice(off(atr, 8)?, VTS_ATTR_BLOCK)?.to_vec();
        out.push(block);
    }
    Ok(out)
}

fn read_fp_pgc(r: &Reader<'_>) -> Result<Pgc, IfoError> {
    let s = r.slice(FP_PGC_OFFSET, SECTOR - FP_PGC_OFFSET)?;
    read_pgc(s)
}

fn read_provider(r: &Reader<'_>) -> Result<String, IfoError> {
    let s = r.slice(0x040, 32)?;
    let mut end = s.len();
    while end > 0 {
        match s.get(end - 1) {
            Some(0) => end -= 1,
            _ => break,
        }
    }
    let trimmed = s.get(..end).unwrap_or(s);
    Ok(String::from_utf8_lossy(trimmed).into_owned())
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

fn table_start(
    r: &Reader<'_>,
    ptr: u32,
    ifo_sectors: usize,
    min_sector: usize,
) -> Result<usize, IfoError> {
    let ptr_usize =
        usize::try_from(ptr).map_err(|_| IfoError("sector pointer too large".to_string()))?;
    if ptr_usize < min_sector || ptr_usize >= ifo_sectors {
        return Err(IfoError("sector pointer outside VMGI".to_string()));
    }
    let start = ptr_usize
        .checked_mul(SECTOR)
        .ok_or_else(|| IfoError("sector offset overflow".to_string()))?;
    if start >= r.len() {
        return Err(IfoError("sector pointer outside file".to_string()));
    }
    Ok(start)
}

fn table_end_address(header: usize, body: usize) -> Result<usize, IfoError> {
    header
        .checked_add(body)
        .and_then(|x| x.checked_sub(1))
        .ok_or_else(|| IfoError("table length overflow".to_string()))
}

fn checked_mul_add(a: usize, b: usize, c: usize) -> Result<usize, IfoError> {
    a.checked_mul(b)
        .and_then(|x| x.checked_add(c))
        .ok_or_else(|| IfoError("size overflow".to_string()))
}

fn off(base: usize, delta: usize) -> Result<usize, IfoError> {
    base.checked_add(delta)
        .ok_or_else(|| IfoError("offset overflow".to_string()))
}

#[cfg(test)]
mod tests {
    use super::{
        CellAddress, MenuPgc, TitleEntry, VTS_ATTR_BLOCK, VmgMenus, Vmgi, read_vmgi, vmgi_sectors,
        write_vmgi,
    };
    use crate::IfoError;
    use crate::attr::{AudioAttr, AudioCoding, BcdTime, Standard, VideoAttr, VmCommand};
    use crate::bytes::{Reader, SECTOR};
    use crate::pgc::{Cell, Pgc};

    fn sample_vmgi() -> Vmgi {
        let mut block_a = vec![0u8; VTS_ATTR_BLOCK];
        let mut block_b = vec![0u8; VTS_ATTR_BLOCK];
        if let Some(b) = block_a.get_mut(0) {
            *b = 0x40;
        }
        if let Some(b) = block_b.get_mut(0) {
            *b = 0x50;
        }

        Vmgi {
            titles: vec![
                TitleEntry {
                    chapters: 3,
                    vts: 1,
                    vts_ttn: 1,
                    vts_start_sector: 100,
                    parental_mask: 0,
                },
                TitleEntry {
                    chapters: 2,
                    vts: 2,
                    vts_ttn: 1,
                    vts_start_sector: 200,
                    parental_mask: 0,
                },
            ],
            vts_count: 2,
            region_mask: 0,
            provider: "DiscCraft".to_string(),
            video: VideoAttr {
                standard: Standard::Ntsc,
                wide: false,
                resolution: crate::Resolution::Full,
                mpeg1: false,
            },
            first_play: Pgc {
                prohibited_ops: 0,
                pre: vec![VmCommand::jump_tt(1)],
                ..Pgc::default()
            },
            vts_attrs: vec![block_a, block_b],
            menus: None,
            parental: None,
        }
    }

    fn menu_pgc(vob_id: u16, cell_id: u8, first: u32, last: u32) -> Pgc {
        Pgc {
            prohibited_ops: 0,
            subpicture_streams: 1,
            still_time: 0xFF,
            program_entry_cells: vec![1],
            cells: vec![Cell {
                vob_id,
                cell_id,
                stc_discontinuity: false,
                seamless: true,
                playback_time: BcdTime([0, 0, 0, 0]),
                first_sector: first,
                last_vobu_start: first,
                last_sector: last,
                still_time: 0xFF,
                command: 0,
            }],
            post: vec![VmCommand::exit()],
            ..Pgc::default()
        }
    }

    fn hidden_pgc() -> Pgc {
        Pgc {
            prohibited_ops: 0,
            pre: vec![VmCommand::jump_tt(1)],
            ..Pgc::default()
        }
    }

    fn sample_menus() -> VmgMenus {
        VmgMenus {
            language: *b"en",
            pgcs: vec![
                MenuPgc {
                    title_menu: true,
                    pgc: menu_pgc(1, 1, 0, 9),
                },
                MenuPgc {
                    title_menu: false,
                    pgc: menu_pgc(2, 1, 10, 19),
                },
                MenuPgc {
                    title_menu: false,
                    pgc: hidden_pgc(),
                },
            ],
            cells: vec![
                CellAddress {
                    vob_id: 1,
                    cell_id: 1,
                    first_sector: 0,
                    last_sector: 9,
                },
                CellAddress {
                    vob_id: 2,
                    cell_id: 1,
                    first_sector: 10,
                    last_sector: 19,
                },
            ],
            vobu_starts: vec![0, 10],
            vobs_sectors: 20,
            audio: None,
        }
    }

    #[test]
    fn menu_audio_round_trips() -> Result<(), IfoError> {
        let mut v = sample_vmgi_with_menus();
        if let Some(menus) = v.menus.as_mut() {
            menus.audio = Some(AudioAttr {
                coding: AudioCoding::Lpcm,
                channels: 2,
                language: None,
                bits: 16,
                sample_rate: 48_000,
            });
        }
        let data = write_vmgi(&v)?;
        assert_eq!(data.get(0x102..0x104), Some(&[0u8, 1][..]));
        assert_eq!(read_vmgi(&data)?, v);
        Ok(())
    }

    fn sample_vmgi_with_menus() -> Vmgi {
        let mut v = sample_vmgi();
        v.menus = Some(sample_menus());
        v
    }

    /// M13.16: the parental management table: every country pointing at one table of the masks of level 8 down to
    /// 1, the VMG's and each title set's; a title with a parental block has its mask and its title type says it has
    /// more than one PGC.
    #[test]
    fn the_parental_table_round_trips() -> Result<(), IfoError> {
        let mut v = sample_vmgi();
        if let Some(title) = v.titles.first_mut() {
            title.parental_mask = 0x00FF;
        }
        let levels: [Vec<u16>; 8] = std::array::from_fn(|index| {
            let bit = 1u16 << index;
            vec![bit, bit, bit]
        });
        v.parental = Some(super::ParentalTable {
            countries: vec![*b"JP", *b"US"],
            levels,
        });
        let data = write_vmgi(&v)?;
        assert_eq!(read_vmgi(&data)?, v);

        let r = Reader::new(&data);
        let table = usize::try_from(r.u32(0x0CC)?)
            .ok()
            .and_then(|sector| sector.checked_mul(SECTOR))
            .ok_or_else(|| IfoError("test overflow".to_string()))?;
        assert!(table > 0);
        // 2 countries, 2 title sets, the end: 8 + 2 * 8 + 8 levels * 3 masks * 2 bytes - 1.
        assert_eq!(r.u16(table)?, 2);
        assert_eq!(r.u16(super::off(table, 2)?)?, 2);
        assert_eq!(r.u32(super::off(table, 4)?)?, 8 + 16 + 48 - 1);
        assert_eq!(r.slice(super::off(table, 8)?, 2)?, b"JP");
        assert_eq!(r.u16(super::off(table, 12)?)?, 24);
        assert_eq!(r.slice(super::off(table, 16)?, 2)?, b"US");
        assert_eq!(r.u16(super::off(table, 20)?)?, 24);
        // Level 8's masks first, level 1's last.
        assert_eq!(r.u16(super::off(table, 24)?)?, 0x0080);
        assert_eq!(r.u16(super::off(table, 24 + 42)?)?, 0x0001);
        // The title with a block: its title type and mask.
        let titles = usize::try_from(r.u32(0x0C4)?)
            .ok()
            .and_then(|sector| sector.checked_mul(SECTOR))
            .ok_or_else(|| IfoError("test overflow".to_string()))?;
        assert_eq!(r.u8(super::off(titles, 8)?)?, 0x7C);
        assert_eq!(r.u16(super::off(titles, 12)?)?, 0x00FF);
        assert_eq!(r.u8(super::off(titles, 20)?)?, 0x3C);
        Ok(())
    }

    #[test]
    fn round_trip_two_titles() -> Result<(), IfoError> {
        let v = sample_vmgi();
        let data = write_vmgi(&v)?;
        let back = read_vmgi(&data)?;
        assert_eq!(back, v);
        Ok(())
    }

    #[test]
    fn round_trip_with_menus() -> Result<(), IfoError> {
        let v = sample_vmgi_with_menus();
        let data = write_vmgi(&v)?;
        let back = read_vmgi(&data)?;
        assert_eq!(back, v);
        Ok(())
    }

    /// M6.900: another tool leaves another gap before the BUP than DiscCraft's 16 sectors, or none.
    #[test]
    fn another_gap_before_the_bup_reads() -> Result<(), IfoError> {
        let with_menus = sample_vmgi_with_menus();
        let vobs = with_menus.menus.as_ref().map_or(0, |m| m.vobs_sectors);
        for (v, vobs) in [(sample_vmgi(), 0), (with_menus, vobs)] {
            let data = write_vmgi(&v)?;
            let last = Reader::new(&data).u32(0x00C)?;
            let ifo = u32::try_from(vmgi_sectors(&v)?)
                .map_err(|_| IfoError("test overflow".to_string()))?;
            for gap in [0, 3, 16] {
                let other = with_u32(&data, 0x00C, last - crate::BUP_GAP_SECTORS + gap);
                assert_eq!(read_vmgi(&other)?, v, "gap {gap}");
                let places = crate::read_manager_places(&other)?;
                assert_eq!(places.set.ifo_sectors, ifo);
                assert_eq!(places.set.menu_vobs, (vobs > 0).then_some(ifo));
                assert_eq!(places.set.menu_sectors, vobs);
                assert_eq!(places.set.bup, ifo + vobs + gap);
                assert_eq!(places.title_sets, 2);
                assert_eq!(places.starts, [(1, 100), (2, 200)]);
            }
            // A BUP inside the IFO.
            let short = with_u32(&data, 0x00C, ifo);
            assert!(read_vmgi(&short).is_err());
            assert!(crate::read_manager_places(&short).is_err());
            // Cut short, empty, or a title set's.
            let cut = data.get(..data.len() - 1).unwrap_or_default();
            assert!(crate::read_manager_places(cut).is_err());
            assert!(crate::read_manager_places(&[]).is_err());
            assert!(crate::read_title_set_places(&data).is_err());
        }
        Ok(())
    }

    #[test]
    fn sectors_match_written_length() -> Result<(), IfoError> {
        let v = sample_vmgi();
        let data = write_vmgi(&v)?;
        let sectors = vmgi_sectors(&v)?;
        let expected = sectors
            .checked_mul(SECTOR)
            .ok_or_else(|| IfoError("test overflow".to_string()))?;
        assert_eq!(data.len(), expected);
        Ok(())
    }

    #[test]
    fn menu_sector_and_category() -> Result<(), IfoError> {
        let v = sample_vmgi_with_menus();
        let sectors = vmgi_sectors(&v)?;
        let data = write_vmgi(&v)?;
        let expected = sectors
            .checked_mul(SECTOR)
            .ok_or_else(|| IfoError("test overflow".to_string()))?;
        assert_eq!(data.len(), expected);

        let r = Reader::new(&data);
        let c0 = r.u32(0x0C0)?;
        assert_eq!(
            c0,
            u32::try_from(sectors).map_err(|_| IfoError("test overflow".to_string()))?
        );

        let pgci_ptr = r.u32(0x0C8)?;
        let base = usize::try_from(pgci_ptr)
            .map_err(|_| IfoError("test overflow".to_string()))?
            .checked_mul(SECTOR)
            .ok_or_else(|| IfoError("test overflow".to_string()))?;
        assert_eq!(data.get(base + 24), Some(&0x82));
        Ok(())
    }

    #[test]
    fn region_mask_and_magic() -> Result<(), IfoError> {
        let mut v = sample_vmgi();
        v.region_mask = 0x05;
        let data = write_vmgi(&v)?;
        assert_eq!(data.get(0x23), Some(&0x05));
        assert_eq!(data.get(0..12), Some(&b"DVDVIDEO-VMG"[..]));
        Ok(())
    }

    /// M6.714: the region mask is byte 0x023, the second of the VMG category (MPUCoder's ifo page): a disc that
    /// prohibits regions reads back (the reader had looked for it in byte 0x024 and refused every such disc).
    #[test]
    fn a_region_mask_reads_back() -> Result<(), IfoError> {
        let mut v = sample_vmgi();
        v.region_mask = 0xFE;
        let data = write_vmgi(&v)?;
        assert_eq!(read_vmgi(&data)?, v);
        // The other bytes of the category are reserved.
        let mut other = data.clone();
        if let Some(byte) = other.get_mut(0x24) {
            *byte = 1;
        }
        assert!(read_vmgi(&other).is_err());
        Ok(())
    }

    /// `data` with the big-endian `value` at `at`.
    fn with_u32(data: &[u8], at: usize, value: u32) -> Vec<u8> {
        let mut out = data.to_vec();
        if let Some(bytes) = out.get_mut(at..at + 4) {
            bytes.copy_from_slice(&value.to_be_bytes());
        }
        out
    }

    /// M6.717: a VMGM of commands only (another tool's title menu that jumps on to a title set's) has a PGCI_UT and
    /// no VOBS, cell addresses or VOBU map: it writes so and reads back.
    #[test]
    fn menus_of_commands_only_round_trip() -> Result<(), IfoError> {
        let mut v = sample_vmgi();
        v.menus = Some(VmgMenus {
            language: *b"en",
            pgcs: vec![MenuPgc {
                title_menu: true,
                pgc: hidden_pgc(),
            }],
            cells: Vec::new(),
            vobu_starts: Vec::new(),
            vobs_sectors: 0,
            audio: None,
        });
        let data = write_vmgi(&v)?;
        let r = Reader::new(&data);
        assert_ne!(r.u32(0x0C8)?, 0);
        for at in [0x0C0, 0x0D8, 0x0DC] {
            assert_eq!(r.u32(at)?, 0, "pointer {at:#x}");
        }
        assert_eq!(r.u16(0x154)?, 0);
        assert_eq!(read_vmgi(&data)?, v);

        // Such a disc may still point at cell address and VOBU tables, and at its text data: they are not read.
        let tt = r.u32(0x0C4)?;
        let mut other = with_u32(&data, 0x0D8, tt);
        other = with_u32(&other, 0x0DC, tt);
        other = with_u32(&other, 0x0D4, tt);
        assert_eq!(read_vmgi(&other)?, v);
        // Outside the IFO they are wrong.
        assert!(read_vmgi(&with_u32(&data, 0x0D4, 9999)).is_err());
        assert!(read_vmgi(&with_u32(&data, 0x0DC, 9999)).is_err());

        // A menu with cells needs the VOBS.
        if let Some(menu) = v.menus.as_mut().and_then(|menus| menus.pgcs.first_mut()) {
            menu.pgc = menu_pgc(1, 1, 0, 9);
        }
        assert!(write_vmgi(&v).is_err());
        Ok(())
    }

    /// M6.719: the VTS_ATRT's copy of a title set's category: 0, or 1 for another tool's karaoke title set.
    #[test]
    fn a_karaoke_title_set_category_reads() -> Result<(), IfoError> {
        let v = sample_vmgi();
        let data = write_vmgi(&v)?;
        let r = Reader::new(&data);
        let base = usize::try_from(r.u32(0x0D0)?)
            .map_err(|_| IfoError("test overflow".to_string()))?
            * SECTOR;
        let first = base
            + usize::try_from(r.u32(base + 8)?)
                .map_err(|_| IfoError("test overflow".to_string()))?;
        assert_eq!(read_vmgi(&with_u32(&data, first + 4, 1))?, v);
        assert!(read_vmgi(&with_u32(&data, first + 4, 2)).is_err());
        Ok(())
    }

    /// M6.717: the VMGM's subpicture stream: none or one, of the one coding there is (2-bit run lengths), with or
    /// without a language.
    #[test]
    fn the_menu_subpicture_attributes_read() -> Result<(), IfoError> {
        let data = write_vmgi(&sample_vmgi_with_menus())?;
        let with = |count: u16, attr: [u8; 6]| {
            let mut out = data.clone();
            if let Some(bytes) = out.get_mut(0x154..0x15C) {
                bytes[..2].copy_from_slice(&count.to_be_bytes());
                bytes[2..].copy_from_slice(&attr);
            }
            out
        };
        assert!(read_vmgi(&with(1, [0x01, 0, b'e', b'n', 0, 1])).is_ok());
        assert!(read_vmgi(&with(0, [0; 6])).is_ok());
        assert!(read_vmgi(&with(1, [0x20, 0, 0, 0, 0, 0])).is_err());
        assert!(read_vmgi(&with(2, [0; 6])).is_err());
        Ok(())
    }

    /// A VMGM VOBS needs its cell addresses and VOBU map, and tables without a PGCI_UT are not menus.
    #[test]
    fn incomplete_menu_tables_are_refused() -> Result<(), IfoError> {
        let data = write_vmgi(&sample_vmgi_with_menus())?;
        assert!(read_vmgi(&data).is_ok());
        assert!(read_vmgi(&with_u32(&data, 0x0D8, 0)).is_err());
        assert!(read_vmgi(&with_u32(&data, 0x0DC, 0)).is_err());
        assert!(read_vmgi(&with_u32(&data, 0x0C8, 0)).is_err());
        // The VOBS's sectors (in the set's size) with no VOBS.
        assert!(read_vmgi(&with_u32(&data, 0x0C0, 0)).is_err());
        Ok(())
    }

    /// The byte of `data` at `table`'s sector (its pointer at `pointer`) plus `at`.
    fn table_byte(data: &mut [u8], pointer: usize, at: usize) -> Result<&mut u8, IfoError> {
        let sector = Reader::new(data).u32(pointer)?;
        usize::try_from(sector)
            .ok()
            .and_then(|sector| sector.checked_mul(SECTOR))
            .and_then(|start| start.checked_add(at))
            .and_then(|at| data.get_mut(at))
            .ok_or_else(|| IfoError("test: no such byte".to_string()))
    }

    /// M6.714: a title's type (TT_SRPT byte 0) takes the values the format gives it: where its commands are (`0000`,
    /// `0101`, `1001`, `1011`, `1111` in bits 5 to 2), whether it is one sequential PGC (bit 6), and the user
    /// operations it prohibits (bits 1 and 0; Encore's `0x3D`, time play and search). DiscCraft's own are `0x3C` and
    /// `0x7C` (`the_parental_table_round_trips`).
    #[test]
    fn every_valid_title_type_reads() -> Result<(), IfoError> {
        let v = sample_vmgi();
        let data = write_vmgi(&v)?;
        assert_eq!(table_byte(&mut data.clone(), 0x0C4, 8).copied()?, 0x3C);
        for title_type in [0x3D, 0x3E, 0x3F, 0x00, 0x14, 0x24, 0x2C, 0x7F, 0x43] {
            let mut other = data.clone();
            *table_byte(&mut other, 0x0C4, 8)? = title_type;
            assert_eq!(read_vmgi(&other)?, v, "{title_type:#04x}");
        }
        // The reserved bit 7, and the command bits the format calls invalid.
        for title_type in [0xBC, 0x04, 0x08, 0x10, 0x20, 0x0C, 0x1C, 0x34, 0x38] {
            let mut other = data.clone();
            *table_byte(&mut other, 0x0C4, 8)? = title_type;
            assert!(read_vmgi(&other).is_err(), "{title_type:#04x}");
        }
        Ok(())
    }

    /// DiscCraft lays the VMGI out in one order, each table on the sectors after the one before: the VMGI_MAT, TT_SRPT,
    /// VMG_PTL_MAIT (with a parental block), VTS_ATRT, VMGM_PGCI_UT, VMGM_C_ADT, VMGM_VOBU_ADMAP. The reader takes
    /// the tables in any order (below); this keeps the writer's.
    #[test]
    fn the_writer_lays_the_tables_out_in_order() -> Result<(), IfoError> {
        let mut v = sample_vmgi_with_menus();
        v.parental = Some(super::ParentalTable {
            countries: vec![*b"JP"],
            levels: std::array::from_fn(|index| vec![1u16 << index; 3]),
        });
        let data = write_vmgi(&v)?;
        let r = Reader::new(&data);
        let pointers = [0x0C4, 0x0CC, 0x0D0, 0x0C8, 0x0D8, 0x0DC].map(|at| r.u32(at));
        assert_eq!(pointers, [1, 2, 3, 4, 5, 6].map(Ok));
        assert_eq!(data.len(), 7 * SECTOR);
        assert_eq!(r.u32(0x01C)?, 6);
        assert_eq!(read_vmgi(&data)?, v);
        Ok(())
    }

    /// M6.714: Encore puts the VMGM_PGCI_UT (sector 2) before the VTS_ATRT (sector 3). The tables may come in any
    /// order; two that overlap are refused.
    #[test]
    fn the_tables_may_come_in_another_order() -> Result<(), IfoError> {
        let v = sample_vmgi_with_menus();
        let data = write_vmgi(&v)?;
        let r = Reader::new(&data);
        let (vts_atrt, pgci_ut) = (r.u32(0x0D0)?, r.u32(0x0C8)?);
        assert_eq!((vts_atrt, pgci_ut), (2, 3));
        let mut swapped = data.clone();
        let sector = |n: u32| (n as usize) * SECTOR..(n as usize + 1) * SECTOR;
        swapped[sector(2)].copy_from_slice(&data[sector(3)]);
        swapped[sector(3)].copy_from_slice(&data[sector(2)]);
        swapped[0x0C8..0x0CC].copy_from_slice(&2u32.to_be_bytes());
        swapped[0x0D0..0x0D4].copy_from_slice(&3u32.to_be_bytes());
        assert_eq!(read_vmgi(&swapped)?, v);

        // The VMGM_PGCI_UT's end address past its sector, into the VTS_ATRT's: they overlap.
        let mut overlapping = swapped.clone();
        let end = u32::try_from(SECTOR + 100).map_err(|_| IfoError("test".to_string()))?;
        overlapping[2 * SECTOR + 4..2 * SECTOR + 8].copy_from_slice(&end.to_be_bytes());
        match read_vmgi(&overlapping) {
            Err(error) => assert!(error.0.contains("overlaps"), "{error}"),
            Ok(_) => panic!("overlapping tables were read"),
        }
        Ok(())
    }

    #[test]
    fn hostile_prefixes_and_corruptions() -> Result<(), IfoError> {
        let v = sample_vmgi();
        let data = write_vmgi(&v)?;
        hostile_read(&data)
    }

    #[test]
    fn hostile_prefixes_and_corruptions_with_menus() -> Result<(), IfoError> {
        let v = sample_vmgi_with_menus();
        let data = write_vmgi(&v)?;
        hostile_read(&data)
    }

    /// Every prefix (step 97) and 200 deterministic single-byte corruptions must not panic.
    fn hostile_read(data: &[u8]) -> Result<(), IfoError> {
        let mut end = 0;
        while end < data.len() {
            let _ = read_vmgi(
                data.get(..end)
                    .ok_or_else(|| IfoError("prefix".to_string()))?,
            );
            end += 97;
        }
        let mut state = 0x2545_F491u32;
        for _ in 0..200 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let pos = (state as usize) % data.len().max(1);
            let mut copy = data.to_vec();
            if let Some(b) = copy.get_mut(pos) {
                *b ^= 0xFF;
            }
            let _ = read_vmgi(&copy);
        }
        Ok(())
    }

    /// M6.678: the full hostile variants (prefixes, every byte, huge words, random changes) of a VMGI with menus.
    #[test]
    fn every_hostile_variant_reads_without_a_panic() -> Result<(), IfoError> {
        for data in [
            write_vmgi(&sample_vmgi())?,
            write_vmgi(&sample_vmgi_with_menus())?,
        ] {
            disccraft_test_support::hostile::for_each_variant(&data, 3000, |_, variant| {
                let _ = read_vmgi(variant);
            });
        }
        Ok(())
    }
}
