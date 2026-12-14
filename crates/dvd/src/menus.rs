//! Menu VOB and VMGM menu table construction.

use std::path::Path;

use disccraft_ifo::{
    AudioAttr, AudioCoding, BcdTime, Cell, CellAddress, MenuPgc, Pgc, Standard, VmCommand, VmgMenus,
};
use disccraft_menu::{ButtonGeometry, MenuPictures, RenderedMenu, render_disc_menu};
use disccraft_mpeg2venc::{Standard as StillStandard, StillOptions, encode_still, rgb_to_frame420};
use disccraft_nav::{CompiledNav, HiddenKind, MenuNav};
use disccraft_project::{
    LETTERBOX_MOST_BUTTONS, MAX_MENU_AUDIO_SECONDS, MAX_MENU_SECONDS, Menu, MenuBackground, Project,
};
use disccraft_psmux::es::{LpcmStream, parse_video, parse_wav};
use disccraft_psmux::mux::hli::{Hli, HliButton};
use disccraft_psmux::mux::menu::{MenuVobInput, mux_menu_vob};
use disccraft_psmux::mux::{
    AudioSource, MuxExtra, MuxInput, SubpictureUnit, VobsLayout, mux_vobs_with,
};
use disccraft_psmux::sink::MemorySink;
use disccraft_spu::{Bitmap, SpuParams, encode_spu};
use disccraft_transcode::Standard as TranscodeStandard;

use crate::thumbnails::{pictures, still_thumbnails};
use crate::{DvdError, output, vm_commands};

mod hd_cache;
mod play;
use play::{Play, PlayFormat};

const START_DTS: i64 = 8_100_000;
const MAX_STILL_BYTES: usize = 224 * 1024;
const NTSC_FPS_NUM: f64 = 30000.0;
const NTSC_FPS_DEN: f64 = 1001.0;
const PAL_FPS: f64 = 25.0;

/// Built menu PGC, cell address, and VOBU starts.
type MenuBuild = (MenuPgc, Vec<CellAddress>, Vec<u32>);

/// Build VMGM menu tables and the optional `VIDEO_TS.VOB`.
pub(crate) fn build_menus(
    project: &Project,
    nav: &CompiledNav,
    video_ts: &Path,
    standard: Standard,
    cache_dir: &Path,
) -> Result<(VmgMenus, u64), DvdError> {
    if project.menus.len() != nav.menus.len() {
        return Err(invalid("menu count mismatch"));
    }

    let mut sink = MemorySink::default();
    let mut pgcs = Vec::new();
    let mut cells = Vec::new();
    let mut vobu_starts = Vec::new();

    for (index, (menu, nav_menu)) in project.menus.values().zip(nav.menus.iter()).enumerate() {
        let vob_id = menu_vob_id(index)?;
        let context = MenuContext {
            project,
            standard,
            cache_dir,
        };
        let (pgc, addresses, starts) = build_menu_vob(&context, menu, nav_menu, vob_id, &mut sink)?;

        pgcs.push(pgc);
        cells.extend(addresses);
        vobu_starts.extend(starts);
    }

    for hidden in &nav.hidden {
        let pgc = Pgc {
            prohibited_ops: crate::UOP_TIME_PLAY,
            pre: vm_commands(&hidden.pre),
            ..Pgc::default()
        };
        pgcs.push(MenuPgc {
            title_menu: hidden.kind == HiddenKind::TitleButton,
            pgc,
        });
    }

    let vobs_sectors =
        u32::try_from(sink.sectors.len()).map_err(|_| invalid("too many menu sectors"))?;
    let bytes = write_menu_vob(video_ts, &sink)?;

    // Menus with sound share the one VMGM audio stream: 48 kHz 16-bit stereo LPCM.
    let audio = project
        .menus
        .values()
        .any(|menu| menu.audio.is_some())
        .then_some(AudioAttr {
            coding: AudioCoding::Lpcm,
            channels: 2,
            language: None,
            bits: 16,
            sample_rate: 48_000,
        });
    let menus = VmgMenus {
        language: *b"en",
        pgcs,
        cells,
        vobu_starts,
        vobs_sectors,
        audio,
    };

    Ok((menus, bytes))
}

/// What every menu of a build shares.
struct MenuContext<'a> {
    project: &'a Project,
    standard: Standard,
    /// Where menu audio is converted to WAV.
    cache_dir: &'a Path,
}

/// Build one menu PGC, cell address, and VOBU starts. A video background, menu audio or motion buttons make a
/// moving menu (a still picture with audio loops like a motion menu).
fn build_menu_vob(
    context: &MenuContext<'_>,
    menu: &Menu,
    nav_menu: &MenuNav,
    vob_id: u16,
    sink: &mut MemorySink,
) -> Result<MenuBuild, DvdError> {
    if menu.is_motion() {
        return build_motion_menu_vob(context, menu, nav_menu, vob_id, sink);
    }

    build_still_menu_vob(
        context.project,
        menu,
        nav_menu,
        vob_id,
        context.standard,
        sink,
    )
}

/// Build one still menu PGC, cell address, and VOBU start.
fn build_still_menu_vob(
    project: &Project,
    menu: &Menu,
    nav_menu: &MenuNav,
    vob_id: u16,
    standard: Standard,
    sink: &mut MemorySink,
) -> Result<MenuBuild, DvdError> {
    let frames = still_thumbnails(project, menu);
    let thumbnails = pictures(&frames);
    let rendered = render_disc_menu(
        project,
        menu,
        MenuPictures {
            background: None,
            thumbnails: &thumbnails,
        },
    )
    .map_err(|err| invalid(&err.to_string()))?;
    let frame = rgb_to_frame420(rendered.width, rendered.height, &rendered.rgb)
        .map_err(|err| invalid(&err.to_string()))?;

    let options = StillOptions {
        standard: still_standard(standard),
        max_bytes: MAX_STILL_BYTES,
        wide: project.menus_wide(),
    };

    let mut still = encode_still(&frame, &options).map_err(|err| invalid(&err.to_string()))?;
    ensure_sequence_end(&mut still);

    let video = parse_video(&still, START_DTS).map_err(|err| invalid(&err.to_string()))?;
    let letterbox = has_letterbox(project, &rendered);
    let spu = encode_menu_spu(&rendered)?;
    let letterbox_spu = letterbox
        .then(|| encode_letterbox_spu(&rendered))
        .transpose()?;
    let hli = build_hli(menu, nav_menu, &rendered, letterbox)?;

    let first_sector =
        u32::try_from(sink.sectors.len()).map_err(|_| invalid("too many menu sectors"))?;

    let input = MenuVobInput {
        video: &video,
        video_data: &still,
        spu: &spu,
        letterbox_spu: letterbox_spu.as_deref(),
        hli: &hli,
        vob_id,
        ntsc: standard == Standard::Ntsc,
        first_sector,
    };

    let layout = mux_menu_vob(&input, sink).map_err(|err| DvdError::Mux(err.to_string()))?;
    let duration = layout
        .e_ptm
        .checked_sub(layout.s_ptm)
        .ok_or_else(|| invalid("menu duration underflow"))?;

    let playback_time = BcdTime::from_90k(u64::from(duration), standard);

    let cell = Cell {
        vob_id,
        cell_id: 1,
        stc_discontinuity: true,
        seamless: false,
        still_time: still_time(menu, nav_menu),
        playback_time,
        first_sector: layout.first_sector,
        last_vobu_start: layout.first_sector,
        last_sector: layout.last_sector,
        command: 0,
    };

    let pgc = Pgc {
        prohibited_ops: nav_menu.prohibited_ops | crate::UOP_TIME_PLAY,
        playback_time,
        audio_streams: 0,
        subpicture_streams: 1,
        letterbox_subpictures: letterbox,
        program_entry_cells: vec![1],
        cells: vec![cell],
        pre: vm_commands(&nav_menu.pre),
        // After the still time the player runs the post commands: the end action.
        post: vm_commands(&nav_menu.post),
        cell_commands: Vec::new(),
        palette: rendered.palette,
        ..Pgc::default()
    };

    let address = CellAddress {
        vob_id,
        cell_id: 1,
        first_sector: layout.first_sector,
        last_sector: layout.last_sector,
    };

    Ok((
        MenuPgc {
            title_menu: nav_menu.title_menu,
            pgc,
        },
        vec![address],
        vec![layout.first_sector],
    ))
}

