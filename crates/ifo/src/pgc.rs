use crate::IfoError;
use crate::attr::{BcdTime, VmCommand};
use crate::bytes::{Reader, Writer};

const PGC_HEADER: usize = 0xEC;
const AUDIO_OFFSET: usize = 0x0C;
const AUDIO_ENTRIES: usize = 8;
const SUBPICTURE_OFFSET: usize = 0x1C;
const SUBPICTURE_ENTRIES: usize = 32;
const PALETTE_OFFSET: usize = 0xA4;
const PALETTE_ENTRIES: usize = 16;
/// The most commands a PGC may have: its pre, post and cell commands together (MPUCoder's pgc.html: "must be 128 or
/// less").
pub const MAX_PGC_COMMANDS: usize = 128;
const DEFAULT_PALETTE_ENTRY: u32 = 0x0010_8080;
/// C_CAT byte 0: the STC discontinuity flag.
const CELL_STC_DISCONTINUITY: u8 = 0x02;
/// C_CAT byte 0: the seamless playback flag.
const CELL_SEAMLESS: u8 = 0x08;
/// C_CAT byte 0: the cell block mode and type and the interleaved flag, which only the cells of an angle block (or
/// of interleaved units of several angles) have.
const CELL_ANGLES: u8 = 0xF4;

/// One PGC cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    /// VOB identifier.
    pub vob_id: u16,
    /// Cell identifier, normally 1-based.
    pub cell_id: u8,
    /// Whether this cell starts with an STC discontinuity.
    pub stc_discontinuity: bool,
    /// The seamless playback flag: the cell goes on from the one before without a pause. Off (with no STC
    /// discontinuity either) for the cell at a dual-layer disc's layer break, where the player may pause to change
    /// layers.
    pub seamless: bool,
    /// Cell playback time.
    pub playback_time: BcdTime,
    /// First VOBU start sector, relative to the title VOBS.
    pub first_sector: u32,
    /// Last VOBU start sector, relative to the title VOBS.
    pub last_vobu_start: u32,
    /// Last sector of the cell, relative to the title VOBS.
    pub last_sector: u32,
    /// Cell still time; `0xFF` means infinite.
    pub still_time: u8,
    /// M6.718: the cell command (C_PBI byte 3): 0 for none, else the number (from 1) of the PGC's cell command that
    /// runs when the cell has played (after its still time). DiscCraft's own cells have none; another tool's may
    /// (MPUCoder's pgc.html: "cell command #").
    pub command: u8,
}

/// Program chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pgc {
    /// PGC playback time.
    pub playback_time: BcdTime,
    /// Number of audio streams controlled by this PGC, 0..=8.
    pub audio_streams: u8,
    /// Number of subpicture streams controlled by this PGC, 0..=32.
    pub subpicture_streams: u8,
    /// Each subpicture stream has a second one for a 16:9 picture letterboxed on a 4:3 television (stream
    /// `subpicture_streams + n` for stream `n`; a 16:9 menu's highlights, as Encore writes one). Otherwise every
    /// display uses the same stream.
    pub letterbox_subpictures: bool,
    /// PGC still time; `0xFF` means infinite.
    pub still_time: u8,
    /// PG playback mode (byte 0xA2): 0 plays the programs in order; `0x80 | (n - 1)` plays `n` programs at
    /// random, repeating; `0xC0 | (n - 1)` shuffles `n` programs, each once.
    pub playback_mode: u8,
    /// PGC palette, each entry encoded as `00 Y Cr Cb`.
    pub palette: [u32; PALETTE_ENTRIES],
    /// Program map: entry cell number for each program, 1-based.
    pub program_entry_cells: Vec<u8>,
    /// Cells in playback order.
    pub cells: Vec<Cell>,
    /// Pre commands.
    pub pre: Vec<VmCommand>,
    /// Post commands.
    pub post: Vec<VmCommand>,
    /// Cell commands.
    pub cell_commands: Vec<VmCommand>,
    /// Prohibited user operations (PGC byte 0x08; UOP0 is bit 0). 0 allows everything.
    pub prohibited_ops: u32,
}

impl Pgc {
    /// Return the default M2 grey palette.
    pub fn default_palette() -> [u32; PALETTE_ENTRIES] {
        [DEFAULT_PALETTE_ENTRY; PALETTE_ENTRIES]
    }
}

impl Default for Pgc {
    fn default() -> Self {
        Self {
            playback_time: BcdTime([0, 0, 0, 0]),
            audio_streams: 0,
            subpicture_streams: 0,
            letterbox_subpictures: false,
            still_time: 0,
            playback_mode: 0,
            palette: Self::default_palette(),
            program_entry_cells: Vec::new(),
            cells: Vec::new(),
            pre: Vec::new(),
            post: Vec::new(),
            cell_commands: Vec::new(),
            prohibited_ops: 0,
        }
    }
}

