use std::path::{Path, PathBuf};
use std::slice;

use disccraft_bdmv::mobj::NavCommand;
use disccraft_bdmv::mpls;
use disccraft_bdmv::{Stream, StreamCoding};
use disccraft_m2tsmux::{
    AUDIO_PID, EsInput, EsUnit, IG_PID, M2tsLayout, StreamKind, VIDEO_PID, bd_lpcm_units,
};
use disccraft_menu::{
    ButtonGeometry, HighlightLayer, MenuPictures, RenderedMenu, render_disc_menu,
};
use disccraft_mpeg2venc::{Standard, StillOptions, encode_still, rgb_to_frame420};
use disccraft_pgs::ig::{
    CompositionState, IgButton, IgObject, IgPage, InteractiveComposition, display_set_as,
    display_set_paletted,
};
use disccraft_pgs::{PaletteEntry, TimedSegment, entry_to_rgba, rgba_to_entry};
use disccraft_project::{Link, Menu, MenuLoops, Project, VideoStandard, opacity_to_alpha};
use disccraft_psmux::es::{PictureType, VideoStream, parse_video};

use crate::clip;
use crate::pieces::{Drawn, Rect, lay_out};
use crate::{BdError, frame_rate, invalid, io_error};

/// Where a menu clip's video starts (27 MHz): 600 s, as Encore's clips do (M6.627; 0.3 s before).
const START_DTS_27MHZ: i64 = 16_200_000_000;
const SEQUENCE_END: [u8; 4] = [0x00, 0x00, 0x01, 0xB7];
/// PlayItem still mode: none (the playlist ends after its last picture).
const STILL_MODE_NONE: u8 = 0;
const STILL_MODE_HOLD: u8 = 2;
/// PlayItem still mode: hold for `still_time` seconds, then end.
const STILL_MODE_TIME: u8 = 1;

/// Directories used while writing one menu clip.
pub(crate) struct MenuDirs<'a> {
    /// `BDMV/STREAM` directory.
    pub(crate) stream: &'a Path,
    /// `BDMV/CLIPINF` directory.
    pub(crate) clipinf: &'a Path,
    /// `BDMV/PLAYLIST` directory.
    pub(crate) playlist: &'a Path,
}

/// One menu to write as a still-video clip with an IG stream.
pub(crate) struct MenuClip<'a> {
    /// Project menu.
    pub(crate) menu: &'a Menu,
    /// Clip and playlist number.
    pub(crate) number: u16,
    /// HDMV commands for each button.
    pub(crate) commands: &'a [Vec<NavCommand>],
    /// The menu's pages built as one composition (M10.26): then `menu` is the first page with nothing over its
    /// background (the clip's picture), and the IG has every page.
    pub(crate) pages: Option<&'a MenuPagesClip<'a>>,
}

/// The pages of a menu built as one composition (M10.26, see `crate::pages`): each page's menu and its buttons'
/// commands, the first page first, and the commands of the auto-action button on page 0 that turns to the page
/// asked for.
pub(crate) struct MenuPagesClip<'a> {
    /// The pages.
    pub(crate) pages: Vec<(&'a Menu, &'a [Vec<NavCommand>])>,
    /// Page 0's button's commands.
    pub(crate) dispatcher: Vec<NavCommand>,
}

/// The first id of the buttons on a page of a composition that show the page's picture outside its buttons (M10.26,
/// M10.28: in pieces that do not overlap the buttons, up to the last id a button can have, 0x1FDF). They cannot be
/// selected (no button leads to them, they have no number).
pub const PAGE_PICTURE_BUTTON: u16 = 0x1F00;
/// The last id a button can have.
const LAST_BUTTON_ID: u16 = 0x1FDF;

/// The menu `menu` with nothing over its background (no texts, pictures or buttons shown): the picture of the clip of
/// a menu whose pages are one composition (M10.26).
pub(crate) fn background_only(menu: &Menu) -> Menu {
    let mut background = menu.clone();
    background.texts.clear();
    background.graphics.clear();
    // A PSD shown by page: only the layers its pages share (M10.27).
    if background.psd_page.is_some() {
        background.psd_page = Some(disccraft_project::NO_PSD_PAGE);
    }
    for button in &mut background.buttons {
        button.hidden = true;
    }
    background
}

/// Write a menu clip and return the total number of bytes written.
///
/// # Errors
///
/// Returns [`BdError`] if rendering, encoding, muxing, or writing fails.
pub(crate) fn write_menu_clip(
    project: &Project,
    menu_clip: &MenuClip<'_>,
    dirs: &MenuDirs<'_>,
    cache_dir: &Path,
) -> Result<u64, BdError> {
    if menu_clip.menu.is_motion() {
        return write_motion_menu_clip(project, menu_clip, dirs, cache_dir);
    }
    let rendered = render_with_thumbnails(project, menu_clip.menu)?;
    let video = prepare_video(project, &rendered)?;
    let ig_units = build_ig_units(project, &rendered, menu_clip, video.pts_90k)?;
    let streams = menu_streams(project);

    let inputs = mux_inputs(
        (project.settings.bd_codec, project.settings.bd_video),
        (video.data, video.pts_90k, video.dts_90k),
        ig_units,
    );
    let m2ts_path = stream_path(dirs, menu_clip.number);
    let (layout, m2ts_bytes) = clip::write_m2ts(&m2ts_path, &inputs)?;

    let clpi_bytes = write_menu_clpi(
        dirs,
        menu_clip.number,
        &layout,
        &streams,
        video.presentation_start,
        video.presentation_end,
    )?;
    let (still_mode, still_time) = still_play(menu_clip.menu.hold_seconds());
    let play = MenuPlay {
        in_time: video.presentation_start,
        out_time: video.presentation_end,
        still_mode,
        still_time,
        loop_mark: None,
        uo_mask: menu_uo_mask(project, menu_clip.menu),
    };
    let playlist_bytes = write_menu_playlist(dirs, menu_clip.number, streams, &play)?;

    add_bytes(add_bytes(m2ts_bytes, clpi_bytes)?, playlist_bytes)
}

/// Write a motion menu clip (a video background, menu audio or motion buttons): one play of the menu with its
/// audio, the IG display set at its start and again at its loop point (for a player that starts playing there),
/// and a playlist with a mark at the loop point. The menu's movie object plays it again (`nav::MenuMotion`).
fn write_motion_menu_clip(
    project: &Project,
    menu_clip: &MenuClip<'_>,
    dirs: &MenuDirs<'_>,
    cache_dir: &Path,
) -> Result<u64, BdError> {
    let menu = menu_clip.menu;
    let (choice, video) = (project.settings.bd_codec, project.settings.bd_video);
    if let Some(options) = crate::hd::options(choice, video, crate::hd::menu_rates(choice, video)) {
        return write_hd_motion_menu_clip(project, menu_clip, (dirs, cache_dir), &options);
    }
    let motion = disccraft_dvd::encode_motion_menu(project, menu, cache_dir)
        .map_err(|error| BdError::Prepare(error.to_string()))?;
    let parsed = parse_video(&motion.video, START_DTS_27MHZ).map_err(video_error)?;
    let start = parsed
        .pictures
        .iter()
        .map(|picture| picture.pts)
        .min()
        .ok_or_else(|| invalid("motion menu has no pictures"))?;
    let end = clip::video_end(&parsed)?;
    let start_90k = clip::to_90k(start)?;
    let loop_pts = motion.loop_start.and_then(|loop_start| {
        let target = start.checked_add(loop_start)?;
        loop_picture(&parsed, start, target)
    });

    let mut ig_units = build_ig_units(project, &motion.first, menu_clip, start_90k)?;
    if let Some(pts) = loop_pts {
        ig_units.extend(build_ig_units_as(
            project,
            &motion.first,
            menu_clip,
            clip::to_90k(pts)?,
            CompositionState::AcquisitionPoint,
        )?);
    }

    let mut streams = menu_streams(project);
    let mut inputs = vec![EsInput {
        pid: VIDEO_PID,
        kind: StreamKind::Mpeg2Video,
        units: clip::picture_units(&parsed, &motion.video)?,
    }];
    if let Some(audio) = &motion.audio {
        let units = bd_lpcm_units(&audio.data, audio.channels, start_90k).map_err(video_error)?;
        inputs.push(EsInput {
            pid: AUDIO_PID,
            kind: StreamKind::Lpcm,
            units,
        });
        streams.audio = Some(Stream {
            pid: AUDIO_PID,
            coding: clip::lpcm_coding(audio, None)?,
        });
    }
    inputs.push(EsInput {
        pid: IG_PID,
        kind: StreamKind::Igs,
        units: ig_units,
    });

    let m2ts_path = stream_path(dirs, menu_clip.number);
    let (layout, m2ts_bytes) = clip::write_m2ts(&m2ts_path, &inputs)?;
    let in_time = clip::to_45k(start)?;
    let out_time = clip::to_45k(end)?;
    let clpi_bytes = write_menu_clpi(dirs, menu_clip.number, &layout, &streams, in_time, out_time)?;
    // Played once without an end action, the last picture stays (as on DVD).
    let hold = menu.effective_loops() == MenuLoops::Once && menu.end_action == Link::NotSet;
    let play = MenuPlay {
        in_time,
        out_time,
        still_mode: if hold {
            STILL_MODE_HOLD
        } else {
            STILL_MODE_NONE
        },
        still_time: 0,
        loop_mark: loop_mark(menu, loop_pts.map(clip::to_45k).transpose()?, in_time),
        uo_mask: menu_uo_mask(project, menu),
    };
    let playlist_bytes = write_menu_playlist(dirs, menu_clip.number, streams, &play)?;

    add_bytes(add_bytes(m2ts_bytes, clpi_bytes)?, playlist_bytes)
}

