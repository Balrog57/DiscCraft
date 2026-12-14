//! Compiles project links into DVD VM commands.

use crate::cmd::{self, Cmd};
use disccraft_project::{Link, MenuId, PlaybackOrder, PlaylistItem, Project, TimelineId};
use std::collections::BTreeMap;
use thiserror::Error;

/// Maximum number of VMGM PGCs.
const MAX_VTGM_PGCN: usize = 999;

/// Maximum number of titles.
const MAX_TITLES: usize = 99;

/// The most commands a program chain may have: pre, post and cell commands together.
pub const MAX_PGC_COMMANDS: usize = 128;

/// GPRM0: requested chapter for the next `JumpTT`.
const GPRM_REQUESTED: u8 = 0;

/// GPRM1: scratch copy of GPRM0 inside title pre commands.
const GPRM_SCRATCH: u8 = 1;

/// GPRM2: VMGM PGCN of the last menu shown.
const GPRM_LAST_MENU: u8 = 2;

/// GPRM3: active playlist number, one-based.
const GPRM_ACTIVE_PLAYLIST: u8 = 3;

/// GPRM4: current one-based playlist position.
const GPRM_POSITION: u8 = 4;

/// GPRM5: scratch register that is set to zero before a playlist check.
const GPRM_SCRATCH_ZERO: u8 = 5;

/// GPRM6: scratch register that holds the current title number.
const GPRM_SCRATCH_TITLE: u8 = 6;

/// GPRM7: pending override, one-based (0 = none). A timeline whose end action leads to another title sets it;
/// what plays next follows the override instead of its own end action: a title, or a playlist after its last item.
const GPRM_OVERRIDE: u8 = 7;

/// GPRM8: how many times the motion menu now on screen has played (Encore's ループ回数).
const GPRM_MENU_LOOPS: u8 = 8;

/// GPRM9 (M6.841): 1 when the title about to start belongs to the active playlist or pending override (GPRM3, GPRM7).
/// Any other title forgets them as it starts. They stay while a menu is on screen, so that a title a viewer goes back
/// to from a menu (Resume, or the remote's MENU key) goes on with its playlist.
const GPRM_KEEP: u8 = 9;

/// GPRM10: the button a link asks the next menu to highlight, as SPRM8 holds it (button number × 1024); 0 when the
/// menu should highlight its own. The menu's pre commands use it and clear it.
const GPRM_SELECT: u8 = 10;

/// Pre and post commands of a motion menu that plays `times` times (2 or more), the later plays from `program`
/// (program 1, or 2 from its loop point) with LinkPGN, which does not run the pre commands again (the count and the
/// highlighted button stay); then `end`. The pre commands go after the menu's own.
pub fn counted_loop_to_program(
    times: u16,
    program: u8,
    end: &[cmd::Cmd],
) -> (Vec<cmd::Cmd>, Vec<cmd::Cmd>) {
    let pre = vec![cmd::set_gprm(GPRM_MENU_LOOPS, 0)];
    let mut post = vec![
        // 1
        cmd::add_gprm(GPRM_MENU_LOOPS, 1),
        // 2: played enough: on to line 4.
        cmd::if_eq_goto(GPRM_MENU_LOOPS, times, 4),
        // 3: once more, from the loop point.
        cmd::link_pgn(program, 0),
        // 4
        cmd::set_gprm(GPRM_MENU_LOOPS, 0),
    ];
    post.extend_from_slice(end);
    (pre, post)
}

/// Key for a hidden chapter-entry PGC.
type ChapterKey = (u8, u16);

/// Key for a hidden playlist step or end PGC.
type PlaylistStepKey = (u64, u16);

type MenuPgcMap = BTreeMap<MenuId, u16>;
type TimelineTitleMap = BTreeMap<TimelineId, u8>;
type SlideshowTitleMap = BTreeMap<u64, u8>;
type ChapterPlaylistTitleMap = BTreeMap<u64, u8>;
type ChapterCountMap = BTreeMap<TimelineId, usize>;
type ChapterEntryMap = BTreeMap<ChapterKey, u16>;
type PlaylistNumberMap = BTreeMap<u64, u8>;
type PlaylistItemMap = BTreeMap<u64, Vec<u8>>;
type PlaylistEndMap = BTreeMap<u64, Link>;
type PlaylistStartMap = BTreeMap<u64, (u16, usize)>;
type PlaylistRouterMap = BTreeMap<u64, u16>;
type PlaylistStepMap = BTreeMap<PlaylistStepKey, u16>;

/// Navigation compilation error.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum NavError {
    /// The project contains an invalid navigation target or structure.
    #[error("invalid navigation: {0}")]
    Invalid(String),

    /// The project contains a navigation target that this milestone does not support.
    #[error("unsupported navigation: {0}")]
    Unsupported(String),
}

/// Compiled navigation for one project.
#[allow(private_interfaces)]
#[derive(Clone, Debug, PartialEq)]
pub struct CompiledNav {
    /// First-play pre commands.
    pub first_play: Vec<Cmd>,
    /// Prohibited user operations of the first-play PGC (the disc's).
    pub first_play_prohibited_ops: u32,
    /// One entry per project menu, in `MenuId` order.
    pub menus: Vec<MenuNav>,
    /// Hidden VMGM PGCs without cells.
    pub hidden: Vec<HiddenPgc>,
    /// One entry per timeline, in `TimelineId` order.
    pub titles: Vec<TitleNav>,
    /// One entry per slideshow, in slideshow id order.
    pub slideshows: Vec<SlideshowNav>,
    /// One entry per chapter playlist, in chapter playlist id order.
    pub chapter_playlists: Vec<ChapterPlaylistNav>,
}

/// Compiled navigation for one menu.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuNav {
    /// Menu id.
    pub menu: MenuId,
    /// VMGM PGCN for this menu.
    pub pgcn: u16,
    /// Menu pre commands.
    pub pre: Vec<Cmd>,
    /// One command per button, in button order.
    pub buttons: Vec<Cmd>,
    /// Post commands: the end action, run when a still menu's duration is over or a motion menu has played
    /// once. Empty when the menu has no end action.
    pub post: Vec<Cmd>,
    /// Whether this is the title menu (no menu is when the TITLE key goes to a button: [`HiddenKind::TitleButton`]).
    pub title_menu: bool,
    /// Prohibited user operations while the menu is shown (the DVD PGC field).
    pub prohibited_ops: u32,
}

/// Kind of hidden VMGM PGC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HiddenKind {
    /// Hidden dispatch PGC for a requested chapter.
    ChapterEntry {
        /// Target title number.
        title: u8,
        /// Target chapter number, one-based.
        chapter: u16,
    },
    /// Hidden PGC that returns to the last shown menu.
    LastMenu,
    /// Hidden PGC that starts a playlist.
    PlaylistStart {
        /// Playlist id.
        playlist: u64,
    },
    /// Hidden PGC that routes an active playlist to its router.
    PlaylistDispatch,
    /// Hidden PGC that routes a playlist position to a step or end.
    PlaylistRouter {
        /// Playlist id.
        playlist: u64,
    },
    /// Hidden PGC that advances a playlist to the next item.
    PlaylistStep {
        /// Playlist id.
        playlist: u64,
        /// Current one-based position.
        position: u16,
    },
    /// Hidden PGC that ends a playlist.
    PlaylistEnd {
        /// Playlist id.
        playlist: u64,
    },
    /// Hidden PGC that a title's root menu jumps to when its menu remote is not a menu.
    MenuRemote {
        /// Title number.
        title: u8,
    },
    /// Hidden PGC the remote's TITLE key calls when the disc's Title Button names a button of its menu: GPRM10, then
    /// the menu (M6.870). It is the disc's title menu then, in place of the menu ([`MenuNav::title_menu`]).
    TitleButton,
    /// Hidden PGC that routes a pending override (GPRM7) to its target.
    OverrideDispatch,
    /// Hidden PGC that clears the pending override and follows it.
    Override {
        /// One-based override number (the value of GPRM7).
        number: u16,
    },
    /// Hidden PGC a button with an override jumps to: it sets the pending override and follows the button's link.
    ButtonOverride {
        /// VMGM PGCN of the menu.
        menu: u16,
        /// Button number, one-based.
        button: u8,
    },
    /// Hidden PGC a button that selects an audio or subtitle track jumps to: `SetSTN`, then the button's link.
    ButtonStreams {
        /// VMGM PGCN of the menu.
        menu: u16,
        /// Button number, one-based.
        button: u8,
    },
    /// Hidden PGC a button whose link takes more than one command jumps to (a link to a menu's button: GPRM10, then
    /// the link).
    ButtonLink {
        /// VMGM PGCN of the menu.
        menu: u16,
        /// Button number, one-based.
        button: u8,
    },
    /// Hidden PGC with the next commands of the hidden PGC before it, whose own would be more than
    /// [`MAX_PGC_COMMANDS`] (M6.945: a disc of more than 127 menus, say).
    GoesOn,
}

/// Compiled hidden VMGM PGC.
#[derive(Clone, Debug, PartialEq)]
pub struct HiddenPgc {
    /// Hidden PGC kind.
    pub kind: HiddenKind,
    /// VMGM PGCN for this hidden PGC.
    pub pgcn: u16,
    /// Hidden PGC pre commands.
    pub pre: Vec<Cmd>,
}

/// Compiled navigation for one title.
#[derive(Clone, Debug, PartialEq)]
pub struct TitleNav {
    /// Timeline id.
    pub timeline: TimelineId,
    /// Title number, one-based.
    pub title: u8,
    /// Title pre commands.
    pub pre: Vec<Cmd>,
    /// Title post commands.
    pub post: Vec<Cmd>,
    /// Commands of the title set's root menu, which the remote's MENU key calls during the title. Empty when
    /// the timeline has no menu remote (the key then does nothing).
    pub menu_remote: Vec<Cmd>,
    /// Prohibited user operations while the title plays (the DVD PGC field).
    pub prohibited_ops: u32,
}

/// Compiled navigation for one slideshow.
#[derive(Clone, Debug, PartialEq)]
pub struct SlideshowNav {
    /// Slideshow id.
    pub slideshow: u64,
    /// Title number, one-based.
    pub title: u8,
    /// Slideshow pre commands.
    pub pre: Vec<Cmd>,
    /// Slideshow post commands.
    pub post: Vec<Cmd>,
    /// What the remote's MENU key runs (the slideshow's remote menu; the last menu unless it is set, as a new
    /// timeline's); empty when it goes nowhere.
    pub menu_remote: Vec<Cmd>,
    /// The PGC's prohibited user operations: the slideshow's and the disc's.
    pub prohibited_ops: u32,
}

/// Compiled navigation for one chapter playlist: a title of its own in the master timeline's title set.
#[derive(Clone, Debug, PartialEq)]
pub struct ChapterPlaylistNav {
    /// Chapter playlist id.
    pub chapter_playlist: u64,
    /// The master timeline.
    pub timeline: TimelineId,
    /// Title number, one-based.
    pub title: u8,
    /// Title number within the title set (VTS_TTN): 1 is the master timeline, chapter playlists follow in id
    /// order.
    pub vts_ttn: u8,
    /// The entries as one-based program (chapter) numbers of the master timeline.
    pub programs: Vec<u16>,
    /// How the entries play (the PGC's PG playback mode).
    pub order: PlaybackOrder,
    /// Title pre commands.
    pub pre: Vec<Cmd>,
    /// Title post commands.
    pub post: Vec<Cmd>,
    /// Prohibited user operations while it plays (the DVD PGC field).
    pub prohibited_ops: u32,
}

/// Mutable compiler state.
struct Context {
    menu_pgcn: MenuPgcMap,
    timeline_title: TimelineTitleMap,
    slideshow_title: SlideshowTitleMap,
    chapter_playlist_title: ChapterPlaylistTitleMap,
    chapter_counts: ChapterCountMap,
    /// Where each title is: its title set, named by the set's first title, and its number in it.
    title_places: BTreeMap<u8, (u8, u8)>,
    menu_count: usize,
    hidden: Vec<HiddenPgc>,
    chapter_entries: ChapterEntryMap,
    last_menu: Option<u16>,
    current_menu: u16,
    playlist_number: PlaylistNumberMap,
    playlist_items: PlaylistItemMap,
    playlist_end: PlaylistEndMap,
    playlist_start: PlaylistStartMap,
    playlist_router: PlaylistRouterMap,
    playlist_step: PlaylistStepMap,
    playlist_dispatch: Option<u16>,
    /// Whether anything has an override.
    has_overrides: bool,
    /// How many buttons each menu has (a link can highlight one of them).
    menu_buttons: BTreeMap<MenuId, usize>,
}

impl Context {
    /// The override dispatch PGC, once built.
    fn override_dispatch(&self) -> Option<u16> {
        self.hidden
            .iter()
            .find(|hidden| hidden.kind == HiddenKind::OverrideDispatch)
            .map(|hidden| hidden.pgcn)
    }
}

/// Precomputed playlist data.
struct PlaylistData {
    number: PlaylistNumberMap,
    items: PlaylistItemMap,
    end: PlaylistEndMap,
}

