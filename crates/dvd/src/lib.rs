//! DiscCraft DVD-Video VIDEO_TS builder for milestone M3.
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

pub mod cache;
mod menus;
pub use menus::{HdMotionMenu, MotionMenu, encode_hd_motion_menu, encode_motion_menu};
mod thumbnails;
pub use thumbnails::{ThumbnailFrame, still_thumbnails};
mod demux;
mod demux_mkv;
mod demux_mp4;
mod h264_cut;
mod output;
mod parental;
mod pgs_spu;
mod prepare;
mod preview;
mod sup;
mod vobsub;
pub use demux::same_rate as same_bd_rate;
pub use demux::{
    BdMismatch, BdVideoFormat, Passthrough, TsUnits, bd_mismatch, demux_h264_for_bd,
    demux_mpeg2_for_bd, demux_video_for_bd, h264_fits_bd, mpeg2_fits_bd, narrow_mpeg2_width,
    video_fits_bd,
};
pub use demux_mkv::H264Samples;
pub use h264_cut::{CutPoints, TrimmedPassthrough, bd_cut_points};
pub use prepare::{
    Estimate, HdBudget, LAYER0_MAX_SECTORS, LayerEstimate, TimelineRate, TranscodeStatus,
    asset_goes_as_is, encode_hd_slideshow, estimate, hd_budget, hd_default_kbps, mux_bytes,
    timeline_rates, transcode_status, transcoded_video, video_fits_as_is, video_fits_bluray_as,
    video_fits_disc,
};
pub use sup::PgSegment;

pub use preview::preview_model;
mod source;
pub mod streams;
pub use streams::{
    SubtitleCue, SubtitleTrack, TitleAudio, TitleSource, TitleStreams, load_title_streams,
    load_title_streams_for_hd, slide_subtitles_sized, subtitle_tracks_sized,
};
mod parallel;
pub use parallel::set_parallel_transcodes;

/// Asks the running transcodes to stop, lets them run again, and what a stopped one says: see
/// `disccraft_transcode::request_stop`.
pub use disccraft_transcode::{STOPPED, clear_stop, request_stop, stop_requested};

/// Tells the media reader what `project` chose for its files' pictures (Interpret Footage: a pixel aspect ratio
/// of the project's choosing), before the project is built, transcoded or asked for its transcode status. The
/// engine does the same for a project that is open.
pub fn sync_media_choices(project: &Project) {
    disccraft_transcode::set_pixel_aspects(project.pixel_aspects());
}

/// UOP0, Time play / Time search: prohibited in the first play PGC and in menus (it means nothing there), as
/// Encore writes them.
pub(crate) const UOP_TIME_PLAY: u32 = 0x0000_0001;
mod vmg;
mod vts;

use std::path::{Path, PathBuf};

use disccraft_ifo::{IfoError, Standard, TitleEntry, VmCommand, VmgMenus};
use disccraft_nav::{ChapterPlaylistNav, Cmd, CompiledNav, NavError, TitleNav, compile};
use disccraft_project::{
    DiscKind, Project, Slideshow, Tick, Timeline, TimelineId, VideoStandard, has_errors,
};
use disccraft_psmux::es::VideoStream;
use disccraft_psmux::mux::MuxError;
use thiserror::Error;

/// Errors returned while building a DVD-Video folder.
#[derive(Debug, Error)]
pub enum DvdError {
    /// Filesystem error.
    #[error("io error at {path:?}: {message}")]
    Io {
        /// Path involved in the failure.
        path: PathBuf,
        /// Human-readable message.
        message: String,
    },
    /// Input is understood but not supported.
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// Input is invalid or inconsistent.
    #[error("invalid: {0}")]
    Invalid(String),
    /// Program stream muxing failed.
    #[error("mux error: {0}")]
    Mux(String),
    /// IFO/BUP writing or validation failed.
    #[error("ifo error: {0}")]
    Ifo(String),
}

impl From<MuxError> for DvdError {
    fn from(err: MuxError) -> Self {
        Self::Mux(err.to_string())
    }
}

impl From<IfoError> for DvdError {
    fn from(err: IfoError) -> Self {
        Self::Ifo(err.to_string())
    }
}

/// Maps navigation compilation errors to invalid project errors.
impl From<NavError> for DvdError {
    fn from(err: NavError) -> Self {
        Self::Invalid(err.to_string())
    }
}

/// Create an I/O error with path context.
pub(crate) fn io_error(path: &Path, err: std::io::Error) -> DvdError {
    DvdError::Io {
        path: path.to_path_buf(),
        message: err.to_string(),
    }
}

/// Convert navigation command bytes to IFO VM commands.
pub(crate) fn vm_commands(cmds: &[Cmd]) -> Vec<VmCommand> {
    cmds.iter().copied().map(VmCommand).collect()
}

