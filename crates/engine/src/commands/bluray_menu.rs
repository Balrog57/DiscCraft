//! A Blu-ray's menu as a DVD menu (M6.430): the menu a Blu-ray shows, made a motion menu of the project with a button
//! for each of its buttons that plays something, linked to the timelines of what they play.
//!
//! The disc's own navigation is followed in the HDMV interpreter ([`disccraft_vm::BdVm`]): from its first playback,
//! past what it plays first (warnings, logos), to the first menu it shows. Each button of that menu's page is then
//! pressed in a copy of that state, and where the disc goes is the button's target: a playlist at a mark becomes a
//! link to the chapter of a timeline of that playlist (one the project has, or one imported for it, as
//! `timeline.importBluray` makes them), and what the disc plays after it until a menu is back (the film after a
//! transition or a logo, the next episode) follows it by the timelines' end actions (M6.1024); a button that only
//! changes the menu (a subtitle or commentary switch, another page, another menu) has nothing to link on a DVD and is
//! left out. The buttons keep their places, scaled from the menu's picture
//! (1920 x 1080) to the DVD frame, and their highlights are the shapes of their selected pictures (the IG objects'
//! opaque pixels). The background is the first 30 seconds (a DVD motion menu's loop at most) of the menu playlist's
//! video, with its sound, played as often as the disc plays it; of a still menu it is the picture that stays
//! (M6.1025); over it, as one picture, what the disc draws of the buttons themselves (their normal pictures, M6.1025).
//! The menu is a draft: a DVD menu of the same buttons, to be arranged further by hand or with
//! an AI agent (MCP).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::bluray::{
    Disc, Layout, answer_subtitles, audio_track, clip_file, disc_title, file_stem, frames_of,
    has_subtitles, import_playlist, job_file, layout, mark_frame, open_disc, outline_of,
    subtitle_track,
};
use super::{always_enabled, object};
use crate::params::{opt_bool, req_str};
use crate::{CommandResult, CommandSpec, Session};
use disccraft_bdmv::outline::{Outline, OutlineStill};
use disccraft_pgs::ig::{IgButton, IgObject};
use disccraft_project::{
    AssetId, GraphicKind, Link, Menu, MenuBackground, MenuGraphic, MenuId, MenuLoops, Rect,
    Subpicture, SubtitleDefault, TimelineId,
};
use disccraft_vm::{BdDisc, BdLocation, BdMenu, BdState, BdVm, Key};
use serde_json::Value;

/// The most playlists a disc plays (warnings, logos) before its first menu is looked for.
const MAX_BEFORE_MENU: usize = 32;
/// The most playlists one press of a button plays one after another that become timelines.
const MAX_PLAYS: usize = 64;
/// The longest way to another menu (a button's transition) that is not a film to bring in: 3 seconds at 45 kHz.
const MAX_TRANSITION: u64 = 135_000;
/// The longest play item of a still menu: 2 seconds at 45 kHz. One that ends in a still but is longer plays first.
const MAX_STILL: u32 = 90_000;
/// How many plays of a menu are followed before it counts as one that plays for ever.
const MAX_LOOPS: u16 = 200;
/// A DVD motion menu's longest loop, seconds.
const MOTION_SECONDS: u32 = 30;
/// The most lines of a standard-definition picture, which is 4:3 or 16:9.
const SD_LINES: u16 = 576;
/// The largest picture a Blu-ray menu is drawn on.
const MAX_PICTURE: (usize, usize) = (3840, 2160);
/// The alpha from which a highlight picture's pixel counts as part of its shape.
const OPAQUE: u8 = 128;
/// The opacity of a selected button's highlight, per cent.
const HIGHLIGHT_OPACITY: u8 = 50;
/// The opacity of an activated button's highlight, per cent.
const ACTIVATED_OPACITY: u8 = 70;

pub(crate) const COMMANDS: &[CommandSpec] = &[CommandSpec {
    id: "menu.importBluray",
    label: "Import Blu-ray Menu",
    menu: &["File", "Import"],
    shortcut: None,
    params: r#"{"path": string, "subtitlesLater"?: bool (true: the subtitles, the DTS sound and the Dolby Digital of Dolby TrueHD sound are not taken out but returned as subtitleJobs)} → {"menu", "buttons", "timelines": [id], "leftOut": [string], "assets": [id], "subtitleTracks", "subtitlesLeftOut": [string], "subtitleJobs": [job]}"#,
    enabled: always_enabled,
    run: run_import_menu,
    journal: true,
}];