/// Write a PGC according to the M2/M3 layout.
pub fn write_pgc(pgc: &Pgc) -> Result<Vec<u8>, IfoError> {
    validate_pgc(pgc)?;

    let programs = u8::try_from(pgc.program_entry_cells.len())
        .map_err(|_| IfoError("too many programs".to_string()))?;
    let cells =
        u8::try_from(pgc.cells.len()).map_err(|_| IfoError("too many cells".to_string()))?;

    let mut w = Writer::new();
    w.put_u8(0x02, programs);
    w.put_u8(0x03, cells);
    write_bcd(&mut w, 0x04, pgc.playback_time);
    w.put_u32(0x08, pgc.prohibited_ops);
    write_audio_control(&mut w, pgc.audio_streams)?;
    write_subpicture_control(&mut w, pgc.subpicture_streams, pgc.letterbox_subpictures)?;
    w.put_u8(0xA2, pgc.playback_mode);
    w.put_u8(0xA3, pgc.still_time);
    write_palette(&mut w, &pgc.palette)?;

    let mut offset = PGC_HEADER;
    let cmd_total = command_total(pgc)?;
    let cmd_offset = write_command_section(&mut w, &mut offset, pgc, cmd_total)?;
    let prog_offset = write_program_section(&mut w, &mut offset, pgc, programs)?;
    let cell_play_offset = write_cell_playback_section(&mut w, &mut offset, pgc, cells)?;
    let cell_pos_offset = write_cell_position_section(&mut w, &mut offset, pgc, cells)?;

    if w.len() > 0x10000 {
        return Err(IfoError("PGC too large".to_string()));
    }

    w.put_u16(0xE4, cmd_offset);
    w.put_u16(0xE6, prog_offset);
    w.put_u16(0xE8, cell_play_offset);
    w.put_u16(0xEA, cell_pos_offset);

    Ok(w.into_bytes())
}

/// Read a PGC from its byte representation.
pub fn read_pgc(data: &[u8]) -> Result<Pgc, IfoError> {
    let r = Reader::new(data);
    if data.len() < PGC_HEADER {
        return Err(IfoError("PGC too short".to_string()));
    }

    let programs = r.u8(0x02)?;
    let cells = r.u8(0x03)?;
    let playback_time = read_bcd(&r, 0x04)?;
    let prohibited_ops = r.u32(0x08)?;
    let audio_streams = read_audio_streams(&r)?;
    let (subpicture_streams, letterbox_subpictures) = read_subpicture_streams(&r)?;
    let playback_mode = r.u8(0xA2)?;
    let still_time = r.u8(0xA3)?;
    let palette = read_palette(&r)?;

    let cmd_offset = r.u16(0xE4)?;
    let prog_offset = r.u16(0xE6)?;
    let cell_play_offset = r.u16(0xE8)?;
    let cell_pos_offset = r.u16(0xEA)?;

    if (programs == 0) != (prog_offset == 0) {
        return Err(IfoError("program map offset inconsistent".to_string()));
    }
    if (cells == 0) != (cell_play_offset == 0) || (cells == 0) != (cell_pos_offset == 0) {
        return Err(IfoError("cell table offset inconsistent".to_string()));
    }

    let (pre, post, cell_commands) = if cmd_offset == 0 {
        (Vec::new(), Vec::new(), Vec::new())
    } else {
        read_command_table(&r, cmd_offset)?
    };

    let program_entry_cells = if programs == 0 {
        Vec::new()
    } else {
        read_program_map(&r, prog_offset, usize::from(programs))?
    };

    let cell_list = if cells == 0 {
        Vec::new()
    } else {
        read_cells(&r, cell_play_offset, cell_pos_offset, usize::from(cells))?
    };

    for &entry in &program_entry_cells {
        if entry == 0 || entry > cells {
            return Err(IfoError("program entry cell out of range".to_string()));
        }
    }

    Ok(Pgc {
        prohibited_ops,
        playback_time,
        audio_streams,
        subpicture_streams,
        letterbox_subpictures,
        still_time,
        playback_mode,
        palette,
        program_entry_cells,
        cells: cell_list,
        pre,
        post,
        cell_commands,
    })
}