/// Per-title build result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleReport {
    /// Timeline id for timeline titles, slideshow id for slideshow titles, chapter playlist id for chapter
    /// playlist titles.
    pub timeline: u64,
    /// One-based title number (the TT_SRPT entry).
    pub title: u8,
    /// One-based VTS number.
    pub vts: u8,
    /// Number of chapters / cells.
    pub chapters: usize,
    /// Title VOBS sector count.
    pub sectors: u32,
    /// Title duration in 90 kHz ticks.
    pub duration_90k: u32,
    /// The cell (1-based, in the title's program chain) that starts at the manual layer break, when it is in this
    /// title.
    pub layer_break_cell: Option<u8>,
}

/// The frame (at the disc's rate) nearest to `ticks` from a title's start, and that frame's time in 90 kHz ticks:
/// where the build puts a chapter or the manual layer break.
#[must_use]
pub fn frame_of(ticks: i64, standard: disccraft_project::VideoStandard) -> (u64, u64) {
    let frame = prepare::frame_at(ticks, standard);
    let per_frame: u64 = match standard {
        disccraft_project::VideoStandard::Ntsc => 3_003,
        disccraft_project::VideoStandard::Pal => 3_600,
    };
    (frame, frame.saturating_mul(per_frame))
}

/// Complete VIDEO_TS build result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DvdBuildReport {
    /// Path to the written VIDEO_TS folder.
    pub video_ts: PathBuf,
    /// Titles in VTS order.
    pub titles: Vec<TitleReport>,
    /// Total bytes written.
    pub total_bytes: u64,
}

/// Built title reports and VMG inputs.
pub(crate) struct BuiltTitles {
    /// Per-title reports.
    pub(crate) reports: Vec<TitleReport>,
    /// VMG title search pointer entries.
    pub(crate) entries: Vec<TitleEntry>,
    /// VTS attribute blocks.
    pub(crate) attrs: Vec<Vec<u8>>,
    /// Total bytes written for all title sets.
    pub(crate) total_bytes: u64,
}

const MAX_CELLS: usize = 255;

/// Convert a project tick to a 27 MHz timestamp.
/// The lines a subpicture may cover on a frame `frame_height` lines high: 478 on 525/60 (NTSC), 573 on 625/50 (PAL).
/// (Wikipedia's DVD-Video article gives 720 x 478 and 720 x 537; 537 reads as 573 with two digits swapped, as the
/// 625/50 frame has 576 lines.)
pub(crate) fn subpicture_lines(frame_height: u16) -> u16 {
    if frame_height <= 480 { 478 } else { 573 }
}

/// Cuts the rows of a subpicture at `y` that fall below the area a subpicture may cover on a frame
/// `frame_height` lines high (see [`subpicture_lines`]).
pub(crate) fn fit_subpicture(bitmap: &mut disccraft_spu::Bitmap, y: u16, frame_height: u16) {
    let rows = subpicture_lines(frame_height).saturating_sub(y);
    if bitmap.height > rows {
        bitmap.height = rows.max(1);
        bitmap
            .pixels
            .truncate(usize::from(bitmap.width).saturating_mul(usize::from(bitmap.height)));
    }
}

pub fn ticks_to_27m(t: Tick) -> i64 {
    t.0.checked_div(9408).unwrap_or(i64::MIN)
}

/// Convert allowed region codes to the DVD prohibited-region mask.
pub fn region_mask(regions: &[u8]) -> u8 {
    if regions.is_empty() {
        return 0;
    }

    let mut mask = 0xffu8;
    for &region in regions {
        if (1..=8).contains(&region)
            && let Some(bit) = 1u8.checked_shl(u32::from(region - 1))
        {
            mask &= !bit;
        }
    }
    mask
}

/// Progress panel ▸ Stop while the titles are multiplexed: the build ends before the next title set is written
/// (one that is being written is finished first).
fn stop_between_titles() -> Result<(), DvdError> {
    if stop_requested() {
        return Err(DvdError::Unsupported(STOPPED.to_string()));
    }
    Ok(())
}

/// Build a DVD-Video folder from a project.
///
/// # Errors
///
/// Returns [`DvdError::Invalid`] for invalid projects or navigation,
/// [`DvdError::Unsupported`] for unsupported media, and I/O, mux, or IFO
/// errors when writing fails.
pub fn build_video_ts(project: &Project, out_dir: &Path) -> Result<DvdBuildReport, DvdError> {
    build_video_ts_with(
        project,
        out_dir,
        &out_dir.join("disccraft-cache"),
        &mut |_, _| {},
    )
}