/// An HD Blu-ray disc's motion menu: one play as H.264 of the disc's HD format (each frame drawn at the HD size),
/// laid out as the SD one: the IG display set at its start and again at the IDR picture at or before its loop point,
/// its audio, and a playlist with a mark there.
fn write_hd_motion_menu_clip(
    project: &Project,
    menu_clip: &MenuClip<'_>,
    (dirs, cache_dir): (&MenuDirs<'_>, &Path),
    options: &disccraft_transcode::hd::HdOptions,
) -> Result<u64, BdError> {
    let menu = menu_clip.menu;
    let motion = disccraft_dvd::encode_hd_motion_menu(project, menu, cache_dir, options)
        .map_err(|error| BdError::Prepare(error.to_string()))?;
    let start_90k = clip::to_90k(START_DTS_27MHZ)?;
    let start = i64::try_from(start_90k).map_err(|_| invalid("start too large"))?;
    let at = |time: i64| {
        start
            .checked_add(time)
            .and_then(|value| u64::try_from(value).ok())
            .ok_or_else(|| invalid("motion menu time stamp out of range"))
    };
    let mut units = Vec::with_capacity(motion.units.len());
    for unit in &motion.units {
        let begin = usize::try_from(unit.offset).map_err(|_| invalid("unit offset too large"))?;
        let end = begin
            .checked_add(usize::try_from(unit.len).map_err(|_| invalid("unit too large"))?)
            .ok_or_else(|| invalid("unit range overflow"))?;
        units.push(EsUnit {
            pts: at(unit.pts)?,
            dts: at(unit.dts)?,
            data: motion
                .data
                .get(begin..end)
                .ok_or_else(|| invalid("unit outside its stream"))?
                .to_vec(),
            random_access: unit.keyframe,
        });
    }
    if let Some(hrd) = units
        .first()
        .and_then(|first| crate::hd::menu_hrd(options.codec, &first.data, &motion.units))
    {
        for (number, unit) in units.iter_mut().enumerate() {
            if let Some(data) = hrd.write(number, &unit.data) {
                unit.data = data;
            }
        }
    }
    let frame = i64::from(options.fps_den)
        .saturating_mul(90_000)
        .checked_div(i64::from(options.fps_num.max(1)))
        .unwrap_or(3003);
    let last = motion
        .units
        .iter()
        .map(|unit| unit.pts)
        .max()
        .ok_or_else(|| invalid("motion menu has no pictures"))?;
    let end_90k = at(last.saturating_add(frame))?;
    // The IDR picture at or before the loop point: where a player can start decoding the later plays. `None` when that
    // is the first one.
    let loop_90k = motion
        .loop_start
        .and_then(|target| {
            motion
                .units
                .iter()
                .filter(|unit| unit.keyframe && unit.pts <= target)
                .map(|unit| unit.pts)
                .max()
                .filter(|pts| *pts > 0)
        })
        .map(at)
        .transpose()?;

    let mut ig_units = build_ig_units(project, &motion.first, menu_clip, start_90k)?;
    if let Some(pts) = loop_90k {
        ig_units.extend(build_ig_units_as(
            project,
            &motion.first,
            menu_clip,
            pts,
            CompositionState::AcquisitionPoint,
        )?);
    }
    let mut streams = menu_streams(project);
    let mut inputs = vec![EsInput {
        pid: VIDEO_PID,
        kind: crate::hd::kind(project.settings.bd_codec, project.settings.bd_video),
        units,
    }];
    if let Some(audio) = &motion.audio {
        let units = bd_lpcm_units(&audio.data, audio.channels, start_90k).map_err(video_error)?;
        inputs.push(EsInput {
            pid: AUDIO_PID,
            kind: StreamKind::Lpcm,
            units,
        });
        streams.audio = Some(Stream {
            pid: AUDIO_PID,
            coding: clip::lpcm_coding(audio, None)?,
        });
    }
    inputs.push(EsInput {
        pid: IG_PID,
        kind: StreamKind::Igs,
        units: ig_units,
    });

    let m2ts_path = stream_path(dirs, menu_clip.number);
    let (layout, m2ts_bytes) = clip::write_m2ts(&m2ts_path, &inputs)?;
    let to_45k = |time: u64| u32::try_from(time / 2).map_err(|_| invalid("time too large"));
    let in_time = to_45k(start_90k)?;
    let out_time = to_45k(end_90k)?;
    let clpi_bytes = write_menu_clpi(dirs, menu_clip.number, &layout, &streams, in_time, out_time)?;
    // Played once without an end action, the last picture stays (as on DVD).
    let hold = menu.effective_loops() == MenuLoops::Once && menu.end_action == Link::NotSet;
    let play = MenuPlay {
        in_time,
        out_time,
        still_mode: if hold {
            STILL_MODE_HOLD
        } else {
            STILL_MODE_NONE
        },
        still_time: 0,
        loop_mark: loop_mark(menu, loop_90k.map(to_45k).transpose()?, in_time),
        uo_mask: menu_uo_mask(project, menu),
    };
    let playlist_bytes = write_menu_playlist(dirs, menu_clip.number, streams, &play)?;

    add_bytes(add_bytes(m2ts_bytes, clpi_bytes)?, playlist_bytes)
}

/// The playlist mark a motion menu's later plays start from (45 kHz): the picture found for its loop point, or with none
/// after the first one the menu's start (M6.804: the menu's movie object goes to the second mark of every menu with a
/// loop point, and a loop point in the first half second of a standard-definition menu left it without one).
fn loop_mark(menu: &Menu, found: Option<u32>, start: u32) -> Option<u32> {
    menu.effective_loop_point().map(|_| found.unwrap_or(start))
}

/// Where a motion menu's later plays start (27 MHz), the picture at its loop point being at `target`: the GOP start
/// there (M6.804: the encoder starts one on it), or the last one before, where a player can start decoding. `None`:
/// from the first picture.
fn loop_picture(video: &VideoStream, start: i64, target: i64) -> Option<i64> {
    video
        .pictures
        .iter()
        .filter(|picture| {
            matches!(picture.kind, PictureType::I) && picture.gop_start && picture.pts <= target
        })
        .map(|picture| picture.pts)
        .max()
        .filter(|pts| *pts > start)
}

struct VideoPrepared {
    data: Vec<u8>,
    pts_90k: u64,
    dts_90k: u64,
    presentation_start: u32,
    presentation_end: u32,
}

struct MenuStreams {
    video: Stream,
    /// The menu audio of a motion menu.
    audio: Option<Stream>,
    ig: Stream,
}

/// How a menu's playlist plays its clip.
struct MenuPlay {
    in_time: u32,
    out_time: u32,
    still_mode: u8,
    still_time: u16,
    /// A motion menu's loop point (45 kHz): the playlist's mark 1, where its later plays start.
    loop_mark: Option<u32>,
    /// The user operations prohibited while the menu is shown (the menu's and the disc's).
    uo_mask: u64,
}

struct ObjectIds {
    selected: u16,
    activated: u16,
}

fn prepare_video(project: &Project, rendered: &RenderedMenu) -> Result<VideoPrepared, BdError> {
    let (choice, video) = (project.settings.bd_codec, project.settings.bd_video);
    if let Some(options) = crate::hd::options(choice, video, crate::hd::menu_rates(choice, video)) {
        return prepare_hd_video(rendered, &options);
    }
    let frame =
        rgb_to_frame420(rendered.width, rendered.height, &rendered.rgb).map_err(video_error)?;
    let options = StillOptions {
        standard: standard(project.settings.standard),
        wide: project.menus_wide(),
        ..StillOptions::default()
    };
    let mut data = encode_still(&frame, &options).map_err(video_error)?;
    append_sequence_end(&mut data);

    let (pts, dts, duration) = parse_timestamps(&data)?;
    let pts_90k = clip::to_90k(pts)?;
    let dts_90k = clip::to_90k(dts)?;
    let presentation_start = clip::to_45k(pts)?;
    let presentation_end = clip::to_45k(checked_add_i64(pts, duration)?)?;

    Ok(VideoPrepared {
        data,
        pts_90k,
        dts_90k,
        presentation_start,
        presentation_end,
    })
}

/// An HD menu's still: one H.264 IDR picture (for 1080i one MPEG-2 I picture) at the menu clip's start, lasting one
/// frame (the play item holds it).
fn prepare_hd_video(
    rendered: &RenderedMenu,
    options: &disccraft_transcode::hd::HdOptions,
) -> Result<VideoPrepared, BdError> {
    let (fps_num, fps_den) = (options.fps_num, options.fps_den);
    let options = disccraft_transcode::hd::HdOptions {
        width: u32::from(rendered.width),
        height: u32::from(rendered.height),
        ..options.clone()
    };
    let mut data = disccraft_transcode::hd::encode_h264_still(&rendered.rgb, &options)
        .map_err(|error| BdError::Unsupported(format!("HD menu: {error}")))?;
    let picture = disccraft_transcode::hd::AccessUnit {
        offset: 0,
        len: u32::try_from(data.len()).map_err(|_| invalid("HD menu too large"))?,
        pts: 0,
        dts: 0,
        keyframe: true,
    };
    if let Some(said) =
        crate::hd::menu_hrd(options.codec, &data, &[picture]).and_then(|hrd| hrd.write(0, &data))
    {
        data = said;
    }
    match options.codec {
        // End of sequence (NAL unit type 10): the still is shown at once instead of waiting for more pictures, as
        // an MPEG-2 still ends with a sequence end code.
        disccraft_transcode::hd::HdCodec::H264 => data.extend_from_slice(&H264_END_OF_SEQUENCE),
        disccraft_transcode::hd::HdCodec::Mpeg2 => append_sequence_end(&mut data),
        // A menu is never HEVC (M12.43).
        disccraft_transcode::hd::HdCodec::Hevc => {}
    }
    let start = START_DTS_27MHZ;
    let frame = i64::from(fps_den)
        .saturating_mul(27_000_000)
        .checked_div(i64::from(fps_num.max(1)))
        .unwrap_or(1_126_125);
    Ok(VideoPrepared {
        data,
        pts_90k: clip::to_90k(start)?,
        dts_90k: clip::to_90k(start)?,
        presentation_start: clip::to_45k(start)?,
        presentation_end: clip::to_45k(checked_add_i64(start, frame)?)?,
    })
}

/// An H.264 end-of-sequence NAL unit.
const H264_END_OF_SEQUENCE: [u8; 4] = [0, 0, 1, 0x0A];

fn parse_timestamps(data: &[u8]) -> Result<(i64, i64, i64), BdError> {
    let parsed = parse_video(data, START_DTS_27MHZ).map_err(video_error)?;
    let picture = parsed
        .pictures
        .first()
        .ok_or_else(|| invalid("video has no pictures"))?;

    Ok((picture.pts, picture.dts, picture.duration))
}

fn append_sequence_end(data: &mut Vec<u8>) {
    if !data.ends_with(&SEQUENCE_END) {
        data.extend_from_slice(&SEQUENCE_END);
    }
}

fn standard(value: VideoStandard) -> Standard {
    match value {
        VideoStandard::Ntsc => Standard::Ntsc,
        VideoStandard::Pal => Standard::Pal,
    }
}

fn menu_streams(project: &Project) -> MenuStreams {
    MenuStreams {
        video: Stream {
            pid: VIDEO_PID,
            coding: menu_video_coding(project),
        },
        audio: None,
        ig: Stream {
            pid: IG_PID,
            coding: StreamCoding::Igs {
                language: menu_language(project),
            },
        },
    }
}

/// The language the menus' and pop-ups' IG streams are named with (M6.626): the disc's language (the one audio
/// without its own is named with: the project's, else the display language the build is told, M13.8). Encore names
/// them with its own language (`eng` from a tester's English Encore, `jpn` from the Japanese one here), where
/// DiscCraft wrote `und`. `und` when there is none.
pub(crate) fn menu_language(project: &Project) -> [u8; 3] {
    let language = project
        .settings
        .audio_language
        .as_deref()
        .and_then(disccraft_bdmv::iso639_1)
        .and_then(|code| <[u8; 2]>::try_from(code.as_bytes()).ok());
    disccraft_bdmv::iso639_2(language)
}

/// A menu clip's video coding: SD MPEG-2, or the disc's HD format's (H.264, or MPEG-2 for 1080i).
fn menu_video_coding(project: &Project) -> StreamCoding {
    crate::hd::coding(project.settings.bd_codec, project.settings.bd_video)
        .unwrap_or_else(|| clip::video_coding(&project.settings, project.menus_wide()))
}

/// The frame rate code of the menus' video, which their interactive graphics name too and are timed by (M6.895: they
/// named 29.97 or 25, the disc's standard, over 23.976, 24, 50 and 59.94 HD video as well).
fn menu_frame_rate(project: &Project) -> u8 {
    match menu_video_coding(project) {
        StreamCoding::Mpeg2Video { frame_rate, .. }
        | StreamCoding::H264Video { frame_rate, .. } => frame_rate,
        _ => frame_rate(project.settings.standard),
    }
}

fn mux_inputs(
    (choice, video): (disccraft_project::BdCodec, disccraft_project::BdVideo),
    (video_data, pts, dts): (Vec<u8>, u64, u64),
    ig_units: Vec<EsUnit>,
) -> Vec<EsInput> {
    vec![
        EsInput {
            pid: VIDEO_PID,
            kind: if video.hd().is_some() {
                crate::hd::kind(choice, video)
            } else {
                StreamKind::Mpeg2Video
            },
            units: vec![EsUnit {
                pts,
                dts,
                data: video_data,
                random_access: true,
            }],
        },
        EsInput {
            pid: IG_PID,
            kind: StreamKind::Igs,
            units: ig_units,
        },
    ]
}

fn write_menu_clpi(
    dirs: &MenuDirs<'_>,
    number: u16,
    layout: &M2tsLayout,
    streams: &MenuStreams,
    presentation_start: u32,
    presentation_end: u32,
) -> Result<u64, BdError> {
    let path = clipinf_path(dirs, number);
    let others: Vec<Stream> = streams
        .audio
        .iter()
        .chain(slice::from_ref(&streams.ig))
        .copied()
        .collect();
    let info = clip::build_clip_info(
        layout,
        &streams.video,
        &others,
        presentation_start,
        presentation_end,
    )?;
    clip::write_clpi(&path, &info)
}

/// The UO mask of a menu's playlist: the menu's and the disc's prohibited operations.
fn menu_uo_mask(project: &Project, menu: &Menu) -> u64 {
    crate::uo::uo_mask(&[&menu.prohibited_ops, &project.settings.prohibited_ops])
}

/// A still menu's still mode: `hold` is how long the still stays before the playlist ends (the menu's end action
/// follows); `None` holds it.
fn still_play(hold: Option<u32>) -> (u8, u16) {
    match hold {
        Some(seconds) => (
            STILL_MODE_TIME,
            u16::try_from(seconds.max(1)).unwrap_or(u16::MAX),
        ),
        None => (STILL_MODE_HOLD, 0),
    }
}

fn write_menu_playlist(
    dirs: &MenuDirs<'_>,
    number: u16,
    streams: MenuStreams,
    play: &MenuPlay,
) -> Result<u64, BdError> {
    let path = playlist_path(dirs, number);
    let mut playlist = menu_playlist(number, streams, play)?;
    playlist.uo_mask = play.uo_mask;
    let bytes = mpls::write_mpls(&playlist).map_err(bdmv_error)?;
    write_bytes(&path, &bytes)
}

fn menu_playlist(
    number: u16,
    streams: MenuStreams,
    play: &MenuPlay,
) -> Result<mpls::PlayList, BdError> {
    let play_item = mpls::PlayItem {
        connection: Default::default(),
        clip: clip::clip_name(number)?,
        in_time: play.in_time,
        out_time: play.out_time,
        streams: mpls::StnTable {
            ig_sub_path: None,
            video: vec![streams.video],
            audio: streams.audio.into_iter().collect(),
            pg: Vec::new(),
            ig: vec![streams.ig],
        },
        still_mode: play.still_mode,
        still_time: play.still_time,
    };
    let marks = std::iter::once(play.in_time)
        .chain(play.loop_mark)
        .map(|time| mpls::PlayListMark { play_item: 0, time })
        .collect();

    Ok(mpls::PlayList {
        sub_paths: Vec::new(),
        items: vec![play_item],
        marks,
        uo_mask: 0,
        playback: mpls::Playback::Sequential,
    })
}

fn stream_path(dirs: &MenuDirs<'_>, number: u16) -> PathBuf {
    dirs.stream.join(format!("{number:05}.m2ts"))
}

fn clipinf_path(dirs: &MenuDirs<'_>, number: u16) -> PathBuf {
    dirs.clipinf.join(format!("{number:05}.clpi"))
}

fn playlist_path(dirs: &MenuDirs<'_>, number: u16) -> PathBuf {
    dirs.playlist.join(format!("{number:05}.mpls"))
}

pub(crate) fn build_ig_units(
    project: &Project,
    rendered: &RenderedMenu,
    menu_clip: &MenuClip<'_>,
    pts: u64,
) -> Result<Vec<EsUnit>, BdError> {
    build_ig_units_as(
        project,
        rendered,
        menu_clip,
        pts,
        CompositionState::EpochStart,
    )
}

/// The menu's IG display set at `pts` with the given composition state.
fn build_ig_units_as(
    project: &Project,
    rendered: &RenderedMenu,
    menu_clip: &MenuClip<'_>,
    pts: u64,
    state: CompositionState,
) -> Result<Vec<EsUnit>, BdError> {
    if let Some(pages) = menu_clip.pages {
        return pages_ig_units(project, pages, pts, state);
    }
    let (page, palette, objects) = page_parts(project, rendered, menu_clip)?;
    let composition = InteractiveComposition {
        width: rendered.width,
        height: rendered.height,
        frame_rate_id: menu_frame_rate(project),
        number: 0,
        popup: false,
        out_of_mux: false,
        pages: vec![page],
    };
    let segments =
        display_set_as(&composition, &palette, &objects, pts, state).map_err(video_error)?;
    segments.into_iter().map(segment_unit).collect()
}

/// One menu's IG page (id 0, palette 0), its palette and its objects (ids from 0).
fn page_parts(
    project: &Project,
    rendered: &RenderedMenu,
    menu_clip: &MenuClip<'_>,
) -> Result<(IgPage, Vec<PaletteEntry>, Vec<IgObject>), BdError> {
    let count = menu_clip.commands.len();
    let colours = IgColours::new(menu_clip.menu, &rendered.highlight);
    let mut palette = colours.palette(menu_clip.menu, rendered.height);
    let layers = ColourLayers::new(menu_clip.menu, (count, rendered.height), colours.next_id());
    palette.extend(layers.entries.iter().copied());
    let own = button_highlights(project, menu_clip.menu, count)?;
    let mut objects = build_objects(rendered, (menu_clip.menu, &own), count, &colours)?;
    layers.paint(
        &mut objects,
        rendered,
        |index| object_ids(index).map(|ids| ids.selected),
        1,
    )?;
    layers.paint(
        &mut objects,
        rendered,
        |index| object_ids(index).map(|ids| ids.activated),
        2,
    )?;
    let normal = normal_shown(menu_clip.menu) || layers.any_normal();
    if normal {
        objects.extend(build_normal_objects(rendered, &own, count, &colours)?);
        layers.paint(
            &mut objects,
            rendered,
            |index| normal_object_id(index, count),
            0,
        )?;
    }
    let composition = build_composition(project, rendered, menu_clip, normal)?;
    let page = composition
        .pages
        .into_iter()
        .next()
        .ok_or_else(|| invalid("menu has no page"))?;
    Ok((page, palette, objects))
}

/// The IG display set of a menu whose pages are one composition (M10.26), at `pts`: [`pages_composition`] with page 0
/// turning to the page the movie object asks for.
fn pages_ig_units(
    project: &Project,
    clip: &MenuPagesClip<'_>,
    pts: u64,
    state: CompositionState,
) -> Result<Vec<EsUnit>, BdError> {
    let (composition, palettes, objects) =
        pages_composition(project, &clip.pages, Some(&clip.dispatcher))?;
    // Its objects must be decoded before the menu's first picture (M10.28); `crate::pages` keeps to that.
    if disccraft_pgs::ig::display_set_lead(&composition, &objects, state) >= pts {
        return Err(invalid("the menu's pages are too large to show in time"));
    }
    paletted_units(&composition, &palettes, &objects, pts, state)
}

/// The IG stream of a pop-up menu (its pages, the first first, each with its buttons' commands), for a clip of its own
/// that starts at `start`, and its stream entry: [`pages_composition`] without a page 0 of its own (GitHub issue #13: a
/// pop-up's pages turn over the playing title). The composition is out of the multiplex (M6.585, as Encore writes a
/// pop-up): the player reads the clip before the title plays, so the pop-up is there wherever the title is entered
/// (a chapter, a resume), which a display set multiplexed at the title clip's start was not. It comes at `start`, or
/// as many frames later as its objects take to decode.
pub(crate) fn popup_ig_units(
    project: &Project,
    pages: &[(&Menu, &[Vec<NavCommand>])],
    start: u64,
) -> Result<(Vec<EsUnit>, Stream), BdError> {
    let (mut composition, palettes, objects) = pages_composition(project, pages, None)?;
    composition.out_of_mux = true;
    let state = CompositionState::EpochStart;
    let lead = disccraft_pgs::ig::display_set_lead(&composition, &objects, state);
    let frame = disccraft_pgs::ig::frame_ticks(composition.frame_rate_id);
    let pts = if lead < start {
        start
    } else {
        lead.checked_sub(start)
            .map(|late| late / frame + 1)
            .and_then(|frames| frames.checked_mul(frame))
            .and_then(|later| start.checked_add(later))
            .ok_or_else(|| invalid("the pop-up menu is too large"))?
    };
    let units = paletted_units(&composition, &palettes, &objects, pts, state)?;
    Ok((units, menu_streams(project).ig))
}

/// The display set of a composition whose pages name palettes of their own.
fn paletted_units(
    composition: &InteractiveComposition,
    palettes: &[(u8, Vec<PaletteEntry>)],
    objects: &[IgObject],
    pts: u64,
    state: CompositionState,
) -> Result<Vec<EsUnit>, BdError> {
    let palettes: Vec<(u8, &[PaletteEntry])> = palettes
        .iter()
        .map(|(id, entries)| (*id, entries.as_slice()))
        .collect();
    let segments =
        display_set_paletted(composition, &palettes, objects, pts, state).map_err(video_error)?;
    segments.into_iter().map(segment_unit).collect()
}

/// A palette id and its entries.
type Palette = (u8, Vec<PaletteEntry>);

/// A menu's pages as one interactive composition, its palettes and its objects. With a `dispatcher` (an always-on
/// menu, M10.26), page 0 has one auto-action button (a clear 8 x 8 object, as Encore's) with those commands, which
/// turns to the page asked for, and the menu's pages follow; without one (a pop-up), the menu's pages start at page 0.
/// Each page has a palette of its own (the menu's n-th page names palette n) and its buttons as a menu's. What the
/// page draws over the background (texts, pictures, the buttons' texts and thumbnails) is in its buttons' states
/// where they are (each state over the picture under it, as Encore's buttons carry their artwork), and elsewhere in
/// buttons that cannot be selected, in pieces that do not overlap the buttons (M10.28: PowerDVD draws a button's
/// state in place of what is under it, so a picture under the buttons went missing).
fn pages_composition(
    project: &Project,
    menu_pages: &[(&Menu, &[Vec<NavCommand>])],
    dispatcher: Option<&[NavCommand]>,
) -> Result<(InteractiveComposition, Vec<Palette>, Vec<IgObject>), BdError> {
    const CLEAR_OBJECT: u16 = 0;
    let (mut objects, mut pages, mut next_id) = match dispatcher {
        Some(commands) => (
            vec![IgObject {
                id: CLEAR_OBJECT,
                width: 8,
                height: 8,
                pixels: vec![0; 64],
            }],
            vec![IgPage {
                id: 0,
                default_selected: 0,
                palette_id: 0,
                buttons: vec![IgButton {
                    id: 0,
                    numeric_value: 0xFFFF,
                    auto_action: true,
                    x: 0,
                    y: 0,
                    upper: 0,
                    lower: 0,
                    left: 0,
                    right: 0,
                    normal_object: CLEAR_OBJECT,
                    selected_object: CLEAR_OBJECT,
                    activated_object: CLEAR_OBJECT,
                    commands: command_bytes(commands)?,
                }],
            }],
            1_u16,
        ),
        None => (Vec::new(), Vec::new(), 0_u16),
    };
    let first_page = usize::from(dispatcher.is_some());
    let mut palettes: Vec<Palette> = Vec::new();
    let mut size = None;
    for (index, (menu, commands)) in menu_pages.iter().enumerate() {
        let page_number =
            u8::try_from(index + first_page).map_err(|_| invalid("too many pages"))?;
        let palette_id = u8::try_from(index).map_err(|_| invalid("too many pages"))?;
        let rendered = render_with_thumbnails(project, menu)?;
        size.get_or_insert((rendered.width, rendered.height));
        let page_clip = MenuClip {
            menu,
            number: 0,
            commands,
            pages: None,
        };
        let (mut page, mut palette, mut page_objects) = page_parts(project, &rendered, &page_clip)?;
        // What the page draws over the background: in its buttons' states, and the rest beside them.
        let first_free = palette
            .iter()
            .map(|entry| u16::from(entry.id))
            .max()
            .map_or(1, |id| id + 1);
        let mut pictures: Vec<(IgObject, u16, u16)> = Vec::new();
        // (Palette ids up to 254, M10.28: Encore leaves 255 unused.)
        let room = 255_usize.saturating_sub(usize::from(first_free));
        let drawing = match room {
            0 => None,
            _ => page_drawing(project, menu, &rendered)?,
        };
        if let Some(drawing) = drawing {
            let count = commands.len();
            let mut blends = Vec::new();
            for index in 0..count {
                let geometry = rendered
                    .buttons
                    .get(index)
                    .ok_or_else(|| invalid("missing button geometry"))?;
                let ids = object_ids(index)?;
                let states = [ids.selected, ids.activated, normal_object_id(index, count)?];
                for object in page_objects
                    .iter()
                    .filter(|object| states.contains(&object.id))
                {
                    blends.extend(drawing.blend(object, (geometry.x1, geometry.y1), &palette));
                }
            }
            let picture = drawing.picture(&blends, (first_free, room), rendered.height);
            palette.extend(picture.entries.iter().cloned());
            let mut rects = Vec::with_capacity(count);
            for index in 0..count {
                let geometry = rendered
                    .buttons
                    .get(index)
                    .ok_or_else(|| invalid("missing button geometry"))?;
                rects.push((
                    geometry.x1,
                    geometry.y1,
                    rect_width(geometry.x1, geometry.x2)?,
                    rect_height(geometry.y1, geometry.y2)?,
                ));
            }
            let layout = lay_out(&rects, picture.drawn());
            for (index, (at, whole)) in rects.iter().zip(&layout.buttons).enumerate() {
                let &(x, y, width, height) = whole;
                let under = picture.crop(x, y, width, height);
                let ids = object_ids(index)?;
                for id in [ids.selected, ids.activated] {
                    if let Some(object) = page_objects.iter_mut().find(|object| object.id == id) {
                        lay_over(object, (*at, *whole), &under, &picture.blends);
                    }
                }
                let normal = normal_object_id(index, count)?;
                if let Some(object) = page_objects.iter_mut().find(|object| object.id == normal) {
                    lay_over(object, (*at, *whole), &under, &picture.blends);
                } else if under.iter().any(|id| *id != 0) {
                    page_objects.push(IgObject {
                        id: normal,
                        width,
                        height,
                        pixels: under,
                    });
                    if let Some(button) = page.buttons.get_mut(index) {
                        button.normal_object = normal;
                    }
                }
                if let Some(button) = page.buttons.get_mut(index) {
                    (button.x, button.y) = (x, y);
                }
            }
            let mut local = page_objects
                .iter()
                .map(|object| object.id)
                .max()
                .map_or(0, |id| id + 1);
            for (x, y, width, height) in layout.pieces {
                pictures.push((
                    IgObject {
                        id: local,
                        width,
                        height,
                        pixels: picture.crop(x, y, width, height),
                    },
                    x,
                    y,
                ));
                local = local
                    .checked_add(1)
                    .ok_or_else(|| invalid("too many objects"))?;
            }
        }
        // The page's objects after the ones before it.
        let base = next_id;
        let moved = |id: u16| -> Result<u16, BdError> {
            if id == 0xFFFF {
                return Ok(id);
            }
            id.checked_add(base)
                .filter(|id| *id < 0xFFFF)
                .ok_or_else(|| invalid("too many objects"))
        };
        for button in &mut page.buttons {
            button.normal_object = moved(button.normal_object)?;
            button.selected_object = moved(button.selected_object)?;
            button.activated_object = moved(button.activated_object)?;
        }
        let mut picture_buttons = Vec::with_capacity(pictures.len());
        let mut picture_objects = Vec::with_capacity(pictures.len());
        for (index, (mut picture, x, y)) in pictures.into_iter().enumerate() {
            picture.id = moved(picture.id)?;
            let id = u16::try_from(index)
                .ok()
                .and_then(|index| PAGE_PICTURE_BUTTON.checked_add(index))
                .filter(|id| *id <= LAST_BUTTON_ID)
                .ok_or_else(|| invalid("a page's picture is in too many pieces"))?;
            picture_buttons.push(IgButton {
                id,
                numeric_value: 0xFFFF,
                auto_action: false,
                x,
                y,
                upper: id,
                lower: id,
                left: id,
                right: id,
                normal_object: picture.id,
                selected_object: picture.id,
                activated_object: picture.id,
                commands: Vec::new(),
            });
            picture_objects.push(picture);
        }
        for mut object in page_objects {
            object.id = moved(object.id)?;
            next_id = next_id.max(
                object
                    .id
                    .checked_add(1)
                    .ok_or_else(|| invalid("too many objects"))?,
            );
            objects.push(object);
        }
        for object in picture_objects {
            next_id = next_id.max(
                object
                    .id
                    .checked_add(1)
                    .ok_or_else(|| invalid("too many objects"))?,
            );
            objects.push(object);
        }
        // The pictures first: each in a group of its own, apart from the buttons.
        page.buttons.splice(0..0, picture_buttons);
        page.id = page_number;
        page.palette_id = palette_id;
        // M6.626: a pop-up's later pages select no button of their own (0xFFFF), as Encore's: the button that turns to
        // one names the button to select with the page (`popup_commands`).
        page.default_selected = if dispatcher.is_none() && index > 0 {
            NO_DEFAULT_BUTTON
        } else {
            default_selected(menu.default_button, menu.buttons.len())?
        };
        palettes.push((palette_id, palette));
        pages.push(page);
    }
    let (width, height) = size.ok_or_else(|| invalid("menu has no pages"))?;
    let composition = InteractiveComposition {
        width,
        height,
        frame_rate_id: menu_frame_rate(project),
        number: 0,
        popup: dispatcher.is_none(),
        out_of_mux: false,
        pages,
    };
    Ok((composition, palettes, objects))
}

/// What a page draws over its background, as straight RGBA over the frame ([`page_drawing`]).
struct PageDrawing {
    /// The frame's width.
    width: usize,
    /// Each pixel's colour and opacity (all 0 where nothing is drawn), row by row.
    rgba: Vec<u8>,
}

/// A button state's pixels that let the page's picture through (M6.896).
struct Blend<T> {
    /// The state's object.
    object: u16,
    /// Its width.
    width: usize,
    /// Each pixel of the object, row by row: what is seen there, or nothing where the state or the page's picture
    /// alone is.
    pixels: Vec<T>,
}

impl PageDrawing {
    /// M6.896: `object` (a button's state at `at`, its ids in `entries`) over the page's picture, where a highlight
    /// that is not opaque is on it: the state is shown in place of the picture, so it has the colour of the two
    /// together. (It had the highlight's alone, and the video showed through it.) `None`: there is no such pixel.
    fn blend(
        &self,
        object: &IgObject,
        at: (u16, u16),
        entries: &[PaletteEntry],
    ) -> Option<Blend<[u8; 4]>> {
        let mut colours = vec![None; 256];
        for entry in entries {
            if let Some(colour) = colours.get_mut(usize::from(entry.id)) {
                *colour = Some(entry_to_rgba(entry, self.lines()));
            }
        }
        let (left, top) = (usize::from(at.0), usize::from(at.1));
        let width = usize::from(object.width).max(1);
        let mut found = false;
        let pixels = object
            .pixels
            .iter()
            .enumerate()
            .map(|(index, id)| {
                let (x, y) = (left + index % width, top + index / width);
                let over = colours.get(usize::from(*id)).copied().flatten();
                let under = (x < self.width)
                    .then(|| self.rgba.as_chunks::<4>().0.get(y * self.width + x))
                    .flatten();
                match (over, under) {
                    (Some(over), Some(under)) if *id != 0 && over[3] < 255 && under[3] > 0 => {
                        found = true;
                        laid_over(over, *under)
                    }
                    _ => [0; 4],
                }
            })
            .collect();
        found.then_some(Blend {
            object: object.id,
            width,
            pixels,
        })
    }

    /// The frame's height.
    fn lines(&self) -> u16 {
        let lines = self.rgba.len() / 4 / self.width.max(1);
        u16::try_from(lines).unwrap_or(u16::MAX)
    }

    /// The drawing and `blends` in palette ids: at most `room` colours, from the id `first` on, for a frame of `lines`.
    fn picture(
        &self,
        blends: &[Blend<[u8; 4]>],
        (first, room): (u16, usize),
        lines: u16,
    ) -> PagePicture {
        let mut counts: std::collections::HashMap<[u8; 4], u64> = std::collections::HashMap::new();
        let drawn = self.rgba.as_chunks::<4>().0.iter();
        for colour in drawn.chain(blends.iter().flat_map(|blend| &blend.pixels)) {
            if colour[3] > 0 {
                *counts.entry(*colour).or_default() += 1;
            }
        }
        let mut found: Vec<([u8; 4], u64)> = counts.into_iter().collect();
        found.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let (palette, mapping) = disccraft_project::reduce_colors(&found, room);
        let id_of = |index: usize| u8::try_from(usize::from(first).checked_add(index)?).ok();
        let entries = palette
            .iter()
            .enumerate()
            .filter_map(|(index, colour)| Some(rgba_to_entry(id_of(index)?, *colour, lines)))
            .collect();
        let ids: std::collections::HashMap<[u8; 4], u8> = found
            .iter()
            .zip(&mapping)
            .filter_map(|((colour, _), index)| Some((*colour, id_of(*index)?)))
            .collect();
        let in_ids = |rgba: &[[u8; 4]], width: usize| -> Vec<u8> {
            if found.len() > palette.len() {
                // M6.818: more colours than ids (photographs, video thumbnails): what each pixel's is off goes to its
                // neighbours, so that they keep their shades.
                disccraft_project::diffuse_colors(rgba.as_flattened(), width, &palette)
                    .into_iter()
                    .map(|index| index.and_then(id_of).unwrap_or(0))
                    .collect()
            } else {
                rgba.iter()
                    .map(|colour| ids.get(colour).copied().unwrap_or(0))
                    .collect()
            }
        };
        PagePicture {
            width: self.width,
            ids: in_ids(self.rgba.as_chunks::<4>().0, self.width),
            entries,
            blends: blends
                .iter()
                .map(|blend| Blend {
                    object: blend.object,
                    width: blend.width,
                    pixels: in_ids(&blend.pixels, blend.width),
                })
                .collect(),
        }
    }
}

/// The straight RGBA colour `over` laid over `under`.
fn laid_over(over: [u8; 4], under: [u8; 4]) -> [u8; 4] {
    let (a, b) = (u32::from(over[3]), u32::from(under[3]));
    // In 255ths of 255: what each gives of the two together.
    let (top, bottom) = (a * 255, b * (255 - a));
    let all = top + bottom;
    if all == 0 {
        return [0; 4];
    }
    let part = |value: u32, whole: u32| u8::try_from((value + whole / 2) / whole).unwrap_or(255);
    let colour = |channel: usize| {
        part(
            u32::from(over[channel]) * top + u32::from(under[channel]) * bottom,
            all,
        )
    };
    [colour(0), colour(1), colour(2), part(all, 255)]
}

/// What a page draws over its background, as palette ids over the frame ([`PageDrawing::picture`]).
struct PagePicture {
    /// The frame's width.
    width: usize,
    /// Each pixel's palette id (0 where nothing is drawn), row by row.
    ids: Vec<u8>,
    /// The palette entries of its colours.
    entries: Vec<PaletteEntry>,
    /// The button states' pixels that let it through, as palette ids (0: none of those).
    blends: Vec<Blend<u8>>,
}

impl PagePicture {
    /// The ids of the rectangle at (`x`, `y`) of `width` x `height`, row by row (0 outside the frame).
    fn crop(&self, x: u16, y: u16, width: u16, height: u16) -> Vec<u8> {
        let mut out = Vec::with_capacity(usize::from(width) * usize::from(height));
        for row in usize::from(y)..usize::from(y) + usize::from(height) {
            for col in usize::from(x)..usize::from(x) + usize::from(width) {
                let id = if col < self.width {
                    self.ids.get(row * self.width + col).copied().unwrap_or(0)
                } else {
                    0
                };
                out.push(id);
            }
        }
        out
    }

    /// The picture to lay out ([`lay_out`]).
    fn drawn(&self) -> Drawn<'_> {
        Drawn {
            width: self.width,
            ids: &self.ids,
        }
    }
}