/// The still time of a still menu's cell: its duration when it has an end action to go to, otherwise held
/// (255) until a button is pressed.
fn still_time(menu: &Menu, nav_menu: &MenuNav) -> u8 {
    match menu.duration_seconds {
        Some(seconds) if !nav_menu.post.is_empty() => {
            u8::try_from(seconds.clamp(1, MAX_MENU_SECONDS)).unwrap_or(0xFF)
        }
        _ => 0xFF,
    }
}

/// Build one motion menu PGC, cell address, and VOBU starts: the video background (or the still picture, for a
/// still menu with audio) for the loop's length, and the menu audio cut or padded to it.
fn build_motion_menu_vob(
    context: &MenuContext<'_>,
    menu: &Menu,
    nav_menu: &MenuNav,
    vob_id: u16,
    sink: &mut MemorySink,
) -> Result<MenuBuild, DvdError> {
    let standard = context.standard;
    let MotionMenu {
        first,
        video: video_data,
        audio,
        loop_start,
    } = motion_parts(context, menu)?;

    let video = parse_video(&video_data, START_DTS).map_err(|err| mux_menu_error(menu, err))?;
    let first_pts = video
        .pictures
        .iter()
        .map(|p| p.pts)
        .min()
        .ok_or_else(|| invalid_menu(menu, "motion menu has no pictures"))?;
    let letterbox = has_letterbox(context.project, &first);
    // M6.890: the highlight's subpicture at the menu's first picture, and again at the loop point: the later plays jump
    // there, and a player shows no subpicture it has not read since the jump (the selected button lost its highlight).
    let shown_from: Vec<i64> = std::iter::once(first_pts)
        .chain(loop_start.and_then(|start| first_pts.checked_add(start)))
        .collect();
    let units = |data: Vec<u8>| -> Vec<SubpictureUnit> {
        shown_from
            .iter()
            .map(|&pts| SubpictureUnit {
                pts,
                data: data.clone(),
            })
            .collect()
    };
    let spu = encode_menu_spu(&first).map_err(|err| invalid_menu(menu, err))?;
    let mut subpictures = vec![units(spu)];
    if letterbox {
        let data = encode_letterbox_spu(&first).map_err(|err| invalid_menu(menu, err))?;
        subpictures.push(units(data));
    }
    let hli =
        build_hli(menu, nav_menu, &first, letterbox).map_err(|err| invalid_menu(menu, err))?;

    let base_sector = u32::try_from(sink.sectors.len())
        .map_err(|_| invalid_menu(menu, "too many menu sectors"))?;

    let input = MuxInput {
        video: &video,
        video_data: &video_data,
        audio: audio.iter().map(AudioSource::Lpcm).collect(),
        audio_start_pts: first_pts,
        // One cell, or two split at the loop point, where a GOP starts.
        cell_starts: std::iter::once(0).chain(loop_start).collect(),
        vob_id,
        ntsc: standard == Standard::Ntsc,
        subpictures,
    };

    let extra = MuxExtra {
        highlight: Some(&hli),
        base_sector,
        stop: None,
    };

    let layout = mux_vobs_with(&input, &extra, sink).map_err(|err| mux_menu_error(menu, err))?;
    let pgc = MotionPgc {
        vob_id,
        standard,
        palette: first.palette,
        audio: audio.is_some(),
        letterbox,
    };
    build_motion_pgc(menu, nav_menu, &pgc, &layout)
}

/// A motion menu's pictures and sound, encoded (DVD and Blu-ray menus share them).
pub struct MotionMenu {
    /// The first picture: the buttons' geometry and highlight for the whole menu.
    pub first: RenderedMenu,
    /// The MPEG-2 video elementary stream of one play, ending with a sequence end code.
    pub video: Vec<u8>,
    /// The menu audio as 48 kHz 16-bit stereo LPCM, cut or padded to the menu's length.
    pub audio: Option<LpcmStream>,
    /// Where the later plays start (27 MHz from the first picture): the picture at the menu's loop point, where a GOP
    /// starts (M6.804). `None`: from the first picture.
    pub loop_start: Option<i64>,
}

/// Encodes one play of a motion menu (see [`Menu::is_motion`]): its video background, or its still picture with
/// the motion buttons playing, and its audio (converted to WAV in `cache_dir`).
///
/// # Errors
///
/// Returns [`DvdError`] when a source cannot be read or the pictures cannot be encoded.
pub fn encode_motion_menu(
    project: &Project,
    menu: &Menu,
    cache_dir: &Path,
) -> Result<MotionMenu, DvdError> {
    let context = MenuContext {
        project,
        standard: crate::ifo_standard(project.settings.standard),
        cache_dir,
    };
    motion_parts(&context, menu)
}

/// One play of a motion menu for an HD Blu-ray disc: H.264 at the disc's HD size and rate.
pub struct HdMotionMenu {
    /// The first picture: the buttons' geometry and highlight for the whole menu.
    pub first: RenderedMenu,
    /// The H.264 elementary stream (Annex B).
    pub data: Vec<u8>,
    /// Its access units, time stamps in 90 kHz from 0.
    pub units: Vec<disccraft_transcode::hd::AccessUnit>,
    /// The menu audio as 48 kHz 16-bit stereo LPCM, cut or padded to the menu's length.
    pub audio: Option<LpcmStream>,
    /// The time of the picture at the menu's loop point, in the access units' time. Later plays start on the last
    /// picture up to it a player can start decoding at. `None`: from the first picture.
    pub loop_start: Option<i64>,
}