/// Encore's Transcode Now: makes the transcodes a build of `project` would make and keeps them in `cache_dir`,
/// where the build then finds them. With `only`, just those of the timelines that play that asset. For a DVD, or
/// a Blu-ray with SD video (an HD Blu-ray's titles are made by `disccraft_bd::transcode_now`).
///
/// # Errors
///
/// As a build's transcodes: media that cannot be read or converted, and I/O errors.
pub fn transcode_now(
    project: &Project,
    cache_dir: &Path,
    only: Option<disccraft_project::AssetId>,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<(), DvdError> {
    let budget = prepare::budget(project)?;
    prepare::prepare_all_of(project, cache_dir, &budget, progress, true, only)
}

pub use disccraft_transcode::slideshow::Motion as SlideMotion;
pub use menus::{
    render_hd_motion_menus, render_motion_menus, rendered_hd_motion_menu, rendered_motion_menu,
};
pub use prepare::slide_motion;
pub use prepare::{revert_transcodes, undecodable_videos, with_clip_sounds};

/// File ▸ Render ▸ Slideshow: transcodes the slideshows (`only`: one of them) into `cache_dir`, at the rate the
/// whole project gives them, so a build with that cache takes them as they are. Returns how many.
///
/// # Errors
///
/// When a slideshow's pictures or sound cannot be read or encoded, or the cache cannot be written.
pub fn render_slideshows(
    project: &Project,
    cache_dir: &Path,
    only: Option<u64>,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<usize, DvdError> {
    let budget = prepare::budget(project)?;
    prepare::prepare_slideshows(project, cache_dir, &budget, progress, only)
}

/// Whether `timeline` plays `asset` (a video clip or an audio track).
#[must_use]
pub fn timeline_uses(
    timeline: &disccraft_project::Timeline,
    asset: disccraft_project::AssetId,
) -> bool {
    prepare::timeline_uses(timeline, asset)
}

/// Like [`build_video_ts`], with an explicit transcode cache folder and a progress callback
/// (`(asset name, fraction 0..=1)` while an asset is being transcoded).
pub fn build_video_ts_with(
    project: &Project,
    out_dir: &Path,
    cache_dir: &Path,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<DvdBuildReport, DvdError> {
    let (title_count, vts_count) = validate_project(project)?;
    let mut prep = PrepareCtx {
        cache_dir,
        budget: prepare::budget(project)?,
        progress,
    };
    // Transcode the titles in parallel first; the titles below then come from the cache.
    prepare::prepare_all(project, prep.cache_dir, &prep.budget, prep.progress)?;
    let nav = compile(project)?;

    let video_ts = output::prepare_video_ts(out_dir)?;
    let standard = ifo_standard(project.settings.standard);

    let menus = build_menus_if_needed(project, &nav, &video_ts, standard, cache_dir)?;
    let menu_bytes = menus.as_ref().map_or(0, |(_, bytes)| *bytes);
    let menus = menus.map(|(menus, _)| menus);

    let parental_blocks = parental::has_parental_blocks(project);
    let vmg_set_sectors =
        vmg::vmg_set_sectors(title_count, vts_count, menus.as_ref(), parental_blocks)?;
    let built = build_titles(
        project,
        &nav,
        &video_ts,
        standard,
        vmg_set_sectors,
        &mut prep,
    )?;

    let first_play = vm_commands(&nav.first_play);
    let vmg_bytes = vmg::write_vmg(
        &video_ts,
        &built.entries,
        &built.attrs,
        (standard, project.menus_wide()),
        (&first_play, nav.first_play_prohibited_ops),
        menus,
        (&project.settings.regions, parental_blocks),
    )?;

    let total_bytes = built
        .total_bytes
        .checked_add(menu_bytes)
        .and_then(|x| x.checked_add(vmg_bytes))
        .ok_or_else(|| DvdError::Invalid("total byte count overflow".to_string()))?;

    Ok(DvdBuildReport {
        video_ts,
        titles: built.reports,
        total_bytes,
    })
}

/// Validate project-level constraints. Returns the title count (timelines, slideshows and chapter playlists)
/// and the title set count (timelines and slideshows: a chapter playlist shares its master's title set).
pub(crate) fn validate_project(project: &Project) -> Result<(usize, usize), DvdError> {
    if project.settings.kind != DiscKind::Dvd {
        return Err(DvdError::Unsupported(
            "only DVD-Video projects are supported".to_string(),
        ));
    }
    validate_contents(project)
}

/// [`validate_project`] without the disc kind: the project passes its check and has 1 to 99 titles.
pub(crate) fn validate_contents(project: &Project) -> Result<(usize, usize), DvdError> {
    validate_contents_allowing(project, &[])
}

/// [`validate_contents`], with the errors of the codes `allowed` let through (the Project Preview tries a disc
/// whose buttons overlap, as Encore's does; the build still refuses it). The errors are named by their messages.
pub(crate) fn validate_contents_allowing(
    project: &Project,
    allowed: &[&str],
) -> Result<(usize, usize), DvdError> {
    let problems: Vec<_> = project
        .check()
        .into_iter()
        .filter(|problem| !allowed.contains(&problem.code.as_str()))
        .collect();
    if has_errors(&problems) {
        let errors: Vec<&str> = problems
            .iter()
            .filter(|problem| problem.severity == disccraft_project::Severity::Error)
            .map(|problem| problem.message.as_str())
            .collect();
        return Err(DvdError::Invalid(format!(
            "the project check found errors: {}",
            errors.join("; ")
        )));
    }

    let vts_count = project
        .timelines
        .len()
        .checked_add(project.slideshows.len())
        .ok_or_else(|| DvdError::Invalid("too many titles".to_string()))?;
    let title_count = vts_count
        .checked_add(project.chapter_playlists.len())
        .ok_or_else(|| DvdError::Invalid("too many titles".to_string()))?;

    if vts_count == 0 || title_count > 99 {
        return Err(DvdError::Invalid(
            "DVD projects require between 1 and 99 titles".to_string(),
        ));
    }

    Ok((title_count, vts_count))
}

/// Build menu tables only when menus or hidden PGCs exist.
fn build_menus_if_needed(
    project: &Project,
    nav: &CompiledNav,
    video_ts: &Path,
    standard: Standard,
    cache_dir: &Path,
) -> Result<Option<(VmgMenus, u64)>, DvdError> {
    if project.menus.is_empty() && nav.hidden.is_empty() && nav.menus.is_empty() {
        return Ok(None);
    }

    let (menus, bytes) = menus::build_menus(project, nav, video_ts, standard, cache_dir)?;
    Ok(Some((menus, bytes)))
}

/// Inputs for turning assets into DVD-compliant streams (see `prepare.rs`).
struct PrepareCtx<'a> {
    cache_dir: &'a Path,
    budget: prepare::Budget,
    progress: &'a mut dyn FnMut(&str, f32),
}

struct BuildAccumulator {
    next_start: u32,
    reports: Vec<TitleReport>,
    /// Title search pointer entries with their title numbers (title sets are built in VTS order, which is not
    /// title order once chapter playlists join their master's title set).
    entries: Vec<(u8, TitleEntry)>,
    attrs: Vec<Vec<u8>>,
    total_bytes: u64,
    index: usize,
}

fn build_titles(
    project: &Project,
    nav: &CompiledNav,
    video_ts: &Path,
    standard: Standard,
    vmg_set_sectors: u32,
    prep: &mut PrepareCtx<'_>,
) -> Result<BuiltTitles, DvdError> {
    let total_titles = project
        .timelines
        .len()
        .checked_add(project.slideshows.len())
        .ok_or_else(|| DvdError::Invalid("too many titles".to_string()))?;

    let mut acc = BuildAccumulator {
        next_start: vmg_set_sectors,
        reports: Vec::with_capacity(total_titles),
        entries: Vec::with_capacity(total_titles),
        attrs: Vec::with_capacity(total_titles),
        total_bytes: 0,
        index: 0,
    };

    build_timeline_titles(project, nav, video_ts, standard, prep, &mut acc)?;
    build_slideshow_titles(project, nav, video_ts, standard, prep, &mut acc)?;

    acc.entries.sort_by_key(|(title, _)| *title);
    for (index, (title, _)) in acc.entries.iter().enumerate() {
        if usize::from(*title) != index.saturating_add(1) {
            return Err(DvdError::Invalid(
                "title numbers are not contiguous".to_string(),
            ));
        }
    }
    acc.reports.sort_by_key(|report| report.title);

    Ok(BuiltTitles {
        reports: acc.reports,
        entries: acc.entries.into_iter().map(|(_, entry)| entry).collect(),
        attrs: acc.attrs,
        total_bytes: acc.total_bytes,
    })
}

fn build_timeline_titles(
    project: &Project,
    nav: &CompiledNav,
    video_ts: &Path,
    standard: Standard,
    prep: &mut PrepareCtx<'_>,
    acc: &mut BuildAccumulator,
) -> Result<(), DvdError> {
    for timeline in project.timelines.values() {
        let vts = next_vts(acc)?;
        // M13.17: a timeline with parental chapters is built extended by its alternatives, as a parental block.
        let extended = parental::extended_timeline(
            project,
            timeline,
            (prep.cache_dir, &prep.budget),
            prep.progress,
        )?;
        let (source_timeline, plan) = match &extended {
            Some((extended, plan)) => (extended, Some(plan)),
            None => (timeline, None),
        };
        let prepared = prepare::prepare_title(
            project,
            source_timeline,
            prep.cache_dir,
            &prep.budget,
            prep.progress,
        )?;
        let loaded = source::load_title(
            project,
            source_timeline,
            project.settings.standard,
            &prepared,
        )?;
        let title_nav = nav_title(nav, timeline)?;
        let extras: Vec<&ChapterPlaylistNav> = nav
            .chapter_playlists
            .iter()
            .filter(|extra| extra.timeline == timeline.id)
            .collect();
        stop_between_titles()?;
        let built =
            vts::build_title_set(&loaded, video_ts, vts, standard, title_nav, (&extras, plan))?;

        let start = record_built(
            acc,
            timeline.id.0,
            title_nav.title,
            vts,
            built.title_set_sectors,
            built.chapters,
            built.chapters_u16,
            built.vobs_sectors,
            built.duration_90k,
            built.vts_attr_block,
            built.total_bytes,
        )?;
        // The title's mask: its parental block's PGCs' parental IDs (M13.17).
        if let Some((_, entry)) = acc.entries.last_mut() {
            entry.parental_mask = built.parental_mask;
        }
        // The title's report (just recorded) says where the manual layer break's cell is.
        if let Some(report) = acc.reports.last_mut() {
            report.layer_break_cell = loaded
                .layer_break_cell
                .and_then(|cell| u8::try_from(cell.saturating_add(1)).ok());
        }
        for (extra, nav_extra) in built.extras.iter().zip(&extras) {
            acc.reports.push(TitleReport {
                timeline: nav_extra.chapter_playlist,
                title: nav_extra.title,
                vts,
                chapters: extra.chapters,
                sectors: built.vobs_sectors,
                duration_90k: extra.duration_90k,
                layer_break_cell: None,
            });
            acc.entries.push((
                nav_extra.title,
                TitleEntry {
                    chapters: extra.chapters_u16,
                    vts,
                    vts_ttn: nav_extra.vts_ttn,
                    vts_start_sector: start,
                    parental_mask: 0,
                },
            ));
        }
    }

    Ok(())
}

fn build_slideshow_titles(
    project: &Project,
    nav: &CompiledNav,
    video_ts: &Path,
    standard: Standard,
    prep: &mut PrepareCtx<'_>,
    acc: &mut BuildAccumulator,
) -> Result<(), DvdError> {
    for id in slideshow_ids(project) {
        let vts = next_vts(acc)?;
        let slideshow = project
            .slideshows
            .get(&id)
            .ok_or_else(|| DvdError::Invalid("slideshow does not exist".to_string()))?;

        let prepared = prepare::prepare_slideshow(
            project,
            slideshow,
            prep.cache_dir,
            &prep.budget,
            prep.progress,
        )?;
        let loaded =
            load_slideshow_title(project, slideshow, project.settings.standard, &prepared)?;
        let title_nav = slideshow_title_nav(nav, id)?;
        stop_between_titles()?;
        let built =
            vts::build_title_set(&loaded, video_ts, vts, standard, &title_nav, (&[], None))?;

        let _ = record_built(
            acc,
            slideshow.id,
            title_nav.title,
            vts,
            built.title_set_sectors,
            built.chapters,
            built.chapters_u16,
            built.vobs_sectors,
            built.duration_90k,
            built.vts_attr_block,
            built.total_bytes,
        )?;
    }

    Ok(())
}

fn next_vts(acc: &mut BuildAccumulator) -> Result<u8, DvdError> {
    let vts = vts_number(acc.index)?;
    acc.index = acc
        .index
        .checked_add(1)
        .ok_or_else(|| DvdError::Invalid("title index overflow".to_string()))?;
    Ok(vts)
}

/// Records a built title set and its first title; returns the title set's start sector.
#[allow(clippy::too_many_arguments)]
fn record_built(
    acc: &mut BuildAccumulator,
    timeline_id: u64,
    title: u8,
    vts: u8,
    title_set_sectors: u32,
    chapters: usize,
    chapters_u16: u16,
    vobs_sectors: u32,
    duration_90k: u32,
    vts_attr_block: Vec<u8>,
    built_total_bytes: u64,
) -> Result<u32, DvdError> {
    let start = acc.next_start;
    acc.next_start = acc
        .next_start
        .checked_add(title_set_sectors)
        .ok_or_else(|| DvdError::Invalid("disc sector count overflow".to_string()))?;

    acc.reports.push(TitleReport {
        timeline: timeline_id,
        title,
        vts,
        chapters,
        sectors: vobs_sectors,
        duration_90k,
        layer_break_cell: None,
    });

    acc.entries.push((
        title,
        TitleEntry {
            chapters: chapters_u16,
            vts,
            vts_ttn: 1,
            vts_start_sector: start,
            parental_mask: 0,
        },
    ));

    acc.attrs.push(vts_attr_block);

    acc.total_bytes = acc
        .total_bytes
        .checked_add(built_total_bytes)
        .ok_or_else(|| DvdError::Invalid("total byte count overflow".to_string()))?;

    Ok(start)
}

/// Find compiled navigation for one timeline.
fn nav_title<'a>(nav: &'a CompiledNav, timeline: &Timeline) -> Result<&'a TitleNav, DvdError> {
    nav.titles
        .iter()
        .find(|title| title.timeline == timeline.id)
        .ok_or_else(|| DvdError::Invalid("missing compiled title".to_string()))
}