/// Compiles project links into DVD VM commands.
///
/// # Errors
///
/// Returns [`NavError::Invalid`] for missing targets or structure limits, and
/// [`NavError::Unsupported`] for playlist-like targets.
pub fn compile(project: &Project) -> Result<CompiledNav, NavError> {
    let menu_pgcn = build_menu_pgcn(project)?;
    let (timeline_title, slideshow_title, chapter_playlist_title) = build_title_maps(project)?;
    let chapter_counts = build_chapter_counts(project);
    let title_menu = resolve_title_menu(project, &menu_pgcn)?;
    let playlists = build_playlist_data(
        project,
        &timeline_title,
        &slideshow_title,
        &chapter_playlist_title,
    )?;

    let title_places = build_title_places(
        project,
        &timeline_title,
        &slideshow_title,
        &chapter_playlist_title,
    )?;

    let mut ctx = Context {
        menu_pgcn,
        timeline_title,
        slideshow_title,
        chapter_playlist_title,
        chapter_counts,
        title_places,
        menu_count: project.menus.len(),
        hidden: Vec::new(),
        chapter_entries: BTreeMap::new(),
        last_menu: None,
        current_menu: 0,
        playlist_number: playlists.number,
        playlist_items: playlists.items,
        playlist_end: playlists.end,
        playlist_start: BTreeMap::new(),
        playlist_router: BTreeMap::new(),
        playlist_step: BTreeMap::new(),
        playlist_dispatch: None,
        has_overrides: !override_targets(project).is_empty(),
        menu_buttons: project
            .menus
            .iter()
            .map(|(id, menu)| (*id, menu.buttons.len()))
            .collect(),
    };

    let title_button = title_button_select(project, &ctx);
    let menus = compile_menus(project, &mut ctx, title_menu, title_button.is_some())?;
    if let (Some(select), Some(menu)) = (title_button, title_menu) {
        let pgcn = resolve_menu(&ctx, menu)?;
        let (_, index) = push_hidden(&mut ctx, HiddenKind::TitleButton)?;
        set_hidden_pre(&mut ctx, index, vec![select, cmd::link_pgcn(pgcn)])?;
    }
    let titles = compile_titles(project, &mut ctx)?;
    let slideshows = compile_slideshows(project, &mut ctx)?;
    let chapter_playlists = compile_chapter_playlists(project, &mut ctx)?;
    let mut first_play = Vec::new();
    // Encore's Set Audio / Set Subtitle: the disc picks the streams before anything plays.
    if let Some(select) = stream_selection(&project.settings) {
        first_play.push(select);
    }
    // The disc's override (Encore): the first play sets the pending override before it plays a title.
    let overrides = override_targets(project);
    let number = override_of(
        &project.settings.first_play,
        project.settings.first_play_override.as_ref(),
    )
    .and_then(|link| override_number_of(&overrides, link));
    if let Some(number) = number {
        let _ = ensure_override_dispatch(&mut ctx, &overrides)?;
        first_play.extend(set_override(&ctx, Some(number)));
    }
    first_play.extend(compile_first_play(&mut ctx, &project.settings.first_play)?);
    // The parental levels (M13.15): the disc's is asked at the first play. Each title asks its own, or the disc's
    // when it has none of its own (M6.363), at its start: a title can be started from the remote without the first
    // play. A timeline names what plays in its place when the level is not raised (a parental block).
    let disc_level = project.settings.parental_level;
    let asked =
        |own: Option<u8>| Some(own.unwrap_or(disc_level)).filter(|level| (1..=8).contains(level));
    let (mut titles, mut slideshows, mut chapter_playlists) =
        (titles, slideshows, chapter_playlists);
    if let Some(level) = asked(None) {
        first_play = parental_guard(level, first_play, Vec::new())?;
    }
    for (title, timeline) in titles.iter_mut().zip(project.timelines.values()) {
        if let Some(level) = asked(timeline.parental_level) {
            let refused = match &timeline.parental_alternative {
                Link::NotSet => Vec::new(),
                link => {
                    // A title in its place belongs to its playlist; a menu ends that.
                    let mut refused = Vec::new();
                    if matches!(link, Link::Menu { .. } | Link::LastMenu)
                        && (!ctx.playlist_number.is_empty() || ctx.has_overrides)
                    {
                        refused.push(cmd::set_gprm(GPRM_KEEP, 0));
                    }
                    refused.extend(link_command(&mut ctx, link, Some(title.title))?);
                    refused
                }
            };
            title.pre = parental_guard(level, std::mem::take(&mut title.pre), refused)?;
        }
    }
    for (show, slideshow) in slideshows.iter_mut().zip(project.slideshows.values()) {
        if let Some(level) = asked(slideshow.parental_level) {
            show.pre = parental_guard(level, std::mem::take(&mut show.pre), Vec::new())?;
        }
    }
    for (list, playlist) in chapter_playlists
        .iter_mut()
        .zip(project.chapter_playlists.values())
    {
        if let Some(level) = asked(playlist.parental_level) {
            list.pre = parental_guard(level, std::mem::take(&mut list.pre), Vec::new())?;
        }
    }
    check_pgc_limit(&ctx)?;

    Ok(CompiledNav {
        first_play,
        first_play_prohibited_ops: disccraft_project::dvd_uop_mask(
            &project.settings.prohibited_ops,
        ),
        menus,
        hidden: ctx.hidden,
        titles,
        slideshows,
        chapter_playlists,
    })
}

/// The system parameter that holds the player's parental level (1 to 8; 15 when the player has none set).
const SPRM_PARENTAL_LEVEL: u8 = 13;
/// `commands` behind a check of the player's parental level: a player set to `level` or above (or to none) goes
/// straight on; a lower one asks whether the level may be raised for this disc, and when it may not runs `refused`
/// (what plays in the title's place, M6.363), or stops.
fn parental_guard(level: u8, commands: Vec<Cmd>, refused: Vec<Cmd>) -> Result<Vec<Cmd>, NavError> {
    // Never on into the commands when refused: the player stops after whatever `refused` does.
    let mut refused = refused;
    refused.push(cmd::exit());
    let lines = u8::try_from(refused.len().saturating_add(2))
        .map_err(|_| NavError::Invalid("too many commands".to_string()))?;
    let first = lines
        .checked_add(1)
        .ok_or_else(|| NavError::Invalid("too many commands".to_string()))?;
    let mut out = vec![
        // 1: allowed as the player is set.
        cmd::if_sprm_ge_goto(SPRM_PARENTAL_LEVEL, u16::from(level), first),
        // 2: ask; on to the commands when the level is raised.
        cmd::set_tmp_pml(level, first),
    ];
    // A Goto (type 0, command 1, with or without a compare) names a line of its own list: further down now.
    let moved = |mut command: Cmd, by: u8| -> Result<Cmd, NavError> {
        if command[0] == 0x00 && command[1] & 0x0F == 0x01 {
            command[7] = command[7]
                .checked_add(by)
                .ok_or_else(|| NavError::Invalid("too many commands".to_string()))?;
        }
        Ok(command)
    };
    // 3 on: refused.
    for command in refused {
        out.push(moved(command, 2)?);
    }
    for command in commands {
        out.push(moved(command, lines)?);
    }
    // The Goto needs a line to go to.
    if out.len() == usize::from(lines) {
        out.push(cmd::nop());
    }
    Ok(out)
}

/// Builds menu id to VMGM PGCN mapping.
fn build_menu_pgcn(project: &Project) -> Result<MenuPgcMap, NavError> {
    let mut map = BTreeMap::new();

    for (index, id) in project.menus.keys().enumerate() {
        if index >= MAX_VTGM_PGCN {
            return Err(NavError::Invalid("too many menus".to_string()));
        }

        let pgcn = u16::try_from(
            index
                .checked_add(1)
                .ok_or_else(|| NavError::Invalid("menu count overflow".to_string()))?,
        )
        .map_err(|_| NavError::Invalid("too many menus".to_string()))?;

        map.insert(*id, pgcn);
    }

    Ok(map)
}

/// Builds the title number maps: timelines, then slideshows, then chapter playlists.
fn build_title_maps(
    project: &Project,
) -> Result<(TimelineTitleMap, SlideshowTitleMap, ChapterPlaylistTitleMap), NavError> {
    let mut timeline_title = TimelineTitleMap::new();
    let mut slideshow_title = SlideshowTitleMap::new();
    let mut next = 1usize;

    for id in project.timelines.keys() {
        let title = title_number(next)?;
        timeline_title.insert(*id, title);
        next = next
            .checked_add(1)
            .ok_or_else(|| NavError::Invalid("too many titles".to_string()))?;
    }

    for id in project.slideshows.keys() {
        let title = title_number(next)?;
        slideshow_title.insert(*id, title);
        next = next
            .checked_add(1)
            .ok_or_else(|| NavError::Invalid("too many titles".to_string()))?;
    }

    let mut chapter_playlist_title = ChapterPlaylistTitleMap::new();
    for id in project.chapter_playlists.keys() {
        let title = title_number(next)?;
        chapter_playlist_title.insert(*id, title);
        next = next
            .checked_add(1)
            .ok_or_else(|| NavError::Invalid("too many titles".to_string()))?;
    }

    Ok((timeline_title, slideshow_title, chapter_playlist_title))
}

/// Builds the title sets: each timeline and each slideshow has its own, and a chapter playlist is in its timeline's,
/// after the timeline and the chapter playlists before it.
fn build_title_places(
    project: &Project,
    timeline_title: &TimelineTitleMap,
    slideshow_title: &SlideshowTitleMap,
    chapter_playlist_title: &ChapterPlaylistTitleMap,
) -> Result<BTreeMap<u8, (u8, u8)>, NavError> {
    let mut places: BTreeMap<u8, (u8, u8)> = timeline_title
        .values()
        .chain(slideshow_title.values())
        .map(|title| (*title, (*title, 1)))
        .collect();
    let mut last: BTreeMap<u8, u8> = BTreeMap::new();
    for (id, title) in chapter_playlist_title {
        let timeline = project
            .chapter_playlists
            .get(id)
            .map(|playlist| playlist.timeline);
        let set = timeline
            .and_then(|timeline| timeline_title.get(&timeline).copied())
            .ok_or_else(|| {
                NavError::Invalid(format!("chapter playlist {id} targets a missing timeline"))
            })?;
        let number = last.entry(set).or_insert(1);
        *number = number
            .checked_add(1)
            .ok_or_else(|| NavError::Invalid("too many chapter playlists".to_string()))?;
        places.insert(*title, (set, *number));
    }
    Ok(places)
}

/// Converts a one-based title index to a title number.
fn title_number(next: usize) -> Result<u8, NavError> {
    if next > MAX_TITLES {
        return Err(NavError::Invalid("too many titles".to_string()));
    }

    u8::try_from(next).map_err(|_| NavError::Invalid("too many titles".to_string()))
}

/// Builds timeline id to chapter count mapping.
fn build_chapter_counts(project: &Project) -> ChapterCountMap {
    project
        .timelines
        .iter()
        .map(|(id, timeline)| (*id, timeline.chapters.len()))
        .collect()
}

/// Builds playlist number, item-title, and end-action maps. Items are timelines, slideshows or chapter
/// playlists: all titles.
fn build_playlist_data(
    project: &Project,
    timeline_title: &TimelineTitleMap,
    slideshow_title: &SlideshowTitleMap,
    chapter_playlist_title: &ChapterPlaylistTitleMap,
) -> Result<PlaylistData, NavError> {
    let mut number = PlaylistNumberMap::new();
    let mut items = PlaylistItemMap::new();
    let mut end = PlaylistEndMap::new();

    for (index, (id, playlist)) in project.playlists.iter().enumerate() {
        let p = u8::try_from(
            index
                .checked_add(1)
                .ok_or_else(|| NavError::Invalid("too many playlists".to_string()))?,
        )
        .map_err(|_| NavError::Invalid("too many playlists".to_string()))?;

        let mut titles = Vec::with_capacity(playlist.items.len());
        for item in &playlist.items {
            let title = match item {
                PlaylistItem::Timeline(timeline) => timeline_title.get(timeline).copied(),
                PlaylistItem::Slideshow(slideshow) => slideshow_title.get(slideshow).copied(),
                PlaylistItem::ChapterPlaylist(list) => chapter_playlist_title.get(list).copied(),
            }
            .ok_or_else(|| {
                NavError::Invalid(format!("playlist {id} item {} does not exist", item.id()))
            })?;
            titles.push(title);
        }

        number.insert(*id, p);
        items.insert(*id, titles);
        end.insert(*id, playlist.end_action.clone());
    }

    Ok(PlaylistData { number, items, end })
}

/// Resolves the title menu id.
fn resolve_title_menu(
    project: &Project,
    menu_pgcn: &MenuPgcMap,
) -> Result<Option<MenuId>, NavError> {
    if let Link::Menu { id, .. } = &project.settings.title_remote {
        if menu_pgcn.contains_key(id) {
            return Ok(Some(*id));
        }

        return Err(NavError::Invalid(format!(
            "title remote menu {id} does not exist"
        )));
    }

    Ok(project.menus.keys().next().copied())
}

/// What asks for the button that the disc's Title Button names (GPRM10), when its menu would not come up with that one
/// by itself. The TITLE key calls a menu PGC, so a hidden one that runs this first is the disc's title menu.
fn title_button_select(project: &Project, ctx: &Context) -> Option<Cmd> {
    let Link::Menu { id, button } = &project.settings.title_remote else {
        return None;
    };
    let own = project.menus.get(id).and_then(default_highlight)?;
    let named = button.and_then(|button| button.checked_add(1))?;
    (named != u32::from(own))
        .then(|| select_button(ctx, *id, *button))
        .flatten()
}