/// The DVD subpicture of a button's highlight picture `object` scaled to `width` x `height`: a pixel is the
/// highlight (colour 1) where any opaque pixel of the picture falls in it, so thin strokes stay.
fn highlight(
    object: &IgObject,
    alpha: &[u8; 256],
    (width, height): (u16, u16),
) -> Option<Subpicture> {
    let (source_width, source_height) = (usize::from(object.width), usize::from(object.height));
    let (width, height) = (usize::from(width), usize::from(height));
    if source_width == 0 || source_height == 0 || width == 0 || height == 0 {
        return None;
    }
    let opaque = |x: usize, y: usize| {
        object
            .pixels
            .get(y * source_width + x)
            .is_some_and(|index| alpha[usize::from(*index)] >= OPAQUE)
    };
    let mut values = Vec::with_capacity(width * height);
    for y in 0..height {
        let (top, bottom) = (
            y * source_height / height,
            ((y + 1) * source_height).div_ceil(height),
        );
        for x in 0..width {
            let (left, right) = (
                x * source_width / width,
                ((x + 1) * source_width).div_ceil(width),
            );
            let any = (top..bottom.min(source_height))
                .any(|sy| (left..right.min(source_width)).any(|sx| opaque(sx, sy)));
            values.push(u8::from(any));
        }
    }
    Subpicture::from_values(
        u16::try_from(width).ok()?,
        u16::try_from(height).ok()?,
        &values,
    )
}

/// `value` of a picture `from` wide (or high) on a frame `to` wide.
fn scaled(value: u16, from: u16, to: u16) -> u16 {
    let scaled =
        (u32::from(value) * u32::from(to) + u32::from(from.max(1)) / 2) / u32::from(from.max(1));
    u16::try_from(scaled).unwrap_or(u16::MAX)
}

/// The chapter of `timeline` where `frame` is: the last that starts at or before it.
fn chapter_at(session: &Session, timeline: TimelineId, frame: u32) -> u32 {
    let tick = session
        .project
        .settings
        .frame_rate()
        .tick_of(i64::from(frame));
    session
        .project
        .timeline(timeline)
        .and_then(|found| {
            found
                .chapters
                .iter()
                .rposition(|chapter| chapter.time <= tick)
        })
        .and_then(|index| u32::try_from(index).ok())
        .unwrap_or(0)
}

/// A target playlist laid out as its timeline.
struct Target {
    timeline: TimelineId,
    outline: Outline,
    layout: Layout,
}

impl Target {
    /// The link to this timeline's chapter at the playlist's mark `mark`.
    fn link(&self, session: &Session, mark: u32) -> Link {
        let rate = session.project.settings.frame_rate();
        let frame = usize::try_from(mark)
            .ok()
            .and_then(|mark| self.outline.marks.get(mark))
            .and_then(|mark| mark_frame(rate, &self.outline, &self.layout, mark))
            .unwrap_or(0);
        Link::Timeline {
            id: self.timeline,
            chapter: chapter_at(session, self.timeline, frame),
        }
    }
}

/// What a button of the disc's menu does when it is pressed.
struct Pressed<'a> {
    button: &'a IgButton,
    /// The playlists it plays, each from a mark, one after another until a menu is back or the disc stops. None: a
    /// button that only changes a setting, the page or the menu.
    plays: Vec<(u32, u32)>,
    /// The audio stream it chooses (M6.1026), as a player counts them: from 1.
    audio: Option<u16>,
    /// The subtitle stream it chooses, and whether subtitles are shown.
    subtitle: Option<(bool, u16)>,
}

impl Pressed<'_> {
    /// M6.1026: the audio track the button chooses, as its title's timeline counts the tracks brought in from the
    /// disc. The choice was dropped, so a film's Japanese and English buttons both played the first sound.
    fn audio_track(&self, titles: &[&Outline]) -> Option<u8> {
        let stream = self.audio?;
        titles.iter().find_map(|title| audio_track(title, stream))
    }

    /// The subtitles the button chooses, as [`Self::audio_track`].
    fn subtitle_track(&self, titles: &[&Outline]) -> SubtitleDefault {
        match self.subtitle {
            Some((true, stream)) => titles
                .iter()
                .find_map(|title| subtitle_track(title, stream))
                .map_or(SubtitleDefault::NoChange, SubtitleDefault::Stream),
            Some((false, _)) if titles.iter().any(|title| has_subtitles(title)) => {
                SubtitleDefault::Off
            }
            _ => SubtitleDefault::NoChange,
        }
    }
}