fn validate_pgc(pgc: &Pgc) -> Result<(), IfoError> {
    if usize::from(pgc.audio_streams) > AUDIO_ENTRIES {
        return Err(IfoError("too many audio streams".to_string()));
    }
    let physical = if pgc.letterbox_subpictures {
        usize::from(pgc.subpicture_streams).saturating_mul(2)
    } else {
        usize::from(pgc.subpicture_streams)
    };
    if physical > SUBPICTURE_ENTRIES {
        return Err(IfoError("too many subpicture streams".to_string()));
    }
    if pgc.program_entry_cells.len() > 255 {
        return Err(IfoError("too many programs".to_string()));
    }
    if pgc.cells.len() > 255 {
        return Err(IfoError("too many cells".to_string()));
    }

    let cells =
        u8::try_from(pgc.cells.len()).map_err(|_| IfoError("too many cells".to_string()))?;
    for &entry in &pgc.program_entry_cells {
        if entry == 0 || entry > cells {
            return Err(IfoError("program entry cell out of range".to_string()));
        }
    }

    let commands = command_total(pgc)?;
    if commands > MAX_PGC_COMMANDS {
        return Err(IfoError(format!(
            "a program chain has {commands} commands, more than {MAX_PGC_COMMANDS}"
        )));
    }
    if pgc
        .cells
        .iter()
        .any(|cell| usize::from(cell.command) > pgc.cell_commands.len())
    {
        return Err(IfoError(
            "a cell's command past the cell commands".to_string(),
        ));
    }
    if pgc.playback_mode != 0 {
        let count = usize::from(pgc.playback_mode & 0x3F).saturating_add(1);
        if pgc.playback_mode & 0x80 == 0 || count > pgc.program_entry_cells.len() {
            return Err(IfoError("invalid PG playback mode".to_string()));
        }
    }

    for &color in &pgc.palette {
        if color & 0xff00_0000 != 0 {
            return Err(IfoError("invalid palette entry".to_string()));
        }
    }

    Ok(())
}

fn command_total(pgc: &Pgc) -> Result<usize, IfoError> {
    pgc.pre
        .len()
        .checked_add(pgc.post.len())
        .and_then(|v| v.checked_add(pgc.cell_commands.len()))
        .ok_or_else(|| IfoError("command count overflow".to_string()))
}

fn write_bcd(w: &mut Writer, offset: usize, time: BcdTime) {
    w.put_slice(offset, &time.0);
}

fn read_bcd(r: &Reader<'_>, offset: usize) -> Result<BcdTime, IfoError> {
    let s = r.slice(offset, 4)?;
    let mut a = [0u8; 4];
    for (i, slot) in a.iter_mut().enumerate() {
        if let Some(b) = s.get(i) {
            *slot = *b;
        }
    }
    Ok(BcdTime(a))
}

fn write_audio_control(w: &mut Writer, streams: u8) -> Result<(), IfoError> {
    for i in 0..usize::from(streams) {
        let delta = i
            .checked_mul(2)
            .ok_or_else(|| IfoError("offset overflow".to_string()))?;
        let pos = off(AUDIO_OFFSET, delta)?;
        let stream =
            u8::try_from(i).map_err(|_| IfoError("audio stream index too large".to_string()))?;
        w.put_u8(pos, 0x80 | stream);
        w.put_u8(off(pos, 1)?, 0);
    }
    Ok(())
}

fn write_subpicture_control(w: &mut Writer, streams: u8, letterbox: bool) -> Result<(), IfoError> {
    for i in 0..usize::from(streams) {
        let delta = i
            .checked_mul(4)
            .ok_or_else(|| IfoError("offset overflow".to_string()))?;
        let pos = off(SUBPICTURE_OFFSET, delta)?;
        let stream = u8::try_from(i)
            .map_err(|_| IfoError("subpicture stream index too large".to_string()))?;
        // The 4:3, wide, letterbox and pan&scan display streams: the same one, or a letterbox one after them all.
        let boxed = if letterbox {
            streams
                .checked_add(stream)
                .ok_or_else(|| IfoError("subpicture stream index too large".to_string()))?
        } else {
            stream
        };
        w.put_u8(pos, 0x80 | stream);
        w.put_u8(off(pos, 1)?, stream);
        w.put_u8(off(pos, 2)?, boxed);
        w.put_u8(off(pos, 3)?, stream);
    }
    Ok(())
}

fn write_palette(w: &mut Writer, palette: &[u32; PALETTE_ENTRIES]) -> Result<(), IfoError> {
    for (i, &color) in palette.iter().enumerate() {
        let delta = i
            .checked_mul(4)
            .ok_or_else(|| IfoError("offset overflow".to_string()))?;
        w.put_u32(off(PALETTE_OFFSET, delta)?, color);
    }
    Ok(())
}

fn write_command_section(
    w: &mut Writer,
    offset: &mut usize,
    pgc: &Pgc,
    total: usize,
) -> Result<u16, IfoError> {
    if total == 0 {
        return Ok(0);
    }
    let cmd_offset =
        u16::try_from(*offset).map_err(|_| IfoError("PGC offset too large".to_string()))?;
    write_command_table(w, *offset, pgc)?;
    *offset = w.len();
    Ok(cmd_offset)
}

fn write_program_section(
    w: &mut Writer,
    offset: &mut usize,
    pgc: &Pgc,
    programs: u8,
) -> Result<u16, IfoError> {
    if programs == 0 {
        return Ok(0);
    }
    let prog_offset =
        u16::try_from(*offset).map_err(|_| IfoError("PGC offset too large".to_string()))?;
    write_program_map(w, *offset, pgc)?;
    *offset = w.len();
    Ok(prog_offset)
}

fn write_cell_playback_section(
    w: &mut Writer,
    offset: &mut usize,
    pgc: &Pgc,
    cells: u8,
) -> Result<u16, IfoError> {
    if cells == 0 {
        return Ok(0);
    }
    let cell_play_offset =
        u16::try_from(*offset).map_err(|_| IfoError("PGC offset too large".to_string()))?;
    write_cell_playback(w, *offset, pgc)?;
    *offset = w.len();
    Ok(cell_play_offset)
}