/// Compiles all menu navigation. With `title_entry`, a hidden PGC is the disc's title menu, in place of `title_menu`.
fn compile_menus(
    project: &Project,
    ctx: &mut Context,
    title_menu: Option<MenuId>,
    title_entry: bool,
) -> Result<Vec<MenuNav>, NavError> {
    let mut menus = Vec::with_capacity(project.menus.len());
    let overrides = override_targets(project);
    let _ = ensure_override_dispatch(ctx, &overrides)?;

    for (id, menu) in &project.menus {
        let pgcn = ctx
            .menu_pgcn
            .get(id)
            .copied()
            .ok_or_else(|| NavError::Invalid(format!("menu {id} does not exist")))?;

        ctx.current_menu = pgcn;
        // Lines 1 to 4: highlight the menu's own button, or the one a link asked for (Encore's link to a menu's
        // button). The HLI forces no button, so a motion menu's later plays (LinkPGN) keep the viewer's.
        let mut pre = Vec::new();
        if let Some(own) = default_highlight(menu) {
            pre.extend([
                cmd::set_hl_btnn(own),
                cmd::if_eq_goto(GPRM_SELECT, 0, 4),
                cmd::set_hl_btnn_gprm(GPRM_SELECT),
                cmd::set_gprm(GPRM_SELECT, 0),
            ]);
        }
        pre.push(cmd::set_gprm(GPRM_LAST_MENU, pgcn));

        let mut buttons = Vec::with_capacity(menu.buttons.len());
        for (index, button) in menu.buttons.iter().enumerate() {
            // A button with an override, or one that selects an audio / subtitle track, goes through a hidden
            // PGC that sets those first (a button command is a single VM command).
            let number = override_of(&button.link, button.override_link.as_ref())
                .and_then(|link| override_number_of(&overrides, link));
            let streams = stn_command(button.audio, button.subtitle);
            if number.is_some() || streams.is_some() {
                let button_number = u8::try_from(index.saturating_add(1))
                    .map_err(|_| NavError::Invalid("too many buttons".to_string()))?;
                let kind = if number.is_some() {
                    HiddenKind::ButtonOverride {
                        menu: pgcn,
                        button: button_number,
                    }
                } else {
                    HiddenKind::ButtonStreams {
                        menu: pgcn,
                        button: button_number,
                    }
                };
                let (hidden, slot) = push_hidden(ctx, kind)?;
                let mut pre = Vec::new();
                pre.extend(set_override(ctx, number));
                pre.extend(streams);
                if button.link == Link::NotSet {
                    // Back on its menu, on this button.
                    pre.push(cmd::set_gprm(
                        GPRM_SELECT,
                        cmd::highlight_value(button_number),
                    ));
                }
                pre.extend(link_command(ctx, &button.link, None)?);
                set_hidden_pre(ctx, slot, pre)?;
                buttons.push(cmd::link_pgcn(hidden));
                continue;
            }
            if button.link == Link::NotSet {
                // A button that leads nowhere: the menu goes on with it highlighted (M6.841: LinkPGCN runs the menu's
                // pre commands, which highlight the menu's default button).
                let number = u8::try_from(index.saturating_add(1))
                    .map_err(|_| NavError::Invalid("too many buttons".to_string()))?;
                buttons.push(cmd::link_pgn(1, number));
                continue;
            }
            let commands = link_command(ctx, &button.link, None)?;
            if commands.len() > 1 {
                // A link to a menu's button: GPRM10, then the link (a button command is a single VM command).
                let button_number = u8::try_from(index.saturating_add(1))
                    .map_err(|_| NavError::Invalid("too many buttons".to_string()))?;
                let (hidden, slot) = push_hidden(
                    ctx,
                    HiddenKind::ButtonLink {
                        menu: pgcn,
                        button: button_number,
                    },
                )?;
                set_hidden_pre(ctx, slot, commands)?;
                buttons.push(cmd::link_pgcn(hidden));
                continue;
            }
            buttons.push(single_command(commands)?);
        }
        // The end action; with an override (and an end action that plays a title), the pending override is set
        // first, as for a timeline.
        let post = match &menu.end_action {
            Link::NotSet => Vec::new(),
            link => {
                let mut post = Vec::new();
                let number = override_of(link, menu.override_link.as_ref())
                    .and_then(|target| override_number_of(&overrides, target));
                post.extend(set_override(ctx, number));
                post.extend(link_command(ctx, link, None)?);
                post
            }
        };

        menus.push(MenuNav {
            menu: *id,
            pgcn,
            pre,
            buttons,
            post,
            title_menu: !title_entry && title_menu == Some(*id),
            prohibited_ops: disccraft_project::dvd_uop_mask(&menu.prohibited_ops)
                | disccraft_project::dvd_uop_mask(&project.settings.prohibited_ops),
        });
    }

    Ok(menus)
}

/// Compiles all title navigation.
fn compile_titles(project: &Project, ctx: &mut Context) -> Result<Vec<TitleNav>, NavError> {
    let mut titles = Vec::with_capacity(project.timelines.len());
    let overrides = override_targets(project);
    let override_dispatch = ensure_override_dispatch(ctx, &overrides)?;

    for (id, timeline) in &project.timelines {
        let title = resolve_timeline(ctx, *id)?;
        let pre = compile_title_pre(ctx, timeline.chapters.len())?;

        let mut post = title_end_checks(ctx, title, override_dispatch)?;
        let number = override_number(&overrides, timeline);
        post.extend(set_override(ctx, number));
        post.extend(link_command(ctx, &timeline.end_action, Some(title))?);
        let menu_remote = compile_menu_remote(ctx, &timeline.menu_remote, title)?;

        titles.push(TitleNav {
            timeline: *id,
            title,
            pre,
            post,
            menu_remote,
            prohibited_ops: disccraft_project::dvd_uop_mask(&timeline.prohibited_ops)
                | disccraft_project::dvd_uop_mask(&project.settings.prohibited_ops),
        });
    }

    Ok(titles)
}

/// Compiles a title's root menu (the remote's MENU key). The root menu lives in the title set, so it jumps to the
/// VMGM: straight to a menu, or through a hidden PGC that follows any other link like a button would.
fn compile_menu_remote(ctx: &mut Context, link: &Link, title: u8) -> Result<Vec<Cmd>, NavError> {
    let pgcn = match link {
        Link::NotSet => return Ok(Vec::new()),
        // "Return to Last Menu" (a new timeline's default) on a disc without menus: the key does nothing.
        Link::LastMenu if ctx.menu_count == 0 => return Ok(Vec::new()),
        Link::Menu { id, button } => return menu_from_elsewhere(ctx, *id, *button),
        Link::LastMenu => ensure_last_menu(ctx)?,
        other => {
            let pre = link_command(ctx, other, None)?;
            let (pgcn, index) = push_hidden(ctx, HiddenKind::MenuRemote { title })?;
            set_hidden_pre(ctx, index, pre)?;
            pgcn
        }
    };
    Ok(vec![cmd::jump_ss_vmgm_pgcn(pgcn)])
}

/// Compiles all slideshow navigation.
fn compile_slideshows(project: &Project, ctx: &mut Context) -> Result<Vec<SlideshowNav>, NavError> {
    let mut slideshows = Vec::with_capacity(project.slideshows.len());
    let overrides = override_targets(project);

    for (id, slideshow) in &project.slideshows {
        let title = resolve_slideshow(ctx, *id)?;
        // M6.841: with the check of an active playlist, as a timeline (a playlist stopped at its slideshows, which
        // went on with their own end actions).
        let dispatch = ctx.override_dispatch();
        let mut post = title_end_checks(ctx, title, dispatch)?;
        let number = override_of(&slideshow.end_action, slideshow.override_link.as_ref())
            .and_then(|target| override_number_of(&overrides, target));
        post.extend(set_override(ctx, number));
        post.extend(link_command(ctx, &slideshow.end_action, Some(title))?);

        slideshows.push(SlideshowNav {
            slideshow: *id,
            title,
            pre: forget_unless_kept(ctx)?,
            post,
            menu_remote: compile_menu_remote(ctx, &slideshow.menu_remote, title)?,
            prohibited_ops: disccraft_project::dvd_uop_mask(&slideshow.prohibited_ops)
                | disccraft_project::dvd_uop_mask(&project.settings.prohibited_ops),
        });
    }

    Ok(slideshows)
}

/// Compiles all chapter playlist navigation. A chapter playlist is a title in its master timeline's title set:
/// its pre commands dispatch a requested chapter like a timeline's, its post commands check overrides and
/// playlists, then follow its end action.
fn compile_chapter_playlists(
    project: &Project,
    ctx: &mut Context,
) -> Result<Vec<ChapterPlaylistNav>, NavError> {
    let mut out = Vec::with_capacity(project.chapter_playlists.len());
    let overrides = override_targets(project);
    let override_dispatch = ensure_override_dispatch(ctx, &overrides)?;

    for (id, playlist) in &project.chapter_playlists {
        let title = resolve_chapter_playlist(ctx, *id)?;
        let timeline = project.timelines.get(&playlist.timeline).ok_or_else(|| {
            NavError::Invalid(format!(
                "chapter playlist {id} targets missing timeline {}",
                playlist.timeline
            ))
        })?;
        let programs = playlist
            .program_numbers(timeline.chapters.len())
            .ok_or_else(|| {
                NavError::Invalid(format!("chapter playlist {id} names a missing chapter"))
            })?;
        if programs.is_empty() {
            return Err(NavError::Invalid(format!(
                "chapter playlist {id} has no entries"
            )));
        }
        let (_, vts_ttn) = place_of(ctx, title)?;

        let pre = compile_title_pre(ctx, programs.len())?;
        let mut post = title_end_checks(ctx, title, override_dispatch)?;
        let number = override_of(&playlist.end_action, playlist.override_link.as_ref())
            .and_then(|target| override_number_of(&overrides, target));
        post.extend(set_override(ctx, number));
        post.extend(link_command(ctx, &playlist.end_action, Some(title))?);

        out.push(ChapterPlaylistNav {
            chapter_playlist: *id,
            timeline: playlist.timeline,
            title,
            vts_ttn,
            programs,
            order: playlist.order,
            pre,
            post,
            prohibited_ops: disccraft_project::dvd_uop_mask(&playlist.prohibited_ops)
                | disccraft_project::dvd_uop_mask(&project.settings.prohibited_ops),
        });
    }

    Ok(out)
}

/// Sets the pending override `number`, if any, for the title or playlist a link is about to start, which belongs to no
/// playlist that played before.
fn set_override(ctx: &Context, number: Option<u16>) -> Vec<Cmd> {
    let Some(number) = number else {
        return Vec::new();
    };
    let mut commands = vec![
        cmd::set_gprm(GPRM_OVERRIDE, number),
        cmd::set_gprm(GPRM_KEEP, 1),
    ];
    if !ctx.playlist_number.is_empty() {
        commands.push(cmd::set_gprm(GPRM_ACTIVE_PLAYLIST, 0));
    }
    commands
}

/// What a title checks at its end before its own end action: the playlist it plays in goes on, then (M6.841: after the
/// playlist's last item, not its first) a pending override, set by what led to it, replaces the end action.
fn title_end_checks(
    ctx: &mut Context,
    title: u8,
    override_dispatch: Option<u16>,
) -> Result<Vec<Cmd>, NavError> {
    let mut post = Vec::new();
    if !ctx.playlist_number.is_empty() {
        let dispatch = ensure_playlist_dispatch(ctx)?;
        push_playlist_check(&mut post, title, dispatch);
    }
    if let Some(dispatch) = override_dispatch {
        push_override_check(&mut post, dispatch);
    }
    Ok(post)
}

/// M6.841: a title's first commands, which forget the playlist and the override of what played before, unless they are
/// this title's ([`GPRM_KEEP`]). None on a disc without either.
fn forget_unless_kept(ctx: &Context) -> Result<Vec<Cmd>, NavError> {
    let mut forget = Vec::new();
    if !ctx.playlist_number.is_empty() {
        forget.push(cmd::set_gprm(GPRM_ACTIVE_PLAYLIST, 0));
    }
    if ctx.has_overrides {
        forget.push(cmd::set_gprm(GPRM_OVERRIDE, 0));
    }
    if forget.is_empty() {
        return Ok(Vec::new());
    }
    let mut commands = unless_kept(forget)?;
    commands.push(cmd::set_gprm(GPRM_KEEP, 0));
    Ok(commands)
}

/// `commands` (the first of their list), passed over when [`GPRM_KEEP`] is 1.
fn unless_kept(commands: Vec<Cmd>) -> Result<Vec<Cmd>, NavError> {
    let next = u8::try_from(commands.len().saturating_add(2))
        .map_err(|_| NavError::Invalid("too many commands".to_string()))?;
    let mut all = vec![cmd::if_eq_goto(GPRM_KEEP, 1, next)];
    all.extend(commands);
    Ok(all)
}

/// Compiles title pre commands.
fn compile_title_pre(ctx: &Context, chapters: usize) -> Result<Vec<Cmd>, NavError> {
    let mut pre = forget_unless_kept(ctx)?;
    pre.extend(chapter_dispatch(chapters)?);
    Ok(pre)
}

/// The commands that go to the chapter a link asked for (GPRM0).
fn chapter_dispatch(chapters: usize) -> Result<Vec<Cmd>, NavError> {
    let mut pre = Vec::from([
        cmd::mov_gprm(GPRM_SCRATCH, GPRM_REQUESTED),
        cmd::set_gprm(GPRM_REQUESTED, 0),
    ]);

    // LinkPGN takes an 8-bit program number (a DVD title has at most 99 chapters).
    let max =
        u8::try_from(chapters).map_err(|_| NavError::Invalid("too many chapters".to_string()))?;

    pre.extend(
        (2..=max).map(|chapter| cmd::if_eq_link_pgn(GPRM_SCRATCH, u16::from(chapter), chapter)),
    );

    Ok(pre)
}

/// Compiles first-play commands.
fn compile_first_play(ctx: &mut Context, link: &Link) -> Result<Vec<Cmd>, NavError> {
    match link {
        Link::Stop => Ok(vec![cmd::exit()]),
        // Nothing has played yet to resume: as an unset first play.
        Link::NotSet | Link::LastMenu | Link::Resume => {
            if ctx.menu_count > 0 {
                Ok(vec![cmd::jump_ss_vmgm_pgcn(1)])
            } else {
                Ok(vec![cmd::jump_tt(1)])
            }
        }
        Link::Menu { id, button } => menu_from_elsewhere(ctx, *id, *button),
        Link::Timeline { id, chapter } => timeline_first_play_commands(ctx, *id, *chapter),
        Link::Playlist { id } => {
            // (A link to a PGC stays in its own domain: the first play's has the first play alone.)
            let pgcn = ensure_playlist_start(ctx, *id)?;
            Ok(vec![cmd::jump_ss_vmgm_pgcn(pgcn)])
        }
        Link::Slideshow { id } => {
            let title = resolve_slideshow(ctx, *id)?;
            Ok(vec![cmd::jump_tt(title)])
        }
        Link::ChapterPlaylist { id } => {
            let title = resolve_chapter_playlist(ctx, *id)?;
            Ok(vec![cmd::jump_tt(title)])
        }
    }
}

/// The `SetSTN` for the disc's audio / subtitle defaults, when either is set.
fn stream_selection(settings: &disccraft_project::DiscSettings) -> Option<Cmd> {
    stn_command(settings.audio_default, settings.subtitle_default)
}

/// The `SetSTN` that selects audio track `audio` (1 to 8) and / or a subtitle, when either is given.
fn stn_command(audio: Option<u8>, subtitle: disccraft_project::SubtitleDefault) -> Option<Cmd> {
    use disccraft_project::SubtitleDefault;
    let audio = audio
        .filter(|track| (1..=8).contains(track))
        .map(|track| track - 1);
    let subpicture = match subtitle {
        SubtitleDefault::NoChange => None,
        SubtitleDefault::Off => Some((false, 0)),
        SubtitleDefault::Stream(track) if (1..=32).contains(&track) => Some((true, track - 1)),
        SubtitleDefault::Stream(_) => None,
    };
    (audio.is_some() || subpicture.is_some()).then(|| cmd::set_stn(audio, subpicture))
}

/// Compiles first-play-like commands for a timeline target.
fn timeline_first_play_commands(
    ctx: &Context,
    id: TimelineId,
    chapter: u32,
) -> Result<Vec<Cmd>, NavError> {
    let title = resolve_timeline(ctx, id)?;
    let chapter_number = validate_chapter(ctx, id, chapter)?;

    if chapter_number > 1 {
        return Ok(vec![
            cmd::set_gprm(GPRM_REQUESTED, chapter_number),
            cmd::jump_tt(title),
        ]);
    }

    Ok(vec![cmd::jump_tt(title)])
}