/// Keep button handling in one playlist for several cycles. Bound both the extra
/// space and the render work. Never change a timed action or replay an intro.
fn hd_cycles(enabled: bool, menu: &Menu) -> usize {
    if enabled
        && matches!(
            menu.background,
            MenuBackground::Video { seconds: 1..=8, .. }
        )
        && menu.effective_loops() == disccraft_project::MenuLoops::Forever
        && menu.effective_loop_point().is_none()
        && menu.end_action == disccraft_project::Link::NotSet
        && !menu.popup
    {
        4
    } else {
        1
    }
}

/// Round cumulative boundaries so fractional frame rates do not drift from the
/// repeated PCM. Each cycle starts again at source picture zero.
fn hd_cycle_frames(seconds: f64, rate: (u32, u32), cycles: usize) -> Result<Vec<u64>, DvdError> {
    let mut previous = 0;
    (1..=cycles)
        .map(|i| {
            let boundary = hd_frame_count(seconds * i as f64, rate)?;
            let frames = boundary - previous;
            previous = boundary;
            Ok(frames)
        })
        .collect()
}

/// Encodes one play of a motion menu (see [`Menu::is_motion`]) as H.264 of `options`' size and rate (an HD
/// Blu-ray disc's menus): its video background (each frame read at that size), or its still picture with the motion
/// buttons playing, and its audio. A play made before with the same options (File ▸ Render ▸ Motion Menu, or an
/// earlier build of the same project: M6.387) is taken from `cache_dir`; one encoded here is kept there.
///
/// # Errors
///
/// Returns [`DvdError`] when a source cannot be read or the pictures cannot be encoded.
pub fn encode_hd_motion_menu(
    project: &Project,
    menu: &Menu,
    cache_dir: &Path,
    options: &disccraft_transcode::hd::HdOptions,
) -> Result<HdMotionMenu, DvdError> {
    let context = MenuContext {
        project,
        standard: crate::ifo_standard(project.settings.standard),
        cache_dir,
    };
    let source = motion_source(project, menu)?;
    let seconds = match source {
        MotionSource::Video { seconds, .. } | MotionSource::Still { seconds } => seconds,
    };
    let rate = (options.fps_num, options.fps_den);
    let cycles = hd_cycles(project.settings.bd_group_menu_loops, menu);
    let lengths = hd_cycle_frames(seconds, rate, cycles).map_err(|err| invalid_menu(menu, err))?;
    let frames = lengths.iter().sum();
    let play = Play::open(project, menu, source, PlayFormat::Hd(options));
    // Also with a play kept in the cache: the buttons' geometry and highlight.
    let first = play.first().map_err(|err| unsupported_menu(menu, err))?;
    let loop_frame = play::loop_frame(menu, rate, frames);
    let cache = hd_motion_cache(&context, menu, options);
    let (data, units) = match cache.as_ref().and_then(hd_cache::HdMotionCache::read) {
        Some(kept) => kept,
        None => {
            let (data, units) = play
                .hd_video(options, &lengths, loop_frame)
                .map_err(|err| unsupported_menu(menu, err))?;
            if let Some(cache) = &cache {
                cache.store(options.codec, &data, &units);
            }
            (data, units)
        }
    };
    let mut audio = menu_audio(&context, menu, seconds)?;
    if cycles > 1
        && let Some(track) = &mut audio
    {
        // Repeat PCM before the muxer pads its last 5 ms packet.
        track.data = track.data.repeat(cycles);
    }
    Ok(HdMotionMenu {
        first,
        data,
        units,
        audio,
        loop_start: loop_frame.and_then(|frame| play::frame_time(frame, rate, 90_000)),
    })
}

/// Where one play of `menu` for an HD Blu-ray disc encoded with `options` is kept in the cache (M6.387): named as
/// [`motion_cache_path`]'s play, and after the options too.
fn hd_motion_cache(
    context: &MenuContext<'_>,
    menu: &Menu,
    options: &disccraft_transcode::hd::HdOptions,
) -> Option<hd_cache::HdMotionCache> {
    let key = motion_cache_key(context, menu, Some(options))?;
    Some(hd_cache::HdMotionCache::new(
        context.cache_dir,
        &format!("motion-hd-{key:016x}"),
    ))
}

/// The number of frames of `seconds` at `rate` (numerator, denominator).
fn hd_frame_count(seconds: f64, (num, den): (u32, u32)) -> Result<u64, DvdError> {
    if !seconds.is_finite() || seconds < 0.0 || num == 0 || den == 0 {
        return Err(invalid("motion menu duration invalid"));
    }
    let rounded = (seconds * f64::from(num) / f64::from(den)).round();
    if !(1.0..=200_000.0).contains(&rounded) {
        return Err(invalid("motion menu frame count out of range"));
    }
    // Inside 1..=200 000: exact.
    Ok(rounded as u64)
}

/// The pictures and sound of one play of a motion menu.
fn motion_parts(context: &MenuContext<'_>, menu: &Menu) -> Result<MotionMenu, DvdError> {
    let (project, standard) = (context.project, context.standard);
    let source = motion_source(project, menu)?;
    let seconds = match source {
        MotionSource::Video { seconds, .. } | MotionSource::Still { seconds } => seconds,
    };
    let frames = frame_count(seconds, standard).map_err(|err| invalid_menu(menu, err))?;
    let format = PlayFormat::Dvd(transcode_standard(standard));
    let play = Play::open(project, menu, source, format);
    // Also with a play kept in the cache: the buttons' geometry and highlight.
    let first = play.first().map_err(|err| unsupported_menu(menu, err))?;
    // A play encoded before (File ▸ Render ▸ Motion Menu, or an earlier build of the same project) is taken
    // from the cache.
    let cached = motion_cache_path(context, menu);
    let kept = cached
        .as_ref()
        .filter(|(video, marker)| video.is_file() && marker.is_file())
        .and_then(|(video, _)| std::fs::read(video).ok())
        .filter(|video| !video.is_empty());
    let loop_frame = play::loop_frame(menu, format.rate(), frames);
    let video = match kept {
        Some(video) => video,
        None => {
            let mut video = play
                .dvd_video(transcode_standard(standard), frames, loop_frame)
                .map_err(|err| unsupported_menu(menu, err))?;
            ensure_sequence_end(&mut video);
            if let Some((path, marker)) = &cached {
                store_motion_video(path, marker, &video);
            }
            video
        }
    };
    let audio = menu_audio(context, menu, seconds)?;
    Ok(MotionMenu {
        first,
        video,
        audio,
        loop_start: loop_frame.and_then(|frame| play::frame_time(frame, format.rate(), 27_000_000)),
    })
}