fn write_cell_position_section(
    w: &mut Writer,
    offset: &mut usize,
    pgc: &Pgc,
    cells: u8,
) -> Result<u16, IfoError> {
    if cells == 0 {
        return Ok(0);
    }
    let cell_pos_offset =
        u16::try_from(*offset).map_err(|_| IfoError("PGC offset too large".to_string()))?;
    write_cell_position(w, *offset, pgc)?;
    Ok(cell_pos_offset)
}

fn write_command_table(w: &mut Writer, offset: usize, pgc: &Pgc) -> Result<(), IfoError> {
    let n_pre =
        u16::try_from(pgc.pre.len()).map_err(|_| IfoError("too many pre commands".to_string()))?;
    let n_post = u16::try_from(pgc.post.len())
        .map_err(|_| IfoError("too many post commands".to_string()))?;
    let n_cell = u16::try_from(pgc.cell_commands.len())
        .map_err(|_| IfoError("too many cell commands".to_string()))?;

    let total = usize::from(n_pre)
        .checked_add(usize::from(n_post))
        .and_then(|v| v.checked_add(usize::from(n_cell)))
        .ok_or_else(|| IfoError("command count overflow".to_string()))?;
    let end = total
        .checked_mul(8)
        .and_then(|v| v.checked_add(7))
        .ok_or_else(|| IfoError("command table overflow".to_string()))?;

    w.put_u16(offset, n_pre);
    w.put_u16(off(offset, 2)?, n_post);
    w.put_u16(off(offset, 4)?, n_cell);
    w.put_u16(
        off(offset, 6)?,
        u16::try_from(end).map_err(|_| IfoError("command table too large".to_string()))?,
    );

    let mut pos = off(offset, 8)?;
    for cmd in pgc
        .pre
        .iter()
        .chain(pgc.post.iter())
        .chain(pgc.cell_commands.iter())
    {
        w.put_slice(pos, &cmd.0);
        pos = off(pos, 8)?;
    }
    Ok(())
}

fn write_program_map(w: &mut Writer, offset: usize, pgc: &Pgc) -> Result<(), IfoError> {
    let mut pos = offset;
    for &entry in &pgc.program_entry_cells {
        w.put_u8(pos, entry);
        pos = off(pos, 1)?;
    }
    if pgc.program_entry_cells.len() % 2 == 1 {
        w.put_u8(pos, 0);
    }
    Ok(())
}

fn write_cell_playback(w: &mut Writer, offset: usize, pgc: &Pgc) -> Result<(), IfoError> {
    let mut pos = offset;
    for cell in &pgc.cells {
        // C_CAT byte 0: STC discontinuity (bit 1) at a new stream, else the seamless playback flag (bit 3) when the
        // cell goes on from the one before in the same stream without a pause; neither at a layer break.
        let category = if cell.stc_discontinuity {
            CELL_STC_DISCONTINUITY
        } else if cell.seamless {
            CELL_SEAMLESS
        } else {
            0x00
        };
        w.put_u8(pos, category);
        w.put_u8(off(pos, 1)?, 0);
        w.put_u8(off(pos, 2)?, cell.still_time);
        w.put_u8(off(pos, 3)?, cell.command);
        write_bcd(w, off(pos, 4)?, cell.playback_time);
        w.put_u32(off(pos, 8)?, cell.first_sector);
        w.put_u32(off(pos, 12)?, 0);
        w.put_u32(off(pos, 16)?, cell.last_vobu_start);
        w.put_u32(off(pos, 20)?, cell.last_sector);
        pos = off(pos, 24)?;
    }
    Ok(())
}

fn write_cell_position(w: &mut Writer, offset: usize, pgc: &Pgc) -> Result<(), IfoError> {
    let mut pos = offset;
    for cell in &pgc.cells {
        w.put_u16(pos, cell.vob_id);
        w.put_u8(off(pos, 2)?, 0);
        w.put_u8(off(pos, 3)?, cell.cell_id);
        pos = off(pos, 4)?;
    }
    Ok(())
}

fn read_audio_streams(r: &Reader<'_>) -> Result<u8, IfoError> {
    let mut mask = 0u8;
    for i in 0..AUDIO_ENTRIES {
        let delta = i
            .checked_mul(2)
            .ok_or_else(|| IfoError("offset overflow".to_string()))?;
        let pos = off(AUDIO_OFFSET, delta)?;
        let b0 = r.u8(pos)?;
        let b1 = r.u8(off(pos, 1)?)?;
        if b0 == 0 && b1 == 0 {
            continue;
        }
        let stream =
            u8::try_from(i).map_err(|_| IfoError("audio stream index too large".to_string()))?;
        if b0 == (0x80 | stream) && b1 == 0 {
            mask |= 1 << i;
        } else {
            return Err(IfoError("invalid audio stream control".to_string()));
        }
    }

    let mut count = 0usize;
    while count < AUDIO_ENTRIES && (mask & (1 << count)) != 0 {
        count += 1;
    }
    let expected = if count == AUDIO_ENTRIES {
        0xff
    } else {
        (1u16 << count) as u8 - 1
    };
    if mask != expected {
        return Err(IfoError("non-contiguous audio stream control".to_string()));
    }
    u8::try_from(count).map_err(|_| IfoError("audio stream count too large".to_string()))
}

