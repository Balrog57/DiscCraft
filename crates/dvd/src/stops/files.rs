//! The files a disc is made of that are not there, or that cannot be read (M6.867).

use super::{BuildStop, StopItem};
use crate::prepare;
use crate::source::{SubtitleFile, subtitle_file};
use disccraft_project::GraphicKind;
use disccraft_project::{AssetId, MenuBackground, Project, SubtitleTrack};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// What the disc takes from a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    /// Its video.
    Video,
    /// Its sound, for a track of a timeline (some kinds of it go on the disc as they are).
    Track,
    /// Its sound, to be decoded for a menu or a slideshow.
    Sound,
    /// Its picture, for a menu.
    Picture,
    /// Its picture, for a slide.
    Slide,
    /// Its subtitles.
    Subtitles,
}

/// What the disc takes from the project's files.
fn parts(project: &Project) -> BTreeMap<AssetId, BTreeSet<Part>> {
    let mut parts: BTreeMap<AssetId, BTreeSet<Part>> = BTreeMap::new();
    let mut takes = |asset: AssetId, part| {
        let _ = parts.entry(asset).or_default().insert(part);
    };
    for timeline in project.timelines.values() {
        let alternatives = timeline.parental_chapters.iter();
        let alternatives = alternatives.map(|chapter| chapter.alternative);
        timeline
            .videos()
            .into_iter()
            .chain(alternatives)
            .for_each(|asset| takes(asset, Part::Video));
        let sounds = timeline.audio.iter().flat_map(|track| track.assets());
        sounds.for_each(|asset| takes(asset, Part::Track));
        let subtitles = timeline.subtitles.iter().map(|track| track.asset);
        subtitles.for_each(|asset| takes(asset, Part::Subtitles));
    }
    for slideshow in project.slideshows.values() {
        let slides = slideshow.slides.iter().map(|slide| slide.asset);
        slides.for_each(|asset| takes(asset, Part::Slide));
        let sounds = slideshow.audio_list().into_iter();
        sounds.for_each(|asset| takes(asset, Part::Sound));
    }
    for menu in project.menus.values() {
        match &menu.background {
            MenuBackground::Color { .. } => {}
            MenuBackground::Image { asset } => takes(*asset, Part::Picture),
            MenuBackground::Video { asset, layers, .. } => {
                takes(*asset, Part::Video);
                layers.iter().for_each(|asset| takes(*asset, Part::Picture));
            }
        }
        if let Some(asset) = menu.audio {
            takes(asset, Part::Sound);
        }
        for graphic in &menu.graphics {
            if let GraphicKind::Image { asset } = graphic.kind {
                takes(asset, Part::Picture);
            }
        }
        for button in &menu.buttons {
            if let Some(asset) = button.transition {
                takes(asset, Part::Video);
            }
        }
    }
    parts
}

/// The files the disc is made of that are not there ("is offline", as the project's own check has it for one that was
/// gone when the project was opened), or that cannot be read at all: an empty file, one cut short, one that is something
/// else than its name says.
pub(super) fn check(project: &Project, stops: &mut Vec<BuildStop>) {
    // (One after another: a reader may share its work out among the threads of the pool and wait for it, holding the
    // file another check on that thread would wait for.)
    for (id, parts) in &parts(project) {
        if let Some((code, text)) = problem(project, *id, parts) {
            stops.push(BuildStop {
                code,
                item: StopItem::Asset(*id),
                text,
            });
        }
    }
}

/// The code and the words of what is wrong with the file of `id`, of which the disc takes `parts`.
fn problem(
    project: &Project,
    id: AssetId,
    parts: &BTreeSet<Part>,
) -> Option<(&'static str, String)> {
    let asset = project.assets.get(&id)?;
    let media = asset.media_file();
    // Subtitles edited here are the project's own: their file is not read.
    let edited = asset.cues.is_some() && subtitle_file(&media) == SubtitleFile::Text;
    let file_needed = !edited || parts.iter().any(|part| *part != Part::Subtitles);
    if file_needed && !media.is_file() {
        return Some(("assetOffline", "is offline".to_owned()));
    }
    let reason =
        parts.iter().find_map(|part| match part {
            Part::Video => {
                let probed = disccraft_transcode::probe_video(&media);
                probed.err().map(|error| error.to_string())
            }
            Part::Track => prepare::sound_problem(&media),
            Part::Sound => {
                let probed = disccraft_transcode::probe_audio_seconds(&media);
                probed.err().map(|error| error.to_string())
            }
            Part::Picture => picture_problem(&media, "menupicture1", || {
                match disccraft_menu::image_rgb(project, id) {
                    Some(_) => Ok(()),
                    None => Err("no picture in it".to_owned()),
                }
            }),
            Part::Slide => picture_problem(&media, "slidepicture1", || {
                disccraft_transcode::slide_decodes(&media).map_err(|error| error.to_string())
            }),
            Part::Subtitles => subtitles_problem(project, id),
        })?;
    Some(("unreadableFile", format!("cannot be read: {reason}")))
}