/// Lays `object` (a button's state, the size of the button's rectangle) over `under` (the page's picture in the
/// rectangle the button is shown in, in palette ids), and makes it as large: the state where it draws, what is seen of
/// the two where it lets the picture through (its entry in `blends`), the picture elsewhere. The rectangles are the
/// button's own and that one, which has it inside.
fn lay_over(object: &mut IgObject, (own, whole): (Rect, Rect), under: &[u8], blends: &[Blend<u8>]) {
    let blend = blends
        .iter()
        .find(|blend| blend.object == object.id)
        .map_or(&[][..], |blend| &blend.pixels);
    let (left, top) = (own.0.saturating_sub(whole.0), own.1.saturating_sub(whole.1));
    let (old, new) = (usize::from(object.width).max(1), usize::from(whole.2));
    let mut pixels = under.to_vec();
    for (index, state) in object.pixels.iter().enumerate() {
        let both = blend.get(index).copied().filter(|both| *both != 0);
        let Some(id) = both.or(Some(*state).filter(|state| *state != 0)) else {
            continue;
        };
        let (x, y) = (index % old, index / old);
        let at = (usize::from(top) + y) * new + usize::from(left) + x;
        if let Some(pixel) = pixels.get_mut(at) {
            *pixel = id;
        }
    }
    (object.width, object.height) = (whole.2, whole.3);
    object.pixels = pixels;
}

