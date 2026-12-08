//! The DVD VM instructions: the instruction table of docs/formats/dvd-video.md §8.1, and (M6.715) the rest of the
//! public instruction set as MPUCoder's "Virtual Machine Instruction Set" and "Virtual Machine Jumps and Calls" pages
//! give it (dvd.sourceforge.net/dvdinfo vmi.html and vmi-jmp.html, 2026-12-08): the compare of every instruction type,
//! the jumps and calls into a title set's menus and titles, the links of a menu domain, and the set operations with
//! a link after them. The combined instructions (types 4 to 6: set, compare and link in one) are not simulated.
//!
//! Operands, by byte (0 to 7): an instruction's type in bits 7–5 of byte 0; a compare's operation in bits 6–4 of
//! byte 1 (bit 7: against an immediate value), a link or jump in its bits 3–0. Types 0 and 1 compare register byte 3
//! with the value in bytes 4–5 or the register in byte 5; a jump (type 1, byte 0 `0x30`) and a SetSystem (type 2)
//! compare registers byte 6 and byte 7; a Set (type 3) compares register byte 2 with the value in bytes 6–7 or the
//! register in byte 7. A link's operand is in bytes 6–7. A register byte names GPRM 0 to 15, or SPRM `n` as
//! `0x80 + n`.

use super::{Context, Exec, Location, MenuRef, Phase, Vm, byte, u16_be, unsupported};
use crate::VmError;
use crate::invalid;
use crate::model::Cmd;

/// The JumpSS / CallSS domain of byte 5's bits 7–6.
const DOMAIN_FIRST_PLAY: u8 = 0;
const DOMAIN_VMGM_MENU: u8 = 1;
const DOMAIN_VTSM: u8 = 2;
/// The title menu, the VMGM's one menu type (JumpSS / CallSS VMGM menu 2).
const TITLE_MENU: u8 = 2;

