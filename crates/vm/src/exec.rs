//! VM instruction semantics.
//!
//! The VM keeps the domains a DVD player has (docs/formats/dvd-video.md §8): the first play PGC, the VMGM menus, the
//! titles, and (M6.715) each title set's menus (VTSM), which DiscCraft does not write but another tool's disc may
//! use. The instructions themselves are in [`instructions`].

use crate::VmError;
use crate::invalid;
use crate::model::ButtonModel;
use crate::model::CellCommand;
use crate::model::Cmd;
use crate::model::DiscModel;
use crate::model::MenuPgcModel;
use crate::model::TitleModel;
use crate::model::TitleSetModel;

mod instructions;

const STEP_LIMIT: u32 = 10_000;

/// UOP10: the Title (menu call: title) key.
const UOP_TITLE_MENU: u32 = 1 << 10;
/// UOP11: the Menu (menu call: root) key.
const UOP_ROOT_MENU: u32 = 1 << 11;
/// UOP17: selecting or activating a button.
const UOP_BUTTON_SELECT: u32 = 1 << 17;

/// Current VM location.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Location {
    /// A VMGM menu is displayed.
    Menu {
        /// VMGM PGC number, 1-based.
        pgcn: u16,
        /// Selected button, 1-based.
        button: u8,
    },
    /// A title is playing.
    Title {
        /// Title number, 1-based.
        title: u8,
        /// Chapter / program number, 1-based.
        chapter: u16,
    },
    /// Playback has stopped.
    Stopped,
    /// M6.715: a title set's menu (VTSM) is displayed (another tool's menus: DiscCraft keeps its own in the VMGM).
    VtsMenu {
        /// Title set number, 1-based.
        vts: u8,
        /// PGC number in the title set's menus, 1-based.
        pgcn: u16,
        /// Selected button, 1-based.
        button: u8,
    },
}

/// Remote-control key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Key {
    /// Up arrow.
    Up,
    /// Down arrow.
    Down,
    /// Left arrow.
    Left,
    /// Right arrow.
    Right,
    /// Enter / select.
    Enter,
}

/// A menu PGC: of the VMGM (`vts` 0) or of title set `vts`'s menus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MenuRef {
    vts: u8,
    pgcn: u16,
}

impl MenuRef {
    const fn vmgm(pgcn: u16) -> Self {
        Self { vts: 0, pgcn }
    }

    /// The location of this menu shown with `button` selected.
    const fn location(self, button: u8) -> Location {
        if self.vts == 0 {
            Location::Menu {
                pgcn: self.pgcn,
                button,
            }
        } else {
            Location::VtsMenu {
                vts: self.vts,
                pgcn: self.pgcn,
                button,
            }
        }
    }

