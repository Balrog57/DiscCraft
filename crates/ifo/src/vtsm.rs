//! A title set's menus (the VTSM): the VTSM_PGCI_UT, and with a menu VOBS (`VTS_xx_0.VOB`) its cell addresses and
//! VOBU map.
//!
//! DiscCraft keeps every menu in the VMGM, so the title set's menu domain it writes is one command-only root menu
//! (what the remote's MENU key calls during a title of that set): a PGC with no cells whose pre commands jump to the
//! VMGM (the timeline's "menu remote"), and no VTSM_VOBS, VTSM_C_ADT or VTSM_VOBU_ADMAP. Another tool's title set
//! may have its menus there (Encore: the root menu and the menus with their cells in `VTS_xx_0.VOB`); the reader
//! takes those too (M6.714), and the writer writes them (for the tests).
//!
//! Layout: as the VMGM's tables ([`crate::menu`]). The menu existence flags of a language unit: `0x80` root, `0x40`
//! subpicture, `0x20` audio, `0x10` angle, `0x08` PTT (chapter) menu; a PGC's category word: bit 31 an entry PGC,
//! bits 27 to 24 the menu it is the entry of (3 root, 4 subpicture, 5 audio, 6 angle, 7 PTT), the low 16 bits a
//! parental management mask (MPUCoder's ifo_vts page).

use crate::IfoError;
use crate::bytes::{Reader, Writer};
use crate::menu::{CellAddress, read_pgci_ut, write_pgci_ut};
use crate::pgc::Pgc;

/// The root menu's type (a category word's bits 27 to 24, the remote's MENU key during a title).
pub const ROOT_MENU: u8 = 3;
/// The highest menu type a title set's menu has (7, the PTT (chapter) menu).
const LAST_MENU: u8 = 7;

/// One PGC of a title set's menus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VtsMenuPgc {
    /// The menu it is the entry PGC of: [`ROOT_MENU`] (3), 4 subpicture, 5 audio, 6 angle, 7 PTT (chapter); `None`
    /// for a PGC that is no menu's entry (one the others link to).
    pub entry: Option<u8>,
    /// The PGC itself.
    pub pgc: Pgc,
}

/// A title set's menus (VTSM): its first language unit's PGCs, and with a menu VOBS their cell addresses and VOBU
/// map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VtsMenus {
    /// ISO 639 language code of the menu language unit.
    pub language: [u8; 2],
    /// The PGCs, in order (VTSM PGCN 1, 2, …).
    pub pgcs: Vec<VtsMenuPgc>,
    /// The VTSM_C_ADT; empty without a menu VOBS.
    pub cells: Vec<CellAddress>,
    /// Relative start sectors of the menu VOBS's VOBUs (VTSM_VOBU_ADMAP); empty without one.
    pub vobu_starts: Vec<u32>,
    /// Sectors of the menu VOBS (`VTS_xx_0.VOB`); 0 for none, when no PGC has cells.
    pub vobs_sectors: u32,
}

impl VtsMenus {
    /// DiscCraft's command-only root menu: `pgc` (no cells), the entry of the root menu, in language unit
    /// `language`.
    #[must_use]
    pub fn command_root(language: [u8; 2], pgc: Pgc) -> Self {
        Self {
            language,
            pgcs: vec![VtsMenuPgc {
                entry: Some(ROOT_MENU),
                pgc,
            }],
            cells: Vec::new(),
            vobu_starts: Vec::new(),
            vobs_sectors: 0,
        }
    }

    /// The root menu's entry PGC (what the remote's MENU key calls during a title of the set).
    #[must_use]
    pub fn root(&self) -> Option<&Pgc> {
        self.pgcs
            .iter()
            .find(|menu| menu.entry == Some(ROOT_MENU))
            .map(|menu| &menu.pgc)
    }

