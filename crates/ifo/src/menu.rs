//! The tables both menu domains (the VMGM in `VIDEO_TS.IFO`, a title set's VTSM in its `VTS_xx_0.IFO`) have the same
//! way: the PGCI unit table (PGCI_UT: language units of menu PGCs), the cell address table (C_ADT) and the VOBU
//! address map (VOBU_ADMAP). Layouts from MPUCoder's ifo, ifo_vmg and ifo_vts pages (see docs/formats/dvd-video.md).
//!
//! PGCI_UT: the number of language units, 2 reserved bytes, the end address (relative to the table), then per unit 8
//! bytes: the ISO 639 language code, a reserved byte (code extension), the menu existence flags, the offset of the
//! unit (from the table). A language unit (LU): the number of PGCs, 2 reserved bytes, its end address (relative to
//! the unit), then per PGC 8 bytes: the category word and the offset of the PGC (from the unit); the PGCs follow.
//! DiscCraft writes one unit; a player picks one by its menu language, so the first unit is the one read (another
//! tool may write more).

use crate::IfoError;
use crate::bytes::{Reader, Writer, u32_from_usize};
use crate::pgc::{Pgc, read_pgc, write_pgc};

/// The most PGCs one language unit may list.
const MAX_UNIT_PGCS: usize = 999;
/// Where the one language unit DiscCraft writes starts: after the table header and its one search pointer.
const UNIT_OFFSET: usize = 16;

/// One VMGM or VTSM cell address entry (C_ADT).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellAddress {
    /// VOB identifier.
    pub vob_id: u16,
    /// Cell identifier.
    pub cell_id: u8,
    /// First sector of the cell, relative to the menu VOBS.
    pub first_sector: u32,
    /// Last sector of the cell, relative to the menu VOBS.
    pub last_sector: u32,
}

/// The sectors of a VOBS up to the end of its last cell, from its cells' last sectors.
pub(crate) fn cells_end(last_sectors: impl Iterator<Item = u32>) -> u32 {
    last_sectors
        .map(|last| last.saturating_add(1))
        .max()
        .unwrap_or(0)
}

/// The sectors of a VOBS whose set has `with_gap` sectors between its start and the BUP, its last cell ending at
/// `cells_end` (M6.900). The IFO gives only the two together, and the gap is the tool's choice: DiscCraft and Encore
/// leave [`crate::BUP_GAP_SECTORS`]; another tool may leave fewer or none, which shows as cells that go on into them.
pub(crate) fn vobs_before_gap(with_gap: u32, cells_end: u32) -> u32 {
    let usual = with_gap.saturating_sub(crate::BUP_GAP_SECTORS);
    if (usual..=with_gap).contains(&cells_end) {
        cells_end
    } else {
        usual
    }
}

/// The language unit of a PGCI_UT as read: the first one.
pub(crate) struct LanguageUnit {
    /// Its ISO 639 language code.
    pub(crate) language: [u8; 2],
    /// Its menu existence flags.
    pub(crate) existence: u8,
    /// Each PGC's category word and the PGC, in search pointer order (PGCN 1, 2, …).
    pub(crate) pgcs: Vec<(u32, Pgc)>,
}