/// What `menu` draws over its background (its pictures and shapes, texts, the buttons' thumbnails and texts): the menu
/// drawn over black and over white gives each pixel's colour and opacity. `None` where it draws nothing.
fn page_drawing(
    project: &Project,
    menu: &Menu,
    rendered: &RenderedMenu,
) -> Result<Option<PageDrawing>, BdError> {
    let (width, height) = (usize::from(rendered.width), usize::from(rendered.height));
    let size = width
        .checked_mul(height)
        .and_then(|area| area.checked_mul(3))
        .ok_or_else(|| invalid("menu too large"))?;
    let frames = disccraft_dvd::still_thumbnails(project, menu);
    let thumbnails: Vec<_> = frames
        .iter()
        .map(disccraft_dvd::ThumbnailFrame::picture)
        .collect();
    let over = |level: u8| {
        let ground = vec![level; size];
        render_disc_menu(
            project,
            menu,
            MenuPictures {
                background: Some((&ground, width, height)),
                thumbnails: &thumbnails,
            },
        )
        .map(|drawn| drawn.rgb)
        .map_err(menu_error)
    };
    let (black, white) = (over(0)?, over(255)?);
    if black.len() != size || white.len() != size {
        return Err(invalid("menu picture size"));
    }
    // Each pixel's colour and opacity: over black a·c, over white a·c + (1 - a)·255.
    let mut rgba = vec![0_u8; width * height * 4];
    let mut drawn = false;
    for (pixel, (dark, light)) in black
        .as_chunks::<3>()
        .0
        .iter()
        .zip(white.as_chunks::<3>().0)
        .enumerate()
    {
        let gap: u32 = (0..3)
            .map(|channel| u32::from(light[channel].saturating_sub(dark[channel])))
            .sum();
        let alpha = 255_u32.saturating_sub(gap / 3);
        // Faint enough to leave out (rounding where nothing is drawn).
        if alpha <= 8 {
            continue;
        }
        let colour = |channel: usize| {
            u8::try_from((u32::from(dark[channel]) * 255 + alpha / 2) / alpha).unwrap_or(255)
        };
        let at = pixel * 4;
        if let Some(out) = rgba.get_mut(at..at + 4) {
            out.copy_from_slice(&[
                colour(0),
                colour(1),
                colour(2),
                u8::try_from(alpha).unwrap_or(255),
            ]);
        }
        drawn = true;
    }
    Ok(drawn.then_some(PageDrawing { width, rgba }))
}