/// Resolves one link into one or more VM commands.
fn link_command(ctx: &mut Context, link: &Link, from: Option<u8>) -> Result<Vec<Cmd>, NavError> {
    match link {
        Link::Stop => Ok(vec![cmd::exit()]),
        Link::NotSet => {
            if from.is_some() {
                Ok(vec![cmd::exit()])
            } else {
                Ok(vec![cmd::link_pgcn(ctx.current_menu)])
            }
        }
        Link::LastMenu => link_last_menu(ctx, from),
        // M6.528: a menu goes back to the title it was called from (RSM); a title cannot resume itself (RSM is for
        // menu PGCs), so there playback stops as with Stop.
        Link::Resume if from.is_some() => Ok(vec![cmd::exit()]),
        Link::Resume => Ok(vec![cmd::rsm()]),
        Link::Menu { id, button } => link_menu(ctx, *id, *button, from),
        Link::Timeline { id, chapter } => link_timeline(ctx, *id, *chapter, from),
        Link::Playlist { id } => link_playlist(ctx, *id, from),
        Link::Slideshow { id } => {
            let title = resolve_slideshow(ctx, *id)?;
            play_title(ctx, title, 1, from)
        }
        Link::ChapterPlaylist { id } => {
            let title = resolve_chapter_playlist(ctx, *id)?;
            play_title(ctx, title, 1, from)
        }
    }
}

/// Resolves a last-menu link.
fn link_last_menu(ctx: &mut Context, from: Option<u8>) -> Result<Vec<Cmd>, NavError> {
    let pgcn = ensure_last_menu(ctx)?;

    if from.is_some() {
        Ok(vec![cmd::call_ss_vmgm_pgcn(pgcn, 0)])
    } else {
        Ok(vec![cmd::link_pgcn(pgcn)])
    }
}

/// Asks menu `id` to highlight the button a link names (an index, GPRM10); nothing for a link to the menu alone.
fn select_button(ctx: &Context, id: MenuId, button: Option<u32>) -> Option<Cmd> {
    let count = ctx.menu_buttons.get(&id).copied().unwrap_or(0);
    let number = button
        .and_then(|button| usize::try_from(button).ok())
        .filter(|button| *button < count)
        .and_then(|button| u8::try_from(button.saturating_add(1)).ok())?;
    Some(cmd::set_gprm(GPRM_SELECT, cmd::highlight_value(number)))
}

/// A jump to menu `id` from outside the VMGM's menus and the titles: the first play, and a title set's root menu (the
/// remote's MENU key). M6.841: with the button the link names.
fn menu_from_elsewhere(
    ctx: &Context,
    id: MenuId,
    button: Option<u32>,
) -> Result<Vec<Cmd>, NavError> {
    let pgcn = resolve_menu(ctx, id)?;
    let mut commands: Vec<Cmd> = select_button(ctx, id, button).into_iter().collect();
    commands.push(cmd::jump_ss_vmgm_pgcn(pgcn));
    Ok(commands)
}

/// Resolves a menu link. A link to one of the menu's buttons (an index) asks the menu to highlight it (GPRM10).
fn link_menu(
    ctx: &Context,
    id: MenuId,
    button: Option<u32>,
    from: Option<u8>,
) -> Result<Vec<Cmd>, NavError> {
    let pgcn = resolve_menu(ctx, id)?;
    let mut commands: Vec<Cmd> = select_button(ctx, id, button).into_iter().collect();
    commands.push(if from.is_some() {
        cmd::call_ss_vmgm_pgcn(pgcn, 0)
    } else {
        cmd::link_pgcn(pgcn)
    });
    Ok(commands)
}

/// The button (one-based) a menu highlights when it is entered without one of its own: its default (the last
/// button when the default is out of range). `None` for a menu without buttons.
fn default_highlight(menu: &disccraft_project::Menu) -> Option<u8> {
    let count = menu.buttons.len();
    if count == 0 {
        return None;
    }
    let index = usize::try_from(menu.default_button)
        .unwrap_or(count)
        .min(count.saturating_sub(1));
    u8::try_from(index.saturating_add(1)).ok()
}

/// Resolves a timeline chapter link.
fn link_timeline(
    ctx: &mut Context,
    id: TimelineId,
    chapter: u32,
    from: Option<u8>,
) -> Result<Vec<Cmd>, NavError> {
    let title = resolve_timeline(ctx, id)?;
    let chapter_number = validate_chapter(ctx, id, chapter)?;

    play_title(ctx, title, chapter_number, from)
}

/// Plays `title` from `chapter`. The player has no way from one title set into another but through the VMGM (M6.842:
/// JumpTT is for the first play and the VMGM's menus alone; MPUCoder's table of jumps): a title calls a hidden PGC
/// there, which jumps. In its own title set it jumps by the title's number in the set.
fn play_title(
    ctx: &mut Context,
    title: u8,
    chapter: u16,
    from: Option<u8>,
) -> Result<Vec<Cmd>, NavError> {
    let Some(from) = from else {
        if chapter == 1 {
            return Ok(vec![cmd::jump_tt(title)]);
        }
        let pgcn = ensure_chapter_entry(ctx, title, chapter)?;
        return Ok(vec![cmd::link_pgcn(pgcn)]);
    };
    let ((own, _), (set, number)) = (place_of(ctx, from)?, place_of(ctx, title)?);
    if own != set {
        let pgcn = ensure_chapter_entry(ctx, title, chapter)?;
        return Ok(vec![cmd::call_ss_vmgm_pgcn(pgcn, 0)]);
    }
    let mut commands = Vec::new();
    if chapter > 1 {
        commands.push(cmd::set_gprm(GPRM_REQUESTED, chapter));
    }
    commands.push(cmd::jump_vts_tt(number));
    Ok(commands)
}

/// The title set `title` is in (named by the set's first title), and its number there.
fn place_of(ctx: &Context, title: u8) -> Result<(u8, u8), NavError> {
    ctx.title_places
        .get(&title)
        .copied()
        .ok_or_else(|| NavError::Invalid(format!("title {title} does not exist")))
}

/// Resolves a playlist link.
fn link_playlist(ctx: &mut Context, id: u64, from: Option<u8>) -> Result<Vec<Cmd>, NavError> {
    let pgcn = ensure_playlist_start(ctx, id)?;

    if from.is_some() {
        Ok(vec![cmd::call_ss_vmgm_pgcn(pgcn, 0)])
    } else {
        Ok(vec![cmd::link_pgcn(pgcn)])
    }
}

/// Ensures the hidden last-menu PGC exists.
fn ensure_last_menu(ctx: &mut Context) -> Result<u16, NavError> {
    if let Some(pgcn) = ctx.last_menu {
        return Ok(pgcn);
    }

    if ctx.menu_count == 0 {
        return Err(NavError::Invalid(
            "last menu requires at least one menu".to_string(),
        ));
    }

    let (pgcn, index) = push_hidden(ctx, HiddenKind::LastMenu)?;
    let menu_count = u16::try_from(ctx.menu_count)
        .map_err(|_| NavError::Invalid("too many menus".to_string()))?;

    let mut pre: Vec<Cmd> = (1..=menu_count)
        .map(|menu_pgcn| cmd::if_eq_link_pgcn(GPRM_LAST_MENU, menu_pgcn, menu_pgcn))
        .collect();
    pre.push(cmd::link_pgcn(1));

    set_hidden_table(ctx, index, pre)?;
    ctx.last_menu = Some(pgcn);

    Ok(pgcn)
}

/// Ensures a hidden chapter-entry PGC exists.
fn ensure_chapter_entry(ctx: &mut Context, title: u8, chapter: u16) -> Result<u16, NavError> {
    let key = (title, chapter);

    if let Some(&pgcn) = ctx.chapter_entries.get(&key) {
        return Ok(pgcn);
    }

    let pgcn = next_hidden_pgcn(ctx)?;
    let pre = vec![cmd::set_gprm(GPRM_REQUESTED, chapter), cmd::jump_tt(title)];

    ctx.hidden.push(HiddenPgc {
        kind: HiddenKind::ChapterEntry { title, chapter },
        pgcn,
        pre,
    });
    ctx.chapter_entries.insert(key, pgcn);

    Ok(pgcn)
}

/// Ensures a hidden playlist-start PGC exists.
fn ensure_playlist_start(ctx: &mut Context, id: u64) -> Result<u16, NavError> {
    if let Some(&(pgcn, _)) = ctx.playlist_start.get(&id) {
        return Ok(pgcn);
    }

    let (pgcn, index) = push_hidden(ctx, HiddenKind::PlaylistStart { playlist: id })?;
    ctx.playlist_start.insert(id, (pgcn, index));

    let pre = playlist_start_pre(ctx, id)?;
    set_hidden_pre(ctx, index, pre)?;

    Ok(pgcn)
}

/// Ensures the hidden playlist-dispatch PGC exists.
fn ensure_playlist_dispatch(ctx: &mut Context) -> Result<u16, NavError> {
    if let Some(pgcn) = ctx.playlist_dispatch {
        return Ok(pgcn);
    }

    let ids: Vec<u64> = ctx.playlist_number.keys().copied().collect();
    let mut routers = Vec::new();
    for id in &ids {
        routers.push(ensure_playlist_router(ctx, *id)?);
    }

    let (pgcn, index) = push_hidden(ctx, HiddenKind::PlaylistDispatch)?;
    ctx.playlist_dispatch = Some(pgcn);

    let mut pre = Vec::new();
    for (id, router) in ids.iter().zip(routers) {
        let p = playlist_number(ctx, *id)?;
        pre.push(cmd::if_eq_link_pgcn(
            GPRM_ACTIVE_PLAYLIST,
            u16::from(p),
            router,
        ));
    }
    pre.extend(fallback_commands(ctx));
    set_hidden_table(ctx, index, pre)?;

    Ok(pgcn)
}

/// Ensures a hidden playlist-router PGC exists.
fn ensure_playlist_router(ctx: &mut Context, id: u64) -> Result<u16, NavError> {
    if let Some(&pgcn) = ctx.playlist_router.get(&id) {
        return Ok(pgcn);
    }

    let count = playlist_item_count(ctx, id)?;
    let (pgcn, index) = push_hidden(ctx, HiddenKind::PlaylistRouter { playlist: id })?;
    ctx.playlist_router.insert(id, pgcn);

    let mut pre = Vec::new();
    if count > 0 {
        for position in 1..=count {
            let target = ensure_playlist_step_or_end(ctx, id, position)?;
            pre.push(cmd::if_eq_link_pgcn(GPRM_POSITION, position, target));
        }
    }
    pre.extend(fallback_commands(ctx));
    set_hidden_table(ctx, index, pre)?;

    Ok(pgcn)
}

/// Ensures a hidden playlist step or end PGC exists for one position.
fn ensure_playlist_step_or_end(ctx: &mut Context, id: u64, position: u16) -> Result<u16, NavError> {
    let key = (id, position);

    if let Some(&pgcn) = ctx.playlist_step.get(&key) {
        return Ok(pgcn);
    }

    let count = playlist_item_count(ctx, id)?;
    if position == 0 || position > count {
        return Err(NavError::Invalid(
            "playlist position out of range".to_string(),
        ));
    }

    let kind = if position < count {
        HiddenKind::PlaylistStep {
            playlist: id,
            position,
        }
    } else {
        HiddenKind::PlaylistEnd { playlist: id }
    };

    let (pgcn, index) = push_hidden(ctx, kind)?;
    ctx.playlist_step.insert(key, pgcn);

    let pre = if position < count {
        playlist_step_pre(ctx, id, position)?
    } else {
        playlist_end_pre(ctx, id)?
    };
    set_hidden_pre(ctx, index, pre)?;

    Ok(pgcn)
}

/// Builds playlist-start pre commands.
fn playlist_start_pre(ctx: &mut Context, id: u64) -> Result<Vec<Cmd>, NavError> {
    let p = playlist_number(ctx, id)?;
    let empty = ctx
        .playlist_items
        .get(&id)
        .map(|items| items.is_empty())
        .ok_or_else(|| NavError::Invalid(format!("playlist {id} does not exist")))?;

    // An override of the title left for a menu is not this playlist's.
    let mut pre = if ctx.has_overrides {
        unless_kept(vec![cmd::set_gprm(GPRM_OVERRIDE, 0)])?
    } else {
        Vec::new()
    };
    if empty {
        pre.push(cmd::set_gprm(GPRM_KEEP, 0));
        pre.extend(playlist_end_commands(ctx, id, pre.len())?);
        return Ok(pre);
    }

    let first = ctx
        .playlist_items
        .get(&id)
        .and_then(|items| items.first().copied())
        .ok_or_else(|| NavError::Invalid(format!("playlist {id} has no first item")))?;

    pre.extend([
        cmd::set_gprm(GPRM_ACTIVE_PLAYLIST, u16::from(p)),
        cmd::set_gprm(GPRM_POSITION, 1),
        cmd::set_gprm(GPRM_REQUESTED, 0),
        cmd::set_gprm(GPRM_KEEP, 1),
        cmd::jump_tt(first),
    ]);
    Ok(pre)
}

/// Builds playlist-step pre commands.
fn playlist_step_pre(ctx: &Context, id: u64, position: u16) -> Result<Vec<Cmd>, NavError> {
    let next_position = position
        .checked_add(1)
        .ok_or_else(|| NavError::Invalid("playlist position overflow".to_string()))?;
    let next_title = playlist_title_at(ctx, id, position)?;

    Ok(vec![
        cmd::set_gprm(GPRM_POSITION, next_position),
        cmd::set_gprm(GPRM_REQUESTED, 0),
        cmd::set_gprm(GPRM_KEEP, 1),
        cmd::jump_tt(next_title),
    ])
}

/// Builds playlist-end pre commands.
fn playlist_end_pre(ctx: &mut Context, id: u64) -> Result<Vec<Cmd>, NavError> {
    let mut pre = vec![
        cmd::set_gprm(GPRM_ACTIVE_PLAYLIST, 0),
        cmd::set_gprm(GPRM_POSITION, 0),
    ];
    pre.extend(playlist_end_commands(ctx, id, pre.len())?);
    Ok(pre)
}