/// Write a PGCI_UT of one language unit (`language`, `existence`, the `pgcs` with their category words) at the end of
/// `w`.
pub(crate) fn write_pgci_ut(
    w: &mut Writer,
    language: [u8; 2],
    existence: u8,
    pgcs: &[(u32, &Pgc)],
) -> Result<(), IfoError> {
    let base = w.len();
    let mut datas = Vec::with_capacity(pgcs.len());
    for (_, pgc) in pgcs {
        datas.push(write_pgc(pgc)?);
    }
    let entries_len = checked_mul_add(pgcs.len(), 8, 8)?;
    let mut lu_len = entries_len;
    for data in &datas {
        lu_len = at(lu_len, data.len())?;
    }
    let table_len = at(UNIT_OFFSET, lu_len)?;

    w.put_u16(base, 1);
    w.put_u16(at(base, 2)?, 0);
    w.put_u32(at(base, 4)?, end_address(table_len)?);
    w.put_u16(at(base, 8)?, u16::from_be_bytes(language));
    w.put_u8(at(base, 10)?, 0);
    w.put_u8(at(base, 11)?, existence);
    w.put_u32(at(base, 12)?, u32_from_usize(UNIT_OFFSET)?);

    let lu = at(base, UNIT_OFFSET)?;
    w.put_u16(
        lu,
        u16::try_from(pgcs.len()).map_err(|_| IfoError("too many menu PGCs".to_string()))?,
    );
    w.put_u16(at(lu, 2)?, 0);
    w.put_u32(at(lu, 4)?, end_address(lu_len)?);
    let mut offset = entries_len;
    for (index, ((category, _), data)) in pgcs.iter().zip(&datas).enumerate() {
        let entry = at(lu, checked_mul_add(index, 8, 8)?)?;
        w.put_u32(entry, *category);
        w.put_u32(at(entry, 4)?, u32_from_usize(offset)?);
        w.put_slice(at(lu, offset)?, data);
        offset = at(offset, data.len())?;
    }
    Ok(())
}

/// Read the PGCI_UT `what` (`VMGM_PGCI_UT`, `VTSM_PGCI_UT`) at byte `base`: its first language unit and the table's
/// length. The search pointers may come in any order and share a PGC: each PGC runs from its offset to the next PGC's
/// (or the end of the unit).
pub(crate) fn read_pgci_ut(
    r: &Reader<'_>,
    base: usize,
    what: &str,
) -> Result<(LanguageUnit, usize), IfoError> {
    let bad = |field: &str| IfoError(format!("bad {what} {field}"));
    let units = usize::from(r.u16(base)?);
    if units == 0 {
        return Err(bad("language unit count"));
    }
    if r.u16(at(base, 2)?)? != 0 {
        return Err(bad("reserved field"));
    }
    let table_len = read_table_len(r, at(base, 4)?, base)?;
    let language = [r.u8(at(base, 8)?)?, r.u8(at(base, 9)?)?];
    if r.u8(at(base, 10)?)? != 0 {
        return Err(bad("reserved byte"));
    }
    let existence = r.u8(at(base, 11)?)?;
    let lu_offset =
        usize::try_from(r.u32(at(base, 12)?)?).map_err(|_| bad("language unit offset"))?;
    if lu_offset < checked_mul_add(units, 8, 8)? || lu_offset >= table_len {
        return Err(bad("language unit offset"));
    }

    let lu = at(base, lu_offset)?;
    let n = usize::from(r.u16(lu)?);
    if n == 0 || n > MAX_UNIT_PGCS {
        return Err(bad("menu PGC count"));
    }
    if r.u16(at(lu, 2)?)? != 0 {
        return Err(bad("language unit reserved field"));
    }
    let lu_len = read_table_len(r, at(lu, 4)?, lu)?;
    let entries_len = checked_mul_add(n, 8, 8)?;
    if lu_len < entries_len || at(lu_offset, lu_len)? > table_len {
        return Err(bad("language unit length"));
    }

    let mut entries = Vec::with_capacity(n);
    for index in 0..n {
        let entry = at(lu, checked_mul_add(index, 8, 8)?)?;
        let category = r.u32(entry)?;
        let offset = usize::try_from(r.u32(at(entry, 4)?)?).map_err(|_| bad("menu PGC offset"))?;
        if offset < entries_len || offset >= lu_len {
            return Err(bad("menu PGC offset"));
        }
        entries.push((category, offset));
    }
    let mut starts: Vec<usize> = entries.iter().map(|&(_, offset)| offset).collect();
    starts.sort_unstable();
    starts.dedup();

    let mut pgcs = Vec::with_capacity(n);
    for &(category, offset) in &entries {
        let end = starts
            .iter()
            .copied()
            .find(|&start| start > offset)
            .unwrap_or(lu_len);
        let len = end
            .checked_sub(offset)
            .ok_or_else(|| bad("menu PGC length"))?;
        pgcs.push((category, read_pgc(r.slice(at(lu, offset)?, len)?)?));
    }
    Ok((
        LanguageUnit {
            language,
            existence,
            pgcs,
        },
        table_len,
    ))
}