    /// The menu `location` shows, with its selected button.
    const fn shown(location: Location) -> Option<(Self, u8)> {
        match location {
            Location::Menu { pgcn, button } => Some((Self::vmgm(pgcn), button)),
            Location::VtsMenu { vts, pgcn, button } => Some((Self { vts, pgcn }, button)),
            Location::Title { .. } | Location::Stopped => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Pre,
    /// M6.718: the cell command at this index of the PGC's [`crate::CellCommand`]s, which runs as its cell ends.
    Cell(usize),
    Post,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Context {
    FirstPlay,
    Menu {
        menu: MenuRef,
        phase: Phase,
    },
    Title {
        title: u8,
        phase: Phase,
    },
    Button {
        menu: MenuRef,
        button: u8,
    },
    /// The root menu of the title set of `title` (the MENU key during the title), as DiscCraft writes it: the
    /// title's [`TitleModel::menu_remote`].
    RootMenu {
        title: u8,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Exec {
    Continue,
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FallOff {
    Continue,
    Stop,
}

/// The VM's registers, kept by a preview between key presses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Registers {
    /// General parameter registers.
    pub gprm: [u16; 16],
    /// System parameter registers (SPRM1 audio stream, SPRM2 subpicture stream and display flag, SPRM3 angle).
    pub sprm: [u16; 24],
    /// The title and chapter the MENU (or TITLE) key was pressed in: the player's resume information, which RSM
    /// and the MENU key in a menu go back to (M6.533: a preview lost it between key presses, so neither worked).
    pub resume: Option<(u8, u16)>,
}

impl Default for Registers {
    fn default() -> Self {
        let mut sprm = [0; 24];
        // The player's start values: no audio stream chosen (15), no subpicture (62) and hidden, angle 1, no
        // parental level set (15).
        sprm[1] = 15;
        sprm[2] = 62;
        sprm[3] = 1;
        sprm[13] = 15;
        Self {
            gprm: [0; 16],
            sprm,
            resume: None,
        }
    }
}

/// DVD VM simulator.
#[derive(Debug, Clone)]
pub struct Vm<'a> {
    model: &'a DiscModel,
    gprm: [u16; 16],
    sprm: [u16; 24],
    location: Location,
    steps: u32,
    highlight: Option<u8>,
    context: Context,
    ip: usize,
    /// The title and chapter the MENU or TITLE key was pressed in, for the MENU key to go back to from a menu
    /// (the player's resume).
    resume: Option<(u8, u16)>,
    /// Whether the viewer lets the disc raise the parental level when it asks (`SetTmpPML`).
    parental_accept: bool,
    /// The chapter a title entered by `JumpVTS_PTT` starts at, once its pre commands have run.
    start_chapter: Option<u16>,
}

impl<'a> Vm<'a> {
    /// Start playback by running the first play PGC.
    pub fn start(model: &'a DiscModel) -> Result<Self, VmError> {
        Self::start_with_parental_level(model, 15, true)
    }

    /// [`Vm::start`] on a player whose parental level is `level` (1 to 8; 15: none set), whose viewer gives
    /// the password when the disc asks to raise it (`accept`) or does not.
    ///
    /// # Errors
    ///
    /// As [`Vm::start`].
    pub fn start_with_parental_level(
        model: &'a DiscModel,
        level: u8,
        accept: bool,
    ) -> Result<Self, VmError> {
        let mut vm = Self::stopped(model, Registers::default());
        if let Some(slot) = vm.sprm.get_mut(13) {
            *slot = u16::from(level);
        }
        vm.parental_accept = accept;
        vm.run()?;
        Ok(vm)
    }

    /// A VM at `Stopped` with `registers`, about to run the first play PGC.
    fn stopped(model: &'a DiscModel, registers: Registers) -> Self {
        Vm {
            model,
            gprm: registers.gprm,
            sprm: registers.sprm,
            location: Location::Stopped,
            steps: 0,
            highlight: None,
            context: Context::FirstPlay,
            ip: 0,
            resume: registers.resume,
            parental_accept: true,
            start_chapter: None,
        }
    }

    /// Sets the player's country (SPRM12: two ASCII letters, ISO 3166 alpha-2), which a parental block's choice
    /// looks up (M13.16).
    pub fn set_country(&mut self, country: [u8; 2]) {
        if let Some(slot) = self.sprm.get_mut(12) {
            *slot = u16::from_be_bytes(country);
        }
    }

    /// Which PGC of the playing title plays (M13.16, [`DiscModel::title_variant`]): 0 for a title of one PGC;
    /// `None` when no title plays, or none of its parental block's PGCs is for the player's level.
    #[must_use]
    pub fn title_variant(&self) -> Option<usize> {
        let Location::Title { title, .. } = self.location else {
            return None;
        };
        let level = self.sprm.get(13).copied().unwrap_or(15);
        let country = self.sprm.get(12).copied().unwrap_or(0);
        self.model.title_variant(title, level, country)
    }

    /// Resume at a known location without re-running pre commands.
    ///
    /// This is what a preview does between key presses: the disc is already
    /// showing a menu or playing a title, so only the user input matters.
    ///
    /// # Errors
    ///
    /// Returns an error when the location refers to a menu, button, title, or
    /// chapter that the disc does not have.
    pub fn restore(model: &'a DiscModel, location: Location) -> Result<Self, VmError> {
        let mut vm = Self::stopped(model, Registers::default());
        vm.location = location;
        vm.validate_location()?;
        Ok(vm)
    }

    /// [`Vm::restore`] with the general parameter registers as they were (a preview keeps them between key
    /// presses, so playlists and overrides carry on from title to title).
    ///
    /// # Errors
    ///
    /// As [`Vm::restore`].
    pub fn restore_with_registers(
        model: &'a DiscModel,
        location: Location,
        registers: Registers,
    ) -> Result<Self, VmError> {
        let mut vm = Self::restore(model, location)?;
        vm.gprm = registers.gprm;
        vm.sprm = registers.sprm;
        vm.resume = registers.resume;
        Ok(vm)
    }

    /// The general and system registers.
    pub fn registers(&self) -> Registers {
        Registers {
            gprm: self.gprm,
            sprm: self.sprm,
            resume: self.resume,
        }
    }

    /// The audio track the disc chose (1 to 8), when it chose one (SPRM1).
    pub fn audio_track(&self) -> Option<u8> {
        u8::try_from(self.sprm.get(1).copied().unwrap_or(15))
            .ok()
            .filter(|stream| *stream < 8)
            .map(|stream| stream + 1)
    }

    /// The subtitle track the disc chose (1 to 32) and whether it is shown (SPRM2).
    pub fn subtitle_track(&self) -> (bool, Option<u8>) {
        let value = self.sprm.get(2).copied().unwrap_or(62);
        let shown = value & 0x40 != 0;
        let track = u8::try_from(value & 0x3F)
            .ok()
            .filter(|stream| *stream < 32)
            .map(|stream| stream + 1);
        (shown, track)
    }

    /// The player's chapter keys and number entry (|◀◀ ▶▶| and a chapter number): go to `chapter` of the title being
    /// played. No commands run (a PTT jump within the title). A chapter past either end stays at the first or last.
    pub fn jump_chapter(&mut self, chapter: u16) -> Result<&Location, VmError> {
        let Location::Title { title, .. } = self.location else {
            return Err(invalid("not in a title"));
        };
        let chapters = self.title_model(title)?.chapters;
        if chapters == 0 {
            return Err(invalid("title has no chapters"));
        }
        self.location = Location::Title {
            title,
            chapter: chapter.clamp(1, chapters),
        };
        Ok(&self.location)
    }

    /// The player's next-chapter key: the chapter after this one, or — on the last chapter — the end of the title
    /// (its end action runs), as in Encore CS6's preview.
    pub fn next_chapter(&mut self) -> Result<&Location, VmError> {
        let Location::Title { title, chapter } = self.location else {
            return Err(invalid("not in a title"));
        };
        if chapter >= self.title_model(title)?.chapters {
            return self.finish_title();
        }
        self.jump_chapter(chapter.saturating_add(1))
    }

    /// The player's audio key: play audio track `track` (1 to 8; SPRM1).
    pub fn set_audio_track(&mut self, track: u8) -> Result<(), VmError> {
        if !(1..=8).contains(&track) {
            return Err(invalid("audio track out of range"));
        }
        if let Some(sprm) = self.sprm.get_mut(1) {
            *sprm = u16::from(track - 1);
        }
        Ok(())
    }

    /// The player's subtitle key: show subtitle track `track` (1 to 32), or none (SPRM2; the track is kept).
    pub fn set_subtitle_track(&mut self, track: Option<u8>) -> Result<(), VmError> {
        let Some(sprm) = self.sprm.get_mut(2) else {
            return Ok(());
        };
        match track {
            Some(track) if (1..=32).contains(&track) => *sprm = 0x40 | u16::from(track - 1),
            Some(_) => return Err(invalid("subtitle track out of range")),
            None => *sprm &= !0x40,
        }
        Ok(())
    }

    fn validate_location(&mut self) -> Result<(), VmError> {
        if let Some((menu_ref, button)) = MenuRef::shown(self.location) {
            let menu = self.menu_model(menu_ref)?;

            if menu.buttons.is_empty() {
                self.location = menu_ref.location(0);
                return Ok(());
            }

            let wanted = if button == 0 {
                self.selected_button(menu)
            } else {
                button
            };

            if usize::from(wanted) > menu.buttons.len() {
                return Err(invalid("restored button out of range"));
            }

            self.location = menu_ref.location(wanted);
            self.context = Context::Menu {
                menu: menu_ref,
                phase: Phase::Post,
            };
            return Ok(());
        }
        if let Location::Title { title, chapter } = self.location {
            let model = self.title_model(title)?;

            if chapter == 0 || chapter > model.chapters {
                return Err(invalid("restored chapter out of range"));
            }

            self.context = Context::Title {
                title,
                phase: Phase::Post,
            };
        }
        Ok(())
    }

    /// Current location.
    pub fn location(&self) -> &Location {
        &self.location
    }

    /// General parameter register value.
    pub fn gprm(&self, r: usize) -> Option<u16> {
        self.gprm.get(r).copied()
    }

    pub(crate) fn gprm_array(&self) -> [u16; 16] {
        self.gprm
    }

    /// The menu PGC on screen, if a menu is.
    pub(crate) fn shown_menu(&self) -> Option<&'a MenuPgcModel> {
        let (menu, _) = MenuRef::shown(self.location)?;
        self.menu_model(menu).ok()
    }

    /// Press a remote-control key.
    ///
    /// Arrow keys move the menu selection by the adjacency table. Enter runs the
    /// selected button command.
    pub fn press(&mut self, key: Key) -> Result<&Location, VmError> {
        let Some((menu, button)) = MenuRef::shown(self.location) else {
            return Err(invalid("not in a menu"));
        };
        // A menu that prohibits selecting buttons ignores the arrows and Enter.
        if self.menu_model(menu)?.prohibited_ops & UOP_BUTTON_SELECT != 0 {
            return Ok(&self.location);
        }

        if key == Key::Enter {
            self.button_model(menu, button)?;
            self.steps = 0;
            self.highlight = None;
            self.context = Context::Button { menu, button };
            self.ip = 0;
            self.run()?;
            return Ok(&self.location);
        }

        let btn = self.button_model(menu, button)?;
        let target = match key {
            Key::Up => btn.up,
            Key::Down => btn.down,
            Key::Left => btn.left,
            Key::Right => btn.right,
            Key::Enter => 0,
        };

        self.set_button(menu, target)?;
        // An auto-action button runs its command as soon as it is highlighted.
        if let Some((menu, button)) = MenuRef::shown(self.location)
            && button == target
            && self.button_model(menu, button)?.auto_action
        {
            return self.press(Key::Enter);
        }
        Ok(&self.location)
    }

    /// Press the remote's MENU key. During a title this runs the title set's root menu: DiscCraft's jumps to the
    /// timeline's menu remote; another tool's (M6.715) is a menu of the title set. When the title has none, or no
    /// title is playing, nothing happens.
    pub fn menu_key(&mut self) -> Result<&Location, VmError> {
        let Location::Title { title, chapter } = self.location else {
            // In a menu the key goes back to the title it was pressed in (Encore CS6's preview and players:
            // resume). Nothing to go back to: nothing happens.
            let resume = self.resume.take();
            if MenuRef::shown(self.location).is_some()
                && let Some((title, chapter)) = resume
            {
                self.highlight = None;
                self.location = Location::Title { title, chapter };
            }
            return Ok(&self.location);
        };
        let model = self.title_model(title)?;
        if model.prohibited_ops & UOP_ROOT_MENU != 0 {
            return Ok(&self.location);
        }
        let sets = &self.model.title_sets;
        let root = if sets.iter().all(|set| set.menus.is_empty()) {
            None
        } else {
            let Some((vts, root)) = self
                .vts_of_title(title)
                .and_then(|vts| Some((vts, self.title_set(vts).ok()?.root()?)))
            else {
                return Ok(&self.location);
            };
            Some(MenuRef { vts, pgcn: root })
        };
        if root.is_none() && model.menu_remote.is_empty() {
            return Ok(&self.location);
        }
        self.resume = Some((title, chapter));

        self.steps = 0;
        self.highlight = None;
        match root {
            Some(menu) => self.enter_menu(menu)?,
            None => {
                self.context = Context::RootMenu { title };
                self.ip = 0;
            }
        }
        self.run()?;
        Ok(&self.location)
    }

    /// Press the remote's TITLE key: go to the title menu, from a title or a menu. When the disc has no title
    /// menu, or playback has stopped, nothing happens.
    pub fn title_key(&mut self) -> Result<&Location, VmError> {
        let (Some(pgcn), false) = (self.model.title_menu, self.location == Location::Stopped)
        else {
            return Ok(&self.location);
        };
        // The title or menu on screen can prohibit the Title key.
        let prohibited = match (self.location, MenuRef::shown(self.location)) {
            (Location::Title { title, .. }, _) => self.title_model(title)?.prohibited_ops,
            (_, Some((menu, _))) => self.menu_model(menu)?.prohibited_ops,
            _ => 0,
        };
        if prohibited & UOP_TITLE_MENU != 0 {
            return Ok(&self.location);
        }
        if let Location::Title { title, chapter } = self.location {
            self.resume = Some((title, chapter));
        }
        self.steps = 0;
        self.highlight = None;
        self.enter_menu(MenuRef::vmgm(pgcn))?;
        self.run()?;
        Ok(&self.location)
    }

    /// Let the shown menu run out: a still menu's duration is over or a motion menu has played once, so its post
    /// commands (the end action) run. A menu without post commands stays on screen.
    pub fn time_out_menu(&mut self) -> Result<&Location, VmError> {
        let Some((menu, _)) = MenuRef::shown(self.location) else {
            return Err(invalid("not in a menu"));
        };
        let model = self.menu_model(menu)?;
        if model.post.is_empty() && model.cell_commands.is_empty() {
            return Ok(&self.location);
        }
        // M6.718: the cells' commands first, each as its cell ends.
        let phase = if model.cell_commands.is_empty() {
            Phase::Post
        } else {
            Phase::Cell(0)
        };

        self.steps = 0;
        self.highlight = None;
        self.context = Context::Menu { menu, phase };
        self.ip = 0;
        self.run()?;
        Ok(&self.location)
    }

    /// Finish the current title by running its post commands.
    pub fn finish_title(&mut self) -> Result<&Location, VmError> {
        let Location::Title { title, .. } = self.location else {
            return Err(invalid("not in a title"));
        };
        // A title that has played to its end is not resumed.
        self.resume = None;

        // M6.718: the commands of the cells still to play (from the current chapter's), each as its cell ends.
        let chapter = match self.location {
            Location::Title { chapter, .. } => chapter,
            _ => 1,
        };
        let phase = self
            .title_model(title)?
            .cell_commands
            .iter()
            .position(|cell| cell.chapter >= chapter)
            .map_or(Phase::Post, Phase::Cell);
        self.steps = 0;
        self.highlight = None;
        self.context = Context::Title { title, phase };
        self.ip = 0;
        self.run()?;
        Ok(&self.location)
    }

    fn run(&mut self) -> Result<(), VmError> {
        loop {
            let count = self.command_count(self.context)?;
            if self.ip >= count {
                match self.handle_fall_off()? {
                    FallOff::Stop => return Ok(()),
                    FallOff::Continue => continue,
                }
            }

            self.bump_step()?;
            let cmd = self
                .command_at(self.context, self.ip)?
                .ok_or_else(|| invalid("missing command"))?;
            self.ip = self
                .ip
                .checked_add(1)
                .ok_or_else(|| invalid("instruction pointer overflow"))?;

            match self.execute(cmd)? {
                Exec::Continue => {}
                Exec::Stop => return Ok(()),
            }
        }
    }

    fn bump_step(&mut self) -> Result<(), VmError> {
        self.steps = self.steps.checked_add(1).ok_or(VmError::Loop)?;
        if self.steps > STEP_LIMIT {
            return Err(VmError::Loop);
        }
        Ok(())
    }

    fn command_count(&self, context: Context) -> Result<usize, VmError> {
        match context {
            Context::Button { menu, button } => {
                self.button_model(menu, button)?;
                Ok(1)
            }
            _ => Ok(self.command_slice(context)?.len()),
        }
    }

    fn command_at(&self, context: Context, index: usize) -> Result<Option<Cmd>, VmError> {
        match context {
            Context::Button { menu, button } => {
                if index == 0 {
                    let btn = self.button_model(menu, button)?;
                    Ok(Some(btn.command))
                } else {
                    Ok(None)
                }
            }
            _ => Ok(self.command_slice(context)?.get(index).copied()),
        }
    }

    fn command_slice(&self, context: Context) -> Result<&'a [Cmd], VmError> {
        match context {
            Context::FirstPlay => Ok(&self.model.first_play),
            Context::Menu { menu, phase } => {
                let menu = self.menu_model(menu)?;
                Ok(match phase {
                    Phase::Pre => &menu.pre,
                    Phase::Cell(index) => cell_command(&menu.cell_commands, index)?,
                    Phase::Post => &menu.post,
                })
            }
            Context::Title { title, phase } => {
                let title = self.title_model(title)?;
                Ok(match phase {
                    Phase::Pre => &title.pre,
                    Phase::Cell(index) => cell_command(&title.cell_commands, index)?,
                    Phase::Post => &title.post,
                })
            }
            Context::Button { .. } => Err(invalid("button command is not a command table")),
            Context::RootMenu { title } => Ok(&self.title_model(title)?.menu_remote),
        }
    }

    fn handle_fall_off(&mut self) -> Result<FallOff, VmError> {
        match self.context {
            Context::FirstPlay => Err(VmError::DeadEnd),
            Context::Menu {
                menu,
                phase: Phase::Pre,
            } => {
                if self.menu_model(menu)?.has_cells {
                    self.display_menu(menu)?;
                    Ok(FallOff::Stop)
                } else {
                    self.context = Context::Menu {
                        menu,
                        phase: Phase::Post,
                    };
                    self.ip = 0;
                    Ok(FallOff::Continue)
                }
            }
            // M6.718: a cell's command that did not jump: the next cell's, then the post commands. A menu whose post
            // commands are empty stays on screen, as when it runs out without cell commands.
            Context::Menu {
                menu,
                phase: Phase::Cell(index),
            } => {
                let model = self.menu_model(menu)?;
                let next = index.saturating_add(1);
                let phase = if next < model.cell_commands.len() {
                    Phase::Cell(next)
                } else if model.post.is_empty() {
                    return Ok(FallOff::Stop);
                } else {
                    Phase::Post
                };
                self.context = Context::Menu { menu, phase };
                self.ip = 0;
                Ok(FallOff::Continue)
            }
            Context::Title {
                title,
                phase: Phase::Cell(index),
            } => {
                let next = index.saturating_add(1);
                let phase = if next < self.title_model(title)?.cell_commands.len() {
                    Phase::Cell(next)
                } else {
                    Phase::Post
                };
                self.context = Context::Title { title, phase };
                self.ip = 0;
                Ok(FallOff::Continue)
            }
            Context::Menu {
                phase: Phase::Post, ..
            } => Err(VmError::DeadEnd),
            Context::Title {
                title,
                phase: Phase::Pre,
            } => {
                let chapter = match self.start_chapter.take() {
                    Some(chapter) if chapter > self.title_model(title)?.chapters => {
                        return Err(invalid("chapter out of range"));
                    }
                    Some(chapter) => chapter,
                    None => 1,
                };
                self.location = Location::Title { title, chapter };
                Ok(FallOff::Stop)
            }
            // A title without post commands (and, as the VM keeps no PGC links, no next PGC) ends playback when it
            // ends (M6.715: another tool's title with no end action). DiscCraft's titles always end in a jump or
            // Exit, so a command list that runs out is reported.
            Context::Title {
                title,
                phase: Phase::Post,
            } => {
                if self.title_model(title)?.post.is_empty() {
                    self.location = Location::Stopped;
                    Ok(FallOff::Stop)
                } else {
                    Err(VmError::DeadEnd)
                }
            }
            Context::Button { .. } | Context::RootMenu { .. } => Err(VmError::DeadEnd),
        }
    }

    fn display_menu(&mut self, menu_ref: MenuRef) -> Result<(), VmError> {
        let menu = self.menu_model(menu_ref)?;
        let selected = self.selected_button(menu);

        if !menu.buttons.is_empty() && usize::from(selected) > menu.buttons.len() {
            return Err(invalid("selected button out of range"));
        }

        self.location = menu_ref.location(selected);
        Ok(())
    }

    /// The button a menu shows selected: the one the commands highlighted (SPRM8, which a link keeps from the PGC
    /// before when it names one of this menu's buttons), else the menu's forced-select button, else the first.
    fn selected_button(&self, menu: &MenuPgcModel) -> u8 {
        if let Some(button) = self
            .highlight
            .filter(|button| *button != 0 && usize::from(*button) <= menu.buttons.len())
        {
            return button;
        }
        if menu.default_button != 0 {
            return menu.default_button;
        }
        1
    }

    fn menu_model(&self, menu: MenuRef) -> Result<&'a MenuPgcModel, VmError> {
        let index = usize::from(menu.pgcn)
            .checked_sub(1)
            .ok_or_else(|| invalid("PGCN is zero"))?;
        let pgcs = if menu.vts == 0 {
            &self.model.vmgm
        } else {
            &self.title_set(menu.vts)?.menus
        };
        pgcs.get(index).ok_or_else(|| invalid("PGCN out of range"))
    }

    fn title_model(&self, title: u8) -> Result<&'a TitleModel, VmError> {
        let index = usize::from(title)
            .checked_sub(1)
            .ok_or_else(|| invalid("title is zero"))?;
        self.model
            .titles
            .get(index)
            .ok_or_else(|| invalid("title out of range"))
    }