/// Where one play of `menu`'s motion video is kept in the cache, and its marker: named after everything it is
/// made of (the whole project as saved, and the size and time of every file the project uses), so any change
/// makes another; `None` when the project cannot be put in words.
fn motion_cache_path(
    context: &MenuContext<'_>,
    menu: &Menu,
) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    let key = format!("motion-{:016x}", motion_cache_key(context, menu, None)?);
    Some((
        crate::cache::file(context.cache_dir, &format!("{key}.m2v")),
        crate::cache::file(context.cache_dir, &format!("{key}.ok")),
    ))
}

/// The name of one play of `menu`: a hash of everything it is made of, and of the HD options it is encoded with.
fn motion_cache_key(
    context: &MenuContext<'_>,
    menu: &Menu,
    hd: Option<&disccraft_transcode::hd::HdOptions>,
) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    // M6.827, M6.859: a project saved before is made of the same (its marks are not written when they are not set).
    let as_before = Project {
        counts_last_pictures: false,
        ends_with_pictures: false,
        ..context.project.clone()
    };
    disccraft_project::to_json(&as_before)
        .ok()?
        .hash(&mut hasher);
    menu.id.0.hash(&mut hasher);
    (context.standard == Standard::Ntsc).hash(&mut hasher);
    if let Some(options) = hd {
        format!("{options:?}").hash(&mut hasher);
    }
    for asset in context.project.assets.values() {
        let file = asset.media_file();
        if let Ok(metadata) = std::fs::metadata(&*file) {
            metadata.len().hash(&mut hasher);
            metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|since| since.as_nanos())
                .hash(&mut hasher);
        }
        // M6.797: a picture whose colours are not sRGB's was drawn in the wrong colours.
        if asset.kind == disccraft_project::AssetKind::Image
            && disccraft_transcode::has_own_colours(&file)
        {
            "in srgb".hash(&mut hasher);
        }
    }
    // M6.899: a still menu with audio was as long as the audio whatever its duration.
    if menu.audio.is_some()
        && menu.duration_seconds.is_some()
        && !matches!(menu.background, MenuBackground::Video { .. })
    {
        "its duration".hash(&mut hasher);
    }
    // M6.804: the later plays started up to half a second away from the loop point.
    if menu.effective_loop_point().is_some() {
        "from its picture".hash(&mut hasher);
    }
    // M6.815: the two fields of an interlaced video in the menu were mixed.
    for asset in menu_videos(context.project, menu) {
        let scan = disccraft_transcode::field_type(&asset.media_file());
        if scan.is_some_and(|scan| scan != disccraft_transcode::FieldType::Progressive) {
            (asset.id.0, "its fields").hash(&mut hasher);
        }
        // M6.828: pictures whose times are rounded, and film with 3:2 pulldown, were taken at the wrong times.
        let rate = hd.map_or_else(
            || crate::prepare::disc_rate(context.project.settings.standard),
            |options| (options.fps_num, options.fps_den),
        );
        if disccraft_transcode::times_are_rounded(&asset.media_file(), rate) {
            (asset.id.0, "rounded times").hash(&mut hasher);
        }
        if disccraft_transcode::film_is_pulled_down(&asset.media_file(), rate) {
            (asset.id.0, "pulled down").hash(&mut hasher);
        }
        // M6.827: the last pictures of an MP4 that holds them back were left out.
        if disccraft_transcode::seconds_without_the_last_pictures(&asset.media_file()).is_some() {
            (asset.id.0, "last pictures").hash(&mut hasher);
        }
        // M6.859: the last picture of an AVI was held for as long as its sound ran on.
        if disccraft_transcode::seconds_with_the_sound_after(&asset.media_file()).is_some() {
            (asset.id.0, "held picture").hash(&mut hasher);
        }
    }
    // M6.863: a button's video was the timeline's first whatever clip plays at the chapter, from its file's head.
    for thumbnail in menu_thumbnails(context.project, menu) {
        let source = thumbnail.source;
        let before = source.on_timeline.and_then(|(timeline, time)| {
            let first = context.project.timeline(timeline)?.video;
            Some((first, time, None))
        });
        let now = (source.asset, source.start, source.end);
        if before.is_some_and(|before| before != now) {
            (thumbnail.button, "its clip").hash(&mut hasher);
        }
    }
    // M6.836: a background between black bars at its left and right (a 4:3 video in a 16:9 menu) was too narrow on an SD
    // disc.
    if hd.is_none()
        && let MenuBackground::Video { asset, .. } = &menu.background
        && let Some(asset) = context.project.assets.get(asset)
        && disccraft_transcode::was_drawn_narrow(
            &asset.media_file(),
            transcode_standard(context.standard),
            context.project.menus_wide(),
        )
    {
        "side bars".hash(&mut hasher);
    }
    // M6.838: a background's first picture was the one before its file's cut.
    if let MenuBackground::Video { asset, .. } = &menu.background
        && let Some(asset) = context.project.assets.get(asset)
        && disccraft_transcode::started_before_its_cut(&asset.media_file())
    {
        "cut start".hash(&mut hasher);
    }
    MOTION_CACHE_VERSION.hash(&mut hasher);
    Some(hasher.finish())
}

/// The video thumbnails of `menu`, each from the clip that plays at its chapter.
fn menu_thumbnails(project: &Project, menu: &Menu) -> Vec<disccraft_project::MenuThumbnail> {
    project.menu_thumbnails(menu, &|video| crate::prepare::video_frames(project, video))
}

/// The videos that play in `menu`: its background's and its motion buttons'.
fn menu_videos<'a>(project: &'a Project, menu: &Menu) -> Vec<&'a disccraft_project::Asset> {
    let background = match &menu.background {
        MenuBackground::Video { asset, .. } => Some(*asset),
        _ => None,
    };
    let buttons = menu_thumbnails(project, menu)
        .into_iter()
        .filter(|thumbnail| !thumbnail.source.still)
        .map(|thumbnail| thumbnail.source.asset);
    background
        .into_iter()
        .chain(buttons)
        .filter_map(|asset| project.assets.get(&asset))
        .collect()
}

/// Changed when the motion menus' encoding changes, so that older plays in a cache are not taken.
const MOTION_CACHE_VERSION: u32 = 1;

/// Keeps an encoded play in the cache (written whole under another name first). A cache that cannot be written
/// only means the next build encodes it again.
fn store_motion_video(path: &Path, marker: &Path, video: &[u8]) {
    let Some(parent) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    let part = path.with_extension(format!("{}.part", crate::prepare::part_number()));
    let written = std::fs::write(&part, video)
        .and_then(|()| std::fs::rename(&part, path))
        .and_then(|()| std::fs::write(marker, b"ok"));
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
}

/// The motion menu `menu` rendered into `cache_dir` (File ▸ Render ▸ Motion Menu, or a build), when it is there and
/// still the menu as it is: its MPEG-2 video. M6.334: the project preview plays it, as Encore's preview plays a motion
/// menu (its motion buttons too) once it is rendered.
#[must_use]
pub fn rendered_motion_menu(
    project: &Project,
    menu: disccraft_project::MenuId,
    cache_dir: &Path,
) -> Option<std::path::PathBuf> {
    let found = project.menu(menu)?;
    if !found.is_motion() {
        return None;
    }
    let context = MenuContext {
        project,
        standard: crate::ifo_standard(project.settings.standard),
        cache_dir,
    };
    let (video, marker) = motion_cache_path(&context, found)?;
    (video.is_file() && marker.is_file()).then_some(video)
}