/// Builds playlist end-action commands for the VMGM domain, behind `before` other commands of their list: a pending
/// override (M6.841) replaces the playlist's end action.
fn playlist_end_commands(ctx: &mut Context, id: u64, before: usize) -> Result<Vec<Cmd>, NavError> {
    let end = ctx
        .playlist_end
        .get(&id)
        .cloned()
        .ok_or_else(|| NavError::Invalid(format!("playlist {id} does not exist")))?;

    let mut commands = Vec::new();
    if let Some(dispatch) = ctx.override_dispatch() {
        let next = u8::try_from(before.saturating_add(3))
            .map_err(|_| NavError::Invalid("too many commands".to_string()))?;
        commands.push(cmd::if_eq_goto(GPRM_OVERRIDE, 0, next));
        commands.push(cmd::link_pgcn(dispatch));
    }
    commands.extend(after_a_title(ctx, &end)?);
    Ok(commands)
}

/// A link followed in the VMGM for a title that has ended (a playlist's end action, an override): there is nothing to
/// resume (Project Check warns), and nothing set stops, as at a title's end.
fn after_a_title(ctx: &mut Context, link: &Link) -> Result<Vec<Cmd>, NavError> {
    match link {
        Link::Stop | Link::NotSet | Link::Resume => Ok(vec![cmd::exit()]),
        link => link_command(ctx, link, None),
    }
}

/// Builds fallback commands for playlist dispatch and routers.
fn fallback_commands(ctx: &Context) -> Vec<Cmd> {
    let mut pre = vec![cmd::set_gprm(GPRM_ACTIVE_PLAYLIST, 0)];

    if ctx.menu_count > 0 {
        pre.push(cmd::link_pgcn(1));
    } else {
        pre.push(cmd::exit());
    }

    pre
}

/// The overrides in the project, without repeats, in timeline order. A timeline's override counts only when its
/// end action leads to another title (a timeline, chapter, slideshow or playlist): the override replaces that
/// title's end action.
fn override_targets(project: &Project) -> Vec<Link> {
    let mut targets: Vec<Link> = Vec::new();
    let mut add = |link: Option<&Link>| {
        if let Some(link) = link
            && !targets.contains(link)
        {
            targets.push(link.clone());
        }
    };
    add(override_of(
        &project.settings.first_play,
        project.settings.first_play_override.as_ref(),
    ));
    for timeline in project.timelines.values() {
        add(effective_override(timeline));
    }
    for slideshow in project.slideshows.values() {
        add(override_of(
            &slideshow.end_action,
            slideshow.override_link.as_ref(),
        ));
    }
    for playlist in project.chapter_playlists.values() {
        add(override_of(
            &playlist.end_action,
            playlist.override_link.as_ref(),
        ));
    }
    for menu in project.menus.values() {
        add(override_of(&menu.end_action, menu.override_link.as_ref()));
        for button in &menu.buttons {
            add(override_of(&button.link, button.override_link.as_ref()));
        }
    }
    targets
}

/// An override, when it applies: `link` (an end action or a button's link) plays a title and `override_link` is set.
fn override_of<'a>(link: &Link, override_link: Option<&'a Link>) -> Option<&'a Link> {
    override_link.filter(|target| link.plays_title() && !target.is_not_set())
}

/// A timeline's override, when it applies (see [`override_targets`]).
fn effective_override(timeline: &disccraft_project::Timeline) -> Option<&Link> {
    override_of(&timeline.end_action, timeline.override_link.as_ref())
}

/// The one-based number of a timeline's override among `targets`.
fn override_number(targets: &[Link], timeline: &disccraft_project::Timeline) -> Option<u16> {
    override_number_of(targets, effective_override(timeline)?)
}

/// The one-based number of `link` among the override `targets`.
fn override_number_of(targets: &[Link], link: &Link) -> Option<u16> {
    let index = targets.iter().position(|target| target == link)?;
    u16::try_from(index.checked_add(1)?).ok()
}

/// Builds the hidden override PGCs (one per target, plus the dispatch that routes GPRM7 to them). `None` when the
/// project has no overrides.
fn ensure_override_dispatch(ctx: &mut Context, targets: &[Link]) -> Result<Option<u16>, NavError> {
    if targets.is_empty() {
        return Ok(None);
    }
    if let Some(pgcn) = ctx.override_dispatch() {
        return Ok(Some(pgcn));
    }
    let mut routes = Vec::with_capacity(targets.len());
    for (index, link) in targets.iter().enumerate() {
        let number = u16::try_from(index.saturating_add(1))
            .map_err(|_| NavError::Invalid("too many overrides".to_string()))?;
        let (pgcn, slot) = push_hidden(ctx, HiddenKind::Override { number })?;
        let mut pre = vec![cmd::set_gprm(GPRM_OVERRIDE, 0)];
        pre.extend(after_a_title(ctx, link)?);
        set_hidden_pre(ctx, slot, pre)?;
        routes.push((number, pgcn));
    }
    let (pgcn, slot) = push_hidden(ctx, HiddenKind::OverrideDispatch)?;
    let mut pre: Vec<Cmd> = routes
        .iter()
        .map(|(number, target)| cmd::if_eq_link_pgcn(GPRM_OVERRIDE, *number, *target))
        .collect();
    pre.push(cmd::set_gprm(GPRM_OVERRIDE, 0));
    pre.extend(fallback_commands(ctx));
    set_hidden_table(ctx, slot, pre)?;
    Ok(Some(pgcn))
}

/// Pushes the override check to a title post command list: with an override pending, call the dispatch.
fn push_override_check(post: &mut Vec<Cmd>, dispatch: u16) {
    post.push(cmd::set_gprm(GPRM_SCRATCH_ZERO, 0));
    post.push(cmd::if_ne_regs_call_ss_vmgm_pgcn(
        GPRM_OVERRIDE,
        GPRM_SCRATCH_ZERO,
        dispatch,
    ));
}

/// Pushes the playlist-check commands to a title post command list.
fn push_playlist_check(post: &mut Vec<Cmd>, title: u8, dispatch: u16) {
    post.push(cmd::set_gprm(GPRM_SCRATCH_ZERO, 0));
    post.push(cmd::set_gprm(GPRM_SCRATCH_TITLE, u16::from(title)));
    post.push(cmd::if_ne_regs_call_ss_vmgm_pgcn(
        GPRM_ACTIVE_PLAYLIST,
        GPRM_SCRATCH_ZERO,
        dispatch,
    ));
}

/// Pushes a hidden PGC placeholder and returns its PGCN and vector index.
fn push_hidden(ctx: &mut Context, kind: HiddenKind) -> Result<(u16, usize), NavError> {
    let pgcn = next_hidden_pgcn(ctx)?;
    let index = ctx.hidden.len();
    ctx.hidden.push(HiddenPgc {
        kind,
        pgcn,
        pre: Vec::new(),
    });

    Ok((pgcn, index))
}

/// Sets the pre commands of a previously pushed hidden PGC.
fn set_hidden_pre(ctx: &mut Context, index: usize, pre: Vec<Cmd>) -> Result<(), NavError> {
    let Some(hidden) = ctx.hidden.get_mut(index) else {
        return Err(NavError::Invalid("hidden PGC disappeared".to_string()));
    };

    hidden.pre = pre;
    Ok(())
}

/// Sets the pre commands of a previously pushed hidden PGC that picks among many (a conditional link for each, then what
/// runs when none applies; no Goto). What is past [`MAX_PGC_COMMANDS`] goes on in further hidden PGCs, each reached by the
/// last command of the one before.
fn set_hidden_table(
    ctx: &mut Context,
    index: usize,
    mut commands: Vec<Cmd>,
) -> Result<(), NavError> {
    let mut index = index;
    while commands.len() > MAX_PGC_COMMANDS {
        let rest = commands.split_off(MAX_PGC_COMMANDS.saturating_sub(1));
        let (pgcn, next) = push_hidden(ctx, HiddenKind::GoesOn)?;
        commands.push(cmd::link_pgcn(pgcn));
        set_hidden_pre(ctx, index, commands)?;
        (index, commands) = (next, rest);
    }
    set_hidden_pre(ctx, index, commands)
}

/// Returns the next hidden VMGM PGCN.
fn next_hidden_pgcn(ctx: &Context) -> Result<u16, NavError> {
    let total = ctx
        .menu_count
        .checked_add(ctx.hidden.len())
        .and_then(|value| value.checked_add(1))
        .ok_or_else(|| NavError::Invalid("too many VMGM PGCs".to_string()))?;

    if total > MAX_VTGM_PGCN {
        return Err(NavError::Invalid("too many VMGM PGCs".to_string()));
    }

    u16::try_from(total).map_err(|_| NavError::Invalid("too many VMGM PGCs".to_string()))
}

/// Checks the final VMGM PGC count.
fn check_pgc_limit(ctx: &Context) -> Result<(), NavError> {
    let total = ctx
        .menu_count
        .checked_add(ctx.hidden.len())
        .ok_or_else(|| NavError::Invalid("too many VMGM PGCs".to_string()))?;

    if total > MAX_VTGM_PGCN {
        return Err(NavError::Invalid("too many VMGM PGCs".to_string()));
    }

    Ok(())
}

/// Resolves a menu id to its VMGM PGCN.
fn resolve_menu(ctx: &Context, id: MenuId) -> Result<u16, NavError> {
    ctx.menu_pgcn
        .get(&id)
        .copied()
        .ok_or_else(|| NavError::Invalid(format!("menu {id} does not exist")))
}

/// Resolves a timeline id to its title number.
fn resolve_timeline(ctx: &Context, id: TimelineId) -> Result<u8, NavError> {
    ctx.timeline_title
        .get(&id)
        .copied()
        .ok_or_else(|| NavError::Invalid(format!("timeline {id} does not exist")))
}

/// Resolves a slideshow id to its title number.
fn resolve_slideshow(ctx: &Context, id: u64) -> Result<u8, NavError> {
    ctx.slideshow_title
        .get(&id)
        .copied()
        .ok_or_else(|| NavError::Invalid(format!("slideshow {id} does not exist")))
}

/// Resolves a chapter playlist id to its title number.
fn resolve_chapter_playlist(ctx: &Context, id: u64) -> Result<u8, NavError> {
    ctx.chapter_playlist_title
        .get(&id)
        .copied()
        .ok_or_else(|| NavError::Invalid(format!("chapter playlist {id} does not exist")))
}

/// Resolves a playlist id to its one-based playlist number.
fn playlist_number(ctx: &Context, id: u64) -> Result<u8, NavError> {
    ctx.playlist_number
        .get(&id)
        .copied()
        .ok_or_else(|| NavError::Invalid(format!("playlist {id} does not exist")))
}

/// Returns the item count of a playlist as a one-based position limit.
fn playlist_item_count(ctx: &Context, id: u64) -> Result<u16, NavError> {
    let len = ctx
        .playlist_items
        .get(&id)
        .map(|items| items.len())
        .ok_or_else(|| NavError::Invalid(format!("playlist {id} does not exist")))?;

    u16::try_from(len).map_err(|_| NavError::Invalid("playlist too long".to_string()))
}

/// Returns the title number of a playlist item by zero-based index.
fn playlist_title_at(ctx: &Context, id: u64, index: u16) -> Result<u8, NavError> {
    let index = usize::from(index);

    ctx.playlist_items
        .get(&id)
        .and_then(|items| items.get(index).copied())
        .ok_or_else(|| NavError::Invalid(format!("playlist {id} item {index} does not exist")))
}

/// Validates a zero-based chapter index and returns the one-based chapter number.
fn validate_chapter(ctx: &Context, id: TimelineId, chapter: u32) -> Result<u16, NavError> {
    let count = ctx
        .chapter_counts
        .get(&id)
        .copied()
        .ok_or_else(|| NavError::Invalid(format!("timeline {id} does not exist")))?;

    let index = usize::try_from(chapter)
        .map_err(|_| NavError::Invalid("chapter index too large".to_string()))?;

    if index >= count {
        return Err(NavError::Invalid(format!(
            "chapter {chapter} does not exist in timeline {id}"
        )));
    }

    let number = chapter
        .checked_add(1)
        .ok_or_else(|| NavError::Invalid("chapter number overflow".to_string()))?;

    u16::try_from(number).map_err(|_| NavError::Invalid("chapter number too large".to_string()))
}

/// Converts a command vector into exactly one command.
fn single_command(mut commands: Vec<Cmd>) -> Result<Cmd, NavError> {
    if commands.len() != 1 {
        return Err(NavError::Invalid(
            "button command must be a single instruction".to_string(),
        ));
    }

    commands
        .pop()
        .ok_or_else(|| NavError::Invalid("button command missing".to_string()))
}

#[cfg(test)]
mod tests {
    /// The first lines of a menu's pre commands: highlight button `own`, unless a link asked for another (GPRM10).
    fn highlight_lines(own: u8) -> Vec<crate::Cmd> {
        vec![
            cmd::set_hl_btnn(own),
            cmd::if_eq_goto(10, 0, 4),
            cmd::set_hl_btnn_gprm(10),
            cmd::set_gprm(10, 0),
        ]
    }

    #[test]
    fn a_link_to_a_menus_button_asks_the_menu_to_highlight_it()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let first = project.add_menu(Some("First".to_string()))?;
        let second = project.add_menu(Some("Second".to_string()))?;
        project.add_button(second, "A".to_string(), None, Link::Stop)?;
        project.add_button(second, "B".to_string(), None, Link::Stop)?;
        project.add_button(second, "C".to_string(), None, Link::Stop)?;
        let to = |button: Option<u32>| Link::Menu { id: second, button };
        project.add_button(first, "To C".to_string(), None, to(Some(2)))?;
        project.add_button(first, "To second".to_string(), None, to(None))?;
        project.add_button(first, "To nothing".to_string(), None, to(Some(9)))?;
        project.menu_mut(second).ok_or("menu")?.default_button = 1;
        project.menu_mut(first).ok_or("menu")?.end_action = to(Some(0));

