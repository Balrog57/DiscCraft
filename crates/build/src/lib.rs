//! DiscCraft build orchestration (L3).
//!
//! This crate turns a project document into a disc output folder. It is a thin
//! layer over format-specific builders and keeps engine/UI code free of build
//! implementation details.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use disccraft_udf::image::{
    DVD_ROOT_NAMES, ImageFile, dvd_file_order, unused_before, write_dvd_iso_spaced,
};
use disccraft_udf::tree::{TreeContent, TreeFile, write_udf250_iso_with_dirs};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use disccraft_bd::{BdBuildReport, build_bdmv_with};
/// A Blu-ray menu's pages built as one interactive composition (M10.26), for the preview.
/// A pop-up menu's pages built as one composition over the title (GitHub issue #13), for the preview.
pub use disccraft_bd::{PAGE_PICTURE_BUTTON, menu_page_groups, popup_page_groups};
pub use disccraft_dvd::TranscodeStatus;
/// Whether a video asset would fit a Blu-ray title in a format as it is (for a format being chosen).
pub use disccraft_dvd::video_fits_bluray_as;
/// Whether a video asset would fit a disc of a kind as it is (for the column of the other kind of disc).
pub use disccraft_dvd::video_fits_disc;
/// The usual target and peak bitrate (kbit/s) of HD video, MPEG-2 or H.264 (the New Project dialog says them).
pub use disccraft_dvd::{BdMismatch, BdVideoFormat, bd_mismatch, hd_default_kbps};
/// What a drawn subtitle track shows at one moment, as the disc draws it (the Monitor and the preview show that).
pub use disccraft_dvd::{CueColors, cues_drawn_at, subtitle_picture};
use disccraft_dvd::{DvdBuildReport, DvdError, build_video_ts_with};
/// What a track of a disc's own subtitle pictures (`.sup`, VobSub) shows, as the disc shows it.
pub use disccraft_dvd::{PictureTrack, SubtitlePicture, is_picture_track};
/// A slide's pan and zoom as the build moves its picture (the preview shows it the same way).
pub use disccraft_dvd::{SlideMotion, slide_motion};
/// Whether a video asset fits the project's disc as it is (a quality preset of its own transcodes it all the same), and
/// whether it goes on it as it is.
pub use disccraft_dvd::{asset_goes_as_is, video_fits_as_is};

/// The transcode status of every asset in `project` (`disccraft_dvd::transcode_status`). On an HD Blu-ray, a
/// video whose H.264 for the project's format is in `cache_dir` is [`TranscodeStatus::Transcoded`] (the DVD
/// status knows the MPEG-2 of an SD disc only).
#[must_use]
pub fn transcode_status(
    project: &Project,
    cache_dir: Option<&Path>,
) -> std::collections::BTreeMap<disccraft_project::AssetId, TranscodeStatus> {
    disccraft_dvd::sync_media_choices(project);
    let mut all = disccraft_dvd::transcode_status(project, cache_dir);
    // HD, or SD H.264 (M10.41): the Blu-ray build's own encodes.
    let hd = project.settings.bd_encodes_titles();
    if let (true, Some(cache)) = (hd, cache_dir) {
        for (asset, status) in &mut all {
            let video = project
                .assets
                .get(asset)
                .is_some_and(|asset| asset.kind == disccraft_project::AssetKind::Video);
            if video && *status == TranscodeStatus::Untranscoded {
                if disccraft_bd::hd_transcoded(project, cache, *asset) {
                    *status = TranscodeStatus::Transcoded;
                }
            } else if video && *status == TranscodeStatus::Transcoded {
                // An SD transcode left in the cache says nothing about the HD title.
                *status = TranscodeStatus::Untranscoded;
            }
        }
    }
    // A video whose transcoded files were located for this kind of disc (and are there) is transcoded, as in
    // Encore after Locate Transcoded File.
    for asset in project.assets.values() {
        let located = asset
            .located(project.settings.kind)
            .is_some_and(|located| Path::new(&located.video).is_file());
        if located {
            all.insert(asset.id, TranscodeStatus::Transcoded);
        }
    }
    all
}

/// Where a clip's disc video ([`disc_video`]) starts in the clip's own file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscVideoStart {
    /// At the file's start: the whole file was encoded (an SD disc's video, a located transcode).
    File,
    /// At the clip's in point: the clip's trimmed stretch alone was encoded (an HD Blu-ray's).
    InPoint,
}

/// M6.572: the video of clip `clip` of timeline `timeline` as the disc will carry it, when a build has made it: a
/// transcoded file located for the disc's kind (Encore's Locate Transcoded File), the HD Blu-ray's encode of the clip,
/// or the SD encode of the clip's file, each in the build's transcode cache `cache_dir` and for the project as it is
/// now. The Project Preview plays it so that what it shows is the disc's picture. `None` when the clip is not encoded
/// yet, or its file goes on the disc as it is (then the file itself is the disc's picture).
#[must_use]
pub fn disc_video(
    project: &Project,
    cache_dir: &Path,
    timeline: disccraft_project::TimelineId,
    clip: usize,
) -> Option<(PathBuf, DiscVideoStart)> {
    let asset = *project.timeline(timeline)?.videos().get(clip)?;
    if let Some(located) = project.assets.get(&asset)?.located(project.settings.kind)
        && Path::new(&located.video).is_file()
    {
        return Some((PathBuf::from(&located.video), DiscVideoStart::File));
    }
    disccraft_dvd::sync_media_choices(project);
    if project.settings.kind == disccraft_project::DiscKind::BluRay
        && project.settings.bd_encodes_titles()
    {
        return disccraft_bd::hd_clip_video(project, cache_dir, timeline, clip)
            .map(|es| (es, DiscVideoStart::InPoint));
    }
    disccraft_dvd::transcoded_video(project, cache_dir, asset)
        .map(|path| (path, DiscVideoStart::File))
}

/// The project as a build sees it: button transitions become hidden titles (Encore's button Transition),
/// transcoded files located for the disc's kind take their assets' place (Encore's Locate Transcoded File), and a
/// title of several clips without audio tracks gets its clips' own sound.
fn for_build(project: &Project) -> Result<Project, String> {
    project
        .with_transitions_expanded()
        .and_then(|expanded| expanded.with_located_transcodes())
        // A title of several clips without audio tracks plays its clips' own sound (M6.378).
        .map(|located| disccraft_dvd::with_clip_sounds(&located))
        .map_err(|error| error.to_string())
}
use disccraft_project::{BD_ROOT_NAMES, DiscKind, Project};

mod bd_folder;
mod layer;
mod placing;
mod source;
pub use layer::{
    LayerBreak, LayerBreakPlace, frame_90k, image_layer_break, layer_break_for, millis, time_text,
};
pub use source::{STEP_FILES, Source, build_from_source};

/// Supported build output kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputKind {
    /// Disc folder: `VIDEO_TS` for a DVD project, `BDMV` for a Blu-ray project.
    Folder,
    /// Disc image. DVD: UDF 1.02 + ISO 9660 bridge; the folder is built next to it (`<name>.files`) and goes once
    /// the image is written (M6.632: the transcode cache stays there).
    Iso,
    /// DDP image of a DVD, for replication (Encore's DDP Image): a folder holding the image as `MAIN.DAT` with
    /// `CONTROL.DAT` and `DDPID` (`disccraft_ddp`); the VIDEO_TS folder is built next to it (`<name>.files`) and
    /// goes once the image is written.
    /// Encore makes none for a Blu-ray.
    Ddp,
}