fn slideshow_title_nav(nav: &CompiledNav, slideshow: u64) -> Result<TitleNav, DvdError> {
    let entry = nav
        .slideshows
        .iter()
        .find(|entry| entry.slideshow == slideshow)
        .ok_or_else(|| DvdError::Invalid("missing compiled slideshow".to_string()))?;

    Ok(TitleNav {
        timeline: TimelineId(slideshow),
        title: entry.title,
        pre: entry.pre.clone(),
        post: entry.post.clone(),
        // Slideshows have no menu remote.
        menu_remote: Vec::new(),
        prohibited_ops: 0,
    })
}

pub(crate) fn slideshow_ids(project: &Project) -> Vec<u64> {
    let mut ids: Vec<u64> = project.slideshows.keys().copied().collect();
    ids.sort_unstable();
    ids
}

pub(crate) fn load_slideshow_title(
    project: &Project,
    slideshow: &Slideshow,
    standard: VideoStandard,
    prepared: &prepare::PreparedTitle,
) -> Result<source::LoadedTitle, DvdError> {
    let (video, video_data) = source::load_video(&prepared.video_path)?;

    validate_video(&video, standard)?;
    let first_pts = first_pts(&video)?;
    let durations = prepare::effective_slide_durations(project, slideshow)?;
    let cell_starts = slideshow_cell_starts(&durations)?;

    let soundtrack = prepared
        .transcoded_audio
        .as_ref()
        .ok_or_else(|| DvdError::Invalid("slideshow audio missing".to_string()))?;
    let audio = vec![source::load_soundtrack(
        soundtrack,
        first_pts,
        source::audio_language(project),
    )?];

    // Encore's "Create Subtitle": the name of each slide that asks for it, shown while the slide is up.
    let mut subpictures = Vec::new();
    let mut subtitle_languages = Vec::new();
    // The show's own colour set, or the default one.
    let slide_colors = slideshow.subtitle_colors.unwrap_or_default();
    if slideshow.slides.iter().any(|slide| slide.subtitle) {
        let height = if standard == VideoStandard::Ntsc {
            480
        } else {
            576
        };
        let mut units = Vec::new();
        let mut at = 0_i64;
        for (slide, duration) in slideshow.slides.iter().zip(&durations) {
            let start = Tick(at);
            at = at.saturating_add(duration.0);
            let name = project.slide_subtitle_text(slide);
            if !name.is_empty() {
                let cue = disccraft_menu::subtitle::Cue {
                    start,
                    end: Tick(at),
                    text: name,
                    look: disccraft_project::CueLook::default(),
                    image: None,
                };
                units.push(source::subtitle_unit_styled(
                    &cue,
                    first_pts,
                    height,
                    source::slide_cue_style(slide),
                    source::spu_look(&slide_colors, slide.subtitle_group),
                )?);
            }
        }
        subpictures.push(units);
        subtitle_languages.push(source::audio_language(project));
    }

    let program_cells = (0..cell_starts.len()).collect();
    Ok(source::LoadedTitle {
        video,
        video_data,
        audio,
        cell_starts,
        program_cells,
        layer_break_cell: None,
        first_pts,
        ntsc: standard == VideoStandard::Ntsc,
        wide: project.settings.widescreen,
        subpictures,
        subtitle_languages,
        palette: source::subtitle_palette(&slide_colors),
        // 手動で進める: そのスライドのセルを無限の静止にして、リモコンの次へ / 決定で進む（スライドショー全体か、
        // スライドごと）。
        cell_stills: slideshow
            .held_slides()
            .into_iter()
            .map(|held| if held { 0xFF } else { 0 })
            .collect(),
    })
}