/// The menu's picture with its video thumbnails' still pictures (Encore's `(%)` layers).
fn render_with_thumbnails(project: &Project, menu: &Menu) -> Result<RenderedMenu, BdError> {
    let frames = disccraft_dvd::still_thumbnails(project, menu);
    let thumbnails: Vec<_> = frames
        .iter()
        .map(disccraft_dvd::ThumbnailFrame::picture)
        .collect();
    render_disc_menu(
        project,
        menu,
        MenuPictures {
            background: None,
            thumbnails: &thumbnails,
        },
    )
    .map_err(menu_error)
}

/// The object id of a button's normal state (a pop-up's text, or the normal frame): after the selected /
/// activated pairs.
fn normal_object_id(index: usize, count: usize) -> Result<u16, BdError> {
    count
        .checked_mul(2)
        .and_then(|base| base.checked_add(index))
        .and_then(|id| u16::try_from(id).ok())
        .ok_or_else(|| invalid("too many buttons"))
}

fn segment_unit(segment: TimedSegment) -> Result<EsUnit, BdError> {
    Ok(EsUnit {
        pts: segment.pts,
        dts: segment.dts,
        data: segment.data,
        random_access: false,
    })
}

/// An IG page's default selected button when it names none (the player keeps its selected button).
const NO_DEFAULT_BUTTON: u16 = 0xFFFF;

/// Colour slot of the normal frame (Encore's 標準グループ colour 1).
const NORMAL_PALETTE: u8 = 7;
/// Colour slot of a pop-up button's text in its normal state.
const LABEL_PALETTE: u8 = 8;

/// Alpha steps of a rich-colour highlight (Encore's ハイライトをリッチカラーで書き出し): each colour has up to this many
/// palette entries, from faint to its own opacity, so the highlight keeps the smooth edges of its shape.
const RICH_STEPS: u8 = 15;

/// A button state, for its colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Selected,
    Activated,
    Normal,
}

/// How a menu's highlight colours become IG palette ids. Every colour has a slot: 1 to 6 colour 1 of each highlight
/// group's selected / activated state, 7 the normal colour 1, 8 a pop-up's text, then colours 2 and 3 (Encore's
/// カラー 2・3, a subpicture's `(=2)` / `(=3)` layers) of the highlight groups the buttons use and of the normal
/// state, when the highlight has them. A plain highlight's palette id is its slot; a rich one gives every slot
/// `steps` alpha steps, as many as fit the 255 ids.
struct IgColours {
    rich: bool,
    steps: u8,
    /// The slots of colours 2 and 3, by state, highlight group (0 to 2; 0 for the normal state) and colour.
    more: Vec<((State, usize, u8), u8)>,
    /// The highest slot.
    last: u8,
}

impl IgColours {
    fn new(menu: &Menu, layer: &HighlightLayer) -> Self {
        let mut used_groups = [false; 3];
        for index in 0..menu.buttons.len() {
            if let Some(used) = used_groups.get_mut(button_group(menu, index)) {
                *used = true;
            }
        }
        let mut more = Vec::new();
        let mut last = LABEL_PALETTE;
        for n in [2_u8, 3] {
            if !layer.pixels.contains(&n) {
                continue;
            }
            for (group, used) in used_groups.iter().enumerate() {
                if !used {
                    continue;
                }
                for state in [State::Selected, State::Activated] {
                    last = last.saturating_add(1);
                    more.push(((state, group, n), last));
                }
            }
            last = last.saturating_add(1);
            more.push(((State::Normal, 0, n), last));
        }
        // PSD buttons' layers in their own colours (M6.335) take the ids after these: leave them half.
        // Ids up to 254 (M10.28: Encore leaves 255 unused).
        let room = if has_colour_layers(menu) {
            ROOM_FOR_COLOUR_LAYERS
        } else {
            u8::MAX - 1
        };
        let steps = if menu.rich_highlights {
            RICH_STEPS.min(room / last.max(1)).max(1)
        } else {
            1
        };
        Self {
            rich: menu.rich_highlights,
            steps,
            more,
            last,
        }
    }

    /// The first palette id after the colour set's.
    fn next_id(&self) -> u16 {
        u16::from(self.last) * u16::from(self.steps) + 1
    }

    /// The slot of colour `n` (1 to 3) in `state` of highlight group `group` (0 to 2); 0 when it has none.
    fn slot(&self, state: State, group: usize, n: u8) -> u8 {
        if n <= 1 {
            let (selected, activated) = group_palette(group);
            return match state {
                State::Selected => selected,
                State::Activated => activated,
                State::Normal => NORMAL_PALETTE,
            };
        }
        let group = if state == State::Normal {
            0
        } else {
            group.min(2)
        };
        self.more
            .iter()
            .find(|(key, _)| *key == (state, group, n))
            .map_or(0, |(_, slot)| *slot)
    }

    /// The slots of the highlight's pixel values (0 to 3) in `state` of highlight group `group`.
    fn slots(&self, state: State, group: usize) -> [u8; 4] {
        [
            0,
            self.slot(state, group, 1),
            self.slot(state, group, 2),
            self.slot(state, group, 3),
        ]
    }

    /// The palette id that draws slot `slot` where a highlight covers `coverage` (0 to 255) of a pixel; `None` where
    /// nothing is drawn. A plain highlight draws its slot on pixels covered by half or more; a rich one picks the
    /// alpha step of the coverage.
    fn shade(&self, slot: u8, coverage: u8) -> Option<u8> {
        if slot == 0 {
            return None;
        }
        if !self.rich {
            return (coverage > 127).then_some(slot);
        }
        let level = (u16::from(coverage) * u16::from(self.steps) + 127) / 255;
        let level = u8::try_from(level).ok().filter(|level| *level > 0)?;
        self.rich_id(slot, level)
    }

    /// The palette id of alpha step `level` (1 to `steps`) of slot `slot`.
    fn rich_id(&self, slot: u8, level: u8) -> Option<u8> {
        slot.checked_sub(1)?
            .checked_mul(self.steps)?
            .checked_add(level)
    }

    /// The IG palette of a menu of `lines` lines: clear, then every slot's colour with its opacity (in alpha steps for a
    /// rich highlight).
    fn palette(&self, menu: &Menu, lines: u16) -> Vec<PaletteEntry> {
        let set = menu.color_set_or_default();
        // (slot, colour, alpha) of each colour.
        let mut colours: Vec<(u8, [u8; 3], u8)> = Vec::new();
        for (index, group) in set.groups.iter().enumerate() {
            let (selected_id, activated_id) = group_palette(index);
            let (colour, opacity) = group.selected_color(1);
            colours.push((selected_id, colour, opacity_to_alpha(opacity)));
            let (colour, opacity) = group.activated_color(1);
            colours.push((activated_id, colour, opacity_to_alpha(opacity)));
        }
        colours.push((
            NORMAL_PALETTE,
            set.normal.color,
            opacity_to_alpha(set.normal.opacity),
        ));
        colours.push((LABEL_PALETTE, [255, 255, 255], 255));
        for &((state, group, n), slot) in &self.more {
            let (colour, opacity) = match state {
                State::Selected => set
                    .groups
                    .get(group)
                    .map_or(([0; 3], 0), |group| group.selected_color(n)),
                State::Activated => set
                    .groups
                    .get(group)
                    .map_or(([0; 3], 0), |group| group.activated_color(n)),
                State::Normal => {
                    let normal = set.normal_color(n);
                    (normal.color, normal.opacity)
                }
            };
            colours.push((slot, colour, opacity_to_alpha(opacity)));
        }

        let mut entries = vec![rgba_to_entry(0, [0, 0, 0, 0], lines)];
        for (slot, [red, green, blue], alpha) in colours {
            if !self.rich {
                entries.push(rgba_to_entry(slot, [red, green, blue, alpha], lines));
                continue;
            }
            for level in 1..=self.steps {
                let Some(id) = self.rich_id(slot, level) else {
                    continue;
                };
                // At most 255 × 15: well inside u16, and the quotient fits u8.
                let step = u16::from(alpha) * u16::from(level) / u16::from(self.steps.max(1));
                let step = u8::try_from(step).unwrap_or(alpha);
                entries.push(rgba_to_entry(id, [red, green, blue, step], lines));
            }
        }
        entries
    }
}

/// The palette ids a rich highlight's colour set takes at most when PSD buttons' layers in their own colours need
/// the rest.
const ROOM_FOR_COLOUR_LAYERS: u8 = 128;

/// Whether the menu shows PSD buttons' subpicture layers in their own colours (rich-colour highlights, M6.335).
fn has_colour_layers(menu: &Menu) -> bool {
    menu.rich_highlights
        && menu.buttons.iter().any(|button| {
            button
                .subpicture
                .as_ref()
                .is_some_and(|sub| sub.color_states().is_some())
        })
}

/// PSD buttons' subpicture layers in their own colours, as a rich-colour highlight shows them (Encore, M6.335):
/// each button's normal, selected and activated pictures, and the palette entries of their colours (brought down
/// to the ids left after the colour set's).
struct ColourLayers {
    /// Each button's pictures ([`disccraft_menu::button_color_states`]); `None` for a button without colour layers.
    states: Vec<Option<[Option<Vec<u8>>; 3]>>,
    /// The palette's colours, and the id of the first.
    palette: Vec<[u8; 4]>,
    first: u16,
    /// The palette entries.
    entries: Vec<PaletteEntry>,
}