/// The motion menu `menu` of an HD Blu-ray disc whose menus are encoded with `options`, rendered into `cache_dir`
/// (File ▸ Render ▸ Motion Menu, or a build) and still the menu as it is: its pictures as a transport stream, for the
/// project preview to play (M6.387).
#[must_use]
pub fn rendered_hd_motion_menu(
    project: &Project,
    menu: disccraft_project::MenuId,
    cache_dir: &Path,
    options: &disccraft_transcode::hd::HdOptions,
) -> Option<std::path::PathBuf> {
    let found = project.menu(menu)?;
    if !found.is_motion() {
        return None;
    }
    let context = MenuContext {
        project,
        standard: crate::ifo_standard(project.settings.standard),
        cache_dir,
    };
    let cache = hd_motion_cache(&context, found, options)?;
    cache.is_ready().then_some(cache.stream)
}

/// File ▸ Render ▸ Motion Menu: encodes the motion menus (`only`: one of them) into `cache_dir`, where a build
/// with that cache then takes them. Returns how many were made or found ready.
///
/// # Errors
///
/// As [`encode_motion_menu`].
pub fn render_motion_menus(
    project: &Project,
    cache_dir: &Path,
    only: Option<disccraft_project::MenuId>,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<usize, DvdError> {
    render_motion_menus_with(project, only, progress, &mut |menu| {
        encode_motion_menu(project, menu, cache_dir).map(|_| ())
    })
}

/// [`render_motion_menus`] for an HD Blu-ray disc whose menus are encoded with `options` (M6.387).
///
/// # Errors
///
/// As [`encode_hd_motion_menu`].
pub fn render_hd_motion_menus(
    project: &Project,
    cache_dir: &Path,
    only: Option<disccraft_project::MenuId>,
    options: &disccraft_transcode::hd::HdOptions,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<usize, DvdError> {
    render_motion_menus_with(project, only, progress, &mut |menu| {
        encode_hd_motion_menu(project, menu, cache_dir, options).map(|_| ())
    })
}

/// Encodes the motion menus (`only`: one of them) with `encode`, saying how far it is.
fn render_motion_menus_with(
    project: &Project,
    only: Option<disccraft_project::MenuId>,
    progress: &mut dyn FnMut(&str, f32),
    encode: &mut dyn FnMut(&Menu) -> Result<(), DvdError>,
) -> Result<usize, DvdError> {
    let menus: Vec<&Menu> = project
        .menus
        .values()
        .filter(|menu| menu.is_motion() && only.is_none_or(|id| menu.id == id))
        .collect();
    for (index, menu) in menus.iter().enumerate() {
        crate::prepare::check_stop()?;
        // `as` is exact for the menu counts a project holds.
        progress(&menu.name, index as f32 / menus.len().max(1) as f32);
        encode(menu)?;
        progress(&menu.name, 1.0);
    }
    Ok(menus.len())
}

/// Where a moving menu's pictures come from, and how long it loops.
#[derive(Clone, Copy)]
enum MotionSource<'a> {
    /// The first `seconds` of a video file.
    Video { path: &'a Path, seconds: f64 },
    /// The menu's still picture (with its motion buttons playing), held for the menu's duration or the audio's
    /// length.
    Still { seconds: f64 },
}

fn motion_source<'a>(project: &'a Project, menu: &'a Menu) -> Result<MotionSource<'a>, DvdError> {
    if let MenuBackground::Video { .. } = menu.background {
        let (path, seconds) = video_source(project, menu)?;
        return Ok(MotionSource::Video { path, seconds });
    }
    // The menu's duration: motion buttons have one (15 s by default, as in Encore), and it goes before the audio's
    // length (M6.899).
    if let Some(seconds) = menu.motion_seconds() {
        return Ok(MotionSource::Still {
            seconds: f64::from(seconds.clamp(1, MAX_MENU_SECONDS)),
        });
    }
    let asset = menu_audio_path(project, menu)?;
    let length = disccraft_transcode::probe_audio_seconds(asset)
        .map_err(|err| unsupported_menu(menu, err))?;
    let seconds = length.clamp(1.0, f64::from(MAX_MENU_AUDIO_SECONDS));
    Ok(MotionSource::Still { seconds })
}

fn menu_audio_path<'a>(project: &'a Project, menu: &Menu) -> Result<&'a Path, DvdError> {
    let asset = menu
        .audio
        .and_then(|id| project.assets.get(&id))
        .ok_or_else(|| invalid_menu(menu, "missing menu audio asset"))?;
    Ok(Path::new(asset.path.as_str()))
}

/// The menu audio as 48 kHz 16-bit stereo LPCM, cut or padded with silence to `seconds`.
fn menu_audio(
    context: &MenuContext<'_>,
    menu: &Menu,
    seconds: f64,
) -> Result<Option<LpcmStream>, DvdError> {
    if menu.audio.is_none() {
        return Ok(None);
    }
    let source = menu_audio_path(context.project, menu)?;
    std::fs::create_dir_all(context.cache_dir)
        .map_err(|err| crate::io_error(context.cache_dir, err))?;
    let wav = context
        .cache_dir
        .join(format!("menu-{}-audio.wav", menu.id.0));
    disccraft_transcode::transcode_audio(source, &wav, Some(seconds))
        .map_err(|err| unsupported_menu(menu, err))?;
    let data = std::fs::read(&wav).map_err(|err| crate::io_error(&wav, err))?;
    let stream = parse_wav(&data).map_err(|err| invalid_menu(menu, err))?;
    Ok(Some(stream))
}

/// Resolve the video asset path and duration for a motion menu.
fn video_source<'a>(project: &'a Project, menu: &'a Menu) -> Result<(&'a Path, f64), DvdError> {
    match &menu.background {
        MenuBackground::Video { asset, seconds, .. } => {
            let asset_data = project
                .assets
                .get(asset)
                .ok_or_else(|| invalid_menu(menu, "missing video asset"))?;
            Ok((Path::new(asset_data.path.as_str()), f64::from(*seconds)))
        }
        _ => Err(invalid_menu(menu, "menu is not a motion menu")),
    }
}