/// The cells' start times (27 MHz) from the slides' (built) durations.
fn slideshow_cell_starts(durations: &[Tick]) -> Result<Vec<i64>, DvdError> {
    if durations.is_empty() {
        return Err(DvdError::Invalid("slideshow has no slides".to_string()));
    }
    if durations.len() > MAX_CELLS {
        return Err(DvdError::Unsupported("too many slides".to_string()));
    }

    let mut starts = Vec::with_capacity(durations.len());
    let mut elapsed = 0i64;

    for (index, duration) in durations.iter().enumerate() {
        if duration.0 < 0 {
            return Err(DvdError::Invalid(
                "slide duration must not be negative".to_string(),
            ));
        }

        if index == 0 {
            starts.push(0);
        } else {
            let time = ticks_to_27m(Tick(elapsed));
            if time < 0 {
                return Err(DvdError::Invalid("slide start time overflow".to_string()));
            }
            if let Some(prev) = starts.last().copied()
                && prev >= time
            {
                return Err(DvdError::Invalid(
                    "slide start times must be strictly increasing".to_string(),
                ));
            }
            starts.push(time);
        }

        elapsed = elapsed
            .checked_add(duration.0)
            .ok_or_else(|| DvdError::Invalid("slide duration overflow".to_string()))?;
    }

    Ok(starts)
}