/// What plays from where `vm` is, without a key pressed, until a menu is up: the playlists, each with the mark it
/// starts at. M6.1024: of a button to another menu, that menu's playlist was taken for a film (and so was the
/// transition before it); and what follows the first playlist was left out (after a button's transition came the menu
/// and not the film).
fn played(disc: &Disc, mut vm: BdVm<'_>, menu_playlist: u32) -> Vec<(u32, u32)> {
    let mut plays: Vec<(u32, u32)> = Vec::new();
    while let BdLocation::Playing { playlist, mark } = vm.state().location {
        if playlist == menu_playlist {
            break;
        }
        if vm.menu().is_some() {
            // Another menu: what plays before it is the way there when it is short.
            let length: u64 = plays
                .iter()
                .filter_map(|(playlist, _)| outline_of(disc, *playlist).ok())
                .map(|outline| outline.length())
                .sum();
            if length <= MAX_TRANSITION {
                plays.clear();
            }
            break;
        }
        let again = plays.iter().any(|(played, _)| *played == playlist);
        plays.push((playlist, mark));
        // Round and round: the last goes on to one that played already.
        if again || plays.len() >= MAX_PLAYS {
            break;
        }
        if vm.finish().is_err() {
            break;
        }
    }
    plays
}

/// A menu that no key is pressed at (M6.1025).
struct LeftAlone {
    /// How often it plays.
    times: u16,
    /// The mark it plays from after the first time (its loop point), when it plays more than once.
    again_from: Option<u32>,
    /// What the disc plays then, as [`Pressed::plays`]. None: it stays in the menu, or goes to another one.
    plays: Vec<(u32, u32)>,
}

/// What the disc does at the menu `shown` when no key is pressed: a menu that plays again and again was found by
/// nothing but its length, and one with a time out (a trailer after the third loop) stayed for ever.
fn left_alone(disc: &Disc, navigation: &BdDisc, shown: &BdState, menu_playlist: u32) -> LeftAlone {
    let mut vm = BdVm::restore(navigation, shown.clone());
    let mut again_from = None;
    for times in 1..=MAX_LOOPS {
        let plays = match vm.finish() {
            Ok(()) => match vm.state().location {
                BdLocation::Playing { playlist, mark } if playlist == menu_playlist => {
                    again_from = again_from.or(Some(mark));
                    continue;
                }
                _ => played(disc, vm, menu_playlist),
            },
            Err(_) => Vec::new(),
        };
        return LeftAlone {
            times,
            again_from,
            plays,
        };
    }
    LeftAlone {
        times: 0,
        again_from,
        plays: Vec::new(),
    }
}

/// The normal pictures of `buttons`, each at its place, as one transparent RGBA picture of the menu's size; `None` when
/// nothing of them is seen (the lettering is in the menu's video). M6.1025: a menu whose lettering is in them, as a
/// Blu-ray with several pages in one menu has it, had none.
fn drawn_buttons<'a>(
    menu: &BdMenu,
    colors: &[[u8; 4]; 256],
    buttons: impl Iterator<Item = &'a IgButton>,
) -> Option<Vec<u8>> {
    let (width, height) = (usize::from(menu.size.0), usize::from(menu.size.1));
    if width > MAX_PICTURE.0 || height > MAX_PICTURE.1 {
        return None;
    }
    let mut canvas = vec![0u8; width.checked_mul(height)?.checked_mul(4)?];
    let mut seen = false;
    for button in buttons {
        let Some(object) = menu
            .objects
            .iter()
            .find(|object| object.id == button.normal_object)
        else {
            continue;
        };
        let across = usize::from(object.width).max(1);
        for (y, row) in object.pixels.chunks(across).enumerate() {
            for (x, index) in row.iter().enumerate() {
                let color = colors[usize::from(*index)];
                let (x, y) = (usize::from(button.x) + x, usize::from(button.y) + y);
                if color[3] == 0 || x >= width {
                    continue;
                }
                let at = (y * width + x) * 4;
                if let Some(pixel) = canvas.get_mut(at..at + 4) {
                    pixel.copy_from_slice(&color);
                    seen = true;
                }
            }
        }
    }
    seen.then_some(canvas)
}