impl ColourLayers {
    fn new(menu: &Menu, (count, lines): (usize, u16), first: u16) -> Self {
        let states: Vec<_> = if has_colour_layers(menu) {
            menu.buttons
                .iter()
                .take(count)
                .map(disccraft_menu::button_color_states)
                .collect()
        } else {
            Vec::new()
        };
        let mut counts: std::collections::HashMap<[u8; 4], u64> = std::collections::HashMap::new();
        for picture in states.iter().flatten().flatten().flatten() {
            for pixel in picture
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|pixel| pixel[3] > 0)
            {
                *counts.entry(*pixel).or_default() += 1;
            }
        }
        // Palette ids up to 254 (M10.28: Encore leaves 255 unused).
        let room = 255_usize.saturating_sub(usize::from(first));
        let mut found: Vec<([u8; 4], u64)> = counts.into_iter().collect();
        found.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let palette = if found.is_empty() || room == 0 {
            Vec::new()
        } else {
            disccraft_project::reduce_colors(&found, room).0
        };
        let id_of = |index: usize| u8::try_from(usize::from(first).checked_add(index)?).ok();
        let entries = palette
            .iter()
            .enumerate()
            .filter_map(|(index, [red, green, blue, alpha])| {
                Some(rgba_to_entry(
                    id_of(index)?,
                    [*red, *green, *blue, *alpha],
                    lines,
                ))
            })
            .collect();
        Self {
            states,
            palette,
            first,
            entries,
        }
    }

    /// Whether a button shows a picture in its normal state.
    fn any_normal(&self) -> bool {
        self.states
            .iter()
            .flatten()
            .any(|[normal, _, _]| normal.is_some())
    }

    /// Draws state `state` (0 normal, 1 selected, 2 activated) of each button with colour layers into its object
    /// (`object_id` of the button's index), in place of the colour set's highlight: clear where its picture shows
    /// nothing.
    fn paint(
        &self,
        objects: &mut [IgObject],
        rendered: &RenderedMenu,
        object_id: impl Fn(usize) -> Result<u16, BdError>,
        state: usize,
    ) -> Result<(), BdError> {
        for (index, states) in self.states.iter().enumerate() {
            let Some(states) = states else {
                continue;
            };
            let geometry = rendered
                .buttons
                .get(index)
                .ok_or_else(|| invalid("missing button geometry"))?;
            let width = rect_width(geometry.x1, geometry.x2)?;
            let size = pixel_count(width, rect_height(geometry.y1, geometry.y2)?)?;
            let id = object_id(index)?;
            let Some(object) = objects.iter_mut().find(|object| object.id == id) else {
                continue;
            };
            let picture = states.get(state).and_then(Option::as_deref);
            // As they are when the palette has every colour, else diffused (M6.818).
            let mut pixels: Vec<u8> = picture
                .map(|rgba| {
                    disccraft_project::diffuse_colors(rgba, usize::from(width), &self.palette)
                })
                .unwrap_or_default()
                .into_iter()
                .map(|index| {
                    index
                        .and_then(|index| usize::from(self.first).checked_add(index))
                        .and_then(|id| u8::try_from(id).ok())
                        .unwrap_or(0)
                })
                .collect();
            pixels.resize(size, 0);
            object.pixels = pixels;
        }
        Ok(())
    }
}

/// The colour-1 slots of highlight group `index` (0 to 2): selected 1 / 3 / 5, activated 2 / 4 / 6.
fn group_palette(index: usize) -> (u8, u8) {
    let group = u8::try_from(index.min(2)).unwrap_or(0);
    (1 + group * 2, 2 + group * 2)
}

/// Button `index`'s highlight group (0 to 2).
fn button_group(menu: &Menu, index: usize) -> usize {
    let group = menu
        .buttons
        .get(index)
        .map_or(1, |button| button.highlight_group.clamp(1, 3));
    usize::from(group.saturating_sub(1))
}

/// Whether one of the menu's normal colours can be seen.
fn normal_shown(menu: &Menu) -> bool {
    menu.color_set_or_default()
        .normal_colors()
        .iter()
        .any(|color| color.opacity > 0)
}

/// Each button's own highlight, without the other buttons' (`disccraft_menu::button_highlight`): a button's states
/// show only its own, however the buttons overlap (GitHub issue #13: a picture laid out as a button over the
/// others showed all their highlights, and they its frame).
fn button_highlights(
    project: &Project,
    menu: &Menu,
    count: usize,
) -> Result<Vec<HighlightLayer>, BdError> {
    (0..count)
        .map(|index| disccraft_menu::button_highlight(project, menu, index).map_err(menu_error))
        .collect()
}

/// The normal-state objects of an always-on menu whose normal colour is seen: each button's frame (from `own`, each
/// button's own highlight).
fn build_normal_objects(
    rendered: &RenderedMenu,
    own: &[HighlightLayer],
    button_count: usize,
    colours: &IgColours,
) -> Result<Vec<IgObject>, BdError> {
    let mut objects = Vec::with_capacity(button_count);
    for index in 0..button_count {
        let geometry = rendered
            .buttons
            .get(index)
            .ok_or_else(|| invalid("missing button geometry"))?;
        let width = rect_width(geometry.x1, geometry.x2)?;
        let height = rect_height(geometry.y1, geometry.y2)?;
        objects.push(IgObject {
            id: normal_object_id(index, button_count)?,
            width,
            height,
            pixels: crop_highlight(
                own.get(index)
                    .ok_or_else(|| invalid("missing button highlight"))?,
                geometry,
                (width, height),
                colours.slots(State::Normal, 0),
                colours,
            )?,
        });
    }
    Ok(objects)
}

/// Each button's selected and activated objects, from its own highlight (`own`).
fn build_objects(
    rendered: &RenderedMenu,
    (menu, own): (&Menu, &[HighlightLayer]),
    button_count: usize,
    colours: &IgColours,
) -> Result<Vec<IgObject>, BdError> {
    let mut objects = Vec::new();

    for index in 0..button_count {
        let geometry = rendered
            .buttons
            .get(index)
            .ok_or_else(|| invalid("missing button geometry"))?;
        let ids = object_ids(index)?;
        let width = rect_width(geometry.x1, geometry.x2)?;
        let height = rect_height(geometry.y1, geometry.y2)?;
        let group = button_group(menu, index);
        let highlight = own
            .get(index)
            .ok_or_else(|| invalid("missing button highlight"))?;

        let selected_pixels = crop_highlight(
            highlight,
            geometry,
            (width, height),
            colours.slots(State::Selected, group),
            colours,
        )?;
        let activated_pixels = crop_highlight(
            highlight,
            geometry,
            (width, height),
            colours.slots(State::Activated, group),
            colours,
        )?;

        objects.push(IgObject {
            id: ids.selected,
            width,
            height,
            pixels: selected_pixels,
        });
        objects.push(IgObject {
            id: ids.activated,
            width,
            height,
            pixels: activated_pixels,
        });
    }

    Ok(objects)
}

fn object_ids(index: usize) -> Result<ObjectIds, BdError> {
    let selected = u16::try_from(
        index
            .checked_mul(2)
            .ok_or_else(|| invalid("too many buttons"))?,
    )
    .map_err(|_| invalid("too many buttons"))?;
    let activated = selected
        .checked_add(1)
        .ok_or_else(|| invalid("too many buttons"))?;
    Ok(ObjectIds {
        selected,
        activated,
    })
}

/// The button's part of the highlight layer as an IG object, each pixel value (1 to 3) in its slot of `slots`:
/// plain, or (rich) with the alpha steps of its coverage.
fn crop_highlight(
    layer: &HighlightLayer,
    geometry: &ButtonGeometry,
    (width, height): (u16, u16),
    slots: [u8; 4],
    colours: &IgColours,
) -> Result<Vec<u8>, BdError> {
    let size = pixel_count(width, height)?;
    let mut pixels = vec![0_u8; size];

    for row in 0..usize::from(height) {
        crop_row(layer, geometry, (width, row), (slots, colours), &mut pixels)?;
    }

    Ok(pixels)
}

fn crop_row(
    layer: &HighlightLayer,
    geometry: &ButtonGeometry,
    (width, row): (u16, usize),
    (slots, colours): ([u8; 4], &IgColours),
    pixels: &mut [u8],
) -> Result<(), BdError> {
    let object_y = add_u16_usize(geometry.y1, row)?;

    for col in 0..usize::from(width) {
        let object_x = add_u16_usize(geometry.x1, col)?;
        let (value, coverage) = pixel_at(layer, object_x, object_y)?;
        let id = if colours.rich {
            // The faint edge of a text highlight (value 0) is in colour 1.
            let slot = slots.get(usize::from(value.max(1))).copied().unwrap_or(0);
            colours.shade(slot, coverage)
        } else if value > 0 {
            slots
                .get(usize::from(value))
                .copied()
                .filter(|slot| *slot != 0)
        } else {
            None
        };
        if let Some(id) = id {
            let index = pixel_index(width, row, col)?;
            if let Some(pixel) = pixels.get_mut(index) {
                *pixel = id;
            }
        }
    }

    Ok(())
}

/// The highlight's pixel value (0 to 3) at (`x`, `y`) and how much of the pixel it covers (0 to 255).
fn pixel_at(layer: &HighlightLayer, x: u16, y: u16) -> Result<(u8, u8), BdError> {
    Ok(match layer_index(layer, x, y)? {
        Some(index) => (
            layer.pixels.get(index).copied().unwrap_or(0),
            layer.coverage.get(index).copied().unwrap_or(0),
        ),
        None => (0, 0),
    })
}

fn layer_index(layer: &HighlightLayer, x: u16, y: u16) -> Result<Option<usize>, BdError> {
    if x < layer.x || y < layer.y {
        return Ok(None);
    }

    let local_x = x
        .checked_sub(layer.x)
        .ok_or_else(|| invalid("invalid highlight layer"))?;
    let local_y = y
        .checked_sub(layer.y)
        .ok_or_else(|| invalid("invalid highlight layer"))?;

    if local_x >= layer.width || local_y >= layer.height {
        return Ok(None);
    }

    let index = usize::from(local_y)
        .checked_mul(usize::from(layer.width))
        .and_then(|value| value.checked_add(usize::from(local_x)))
        .ok_or_else(|| invalid("highlight layer too large"))?;
    Ok(Some(index))
}

fn pixel_count(width: u16, height: u16) -> Result<usize, BdError> {
    usize::from(width)
        .checked_mul(usize::from(height))
        .ok_or_else(|| invalid("button too large"))
}

fn pixel_index(width: u16, row: usize, col: usize) -> Result<usize, BdError> {
    usize::from(width)
        .checked_mul(row)
        .and_then(|value| value.checked_add(col))
        .ok_or_else(|| invalid("button too large"))
}

fn add_u16_usize(base: u16, offset: usize) -> Result<u16, BdError> {
    let offset = u16::try_from(offset).map_err(|_| invalid("button too large"))?;
    base.checked_add(offset)
        .ok_or_else(|| invalid("button too large"))
}

fn rect_width(x1: u16, x2: u16) -> Result<u16, BdError> {
    if x2 < x1 {
        return Err(invalid("invalid button rectangle"));
    }
    x2.checked_sub(x1)
        .and_then(|value| value.checked_add(1))
        .ok_or_else(|| invalid("button too large"))
}

fn rect_height(y1: u16, y2: u16) -> Result<u16, BdError> {
    if y2 < y1 {
        return Err(invalid("invalid button rectangle"));
    }
    y2.checked_sub(y1)
        .and_then(|value| value.checked_add(1))
        .ok_or_else(|| invalid("button too large"))
}

/// The IG composition; `normal`: the buttons have normal-state objects.
fn build_composition(
    project: &Project,
    rendered: &RenderedMenu,
    menu_clip: &MenuClip<'_>,
    normal: bool,
) -> Result<InteractiveComposition, BdError> {
    let buttons = build_buttons(rendered, menu_clip, normal)?;
    // A menu's movie object selects its button (its default, or the one a link asks for), and a motion menu's later
    // plays keep the button the viewer is on: no default (the player's selected button register). A page of a
    // composition names its own ([`pages_composition`]).
    let page = IgPage {
        id: 0,
        default_selected: NO_DEFAULT_BUTTON,
        palette_id: 0,
        buttons,
    };

    Ok(InteractiveComposition {
        width: rendered.width,
        height: rendered.height,
        frame_rate_id: menu_frame_rate(project),
        number: 0,
        popup: false,
        out_of_mux: false,
        pages: vec![page],
    })
}

