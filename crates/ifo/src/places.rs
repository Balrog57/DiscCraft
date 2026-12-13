//! Where an IFO says the files of its set are (M6.900): the menu VOBS, the title VOBS and the BUP, and for
//! `VIDEO_TS.IFO` every title set, in sectors. A player goes by these on a disc, not by the files' names, so an image
//! made from a `VIDEO_TS` folder of another tool must put the files there. Only the addresses are read (VMGI_MAT and
//! VTSI_MAT 0x00C, 0x01C, 0x0C0, 0x0C4, the cell address tables' last sectors and the TT_SRPT's title set starts,
//! docs/formats/dvd-video.md): what else another tool's IFO has does not matter here.

use crate::IfoError;
use crate::bytes::{Reader, SECTOR, u32_from_usize};

/// Where a set's files are, counted in sectors from its IFO's first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetPlaces {
    /// The IFO's sectors.
    pub ifo_sectors: u32,
    /// Where the menu VOBS (`VIDEO_TS.VOB`, `VTS_xx_0.VOB`) starts; `None` when the set has none.
    pub menu_vobs: Option<u32>,
    /// The menu VOBS's sectors up to the end of its last cell (0 without one).
    pub menu_sectors: u32,
    /// Where the title VOBS (`VTS_xx_1.VOB` and on) starts; `None` for the video manager.
    pub title_vobs: Option<u32>,
    /// The title VOBS's sectors up to the end of its last cell (0 for the video manager).
    pub title_sectors: u32,
    /// Where the BUP starts: it is as long as the IFO and ends the set.
    pub bup: u32,
}

/// The places [`read_manager_places`] reads from `VIDEO_TS.IFO`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagerPlaces {
    /// The video manager's own files.
    pub set: SetPlaces,
    /// How many title sets the disc has.
    pub title_sets: u16,
    /// Each title set a title is in and where it starts, counted in sectors from `VIDEO_TS.IFO`'s first (a set once).
    pub starts: Vec<(u8, u32)>,
}

/// The sectors of an IFO, which its file must have all of.
fn ifo_sectors(r: &Reader<'_>, magic: &[u8]) -> Result<u32, IfoError> {
    if r.slice(0, 12).ok() != Some(magic) {
        return Err(IfoError("it is not an IFO (damaged?)".to_string()));
    }
    let sectors = r
        .u32(0x01C)?
        .checked_add(1)
        .ok_or_else(|| IfoError("bad last sector".to_string()))?;
    let have = u32_from_usize(r.len() / SECTOR)?;
    if have < sectors {
        return Err(IfoError(format!(
            "it is cut short ({have} of its {sectors} sectors)"
        )));
    }
    Ok(sectors)
}

/// The sectors of a VOBS up to the end of its last cell, from its cell address table (C_ADT) at the IFO's sector
/// `pointer`.
fn vobs_sectors(r: &Reader<'_>, pointer: u32) -> Result<u32, IfoError> {
    let base = usize::try_from(pointer)
        .ok()
        .and_then(|sector| sector.checked_mul(SECTOR))
        .ok_or_else(|| IfoError("cell address table out of range".to_string()))?;
    // The VOBs' number (2 bytes), 2 reserved, the table's last byte, then 12 bytes a cell: VOB and cell ID, reserved,
    // the first and the last sector.
    let last_byte = usize::try_from(r.u32(base.saturating_add(4))?).unwrap_or(usize::MAX);
    let cells = last_byte.saturating_sub(7) / 12;
    let mut end = 0_u32;
    for cell in 0..cells {
        let last = r.u32(base.saturating_add(8 + cell * 12 + 8))?;
        end = end.max(last.saturating_add(1));
    }
    Ok(end)
}

fn set_places(r: &Reader<'_>, ifo_sectors: u32) -> Result<SetPlaces, IfoError> {
    let last = r.u32(0x00C)?;
    let bup = last
        .checked_add(1)
        .and_then(|end| end.checked_sub(ifo_sectors))
        .filter(|bup| *bup >= ifo_sectors)
        .ok_or_else(|| IfoError("bad last sector of the set".to_string()))?;
    let menu_vobs = Some(r.u32(0x0C0)?).filter(|start| *start != 0);
    Ok(SetPlaces {
        ifo_sectors,
        menu_vobs,
        menu_sectors: match menu_vobs {
            Some(_) => vobs_sectors(r, r.u32(0x0D8)?)?,
            None => 0,
        },
        title_vobs: None,
        title_sectors: 0,
        bup,
    })
}

/// Where the title set's files are, from its `VTS_xx_0.IFO`.
///
/// # Errors
///
/// When `data` is no title set's IFO, is cut short, or its addresses do not hold.
pub fn read_title_set_places(data: &[u8]) -> Result<SetPlaces, IfoError> {
    let r = Reader::new(data);
    let sectors = ifo_sectors(&r, b"DVDVIDEO-VTS")?;
    let mut places = set_places(&r, sectors)?;
    places.title_vobs = Some(r.u32(0x0C4)?);
    places.title_sectors = vobs_sectors(&r, r.u32(0x0E0)?)?;
    Ok(places)
}

/// Where the video manager's files and the title sets are, from `VIDEO_TS.IFO`.
///
/// # Errors
///
/// When `data` is no video manager's IFO, is cut short, or its addresses do not hold.
pub fn read_manager_places(data: &[u8]) -> Result<ManagerPlaces, IfoError> {
    let r = Reader::new(data);
    let sectors = ifo_sectors(&r, b"DVDVIDEO-VMG")?;
    let set = set_places(&r, sectors)?;
    // The TT_SRPT: the titles' number (2 bytes), 2 reserved, the table's last byte, then 12 bytes a title: its title
    // set at 6, the set's start at 8.
    let table = usize::try_from(r.u32(0x0C4)?)
        .ok()
        .and_then(|sector| sector.checked_mul(SECTOR))
        .ok_or_else(|| IfoError("title table out of range".to_string()))?;
    let mut starts: Vec<(u8, u32)> = Vec::new();
    for title in 0..usize::from(r.u16(table)?) {
        let entry = table.saturating_add(8 + title * 12);
        let set = r.u8(entry.saturating_add(6))?;
        let start = r.u32(entry.saturating_add(8))?;
        if !starts.iter().any(|(other, _)| *other == set) {
            starts.push((set, start));
        }
    }
    Ok(ManagerPlaces {
        set,
        title_sets: r.u16(0x03E)?,
        starts,
    })
}