/// The number of subpicture streams and whether each has a letterbox stream after them all.
///
/// Each entry (PGC_SPST_CTL) is the availability flag (bit 7 of byte 0), then the decoding stream number of each
/// display, 4:3, wide, letterbox and pan&scan (bits 4 to 0 of bytes 0 to 3); the other bits are reserved. DiscCraft
/// writes stream `n`'s own number for every display, or a letterbox stream after them all; another tool may number
/// them otherwise (Encore's 16:9 menu: `80 01 02 00`, a stream for each display). Those read as the count of
/// streams, without the letterbox flag.
fn read_subpicture_streams(r: &Reader<'_>) -> Result<(u8, bool), IfoError> {
    let mut mask = 0u32;
    // The letterbox stream of each, as an offset from its own (0: the same stream), in DiscCraft's layouts.
    let mut boxed = Vec::new();
    let mut own_layout = true;
    for i in 0..SUBPICTURE_ENTRIES {
        let delta = i
            .checked_mul(4)
            .ok_or_else(|| IfoError("offset overflow".to_string()))?;
        let pos = off(SUBPICTURE_OFFSET, delta)?;
        let b0 = r.u8(pos)?;
        let b1 = r.u8(off(pos, 1)?)?;
        let b2 = r.u8(off(pos, 2)?)?;
        let b3 = r.u8(off(pos, 3)?)?;
        if b0 == 0 && b1 == 0 && b2 == 0 && b3 == 0 {
            continue;
        }
        let stream = u8::try_from(i)
            .map_err(|_| IfoError("subpicture stream index too large".to_string()))?;
        if b0 & 0xE0 != 0x80 || (b1 | b2 | b3) & 0xE0 != 0 {
            return Err(IfoError("invalid subpicture stream control".to_string()));
        }
        mask |= 1u32 << i;
        match b2.checked_sub(stream) {
            Some(gap) if b0 == (0x80 | stream) && b1 == stream && b3 == stream => boxed.push(gap),
            _ => own_layout = false,
        }
    }

    let mut count = 0usize;
    while count < SUBPICTURE_ENTRIES && (mask & (1u32 << count)) != 0 {
        count += 1;
    }
    let expected = if count == SUBPICTURE_ENTRIES {
        0xffff_ffff
    } else {
        (1u32 << count) - 1
    };
    if mask != expected {
        return Err(IfoError(
            "non-contiguous subpicture stream control".to_string(),
        ));
    }
    let count = u8::try_from(count)
        .map_err(|_| IfoError("subpicture stream count too large".to_string()))?;
    // DiscCraft's letterbox layout: every stream's letterbox one `count` after it.
    let letterbox = own_layout && count > 0 && boxed.iter().all(|&each| each == count);
    Ok((count, letterbox))
}

fn read_palette(r: &Reader<'_>) -> Result<[u32; PALETTE_ENTRIES], IfoError> {
    let mut palette = [0u32; PALETTE_ENTRIES];
    for (i, slot) in palette.iter_mut().enumerate() {
        let delta = i
            .checked_mul(4)
            .ok_or_else(|| IfoError("offset overflow".to_string()))?;
        let color = r.u32(off(PALETTE_OFFSET, delta)?)?;
        if color & 0xff00_0000 != 0 {
            return Err(IfoError("invalid palette entry".to_string()));
        }
        *slot = color;
    }
    Ok(palette)
}

