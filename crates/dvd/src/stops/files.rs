//! The files a disc is made of that are not there, or that cannot be read (M6.867).

use super::{BuildStop, StopItem};
use crate::dts_track::DtsTrack;
use crate::prepare;
use crate::source::{SubtitleFile, subtitle_file};
use disccraft_project::GraphicKind;
use disccraft_project::{
    AssetId, DiscKind, MenuBackground, Project, SubtitleTrack, Timeline, TimelineId,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// What the disc takes from a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    /// Its video.
    Video,
    /// Its sound stream of this number, for a track of a timeline (some kinds of it go on the disc as they are).
    Track(u32),
    /// The sound of a video, for the title it plays in without an audio track (M6.962).
    Title,
    /// The sound of a video that stands in for a part of a title.
    Own,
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
        for asset in alternatives.map(|chapter| chapter.alternative) {
            takes(asset, Part::Video);
            takes(asset, Part::Own);
        }
        for asset in timeline.videos() {
            takes(asset, Part::Video);
            if timeline.audio.is_empty() {
                takes(asset, Part::Title);
            }
        }
        for track in &timeline.audio {
            let sounds = track.assets();
            sounds.for_each(|asset| takes(asset, Part::Track(track.stream)));
        }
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
    parts.iter().find_map(|part| {
        // M6.962: sound that has to be decoded and cannot be: said as what it is.
        let undecoded = match part {
            Part::Track(stream) => prepare::undecoded_track(&media, *stream, project.settings.kind),
            Part::Sound => disccraft_transcode::undecoded_sound(&media, 0),
            // M6.1040: DTS goes on the disc as it is.
            Part::Title if prepare::plays_its_dts(project, id) => None,
            Part::Title | Part::Own => disccraft_transcode::probe_video(&media)
                .is_ok_and(|video| video.has_audio)
                .then(|| disccraft_transcode::undecoded_sound(&media, 0))
                .flatten(),
            _ => None,
        };
        if let Some(kind) = undecoded {
            let text = format!("has {kind} sound, which DiscCraft cannot decode");
            return Some(("undecodedSound", text));
        }
        let reason = match part {
            Part::Video => {
                let probed = disccraft_transcode::probe_video(&media);
                probed.err().map(|error| error.to_string())
            }
            Part::Track(stream) if crate::dts_track::disc_dts(&media, *stream).is_some() => None,
            Part::Track(_) => prepare::sound_problem(&media, project.settings.kind),
            Part::Sound => {
                let probed = disccraft_transcode::probe_audio_seconds(&media);
                probed.err().map(|error| error.to_string())
            }
            // (That the video can be read is asked beside.)
            Part::Title | Part::Own => None,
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
        }?;
        Some(("unreadableFile", format!("cannot be read: {reason}")))
    })
}

/// The titles' videos larger than HD on a Blu-ray that keeps the source video (M6.763, GitHub PR #122): they cannot go
/// there as they are, and nothing but a transcode preset of their own converts them.
pub(super) fn too_large(project: &Project, stops: &mut Vec<BuildStop>) {
    let settings = &project.settings;
    if settings.kind != DiscKind::BluRay
        || !settings.bd_source_video_only
        || settings.bd_video.hd().is_none()
    {
        return;
    }
    let timelines = project.timelines.values();
    let mut videos: BTreeSet<AssetId> = timelines
        .flat_map(|timeline| {
            let alternatives = timeline.parental_chapters.iter();
            let alternatives = alternatives.map(|chapter| chapter.alternative);
            timeline.videos().into_iter().chain(alternatives)
        })
        .collect();
    let buttons = project.menus.values().flat_map(|menu| menu.buttons.iter());
    videos.extend(buttons.filter_map(|button| button.transition));
    for asset in videos.iter().filter_map(|id| project.assets.get(id)) {
        if asset.bluray_transcode.is_none()
            && let Ok(source) = disccraft_transcode::probe_video(&asset.media_file())
            && (source.width > 1920 || source.height > 1080)
        {
            stops.push(BuildStop {
                code: "sourceTooLarge",
                item: StopItem::Asset(asset.id),
                text: format!(
                    "is too large: a {}x{} source cannot be copied to an HD Blu-ray profile without a transcode preset \
                     to convert it",
                    source.width, source.height
                ),
            });
        }
    }
}