/// Why the picture file at `path` cannot be shown. Most are known to be whole by their first and last bytes; the others
/// are decoded with `decode`, and that one decodes is remembered as `blob`.
fn picture_problem(
    path: &Path,
    blob: &str,
    decode: impl Fn() -> Result<(), String>,
) -> Option<String> {
    if looks_whole(path) || disccraft_transcode::cached_blob(blob, path).is_some() {
        return None;
    }
    match decode() {
        Ok(()) => {
            disccraft_transcode::store_blob(blob, path, b"1");
            None
        }
        Err(reason) => Some(reason),
    }
}

/// Whether the file at `path` starts as a JPEG (one cut short still shows what there is of it), or starts and ends as a
/// PNG (one cut short does not).
fn looks_whole(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let ends = || -> std::io::Result<([u8; 8], [u8; 12])> {
        let mut file = std::fs::File::open(path)?;
        let (mut head, mut tail) = ([0; 8], [0; 12]);
        file.read_exact(&mut head)?;
        let _ = file.seek(SeekFrom::End(-12))?;
        file.read_exact(&mut tail)?;
        Ok((head, tail))
    };
    ends().is_ok_and(|(head, tail)| {
        head.starts_with(&[0xFF, 0xD8, 0xFF])
            || (head == *b"\x89PNG\r\n\x1A\n" && tail.get(4..8) == Some(b"IEND"))
    })
}

/// Why a disc's own subtitles, the stream `stream` of the VobSub or the PGS file `path`, cannot be read (M6.907). That
/// they can is remembered: they are read whole, and Project Check asks after every change.
fn disc_subtitles_problem(path: &Path, kind: SubtitleFile, stream: u8) -> Option<String> {
    let blob = format!("discsubtitles1s{stream}");
    // A VobSub's subtitles are in the file beside the one the asset names.
    let beside = (kind == SubtitleFile::VobSub).then(|| path.with_extension("sub"));
    let files = || std::iter::once(path).chain(beside.as_deref());
    if files().all(|file| disccraft_transcode::cached_blob(&blob, file).is_some()) {
        return None;
    }
    let read = match kind {
        SubtitleFile::VobSub => crate::vobsub::read_vobsub(path, stream).map(drop),
        _ => crate::sup::read_sup(path).map(drop),
    };
    match read {
        Ok(()) => {
            files().for_each(|file| disccraft_transcode::store_blob(&blob, file, b"1"));
            None
        }
        Err(reason) => Some(reason.to_string()),
    }
}

/// Why the subtitles of the asset `id` cannot be drawn: their file is no text, or a picture one shows is not there; or
/// it is no VobSub or PGS file though its name says so.
fn subtitles_problem(project: &Project, id: AssetId) -> Option<String> {
    let asset = project.assets.get(&id)?;
    let of_it = |track: &&SubtitleTrack| track.asset == id;
    let timelines = project.timelines.values();
    let mut tracks = timelines
        .flat_map(|timeline| timeline.subtitles.iter())
        .filter(of_it);
    let media = asset.media_file();
    let kind = subtitle_file(&media);
    if kind != SubtitleFile::Text {
        return tracks.find_map(|track| disc_subtitles_problem(&media, kind, track.stream));
    }
    tracks.find_map(|track| {
        let cues = disccraft_menu::subtitle_file::track_cues(track, asset, &project.settings);
        match cues {
            Err(error) => Some(error.to_string()),
            Ok(cues) => cues
                .into_iter()
                .filter_map(|(_, cue)| cue.image)
                .find(|image| !Path::new(&image.path).is_file())
                .map(|image| format!("its picture {} is not there", image.path)),
        }
    })
}