/// Build request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildOptions {
    /// Output kind.
    pub output: OutputKind,
    /// Output directory.
    pub path: PathBuf,
    /// A cache named for builds to share (the command line's `--cache`): transcoded media is kept there between
    /// builds and nothing is removed from it (see [`cache_dir`]).
    pub cache: Option<PathBuf>,
    /// DiscCraft's display language (ISO 639-1): the language of audio without its own when the project names
    /// none (`DiscSettings::audio_language`). `None` leaves such audio without a language.
    pub audio_language: Option<String>,
    /// M6.633: the cache of a saved project, beside its file ([`project_cache_dir`]): the transcodes stay with the
    /// project, and the output gets only the disc. Without it (a project not saved yet) the cache is beside the
    /// output.
    pub project_cache: Option<PathBuf>,
}

/// Build result.
#[derive(Clone, Debug, PartialEq)]
pub struct BuildReport {
    /// Written output path.
    pub output: PathBuf,
    /// Number of titles.
    pub titles: usize,
    /// Total chapters across titles.
    pub chapters: usize,
    /// Total bytes written.
    pub total_bytes: u64,
    /// Wall-clock build time in seconds.
    pub seconds: f64,
    /// The layer break of a dual-layer DVD image (DVD-9), read back from the image and written next to it as
    /// `<name>.layerbreak.txt`.
    pub layer_break: Option<LayerBreak>,
}

/// Asks the transcodes of the running build or Transcode Now to stop (Encore's Progress panel ▸ Stop). The job
/// ends with an error that [`was_stopped`] tells from a failure; what it had transcoded so far stays in the cache.
pub fn request_stop() {
    disccraft_dvd::request_stop();
    // An image that is being written stops at its next chunk (M6.278).
    disccraft_udf::request_cancel();
}

/// Whether `error` (of [`build`], [`build_with_progress`] or [`transcode_now`]) says the job was stopped.
#[must_use]
pub fn was_stopped(error: &str) -> bool {
    error.contains(disccraft_dvd::STOPPED) || error.contains(disccraft_udf::CANCELLED)
}

/// Progress panel ▸ Stop between the steps of a build that are not transcodes (before the image is written,
/// between the files of the ROM content): the build ends there. Writing the image itself is not interrupted.
fn stop_before_step() -> Result<(), String> {
    if disccraft_dvd::stop_requested() {
        return Err(disccraft_dvd::STOPPED.to_string());
    }
    Ok(())
}

/// Sets how many transcodes a build (and Transcode Now) runs at a time; 0 runs one for every core of the CPU.
pub fn set_parallel_transcodes(most: usize) {
    disccraft_dvd::set_parallel_transcodes(most);
}

/// The transcode cache a build with `options` uses: the cache named for builds to share; else the project's
/// ([`BuildOptions::project_cache`], M6.633); else `disccraft-cache` inside the disc folder (for an image, inside
/// the `<name>.files` folder built next to it).
#[must_use]
pub fn cache_dir(options: &BuildOptions) -> PathBuf {
    if let Some(cache) = options.cache.as_ref().or(options.project_cache.as_ref()) {
        return cache.clone();
    }
    output_cache_dir(options)
}

/// M6.633: where a saved project's transcodes are kept: `<name>.cache` beside the project file, a folder for each
/// kind of disc (a build keeps only what it uses, M6.630, so a DVD's and a Blu-ray's are kept apart).
#[must_use]
pub fn project_cache_dir(project_file: &Path, kind: DiscKind) -> PathBuf {
    project_cache_root(project_file).join(match kind {
        DiscKind::Dvd => "DVD",
        DiscKind::BluRay => "Blu-ray",
    })
}

/// The folder of a saved project's caches: `<name>.cache` beside the project file.
fn project_cache_root(project_file: &Path) -> PathBuf {
    let stem = project_file
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("project");
    project_file
        .parent()
        .unwrap_or(Path::new("."))
        .join(format!("{stem}.cache"))
}

/// M6.636: a project saved under another name or in another folder takes its transcodes along: `<old name>.cache`
/// becomes `<new name>.cache`. Nothing moves when there is none, when the new one is there already, or when it
/// cannot be renamed (another drive: the next build converts again). Returns whether it moved.
///
/// M6.685: while a build (or Transcode Now, or Render) works in it, it is not moved from under it: the move waits
/// until the job ends (and returns `false` now).
pub fn move_project_cache(old_file: &Path, new_file: &Path) -> bool {
    let (from, to) = (project_cache_root(old_file), project_cache_root(new_file));
    if wait_while_in_use(&from, &to, Move::Project) {
        return false;
    }
    move_project_now(&from, &to)
}

/// [`move_project_cache`] of the cache folder `from` to `to`, now.
fn move_project_now(from: &Path, to: &Path) -> bool {
    let same = |a: &Path, b: &Path| std::path::absolute(a).ok() == std::path::absolute(b).ok();
    if same(from, to) || !from.is_dir() || to.exists() {
        return false;
    }
    move_folder(from, to)
}

/// M6.636: a project saved for the first time takes the transcodes its builds kept beside the output (`old`,
/// `disccraft-cache`) into its own cache (`new`), and an image's `<name>.files` left empty goes. Returns whether
/// they moved. M6.685: not while a job works in `old` (the move waits until it ends, as [`move_project_cache`]).
pub fn adopt_output_cache(old: &Path, new: &Path) -> bool {
    if wait_while_in_use(old, new, Move::Adopt) {
        return false;
    }
    adopt_now(old, new)
}

/// [`adopt_output_cache`], now.
fn adopt_now(old: &Path, new: &Path) -> bool {
    if old == new || !old.is_dir() || new.exists() || !move_folder(old, new) {
        return false;
    }
    if let Some(files) = old.parent()
        && files
            .extension()
            .is_some_and(|extension| extension == "files")
        && std::fs::read_dir(files).is_ok_and(|mut entries| entries.next().is_none())
    {
        let _ = std::fs::remove_dir(files);
    }
    true
}

/// M6.685: the transcode caches the running jobs (builds, Transcode Now, Render) work in, as absolute paths (one
/// entry a job).
static CACHES_IN_USE: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// M6.685: the cache moves asked for while a job worked in the folder: `(from, to, what)`, made when no job works
/// in `from` any more.
static MOVES_WAITING: Mutex<Vec<(PathBuf, PathBuf, Move)>> = Mutex::new(Vec::new());

/// Which of the cache moves is waiting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Move {
    /// [`move_project_cache`].
    Project,
    /// [`adopt_output_cache`].
    Adopt,
}