/// The audio tracks of `timeline` with clips of DTS beside clips of other sound (M6.962), or of DTS of another form: it
/// goes on the disc as it is, so such a track can be neither converted nor joined. The same of the own sound of a title's
/// videos, which is one track on the disc.
pub(super) fn parts_of_dts(project: &Project, timeline: &Timeline, stops: &mut Vec<BuildStop>) {
    let has_own_dts = || {
        let mut videos = timeline.videos().into_iter();
        videos.any(|video| prepare::plays_its_dts(project, video))
    };
    if timeline.audio.is_empty() && !timeline.more_video.is_empty() && has_own_dts() {
        let project = prepare::with_clip_sounds(project);
        let timeline = project.timelines.get(&timeline.id);
        let mut tracks = timeline.into_iter().flat_map(|timeline| &timeline.audio);
        if tracks.any(|track| crate::dts_track::of_track(&project, track) == DtsTrack::Part)
            && let Some(timeline) = timeline
        {
            stops.push(BuildStop {
                code: "partOfDts",
                item: StopItem::Timeline(timeline.id),
                text: "some of its videos have DTS sound and others sound of another kind; DTS goes on the disc as it is, \
                       so it cannot play on with other sound"
                    .to_owned(),
            });
        }
        return;
    }
    for (index, track) in timeline.audio.iter().enumerate() {
        if crate::dts_track::of_track(project, track) == DtsTrack::Part {
            stops.push(BuildStop {
                code: "partOfDts",
                item: StopItem::Timeline(timeline.id),
                text: format!(
                    "audio track {} has DTS sound beside sound of another kind; DTS goes on the disc as it is, and only \
                     clips of the same DTS can be on one track",
                    index + 1
                ),
            });
        }
    }
}

/// The audio tracks of `timeline` with a FLAC file that would be made Dolby Digital, on a Blu-ray that is to have FLAC as
/// LPCM only (M6.1089, GitHub PR #138).
pub(super) fn flac_not_lpcm(project: &Project, timeline: &Timeline, stops: &mut Vec<BuildStop>) {
    for (index, track) in timeline.audio.iter().enumerate() {
        let Some(asset) = project.assets.get(&track.asset) else {
            continue;
        };
        if let Err(problem) = prepare::checked_flac(project, track, &asset.media_file()) {
            stops.push(BuildStop {
                code: "flacLpcm",
                item: StopItem::Timeline(timeline.id),
                text: format!("audio track {}: {problem}", index + 1),
            });
        }
    }
}

/// The timelines that play without sound their videos have (M6.962), each with what it is: Dolby TrueHD or DTS that no
/// disc carries, which DiscCraft cannot decode, and which a timeline made from a video therefore has no track of (a
/// transport stream's is not even listed). Not those that have another file's sound.
#[must_use]
pub fn sound_left_out(project: &Project) -> Vec<(TimelineId, Vec<String>)> {
    let left_out = |timeline: &Timeline| {
        let videos = timeline.videos();
        let mut tracks = timeline.audio.iter().flat_map(|track| track.assets());
        if tracks.any(|asset| !videos.contains(&asset)) {
            return BTreeSet::new();
        }
        let mut kinds = BTreeSet::new();
        for asset in videos.iter().filter_map(|video| project.assets.get(video)) {
            let media = asset.media_file();
            kinds.extend(disccraft_transcode::unlisted_sound(&media).map(str::to_owned));
            // (Without a track, the video's own sound is an error: "undecodedSound".)
            if !timeline.audio.is_empty() {
                let streams = disccraft_transcode::undecoded_streams(&media);
                let streams = (0..).zip(streams).filter(|(stream, _)| {
                    let dts = disccraft_transcode::dts_sound(&media, *stream);
                    dts.is_none_or(|sound| sound.problem().is_some())
                });
                kinds.extend(streams.filter_map(|(_, kind)| kind));
            }
        }
        kinds
    };
    let timelines = project.timelines.values();
    timelines
        .map(|timeline| (timeline.id, left_out(timeline)))
        .filter(|(_, kinds)| !kinds.is_empty())
        .map(|(id, kinds)| (id, kinds.into_iter().collect()))
        .collect()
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