        let nav = compile(&project)?;
        let menu_of = |id: disccraft_project::MenuId| {
            nav.menus
                .iter()
                .find(|menu| menu.menu == id)
                .ok_or("menu nav")
        };
        let (first_nav, second_nav) = (menu_of(first)?, menu_of(second)?);
        // The second menu highlights its default (button 2) unless asked.
        assert!(second_nav.pre.starts_with(&highlight_lines(2)));
        // A button links through a hidden PGC that asks for button 3; a plain link and a button the menu does not
        // have go straight there.
        let plain = cmd::link_pgcn(second_nav.pgcn);
        assert_eq!(first_nav.buttons.get(1), Some(&plain));
        assert_eq!(first_nav.buttons.get(2), Some(&plain));
        let hidden = nav
            .hidden
            .iter()
            .find(|hidden| matches!(hidden.kind, HiddenKind::ButtonLink { button: 1, .. }))
            .ok_or("hidden PGC")?;
        assert_eq!(
            first_nav.buttons.first(),
            Some(&cmd::link_pgcn(hidden.pgcn))
        );
        assert_eq!(
            hidden.pre,
            vec![cmd::set_gprm(10, cmd::highlight_value(3)), plain]
        );
        // The end action asks for button 1 in its post commands.
        assert_eq!(
            first_nav.post,
            vec![cmd::set_gprm(10, cmd::highlight_value(1)), plain]
        );
        Ok(())
    }

    use super::{HiddenKind, NavError, chapter_dispatch, compile};
    use crate::cmd;
    use disccraft_project::{Link, Project, Tick};

    /// M6.528: Resume on a menu's button and end action goes back to the title the menu was called from (RSM); a
    /// title's end action cannot resume (RSM is for menu PGCs) and stops.
    #[test]
    fn resume_goes_back_from_a_menu_and_stops_a_title() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let asset = project.add_asset(std::path::Path::new("movie.mp4"))?;
        let timeline = project.add_timeline(asset, None)?;
        project
            .timeline_mut(timeline)
            .ok_or("missing timeline")?
            .end_action = Link::Resume;
        let menu = project.add_menu(Some("Main".to_string()))?;
        project.add_button(menu, "Back".to_string(), None, Link::Resume)?;
        project.menu_mut(menu).ok_or("missing menu")?.end_action = Link::Resume;

        let nav = compile(&project)?;
        let menu_nav = nav.menus.first().ok_or("missing menu nav")?;
        assert_eq!(menu_nav.buttons, vec![cmd::rsm()]);
        assert_eq!(menu_nav.post, vec![cmd::rsm()]);
        let title = nav.titles.first().ok_or("missing title")?;
        assert!(title.post.contains(&cmd::exit()), "{:?}", title.post);
        assert!(!title.post.contains(&cmd::rsm()));
        assert_eq!(cmd::rsm(), [0x20, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10]);
        Ok(())
    }

    #[test]
    fn compiles_simple_project() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();

        let asset = project.add_asset(std::path::Path::new("movie.mp4"))?;
        let timeline = project.add_timeline(asset, None)?;
        project.add_chapter(timeline, Tick(100), None)?;
        project.add_chapter(timeline, Tick(200), None)?;
        project
            .timeline_mut(timeline)
            .ok_or("missing timeline")?
            .end_action = Link::LastMenu;

        let menu = project.add_menu(Some("Main".to_string()))?;
        project.add_button(
            menu,
            "Chapter 1".to_string(),
            None,
            Link::Timeline {
                id: timeline,
                chapter: 0,
            },
        )?;
        project.add_button(
            menu,
            "Chapter 2".to_string(),
            None,
            Link::Timeline {
                id: timeline,
                chapter: 1,
            },
        )?;
        project.add_button(
            menu,
            "Chapter 3".to_string(),
            None,
            Link::Timeline {
                id: timeline,
                chapter: 2,
            },
        )?;
        project.settings.first_play = Link::Menu {
            id: menu,
            button: None,
        };

        let nav = compile(&project)?;

        assert_eq!(nav.first_play, vec![cmd::jump_ss_vmgm_pgcn(1)]);

        let menu_nav = nav.menus.first().ok_or("missing menu nav")?;
        assert_eq!(menu_nav.menu, menu);
        assert_eq!(menu_nav.pgcn, 1);
        assert!(menu_nav.title_menu);
        assert_eq!(
            menu_nav.pre,
            [highlight_lines(1), vec![cmd::set_gprm(2, 1)]].concat()
        );
        assert_eq!(menu_nav.buttons.len(), 3);
        assert_eq!(
            menu_nav.buttons.first().copied().ok_or("missing button")?,
            cmd::jump_tt(1)
        );

        let chapter2 = find_hidden(&nav, |kind| {
            matches!(kind, HiddenKind::ChapterEntry { chapter: 2, .. })
        })?;
        let chapter3 = find_hidden(&nav, |kind| {
            matches!(kind, HiddenKind::ChapterEntry { chapter: 3, .. })
        })?;
        let last_menu = find_hidden(&nav, |kind| matches!(kind, HiddenKind::LastMenu))?;

        assert_eq!(
            menu_nav.buttons.get(1).copied().ok_or("missing button")?,
            cmd::link_pgcn(chapter2)
        );
        assert_eq!(
            menu_nav.buttons.get(2).copied().ok_or("missing button")?,
            cmd::link_pgcn(chapter3)
        );

        let title_nav = nav.titles.first().ok_or("missing title nav")?;
        assert_eq!(title_nav.timeline, timeline);
        assert_eq!(title_nav.title, 1);
        assert_eq!(
            title_nav.pre,
            vec![
                cmd::mov_gprm(1, 0),
                cmd::set_gprm(0, 0),
                cmd::if_eq_link_pgn(1, 2, 2),
                cmd::if_eq_link_pgn(1, 3, 3),
            ]
        );
        assert_eq!(title_nav.post, vec![cmd::call_ss_vmgm_pgcn(last_menu, 0)]);
        assert_eq!(nav.hidden.len(), 3);

        // M6.870: the Title Button on the menu's own button calls the menu; on another, a PGC that asks for it.
        for (button, entry) in [(0, false), (2, true)] {
            project.settings.title_remote = Link::Menu {
                id: menu,
                button: Some(button),
            };
            let nav = compile(&project)?;
            let menu_nav = nav.menus.first().ok_or("missing menu nav")?;
            assert_eq!(menu_nav.title_menu, !entry);
            let hidden = nav
                .hidden
                .iter()
                .find(|hidden| hidden.kind == HiddenKind::TitleButton);
            assert_eq!(
                hidden.map(|hidden| hidden.pre.clone()),
                entry.then(|| vec![
                    cmd::set_gprm(10, cmd::highlight_value(3)),
                    cmd::link_pgcn(1)
                ])
            );
        }

        Ok(())
    }

    #[test]
    fn compiles_playlist_project() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();

        let asset1 = project.add_asset(std::path::Path::new("a.mp4"))?;
        let asset2 = project.add_asset(std::path::Path::new("b.mp4"))?;
        let asset3 = project.add_asset(std::path::Path::new("c.mp4"))?;
        let t1 = project.add_timeline(asset1, None)?;
        let t2 = project.add_timeline(asset2, None)?;
        let t3 = project.add_timeline(asset3, None)?;
        // Without a menu remote (a new timeline's is "return to last menu"), so only the playlist's hidden PGCs
        // are counted below.
        for timeline in [t1, t2, t3] {
            project
                .timeline_mut(timeline)
                .ok_or("missing timeline")?
                .menu_remote = Link::NotSet;
        }

        let menu = project.add_menu(Some("Main".to_string()))?;
        let playlist = project.add_playlist(None)?;
        project.add_playlist_item(playlist, t1)?;
        project.add_playlist_item(playlist, t3)?;
        project
            .playlist_mut(playlist)
            .ok_or("missing playlist")?
            .end_action = Link::Menu {
            id: menu,
            button: None,
        };

        project.add_button(
            menu,
            "Playlist".to_string(),
            None,
            Link::Playlist { id: playlist },
        )?;
        project.add_button(
            menu,
            "Title 2".to_string(),
            None,
            Link::Timeline { id: t2, chapter: 0 },
        )?;

        let nav = compile(&project)?;

        assert_eq!(nav.menus.len(), 1);
        assert_eq!(nav.titles.len(), 3);
        assert!(nav.slideshows.is_empty());

        let dispatch = find_hidden(&nav, |kind| matches!(kind, HiddenKind::PlaylistDispatch))?;
        let start = find_hidden(&nav, |kind| {
            matches!(kind, HiddenKind::PlaylistStart { .. })
        })?;
        let router = find_hidden(&nav, |kind| {
            matches!(kind, HiddenKind::PlaylistRouter { .. })
        })?;
        let step = find_hidden(&nav, |kind| {
            matches!(kind, HiddenKind::PlaylistStep { position: 1, .. })
        })?;
        let end = find_hidden(&nav, |kind| matches!(kind, HiddenKind::PlaylistEnd { .. }))?;

        assert_eq!(nav.hidden.len(), 5);

        let menu_nav = nav.menus.first().ok_or("missing menu nav")?;
        assert_eq!(
            menu_nav.pre,
            [highlight_lines(1), vec![cmd::set_gprm(2, 1)]].concat()
        );
        assert_eq!(
            menu_nav.buttons.first().copied().ok_or("missing button")?,
            cmd::link_pgcn(start)
        );
        assert_eq!(
            menu_nav.buttons.get(1).copied().ok_or("missing button")?,
            cmd::jump_tt(2)
        );

        assert_eq!(
            hidden_pre(&nav, start)?,
            vec![
                cmd::set_gprm(3, 1),
                cmd::set_gprm(4, 1),
                cmd::set_gprm(0, 0),
                cmd::set_gprm(super::GPRM_KEEP, 1),
                cmd::jump_tt(1),
            ]
        );
        assert_eq!(
            hidden_pre(&nav, router)?,
            vec![
                cmd::if_eq_link_pgcn(4, 1, step),
                cmd::if_eq_link_pgcn(4, 2, end),
                cmd::set_gprm(3, 0),
                cmd::link_pgcn(1),
            ]
        );
        assert_eq!(
            hidden_pre(&nav, step)?,
            vec![
                cmd::set_gprm(4, 2),
                cmd::set_gprm(0, 0),
                cmd::set_gprm(super::GPRM_KEEP, 1),
                cmd::jump_tt(3),
            ]
        );
        assert_eq!(
            hidden_pre(&nav, end)?,
            vec![cmd::set_gprm(3, 0), cmd::set_gprm(4, 0), cmd::link_pgcn(1),]
        );
        assert_eq!(
            hidden_pre(&nav, dispatch)?,
            vec![
                cmd::if_eq_link_pgcn(3, 1, router),
                cmd::set_gprm(3, 0),
                cmd::link_pgcn(1),
            ]
        );

        for title_nav in &nav.titles {
            // M6.841: a title forgets the playlist that played before, unless it is the playlist's.
            assert_eq!(
                title_nav.pre.get(..3),
                Some(
                    [
                        cmd::if_eq_goto(super::GPRM_KEEP, 1, 3),
                        cmd::set_gprm(3, 0),
                        cmd::set_gprm(super::GPRM_KEEP, 0),
                    ]
                    .as_slice()
                )
            );
            assert_eq!(
                title_nav.post.first().copied().ok_or("missing post")?,
                cmd::set_gprm(5, 0)
            );
            assert_eq!(
                title_nav.post.get(1).copied().ok_or("missing post")?,
                cmd::set_gprm(6, u16::from(title_nav.title))
            );
            assert_eq!(
                title_nav.post.get(2).copied().ok_or("missing post")?,
                cmd::if_ne_regs_call_ss_vmgm_pgcn(3, 5, dispatch)
            );
        }

        Ok(())
    }

    #[test]
    fn compiles_slideshow_title() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();

        let video = project.add_asset(std::path::Path::new("movie.mp4"))?;
        let _timeline = project.add_timeline(video, None)?;
        let _image = project.add_asset(std::path::Path::new("slide.png"))?;
        let slideshow = project.add_slideshow(None)?;
        let menu = project.add_menu(None)?;

        project.add_button(
            menu,
            "Slide".to_string(),
            None,
            Link::Slideshow { id: slideshow },
        )?;

        let nav = compile(&project)?;

        assert_eq!(nav.titles.first().ok_or("missing title")?.title, 1);

        let slide_nav = nav.slideshows.first().ok_or("missing slideshow")?;
        assert_eq!(slide_nav.slideshow, slideshow);
        assert_eq!(slide_nav.title, 2);
        assert!(slide_nav.pre.is_empty());
        assert_eq!(slide_nav.post, vec![cmd::exit()]);
        // M6.843: the remote's MENU key goes back to the last menu, and the disc's operations are prohibited in it too.
        let last_menu = find_hidden(&nav, |kind| matches!(kind, HiddenKind::LastMenu))?;
        assert_eq!(
            slide_nav.menu_remote,
            vec![cmd::jump_ss_vmgm_pgcn(last_menu)]
        );
        assert_eq!(slide_nav.prohibited_ops, 0);
        let mut strict = project.clone();
        strict.settings.prohibited_ops = vec![disccraft_project::UserOp::Stop];
        let mask = disccraft_project::dvd_uop_mask(&strict.settings.prohibited_ops);
        assert!(mask != 0);
        assert_eq!(
            compile(&strict)?
                .slideshows
                .first()
                .map(|show| show.prohibited_ops),
            Some(mask)
        );
        let mut plain = Project::default();
        let _ = plain.add_slideshow(None)?;
        let menuless = compile(&plain)?;
        assert!(
            menuless
                .slideshows
                .iter()
                .all(|show| show.menu_remote.is_empty())
        );

        assert_eq!(
            nav.menus
                .first()
                .ok_or("missing menu")?
                .buttons
                .first()
                .copied()
                .ok_or("missing button")?,
            cmd::jump_tt(2)
        );

        Ok(())
    }

    #[test]
    fn missing_chapter_playlist_is_invalid() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let menu = project.add_menu(None)?;
        project.add_button(
            menu,
            "Chapter playlist".to_string(),
            None,
            Link::ChapterPlaylist { id: 1 },
        )?;

        let err = compile(&project).err().ok_or("expected error")?;
        assert!(matches!(err, NavError::Invalid(_)));

        Ok(())
    }

    /// A chapter playlist is a title after the timelines and slideshows, VTS title 2 of its master timeline; a
    /// button jumps to it, its pre commands dispatch a requested chapter among its own entries, and its end
    /// action (here: the menu) follows the override check.
    #[test]
    fn chapter_playlist_becomes_a_title_in_the_master_title_set()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let asset = project.add_asset(std::path::Path::new("a.m2v"))?;
        let timeline = project.add_timeline(asset, None)?;
        let _ = project.add_chapter(
            timeline,
            disccraft_project::Tick(254_016_000_000 * 10),
            None,
        )?;
        let _ = project.add_chapter(
            timeline,
            disccraft_project::Tick(254_016_000_000 * 20),
            None,
        )?;
        let slideshow = project.add_slideshow(None)?;
        let menu = project.add_menu(None)?;
        let playlist = project.add_chapter_playlist(timeline, None)?;
        let _ = project.add_chapter_playlist_entry(playlist, 2, None)?;
        let _ = project.add_chapter_playlist_entry(playlist, 0, None)?;
        let _ = project.add_chapter_playlist_entry(playlist, 2, None)?;
        project.add_button(
            menu,
            "Highlights".to_string(),
            None,
            Link::ChapterPlaylist { id: playlist },
        )?;
        if let Some(list) = project.chapter_playlist_mut(playlist) {
            list.end_action = Link::Menu {
                id: menu,
                button: None,
            };
        }
        project.settings.first_play = Link::ChapterPlaylist { id: playlist };
        let _ = slideshow;

        let nav = compile(&project)?;
        let compiled = nav
            .chapter_playlists
            .first()
            .ok_or("missing chapter playlist")?;
        assert_eq!(compiled.chapter_playlist, playlist);
        assert_eq!(compiled.timeline, timeline);
        assert_eq!(compiled.title, 3);
        assert_eq!(compiled.vts_ttn, 2);
        assert_eq!(compiled.programs, vec![3, 1, 3]);
        assert_eq!(compiled.pre, chapter_dispatch(3)?);
        assert_eq!(compiled.post, vec![cmd::call_ss_vmgm_pgcn(1, 0)]);
        assert_eq!(
            nav.menus
                .first()
                .ok_or("missing menu")?
                .buttons
                .first()
                .copied(),
            Some(cmd::jump_tt(3))
        );
        assert_eq!(nav.first_play, vec![cmd::jump_tt(3)]);

        // An empty chapter playlist cannot be built.
        if let Some(list) = project.chapter_playlist_mut(playlist) {
            list.chapters.clear();
        }
        assert!(compile(&project).is_err());
        Ok(())
    }

    #[test]
    fn missing_timeline_is_invalid() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let menu = project.add_menu(None)?;
        project.add_button(
            menu,
            "Missing".to_string(),
            None,
            Link::Timeline {
                id: disccraft_project::TimelineId(999),
                chapter: 0,
            },
        )?;

        let err = compile(&project).err().ok_or("expected error")?;
        assert!(matches!(err, NavError::Invalid(_)));

        Ok(())
    }

    #[test]
    fn menu_remote_jumps_from_the_root_menu() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let asset = project.add_asset(std::path::Path::new("movie.mp4"))?;
        let first = project.add_timeline(asset, None)?;
        let second = project.add_timeline(asset, None)?;
        let third = project.add_timeline(asset, None)?;
        let menu = project.add_menu(Some("Main".to_string()))?;
        project
            .timeline_mut(first)
            .ok_or("missing timeline")?
            .menu_remote = Link::Menu {
            id: menu,
            button: None,
        };
        project
            .timeline_mut(second)
            .ok_or("missing timeline")?
            .menu_remote = Link::Timeline {
            id: first,
            chapter: 0,
        };
        project
            .timeline_mut(third)
            .ok_or("missing timeline")?
            .menu_remote = Link::NotSet;

        let nav = compile(&project)?;
        let remote = |index: usize| nav.titles.get(index).map(|title| title.menu_remote.clone());
        assert_eq!(remote(0), Some(vec![cmd::jump_ss_vmgm_pgcn(1)]));
        let hidden = find_hidden(&nav, |kind| {
            matches!(kind, HiddenKind::MenuRemote { title: 2 })
        })?;
        assert_eq!(remote(1), Some(vec![cmd::jump_ss_vmgm_pgcn(hidden)]));
        let pre = nav
            .hidden
            .iter()
            .find(|pgc| pgc.pgcn == hidden)
            .map(|pgc| pgc.pre.clone());
        assert_eq!(pre, Some(vec![cmd::jump_tt(1)]));
        // No menu remote: the MENU key does nothing, so there is no root menu.
        assert_eq!(remote(2), Some(Vec::new()));

        // A new timeline's default, "return to last menu": the hidden PGC that goes back to the menu last shown;
        // on a disc without menus the key does nothing.
        project
            .timeline_mut(third)
            .ok_or("missing timeline")?
            .menu_remote = Link::LastMenu;
        let nav = compile(&project)?;
        let last_menu = find_hidden(&nav, |kind| matches!(kind, HiddenKind::LastMenu))?;
        assert_eq!(
            nav.titles.get(2).map(|title| title.menu_remote.clone()),
            Some(vec![cmd::jump_ss_vmgm_pgcn(last_menu)])
        );
        let mut plain = Project::default();
        let asset = plain.add_asset(std::path::Path::new("movie.mp4"))?;
        let only = plain.add_timeline(asset, None)?;
        assert_eq!(
            plain
                .timeline(only)
                .map(|timeline| timeline.menu_remote.clone()),
            Some(Link::LastMenu)
        );
        let nav = compile(&plain)?;
        assert_eq!(
            nav.titles.first().map(|title| title.menu_remote.clone()),
            Some(Vec::new())
        );
        Ok(())
    }

    #[test]
    fn an_override_replaces_the_next_titles_end_action() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let asset = project.add_asset(std::path::Path::new("movie.mp4"))?;
        let warning = project.add_timeline(asset, None)?;
        let feature = project.add_timeline(asset, None)?;
        let main = project.add_menu(Some("Main".to_string()))?;
        let extras = project.add_menu(Some("Extras".to_string()))?;
        {
            let first = project.timeline_mut(warning).ok_or("missing timeline")?;
            first.end_action = Link::Timeline {
                id: feature,
                chapter: 0,
            };
            first.override_link = Some(Link::Menu {
                id: extras,
                button: None,
            });
        }
        project
            .timeline_mut(feature)
            .ok_or("missing timeline")?
            .end_action = Link::Menu {
            id: main,
            button: None,
        };

        let nav = compile(&project)?;
        let target = find_hidden(&nav, |kind| {
            matches!(kind, HiddenKind::Override { number: 1 })
        })?;
        let dispatch = find_hidden(&nav, |kind| matches!(kind, HiddenKind::OverrideDispatch))?;
        let pre_of = |pgcn: u16| {
            nav.hidden
                .iter()
                .find(|hidden| hidden.pgcn == pgcn)
                .map(|hidden| hidden.pre.clone())
                .unwrap_or_default()
        };
        // The override PGC clears GPRM7 and goes to the Extras menu (VMGM PGCN 2).
        assert_eq!(
            pre_of(target),
            vec![cmd::set_gprm(super::GPRM_OVERRIDE, 0), cmd::link_pgcn(2)]
        );
        assert_eq!(
            pre_of(dispatch).first().copied(),
            Some(cmd::if_eq_link_pgcn(super::GPRM_OVERRIDE, 1, target))
        );
        let post = |id| {
            nav.titles
                .iter()
                .find(|title| title.timeline == id)
                .map(|title| title.post.clone())
                .unwrap_or_default()
        };
        let check = [
            cmd::set_gprm(super::GPRM_SCRATCH_ZERO, 0),
            cmd::if_ne_regs_call_ss_vmgm_pgcn(
                super::GPRM_OVERRIDE,
                super::GPRM_SCRATCH_ZERO,
                dispatch,
            ),
        ];
        // The warning sets override 1 and then plays the feature, by way of the VMGM.
        let play_feature = find_hidden(&nav, |kind| {
            matches!(
                kind,
                HiddenKind::ChapterEntry {
                    title: 2,
                    chapter: 1
                }
            )
        })?;
        assert_eq!(
            post(warning),
            [
                check.to_vec(),
                vec![
                    cmd::set_gprm(super::GPRM_OVERRIDE, 1),
                    cmd::set_gprm(super::GPRM_KEEP, 1),
                    cmd::call_ss_vmgm_pgcn(play_feature, 0)
                ]
            ]
            .concat()
        );
        // The feature checks for a pending override before its own end action (the Main menu).
        assert_eq!(
            post(feature),
            [check.to_vec(), vec![cmd::call_ss_vmgm_pgcn(1, 0)]].concat()
        );
        // A title started without one forgets it (M6.841: menus keep it, for a title a viewer resumes).
        let forget = [
            cmd::if_eq_goto(super::GPRM_KEEP, 1, 3),
            cmd::set_gprm(super::GPRM_OVERRIDE, 0),
            cmd::set_gprm(super::GPRM_KEEP, 0),
        ];
        assert!(
            nav.titles
                .iter()
                .all(|title| title.pre.starts_with(&forget))
        );
        Ok(())
    }

    #[test]
    fn an_override_needs_an_end_action_that_plays_a_title() -> Result<(), Box<dyn std::error::Error>>
    {
        let mut project = Project::default();
        let asset = project.add_asset(std::path::Path::new("movie.mp4"))?;
        let only = project.add_timeline(asset, None)?;
        let menu = project.add_menu(None)?;
        {
            let timeline = project.timeline_mut(only).ok_or("missing timeline")?;
            timeline.end_action = Link::Menu {
                id: menu,
                button: None,
            };
            timeline.override_link = Some(Link::Stop);
        }
        let nav = compile(&project)?;
        assert!(
            nav.hidden
                .iter()
                .all(|hidden| !matches!(hidden.kind, HiddenKind::Override { .. }))
        );
        assert!(
            nav.titles
                .iter()
                .all(|title| !title.pre.contains(&cmd::set_gprm(super::GPRM_OVERRIDE, 0)))
        );
        Ok(())
    }

    #[test]
    fn prohibited_operations_become_the_pgc_masks() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let asset = project.add_asset(std::path::Path::new("movie.mp4"))?;
        let warning = project.add_timeline(asset, None)?;
        let feature = project.add_timeline(asset, None)?;
        let menu = project.add_menu(None)?;
        project
            .timeline_mut(warning)
            .ok_or("missing timeline")?
            .prohibited_ops = vec![
            disccraft_project::UserOp::FastForward,
            disccraft_project::UserOp::NextChapter,
            disccraft_project::UserOp::RootMenu,
        ];
        project.menu_mut(menu).ok_or("missing menu")?.prohibited_ops =
            vec![disccraft_project::UserOp::TitleMenu];

        let nav = compile(&project)?;
        let mask = |id| {
            nav.titles
                .iter()
                .find(|title| title.timeline == id)
                .map(|title| title.prohibited_ops)
        };
        assert_eq!(mask(warning), Some((1 << 7) | (1 << 8) | (1 << 11)));
        assert_eq!(mask(feature), Some(0));
        assert_eq!(
            nav.menus.first().map(|menu| menu.prohibited_ops),
            Some(1 << 10)
        );

        // The disc's operations add to every title, menu and first play.
        project.settings.prohibited_ops = vec![disccraft_project::UserOp::Rewind];
        let nav = compile(&project)?;
        assert_eq!(nav.first_play_prohibited_ops, 1 << 9);
        assert_eq!(
            nav.titles
                .iter()
                .find(|title| title.timeline == feature)
                .map(|title| title.prohibited_ops),
            Some(1 << 9)
        );
        assert_eq!(
            nav.menus.first().map(|menu| menu.prohibited_ops),
            Some((1 << 10) | (1 << 9))
        );
        Ok(())
    }

    #[test]
    fn a_parental_level_is_asked_at_the_first_play_and_at_each_title()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let asset = project.add_asset(std::path::Path::new("movie.mp4"))?;
        let _ = project.add_timeline(asset, None)?;
        let plain = compile(&project)?;
        project.settings.parental_level = 5;
        let nav = compile(&project)?;
        // if (SPRM13 >= 5) Goto 4; SetTmpPML 5, 4; Exit; then what there was.
        let guard = vec![
            [0x00, 0xC1, 0x00, 0x8D, 0x00, 0x05, 0x00, 0x04],
            [0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x05, 0x04],
            cmd::exit(),
        ];
        assert_eq!(nav.first_play, [guard.clone(), plain.first_play].concat());
        let title = nav.titles.first().ok_or("no title")?;
        let plain_title = plain.titles.first().ok_or("no title")?;
        assert_eq!(title.pre, [guard, plain_title.pre.clone()].concat());
        assert_eq!(title.post, plain_title.post);
        // A Goto of the guarded commands still names the same command.
        let moved =
            super::parental_guard(1, vec![cmd::if_eq_goto(2, 0, 2), cmd::exit()], Vec::new())?;
        assert_eq!(moved.get(3), Some(&cmd::if_eq_goto(2, 0, 5)));
        // With nothing behind it, the guard goes to a NOP.
        assert_eq!(
            super::parental_guard(1, Vec::new(), Vec::new())?.get(3),
            Some(&[0; 8])
        );
        Ok(())
    }

    /// M6.363: a title asks its own parental level (the disc's when it has none; 0 asks none), and a timeline
    /// names what plays in its place when the player's level is not raised.
    #[test]
    fn a_title_asks_its_own_parental_level() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let asset = project.add_asset(std::path::Path::new("movie.mp4"))?;
        let first = project.add_timeline(asset, None)?;
        let second = project.add_timeline(asset, None)?;
        let plain = compile(&project)?;
        let guard = |level: u8, refused: Vec<super::Cmd>| {
            let lines = u8::try_from(refused.len() + 3).unwrap_or(0);
            [
                vec![
                    [0x00, 0xC1, 0x00, 0x8D, 0x00, level, 0x00, lines + 1],
                    [0x00, 0x03, 0x00, 0x00, 0x00, 0x00, level, lines + 1],
                ],
                refused,
                vec![cmd::exit()],
            ]
            .concat()
        };
        // The first title asks 3 and plays the second in its place (by way of the VMGM, M6.842); the disc asks nothing.
        if let Some(timeline) = project.timeline_mut(first) {
            timeline.parental_level = Some(3);
            timeline.parental_alternative = Link::Timeline {
                id: second,
                chapter: 0,
            };
        }
        let nav = compile(&project)?;
        assert_eq!(nav.first_play, plain.first_play);
        let pre = |nav: &super::CompiledNav, index: usize| {
            nav.titles
                .get(index)
                .map(|title| title.pre.clone())
                .unwrap_or_default()
        };
        assert_eq!(
            pre(&nav, 0),
            [guard(3, vec![cmd::call_ss_vmgm_pgcn(1, 0)]), pre(&plain, 0)].concat()
        );
        assert_eq!(pre(&nav, 1), pre(&plain, 1));
        // The disc asks 6: the second title (none of its own) asks 6, the first still 3; 0 asks none.
        project.settings.parental_level = 6;
        let nav = compile(&project)?;
        assert_eq!(
            pre(&nav, 1),
            [guard(6, Vec::new()), pre(&plain, 1)].concat()
        );
        assert_eq!(
            pre(&nav, 0),
            [guard(3, vec![cmd::call_ss_vmgm_pgcn(1, 0)]), pre(&plain, 0)].concat()
        );
        if let Some(timeline) = project.timeline_mut(second) {
            timeline.parental_level = Some(0);
        }
        assert_eq!(pre(&compile(&project)?, 1), pre(&plain, 1));
        Ok(())
    }

    #[test]
    fn the_disc_selects_its_streams_before_first_play() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let asset = project.add_asset(std::path::Path::new("movie.mp4"))?;
        let _ = project.add_timeline(asset, None)?;
        project.settings.audio_default = Some(2);
        project.settings.subtitle_default = disccraft_project::SubtitleDefault::Stream(1);
        let nav = compile(&project)?;
        assert_eq!(
            nav.first_play,
            vec![cmd::set_stn(Some(1), Some((true, 0))), cmd::jump_tt(1)]
        );
        project.settings.audio_default = None;
        project.settings.subtitle_default = disccraft_project::SubtitleDefault::Off;
        let nav = compile(&project)?;
        assert_eq!(
            nav.first_play.first(),
            Some(&cmd::set_stn(None, Some((false, 0))))
        );
        project.settings.subtitle_default = disccraft_project::SubtitleDefault::NoChange;
        let nav = compile(&project)?;
        assert_eq!(nav.first_play, vec![cmd::jump_tt(1)]);
        Ok(())
    }

    /// A button that selects an audio track and turns subtitles off goes through a hidden PGC: `SetSTN`, then
    /// the jump. With an override as well, the override's register is set first.
    #[test]
    fn a_button_selects_its_streams_before_it_jumps() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let asset = project.add_asset(std::path::Path::new("movie.mp4"))?;
        let timeline = project.add_timeline(asset, None)?;
        let menu = project.add_menu(None)?;
        project.add_button(
            menu,
            "Commentary".to_string(),
            None,
            Link::Timeline {
                id: timeline,
                chapter: 0,
            },
        )?;
        {
            let button = project
                .menu_mut(menu)
                .and_then(|menu| menu.buttons.first_mut())
                .ok_or("button")?;
            button.audio = Some(2);
            button.subtitle = disccraft_project::SubtitleDefault::Off;
        }
        let nav = compile(&project)?;
        let hidden = nav
            .hidden
            .iter()
            .find(|pgc| matches!(pgc.kind, HiddenKind::ButtonStreams { menu: 1, button: 1 }))
            .ok_or("missing stream PGC")?;
        assert_eq!(
            hidden.pre,
            vec![cmd::set_stn(Some(1), Some((false, 0))), cmd::jump_tt(1)]
        );
        assert_eq!(
            nav.menus.first().and_then(|m| m.buttons.first()).copied(),
            Some(cmd::link_pgcn(hidden.pgcn))
        );

        // With an override too, the override register comes first and the PGC is the override kind.
        project
            .menu_mut(menu)
            .and_then(|menu| menu.buttons.first_mut())
            .ok_or("button")?
            .override_link = Some(Link::Stop);
        let nav = compile(&project)?;
        let hidden = nav
            .hidden
            .iter()
            .find(|pgc| matches!(pgc.kind, HiddenKind::ButtonOverride { menu: 1, button: 1 }))
            .ok_or("missing override PGC")?;
        assert_eq!(
            hidden.pre.get(2),
            Some(&cmd::set_stn(Some(1), Some((false, 0))))
        );
        Ok(())
    }

    #[test]
    fn the_disc_override_is_set_before_the_first_play() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let asset = project.add_asset(std::path::Path::new("movie.mp4"))?;
        let feature = project.add_timeline(asset, None)?;
        let main = project.add_menu(Some("Main".to_string()))?;
        project.settings.first_play = Link::Timeline {
            id: feature,
            chapter: 0,
        };
        project.settings.first_play_override = Some(Link::Menu {
            id: main,
            button: None,
        });
        project
            .timeline_mut(feature)
            .ok_or("missing timeline")?
            .end_action = Link::Stop;

        let nav = compile(&project)?;
        assert_eq!(
            nav.first_play,
            vec![
                cmd::set_gprm(super::GPRM_OVERRIDE, 1),
                cmd::set_gprm(super::GPRM_KEEP, 1),
                cmd::jump_tt(1)
            ]
        );
        let dispatch = find_hidden(&nav, |kind| matches!(kind, HiddenKind::OverrideDispatch))?;
        assert!(nav.titles.first().is_some_and(|title| {
            title.post.contains(&cmd::if_ne_regs_call_ss_vmgm_pgcn(
                super::GPRM_OVERRIDE,
                super::GPRM_SCRATCH_ZERO,
                dispatch,
            ))
        }));
        Ok(())
    }

    #[test]
    fn a_menu_override_is_set_before_its_end_action() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let asset = project.add_asset(std::path::Path::new("movie.mp4"))?;
        let feature = project.add_timeline(asset, None)?;
        let main = project.add_menu(Some("Main".to_string()))?;
        let extras = project.add_menu(Some("Extras".to_string()))?;
        {
            let menu = project.menu_mut(main).ok_or("missing menu")?;
            menu.duration_seconds = Some(10);
            menu.end_action = Link::Timeline {
                id: feature,
                chapter: 0,
            };
            menu.override_link = Some(Link::Menu {
                id: extras,
                button: None,
            });
        }
        project
            .timeline_mut(feature)
            .ok_or("missing timeline")?
            .end_action = Link::Menu {
            id: main,
            button: None,
        };

        let nav = compile(&project)?;
        // The menu's post sets the pending override, then plays the feature.
        assert_eq!(
            nav.menus.first().map(|menu| menu.post.clone()),
            Some(vec![
                cmd::set_gprm(super::GPRM_OVERRIDE, 1),
                cmd::set_gprm(super::GPRM_KEEP, 1),
                cmd::jump_tt(1)
            ])
        );
        // The feature checks the pending override before its own end action.
        let dispatch = find_hidden(&nav, |kind| matches!(kind, HiddenKind::OverrideDispatch))?;
        assert!(nav.titles.first().is_some_and(|title| {
            title.post.contains(&cmd::if_ne_regs_call_ss_vmgm_pgcn(
                super::GPRM_OVERRIDE,
                super::GPRM_SCRATCH_ZERO,
                dispatch,
            ))
        }));
        Ok(())
    }

    #[test]
    fn a_button_override_goes_through_a_hidden_pgc() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let asset = project.add_asset(std::path::Path::new("movie.mp4"))?;
        let feature = project.add_timeline(asset, None)?;
        let main = project.add_menu(Some("Main".to_string()))?;
        let extras = project.add_menu(Some("Extras".to_string()))?;
        project.add_button(
            main,
            "Play".to_string(),
            None,
            Link::Timeline {
                id: feature,
                chapter: 0,
            },
        )?;
        project
            .menu_mut(main)
            .and_then(|menu| menu.buttons.first_mut())
            .ok_or("missing button")?
            .override_link = Some(Link::Menu {
            id: extras,
            button: None,
        });
        project
            .timeline_mut(feature)
            .ok_or("missing timeline")?
            .end_action = Link::Menu {
            id: main,
            button: None,
        };

        let nav = compile(&project)?;
        let hidden = find_hidden(&nav, |kind| {
            matches!(kind, HiddenKind::ButtonOverride { menu: 1, button: 1 })
        })?;
        assert_eq!(
            nav.menus
                .first()
                .and_then(|menu| menu.buttons.first().copied()),
            Some(cmd::link_pgcn(hidden))
        );
        let pre = nav
            .hidden
            .iter()
            .find(|pgc| pgc.pgcn == hidden)
            .map(|pgc| pgc.pre.clone())
            .unwrap_or_default();
        assert_eq!(
            pre,
            vec![
                cmd::set_gprm(super::GPRM_OVERRIDE, 1),
                cmd::set_gprm(super::GPRM_KEEP, 1),
                cmd::jump_tt(1)
            ]
        );
        // The feature checks the pending override before its own end action.
        let dispatch = find_hidden(&nav, |kind| matches!(kind, HiddenKind::OverrideDispatch))?;
        assert!(nav.titles.first().is_some_and(|title| {
            title.post.contains(&cmd::if_ne_regs_call_ss_vmgm_pgcn(
                super::GPRM_OVERRIDE,
                super::GPRM_SCRATCH_ZERO,
                dispatch,
            ))
        }));
        Ok(())
    }

    /// M6.842: a title goes on to another title set through a hidden PGC of the VMGM, which jumps, and to a title of
    /// its own set by that title's number there.
    #[test]
    fn a_title_leaves_its_title_set_through_the_vmgm() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let asset = project.add_asset(std::path::Path::new("movie.mp4"))?;
        let (first, second) = (
            project.add_timeline(asset, None)?,
            project.add_timeline(asset, None)?,
        );
        let at = disccraft_project::Tick(254_016_000_000 * 10);
        let _ = project.add_chapter(second, at, None)?;
        let show = project.add_slideshow(None)?;
        let lists = [
            project.add_chapter_playlist(second, None)?,
            project.add_chapter_playlist(second, None)?,
        ];
        for list in lists {
            let _ = project.add_chapter_playlist_entry(list, 1, None)?;
        }
        let end = |project: &mut Project, id, link| {
            if let Some(timeline) = project.timeline_mut(id) {
                timeline.end_action = link;
            }
        };
        let again = Link::Timeline {
            id: second,
            chapter: 1,
        };
        // The titles are 1 and 2 the timelines, 3 the slideshow, 4 and 5 the chapter playlists (2 and 3 of the second
        // timeline's title set).
        for (link, from_first, from_second) in [
            (
                Link::Timeline {
                    id: first,
                    chapter: 0,
                },
                vec![cmd::jump_vts_tt(1)],
                vec![cmd::call_ss_vmgm_pgcn(1, 0)],
            ),
            (
                again,
                vec![cmd::call_ss_vmgm_pgcn(1, 0)],
                vec![cmd::set_gprm(super::GPRM_REQUESTED, 2), cmd::jump_vts_tt(1)],
            ),
            (
                Link::Slideshow { id: show },
                vec![cmd::call_ss_vmgm_pgcn(1, 0)],
                vec![cmd::call_ss_vmgm_pgcn(1, 0)],
            ),
            (
                Link::ChapterPlaylist { id: lists[1] },
                vec![cmd::call_ss_vmgm_pgcn(1, 0)],
                vec![cmd::jump_vts_tt(3)],
            ),
        ] {
            end(&mut project, first, link.clone());
            end(&mut project, second, link);
            let nav = compile(&project)?;
            let posts: Vec<_> = nav.titles.iter().map(|title| title.post.clone()).collect();
            assert_eq!(posts, [from_first, from_second]);
            let jumps = |commands: &[super::Cmd]| commands.iter().any(|one| one[..2] == [0x30, 2]);
            assert!(
                nav.titles
                    .iter()
                    .all(|one| !jumps(&one.post) && !jumps(&one.pre))
            );
            assert!(nav.hidden.iter().all(|one| jumps(&one.pre)));
        }
        Ok(())
    }

    /// M6.841: every link to a menu's button asks for the button, from wherever it is followed, and a button without a
    /// link leaves its menu on itself.
    #[test]
    fn links_from_everywhere_ask_for_their_menus_button() -> Result<(), Box<dyn std::error::Error>>
    {
        let mut project = Project::default();
        let asset = project.add_asset(std::path::Path::new("movie.mp4"))?;
        let feature = project.add_timeline(asset, None)?;
        let menu = project.add_menu(None)?;
        for name in ["Play", "Language"] {
            project.add_button(menu, name.to_string(), None, Link::NotSet)?;
        }
        let second = Link::Menu {
            id: menu,
            button: Some(1),
        };
        let list = project.add_playlist(None)?;
        let item = disccraft_project::PlaylistItem::Timeline(feature);
        let _ = project.add_playlist_entry(list, item, None)?;
        if let Some(list) = project.playlists.get_mut(&list) {
            list.end_action = second.clone();
        }
        project
            .timeline_mut(feature)
            .ok_or("missing timeline")?
            .menu_remote = second.clone();
        project.settings.first_play = second;
        let button = project
            .menu_mut(menu)
            .and_then(|menu| menu.buttons.get_mut(1))
            .ok_or("missing button")?;
        button.audio = Some(2);

        let nav = compile(&project)?;
        let ask = cmd::set_gprm(super::GPRM_SELECT, cmd::highlight_value(2));
        let from_elsewhere = vec![ask, cmd::jump_ss_vmgm_pgcn(1)];
        assert_eq!(nav.first_play, from_elsewhere);
        assert_eq!(
            nav.titles.first().map(|title| title.menu_remote.clone()),
            Some(from_elsewhere)
        );
        let _ = project.add_button(menu, "List".to_string(), None, Link::Playlist { id: list })?;
        let nav = compile(&project)?;
        let end = find_hidden(&nav, |kind| matches!(kind, HiddenKind::PlaylistEnd { .. }))?;
        assert!(hidden_pre(&nav, end)?.ends_with(&[ask, cmd::link_pgcn(1)]));
        let buttons = nav.menus.first().map(|menu| menu.buttons.clone());
        let buttons = buttons.ok_or("missing menu")?;
        assert_eq!(buttons.first(), Some(&cmd::link_pgn(1, 1)));
        // One that selects a stream goes back to its menu, on itself.
        let streams = find_hidden(&nav, |kind| {
            matches!(kind, HiddenKind::ButtonStreams { .. })
        })?;
        assert_eq!(buttons.get(1), Some(&cmd::link_pgcn(streams)));
        assert!(hidden_pre(&nav, streams)?.ends_with(&[ask, cmd::link_pgcn(1)]));
        Ok(())
    }

    fn find_hidden(
        nav: &super::CompiledNav,
        predicate: impl Fn(&HiddenKind) -> bool,
    ) -> Result<u16, Box<dyn std::error::Error>> {
        for hidden in &nav.hidden {
            if predicate(&hidden.kind) {
                return Ok(hidden.pgcn);
            }
        }

        Err("missing hidden PGC".into())
    }

    fn hidden_pre(
        nav: &super::CompiledNav,
        pgcn: u16,
    ) -> Result<Vec<cmd::Cmd>, Box<dyn std::error::Error>> {
        for hidden in &nav.hidden {
            if hidden.pgcn == pgcn {
                return Ok(hidden.pre.clone());
            }
        }

        Err("missing hidden PGC".into())
    }
}