/// Write a C_ADT of `cells` (sorted by VOB id and cell id) at the end of `w`.
pub(crate) fn write_c_adt(w: &mut Writer, cells: &[CellAddress]) -> Result<(), IfoError> {
    let base = w.len();
    let mut sorted = cells.to_vec();
    sorted.sort_by(|a, b| a.vob_id.cmp(&b.vob_id).then(a.cell_id.cmp(&b.cell_id)));
    let n_vob_ids = distinct_vob_ids(&sorted)?;
    let end = end_address(checked_mul_add(sorted.len(), 12, 8)?)?;

    w.put_u16(
        base,
        u16::try_from(n_vob_ids).map_err(|_| IfoError("too many VOB ids".to_string()))?,
    );
    w.put_u16(at(base, 2)?, 0);
    w.put_u32(at(base, 4)?, end);

    let mut pos = at(base, 8)?;
    for cell in &sorted {
        // C_ADT entry: u16 VOB id, u8 cell id, u8 reserved, u32 first sector, u32 last sector.
        w.put_u16(pos, cell.vob_id);
        w.put_u8(at(pos, 2)?, cell.cell_id);
        w.put_u8(at(pos, 3)?, 0);
        w.put_u32(at(pos, 4)?, cell.first_sector);
        w.put_u32(at(pos, 8)?, cell.last_sector);
        pos = at(pos, 12)?;
    }
    Ok(())
}

/// Read the C_ADT `what` (`VMGM_C_ADT`, `VTSM_C_ADT`) at byte `base`: its cells and its length.
pub(crate) fn read_c_adt(
    r: &Reader<'_>,
    base: usize,
    what: &str,
) -> Result<(Vec<CellAddress>, usize), IfoError> {
    let bad = |field: &str| IfoError(format!("bad {what} {field}"));
    let n_vob_ids = usize::from(r.u16(base)?);
    if r.u16(at(base, 2)?)? != 0 {
        return Err(bad("reserved field"));
    }

    let table_len = read_table_len(r, at(base, 4)?, base)?;
    let body = table_len.checked_sub(8).ok_or_else(|| bad("length"))?;
    if body % 12 != 0 {
        return Err(bad("entry count"));
    }

    let n_cells = body / 12;
    let mut cells = Vec::with_capacity(n_cells);
    let mut pos = at(base, 8)?;
    let mut previous: Option<(u16, u8)> = None;
    let mut distinct = 0usize;
    for _ in 0..n_cells {
        let vob_id = r.u16(pos)?;
        let cell_id = r.u8(at(pos, 2)?)?;
        if r.u8(at(pos, 3)?)? != 0 {
            return Err(bad("reserved byte"));
        }
        if vob_id == 0 {
            return Err(IfoError("menu cell VOB id must be non-zero".to_string()));
        }
        match previous {
            Some((vob, cell)) if (vob_id, cell_id) <= (vob, cell) => {
                return Err(IfoError(format!("{what} cells not sorted")));
            }
            Some((vob, _)) if vob == vob_id => {}
            _ => distinct = distinct.saturating_add(1),
        }
        previous = Some((vob_id, cell_id));
        cells.push(CellAddress {
            vob_id,
            cell_id,
            first_sector: r.u32(at(pos, 4)?)?,
            last_sector: r.u32(at(pos, 8)?)?,
        });
        pos = at(pos, 12)?;
    }

    if n_vob_ids != distinct {
        return Err(bad("VOB id count"));
    }
    Ok((cells, table_len))
}

/// Write a VOBU_ADMAP of `starts` at the end of `w`.
pub(crate) fn write_vobu_admap(w: &mut Writer, starts: &[u32]) -> Result<(), IfoError> {
    let base = w.len();
    w.put_u32(base, end_address(checked_mul_add(starts.len(), 4, 4)?)?);
    let mut pos = at(base, 4)?;
    for &start in starts {
        w.put_u32(pos, start);
        pos = at(pos, 4)?;
    }
    Ok(())
}