    /// Title set `vts`'s titles and menus, on a disc whose title sets have menus of their own.
    fn title_set(&self, vts: u8) -> Result<&'a TitleSetModel, VmError> {
        usize::from(vts)
            .checked_sub(1)
            .and_then(|index| self.model.title_sets.get(index))
            .ok_or_else(|| invalid("no such title set menus"))
    }

    /// The title set title `title` is in.
    fn vts_of_title(&self, title: u8) -> Option<u8> {
        let index = self
            .model
            .title_sets
            .iter()
            .position(|set| set.titles.contains(&title))?;
        u8::try_from(index.checked_add(1)?).ok()
    }

    /// The disc's title number of VTS title `ttn` of title set `vts`.
    fn title_in_set(&self, vts: u8, ttn: u8) -> Result<u8, VmError> {
        usize::from(ttn)
            .checked_sub(1)
            .and_then(|index| self.title_set(vts).ok()?.titles.get(index).copied())
            .ok_or_else(|| invalid("VTS title out of range"))
    }

    fn button_model(&self, menu: MenuRef, button: u8) -> Result<&'a ButtonModel, VmError> {
        let menu = self.menu_model(menu)?;
        let index = usize::from(button)
            .checked_sub(1)
            .ok_or_else(|| invalid("button is zero"))?;
        menu.buttons
            .get(index)
            .ok_or_else(|| invalid("button out of range"))
    }

    fn set_button(&mut self, menu_ref: MenuRef, button: u8) -> Result<(), VmError> {
        if button == 0 {
            return Ok(());
        }

        let menu = self.menu_model(menu_ref)?;
        if usize::from(button) > menu.buttons.len() {
            return Err(invalid("adjacent button out of range"));
        }

        self.location = menu_ref.location(button);
        Ok(())
    }

    /// Run `menu`'s PGC from its pre commands, with no button highlighted (a jump or call into a menu domain).
    fn enter_menu(&mut self, menu: MenuRef) -> Result<(), VmError> {
        self.link_menu(menu)?;
        self.highlight = None;
        Ok(())
    }

    /// Run `menu`'s PGC from its pre commands, keeping the highlighted button (a link within the domain: SPRM8 stays).
    fn link_menu(&mut self, menu: MenuRef) -> Result<(), VmError> {
        self.menu_model(menu)?;
        self.context = Context::Menu {
            menu,
            phase: Phase::Pre,
        };
        self.ip = 0;
        Ok(())
    }

    fn enter_title(&mut self, title: u8) -> Result<(), VmError> {
        self.title_model(title)?;
        self.context = Context::Title {
            title,
            phase: Phase::Pre,
        };
        self.ip = 0;
        self.highlight = None;
        self.start_chapter = None;
        // SPRM4: the title number in the volume; SPRM5: in its title set, when the VM knows it.
        if let Some(slot) = self.sprm.get_mut(4) {
            *slot = u16::from(title);
        }
        if let Some(ttn) = self.vts_of_title(title).and_then(|vts| {
            let set = self.title_set(vts).ok()?;
            let index = set.titles.iter().position(|t| *t == title)?;
            u16::try_from(index.checked_add(1)?).ok()
        }) && let Some(slot) = self.sprm.get_mut(5)
        {
            *slot = ttn;
        }
        Ok(())
    }

    fn link_pgn(&mut self, title: u8, chapter: u16) -> Result<(), VmError> {
        let model = self.title_model(title)?;
        if chapter == 0 || chapter > model.chapters {
            return Err(invalid("chapter out of range"));
        }

        self.location = Location::Title { title, chapter };
        Ok(())
    }

    /// The title whose pre commands, or (M6.718) a cell's command, link to one of its chapters.
    fn require_title_pre(&self) -> Result<u8, VmError> {
        match self.context {
            Context::Title {
                title,
                phase: Phase::Pre | Phase::Cell(_),
            } => Ok(title),
            _ => Err(invalid("LinkPGN outside title pre or cell commands")),
        }
    }

    /// The menu whose commands (pre, post or a button's) run.
    fn require_menu(&self) -> Result<MenuRef, VmError> {
        match self.context {
            Context::Menu { menu, .. } | Context::Button { menu, .. } => Ok(menu),
            _ => Err(invalid("SetHL_BTNN outside menu context")),
        }
    }

    /// The title set whose menu or title runs the commands: a VTSM menu's, or a title's (on a disc whose title
    /// sets have menus of their own).
    fn current_vts(&self) -> Option<u8> {
        match self.context {
            Context::Menu { menu, .. } | Context::Button { menu, .. } if menu.vts != 0 => {
                Some(menu.vts)
            }
            Context::Title { title, .. } | Context::RootMenu { title } => self.vts_of_title(title),
            _ => None,
        }
    }

    fn gprm_value(&self, r: u8) -> Result<u16, VmError> {
        if r >= 16 {
            return Err(invalid("GPRM out of range"));
        }
        self.gprm
            .get(usize::from(r))
            .copied()
            .ok_or_else(|| invalid("GPRM out of range"))
    }

    fn set_gprm(&mut self, r: u8, value: u16) -> Result<(), VmError> {
        if r >= 16 {
            return Err(invalid("GPRM out of range"));
        }
        let slot = self
            .gprm
            .get_mut(usize::from(r))
            .ok_or_else(|| invalid("GPRM out of range"))?;
        *slot = value;
        Ok(())
    }

    /// The value of register `r` as an instruction names one: GPRM 0 to 15, SPRM 0 to 23 as `0x80 + n` (SPRM8, the
    /// highlighted button, from the menu on screen).
    fn register(&self, r: u8) -> Result<u16, VmError> {
        match r {
            0..=15 => self.gprm_value(r),
            0x88 => {
                let button = self
                    .highlight
                    .or_else(|| MenuRef::shown(self.location).map(|(_, button)| button))
                    .filter(|button| *button != 0)
                    .unwrap_or(1);
                Ok(u16::from(button & 0x3F) << 10)
            }
            0x80..=0x97 => self
                .sprm
                .get(usize::from(r & 0x1F))
                .copied()
                .ok_or_else(|| invalid("SPRM out of range")),
            _ => Err(invalid("register out of range")),
        }
    }
}