fn read_command_table(
    r: &Reader<'_>,
    offset: u16,
) -> Result<(Vec<VmCommand>, Vec<VmCommand>, Vec<VmCommand>), IfoError> {
    let base = usize::from(offset);
    if base < PGC_HEADER {
        return Err(IfoError("command table offset too small".to_string()));
    }

    let n_pre = r.u16(base)?;
    let n_post = r.u16(off(base, 2)?)?;
    let n_cell = r.u16(off(base, 4)?)?;
    let end = r.u16(off(base, 6)?)?;

    let total = usize::from(n_pre)
        .checked_add(usize::from(n_post))
        .and_then(|v| v.checked_add(usize::from(n_cell)))
        .ok_or_else(|| IfoError("command count overflow".to_string()))?;
    if total == 0 {
        return Err(IfoError("empty command table".to_string()));
    }

    let expected_end = total
        .checked_mul(8)
        .and_then(|v| v.checked_add(7))
        .ok_or_else(|| IfoError("command table overflow".to_string()))?;
    if u16::try_from(expected_end).map_err(|_| IfoError("command table too large".to_string()))?
        != end
    {
        return Err(IfoError("command table end address mismatch".to_string()));
    }

    let table_len = 8usize
        .checked_add(
            total
                .checked_mul(8)
                .ok_or_else(|| IfoError("command table overflow".to_string()))?,
        )
        .ok_or_else(|| IfoError("command table overflow".to_string()))?;
    if off(base, table_len)? > r.len() {
        return Err(IfoError("command table out of bounds".to_string()));
    }

    let mut pre = Vec::with_capacity(usize::from(n_pre));
    let mut post = Vec::with_capacity(usize::from(n_post));
    let mut cell_commands = Vec::with_capacity(usize::from(n_cell));

    let mut pos = off(base, 8)?;
    for _ in 0..n_pre {
        pre.push(read_vm_command(r, pos)?);
        pos = off(pos, 8)?;
    }
    for _ in 0..n_post {
        post.push(read_vm_command(r, pos)?);
        pos = off(pos, 8)?;
    }
    for _ in 0..n_cell {
        cell_commands.push(read_vm_command(r, pos)?);
        pos = off(pos, 8)?;
    }

    Ok((pre, post, cell_commands))
}

fn read_vm_command(r: &Reader<'_>, offset: usize) -> Result<VmCommand, IfoError> {
    let s = r.slice(offset, 8)?;
    let mut a = [0u8; 8];
    for (i, slot) in a.iter_mut().enumerate() {
        if let Some(b) = s.get(i) {
            *slot = *b;
        }
    }
    Ok(VmCommand(a))
}

fn read_program_map(r: &Reader<'_>, offset: u16, programs: usize) -> Result<Vec<u8>, IfoError> {
    let base = usize::from(offset);
    if base < PGC_HEADER {
        return Err(IfoError("program map offset too small".to_string()));
    }
    let padded = if programs % 2 == 1 {
        programs
            .checked_add(1)
            .ok_or_else(|| IfoError("offset overflow".to_string()))?
    } else {
        programs
    };
    if off(base, padded)? > r.len() {
        return Err(IfoError("program map out of bounds".to_string()));
    }

    let mut out = Vec::with_capacity(programs);
    for i in 0..programs {
        out.push(r.u8(off(base, i)?)?);
    }
    Ok(out)
}

fn read_cells(
    r: &Reader<'_>,
    play_offset: u16,
    pos_offset: u16,
    count: usize,
) -> Result<Vec<Cell>, IfoError> {
    let play_base = usize::from(play_offset);
    let pos_base = usize::from(pos_offset);
    if play_base < PGC_HEADER || pos_base < PGC_HEADER {
        return Err(IfoError("cell table offset too small".to_string()));
    }

    let play_len = count
        .checked_mul(24)
        .ok_or_else(|| IfoError("cell count overflow".to_string()))?;
    let pos_len = count
        .checked_mul(4)
        .ok_or_else(|| IfoError("cell count overflow".to_string()))?;
    if off(play_base, play_len)? > r.len() {
        return Err(IfoError("cell playback table out of bounds".to_string()));
    }
    if off(pos_base, pos_len)? > r.len() {
        return Err(IfoError("cell position table out of bounds".to_string()));
    }

    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let p = off(
            play_base,
            i.checked_mul(24)
                .ok_or_else(|| IfoError("offset overflow".to_string()))?,
        )?;
        let q = off(
            pos_base,
            i.checked_mul(4)
                .ok_or_else(|| IfoError("offset overflow".to_string()))?,
        )?;
        out.push(read_cell_at(r, p, q)?);
    }
    Ok(out)
}

fn read_cell_at(r: &Reader<'_>, p: usize, q: usize) -> Result<Cell, IfoError> {
    // C_CAT byte 0, from the top: the cell block mode (2 bits) and block type (2: an angle block), the seamless
    // playback flag, the interleaved flag, the STC discontinuity flag and the seamless angle change flag. DiscCraft
    // writes 0x02, 0x08 or 0x00; another tool may add the seamless angle change flag (Encore: 0x03), which only an
    // angle block uses. Angle blocks and interleaved cells (several angles) are not read.
    let category = r.u8(p)?;
    if category & CELL_ANGLES != 0 {
        return Err(IfoError(
            "a cell of an angle block or of interleaved units (several angles) is not supported"
                .to_string(),
        ));
    }
    // Byte 1 (M6.718): the restricted flag (no trick play) and other flags of another tool's cell, not read.
    // Byte 3: the cell command's number (0 for none); [`crate::Pgc`]'s cell commands hold it, and a number past them
    // is for the disc check to report.
    let still_time = r.u8(off(p, 2)?)?;
    let command = r.u8(off(p, 3)?)?;
    let playback_time = read_bcd(r, off(p, 4)?)?;
    let first_sector = r.u32(off(p, 8)?)?;
    let ilvu = r.u32(off(p, 12)?)?;
    if ilvu != 0 {
        return Err(IfoError("non-zero first ILVU end sector".to_string()));
    }
    let last_vobu_start = r.u32(off(p, 16)?)?;
    let last_sector = r.u32(off(p, 20)?)?;

    let vob_id = r.u16(q)?;
    if r.u8(off(q, 2)?)? != 0 {
        return Err(IfoError("non-zero cell position reserved byte".to_string()));
    }
    let cell_id = r.u8(off(q, 3)?)?;

    Ok(Cell {
        vob_id,
        cell_id,
        stc_discontinuity: category & CELL_STC_DISCONTINUITY != 0,
        seamless: category & CELL_SEAMLESS != 0,
        playback_time,
        first_sector,
        last_vobu_start,
        last_sector,
        still_time,
        command,
    })
}