/// Convert a duration in seconds to a frame count for the disc standard.
fn frame_count(seconds: f64, standard: Standard) -> Result<u64, DvdError> {
    if !seconds.is_finite() || seconds < 0.0 {
        return Err(invalid("motion menu duration invalid"));
    }

    let rounded = match standard {
        Standard::Ntsc => (seconds * NTSC_FPS_NUM / NTSC_FPS_DEN).round(),
        Standard::Pal => (seconds * PAL_FPS).round(),
    };

    if !rounded.is_finite() {
        return Err(invalid("motion menu frame count out of range"));
    }

    if !(0.0..=100_000.0).contains(&rounded) {
        return Err(invalid("motion menu frame count out of range"));
    }
    let frames = rounded as u64;
    if frames == 0 {
        return Err(invalid("motion menu has no frames"));
    }

    Ok(frames)
}

/// Map the IFO standard to the transcoder standard.
fn transcode_standard(standard: Standard) -> TranscodeStandard {
    match standard {
        Standard::Ntsc => TranscodeStandard::Ntsc,
        Standard::Pal => TranscodeStandard::Pal,
    }
}

/// The settings of one moving menu's PGC.
struct MotionPgc {
    vob_id: u16,
    standard: Standard,
    palette: [u32; 16],
    /// Whether the VOB carries the menu audio stream.
    audio: bool,
    /// Whether it carries a letterbox subpicture stream ([`has_letterbox`]).
    letterbox: bool,
}

/// Build the motion menu PGC and VMGM cell data.
fn build_motion_pgc(
    menu: &Menu,
    nav_menu: &MenuNav,
    settings: &MotionPgc,
    layout: &VobsLayout,
) -> Result<MenuBuild, DvdError> {
    let MotionPgc {
        vob_id,
        standard,
        palette,
        audio,
        letterbox,
    } = *settings;
    if layout.cells.is_empty() {
        return Err(invalid_menu(menu, "missing motion cell layout"));
    }

    let vobu_starts: Vec<u32> = layout.vobus.iter().map(|vobu| vobu.start_sector).collect();
    if vobu_starts.is_empty() {
        return Err(invalid_menu(menu, "missing motion VOBU starts"));
    }

    // One cell and program, or two (intro and loop) when the menu has a loop point.
    let mut cells = Vec::with_capacity(layout.cells.len());
    let mut addresses = Vec::with_capacity(layout.cells.len());
    let mut total = 0u64;
    for (index, cell_layout) in layout.cells.iter().enumerate() {
        let start = u64::from(cell_layout.start_ptm);
        let end = u64::from(cell_layout.end_ptm);
        let duration = end
            .checked_sub(start)
            .ok_or_else(|| invalid_menu(menu, "menu duration underflow"))?;
        total = total.saturating_add(duration);
        cells.push(Cell {
            vob_id,
            cell_id: cell_layout.cell_id,
            stc_discontinuity: index == 0,
            seamless: index != 0,
            still_time: 0,
            playback_time: BcdTime::from_90k(duration, standard),
            first_sector: cell_layout.first_sector,
            last_vobu_start: cell_layout.last_vobu_start,
            last_sector: cell_layout.last_sector,
            command: 0,
        });
        addresses.push(CellAddress {
            vob_id,
            cell_id: cell_layout.cell_id,
            first_sector: cell_layout.first_sector,
            last_sector: cell_layout.last_sector,
        });
    }
    let playback_time = BcdTime::from_90k(total, standard);
    let loop_program = u8::try_from(cells.len()).unwrap_or(1).min(2);

    // Encore's ループ回数: forever (back to itself), once (then the end action), or so many times (a counter in
    // GPRM8). Without an end action, "once" holds the last picture and a count loops forever.
    // The later plays go back with LinkPGN (to program 2 from a loop point, else program 1): the pre commands do not
    // run again, so the count and the viewer's highlighted button stay.
    let loop_back = VmCommand(disccraft_nav::link_pgn(loop_program, 0));
    let mut pre = vm_commands(&nav_menu.pre);
    let mut still = 0;
    let post = match (menu.effective_loops(), nav_menu.post.is_empty()) {
        (disccraft_project::MenuLoops::Once, true) => {
            still = 0xFF;
            Vec::new()
        }
        (disccraft_project::MenuLoops::Once, false) => vm_commands(&nav_menu.post),
        (disccraft_project::MenuLoops::Times(times), false) => {
            let (loop_pre, loop_post) =
                disccraft_nav::counted_loop_to_program(times, loop_program, &nav_menu.post);
            // After the menu's own: its first lines pick the highlighted button.
            pre.extend(vm_commands(&loop_pre));
            vm_commands(&loop_post)
        }
        _ => vec![loop_back],
    };
    if let Some(last) = cells.last_mut() {
        last.still_time = still;
    }
    let programs: Vec<u8> = (1..=u8::try_from(cells.len()).unwrap_or(1)).collect();

    let pgc = Pgc {
        prohibited_ops: nav_menu.prohibited_ops | crate::UOP_TIME_PLAY,
        playback_time,
        audio_streams: u8::from(audio),
        subpicture_streams: 1,
        letterbox_subpictures: letterbox,
        program_entry_cells: programs,
        cells,
        pre,
        post,
        cell_commands: Vec::new(),
        palette,
        ..Pgc::default()
    };

    Ok((
        MenuPgc {
            title_menu: nav_menu.title_menu,
            pgc,
        },
        addresses,
        vobu_starts,
    ))
}

/// Whether a menu also has highlights for its picture letterboxed on a 4:3 television (a second button group and
/// subpicture stream): a 16:9 menu of 18 buttons or fewer, as Encore writes one. Encore turns a 16:9 menu's buttons
/// past 18 into objects; DiscCraft keeps them in one group, and the project check warns.
pub(crate) fn has_letterbox(project: &Project, rendered: &RenderedMenu) -> bool {
    project.menus_wide() && (1..=LETTERBOX_MOST_BUTTONS).contains(&rendered.buttons.len())
}

/// Where line `line` of a 16:9 frame `height` lines tall lies on a 4:3 television's letterboxed picture: three
/// quarters of the way down, under a bar an eighth of the height (60 lines NTSC, 72 PAL), to the nearest line
/// (Encore's letterbox button group: 303 is 287, 322 is 302).
pub(crate) fn letterbox_line(line: u16, height: u16) -> u16 {
    let value = (u32::from(height) / 2 + 3 * u32::from(line) + 2) / 4;
    u16::try_from(value).unwrap_or(u16::MAX)
}

/// Encode the highlight layer as a forced DVD subpicture unit.
fn encode_menu_spu(rendered: &RenderedMenu) -> Result<Vec<u8>, DvdError> {
    let layer = &rendered.highlight;
    let bitmap = Bitmap {
        width: layer.width,
        height: layer.height,
        pixels: layer.pixels.clone(),
    };
    encode_highlight(rendered, bitmap, layer.y)
}