/// A lock that a job that panicked while holding it did not leave unusable.
fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// `path` from the root (as given when it cannot be made so), for comparing folders however they were named.
fn from_root(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// M6.685: a running job's hold on its transcode cache: while it lasts, saving the project elsewhere does not move
/// the folder the job reads and writes (Save As in the middle of a build made the build fail when its transcodes
/// were no longer where it had put them); the move is made when the last job working there ends.
struct CacheInUse(PathBuf);

impl CacheInUse {
    fn new(cache: &Path) -> Self {
        let dir = from_root(cache);
        locked(&CACHES_IN_USE).push(dir.clone());
        Self(dir)
    }
}

impl Drop for CacheInUse {
    fn drop(&mut self) {
        {
            let mut in_use = locked(&CACHES_IN_USE);
            if let Some(at) = in_use.iter().position(|dir| *dir == self.0) {
                let _ = in_use.swap_remove(at);
            }
        }
        make_waiting_moves();
    }
}

/// Whether a running job works in `folder` or in a folder inside it.
fn in_use(folder: &Path) -> bool {
    let folder = from_root(folder);
    locked(&CACHES_IN_USE)
        .iter()
        .any(|dir| dir.starts_with(&folder))
}

/// When a job works in `from`, notes the move to `to` for when it ends and says so (`true`).
fn wait_while_in_use(from: &Path, to: &Path, what: Move) -> bool {
    // The waiting moves are locked before the jobs are looked at (as [`make_waiting_moves`] does), so a job that
    // ends meanwhile makes this move.
    let mut waiting = locked(&MOVES_WAITING);
    if !in_use(from) {
        return false;
    }
    waiting.push((from.to_path_buf(), to.to_path_buf(), what));
    true
}

/// Makes the waiting moves of the folders no job works in now.
fn make_waiting_moves() {
    let ready: Vec<(PathBuf, PathBuf, Move)> = {
        let mut waiting = locked(&MOVES_WAITING);
        let (ready, still): (Vec<_>, Vec<_>) =
            waiting.drain(..).partition(|(from, _, _)| !in_use(from));
        *waiting = still;
        ready
    };
    for (from, to, what) in ready {
        let _ = match what {
            Move::Project => move_project_now(&from, &to),
            Move::Adopt => adopt_now(&from, &to),
        };
    }
}

/// Renames the folder `from` to `to`, making `to`'s parent.
fn move_folder(from: &Path, to: &Path) -> bool {
    to.parent()
        .is_none_or(|parent| std::fs::create_dir_all(parent).is_ok())
        && std::fs::rename(from, to).is_ok()
}

/// The cache beside the output: `disccraft-cache` inside the disc folder, or inside `<name>.files` beside an image.
fn output_cache_dir(options: &BuildOptions) -> PathBuf {
    let folder = match options.output {
        OutputKind::Folder => options.path.clone(),
        OutputKind::Iso => image_folder(&options.path),
        OutputKind::Ddp => work_folder(&options.path),
    };
    folder.join("disccraft-cache")
}

/// The name of an image file without its extension (`disc` when it has none DiscCraft can read).
fn image_stem(image: &Path) -> &str {
    image.file_stem().and_then(|s| s.to_str()).unwrap_or("disc")
}

/// Where an image's disc folder is built: `<name>.files` beside it, the name shortened when the image's is near the
/// longest a folder keeps (M6.681: a 251–255 character image name could not have its `.files` folder).
fn image_folder(image: &Path) -> PathBuf {
    image.with_file_name(disccraft_project::fitted_name(image_stem(image), ".files"))
}

/// The note of a dual-layer image's layer break: `<name>.layerbreak.txt` beside the image (or the DDP folder),
/// fitted as [`image_folder`] is.
fn layer_break_note(beside: &Path, name: &str) -> PathBuf {
    beside.with_file_name(disccraft_project::fitted_name(name, ".layerbreak.txt"))
}

/// M6.681: what the output path cannot be, said before the long part of the build rather than at its end: an image
/// whose name is a folder there, a disc folder (or DDP folder) whose name is a file there, and (on Windows) a name in
/// the path that ends with a dot or a space, which Windows takes off when it makes the folder (the build then made
/// `out` for `out. ` and failed to find it).
fn check_output_path(options: &BuildOptions) -> Result<(), String> {
    let path = &options.path;
    if cfg!(windows)
        && let Some(name) = path.components().find_map(|part| match part {
            std::path::Component::Normal(name) => name
                .to_str()
                .filter(|name| name.ends_with('.') || name.ends_with(' ')),
            _ => None,
        })
    {
        return Err(format!(
            "{}: the name \"{name}\" ends with a dot or a space, which Windows does not keep; choose another name",
            path.display()
        ));
    }
    match options.output {
        OutputKind::Iso if path.is_dir() => Err(format!(
            "{}: a folder of that name is there; choose a file name for the image",
            path.display()
        )),
        OutputKind::Folder | OutputKind::Ddp if path.is_file() => Err(format!(
            "{}: a file of that name is there; choose a folder",
            path.display()
        )),
        _ => Ok(()),
    }
}

/// Build a disc output from a project.
pub fn build(project: &Project, options: &BuildOptions) -> Result<BuildReport, String> {
    build_with_progress(project, options, &mut |_, _| {})
}

/// Encore's Transcode Now: makes the transcodes a build with `options` would make, in that build's cache
/// ([`cache_dir`]), without writing a disc. With `only`, just those of the timelines that play that asset.
/// `progress` is called as in [`build_with_progress`].
///
/// # Errors
///
/// The first transcode that fails, as a build would say it.
pub fn transcode_now(
    project: &Project,
    options: &BuildOptions,
    only: Option<disccraft_project::AssetId>,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<(), String> {
    disccraft_dvd::clear_stop();
    disccraft_udf::clear_cancel();
    disccraft_dvd::sync_media_choices(project);
    let expanded = for_build(project)?;
    let cache = cache_dir(options);
    let _in_use = CacheInUse::new(&cache);
    match expanded.settings.kind {
        DiscKind::Dvd => disccraft_dvd::transcode_now(&expanded, &cache, only, progress)
            .map_err(|error| error.to_string()),
        DiscKind::BluRay => disccraft_bd::transcode_now(&expanded, &cache, only, progress)
            .map_err(|error| error.to_string()),
    }
}

/// What File ▸ Render makes ahead of a build (Encore: Render ▸ Project / Motion Menu / Slideshow).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Render {
    /// Everything a build would transcode (as Transcode Now of every asset).
    Project,
    /// The motion menus' pictures (`Some`: one menu); an HD Blu-ray's at its HD size (M6.387).
    MotionMenus(Option<disccraft_project::MenuId>),
    /// The slideshows (`Some`: one).
    Slideshows(Option<u64>),
}

/// The motion menu `menu` as File ▸ Render ▸ Motion Menu (or a build with `options`) left it in the build's cache,
/// when it is there and still the menu as it is, for the project preview to play (M6.334): its MPEG-2 video, or an
/// HD Blu-ray's pictures in a transport stream (M6.387). `None` for a menu not rendered.
#[must_use]
pub fn rendered_motion_menu(
    project: &Project,
    options: &BuildOptions,
    menu: disccraft_project::MenuId,
) -> Option<std::path::PathBuf> {
    let expanded = for_build(project).ok()?;
    let cache = cache_dir(options);
    match expanded.settings.kind {
        DiscKind::Dvd => disccraft_dvd::rendered_motion_menu(&expanded, menu, &cache),
        DiscKind::BluRay => disccraft_bd::rendered_motion_menu(&expanded, menu, &cache),
    }
}

/// File ▸ Render: makes `what` into the cache a build with `options` uses, so the build takes it as it is.
/// Returns how many items were made or found ready (0 for [`Render::Project`]).
///
/// # Errors
///
/// The first one that cannot be made, as a build would say it; stopped as [`was_stopped`] tells.
pub fn render(
    project: &Project,
    options: &BuildOptions,
    what: Render,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<usize, String> {
    if what == Render::Project {
        return transcode_now(project, options, None, progress).map(|()| 0);
    }
    disccraft_dvd::clear_stop();
    disccraft_udf::clear_cancel();
    disccraft_dvd::sync_media_choices(project);
    let expanded = for_build(project)?;
    let cache = cache_dir(options);
    let _in_use = CacheInUse::new(&cache);
    match what {
        Render::Project => Ok(0),
        Render::MotionMenus(only) => match expanded.settings.kind {
            DiscKind::Dvd => disccraft_dvd::render_motion_menus(&expanded, &cache, only, progress)
                .map_err(|error| error.to_string()),
            DiscKind::BluRay => {
                disccraft_bd::render_motion_menus(&expanded, &cache, only, progress)
                    .map_err(|error| error.to_string())
            }
        },
        Render::Slideshows(only) => match expanded.settings.kind {
            DiscKind::Dvd => disccraft_dvd::render_slideshows(&expanded, &cache, only, progress)
                .map_err(|error| error.to_string()),
            DiscKind::BluRay => disccraft_bd::render_slideshows(&expanded, &cache, only, progress)
                .map_err(|error| error.to_string()),
        },
    }
}

/// Encore's Revert to Original: removes `asset`'s transcodes from the cache a build with `options` uses, so that
/// its status is "Untranscoded" again and the next build (or Transcode Now) converts it anew. Returns how many
/// files went.
///
/// # Errors
///
/// When the asset does not exist or the cache folder cannot be read.
pub fn revert_to_original(
    project: &Project,
    options: &BuildOptions,
    asset: disccraft_project::AssetId,
) -> Result<usize, String> {
    let cache = cache_dir(options);
    match project.settings.kind {
        DiscKind::Dvd => disccraft_dvd::revert_transcodes(project, &cache, asset)
            .map_err(|error| error.to_string()),
        DiscKind::BluRay => disccraft_bd::revert_transcodes(project, &cache, asset)
            .map_err(|error| error.to_string()),
    }
}

/// The step [`build_with_progress`] names while it writes the disc image (after the folder).
pub const STEP_IMAGE: &str = "disc image";

/// Like [`build`], telling `progress` what it is doing as it goes: the name of the media it is transcoding (or
/// [`STEP_IMAGE`]) and how far that is, from 0 to 1. `progress` is called on the calling thread.
pub fn build_with_progress(
    project: &Project,
    options: &BuildOptions,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<BuildReport, String> {
    let started = Instant::now();
    disccraft_dvd::clear_stop();
    disccraft_udf::clear_cancel();
    disccraft_dvd::sync_media_choices(project);
    let mut expanded = for_build(project)?;
    if expanded.settings.audio_language.is_none() {
        expanded
            .settings
            .audio_language
            .clone_from(&options.audio_language);
    }
    let project = &expanded;

    let cache = cache_dir(options);
    let _in_use = CacheInUse::new(&cache);
    // M6.630: the build's own cache (not one named for builds to share) keeps only what this build uses.
    let tracking = options
        .cache
        .is_none()
        .then(|| disccraft_dvd::cache::track(&cache));
    let built = build_output(project, options, (cache.as_path(), started), progress);
    if built.is_ok()
        && let Some(tracking) = tracking
    {
        let _ = tracking.prune();
        if options.project_cache.is_some() {
            remove_output_cache(options);
        }
    }
    built
}

/// M6.633: a build whose cache is its project's leaves nothing beside the output: the cache earlier builds kept
/// there (`disccraft-cache` in the disc folder, or in `<name>.files` beside an image) goes, and so does a
/// `<name>.files` left empty.
fn remove_output_cache(options: &BuildOptions) {
    let old = output_cache_dir(options);
    if old == cache_dir(options) {
        return;
    }
    let _ = std::fs::remove_dir_all(&old);
    if !matches!(options.output, OutputKind::Folder)
        && let Some(files) = old.parent()
        && std::fs::read_dir(files).is_ok_and(|mut entries| entries.next().is_none())
    {
        let _ = std::fs::remove_dir(files);
    }
}

/// The build of [`build_with_progress`] after its preparation: the output `options` asks for.
fn build_output(
    project: &Project,
    options: &BuildOptions,
    at: (&Path, Instant),
    progress: &mut dyn FnMut(&str, f32),
) -> Result<BuildReport, String> {
    check_output_path(options)?;
    // The ROM content is read before the long part of the build, so a folder that is gone is said at once.
    let rom = rom_tree(project)?;
    // M6.691: and a name an image's file system cannot hold, which was said once the image was written (after
    // every transcode); a disc folder keeps it, as the disk it is on does.
    if matches!(options.output, OutputKind::Iso | OutputKind::Ddp) {
        check_rom_names(&rom)?;
    }
    match (project.settings.kind, options.output) {
        (DiscKind::Dvd, OutputKind::Folder) => {
            let mut report = build_dvd_folder(project, &options.path, at, progress)?;
            let rom_bytes = copy_rom(project, &rom, &options.path)
                .inspect_err(|_| unfinish_folder(&options.path, DiscKind::Dvd))?;
            report.total_bytes = report.total_bytes.saturating_add(rom_bytes);
            Ok(report)
        }
        (DiscKind::Dvd, OutputKind::Iso) => {
            build_dvd_iso(project, (&options.path, &rom), at, progress)
        }
        (DiscKind::BluRay, OutputKind::Folder) => {
            let mut report = build_bd_folder(project, &options.path, at, progress)?;
            let rom_bytes = copy_rom(project, &rom, &options.path)
                .inspect_err(|_| unfinish_folder(&options.path, DiscKind::BluRay))?;
            report.total_bytes = report.total_bytes.saturating_add(rom_bytes);
            Ok(report)
        }
        (DiscKind::BluRay, OutputKind::Iso) => {
            build_bd_iso(project, (&options.path, &rom), at, progress)
        }
        (DiscKind::Dvd, OutputKind::Ddp) => {
            build_dvd_ddp(project, (&options.path, &rom), at, progress)
        }
        (DiscKind::BluRay, OutputKind::Ddp) => Err(
            "a DDP image is made for a DVD only (as in Encore): build a Blu-ray folder or image"
                .to_string(),
        ),
    }
}

/// The name of a DDP image's folder (the disc's name when it has none).
fn ddp_name(dir: &Path) -> &str {
    dir.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or("disc")
}

/// Where a DDP image's VIDEO_TS folder is built: `<name>.files` beside the DDP folder.
fn work_folder(dir: &Path) -> PathBuf {
    dir.with_file_name(disccraft_project::fitted_name(ddp_name(dir), ".files"))
}

/// M6.684: the file a disc image is written to until it is whole: `<name>.part` beside it (`disc.iso.part`). A
/// build stopped, failed or ended with the program (closed, crashed) part way through the image never leaves a file
/// at the image's own name that is not a whole image, and the image an earlier build made stays until the new one
/// takes its place. One left by a build that ended with the program is written over by the next.
fn image_part(image: &Path) -> PathBuf {
    let name = image
        .file_name()
        .map_or_else(|| std::ffi::OsString::from("disc.iso"), ToOwned::to_owned);
    // M6.681: within the file system's 255 characters, as the image's other companions.
    match name.to_str() {
        Some(name) => image.with_file_name(disccraft_project::fitted_name(name, ".part")),
        None => {
            let mut name = name;
            name.push(".part");
            image.with_file_name(name)
        }
    }
}

/// Puts the whole image `part` in place of `image` (an earlier build's goes). When it cannot (the image is open in
/// a player), the part goes and the build says so.
fn publish_image(part: &Path, image: &Path) -> Result<(), String> {
    std::fs::rename(part, image).map_err(|error| {
        let _ = std::fs::remove_file(part);
        format!("ISO: {}: {error}", image.display())
    })
}

/// M6.632: once the image is written, the disc folder it was made from (`own`: `VIDEO_TS` / `BDMV`, as large as the
/// image) goes from `folder` (`<name>.files`); the build's transcode cache stays there for the next build, and the
/// folder goes when nothing is left in it (a cache of its own elsewhere). The preview reads the image itself.
fn remove_disc_folder(folder: &Path, own: &[&str]) {
    for name in own {
        let _ = std::fs::remove_dir_all(folder.join(name));
    }
    if std::fs::read_dir(folder).is_ok_and(|mut entries| entries.next().is_none()) {
        let _ = std::fs::remove_dir(folder);
    }
}

/// The project's ROM content (Encore's DVD-ROM / BD-ROM content: files a computer sees beside the video) as files
/// and folders of the disc's root; none when the project has none.
///
/// # Errors
///
/// As [`Project::disc_rom_content`].
fn rom_tree(project: &Project) -> Result<TreeContent, String> {
    let content = project.disc_rom_content()?;
    Ok(TreeContent {
        files: content
            .files
            .into_iter()
            .map(|file| TreeFile {
                path: file.path,
                source: file.source,
            })
            .collect(),
        folders: content.folders,
    })
}

/// The first ROM content file (or folder) whose path holds a name too long for a disc image's UDF file system (M6.691: 127
/// characters of a Japanese name, 254 of a Latin one), as the message the build gives.
fn check_rom_names(rom: &TreeContent) -> Result<(), String> {
    let files = rom.files.iter().map(|file| &file.path);
    match files.chain(&rom.folders).find(|path| {
        path.split('/')
            .any(|name| !disccraft_udf::desc::name_fits(name))
    }) {
        Some(path) => Err(format!(
            "ROM content: \"{path}\": a name is too long for a disc's file system ({}); shorten it",
            disccraft_udf::desc::NAME_LIMIT
        )),
        None => Ok(()),
    }
}

/// M6.689: a disc folder whose ROM content was cut short (stopped between its files, or a file that could not be
/// copied) is made to look as unfinished as one stopped before its navigation (M6.684): the file a player starts
/// from goes with its backup (DVD `VIDEO_TS/VIDEO_TS.IFO` and `.BUP`, Blu-ray `BDMV/index.bdmv` and
/// `BDMV/BACKUP/index.bdmv`), so neither a player nor a later step takes the folder for a whole disc. The streams and
/// the ROM files already copied stay; the next build writes over them.
fn unfinish_folder(root: &Path, kind: DiscKind) {
    let starts: &[&[&str]] = match kind {
        DiscKind::Dvd => &[&["VIDEO_TS", "VIDEO_TS.IFO"], &["VIDEO_TS", "VIDEO_TS.BUP"]],
        DiscKind::BluRay => &[&["BDMV", "index.bdmv"], &["BDMV", "BACKUP", "index.bdmv"]],
    };
    for parts in starts {
        let mut path = root.to_path_buf();
        path.extend(parts.iter());
        let _ = std::fs::remove_file(path);
    }
}

/// Copies a file with its date, as the disc images have it (M6.902): Windows does, the other systems do not.
fn copy_dated(from: &Path, to: &Path) -> std::io::Result<u64> {
    let copied = std::fs::copy(from, to)?;
    if let Ok(modified) = std::fs::metadata(from).and_then(|data| data.modified()) {
        let _ = std::fs::File::options()
            .write(true)
            .open(to)
            .and_then(|file| file.set_modified(modified));
    }
    Ok(copied)
}

/// Copies the ROM content into the disc folder `root` (beside `VIDEO_TS` / `BDMV`) and returns its bytes.
fn copy_rom(project: &Project, rom: &TreeContent, root: &Path) -> Result<u64, String> {
    if rom.files.is_empty() && rom.folders.is_empty() {
        return Ok(0);
    }
    // A disc folder inside the content folder would become part of the content of the next build.
    let content = project.settings.rom_content.as_deref().unwrap_or_default();
    if let (Ok(content), Ok(root)) = (Path::new(content).canonicalize(), root.canonicalize())
        && root.starts_with(&content)
    {
        return Err(
            "the output folder is inside the ROM content folder; choose another place".to_string(),
        );
    }
    for folder in &rom.folders {
        let mut target = root.to_path_buf();
        target.extend(folder.split('/'));
        std::fs::create_dir_all(&target)
            .map_err(|e| format!("ROM content: {}: {e}", target.display()))?;
    }
    let mut bytes = 0_u64;
    for file in &rom.files {
        stop_before_step()?;
        let mut target = root.to_path_buf();
        target.extend(file.path.split('/'));
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let same = matches!(
            (file.source.canonicalize(), target.canonicalize()),
            (Ok(source), Ok(target)) if source == target
        );
        let copied = if same {
            std::fs::metadata(&target).map(|metadata| metadata.len())
        } else {
            // M6.689: a copy that failed part way leaves no part of the file under its name.
            copy_dated(&file.source, &target).inspect_err(|_| {
                let _ = std::fs::remove_file(&target);
            })
        }
        .map_err(|e| format!("ROM content: {}: {e}", file.source.display()))?;
        bytes = bytes.saturating_add(copied);
    }
    Ok(bytes)
}

fn build_bd_folder(
    project: &Project,
    path: &Path,
    (cache, started): (&Path, Instant),
    progress: &mut dyn FnMut(&str, f32),
) -> Result<BuildReport, String> {
    match catch_unwind(AssertUnwindSafe(|| {
        build_bdmv_with(project, path, cache, &mut *progress)
    })) {
        Ok(Ok(report)) => Ok(report_from_bd(report, started)),
        Ok(Err(err)) => Err(err.to_string()),
        Err(_) => Err("internal error during build".to_string()),
    }
}

/// Build the `BDMV` folder next to the image (`<name>.files`), then write a UDF 2.50 image of it.
fn build_bd_iso(
    project: &Project,
    (iso, rom): (&Path, &TreeContent),
    (cache, started): (&Path, Instant),
    progress: &mut dyn FnMut(&str, f32),
) -> Result<BuildReport, String> {
    let stem = image_stem(iso);
    let folder = image_folder(iso);
    let mut report = build_bd_folder(project, &folder, (cache, started), progress)?;
    progress(STEP_IMAGE, 0.0);
    stop_before_step()?;
    let mut files = Vec::new();
    collect_tree(&folder, &folder.join("BDMV"), &mut files)?;
    // The directories that stay empty (AUXDATA, BDJO, JAR, META, CERTIFICATE) are in the image as in the folder.
    let mut dirs = Vec::new();
    collect_dirs(&folder, &folder.join("BDMV"), &mut dirs)?;
    // The BD-J signing folder (named CERTIFICATE on the disc). Not named so here: code scanning takes a variable
    // called that for a certificate, and the folder's path in an error message for one written to a log.
    // M6.754: with its files (`id.bdmv` and its copy in BACKUP, M6.626), which the image left out.
    let signing_folder = folder.join("CERTIFICATE");
    if signing_folder.is_dir() {
        dirs.push("CERTIFICATE".to_string());
        collect_dirs(&folder, &signing_folder, &mut dirs)?;
        collect_tree(&folder, &signing_folder, &mut files)?;
    }
    files.extend(rom.files.iter().cloned());
    dirs.extend(rom.folders.iter().cloned());
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    // M6.684: written beside the image and put in its place once whole.
    let part = image_part(iso);
    let iso_report = catch_unwind(AssertUnwindSafe(|| {
        write_udf250_iso_with_dirs(&files, &dirs, &disc_label(project, stem), &part, now)
    }))
    .map_err(|_| "internal error while writing the ISO image".to_string())
    .and_then(|written| written.map_err(|e| format!("ISO: {e}")))
    .inspect_err(|_| {
        // What was written of the image is no image: it is not left for a player to open. Nor is the disc folder
        // it was made from (M6.681: as large as the disc; the transcode cache in `<name>.files` stays).
        let _ = std::fs::remove_file(&part);
        remove_disc_folder(&folder, &BD_ROOT_NAMES);
    })?;
    publish_image(&part, iso)?;
    progress(STEP_IMAGE, 1.0);
    remove_disc_folder(&folder, &BD_ROOT_NAMES);
    report.output = iso.to_path_buf();
    report.total_bytes = u64::from(iso_report.sectors) * 2048;
    report.seconds = started.elapsed().as_secs_f64();
    Ok(report)
}

/// List every file below `dir` with its path relative to `root` ('/' separated).
fn collect_tree(root: &Path, dir: &Path, out: &mut Vec<TreeFile>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| format!("{}: {e}", dir.display()))?.path();
        if path.is_dir() {
            collect_tree(root, &path, out)?;
        } else {
            let relative = path
                .strip_prefix(root)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            let parts: Vec<String> = relative
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            out.push(TreeFile {
                path: parts.join("/"),
                source: path,
            });
        }
    }
    Ok(())
}

/// The directories under `dir` (paths relative to `root`, with `/`), whether files are in them or not.
fn collect_dirs(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| format!("{}: {e}", dir.display()))?.path();
        if path.is_dir() {
            let relative = path
                .strip_prefix(root)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            let parts: Vec<String> = relative
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            out.push(parts.join("/"));
            collect_dirs(root, &path, out)?;
        }
    }
    Ok(())
}