    /// The language unit's menu existence flags: a flag for each menu with an entry PGC.
    fn existence(&self) -> u8 {
        self.pgcs
            .iter()
            .filter_map(|menu| menu.entry)
            .fold(0, |flags, menu| flags | existence_flag(menu))
    }
}

/// The existence flag of menu type `menu` (3 to 7): `0x80` for the root menu down to `0x08` for the PTT menu.
fn existence_flag(menu: u8) -> u8 {
    0x80u8
        .checked_shr(u32::from(menu.saturating_sub(ROOT_MENU)))
        .unwrap_or(0)
}

/// Write the VTSM_PGCI_UT of `menus` at the end of `w`. Without a menu VOBS no PGC may have cells.
pub(crate) fn write_vtsm_pgci_ut(w: &mut Writer, menus: &VtsMenus) -> Result<(), IfoError> {
    if menus.vobs_sectors == 0
        && menus
            .pgcs
            .iter()
            .any(|menu| !menu.pgc.cells.is_empty() || !menu.pgc.program_entry_cells.is_empty())
    {
        return Err(IfoError(
            "a title set's menu PGC has cells but the set has no menu VOBS".to_string(),
        ));
    }
    if menus.pgcs.is_empty() {
        return Err(IfoError("a title set's menus need a PGC".to_string()));
    }
    let mut pgcs = Vec::with_capacity(menus.pgcs.len());
    for menu in &menus.pgcs {
        let category = match menu.entry {
            None => 0,
            Some(kind @ ROOT_MENU..=LAST_MENU) => 0x8000_0000 | (u32::from(kind) << 24),
            Some(_) => return Err(IfoError("bad title set menu type".to_string())),
        };
        pgcs.push((category, &menu.pgc));
    }
    write_pgci_ut(w, menus.language, menus.existence(), &pgcs)
}

/// Read the VTSM_PGCI_UT at byte `base`: its PGCs (the cell tables and the VOBS are the caller's) and its length.
pub(crate) fn read_vtsm_pgci_ut(
    r: &Reader<'_>,
    base: usize,
) -> Result<(VtsMenus, usize), IfoError> {
    let (unit, len) = read_pgci_ut(r, base, "VTSM_PGCI_UT")?;
    let mut pgcs = Vec::with_capacity(unit.pgcs.len());
    for (category, pgc) in unit.pgcs {
        let entry = if category & 0x8000_0000 == 0 {
            None
        } else {
            match u8::try_from((category >> 24) & 0x0F) {
                Ok(kind @ ROOT_MENU..=LAST_MENU) if category & 0x7000_0000 == 0 => Some(kind),
                _ => return Err(IfoError("bad VTSM menu PGC category".to_string())),
            }
        };
        pgcs.push(VtsMenuPgc { entry, pgc });
    }
    let menus = VtsMenus {
        language: unit.language,
        pgcs,
        cells: Vec::new(),
        vobu_starts: Vec::new(),
        vobs_sectors: 0,
    };
    if unit.existence != menus.existence() {
        return Err(IfoError("bad VTSM_PGCI_UT menu existence".to_string()));
    }
    Ok((menus, len))
}

#[cfg(test)]
mod tests {
    use super::{VtsMenuPgc, VtsMenus, read_vtsm_pgci_ut, write_vtsm_pgci_ut};
    use crate::attr::VmCommand;
    use crate::bytes::{Reader, Writer};
    use crate::pgc::Pgc;
    use std::error::Error;

    fn root_menu() -> VtsMenus {
        VtsMenus::command_root(
            *b"en",
            Pgc {
                prohibited_ops: 0,
                // JumpSS VMGM PGCN 2
                pre: vec![VmCommand([0x30, 0x06, 0x00, 0x02, 0x00, 0xC0, 0x00, 0x00])],
                ..Pgc::default()
            },
        )
    }