fn build_buttons(
    rendered: &RenderedMenu,
    menu_clip: &MenuClip<'_>,
    normal_objects: bool,
) -> Result<Vec<IgButton>, BdError> {
    let mut buttons = Vec::new();

    for index in 0..rendered.buttons.len() {
        let geometry = rendered
            .buttons
            .get(index)
            .ok_or_else(|| invalid("missing button geometry"))?;
        let commands = menu_clip
            .commands
            .get(index)
            .ok_or_else(|| invalid("missing button commands"))?;
        let auto = menu_clip
            .menu
            .buttons
            .get(index)
            .is_some_and(|button| button.auto_activate);
        let normal = if normal_objects {
            normal_object_id(index, rendered.buttons.len())?
        } else {
            0xFFFF
        };
        buttons.push(build_button(index, geometry, commands, auto, normal)?);
    }

    Ok(buttons)
}

fn build_button(
    index: usize,
    geometry: &ButtonGeometry,
    commands: &[NavCommand],
    auto_action: bool,
    normal_object: u16,
) -> Result<IgButton, BdError> {
    let id = u16::try_from(index).map_err(|_| invalid("too many buttons"))?;
    let numeric_value = id
        .checked_add(1)
        .ok_or_else(|| invalid("too many buttons"))?;
    let ids = object_ids(index)?;
    let command_bytes = command_bytes(commands)?;

    Ok(IgButton {
        id,
        numeric_value,
        auto_action,
        x: geometry.x1,
        y: geometry.y1,
        upper: neighbour(geometry.up, index)?,
        lower: neighbour(geometry.down, index)?,
        left: neighbour(geometry.left, index)?,
        right: neighbour(geometry.right, index)?,
        normal_object,
        selected_object: ids.selected,
        activated_object: ids.activated,
        commands: command_bytes,
    })
}

fn command_bytes(commands: &[NavCommand]) -> Result<Vec<[u8; 12]>, BdError> {
    commands.iter().map(|command| Ok(command.0)).collect()
}

fn neighbour(value: u8, index: usize) -> Result<u16, BdError> {
    let number = if value == 0 {
        index
    } else {
        usize::from(value)
            .checked_sub(1)
            .ok_or_else(|| invalid("invalid neighbour"))?
    };
    u16::try_from(number).map_err(|_| invalid("too many buttons"))
}

pub(crate) fn default_selected(default: u32, count: usize) -> Result<u16, BdError> {
    let last_index = count
        .checked_sub(1)
        .ok_or_else(|| invalid("menu has no buttons"))?;
    let last = u32::try_from(last_index).map_err(|_| invalid("too many buttons"))?;
    let selected = if default >= last {
        last_index
    } else {
        usize::try_from(default).map_err(|_| invalid("too many buttons"))?
    };
    u16::try_from(selected).map_err(|_| invalid("too many buttons"))
}

fn write_bytes(path: &Path, bytes: &[u8]) -> Result<u64, BdError> {
    std::fs::write(path, bytes).map_err(|error| io_error(path, error))?;
    u64::try_from(bytes.len()).map_err(|_| invalid("file size overflow"))
}

fn add_bytes(left: u64, right: u64) -> Result<u64, BdError> {
    left.checked_add(right)
        .ok_or_else(|| invalid("total size overflow"))
}

fn checked_add_i64(left: i64, right: i64) -> Result<i64, BdError> {
    left.checked_add(right)
        .ok_or_else(|| invalid("timestamp overflow"))
}

fn menu_error(error: impl std::fmt::Display) -> BdError {
    BdError::Invalid(error.to_string())
}

fn video_error(error: impl std::fmt::Display) -> BdError {
    BdError::Mux(error.to_string())
}