fn byte(cmd: &Cmd, index: usize) -> Result<u8, VmError> {
    cmd.get(index)
        .copied()
        .ok_or_else(|| invalid("command out of range"))
}

fn u16_be(cmd: &Cmd, index: usize) -> Result<u16, VmError> {
    let next = index
        .checked_add(1)
        .ok_or_else(|| invalid("command index overflow"))?;
    let hi = u16::from(byte(cmd, index)?);
    let lo = u16::from(byte(cmd, next)?);
    Ok((hi << 8) | lo)
}

fn unsupported(cmd: &Cmd) -> VmError {
    VmError::Unsupported(hex_cmd(cmd))
}

/// The cell command at `index` of `cells`, as a command list of one.
fn cell_command(cells: &[CellCommand], index: usize) -> Result<&[Cmd], VmError> {
    cells
        .get(index)
        .map(|cell| std::slice::from_ref(&cell.command))
        .ok_or_else(|| invalid("cell command out of range"))
}

fn hex_cmd(cmd: &Cmd) -> String {
    let mut out = String::with_capacity(16);
    for b in cmd {
        out.push_str(&format!("{b:02X}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::Key;
    use super::Location;
    use super::Vm;
    use crate::VmError;
    use crate::explore::explore;
    use crate::model::ButtonModel;
    use crate::model::Cmd;
    use crate::model::DiscModel;
    use crate::model::MenuPgcModel;
    use crate::model::TitleModel;

    fn button(command: Cmd, up: u8, down: u8, left: u8, right: u8) -> ButtonModel {
        ButtonModel {
            command,
            up,
            down,
            left,
            right,
            auto_action: false,
        }
    }

    #[test]
    fn chapter_keys_and_stream_keys_act_like_a_player() -> Result<(), VmError> {
        let model = test_model();
        let mut vm = Vm::restore(
            &model,
            Location::Title {
                title: 1,
                chapter: 1,
            },
        )?;
        let chapters = model.titles.first().map_or(1, |title| title.chapters);
        // Past either end stays at the first or last chapter.
        assert_eq!(
            *vm.jump_chapter(u16::MAX)?,
            Location::Title {
                title: 1,
                chapter: chapters
            }
        );
        assert_eq!(
            *vm.jump_chapter(0)?,
            Location::Title {
                title: 1,
                chapter: 1
            }
        );
        // Streams: audio 2, subtitle 3 shown, then hidden (the track kept).
        vm.set_audio_track(2)?;
        assert_eq!(vm.audio_track(), Some(2));
        vm.set_subtitle_track(Some(3))?;
        assert_eq!(vm.subtitle_track(), (true, Some(3)));
        vm.set_subtitle_track(None)?;
        assert_eq!(vm.subtitle_track(), (false, Some(3)));
        assert!(vm.set_audio_track(9).is_err() && vm.set_subtitle_track(Some(33)).is_err());
        // Not in a title: no chapters to go to.
        let mut menu = Vm::start(&model)?;
        assert!(menu.jump_chapter(2).is_err());
        Ok(())
    }

    fn test_model() -> DiscModel {
        let first_play: Vec<Cmd> = vec![[0x30, 0x06, 0x00, 0x01, 0x00, 0xC0, 0x00, 0x00]];

        let menu_buttons = vec![
            button([0x30, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00], 3, 2, 1, 1),
            button([0x20, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03], 1, 3, 2, 2),
            button([0x20, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04], 2, 1, 3, 3),
        ];

        let vmgm = vec![
            MenuPgcModel {
                prohibited_ops: 0,
                pre: vec![[0x71, 0x00, 0x00, 0x02, 0x00, 0x01, 0x00, 0x00]],
                post: Vec::new(),
                has_cells: true,
                buttons: menu_buttons,
                default_button: 0,
                cell_commands: Vec::new(),
            },
            MenuPgcModel {
                prohibited_ops: 0,
                pre: vec![
                    [0x20, 0xA4, 0x00, 0x02, 0x00, 0x01, 0x00, 0x01],
                    [0x20, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01],
                ],
                post: Vec::new(),
                has_cells: false,
                buttons: Vec::new(),
                default_button: 0,
                cell_commands: Vec::new(),
            },
            MenuPgcModel {
                prohibited_ops: 0,
                pre: vec![
                    [0x71, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00],
                    [0x30, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00],
                ],
                post: Vec::new(),
                has_cells: false,
                buttons: Vec::new(),
                default_button: 0,
                cell_commands: Vec::new(),
            },
            MenuPgcModel {
                prohibited_ops: 0,
                pre: vec![
                    [0x71, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00],
                    [0x30, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00],
                ],
                post: Vec::new(),
                has_cells: false,
                buttons: Vec::new(),
                default_button: 0,
                cell_commands: Vec::new(),
            },
        ];

        let titles = vec![TitleModel {
            prohibited_ops: 0,
            pre: vec![
                [0x61, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00],
                [0x71, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
                [0x20, 0xA6, 0x00, 0x01, 0x00, 0x02, 0x00, 0x02],
                [0x20, 0xA6, 0x00, 0x01, 0x00, 0x03, 0x00, 0x03],
            ],
            post: vec![[0x30, 0x08, 0x00, 0x02, 0x00, 0xC0, 0x00, 0x00]],
            chapters: 3,
            // MENU: JumpSS VMGM pgcn 1.
            menu_remote: vec![[0x30, 0x06, 0x00, 0x01, 0x00, 0xC0, 0x00, 0x00]],
            cell_commands: Vec::new(),
        }];

        DiscModel {
            parental: None,
            title_sets: Vec::new(),
            title_menu: None,
            first_play,
            vmgm,
            titles,
        }
    }

    #[test]
    fn a_counted_motion_loop_plays_three_times_then_ends() -> Result<(), VmError> {
        // Menu 1 plays three times, then jumps to title 1 (the commands `disccraft-nav` writes).
        let pre: Vec<Cmd> = vec![
            [0x00, 0xA1, 0x00, 0x09, 0x00, 0x01, 0x00, 0x03],
            [0x71, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00],
            [0x71, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00, 0x00],
        ];
        let post: Vec<Cmd> = vec![
            [0x73, 0x00, 0x00, 0x08, 0x00, 0x01, 0x00, 0x00],
            [0x00, 0xA1, 0x00, 0x08, 0x00, 0x03, 0x00, 0x05],
            [0x71, 0x00, 0x00, 0x09, 0x00, 0x01, 0x00, 0x00],
            [0x20, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01],
            [0x71, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00],
            [0x30, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00],
        ];
        let mut model = test_model();
        if let Some(menu) = model.vmgm.get_mut(0) {
            menu.pre = pre;
            menu.post = post;
        }
        let mut vm = Vm::start(&model)?;
        assert!(matches!(vm.location(), Location::Menu { pgcn: 1, .. }));
        vm.time_out_menu()?;
        vm.time_out_menu()?;
        assert!(matches!(vm.location(), Location::Menu { pgcn: 1, .. }));
        vm.time_out_menu()?;
        assert!(matches!(vm.location(), Location::Title { title: 1, .. }));
        Ok(())
    }

    #[test]
    fn a_menu_loops_back_to_its_loop_point_twice_then_ends() -> Result<(), VmError> {
        let pre: Vec<Cmd> = vec![[0x71, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00]];
        let post: Vec<Cmd> = vec![
            [0x73, 0x00, 0x00, 0x08, 0x00, 0x01, 0x00, 0x00],
            [0x00, 0xA1, 0x00, 0x08, 0x00, 0x03, 0x00, 0x04],
            [0x20, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02],
            [0x71, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00],
            [0x30, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00],
        ];
        let mut model = test_model();
        if let Some(menu) = model.vmgm.get_mut(0) {
            menu.pre = pre;
            menu.post = post;
        }
        let mut vm = Vm::start(&model)?;
        vm.time_out_menu()?;
        vm.time_out_menu()?;
        assert!(matches!(vm.location(), Location::Menu { pgcn: 1, .. }));
        vm.time_out_menu()?;
        assert!(matches!(vm.location(), Location::Title { title: 1, .. }));
        Ok(())
    }

    #[test]
    fn an_auto_action_button_runs_when_highlighted() -> Result<(), VmError> {
        let mut model = test_model();
        // Button 2 of menu 1 activates on highlight (its command is LinkPGCN 3, which plays title 1).
        if let Some(button) = model
            .vmgm
            .first_mut()
            .and_then(|menu| menu.buttons.get_mut(1))
        {
            button.auto_action = true;
        }
        let mut vm = Vm::restore(&model, Location::Menu { pgcn: 1, button: 1 })?;
        assert!(matches!(
            *vm.press(Key::Down)?,
            Location::Title { title: 1, .. }
        ));
        Ok(())
    }

    #[test]
    fn title_key_opens_the_title_menu() -> Result<(), VmError> {
        let mut model = test_model();
        model.title_menu = Some(1);
        let mut vm = Vm::restore(
            &model,
            Location::Title {
                title: 1,
                chapter: 2,
            },
        )?;
        assert!(matches!(*vm.title_key()?, Location::Menu { pgcn: 1, .. }));

        // No title menu: the key does nothing.
        let plain = test_model();
        let playing = Location::Title {
            title: 1,
            chapter: 1,
        };
        let mut vm = Vm::restore(&plain, playing)?;
        assert_eq!(*vm.title_key()?, playing);
        Ok(())
    }

    #[test]
    fn a_link_can_ask_a_menu_to_highlight_one_of_its_buttons() -> Result<(), VmError> {
        let mut model = test_model();
        // Menu 1 highlights button 1, or the one GPRM10 asks for (as SPRM8 holds it), then clears GPRM10.
        let highlight = vec![
            [0x56, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00],
            [0x00, 0xA1, 0x00, 0x0A, 0x00, 0x00, 0x00, 0x04],
            [0x46, 0x00, 0x00, 0x00, 0x00, 0x0A, 0x00, 0x00],
            [0x71, 0x00, 0x00, 0x0A, 0x00, 0x00, 0x00, 0x00],
        ];
        if let Some(menu) = model.vmgm.first_mut() {
            menu.pre = highlight;
            // Button 2 goes through PGC 2, which asks for button 3 and comes back.
            if let Some(button) = menu.buttons.get_mut(1) {
                button.command = [0x20, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02];
            }
        }
        if let Some(hidden) = model.vmgm.get_mut(1) {
            hidden.pre = vec![
                [0x71, 0x00, 0x00, 0x0A, 0x0C, 0x00, 0x00, 0x00],
                [0x20, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01],
            ];
        }
        let mut vm = Vm::restore(&model, Location::Menu { pgcn: 1, button: 2 })?;
        assert_eq!(
            *vm.press(Key::Enter)?,
            Location::Menu { pgcn: 1, button: 3 }
        );
        // Linked straight back (GPRM10 is 0 again): the menu's own button.
        if let Some(button) = model
            .vmgm
            .first_mut()
            .and_then(|menu| menu.buttons.get_mut(1))
        {
            button.command = [0x20, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01];
        }
        let mut vm = Vm::restore(&model, Location::Menu { pgcn: 1, button: 2 })?;
        assert_eq!(
            *vm.press(Key::Enter)?,
            Location::Menu { pgcn: 1, button: 1 }
        );
        Ok(())
    }

    #[test]
    fn a_menu_runs_out_into_its_end_action() -> Result<(), VmError> {
        let mut model = test_model();
        // Menu 1 times out into title 1.
        if let Some(menu) = model.vmgm.first_mut() {
            menu.post = vec![[0x30, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00]];
        }
        let mut vm = Vm::restore(&model, Location::Menu { pgcn: 1, button: 1 })?;
        assert!(matches!(
            *vm.time_out_menu()?,
            Location::Title { title: 1, .. }
        ));

        // Without an end action the menu stays.
        let plain = test_model();
        let shown = Location::Menu { pgcn: 1, button: 2 };
        let mut vm = Vm::restore(&plain, shown)?;
        assert_eq!(*vm.time_out_menu()?, shown);
        Ok(())
    }

    /// M6.528: RSM in a menu goes back to where the MENU key was pressed; in a menu shown without a title behind it,
    /// there is nowhere to go and the menu stays.
    #[test]
    fn rsm_goes_back_to_where_the_menu_key_was_pressed() -> Result<(), VmError> {
        let mut model = test_model();
        if let Some(menu) = model.vmgm.first_mut() {
            for button in &mut menu.buttons {
                button.command = [0x20, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10];
            }
        }
        let playing = Location::Title {
            title: 1,
            chapter: 2,
        };
        let mut vm = Vm::restore(&model, playing)?;
        assert!(matches!(*vm.menu_key()?, Location::Menu { pgcn: 1, .. }));
        assert_eq!(*vm.press(Key::Enter)?, playing);

        let shown = Location::Menu { pgcn: 1, button: 1 };
        let mut fresh = Vm::restore(&model, shown)?;
        assert_eq!(*fresh.press(Key::Enter)?, shown);
        Ok(())
    }

    /// M6.533: the resume information goes with the registers, so a VM restored between key presses (a preview)
    /// still goes back with RSM and with the MENU key in the menu.
    #[test]
    fn the_resume_point_goes_with_the_registers() -> Result<(), VmError> {
        let mut model = test_model();
        if let Some(menu) = model.vmgm.first_mut() {
            for button in &mut menu.buttons {
                button.command = [0x20, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10];
            }
        }
        let playing = Location::Title {
            title: 1,
            chapter: 2,
        };
        let mut vm = Vm::restore(&model, playing)?;
        let menu = *vm.menu_key()?;
        let registers = vm.registers();
        assert_eq!(registers.resume, Some((1, 2)));

        let mut next = Vm::restore_with_registers(&model, menu, registers)?;
        assert_eq!(*next.press(Key::Enter)?, playing);
        let mut again = Vm::restore_with_registers(&model, menu, registers)?;
        assert_eq!(*again.menu_key()?, playing);
        Ok(())
    }

    #[test]
    fn menu_key_runs_the_root_menu() -> Result<(), VmError> {
        let model = test_model();
        let mut vm = Vm::restore(
            &model,
            Location::Title {
                title: 1,
                chapter: 2,
            },
        )?;
        assert!(matches!(*vm.menu_key()?, Location::Menu { pgcn: 1, .. }));

        // In the menu the key goes back to where it was pressed (resume), once.
        assert_eq!(
            *vm.menu_key()?,
            Location::Title {
                title: 1,
                chapter: 2
            }
        );

        // A menu reached without leaving a title has nothing to go back to: the key does nothing.
        let shown = Location::Menu { pgcn: 1, button: 1 };
        let mut fresh = Vm::restore(&model, shown)?;
        assert_eq!(*fresh.menu_key()?, shown);

        // A title without a menu remote keeps playing.
        let mut silent = model.clone();
        if let Some(title) = silent.titles.first_mut() {
            title.menu_remote.clear();
        }
        let playing = Location::Title {
            title: 1,
            chapter: 1,
        };
        let mut vm = Vm::restore(&silent, playing)?;
        assert_eq!(*vm.menu_key()?, playing);
        Ok(())
    }

    #[test]
    fn set_stn_chooses_the_streams() -> Result<(), VmError> {
        let mut model = test_model();
        // First play: audio 2, subtitle 1 shown, then the menu.
        model
            .first_play
            .insert(0, [0x51, 0x01, 0x00, 0x81, 0xC0, 0x00, 0x00, 0x00]);
        let vm = Vm::start(&model)?;
        assert_eq!(vm.audio_track(), Some(2));
        assert_eq!(vm.subtitle_track(), (true, Some(1)));
        let registers = vm.registers();
        let again = Vm::restore_with_registers(&model, *vm.location(), registers)?;
        assert_eq!(again.audio_track(), Some(2));

        // Nothing chosen: the player's start values.
        let plain_model = test_model();
        let plain = Vm::start(&plain_model)?;
        assert_eq!(plain.audio_track(), None);
        assert_eq!(plain.subtitle_track(), (false, None));
        Ok(())
    }

    #[test]
    fn prohibited_operations_ignore_the_keys() -> Result<(), VmError> {
        let mut model = test_model();
        model.title_menu = Some(1);
        if let Some(title) = model.titles.first_mut() {
            // UOP10 (Title key) and UOP11 (Menu key).
            title.prohibited_ops = (1 << 10) | (1 << 11);
        }
        if let Some(menu) = model.vmgm.first_mut() {
            // UOP17 (button select or activate).
            menu.prohibited_ops = 1 << 17;
        }
        let playing = Location::Title {
            title: 1,
            chapter: 2,
        };
        let mut vm = Vm::restore(&model, playing)?;
        assert_eq!(*vm.menu_key()?, playing);
        assert_eq!(*vm.title_key()?, playing);

        let shown = Location::Menu { pgcn: 1, button: 1 };
        let mut vm = Vm::restore(&model, shown)?;
        assert_eq!(*vm.press(Key::Down)?, shown);
        assert_eq!(*vm.press(Key::Enter)?, shown);
        Ok(())
    }

    #[test]
    fn register_compare_jump() -> Result<(), VmError> {
        // Title post: GPRM5 = 0; if (GPRM3 != GPRM5) CallSS VMGM pgcn 2; else Exit.
        let post = vec![
            [0x71, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x00],
            [0x30, 0x38, 0x00, 0x02, 0x00, 0xC0, 0x03, 0x05],
            [0x30, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        ];
        let model = DiscModel {
            parental: None,
            title_sets: Vec::new(),
            title_menu: None,
            first_play: vec![[0x30, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00]],
            vmgm: vec![
                MenuPgcModel {
                    prohibited_ops: 0,
                    pre: vec![],
                    post: vec![],
                    has_cells: true,
                    buttons: vec![],
                    default_button: 0,
                    cell_commands: Vec::new(),
                },
                MenuPgcModel {
                    prohibited_ops: 0,
                    pre: vec![[0x30, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00]],
                    post: vec![],
                    has_cells: false,
                    buttons: vec![],
                    default_button: 0,
                    cell_commands: Vec::new(),
                },
            ],
            titles: vec![TitleModel {
                prohibited_ops: 0,
                pre: vec![],
                post,
                chapters: 1,
                menu_remote: Vec::new(),
                cell_commands: Vec::new(),
            }],
        };
        let mut vm = Vm::start(&model)?;
        assert_eq!(*vm.finish_title()?, Location::Stopped); // GPRM3 = 0 → falls through to Exit
        let mut vm = Vm::start(&model)?;
        vm.gprm[3] = 1;
        assert_eq!(
            *vm.finish_title()?,
            Location::Title {
                title: 1,
                chapter: 1
            }
        ); // enters pgcn 2 → JumpTT 1
        Ok(())
    }

    #[test]
    fn a_parental_level_stops_a_player_set_lower() -> Result<(), VmError> {
        // if (SPRM13 >= 5) Goto 4; SetTmpPML 5, 4; Exit; JumpTT 1 (the first play), and the same before the title.
        let guard = [
            [0x00, 0xC1, 0x00, 0x8D, 0x00, 0x05, 0x00, 0x04],
            [0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x05, 0x04],
            [0x30, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        ];
        let mut first_play = guard.to_vec();
        first_play.push([0x30, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00]);
        let model = DiscModel {
            parental: None,
            title_sets: Vec::new(),
            title_menu: None,
            first_play,
            vmgm: vec![],
            titles: vec![TitleModel {
                prohibited_ops: 0,
                pre: [guard.as_slice(), &[[0x00; 8]]].concat(),
                post: vec![],
                chapters: 1,
                menu_remote: Vec::new(),
                cell_commands: Vec::new(),
            }],
        };
        let playing = Location::Title {
            title: 1,
            chapter: 1,
        };
        // No level set (15), the disc's own level, a higher one: plays.
        assert_eq!(*Vm::start(&model)?.location(), playing);
        for level in [5, 8, 15] {
            let vm = Vm::start_with_parental_level(&model, level, false)?;
            assert_eq!(*vm.location(), playing, "level {level}");
            assert_eq!(vm.registers().sprm[13], u16::from(level));
        }
        // A lower one: stops when the password is not given, plays at the disc's level when it is.
        for level in [1, 4] {
            let vm = Vm::start_with_parental_level(&model, level, false)?;
            assert_eq!(*vm.location(), Location::Stopped, "level {level}");
            let vm = Vm::start_with_parental_level(&model, level, true)?;
            assert_eq!(*vm.location(), playing, "level {level}");
            assert_eq!(vm.registers().sprm[13], 5);
        }
        Ok(())
    }

    #[test]
    fn title_menu_chapter_flow() -> Result<(), VmError> {
        let model = test_model();
        let mut vm = Vm::start(&model)?;

        assert_eq!(vm.location(), &Location::Menu { pgcn: 1, button: 1 });

        vm.press(Key::Enter)?;
        assert_eq!(
            vm.location(),
            &Location::Title {
                title: 1,
                chapter: 1
            }
        );

        vm.finish_title()?;
        assert_eq!(vm.location(), &Location::Menu { pgcn: 1, button: 1 });

        vm.press(Key::Down)?;
        assert_eq!(vm.location(), &Location::Menu { pgcn: 1, button: 2 });
        vm.press(Key::Enter)?;
        assert_eq!(
            vm.location(),
            &Location::Title {
                title: 1,
                chapter: 2
            }
        );

        vm.finish_title()?;
        assert_eq!(vm.location(), &Location::Menu { pgcn: 1, button: 1 });

        vm.press(Key::Down)?;
        vm.press(Key::Down)?;
        assert_eq!(vm.location(), &Location::Menu { pgcn: 1, button: 3 });
        vm.press(Key::Enter)?;
        assert_eq!(
            vm.location(),
            &Location::Title {
                title: 1,
                chapter: 3
            }
        );

        Ok(())
    }

    #[test]
    fn explore_reaches_all_chapters() -> Result<(), VmError> {
        let model = test_model();
        let report = explore(&model);

        let mut expected_menus = BTreeSet::new();
        expected_menus.insert(1u16);

        let mut expected_chapters = BTreeSet::new();
        expected_chapters.insert((1u8, 1u16));
        expected_chapters.insert((1u8, 2u16));
        expected_chapters.insert((1u8, 3u16));

        assert_eq!(report.menus_seen, expected_menus);
        assert_eq!(report.chapters_reached, expected_chapters);
        assert!(report.dead_ends.is_empty());
        assert!(report.loops.is_empty());

        Ok(())
    }

    #[test]
    fn self_link_loops() -> Result<(), VmError> {
        let model = DiscModel {
            parental: None,
            title_sets: Vec::new(),
            title_menu: None,
            first_play: vec![[0x30, 0x06, 0x00, 0x01, 0x00, 0xC0, 0x00, 0x00]],
            vmgm: vec![MenuPgcModel {
                prohibited_ops: 0,
                pre: vec![[0x20, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01]],
                post: Vec::new(),
                has_cells: false,
                buttons: Vec::new(),
                default_button: 0,
                cell_commands: Vec::new(),
            }],
            titles: Vec::new(),
        };

        match Vm::start(&model) {
            Err(VmError::Loop) => Ok(()),
            Err(other) => Err(other),
            Ok(_) => Err(VmError::Invalid("expected loop".to_string())),
        }
    }

    #[test]
    fn hidden_pgc_without_jump_is_dead_end() -> Result<(), VmError> {
        let model = DiscModel {
            parental: None,
            title_sets: Vec::new(),
            title_menu: None,
            first_play: vec![[0x30, 0x06, 0x00, 0x01, 0x00, 0xC0, 0x00, 0x00]],
            vmgm: vec![MenuPgcModel {
                prohibited_ops: 0,
                pre: Vec::new(),
                post: Vec::new(),
                has_cells: false,
                buttons: Vec::new(),
                default_button: 0,
                cell_commands: Vec::new(),
            }],
            titles: Vec::new(),
        };

        match Vm::start(&model) {
            Err(VmError::DeadEnd) => Ok(()),
            Err(other) => Err(other),
            Ok(_) => Err(VmError::Invalid("expected dead end".to_string())),
        }
    }

    #[test]
    fn restore_resumes_a_menu_without_pre_commands() -> Result<(), VmError> {
        let model = test_model();

        // A preview can resume at any menu/button, not only where first play lands.
        let mut vm = Vm::restore(&model, Location::Menu { pgcn: 1, button: 3 })?;
        assert_eq!(vm.location(), &Location::Menu { pgcn: 1, button: 3 });

        vm.press(Key::Up)?;
        assert_eq!(vm.location(), &Location::Menu { pgcn: 1, button: 2 });

        Ok(())
    }

    #[test]
    fn restore_resumes_a_title() -> Result<(), VmError> {
        // A disc whose title returns to the menu when it ends.
        let model = DiscModel {
            parental: None,
            title_sets: Vec::new(),
            title_menu: None,
            first_play: vec![[0x30, 0x06, 0x00, 0x01, 0x00, 0xC0, 0x00, 0x00]],
            vmgm: vec![MenuPgcModel {
                prohibited_ops: 0,
                pre: Vec::new(),
                post: Vec::new(),
                has_cells: true,
                buttons: vec![button(
                    [0x30, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00],
                    1,
                    1,
                    1,
                    1,
                )],
                default_button: 0,
                cell_commands: Vec::new(),
            }],
            titles: vec![TitleModel {
                prohibited_ops: 0,
                pre: Vec::new(),
                post: vec![[0x30, 0x08, 0x00, 0x01, 0x00, 0xC0, 0x00, 0x00]],
                chapters: 4,
                menu_remote: Vec::new(),
                cell_commands: Vec::new(),
            }],
        };

        let mut vm = Vm::restore(
            &model,
            Location::Title {
                title: 1,
                chapter: 2,
            },
        )?;

        assert_eq!(
            vm.location(),
            &Location::Title {
                title: 1,
                chapter: 2
            }
        );

        // Title post commands return to the menu.
        assert_eq!(*vm.finish_title()?, Location::Menu { pgcn: 1, button: 1 });

        Ok(())
    }

    #[test]
    fn restore_rejects_unknown_targets() {
        let model = test_model();

        assert!(
            Vm::restore(&model, Location::Menu { pgcn: 9, button: 1 }).is_err(),
            "unknown menu"
        );
        assert!(
            Vm::restore(&model, Location::Menu { pgcn: 1, button: 9 }).is_err(),
            "unknown button"
        );
        assert!(
            Vm::restore(
                &model,
                Location::Title {
                    title: 1,
                    chapter: 99
                }
            )
            .is_err(),
            "unknown chapter"
        );
    }

    #[test]
    fn unknown_command_is_unsupported() -> Result<(), VmError> {
        let model = DiscModel {
            parental: None,
            title_sets: Vec::new(),
            title_menu: None,
            first_play: vec![[0xFF; 8]],
            vmgm: Vec::new(),
            titles: Vec::new(),
        };

        match Vm::start(&model) {
            Err(VmError::Unsupported(_)) => Ok(()),
            Err(other) => Err(other),
            Ok(_) => Err(VmError::Invalid("expected unsupported".to_string())),
        }
    }

    /// M13.16: in a parental block a player plays the first PGC whose parental ID shares a bit with its level's mask
    /// for the title's set; the first with no level set or a country the disc does not list; none when no PGC is
    /// for its level.
    #[test]
    fn a_parental_block_plays_the_pgc_for_the_players_level() -> Result<(), VmError> {
        let mut model = test_model();
        // Level l's mask is bit l - 1, for the VMG and title set 1. Title 1: PGC 1 for levels 4 to 8, PGC 2 for
        // 2 and 3 (none for 1).
        model.parental = Some(crate::model::ParentalModel {
            countries: vec![*b"JP", *b"US"],
            levels: std::array::from_fn(|index| vec![1 << index, 1 << index]),
            titles: vec![(1, vec![0b1111_1000, 0b0000_0110])],
        });
        let japan = u16::from_be_bytes(*b"JP");
        let cases = [
            (8, japan, Some(0)),
            (4, japan, Some(0)),
            (3, japan, Some(1)),
            (2, japan, Some(1)),
            (1, japan, None),
            (15, japan, Some(0)),
            (2, u16::from_be_bytes(*b"FR"), Some(0)),
        ];
        for (level, country, expected) in cases {
            assert_eq!(
                model.title_variant(1, level, country),
                expected,
                "{level} {country:#x}"
            );
        }
        // A title without a block: its PGC.
        assert_eq!(model.title_variant(2, 2, japan), Some(0));

        let playing = Location::Title {
            title: 1,
            chapter: 1,
        };
        let mut vm = Vm::restore(&model, playing)?;
        assert_eq!(vm.title_variant(), Some(0));
        vm.set_country(*b"US");
        let mut registers = vm.registers();
        if let Some(level) = registers.sprm.get_mut(13) {
            *level = 3;
        }
        let vm = Vm::restore_with_registers(&model, playing, registers)?;
        assert_eq!(vm.title_variant(), Some(1));
        Ok(())
    }

    fn menu(pre: Vec<Cmd>, post: Vec<Cmd>, buttons: Vec<ButtonModel>) -> MenuPgcModel {
        MenuPgcModel {
            pre,
            post,
            has_cells: true,
            buttons,
            default_button: 0,
            prohibited_ops: 0,
            cell_commands: Vec::new(),
        }
    }

    fn title(chapters: u16, post: Vec<Cmd>) -> TitleModel {
        TitleModel {
            pre: Vec::new(),
            post,
            chapters,
            menu_remote: Vec::new(),
            prohibited_ops: 0,
            cell_commands: Vec::new(),
        }
    }

    /// M6.715: a disc whose menus are in its title set (as Encore CS6 lays them out): the first play jumps to a VMGM
    /// PGC that jumps to title set 1's root menu, whose entry PGC links on through a PGC that highlights a button to
    /// the menu with the buttons.
    fn title_set_disc() -> DiscModel {
        let root = menu(
            vec![
                // if (GPRM15 >= 1) LinkPGCN 2; GPRM15 = SPRM4 (the title).
                [0x20, 0xC4, 0x00, 0x0F, 0x00, 0x01, 0x00, 0x02],
                [0x61, 0x00, 0x00, 0x0F, 0x00, 0x84, 0x00, 0x00],
            ],
            Vec::new(),
            Vec::new(),
        );
        let hub = menu(
            vec![
                // GPRM15 = 0; SetHL_BTNN 2; LinkPGCN 3.
                [0x71, 0x00, 0x00, 0x0F, 0x00, 0x00, 0x00, 0x00],
                [0x56, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00],
                [0x20, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03],
            ],
            Vec::new(),
            Vec::new(),
        );
        let buttons = menu(
            Vec::new(),
            vec![[0x30, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]],
            vec![
                // JumpVTS_TT 1.
                button([0x30, 0x03, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00], 3, 2, 1, 1),
                // SetHL_BTNN 2, LinkPGCN 3 (Encore's button that links nowhere).
                button([0x56, 0x04, 0x00, 0x00, 0x08, 0x00, 0x00, 0x03], 1, 3, 2, 2),
                // JumpVTS_PTT 2, chapter 2.
                button([0x30, 0x05, 0x00, 0x02, 0x00, 0x02, 0x00, 0x00], 2, 1, 3, 3),
            ],
        );
        DiscModel {
            parental: None,
            title_menu: None,
            // JumpSS VMGM pgcn 1.
            first_play: vec![[0x30, 0x06, 0x00, 0x01, 0x00, 0xC0, 0x00, 0x00]],
            vmgm: vec![MenuPgcModel {
                has_cells: false,
                ..menu(
                    vec![
                        // GPRM15 = 1; JumpSS VTSM vts 1, ttn 1, root menu.
                        [0x71, 0x00, 0x00, 0x0F, 0x00, 0x01, 0x00, 0x00],
                        [0x30, 0x06, 0x00, 0x01, 0x01, 0x83, 0x00, 0x00],
                    ],
                    Vec::new(),
                    Vec::new(),
                )
            }],
            // Title 1 has no end action; title 2 calls its title set's root menu.
            titles: vec![
                title(2, Vec::new()),
                title(3, vec![[0x30, 0x08, 0x00, 0x00, 0x00, 0x83, 0x00, 0x00]]),
            ],
            title_sets: vec![crate::model::TitleSetModel {
                titles: vec![1, 2],
                menus: vec![root, hub, buttons],
                entries: vec![(3, 1)],
            }],
        }
    }

    #[test]
    fn a_title_sets_menus_play_like_a_players() -> Result<(), VmError> {
        let model = title_set_disc();
        let mut vm = Vm::start(&model)?;
        // The highlight the PGC before set stays over the link.
        let menu = |button| Location::VtsMenu {
            vts: 1,
            pgcn: 3,
            button,
        };
        assert_eq!(*vm.location(), menu(2));
        assert_eq!(vm.gprm(15), Some(0));
        assert_eq!(*vm.press(Key::Enter)?, menu(2));
        assert_eq!(*vm.press(Key::Up)?, menu(1));
        assert_eq!(
            *vm.press(Key::Enter)?,
            Location::Title {
                title: 1,
                chapter: 1
            }
        );
        assert_eq!((vm.registers().sprm[4], vm.registers().sprm[5]), (1, 1));
        // No end action: playback stops.
        assert_eq!(*vm.finish_title()?, Location::Stopped);

        let mut vm = Vm::restore(&model, menu(3))?;
        let playing = Location::Title {
            title: 2,
            chapter: 2,
        };
        assert_eq!(*vm.press(Key::Enter)?, playing);
        assert_eq!(vm.registers().sprm[5], 2);
        // The MENU key calls the title set's root menu; GPRM15 is 0, so the root menu shows itself.
        assert!(matches!(
            *vm.menu_key()?,
            Location::VtsMenu {
                vts: 1,
                pgcn: 1,
                ..
            }
        ));
        assert_eq!(vm.gprm(15), Some(2));
        // The TITLE key: the disc has no title menu.
        assert!(matches!(
            *vm.title_key()?,
            Location::VtsMenu { pgcn: 1, .. }
        ));
        assert_eq!(*vm.menu_key()?, playing);
        // The end of title 2 calls the root menu, which now links on to the menu with the buttons.
        assert_eq!(*vm.finish_title()?, menu(2));
        assert!(
            Vm::restore(
                &model,
                Location::VtsMenu {
                    vts: 2,
                    pgcn: 1,
                    button: 1
                }
            )
            .is_err()
        );
        assert!(
            Vm::restore(
                &model,
                Location::VtsMenu {
                    vts: 1,
                    pgcn: 4,
                    button: 1
                }
            )
            .is_err()
        );

        // The walk: title 2's end reaches the root menu while GPRM15 is 0, which shows its own picture without
        // buttons or an end action: stuck (as the disc says).
        let report = explore(&model);
        assert!(report.loops.is_empty(), "{report:?}");
        assert_eq!(
            report.dead_ends,
            ["Down>Enter>Finish: a menu without buttons or an end action"]
        );
        assert_eq!(report.vts_menus_seen, BTreeSet::from([(1, 1), (1, 3)]));
        assert_eq!(report.chapters_reached, BTreeSet::from([(1, 1), (2, 2)]));
        assert!(report.menus_seen.is_empty());
        Ok(())
    }

    /// M6.715: a jump to title set menus the disc does not have, or from where no title set is, is an error (not a
    /// jump to some VMGM PGC).
    #[test]
    fn jumps_to_title_set_menus_the_disc_lacks_are_errors() {
        let starting = |first_play: Cmd, sets: bool| {
            let mut model = title_set_disc();
            model.first_play = vec![first_play];
            if !sets {
                model.title_sets.clear();
            }
            matches!(Vm::start(&model), Err(VmError::Invalid(_)))
        };
        // JumpSS VTSM vts 1 root menu, on a disc whose title sets have no menus of their own.
        assert!(starting(
            [0x30, 0x06, 0x00, 0x01, 0x01, 0x83, 0x00, 0x00],
            false
        ));
        // Title set 2, which the disc does not have; title set 1's PTT menu, which it does not have.
        assert!(starting(
            [0x30, 0x06, 0x00, 0x01, 0x02, 0x83, 0x00, 0x00],
            true
        ));
        assert!(starting(
            [0x30, 0x06, 0x00, 0x01, 0x01, 0x87, 0x00, 0x00],
            true
        ));
        // JumpVTS_TT and CallSS VTSM from the first play: in no title set.
        assert!(starting(
            [0x30, 0x03, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00],
            true
        ));
        assert!(starting(
            [0x30, 0x08, 0x00, 0x00, 0x00, 0x83, 0x00, 0x00],
            true
        ));
        // JumpSS VMGM title menu, on a disc without one.
        assert!(starting(
            [0x30, 0x06, 0x00, 0x00, 0x00, 0x42, 0x00, 0x00],
            true
        ));
    }

    /// M6.718: another tool's cell commands. When a title plays to its end, the commands of the cells from the current
    /// chapter on run in turn, then the post commands; one that jumps or links ends it there. A menu that runs out
    /// runs its cells' commands before its post commands, and stays on screen when nothing jumps.
    #[test]
    fn cell_commands_run_as_their_cells_end() -> Result<(), VmError> {
        use crate::model::CellCommand;
        const SET_0: Cmd = [0x71, 0x00, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00]; // GPRM0 = 5
        const SET_1: Cmd = [0x71, 0x00, 0x00, 0x01, 0x00, 0x07, 0x00, 0x00]; // GPRM1 = 7
        const SET_2: Cmd = [0x71, 0x00, 0x00, 0x02, 0x00, 0x09, 0x00, 0x00]; // GPRM2 = 9
        const TO_MENU_1: Cmd = [0x30, 0x06, 0x00, 0x01, 0x00, 0xC0, 0x00, 0x00]; // JumpSS VMGM pgcn 1
        const TO_MENU_2: Cmd = [0x30, 0x06, 0x00, 0x02, 0x00, 0xC0, 0x00, 0x00]; // JumpSS VMGM pgcn 2
        const CHAPTER_1: Cmd = [0x20, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01]; // LinkPTTN 1
        const TOP_CELL: Cmd = [0x20, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01]; // LinkTopCell
        const PLAY_1: Cmd = [0x30, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00]; // JumpTT 1
        let cells = |commands: &[(u16, Cmd)]| -> Vec<CellCommand> {
            commands
                .iter()
                .map(|&(chapter, command)| CellCommand { chapter, command })
                .collect()
        };
        let stay = button([0x00; 8], 1, 1, 1, 1);
        let with_cells = |post: Vec<Cmd>, commands: &[(u16, Cmd)]| {
            let mut menu = menu(Vec::new(), post, vec![stay.clone()]);
            menu.cell_commands = cells(commands);
            menu
        };
        let titled = |post: Vec<Cmd>, commands: &[(u16, Cmd)]| {
            let mut title = title(2, post);
            title.cell_commands = cells(commands);
            title
        };
        let disc = |titles: Vec<TitleModel>| DiscModel {
            parental: None,
            title_menu: None,
            first_play: vec![PLAY_1],
            vmgm: vec![
                with_cells(Vec::new(), &[(1, TOP_CELL)]),
                with_cells(vec![PLAY_1], &[(1, SET_2)]),
                with_cells(Vec::new(), &[(1, SET_2)]),
            ],
            titles,
            title_sets: Vec::new(),
        };
        let at = |chapter| Location::Title { title: 1, chapter };

        // Both cells' commands, then the post commands.
        let model = disc(vec![titled(vec![TO_MENU_1], &[(1, SET_0), (2, SET_1)])]);
        let mut vm = Vm::restore(&model, at(1))?;
        assert_eq!(*vm.finish_title()?, Location::Menu { pgcn: 1, button: 1 });
        assert_eq!((vm.gprm(0), vm.gprm(1)), (Some(5), Some(7)));
        // From chapter 2, only the cells still to play.
        let mut vm = Vm::restore(&model, at(2))?;
        vm.finish_title()?;
        assert_eq!((vm.gprm(0), vm.gprm(1)), (Some(0), Some(7)));
        // A cell's jump ends the title there: the later cells' commands and the post commands do not run.
        let model = disc(vec![titled(vec![TO_MENU_1], &[(1, TO_MENU_2), (2, SET_1)])]);
        let mut vm = Vm::restore(&model, at(1))?;
        assert_eq!(*vm.finish_title()?, Location::Menu { pgcn: 2, button: 1 });
        assert_eq!(vm.gprm(1), Some(0));
        // A link to a chapter plays the title again from there.
        let model = disc(vec![titled(vec![TO_MENU_1], &[(2, CHAPTER_1)])]);
        let mut vm = Vm::restore(&model, at(2))?;
        assert_eq!(*vm.finish_title()?, at(1));
        // Nothing jumps and there are no post commands: playback stops.
        let model = disc(vec![titled(Vec::new(), &[(2, SET_1)])]);
        let mut vm = Vm::restore(&model, at(1))?;
        assert_eq!(*vm.finish_title()?, Location::Stopped);

        // Menus: a cell that loops keeps the menu; a cell's set, then the post commands; a set and no post commands.
        let model = disc(vec![title(2, Vec::new())]);
        let mut vm = Vm::restore(&model, Location::Menu { pgcn: 1, button: 1 })?;
        assert_eq!(*vm.time_out_menu()?, Location::Menu { pgcn: 1, button: 1 });
        let mut vm = Vm::restore(&model, Location::Menu { pgcn: 2, button: 1 })?;
        assert_eq!(*vm.time_out_menu()?, at(1));
        assert_eq!(vm.gprm(2), Some(9));
        let mut vm = Vm::restore(&model, Location::Menu { pgcn: 3, button: 1 })?;
        assert_eq!(*vm.time_out_menu()?, Location::Menu { pgcn: 3, button: 1 });
        assert_eq!(vm.gprm(2), Some(9));
        Ok(())
    }

    /// M6.715: the set operations, a register compare in each instruction type, SPRM sources, Goto and Break, and a
    /// set with a link after it.
    #[test]
    fn the_instructions_compute_compare_and_link() -> Result<(), VmError> {
        let pre = vec![
            [0x71, 0x00, 0x00, 0x00, 0x00, 0x07, 0x00, 0x00], // GPRM0 = 7
            [0x71, 0x00, 0x00, 0x01, 0x00, 0x03, 0x00, 0x00], // GPRM1 = 3
            [0x62, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00], // swp GPRM0, GPRM1: 3, 7
            [0x74, 0x00, 0x00, 0x01, 0x00, 0x02, 0x00, 0x00], // GPRM1 -= 2: 5
            [0x75, 0x00, 0x00, 0x01, 0x00, 0x04, 0x00, 0x00], // GPRM1 *= 4: 20
            [0x66, 0x00, 0x00, 0x01, 0x00, 0x02, 0x00, 0x00], // GPRM1 /= GPRM2 (0): stays 20
            [0x77, 0x00, 0x00, 0x01, 0x00, 0x06, 0x00, 0x00], // GPRM1 %= 6: 2
            [0x7A, 0x00, 0x00, 0x01, 0x00, 0x0C, 0x00, 0x00], // GPRM1 |= 12: 14
            [0x7B, 0x00, 0x00, 0x01, 0x00, 0x06, 0x00, 0x00], // GPRM1 ^= 6: 8
            [0x78, 0x00, 0x00, 0x02, 0x00, 0x09, 0x00, 0x00], // GPRM2 = rnd 9: 1
            [0x61, 0x00, 0x00, 0x03, 0x00, 0x81, 0x00, 0x00], // GPRM3 = SPRM1 (15)
            [0x71, 0xA0, 0x05, 0x05, 0x00, 0x2A, 0x00, 0x07], // if (GPRM5 == 7) GPRM5 = 42: no
            [0x71, 0xA0, 0x00, 0x04, 0x00, 0x2A, 0x00, 0x03], // if (GPRM0 == 3) GPRM4 = 42
            [0x00, 0x31, 0x00, 0x00, 0x00, 0x01, 0x00, 0x10], // if (GPRM0 != GPRM1) Goto 16
            [0x71, 0x00, 0x00, 0x06, 0x00, 0x63, 0x00, 0x00], // GPRM6 = 99: skipped
            [0x53, 0x00, 0x00, 0x2A, 0x00, 0x08, 0x00, 0x00], // SetGPRMMD GPRM8 = 42
            [0x71, 0x04, 0x00, 0x09, 0x00, 0x05, 0x00, 0x02], // GPRM9 = 5, LinkPGCN 2
        ];
        let second = vec![
            [0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00], // Break
            [0x71, 0x00, 0x00, 0x0A, 0x00, 0x01, 0x00, 0x00], // GPRM10 = 1: skipped
        ];
        let stay = button([0x00; 8], 1, 1, 1, 1);
        let model = DiscModel {
            parental: None,
            title_menu: None,
            first_play: vec![[0x30, 0x06, 0x00, 0x01, 0x00, 0xC0, 0x00, 0x00]],
            vmgm: vec![
                menu(pre, Vec::new(), vec![stay.clone()]),
                menu(second, Vec::new(), vec![stay]),
            ],
            titles: Vec::new(),
            title_sets: Vec::new(),
        };
        let vm = Vm::start(&model)?;
        assert_eq!(*vm.location(), Location::Menu { pgcn: 2, button: 1 });
        let gprm: Vec<u16> = (0..11).filter_map(|r| vm.gprm(r)).collect();
        assert_eq!(gprm, [3, 8, 1, 15, 42, 0, 0, 0, 42, 5, 0]);
        Ok(())
    }

    /// M6.715: every first and second byte, with operands of zeros, ones and pseudo-random bytes, run as another
    /// tool's disc could have it (the first play's command, a title set menu's button, a title's end) gives a
    /// location or an error, never a panic.
    #[test]
    fn every_instruction_runs_without_a_panic() {
        let mut model = title_set_disc();
        let mut seed: u32 = 0x2545_F491;
        let mut ran = 0_u32;
        for op in 0..=u16::MAX {
            let [b0, b1] = op.to_be_bytes();
            for tail in 0..3 {
                let mut cmd = [b0, b1, 0, 0, 0, 0, 0, 0];
                for slot in cmd.iter_mut().skip(2) {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    *slot = match tail {
                        0 => 0,
                        1 => 0xFF,
                        _ => seed.to_be_bytes()[0],
                    };
                }
                model.first_play = vec![cmd];
                let _ = Vm::start(&model);
                model.first_play = vec![[0x30, 0x06, 0x00, 0x01, 0x00, 0xC0, 0x00, 0x00]];
                if let Some(menu) = model
                    .title_sets
                    .get_mut(0)
                    .and_then(|set| set.menus.get_mut(2))
                    && let Some(button) = menu.buttons.get_mut(0)
                {
                    button.command = cmd;
                }
                if let Ok(mut vm) = Vm::restore(
                    &model,
                    Location::VtsMenu {
                        vts: 1,
                        pgcn: 3,
                        button: 1,
                    },
                ) {
                    let _ = vm.press(Key::Enter);
                }
                if let Some(title) = model.titles.get_mut(1) {
                    title.post = vec![cmd];
                }
                if let Ok(mut vm) = Vm::restore(
                    &model,
                    Location::Title {
                        title: 2,
                        chapter: 1,
                    },
                ) {
                    let _ = vm.finish_title();
                    ran += 1;
                }
            }
        }
        assert_eq!(ran, 3 * 65_536);
    }

    /// M6.715: in a menu, a link within its PGC keeps it on screen (with the button it names highlighted),
    /// LinkTailPGC runs its end and LinkTopPGC its start; the links the VM does not keep are unsupported.
    #[test]
    fn links_within_a_menu() -> Result<(), VmError> {
        let buttons = vec![
            button([0x20, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0D], 3, 2, 1, 1), // LinkTailPGC
            button([0x20, 0x07, 0x00, 0x00, 0x00, 0x00, 0x04, 0x01], 1, 3, 2, 2), // LinkCN 1, button 1
            button([0x20, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x09], 2, 1, 3, 3), // LinkTopPGC
            button([0x20, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0A], 4, 4, 4, 4), // LinkNextPGC
        ];
        let model = DiscModel {
            parental: None,
            title_menu: None,
            first_play: vec![[0x30, 0x06, 0x00, 0x01, 0x00, 0xC0, 0x00, 0x00]],
            vmgm: vec![menu(
                vec![[0x73, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00]], // GPRM1 += 1
                vec![
                    [0x71, 0x00, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00], // GPRM0 = 5
                    [0x20, 0x01, 0x00, 0x00, 0x00, 0x00, 0x08, 0x05], // LinkTopPG, button 2
                ],
                buttons,
            )],
            titles: vec![title(
                1,
                vec![[0x20, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01]],
            )],
            title_sets: Vec::new(),
        };
        let at = |button| Location::Menu { pgcn: 1, button };
        let mut vm = Vm::start(&model)?;
        assert_eq!((*vm.location(), vm.gprm(1)), (at(1), Some(1)));
        assert_eq!(*vm.press(Key::Enter)?, at(2));
        assert_eq!(vm.gprm(0), Some(5));
        assert_eq!(*vm.press(Key::Enter)?, at(1));
        vm.press(Key::Up)?;
        assert_eq!(*vm.press(Key::Enter)?, at(1));
        assert_eq!(vm.gprm(1), Some(2));
        let mut next = Vm::restore(&model, at(4))?;
        assert!(matches!(
            next.press(Key::Enter),
            Err(VmError::Unsupported(_))
        ));
        // LinkPGCN in a title: the VM keeps only each title's entry PGC.
        let mut playing = Vm::restore(
            &model,
            Location::Title {
                title: 1,
                chapter: 1,
            },
        )?;
        assert!(matches!(
            playing.finish_title(),
            Err(VmError::Unsupported(_))
        ));
        Ok(())
    }
}