/// The volume label of an image: the disc name as it is, Japanese included (the UDF volume identifier keeps its
/// case, spaces and characters, as Encore writes it; the image writer makes the ISO 9660 one of d-characters from it,
/// or from the file name), at most 30 characters; the file name when the disc has no name.
fn disc_label(project: &Project, stem: &str) -> String {
    let name = project.settings.name.trim();
    if name.is_empty() {
        volume_label(stem)
    } else {
        name.chars().take(30).collect()
    }
}

/// The volume label made from an image's name, at most 32 characters: ASCII letters in upper case, digits, and (M6.681)
/// the letters and digits of other scripts as they are (a Japanese name was all `_`); anything else `_`. The image
/// keeps it as it is on UDF, and makes the ISO 9660 one its own way (d-characters).
fn volume_label(stem: &str) -> String {
    stem.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else if !c.is_ascii() && c.is_alphanumeric() {
                c
            } else {
                '_'
            }
        })
        .take(32)
        .collect()
}

fn report_from_bd(report: BdBuildReport, started: Instant) -> BuildReport {
    // Report the disc root (the folder that holds BDMV): players open that folder, not BDMV itself.
    let output = report
        .bdmv
        .parent()
        .map_or_else(|| report.bdmv.clone(), Path::to_path_buf);
    BuildReport {
        output,
        titles: report.titles.len(),
        chapters: report.titles.iter().map(|title| title.chapters).sum(),
        total_bytes: report.total_bytes,
        seconds: started.elapsed().as_secs_f64(),
        layer_break: None,
    }
}