/// Encode the highlight layer squeezed onto the letterboxed picture: each line goes where [`letterbox_line`] puts
/// it, and two lines landing on one keep the highlight of either (a thin frame or underline is not lost).
fn encode_letterbox_spu(rendered: &RenderedMenu) -> Result<Vec<u8>, DvdError> {
    let layer = &rendered.highlight;
    let width = usize::from(layer.width);
    let top = letterbox_line(layer.y, rendered.height);
    let last = layer
        .y
        .saturating_add(layer.height.saturating_sub(1))
        .min(rendered.height.saturating_sub(1));
    let height = letterbox_line(last, rendered.height)
        .saturating_sub(top)
        .saturating_add(1);
    let mut pixels = vec![0u8; width.saturating_mul(usize::from(height))];
    for (row, line) in layer.pixels.chunks_exact(width.max(1)).enumerate() {
        let source = u16::try_from(row).map_or(u16::MAX, |row| layer.y.saturating_add(row));
        if source > last {
            break;
        }
        let at = usize::from(letterbox_line(source, rendered.height).saturating_sub(top));
        let start = at.saturating_mul(width);
        if let Some(target) = pixels.get_mut(start..start.saturating_add(width)) {
            for (out, &value) in target.iter_mut().zip(line) {
                *out = (*out).max(value);
            }
        }
    }
    let bitmap = Bitmap {
        width: layer.width,
        height,
        pixels,
    };
    encode_highlight(rendered, bitmap, top)
}

/// Encode a highlight bitmap whose top line is `y` (its left edge is the layer's) as a forced subpicture unit.
fn encode_highlight(
    rendered: &RenderedMenu,
    mut bitmap: Bitmap,
    y: u16,
) -> Result<Vec<u8>, DvdError> {
    let expected = usize::from(bitmap.width)
        .checked_mul(usize::from(bitmap.height))
        .ok_or_else(|| invalid("highlight size overflow"))?;

    if bitmap.pixels.len() != expected {
        return Err(invalid("highlight pixel count mismatch"));
    }

    // A subpicture covers at most 478 lines (NTSC) / 573 (PAL).
    crate::fit_subpicture(&mut bitmap, y, rendered.height);

    // Outside the selected / activated button, the frame shows in the normal colour (Encore's 標準グループ;
    // contrast 0 by default, so nothing is seen). The layer covers the buttons only, so it is shown where it
    // lies on the screen (the highlight rectangles of the HLI are screen positions).
    let params = SpuParams {
        x: rendered.highlight.x,
        y,
        colors: rendered.normal_entries,
        alpha: rendered.normal_contrasts,
        forced: true,
        stop_delay: None,
    };

    encode_spu(&bitmap, &params).map_err(|err| invalid(&err.to_string()))
}

/// Build highlight information for one menu VOBU; with `letterbox`, a second button group for the letterboxed
/// picture (the same buttons, their lines where [`letterbox_line`] puts them).
fn build_hli(
    menu: &Menu,
    nav_menu: &MenuNav,
    rendered: &RenderedMenu,
    letterbox: bool,
) -> Result<Hli, DvdError> {
    if nav_menu.buttons.len() != rendered.buttons.len() {
        return Err(invalid("button command count mismatch"));
    }

    let buttons = nav_menu
        .buttons
        .iter()
        .zip(rendered.buttons.iter())
        .enumerate()
        .map(|(index, (command, geometry))| {
            let (auto, group) = menu.buttons.get(index).map_or((false, 1), |button| {
                (button.auto_activate, button.highlight_group)
            });
            let own = u8::try_from(index.saturating_add(1)).unwrap_or(1);
            hli_button(*command, geometry, auto, group, own)
        })
        .collect::<Vec<_>>();
    let boxed = if letterbox {
        buttons
            .iter()
            .map(|button| HliButton {
                y1: letterbox_line(button.y1, rendered.height),
                y2: letterbox_line(button.y2, rendered.height),
                ..button.clone()
            })
            .collect()
    } else {
        Vec::new()
    };

    // No forced button: the menu's pre commands highlight its own button or the one a link asked for, and a motion
    // menu's later plays keep the viewer's (SPRM8).
    Ok(Hli {
        start_ptm: 0,
        buttons,
        letterbox: boxed,
        default_button: 0,
        button_offset: menu.button_offset,
        color_sets: rendered.color_sets,
    })
}

/// Convert one rendered button geometry and VM command to HLI.
/// `own` is the button's own number: a route to nowhere (0: a lone button, or "no move" set by hand) stays on the
/// button, as DVD needs a button number there.
fn hli_button(
    command: [u8; 8],
    geometry: &ButtonGeometry,
    auto_action: bool,
    group: u8,
    own: u8,
) -> HliButton {
    let stay = |target: u8| if target == 0 { own } else { target };
    HliButton {
        x1: geometry.x1,
        y1: geometry.y1,
        x2: geometry.x2,
        y2: geometry.y2,
        color_set: group.clamp(1, 3),
        auto_action,
        up: stay(geometry.up),
        down: stay(geometry.down),
        left: stay(geometry.left),
        right: stay(geometry.right),
        command,
    }
}

/// Map the IFO standard to the still-picture encoder standard.
fn still_standard(standard: Standard) -> StillStandard {
    match standard {
        Standard::Ntsc => StillStandard::Ntsc,
        Standard::Pal => StillStandard::Pal,
    }
}

/// Ensure the elementary stream ends with a sequence end code.
fn ensure_sequence_end(data: &mut Vec<u8>) {
    if !data.ends_with(&[0x00, 0x00, 0x01, 0xB7]) {
        data.extend_from_slice(&[0x00, 0x00, 0x01, 0xB7]);
    }
}

/// Write the accumulated menu sectors to `VIDEO_TS.VOB`.
fn write_menu_vob(video_ts: &Path, sink: &MemorySink) -> Result<u64, DvdError> {
    if sink.sectors.is_empty() {
        return Ok(0);
    }

    let mut data = Vec::new();
    for sector in &sink.sectors {
        data.extend_from_slice(sector);
    }

    output::write_file(&video_ts.join("VIDEO_TS.VOB"), &data)
}

/// Convert a menu index to its one-based VOB id.
fn menu_vob_id(index: usize) -> Result<u16, DvdError> {
    let value = index
        .checked_add(1)
        .ok_or_else(|| invalid("menu index overflow"))?;

    u16::try_from(value).map_err(|_| invalid("too many menus"))
}

/// Create an invalid-input error.
fn invalid(msg: &str) -> DvdError {
    DvdError::Invalid(msg.to_string())
}

/// Create an invalid-input error with menu context.
fn invalid_menu(menu: &Menu, message: impl std::fmt::Display) -> DvdError {
    DvdError::Invalid(format!("menu {}: {message}", menu.name))
}

/// Create an unsupported-input error with menu context.
fn unsupported_menu(menu: &Menu, message: impl std::fmt::Display) -> DvdError {
    DvdError::Unsupported(format!("menu {}: {message}", menu.name))
}

/// Create a mux error with menu context.
fn mux_menu_error(menu: &Menu, message: impl std::fmt::Display) -> DvdError {
    DvdError::Mux(format!("menu {}: {message}", menu.name))
}