/// The picture of the still menu that the clip `file` is, its last frame, as a PNG in the menus' folder.
fn still_picture(session: &Session, file: &Path, name: &str) -> Result<PathBuf, String> {
    let probe = disccraft_transcode::probe_video(file).map_err(|error| error.to_string())?;
    let reader = disccraft_transcode::FrameReader::open(file).map_err(|error| error.to_string())?;
    let (width, height, rgb) = reader
        .pictures(&[reader.duration_seconds()], (probe.width, probe.height))
        .pop()
        .ok_or_else(|| "no picture".to_string())?
        .map_err(|error| error.to_string())?;
    write_picture(session, name, (width, height), (png::ColorType::Rgb, &rgb))
}

/// Writes `pixels` as a PNG named after `name` in the folder of the project's menus.
fn write_picture(
    session: &Session,
    name: &str,
    (width, height): (u32, u32),
    (color, pixels): (png::ColorType, &[u8]),
) -> Result<PathBuf, String> {
    let folder = session.menu_folder();
    std::fs::create_dir_all(&folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    let file = job_file(session, &folder, &file_stem(name), "png", &[]);
    let failed = |error: String| format!("{}: {error}", file.display());
    let target = std::fs::File::create(&file).map_err(|error| failed(error.to_string()))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(target), width, height);
    encoder.set_color(color);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|error| failed(error.to_string()))?;
    writer
        .write_image_data(pixels)
        .map_err(|error| failed(error.to_string()))?;
    writer.finish().map_err(|error| failed(error.to_string()))?;
    session.made_file(&file);
    Ok(file)
}

/// The DVD route from IG button `from` towards `step` (its neighbour in one direction), past the buttons left out:
/// the one-based number of the DVD button it reaches, 0 for none.
fn route(
    buttons: &HashMap<u16, &IgButton>,
    kept: &HashMap<u16, usize>,
    from: u16,
    step: impl Fn(&IgButton) -> u16,
) -> u8 {
    let mut at = from;
    for _ in 0..buttons.len() {
        let Some(button) = buttons.get(&at) else {
            return 0;
        };
        let next = step(button);
        if next == at || next == from {
            return 0;
        }
        if let Some(index) = kept.get(&next) {
            return u8::try_from(index + 1).unwrap_or(0);
        }
        at = next;
    }
    0
}

/// What the disc does when `button` of the menu `shown` is pressed, in a copy of the menu's state.
fn press<'a>(
    disc: &Disc,
    navigation: &BdDisc,
    shown: &BdState,
    button: &'a IgButton,
    menu_playlist: u32,
) -> Pressed<'a> {
    let mut state = shown.clone();
    if let Some(menu_view) = state.menu.as_mut() {
        menu_view.button = button.id;
    }
    // Only what the button chooses itself, not what the disc has chosen before its menu.
    state.chosen = (false, false);
    let mut probe = BdVm::restore(navigation, state);
    let went = probe.press(Key::Enter);
    let now = probe.state();
    let (audio, subtitle) = (
        now.chosen.0.then_some(now.audio),
        now.chosen.1.then_some(now.subtitle),
    );
    let plays = match went {
        Ok(()) => played(disc, probe, menu_playlist),
        Err(_) => Vec::new(),
    };
    Pressed {
        button,
        plays,
        audio,
        subtitle,
    }
}

/// Timelines played one after another, each with the link to where it starts.
type Way = Vec<(TimelineId, Link)>;

/// M6.1024: what comes after each timeline: what the disc plays next, at the end the menu; and what comes after that.
/// A button or a timeline that leads to a timeline which goes on elsewhere of its own has where it goes on as its
/// override.
struct Ends {
    menu: Link,
    of: HashMap<TimelineId, (Link, Link)>,
}

impl Ends {
    /// The ends that make `ways`, the longest way first (a button that plays everything).
    fn new(menu: Link, mut ways: Vec<&Way>) -> Self {
        ways.sort_by_key(|way| std::cmp::Reverse(way.len()));
        let mut ends = Self {
            menu,
            of: HashMap::new(),
        };
        for way in ways {
            for (index, (timeline, _)) in way.iter().enumerate() {
                let next = (ends.after(way, index), ends.after(way, index + 1));
                let _ = ends.of.entry(*timeline).or_insert(next);
            }
        }
        ends
    }

    /// What `way` goes on to after its timeline `index`.
    fn after(&self, way: &Way, index: usize) -> Link {
        way.get(index + 1)
            .map_or_else(|| self.menu.clone(), |(_, link)| link.clone())
    }