fn build_dvd_folder(
    project: &Project,
    path: &Path,
    (cache, started): (&Path, Instant),
    progress: &mut dyn FnMut(&str, f32),
) -> Result<BuildReport, String> {
    let report = build_video_ts_checked(project, path, cache, progress)?;
    Ok(report_from_dvd(&report, started))
}

/// The VIDEO_TS build, with a panic reported as an error.
fn build_video_ts_checked(
    project: &Project,
    path: &Path,
    cache: &Path,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<DvdBuildReport, String> {
    let result = catch_unwind(AssertUnwindSafe(|| {
        build_video_ts_with(project, path, cache, &mut *progress)
    }));
    match result {
        Ok(Ok(report)) => Ok(report),
        Ok(Err(err)) => Err(dvd_error_message(project, &err)),
        Err(_) => Err("internal error during build".to_string()),
    }
}

fn build_dvd_iso(
    project: &Project,
    (iso, rom): (&Path, &TreeContent),
    (cache, started): (&Path, Instant),
    progress: &mut dyn FnMut(&str, f32),
) -> Result<BuildReport, String> {
    let stem = image_stem(iso);
    let folder = image_folder(iso);
    let dvd = build_video_ts_checked(project, &folder, cache, progress)?;
    let mut report = report_from_dvd(&dvd, started);
    progress(STEP_IMAGE, 0.0);
    stop_before_step()?;
    // M6.684: written beside the image and put in its place once whole (the layer break is found in it there).
    let part = image_part(iso);
    let (sectors, layer_break) = write_dvd_image_with_break(
        (project, &dvd),
        (&folder, rom, &disc_label(project, stem)),
        &part,
        &layer_break_note(iso, stem),
    )
    // M6.681: an image that could not be written leaves no disc folder beside it (the transcode cache stays).
    .inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
        remove_disc_folder(&folder, &DVD_ROOT_NAMES);
    })?;
    publish_image(&part, iso)?;
    progress(STEP_IMAGE, 1.0);
    remove_disc_folder(&folder, &DVD_ROOT_NAMES);
    report.output = iso.to_path_buf();
    report.total_bytes = u64::from(sectors) * 2048;
    report.layer_break = layer_break;
    report.seconds = started.elapsed().as_secs_f64();
    Ok(report)
}