impl Vm<'_> {
    pub(super) fn execute(&mut self, cmd: Cmd) -> Result<Exec, VmError> {
        match byte(&cmd, 0)? {
            0x00 => self.special(&cmd),
            0x20 => {
                if !self.condition(&cmd)? {
                    return Ok(Exec::Continue);
                }
                self.link(&cmd, byte(&cmd, 1)? & 0x0F)
            }
            0x30 => self.jump(&cmd),
            0x40..=0x5F => self.set_system(&cmd),
            0x60..=0x7F => self.set(&cmd),
            _ => Err(unsupported(&cmd)),
        }
    }

    /// The compare of a type 0 or 1 instruction: register byte 3 against bytes 4–5 or register byte 5. With no
    /// compare, true.
    fn condition(&self, cmd: &Cmd) -> Result<bool, VmError> {
        let op1 = byte(cmd, 1)?;
        let op = (op1 >> 4) & 0x07;
        if op == 0 {
            return Ok(true);
        }
        let left = self.register(byte(cmd, 3)?)?;
        let right = if op1 & 0x80 != 0 {
            u16_be(cmd, 4)?
        } else {
            self.register(byte(cmd, 5)?)?
        };
        compare(op, left, right)
    }

    /// Type 0: NOP, Goto, Break, SetTmpPML.
    fn special(&mut self, cmd: &Cmd) -> Result<Exec, VmError> {
        if !self.condition(cmd)? {
            return Ok(Exec::Continue);
        }
        match byte(cmd, 1)? & 0x0F {
            0 => Ok(Exec::Continue),
            1 => self.goto_line(byte(cmd, 7)?),
            // Break: the rest of the command list is skipped.
            2 => {
                self.ip = self.command_count(self.context)?;
                Ok(Exec::Continue)
            }
            3 => self.set_tmp_pml(cmd),
            _ => Err(unsupported(cmd)),
        }
    }

    /// `SetTmpPML level, line`: when the viewer agrees, the player's parental level becomes `level` and the
    /// commands go on at `line`; else they go on at the next command.
    fn set_tmp_pml(&mut self, cmd: &Cmd) -> Result<Exec, VmError> {
        if !self.parental_accept {
            return Ok(Exec::Continue);
        }
        let level = byte(cmd, 6)? & 0x0F;
        if let Some(slot) = self.sprm.get_mut(13) {
            *slot = u16::from(level);
        }
        self.goto_line(byte(cmd, 7)?)
    }

    /// Goes on at `line` (from 1) of the commands being run.
    fn goto_line(&mut self, line: u8) -> Result<Exec, VmError> {
        if line == 0 {
            return Err(invalid("Goto line is zero"));
        }

        let count = self.command_count(self.context)?;
        let line_index = usize::from(line);
        if line_index > count {
            return Err(invalid("Goto line out of range"));
        }

        self.ip = line_index
            .checked_sub(1)
            .ok_or_else(|| invalid("Goto line underflow"))?;
        Ok(Exec::Continue)
    }

    /// Link `kind` (0 none, 1 a link subset, 4 LinkPGCN, 5 LinkPTTN, 6 LinkPGN, 7 LinkCN) with its operand in bytes
    /// 6–7 (a button to highlight in bits 7–2 of byte 6).
    fn link(&mut self, cmd: &Cmd, kind: u8) -> Result<Exec, VmError> {
        let button = byte(cmd, 6)? >> 2;
        match kind {
            0 => Ok(Exec::Continue),
            1 => self.link_subset(cmd, byte(cmd, 7)? & 0x1F, button),
            4 => self.link_pgcn(cmd, u16_be(cmd, 6)?),
            5 => self.link_ptt(u16_be(cmd, 6)? & 0x03FF),
            6 => self.link_program(u16::from(byte(cmd, 7)?), button),
            // LinkCN: a cell of the PGC. In a menu, the menu stays; the VM keeps no cells of a title.
            7 if self.require_menu().is_ok() => self.stay_in_menu(button),
            _ => Err(unsupported(cmd)),
        }
    }

    /// A link subset instruction (byte 7's bits 4–0): RSM, and in a menu the links within its PGC.
    fn link_subset(&mut self, cmd: &Cmd, code: u8, button: u8) -> Result<Exec, VmError> {
        match code {
            0 => Ok(Exec::Continue),
            0x10 => self.resume_title(),
            // LinkTopCell, LinkNextCell, LinkPrevCell, LinkTopPG, LinkNextPG, LinkPrevPG: the menu stays on screen.
            1..=3 | 5..=7 if self.require_menu().is_ok() => self.stay_in_menu(button),
            // LinkTopPGC: the menu's PGC again from its pre commands.
            9 if self.require_menu().is_ok() => {
                let menu = self.require_menu()?;
                if button != 0 {
                    self.highlight = Some(button);
                }
                self.link_menu(menu)?;
                Ok(Exec::Continue)
            }
            // LinkTailPGC: the PGC's post commands.
            0x0D => {
                self.context = match self.context {
                    Context::Menu { menu, .. } | Context::Button { menu, .. } => Context::Menu {
                        menu,
                        phase: Phase::Post,
                    },
                    Context::Title { title, .. } => Context::Title {
                        title,
                        phase: Phase::Post,
                    },
                    _ => return Err(unsupported(cmd)),
                };
                self.ip = 0;
                Ok(Exec::Continue)
            }
            // The cells and programs of a title, and the PGC's next, previous and go-up links, which the VM does not
            // keep.
            _ => Err(unsupported(cmd)),
        }
    }

    /// `RSM` (M6.528): back to the title at the point the menu was called from it with the MENU key; with nowhere to
    /// go back to, nothing happens and the menu stays.
    fn resume_title(&mut self) -> Result<Exec, VmError> {
        if matches!(self.context, Context::Title { .. }) {
            return Err(invalid("RSM outside a menu"));
        }
        if let Some((title, chapter)) = self.resume.take() {
            self.highlight = None;
            self.location = Location::Title { title, chapter };
        }
        Ok(Exec::Stop)
    }

    /// `LinkPGCN p`: PGC `p` of the domain. In a title set's menus, its menu PGC `p`; DiscCraft's domains, VMGM PGC
    /// `p` (its title set root menu only jumps to the VMGM). The highlighted button stays.
    fn link_pgcn(&mut self, cmd: &Cmd, pgcn: u16) -> Result<Exec, VmError> {
        let menu = match self.context {
            Context::Menu { menu, .. } | Context::Button { menu, .. } => MenuRef {
                vts: menu.vts,
                pgcn,
            },
            Context::FirstPlay | Context::RootMenu { .. } => MenuRef::vmgm(pgcn),
            // A title's other PGCs: the VM keeps only each title's entry PGC.
            Context::Title { .. } => return Err(unsupported(cmd)),
        };
        self.link_menu(menu)?;
        Ok(Exec::Continue)
    }

    /// `LinkPTTN p`: chapter `p` of the title whose pre commands run.
    fn link_ptt(&mut self, ptt: u16) -> Result<Exec, VmError> {
        let title = self.require_title_pre()?;
        self.link_pgn(title, ptt)?;
        Ok(Exec::Stop)
    }

    /// `LinkPGN p`: in a menu (a motion menu looping from its loop point), playback goes on at that program and the
    /// menu stays on screen, without its pre commands; in a title's pre commands, the title starts at chapter `p`.
    fn link_program(&mut self, program: u16, button: u8) -> Result<Exec, VmError> {
        if self.require_menu().is_ok() {
            return self.stay_in_menu(button);
        }
        let title = self.require_title_pre()?;
        self.link_pgn(title, program)?;
        Ok(Exec::Stop)
    }

    /// The menu whose commands run stays on screen (a link within its PGC), with `button` highlighted when it is
    /// not 0; already on screen with no button named, the viewer's selection stays.
    fn stay_in_menu(&mut self, button: u8) -> Result<Exec, VmError> {
        let menu = self.require_menu()?;
        if button != 0 {
            self.highlight = Some(button);
        }
        match MenuRef::shown(self.location) {
            Some((shown, _)) if shown == menu && button == 0 => {}
            _ => self.display_menu(menu)?,
        }
        Ok(Exec::Stop)
    }

    /// A jump (byte 0 `0x30`): Exit, JumpTT, JumpVTS_TT, JumpVTS_PTT, JumpSS, CallSS, with a compare of registers
    /// byte 6 and byte 7.
    fn jump(&mut self, cmd: &Cmd) -> Result<Exec, VmError> {
        let op1 = byte(cmd, 1)?;
        let op = (op1 >> 4) & 0x07;
        if op != 0
            && !compare(
                op,
                self.register(byte(cmd, 6)?)?,
                self.register(byte(cmd, 7)?)?,
            )?
        {
            return Ok(Exec::Continue);
        }
        match op1 & 0x0F {
            0 => Ok(Exec::Continue),
            1 => {
                self.location = Location::Stopped;
                Ok(Exec::Stop)
            }
            2 => {
                self.enter_title(byte(cmd, 5)?)?;
                Ok(Exec::Continue)
            }
            3 => self.jump_vts_title(byte(cmd, 5)?, None),
            5 => self.jump_vts_title(byte(cmd, 5)?, Some(u16_be(cmd, 2)? & 0x03FF)),
            6 => self.jump_ss(cmd),
            8 => self.call_ss(cmd),
            _ => Err(unsupported(cmd)),
        }
    }

    /// `JumpVTS_TT ttn` / `JumpVTS_PTT ttn, ptt`: title `ttn` of the title set whose menu or title runs, from its
    /// start or at chapter `ptt`.
    fn jump_vts_title(&mut self, ttn: u8, ptt: Option<u16>) -> Result<Exec, VmError> {
        let vts = self
            .current_vts()
            .ok_or_else(|| invalid("JumpVTS_TT outside a title set"))?;
        let title = self.title_in_set(vts, ttn)?;
        self.enter_title(title)?;
        self.start_chapter = ptt;
        Ok(Exec::Continue)
    }

    /// `JumpSS`: to the first play PGC, a VMGM menu (the title menu), a title set's menu (`vts` in byte 4, its title
    /// `ttn` in byte 3, the menu in byte 5's bits 3–0) or a VMGM PGC (bytes 2–3), by byte 5's bits 7–6.
    fn jump_ss(&mut self, cmd: &Cmd) -> Result<Exec, VmError> {
        let target = byte(cmd, 5)?;
        let menu = target & 0x0F;
        match target >> 6 {
            DOMAIN_FIRST_PLAY => self.enter_first_play(),
            DOMAIN_VMGM_MENU => self.enter_menu(MenuRef::vmgm(self.vmgm_menu(menu)?))?,
            DOMAIN_VTSM => {
                let (vts, ttn) = (byte(cmd, 4)?, byte(cmd, 3)?);
                let pgcn = self
                    .title_set(vts)?
                    .entry(menu)
                    .ok_or_else(|| invalid("the title set has no such menu"))?;
                // SPRM4 and SPRM5: the title the menu is for.
                if let Ok(title) = self.title_in_set(vts, ttn) {
                    if let Some(slot) = self.sprm.get_mut(4) {
                        *slot = u16::from(title);
                    }
                    if let Some(slot) = self.sprm.get_mut(5) {
                        *slot = u16::from(ttn);
                    }
                }
                self.enter_menu(MenuRef { vts, pgcn })?;
            }
            _ => self.enter_menu(MenuRef::vmgm(u16_be(cmd, 2)?))?,
        }
        Ok(Exec::Continue)
    }

    /// `CallSS` (from a title): to the first play PGC, a VMGM menu, the menu of the title's own title set (byte 5's
    /// bits 3–0) or a VMGM PGC (bytes 2–3). The resume cell (byte 4) is not kept: the MENU key keeps the resume
    /// point, and a title whose end calls a menu is not resumed.
    fn call_ss(&mut self, cmd: &Cmd) -> Result<Exec, VmError> {
        let target = byte(cmd, 5)?;
        let menu = target & 0x0F;
        match target >> 6 {
            DOMAIN_FIRST_PLAY => self.enter_first_play(),
            DOMAIN_VMGM_MENU => self.enter_menu(MenuRef::vmgm(self.vmgm_menu(menu)?))?,
            DOMAIN_VTSM => {
                let vts = self
                    .current_vts()
                    .ok_or_else(|| invalid("CallSS to a title set menu outside a title set"))?;
                let pgcn = self
                    .title_set(vts)?
                    .entry(menu)
                    .ok_or_else(|| invalid("the title set has no such menu"))?;
                self.enter_menu(MenuRef { vts, pgcn })?;
            }
            _ => self.enter_menu(MenuRef::vmgm(u16_be(cmd, 2)?))?,
        }
        Ok(Exec::Continue)
    }

    fn enter_first_play(&mut self) {
        self.context = Context::FirstPlay;
        self.ip = 0;
        self.highlight = None;
    }

    /// The VMGM PGC of VMGM menu `menu`: the title menu's.
    fn vmgm_menu(&self, menu: u8) -> Result<u16, VmError> {
        match (menu, self.model.title_menu) {
            (TITLE_MENU, Some(pgcn)) => Ok(pgcn),
            (TITLE_MENU, None) => Err(invalid("the disc has no title menu")),
            _ => Err(invalid("no such VMGM menu")),
        }
    }

    /// Type 2, SetSystem (byte 0's bit 4: immediate operands; bits 3–0: SetSTN 1, SetNVTMR 2, SetGPRMMD 3,
    /// SetAMXMD 4, SetHL_BTNN 6), with a compare or a link after it.
    fn set_system(&mut self, cmd: &Cmd) -> Result<Exec, VmError> {
        let op0 = byte(cmd, 0)?;
        let op1 = byte(cmd, 1)?;
        let (op, link) = ((op1 >> 4) & 0x07, op1 & 0x0F);
        if op != 0 && link != 0 {
            return Err(unsupported(cmd));
        }
        if op != 0
            && !compare(
                op,
                self.register(byte(cmd, 6)?)?,
                self.register(byte(cmd, 7)?)?,
            )?
        {
            return Ok(Exec::Continue);
        }
        let direct = op0 & 0x10 != 0;
        match op0 & 0x0F {
            0 => {}
            1 => self.set_stn(cmd, direct)?,
            2 => {
                // SetNVTMR: the navigation timer (SPRM9) and its PGC (SPRM10). The VM keeps no time, so it never
                // runs out.
                let seconds = if direct {
                    u16_be(cmd, 2)?
                } else {
                    self.register(byte(cmd, 3)?)?
                };
                self.set_sprm(9, seconds);
                self.set_sprm(10, u16_be(cmd, 4)?);
            }
            3 => {
                // SetGPRMMD: a GPRM (byte 5's bits 3–0) from a value or a register; its counter mode (byte 5's bit
                // 7) is not simulated.
                let value = if direct {
                    u16_be(cmd, 2)?
                } else {
                    self.register(byte(cmd, 3)?)?
                };
                self.set_gprm(byte(cmd, 5)? & 0x0F, value)?;
            }
            4 => {
                let value = if direct {
                    u16_be(cmd, 4)?
                } else {
                    self.gprm_value(byte(cmd, 5)? & 0x0F)?
                };
                self.set_sprm(11, value);
            }
            6 if direct => self.set_highlight(byte(cmd, 4)?)?,
            6 => self.set_highlight_gprm(byte(cmd, 5)?)?,
            _ => return Err(unsupported(cmd)),
        }
        self.link(cmd, link)
    }

    fn set_sprm(&mut self, number: usize, value: u16) {
        if let Some(slot) = self.sprm.get_mut(number) {
            *slot = value;
        }
    }

    /// `SetSTN`: each of bytes 3 (audio), 4 (subpicture with its display flag in bit 6) and 5 (angle) replaces its
    /// register when its top bit is set, with the value in its other bits, or (not `direct`) the GPRM they name.
    fn set_stn(&mut self, cmd: &Cmd, direct: bool) -> Result<(), VmError> {
        for (index, sprm, mask) in [(3, 1, 0x07), (4, 2, 0x7F), (5, 3, 0x7F)] {
            let field = byte(cmd, index)?;
            if field & 0x80 == 0 {
                continue;
            }
            let value = if direct {
                u16::from(field)
            } else {
                self.gprm_value(field & 0x0F)?
            };
            self.set_sprm(sprm, value & mask);
        }
        Ok(())
    }

    /// `SetHL_BTNN` with the value in bytes 4–5 (the button number in bits 15–10: byte 4's bits 7–2).
    fn set_highlight(&mut self, raw: u8) -> Result<(), VmError> {
        if raw & 0x03 != 0 {
            return Err(invalid("bad SetHL_BTNN encoding"));
        }
        self.highlight_button(raw >> 2)
    }

    /// `SetHL_BTNN GPRM r`: the register holds the button as SPRM8 does (button number × 1024).
    fn set_highlight_gprm(&mut self, register: u8) -> Result<(), VmError> {
        if register >= 16 {
            return Err(invalid("GPRM out of range"));
        }
        let value = self.gprm_value(register)?;
        let button = u8::try_from(value >> 10).map_err(|_| invalid("bad SetHL_BTNN value"))?;
        self.highlight_button(button)
    }

    /// SPRM8, the button to highlight: one of the menu's own buttons, or in a PGC without buttons (one that links on
    /// to the menu, M6.715: Encore's) any button, which the menu shown next takes when it has it.
    fn highlight_button(&mut self, button: u8) -> Result<(), VmError> {
        let menu = self.require_menu()?;

        if button != 0 {
            let menu = self.menu_model(menu)?;
            if !menu.buttons.is_empty() && usize::from(button) > menu.buttons.len() {
                return Err(invalid("highlight button out of range"));
            }
            if button > 36 {
                return Err(invalid("highlight button out of range"));
            }
        }

        self.highlight = if button == 0 { None } else { Some(button) };
        Ok(())
    }

    /// Type 3, Set: GPRM byte 3 `op`= the value in bytes 4–5 (byte 0's bit 4) or register byte 5, with a compare (of
    /// register byte 2) or a link after it.
    fn set(&mut self, cmd: &Cmd) -> Result<Exec, VmError> {
        let op0 = byte(cmd, 0)?;
        let op1 = byte(cmd, 1)?;
        let (op, link) = ((op1 >> 4) & 0x07, op1 & 0x0F);
        if op != 0 && link != 0 {
            return Err(unsupported(cmd));
        }
        if op != 0 {
            let left = self.register(byte(cmd, 2)?)?;
            let right = if op1 & 0x80 != 0 {
                u16_be(cmd, 6)?
            } else {
                self.register(byte(cmd, 7)?)?
            };
            if !compare(op, left, right)? {
                return Ok(Exec::Continue);
            }
        }
        let dest = byte(cmd, 3)?;
        if dest & 0xF0 != 0 {
            return Err(invalid("GPRM destination out of range"));
        }
        let direct = op0 & 0x10 != 0;
        let source = if direct {
            u16_be(cmd, 4)?
        } else {
            self.register(byte(cmd, 5)?)?
        };
        let old = self.gprm_value(dest)?;
        let value = match op0 & 0x0F {
            0 => old,
            1 => source,
            // swp: the source register (a GPRM) takes the destination's value.
            2 if !direct => {
                self.set_gprm(byte(cmd, 5)?, old)?;
                source
            }
            // add, sub and mul wrap as 16-bit registers do.
            3 => old.wrapping_add(source),
            4 => old.wrapping_sub(source),
            5 => old.wrapping_mul(source),
            // Dividing by zero: the public documents do not say; the simulator leaves the register as it was.
            6 => old.checked_div(source).unwrap_or(old),
            7 => old.checked_rem(source).unwrap_or(old),
            // rnd: a random number from 1 to the source; the simulator takes 1, so that a walk through the disc is
            // the same every time.
            8 => source.min(1),
            9 => old & source,
            10 => old | source,
            11 => old ^ source,
            _ => return Err(unsupported(cmd)),
        };
        self.set_gprm(dest, value)?;
        self.link(cmd, link)
    }
}

/// `x <op> y` for compare operations 1 (`&`, non-zero) … 7 (`<`).
fn compare(op: u8, x: u16, y: u16) -> Result<bool, VmError> {
    Ok(match op {
        1 => x & y != 0,
        2 => x == y,
        3 => x != y,
        4 => x >= y,
        5 => x > y,
        6 => x <= y,
        7 => x < y,
        _ => return Err(invalid("unknown compare operator")),
    })
}