    /// The override of what leads into `way`, when its first timeline goes on elsewhere.
    fn override_of(&self, way: &Way) -> Option<Link> {
        let (end, _) = self.of.get(&way.first()?.0)?;
        let after = self.after(way, 0);
        (*end != after).then_some(after)
    }

    /// The disc starts with the menu, and its titles `timelines` go back to it (or on to what the disc plays after
    /// them), unless the project says otherwise.
    fn apply(&self, session: &mut Session, timelines: &[TimelineId]) {
        let settings = &mut session.project.settings;
        let first_is_ours = match &settings.first_play {
            Link::NotSet => true,
            Link::Timeline { id, .. } => timelines.contains(id),
            _ => false,
        };
        if first_is_ours {
            settings.first_play = self.menu.clone();
        }
        if settings.title_remote == Link::NotSet {
            settings.title_remote = self.menu.clone();
        }
        for timeline in timelines {
            if let Some(found) = session.project.timeline_mut(*timeline)
                && found.end_action == Link::NotSet
            {
                let (next, after) = self
                    .of
                    .get(timeline)
                    .cloned()
                    .unwrap_or_else(|| (self.menu.clone(), self.menu.clone()));
                if let Link::Timeline { id, .. } = &next
                    && self.of.get(id).is_some_and(|(end, _)| *end != after)
                {
                    found.override_link = Some(after);
                }
                found.end_action = next;
            }
        }
    }
}

/// The project's asset of `file`, or a new one, which is added to `assets`.
fn asset_of(session: &mut Session, file: &Path, assets: &mut Vec<u64>) -> Result<AssetId, String> {
    let there = session
        .project
        .assets
        .values()
        .find(|asset| Path::new(&asset.path) == file);
    if let Some(asset) = there {
        return Ok(asset.id);
    }
    let asset = session
        .project
        .add_asset(file)
        .map_err(|error| error.to_string())?;
    assets.push(asset.0);
    Ok(asset)
}

/// The colours (RGBA) of a menu's page.
fn page_colors(menu: &BdMenu, palette: u8) -> [[u8; 4]; 256] {
    let mut colors = [[0u8; 4]; 256];
    let palettes = &menu.palettes;
    if let Some((_, entries)) = palettes
        .iter()
        .find(|(id, _)| *id == palette)
        .or_else(|| palettes.first())
    {
        for entry in entries {
            colors[usize::from(entry.id)] = disccraft_pgs::entry_to_rgba(entry, menu.size.1);
        }
    }
    colors
}

/// Lays the picture `file` (what the disc draws of its buttons) over the whole menu.
fn lay_over(
    session: &mut Session,
    menu: MenuId,
    file: &Path,
    assets: &mut Vec<u64>,
) -> Result<(), String> {
    let (w, h) = disccraft_project::frame_size(&session.project.settings);
    let asset = asset_of(session, file, assets)?;
    let graphic = MenuGraphic {
        rect: Rect { x: 0, y: 0, w, h },
        kind: GraphicKind::Image { asset },
        opacity: 100,
        shadow: None,
        orientation: Default::default(),
        hidden: false,
        locked: false,
        replacement: false,
        effects: Default::default(),
    };
    let _ = session
        .project
        .add_menu_graphic(menu, graphic)
        .map_err(|error| error.to_string())?;
    Ok(())
}

impl LeftAlone {
    /// M6.1025: gives the menu `found`, whose video ends in `still`, the time and the loops it has on the disc, and
    /// `next`, where it goes then.
    fn apply(&self, found: &mut Menu, still: OutlineStill, next: Option<Link>) {
        if matches!(found.background, MenuBackground::Image { .. }) {
            if let (OutlineStill::Seconds(held), Some(next)) = (still, next) {
                found.duration_seconds = Some(u32::from(held.max(1)));
                found.end_action = next;
            }
            return;
        }
        found.loops = Some(match (still, &next) {
            (OutlineStill::Forever, _) => MenuLoops::Once,
            (_, Some(_)) if self.times <= 1 => MenuLoops::Once,
            (_, Some(_)) => MenuLoops::Times(self.times),
            _ => MenuLoops::Forever,
        });
        found.end_action = next.unwrap_or_default();
    }
}