/// Read the VOBU_ADMAP `what` (`VMGM_VOBU_ADMAP`, `VTSM_VOBU_ADMAP`) at byte `base`: its VOBU starts and its length.
pub(crate) fn read_vobu_admap(
    r: &Reader<'_>,
    base: usize,
    what: &str,
) -> Result<(Vec<u32>, usize), IfoError> {
    let table_len = read_table_len(r, base, base)?;
    let body = table_len
        .checked_sub(4)
        .ok_or_else(|| IfoError(format!("bad {what} length")))?;
    if body % 4 != 0 {
        return Err(IfoError(format!("bad {what} entry count")));
    }

    let n = body / 4;
    let mut starts = Vec::with_capacity(n);
    let mut pos = at(base, 4)?;
    for _ in 0..n {
        starts.push(r.u32(pos)?);
        pos = at(pos, 4)?;
    }
    Ok((starts, table_len))
}

/// The length of the table at `base` whose end address (its last byte, relative to `base`) is at `end_offset`;
/// the table must end inside the file.
pub(crate) fn read_table_len(
    r: &Reader<'_>,
    end_offset: usize,
    base: usize,
) -> Result<usize, IfoError> {
    let end = r.u32(end_offset)?;
    let len = usize::try_from(
        end.checked_add(1)
            .ok_or_else(|| IfoError("table length overflow".to_string()))?,
    )
    .map_err(|_| IfoError("table length too large".to_string()))?;
    if at(base, len)? > r.len() {
        return Err(IfoError("table out of bounds".to_string()));
    }
    Ok(len)
}

fn distinct_vob_ids(cells: &[CellAddress]) -> Result<usize, IfoError> {
    let mut count = 0usize;
    let mut previous: Option<u16> = None;
    for cell in cells {
        if previous != Some(cell.vob_id) {
            count = count
                .checked_add(1)
                .ok_or_else(|| IfoError("VOB id count overflow".to_string()))?;
            previous = Some(cell.vob_id);
        }
    }
    Ok(count)
}

/// The end address of a table of `len` bytes (the offset of its last byte).
fn end_address(len: usize) -> Result<u32, IfoError> {
    u32_from_usize(
        len.checked_sub(1)
            .ok_or_else(|| IfoError("empty table".to_string()))?,
    )
}

fn checked_mul_add(a: usize, b: usize, c: usize) -> Result<usize, IfoError> {
    a.checked_mul(b)
        .and_then(|x| x.checked_add(c))
        .ok_or_else(|| IfoError("size overflow".to_string()))
}

fn at(base: usize, delta: usize) -> Result<usize, IfoError> {
    base.checked_add(delta)
        .ok_or_else(|| IfoError("offset overflow".to_string()))
}

#[cfg(test)]
mod tests {
    use super::{read_pgci_ut, write_pgci_ut};
    use crate::IfoError;
    use crate::attr::VmCommand;
    use crate::bytes::{Reader, Writer};
    use crate::pgc::Pgc;

    fn pgc_with(command: u8) -> Pgc {
        Pgc {
            pre: vec![VmCommand([
                0x30, 0x02, 0x00, 0x00, 0x00, command, 0x00, 0x00,
            ])],
            ..Pgc::default()
        }
    }

    /// A PGCI_UT of one language unit of two PGCs (categories 0x8200_0000 and 0), as the writer lays it out.
    fn two_pgcs() -> Result<(Vec<u8>, Pgc, Pgc), IfoError> {
        let (a, b) = (pgc_with(1), pgc_with(2));
        let mut w = Writer::new();
        write_pgci_ut(&mut w, *b"en", 0x80, &[(0x8200_0000, &a), (0, &b)])?;
        Ok((w.into_bytes(), a, b))
    }

    fn put_u32(data: &mut [u8], at: usize, value: u32) {
        data[at..at + 4].copy_from_slice(&value.to_be_bytes());
    }

    fn get_u32(data: &[u8], at: usize) -> u32 {
        u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
    }