/// The sectors of an ECC block: layer 0 of a dual-layer DVD (opposite track path) ends at the end of one (ECMA-267
/// §25), so its layer break is at the start of one.
const ECC_BLOCK_SECTORS: u32 = 16;

/// Writes the DVD image (as [`write_dvd_image`]) and, for a dual-layer one, chooses its layer break (as
/// [`layer::layer_break`], writing `note`) at the start of an ECC block: when the break's cell starts elsewhere, the
/// title set holding it is moved that many sectors later (a gap left before it in the image, its start moved in
/// `VIDEO_TS.IFO` / `.BUP`) and the image is written again. Returns the image's sectors and its layer break.
fn write_dvd_image_with_break(
    (project, dvd): (&Project, &disccraft_dvd::DvdBuildReport),
    (folder, rom, label): (&Path, &TreeContent, &str),
    image: &Path,
    note: &Path,
) -> Result<(u32, Option<layer::LayerBreak>), String> {
    let mut gaps: Vec<(String, u32)> = Vec::new();
    // A move can make the automatic choice another cell; a few tries settle it.
    for _ in 0..4 {
        let sectors = write_dvd_image(folder, rom, label, image, &gaps)?;
        let Some(found) = layer::layer_break(project, dvd, image, note, sectors)? else {
            return Ok((sectors, None));
        };
        let off = found.sector % ECC_BLOCK_SECTORS;
        if off == 0 {
            return Ok((sectors, Some(found)));
        }
        let vts = found
            .place
            .as_ref()
            .map(|place| place.vts)
            .ok_or_else(|| "the layer break is at no title cell's start".to_string())?;
        let gap = ECC_BLOCK_SECTORS - off;
        layer::shift_title_sets(&folder.join("VIDEO_TS"), vts, gap)?;
        let name = format!("VTS_{vts:02}_0.IFO");
        match gaps.iter_mut().find(|(file, _)| *file == name) {
            Some((_, sectors)) => *sectors = sectors.saturating_add(gap),
            None => gaps.push((name, gap)),
        }
    }
    let _ = std::fs::remove_file(image);
    Err("the layer break could not be put at the start of an ECC block".to_string())
}

/// Writes the DVD image of the built `folder` (its VIDEO_TS) and the ROM content to `image`, labelled `label`, with
/// `gaps` unused sectors before the named video files; returns its size in sectors. An image that fails is removed:
/// what was written of it is no image.
fn write_dvd_image(
    folder: &Path,
    rom: &TreeContent,
    label: &str,
    image: &Path,
    gaps: &[(String, u32)],
) -> Result<u32, String> {
    let video_ts = folder.join("VIDEO_TS");
    let names: Vec<String> = std::fs::read_dir(&video_ts)
        .map_err(|e| format!("{}: {e}", video_ts.display()))?
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    let files: Vec<ImageFile> = dvd_file_order(&names)
        .into_iter()
        .map(|name| ImageFile {
            source: video_ts.join(&name),
            name,
        })
        .collect();
    write_dvd_files(&files, rom, label, image, &unused_before(&files, gaps))
}

/// [`write_dvd_image`] of the video files `files` (named as on the disc, in the disc's order), each with `before`
/// unused sectors before it.
fn write_dvd_files(
    files: &[ImageFile],
    rom: &TreeContent,
    label: &str,
    image: &Path,
    before: &[u32],
) -> Result<u32, String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    catch_unwind(AssertUnwindSafe(|| {
        write_dvd_iso_spaced(files, before, rom, label, image, now)
    }))
    .map_err(|_| "internal error while writing the ISO image".to_string())
    .and_then(|written| written.map_err(|e| format!("ISO: {e}")))
    .map(|written| written.sectors)
    .inspect_err(|_| {
        let _ = std::fs::remove_file(image);
    })
}