fn validate_video(video: &VideoStream, standard: VideoStandard) -> Result<(), DvdError> {
    let sequence = &video.sequence;
    let (want_width, want_height, want_rate) = match standard {
        VideoStandard::Ntsc => (720u16, 480u16, 4u8),
        VideoStandard::Pal => (720u16, 576u16, 3u8),
    };

    if sequence.width != want_width {
        return Err(DvdError::Unsupported(format!(
            "video width {} is not {want_width} for {standard:?}",
            sequence.width
        )));
    }
    if sequence.height != want_height {
        return Err(DvdError::Unsupported(format!(
            "video height {} is not {want_height} for {standard:?}",
            sequence.height
        )));
    }
    if sequence.frame_rate_code != want_rate {
        return Err(DvdError::Unsupported(format!(
            "video frame_rate_code {} is not {want_rate} for {standard:?}",
            sequence.frame_rate_code
        )));
    }
    if sequence.aspect_code != 2 && sequence.aspect_code != 3 {
        return Err(DvdError::Unsupported(
            "DVD video must be 4:3 (aspect_code 2) or 16:9 (aspect_code 3)".to_string(),
        ));
    }

    let bit_rate = u64::from(sequence.bit_rate_400)
        .checked_mul(400)
        .ok_or_else(|| DvdError::Invalid("video bit rate overflow".to_string()))?;
    if bit_rate > 9_800_000 {
        return Err(DvdError::Unsupported(format!(
            "video bit rate {bit_rate} exceeds DVD maximum 9800000"
        )));
    }

    Ok(())
}