    #[test]
    fn root_menu_round_trips() -> Result<(), Box<dyn Error>> {
        let mut w = Writer::new();
        w.put_slice(0, &[0xAA; 6]);
        write_vtsm_pgci_ut(&mut w, &root_menu())?;
        let bytes = w.into_bytes();
        let r = Reader::new(&bytes);
        // One language unit, the root menu flag, and the entry category of a root menu.
        assert_eq!(bytes.get(6..8), Some(&[0, 1][..]));
        assert_eq!(bytes.get(6 + 11), Some(&0x80));
        assert_eq!(bytes.get(6 + 16 + 8), Some(&0x83));
        assert_eq!(read_vtsm_pgci_ut(&r, 6)?.0, root_menu());
        Ok(())
    }

    #[test]
    fn a_root_menu_with_cells_is_refused() {
        let mut menu = root_menu();
        if let Some(root) = menu.pgcs.first_mut() {
            root.pgc.program_entry_cells = vec![1];
        }
        let mut w = Writer::new();
        assert!(write_vtsm_pgci_ut(&mut w, &menu).is_err());
    }

    /// M6.714: another tool's menus: an entry PGC of the root menu and others that are no entry, in one language
    /// unit whose existence flag says the root menu (Encore: `83 00 00 00`, then `00 00 00 00` twice, flag `0x80`).
    #[test]
    fn menus_of_several_pgcs_round_trip() -> Result<(), Box<dyn Error>> {
        let mut menus = root_menu();
        menus.pgcs.push(VtsMenuPgc {
            entry: None,
            pgc: Pgc {
                pre: vec![VmCommand([0x20, 0x04, 0, 0, 0, 0, 0, 1])],
                ..Pgc::default()
            },
        });
        menus.pgcs.push(VtsMenuPgc {
            entry: Some(7),
            pgc: Pgc::default(),
        });
        let mut w = Writer::new();
        write_vtsm_pgci_ut(&mut w, &menus)?;
        let bytes = w.into_bytes();
        // The root and PTT menus' flags; the entries' categories.
        assert_eq!(bytes.get(11), Some(&0x88));
        assert_eq!(bytes.get(16 + 8..16 + 12), Some(&[0x83, 0, 0, 0][..]));
        assert_eq!(bytes.get(16 + 16..16 + 20), Some(&[0, 0, 0, 0][..]));
        assert_eq!(bytes.get(16 + 24..16 + 28), Some(&[0x87, 0, 0, 0][..]));
        let (back, len) = read_vtsm_pgci_ut(&Reader::new(&bytes), 0)?;
        assert_eq!(back, menus);
        assert_eq!(len, bytes.len());
        assert_eq!(back.root(), menus.pgcs.first().map(|menu| &menu.pgc));

        // A flag that disagrees with the entries, or a menu type a title set has not, is refused.
        let mut wrong = bytes.clone();
        if let Some(flag) = wrong.get_mut(11) {
            *flag = 0x80;
        }
        assert!(read_vtsm_pgci_ut(&Reader::new(&wrong), 0).is_err());
        let mut wrong = bytes;
        if let Some(category) = wrong.get_mut(16 + 24) {
            *category = 0x82;
        }
        assert!(read_vtsm_pgci_ut(&Reader::new(&wrong), 0).is_err());
        Ok(())
    }

    #[test]
    fn damaged_tables_are_errors_not_panics() -> Result<(), Box<dyn Error>> {
        let mut w = Writer::new();
        write_vtsm_pgci_ut(&mut w, &root_menu())?;
        let bytes = w.into_bytes();
        for cut in [0, 1, 7, 15, 20, 40, bytes.len() - 1] {
            let short = bytes.get(..cut).unwrap_or_default();
            assert!(read_vtsm_pgci_ut(&Reader::new(short), 0).is_err());
        }
        let mut wrong = bytes.clone();
        if let Some(byte) = wrong.get_mut(4 + 3) {
            *byte = 0xFF;
        }
        assert!(read_vtsm_pgci_ut(&Reader::new(&wrong), 0).is_err());
        Ok(())
    }
}