/// Builds the VIDEO_TS folder beside `dir` (`<name>.files`), then writes the DDP image into `dir`: the disc image as
/// MAIN.DAT, then CONTROL.DAT and DDPID (Encore's DDP Image). A dual-layer disc's layer break is chosen as for an
/// image and written beside the folder (`<name>.layerbreak.txt`); its image is split between the layers' folders
/// (M14.4, [`disccraft_ddp::LAYER_FOLDERS`]).
fn build_dvd_ddp(
    project: &Project,
    (dir, rom): (&Path, &TreeContent),
    (cache, started): (&Path, Instant),
    progress: &mut dyn FnMut(&str, f32),
) -> Result<BuildReport, String> {
    let name = ddp_name(dir);
    let dvd = build_video_ts_checked(project, &work_folder(dir), cache, progress)?;
    let mut report = report_from_dvd(&dvd, started);
    progress(STEP_IMAGE, 0.0);
    stop_before_step()?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // What an earlier DDP image left in the folder goes first: it would not match the new image.
    let remove_all = || clear_ddp(dir);
    remove_all();
    let main = dir.join(disccraft_ddp::MAIN_FILE);
    let note = layer_break_note(dir, name);
    let (sectors, layer_break) = write_dvd_image_with_break(
        (project, &dvd),
        (&work_folder(dir), rom, &disc_label(project, name)),
        &main,
        &note,
    )
    // M6.681: and the VIDEO_TS folder it was being made from (the transcode cache stays).
    .inspect_err(|_| {
        remove_all();
        remove_disc_folder(&work_folder(dir), &DVD_ROOT_NAMES);
    })?;
    let layout = disccraft_ddp::Layout {
        sectors,
        layer_break: layer_break.as_ref().map(|found| found.sector),
    };
    let main_sectors = layout
        .main_sectors()
        .and_then(|main_sectors| disccraft_ddp::finish(dir, &layout).map(|()| main_sectors))
        .map_err(|error| error.to_string())
        .inspect_err(|_| {
            remove_all();
            remove_disc_folder(&work_folder(dir), &DVD_ROOT_NAMES);
        })?;
    progress(STEP_IMAGE, 1.0);
    remove_disc_folder(&work_folder(dir), &DVD_ROOT_NAMES);
    report.output = dir.to_path_buf();
    report.total_bytes = u64::from(main_sectors) * disccraft_ddp::SECTOR_BYTES;
    report.layer_break = layer_break;
    report.seconds = started.elapsed().as_secs_f64();
    Ok(report)
}

/// Takes out of `dir` what a DDP image puts there: MAIN.DAT, CONTROL.DAT, DDPID and a dual-layer image's folders.
fn clear_ddp(dir: &Path) {
    for file in [
        disccraft_ddp::MAIN_FILE,
        disccraft_ddp::CONTROL_FILE,
        disccraft_ddp::ID_FILE,
    ] {
        let _ = std::fs::remove_file(dir.join(file));
    }
    // A dual-layer image's folders (M14.4).
    for folder in disccraft_ddp::LAYER_FOLDERS {
        let _ = std::fs::remove_dir_all(dir.join(folder));
    }
}

fn report_from_dvd(report: &DvdBuildReport, started: Instant) -> BuildReport {
    let chapters = report.titles.iter().map(|title| title.chapters).sum();

    BuildReport {
        output: report.video_ts.clone(),
        titles: report.titles.len(),
        chapters,
        total_bytes: report.total_bytes,
        seconds: started.elapsed().as_secs_f64(),
        layer_break: None,
    }
}

fn dvd_error_message(_project: &Project, err: &DvdError) -> String {
    err.to_string()
}

#[cfg(test)]
mod tests {
    use super::{
        BuildOptions, OutputKind, adopt_output_cache, build, cache_dir, disc_label,
        move_project_cache, project_cache_dir,
    };
    use disccraft_project::{DiscKind, Project};
    use disccraft_udf::tree::{TreeContent, TreeFile};
    use std::error::Error;
    use std::path::{Path, PathBuf};

    #[test]
    fn the_volume_label_comes_from_the_disc_name() {
        let mut project = Project::default();
        assert_eq!(disc_label(&project, "my-disc"), "MY_DISC");
        // The disc name as it is (the UDF volume identifier; the ISO 9660 one is made from it by the image writer).
        project.settings.name = "Summer Trip 2026".to_owned();
        assert_eq!(disc_label(&project, "my-disc"), "Summer Trip 2026");
        // A Japanese name is kept (UDF holds it; ISO 9660 takes the file name).
        project.settings.name = "夏の旅行".to_owned();
        assert_eq!(disc_label(&project, "trip"), "夏の旅行");
        // No name: the file name.
        project.settings.name = "  ".to_owned();
        assert_eq!(disc_label(&project, "trip"), "TRIP");
        // At most 30 characters (a UDF dstring of 32 bytes).
        project.settings.name = "x".repeat(40);
        assert_eq!(disc_label(&project, "trip").len(), 30);
    }

    #[test]
    fn cache_dir_follows_the_output() {
        let folder = BuildOptions {
            output: OutputKind::Folder,
            path: PathBuf::from("out"),
            cache: None,
            audio_language: None,
            project_cache: None,
        };
        assert_eq!(cache_dir(&folder), Path::new("out").join("disccraft-cache"));
        let iso = BuildOptions {
            output: OutputKind::Iso,
            path: Path::new("out").join("movie.iso"),
            cache: None,
            audio_language: None,
            project_cache: None,
        };
        // A cache of its own (shared by builds).
        let shared = BuildOptions {
            cache: Some(PathBuf::from("cache")),
            ..iso.clone()
        };
        assert_eq!(cache_dir(&shared), Path::new("cache"));
        assert_eq!(
            cache_dir(&iso),
            Path::new("out").join("movie.files").join("disccraft-cache")
        );
        // M6.633: a saved project's own, beside its file, a folder for each kind of disc; a shared one still wins.
        let file = Path::new("work").join("Trip.dcproj");
        let own = project_cache_dir(&file, DiscKind::BluRay);
        assert_eq!(own, Path::new("work").join("Trip.cache").join("Blu-ray"));
        assert_eq!(
            project_cache_dir(&file, DiscKind::Dvd),
            Path::new("work").join("Trip.cache").join("DVD")
        );
        let saved = BuildOptions {
            project_cache: Some(own.clone()),
            ..iso.clone()
        };
        assert_eq!(cache_dir(&saved), own);
        let both = BuildOptions {
            cache: Some(PathBuf::from("cache")),
            ..saved
        };
        assert_eq!(cache_dir(&both), Path::new("cache"));
    }

    /// M6.636: a project saved elsewhere takes its cache along (not over one that is there); a project saved for
    /// the first time takes the cache beside the output, and an image's `<name>.files` left empty goes.
    #[test]
    fn a_projects_cache_goes_where_it_is_saved() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("move-project-cache")?;
        let (old, new) = (
            dir.join("Trip.dcproj"),
            dir.join("other").join("Trip 2.dcproj"),
        );
        let file = dir.join("Trip.cache").join("DVD").join("aaaa.m2v");
        std::fs::create_dir_all(file.parent().ok_or("parent")?)?;
        std::fs::write(&file, b"m2v")?;
        assert!(!move_project_cache(&old, &old), "the same file");
        assert!(move_project_cache(&old, &new));
        assert!(!dir.join("Trip.cache").exists());
        let moved = dir
            .join("other")
            .join("Trip 2.cache")
            .join("DVD")
            .join("aaaa.m2v");
        assert!(moved.is_file());
        // Not over a cache that is there already, nor when there is none.
        std::fs::create_dir_all(dir.join("Trip.cache"))?;
        assert!(!move_project_cache(&old, &new));
        assert!(!move_project_cache(
            &dir.join("None.dcproj"),
            &dir.join("Some.dcproj")
        ));