#[cfg(test)]
mod tests {
    use super::{encode_letterbox_spu, encode_menu_spu, frame_count, letterbox_line};
    use crate::DvdError;
    use disccraft_ifo::Standard;

    #[test]
    fn only_short_unbounded_hd_backgrounds_are_grouped() -> Result<(), Box<dyn std::error::Error>> {
        use disccraft_project::{AssetId, Link, MenuBackground, MenuLoops, Project, Tick};
        let mut project = Project::default();
        let id = project.add_menu(None)?;
        let menu = project.menu_mut(id).ok_or("missing menu")?;
        assert_eq!(super::hd_cycles(true, menu), 1);
        let background = |seconds| MenuBackground::Video {
            asset: AssetId(1),
            seconds,
            layers: None,
        };
        menu.background = background(8);
        assert_eq!(super::hd_cycles(false, menu), 1);
        assert_eq!(super::hd_cycles(true, menu), 4);
        menu.loop_point = Some(Tick(254_016_000_000));
        assert_eq!(super::hd_cycles(true, menu), 1);
        menu.loop_point = None;
        menu.loops = Some(MenuLoops::Times(2));
        assert_eq!(super::hd_cycles(true, menu), 1);
        menu.loops = Some(MenuLoops::Forever);
        menu.end_action = Link::Stop;
        assert_eq!(super::hd_cycles(true, menu), 1);
        menu.end_action = Link::NotSet;
        menu.popup = true;
        assert_eq!(super::hd_cycles(true, menu), 1);
        menu.popup = false;
        menu.background = background(9);
        assert_eq!(super::hd_cycles(true, menu), 1);
        Ok(())
    }

    #[test]
    fn grouped_hd_cycles_round_the_whole_duration() -> Result<(), DvdError> {
        assert_eq!(
            super::hd_cycle_frames(8.0, (24000, 1001), 4)?,
            [192, 192, 191, 192]
        );
        assert_eq!(super::hd_cycle_frames(8.0, (25, 1), 4)?, [200; 4]);
        assert_eq!(super::hd_cycle_frames(8.0, (24000, 1001), 1)?, [192]);
        Ok(())
    }

    #[test]
    fn frame_count_for_standards() -> Result<(), DvdError> {
        assert_eq!(frame_count(10.0, Standard::Ntsc)?, 300);
        assert_eq!(frame_count(10.0, Standard::Pal)?, 250);
        Ok(())
    }

    #[test]
    fn the_normal_colour_is_the_subpicture_colour() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = disccraft_project::Project::default();
        let menu = project.add_menu(None)?;
        project.add_button(menu, "Play".to_owned(), None, disccraft_project::Link::Stop)?;
        let mut menu = project.menu(menu).ok_or("menu")?.clone();
        let mut rendered = disccraft_menu::render_menu(&project, &menu)?;
        let hidden = disccraft_spu::decode_spu(&encode_menu_spu(&rendered)?)?;
        assert_eq!(hidden.params.alpha, [0, 0, 0, 0]);
        // A button down to the frame's last line: the subpicture stops at line 478.
        if let Some(button) = project
            .menu_mut(menu.id)
            .and_then(|m| m.buttons.first_mut())
        {
            button.rect = disccraft_project::Rect {
                x: 100,
                y: 440,
                w: 200,
                h: 40,
            };
        }
        let low = project.menu(menu.id).ok_or("menu")?.clone();
        let low_rendered = disccraft_menu::render_menu(&project, &low)?;
        let low_spu = disccraft_spu::decode_spu(&encode_menu_spu(&low_rendered)?)?;
        assert_eq!(
            u32::from(low_spu.params.y) + u32::from(low_spu.bitmap.height),
            478
        );
        // The subpicture lies over the buttons, where the highlight layer is.
        assert_ne!((rendered.highlight.x, rendered.highlight.y), (0, 0));
        assert_eq!(
            (hidden.params.x, hidden.params.y),
            (rendered.highlight.x, rendered.highlight.y)
        );
        let mut set = menu.color_set_or_default();
        set.normal = disccraft_project::NormalColor {
            color: [9, 9, 9],
            opacity: 60,
        };
        menu.color_set = Some(set);
        rendered = disccraft_menu::render_menu(&project, &menu)?;
        let shown = disccraft_spu::decode_spu(&encode_menu_spu(&rendered)?)?;
        assert_eq!(shown.params.colors[1], disccraft_menu::NORMAL_PALETTE_ENTRY);
        assert_eq!(shown.params.alpha, [0, 9, 0, 0]);
        Ok(())
    }

    /// Encore's letterbox button group (a 16:9 NTSC menu): lines 303 / 312 / 322 / 410 / 417 are 287 / 294 / 302 /
    /// 368 / 373; a PAL frame's bar is 72 lines.
    #[test]
    fn letterbox_lines_are_encores() {
        let lines = [303, 312, 322, 410, 417].map(|line| letterbox_line(line, 480));
        assert_eq!(lines, [287, 294, 302, 368, 373]);
        assert_eq!(letterbox_line(0, 576), 72);
        assert_eq!(letterbox_line(575, 576), 503);
    }

    /// The letterbox subpicture is the highlight squeezed to three quarters of its height under the bar, and no
    /// highlighted line of it is lost (two lines landing on one keep either's pixels).
    #[test]
    fn the_letterbox_highlight_is_squeezed_without_losing_lines()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut project = disccraft_project::Project::default();
        let id = project.add_menu(None)?;
        for _ in 0..3 {
            project.add_button(id, "Play".to_owned(), None, disccraft_project::Link::Stop)?;
        }
        project.menu_mut(id).ok_or("menu")?.widescreen = true;
        let menu = project.menu(id).ok_or("menu")?.clone();
        let rendered = disccraft_menu::render_menu(&project, &menu)?;
        let wide = disccraft_spu::decode_spu(&encode_menu_spu(&rendered)?)?;
        let boxed = disccraft_spu::decode_spu(&encode_letterbox_spu(&rendered)?)?;
        let layer = &rendered.highlight;
        assert_eq!(boxed.params.x, wide.params.x);
        assert_eq!(boxed.params.y, letterbox_line(layer.y, rendered.height));
        let last = layer.y + layer.height - 1;
        assert_eq!(
            boxed.bitmap.height,
            letterbox_line(last, rendered.height) - boxed.params.y + 1
        );
        // Every line of the highlight with a pixel on it has its pixels on its letterbox line.
        let width = usize::from(layer.width);
        for (row, line) in wide.bitmap.pixels.chunks_exact(width).enumerate() {
            let source = layer.y + u16::try_from(row)?;
            let at = usize::from(letterbox_line(source, rendered.height) - boxed.params.y);
            let target = boxed
                .bitmap
                .pixels
                .get(at * width..(at + 1) * width)
                .ok_or("row")?;
            for (x, &value) in line.iter().enumerate() {
                if value != 0 {
                    assert_ne!(target.get(x), Some(&0), "line {source} x {x}");
                }
            }
        }
        Ok(())
    }
}