fn first_pts(video: &VideoStream) -> Result<i64, DvdError> {
    video
        .pictures
        .iter()
        .map(|picture| picture.pts)
        .min()
        .ok_or_else(|| DvdError::Invalid("video has no pictures".to_string()))
}

/// Convert a zero-based timeline index to a one-based VTS number.
fn vts_number(index: usize) -> Result<u8, DvdError> {
    let value = index
        .checked_add(1)
        .ok_or_else(|| DvdError::Invalid("timeline index overflow".to_string()))?;

    u8::try_from(value)
        .map_err(|_| DvdError::Invalid("too many timelines for one byte VTS ids".to_string()))
}

/// Convert the project video standard to the IFO standard.
fn ifo_standard(standard: VideoStandard) -> Standard {
    match standard {
        VideoStandard::Ntsc => Standard::Ntsc,
        VideoStandard::Pal => Standard::Pal,
    }
}

#[cfg(test)]
mod tests {
    use super::{region_mask, slideshow_cell_starts, ticks_to_27m};
    use disccraft_project::{Project, Tick};
    use std::error::Error;
    use std::path::Path;

    const TICKS_PER_SECOND: i64 = 254_016_000_000;

    #[test]
    fn ticks_to_27m_one_second() {
        assert_eq!(ticks_to_27m(Tick(254_016_000_000)), 27_000_000);
    }

    #[test]
    fn region_masks() {
        assert_eq!(region_mask(&[]), 0x00);
        assert_eq!(region_mask(&[2]), 0xFD);
    }

    #[test]
    fn slideshow_cell_starts_cumulative() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let asset = project.add_asset(Path::new("slide.png"))?;
        let id = project.add_slideshow(None)?;

        project.add_slide(id, asset, Tick(2 * TICKS_PER_SECOND))?;
        project.add_slide(id, asset, Tick(3 * TICKS_PER_SECOND))?;
        project.add_slide(id, asset, Tick(4 * TICKS_PER_SECOND))?;

        let starts = {
            let slideshow = project.slideshow(id).ok_or("missing slideshow")?;
            let durations: Vec<Tick> = slideshow
                .slides
                .iter()
                .map(|slide| slide.duration)
                .collect();
            slideshow_cell_starts(&durations)?
        };

        assert_eq!(
            starts,
            vec![
                0,
                ticks_to_27m(Tick(2 * TICKS_PER_SECOND)),
                ticks_to_27m(Tick(5 * TICKS_PER_SECOND)),
            ]
        );

        Ok(())
    }
}