        let output = dir.join("out").join("disc.files").join("disccraft-cache");
        std::fs::create_dir_all(&output)?;
        std::fs::write(output.join("bbbb.m2v"), b"m2v")?;
        let own = project_cache_dir(&dir.join("New.dcproj"), DiscKind::BluRay);
        assert!(adopt_output_cache(&output, &own));
        assert!(own.join("bbbb.m2v").is_file());
        assert!(
            !dir.join("out").join("disc.files").exists(),
            "the empty .files went"
        );
        assert!(dir.join("out").is_dir());
        assert!(!adopt_output_cache(&output, &own), "nothing left to take");
        Ok(())
    }

    #[test]
    fn blu_ray_project_without_titles_fails() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        project.settings.kind = DiscKind::BluRay;
        let dir = std::env::temp_dir().join("disccraft-build-bd-empty");
        let options = BuildOptions {
            output: OutputKind::Folder,
            path: dir.clone(),
            cache: None,
            audio_language: None,
            project_cache: None,
        };
        let result = build(&project, &options);
        let _ = std::fs::remove_dir_all(&dir);
        match result {
            Ok(_) => Err("expected an empty Blu-ray project to fail".into()),
            Err(_) => Ok(()),
        }
    }

    /// M6.681: an image named near the 255 characters a folder keeps still gets its `<name>.files` folder and its
    /// layer-break note (the name shortened at a character); a usual name is as before.
    #[test]
    fn an_image_named_near_the_limit_gets_its_folder_and_note() {
        let short = Path::new("out").join("movie.iso");
        assert_eq!(
            super::image_folder(&short),
            Path::new("out").join("movie.files")
        );
        assert_eq!(
            super::layer_break_note(&short, "movie"),
            Path::new("out").join("movie.layerbreak.txt")
        );
        let stem = "映".repeat(251);
        let long = Path::new("out").join(format!("{stem}.iso"));
        for path in [
            super::image_folder(&long),
            super::layer_break_note(&long, &stem),
            super::work_folder(&Path::new("out").join(&stem)),
        ] {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            assert!(name.encode_utf16().count() <= 255, "{} units", name.len());
            assert!(name.starts_with('映'));
        }
    }

    /// M6.681: an image path that is a folder, a disc folder path that is a file, and (on Windows) a name ending
    /// with a dot or a space are refused before the build, naming the path; a usual path passes.
    #[test]
    fn an_output_path_that_cannot_be_written_is_refused_first() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("build-output-path")?;
        let folder = dir.path().join("taken.iso");
        std::fs::create_dir_all(&folder)?;
        let file = dir.path().join("taken");
        std::fs::write(&file, b"x")?;
        let options = |output, path: PathBuf| BuildOptions {
            output,
            path,
            cache: None,
            audio_language: None,
            project_cache: None,
        };
        let refused = |options: BuildOptions| super::check_output_path(&options).err();
        let said =
            refused(options(OutputKind::Iso, folder.clone())).ok_or("a folder as the image")?;
        assert!(
            said.contains("taken.iso") && said.contains("folder"),
            "{said}"
        );
        for output in [OutputKind::Folder, OutputKind::Ddp] {
            let said = refused(options(output, file.clone())).ok_or("a file as the folder")?;
            assert!(said.contains("taken") && said.contains("file"), "{said}");
        }
        let dotted = refused(options(
            OutputKind::Folder,
            dir.path().join("out. ").join("x"),
        ));
        assert_eq!(dotted.is_some(), cfg!(windows));
        assert!(
            refused(options(
                OutputKind::Folder,
                dir.path().join("新しい フォルダー")
            ))
            .is_none()
        );
        assert!(refused(options(OutputKind::Iso, dir.path().join("ディスク.iso"))).is_none());
        Ok(())
    }

    /// M6.691: an image whose ROM content holds a name its file system cannot hold is refused before anything is
    /// transcoded, naming the file (it was refused once the image was written; on a Blu-ray naming no file); a
    /// folder takes it. 127 Japanese characters fit, 128 do not.
    #[test]
    fn a_rom_name_too_long_for_an_image_is_refused_first() -> Result<(), Box<dyn Error>> {
        let file = |path: String| TreeFile {
            path,
            source: PathBuf::from("x"),
        };
        let content = |path: String| TreeContent {
            files: vec![file(path)],
            folders: Vec::new(),
        };
        let fits = content(format!("おまけ/{}.txt", "あ".repeat(123)));
        assert!(super::check_rom_names(&fits).is_ok());
        let long = format!("おまけ/写真/{}.txt", "あ".repeat(124));
        let said = super::check_rom_names(&content(long.clone()))
            .err()
            .ok_or("a name of 128 characters")?;
        assert!(said.contains(&long) && said.contains("too long"), "{said}");
        assert!(super::check_rom_names(&content(format!("a/{}", "x".repeat(255)))).is_err());
        // M6.791: a folder without files is on the disc too, so its name counts as well.
        let folder = TreeContent {
            files: Vec::new(),
            folders: vec!["あ".repeat(128)],
        };
        assert!(super::check_rom_names(&folder).is_err());

        // Through a build: the source is missing, so a build that got as far as transcoding would say that.
        let dir = disccraft_test_support::TempDir::new("build-rom-names")?;
        let content = dir.path().join("rom");
        std::fs::create_dir_all(&content)?;
        std::fs::write(content.join(format!("{}.txt", "あ".repeat(124))), b"x")?;
        let mut project = Project::default();
        let asset = project.add_asset(&dir.path().join("missing.mp4"))?;
        let timeline = project.add_timeline(asset, Some("Main".to_string()))?;
        project.settings.first_play = disccraft_project::Link::Timeline {
            id: timeline,
            chapter: 0,
        };
        project.settings.rom_content = Some(content.display().to_string());
        let options = |output, path: PathBuf| BuildOptions {
            output,
            path,
            cache: Some(dir.path().join("cache")),
            audio_language: None,
            project_cache: None,
        };
        for kind in [DiscKind::Dvd, DiscKind::BluRay] {
            project.settings.kind = kind;
            let said = super::build(
                &project,
                &options(OutputKind::Iso, dir.path().join("disc.iso")),
            )
            .err()
            .ok_or("an image with the long name")?;
            assert!(
                said.contains("ROM content") && said.contains("too long"),
                "{said}"
            );
            let folder = super::build(
                &project,
                &options(OutputKind::Folder, dir.path().join("disc")),
            )
            .err()
            .unwrap_or_default();
            assert!(!folder.contains("too long"), "{folder}");
        }
        Ok(())
    }

    /// M6.681: a label made from a Japanese image name keeps its letters (it was all `_`); ASCII is as before.
    #[test]
    fn a_label_from_a_japanese_name_keeps_its_letters() {
        assert_eq!(super::volume_label("my disc-1"), "MY_DISC_1");
        assert_eq!(super::volume_label("運動会２０２６"), "運動会２０２６");
        assert_eq!(super::volume_label("旅行 😀 ビデオ"), "旅行___ビデオ");
    }
}

/// Sectors a single-layer DVD holds (4.7 GB); larger DVD-9 images need a layer break.
pub const SINGLE_LAYER_SECTORS: u32 = 2_295_104;
/// Largest layer-0 size of a dual-layer DVD±R in sectors.
pub const LAYER0_MAX_SECTORS: u32 = 2_086_912;

/// Choose the layer break of a dual-layer image: the smallest cell start that keeps layer 0 at least as large as layer 1
/// (break ≥ half of the image) and fits layer 0. `cell_starts` are absolute image sectors.
pub fn choose_layer_break(total_sectors: u32, cell_starts: &[u32]) -> Option<u32> {
    let half = total_sectors.div_ceil(2);
    cell_starts
        .iter()
        .copied()
        .filter(|&s| s >= half && s <= LAYER0_MAX_SECTORS)
        .min()
}

#[cfg(test)]
mod layer_tests {
    use super::choose_layer_break;

    #[test]
    fn layer_break_is_the_first_cell_past_half() {
        let cells = [300, 1_500_000, 1_900_000, 2_050_000, 2_100_000];
        assert_eq!(choose_layer_break(3_800_000, &cells), Some(1_900_000));
        assert_eq!(choose_layer_break(4_000_000, &cells), Some(2_050_000));
        assert_eq!(choose_layer_break(4_400_000, &cells), None); // 2_200_000 > layer 0
    }
}