/// `menu.importBluray`: the first menu the disc at `path` shows, as a DVD menu of the project.
fn run_import_menu(session: &mut Session, params: &Value) -> CommandResult {
    let path = req_str(params, "path")?;
    let later = opt_bool(params, "subtitlesLater")?.unwrap_or(false);
    let disc = open_disc(&path)?;
    let navigation = disccraft_vm::load_bdmv(&disc.bdmv)
        .map_err(|error| format!("the disc's navigation cannot be read: {error}"))?;
    let follow =
        |error: disccraft_vm::VmError| format!("the disc's navigation cannot be followed: {error}");
    let mut vm = BdVm::start(&navigation).map_err(follow)?;
    for _ in 0..MAX_BEFORE_MENU {
        if vm.menu().is_some() || vm.state().location == BdLocation::Stopped {
            break;
        }
        vm.finish().map_err(follow)?;
    }
    let Some((menu, view)) = vm.menu() else {
        return Err("the disc shows no menu".to_string());
    };
    let BdLocation::Playing {
        playlist: menu_playlist,
        ..
    } = vm.state().location
    else {
        return Err("the disc shows no menu".to_string());
    };
    let page = menu
        .pages
        .get(usize::from(view.page))
        .ok_or_else(|| "the disc's menu has no page to show".to_string())?;

    // Where each button goes: pressed in a copy of the menu's state.
    let shown = vm.state().clone();
    let pressed: Vec<Pressed<'_>> = page
        .buttons
        .iter()
        .map(|button| press(&disc, &navigation, &shown, button, menu_playlist))
        .collect();
    let menu_outline = outline_of(&disc, menu_playlist)?;
    let first = menu_outline
        .items
        .first()
        .ok_or_else(|| "the menu plays nothing".to_string())?;
    // M6.1025: and where it goes without one. A menu that stays on its last picture goes nowhere.
    let alone = match first.still {
        OutlineStill::Forever => LeftAlone {
            times: 1,
            again_from: None,
            plays: Vec::new(),
        },
        _ => left_alone(&disc, &navigation, &shown, menu_playlist),
    };

    // The timelines of what the buttons play: the project's, or imported.
    let rate = session.project.settings.frame_rate();
    let mut targets: HashMap<u32, Target> = HashMap::new();
    let mut assets: Vec<u64> = Vec::new();
    let mut left_out: Vec<String> = Vec::new();
    // M6.491: the subtitles of the timelines imported.
    let mut subtitle_jobs = Vec::new();
    let mut subtitles_left_out: Vec<String> = Vec::new();
    let mut tried: Vec<u32> = Vec::new();
    for (playlist, _) in pressed
        .iter()
        .flat_map(|pressed| &pressed.plays)
        .chain(&alone.plays)
    {
        if tried.contains(playlist) {
            continue;
        }
        tried.push(*playlist);
        match import_playlist(session, &disc, *playlist, None) {
            Ok(imported) => {
                assets.extend(imported.assets.iter().copied());
                subtitle_jobs.extend(imported.subtitle_jobs);
                subtitles_left_out.extend(imported.subtitles_left_out);
                let outline = outline_of(&disc, *playlist)?;
                let layout = layout(rate, &disc, &outline, false)?;
                let _ = targets.insert(
                    *playlist,
                    Target {
                        timeline: imported.timeline,
                        outline,
                        layout,
                    },
                );
            }
            Err(error) => left_out.push(format!("playlist {playlist:05}: {error}")),
        }
    }

    // The background: the first seconds of the menu playlist's video, with its sound; M6.1025: of a still menu its
    // picture (it was a video of one second, played again and again).
    let background_file = clip_file(&disc.bdmv, &first.clip);
    let name = disc_title(&disc.bdmv).unwrap_or_else(|| "Blu-ray".to_string());
    let still = match first.still {
        OutlineStill::None => None,
        _ if first.length() > MAX_STILL => None,
        _ => still_picture(session, &background_file, &name).ok(),
    };
    let is_still = still.is_some();
    let source = still.unwrap_or_else(|| background_file.clone());
    let background = asset_of(session, &source, &mut assets)?;
    // `as` saturates; a menu's loop is minutes long at most.
    let seconds = ((f64::from(first.length()) / 45_000.0).floor() as u32).clamp(1, MOTION_SECONDS);
    let has_sound = !is_still
        && first
            .audio
            .iter()
            .any(|stream| matches!(stream.coding, 0x80 | 0x81));

    let menu_id: MenuId = session
        .project
        .add_menu(Some(name.clone()))
        .map_err(|error| error.to_string())?;
    let frame = disccraft_project::frame_size(&session.project.settings);
    // M6.1025: a menu plays again from its loop point, and has its picture's shape: 16:9 in HD, in SD what the video
    // says (720 x 480 was always 4:3).
    let loop_point = alone
        .again_from
        .and_then(|mark| menu_outline.marks.get(usize::try_from(mark).ok()?))
        .filter(|mark| mark.play_item == 0 && mark.time > first.in_time)
        .map(|mark| frames_of(rate, u64::from(mark.time - first.in_time)))
        .filter(|frame| *frame > 0)
        .map(|frame| rate.tick_of(i64::from(frame)));
    let wide = menu.size.1 > SD_LINES
        || disccraft_transcode::probe_video(&background_file).is_ok_and(|probe| probe.wide);
    let (source_width, source_height) = menu.size;
    let colors = page_colors(menu, page.palette_id);
    let alpha = colors.map(|color| color[3]);

    // M6.1024: what follows what.
    let way_of = |plays: &[(u32, u32)]| -> Way {
        plays
            .iter()
            .filter_map(|(playlist, mark)| {
                let target = targets.get(playlist)?;
                Some((target.timeline, target.link(session, *mark)))
            })
            .collect()
    };
    let ways: Vec<Way> = pressed.iter().map(|one| way_of(&one.plays)).collect();
    let alone_way = way_of(&alone.plays);
    let menu_link = Link::Menu {
        id: menu_id,
        button: None,
    };
    let ends = Ends::new(menu_link, ways.iter().chain([&alone_way]).collect());

    // The buttons that play something, at their places, with their highlights.
    let mut kept: HashMap<u16, usize> = HashMap::new();
    for (pressed, way) in pressed.iter().zip(&ways) {
        let Pressed { button, plays, .. } = pressed;
        let Some((_, link)) = way.first() else {
            // One whose playlists could not be imported: they are named already.
            if plays.is_empty() {
                left_out.push(format!("button {}", button.id));
            }
            continue;
        };
        let link = link.clone();
        let titles: Vec<&Outline> = plays
            .iter()
            .filter_map(|(playlist, _)| targets.get(playlist))
            .map(|target| &target.outline)
            .collect();
        let (audio, subtitle) = (
            pressed.audio_track(&titles),
            pressed.subtitle_track(&titles),
        );
        let picture = menu
            .objects
            .iter()
            .find(|object| object.id == button.selected_object)
            .or_else(|| {
                menu.objects
                    .iter()
                    .find(|object| object.id == button.normal_object)
            });
        let (width, height) = picture.map_or((64, 32), |object| (object.width, object.height));
        let rect = Rect {
            x: scaled(button.x, source_width, frame.0),
            y: scaled(button.y, source_height, frame.1),
            w: scaled(width, source_width, frame.0).max(2),
            h: scaled(height, source_height, frame.1).max(2),
        };
        // Named after what it plays: a chapter's name (one without a name of its own as "Chapter N" in the display
        // language, M6.433), or the title's for its start (ALL PLAY, an extra title).
        let chapter_name = disccraft_project::Menu::link_target_name(&session.project, &link);
        // A menu holds no more of them than a DVD: the rest is named.
        let Ok(index) = session
            .project
            .add_button(menu_id, String::new(), Some(rect), link)
        else {
            left_out.push(format!("button {}", button.id));
            continue;
        };
        let subpicture = picture.and_then(|object| highlight(object, &alpha, (rect.w, rect.h)));
        if let Some(found) = session
            .project
            .menu_mut(menu_id)
            .and_then(|menu| menu.buttons.get_mut(index))
        {
            if let Some(name) = chapter_name.filter(|name| !name.is_empty()) {
                found.name = name;
            }
            found.subpicture = subpicture;
            found.auto_activate = button.auto_action;
            found.override_link = ends.override_of(way);
            found.audio = audio;
            found.subtitle = subtitle;
        }
        let _ = kept.insert(button.id, index);
    }
    if kept.is_empty() {
        return Err("no button of the disc's menu plays anything a DVD can carry".to_string());
    }

    // M6.1025: what the disc draws of the buttons placed, over the background.
    let placed = page
        .buttons
        .iter()
        .filter(|button| kept.contains_key(&button.id));
    let lettering = drawn_buttons(menu, &colors, placed).map(|pixels| {
        write_picture(
            session,
            &format!("{name} buttons"),
            (u32::from(source_width), u32::from(source_height)),
            (png::ColorType::Rgba, &pixels),
        )
    });
    match lettering {
        Some(Ok(picture)) => lay_over(session, menu_id, &picture, &mut assets)?,
        Some(Err(error)) => left_out.push(error),
        None => {}
    }

    // The routes the disc gives its buttons, past the ones left out.
    let by_id: HashMap<u16, &IgButton> = page
        .buttons
        .iter()
        .map(|button| (button.id, button))
        .collect();
    let routes: Vec<(usize, [u8; 4])> = kept
        .iter()
        .map(|(id, index)| {
            (
                *index,
                [
                    route(&by_id, &kept, *id, |button| button.upper),
                    route(&by_id, &kept, *id, |button| button.lower),
                    route(&by_id, &kept, *id, |button| button.left),
                    route(&by_id, &kept, *id, |button| button.right),
                ],
            )
        })
        .collect();
    let default_button = kept
        .get(&page.default_selected)
        .or_else(|| kept.get(&view.button))
        .copied()
        .unwrap_or(0);
    if let Some(found) = session.project.menu_mut(menu_id) {
        for (index, route) in routes {
            if let Some(button) = found.buttons.get_mut(index) {
                button.routes = Some(route);
            }
        }
        found.auto_route = false;
        found.default_button = u32::try_from(default_button).unwrap_or(0);
        found.background = if is_still {
            MenuBackground::Image { asset: background }
        } else {
            MenuBackground::Video {
                asset: background,
                seconds,
                layers: None,
            }
        };
        found.audio = has_sound.then_some(background);
        found.widescreen = wide;
        found.override_link = ends.override_of(&alone_way);
        let next = alone_way.first().map(|(_, link)| link.clone());
        alone.apply(found, first.still, next);
        if !is_still {
            found.loop_point = loop_point;
        }
        // At a DVD's size a button's lettering merges into one shape: half see-through, the words under the
        // highlight stay readable (as a highlighter pen marks them).
        let mut colors = found.color_set_or_default();
        if let Some(group) = colors.groups.first_mut() {
            group.selected_opacity = HIGHLIGHT_OPACITY;
            group.activated_opacity = ACTIVATED_OPACITY;
        }
        found.color_set = Some(colors);
    }

    let imported_timelines: Vec<TimelineId> =
        targets.values().map(|target| target.timeline).collect();
    ends.apply(session, &imported_timelines);

    let mut timelines: Vec<u64> = imported_timelines
        .iter()
        .map(|timeline| timeline.0)
        .collect();
    timelines.sort_unstable();
    assets.sort_unstable();
    assets.dedup();
    let (subtitle_tracks, subtitles_left_out, subtitle_jobs, taken) =
        answer_subtitles(session, later, &subtitle_jobs, subtitles_left_out);
    // M6.591: DTS sound that could not be taken out (M6.736: and Dolby TrueHD sound without Dolby Digital).
    left_out.extend(taken.audio_failed);
    Ok(object(&[
        ("menu", Value::from(menu_id.0)),
        ("buttons", Value::from(kept.len())),
        ("timelines", Value::from(timelines)),
        ("leftOut", Value::from(left_out)),
        ("assets", Value::from(assets)),
        ("background", Value::from(background.0)),
        ("seconds", Value::from(seconds)),
        ("subtitleTracks", subtitle_tracks),
        ("subtitlesLeftOut", subtitles_left_out),
        ("subtitleJobs", subtitle_jobs),
    ]))
}

#[cfg(test)]
mod tests {
    use super::{highlight, scaled};
    use disccraft_pgs::ig::IgObject;

    #[test]
    fn a_highlight_keeps_thin_strokes_when_it_is_made_smaller() {
        // A one-pixel line across a 40 x 8 picture of index 1 (opaque) on index 0 (clear).
        let mut pixels = vec![0u8; 40 * 8];
        for x in 0..40 {
            pixels[3 * 40 + x] = 1;
        }
        let object = IgObject {
            id: 0,
            width: 40,
            height: 8,
            pixels,
        };
        let mut alpha = [0u8; 256];
        alpha[1] = 255;
        let sub = highlight(&object, &alpha, (15, 4)).unwrap();
        assert_eq!((sub.width, sub.height), (15, 4));
        // All clear: no highlight.
        assert!(highlight(&object, &[0u8; 256], (15, 4)).is_none());
        assert_eq!(scaled(1920, 1920, 720), 720);
        assert_eq!(scaled(522, 1920, 720), 196);
        assert_eq!(scaled(1080, 1080, 480), 480);
    }
}