fn off(base: usize, delta: usize) -> Result<usize, IfoError> {
    base.checked_add(delta)
        .ok_or_else(|| IfoError("offset overflow".to_string()))
}

#[cfg(test)]
mod uop_tests {
    use super::{Pgc, read_pgc, write_pgc};
    use std::error::Error;

    /// Encore's 16:9 menu PGC names a letterbox subpicture stream (wide 1, letterbox 2); DiscCraft's has the
    /// letterbox one after the others: `80 00 01 00` for one stream.
    #[test]
    fn a_letterbox_subpicture_stream_follows_the_others() -> Result<(), Box<dyn Error>> {
        let pgc = Pgc {
            subpicture_streams: 1,
            letterbox_subpictures: true,
            ..Pgc::default()
        };
        let bytes = write_pgc(&pgc)?;
        assert_eq!(
            bytes.get(0x1C..0x24),
            Some(&[0x80, 0, 1, 0, 0, 0, 0, 0][..])
        );
        let read = read_pgc(&bytes)?;
        assert_eq!(
            (read.subpicture_streams, read.letterbox_subpictures),
            (1, true)
        );

        let plain = Pgc {
            subpicture_streams: 2,
            ..Pgc::default()
        };
        let bytes = write_pgc(&plain)?;
        assert_eq!(
            bytes.get(0x1C..0x24),
            Some(&[0x80, 0, 0, 0, 0x81, 1, 1, 1][..])
        );
        assert!(!read_pgc(&bytes)?.letterbox_subpictures);
        Ok(())
    }

    #[test]
    fn prohibited_operations_are_written_at_byte_8() -> Result<(), Box<dyn Error>> {
        let pgc = Pgc {
            prohibited_ops: 0x0000_0B00,
            ..Pgc::default()
        };
        let bytes = write_pgc(&pgc)?;
        assert_eq!(bytes.get(8..12), Some(&[0x00, 0x00, 0x0B, 0x00][..]));
        assert_eq!(read_pgc(&bytes)?.prohibited_ops, 0x0000_0B00);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Cell, Pgc, read_pgc, write_pgc};
    use crate::IfoError;
    use crate::attr::{BcdTime, VmCommand};

    #[test]
    fn pgc_new_fields_round_trip() -> Result<(), IfoError> {
        let mut palette = Pgc::default_palette();
        if let Some(first) = palette.get_mut(0) {
            *first = 0x0012_3456;
        }

        let pgc = Pgc {
            prohibited_ops: 0,
            still_time: 0xFF,
            subpicture_streams: 1,
            palette,
            ..Pgc::default()
        };

        let data = write_pgc(&pgc)?;
        assert_eq!(data.get(0xA3), Some(&0xFF));
        assert_eq!(data.get(0x1C), Some(&0x80));

        let back = read_pgc(&data)?;
        assert_eq!(back, pgc);
        Ok(())
    }

    /// M6.945: pre, post and cell commands together are 128 at the most.
    #[test]
    fn a_pgc_takes_128_commands() -> Result<(), IfoError> {
        let of = |pre: usize, post: usize, cell: usize| Pgc {
            pre: vec![VmCommand([0; 8]); pre],
            post: vec![VmCommand([0; 8]); post],
            cell_commands: vec![VmCommand([0; 8]); cell],
            ..Pgc::default()
        };
        assert_eq!(read_pgc(&write_pgc(&of(100, 20, 8))?)?, of(100, 20, 8));
        assert_eq!(
            write_pgc(&of(100, 21, 8)),
            Err(IfoError(
                "a program chain has 129 commands, more than 128".to_string()
            ))
        );
        Ok(())
    }

    #[test]
    fn cell_still_time_round_trip() -> Result<(), IfoError> {
        let cell = Cell {
            vob_id: 1,
            cell_id: 1,
            stc_discontinuity: false,
            seamless: true,
            playback_time: BcdTime([0, 0, 0, 0]),
            first_sector: 0,
            last_vobu_start: 0,
            last_sector: 9,
            still_time: 0xFF,
            command: 0,
        };

        let pgc = Pgc {
            prohibited_ops: 0,
            program_entry_cells: vec![1],
            cells: vec![cell],
            ..Pgc::default()
        };

        let data = write_pgc(&pgc)?;
        let back = read_pgc(&data)?;
        assert_eq!(back, pgc);
        Ok(())
    }