fn bdmv_error(error: impl std::fmt::Display) -> BdError {
    BdError::Bdmv(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::{IgColours, State, build_objects, normal_shown};
    use disccraft_menu::HighlightLayer;
    use disccraft_project::{ColorSet, GroupColor, HighlightGroup, Link, NormalColor, Project};

    #[test]
    fn a_rich_highlight_keeps_the_smooth_edges_of_its_text()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let menu_id = project.add_menu(None)?;
        project.add_button(menu_id, "Play".to_owned(), None, Link::Stop)?;
        let plain = project.menu(menu_id).ok_or("menu")?.clone();
        let mut rich = plain.clone();
        rich.rich_highlights = true;
        let ids = |menu: &disccraft_project::Menu| -> Result<Vec<u8>, Box<dyn std::error::Error>> {
            let rendered = disccraft_menu::render_menu(&project, menu)?;
            let colours = IgColours::new(menu, &rendered.highlight);
            let own = super::button_highlights(&project, menu, 1)?;
            let objects = build_objects(&rendered, (menu, &own), 1, &colours)?;
            let selected = objects.first().ok_or("selected object")?;
            let mut ids: Vec<u8> = selected
                .pixels
                .iter()
                .copied()
                .filter(|id| *id != 0)
                .collect();
            ids.sort_unstable();
            ids.dedup();
            Ok(ids)
        };
        // Plain: the one colour of group 1's selected state.
        assert_eq!(ids(&plain)?, vec![1]);
        // Rich: its alpha steps (palette 1 to 15), the faint ones at the text's edges.
        let steps = ids(&rich)?;
        assert!(steps.len() > 3, "{steps:?}");
        assert!(steps.iter().all(|id| (1..=15).contains(id)), "{steps:?}");
        assert!(steps.contains(&15));
        // 15 steps for each of the 8 colours, after the clear entry; the full step has the colour's own alpha.
        let rendered = disccraft_menu::render_menu(&project, &rich)?;
        let palette = IgColours::new(&rich, &rendered.highlight).palette(&rich, 480);
        assert_eq!(palette.len(), 1 + 8 * 15);
        let full = palette
            .iter()
            .find(|entry| entry.id == 15)
            .ok_or("entry 15")?;
        let plain_palette = IgColours::new(&plain, &rendered.highlight).palette(&plain, 480);
        let one = plain_palette
            .iter()
            .find(|entry| entry.id == 1)
            .ok_or("entry 1")?;
        assert_eq!(full.alpha, one.alpha);
        Ok(())
    }

    #[test]
    fn each_button_uses_its_groups_colours_and_opacities() -> Result<(), Box<dyn std::error::Error>>
    {
        let mut project = Project::default();
        let menu_id = project.add_menu(None)?;
        project.add_button(menu_id, "One".to_owned(), None, Link::Stop)?;
        project.add_button(menu_id, "Two".to_owned(), None, Link::Stop)?;
        let menu = project.menu_mut(menu_id).ok_or("menu")?;
        if let Some(button) = menu.buttons.get_mut(1) {
            button.highlight_group = 2;
        }
        let mut group = HighlightGroup::new([255, 0, 0], [0, 0, 255]);
        group.selected_opacity = 50;
        menu.color_set = Some(ColorSet {
            groups: [group; 3],
            normal: NormalColor::default(),
            normal_more: None,
        });
        let menu = menu.clone();
        let rendered = disccraft_menu::render_menu(&project, &menu)?;
        let colours = IgColours::new(&menu, &rendered.highlight);
        let palette = colours.palette(&menu, 480);
        let selected = palette
            .iter()
            .find(|entry| entry.id == 1)
            .ok_or("entry 1")?;
        assert_eq!(selected.alpha, 128);
        let own = super::button_highlights(&project, &menu, 2)?;
        let objects = build_objects(&rendered, (&menu, &own), 2, &colours)?;
        let used = |id: u16| {
            objects
                .iter()
                .find(|object| object.id == id)
                .and_then(|object| object.pixels.iter().copied().find(|pixel| *pixel != 0))
        };
        // Button 1 (group 1): palette 1 / 2. Button 2 (group 2): palette 3 / 4.
        assert_eq!((used(0), used(1)), (Some(1), Some(2)));
        assert_eq!((used(2), used(3)), (Some(3), Some(4)));
        assert!(!normal_shown(&menu));
        Ok(())
    }

    #[test]
    fn colours_two_and_three_get_slots_of_their_own() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let menu_id = project.add_menu(None)?;
        project.add_button(menu_id, "One".to_owned(), None, Link::Stop)?;
        let menu = project.menu_mut(menu_id).ok_or("menu")?;
        let mut group = HighlightGroup::new([255, 0, 0], [0, 0, 255]);
        let more = GroupColor {
            selected: [0, 255, 0],
            selected_opacity: 50,
            activated: [9, 9, 9],
            activated_opacity: 100,
        };
        group.more = Some([more, more]);
        menu.color_set = Some(ColorSet {
            groups: [group; 3],
            normal: NormalColor::default(),
            normal_more: None,
        });
        let mut menu = menu.clone();
        // A one-row highlight with colours 1 to 3 (as a subpicture's layers make).
        let layer = HighlightLayer {
            x: 0,
            y: 0,
            width: 4,
            height: 1,
            pixels: vec![0, 1, 2, 3],
            coverage: vec![0, 255, 255, 255],
        };
        let colours = IgColours::new(&menu, &layer);
        // Group 1 (the only one used): colour 2 in slots 9 / 10, the normal colour 2 in 11, colour 3 in 12 to 14.
        assert_eq!(colours.slots(State::Selected, 0), [0, 1, 9, 12]);
        assert_eq!(colours.slots(State::Activated, 0), [0, 2, 10, 13]);
        assert_eq!(colours.slots(State::Normal, 0), [0, 7, 11, 14]);
        assert_eq!(colours.slots(State::Selected, 1), [0, 3, 0, 0]);
        let palette = colours.palette(&menu, 480);
        assert_eq!(palette.len(), 1 + 14);
        let green = palette
            .iter()
            .find(|entry| entry.id == 9)
            .ok_or("entry 9")?;
        assert_eq!(green.alpha, 128);

        // Rich: 14 slots of 15 steps fit (210 ids).
        menu.rich_highlights = true;
        let rich = IgColours::new(&menu, &layer);
        assert_eq!(rich.steps, 15);
        assert_eq!(rich.palette(&menu, 480).len(), 1 + 14 * 15);
        // Three groups used: 22 slots, 11 steps each.
        menu.buttons.push(menu.buttons[0].clone());
        menu.buttons.push(menu.buttons[0].clone());
        menu.buttons[1].highlight_group = 2;
        menu.buttons[2].highlight_group = 3;
        let crowded = IgColours::new(&menu, &layer);
        assert_eq!(crowded.steps, 11);
        let ids = crowded.palette(&menu, 480);
        assert!(ids.iter().all(|entry| entry.id <= 22 * 11));
        Ok(())
    }

    /// M6.335: with rich-colour highlights, a PSD button's subpicture layers go to the disc in their own colours,
    /// as Encore writes them: a button with only a `(=1)` layer shows it when selected and activated; one with more
    /// layers shows `(=1)` normal, `(=2)` selected and `(=3)` activated (clear where it has none).
    #[test]
    fn rich_highlights_show_a_psd_buttons_layers_in_their_own_colours()
    -> Result<(), Box<dyn std::error::Error>> {
        use disccraft_project::{ColorLayer, Rect, Subpicture};
        let mut project = Project::default();
        let menu_id = project.add_menu(None)?;
        for x in [100, 200] {
            let rect = Rect {
                x,
                y: 100,
                w: 2,
                h: 1,
            };
            project.add_button(menu_id, String::new(), Some(rect), Link::Stop)?;
        }
        let (red, green, blue, white) = (
            [255, 0, 0, 255],
            [0, 255, 0, 128],
            [0, 0, 255, 255],
            [255, 255, 255, 255],
        );
        let layer =
            |left: [u8; 4], right: [u8; 4]| ColorLayer::from_rgba(2, 1, &[left, right].concat());
        let mut only = Subpicture::from_values(2, 1, &[1, 1]).ok_or("subpicture")?;
        only.color_layers = [layer(red, green), None, None];
        let mut three = Subpicture::from_values(2, 1, &[1, 3]).ok_or("subpicture")?;
        three.color_layers = [layer(blue, blue), None, layer([0; 4], white)];
        let menu = project.menu_mut(menu_id).ok_or("menu")?;
        menu.rich_highlights = true;
        menu.buttons.get_mut(0).ok_or("button")?.subpicture = Some(only);
        menu.buttons.get_mut(1).ok_or("button")?.subpicture = Some(three);
        let menu = menu.clone();
        let rendered = disccraft_menu::render_menu(&project, &menu)?;
        let commands = vec![Vec::new(); 2];
        let clip = super::MenuClip {
            menu: &menu,
            number: 0,
            commands: &commands,
            pages: None,
        };
        let units = super::build_ig_units(&project, &rendered, &clip, 0)?;
        let stream: Vec<u8> = units.iter().flat_map(|unit| unit.data.clone()).collect();
        let mut palette = std::collections::HashMap::new();
        let mut objects = std::collections::HashMap::new();
        for (kind, body) in disccraft_pgs::read::segments(&stream) {
            match kind {
                0x14 => {
                    for entry in body.get(2..).unwrap_or_default().as_chunks::<5>().0 {
                        palette.insert(entry[0], [entry[1], entry[2], entry[3], entry[4]]);
                    }
                }
                0x15 => {
                    let id = u16::from_be_bytes([body[0], body[1]]);
                    let width = u16::from_be_bytes([body[7], body[8]]);
                    let height = u16::from_be_bytes([body[9], body[10]]);
                    let pixels = disccraft_pgs::rle_decode(width, height, &body[11..])?;
                    objects.insert(id, pixels);
                }
                _ => {}
            }
        }
        // Each pixel's colour as the palette gives it.
        let entry = |colour: [u8; 4]| {
            let e = super::rgba_to_entry(0, colour, 480);
            [e.y, e.cr, e.cb, e.alpha]
        };
        let shown = |id: u16| -> Vec<Option<[u8; 4]>> {
            objects
                .get(&id)
                .map(|pixels| {
                    pixels
                        .iter()
                        .map(|pixel| (*pixel != 0).then(|| palette.get(pixel).copied()).flatten())
                        .collect()
                })
                .unwrap_or_default()
        };
        // Objects: 0 / 1 button 1's selected / activated, 2 / 3 button 2's, then 4 / 5 the normal ones.
        assert_eq!(shown(0), vec![Some(entry(red)), Some(entry(green))]);
        assert_eq!(shown(1), vec![Some(entry(red)), Some(entry(green))]);
        assert_eq!(shown(4), vec![None, None]);
        assert_eq!(shown(2), vec![None, None]);
        assert_eq!(shown(3), vec![None, Some(entry(white))]);
        assert_eq!(shown(5), vec![Some(entry(blue)), Some(entry(blue))]);
        // The buttons use their normal objects.
        let compositions = disccraft_pgs::read::interactive_compositions(&stream)?;
        let normals: Vec<u16> = compositions
            .first()
            .and_then(|composition| composition.pages.first())
            .map(|page| {
                page.buttons
                    .iter()
                    .map(|button| button.normal_object)
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(normals, vec![4, 5]);
        Ok(())
    }

    /// A rectangle of one colour.
    fn panel(rect: disccraft_project::Rect, color: [u8; 3]) -> disccraft_project::MenuGraphic {
        disccraft_project::MenuGraphic {
            rect,
            kind: disccraft_project::GraphicKind::Shape {
                shape: disccraft_project::ShapeKind::Rectangle,
                color,
            },
            opacity: 100,
            shadow: None,
            orientation: disccraft_project::Orientation::default(),
            hidden: false,
            locked: false,
            replacement: false,
            effects: disccraft_project::LayerEffects::default(),
        }
    }

    /// M6.896: a highlight that is not opaque on a picture of the page (a pop-up's panel): the button's state has the
    /// colour of the two together, where it had the highlight's alone and the video showed through.
    #[test]
    fn a_translucent_highlight_lets_the_pages_picture_through()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        project.settings.kind = disccraft_project::DiscKind::BluRay;
        let id = project.add_menu(None)?;
        let _ = project.add_button(id, "A".to_owned(), None, Link::Stop)?;
        let rect = |x, y, w, h| disccraft_project::Rect { x, y, w, h };
        // The panel covers the left half of the button.
        let graphic = panel(rect(0, 0, 140, 480), [0, 0, 200]);
        let mut group = HighlightGroup::new([200, 100, 0], [0, 200, 0]);
        group.selected_opacity = 40;
        group.activated_opacity = 0;
        let menu = project.menu_mut(id).ok_or("menu")?;
        menu.graphics.push(graphic);
        menu.color_set = Some(ColorSet {
            groups: [group; 3],
            normal: NormalColor::default(),
            normal_more: None,
        });
        let button = menu.buttons.get_mut(0).ok_or("button")?;
        button.label = String::new();
        button.rect = rect(100, 100, 80, 40);
        let menu = menu.clone();
        let commands = vec![Vec::new()];
        let (composition, palettes, objects) =
            super::pages_composition(&project, &[(&menu, commands.as_slice())], None)?;
        let button = composition
            .pages
            .first()
            .and_then(|page| page.buttons.iter().find(|button| button.id == 0))
            .ok_or("button")?;
        let colour = |object: u16, x: usize| -> Option<[u8; 4]> {
            let object = objects.iter().find(|found| found.id == object)?;
            // In the frame that is the highlight of a button without a text.
            let id = *object.pixels.get(usize::from(object.width) + x)?;
            let entry = palettes.first()?.1.iter().find(|entry| entry.id == id)?;
            Some(disccraft_pgs::entry_to_rgba(entry, 480))
        };
        let near = |found: Option<[u8; 4]>, wanted: [u8; 4]| {
            let close = |found: [u8; 4]| {
                let mut pairs = found.iter().zip(wanted);
                pairs.all(|(a, b)| a.abs_diff(b) <= 3)
            };
            assert!(found.is_some_and(close), "{found:?}, not {wanted:?}");
        };
        // On the panel: 40 % of the highlight and 60 % of the panel, opaque. Beside it: the highlight alone.
        near(colour(button.selected_object, 20), [80, 40, 120, 255]);
        near(colour(button.selected_object, 60), [200, 100, 0, 102]);
        // Activated, the highlight is not seen: the panel is.
        near(colour(button.activated_object, 20), [0, 0, 200, 255]);
        Ok(())
    }

    /// M6.897: a panel under buttons that are a few pixels apart and a few pixels off is seen everywhere, with no
    /// button selected and beside a selected one: it was left out of the gaps narrower than 8 pixels, and the video
    /// showed there.
    #[test]
    fn a_panel_is_seen_between_buttons_close_together() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        project.settings.kind = disccraft_project::DiscKind::BluRay;
        let id = project.add_menu(None)?;
        let rects = [(100, 100, 80, 40), (100, 144, 80, 40), (183, 103, 80, 40)];
        for _ in rects {
            let _ = project.add_button(id, "A".to_owned(), None, Link::Stop)?;
        }
        let rect = |(x, y, w, h)| disccraft_project::Rect { x, y, w, h };
        let panel = panel(rect((60, 60, 300, 200)), [0, 0, 200]);
        let menu = project.menu_mut(id).ok_or("menu")?;
        menu.graphics.push(panel);
        for (button, at) in menu.buttons.iter_mut().zip(rects) {
            button.label = String::new();
            button.rect = rect(at);
        }
        let menu = menu.clone();
        let commands = vec![Vec::new(); rects.len()];
        let (composition, _, objects) =
            super::pages_composition(&project, &[(&menu, commands.as_slice())], None)?;
        let page = composition.pages.first().ok_or("page")?;
        let mut seen = vec![0_usize; 720 * 480];
        for button in &page.buttons {
            let object = |id: u16| objects.iter().find(|object| object.id == id);
            let normal = object(button.normal_object).ok_or("normal")?;
            for other in [button.selected_object, button.activated_object] {
                let other = object(other).ok_or("state")?;
                assert_eq!((other.width, other.height), (normal.width, normal.height));
            }
            for (index, id) in normal.pixels.iter().enumerate() {
                let (x, y) = (
                    index % usize::from(normal.width),
                    index / usize::from(normal.width),
                );
                let at = (usize::from(button.y) + y) * 720 + usize::from(button.x) + x;
                *seen.get_mut(at).ok_or("outside")? += usize::from(*id != 0);
            }
        }
        for (at, count) in seen.iter().enumerate() {
            let (x, y) = (at % 720, at / 720);
            let inside = (60..360).contains(&x) && (60..260).contains(&y);
            assert_eq!(*count, usize::from(inside), "at {x}, {y}");
        }
        // The highlight is where the button is, as before.
        let mut buttons = page.buttons.iter().filter(|button| button.id < 3);
        let first = buttons.next().ok_or("button")?;
        let selected = objects
            .iter()
            .find(|object| object.id == first.selected_object);
        let selected = selected.ok_or("selected")?;
        let normal = objects
            .iter()
            .find(|object| object.id == first.normal_object);
        let normal = normal.ok_or("normal")?;
        let changed = selected.pixels.iter().zip(&normal.pixels).enumerate();
        let changed = changed.filter(|(_, (a, b))| a != b).map(|(index, _)| {
            let (x, y) = (
                index % usize::from(selected.width),
                index / usize::from(selected.width),
            );
            (usize::from(first.x) + x, usize::from(first.y) + y)
        });
        let changed: Vec<(usize, usize)> = changed.collect();
        assert_eq!(
            changed.iter().min_by_key(|at| at.1).map(|at| at.1),
            Some(100)
        );
        assert_eq!(changed.iter().map(|at| at.0).min(), Some(100));
        assert_eq!(changed.iter().map(|at| at.1).max(), Some(139));
        assert_eq!(changed.iter().map(|at| at.0).max(), Some(179));
        Ok(())
    }

    /// M6.895: the compositions of a menu, of a menu with pages and of a pop-up name the frame rate of the disc's
    /// video, and a set starts whole frames of it before it is shown.
    #[test]
    fn the_graphics_have_the_frame_rate_of_the_video() -> Result<(), Box<dyn std::error::Error>> {
        use disccraft_project::{BdVideo, VideoStandard};
        let mut project = disccraft_project::Project::default();
        project.settings.kind = disccraft_project::DiscKind::BluRay;
        let id = project.add_menu(None)?;
        let _ = project.add_button(id, "A".to_owned(), None, disccraft_project::Link::Stop)?;
        for (video, code, frame) in [
            (BdVideo::Sd, 4, 3003),
            (BdVideo::Hd1080i59, 4, 3003),
            (BdVideo::Hd1080i50, 3, 3600),
            (BdVideo::Hd1080p23, 1, 3754),
            (BdVideo::Hd1080p24, 2, 3750),
            (BdVideo::Hd720p59, 7, 1501),
            (BdVideo::Hd720p50, 6, 1800),
        ] {
            project.settings.bd_video = video;
            project.settings.standard = if matches!(code, 3 | 6) {
                VideoStandard::Pal
            } else {
                VideoStandard::Ntsc
            };
            let menu = project.menu(id).cloned().ok_or("menu")?;
            let rendered = disccraft_menu::render_menu(&project, &menu)?;
            let commands = vec![Vec::new()];
            let clip = super::MenuClip {
                menu: &menu,
                number: 0,
                commands: &commands,
                pages: None,
            };
            let pages = [(&menu, commands.as_slice())];
            for units in [
                super::build_ig_units(&project, &rendered, &clip, 900_000)?,
                super::popup_ig_units(&project, &pages, 900_000)?.0,
                // As early as its objects let it.
                super::popup_ig_units(&project, &pages, 0)?.0,
            ] {
                let stream: Vec<u8> = units.iter().flat_map(|unit| unit.data.clone()).collect();
                let compositions = disccraft_pgs::read::interactive_compositions(&stream)?;
                assert_eq!(compositions.first().map(|c| c.frame_rate_id), Some(code));
                let shown = units.first().ok_or("no units")?;
                assert_eq!((shown.pts - shown.dts) % frame, 0, "{video:?}");
            }
        }
        Ok(())
    }
}