/// What is wrong with the chapters of the DVD's timelines whose video is passed through (an MPEG-2 elementary stream
/// that needs no transcode): a chapter starts a cell at the GOP whose first picture is shown nearest its time, so
/// that GOP must be closed, and two chapters cannot share one. One message for each such chapter (empty for a
/// Blu-ray, and for video that is transcoded, which gets a GOP of its own at every chapter).
pub fn passthrough_chapter_problems(project: &Project) -> Vec<String> {
    if project.settings.kind != disccraft_project::DiscKind::Dvd {
        return Vec::new();
    }
    let mut problems = Vec::new();
    for timeline in project.timelines.values() {
        let Some(asset) = project.assets.get(&timeline.video) else {
            continue;
        };
        let path = Path::new(asset.path.as_str());
        // Transcoded all the same (a DVD preset of its own): its chapters get GOPs of their own.
        if !prepare::passes_through(project, path) {
            continue;
        }
        // A raw elementary stream is scanned; a program or transport stream's index already has its GOPs.
        let gops = if prepare::is_passthrough(path, project.settings.standard) {
            match disccraft_transcode::mpeg2_gop_starts(path) {
                Ok(Some(gops)) => gops,
                _ => continue,
            }
        } else {
            match prepare::container_video(path, project.settings.standard) {
                Some((_, gops)) => gops,
                None => continue,
            }
        };
        problems.extend(chapter_gop_problems(
            &timeline.name,
            &timeline.chapters,
            &gops,
        ));
    }
    problems
}

/// [`passthrough_chapter_problems`] of one timeline, its video's GOPs given as (display start in seconds, closed).
fn chapter_gop_problems(
    timeline: &str,
    chapters: &[disccraft_project::Chapter],
    gops: &[(f64, bool)],
) -> Vec<String> {
    let mut problems = Vec::new();
    let mut previous: Option<usize> = None;
    for (index, chapter) in chapters.iter().enumerate() {
        let seconds = chapter.time.0 as f64 / 254_016_000_000.0;
        // The nearest GOP, the first of equally near ones (as the multiplexer picks it).
        let Some(nearest) = gops
            .iter()
            .enumerate()
            .min_by(|(a_index, a), (b_index, b)| {
                (a.0 - seconds)
                    .abs()
                    .total_cmp(&(b.0 - seconds).abs())
                    .then(a_index.cmp(b_index))
            })
            .map(|(gop, _)| gop)
        else {
            break;
        };
        let number = index + 1;
        if previous.is_some_and(|previous| nearest <= previous) {
            problems.push(format!(
                "timeline \"{timeline}\": chapters {} and {number} fall in the same GOP of the passed-through video",
                number - 1
            ));
        } else if index > 0 && !gops.get(nearest).is_some_and(|gop| gop.1) {
            let closed: Vec<f64> = gops.iter().filter(|gop| gop.1).map(|gop| gop.0).collect();
            let before = closed.iter().rev().find(|&&time| time <= seconds);
            let after = closed.iter().find(|&&time| time > seconds);
            let near = match (before, after) {
                (Some(before), Some(after)) => format!("{} or {}", clock(*before), clock(*after)),
                (Some(time), None) | (None, Some(time)) => clock(*time),
                (None, None) => "none in the video".to_string(),
            };
            problems.push(format!(
                "timeline \"{timeline}\": chapter {number} ({}) is not at a closed GOP of the passed-through video, \
                 so it cannot start a cell there; the nearest closed GOPs start at {near}",
                clock(seconds)
            ));
        }
        previous = Some(nearest);
    }
    problems
}

/// `seconds` as H:MM:SS.mmm.
fn clock(seconds: f64) -> String {
    let millis = (seconds.max(0.0) * 1000.0).round() as u64;
    format!(
        "{}:{:02}:{:02}.{:03}",
        millis / 3_600_000,
        millis / 60_000 % 60,
        millis / 1000 % 60,
        millis % 1000
    )
}

#[cfg(test)]
mod passthrough_chapter_tests {
    use super::chapter_gop_problems;
    use disccraft_project::{Chapter, Tick};

    fn chapter(seconds: f64) -> Chapter {
        Chapter {
            time: Tick((seconds * 254_016_000_000.0) as i64),
            name: String::new(),
            poster: None,
        }
    }

    #[test]
    fn chapters_must_fall_on_distinct_closed_gops() {
        // GOPs every half second; only those on whole seconds are closed.
        let gops: Vec<(f64, bool)> = (0..10)
            .map(|index| (f64::from(index) * 0.5, index % 2 == 0))
            .collect();
        // Chapters on closed GOPs (1 s, and 2.1 s, nearest to the closed one at 2 s) are fine.
        assert!(
            chapter_gop_problems("t", &[chapter(0.0), chapter(1.0), chapter(2.1)], &gops)
                .is_empty()
        );
        // 1.5 s is an open GOP: the closed ones around it are named.
        let open = chapter_gop_problems("t", &[chapter(0.0), chapter(1.5)], &gops);
        assert_eq!(open.len(), 1);
        assert!(open[0].contains("chapter 2 (0:00:01.500)"), "{}", open[0]);
        assert!(
            open[0].contains("0:00:01.000 or 0:00:02.000"),
            "{}",
            open[0]
        );
        // Two chapters nearest to the same GOP.
        let same = chapter_gop_problems("t", &[chapter(0.0), chapter(1.0), chapter(1.1)], &gops);
        assert_eq!(same.len(), 1);
        assert!(same[0].contains("chapters 2 and 3"), "{}", same[0]);
    }
}