    fn one_cell_pgc(stc_discontinuity: bool, seamless: bool) -> Pgc {
        Pgc {
            subpicture_streams: 1,
            program_entry_cells: vec![1],
            cells: vec![Cell {
                vob_id: 1,
                cell_id: 1,
                stc_discontinuity,
                seamless,
                playback_time: BcdTime([0, 0, 1, 0xC0]),
                first_sector: 0,
                last_vobu_start: 0,
                last_sector: 3,
                still_time: 0,
                command: 0,
            }],
            ..Pgc::default()
        }
    }

    /// DiscCraft's cell category (C_CAT byte 0): 0x02 for an STC discontinuity, else 0x08 for a seamless cell, else 0.
    #[test]
    fn the_writer_s_cell_categories() -> Result<(), IfoError> {
        for (stc, seamless, category) in [
            (true, false, 0x02),
            (true, true, 0x02),
            (false, true, 0x08),
            (false, false, 0x00),
        ] {
            let data = write_pgc(&one_cell_pgc(stc, seamless))?;
            let at = usize::from(u16::from_be_bytes([data[0xE8], data[0xE9]]));
            assert_eq!(data.get(at), Some(&category), "{stc} {seamless}");
        }
        Ok(())
    }

    /// M6.714: a cell category of another tool: Encore adds the seamless angle change flag (bit 0) to the STC
    /// discontinuity (0x03); the seamless playback flag may come with it. Angle blocks (bits 7 to 4) and interleaved
    /// cells (bit 2) are not read.
    #[test]
    fn other_cell_categories() -> Result<(), IfoError> {
        let pgc = one_cell_pgc(true, false);
        let data = write_pgc(&pgc)?;
        let at = usize::from(u16::from_be_bytes([data[0xE8], data[0xE9]]));
        for (category, stc, seamless) in [
            (0x03, true, false),
            (0x01, false, false),
            (0x09, false, true),
            (0x0A, true, true),
        ] {
            let mut other = data.clone();
            other[at] = category;
            let cell = read_pgc(&other)?.cells[0];
            assert_eq!(
                (cell.stc_discontinuity, cell.seamless),
                (stc, seamless),
                "{category:#04x}"
            );
        }
        for category in [0x52, 0x92, 0xD2, 0x06, 0x12] {
            let mut other = data.clone();
            other[at] = category;
            assert!(read_pgc(&other).is_err(), "{category:#04x}");
        }
        Ok(())
    }

    /// M6.714: a subpicture stream's display streams numbered otherwise than DiscCraft does (Encore's 16:9 menu:
    /// 4:3 stream 0, wide 1, letterbox 2, `80 01 02 00`): one stream, without DiscCraft's letterbox layout. Reserved
    /// bits and a stream that is not available are refused.
    #[test]
    fn other_subpicture_stream_numbers() -> Result<(), IfoError> {
        let data = write_pgc(&one_cell_pgc(true, false))?;
        assert_eq!(data.get(0x1C..0x20), Some(&[0x80, 0, 0, 0][..]));
        let mut encore = data.clone();
        encore[0x1C..0x20].copy_from_slice(&[0x80, 0x01, 0x02, 0x00]);
        let read = read_pgc(&encore)?;
        assert_eq!(
            (read.subpicture_streams, read.letterbox_subpictures),
            (1, false)
        );
        for entry in [[0xA0, 1, 2, 0], [0x80, 0x21, 2, 0], [0x00, 1, 2, 0]] {
            let mut other = data.clone();
            other[0x1C..0x20].copy_from_slice(&entry);
            assert!(read_pgc(&other).is_err(), "{entry:02x?}");
        }
        Ok(())
    }

    /// M6.678: a PGC of another disc is hostile (AGENTS.md rule 1): its variants read without a panic or a hang.
    #[test]
    fn hostile_pgcs_never_panic() -> Result<(), IfoError> {
        let cell = |id: u8, first: u32| Cell {
            vob_id: 1,
            cell_id: id,
            stc_discontinuity: id == 1,
            seamless: id != 1,
            playback_time: BcdTime([0, 0, 1, 0xC0]),
            first_sector: first,
            last_vobu_start: first + 10,
            last_sector: first + 20,
            still_time: 0,
            command: 0,
        };
        let pgc = Pgc {
            subpicture_streams: 1,
            program_entry_cells: vec![1, 2],
            cells: vec![cell(1, 0), cell(2, 21)],
            pre: vec![crate::attr::VmCommand([0x71, 0, 0, 1, 0, 2, 0, 0])],
            post: vec![crate::attr::VmCommand([0x30, 0x02, 0, 0, 0, 1, 0, 0])],
            cell_commands: vec![crate::attr::VmCommand([0, 0, 0, 0, 0, 0, 0, 0])],
            ..Pgc::default()
        };
        let data = write_pgc(&pgc)?;
        disccraft_test_support::hostile::for_each_variant(&data, 4000, |_, variant| {
            let _ = read_pgc(variant);
        });
        Ok(())
    }
}