    #[test]
    fn the_writer_s_table_reads_back() -> Result<(), IfoError> {
        let (data, a, b) = two_pgcs()?;
        let (unit, len) = read_pgci_ut(&Reader::new(&data), 0, "VMGM_PGCI_UT")?;
        assert_eq!(len, data.len());
        assert_eq!(unit.language, *b"en");
        assert_eq!(unit.existence, 0x80);
        assert_eq!(unit.pgcs, vec![(0x8200_0000, a), (0, b)]);
        // One language unit at byte 16, its search pointers in PGC order.
        assert_eq!(get_u32(&data, 12), 16);
        assert!(get_u32(&data, 16 + 12) < get_u32(&data, 16 + 20));
        Ok(())
    }

    /// M6.714: the search pointers give each PGC's offset; nothing makes them follow the PGCs' order, and two may
    /// point at one PGC (a PGC is read up to the next one in the unit).
    #[test]
    fn search_pointers_in_another_order_or_shared() -> Result<(), IfoError> {
        let (data, a, b) = two_pgcs()?;
        let (first, second) = (get_u32(&data, 16 + 12), get_u32(&data, 16 + 20));

        let mut swapped = data.clone();
        put_u32(&mut swapped, 16 + 12, second);
        put_u32(&mut swapped, 16 + 20, first);
        let (unit, _) = read_pgci_ut(&Reader::new(&swapped), 0, "VTSM_PGCI_UT")?;
        assert_eq!(unit.pgcs, vec![(0x8200_0000, b.clone()), (0, a.clone())]);

        let mut shared = data.clone();
        put_u32(&mut shared, 16 + 20, first);
        let (unit, _) = read_pgci_ut(&Reader::new(&shared), 0, "VTSM_PGCI_UT")?;
        assert_eq!(unit.pgcs, vec![(0x8200_0000, a.clone()), (0, a)]);

        // Still inside the unit, after its search pointers.
        for offset in [0, 8 + 2 * 8 - 1, get_u32(&data, 16 + 4) + 1] {
            let mut bad = data.clone();
            put_u32(&mut bad, 16 + 20, offset);
            assert!(read_pgci_ut(&Reader::new(&bad), 0, "VTSM_PGCI_UT").is_err());
        }
        Ok(())
    }

    /// M6.714: a table of two language units (a menu language each): the first one is read.
    #[test]
    fn the_first_of_two_language_units_is_read() -> Result<(), IfoError> {
        let (data, a, b) = two_pgcs()?;
        let unit = &data[16..];
        let unit_len = u32::try_from(unit.len()).map_err(|_| IfoError("test".to_string()))?;
        let mut table = vec![0x00, 0x02, 0x00, 0x00];
        table.extend_from_slice(&(24 + 2 * unit_len - 1).to_be_bytes());
        table.extend_from_slice(&[b'e', b'n', 0x00, 0x80]);
        table.extend_from_slice(&24u32.to_be_bytes());
        table.extend_from_slice(&[b'f', b'r', 0x00, 0x80]);
        table.extend_from_slice(&(24 + unit_len).to_be_bytes());
        table.extend_from_slice(unit);
        table.extend_from_slice(unit);

        let (read, len) = read_pgci_ut(&Reader::new(&table), 0, "VMGM_PGCI_UT")?;
        assert_eq!(len, table.len());
        assert_eq!(read.language, *b"en");
        assert_eq!(read.pgcs, vec![(0x8200_0000, a), (0, b)]);

        // The first unit may not start among the search pointers.
        let mut bad = table.clone();
        put_u32(&mut bad, 12, 16);
        assert!(read_pgci_ut(&Reader::new(&bad), 0, "VMGM_PGCI_UT").is_err());
        Ok(())
    }

    #[test]
    fn damaged_tables_are_errors_not_panics() -> Result<(), IfoError> {
        let (data, _, _) = two_pgcs()?;
        disccraft_test_support::hostile::for_each_variant(&data, 2000, |_, variant| {
            let _ = read_pgci_ut(&Reader::new(variant), 0, "VMGM_PGCI_UT");
        });
        Ok(())
    }
}
